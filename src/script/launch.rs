//! 脚本启停、模型库直启（llama.cpp / Strata）与组合启动。

use super::*;

/// 启动时用到的可覆盖路径（来自设置页配置）。
#[derive(Clone, Default)]
pub struct LaunchPaths {
    pub llama: String,  // llama.cpp bin 目录
    pub sd: String,     // sd.cpp 目录
    pub comfy: String,  // ComfyUI 工作目录
    pub strata: String, // Strata 安装目录（含 control\bin）
    /// ComfyUI 纯净模式：用白名单把 FreeVideo 这类接管网页的插件排除在外
    pub comfy_pure: bool,
    /// 启动后自动打开浏览器（默认关，开关在设置页）
    pub open_browser: bool,
}

/// 去掉 Strata `run-*.bat` 里的 `--open`（用户在启动器里关了自动开浏览器）。
/// Strata 的 server.py 不读 AI_OPEN_BROWSER，脚本里写死的 `--open` 会直接开网页。
/// 注释行不动；保留其它参数与换行风格。
pub(crate) fn strip_open_flag(content: &str) -> String {
    use regex::Regex;
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"(?i)(^|\s)["']?--open["']?(\s|$)"#).expect("valid open regex")
    });
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let mut out: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if is_script_comment_line(line) {
            out.push(line.to_string());
            continue;
        }
        out.push(
            re.replace_all(line, |caps: &regex::Captures| {
                let lead = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let trail = caps.get(2).map(|m| m.as_str()).unwrap_or("");
                format!("{}{}", lead, trail)
            })
            .into_owned(),
        );
    }
    let mut text = out.join(nl);
    if trailing_nl {
        text.push_str(nl);
    }
    text
}

fn is_script_comment_line(line: &str) -> bool {
    let t = line.trim_start();
    let low = t.to_ascii_lowercase();
    t.starts_with('#')
        || t.starts_with("::")
        || low == "rem"
        || low.starts_with("rem ")
        || low.starts_with("rem\t")
}

/// 脚本里的端口写法替换成新端口。
/// 脚本自己 `set "PORT=8080"` 是硬编码的，环境变量盖不住，只能改文本。
pub(crate) fn rewrite_port_text(content: &str, old: &str, new: &str) -> String {
    let old = old.trim();
    let new = new.trim();
    if old.is_empty() || old == new {
        return content.to_string();
    }
    let old_esc = regex::escape(old);
    // 使用词边界与非数字后缀校验，防止例如 80 误改 8080 或 MY_PORT=8080
    // --port 也认 `"--port" "8080"` 这种逐参数加引号的写法（Strata 导入脚本）。
    let pats = [
        format!(r#"(?P<pfx>(?:^|[^A-Za-z0-9_])PORT=\"?){}(?P<sfx>\"?(?:[^0-9]|$))"#, old_esc),
        format!(
            r#"(?P<pfx>(?:^|[\s"'])--port(?:["']?\s*=\s*|["']?\s+["']?)){}(?P<sfx>["']?(?:[^0-9]|$))"#,
            old_esc
        ),
        format!(r#"(?P<pfx>(?:^|\s)-p\s+\"?){}(?P<sfx>\"?(?:[^0-9]|$))"#, old_esc),
        format!(r#"(?P<pfx>@port\s+){}(?P<sfx>[^0-9]|$)"#, old_esc),
    ];
    let mut out = content.to_string();
    for pat in &pats {
        if let Ok(re) = regex::Regex::new(pat) {
            out = re
                .replace_all(&out, |caps: &regex::Captures| {
                    format!("{}{}{}", &caps["pfx"], new, &caps["sfx"])
                })
                .into_owned();
        }
    }
    out
}

/// 局域网共享时用独立端口：复制一份脚本、把端口改掉，再启动这一份。
/// 直接改原脚本会污染用户的文件，所以放 scripts/.lan/ 下。
fn make_port_override_script(
    s: &ModelScript,
    new_port: &str,
    extra_args: &str,
    strip_open: bool,
) -> std::io::Result<std::path::PathBuf> {
    make_port_override_script_in(&scripts_dir().join(".lan"), s, new_port, extra_args, strip_open)
}

pub(super) fn make_port_override_script_in(
    dir: &std::path::Path,
    s: &ModelScript,
    new_port: &str,
    extra_args: &str,
    strip_open: bool,
) -> std::io::Result<std::path::PathBuf> {
    let raw = std::fs::read(&s.path)?;
    // UTF-8 脚本按正常文本改写；非 UTF-8（如老 GBK/ANSI .bat）按单字节无损映射为 Latin-1 字符，
    // 改写纯 ASCII 的端口/--open/额外参数后再原样还原字节，防止中文模型路径被有损解码破坏成 ``。
    let (is_utf8, content) = match String::from_utf8(raw) {
        Ok(text) => (true, text),
        Err(e) => {
            let losslessly_mapped: String = e.as_bytes().iter().map(|&b| b as char).collect();
            (false, losslessly_mapped)
        }
    };
    let content = if strip_open {
        strip_open_flag(&content)
    } else {
        content
    };
    let rewritten = rewrite_port_text(&content, &s.port, new_port);
    let rewritten = inject_extra_args(&rewritten, extra_args);
    // 不要在 .lan/ 下再分分类子目录：启动器自带的脚本用 `%~dp0..\xxx-path.bat`
    // 定位路径文件，副本多一层就会找不到（不同分组的同名脚本只能接受这个
    // 历史限制，重名时后启动的覆盖前一个副本）。
    std::fs::create_dir_all(dir)?;
    let name = s
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("lan-{}.bat", s.num));
    let work = dir.join(&name);
    let encode_out = |text: &str| -> Vec<u8> {
        if is_utf8 {
            text.as_bytes().to_vec()
        } else {
            let mut out = Vec::with_capacity(text.len());
            let mut tmp = [0u8; 4];
            for ch in text.chars() {
                if (ch as u32) <= 0xFF {
                    out.push(ch as u8);
                } else {
                    out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                }
            }
            out
        }
    };
    #[cfg(target_os = "windows")]
    {
        // Windows 的 cmd 对纯 LF 换行的 .bat 会按块乱读（set "PORT=..." 被拆成碎片），
        // 一律转成 CRLF 再写。
        let mut crlf = String::with_capacity(rewritten.len() + rewritten.len() / 8);
        for line in rewritten.lines() {
            crlf.push_str(line);
            crlf.push_str("\r\n");
        }
        let bytes = encode_out(&crlf);
        crate::config::atomic_write(&work, &bytes)?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        // 反过来：Linux 的 bash 见到 CRLF 会报 bad interpreter，必须原样（LF）写。
        let bytes = encode_out(&rewritten);
        crate::config::atomic_write(&work, &bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&work, std::fs::Permissions::from_mode(0o755));
        }
    }

    // 不再套 _run 包装器：启动器自己把 cmd 的 stdout/stderr 指向日志文件，
    // 包装器里再 >> 一次会开两个句柄写同一个文件，内容会交错。
    Ok(work)
}

/// 清掉 .lan/ 里「不再对应任何当前脚本」的副本（脚本被删/改名后会留下孤儿）。
/// 只删除文件名不在当前脚本集合里的副本，避免误删同名脚本的有效副本。
pub fn cleanup_stale_lan_copies(scripts: &[ModelScript]) -> usize {
    let dir = scripts_dir().join(".lan");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let live: std::collections::HashSet<String> = scripts
        .iter()
        .filter_map(|s| s.path.file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();
    let mut removed = 0;
    for entry in rd.flatten() {
        let fname = entry.file_name().to_string_lossy().to_string();
        if !live.contains(&fname) && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

static LAUNCH_SERIAL_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();

fn launch_serial_lock() -> &'static std::sync::Mutex<()> {
    LAUNCH_SERIAL_LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

/// 启动脚本：先停掉其他正在运行的（互斥），然后后台启动。
/// 通过环境变量覆盖脚本默认路径（llama/sd/comfy）。
pub fn start_script(
    s: &ModelScript,
    all: &[ModelScript],
    paths: &LaunchPaths,
    port_override: Option<&str>,
) -> Result<String, String> {
    let _launch_guard = launch_serial_lock().lock().unwrap_or_else(|e| e.into_inner());
    // 只在同一互斥组内清场：llama/strata 一组、ComfyUI/SD 一组，两组可各跑一个
    let _ = take_script_log_note();
    let group = kind_group(s.kind);
    let skey = script_key(s);
    let mut stopped = Vec::new();
    for other in all {
        if script_key(other) != skey
            && (other.running || other.loading)
            && kind_group(other.kind) == group
        {
            stop_script(other);
            stopped.push(other.num.clone());
        }
    }
    // 对话类只清掉本启动器「模型库直启」拉起的进程，不按镜像名误杀外部同名进程
    if group == 0 {
        kill_owned_model_pids();
    }

    // 同一脚本还在「启动中/运行中」就别再起第二份：ComfyUI 冷启动要 20~30 秒，
    // 用户等不及再点一次会拉起第二个 python，它和第一个抢 ComfyUI 自己的
    // user/comfyui.log，两秒后报「启动后立刻退出（退出码 1）」，界面反而变回「已停止」。
    let skey = script_key(s);
    if launch_pid_alive(&skey) {
        return Ok(crate::tf!(
            "{} 号已经在启动或运行中，要重来请先点「停止」",
            s.num
        ));
    }

    // 端口冲突提醒：同组已经停了，端口还占着就是别的程序在用。
    // 注意要检查「实际要启动的端口」——局域网共享时是共享端口，不是脚本里的原端口。
    let want_port = port_override
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .unwrap_or(s.port.as_str());
    trace(&format!(
        "[enter] num={} want_port={} override={:?}",
        s.num,
        want_port,
        port_override
    ));
    if port_listening_fresh(want_port) {
        trace(&format!("[exit] 端口 {} 已被占用 -> Err", want_port));
        return Err(format!(
            "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情页换个端口",
            want_port,
            port_owner(want_port)
        ));
    }

    // 连点保护：从 cmd 拉起到 python 监听有 1~3 秒（ComfyUI 冷启动更久），
    // 这期间端口还没 listen、进程指纹也对不上，界面会显示成未启动；
    // 用户再点一次就会起第二个实例抢同一个端口，第二个必崩 → 「提示已启动却没起来」。
    let skey = script_key(s);
    if launch_in_flight(&skey) {
        trace("[exit] in_flight -> Ok(正在启动中)");
        return Ok(crate::tf!("{} 号正在启动中，请稍候…", s.num));
    }
    mark_launch(&skey);
    // 任意早退/失败分支（含 350ms 早退、生成副本失败、spawn 失败）离开时自动清掉 mark，
    // 避免失败后 4 秒挡重试、90 秒假「加载中」。
    struct LaunchMarkGuard<'a>(&'a str, bool);
    impl Drop for LaunchMarkGuard<'_> {
        fn drop(&mut self) {
            if self.1 {
                clear_launch_mark(self.0);
            }
        }
    }
    let mut mark_guard = LaunchMarkGuard(&skey, true);
    trace("[pass] 端口空闲、非连点");

    // 脚本里不再写死 llama.cpp 版本，统一 call scripts\llama-path.bat —— 每次启动刷新一次，
    // 保证设置里改了路径之后，所有脚本立刻跟着走。
    let _ = write_path_env_files(paths);

    // 每次启动从空日志开始：先截断上一次的追加内容，日志页就只会显示这一次。
    // 截断失败（文件还被旧进程占着之类）不拦启动，继续追加即可。
    {
        let logf = s.log_path();
        if let Some(d) = logf.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::File::create(&logf);
    }

    // 局域网共享 / ComfyUI 调参都是「不碰原脚本，生成一份副本再跑」：
    // 共享时改端口，调参时把 @comfy_args 追加到启动行。
    let mut extra_args = read_meta(&s.path, "@comfy_args").unwrap_or_default();
    let mut strata_cfg_based = false;
    let mut strata_has_open = false;
    #[cfg(target_os = "windows")]
    let mut strata_cfg_dir: Option<std::path::PathBuf> = None;
    // Strata 的视觉开关：@vision 非空且不是 auto 时追加 --vision <值>（off/on/gpu/cpu）。
    // 默认（不配置）交给 strata 自己判断：模型能读图、引擎有 picture reader 就自动开。
    if s.kind == ScriptKind::Strata {
        // 导入的 Strata 脚本是 `serve\server.py --engine strata --config <run.json>` 包装器：
        // 它的图片开关在运行配置里，server.py 不认 `--vision <值>`，硬塞会让它启动即退。
        let content = s.read_content();
        let script_dir = s.path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let cfg_path = strata_run_config_path(&content, script_dir);
        let config_based = cfg_path.is_some();
        strata_cfg_based = config_based;
        if config_based {
            strata_has_open = content.lines().any(|l| {
                !is_script_comment_line(l) && l.to_ascii_lowercase().contains("--open")
            });
            #[cfg(target_os = "windows")]
            {
                strata_cfg_dir = cfg_path
                    .as_ref()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf()));
            }
        }
        if !config_based {
            if let Some(v) = read_meta(&s.path, "@vision") {
                let v = v.trim().to_string();
                if matches!(v.as_str(), "on" | "off" | "gpu" | "cpu") {
                    if !extra_args.trim().is_empty() {
                        extra_args.push(' ');
                    }
                    extra_args.push_str("--vision ");
                    extra_args.push_str(&v);
                }
            }
        }
        // 固定 API Key：@api_key 非空且合法时追加 --api-key <值>，否则让 strata 随机生成。
        // （server.py 也支持 --api-key，两种脚本形态都能用）
        if let Some(k) = read_meta(&s.path, "@api_key") {
            let k = k.trim().to_string();
            if !k.is_empty() && valid_api_key(&k) {
                if !extra_args.trim().is_empty() {
                    extra_args.push(' ');
                }
                extra_args.push_str("--api-key ");
                extra_args.push_str(&k);
            }
        }
    }
    // 纯净 ComfyUI：把 FreeVideo 这类接管网页的插件排除掉（用户在 @comfy_args 里
    // 自己写了 --disable-all-custom-nodes 就尊重他的选择，不重复追加）
    if s.kind == ScriptKind::Sd
        && paths.comfy_pure
        && !extra_args.contains("--disable-all-custom-nodes")
    {
        let pure = comfy_pure_args(&paths.comfy);
        if !pure.is_empty() {
            if !extra_args.trim().is_empty() {
                extra_args.push(' ');
            }
            extra_args.push_str(&pure);
        }
    }
    let override_port = port_override
        .map(|np| np.trim().to_string())
        .filter(|np| !np.is_empty() && np != &s.port);
    let is_lan_override = override_port.is_some();
    // 导入的 Strata 脚本会自己开浏览器（server.py 不认 AI_OPEN_BROWSER）；
    // 仅当脚本确实含 --open 且用户关闭自动开浏览器时才生成副本摘掉 --open，避免无谓拷贝到 .lan/。
    let strip_open = strata_cfg_based && strata_has_open && !paths.open_browser;
    let launch_path = if is_lan_override || !extra_args.trim().is_empty() || strip_open {
        let np = override_port.unwrap_or_else(|| s.port.clone());
        match make_port_override_script(s, &np, &extra_args, strip_open) {
            Ok(p) => p,
            Err(e) => return Err(crate::tf!("生成启动副本失败：{}", e)),
        }
    } else {
        s.path.clone()
    };

    #[allow(unused_variables)]
    #[cfg(target_os = "windows")]
    let out = {
        // Windows: .bat 用 cmd start 直接跑；.sh 需要 bash（Git Bash / MSYS2）
        let is_sh = s
            .path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("sh"))
            .unwrap_or(false);
        let bash = if is_sh { find_bash() } else { None };
        if is_sh && bash.is_none() {
            return Err(format!(
                "{} 是 .sh 脚本，需要 bash 才能启动：请安装 Git for Windows，或改用同编号的 .bat",
                launch_path.display()
            ));
        }
        let mut cmd = if let Some(ref bash_exe) = bash {
            crate::proc::hidden(bash_exe)
        } else {
            crate::proc::hidden(crate::proc::sys_tool("cmd"))
        };
        // 显式给 cmd 定工作目录：导入的 Strata run-*.bat 优先沿用其 --config JSON 所在目录
        // （与直接双击 run-*.bat 一致），避免强行切到 paths.strata 导致相对路径或工作目录偏差。
        let want_cwd: Option<std::path::PathBuf> = match s.kind {
            ScriptKind::Sd => if paths.comfy.is_empty() { None } else { Some(std::path::PathBuf::from(&paths.comfy)) },
            ScriptKind::Strata => strata_cfg_dir
                .filter(|d| d.is_dir())
                .or_else(|| if paths.strata.is_empty() { None } else { Some(std::path::PathBuf::from(&paths.strata)) }),
            ScriptKind::Diffusers => if paths.sd.is_empty() { None } else { Some(std::path::PathBuf::from(&paths.sd)) },
            ScriptKind::Llama => if paths.llama.is_empty() { None } else { Some(std::path::PathBuf::from(&paths.llama)) },
        };
        if let Some(p) = want_cwd {
            if p.is_dir() {
                cmd.current_dir(p);
            }
        }
        // 脚本里可以用 %LAN_HOST% 决定监听地址（局域网共享开关）
        cmd.env("LAN_HOST", lan_host());
        // 仅对 llama.cpp 注入 LLAMA_ARG_ENDPOINT_METRICS=1，避免向 Strata / ComfyUI 泄漏无关环境变量。
        if s.kind == ScriptKind::Llama {
            cmd.env("LLAMA_ARG_ENDPOINT_METRICS", "1");
        }
        // 脚本里的 start "" "http://..." 只在 AI_OPEN_BROWSER=1 时才执行
        cmd.env(
            "AI_OPEN_BROWSER",
            if paths.open_browser { "1" } else { "0" },
        );
        if let Some(_bash) = bash {
            cmd.arg(&launch_path);
            // 按脚本类型精准注入对应路径变量，不污染其它引擎环境
            if s.kind == ScriptKind::Llama && !paths.llama.is_empty() {
                cmd.env("LLAMA", &paths.llama);
            }
            if s.kind == ScriptKind::Diffusers && !paths.sd.is_empty() {
                cmd.env("SD", &paths.sd);
            }
            if s.kind == ScriptKind::Sd && !paths.comfy.is_empty() {
                cmd.env("WORK", &paths.comfy);
            }
        } else {
            // 别给 cmd 传带引号的复合命令串：Rust 会把内层引号转义成 \"，cmd 不认。
            // 中文乱码的真正原因是 bat 行尾全角标点（UTF-8 尾字节撞 GBK 前导字节吞 CR），
            // 已在 scripts/llama/*.bat 里把 echo 行尾统一成半角。
            cmd.args(["/c"]).arg(&launch_path);
            if s.kind == ScriptKind::Llama && !paths.llama.is_empty() {
                cmd.env("LLAMA_DIR", &paths.llama);
            }
            if s.kind == ScriptKind::Diffusers && !paths.sd.is_empty() {
                cmd.env("SD_DIR", &paths.sd);
            }
            if s.kind == ScriptKind::Sd && !paths.comfy.is_empty() {
                cmd.env("WORK_DIR", &paths.comfy);
            }
        }
        // 不再 `start /min` 弹黑框：cmd 在自己的隐藏窗口里跑，输出直接进日志文件，
        // 日志页就能看到原先黑框里的全部内容。stdin 给 null 是为了脚本末尾的 pause
        // 立刻收到 EOF 退出，不会挂在后台。
        cmd.stdin(std::process::Stdio::null());
        let logf = s.log_path();
        if let Some(dir) = logf.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let log_file: Option<std::fs::File> = match std::fs::File::create(&logf) {
            Ok(f) => Some(f),
            Err(first) => {
                // 打不开的常见原因：旧实例独占着它、文件带了只读属性、安全软件短暂锁住，
                // 或者 %LOCALAPPDATA% 目录被清理过。先删掉重建，再不行换备用文件名——
                // 日志只是诊断手段，不该因为它把模型挡在门外。
                let _ = std::fs::remove_file(&logf);
                match std::fs::File::create(&logf) {
                    Ok(f) => Some(f),
                    Err(second) => {
                        let alt = logf.with_file_name(format!(
                            "{}.{}.log",
                            logf.file_stem()
                                .and_then(|n| n.to_str())
                                .unwrap_or("launcher"),
                            std::process::id()
                        ));
                        match std::fs::File::create(&alt) {
                            Ok(f) => {
                                crate::script::script_log_note(format!(
                                    "提示：主日志被旧实例占用，本次日志写在 {}",
                                    alt.display()
                                ));
                                trace(&format!("[log] fallback -> {}", alt.display()));
                                Some(f)
                            }
                            Err(third) => {
                                // 最后兜底：连日志目录整个都不可写（组策略/权限/目录被锁），
                                // 退到临时目录。日志只是诊断手段，不该把模型挡在门外。
                                let tmp_dir = std::env::temp_dir().join("ai-launcher");
                                let _ = std::fs::create_dir_all(&tmp_dir);
                                let tmp = tmp_dir.join(format!(
                                    "{}.{}.log",
                                    logf
                                        .file_stem()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("launcher"),
                                    std::process::id()
                                ));
                                match std::fs::File::create(&tmp) {
                                    Ok(f) => {
                                        crate::script::script_log_note(format!(
                                            "提示：日志目录不可写，本次日志写在 {}",
                                            tmp.display()
                                        ));
                                        trace(&format!("[log] fallback temp -> {}", tmp.display()));
                                        Some(f)
                                    }
                                    Err(fourth) => {
                                        // 四级全失败也不该挡住模型：日志只是诊断手段。
                                        // 真遇到「刚开机就 AccessDenied」这种怪事，宁可少一份
                                        // 日志，也不能让用户点半天起不来。
                                        trace(&format!(
                                            "[log] create FAIL: {} / {} / {} / {} (path {})",
                                            first,
                                            second,
                                            third,
                                            fourth,
                                            logf.display()
                                        ));
                                        crate::script::script_log_note(format!(
                                            "提示：日志文件打不开（{}），本次启动不写日志",
                                            first
                                        ));
                                        None
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
        match log_file {
            Some(f) => {
                trace("[log] create+truncate ok");
                if let Ok(f2) = f.try_clone() {
                    cmd.stdout(std::process::Stdio::from(f2));
                }
                cmd.stderr(std::process::Stdio::from(f));
            }
            None => {
                cmd.stdout(std::process::Stdio::null());
                cmd.stderr(std::process::Stdio::null());
            }
        }
        let sp = cmd.spawn();
        match &sp {
            Ok(c) => trace(&format!("[spawn] ok pid={:?}", c.id())),
            Err(e) => trace(&format!("[spawn] FAIL: {}", e)),
        }
        sp
    };

    #[cfg(not(target_os = "windows"))]
    let out = {
        // Linux: setsid bash 脱离进程组，stdout/stderr 落到脚本日志，避免全部进 /dev/null
        let log_path = s.log_path();
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let (stdout_io, stderr_io) = match std::fs::File::create(&log_path) {
            Ok(f) => {
                let err = f
                    .try_clone()
                    .map(std::process::Stdio::from)
                    .unwrap_or_else(|_| std::process::Stdio::null());
                (std::process::Stdio::from(f), err)
            }
            Err(_) => (std::process::Stdio::null(), std::process::Stdio::null()),
        };
        let mut cmd = detached_cmd("bash");
        cmd
            .env("LAN_HOST", lan_host())
            .env(
                "AI_OPEN_BROWSER",
                if paths.open_browser { "1" } else { "0" },
            )
            .arg(&launch_path)
            .env("AI_IN_TERMINAL", "1")
            .stdin(std::process::Stdio::null())
            .stdout(stdout_io)
            .stderr(stderr_io);
        if s.kind == ScriptKind::Llama {
            cmd.env("LLAMA_ARG_ENDPOINT_METRICS", "1");
            if !paths.llama.is_empty() {
                cmd.env("LLAMA", &paths.llama);
            }
        }
        if s.kind == ScriptKind::Diffusers && !paths.sd.is_empty() {
            cmd.env("SD", &paths.sd);
        }
        if s.kind == ScriptKind::Sd && !paths.comfy.is_empty() {
            cmd.env("WORK", &paths.comfy);
        }
        cmd.spawn()
    };

    match out {
        Ok(mut child) => {
            // 起完等一小会儿：脚本里 cd / %WRAP% 失败会在毫秒级退出。
            // 这时若照报「已启动」就是在骗人，把退出码和日志尾行直接说出来。
            std::thread::sleep(std::time::Duration::from_millis(350));
            let early = child.try_wait();
            if let Ok(Some(st)) = early {
                trace(&format!("[exit] 350ms 内已退出 code={:?}", st.code()));
                let tail = read_tail_lines(&s.log_actual_path(), 4);
                let last = tail
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().to_string())
                    .unwrap_or_default();
                if last.is_empty() {
                    return Err(crate::tf!(
                        "启动后立刻退出（退出码 {}），脚本没跑起来",
                        st.code().unwrap_or(-1),
                    ));
                }
                return Err(crate::tf!(
                    "启动后立刻退出（退出码 {}）：{}",
                    st.code().unwrap_or(-1),
                    last
                ));
            }
            trace("[pass] 350ms 后仍存活");
            let want = port_override
                .map(|p| p.trim())
                .filter(|p| !p.is_empty())
                .unwrap_or(s.port.as_str());
            set_port_override(&script_key(s), want);
            if s.kind == ScriptKind::Llama {
                let key = TuneParams::from_content(&s.read_content()).api_key;
                metrics::set_port_api_key(want, &key);
            }
            // 记下这个脚本自己起的 cmd/setsid pid：以后靠它认领端口，并在 Linux 后台回收防止僵尸进程。
            let pid = child.id();
            reap_in_background(child);
            record_launch_pid(&script_key(s), pid);
            mark_guard.1 = false;
            let lan_note = if is_lan_override {
                crate::tf!("，局域网端口 {}", port_override.unwrap_or("").trim())
            } else {
                String::new()
            };
            let note = take_script_log_note()
                .map(|n| format!("；{}", n))
                .unwrap_or_default();
            if stopped.is_empty() {
                Ok(crate::tf!("已发出启动 {} 号{}（加载中，起来后列表会变绿）{}", s.num, lan_note, note))
            } else {
                Ok(crate::tf!("已发出启动 {} 号（停掉 {}，加载中）{}", s.num, stopped.join(","), note))
            }
        }
        Err(e) => Err(crate::tf!("启动失败：{}", e)),
    }
}

/// 直接启动 llama 模型（不依赖脚本）：用 llama.cpp 路径 + 模型参数拼命令。
/// `llama_bin_dir` 为含 llama-server 的目录，`model` 为模型库条目。
/// 把「额外参数」这一串拆成 argv：支持用双引号包住带空格的值，
/// 例如 `--chat-template "chatml" --temp 0.7`。引号本身不进结果。
pub fn parse_extra_args(extra: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    for ch in extra.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                has = true;
            }
            Some(_) => {
                cur.push(ch);
                has = true;
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                has = true;
            }
            None if ch.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            None => {
                cur.push(ch);
                has = true;
            }
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 跨引擎切换时把 KV cache 类型规范化为 llama-server 认识的值（不兼容项直接跳过）。
fn sanitize_llama_kv(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    match s.as_str() {
        "f32" | "f16" | "bf16" | "q8_0" | "q4_0" | "q4_1" | "iq4_nl" | "q5_0" | "q5_1" => Some(s),
        "fp16" => Some("f16".to_string()),
        "int8" | "fp8" => Some("q8_0".to_string()),
        "k8v4" | "k8v8" => None,
        _ => Some(s),
    }
}

/// 跨引擎切换时把 KV cache 类型规范化为 Strata 认识的值（不兼容项直接跳过）。
fn sanitize_strata_kv(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    match s.as_str() {
        "int8" | "q4_0" | "k8v4" | "fp8" | "k8v8" | "fp16" => Some(s),
        "f16" => Some("fp16".to_string()),
        "q8_0" => Some("int8".to_string()),
        "bf16" | "q5_0" | "q5_1" | "q4_1" | "iq4_nl" | "f32" => None,
        _ => Some(s),
    }
}

/// 组装模型库 llama.cpp 直启参数（供启动与「复制完整启动命令」共用）。
pub(super) fn build_llama_direct_args(
    model: &crate::model_store::LlamaModel,
    port: &str,
) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    args.push("-m".into());
    args.push(model.path.clone());
    if !model.params.shard.trim().is_empty() {
        args.push("--shard".into());
        args.push(model.params.shard.trim().to_string());
    }
    let mm = model.mmproj.trim();
    if !mm.is_empty() {
        args.push("--mmproj".into());
        args.push(mm.to_string());
    }
    args.push("--port".into());
    args.push(port.to_string());
    args.push("--host".into());
    args.push(lan_host().to_string());
    args.push("--metrics".into());

    let p = &model.params;
    if let Some(ctx_toks) = super::tune::ctx_label_tokens(&p.ctx) {
        args.push("--ctx-size".into());
        args.push(ctx_toks);
    } else if !p.ctx.trim().is_empty() {
        args.push("--ctx-size".into());
        args.push(p.ctx.trim().to_string());
    }
    if !p.ngl.trim().is_empty() {
        args.push("-ngl".into());
        args.push(p.ngl.trim().to_string());
    }
    if !p.fa.trim().is_empty() {
        args.push("-fa".into());
        args.push(p.fa.trim().to_string());
    }
    if let Some(kv) = sanitize_llama_kv(&p.kv) {
        args.push("-ctk".into());
        args.push(kv.clone());
        args.push("-ctv".into());
        args.push(kv);
    }
    if !p.threads.trim().is_empty() {
        args.push("-t".into());
        args.push(p.threads.trim().to_string());
    }
    if !p.batch.trim().is_empty() {
        args.push("-b".into());
        args.push(p.batch.trim().to_string());
    }
    if !p.ubatch.trim().is_empty() {
        args.push("-ub".into());
        args.push(p.ubatch.trim().to_string());
    }
    if !p.parallel.trim().is_empty() {
        args.push("-np".into());
        args.push(p.parallel.trim().to_string());
    }
    if !p.n_cpu_moe.trim().is_empty() {
        args.push("--n-cpu-moe".into());
        args.push(p.n_cpu_moe.trim().to_string());
    }
    if !p.fit.trim().is_empty() {
        args.push("--fit".into());
        args.push(p.fit.trim().to_string());
    }
    if !p.fit_target.trim().is_empty() {
        args.push("--fit-target".into());
        args.push(p.fit_target.trim().to_string());
    }
    if !p.fit_ctx.trim().is_empty() {
        args.push("--fit-ctx".into());
        args.push(p.fit_ctx.trim().to_string());
    }
    if !p.reasoning.trim().is_empty() {
        args.push("--reasoning".into());
        args.push(p.reasoning.trim().to_string());
    }
    if !p.reasoning_format.trim().is_empty() {
        args.push("--reasoning-format".into());
        args.push(p.reasoning_format.trim().to_string());
    }
    if !p.reasoning_budget.trim().is_empty() {
        args.push("--reasoning-budget".into());
        args.push(p.reasoning_budget.trim().to_string());
    }
    if !p.reasoning_effort.trim().is_empty() {
        args.push("--reasoning-effort".into());
        args.push(p.reasoning_effort.trim().to_string());
    }
    if !p.cache_ram.trim().is_empty() {
        args.push("--cache-ram".into());
        args.push(p.cache_ram.trim().to_string());
    }
    if !p.cache_reuse.trim().is_empty() {
        args.push("--cache-reuse".into());
        args.push(p.cache_reuse.trim().to_string());
    }
    if !p.spec_type.trim().is_empty() {
        args.push("--spec-type".into());
        args.push(p.spec_type.trim().to_string());
    }
    if !p.spec_draft_n_max.trim().is_empty() {
        args.push("--spec-draft-n-max".into());
        args.push(p.spec_draft_n_max.trim().to_string());
    }
    match p.kv_unified.trim() {
        "on" => args.push("--kv-unified".into()),
        "off" => args.push("--no-kv-unified".into()),
        _ => {}
    }
    match p.context_shift.trim() {
        "on" => args.push("--context-shift".into()),
        "off" => args.push("--no-context-shift".into()),
        _ => {}
    }
    if !p.split_mode.trim().is_empty() {
        args.push("--split-mode".into());
        args.push(p.split_mode.trim().to_string());
    }
    if !p.main_gpu.trim().is_empty() {
        args.push("--main-gpu".into());
        args.push(p.main_gpu.trim().to_string());
    }
    if !p.api_key.trim().is_empty() {
        args.push("--api-key".into());
        args.push(p.api_key.trim().to_string());
    }
    if p.jinja {
        args.push("--jinja".into());
    }
    if p.no_mmap {
        args.push("--no-mmap".into());
    }
    if p.mlock {
        args.push("--mlock".into());
    }
    if p.no_warmup {
        args.push("--no-warmup".into());
    }
    // 用户自己加的额外参数，放最后（后面的覆盖前面的，方便临时改行为）
    args.extend(parse_extra_args(&p.extra));
    args
}

/// 将单个命令行参数安全加引号（含空格或常见 shell 元字符时加双引号）。
fn shell_quote_arg(arg: &str) -> String {
    if arg.is_empty()
        || arg
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '&' | '|' | ';' | '<' | '>' | '(' | ')'))
    {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

/// 生成模型库条目的完整终端启动命令（方便复制到终端调试复现）。
pub fn format_model_launch_command(
    llama_bin_dir: &str,
    strata_bin: &str,
    model: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> String {
    let port = match port_override.map(|p| p.trim()).filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None if model.port.trim().is_empty() => model_default_port(model).to_string(),
        None => model.port.trim().to_string(),
    };
    let (exe, args) = if resolve_engine(model) == "strata" {
        let bin = if strata_bin.trim().is_empty() {
            "strata".to_string()
        } else {
            strata_bin.trim().to_string()
        };
        (bin, build_strata_direct_args(model, &port, lan_share()))
    } else {
        let name = if is_windows() { "llama-server.exe" } else { "llama-server" };
        let bin = if llama_bin_dir.trim().is_empty() {
            name.to_string()
        } else {
            std::path::Path::new(llama_bin_dir.trim())
                .join(name)
                .display()
                .to_string()
        };
        (bin, build_llama_direct_args(model, &port))
    };
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(shell_quote_arg(&exe));
    for a in &args {
        parts.push(shell_quote_arg(a));
    }
    parts.join(" ")
}

/// 提取脚本的核心启动命令行（去掉注释与样板头，拼接续行；兜底返回脚本路径）。
pub fn format_script_launch_command(s: &ModelScript) -> String {
    let content = s.read_content();
    let mut kept: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || is_script_comment_line(line) {
            continue;
        }
        let low = line.to_ascii_lowercase();
        if low == "@echo off"
            || low.starts_with("chcp ")
            || low == "pause"
            || low.starts_with("if \"${1:-}\"")
            || low.starts_with("if [ \"${1:-}\"")
        {
            continue;
        }
        kept.push(line.to_string());
    }
    if kept.is_empty() {
        shell_quote_arg(&s.path.display().to_string())
    } else {
        kept.join("\n")
    }
}

/// 将模型库条目一键导出为 `scripts/<llama|strata>/NN-xxx.<bat|sh>` 独立脚本，保留完整元数据与启动参数。
pub fn export_model_to_script(
    llama_bin_dir: &str,
    strata_bin: &str,
    model: &crate::model_store::LlamaModel,
) -> Result<PathBuf, String> {
    export_model_to_script_in(&scripts_dir(), is_windows(), llama_bin_dir, strata_bin, model)
}

/// 可测试版本：把模型库条目导出到指定 scripts 根目录，支持按平台格式生成 `.bat`（CRLF）或 `.sh`（LF + 0755）。
pub(crate) fn export_model_to_script_in(
    root: &Path,
    is_win: bool,
    llama_bin_dir: &str,
    strata_bin: &str,
    model: &crate::model_store::LlamaModel,
) -> Result<PathBuf, String> {
    let is_strata = resolve_engine(model) == "strata";
    let kind = if is_strata {
        ScriptKind::Strata
    } else {
        ScriptKind::Llama
    };
    let dir = root.join(kind_dir(kind));
    std::fs::create_dir_all(&dir).map_err(|e| crate::tf!("创建脚本目录失败：{}", e))?;

    let mut used: std::collections::HashSet<u32> = std::collections::HashSet::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if let Some(fname) = e.file_name().to_str() {
                if fname.len() >= 3 && fname.as_bytes()[2] == b'-' {
                    if let Ok(n) = fname[..2].parse::<u32>() {
                        used.insert(n);
                    }
                }
            }
        }
    }
    let next_num = (1u32..=99).find(|n| !used.contains(n)).unwrap_or(99);
    let safe_raw: String = model
        .name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_whitespace() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let safe_name = safe_raw.trim_matches('-');
    let safe_name = if safe_name.is_empty() { "model" } else { safe_name };
    let ext = if is_win { "bat" } else { "sh" };
    let mut dst = dir.join(format!("{:02}-{}.{}", next_num, safe_name, ext));
    if dst.exists() {
        for n in 2usize..=999 {
            let cand = dir.join(format!("{:02}-{}-{}.{}", next_num, safe_name, n, ext));
            if !cand.exists() {
                dst = cand;
                break;
            }
        }
    }

    let port = if model.port.trim().is_empty() {
        model_default_port(model).to_string()
    } else {
        model.port.trim().to_string()
    };
    let note_clean: String = model
        .note
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let note_clean = note_clean.trim().to_string();

    let mut lines: Vec<String> = Vec::new();
    if is_win {
        lines.push("@echo off".to_string());
        lines.push(format!("rem @kind {}", kind.meta_token()));
        lines.push(format!("rem @name {}", model.name.trim()));
        lines.push(format!("rem @port {}", port));
        if !note_clean.is_empty() {
            lines.push(format!("rem @note {}", note_clean));
        }
        lines.push(format!("set \"PORT={}\"", port));
        lines.push("if \"%LAN_HOST%\"==\"\" set \"LAN_HOST=127.0.0.1\"".to_string());
    } else {
        lines.push("#!/usr/bin/env bash".to_string());
        lines.push(format!("# @kind {}", kind.meta_token()));
        lines.push(format!("# @name {}", model.name.trim()));
        lines.push(format!("# @port {}", port));
        if !note_clean.is_empty() {
            lines.push(format!("# @note {}", note_clean));
        }
        lines.push(format!("PORT=\"${{PORT:-{}}}\"", port));
        lines.push("LAN_HOST=\"${LAN_HOST:-127.0.0.1}\"".to_string());
    }

    if is_strata {
        let mut args = build_strata_direct_args(model, "__AI_PORT__", false);
        let mut replace_next_access = false;
        for a in &mut args {
            if replace_next_access {
                *a = if is_win {
                    "%STRATA_ACCESS%".into()
                } else {
                    "${STRATA_ACCESS}".into()
                };
                replace_next_access = false;
            } else if a == "--access" {
                replace_next_access = true;
            } else if a == "__AI_PORT__" {
                *a = if is_win { "%PORT%".into() } else { "${PORT}".into() };
            }
        }
        let joined_args: String = args
            .iter()
            .map(|a| {
                if !is_win && (a == "${PORT}" || a == "${STRATA_ACCESS}") {
                    format!("\"{}\"", a)
                } else {
                    shell_quote_arg(a)
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let fallback_bin = if strata_bin.trim().is_empty() {
            "strata"
        } else {
            strata_bin.trim()
        };
        if is_win {
            lines.push("set \"STRATA_ACCESS=local\"".to_string());
            lines.push("if \"%LAN_HOST%\"==\"0.0.0.0\" set \"STRATA_ACCESS=lan\"".to_string());
            lines.push("if \"%STRATA%\"==\"\" if exist \"%~dp0..\\strata-path.bat\" call \"%~dp0..\\strata-path.bat\"".to_string());
            lines.push(format!("if \"%STRATA%\"==\"\" set \"STRATA={}\"", fallback_bin));
            let is_cmd = fallback_bin.to_ascii_lowercase().ends_with(".cmd")
                || fallback_bin.to_ascii_lowercase().ends_with(".bat");
            if is_cmd {
                lines.push(format!("call \"%STRATA%\" {}", joined_args));
            } else {
                lines.push(format!("\"%STRATA%\" {}", joined_args));
            }
        } else {
            lines.push("STRATA_ACCESS=local".to_string());
            lines.push("if [ \"$LAN_HOST\" = \"0.0.0.0\" ]; then STRATA_ACCESS=lan; fi".to_string());
            lines.push(format!("STRATA_BIN=\"${{STRATA_BIN:-{}}}\"", fallback_bin));
            lines.push(format!("exec \"$STRATA_BIN\" {}", joined_args));
        }
    } else {
        let mut args = build_llama_direct_args(model, "__AI_PORT__");
        let mut replace_next_host = false;
        for a in &mut args {
            if replace_next_host {
                *a = if is_win {
                    "%LAN_HOST%".into()
                } else {
                    "${LAN_HOST}".into()
                };
                replace_next_host = false;
            } else if a == "--host" {
                replace_next_host = true;
            } else if a == "__AI_PORT__" {
                *a = if is_win { "%PORT%".into() } else { "${PORT}".into() };
            }
        }
        let joined_args: String = args
            .iter()
            .map(|a| {
                if !is_win && (a == "${PORT}" || a == "${LAN_HOST}") {
                    format!("\"{}\"", a)
                } else {
                    shell_quote_arg(a)
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        if is_win {
            lines.push("if \"%LLAMA_DIR%\"==\"\" if exist \"%~dp0..\\llama-path.bat\" call \"%~dp0..\\llama-path.bat\"".to_string());
            if !llama_bin_dir.trim().is_empty() {
                lines.push(format!(
                    "if \"%LLAMA_DIR%\"==\"\" set \"LLAMA_DIR={}\"",
                    llama_bin_dir.trim()
                ));
            }
            lines.push(format!("\"%LLAMA_DIR%\\llama-server.exe\" {}", joined_args));
        } else {
            let fallback_dir = llama_bin_dir.trim();
            if fallback_dir.is_empty() {
                lines.push("LLAMA_BIN=\"${LLAMA:+${LLAMA}/}llama-server\"".to_string());
            } else {
                lines.push(format!(
                    "LLAMA_BIN=\"${{LLAMA:-{}}}/llama-server\"",
                    fallback_dir
                ));
            }
            lines.push(format!("exec \"$LLAMA_BIN\" {}", joined_args));
        }
    }

    let sep = if is_win { "\r\n" } else { "\n" };
    let body = lines.join(sep) + sep;
    crate::config::atomic_write(&dst, body.as_bytes())
        .map_err(|e| crate::tf!("写入脚本失败：{}", e))?;
    #[cfg(unix)]
    if !is_win {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755));
    }
    Ok(dst)
}

pub fn start_llama_direct(
    llama_bin_dir: &str,
    model: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> Result<String, String> {
    let _launch_guard = launch_serial_lock().lock().unwrap_or_else(|e| e.into_inner());
    let exe = if is_windows() { "llama-server.exe" } else { "llama-server" };
    let server = std::path::Path::new(llama_bin_dir).join(exe);

    if !server.exists() {
        return Err(crate::tf!("找不到 {}，请先在设置里指定正确的 llama.cpp 路径", server.display()));
    }
    if !std::path::Path::new(&model.path).is_file() {
        return Err(crate::tf!("模型文件不存在：{}", model.path));
    }
    let shard = model.params.shard.trim();
    if !shard.is_empty() && !std::path::Path::new(shard).is_file() {
        return Err(crate::tf!("伴随分片文件不存在：{}（请在详情页清除或重新选择）", shard));
    }
    let mm = model.mmproj.trim();
    if !mm.is_empty() && !std::path::Path::new(mm).is_file() {
        return Err(crate::tf!("视觉文件不存在：{}（请在详情页清除或重新选择）", mm));
    }

    // 局域网共享时跑在独立端口上，避免和本机 8080/8081 上的东西撞
    let port = match port_override.map(|p| p.trim()).filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None if model.port.is_empty() => model_default_port(model).to_string(),
        None => model.port.clone(),
    };
    let p = &model.params;
    let args = build_llama_direct_args(model, &port);

    // 日志：写文件，UI 的「日志/速度」和运行指标（预填/解码）都靠它
    let log = model_log_path(model);
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }

    // 防重入：同一模型仍在启动或运行中时不自杀重启
    let mkey = format!("m:{}", model.name);
    if launch_pid_alive(&mkey) || launch_in_flight(&mkey) {
        return Ok(crate::tf!("{} 正在启动或运行中，要重来请先点「停止」", model.name));
    }
    // 对话类同时只留本启动器拉起的一个模型，不按镜像名误杀外部同名进程
    kill_owned_model_pids();
    // 跨平台统一实时检查端口冲突（杀掉旧进程后短暂等待端口释放，避免切换模型误报占用）
    for _ in 0..5 {
        if !port_listening_fresh(&port) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if port_listening_fresh(&port) {
        return Err(crate::tf!(
            "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情里换个端口",
            port,
            port_owner(&port)
        ));
    }

    #[cfg(target_os = "windows")]
    let out = {
        let mut cmd = crate::proc::hidden(&server);
        cmd.args(&args);
        match std::fs::File::create(&log) {
            Ok(f) => {
                if let Ok(f2) = f.try_clone() {
                    cmd.stdout(std::process::Stdio::from(f2));
                }
                cmd.stderr(std::process::Stdio::from(f));
            }
            Err(_) => {
                cmd.stdout(std::process::Stdio::null());
                cmd.stderr(std::process::Stdio::null());
            }
        }
        cmd.spawn()
    };

    #[cfg(not(target_os = "windows"))]
    let out = {
        let mut cmd = detached_cmd(&server);
        cmd.args(&args).stdin(std::process::Stdio::null());
        match std::fs::File::create(&log) {
            Ok(f) => {
                if let Ok(f2) = f.try_clone() {
                    cmd.stdout(std::process::Stdio::from(f2));
                }
                cmd.stderr(std::process::Stdio::from(f));
            }
            Err(_) => {
                cmd.stdout(std::process::Stdio::null());
                cmd.stderr(std::process::Stdio::null());
            }
        }
        cmd.spawn()
    };
    match out {
        Ok(mut child) => {
            // 参数写错（比如填了这版不认识的 flag）时 llama-server 会立刻退出，
            // 这里等一下看它是不是还活着，别让界面傻乎乎显示「加载中」
            std::thread::sleep(std::time::Duration::from_millis(400));
            if let Ok(Some(st)) = child.try_wait() {
                let tail = read_tail_lines(&log, 3);
                let last = tail
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("没有任何输出")
                    .trim()
                    .to_string();
                let code = match st.code() {
                    Some(c) => crate::tf!("退出码 {}", c),
                    None => "被中断".to_string(),
                };
                return Err(crate::tf!("启动失败（{}）：{}", code, last));
            }
            let pid = child.id();
            reap_in_background(child);
            let mkey = format!("m:{}", model.name);
            record_launch_pid(&mkey, pid);
            mark_launch(&mkey);
            set_port_override(&mkey, &port);
            // 仅在进程真正存活后再登记端口 API Key，避免冲突/早退覆盖仍在运行的旧服务鉴权信息
            metrics::set_port_api_key(&port, &p.api_key);
            Ok(crate::tf!("已启动模型 {}（端口 {}，加载中）", model.name, port))
        }
        Err(e) => Err(crate::tf!("启动失败：{}", e)),
    }
}

/// Unix 脱离终端启动命令：Linux 用 `setsid` 脱离进程组；macOS 默认无 `setsid`，直接拉起目标程序。
#[cfg(not(target_os = "windows"))]
fn detached_cmd<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    #[cfg(target_os = "macos")]
    {
        crate::proc::hidden(program)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = crate::proc::hidden("setsid");
        cmd.arg(program);
        cmd
    }
}

/// 后台回收长期运行子进程的退出状态，防止 Linux 下直接 `drop(child)` 产生僵尸进程。
fn reap_in_background(#[allow(unused_mut)] mut child: std::process::Child) {
    #[cfg(not(target_os = "windows"))]
    {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    #[cfg(target_os = "windows")]
    {
        drop(child);
    }
}

/// 模型库直启 Strata 时使用的 preset 名（启动、读取 API Token 与实时监控共用）。
pub fn strata_model_preset(m: &crate::model_store::LlamaModel) -> String {
    let ctx = {
        let v = m.params.ctx.trim();
        if v.is_empty() { "128k" } else { v }
    };
    format!("{}-{}", m.name.replace(' ', "-"), ctx)
}

/// 组装模型库 Strata 直启参数（对齐 Strata v0.2.25 `strata launch` CLI）。
/// 留空的 `--kv` / `--parallel` 不强行传死值，交由引擎按模型（Qwen / Inkling）与显卡自动选优。
pub(super) fn build_strata_direct_args(
    m: &crate::model_store::LlamaModel,
    port: &str,
    lan: bool,
) -> Vec<String> {
    let ctx = {
        let v = m.params.ctx.trim();
        if v.is_empty() { "128k".to_string() } else { v.to_string() }
    };
    let tune = {
        let v = m.params.tune.trim();
        if v.is_empty() { "skip".to_string() } else { v.to_string() }
    };
    let access = if lan { "lan" } else { "local" };
    let preset = strata_model_preset(m);

    let mut args: Vec<String> = vec![
        "launch".into(),
        "--model-path".into(),
        m.path.clone(),
        "--context".into(),
        ctx,
        "--access".into(),
        access.into(),
        "--port".into(),
        port.to_string(),
        "--tune".into(),
        tune,
        "--save-preset".into(),
        preset,
        "--no-tui".into(),
        "--yes".into(),
    ];

    let push_opt = |args: &mut Vec<String>, flag: &str, raw: &str| {
        let v = raw.trim();
        if !v.is_empty() {
            args.push(flag.into());
            args.push(v.to_string());
        }
    };
    if let Some(kv) = sanitize_strata_kv(&m.params.kv) {
        args.push("--kv".into());
        args.push(kv);
    }
    push_opt(&mut args, "--parallel", &m.params.parallel);
    let vis = m.params.vision.trim();
    if !vis.is_empty() && vis != "auto" {
        args.push("--vision".into());
        args.push(vis.to_string());
    }
    push_opt(&mut args, "--drafting", &m.params.drafting);
    push_opt(&mut args, "--draft", &m.params.draft);
    push_opt(&mut args, "--draft-vocab", &m.params.draft_vocab);
    push_opt(&mut args, "--mtp", &m.params.mtp);
    // 注意：`strata launch` CLI 不支持 --ple-gguf / --ngram（它们是底层引擎 strata-*.json 参数），
    // 传给 strata launch 会直接报错退出；Strata 会自动发现同目录伴随文件与分片。
    push_opt(&mut args, "--split-engine", &m.params.split_engine);
    push_opt(&mut args, "--gpu", &m.params.gpu);

    if m.params.no_api_key {
        args.push("--no-api-key".into());
    } else {
        let key = m.params.api_key.trim();
        if !key.is_empty() && valid_api_key(key) {
            args.push("--api-key".into());
            args.push(key.to_string());
        }
    }

    match m.params.turbo.trim() {
        "turbo" => args.push("--turbo".into()),
        "turbo-max" => args.push("--turbo-max".into()),
        _ => {}
    }
    if m.params.fast_kernels {
        args.push("--fast-kernels".into());
    }
    if m.params.deterministic {
        args.push("--deterministic".into());
    }
    if m.params.kv_prealloc {
        args.push("--set".into());
        args.push("STRATA_INK_KV_PREALLOC=1".into());
    }
    if m.params.lazy_load {
        args.push("--set".into());
        args.push("lazy-load=1".into());
    }
    let kvo = m.params.kv_offload.trim();
    if !kvo.is_empty() {
        args.push("--set".into());
        args.push(format!("kv-offload={}", kvo));
    }
    let idle = m.params.idle_unload.trim();
    if !idle.is_empty() {
        args.push("--set".into());
        args.push(format!("idle-unload={}", idle));
    }
    let kvr = m.params.kv_resident.trim();
    if !kvr.is_empty() {
        args.push("--set".into());
        args.push(format!("kv-resident={}", kvr));
    }
    if m.params.tune_allow_small {
        args.push("--tune-allow-small".into());
    }
    let extra_clean = m.params.extra.replace(['\r', '\n'], " ");
    args.extend(parse_extra_args(&extra_clean));
    args
}

/// 用 Strata 引擎直启模型库里的模型。
///
/// 和 llama.cpp 那套参数完全不同：Strata 自己管显存分配与专家路由，
/// 支持 `--context / --kv / --parallel / --vision / --drafting / --draft / --gpu / --api-key / --no-api-key / --turbo / --fast-kernels / --deterministic` 等参数。
pub fn start_strata_direct(
    strata_bin: &str,
    m: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> Result<String, String> {
    let _launch_guard = launch_serial_lock().lock().unwrap_or_else(|e| e.into_inner());
    if strata_bin.trim().is_empty() {
        return Err(crate::i18n::t("Strata 引擎路径未知，请到设置页点「检测最新版」").to_string());
    }
    if !std::path::Path::new(strata_bin).exists() {
        return Err(crate::tf!("找不到 Strata 可执行文件：{}", strata_bin));
    }
    if !std::path::Path::new(&m.path).is_file() {
        return Err(crate::tf!("模型文件不存在：{}", m.path));
    }
    let mm = m.mmproj.trim();
    if !mm.is_empty() && !std::path::Path::new(mm).is_file() {
        return Err(crate::tf!("视觉文件不存在：{}（请在详情页清除或重新选择）", mm));
    }

    let port = port_override
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| p.to_string())
        .unwrap_or_else(|| {
            if m.port.trim().is_empty() {
                model_default_port(m).to_string()
            } else {
                m.port.trim().to_string()
            }
        });

    // 防重入：同一模型仍在启动或运行中时不自杀重启
    let mkey = format!("m:{}", m.name);
    if launch_pid_alive(&mkey) || launch_in_flight(&mkey) {
        return Ok(crate::tf!("{} 正在启动或运行中，要重来请先点「停止」", m.name));
    }
    // 同组互斥：先清理本启动器拉起的模型库进程，再轮询等待端口释放后做冲突检查
    kill_owned_model_pids();
    for _ in 0..6 {
        if !port_listening_fresh(&port) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if port_listening_fresh(&port) {
        return Err(crate::tf!(
            "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情里换个端口",
            port,
            port_owner(&port)
        ));
    }

    let log = model_log_path(m);
    if let Some(parent) = std::path::Path::new(&log).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // 每次启动截断旧日志，文件被占用时再回退追加
    let out = std::fs::File::create(&log)
        .or_else(|_| std::fs::OpenOptions::new().create(true).append(true).open(&log))
        .ok();

    let launch_args = build_strata_direct_args(m, &port, lan_share());

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let low = strata_bin.to_ascii_lowercase();
        let mut c = if low.ends_with(".cmd") || low.ends_with(".bat") {
            let mut c = crate::proc::hidden(crate::proc::sys_tool("cmd"));
            c.arg("/c").arg(strata_bin).args(&launch_args);
            c
        } else {
            let mut c = crate::proc::hidden(strata_bin);
            c.args(&launch_args);
            c
        };
        c.stdin(std::process::Stdio::null());
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let mut c = detached_cmd(strata_bin);
        c.args(&launch_args).stdin(std::process::Stdio::null());
        c
    };

    if let Some(f) = out {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(f2);
            cmd.stderr(f);
        }
    }

    match cmd.spawn() {
        Ok(mut child) => {
            std::thread::sleep(std::time::Duration::from_millis(350));
            if let Ok(Some(st)) = child.try_wait() {
                let tail = read_tail_lines(&log, 3);
                let last = tail
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("没有任何输出")
                    .trim()
                    .to_string();
                let code = match st.code() {
                    Some(c) => crate::tf!("退出码 {}", c),
                    None => "被中断".to_string(),
                };
                return Err(crate::tf!("启动失败（{}）：{}", code, last));
            }
            let pid = child.id();
            reap_in_background(child);
            let mkey = format!("m:{}", m.name);
            record_launch_pid(&mkey, pid);
            mark_launch(&mkey);
            set_port_override(&mkey, &port);
            if m.params.no_api_key {
                metrics::set_port_api_key(&port, "");
            } else {
                metrics::set_port_api_key(&port, &m.params.api_key);
            }
            let url = format!("http://127.0.0.1:{}/v1", port);
            let lan_note = if lan_share() {
                crate::i18n::t("，局域网可访问")
            } else {
                ""
            };
            Ok(crate::tf!(
                "已用 Strata 启动 {}（端口 {}{}，PID {}），接口 {}；Strata 加载要两三分钟",
                m.name,
                port,
                lan_note,
                pid,
                url
            ))
        }
        Err(e) => Err(crate::tf!("启动失败：{}", e)),
    }
}

/// 停止直接启动的模型（先按记录 PID 杀进程树，再按该模型实际监听端口精准兜底——
/// 特别是 Strata 直启记录的是 cmd.exe PID，cmd 退出后子服务仍监听端口，必须按端口再清一次）。
pub fn stop_llama_direct(model: &crate::model_store::LlamaModel) -> String {
    flush_usage();
    let mkey = format!("m:{}", model.name);
    let port = port_override_for(&mkey).unwrap_or_else(|| {
        if model.port.is_empty() {
            model_default_port(model).to_string()
        } else {
            model.port.clone()
        }
    });
    let _ = kill_launch_pid(&mkey);
    clear_launch_mark(&mkey);
    clear_port_override(&mkey);
    #[cfg(target_os = "windows")]
    {
        // 不管 kill_launch_pid 是否命中记录，只要该端口上还有监听进程（例如 Strata cmd 退出后残留的子服务），
        // 都按端口精确杀掉其进程树，绝不按镜像名全局强杀外部进程。
        if let Some((pid, _)) = port_proc(&port) {
            kill_pid_tree(pid);
        }
        invalidate_port_cache();
        crate::tf!("已停止 {}", model.name)
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(pid_str) = port_pid(&port) {
            if let Ok(pid) = pid_str.trim().parse::<u32>() {
                kill_pid_tree(pid);
            }
        } else {
            let mut pk = crate::proc::hidden("pkill");
            pk.args([
                "-f",
                &format!("llama-server .*--port(=|[[:space:]]+){}([[:space:]]|$)", port),
            ]);
            let _ = crate::system::run_cmd_timeout(pk, std::time::Duration::from_secs(5), false);
        }
        invalidate_port_cache();
        crate::tf!("已停止 {}", model.name)
    }
}

/// 直接启动模型的日志路径（统一落盘到应用数据目录，避免污染 macOS / Linux 用户主目录）。
fn model_log_path(model: &crate::model_store::LlamaModel) -> PathBuf {
    let safe_name = model
        .name
        .replace(['/', '\\', ' ', ':', '*', '?', '"', '<', '>', '|'], "_");
    crate::engine::appdata_dir().join(format!("{}.log", safe_name))
}

/// 模型日志文件路径（给 UI 显示用）。
pub fn model_log_path_display(model: &crate::model_store::LlamaModel) -> String {
    model_log_path(model).display().to_string()
}

/// 读取模型库模型的日志尾部。
pub fn read_model_log_tail(model: &crate::model_store::LlamaModel, lines: usize) -> String {
    read_tail_lines(&model_log_path(model), lines)
}

/// 清空模型库模型的日志文件（模型页「清空日志」按钮）。
pub fn clear_model_log(model: &crate::model_store::LlamaModel) -> bool {
    std::fs::File::create(model_log_path(model)).is_ok()
}

/// 停止脚本（按平台）。
pub fn stop_script(s: &ModelScript) -> String {
    flush_usage();
    let skey = script_key(s);
    clear_launch_mark(&skey);
    #[cfg(target_os = "windows")]
    {
        // 1. 先按本启动器记录的 cmd PID 整棵进程树精准收掉（taskkill /F /T /PID），
        //    不会误伤外部同名 llama-server.exe / strata.exe。
        let _ = kill_launch_pid(&skey);
        // 2. 再按实际监听端口和脚本名兜底清理残留子进程（如脱离进程树的 ComfyUI python）。
        //    端口必须用「实际监听的那个」：局域网共享时脚本跑在 8091，而脚本里
        //    写的是 8081，只看 s.port 会漏掉真正占着端口的 python。
        //    关键：所有参数经环境变量传入，且明确排除 `$_.ProcessId -ne $PID`，
        //    防止 PowerShell 自身命令行命中脚本名而在循环中途自杀导致后续进程漏杀。
        let raw_port = port_override_for(&skey).unwrap_or_else(|| s.port.clone());
        let port = if raw_port.trim().parse::<u16>().is_ok_and(|n| n > 0) {
            raw_port.trim().to_string()
        } else {
            String::new()
        };
        let script_name = s
            .path
            .file_name()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_string();
        if !script_name.is_empty() || !port.is_empty() {
            let ps = "$ids=@(); \
$p=$env:AI_STOP_PORT; $sn=$env:AI_STOP_SN; \
if ($p) { $ids += (Get-NetTCPConnection -LocalPort ([int]$p) -State Listen -ErrorAction SilentlyContinue).OwningProcess }; \
$procs = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue; \
if ($sn) { $ids += ($procs | Where-Object { $_.ProcessId -ne $PID -and $_.Name -match '^(cmd|conhost|bash|sh|pythonw?|llama-server|strata|sd-server|sd|ai-launcher)' -and $_.CommandLine -and $_.CommandLine.IndexOf($sn, [System.StringComparison]::OrdinalIgnoreCase) -ge 0 }).ProcessId }; \
if ($p) { $pr = '(^|\\s)--port(\\s+|=)' + [regex]::Escape($p) + '(\\s|$)'; $ids += ($procs | Where-Object { $_.ProcessId -ne $PID -and $_.Name -like 'python*' -and $_.CommandLine -and $_.CommandLine -match '[/\\\\]main\\.py(\\s|\"|$)' -and $_.CommandLine -match $pr }).ProcessId }; \
$ids | Where-Object { $_ -and $_ -ne $PID } | Select-Object -Unique | ForEach-Object { Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }";
            let mut cmd = crate::proc::hidden(sys_tool("powershell"));
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", ps]);
            if port.is_empty() {
                cmd.env_remove("AI_STOP_PORT");
            } else {
                cmd.env("AI_STOP_PORT", &port);
            }
            if script_name.is_empty() {
                cmd.env_remove("AI_STOP_SN");
            } else {
                cmd.env("AI_STOP_SN", &script_name);
            }
            let _ = crate::system::run_cmd_timeout(
                cmd,
                std::time::Duration::from_secs(10),
                false,
            );
        }
        // 停止成功后清掉「上次跑在哪个端口」和「pid 记录」：留着它们，下次启动前
        // 若端口被别的东西占着，会误判成「我们起的」，状态又变成假的运行中。
        clear_port_override(&skey);
        clear_launch_pid(&skey);
        invalidate_port_cache();
        crate::tf!("已停止 {} 号", s.num)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut killed = kill_launch_pid(&skey);
        // 局域网共享时服务跑在 8090 之类的新端口上，脚本自己的 --stop 只会找原端口，
        // 所以先按「实际监听的端口」把进程收掉。
        let port = port_override_for(&skey).unwrap_or_else(|| s.port.clone());
        if let Some(pid) = port_pid(&port) {
            if let Ok(p) = pid.trim().parse::<u32>() {
                kill_pid_tree(p);
                killed = true;
            }
        }
        // 仅在脚本非注释正文确实实现了 --stop 处理时才调用，避免把普通启动脚本重新拉起并阻塞
        let has_stop_handler = s.read_content().lines().any(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#') && t.contains("--stop")
        });
        if has_stop_handler {
            let mut stop_cmd = crate::proc::hidden("bash");
            stop_cmd.arg(&s.path).arg("--stop");
            let _ = crate::system::run_cmd_timeout(
                stop_cmd,
                std::time::Duration::from_secs(8),
                false,
            );
        }
        let port_ok = port.trim().parse::<u16>().is_ok_and(|n| n > 0);
        if !killed && port_ok {
            let p_str = port.trim();
            if s.kind == ScriptKind::Llama {
                let mut pk = crate::proc::hidden("pkill");
                pk.args([
                    "-f",
                    &format!("llama-server .*--port(=|[[:space:]]+){}([[:space:]]|$)", p_str),
                ]);
                let _ = crate::system::run_cmd_timeout(pk, std::time::Duration::from_secs(5), false);
            } else if matches!(s.kind, ScriptKind::Sd | ScriptKind::Diffusers) {
                let mut pk = crate::proc::hidden("pkill");
                pk.args([
                    "-f",
                    &format!(r"main\.py.*--port(=|[[:space:]]+){}([[:space:]]|$)", p_str),
                ]);
                let _ = crate::system::run_cmd_timeout(pk, std::time::Duration::from_secs(5), false);
            }
        }
        clear_port_override(&skey);
        clear_launch_pid(&skey);
        invalidate_port_cache();
        crate::tf!("已停止 {} 号", s.num)
    }
}

#[cfg(test)]
mod launch_export_tests {
    use super::export_model_to_script_in;
    use crate::model_store::{LlamaModel, ModelParams};

    #[test]
    fn test_export_model_to_script_in_llama_and_strata() {
        let base = std::env::temp_dir().join(format!("ai_launcher_export_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let llama_m = LlamaModel {
            name: "Qwen3-8B:Q4".into(),
            path: "/models/Qwen3-8B-Q4_K_M.gguf".into(),
            port: "8095".into(),
            note: "我的常用对话模型".into(),
            params: ModelParams {
                ctx: "8192".into(),
                ngl: "99".into(),
                ..Default::default()
            },
            ..Default::default()
        };

        let sh_path = export_model_to_script_in(&base, false, "/opt/llama", "", &llama_m).unwrap();
        assert!(sh_path.starts_with(base.join("llama")));
        assert_eq!(sh_path.extension().and_then(|e| e.to_str()), Some("sh"));
        let sh_text = std::fs::read_to_string(&sh_path).unwrap();
        assert!(sh_text.contains("#!/usr/bin/env bash"));
        assert!(sh_text.contains("# @kind llama"));
        assert!(sh_text.contains("# @name Qwen3-8B:Q4"));
        assert!(sh_text.contains("# @port 8095"));
        assert!(sh_text.contains("# @note 我的常用对话模型"));
        assert!(sh_text.contains("--ctx-size 8192"));

        let strata_m = LlamaModel {
            name: "Inkling-2".into(),
            path: "/models/Inkling-2.strata".into(),
            port: "8195".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        let bat_path = export_model_to_script_in(&base, true, "", "strata", &strata_m).unwrap();
        assert!(bat_path.starts_with(base.join("strata")));
        assert_eq!(bat_path.extension().and_then(|e| e.to_str()), Some("bat"));
        let bat_text = std::fs::read_to_string(&bat_path).unwrap();
        assert!(bat_text.contains("\r\n"));
        assert!(bat_text.contains("rem @kind strata"));
        assert!(bat_text.contains("rem @name Inkling-2"));
        assert!(bat_text.contains("rem @port 8195"));

        let _ = std::fs::remove_dir_all(&base);
    }
}

