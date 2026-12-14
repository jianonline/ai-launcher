//! AI Launcher 的 Tauri v2 壳。
//!
//! 阶段一骨架：先验证 Tauri command / event 通路，暂不引入主 crate（主 crate 目前
//! 只有 bin target，需要先拆出 lib 才能被 path 依赖）。command 命名与将来真实功能
//! 一一对应，迁移面板时直接在实现里换成主 crate 的逻辑即可。

use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

const STREAM_POLL_MS: u64 = 400;
static NEXT_STREAM_ID: AtomicU64 = AtomicU64::new(1);

/// 正在运行的日志 tail 流（id -> 停止位），随窗口关闭全部终止。
pub struct LogStreams(Mutex<HashMap<u64, Arc<AtomicBool>>>);

impl Default for LogStreams {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

impl Drop for LogStreams {
    fn drop(&mut self) {
        for stop in self.0.lock().unwrap_or_else(|e| e.into_inner()).values() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Serialize)]
pub struct AppInfo {
    name: String,
    version: String,
    os: String,
    arch: String,
    family: String,
}

/// 演示 command 1：应用与运行环境信息（对应主 crate 的 system 模块能力）。
#[tauri::command]
fn get_app_info() -> AppInfo {
    AppInfo {
        name: env!("CARGO_PKG_NAME").to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        family: std::env::consts::FAMILY.to_string(),
    }
}

#[derive(Serialize)]
pub struct ScriptEntry {
    name: String,
    path: String,
    size: u64,
    modified_ms: u64,
}

/// 演示 command 2：列目录下的启动脚本（.sh / .bat），按名称排序。
#[tauri::command]
fn list_scripts(dir: String) -> Result<Vec<ScriptEntry>, String> {
    let rd = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir))?
        .collect::<Result<Vec<_>, _>>().map_err(|e| format!("读取目录项失败: {e}"))?;
    let mut out: Vec<ScriptEntry> = rd
        .iter()
        .filter_map(|e| {
            let p = e.path();
            let ext = p.extension()?.to_str()?.to_ascii_lowercase();
            if !matches!(ext.as_str(), "sh" | "bat") {
                return None;
            }
            let md = e.metadata().ok()?;
            let modified_ms = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            Some(ScriptEntry {
                name: p.file_stem()?.to_string_lossy().into_owned(),
                path: p.to_string_lossy().into_owned(),
                size: md.len(),
                modified_ms,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

#[derive(Serialize)]
pub struct ScriptHealth {
    path: String,
    kind: Option<String>,
    healthy: bool,
    reason: Option<String>,
}

#[derive(Serialize)]
pub struct ModelScriptRow {
    num: String,
    name: String,
    kind: String,
    port: String,
    path: String,
    running: bool,
    loading: bool,
    strata_tag: String,
}

/// 真实逻辑 command：主 crate 的 scan_scripts + 运行状态探测（进程快照比对）。
/// 扫描 + ps/PowerShell 进程快照可能要几百毫秒，放阻塞线程池。
#[tauri::command]
async fn list_model_scripts() -> Result<Vec<ModelScriptRow>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(ai_launcher::api::list_model_scripts()
            .into_iter()
            .map(|s| ModelScriptRow {
                num: s.num,
                name: s.name,
                kind: s.kind,
                port: s.port,
                path: s.path,
                running: s.running,
                loading: s.loading,
                strata_tag: s.strata_tag,
            })
            .collect())
    })
    .await
    .map_err(|e| format!("join 失败: {e}"))?
}

/// 真实逻辑 command：启动脚本（互斥清场 / 常驻保留走主 crate 全套逻辑）。
#[tauri::command]
async fn start_model_script(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::start_model_script(&path))
        .await
        .map_err(|e| format!("join 失败: {e}"))?
}

/// 真实逻辑 command：停止脚本。
#[tauri::command]
async fn stop_model_script(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::stop_model_script(&path))
        .await
        .map_err(|e| format!("join 失败: {e}"))?
}

/// 真实逻辑 command：系统状态（显存/温度/占用），供遥测图表轮询。
#[tauri::command]
async fn system_status() -> Result<Vec<(String, String)>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::system_status)
        .await
        .map_err(|e| format!("join 失败: {e}"))
}

/// 真实逻辑 command：脚本体检 —— 直接复用主 crate 的 check_script_health，
/// 校验脚本正文里引用的主模型 / Strata 运行配置 / 视觉与分片伴随文件是否还在。
/// 这是「壳调主 crate」的第一个样板：逻辑零重写，只做类型映射。
#[tauri::command]
fn check_script_health(path: String) -> Result<ScriptHealth, String> {
    let p = Path::new(&path);
    if !p.is_file() {
        return Err(format!("脚本不存在：{path}"));
    }
    let Some(kind) = ai_launcher::api::detect_script_kind(p) else {
        return Ok(ScriptHealth {
            path,
            kind: None,
            healthy: false,
            reason: Some("无法判定脚本种类（路径与内容都不像 llama/strata/sd）".into()),
        });
    };
    let reason = ai_launcher::api::check_script_health(p, kind);
    Ok(ScriptHealth {
        path,
        kind: Some(kind.label().to_string()),
        healthy: reason.is_none(),
        reason,
    })
}

/// 调参：读脚本当前参数（llama.cpp 组）。同步 IO 走阻塞线程池，别堵 UI 线程。
#[tauri::command]
async fn get_script_tune(path: String) -> Result<ai_launcher::api::ScriptTune, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::load_script_tune(&path))
        .await
        .map_err(|e| format!("任务失败：{e}"))?
}

/// 设置页：读 config.json 的界面可编辑子集。
#[tauri::command]
async fn get_app_config() -> Result<ai_launcher::api::AppConfig, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::load_app_config)
        .await
        .map_err(|e| format!("任务失败：{e}"))
}

/// 设置页：保存 config.json（未涉及的字段原样保留）。
#[tauri::command]
async fn set_app_config(cfg: ai_launcher::api::AppConfig) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::save_app_config(cfg))
        .await
        .map_err(|e| format!("任务失败：{e}"))?
}

/// 自动寻优：跑 llama-bench 实测 ngl/fa 组合（可能数分钟），结果只填表单不落盘。
#[tauri::command]
async fn auto_tune_script(path: String) -> Result<ai_launcher::api::ScriptTune, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::auto_tune_script(&path))
        .await
        .map_err(|e| format!("任务失败：{e}"))?
}

/// 调参：把表单值写回脚本（只改 llama-server 行，注释与其它行原样保留）。
#[tauri::command]
async fn set_script_tune(path: String, params: ai_launcher::api::TuneParams) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::save_script_tune(&path, params))
        .await
        .map_err(|e| format!("任务失败：{e}"))?
}

/// 读文件尾部 N 行（对应主 crate 的日志查看能力）。
#[tauri::command]
fn read_log_tail(path: String, lines: u32) -> Result<Vec<String>, String> {
    let lines = lines.clamp(1, 2000).max(1) as usize;
    if !Path::new(&path).is_file() {
        return Err(format!("文件不存在：{path}"));
    }
    let mut f = std::fs::File::open(&path).map_err(|e| format!("打开失败: {e}"))?;
    let len = f.metadata().map_err(|e| format!("stat 失败: {e}"))?.len();
    let window = (lines as u64) * 512; // 平均行长 512B 的宽松估计，足够覆盖短行场景
    let start = len.saturating_sub(window);
    f.seek(SeekFrom::Start(start)).map_err(|e| format!("seek 失败: {e}"))?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).map_err(|e| format!("读取失败: {e}"))?;
    let text = String::from_utf8_lossy(&buf);
    let mut all: Vec<&str> = text.lines().collect();
    if start > 0 {
        // 从窗口中间开始的整段内容首行大概率是半行，直接丢弃
        if !all.is_empty() {
            all.remove(0);
        }
    }
    let skip = all.len().saturating_sub(lines);
    Ok(all.iter().skip(skip).map(|s| s.to_string()).collect())
}

/// 演示 command 4：后台线程 tail 日志文件，逐行 emit `log-line` 事件。
/// 返回流 id，供 stop_log_stream 终止。这是「UI 驱动翻转」的样板：
/// egui 的共享 Mutex 轮询在这里换成 command + event 推送。
#[tauri::command]
fn start_log_stream(
    app: AppHandle,
    state: State<'_, LogStreams>,
    path: String,
) -> Result<u64, String> {
    if !Path::new(&path).is_file() {
        return Err(format!("文件不存在：{path}"));
    }
    let mut f = std::fs::File::open(&path).map_err(|e| format!("打开失败: {e}"))?;
    let offset = f.seek(SeekFrom::End(0)).map_err(|e| format!("seek 失败: {e}"))?;
    let id = NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed);
    let stop = Arc::new(AtomicBool::new(false));
    state
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, stop.clone());

    let app = app.clone();
    std::thread::spawn(move || {
        let file = std::fs::File::open(&path);
        let Ok(mut f) = file else { return; };
        let mut pos = offset;
        let mut carry = String::new();
        loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Ok(md) = f.metadata() else { break; };
            if md.len() > pos {
                let _ = f.seek(SeekFrom::Start(pos));
                let mut buf = Vec::with_capacity((md.len() - pos).min(1 << 20) as usize);
                if f.read_to_end(&mut buf).is_ok() {
                    pos += buf.len() as u64;
                    carry.push_str(&String::from_utf8_lossy(&buf));
                    while let Some(i) = carry.find('\n') {
                        let line: String = carry.drain(..=i).collect();
                        let line = line.trim_end_matches(['\r', '\n']).to_string();
                        if app.emit("log-line", serde_json::json!({ "stream": id, "line": line })).is_err() {
                            return; // 前端已关，直接退出
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(STREAM_POLL_MS));
        }
    });
    Ok(id)
}

/// 停止一个日志流。
#[tauri::command]
fn stop_log_stream(state: State<'_, LogStreams>, id: u64) {
    if let Some(stop) = state.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&id) {
        stop.store(true, Ordering::Relaxed);
    }
}

/// 演示 command 5：往返回声，验证前端 -> Rust -> 前端的最小通路。
#[tauri::command]
fn ping_pong(msg: String) -> String {
    format!("rust echo: {msg}")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(LogStreams::default())
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            list_scripts,
            list_model_scripts,
            start_model_script,
            stop_model_script,
            check_script_health,
            get_script_tune,
            set_script_tune,
            auto_tune_script,
            get_app_config,
            set_app_config,
            system_status,
            read_log_tail,
            start_log_stream,
            stop_log_stream,
            ping_pong
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}