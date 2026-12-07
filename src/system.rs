//! 系统状态探测：显存、温度、GPU 利用率、进程列表。
//! 跨平台：Linux 读 sysfs（AMD ROCm），Windows 读 nvidia-smi。


#[derive(Clone)]
pub struct SystemStatus {
    pub vram: String,
    pub temp: String,
    pub util: String,
}

impl Default for SystemStatus {
    fn default() -> Self {
        Self {
            vram: "-".to_string(),
            temp: "-".to_string(),
            util: "-".to_string(),
        }
    }
}

impl SystemStatus {
    pub fn probe() -> Self {
        #[cfg(target_os = "windows")]
        {
            probe_windows_gpu()
        }
        #[cfg(target_os = "macos")]
        {
            probe_macos_memory()
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        Self {
            vram: read_vram(),
            temp: read_temp(),
            util: read_gpu_util(),
        }
    }
}

/// 运行一个命令并返回 stdout 字符串。
/// 跑 strata 命令。Windows 上 CLI 是 .cmd，必须交给 cmd /c，否则直接 spawn 会报错。
fn run_strata_cmd(bin: &str, args: &[&str]) -> String {
    #[cfg(target_os = "windows")]
    {
        let low = bin.to_ascii_lowercase();
        if low.ends_with(".cmd") || low.ends_with(".bat") {
            let mut v: Vec<&str> = vec!["/c", bin];
            v.extend_from_slice(args);
            return run_stdout(&crate::proc::sys_tool("cmd"), &v);
        }
    }
    run_stdout(bin, args)
}

/// 执行外部命令并在超时（默认 15 秒）后强制终止，防止子进程挂死导致后台探活线程永久卡住。
fn run_stdout(cmd: &str, args: &[&str]) -> String {
    run_stdout_timeout(cmd, args, std::time::Duration::from_secs(15))
}

fn run_stdout_timeout(cmd: &str, args: &[&str], timeout: std::time::Duration) -> String {
    let mut c = crate::proc::hidden(cmd);
    c.args(args);
    run_cmd_timeout(c, timeout, false).1
}

/// 终止超时子进程及其子进程树（防止 `cmd /c` 或壳进程派生孙进程继续占用管道）。
fn kill_timed_out_child(child: &mut std::process::Child) {
    let pid = child.id();
    #[cfg(target_os = "windows")]
    {
        let _ = crate::proc::hidden(crate::proc::sys_tool("taskkill"))
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = crate::proc::hidden("pkill")
            .args(["-KILL", "-P", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 执行自定义 `Command` 并施加超时与 16 MiB 输出上限；返回 `(退出码为 0, 输出文本)`。
/// 读线程通过 channel 交付结果并用带超时的 `recv_timeout` 收尾：
/// 超时后先杀进程树再短暂等一次 EOF，既不阻塞调用方，也不会每次超时都永久留下两个线程。
pub(crate) fn run_cmd_timeout(
    cmd: std::process::Command,
    timeout: std::time::Duration,
    capture_stderr: bool,
) -> (bool, String) {
    run_cmd_timeout_stdin(cmd, timeout, capture_stderr, None)
}

pub(crate) fn run_cmd_timeout_stdin(
    mut cmd: std::process::Command,
    timeout: std::time::Duration,
    capture_stderr: bool,
    stdin_bytes: Option<&[u8]>,
) -> (bool, String) {
    use std::io::{Read, Write};
    use std::process::Stdio;
    const MAX_BYTES: u64 = 16 * 1024 * 1024;
    cmd.stdin(if stdin_bytes.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(if capture_stderr {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let Ok(mut child) = cmd.spawn() else {
        return (false, String::new());
    };
    if let Some(data) = stdin_bytes {
        if let Some(mut sin) = child.stdin.take() {
            let _ = sin.write_all(data);
        }
    }
    let out_rx = child.stdout.take().map(|out| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.take(MAX_BYTES).read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
        rx
    });
    let err_rx = child.stderr.take().map(|err| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.take(MAX_BYTES).read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
        rx
    });
    // 读线程不能无限等：孙进程可能继承管道句柄让 read 永不 EOF。
    // 用带超时的 recv 收尾，超时后线程自行被丢弃（不阻塞调用方），
    // 避免「每次超时永久泄漏 2 个线程」。
    const READ_GRACE: std::time::Duration = std::time::Duration::from_secs(2);
    let read_all = |rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>| -> Option<String> {
        rx.and_then(|r| {
            r.recv_timeout(READ_GRACE)
                .ok()
                .map(|b| String::from_utf8_lossy(&b).to_string())
        })
    };
    let deadline = std::time::Instant::now() + timeout;
    let mut timed_out = false;
    let mut ok = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                ok = status.success();
                break;
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    timed_out = true;
                    kill_timed_out_child(&mut child);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => {
                timed_out = true;
                kill_timed_out_child(&mut child);
                break;
            }
        }
    }
    if timed_out {
        // 仍然把读线程收一次（进程已被杀，通常立刻 EOF），不让线程白留。
        let _ = read_all(out_rx);
        let _ = read_all(err_rx);
        return (false, String::new());
    }
    let mut text = read_all(out_rx).unwrap_or_default();
    if let Some(err_txt) = read_all(err_rx) {
        if !err_txt.is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&err_txt);
        }
    }
    (ok, text)
}

// ============ macOS：统一内存探测与进程解析 ============
/// 解析 macOS `vm_stat` 输出与总物理内存字节数，返回 `(已用 MB, 总计 MB)`。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_macos_vm_stat(vm_stat: &str, total_bytes: u64) -> Option<(u64, u64)> {
    if total_bytes == 0 {
        return None;
    }
    let mut page_size: u64 = 16384;
    let mut active: u64 = 0;
    let mut wired: u64 = 0;
    let mut compressed: u64 = 0;
    for line in vm_stat.lines() {
        if let Some(pos) = line.find("page size of ") {
            let rest = &line[pos + 13..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(ps) = digits.parse::<u64>() {
                if ps > 0 {
                    page_size = ps;
                }
            }
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let pages = v
            .trim()
            .trim_end_matches('.')
            .parse::<u64>()
            .unwrap_or(0);
        match k.trim() {
            "Pages active" => active = pages,
            "Pages wired down" => wired = pages,
            "Pages occupied by compressor" => compressed = pages,
            _ => {}
        }
    }
    let used_bytes = (active + wired + compressed).saturating_mul(page_size);
    let total_mb = total_bytes / (1024 * 1024);
    let used_mb = (used_bytes / (1024 * 1024)).min(total_mb);
    Some((used_mb, total_mb))
}

/// macOS 统一内存占用：返回 `(已用 MB, 总计 MB)`。
#[cfg(target_os = "macos")]
pub(crate) fn macos_memory_mb() -> Option<(u64, u64)> {
    let total_bytes = run_stdout_timeout(
        "sysctl",
        &["-n", "hw.memsize"],
        std::time::Duration::from_secs(3),
    )
    .trim()
    .parse::<u64>()
    .ok()?;
    let vm = run_stdout_timeout("vm_stat", &[], std::time::Duration::from_secs(3));
    parse_macos_vm_stat(&vm, total_bytes)
}

/// 从 macOS `ioreg -r -d 1 -w 0 -c IOAccelerator` 输出中解析 GPU 利用率(%)、温度(°C) 与 Metal 占用字节数。
/// 无需 root 权限，兼容 Apple Silicon (M1~M4) 与 Intel/AMD Mac。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_macos_gpu_stats(raw: &str) -> (Option<u64>, Option<u64>, Option<u64>) {
    let extract_num = |line: &str, key: &str| -> Option<u64> {
        let mut search = line;
        while let Some(pos) = search.find(key) {
            let after = &search[pos + key.len()..];
            let trimmed = after.trim_start();
            if let Some(rest) = trimmed.strip_prefix('=') {
                let digits: String = rest
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(v) = digits.parse::<u64>() {
                    return Some(v);
                }
            }
            search = after;
        }
        None
    };
    let mut max_util: Option<u64> = None;
    let mut max_temp: Option<u64> = None;
    let mut max_metal_bytes: Option<u64> = None;
    for line in raw.lines() {
        if !line.contains("PerformanceStatistics") {
            continue;
        }
        let util = extract_num(line, "\"Device Utilization %\"")
            .or_else(|| extract_num(line, "\"Renderer Utilization %\""))
            .or_else(|| extract_num(line, "\"GPU Activity(%)\""));
        if let Some(u) = util {
            let clamped = u.min(100);
            max_util = Some(max_util.map_or(clamped, |prev| prev.max(clamped)));
        }
        if let Some(t) = extract_num(line, "\"Temperature(C)\"") {
            if t > 0 && t < 150 {
                max_temp = Some(max_temp.map_or(t, |prev| prev.max(t)));
            }
        }
        if let Some(bytes) = extract_num(line, "\"In use system memory\"") {
            if bytes > 0 {
                max_metal_bytes = Some(max_metal_bytes.map_or(bytes, |prev| prev.max(bytes)));
            }
        }
    }
    (max_util, max_temp, max_metal_bytes)
}

#[cfg(target_os = "macos")]
fn probe_macos_memory() -> SystemStatus {
    let ioreg_out = run_stdout_timeout(
        "ioreg",
        &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"],
        std::time::Duration::from_secs(3),
    );
    let (util_opt, temp_opt, metal_opt) = parse_macos_gpu_stats(&ioreg_out);
    let vram = match (macos_memory_mb(), metal_opt) {
        (Some((used, total)), Some(metal_bytes)) if metal_bytes >= 10 * 1024 * 1024 => format!(
            "{:.1}/{:.1} GB (Metal {:.1}G)",
            used as f64 / 1024.0,
            total as f64 / 1024.0,
            metal_bytes as f64 / 1_073_741_824.0,
        ),
        (Some((used, total)), _) => format!("{:.1} / {:.1} GB", used as f64 / 1024.0, total as f64 / 1024.0),
        (None, Some(metal_bytes)) => format!("Metal {:.1} GB", metal_bytes as f64 / 1_073_741_824.0),
        (None, None) => "-".to_string(),
    };
    SystemStatus {
        vram,
        temp: temp_opt.map(|t| format!("{}°C", t)).unwrap_or_else(|| "-".to_string()),
        util: util_opt.map(|u| format!("{}%", u)).unwrap_or_else(|| "-".to_string()),
    }
}

/// 解析 macOS `ps -axo pid=,ucomm=,args=` 为统一的 `PID|Name|Args` 行协议。
/// macOS 的 `comm=` 会输出带空格的完整路径，改用 `ucomm=` 只取短进程名避免错位。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_macos_ps(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.lines() {
        let line = line.trim_start();
        if line.is_empty() {
            continue;
        }
        let Some((pid, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let pid = pid.trim();
        if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let rest = rest.trim_start();
        let (name, args) = match rest.split_once(char::is_whitespace) {
            Some((n, a)) => (n.trim(), a.trim_start()),
            None => (rest.trim(), ""),
        };
        out.push_str(pid);
        out.push('|');
        out.push_str(name);
        out.push('|');
        out.push_str(args);
        out.push('\n');
    }
    out
}

#[cfg(target_os = "macos")]
pub fn all_processes() -> String {
    let raw = run_stdout_timeout(
        "ps",
        &["-axo", "pid=,ucomm=,args="],
        std::time::Duration::from_secs(5),
    );
    parse_macos_ps(&raw)
}

// ============ Linux：AMD ROCm sysfs ============
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn read_vram() -> String {
    let mut sum_used = 0.0_f64;
    let mut sum_total = 0.0_f64;
    let mut cards = 0usize;
    let mut has_total = false;
    for card in 0..8 {
        let used_path = format!("/sys/class/drm/card{}/device/mem_info_vram_used", card);
        let total_path = format!("/sys/class/drm/card{}/device/mem_info_vram_total", card);
        if let Ok(used) = std::fs::read_to_string(&used_path) {
            if let Ok(used) = used.trim().parse::<f64>() {
                cards += 1;
                sum_used += used / 1073741824.0;
                if let Ok(total) = std::fs::read_to_string(&total_path) {
                    if let Ok(total) = total.trim().parse::<f64>() {
                        sum_total += total / 1073741824.0;
                        has_total = true;
                    }
                }
            }
        }
    }
    if cards == 0 {
        return "?".to_string();
    }
    if has_total {
        if cards > 1 {
            format!("{:.1} / {:.1} GB ({}x)", sum_used, sum_total, cards)
        } else {
            format!("{:.1} / {:.1} GB", sum_used, sum_total)
        }
    } else {
        format!("{:.1} GB", sum_used)
    }
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn read_temp() -> String {
    let mut max_t: Option<f64> = None;
    for card in 0..8 {
        let dir = format!("/sys/class/drm/card{}/device/hwmon", card);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path().join("temp1_input");
            if let Ok(v) = std::fs::read_to_string(&p) {
                if let Ok(t) = v.trim().parse::<f64>() {
                    let c = t / 1000.0;
                    max_t = Some(max_t.map_or(c, |prev| prev.max(c)));
                    break;
                }
            }
        }
    }
    max_t
        .map(|t| format!("{:.0}°C", t))
        .unwrap_or_else(|| "-".to_string())
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn read_gpu_util() -> String {
    let mut max_u: Option<i64> = None;
    for card in 0..8 {
        let p = format!("/sys/class/drm/card{}/device/gpu_busy_percent", card);
        if let Ok(v) = std::fs::read_to_string(&p) {
            if let Ok(u) = v.trim().parse::<i64>() {
                max_u = Some(max_u.map_or(u, |prev| prev.max(u)));
            }
        }
    }
    max_u
        .map(|u| format!("{}%", u))
        .unwrap_or_else(|| "-".to_string())
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub fn all_processes() -> String {
    // Linux 上直接遍历 /proc/<pid>，避免每 3 秒 spawn `ps` 子进程；无 /proc 时回退 `ps`。
    if let Ok(rd) = std::fs::read_dir("/proc") {
        let mut out = String::new();
        for entry in rd.flatten() {
            let pid_os = entry.file_name();
            let pid_str = pid_os.to_string_lossy();
            if !pid_str.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let p = entry.path();
            let Ok(comm_raw) = std::fs::read_to_string(p.join("comm")) else {
                continue;
            };
            let name = comm_raw.trim_end_matches(&['\r', '\n'][..]);
            let args = std::fs::read(p.join("cmdline"))
                .map(|bytes| {
                    let mut s = String::with_capacity(bytes.len());
                    for chunk in bytes.split(|&b| b == 0) {
                        if chunk.is_empty() {
                            continue;
                        }
                        if !s.is_empty() {
                            s.push(' ');
                        }
                        s.push_str(&String::from_utf8_lossy(chunk));
                    }
                    s
                })
                .unwrap_or_default();
            out.push_str(&pid_str);
            out.push('|');
            out.push_str(name);
            out.push('|');
            out.push_str(&args);
            out.push('\n');
        }
        if !out.is_empty() {
            return out;
        }
    }

    let raw = run_stdout("ps", &["-eo", "pid=,comm=,args="]);
    let mut out = String::with_capacity(raw.len());
    for line in raw.lines() {
        let line = line.trim_start();
        if line.is_empty() {
            continue;
        }
        match line.split_once(' ') {
            Some((pid, rest)) => match rest.trim_start().split_once(' ') {
                Some((name, args)) => {
                    out.push_str(pid.trim());
                    out.push('|');
                    out.push_str(name);
                    out.push('|');
                    out.push_str(args.trim_start());
                    out.push('\n');
                }
                None => {
                    out.push_str(pid.trim());
                    out.push('|');
                    out.push_str(rest.trim_start());
                    out.push_str("|\n");
                }
            },
            None => {
                out.push('|');
                out.push_str(line);
                out.push_str("|\n");
            }
        }
    }
    out
}

// ============ Windows：NVIDIA nvidia-smi ============
/// 解析 `nvidia-smi --query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu[,pstate,clocks.current.graphics,clocks.max.graphics]`
/// 的 CSV 输出，返回 `(vram_text, max_temp, max_util)`。
/// Windows WDDM 下 GPU 空闲降频到低功耗档（P5~P12，常见 P8 仅 210 MHz）时，
/// 少量桌面合成/OpenGL 帧就会让 NVML `utilization.gpu` 飙到 20%~45%；
/// 仅在低功耗 P-state（>= P5）按 `cur_clock / max_clock` 折算等效占用，高负载 P0~P3 保持原值。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_windows_gpu_csv(out: &str) -> Option<(String, Option<f64>, Option<f64>)> {
    let mut sum_used = 0.0_f64;
    let mut sum_total = 0.0_f64;
    let mut cards = 0usize;
    let mut max_temp: Option<f64> = None;
    let mut max_util: Option<f64> = None;
    for line in out.lines() {
        let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if parts.len() >= 2 {
            if let (Ok(used), Ok(total)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                sum_used += used / 1024.0;
                sum_total += total / 1024.0;
                cards += 1;
            }
        }
        if let Some(Ok(t)) = parts.get(2).map(|s| s.parse::<f64>()) {
            max_temp = Some(max_temp.map_or(t, |prev| prev.max(t)));
        }
        if let Some(Ok(raw_u)) = parts.get(3).map(|s| s.parse::<f64>()) {
            let mut u = raw_u.clamp(0.0, 100.0);
            if let (Some(ps), Some(cur_s), Some(max_s)) = (parts.get(4), parts.get(5), parts.get(6)) {
                let plevel = ps
                    .trim()
                    .strip_prefix(['P', 'p'])
                    .and_then(|d| d.parse::<u32>().ok());
                if let (Some(pl), Ok(cur_clk), Ok(max_clk)) = (
                    plevel,
                    cur_s.parse::<f64>(),
                    max_s.parse::<f64>(),
                ) {
                    if pl >= 5 && cur_clk > 0.0 && max_clk > cur_clk {
                        u = (u * (cur_clk / max_clk)).clamp(0.0, 100.0);
                    }
                }
            }
            max_util = Some(max_util.map_or(u, |prev| prev.max(u)));
        }
    }
    if cards == 0 && max_temp.is_none() && max_util.is_none() {
        return None;
    }
    let vram = if cards == 0 {
        "?".to_string()
    } else if cards > 1 {
        format!("{:.1} / {:.1} GB ({}x)", sum_used, sum_total, cards)
    } else {
        format!("{:.1} / {:.1} GB", sum_used, sum_total)
    };
    Some((vram, max_temp, max_util))
}

/// Windows GPU 利用率轻度平滑：滤除单帧毛刺，但在推理起停（跳变 >= 35%）时立刻跟进。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn smooth_windows_gpu_util(prev: Option<f64>, cur: f64) -> f64 {
    let cur = cur.clamp(0.0, 100.0);
    match prev {
        Some(p) if (cur - p).abs() < 35.0 => (p * 0.4 + cur * 0.6).clamp(0.0, 100.0),
        _ => cur,
    }
}

/// 解析 Windows 非 NVIDIA 显卡（AMD / Intel）通过 PowerShell 性能计数器与 WMI 采回的单行摘要：
/// 格式：`USED_MB|TOTAL_MB|UTIL_PCT`（任一字段缺失或为 `-` 时按 None 处理）。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_windows_fallback_gpu(out: &str) -> Option<(String, Option<f64>, Option<f64>)> {
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    let parts: Vec<&str> = line.split('|').map(str::trim).collect();
    if parts.len() < 3 {
        return None;
    }
    let used_mb = parts[0].parse::<f64>().ok().filter(|v| *v >= 0.0);
    let total_mb = parts[1].parse::<f64>().ok().filter(|v| *v > 0.0);
    let util = parts[2]
        .parse::<f64>()
        .ok()
        .map(|v| v.clamp(0.0, 100.0));
    if used_mb.is_none() && total_mb.is_none() && util.is_none() {
        return None;
    }
    let vram = match (used_mb, total_mb) {
        (Some(u), Some(t)) => format!("{:.1} / {:.1} GB", u / 1024.0, t / 1024.0),
        (Some(u), None) => format!("{:.1} GB", u / 1024.0),
        (None, Some(t)) => format!("- / {:.1} GB", t / 1024.0),
        (None, None) => "-".to_string(),
    };
    Some((vram, None, util))
}

/// Windows 非 NVIDIA 显卡（AMD Radeon / Intel Arc / 核显）兜底探测：
/// 通过 WDDM 性能计数器（`\GPU Adapter Memory(*)\Dedicated Usage`、`\GPU Engine(*)\Utilization Percentage`）
/// 与注册表/CIM 总显存采集显存占用与 GPU 利用率。
#[cfg(target_os = "windows")]
fn probe_windows_fallback_gpu() -> Option<(String, Option<f64>, Option<f64>)> {
    let ps = "\
$used = 0.0; $hasUsed = $false; \
try { \
  $m = (Get-Counter '\\GPU Adapter Memory(*)\\Dedicated Usage' -ErrorAction Stop).CounterSamples; \
  $s = ($m | Measure-Object -Property CookedValue -Sum).Sum; \
  if ($null -ne $s -and $s -ge 0) { $used = [double]$s / 1048576.0; $hasUsed = $true } \
} catch {}; \
$total = 0.0; $hasTotal = $false; \
try { \
  $reg = Get-ItemProperty 'HKLM:\\SYSTEM\\ControlSet001\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0*' -ErrorAction SilentlyContinue | \
    Where-Object { $_.'HardwareInformation.qwMemorySize' -gt 0 }; \
  if ($reg) { \
    $bytes = ($reg | Measure-Object -Property 'HardwareInformation.qwMemorySize' -Maximum).Maximum; \
    if ($bytes -gt 0) { $total = [double]$bytes / 1048576.0; $hasTotal = $true } \
  } \
} catch {}; \
if (-not $hasTotal) { \
  try { \
    $vc = Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Where-Object { $_.AdapterRAM -gt 0 }; \
    $bytes = ($vc | Measure-Object -Property AdapterRAM -Maximum).Maximum; \
    if ($bytes -gt 0) { $total = [double]$bytes / 1048576.0; $hasTotal = $true } \
  } catch {} \
}; \
$util = -1.0; \
try { \
  $e = (Get-Counter '\\GPU Engine(*)\\Utilization Percentage' -ErrorAction Stop).CounterSamples | Where-Object { $_.CookedValue -gt 0 }; \
  if ($e) { \
    $byEng = $e | Group-Object { if ($_.InstanceName -match 'engtype_([^_]+)') { $matches[1] } else { 'other' } } | \
      ForEach-Object { ($_.Group | Measure-Object -Property CookedValue -Sum).Sum }; \
    $mx = ($byEng | Measure-Object -Maximum).Maximum; \
    if ($null -ne $mx) { $util = [Math]::Min(100.0, [double]$mx) } \
  } else { $util = 0.0 } \
} catch {}; \
$uStr = if ($hasUsed) { '{0:F1}' -f $used } else { '-' }; \
$tStr = if ($hasTotal) { '{0:F1}' -f $total } else { '-' }; \
$gStr = if ($util -ge 0) { '{0:F1}' -f $util } else { '-' }; \
Write-Output \"$uStr|$tStr|$gStr\"";
    let out = run_stdout_timeout(
        &crate::proc::sys_tool("powershell"),
        &["-NoProfile", "-NonInteractive", "-Command", ps],
        std::time::Duration::from_secs(5),
    );
    parse_windows_fallback_gpu(&out)
}

#[cfg(target_os = "windows")]
fn probe_windows_gpu() -> SystemStatus {
    // 优先 NVIDIA（nvidia-smi）；失败时自动回落 AMD/Intel 性能计数器，并保留短期负缓存避免反复空跑。
    static NO_NV_UNTIL: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
        std::sync::OnceLock::new();
    static NO_ANY_UNTIL: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
        std::sync::OnceLock::new();
    static PREV_UTIL: std::sync::OnceLock<std::sync::Mutex<Option<f64>>> =
        std::sync::OnceLock::new();
    let neg_any = NO_ANY_UNTIL.get_or_init(|| std::sync::Mutex::new(None));
    if let Some(until) = *neg_any.lock().unwrap_or_else(|e| e.into_inner()) {
        if std::time::Instant::now() < until {
            return SystemStatus::default();
        }
    }
    let neg_nv = NO_NV_UNTIL.get_or_init(|| std::sync::Mutex::new(None));
    let skip_nv = neg_nv
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|until| std::time::Instant::now() < until);

    let mut parsed = if skip_nv {
        None
    } else {
        let out = run_stdout_timeout(
            "nvidia-smi",
            &[
                "--query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu,pstate,clocks.current.graphics,clocks.max.graphics",
                "--format=csv,noheader,nounits",
            ],
            std::time::Duration::from_secs(5),
        );
        // 极少数老驱动/虚拟 GPU 若不支持 clocks/pstate 字段导致解析失败，回退到基础 4 列查询
        let nv = parse_windows_gpu_csv(&out).or_else(|| {
            let fallback = run_stdout_timeout(
                "nvidia-smi",
                &[
                    "--query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu",
                    "--format=csv,noheader,nounits",
                ],
                std::time::Duration::from_secs(5),
            );
            parse_windows_gpu_csv(&fallback)
        });
        if nv.is_none() {
            *neg_nv.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
        }
        nv
    };

    if parsed.is_none() {
        parsed = probe_windows_fallback_gpu();
    }

    let Some((vram, max_temp, raw_util)) = parsed else {
        *neg_any.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(20));
        return SystemStatus::default();
    };
    let util_val = raw_util.map(|cur| {
        let cell = PREV_UTIL.get_or_init(|| std::sync::Mutex::new(None));
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        let smoothed = smooth_windows_gpu_util(*g, cur);
        *g = Some(smoothed);
        smoothed
    });
    SystemStatus {
        vram,
        temp: max_temp.map(|t| format!("{:.0}°C", t)).unwrap_or_else(|| "-".to_string()),
        util: util_val.map(|u| format!("{:.0}%", u)).unwrap_or_else(|| "-".to_string()),
    }
}

// ============ Windows：原生进程枚举（Toolhelp 快照 + ntdll 读命令行） ============
//
// 取代 3 秒一次的 PowerShell Get-CimInstance 冷启动（每次几百 ms）：原生路径
// 不开子进程，约 1ms。过滤行为对齐原 WQL：
//   Name LIKE 'llama%'/'strata%'/'python%'/'sd%'/'ai-launcher%'
//   OR Name='cmd.exe'/'bash.exe'/'sh.exe'
//   OR CommandLine LIKE '%.gguf%'/'%--wrap%'
// WQL 的 LIKE / = 一律不区分大小写，这里统一转小写比较；名字命中的直接收，
// 名字未命中的读命令行做子串兜底，命中集合 = 两者并集（与 WQL 的 OR 等价）。
//
// 命令行读取用 ntdll 的 NtQueryInformationProcess(ProcessCommandLineInformation)，
// 命令行读取走双机制，new() 用「读自身命令行」自检后在整次快照期间固定其中一条：
// 1) NtQueryInformationProcess(ProcessCommandLineInformation=75)——Win8.1 起的主流
//    内核侧读法：只需 PROCESS_QUERY_LIMITED_INFORMATION，内核代为钻目标 PEB，提权
//    目标同样能读，WOW64 由内核按调用方位数回填，读写都在自家缓冲（sysinfo crate
//    现行做法，PEB 直读曾只留给 Win8.0 兜底）；
// 2) PEB 直读兜底——实测 Windows 11 26200（25H2）已把类 75 废掉（任何缓冲尺寸都
//    返回 STATUS_INFO_LENGTH_MISMATCH 且 ReturnLength=0），此时改走
//    OpenProcess(QUERY_INFORMATION|VM_READ) + ProcessBasicInformation 拿 PEB（经典
//    布局，请求长度必须正好等于结构体大小：26200 上多给会拿到 PEB 在 +16 的另一种
//    64 字节扩展布局或直接 mismatch）→ ReadProcessMemory 钻 ProcessParameters
//    （x64 +0x20 / x86 +0x10）→ CommandLine UNICODE_STRING（x64 +0x70 / x86 +0x40；
//    WOW64 目标经 ProcessWow64Information 取 PEB32 后走 32 位布局）→ 按 Length 读
//    UTF-16 原始命令行。
// 权限不足 / 目标已退出读不到命令行 → 该进程命令行留空（与 WQL 的 CommandLine 为
// NULL 行为一致）。两条机制都读不出自身命令行（机制性失败）→ None，调用方退回
// PowerShell 原实现。
#[cfg(target_os = "windows")]
mod native_proc_probe {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{
        IsWow64Process, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_VM_READ,
    };

    /// NtQueryInformationProcess 签名（ntdll 导出，windows-sys 未声明，运行时解析）。
    type NtQueryInformationProcessFn = unsafe extern "system" fn(
        process_handle: HANDLE,
        process_information_class: u32,
        process_information: *mut c_void,
        process_information_length: u32,
        return_length: *mut u32,
    ) -> i32; // NTSTATUS

    /// ProcessInformationClass::ProcessCommandLineInformation（机制一，主流 Win10/11）。
    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 75;
    /// ProcessInformationClass::ProcessBasicInformation（机制二，PEB 基址，经典布局）。
    const PROCESS_BASIC_INFORMATION_CLASS: u32 = 0;
    /// ProcessInformationClass::ProcessWow64Information（输出 = 32 位目标的 PEB32 地址，
    /// 原生 64 位目标输出 NULL）。
    const PROCESS_WOW64_INFORMATION_CLASS: u32 = 26;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
    const STATUS_BUFFER_OVERFLOW: i32 = 0x8000_0005u32 as i32;
    const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023u32 as i32;
    /// 命令行缓冲防御上限：CreateProcess 限 32767 字符，实际远用不到 1MB。
    const MAX_CMDLINE_BYTES: u32 = 1 << 20;

    /// 本机位宽的 PEB→ProcessParameters 偏移。
    #[cfg(target_pointer_width = "64")]
    const PEB_PROCESS_PARAMETERS_OFFSET: usize = 0x20;
    #[cfg(target_pointer_width = "32")]
    const PEB_PROCESS_PARAMETERS_OFFSET: usize = 0x10;
    /// 本机位宽的 RTL_USER_PROCESS_PARAMETERS.CommandLine 偏移与 UNICODE_STRING 布局。
    #[cfg(target_pointer_width = "64")]
    const NATIVE_COMMAND_LINE_OFFSET: usize = 0x70;
    #[cfg(target_pointer_width = "32")]
    const NATIVE_COMMAND_LINE_OFFSET: usize = 0x40;
    #[cfg(target_pointer_width = "64")]
    const NATIVE_UNICODE_STRING_SIZE: usize = 16;
    #[cfg(target_pointer_width = "32")]
    const NATIVE_UNICODE_STRING_SIZE: usize = 8;
    #[cfg(target_pointer_width = "64")]
    const NATIVE_UNICODE_STRING_BUF_OFFSET: usize = 8;
    #[cfg(target_pointer_width = "32")]
    const NATIVE_UNICODE_STRING_BUF_OFFSET: usize = 4;
    /// WOW64 目标的 32 位布局常量（与本机位宽无关）。
    const PEB32_PROCESS_PARAMETERS_OFFSET: usize = 0x10;
    const WOW64_COMMAND_LINE_OFFSET: usize = 0x40;
    const WOW64_UNICODE_STRING_BUF_OFFSET: usize = 4;

    /// PROCESS_BASIC_INFORMATION（x64 48 字节 / x86 24 字节经典布局，PEB 基址在
    /// exit_status 之后第一个指针位）。请求长度必须正好是 size_of：26200 上传 64
    /// 会拿到 PEB 在 +16 的扩展布局，上传 128 直接 mismatch。
    #[repr(C)]
    #[derive(Default)]
    struct ProcessBasicInformation {
        exit_status: i32,
        peb_base_address: *mut c_void,
        affinity_mask: usize,
        base_priority: i32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    /// WQL Name 前缀集合：Name LIKE 'xxx%'（不区分大小写）。
    const NAME_PREFIXES: &[&str] = &["llama", "strata", "python", "sd", "ai-launcher"];
    /// WQL Name 精确集合：Name='xxx'（不区分大小写）。
    const NAME_EXACTS: &[&str] = &["cmd.exe", "bash.exe", "sh.exe"];

    /// 枚举成功 → Some("pid|name|cmdline\n"…)；机制性失败（快照打不开 / ntdll
    /// 缺失 / 类号不支持）→ None，调用方退回 PowerShell。结果为空 = 确实无匹配进程。
    pub(super) fn snapshot_processes() -> Option<String> {
        let query = CmdLineQuery::new()?;
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut out = String::new();
        unsafe {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    collect_process(&query, &entry, &mut out);
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        Some(out)
    }

    /// 一条进程：名字命中的直接收；名字未命中的读命令行兜底。
    /// 无论命中方式，第三列都带完整命令行（run_state 指纹匹配要用），与 WQL 输出一致。
    fn collect_process(query: &CmdLineQuery, entry: &PROCESSENTRY32W, out: &mut String) {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        if name.is_empty() {
            return;
        }
        let cmdline = query.cmdline_of(entry.th32ProcessID);
        // 命令行里可能带换行（如 pwsh -Command 的多行脚本、python -c 的多行代码）：
        // 行协议一行一进程，必须先把 \r/\n 压成空格，否则本行在首个换行处被截断
        // （指纹匹配丢内容），余下行还会以碎片形式污染下游 splitn(3,'|') 解析。
        let cmdline = cmdline.replace(['\r', '\n'], " ");
        if name_matches(&name.to_ascii_lowercase()) || cmd_matches(&cmdline.to_ascii_lowercase()) {
            out.push_str(&entry.th32ProcessID.to_string());
            out.push('|');
            out.push_str(&name);
            out.push('|');
            out.push_str(&cmdline);
            out.push('\n');
        }
    }

    /// WQL 的 Name 集合（LIKE 前缀 + 精确匹配），入参须已转小写。
    fn name_matches(name_lower: &str) -> bool {
        NAME_PREFIXES.iter().any(|p| name_lower.starts_with(p))
            || NAME_EXACTS.contains(&name_lower)
    }

    /// WQL 的 CommandLine 兜底子串（'%.gguf%' / '%--wrap%'），入参须已转小写。
    fn cmd_matches(cmd_lower: &str) -> bool {
        cmd_lower.contains(".gguf") || cmd_lower.contains("--wrap")
    }

    /// ntdll 命令行查询器：GetModuleHandleW + GetProcAddress 解析一次，整个快照期间复用。
    /// use_peb=false 走类 75 内核侧读法；true 走 PEB 直读兜底（见模块头注释）。
    struct CmdLineQuery {
        nt_query_information_process: NtQueryInformationProcessFn,
        use_peb: bool,
    }

    /// ReadProcessMemory 薄封装：地址为 0 / 读不满都算失败。
    unsafe fn read_remote(handle: HANDLE, address: usize, buffer: *mut c_void, size: usize) -> bool {
        if address == 0 || size == 0 {
            return false;
        }
        let mut got: usize = 0;
        ReadProcessMemory(handle, address as *const c_void, buffer, size, &mut got) != 0
            && got == size
    }

    impl CmdLineQuery {
        /// 解析 ntdll 的 NtQueryInformationProcess（windows-sys 未声明，运行时取）。
        fn resolve_nt_query() -> Option<NtQueryInformationProcessFn> {
            unsafe {
                let ntdll_name: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
                let ntdll = GetModuleHandleW(ntdll_name.as_ptr());
                if ntdll.is_null() {
                    return None;
                }
                let fn_name = b"NtQueryInformationProcess\0";
                let f: NtQueryInformationProcessFn =
                    std::mem::transmute(GetProcAddress(ntdll, fn_name.as_ptr())?);
                Some(f)
            }
        }

        /// 解析失败，或两条机制都读不出自身命令行（机制性失败）→ None → 退回 PowerShell。
        fn new() -> Option<Self> {
            let f = Self::resolve_nt_query()?;
            // 自检：读自身命令行。本程序启动必然带 argv，读出来为空说明该机制不可用。
            // 类 75 优先（内核侧读、提权目标也能读、无跨进程指针运算），被废的机器
            // （实测 Win11 26200）退到 PEB 直读。
            let with_class75 = Self {
                nt_query_information_process: f,
                use_peb: false,
            };
            if !with_class75.cmdline_of(std::process::id()).is_empty() {
                return Some(with_class75);
            }
            let with_peb = Self {
                nt_query_information_process: f,
                use_peb: true,
            };
            if !with_peb.cmdline_of(std::process::id()).is_empty() {
                return Some(with_peb);
            }
            None
        }

        /// 读一个进程的完整命令行。读不到（权限不足/已退出/系统进程）返回空串，
        /// 与 WQL 里 CommandLine 为 NULL 的行为一致（匹配不上、第三列输出为空）。
        fn cmdline_of(&self, pid: u32) -> String {
            let access = if self.use_peb {
                PROCESS_QUERY_INFORMATION | PROCESS_VM_READ
            } else {
                PROCESS_QUERY_LIMITED_INFORMATION
            };
            unsafe {
                let handle = OpenProcess(access, 0, pid);
                if handle.is_null() {
                    return String::new();
                }
                let s = if self.use_peb {
                    self.query_cmdline_via_peb(handle)
                } else {
                    self.query_cmdline_via_class75(handle)
                };
                CloseHandle(handle);
                s
            }
        }

        /// 机制一：类 75 两次调用协商缓冲——先空缓冲拿所需字节数（STATUS_INFO_LENGTH_
        /// MISMATCH 且回填 ReturnLength），再按长度实取，内核把 UNICODE_STRING +
        /// 字符串整体回填进我们的缓冲（sysinfo ph_query_process_variable_size 同款）。
        unsafe fn query_cmdline_via_class75(&self, handle: HANDLE) -> String {
            let mut need: u32 = 0;
            let st = (self.nt_query_information_process)(
                handle,
                PROCESS_COMMAND_LINE_INFORMATION,
                std::ptr::null_mut(),
                0,
                &mut need,
            );
            if st != STATUS_INFO_LENGTH_MISMATCH
                && st != STATUS_BUFFER_OVERFLOW
                && st != STATUS_BUFFER_TOO_SMALL
            {
                return String::new();
            }
            if need == 0 || need > MAX_CMDLINE_BYTES {
                return String::new();
            }
            let mut buf = vec![0u8; need as usize];
            let mut got: u32 = 0;
            let st = (self.nt_query_information_process)(
                handle,
                PROCESS_COMMAND_LINE_INFORMATION,
                buf.as_mut_ptr() as *mut c_void,
                need,
                &mut got,
            );
            if st != 0 {
                return String::new();
            }
            parse_command_line(&buf)
        }

        /// 机制二：PEB 直读。ProcessBasicInformation（经典布局）拿 PEB 基址，再钻
        /// ProcessParameters → CommandLine UNICODE_STRING → 按长度读出 UTF-16。
        /// WOW64（32 位）目标经 ProcessWow64Information 拿 PEB32 后按 32 位布局读。
        unsafe fn query_cmdline_via_peb(&self, handle: HANDLE) -> String {
            let mut pbi = ProcessBasicInformation::default();
            let mut ret: u32 = 0;
            let st = (self.nt_query_information_process)(
                handle,
                PROCESS_BASIC_INFORMATION_CLASS,
                &mut pbi as *mut _ as *mut c_void,
                std::mem::size_of::<ProcessBasicInformation>() as u32,
                &mut ret,
            );
            if st != 0 {
                return String::new();
            }
            let peb = pbi.peb_base_address as usize;
            if peb == 0 {
                return String::new();
            }
            let mut wow64: i32 = 0;
            if IsWow64Process(handle, &mut wow64) != 0 && wow64 != 0 {
                // 输出缓冲收到的是 PEB32 地址（PVOID，64 位调用方写 8 字节）。
                let mut peb32: usize = 0;
                let st = (self.nt_query_information_process)(
                    handle,
                    PROCESS_WOW64_INFORMATION_CLASS,
                    &mut peb32 as *mut usize as *mut c_void,
                    std::mem::size_of::<usize>() as u32,
                    &mut ret,
                );
                if st != 0 || peb32 == 0 {
                    return String::new();
                }
                let mut params: u32 = 0;
                if !read_remote(
                    handle,
                    peb32 + PEB32_PROCESS_PARAMETERS_OFFSET,
                    &mut params as *mut u32 as *mut c_void,
                    4,
                ) {
                    return String::new();
                }
                self.read_remote_command_line(handle, params as usize, true)
            } else {
                let mut params: usize = 0;
                if !read_remote(
                    handle,
                    peb + PEB_PROCESS_PARAMETERS_OFFSET,
                    &mut params as *mut usize as *mut c_void,
                    std::mem::size_of::<usize>(),
                ) {
                    return String::new();
                }
                self.read_remote_command_line(handle, params, false)
            }
        }

        /// 从 ProcessParameters 地址读 CommandLine（UNICODE_STRING）再读字符串。
        /// remote_32bit：WOW64 目标走 32 位布局（UNICODE_STRING 8 字节、Buffer 是
        /// 32 位地址、偏移 0x40）；否则按本机位宽布局（偏移 0x70/0x40）。
        unsafe fn read_remote_command_line(
            &self,
            handle: HANDLE,
            params: usize,
            remote_32bit: bool,
        ) -> String {
            let (us_size, cmd_off, buf_off, buf_width) = if remote_32bit {
                (
                    8usize,
                    WOW64_COMMAND_LINE_OFFSET,
                    WOW64_UNICODE_STRING_BUF_OFFSET,
                    4usize,
                )
            } else {
                (
                    NATIVE_UNICODE_STRING_SIZE,
                    NATIVE_COMMAND_LINE_OFFSET,
                    NATIVE_UNICODE_STRING_BUF_OFFSET,
                    std::mem::size_of::<usize>(),
                )
            };
            let mut us = [0u8; 16];
            if !read_remote(handle, params + cmd_off, us.as_mut_ptr() as *mut c_void, us_size) {
                return String::new();
            }
            let length = u16::from_le_bytes([us[0], us[1]]) as usize;
            if length == 0 || !length.is_multiple_of(2) || length > MAX_CMDLINE_BYTES as usize {
                return String::new();
            }
            // 不假设布局常量正确：缓冲头只有 16 字节，任何偏移超出时安静返回空串
            let address = if buf_width == 4 {
                let Some(w) = us.get(4..8) else {
                    return String::new();
                };
                u32::from_le_bytes([w[0], w[1], w[2], w[3]]) as usize
            } else {
                let Some(w) = us.get(buf_off..buf_off + 8) else {
                    return String::new();
                };
                let mut b = [0u8; 8];
                b.copy_from_slice(w);
                usize::from_le_bytes(b)
            };
            if address == 0 {
                return String::new();
            }
            let mut units = vec![0u16; length / 2];
            if !read_remote(handle, address, units.as_mut_ptr() as *mut c_void, length) {
                return String::new();
            }
            utf16_lossy_trimmed(&units)
        }
    }

    /// 返回缓冲头部是内核按调用方位数回填的 UNICODE_STRING：
    /// { Length（字节，不含 NUL）, MaximumLength, pad, Buffer }，Buffer 指向同一
    /// 分配内的字符串数据。按 Length 精确切出原始命令行（引号原样保留，不做
    /// CommandLineToArgvW 重组——WQL 的 CommandLine 就是原始串）。
    unsafe fn parse_command_line(buf: &[u8]) -> String {
        #[repr(C)]
        struct UnicodeString {
            length: u16,
            #[allow(dead_code)]
            maximum_length: u16,
            buffer: *mut u16,
        }
        if buf.len() < std::mem::size_of::<UnicodeString>() {
            return String::new();
        }
        let us = &*(buf.as_ptr() as *const UnicodeString);
        let bytes = us.length as usize;
        if bytes == 0 || !bytes.is_multiple_of(2) || us.buffer.is_null() {
            return String::new();
        }
        // Buffer 必须落在本缓冲内（内核保证），越界视为布局异常直接放弃。
        let base = buf.as_ptr() as usize;
        let start = us.buffer as usize;
        if start < base || start + bytes > base + buf.len() {
            return String::new();
        }
        let units: Vec<u16> = std::slice::from_raw_parts(us.buffer, bytes / 2).to_vec();
        utf16_lossy_trimmed(&units)
    }

    /// UTF-16 → String（有损），去掉个别路径计入 Length 的结尾 NUL 以免污染子串匹配。
    fn utf16_lossy_trimmed(units: &[u16]) -> String {
        let mut s = String::from_utf16_lossy(units);
        while s.ends_with('\0') {
            s.pop();
        }
        s
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 原生枚举机制自检：ntdll 解析、类号支持、快照创建、全量遍历、
        /// 每条读到的命令行解析都不得崩；行格式必须是 pid|name|cmdline。
        #[test]
        fn snapshot_machinery_works() {
            let out = snapshot_processes().expect("原生枚举不应整体失败");
            for line in out.lines() {
                let parts: Vec<&str> = line.splitn(3, '|').collect();
                assert_eq!(parts.len(), 3, "行格式必须是 pid|name|cmdline: {line}");
                assert!(
                    parts[0].chars().all(|c| c.is_ascii_digit()),
                    "pid 应为纯数字: {line}"
                );
                assert!(!parts[1].is_empty(), "进程名不应为空: {line}");
            }
        }

        /// 自身命令行必须读得到（new() 自检路径），且是原始串（含完整路径）。
        #[test]
        fn self_cmdline_is_read_verbatim() {
            let q = CmdLineQuery::new().expect("ntdll 命令行路径应可用");
            let own = q.cmdline_of(std::process::id());
            assert!(!own.is_empty(), "自身命令行不应为空");
            assert!(
                own.to_ascii_lowercase().contains(".exe"),
                "自身命令行应包含测试二进制路径: {own}"
            );
        }

        /// PEB 直读路径单独验证：类 75 被废的机器（实测 Win11 26200）上它是唯一
        /// 机制，必须能读出自身命令行，防止这条兜底悄悄烂掉。
        #[test]
        fn peb_route_reads_self_cmdline() {
            let Some(f) = CmdLineQuery::resolve_nt_query() else {
                panic!("ntdll 应可解析");
            };
            let q = CmdLineQuery {
                nt_query_information_process: f,
                use_peb: true,
            };
            let own = q.cmdline_of(std::process::id());
            assert!(!own.is_empty(), "PEB 路径应能读出自身命令行");
            assert!(
                own.to_ascii_lowercase().contains(".exe"),
                "自身命令行应包含测试二进制路径: {own}"
            );
        }
    }
}

#[cfg(target_os = "windows")]
pub fn all_processes() -> String {
    // 必须拿到完整命令行：run_state 用 model_files 里的模型路径做指纹匹配，
    // 而 tasklist 只有进程名，model_files 非空时永远匹配不上 → 状态永远「未运行」。
    // 仅拉取与模型引擎/脚本相关的进程，把上百 KB 的全量进程表缩减至数 KB。
    // 除了按进程名，还按命令行兜底（`.gguf` / 启动器日志标记）：用户常把推理程序改名
    // （server.exe、my-llama.exe…），只按名字过滤会漏匹配 → 明明在跑却显示「未运行」。
    //
    // 优先原生枚举（Toolhelp + ntdll，约 1ms）；机制性失败才退回下面的 PowerShell。
    // 原生成功但结果为空 = 真的没有匹配进程，直接返回——不能为空结果去吃一次
    // PowerShell 冷启动，否则 3 秒一次的探活又慢回去。
    if let Some(native) = native_proc_probe::snapshot_processes() {
        return native;
    }
    // 兜底：wmic 在 Win11 24H2 起已移除，改用 Get-CimInstance，并强制 UTF-8 输出避免中文路径变乱码。
    let ps = run_stdout_timeout(
        &crate::proc::sys_tool("powershell"),
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Get-CimInstance Win32_Process -Filter \"Name LIKE 'llama%' OR Name LIKE 'strata%' OR Name LIKE 'python%' OR Name LIKE 'sd%' OR Name='cmd.exe' OR Name='bash.exe' OR Name='sh.exe' OR Name LIKE 'ai-launcher%' OR CommandLine LIKE '%.gguf%' OR CommandLine LIKE '%--wrap%'\" | ForEach-Object { '{0}|{1}|{2}' -f $_.ProcessId, $_.Name, $_.CommandLine }",
        ],
        std::time::Duration::from_secs(6),
    );
    if !ps.trim().is_empty() {
        return ps;
    }
    // 兜底：PowerShell 不可用时用 tasklist CSV 转为统一的 `PID|Name|` 格式供 process.rs 解析
    let csv = run_stdout(&crate::proc::sys_tool("tasklist"), &["/FO", "CSV", "/NH"]);
    let mut out = String::new();
    for line in csv.lines() {
        let mut cols = line.split("\",\"");
        let name = cols.next().unwrap_or("").trim().trim_matches('"');
        let pid = cols.next().unwrap_or("").trim().trim_matches('"');
        if !name.is_empty() && !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(pid);
            out.push('|');
            out.push_str(name);
            out.push_str("|\n");
        }
    }
    out
}

// ============ Strata 引擎探测（跨平台） ============

/// Strata 引擎探测结果。
#[derive(Clone, Debug, Default)]
pub struct StrataInfo {
    /// 安装根目录（如 ~/.local/share/strata）
    pub root: String,
    /// 版本号（如 0.2.22 或 build 0.1.69）。探测时真的会跑 `--version` 填充，
    /// 结果完整性保留（设置页后续展示），当前暂无读者。
    #[allow(dead_code)]
    pub version: String,
    /// 可执行文件路径（strata.cmd / strata.exe）
    pub bin: String,
}

impl StrataInfo {
    /// 带目录提示的探测：设置页填了 strata 目录时优先用那里的可执行文件。
    pub fn probe_with_hint(hint: Option<&str>) -> Self {
        // 1. 找 strata 命令（显式目录 → 注册表 → 常见安装位置 → PATH）
        let bin = find_strata_bin(hint);

        // 2. 读版本（.cmd 必须经 cmd /c 才能执行）
        let version = match &bin {
            Some(b) => {
                let out = run_strata_cmd(b, &["--version"]);
                parse_strata_version(&out)
            }
            None => String::new(),
        };

        // 3. 解析安装根目录（从 bin 路径往上找含 "strata" 的目录）
        let root = match &bin {
            Some(b) => infer_strata_root(b),
            None => String::new(),
        };

        StrataInfo {
            root,
            version,
            bin: bin.unwrap_or_default(),
        }
    }
}


/// 从注册表的卸载信息里读 strata 的安装目录。
/// 通过 UTF-8 PowerShell 读取，避免中文用户名在 `reg.exe` OEM/GBK 编码下变乱码。
#[cfg(target_os = "windows")]
fn strata_install_from_registry() -> Option<String> {
    let ps = "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
$roots=@('HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall','HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall'); \
foreach($r in $roots){ \
  $direct = Join-Path $r 'Strata'; \
  if(Test-Path $direct){ $v=(Get-ItemProperty $direct -ErrorAction SilentlyContinue).InstallLocation; if($v){ Write-Output $v; exit 0 } } \
}; \
foreach($r in $roots){ \
  if(Test-Path $r){ \
    foreach($k in (Get-ChildItem $r -ErrorAction SilentlyContinue)){ \
      $p = Get-ItemProperty $k.PSPath -ErrorAction SilentlyContinue; \
      if(($k.PSChildName -like '*Strata*' -or $p.DisplayName -like '*Strata*') -and $p.InstallLocation){ Write-Output $p.InstallLocation; exit 0 } \
    } \
  } \
}";
    let out = run_stdout(&crate::proc::sys_tool("powershell"), &["-NoProfile", "-NonInteractive", "-Command", ps]);
    for line in out.lines() {
        let v = line.trim().trim_matches('"').trim();
        if !v.is_empty() {
            return Some(v.to_string());
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn strata_install_from_registry() -> Option<String> {
    None
}

type StrataBinCache = std::sync::RwLock<Option<(Option<String>, Option<String>)>>;

fn strata_bin_cache() -> &'static StrataBinCache {
    static CACHE: std::sync::OnceLock<StrataBinCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(None))
}

/// 找 strata 可执行文件（带进程内缓存，修改 Strata 目录或安装后失效）。
fn find_strata_bin(hint: Option<&str>) -> Option<String> {
    let hint_key = hint.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Ok(g) = strata_bin_cache().read() {
        if let Some((ref cached_hint, ref cached_bin)) = *g {
            if cached_hint == &hint_key {
                return cached_bin.clone();
            }
        }
    }
    let found = find_strata_bin_uncached(hint);
    if let Ok(mut g) = strata_bin_cache().write() {
        *g = Some((hint_key, found.clone()));
    }
    found
}

fn find_strata_bin_uncached(hint: Option<&str>) -> Option<String> {
    use std::path::{Path, PathBuf};

    // 新版 strata 的 CLI 是 control\bin\strata.cmd，引擎才是 strata.exe。
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["strata.cmd", "strata.exe", "strata.bat", "strata"]
    } else {
        &["strata"]
    };

    /// 在一个目录里找：直接、bin/、control/bin/、term/bin/、以及版本子目录
    fn look_in_dir(dir: &Path, names: &[&str]) -> Option<String> {
        let mut tries: Vec<PathBuf> = vec![dir.to_path_buf()];
        for sub in [&["bin"][..], &["control", "bin"][..], &["control"][..], &["term", "bin"][..]] {
            let mut p = dir.to_path_buf();
            for seg in sub {
                p = p.join(seg);
            }
            tries.push(p);
        }
        for t in &tries {
            for n in names {
                let cand = t.join(n);
                if cand.is_file() {
                    return Some(cand.display().to_string());
                }
            }
        }
        // 版本号子目录：engine-0.1.69 / 0.1.100 之类，按数值版本号降序
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut subs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            subs.sort_by(|a, b| {
                let ka = version_sort_key(&a.file_name().unwrap_or_default().to_string_lossy());
                let kb = version_sort_key(&b.file_name().unwrap_or_default().to_string_lossy());
                kb.cmp(&ka).then_with(|| b.cmp(a))
            });
            for sub in subs {
                if !sub.is_dir() {
                    continue;
                }
                for t in [sub.clone(), sub.join("bin"), sub.join("control").join("bin")] {
                    for n in names {
                        let cand = t.join(n);
                        if cand.is_file() {
                            return Some(cand.display().to_string());
                        }
                    }
                }
            }
        }
        None
    }

    // 0. 设置页指定的目录优先
    if let Some(dir) = hint {
        let d = dir.trim();
        if !d.is_empty() && Path::new(d).is_dir() {
            if let Some(p) = look_in_dir(Path::new(d), names) {
                return Some(p);
            }
        }
    }

    // 1. 注册表里的安装目录（最准）
    if let Some(root) = strata_install_from_registry() {
        if let Some(p) = look_in_dir(Path::new(&root), names) {
            return Some(p);
        }
    }

    // 2. ~/.local/bin（Linux / macOS 常见安装位置）及 macOS Homebrew / Application Support
    if let Some(home) = std::env::var_os("HOME") {
        for n in names {
            let path = PathBuf::from(&home).join(".local").join("bin").join(n);
            if path.is_file() {
                return Some(path.display().to_string());
            }
        }
        #[cfg(target_os = "macos")]
        {
            let app_sup = PathBuf::from(&home)
                .join("Library")
                .join("Application Support")
                .join("Strata");
            if let Some(p) = look_in_dir(&app_sup, names) {
                return Some(p);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            for n in names {
                let path = Path::new(dir).join(n);
                if path.is_file() {
                    return Some(path.display().to_string());
                }
            }
        }
    }

    // 3. Windows 常见安装目录（Programs\Strata 是当前版本装的地方）
    #[cfg(target_os = "windows")]
    {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(v) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(&v).join("Programs").join("Strata"));
            dirs.push(PathBuf::from(&v).join("Programs").join("strata"));
            dirs.push(PathBuf::from(&v).join("Strata"));
            dirs.push(PathBuf::from(&v).join("strata"));
        }
        if let Some(v) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(&v).join("strata"));
        }
        for drive in ["C:", "D:", "E:"] {
            dirs.push(PathBuf::from(format!("{}{}strata-official", drive, "\\")));
            dirs.push(PathBuf::from(format!("{}{}Strata", drive, "\\")));
            dirs.push(PathBuf::from(format!("{}{}strata", drive, "\\")));
        }
        for d in dirs {
            if let Some(p) = look_in_dir(&d, names) {
                return Some(p);
            }
        }
    }

    // 4. PATH
    for n in names {
        #[cfg(target_os = "windows")]
        let out = run_stdout(&crate::proc::sys_tool("where"), &[n]);
        #[cfg(not(target_os = "windows"))]
        let out = run_stdout("sh", &["-c", &format!("command -v {}", n)]);
        if let Some(p) = out.lines().next().map(|s| s.trim().to_string()) {
            if !p.is_empty() && Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// 从 `strata --version` 输出解析版本号。
/// 格式：`strata 0.2.22 (build 0.1.69; python 3.12.15 ...)`
fn parse_strata_version(out: &str) -> String {
    // `strata --version` 实际输出：`strata 0.2.22 (build 0.1.69; python 3.12.15 at ...)`
    // 0.2.22 是应用（CLI/桌面壳）版本，0.1.69 才是真正跑推理的引擎 build，
    // 引擎 exe 在 components/engine/0.1.69-windows-x86_64-cuda-cuda12/strata.exe。
    // 两个都报出来，免得看到 `0.2.22` 又看到引擎日志里的 `0.1.69` 对不上。
    let mut app = String::new();
    let mut build = String::new();
    for line in out.lines() {
        let line = line.trim();
        if app.is_empty() {
            if let Some(rest) = line.strip_prefix("strata ") {
                let v: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                if !v.is_empty() {
                    app = v;
                }
            }
        }
        if build.is_empty() {
            if let Some(idx) = line.find("build ") {
                let rest = &line[idx + 6..];
                let v: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                if !v.is_empty() {
                    build = v;
                }
            }
        }
    }
    match (app.is_empty(), build.is_empty()) {
        (false, false) => format!("{} · 引擎 {}", app, build),
        (false, true) => app,
        (true, false) => format!("build {}", build),
        (true, true) => String::new(),
    }
}

/// 从 bin 路径推断安装根目录：往上找名字含 "strata" 的目录。
fn infer_strata_root(bin: &str) -> String {
    let path = std::path::Path::new(bin);
    if let Some(parent) = path.parent() {
        if parent.file_name().and_then(|n| n.to_str()) == Some("bin") {
            if let Some(local) = parent.parent() {
                if local.file_name().and_then(|n| n.to_str()) == Some(".local") {
                    let sibling = local.join("share").join("strata");
                    if sibling.is_dir() {
                        return sibling.display().to_string();
                    }
                }
            }
        }
    }
    let mut fallback: Option<String> = None;
    let mut cur = path.parent();
    while let Some(dir) = cur {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let lower = name.to_ascii_lowercase();
        // 安装根目录本身（优先最外层或含 strata 的目录，跳过 engine-*）
        if lower.contains("strata") && !lower.starts_with("engine") {
            return dir.display().to_string();
        }
        if fallback.is_none()
            && (lower.starts_with("engine-")
                || lower.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false))
        {
            if let Some(parent) = dir.parent() {
                let pname = parent.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !pname.is_empty() {
                    fallback = Some(parent.display().to_string());
                }
            }
        }
        // ~/.local/share/strata/terminal/current/bin
        if name.eq_ignore_ascii_case("share") {
            let strata = dir.join("strata");
            if strata.is_dir() {
                return strata.display().to_string();
            }
        }
        cur = dir.parent();
    }
    fallback.unwrap_or_default()
}

/// Strata 最新版本查询结果。
#[derive(Clone, Debug, Default)]
pub struct StrataLatest {
    /// feed 里给这台机器选的引擎版本（Qwen 及其他模型那套）
    pub engine_installed: String,
    pub engine_offered: String,
    /// Control 组件
    pub control_installed: String,
    pub control_offered: String,
    /// 桌面 App 的最新版本
    pub app_offered: String,
    /// 签名 feed 的序号，用来确认这次真的读到了 feed
    pub feed_sequence: u64,
    /// 这次走的是哪条路：`strata feed` 还是 `github api`
    pub via: String,
}

impl StrataLatest {
    pub fn engine_outdated(&self) -> bool {
        !self.engine_offered.is_empty() && self.engine_offered != self.engine_installed
    }
    pub fn control_outdated(&self) -> bool {
        !self.control_offered.is_empty() && self.control_offered != self.control_installed
    }
}

/// 一套已安装的 Strata 引擎。
///
/// Strata 按模型架构分引擎：Qwen 及其他模型用 `components/engine/<variant>`，
/// inkling2 用 `components/shapes/inkling2/engine/<variant>`。
/// 两条线的版本号经常不同（本机 0.1.70 vs 0.1.71），所以必须分开报。
#[derive(Clone)]
pub struct StrataEngine {
    /// 归属：主引擎是「Qwen 及其他模型」，分架构引擎是架构名（如 "inkling2"）
    pub family: String,
    /// 版本号（目录名首段）
    pub version: String,
    /// 引擎 exe 完整路径
    pub path: String,
    /// 变体目录名，如 "0.1.70-windows-x86_64-cuda-cuda12"
    pub variant: String,
}

impl StrataEngine {
    /// 主引擎（覆盖 Qwen 及其他没有分架构专用引擎的模型）
    pub fn is_primary(&self) -> bool {
        self.family == "Qwen 及其他模型"
    }
}

/// 列出本机所有已安装的 Strata 引擎：主引擎 + 每个模型架构的分引擎。
pub fn list_strata_engines() -> Vec<StrataEngine> {
    let mut out = Vec::new();
    let Some(comp) = strata_components_dir() else {
        return out;
    };

    // 主引擎：components/engine/<variant>/strata[.exe]
    let eng_root = comp.join("engine");
    if let Ok(rd) = std::fs::read_dir(&eng_root) {
        let mut names: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        for name in names {
            let dir = eng_root.join(&name);
            let exe = dir.join(if cfg!(windows) { "strata.exe" } else { "strata" });
            if exe.is_file() {
                out.push(StrataEngine {
                    family: "Qwen 及其他模型".to_string(),
                    version: version_from_dir(&name),
                    path: exe.to_string_lossy().to_string(),
                    variant: name,
                });
            }
        }
    }

    // 分架构引擎：components/shapes/<family>/engine/<variant>/strata-<family>[.exe]
    let shapes = comp.join("shapes");
    if let Ok(rd) = std::fs::read_dir(&shapes) {
        let mut fams: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        fams.sort();
        for fam in fams {
            let eng = shapes.join(&fam).join("engine");
            let Ok(rd2) = std::fs::read_dir(&eng) else {
                continue;
            };
            let mut variants: Vec<String> = rd2
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect();
            variants.sort();
            for v in variants {
                let dir = eng.join(&v);
                if !dir.is_dir() {
                    continue;
                }
                // 先试「strata-<family>」，但目录里的名字不一定跟 family 完全一样
                // （inkling2 的引擎叫 strata-inkling.exe），所以再扫一遍 strata* 兜底。
                let mut found: Option<std::path::PathBuf> = None;
                for cand in [format!("strata-{}.exe", fam), format!("strata-{}", fam)] {
                    let p = dir.join(&cand);
                    if p.is_file() {
                        found = Some(p);
                        break;
                    }
                }
                if found.is_none() {
                    if let Ok(rd3) = std::fs::read_dir(&dir) {
                        let mut exes: Vec<std::path::PathBuf> = rd3
                            .flatten()
                            .map(|e| e.path())
                            .filter(|p| {
                                if !p.is_file() {
                                    return false;
                                }
                                let starts = p
                                    .file_name()
                                    .map(|n| n.to_string_lossy().to_lowercase().starts_with("strata"))
                                    .unwrap_or(false);
                                if !starts {
                                    return false;
                                }
                                #[cfg(target_os = "windows")]
                                {
                                    let ext = p
                                        .extension()
                                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                                        .unwrap_or_default();
                                    matches!(ext.as_str(), "exe" | "cmd" | "bat")
                                }
                                #[cfg(not(target_os = "windows"))]
                                {
                                    use std::os::unix::fs::PermissionsExt;
                                    std::fs::metadata(p)
                                        .map(|m| m.permissions().mode() & 0o111 != 0)
                                        .unwrap_or(false)
                                }
                            })
                            .collect();
                        exes.sort();
                        found = exes.into_iter().next();
                    }
                }
                if found.is_none() {
                    let p = dir.join(if cfg!(windows) { "strata.exe" } else { "strata" });
                    if p.is_file() {
                        found = Some(p);
                    }
                }
                if let Some(exe) = found {
                    out.push(StrataEngine {
                        family: fam.clone(),
                        version: version_from_dir(&v),
                        path: exe.to_string_lossy().to_string(),
                        variant: v.clone(),
                    });
                }
            }
        }
    }

    out
}

/// 从引擎目录名（"0.1.70-windows-x86_64-cuda-cuda12"）取出版本号。
fn version_from_dir(name: &str) -> String {
    name.split(['-', '_']).next().unwrap_or(name).to_string()
}

fn strata_hint_cell() -> &'static std::sync::RwLock<Option<String>> {
    static HINT: std::sync::OnceLock<std::sync::RwLock<Option<String>>> =
        std::sync::OnceLock::new();
    HINT.get_or_init(|| std::sync::RwLock::new(None))
}

/// 更新进程内 Strata 安装目录提示（同步清空架构探测缓存，使自定义路径立即生效）。
pub fn set_strata_hint(path: &str) {
    let trimmed = path.trim();
    let next = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    };
    if let Ok(mut g) = strata_hint_cell().write() {
        *g = next;
    }
    invalidate_strata_archs_cache();
}

/// 读取当前进程内 Strata 安装目录提示。
pub fn current_strata_hint() -> Option<String> {
    strata_hint_cell().read().ok().and_then(|g| g.clone())
}

/// Strata 组件目录：`hint/components` 或 `%LOCALAPPDATA%\Strata\components` / `~/.local/share/strata/components`。
fn strata_components_dir() -> Option<std::path::PathBuf> {
    let hint = current_strata_hint();
    strata_components_dir_with_hint(hint.as_deref())
}

pub(crate) fn strata_components_dir_with_hint(hint: Option<&str>) -> Option<std::path::PathBuf> {
    if let Some(h) = hint {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            let hp = std::path::PathBuf::from(trimmed);
            if hp.file_name().and_then(|n| n.to_str()) == Some("components") && hp.is_dir() {
                return Some(hp);
            }
            let mut cur: Option<&std::path::Path> = Some(hp.as_path());
            for _ in 0..5 {
                let Some(dir) = cur else { break };
                let comp = dir.join("components");
                if comp.is_dir() {
                    return Some(comp);
                }
                cur = dir.parent();
            }
        }
    }
    if let Ok(v) = std::env::var("STRATA_COMPONENTS_DIR") {
        let p = std::path::PathBuf::from(v);
        if p.is_dir() {
            return Some(p);
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(la) = std::env::var("LOCALAPPDATA") {
        let p = std::path::PathBuf::from(la).join("Strata").join("components");
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let p = std::path::PathBuf::from(&home)
            .join(".local")
            .join("share")
            .join("strata")
            .join("components");
        if p.is_dir() {
            return Some(p);
        }
        #[cfg(target_os = "macos")]
        {
            let mac_p = std::path::PathBuf::from(&home)
                .join("Library")
                .join("Application Support")
                .join("Strata")
                .join("components");
            if mac_p.is_dir() {
                return Some(mac_p);
            }
        }
    }
    None
}

/// 测一下下载代理通不通：走代理（或直连）HEAD 一下 GitHub API。
/// 应在后台线程调用；返回 `(是否成功, 展示文案)`。
pub fn test_proxy(proxy: &str) -> (bool, String) {
    let p = proxy.trim();
    if !p.is_empty() {
        let valid_scheme = p.starts_with("http://")
            || p.starts_with("https://")
            || p.starts_with("socks5://")
            || p.starts_with("socks5h://");
        if !valid_scheme || p.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return (
                false,
                crate::i18n::t("代理地址格式无效（示例：http://127.0.0.1:7890）").to_string(),
            );
        }
    }

    #[cfg(target_os = "windows")]
    {
        if p.starts_with("socks5://") || p.starts_with("socks5h://") {
            return (
                false,
                crate::i18n::t("Windows 暂不支持 SOCKS5 下载代理，请改用 http:// 或 https://").to_string(),
            );
        }
        // 通过环境变量传递代理地址，彻底消除引号/Unicode 弯引号注入；强制 UTF-8 输出避免中文乱码
        let ps = "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
try { \
  $ht = @{ Uri='https://api.github.com'; Method='Head'; TimeoutSec=8; UseBasicParsing=$true }; \
  if ($env:AI_LAUNCHER_TEST_PROXY) { $ht['Proxy'] = $env:AI_LAUNCHER_TEST_PROXY }; \
  $r = Invoke-WebRequest @ht; \
  Write-Output ('OK:' + [int]$r.StatusCode) \
} catch { Write-Output ('ERR:' + $_.Exception.Message) }";
        let mut cmd = crate::proc::hidden(crate::proc::sys_tool("powershell"));
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            ps,
        ]);
        if p.is_empty() {
            cmd.env_remove("AI_LAUNCHER_TEST_PROXY");
        } else {
            cmd.env("AI_LAUNCHER_TEST_PROXY", p);
        }
        let (_, out) = run_cmd_timeout(cmd, std::time::Duration::from_secs(12), true);
        let t = out.trim();
        if let Some(code) = t.strip_prefix("OK:") {
            let msg = if p.is_empty() {
                crate::tf!("直连可用（HTTP {}）", code.trim())
            } else {
                crate::tf!("代理可用（HTTP {}）", code.trim())
            };
            return (true, msg);
        }
        let err = t.strip_prefix("ERR:").unwrap_or(t).trim();
        let msg = if err.is_empty() {
            crate::i18n::t("代理测试超时或无输出").to_string()
        } else if p.is_empty() {
            crate::tf!("直连失败：{}", err)
        } else {
            crate::tf!("代理失败：{}", err)
        };
        (false, msg)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut cmd = crate::proc::hidden("curl");
        cmd.args([
            "-sS",
            "-I",
            "-o",
            "/dev/null",
            "-w",
            "OK:%{http_code}",
            "--max-time",
            "8",
        ]);
        if !p.is_empty() {
            cmd.args(["-x", p]);
        }
        cmd.arg("https://api.github.com");
        let (ok, out) = run_cmd_timeout(cmd, std::time::Duration::from_secs(12), true);
        let t = out.trim();
        if ok {
            if let Some(code) = t.strip_prefix("OK:") {
                let c = code.trim();
                if !c.is_empty() && c != "000" {
                    let msg = if p.is_empty() {
                        crate::tf!("直连可用（HTTP {}）", c)
                    } else {
                        crate::tf!("代理可用（HTTP {}）", c)
                    };
                    return (true, msg);
                }
            }
        }
        let err = t.strip_prefix("OK:000").unwrap_or(t).trim();
        let msg = if err.is_empty() {
            crate::i18n::t("代理测试超时或无输出").to_string()
        } else if p.is_empty() {
            crate::tf!("直连失败：{}", err)
        } else {
            crate::tf!("代理失败：{}", err)
        };
        (false, msg)
    }
}

fn strata_archs_cell() -> &'static std::sync::RwLock<Option<Vec<String>>> {
    static CACHE: std::sync::OnceLock<std::sync::RwLock<Option<Vec<String>>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(None))
}

/// 清空 Strata 架构与可执行文件缓存（在安装 Strata 或修改 Strata 目录后调用，触发重新探测）。
pub fn invalidate_strata_archs_cache() {
    if let Ok(mut g) = strata_archs_cell().write() {
        *g = None;
    }
    if let Ok(mut g) = strata_bin_cache().write() {
        *g = None;
    }
}

/// 同步探测 Strata 支持的架构清单并写入进程缓存（供后台线程直接调用，避免先缓存基线值）。
pub fn probe_strata_supported_archs_sync() -> Vec<String> {
    let v = compute_strata_supported_archs();
    if let Ok(mut g) = strata_archs_cell().write() {
        *g = Some(v.clone());
    }
    v
}

pub fn strata_supported_archs() -> Vec<String> {
    // 结果进程内缓存且首次探测放后台，避免 UI 主线程首帧同步 spawn `strata --families`。
    static PROBING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let cell = strata_archs_cell();
    if let Ok(g) = cell.read() {
        if let Some(v) = g.as_ref() {
            return v.clone();
        }
    }
    if !PROBING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(move || {
            let _guard = crate::proc::StaticBusyGuard::new(&PROBING);
            let _ = probe_strata_supported_archs_sync();
        });
    }
    vec!["qwen4exp".to_string(), "qwen35moe".to_string()]
}

/// 把形如 `"0.1.100-windows-..."` 或 `"engine-0.1.70"` 的版本字符串拆成数值元组，避免 `"0.1.99" > "0.1.100"` 字典序错判。
fn version_sort_key(name: &str) -> Vec<u64> {
    let start = name.find(|c: char| c.is_ascii_digit()).unwrap_or(name.len());
    let ver_part = name[start..]
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()
        .unwrap_or("");
    ver_part
        .split('.')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u64>().unwrap_or(0))
        .collect()
}

/// 真正干活的版本：主引擎 `--families` ∪ shapes 目录名。
/// 从 `components/engine/<ver>/strata(.exe)` 里挑最新的一版主引擎。
/// 只用来问 `--families`，不加载模型，所以挑哪版都行，取最新最稳。
pub fn strata_engine_exe() -> Option<std::path::PathBuf> {
    let engines = strata_components_dir()?.join("engine");
    let exe_name = if cfg!(target_os = "windows") {
        "strata.exe"
    } else {
        "strata"
    };
    let mut best: Option<(Vec<u64>, std::path::PathBuf)> = None;
    for e in std::fs::read_dir(&engines).ok()?.flatten() {
        if !e.path().is_dir() {
            continue;
        }
        let exe = e.path().join(exe_name);
        if !exe.is_file() {
            continue;
        }
        // 目录名形如 0.1.70-windows-x86_64-cuda-cuda12，按数值版本号比较
        let name = e.file_name().to_string_lossy().to_string();
        let ver = version_sort_key(&name);
        if best.as_ref().map(|(v, _)| ver > *v).unwrap_or(true) {
            best = Some((ver, exe));
        }
    }
    best.map(|(_, p)| p)
}

/// Strata 引擎到底支持哪些 gguf 架构（`general.architecture` 的值）。
///
/// 没有官方机读清单，实测两条来源可用、一条不行：
/// - **可用**：`components/shapes/<family>/` 是分架构引擎，目录名就是 gguf 架构名
///   （本机装过 `inkling2`）。
/// - **可用**：主引擎里编译进去的 `qwen4exp` / `qwen35moe`（`strata.exe` 二进制里
///   能 grep 到；`qwen2` / `gemma4` / `hy_v3` / `hunyuan-dense` 一个都没有）。
/// - **不可用**：`strata.exe --help` 只打印 `generate` 子命令的参数，不列模型架构；
///   `engine-component.json` 里的 `archs` 是 GPU 的 `sm_XX`，不是模型架构。
fn compute_strata_supported_archs() -> Vec<String> {
    // 基线是引擎历史上认过的两类。引擎自报只做**增补**，不做删减：
    // strata 命令不在 PATH 时（首次启动、便携解压、只装了 components 没装 bin）
    // 探测会落空，这时必须还能把 qwen4exp 判给 strata，不能退化成 llama。
    let mut set: Vec<String> = vec!["qwen4exp".to_string(), "qwen35moe".to_string()];
    // 1) 主引擎自报：`strata.exe --families` 直接打印它认的架构名（不加载模型，秒回）。
    //    引擎将来加新架构时靠这一条自动跟上。
    //    注意这里直接从 components/engine 里找引擎本体，**不走 StrataInfo::probe()**：
    //    后者找的是 PATH/安装里的 strata.cmd，很多机器只有 components 没有 bin。
    if let Some(exe) = strata_engine_exe() {
        let out = run_strata_cmd(&exe.to_string_lossy(), &["--families"]);
        let line = out
            .lines()
            .map(|l| l.trim())
            .find(|l| {
                let low = l.to_ascii_lowercase();
                !l.is_empty() && !low.contains("unknown") && !low.contains("strata generate")
            });
        if let Some(line) = line {
            for tok in line.split_whitespace() {
                let n = tok.to_lowercase();
                if !n.is_empty() && !set.iter().any(|s| s == &n) {
                    set.push(n);
                }
            }
        }
    }
    // 2) 分架构引擎（shapes/<arch>/）：目录名就是它认的架构
    if let Some(comp) = strata_components_dir() {
        if let Ok(rd) = std::fs::read_dir(comp.join("shapes")) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    if !n.is_empty() && !set.iter().any(|s| s == &n) {
                        set.push(n);
                    }
                }
            }
        }
    }
    set.sort();
    set
}

/// 检测 Strata 最新版本。
///
/// 主路径是问 strata 自己的签名 feed（`strata update --check --output json`）：
/// 免 API key、不受匿名调用限流影响，而且报的正是「这台机器该装什么」。
/// 只有 strata 不在时才退回 GitHub API（可传 token 提高限额）。
pub fn check_strata_latest(token: Option<&str>, hint: Option<&str>) -> Option<StrataLatest> {
    check_strata_latest_feed(hint).or_else(|| check_strata_latest_github(token))
}

/// 走 strata 自带的签名 feed。返回 None 表示 strata 不可用或输出不是预期 JSON。
fn check_strata_latest_feed(hint: Option<&str>) -> Option<StrataLatest> {
    let info = StrataInfo::probe_with_hint(hint);
    if info.bin.is_empty() {
        return None;
    }
    let out = run_strata_cmd(&info.bin, &["update", "--check", "--output", "json"]);
    if !out.contains("\"schema_version\"") || !out.contains("\"offered\"") {
        return None;
    }

    let engine_installed = json_path_str(&out, &["\"engine\"", "\"installed\"", "\"version\""])
        .unwrap_or_default();
    let engine_offered =
        json_path_str(&out, &["\"engine\"", "\"offered\"", "\"version\""]).unwrap_or_default();
    let control_installed =
        json_path_str(&out, &["\"control\"", "\"installed\""]).unwrap_or_default();
    let control_offered = json_path_str(&out, &["\"control\"", "\"offered\""]).unwrap_or_default();
    let app_offered = json_path_str(&out, &["\"app\"", "\"offered\""]).unwrap_or_default();
    let feed_sequence = json_path_num(&out, "\"sequence\"").unwrap_or(0);

    if engine_offered.is_empty() && app_offered.is_empty() {
        return None;
    }

    Some(StrataLatest {
        engine_installed,
        engine_offered,
        control_installed,
        control_offered,
        app_offered,
        feed_sequence,
        via: "strata feed".to_string(),
    })
}

/// 通用 GitHub JSON GET 请求（自动带上可选 Token 与下载代理）。
fn fetch_github_json(url: &str, token: Option<&str>) -> Option<String> {
    let tok = token
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect::<String>();
    let proxy = crate::engine::current_proxy();

    #[cfg(target_os = "windows")]
    let body = {
        let ps = format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
             $h = @{{'User-Agent'='ai-launcher'}}; \
             if ($env:AI_LAUNCHER_GH_TOKEN) {{ $h['Authorization'] = 'Bearer ' + $env:AI_LAUNCHER_GH_TOKEN }}; \
             $ht = @{{ Uri='{}'; Headers=$h; TimeoutSec=12 }}; \
             if ($env:AI_LAUNCHER_PROXY) {{ $ht['Proxy'] = $env:AI_LAUNCHER_PROXY }}; \
             try {{ (Invoke-RestMethod @ht) | ConvertTo-Json -Compress }} catch {{ exit 1 }}",
            url
        );
        let mut cmd = crate::proc::hidden(crate::proc::sys_tool("powershell"));
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps]);
        if tok.is_empty() {
            cmd.env_remove("AI_LAUNCHER_GH_TOKEN");
        } else {
            cmd.env("AI_LAUNCHER_GH_TOKEN", &tok);
        }
        if proxy.is_empty() {
            cmd.env_remove("AI_LAUNCHER_PROXY");
        } else {
            cmd.env("AI_LAUNCHER_PROXY", &proxy);
        }
        let (ok, out) = run_cmd_timeout(cmd, std::time::Duration::from_secs(15), false);
        if !ok {
            return None;
        }
        out
    };

    #[cfg(not(target_os = "windows"))]
    let body = {
        let mut c = crate::proc::hidden("curl");
        c.args(["-sL", "--max-time", "12", "-H", "User-Agent: ai-launcher"]);
        if !proxy.is_empty() {
            c.args(["-x", &proxy]);
        }
        if !tok.is_empty() {
            // 经 stdin (--config -) 传递 Authorization，避免 token 暴露在 /proc/<pid>/cmdline
            c.args(["--config", "-"]);
            c.arg(url);
            let cfg_line = format!("header = \"Authorization: Bearer {}\"\n", tok);
            let (ok, out) = run_cmd_timeout_stdin(
                c,
                std::time::Duration::from_secs(15),
                false,
                Some(cfg_line.as_bytes()),
            );
            if !ok {
                return None;
            }
            out
        } else {
            c.arg(url);
            let (ok, out) = run_cmd_timeout(c, std::time::Duration::from_secs(15), false);
            if !ok {
                return None;
            }
            out
        }
    };

    Some(body)
}

/// 备用：GitHub releases/latest API。匿名调用有 60 次/小时的限流，
/// 撞上了就什么都拿不到——这正是之前「检测最新版一直没动静」的原因。
fn check_strata_latest_github(token: Option<&str>) -> Option<StrataLatest> {
    let body = fetch_github_json(
        "https://api.github.com/repos/Niko1221/Strata/releases/latest",
        token,
    )?;
    let tag = extract_json_string(&body, "tag_name")?;
    let version = tag.trim_start_matches('v').to_string();
    Some(StrataLatest {
        app_offered: version,
        via: "github api".to_string(),
        ..Default::default()
    })
}

/// 本程序（ai-launcher）最新版本信息。
#[derive(Clone, Debug)]
pub struct AppUpdateInfo {
    pub latest: String,
    pub url: String,
    /// 对应平台的下载资产（Windows: ai-launcher.exe；Linux: ai-launcher），无匹配或未发布平台为 None。
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub asset_digest: Option<String>,
}

/// 语义版本号比较：`latest` 严格大于 `current` 时返回 `true`。
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let a = version_sort_key(latest);
    let b = version_sort_key(current);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let n = a.len().max(b.len());
    for i in 0..n {
        let va = *a.get(i).unwrap_or(&0);
        let vb = *b.get(i).unwrap_or(&0);
        if va != vb {
            return va > vb;
        }
    }
    false
}

const APP_REPO: &str = "jianonline/ai-launcher";

/// 当前平台的发布资产名（仅 CI 实际发布自更新二进制的平台返回 Some，其余平台返回 None 走浏览器兜底）。
pub fn platform_asset_name() -> Option<&'static str> {
    if cfg!(target_os = "windows") {
        Some("ai-launcher.exe")
    } else if cfg!(target_os = "linux") {
        Some("ai-launcher")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("ai-launcher-macos-arm64.zip")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("ai-launcher-macos-x64.zip")
    } else {
        None
    }
}

/// 从 release JSON 里挑选当前平台的资产（不匹配时回落 None，让上层用浏览器兜底）。
fn pick_platform_asset(body: &serde_json::Value) -> (Option<String>, Option<String>, Option<u64>, Option<String>) {
    let Some(want) = platform_asset_name() else {
        return (None, None, None, None);
    };
    let assets = match body.get("assets").and_then(|a| a.as_array()) {
        Some(a) => a,
        None => return (None, None, None, None),
    };
    for asset in assets {
        let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
        if name != want {
            continue;
        }
        let url = asset
            .get("browser_download_url")
            .and_then(|u| u.as_str())
            .map(str::to_string);
        let size = asset.get("size").and_then(|s| s.as_u64());
        let digest = asset
            .get("digest")
            .and_then(|d| d.as_str())
            .map(str::to_string);
        if url.is_some() {
            return (Some(name.to_string()), url, size, digest);
        }
    }
    (None, None, None, None)
}

/// 检测 ai-launcher 本身在 GitHub Releases 上的最新版本（后台线程调用）。
pub fn check_app_latest(token: Option<&str>) -> Option<AppUpdateInfo> {
    let api_url = format!("https://api.github.com/repos/{}/releases/latest", APP_REPO);
    let body = fetch_github_json(&api_url, token)?;
    let root = parse_json_value(&body)?;
    let tag = root.get("tag_name").and_then(|t| t.as_str())?;
    let latest = tag.trim().trim_start_matches(['v', 'V']).to_string();
    if latest.is_empty() {
        return None;
    }
    let fallback_url = format!("https://github.com/{}/releases/latest", APP_REPO);
    let url = root
        .get("html_url")
        .and_then(|u| u.as_str())
        .filter(|s| s.starts_with("https://github.com/"))
        .map(str::to_string)
        .unwrap_or(fallback_url);
    let (asset_name, asset_url, asset_size, asset_digest) = pick_platform_asset(&root);
    Some(AppUpdateInfo {
        latest,
        url,
        asset_name,
        asset_url,
        asset_size,
        asset_digest,
    })
}

/// 从可能带杂项前后缀的文本中解析 JSON 对象（优先整段解析，失败时截取最外层 `{...}`）。
fn parse_json_value(json: &str) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(json) {
        return Some(v);
    }
    let a = json.find('{')?;
    let b = json.rfind('}')?;
    if a < b {
        serde_json::from_str::<serde_json::Value>(&json[a..=b]).ok()
    } else {
        None
    }
}

fn find_json_key<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match v {
        serde_json::Value::Object(map) => {
            if let Some(hit) = map.get(key) {
                return Some(hit);
            }
            for child in map.values() {
                if let Some(hit) = find_json_key(child, key) {
                    return Some(hit);
                }
            }
            None
        }
        serde_json::Value::Array(arr) => {
            for child in arr {
                if let Some(hit) = find_json_key(child, key) {
                    return Some(hit);
                }
            }
            None
        }
        _ => None,
    }
}

/// 按 anchors 路径在 JSON 中逐层取值（兼容带引号的旧调用形式，如 `"\"engine\""`），返回字符串值。
fn json_path_str(json: &str, anchors: &[&str]) -> Option<String> {
    let root = parse_json_value(json)?;
    let mut cur = &root;
    for needle in anchors {
        let key = needle.trim().trim_matches('"');
        cur = cur.get(key)?;
    }
    cur.as_str().map(str::to_string)
}

/// 在 JSON 中递归查找指定 key（兼容带引号形式）并返回 u64（feed 序号用）。
fn json_path_num(json: &str, needle: &str) -> Option<u64> {
    let root = parse_json_value(json)?;
    let key = needle.trim().trim_matches('"');
    find_json_key(&root, key)?.as_u64()
}

/// 从 JSON 文本里提取某个字符串字段的值（使用 serde_json，正确处理转义引号等字符）。
fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let root = parse_json_value(json)?;
    find_json_key(&root, key)?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_strata_version() {
        // 应用版本在前，引擎 build 在括号里，两个都要报出来：
        // 引擎日志里写的是 0.1.69，设置页只显示 0.2.22 会让人以为对不上。
        let out = "strata 0.2.22 (build 0.1.69; python 3.12.15 at /home/x/.local/share/strata/components/control/0.1.69/python/bin/python3.12)";
        assert_eq!(parse_strata_version(out), "0.2.22 · 引擎 0.1.69");
        // 只有应用版本时照旧
        assert_eq!(parse_strata_version("strata 0.2.22"), "0.2.22");
        // 只有 build 时标出来
        assert_eq!(parse_strata_version("strata (build 0.1.69)"), "build 0.1.69");
        assert_eq!(parse_strata_version("nothing here"), "");
    }

    #[test]
    fn test_infer_strata_root() {
        // 模拟 ~/.local/share/strata/terminal/current/bin/strata
        let bin = "/home/x/.local/share/strata/terminal/current/bin/strata";
        let root = infer_strata_root(bin);
        assert_eq!(root, "/home/x/.local/share/strata");
    }

    #[test]
    fn test_json_path_and_version_from_dir() {
        // 目录名 -> 版本号
        assert_eq!(version_from_dir("0.1.70-windows-x86_64-cuda-cuda12"), "0.1.70");
        assert_eq!(version_from_dir("0.1.71-windows-x86_64-cuda-cuda13"), "0.1.71");

        // 模拟 `strata update --check --output json` 的关键片段
        let json = r#"{"schema_version":1,"ok":true,"feed":{"sequence":139,"channel":"stable"},"engine":{"installed":{"version":"0.1.70","platform":"windows-x86_64"},"offered":{"version":"0.1.70"},"reasons":[]},"control":{"installed":"0.1.70","offered":"0.1.70","status":"current"},"app":{"installed":null,"offered":"0.2.23","status":"unknown-installed"}}"#;
        assert_eq!(
            json_path_str(json, &["\"engine\"", "\"installed\"", "\"version\""]).as_deref(),
            Some("0.1.70")
        );
        assert_eq!(
            json_path_str(json, &["\"engine\"", "\"offered\"", "\"version\""]).as_deref(),
            Some("0.1.70")
        );
        assert_eq!(
            json_path_str(json, &["\"control\"", "\"installed\""]).as_deref(),
            Some("0.1.70")
        );
        assert_eq!(
            json_path_str(json, &["\"app\"", "\"offered\""]).as_deref(),
            Some("0.2.23")
        );
        assert_eq!(json_path_num(json, "\"sequence\""), Some(139));
    }

    #[test]
    fn test_extract_json_string() {
        let json = r#"{"url":"x","tag_name":"v0.2.22","name":"Strata 0.2.22"}"#;
        assert_eq!(extract_json_string(json, "tag_name"), Some("v0.2.22".to_string()));
        assert_eq!(extract_json_string(json, "name"), Some("Strata 0.2.22".to_string()));
        assert_eq!(extract_json_string(json, "nonexistent"), None);
    }

    #[test]
    fn test_version_sort_key_numeric() {
        assert!(version_sort_key("0.1.100-linux") > version_sort_key("0.1.99-linux"));
        assert!(version_sort_key("0.2.0") > version_sort_key("0.1.999"));
        assert!(version_sort_key("0.1.10") > version_sort_key("0.1.2"));
        assert!(is_newer_version("1.0.92", "1.0.91"));
        assert!(is_newer_version("v1.1.0", "1.0.99"));
        assert!(!is_newer_version("1.0.91", "1.0.91"));
        assert!(!is_newer_version("1.0.9", "1.0.10"));
    }

    #[test]
    fn test_pick_platform_asset() {
        let json = r#"{"tag_name":"v1.2.3","html_url":"https://x","assets":[
            {"name":"ai-launcher","browser_download_url":"https://x/ai-launcher","size":13404760,"digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            {"name":"ai-launcher.exe","browser_download_url":"https://x/ai-launcher.exe","size":8020480,"digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
            {"name":"ai-launcher-macos-arm64.zip","browser_download_url":"https://x/ai-launcher-macos-arm64.zip","size":9123456,"digest":"sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"},
            {"name":"ai-launcher-macos-x64.zip","browser_download_url":"https://x/ai-launcher-macos-x64.zip","size":9234567,"digest":"sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"}
        ]}"#;
        let root = serde_json::from_str(json).unwrap();
        let (name, url, size, digest) = pick_platform_asset(&root);
        if let Some(expected) = platform_asset_name() {
            assert_eq!(name.as_deref(), Some(expected));
            assert!(url.unwrap().contains(expected));
            assert!(size.unwrap() > 0);
            assert!(digest.unwrap().starts_with("sha256:"));
        } else {
            assert_eq!(name, None);
            assert_eq!(url, None);
        }
    }

    #[test]
    fn test_macos_parsers() {
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages active: 200000.\nPages wired down: 100000.\nPages occupied by compressor: 50000.\n";
        let (used, total) = parse_macos_vm_stat(vm, 16 * 1024 * 1024 * 1024).unwrap();
        assert_eq!(total, 16384);
        assert!(used > 5000 && used < 6000);

        let ps = "  123 llama-server /opt/homebrew/bin/llama-server --port 8092 -m /tmp/a b.gguf\n  456 python3 python3 -m serve.server\n";
        let parsed = parse_macos_ps(ps);
        assert!(parsed.contains("123|llama-server|/opt/homebrew/bin/llama-server --port 8092 -m /tmp/a b.gguf\n"));
        assert!(parsed.contains("456|python3|python3 -m serve.server\n"));

        let ifc = "lo0: flags=8049\n\tinet 127.0.0.1 netmask 0xff000000\nen0: flags=8863\n\tinet 192.168.1.68 netmask 0xffffff00\n\tinet 169.254.10.2 netmask 0xffff0000\n";
        assert_eq!(parse_ifconfig_ipv4(ifc), vec!["192.168.1.68".to_string()]);

        // Apple Silicon M4 ioreg IOAccelerator 真实输出解析（含 Metal In use system memory）
        let ioreg_m4 = r#"      "PerformanceStatistics" = {"In use system memory (driver)"=0,"Tiler Utilization %"=48,"Renderer Utilization %"=47,"Device Utilization %"=48,"In use system memory"=711294976}"#;
        assert_eq!(parse_macos_gpu_stats(ioreg_m4), (Some(48), None, Some(711294976)));
        let ioreg_dgpu = r#"      "PerformanceStatistics" = {"Renderer Utilization %"=62,"Temperature(C)"=58}"#;
        assert_eq!(parse_macos_gpu_stats(ioreg_dgpu), (Some(62), Some(58), None));
    }

    #[test]
    fn test_windows_gpu_csv_pstate_scaling_and_smoothing() {
        // Win11 空闲 P8（210 / 2520 MHz）时，36% 桌面/OpenGL 采样应折算为约 3%
        let p8 = "1024, 24576, 42, 36, P8, 210, 2520\n";
        let (vram, temp, util) = parse_windows_gpu_csv(p8).unwrap();
        assert_eq!(vram, "1.0 / 24.0 GB");
        assert_eq!(temp, Some(42.0));
        assert!((util.unwrap() - 3.0).abs() < 0.05);

        // 推理高负载 P2（2100 / 2520 MHz）时，98% 应保持原值不被折算压低
        let p2 = "18432, 24576, 71, 98, P2, 2100, 2520\n";
        let (_, _, util_p2) = parse_windows_gpu_csv(p2).unwrap();
        assert_eq!(util_p2, Some(98.0));

        // 多卡：0 号卡空闲 P8 36%（折算 3%），1 号卡推理 P0 92%，应取 92%
        let multi = "1024, 24576, 40, 36, P8, 210, 2520\n16384, 24576, 68, 92, P0, 2520, 2520\n";
        let (mv, mt, mu) = parse_windows_gpu_csv(multi).unwrap();
        assert_eq!(mv, "17.0 / 48.0 GB (2x)");
        assert_eq!(mt, Some(68.0));
        assert_eq!(mu, Some(92.0));

        // 4 列回退格式应兼容
        let fb = "2048, 8192, 55, 44\n";
        let (_, _, ufb) = parse_windows_gpu_csv(fb).unwrap();
        assert_eq!(ufb, Some(44.0));

        // 平滑：小幅波动做 EMA，大幅起停跳变立刻响应
        assert!((smooth_windows_gpu_util(Some(4.0), 14.0) - 10.0).abs() < 0.01);
        assert_eq!(smooth_windows_gpu_util(Some(4.0), 92.0), 92.0);
        assert_eq!(smooth_windows_gpu_util(None, 7.0), 7.0);
    }

    #[test]
    fn test_windows_fallback_gpu_parser() {
        let (vram, temp, util) = parse_windows_fallback_gpu("4096.0|16384.0|28.5\n").unwrap();
        assert_eq!(vram, "4.0 / 16.0 GB");
        assert_eq!(temp, None);
        assert_eq!(util, Some(28.5));

        let (vram2, _, util2) = parse_windows_fallback_gpu("-|8192|105.0").unwrap();
        assert_eq!(vram2, "- / 8.0 GB");
        assert_eq!(util2, Some(100.0));

        assert!(parse_windows_fallback_gpu("-|-|-").is_none());
        assert!(parse_windows_fallback_gpu("").is_none());
    }

    #[test]
    fn test_pick_platform_asset_empty_only() {
        // 无匹配资产时返回 None，不 panic
        let empty = serde_json::from_str(r#"{"assets":[{"name":"other.bin"}]}"#).unwrap();
        let (name, url, size, digest) = pick_platform_asset(&empty);
        assert_eq!(name, None);
        assert_eq!(url, None);
        assert_eq!(size, None);
        assert_eq!(digest, None);
    }

    #[test]
    fn test_git_head_short_unicode_and_packed_refs() {
        // 唯一临时目录 + 失败时跳过（沙盒/权限受限环境）
        let tmp = std::env::temp_dir().join(format!(
            "ai-launcher-git-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
        if std::fs::create_dir_all(tmp.join(".git")).is_err() {
            eprintln!("skip: 临时目录不可用，跳过 git_head_short 测试");
            return;
        }
        // 探测写入：沙盒/权限受限环境下跳过而不是 panic
        let git_dir = tmp.join(".git");
        if std::fs::write(git_dir.join(".probe"), b"x").is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
            eprintln!("skip: 临时目录不可写，跳过 git_head_short 测试");
            return;
        }
        let _ = std::fs::remove_file(git_dir.join(".probe"));

        // 非 ASCII 损坏 HEAD 不得 panic，应返回 None
        std::fs::write(git_dir.join("HEAD"), "中文内容破坏字节边界").unwrap();
        assert_eq!(git_head_short(&tmp), None);

        // packed-refs 回退（无松散 refs/heads/main 文件）
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            git_dir.join("packed-refs"),
            "# pack-refs with: peeled fully-peeled\nabcdef1234567890abcdef1234567890abcdef12 refs/heads/main\n",
        )
        .unwrap();
        assert_eq!(git_head_short(&tmp).as_deref(), Some("abcdef1"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}




fn truncate_utf8(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// 读 .git/HEAD 猜版本：返回 7 位 commit（兼容 packed-refs，且不按字节切片防非 ASCII panic）。
fn git_head_short(base: &std::path::Path) -> Option<String> {
    let take7 = |s: &str| -> Option<String> {
        let short: String = s.trim().chars().take(7).collect();
        if short.len() >= 7 && short.chars().all(|c| c.is_ascii_hexdigit()) {
            Some(short)
        } else {
            None
        }
    };
    let head = base.join(".git").join("HEAD");
    let s = std::fs::read_to_string(head).ok()?;
    let s = s.trim();
    if let Some(r) = s.strip_prefix("ref: ") {
        let r = r.trim();
        let p = base.join(".git").join(r);
        if let Ok(t) = std::fs::read_to_string(&p) {
            if let Some(h) = take7(&t) {
                return Some(h);
            }
        }
        // git clone / git gc 后分支引用可能在 .git/packed-refs 中
        if let Ok(packed) = std::fs::read_to_string(base.join(".git").join("packed-refs")) {
            for line in packed.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') || line.starts_with('^') {
                    continue;
                }
                let mut it = line.split_whitespace();
                if let (Some(hash), Some(ref_name)) = (it.next(), it.next()) {
                    if ref_name == r {
                        return take7(hash);
                    }
                }
            }
        }
        None
    } else {
        take7(s)
    }
}

/// ComfyUI 版本：优先 `comfyui_version.py` 的 `__version__`
/// （便携版里它位于 `ComfyUI/` 子目录），没有就退到 .git/HEAD 的短 commit。
pub fn comfyui_version(root: &str) -> String {
    let root = root.trim();
    if root.is_empty() {
        return String::new();
    }
    let root = std::path::Path::new(root);
    for base in [root.to_path_buf(), root.join("ComfyUI")] {
        if let Ok(s) = std::fs::read_to_string(base.join("comfyui_version.py")) {
            for line in s.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("__version__") {
                    let v = rest.trim_start().trim_start_matches('=').trim();
                    let v = v.trim_matches(|c| c == '"' || c == '\'');
                    if !v.is_empty() {
                        return v.to_string();
                    }
                }
            }
        }
        if let Some(c) = git_head_short(&base) {
            return c;
        }
    }
    String::new()
}

/// stable-diffusion.cpp 版本：跑 sd-server / sd 的 `--version`
/// （和 llama.cpp 一样，版本走在 stderr 上，两边都要看），
/// 找不到可执行文件就退到 .git/HEAD。
pub fn sd_version(root: &str) -> String {
    let root = root.trim();
    if root.is_empty() {
        return String::new();
    }
    let root = std::path::Path::new(root);
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["sd-server.exe", "sd.exe"]
    } else {
        &["sd-server", "sd"]
    };
    for name in names {
        for base in [root.to_path_buf(), root.join("bin")] {
            let exe = base.join(name);
            if !exe.is_file() {
                continue;
            }
            let mut cmd = crate::proc::hidden(&exe);
            cmd.arg("--version");
            let (ok, txt) = run_cmd_timeout(cmd, std::time::Duration::from_secs(8), true);
            if ok {
                if let Some(v) = pick_version_line(&txt) {
                    return v;
                }
            }
        }
    }
    git_head_short(root).unwrap_or_default()
}

fn pick_version_line(text: &str) -> Option<String> {
    let mut first: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if first.is_none() {
            first = Some(truncate_utf8(t, 80));
        }
        let low = t.to_lowercase();
        if low.contains("version") || low.contains("build") {
            return Some(truncate_utf8(t, 80));
        }
    }
    first
}

/// 解析 macOS `ifconfig` 输出中的非回环、非 169.254 IPv4 地址。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_ifconfig_ipv4(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix("inet ") else {
            continue;
        };
        let Some(tok) = rest.split_whitespace().next() else {
            continue;
        };
        if let Ok(ip) = tok.parse::<std::net::Ipv4Addr>() {
            let oct = ip.octets();
            if oct[0] == 127 || (oct[0] == 169 && oct[1] == 254) {
                continue;
            }
            let ip_s = ip.to_string();
            if !out.contains(&ip_s) {
                out.push(ip_s);
            }
        }
    }
    out
}

/// 本机局域网 IPv4 地址（去掉回环和 169.254 自动地址）。
pub fn lan_ips() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        let raw = run_stdout("ifconfig", &[]);
        parse_ifconfig_ipv4(&raw)
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(target_os = "windows")]
        let raw = run_stdout(
            &crate::proc::sys_tool("powershell"),
            &[
                "-NoProfile",
                "-Command",
                "Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' } | ForEach-Object { $_.IPAddress }",
            ],
        );
        #[cfg(not(target_os = "windows"))]
        let raw = run_stdout("hostname", &["-I"]);
        let mut out: Vec<String> = Vec::new();
        for s in raw.split_whitespace() {
            if let Ok(ip) = s.parse::<std::net::Ipv4Addr>() {
                let oct = ip.octets();
                if oct[0] == 127 || (oct[0] == 169 && oct[1] == 254) {
                    continue;
                }
                let ip_s = ip.to_string();
                if !out.contains(&ip_s) {
                    out.push(ip_s);
                }
            }
        }
        out
    }
}

/// 让 Windows 防火墙放行一段端口（局域网共享用）。返回 `(是否成功, 提示文案)`。
pub fn open_firewall(port_range: &str) -> (bool, String) {
    #[cfg(target_os = "windows")]
    {
        // 先删同名旧规则，避免反复点击堆积多条重复的 ai-launcher-lan 规则
        let netsh = crate::proc::sys_tool("netsh");
        let mut del = crate::proc::hidden(&netsh);
        del.args([
            "advfirewall", "firewall", "delete", "rule", "name=ai-launcher-lan",
        ]);
        let _ = run_cmd_timeout(del, std::time::Duration::from_secs(10), true);

        let port = format!("localport={}", port_range);
        let mut cmd = crate::proc::hidden(&netsh);
        cmd.args([
            "advfirewall", "firewall", "add", "rule",
            "name=ai-launcher-lan", "dir=in", "action=allow",
            "protocol=TCP", &port, "profile=private,domain",
        ]);
        // 直接以退出码判定成败，避免中文 Windows GBK 编码「确定」按 UTF-8 解码成乱码导致恒报失败
        let (ok, out) = run_cmd_timeout(cmd, std::time::Duration::from_secs(15), true);
        if ok {
            (true, crate::tf!("已放行 TCP {}（规则名 ai-launcher-lan）", port_range))
        } else {
            (false, crate::tf!("放行防火墙失败（可能需要在管理员权限下运行）：{}", out.trim()))
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = port_range;
        (true, crate::i18n::t("macOS 请在「系统设置 → 网络 → 防火墙」中放行应用").to_string())
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = port_range;
        (true, crate::i18n::t("非 Windows 平台无需此操作，请自行检查 ufw/firewalld 规则").to_string())
    }
}

/// 一条环境检测结果：标签 / 值 / 是否正常（None = 纯信息，不判好坏）。
#[derive(Clone)]
pub struct EnvItem {
    pub label: String,
    pub value: String,
    pub ok: Option<bool>,
}

impl EnvItem {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn info(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: None }
    }
    fn good(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: Some(true) }
    }
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn warn(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: Some(false) }
    }
}

/// 只体检「跑大模型必需的硬件环境」：显卡 / CUDA / HIP(ROCm) / macOS Metal。
/// 会起子进程，必须在后台线程调用。
pub fn env_report(_cfg: &crate::config::Config) -> Vec<EnvItem> {
    let mut items: Vec<EnvItem> = Vec::new();

    #[cfg(target_os = "macos")]
    {
        let cpu = run_stdout_timeout(
            "sysctl",
            &["-n", "machdep.cpu.brand_string"],
            std::time::Duration::from_secs(3),
        );
        let cpu = cpu.trim();
        let cores = crate::script::physical_cores();
        if !cpu.is_empty() {
            items.push(EnvItem::good("CPU", format!("{} ({} cores)", cpu, cores)));
        }
        if let Some((used_mb, total_mb)) = macos_memory_mb() {
            items.push(EnvItem::good(
                crate::i18n::t("统一内存"),
                format!("{:.1} / {:.1} GB", used_mb as f64 / 1024.0, total_mb as f64 / 1024.0),
            ));
        }
        let sp = run_stdout_timeout(
            "system_profiler",
            &["SPDisplaysDataType"],
            std::time::Duration::from_secs(6),
        );
        let mut chip = String::new();
        let mut metal = String::new();
        for line in sp.lines() {
            let t = line.trim();
            if chip.is_empty() {
                if let Some(v) = t.strip_prefix("Chipset Model:") {
                    chip = v.trim().to_string();
                }
            }
            if metal.is_empty() {
                if let Some(v) = t.strip_prefix("Metal Support:").or_else(|| t.strip_prefix("Metal:")) {
                    metal = v.trim().to_string();
                }
            }
        }
        if !chip.is_empty() {
            let desc = if metal.is_empty() {
                chip
            } else {
                format!("{} / {}", chip, metal)
            };
            items.push(EnvItem::good("GPU / Metal", desc));
        } else {
            items.push(EnvItem::info("GPU / Metal", crate::i18n::t("未检测到")));
        }
        items
    }

    #[cfg(not(target_os = "macos"))]
    {
        // ── 显卡 ───────────────────────────────────────────────────
        let gpu = run_stdout(
            "nvidia-smi",
            &[
                "--query-gpu=name,memory.total,driver_version",
                "--format=csv,noheader,nounits",
            ],
        );
        let gpu = gpu.trim();
        let has_nv = !gpu.is_empty();
        if has_nv {
            let count = gpu.lines().count();
            let first = gpu.lines().next().unwrap_or("");
            let parts: Vec<&str> = first.split(',').map(|x| x.trim()).collect();
            if parts.len() >= 3 {
                let mb: f64 = parts[1].parse().unwrap_or(0.0);
                let vram_gb = format!("{:.1}", mb / 1024.0);
                let mut v = crate::tf!("{} / {} GB 显存 / 驱动 {}", parts[0], vram_gb, parts[2]);
                if count > 1 {
                    v.push_str(&crate::tf!("（共 {} 张）", count));
                }
                items.push(EnvItem::good(crate::i18n::t("显卡"), v));
            } else {
                items.push(EnvItem::good(crate::i18n::t("显卡"), first));
            }
        }

        // ── CUDA ───────────────────────────────────────────────────
        if has_nv {
            // nvidia-smi 头部那行写着驱动支持的最高 CUDA 版本
            let head = run_stdout("nvidia-smi", &[]);
            // 新驱动（621.x 起）把表头改叫 "CUDA UMD Version:"，老驱动是 "CUDA Version:"，两种都认
            let cuda = head
                .split("CUDA UMD Version:")
                .nth(1)
                .or_else(|| head.split("CUDA Version:").nth(1))
                .map(|r| r.split('|').next().unwrap_or("").trim().to_string())
                .unwrap_or_default();
            // nvcc 只有装了 CUDA Toolkit 才有；llama.cpp 用官方预编译版不需要它
            let nvcc = run_stdout("nvcc", &["--version"]);
            let nvcc_ver = nvcc
                .lines()
                .find(|l| l.to_lowercase().contains("release"))
                .and_then(|l| l.split("release").nth(1))
                .map(|r| r.split(',').next().unwrap_or("").trim().to_string())
                .unwrap_or_default();
            let mut val = if cuda.is_empty() {
                crate::i18n::t("驱动可用，但读不出支持的 CUDA 版本").to_string()
            } else {
                crate::tf!("驱动支持 CUDA {}", cuda)
            };
            if nvcc_ver.is_empty() {
                val.push_str(crate::i18n::t("；未装 nvcc（跑预编译 llama.cpp 不需要，自己编译才要）"));
            } else {
                val.push_str(&format!(" ; nvcc {}", nvcc_ver));
            }
            items.push(EnvItem::good("CUDA", val));
        } else {
            items.push(EnvItem::warn("CUDA", crate::i18n::t("没检测到 NVIDIA 驱动（nvidia-smi 不可用）")));
        }

        // ── HIP / ROCm（A 卡）───────────────────────────────────────
        if let Some(hip_ver) = detect_amd_hip_version() {
            items.push(EnvItem::good("HIP / ROCm", hip_ver));
        } else if cfg!(windows) && std::path::Path::new("C:/Program Files/AMD/ROCm").is_dir() {
            items.push(EnvItem::info(
                "HIP / ROCm",
                crate::i18n::t("找到 C:\\Program Files\\AMD\\ROCm（hipconfig 不在 PATH，重开终端试试）"),
            ));
        } else if has_nv {
            items.push(EnvItem::info("HIP / ROCm", crate::i18n::t("未检测到（N 卡走 CUDA，正常）")));
        } else {
            items.push(EnvItem::warn("HIP / ROCm", crate::i18n::t("未检测到，也没有 NVIDIA 显卡")));
        }

        items
    }
}

/// llama.cpp 自动下载的目标后端。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlamaDownloadBackend {
    NvidiaCuda13,
    NvidiaCuda12,
    AmdHip(String),
    Vulkan,
    Cpu,
}

/// 自动检测本机 AMD HIP / ROCm 版本（支持 `hipconfig`、`HIP_PATH`、Windows `C:\Program Files\AMD\ROCm`、
/// 系统目录 `amdhip64*.dll` 以及 Linux `/opt/rocm/.info/version`）。
pub fn detect_amd_hip_version() -> Option<String> {
    let hip = run_stdout("hipconfig", &["--version"]);
    let hip = hip.trim();
    if !hip.is_empty() {
        if let Some(line) = hip.lines().next() {
            return Some(truncate_utf8(line.trim(), 140));
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(hp) = std::env::var("HIP_PATH") {
            let hp = hp.trim();
            if !hp.is_empty() && std::path::Path::new(hp).is_dir() {
                let hc = std::path::Path::new(hp).join("bin").join("hipconfig.exe");
                if hc.is_file() {
                    let out = run_stdout(&hc.to_string_lossy(), &["--version"]);
                    if let Some(line) = out.trim().lines().next() {
                        if !line.is_empty() {
                            return Some(truncate_utf8(line.trim(), 140));
                        }
                    }
                }
                if let Some(name) = std::path::Path::new(hp).file_name().and_then(|n| n.to_str()) {
                    return Some(name.to_string());
                }
            }
        }
        let rocm_root = std::path::Path::new("C:/Program Files/AMD/ROCm");
        if rocm_root.is_dir() {
            if let Ok(rd) = std::fs::read_dir(rocm_root) {
                let mut vers: Vec<String> = rd
                    .flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| n.chars().next().is_some_and(|c| c.is_ascii_digit()))
                    .collect();
                vers.sort_by_key(|a| std::cmp::Reverse(version_sort_key(a)));
                if let Some(best) = vers.into_iter().next() {
                    let hc = rocm_root.join(&best).join("bin").join("hipconfig.exe");
                    if hc.is_file() {
                        let out = run_stdout(&hc.to_string_lossy(), &["--version"]);
                        if let Some(line) = out.trim().lines().next() {
                            if !line.is_empty() {
                                return Some(truncate_utf8(line.trim(), 140));
                            }
                        }
                    }
                    return Some(best);
                }
            }
        }
        // AMD Adrenalin 驱动或 HIP 运行时会在 System32 安装 amdhip64*.dll
        if let Ok(sys_root) = std::env::var("SystemRoot") {
            let sys32 = std::path::Path::new(&sys_root).join("System32");
            if let Ok(rd) = std::fs::read_dir(&sys32) {
                let mut dlls: Vec<String> = rd
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| {
                        let low = n.to_ascii_lowercase();
                        low.starts_with("amdhip64") && low.ends_with(".dll")
                    })
                    .collect();
                dlls.sort_by_key(|a| version_sort_key(a));
                if let Some(last) = dlls.pop() {
                    let low = last.to_ascii_lowercase();
                    let stem = low.strip_prefix("amdhip64").unwrap_or(&low);
                    let ver = stem
                        .trim_end_matches(".dll")
                        .trim_matches(|c: char| c == '_' || c == '-' || c == '.')
                        .to_string();
                    return Some(if ver.is_empty() { last } else { format!("HIP {} ({})", ver, last) });
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        for p in ["/opt/rocm/.info/version", "/opt/rocm/.info/version-hip"] {
            if let Ok(s) = std::fs::read_to_string(p) {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(truncate_utf8(t, 140));
                }
            }
        }
    }

    None
}

/// 根据本机显卡与驱动自动选择 llama.cpp 下载包后端：
/// NVIDIA -> CUDA 13/12；AMD + HIP -> HIP(Radeon)；其他独显/A 卡无 HIP -> Vulkan；无独显 -> CPU。
pub fn detect_llama_download_backend() -> LlamaDownloadBackend {
    // 1. NVIDIA CUDA（必须退出码为 0 且成功解析出 CUDA 版本行，防止错误信息误判为 CUDA 12）
    let (nv_ok, nv_head) = {
        let c = crate::proc::hidden("nvidia-smi");
        run_cmd_timeout(c, std::time::Duration::from_secs(10), false)
    };
    if nv_ok {
        if let Some(cuda_raw) = nv_head
            .split("CUDA UMD Version:")
            .nth(1)
            .or_else(|| nv_head.split("CUDA Version:").nth(1))
        {
            let cuda = cuda_raw.split('|').next().unwrap_or("").trim();
            let major = cuda
                .split('.')
                .next()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(12);
            return if major >= 13 {
                LlamaDownloadBackend::NvidiaCuda13
            } else {
                LlamaDownloadBackend::NvidiaCuda12
            };
        }
    }

    // 2. AMD HIP / ROCm
    if let Some(ver) = detect_amd_hip_version() {
        return LlamaDownloadBackend::AmdHip(ver);
    }

    // 3. 检测是否有 AMD / Intel / 其他独立显卡可走 Vulkan
    #[cfg(target_os = "windows")]
    {
        let gpus = run_stdout(
            &crate::proc::sys_tool("powershell"),
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name }",
            ],
        );
        for line in gpus.lines() {
            let low = line.trim().to_ascii_lowercase();
            if low.contains("amd") || low.contains("radeon") || low.contains("intel") || low.contains("arc") {
                return LlamaDownloadBackend::Vulkan;
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        for card in 0..8 {
            let p = format!("/sys/class/drm/card{}/device/vendor", card);
            if let Ok(v) = std::fs::read_to_string(&p) {
                let t = v.trim().to_ascii_lowercase();
                if t == "0x1002" || t == "0x8086" {
                    return LlamaDownloadBackend::Vulkan;
                }
            }
        }
    }

    LlamaDownloadBackend::Cpu
}

/// 系统是不是深色模式（进程内 OnceLock 缓存，避免重复起 reg/gsettings/kreadconfig）。
pub fn system_dark() -> bool {
    static DARK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DARK.get_or_init(system_dark_uncached)
}

fn system_dark_uncached() -> bool {
    #[cfg(target_os = "windows")]
    {
        let out = crate::proc::hidden(crate::proc::sys_tool("reg"))
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output();
        if let Ok(o) = out {
            let s = String::from_utf8_lossy(&o.stdout);
            if let Some(pos) = s.find("AppsUseLightTheme") {
                let tail = &s[pos..];
                if let Some(idx) = tail.find("0x") {
                    let v: String = tail[idx + 2..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
                    return u32::from_str_radix(&v, 16).map(|n| n == 0).unwrap_or(false);
                }
            }
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        // macOS 深色模式时 AppleInterfaceStyle 为 "Dark"；浅色模式该键不存在（返回非 0）
        if let Ok(o) = crate::proc::hidden("defaults")
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
        {
            if o.status.success() {
                return String::from_utf8_lossy(&o.stdout)
                    .to_ascii_lowercase()
                    .contains("dark");
            }
        }
        false
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        // KDE Plasma：kdeglobals 里的配色方案名一般以 Dark/BreezeDark 结尾
        for exe in ["kreadconfig6", "kreadconfig5"] {
            if let Ok(o) = crate::proc::hidden(exe)
                .args(["--file", "kdeglobals", "--group", "General", "--key", "ColorScheme"])
                .output()
            {
                if o.status.success() {
                    let s = String::from_utf8_lossy(&o.stdout).trim().to_lowercase();
                    if !s.is_empty() {
                        return s.contains("dark");
                    }
                }
            }
        }
        // GNOME / GTK：color-scheme 直接给 prefer-dark / default
        if let Ok(o) = crate::proc::hidden("gsettings")
            .args(["get", "org.gnome.desktop.interface", "color-scheme"])
            .output()
        {
            let s = String::from_utf8_lossy(&o.stdout).to_lowercase();
            if s.contains("dark") {
                return true;
            }
            if s.contains("default") || s.contains("light") {
                return false;
            }
        }
        // 认不出来就按深色（终端用户多半是深色主题）
        true
    }
}

#[cfg(test)]
mod strata_probe_tests {
    #[test]
    fn test_probe_strata() {
        let info = super::StrataInfo::probe_with_hint(None);
        println!("ROOT=[{}] VER=[{}] BIN=[{}]", info.root, info.version, info.bin);
    }

    #[test]
    fn test_json_escaped_quotes_and_noise() {
        let noisy = r#"prefix log line
{"tag_name": "v1.2.3-\"rc1\"", "nested": {"msg": "hello \"world\""}}"#;
        assert_eq!(
            super::extract_json_string(noisy, "tag_name").as_deref(),
            Some(r#"v1.2.3-"rc1""#)
        );
        assert_eq!(
            super::json_path_str(noisy, &["nested", "msg"]).as_deref(),
            Some(r#"hello "world""#)
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_run_stdout_timeout_kills_hung_command() {
        let t0 = std::time::Instant::now();
        let out = super::run_stdout_timeout(
            "sleep",
            &["5"],
            std::time::Duration::from_millis(120),
        );
        assert!(out.is_empty(), "超时命令应返回空字符串");
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(2),
            "应在超时后快速返回，实际 {:?}",
            t0.elapsed()
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_run_stdout_timeout_does_not_hang_on_grandchild() {
        let t0 = std::time::Instant::now();
        let out = super::run_stdout_timeout(
            "sh",
            &["-c", "sleep 5 & sleep 5"],
            std::time::Duration::from_millis(120),
        );
        assert!(out.is_empty(), "孙进程继承 stdout 时超时后也应立即返回空串");
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(2),
            "孙进程超时不应阻塞 reader.join()，实际 {:?}",
            t0.elapsed()
        );
    }

    #[test]
    fn test_proxy_rejects_injection_and_unicode_quotes() {
        let (ok1, _) = super::test_proxy("http://127.0.0.1:7890'; calc.exe");
        assert!(!ok1, "含空格和分号的恶意代理字符串必须被拒绝");
        let (ok2, _) = super::test_proxy("http://127.0.0.1:7890\u{2019}\nwhoami");
        assert!(!ok2, "含 Unicode 弯引号与换行的代理字符串必须被拒绝");
        let (ok3, _) = super::test_proxy("ftp://127.0.0.1:7890");
        assert!(!ok3, "非 http/https/socks5 协议必须被拒绝");
    }

    #[test]
    fn test_config_default_and_gpu_tf_format() {
        let cfg = crate::config::Config::default();
        assert!(cfg.comfy_pure);
        assert_eq!(cfg.lan_port_chat, "8090");
        assert_eq!(cfg.lan_port_draw, "8091");
        assert_eq!(cfg.log_retention_days, 3);

        let v = crate::tf!("{} / {} GB 显存 / 驱动 {}", "RTX 4090", "24.0", "560.94");
        assert!(v.contains("RTX 4090"));
        assert!(v.contains("24.0 GB"));
        assert!(v.contains("560.94"));
        assert!(!v.contains("{:.1}"));
    }
}
