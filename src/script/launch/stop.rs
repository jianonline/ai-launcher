//! 模型与脚本进程停止、端口残留清理与模型日志读写。

use super::*;
#[cfg(target_os = "windows")]
use super::script_run::lan_copy_filename;

/// 校验某进程是否属于本启动器可安全停止的本地 AI 推理引擎（防止按端口兜底时误杀 nginx / node / 数据库等外部服务）。
pub(crate) fn is_killable_engine_proc(
    proc_name: &str,
    cmdline: &str,
    expected_model_stem: Option<&str>,
) -> bool {
    let name = proc_name.trim().to_ascii_lowercase();
    let cmd = cmdline.trim().to_ascii_lowercase();

    // 1. 若已知期望模型文件名且命令行明确加载了另一个不同的模型文件，则拒绝误杀
    if let Some(stem) = expected_model_stem
        .map(str::trim)
        .filter(|s| s.chars().count() >= 3)
    {
        let stem_lc = stem.to_ascii_lowercase();
        let has_model_ext = cmd.contains(".gguf") || cmd.contains(".strata");
        if has_model_ext && !cmd_has_stem_boundary(&cmd, &stem_lc) {
            return false;
        }
    }

    // 2. 专有推理引擎二进制名：直接放行；ai-launcher 仅在 --wrap 包装模式下放行，绝不误杀 GUI 主进程
    // 兼容 macOS `lsof -F c` 仅返回前 9 字符截断进程名（如 `llama-ser` / `llama_ser` / `ai-launch`），
    // 截断名必须同时命中完整命令行指纹才放行，绝不误杀无关进程。
    if name.starts_with("llama-server")
        || name.starts_with("llama_server")
        || name.starts_with("strata")
        || name.starts_with("sd-server")
        || name == "sd.exe"
        || name == "sd"
    {
        return true;
    }
    if (name == "llama-ser" || name == "llama_ser")
        && (cmd.contains("llama-server") || cmd.contains("llama_server"))
    {
        return true;
    }
    if name.starts_with("ai-launcher") || name == "ai-launch" {
        return cmd.contains("--wrap");
    }

    // 3. 通用运行时（python / cmd / bash / sh / 空名）：必须命令行命中明确的 AI 引擎指纹才放行
    let is_generic = name.is_empty()
        || name.starts_with("python")
        || name == "cmd.exe"
        || name == "cmd"
        || name == "powershell.exe"
        || name == "powershell"
        || name == "pwsh"
        || name == "pwsh.exe"
        || name == "bash"
        || name == "bash.exe"
        || name == "zsh"
        || name == "sh";
    if is_generic {
        return cmd.contains("llama-server")
            || cmd.contains("llama_server")
            || cmd.contains("strata")
            || cmd_has_script_name(&cmd, "server.py")
            || cmd.contains("comfyui")
            || cmd_has_script_name(&cmd, "main.py")
            || cmd.contains("sd-server")
            || cmd_has_script_name(&cmd, "serve_saya.py")
            || cmd.contains("diffusers")
            || cmd.contains(".gguf")
            || cmd.contains(".strata")
            || cmd.contains("--wrap");
    }

    // 4. 其它非引擎进程名（如 nginx / node / postgres / java / explorer 等）一律不杀
    false
}

/// 按路径/扩展名/参数边界匹配命令行中的模型或脚本 stem（避免 `"qwen"` 误命中 `"qwen-other.gguf"`）。
pub(crate) fn cmd_has_stem_boundary(cmd: &str, stem: &str) -> bool {
    if stem.is_empty() {
        return false;
    }
    let is_sep = |c: char| {
        c.is_whitespace() || matches!(c, '/' | '\\' | '"' | '\'' | '=' | ':' | '.')
    };
    let mut start = 0usize;
    while let Some(rel) = cmd[start..].find(stem) {
        let idx = start + rel;
        let end = idx + stem.len();
        let left_ok = cmd[..idx]
            .chars()
            .next_back()
            .is_none_or(is_sep);
        let right_ok = cmd[end..].chars().next().is_none_or(is_sep);
        if left_ok && right_ok {
            return true;
        }
        let step = cmd[idx..].chars().next().map_or(1, char::len_utf8);
        start = idx + step;
    }
    false
}

/// 按路径/参数边界匹配命令行中的脚本文件名（避免 `domain.py` 误命中 `main.py` 或 `my_server.py` 误命中 `server.py`）。
fn cmd_has_script_name(cmd: &str, script_name: &str) -> bool {
    if script_name.is_empty() {
        return false;
    }
    let mut start = 0usize;
    while let Some(rel) = cmd[start..].find(script_name) {
        let idx = start + rel;
        let end = idx + script_name.len();
        let left_ok = cmd[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || matches!(c, '/' | '\\' | '"' | '\'' | '='));
        let right_ok = cmd[end..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || matches!(c, '"' | '\''));
        if left_ok && right_ok {
            return true;
        }
        start = idx + script_name.len();
    }
    false
}

/// 从 `system::all_processes()` 快照中提取指定 PID 的完整命令行。
pub(crate) fn find_cmdline_for_pid(procs_snap: &str, pid: u32) -> String {
    let pid_str = pid.to_string();
    for line in procs_snap.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&pid_str) {
            if let Some(after) = rest.strip_prefix('|') {
                // Windows: PID|Name|CommandLine
                return after
                    .split_once('|')
                    .map(|(_, c)| c.to_string())
                    .unwrap_or_default();
            } else if rest.starts_with(char::is_whitespace) {
                // Unix: PID Name CommandLine
                return rest.trim_start().to_string();
            }
        }
    }
    String::new()
}

/// 判断 Unix shell 脚本是否真正实现了 `--stop` 参数分支（而非仅在 echo/printf 帮助文本里提到 `--stop`）。
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn script_has_stop_handler(content: &str) -> bool {
    for raw in content.lines() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') || !t.contains("--stop") {
            continue;
        }
        let low = t.to_ascii_lowercase();
        // 跳过纯打印/提示语句
        if low.starts_with("echo ")
            || low.starts_with("printf ")
            || low.starts_with("echo\t")
            || low.starts_with("printf\t")
        {
            continue;
        }
        // 必须像真正的分支判断：case 模式 (`--stop)` / `"--stop")` / `|--stop`) 或条件判断 (`if` / `[` / `[[` / `==` / `=`)
        let is_case_arm = t.contains("--stop)")
            || t.contains("\"--stop\")")
            || t.contains("'--stop')")
            || t.contains("--stop|")
            || t.contains("--stop |")
            || t.contains("|--stop")
            || t.contains("| --stop");
        let is_cond = (t.starts_with("if ")
            || t.starts_with("elif ")
            || t.starts_with("[ ")
            || t.starts_with("[[ "))
            && (t.contains("=") || t.contains("=="))
            && t.split("then")
                .next()
                .is_some_and(|cond| cond.contains("--stop"));
        if is_case_arm || is_cond {
            return true;
        }
    }
    false
}

/// 校验停止脚本所用的监听端口：仅接受 1..=65535 的合法端口，拒绝空值、0 及正则元字符（防注入 `pkill -f`）。
pub(crate) fn valid_stop_port(raw: &str) -> String {
    normalize_port_token(raw)
        .parse::<u16>()
        .ok()
        .filter(|&p| p > 0)
        .map(|p| p.to_string())
        .unwrap_or_default()
}

/// 跨平台提取模型路径的文件名主干（兼容在 macOS/Linux 上读取含 Windows `\` 分隔符的路径）。
pub(crate) fn model_file_stem(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let fname = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    std::path::Path::new(fname)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 停止直接启动的模型（先按记录 PID 杀进程树，再按该模型实际监听端口精准兜底——
/// 特别是 Strata 直启记录的是 cmd.exe PID，cmd 退出后子服务仍监听端口，必须按端口再清一次；
/// 杀前强制校验进程归属，绝不误杀恰好占用该端口的外部无关服务）。
pub fn stop_llama_direct(model: &crate::model_store::LlamaModel) -> String {
    let _launch_guard = launch_serial_lock().lock().unwrap_or_else(|e| e.into_inner());
    flush_usage();
    let mkey = format!("m:{}", model.name);
    let raw_port = port_override_for(&mkey).unwrap_or_else(|| model.port.clone());
    let port = {
        let valid = valid_stop_port(&raw_port);
        if valid.is_empty() {
            model_default_port(model).to_string()
        } else {
            valid
        }
    };
    let model_stem = model_file_stem(&model.path);
    let (mut killed, mut kill_err) = try_kill_launch_pid(&mkey);
    let mut foreign_on_port = false;
    if let Some((pid, pname)) = port_proc(&port) {
        if pid != std::process::id() {
            let snap = crate::system::all_processes();
            let cmdline = find_cmdline_for_pid(&snap, pid);
            if is_killable_engine_proc(&pname, &cmdline, model_stem.as_deref()) {
                match kill_pid_tree(pid) {
                    Ok(()) => killed = true,
                    Err(e) => kill_err = Some(e),
                }
            } else {
                foreign_on_port = true;
            }
        }
    } else if !killed {
        #[cfg(not(target_os = "windows"))]
        {
            if let Ok(port_num) = port.trim().parse::<u16>() {
                if port_num > 0 {
                    let p_str = port_num.to_string();
                    let is_strata = resolve_engine(model) == "strata";
                    if let Some(stem) = model_stem.as_deref() {
                        let snap = crate::system::all_processes();
                        let self_pid = std::process::id();
                        for line in snap.lines() {
                            let mut parts = line.splitn(3, '|');
                            let (Some(pid_s), Some(pname), Some(cmdline)) =
                                (parts.next(), parts.next(), parts.next())
                            else {
                                continue;
                            };
                            let Ok(pid) = pid_s.trim().parse::<u32>() else {
                                continue;
                            };
                            if pid == 0 || pid == self_pid {
                                continue;
                            }
                            if cmd_port(cmdline).as_deref() != Some(p_str.as_str()) {
                                continue;
                            }
                            if !is_strata {
                                let p_lc = pname.to_ascii_lowercase();
                                let c_lc = cmdline.to_ascii_lowercase();
                                if !p_lc.starts_with("llama-server")
                                    && !p_lc.starts_with("llama_server")
                                    && !c_lc.contains("llama-server")
                                    && !c_lc.contains("llama_server")
                                {
                                    continue;
                                }
                            }
                            if is_killable_engine_proc(pname, cmdline, Some(stem)) {
                                match kill_pid_tree(pid) {
                                    Ok(()) => killed = true,
                                    Err(e) => kill_err = Some(e),
                                }
                            }
                        }
                    } else {
                        let pat = if is_strata {
                            format!("(strata|serve/server\\.py|serve\\.server|([[:space:]/\"']|^)server\\.py|llama-server).*(--port|-p)(=|[[:space:]]+)[\"']?{}[\"']?([[:space:]]|$)", p_str)
                        } else {
                            format!("llama-server([[:space:]]|\"|').*(--port|-p)(=|[[:space:]]+)[\"']?{}[\"']?([[:space:]]|$)", p_str)
                        };
                        let mut pk = crate::proc::hidden("pkill");
                        pk.args(["-f", &pat]);
                        let _ = crate::system::run_cmd_timeout(pk, std::time::Duration::from_secs(5), false);
                    }
                }
            }
        }
    }
    if killed || (!foreign_on_port && kill_err.is_none()) {
        clear_launch_mark(&mkey);
        clear_port_override(&mkey);
        metrics::set_port_api_key(&port, "");
    }
    invalidate_port_cache();
    if let Some(e) = kill_err {
        crate::tf!("停止 {} 失败：{}", model.name, e)
    } else {
        crate::tf!("已停止 {}", model.name)
    }
}

/// 直接启动模型的日志路径（统一落盘到应用数据目录，避免污染 macOS / Linux 用户主目录）。
pub(super) fn model_log_path(model: &crate::model_store::LlamaModel) -> PathBuf {
    let mut safe_name: String = model
        .name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ' ' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    safe_name = safe_name.trim_matches(['.', '_']).to_string();
    if safe_name.is_empty() {
        safe_name = "model".to_string();
    }
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = safe_name.split('.').next().unwrap_or("");
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        safe_name = format!("m_{}", safe_name);
    }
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
    let _launch_guard = launch_serial_lock().lock().unwrap_or_else(|e| e.into_inner());
    stop_script_unlocked(s)
}

/// 停止脚本内部实现（调用方须已持有 `launch_serial_lock()`）。
pub(super) fn stop_script_unlocked(s: &ModelScript) -> String {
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
        let port = match normalize_port_token(&raw_port).parse::<u16>() {
            Ok(n) if n > 0 => n.to_string(),
            _ => String::new(),
        };
        let script_path = s.path.display().to_string();
        let lan_copy = lan_copy_filename(s);
        if !script_path.is_empty() || !port.is_empty() {
            let ps = "$ids=@(); \
$p=$env:AI_STOP_PORT; $sp=$env:AI_STOP_SP; $lan=$env:AI_STOP_LAN; $selfPid=[int]$env:AI_SELF_PID; \
$procs = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue; \
if ($p) { \
  $portPids = (Get-NetTCPConnection -LocalPort ([int]$p) -State Listen -ErrorAction SilentlyContinue).OwningProcess; \
  if ($portPids) { \
    $ids += ($procs | Where-Object { $portPids -contains $_.ProcessId -and $_.ProcessId -ne $PID -and $_.ProcessId -ne $selfPid -and (($_.Name -match '^(llama-server|llama_server|strata([._-][a-z0-9_.-]+)?|sd-server|sd)(\\.exe)?$') -or ($_.Name -match '^ai-launcher(\\.exe)?$' -and $_.CommandLine -and $_.CommandLine -match '(^|\\s)--wrap(\\s|$)') -or ($_.Name -match '^(cmd|conhost|powershell|pwsh|bash|sh|python(w|\\d+(\\.\\d+)*)?)(\\.exe)?$' -and $_.CommandLine -and $_.CommandLine -match '((^|[\\s/\\\\\"])(llama-server|llama_server|strata([._-][a-z0-9_.-]+)?|sd-server|serve_saya\\.py|server\\.py|main\\.py)(\\.exe)?([\\s\"]|$)|serve\\.server|[\\s\"].*\\.(gguf|strata)([\\s\"]|$)|(^|\\s)--wrap(\\s|$))')) }).ProcessId \
  } \
}; \
if ($sp -or $lan) { $ids += ($procs | Where-Object { $_.ProcessId -ne $PID -and $_.ProcessId -ne $selfPid -and (($_.Name -match '^(cmd|conhost|powershell|pwsh|bash|sh|python(w|\\d+(\\.\\d+)*)?|llama-server|llama_server|strata([._-][a-z0-9_.-]+)?|sd-server|sd)(\\.exe)?$') -or ($_.Name -match '^ai-launcher(\\.exe)?$' -and $_.CommandLine -match '(^|\\s)--wrap(\\s|$)')) -and $_.CommandLine -and (($sp -and $_.CommandLine.IndexOf($sp, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) -or ($lan -and $_.CommandLine.IndexOf($lan, [System.StringComparison]::OrdinalIgnoreCase) -ge 0)) }).ProcessId }; \
if ($p -and $env:AI_STOP_KIND -eq 'sd') { $pr = '(^|\\s)--port(\\s+|=)[\"\\x27]?' + [regex]::Escape($p) + '[\"\\x27]?(\\s|$)'; $ids += ($procs | Where-Object { $_.ProcessId -ne $PID -and $_.ProcessId -ne $selfPid -and $_.Name -like 'python*' -and $_.CommandLine -and $_.CommandLine -match '(^|[\\s/\"\\\\])main\\.py([\\s\"]|$)' -and $_.CommandLine -match $pr }).ProcessId }; \
$ids | Where-Object { $_ -and $_ -ne $PID -and $_ -ne $selfPid } | Select-Object -Unique | ForEach-Object { Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }";
            let mut cmd = crate::proc::hidden(sys_tool("powershell"));
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", ps]);
            cmd.env("AI_SELF_PID", std::process::id().to_string());
            cmd.env(
                "AI_STOP_KIND",
                if s.kind == ScriptKind::Sd { "sd" } else { "" },
            );
            if port.is_empty() {
                cmd.env_remove("AI_STOP_PORT");
            } else {
                cmd.env("AI_STOP_PORT", &port);
            }
            if script_path.is_empty() {
                cmd.env_remove("AI_STOP_SP");
            } else {
                cmd.env("AI_STOP_SP", &script_path);
            }
            if lan_copy.is_empty() {
                cmd.env_remove("AI_STOP_LAN");
            } else {
                cmd.env("AI_STOP_LAN", &lan_copy);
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
        if !port.is_empty() && !port_listening_fresh(&port) {
            metrics::set_port_api_key(&port, "");
        }
        crate::tf!("已停止 {} 号", script_display_no(s))
    }

    #[cfg(not(target_os = "windows"))]
    {
        let (mut killed, mut kill_err) = try_kill_launch_pid(&skey);
        // 局域网共享时服务跑在 8090 之类的新端口上，脚本自己的 --stop 只会找原端口，
        // 所以先按「实际监听的端口」把进程收掉；同时强校验为合法非零 u16，避免异常 @port 注入 pkill 正则。
        let port = valid_stop_port(&port_override_for(&skey).unwrap_or_else(|| s.port.clone()));
        let mut foreign_on_port = false;
        if !port.is_empty() {
            if let Some((p, pname)) = port_proc(&port) {
                if p != std::process::id() {
                    let snap = crate::system::all_processes();
                    let cmdline = find_cmdline_for_pid(&snap, p);
                    if is_killable_engine_proc(&pname, &cmdline, None) {
                        match kill_pid_tree(p) {
                            Ok(()) => killed = true,
                            Err(e) => kill_err = Some(e),
                        }
                    } else {
                        foreign_on_port = true;
                    }
                }
            }
        }
        // 仅在非 .bat/.cmd 的 shell 脚本且正文确实实现了 --stop 分支处理时才调用，避免把普通启动脚本或批处理重新拉起
        let is_bat = s
            .path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"));
        let has_stop_handler = !is_bat && script_has_stop_handler(&s.read_content());
        if has_stop_handler {
            let mut stop_cmd = crate::proc::hidden("bash");
            stop_cmd.arg(&s.path).arg("--stop");
            let _ = crate::system::run_cmd_timeout(
                stop_cmd,
                std::time::Duration::from_secs(8),
                false,
            );
        }
        if !killed && !foreign_on_port && !port.is_empty() {
            let p_str = &port;
            {
                if s.kind == ScriptKind::Llama {
                    let mut pk = crate::proc::hidden("pkill");
                    pk.args([
                        "-f",
                        &format!("(llama-server|llama_server)([[:space:]]|\"|').*(--port|-p)(=|[[:space:]]+)[\"']?{}[\"']?([[:space:]]|$)", p_str),
                    ]);
                    let _ = crate::system::run_cmd_timeout(pk, std::time::Duration::from_secs(5), false);
                } else if s.kind == ScriptKind::Strata {
                    let mut pk = crate::proc::hidden("pkill");
                    pk.args([
                        "-f",
                        &format!(
                            r#"((^|[/[:space:]"'])strata([._-][a-z0-9_.-]+)?([[:space:]"']|$)|serve/server\.py|serve\.server|([[:space:]/"']|^)server\.py).*(--port|-p)(=|[[:space:]]+)["']?{}["']?([[:space:]]|$)"#,
                            p_str
                        ),
                    ]);
                    let _ = crate::system::run_cmd_timeout(pk, std::time::Duration::from_secs(5), false);
                } else if s.kind == ScriptKind::Sd {
                    let mut pk = crate::proc::hidden("pkill");
                    pk.args([
                        "-f",
                        &format!(r#"([[:space:]/"']|^)main\.py.*--port(=|[[:space:]]+)["']?{}["']?([[:space:]]|$)"#, p_str),
                    ]);
                    let _ = crate::system::run_cmd_timeout(pk, std::time::Duration::from_secs(5), false);
                } else if s.kind == ScriptKind::Diffusers {
                    let mut pk = crate::proc::hidden("pkill");
                    pk.args([
                        "-f",
                        &format!(
                            r#"(sd-server|serve_saya\.py|diffusers|(^|/)sd[[:space:]]).*--port(=|[[:space:]]+)["']?{}["']?([[:space:]]|$)"#,
                            p_str
                        ),
                    ]);
                    let _ = crate::system::run_cmd_timeout(pk, std::time::Duration::from_secs(5), false);
                }
            }
        }
        if kill_err.is_none() {
            clear_port_override(&skey);
            clear_launch_pid(&skey);
        }
        if killed || (!foreign_on_port && kill_err.is_none()) {
            metrics::set_port_api_key(&port, "");
        }
        invalidate_port_cache();
        if let Some(e) = kill_err {
            crate::tf!("停止 {} 号失败：{}", script_display_no(s), e)
        } else {
            crate::tf!("已停止 {} 号", script_display_no(s))
        }
    }
}

#[cfg(test)]
mod stop_tests {
    use super::{is_killable_engine_proc, script_has_stop_handler};

    #[test]
    fn test_is_killable_engine_proc_protects_external_services() {
        assert!(is_killable_engine_proc("llama-server.exe", "llama-server.exe -m qwen4.gguf", Some("qwen4")));
        assert!(is_killable_engine_proc("python.exe", "python.exe serve/server.py --engine strata", None));
        assert!(is_killable_engine_proc("sd-server", "sd-server --port 8292", None));
        assert!(is_killable_engine_proc("sd", "sd --port 8292", None));
        assert!(is_killable_engine_proc("python3", "python3 serve_saya.py --port 8292", None));
        assert!(is_killable_engine_proc("python3", "python3 -m diffusers_srv --port 8292", None));
        assert!(is_killable_engine_proc("zsh", "zsh -c 'llama-server -m qwen4.gguf --port 8080'", Some("qwen4")));
        assert!(is_killable_engine_proc("pwsh", "pwsh -Command llama-server -m qwen4.gguf", Some("qwen4")));
        assert!(!is_killable_engine_proc("zsh", "zsh -c 'sleep 999'", None));
        assert!(!is_killable_engine_proc("python.exe", "python.exe -m http.server 8090", None));
        assert!(!is_killable_engine_proc("nginx.exe", "nginx.exe -c conf", None));
        assert!(!is_killable_engine_proc("node.exe", "node server.js", None));
        assert!(!is_killable_engine_proc("llama-server.exe", "llama-server.exe -m gemma.gguf", Some("qwen4")));
        // macOS lsof -F c 9-char truncated process names
        assert!(is_killable_engine_proc("llama-ser", "/opt/llama-server -m qwen4.gguf --port 8080", Some("qwen4")));
        assert!(is_killable_engine_proc("llama_ser", "/opt/llama_server -m qwen4.gguf --port 8080", Some("qwen4")));
        assert!(!is_killable_engine_proc("llama-ser", "/usr/bin/llama-service --port 8080", None));
        assert!(is_killable_engine_proc("ai-launch", "/Applications/ai-launcher --wrap --port 8080", None));
        assert!(!is_killable_engine_proc("ai-launch", "/Applications/ai-launcher", None));
        // 子串边界防护：domain.py / my_server.py 不得误命中 main.py / server.py
        assert!(!is_killable_engine_proc("python3", "python3 /srv/domain.py --port 8080", None));
        assert!(!is_killable_engine_proc("python3", "python3 /srv/my_server.py --port 8080", None));
        assert!(is_killable_engine_proc("python3", "python3 /opt/ComfyUI/main.py --port 8188", None));
        assert!(is_killable_engine_proc("python3", "python3 \"C:\\ComfyUI\\main.py\" --port 8188", None));
    }

    #[test]
    fn test_script_has_stop_handler_ignores_echo_usage() {
        let doc_only = "#!/usr/bin/env bash\necho \"Usage: $0 --stop\"\nllama-server -m a.gguf\n";
        assert!(!script_has_stop_handler(doc_only));

        let real_case = "#!/usr/bin/env bash\ncase \"$1\" in\n  --stop) killall llama-server; exit 0 ;;\nesac\n";
        assert!(script_has_stop_handler(real_case));

        let spaced_or_case = "#!/usr/bin/env bash\ncase \"$1\" in\n  --stop | -s) exit 0 ;;\nesac\n";
        assert!(script_has_stop_handler(spaced_or_case));

        let quoted_case = "#!/usr/bin/env bash\ncase \"$1\" in\n  \"--stop\") exit 0 ;;\nesac\n";
        assert!(script_has_stop_handler(quoted_case));

        let real_if = "#!/usr/bin/env bash\nif [ \"$1\" = \"--stop\" ]; then exit 0; fi\n";
        assert!(script_has_stop_handler(real_if));
    }

    #[test]
    fn test_model_log_path_escapes_dotted_windows_reserved_stem() {
        let m = crate::model_store::LlamaModel {
            name: "con.q4".to_string(),
            ..Default::default()
        };
        let p = super::model_log_path(&m);
        let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        assert_eq!(fname, "m_con.q4.log");
    }

    #[test]
    fn test_model_file_stem_handles_windows_and_unix_paths() {
        assert_eq!(
            super::model_file_stem(r"E:\models\Qwen4-35B-Q4_K_M.gguf").as_deref(),
            Some("Qwen4-35B-Q4_K_M")
        );
        assert_eq!(
            super::model_file_stem("/Volumes/SSD/models/qwen4.strata").as_deref(),
            Some("qwen4")
        );
        assert_eq!(super::model_file_stem("   "), None);
    }

    #[test]
    fn test_valid_stop_port_rejects_regex_metachars_and_zero() {
        assert_eq!(super::valid_stop_port(":08092"), "8092");
        assert_eq!(super::valid_stop_port(" 8190 "), "8190");
        assert_eq!(super::valid_stop_port("0"), "");
        assert_eq!(super::valid_stop_port("99999"), "");
        assert_eq!(super::valid_stop_port(".*"), "");
        assert_eq!(super::valid_stop_port("8080|.*"), "");
    }
}

