//! 脚本形态（llama/strata/ComfyUI/SD）的启停执行与 `.lan/` 副本管理。

use super::*;
use super::direct::read_strata_config_api_key;

/// 去掉 Strata 脚本命令行里原有的 `--api-key <val>` / `--api-key=<val>` / `--no-api-key` 参数。
/// 注释行不动；保留引号格式、CRLF/LF 与末尾换行。
pub(in crate::script) fn strip_api_key_flags(content: &str) -> String {
    let content_is_bat = content.to_ascii_lowercase().contains("@echo off")
        || content.to_ascii_lowercase().contains("%~dp0")
        || content.contains("\r\n");
    fn strip_line(line: &str, is_bat: bool, pending_drop_val: &mut bool) -> String {
        let mut tokens: Vec<(usize, usize, usize, String)> = Vec::new();
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            let ws_start = i;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let tok_start = i;
            let mut unquoted = String::new();
            let mut quote: Option<u8> = None;
            while i < bytes.len() {
                let b = bytes[i];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    } else {
                        unquoted.push(b as char);
                    }
                    i += 1;
                } else if b == b'"' || (!is_bat && b == b'\'') {
                    quote = Some(b);
                    i += 1;
                } else if b.is_ascii_whitespace() {
                    break;
                } else {
                    unquoted.push(b as char);
                    i += 1;
                }
            }
            tokens.push((ws_start, tok_start, i, unquoted));
        }

        if tokens.is_empty() {
            return line.to_string();
        }

        let mut drop_flags = vec![false; tokens.len()];
        let mut idx = 0usize;
        if *pending_drop_val {
            let nv = tokens[0].3.as_str();
            if nv != "^" && nv != "\\" {
                drop_flags[0] = true;
                idx = 1;
            }
            *pending_drop_val = false;
        }
        while idx < tokens.len() {
            let low = tokens[idx].3.to_ascii_lowercase();
            if low == "--no-api-key"
                || low.starts_with("--api-key=")
                || low.starts_with("--api-key-file=")
            {
                drop_flags[idx] = true;
            } else if low == "--api-key" || low == "--api-key-file" {
                drop_flags[idx] = true;
                if let Some(next) = tokens.get(idx + 1) {
                    let nv = next.3.as_str();
                    if nv == "^" || nv == "\\" {
                        *pending_drop_val = true;
                    } else if !nv.starts_with("--") {
                        drop_flags[idx + 1] = true;
                        idx += 1;
                    }
                }
            }
            idx += 1;
        }
        if !drop_flags.iter().any(|&d| d) {
            return line.to_string();
        }

        let mut out = String::with_capacity(line.len());
        let mut first_kept = true;
        for (idx, &(ws_start, tok_start, tok_end, _)) in tokens.iter().enumerate() {
            if drop_flags[idx] {
                continue;
            }
            if first_kept {
                // 仅保留行首缩进空白（tokens[0].1 是行首空白长度），绝不把行首被剥离的 flag 原样拼回
                let indent_end = tokens.first().map(|t| t.1).unwrap_or(0);
                out.push_str(&line[0..indent_end]);
                first_kept = false;
            } else {
                out.push_str(&line[ws_start..tok_start]);
            }
            out.push_str(&line[tok_start..tok_end]);
        }
        if first_kept {
            return String::new();
        }
        // 仅保留最后一个 token 之后的尾随空白，避免把行尾被剥离的 --api-key / --no-api-key 重新拼回
        let trailing_start = tokens.last().map(|t| t.2).unwrap_or(line.len());
        out.push_str(&line[trailing_start..]);
        out
    }

    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let mut out: Vec<String> = Vec::new();
    let mut pending_drop_val = false;
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if is_script_comment_line(line) {
            out.push(line.to_string());
        } else {
            out.push(strip_line(line, content_is_bat, &mut pending_drop_val));
        }
    }
    let mut text = out.join(nl);
    if trailing_nl {
        text.push_str(nl);
    }
    text
}

/// 去掉 Strata `run-*.bat` 里的 `--open`（用户在启动器里关了自动开浏览器）。
/// Strata 的 server.py 不读 AI_OPEN_BROWSER，脚本里写死的 `--open` 会直接开网页。
/// 注释行不动；保留其它参数与换行风格。
pub(in crate::script) fn strip_open_flag(content: &str) -> String {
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
        let mut cur = line.to_string();
        loop {
            let next = re
                .replace_all(&cur, |caps: &regex::Captures| {
                    let lead = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                    let trail = caps.get(2).map(|m| m.as_str()).unwrap_or("");
                    if !lead.is_empty() && !trail.is_empty() {
                        trail.to_string()
                    } else {
                        String::new()
                    }
                })
                .into_owned();
            if next == cur {
                break;
            }
            cur = next;
        }
        out.push(cur);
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
pub(in crate::script) fn rewrite_port_text(content: &str, old: &str, new: &str) -> String {
    let old = old.trim();
    let new = new.trim();
    if old.is_empty() || old == new {
        return content.to_string();
    }
    let old_esc = regex::escape(old);
    // 使用词边界与非数字后缀校验，防止例如 80 误改 8080 或 MY_PORT=8080
    // --port 也认 `"--port" "8080"` 这种逐参数加引号的写法（Strata 导入脚本）。
    let pats = [
        format!(r#"(?i)(?P<pfx>(?:^|[^A-Za-z0-9_-])PORT=["']?){}(?P<sfx>["']?(?:[^0-9]|$))"#, old_esc),
        format!(
            r#"(?i)(?P<pfx>(?:^|[^A-Za-z0-9_-])PORT=["']?\$\{{[A-Za-z_][A-Za-z0-9_]*:-){}(?P<sfx>\}}["']?(?:[^0-9]|$))"#,
            old_esc
        ),
        format!(
            r#"(?P<pfx>(?:^|[\s"'])--port(?:["']?\s*=\s*|["']?\s+["']?)){}(?P<sfx>["']?(?:[^0-9]|$))"#,
            old_esc
        ),
        format!(
            r#"(?P<pfx>(?:^|[\s"'])-p(?:["']?\s*=\s*|["']?\s+["']?)){}(?P<sfx>["']?(?:[^0-9]|$))"#,
            old_esc
        ),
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

/// `.lan/` 下副本的唯一文件名：带引擎分组前缀（`llama__01-xxx.bat` / `strata__01-xxx.bat`），
/// 保持平铺深度不变（不破坏 `%~dp0..\*-path.bat`），同时彻底避免跨分组同名脚本互相覆盖。
pub(in crate::script) fn lan_copy_filename(s: &ModelScript) -> String {
    let base = s
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("lan-{}.bat", s.num));
    format!("{}__{}", kind_dir(s.kind), base)
}

fn is_sh_script(s: &ModelScript) -> bool {
    s.path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("sh"))
}

fn is_bat_script(s: &ModelScript) -> bool {
    s.path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

pub(in crate::script) fn make_port_override_script_in(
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
    let has_api_key_extra = parse_extra_args(extra_args).iter().any(|t| {
        let low = t.to_ascii_lowercase();
        low == "--api-key" || low.starts_with("--api-key=")
    });
    let content = if has_api_key_extra {
        strip_api_key_flags(&content)
    } else {
        content
    };
    // 防止非 UTF-8（GBK/ANSI）原脚本与含非 ASCII 的 extra_args 拼接出混合编码损坏
    if !is_utf8 && extra_args.chars().any(|c| (c as u32) > 0xFF) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "非 UTF-8 编码脚本无法安全注入含中文的额外参数，请先将脚本另存为 UTF-8 编码",
        ));
    }
    let rewritten = rewrite_port_text(&content, &s.port, new_port);
    let rewritten = inject_extra_args(&rewritten, extra_args);
    // 保持 .lan/ 单层平铺（%~dp0..\xxx-path.bat 才能找到上一级路径文件），
    // 文件名带分组前缀避免不同分组的同名脚本互相覆盖。
    std::fs::create_dir_all(dir)?;
    let work = dir.join(lan_copy_filename(s));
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
    let is_sh = is_sh_script(s);
    if cfg!(target_os = "windows") && !is_sh {
        // Windows 的 cmd 对纯 LF 换行的 .bat 会按块乱读（set "PORT=..." 被拆成碎片），
        // 一律转成 CRLF 再写；.sh 副本保留 LF。
        let mut crlf = String::with_capacity(rewritten.len() + rewritten.len() / 8);
        for line in rewritten.lines() {
            crlf.push_str(line);
            crlf.push_str("\r\n");
        }
        let bytes = encode_out(&crlf);
        crate::config::atomic_write(&work, &bytes)?;
    } else {
        // Linux/macOS 的 bash 以及 Windows Git Bash 见到 CRLF 会报异常，统一规范为 LF 再写。
        let lf = rewritten.replace("\r\n", "\n");
        let bytes = encode_out(&lf);
        crate::config::atomic_write(&work, &bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&work, std::fs::Permissions::from_mode(0o700));
        }
    }

    // 不再套 _run 包装器：启动器自己把 cmd 的 stdout/stderr 指向日志文件，
    // 包装器里再 >> 一次会开两个句柄写同一个文件，内容会交错。
    Ok(work)
}

/// 清掉 .lan/ 里「不再对应任何当前脚本」的副本（脚本被删/改名/切换带前缀命名后会留下孤儿）。
pub(in crate::script) fn cleanup_stale_lan_copies_in(dir: &std::path::Path, scripts: &[ModelScript]) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let live: std::collections::HashSet<String> = scripts.iter().map(lan_copy_filename).collect();
    let mut removed = 0;
    for entry in rd.flatten() {
        let fname = entry.file_name().to_string_lossy().to_string();
        if !live.contains(&fname) && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

pub fn cleanup_stale_lan_copies(scripts: &[ModelScript]) -> usize {
    cleanup_stale_lan_copies_in(&scripts_dir().join(".lan"), scripts)
}


/// 启动脚本：先停掉其他正在运行的（互斥），然后后台启动。
/// 通过环境变量覆盖脚本默认路径（llama/sd/comfy）。
pub fn start_script(
    s: &ModelScript,
    all: &[ModelScript],
    paths: &LaunchPaths,
    port_override: Option<&str>,
) -> Result<String, String> {
    start_script_keeping(s, all, paths, port_override, &[])
}

/// 启动脚本并在同组清场时保留指定常驻小模型进程不杀。
pub fn start_script_keeping(
    s: &ModelScript,
    all: &[ModelScript],
    paths: &LaunchPaths,
    port_override: Option<&str>,
    keep_residents: &[String],
) -> Result<String, String> {
    let _launch_guard = launch_serial_lock().lock().unwrap_or_else(|e| e.into_inner());
    // 只在同一互斥组内清场：llama/strata 一组、ComfyUI/SD 一组，两组可各跑一个
    let _ = take_script_log_note();
    let group = kind_group(s.kind);
    let skey = script_key(s);
    // 防重入：同一脚本还在「启动中/运行中」时先拦截，避免连点把同组其它脚本误停掉再返回
    let disp_no = script_display_no(s);
    if launch_pid_alive(&skey) {
        return Ok(crate::tf!(
            "{} 号已经在启动或运行中，要重来请先点「停止」",
            disp_no
        ));
    }
    if launch_in_flight(&skey) {
        trace("[exit] in_flight -> Ok(正在启动中)");
        return Ok(crate::tf!("{} 号正在启动中，请稍候…", disp_no));
    }

    // 端口合法性前置校验与规范化：在停掉同组已运行模型前先拦截无效端口，并去除前导零/冒号，避免与 API Key / 端口表错配。
    let raw_want_port = port_override
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .unwrap_or(s.port.trim());
    let want_port_norm = normalize_port_token(raw_want_port);
    if !raw_want_port.is_empty() && want_port_norm.is_empty() {
        return Err(crate::tf!("端口 \"{}\" 无效，请填写 1~65535 之间的数字", raw_want_port));
    }
    let want_port = want_port_norm.as_str();
    let is_sh = is_sh_script(s) || (!cfg!(target_os = "windows") && !is_bat_script(s));
    #[cfg(target_os = "windows")]
    {
        if is_sh && find_bash().is_none() {
            return Err(format!(
                "{} 是 .sh 脚本，需要 bash 才能启动：请安装 Git for Windows，或改用同编号的 .bat",
                s.path.display()
            ));
        }
    }

    let mut stopped = Vec::new();
    for other in all {
        if script_key(other) != skey
            && (other.running || other.loading)
            && kind_group(other.kind) == group
        {
            super::stop::stop_script_unlocked(other);
            stopped.push(script_display_no(other));
        }
    }
    // 对话类只清掉本启动器「模型库直启」拉起的非常驻进程，不按镜像名误杀外部同名进程
    if group == 0 {
        kill_owned_model_pids_except(keep_residents);
    }

    trace(&format!(
        "[enter] num={} want_port={} override={:?}",
        s.num,
        want_port,
        port_override
    ));
    // 刚停掉同组脚本或模型库直启服务时，短暂轮询等待系统释放 socket，避免切换引擎误报端口占用
    if !stopped.is_empty() || group == 0 {
        for _ in 0..6 {
            if !port_listening_fresh(want_port) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    if port_listening_fresh(want_port) {
        trace(&format!("[exit] 端口 {} 已被占用 -> Err", want_port));
        return Err(format!(
            "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情页换个端口",
            want_port,
            port_owner(want_port)
        ));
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

    // 局域网共享 / ComfyUI 调参都是「不碰原脚本，生成一份副本再跑」：
    // 共享时改端口，调参时把 @comfy_args 追加到启动行。
    let mut extra_args = {
        let raw = read_meta(&s.path, "@comfy_args").unwrap_or_default();
        let toks = parse_extra_args(&raw);
        toks.iter()
            .map(|t| {
                if is_sh {
                    sh_quote_arg(t)
                } else {
                    // 注入到 .bat/.cmd 文本的字面 % 必须写成 %%，否则 cmd 会展开 %VAR%
                    bat_quote_arg(&t.replace('%', "%%"))
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut strata_cfg_based = false;
    let mut strata_has_open = false;
    let mut strata_effective_key: Option<String> = None;
    let mut strata_cfg_dir: Option<std::path::PathBuf> = None;
    // Strata 的视觉开关：@vision 非空且不是 auto 时追加 --vision <值>（off/on/gpu/cpu）。
    // 默认（不配置）交给 strata 自己判断：模型能读图、引擎有 picture reader 就自动开。
    if s.kind == ScriptKind::Strata {
        // 导入的 Strata 脚本是 `serve\server.py --engine strata --config <run.json>` 包装器：
        // 它的图片开关在运行配置里，server.py 不认 `--vision <值>`，硬塞会让它启动即退。
        let content = s.read_content();
        let script_dir = s.path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let strata_cfg_path = strata_run_config_path(&content, script_dir);
        let config_based = strata_cfg_path.is_some();
        strata_cfg_based = config_based;
        if config_based {
            if let Some(ref cp) = strata_cfg_path {
                if let Ok(raw) = std::fs::read_to_string(cp) {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(
                        raw.trim_start_matches('\u{FEFF}'),
                    ) {
                        let cfg_cwd = v.get("cwd").and_then(|s| s.as_str()).unwrap_or("");
                        let (work_dir, _, _) =
                            super::tune::resolve_strata_server_entry(cfg_cwd, &paths.strata);
                        let _ = super::tune::repair_stale_strata_config_cwd(cp, &work_dir);
                        let _ = super::tune::repair_missing_strata_config_tokenizer(cp);
                        let _ = super::tune::repair_incompatible_strata_config_args(cp);
                    }
                }
            }
            strata_has_open = content.lines().any(|l| {
                !is_script_comment_line(l) && l.to_ascii_lowercase().contains("--open")
            });
            // 从 Strata 原生导入的 run-*.bat 通常没写 --host %LAN_HOST%，仅靠环境变量 LAN_HOST 不会让 server.py 监听 0.0.0.0；
            // 开启局域网共享且脚本未引用 LAN_HOST 变量（含 ${LAN_HOST:-127.0.0.1}）时，显式追加 --host 0.0.0.0。
            if lan_share() && !script_uses_lan_host_var(&content) {
                if !extra_args.trim().is_empty() {
                    extra_args.push(' ');
                }
                extra_args.push_str("--host 0.0.0.0");
            }
            strata_cfg_dir = strata_cfg_path
                .as_ref()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()));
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
        // 固定 API Key：设置页全局 Strata API Key 最优先，其次脚本 @api_key；否则按运行配置或随机生成。
        // （server.py 与 strata launch 均支持 --api-key）
        let global_key = global_strata_api_key();
        let fixed_key = if !global_key.is_empty() && valid_api_key(&global_key) {
            Some(global_key)
        } else {
            read_meta(&s.path, "@api_key")
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty() && valid_api_key(k))
        };
        if let Some(k) = fixed_key {
            if !extra_args.trim().is_empty() {
                extra_args.push(' ');
            }
            extra_args.push_str("--api-key ");
            if is_sh {
                extra_args.push_str(&sh_quote_arg(&k));
            } else {
                extra_args.push_str(&bat_quote_arg(&k.replace('%', "%%")));
            }
            strata_effective_key = Some(k);
        } else {
            strata_effective_key = metrics::extract_inline_api_key(&content).or_else(|| {
                if metrics::script_has_no_api_key(&content) {
                    None
                } else {
                    strata_cfg_path.as_deref().and_then(read_strata_config_api_key)
                }
            });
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
    let script_port_norm = normalize_port_token(&s.port);
    let override_port = port_override
        .map(normalize_port_token)
        .filter(|np| !np.is_empty() && np != &script_port_norm);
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
                .or_else(|| {
                    let p = std::path::Path::new(paths.strata.trim());
                    if p.as_os_str().is_empty() {
                        None
                    } else if p.is_dir() {
                        Some(p.to_path_buf())
                    } else {
                        p.parent().filter(|d| d.is_dir()).map(|d| d.to_path_buf())
                    }
                }),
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
            if s.kind == ScriptKind::Strata {
                if let Some(sb) = resolve_unix_strata_bin(&paths.strata) {
                    cmd.env("STRATA_BIN", &sb);
                    cmd.env("STRATA", &sb);
                }
            }
        } else {
            // Windows .bat/.cmd 统一走 format_win_cmd_batch_arg（双层引号包裹，保留已设置的 cwd / env / stdio）。
            use std::os::windows::process::CommandExt;
            let lp_str = launch_path.to_string_lossy().to_string();
            if crate::proc::has_win_cmd_meta(&lp_str) || lp_str.ends_with('\\') {
                return Err(crate::tf!(
                    "拒绝启动：脚本路径包含不安全的 cmd 元字符或以反斜杠结尾：{}",
                    lp_str
                ));
            }
            cmd.raw_arg("/d")
                .raw_arg("/v:off")
                .raw_arg("/c")
                .raw_arg(crate::proc::format_win_cmd_batch_arg::<&str>(&lp_str, &[]));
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
                } else {
                    cmd.stdout(std::process::Stdio::null());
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
        let want_cwd: Option<std::path::PathBuf> = match s.kind {
            ScriptKind::Sd => if paths.comfy.is_empty() { None } else { Some(std::path::PathBuf::from(&paths.comfy)) },
            ScriptKind::Strata => strata_cfg_dir
                .filter(|d| d.is_dir())
                .or_else(|| {
                    let p = std::path::Path::new(paths.strata.trim());
                    if p.as_os_str().is_empty() {
                        None
                    } else if p.is_dir() {
                        Some(p.to_path_buf())
                    } else {
                        p.parent().filter(|d| d.is_dir()).map(|d| d.to_path_buf())
                    }
                }),
            ScriptKind::Diffusers => if paths.sd.is_empty() { None } else { Some(std::path::PathBuf::from(&paths.sd)) },
            ScriptKind::Llama => if paths.llama.is_empty() { None } else { Some(std::path::PathBuf::from(&paths.llama)) },
        };
        if let Some(p) = want_cwd {
            if p.is_dir() {
                cmd.current_dir(p);
            }
        }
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
        if s.kind == ScriptKind::Strata {
            if let Some(sb) = resolve_unix_strata_bin(&paths.strata) {
                cmd.env("STRATA_BIN", &sb);
                cmd.env("STRATA", &sb);
            }
        }
        cmd.spawn()
    };

    match out {
        Ok(mut child) => {
            // spawn 成功后立刻登记 PID（Windows/Unix 统一），避免 350ms 等待窗内停止/重入漏认领。
            record_launch_pid(&skey, child.id());
            // 起完等一小会儿：脚本里 cd / %WRAP% 失败会在毫秒级退出。
            // 这时若照报「已启动」就是在骗人，把退出码和日志尾行直接说出来。
            std::thread::sleep(std::time::Duration::from_millis(350));
            let early = child.try_wait();
            if let Ok(Some(st)) = early {
                clear_launch_pid(&skey);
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
            set_port_override(&skey, want_port);
            if s.kind == ScriptKind::Llama {
                let key = TuneParams::from_content(&s.read_content()).api_key;
                metrics::set_port_api_key(want_port, &key);
            } else if s.kind == ScriptKind::Strata {
                metrics::set_port_api_key(want_port, strata_effective_key.as_deref().unwrap_or(""));
            }
            // Linux 后台回收子进程退出状态，防止僵尸进程。
            reap_in_background(child);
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
                Ok(crate::tf!("已发出启动 {} 号{}（加载中，起来后列表会变绿）{}", disp_no, lan_note, note))
            } else {
                Ok(crate::tf!("已发出启动 {} 号{}（停掉 {}，加载中）{}", disp_no, lan_note, stopped.join(","), note))
            }
        }
        Err(e) => Err(crate::tf!("启动失败：{}", e)),
    }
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

/// 解析 Unix / Git Bash 下传给 Strata `.sh` 脚本的 `STRATA_BIN` 可执行路径：
/// 支持直接传入可执行文件，或传入安装目录（按 `strata` / `bin/strata` / `control/bin/strata` 探测）；
/// 路径尚未落盘时原样回落非空字符串。
pub(in crate::script) fn resolve_unix_strata_bin(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = std::path::Path::new(trimmed);
    if p.is_file() {
        return Some(trimmed.to_string());
    }
    if p.is_dir() {
        for rel in ["strata", "bin/strata", "control/bin/strata"] {
            let cand = p.join(rel);
            if cand.is_file() {
                return Some(cand.display().to_string());
            }
        }
    }
    Some(trimmed.to_string())
}

pub(in crate::script) fn script_uses_lan_host_var(content: &str) -> bool {
    content.lines().any(|l| {
        !is_script_comment_line(l)
            && (l.contains("%LAN_HOST%")
                || l.contains("$LAN_HOST")
                || l.contains("${LAN_HOST"))
    })
}

#[cfg(test)]
mod script_run_tests {
    use super::{
        resolve_unix_strata_bin, rewrite_port_text, script_uses_lan_host_var, strip_api_key_flags,
    };

    #[test]
    fn strip_api_key_flags_removes_trailing_middle_and_leading_flags() {
        // 1) 行尾 --api-key <val>、--api-key=<val>、--no-api-key（含尾随空格）
        assert_eq!(
            strip_api_key_flags("strata launch m --port 8080 --api-key oldsecret"),
            "strata launch m --port 8080"
        );
        assert_eq!(
            strip_api_key_flags("strata launch m --port 8080 --api-key=oldsecret  "),
            "strata launch m --port 8080  "
        );
        assert_eq!(
            strip_api_key_flags("strata launch m --port 8080 --no-api-key"),
            "strata launch m --port 8080"
        );
        // 2) 行中带引号的 --api-key "old secret"
        assert_eq!(
            strip_api_key_flags("strata launch --api-key \"old secret\" --port 8080"),
            "strata launch --port 8080"
        );
        // 3) 行首缩进 + --api-key old，且注释行原样保留并维持 CRLF
        let crlf_src = "rem --api-key keepme\r\n  --api-key old --port 8080\r\n";
        assert_eq!(
            strip_api_key_flags(crlf_src),
            "rem --api-key keepme\r\n  --port 8080\r\n"
        );
        // 4) --api-key-file 与无值悬挂 --api-key 不误吞后续 --port
        assert_eq!(
            strip_api_key_flags("llama-server --api-key-file /tmp/k.txt --port 8080"),
            "llama-server --port 8080"
        );
        assert_eq!(
            strip_api_key_flags("llama-server --api-key --port 8080"),
            "llama-server --port 8080"
        );
    }

    #[test]
    fn rewrite_port_text_handles_shell_default_value_syntax() {
        let src = "#!/usr/bin/env bash\nPORT=${SAYA_PORT:-8081}\nexport PORT=\"${PORT:-8081}\"\nMY_PORT=${SAYA_PORT:-8081}\n";
        let out = rewrite_port_text(src, "8081", "18081");
        assert!(out.contains("PORT=${SAYA_PORT:-18081}"), "{out}");
        assert!(out.contains("export PORT=\"${PORT:-18081}\""), "{out}");
        assert!(out.contains("MY_PORT=${SAYA_PORT:-8081}"), "{out}");
    }

    #[test]
    fn resolve_unix_strata_bin_handles_file_dirs_and_fallback() {
        assert_eq!(resolve_unix_strata_bin("   "), None);
        assert_eq!(
            resolve_unix_strata_bin("/nonexistent/strata"),
            Some("/nonexistent/strata".to_string())
        );

        let base = std::env::temp_dir().join(format!(
            "ai_launcher_strata_bin_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // 1) 直接指向可执行文件
        let direct = base.join("strata_custom");
        std::fs::write(&direct, b"#!/bin/sh\n").unwrap();
        assert_eq!(
            resolve_unix_strata_bin(&direct.display().to_string()),
            Some(direct.display().to_string())
        );

        // 2) 目录下的 control/bin/strata
        let dir_ctl = base.join("d_ctl");
        std::fs::create_dir_all(dir_ctl.join("control/bin")).unwrap();
        let ctl_bin = dir_ctl.join("control/bin/strata");
        std::fs::write(&ctl_bin, b"#!/bin/sh\n").unwrap();
        assert_eq!(
            resolve_unix_strata_bin(&dir_ctl.display().to_string()),
            Some(ctl_bin.display().to_string())
        );

        // 3) 目录下的 bin/strata 优先于 control/bin/strata
        let dir_bin = base.join("d_bin");
        std::fs::create_dir_all(dir_bin.join("bin")).unwrap();
        let bin_bin = dir_bin.join("bin/strata");
        std::fs::write(&bin_bin, b"#!/bin/sh\n").unwrap();
        assert_eq!(
            resolve_unix_strata_bin(&dir_bin.display().to_string()),
            Some(bin_bin.display().to_string())
        );

        // 4) 目录根目录下的 strata
        let dir_root = base.join("d_root");
        std::fs::create_dir_all(&dir_root).unwrap();
        let root_bin = dir_root.join("strata");
        std::fs::write(&root_bin, b"#!/bin/sh\n").unwrap();
        assert_eq!(
            resolve_unix_strata_bin(&dir_root.display().to_string()),
            Some(root_bin.display().to_string())
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn script_uses_lan_host_var_detects_shell_default_syntax() {
        assert!(script_uses_lan_host_var(
            "python3 server.py --host \"${LAN_HOST:-127.0.0.1}\" --port 8080\n"
        ));
        assert!(script_uses_lan_host_var(
            "python server.py --host %LAN_HOST% --port 8080\r\n"
        ));
        assert!(!script_uses_lan_host_var(
            "# ${LAN_HOST:-127.0.0.1}\npython3 server.py --port 8080\n"
        ));
    }

    #[test]
    fn strip_open_flag_removes_adjacent_duplicates_without_double_spaces() {
        assert_eq!(
            super::strip_open_flag("python server.py --open --open --port 8080\n"),
            "python server.py --port 8080\n"
        );
        assert_eq!(
            super::strip_open_flag("rem --open\r\npython server.py \"--open\" --port 8080\r\n"),
            "rem --open\r\npython server.py --port 8080\r\n"
        );
    }
}

