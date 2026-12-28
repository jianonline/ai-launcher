//! 配置读写：llama.cpp 路径等设置，存 config.json（项目根目录）。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// ---- 字段级宽松反序列化 helper ----
// config.json 常被手改，旧版 load() 对单个字段类型对不上时只回落该字段默认值。
// 下面的 helper 逐一保持这套语义，避免「一个字段笔误 → 整份配置解析失败、
// 被当成损坏文件备份清空」。缺失字段由容器级 #[serde(default)] 按 Default 回落。

/// 字符串字段：非字符串回落 ""（旧 as_str().unwrap_or("") 语义）。
fn de_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_str()
        .unwrap_or("")
        .to_string())
}

/// bool 字段：非 bool 回落 false。
fn de_bool_false<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_bool().unwrap_or(false))
}

/// bool 字段：非 bool 回落 true（comfy_pure / auto_check_update 的旧语义）。
fn de_bool_true<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_bool().unwrap_or(true))
}

/// 对话端口：非字符串或空串回落 "8090"（旧 load 94-97 行语义）。
fn de_lan_port_chat<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    de_lan_port(d, "8090")
}

/// Strata 对话端口：非字符串或空串回落 "8190"（与 llama.cpp 8090 隔离，防止浏览器 Service Worker 缓存串页）。
fn de_lan_port_strata<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    de_lan_port(d, "8190")
}

/// 绘图端口：非字符串或空串回落 "8091"（旧 load 98-101 行语义）。
fn de_lan_port_draw<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    de_lan_port(d, "8091")
}

fn de_lan_port<'de, D: serde::Deserializer<'de>>(
    d: D,
    fallback: &'static str,
) -> Result<String, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let cand = match &v {
        serde_json::Value::String(s) => s.trim().to_string(),
        serde_json::Value::Number(n) => n.as_u64().map(|x| x.to_string()).unwrap_or_default(),
        _ => String::new(),
    };
    if let Ok(port) = cand.trim_start_matches(':').trim().parse::<u16>() {
        if port > 0 {
            return Ok(port.to_string());
        }
    }
    Ok(fallback.to_string())
}

/// 统一路由端口：非字符串或空串回落 "8000"。
fn de_router_port<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    de_lan_port(d, "8000")
}

/// 非负 u32 字段：非数字回落 0。
fn de_u32_zero<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_u64()
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        .unwrap_or(0))
}

/// 日志保留天数：数字按 u32 截断（溢出取 u32::MAX），非数字回落 3。
fn de_log_retention_days<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_u64()
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        .unwrap_or(3))
}

/// 字符串数组：非数组回落空，跳过非字符串或空白项。
fn de_string_vec<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default())
}

/// config.json 的结构。字段名即 JSON key（serde 默认按字段名序列化），
/// save 直接 to_string_pretty，key 集合与旧版手写 json! 完全一致。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 用户指定的 llama.cpp bin 目录（空 = 用脚本默认值）
    #[serde(deserialize_with = "de_string")]
    pub llama_path: String,
    /// 用户指定的 sd.cpp 目录（空 = 用脚本默认值）
    #[serde(deserialize_with = "de_string")]
    pub sd_path: String,
    /// 用户指定的 ComfyUI 工作目录（空 = 用脚本默认值）
    #[serde(deserialize_with = "de_string")]
    pub comfy_path: String,
    /// 用户指定的 Strata 引擎安装根目录（空 = 自动探测）
    #[serde(deserialize_with = "de_string")]
    pub strata_path: String,
    /// 全局固定的 Strata API Key（可选）。设置后所有 Strata 启动统一使用此 key。
    #[serde(deserialize_with = "de_string")]
    pub strata_api_key: String,
    /// 局域网共享：开着的话服务监听 0.0.0.0，局域网内其他设备也能连
    #[serde(deserialize_with = "de_bool_false")]
    pub lan_share: bool,
    /// 局域网共享时对话类服务用的端口（默认 8090，和本机 8092 岔开）
    #[serde(deserialize_with = "de_lan_port_chat")]
    pub lan_port_chat: String,
    /// 局域网共享时 Strata 服务用的端口（默认 8190，与 llama.cpp 8090 隔离，避免浏览器 Service Worker 缓存串页）
    #[serde(deserialize_with = "de_lan_port_strata")]
    pub lan_port_strata: String,
    /// 局域网共享时绘图类服务用的端口（默认 8091，和本机 8292 岔开）
    #[serde(deserialize_with = "de_lan_port_draw")]
    pub lan_port_draw: String,
    /// ComfyUI 纯净模式：不加载 FreeVideo 这类会接管整个网页界面的插件（默认开）
    #[serde(deserialize_with = "de_bool_true")]
    pub comfy_pure: bool,
    /// 出图目录（空 = 自动用 ComfyUI 的 output 文件夹）
    #[serde(deserialize_with = "de_string")]
    pub output_path: String,
    /// 界面语言：默认 `"zh"`（简体中文）；存在 `lang/<代码>.json` 外部语言文件时可切换对应语言
    #[serde(deserialize_with = "de_string")]
    pub lang: String,
    /// 主题："light" / "dark"（空 = 跟随系统）
    #[serde(deserialize_with = "de_string")]
    pub theme: String,
    /// 窗口是否置顶（一直浮在其他窗口上方）
    #[serde(deserialize_with = "de_bool_false")]
    pub always_on_top: bool,
    /// GitHub API token（可选）。填了能提高匿名调用限流上限，
    /// 只在 strata 自带 feed 不可用、退回 GitHub API 时才用到。
    #[serde(deserialize_with = "de_string")]
    pub github_token: String,
    /// HuggingFace Access Token（可选）。填了可用于拉取/下载受限（Gated）或私有仓库模型。
    #[serde(deserialize_with = "de_string")]
    pub hf_token: String,
    /// 下载代理（http://127.0.0.1:7890 之类），空 = 直连
    #[serde(deserialize_with = "de_string")]
    pub proxy: String,
    /// 模型启动后自动打开浏览器（默认关）。
    /// 想开的时候脚本里也能自己设 AI_OPEN_BROWSER=1，这里只是给界面一个统一开关。
    #[serde(deserialize_with = "de_bool_false")]
    pub open_browser: bool,
    /// 日志保留天数：启动时清理比这更旧的 .log（默认 3；0 = 不清理）
    #[serde(deserialize_with = "de_log_retention_days")]
    pub log_retention_days: u32,
    /// 启动时自动在后台检查 ai-launcher 新版本（默认开）
    #[serde(deserialize_with = "de_bool_true")]
    pub auto_check_update: bool,
    /// 检测到新版本时自动下载（默认开）。下载完毕后在「关于」页手动点重启安装。
    #[serde(deserialize_with = "de_bool_true")]
    pub auto_update: bool,
    /// 常用模型根目录列表（支持模型库一键同步新增模型）
    #[serde(deserialize_with = "de_string_vec")]
    pub model_dirs: Vec<String>,
    /// 启动时自动在后台增量同步常用模型目录中的新增模型
    #[serde(deserialize_with = "de_bool_false")]
    pub auto_sync_model_dirs: bool,
    /// 模型库在线下载默认保存目录（空 = 自动使用默认 models 目录）
    #[serde(deserialize_with = "de_string")]
    pub hub_download_dir: String,
    /// 启用内置 OpenAI 兼容统一路由代理（固定端口按 `model` 字段自动冷启/热切换模型）
    #[serde(deserialize_with = "de_bool_false")]
    pub router_enabled: bool,
    /// 内置统一路由代理监听端口（默认 8000）
    #[serde(deserialize_with = "de_router_port")]
    pub router_port: String,
    /// 统一路由空闲自动卸载分钟数（0 = 不自动卸载）
    #[serde(deserialize_with = "de_u32_zero")]
    pub router_idle_unload_min: u32,
    /// 统一路由常驻小模型名称列表（如 Embedding / Rerank，不与主大模型互斥切换）
    #[serde(deserialize_with = "de_string_vec")]
    pub router_resident_models: Vec<String>,
    /// 统一路由入站鉴权 API Key（空 = 仅本机监听时不校验；开启局域网共享时自动生成并强制校验）
    #[serde(deserialize_with = "de_string")]
    pub router_api_key: String,
    /// 关闭主窗口时最小化到系统托盘（仅 Windows 生效，后台保持模型与路由运行）
    #[serde(deserialize_with = "de_bool_false")]
    pub close_to_tray: bool,
    /// 右侧 Strata 原生监控面板默认展开状态（默认开）
    #[serde(deserialize_with = "de_bool_true")]
    pub strata_monitor_open: bool,
}

impl Default for Config {
    /// 默认值的唯一来源：serde 反序列化遇到缺失字段时也按这里回落。
    fn default() -> Self {
        Self {
            llama_path: String::new(),
            sd_path: String::new(),
            comfy_path: String::new(),
            strata_path: String::new(),
            strata_api_key: String::new(),
            lan_share: false,
            lan_port_chat: "8090".to_string(),
            lan_port_strata: "8190".to_string(),
            lan_port_draw: "8091".to_string(),
            comfy_pure: true,
            output_path: String::new(),
            lang: String::new(),
            theme: String::new(),
            always_on_top: false,
            github_token: String::new(),
            hf_token: String::new(),
            proxy: String::new(),
            open_browser: false,
            log_retention_days: 3,
            auto_check_update: true,
            auto_update: true,
            model_dirs: Vec::new(),
            auto_sync_model_dirs: false,
            hub_download_dir: String::new(),
            router_enabled: false,
            router_port: "8000".to_string(),
            router_idle_unload_min: 0,
            router_resident_models: Vec::new(),
            router_api_key: String::new(),
            close_to_tray: false,
            strata_monitor_open: true,
        }
    }
}

static CONFIG_LOAD_IO_FAILED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 带短暂退避重试的文本读取：对抗 Windows 上杀软/索引器临时占用造成的 sharing violation。
pub fn read_to_string_retry(path: &std::path::Path) -> std::io::Result<String> {
    let mut last_err: Option<std::io::Error> = None;
    for delay_ms in [0u64, 80, 160, 320] {
        if delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        match std::fs::read_to_string(path) {
            Ok(s) => return Ok(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("read failed")))
}

impl Config {
    /// 配置文件路径：项目根目录下的 config.json。
    pub fn config_path() -> PathBuf {
        let dir = crate::script::scripts_dir();
        dir.parent()
            .map(|p| p.join("config.json"))
            .unwrap_or_else(|| PathBuf::from("config.json"))
    }

    /// 从 config.json 加载；仅当 JSON 内容损坏时备份为 `.corrupt.<ts>`。
    /// 若遇到非 NotFound 的 IO 错误（如杀软占用），退避重试后仍失败则保留原文件并置只读保护锁，
    /// 绝不把临时 IO 错当损坏文件、避免后续 save() 用默认配置覆盖用户原配置。
    pub fn load() -> Self {
        let path = Self::config_path();
        match read_to_string_retry(&path) {
            Ok(content) => {
                CONFIG_LOAD_IO_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
                let clean = content.trim_start_matches('\u{FEFF}');
                if let Ok(cfg) = serde_json::from_str::<Config>(clean) {
                    return cfg;
                }
                if !clean.trim().is_empty() {
                    backup_corrupt_file(&path);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                CONFIG_LOAD_IO_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            Err(_) => {
                CONFIG_LOAD_IO_FAILED.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        Config::default()
    }

    /// 用户主动从备份恢复有效配置后，清除启动读取失败保护标志，允许保存新配置。
    pub fn clear_load_io_error() {
        CONFIG_LOAD_IO_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// 保存到 config.json。若启动时因 IO 错误未能读入原文件，拒绝用默认配置静默覆盖。
    pub fn save(&self) -> std::io::Result<()> {
        if CONFIG_LOAD_IO_FAILED.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "config.json 启动读取失败（可能被占用），已阻止覆盖保存以保护原配置，请重启应用重试",
            ));
        }
        let path = Self::config_path();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write_private(&path, text.as_bytes())
    }
}

/// 损坏的 JSON 配置文件在回落默认值之前先保留一份 `.corrupt.<ts>` 备份，防止下次保存永久抹掉原内容。
/// 与最新已有备份内容一致时跳过重复写入，并最多保留 5 份旧备份避免每次启动无限膨胀。
pub fn backup_corrupt_file(path: &std::path::Path) {
    let Ok(contents) = std::fs::read(path) else {
        return;
    };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data");
    let prefix = format!("{}.corrupt.", name);
    let mut existing: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Some(parent) = path.parent() {
        let dir = if parent.as_os_str().is_empty() {
            std::path::Path::new(".")
        } else {
            parent
        };
        if let Ok(rd) = std::fs::read_dir(dir) {
            for ent in rd.flatten() {
                let fname = ent.file_name().to_string_lossy().to_string();
                if fname.starts_with(&prefix) {
                    existing.push((fname, ent.path()));
                }
            }
        }
    }
    existing.sort_by(|a, b| a.0.cmp(&b.0));
    if let Some((_, latest)) = existing.last() {
        if std::fs::read(latest).ok().as_deref() == Some(contents.as_slice()) {
            return;
        }
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let bak = path.with_file_name(format!("{}{}", prefix, ts));
    if atomic_write_private(&bak, &contents).is_ok() {
        existing.push((format!("{}{}", prefix, ts), bak));
        existing.sort_by(|a, b| a.0.cmp(&b.0));
        existing.dedup_by(|a, b| a.0 == b.0);
        const MAX_CORRUPT_BACKUPS: usize = 5;
        if existing.len() > MAX_CORRUPT_BACKUPS {
            let drop_n = existing.len() - MAX_CORRUPT_BACKUPS;
            for (_, old_path) in existing.drain(..drop_n) {
                let _ = std::fs::remove_file(old_path);
            }
        }
    }
}

/// 原子写文件：先写同目录临时文件再替换目标文件，防止写入中途崩溃把配置/模型库截断成空文件。
pub fn atomic_write(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    atomic_write_impl(path, data, false)
}

/// 原子写入包含凭据的配置/备份，POSIX 上从创建临时文件起就限制为当前用户可读写。
pub fn atomic_write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    atomic_write_impl(path, data, true)
}

fn atomic_write_impl(path: &std::path::Path, data: &[u8], private: bool) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data");
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    #[cfg(not(unix))]
    let _ = private;
    // create_new 避免跟随预置的同名 symlink；若因上次崩溃残留同 PID 序号 .tmp 碰撞，递增重试。
    let (mut f, tmp, seq) = {
        let mut opened = None;
        let mut last_err = None;
        for _ in 0..16 {
            let cur_seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let cand = path.with_file_name(format!(".{}.{}.{}.tmp", name, std::process::id(), cur_seq));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(if private { 0o600 } else { 0o666 });
            }
            match options.open(&cand) {
                Ok(file) => {
                    opened = Some((file, cand, cur_seq));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    last_err = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        match opened {
            Some(res) => res,
            None => {
                return Err(last_err.unwrap_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::AlreadyExists, "tmp file collision")
                }))
            }
        }
    };
    #[cfg(not(target_os = "windows"))]
    let _ = seq;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = f.set_permissions(std::fs::Permissions::from_mode(0o600)) {
            drop(f);
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    let write_res = (|| -> std::io::Result<()> {
        f.write_all(data)?;
        let _ = f.sync_all();
        Ok(())
    })();
    if let Err(e) = write_res {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    drop(f);
    #[cfg(unix)]
    if !private {
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
    }

    let mut last_err = None;
    for delay_ms in [0u64, 40, 120] {
        if delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        #[cfg(target_os = "windows")]
        let rename_res = win_replace_file(&tmp, path);
        #[cfg(not(target_os = "windows"))]
        let rename_res = std::fs::rename(&tmp, path);
        match rename_res {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
            }
        }
    }
    // 全部原子替换重试失败后，仅在非只读拒绝时走最后兜底的备份替换，并在回滚失败时明确提示备份路径
    #[cfg(target_os = "windows")]
    if path.exists()
        && !last_err
            .as_ref()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
    {
        let bak = path.with_file_name(format!(".{}.{}.{}.bak", name, std::process::id(), seq));
        let _ = std::fs::remove_file(&bak);
        if std::fs::rename(path, &bak).is_ok() {
            match std::fs::rename(&tmp, path) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&bak);
                    return Ok(());
                }
                Err(e2) => {
                    if let Err(rb_err) = std::fs::rename(&bak, path) {
                        let _ = std::fs::remove_file(&tmp);
                        return Err(std::io::Error::other(format!(
                            "atomic replace failed ({e2}) and rollback failed ({rb_err}); original preserved at {}",
                            bak.display()
                        )));
                    }
                    last_err = Some(e2);
                }
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last_err.unwrap_or_else(|| std::io::Error::other("atomic rename failed")))
}

/// Windows 原子替换目标文件（`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`），
/// 避免先删再重命名造成的窗口期数据丢失。
#[cfg(target_os = "windows")]
fn win_replace_file(tmp: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let mut tmp_w: Vec<u16> = tmp.as_os_str().encode_wide().collect();
    tmp_w.push(0);
    let mut dst_w: Vec<u16> = dst.as_os_str().encode_wide().collect();
    dst_w.push(0);
    // SAFETY: tmp_w and dst_w are valid null-terminated UTF-16 slices outliving the call.
    let ok = unsafe {
        MoveFileExW(
            tmp_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// 生成统一路由入站鉴权用的随机 API Key（`sk-` + 48 位小写十六进制，192-bit 熵）。
/// 强熵源不可用时直接返回错误；LAN 路由暴露在 `0.0.0.0` 上，绝不能降级为可预测密钥。
pub fn generate_router_api_key() -> std::io::Result<String> {
    let mut bytes = [0u8; 24];
    #[cfg(target_os = "windows")]
    {
        #[link(name = "advapi32")]
        extern "system" {
            fn SystemFunction036(random_buffer: *mut u8, random_buffer_length: u32) -> u8;
        }
        // SAFETY: bytes is a valid writable 24-byte buffer.
        if unsafe { SystemFunction036(bytes.as_mut_ptr(), bytes.len() as u32) } == 0 {
            return Err(std::io::Error::other("SystemFunction036 (RtlGenRandom) failed"));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes))?;
    }
    let mut out = String::with_capacity(3 + bytes.len() * 2);
    out.push_str("sk-");
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{:02x}", b);
    }
    Ok(out)
}

/// 配置与模型库一键备份快照（包含 `config.json` 与 `models.json`，方便换机迁移）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppBackup {
    #[serde(default = "default_backup_ver")]
    pub version: u32,
    #[serde(default)]
    pub config: Config,
    #[serde(default)]
    pub models: crate::model_store::ModelStore,
}

fn default_backup_ver() -> u32 {
    1
}

/// 导出 `config.json` 与 `models.json` 到单个 JSON 备份文件。
pub fn export_backup(
    path: &std::path::Path,
    cfg: &Config,
    models: &crate::model_store::ModelStore,
) -> std::io::Result<()> {
    let snap = AppBackup {
        version: 1,
        config: cfg.clone(),
        models: models.clone(),
    };
    let text = serde_json::to_string_pretty(&snap)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    atomic_write_private(path, format!("{}\n", text).as_bytes())
}

/// 在导入备份覆盖当前配置前，自动保存一份带时间戳的回滚快照到配置目录（最多保留最近 5 份）。
pub fn snapshot_before_import_in(
    dir: &std::path::Path,
    cfg: &Config,
    models: &crate::model_store::ModelStore,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut dst = dir.join(format!("backup-before-import.{}.json", ts));
    if dst.exists() {
        for n in 1u32..=99 {
            let cand = dir.join(format!("backup-before-import.{}-{:02}.json", ts, n));
            if !cand.exists() {
                dst = cand;
                break;
            }
        }
    }
    export_backup(&dst, cfg, models)?;
    // 清理过旧的回滚快照，仅保留最新 5 份避免堆积（同秒多份时按 (ts, seq) 数值倒序，避免 ASCII '.' > '-' 误留最旧快照）
    if let Ok(rd) = std::fs::read_dir(dir) {
        let parse_snap_key = |name: &str| -> (u64, u32) {
            let core = name
                .strip_prefix("backup-before-import.")
                .and_then(|s| s.strip_suffix(".json"))
                .unwrap_or("");
            if let Some((ts_s, seq_s)) = core.split_once('-') {
                (ts_s.parse::<u64>().unwrap_or(0), seq_s.parse::<u32>().unwrap_or(0))
            } else {
                (core.parse::<u64>().unwrap_or(0), 0)
            }
        };
        let mut snaps: Vec<(std::time::SystemTime, (u64, u32), PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let name = p.file_name()?.to_str()?.to_string();
                if name.starts_with("backup-before-import.") && name.ends_with(".json") {
                    let mtime = e.metadata().ok()?.modified().ok()?;
                    let key = parse_snap_key(&name);
                    Some((mtime, key, p))
                } else {
                    None
                }
            })
            .collect();
        snaps.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        let mut kept = 0usize;
        for (_, _, p) in snaps {
            if p == dst {
                kept += 1;
                continue;
            }
            if kept < 5 {
                kept += 1;
            } else {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    Ok(dst)
}

/// 在默认配置目录下自动保存导入前快照。
pub fn snapshot_before_import(
    cfg: &Config,
    models: &crate::model_store::ModelStore,
) -> std::io::Result<PathBuf> {
    let cfg_path = Config::config_path();
    let dir = cfg_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    snapshot_before_import_in(dir, cfg, models)
}

/// 严格校验下载代理 URL（支持 `http://`、`https://`、`socks5://`、`socks5h://`），
/// 要求主机名非空、无空白或控制字符、端口在 `1..=65535`，且 IPv6 方括号成对闭合无非法尾缀。
pub(crate) fn is_valid_proxy_url(raw: &str) -> bool {
    let p = raw.trim();
    if p.is_empty() || p.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let low = p.to_ascii_lowercase();
    let Some((scheme, rest)) = low.split_once("://") else {
        return false;
    };
    if !matches!(scheme, "http" | "https" | "socks5" | "socks5h") {
        return false;
    }
    let auth_host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = auth_host.rsplit('@').next().unwrap_or("");
    if host_port.is_empty() || host_port.starts_with(':') {
        return false;
    }
    if let Some(after_v6) = host_port.strip_prefix('[') {
        let Some((v6_host, tail)) = after_v6.split_once(']') else {
            return false;
        };
        if v6_host.is_empty() {
            return false;
        }
        if tail.is_empty() {
            true
        } else if let Some(port_s) = tail.strip_prefix(':') {
            port_s.parse::<u16>().is_ok_and(|n| n > 0)
        } else {
            false
        }
    } else if host_port.contains('[') || host_port.contains(']') {
        false
    } else if let Some((host, port_s)) = host_port.rsplit_once(':') {
        !host.is_empty() && port_s.parse::<u16>().is_ok_and(|n| n > 0)
    } else {
        true
    }
}

/// 从备份 JSON 文件读取配置与模型库快照（兼容 UTF-8 BOM）。
pub fn import_backup(path: &std::path::Path) -> std::io::Result<AppBackup> {
    if let Ok(meta) = std::fs::metadata(path) {
        if !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "备份路径不是普通文件",
            ));
        }
        if meta.len() > 64 * 1024 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "备份文件过大（超过 64 MB），请确认选择了正确的 JSON 备份文件",
            ));
        }
    }
    let raw = read_to_string_retry(path)?;
    let clean = raw.trim_start_matches('\u{FEFF}');
    let v: serde_json::Value = serde_json::from_str(clean)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if v.get("config").is_none() && v.get("models").is_none() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是有效的启动器备份文件（缺少 config 或 models 字段）",
        ));
    }
    let mut bak: AppBackup = serde_json::from_value(v)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let strip_ctrl = |s: &str| -> String {
        s.trim().chars().filter(|c| !c.is_control()).collect()
    };
    bak.config.llama_path = strip_ctrl(&bak.config.llama_path);
    bak.config.sd_path = strip_ctrl(&bak.config.sd_path);
    bak.config.comfy_path = strip_ctrl(&bak.config.comfy_path);
    bak.config.strata_path = strip_ctrl(&bak.config.strata_path);
    bak.config.output_path = strip_ctrl(&bak.config.output_path);
    bak.config.hub_download_dir = strip_ctrl(&bak.config.hub_download_dir);
    let cleaned_lang = strip_ctrl(&bak.config.lang);
    bak.config.lang = if cleaned_lang
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        cleaned_lang
    } else {
        String::new()
    };
    bak.config.theme = match strip_ctrl(&bak.config.theme).to_ascii_lowercase().as_str() {
        "light" => "light".to_string(),
        "dark" => "dark".to_string(),
        _ => String::new(),
    };
    let cleaned_proxy = strip_ctrl(&bak.config.proxy);
    bak.config.proxy = if cleaned_proxy.is_empty() || is_valid_proxy_url(&cleaned_proxy) {
        cleaned_proxy
    } else {
        String::new()
    };
    bak.config.github_token = strip_ctrl(&bak.config.github_token);
    bak.config.hf_token = strip_ctrl(&bak.config.hf_token);
    bak.config.router_idle_unload_min = bak.config.router_idle_unload_min.min(43_200);
    bak.config.log_retention_days = bak.config.log_retention_days.min(3650);
    let cleaned_key = bak.config.strata_api_key.trim().to_string();
    bak.config.strata_api_key = if crate::script::valid_api_key(&cleaned_key) {
        cleaned_key
    } else {
        String::new()
    };
    let mut seen_res = std::collections::HashSet::new();
    bak.config.router_resident_models.retain_mut(|name| {
        let cleaned = strip_ctrl(name);
        if cleaned.is_empty() || !seen_res.insert(cleaned.to_ascii_lowercase()) {
            return false;
        }
        *name = cleaned;
        true
    });
    let mut seen_dirs = std::collections::HashSet::new();
    bak.config.model_dirs.retain_mut(|dir| {
        let cleaned = strip_ctrl(dir);
        let norm = cleaned
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if norm.is_empty() || !seen_dirs.insert(norm) {
            return false;
        }
        *dir = cleaned;
        true
    });
    let clean_port = |raw: &str| -> String {
        crate::script::normalize_port_token(raw)
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .map(|p| p.to_string())
            .unwrap_or_default()
    };
    let clean_port_or = |raw: &str, fallback: &str| -> String {
        let p = clean_port(raw);
        if p.is_empty() {
            fallback.to_string()
        } else {
            p
        }
    };
    bak.config.router_port = clean_port_or(&bak.config.router_port, "8000");
    bak.config.lan_port_chat = clean_port_or(&bak.config.lan_port_chat, "8090");
    bak.config.lan_port_strata = clean_port_or(&bak.config.lan_port_strata, "8190");
    bak.config.lan_port_draw = clean_port_or(&bak.config.lan_port_draw, "8091");
    let clean_extra = |raw: &str| -> String {
        raw.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .trim()
            .to_string()
    };
    let clean_api_key = |raw: &str| -> String {
        let k = raw.trim();
        if crate::script::valid_api_key(k) {
            k.to_string()
        } else {
            String::new()
        }
    };
    bak.config.router_api_key = clean_api_key(&bak.config.router_api_key);
    let clean_model_params = |p: &mut crate::model_store::ModelParams| {
        p.extra = clean_extra(&p.extra);
        p.api_key = clean_api_key(&p.api_key);
        p.shard = strip_ctrl(&p.shard);
        p.ple_gguf = strip_ctrl(&p.ple_gguf);
        p.ngram = strip_ctrl(&p.ngram);
        p.mtp = strip_ctrl(&p.mtp);
        p.draft = strip_ctrl(&p.draft);
        p.draft_vocab = strip_ctrl(&p.draft_vocab);
        p.cache_disk = strip_ctrl(&p.cache_disk);
        p.qwen4_route.clear();
    };
    let mut seen_models = std::collections::HashSet::new();
    bak.models.models.retain_mut(|m| {
        let trimmed = strip_ctrl(&m.name);
        if trimmed.is_empty() || !seen_models.insert(trimmed.to_ascii_lowercase()) {
            return false;
        }
        m.name = trimmed;
        m.path = strip_ctrl(&m.path);
        m.mmproj = strip_ctrl(&m.mmproj);
        m.shard_overrides.retain(|k, v| {
            *v = strip_ctrl(v);
            *k >= 2 && !v.is_empty()
        });
        m.engine = match m.engine.trim().to_ascii_lowercase().as_str() {
            "llama" => "llama".to_string(),
            "strata" => "strata".to_string(),
            _ => String::new(),
        };
        if crate::script::is_strata_file(&m.path) && m.engine == "llama" {
            m.engine = "strata".to_string();
        }
        m.port = clean_port(&m.port);
        clean_model_params(&mut m.params);
        clean_model_params(&mut m.tuned);
        let strata_shape = crate::model_store::known_strata_shape(m);
        if crate::script::resolve_engine(m) == "strata" {
            crate::model_store::sanitize_strata_params(&mut m.params, strata_shape.as_deref());
            crate::model_store::sanitize_strata_params(&mut m.tuned, strata_shape.as_deref());
        }
        for prof in [&mut m.llama_profile, &mut m.strata_profile]
            .into_iter()
            .flatten()
        {
            prof.port = clean_port(&prof.port);
            clean_model_params(&mut prof.params);
        }
        if let Some(prof) = m.strata_profile.as_mut() {
            crate::model_store::sanitize_strata_params(&mut prof.params, strata_shape.as_deref());
        }
        let mut seen_tags = std::collections::HashSet::new();
        m.tags.retain_mut(|t| {
            let ct = strip_ctrl(t);
            if ct.is_empty() || !seen_tags.insert(ct.to_ascii_lowercase()) {
                return false;
            }
            *t = ct;
            true
        });
        true
    });
    let mut seen_presets = std::collections::HashSet::new();
    bak.models.presets.retain_mut(|p| {
        let name = strip_ctrl(&p.name);
        let eng = match p.engine.trim().to_ascii_lowercase().as_str() {
            "llama" => "llama".to_string(),
            "strata" => "strata".to_string(),
            _ => return false,
        };
        if name.is_empty()
            || !seen_presets.insert((eng.clone(), name.to_ascii_lowercase()))
        {
            return false;
        }
        p.name = name;
        p.engine = eng;
        clean_model_params(&mut p.params);
        if p.engine == "strata" {
            crate::model_store::sanitize_strata_params(&mut p.params, None);
        }
        true
    });
    Ok(bak)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Config 全部 30 个 JSON key。
    const SAVE_KEYS: [&str; 31] = [
        "llama_path",
        "sd_path",
        "comfy_path",
        "strata_path",
        "strata_api_key",
        "lan_share",
        "lan_port_chat",
        "lan_port_strata",
        "lan_port_draw",
        "comfy_pure",
        "output_path",
        "lang",
        "theme",
        "always_on_top",
        "github_token",
        "hf_token",
        "proxy",
        "open_browser",
        "log_retention_days",
        "auto_check_update",
        "auto_update",
        "model_dirs",
        "auto_sync_model_dirs",
        "hub_download_dir",
        "router_enabled",
        "router_port",
        "router_idle_unload_min",
        "router_resident_models",
        "router_api_key",
        "close_to_tray",
        "strata_monitor_open",
    ];

    #[test]
    fn test_save_keys_unchanged() {
        let v = serde_json::to_value(Config::default()).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected = SAVE_KEYS.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected, "save 的 JSON key 必须与旧版完全一致");
    }

    #[test]
    fn test_missing_fields_fall_back_to_default() {
        let cfg: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn test_empty_port_falls_back() {
        let cfg: Config =
            serde_json::from_str(r#"{"lan_port_chat":"","lan_port_strata":"","lan_port_draw":""}"#)
                .unwrap();
        assert_eq!(cfg.lan_port_chat, "8090");
        assert_eq!(cfg.lan_port_strata, "8190");
        assert_eq!(cfg.lan_port_draw, "8091");
        let cfg: Config = serde_json::from_str(
            r#"{"lan_port_chat":"8095","lan_port_strata":"8195","lan_port_draw":"8096"}"#,
        )
        .unwrap();
        assert_eq!(cfg.lan_port_chat, "8095");
        assert_eq!(cfg.lan_port_strata, "8195");
        assert_eq!(cfg.lan_port_draw, "8096");
    }

    #[test]
    fn test_wrong_type_falls_back_per_field() {
        // 手改配置时的常见笔误：只回落该字段，不影响其他字段（旧版逐字段语义）
        let cfg: Config = serde_json::from_str(
            r#"{"lang":123,"lan_share":"yes","comfy_pure":0,"log_retention_days":-5}"#,
        )
        .unwrap();
        assert_eq!(cfg.lang, "");
        assert!(!cfg.lan_share);
        assert!(cfg.comfy_pure, "comfy_pure 类型不对时旧语义回落 true");
        assert_eq!(cfg.log_retention_days, 3);
        assert_eq!(cfg.llama_path, "", "其他字段不受影响");
    }

    #[test]
    fn test_log_retention_overflow_clamps() {
        let cfg: Config = serde_json::from_str(r#"{"log_retention_days":99999999999}"#).unwrap();
        assert_eq!(cfg.log_retention_days, u32::MAX);
    }

    #[test]
    fn test_roundtrip_preserves_values() {
        let cfg = Config {
            llama_path: "D:/llama".into(),
            strata_api_key: "sk-strata-fixed".into(),
            lan_port_strata: "8195".into(),
            log_retention_days: 7,
            comfy_pure: false,
            lan_share: true,
            strata_monitor_open: false,
            ..Default::default()
        };
        let text = serde_json::to_string_pretty(&cfg).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), cfg);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_private_never_exposes_file_to_group_or_others() {
        use std::os::unix::fs::PermissionsExt;

        let td = std::env::temp_dir().join(format!("ai-launcher-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();
        let path = td.join("config.json");

        atomic_write_private(&path, b"secret").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        atomic_write_private(&path, b"updated-secret").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

        atomic_write(&path, b"preserve-private-mode").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_backup_export_and_import_roundtrip() {
        let td = std::env::temp_dir().join(format!("ai-launcher-bak-{}", std::process::id()));
        if std::fs::create_dir_all(&td).is_err() {
            return;
        }
        let bak = td.join("backup.json");
        let cfg = Config {
            llama_path: "D:/llama".into(),
            strata_api_key: "sk-strata-fixed".into(),
            lang: "en".into(),
            ..Default::default()
        };
        let mut store = crate::model_store::ModelStore::default();
        store.models.push(crate::model_store::LlamaModel {
            name: "qwen-bak".into(),
            path: "D:/models/qwen.gguf".into(),
            ..Default::default()
        });
        export_backup(&bak, &cfg, &store).unwrap();
        let loaded = import_backup(&bak).unwrap();
        assert_eq!(loaded.version, 1);
        assert_eq!(loaded.config.llama_path, "D:/llama");
        assert_eq!(loaded.config.strata_api_key, "sk-strata-fixed");
        assert_eq!(loaded.config.lang, "en");
        assert_eq!(loaded.models.models.len(), 1);
        assert_eq!(loaded.models.models[0].name, "qwen-bak");

        let snap = snapshot_before_import_in(&td, &cfg, &store).unwrap();
        assert!(snap.is_file());
        let reloaded = import_backup(&snap).unwrap();
        assert_eq!(reloaded.config.llama_path, "D:/llama");

        let bad = td.join("bad.json");
        std::fs::write(&bad, r#"{"hello":"world"}"#).unwrap();
        assert!(import_backup(&bad).is_err());

        // 导入备份时自动清洗代理/Token/路径中的控制字符、拒绝非法 strata_api_key，并去重模型目录（含正反斜杠归一化）/预设/模型名/标签与常驻列表
        let dirty = td.join("dirty.json");
        std::fs::write(
            &dirty,
            r#"{"version":1,"config":{"llama_path":" D:\\llama\r\n","hub_download_dir":" /hub\t","proxy":" http://127.0.0.1:7890\r\n","github_token":"ghp_abc\n","hf_token":"hf_xyz\t","strata_api_key":"bad key with spaces","router_resident_models":["embed","EMBED"],"model_dirs":["D:\\Models\\A\\","D:/models/a","/models/a/","/MODELS/A"," /models/b\n"]},"models":{"models":[{"name":"  ","path":"/a.gguf"},{"name":" Qwen ","path":"/q1.gguf","engine":" LLAMA ","port":"0","tags":["主力","主力","work\n","WORK"]},{"name":"qwen","path":"/q2.gguf"},{"name":"Ink","path":"/ink.strata","engine":"LLAMA","port":"08195"}],"presets":[{"name":"  ","engine":"llama"},{"name":"Fast","engine":" LLAMA "},{"name":"fast","engine":"llama"},{"name":"Fast","engine":"STRATA"}]}}"#,
        )
        .unwrap();
        let sanitized = import_backup(&dirty).unwrap();
        assert_eq!(sanitized.config.llama_path, r"D:\llama");
        assert_eq!(sanitized.config.hub_download_dir, "/hub");
        assert_eq!(sanitized.config.proxy, "http://127.0.0.1:7890");
        assert_eq!(sanitized.config.github_token, "ghp_abc");
        assert_eq!(sanitized.config.hf_token, "hf_xyz");
        assert_eq!(sanitized.config.strata_api_key, "");
        assert_eq!(sanitized.config.router_resident_models, vec!["embed".to_string()]);
        assert_eq!(
            sanitized.config.model_dirs,
            vec![
                r"D:\Models\A\".to_string(),
                "/models/a/".to_string(),
                "/models/b".to_string()
            ]
        );
        assert_eq!(sanitized.models.models.len(), 2);
        assert_eq!(sanitized.models.models[0].name, "Qwen");
        assert_eq!(sanitized.models.models[0].engine, "llama");
        assert_eq!(sanitized.models.models[0].port, "");
        assert_eq!(
            sanitized.models.models[0].tags,
            vec!["主力".to_string(), "work".to_string()]
        );
        assert_eq!(sanitized.models.models[1].name, "Ink");
        assert_eq!(sanitized.models.models[1].engine, "strata");
        assert_eq!(sanitized.models.models[1].port, "8195");
        assert_eq!(sanitized.models.presets.len(), 2);
        assert_eq!(sanitized.models.presets[0].engine, "llama");
        assert_eq!(sanitized.models.presets[1].engine, "strata");

        // 同秒内连续生成 7 份快照，应保留最新 5 份且绝不删掉刚生成的最新快照
        let mut last_snap = snap;
        for _ in 0..6 {
            last_snap = snapshot_before_import_in(&td, &cfg, &store).unwrap();
        }
        assert!(last_snap.is_file(), "刚生成的最新快照不应被清理");
        let snap_cnt = std::fs::read_dir(&td)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("backup-before-import.") && n.ends_with(".json"))
            })
            .count();
        assert_eq!(snap_cnt, 5);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let sh = td.join("demo.sh");
            std::fs::write(&sh, b"#!/bin/sh\necho 1\n").unwrap();
            std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
            atomic_write(&sh, b"#!/bin/sh\necho 2\n").unwrap();
            let mode = std::fs::metadata(&sh).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755, "atomic_write 覆写脚本时应保留可执行权限");
        }

        // 导入备份时单模型 api_key、extra 换行、theme 规范化、lang 路径穿越、非法 proxy 协议与 profile 端口/api_key 也应清洗
        let dirty_key = td.join("dirty_model_key.json");
        std::fs::write(
            &dirty_key,
            r#"{"version":1,"config":{"theme":"DARK","lang":"../../etc/passwd","proxy":"ftp://bad proxy","router_port":":8008"},"models":{"models":[{"name":"Bad\nKey","path":"/m.gguf\r","port":":8092","params":{"api_key":"bad key with spaces","ple_gguf":"/ple.gguf\n","extra":"--verbose\r\n--flash"},"llama_profile":{"port":"99999","params":{"api_key":"bad\nkey","shard":"/sh.gguf\r","extra":"--a\nb"}}}],"presets":[{"name":"Ghost","engine":"unknown","params":{}},{"name":"Valid","engine":"strata","params":{"api_key":"bad key","ngram":"/ng.gguf\t","extra":"--c\td"}}]}}"#,
        )
        .unwrap();
        let san2 = import_backup(&dirty_key).unwrap();
        assert_eq!(san2.config.theme, "dark");
        assert_eq!(san2.config.lang, "");
        assert_eq!(san2.config.proxy, "");
        assert_eq!(san2.config.router_port, "8008");
        assert_eq!(san2.models.models[0].name, "BadKey");
        assert_eq!(san2.models.models[0].path, "/m.gguf");
        assert_eq!(san2.models.models[0].port, "8092");
        assert_eq!(san2.models.models[0].params.api_key, "");
        assert_eq!(san2.models.models[0].params.ple_gguf, "/ple.gguf");
        assert!(!san2.models.models[0].params.extra.chars().any(|c| c.is_control()));
        let lp = san2.models.models[0].llama_profile.as_ref().unwrap();
        assert_eq!(lp.port, "");
        assert_eq!(lp.params.api_key, "");
        assert_eq!(lp.params.shard, "/sh.gguf");
        assert!(!lp.params.extra.chars().any(|c| c.is_control()));
        assert_eq!(san2.models.presets.len(), 1);
        assert_eq!(san2.models.presets[0].name, "Valid");
        assert_eq!(san2.models.presets[0].params.api_key, "");
        assert_eq!(san2.models.presets[0].params.ngram, "/ng.gguf");
        assert!(!san2.models.presets[0].params.extra.chars().any(|c| c.is_control()));

        // 超大数值在导入备份时应被裁剪至安全上限
        let p_limits = td.join("limits.json");
        let lim_json = serde_json::json!({
            "config": {
                "router_idle_unload_min": 9999999,
                "log_retention_days": 999999
            }
        })
        .to_string();
        std::fs::write(&p_limits, lim_json).unwrap();
        let lim = import_backup(&p_limits).unwrap();
        assert_eq!(lim.config.router_idle_unload_min, 43_200);
        assert_eq!(lim.config.log_retention_days, 3650);

        // 仅含协议前缀或空主机名的无效代理应在导入备份时被清空，避免破坏全部下载/更新请求
        for bad_proxy in ["http://", "https://", "socks5://", "http:///bad"] {
            let p_bad = td.join("bad_proxy.json");
            std::fs::write(&p_bad, serde_json::json!({ "config": { "proxy": bad_proxy } }).to_string()).unwrap();
            let bp = import_backup(&p_bad).unwrap();
            assert_eq!(bp.config.proxy, "", "无效代理 {} 应被清空", bad_proxy);
        }
        let p_ok = td.join("ok_proxy.json");
        std::fs::write(&p_ok, serde_json::json!({ "config": { "proxy": "socks5h://127.0.0.1:1080" } }).to_string()).unwrap();
        assert_eq!(import_backup(&p_ok).unwrap().config.proxy, "socks5h://127.0.0.1:1080");

        // 导入备份时非法端口应回落为安全默认值
        let p_ports = td.join("bad_ports.json");
        std::fs::write(
            &p_ports,
            serde_json::json!({
                "config": {
                    "router_port": "99999",
                    "lan_port_chat": "abc",
                    "lan_port_strata": "0",
                    "lan_port_draw": "8095"
                }
            })
            .to_string(),
        )
        .unwrap();
        let bp_ports = import_backup(&p_ports).unwrap();
        assert_eq!(bp_ports.config.router_port, "8000");
        assert_eq!(bp_ports.config.lan_port_chat, "8090");
        assert_eq!(bp_ports.config.lan_port_strata, "8190");
        assert_eq!(bp_ports.config.lan_port_draw, "8095");

        // 带空白的 ": 8096" 应正常解析；空主机名代理（含 :port 与 user@）应被拒绝
        let cfg_ws: Config = serde_json::from_str(r#"{"lan_port_chat":": 8096"}"#).unwrap();
        assert_eq!(cfg_ws.lan_port_chat, "8096");
        for empty_host in [
            format!("{}://:7890", "http"),
            format!("{}://user@:7890", "http"),
            format!("{}://user@", "http"),
            format!("{}://127.0.0.1:", "http"),
            format!("{}://127.0.0.1:0", "http"),
            format!("{}://127.0.0.1:99999", "http"),
            format!("{}://[::1]:99999", "http"),
            format!("{}://[::1", "http"),
            format!("{}://[]:7890", "http"),
            format!("{}://[::1]garbage", "http"),
        ] {
            let p_eh = td.join("empty_host_proxy.json");
            std::fs::write(&p_eh, serde_json::json!({ "config": { "proxy": empty_host } }).to_string()).unwrap();
            assert_eq!(import_backup(&p_eh).unwrap().config.proxy, "", "应拒绝非法代理 {}", empty_host);
        }
        let ok_v6 = format!("{}://[::1]:7890", "http");
        let p_v6 = td.join("ok_v6_proxy.json");
        std::fs::write(&p_v6, serde_json::json!({ "config": { "proxy": ok_v6 } }).to_string()).unwrap();
        assert_eq!(import_backup(&p_v6).unwrap().config.proxy, ok_v6);

        // 导入备份时清理已退役的 qwen4_route，并将 Strata 模型/profile/预设的 reasoning_effort=medium 归一化为 high
        let p_retired = td.join("retired_strata.json");
        std::fs::write(
            &p_retired,
            serde_json::json!({
                "version": 1,
                "models": {
                    "models": [{
                        "name": "Qwen4-35B-A3B",
                        "path": "/m/qwen4.strata",
                        "engine": "strata",
                        "params": { "qwen4_route": "q4_lite", "reasoning_effort": "medium" },
                        "strata_profile": { "params": { "qwen4_route": "main", "reasoning_effort": "medium" } }
                    }],
                    "presets": [{
                        "name": "StrataLegacy",
                        "engine": "strata",
                        "params": { "qwen4_route": "q4_lite", "reasoning_effort": "medium" }
                    }]
                }
            })
            .to_string(),
        )
        .unwrap();
        let san_retired = import_backup(&p_retired).unwrap();
        let m_ret = &san_retired.models.models[0];
        assert_eq!(m_ret.params.qwen4_route, "");
        assert_eq!(m_ret.params.reasoning_effort, "high");
        let sp_ret = m_ret.strata_profile.as_ref().unwrap();
        assert_eq!(sp_ret.params.qwen4_route, "");
        assert_eq!(sp_ret.params.reasoning_effort, "high");
        let pr_ret = &san_retired.models.presets[0];
        assert_eq!(pr_ret.params.qwen4_route, "");
        assert_eq!(pr_ret.params.reasoning_effort, "medium");

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_generate_router_api_key_format_and_uniqueness() {
        let k1 = generate_router_api_key().unwrap();
        let k2 = generate_router_api_key().unwrap();
        assert!(k1.starts_with("sk-"));
        assert_eq!(k1.len(), 3 + 48);
        assert!(k1[3..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_ne!(k1, k2);
        assert!(crate::script::valid_api_key(&k1));
    }

    #[test]
    fn test_atomic_write_replaces_existing_file() {
        let td = std::env::temp_dir().join(format!("ai_cfg_atomic_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();
        let target = td.join("cfg.json");
        atomic_write_private(&target, br#"{"v":1}"#).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r#"{"v":1}"#);
        atomic_write_private(&target, br#"{"v":2}"#).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r#"{"v":2}"#);
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_import_backup_sanitizes_tuned_fields() {
        let td = std::env::temp_dir().join(format!("ai_cfg_tuned_san_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();
        let bak = td.join("tuned_dirty.json");
        std::fs::write(
            &bak,
            serde_json::json!({
                "version": 1,
                "config": {},
                "models": {
                    "models": [
                        {
                            "name": "Qwen4-35B-A3B",
                            "path": "/m/qwen4.strata",
                            "engine": "strata",
                            "tuned": {
                                "qwen4_route": "q4_lite",
                                "mtp": "/tmp/bad.mtp.gguf",
                                "reasoning_effort": "medium",
                                "api_key": "bad key",
                                "extra": "--a\r\n--b"
                            }
                        },
                        {
                            "name": "LlamaModel",
                            "path": "/m/llama.gguf",
                            "engine": "llama",
                            "tuned": {
                                "qwen4_route": "main",
                                "api_key": "bad key",
                                "extra": "--x\n--y",
                                "shard": "/s.gguf\r",
                                "ple_gguf": "/p.gguf\t",
                                "ngram": "/n.gguf\n",
                                "mtp": "/m.mtp\r",
                                "draft": "/d.gguf\n",
                                "draft_vocab": "/dv\t",
                                "cache_disk": "/cd\r"
                            }
                        }
                    ],
                    "presets": [
                        {
                            "name": "StrataMinimal",
                            "engine": "strata",
                            "params": {
                                "qwen4_route": "q4_lite",
                                "mtp": "/legacy/path.mtp",
                                "reasoning_effort": "minimal"
                            }
                        }
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();
        let san = import_backup(&bak).unwrap();
        let sm = &san.models.models[0];
        assert!(sm.tuned.qwen4_route.is_empty());
        assert!(sm.tuned.mtp.is_empty());
        assert_eq!(sm.tuned.reasoning_effort, "high");
        assert!(sm.tuned.api_key.is_empty());
        assert!(!sm.tuned.extra.chars().any(|c| c.is_control()));

        let lm = &san.models.models[1];
        assert!(lm.tuned.qwen4_route.is_empty());
        assert!(lm.tuned.api_key.is_empty());
        assert!(!lm.tuned.extra.chars().any(|c| c.is_control()));
        assert_eq!(lm.tuned.shard, "/s.gguf");
        assert_eq!(lm.tuned.ple_gguf, "/p.gguf");
        assert_eq!(lm.tuned.ngram, "/n.gguf");
        assert_eq!(lm.tuned.mtp, "/m.mtp");
        assert_eq!(lm.tuned.draft, "/d.gguf");
        assert_eq!(lm.tuned.draft_vocab, "/dv");
        assert_eq!(lm.tuned.cache_disk, "/cd");

        let pr = &san.models.presets[0];
        assert!(pr.params.qwen4_route.is_empty());
        assert!(pr.params.mtp.is_empty());
        assert_eq!(pr.params.reasoning_effort, "low");

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_backup_corrupt_file_deduplicates_identical_contents() {
        let td = std::env::temp_dir().join(format!("ai_cfg_corrupt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();
        let target = td.join("models.json");
        std::fs::write(&target, b"{bad json").unwrap();
        backup_corrupt_file(&target);
        backup_corrupt_file(&target);
        let count = std::fs::read_dir(&td)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("models.json.corrupt."))
            .count();
        assert_eq!(count, 1, "相同损坏内容不得重复生成多个备份");
        let _ = std::fs::remove_dir_all(&td);
    }
}
