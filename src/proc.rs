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

/// 检查字符串是否包含 Windows `cmd.exe` 批处理危险元字符或换行注入字符。
pub(crate) fn has_win_cmd_meta(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '&' | '|' | '^' | '%' | '!' | '<' | '>' | '"' | '\r' | '\n'))
}

/// 组装 Windows `cmd /c` 执行 `.cmd` / `.bat` 时的完整外层双引号参数串：
/// `cmd /c` 见到两个及以上双引号时会剥掉最外层首尾引号，因此把整条 `"batch" "arg1" ...`
/// 再套一层外层引号，确保含空格、逗号、分号、等号的批处理路径与参数都不会被拆坏。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn format_win_cmd_batch_arg<S: AsRef<str>>(batch: &str, args: &[S]) -> String {
    let quote = |s: &str| {
        let sanitized = s.replace(['\r', '\n'], " ");
        let escaped = sanitized.replace('"', "\"\"");
        if escaped.is_empty()
            || escaped.chars().any(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '&' | '|' | '^' | '<' | '>' | '(' | ')' | ',' | ';' | '=' | '%' | '!' | '"'
                    )
            })
        {
            format!("\"{}\"", escaped)
        } else {
            escaped
        }
    };
    let clean_batch = batch.replace(['\r', '\n'], "");
    let mut inner = format!("\"{}\"", clean_batch.replace('"', "\"\""));
    for a in args {
        inner.push(' ');
        inner.push_str(&quote(a.as_ref()));
    }
    format!("\"{}\"", inner)
}

/// 构造 Windows 上安全执行 `.cmd` / `.bat` 的无黑框 `Command`（通过 `raw_arg` 绕过 Rust 自动转义与 `cmd /c` 剥引号冲突）。
#[cfg(target_os = "windows")]
pub fn win_cmd_batch<S: AsRef<str>>(batch: &str, args: &[S]) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = hidden(sys_tool("cmd"));
    cmd.raw_arg("/c")
        .raw_arg(format_win_cmd_batch_arg(batch, args));
    cmd
}

/// 启动后台短生命周期子进程并在非 Windows 平台上起一个极轻回收线程 `wait()`，
/// 避免长期驻留的 GUI 进程在 Linux/macOS 上不断累积僵尸进程。
pub fn spawn_and_reap(cmd: &mut Command) -> std::io::Result<()> {
    let child = cmd.spawn()?;
    #[cfg(not(target_os = "windows"))]
    {
        let mut child = child;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    #[cfg(target_os = "windows")]
    {
        drop(child);
    }
    Ok(())
}

/// Windows 上把系统内置工具裸名解析为 `System32` 下的绝对路径，
/// 避免 GUI 进程在精简 PATH（缺少 System32）环境下静默找不到 `powershell`/`netstat`/`netsh`/`reg`/`rundll32`。
pub fn sys_tool(name: &str) -> String {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot")
            .ok()
            .map(|s| s.trim().trim_end_matches(['\\', '/']).to_string())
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

#[cfg(test)]
mod proc_tests {
    use super::format_win_cmd_batch_arg;

    #[test]
    fn test_format_win_cmd_batch_arg_double_wraps_spaced_paths() {
        let s = format_win_cmd_batch_arg(
            r"C:\Program Files\Strata\strata.cmd",
            &["launch", "--model-path", r"E:\My Models\Qwen4.gguf"],
        );
        assert!(s.starts_with("\"\"C:\\Program Files\\Strata\\strata.cmd\""));
        assert!(s.ends_with("\"E:\\My Models\\Qwen4.gguf\"\""));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_win_cmd_batch_executes_spaced_dir_and_spaced_arg() {
        let dir = std::env::temp_dir().join(format!("ai launcher space {}", std::process::id()));
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let bat = dir.join("my strata.cmd");
        std::fs::write(&bat, "@echo off\r\necho ARG=%~2\r\n").unwrap();
        let mut cmd = super::win_cmd_batch(&bat.to_string_lossy(), &["--model-path", r"E:\My Models\Q4.gguf"]);
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.status.success(), "cmd /c 应成功退出，stderr={}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains(r"ARG=E:\My Models\Q4.gguf"), "实际输出：{}", stdout);
    }
}
