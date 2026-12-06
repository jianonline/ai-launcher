//! 跨平台进程辅助：Windows 隐藏控制台窗口 + 固定 System32 系统工具路径（防 PATH 劫持）。

use std::process::Command;

/// 包装外部工具：Windows 下隐藏黑框（CREATE_NO_WINDOW）。
pub fn hidden(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 返回系统自带工具的安全路径（防被脚本目录 / PATH 里的同名程序劫持）。
///
/// Windows 上优先拼 `%SystemRoot%\System32\<name>.exe`；非 Windows 保持原名走系统 PATH。
pub fn sys_tool(name: &str) -> std::ffi::OsString {
    #[cfg(target_os = "windows")]
    {
        if let Ok(root) = std::env::var("SystemRoot") {
            let candidate = std::path::PathBuf::from(root)
                .join("System32")
                .join(format!("{name}.exe"));
            if candidate.exists() {
                return candidate.into_os_string();
            }
        }
    }
    std::ffi::OsString::from(name)
}
