//! 内置 OpenAI 兼容统一路由代理：
//! 固定端口暴露 `/v1/models` 与 `/v1/*`，按请求体 `model` 字段自动冷启动或热切换
//! 模型库中的 llama.cpp / Strata 模型，原样流式透传 SSE 响应，并支持空闲超时自动卸载释放显存。

use crate::model_store::{LlamaModel, TunePreset};
use crate::script;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_ROUTER_LOGS: usize = 50;
const MAX_ROUTER_CLIENTS: usize = 64;
const MAX_BUFFERED_REQUEST_BYTES: usize = 128 * 1024 * 1024;
const MAX_CHUNK_COUNT: usize = 65_536;
const REQUEST_READ_DEADLINE: Duration = Duration::from_secs(120);
const REQUEST_READ_IDLE_TIMEOUT: Duration = Duration::from_secs(15);

/// 单条统一路由调用记录（用于排障与审计最近 50 次转发）。
#[derive(Clone, Debug)]
pub struct RouterLogEntry {
    pub time_hms: String,
    pub path: String,
    pub model: String,
    pub engine: String,
    pub switched: bool,
    pub resident: bool,
    pub status: u16,
    pub elapsed_ms: u64,
}

/// 路由器对外展示的运行态快照。
#[derive(Clone, Debug, Default)]
pub struct RouterStatus {
    pub running: bool,
    pub port: String,
    pub bind_addr: String,
    pub active_model: Option<String>,
    pub last_error: Option<String>,
    pub requests_served: u64,
    pub switching_to: Option<String>,
}

#[derive(Clone, Default)]
struct RouterSnapshot {
    models: Vec<LlamaModel>,
    presets: Vec<TunePreset>,
    llama_dir: String,
    strata_bin: String,
    idle_unload_min: u32,
    resident_models: Vec<String>,
    api_key: String,
    lan_share: bool,
}

#[derive(Clone)]
struct ActiveBackend {
    model_name: String,
    preset_tag: Option<String>,
    port: String,
    last_used: Instant,
    generation: u64,
    in_flight: usize,
}

struct RouterInner {
    snapshot: Mutex<RouterSnapshot>,
    active: Mutex<Option<ActiveBackend>>,
    /// 常驻小模型当前运行档位（小写模型名 -> preset_tag），用于检测 @preset 切换。
    resident_presets: Mutex<std::collections::HashMap<String, Option<String>>>,
    /// 重命名模型按安装目录 `strata-*.json` 反查 shape 的短时缓存（30s TTL）。
    strata_shape_cache: Mutex<std::collections::HashMap<String, (Instant, String)>>,
    switching_to: Mutex<Option<String>>,
    paused_reason: Mutex<Option<String>>,
    last_error: Mutex<Option<String>>,
    logs: Mutex<VecDeque<RouterLogEntry>>,
    launch_lock: Mutex<()>,
    requests_served: AtomicU64,
    in_flight: AtomicUsize,
    next_generation: AtomicU64,
    client_connections: AtomicUsize,
    buffered_request_bytes: AtomicUsize,
}

impl RouterInner {
    fn new() -> Self {
        Self {
            snapshot: Mutex::new(RouterSnapshot::default()),
            active: Mutex::new(None),
            resident_presets: Mutex::new(std::collections::HashMap::new()),
            strata_shape_cache: Mutex::new(std::collections::HashMap::new()),
            switching_to: Mutex::new(None),
            paused_reason: Mutex::new(None),
            last_error: Mutex::new(None),
            logs: Mutex::new(VecDeque::with_capacity(MAX_ROUTER_LOGS)),
            launch_lock: Mutex::new(()),
            requests_served: AtomicU64::new(0),
            in_flight: AtomicUsize::new(0),
            next_generation: AtomicU64::new(1),
            client_connections: AtomicUsize::new(0),
            buffered_request_bytes: AtomicUsize::new(0),
        }
    }
}

struct RouterClientPermit(Arc<RouterInner>);

impl RouterClientPermit {
    fn try_acquire(inner: &Arc<RouterInner>) -> Option<Self> {
        let mut current = inner.client_connections.load(Ordering::Relaxed);
        loop {
            if current >= MAX_ROUTER_CLIENTS {
                return None;
            }
            match inner.client_connections.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self(Arc::clone(inner))),
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for RouterClientPermit {
    fn drop(&mut self) {
        let _ = self.0.client_connections.fetch_sub(1, Ordering::AcqRel);
    }
}

struct RouterBodyPermit {
    inner: Arc<RouterInner>,
    reserved: usize,
}

impl RouterBodyPermit {
    fn new(inner: &Arc<RouterInner>) -> Self {
        Self { inner: Arc::clone(inner), reserved: 0 }
    }

    fn try_reserve(&mut self, bytes: usize) -> bool {
        if bytes == 0 {
            return true;
        }
        let mut current = self.inner.buffered_request_bytes.load(Ordering::Relaxed);
        loop {
            let Some(next) = current
                .checked_add(bytes)
                .filter(|next| *next <= MAX_BUFFERED_REQUEST_BYTES)
            else {
                return false;
            };
            match self.inner.buffered_request_bytes.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    self.reserved += bytes;
                    return true;
                }
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for RouterBodyPermit {
    fn drop(&mut self) {
        if self.reserved > 0 {
            let _ = self.inner.buffered_request_bytes.fetch_sub(self.reserved, Ordering::AcqRel);
        }
    }
}

/// 统一路由代理句柄，由 `App` 持有并在 `Drop` 时干净停机。
pub struct RouterHandle {
    inner: Arc<RouterInner>,
    stop_flag: Option<Arc<AtomicBool>>,
    accept_thread: Option<std::thread::JoinHandle<()>>,
    running_port: String,
    running_bind: String,
    enabled: bool,
}

impl Default for RouterHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl RouterHandle {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RouterInner::new()),
            stop_flag: None,
            accept_thread: None,
            running_port: String::new(),
            running_bind: String::new(),
            enabled: false,
        }
    }

    /// 同步最新模型库、预设、引擎路径、空闲卸载阈值、常驻小模型列表与入站鉴权配置。
    #[allow(clippy::too_many_arguments)]
    pub fn sync_snapshot(
        &self,
        models: Vec<LlamaModel>,
        presets: Vec<TunePreset>,
        llama_dir: String,
        strata_bin: String,
        idle_unload_min: u32,
        resident_models: Vec<String>,
        api_key: String,
        lan_share: bool,
    ) {
        let mut g = self.inner.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        g.models = models;
        g.presets = presets;
        g.llama_dir = llama_dir;
        g.strata_bin = strata_bin;
        g.idle_unload_min = idle_unload_min;
        g.resident_models = resident_models;
        g.api_key = api_key;
        g.lan_share = lan_share;
    }

    /// 主动清空活动模型记录（保留仍在运行的常驻小模型档位记录，避免启停普通模型误清常驻状态）。
    pub fn clear_active(&self) {
        *self.inner.active.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// 清空全部运行态追踪（含活动模型与常驻小模型档位记录，适用于一键停止或切脚本全停）。
    pub fn clear_all(&self) {
        *self.inner.active.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.inner
            .resident_presets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// 清除指定常驻小模型的运行档位记录（从 UI 手动停止或重启该常驻模型时调用）。
    pub fn clear_resident(&self, model_name: &str) {
        let key = model_name.trim().to_ascii_lowercase();
        self.inner
            .resident_presets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
    }

    pub fn recent_logs(&self) -> Vec<RouterLogEntry> {
        self.inner
            .logs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub fn clear_logs(&self) {
        self.inner
            .logs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// 暂停或恢复推理转发（暂停期间 `/health` 与 `/v1/models` 仍正常响应，推理请求返回 503）。
    pub fn set_paused(&self, reason: Option<String>) {
        let cleaned = reason.and_then(|s| {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        });
        *self
            .inner
            .paused_reason
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = cleaned;
    }

    /// 根据设置开关、端口和局域网共享状态启动、重启或停止路由监听。
    pub fn reconcile(&mut self, enabled: bool, port: &str, lan_share: bool) {
        let raw_port = port.trim();
        let raw_port = if raw_port.is_empty() { "8000" } else { raw_port };

        if !enabled {
            if self.enabled {
                self.stop();
            }
            *self.inner.last_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *self.inner.switching_to.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return;
        }
        let port = script::normalize_port_token(raw_port);
        // normalize_port_token 对 "0"、超范围或非数字输入会原样返回 s.trim()，
        // 这里必须再校验一次 1-65535，否则 "0" 会让 TcpListener 绑到随机临时端口并误报 running。
        let port_valid = port.parse::<u16>().map(|p| p > 0).unwrap_or(false);
        if !port_valid {
            self.stop();
            *self.inner.last_error.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(crate::tf!("路由端口无效（须为 1-65535）：{}", raw_port));
            return;
        }
        let host = if lan_share { "0.0.0.0" } else { "127.0.0.1" };
        let bind = format!("{}:{}", host, port);
        if self.enabled && self.running_port == port && self.running_bind == bind {
            return;
        }
        self.stop();

        let listener = match TcpListener::bind(&bind) {
            Ok(l) => l,
            Err(e) => {
                *self.inner.last_error.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(crate::tf!("路由端口 {} 监听失败：{}", port, e));
                return;
            }
        };
        let _ = listener.set_nonblocking(true);
        *self.inner.last_error.lock().unwrap_or_else(|e| e.into_inner()) = None;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let inner = Arc::clone(&self.inner);
        let port_str = port.clone();

        let handle = std::thread::spawn(move || {
            run_accept_loop(listener, stop_bg, inner, port_str);
        });

        self.stop_flag = Some(stop);
        self.accept_thread = Some(handle);
        self.running_port = port;
        self.running_bind = bind;
        self.enabled = true;
    }

    pub fn stop(&mut self) {
        if let Some(flag) = self.stop_flag.take() {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        self.enabled = false;
        self.running_port.clear();
        self.running_bind.clear();
    }

    pub fn status(&self) -> RouterStatus {
        let active = self.inner.active.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let last_error = self.inner.last_error.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let switching_to = self.inner.switching_to.lock().unwrap_or_else(|e| e.into_inner()).clone();
        RouterStatus {
            running: self.enabled,
            port: self.running_port.clone(),
            bind_addr: self.running_bind.clone(),
            active_model: active.as_ref().map(|a| match &a.preset_tag {
                Some(t) => format!("{}@{}", a.model_name, t),
                None => a.model_name.clone(),
            }),
            last_error,
            requests_served: self.inner.requests_served.load(Ordering::Relaxed),
            switching_to,
        }
    }
}

impl Drop for RouterHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_accept_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    inner: Arc<RouterInner>,
    router_port: String,
) {
    let mut last_idle_check = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _addr)) => {
                let Some(permit) = RouterClientPermit::try_acquire(&inner) else {
                    // 不为超额连接再创建线程；直接关闭以避免 accept loop 被慢客户端拖住。
                    drop(stream);
                    continue;
                };
                let inner_c = Arc::clone(&inner);
                let stop_c = Arc::clone(&stop);
                let rp = router_port.clone();
                std::thread::spawn(move || {
                    let _permit = permit;
                    handle_client(stream, inner_c, stop_c, &rp);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(120));
            }
        }

        // 每秒检查一次空闲自动卸载与外部手动停止/崩溃后的陈旧状态清理
        if last_idle_check.elapsed() >= Duration::from_secs(1) {
            last_idle_check = Instant::now();
            prune_dead_active(&inner);
            maybe_idle_unload(&inner);
        }
    }
}

fn prune_dead_active(inner: &RouterInner) {
    if inner.in_flight.load(Ordering::Relaxed) > 0 {
        return;
    }
    let Ok(_guard) = inner.launch_lock.try_lock() else {
        return;
    };
    if inner.in_flight.load(Ordering::SeqCst) > 0 {
        return;
    }
    let active_opt = inner
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|a| a.in_flight == 0)
        .map(|a| (a.model_name.clone(), a.port.clone(), a.generation));
    if let Some((model_name, port, generation)) = active_opt {
        let mkey = format!("m:{}", model_name);
        let listening = script::port_listening_fresh(&port);
        if !listening || !script::launch_pid_alive(&mkey) {
            if inner.in_flight.load(Ordering::SeqCst) > 0 {
                return;
            }
            let cleared = {
                let mut g = inner.active.lock().unwrap_or_else(|e| e.into_inner());
                if g.as_ref().is_some_and(|a| {
                    a.port == port
                        && a.model_name == model_name
                        && a.generation == generation
                        && a.in_flight == 0
                }) {
                    *g = None;
                    true
                } else {
                    false
                }
            };
            if cleared && !listening {
                script::clear_port_api_key(&port);
            }
        }
    }
}

fn maybe_idle_unload(inner: &RouterInner) {
    if inner.in_flight.load(Ordering::Relaxed) > 0 {
        return;
    }
    let idle_min = inner
        .snapshot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .idle_unload_min;
    if idle_min == 0 {
        return;
    }
    let threshold = Duration::from_secs(u64::from(idle_min) * 60);
    let should_unload = inner
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|a| a.last_used.elapsed() >= threshold);
    if !should_unload {
        return;
    }
    let Ok(_guard) = inner.launch_lock.try_lock() else {
        return;
    };
    if inner.in_flight.load(Ordering::SeqCst) > 0 {
        return;
    }
    let taken = {
        let mut g = inner.active.lock().unwrap_or_else(|e| e.into_inner());
        if g.as_ref()
            .is_some_and(|a| a.in_flight == 0 && a.last_used.elapsed() >= threshold)
        {
            g.take()
        } else {
            None
        }
    };
    let Some(idle_backend) = taken else {
        return;
    };
    // 先取出 active 再用 SeqCst 复检 in_flight，避免并发请求走快路径后后端被误杀
    if inner.in_flight.load(Ordering::SeqCst) > 0 {
        let mut g = inner.active.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(idle_backend);
        }
        return;
    }
    let keep = inner
        .snapshot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .resident_models
        .clone();
    script::kill_owned_model_pids_except(&keep);
    script::clear_port_api_key(&idle_backend.port);
}

/// 解析好的 HTTP 请求头。
#[derive(Debug, Clone)]
pub(crate) struct ParsedRequestHead {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub content_length: usize,
    pub is_chunked: bool,
}

/// 解析 HTTP/1.1 请求行与头部（拒绝含裸 CR/LF 的畸形行与非法 Content-Length）。
pub(crate) fn parse_http_request_head(head_str: &str) -> Option<ParsedRequestHead> {
    let mut lines = head_str.split("\r\n");
    let first = lines.next()?;
    if first.contains('\r') || first.contains('\n') {
        return None;
    }
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_ascii_uppercase();
    let path = parts.next()?.to_string();
    let version = parts.next();
    if parts.next().is_some()
        || version.is_some_and(|v| !v.starts_with("HTTP/"))
        || method.is_empty()
        || !method.bytes().all(|b| b.is_ascii_alphabetic())
        || path.is_empty()
        || (!path.starts_with('/') && !(method == "OPTIONS" && path == "*"))
        || path.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return None;
    }
    let mut headers = Vec::new();
    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if line.contains('\r') || line.contains('\n') {
            return None;
        }
        let (k, v) = line.split_once(':')?;
        let key = k.trim().to_string();
        let val = v.trim().to_string();
        if key.is_empty()
            || key.bytes().any(|b| b <= 0x20 || b == 0x7f)
            || val.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
        {
            return None;
        }
        if key.eq_ignore_ascii_case("content-length") {
            if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let n = val.parse::<usize>().ok()?;
            if let Some(prev) = content_length {
                if prev != n {
                    return None;
                }
            }
            content_length = Some(n);
        } else if key.eq_ignore_ascii_case("transfer-encoding")
            && val
                .split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("chunked"))
        {
            is_chunked = true;
        }
        headers.push((key, val));
    }
    if is_chunked && content_length.is_some() {
        return None;
    }
    Some(ParsedRequestHead {
        method,
        path,
        headers,
        content_length: content_length.unwrap_or(0),
        is_chunked,
    })
}

/// 从 OpenAI 请求 JSON 中提取 `model` 字段。
pub(crate) fn extract_requested_model(body: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    let s = v.get("model")?.as_str()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

/// 若 OpenAI 请求 JSON 中包含 `@preset` 路由后缀，转发给后端前将 `model` 字段规范为真实模型名，避免严格后端拒收未知别名。
pub(crate) fn strip_model_preset_in_json_body(body: &[u8], target_model: &str) -> Option<Vec<u8>> {
    let mut v: serde_json::Value = serde_json::from_slice(body).ok()?;
    let obj = v.as_object_mut()?;
    let raw = obj.get("model")?.as_str()?.trim();
    if raw.is_empty() || raw == target_model {
        return None;
    }
    obj.insert(
        "model".to_string(),
        serde_json::Value::String(target_model.to_string()),
    );
    serde_json::to_vec(&v).ok()
}

/// 规范化转发给 Strata 后端的 JSON 请求体中的思考控制字段：
/// 1) Strata 仅支持小写 `off` / `low` / `high` / `xhigh`，自动映射 OpenAI/Anthropic 风格值
///    （`none`→`off`、`minimal`→`low`、`medium`→`high`、`max`→`xhigh`）并规范化大小写与首尾空白；
/// 2) 若请求未提供 `reasoning_effort`，但顶层或 `chat_template_kwargs` 里显式传入 `enable_thinking: false`，
///    自动补写 `reasoning_effort: "off"`，确保 Strata 实际关闭思考。
fn normalize_strata_request_body(body: &[u8]) -> Option<Vec<u8>> {
    let mut val: serde_json::Value = serde_json::from_slice(body).ok()?;
    let obj = val.as_object_mut()?;
    if let Some(eff) = obj.get("reasoning_effort").and_then(|v| v.as_str()) {
        let mapped = match eff.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => "off",
            "minimal" | "low" => "low",
            "medium" | "high" => "high",
            "max" | "xhigh" => "xhigh",
            _ => return None,
        };
        if eff == mapped {
            return None;
        }
        obj.insert(
            "reasoning_effort".to_string(),
            serde_json::Value::String(mapped.to_string()),
        );
        return serde_json::to_vec(&val).ok();
    }
    let disable_top = obj
        .get("enable_thinking")
        .and_then(|v| v.as_bool())
        == Some(false);
    let disable_kwargs = obj
        .get("chat_template_kwargs")
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("enable_thinking"))
        .and_then(|v| v.as_bool())
        == Some(false);
    if disable_top || disable_kwargs {
        obj.insert(
            "reasoning_effort".to_string(),
            serde_json::Value::String("off".to_string()),
        );
        return serde_json::to_vec(&val).ok();
    }
    None
}

/// 路由转发前解析 Strata 模型的 shape 代号；若名称/路径已被用户重命名而无法直接识别，
/// 则回退到已匹配的 `strata-*.json` 运行配置（30s 内存缓存避免热路径反复扫盘）。
fn resolve_strata_shape_for_router(
    inner: &RouterInner,
    target: &LlamaModel,
    strata_bin: &str,
) -> String {
    let direct = script::identify_strata_model(target)
        .map(|si| si.shape)
        .unwrap_or_default();
    if !direct.is_empty() {
        return direct;
    }
    let key = format!(
        "{}|{}",
        target.path.trim().to_ascii_lowercase(),
        strata_bin.trim().to_ascii_lowercase()
    );
    let now = Instant::now();
    {
        let g = inner
            .strata_shape_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((at, val)) = g.get(&key) {
            if now.duration_since(*at) < Duration::from_secs(30) {
                return val.clone();
            }
        }
    }
    let resolved = script::find_installed_strata_config_for_model(&target.path, strata_bin)
        .and_then(|cfg| script::identify_strata_config(&cfg))
        .map(|si| si.shape)
        .unwrap_or_default();
    {
        let mut g = inner
            .strata_shape_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if g.len() > 64 {
            g.retain(|_, (t, _)| now.duration_since(*t) < Duration::from_secs(120));
        }
        g.insert(key, (now, resolved.clone()));
    }
    resolved
}

/// 按具体 Strata 模型家族规范化转发请求体（Strata 0.2.38–0.2.44）：
/// - NemoChonk：剥离引擎会 400 REFUSED 的惩罚/logit_bias/logprobs 参数，effort 映射至 `{low, high, max}`，
///   并在关闭思考时同步剥离 `reasoning_budget`
/// - Muse-Glimmer：剥离 `logprobs` / `logit_bias`，保留 `low/medium/high/xhigh`
/// - DeepSeek-V4.1-Flash：保留 `none/low/medium/high/max`
/// - Hy4.1-Flash：剥离 `logprobs`
/// - 其余家族回退至默认 `normalize_strata_request_body`。
#[cfg(test)]
fn normalize_strata_request_body_for_model(body: &[u8], target: &LlamaModel) -> Option<Vec<u8>> {
    normalize_strata_request_body_for_model_with_shape(body, target, None)
}

fn normalize_strata_request_body_for_model_with_shape(
    body: &[u8],
    target: &LlamaModel,
    shape_override: Option<&str>,
) -> Option<Vec<u8>> {
    let direct_shape = script::identify_strata_model(target)
        .map(|si| si.shape)
        .unwrap_or_default();
    let shape = if !direct_shape.is_empty() {
        direct_shape
    } else {
        shape_override.unwrap_or("").to_string()
    };
    if !matches!(shape.as_str(), "nemochonk" | "glimmer" | "dsv41" | "hy4") {
        return normalize_strata_request_body(body);
    }
    let mut val: serde_json::Value = serde_json::from_slice(body).ok()?;
    let obj = val.as_object_mut()?;
    let mut changed = false;

    let refused_keys: &[&str] = match shape.as_str() {
        "nemochonk" => &[
            "repetition_penalty",
            "frequency_penalty",
            "presence_penalty",
            "logit_bias",
            "logprobs",
            "top_logprobs",
        ],
        "glimmer" => &["logprobs", "logit_bias", "top_logprobs"],
        "hy4" => &["logprobs", "top_logprobs"],
        _ => &[],
    };
    for &k in refused_keys {
        if obj.remove(k).is_some() {
            changed = true;
        }
    }

    if let Some(eff) = obj
        .get("reasoning_effort")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
    {
        let low = eff.trim().to_ascii_lowercase();
        let target_eff: Option<&str> = match shape.as_str() {
            "nemochonk" => match low.as_str() {
                "none" | "off" => {
                    obj.remove("reasoning_effort");
                    obj.remove("reasoning_budget");
                    obj.remove("enable_thinking");
                    let drop_kw = if let Some(kw) = obj
                        .get_mut("chat_template_kwargs")
                        .and_then(|v| v.as_object_mut())
                    {
                        if kw.get("enable_thinking").and_then(|v| v.as_bool()) == Some(false) {
                            kw.remove("enable_thinking");
                        }
                        kw.is_empty()
                    } else {
                        false
                    };
                    if drop_kw {
                        obj.remove("chat_template_kwargs");
                    }
                    changed = true;
                    None
                }
                "minimal" | "low" => Some("low"),
                "medium" | "high" => Some("high"),
                "max" | "xhigh" => Some("max"),
                _ => None,
            },
            "glimmer" => match low.as_str() {
                "none" | "off" => Some("off"),
                "minimal" | "low" => Some("low"),
                "medium" => Some("medium"),
                "high" => Some("high"),
                "max" | "xhigh" => Some("xhigh"),
                _ => None,
            },
            "dsv41" => match low.as_str() {
                "none" | "off" => Some("none"),
                "minimal" | "low" => Some("low"),
                "medium" => Some("medium"),
                "high" => Some("high"),
                "max" | "xhigh" => Some("max"),
                _ => None,
            },
            "hy4" => match low.as_str() {
                "none" | "off" | "no_think" | "no-think" | "nothink" => Some("none"),
                "minimal" | "low" => Some("low"),
                "medium" | "high" => Some("high"),
                "max" | "xhigh" => Some("max"),
                _ => None,
            },
            _ => match low.as_str() {
                "none" | "off" => Some("off"),
                "minimal" | "low" => Some("low"),
                "medium" | "high" => Some("high"),
                "max" | "xhigh" => Some("xhigh"),
                _ => None,
            },
        };
        if let Some(mapped) = target_eff {
            if eff != mapped {
                obj.insert(
                    "reasoning_effort".to_string(),
                    serde_json::Value::String(mapped.to_string()),
                );
                changed = true;
            }
            if shape == "nemochonk" {
                if obj.get("enable_thinking").and_then(|v| v.as_bool()) == Some(false) {
                    obj.remove("enable_thinking");
                    changed = true;
                }
                let drop_kw = if let Some(kw) = obj
                    .get_mut("chat_template_kwargs")
                    .and_then(|v| v.as_object_mut())
                {
                    if kw.get("enable_thinking").and_then(|v| v.as_bool()) == Some(false) {
                        kw.remove("enable_thinking");
                        changed = true;
                    }
                    kw.is_empty()
                } else {
                    false
                };
                if drop_kw {
                    obj.remove("chat_template_kwargs");
                }
            }
        }
    } else {
        let disable_top = obj.get("enable_thinking").and_then(|v| v.as_bool()) == Some(false);
        let disable_kwargs = obj
            .get("chat_template_kwargs")
            .and_then(|v| v.as_object())
            .and_then(|m| m.get("enable_thinking"))
            .and_then(|v| v.as_bool())
            == Some(false);
        if disable_top || disable_kwargs {
            match shape.as_str() {
                "nemochonk" => {
                    if obj.remove("reasoning_budget").is_some() {
                        changed = true;
                    }
                    if obj.remove("enable_thinking").is_some() {
                        changed = true;
                    }
                    let drop_kw = if let Some(kw) = obj
                        .get_mut("chat_template_kwargs")
                        .and_then(|v| v.as_object_mut())
                    {
                        if kw.get("enable_thinking").and_then(|v| v.as_bool()) == Some(false) {
                            kw.remove("enable_thinking");
                            changed = true;
                        }
                        kw.is_empty()
                    } else {
                        false
                    };
                    if drop_kw {
                        obj.remove("chat_template_kwargs");
                    }
                }
                "dsv41" | "hy4" => {
                    obj.insert(
                        "reasoning_effort".to_string(),
                        serde_json::Value::String("none".to_string()),
                    );
                    changed = true;
                }
                _ => {
                    obj.insert(
                        "reasoning_effort".to_string(),
                        serde_json::Value::String("off".to_string()),
                    );
                    changed = true;
                }
            }
        }
    }

    if changed {
        serde_json::to_vec(&val).ok()
    } else {
        None
    }
}

fn model_to_openai_json(m: &LlamaModel) -> serde_json::Value {
    let owner = if script::resolve_engine(m) == "strata" {
        "strata"
    } else {
        "llama.cpp"
    };
    serde_json::json!({
        "id": m.name,
        "object": "model",
        "created": 1700000000u64,
        "owned_by": owner,
    })
}

/// 构造 OpenAI `/v1/models` 响应体。
pub(crate) fn build_models_list_json(models: &[LlamaModel]) -> String {
    let data: Vec<serde_json::Value> = models.iter().map(model_to_openai_json).collect();
    serde_json::json!({
        "object": "list",
        "data": data,
    })
    .to_string()
}

/// 构造 OpenAI `/v1/models/<id>` 单模型响应体。
pub(crate) fn build_single_model_json(model: &LlamaModel) -> String {
    model_to_openai_json(model).to_string()
}

fn find_model_exact_or_stem<'a>(models: &'a [LlamaModel], id: &str) -> Option<&'a LlamaModel> {
    let t = id.trim();
    if t.is_empty() {
        return None;
    }
    models
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case(t))
        .or_else(|| {
            models.iter().find(|m| {
                m.path
                    .trim()
                    .rsplit(['\\', '/'])
                    .next()
                    .and_then(|fname| std::path::Path::new(fname).file_stem())
                    .and_then(|s| s.to_str())
                    .is_some_and(|st| st.eq_ignore_ascii_case(t))
            })
        })
}

fn percent_decode_segment(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 根据请求的 `model` 名称解析模型库里的目标模型：
/// 1) 精确匹配名称（忽略大小写）
/// 2) 精确匹配文件 stem（忽略大小写）
/// 3) 唯一前缀/子串匹配
/// 4) 若请求显式为 `default`/`auto`，优先命中当前已加载模型，否则回退首个模型；空字符串不回退首个模型。
pub(crate) fn resolve_target_model<'a>(
    models: &'a [LlamaModel],
    req_model: Option<&str>,
    current_active: Option<&str>,
) -> Option<&'a LlamaModel> {
    if models.is_empty() {
        return None;
    }
    let req = req_model.map(str::trim).unwrap_or("");
    if req.is_empty()
        || req.eq_ignore_ascii_case("default")
        || req.eq_ignore_ascii_case("auto")
    {
        if let Some(cur) = current_active {
            if let Some(m) = models.iter().find(|m| m.name.eq_ignore_ascii_case(cur)) {
                return Some(m);
            }
        }
        return if req.is_empty() {
            None
        } else {
            models.first()
        };
    }
    let req_lc = req.to_ascii_lowercase();
    if let Some(m) = models
        .iter()
        .find(|m| m.name.to_ascii_lowercase() == req_lc)
    {
        return Some(m);
    }
    if let Some(m) = models.iter().find(|m| {
        m.path
            .trim()
            .rsplit(['\\', '/'])
            .next()
            .and_then(|fname| std::path::Path::new(fname).file_stem())
            .and_then(|s| s.to_str())
            .is_some_and(|st| st.eq_ignore_ascii_case(req))
    }) {
        return Some(m);
    }
    // 先尝试唯一前缀匹配（"qwen4" 命中 "Qwen4-35B" 而非 "My-Qwen4-35B"），
    // 再回退唯一子串匹配；多个候选仍返回 None，避免误路由到错误模型。
    let prefix: Vec<&LlamaModel> = models
        .iter()
        .filter(|m| m.name.to_ascii_lowercase().starts_with(&req_lc))
        .collect();
    if prefix.len() == 1 {
        return Some(prefix[0]);
    }
    let partial: Vec<&LlamaModel> = models
        .iter()
        .filter(|m| m.name.to_ascii_lowercase().contains(&req_lc))
        .collect();
    if partial.len() == 1 {
        return Some(partial[0]);
    }
    None
}

fn read_stream_retry<R: Read>(stream: &mut R, buf: &mut [u8]) -> Option<usize> {
    loop {
        match stream.read(buf) {
            Ok(n) => return Some(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
}

struct DeadlineTcpReader<'a> {
    stream: &'a mut TcpStream,
    stop: &'a AtomicBool,
    deadline: Instant,
}

impl Read for DeadlineTcpReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "router stopped while reading request",
            ));
        }
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "request read deadline exceeded",
            ));
        }
        self.stream
            .set_read_timeout(Some(REQUEST_READ_IDLE_TIMEOUT.min(remaining)))?;
        self.stream.read(buf)
    }
}

fn read_http_request_head(
    stream: &mut TcpStream,
    stop: &AtomicBool,
) -> Option<(ParsedRequestHead, Vec<u8>, Instant)> {
    let deadline = Instant::now() + REQUEST_READ_DEADLINE;
    let mut reader = DeadlineTcpReader { stream, stop, deadline };
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = read_stream_retry(&mut reader, &mut tmp)?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&buf) {
            header_end = pos;
            break;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return None;
        }
    }
    let head_str = std::str::from_utf8(&buf[..header_end]).ok()?;
    let head = parse_http_request_head(head_str)?;
    let raw_body = buf[header_end + 4..].to_vec();
    Some((head, raw_body, deadline))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyReadError {
    PayloadTooLarge,
    Overloaded,
    BadRequest,
    Disconnected,
}

fn body_read_error_response(err: BodyReadError, is_anthropic: bool) -> Option<(u16, &'static str, String)> {
    let (code, status, anth_type, oa_type, oa_code, msg) = match err {
        BodyReadError::PayloadTooLarge => (
            413,
            "413 Payload Too Large",
            "invalid_request_error",
            "invalid_request_error",
            "payload_too_large",
            format!("Request body exceeds maximum allowed size ({} MiB)", MAX_BODY_BYTES / (1024 * 1024)),
        ),
        BodyReadError::Overloaded => (
            503,
            "503 Service Unavailable",
            "overloaded_error",
            "server_error",
            "server_overloaded",
            "Router request buffer capacity temporarily exhausted; please retry".to_string(),
        ),
        BodyReadError::BadRequest => (
            400,
            "400 Bad Request",
            "invalid_request_error",
            "invalid_request_error",
            "invalid_chunked_body",
            "Malformed HTTP chunked request body".to_string(),
        ),
        BodyReadError::Disconnected => return None,
    };
    let json = if is_anthropic {
        serde_json::json!({
            "type": "error",
            "error": {"type": anth_type, "message": msg}
        })
        .to_string()
    } else {
        serde_json::json!({
            "error": {"message": msg, "type": oa_type, "code": oa_code}
        })
        .to_string()
    };
    Some((code, status, json))
}

fn read_http_request_body(
    stream: &mut TcpStream,
    stop: &AtomicBool,
    inner: &Arc<RouterInner>,
    head: &ParsedRequestHead,
    raw_body: Vec<u8>,
    deadline: Instant,
) -> Result<(Vec<u8>, RouterBodyPermit), BodyReadError> {
    if !head.is_chunked && head.content_length > MAX_BODY_BYTES {
        return Err(BodyReadError::PayloadTooLarge);
    }
    let mut body_permit = RouterBodyPermit::new(inner);
    if !head.is_chunked && !body_permit.try_reserve(head.content_length) {
        return Err(BodyReadError::Overloaded);
    }
    let mut reader = DeadlineTcpReader { stream, stop, deadline };
    let mut tmp = [0u8; 4096];
    // 兼容 curl / HTTP 客户端发大请求体时的 Expect: 100-continue，避免白卡 1 秒
    let wants_100 = head
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("expect") && v.to_ascii_lowercase().contains("100-continue"));
    if wants_100 {
        let _ = reader.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = reader.stream.flush();
    }
    if head.is_chunked {
        let raw_limit = (MAX_BODY_BYTES + MAX_HEADER_BYTES + MAX_CHUNK_COUNT * 16) as u64;
        let raw = std::io::Cursor::new(raw_body).chain(&mut reader).take(raw_limit);
        let mut chunked = ChunkedReader::new(raw);
        let mut decoded = Vec::new();
        loop {
            let n = match chunked.read(&mut tmp) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                    return Err(BodyReadError::BadRequest);
                }
                Err(_) => return Err(BodyReadError::Disconnected),
            };
            if n == 0 {
                break;
            }
            if decoded.len().checked_add(n).is_none_or(|len| len > MAX_BODY_BYTES) {
                return Err(BodyReadError::PayloadTooLarge);
            }
            if !body_permit.try_reserve(n) {
                return Err(BodyReadError::Overloaded);
            }
            decoded.extend_from_slice(&tmp[..n]);
        }
        if !chunked.is_complete() {
            return Err(BodyReadError::Disconnected);
        }
        return Ok((decoded, body_permit));
    }
    let mut raw_body = raw_body;
    while raw_body.len() < head.content_length {
        let need = (head.content_length - raw_body.len()).min(tmp.len());
        let Some(n) = read_stream_retry(&mut reader, &mut tmp[..need]) else {
            return Err(BodyReadError::Disconnected);
        };
        if n == 0 {
            break;
        }
        raw_body.extend_from_slice(&tmp[..n]);
    }
    if raw_body.len() < head.content_length {
        return Err(BodyReadError::Disconnected);
    }
    raw_body.truncate(head.content_length);
    Ok((raw_body, body_permit))
}

/// HTTP/1.1 `Transfer-Encoding: chunked` 解码状态，区分「数据未收完」与「格式非法/超限」。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ChunkDecode {
    Complete(Vec<u8>),
    NeedMore,
    Invalid,
}

/// 完整解码 HTTP/1.1 `Transfer-Encoding: chunked` 字节流（带溢出安全与最大字节上限保护）。
pub(crate) fn decode_chunked_bytes(raw: &[u8], max_bytes: usize) -> ChunkDecode {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut chunk_count = 0usize;
    loop {
        let Some(rel_eol) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            // 单行 chunk size 超过 128 字节明显畸形，直接拒掉防 DoS
            if raw.len().saturating_sub(pos) > 128 {
                return ChunkDecode::Invalid;
            }
            return ChunkDecode::NeedMore;
        };
        let Ok(size_str) = std::str::from_utf8(&raw[pos..pos + rel_eol]) else {
            return ChunkDecode::Invalid;
        };
        let hex_part = size_str.trim().split(';').next().unwrap_or("").trim();
        if hex_part.is_empty()
            || hex_part.len() > 16
            || !hex_part.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return ChunkDecode::Invalid;
        }
        let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
            return ChunkDecode::Invalid;
        };
        if chunk_len > max_bytes {
            return ChunkDecode::Invalid;
        }
        let Some(data_start) = pos.checked_add(rel_eol).and_then(|v| v.checked_add(2)) else {
            return ChunkDecode::Invalid;
        };
        if chunk_len == 0 {
            let tail = &raw[data_start..];
            if tail.starts_with(b"\r\n") {
                return ChunkDecode::Complete(out);
            }
            if tail.len() < 2 {
                return ChunkDecode::NeedMore;
            }
            if tail[0] == b'\r' || tail[0] == b'\n' {
                return ChunkDecode::Invalid;
            }
            if tail.windows(4).any(|w| w == b"\r\n\r\n") {
                return ChunkDecode::Complete(out);
            }
            if tail.len() > MAX_HEADER_BYTES {
                return ChunkDecode::Invalid;
            }
            return ChunkDecode::NeedMore;
        }
        chunk_count = chunk_count.saturating_add(1);
        if chunk_count > MAX_CHUNK_COUNT {
            return ChunkDecode::Invalid;
        }
        if out.len().checked_add(chunk_len).is_none_or(|t| t > max_bytes) {
            return ChunkDecode::Invalid;
        }
        let Some(data_end) = data_start.checked_add(chunk_len) else {
            return ChunkDecode::Invalid;
        };
        let Some(next_pos) = data_end.checked_add(2) else {
            return ChunkDecode::Invalid;
        };
        if raw.len() < next_pos {
            return ChunkDecode::NeedMore;
        }
        if &raw[data_end..next_pos] != b"\r\n" {
            return ChunkDecode::Invalid;
        }
        out.extend_from_slice(&raw[data_start..data_end]);
        pos = next_pos;
    }
}

#[cfg(test)]
pub(crate) fn try_decode_chunked_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    match decode_chunked_bytes(raw, MAX_BODY_BYTES) {
        ChunkDecode::Complete(v) => Some(v),
        _ => None,
    }
}

/// 精确检查 HTTP 响应头中是否包含 `Transfer-Encoding: ... chunked`。
pub(crate) fn headers_have_chunked(headers: &str) -> bool {
    headers.lines().any(|line| {
        let Some((k, v)) = line.split_once(':') else {
            return false;
        };
        k.trim().eq_ignore_ascii_case("transfer-encoding")
            && v.split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("chunked"))
    })
}

/// 流式解码 HTTP/1.1 `Transfer-Encoding: chunked` 响应体的 `Read` 包装器。
/// 内部缓存半截 chunk-size / trailer 行，避免 `WouldBlock`/`TimedOut` 读超时打断后丢失字节破坏分块帧。
pub(crate) struct ChunkedReader<R> {
    inner: R,
    remaining: usize,
    eof: bool,
    complete: bool,
    need_crlf: bool,
    draining_trailers: bool,
    trailer_bytes: usize,
    chunk_count: usize,
    line_buf: Vec<u8>,
}

impl<R: Read> ChunkedReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            remaining: 0,
            eof: false,
            complete: false,
            need_crlf: false,
            draining_trailers: false,
            trailer_bytes: 0,
            chunk_count: 0,
            line_buf: Vec::with_capacity(32),
        }
    }

    pub(crate) fn is_complete(&self) -> bool {
        self.complete
    }

    fn read_line_crlf(&mut self) -> std::io::Result<Option<String>> {
        let mut byte = [0u8; 1];
        loop {
            match self.inner.read(&mut byte) {
                Ok(0) => {
                    if self.line_buf.is_empty() {
                        return Ok(None);
                    }
                    let s = String::from_utf8_lossy(&self.line_buf).into_owned();
                    self.line_buf.clear();
                    return Ok(Some(s));
                }
                Ok(_) => {
                    if byte[0] == b'\n' {
                        self.line_buf.push(byte[0]);
                        let s = String::from_utf8_lossy(&self.line_buf).into_owned();
                        self.line_buf.clear();
                        return Ok(Some(s));
                    }
                    if self.line_buf.len() >= 1024 {
                        self.line_buf.clear();
                        self.eof = true;
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "chunked framing line too long",
                        ));
                    }
                    self.line_buf.push(byte[0]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl<R: Read> Read for ChunkedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.eof || buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.draining_trailers {
                match self.read_line_crlf()? {
                    None => {
                        self.eof = true;
                        return Ok(0);
                    }
                    Some(trailer) if trailer == "\r\n" || trailer == "\n" => {
                        self.eof = true;
                        self.complete = true;
                        return Ok(0);
                    }
                    Some(trailer) if !trailer.ends_with('\n') => {
                        self.eof = true;
                        return Ok(0);
                    }
                    Some(trailer) => {
                        self.trailer_bytes = self.trailer_bytes.saturating_add(trailer.len());
                        if self.trailer_bytes > MAX_HEADER_BYTES {
                            self.eof = true;
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "chunked trailers exceed limit",
                            ));
                        }
                        continue;
                    }
                }
            }
            if self.remaining == 0 {
                if self.need_crlf {
                    match self.read_line_crlf()? {
                        Some(crlf) if crlf == "\r\n" || crlf == "\n" => {
                            self.need_crlf = false;
                        }
                        Some(_) => {
                            self.eof = true;
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "missing CRLF after chunk data",
                            ));
                        }
                        None => {
                            self.eof = true;
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::UnexpectedEof,
                                "truncated chunk terminator",
                            ));
                        }
                    }
                }
                let Some(size_line) = self.read_line_crlf()? else {
                    self.eof = true;
                    return Ok(0);
                };
                let hex_part = size_line.trim().split(';').next().unwrap_or("").trim();
                if hex_part.is_empty()
                    || hex_part.len() > 16
                    || !hex_part.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    self.eof = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid chunk size",
                    ));
                }
                let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
                    self.eof = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid chunk size",
                    ));
                };
                if chunk_len == 0 {
                    self.draining_trailers = true;
                    continue;
                }
                self.chunk_count = self.chunk_count.saturating_add(1);
                if self.chunk_count > MAX_CHUNK_COUNT {
                    self.eof = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "too many chunked body chunks",
                    ));
                }
                self.remaining = chunk_len;
                self.need_crlf = true;
            }
            let to_read = buf.len().min(self.remaining);
            match self.inner.read(&mut buf[..to_read]) {
                Ok(0) => {
                    self.eof = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "truncated chunked stream",
                    ));
                }
                Ok(n) => {
                    self.remaining -= n;
                    return Ok(n);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn valid_port_str(p: &str) -> bool {
    !p.is_empty()
        && p.bytes().all(|b| b.is_ascii_digit())
        && p.parse::<u16>().is_ok_and(|n| n > 0)
}

fn is_loopback_host_or_authority(authority: &str) -> bool {
    if authority.is_empty()
        || authority.chars().any(|c| {
            matches!(c, '@' | '?' | '#' | '/' | '\\') || c.is_whitespace() || c.is_control()
        })
    {
        return false;
    }
    if let Some(rest) = authority.strip_prefix("[::1]") {
        rest.is_empty() || rest.strip_prefix(':').is_some_and(valid_port_str)
    } else {
        let (host_no_port, port_ok) = match authority.split_once(':') {
            Some((h, p)) => (h, valid_port_str(p)),
            None => (authority, true),
        };
        if !port_ok {
            false
        } else {
            let ipv4 = host_no_port.parse::<std::net::Ipv4Addr>().ok();
            host_no_port.eq_ignore_ascii_case("localhost")
                || ipv4.is_some_and(|ip| ip.is_loopback())
        }
    }
}

/// 校验 HTTP `Host` 头是否为严格回环地址（`localhost` / `127.0.0.1` 等 loopback / `[::1]`，可选合法端口 1..=65535），
/// 用于本机模式下阻止 DNS rebinding。
pub(crate) fn is_loopback_host(host: &str) -> bool {
    is_loopback_host_or_authority(host.trim())
}

fn has_path_traversal(path: &str) -> bool {
    if path.contains("..") || path.contains("//") || path.contains('\\') {
        return true;
    }
    let lc = path.to_ascii_lowercase();
    lc.contains("%2e") || lc.contains("%2f") || lc.contains("%5c")
}

/// 仅允许显式白名单内的推理端点转发到后端，阻止 `/props`、`/metrics`、`/slots/*` 与路径穿越。
pub(crate) fn is_allowed_proxy_path(path: &str) -> bool {
    if has_path_traversal(path) {
        return false;
    }
    matches!(
        path,
        "/v1/chat/completions"
            | "/v1/completions"
            | "/v1/embeddings"
            | "/v1/responses"
            | "/v1/messages"
            | "/v1/messages/count_tokens"
            | "/messages"
            | "/messages/count_tokens"
    )
}

/// 仅对同源或本机回环 `Origin`（严格限定 `http://` 或 `https://` scheme）返回 CORS 允许头，
/// 避免 LAN 模式下任意外部网站借浏览器读取 `/health`（含 `active_model`）或跨域调用推理路由。
fn cors_allow_origin(headers: &[(String, String)]) -> Option<String> {
    let origin = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("origin"))
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())?;
    let host = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("host"))
        .map(|(_, v)| v.trim())
        .unwrap_or("");
    let origin_bytes = origin.as_bytes();
    let rest = if origin_bytes.len() >= 7 && origin_bytes[..7].eq_ignore_ascii_case(b"http://") {
        &origin[7..]
    } else if origin_bytes.len() >= 8 && origin_bytes[..8].eq_ignore_ascii_case(b"https://") {
        &origin[8..]
    } else {
        return None;
    };
    let origin_host = rest.split('/').next().unwrap_or("");
    if origin_host.is_empty()
        || origin_host.chars().any(|c| {
            matches!(c, '@' | '?' | '#' | '\\') || c.is_whitespace() || c.is_control()
        })
    {
        return None;
    }
    let same_origin = !host.is_empty() && origin_host.eq_ignore_ascii_case(host);
    let loopback = is_loopback_host_or_authority(origin_host);
    if same_origin || loopback {
        Some(origin.to_string())
    } else {
        None
    }
}

pub(crate) fn cors_headers(allow_origin: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(origin) = allow_origin {
        out.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\n"));
    }
    out.push_str(
        "Access-Control-Allow-Headers: Authorization, Content-Type\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Vary: Origin\r\n",
    );
    out
}

fn send_json_response(
    stream: &mut TcpStream,
    status: &str,
    json_body: &str,
    allow_origin: Option<&str>,
) {
    let resp = format!(
        "HTTP/1.1 {}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         {}\
         Connection: close\r\n\r\n{}",
        status,
        json_body.len(),
        cors_headers(allow_origin),
        json_body
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn send_cors_preflight(stream: &mut TcpStream, allow_origin: Option<&str>) {
    let resp = format!(
        "HTTP/1.1 204 No Content\r\n\
         {}\
         Content-Length: 0\r\n\
         Connection: close\r\n\r\n",
        cors_headers(allow_origin)
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn effective_model_port(m: &LlamaModel) -> String {
    let p = script::normalize_port_token(&m.port);
    if !p.is_empty() {
        p
    } else {
        script::model_default_port(m).to_string()
    }
}

/// 拆分 `model@preset` 后缀（例如 `Qwen4-35B@longctx` -> `("Qwen4-35B", Some("longctx"))`）。
pub(crate) fn parse_model_with_preset(req: &str) -> (&str, Option<&str>) {
    let trimmed = req.trim();
    if let Some((left, right)) = trimmed.rsplit_once('@') {
        let l = left.trim();
        let r = right.trim();
        if !l.is_empty() && !r.is_empty() && !r.contains('/') && !r.contains('\\') {
            return (l, Some(r));
        }
    }
    (trimmed, None)
}

/// 将 `@preset` 档位覆盖应用到克隆出的 `LlamaModel` 上（不改写磁盘 `models.json`）。
pub(crate) fn apply_router_preset(
    m: &mut LlamaModel,
    preset_tag: &str,
    custom_presets: &[TunePreset],
) -> bool {
    let is_strata = script::resolve_engine(m) == "strata";
    let eng_str = if is_strata { "strata" } else { "llama" };
    // 1. 优先匹配用户自定义预设（保留模型专属伴随文件与独立 API Key）
    if let Some(cp) = custom_presets
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(preset_tag) && p.engine.eq_ignore_ascii_case(eng_str))
    {
        let mut next = cp.params.clone();
        if next.shard.trim().is_empty() {
            next.shard = m.params.shard.clone();
        }
        if next.ple_gguf.trim().is_empty() {
            next.ple_gguf = m.params.ple_gguf.clone();
        }
        if next.ngram.trim().is_empty() {
            next.ngram = m.params.ngram.clone();
        }
        if next.mtp.trim().is_empty() {
            next.mtp = m.params.mtp.clone();
        }
        if is_strata {
            next.qwen4_route.clear();
            let shape = script::identify_strata_model(m)
                .map(|si| si.shape)
                .unwrap_or_default();
            next.reasoning_effort = crate::model_store::normalize_effort_for_strata_shape(
                &next.reasoning_effort,
                &shape,
            )
            .unwrap_or_default();
            let mtp_v = next.mtp.trim().to_ascii_lowercase();
            next.mtp = if matches!(mtp_v.as_str(), "on" | "off" | "auto") {
                mtp_v
            } else {
                String::new()
            };
        }
        if next.no_api_key {
            next.api_key.clear();
        } else if next.api_key.trim().is_empty() {
            next.api_key = m.params.api_key.clone();
            next.no_api_key = m.params.no_api_key;
        }
        m.params = next;
        return true;
    }
    // 2. 内置快捷档位别名
    match preset_tag.to_ascii_lowercase().as_str() {
        "fast" | "speed" | "lowlatency" => {
            if is_strata {
                script::StrataScenePreset::CodeSpeed.apply_to_model_params(&mut m.params);
            } else {
                m.params.ngl = "99".to_string();
                m.params.fa = "on".to_string();
                m.params.kv = "q8_0".to_string();
                m.params.ctx = "32768".to_string();
                m.params.parallel = "1".to_string();
            }
            true
        }
        "longctx" | "long" | "128k" | "256k" => {
            if is_strata {
                script::StrataScenePreset::LongCtx.apply_to_model_params(&mut m.params);
            } else {
                script::LlamaScenePreset::LongCtx.apply_to_model_params(&mut m.params);
            }
            true
        }
        "think" | "code" | "codethink" => {
            if is_strata {
                m.params.ctx = "64k".to_string();
                m.params.kv = "int8".to_string();
                m.params.reasoning = "on".to_string();
                m.params.qwen4_route.clear();
            } else {
                script::LlamaScenePreset::CodeThink.apply_to_model_params(&mut m.params);
            }
            true
        }
        "multi" | "multislot" => {
            if is_strata {
                script::StrataScenePreset::MultiSlot.apply_to_model_params(&mut m.params);
            } else {
                script::LlamaScenePreset::MultiSlot.apply_to_model_params(&mut m.params);
            }
            true
        }
        "qwen4" | "rec" => {
            if is_strata {
                script::StrataScenePreset::Qwen4Mtp.apply_to_model_params(&mut m.params);
            } else {
                script::LlamaScenePreset::Qwen4Rec.apply_to_model_params(&mut m.params);
            }
            true
        }
        "dflash" | "dflash2" | "qwen4-dflash2" if is_strata => {
            script::StrataScenePreset::Qwen4DFlash2.apply_to_model_params(&mut m.params);
            true
        }
        "offload" | "qwen4offload" if is_strata => {
            script::StrataScenePreset::Qwen4MainOffload.apply_to_model_params(&mut m.params);
            true
        }
        _ => false,
    }
}

/// 解析路由转发到后端时应附带的 Bearer Key（严格遵循 `no_api_key` 与 `valid_api_key` 校验）。
/// 同时被内置聊天与路由复用，保证两处的鉴权优先级完全一致：
/// - llama.cpp：model.api_key > port_key
/// - Strata：全局 Key > no_api_key 短路 > port_key > model.api_key > preset_key
pub(crate) fn resolve_backend_bearer<F>(
    model_api_key: &str,
    no_api_key: bool,
    is_strata: bool,
    global_strata_key: &str,
    port_key: Option<String>,
    resolve_preset_key: F,
) -> Option<String>
where
    F: FnOnce() -> Option<String>,
{
    if !is_strata {
        if no_api_key {
            return None;
        }
        let mk = model_api_key.trim();
        if !mk.is_empty() && script::valid_api_key(mk) {
            return Some(mk.to_string());
        }
        return port_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty() && script::valid_api_key(k));
    }
    let g = global_strata_key.trim();
    if !g.is_empty() && script::valid_api_key(g) {
        return Some(g.to_string());
    }
    if no_api_key {
        return None;
    }
    if let Some(pk) = port_key
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty() && script::valid_api_key(k))
    {
        return Some(pk);
    }
    let mk = model_api_key.trim();
    if !mk.is_empty() && script::valid_api_key(mk) {
        return Some(mk.to_string());
    }
    resolve_preset_key()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty() && script::valid_api_key(k))
}

enum BackendError {
    Busy(String),
    Failed(String),
}

struct ActiveBackendGuard<'a> {
    active: &'a Mutex<Option<ActiveBackend>>,
    generation: u64,
    model_name: String,
    port: String,
}

impl Drop for ActiveBackendGuard<'_> {
    fn drop(&mut self) {
        if let Some(a) = self.active.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            if a.generation == self.generation
                && a.model_name.eq_ignore_ascii_case(&self.model_name)
                && a.port == self.port
            {
                a.in_flight = a.in_flight.saturating_sub(1);
                a.last_used = Instant::now();
            }
        }
    }
}

/// 切换非驻留模型前等待其当前流式请求排空；原子取出 active 防止快路径在停机瞬间继续进入。
fn take_idle_active(
    active: &Mutex<Option<ActiveBackend>>,
    stop: &AtomicBool,
    max_wait: Duration,
) -> Result<Option<ActiveBackend>, BackendError> {
    let deadline = Instant::now() + max_wait;
    loop {
        let busy = {
            let mut g = active.lock().unwrap_or_else(|e| e.into_inner());
            match g.as_ref() {
                Some(a) if a.in_flight > 0 => Some((a.model_name.clone(), a.in_flight)),
                Some(_) => return Ok(g.take()),
                None => return Ok(None),
            }
        };
        if let Some((name, count)) = busy {
            if stop.load(Ordering::Relaxed) {
                return Err(BackendError::Busy("Router is shutting down".to_string()));
            }
            if Instant::now() >= deadline {
                return Err(BackendError::Busy(format!(
                    "Active model '{}' is busy ({} in-flight request(s)); refusing to interrupt mid-stream",
                    name, count
                )));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn ensure_backend_ready<'a>(
    target: &LlamaModel,
    preset_tag: Option<&str>,
    snap: &RouterSnapshot,
    inner: &'a RouterInner,
    stop: &AtomicBool,
    is_resident: bool,
) -> Result<(String, Option<String>, bool, Option<ActiveBackendGuard<'a>>), BackendError> {
    let is_strata_raw = script::resolve_engine(target) == "strata";
    let fallback_to_llama = is_strata_raw
        && script::can_fallback_strata_to_llama(target, &snap.strata_bin, &snap.llama_dir);
    let eff_target_owned = fallback_to_llama.then(|| target.prepare_llama_fallback_clone());
    let eff_target = eff_target_owned.as_ref().unwrap_or(target);
    let is_strata = is_strata_raw && !fallback_to_llama;
    let port = effective_model_port(eff_target);
    let preset_norm = preset_tag.map(|s| s.to_ascii_lowercase());
    let res_key = eff_target.name.to_ascii_lowercase();
    struct SwitchingGuard<'b>(&'b Mutex<Option<String>>);
    impl Drop for SwitchingGuard<'_> {
        fn drop(&mut self) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    let resident_preset_matches = || -> bool {
        inner
            .resident_presets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&res_key)
            .cloned()
            .map(|cur| cur == preset_norm)
            .unwrap_or(preset_norm.is_none())
    };
    let resolve_bearer = |p: &str| -> Option<String> {
        let g = if is_strata {
            script::global_strata_api_key()
        } else {
            String::new()
        };
        resolve_backend_bearer(
            &eff_target.params.api_key,
            eff_target.params.no_api_key,
            is_strata,
            &g,
            script::port_api_key_for(p),
            || {
                let cache_id = format!("m:{}", eff_target.name);
                let preset = script::strata_model_preset(eff_target);
                script::resolve_strata_preset_key(&cache_id, &preset)
            },
        )
    };

    // 常驻小模型快路径：档位一致、端口在监听且 HTTP 已就绪才直接透传，避免冷启动加载权重期间过早转发返回 503
    if is_resident
        && resident_preset_matches()
        && script::port_listening_fresh(&port)
        && backend_http_ready(&port)
    {
        let b = resolve_bearer(&port);
        return Ok((port, b, false, None));
    }

    // 快路径：当前活动模型与档位完全一致且端口已在监听
    let matches_active = |a: &ActiveBackend| {
        a.model_name.eq_ignore_ascii_case(&target.name)
            && a.port == port
            && a.preset_tag == preset_norm
    };
    let try_acquire_active = |expected_gen: Option<u64>| -> Option<ActiveBackendGuard<'a>> {
        let mut g = inner.active.lock().unwrap_or_else(|e| e.into_inner());
        let a = g.as_mut()?;
        if !matches_active(a) || expected_gen.is_some_and(|eg| a.generation != eg) {
            return None;
        }
        a.last_used = Instant::now();
        a.in_flight += 1;
        Some(ActiveBackendGuard {
            active: &inner.active,
            generation: a.generation,
            model_name: a.model_name.clone(),
            port: a.port.clone(),
        })
    };
    let mkey = format!("m:{}", target.name);
    let active_gen = inner
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|a| matches_active(a))
        .map(|a| a.generation);
    if let Some(expected_gen) = active_gen {
        if script::launch_pid_alive(&mkey) && script::port_listening_fresh(&port) {
            if let Some(guard) = try_acquire_active(Some(expected_gen)) {
                let b = resolve_bearer(&port);
                return Ok((port, b, false, Some(guard)));
            }
        }
    }

    // 慢路径：串行化模型冷启动 / 热切换，避免并发请求互相踩踏
    let _guard = inner.launch_lock.lock().unwrap_or_else(|e| e.into_inner());
    if is_resident
        && resident_preset_matches()
        && script::port_listening_fresh(&port)
        && backend_http_ready(&port)
    {
        let b = resolve_bearer(&port);
        return Ok((port, b, false, None));
    }
    let still_gen = inner
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|a| matches_active(a))
        .map(|a| a.generation);
    if let Some(expected_gen) = still_gen {
        if script::launch_pid_alive(&mkey) && script::port_listening_fresh(&port) {
            if let Some(guard) = try_acquire_active(Some(expected_gen)) {
                let b = resolve_bearer(&port);
                return Ok((port, b, false, Some(guard)));
            }
        }
    }

    let display_name = match preset_tag {
        Some(t) => format!("{}@{}", target.name, t),
        None => target.name.clone(),
    };
    *inner.switching_to.lock().unwrap_or_else(|e| e.into_inner()) = Some(display_name);
    let _switching_guard = SwitchingGuard(&inner.switching_to);

    // 同模型换档位（如 @fast -> @longctx，或 UI 手动起的无档位模型切到 @longctx）需要先停掉旧进程，避免防重入直接跳过
    let resident_preset_changed = is_resident
        && !resident_preset_matches()
        && (script::launch_pid_alive(&mkey) || script::port_listening_fresh(&port));
    if resident_preset_changed {
        let _ = script::stop_llama_direct(eff_target);
        inner
            .resident_presets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&res_key);
        std::thread::sleep(Duration::from_millis(300));
    }
    let preset_changed = !is_resident
        && inner
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|a| {
                a.model_name.eq_ignore_ascii_case(&target.name) && a.preset_tag != preset_norm
            })
            .unwrap_or_else(|| preset_norm.is_some() && script::launch_pid_alive(&mkey));
    let mut active_drained = false;
    if preset_changed {
        let _ = take_idle_active(&inner.active, stop, Duration::from_secs(5))?;
        active_drained = true;
        script::kill_owned_model_pids_except(&snap.resident_models);
        std::thread::sleep(Duration::from_millis(300));
    }

    // 如果该模型已在运行或启动中（常驻模型且未换档位，或用户从 UI 手动启动且未指定不同档位），直接复用并等待就绪而不重复拉起
    let already_started = if is_resident {
        !resident_preset_changed && (script::launch_pid_alive(&mkey) || script::port_listening_fresh(&port))
    } else {
        !preset_changed && preset_norm.is_none() && script::launch_pid_alive(&mkey)
    };
    let mut switched = false;
    let mut need_wait_ready = false;
    if !already_started {
        if !is_resident && !active_drained {
            // 等待当前非驻留模型的流式请求排空，超时则返回 503 而不中途强杀
            let _ = take_idle_active(&inner.active, stop, Duration::from_secs(5))?;
        }
        switched = true;
        need_wait_ready = true;
        if !is_resident && script::kill_owned_dialog_script_pids() {
            std::thread::sleep(Duration::from_millis(300));
        }
        let start_res = if is_strata {
            if is_resident {
                script::start_strata_direct_resident(
                    &snap.strata_bin,
                    eff_target,
                    Some(&port),
                    preset_norm.is_some(),
                )
            } else {
                script::start_strata_direct_with_override(
                    &snap.strata_bin,
                    eff_target,
                    Some(&port),
                    &snap.resident_models,
                    preset_norm.is_some(),
                )
            }
        } else if is_resident {
            script::start_llama_direct_resident(&snap.llama_dir, eff_target, Some(&port))
        } else {
            script::start_llama_direct_keeping(
                &snap.llama_dir,
                eff_target,
                Some(&port),
                &snap.resident_models,
            )
        };
        start_res.map_err(BackendError::Failed)?;
    } else if !(script::port_listening_fresh(&port) && backend_http_ready(&port)) {
        need_wait_ready = true;
    }

    if need_wait_ready {
        // 等待端口就绪（最长 120 秒；3 秒后若子进程已提前退出则快速失败，避免干等 2 分钟）
        let started_at = Instant::now();
        let deadline = started_at + Duration::from_secs(120);
        let mut ready = false;
        let mut exited_early = false;
        while Instant::now() < deadline && !stop.load(Ordering::Relaxed) {
            if script::port_listening_fresh(&port) && backend_http_ready(&port) {
                ready = true;
                break;
            }
            if started_at.elapsed() >= Duration::from_secs(3)
                && !script::launch_pid_alive(&mkey)
                && !script::launch_in_flight(&mkey)
                && !script::port_listening_fresh(&port)
            {
                exited_early = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        if !ready {
            if exited_early {
                return Err(BackendError::Failed(crate::tf!(
                    "模型 {} 启动后异常退出，请查看运行日志排查原因",
                    target.name
                )));
            }
            return Err(BackendError::Failed(crate::tf!(
                "等待模型 {} 在端口 {} 就绪超时",
                target.name,
                port
            )));
        }
    }

    let final_bearer = resolve_bearer(&port);
    if is_resident {
        inner
            .resident_presets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(res_key, preset_norm);
        Ok((port, final_bearer, switched, None))
    } else {
        let generation = inner.next_generation.fetch_add(1, Ordering::Relaxed);
        *inner.active.lock().unwrap_or_else(|e| e.into_inner()) = Some(ActiveBackend {
            model_name: target.name.clone(),
            preset_tag: preset_norm,
            port: port.clone(),
            last_used: Instant::now(),
            generation,
            in_flight: 1,
        });
        let guard = ActiveBackendGuard {
            active: &inner.active,
            generation,
            model_name: target.name.clone(),
            port: port.clone(),
        };
        Ok((port, final_bearer, switched, Some(guard)))
    }
}

/// 仅从 HTTP 响应首行解析状态码，避免响应头/正文中的数字误触发就绪判断。
fn http_status_ready(head: &str) -> bool {
    head.lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .is_some_and(|code| matches!(code, "200" | "401" | "403"))
}

/// 探测后端 HTTP 服务是否已真正能响应（防止仅 TCP listen 但模型仍在加载返回 503）。
fn backend_http_ready(port: &str) -> bool {
    let addr = format!("127.0.0.1:{}", port.trim());
    let Ok(sock_addr) = addr.parse::<std::net::SocketAddr>() else {
        return false;
    };
    let Ok(mut s) = TcpStream::connect_timeout(&sock_addr, Duration::from_millis(500)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = s.write_all(b"GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    let mut buf = [0u8; 256];
    let Some(n) = read_stream_retry(&mut s, &mut buf) else {
        return false;
    };
    if n == 0 {
        return false;
    }
    http_status_ready(&String::from_utf8_lossy(&buf[..n]))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

fn extract_request_api_key(headers: &[(String, String)]) -> Option<&str> {
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("authorization") {
            let trimmed = v.trim();
            // 使用 bytes 切片，避免非 ASCII UTF-8（如 "éééé"）按字节切 7 引发 panic
            let tb = trimmed.as_bytes();
            if tb.len() >= 7
                && tb[..6].eq_ignore_ascii_case(b"bearer")
                && matches!(tb[6], b' ' | b'\t')
            {
                let tok = trimmed[7..].trim();
                if !tok.is_empty() {
                    return Some(tok);
                }
            }
        }
    }
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("x-api-key") {
            let tok = v.trim();
            if !tok.is_empty() {
                return Some(tok);
            }
        }
    }
    None
}

fn check_inbound_auth(
    headers: &[(String, String)],
    expected_key: &str,
    lan_share: bool,
) -> Result<(), &'static str> {
    let expected = expected_key.trim();
    if expected.is_empty() {
        return if lan_share {
            Err("Router API key is required when LAN sharing is enabled")
        } else {
            Ok(())
        };
    }
    match extract_request_api_key(headers) {
        Some(got) if constant_time_eq(got.as_bytes(), expected.as_bytes()) => Ok(()),
        _ => Err("Invalid or missing API key"),
    }
}

fn handle_client(
    mut client: TcpStream,
    inner: Arc<RouterInner>,
    stop: Arc<AtomicBool>,
    router_port: &str,
) {
    let _ = client.set_nodelay(true);
    let _ = client.set_write_timeout(Some(Duration::from_secs(30)));
    let Some((head, initial_body, deadline)) = read_http_request_head(&mut client, &stop) else {
        return;
    };
    let allow_origin = cors_allow_origin(&head.headers);

    if head.method == "OPTIONS" {
        send_cors_preflight(&mut client, allow_origin.as_deref());
        return;
    }

    inner.requests_served.fetch_add(1, Ordering::Relaxed);
    let path_only = head.path.split('?').next().unwrap_or(&head.path);

    let (snap_api_key, snap_lan_share) = {
        let g = inner.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        (g.api_key.clone(), g.lan_share)
    };
    if !snap_lan_share {
        let host_headers: Vec<&str> = head
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
            .map(|(_, v)| v.trim())
            .collect();
        let invalid_host = host_headers.len() > 1
            || host_headers
                .first()
                .is_some_and(|h| !h.is_empty() && !is_loopback_host(h));
        if invalid_host {
            let err_json = serde_json::json!({
                "error": {
                    "message": "Forbidden: invalid Host header for loopback-only router",
                    "type": "invalid_request_error",
                    "code": "invalid_host"
                }
            })
            .to_string();
            send_json_response(&mut client, "403 Forbidden", &err_json, allow_origin.as_deref());
            push_router_log(&inner, path_only, "-", "-", false, false, 403, 0);
            return;
        }
    }

    if has_path_traversal(path_only) {
        let err_json = serde_json::json!({
            "error": {
                "message": "Bad request: path traversal sequence is not allowed",
                "type": "invalid_request_error",
                "code": "invalid_path"
            }
        })
        .to_string();
        send_json_response(&mut client, "400 Bad Request", &err_json, allow_origin.as_deref());
        push_router_log(&inner, path_only, "-", "-", false, false, 400, 0);
        return;
    }

    if head.method == "GET" && (path_only == "/health" || path_only == "/") {
        let active = inner
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|a| a.model_name.clone());
        let json = serde_json::json!({
            "status": "ok",
            "router_port": router_port,
            "active_model": active,
        })
        .to_string();
        send_json_response(&mut client, "200 OK", &json, allow_origin.as_deref());
        return;
    }

    let is_anthropic = head.method == "POST"
        && (path_only == "/v1/messages" || path_only == "/messages");

    // 鉴权必须在读取完整请求体、预留内存配额与回复 100 Continue 之前执行，防止未鉴权慢速请求 DoS
    if let Err(msg) = check_inbound_auth(&head.headers, &snap_api_key, snap_lan_share) {
        let err_json = if is_anthropic {
            serde_json::json!({
                "type": "error",
                "error": {"type": "authentication_error", "message": msg}
            })
            .to_string()
        } else {
            serde_json::json!({
                "error": {"message": msg, "type": "authentication_error", "code": "invalid_api_key"}
            })
            .to_string()
        };
        send_json_response(&mut client, "401 Unauthorized", &err_json, allow_origin.as_deref());
        push_router_log(&inner, path_only, "-", "-", false, false, 401, 0);
        return;
    }

    if head.method == "GET" && (path_only == "/v1/models" || path_only == "/models") {
        let models = inner
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .models
            .clone();
        let json = build_models_list_json(&models);
        send_json_response(&mut client, "200 OK", &json, allow_origin.as_deref());
        return;
    }

    if head.method == "GET" {
        if let Some(id_raw) = path_only
            .strip_prefix("/v1/models/")
            .or_else(|| path_only.strip_prefix("/models/"))
        {
            if !id_raw.is_empty() && !id_raw.contains('/') {
                let decoded = percent_decode_segment(id_raw);
                let models = inner
                    .snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .models
                    .clone();
                if let Some(m) = find_model_exact_or_stem(&models, id_raw)
                    .or_else(|| find_model_exact_or_stem(&models, &decoded))
                {
                    let json = build_single_model_json(m);
                    send_json_response(&mut client, "200 OK", &json, allow_origin.as_deref());
                    return;
                }
                let err_json = serde_json::json!({
                    "error": {
                        "message": format!("Model '{}' not found in ai-launcher library", decoded),
                        "type": "invalid_request_error",
                        "code": "model_not_found"
                    }
                })
                .to_string();
                send_json_response(&mut client, "404 Not Found", &err_json, allow_origin.as_deref());
                push_router_log(&inner, path_only, &decoded, "-", false, false, 404, 0);
                return;
            }
        }
        let err_json = serde_json::json!({
            "error": {
                "message": format!("Not found: {}", path_only),
                "type": "invalid_request_error",
                "code": "not_found"
            }
        })
        .to_string();
        send_json_response(&mut client, "404 Not Found", &err_json, allow_origin.as_deref());
        push_router_log(&inner, path_only, "-", "-", false, false, 404, 0);
        return;
    }

    if head.method != "POST" || !is_allowed_proxy_path(path_only) {
        let err_json = serde_json::json!({
            "error": {
                "message": format!("Not found: {}", path_only),
                "type": "invalid_request_error",
                "code": "not_found"
            }
        })
        .to_string();
        send_json_response(&mut client, "404 Not Found", &err_json, allow_origin.as_deref());
        push_router_log(&inner, path_only, "-", "-", false, false, 404, 0);
        return;
    }

    if let Some(reason) = inner
        .paused_reason
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        let err_json = if is_anthropic {
            serde_json::json!({
                "type": "error",
                "error": {"type": "overloaded_error", "message": reason}
            })
            .to_string()
        } else {
            serde_json::json!({
                "error": {"message": reason, "type": "server_error", "code": "router_paused"}
            })
            .to_string()
        };
        send_json_response(
            &mut client,
            "503 Service Unavailable",
            &err_json,
            allow_origin.as_deref(),
        );
        push_router_log(&inner, path_only, "-", "-", false, false, 503, 0);
        return;
    }

    let (body, _body_permit) = match read_http_request_body(
        &mut client,
        &stop,
        &inner,
        &head,
        initial_body,
        deadline,
    ) {
        Ok(v) => v,
        Err(err) => {
            if let Some((code, status, err_json)) = body_read_error_response(err, is_anthropic) {
                send_json_response(&mut client, status, &err_json, allow_origin.as_deref());
                push_router_log(&inner, path_only, "-", "-", false, false, code, 0);
            }
            return;
        }
    };

    // 转发推理请求（支持 OpenAI `/v1/*` 与 Anthropic `/v1/messages`）
    let req_t0 = Instant::now();
    inner.in_flight.fetch_add(1, Ordering::SeqCst);
    let _guard = InFlightGuard(&inner.in_flight);

    let snap = inner.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone();

    let (anth_openai_body, anth_stream, req_model_raw) = if is_anthropic {
        match crate::router_anthropic::anthropic_to_openai_request(&body) {
            Ok((ob, st, m)) => (Some(ob), st, Some(m)),
            Err(e) => {
                let err_json = serde_json::json!({
                    "type": "error",
                    "error": {"type": "invalid_request_error", "message": e}
                })
                .to_string();
                send_json_response(&mut client, "400 Bad Request", &err_json, allow_origin.as_deref());
                push_router_log(
                    &inner,
                    path_only,
                    "-",
                    "-",
                    false,
                    false,
                    400,
                    req_t0.elapsed().as_millis() as u64,
                );
                return;
            }
        }
    } else {
        let req_model = extract_requested_model(&body);
        if req_model.is_none() {
            let err_json = serde_json::json!({
                "error": {
                    "message": "Missing required 'model' field in request body",
                    "type": "invalid_request_error",
                    "code": "model_required"
                }
            })
            .to_string();
            send_json_response(&mut client, "400 Bad Request", &err_json, allow_origin.as_deref());
            push_router_log(
                &inner,
                path_only,
                "-",
                "-",
                false,
                false,
                400,
                req_t0.elapsed().as_millis() as u64,
            );
            return;
        }
        (None, false, req_model)
    };

    let exact_raw_hit = req_model_raw.as_deref().is_some_and(|raw| {
        let t = raw.trim();
        !t.is_empty() && snap.models.iter().any(|m| m.name.eq_ignore_ascii_case(t))
    });
    let (req_base_model, req_preset_tag) = match req_model_raw.as_deref() {
        Some(raw) if exact_raw_hit => (Some(raw.trim().to_string()), None),
        Some(raw) => {
            let (base, tag) = parse_model_with_preset(raw);
            (Some(base.to_string()), tag.map(|s| s.to_string()))
        }
        None => (None, None),
    };
    let cur_active = inner
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|a| a.model_name.clone());

    let Some(mut target) =
        resolve_target_model(&snap.models, req_base_model.as_deref(), cur_active.as_deref()).cloned()
    else {
        let msg = match req_model_raw.as_deref() {
            Some(m) => format!("Model '{}' not found in ai-launcher library", m),
            None => "No models available in ai-launcher library".to_string(),
        };
        let err_json = if is_anthropic {
            serde_json::json!({
                "type": "error",
                "error": {"type": "not_found_error", "message": msg}
            })
            .to_string()
        } else {
            serde_json::json!({
                "error": { "message": msg, "type": "invalid_request_error", "code": "model_not_found" }
            })
            .to_string()
        };
        send_json_response(&mut client, "404 Not Found", &err_json, allow_origin.as_deref());
        push_router_log(
            &inner,
            path_only,
            req_model_raw.as_deref().unwrap_or("-"),
            "-",
            false,
            false,
            404,
            req_t0.elapsed().as_millis() as u64,
        );
        return;
    };

    // 先判定是否需要从 Strata 回落到 llama.cpp，再应用 @preset；否则会先套入 Strata 专属参数
    //（如 kv=int8），随后又在 ensure_backend_ready 里被 prepare_llama_fallback_clone 覆盖或导致 llama-server 报错。
    let is_strata_raw = script::resolve_engine(&target) == "strata";
    let will_fallback_llama = is_strata_raw
        && script::can_fallback_strata_to_llama(&target, &snap.strata_bin, &snap.llama_dir);
    if will_fallback_llama {
        target = target.prepare_llama_fallback_clone();
    }

    let applied_preset = req_preset_tag
        .as_deref()
        .filter(|tag| apply_router_preset(&mut target, tag, &snap.presets))
        .map(|s| s.to_string());

    let is_resident = snap
        .resident_models
        .iter()
        .any(|r| r.eq_ignore_ascii_case(&target.name));
    let eng_label = if is_strata_raw && !will_fallback_llama {
        "strata"
    } else {
        "llama.cpp"
    };
    let log_model_name = match &applied_preset {
        Some(tag) => format!("{}@{}", target.name, tag),
        None => target.name.clone(),
    };

    let (backend_port, bearer, switched, _active_guard) = match ensure_backend_ready(
        &target,
        applied_preset.as_deref(),
        &snap,
        &inner,
        &stop,
        is_resident,
    ) {
        Ok(v) => v,
        Err(BackendError::Busy(e)) => {
            let err_json = if is_anthropic {
                serde_json::json!({
                    "type": "error",
                    "error": {"type": "overloaded_error", "message": e}
                })
                .to_string()
            } else {
                serde_json::json!({
                    "error": { "message": e, "type": "server_error", "code": "backend_busy" }
                })
                .to_string()
            };
            send_json_response(&mut client, "503 Service Unavailable", &err_json, allow_origin.as_deref());
            push_router_log(
                &inner,
                path_only,
                &log_model_name,
                eng_label,
                false,
                is_resident,
                503,
                req_t0.elapsed().as_millis() as u64,
            );
            return;
        }
        Err(BackendError::Failed(e)) => {
            let err_json = if is_anthropic {
                serde_json::json!({
                    "type": "error",
                    "error": {"type": "api_error", "message": e}
                })
                .to_string()
            } else {
                serde_json::json!({
                    "error": { "message": e, "type": "server_error", "code": "backend_start_failed" }
                })
                .to_string()
            };
            send_json_response(&mut client, "502 Bad Gateway", &err_json, allow_origin.as_deref());
            push_router_log(
                &inner,
                path_only,
                &log_model_name,
                eng_label,
                true,
                is_resident,
                502,
                req_t0.elapsed().as_millis() as u64,
            );
            return;
        }
    };

    let status_code = if let Some(oa_body) = anth_openai_body {
        let rewritten_oa = req_preset_tag
            .as_deref()
            .and_then(|_| strip_model_preset_in_json_body(&oa_body, &target.name));
        let base_oa = rewritten_oa.as_deref().unwrap_or(&oa_body);
        let strata_oa = if eng_label == "strata" {
            let shape = resolve_strata_shape_for_router(&inner, &target, &snap.strata_bin);
            normalize_strata_request_body_for_model_with_shape(base_oa, &target, Some(&shape))
        } else {
            None
        };
        let forward_oa = strata_oa.as_deref().unwrap_or(base_oa);
        let model_echo = req_model_raw.as_deref().unwrap_or(&target.name);
        let res = if anth_stream {
            crate::router_anthropic::proxy_anthropic_stream(
                &mut client,
                forward_oa,
                &backend_port,
                bearer.as_deref(),
                model_echo,
                allow_origin.as_deref(),
                &stop,
            )
        } else {
            crate::router_anthropic::proxy_anthropic_non_stream(
                &mut client,
                forward_oa,
                &backend_port,
                bearer.as_deref(),
                model_echo,
                allow_origin.as_deref(),
            )
        };
        match res {
            Ok(code) => code,
            Err(e) => {
                let err_json = serde_json::json!({
                    "type": "error",
                    "error": {"type": "api_error", "message": e}
                })
                .to_string();
                send_json_response(&mut client, "502 Bad Gateway", &err_json, allow_origin.as_deref());
                502
            }
        }
    } else {
        let rewritten_body = req_preset_tag
            .as_deref()
            .and_then(|_| strip_model_preset_in_json_body(&body, &target.name));
        let base_body = rewritten_body.as_deref().unwrap_or(&body);
        let strata_body = if eng_label == "strata" {
            let shape = resolve_strata_shape_for_router(&inner, &target, &snap.strata_bin);
            normalize_strata_request_body_for_model_with_shape(base_body, &target, Some(&shape))
        } else {
            None
        };
        let forward_body = strata_body.as_deref().unwrap_or(base_body);
        match proxy_to_backend(
            &mut client,
            &head,
            forward_body,
            &backend_port,
            bearer.as_deref(),
            &stop,
        ) {
            Ok(code) => code,
            Err(e) => {
                let err_json = serde_json::json!({
                    "error": { "message": e, "type": "server_error", "code": "proxy_failed" }
                })
                .to_string();
                send_json_response(&mut client, "502 Bad Gateway", &err_json, allow_origin.as_deref());
                502
            }
        }
    };

    push_router_log(
        &inner,
        path_only,
        &log_model_name,
        eng_label,
        switched,
        is_resident,
        status_code,
        req_t0.elapsed().as_millis() as u64,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_router_log(
    inner: &RouterInner,
    path: &str,
    model: &str,
    engine: &str,
    switched: bool,
    resident: bool,
    status: u16,
    elapsed_ms: u64,
) {
    let stamp = script::now_stamp();
    let time_hms = stamp
        .split_whitespace()
        .nth(1)
        .unwrap_or(&stamp)
        .to_string();
    let mut g = inner.logs.lock().unwrap_or_else(|e| e.into_inner());
    if g.len() >= MAX_ROUTER_LOGS {
        g.pop_front();
    }
    g.push_back(RouterLogEntry {
        time_hms,
        path: path.to_string(),
        model: model.to_string(),
        engine: engine.to_string(),
        switched,
        resident,
        status,
        elapsed_ms,
    });
}

struct InFlightGuard<'a>(&'a AtomicUsize);
impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 将请求原样透传到本地后端端口，并逐块 flush 流式回传（完美支持 SSE streaming），返回上游 HTTP 状态码。
/// 采用短读超时轮询 `stop` 标志，并追踪空闲超时与提前 EOF/截断。
pub(crate) fn proxy_to_backend(
    client: &mut TcpStream,
    head: &ParsedRequestHead,
    body: &[u8],
    backend_port: &str,
    default_bearer: Option<&str>,
    stop: &AtomicBool,
) -> Result<u16, String> {
    const UPSTREAM_READ_POLL: Duration = Duration::from_secs(2);
    const UPSTREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(600);
    let addr = format!("127.0.0.1:{}", backend_port.trim());
    let sock_addr: std::net::SocketAddr = addr
        .parse()
        .map_err(|e| format!("invalid backend addr {}: {}", addr, e))?;
    let mut upstream = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(5))
        .map_err(|e| format!("connect {} failed: {}", addr, e))?;
    let _ = upstream.set_nodelay(true);
    let _ = upstream.set_read_timeout(Some(UPSTREAM_READ_POLL));
    let _ = upstream.set_write_timeout(Some(Duration::from_secs(30)));

    let mut req_buf = String::with_capacity(512);
    req_buf.push_str(&format!("{} {} HTTP/1.1\r\n", head.method, head.path));
    req_buf.push_str(&format!("Host: 127.0.0.1:{}\r\n", backend_port.trim()));
    req_buf.push_str("Connection: close\r\n");

    let force_bearer = default_bearer
        .map(|t| t.trim().replace(['\r', '\n'], ""))
        .filter(|t| !t.is_empty());
    let conn_tokens: Vec<String> = head
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("connection"))
        .flat_map(|(_, v)| v.split(','))
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    for (k, v) in &head.headers {
        if k.eq_ignore_ascii_case("host")
            || k.eq_ignore_ascii_case("connection")
            || k.eq_ignore_ascii_case("keep-alive")
            || k.eq_ignore_ascii_case("proxy-connection")
            || k.eq_ignore_ascii_case("te")
            || k.eq_ignore_ascii_case("trailer")
            || k.eq_ignore_ascii_case("upgrade")
            || k.eq_ignore_ascii_case("content-length")
            || k.eq_ignore_ascii_case("transfer-encoding")
            || k.eq_ignore_ascii_case("expect")
            || conn_tokens.iter().any(|t| k.eq_ignore_ascii_case(t))
        {
            continue;
        }
        // 剥离客户端用于路由器入站鉴权的 Authorization / X-Api-Key，避免向无鉴权本地后端泄漏路由 Key；
        // 若后端要求固定/独立 API Key，统一由下方 force_bearer 覆盖注入。
        if k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("x-api-key") {
            continue;
        }
        req_buf.push_str(&format!("{}: {}\r\n", k, v));
    }
    if let Some(ref tok) = force_bearer {
        req_buf.push_str(&format!("Authorization: Bearer {}\r\n", tok));
    }
    if !body.is_empty() || matches!(head.method.as_str(), "POST" | "PUT" | "PATCH") {
        req_buf.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req_buf.push_str("\r\n");

    const COMBINED_WRITE_THRESHOLD: usize = 64 * 1024;
    if body.is_empty() {
        upstream.write_all(req_buf.as_bytes())
    } else if req_buf.len() + body.len() <= COMBINED_WRITE_THRESHOLD {
        let mut full = Vec::with_capacity(req_buf.len() + body.len());
        full.extend_from_slice(req_buf.as_bytes());
        full.extend_from_slice(body);
        upstream.write_all(&full)
    } else {
        upstream
            .write_all(req_buf.as_bytes())
            .and_then(|_| upstream.write_all(body))
    }
    .and_then(|_| upstream.flush())
    .map_err(|e| format!("write upstream failed: {}", e))?;

    let mut chunk = [0u8; 4096];
    let mut status_code: u16 = 200;
    let mut first_chunk = true;
    let mut truncated = false;
    let mut last_progress = Instant::now();
    let mut status_buf: Vec<u8> = Vec::with_capacity(64);
    let mut status_parsed = false;
    let mut skipping_1xx_body = false;
    let mut sep_tail: Vec<u8> = Vec::with_capacity(3);
    let mut resp_hdr_done = false;
    let mut resp_hdr_buf: Vec<u8> = Vec::with_capacity(512);
    let mut expected_content_length: Option<usize> = None;
    let mut received_body_bytes: usize = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            truncated = true;
            break;
        }
        match upstream.read(&mut chunk) {
            Ok(0) => {
                if let Some(cl) = expected_content_length {
                    if received_body_bytes < cl {
                        truncated = true;
                    }
                }
                break;
            }
            Ok(n) => {
                first_chunk = false;
                last_progress = Instant::now();
                let mut slice = &chunk[..n];
                if !resp_hdr_done {
                    let prev_len = resp_hdr_buf.len();
                    let take = (MAX_HEADER_BYTES.saturating_sub(prev_len)).min(slice.len());
                    resp_hdr_buf.extend_from_slice(&slice[..take]);
                    let mut search_start = prev_len.saturating_sub(3);
                    loop {
                        let Some(rel) = resp_hdr_buf[search_start..]
                            .windows(4)
                            .position(|w| w == b"\r\n\r\n")
                        else {
                            if resp_hdr_buf.len() >= MAX_HEADER_BYTES {
                                resp_hdr_done = true;
                                resp_hdr_buf.clear();
                            }
                            break;
                        };
                        let hdr_end = search_start + rel;
                        let code = {
                            let hdr_str = String::from_utf8_lossy(&resp_hdr_buf[..hdr_end]);
                            hdr_str
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .and_then(|s| s.parse::<u16>().ok())
                        };
                        if let Some(c) = code {
                            if (100..200).contains(&c) {
                                let rem = resp_hdr_buf.split_off(hdr_end + 4);
                                resp_hdr_buf = rem;
                                search_start = 0;
                                continue;
                            }
                            let hdr_str = String::from_utf8_lossy(&resp_hdr_buf[..hdr_end]);
                            status_code = c;
                            status_parsed = true;
                            resp_hdr_done = true;
                            if !headers_have_chunked(&hdr_str) {
                                expected_content_length = hdr_str.lines().skip(1).find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                });
                            }
                            received_body_bytes = resp_hdr_buf.len().saturating_sub(hdr_end + 4);
                            if take < slice.len() {
                                received_body_bytes =
                                    received_body_bytes.saturating_add(slice.len() - take);
                            }
                            resp_hdr_buf.clear();
                            break;
                        } else {
                            resp_hdr_done = true;
                            resp_hdr_buf.clear();
                            break;
                        }
                    }
                } else {
                    received_body_bytes = received_body_bytes.saturating_add(n);
                }
                if !status_parsed {
                    while !slice.is_empty() && !status_parsed {
                        if skipping_1xx_body {
                            // 仅拼接上一包最多 3 字节尾部与当前包查找首个 \r\n\r\n，正确处理跨 read() 边界
                            let tail_len = sep_tail.len();
                            let mut combined = Vec::with_capacity(tail_len + slice.len());
                            combined.extend_from_slice(&sep_tail);
                            combined.extend_from_slice(slice);
                            if let Some(pos) = combined.windows(4).position(|w| w == b"\r\n\r\n") {
                                skipping_1xx_body = false;
                                sep_tail.clear();
                                status_buf.clear();
                                let advance = (pos + 4).saturating_sub(tail_len);
                                slice = &slice[advance.min(slice.len())..];
                                continue;
                            } else {
                                sep_tail.clear();
                                let keep = combined.len().min(3);
                                sep_tail.extend_from_slice(&combined[combined.len() - keep..]);
                                break;
                            }
                        }
                        let take = (64 - status_buf.len()).min(slice.len());
                        status_buf.extend_from_slice(&slice[..take]);
                        if status_buf.len() >= 64 || status_buf.contains(&b'\n') {
                            let head_preview = String::from_utf8_lossy(&status_buf);
                            if let Some(code) = head_preview
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .and_then(|s| s.parse::<u16>().ok())
                            {
                                if (100..200).contains(&code) {
                                    // 跳过 100 Continue / 103 Early Hints 等临时响应头，等待真实状态码
                                    skipping_1xx_body = true;
                                    status_buf.clear();
                                    sep_tail.clear();
                                    continue;
                                }
                                status_code = code;
                            }
                            status_parsed = true;
                        } else {
                            break;
                        }
                    }
                }
                if client.write_all(&chunk[..n]).is_err() || client.flush().is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                if last_progress.elapsed() >= UPSTREAM_IDLE_TIMEOUT {
                    truncated = true;
                    break;
                }
                continue;
            }
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    if first_chunk {
        return Err("Upstream closed connection without sending HTTP response".into());
    }
    if !status_parsed && !status_buf.is_empty() {
        let head_preview = String::from_utf8_lossy(&status_buf);
        if let Some(code) = head_preview
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
        {
            status_code = code;
        }
    }
    if truncated && (200..300).contains(&status_code) {
        return Ok(502);
    }
    Ok(status_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_model(name: &str, path: &str, engine: &str) -> LlamaModel {
        LlamaModel {
            name: name.to_string(),
            path: path.to_string(),
            engine: engine.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn test_extract_requested_model() {
        assert_eq!(
            extract_requested_model(br#"{"model":"Qwen3-30B","messages":[]}"#).as_deref(),
            Some("Qwen3-30B")
        );
        assert_eq!(extract_requested_model(br#"{"messages":[]}"#), None);
        assert_eq!(extract_requested_model(b"not json"), None);
    }

    #[test]
    fn test_resolve_target_model_priority() {
        let models = vec![
            mk_model("Qwen4-35B-A3B", "E:/models/Qwen4-35B-A3B-IQ3.gguf", "strata"),
            mk_model("Gemma-4-26B", "E:/models/gemma-4-26b.gguf", "llama"),
        ];
        assert_eq!(
            resolve_target_model(&models, Some("gemma-4-26b"), None).map(|m| m.name.as_str()),
            Some("Gemma-4-26B")
        );
        assert_eq!(
            resolve_target_model(&models, Some("Qwen4-35B-A3B-IQ3"), None).map(|m| m.name.as_str()),
            Some("Qwen4-35B-A3B")
        );
        let win_models = vec![mk_model(
            "WinModel",
            r"E:\models\Qwen4-35B-A3B-IQ3.gguf",
            "strata",
        )];
        assert_eq!(
            resolve_target_model(&win_models, Some("Qwen4-35B-A3B-IQ3"), None)
                .map(|m| m.name.as_str()),
            Some("WinModel")
        );
        assert_eq!(
            resolve_target_model(&models, Some("qwen4"), None).map(|m| m.name.as_str()),
            Some("Qwen4-35B-A3B")
        );
        assert_eq!(
            resolve_target_model(&models, Some("auto"), Some("Gemma-4-26B")).map(|m| m.name.as_str()),
            Some("Gemma-4-26B")
        );
        assert_eq!(
            resolve_target_model(&models, Some("nonexistent"), None),
            None
        );
    }

    #[test]
    fn test_resolve_target_model_prefers_unique_prefix_over_substring() {
        let models = vec![
            mk_model("My-Qwen4-35B", "E:/models/a.gguf", "strata"),
            mk_model("Qwen4-35B-A3B", "E:/models/b.gguf", "strata"),
            mk_model("Gemma-4-26B", "E:/models/c.gguf", "llama"),
        ];
        // "qwen4" 是两个子串，但只有 "Qwen4-35B-A3B" 是前缀，应命中前缀而非 404
        assert_eq!(
            resolve_target_model(&models, Some("qwen4"), None).map(|m| m.name.as_str()),
            Some("Qwen4-35B-A3B")
        );
        // 仍只有一个前缀命中时，同样优先于子串
        assert_eq!(
            resolve_target_model(&models, Some("qwen4-35b"), None).map(|m| m.name.as_str()),
            Some("Qwen4-35B-A3B")
        );
        // 多个前缀命中时拒绝歧义
        let ambiguous = vec![
            mk_model("Qwen4-35B-A3B", "E:/models/b.gguf", "strata"),
            mk_model("Qwen4-35B-B4B", "E:/models/d.gguf", "strata"),
        ];
        assert_eq!(resolve_target_model(&ambiguous, Some("qwen4-35b"), None), None);
        // 唯一子串回退仍然有效
        assert_eq!(
            resolve_target_model(&models, Some("35B-A3B"), None).map(|m| m.name.as_str()),
            Some("Qwen4-35B-A3B")
        );
    }

    #[test]
    fn test_cors_allow_origin_only_for_same_or_loopback() {
        let hdr = |origin: Option<&str>, host: &str| -> Vec<(String, String)> {
            let mut v = vec![("host".to_string(), host.to_string())];
            if let Some(o) = origin {
                v.push(("origin".to_string(), o.to_string()));
            }
            v
        };
        assert_eq!(cors_allow_origin(&hdr(None, "192.168.1.10:8899")), None);
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://192.168.1.10:8899"), "192.168.1.10:8899")),
            Some("http://192.168.1.10:8899".to_string())
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://localhost:8188"), "127.0.0.1:8899")),
            Some("http://localhost:8188".to_string())
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://127.0.0.1:8188"), "127.0.0.1:8899")),
            Some("http://127.0.0.1:8188".to_string())
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://[::1]:8188"), "127.0.0.1:8899")),
            Some("http://[::1]:8188".to_string())
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("https://evil.example"), "192.168.1.10:8899")),
            None
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://127.evil.example"), "192.168.1.10:8899")),
            None
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://[::1].evil.example"), "192.168.1.10:8899")),
            None
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://localhost:8080@evil.com"), "127.0.0.1:8899")),
            None
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://127.0.0.1:8080@evil.com"), "127.0.0.1:8899")),
            None
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://[::1]:8080@evil.com"), "127.0.0.1:8899")),
            None
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://[::1]:evil"), "127.0.0.1:8899")),
            None
        );
        assert_eq!(
            cors_allow_origin(&hdr(Some("http://[::1]:0"), "127.0.0.1:8899")),
            None
        );
    }

    #[test]
    fn router_connection_permits_are_bounded_and_released() {
        let inner = Arc::new(RouterInner::new());
        let permits: Vec<_> = (0..MAX_ROUTER_CLIENTS)
            .map(|_| RouterClientPermit::try_acquire(&inner).expect("permit within configured cap"))
            .collect();
        assert_eq!(inner.client_connections.load(Ordering::Acquire), MAX_ROUTER_CLIENTS);
        assert!(RouterClientPermit::try_acquire(&inner).is_none());
        drop(permits);
        assert_eq!(inner.client_connections.load(Ordering::Acquire), 0);
        assert!(RouterClientPermit::try_acquire(&inner).is_some());

        let mut body_permit = RouterBodyPermit::new(&inner);
        assert!(body_permit.try_reserve(MAX_BUFFERED_REQUEST_BYTES));
        assert!(!body_permit.try_reserve(1));
        assert_eq!(inner.buffered_request_bytes.load(Ordering::Acquire), MAX_BUFFERED_REQUEST_BYTES);
        drop(body_permit);
        assert_eq!(inner.buffered_request_bytes.load(Ordering::Acquire), 0);
    }

    #[test]
    fn test_try_decode_chunked_bytes() {
        let raw = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(try_decode_chunked_bytes(raw).as_deref(), Some(b"hello world".as_slice()));
        let incomplete = b"5\r\nhel";
        assert_eq!(decode_chunked_bytes(incomplete, MAX_BODY_BYTES), ChunkDecode::NeedMore);
        // 恶意超大十六进制 chunk 长度（release 下若无 checked_add 会整数回绕并越界 panic）
        let overflow = b"ffffffffffffffff\r\nabc\r\n0\r\n\r\n";
        assert_eq!(decode_chunked_bytes(overflow, MAX_BODY_BYTES), ChunkDecode::Invalid);
        // 非法十六进制（含前导 '+' 号）应立即 Invalid 而非 NeedMore 或误解析
        let garbage = b"ZZZZ\r\nhello\r\n0\r\n\r\n";
        assert_eq!(decode_chunked_bytes(garbage, MAX_BODY_BYTES), ChunkDecode::Invalid);
        let plus_sign = b"+5\r\nhello\r\n0\r\n\r\n";
        assert_eq!(decode_chunked_bytes(plus_sign, MAX_BODY_BYTES), ChunkDecode::Invalid);
        let mut cr_plus = ChunkedReader::new(&plus_sign[..]);
        let mut tmp = [0u8; 8];
        assert_eq!(cr_plus.read(&mut tmp).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        // 0 长度终止块尾部未以 CRLF 结束不得误判为 Complete
        assert_eq!(decode_chunked_bytes(b"5\r\nhello\r\n0\r\nXX", MAX_BODY_BYTES), ChunkDecode::NeedMore);
        assert_eq!(decode_chunked_bytes(b"5\r\nhello\r\n0\r\n\rX", MAX_BODY_BYTES), ChunkDecode::Invalid);
        // 含 HTTP Trailer 时应等到 \r\n\r\n 才算完整
        assert_eq!(decode_chunked_bytes(b"5\r\nhello\r\n0\r\nX-Foo: bar\r\n", MAX_BODY_BYTES), ChunkDecode::NeedMore);
        assert_eq!(
            decode_chunked_bytes(b"5\r\nhello\r\n0\r\nX-Foo: bar\r\n\r\n", MAX_BODY_BYTES),
            ChunkDecode::Complete(b"hello".to_vec())
        );
    }

    #[test]
    fn test_chunked_reader_preserves_partial_line_across_timeouts() {
        struct FlakyReader {
            data: &'static [u8],
            pos: usize,
            fail_next: bool,
        }
        impl Read for FlakyReader {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.pos >= self.data.len() {
                    return Ok(0);
                }
                if self.fail_next {
                    self.fail_next = false;
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timeout"));
                }
                self.fail_next = true;
                buf[0] = self.data[self.pos];
                self.pos += 1;
                Ok(1)
            }
        }
        let flaky = FlakyReader {
            data: b"5\r\nhello\r\n6\r\n world\r\n0\r\nX-Trail: 1\r\n\r\n",
            pos: 0,
            fail_next: false,
        };
        let mut cr = ChunkedReader::new(flaky);
        let mut out = Vec::new();
        let mut tmp = [0u8; 4];
        loop {
            match cr.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&tmp[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(e) => panic!("unexpected error: {}", e),
            }
        }
        assert_eq!(out, b"hello world");
    }

    #[test]
    fn test_chunked_reader_rejects_bad_or_truncated_crlf() {
        // 块数据后缺少 CRLF 应返回 InvalidData 而非静默吞掉
        let bad_term = b"5\r\nhelloXX\r\n0\r\n\r\n";
        let mut cr = ChunkedReader::new(&bad_term[..]);
        let mut buf = [0u8; 16];
        let n = cr.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"hello");
        let err = cr.read(&mut buf).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);

        // 块数据后直接截断（无 CRLF）应返回 UnexpectedEof
        let trunc = b"5\r\nhello";
        let mut cr2 = ChunkedReader::new(&trunc[..]);
        let n2 = cr2.read(&mut buf).unwrap();
        assert_eq!(&buf[..n2], b"hello");
        let err2 = cr2.read(&mut buf).unwrap_err();
        assert_eq!(err2.kind(), std::io::ErrorKind::UnexpectedEof);

        // 超长 chunk-size/trailer 行（>1024 字节无换行）应报错而非截断成两行破坏分块帧
        let mut overlong = vec![b'a'; 1025];
        overlong.extend_from_slice(b"\r\n");
        let mut cr3 = ChunkedReader::new(&overlong[..]);
        let err3 = cr3.read(&mut buf).unwrap_err();
        assert_eq!(err3.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn chunked_reader_tracks_completion_and_rejects_excessive_tiny_chunks() {
        let mut complete = ChunkedReader::new(&b"3\r\nabc\r\n0\r\n\r\n"[..]);
        // 空缓冲区读取应按 std::io::Read 约定返回 Ok(0)，不得误判为流截断
        assert_eq!(complete.read(&mut []).unwrap(), 0);
        assert!(!complete.is_complete());
        let mut body = Vec::new();
        complete.read_to_end(&mut body).unwrap();
        assert_eq!(body, b"abc");
        assert!(complete.is_complete());

        let mut truncated = ChunkedReader::new(&b"1\r\na\r\n"[..]);
        let mut one = [0u8; 8];
        assert_eq!(truncated.read(&mut one).unwrap(), 1);
        assert_eq!(truncated.read(&mut one).unwrap(), 0);
        assert!(!truncated.is_complete());

        // 0 块末尾仅收到半截 \r 即 EOF，不得误判为完整
        let mut half_crlf = ChunkedReader::new(&b"1\r\na\r\n0\r\n\r"[..]);
        let mut half_body = Vec::new();
        half_crlf.read_to_end(&mut half_body).unwrap();
        assert_eq!(half_body, b"a");
        assert!(!half_crlf.is_complete());

        let mut raw = Vec::new();
        for _ in 0..=MAX_CHUNK_COUNT {
            raw.extend_from_slice(b"1\r\nx\r\n");
        }
        raw.extend_from_slice(b"0\r\n\r\n");
        let mut excessive = ChunkedReader::new(std::io::Cursor::new(raw));
        let error = excessive.read_to_end(&mut Vec::new()).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn test_http_status_ready_checks_status_line_only() {
        assert!(http_status_ready("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"));
        assert!(http_status_ready("HTTP/1.1 401 Unauthorized\r\n"));
        assert!(http_status_ready("HTTP/1.1 403 Forbidden\r\n"));
        assert!(!http_status_ready("HTTP/1.1 503 Service Unavailable\r\nX-Info: 200 ok\r\n"));
        assert!(!http_status_ready(""));
    }

    #[test]
    fn test_parse_model_with_preset_and_apply() {
        assert_eq!(parse_model_with_preset("Qwen4-35B@longctx"), ("Qwen4-35B", Some("longctx")));
        assert_eq!(parse_model_with_preset("Qwen4-35B@fast"), ("Qwen4-35B", Some("fast")));
        assert_eq!(parse_model_with_preset("Qwen4-35B"), ("Qwen4-35B", None));

        let mut m = mk_model("Qwen4-35B", "E:/models/Qwen4.gguf", "strata");
        assert!(apply_router_preset(&mut m, "longctx", &[]));
        assert_eq!(m.params.ctx, "256k");
        assert_eq!(m.params.kv, "q4_0");

        let mut m2 = mk_model("Gemma-4", "E:/models/gemma.gguf", "llama");
        assert!(apply_router_preset(&mut m2, "fast", &[]));
        assert_eq!(m2.params.ctx, "32768");
        assert_eq!(m2.params.kv, "q8_0");
        assert_eq!(m2.params.ngl, "99");

        // 自定义预设套用时应保留模型专属伴随文件与 API Key
        let mut m3 = mk_model("Qwen4-Custom", "E:/models/qwen4.gguf", "llama");
        m3.params.shard = "E:/models/ngram.gguf".into();
        m3.params.ple_gguf = "E:/models/ple.gguf".into();
        m3.params.ngram = "E:/models/ng.gguf".into();
        m3.params.api_key = "sk-model-secret".into();
        let custom = vec![TunePreset {
            name: "my128k".into(),
            engine: "llama".into(),
            params: crate::model_store::ModelParams {
                ctx: "131072".into(),
                kv: "q4_0".into(),
                ..Default::default()
            },
        }];
        assert!(apply_router_preset(&mut m3, "my128k", &custom));
        assert_eq!(m3.params.ctx, "131072");
        assert_eq!(m3.params.shard, "E:/models/ngram.gguf");
        assert_eq!(m3.params.ple_gguf, "E:/models/ple.gguf");
        assert_eq!(m3.params.ngram, "E:/models/ng.gguf");
        assert_eq!(m3.params.api_key, "sk-model-secret");

        // 自定义预设未指定 api_key/no_api_key 时，应保留原模型的 --no-api-key 设置
        let mut m4 = mk_model("Strata-NoAuth", "E:/models/qwen4.strata", "strata");
        m4.params.no_api_key = true;
        let custom_s = vec![TunePreset {
            name: "s256k".into(),
            engine: "strata".into(),
            params: crate::model_store::ModelParams {
                ctx: "256k".into(),
                ..Default::default()
            },
        }];
        assert!(apply_router_preset(&mut m4, "s256k", &custom_s));
        assert_eq!(m4.params.ctx, "256k");
        assert!(m4.params.no_api_key);
    }

    #[test]
    fn test_build_models_list_json() {
        let models = vec![
            mk_model("M1", "a.gguf", "llama"),
            mk_model("M2", "b.strata", "strata"),
        ];
        let s = build_models_list_json(&models);
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["object"], "list");
        assert_eq!(v["data"].as_array().unwrap().len(), 2);
        assert_eq!(v["data"][0]["id"], "M1");
        assert_eq!(v["data"][0]["owned_by"], "llama.cpp");
        assert_eq!(v["data"][1]["id"], "M2");
        assert_eq!(v["data"][1]["owned_by"], "strata");
    }

    #[test]
    fn test_proxy_to_backend_streaming_roundtrip() {
        // 起一个本地 mock 后端，验证 proxy_to_backend 原样透传 SSE、剥离 Expect，
        // 且后端要求鉴权时强制覆盖客户端的占位 Authorization（如 Bearer not-needed）。
        let backend = TcpListener::bind("127.0.0.1:0").unwrap();
        let backend_port = backend.local_addr().unwrap().port().to_string();
        let srv = std::thread::spawn(move || {
            let (mut s, _) = backend.accept().unwrap();
            let mut req = [0u8; 2048];
            let n = s.read(&mut req).unwrap();
            let req_str = String::from_utf8_lossy(&req[..n]).to_string();
            assert!(req_str.contains("Authorization: Bearer sk-test-123"));
            assert!(!req_str.contains("not-needed"));
            assert!(!req_str.to_ascii_lowercase().contains("expect:"));
            assert!(req_str.contains(r#"{"model":"M1"}"#));
            let _ = s.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"ok\":true}\n\n",
            );
            let _ = s.flush();
        });

        let front = TcpListener::bind("127.0.0.1:0").unwrap();
        let front_addr = front.local_addr().unwrap();
        let bp = backend_port.clone();
        let proxy_t = std::thread::spawn(move || {
            let (mut c, _) = front.accept().unwrap();
            let head = ParsedRequestHead {
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                headers: vec![
                    ("Content-Type".into(), "application/json".into()),
                    ("Authorization".into(), "Bearer not-needed".into()),
                    ("Expect".into(), "100-continue".into()),
                ],
                content_length: 14,
                is_chunked: false,
            };
            let stop = AtomicBool::new(false);
            proxy_to_backend(
                &mut c,
                &head,
                br#"{"model":"M1"}"#,
                &bp,
                Some("sk-test-123"),
                &stop,
            )
            .unwrap();
        });

        let mut client = TcpStream::connect(front_addr).unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).unwrap();
        assert!(resp.contains("200 OK"));
        assert!(resp.contains("data: {\"ok\":true}"));

        proxy_t.join().unwrap();
        srv.join().unwrap();
    }

    #[test]
    fn test_router_clear_active_resident_and_all() {
        let h = RouterHandle::new();
        {
            let mut act = h.inner.active.lock().unwrap();
            *act = Some(ActiveBackend {
                model_name: "MainModel".into(),
                preset_tag: Some("fast".into()),
                port: "8092".into(),
                last_used: Instant::now(),
                generation: 1,
                in_flight: 0,
            });
            let mut res = h.inner.resident_presets.lock().unwrap();
            res.insert("embed-small".into(), Some("fast".into()));
            res.insert("rerank-mini".into(), None);
        }

        // clear_active 只清主模型，保留常驻小模型档位
        h.clear_active();
        assert!(h.inner.active.lock().unwrap().is_none());
        assert_eq!(h.inner.resident_presets.lock().unwrap().len(), 2);

        // clear_resident 按不区分大小写只清目标常驻模型
        h.clear_resident("Embed-Small");
        {
            let res = h.inner.resident_presets.lock().unwrap();
            assert!(!res.contains_key("embed-small"));
            assert!(res.contains_key("rerank-mini"));
        }

        // clear_all 同时清空主模型与全部常驻模型
        {
            let mut act = h.inner.active.lock().unwrap();
            *act = Some(ActiveBackend {
                model_name: "MainModel".into(),
                preset_tag: None,
                port: "8092".into(),
                last_used: Instant::now(),
                generation: 2,
                in_flight: 0,
            });
        }
        h.clear_all();
        assert!(h.inner.active.lock().unwrap().is_none());
        assert!(h.inner.resident_presets.lock().unwrap().is_empty());
    }

    #[test]
    fn test_parse_http_head_rejects_colonless_header_and_zero_port() {
        assert!(parse_http_request_head("GET /v1/models HTTP/1.1\r\nMalformedHeaderLine").is_none());
        assert!(parse_http_request_head("POST /v1/chat HTTP/1.1\r\nContent-Length: +5").is_none());
        assert!(parse_http_request_head("GET /v1/models EXTRA HTTP/1.1\r\nHost: 127.0.0.1").is_none());
        assert!(parse_http_request_head("GET /v1/models HTTP/1.1\r\nX-Test: a\x00b").is_none());
        assert!(parse_http_request_head("GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1").is_some());

        let mut h = RouterHandle::new();
        h.reconcile(true, "0", false);
        assert!(!h.status().running);
        assert!(h.status().last_error.is_some());
    }

    #[test]
    fn test_resolve_backend_bearer_respects_no_api_key_and_precedence() {
        // llama.cpp：开启 no_api_key 时忽略残留的 model api_key 与 port_key
        let mut llama_no_auth = mk_model("L1", "a.gguf", "llama");
        llama_no_auth.params.no_api_key = true;
        llama_no_auth.params.api_key = "sk-stale".into();
        assert_eq!(
            resolve_backend_bearer(
                &llama_no_auth.params.api_key,
                llama_no_auth.params.no_api_key,
                false,
                "sk-global",
                Some("sk-port".into()),
                || Some("sk-preset".into())
            ),
            None
        );

        // llama.cpp：非法字符 api_key 回落到有效 port_key
        let mut llama_bad = mk_model("L2", "b.gguf", "llama");
        llama_bad.params.api_key = "bad key with space".into();
        assert_eq!(
            resolve_backend_bearer(&llama_bad.params.api_key, false, false, "", Some("sk-port-ok".into()), || None),
            Some("sk-port-ok".into())
        );

        // llama.cpp：有效 model api_key 优先于 port_key
        let mut llama_ok = mk_model("L3", "c.gguf", "llama");
        llama_ok.params.api_key = " sk-model-ok ".into();
        assert_eq!(
            resolve_backend_bearer(&llama_ok.params.api_key, false, false, "", Some("sk-port-ok".into()), || None),
            Some("sk-model-ok".into())
        );

        // Strata：全局密钥（去空白并校验）优先于 no_api_key
        let mut strata_no_auth = mk_model("S1", "s.strata", "strata");
        strata_no_auth.params.no_api_key = true;
        strata_no_auth.params.api_key = "sk-model".into();
        assert_eq!(
            resolve_backend_bearer(
                &strata_no_auth.params.api_key,
                strata_no_auth.params.no_api_key,
                true,
                "  sk-global-ok  ",
                Some("sk-port".into()),
                || Some("sk-preset".into())
            ),
            Some("sk-global-ok".into())
        );
        // Strata：全局密钥为空或非法且开启 no_api_key 时返回 None，且不触发 preset 查询
        assert_eq!(
            resolve_backend_bearer(
                &strata_no_auth.params.api_key,
                strata_no_auth.params.no_api_key,
                true,
                "bad global key",
                Some("sk-port".into()),
                || panic!("no_api_key should not invoke preset key lookup")
            ),
            None
        );

        // Strata：优先级 port_key > model.api_key > preset_key
        let mut strata_m = mk_model("S2", "s2.strata", "strata");
        strata_m.params.api_key = "sk-model".into();
        assert_eq!(
            resolve_backend_bearer(&strata_m.params.api_key, false, true, "", Some("sk-port".into()), || {
                Some("sk-preset".into())
            }),
            Some("sk-port".into())
        );
        assert_eq!(
            resolve_backend_bearer(&strata_m.params.api_key, false, true, "", None, || Some("sk-preset".into())),
            Some("sk-model".into())
        );
        strata_m.params.api_key.clear();
        assert_eq!(
            resolve_backend_bearer(&strata_m.params.api_key, false, true, "", None, || Some("sk-preset".into())),
            Some("sk-preset".into())
        );
    }

    #[test]
    fn test_apply_router_preset_fallback_to_llama_and_strata_v0230_aliases() {
        let mut m = mk_model("Qwen4-35B", "E:/models/Qwen4-35B.gguf", "strata");
        assert!(apply_router_preset(&mut m, "offload", &[]));
        assert_eq!(m.params.ctx, "64k");
        assert_eq!(m.params.kv, "q4_0");
        // Strata 0.2.34：Qwen4 固定主引擎，推荐预设不再写已退役的 qwen4_route，只保留 RAM 预留兜底
        assert!(m.params.qwen4_route.is_empty(), "旧路由不得再被预设写入");
        assert_eq!(m.params.ram_keep_gib, "4");

        assert!(apply_router_preset(&mut m, "dflash2", &[]));
        assert_eq!(m.params.drafting, "dflash2");
        m.params.drafting.clear();
        assert!(apply_router_preset(&mut m, "dflash", &[]));
        assert_eq!(m.params.drafting, "dflash2");

        // 回落到 llama.cpp 后再应用 @fast，应套用 llama.cpp 预设（kv=q8_0）而不是 Strata 预设（kv=int8）
        let mut fb = m.prepare_llama_fallback_clone();
        assert_eq!(script::resolve_engine(&fb), "llama");
        assert!(apply_router_preset(&mut fb, "fast", &[]));
        assert_eq!(fb.params.kv, "q8_0");
        assert_eq!(fb.params.ctx, "32768");
    }

    #[test]
    fn test_strip_model_preset_in_json_body_normalizes_preset_suffix() {
        let raw = br#"{"model":"Qwen4-35B@fast","messages":[{"role":"user","content":"hi"}]}"#;
        let out = strip_model_preset_in_json_body(raw, "Qwen4-35B").expect("rewritten body");
        let parsed: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["model"].as_str(), Some("Qwen4-35B"));
        assert!(strip_model_preset_in_json_body(raw, "Qwen4-35B@fast").is_none());
    }

    #[test]
    fn test_check_inbound_auth_rules() {
        let none: Vec<(String, String)> = vec![];
        let bearer_ok = vec![("Authorization".into(), "Bearer sk-test-123".into())];
        let bearer_bad = vec![("Authorization".into(), "Bearer sk-wrong".into())];
        let bearer_lower = vec![("authorization".into(), "bearer sk-test-123".into())];
        let x_ok = vec![("X-Api-Key".into(), "sk-test-123".into())];
        let x_bad = vec![("x-api-key".into(), "sk-nope".into())];

        // 本机模式未设置 Key -> 放行
        assert!(check_inbound_auth(&none, "", false).is_ok());
        // LAN 模式未设置 Key -> 拒绝（fail-closed）
        assert!(check_inbound_auth(&none, "", true).is_err());
        // 配置了 Key -> 必须匹配 Bearer 或 x-api-key
        assert!(check_inbound_auth(&none, "sk-test-123", false).is_err());
        assert!(check_inbound_auth(&bearer_bad, "sk-test-123", true).is_err());
        assert!(check_inbound_auth(&x_bad, "sk-test-123", true).is_err());
        assert!(check_inbound_auth(&bearer_ok, "sk-test-123", true).is_ok());
        assert!(check_inbound_auth(&bearer_lower, "sk-test-123", true).is_ok());
        assert!(check_inbound_auth(&x_ok, "sk-test-123", true).is_ok());
        // 非 ASCII UTF-8 Authorization 不得按字节切 7 引发 panic；HTAB 分隔应正常识别
        let non_ascii = vec![("Authorization".into(), "éééé".into())];
        assert!(check_inbound_auth(&non_ascii, "sk-test-123", true).is_err());
        let htab_ok = vec![("Authorization".into(), "Bearer\tsk-test-123".into())];
        assert!(check_inbound_auth(&htab_ok, "sk-test-123", true).is_ok());
    }

    #[test]
    fn test_body_read_error_response_formats() {
        assert!(body_read_error_response(BodyReadError::Disconnected, false).is_none());
        let (c413, s413, j413) = body_read_error_response(BodyReadError::PayloadTooLarge, false).unwrap();
        assert_eq!(c413, 413);
        assert!(s413.starts_with("413 "));
        let v413: serde_json::Value = serde_json::from_str(&j413).unwrap();
        assert_eq!(v413["error"]["code"], "payload_too_large");

        let (c503, s503, j503) = body_read_error_response(BodyReadError::Overloaded, true).unwrap();
        assert_eq!(c503, 503);
        assert!(s503.starts_with("503 "));
        let v503: serde_json::Value = serde_json::from_str(&j503).unwrap();
        assert_eq!(v503["type"], "error");
        assert_eq!(v503["error"]["type"], "overloaded_error");

        let (c400, _, j400) = body_read_error_response(BodyReadError::BadRequest, false).unwrap();
        assert_eq!(c400, 400);
        let v400: serde_json::Value = serde_json::from_str(&j400).unwrap();
        assert_eq!(v400["error"]["code"], "invalid_chunked_body");
    }

    #[test]
    fn test_handle_client_inbound_auth_http_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let port = addr.port().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let inner = Arc::new(RouterInner::new());
        {
            let mut g = inner.snapshot.lock().unwrap();
            g.api_key = "sk-lan-secret".into();
            g.lan_share = true;
            g.models.push(mk_model("DemoModel", "demo.gguf", "llama"));
        }
        let handle = std::thread::spawn({
            let stop = Arc::clone(&stop);
            let inner = Arc::clone(&inner);
            let port = port.clone();
            move || {
                for _ in 0..4 {
                    let (sock, _) = listener.accept().unwrap();
                    handle_client(sock, Arc::clone(&inner), Arc::clone(&stop), &port);
                }
            }
        });
        let send_req = |raw: &str| -> String {
            let mut c = TcpStream::connect(addr).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            c.write_all(raw.as_bytes()).unwrap();
            let mut buf = String::new();
            c.read_to_string(&mut buf).unwrap();
            buf
        };
        // 1) /health 免鉴权
        let r_health = send_req("GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(r_health.starts_with("HTTP/1.1 200 OK"), "{r_health}");
        // 2) /v1/models 无 Key -> 401
        let r_unauth = send_req("GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(r_unauth.starts_with("HTTP/1.1 401 Unauthorized"), "{r_unauth}");
        // 3) /v1/models 正确 Bearer -> 200
        let r_ok = send_req(
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer sk-lan-secret\r\n\r\n",
        );
        assert!(r_ok.starts_with("HTTP/1.1 200 OK"), "{r_ok}");
        assert!(r_ok.contains("DemoModel"), "{r_ok}");
        // 4) /v1/messages 无 Key -> Anthropic 格式 401
        let r_anth = send_req(
            "POST /v1/messages HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}",
        );
        assert!(r_anth.starts_with("HTTP/1.1 401 Unauthorized"), "{r_anth}");
        assert!(r_anth.contains("authentication_error"), "{r_anth}");
        handle.join().unwrap();
    }

    #[test]
    fn test_apply_router_preset_sanitizes_strata_retired_and_invalid_fields() {
        let mut m = LlamaModel {
            name: "Q4".into(),
            path: "/tmp/q4.strata".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        m.params.qwen4_route = "0".into();
        m.params.mtp = "/bad/path/q4.mtp.gguf".into();
        let custom = vec![TunePreset {
            name: "LegacyStrata".into(),
            engine: "strata".into(),
            params: crate::model_store::ModelParams {
                ctx: "64k".into(),
                qwen4_route: "1".into(),
                reasoning_effort: "medium".into(),
                ..Default::default()
            },
        }];
        assert!(apply_router_preset(&mut m, "LegacyStrata", &custom));
        assert!(m.params.qwen4_route.is_empty());
        assert_eq!(m.params.reasoning_effort, "high");
        assert!(m.params.mtp.is_empty());

        m.params.qwen4_route = "0".into();
        assert!(apply_router_preset(&mut m, "think", &[]));
        assert!(m.params.qwen4_route.is_empty());
        assert_eq!(m.params.reasoning, "on");
    }

    #[test]
    fn test_normalize_strata_request_body_maps_effort_levels() {
        for (raw, expected) in [
            ("none", "off"),
            ("minimal", "low"),
            ("medium", "high"),
            ("max", "xhigh"),
            ("MEDIUM", "high"),
            ("HIGH", "high"),
            (" low ", "low"),
            ("OFF", "off"),
            (" XHigh ", "xhigh"),
        ] {
            let body = serde_json::json!({"model": "q4", "reasoning_effort": raw}).to_string();
            let out = normalize_strata_request_body(body.as_bytes()).expect("should normalize");
            let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
            assert_eq!(v["reasoning_effort"], expected, "raw={raw}");
        }
        for keep in ["off", "low", "high", "xhigh"] {
            let body = serde_json::json!({"model": "q4", "reasoning_effort": keep}).to_string();
            assert!(normalize_strata_request_body(body.as_bytes()).is_none());
        }
        let out_top = normalize_strata_request_body(br#"{"model":"q4","enable_thinking":false}"#)
            .expect("enable_thinking=false should inject reasoning_effort=off");
        let v_top: serde_json::Value = serde_json::from_slice(&out_top).unwrap();
        assert_eq!(v_top["reasoning_effort"], "off");

        let out_kw = normalize_strata_request_body(
            br#"{"model":"q4","chat_template_kwargs":{"enable_thinking":false}}"#,
        )
        .expect("chat_template_kwargs.enable_thinking=false should inject reasoning_effort=off");
        let v_kw: serde_json::Value = serde_json::from_slice(&out_kw).unwrap();
        assert_eq!(v_kw["reasoning_effort"], "off");

        assert!(normalize_strata_request_body(br#"{"model":"q4","enable_thinking":true}"#).is_none());
        assert!(normalize_strata_request_body(br#"{"model":"q4"}"#).is_none());
    }

    #[test]
    fn test_normalize_strata_request_body_for_model_v0244() {
        let nc = mk_model("NemoChonk-GSQ-RCO-IQ3_S", "nc.gguf", "strata");
        let nc_in = br#"{"model":"nc","repetition_penalty":1.1,"frequency_penalty":0.2,"presence_penalty":0.1,"logit_bias":{"1":2},"logprobs":true,"top_logprobs":3,"reasoning_effort":"xhigh"}"#;
        let nc_out: serde_json::Value =
            serde_json::from_slice(&normalize_strata_request_body_for_model(nc_in, &nc).unwrap())
                .unwrap();
        for k in [
            "repetition_penalty",
            "frequency_penalty",
            "presence_penalty",
            "logit_bias",
            "logprobs",
            "top_logprobs",
        ] {
            assert!(nc_out.get(k).is_none(), "NemoChonk 应剥离 {k}");
        }
        assert_eq!(nc_out["reasoning_effort"].as_str(), Some("max"));

        let gl = mk_model("Muse-Glimmer-1.5-30B-INT4-Q4_K", "glimmer.gguf", "strata");
        let gl_in = br#"{"model":"gl","logprobs":true,"logit_bias":{"1":2},"reasoning_effort":"medium"}"#;
        let gl_out: serde_json::Value =
            serde_json::from_slice(&normalize_strata_request_body_for_model(gl_in, &gl).unwrap())
                .unwrap();
        assert!(gl_out.get("logprobs").is_none());
        assert!(gl_out.get("logit_bias").is_none());
        assert_eq!(gl_out["reasoning_effort"].as_str(), Some("medium"));

        let ds = mk_model("DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S", "ds.gguf", "strata");
        let ds_in = br#"{"model":"ds","reasoning_effort":"off"}"#;
        let ds_out: serde_json::Value =
            serde_json::from_slice(&normalize_strata_request_body_for_model(ds_in, &ds).unwrap())
                .unwrap();
        assert_eq!(ds_out["reasoning_effort"].as_str(), Some("none"));
        assert!(normalize_strata_request_body_for_model(
            br#"{"model":"ds","reasoning_effort":"max"}"#,
            &ds
        )
        .is_none());

        let hy = mk_model("Hy4.1-flash-IQ2_CH", "hy4.gguf", "strata");
        let hy_out: serde_json::Value = serde_json::from_slice(
            &normalize_strata_request_body_for_model(
                br#"{"model":"hy","logprobs":true,"reasoning_effort":"xhigh"}"#,
                &hy,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(hy_out.get("logprobs").is_none());
        assert_eq!(hy_out["reasoning_effort"].as_str(), Some("max"));
        let hy_off: serde_json::Value = serde_json::from_slice(
            &normalize_strata_request_body_for_model(
                br#"{"model":"hy","reasoning_effort":"no_think"}"#,
                &hy,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(hy_off["reasoning_effort"].as_str(), Some("none"));
        let hy_disable: serde_json::Value = serde_json::from_slice(
            &normalize_strata_request_body_for_model(
                br#"{"model":"hy","enable_thinking":false}"#,
                &hy,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(hy_disable["reasoning_effort"].as_str(), Some("none"));

        // NemoChonk 关闭思考时应同步剥离 reasoning_budget，且重命名模型可通过 shape_override 生效
        let nc_off_out: serde_json::Value = serde_json::from_slice(
            &normalize_strata_request_body_for_model(
                br#"{"model":"nc","enable_thinking":false,"reasoning_budget":512}"#,
                &nc,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(nc_off_out.get("reasoning_budget").is_none());
        assert!(nc_off_out.get("reasoning_effort").is_none());

        let renamed = mk_model("my-custom-model", "custom.gguf", "strata");
        let renamed_out: serde_json::Value = serde_json::from_slice(
            &normalize_strata_request_body_for_model_with_shape(
                br#"{"model":"my-custom-model","reasoning_effort":"off","reasoning_budget":256,"repetition_penalty":1.2}"#,
                &renamed,
                Some("nemochonk"),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(renamed_out.get("reasoning_effort").is_none());
        assert!(renamed_out.get("reasoning_budget").is_none());
        assert!(renamed_out.get("repetition_penalty").is_none());
    }

    #[test]
    fn test_cors_allow_origin_rejects_non_http_schemes() {
        let hdr = |origin: &str, host: &str| -> Vec<(String, String)> {
            vec![
                ("host".to_string(), host.to_string()),
                ("origin".to_string(), origin.to_string()),
            ]
        };
        assert_eq!(cors_allow_origin(&hdr("file://localhost", "127.0.0.1:8000")), None);
        assert_eq!(cors_allow_origin(&hdr("chrome-extension://127.0.0.1", "127.0.0.1:8000")), None);
        assert_eq!(cors_allow_origin(&hdr("ftp://localhost:8000", "127.0.0.1:8000")), None);
        assert_eq!(cors_allow_origin(&hdr("javascript://localhost/%0aalert(1)", "127.0.0.1:8000")), None);
        assert_eq!(
            cors_allow_origin(&hdr("HTTPS://localhost:8000", "127.0.0.1:8000")),
            Some("HTTPS://localhost:8000".to_string())
        );
    }

    #[test]
    fn test_is_allowed_proxy_path_allowlist_and_traversal() {
        for allowed in [
            "/v1/chat/completions",
            "/v1/messages",
            "/v1/messages/count_tokens",
            "/messages",
            "/v1/completions",
            "/v1/embeddings",
            "/v1/responses",
        ] {
            assert!(is_allowed_proxy_path(allowed), "should allow {allowed}");
        }
        for rejected in [
            "/props",
            "/metrics",
            "/slots/0",
            "/v1/props",
            "/v1/../props",
            "/v1/%2e%2e/metrics",
            "/v1/%2E%2E/metrics",
            "/v1/%2fchat/completions",
            "/v1//chat/completions",
            "/favicon.ico",
            "/v1/models",
            "/v1/models/foo",
        ] {
            assert!(!is_allowed_proxy_path(rejected), "should reject {rejected}");
        }
    }

    #[test]
    fn test_is_loopback_host_dns_rebinding_defense() {
        for ok in [
            "127.0.0.1",
            "127.0.0.1:8000",
            "localhost",
            "LOCALHOST:8000",
            "[::1]",
            "[::1]:8000",
        ] {
            assert!(is_loopback_host(ok), "should allow loopback host {ok}");
        }
        for bad in [
            "",
            "evil.example",
            "evil.example:8000",
            "localhost.evil.example",
            "127.0.0.1.evil.example",
            "127.0.0.1:0",
            "127.0.0.1:99999",
            "127.0.0.1:abc",
            "[::1]:0",
            "127.0.0.1@evil.example",
        ] {
            assert!(!is_loopback_host(bad), "should reject non-loopback host {bad}");
        }
    }

    #[test]
    fn test_router_set_paused_and_model_lookup_and_host_check() {
        let h = RouterHandle::new();
        assert!(h.inner.paused_reason.lock().unwrap().is_none());
        h.set_paused(Some("  VRAM reclaimed  ".into()));
        assert_eq!(
            h.inner.paused_reason.lock().unwrap().as_deref(),
            Some("VRAM reclaimed")
        );
        h.set_paused(Some("   ".into()));
        assert!(h.inner.paused_reason.lock().unwrap().is_none());
        h.set_paused(Some("switching".into()));
        h.set_paused(None);
        assert!(h.inner.paused_reason.lock().unwrap().is_none());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let port = addr.port().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let inner = Arc::new(RouterInner::new());
        {
            let mut g = inner.snapshot.lock().unwrap();
            g.lan_share = false;
            g.models.push(mk_model("DemoModel", "demo.gguf", "llama"));
        }
        *inner.paused_reason.lock().unwrap() = Some("Paused for training".into());

        let handle = std::thread::spawn({
            let stop = Arc::clone(&stop);
            let inner = Arc::clone(&inner);
            let port = port.clone();
            move || {
                for _ in 0..6 {
                    let (sock, _) = listener.accept().unwrap();
                    handle_client(sock, Arc::clone(&inner), Arc::clone(&stop), &port);
                }
            }
        });
        let send_req = |raw: &str| -> String {
            let mut c = TcpStream::connect(addr).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            c.write_all(raw.as_bytes()).unwrap();
            let mut buf = String::new();
            c.read_to_string(&mut buf).unwrap();
            buf
        };

        // 1) DNS rebinding Host -> 403
        let r_host = send_req("GET /health HTTP/1.1\r\nHost: evil.example:8000\r\n\r\n");
        assert!(r_host.starts_with("HTTP/1.1 403 Forbidden"), "{r_host}");
        // 2) GET /v1/models/<id> 命中 -> 200 单模型 JSON
        let r_m_ok = send_req("GET /v1/models/DemoModel HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(r_m_ok.starts_with("HTTP/1.1 200 OK"), "{r_m_ok}");
        assert!(r_m_ok.contains("\"id\":\"DemoModel\""), "{r_m_ok}");
        // 3) GET /v1/models/<missing> -> 404 JSON
        let r_m_404 = send_req("GET /v1/models/NoSuchModel HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(r_m_404.starts_with("HTTP/1.1 404 Not Found"), "{r_m_404}");
        // 4) Unmatched GET /favicon.ico -> 404 JSON
        let r_fav = send_req("GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(r_fav.starts_with("HTTP/1.1 404 Not Found"), "{r_fav}");
        // 5) Path traversal -> 400 JSON
        let r_trav = send_req("POST /v1/../props HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}");
        assert!(r_trav.starts_with("HTTP/1.1 400 Bad Request"), "{r_trav}");
        // 6) Paused inference request -> 503 JSON with pause reason
        let r_paused = send_req(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}",
        );
        assert!(r_paused.starts_with("HTTP/1.1 503 Service Unavailable"), "{r_paused}");
        assert!(r_paused.contains("Paused for training"), "{r_paused}");

        handle.join().unwrap();
    }
}
