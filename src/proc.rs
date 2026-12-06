//! 跨平台进程调用辅助。
//!
//! GUI 程序在 Windows 上以 `windows_subsystem = "windows"` 运行时没有控制台，
//! `Command::new(...)` 拉起 cmd / powershell / netstat 这类控制台程序会闪一个黑框；
//! 界面每次刷新都会探测进程状态，闪窗会非常明显。
//! 统一用 [`hidden`] 构造 `Command`，Windows 上带 `CREATE_NO_WINDOW`。

use std::process::Command;

/// Windows: CREATE_NO_WINDOW
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 构造一个不会弹出控制台窗口的 `Command`（其他平台等价于 `Command::new`）。
pub fn hidden<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Windows 上把系统内置工具裸名解析为 `System32` 下的绝对路径，
/// 避免 GUI 进程在精简 PATH（缺少 System32）环境下静默找不到 `powershell`/`netstat`/`netsh`/`reg`/`rundll32`。
pub fn sys_tool(name: &str) -> String {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "C:\\Windows".to_string());
        if name.eq_ignore_ascii_case("powershell") || name.eq_ignore_ascii_case("powershell.exe") {
            format!("{}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", root)
        } else if name.to_ascii_lowercase().ends_with(".exe") {
            format!("{}\\System32\\{}", root, name)
        } else {
            format!("{}\\System32\\{}.exe", root, name)
        }
    } else {
        name.to_string()
    }
}

/// RAII 守卫：后台线程退出或发生 panic 时自动把 `Arc<AtomicBool>` 复位为 `false`，
/// 避免异常中断后 UI 按钮或后台探活被永久锁死。
pub struct BusyGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl BusyGuard {
    pub fn new(flag: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Self {
        Self(flag)
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// 针对全局静态 `AtomicBool` 的 RAII 守卫。
pub struct StaticBusyGuard(&'static std::sync::atomic::AtomicBool);

impl StaticBusyGuard {
    pub fn new(flag: &'static std::sync::atomic::AtomicBool) -> Self {
        Self(flag)
    }
}

impl Drop for StaticBusyGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}
