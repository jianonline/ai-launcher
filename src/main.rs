//! 本地模型启动器（Rust 版）
//!
//! 扫描 scripts/ 目录里的模型脚本，点一下启动/切换模型。
//! 功能对齐原 Python 版：分组、启动/停止（互斥）、实时状态（显存/温度/GPU）、一键组合。

// release 构建隐藏多余的控制台窗口（调试构建保留，便于看日志）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod engine;
mod i18n;
mod model_store;
mod proc;
mod script;
mod system;
mod theme;
mod wrap;

use eframe::egui;
use config::Config;
use model_store::{LlamaModel, ModelStore};
use script::{BenchPoint, ModelScript, ScriptKind, TuneParams};
use system::SystemStatus;

/// 单实例锁：第二个 GUI 实例拿不到锁就静默退出（防多开打架）。
fn acquire_instance_lock() -> Option<std::fs::File> {
    let path = std::env::temp_dir().join("ai-launcher.instance.lock");
    let f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(path)
        .ok()?;
    if f.try_lock().is_ok() {
        Some(f)
    } else {
        None
    }
}

fn main() -> eframe::Result {
    // `--wrap` 模式：不建窗口，直接接管子进程并把日志翻译成中文进度。
    // 原来由 scripts/llama/速度显示.py 承担，现在内建进 exe。
    if let Some(code) = wrap::maybe_run() {
        std::process::exit(code);
    }
    // 单实例：同一时间只允许一个 GUI 实例，避免两个窗口各自刷新状态、互相打架。
    let _instance_lock = match acquire_instance_lock() {
        Some(f) => f,
        None => return Ok(()),
    };
    // 垂直同步默认开；拖动窗口发顿的话可以用 AI_LAUNCHER_VSYNC=0 关掉试试（会撕裂但更跟手）
    let vsync = std::env::var("AI_LAUNCHER_VSYNC")
        .map(|v| !(v == "0" || v.eq_ignore_ascii_case("false")))
        .unwrap_or(true);
    // 语言要在建窗之前定下来，窗口标题跟着走
    let cfg_head = config::Config::load();
    i18n::set(match i18n::Lang::from_code(&cfg_head.lang) {
        Some(l) => l,
        None => i18n::detect(),
    });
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
        Box::new(|cc| {
            let app = App::new(cc);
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
#[derive(Clone, PartialEq)]
enum SelectedItem {
    Script(std::path::PathBuf), // 脚本路径（不同分类下编号会重复，不能只存编号）
    Model(String),  // 模型库模型名
}

/// 统一字号：正文 / 辅助说明 / 路径等宽。界面里不再散落魔法数字。
const FONT_BODY: f32 = 12.5;
const FONT_HINT: f32 = 11.0;
const FONT_PATH: f32 = 10.5;
const FONT_TITLE_S: f32 = 13.0;

struct App {
    /// 顶部条 logo（Saya 头像，64x64 RGBA 内嵌，零依赖）
    saya_logo: egui::TextureHandle,
    scripts: Vec<ModelScript>,
    /// 上一帧耗时（毫秒），设置页用来判断渲染是不是慢
    frame_ms: f32,
    /// 字体是否已预热（第一帧才做，App::new 时 egui 还没初始化字体系统）
    fonts_warmed: bool,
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
    /// 用量页：1 秒级缓存（端口 → (上次读取时间, 累计值)），避免每帧同步读 /metrics
    usage_cache: Option<(String, std::time::Instant, Option<script::TokenUsage>)>,
    /// 右侧当前 tab
    tab: Tab,
    /// 调参页：当前脚本的调参状态（None 表示未加载）
    tune_params: Option<TuneParams>,
    /// 调参页：调参状态对应的脚本编号
    tune_num: Option<String>,
    /// Strata 调参页：上一次「查看计划」的输出
    strata_plan: Option<String>,
    /// Strata 调参页：后台调参任务的输出（实时追加）
    strata_tune_out: std::sync::Arc<std::sync::Mutex<String>>,
    /// Strata 调参页：是否有调参任务在跑
    strata_tune_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Strata 调参页：结束标记（Some(成功与否/耗时)）
    strata_tune_done: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// Strata 启动参数：当前脚本的编辑状态与对应编号
    strata_params: Option<script::StrataTuneParams>,
    strata_params_num: Option<String>,
    /// Strata 调参页：模式 quick / thorough
    strata_mode: String,
    /// Strata 调参页：目标 speed / room / room:2048
    strata_goal: String,
    /// Strata 调参页：用途 chat / coding
    strata_use: String,
    /// ComfyUI 调参页状态
    comfy_edit: script::ComfyParams,
    comfy_num: Option<String>,
    comfy_wf: Vec<script::ComfyWorkflow>,
    comfy_wf_root: String,
    comfy_wf_sel: usize,
    /// 环境检测结果 / 后台任务标志
    env_items: std::sync::Arc<std::sync::Mutex<Option<Vec<system::EnvItem>>>>,
    env_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 日志缓存
    log_cache: String,
    /// 当前选中 strata 脚本的监控快照（后台线程拉取，避免 `strata monitor` 卡界面）
    strata_cache: std::sync::Arc<std::sync::Mutex<Option<script::StrataSnapshot>>>,
    strata_probe_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 已经下发给窗口的置顶状态（只在变化时发 ViewportCommand）
    applied_top: bool,
    /// 一键优化：bench 结果
    bench_results: Option<Vec<BenchPoint>>,
    /// 一键优化：是否正在跑
    bench_running: bool,
    /// 一键优化：进度消息
    bench_msg: String,
    /// 一键优化：后台任务结果句柄（Arc<Mutex<Option<结果>>>）
    bench_handle: Option<std::sync::Arc<std::sync::Mutex<Option<Vec<BenchPoint>>>>>,
    /// 应用配置（llama.cpp 路径等）
    config: Config,
    /// 本机局域网 IP 缓存（进设置页时不用每次跑 PowerShell）
    lan_ips: Vec<String>,
    /// 模型库（直接管理的本地模型：llama.cpp / Strata 都可）
    model_store: ModelStore,
    /// 模型库调优结果回传（Arc<Mutex<Option<(模型名, ModelParams)>>>）
    tune_result_handle: Option<std::sync::Arc<std::sync::Mutex<Option<(String, model_store::ModelParams)>>>>,
    /// Strata 最新版本查询结果（None=未查询，Some=已查询）
    strata_latest: std::sync::Arc<std::sync::Mutex<Option<system::StrataLatest>>>,
    /// 已安装的 Strata 引擎清单（主引擎 + 各架构专用引擎），后台算一次
    strata_engines: std::sync::Arc<std::sync::Mutex<Option<Vec<system::StrataEngine>>>>,
    /// GPU 状态也在后台线程探测：nvidia-smi 冷启动几十到几百毫秒，
    /// 每 3 秒在主线程跑一次会让界面周期性卡顿。
    status_cache: std::sync::Arc<std::sync::Mutex<SystemStatus>>,
    status_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 进程列表缓存：后台线程异步刷新（Windows 上 PowerShell 冷启动约 0.4s，同步会卡 UI）
    procs: std::sync::Arc<std::sync::Mutex<String>>,
    /// 后台进程探测是否还在跑，避免重复 spawn
    procs_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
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
    /// 详情页编辑缓冲：当前编辑对象 key（"m:名字" / "s:编号"）
    edit_key: Option<String>,
    edit_port: String,
    edit_path: String,
    edit_note: String,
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
    llama_ver: Option<(String, String)>,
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
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Detail,
    Tune,
    Log,
    Usage,
    Settings,
    Library,
    About,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // 语言：config 里指定就听它的，否则按宿主机语言自动判定
        let cfg0 = Config::load();
        // 代理要在任何下载发生之前进环境变量（引擎更新脚本读它）
        engine::set_proxy(&cfg0.proxy);
        i18n::set(match i18n::Lang::from_code(&cfg0.lang) {
            Some(l) => l,
            None => i18n::detect(),
        });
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
        let status = SystemStatus::probe();
        Self {
            scripts,
            saya_logo,
            frame_ms: 0.0,
            fonts_warmed: false,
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
            launch_log: script::load_ops_log(cfg0.log_retention_days),
            log_show_launch: false,
            usage_cache: None,
            tab: Tab::Detail,
            strata_plan: None,
            strata_tune_out: std::sync::Arc::new(std::sync::Mutex::new(String::new())),
            strata_tune_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            strata_tune_done: std::sync::Arc::new(std::sync::Mutex::new(None)),
        strata_params: None,
        strata_params_num: None,
            strata_mode: "quick".to_string(),
            strata_goal: "speed".to_string(),
            strata_use: "chat".to_string(),
            tune_params: None,
            tune_num: None,
            comfy_edit: script::ComfyParams::default(),
            comfy_num: None,
            comfy_wf: Vec::new(),
            comfy_wf_root: String::new(),
            comfy_wf_sel: 0,
            env_items: std::sync::Arc::new(std::sync::Mutex::new(None)),
            env_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            log_cache: String::new(),
            strata_cache: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_probe_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            applied_top: false,
            bench_results: None,
            bench_running: false,
            bench_msg: String::new(),
            bench_handle: None,
            config: {
                let c = Config::load();
                script::set_lan_share(c.lan_share);
                c
            },
            lan_ips: system::lan_ips(),
            model_store: ModelStore::load(),
            tune_result_handle: None,
            strata_latest: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_engines: std::sync::Arc::new(std::sync::Mutex::new(None)),
            status_cache: std::sync::Arc::new(std::sync::Mutex::new(status.clone())),
            status_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            // 首次同步探测一次，避免第一帧全部显示「未运行」
            procs: std::sync::Arc::new(std::sync::Mutex::new(system::all_processes())),
            procs_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            launching: std::collections::HashSet::new(),
            last_launch: None,
            settings_section: 0,
            edit_key: None,
            edit_port: String::new(),
            edit_path: String::new(),
            edit_note: String::new(),
            editing: None,
            editing_buf: String::new(),
            edit_focus: false,
            last_click: None,
            m_edit: model_store::ModelParams::default(),
            llama_ver: None,
            sd_ver: None,
            comfy_ver: None,
            strata_slot: std::sync::Arc::new(std::sync::Mutex::new(None)),
            strata_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            engine_job: engine::read_job(),
            engine_applied: false,
            engine_poll_at: std::time::Instant::now(),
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
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let s = SystemStatus::probe();
            if let Ok(mut g) = cell.lock() {
                *g = s;
            }
            busy.store(false, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    /// strata 的指标（预填/解码/上下文/槽位）要从 `strata monitor --once --json` 拉，
    /// 一次 1~3 秒，必须放后台，否则界面会卡。
    fn spawn_strata_probe(&self, ctx: &egui::Context, s: &script::ModelScript) {
        use std::sync::atomic::Ordering;
        if self.strata_probe_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let cell = self.strata_cache.clone();
        let busy = self.strata_probe_busy.clone();
        let ctx = ctx.clone();
        let s = s.clone();
        std::thread::spawn(move || {
            let snap = script::strata_snapshot(&s);
            if let Ok(mut g) = cell.lock() {
                *g = snap;
            }
            busy.store(false, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    /// 局域网共享时该互斥组用的端口（对话 8090 / 绘图 8091），没开共享返回 None。
    fn lan_port_for(&self, kind: script::ScriptKind) -> Option<String> {
        if !self.config.lan_share {
            return None;
        }
        let p = if script::kind_group(kind) == 0 {
            &self.config.lan_port_chat
        } else {
            &self.config.lan_port_draw
        };
        let p = p.trim();
        if p.is_empty() {
            None
        } else {
            Some(p.to_string())
        }
    }

    fn refresh(&mut self) {
        self.scripts = script::scan_scripts();
        // 用后台线程写入的缓存（spawn_proc_probe），读锁只做一次 clone
        let procs = self.procs.lock().map(|g| g.clone()).unwrap_or_default();
        // 局域网共享：只看"这个条目自己启动时用的端口"，
        // 不能拿共享端口去套同组的所有条目，否则没启动的也显示成运行中
        // 应用重启后内存里的覆盖记录没了，但服务可能还在共享端口上跑着：
        // 这种情况下按共享端口兜底认领一次（每轮每个共享端口只认领第一个条目，
        // 避免同组里没启动的条目也显示成运行中）
        let launching = self.launching.clone();
        for s in self.scripts.iter_mut() {
            if let Some(lp) = script::port_override_for(&script::script_key(s)) {
                if script::port_listening(&lp) {
                    s.port = lp;
                } else if script::port_listening(&s.port) {
                    // 原端口在监听说明没走共享端口，清掉过期的覆盖记录。
                    // 注意不能写成 !port_listening(&s.port)：启动中共享端口还没起来时
                    // 两个端口都不在监听，那样会把刚设的覆盖值误删。
                    script::clear_port_override(&script::script_key(s));
                }
            }
            let (running, loading) = script::run_state(s, &procs, &launching);
            s.running = running;
            s.loading = loading;
        }
        // 同端口只让一个脚本算「运行中」：多个条目共用一个端口时，
        // 端口监听一真全真，全显示绿点会让人以为两个都起来了。
        // 优先保留「这次点过启动 / 启动 pid 还活着」的那个，其次能对上模型文件的，再次按编号小的。
        {
            let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut idx: Vec<usize> = (0..self.scripts.len()).collect();
            idx.sort_by_key(|&i| {
                let k = script::script_key(&self.scripts[i]);
                // 最近一次点过「启动」的脚本绝对优先：同端口多脚本时不能让编号小的抢
                let is_last = self
                    .last_launch
                    .as_ref()
                    .is_some_and(|(kk, _)| kk == &k);
                let primary = launching.contains(&k)
                    || script::launch_pid_alive(&k)
                    || script::port_override_for(&k).as_deref()
                        == Some(self.scripts[i].port.as_str());
                (
                    !is_last,
                    !primary,
                    self.scripts[i].model_files.is_empty(),
                    self.scripts[i].num.clone(),
                )
            });
            for i in idx {
                if !self.scripts[i].running {
                    continue;
                }
                if taken.contains(&self.scripts[i].port) {
                    self.scripts[i].running = false;
                    self.scripts[i].loading = false;
                } else {
                    taken.insert(self.scripts[i].port.clone());
                }
            }
        }
        // 同端口也只让一个算「加载中」：多个脚本共用同一个 gguf 时，
        // 一个在启动会让它们一起变黄。优先保留「点过启动/pid 活着」的那个，其次能对上模型文件的，再次编号小的。
        {
            let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut idx: Vec<usize> = (0..self.scripts.len()).collect();
            idx.sort_by_key(|&i| {
                let k = script::script_key(&self.scripts[i]);
                // 最近一次点过「启动」的脚本绝对优先：同端口多脚本时不能让编号小的抢
                let is_last = self
                    .last_launch
                    .as_ref()
                    .is_some_and(|(kk, _)| kk == &k);
                let primary = launching.contains(&k)
                    || script::launch_pid_alive(&k)
                    || script::port_override_for(&k).as_deref()
                        == Some(self.scripts[i].port.as_str());
                (
                    !is_last,
                    !primary,
                    self.scripts[i].model_files.is_empty(),
                    self.scripts[i].num.clone(),
                )
            });
            for i in idx {
                if !self.scripts[i].loading {
                    continue;
                }
                if !taken.insert(self.scripts[i].port.clone()) {
                    self.scripts[i].loading = false;
                }
            }
        }
        // 运行中 → 已停止：把顶部那条「已启动」的绿字换掉。否则进程早就掉了，
        // 界面还挂着一句「已启动 02 号…」，就是「显示已启动、实际没起来」的元凶之一。
        // 能读到报错日志就把原因带出来，读不到就只说已停止。
        {
            let mut stopped: Option<String> = None;
            for s in &self.scripts {
                let key = script::script_key(s);
                if s.running {
                    self.was_running.insert(key);
                } else if self.was_running.remove(&key) && stopped.is_none() {
                    stopped = Some(s.num.clone());
                }
            }
            if let Some(num) = stopped {
                let reason = self
                    .scripts
                    .iter()
                    .find(|s| s.num == num)
                    .and_then(script::log_tail_reason);
                match reason {
                    Some(r) => {
                        self.message = crate::tf!("{} 号意外退出：{}", num, r);
                        self.message_err = true;
                    }
                    None => {
                        self.message = crate::tf!("{} 号已停止", num);
                        self.message_err = false;
                    }
                }
            }
        }
        // 已经跑起来的条目不再需要「启动者」记录
        self.launching
            .retain(|k| !self.scripts.iter().any(|s| &script::script_key(s) == k && s.running));
        // GPU 状态由后台线程写入（nvidia-smi 不能在主线程跑）
        if let Ok(g) = self.status_cache.lock() {
            self.status = g.clone();
        }
        // 更新日志缓存
        if let Some(s) = self.selected_script() {
            self.log_cache = script::read_log_tail(&s, 80);
        } else if let Some(m) = self.selected_model() {
            self.log_cache = script::read_model_log_tail(&m, 80);
        }
    }

    /// 在后台线程刷新进程列表。
    /// Windows 上 `Get-CimInstance Win32_Process` 冷启动约 0.4 秒，放在 UI 线程里每 3 秒卡一次；
    /// 改成后台 spawn，完成后写缓存并 request_repaint 让界面取到新值。
    fn spawn_proc_probe(&self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.procs_busy.swap(true, Ordering::SeqCst) {
            return; // 上一轮还没跑完
        }
        let cell = self.procs.clone();
        let busy = self.procs_busy.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let procs = system::all_processes();
            if let Ok(mut g) = cell.lock() {
                *g = procs;
            }
            busy.store(false, Ordering::SeqCst);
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

    /// 调参页：win11 式表单（开关 + 输入框），默认加载脚本原值，改动标黄。
    /// 返回 Some(脚本) 表示用户点了「一键优化」。

    /// ComfyUI / SD 的调参页。这些参数由脚本启动时追加到 main.py 启动行，
    /// 原脚本不动（生成 scripts/.lan 下的副本），所以随时能改回来。
    fn comfy_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) -> Option<String> {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| self.comfy_tab_inner(ui, s))
            .inner
    }

    fn comfy_tab_inner(&mut self, ui: &mut egui::Ui, s: &ModelScript) -> Option<String> {
        if self.comfy_num.as_deref() != Some(s.num.as_str()) {
            self.comfy_num = Some(s.num.clone());
            let cur = script::read_meta(&s.path, "@comfy_args").unwrap_or_default();
            self.comfy_edit = script::ComfyParams::from_args(&cur);
        }
        let p = self.comfy_edit.clone();

        ui.label(
            egui::RichText::new(
                "ComfyUI 自己的启动优化参数（切到 --help 里实际存在的那些）。\
                 留「默认」= 不加参数；保存后下次启动生效，原脚本不会被改动。",
            )
            .weak(),
        );
        ui.add_space(6.0);

        egui::Grid::new("comfy_grid")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label(i18n::t("显存模式"));
                egui::ComboBox::from_id_salt("cvram")
                    .selected_text(if p.vram.is_empty() { "默认（自动）" } else { p.vram.as_str() })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.vram, String::new(), "默认（自动）");
                        ui.selectable_value(&mut self.comfy_edit.vram, "highvram".into(), "--highvram 全进显存");
                        ui.selectable_value(&mut self.comfy_edit.vram, "lowvram".into(), "--lowvram 省显存");
                        ui.selectable_value(&mut self.comfy_edit.vram, "novram".into(), "--novram 几乎全放内存");
                        ui.selectable_value(&mut self.comfy_edit.vram, "gpu-only".into(), "--gpu-only 只留 GPU");
                        ui.selectable_value(&mut self.comfy_edit.vram, "cpu".into(), "--cpu 纯 CPU");
                    });
                ui.end_row();

                ui.label(i18n::t("预留显存(G)"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.comfy_edit.reserve)
                        .hint_text("空=默认，例如 1.5")
                        .desired_width(120.0),
                );
                ui.end_row();

                ui.label("Attention");
                egui::ComboBox::from_id_salt("cattn")
                    .selected_text(if p.attention.is_empty() { "默认" } else { p.attention.as_str() })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.attention, String::new(), "默认");
                        ui.selectable_value(&mut self.comfy_edit.attention, "pytorch".into(), "--use-pytorch-cross-attention");
                        ui.selectable_value(&mut self.comfy_edit.attention, "sage".into(), "--use-sage-attention（快）");
                        ui.selectable_value(&mut self.comfy_edit.attention, "flash".into(), "--use-flash-attention");
                        ui.selectable_value(&mut self.comfy_edit.attention, "split".into(), "--use-split-cross-attention");
                        ui.selectable_value(&mut self.comfy_edit.attention, "quad".into(), "--use-quad-cross-attention");
                        ui.selectable_value(&mut self.comfy_edit.attention, "ck".into(), "--use-ck-attention");
                    });
                ui.end_row();

                ui.label(i18n::t("内存缓存"));
                egui::ComboBox::from_id_salt("ccache")
                    .selected_text(match p.cache.as_str() {
                        "ram" => "--cache-ram",
                        "none" => "--cache-none",
                        "high" => "--high-ram",
                        "classic" => "--cache-classic",
                        _ => "默认",
                    })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.cache, String::new(), "默认");
                        ui.selectable_value(&mut self.comfy_edit.cache, "ram".into(), "--cache-ram");
                        ui.selectable_value(&mut self.comfy_edit.cache, "high".into(), "--high-ram");
                        ui.selectable_value(&mut self.comfy_edit.cache, "none".into(), "--cache-none（最省内存）");
                        ui.selectable_value(&mut self.comfy_edit.cache, "classic".into(), "--cache-classic");
                    });
                ui.end_row();

                ui.label(i18n::t("VAE 精度"));
                egui::ComboBox::from_id_salt("cvae")
                    .selected_text(if p.vae.is_empty() { "默认" } else { p.vae.as_str() })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.vae, String::new(), "默认");
                        ui.selectable_value(&mut self.comfy_edit.vae, "fp16".into(), "--fp16-vae（省显存）");
                        ui.selectable_value(&mut self.comfy_edit.vae, "bf16".into(), "--bf16-vae");
                        ui.selectable_value(&mut self.comfy_edit.vae, "fp32".into(), "--fp32-vae（质量优先）");
                        ui.selectable_value(&mut self.comfy_edit.vae, "cpu".into(), "--cpu-vae");
                    });
                ui.end_row();

                ui.label(i18n::t("采样预览"));
                egui::ComboBox::from_id_salt("cprev")
                    .selected_text(if p.preview.is_empty() { "默认" } else { p.preview.as_str() })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.preview, String::new(), "默认");
                        ui.selectable_value(&mut self.comfy_edit.preview, "none".into(), "--preview-method none");
                        ui.selectable_value(&mut self.comfy_edit.preview, "auto".into(), "--preview-method auto");
                        ui.selectable_value(&mut self.comfy_edit.preview, "latent2rgb".into(), "--preview-method latent2rgb");
                        ui.selectable_value(&mut self.comfy_edit.preview, "taesd".into(), "--preview-method taesd");
                    });
                ui.end_row();

                ui.label("CUDA malloc");
                egui::ComboBox::from_id_salt("cmalloc")
                    .selected_text(match p.cuda_malloc.as_str() {
                        "on" => "--cuda-malloc",
                        "off" => "--disable-cuda-malloc",
                        _ => "默认",
                    })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.cuda_malloc, String::new(), "默认");
                        ui.selectable_value(&mut self.comfy_edit.cuda_malloc, "on".into(), "--cuda-malloc");
                        ui.selectable_value(&mut self.comfy_edit.cuda_malloc, "off".into(), "--disable-cuda-malloc");
                    });
                ui.end_row();

                ui.label(i18n::t("其他开关"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.comfy_edit.fast, "--fast");
                    ui.checkbox(&mut self.comfy_edit.no_smart_memory, "--disable-smart-memory");
                    ui.checkbox(&mut self.comfy_edit.async_offload, "--async-offload");
                    ui.checkbox(&mut self.comfy_edit.no_auto_launch, "--disable-auto-launch");
                });
                ui.end_row();

                ui.label(i18n::t("额外参数"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.comfy_edit.extra)
                        .hint_text("原样追加，例如 --fp8_e4m3fn-unet --enable-triton-backend")
                        .desired_width(430.0),
                );
                ui.end_row();
            });

        let args = self.comfy_edit.to_args();
        ui.add_space(8.0);
        ui.label(egui::RichText::new(i18n::t("将要追加到启动行：")).weak());
        ui.label(
            egui::RichText::new(if args.is_empty() { "（无参数，按原脚本启动）".to_string() } else { args.clone() })
                .monospace()
                .color(egui::Color32::from_rgb(80, 160, 220)),
        );
        ui.add_space(8.0);
        let mut out: Option<String> = None;
        ui.horizontal(|ui| {
            if ui.button(i18n::t("保存参数")).clicked() {
                out = Some(args.clone());
            }
            if ui.button(i18n::t("清空")).clicked() {
                self.comfy_edit = script::ComfyParams::default();
                out = Some(String::new());
            }
            ui.label(egui::RichText::new(i18n::t("保存后需要重新启动该脚本才生效")).weak());
        });

        // ---- 工作流：选中一个就生成独立启动项 ----
        ui.add_space(10.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("工作流")).strong());
        ui.label(
            egui::RichText::new(
                "选一个工作流生成独立条目：启动它就是启动 ComfyUI，并在浏览器里直接打开这个工作流。",
            )
            .weak()
            .size(11.0),
        );
        let root = self.config.comfy_path.clone();
        if self.comfy_wf_root != root {
            self.comfy_wf_root = root.clone();
            self.comfy_wf = script::list_comfy_workflows(&root);
            self.comfy_wf_sel = 0;
        }
        ui.horizontal(|ui| {
            if ui.button(i18n::t("扫描工作流")).clicked() {
                self.comfy_wf = script::list_comfy_workflows(&self.config.comfy_path);
                self.comfy_wf_sel = 0;
            }
            let cur = self
                .comfy_wf
                .get(self.comfy_wf_sel)
                .map(|w| w.name.clone())
                .unwrap_or_else(|| {
                    if self.config.comfy_path.trim().is_empty() {
                        "（先在设置里填 ComfyUI 目录）".to_string()
                    } else {
                        "（没扫到工作流）".to_string()
                    }
                });
            egui::ComboBox::from_id_salt("comfy_wf_sel")
                .selected_text(cur)
                .width(380.0)
                .show_ui(ui, |ui| {
                    let n = self.comfy_wf.len();
                    for i in 0..n {
                        let name = self.comfy_wf[i].name.clone();
                        ui.selectable_value(&mut self.comfy_wf_sel, i, name);
                    }
                });
            let picked = self.comfy_wf.get(self.comfy_wf_sel).cloned();
            let can = picked.is_some();
            if ui
                .add_enabled(can, egui::Button::new(i18n::t("生成为启动项")))
                .clicked()
            {
                if let Some(w) = picked {
                    match script::make_workflow_script(s, &w.file, &w.name, &self.scripts) {
                        Ok(path) => {
                            let fname = path
                                .file_name()
                                .and_then(|x| x.to_str())
                                .unwrap_or("")
                                .to_string();
                            self.message = crate::tf!("已生成启动项：{}（启动后自动打开该工作流）", fname);
                            self.refresh();
                        }
                        Err(e) => self.message = crate::tf!("生成失败：{}", e),
                    }
                }
            }
        });
        if !self.comfy_wf.is_empty() {
            ui.label(
                egui::RichText::new(crate::tf!("共扫到 {} 个工作流", self.comfy_wf.len()))
                    .weak()
                    .size(11.0),
            );
        }
        out
    }

    /// 读子进程输出。进度类程序用 `\r` 覆盖同一行、不跟 `\n`，
    /// 只按 `\n` 切分会一行都拿不到（调参跑完输出区全空就是这么来的）；
    /// 所以 `\r` 也当换行，连续相同的行只留一条，并限制总长度。
    fn pump_output<R: std::io::Read>(mut r: R, out: std::sync::Arc<std::sync::Mutex<String>>) {
        let mut buf = [0u8; 8192];
        let mut cur = String::new();
        loop {
            let n = match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => break,
            };
            for ch in String::from_utf8_lossy(&buf[..n]).chars() {
                if ch == '\n' || ch == '\r' {
                    Self::commit_line(&out, &mut cur);
                } else {
                    cur.push(ch);
                }
            }
        }
        Self::commit_line(&out, &mut cur);
    }

    fn commit_line(out: &std::sync::Arc<std::sync::Mutex<String>>, cur: &mut String) {
        let line = cur.trim_end().to_string();
        cur.clear();
        if line.trim().is_empty() {
            return;
        }
        if let Ok(mut g) = out.lock() {
            let last = g.rsplit('\n').find(|s| !s.is_empty()).unwrap_or("");
            if last.trim() != line.trim() {
                g.push_str(&line);
                g.push('\n');
            }
            if g.len() > 60_000 {
                let cut = g.len() - 40_000;
                if let Some(pos) = g[cut..].find('\n') {
                    *g = g[cut + pos + 1..].to_string();
                }
            }
        }
    }

    /// 后台探测一次 Strata 安装位置（不能同步跑：要起子进程找 strata.cmd）。
    ///
    /// 设置页首次进入和 Strata 调参页都会调用；已经探测过就直接跳过。
    fn ensure_strata_probe(&self, ctx: &egui::Context) {
        if self.strata_slot.lock().map(|g| g.is_some()).unwrap_or(true) {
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
            let info = system::StrataInfo::probe_with_hint(hint.as_deref());
            if let Ok(mut g) = slot.lock() {
                *g = Some(info);
            }
            busy.store(false, std::sync::atomic::Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    /// Strata 调参页。
    ///
    /// 包的是 strata 自带的 `strata tune auto <模型>`：它自己测量本机、
    /// 逐轮试单参数改动、只保留超过噪声的收益，最后存成 preset，之后每次
    /// 启动自动应用。quick 约 20 分钟，thorough 最多 2 小时。
    /// 模型库条目的调参页：按引擎切换可用参数。
    ///
    /// llama.cpp 那边参数多（ctx/ngl/fa/threads/batch/parallel + 额外参数），还有自动调优；
    /// Strata 那边这几项它自己都不管，只认 context / kv / parallel，调参也只能靠启动时附带。
    fn model_tune_tab(&mut self, ui: &mut egui::Ui, m: &model_store::LlamaModel) {
        let eng = script::resolve_engine(m);
        ui.label(
            egui::RichText::new(crate::tf!("{} · 调参", m.name))
                .size(17.0)
                .strong(),
        );
        let eng_label = if eng == "strata" { "Strata" } else { "llama.cpp" };
        ui.label(
            egui::RichText::new(crate::tf!("当前引擎：{}", eng_label))
                .weak()
                .size(12.0),
        );
        ui.add_space(10.0);

        if eng == "strata" {
            ui.label(
                egui::RichText::new(i18n::t(
                    "Strata 自己分配显存、自己量化 KV，所以没有 ngl / fa / 批大小这些可调项。",
                ))
                .weak()
                .size(12.0),
            );
            ui.add_space(8.0);

            let mut ctx = m.params.ctx.clone();
            let mut kv = m.params.kv.clone();
            let mut parallel = m.params.parallel.clone();
            let mut tune = m.params.tune.clone();
            let mut dirty = false;

            // 上下文
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("上下文")).weak());
                for v in ["32k", "64k", "128k", "256k"] {
                    let sel = ctx.trim().eq_ignore_ascii_case(v);
                    if theme::pill(ui, v, sel).clicked() {
                        ctx = v.to_string();
                        dirty = true;
                    }
                }
                ui.add(egui::TextEdit::singleline(&mut ctx).desired_width(90.0).hint_text("262144"));
                ui.label(egui::RichText::new(i18n::t("可填 128k 或数字")).weak().size(11.0));
            });

            // KV 类型
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("KV 类型")).weak());
                let cur = if kv.trim().is_empty() { "int8".to_string() } else { kv.clone() };
                for v in ["int8", "q4_0", "k8v4", "fp16"] {
                    if theme::pill(ui, v, cur.eq_ignore_ascii_case(v)).clicked() {
                        kv = v.to_string();
                        dirty = true;
                    }
                }
            });
            ui.label(
                egui::RichText::new(i18n::t("int8 最省显存（默认）；fp16 精度最高但 KV 占一倍"))
                    .weak()
                    .size(11.0),
            );

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("并行")).weak());
                ui.add(egui::TextEdit::singleline(&mut parallel).desired_width(70.0).hint_text("4"));
                ui.label(egui::RichText::new(i18n::t("同时服务的请求数")).weak().size(11.0));
            });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(egui::RichText::new(i18n::t("启动时调参")).weak());
            ui.horizontal(|ui| {
                let cur = if tune.trim().is_empty() { "skip".to_string() } else { tune.clone() };
                for (v, label) in [
                    ("skip", i18n::t("不调参（最快启动）")),
                    ("quick", i18n::t("quick（首次启动约 20 分钟）")),
                ] {
                    if theme::pill(ui, label, cur == v).clicked() {
                        tune = v.to_string();
                        dirty = true;
                    }
                }
            });
            ui.label(
                egui::RichText::new(i18n::t(
                    "Strata 没有独立调参命令，它是启动时顺手测的：选 quick 后第一次启动会测一轮并存成 preset，之后启动直接套用。",
                ))
                .weak()
                .size(11.0),
            );

            ui.add_space(12.0);
            if ui.button(i18n::t("保存参数")).clicked() || dirty {
                if let Some(entry) =
                    self.model_store.models.iter_mut().find(|x| x.name == m.name)
                {
                    entry.params.ctx = ctx.clone();
                    entry.params.kv = kv.clone();
                    entry.params.parallel = parallel.clone();
                    entry.params.tune = tune.clone();
                }
                let _ = self.model_store.save();
                if !dirty {
                    self.message = crate::tf!("已保存 {} 的 Strata 参数", m.name);
                }
            }
        } else {
            ui.label(
                egui::RichText::new(i18n::t(
                    "llama.cpp 的参数在「详情」页的启动参数里逐项改；这里可以重跑一遍自动调优。",
                ))
                .weak()
                .size(12.0),
            );
            ui.add_space(8.0);
            egui::Grid::new("model_tune_view")
                .num_columns(2)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    let p = &m.params;
                    let rows = [
                        (i18n::t("上下文 ctx"), p.ctx.clone()),
                        ("ngl", p.ngl.clone()),
                        ("fa", p.fa.clone()),
                        (i18n::t("线程数"), p.threads.clone()),
                        (i18n::t("批大小"), p.batch.clone()),
                        (i18n::t("并行"), p.parallel.clone()),
                    ];
                    for (k, v) in rows {
                        ui.label(egui::RichText::new(k).weak().size(12.0));
                        ui.label(
                            egui::RichText::new(if v.trim().is_empty() {
                                i18n::t("（默认）").to_string()
                            } else {
                                v
                            })
                            .size(13.0)
                            .strong(),
                        );
                        ui.end_row();
                    }
                });

            ui.add_space(12.0);
            let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
            if ui.button(i18n::t("重新自动调优")).clicked() {
                if llama_dir.is_empty() {
                    self.message = i18n::t("请先在设置里指定 llama.cpp 目录").to_string();
                } else {
                    self.message = crate::tf!("正在重新调优 {}（约 1~3 分钟）…", m.name);
                    let llama = llama_dir.clone();
                    let path = m.path.clone();
                    let name = m.name.clone();
                    let handle = std::sync::Arc::new(std::sync::Mutex::new(None));
                    let h2 = handle.clone();
                    std::thread::spawn(move || {
                        let res = script::auto_tune_model(&llama, &path);
                        let mut g = h2.lock().unwrap();
                        *g = res.map(|p| (name.clone(), p));
                    });
                    self.tune_result_handle = Some(handle);
                }
            }
        }
    }

    fn strata_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) {
        self.ensure_strata_probe(ui.ctx());
        let content = s.read_content();
        let model = script::strata_model_of(&content);
        let bin = self
            .strata_slot
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|i| i.bin.clone()))
            .unwrap_or_default();
        let busy = self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst);

        ui.label(
            egui::RichText::new(i18n::t("Strata 自带调参：测量本机、逐轮试单参数、只保留超过噪声的收益，最后存成 preset，以后每次启动自动应用"))
                .weak(),
        );
        ui.add_space(6.0);

        if model.is_empty() {
            ui.colored_label(
                egui::Color32::from_rgb(210, 140, 50),
                i18n::t("这个脚本里没找到 --model 参数，无法确定要调哪个模型"),
            );
            return;
        }

        ui.horizontal(|ui| {
            ui.label(i18n::t("调参对象："));
            ui.label(egui::RichText::new(&model).strong());
            ui.label(egui::RichText::new(crate::tf!("（引擎：{}）", if bin.is_empty() { i18n::t("未检测到") } else { bin.as_str() })).weak());
        });
        ui.add_space(4.0);

        // 启动参数：直接写回脚本，下次启动生效（自动调参之外的手动控制）
        if self.strata_params_num.as_deref() != Some(s.num.as_str()) {
            self.strata_params_num = Some(s.num.clone());
            self.strata_params = Some(script::StrataTuneParams::from_content(&content));
        }
        let p = self.strata_params.get_or_insert_with(Default::default);
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        ui.label(egui::RichText::new(i18n::t("启动参数（保存后写回脚本，下次启动生效）")).strong());
        ui.add_space(4.0);
        let ctx_label = if p.context.is_empty() {
            i18n::t("引擎默认").to_string()
        } else {
            p.context.clone()
        };
        let par_label = if p.parallel.is_empty() {
            i18n::t("自动（引擎决定）").to_string()
        } else {
            p.parallel.clone()
        };
        let kv_label = if p.kv.is_empty() {
            i18n::t("引擎默认").to_string()
        } else {
            p.kv.clone()
        };
        let draft_label = match p.drafting.as_str() {
            "auto" => i18n::t("自动（MTP/DFlash2）"),
            "dflash2" => i18n::t("DFlash2"),
            "mtp" => i18n::t("MTP"),
            "off" => i18n::t("关闭"),
            _ => i18n::t("引擎默认"),
        }
        .to_string();
        egui::Grid::new("strata_launch_params")
            .num_columns(2)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                ui.label(i18n::t("上下文"));
                egui::ComboBox::from_id_salt("st_ctx")
                    .selected_text(ctx_label)
                    .show_ui(ui, |ui| {
                        for v in ["8k", "16k", "32k", "64k", "128k", "256k", "512k"] {
                            ui.selectable_value(&mut p.context, v.to_string(), v);
                        }
                    });
                ui.end_row();

                ui.label(i18n::t("并行槽"));
                egui::ComboBox::from_id_salt("st_parallel")
                    .selected_text(par_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut p.parallel, String::new(), i18n::t("自动（引擎决定）"));
                        for n in 1..=16u32 {
                            let v = n.to_string();
                            ui.selectable_value(&mut p.parallel, v.clone(), v);
                        }
                    });
                ui.end_row();

                ui.label(i18n::t("KV 缓存"));
                egui::ComboBox::from_id_salt("st_kv")
                    .selected_text(kv_label)
                    .show_ui(ui, |ui| {
                        for v in ["int8", "q4_0", "k8v4", "fp16"] {
                            ui.selectable_value(&mut p.kv, v.to_string(), v);
                        }
                    });
                ui.end_row();

                ui.label(i18n::t("预测草稿"));
                egui::ComboBox::from_id_salt("st_draft")
                    .selected_text(draft_label)
                    .show_ui(ui, |ui| {
                        for (v, l) in [
                            ("auto", i18n::t("自动（MTP/DFlash2）")),
                            ("dflash2", i18n::t("DFlash2")),
                            ("mtp", i18n::t("MTP")),
                            ("off", i18n::t("关闭")),
                        ] {
                            ui.selectable_value(&mut p.drafting, v.to_string(), l);
                        }
                    });
                ui.end_row();
            });
        ui.horizontal(|ui| {
            if ui.button(i18n::t("保存启动参数")).clicked() {
                let fresh = script::apply_strata_tune(&s.read_content(), p);
                match s.write_content(&fresh) {
                    Ok(_) => {
                        self.message = crate::tf!("已保存 {} 号启动参数，下次启动生效", s.num);
                        self.strata_params_num = None;
                    }
                    Err(e) => self.message = crate::tf!("保存失败：{}", e),
                }
            }
            if ui.button(i18n::t("还原")).clicked() {
                self.strata_params_num = None;
            }
            ui.label(
                egui::RichText::new(i18n::t("上下文 8K→512K；20G 卡 64K 上下文建议并行 2"))
                    .weak()
                    .size(12.0),
            );
        });
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        egui::Grid::new("strata_tune_grid")
            .num_columns(2)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                ui.label(i18n::t("模式"));
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("quick", i18n::t("quick（约 20 分钟）")),
                        ("thorough", i18n::t("thorough（最多 2 小时，更准）")),
                    ] {
                        if theme::pill(ui, l, self.strata_mode == v).clicked() {
                            self.strata_mode = v.to_string();
                        }
                    }
                });
                ui.end_row();

                ui.label(i18n::t("目标"));
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("speed", i18n::t("最快")),
                        ("room", i18n::t("多留显存")),
                        ("room:2048", i18n::t("留 2G 显存")),
                    ] {
                        if theme::pill(ui, l, self.strata_goal == v).clicked() {
                            self.strata_goal = v.to_string();
                        }
                    }
                });
                ui.end_row();

                ui.label(i18n::t("用途"));
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("chat", i18n::t("聊天")),
                        ("coding", i18n::t("写代码（也算长提示词速度）")),
                    ] {
                        if theme::pill(ui, l, self.strata_use == v).clicked() {
                            self.strata_use = v.to_string();
                        }
                    }
                });
                ui.end_row();

                ui.label(i18n::t("视觉"));
                ui.horizontal(|ui| {
                    let cur = script::read_meta(&s.path, "@vision").unwrap_or_default();
                    for (v, l) in [
                        ("auto", i18n::t("自动（推荐）")),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭")),
                    ] {
                        let selected = if v == "auto" {
                            cur.trim().is_empty() || cur.trim() == "auto"
                        } else {
                            cur.trim() == v
                        };
                        if theme::pill(ui, l, selected).clicked() {
                            let _ = script::set_meta(
                                &s.path,
                                "@vision",
                                if v == "auto" { "" } else { v },
                            );
                        }
                    }
                });
                ui.end_row();

                ui.label(i18n::t("API Key"));
                ui.horizontal(|ui| {
                    let mut k = script::read_meta(&s.path, "@api_key").unwrap_or_default();
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut k)
                            .desired_width(280.0)
                            .hint_text(i18n::t("留空 = strata 自动生成")),
                    );
                    if r.lost_focus() || r.changed() {
                        let _ = script::set_meta(&s.path, "@api_key", k.trim());
                    }
                    ui.label(
                        egui::RichText::new(i18n::t("固定 key：填了就用它启动，留空则随机"))
                            .weak()
                            .size(11.0),
                    );
                });
                ui.end_row();
            });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!busy && !bin.is_empty(), egui::Button::new(i18n::t("查看调参计划")))
                .clicked()
            {
                let out = script::run_strata_cli(
                    &bin,
                    &["tune", "auto", &model, "--plan"],
                );
                self.strata_plan = Some(if out.trim().is_empty() {
                    i18n::t("没有输出（引擎可能不支持调参）").to_string()
                } else {
                    out
                });
                self.message = i18n::t("已生成调参计划").to_string();
            }
            if ui
                .add_enabled(
                    !busy && !bin.is_empty(),
                    egui::Button::new(i18n::t("开始自动调参")),
                )
                .clicked()
            {
                if script::port_listening(&s.port) {
                    self.message = crate::tf!(
                        "端口 {} 上有引擎在跑，调参要独占显卡，先把它停掉",
                        s.port
                    );
                } else if self.strata_tune_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    self.message = i18n::t("已有调参任务在跑").to_string();
                } else {
                    if let Ok(mut g) = self.strata_tune_out.lock() {
                        g.clear();
                    }
                    if let Ok(mut g) = self.strata_tune_done.lock() {
                        *g = None;
                    }
                    let args: Vec<String> = vec![
                        "tune".into(),
                        "auto".into(),
                        model.clone(),
                        "--mode".into(),
                        self.strata_mode.clone(),
                        "--goal".into(),
                        self.strata_goal.clone(),
                        "--use".into(),
                        self.strata_use.clone(),
                        "--output".into(),
                        "human".into(),
                    ];
                    let out = self.strata_tune_out.clone();
                    let done = self.strata_tune_done.clone();
                    let busy_flag = self.strata_tune_busy.clone();
                    let ctx = ui.ctx().clone();
                    let bin2 = bin.clone();
                    std::thread::spawn(move || {
                        let started = std::time::Instant::now();
                        let mut cmd = if bin2.ends_with(".cmd") || bin2.ends_with(".bat") {
                            let mut c = crate::proc::hidden("cmd");
                            c.arg("/c").arg(&bin2);
                            c
                        } else {
                            crate::proc::hidden(&bin2)
                        };
                        cmd.args(&args)
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::piped())
                            .stderr(std::process::Stdio::piped());
                        let summary;
                        match cmd.spawn() {
                            Ok(mut child) => {
                                if let Some(err) = child.stderr.take() {
                                    let out2 = out.clone();
                                    std::thread::spawn(move || Self::pump_output(err, out2));
                                }
                                if let Some(stdout) = child.stdout.take() {
                                    Self::pump_output(stdout, out.clone());
                                }
                                let code = child.wait().map(|st| st.code().unwrap_or(-1)).unwrap_or(-1);
                                summary = if code == 0 {
                                    crate::tf!("调参完成，已保存 preset（用时 {} 分）", started.elapsed().as_secs() / 60)
                                } else {
                                    crate::tf!("调参失败（退出码 {}），看下面的输出", code)
                                };
                            }
                            Err(e) => summary = crate::tf!("启动失败：{}", e),
                        }
                        if let Ok(mut g) = done.lock() {
                            *g = Some(summary);
                        }
                        busy_flag.store(false, std::sync::atomic::Ordering::SeqCst);
                        ctx.request_repaint();
                    });
                    self.message = crate::tf!("已开始调参（{}），会跑一段时间", self.strata_mode.clone());
                }
            }
            if busy {
                ui.spinner();
                ui.label(egui::RichText::new(i18n::t("调参中…")).weak());
            }
        });

        if let Some(plan) = &self.strata_plan {
            ui.add_space(8.0);
            theme::section(ui, i18n::t("计划"));
            egui::ScrollArea::vertical()
                .id_salt("strata_plan")
                .max_height(200.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(plan).monospace().size(12.0));
                });
        }

        let out_text = self
            .strata_tune_out
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        let done = self
            .strata_tune_done
            .lock()
            .ok()
            .and_then(|g| g.clone());
        if !out_text.trim().is_empty() || done.is_some() {
            ui.add_space(8.0);
            theme::section(ui, i18n::t("调参输出"));
            if let Some(d) = done {
                let ok = !d.contains("失败");
                ui.colored_label(
                    if ok { egui::Color32::from_rgb(70, 200, 120) } else { egui::Color32::from_rgb(210, 140, 50) },
                    d,
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("strata_out")
                .max_height(220.0)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(&out_text).monospace().size(11.0));
                });
        }

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(i18n::t("调参期间会独占显卡并反复起停引擎，别同时开别的模型；结果存成 preset 后，下次启动会自动带上"))
                .weak()
                .size(11.0),
        );
    }

    fn tune_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) -> Option<ModelScript> {
        // 切换脚本时重新加载该脚本的当前参数
        if self.tune_num.as_deref() != Some(s.num.as_str()) {
            self.tune_num = Some(s.num.clone());
            let content = s.read_content();
            self.tune_params = Some(TuneParams::from_content(&content));
        }
        let params = self.tune_params.as_mut().unwrap();

        ui.label(egui::RichText::new(i18n::t("只填想改的项，留空 = 用脚本原值；改动会标黄")).weak());
        ui.add_space(6.0);

        // 当前脚本原值（用于对比标黄）
        let origin = TuneParams::from_content(&s.read_content());

        // 布局：每行 [标签 | 输入框 | 原值提示]
        egui::Grid::new("tune_grid")
            .num_columns(3)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let mut fields: Vec<(&str, &mut String, &str, bool)> = Vec::new();
                fields.push(("上下文 ctx", &mut params.ctx, &origin.ctx, true));
                fields.push(("KV 缓存 kv", &mut params.kv, &origin.kv, false));
                fields.push(("GPU 层数 ngl", &mut params.ngl, &origin.ngl, false));
                fields.push(("线程 threads", &mut params.threads, &origin.threads, false));
                fields.push(("批大小 batch", &mut params.batch, &origin.batch, false));
                fields.push(("并行槽 parallel", &mut params.parallel, &origin.parallel, false));

                for (label, val, origin_val, _is_num) in fields {
                    ui.label(label);
                    // 判断是否改动（标黄）
                    let changed = !val.is_empty() && val != origin_val;
                    let text_color = if changed {
                        egui::Color32::from_rgb(230, 180, 60)
                    } else {
                        egui::Color32::WHITE
                    };
                    ui.add(
                        egui::TextEdit::singleline(val)
                            .hint_text("留空=原值")
                            .text_color(text_color)
                            .desired_width(120.0),
                    );
                    ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin_val.is_empty() { "无" } else { origin_val })).weak());
                    ui.end_row();
                }

                // FA 开关
                ui.label("FlashAttn fa");
                let mut fa_on = params.fa == "on" || params.fa == "1";
                let fa_changed = !params.fa.is_empty() && params.fa != origin.fa;
                let resp = ui.checkbox(&mut fa_on, if fa_changed { "开（已改）" } else { "开" });
                if resp.changed() {
                    params.fa = if fa_on { "on".to_string() } else { "off".to_string() };
                }
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.fa.is_empty() { "无" } else { &origin.fa })).weak());
                ui.end_row();

                // think 开关
                ui.label(i18n::t("思考 think"));
                let mut think_on = params.think == "on" || params.think == "1";
                let think_changed = !params.think.is_empty() && params.think != origin.think;
                let resp = ui.checkbox(&mut think_on, if think_changed { "开（已改）" } else { "开" });
                if resp.changed() {
                    params.think = if think_on { "on".to_string() } else { "off".to_string() };
                }
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.think.is_empty() { "无" } else { &origin.think })).weak());
                ui.end_row();

                // vision 开关
                ui.label(i18n::t("视觉 vision"));
                let mut vision_on = params.vision == "on";
                let vision_changed = !params.vision.is_empty() && params.vision != origin.vision;
                let resp = ui.checkbox(&mut vision_on, if vision_changed { "开（已改）" } else { "开" });
                if resp.changed() {
                    params.vision = if vision_on { "on".to_string() } else { "off".to_string() };
                }
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.vision.is_empty() { "无" } else { &origin.vision })).weak());
                ui.end_row();
            });

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button(i18n::t("保存并应用")).clicked() {
                let content = s.read_content();
                let new_content = script::apply_tune(&content, params);
                match s.write_content(&new_content) {
                    Ok(_) => {
                        self.message = crate::tf!("已保存 {} 号参数，下次启动生效", s.num);
                        // 重置调参缓存
                        self.tune_num = None;
                    }
                    Err(e) => self.message = crate::tf!("保存失败：{}", e),
                }
            }
            if ui.button(i18n::t("还原")).clicked() {
                self.tune_num = None; // 触发重新加载原值
            }
        });
        ui.label(egui::RichText::new(i18n::t("注意：vision/fa 等开关改动后，需重启模型才生效")).weak());

        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("一键优化（实测基准）")).strong());
        ui.label(egui::RichText::new(i18n::t("跑 llama-bench 对比 GPU/CPU、FlashAttn 开关的实测速度，选最优")).weak());
        ui.add_space(4.0);

        let mut do_bench = false;
        // 一键优化按钮
        if self.bench_running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(&self.bench_msg);
            });
        } else {
            if ui.add_sized([160.0, 36.0], egui::Button::new(i18n::t("一键优化"))).clicked() {
                do_bench = true;
            }
        }

        // 结果展示
        if let Some(results) = &self.bench_results {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(i18n::t("实测结果（按生成速度降序）")).weak());
            let mut apply_best: Option<(i32, String)> = None;
            for (i, r) in results.iter().enumerate() {
                ui.horizontal(|ui| {
                    let mark = if i == 0 { "🏆" } else { "  " };
                    let color = if i == 0 {
                        egui::Color32::from_rgb(80, 200, 120)
                    } else {
                        egui::Color32::WHITE
                    };
                    ui.label(egui::RichText::new(format!(
                        "{} {} : {:.1} t/s", mark, r.label, r.tps
                    )).color(color));
                });
            }
            if !results.is_empty() {
                let best = &results[0];
                ui.horizontal(|ui| {
                    if ui.button(crate::tf!("应用最优（{}）", best.label)).clicked() {
                        apply_best = Some((best.ngl, best.fa.clone()));
                    }
                });
            }
            if let Some((ngl, fa)) = apply_best {
                // 把最优 ngl/fa 写入调参表单，用户再点保存，或直接写脚本
                params.ngl = ngl.to_string();
                params.fa = fa.clone();
                self.message = crate::tf!("已填入最优参数 ngl={} fa={}，点「保存并应用」生效", ngl, fa);
                self.bench_results = None;
            }
        }

        if do_bench {
            Some(s.clone())
        } else {
            None
        }
    }

    /// 启动一键优化（后台线程跑 bench）。
    fn start_bench(&mut self, s: ModelScript) {
        use std::sync::{Arc, Mutex};
        self.bench_running = true;
        self.bench_msg = "正在跑基准测试（先停模型释放显存，约需 1~3 分钟）…".to_string();
        self.bench_results = None;

        // 先停掉当前运行的模型（释放显存，避免 bench OOM）
        let all = self.scripts.clone();
        for other in &all {
            if other.running || other.loading {
                script::stop_script(other);
            }
        }

        let handle = Arc::new(Mutex::new(None));
        let h2 = handle.clone();
        std::thread::spawn(move || {
            // 等显存释放
            std::thread::sleep(std::time::Duration::from_secs(3));
            let res = script::bench_optimize(&s);
            let mut guard = h2.lock().unwrap();
            *guard = res;
        });
        self.bench_handle = Some(handle);
    }

    /// 轮询 bench 结果（在 update 里调用）。
    fn poll_bench(&mut self) {
        if let Some(handle) = self.bench_handle.take() {
            let done = {
                let guard = handle.lock().unwrap();
                guard.is_some()
            };
            if done {
                let res = handle.lock().unwrap().take();
                self.bench_results = res;
                self.bench_running = false;
                self.bench_msg = "基准测试完成".to_string();
            } else {
                // 还没完成，放回继续轮询
                self.bench_handle = Some(handle);
            }
        }
    }

    /// 轮询模型库调优结果。
    fn poll_tune_result(&mut self) {
        if let Some(handle) = self.tune_result_handle.take() {
            let done = {
                let guard = handle.lock().unwrap();
                guard.is_some()
            };
            if done {
                let res = handle.lock().unwrap().take();
                if let Some((name, params)) = res {
                    // 把调优参数写回模型库
                    if let Some(m) = self.model_store.models.iter_mut().find(|m| m.name == name) {
                        // 调优值另存一份：之后你自己改参数时，界面要能标出「和调优值不一样」
                        m.tuned = params.clone();
                        // 额外参数是用户自己写的，调优不该把它清掉
                        let keep_extra = m.params.extra.clone();
                        m.params = params;
                        m.params.extra = keep_extra;
                        let _ = self.model_store.save();
                        self.message = crate::tf!("{} 调优完成，参数已保存", name);
                    }
                } else {
                    self.message = "调优失败（可能找不到 llama-bench 或模型加载出错）".to_string();
                }
            } else {
                self.tune_result_handle = Some(handle);
            }
        }
    }

    /// 日志/速度页：显示模型运行日志尾部（含速度信息）。
    fn log_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) {
        // 顶部固定一行：运行日志 / 启动记录 切换 + 清空按钮 + 日志文件位置
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.log_show_launch, false, i18n::t("运行日志"));
            ui.selectable_value(&mut self.log_show_launch, true, i18n::t("操作记录"));
            ui.separator();
            if ui.button(i18n::t("清空日志")).clicked() {
                if script::clear_log(s) {
                    self.log_cache.clear();
                    self.message = i18n::t("日志已清空").to_string();
                } else {
                    self.message = i18n::t("日志被占用，等模型停稳再清").to_string();
                }
            }
            ui.label(egui::RichText::new(i18n::t("日志文件")).weak());
            ui.monospace(
                egui::RichText::new(s.log_actual_path().display().to_string()).size(10.0),
            );
        });
        ui.separator();
        if self.log_show_launch {
            egui::ScrollArea::vertical()
                .max_height(ui.available_height().max(120.0))
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if self.launch_log.is_empty() {
                        ui.label(egui::RichText::new(i18n::t("还没有启动记录")).weak());
                    } else {
                        for line in &self.launch_log {
                            ui.monospace(egui::RichText::new(line).size(11.0));
                        }
                    }
                });
        } else if s.running || s.loading {
            // 从日志提取速度
            let (prompt, eval) = script::extract_speed(&self.log_cache);
            if !prompt.is_empty() || !eval.is_empty() {
                let pv = if prompt.is_empty() { "--".to_string() } else { prompt.clone() };
                let ev = if eval.is_empty() { "--".to_string() } else { eval.clone() };
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(i18n::t("预填")).weak());
                    ui.label(egui::RichText::new(pv).color(egui::Color32::from_rgb(80, 200, 120)).strong());
                    ui.label(egui::RichText::new(i18n::t("· 解码")).weak());
                    ui.label(egui::RichText::new(ev).color(egui::Color32::from_rgb(80, 200, 120)).strong());
                });
                ui.separator();
            }
            let log = if self.log_cache.is_empty() {
                "（日志为空，模型可能还在初始化）".to_string()
            } else {
                self.log_cache.clone()
            };
            egui::ScrollArea::vertical()
                .max_height(ui.available_height().max(120.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.monospace(log);
                });
        } else {
            // 未运行：把磁盘上保留期内的历史日志读出来显示，不再只显示一句话
            let hist = std::fs::read_to_string(s.log_actual_path()).unwrap_or_default();
            if hist.trim().is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(egui::RichText::new(i18n::t("模型未运行，没有日志")).weak());
                });
            } else {
                ui.label(
                    egui::RichText::new(i18n::t("历史日志（模型未运行）"))
                        .weak()
                        .size(11.0),
                );
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(ui.available_height().max(120.0))
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.monospace(egui::RichText::new(hist).size(11.0));
                    });
            }
        }
    }

    /// 用量页：读 llama-server 的 /metrics，把 token 累计按卡片铺开。
    /// 数据层由 script::usage_tick 提供（累计持久化，这里只负责展示）。
    fn usage_tab(&mut self, ui: &mut egui::Ui, port: &str) {
        // 1 秒节流：每帧都同步读 /metrics 会把界面拖卡
        let fresh = self.usage_cache.as_ref().is_some_and(|(p, t, _)| {
            p == port && t.elapsed() < std::time::Duration::from_secs(1)
        });
        let u = if fresh {
            self.usage_cache.as_ref().and_then(|(_, _, u)| u.clone())
        } else {
            let u = script::usage_tick(port);
            self.usage_cache = Some((port.to_string(), std::time::Instant::now(), u.clone()));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(1000));
            u
        };

        ui.add_space(8.0);
        // 顶部：手动清空 + 语义说明
        ui.horizontal(|ui| {
            if ui.small_button(i18n::t("清空用量")).clicked() {
                script::clear_usage();
                self.usage_cache = None;
                self.message = i18n::t("已清空用量统计").to_string();
                self.message_err = false;
            }
            ui.label(
                egui::RichText::new(i18n::t("累计保存，重启启动器不丢；模型重启只累加新增部分"))
                    .weak()
                    .size(11.0),
            );
        });
        ui.separator();

        let Some(u) = u else {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(i18n::t(
                    "读不到 /metrics：这个模型可能没开启 metrics 采集（用启动器启动的模型会自动开启）",
                ))
                .color(egui::Color32::from_rgb(220, 90, 90))
                .size(12.0),
            );
            return;
        };

        ui.add_space(4.0);
        // 第一行：输入 / 输出 / 缓存命中
        ui.horizontal(|ui| {
            status_card(
                ui,
                i18n::t("输入 Token"),
                &fmt_num(u.prompt),
                egui::Color32::from_rgb(80, 200, 120),
            );
            status_card(
                ui,
                i18n::t("输出 Token"),
                &fmt_num(u.output),
                egui::Color32::WHITE,
            );
            status_card(
                ui,
                i18n::t("缓存命中"),
                &fmt_num(u.cached),
                egui::Color32::from_rgb(120, 170, 255),
            );
        });
        ui.add_space(4.0);
        // 第二行：草稿 tokens 与接受率（没开投机解码时 draft = 0，接受率显示 "-"）
        let accept = if u.draft == 0 {
            "-".to_string()
        } else {
            format!("{:.1}%", u.accepted as f64 / u.draft as f64 * 100.0)
        };
        ui.horizontal(|ui| {
            status_card(
                ui,
                i18n::t("草稿 Tokens"),
                &fmt_num(u.draft),
                egui::Color32::from_rgb(200, 160, 255),
            );
            status_card(
                ui,
                i18n::t("草稿接受率"),
                &accept,
                egui::Color32::from_rgb(200, 160, 255),
            );
        });

        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(i18n::t("累计保存，重启启动器不丢；模型重启只累加新增部分"))
                .weak()
                .size(11.0),
        );
    }

    /// 设置页：指定 llama.cpp / sd.cpp / ComfyUI 路径。
    fn about_tab(&mut self, ui: &mut egui::Ui) {
        self.about_body(ui);
    }

    /// 关于正文：独立「关于」页和设置页的「关于」分区共用这一份。
    fn about_body(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_width();
        let pic_w = 236.0;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2((avail - pic_w - 28.0).max(360.0), ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
            let th = theme::Theme::from_ctx(ui.ctx());
            ui.label(egui::RichText::new(i18n::t("模型启动器")).size(22.0).strong());
            ui.label(
                egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                    .size(12.0)
                    .weak(),
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(i18n::t(
                    "本地模型的一键启动器：扫描脚本目录、模型库直启、局域网共享、ComfyUI 工作流。",
                ))
                .size(13.0),
            );
            ui.add_space(18.0);

            let project = "https://github.com/jianonline/ai-launcher";
            let issues = "https://github.com/jianonline/ai-launcher/issues";
            egui::Grid::new("about_grid")
                .num_columns(3)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(i18n::t("作者")).size(12.0).weak());
                    ui.label(egui::RichText::new("Hitomi Saya").size(13.0));
                    ui.label("");
                    ui.end_row();

                    ui.label(egui::RichText::new(i18n::t("项目地址")).size(12.0).weak());
                    ui.label(egui::RichText::new(project).size(13.0));
                    if ui.button(i18n::t("打开")).clicked() {
                        open_in_browser(project);
                    }
                    ui.end_row();

                    ui.label(egui::RichText::new(i18n::t("问题反馈")).size(12.0).weak());
                    ui.label(egui::RichText::new(issues).size(13.0));
                    if ui.button(i18n::t("打开")).clicked() {
                        open_in_browser(issues);
                    }
                    ui.end_row();

                    ui.label(egui::RichText::new(i18n::t("技术栈")).size(12.0).weak());
                    ui.label(egui::RichText::new("Rust / eframe / egui 0.29").size(13.0));
                    ui.label("");
                    ui.end_row();

                    ui.label(egui::RichText::new(i18n::t("许可证")).size(12.0).weak());
                    ui.label(egui::RichText::new("MIT").size(13.0));
                    ui.label("");
                    ui.end_row();
                });

            ui.add_space(20.0);
            theme::section(ui, i18n::t("协助"));
            egui::Frame::none()
                .fill(if th.dark {
                    egui::Color32::from_rgb(36, 39, 47)
                } else {
                    egui::Color32::from_rgb(247, 248, 251)
                })
                .stroke(egui::Stroke::new(1.0_f32, th.border))
                .rounding(10.0)
                .inner_margin(egui::Margin::symmetric(14.0, 12.0))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(i18n::t(
                            "界面设计、跨平台适配与大部分功能实现，由 AI 助手 Saya 一起完成。",
                        ))
                        .size(13.0),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(i18n::t("就是那个嘴上嫌弃、手上不停的小狐狸。"))
                            .size(12.0)
                            .weak(),
                    );
                });
            ui.add_space(14.0);
            theme::section(ui, i18n::t("依赖的开源项目"));
            egui::Grid::new("about_deps_grid")
                .num_columns(4)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    for (name, repo, author, lic) in [
                        ("llama.cpp", "ggml-org/llama.cpp", "Georgi Gerganov 与贡献者", "MIT"),
                        ("Strata", "Niko1221/Strata", "Niko1221", "MIT"),
                        ("ComfyUI", "comfyanonymous/ComfyUI", "comfyanonymous", "GPL-3.0"),
                        (
                            "stable-diffusion.cpp",
                            "leejet/stable-diffusion.cpp",
                            "leejet",
                            "MIT",
                        ),
                    ] {
                        ui.label(egui::RichText::new(name).size(12.5).strong());
                        ui.label(egui::RichText::new(author).size(11.5).weak());
                        ui.label(
                            egui::RichText::new(format!("{} · {}", repo, lic))
                                .size(11.0)
                                .weak(),
                        );
                        if ui.small_button(i18n::t("打开")).clicked() {
                            open_in_browser(&format!("https://github.com/{}", repo));
                        }
                        ui.end_row();
                    }
                });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(i18n::t(
                    "没有这几个项目，这个启动器没有任何东西可启动；引擎与格式都归它们所有，本项目只负责起停与参数。",
                ))
                .size(11.5)
                .weak(),
            );

            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(i18n::t("本程序只管起停与参数，模型和脚本都留在你自己的机器上。"))
                    .size(12.0)
                    .weak(),
            );
                },
            );
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add(
                    egui::Image::from_bytes(
                        "bytes://saya-portrait.png",
                        include_bytes!("saya.png").to_vec(),
                    )
                    .max_width(pic_w)
                    .rounding(12.0),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(i18n::t("Saya · 本程序的搭档"))
                        .size(11.0)
                        .weak(),
                );
            });
        });
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button(i18n::t("← 返回")).clicked() {
                self.tab = Tab::Detail;
            }
            ui.label(egui::RichText::new(i18n::t("设置")).size(15.0).strong());
        });
        ui.add_space(8.0);

        // 左侧竖排导航 + 右侧内容区。分区只做视觉分组，设置项和以前完全一样，
        // 想找哪一项按「基本 / 引擎 / 网络 / 关于」四个语义块走就行。
        let sections: [(usize, &str); 4] = [
            (0, i18n::t("基本")),
            (1, i18n::t("引擎")),
            (2, i18n::t("网络")),
            (3, i18n::t("关于")),
        ];
        let mut picked: Option<usize> = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(126.0);
                ui.add_space(2.0);
                for (idx, label) in sections.iter() {
                    if theme::pill(ui, label, self.settings_section == *idx).clicked() {
                        picked = Some(*idx);
                    }
                    ui.add_space(3.0);
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(2.0);
                        match self.settings_section {
                            0 => self.settings_basic(ui),
                            1 => self.settings_engines(ui),
                            2 => self.settings_network(ui),
                            _ => self.settings_about(ui),
                        }
                    });
            });
        });
        if let Some(v) = picked {
            self.settings_section = v;
        }
    }

    /// 设置 · 基本：语言、主题、窗口置顶、字号。
    fn settings_basic(&mut self, ui: &mut egui::Ui) {
        // ---- 界面：语言 / 主题 ----
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("界面")).strong());
        ui.add_space(4.0);
        let mut lang_change: Option<i18n::Lang> = None;
        let mut theme_change: Option<String> = None;
        let cur_lang = match i18n::Lang::from_code(&self.config.lang) {
            Some(l) => l,
            None => i18n::lang(),
        };
        ui.horizontal(|ui| {
            ui.label(format!("{}：", i18n::t("语言")));
            for (l, label) in [(i18n::Lang::Zh, "中文"), (i18n::Lang::En, "English")] {
                if theme::pill(ui, label, cur_lang == l).clicked() {
                    lang_change = Some(l);
                }
            }
        });
        let cur_theme = if self.config.theme.is_empty() {
            i18n::t("跟随系统")
        } else if self.config.theme == "light" {
            i18n::t("浅色")
        } else {
            i18n::t("深色")
        };
        ui.horizontal(|ui| {
            ui.label(format!("{}：", i18n::t("主题")));
            for key in ["", "light", "dark"] {
                let label = match key {
                    "" => i18n::t("跟随系统"),
                    "light" => i18n::t("浅色"),
                    _ => i18n::t("深色"),
                };
                if theme::pill(ui, label, self.config.theme == key).clicked() {
                    theme_change = Some(key.to_string());
                }
            }
            ui.label(egui::RichText::new(format!("（{}）", cur_theme)).weak().size(11.0));
        });
        if let Some(l) = lang_change {
            self.config.lang = l.code().to_string();
            i18n::set(l);
            let _ = self.config.save();
            self.message = match l {
                i18n::Lang::Zh => "已切换到中文".to_string(),
                i18n::Lang::En => "Switched to English".to_string(),
            };
        }
        if let Some(key) = theme_change {
            self.config.theme = key.clone();
            match key.as_str() {
                "light" => ui.ctx().set_theme(egui::ThemePreference::Light),
                "dark" => ui.ctx().set_theme(egui::ThemePreference::Dark),
                _ => {
                    if system::system_dark() {
                        ui.ctx().set_theme(egui::ThemePreference::Dark);
                    } else {
                        ui.ctx().set_theme(egui::ThemePreference::Light);
                    }
                }
            }
            theme::apply(ui.ctx());
            let _ = self.config.save();
        }
        ui.horizontal(|ui| {
            let mut top = self.config.always_on_top;
            if ui.checkbox(&mut top, i18n::t("窗口置顶")).changed() {
                self.config.always_on_top = top;
                let _ = self.config.save();
            }
            ui.label(
                egui::RichText::new(i18n::t("保持窗口一直在最前面"))
                    .weak()
                    .size(11.0),
            );
        });
        ui.horizontal(|ui| {
            let mut ob = self.config.open_browser;
            if ui
                .checkbox(&mut ob, i18n::t("启动后自动打开浏览器"))
                .changed()
            {
                self.config.open_browser = ob;
                let _ = self.config.save();
            }
            ui.label(
                egui::RichText::new(i18n::t("默认关；开着时模型起来后会自己开一次网页"))
                    .weak()
                    .size(11.0),
            );
        });
        // ---- 日志保留 ----
        ui.horizontal(|ui| {
            ui.label(i18n::t("日志保留（天）"));
            let mut days = self.config.log_retention_days.to_string();
            let resp = ui.add(egui::TextEdit::singleline(&mut days).desired_width(60.0));
            if resp.lost_focus() || resp.changed() {
                if let Ok(v) = days.trim().parse::<u32>() {
                    self.config.log_retention_days = v;
                    let _ = self.config.save();
                }
            }
            if ui.button(i18n::t("清空日志")).clicked() {
                let n = script::clear_logs();
                self.message = crate::tf!("已清空 {} 个日志文件", n);
            }
            ui.label(
                egui::RichText::new(i18n::t("启动时自动清理超过该天数的日志；0 表示不清理"))
                    .weak()
                    .size(11.0),
            );
        });
        ui.add_space(6.0);
        ui.label(egui::RichText::new(i18n::t("脚本引用")).strong());
        let mut do_check = false;
        let mut do_fix = false;
        ui.horizontal(|ui| {
            if ui.small_button(i18n::t("检查脚本引用")).clicked() {
                do_check = true;
            }
            if !self.path_issues.is_empty() && ui.small_button(i18n::t("全部修正")).clicked() {
                do_fix = true;
            }
        });
        if do_check {
            let (lp, sp, cp, tp) = (
                script::llama_dir_resolved(&self.config.llama_path),
                self.config.sd_path.clone(),
                self.config.comfy_path.clone(),
                self.config.strata_path.clone(),
            );
            self.path_issues = script::check_script_paths(&self.scripts, &lp, &sp, &cp, &tp);
            self.message = if self.path_issues.is_empty() {
                i18n::t("脚本里没有失效的引擎路径").to_string()
            } else {
                crate::tf!("发现 {} 处失效引用", self.path_issues.len())
            };
        }
        if do_fix {
            let issues = self.path_issues.clone();
            let mut ok = 0usize;
            let mut bad: Vec<String> = Vec::new();
            for sc in self.scripts.clone() {
                match script::fix_script_paths(&sc, &issues) {
                    Ok(n) => ok += n,
                    Err(e) => bad.push(format!("{}: {}", sc.name, e)),
                }
            }
            self.path_issues.clear();
            self.refresh();
            self.message = if bad.is_empty() {
                crate::tf!("已修正 {} 处引用（原文件已备份为 .bak）", ok)
            } else {
                crate::tf!("修正 {} 处，失败：{}", ok, bad.join("; "))
            };
        }
        if self.path_issues.is_empty() {
            ui.label(
                egui::RichText::new(i18n::t(
                    "引擎搬家后，脚本里写死的旧路径会在这里列出来，可以一键改成设置里的新路径",
                ))
                .weak()
                .size(11.0),
            );
        } else {
            for it in self.path_issues.clone() {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(it.file.clone()).size(12.0));
                    ui.label(egui::RichText::new(it.engine.clone()).weak().size(11.0));
                    ui.label(
                        egui::RichText::new(format!("{} → {}", it.path, it.fix_to))
                            .size(11.0)
                            .color(crate::theme::WARN),
                    );
                });
            }
        }
        ui.add_space(10.0);

    }

    /// 设置 · 引擎：数据目录、ComfyUI 界面、程序路径、出图目录、Strata、一键更新。
    fn settings_engines(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(i18n::t("数据目录")).strong());
        let data_dir = script::scripts_dir();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(data_dir.display().to_string()).weak().size(12.0));
            if ui.small_button(i18n::t("打开")).clicked() {
                #[cfg(target_os = "windows")]
                {
                    let _ = crate::proc::hidden("explorer").arg(&data_dir).spawn();
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = crate::proc::hidden("xdg-open").arg(&data_dir).spawn();
                }
            }
        });
        ui.label(
            egui::RichText::new(i18n::t("绿色软件：脚本、models.json、config.json 都放在 exe 旁边，整个文件夹拷走即可搬家"))
                .weak()
                .size(11.0),
        );
        ui.add_space(10.0);
        // —— ComfyUI 界面 ——
        ui.label(egui::RichText::new(i18n::t("ComfyUI 界面")).strong());
        let mut pure = self.config.comfy_pure;
        if ui
            .checkbox(&mut pure, i18n::t("纯净模式：不加载会接管整个网页界面的插件"))
            .changed()
        {
            self.config.comfy_pure = pure;
            let _ = self.config.save();
            self.message = if pure {
                "已开启纯净模式：从启动器起的 ComfyUI 是原版界面（其他自定义节点照常加载）".to_string()
            } else {
                "已关闭纯净模式：ComfyUI 会加载全部插件，装过网页接管类插件的话首页会被它接管"
                    .to_string()
            };
        }
        ui.label(
            egui::RichText::new(i18n::t("用第三方启动器打开时不受这里影响，仍走它自己的界面"))
                .weak()
                .size(11.0),
        );
        ui.add_space(10.0);

        ui.label(egui::RichText::new(i18n::t("程序路径")).strong());
        ui.label(
            egui::RichText::new(i18n::t("可指定各推理程序的目录，选根目录会自动识别 bin 子目录；llama.cpp 留空则跟随 D:\\\\llama\\\\current.txt 里的版本")).weak(),
        );
        ui.add_space(8.0);

        // llama.cpp 版本：只在路径变化后跑一次 `llama-server --version`，
        // 原来每帧都跑一次子进程，设置页会一直卡。
        let llama_dir_now = script::llama_dir_resolved(&self.config.llama_path);
        if !llama_dir_now.is_empty() {
            let hit = matches!(&self.llama_ver, Some((p, _)) if p == &llama_dir_now);
            if !hit {
                let v = script::llama_version(&llama_dir_now);
                self.llama_ver = Some((llama_dir_now.clone(), v));
            }
        }
        let llama_ver = match &self.llama_ver {
            Some((p, v)) if p == &llama_dir_now => v.clone(),
            _ => String::new(),
        };
        // sd.cpp / ComfyUI 版本同理：只在路径变化时算一次
        if !self.config.sd_path.is_empty() {
            let hit = matches!(&self.sd_ver, Some((p, _)) if p == &self.config.sd_path);
            if !hit {
                let v = system::sd_version(&self.config.sd_path);
                self.sd_ver = Some((self.config.sd_path.clone(), v));
            }
        }
        let sd_ver = match &self.sd_ver {
            Some((p, v)) if p == &self.config.sd_path => v.clone(),
            _ => String::new(),
        };
        if !self.config.comfy_path.is_empty() {
            let hit = matches!(&self.comfy_ver, Some((p, _)) if p == &self.config.comfy_path);
            if !hit {
                let v = system::comfyui_version(&self.config.comfy_path);
                self.comfy_ver = Some((self.config.comfy_path.clone(), v));
            }
        }
        let comfy_ver = match &self.comfy_ver {
            Some((p, v)) if p == &self.config.comfy_path => v.clone(),
            _ => String::new(),
        };

        // 三个路径选择行（llama / sd / comfy）
        let mut actions: Vec<(usize, bool, bool)> = Vec::new(); // (索引, 选择, 清除)
        // 0=llama, 1=sd, 2=comfy
        let mut path_rows: Vec<(String, String, &mut String)> = vec![
            ("llama.cpp".to_string(), "含 llama-server 的目录".to_string(), &mut self.config.llama_path),
            ("sd.cpp".to_string(), "含 sd-server 的目录".to_string(), &mut self.config.sd_path),
            ("ComfyUI".to_string(), "ComfyUI 工作目录".to_string(), &mut self.config.comfy_path),
        ];

        let mut out_open = false;
        for (i, (_label, _hint, path)) in path_rows.iter_mut().enumerate() {
            ui.separator();
            let name = match i {
                0 => "llama.cpp",
                1 => "sd.cpp",
                _ => "ComfyUI",
            };
            let hint = match i {
                0 => "含 llama-server 的目录",
                1 => "含 sd-server 的目录",
                _ => "ComfyUI 工作目录",
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(name).strong());
                ui.label(egui::RichText::new(hint).weak());
            });

            let cur = if path.is_empty() {
                "（未指定，用默认值）".to_string()
            } else {
                path.clone()
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("  路径：")).weak());
                ui.monospace(&cur);
            });

            // 三个程序都显示版本号
            let cur_ver = match i {
                0 => llama_ver.clone(),
                1 => sd_ver.clone(),
                _ => comfy_ver.clone(),
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("  版本：")).weak());
                if !cur_ver.is_empty() {
                    ui.label(egui::RichText::new(&cur_ver).color(egui::Color32::from_rgb(80, 200, 120)));
                } else if path.is_empty() {
                    ui.label(egui::RichText::new(i18n::t("选择文件夹后自动检测")).weak());
                } else {
                    let hint = match i {
                        0 => "⚠ 该目录下没找到 llama-server.exe（会向下找两层）",
                        1 => "⚠ 该目录下没找到 sd-server / sd",
                        _ => "⚠ 该目录下没找到 comfyui_version.py",
                    };
                    ui.label(egui::RichText::new(hint).color(egui::Color32::from_rgb(220, 160, 60)));
                }
            });

            let mut pick = false;
            let mut clear = false;
            ui.horizontal(|ui| {
                if ui.add_sized([140.0, 30.0], egui::Button::new(i18n::t("选择文件夹"))).clicked() {
                    pick = true;
                }
                if !path.is_empty() && ui.button(i18n::t("清除")).clicked() {
                    clear = true;
                }
            });
            actions.push((i, pick, clear));
        }


        // ---- 出图目录（可自定义；留空就用 ComfyUI 自己的 output）----
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("出图目录")).strong());
            ui.label(
                egui::RichText::new(i18n::t("ComfyUI 生成的图片放这里；留空 = 用 ComfyUI 自带的 output"))
                    .weak(),
            );
        });
        let resolved_out = script::resolve_output_dir(&self.config.comfy_path, &self.config.output_path);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("  当前：")).weak());
            if resolved_out.is_empty() {
                ui.label(egui::RichText::new(i18n::t("（先设置 ComfyUI 目录）")).weak());
            } else {
                ui.monospace(&resolved_out);
            }
            if !resolved_out.is_empty() && ui.button(i18n::t("打开")).clicked() {
                out_open = true;
            }
        });
        {
            let mut out_buf = self.config.output_path.clone();
            let mut do_save = false;
            let mut do_pick = false;
            let mut do_clear = false;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("  自定义：")).weak());
                ui.add_sized([520.0, 24.0], egui::TextEdit::singleline(&mut out_buf));
                if ui.button(i18n::t("保存")).clicked() {
                    do_save = true;
                }
                if ui.button(i18n::t("选择")).clicked() {
                    do_pick = true;
                }
                if !out_buf.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                    do_clear = true;
                }
            });
            if do_pick {
                if let Some(d) = pick_directory() {
                    out_buf = d.display().to_string();
                    do_save = true;
                }
            }
            if do_clear {
                out_buf.clear();
                do_save = true;
            }
            if do_save {
                self.config.output_path = out_buf.trim().to_string();
                match self.config.save() {
                    Ok(_) => {
                        let now = script::resolve_output_dir(&self.config.comfy_path, &self.config.output_path);
                        self.message = crate::tf!("出图目录已保存：{}", now);
                    }
                    Err(e) => self.message = crate::tf!("保存失败：{}", e),
                }
            }
        }
        if out_open {
            let d = script::resolve_output_dir(&self.config.comfy_path, &self.config.output_path);
            self.message = script::open_folder(&d);
        }

        // 处理动作（在借用结束后）
        for (i, pick, clear) in actions {
            if clear {
                match i {
                    0 => self.config.llama_path.clear(),
                    1 => self.config.sd_path.clear(),
                    _ => self.config.comfy_path.clear(),
                }
                let _ = self.config.save();
                self.message = "已清除，恢复默认值".to_string();
            } else if pick {
                if let Some(dir) = pick_directory() {
                    let resolved = match i {
                        0 => script::resolve_llama_dir(&dir.display().to_string()),
                        1 => script::resolve_sd_dir(&dir.display().to_string()),
                        _ => dir.display().to_string(), // ComfyUI 不识别，直接用所选目录
                    };
                    match i {
                        0 => self.config.llama_path = resolved,
                        1 => self.config.sd_path = resolved,
                        _ => self.config.comfy_path = resolved,
                    }
                    if let Err(e) = self.config.save() {
                        self.message = crate::tf!("保存配置失败：{}", e);
                    } else {
                        self.message = "路径已保存".to_string();
                        // ComfyUI 目录一指定，顺手把启动脚本生成好，不用手动导入
                        if i == 2 {
                            match script::ensure_comfy_script(&self.config.comfy_path, &self.scripts) {
                                Ok(Some(p)) => {
                                    let name = p
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("")
                                        .to_string();
                                    self.message = crate::tf!("路径已保存，并自动生成启动项：{}", name);
                                    self.refresh();
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    self.message = crate::tf!("自动生成 ComfyUI 启动项失败：{}", e)
                                }
                            }
                        }
                    }
                }
            }
        }

        ui.add_space(12.0);
        ui.separator();

        // ---- Strata 引擎：按引擎分开列出 ----
        // Strata 按模型架构分引擎：Qwen 及其他模型一套，inkling2 另一套，
        // 版本号各自独立（本机 0.1.70 vs 0.1.71），只报一个会让人以为另一个丢了。
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("Strata 引擎")).strong());
        ui.label(
            egui::RichText::new(i18n::t("Strata 按模型架构分引擎，版本号各自独立，这里分开列出"))
                .weak(),
        );
        ui.add_space(4.0);

        self.ensure_strata_probe(ui.ctx());
        let strata_info = self
            .strata_slot
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        let probing = self.strata_busy.load(std::sync::atomic::Ordering::SeqCst);

        // 首次进来：后台扫一遍引擎目录
        if self
            .strata_engines
            .lock()
            .map(|g| g.is_none())
            .unwrap_or(false)
        {
            let slot = self.strata_engines.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let list = system::list_strata_engines();
                if let Ok(mut g) = slot.lock() {
                    *g = Some(list);
                }
                ctx.request_repaint();
            });
        }
        let engines = self
            .strata_engines
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();

        // 引擎列表头：刷新按钮（下载了新引擎后不用重启就能识别）
        let mut rescan = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(i18n::t("已安装引擎"))
                    .strong()
                    .size(FONT_TITLE_S),
            );
            if ui
                .small_button("↻")
                .on_hover_text(i18n::t("重新扫描引擎目录"))
                .clicked()
            {
                rescan = true;
            }
            ui.label(
                egui::RichText::new(crate::tf!("{} 个", engines.len()))
                    .weak()
                    .size(FONT_HINT),
            );
        });
        if rescan {
            let slot = self.strata_engines.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let list = system::list_strata_engines();
                if let Ok(mut g) = slot.lock() {
                    *g = Some(list);
                }
                ctx.request_repaint();
            });
        }

        if engines.is_empty() {
            let (text, color) = if probing {
                (i18n::t("检测中…").to_string(), egui::Color32::from_rgb(150, 150, 150))
            } else {
                (
                    i18n::t("未检测到 Strata 引擎").to_string(),
                    egui::Color32::from_rgb(200, 160, 80),
                )
            };
            ui.label(egui::RichText::new(text).color(color).size(FONT_BODY));
        } else {
            for e in engines.iter() {
                // 架构名统一同色同字号，主/次引擎只靠「默认引擎」徽标区分
                let fam_color = egui::Color32::from_rgb(139, 157, 255);
                // 第一行：架构名独占一行。中文与数字拆到不同行，避免同字号下
                // 中文 fallback 字形比拉丁数字显得更大的视觉错位。
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new(&e.family)
                            .color(fam_color)
                            .strong()
                            .size(FONT_TITLE_S),
                    );
                });
                // 第二行：版本 + 变体目录名，同一行同一字号（都是拉丁字符）
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    ui.label(
                        egui::RichText::new(&e.version)
                            .color(egui::Color32::from_rgb(80, 200, 120))
                            .size(FONT_BODY),
                    );
                    ui.label(egui::RichText::new(&e.variant).weak().size(FONT_BODY));
                    if e.is_primary() {
                        ui.label(
                            egui::RichText::new(i18n::t("默认引擎"))
                                .weak()
                                .size(FONT_HINT),
                        );
                    }
                });
                // 第三行：路径
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    ui.monospace(
                        egui::RichText::new(&e.path)
                            .size(FONT_PATH)
                            .color(ui.visuals().weak_text_color()),
                    );
                });
                ui.add_space(5.0);
            }
            // 给后续下载的引擎留位置：说明目录规则
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(i18n::t(
                        "新引擎装进 components/engine 或 components/shapes/<架构>/engine 后，点 ↻ 即可识别",
                    ))
                    .weak()
                    .size(FONT_HINT),
                );
            });
        }

        ui.add_space(6.0);
        let mut do_check_latest = false;
        let checking = self
            .strata_busy
            .load(std::sync::atomic::Ordering::SeqCst);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!checking, egui::Button::new(i18n::t("检测最新版")))
                .clicked()
            {
                do_check_latest = true;
            }
            if checking {
                ui.spinner();
                ui.label(
                    egui::RichText::new(i18n::t("查询 Strata 官方 feed…"))
                        .weak()
                        .size(11.5),
                );
            }
            if let Some(info) = self.strata_latest.lock().ok().and_then(|g| g.clone()) {
                ui.label(
                    egui::RichText::new(crate::tf!("经由 {}", info.via))
                        .weak()
                        .size(11.0),
                );
            }
        });

        if do_check_latest {
            // 走 stratum 自己的签名 feed 要起子进程，同样丢后台
            let slot = self.strata_slot.clone();
            let latest_slot = self.strata_latest.clone();
            let busy = self.strata_busy.clone();
            let hint = if self.config.strata_path.is_empty() {
                None
            } else {
                Some(self.config.strata_path.clone())
            };
            let token = if self.config.github_token.trim().is_empty() {
                None
            } else {
                Some(self.config.github_token.clone())
            };
            let ctx = ui.ctx().clone();
            busy.store(true, std::sync::atomic::Ordering::SeqCst);
            std::thread::spawn(move || {
                let info = system::StrataInfo::probe_with_hint(hint.as_deref());
                let latest = system::check_strata_latest(token.as_deref(), hint.as_deref());
                if let Ok(mut g) = slot.lock() {
                    *g = Some(info);
                }
                if let Ok(mut g) = latest_slot.lock() {
                    *g = latest;
                }
                busy.store(false, std::sync::atomic::Ordering::SeqCst);
                ctx.request_repaint();
            });
        }

        if let Some(latest) = self.strata_latest.lock().ok().and_then(|g| g.clone()) {
            ui.add_space(2.0);
            let blue = egui::Color32::from_rgb(120, 170, 255);
            let amber = egui::Color32::from_rgb(230, 180, 60);
            let green = egui::Color32::from_rgb(80, 200, 120);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [86.0, 18.0],
                    egui::Label::new(egui::RichText::new(i18n::t("引擎")).weak().size(12.0)),
                );
                ui.label(
                    egui::RichText::new(&latest.engine_installed)
                        .strong()
                        .size(FONT_BODY),
                );
                ui.label(egui::RichText::new("→").weak().size(FONT_BODY));
                if latest.engine_outdated() {
                    ui.label(
                        egui::RichText::new(&latest.engine_offered)
                            .color(amber)
                            .strong()
                            .size(FONT_BODY),
                    );
                    ui.label(
                        egui::RichText::new(i18n::t("（有更新）"))
                            .color(amber)
                            .size(FONT_HINT),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(&latest.engine_offered)
                            .color(green)
                            .strong()
                            .size(FONT_BODY),
                    );
                    ui.label(
                        egui::RichText::new(i18n::t("（已是最新）"))
                            .color(green)
                            .size(FONT_HINT),
                    );
                }
            });
            if !latest.control_installed.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [86.0, 18.0],
                        egui::Label::new(egui::RichText::new("Control").weak().size(12.0)),
                    );
                    ui.label(
                        egui::RichText::new(&latest.control_installed)
                            .strong()
                            .size(FONT_BODY),
                    );
                    ui.label(egui::RichText::new("→").weak().size(FONT_BODY));
                    if latest.control_outdated() {
                        ui.label(
                            egui::RichText::new(&latest.control_offered)
                                .color(amber)
                                .strong()
                                .size(FONT_BODY),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(&latest.control_offered)
                                .color(green)
                                .strong()
                                .size(FONT_BODY),
                        );
                    }
                });
            }
            if !latest.app_offered.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [86.0, 18.0],
                        egui::Label::new(
                            egui::RichText::new(i18n::t("桌面 App")).weak().size(12.0),
                        ),
                    );
                    ui.label(egui::RichText::new(&latest.app_offered).color(blue).strong());
                    if ui
                        .selectable_label(
                            false,
                            egui::RichText::new(i18n::t("前往下载页面"))
                                .color(blue)
                                .size(11.5),
                        )
                        .clicked()
                    {
                        open_in_browser("https://github.com/Niko1221/Strata/releases/latest");
                    }
                });
            }
            if latest.feed_sequence > 0 {
                ui.label(
                    egui::RichText::new(crate::tf!("签名 feed 序号 {}", latest.feed_sequence))
                        .weak()
                        .size(11.0),
                );
            }
        }

        // 路径显示（用户指定的优先，否则显示探测到的）
        let strata_cur = if !self.config.strata_path.is_empty() {
            self.config.strata_path.clone()
        } else if !strata_info.root.is_empty() {
            crate::tf!("{}（自动识别）", strata_info.root)
        } else {
            "（未指定，也未检测到）".to_string()
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("  路径：")).weak());
            ui.monospace(&strata_cur);
        });

        let mut strata_pick = false;
        let mut strata_clear = false;
        ui.horizontal(|ui| {
            if ui.add_sized([140.0, 30.0], egui::Button::new(i18n::t("选择文件夹"))).clicked() {
                strata_pick = true;
            }
            if !self.config.strata_path.is_empty() && ui.button(i18n::t("清除")).clicked() {
                strata_clear = true;
            }
        });


        if strata_clear {
            self.config.strata_path.clear();
            let _ = self.config.save();
            self.message = "已清除 Strata 路径，恢复自动识别".to_string();
        } else if strata_pick {
            if let Some(dir) = pick_directory() {
                self.config.strata_path = dir.display().to_string();
                if let Err(e) = self.config.save() {
                    self.message = crate::tf!("保存配置失败：{}", e);
                } else {
                    self.message = "Strata 路径已保存".to_string();
                }
            }
        }

        ui.add_space(10.0);
        // ---- 引擎：检查更新 / 下载安装到程序目录 ----
        let th = theme::Theme::from_ctx(ui.ctx());
        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("引擎")).strong());
        ui.label(
            egui::RichText::new(i18n::t(
                "本机没有、或想升级时，直接下到程序目录的 llamacpp\\ / strata\\，装完自动改指向。",
            ))
            .weak()
            .size(11.5),
        );
        ui.add_space(6.0);

        let job = self.engine_job.clone();
        let busy = job.running;
        let mut act_llama = false;
        let mut act_strata = false;
        let mut pick_llama = false;
        let mut pick_strata = false;
        let mut open_dir: Option<std::path::PathBuf> = None;

        let cur_llama = script::llama_dir_resolved(&self.config.llama_path);
        let cur_tag = engine::llama_tag_of(&cur_llama);
        let card_fill = if th.dark {
            egui::Color32::from_rgb(36, 39, 47)
        } else {
            egui::Color32::from_rgb(247, 248, 251)
        };
        let warn = egui::Color32::from_rgb(230, 180, 60);

        egui::Frame::none()
            .fill(card_fill)
            .stroke(egui::Stroke::new(1.0_f32, th.border))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("llama.cpp").size(13.5).strong());
                    if cur_tag.is_empty() {
                        ui.colored_label(warn, i18n::t("未找到"));
                    } else {
                        ui.label(egui::RichText::new(format!("v{}", cur_tag)).size(12.5));
                        ui.label(egui::RichText::new(&cur_llama).weak().size(11.0));
                    }
                });
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!busy, egui::Button::new(i18n::t("检查并更新")))
                        .on_hover_text(i18n::t("拉取最新带 Windows CUDA 二进制的 pre-release，下到 llamacpp\\"))
                        .clicked()
                    {
                        act_llama = true;
                    }
                    if ui.add_enabled(!busy, egui::Button::new(i18n::t("指定目录"))).clicked() {
                        pick_llama = true;
                    }
                    if ui.button(i18n::t("打开目录")).clicked() {
                        open_dir = Some(engine::llama_root());
                    }
                });
            });

        ui.add_space(8.0);

        let cur_strata = self.config.strata_path.clone();
        // 两套检测要对齐：「已安装引擎」扫的是 components/engine/*/strata.exe，
        // Strata 卡片以前只认 <strata_path>/control/bin/strata.cmd，于是出现
        // 「上面能显示 0.1.70，下面却写未找到」。这里两种都认。
        let strata_ok = engine::has_strata_cmd(&cur_strata)
            || crate::system::strata_engine_exe().is_some();
        egui::Frame::none()
            .fill(card_fill)
            .stroke(egui::Stroke::new(1.0_f32, th.border))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Strata").size(13.5).strong());
                    if strata_ok {
                        // 没手动指定路径时，显示实际找到的引擎本体，别显示空串
                        let shown = if cur_strata.trim().is_empty() {
                            crate::system::strata_engine_exe()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default()
                        } else {
                            cur_strata.clone()
                        };
                        ui.label(egui::RichText::new(&shown).weak().size(11.0));
                    } else {
                        ui.colored_label(warn, i18n::t("未找到"));
                    }
                });
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!busy, egui::Button::new(i18n::t("下载并装到程序目录")))
                        .on_hover_text(i18n::t("下官方 setup.exe 并静默安装到 strata\\，校验 sha256"))
                        .clicked()
                    {
                        act_strata = true;
                    }
                    if ui.add_enabled(!busy, egui::Button::new(i18n::t("指定目录"))).clicked() {
                        pick_strata = true;
                    }
                    if ui.button(i18n::t("打开目录")).clicked() {
                        open_dir = Some(engine::strata_root());
                    }
                });
            });

        if !job.phase.is_empty() {
            ui.add_space(8.0);
            let text = if job.running {
                format!("{}  {:.0}%", job.phase, job.pct)
            } else {
                job.phase.clone()
            };
            ui.add(
                egui::ProgressBar::new((job.pct / 100.0).clamp(0.0, 1.0))
                    .text(text)
                    .desired_width(380.0),
            );
            if !job.detail.is_empty() {
                ui.label(egui::RichText::new(&job.detail).weak().size(11.0));
            }
            if job.done {
                ui.horizontal(|ui| {
                    if job.ok {
                        ui.colored_label(
                            egui::Color32::from_rgb(90, 190, 120),
                            crate::tf!("完成：{}", job.version),
                        );
                    } else {
                        ui.colored_label(egui::Color32::from_rgb(230, 110, 110), i18n::t("失败"));
                    }
                    if ui.small_button(i18n::t("清除")).clicked() {
                        engine::clear_job();
                        self.engine_job = engine::Job::default();
                    }
                });
            }
        }

        if act_llama {
            match engine::spawn_llama_update() {
                Ok(_) => {
                    self.engine_applied = false;
                    self.message = "已开始下载 llama.cpp，进度见下方".to_string();
                }
                Err(e) => self.message = crate::tf!("启动失败：{}", e),
            }
        }
        if act_strata {
            match engine::spawn_strata_install() {
                Ok(_) => {
                    self.engine_applied = false;
                    self.message = "已开始下载 Strata 安装包，进度见下方".to_string();
                }
                Err(e) => self.message = crate::tf!("启动失败：{}", e),
            }
        }
        if pick_llama {
            if let Some(dir) = pick_directory() {
                self.config.llama_path = dir.display().to_string();
                let _ = self.config.save();
                self.message = "llama.cpp 路径已保存".to_string();
            }
        }
        if pick_strata {
            if let Some(dir) = pick_directory() {
                self.config.strata_path = dir.display().to_string();
                let _ = self.config.save();
                self.message = "Strata 路径已保存".to_string();
            }
        }
        if let Some(p) = open_dir {
            let _ = std::fs::create_dir_all(&p);
            let _ = std::process::Command::new("explorer").arg(&p).spawn();
        }

        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("说明")).weak());
        ui.label(i18n::t("· 选根目录时，llama.cpp 和 sd.cpp 会自动识别含可执行文件的子目录"));
        ui.label(i18n::t("· ComfyUI 直接使用所选目录（不自动识别）"));
        ui.label(i18n::t("· Strata 自动探测安装目录和版本号，也可手动指定"));
        ui.label(i18n::t("· 留空则用脚本里写死的默认版本"));
        ui.label(i18n::t("· 配置保存在项目根目录 config.json"));
    }

    /// 设置 · 网络：局域网共享、GitHub token、下载代理。
    fn settings_network(&mut self, ui: &mut egui::Ui) {
        // —— 局域网共享 ——
        ui.label(egui::RichText::new(i18n::t("局域网共享")).strong());
        let mut lan = self.config.lan_share;
        if ui
            .checkbox(&mut lan, i18n::t("允许局域网内其他设备访问（服务监听 0.0.0.0）"))
            .changed()
        {
            self.config.lan_share = lan;
            script::set_lan_share(lan);
            let _ = self.config.save();
            self.message = if lan {
                "已开启局域网共享：启动后局域网设备可用下面的地址访问".to_string()
            } else {
                "已关闭局域网共享：服务只监听 127.0.0.1".to_string()
            };
        }
        ui.label(
            egui::RichText::new(i18n::t("共享时服务跑在独立端口上（不和本机默认端口抢），本机仍走原端口"))
                .weak()
                .size(11.0),
        );
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("对话端口")).weak());
            let mut c = self.config.lan_port_chat.clone();
            if ui
                .add(egui::TextEdit::singleline(&mut c).desired_width(64.0))
                .changed()
            {
                self.config.lan_port_chat = c;
                let _ = self.config.save();
            }
            ui.add_space(14.0);
            ui.label(egui::RichText::new(i18n::t("绘图端口")).weak());
            let mut d = self.config.lan_port_draw.clone();
            if ui
                .add(egui::TextEdit::singleline(&mut d).desired_width(64.0))
                .changed()
            {
                self.config.lan_port_draw = d;
                let _ = self.config.save();
            }
            ui.add_space(14.0);
            if ui.small_button(i18n::t("放行防火墙")).clicked() {
                let r = system::open_firewall("8090-8299");
                self.message = r;
            }
            if ui.small_button(i18n::t("刷新 IP")).clicked() {
                self.lan_ips = system::lan_ips();
            }
        });
        if self.config.lan_share {
            if self.lan_ips.is_empty() {
                ui.label(
                    egui::RichText::new(i18n::t("没检测到局域网 IP（网线/无线没连？）"))
                        .color(egui::Color32::from_rgb(210, 150, 70))
                        .size(12.0),
                );
            } else {
                for ip in self.lan_ips.iter().take(3) {
                    ui.label(
                        egui::RichText::new(format!(
                            "对话 http://{}:{}   绘图 http://{}:{}",
                            ip, self.config.lan_port_chat, ip, self.config.lan_port_draw
                        ))
                        .color(egui::Color32::from_rgb(120, 170, 255))
                        .size(12.0),
                    );
                }
            }
        }

        ui.add_space(10.0);

        // GitHub token：只在自带 feed 不可用、退回 GitHub API 时才用得上
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("GitHub token：")).weak());
            ui.add_sized(
                [300.0, 22.0],
                egui::TextEdit::singleline(&mut self.config.github_token)
                    .hint_text(i18n::t("可选，留空则只用 Strata 自带 feed")),
            );
            if ui.button(i18n::t("保存")).clicked() {
                match self.config.save() {
                    Ok(_) => self.message = "GitHub token 已保存".to_string(),
                    Err(e) => self.message = crate::tf!("保存配置失败：{}", e),
                }
            }
            if ui
                .selectable_label(
                    false,
                    egui::RichText::new(i18n::t("怎么获取"))
                        .color(egui::Color32::from_rgb(120, 170, 255))
                        .size(11.5),
                )
                .on_hover_text(i18n::t(
                    "GitHub → Settings → Developer settings → Personal access tokens → Generate new token，只需 public_repo 即可",
                ))
                .clicked()
            {
                open_in_browser("https://github.com/settings/tokens");
            }
        });
        // ---- 下载代理：引擎更新走 PowerShell 下载，给它一个代理出口 ----
        ui.add_space(10.0);
        ui.label(egui::RichText::new(i18n::t("下载代理")).strong());
        ui.label(
            egui::RichText::new(i18n::t("留空 = 直连；填 http://127.0.0.1:7890 这类地址，llama.cpp / Strata 的下载会走它"))
                .weak()
                .size(11.0),
        );
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("  代理：")).weak());
            let mut p = self.config.proxy.clone();
            if ui
                .add_sized(
                    [320.0, 22.0],
                    egui::TextEdit::singleline(&mut p).hint_text("http://127.0.0.1:7890"),
                )
                .changed()
            {
                self.config.proxy = p.clone();
                engine::set_proxy(&p);
                let _ = self.config.save();
            }
            if ui.button(i18n::t("测试")).clicked() {
                let msg = system::test_proxy(&self.config.proxy);
                self.message = msg;
            }
        });
    }

    /// 设置 · 关于：环境检测、界面诊断、版本与致谢。
    fn settings_about(&mut self, ui: &mut egui::Ui) {
                ui.horizontal(|ui| {
                    if ui
                        .button("检测本机环境")
                        .on_hover_text(i18n::t("系统 / CPU / 内存 / 显卡 / 磁盘 / 各引擎 / 端口 / 局域网"))
                        .clicked()
                        && !self.env_busy.load(std::sync::atomic::Ordering::SeqCst)
                    {
                        self.env_busy.store(true, std::sync::atomic::Ordering::SeqCst);
                        let slot = self.env_items.clone();
                        let busy = self.env_busy.clone();
                        let cfg = self.config.clone();
                        let ctx2 = ui.ctx().clone();
                        std::thread::spawn(move || {
                            let items = system::env_report(&cfg);
                            if let Ok(mut g) = slot.lock() {
                                *g = Some(items);
                            }
                            busy.store(false, std::sync::atomic::Ordering::SeqCst);
                            ctx2.request_repaint();
                        });
                    }
                    if self.env_busy.load(std::sync::atomic::Ordering::SeqCst) {
                        ui.spinner();
                        ui.label(egui::RichText::new(i18n::t("检测中…")).weak());
                    }
                    let snapshot = self
                        .env_items
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().cloned());
                    if let Some(items) = &snapshot {
                        if ui.button(i18n::t("复制报告")).clicked() {
                            let mut txt = String::from("ai-launcher 环境检测\n");
                            for it in items {
                                txt.push_str(&format!("{}：{}\n", it.label, it.value));
                            }
                            ui.ctx().copy_text(txt);
                            self.message = "环境报告已复制到剪贴板".to_string();
                        }
                    }
                });

                if let Some(items) = self.env_items.lock().ok().and_then(|g| g.as_ref().cloned()) {
                    ui.add_space(4.0);
                    egui::Grid::new("env_grid")
                        .num_columns(2)
                        .spacing([10.0, 4.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for it in &items {
                                let (icon, color) = match it.ok {
                                    Some(true) => ("✅", egui::Color32::from_rgb(70, 170, 90)),
                                    Some(false) => ("⚠", egui::Color32::from_rgb(210, 140, 50)),
                                    None => ("·", ui.visuals().weak_text_color()),
                                };
                                ui.label(egui::RichText::new(format!("{} {}", icon, it.label)));
                                ui.label(egui::RichText::new(&it.value).color(color));
                                ui.end_row();
                            }
                        });
                }

        // ---- 界面诊断 ----
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("界面")).strong());
            ui.label(
                egui::RichText::new(i18n::t("渲染耗时；正常 <20ms，超过 50ms 拖动就会发顿")).weak(),
            );
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("  上一帧：")).weak());
            let ms = self.frame_ms;
            let color = if ms > 50.0 {
                egui::Color32::from_rgb(220, 90, 90)
            } else if ms > 20.0 {
                theme::WARN
            } else {
                theme::OK
            };
            ui.label(egui::RichText::new(format!("{:.1} ms", ms)).color(color).strong());
            ui.label(
                egui::RichText::new(i18n::t("（静止时 2 秒才绘一帧，数值会到 1000 上下，正常）")).weak(),
            );
        });

        ui.add_space(10.0);
        ui.separator();
        self.about_body(ui);
    }

    /// 模型库：直接添加/调优/启动本地模型（llama.cpp / Strata 自动分流，不依赖脚本）。
    /// 把一个或多个 .gguf 加进模型库（「添加模型」按钮和拖拽共用）。
    /// 多个一起拖时只入库、不自动调优——调优一次要 1~3 分钟，串着跑界面会像卡死。
    fn add_models_from_paths(&mut self, paths: Vec<std::path::PathBuf>, llama_dir: &str) {
        let mut added: Vec<(String, String, String)> = Vec::new(); // (name, path, port)
        for model_path in paths {
            let name = model_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model")
                .trim_end_matches(".gguf")
                .to_string();
            let path_str = model_path.display().to_string();
            // 同一个文件拖两次不要变成两条
            if self.model_store.models.iter().any(|m| m.path == path_str) {
                continue;
            }
            // 自动检测同目录的 mmproj（视觉）文件
            let mmproj = script::find_mmproj(&path_str).unwrap_or_default();
            // 端口自动避开已占用的（从 8092 起往上找）
            let mut port = 8092u16;
            while self
                .model_store
                .models
                .iter()
                .any(|m| m.port == port.to_string())
            {
                port += 1;
            }
            // 读 gguf 头的架构，用来判断该用哪个引擎（读不到就留空，走 llama.cpp）
            let arch = script::read_gguf_meta(&path_str)
                .map(|g| g.arch)
                .unwrap_or_default();
            let model = LlamaModel {
                name: name.clone(),
                path: path_str.clone(),
                mmproj,
                port: port.to_string(),
                params: Default::default(),
                tuned: Default::default(),
                note: String::new(),
                engine: String::new(),
                arch,
            };
            self.model_store.upsert(model);
            added.push((name, path_str, port.to_string()));
        }

        if added.is_empty() {
            self.message = i18n::t("这些模型已经在库里了").to_string();
            return;
        }
        let _ = self.model_store.save();

        if added.len() > 1 || llama_dir.is_empty() {
            let names: Vec<String> = added
                .iter()
                .map(|(n, _, p)| format!("{}(:{})", n, p))
                .collect();
            self.message = crate::tf!("已添加 {}", names.join("、"));
            return;
        }

        // 单个且配置好了 llama.cpp：保持「添加即自动调优」
        let (name, path_str, port) = added.into_iter().next().unwrap();
        self.message = crate::tf!(
            "已添加 {}（端口 {}），正在自动调优（约 1~3 分钟）…",
            name,
            port
        );
        let llama = llama_dir.to_string();
        let handle = std::sync::Arc::new(std::sync::Mutex::new(None));
        let h2 = handle.clone();
        std::thread::spawn(move || {
            let res = script::auto_tune_model(&llama, &path_str);
            let mut g = h2.lock().unwrap();
            *g = res.map(|p| (name.clone(), p));
        });
        self.tune_result_handle = Some(handle);
    }

    fn library_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(i18n::t("管理本地模型")).strong());
        ui.label(
            egui::RichText::new(i18n::t("选 .gguf 文件 → 自动判断引擎 → 调优参数 → 一键启动，无需脚本")).weak(),
        );
        // 当前这台机器上 Strata 能接管哪些架构（每次启动探测一次，引擎更新后重启生效）
        let strata_archs = crate::system::strata_supported_archs();
        if !strata_archs.is_empty() {
            ui.label(
                egui::RichText::new(crate::tf!("Strata 可接管：{}", strata_archs.join(" / ")))
                    .weak()
                    .size(11.0),
            );
        }
        ui.add_space(8.0);

        // 检查 llama.cpp 路径是否已设置
        let llama_dir = {
            let d = script::llama_dir_resolved(&self.config.llama_path);
            if d.is_empty() {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 180, 60),
                    i18n::t("⚠ 找不到 llama.cpp：请在「设置」页指定路径，或建好 D:\\\\llama\\\\current.txt"),
                );
                ui.add_space(6.0);
                String::new()
            } else {
                d
            }
        };

        // 添加模型按钮
        let mut do_add = false;
        ui.horizontal(|ui| {
            if ui.add_sized([160.0, 32.0], egui::Button::new(i18n::t("添加模型"))).clicked() {
                do_add = true;
            }
            ui.label(egui::RichText::new(i18n::t("（选 .gguf 文件）")).weak());
        });
        ui.label(
            egui::RichText::new(i18n::t("可以把 .gguf 文件直接拖进这个窗口"))
                .weak()
                .size(11.0),
        );

        if do_add {
            if let Some(model_path) = pick_gguf_file() {
                self.add_models_from_paths(vec![model_path], &llama_dir);
            }
        }

        // 把 .gguf 文件拖进窗口就直接收下（只有停在「模型库」页时生效）
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("gguf"))
                        .unwrap_or(false)
                })
                .collect()
        });
        if !dropped.is_empty() {
            self.add_models_from_paths(dropped, &llama_dir);
        }
        ui.add_space(8.0);
        ui.separator();

        // 模型列表
        if self.model_store.models.is_empty() {
            ui.label(egui::RichText::new(i18n::t("（模型库为空，点「添加模型」）")).weak());
            return;
        }

        // 逐个展示模型
        let mut action_idx: Option<(usize, &'static str)> = None; // (索引, "start"/"stop"/"tune"/"delete")
        let mut idx = 0;
        while idx < self.model_store.models.len() {
            let m = &self.model_store.models[idx];
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&m.name).strong());
                    ui.label(egui::RichText::new(format!(":{}", m.port)).weak());
                });
                ui.label(egui::RichText::new(&m.path).weak().size(11.0));

                // 视觉状态
                let mmproj = script::find_mmproj(&m.path);
                let vision_supported = mmproj.is_some() || !m.mmproj.is_empty();
                let vision_text = if !m.mmproj.is_empty() {
                    egui::RichText::new(i18n::t("视觉 ✓"))
                        .color(egui::Color32::from_rgb(80, 200, 120))
                } else if vision_supported {
                    egui::RichText::new(i18n::t("视觉（可添加）"))
                        .color(egui::Color32::from_rgb(120, 170, 255))
                } else {
                    egui::RichText::new(i18n::t("不支持视觉")).weak()
                };
                ui.label(vision_text.size(11.0));

                // 参数摘要
                let p = &m.params;
                let summary = format!(
                    "ngl={} fa={} ctx={} threads={}",
                    if p.ngl.is_empty() { "-" } else { &p.ngl },
                    if p.fa.is_empty() { "-" } else { &p.fa },
                    if p.ctx.is_empty() { "-" } else { &p.ctx },
                    if p.threads.is_empty() { "-" } else { &p.threads },
                );
                ui.label(egui::RichText::new(summary).weak().size(11.0));

                ui.horizontal(|ui| {
                    if !llama_dir.is_empty() && ui.button(i18n::t("▶ 启动")).clicked() {
                        action_idx = Some((idx, "start"));
                    }
                    if ui.button(i18n::t("停止")).clicked() {
                        action_idx = Some((idx, "stop"));
                    }
                    if !llama_dir.is_empty() && ui.button(i18n::t("自动调优")).clicked() {
                        action_idx = Some((idx, "tune"));
                    }
                    // 视觉按钮：支持→可点，不支持→灰色禁用
                    if vision_supported {
                        if ui.button(i18n::t("添加视觉")).clicked() {
                            action_idx = Some((idx, "add_vision"));
                        }
                    } else {
                        ui.add_enabled(false, egui::Button::new(i18n::t("添加视觉")))
                            .on_hover_text(i18n::t("此模型不支持视觉（无 mmproj 文件）"));
                    }
                    if ui.button(i18n::t("删除")).clicked() {
                        action_idx = Some((idx, "delete"));
                    }
                });
            });
            ui.add_space(6.0);
            idx += 1;
        }

        // 处理动作
        if let Some((i, act)) = action_idx {
            let m = self.model_store.models[i].clone();
            match act {
                "start" => {
                    let eng = script::resolve_engine(&m);
                    if eng == "strata" {
                        let sb = self
                            .strata_slot
                            .lock()
                            .ok()
                            .and_then(|g| g.as_ref().map(|s| s.bin.clone()))
                            .unwrap_or_default();
                        self.message = script::start_strata_direct(
                            &sb,
                            &m,
                            self.lan_port_for(script::ScriptKind::Llama).as_deref(),
                        );
                    } else {
                        self.message = script::start_llama_direct(&llama_dir, &m, self.lan_port_for(script::ScriptKind::Llama).as_deref());
                    }
                }
                "stop" => {
                    self.message = script::stop_llama_direct(&m);
                }
                "tune" => {
                    use std::sync::{Arc, Mutex};
                    self.message = crate::tf!("正在对 {} 调优（约 1~3 分钟）…", m.name);
                    let llama = llama_dir.clone();
                    let model_path = m.path.clone();
                    let name = m.name.clone();
                    let handle = Arc::new(Mutex::new(None));
                    let h2 = handle.clone();
                    std::thread::spawn(move || {
                        let res = script::auto_tune_model(&llama, &model_path);
                        let mut guard = h2.lock().unwrap();
                        *guard = res.map(|p| (name.clone(), p));
                    });
                    self.tune_result_handle = Some(handle);
                }
                "delete" => {
                    self.model_store.remove(&m.name);
                    let _ = self.model_store.save();
                    self.message = crate::tf!("已删除 {}", m.name);
                }
                "add_vision" => {
                    // 自动找同目录 mmproj 文件并关联
                    if let Some(mmproj) = script::find_mmproj(&m.path) {
                        if let Some(existing) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
                            existing.mmproj = mmproj.clone();
                            let _ = self.model_store.save();
                            self.message = crate::tf!("已为 {} 添加视觉：{}", m.name, mmproj);
                        }
                    } else {
                        self.message = "未找到 mmproj 文件".to_string();
                    }
                }
                _ => {}
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // 关窗口时把还在跑的脚本/模型一起收掉。否则 cmd 黑框和 llama-server
        // 会留在后台：占着日志文件（清空按钮一直失败）、占着端口，下次启动还要手动清。
        for s in &self.scripts {
            if s.running {
                let _ = script::stop_script(s);
            }
        }
        #[cfg(target_os = "windows")]
        {
            let _ = crate::proc::hidden("taskkill")
                .args(["/F", "/IM", "llama-server.exe"])
                .output();
            let _ = crate::proc::hidden("taskkill")
                .args(["/F", "/IM", "strata.exe"])
                .output();
        }
        script::flush_usage();
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _probe = FrameProbe(std::time::Instant::now(), "update");
        if self.applied_top != self.config.always_on_top {
            self.applied_top = self.config.always_on_top;
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                if self.applied_top {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                },
            ));
        }
        self.frame_ms = ctx.input(|i| i.stable_dt) * 1000.0;
        // 顶部消息几秒后自动消失（「llama.cpp 已更新到 …」这类提示不该常驻）
        if self.message != self.message_seen {
            self.message_seen = self.message.clone();
            self.message_since = Some(std::time::Instant::now());
        }
        if let Some(t) = self.message_since {
            let window = if self.message_err {
                std::time::Duration::from_secs(15)
            } else {
                std::time::Duration::from_secs(5)
            };
            if t.elapsed() > window {
                self.message.clear();
                self.message_since = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        if !self.fonts_warmed {
            self.fonts_warmed = true;
            let mut names: Vec<String> = self
                .scripts
                .iter()
                .map(|s| format!("{} {}", s.num, s.name))
                .collect();
            for m in self.model_store.models.iter() {
                names.push(m.name.clone());
            }
            warm_up_fonts(ctx, &names);
        }
        // egui 是按需重绘的：没有输入事件就不会调用 update 一次，
        // 那样「每 3 秒刷新状态」的定时器永远不会到点。这里主动排一次重绘。
        ctx.request_repaint_after(std::time::Duration::from_secs(2));

        // 每 3 秒刷新一次状态（进程列表在后台线程探测，避免 PowerShell 冷启动卡 UI）
        if self.last_refresh.elapsed().as_secs() >= 3 {
            self.spawn_proc_probe(ctx);
            self.spawn_status_probe(ctx);
            self.refresh();
            self.last_refresh = std::time::Instant::now();
        }

        // 轮询 bench 结果
        if self.bench_running {
            self.poll_bench();
            ctx.request_repaint(); // bench 期间持续刷新
        }

        // 轮询模型库调优结果
        if self.tune_result_handle.is_some() {
            self.poll_tune_result();
            ctx.request_repaint();
        }

        // 轮询引擎下载进度：后台 PowerShell 写 engine-job.json，这里 0.5 秒读一次
        if self.engine_poll_at.elapsed().as_millis() >= 500 {
            self.engine_poll_at = std::time::Instant::now();
            let job = engine::read_job();
            if job.running || job.done {
                ctx.request_repaint_after(std::time::Duration::from_millis(400));
            }
            if job.done && job.ok && !self.engine_applied && !job.new_path.is_empty() {
                self.engine_applied = true;
                if job.kind == "llama" {
                    self.config.llama_path = job.new_path.clone();
                    self.message = crate::tf!("llama.cpp 已更新到 {}", job.version);
                } else if job.kind == "strata" {
                    self.config.strata_path = job.new_path.clone();
                    self.message = crate::tf!("Strata 已就绪：{}", job.version);
                }
                let _ = self.config.save();
                let _ = script::write_path_env_files(&script::LaunchPaths {
                    llama: self.config.llama_path.clone(),
                    sd: self.config.sd_path.clone(),
                    comfy: self.config.comfy_path.clone(),
                    strata: self.config.strata_path.clone(),
                    comfy_pure: self.config.comfy_pure,
                    open_browser: self.config.open_browser,
                });
                self.refresh();
            }
            if job.done && !job.ok {
                self.engine_applied = false;
            }
            self.engine_job = job;
        }

        let th = theme::Theme::from_ctx(ctx);
        egui::TopBottomPanel::top("top")
            .frame(
                egui::Frame::none()
                    .fill(th.surface)
                    .inner_margin(egui::Margin::symmetric(16.0, 9.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(3.0);
                    ui.add(
                        egui::Image::new((self.saya_logo.id(), egui::vec2(32.0, 32.0)))
                            .rounding(egui::Rounding::same(8.0)),
                    );
                    ui.add_space(7.0);
                    ui.label(egui::RichText::new(i18n::t("模型启动器")).size(17.0).strong());
                    ui.add_space(12.0);
                    theme::chip(ui, &crate::tf!("显存 {}", self.status.vram), th.text_weak);
                    theme::chip(ui, &self.status.temp, th.text_weak);
                    theme::chip(ui, &format!("GPU {}", self.status.util), th.text_weak);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !self.message.is_empty() {
                            ui.label(
                                egui::RichText::new(&self.message)
                                    .size(12.0)
                                    .color(if self.message_err { theme::ERR } else { theme::OK }),
                            );
                        }
                    });
                });
            });

        // 进程快照：列表里判断模型是否在跑要拿它核对模型文件名
        let procs_now = self.procs.lock().map(|g| g.clone()).unwrap_or_default();
        egui::SidePanel::left("list")
            .resizable(true)
            .default_width(320.0)
            .frame(
                egui::Frame::none()
                    .fill(th.bg)
                    .inner_margin(egui::Margin::symmetric(10.0, 8.0)),
            )
            .show(ctx, |ui| {
                // 设置入口固定在左下角：设置页越堆越多，占顶部 tab 会越来越挤
                egui::TopBottomPanel::bottom("side_settings")
                    .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 6.0)))
                    .show_inside(ui, |ui| {
                        let mut btn = egui::Button::new(
                            egui::RichText::new(i18n::t("设置")).size(13.0),
                        );
                        if self.tab == Tab::Settings {
                            btn = btn.fill(th.accent_soft);
                        }
                        if ui
                            .add_sized([ui.available_width(), 30.0], btn)
                            .on_hover_text(i18n::t("语言、主题、路径、局域网共享都在这里"))
                            .clicked()
                        {
                            self.tab = Tab::Settings;
                        }
                    });
                ui.add_space(4.0);
                // 分组过滤按钮
                ui.horizontal(|ui| {
                    filter_button(ui, i18n::t("全部"), Filter::All, &mut self.filter);
                    filter_button(ui, "llama", Filter::Kind(ScriptKind::Llama), &mut self.filter);
                    filter_button(ui, "strata", Filter::Kind(ScriptKind::Strata), &mut self.filter);
                    // 路径没指定、列表里也没这种条目时，标签就不占地方
                    let has_comfy = !self.config.comfy_path.is_empty()
                        || self.scripts.iter().any(|s| s.kind == ScriptKind::Sd);
                    if has_comfy {
                        filter_button(ui, "ComfyUI", Filter::Kind(ScriptKind::Sd), &mut self.filter);
                    }
                    let has_sd = !self.config.sd_path.is_empty()
                        || self.scripts.iter().any(|s| s.kind == ScriptKind::Diffusers);
                    if has_sd {
                        filter_button(ui, "SD", Filter::Kind(ScriptKind::Diffusers), &mut self.filter);
                    }
                });
                ui.separator();

                // 删除/导入按钮
                let mut do_delete = false;
                let mut do_import = false;
                ui.horizontal(|ui| {
                    if ui
                        .add(egui::Button::new(egui::RichText::new(i18n::t("删除选中")).size(12.0)))
                        .clicked()
                    {
                        do_delete = true;
                    }
                    if ui
                        .add(egui::Button::new(egui::RichText::new(i18n::t("导入脚本")).size(12.0)))
                        .clicked()
                    {
                        do_import = true;
                    }
                });

                if do_delete {
                    if let Some(sel) = self.selected.clone() {
                        match sel {
                            SelectedItem::Script(path) => {
                                if let Some(s) = self.scripts.iter().find(|x| &x.path == &path) {
                                    if s.running || s.loading {
                                        self.message = "模型在运行，先停止再删除".to_string();
                                    } else if let Err(e) = std::fs::remove_file(&s.path) {
                                        self.message = crate::tf!("删除失败：{}", e);
                                    } else {
                                        self.message = crate::tf!("已删除 {} 号脚本", s.num);
                                        self.selected = None;
                                        self.refresh();
                                    }
                                }
                            }
                            SelectedItem::Model(name) => {
                                self.model_store.remove(&name);
                                let _ = self.model_store.save();
                                self.message = crate::tf!("已删除模型 {}", name);
                                self.selected = None;
                            }
                        }
                    }
                }

                if do_import {
                    // 选脚本文件（Windows 是 .bat，Linux 是 .sh）
                    let picked = pick_sh_file();
                    if picked.is_none() {
                        self.message = "没有选择文件（或读取到的路径无效）".to_string();
                    }
                    if let Some(src) = picked {
                        if let Some(name) = src.file_name().and_then(|n| n.to_str()) {
                            // 按 @kind 归到 llama / strata / comfyui / sd 子目录
                            let kind = script::read_meta(&src, "@kind")
                                .as_deref()
                                .map(script::ScriptKind::from_str)
                                .unwrap_or(script::ScriptKind::Llama);
                            let root = script::scripts_dir();
                            let dir = root.join(script::kind_dir(kind));
                            let dst = dir.join(name);
                            let copied = std::fs::create_dir_all(&dir)
                                .and_then(|_| std::fs::copy(&src, &dst));
                            if let Err(e) = copied {
                                self.message = crate::tf!("导入失败（目标目录 {}）：{}", dir.display(), e);
                            } else {
                                // Linux 设可执行权限，Windows 无需
                                #[cfg(not(target_os = "windows"))]
                                let _ = std::fs::set_permissions(&dst, std::os::unix::fs::PermissionsExt::from_mode(0o755));
                                self.message = crate::tf!("已导入 {}（{}）", name, dir.display());
                                self.refresh();
                            }
                        }
                    }
                }

                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut to_select: Option<SelectedItem> = None;
                    let mut commit_edit: Option<SelectedItem> = None;

                    // 第一段：脚本条目
                    // 选了「全部」时用引擎分组标题代替大标题，避免「脚本 / llama」两级跳。
                    let all_scripts = self.scripts.clone();
                    // 按引擎分组（对应 scripts/ 下的 llama、strata、comfyui、sd 子目录）。
                    // 选了具体标签时就只剩一组，不再重复画分组标题。
                    let grouped = matches!(self.filter, Filter::All);
                    let kind_order = [
                        script::ScriptKind::Llama,
                        script::ScriptKind::Strata,
                        script::ScriptKind::Sd,
                        script::ScriptKind::Diffusers,
                    ];
                    let groups: Vec<Option<script::ScriptKind>> = if grouped {
                        kind_order.iter().map(|k| Some(*k)).collect()
                    } else {
                        vec![None]
                    };
                    for kind_opt in groups {
                        let rows: Vec<&script::ModelScript> = all_scripts
                            .iter()
                            .filter(|s| kind_opt.map(|k| s.kind == k).unwrap_or(true))
                            .filter(|s| match self.filter {
                                Filter::Kind(k) => s.kind == k,
                                _ => true,
                            })
                            .collect();
                        if rows.is_empty() {
                            continue;
                        }
                        if grouped {
                            if let Some(k) = kind_opt {
                                theme::section(ui, k.label());
                            }
                        }
                        for s in rows {
                        let item = SelectedItem::Script(s.path.clone());
                        // 正在原地改名：用输入框顶掉这一行
                        if self.editing.as_ref() == Some(&item) {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.editing_buf)
                                    .desired_width(ui.available_width() - 12.0),
                            );
                            if self.edit_focus {
                                resp.request_focus();
                                self.edit_focus = false;
                                continue;
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                self.editing = None;
                            } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) || resp.lost_focus() {
                                commit_edit = Some(item.clone());
                            }
                            continue;
                        }
                        let is_sel = matches!(&self.selected, Some(SelectedItem::Script(p)) if p == &s.path);
                        let (dot, color) = if s.running {
                            ("●", egui::Color32::from_rgb(70, 200, 120))
                        } else if s.loading {
                            ("◐", egui::Color32::from_rgb(230, 180, 60))
                        } else {
                            ("○", egui::Color32::from_rgb(150, 150, 150))
                        };
                        let _ = dot;
                        let no = format!("{}{}", script::no_prefix(s.kind), s.num);
                        let resp = theme::list_row(
                            ui,
                            &no,
                            &s.name,
                            &format!(":{}", s.port),
                            color,
                            is_sel,
                            s.running,
                        );
                        if resp.clicked() {
                            to_select = Some(SelectedItem::Script(s.path.clone()));
                            let now = std::time::Instant::now();
                            let dbl = matches!(
                                &self.last_click,
                                Some((prev, t)) if prev == &item
                                    && now.duration_since(*t) < std::time::Duration::from_millis(500)
                            );
                            if dbl {
                                self.editing = Some(item.clone());
                                self.editing_buf = s.name.clone();
                                self.edit_focus = true;
                                self.last_click = None;
                            } else {
                                self.last_click = Some((item.clone(), now));
                            }
                        }
                    }

                    }

                    // 第二段：模型库模型（只在「全部」或「llama」过滤下显示）
                    if !self.model_store.models.is_empty() {
                        let show = matches!(self.filter, Filter::All | Filter::Kind(ScriptKind::Llama));
                        if show {
                            ui.add_space(6.0);
                            theme::section(ui, i18n::t("模型库"));
                            let models = self.model_store.models.clone();
                            for m in models.iter() {
                                let item = SelectedItem::Model(m.name.clone());
                                if self.editing.as_ref() == Some(&item) {
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut self.editing_buf)
                                            .desired_width(ui.available_width() - 12.0),
                                    );
                                    if self.edit_focus {
                                        resp.request_focus();
                                        self.edit_focus = false;
                                        continue;
                                    }
                                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                        self.editing = None;
                                    } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) || resp.lost_focus() {
                                        commit_edit = Some(item.clone());
                                    }
                                    continue;
                                }
                                let is_sel = matches!(&self.selected, Some(SelectedItem::Model(n)) if n == &m.name);
                                // 局域网共享时实际端口可能被换掉，优先用它
                                let mport_owned = script::port_override_for(&format!("m:{}", m.name))
                                    .unwrap_or_else(|| if m.port.is_empty() { script::model_default_port(m).to_string() } else { m.port.clone() });
                                let mport = &mport_owned;
                                let running = script::model_running(m, &procs_now);
                                let (dot, dot_color) = if running {
                                    ("●", egui::Color32::from_rgb(150, 240, 190))
                                } else {
                                    ("○", egui::Color32::from_rgb(200, 180, 255))
                                };
                                let _ = dot;
                                let resp = theme::list_row(
                                    ui,
                                    "",
                                    &m.name,
                                    &format!(":{}", mport),
                                    dot_color,
                                    is_sel,
                                    running,
                                );
                                if resp.clicked() {
                                    to_select = Some(SelectedItem::Model(m.name.clone()));
                                    let now = std::time::Instant::now();
                                    let dbl = matches!(
                                        &self.last_click,
                                        Some((prev, t)) if prev == &item
                                            && now.duration_since(*t) < std::time::Duration::from_millis(500)
                                    );
                                    if dbl {
                                        self.editing = Some(item.clone());
                                        self.editing_buf = m.name.clone();
                                        self.edit_focus = true;
                                        self.last_click = None;
                                    } else {
                                        self.last_click = Some((item.clone(), now));
                                    }
                                }
                            }
                        }
                    }

                    if let Some(n) = to_select {
                        self.selected = Some(n);
                    }
                    if let Some(item) = commit_edit {
                        let new = self.editing_buf.trim().to_string();
                        self.editing = None;
                        match &item {
                            SelectedItem::Model(old) => {
                                if self.model_store.rename(old, &new) {
                                    let _ = self.model_store.save();
                                    if matches!(&self.selected, Some(SelectedItem::Model(n)) if n == old) {
                                        self.selected = Some(SelectedItem::Model(new.clone()));
                                    }
                                    self.edit_key = None;
                                    self.message = crate::tf!("已改名为 {}", new);
                                } else {
                                    self.message = "改名失败：名字为空或重名".to_string();
                                }
                            }
                            SelectedItem::Script(path) => {
                                if new.is_empty() {
                                    self.message = "名字不能为空".to_string();
                                } else if let Some(sc) = self.scripts.iter().find(|x| &x.path == path) {
                                    match script::set_meta(&sc.path, "@name", &new) {
                                        Ok(_) => {
                                            self.message = crate::tf!("已改名为 {}", new);
                                            self.refresh();
                                        }
                                        Err(e) => self.message = crate::tf!("改名失败：{}", e),
                                    }
                                }
                            }
                        }
                    }

                    // 当前筛选下没有脚本时给个提示，避免以为脚本丢了
                    if self.filter != Filter::All {
                        let n = self
                            .scripts
                            .iter()
                            .filter(|s| matches!(self.filter, Filter::Kind(k) if s.kind == k))
                            .count();
                        if n == 0 {
                            ui.add_space(14.0);
                            ui.label(
                                egui::RichText::new(i18n::t("这个筛选下没有脚本"))
                                    .size(12.0)
                                    .color(th.text_weak),
                            );
                            ui.label(
                                egui::RichText::new(i18n::t("点上面的「全部」看全部脚本"))
                                    .size(11.0)
                                    .color(th.text_weak),
                            );
                        }
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(th.surface)
                    .inner_margin(egui::Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
            // 闭包里构造的 LaunchPaths 要带出去给「先停后起」用
            let mut switch_paths: Option<script::LaunchPaths> = None;
            let mut action: Option<String> = None;
            // 这一帧点了「启动」的脚本路径（只给 launching 用）
            let mut start_key: Option<std::path::PathBuf> = None;
            // 启动失败的那一条：必须从 launching 里拿掉，否则会被当成「加载中」
            let mut start_fail: Option<std::path::PathBuf> = None;
            // 启动操作的返回消息（成功绿 / 失败红分开显示）
            let mut start_msg: Option<(String, bool)> = None;
            // 这一帧点了「切换到此」的脚本名：先停其它 running，再起它
            let mut switch_to: Option<String> = None;

            // 全局 tab 栏（设置页/模型库不依赖选中模型）
            // 「调参」只对 llama 脚本有意义（ctx/ngl/fa 那一套是 llama-server 的参数）：
            // ComfyUI / SD / Strata 没有这些参数可填，显示出来只会是空的，干脆不画。
            let tune_ok = if self.selected_model().is_some() {
                true
            } else {
                self.selected_script()
                    .map(|s| {
                        matches!(
                            s.kind,
                            ScriptKind::Llama
                                | ScriptKind::Sd
                                | ScriptKind::Diffusers
                                | ScriptKind::Strata
                        )
                    })
                    .unwrap_or(false)
            };
            if !tune_ok && self.tab == Tab::Tune {
                self.tab = Tab::Detail;
            }
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (Tab::Detail, i18n::t("详情")),
                    (Tab::Tune, i18n::t("调参")),
                    (Tab::Log, i18n::t("日志/速度")),
                    (Tab::Usage, i18n::t("用量")),
                    (Tab::Library, i18n::t("模型库")),
                    (Tab::About, i18n::t("关于")),
                ] {
                    if tab == Tab::Tune && !tune_ok {
                        continue;
                    }
                    if theme::pill(ui, label, self.tab == tab).clicked() {
                        self.tab = tab;
                    }
                }
            });
            ui.add_space(6.0);

            if self.tab == Tab::Settings {
                let t0 = std::time::Instant::now();
                self.settings_tab(ui);
                dbg_slow("settings_tab", t0);
                return;
            }
            if self.tab == Tab::Library {
                let t0 = std::time::Instant::now();
                self.library_tab(ui);
                dbg_slow("library_tab", t0);
                return;
            }
            if self.tab == Tab::About {
                self.about_tab(ui);
                return;
            }

            if let Some(s) = self.selected_script() {
                let no = format!("{}{}", script::no_prefix(s.kind), s.num);
                ui.label(
                    egui::RichText::new(crate::tf!("{} 号 · {}", no, s.name))
                        .size(20.0)
                        .strong(),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "{} · 端口 {}",
                        s.kind.label(),
                        s.port,
                    ))
                    .weak(),
                );
                ui.add_space(8.0);

                // 状态卡片
                ui.horizontal(|ui| {
                    let (state, sc) = if s.running {
                        (i18n::t("运行中"), egui::Color32::from_rgb(70, 200, 120))
                    } else if s.loading {
                        ("加载中…", egui::Color32::from_rgb(230, 180, 60))
                    } else {
                        (i18n::t("已停止"), egui::Color32::from_rgb(150, 150, 150))
                    };
                    status_card(ui, i18n::t("状态"), state, sc);
                    status_card(ui, i18n::t("端口"), &format!(":{}", s.port), egui::Color32::WHITE);
                    status_card(ui, i18n::t("显存"), &self.status.vram, egui::Color32::WHITE);
                    status_card(ui, i18n::t("温度"), &self.status.temp, egui::Color32::WHITE);
                    status_card(ui, "GPU", &self.status.util, egui::Color32::WHITE);
                });

                // 运行时指标（状态下方一排小方块，一直显示，无数据 -/-）
                // llama 从日志字段解析；strata 走 `strata monitor --once --json`。
                if s.kind == ScriptKind::Strata && (s.running || s.loading) {
                    self.spawn_strata_probe(ui.ctx(), &s);
                    let snap = self
                        .strata_cache
                        .lock()
                        .ok()
                        .and_then(|g| (*g).clone())
                        .unwrap_or_default();
                    let dash = "-/-".to_string();
                    let pv = snap
                        .prefill_tok_s
                        .map(|v| format!("{:.1} t/s", v))
                        .unwrap_or_else(|| dash.clone());
                    let ev = snap
                        .answer_tok_s
                        .map(|v| format!("{:.1} t/s", v))
                        .unwrap_or_else(|| dash.clone());
                    let ctx_s = snap
                        .context
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| dash.clone());
                    let occ = match (snap.held_tokens, snap.context) {
                        (Some(h), Some(c)) if c > 0 => {
                            format!("{:.0}%", (h as f64 / c as f64) * 100.0)
                        }
                        _ => dash.clone(),
                    };
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        status_card(ui, i18n::t("预填速度"), &pv, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("解码速度"), &ev, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("上下文占用"), &occ, egui::Color32::from_rgb(120, 170, 255));
                        status_card(ui, i18n::t("上下文"), &ctx_s, egui::Color32::from_rgb(200, 160, 255));
                    });
                    ui.add_space(6.0);
                    if ui.button(i18n::t("复制 API Token")).clicked() {
                        let fixed = script::read_meta(&s.path, "@api_key").unwrap_or_default();
                        let got = if !fixed.trim().is_empty() {
                            Some(fixed.trim().to_string())
                        } else {
                            script::strata_api_key(&s)
                        };
                        match got {
                            Some(k) => {
                                ui.ctx().copy_text(k.clone());
                                self.message = crate::tf!("已复制 API Token：{}", k);
                            }
                            None => {
                                self.message = "取不到 API Token：该模型还没启动过（或脚本里没有 --save-preset），先启动模型再复制".to_string()
                            }
                        }
                    }
                } else if s.kind == ScriptKind::Llama {
                    let stats = script::extract_stats(&self.log_cache);
                    let dash = "-/-".to_string();
                    let pv = if stats.prompt_speed.is_empty() { &dash } else { &stats.prompt_speed };
                    let ev = if stats.eval_speed.is_empty() { &dash } else { &stats.eval_speed };
                    let da = if stats.draft_accept.is_empty() { &dash } else { &stats.draft_accept };
                    let kv = if stats.kv_ctx.is_empty() { &dash } else { &stats.kv_ctx };
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        status_card(ui, i18n::t("预填速度"), pv, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("解码速度"), ev, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("草稿接受率"), da, egui::Color32::from_rgb(120, 170, 255));
                        status_card(ui, i18n::t("KV 缓存"), kv, egui::Color32::from_rgb(200, 160, 255));
                    });
                }

                ui.add_space(12.0);

                // 操作按钮（加大）
                let paths = script::LaunchPaths {
                    llama: script::llama_dir_resolved(&self.config.llama_path),
                    sd: self.config.sd_path.clone(),
                    comfy: self.config.comfy_path.clone(),
                    strata: self.config.strata_path.clone(),
                    comfy_pure: self.config.comfy_pure,
                    open_browser: self.config.open_browser,
                };
                switch_paths = Some(paths.clone());
                ui.horizontal(|ui| {
                    if s.running || s.loading {
                        if ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("停止"))).clicked() {
                            let stop_key = script::script_key(&s);
                            self.launching.remove(&stop_key);
                            if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == &stop_key) {
                                self.last_launch = None;
                            }
                            action = Some(script::stop_script(&s));
                        }
                        if s.running && ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("打开网页"))).clicked() {
                            // 直接开服务自己带的网页（ComfyUI 是它的前端，llama/strata 是内置页），
                            // 不再用程序内置的 chat.html
                            open_in_browser(&comfy_url_with_workflow(&s));
                        }
                    } else {
                        if ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("▶ 启动"))).clicked() {
                            let res = script::start_script(&s, &self.scripts, &paths, self.lan_port_for(s.kind).as_deref());
                            let failed = res.is_err();
                            if failed {
                                start_fail = Some(s.path.clone());
                            } else {
                                start_key = Some(s.path.clone());
                            }
                            start_msg = Some((res.unwrap_or_else(|e| e), failed));
                        }
                    }
                    if ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("切换到此"))).clicked() {
                        // 真正的「先停别的、只留它」在闭包外面做（这里借不到 self.scripts 的写权限）
                        switch_to = Some(s.name.clone());
                    }
                    // 出图类脚本：直接开它的出图文件夹
                    if matches!(s.kind, script::ScriptKind::Sd | script::ScriptKind::Diffusers) {
                        let out_dir = script::resolve_output_dir(
                            &self.config.comfy_path,
                            &self.config.output_path,
                        );
                        if ui
                            .add_sized([130.0, 40.0], egui::Button::new(i18n::t("出图文件夹")))
                            .on_hover_text(if out_dir.is_empty() {
                                "先在设置里填 ComfyUI 目录，或指定出图目录".to_string()
                            } else {
                                out_dir.clone()
                            })
                            .clicked()
                        {
                            action = Some(script::open_folder(&out_dir));
                        }
                    }
                });

                ui.add_space(8.0);

                // 右侧底部固定条：左「运行中状态」，右「一键停止」。
                egui::TopBottomPanel::bottom("runbar")
                    .frame(egui::Frame::none())
                    .show_inside(ui, |ui| {
                        if self.scripts.iter().any(|s| s.running || s.loading) {
                            ui.horizontal(|ui| {
                                if let Some(s) = self.scripts.iter().find(|s| s.running || s.loading) {
                                    let kind = match s.kind {
                                        script::ScriptKind::Llama => "llamacpp",
                                        script::ScriptKind::Strata => "strata",
                                        script::ScriptKind::Sd => "sd",
                                        script::ScriptKind::Diffusers => "diffusers",
                                    };
                                    let label = egui::RichText::new(format!("{} | {}", kind, s.name))
                                        .size(15.0)
                                        .color(egui::Color32::from_rgb(190, 190, 200));
                                    let resp = ui
                                        .add(egui::Label::new(label).sense(egui::Sense::click()))
                                        .on_hover_text("点击复制模型名");
                                    if resp.clicked() {
                                        ui.ctx().copy_text(s.name.clone());
                                        self.message = "已复制模型名".to_string();
                                        self.message_err = false;
                                    }
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_sized(
                                                [130.0, 30.0],
                                                egui::Button::new(
                                                    egui::RichText::new("■ 一键停止")
                                                        .color(egui::Color32::from_rgb(255, 92, 92)),
                                                )
                                                .fill(egui::Color32::from_rgb(36, 18, 18)),
                                            )
                                            .clicked()
                                        {
                                            let mut n = 0usize;
                                            for s in &self.scripts {
                                                if s.running || s.loading {
                                                    script::stop_script(s);
                                                    n += 1;
                                                }
                                            }
                                            for m in &self.model_store.models {
                                                script::stop_llama_direct(m);
                                            }
                                            self.launching.clear();
                                            self.last_launch = None;
                                            self.tab = Tab::Detail;
                                            self.message = if n == 0 {
                                                "没有正在运行的模型".to_string()
                                            } else {
                                                crate::tf!("已停止 {} 个运行中的模型", n)
                                            };
                                            self.message_err = false;
                                        }
                                    },
                                );
                            });
                        }
                    });

                match self.tab {
                    Tab::About => {}
                    Tab::Detail => {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            // 接口地址（点击复制）
                            let api_suffix = if s.kind == ScriptKind::Sd { "/" } else { "/v1" };
                            let api_url = format!("http://127.0.0.1:{}{}", s.port, api_suffix);
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(i18n::t("接口地址")).weak());
                                if ui
                                    .selectable_label(false, egui::RichText::new(&api_url).color(egui::Color32::from_rgb(120, 170, 255)))
                                    .on_hover_text(i18n::t("点击复制"))
                                    .clicked()
                                {
                                    ui.output_mut(|o| o.copied_text = api_url.clone());
                                    self.message = crate::tf!("已复制 {}", api_url);
                                }
                            });
                            if self.config.lan_share {
                                if let Some(ip) = self.lan_ips.first() {
                                    let lp = self
                                        .lan_port_for(s.kind)
                                        .unwrap_or_else(|| s.port.clone());
                                    let lan_url = format!("http://{}:{}{}", ip, lp, api_suffix);
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(i18n::t("局域网")).weak());
                                        if ui
                                            .selectable_label(
                                                false,
                                                egui::RichText::new(&lan_url)
                                                    .color(egui::Color32::from_rgb(120, 170, 255)),
                                            )
                                            .on_hover_text(i18n::t("点击复制"))
                                            .clicked()
                                        {
                                            ui.output_mut(|o| o.copied_text = lan_url.clone());
                                            self.message = crate::tf!("已复制 {}", lan_url);
                                        }
                                    });
                                }
                            }

                            if ui.button(i18n::t("改名")).clicked() {
                                self.editing = Some(SelectedItem::Script(s.path.clone()));
                                self.editing_buf = s.name.clone();
                                self.edit_focus = true;
                                self.filter = Filter::All;
                            }

                            // 端口修改
                            let mut new_port = s.port.clone();
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(i18n::t("端口")).weak());
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut new_port)
                                        .desired_width(80.0),
                                );
                                let mut do_save_port = false;
                                if ui.button(i18n::t("保存端口")).clicked() {
                                    do_save_port = true;
                                }
                                // 回车也保存
                                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    do_save_port = true;
                                }
                                if do_save_port {
                                    let content = s.read_content();
                                    let new_content = script::update_port(&content, new_port.trim());
                                    match s.write_content(&new_content) {
                                        Ok(_) => {
                                            self.message = crate::tf!("端口已改为 {}，下次启动生效", new_port.trim());
                                            self.refresh();
                                        }
                                        Err(e) => self.message = crate::tf!("保存失败：{}", e),
                                    }
                                }
                            });

                            ui.separator();

                            for (k, v) in s.details() {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(k).weak());
                                    ui.monospace(v);
                                });
                            }
                            if !s.model_files.is_empty() {
                                ui.separator();
                                ui.label(egui::RichText::new(i18n::t("模型文件")).weak());
                                for m in &s.model_files {
                                    ui.monospace(m);
                                }
                            }

                            // 备注（写回脚本的 # @note / rem @note）
                            ui.separator();
                            let note_key = format!("s:{}", s.num);
                            if self.edit_key.as_deref() != Some(note_key.as_str()) {
                                self.edit_key = Some(note_key.clone());
                                self.edit_note = script::read_meta(&s.path, "@note").unwrap_or_default();
                            }
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(i18n::t("备注")).weak());
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.edit_note)
                                        .desired_rows(2)
                                        .desired_width(430.0),
                                );
                            });
                            if ui.button(i18n::t("保存备注")).clicked() {
                                match script::set_meta(&s.path, "@note", &self.edit_note) {
                                    Ok(_) => self.message = "备注已保存".to_string(),
                                    Err(e) => self.message = crate::tf!("保存失败：{}", e),
                                }
                            }
                        });
                    }
                    Tab::Tune => {
                        if s.kind == ScriptKind::Strata {
                            self.strata_tab(ui, &s);
                        } else if s.kind == ScriptKind::Llama {
                            if let Some(bench_s) = self.tune_tab(ui, &s) {
                                self.start_bench(bench_s);
                            }
                        } else {
                            // ComfyUI / SD：参数是 main.py 的，写到 @comfy_args，启动时追加
                            if let Some(args) = self.comfy_tab(ui, &s) {
                                match script::set_meta(&s.path, "@comfy_args", &args) {
                                    Ok(_) => {
                                        self.message = if args.trim().is_empty() {
                                            "已清空 ComfyUI 参数".to_string()
                                        } else {
                                            crate::tf!("已保存 ComfyUI 参数：{}", args)
                                        }
                                    }
                                    Err(e) => self.message = crate::tf!("保存失败：{}", e),
                                }
                            }
                        }
                    }
                    Tab::Log => {
                        self.log_tab(ui, &s);
                    }
                    Tab::Usage => {
                        self.usage_tab(ui, &s.port);
                    }
                    Tab::Settings => {
                        self.settings_tab(ui);
                    }
                    Tab::Library => {
                        self.library_tab(ui);
                    }
                }
            } else if let Some(m) = self.selected_model() {
                // 选中模型库模型：和脚本一样有状态卡 / 指标 / 调参
                ui.label(egui::RichText::new(&m.name).size(20.0).strong());
                let mport = script::port_override_for(&format!("m:{}", m.name))
                    .unwrap_or_else(|| if m.port.is_empty() { script::model_default_port(&m).to_string() } else { m.port.clone() });
                let mrunning = script::model_running(&m, &procs_now);
                ui.label(egui::RichText::new(crate::tf!("llama · 端口 {}", mport)).weak());
                ui.add_space(8.0);

                // 状态卡片（和脚本详情一致）
                ui.horizontal(|ui| {
                    let (state, sc) = if mrunning {
                        (i18n::t("运行中"), egui::Color32::from_rgb(70, 200, 120))
                    } else {
                        (i18n::t("已停止"), egui::Color32::from_rgb(150, 150, 150))
                    };
                    status_card(ui, i18n::t("状态"), state, sc);
                    status_card(ui, i18n::t("端口"), &format!(":{}", mport), egui::Color32::WHITE);
                    status_card(ui, i18n::t("显存"), &self.status.vram, egui::Color32::WHITE);
                    status_card(ui, i18n::t("温度"), &self.status.temp, egui::Color32::WHITE);
                    status_card(ui, "GPU", &self.status.util, egui::Color32::WHITE);
                });

                // 运行时指标（预填 / 解码 / 草稿接受率 / KV）
                {
                    let stats = script::extract_stats(&self.log_cache);
                    let dash = "-/-".to_string();
                    let pv = if stats.prompt_speed.is_empty() { &dash } else { &stats.prompt_speed };
                    let ev = if stats.eval_speed.is_empty() { &dash } else { &stats.eval_speed };
                    let da = if stats.draft_accept.is_empty() { &dash } else { &stats.draft_accept };
                    let kv = if stats.kv_ctx.is_empty() { &dash } else { &stats.kv_ctx };
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        status_card(ui, i18n::t("预填速度"), pv, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("解码速度"), ev, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("草稿接受率"), da, egui::Color32::from_rgb(120, 170, 255));
                        status_card(ui, i18n::t("KV 缓存"), kv, egui::Color32::from_rgb(200, 160, 255));
                    });
                }

                ui.add_space(10.0);

                let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                ui.horizontal(|ui| {
                    if !llama_dir.is_empty()
                        && !mrunning
                        && ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("▶ 启动"))).clicked()
                    {
                        let eng = script::resolve_engine(&m);
                        if eng == "strata" {
                            let sb = self
                                .strata_slot
                                .lock()
                                .ok()
                                .and_then(|g| g.as_ref().map(|s| s.bin.clone()))
                                .unwrap_or_default();
                            action = Some(script::start_strata_direct(
                                &sb,
                                &m,
                                self.lan_port_for(script::ScriptKind::Llama).as_deref(),
                            ));
                        } else {
                            action = Some(script::start_llama_direct(&llama_dir, &m, self.lan_port_for(script::ScriptKind::Llama).as_deref()));
                        }
                    }
                    if mrunning && ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("停止"))).clicked() {
                        action = Some(script::stop_llama_direct(&m));
                    }
                    if ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("打开网页"))).clicked() {
                        open_in_browser(&format!("http://127.0.0.1:{}/", mport));
                    }
                    if !llama_dir.is_empty()
                        && ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("自动调优"))).clicked()
                    {
                        let llama = llama_dir.clone();
                        let model_path = m.path.clone();
                        let name = m.name.clone();
                        self.message = crate::tf!("正在对 {} 调优（约 1~3 分钟）…", name);
                        let handle = std::sync::Arc::new(std::sync::Mutex::new(None));
                        let h2 = handle.clone();
                        std::thread::spawn(move || {
                            let res = script::auto_tune_model(&llama, &model_path);
                            let mut g = h2.lock().unwrap();
                            *g = res.map(|p| (name.clone(), p));
                        });
                        self.tune_result_handle = Some(handle);
                    }
                });

                ui.add_space(8.0);

                if self.tab == Tab::Tune {
                    self.model_tune_tab(ui, &m);
                } else if self.tab == Tab::Log {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.log_show_launch, false, i18n::t("运行日志"));
                        ui.selectable_value(&mut self.log_show_launch, true, i18n::t("操作记录"));
                        ui.separator();
                        if ui.button(i18n::t("刷新日志")).clicked() {
                            self.log_cache = script::read_model_log_tail(&m, 200);
                        }
                        if ui.button(i18n::t("清空日志")).clicked() {
                            if script::clear_model_log(&m) {
                                self.log_cache.clear();
                                self.message = i18n::t("日志已清空").to_string();
                            } else {
                                self.message = i18n::t("日志被占用，等模型停稳再清").to_string();
                            }
                        }
                        ui.label(egui::RichText::new(i18n::t("日志文件")).weak());
                        ui.monospace(script::model_log_path_display(&m));
                    });
                    // 用满剩余高度：日志短的时候也不会在下方留一大块空白
                    let log_height = ui.available_height().max(120.0);
                    egui::ScrollArea::vertical()
                        .max_height(log_height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                        if self.log_show_launch {
                            if self.launch_log.is_empty() {
                                ui.label(egui::RichText::new(i18n::t("还没有启动记录")).weak());
                            } else {
                                for line in &self.launch_log {
                                    ui.monospace(egui::RichText::new(line).size(11.0));
                                }
                            }
                        } else {
                            let text = if self.log_cache.is_empty() {
                                "（暂无日志，启动模型后写入）".to_string()
                            } else {
                                self.log_cache.clone()
                            };
                            ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(11.0)));
                        }
                    });
                } else if self.tab == Tab::Usage {
                    self.usage_tab(ui, &mport);
                } else {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        // key 里带上生效参数：调优/保存后 params 变了就重新预填，
                        // 用户手动改输入框不会动 params，所以不会被打断。
                        let key = format!(
                            "m:{}|{}|{}|{}|{}|{}|{}",
                            m.name,
                            m.params.ctx,
                            m.params.ngl,
                            m.params.fa,
                            m.params.threads,
                            m.params.batch,
                            m.params.parallel
                        );
                        if self.edit_key.as_deref() != Some(key.as_str()) {
                            self.edit_key = Some(key.clone());
                            self.edit_path = m.path.clone();
                            self.edit_port = mport.clone();
                            self.edit_note = m.note.clone();
                            self.m_edit = m.params.clone();
                        }

                        // 接口地址（点击复制）
                        let api_url = format!("http://127.0.0.1:{}/v1", mport);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("接口地址")).weak());
                            if ui
                                .selectable_label(
                                    false,
                                    egui::RichText::new(&api_url)
                                        .color(egui::Color32::from_rgb(120, 170, 255)),
                                )
                                .on_hover_text(i18n::t("点击复制"))
                                .clicked()
                            {
                                ui.output_mut(|o| o.copied_text = api_url.clone());
                                self.message = crate::tf!("已复制 {}", api_url);
                            }
                        });
                        if ui.button(i18n::t("改名")).clicked() {
                            self.editing = Some(SelectedItem::Model(m.name.clone()));
                            self.editing_buf = m.name.clone();
                            self.edit_focus = true;
                            self.filter = Filter::All;
                        }

                        ui.separator();

                        // 引擎选择：自动按 gguf 架构判断，也可以手动钉死
                        let mut engine_pick: Option<String> = None;
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("引擎")).weak());
                            let cur = m.engine.clone();
                            for (val, label) in
                                [("", i18n::t("自动")), ("llama", "llama.cpp"), ("strata", "Strata")]
                            {
                                if theme::pill(ui, label, cur == val).clicked() {
                                    engine_pick = Some(val.to_string());
                                }
                            }
                            let resolved = script::resolve_engine(&m);
                            let shown = if resolved == "strata" { "Strata" } else { "llama.cpp" };
                            let why = if m.engine.is_empty() {
                                if m.arch.is_empty() {
                                    crate::tf!("实际用 {}（架构未知）", shown)
                                } else {
                                    crate::tf!("实际用 {}（架构 {}）", shown, m.arch)
                                }
                            } else {
                                crate::tf!("已手动指定 {}", shown)
                            };
                            ui.label(egui::RichText::new(why).weak().size(11.0));
                        });
                        if let Some(v) = engine_pick {
                            if let Some(entry) =
                                self.model_store.models.iter_mut().find(|x| x.name == m.name)
                            {
                                entry.engine = v.clone();
                            }
                            let _ = self.model_store.save();
                            let shown = match v.as_str() {
                                "llama" => "llama.cpp",
                                "strata" => "Strata",
                                _ => i18n::t("自动"),
                            };
                            self.message = crate::tf!("{} 的引擎已设为 {}", m.name, shown);
                        }
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("端口")).weak());
                            ui.add(egui::TextEdit::singleline(&mut self.edit_port).desired_width(80.0));
                        });
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("模型路径")).weak());
                            ui.add(egui::TextEdit::singleline(&mut self.edit_path).desired_width(520.0));
                            if ui.button(i18n::t("浏览…")).clicked() {
                                if let Some(p) = pick_gguf_file() {
                                    self.edit_path = p.display().to_string();
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("备注")).weak());
                            ui.add(
                                egui::TextEdit::multiline(&mut self.edit_note)
                                    .desired_rows(2)
                                    .desired_width(430.0),
                            );
                        });
                        if !m.mmproj.is_empty() {
                            ui.label(
                                egui::RichText::new(crate::tf!("视觉 mmproj：{}", m.mmproj))
                                    .weak()
                                    .size(11.0),
                            );
                        }

                        ui.separator();
                        ui.label(egui::RichText::new(i18n::t("启动参数（改完点保存，下次启动生效）")).weak());
                        egui::Grid::new("model_param_grid")
                            .num_columns(3)
                            .spacing([12.0, 8.0])
                            .show(ui, |ui| {
                                let t = m.tuned.clone();
                                param_row(ui, "上下文 ctx", &mut self.m_edit.ctx, "如 8192", &t.ctx);
                                param_row(ui, "GPU 层数 ngl", &mut self.m_edit.ngl, "如 99", &t.ngl);
                                param_row(ui, "KV 类型 fa", &mut self.m_edit.fa, "on / off", &t.fa);
                                param_row(ui, "线程数 threads", &mut self.m_edit.threads, "如 12", &t.threads);
                                param_row(ui, "批大小 batch", &mut self.m_edit.batch, "如 2048", &t.batch);
                                param_row(ui, "并发 parallel", &mut self.m_edit.parallel, "如 1", &t.parallel);
                            });

                        // 额外参数用多行框：参数多了能换行，不会被遮住
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(i18n::t("额外参数")).weak());
                        ui.add(
                            egui::TextEdit::multiline(&mut self.m_edit.extra)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .hint_text("如 --jinja --temp 0.7 --no-mmap\n可以换行写，也可以一次填很多个"),
                        );
                        ui.label(
                            egui::RichText::new(
                                "整段原样追加到 llama-server 命令行最后；换行当空格处理，后面的参数覆盖前面的",
                            )
                            .weak()
                            .size(11.0),
                        );

                        ui.add_space(8.0);
                        if ui.button(i18n::t("保存修改")).clicked() {
                            let np = self.edit_port.trim().to_string();
                            let npath = self.edit_path.trim().to_string();
                            let nnote = self.edit_note.clone();
                            let nparams = self.m_edit.clone();
                            if let Some(entry) =
                                self.model_store.models.iter_mut().find(|x| x.name == m.name)
                            {
                                entry.port = np.clone();
                                entry.path = npath.clone();
                                entry.note = nnote.clone();
                                entry.params = nparams;
                            }
                            let _ = self.model_store.save();
                            self.edit_key = None;
                            self.message = crate::tf!("{} 已保存", m.name);
                        }
                    });
                }
            } else {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        let t = theme::Theme::from_ctx(ui.ctx());
                        ui.label(egui::RichText::new("").size(38.0).color(t.text_weak));
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new(i18n::t("从左侧选一个模型或脚本"))
                                .size(14.0)
                                .color(t.text_weak),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(i18n::t("双击条目可以原地改名"))
                                .size(12.0)
                                .color(t.text_weak),
                        );
                    });
                });
            }

            if let Some(nm) = switch_to {
                if let Some(idx) = self.scripts.iter().position(|x| x.name == nm) {
                    let target = self.scripts[idx].clone();
                    let tpath = target.path.clone();
                    // 先把其它正在跑的引擎收掉（这才会真正释放显存/端口）
                    let mut killed: Vec<String> = Vec::new();
                    for o in self.scripts.iter().filter(|x| x.running && x.path != tpath) {
                        let m = script::stop_script(o);
                        killed.push(format!("{}: {}", o.name, m));
                    }
                    if !killed.is_empty() {
                        std::thread::sleep(std::time::Duration::from_millis(900));
                    }
                    let res = script::start_script(
                        &target,
                        &self.scripts,
                        &switch_paths.clone().unwrap_or_default(),
                        self.lan_port_for(target.kind).as_deref(),
                    );
                    let failed = res.is_err();
                    let msg = res.unwrap_or_else(|e| e);
                    let tkey = tpath.to_string_lossy().to_string();
                    if failed {
                        // 没起来就不要留在 launching 里：否则 run_state 会把这条当成
                        // 「加载中」，端口上要是恰好有别人的 ComfyUI 还会被认成已启动
                        self.launching.remove(&tkey);
                        if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == &tkey) {
                            self.last_launch = None;
                        }
                        script::clear_port_override(&tkey);
                        // 4 秒连点保护也一起撤掉：失败后主人想立刻重试，不能被自己挡
                        script::clear_launch_mark(&tkey);
                    } else {
                        self.launching.insert(tkey.clone());
                        self.last_launch = Some((tkey, std::time::Instant::now()));
                    }
                    script::append_ops_log(&msg);
                    self.launch_log.push(msg.clone());
                    if self.launch_log.len() > 200 {
                        self.launch_log.drain(..50);
                    }
                    self.message = msg;
                    self.message_err = failed;
                }
            }
            if let Some(k) = start_key {
                let key = k.to_string_lossy().to_string();
                self.launching.insert(key.clone());
                self.last_launch = Some((key, std::time::Instant::now()));
            }
            // 启动失败：撤掉状态认领，并把这次失败的原因用红色显示
            if let Some(k) = start_fail {
                let key = k.to_string_lossy().to_string();
                self.launching.remove(&key);
                if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == &key) {
                    self.last_launch = None;
                }
                script::clear_port_override(&key);
                script::clear_launch_mark(&key);
            }
            if let Some((msg, failed)) = start_msg {
                self.launch_log.push(msg.clone());
                if self.launch_log.len() > 200 {
                    self.launch_log.drain(..50);
                }
                self.message = msg;
                self.message_err = failed;
            }
            if let Some(msg) = action {
                self.launch_log.push(msg.clone());
                if self.launch_log.len() > 200 {
                    self.launch_log.drain(..50);
                }
                self.message = msg;
            }
        });

    }
}

/// 一行「标签 + 输入框」，用在模型参数表里。
fn param_row(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str, tuned: &str) {
    let t = tuned.trim();
    // 和调优值不一致 = 自己改过 → 整行变黄（标签 / 输入框文字 / 右侧原值）
    let changed = !t.is_empty() && value.trim() != t;
    let warn = ui.visuals().warn_fg_color;
    let weak = ui.visuals().weak_text_color();

    ui.label(egui::RichText::new(label).color(if changed { warn } else { weak }));

    let mut te = egui::TextEdit::singleline(value).hint_text(hint);
    if changed {
        te = te.text_color(warn);
    }
    // 在 Grid 里 desired_width 会被可用宽度压回去，用 add_sized 才能真的撑开
    ui.add_sized([260.0, 22.0], te);

    // 调优后的数值直接显示出来，方便对照
    if t.is_empty() {
        ui.label("");
    } else if changed {
        ui.label(egui::RichText::new(t).color(warn).size(12.0));
    } else {
        ui.label(egui::RichText::new(t).weak().size(12.0));
    }
    ui.end_row();
}

fn filter_button(ui: &mut egui::Ui, label: &str, filter: Filter, current: &mut Filter) {
    let active = *current == filter;
    if theme::pill(ui, label, active).clicked() {
        *current = filter;
    }
}

/// 整数千分位：12345 → "12,345"，小于 1000 原样输出。
fn fmt_num(n: u64) -> String {
    let s = n.to_string();
    if n < 1000 {
        return s;
    }
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    let len = s.len();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn status_card(ui: &mut egui::Ui, label: &str, value: &str, color: egui::Color32) {
    let t = theme::Theme::from_ctx(ui.ctx());
    let (fill, stroke, label_color) = if t.dark {
        (
            egui::Color32::from_rgb(36, 39, 47),
            egui::Color32::from_rgb(58, 63, 75),
            t.text_weak,
        )
    } else {
        (
            egui::Color32::from_rgb(247, 248, 251),
            egui::Color32::from_rgb(231, 235, 242),
            t.text_weak,
        )
    };
    // 调用方常传 WHITE，浅色主题下会白字白底看不见，这里统一换成高对比文字色
    let value_color = if color == egui::Color32::WHITE {
        ui.visuals().strong_text_color()
    } else {
        color
    };
    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0_f32, stroke))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_width(84.0);
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(label).size(11.0).color(label_color));
                ui.add_space(1.0);
                ui.label(
                    egui::RichText::new(value)
                        .size(15.0)
                        .color(value_color)
                        .strong(),
                );
            });
        });
}

/// 用系统文件选择器选脚本文件（Linux: kdialog/zenity，Windows: PowerShell）。
/// 走一个临时文件把 PowerShell 的结果取回来。
///
/// 之前直接把路径打在 stdout 上：GUI 进程没有控制台，PowerShell 会按系统 ANSI
/// 代码页（中文机器是 GBK）输出，Rust 这边按 UTF-8 解码就成了乱码，
/// 于是 `Path::exists()` 恒为 false —— 表现就是「选了文件但没导入」。
/// 现在让 PowerShell 自己用 UTF-8 写文件，Rust 读文件，中文路径不会再坏。
#[cfg(target_os = "windows")]
fn ps_pick(ps_body: &str) -> Option<String> {
    let out_file = std::env::temp_dir().join(format!("ai-launcher-pick-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&out_file);
    // PowerShell 单引号字符串是字面量：只需把单引号翻倍
    let lit = out_file.to_string_lossy().replace('\'', "''");
    let ps = ps_body.replace("@@OUT@@", &lit);
    let _ = crate::proc::hidden("powershell")
        .args(["-NoProfile", "-STA", "-Command", &ps])
        .output();
    let text = std::fs::read_to_string(&out_file).ok();
    let _ = std::fs::remove_file(&out_file);
    let s = text?.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn pick_sh_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let ps = r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = "批处理 (*.bat)|*.bat|所有文件|*.*"
if ($d.ShowDialog() -eq 'OK') { [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }
"#;
        let path = ps_pick(ps)?;
        let p = std::path::PathBuf::from(path);
        return if p.is_file() { Some(p) } else { None };
    }

    #[cfg(not(target_os = "windows"))]
    {
        let (prog, args): (&str, &[&str]) = if crate::proc::hidden("kdialog").arg("--version").output().is_ok() {
            ("kdialog", &["--getopenfilename", ".", "*.sh *.bash"])
        } else {
            ("zenity", &["--file-selection", "--file-filter=Shell 脚本 | *.sh"])
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.exists() {
            Some(p)
        } else {
            None
        }
    }
}

fn pick_directory() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        // 用 IFileOpenDialog + FOS_PICKFOLDERS 拉出 Vista 之后的「选择文件夹」对话框：
        // 带地址栏和底部「文件夹:」输入框，可以直接 Ctrl+V 粘贴路径。
        // FolderBrowserDialog 是旧式树状框，没有地址栏，没法粘贴。
        let ps = r#"
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class FolderPicker {
    [ComImport, Guid("42f85136-db7e-439c-85f1-e4075d135fc8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileDialog {
        [PreserveSig] int Show(IntPtr parent);
        void SetFileTypes(uint c, IntPtr p);
        void SetFileTypeIndex(uint i);
        void GetFileTypeIndex(out uint i);
        void Advise(IntPtr p, out uint c);
        void Unadvise(uint c);
        void SetOptions(uint fos);
        void GetOptions(out uint fos);
        void SetDefaultFolder(IntPtr psi);
        void SetFolder(IntPtr psi);
        void GetFolder(out IntPtr ppsi);
        void GetCurrentSelection(out IntPtr ppsi);
        void SetFileName([MarshalAs(UnmanagedType.LPWStr)] string n);
        void GetFileName([MarshalAs(UnmanagedType.LPWStr)] out string n);
        void SetTitle([MarshalAs(UnmanagedType.LPWStr)] string t);
        void SetOkButtonLabel([MarshalAs(UnmanagedType.LPWStr)] string t);
        void SetFileNameLabel([MarshalAs(UnmanagedType.LPWStr)] string l);
        void GetResult(out IntPtr ppsi);
    }

    [ComImport, Guid("DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7")]
    private class FileOpenDialog { }

    [ComImport, Guid("43826d1e-e718-42ee-bc55-a1e261c37bfe"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellItem {
        void BindToHandler(IntPtr pbc, ref Guid bhid, ref Guid riid, out IntPtr ppv);
        void GetParent(out IntPtr ppsi);
        void GetDisplayName(uint sigdn, [MarshalAs(UnmanagedType.LPWStr)] out string name);
    }

    public static string Pick(string title) {
        var dlg = (IFileDialog)new FileOpenDialog();
        uint opts;
        dlg.GetOptions(out opts);
        dlg.SetOptions(opts | 0x20u | 0x40u | 0x800u);
        dlg.SetTitle(title);
        dlg.SetOkButtonLabel("选择此文件夹");
        if (dlg.Show(IntPtr.Zero) != 0) return null;
        IntPtr item;
        dlg.GetResult(out item);
        var shell = (IShellItem)Marshal.GetObjectForIUnknown(item);
        string path;
        shell.GetDisplayName(0x80058000u, out path);
        Marshal.Release(item);
        return path;
    }
}
"@
$p = [FolderPicker]::Pick("选择目录（可直接在地址栏或「文件夹」框粘贴路径）")
if ($p) { [IO.File]::WriteAllText('@@OUT@@', $p, (New-Object System.Text.UTF8Encoding($false))) }
"#;
        let path = ps_pick(ps)?;
        let p = std::path::PathBuf::from(path);
        return if p.is_dir() { Some(p) } else { None };
    }

    #[cfg(not(target_os = "windows"))]
    {
        let (prog, args): (&str, &[&str]) = if crate::proc::hidden("kdialog").arg("--version").output().is_ok() {
            ("kdialog", &["--getexistingdirectory", "."])
        } else {
            ("zenity", &["--file-selection", "--directory"])
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_dir() {
            Some(p)
        } else {
            None
        }
    }
}

fn pick_gguf_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let ps = r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = "GGUF 模型 (*.gguf)|*.gguf|所有文件|*.*"
if ($d.ShowDialog() -eq 'OK') { [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }
"#;
        let path = ps_pick(ps)?;
        let p = std::path::PathBuf::from(path);
        return if p.is_file() { Some(p) } else { None };
    }

    #[cfg(not(target_os = "windows"))]
    {
        let (prog, args): (&str, &[&str]) = if crate::proc::hidden("kdialog").arg("--version").output().is_ok() {
            ("kdialog", &["--getopenfilename", ".", "*.gguf"])
        } else {
            ("zenity", &["--file-selection", "--file-filter=GGUF 模型 | *.gguf"])
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.exists() {
            Some(p)
        } else {
            None
        }
    }
}

/// 用系统默认浏览器打开 URL。
/// 百分号编码（工作流名字里常有中文）
/// ComfyUI 详情页的「打开网页」：脚本带了 @workflow 就直接进那个工作流
fn comfy_url_with_workflow(s: &ModelScript) -> String {
    let wf = if s.kind == script::ScriptKind::Sd {
        script::read_meta(&s.path, "@workflow")
    } else {
        None
    };
    script::comfy_url_with_workflow_at(&s.port, wf.as_deref())
}

pub fn open_in_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = crate::proc::hidden("cmd")
            .args(["/c", "start", "", url])
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = crate::proc::hidden("xdg-open").arg(url).spawn();
    }
}

/// egui 的字体图集是「用到才光栅化」的：界面上第一次出现某个字时，那一帧要重新生成
/// 字体纹理并上传，表现为「切几次标签页就卡一下」。启动时把界面里会出现的字先排一遍版，
/// 之后就不会再有这种一次性卡顿。
fn warm_up_fonts(ctx: &egui::Context, extra: &[String]) {
    let mut sample = String::from(
        "详情调参日志速度模型库设置全部脚本删除选中导入脚本启动停止切换到此出图文件夹打开网页\
自动优改名保存修改参数清空检测本机环境数据目录绿色软件压缩包纯净模式不加会接管整个网页界面的\
插件第三方启动器时不受这里影响仍走自己局域网共享允许内其他设备访问服务监听对话绘图口放行防火\
墙刷新程序路径可指定各推理序的录根识别子包含留空则用默认值版本未选定后说明配置保存在项目文\
件号已停止运行中加载中显存温度端口状态调优额外上下文线程批并接受率草稿缓存预填解码速度\
共扫到个工作流生成为启动项扫描正在读取失败成功请先设置磁盘显存占用被进程需要重启才能生效",
    );
    for e in extra {
        sample.push_str(e);
    }
    let ids = [
        egui::FontId::proportional(11.0),
        egui::FontId::proportional(12.0),
        egui::FontId::proportional(13.0),
        egui::FontId::proportional(15.0),
        egui::FontId::proportional(17.0),
        egui::FontId::proportional(20.0),
        egui::FontId::monospace(11.0),
    ];
    ctx.fonts(|f| {
        for id in &ids {
            let _ = f.layout_no_wrap(sample.clone(), id.clone(), egui::Color32::WHITE);
        }
    });
}

/// 慢帧日志开关：设了环境变量 AI_LAUNCHER_DEBUG=1 才记录（平时零开销）。
fn dbg_on() -> bool {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AI_LAUNCHER_DEBUG")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    })
}

/// 某段代码超过 8ms 就记一行到数据目录的 slow.log，用来定位「切一次卡一下」到底是哪一段。
/// 整帧耗时探针：作用域结束时交给 `dbg_slow`。
/// 只在 `AI_LAUNCHER_DEBUG=1` 时才会真正写日志（`dbg_slow` 第一行就返回），平时只是一次 `Instant::now()`。
struct FrameProbe(std::time::Instant, &'static str);
impl Drop for FrameProbe {
    fn drop(&mut self) {
        dbg_slow(self.1, self.0);
    }
}

fn dbg_slow(label: &str, t0: std::time::Instant) {
    if !dbg_on() {
        return;
    }
    let ms = t0.elapsed().as_secs_f32() * 1000.0;
    if ms < 8.0 {
        return;
    }
    let dir = script::scripts_dir();
    let path = dir
        .parent()
        .map(|p| p.join("slow.log"))
        .unwrap_or_else(|| std::path::PathBuf::from("slow.log"));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = std::io::Write::write_all(
            &mut f,
            format!("{} {:<16} {:>7.1} ms\n", secs, label, ms).as_bytes(),
        );
    }
}

fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    // 尝试加载系统 CJK 字体
    let candidates = cjk_font_candidates();
    for path in &candidates {
        if std::path::Path::new(path.as_str()).exists() {
            if let Ok(bytes) = std::fs::read(path) {
                fonts.font_data.insert(
                    "cjk".to_owned(),
                    egui::FontData::from_owned(bytes),
                );
                for family in [FontFamily::Proportional, FontFamily::Monospace] {
                    fonts.families.entry(family).or_default().push("cjk".to_owned());
                }
                break;
            }
        }
    }
    ctx.set_fonts(fonts);
}

/// 各平台常见的中文字体路径（按优先级排列）。
fn cjk_font_candidates() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        [
            "msyh.ttc",   // 微软雅黑
            "msyhbd.ttc", // 微软雅黑 Bold
            "simhei.ttf", // 黑体
            "Deng.ttf",   // 等线
            "simsun.ttc", // 宋体
            "NotoSansCJKsc-Regular.otf",
        ]
        .iter()
        .map(|f| format!("{}\\Fonts\\{}", windir, f))
        .collect()
    }
    #[cfg(target_os = "macos")]
    {
        [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        [
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Light.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Medium.ttc",
            "/usr/share/fonts/sarasa-gothic/Sarasa-Regular.ttc",
            "/usr/share/fonts/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}

#[cfg(all(test, target_os = "windows"))]
mod ps_tests {
    use super::ps_pick;

    /// 不弹窗，直接让 PowerShell 按 @@OUT@@ 约定写一个中文路径，验证读回来不坏。
    #[test]
    fn test_ps_pick_chinese_path() {
        let ps = r#"
[IO.File]::WriteAllText('@@OUT@@', 'C:\Users\Test\传输\测试 01.bat', (New-Object System.Text.UTF8Encoding($false)))
"#;
        let got = ps_pick(ps);
        assert_eq!(got.as_deref(), Some(r"C:\Users\Test\传输\测试 01.bat"));
    }
}
