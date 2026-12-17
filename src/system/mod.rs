//! 系统状态探测：显存、温度、GPU 利用率、进程列表。
//! 跨平台：Linux 优先 AMD ROCm sysfs 并回退 NVIDIA nvidia-smi，Windows 读 nvidia-smi / 性能计数器，macOS 读 IOAccelerator / vm_stat。


/// 扩展硬件监测指标（GPU 型号/功耗/风扇/频率/PCIe + CPU/系统内存），供「监测」页使用。
#[derive(Clone, Default)]
pub struct HardwareExtra {
    pub gpu_name: String,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub fan_pct: Option<u32>,
    pub clock_mhz: Option<u32>,
    pub pcie_gen: Option<u32>,
    pub pcie_width: Option<u32>,
    pub cpu_pct: Option<f32>,
    pub cpu_info: String,
    pub ram_used_gb: Option<f32>,
    pub ram_total_gb: Option<f32>,
}

#[derive(Clone)]
pub struct SystemStatus {
    pub vram: String,
    pub temp: String,
    pub util: String,
    pub ext: HardwareExtra,
}

impl Default for SystemStatus {
    fn default() -> Self {
        Self {
            vram: "-".to_string(),
            temp: "-".to_string(),
            util: "-".to_string(),
            ext: HardwareExtra::default(),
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
        {
            probe_linux_gpu()
        }
    }
}

/// 运行一个命令并返回 stdout 字符串。
/// 跑 strata 命令。Windows 上 CLI 是 .cmd，必须交给 cmd /c，否则直接 spawn 会报错。
pub(super) fn run_strata_cmd_checked(bin: &str, args: &[&str]) -> (bool, String) {
    #[cfg(target_os = "windows")]
    {
        let low = bin.to_ascii_lowercase();
        if low.ends_with(".cmd") || low.ends_with(".bat") {
            // 拒绝含 cmd 元字符的路径/参数，防范 cmd /c 重解析拆分命令
            if crate::proc::has_win_cmd_meta(bin)
                || args.iter().any(|a| crate::proc::has_win_cmd_meta(a))
            {
                return (false, String::new());
            }
            let c = crate::proc::win_cmd_batch(bin, args);
            return run_cmd_timeout(c, std::time::Duration::from_secs(15), false);
        }
    }
    run_stdout_checked(bin, args)
}

pub(super) fn run_strata_cmd(bin: &str, args: &[&str]) -> String {
    run_strata_cmd_checked(bin, args).1
}

/// 执行外部命令并在超时（默认 15 秒）后强制终止，返回 `(退出码为 0, stdout)`。
pub(super) fn run_stdout_checked(cmd: &str, args: &[&str]) -> (bool, String) {
    run_stdout_timeout_checked(cmd, args, std::time::Duration::from_secs(15))
}

/// 执行外部命令并在超时（默认 15 秒）后强制终止，防止子进程挂死导致后台探活线程永久卡住。
pub(super) fn run_stdout(cmd: &str, args: &[&str]) -> String {
    run_stdout_checked(cmd, args).1
}

pub(super) fn run_stdout_timeout_checked(
    cmd: &str,
    args: &[&str],
    timeout: std::time::Duration,
) -> (bool, String) {
    let mut c = crate::proc::hidden(cmd);
    c.args(args);
    run_cmd_timeout(c, timeout, false)
}

pub(super) fn run_stdout_timeout(cmd: &str, args: &[&str], timeout: std::time::Duration) -> String {
    run_stdout_timeout_checked(cmd, args, timeout).1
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
        // run_cmd_timeout_stdin 在 Unix 上已设 process_group(0)，直接向整个进程组发 SIGKILL 整树清理，
        // 避免孙进程继承 stdout/stderr 管道句柄导致读线程永久挂起。
        if pid > 1 {
            let _ = crate::proc::hidden("kill")
                .args(["-KILL", "--", &format!("-{}", pid)])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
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
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let Ok(mut child) = cmd.spawn() else {
        return (false, String::new());
    };
    // 先起 stdout/stderr 读线程再写 stdin，避免子进程边读 stdin 边写 stdout 时管道互锁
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
    if let Some(data) = stdin_bytes {
        if let Some(mut sin) = child.stdin.take() {
            let _ = sin.write_all(data);
        }
    }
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
        // 进程树已整组强杀，回收读线程并保留已读到的部分输出（调用方靠 ok=false 判定超时）
        let mut partial = read_all(out_rx).unwrap_or_default();
        if let Some(err_txt) = read_all(err_rx) {
            if !err_txt.is_empty() {
                if !partial.is_empty() && !partial.ends_with('\n') {
                    partial.push('\n');
                }
                partial.push_str(&err_txt);
            }
        }
        return (false, partial);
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

mod env;
mod proc_gpu;
mod strata;
mod update_net;
#[cfg(test)]
mod tests;

pub use env::*;
pub use proc_gpu::*;
pub use strata::*;
pub use update_net::*;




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
                    let after_ident = rest.trim_start();
                    // 兼容 `__version__ = "0.3.20"` 与带类型注解的 `__version__: str = "0.3.20"`
                    let rhs_opt = if let Some(r) = after_ident.strip_prefix('=') {
                        Some(r)
                    } else if let Some(ann) = after_ident.strip_prefix(':') {
                        ann.split_once('=').map(|(_, r)| r)
                    } else {
                        None
                    };
                    let Some(rhs) = rhs_opt else {
                        continue;
                    };
                    let rhs = rhs.trim();
                    let v = if let Some(q) = rhs.chars().next().filter(|&c| c == '"' || c == '\'') {
                        rhs[1..].split(q).next().unwrap_or("").trim()
                    } else {
                        rhs.split('#').next().unwrap_or("").trim()
                    };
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
