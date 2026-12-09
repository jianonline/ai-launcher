//! 模型与脚本进程停止、端口残留清理与模型日志读写。

use super::*;
#[cfg(target_os = "windows")]
use super::script_run::lan_copy_filename;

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
    metrics::set_port_api_key(&port, "");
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
pub(super) fn model_log_path(model: &crate::model_store::LlamaModel) -> PathBuf {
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
        let script_path = s.path.display().to_string();
        let lan_copy = lan_copy_filename(s);
        if !script_path.is_empty() || !port.is_empty() {
            let ps = "$ids=@(); \
$p=$env:AI_STOP_PORT; $sp=$env:AI_STOP_SP; $lan=$env:AI_STOP_LAN; \
if ($p) { $ids += (Get-NetTCPConnection -LocalPort ([int]$p) -State Listen -ErrorAction SilentlyContinue).OwningProcess }; \
$procs = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue; \
if ($sp -or $lan) { $ids += ($procs | Where-Object { $_.ProcessId -ne $PID -and $_.Name -match '^(cmd|conhost|bash|sh|pythonw?|llama-server|strata|sd-server|sd|ai-launcher)' -and $_.CommandLine -and (($sp -and $_.CommandLine.IndexOf($sp, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) -or ($lan -and $_.CommandLine.IndexOf($lan, [System.StringComparison]::OrdinalIgnoreCase) -ge 0)) }).ProcessId }; \
if ($p) { $pr = '(^|\\s)--port(\\s+|=)' + [regex]::Escape($p) + '(\\s|$)'; $ids += ($procs | Where-Object { $_.ProcessId -ne $PID -and $_.Name -like 'python*' -and $_.CommandLine -and $_.CommandLine -match '[/\\\\]main\\.py(\\s|\"|$)' -and $_.CommandLine -match $pr }).ProcessId }; \
$ids | Where-Object { $_ -and $_ -ne $PID } | Select-Object -Unique | ForEach-Object { Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }";
            let mut cmd = crate::proc::hidden(sys_tool("powershell"));
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", ps]);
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
        metrics::set_port_api_key(&raw_port, "");
        invalidate_port_cache();
        crate::tf!("已停止 {} 号", script_display_no(s))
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
        metrics::set_port_api_key(&port, "");
        invalidate_port_cache();
        crate::tf!("已停止 {} 号", script_display_no(s))
    }
}

