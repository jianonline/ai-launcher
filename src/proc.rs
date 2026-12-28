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

/// 检查字符串是否包含 Windows `cmd.exe` 批处理危险元字符、换行注入或 NUL 字符。
pub(crate) fn has_win_cmd_meta(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '&' | '|' | '^' | '%' | '!' | '<' | '>' | '"' | '\r' | '\n' | '\0'
        )
    })
}

/// 组装 Windows `cmd /c` 执行 `.cmd` / `.bat` 时的完整外层双引号参数串：
/// `cmd /c` 见到两个及以上双引号时会剥掉最外层首尾引号，因此把整条 `"batch" "arg1" ...`
/// 再套一层外层引号，确保含空格、逗号、分号、等号的批处理路径与参数都不会被拆坏；
/// 同时对带引号参数的末尾反斜杠进行成对转义，避免转发 `%*` 给原生程序时 `\"` 吃掉闭合引号。
///
/// 安全约束：`cmd.exe` 在双引号内依然会展开 `%VAR%`（以及未禁用延迟展开时的 `!VAR!`），
/// 且 `/c` 命令行上无法可靠转义 `%`（实测 `%%` 会折叠为 `%` 后再展开）。因此这里把
/// `%` / `!` / 控制字符统一清理为空格，作为调用方 `has_win_cmd_meta` 校验之外的最后一道防线。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn format_win_cmd_batch_arg<S: AsRef<str>>(batch: &str, args: &[S]) -> String {
    let quote = |s: &str| {
        let sanitized = s.replace(['\r', '\n', '\0', '%', '!'], " ");
        let escaped = sanitized.replace('"', "\"\"");
        if escaped.is_empty()
            || escaped.chars().any(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '&' | '|' | '^' | '<' | '>' | '(' | ')' | ',' | ';' | '=' | '"'
                    )
            })
        {
            let trailing_bs = escaped.chars().rev().take_while(|&c| c == '\\').count();
            if trailing_bs > 0 {
                format!("\"{}{}\"", escaped, "\\".repeat(trailing_bs))
            } else {
                format!("\"{}\"", escaped)
            }
        } else {
            escaped
        }
    };
    let clean_batch = batch.replace(['\r', '\n', '\0', '%', '!'], " ");
    let clean_batch = clean_batch.trim();
    let mut inner = format!("\"{}\"", clean_batch.replace('"', "\"\""));
    for a in args {
        inner.push(' ');
        inner.push_str(&quote(a.as_ref()));
    }
    format!("\"{}\"", inner)
}

/// 构造 Windows 上安全执行 `.cmd` / `.bat` 的无黑框 `Command`（通过 `raw_arg` 绕过 Rust 自动转义与 `cmd /c` 剥引号冲突）。
/// `/d` 禁用 AutoRun，`/v:off` 禁用延迟展开，防止 `!VAR!` 注入。
#[cfg(target_os = "windows")]
pub fn win_cmd_batch<S: AsRef<str>>(batch: &str, args: &[S]) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = hidden(sys_tool("cmd"));
    cmd.raw_arg("/d")
        .raw_arg("/v:off")
        .raw_arg("/c")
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
        // 使用 Builder::spawn 避免极端情况下 OS 线程耗尽时直接 panic 崩溃 GUI
        let _ = std::thread::Builder::new()
            .name("reap-child".to_string())
            .spawn(move || {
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
    let name = name.trim();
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
    use super::{format_win_cmd_batch_arg, has_win_cmd_meta};

    #[test]
    fn test_format_win_cmd_batch_arg_double_wraps_spaced_paths() {
        let s = format_win_cmd_batch_arg(
            r"C:\Program Files\Strata\strata.cmd",
            &["launch", "--model-path", r"E:\My Models\Qwen4.gguf"],
        );
        assert!(s.starts_with("\"\"C:\\Program Files\\Strata\\strata.cmd\""));
        assert!(s.ends_with("\"E:\\My Models\\Qwen4.gguf\"\""));
    }

    #[test]
    fn test_format_win_cmd_batch_arg_escapes_trailing_backslash_and_meta_rejects_nul() {
        let s = format_win_cmd_batch_arg(
            "C:\\Program Files\\Strata\\strata\0.cmd",
            &["--dir", r"E:\My Models\"],
        );
        assert!(!s.contains('\0'), "批处理路径与参数都不应残留 NUL 字符，实际: {s}");
        assert!(
            s.ends_with("\"E:\\My Models\\\\\"\""),
            "带引号参数的末尾反斜杠应成对转义，实际: {s}"
        );
        assert!(has_win_cmd_meta("foo\0bar"));
        assert!(!has_win_cmd_meta(r"E:\My Models\Qwen4.gguf"));
    }

    #[test]
    fn test_format_win_cmd_batch_arg_neutralizes_percent_and_bang() {
        let s = format_win_cmd_batch_arg(
            r"C:\Program Files\Strata\strata.cmd",
            &["--api-key", "sk-%MYVAR%-!MYVAR!", "100%"],
        );
        assert!(!s.contains('%'), "cmd /c 无法安全传递字面 %，实际: {s}");
        assert!(!s.contains('!'), "cmd /c 可能展开 !VAR!，实际: {s}");
        assert!(s.contains("sk- MYVAR - MYVAR "), "实际: {s}");
        assert!(s.contains("100 "), "实际: {s}");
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

    #[cfg(target_os = "windows")]
    #[test]
    fn test_win_cmd_batch_does_not_expand_env_in_args() {
        let dir = std::env::temp_dir().join(format!("ai launcher meta {}", std::process::id()));
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let bat = dir.join("meta test.cmd");
        std::fs::write(&bat, "@echo off\r\necho ARG=%~1\r\n").unwrap();
        let mut cmd = super::win_cmd_batch(&bat.to_string_lossy(), &["a%PATH%b!PATH!"]);
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
        assert!(!stdout.contains("C:\\"), "环境变量不应被展开：{}", stdout);
        assert!(stdout.contains("a PATH b PATH "), "实际输出：{}", stdout);
    }
}
