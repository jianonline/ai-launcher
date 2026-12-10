//! 日志管理、用量统计（/metrics）与运行速度/Strata 状态采集。

use super::*;

/// 日志目录（脚本日志默认落在这里）。
pub fn log_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let home = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    #[cfg(not(target_os = "windows"))]
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());
    PathBuf::from(format!("{}{}ai-launcher", home, std::path::MAIN_SEPARATOR))
}

/// 清理 log_dir 下修改时间早于 days 天的 .log，返回删除个数。days=0 不清理。
pub fn prune_logs(days: u32) -> usize {
    if days == 0 {
        return 0;
    }
    let dir = log_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(days as u64 * 86400))
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    let mut n = 0usize;
    for en in entries.flatten() {
        let p = en.path();
        if p.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if let Ok(md) = en.metadata() {
            if md.is_file()
                && md.modified().map(|m| m < cutoff).unwrap_or(false)
                && std::fs::remove_file(&p).is_ok()
            {
                n += 1;
            }
        }
    }
    n
}

/// 手动清空：删掉 log_dir 下全部 .log，返回删除个数。
pub fn clear_logs() -> usize {
    let dir = log_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut n = 0usize;
    for en in entries.flatten() {
        let p = en.path();
        if p.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if en.metadata().map(|m| m.is_file()).unwrap_or(false) && std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    n
}

/// 用量累计的落盘文件：`<日志目录>/usage.json`。
/// 启动器重启后接着累计，只有手动「清空用量」才归零。
fn usage_store_path() -> PathBuf {
    log_dir().join("usage.json")
}

#[derive(Clone, Default)]
pub(super) struct UsageState {
    /// 每个端口上一次读到的原始 /metrics 值（持久化，防外部模型常驻时重启启动器重复累计）
    pub(super) last: std::collections::HashMap<String, TokenUsage>,
    /// 累计总量（持久化）
    pub(super) totals: TokenUsage,
}

static USAGE_STATE: std::sync::OnceLock<std::sync::Mutex<UsageState>> = std::sync::OnceLock::new();

fn usage_state() -> &'static std::sync::Mutex<UsageState> {
    USAGE_STATE.get_or_init(|| std::sync::Mutex::new(load_usage_state()))
}

fn parse_token_usage(v: &serde_json::Value) -> TokenUsage {
    let get = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    TokenUsage {
        prompt: get("prompt"),
        cached: get("cached"),
        output: get("output"),
        draft: get("draft"),
        accepted: get("accepted"),
    }
}

fn token_usage_json(t: &TokenUsage) -> serde_json::Value {
    serde_json::json!({
        "prompt": t.prompt,
        "cached": t.cached,
        "output": t.output,
        "draft": t.draft,
        "accepted": t.accepted,
    })
}

pub(super) fn parse_usage_state_json(text: &str) -> UsageState {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return UsageState::default();
    };
    let totals = parse_token_usage(&v);
    let mut last = std::collections::HashMap::new();
    if let Some(obj) = v.get("last").and_then(|x| x.as_object()) {
        for (port, item) in obj {
            last.insert(port.clone(), parse_token_usage(item));
        }
    }
    UsageState { last, totals }
}

pub(super) fn serialize_usage_state(st: &UsageState) -> String {
    let mut last_map = serde_json::Map::new();
    for (port, u) in &st.last {
        last_map.insert(port.clone(), token_usage_json(u));
    }
    let json = serde_json::json!({
        "prompt": st.totals.prompt,
        "cached": st.totals.cached,
        "output": st.totals.output,
        "draft": st.totals.draft,
        "accepted": st.totals.accepted,
        "last": last_map,
    });
    serde_json::to_string_pretty(&json).unwrap_or_default()
}

fn load_usage_state() -> UsageState {
    let Ok(text) = std::fs::read_to_string(usage_store_path()) else {
        return UsageState::default();
    };
    parse_usage_state_json(&text)
}

fn save_usage_state(st: &UsageState) {
    let path = usage_store_path();
    let s = serialize_usage_state(st);
    if !s.is_empty() {
        let _ = crate::config::atomic_write(&path, s.as_bytes());
    }
}

pub(super) fn apply_usage_sample(st: &mut UsageState, port: &str, u: TokenUsage) -> bool {
    let (dp, dc, dout, dd, da) = match st.last.get(port) {
        // 模型进程重启：指标回落，这一段整个算新增
        Some(p) if u.prompt < p.prompt || u.output < p.output => {
            (u.prompt, u.cached, u.output, u.draft, u.accepted)
        }
        Some(p) => (
            u.prompt.saturating_sub(p.prompt),
            u.cached.saturating_sub(p.cached),
            u.output.saturating_sub(p.output),
            u.draft.saturating_sub(p.draft),
            u.accepted.saturating_sub(p.accepted),
        ),
        // 第一次看到这个端口：从 0 开始记，这段也全算
        None => (u.prompt, u.cached, u.output, u.draft, u.accepted),
    };
    let changed = dp > 0 || dc > 0 || dout > 0 || dd > 0 || da > 0 || !st.last.contains_key(port);
    st.totals.prompt = st.totals.prompt.saturating_add(dp);
    st.totals.cached = st.totals.cached.saturating_add(dc);
    st.totals.output = st.totals.output.saturating_add(dout);
    st.totals.draft = st.totals.draft.saturating_add(dd);
    st.totals.accepted = st.totals.accepted.saturating_add(da);
    st.last.insert(port.to_string(), u);
    changed
}

/// 把某端口本次读到的用量快照相对上次的增量累加进持久总量，返回累计总量。
fn accumulate_usage(port: &str, u: TokenUsage) -> Option<TokenUsage> {
    let mut st = usage_state().lock().ok()?;
    if apply_usage_sample(&mut st, port, u) {
        save_usage_state(&st);
    }
    Some(st.totals.clone())
}

/// 读某端口的 /metrics，把「相对上次的增量」累加进持久总量，返回累计总量。
/// 端口没开返回 None（不做任何累加）。调用方应按秒级节流，不要每帧无节制调用。
pub fn usage_tick(port: &str) -> Option<TokenUsage> {
    let u = fetch_usage(port)?;
    accumulate_usage(port, u)
}

/// 读 Strata 服务端口的 `/metrics/prometheus`（自动携带 Bearer API Key）并累加进持久总量。
/// Strata 的 `/metrics` 默认返回 JSON 且需要鉴权，`/metrics/prometheus` 暴露与 llama.cpp 同名的 Prometheus 指标及 `strata:drafts_*`。
pub fn usage_tick_strata(port: &str, s: &ModelScript) -> Option<TokenUsage> {
    let u = fetch_usage_strata(port, s)?;
    accumulate_usage(port, u)
}

/// 读模型库直启 Strata 服务的 `/metrics/prometheus`（按 preset 自动携带 Bearer API Key）并累加进持久总量。
pub fn usage_tick_strata_preset(port: &str, cache_id: &str, preset: &str) -> Option<TokenUsage> {
    let u = fetch_usage_strata_preset(port, cache_id, preset)?;
    accumulate_usage(port, u)
}

/// 把内存里的累计用量与各端口基线写盘（停止模型 / 退出启动器时调用）。
pub fn flush_usage() {
    if let Ok(st) = usage_state().lock() {
        save_usage_state(&st);
    }
}

/// 清空累计用量（保留每端口基线，之后只累加新增部分）。
pub fn clear_usage() {
    if let Ok(mut st) = usage_state().lock() {
        st.totals = TokenUsage::default();
        save_usage_state(&st);
    }
}

/// 从 llama-server 的 /metrics 读到的一次用量快照（该进程本次启动以来的累计）。
#[derive(Clone, Default)]
pub struct TokenUsage {
    pub prompt: u64,
    pub cached: u64,
    pub output: u64,
    pub draft: u64,
    pub accepted: u64,
}

/// 解析 Prometheus 文本里的累计 token 用量（兼容 llama.cpp 与 Strata `/metrics/prometheus`）。
pub(super) fn parse_usage_prometheus(body: &str) -> Option<TokenUsage> {
    let mut u = TokenUsage::default();
    // 至少认出一条指标才算解析成功：空响应/HTML 错误页之类一律当失败
    let mut hit = false;
    for line in body.lines() {
        let line = line.trim();
        // 注释行（# HELP / # TYPE）和空行跳过
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((metric, raw)) = split_prometheus_metric_line(line) else { continue };
        // 值可能带小数点（0、123.0），一律 f64 解析后取整；解析不了说明不是指标行
        let Ok(v) = raw.parse::<f64>() else { continue };
        if !v.is_finite() || v < 0.0 {
            continue;
        }
        let v = v as u64;
        match metric {
            "llamacpp:prompt_tokens_total" => u.prompt = v,
            "llamacpp:prompt_tokens_cached_total" => u.cached = v,
            "llamacpp:tokens_predicted_total" => u.output = v,
            "llamacpp:spec_decode_num_draft_tokens_total" | "strata:drafts_offered_total" => {
                u.draft = v
            }
            "llamacpp:spec_decode_num_accepted_tokens_total" | "strata:drafts_accepted_total" => {
                u.accepted = v
            }
            // 其它指标（以及 chunked 编码残留的半截行）一律忽略
            _ => continue,
        }
        hit = true;
    }
    if hit {
        Some(u)
    } else {
        None
    }
}

/// 读一个端口的 /metrics（Prometheus 文本），解析累计 token。
/// 端口没开 / 未实现 metrics（HTTP 501）/ 解析失败时返回 None。
pub fn fetch_usage(port: &str) -> Option<TokenUsage> {
    if let Some(body) = http_get(port, "/metrics") {
        if let Some(u) = parse_usage_prometheus(&body) {
            return Some(u);
        }
    }
    // 兜底：无鉴权 Strata（如模型库直启）暴露在 /metrics/prometheus
    let body = http_get(port, "/metrics/prometheus")?;
    parse_usage_prometheus(&body)
}

/// 读取 Strata 运行配置 JSON 里的有效 `api_key`（排除 `"none"` 和空串）。
fn strata_config_api_key(s: &ModelScript) -> Option<String> {
    let content = s.read_content();
    let script_dir = s.path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let cfg_path = super::strata_run_config_path(&content, script_dir)?;
    let raw = std::fs::read_to_string(&cfg_path).ok()?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    match v.get("api_key") {
        Some(serde_json::Value::String(k)) => {
            let t = k.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(t.to_string())
            }
        }
        Some(serde_json::Value::Array(arr)) => arr.iter().find_map(|x| {
            let t = x.as_str()?.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(t.to_string())
            }
        }),
        _ => None,
    }
}

type StrataKeyCacheMap = std::collections::HashMap<String, (Option<String>, std::time::Instant)>;

fn strata_script_key_cache() -> &'static std::sync::Mutex<StrataKeyCacheMap> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<StrataKeyCacheMap>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn strata_preset_key_cache() -> &'static std::sync::Mutex<StrataKeyCacheMap> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<StrataKeyCacheMap>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 零子进程快速读取脚本已知的 Strata API Key（设置页全局 Key → @api_key → 运行配置 JSON → 端口登记 → 正缓存）。
fn strata_fast_api_key(s: &ModelScript, port: &str) -> Option<String> {
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    if let Some(fixed) = super::read_meta(&s.path, "@api_key") {
        let t = fixed.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(cfg_key) = strata_config_api_key(s) {
        return Some(cfg_key);
    }
    if let Some(pk) = port_api_key(port) {
        return Some(pk);
    }
    let key_id = super::script_key(s);
    if let Ok(g) = strata_script_key_cache().lock() {
        if let Some((Some(k), _)) = g.get(&key_id) {
            return Some(k.clone());
        }
    }
    None
}

/// 零子进程快速读取模型库直启 Strata 已知 API Key（全局 Key → 端口登记 → 正缓存）。
fn strata_fast_api_key_preset(cache_id: &str, port: &str) -> Option<String> {
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    if let Some(pk) = port_api_key(port) {
        return Some(pk);
    }
    if let Ok(g) = strata_preset_key_cache().lock() {
        if let Some((Some(k), _)) = g.get(cache_id) {
            return Some(k.clone());
        }
    }
    None
}

/// 缓存每个 Strata 脚本对应的 API Key（含负缓存 30s），避免无 preset 或免鉴权服务反复 spawn `strata.cmd`。
fn strata_api_key_cached(s: &ModelScript, force_refresh: bool) -> Option<String> {
    // 最优先：设置页全局固定的 Strata API Key
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    // 其次：脚本头里手写的固定 @api_key（读文件微秒级）
    if let Some(fixed) = super::read_meta(&s.path, "@api_key") {
        let t = fixed.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    // 再次：运行配置 JSON 里的 api_key
    if let Some(cfg_key) = strata_config_api_key(s) {
        return Some(cfg_key);
    }
    let map = strata_script_key_cache();
    let key_id = super::script_key(s);
    let ttl = std::time::Duration::from_secs(30);
    if let Ok(g) = map.lock() {
        if let Some((cached, at)) = g.get(&key_id) {
            match cached {
                Some(k) if !force_refresh => return Some(k.clone()),
                None if at.elapsed() < ttl => return None,
                _ => {}
            }
        }
    }
    let fresh = strata_api_key(s);
    if let Ok(mut g) = map.lock() {
        g.insert(key_id, (fresh.clone(), std::time::Instant::now()));
    }
    fresh
}

/// 缓存按 preset 名读取的 Strata API Key（含负缓存 30s，供模型库直启 Strata 使用）。
fn strata_api_key_by_preset_cached(cache_id: &str, preset: &str, force_refresh: bool) -> Option<String> {
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    let map = strata_preset_key_cache();
    let ttl = std::time::Duration::from_secs(30);
    if let Ok(g) = map.lock() {
        if let Some((cached, at)) = g.get(cache_id) {
            match cached {
                Some(k) if !force_refresh => return Some(k.clone()),
                None if at.elapsed() < ttl => return None,
                _ => {}
            }
        }
    }
    let fresh = strata_api_key_for_preset(preset);
    if let Ok(mut g) = map.lock() {
        g.insert(cache_id.to_string(), (fresh.clone(), std::time::Instant::now()));
    }
    fresh
}

/// 读 Strata 服务的 `/metrics/prometheus`（先用已知 Key / 无鉴权请求，仅 401/403 时才尝试刷新 Key）。
pub fn fetch_usage_strata(port: &str, s: &ModelScript) -> Option<TokenUsage> {
    let key = strata_fast_api_key(s, port);
    match http_get_auth_status(port, "/metrics/prometheus", key.as_deref()) {
        Ok(body) => parse_usage_prometheus(&body),
        Err(401 | 403) if strata_preset_from_script(s).is_some() => {
            let fresh = strata_api_key_cached(s, key.is_some());
            if fresh != key {
                http_get_auth_status(port, "/metrics/prometheus", fresh.as_deref())
                    .ok()
                    .and_then(|body| parse_usage_prometheus(&body))
            } else {
                None
            }
        }
        Err(_) => None,
    }
}

/// 读模型库直启 Strata 服务的 `/metrics/prometheus`（先用已知 Key / 无鉴权请求，仅 401/403 时才尝试刷新 Key）。
pub fn fetch_usage_strata_preset(port: &str, cache_id: &str, preset: &str) -> Option<TokenUsage> {
    let key = strata_fast_api_key_preset(cache_id, port);
    match http_get_auth_status(port, "/metrics/prometheus", key.as_deref()) {
        Ok(body) => parse_usage_prometheus(&body),
        Err(401 | 403) => {
            let fresh = strata_api_key_by_preset_cached(cache_id, preset, key.is_some());
            if fresh != key {
                http_get_auth_status(port, "/metrics/prometheus", fresh.as_deref())
                    .ok()
                    .and_then(|body| parse_usage_prometheus(&body))
            } else {
                None
            }
        }
        Err(_) => None,
    }
}

/// 从 /metrics 原始文本解析出的 llama-server 浮点计数与速率。
#[derive(Clone, Default, Debug)]
pub(super) struct LlamaMetricsRaw {
    pub prompt_tokens: f64,
    pub prompt_seconds: f64,
    pub prompt_tps: f64,
    pub predicted_tokens: f64,
    pub predicted_seconds: f64,
    pub predicted_tps: f64,
    pub draft_tokens: f64,
    pub accepted_tokens: f64,
}

/// 解析 llama-server `/metrics` 的 Prometheus 文本（纯函数，便于单测）。
pub(super) fn parse_llama_metrics_text(body: &str) -> Option<LlamaMetricsRaw> {
    let mut r = LlamaMetricsRaw::default();
    let mut hit = false;
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((metric, raw)) = split_prometheus_metric_line(line) else { continue };
        let Ok(v) = raw.parse::<f64>() else { continue };
        if !v.is_finite() {
            continue;
        }
        match metric {
            "llamacpp:prompt_tokens_total" => r.prompt_tokens = v,
            "llamacpp:prompt_seconds_total" => r.prompt_seconds = v,
            "llamacpp:prompt_tokens_seconds" => r.prompt_tps = v,
            "llamacpp:tokens_predicted_total" => r.predicted_tokens = v,
            "llamacpp:tokens_predicted_seconds_total" => r.predicted_seconds = v,
            "llamacpp:predicted_tokens_seconds" => r.predicted_tps = v,
            "llamacpp:spec_decode_num_draft_tokens_total" => r.draft_tokens = v,
            "llamacpp:spec_decode_num_accepted_tokens_total" => r.accepted_tokens = v,
            _ => continue,
        }
        hit = true;
    }
    if hit {
        Some(r)
    } else {
        None
    }
}

#[derive(Clone, Default)]
struct LlamaSpeedPrev {
    prompt_tokens: f64,
    prompt_seconds: f64,
    predicted_tokens: f64,
    predicted_seconds: f64,
    last_prompt_tps: f64,
    last_eval_tps: f64,
}

static LLAMA_SPEED_PREV: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, LlamaSpeedPrev>>,
> = std::sync::OnceLock::new();

fn llama_speed_prev() -> &'static std::sync::Mutex<std::collections::HashMap<String, LlamaSpeedPrev>> {
    LLAMA_SPEED_PREV.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 将原始 `/metrics` 数据结合上一轮计数差值转为 `RuntimeStats`。
/// 优先取最近一次请求的增量速度，其次退回进程累计平均速度（`tokens_total / seconds_total`），
/// 最后再退回 `*_tokens_seconds`（规避部分 llama.cpp 版本空闲时该 gauge 归零的问题）。
pub(super) fn runtime_stats_from_metrics(port: &str, raw: &LlamaMetricsRaw) -> RuntimeStats {
    let (mut p_tps, mut e_tps) = (0.0_f64, 0.0_f64);

    if let Ok(mut map) = llama_speed_prev().lock() {
        let entry = map.entry(port.to_string()).or_default();
        // 计数回落说明模型重启了，清掉旧缓存
        if raw.prompt_tokens < entry.prompt_tokens || raw.predicted_tokens < entry.predicted_tokens {
            *entry = LlamaSpeedPrev::default();
        }
        let dp = raw.prompt_tokens - entry.prompt_tokens;
        let dps = raw.prompt_seconds - entry.prompt_seconds;
        if dp > 0.0 && dps > 0.0 {
            entry.last_prompt_tps = dp / dps;
        }
        let de = raw.predicted_tokens - entry.predicted_tokens;
        let des = raw.predicted_seconds - entry.predicted_seconds;
        if de > 0.0 && des > 0.0 {
            entry.last_eval_tps = de / des;
        }
        entry.prompt_tokens = raw.prompt_tokens;
        entry.prompt_seconds = raw.prompt_seconds;
        entry.predicted_tokens = raw.predicted_tokens;
        entry.predicted_seconds = raw.predicted_seconds;
        p_tps = entry.last_prompt_tps;
        e_tps = entry.last_eval_tps;
    }

    if p_tps <= 0.0 {
        if raw.prompt_tokens > 0.0 && raw.prompt_seconds > 0.0 {
            p_tps = raw.prompt_tokens / raw.prompt_seconds;
        } else if raw.prompt_tps > 0.0 {
            p_tps = raw.prompt_tps;
        }
    }
    if e_tps <= 0.0 {
        if raw.predicted_tokens > 0.0 && raw.predicted_seconds > 0.0 {
            e_tps = raw.predicted_tokens / raw.predicted_seconds;
        } else if raw.predicted_tps > 0.0 {
            e_tps = raw.predicted_tps;
        }
    }

    let prompt_speed = if p_tps > 0.0 {
        format!("{:.1} t/s", p_tps)
    } else {
        String::new()
    };
    let eval_speed = if e_tps > 0.0 {
        format!("{:.1} t/s", e_tps)
    } else {
        String::new()
    };
    let draft_accept = if raw.draft_tokens > 0.0 {
        format!("{:.1}%", raw.accepted_tokens / raw.draft_tokens * 100.0)
    } else {
        String::new()
    };

    RuntimeStats {
        prompt_speed,
        eval_speed,
        draft_accept,
        kv_ctx: String::new(),
    }
}

/// 从 llama-server 的 `/props` 读取 `default_generation_settings.n_ctx`（日志滚出尾部时兜底显示 KV 缓存）。
fn fetch_llama_kv_ctx(port: &str) -> String {
    let Some(body) = http_get(port, "/props") else {
        return String::new();
    };
    // 兼容 chunked 传输：截取最外层 JSON 对象
    let slice = match (body.find('{'), body.rfind('}')) {
        (Some(a), Some(b)) if a < b => &body[a..=b],
        _ => body.as_str(),
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(slice) else {
        return String::new();
    };
    let n_ctx = v
        .get("default_generation_settings")
        .and_then(|g| g.get("n_ctx"))
        .and_then(|x| x.as_u64())
        .or_else(|| v.get("n_ctx").and_then(|x| x.as_u64()));
    match n_ctx {
        Some(n) if n > 0 => format_ctx_tokens(n),
        _ => String::new(),
    }
}

/// 通过 HTTP `/metrics`（以及 `/props`）实时抓取运行中 llama-server 的速度/草稿接受率/KV 上下文。
/// 应在后台线程调用，不要在 UI 主线程同步调用。
pub fn fetch_llama_runtime_stats(port: &str) -> Option<RuntimeStats> {
    let mut stats = http_get(port, "/metrics")
        .and_then(|body| parse_llama_metrics_text(&body))
        .map(|raw| runtime_stats_from_metrics(port, &raw))
        .unwrap_or_default();
    let kv = fetch_llama_kv_ctx(port);
    if !kv.is_empty() {
        stats.kv_ctx = kv;
    }
    if stats.prompt_speed.is_empty()
        && stats.eval_speed.is_empty()
        && stats.draft_accept.is_empty()
        && stats.kv_ctx.is_empty()
    {
        None
    } else {
        Some(stats)
    }
}

/// 按端口登记 llama.cpp 的 Bearer API Key（启用 `--api-key` 时供 `/metrics` 与 `/props` 自动鉴权）。
static PORT_API_KEYS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, String>>,
> = std::sync::OnceLock::new();

pub(super) fn set_port_api_key(port: &str, key: &str) {
    let p = port.trim();
    if p.is_empty() {
        return;
    }
    let map = PORT_API_KEYS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(mut g) = map.lock() {
        let k = key.trim();
        if k.is_empty() {
            g.remove(p);
        } else {
            g.insert(p.to_string(), k.to_string());
        }
    }
}

fn port_api_key(port: &str) -> Option<String> {
    PORT_API_KEYS
        .get()?
        .lock()
        .ok()?
        .get(port.trim())
        .cloned()
}

/// 读取当前端口登记的 Bearer API Key（供 UI「复制 Token」与快捷对话复用）。
pub fn port_api_key_for(port: &str) -> Option<String> {
    port_api_key(port)
}

/// 清除指定端口缓存的 Bearer API Key（服务停止或外部退出时调用）。
pub fn clear_port_api_key(port: &str) {
    set_port_api_key(port, "");
}

/// 对本机端口发一个极简 HTTP GET，只返回 200 响应体；连不上/非 200 一律 None。
/// 若该端口登记了 API Key，自动附带 `Authorization: Bearer <key>`。
fn http_get(port: &str, path: &str) -> Option<String> {
    let key = port_api_key(port);
    http_get_auth(port, path, key.as_deref())
}

/// 带可选 `Authorization: Bearer <token>` 头的极简 HTTP GET（只返回 200 响应体）。
fn http_get_auth(port: &str, path: &str, bearer: Option<&str>) -> Option<String> {
    http_get_auth_status(port, path, bearer).ok()
}

/// 带可选 `Authorization: Bearer <token>` 头的极简 HTTP GET：200 返回 `Ok(body)`，非 200 返回 HTTP 状态码 `Err(code)`（连接/读取失败返回 `Err(0)`）。
fn http_get_auth_status(port: &str, path: &str, bearer: Option<&str>) -> Result<String, u16> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    let addr = format!("127.0.0.1:{}", port);
    let sock: SocketAddr = addr.parse().map_err(|_| 0u16)?;
    // 端口没开时本机可能丢包而不是回 RST，所以必须带超时，不能裸 connect
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_millis(500)).map_err(|_| 0u16)?;
    stream
        .set_read_timeout(Some(Duration::from_millis(800)))
        .map_err(|_| 0u16)?;
    // 写也设个上限，避免对端不读时卡住调用线程
    stream
        .set_write_timeout(Some(Duration::from_millis(800)))
        .map_err(|_| 0u16)?;

    let auth_hdr = match bearer
        .map(|k| k.trim().replace(['\r', '\n'], ""))
        .filter(|k| !k.is_empty())
    {
        Some(k) => format!("Authorization: Bearer {}\r\n", k),
        None => String::new(),
    };
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{}Connection: close\r\n\r\n",
        path, port, auth_hdr
    );
    stream.write_all(req.as_bytes()).map_err(|_| 0u16)?;

    // 对端不一定按 Connection: close 收尾，读超时后 read_to_end 会返回 Err；
    // 如果响应头带 Content-Length 或 Transfer-Encoding: chunked，读完后立刻返回，避免傻等 800ms 读超时。
    const MAX_RESP_BYTES: usize = 4 * 1024 * 1024;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut expected_total: Option<usize> = None;
    let mut is_chunked = false;
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                let remain = MAX_RESP_BYTES.saturating_sub(buf.len());
                if remain == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n.min(remain)]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let header = String::from_utf8_lossy(&buf[..pos]);
                        for line in header.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    if let Ok(len) = v.trim().parse::<usize>() {
                                        expected_total = Some((pos + 4).saturating_add(len));
                                    }
                                } else if k.trim().eq_ignore_ascii_case("transfer-encoding")
                                    && v.to_ascii_lowercase().contains("chunked")
                                {
                                    is_chunked = true;
                                }
                            }
                        }
                    }
                }
                if buf.len() >= MAX_RESP_BYTES {
                    break;
                }
                if expected_total.is_some_and(|total| buf.len() >= total) {
                    break;
                }
                if is_chunked && header_end.is_some_and(|hend| chunked_body_complete(&buf[hend..])) {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return Err(0);
    };
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    if status != 200 {
        return Err(status);
    }
    if is_chunked {
        Ok(decode_chunked_body(body))
    } else {
        Ok(body.to_string())
    }
}

/// 判断 HTTP/1.1 chunked 响应体是否已收到结束块（`0\r\n\r\n`）。
pub(super) fn chunked_body_complete(body: &[u8]) -> bool {
    body == b"0\r\n\r\n" || body.ends_with(b"\r\n0\r\n\r\n")
}

/// 解析一行 Prometheus 指标，支持 `{label="带空格"}` 标签。
fn split_prometheus_metric_line(line: &str) -> Option<(&str, &str)> {
    if let Some(brace) = line.find('{') {
        let metric = line[..brace].trim();
        let close = line[brace..].find('}')?;
        let rest = line[brace + close + 1..].trim_start();
        let val = rest.split_whitespace().next()?;
        if metric.is_empty() {
            None
        } else {
            Some((metric, val))
        }
    } else {
        let mut it = line.split_whitespace();
        let metric = it.next()?;
        let val = it.next()?;
        Some((metric, val))
    }
}

/// 供快速对话测试使用的 Strata API Key 解析包装。
pub fn resolve_strata_api_key(s: &ModelScript) -> Option<String> {
    let port = port_override_for(&script_key(s)).unwrap_or_else(|| s.port.clone());
    strata_fast_api_key(s, &port).or_else(|| strata_api_key_cached(s, false))
}

/// 供模型库直启 Strata 快速对话测试使用的 preset API Key 解析包装。
pub fn resolve_strata_preset_key(cache_id: &str, preset: &str) -> Option<String> {
    strata_api_key_by_preset_cached(cache_id, preset, false)
}

/// 轻量对话测试（烟雾测试）的返回结果。
#[derive(Clone, Default, Debug, PartialEq)]
pub struct QuickChatReply {
    pub content: String,
    pub reasoning: String,
    pub elapsed_ms: u64,
    pub completion_tokens: u64,
    pub tps: Option<f64>,
    pub prompt_tps: Option<f64>,
}

/// 解析 OpenAI `/v1/chat/completions` JSON 响应体（纯函数，便于单测）。
pub fn parse_quick_chat_json(body: &str, elapsed_ms: u64) -> Result<QuickChatReply, String> {
    let slice = match (body.find('{'), body.rfind('}')) {
        (Some(a), Some(b)) if a < b => &body[a..=b],
        _ => body.trim(),
    };
    let v: serde_json::Value = serde_json::from_str(slice)
        .map_err(|e| crate::tf!("响应 JSON 解析失败：{}", e))?;
    if let Some(err) = v.get("error") {
        let msg = err
            .get("message")
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Err(msg);
    }
    let msg = v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"));
    let content = msg
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let reasoning = msg
        .and_then(|m| m.get("reasoning_content").or_else(|| m.get("reasoning")))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let completion_tokens = v
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(|n| n.as_u64())
        .or_else(|| v.get("timings").and_then(|t| t.get("predicted_n")).and_then(|n| n.as_u64()))
        .unwrap_or(0);
    let tps = v
        .get("timings")
        .and_then(|t| t.get("predicted_per_second"))
        .and_then(|n| n.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0)
        .or_else(|| {
            if completion_tokens > 0 && elapsed_ms > 0 {
                Some(completion_tokens as f64 / (elapsed_ms as f64 / 1000.0))
            } else {
                None
            }
        });
    let prompt_tps = v
        .get("timings")
        .and_then(|t| t.get("prompt_per_second"))
        .and_then(|n| n.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    if content.is_empty() && reasoning.is_empty() {
        return Err(crate::i18n::t("模型返回了空内容").to_string());
    }
    Ok(QuickChatReply {
        content,
        reasoning,
        elapsed_ms,
        completion_tokens,
        tps,
        prompt_tps,
    })
}

/// 零依赖标准 Base64 编码（用于多模态视觉图片 `data:image/...;base64,...` 测试）。
pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// 向本机运行中的 OpenAI 兼容服务发一次轻量 `/v1/chat/completions` 烟雾测试（非流式，30 秒读超时）。
pub fn quick_chat_test(
    port: &str,
    prompt: &str,
    bearer: Option<&str>,
    max_tokens: u32,
) -> Result<QuickChatReply, String> {
    quick_chat_messages_test(port, &[], prompt, None, bearer, max_tokens)
}

/// 多轮对话 + 可选视觉图片（OpenAI `image_url` base64）测试请求。
pub fn quick_chat_messages_test(
    port: &str,
    history: &[(String, String)],
    prompt: &str,
    image_path: Option<&std::path::Path>,
    bearer: Option<&str>,
    max_tokens: u32,
) -> Result<QuickChatReply, String> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::{Duration, Instant};

    let p = port.trim();
    let sock: SocketAddr = format!("127.0.0.1:{}", p)
        .parse()
        .map_err(|_| crate::tf!("无效端口：{}", p))?;

    let mut messages: Vec<serde_json::Value> = Vec::with_capacity(history.len() * 2 + 1);
    for (u, a) in history {
        messages.push(serde_json::json!({"role": "user", "content": u}));
        messages.push(serde_json::json!({"role": "assistant", "content": a}));
    }
    if let Some(img_p) = image_path {
        let meta = std::fs::metadata(img_p)
            .map_err(|e| crate::tf!("读取测试图片失败：{}", e))?;
        if meta.len() > 8 * 1024 * 1024 {
            return Err(crate::i18n::t("测试图片不能超过 8 MB").to_string());
        }
        let bytes = std::fs::read(img_p)
            .map_err(|e| crate::tf!("读取测试图片失败：{}", e))?;
        let ext = img_p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => "image/jpeg",
        };
        let data_url = format!("data:{};base64,{}", mime, base64_encode(&bytes));
        messages.push(serde_json::json!({
            "role": "user",
            "content": [
                {"type": "text", "text": prompt},
                {"type": "image_url", "image_url": {"url": data_url}}
            ]
        }));
    } else {
        messages.push(serde_json::json!({"role": "user", "content": prompt}));
    }

    let t0 = Instant::now();
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_secs(2))
        .map_err(|e| crate::tf!("连接 127.0.0.1:{} 失败：{}", p, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let max_tok = max_tokens.clamp(16, 4096);
    let payload = serde_json::json!({
        "model": "local",
        "messages": messages,
        "max_tokens": max_tok,
        "temperature": 0.2,
        "stream": false
    })
    .to_string();
    let fallback_key = port_api_key(p);
    let eff_bearer = bearer
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .or(fallback_key.as_deref());
    let auth_hdr = match eff_bearer
        .map(|k| k.trim().replace(['\r', '\n'], ""))
        .filter(|k| !k.is_empty())
    {
        Some(k) => format!("Authorization: Bearer {}\r\n", k),
        None => String::new(),
    };
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
        p,
        payload.len(),
        auth_hdr,
        payload
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| crate::tf!("发送请求失败：{}", e))?;

    const MAX_RESP_BYTES: usize = 2 * 1024 * 1024;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut expected_total: Option<usize> = None;
    let mut is_chunked = false;
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                let remain = MAX_RESP_BYTES.saturating_sub(buf.len());
                if remain == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n.min(remain)]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let header = String::from_utf8_lossy(&buf[..pos]);
                        for line in header.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    if let Ok(len) = v.trim().parse::<usize>() {
                                        expected_total = Some((pos + 4).saturating_add(len));
                                    }
                                } else if k.trim().eq_ignore_ascii_case("transfer-encoding")
                                    && v.to_ascii_lowercase().contains("chunked")
                                {
                                    is_chunked = true;
                                }
                            }
                        }
                    }
                }
                if buf.len() >= MAX_RESP_BYTES {
                    break;
                }
                if expected_total.is_some_and(|total| buf.len() >= total) {
                    break;
                }
                if is_chunked && header_end.is_some_and(|hend| chunked_body_complete(&buf[hend..])) {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let text = String::from_utf8_lossy(&buf);
    let Some((hdr, raw_body)) = text.split_once("\r\n\r\n") else {
        return Err(crate::i18n::t("服务端未返回有效 HTTP 响应（可能仍在加载或已超时）").to_string());
    };
    let status_line = hdr.lines().next().unwrap_or("");
    let body = if is_chunked {
        decode_chunked_body(raw_body)
    } else {
        raw_body.to_string()
    };
    if !(status_line.starts_with("HTTP/1.1 200") || status_line.starts_with("HTTP/1.0 200")) {
        if let Err(e) = parse_quick_chat_json(&body, elapsed_ms) {
            return Err(format!("{} — {}", status_line.trim(), e));
        }
        return Err(crate::tf!("请求失败：{}", status_line.trim()));
    }
    parse_quick_chat_json(&body, elapsed_ms)
}

/// 流式测速结果（用于自动双引擎 A/B 对比，精确记录 TTFT / 预填 / 解码速度）。
#[derive(Clone, Debug, Default)]
pub struct StreamBenchResult {
    pub ttft_ms: u64,
    pub pp_tps: f64,
    pub tg_tps: f64,
}

/// 解析单条 SSE `data: {...}` 行，返回 `(是否产生新输出 token, 可选 pp_tps, 可选 tg_tps, 可选 completion_tokens)`。
pub(crate) fn parse_sse_bench_line(line: &str) -> (bool, Option<f64>, Option<f64>, Option<u32>) {
    let trimmed = line.trim();
    let Some(json_str) = trimmed.strip_prefix("data:").map(str::trim) else {
        return (false, None, None, None);
    };
    if json_str.is_empty() || json_str == "[DONE]" {
        return (false, None, None, None);
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return (false, None, None, None);
    };
    let has_delta = v
        .pointer("/choices/0/delta/content")
        .and_then(|x| x.as_str())
        .is_some_and(|s| !s.is_empty())
        || v.pointer("/choices/0/delta/reasoning_content")
            .and_then(|x| x.as_str())
            .is_some_and(|s| !s.is_empty());
    let pp = v
        .pointer("/timings/prompt_per_second")
        .and_then(|x| x.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    let tg = v
        .pointer("/timings/predicted_per_second")
        .and_then(|x| x.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    let comp = v
        .pointer("/usage/completion_tokens")
        .and_then(|x| x.as_u64())
        .map(|n| n as u32);
    (has_delta, pp, tg, comp)
}

/// 以 SSE 流式方式发起标准测速请求，精确记录首字延迟（TTFT）、预填速度与解码速度。
pub fn quick_chat_bench_stream(
    port: &str,
    prompt: &str,
    bearer: Option<&str>,
    max_tokens: u32,
) -> Result<StreamBenchResult, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::{Duration, Instant};

    let p = port.trim();
    let sock: SocketAddr = format!("127.0.0.1:{}", p)
        .parse()
        .map_err(|_| crate::tf!("无效端口：{}", p))?;
    let t0 = Instant::now();
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_secs(3))
        .map_err(|e| crate::tf!("连接 127.0.0.1:{} 失败：{}", p, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let max_tok = max_tokens.clamp(16, 512);
    let payload = serde_json::json!({
        "model": "local",
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": max_tok,
        "temperature": 0.1,
        "stream": true,
        "stream_options": {"include_usage": true}
    })
    .to_string();
    let fallback_key = port_api_key(p);
    let eff_bearer = bearer
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .or(fallback_key.as_deref());
    let auth_hdr = match eff_bearer
        .map(|k| k.trim().replace(['\r', '\n'], ""))
        .filter(|k| !k.is_empty())
    {
        Some(k) => format!("Authorization: Bearer {}\r\n", k),
        None => String::new(),
    };
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
        p,
        payload.len(),
        auth_hdr,
        payload
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| crate::tf!("发送请求失败：{}", e))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .map_err(|e| crate::tf!("读取响应失败：{}", e))?;
    if !(status_line.starts_with("HTTP/1.1 200") || status_line.starts_with("HTTP/1.0 200")) {
        return Err(crate::tf!("请求失败：{}", status_line.trim()));
    }
    // 跳过响应头
    loop {
        let mut h = String::new();
        match reader.read_line(&mut h) {
            Ok(0) => break,
            Ok(_) if h.trim().is_empty() => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let mut ttft_ms: Option<u64> = None;
    let mut first_tok_at: Option<Instant> = None;
    let mut delta_chunks: u32 = 0;
    let mut pp_tps: f64 = 0.0;
    let mut tg_tps: f64 = 0.0;
    let mut comp_tokens: u32 = 0;

    let mut line = String::new();
    while let Ok(n) = reader.read_line(&mut line) {
        if n == 0 {
            break;
        }
        let (has_delta, pp, tg, comp) = parse_sse_bench_line(&line);
        if has_delta {
            if ttft_ms.is_none() {
                let now = Instant::now();
                ttft_ms = Some(now.duration_since(t0).as_millis() as u64);
                first_tok_at = Some(now);
            }
            delta_chunks = delta_chunks.saturating_add(1);
        }
        if let Some(v) = pp {
            pp_tps = v;
        }
        if let Some(v) = tg {
            tg_tps = v;
        }
        if let Some(c) = comp {
            comp_tokens = c;
        }
        if line.trim() == "data: [DONE]" {
            break;
        }
        line.clear();
    }

    let tokens = if comp_tokens > 0 { comp_tokens } else { delta_chunks };
    if tg_tps <= 0.0 && tokens > 1 {
        let gen_secs = first_tok_at
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or_else(|| t0.elapsed().as_secs_f64());
        if gen_secs > 0.05 {
            tg_tps = (tokens as f64) / gen_secs;
        }
    }
    if tg_tps <= 0.0 {
        return Err(crate::i18n::t("服务端未返回有效流式输出").to_string());
    }
    Ok(StreamBenchResult {
        ttft_ms: ttft_ms.unwrap_or(0),
        pp_tps,
        tg_tps,
    })
}

/// 解码 HTTP/1.1 `Transfer-Encoding: chunked` 响应体。
fn decode_chunked_body(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(rel_eol) = bytes[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = std::str::from_utf8(&bytes[pos..pos + rel_eol]).unwrap_or("").trim();
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
            return raw.to_string();
        };
        pos += rel_eol + 2;
        if chunk_len == 0 {
            break;
        }
        let end = pos.saturating_add(chunk_len).min(bytes.len());
        out.extend_from_slice(&bytes[pos..end]);
        pos = end;
        if bytes.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 操作记录文件（启动/停止/失败等消息的落盘版，按保留天数管理）。
pub fn ops_log_path() -> PathBuf {
    log_dir().join("ops.log")
}

/// 本地「YYYY-MM-DD HH:MM:SS」时间戳。
pub fn now_stamp() -> String {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        let hh = rem / 3600;
        let mm = (rem % 3600) / 60;
        let ss = rem % 60;
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, m, d, hh, mm, ss)
    }
}

#[cfg(not(target_os = "windows"))]
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

#[cfg(target_os = "windows")]
fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// days 天前的日期（YYYY-MM-DD），用于按行过滤旧操作记录。
pub(super) fn cutoff_day(days: u32) -> String {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        let (mut y, mut m, mut d) = (st.wYear as i64, st.wMonth as u32, st.wDay as u32);
        for _ in 0..days {
            if d > 1 {
                d -= 1;
            } else if m > 1 {
                m -= 1;
                d = days_in_month(y, m);
            } else {
                y -= 1;
                m = 12;
                d = 31;
            }
        }
        format!("{:04}-{:02}-{:02}", y, m, d)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let cur_days = secs.div_euclid(86_400);
        let (y, m, d) = civil_from_days(cur_days - days as i64);
        format!("{:04}-{:02}-{:02}", y, m, d)
    }
}

/// 追加一条操作记录（单行，带时间戳）。
pub fn append_ops_log(msg: &str) {
    let line = format!(
        "{} | {}\n",
        now_stamp(),
        msg.replace(['\r', '\n'], " ")
    );
    let _ = std::fs::create_dir_all(log_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ops_log_path())
    {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
}

/// 读取操作记录，剔除早于 days 天的行（days=0 不剔除）并回写文件。
pub fn load_ops_log(days: u32) -> Vec<String> {
    let path = ops_log_path();
    let Ok(s) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let cutoff = if days == 0 { String::new() } else { cutoff_day(days) };
    let mut out = Vec::new();
    let mut dropped = false;
    for line in s.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let has_date_prefix = line.as_bytes().get(..10).is_some_and(|b| {
            b[4] == b'-'
                && b[7] == b'-'
                && b[..4].iter().all(u8::is_ascii_digit)
                && b[5..7].iter().all(u8::is_ascii_digit)
                && b[8..10].iter().all(u8::is_ascii_digit)
        });
        if !cutoff.is_empty() && has_date_prefix && &line[..10] < cutoff.as_str() {
            dropped = true;
            continue;
        }
        out.push(line.to_string());
    }
    if dropped {
        let content: String = out.iter().map(|l| format!("{}\n", l)).collect();
        let _ = std::fs::write(&path, content);
    }
    out
}

/// 读日志尾部，挑一行能解释「为什么退出了」的证据。
///
/// ComfyUI 启动失败（端口被占、缺节点、显存不够）往往要几十秒后才退出，
/// 350ms 的早退检查抓不到；等状态从「运行中」掉回「已停止」时用它把原因带出来。
pub fn log_tail_reason(s: &ModelScript) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let path = s.log_actual_path();
    let mut f = std::fs::File::open(&path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(8 * 1024);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    let raw = String::from_utf8_lossy(&bytes);
    // 去掉 ANSI 颜色码，否则返回的字符串在界面里是一堆 [32m
    let mut clean = String::with_capacity(raw.len());
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            if it.peek() == Some(&'[') {
                it.next();
                for ch in it.by_ref() {
                    if ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            clean.push(c);
        }
    }
    // 只看「最后一个非空行」：正常退出时那里是 To see the GUI…，
    // 崩溃时才是 OSError/ImportError/Traceback 这类行。比在末尾几行里
    // 找关键词更准——ComfyUI 日志里常有被忽略的旧 ImportError，不能拿来定罪。
    let last = clean.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    let hit = [
        "already in use",
        "Traceback",
        "Exception",
        "Error",
        "error",
        "Failed",
        "failed",
        "失败",
    ]
    .iter()
    .any(|k| last.contains(k));
    if !hit {
        return None;
    }
    Some(last.chars().take(160).collect())
}

/// 调试追踪：启动流程的每个决策点落到 %TEMP%\ai-launcher-launch.log，
/// 用来回答「点了启动、提示已启动、一会儿又变已停止」到底死在哪一步。
pub fn trace(msg: &str) {
    // 默认不落盘：设 AI_LAUNCHER_TRACE=1 才写，排查「点了没起」时临时打开。
    if std::env::var_os("AI_LAUNCHER_TRACE").is_none() {
        return;
    }
    let path = std::env::temp_dir().join("ai-launcher-launch.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
}

/// 启动时日志降级的提示（主日志打不开 → 写了备用名），由 start_script 设置、
/// 调用方取走拼进成功消息。放在库里是因为 start_script 里那块 Windows 分支是
/// 独立作用域，局部变量带不出来。
fn log_note_slot() -> &'static std::sync::Mutex<Option<String>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn script_log_note(msg: String) {
    if let Ok(mut g) = log_note_slot().lock() {
        *g = Some(msg);
    }
}

pub fn take_script_log_note() -> Option<String> {
    log_note_slot().lock().ok().and_then(|mut g| g.take())
}

/// 读取日志尾部（供右下角速度/日志显示）。
/// 只读文件尾部（最多 64 KiB）再取最后 N 行。
/// 原来 `read_to_string` 把整个日志读进内存：llama-server 跑久了日志能到
/// 几十上百 MB，而 refresh 每 3 秒在主线程调一次，界面就会一顿一顿的。
pub fn read_tail_lines(path: &std::path::Path, lines: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return String::new(),
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let cap = 64 * 1024u64;
    let start = len.saturating_sub(cap);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if f.take(cap).read_to_end(&mut buf).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let all: Vec<&str> = text.lines().collect();
    // 从中间截断时第一行可能是半行，丢掉
    let skip = if start > 0 && all.len() > 1 { 1 } else { 0 };
    let tail = &all[skip..];
    let from = tail.len().saturating_sub(lines);
    tail[from..].join("\n")
}

#[derive(Clone, Default)]
pub struct StrataSnapshot {
    pub prefill_tok_s: Option<f64>,
    pub answer_tok_s: Option<f64>,
    pub context: Option<u64>,
    pub held_tokens: Option<u64>,
    // 与 Strata /metrics 接口字段对齐保留（构造时照填），UI 暂未消费，先免 dead_code
    #[allow(dead_code)]
    pub active: Option<u64>,
    #[allow(dead_code)]
    pub slots: Option<u64>,
}

/// 解析 Strata CLI 可执行路径：先读 scripts/strata-path.bat，再回落到本机 probe。
fn strata_cmd_from_env() -> Option<std::path::PathBuf> {
    let bat = scripts_dir().join("strata-path.bat");
    if let Ok(text) = std::fs::read_to_string(bat) {
        for line in text.lines() {
            let t = line.trim();
            if let Some(v) = t.strip_prefix("set \"STRATA=") {
                let p = v.trim_end_matches('"').trim();
                if !p.is_empty() {
                    return Some(std::path::PathBuf::from(p));
                }
            }
        }
    }
    let hint = crate::system::current_strata_hint();
    let bin = crate::system::StrataInfo::probe_with_hint(hint.as_deref()).bin;
    if !bin.is_empty() {
        return Some(std::path::PathBuf::from(bin));
    }
    None
}

/// 构造跨平台的 Strata CLI 调用命令：Windows `.cmd`/`.bat` 走 `win_cmd_batch` 防 `cmd /c` 剥引号，其余直接执行。
fn strata_cli_command(cmd: &std::path::Path, args: &[&str]) -> std::process::Command {
    #[cfg(target_os = "windows")]
    {
        let is_batch = cmd
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
            .unwrap_or(false);
        if is_batch {
            return crate::proc::win_cmd_batch(&cmd.to_string_lossy(), args);
        }
    }
    let mut c = crate::proc::hidden(cmd);
    c.args(args);
    c
}

fn strata_preset_from_script(s: &ModelScript) -> Option<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r#"--save-preset\s+"?([A-Za-z0-9_.-]+)"#).expect("valid preset regex")
    });
    let text = super::read_script_text(&s.path)?;
    re.captures(&text)?.get(1).map(|m| m.as_str().to_string())
}

/// 按 preset 名读取 strata 真实 API key（`strata launch --show-key --preset <preset>`）。
pub fn strata_api_key_for_preset(preset: &str) -> Option<String> {
    let preset = preset.trim();
    if preset.is_empty() {
        return None;
    }
    let cmd = strata_cmd_from_env()?;
    let c = strata_cli_command(&cmd, &["launch", "--show-key", "--preset", preset]);
    let (ok, stdout) = crate::system::run_cmd_timeout(
        c,
        std::time::Duration::from_secs(10),
        false,
    );
    if !ok && stdout.is_empty() {
        return None;
    }
    let key = stdout.trim().to_string();
    if key.is_empty() {
        None
    } else {
        Some(key)
    }
}

/// 取 strata 脚本的真实 API key（日志里是星号，用 `strata launch --show-key` 拿）。
pub fn strata_api_key(s: &ModelScript) -> Option<String> {
    let preset = strata_preset_from_script(s)?;
    strata_api_key_for_preset(&preset)
}

/// 解析 Strata `/v1/telemetry`（直接 JSON）或 `{"snapshot": ...}` 包装 JSON 为 `StrataSnapshot`。
pub(super) fn parse_strata_telemetry_json(body: &str) -> Option<StrataSnapshot> {
    let start = body.find('{')?;
    let end = body.rfind('}')?;
    if end < start {
        return None;
    }
    let v = serde_json::from_str::<serde_json::Value>(&body[start..=end]).ok()?;
    let snap = match v.get("snapshot") {
        Some(s) if s.is_object() => s,
        _ => &v,
    };
    if snap.get("rates").is_none() && snap.get("model").is_none() && snap.get("work").is_none() {
        return None;
    }
    Some(StrataSnapshot {
        prefill_tok_s: snap
            .get("rates")
            .and_then(|r| r.get("prefill_tok_s"))
            .and_then(|x| x.as_f64()),
        answer_tok_s: snap
            .get("rates")
            .and_then(|r| r.get("answer_tok_s"))
            .and_then(|x| x.as_f64()),
        context: snap
            .get("model")
            .and_then(|m| m.get("context"))
            .and_then(|x| x.as_u64()),
        active: snap
            .get("work")
            .and_then(|w| w.get("active"))
            .and_then(|x| x.as_u64()),
        slots: snap
            .get("work")
            .and_then(|w| w.get("slots_effective"))
            .and_then(|x| x.as_u64()),
        held_tokens: snap
            .get("work")
            .and_then(|w| w.get("slots"))
            .and_then(|s| s.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.get("held_tokens").and_then(|v| v.as_u64()))
                    .sum()
            }),
    })
}

/// 通过本机 HTTP `GET /v1/telemetry` 零子进程拉取 Strata 实时快照。
/// 先用已知 Key / 无鉴权直接请求；仅在 401/403 且存在 preset 时才刷新一次 preset key 并重试。
pub fn strata_snapshot(s: &ModelScript) -> Option<StrataSnapshot> {
    let port = port_override_for(&script_key(s)).unwrap_or_else(|| s.port.clone());
    let key0 = strata_fast_api_key(s, &port);
    match http_get_auth_status(&port, "/v1/telemetry", key0.as_deref()) {
        Ok(body) => parse_strata_telemetry_json(&body),
        Err(401 | 403) if strata_preset_from_script(s).is_some() => {
            let key1 = strata_api_key_cached(s, key0.is_some());
            if key1 != key0 {
                http_get_auth_status(&port, "/v1/telemetry", key1.as_deref())
                    .ok()
                    .and_then(|body| parse_strata_telemetry_json(&body))
            } else {
                None
            }
        }
        Err(_) => None,
    }
}

/// 通过本机 HTTP `GET /v1/telemetry` 零子进程拉取模型库直启 Strata 实时快照（支持无 key 服务与 401/403 preset key 重试）。
pub fn strata_snapshot_by_preset(port: &str, cache_id: &str, preset: &str) -> Option<StrataSnapshot> {
    let key0 = strata_fast_api_key_preset(cache_id, port);
    match http_get_auth_status(port, "/v1/telemetry", key0.as_deref()) {
        Ok(body) => parse_strata_telemetry_json(&body),
        Err(401 | 403) => {
            let key1 = strata_api_key_by_preset_cached(cache_id, preset, key0.is_some());
            if key1 != key0 {
                http_get_auth_status(port, "/v1/telemetry", key1.as_deref())
                    .ok()
                    .and_then(|body| parse_strata_telemetry_json(&body))
            } else {
                None
            }
        }
        Err(_) => None,
    }
}

pub fn read_log_tail(s: &ModelScript, lines: usize) -> String {
    read_tail_lines(&s.log_actual_path(), lines)
}

/// 清空某个脚本的日志文件（详情页「清空日志」按钮）。
/// 优先清空当前实际显示的日志（含备用 `<stem>.<pid>.log`），文件被运行中的进程占着时返回 false。
pub fn clear_log(s: &ModelScript) -> bool {
    let actual = s.log_actual_path();
    let ok = std::fs::File::create(&actual).is_ok();
    let main = s.log_path();
    if actual != main {
        let _ = std::fs::File::create(&main);
    }
    ok
}

/// 从一段文本里找速度单位（`tokens per second` / `tok/s` / `t/s`）前的数字，返回 `"NNN t/s"`。
fn extract_speed_num(text: &str) -> Option<String> {
    for unit in ["tokens per second", "tok/s", "t/s"] {
        if let Some(idx) = text.find(unit) {
            let prefix = &text[..idx];
            let mut num = String::new();
            for ch in prefix.chars().rev() {
                if ch.is_ascii_digit() || ch == '.' {
                    num.push(ch);
                } else if !num.is_empty() {
                    break;
                }
            }
            let num: String = num.chars().rev().collect();
            if !num.is_empty() && num.parse::<f64>().is_ok() {
                return Some(format!("{} t/s", num));
            }
        }
    }
    None
}

/// 把上下文 token 数格式化为易读字符串（整千字节显示如 `256K`）。
fn format_ctx_tokens(v: u64) -> String {
    if v.is_multiple_of(1024) {
        format!("{}K", v / 1024)
    } else {
        format!("{}", v)
    }
}

/// 从日志里提取速度信息（预填/解码速度），取日志中**最新**的一次推理结果。
/// 兼容原始 llama.cpp 日志（`prompt eval time ... tokens per second` / `eval time ...` / `tg = ... t/s`）
/// 以及 `--wrap` 中文日志（`预填速度 ... tok/s` / `输出完成 ... 速度 ... tok/s` / `已生成 ... 速度 ... tok/s`）。
/// 返回 (预填速度, 解码速度)，未推理过则为空字符串。
pub fn extract_speed(log: &str) -> (String, String) {
    let mut prompt = String::new(); // 预填速度
    let mut eval = String::new();   // 解码速度

    for line in log.lines() {
        // 先判类别：原始 llama.cpp + `--wrap` 中文格式
        let is_prompt = line.contains("prompt eval")
            || line.contains("预填速度")
            || (line.contains("预填") && (line.contains("tok/s") || line.contains("t/s")));
        let is_eval = (line.contains("eval time") && !line.contains("prompt eval"))
            || line.contains("tg =")
            || line.contains("tg=")
            || line.contains("输出完成")
            || line.contains("已生成")
            || (line.contains("解码") && (line.contains("tok/s") || line.contains("t/s")));

        // 若一行里同时含前缀数字（如 token 数）和速度，尽量从关键字后切分再提取
        let slice = if let Some(i) = line.find("预填速度") {
            &line[i..]
        } else if let Some(i) = line.find("预填") {
            &line[i..]
        } else if let Some(i) = line.find("解码") {
            &line[i..]
        } else {
            line
        };

        if let Some(sp) = extract_speed_num(slice) {
            if is_prompt {
                prompt = sp;
            } else if is_eval {
                eval = sp;
            } else if prompt.is_empty() {
                prompt = sp;
            } else {
                eval = sp;
            }
        }
    }

    (prompt, eval)
}

/// 运行时统计（预填/解码速度、草稿接受率、KV 上下文）。
#[derive(Clone, Default, Debug)]
pub struct RuntimeStats {
    pub prompt_speed: String,
    pub eval_speed: String,
    pub draft_accept: String,
    pub kv_ctx: String,
}

impl RuntimeStats {
    /// 用备用来源（如 `/metrics` 与 `/props`）补齐当前为空的字段。
    pub fn merge_fallback(&mut self, other: &RuntimeStats) {
        if self.prompt_speed.is_empty() && !other.prompt_speed.is_empty() {
            self.prompt_speed = other.prompt_speed.clone();
        }
        if self.eval_speed.is_empty() && !other.eval_speed.is_empty() {
            self.eval_speed = other.eval_speed.clone();
        }
        if self.draft_accept.is_empty() && !other.draft_accept.is_empty() {
            self.draft_accept = other.draft_accept.clone();
        }
        if self.kv_ctx.is_empty() && !other.kv_ctx.is_empty() {
            self.kv_ctx = other.kv_ctx.clone();
        }
    }
}

/// 从 `--wrap` 的中文行里解析草稿接受率，如 `🎲 MTP 草稿接受率 76%（41/54）`。
fn extract_wrap_draft_accept(line: &str) -> Option<String> {
    let idx = line.find("草稿接受率")?;
    let rest = &line[idx + "草稿接受率".len()..];
    // 优先用括号内的精确分子/分母（例如 `（41/54）` 或 `(41/54)`）保留一位小数
    let inner = rest
        .split_once('（')
        .and_then(|(_, r)| r.split_once('）').map(|(a, _)| a))
        .or_else(|| {
            rest.split_once('(')
                .and_then(|(_, r)| r.split_once(')').map(|(a, _)| a))
        });
    if let Some(frac) = inner {
        if let Some((a, b)) = frac.split_once('/') {
            if let (Ok(acc), Ok(gen)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                if gen > 0.0 {
                    return Some(format!("{:.1}%", acc / gen * 100.0));
                }
            }
        }
    }
    // 退而求其次：直接取 `%` 前的数字
    if let Some(pct) = rest.find('%') {
        let mut num = String::new();
        for ch in rest[..pct].chars().rev() {
            if ch.is_ascii_digit() || ch == '.' {
                num.push(ch);
            } else if !num.is_empty() {
                break;
            }
        }
        let num: String = num.chars().rev().collect();
        if let Ok(v) = num.parse::<f64>() {
            return Some(format!("{:.1}%", v));
        }
    }
    None
}

/// 从日志提取运行时统计（取日志中**最新**一条匹配）。各项无数据则为空字符串。
pub fn extract_stats(log: &str) -> RuntimeStats {
    let (prompt_speed, eval_speed) = extract_speed(log);

    // 草稿接受率：
    // 1. 原始 llama.cpp：`draft acceptance = 0.75926 ( 41 accepted / 54 generated)`
    // 2. `--wrap` 中文：`🎲 MTP 草稿接受率 76%（41/54）`
    let mut draft_accept = String::new();
    for line in log.lines() {
        if let Some(idx) = line.find("draft acceptance") {
            let rest = &line[idx + "draft acceptance".len()..];
            if let Some(eq) = rest.find('=') {
                let num = rest[eq + 1..].split_whitespace().next().unwrap_or("");
                if let Ok(v) = num.parse::<f64>() {
                    draft_accept = format!("{:.1}%", v * 100.0);
                }
            }
        } else if let Some(da) = extract_wrap_draft_accept(line) {
            draft_accept = da;
        }
    }

    // KV 上下文：
    // 1. 原始 llama.cpp：`n_ctx_slot = 262144` 或 `n_ctx = 262144`
    // 2. `--wrap` 中文：`上下文 262144 tokens`
    let mut kv_ctx = String::new();
    for line in log.lines() {
        if let Some(idx) = line.find("n_ctx_slot") {
            let rest = &line[idx + "n_ctx_slot".len()..];
            if let Some(eq) = rest.find('=') {
                let raw = rest[eq + 1..].split_whitespace().next().unwrap_or("");
                let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
                if let Ok(v) = digits.parse::<u64>() {
                    if v > 0 {
                        kv_ctx = format_ctx_tokens(v);
                    }
                }
            }
        } else if let Some(idx) = line.find("n_ctx =") {
            let rest = &line[idx + "n_ctx =".len()..];
            let raw = rest.split_whitespace().next().unwrap_or("");
            let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u64>() {
                if v > 0 {
                    kv_ctx = format_ctx_tokens(v);
                }
            }
        } else if let Some(idx) = line.find("上下文 ") {
            let rest = &line[idx + "上下文 ".len()..];
            let raw = rest.split_whitespace().next().unwrap_or("");
            let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u64>() {
                if v >= 512 {
                    kv_ctx = format_ctx_tokens(v);
                }
            }
        }
    }

    RuntimeStats {
        prompt_speed,
        eval_speed,
        draft_accept,
        kv_ctx,
    }
}

#[cfg(test)]
mod sse_bench_tests {
    use super::parse_sse_bench_line;

    #[test]
    fn test_parse_sse_bench_line_variants() {
        let (has, pp, tg, comp) = parse_sse_bench_line(
            r#"data: {"choices":[{"delta":{"content":"你好"}}]}"#,
        );
        assert!(has);
        assert_eq!(pp, None);
        assert_eq!(tg, None);
        assert_eq!(comp, None);

        let (has2, pp2, tg2, comp2) = parse_sse_bench_line(
            r#"data: {"choices":[{"delta":{"reasoning_content":"思考"}}],"timings":{"prompt_per_second":1234.5,"predicted_per_second":210.4},"usage":{"completion_tokens":88}}"#,
        );
        assert!(has2);
        assert_eq!(pp2, Some(1234.5));
        assert_eq!(tg2, Some(210.4));
        assert_eq!(comp2, Some(88));

        let (has3, _, _, _) = parse_sse_bench_line("data: [DONE]");
        assert!(!has3);
    }

    #[test]
    fn test_base64_encode() {
        assert_eq!(super::base64_encode(b""), "");
        assert_eq!(super::base64_encode(b"f"), "Zg==");
        assert_eq!(super::base64_encode(b"fo"), "Zm8=");
        assert_eq!(super::base64_encode(b"foo"), "Zm9v");
        assert_eq!(super::base64_encode(b"hello!"), "aGVsbG8h");
    }

    #[test]
    fn test_parse_strata_telemetry_non_object_fields_no_panic() {
        let bad = r#"{"rates":null,"model":"oops","work":123}"#;
        let snap = super::parse_strata_telemetry_json(bad).unwrap();
        assert_eq!(snap.prefill_tok_s, None);
        assert_eq!(snap.context, None);
        assert_eq!(snap.active, None);
    }
}

