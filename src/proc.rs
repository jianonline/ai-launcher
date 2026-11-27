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
