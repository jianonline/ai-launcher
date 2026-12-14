//! AI Launcher 的 Tauri v2 壳。
//!
//! 阶段一骨架：先验证 Tauri command / event 通路，暂不引入主 crate（主 crate 目前
//! 只有 bin target，需要先拆出 lib 才能被 path 依赖）。command 命名与将来真实功能
//! 一一对应，迁移面板时直接在实现里换成主 crate 的逻辑即可。

use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

const STREAM_POLL_MS: u64 = 400;
static NEXT_STREAM_ID: AtomicU64 = AtomicU64::new(1);

/// 正在运行的日志 tail 流（id -> 停止位），随窗口关闭全部终止。
pub struct LogStreams(Mutex<HashMap<u64, Arc<AtomicBool>>>);

/// Tauri 进程级路由句柄；最后一个 Arc 释放时 RouterHandle::drop 会停止监听线程。
#[derive(Default)]
pub struct RouterState(Arc<Mutex<ai_launcher::api::RouterHandle>>);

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
    let rd = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取目录项失败: {e}"))?;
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
async fn start_model_script(state: State<'_, RouterState>, path: String) -> Result<String, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(kind) = ai_launcher::api::detect_script_kind(Path::new(&path)) {
            ai_launcher::api::clear_router_script_state(
                &router.lock().unwrap_or_else(|e| e.into_inner()),
                kind,
            );
        }
        ai_launcher::api::start_model_script(&path)
    })
    .await
    .map_err(|e| format!("join 失败: {e}"))?
}

/// 真实逻辑 command：停止脚本。
#[tauri::command]
async fn stop_model_script(state: State<'_, RouterState>, path: String) -> Result<String, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(kind) = ai_launcher::api::detect_script_kind(Path::new(&path)) {
            ai_launcher::api::clear_router_script_state(
                &router.lock().unwrap_or_else(|e| e.into_inner()),
                kind,
            );
        }
        ai_launcher::api::stop_model_script(&path)
    })
    .await
    .map_err(|e| format!("join 失败: {e}"))?
}

#[tauri::command]
async fn read_script_document(path: String) -> Result<ai_launcher::api::ScriptDocument, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::read_script_document(&path))
        .await
        .map_err(|e| format!("读取脚本文档任务失败：{e}"))?
}

#[tauri::command]
async fn save_script_document(
    path: String,
    content: String,
    expected_modified_ms: u64,
) -> Result<ai_launcher::api::ScriptDocument, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::save_script_document(&path, &content, expected_modified_ms)
    })
    .await
    .map_err(|e| format!("保存脚本文档任务失败：{e}"))?
}

#[tauri::command]
async fn script_log_path(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::script_log_path(&path))
        .await
        .map_err(|e| format!("解析脚本日志路径任务失败：{e}"))?
}

#[tauri::command]
async fn reveal_path(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::reveal_path(&path))
        .await
        .map_err(|e| format!("定位文件任务失败：{e}"))?
}

#[tauri::command]
async fn import_script() -> Result<ai_launcher::api::ScriptMutationResult, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::import_script)
        .await
        .map_err(|e| format!("导入脚本任务失败：{e}"))?
}

#[tauri::command]
async fn import_script_from(path: String) -> Result<ai_launcher::api::ScriptMutationResult, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::import_script_from(Path::new(&path)))
        .await
        .map_err(|e| format!("导入脚本任务失败：{e}"))?
}

#[tauri::command]
async fn import_strata_json(path: String) -> Result<ai_launcher::api::ScriptMutationResult, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::import_strata_json(Path::new(&path)))
        .await
        .map_err(|e| format!("导入 Strata 配置任务失败：{e}"))?
}

#[tauri::command]
async fn delete_scripts(paths: Vec<String>) -> Result<ai_launcher::api::BatchDeleteResult, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::delete_scripts(paths))
        .await
        .map_err(|e| format!("删除脚本任务失败：{e}"))?
}

#[tauri::command]
async fn rename_script(path: String, new_name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::rename_script(&path, &new_name))
        .await
        .map_err(|e| format!("改名任务失败：{e}"))?
}

#[tauri::command]
async fn script_detail(path: String) -> Result<ai_launcher::api::ScriptDetail, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::script_detail(&path))
        .await
        .map_err(|e| format!("读取脚本详情任务失败：{e}"))?
}

#[tauri::command]
async fn set_script_port(path: String, port: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::set_script_port(&path, &port))
        .await
        .map_err(|e| format!("保存端口任务失败：{e}"))?
}

#[tauri::command]
async fn set_script_kind(path: String, kind: String) -> Result<ai_launcher::api::ScriptMutationResult, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::set_script_kind(&path, &kind))
        .await
        .map_err(|e| format!("改分类任务失败：{e}"))?
}

#[tauri::command]
async fn set_script_note(path: String, note: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::set_script_note(&path, &note))
        .await
        .map_err(|e| format!("保存备注任务失败：{e}"))?
}

#[tauri::command]
async fn open_script_page(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::open_script_page(&path))
        .await
        .map_err(|e| format!("打开网页任务失败：{e}"))?
}

#[tauri::command]
async fn open_script_in_editor(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::open_script_in_editor(&path))
        .await
        .map_err(|e| format!("打开编辑器任务失败：{e}"))?
}

#[tauri::command]
async fn pick_strata_json_file() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::pick_strata_json_file)
        .await
        .map_err(|e| format!("选择配置文件任务失败：{e}"))
}

#[tauri::command]
async fn attach_script_strata_json(path: String, json_path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::attach_script_strata_json(&path, &json_path)
    })
    .await
    .map_err(|e| format!("关联配置任务失败：{e}"))?
}

#[tauri::command]
async fn script_to_model_library(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::script_to_model_library(&path))
        .await
        .map_err(|e| format!("转入模型库任务失败：{e}"))?
}

#[tauri::command]
async fn export_library_model_script(name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::export_library_model_script(&name)
    })
    .await
    .map_err(|e| format!("导出模型脚本任务失败：{e}"))?
}

/// 模型库：读取 models.json，并复用主 crate 的进程 / 端口归属探测。
#[tauri::command]
async fn list_library_models() -> Result<Vec<ai_launcher::api::LibraryModelRow>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::list_library_models)
        .await
        .map_err(|e| format!("模型库列表任务失败：{e}"))
}

#[tauri::command]
async fn start_library_model(
    state: State<'_, RouterState>,
    name: String,
) -> Result<String, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::clear_router_model_state(
            &router.lock().unwrap_or_else(|e| e.into_inner()),
            &name,
        );
        ai_launcher::api::start_library_model(&name)
    })
    .await
    .map_err(|e| format!("模型库启动任务失败：{e}"))?
}

#[tauri::command]
async fn stop_library_model(state: State<'_, RouterState>, name: String) -> Result<String, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::clear_router_model_state(
            &router.lock().unwrap_or_else(|e| e.into_inner()),
            &name,
        );
        ai_launcher::api::stop_library_model(&name)
    })
    .await
    .map_err(|e| format!("模型库停止任务失败：{e}"))?
}

#[tauri::command]
async fn toggle_library_model_pin(name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::toggle_library_model_pin(&name))
        .await
        .map_err(|e| format!("模型星标任务失败：{e}"))?
}

#[tauri::command]
async fn update_library_model_metadata(
    state: State<'_, RouterState>,
    name: String,
    new_name: String,
    note: String,
    tags: Vec<String>,
    engine: String,
) -> Result<String, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result =
            ai_launcher::api::update_library_model_metadata(&name, &new_name, &note, tags, &engine);
        // 成功或回滚后都从磁盘重建路由快照，避免名称或引擎状态不一致。
        ai_launcher::api::sync_router(&mut router.lock().unwrap_or_else(|e| e.into_inner()));
        result
    })
    .await
    .map_err(|e| format!("模型元数据更新任务失败：{e}"))?
}

#[tauri::command]
async fn relocate_library_model(
    state: State<'_, RouterState>,
    name: String,
    path: String,
) -> Result<String, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = ai_launcher::api::relocate_library_model(&name, &path);
        ai_launcher::api::sync_router(&mut router.lock().unwrap_or_else(|e| e.into_inner()));
        result
    })
    .await
    .map_err(|e| format!("模型文件重定位任务失败：{e}"))?
}

#[tauri::command]
async fn set_library_model_vision(
    state: State<'_, RouterState>,
    name: String,
    path: String,
) -> Result<String, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = ai_launcher::api::set_library_model_vision(&name, &path);
        // 运行中允许修改视觉元数据，因此无论结果如何都同步路由快照。
        ai_launcher::api::sync_router(&mut router.lock().unwrap_or_else(|e| e.into_inner()));
        result
    })
    .await
    .map_err(|e| format!("模型视觉文件更新任务失败：{e}"))?
}

#[tauri::command]
async fn remove_library_model(
    state: State<'_, RouterState>,
    name: String,
) -> Result<String, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = ai_launcher::api::remove_library_model(&name);
        ai_launcher::api::sync_router(&mut router.lock().unwrap_or_else(|e| e.into_inner()));
        result
    })
    .await
    .map_err(|e| format!("模型移除任务失败：{e}"))?
}

#[tauri::command]
async fn pick_library_vision_file() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::pick_library_vision_file)
        .await
        .map_err(|e| format!("视觉文件选择任务失败：{e}"))
}

#[tauri::command]
async fn list_library_model_presets(
    engine: String,
) -> Result<Vec<ai_launcher::api::TunePreset>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::list_library_model_presets(&engine)
    })
    .await
    .map_err(|e| format!("读取调参预设任务失败：{e}"))
}

#[tauri::command]
async fn save_library_model_preset(
    name: String,
    engine: String,
    params: ai_launcher::api::ModelParams,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::save_library_model_preset(&name, &engine, params)
    })
    .await
    .map_err(|e| format!("保存调参预设任务失败：{e}"))?
}

#[tauri::command]
async fn delete_library_model_preset(name: String, engine: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::delete_library_model_preset(&name, &engine)
    })
    .await
    .map_err(|e| format!("删除调参预设任务失败：{e}"))?
}

#[tauri::command]
async fn test_library_model(
    name: String,
    prompt: String,
    history: Vec<(String, String)>,
    image_path: Option<String>,
    max_tokens: u32,
) -> Result<ai_launcher::api::QuickChatReply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let image_path = image_path.map(std::path::PathBuf::from);
        ai_launcher::api::test_library_model(
            &name,
            &prompt,
            &history,
            image_path.as_deref(),
            max_tokens,
        )
    })
    .await
    .map_err(|e| format!("模型快速测试任务失败：{e}"))?
}

#[tauri::command]
async fn pick_library_chat_image() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::pick_library_chat_image)
        .await
        .map_err(|e| format!("聊天图片选择任务失败：{e}"))
}

#[tauri::command]
async fn pick_library_model_files() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::pick_library_model_files)
        .await
        .map_err(|e| format!("模型文件选择任务失败：{e}"))
}

#[tauri::command]
async fn pick_library_model_directory() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::pick_library_model_directory)
        .await
        .map_err(|e| format!("模型目录选择任务失败：{e}"))
}

#[tauri::command]
async fn import_library_models(
    paths: Vec<String>,
) -> Result<ai_launcher::api::ImportModelsResult, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::import_library_models(paths))
        .await
        .map_err(|e| format!("模型导入任务失败：{e}"))?
}

#[tauri::command]
async fn fetch_hub_files(
    input: String,
    source: String,
    hf_mirror: bool,
) -> Result<ai_launcher::api::HubFilesResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::fetch_hub_files(input, source, hf_mirror)
    })
    .await
    .map_err(|e| format!("仓库文件解析任务失败：{e}"))?
}

#[tauri::command]
fn start_hub_download(
    selected_model: String,
    selected_vision: String,
    dest_dir: String,
) -> Result<(), String> {
    ai_launcher::api::start_hub_download(selected_model, selected_vision, dest_dir)
}

#[tauri::command]
fn get_hub_download_state() -> ai_launcher::api::HubDownloadState {
    ai_launcher::api::get_hub_download_state()
}

#[tauri::command]
fn cancel_hub_download() {
    ai_launcher::api::cancel_hub_download()
}

#[tauri::command]
async fn pick_hub_download_directory() -> Result<Option<String>, String> {
    Ok(
        tauri::async_runtime::spawn_blocking(ai_launcher::api::pick_hub_download_directory)
            .await
            .map_err(|e| format!("下载目录选择任务失败：{e}"))?,
    )
}

#[tauri::command]
async fn clean_hub_part_files(
    dest_dir: String,
) -> Result<ai_launcher::api::HubCleanResult, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::clean_hub_part_files(dest_dir))
        .await
        .map_err(|e| format!("临时文件清理任务失败：{e}"))?
}

#[tauri::command]
async fn get_library_model_tune(
    name: String,
) -> Result<ai_launcher::api::LibraryModelTune, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::get_library_model_tune(&name))
        .await
        .map_err(|e| format!("读取模型调参任务失败：{e}"))?
}

#[tauri::command]
async fn save_library_model_tune(
    name: String,
    params: ai_launcher::api::ModelParams,
    mmproj: String,
) -> Result<ai_launcher::api::LibraryModelTune, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::save_library_model_tune(&name, params, mmproj)
    })
    .await
    .map_err(|e| format!("保存模型调参任务失败：{e}"))?
}

#[tauri::command]
async fn reset_library_model_tune(
    name: String,
) -> Result<ai_launcher::api::LibraryModelTune, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::reset_library_model_tune(&name))
        .await
        .map_err(|e| format!("恢复模型默认参数任务失败：{e}"))?
}

#[tauri::command]
async fn auto_tune_library_model(
    name: String,
) -> Result<ai_launcher::api::LibraryModelTune, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::auto_tune_library_model(&name))
        .await
        .map_err(|e| format!("模型实测调优任务失败：{e}"))?
}

#[tauri::command]
async fn recommend_library_model_tune(
    name: String,
) -> Result<ai_launcher::api::LibraryModelTune, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::recommend_library_model_tune(&name)
    })
    .await
    .map_err(|e| format!("模型显存推荐任务失败：{e}"))?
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
async fn get_app_config(
    state: State<'_, RouterState>,
) -> Result<ai_launcher::api::AppConfig, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::sync_router(&mut router.lock().unwrap_or_else(|e| e.into_inner()));
        ai_launcher::api::load_app_config()
    })
    .await
    .map_err(|e| format!("任务失败：{e}"))
}

/// 设置页：保存 config.json（未涉及的字段原样保留）。
#[tauri::command]
async fn set_app_config(
    state: State<'_, RouterState>,
    cfg: ai_launcher::api::AppConfig,
) -> Result<(), String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::save_app_config(cfg)?;
        ai_launcher::api::sync_router(&mut router.lock().unwrap_or_else(|e| e.into_inner()));
        Ok(())
    })
    .await
    .map_err(|e| format!("任务失败：{e}"))?
}

#[tauri::command]
async fn check_app_update() -> Result<ai_launcher::api::AppUpdateResult, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::check_app_update)
        .await
        .map_err(|e| format!("应用更新检查任务失败：{e}"))
}

#[tauri::command]
async fn open_app_release() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::open_app_release)
        .await
        .map_err(|e| format!("打开应用发布页任务失败：{e}"))?
}

#[tauri::command]
async fn export_app_backup() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::export_app_backup)
        .await
        .map_err(|e| format!("导出配置备份任务失败：{e}"))?
}

#[tauri::command]
async fn import_app_backup(
    state: State<'_, RouterState>,
) -> Result<ai_launcher::api::BackupImportResult, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::import_app_backup(&mut router.lock().unwrap_or_else(|e| e.into_inner()))
    })
    .await
    .map_err(|e| format!("导入配置备份任务失败：{e}"))?
}

#[tauri::command]
async fn get_lan_ips() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::get_lan_ips)
        .await
        .map_err(|e| format!("局域网 IP 检测任务失败：{e}"))
}

#[tauri::command]
async fn open_lan_firewall() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::open_lan_firewall)
        .await
        .map_err(|e| format!("防火墙任务失败：{e}"))?
}

#[tauri::command]
async fn get_router_status(
    state: State<'_, RouterState>,
) -> Result<ai_launcher::api::RouterStatusDto, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut router = router.lock().unwrap_or_else(|e| e.into_inner());
        ai_launcher::api::sync_router(&mut router);
        ai_launcher::api::get_router_status(&router)
    })
    .await
    .map_err(|e| format!("路由状态任务失败：{e}"))
}

#[tauri::command]
async fn list_router_logs(
    state: State<'_, RouterState>,
) -> Result<Vec<ai_launcher::api::RouterLogEntryDto>, String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::list_router_logs(&router.lock().unwrap_or_else(|e| e.into_inner()))
    })
    .await
    .map_err(|e| format!("路由日志任务失败：{e}"))
}

#[tauri::command]
async fn clear_router_logs(state: State<'_, RouterState>) -> Result<(), String> {
    let router = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::clear_router_logs(&router.lock().unwrap_or_else(|e| e.into_inner()));
    })
    .await
    .map_err(|e| format!("清空路由日志任务失败：{e}"))
}

/// 设置页：通用原生目录选择器，取消返回 null。
#[tauri::command]
async fn pick_settings_directory() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::pick_directory_path)
        .await
        .map_err(|e| format!("目录选择任务失败：{e}"))
}

/// 设置页：校验引擎/出图目录并读取可用版本，不修改配置。
#[tauri::command]
async fn check_engine_path(
    kind: String,
    path: String,
    comfy_path: Option<String>,
) -> Result<ai_launcher::api::EnginePathStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ai_launcher::api::inspect_engine_path(&kind, &path, comfy_path.as_deref())
    })
    .await
    .map_err(|e| format!("引擎路径检测任务失败：{e}"))?
}

#[tauri::command]
async fn get_engine_management_state() -> Result<ai_launcher::api::EngineManagementState, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::load_engine_management_state)
        .await
        .map_err(|e| format!("读取引擎管理状态任务失败：{e}"))?
}

#[tauri::command]
async fn start_engine_update(kind: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::start_engine_update(&kind))
        .await
        .map_err(|e| format!("启动引擎更新任务失败：{e}"))?
}

#[tauri::command]
async fn clear_engine_job() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(ai_launcher::api::clear_engine_job)
        .await
        .map_err(|e| format!("清除引擎任务失败：{e}"))?
}

#[tauri::command]
async fn switch_llama_version(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::switch_llama_version(&path))
        .await
        .map_err(|e| format!("切换 llama.cpp 版本任务失败：{e}"))?
}

#[tauri::command]
async fn delete_llama_version(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::delete_llama_version(&path))
        .await
        .map_err(|e| format!("删除 llama.cpp 版本任务失败：{e}"))?
}

#[tauri::command]
async fn open_engine_directory(kind: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || ai_launcher::api::open_engine_directory(&kind))
        .await
        .map_err(|e| format!("打开引擎目录任务失败：{e}"))?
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
    f.seek(SeekFrom::Start(start))
        .map_err(|e| format!("seek 失败: {e}"))?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf)
        .map_err(|e| format!("读取失败: {e}"))?;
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
    let offset = f
        .seek(SeekFrom::End(0))
        .map_err(|e| format!("seek 失败: {e}"))?;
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
        let Ok(mut f) = file else {
            return;
        };
        let mut pos = offset;
        let mut carry = String::new();
        loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Ok(md) = f.metadata() else {
                break;
            };
            if md.len() < pos {
                // 日志被截断或重建后从文件头重新读取，并丢弃截断前的半行。
                pos = 0;
                carry.clear();
            }
            if md.len() > pos {
                let _ = f.seek(SeekFrom::Start(pos));
                let mut buf = Vec::with_capacity((md.len() - pos).min(1 << 20) as usize);
                if f.read_to_end(&mut buf).is_ok() {
                    pos += buf.len() as u64;
                    carry.push_str(&String::from_utf8_lossy(&buf));
                    while let Some(i) = carry.find('\n') {
                        let line: String = carry.drain(..=i).collect();
                        let line = line.trim_end_matches(['\r', '\n']).to_string();
                        if app
                            .emit(
                                "log-line",
                                serde_json::json!({ "stream": id, "line": line }),
                            )
                            .is_err()
                        {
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
    if let Some(stop) = state
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id)
    {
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
        .manage(RouterState::default())
        .setup(|app| {
            let state = app.state::<RouterState>();
            ai_launcher::api::sync_router(&mut state.0.lock().unwrap_or_else(|e| e.into_inner()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            list_scripts,
            list_model_scripts,
            start_model_script,
            stop_model_script,
            read_script_document,
            save_script_document,
            script_log_path,
            reveal_path,
            import_script,
            import_script_from,
            import_strata_json,
            delete_scripts,
            rename_script,
            script_detail,
            set_script_port,
            set_script_kind,
            set_script_note,
            open_script_page,
            open_script_in_editor,
            pick_strata_json_file,
            attach_script_strata_json,
            script_to_model_library,
            export_library_model_script,
            list_library_models,
            start_library_model,
            stop_library_model,
            toggle_library_model_pin,
            update_library_model_metadata,
            relocate_library_model,
            set_library_model_vision,
            remove_library_model,
            pick_library_vision_file,
            list_library_model_presets,
            save_library_model_preset,
            delete_library_model_preset,
            test_library_model,
            pick_library_chat_image,
            pick_library_model_files,
            pick_library_model_directory,
            import_library_models,
            fetch_hub_files,
            start_hub_download,
            get_hub_download_state,
            cancel_hub_download,
            pick_hub_download_directory,
            clean_hub_part_files,
            get_library_model_tune,
            save_library_model_tune,
            reset_library_model_tune,
            auto_tune_library_model,
            recommend_library_model_tune,
            check_script_health,
            get_script_tune,
            set_script_tune,
            auto_tune_script,
            get_app_config,
            set_app_config,
            check_app_update,
            open_app_release,
            export_app_backup,
            import_app_backup,
            get_lan_ips,
            open_lan_firewall,
            get_router_status,
            list_router_logs,
            clear_router_logs,
            pick_settings_directory,
            check_engine_path,
            get_engine_management_state,
            start_engine_update,
            clear_engine_job,
            switch_llama_version,
            delete_llama_version,
            open_engine_directory,
            system_status,
            read_log_tail,
            start_log_stream,
            stop_log_stream,
            ping_pong
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
