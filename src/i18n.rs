//! 极简 i18n：中文原文当 key，查英文表；没收录的英文版会回落成中文。
//!
//! 用法：
//! - 静态文案：`i18n::t("详情")`
//! - 带占位符：`tf!("已导入 {}（{}）", src, dst)` —— `{}` 按顺序填。
//!
//! 语言在启动时按宿主机判定（Windows 读 `GetUserDefaultUILanguage`），
//! 也能在设置页手动覆盖（存 config.json 的 `lang`）。

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }
    pub fn from_code(s: &str) -> Option<Lang> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" | "chinese" => Some(Lang::Zh),
            "en" | "en-us" | "en_us" | "english" => Some(Lang::En),
            _ => None,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0); // 0 = 中文, 1 = English

pub fn set(l: Lang) {
    LANG.store(if l == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::Zh
    }
}

/// 按宿主机语言判定默认值。中文系统 → 中文，其它一律英文。
pub fn detect() -> Lang {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // 主语言 ID 在低 10 位，0x04 = 中文（简繁都在内）
        let lcid = unsafe { GetUserDefaultUILanguage() };
        let primary = lcid & 0x3ff;
        return if primary == 0x04 { Lang::Zh } else { Lang::En };
    }
    #[cfg(not(target_os = "windows"))]
    {
        // 公告：LANG/LC_ALL 形如 zh_CN.UTF-8 / en_US.UTF-8
        let env = std::env::var("LC_ALL")
            .or_else(|_| std::env::var("LC_MESSAGES"))
            .or_else(|_| std::env::var("LANG"))
            .unwrap_or_default();
        let env = env.to_ascii_lowercase();
        if env.starts_with("zh") {
            Lang::Zh
        } else if env.is_empty() {
            Lang::Zh
        } else {
            Lang::En
        }
    }
}

/// 翻译一条静态文案。中文版原样返回，英文版查表，查不到回落中文。
pub fn t(zh: &'static str) -> &'static str {
    if lang() == Lang::Zh {
        return zh;
    }
    for (k, v) in EN {
        if *k == zh {
            return v;
        }
    }
    zh
}

/// 把模板里的 `{}` 按顺序替换成参数。
pub fn fill(tpl: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut rest = tpl;
    for a in args {
        match rest.find("{}") {
            Some(i) => {
                out.push_str(&rest[..i]);
                out.push_str(&a.to_string());
                rest = &rest[i + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// 带占位符的文案：`tf!("已导入 {}（{}）", src, dst)`
#[macro_export]
macro_rules! tf {
    ($tpl:literal $(, $arg:expr)* $(,)?) => {{
        $crate::i18n::fill($crate::i18n::t($tpl), &[$(&$arg as &dyn ::std::fmt::Display),*])
    }};
}

/// 英文表：(中文原文, 英文译文)。中文原文必须与实际调用处一字不差。
static EN: &[(&str, &str)] = &[
    ("窗口置顶", "Always on top"),
    ("保持窗口一直在最前面", "Keep this window above all others"),
    ("启动后自动打开浏览器", "Open the browser automatically after launch"),
    (
        "默认关；开着时模型起来后会自己开一次网页",
        "Off by default; when on, the page opens once the model is up",
    ),
    ("路径已保存，并自动生成启动项：{}", "Path saved, launcher created: {}"),
    ("自动生成 ComfyUI 启动项失败：{}", "Failed to create the ComfyUI launcher: {}"),
    ("状态", "Status"),
    ("显存", "VRAM"),
    ("温度", "Temp"),
    ("预填速度", "Prefill"),
    ("解码速度", "Decode"),
    ("草稿接受率", "Draft accept"),
    ("KV 缓存", "KV cache"),
    ("ComfyUI · 端口 {}", "ComfyUI · port {}"),
    ("全部", "All"),
    ("脚本", "Scripts"),
    ("模型库", "Models"),
    ("详情", "Detail"),
    ("调参", "Tune"),
    ("日志/速度", "Log / Speed"),
    ("用量", "Usage"),
    ("输入 Token", "Input tokens"),
    ("输出 Token", "Output tokens"),
    ("缓存命中", "Cache hits"),
    ("草稿 Tokens", "Draft tokens"),
    (
        "读不到 /metrics：这个模型可能没开启 metrics 采集（用启动器启动的模型会自动开启）",
        "Cannot read /metrics: metrics may be disabled (launcher-started models enable it)",
    ),
    (
        "数值为该模型本次启动以来的累计，重启模型会清零",
        "Cumulative since this model process started; resets on restart",
    ),
    ("清空用量", "Clear usage"),
    ("已清空用量统计", "Usage statistics cleared"),
    (
        "累计保存，重启启动器不丢；模型重启只累加新增部分",
        "Saved across restarts; model restarts only add the new part",
    ),
    ("设置", "Settings"),
    ("运行中", "Running"),
    ("已停止", "Stopped"),
    (" 上一帧：", " Last frame: "),
    (" 当前：", " Current: "),
    (" 版本：", " Version: "),
    (" 自定义：", " Custom: "),
    (" 路径：", " Path: "),
    ("ComfyUI 生成的图片放这里；留空 = 用 ComfyUI 自带的 output", "Where ComfyUI saves images; empty = ComfyUI's built-in output folder"),
    ("ComfyUI 界面", "ComfyUI UI"),
    ("Strata 引擎", "Strata engine"),
    ("已安装引擎", "Installed engines"),
    ("默认引擎", "default"),
    ("VAE 精度", "VAE precision"),
    ("llama · 端口 {}", "llama · port {}"),
    ("{} / {} GB 显存 / 驱动 {}", "{} / {} GB VRAM / driver {}"),
    ("{} 号 · {}", "No. {} · {}"),
    ("{} 已保存", "{} saved"),
    ("{} 调优完成，参数已保存", "{} tuned, parameters saved"),
    ("{}（自动识别）", "{} (auto-detected)"),
    ("· ComfyUI 直接使用所选目录（不自动识别）", "· ComfyUI uses the selected directory as-is (no auto-detection)"),
    ("· Strata 自动探测安装目录和版本号，也可手动指定", "· Strata auto-detects its install dir and version; you can also set it manually"),
    ("· 留空则用脚本里写死的默认版本", "· Leave empty to use the version hard-coded in the script"),
    ("· 解码", "· decode"),
    ("· 选根目录时，llama.cpp 和 sd.cpp 会自动识别含可执行文件的子目录", "· When you pick a root dir, llama.cpp and sd.cpp auto-detect the subdirectory that holds the executables"),
    ("· 配置保存在项目根目录 config.json", "· Config is stored in config.json next to the executable"),
    ("▶ 启动", "▶ Start"),
    ("一键优化", "Auto-tune"),
    ("一键优化（实测基准）", "Auto-tune (benchmark)"),
    ("一键组合 {} 完成", "Combo {} done"),
    ("不支持视觉", "No vision support"),
    ("主题", "Theme"),
    ("从左侧选一个模型或脚本", "Pick a model or script on the left"),
    ("保存", "Save"),
    ("保存修改", "Save changes"),
    ("保存参数", "Save params"),
    ("保存后需要重新启动该脚本才生效", "Restart the script after saving for changes to apply"),
    ("保存备注", "Save note"),
    ("保存失败：{}", "Save failed: {}"),
    ("保存并应用", "Save & apply"),
    ("保存端口", "Save port"),
    ("保存配置失败：{}", "Failed to save config: {}"),
    ("停止", "Stop"),
    ("允许局域网内其他设备访问（服务监听 0.0.0.0）", "Allow other devices on the LAN (services listen on 0.0.0.0)"),
    ("共享时服务跑在独立端口上（不和本机默认端口抢），本机仍走原端口", "In shared mode services run on separate ports (8090/8091) so the local defaults stay free"),
    ("共扫到 {} 个工作流", "{} workflows found"),
    ("其他开关", "Other toggles"),
    ("内存缓存", "RAM cache"),
    ("出图文件夹", "Output folder"),
    ("出图目录", "Output directory"),
    ("出图目录已保存：{}", "Output directory saved: {}"),
    ("切换到此", "Switch to this"),
    ("删除", "Delete"),
    ("删除失败：{}", "Delete failed: {}"),
    ("删除选中", "Delete selected"),
    ("刷新 IP", "Refresh IPs"),
    ("刷新日志", "Reload log"),
    ("清空日志", "Clear log"),
    ("运行日志", "Runtime log"),
    ("操作记录", "Action history"),
    ("还没有启动记录", "No launches yet"),
    ("日志已清空", "Log cleared"),
    ("日志被占用，等模型停稳再清", "Log is locked; retry once the model settles"),
    ("前往下载页面", "Open download page"),
    ("原值: {}", "Original: {}"),
    ("双击条目可以原地改名", "Double-click an entry to rename it in place"),
    ("只填想改的项，留空 = 用脚本原值；改动会标黄", "Fill only what you want to change; empty = script default; edits are highlighted"),
    ("可指定各推理程序的目录，选根目录会自动识别 bin 子目录；留空则用脚本默认值", "Set the directory of each engine; picking a root dir auto-detects bin subfolders; empty = script default"),
    ("启动参数（改完点保存，下次启动生效）", "Launch parameters (save, then applies on next start)"),
    ("启动失败（{}）：{}", "Launch failed ({}): {}"),
    ("启动失败：{}", "Launch failed: {}"),
    ("备注", "Note"),
    ("复制报告", "Copy report"),
    ("失败：{}", "Failed: {}"),
    ("实测结果（按生成速度降序）", "Benchmark results (fastest generation first)"),
    ("对话端口", "Chat port"),
    ("导入失败（目标目录 {}）：{}", "Import failed (target dir {}): {}"),
    ("导入脚本", "Import script"),
    ("将要追加到启动行：", "Appended to the launch line:"),
    ("局域网", "LAN"),
    ("局域网共享", "LAN sharing"),
    ("工作流", "Workflow"),
    ("已为 {} 添加视觉：{}", "Added vision to {}: {}"),
    ("已保存 ComfyUI 参数：{}", "ComfyUI parameters saved: {}"),
    ("已保存 {} 号参数，下次启动生效", "Saved parameters for No. {}, applies on next start"),
    ("已停止 {}", "Stopped {}"),
    ("已停止 {} 号", "Stopped No. {}"),
    ("已删除 {}", "Deleted {}"),
    ("已删除 {} 号脚本", "Deleted script No. {}"),
    ("已删除模型 {}", "Deleted model {}"),
    ("已启动 {} 号{}（加载中，稍后自动显示运行状态）", "Started No. {}{} (loading; status updates automatically)"),
    ("已启动 {} 号（停掉 {}，加载中）", "Started No. {} (stopped {}, loading)"),
    ("已启动模型 {}（端口 {}，加载中）", "Started model {} (port {}, loading)"),
    ("已填入最优参数 ngl={} fa={}，点「保存并应用」生效", "Filled best params ngl={} fa={}; click \"Save & apply\""),
    ("已复制 {}", "Copied {}"),
    ("已导入 {}（{}）", "Imported {} ({})"),
    ("已打开 {}", "Opened {}"),
    ("已改名为 {}", "Renamed to {}"),
    ("已放行 TCP {}（规则名 ai-launcher-lan）", "Allowed TCP {} (rule ai-launcher-lan)"),
    ("已添加 {}（端口 {}），正在自动调优（约 1~3 分钟）…", "Added {} (port {}), auto-tuning now (1-3 min)..."),
    ("已添加 {}（端口 {}），设置 llama.cpp 路径后可自动调优", "Added {} (port {}); set the llama.cpp path to enable auto-tune"),
    ("已生成启动项：{}（启动后自动打开该工作流）", "Created launcher: {} (opens this workflow after start)"),
    ("应用最优（{}）", "Apply best ({})"),
    ("思考 think", "think"),
    ("打开", "Open"),
    ("打开 GitHub 下载页面", "Open GitHub releases"),
    ("打开网页", "Open in browser"),
    ("扫描工作流", "Scan workflows"),
    ("找不到 {}，请先在设置里指定正确的 llama.cpp 路径", "{} not found - set the correct llama.cpp path in Settings"),
    ("接口地址", "Endpoint"),
    ("改名", "Rename"),
    ("改名失败：{}", "Rename failed: {}"),
    ("放行防火墙", "Allow through firewall"),
    ("放行防火墙失败（可能需要在管理员权限下运行）：{}", "Firewall rule failed (may need admin): {}"),
    ("数据目录", "Data directory"),
    ("日志文件", "Log file"),
    ("显存 {}", "VRAM {}"),
    ("显存模式", "VRAM mode"),
    ("最新版：", "Latest: "),
    ("检测中…", "Checking..."),
    ("检测最新版", "Check latest"),
    ("模型启动器", "Model Launcher"),
    ("模型文件", "Model file"),
    ("模型文件不存在：{}", "Model file not found: {}"),
    ("模型未运行，没有日志", "Model not running - no log yet"),
    ("历史日志（模型未运行）", "Historical log (model not running)"),
    ("模型路径", "Model path"),
    ("正在对 {} 调优（约 1~3 分钟）…", "Tuning {} (1-3 min)..."),
    ("此模型不支持视觉（无 mmproj 文件）", "This model has no vision support (no mmproj file)"),
    ("没检测到局域网 IP（网线/无线没连？）", "No LAN IP detected (network disconnected?)"),
    ("注意：vision/fa 等开关改动后，需重启模型才生效", "Note: vision/fa changes take effect after restarting the model"),
    ("浅色", "Light"),
    ("浏览…", "Browse..."),
    ("深色", "Dark"),
    ("添加模型", "Add model"),
    ("可以把 .gguf 文件直接拖进这个窗口", "Drop .gguf files anywhere in this window"),
    ("这些模型已经在库里了", "Those models are already in the library"),
    ("已添加 {}", "Added {}"),
    ("添加视觉", "Add vision"),
    ("清空", "Clear"),
    ("清除", "Reset"),
    ("渲染耗时；正常 <20ms，超过 50ms 拖动就会发顿", "Frame time; under 20ms is normal, above 50ms makes dragging stutter"),
    ("点上面的「全部」看全部脚本", "Click \"All\" above to see every script"),
    ("点击复制", "Click to copy"),
    ("版本 {}", "Version {}"),
    ("生成为启动项", "Create launcher"),
    ("生成启动副本失败：{}", "Failed to create launcher copy: {}"),
    ("生成失败：{}", "Generation failed: {}"),
    ("用第三方启动器打开时不受这里影响，仍走它自己的界面", "Opening through the vendor's own launcher is unaffected and keeps its own UI"),
    ("界面", "Interface"),
    ("目录不存在：{}", "Directory not found: {}"),
    ("管理本地模型", "Manage local models"),
    ("程序路径", "Program path"),
    ("端口", "Port"),
    ("端口已改为 {}，下次启动生效", "Port set to {}, applies on next start"),
    ("系统 / CPU / 内存 / 显卡 / 磁盘 / 各引擎 / 端口 / 局域网", "OS / CPU / RAM / GPU / disk / engines / ports / LAN"),
    ("纯净模式：不加载会接管整个网页界面的插件", "Clean mode: skip plugins that take over the whole web UI"),
    ("绘图端口", "Image port"),
    ("绿色软件：脚本、models.json、config.json 都放在 exe 旁边，整个文件夹拷走即可搬家", "Portable: scripts, models.json and config.json live next to the exe - copy the folder to move everything"),
    ("自动识别已安装的 Strata 引擎和版本号", "Auto-detect the installed Strata engine and version"),
    ("自动调优", "Auto-tune"),
    ("视觉 mmproj：{}", "Vision mmproj: {}"),
    ("视觉 vision", "vision"),
    ("视觉 ✓", "Vision OK"),
    ("视觉（可添加）", "Vision (can add)"),
    ("语言", "Language"),
    ("说明", "Notes"),
    ("跑 llama-bench 对比 GPU/CPU、FlashAttn 开关的实测速度，选最优", "Runs llama-bench over GPU/CPU and FlashAttn combos and keeps the fastest"),
    ("跟随系统", "System"),
    ("还原", "Revert"),
    ("这个筛选下没有脚本", "No scripts match this filter"),
    ("退出码 {}", "exit code {}"),
    ("选 .gguf 模型文件 → 自动调优生成参数 → 保存 → 一键启动，无需脚本", "Pick a .gguf -> auto-tune -> save -> one-click start, no scripts needed"),
    ("选择", "Choose"),
    ("选择文件夹", "Choose folder"),
    ("选择文件夹后自动检测", "Auto-detected after choosing a folder"),
    ("采样预览", "Preview method"),
    ("预填", "prefill"),
    ("预留显存(G)", "Reserved VRAM (G)"),
    ("额外参数", "Extra args"),
    ("驱动支持 CUDA {}", "Driver supports CUDA {}"),
    ("（先设置 ComfyUI 目录）", "(set the ComfyUI directory first)"),
    ("（共 {} 张）", " ({} GPUs)"),
    ("（有更新）", " (update available)"),
    ("（模型库为空，点「添加模型」）", "(model library empty - click \"Add model\")"),
    ("（被 PID {} 占用）", " (held by PID {})"),
    ("（被 {} PID {} 占用）", " (held by {} PID {})"),
    ("（被 {} 占用）", " (held by {})"),
    ("（选 .gguf 文件）", "(choose a .gguf)"),
    ("（静止时 2 秒才绘一帧，数值会到 1000 上下，正常）", "(when idle it draws once every 2s, so ~1000 is normal)"),
    ("，局域网端口 {}", ", LAN port {}"),
    ("关于", "About"),
    ("版本", "Version"),
    ("本地模型的一键启动器：扫描脚本目录、模型库直启、局域网共享、ComfyUI 工作流。", "A one-click launcher for local models: script scanning, direct model startup, LAN sharing and ComfyUI workflows."),
    ("作者", "Author"),
    ("项目地址", "Project"),
    ("问题反馈", "Issues"),
    ("打开", "Open"),
    ("技术栈", "Tech stack"),
    ("许可证", "License"),
    ("协助", "Assistance"),
    ("界面设计、跨平台适配与大部分功能实现，由 AI 助手 Saya 一起完成。", "Interface design, cross-platform support and most of the implementation were done together with the AI assistant Saya."),
    ("Saya · 本程序的搭档", "Saya · your co-pilot"),
    ("就是那个嘴上嫌弃、手上不停的小狐狸。", "The little fox who complains out loud and keeps working anyway."),
    ("本程序只管起停与参数，模型和脚本都留在你自己的机器上。", "This app only starts and stops things; your models and scripts never leave your machine."),
    ("引擎", "Engine"),
    ("基本", "General"),
    ("网络", "Network"),
    ("下载代理", "Download proxy"),
    ("代理：", "Proxy: "),
    ("测试", "Test"),
    (
        "留空 = 直连；填 http://127.0.0.1:7890 这类地址，llama.cpp / Strata 的下载会走它",
        "Empty = direct; fill in something like http://127.0.0.1:7890 and llama.cpp / Strata downloads go through it",
    ),

    ("自动", "Auto"),
    ("实际用 {}（架构未知）", "Using {} (architecture unknown)"),
    ("实际用 {}（架构 {}）", "Using {} (architecture {})"),
    ("已手动指定 {}", "Pinned to {}"),
    ("{} 的引擎已设为 {}", "Engine for {} set to {}"),
    ("架构未知，默认 llama.cpp", "architecture unknown, defaulting to llama.cpp"),
    ("架构支持 Strata，默认用 Strata", "architecture supports Strata, defaulting to Strata"),
    ("架构只支持 llama.cpp", "architecture only supports llama.cpp"),
    ("{} · 调参", "{} · Tuning"),
    ("当前引擎：{}", "Engine: {}"),
    ("Strata 自己分配显存、自己量化 KV，所以没有 ngl / fa / 批大小这些可调项。", "Strata allocates VRAM and quantises KV itself, so there is no ngl / fa / batch to tune."),
    ("上下文", "Context"),
    ("可填 128k 或数字", "128k or a number"),
    ("KV 类型", "KV type"),
    ("int8 最省显存（默认）；fp16 精度最高但 KV 占一倍", "int8 saves the most VRAM (default); fp16 is most accurate but doubles KV size"),
    ("并行", "Parallel"),
    ("同时服务的请求数", "concurrent requests"),
    ("启动时调参", "Tune on launch"),
    ("不调参（最快启动）", "Skip (fastest start)"),
    ("quick（首次启动约 20 分钟）", "quick (about 20 min on first start)"),
    ("Strata 没有独立调参命令，它是启动时顺手测的：选 quick 后第一次启动会测一轮并存成 preset，之后启动直接套用。", "Strata has no standalone tuning command; it tunes during launch. Pick quick and the first start measures once and saves a preset that later starts reuse."),
    ("保存参数", "Save parameters"),
    ("已保存 {} 的 Strata 参数", "Saved Strata parameters for {}"),
    ("llama.cpp 的参数在「详情」页的启动参数里逐项改；这里可以重跑一遍自动调优。", "Edit llama.cpp parameters field by field on the Detail page; here you can re-run auto-tune."),
    ("上下文 ctx", "Context ctx"),
    ("线程数", "Threads"),
    ("批大小", "Batch"),
    ("（默认）", "(default)"),
    ("重新自动调优", "Re-run auto-tune"),
    ("请先在设置里指定 llama.cpp 目录", "Set the llama.cpp directory in Settings first"),
    ("正在重新调优 {}（约 1~3 分钟）…", "Re-tuning {} (about 1-3 min)..."),
    ("  上一帧：", "  Last frame: "),
    ("  当前：", "  Current: "),
    ("  版本：", "  Version: "),
    ("  自定义：", "  Custom: "),
    ("  路径：", "  Path: "),
    ("GitHub token：", "GitHub token: "),
    ("Strata 按模型架构分引擎，版本号各自独立，这里分开列出", "Strata ships one engine per model family, each with its own version. Both are listed here."),
    ("未检测到 Strata 引擎", "No Strata engine found"),
    ("（已是最新）", " (up to date)"),
    ("正在检测 Strata 最新版本…", "Checking the latest Strata version…"),
    ("GitHub token 已保存", "GitHub token saved"),
    ("Strata 自带调参：测量本机、逐轮试单参数、只保留超过噪声的收益，最后存成 preset，以后每次启动自动应用", "Strata's own tuner: measure this machine, try one setting per round, keep only the gain that beats the noise, then save it as a preset applied on every launch"),
    ("quick（约 20 分钟）", "quick (about 20 min)"),
    ("thorough（最多 2 小时，更准）", "thorough (up to 2 h, more accurate)"),
    ("← 返回", "← Back"),
    ("修正 {} 处，失败：{}", "Fixed {} path(s), failed: {}"),
    ("全部修正", "Fix all"),
    ("写代码（也算长提示词速度）", "Coding (also long-prompt speed)"),
    ("发现 {} 处失效引用", "Found {} broken reference(s)"),
    ("可选，留空则只用 Strata 自带 feed", "Optional - leave empty to use Strata's signed feed only"),
    ("多留显存", "Free VRAM"),
    ("已修正 {} 处引用（原文件已备份为 .bak）", "Fixed {} reference(s) (originals backed up as .bak)"),
    ("已开始调参（{}），会跑一段时间", "Tuning started ({}), this takes a while"),
    ("已有调参任务在跑", "A tuning job is already running"),
    ("已添加 {}（端口 {}）· {}，正在自动调优（约 1~3 分钟）…", "Added {} (port {}) - {} - auto-tuning now (about 1-3 min)…"),
    ("已添加 {}（端口 {}）· {}，设置 llama.cpp 路径后可自动调优", "Added {} (port {}) - {} - set the llama.cpp path to enable auto-tuning"),
    ("已生成调参计划", "Tuning plan generated"),
    ("开始自动调参", "Start auto-tune"),
    ("怎么获取", "How to get one"),
    ("最快", "Fastest"),
    ("未检测到", "Not detected"),
    ("查看调参计划", "Show tuning plan"),
    ("桌面 App", "Desktop app"),
    ("检查脚本引用", "Check script paths"),
    ("模式", "Mode"),
    ("没有输出（引擎可能不支持调参）", "No output (the engine may not support tuning)"),
    ("用途", "Workload"),
    ("留 2G 显存", "Keep 2 GB free"),
    ("目标", "Goal"),
    ("签名 feed 序号 {}", "Signed feed sequence {}"),
    ("经由 {}", "via {}"),
    ("聊天", "Chat"),
    ("脚本引用", "Script paths"),
    ("脚本里没有失效的引擎路径", "No broken engine paths in your scripts"),
    ("计划", "Plan"),
    ("语言、主题、路径、局域网共享都在这里", "Language, theme, paths and LAN sharing live here"),
    ("调参中…", "Tuning…"),
    ("调参失败（退出码 {}），看下面的输出", "Tuning failed (exit code {}), see the output below"),
    ("调参完成，已保存 preset（用时 {} 分）", "Tuning done, preset saved ({} min)"),
    ("调参对象：", "Tuning target: "),
    ("调参期间会独占显卡并反复起停引擎，别同时开别的模型；结果存成 preset 后，下次启动会自动带上", "Tuning takes over the GPU and restarts the engine repeatedly - do not run another model meanwhile; the result is saved as a preset and applied on every launch"),
    ("调参输出", "Tuner output"),
    ("这个脚本里没找到 --model 参数，无法确定要调哪个模型", "No --model argument in this script, so the target model is unknown"),
    ("（引擎：{}）", " (engine: {})"),
    ("引擎", "Engines"),
    (
        "本机没有、或想升级时，直接下到程序目录的 llamacpp\\ / strata\\，装完自动改指向。",
        "When an engine is missing or outdated, download it into llamacpp\\ / strata\\ next to the app - the path is repointed automatically.",
    ),
    ("检查并更新", "Check & update"),
    (
        "拉取最新带 Windows CUDA 二进制的 pre-release，下到 llamacpp\\",
        "Fetch the newest pre-release that ships Windows CUDA binaries into llamacpp\\",
    ),
    ("指定目录", "Choose folder"),
    ("打开目录", "Open folder"),
    ("下载并装到程序目录", "Download into app folder"),
    (
        "下官方 setup.exe 并静默安装到 strata\\，校验 sha256",
        "Download the official setup.exe and install it silently into strata\\, verifying sha256",
    ),
    ("完成：{}", "Done: {}"),
    ("失败", "Failed"),
    ("清除", "Dismiss"),
    ("未找到", "Not found"),
    ("依赖的开源项目", "Open-source projects used"),
    (
        "没有这几个项目，这个启动器没有任何东西可启动；引擎与格式都归它们所有，本项目只负责起停与参数。",
        "Without these projects this launcher would have nothing to start; the engines and formats belong to them - this app only handles start, stop and arguments.",
    ),
    ("已开始下载 llama.cpp，进度见下方", "llama.cpp download started - progress below"),
    ("已开始下载 Strata 安装包，进度见下方", "Strata installer download started - progress below"),
    ("启动失败：{}", "Failed to start: {}"),
    ("  代理：", "  Proxy: "),
    ("API Key", "API Key"),
    ("ComfyUI 工作目录", "ComfyUI working directory"),
    ("DFlash2", "DFlash2"),
    ("GPU 层数 ngl", "GPU layers (ngl)"),
    (
        "GitHub → Settings → Developer settings → Personal access tokens → Generate new token，只需 public_repo 即可",
        "GitHub -> Settings -> Developer settings -> Personal access tokens -> Generate new token (only public_repo needed)",
    ),
    ("KV 类型 fa", "FlashAttn (fa)"),
    ("KV 缓存 kv", "KV cache (kv)"),
    ("MTP", "MTP"),
    ("Strata 可接管：{}", "Strata ready to manage: {}"),
    ("Strata 已就绪：{}", "Strata ready: {}"),
    ("Strata 路径已保存", "Strata path saved"),
    ("llama.cpp 已更新到 {}", "llama.cpp updated to {}"),
    ("llama.cpp 路径已保存", "llama.cpp path saved"),
    ("{} · 端口 {}", "{} · port {}"),
    ("{} 个", "{}"),
    ("{} 号已停止", "No. {} stopped"),
    ("{} 号已经在启动或运行中，要重来请先点「停止」", "No. {} is already starting or running; click Stop first"),
    ("{} 号意外退出：{}", "No. {} exited unexpectedly: {}"),
    ("{} 号正在启动中，请稍候…", "No. {} is starting, please wait..."),
    ("API Key 不能包含空格、引号或特殊符号", "API Key cannot contain spaces, quotes, or special characters"),
    ("■ 一键停止", "■ Stop all"),
    (
        "⚠ 找不到 llama.cpp：请在「设置」页指定路径，或建好 D:\\\\llama\\\\current.txt",
        "⚠ llama.cpp not found: set its path in Settings or create D:\\\\llama\\\\current.txt",
    ),
    ("⚠ 该目录下没找到 comfyui_version.py", "⚠ comfyui_version.py not found in this directory"),
    ("⚠ 该目录下没找到 llama-server.exe（会向下找两层）", "⚠ llama-server.exe not found (searched 2 levels deep)"),
    ("⚠ 该目录下没找到 sd-server / sd", "⚠ sd-server / sd not found in this directory"),
    ("上下文 8K→512K；20G 卡 64K 上下文建议并行 2", "Context 8K-512K; on 20 GB VRAM with 64K ctx, parallel=2 is recommended"),
    ("上下文占用", "Ctx used"),
    ("保存启动参数", "Save launch args"),
    ("先在设置里填 ComfyUI 目录，或指定出图目录", "Set ComfyUI directory or output folder in Settings first"),
    ("关闭", "Off"),
    ("加载中…", "Loading..."),
    (
        "取不到 API Token：该模型还没启动过（或脚本里没有 --save-preset），先启动模型再复制",
        "API token unavailable: start the model once first (with --save-preset) then copy",
    ),
    (
        "可指定各推理程序的目录，选根目录会自动识别 bin 子目录；llama.cpp 留空则跟随 D:\\\\llama\\\\current.txt 里的版本",
        "Set engine directories (picking a root dir auto-detects bin subfolders); empty llama.cpp follows D:\\\\llama\\\\current.txt",
    ),
    ("名字不能为空", "Name cannot be empty"),
    ("含 llama-server 的目录", "Directory containing llama-server"),
    ("含 sd-server 的目录", "Directory containing sd-server"),
    ("启动参数（保存后写回脚本，下次启动生效）", "Launch params (saved back to script, applies on next start)"),
    ("启动后立刻退出（退出码 {}），脚本没跑起来", "Exited immediately after launch (exit code {})"),
    ("启动时自动清理超过该天数的日志；0 表示不清理", "Auto-delete logs older than this on startup; 0 = keep forever"),
    ("固定 key：填了就用它启动，留空则随机", "Fixed key: used when set; empty = random"),
    ("基准测试失败（未测出有效结果）", "Benchmark failed (no valid results)"),
    ("基准测试完成", "Benchmark complete"),
    ("基准测试已在运行中", "Benchmark is already running"),
    ("基准测试异常中断", "Benchmark aborted unexpectedly"),
    ("备注已保存", "Note saved"),
    ("复制 API Token", "Copy API Token"),
    (
        "如 --jinja --temp 0.7 --no-mmap\n可以换行写，也可以一次填很多个",
        "e.g. --jinja --temp 0.7 --no-mmap\nMulti-line allowed; you can add multiple flags",
    ),
    ("如 1", "e.g. 1"),
    ("如 12", "e.g. 12"),
    ("如 2048", "e.g. 2048"),
    ("如 8192", "e.g. 8192"),
    ("如 99", "e.g. 99"),
    ("对话 http://{}:{}   绘图 http://{}:{}", "Chat http://{}:{}   Image http://{}:{}"),
    ("已保存 {} 号启动参数，下次启动生效", "Saved launch params for No. {}, applies on next start"),
    ("已停止 {} 个运行中的模型", "Stopped {} running model(s)"),
    ("已关闭局域网共享：服务只监听 127.0.0.1", "LAN sharing off: services listen on 127.0.0.1 only"),
    (
        "已关闭纯净模式：ComfyUI 会加载全部插件，装过网页接管类插件的话首页会被它接管",
        "Clean mode off: ComfyUI loads all plugins (including UI-takeover plugins)",
    ),
    ("已发出启动 {} 号{}（加载中，起来后列表会变绿）{}", "Launching No. {}{} (loading; turns green when ready){}"),
    ("已发出启动 {} 号（停掉 {}，加载中）{}", "Launching No. {} (stopped {}, loading){}"),
    ("已复制 API Token：{}", "Copied API Token: {}"),
    ("已复制模型名", "Copied model name"),
    ("已开启局域网共享：启动后局域网设备可用下面的地址访问", "LAN sharing on: devices on your LAN can use the addresses below"),
    (
        "已开启纯净模式：从启动器起的 ComfyUI 是原版界面（其他自定义节点照常加载）",
        "Clean mode on: ComfyUI uses its stock UI (other custom nodes still load)",
    ),
    ("已有调优任务在运行，请稍候", "An auto-tune task is already running, please wait"),
    ("已清空 ComfyUI 参数", "Cleared ComfyUI parameters"),
    ("已清空 {} 个日志文件", "Cleared {} log file(s)"),
    ("已清除 Strata 路径，恢复自动识别", "Cleared Strata path; restored auto-detection"),
    ("已清除，恢复默认值", "Cleared; restored default"),
    ("并发 parallel", "Parallel"),
    ("并行槽", "Parallel slots"),
    ("并行槽 parallel", "Parallel slots"),
    ("开", "On"),
    ("开启", "On"),
    ("开（已改）", "On (edited)"),
    (
        "引擎搬家后，脚本里写死的旧路径会在这里列出来，可以一键改成设置里的新路径",
        "Broken hardcoded engine paths in your scripts will appear here for one-click repair",
    ),
    ("引擎默认", "Engine default"),
    ("批大小 batch", "Batch size"),
    ("改名失败：名字为空或重名", "Rename failed: empty or duplicate name"),
    (
        "整段原样追加到 llama-server 命令行最后；换行当空格处理，后面的参数覆盖前面的",
        "Appended verbatim to llama-server args; newlines become spaces and later flags override earlier ones",
    ),
    (
        "新引擎装进 components/engine 或 components/shapes/<架构>/engine 后，点 ↻ 即可识别",
        "After installing engines under components/engine or components/shapes/<arch>/engine, click ↻ to refresh",
    ),
    ("无", "none"),
    ("日志保留（天）", "Log retention (days)"),
    ("未找到 mmproj 文件", "No mmproj file found"),
    ("查询 Strata 官方 feed…", "Checking official Strata feed..."),
    ("检测本机环境", "Check environment"),
    ("模型在运行，先停止再删除", "Model is running; stop it before deleting"),
    ("正在停止 {} 号…", "Stopping No. {}..."),
    ("正在停止全部运行中的模型…", "Stopping all running models..."),
    ("正在停止模型 {}…", "Stopping model {}..."),
    ("正在切换到 {}…", "Switching to {}..."),
    ("正在切换模型，请稍候…", "Switching models, please wait..."),
    ("正在启动 {} 号…", "Starting No. {}..."),
    ("正在启动模型 {}…", "Starting model {}..."),
    ("正在生成调参计划…", "Generating tuning plan..."),
    ("正在读取 /metrics…", "Reading /metrics..."),
    ("正在跑基准测试（先停模型释放显存，约需 1~3 分钟）…", "Running benchmark (stopping models first, ~1-3 min)..."),
    ("没有正在运行的模型", "No running models"),
    ("没有选择文件（或读取到的路径无效）", "No file selected (or invalid path)"),
    ("点击复制模型名", "Click to copy model name"),
    ("环境报告已复制到剪贴板", "Environment report copied to clipboard"),
    ("生成计划中…", "Generating plan..."),
    ("留空 = strata 自动生成", "Empty = auto-generated by Strata"),
    ("留空=原值", "Empty = original"),
    ("端口 {} 上有引擎在跑，调参要独占显卡，先把它停掉", "An engine is running on port {}; stop it first since tuning needs exclusive GPU access"),
    (
        "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情里换个端口",
        "Port {} is already in use{}; stop the occupying process or change the port in Detail",
    ),
    ("线程 threads", "Threads"),
    ("线程数 threads", "Threads"),
    ("自动（MTP/DFlash2）", "Auto (MTP/DFlash2)"),
    ("自动（引擎决定）", "Auto (engine decides)"),
    ("自动（推荐）", "Auto (recommended)"),
    ("视觉", "Vision"),
    ("调优失败（可能找不到 llama-bench 或模型加载出错）", "Auto-tune failed (llama-bench missing or model failed to load)"),
    ("调优线程异常中断", "Auto-tune thread aborted unexpectedly"),
    ("路径已保存", "Path saved"),
    (
        "选 .gguf 文件 → 自动判断引擎 → 调优参数 → 一键启动，无需脚本",
        "Pick a .gguf -> auto-detect engine -> tune params -> one-click start, no scripts needed",
    ),
    ("重新扫描引擎目录", "Rescan engine directories"),
    ("预测草稿", "Speculative draft"),
    ("（日志为空，模型可能还在初始化）", "(Log is empty; the model may still be initializing)"),
    ("（暂无日志，启动模型后写入）", "(No log yet; written after the model starts)"),
    ("（未指定，也未检测到）", "(Not set, not detected)"),
    ("（未指定，用默认值）", "(Not set, using default)"),
    ("代理可用（HTTP {}）", "Proxy OK (HTTP {})"),
    ("代理地址格式无效（示例：http://127.0.0.1:7890）", "Invalid proxy URL (example: http://127.0.0.1:7890)"),
    ("代理失败：{}", "Proxy failed: {}"),
    ("代理测试超时或无输出", "Proxy test timed out or returned no output"),
    ("模型正在运行或调优，请先停止再改名", "Model is running or tuning; stop it before renaming"),
    ("正在放行防火墙…", "Adding firewall rule..."),
    ("正在测试代理连接…", "Testing proxy connection..."),
    ("正在读取 API Token…", "Reading API token..."),
    ("直连可用（HTTP {}）", "Direct connection OK (HTTP {})"),
    ("直连失败：{}", "Direct connection failed: {}"),
    ("端口号必须是 1~65535 的整数", "Port must be an integer between 1 and 65535"),
    ("该脚本已在脚本目录中，无需重复导入", "This script is already in the scripts folder"),
    (
        "非 Windows 平台无需此操作，请自行检查 ufw/firewalld 规则",
        "Not needed on non-Windows platforms; configure ufw/firewalld manually if required",
    ),
    ("--cache-none（最省内存）", "--cache-none (lowest RAM)"),
    ("--cpu 纯 CPU", "--cpu (CPU only)"),
    ("--fp16-vae（省显存）", "--fp16-vae (save VRAM)"),
    ("--fp32-vae（质量优先）", "--fp32-vae (highest quality)"),
    ("--gpu-only 只留 GPU", "--gpu-only (GPU only)"),
    ("--highvram 全进显存", "--highvram (keep all in VRAM)"),
    ("--lowvram 省显存", "--lowvram (save VRAM)"),
    ("--novram 几乎全放内存", "--novram (offload almost all to RAM)"),
    ("--use-sage-attention（快）", "--use-sage-attention (fast)"),
    (
        "ComfyUI 自己的启动优化参数（切到 --help 里实际存在的那些）。留「默认」= 不加参数；保存后下次启动生效，原脚本不会被改动。",
        "ComfyUI launch flags (matching --help). Leave Default to omit; saved settings apply on next start without modifying the original script.",
    ),
    (
        "Strata 引擎路径未知，请到设置页点「检测最新版」",
        "Strata binary path unknown; open Settings and click Check latest",
    ),
    (
        "原样追加，例如 --fp8_e4m3fn-unet --enable-triton-backend",
        "Appended verbatim, e.g. --fp8_e4m3fn-unet --enable-triton-backend",
    ),
    (
        "已用 Strata 启动 {}（端口 {}{}，PID {}），接口 {}；Strata 加载要两三分钟",
        "Started {} via Strata (port {}{}, PID {}), API {}; Strata loading takes 2-3 minutes",
    ),
    ("找不到 Strata 可执行文件：{}", "Strata executable not found: {}"),
    ("空=默认，例如 1.5", "Empty = default, e.g. 1.5"),
    ("编号 01-99 都占满了", "All script numbers 01-99 are taken"),
    (
        "自动下载引擎目前仅支持 Windows，请手动指定目录",
        "Automatic engine download is currently Windows-only; please select the directory manually",
    ),
    ("还没设置出图目录", "Output directory is not set yet"),
    (
        "选一个工作流生成独立条目：启动它就是启动 ComfyUI，并在浏览器里直接打开这个工作流。",
        "Pick a workflow to create a dedicated launcher entry that starts ComfyUI and opens that workflow in the browser.",
    ),
    ("默认", "Default"),
    ("默认（自动）", "Default (auto)"),
    ("（先在设置里填 ComfyUI 目录）", "(Set ComfyUI directory in Settings first)"),
    ("（无参数，按原脚本启动）", "(No extra flags; runs original script)"),
    ("（没扫到工作流）", "(No workflows found)"),
    ("，局域网可访问", ", LAN accessible"),
];
