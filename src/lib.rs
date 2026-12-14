//! 本地模型启动器（Rust 版）
//!
//! 扫描 scripts/ 目录里的模型脚本，点一下启动/切换模型。
//! 功能对齐原 Python 版：分组、启动/停止（互斥）、实时状态（显存/温度/GPU）、一键组合。

//! 库根：全部业务模块（含 egui UI）都在这里，Tauri 壳与 CLI 入口按需引用。

mod config;
mod engine;
mod i18n;
mod model_hub;
mod model_store;
mod proc;
mod router;
mod router_anthropic;
pub(crate) mod script;
mod system;
mod theme;
mod tray;
mod update;
mod ui;
mod wrap;

use ui::*;

/// 供 Tauri 壳等外部集成调用的核心逻辑入口。
/// 薄封装：真正的实现在各业务模块里，这里只做可见性收敛，避免把整个模块树对外 public。
pub mod api {
    pub use crate::script::ScriptKind;
    // 调参表单的类型也要跨 crate：壳的 set_script_tune 入参直接用它反序列化。
    pub use crate::script::TuneParams;

    /// 按路径优先、内容兜底判定脚本种类（\\ 与 / 分隔符都认）。
    pub fn detect_script_kind(path: &std::path::Path) -> Option<ScriptKind> {
        if let Some(k) = crate::script::detect_kind_from_path(path) {
            return Some(k);
        }
        crate::script::read_script_text(path)
            .as_deref()
            .and_then(crate::script::detect_kind_from_content)
    }

    /// 校验脚本外部引用（主模型 / Strata 运行配置 / 视觉与分片伴随文件）是否仍有效。
    /// 返回 `None` 表示健康，`Some(原因)` 表示已失效。
    pub fn check_script_health(path: &std::path::Path, kind: ScriptKind) -> Option<String> {
        crate::ui::helpers::cache::check_script_health(path, kind)
    }

    /// 读脚本正文（UTF-8 / 本地编码兜底见实现）。
    pub fn read_script_text(path: &std::path::Path) -> Option<String> {
        crate::script::read_script_text(path)
    }

    /// 脚本行（列表视图）：编号 / 名称 / 种类 / 端口 / 路径 / 运行状态。
    #[derive(Clone, serde::Serialize)]
    pub struct ScriptRow {
        pub num: String,
        pub name: String,
        pub kind: String,
        pub port: String,
        pub path: String,
        pub running: bool,
        pub loading: bool,
        pub strata_tag: String,
    }

    /// 扫描 scripts 目录（主 crate 真实扫描逻辑）并附带运行状态。
    /// 同步执行；壳侧应放到阻塞线程池调用。
    pub fn list_model_scripts() -> Vec<ScriptRow> {
        let scripts = crate::script::scan_scripts();
        let procs: std::sync::Arc<str> = crate::system::all_processes().into();
        let launching = std::collections::HashSet::new();
        scripts
            .iter()
            .map(|s| {
                let (running, loading) = crate::script::run_state(s, &procs, &launching);
                let view = crate::script::ScriptView::of(s);
                ScriptRow {
                    num: view.num,
                    name: view.name,
                    kind: s.kind.label().to_string(),
                    port: view.port,
                    path: s.path.to_string_lossy().into_owned(),
                    running,
                    loading,
                    strata_tag: view.strata_tag,
                }
            })
            .collect()
    }

    /// 启动一个扫描到的脚本（互斥清场 / 常驻保留全部走主 crate 逻辑）。
    /// 同步阻塞到启动流程返回；壳侧应放到阻塞线程池调用。
    pub fn start_model_script(path: &str) -> Result<String, String> {
        let cfg = crate::config::Config::load();
        let scripts = crate::script::scan_scripts();
        crate::script::cleanup_stale_lan_copies(&scripts);
        let s = scripts
            .iter()
            .find(|x| x.path.to_string_lossy() == path)
            .cloned()
            .ok_or_else(|| format!("脚本不在扫描结果中：{path}"))?;
        let paths = crate::script::LaunchPaths {
            llama: crate::script::llama_dir_resolved(&cfg.llama_path),
            sd: cfg.sd_path.clone(),
            comfy: cfg.comfy_path.clone(),
            strata: cfg.strata_path.clone(),
            comfy_pure: cfg.comfy_pure,
            open_browser: cfg.open_browser,
        };
        crate::script::start_script_keeping(
            &s,
            &scripts,
            &paths,
            None,
            &cfg.router_resident_models,
        )
    }

    /// 系统状态快照（显存 / 温度 / GPU 占用，格式化字符串与桌面版状态卡片一致）。
    /// 同步执行（跑外部探测命令可能上百毫秒）；壳侧应放到阻塞线程池调用。
    pub fn system_status() -> Vec<(String, String)> {
        let st = crate::system::SystemStatus::probe();
        vec![
            ("vram".into(), st.vram),
            ("temp".into(), st.temp),
            ("util".into(), st.util),
        ]
    }

    /// 停止一个扫描到的脚本。
    pub fn stop_model_script(path: &str) -> Result<String, String> {
        let scripts = crate::script::scan_scripts();
        let s = scripts
            .iter()
            .find(|x| x.path.to_string_lossy() == path)
            .ok_or_else(|| format!("脚本不在扫描结果中：{path}"))?;
        Ok(crate::script::stop_script(s))
    }

    /// 调参数据：llama.cpp 组返回完整参数表；strata 组目前只回 kind（走 strata 专用页）。
    #[derive(Clone, serde::Serialize)]
    pub struct ScriptTune {
        pub path: String,
        pub kind: String,
        pub params: Option<crate::script::TuneParams>,
    }

    /// 读脚本当前的调参参数（llama.cpp 组）。同步 IO；壳侧应放到阻塞线程池调用。
    pub fn load_script_tune(path: &str) -> Result<ScriptTune, String> {
        use crate::script::detect_kind_from_path;
        use std::path::Path;
        let p = Path::new(path);
        if !p.is_file() {
            return Err(format!("脚本不存在：{path}"));
        }
        let kind = detect_kind_from_path(p)
            .or_else(|| {
                crate::script::read_script_text(p).as_deref().and_then(crate::script::detect_kind_from_content)
            })
            .ok_or_else(|| "无法判定脚本种类".to_string())?;
        let kind_label = kind.label().to_string();
        let params = if kind.label() == crate::script::ScriptKind::Llama.label() {
            let content = crate::script::read_script_text(p).ok_or_else(|| "脚本读取失败".to_string())?;
            Some(crate::script::TuneParams::from_content_in(
                &content,
                p.parent(),
            ))
        } else {
            None
        };
        Ok(ScriptTune {
            path: path.to_string(),
            kind: kind_label,
            params,
        })
    }

    /// 界面设置页的配置快照（只暴露设置页真正要编辑的字段）。
    #[derive(Clone, serde::Serialize, serde::Deserialize)]
    #[serde(default)]
    pub struct AppConfig {
        pub llama_path: String,
        pub sd_path: String,
        pub comfy_path: String,
        pub strata_path: String,
        pub strata_api_key: String,
        pub output_path: String,
        pub comfy_pure: bool,
        pub open_browser: bool,
        pub lan_share: bool,
        pub lan_port_chat: String,
        pub lan_port_strata: String,
        pub lan_port_draw: String,
        pub proxy: String,
        pub hf_token: String,
        pub github_token: String,
        pub router_enabled: bool,
        pub router_port: String,
        pub log_retention_days: u32,
        pub auto_check_update: bool,
        pub auto_update: bool,
    }

    impl Default for AppConfig {
        fn default() -> Self {
            Self {
                llama_path: String::new(),
                sd_path: String::new(),
                comfy_path: String::new(),
                strata_path: String::new(),
                strata_api_key: String::new(),
                output_path: String::new(),
                comfy_pure: true,
                open_browser: false,
                lan_share: false,
                lan_port_chat: "8090".into(),
                lan_port_strata: "8190".into(),
                lan_port_draw: "8091".into(),
                proxy: String::new(),
                hf_token: String::new(),
                github_token: String::new(),
                router_enabled: false,
                router_port: "8000".into(),
                log_retention_days: 3,
                auto_check_update: true,
                auto_update: true,
            }
        }
    }

    fn app_config_from(cfg: &crate::config::Config) -> AppConfig {
        AppConfig {
            llama_path: cfg.llama_path.clone(),
            sd_path: cfg.sd_path.clone(),
            comfy_path: cfg.comfy_path.clone(),
            strata_path: cfg.strata_path.clone(),
            strata_api_key: cfg.strata_api_key.clone(),
            output_path: cfg.output_path.clone(),
            comfy_pure: cfg.comfy_pure,
            open_browser: cfg.open_browser,
            lan_share: cfg.lan_share,
            lan_port_chat: cfg.lan_port_chat.clone(),
            lan_port_strata: cfg.lan_port_strata.clone(),
            lan_port_draw: cfg.lan_port_draw.clone(),
            proxy: cfg.proxy.clone(),
            hf_token: cfg.hf_token.clone(),
            github_token: cfg.github_token.clone(),
            router_enabled: cfg.router_enabled,
            router_port: cfg.router_port.clone(),
            log_retention_days: cfg.log_retention_days,
            auto_check_update: cfg.auto_check_update,
            auto_update: cfg.auto_update,
        }
    }

    /// 读设置页配置（config.json 的界面可编辑子集）。
    pub fn load_app_config() -> AppConfig {
        app_config_from(&crate::config::Config::load())
    }

    /// 保存设置页配置：先重新 load 再覆盖本子集，其它字段原样保留后写回 config.json。
    fn apply_app_config(cfg: &mut crate::config::Config, new: AppConfig) {
        cfg.llama_path = new.llama_path.trim().to_string();
        cfg.sd_path = new.sd_path.trim().to_string();
        cfg.comfy_path = new.comfy_path.trim().to_string();
        cfg.strata_path = new.strata_path.trim().to_string();
        cfg.strata_api_key = new.strata_api_key.trim().to_string();
        cfg.output_path = new.output_path.trim().to_string();
        cfg.comfy_pure = new.comfy_pure;
        cfg.open_browser = new.open_browser;
        cfg.lan_share = new.lan_share;
        cfg.lan_port_chat = new.lan_port_chat.trim().to_string();
        cfg.lan_port_strata = new.lan_port_strata.trim().to_string();
        cfg.lan_port_draw = new.lan_port_draw.trim().to_string();
        cfg.proxy = new.proxy.trim().to_string();
        cfg.hf_token = new.hf_token.trim().to_string();
        cfg.github_token = new.github_token.trim().to_string();
        cfg.router_enabled = new.router_enabled;
        cfg.router_port = new.router_port.trim().to_string();
        cfg.log_retention_days = new.log_retention_days;
        cfg.auto_check_update = new.auto_check_update;
        cfg.auto_update = new.auto_update;
    }

    pub fn save_app_config(new: AppConfig) -> Result<(), String> {
        let mut cfg = crate::config::Config::load();
        apply_app_config(&mut cfg, new);
        cfg.save().map_err(|e| format!("保存 config.json 失败：{e}"))
    }

    /// 自动寻优：跑 llama-bench 实测 ngl/fa 组合（每个组合最多 90s，整体可能数分钟），
    /// 把最优参数套到当前调参表单上（不落盘，由用户确认后保存）。仅 llama.cpp 组。
    /// 同步阻塞；壳侧应放到阻塞线程池调用。
    pub fn auto_tune_script(path: &str) -> Result<ScriptTune, String> {
        use std::path::Path;
        let p = Path::new(path);
        if !p.is_file() {
            return Err(format!("脚本不存在：{path}"));
        }
        let kind = crate::script::detect_kind_from_path(p)
            .or_else(|| {
                crate::script::read_script_text(p).as_deref().and_then(crate::script::detect_kind_from_content)
            })
            .ok_or_else(|| "无法判定脚本种类".to_string())?;
        let kind_label = kind.label().to_string();
        if kind_label != crate::script::ScriptKind::Llama.label() {
            return Err(format!("{} 脚本不支持 llama.cpp 自动寻优", kind_label));
        }
        let content = crate::script::read_script_text(p).ok_or_else(|| "脚本读取失败".to_string())?;
        // 复用主 crate 现成提取器（MODEL= 变量、%~dp0 / $HOME 展开都支持）
        let model = crate::script::extract_model_path_in(&content, p.parent())
            .ok_or_else(|| "脚本里没找到 -m/--model 的模型路径，无法寻优".to_string())?;
        if !Path::new(&model).is_file() {
            return Err(format!("模型文件不存在：{model}"));
        }
        let cfg = crate::config::Config::load();
        let bin_dir = crate::script::llama_dir_resolved(&cfg.llama_path);
        let preset = crate::script::auto_tune_model(&bin_dir, &model)
            .ok_or_else(|| format!("寻优失败：llama-bench 不可用（目录：{bin_dir}）或全部组合超时"))?;
        let mut params = crate::script::TuneParams::from_content_in(&content, p.parent());
        crate::script::apply_model_preset_to_tune(&mut params, &preset);
        Ok(ScriptTune {
            path: path.to_string(),
            kind: kind_label,
            params: Some(params),
        })
    }

    /// 把调参参数写回脚本（apply_tune 只改 llama.cpp 组；保存前重新解析种类防误写）。
    /// 同步 IO；壳侧应放到阻塞线程池调用。
    pub fn save_script_tune(path: &str, params: crate::script::TuneParams) -> Result<(), String> {
        use std::path::Path;
        let p = Path::new(path);
        if !p.is_file() {
            return Err(format!("脚本不存在：{path}"));
        }
        let kind = crate::script::detect_kind_from_path(p)
            .or_else(|| {
                crate::script::read_script_text(p).as_deref().and_then(crate::script::detect_kind_from_content)
            })
            .ok_or_else(|| "无法判定脚本种类".to_string())?;
        if kind.label() != crate::script::ScriptKind::Llama.label() {
            return Err(format!("{} 脚本不支持 llama.cpp 调参表单", kind.label()));
        }
        let content = crate::script::read_script_text(p).ok_or_else(|| "脚本读取失败".to_string())?;
        let new_content = crate::script::apply_tune(&content, &params);
        if new_content != content {
            std::fs::write(p, new_content).map_err(|e| format!("写回失败：{e}"))?;
        }
        Ok(())
    }
}

use eframe::egui;
use config::Config;
use model_store::{LlamaModel, ModelStore};
use script::{BenchPoint, ModelScript, ScriptKind, TuneParams};
use system::SystemStatus;

/// 单实例锁：第二个 GUI 实例拿不到锁就静默退出（防多开打架）。
fn acquire_instance_lock() -> Option<std::fs::File> {
    let dir = engine::appdata_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("instance.lock");
    // 只当锁用、从不写内容，所以显式不截断（消除 clippy 对 create+write 语义的歧义）
    let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)
    else {
        // 打开锁文件失败（权限/路径异常）时放行启动，避免永久无法打开应用
        return std::fs::File::open(std::env::current_exe().ok()?).ok();
    };
    match f.try_lock() {
        Ok(()) => Some(f),
        Err(std::fs::TryLockError::WouldBlock) => None,
        Err(_) => Some(f),
    }
}

/// 原 main 主体：GUI 启动流程。bin 入口与 Tauri 壳各自调用。
pub fn run_gui() -> eframe::Result {
    // `--wrap` 模式：不建窗口，直接接管子进程并把日志翻译成中文进度。
    // 原来由 scripts/llama/速度显示.py 承担，现在内建进 exe。
    if let Some(code) = wrap::maybe_run() {
        std::process::exit(code);
    }
    // 单实例：同一时间只允许一个 GUI 实例，避免两个窗口各自刷新状态、互相打架。
    // 若已有实例藏在系统托盘里，主动唤醒它再退出，避免用户误以为点不开程序。
    let _instance_lock = match acquire_instance_lock() {
        Some(f) => f,
        None => {
            tray::wake_existing_instance();
            return Ok(());
        }
    };
    // 垂直同步默认开；拖动窗口发顿的话可以用 AI_LAUNCHER_VSYNC=0 关掉试试（会撕裂但更跟手）
    let vsync = std::env::var("AI_LAUNCHER_VSYNC")
        .map(|v| !(v == "0" || v.eq_ignore_ascii_case("false")))
        .unwrap_or(true);
    // 语言要在建窗之前定下来，窗口标题跟着走（默认简体中文；存在外部语言包才加载对应语言）
    let cfg_head = config::Config::load();
    i18n::reload_packs();
    let _ = i18n::set_by_code(&cfg_head.lang);
/// 窗口/任务栏图标：assets/icon64.rgba（64x64 原始 RGBA，零依赖解码）
fn app_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/icon64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 780.0])
            .with_min_inner_size([860.0, 620.0])
            .with_title(i18n::t("模型启动器"))
            .with_icon(app_icon()),
        vsync,
        ..Default::default()
    };
    eframe::run_native(
        "ai-launcher",
        options,
        Box::new(move |cc| {
            let app = App::new(cc, cfg_head);
            // 启动时按保留天数清一次旧日志
            let _ = script::prune_logs(app.config.log_retention_days);
            Ok(Box::new(app))
        }),
    )
}

/// 当前选中的脚本编号（None 表示未选中）
#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Kind(ScriptKind),
}

/// 左侧选中的条目：脚本（scripts/ 里的）或模型库模型（models.json）。
#[derive(Clone, PartialEq, Eq, Hash)]
enum SelectedItem {
    Script(std::path::PathBuf), // 脚本路径（不同分类下编号会重复，不能只存编号）
    Model(String),  // 模型库模型名
}

/// 统一字号：正文 / 辅助说明 / 路径等宽。界面里不再散落魔法数字。
const FONT_BODY: f32 = 12.5;
const FONT_HINT: f32 = 11.0;
const FONT_PATH: f32 = 10.5;
const FONT_TITLE_S: f32 = 13.0;

/// 后台启停/切换/一键停止操作完成后回传给 UI 的结果。
pub(crate) enum BgActionResult {
    StartScript {
        tkey: String,
        stopped: Vec<String>,
        msg: String,
        failed: bool,
    },
    Stop {
        keys: Vec<String>,
        msg: String,
        reset_tab: bool,
    },
    Message {
        stopped: Vec<String>,
        msg: String,
        failed: bool,
    },
}

/// 后台 UI 辅助任务回传（文件选择器 / 代理测试 / 防火墙 / IP 刷新 / 版本探测 / 复制 Token）。
pub(crate) enum BgUiResult {
    Toast { msg: String, err: bool },
    CopyText { text: String, msg: String },
    LanIps(Vec<String>),
    EngineVer { kind: u8, path: String, ver: String },
    PickedScript(Option<std::path::PathBuf>),
    PickedGgufForAdd(Option<std::path::PathBuf>),
    PickedModelFolder(Option<std::path::PathBuf>),
    PickedModelRootDir(Option<std::path::PathBuf>),
    PickedHubDownloadDir(Option<std::path::PathBuf>),
    HubRepoFiles {
        label: String,
        repo_id: Option<String>,
        files: Result<Vec<model_hub::HubFileEntry>, String>,
        preselect_file: Option<String>,
    },
    HubDownloadDone {
        scanned_models: Vec<ScannedModel>,
        mmproj_path: Option<std::path::PathBuf>,
        error: Option<String>,
    },
    PickedModelRelocate {
        model_name: String,
        path: Option<std::path::PathBuf>,
    },
    ScannedImportModels {
        items: Vec<ScannedModel>,
        from_folder: bool,
    },
    StartupSyncModels(Vec<ScannedModel>),
    RefreshedModelsMeta(Vec<(String, String, u64, String)>),
    DuplicateCompanions(Vec<DuplicateCompanionGroup>),
    ScannedLeftoverFiles(Vec<(std::path::PathBuf, u64)>),
    CleanedLeftoverFiles {
        removed: Vec<std::path::PathBuf>,
        freed: u64,
        failed: usize,
    },
    KilledExternalPid { pid: u32, port: String },
    PickedGgufForEdit {
        model_key: String,
        path: Option<std::path::PathBuf>,
    },
    PickedMmprojForModel {
        model_name: String,
        path: Option<std::path::PathBuf>,
    },
    AutoScanModelCompanions {
        model_name: String,
        model_path: String,
        shard: Option<String>,
        mmproj: Option<String>,
    },
    AutoFindSharedPle {
        model_name: String,
        model_path: String,
        ple: Option<String>,
    },
    PickedMmprojForScript {
        script_key: String,
        path: Option<std::path::PathBuf>,
    },
    PickedMmprojForStrataCfg {
        cfg_path: std::path::PathBuf,
        path: Option<std::path::PathBuf>,
    },
    PickedStrataJsonForScript {
        script_path: std::path::PathBuf,
        path: Option<std::path::PathBuf>,
    },
    PickedShardForModel {
        model_name: String,
        path: Option<std::path::PathBuf>,
    },
    PickedPleForModel {
        model_name: String,
        path: Option<std::path::PathBuf>,
    },
    PickedShardForScript {
        script_key: String,
        path: Option<std::path::PathBuf>,
    },
    PickedStrataExtraFile {
        cfg_path: std::path::PathBuf,
        /// 0 = qwen4_mtp, 1 = ple_gguf, 2 = ngram, 3 = dflash, 4 = expert_profile, 5 = pack
        field: u8,
        path: Option<std::path::PathBuf>,
    },
    PickedStrataTokenizerDir {
        cfg_path: std::path::PathBuf,
        dir: Option<std::path::PathBuf>,
    },
    QuickChatDone {
        target_key: String,
        res: Result<script::QuickChatReply, String>,
    },
    PickedChatImage(Option<std::path::PathBuf>),
    AbBenchDone {
        model_name: String,
        llama: Result<model_store::EngineBench, String>,
        strata: Result<model_store::EngineBench, String>,
    },
    PickedBackupExport(Option<std::path::PathBuf>),
    PickedBackupImport(Option<std::path::PathBuf>),
    LlamaVersionDeleted {
        label: String,
        was_active: bool,
        prev_llama_path: Option<String>,
        fallback_llama_path: Option<String>,
        res: Result<Vec<engine::LlamaInstalledVersion>, String>,
    },
    PickedDir { slot: u8, dir: Option<std::path::PathBuf> },
    AppUpdate { info: Option<system::AppUpdateInfo>, manual: bool },
    UpdateDownload {
        version: String,
        temp: Option<std::path::PathBuf>,
        error: Option<String>,
        /// 下载成功但跳过了 SHA-256 校验（系统缺哈希工具）时的警示文案
        warning: Option<String>,
    },
}

/// 用量统计的 Strata 鉴权目标（脚本或模型库直启 preset）。
#[derive(Clone)]
pub(crate) enum UsageStrata {
    Script(Box<script::ModelScript>),
    ModelPreset { cache_id: String, preset: String, no_api_key: bool },
}

/// 用量缓存：`(key, 最后一次用量)`，避免每帧重复拉取。
type UsageCache = std::sync::Arc<std::sync::Mutex<Option<(String, Option<script::TokenUsage>)>>>;
/// 一键优化：后台任务结果句柄（外层 Option=是否完成，内层 Option=是否成功）。
type BenchHandle = Option<std::sync::Arc<std::sync::Mutex<Option<Option<(String, Vec<BenchPoint>)>>>>>;
/// 模型库调优：后台任务结果句柄（外层 Option=是否完成，内层 Option=是否成功）。
type TuneResultHandle = Option<std::sync::Arc<std::sync::Mutex<Option<Option<(String, model_store::ModelParams)>>>>>;

type ScanPending = std::sync::Arc<std::sync::Mutex<Option<(u64, Vec<script::ModelScript>)>>>;

struct App {
    /// 顶部条 logo（Saya 头像，64x64 RGBA 内嵌，零依赖）
    saya_logo: egui::TextureHandle,
    scripts: Vec<ModelScript>,
    /// 左侧列表的轻量快照（`refresh()` 里算好）：避免每帧深拷贝整个 `scripts`
    /// （含每条脚本的 `model_files` 完整路径列表）。
    scripts_view: Vec<script::ScriptView>,
    /// 上一帧耗时（毫秒），设置页用来判断渲染是不是慢
    frame_ms: f32,
    /// 字体是否已预热（第一帧才做，App::new 时 egui 还没初始化字体系统）
    fonts_warmed: bool,
    /// 启动首帧是否已派发后台进程/GPU/IP 探测（避免 App::new 同步跑 PowerShell 拖慢冷启动）
    startup_probed: bool,
    /// 脚本里引用了不存在的引擎路径（引擎搬家后体检用）
    path_issues: Vec<script::PathIssue>,
    selected: Option<SelectedItem>,
    filter: Filter,
    status: SystemStatus,
    /// 上次刷新状态的时间
    last_refresh: std::time::Instant,
    /// 操作反馈消息
    message: String,
    /// 操作反馈是否为错误（错误时顶部消息显示红色，别让「没起来」看起来像成功）
    message_err: bool,
    /// 上一帧处于「运行中」的脚本（script_key），用来发现「跑着跑着掉线」
    was_running: std::collections::HashSet<String>,
    /// 启动/停止操作记录（日志页「启动记录」标签用）
    launch_log: Vec<String>,
    /// 日志页是否切到「启动记录」（false = 运行日志）
    log_show_launch: bool,
    /// 日志页级别筛选：0 = 全部 / 1 = WARN+ / 2 = ERROR
    log_level_filter: u8,
    /// 日志页关键词搜索
    log_search: String,
    /// 日志页是否自动换行（false 时支持横向滚动看宽表格/长命令）
    log_wrap: bool,
    /// 用量页：后台线程拉取 /metrics 的缓存（端口 → 结果），绝不在 UI 线程同步阻塞
    usage_cache: UsageCache,
    usage_dirty: std::sync::Arc<std::sync::atomic::AtomicBool>,
    usage_view: Option<(String, Option<script::TokenUsage>)>,
    usage_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    usage_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    usage_at: Option<(String, std::time::Instant)>,
    /// 右侧当前 tab
    tab: Tab,
    /// 调参页：当前脚本的调参状态、已落盘快照与缓存的原值（避免每帧读盘与光标丢失）
    tune_params: Option<TuneParams>,
    tune_saved: Option<TuneParams>,
    tune_origin: Option<TuneParams>,
    /// 调参页：调参状态对应的脚本路径
    tune_num: Option<String>,
    /// Strata 调参页：上一次「查看计划」的输出 + 后台拉取状态（绑定脚本 key）
    strata_plan: Option<(String, String)>,
    strata_plan_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    strata_plan_slot: std::sync::Arc<std::sync::Mutex<Option<(String, String)>>>,
    /// Strata 调参页：缓存当前脚本的 model / @vision / @api_key（避免每帧读盘与逐字写盘）
    strata_meta_path: Option<std::path::PathBuf>,
    strata_model_cache: String,
    strata_has_launch: bool,
    strata_auto_sync_json: bool,
    /// 调参/详情页文本框自动保存防抖计时器（打字防抖 350ms，点击药丸/复选框/失焦立即落盘）
    tune_autosave_at: Option<std::time::Instant>,
    tune_autosave_retry_at: Option<std::time::Instant>,
    strata_vision_cache: String,
    strata_api_key_buf: String,
    strata_api_key_saved: String,
    /// Strata 调参页：后台调参任务所属脚本 key 与输出（实时追加）
    strata_tune_key: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    strata_tune_out: std::sync::Arc<std::sync::Mutex<String>>,
    /// Strata 调参页：是否有调参任务在跑
    strata_tune_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Strata 调参页：结束标记（Some((脚本 key, 是否成功, 摘要文案))）
    strata_tune_done: std::sync::Arc<std::sync::Mutex<Option<(String, bool, String)>>>,
    /// Strata 启动参数：当前脚本的编辑状态、已落盘快照、进入页面时的初始快照与对应脚本 key
    strata_params: Option<script::StrataTuneParams>,
    strata_params_saved: Option<script::StrataTuneParams>,
    strata_params_origin: Option<script::StrataTuneParams>,
    strata_params_num: Option<String>,
    /// Strata 启动参数：当前脚本若为导入的 server.py 包装器，参数存在 `--config` 指向的运行配置里
    strata_cfg_path: Option<std::path::PathBuf>,
    /// Strata 运行配置里的视觉设置（启用开关、mmproj 路径、GPU/CPU）及已落盘快照
    strata_vision_cfg: script::StrataVisionConfig,
    strata_vision_saved: script::StrataVisionConfig,
    /// Strata 运行配置里的资源与投机高级参数、已落盘快照与初始快照
    strata_extra_cfg: script::StrataConfigExtra,
    strata_extra_saved: script::StrataConfigExtra,
    strata_extra_origin: script::StrataConfigExtra,
    /// 脚本详情页 Strata JSON 路径与存在性缓存（避免每帧读盘与 is_file()）
    detail_strata_cfg_key: Option<String>,
    detail_strata_cfg_path: Option<std::path::PathBuf>,
    detail_strata_cfg_exists: bool,
    /// Strata 调参页：模式 quick / thorough
    strata_mode: String,
    /// Strata 调参页：目标 speed / room / room:2048
    strata_goal: String,
    /// Strata 调参页：用途 chat / coding
    strata_use: String,

    /// ComfyUI 调参页状态（按脚本 key 绑定）
    comfy_edit: script::ComfyParams,
    comfy_num: Option<String>,
    comfy_wf: Vec<script::ComfyWorkflow>,
    comfy_wf_root: String,
    comfy_wf_sel: usize,
    /// 后台启停/切换/一键停止任务（避免 UI 线程同步 sleep 冻结窗口）
    switch_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    switch_result: std::sync::Arc<std::sync::Mutex<Option<BgActionResult>>>,
    /// 后台 UI 辅助任务（代理测试/防火墙/IP/复制 Token/文件选择器/版本探测）
    bg_ui_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    picker_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ver_probe_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    bg_ui_results: std::sync::Arc<std::sync::Mutex<Vec<BgUiResult>>>,
    /// 设置页「日志保留天数 / 出图目录 / 代理 / 局域网端口」输入缓冲（跨帧持久、失焦/回车/按钮才落盘）
    log_days_buf: String,
    output_path_buf: String,
    output_path_synced: String,
    proxy_buf: String,
    proxy_synced: String,
    lan_port_chat_buf: String,
    lan_port_strata_buf: String,
    lan_port_draw_buf: String,
    /// 设置页全局 Strata API Key 输入缓冲与显隐状态
    strata_api_key_cfg_buf: String,
    strata_api_key_cfg_synced: String,
    show_strata_api_key: bool,
    /// 环境检测结果 / 后台任务标志
    env_items: std::sync::Arc<std::sync::Mutex<Option<Vec<system::EnvItem>>>>,
    env_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 日志缓存 + 实际日志路径缓存 + 日志解析指标缓存（避免每帧 read_dir 和重复解析）
    log_cache: String,
    log_actual_path_cache: String,
    /// 上次读取日志的文件签名（路径 + 字节数 + 修改时间），避免后台轮询重复读盘
    log_file_sig: Option<(String, u64, std::time::SystemTime)>,
    /// 日志缓存的代次号：每次 `refresh_selected_log` 真正重读日志就 +1，
    /// 用它判断是否需要重新解析，避免每帧对整段日志做哈希。
    log_gen: u64,
    log_stats_cache: (u64, script::RuntimeStats),
    /// 模型库直启（非脚本）当前运行/加载中的模型数，用于空闲降频判定。
    active_models: usize,
    /// 预计算的模型库条目运行态缓存（模型名 -> (running, loading, effective_port)），
    /// 在 `refresh_state()` 中一次性计算，消除 UI 每帧遍历进程快照。
    model_states: std::collections::HashMap<String, (bool, bool, String)>,
    /// 当前选中 strata 脚本的监控快照（带脚本 key 与指数退避冷却，防失败时高频起子进程）
    strata_cache: std::sync::Arc<std::sync::Mutex<Option<(String, script::StrataSnapshot)>>>,
    strata_probe_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    strata_probe_at: Option<(String, std::time::Instant)>,
    strata_probe_fails: std::sync::Arc<std::sync::atomic::AtomicU32>,
    strata_probe_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// 右侧 Strata 原生状态监控面板折叠状态、暂停/固定目标、SSE 实时流句柄与历史缓冲
    strata_monitor_open: bool,
    strata_monitor_paused: bool,
    strata_monitor_pinned_key: Option<String>,
    strata_stream: crate::ui::panels::strata_monitor::StrataStreamHandle,
    strata_monitor_history: crate::ui::panels::strata_monitor::StrataMonitorHistory,
    /// 当前运行中 llama 实例的 /metrics + /props 运行时统计缓存（后台线程拉取，不阻塞 UI）
    llama_stats_cache: std::sync::Arc<std::sync::Mutex<Option<(String, script::RuntimeStats)>>>,
    llama_stats_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    llama_stats_at: Option<(String, std::time::Instant)>,
    /// 已经下发给窗口的置顶状态（只在变化时发 ViewportCommand）
    applied_top: bool,
    /// 一键优化：bench 结果（绑定脚本 key）
    bench_results: Option<(String, Vec<BenchPoint>)>,
    /// 一键优化：是否正在跑
    bench_running: bool,
    /// 一键优化：进度消息
    bench_msg: String,
    /// 一键优化：后台任务忙碌标志（配合 BusyGuard 防异常后卡死）
    bench_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 一键优化：后台任务结果句柄（外层 Option=是否完成，内层 Option=是否成功）
    bench_handle: BenchHandle,
    /// 应用配置（llama.cpp 路径等）
    config: Config,
    /// 本机局域网 IP 缓存（进设置页时不用每次跑 PowerShell）
    lan_ips: Vec<String>,
    /// 模型库（直接管理的本地模型：llama.cpp / Strata 都可）
    model_store: ModelStore,
    /// 模型库调优忙碌标志（配合 BusyGuard 防重复触发或异常后永久空转）
    tune_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 模型库调优结果回传（外层 Option=是否完成，内层 Option=是否成功）
    tune_result_handle: TuneResultHandle,
    /// Strata 最新版本查询结果（None=未查询，Some=已查询）
    strata_latest: std::sync::Arc<std::sync::Mutex<Option<system::StrataLatest>>>,
    /// 已安装的 Strata 引擎清单（主引擎 + 各架构专用引擎），后台算一次并带并发守卫
    strata_engines: std::sync::Arc<std::sync::Mutex<Option<Vec<system::StrataEngine>>>>,
    strata_engines_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Strata 支持的模型架构清单（后台探测，避免首次打开模型库同步跑子进程卡 UI）
    strata_archs_cache: std::sync::Arc<std::sync::Mutex<Option<Vec<String>>>>,
    strata_archs_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// GPU 状态也在后台线程探测：nvidia-smi 冷启动几十到几百毫秒，
    /// 每 3 秒在主线程跑一次会让界面周期性卡顿。
    status_cache: std::sync::Arc<std::sync::Mutex<SystemStatus>>,
    status_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 进程列表缓存：后台线程异步刷新（Windows 上 PowerShell 冷启动约 0.4s，同步会卡 UI）。
    /// 存 `Arc<str>` 而不是 `String`：UI 每帧都要取一份，克隆只是引用计数 +1，
    /// 不再是几百 KB 的整串拷贝。
    procs: std::sync::Arc<std::sync::Mutex<std::sync::Arc<str>>>,
    /// 后台进程探测是否还在跑，避免重复 spawn
    procs_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 后台状态/进程探测完成后置 true，让下一帧立刻 refresh 同步最新结果
    probe_dirty: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 后台 scripts 扫描：待消费的结果（含代次）/ 占用标记 / 完成标记
    scan_pending: ScanPending,
    scan_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    scan_dirty: std::sync::Arc<std::sync::atomic::AtomicBool>,
    scan_epoch: u64,
    /// 本程序点过「启动」的脚本路径：只用来认领「加载中」，
    /// 同端口/同 gguf 的另一条不会被误标成黄圈。
    launching: std::collections::HashSet<String>,
    /// 最近一次点「启动」的脚本 key + 时间：同端口有多个脚本时优先显示它，
    /// 否则会按编号小的把状态显示成别的脚本。
    last_launch: Option<(String, std::time::Instant)>,
    /// 顶部消息开始显示的时间（几秒后自动消失，如「llama.cpp 已更新到 …」）
    message_since: Option<std::time::Instant>,
    /// 上次看到的顶部消息文本（检测新消息，重新计时）
    message_seen: String,
    /// 设置页当前分区：0 基本 / 1 引擎 / 2 网络 / 3 关于
    settings_section: usize,
    /// 详情页编辑缓冲：当前编辑对象 key（"m:名字" / "s:路径"）
    edit_key: Option<String>,
    edit_port: String,
    edit_path: String,
    edit_mmproj: String,
    edit_note: String,
    edit_tags: String,
    /// 左侧边栏快速搜索词、聚焦触发（Cmd/Ctrl+F）、「仅看运行中」与自定义标签筛选
    sidebar_search: String,
    sidebar_search_focus: bool,
    sidebar_running_only: bool,
    sidebar_broken_only: bool,
    sidebar_tag_filter: String,
    /// 侧边栏多选模式、已选条目集合、区间连选锚点与批量删除二次确认时间戳
    sidebar_multi_mode: bool,
    sidebar_selected: std::collections::HashSet<SelectedItem>,
    sidebar_anchor: Option<SelectedItem>,
    confirm_sidebar_batch_delete: Option<std::time::Instant>,
    /// 外部占用端口一键结束进程的二次确认状态（6 秒内再点确认）
    confirm_kill_pid: Option<(u32, std::time::Instant)>,
    /// 模型库页搜索词、分类筛选（0=全部 / 1=llama.cpp / 2=Strata / 3=视觉 / 4=代码 / 5=推理 / 6=收藏 / 7=文件缺失）、自定义标签筛选与排序（0=默认置顶 / 1=名称 / 2=最近使用 / 3=文件大小 / 4=引擎）
    library_search: String,
    library_filter: u8,
    library_tag_filter: String,
    library_sort: u8,
    /// 模型库页是否展开常用模型目录管理区
    show_model_dirs: bool,
    /// 模型库批量操作模式与选中模型名集合
    library_batch_mode: bool,
    library_selected: std::collections::HashSet<String>,
    batch_tag_buf: String,
    confirm_batch_remove: Option<std::time::Instant>,
    /// 模型库「清理缺失」二次确认时间戳（6 秒窗口）
    confirm_prune_missing: Option<std::time::Instant>,
    /// 模型库后台检测出的重复伴随文件组（内容完全一致但路径不同）
    dup_companions: Vec<DuplicateCompanionGroup>,
    /// 模型库后台扫描出的残留临时文件预览列表 `(路径, 字节数, 是否勾选清理)`
    leftover_files: Vec<(std::path::PathBuf, u64, bool)>,
    /// 模型库一键体检结果与面板展开开关
    health_issues: Vec<crate::ui::library::ModelHealthIssue>,
    show_health_panel: bool,
    /// 后台模型目录扫描状态与已发现模型数
    import_scan_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    import_scan_found: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// 模型库远程下载（HuggingFace / ModelScope）弹窗状态与进度
    show_hub_download: bool,
    hub_input: String,
    hub_source: model_hub::HubSource,
    hub_hf_mirror: bool,
    hub_fetch_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    hub_repo_label: String,
    hub_repo_id: String,
    hub_file_filter: String,
    hub_repo_files: Vec<model_hub::HubFileEntry>,
    hub_selected_model: String,
    hub_selected_vision: String,
    hub_download_dir: String,
    hub_dl_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    hub_dl_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    hub_dl_progress: std::sync::Arc<std::sync::Mutex<model_hub::HubDownloadProgress>>,
    /// Windows 系统托盘常驻句柄与强制退出标记
    tray: tray::TrayHandle,
    tray_force_quit: bool,
    /// 60 秒硬件与推理吞吐实时折线图采样缓冲
    telemetry_history: crate::ui::panels::telemetry_chart::TelemetryHistory,
    last_telemetry_at: std::time::Instant,
    /// 自动双引擎 A/B 测速状态
    ab_bench_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ab_bench_status: std::sync::Arc<std::sync::Mutex<String>>,
    /// 统一 API 路由代理句柄与设置输入缓冲
    router: router::RouterHandle,
    router_port_buf: String,
    router_idle_buf: String,
    router_strata_synced: bool,
    /// 脚本详情页「端口」独立输入缓冲（跨帧持久，解决每帧重置无法输入）
    edit_script_port_key: Option<String>,
    edit_script_port: String,
    /// 原地改名：正在编辑的条目（None = 没有在改名）
    editing: Option<SelectedItem>,
    /// 原地改名：输入缓冲
    editing_buf: String,
    /// 原地改名：下一帧把焦点抢到输入框（只在刚进入时抢一次，否则永远失不了焦）
    edit_focus: bool,
    /// 上次点击的条目和时间：自己判双击，不依赖 egui 的阈值
    last_click: Option<(SelectedItem, std::time::Instant)>,
    /// 模型详情页的参数编辑缓冲
    m_edit: model_store::ModelParams,
    /// 轻量对话测试（多轮 + 视觉图片验证）状态
    quick_chat_prompt: String,
    quick_chat_pending_prompt: String,
    quick_chat_history: (String, Vec<(String, String)>),
    quick_chat_image: Option<std::path::PathBuf>,
    quick_chat_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    quick_chat_max_tokens: u32,
    quick_chat_result: Option<(String, Result<script::QuickChatReply, String>)>,
    /// GitHub / HuggingFace Token 独立输入缓冲（避免输入一半被其它设置项顺带保存）
    github_token_buf: String,
    hf_token_buf: String,
    /// 自定义调参预设名称输入缓冲
    preset_name_buf: String,
    llama_ver: Option<(String, String)>,
    /// `llamacpp/` 下已保存的版本清单（最多 3 份轮转槽位 + 兼容旧目录），后台扫描并缓存
    llama_versions: std::sync::Arc<std::sync::Mutex<Option<Vec<engine::LlamaInstalledVersion>>>>,
    llama_versions_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 二次确认删除 llama.cpp 版本的临时态
    confirm_del_llama_ver: Option<(std::path::PathBuf, std::time::Instant)>,
    sd_ver: Option<(String, String)>,
    comfy_ver: Option<(String, String)>,
    /// Strata 探测结果（后台线程写入；None = 还没探测完）
    strata_slot: std::sync::Arc<std::sync::Mutex<Option<system::StrataInfo>>>,
    strata_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 引擎下载/安装的进度（由 engine.rs 的后台 PowerShell 写 json，这里轮询读）
    engine_job: engine::Job,
    /// 本次任务的结果是否已经落到 config 里（避免每帧重复写盘）
    engine_applied: bool,
    /// 上次读进度文件的时间
    engine_poll_at: std::time::Instant,
    /// ai-launcher 自身的新版本检测状态
    app_update: Option<system::AppUpdateInfo>,
    app_update_checked: bool,
    app_update_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 自动更新：后台下载进行中 / 已就绪 / 失败
    update_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    update_ready: Option<(std::path::PathBuf, String)>,
    update_error: Option<String>,
    /// 已下载但未能做 SHA-256 完整性校验时的常驻提示（缺哈希工具）
    update_warn: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Detail,
    Tune,
    Log,
    Usage,
    Settings,
    Library,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, cfg0: Config) -> Self {
        // 代理与 GitHub Token 要在任何下载发生之前写入进程内状态（引擎更新脚本读它）
        engine::set_proxy(&cfg0.proxy);
        engine::set_github_token(&cfg0.github_token);
        system::set_strata_hint(&cfg0.strata_path);
        i18n::reload_packs();
        let _ = i18n::set_by_code(&cfg0.lang);
        // 主题：light / dark 明确指定，空则跟随系统
        // egui 0.29 用 ThemePreference 决定用哪套 style，set_visuals 会被它盖回去
        match cfg0.theme.as_str() {
            "light" => cc.egui_ctx.set_theme(egui::ThemePreference::Light),
            "dark" => cc.egui_ctx.set_theme(egui::ThemePreference::Dark),
            _ => {
                if system::system_dark() {
                    cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
                } else {
                    cc.egui_ctx.set_theme(egui::ThemePreference::Light);
                }
            }
        }
        setup_fonts(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx);
        let saya_logo = cc.egui_ctx.load_texture(
            "saya_logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [64, 64],
                include_bytes!("../assets/logo64.rgba"),
            ),
            egui::TextureOptions::LINEAR,
        );
        // 老版本把脚本平铺在 scripts/ 根目录，这里按 @kind 挪进 llama/strata/comfyui/sd（幂等）
        script::migrate_flat_scripts();
        // 刷新 scripts\llama-path.bat 等「路径单一来源」文件：脚本靠 call 它们取版本号
        let _ = script::write_path_env_files(&script::LaunchPaths {
            llama: cfg0.llama_path.clone(),
            sd: cfg0.sd_path.clone(),
            comfy: cfg0.comfy_path.clone(),
            strata: cfg0.strata_path.clone(),
            comfy_pure: cfg0.comfy_pure,
            open_browser: cfg0.open_browser,
        });
        let mut scripts = script::scan_scripts();
        // 指定过 ComfyUI 目录却还没有出图脚本时，自动补一个
        if !cfg0.comfy_path.is_empty() {
            if let Ok(Some(_)) = script::ensure_comfy_script(&cfg0.comfy_path, &scripts) {
                scripts = script::scan_scripts();
            }
        }
        script::set_lan_share(cfg0.lan_share);
        script::set_strata_api_key(&cfg0.strata_api_key);
        let status = SystemStatus::default();
        // 如果上次退出前 engine-job.json 已经 done，启动时视为已处理，避免覆盖用户后来手动改过的路径
        let engine_job = engine::read_job();
        let engine_applied = engine_job.done;
        let log_days_buf = cfg0.log_retention_days.to_string();
        let output_path_buf = cfg0.output_path.clone();
        let output_path_synced = cfg0.output_path.clone();
        let proxy_buf = cfg0.proxy.clone();
        let proxy_synced = cfg0.proxy.clone();
        let lan_port_chat_buf = cfg0.lan_port_chat.clone();
        let lan_port_strata_buf = cfg0.lan_port_strata.clone();
        let lan_port_draw_buf = cfg0.lan_port_draw.clone();
        let router_port_buf = cfg0.router_port.clone();
        let router_idle_buf = cfg0.router_idle_unload_min.to_string();
        let strata_api_key_cfg_buf = cfg0.strata_api_key.clone();
        let strata_api_key_cfg_synced = cfg0.strata_api_key.clone();
        let github_token_buf = cfg0.github_token.clone();
        let hf_token_buf = cfg0.hf_token.clone();
        let hub_download_dir = if !cfg0.hub_download_dir.trim().is_empty() {
            cfg0.hub_download_dir.clone()
        } else {
            script::scripts_dir()
                .parent()
                .map(|p| p.join("models").display().to_string())
                .unwrap_or_default()
        };
        let launch_log = script::load_ops_log(cfg0.log_retention_days);
        let strata_monitor_open = cfg0.strata_monitor_open;
        Self {
            scripts_view: scripts.iter().map(script::ScriptView::of).collect(),
            scripts,
            saya_logo,
            frame_ms: 0.0,
            fonts_warmed: false,
            startup_probed: false,
            path_issues: Vec::new(),
            selected: None,
            filter: Filter::All,
            status: status.clone(),
            last_refresh: std::time::Instant::now(),
            message: String::new(),
            message_err: false,
            message_since: None,
            message_seen: String::new(),
            was_running: std::collections::HashSet::new(),
            launch_log,
            log_show_launch: false,
            log_level_filter: 0,
            log_search: String::new(),
            log_wrap: true,
            usage_cache: std::sync::Arc::new(std::sync::Mutex::new(None)),
            usage_dirty: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            usage_view: None,
            usage_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            usage_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            usage_at: None,
            tab: Tab::Detail,
            strata_plan: None,
            strata_plan_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            strata_plan_slot: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_meta_path: None,
            strata_model_cache: String::new(),
            strata_has_launch: false,
            strata_auto_sync_json: true,
            tune_autosave_at: None,
            tune_autosave_retry_at: None,
            strata_vision_cache: String::new(),
            strata_api_key_buf: String::new(),
            strata_api_key_saved: String::new(),
            strata_api_key_cfg_buf,
            strata_api_key_cfg_synced,
            show_strata_api_key: false,
            strata_tune_key: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_tune_out: std::sync::Arc::new(std::sync::Mutex::new(String::new())),
            strata_tune_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            strata_tune_done: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_params: None,
            strata_params_saved: None,
            strata_params_origin: None,
            strata_params_num: None,
            strata_cfg_path: None,
            strata_vision_cfg: script::StrataVisionConfig::default(),
            strata_vision_saved: script::StrataVisionConfig::default(),
            strata_extra_cfg: script::StrataConfigExtra::default(),
            strata_extra_saved: script::StrataConfigExtra::default(),
            strata_extra_origin: script::StrataConfigExtra::default(),
            detail_strata_cfg_key: None,
            detail_strata_cfg_path: None,
            detail_strata_cfg_exists: false,
            strata_mode: "quick".to_string(),
            strata_goal: "speed".to_string(),
            strata_use: "chat".to_string(),

            tune_params: None,
            tune_saved: None,
            tune_origin: None,
            tune_num: None,
            comfy_edit: script::ComfyParams::default(),
            comfy_num: None,
            comfy_wf: Vec::new(),
            comfy_wf_root: String::new(),
            comfy_wf_sel: 0,
            switch_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            switch_result: std::sync::Arc::new(std::sync::Mutex::new(None)),
            bg_ui_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            picker_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ver_probe_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            bg_ui_results: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            log_days_buf,
            output_path_buf,
            output_path_synced,
            proxy_buf,
            proxy_synced,
            lan_port_chat_buf,
            lan_port_strata_buf,
            lan_port_draw_buf,
            env_items: std::sync::Arc::new(std::sync::Mutex::new(None)),
            env_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            log_cache: String::new(),
            log_actual_path_cache: String::new(),
            log_file_sig: None,
            log_gen: 0,
            log_stats_cache: (0, script::RuntimeStats::default()),
            active_models: 0,
            model_states: std::collections::HashMap::new(),
            strata_cache: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_probe_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            strata_probe_at: None,
            strata_probe_fails: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)),
            strata_probe_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            strata_monitor_open,
            strata_monitor_paused: false,
            strata_monitor_pinned_key: None,
            strata_stream: crate::ui::panels::strata_monitor::StrataStreamHandle::default(),
            strata_monitor_history: crate::ui::panels::strata_monitor::StrataMonitorHistory::default(),
            llama_stats_cache: std::sync::Arc::new(std::sync::Mutex::new(None)),
            llama_stats_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            llama_stats_at: None,
            applied_top: false,
            bench_results: None,
            bench_running: false,
            bench_msg: String::new(),
            bench_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            bench_handle: None,
            config: cfg0,
            lan_ips: Vec::new(),
            model_store: ModelStore::load(),
            tune_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            tune_result_handle: None,
            strata_latest: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_engines: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_engines_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            strata_archs_cache: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_archs_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            status_cache: std::sync::Arc::new(std::sync::Mutex::new(status.clone())),
            status_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            // 启动首帧在后台异步探测，避免建窗前同步跑 PowerShell 拖慢冷启动
            procs: std::sync::Arc::new(std::sync::Mutex::new(std::sync::Arc::from(""))),
            procs_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            probe_dirty: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            scan_pending: std::sync::Arc::new(std::sync::Mutex::new(None)),
            scan_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            scan_dirty: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            scan_epoch: 0,
            launching: std::collections::HashSet::new(),
            last_launch: None,
            settings_section: 0,
            edit_key: None,
            edit_port: String::new(),
            edit_path: String::new(),
            edit_mmproj: String::new(),
            edit_note: String::new(),
            edit_tags: String::new(),
            sidebar_search: String::new(),
            sidebar_search_focus: false,
            sidebar_running_only: false,
            sidebar_broken_only: false,
            sidebar_tag_filter: String::new(),
            sidebar_multi_mode: false,
            sidebar_selected: std::collections::HashSet::new(),
            sidebar_anchor: None,
            confirm_sidebar_batch_delete: None,
            confirm_kill_pid: None,
            library_search: String::new(),
            library_filter: 0,
            library_tag_filter: String::new(),
            library_sort: 0,
            show_model_dirs: false,
            library_batch_mode: false,
            library_selected: std::collections::HashSet::new(),
            batch_tag_buf: String::new(),
            confirm_batch_remove: None,
            confirm_prune_missing: None,
            dup_companions: Vec::new(),
            leftover_files: Vec::new(),
            health_issues: Vec::new(),
            show_health_panel: false,
            import_scan_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            import_scan_found: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            show_hub_download: false,
            hub_input: String::new(),
            hub_source: model_hub::HubSource::HuggingFace,
            hub_hf_mirror: false,
            hub_fetch_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            hub_repo_label: String::new(),
            hub_repo_id: String::new(),
            hub_file_filter: String::new(),
            hub_repo_files: Vec::new(),
            hub_selected_model: String::new(),
            hub_selected_vision: String::new(),
            hub_download_dir,
            hub_dl_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            hub_dl_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            hub_dl_progress: std::sync::Arc::new(std::sync::Mutex::new(
                model_hub::HubDownloadProgress::default(),
            )),
            tray: tray::TrayHandle::start(cc.egui_ctx.clone()),
            tray_force_quit: false,
            telemetry_history: crate::ui::panels::telemetry_chart::TelemetryHistory::default(),
            last_telemetry_at: std::time::Instant::now() - std::time::Duration::from_secs(5),
            ab_bench_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ab_bench_status: std::sync::Arc::new(std::sync::Mutex::new(String::new())),
            router: router::RouterHandle::new(),
            router_port_buf,
            router_idle_buf,
            router_strata_synced: false,
            edit_script_port_key: None,
            edit_script_port: String::new(),
            editing: None,
            editing_buf: String::new(),
            edit_focus: false,
            last_click: None,
            m_edit: model_store::ModelParams::default(),
            quick_chat_prompt: i18n::t("你好，请用一句话介绍一下你自己。").to_string(),
            quick_chat_pending_prompt: String::new(),
            quick_chat_history: (String::new(), Vec::new()),
            quick_chat_image: None,
            quick_chat_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            quick_chat_max_tokens: 1024,
            quick_chat_result: None,
            github_token_buf,
            hf_token_buf,
            preset_name_buf: String::new(),
            llama_ver: None,
            llama_versions: std::sync::Arc::new(std::sync::Mutex::new(None)),
            llama_versions_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            confirm_del_llama_ver: None,
            sd_ver: None,
            comfy_ver: None,
            strata_slot: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            engine_job,
            engine_applied,
            engine_poll_at: std::time::Instant::now(),
            app_update: None,
            app_update_checked: false,
            app_update_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            update_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            update_ready: None,
            update_error: None,
            update_warn: None,
        }
    }

    /// GPU 状态探测也放后台：nvidia-smi 冷启动几十到几百毫秒，
    /// 主线程每 3 秒跑一次，界面会周期性卡顿。
    fn spawn_status_probe(&self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.status_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let cell = self.status_cache.clone();
        let busy = self.status_busy.clone();
        let dirty = self.probe_dirty.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let s = SystemStatus::probe();
            *cell.lock().unwrap_or_else(|e| e.into_inner()) = s;
            dirty.store(true, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    fn strata_probe_cooldown(&self) -> std::time::Duration {
        match self.strata_probe_fails.load(std::sync::atomic::Ordering::Relaxed) {
            0 if self.strata_monitor_open => std::time::Duration::from_millis(1500),
            0 => std::time::Duration::from_millis(2500),
            1 => std::time::Duration::from_secs(5),
            _ => std::time::Duration::from_secs(15),
        }
    }

    /// strata 的指标（预填/解码/上下文/槽位）直接通过本机 HTTP `GET /v1/telemetry` 拉取（零子进程），
    /// 放后台并带退避冷却，避免加载期或未就绪时频繁重试。
    /// 同步模型库快照与配置到内置 OpenAI 统一路由代理，并按开关启动/停止监听。
    pub(crate) fn sync_router(&mut self) {
        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
        let strata_bin = self.strata_bin_cached();
        self.router.sync_snapshot(
            self.model_store.models.clone(),
            self.model_store.presets.clone(),
            llama_dir,
            strata_bin,
            self.config.router_idle_unload_min,
            self.config.router_resident_models.clone(),
        );
        self.router.reconcile(
            self.config.router_enabled,
            &self.config.router_port,
            self.config.lan_share,
        );
    }

    /// 重置 Strata 监控探活与 SSE 流状态并递增代次，防止在途旧探针回写污染新目标缓存或退避计数。
    pub(crate) fn reset_strata_probe_state(&mut self, clear_cache: bool) {
        use std::sync::atomic::Ordering;
        self.strata_probe_gen.fetch_add(1, Ordering::SeqCst);
        self.strata_probe_at = None;
        self.strata_probe_fails.store(0, Ordering::Relaxed);
        self.strata_stream.stop();
        self.strata_monitor_history.clear();
        if clear_cache {
            *self.strata_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    fn spawn_strata_probe(&mut self, ctx: &egui::Context, s: &script::ModelScript) {
        use std::sync::atomic::Ordering;
        let skey = script::script_key(s);
        let cd = self.strata_probe_cooldown();
        let fresh = self.strata_probe_at.as_ref().is_some_and(|(k, t)| {
            k == &skey && t.elapsed() < cd
        });
        if fresh {
            return;
        }
        if self.strata_probe_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        if self.strata_probe_at.as_ref().is_some_and(|(k, _)| k != &skey) {
            self.strata_probe_gen.fetch_add(1, Ordering::SeqCst);
            self.strata_probe_fails.store(0, Ordering::Relaxed);
        }
        let gen_now = self.strata_probe_gen.load(Ordering::SeqCst);
        let gen_ref = self.strata_probe_gen.clone();
        self.strata_probe_at = Some((skey.clone(), std::time::Instant::now()));
        let cell = self.strata_cache.clone();
        let busy = self.strata_probe_busy.clone();
        let fails = self.strata_probe_fails.clone();
        let ctx = ctx.clone();
        let s = s.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let snap = script::strata_snapshot(&s);
            if gen_ref.load(Ordering::SeqCst) != gen_now {
                return;
            }
            if snap
                .as_ref()
                .is_some_and(|v| v.probe_status != script::StrataProbeStatus::AuthRequired)
            {
                fails.store(0, Ordering::Relaxed);
            } else {
                let _ = fails.fetch_add(1, Ordering::Relaxed);
            }
            let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
            match snap {
                Some(v) => *g = Some((skey, v)),
                None => {
                    if g.as_ref().is_some_and(|(k, _)| k == &skey) {
                        *g = None;
                    }
                }
            }
            ctx.request_repaint();
        });
    }

    /// 模型库直启 Strata 模型的实时监控探活（复用 strata_cache，带指数退避冷却）。
    pub(crate) fn spawn_strata_model_probe(
        &mut self,
        ctx: &egui::Context,
        m: &model_store::LlamaModel,
        port: &str,
    ) {
        use std::sync::atomic::Ordering;
        let mkey = format!("m:{}", m.name);
        let cd = self.strata_probe_cooldown();
        let fresh = self.strata_probe_at.as_ref().is_some_and(|(k, t)| {
            k == &mkey && t.elapsed() < cd
        });
        if fresh {
            return;
        }
        if self.strata_probe_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        if self.strata_probe_at.as_ref().is_some_and(|(k, _)| k != &mkey) {
            self.strata_probe_gen.fetch_add(1, Ordering::SeqCst);
            self.strata_probe_fails.store(0, Ordering::Relaxed);
        }
        let gen_now = self.strata_probe_gen.load(Ordering::SeqCst);
        let gen_ref = self.strata_probe_gen.clone();
        self.strata_probe_at = Some((mkey.clone(), std::time::Instant::now()));
        let cell = self.strata_cache.clone();
        let busy = self.strata_probe_busy.clone();
        let fails = self.strata_probe_fails.clone();
        let ctx = ctx.clone();
        let port_owned = port.trim().to_string();
        let preset = script::strata_model_preset(m);
        let no_api_key = m.params.no_api_key;
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let snap = script::strata_snapshot_by_preset(&port_owned, &mkey, &preset, no_api_key);
            if gen_ref.load(Ordering::SeqCst) != gen_now {
                return;
            }
            if snap
                .as_ref()
                .is_some_and(|v| v.probe_status != script::StrataProbeStatus::AuthRequired)
            {
                fails.store(0, Ordering::Relaxed);
            } else {
                let _ = fails.fetch_add(1, Ordering::Relaxed);
            }
            let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
            match snap {
                Some(v) => *g = Some((mkey, v)),
                None => {
                    if g.as_ref().is_some_and(|(k, _)| k == &mkey) {
                        *g = None;
                    }
                }
            }
            ctx.request_repaint();
        });
    }

    /// 后台探测 Strata 支持的架构清单，避免首次进入模型库在 UI 线程同步起 `strata --families`。
    pub(crate) fn strata_archs_cached(&self, ctx: &egui::Context) -> Option<Vec<String>> {
        if let Some(v) = self
            .strata_archs_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return Some(v.clone());
        }
        if !self
            .strata_archs_busy
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let cell = self.strata_archs_cache.clone();
            let busy = self.strata_archs_busy.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(busy);
                let archs = system::probe_strata_supported_archs_sync();
                *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(archs);
                ctx.request_repaint();
            });
        }
        None
    }

    /// 后台发起 OS 文件/目录选择器，弹窗期间不阻塞 UI 主线程。
    pub(crate) fn spawn_picker<F>(&mut self, ctx: &egui::Context, f: F)
    where
        F: FnOnce() -> BgUiResult + Send + 'static,
    {
        if self
            .picker_busy
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let busy = self.picker_busy.clone();
        let results = self.bg_ui_results.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let res = f();
            results.lock().unwrap_or_else(|e| e.into_inner()).push(res);
            ctx.request_repaint();
        });
    }

    /// 后台检查 ai-launcher 自身是否有新版本（启动静默检测或关于页手动触发）。
    pub(crate) fn spawn_app_update_check(&self, ctx: &egui::Context, manual: bool) -> bool {
        if self
            .app_update_busy
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return false;
        }
        let busy = self.app_update_busy.clone();
        let results = self.bg_ui_results.clone();
        let token = if self.config.github_token.trim().is_empty() {
            None
        } else {
            Some(self.config.github_token.clone())
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let info = system::check_app_latest(token.as_deref());
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::AppUpdate { info, manual });
            ctx.request_repaint();
        });
        true
    }

    /// 后台下载新版本资产到临时目录（自动或手动触发）。下载完成后
    /// `BgUiResult::UpdateDownload` 会回传，UI 由此开启「重启安装更新」。
    pub(crate) fn spawn_update_download(&mut self, ctx: &egui::Context, info: &system::AppUpdateInfo) -> bool {
        let Some(url) = info.asset_url.clone() else {
            return false;
        };
        if self.update_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        let version = info.latest.clone();
        let proxy = crate::engine::current_proxy();
        let proxy = if proxy.is_empty() { None } else { Some(proxy) };
        let tmp = update::temp_update_exe(&version);
        let expected_size = info.asset_size;
        let expected_digest = info.asset_digest.clone();
        let ctx = ctx.clone();
        let results = self.bg_ui_results.clone();
        let busy = self.update_busy.clone();
        self.update_error = None;
        self.update_warn = None;
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let res = update::download_asset(
                &url,
                &tmp,
                expected_size,
                expected_digest.as_deref(),
                proxy.as_deref(),
            );
            let (temp, error, warning) = match res {
                Ok((_bytes, hash_skipped)) => {
                    // 缺哈希工具跳过了 SHA-256：放行前提是大小+魔数已校验
                    // （download_asset 内保证），但仍需让用户知情
                    let warning = hash_skipped.then(|| {
                        crate::i18n::t(
                            "已下载新版本，但缺少哈希工具，未校验 SHA-256（已按文件大小与魔数兜底），请留意下载来源",
                        )
                        .to_string()
                    });
                    (Some(tmp), None, warning)
                }
                Err(e) => (None, Some(e), None),
            };
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::UpdateDownload {
                    version,
                    temp,
                    error,
                    warning,
                });
            ctx.request_repaint();
        });
        true
    }

    /// 后台发起短耗时 UI 操作（代理测试 / 防火墙 / IP 刷新 / Strata Token 读取）。
    pub(crate) fn spawn_bg_ui<F>(&mut self, ctx: &egui::Context, f: F) -> bool
    where
        F: FnOnce() -> BgUiResult + Send + 'static,
    {
        if self
            .bg_ui_busy
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return false;
        }
        let busy = self.bg_ui_busy.clone();
        let results = self.bg_ui_results.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let res = f();
            results.lock().unwrap_or_else(|e| e.into_inner()).push(res);
            ctx.request_repaint();
        });
        true
    }

    /// 后台线程抓取用量页 `/metrics`（1 秒节流，绝不阻塞 UI 主线程）。
    /// Strata 脚本或模型库直启 Strata 会自动携带 API Key 请求 `/metrics/prometheus`。
    pub(crate) fn spawn_usage_probe(
        &mut self,
        ctx: &egui::Context,
        port: &str,
        strata_target: Option<UsageStrata>,
    ) {
        use std::sync::atomic::Ordering;
        let port = script::normalize_port_token(port);
        let port = port.as_str();
        if port.is_empty() {
            return;
        }
        let cache_key = match &strata_target {
            Some(UsageStrata::Script(s)) => format!("strata:{}:{}", port, script::script_key(s)),
            Some(UsageStrata::ModelPreset { cache_id, .. }) => format!("strata:{}:{}", port, cache_id),
            None => port.to_string(),
        };
        let fresh = self.usage_at.as_ref().is_some_and(|(k, t)| {
            k == &cache_key && t.elapsed() < std::time::Duration::from_secs(1)
        });
        if fresh {
            return;
        }
        if self.usage_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        self.usage_at = Some((cache_key.clone(), std::time::Instant::now()));
        let cell = self.usage_cache.clone();
        let dirty = self.usage_dirty.clone();
        let busy = self.usage_busy.clone();
        let gen_now = self.usage_gen.load(Ordering::SeqCst);
        let gen_ref = self.usage_gen.clone();
        let ctx = ctx.clone();
        let port_owned = port.to_string();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let u = match strata_target {
                Some(UsageStrata::Script(ref s)) => script::usage_tick_strata(&port_owned, s),
                Some(UsageStrata::ModelPreset { ref cache_id, ref preset, no_api_key }) => {
                    script::usage_tick_strata_preset(&port_owned, cache_id, preset, no_api_key)
                }
                None => script::usage_tick(&port_owned),
            };
            if gen_ref.load(Ordering::SeqCst) == gen_now {
                *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some((cache_key, u));
                dirty.store(true, Ordering::SeqCst);
                ctx.request_repaint();
            }
        });
    }

    /// 后台线程抓取运行中 llama-server 的 `/metrics` 与 `/props`（2 秒节流，绝不阻塞 UI）。
    fn spawn_llama_stats_probe(&mut self, ctx: &egui::Context, port: &str) {
        use std::sync::atomic::Ordering;
        let port = script::normalize_port_token(port);
        let port = port.as_str();
        if port.is_empty() {
            return;
        }
        let fresh = self.llama_stats_at.as_ref().is_some_and(|(p, t)| {
            p == port && t.elapsed() < std::time::Duration::from_secs(2)
        });
        if fresh {
            return;
        }
        if self.llama_stats_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        self.llama_stats_at = Some((port.to_string(), std::time::Instant::now()));
        let cell = self.llama_stats_cache.clone();
        let busy = self.llama_stats_busy.clone();
        let ctx = ctx.clone();
        let port_owned = port.to_string();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let live = script::fetch_llama_runtime_stats(&port_owned);
            *cell.lock().unwrap_or_else(|e| e.into_inner()) = live.map(|st| (port_owned, st));
            ctx.request_repaint();
        });
    }

    /// 获取当前 llama 条目的运行时指标（预填速度 / 解码速度 / 草稿接受率 / KV 缓存）。
    /// 按日志代次（`log_gen`，仅在日志重读时变化）缓存解析结果，避免每帧重复解析或哈希整段日志；
    /// 运行中再用 `/metrics` + `/props` 补齐缺失项。
    pub(crate) fn llama_runtime_stats(
        &mut self,
        ctx: &egui::Context,
        port: &str,
        running: bool,
    ) -> script::RuntimeStats {
        if self.log_stats_cache.0 != self.log_gen {
            self.log_stats_cache = (self.log_gen, script::extract_stats(&self.log_cache));
        }
        let mut stats = self.log_stats_cache.1.clone();
        let norm_port = script::normalize_port_token(port);
        if running && !norm_port.is_empty() {
            self.spawn_llama_stats_probe(ctx, &norm_port);
            let g = self.llama_stats_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((cached_port, live)) = g.as_ref() {
                if cached_port == &norm_port {
                    stats.merge_fallback(live);
                }
            }
        }
        stats
    }

    /// 立即刷新当前选中条目的日志尾部与实际路径缓存（切换条目或手动点击刷新共用）。
    pub(crate) fn refresh_selected_log(&mut self) {
        self.log_file_sig = None;
        self.refresh_selected_log_inner(true);
    }

    /// 按需刷新日志：仅在日志页或当前选中项为运行中 llama 模型时检查文件元数据，
    /// 文件长度与修改时间未变时跳过读盘，减少后台轮询对 UI 线程的同步 IO。
    fn refresh_selected_log_if_needed(&mut self) {
        let need = self.tab == Tab::Log
            || self.selected_script().is_some_and(|s| {
                s.kind == ScriptKind::Llama && (s.running || s.loading)
            })
            || self.selected_model().is_some_and(|m| {
                let (r, l, _) = self.model_state(&m);
                (r || l) && script::resolve_engine(&m) != "strata"
            });
        if need {
            self.refresh_selected_log_inner(false);
        }
    }

    fn refresh_selected_log_inner(&mut self, force: bool) {
        let (actual_path, is_script) = if let Some(s) = self.selected_script() {
            (s.log_actual_path().display().to_string(), Some(true))
        } else if let Some(m) = self.selected_model() {
            (script::model_log_path_display(&m), Some(false))
        } else {
            if !self.log_cache.is_empty()
                || !self.log_actual_path_cache.is_empty()
                || self.log_file_sig.is_some()
            {
                self.log_cache.clear();
                self.log_actual_path_cache.clear();
                self.log_file_sig = None;
                self.log_gen = self.log_gen.wrapping_add(1);
            }
            return;
        };
        let new_sig = std::fs::metadata(&actual_path)
            .ok()
            .and_then(|meta| meta.modified().ok().map(|mt| (actual_path.clone(), meta.len(), mt)));
        if !force
            && self.log_file_sig == new_sig
            && (new_sig.is_some()
                || (self.log_actual_path_cache == actual_path && self.log_cache.is_empty()))
        {
            return;
        }
        if is_script == Some(true) {
            if let Some(s) = self.selected_script() {
                self.log_cache = script::read_log_tail(&s, 200);
            }
        } else if let Some(m) = self.selected_model() {
            self.log_cache = script::read_model_log_tail(&m, 200);
        }
        self.log_actual_path_cache = actual_path;
        self.log_file_sig = new_sig;
        // 日志缓存变了：递增代次，让 llama_runtime_stats 的解析缓存失效
        self.log_gen = self.log_gen.wrapping_add(1);
    }

    /// 局域网共享时按引擎类型分配端口（llama 8090 / Strata 8190 / 绘图 8091），没开共享返回 None。
    fn lan_port_for(&self, kind: script::ScriptKind) -> Option<String> {
        if !self.config.lan_share {
            return None;
        }
        let p = match kind {
            script::ScriptKind::Llama => &self.config.lan_port_chat,
            script::ScriptKind::Strata => &self.config.lan_port_strata,
            script::ScriptKind::Sd | script::ScriptKind::Diffusers => &self.config.lan_port_draw,
        };
        let p = p.trim();
        if p.is_empty() {
            None
        } else {
            Some(p.to_string())
        }
    }

    /// 立即把当前引擎路径与开关同步到 scripts/*-path.bat，供外部脚本及时读取。
    pub(crate) fn sync_path_env_files(&self) {
        let _ = script::write_path_env_files(&script::LaunchPaths {
            llama: self.config.llama_path.clone(),
            sd: self.config.sd_path.clone(),
            comfy: self.config.comfy_path.clone(),
            strata: self.config.strata_path.clone(),
            comfy_pure: self.config.comfy_pure,
            open_browser: self.config.open_browser,
        });
    }

    pub(crate) fn set_msg(&mut self, msg: impl Into<String>, err: bool) {
        self.message = msg.into();
        self.message_err = err;
    }

    pub(crate) fn save_config(&mut self) -> bool {
        if let Err(e) = self.config.save() {
            self.set_msg(crate::tf!("保存配置失败：{}", e), true);
            false
        } else {
            self.sync_router();
            true
        }
    }

    /// 判断自动保存是否应立即落盘：点击控件/失焦/回车立即存，键盘连续输入防抖 350ms 避免逐字刷盘。
    pub(crate) fn autosave_ready(&mut self, ctx: &egui::Context) -> bool {
        let typing = ctx.wants_keyboard_input();
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if !typing || enter {
            self.tune_autosave_at = None;
            return true;
        }
        let now = std::time::Instant::now();
        let since = *self.tune_autosave_at.get_or_insert(now);
        let wait = std::time::Duration::from_millis(350);
        if now.duration_since(since) >= wait {
            self.tune_autosave_at = None;
            true
        } else {
            ctx.request_repaint_after(wait.saturating_sub(now.duration_since(since)));
            false
        }
    }

    pub(crate) fn tune_autosave_retry_ready(&mut self, ctx: &egui::Context) -> bool {
        let Some(retry_at) = self.tune_autosave_retry_at else {
            return true;
        };
        let now = std::time::Instant::now();
        if now < retry_at {
            ctx.request_repaint_after(retry_at.duration_since(now));
            false
        } else {
            self.tune_autosave_retry_at = None;
            true
        }
    }

    pub(crate) fn schedule_tune_autosave_retry(&mut self, ctx: &egui::Context) {
        let delay = std::time::Duration::from_secs(2);
        self.tune_autosave_retry_at = Some(std::time::Instant::now() + delay);
        ctx.request_repaint_after(delay);
    }

    pub(crate) fn clear_tune_autosave_retry(&mut self) {
        self.tune_autosave_retry_at = None;
    }

    pub(crate) fn save_models(&mut self) -> bool {
        self.model_store.sync_all_active_profiles();
        if let Err(e) = self.model_store.save() {
            self.set_msg(crate::tf!("保存失败：{}", e), true);
            false
        } else {
            self.sync_router();
            true
        }
    }

    /// 取当前进程快照：`Arc<str>` 克隆只是引用计数 +1。
    /// UI 每帧都要用它判断运行状态，原来 `String` 克隆是几百 KB 的整串拷贝。
    pub(crate) fn procs_now(&self) -> std::sync::Arc<str> {
        self.procs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 读取 `refresh_state()` 预计算的模型库条目状态 `(running, loading, effective_port)`，
    /// 避免 UI 每帧遍历整份进程快照。
    pub(crate) fn model_state(&self, m: &LlamaModel) -> (bool, bool, String) {
        if let Some(st) = self.model_states.get(&m.name) {
            return st.clone();
        }
        let norm = script::normalize_port_token(&m.port);
        let port = if norm.is_empty() {
            script::model_default_port(m).to_string()
        } else {
            norm
        };
        (false, false, port)
    }

    /// 显式操作（导入/删除/改名/改分类等）后的即时同步刷新：递增 scan_epoch 废掉在途旧扫描，
    /// 同步重扫 scripts/ 并清理 .lan/ 孤儿副本，再刷新运行状态。
    fn refresh(&mut self) {
        self.detail_strata_cfg_key = None;
        self.scan_epoch = self.scan_epoch.wrapping_add(1);
        self.scan_dirty
            .store(false, std::sync::atomic::Ordering::SeqCst);
        *self.scan_pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.scripts = script::scan_scripts();
        script::cleanup_stale_lan_copies(&self.scripts);
        self.refresh_state();
    }

    /// 后台探活/扫描完成后的轻量刷新：不触发 UI 线程同步扫盘，也不递增 scan_epoch；
    /// 仅在后台扫描完成且 epoch 匹配时采纳新脚本列表。
    pub(crate) fn refresh_from_bg(&mut self, accept_scan: bool) {
        if accept_scan {
            let pending = self
                .scan_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some((_, fresh)) = pending.filter(|(epoch, _)| *epoch == self.scan_epoch) {
                self.scripts = fresh;
            }
        }
        self.refresh_state();
    }

    fn refresh_state(&mut self) {
        // 用后台线程写入的缓存（spawn_proc_probe），读锁只做一次 Arc 克隆（不吞锁中毒）
        let procs = self.procs_now();
        let launching = self.launching.clone();
        for s in self.scripts.iter_mut() {
            let skey = script::script_key(s);
            if let Some(lp) = script::port_override_for(&skey) {
                if script::port_listening(&lp) {
                    s.port = lp;
                } else if script::port_listening(&s.port) {
                    script::clear_port_override(&skey);
                }
            }
            let (running, loading) = script::run_state(s, &procs, &launching);
            s.running = running;
            s.loading = loading;
        }
        // 清理失效的端口覆盖：端口都没监听、也没在启动中，这条记录已无意义。
        // 不清的话，过期端口会一直跟着脚本显示，且可能被后续占用该端口的脚本继承。
        for s in self.scripts.iter_mut() {
            let skey = script::script_key(s);
            let Some(lp) = script::port_override_for(&skey) else {
                continue;
            };
            if !script::port_listening(&lp)
                && !script::port_listening(&s.port)
                && !s.loading
                && !launching.contains(&skey)
            {
                script::clear_port_override(&skey);
                script::clear_port_api_key(&lp);
                s.port = script::configured_port(s);
            }
        }
        // 模型库直启的模型不在 self.scripts 里：单独统计运行/加载中的数量，供 update()
        // 的空闲降频判定。否则「只跑直启模型」会被误判为空闲而降到 10 秒轮询，
        // 显存/温度卡片与崩溃检测都会慢一个数量级（runbar 却仍显示运行中）。
        let prev_model_states = std::mem::take(&mut self.model_states);
        let mut active_models = 0usize;
        for m in &self.model_store.models {
            let mkey = format!("m:{}", m.name);
            let running = script::model_running(m, &procs);
            let loading = !running && script::model_loading(m, &procs);
            if let Some(lp) = script::port_override_for(&mkey) {
                if !running && !loading && !script::port_listening(&lp) {
                    script::clear_port_override(&mkey);
                    script::clear_port_api_key(&lp);
                }
            }
            let port = script::port_override_for(&mkey)
                .map(|p| script::normalize_port_token(&p))
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| {
                    let norm = script::normalize_port_token(&m.port);
                    if norm.is_empty() {
                        script::model_default_port(m).to_string()
                    } else {
                        norm
                    }
                });
            if running || loading {
                active_models += 1;
            }
            self.model_states
                .insert(m.name.clone(), (running, loading, port));
        }
        self.active_models = active_models;
        // 同端口只让一个脚本算「运行中」或「加载中」：预计算排序键，避免比较器内反复查 PID 与克隆字符串
        let mut active_ports: std::collections::HashSet<String> = std::collections::HashSet::new();
        {
            let mut keyed: Vec<(usize, (bool, bool, bool, String))> = self
                .scripts
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let k = script::script_key(s);
                    let is_last = self.last_launch.as_ref().is_some_and(|(kk, _)| kk == &k);
                    let s_port = script::normalize_port_token(&s.port);
                    let primary = launching.contains(&k)
                        || script::launch_pid_alive(&k)
                        || (!s_port.is_empty()
                            && script::port_override_for(&k)
                                .is_some_and(|p| script::normalize_port_token(&p) == s_port));
                    (i, (!is_last, !primary, s.model_files.is_empty(), s.num.clone()))
                })
                .collect();
            keyed.sort_by(|a, b| a.1.cmp(&b.1));
            for &(i, _) in &keyed {
                if !self.scripts[i].running {
                    continue;
                }
                let port = script::normalize_port_token(&self.scripts[i].port);
                if !port.is_empty() && active_ports.contains(&port) {
                    self.scripts[i].running = false;
                    self.scripts[i].loading = false;
                } else if !port.is_empty() {
                    active_ports.insert(port);
                }
            }
            for &(i, _) in &keyed {
                if !self.scripts[i].loading {
                    continue;
                }
                let port = script::normalize_port_token(&self.scripts[i].port);
                if !port.is_empty() && !active_ports.insert(port) {
                    self.scripts[i].loading = false;
                }
            }
            for (running, loading, port) in self.model_states.values() {
                if *running || *loading {
                    let p = script::normalize_port_token(port);
                    if !p.is_empty() {
                        active_ports.insert(p);
                    }
                }
            }
            // 直启模型从运行/加载态退出且该端口已无其他活跃实例时，清理端口级 API Key 缓存（覆盖默认端口无 port_override 的情况）
            for (name, (prev_r, prev_l, prev_port)) in prev_model_states {
                if !(prev_r || prev_l) {
                    continue;
                }
                let still_active = self
                    .model_states
                    .get(&name)
                    .is_some_and(|(r, l, _)| *r || *l);
                let p = script::normalize_port_token(&prev_port);
                if !still_active && !p.is_empty() && !active_ports.contains(&p) {
                    script::clear_port_api_key(&p);
                }
            }
        }
        // 运行中 → 已停止：把顶部那条「已启动」的绿字换掉
        {
            let mut stopped: Option<(String, String)> = None;
            let mut running_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
            for s in &self.scripts {
                let key = script::script_key(s);
                if s.running {
                    self.was_running.insert(key.clone());
                    running_keys.insert(key);
                } else if self.was_running.remove(&key) {
                    let p = script::normalize_port_token(&s.port);
                    if !p.is_empty() && !active_ports.contains(&p) {
                        script::clear_port_api_key(&p);
                    }
                    if stopped.is_none() {
                        let no = format!("{}{}", script::no_prefix(s.kind), s.num);
                        stopped = Some((key, no));
                    }
                }
            }
            if let Some((skey, no)) = stopped {
                let reason = self
                    .scripts
                    .iter()
                    .find(|s| script::script_key(s) == skey)
                    .and_then(script::log_tail_reason);
                match reason {
                    Some(r) => self.set_msg(crate::tf!("{} 号意外退出：{}", no, r), true),
                    None => self.set_msg(crate::tf!("{} 号已停止", no), false),
                }
            }
            // O(n) 清理已跑起来的 launching 记录
            self.launching.retain(|k| !running_keys.contains(k));
        }
        // GPU 状态由后台线程写入（不吞锁中毒）
        self.status = self.status_cache.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // 左侧列表的轻量快照：一次算好，之后每帧只克隆这个（不含 model_files）
        self.scripts_view = self.scripts.iter().map(script::ScriptView::of).collect();
        // 按需增量更新日志缓存（非日志页且未运行时不反复同步读盘）
        self.refresh_selected_log_if_needed();
    }

    /// 在后台线程刷新进程列表。
    fn spawn_proc_probe(&self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.procs_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let cell = self.procs.clone();
        let busy = self.procs_busy.clone();
        let dirty = self.probe_dirty.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let procs: std::sync::Arc<str> = system::all_processes().into();
            *cell.lock().unwrap_or_else(|e| e.into_inner()) = procs;
            dirty.store(true, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    /// 后台扫描 scripts 目录；完成后放入 scan_pending 并置 scan_dirty。
    /// 同一时刻最多一轮：扫描进行中则直接返回。
    fn spawn_scan(&self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.scan_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let epoch = self.scan_epoch;
        let cell = self.scan_pending.clone();
        let busy = self.scan_busy.clone();
        let dirty = self.scan_dirty.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let list = script::scan_scripts();
            script::cleanup_stale_lan_copies(&list);
            *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some((epoch, list));
            dirty.store(true, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    fn selected_script(&self) -> Option<ModelScript> {
        match &self.selected {
            Some(SelectedItem::Script(path)) => {
                self.scripts.iter().find(|s| &s.path == path).cloned()
            }
            _ => None,
        }
    }

    fn selected_model(&self) -> Option<LlamaModel> {
        match &self.selected {
            Some(SelectedItem::Model(name)) => {
                self.model_store.models.iter().find(|m| m.name == *name).cloned()
            }
            _ => None,
        }
    }

    /// 读子进程输出。进度类程序用 `\r` 覆盖同一行、不跟 `\n`，
    /// 只按 `\n` 切分会一行都拿不到（调参跑完输出区全空就是这么来的）；
    /// 所以 `\r` 也当换行，连续相同的行只留一条，并限制总长度。
    fn pump_output<R: std::io::Read>(mut r: R, out: std::sync::Arc<std::sync::Mutex<String>>) {
        let mut buf = [0u8; 8192];
        let mut line_bytes: Vec<u8> = Vec::new();
        loop {
            let n = match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            for &b in &buf[..n] {
                if b == b'\n' || b == b'\r' {
                    let mut s = String::from_utf8_lossy(&line_bytes).into_owned();
                    line_bytes.clear();
                    Self::commit_line(&out, &mut s);
                } else {
                    line_bytes.push(b);
                    if line_bytes.len() > 65_536 {
                        let mut s = String::from_utf8_lossy(&line_bytes).into_owned();
                        line_bytes.clear();
                        Self::commit_line(&out, &mut s);
                    }
                }
            }
        }
        if !line_bytes.is_empty() {
            let mut s = String::from_utf8_lossy(&line_bytes).into_owned();
            Self::commit_line(&out, &mut s);
        }
    }

    fn commit_line(out: &std::sync::Arc<std::sync::Mutex<String>>, cur: &mut String) {
        let line = cur.trim_end().to_string();
        cur.clear();
        if line.trim().is_empty() {
            return;
        }
        let mut g = out.lock().unwrap_or_else(|e| e.into_inner());
        let last = g.rsplit('\n').find(|s| !s.is_empty()).unwrap_or("");
        if last.trim() != line.trim() {
            g.push_str(&line);
            g.push('\n');
        }
        if g.len() > 60_000 {
            let mut cut = g.len() - 40_000;
            // 必须对齐 UTF-8 字符边界，否则含中文日志切片会直接 panic
            while cut < g.len() && !g.is_char_boundary(cut) {
                cut += 1;
            }
            if let Some(pos) = g[cut..].find('\n') {
                *g = g[cut + pos + 1..].to_string();
            } else {
                *g = g[cut..].to_string();
            }
        }
    }

    /// 后台探测一次 Strata 安装位置（不能同步跑：要起子进程找 strata.cmd）。
    ///
    /// 设置页首次进入和 Strata 调参页都会调用；已经探测过就直接跳过。
    fn ensure_strata_probe(&self, ctx: &egui::Context) {
        if self
            .strata_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
        {
            return;
        }
        if self.strata_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let slot = self.strata_slot.clone();
        let busy = self.strata_busy.clone();
        let hint = if self.config.strata_path.is_empty() {
            None
        } else {
            Some(self.config.strata_path.clone())
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let info = system::StrataInfo::probe_with_hint(hint.as_deref());
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(info);
            ctx.request_repaint();
        });
    }

    /// 启动一键优化（后台线程先停模型再跑 bench，用 BusyGuard + Option<Option<...>> 防失败/panic 卡死）。
    fn start_bench(&mut self, ctx: &egui::Context, s: ModelScript) {
        use std::sync::atomic::Ordering;
        use std::sync::{Arc, Mutex};
        if self.engine_action_busy()
            || self.tune_busy.load(Ordering::SeqCst)
            || self.strata_tune_busy.load(Ordering::SeqCst)
        {
            self.bench_msg = i18n::t("正在启动、切换、调优或测速中，请稍候").to_string();
            return;
        }
        if self.bench_busy.swap(true, Ordering::SeqCst) {
            self.bench_msg = i18n::t("基准测试已在运行中").to_string();
            return;
        }
        self.router.clear_all();
        self.bench_running = true;
        self.bench_msg = i18n::t("正在跑基准测试（先停模型释放显存，约需 1~3 分钟）…").to_string();
        self.bench_results = None;

        let skey = script::script_key(&s);
        let all = self.scripts.clone();
        // 先把将被基准测试主动停掉的脚本移出运行态跟踪，避免后台停机后误报「意外退出」
        for other in &all {
            if other.running || other.loading {
                let k = script::script_key(other);
                self.was_running.remove(&k);
                self.launching.remove(&k);
            }
        }
        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
        let handle = Arc::new(Mutex::new(None));
        let h2 = handle.clone();
        let busy = self.bench_busy.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            // 在后台线程停掉当前运行的脚本和直启模型（释放显存，避免 bench OOM 且不卡 UI）
            for other in &all {
                if other.running || other.loading {
                    let _ = script::stop_script(other);
                }
            }
            script::kill_owned_model_pids();
            std::thread::sleep(std::time::Duration::from_secs(3));
            let res = script::bench_optimize(&s, &llama_dir).map(|pts| (skey, pts));
            *h2.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
            ctx.request_repaint();
        });
        self.bench_handle = Some(handle);
    }

    /// 轮询 bench 结果（在 update 里调用）。
    fn poll_bench(&mut self) {
        use std::sync::atomic::Ordering;
        if let Some(handle) = self.bench_handle.take() {
            let polled = handle.lock().map(|mut guard| guard.take()).map_err(|_| ());
            match polled {
                Ok(Some(Some((skey, res)))) => {
                    self.bench_results = Some((skey, res));
                    self.bench_running = false;
                    self.bench_msg = i18n::t("基准测试完成").to_string();
                }
                Ok(Some(None)) => {
                    self.bench_running = false;
                    self.bench_msg = i18n::t("基准测试失败（未测出有效结果）").to_string();
                }
                Ok(None) => {
                    if self.bench_busy.load(Ordering::SeqCst) {
                        self.bench_handle = Some(handle);
                    } else {
                        self.bench_running = false;
                        self.bench_msg = i18n::t("基准测试异常中断").to_string();
                    }
                }
                Err(()) => {
                    self.bench_running = false;
                    self.bench_msg = i18n::t("基准测试异常中断").to_string();
                }
            }
        }
    }

    /// 统一启动模型库后台自动调优（防重复触发，带 BusyGuard 与失败回传）。
    pub(crate) fn spawn_auto_tune(
        &mut self,
        ctx: &egui::Context,
        llama_dir: String,
        model_path: String,
        name: String,
    ) -> bool {
        use std::sync::atomic::Ordering;
        use std::sync::{Arc, Mutex};
        if self.engine_action_busy()
            || self.strata_tune_busy.load(Ordering::SeqCst)
            || self.bench_busy.load(Ordering::SeqCst)
            || self.bench_running
        {
            self.set_msg(i18n::t("正在启动、切换、调优或测速中，请稍候"), false);
            return false;
        }
        if self.tune_busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("已有调优任务在运行，请稍候"), false);
            return false;
        }
        let handle = Arc::new(Mutex::new(None));
        let h2 = handle.clone();
        let busy = self.tune_busy.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let res = script::auto_tune_model(&llama_dir, &model_path);
            *h2.lock().unwrap_or_else(|e| e.into_inner()) = Some(res.map(|p| (name, p)));
            ctx.request_repaint();
        });
        self.tune_result_handle = Some(handle);
        true
    }

    /// 轮询模型库调优结果。
    fn poll_tune_result(&mut self) {
        use std::sync::atomic::Ordering;
        if let Some(handle) = self.tune_result_handle.take() {
            let polled = handle.lock().map(|mut guard| guard.take()).map_err(|_| ());
            match polled {
                Ok(Some(Some((name, params)))) => {
                    // 把调优参数写回模型库（只更新调优测出的 6 项，完整保留用户配好的 KV/MoE/fit/API Key/开关与额外参数）
                    let prefix = format!("m:{}|", name);
                    let exact = format!("m:{}", name);
                    let editing_this = self
                        .edit_key
                        .as_deref()
                        .is_some_and(|k| k == exact || k.starts_with(&prefix));
                    if self.model_store.models.iter().any(|m| m.name == name) {
                        let prev_models = self.model_store.models.clone();
                        let prev_m_edit = self.m_edit.clone();
                        let prev_edit_key = self.edit_key.clone();
                        if let Some(m) = self.model_store.models.iter_mut().find(|m| m.name == name) {
                            // 调优值另存一份：之后你自己改参数时，界面要能标出「和调优值不一样」
                            m.tuned = params.clone();
                            m.params.ctx = params.ctx;
                            m.params.ngl = params.ngl;
                            m.params.fa = params.fa;
                            m.params.threads = params.threads;
                            m.params.batch = params.batch;
                            m.params.parallel = params.parallel;
                            if params.jinja {
                                m.params.jinja = true;
                            }
                            if editing_this {
                                self.m_edit = m.params.clone();
                                self.edit_key = None;
                            }
                        }
                        self.model_store.sync_all_active_profiles();
                        let save_res = self.model_store.save();
                        if let Err(e) = save_res {
                            self.model_store.models = prev_models;
                            self.m_edit = prev_m_edit;
                            self.edit_key = prev_edit_key;
                            self.set_msg(crate::tf!("{} 调优完成，但保存失败：{}", name, e), true);
                        } else {
                            self.sync_router();
                            self.set_msg(crate::tf!("{} 调优完成，参数已保存", name), false);
                        }
                    }
                }
                Ok(Some(None)) => {
                    self.set_msg(i18n::t("调优失败（可能找不到 llama-bench 或模型加载出错）"), true);
                }
                Ok(None) => {
                    if self.tune_busy.load(Ordering::SeqCst) {
                        self.tune_result_handle = Some(handle);
                    } else {
                        self.set_msg(i18n::t("调优线程异常中断"), true);
                    }
                }
                Err(()) => {
                    self.set_msg(i18n::t("调优线程异常中断"), true);
                }
            }
        }
    }

    /// 后台启动模型库模型（llama.cpp / Strata 直启，不阻塞 UI 线程）。
    pub(crate) fn spawn_model_start(
        &mut self,
        ctx: &egui::Context,
        llama_dir: String,
        m: model_store::LlamaModel,
    ) {
        use std::sync::atomic::Ordering;
        // 启动前先快速校验模型文件与全部分片仍在磁盘上，避免文件已移动/缺片时先停掉正在运行的其它模型
        let mpath = std::path::Path::new(&m.path);
        if !mpath.is_file() {
            invalidate_model_file_status_cache(&m.path);
            self.set_msg(
                crate::tf!("启动失败：模型文件不存在（{}），请点击「重新定位」更新路径", m.path),
                true,
            );
            return;
        }
        if let Some(st) = check_gguf_shards(mpath) {
            let shard_covered = st.missing.len() == 1 && model_has_external_shard(&m);
            if !st.missing.is_empty() && !shard_covered {
                invalidate_model_file_status_cache(&m.path);
                self.set_msg(
                    crate::tf!(
                        "启动失败：分片模型不完整（{}/{}），缺少分片：{}",
                        st.present,
                        st.total,
                        format_missing_shards(&st.missing)
                    ),
                    true,
                );
                return;
            }
        }
        let eng = script::resolve_engine(&m);
        // 启动前预检已配置的视觉与伴随权重文件是否存在，避免先停掉其它健康运行中的模型后再报错退出
        let mm_path = m.mmproj.trim();
        if !mm_path.is_empty()
            && !m.params.vision.trim().eq_ignore_ascii_case("off")
            && !std::path::Path::new(mm_path).is_file()
        {
            invalidate_file_exists_cache(mm_path);
            self.set_msg(
                crate::tf!("启动失败：视觉文件不存在（{}），请在详情页更换或清除", mm_path),
                true,
            );
            return;
        }
        if eng != "strata" {
            let sh = m.params.shard.trim();
            if !sh.is_empty() && !std::path::Path::new(sh).is_file() {
                invalidate_file_exists_cache(sh);
                self.set_msg(
                    crate::tf!("启动失败：伴随分片 (--shard) 不存在（{}），请在详情页更新或清除", sh),
                    true,
                );
                return;
            }
        } else {
            let sb_cached = self.strata_bin_cached();
            let ple = m.params.ple_gguf.trim();
            let has_installed_cfg = !ple.is_empty()
                && script::resolve_installed_strata_config_for_model(&m.path, &sb_cached).is_some();
            if should_preflight_strata_ple(has_installed_cfg, ple)
                && !script::can_fallback_strata_to_llama(&m, &sb_cached, &llama_dir)
                && !std::path::Path::new(ple).is_file()
            {
                invalidate_file_exists_cache(ple);
                self.set_msg(
                    crate::tf!("启动失败：共享 PLE 文件不存在（{}），请在详情页更新或清除", ple),
                    true,
                );
                return;
            }
        }
        if self.ab_bench_busy.load(Ordering::SeqCst)
            || self.tune_busy.load(Ordering::SeqCst)
            || self.strata_tune_busy.load(Ordering::SeqCst)
            || self.bench_busy.load(Ordering::SeqCst)
            || self.bench_running
            || self.switch_busy.swap(true, Ordering::SeqCst)
        {
            self.set_msg(i18n::t("正在启动、切换、调优或测速中，请稍候"), false);
            return;
        }
        let residents = self.config.router_resident_models.clone();
        let is_resident = residents
            .iter()
            .any(|r| r.eq_ignore_ascii_case(&m.name));
        if !is_resident {
            self.router.clear_active();
        } else {
            self.router.clear_resident(&m.name);
        }
        *self
            .llama_stats_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        self.last_launch = None;
        // 记录最近使用时间与最新文件体积，供「最近使用 / 文件大小」排序
        let now_ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let total_sz = total_model_file_size(mpath);
        let fsz = if total_sz > 0 { total_sz } else { m.file_size };
        if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
            entry.last_used = now_ts;
            if fsz > 0 {
                entry.file_size = fsz;
            }
            let _ = self.model_store.save();
        }
        let mut sb = if eng == "strata" {
            self.strata_bin_cached()
        } else {
            String::new()
        };
        let strata_hint = if self.config.strata_path.trim().is_empty() {
            None
        } else {
            Some(self.config.strata_path.clone())
        };
        let strata_slot = self.strata_slot.clone();
        let all_scripts = self.scripts.clone();
        let model_kind = if eng == "strata" {
            script::ScriptKind::Strata
        } else {
            script::ScriptKind::Llama
        };
        let lan_port = self.lan_port_for(model_kind);
        let llama_lan_port = self.lan_port_for(script::ScriptKind::Llama);
        let busy = self.switch_busy.clone();
        let slot = self.switch_result.clone();
        let ctx2 = ctx.clone();
        let start_note = if eng != "strata"
            && m.params.ngl.trim().is_empty()
            && crate::ui::library::parse_total_vram_gb(&self.status.vram).is_some()
        {
            crate::tf!("正在启动模型 {}（提示：-ngl 留空可能退回纯 CPU）…", m.name)
        } else {
            crate::tf!("正在启动模型 {}…", m.name)
        };
        self.set_msg(start_note, false);
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            // 同组互斥：启动非路由常驻的主模型前，先停掉正在运行或加载中的对话类脚本，避免双模型占显存 OOM；
            // 若该模型本身配置为路由常驻小模型，则保留现有主模型与脚本并存。
            let mut stopped_keys: Vec<String> = Vec::new();
            if !is_resident {
                for other in &all_scripts {
                    if (other.running || other.loading) && script::kind_group(other.kind) == 0 {
                        let _ = script::stop_script(other);
                        stopped_keys.push(script::script_key(other));
                    }
                }
                if !stopped_keys.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                }
            }
            let res = if eng == "strata" {
                // 首次直启 Strata 时可能还没打开过设置/调参页，后台按需探测一次并回填缓存
                if sb.is_empty() {
                    let info = system::StrataInfo::probe_with_hint(strata_hint.as_deref());
                    sb = info.bin.clone();
                    *strata_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(info);
                }
                if script::can_fallback_strata_to_llama(&m, &sb, &llama_dir) {
                    let fb = m.prepare_llama_fallback_clone();
                    let r = if is_resident {
                        script::start_llama_direct_resident(
                            &llama_dir,
                            &fb,
                            llama_lan_port.as_deref(),
                        )
                    } else {
                        script::start_llama_direct_keeping(
                            &llama_dir,
                            &fb,
                            llama_lan_port.as_deref(),
                            &residents,
                        )
                    };
                    r.map(|msg| crate::tf!("Strata 引擎不可用，已自动回落到 llama.cpp：{}", msg))
                } else if is_resident {
                    script::start_strata_direct_resident(&sb, &m, lan_port.as_deref(), false)
                } else {
                    script::start_strata_direct_with_override(
                        &sb,
                        &m,
                        lan_port.as_deref(),
                        &residents,
                        false,
                    )
                }
            } else if is_resident {
                script::start_llama_direct_resident(&llama_dir, &m, lan_port.as_deref())
            } else {
                script::start_llama_direct_keeping(
                    &llama_dir,
                    &m,
                    lan_port.as_deref(),
                    &residents,
                )
            };
            let failed = res.is_err();
            let msg = res.unwrap_or_else(|e| e);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(BgActionResult::Message {
                stopped: stopped_keys,
                msg,
                failed,
            });
            ctx2.request_repaint();
        });
    }

    /// 当前是否有引擎启停、切换或双引擎对比任务在执行。
    pub(crate) fn engine_action_busy(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.switch_busy.load(Ordering::SeqCst) || self.ab_bench_busy.load(Ordering::SeqCst)
    }

    /// 后台停止模型库模型（不阻塞 UI 线程）。
    pub(crate) fn spawn_model_stop(&mut self, ctx: &egui::Context, m: model_store::LlamaModel) {
        use std::sync::atomic::Ordering;
        if self.ab_bench_busy.load(Ordering::SeqCst)
            || self.switch_busy.swap(true, Ordering::SeqCst)
        {
            self.set_msg(i18n::t("正在启动、切换或双引擎对比中，请稍候"), false);
            return;
        }
        let is_resident = self
            .config
            .router_resident_models
            .iter()
            .any(|r| r.eq_ignore_ascii_case(&m.name));
        if !is_resident {
            self.router.clear_active();
        } else {
            self.router.clear_resident(&m.name);
        }
        *self
            .llama_stats_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        self.last_launch = None;
        let busy = self.switch_busy.clone();
        let slot = self.switch_result.clone();
        let ctx2 = ctx.clone();
        self.set_msg(crate::tf!("正在停止模型 {}…", m.name), false);
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let msg = script::stop_llama_direct(&m);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(BgActionResult::Message {
                stopped: Vec::new(),
                msg,
                failed: false,
            });
            ctx2.request_repaint();
        });
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.strata_stream.stop();
        self.router.stop();
        // 关窗口时只收掉由本启动器拉起的脚本与模型进程树，并统一施加 ~5 秒总预算避免退出卡死。
        let active: Vec<ModelScript> = self
            .scripts
            .iter()
            .filter(|s| s.running || s.loading)
            .cloned()
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for s in &active {
                let _ = script::stop_script(s);
            }
            script::kill_all_owned_pids();
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
        script::flush_usage();
    }
}

fn should_preflight_strata_ple(has_installed_cfg: bool, ple_path: &str) -> bool {
    !has_installed_cfg && !ple_path.trim().is_empty()
}

#[cfg(test)]
mod main_tests {
    use super::{should_preflight_strata_ple, App};

    #[test]
    fn test_strata_ple_preflight_only_applies_to_cli_launch() {
        assert!(should_preflight_strata_ple(false, "/missing/ple.gguf"));
        assert!(!should_preflight_strata_ple(true, "/missing/ple.gguf"));
        assert!(!should_preflight_strata_ple(false, "  "));
    }

    #[test]
    fn test_commit_line_utf8_truncation_no_panic() {
        let out = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        // 连续写入超过 60KB 的中文日志，触发截断逻辑，验证不会因字节边界 panic
        for i in 0..1600 {
            let mut line = format!("第 {:04} 轮调参：正在测量显存带宽与解码速度，参数测试中……", i);
            App::commit_line(&out, &mut line);
        }
        let text = out.lock().unwrap_or_else(|e| e.into_inner());
        assert!(text.len() <= 60_000, "截断后长度应不超过 60KB，实际 {}", text.len());
        assert!(text.contains("第 1599 轮调参"), "应保留最新输出");
    }

    #[test]
    fn test_normalize_port_token_strips_leading_zeros_and_whitespace() {
        assert_eq!(crate::script::normalize_port_token(" 08092 "), "8092");
        assert_eq!(crate::script::normalize_port_token("00080"), "80");
        assert_eq!(crate::script::normalize_port_token("0"), "0");
        assert_eq!(crate::script::normalize_port_token("99999"), "99999");
        assert_eq!(crate::script::normalize_port_token("   "), "");
    }
}

