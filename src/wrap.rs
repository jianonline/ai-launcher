//! `--wrap` 模式：把引擎进程包一层，把原始日志翻译成中文进度 + 实时速度。
//!
//! 这份能力原来由 `scripts/llama/速度显示.py`（311 行 Python）提供，bat 里靠
//! `py -3 速度显示.py <命令行>` 调它 —— 一旦那个 .py 没跟着同步，脚本就整个起不来
//! （`[x] 找不到 速度显示.py` + `exit /b 1`）。现在内建进 exe：
//!
//! ```text
//! ai-launcher.exe --wrap "D:\...\llama-server.exe" -m model.gguf ...
//! ```
//!
//! 依据命令行判断引擎类型（`server.py` / `--engine strata` → PolyStrata，否则 llama.cpp），
//! 逐行解析两家的日志，输出「正在加载模型…」「✅ 服务就绪」「📤 输出完成：152 token，
//! 速度 58.5 tok/s」这类中文提示，未识别的行原样缩进透传。
//!
//! 关闭方式：Ctrl+C 或关窗口。控制台会把 Ctrl+C 广播给同一控制台的子进程，
//! 引擎会自己退出，不会留下孤儿。

use regex::Regex;
use std::io::{BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// ============================ 控制台接回 ============================

#[cfg(windows)]
struct ConsoleGuard(Option<u32>);

#[cfg(windows)]
impl Drop for ConsoleGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.0 {
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleOutputCP(prev);
            }
        }
    }
}

/// release 版是 `windows_subsystem = "windows"`，自己不带控制台。
/// 被 bat 调用时先用 `AttachConsole` 挂回父控制台，再把 stdio 指向 `CONOUT$`，
/// 否则所有输出都会丢掉。必须在任何输出之前调用，并在退出时通过 RAII 恢复原代码页。
#[cfg(windows)]
fn attach_console() -> ConsoleGuard {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetConsoleOutputCP, GetStdHandle, SetConsoleOutputCP, SetStdHandle,
        ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    unsafe {
        // 关键：父进程（启动器 / cmd 重定向）已经给了 stdout 时绝对不能接管。
        // 一接管，llama-server 的全部输出就跳到控制台去了，日志页里什么都看不到，
        // 而且 CONOUT$ 的代码页切换还会把紧挨着的 bat 行解析带偏。
        let cur = GetStdHandle(STD_OUTPUT_HANDLE);
        let have_out = !cur.is_null() && cur != INVALID_HANDLE_VALUE;
        if have_out {
            return ConsoleGuard(None);
        }

        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return ConsoleGuard(None);
        }
        let prev_cp = GetConsoleOutputCP();
        // 中文进度在 cmd 的默认 936 代码页里会变乱码，统一切到 UTF-8。
        SetConsoleOutputCP(65001);

        let open = |name: &str| -> windows_sys::Win32::Foundation::HANDLE {
            let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            CreateFileW(
                w.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };

        let out = open("CONOUT$");
        if out != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_OUTPUT_HANDLE, out);
            SetStdHandle(STD_ERROR_HANDLE, out);
        }
        let input = open("CONIN$");
        if input != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_INPUT_HANDLE, input);
        }
        ConsoleGuard(if prev_cp != 0 && prev_cp != 65001 { Some(prev_cp) } else { None })
    }
}

/// 本地时间 `HH:MM:SS`（不引 chrono，直接问系统）。
#[cfg(windows)]
fn ts() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
}

#[cfg(not(windows))]
fn ts() -> String {
    use std::ffi::{c_char, c_int, c_long};
    #[repr(C)]
    struct Tm {
        tm_sec: c_int,
        tm_min: c_int,
        tm_hour: c_int,
        tm_mday: c_int,
        tm_mon: c_int,
        tm_year: c_int,
        tm_wday: c_int,
        tm_yday: c_int,
        tm_isdst: c_int,
        tm_gmtoff: c_long,
        tm_zone: *const c_char,
    }
    extern "C" {
        fn localtime_r(timep: *const c_long, result: *mut Tm) -> *mut Tm;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let t = secs as c_long;
    let mut tm: Tm = unsafe { std::mem::zeroed() };
    let ptr = unsafe { localtime_r(&t, &mut tm) };
    if !ptr.is_null() {
        return format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec);
    }
    let rem = secs % 86_400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    format!("{:02}:{:02}:{:02}", hh, mm, ss)
}

fn write_stdout_line(s: &str) -> bool {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", s).is_ok()
}

fn say(msg: &str) {
    let _ = write_stdout_line(&format!("{}    {}", ts(), msg));
}

// ============================ 日志规则 ============================

struct Rules {
    // llama.cpp
    loading: Regex,
    loaded: Regex,
    listen: Regex,
    task_new: Regex,
    prompt_ok: Regex,
    eval_ok: Regex,
    progress: Regex,
    draft: Regex,
    release: Regex,
    cancel: Regex,
    err: Regex,
    ctxwarn: Regex,
    // PolyStrata
    st_start: Regex,
    st_weights: Regex,
    st_tensors: Regex,
    st_experts: Regex,
    st_cachef: Regex,
    st_almost: Regex,
    st_hybrid: Regex,
    st_ctx: Regex,
    st_warm: Regex,
    st_model: Regex,
    st_ready: Regex,
    st_req: Regex,
    st_idle: Regex,
}

fn rules() -> &'static Rules {
    // 全部为静态字面量正则：`Regex::new(..).unwrap()` 只有在模式是编译期常量时才安全，
    // 写错属开发期错误，由 tests::rules_table_compiles_and_key_patterns_hit 在 CI 提前暴露。
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| Rules {
        loading: Regex::new(r"(?i)loading model").unwrap(),
        loaded: Regex::new(r"model loaded|llama_model_loader: loaded|load: model size").unwrap(),
        listen: Regex::new(r"(?i)listening on|server is listening|starting the main loop").unwrap(),
        task_new: Regex::new(r"launch_slot_?: id\s+(\d+) \| task\s+(\d+) \| processing task").unwrap(),
        prompt_ok: Regex::new(
            r"prompt eval time\s*=\s*([\d.]+)\s*ms\s*/\s*([\d.]+)\s*tokens?\s*\(\s*([\d.]+)\s*ms per token,\s*([\d.]+)\s*tokens per second\)",
        )
        .unwrap(),
        // Python 版用了 `(?<!prompt )` 反向前瞻，Rust regex 不支持；
        // 改成先匹配宽泛形式，再在外面判断这行是不是 prompt eval。
        eval_ok: Regex::new(
            r"eval time\s*=\s*([\d.]+)\s*ms\s*/\s*([\d.]+)\s*(?:runs|tokens?)\s*\(\s*([\d.]+)\s*ms per (?:run|token),\s*([\d.]+)\s*tokens per second\)",
        )
        .unwrap(),
        progress: Regex::new(r"print_timing: id\s+(\d+) \| task\s+(\d+) \| n_gen\s*=\s*(\d+), tg\s*=\s*([\d.]+) t/s").unwrap(),
        draft: Regex::new(r"draft acceptance\s*=\s*([\d.]+) \(\s*(\d+) accepted /\s*(\d+) generated\)").unwrap(),
        release: Regex::new(r"slot\s+release: id\s+(\d+) \| task\s+(\d+) \| stop processing: n_tokens\s*=\s*(\d+)").unwrap(),
        cancel: Regex::new(r"stop: cancel task, id_task\s*=\s*(\d+)").unwrap(),
        err: Regex::new(r"^\s*[\d.]+\s+E\s+").unwrap(),
        ctxwarn: Regex::new(r"(?i)n_ctx.*(exceed|too (?:large|big))|context (?:shift|full)").unwrap(),

        st_start: Regex::new(r"\[strata\] starting the engine").unwrap(),
        st_weights: Regex::new(r"\[strata\] reading the model|\[strata\] weights").unwrap(),
        st_tensors: Regex::new(r"(\d+) tensors \(layout checked\).*?([\d.]+) GiB on the GPU").unwrap(),
        st_experts: Regex::new(r"\[strata\] experts loaded: (.+)$").unwrap(),
        st_cachef: Regex::new(r"\[strata\] filling the GPU.s expert cache").unwrap(),
        st_almost: Regex::new(r"\[strata\] almost ready").unwrap(),
        st_hybrid: Regex::new(r"hybrid experts: (\d+) of (\d+) per layer in VRAM \(([\d.]+) GiB\)").unwrap(),
        st_ctx: Regex::new(r"context (\d+) cells.*?, ([\d.]+) GiB of VRAM free").unwrap(),
        st_warm: Regex::new(r"warmed up in ([\d.]+) s").unwrap(),
        st_model: Regex::new(r"\[strata\] the model is now (\S+) \(context (\d+) tokens\)").unwrap(),
        st_ready: Regex::new(r"^\s*ready:\s*(https?://\S+)").unwrap(),
        st_req: Regex::new(
            r"\[strata\] request prompt (\d+) cached (\d+) output (\d+) prompt_read ([\d.]+) ms total ([\d.]+) ms prefill (\S+) tok/s decode (\S+) tok/s(?:, drafts accepted (\d+) of (\d+))?",
        )
        .unwrap(),
        st_idle: Regex::new(r"\[strata\] the engine has said nothing for (\d+) s").unwrap(),
    })
}

fn num(x: &str) -> Option<f64> {
    x.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

/// `Some(v)` 就把数字格式化成一位小数，`None` 就原样回退成字符串。
fn tps(raw: &str) -> String {
    match num(raw) {
        Some(v) => format!("{:.1} tok/s", v),
        None => raw.to_string(),
    }
}

// ============================ 状态 ============================

struct State {
    task: Option<u32>,
    last_progress: Instant,
    first_token_seen: bool,
    t0: Instant,
    last_line: Instant,
    ready: bool,
    req_n: u32,
}

impl State {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            task: None,
            last_progress: now,
            first_token_seen: false,
            t0: now,
            last_line: now,
            ready: false,
            req_n: 0,
        }
    }
}

// ============================ 入口 ============================

/// `main()` 最开头调用：命中 `--wrap` 就接管整个进程，返回退出码；
/// 否则返回 `None` 让 GUI 照常起来。
#[cfg(windows)]
struct JobGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl JobGuard {
    /// 主动终止 Job 内所有残留子/孙进程（在 join 管道读线程前调用，避免孙进程持有管道句柄导致死锁）。
    fn terminate(&self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for JobGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

/// Windows 下把子进程放进 `KILL_ON_JOB_CLOSE` 的 Job Object：包装器无论因 Ctrl+C、关窗或崩溃退出，系统都会自动回收整个子进程树。
#[cfg(windows)]
fn bind_kill_on_close_job(child: &std::process::Child) -> Option<JobGuard> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 || AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) == 0 {
            CloseHandle(job);
            return None;
        }
        Some(JobGuard(job))
    }
}

fn join_pump_threads_bounded(
    handles: Vec<std::thread::JoinHandle<()>>,
    timeout: Duration,
) -> Vec<std::thread::JoinHandle<()>> {
    let deadline = Instant::now() + timeout;
    while handles.iter().any(|h| !h.is_finished()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut unfinished = Vec::new();
    for handle in handles {
        if handle.is_finished() {
            let _ = handle.join();
        } else {
            unfinished.push(handle);
        }
    }
    unfinished
}

pub fn maybe_run() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("--wrap") {
        return None;
    }

    #[cfg(windows)]
    let _console_guard = attach_console();

    let cmd = &args[1..];
    if cmd.is_empty() {
        let _ = write_stdout_line("用法: ai-launcher.exe --wrap <要启动的命令...>");
        let _ = write_stdout_line("  例如: ai-launcher.exe --wrap \"D:\\llama\\llama-server.exe\" -m model.gguf -c 16384");
        return Some(2);
    }

    Some(run_wrapped(cmd))
}

fn run_wrapped(cmd: &[String]) -> i32 {
    let joined = cmd.join(" ").to_lowercase();
    let cmd0_name = std::path::Path::new(&cmd[0])
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let poly = joined.contains("server.py")
        || joined.contains("serve.server")
        || joined.contains("--engine strata")
        || joined.contains("--engine=strata")
        || cmd0_name.contains("strata");

    let title = if poly {
        "PolyStrata（strata 引擎）"
    } else {
        "llama.cpp（llama-server）"
    };

    let _ = write_stdout_line("");
    let _ = write_stdout_line("  ========================================================");
    let _ = write_stdout_line(&format!("   速度显示已启动 —— 引擎：{}", title));
    let _ = write_stdout_line("   加载通常 10-60 秒，看到「✅ 服务就绪」再提问");
    let _ = write_stdout_line("  ========================================================");
    let _ = write_stdout_line("");

    #[cfg(windows)]
    let mut command = {
        let low0 = cmd[0].to_ascii_lowercase();
        if low0.ends_with(".cmd") || low0.ends_with(".bat") {
            if crate::proc::has_win_cmd_meta(&cmd[0])
                || cmd[1..].iter().any(|a| crate::proc::has_win_cmd_meta(a))
            {
                say("❌ 引擎路径或启动参数包含 cmd 特殊字符，已拒绝通过 .cmd/.bat 启动");
                return 2;
            }
            crate::proc::win_cmd_batch(&cmd[0], &cmd[1..])
        } else {
            let mut c = Command::new(&cmd[0]);
            c.args(&cmd[1..]);
            c
        }
    };
    #[cfg(not(windows))]
    let mut command = {
        use std::os::unix::process::CommandExt;
        let mut c = Command::new(&cmd[0]);
        c.args(&cmd[1..]);
        // 独立进程组，子进程退出时可整组收掉残留孙进程，防止继承 stdout/stderr 管道导致读线程永不 EOF
        c.process_group(0);
        c
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 引擎自己绝不能再弹一个控制台：父进程（启动器）是用 CREATE_NO_WINDOW 起的 cmd，
    // 这里不给子进程同样的标记，Windows 就会给它单开一个黑框——里面还是空的。
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            say(&format!("❌ 启动失败：{}（命令：{}）", e, cmd[0]));
            return 1;
        }
    };
    #[cfg(windows)]
    let _job_guard = bind_kill_on_close_job(&child);

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let state = Arc::new(Mutex::new(State::new()));

    // llama.cpp 的日志全走 stderr，strata 走 stdout —— 两边都收，统一进同一个解析器。
    let mut handles = Vec::new();
    if let Some(out) = stdout {
        let st = state.clone();
        handles.push(std::thread::spawn(move || pump(BufReader::new(out), st, poly)));
    }
    if let Some(err) = stderr {
        let st = state.clone();
        handles.push(std::thread::spawn(move || pump(BufReader::new(err), st, poly)));
    }

    // 心跳：引擎长时间没日志时提示一次，免得看着像死机。
    // Unix 下注册 SIGINT/SIGTERM 标志，确保 --wrap 被终止时能同步清理独立进程组内的子引擎，不留孤儿。
    #[cfg(unix)]
    let stop_flag = {
        use std::sync::atomic::{AtomicBool, Ordering};
        static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
        extern "C" fn handle_stop(_sig: std::ffi::c_int) {
            STOP_REQUESTED.store(true, Ordering::Relaxed);
        }
        extern "C" {
            fn signal(sig: std::ffi::c_int, handler: extern "C" fn(std::ffi::c_int)) -> usize;
        }
        STOP_REQUESTED.store(false, Ordering::SeqCst);
        unsafe {
            signal(2 /* SIGINT */, handle_stop);
            signal(15 /* SIGTERM */, handle_stop);
        }
        &STOP_REQUESTED
    };

    let mut ticks: u32 = 0;
    loop {
        std::thread::sleep(Duration::from_millis(200));
        #[cfg(unix)]
        if stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        if child.try_wait().ok().flatten().is_some() {
            break;
        }
        ticks = ticks.wrapping_add(1);
        if !ticks.is_multiple_of(5) {
            continue;
        }
        let maybe_hint = {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            let idle = s.last_line.elapsed().as_secs();
            if s.ready && idle >= 15 {
                let hit = if poly {
                    idle >= 30
                } else {
                    // llama 空闲时不打扰，只有正在生成才提示
                    s.task.is_some()
                };
                if hit {
                    s.last_line = Instant::now();
                    Some(idle)
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(idle) = maybe_hint {
            if poly {
                say(&format!("⏳ {} 秒没有新日志（空闲或正在生成，引擎没死）", idle));
            } else {
                say(&format!(
                    "⏳ {} 秒没有新日志……引擎还活着（生成中），速度请等这次请求结束",
                    idle
                ));
            }
        }
    }

    // 子进程已退出：在 join 读线程前先终止进程树内可能残留的孙进程，
    // 防止孙进程继承 stdout/stderr 管道句柄导致 read() 永不 EOF 而永久挂起。
    #[cfg(windows)]
    {
        if let Some(ref jg) = _job_guard {
            jg.terminate();
        }
        drop(_job_guard);
    }
    #[cfg(unix)]
    {
        let pgid = child.id();
        if pgid > 1 {
            let target = format!("-{}", pgid);
            let _ = crate::proc::hidden("kill")
                .args(["-TERM", "--", &target])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let mut alive = false;
            for _ in 0..12 {
                // 先回收已退出的直系子进程，避免僵尸进程让 `kill -0 -- -pgid` 持续返回成功而空等并误发 SIGKILL
                let _ = child.try_wait();
                let st = crate::proc::hidden("kill")
                    .args(["-0", "--", &target])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                if !st.map(|s| s.success()).unwrap_or(false) {
                    alive = false;
                    break;
                }
                alive = true;
                std::thread::sleep(Duration::from_millis(100));
            }
            if alive {
                let _ = crate::proc::hidden("kill")
                    .args(["-KILL", "--", &target])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }

    // Job 绑定失败或 Unix 脱离进程组的孙进程仍持有管道时，限时等待并丢弃未结束的 JoinHandle，绝不让 --wrap 永久挂起。
    drop(join_pump_threads_bounded(handles, Duration::from_secs(2)));

    let code = match child.wait() {
        Ok(st) => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                st.code().unwrap_or_else(|| {
                    st.signal()
                        .map(|s| 128 + s)
                        .unwrap_or(if st.success() { 0 } else { 1 })
                })
            }
            #[cfg(not(unix))]
            {
                st.code().unwrap_or(if st.success() { 0 } else { 1 })
            }
        }
        Err(_) => 1,
    };
    say(&format!("ℹ 引擎已退出（退出码 {}）", code));
    code
}

fn pump<R: std::io::Read>(mut reader: BufReader<R>, state: Arc<Mutex<State>>, poly: bool) {
    const MAX_LINE_BYTES: usize = 64 * 1024;
    let mut buf = [0u8; 4096];
    let mut raw = Vec::with_capacity(512);

    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for &b in &buf[..n] {
            if b == b'\n' || b == b'\r' {
                if !raw.is_empty() {
                    process_line(&raw, &state, poly);
                    raw.clear();
                }
            } else if raw.len() < MAX_LINE_BYTES {
                raw.push(b);
            }
        }
    }
    if !raw.is_empty() {
        process_line(&raw, &state, poly);
    }
}

/// 剥离终端 ANSI 转义序列（如颜色码 `\x1b[32m`），避免锚定正则匹配失败或污染日志输出。
pub(crate) fn strip_ansi_escapes(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.as_bytes().contains(&0x1b) {
        return std::borrow::Cow::Borrowed(s);
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            i += 1;
            if i < bytes.len() && bytes[i] == b'[' {
                i += 1;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            } else if i < bytes.len() && bytes[i] == b']' {
                i += 1;
                while i < bytes.len() && bytes[i] != 0x07 {
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == 0x07 {
                    i += 1;
                }
            } else if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    std::borrow::Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

fn process_line(raw: &[u8], state: &Arc<Mutex<State>>, poly: bool) {
    let r = rules();
    // 使用 from_utf8_lossy 防止 Windows GBK 报错或任意非法字节触发 InvalidData 提前断开管道
    let line_cow = String::from_utf8_lossy(raw);
    let clean_cow = strip_ansi_escapes(line_cow.trim_end_matches(['\r', '\n']));
    let line = clean_cow.as_ref();
    if line.is_empty() {
        return;
    }
        state.lock().unwrap_or_else(|e| e.into_inner()).last_line = Instant::now();

        if poly {
            if r.st_start.is_match(line) {
                say("⏳ 正在启动 strata 引擎……");
                return;
            }
            if r.st_weights.is_match(line) {
                say("⏳ 正在读取模型权重……");
                return;
            }
            if let Some(c) = r.st_tensors.captures(line) {
                say(&format!(
                    "✅ {} 个张量放进显存（{} GiB）",
                    &c[1],
                    &c[2]
                ));
                return;
            }
            if let Some(c) = r.st_experts.captures(line) {
                let names = &c[1];
                let shown: String = names.chars().take(110).collect();
                say(&format!("✅ 专家已载入：{}", shown));
                return;
            }
            if r.st_cachef.is_match(line) {
                say("⏳ 正在填装显存里的专家缓存……");
                return;
            }
            if r.st_almost.is_match(line) {
                say("⏳ 快好了……");
                return;
            }
            if let Some(c) = r.st_hybrid.captures(line) {
                say(&format!(
                    "   显存里放着每层 {}/{} 个专家（{} GiB），其余在内存",
                    &c[1], &c[2], &c[3]
                ));
                return;
            }
            if let Some(c) = r.st_ctx.captures(line) {
                say(&format!(
                    "   上下文 {} tokens，显存还空 {} GiB",
                    &c[1], &c[2]
                ));
                return;
            }
            if let Some(c) = r.st_warm.captures(line) {
                say(&format!("✅ 热身完成（{} 秒）", &c[1]));
                return;
            }
            if let Some(c) = r.st_model.captures(line) {
                say(&format!("ℹ 已切换到模型 {}（上下文 {}）", &c[1], &c[2]));
                return;
            }
            if let Some(c) = r.st_ready.captures(line) {
                state.lock().unwrap_or_else(|e| e.into_inner()).ready = true;
                say(&format!("✅ 服务就绪：{}", &c[1]));
                say("   （首次提问要预填，会慢一些；之后有缓存会快很多）");
                return;
            }
            if let Some(c) = r.st_req.captures(line) {
                let n = {
                    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                    s.req_n += 1;
                    s.req_n
                };
                let read_ms: f64 = c[4].parse().unwrap_or(0.0);
                let total_ms: f64 = c[5].parse().unwrap_or(0.0);
                let read_s = read_ms / 1000.0;
                let gen_s = ((total_ms - read_ms) / 1000.0).max(0.0);
                say(&format!(
                    "📥 请求 #{}：输入 {} token（复用 {}），预填 {}，用了 {:.1} 秒",
                    n,
                    &c[1],
                    &c[2],
                    tps(&c[6]),
                    read_s
                ));
                say(&format!(
                    "📤 输出 {} token，解码 {}，用了 {:.1} 秒",
                    &c[3],
                    tps(&c[7]),
                    gen_s
                ));
                if let (Some(a), Some(b)) = (c.get(8), c.get(9)) {
                    let a: i64 = a.as_str().parse().unwrap_or(0);
                    let b: i64 = b.as_str().parse().unwrap_or(0);
                    if b > 0 {
                        let a = a.clamp(0, b);
                        say(&format!(
                            "🎲 MTP 草稿接受率 {:.0}%（{}/{}）",
                            100.0 * a as f64 / b as f64,
                            a,
                            b
                        ));
                    }
                }
                return;
            }
            if let Some(c) = r.st_idle.captures(line) {
                say(&format!(
                    "⏳ 引擎还在算（已经 {} 秒没有新日志，不是死机）",
                    &c[1]
                ));
                return;
            }
            let lower = line.to_lowercase();
            if lower.contains("[strata]")
                && ["error", "failed", "cannot", "refused", "did not start"]
                    .iter()
                    .any(|k| lower.contains(k))
            {
                say(&format!("❌ {}", line.trim()));
                return;
            }
            let _ = write_stdout_line(&format!("        {}", clip(line, 160)));
            return;
        }

        // ===================== llama.cpp =====================
        if r.loading.is_match(line) {
            say("⏳ 正在加载模型……（几十秒，别急）");
            return;
        }
        if r.loaded.is_match(line) {
            say("✅ 模型已加载进显存");
            return;
        }
        if r.listen.is_match(line) {
            state.lock().unwrap_or_else(|e| e.into_inner()).ready = true;
            say("✅ 服务就绪，可以开始提问了");
            say("   （首次提问还要预填上下文，会比后面几次慢）");
            return;
        }

        if let Some(c) = r.task_new.captures(line) {
            let task: u32 = c[2].parse().unwrap_or(0);
            {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                s.task = Some(task);
                s.first_token_seen = false;
                s.last_progress = Instant::now();
                s.t0 = Instant::now();
            }
            say(&format!("📥 收到请求 #{}，正在预填提示词……", task));
            return;
        }

        if let Some(c) = r.prompt_ok.captures(line) {
            let n: f64 = c[2].parse().unwrap_or(0.0);
            let speed = tps(&c[4]);
            say(&format!(
                "📊 本次输入 {} token，预填速度 {}",
                n as i64, speed
            ));
            return;
        }

        // prompt eval 那行已经被上面吃掉，能走到这里的才是输出阶段
        if !line.contains("prompt eval time") {
            if let Some(c) = r.eval_ok.captures(line) {
                let n: f64 = c[2].parse().unwrap_or(0.0);
                let speed = tps(&c[4]);
                say(&format!("📤 输出完成：{} token，速度 {}", n as i64, speed));
                return;
            }
        }

        if let Some(c) = r.progress.captures(line) {
            let n_gen: i64 = c[3].parse().unwrap_or(0);
            let tg: f64 = c[4].parse().unwrap_or(0.0);
            let first = {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                if !s.first_token_seen || s.last_progress.elapsed() >= Duration::from_millis(1000) {
                    s.last_progress = Instant::now();
                    if s.first_token_seen {
                        Some(false)
                    } else {
                        s.first_token_seen = true;
                        Some(true)
                    }
                } else {
                    None
                }
            };
            match first {
                Some(true) => {
                    let waited = state.lock().unwrap_or_else(|e| e.into_inner()).t0.elapsed().as_secs_f64();
                    say(&format!(
                        "✅ 首个 token 出来了（等了 {:.1} 秒，模型没死）",
                        waited
                    ));
                    say(&format!("📤 已生成 {} token，速度 {:.1} tok/s", n_gen, tg));
                }
                Some(false) => {
                    say(&format!("📤 已生成 {} token，速度 {:.1} tok/s", n_gen, tg));
                }
                None => {}
            }
            return;
        }

        if let Some(c) = r.release.captures(line) {
            let n: i64 = c[3].parse().unwrap_or(0);
            say(&format!(
                "✅ 请求 #{} 结束，本次共处理 {} token",
                &c[2], n
            ));
            state.lock().unwrap_or_else(|e| e.into_inner()).task = None;
            return;
        }

        if let Some(c) = r.cancel.captures(line) {
            say(&format!("⚠ 请求 #{} 被中断（点了停止，或者超时）", &c[1]));
            state.lock().unwrap_or_else(|e| e.into_inner()).task = None;
            return;
        }

        if let Some(c) = r.draft.captures(line) {
            let ratio: f64 = c[1].parse().unwrap_or(0.0);
            say(&format!(
                "🎲 MTP 草稿接受率 {:.0}%（{}/{}）",
                ratio * 100.0,
                &c[2],
                &c[3]
            ));
            return;
        }

        if r.err.is_match(line) {
            say(&format!("❌ {}", line.trim()));
            return;
        }
        if r.ctxwarn.is_match(line) {
            let shown: String = line.trim().chars().take(120).collect();
            say(&format!("⚠ 上下文可能不够：{}", shown));
            return;
        }
        if line.contains("print_timing")
            || line.starts_with("[spec]")
            || line.starts_with("slot print")
        {
            return;
        }

        let _ = write_stdout_line(&format!("        {}", clip(line, 160)));
}

/// 按字符截断（不能按字节切，否则中文会切出半个字）。
fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pump_thread_join_is_bounded_when_a_pipe_never_closes() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            let _ = rx.recv();
        });
        let unfinished = join_pump_threads_bounded(vec![handle], Duration::from_millis(40));
        assert_eq!(unfinished.len(), 1);
        tx.send(()).unwrap();
        for handle in unfinished {
            handle.join().unwrap();
        }
    }

    /// 规则表 25 条静态正则必须全部可编译，且关键规则对样例行必须命中：
    /// 把「正则写错 → 运行时 panic / 静默失效」提前到 CI 测试暴露。
    #[test]
    fn rules_table_compiles_and_key_patterns_hit() {
        let r = rules();
        assert!(r.loading.is_match("Loading model weights..."));
        assert!(r.loaded.is_match("llama_model_loader: loaded model foo"));
        assert!(r.listen.is_match("server is listening on 127.0.0.1:8080"));
        assert!(r.err.is_match("12.345 E some error"));
        let caps = r
            .prompt_ok
            .captures("prompt eval time =   123.456 ms /   100 tokens (  1.234 ms per token,  810.12 tokens per second)")
            .expect("prompt eval 样例行应命中");
        assert_eq!(caps.get(1).map(|m| m.as_str()), Some("123.456"));
        assert_eq!(caps.get(2).map(|m| m.as_str()), Some("100"));
        assert_eq!(caps.get(4).map(|m| m.as_str()), Some("810.12"));
        let caps = r
            .st_ready
            .captures("ready: http://127.0.0.1:8090")
            .expect("ready 样例行应命中");
        assert_eq!(caps.get(1).map(|m| m.as_str()), Some("http://127.0.0.1:8090"));
        let caps = r
            .draft
            .captures("draft acceptance = 0.85 ( 17 accepted / 20 generated)")
            .expect("draft acceptance 样例行应命中");
        assert_eq!(caps.get(2).map(|m| m.as_str()), Some("17"));
    }

    #[test]
    fn tps_rejects_non_finite_and_negative_values() {
        assert_eq!(tps("58.54"), "58.5 tok/s");
        assert_eq!(tps("0"), "0.0 tok/s");
        assert_eq!(tps("NaN"), "NaN");
        assert_eq!(tps("inf"), "inf");
        assert_eq!(tps("-inf"), "-inf");
        assert_eq!(tps("-12.3"), "-12.3");
        assert_eq!(tps("n/a"), "n/a");
    }

    #[test]
    fn strip_ansi_escapes_and_https_ready_match() {
        assert_eq!(
            strip_ansi_escapes("\x1b[32mready:\x1b[0m https://127.0.0.1:8090"),
            "ready: https://127.0.0.1:8090"
        );
        assert_eq!(
            strip_ansi_escapes("\x1b]0;Strata\x07  ready: http://127.0.0.1:8090"),
            "  ready: http://127.0.0.1:8090"
        );
        let r = rules();
        let caps = r
            .st_ready
            .captures("  ready: https://127.0.0.1:8090")
            .expect("带前导空格与 https 的 ready 行应命中");
        assert_eq!(caps.get(1).map(|m| m.as_str()), Some("https://127.0.0.1:8090"));
    }
}
