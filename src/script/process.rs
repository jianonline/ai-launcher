//! 进程探活、端口监听、局域网共享与端口覆盖状态管理。

use super::*;

/// 局域网共享开关：开启时服务监听 0.0.0.0（局域网可连），关闭时只听 127.0.0.1。
/// 用全局量而不是往每个函数签名里加参数——启动路径太多，容易漏一处。
static LAN_SHARE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_lan_share(on: bool) {
    LAN_SHARE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn lan_share() -> bool {
    LAN_SHARE.load(std::sync::atomic::Ordering::Relaxed)
}

/// 全局固定的 Strata API Key：非空且合法时，所有 Strata 启动统一使用此 key。
static GLOBAL_STRATA_API_KEY: std::sync::OnceLock<std::sync::RwLock<String>> =
    std::sync::OnceLock::new();

pub fn set_strata_api_key(key: &str) {
    let slot = GLOBAL_STRATA_API_KEY.get_or_init(|| std::sync::RwLock::new(String::new()));
    let mut g = slot.write().unwrap_or_else(|e| e.into_inner());
    *g = key.trim().to_string();
}

pub fn global_strata_api_key() -> String {
    GLOBAL_STRATA_API_KEY
        .get()
        .map(|lock| lock.read().unwrap_or_else(|e| e.into_inner()).clone())
        .unwrap_or_default()
}

/// 归一化合法端口字符串（去除前后空白与前导零，如 `"08092"` -> `"8092"`）。
fn normalize_port_str(raw: &str) -> String {
    let t = raw.trim();
    match t.parse::<u16>() {
        Ok(n) if n > 0 => n.to_string(),
        _ => t.to_string(),
    }
}

/// 传给脚本/引擎的监听地址。
/// 每个条目这次实际用的端口（局域网共享时是 8090/8091）。
/// 只记录真正启动过的，避免把同组其他条目也当成"运行中"。
static PORT_OVERRIDES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
    std::sync::OnceLock::new();

/// 覆盖记录落盘：应用重启后靠它恢复「某个条目其实跑在共享端口上」的事实，
/// 这样就不必在 refresh 里按共享端口盲猜（盲猜会把同组没启动的条目也点亮）。
fn overrides_file() -> std::path::PathBuf {
    scripts_dir()
        .parent()
        .map(|p| p.join("port_overrides.json"))
        .unwrap_or_else(|| std::path::PathBuf::from("port_overrides.json"))
}

fn load_overrides() -> std::collections::HashMap<String, String> {
    std::fs::read_to_string(overrides_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn overrides_write_lock() -> &'static std::sync::Mutex<()> {
    static L: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    L.get_or_init(|| std::sync::Mutex::new(()))
}

fn save_overrides() {
    let _write_guard = overrides_write_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let snap = overrides().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let p = overrides_file();
    if let Ok(t) = serde_json::to_string_pretty(&snap) {
        let _ = crate::config::atomic_write(&p, t.as_bytes());
    }
}

fn overrides() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    PORT_OVERRIDES.get_or_init(|| std::sync::Mutex::new(load_overrides()))
}

/// 端口覆盖记录的 key：用脚本的完整路径而不是编号。
/// 不同来源的脚本可能都叫 01，用编号做 key 会互相串（实测：01 文生图 认领 8091 后，
/// 01 翻译 也显示成 8091）。
/// 最近一次「点了启动」的时刻。
///
/// 补上「cmd 已拉起、python 还没出现」的那 1~3 秒空窗：这期间端口没监听、
/// 进程指纹也对不上，界面会显示成未启动，用户一看没反应就再点一次，于是两个
/// 实例抢同一个端口，第二个必然崩——表现出来就是「提示已启动，实际没起来」。
fn launch_marks(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>> {
    static M: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>,
    > = std::sync::OnceLock::new();
    M.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub fn mark_launch(key: &str) {
    launch_marks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key.to_string(), std::time::Instant::now());
}

pub fn clear_launch_mark(key: &str) {
    launch_marks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
}

/// 4 秒内点过启动 → 认为还在起，直接挡掉重复启动。
pub fn launch_in_flight(key: &str) -> bool {
    launch_marks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(4))
}

/// 启动记录：脚本 key → 启动它的 cmd 进程 pid。
///
/// 「端口在监听」不等于「这个条目在跑」：8091 上只有一个 ComfyUI，但 D01/D02
/// 都记着 8091 的端口覆盖。光凭覆盖记录去认领，会变成「点 D02、结果 D01 变绿」。
/// 只有真正点过启动、并且那个 cmd 进程还活着，才算这个脚本认领了这个端口。
///
/// `start_ref` 是记录时的进程启动身份（创建时间类指纹）：杀进程前重新查一次，
/// 两者不一致说明 PID 已被系统复用给了无关进程，必须拒绝误杀。
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct LaunchPidRec {
    pid: u32,
    #[serde(default)]
    start_ref: String,
}

static LAUNCH_PIDS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, LaunchPidRec>>,
> = std::sync::OnceLock::new();

fn launch_pids_file() -> std::path::PathBuf {
    scripts_dir()
        .parent()
        .map(|p| p.join("launch_pids.json"))
        .unwrap_or_else(|| std::path::PathBuf::from("launch_pids.json"))
}

fn load_launch_pids() -> std::collections::HashMap<String, LaunchPidRec> {
    let Ok(t) = std::fs::read_to_string(launch_pids_file()) else {
        return Default::default();
    };
    // 新格式：{key: {pid, start_ref}}
    if let Ok(m) = serde_json::from_str::<std::collections::HashMap<String, LaunchPidRec>>(&t) {
        return m;
    }
    // 旧格式（升级前）：{key: pid}，无身份指纹，杀前仅做存活校验
    serde_json::from_str::<std::collections::HashMap<String, u32>>(&t)
        .unwrap_or_default()
        .into_iter()
        .map(|(k, pid)| {
            (
                k,
                LaunchPidRec {
                    pid,
                    start_ref: String::new(),
                },
            )
        })
        .collect()
}

fn launch_pids_write_lock() -> &'static std::sync::Mutex<()> {
    static L: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    L.get_or_init(|| std::sync::Mutex::new(()))
}

fn save_launch_pids() {
    let _write_guard = launch_pids_write_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let snap = launch_pids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Ok(t) = serde_json::to_string_pretty(&snap) {
        let _ = crate::config::atomic_write(&launch_pids_file(), t.as_bytes());
    }
}

fn launch_pids() -> &'static std::sync::Mutex<std::collections::HashMap<String, LaunchPidRec>> {
    LAUNCH_PIDS.get_or_init(|| std::sync::Mutex::new(load_launch_pids()))
}

/// 查询某 PID 的进程启动身份指纹（记录与杀前比对，防 PID 复用误杀）：
/// Windows=进程创建时间 FILETIME；macOS=`ps lstart` 启动时间；Linux=/proc stat 的 starttime ticks。
/// 查不到（进程已退出）返回 None。
fn process_start_ref(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
        use windows_sys::Win32::System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let (mut created, mut exited, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
                std::mem::zeroed();
            let ok = GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user);
            CloseHandle(h);
            if ok == 0 {
                return None;
            }
            // 保留 FILETIME 原始 64 位值作指纹（仅用于前后比对，不换算成 epoch）
            let ft: u64 =
                ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
            Some(ft.to_string())
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = crate::proc::hidden("ps");
        cmd.args(["-o", "lstart=", "-p", &pid.to_string()]);
        let (ok, out) = crate::system::run_cmd_timeout(cmd, std::time::Duration::from_secs(2), false);
        let s = out.trim();
        if ok && !s.is_empty() {
            Some(s.to_string())
        } else {
            None
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
        parse_linux_stat_starttime(&stat)
    }
}

/// 解析 Linux `/proc/<pid>/stat` 的第 22 字段 `starttime`（1-based）；
/// `comm`（第 2 字段）可能含空格或 `)`，故取最后一个 `)` 之后再分割。
/// 该段从第 3 字段 `state`（下标 0）开始，第 21 字段 `itrealvalue` 是下标 18，
/// 因此第 22 字段 `starttime` 是下标 19（`.nth(19)`）。
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub(crate) fn parse_linux_stat_starttime(stat: &str) -> Option<String> {
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(19).map(|s| s.to_string())
}

pub fn record_launch_pid(key: &str, pid: u32) {
    let start_ref = process_start_ref(pid).unwrap_or_default();
    {
        let mut g = launch_pids().lock().unwrap_or_else(|e| e.into_inner());
        g.insert(
            key.to_string(),
            LaunchPidRec {
                pid,
                start_ref,
            },
        );
    }
    save_launch_pids();
}

pub fn clear_launch_pid(key: &str) {
    let changed = launch_pids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key)
        .is_some();
    if changed {
        save_launch_pids();
    }
}

/// 校验「记录的 PID 是否仍是当初启动的那个进程」：PID 复用（旧进程退出后系统把
/// 同一 PID 发给了无关进程）时返回 false，调用方必须拒绝执行 kill。
fn launch_pid_still_ours(rec: &LaunchPidRec) -> bool {
    // 先确认进程仍处于非僵尸存活状态：macOS ps lstart / Linux /proc stat / Windows 残留句柄
    // 在进程已退出或僵尸态时仍可能返回旧创建时间，直接比对 start_ref 会误判存活。
    if !pid_alive(rec.pid) {
        return false;
    }
    if !rec.start_ref.is_empty() {
        // 有身份指纹：重新查当前身份，必须完全一致
        match process_start_ref(rec.pid) {
            Some(cur) => cur == rec.start_ref,
            None => false, // 查不到 → 进程已退出
        }
    } else {
        true
    }
}

/// 从 `ps -axo pid=,ppid=` 输出中递归收集 `root_pid` 的全部后代 PID（不含自身，纯函数便于单测）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn collect_descendant_pids(root_pid: u32, ps_pid_ppid: &str) -> Vec<u32> {
    let mut children: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for line in ps_pid_ppid.lines() {
        let mut it = line.split_whitespace();
        let (Some(p), Some(pp)) = (it.next(), it.next()) else {
            continue;
        };
        if let (Ok(pid), Ok(ppid)) = (p.parse::<u32>(), pp.parse::<u32>()) {
            if pid != 0 && pid != ppid {
                children.entry(ppid).or_default().push(pid);
            }
        }
    }
    let mut out = Vec::new();
    let mut stack = vec![root_pid];
    let mut seen = std::collections::HashSet::from([root_pid]);
    while let Some(cur) = stack.pop() {
        if let Some(kids) = children.get(&cur) {
            for &k in kids {
                if seen.insert(k) {
                    out.push(k);
                    stack.push(k);
                }
            }
        }
    }
    out
}

/// 按 PID 精准结束进程（及其子进程树），避免按镜像名 `taskkill /IM` 误杀外部同名进程。
/// 进程已不存在时视为成功（`Ok(())`）；仍存活或权限不足/超时时返回 `Err`。
pub fn kill_pid_tree(pid: u32) -> Result<(), String> {
    if pid == 0 || pid == std::process::id() {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        if !pid_alive(pid) {
            invalidate_launch_pid_cache(pid);
            invalidate_port_cache();
            return Ok(());
        }
        let mut cmd = crate::proc::hidden(sys_tool("taskkill"));
        cmd.args(["/F", "/T", "/PID", &pid.to_string()]);
        let (ok, out) =
            crate::system::run_cmd_timeout(cmd, std::time::Duration::from_secs(5), false);
        let mut alive = pid_alive(pid);
        for _ in 0..5 {
            if !alive {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
            alive = pid_alive(pid);
        }
        invalidate_launch_pid_cache(pid);
        invalidate_port_cache();
        if !ok && alive {
            let detail = out.trim();
            return Err(if detail.is_empty() {
                format!("结束进程 PID {} 失败", pid)
            } else {
                format!("结束进程 PID {} 失败：{}", pid, detail)
            });
        }
        if alive {
            return Err(format!("结束进程 PID {} 超时，进程仍在运行", pid));
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        if !pid_alive(pid) {
            invalidate_launch_pid_cache(pid);
            invalidate_port_cache();
            return Ok(());
        }
        // macOS 无 setsid，bash 脚本派生多层子进程时 `pkill -P` 只杀 1 层；
        // 通过 `ps -axo pid=,ppid=` 递归收集整棵子树后再统一 SIGTERM -> SIGKILL。
        let mut ps_cmd = crate::proc::hidden("ps");
        ps_cmd.args(["-axo", "pid=,ppid="]);
        let (_, ps_out) =
            crate::system::run_cmd_timeout(ps_cmd, std::time::Duration::from_secs(3), false);
        let mut targets = collect_descendant_pids(pid, &ps_out);
        targets.push(pid);
        let pid_args: Vec<String> = targets.iter().map(|p| p.to_string()).collect();
        let mut term = crate::proc::hidden("kill");
        term.arg("-TERM").args(&pid_args);
        let _ = crate::system::run_cmd_timeout(term, std::time::Duration::from_secs(3), false);
        for _ in 0..5 {
            if targets.iter().all(|&p| !pid_alive(p)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        let mut last_err = String::new();
        if targets.iter().any(|&p| pid_alive(p)) {
            let mut kill = crate::proc::hidden("kill");
            kill.arg("-KILL").args(&pid_args);
            let (ok, out) =
                crate::system::run_cmd_timeout(kill, std::time::Duration::from_secs(3), false);
            if !ok {
                last_err = out.trim().to_string();
            }
            for _ in 0..5 {
                if targets.iter().all(|&p| !pid_alive(p)) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
        let still_alive: Vec<u32> = targets.into_iter().filter(|&p| pid_alive(p)).collect();
        invalidate_launch_pid_cache(pid);
        invalidate_port_cache();
        if !still_alive.is_empty() {
            let list = still_alive
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(if last_err.is_empty() {
                format!("结束进程树失败，以下 PID 仍在运行：{}", list)
            } else {
                format!("结束进程树失败（{}），以下 PID 仍在运行：{}", last_err, list)
            });
        }
        Ok(())
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        if !pid_alive(pid) && !pgid_alive(pid) {
            invalidate_launch_pid_cache(pid);
            invalidate_port_cache();
            return Ok(());
        }
        let s = pid.to_string();
        let pg = format!("-{}", pid);
        let run_quick = |prog: &str, args: &[&str]| -> (bool, String) {
            let mut c = crate::proc::hidden(prog);
            c.args(args);
            crate::system::run_cmd_timeout(c, std::time::Duration::from_secs(3), false)
        };
        // Linux 引擎用 setsid 启动时 pid 即进程组长：先向进程组和直接子进程发 SIGTERM，
        // 等待期间同时检查进程组内是否仍有存活子进程（防止外壳 bash 先退出导致子引擎漏发 SIGKILL）
        let _ = run_quick("kill", &["-TERM", "--", &pg]);
        let _ = run_quick("pkill", &["-TERM", "-P", &s]);
        let _ = run_quick("kill", &["-TERM", &s]);
        for _ in 0..5 {
            if !pid_alive(pid) && !pgid_alive(pid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        let mut last_err = String::new();
        if pid_alive(pid) || pgid_alive(pid) {
            let (ok_pg, out_pg) = run_quick("kill", &["-KILL", "--", &pg]);
            let _ = run_quick("pkill", &["-KILL", "-P", &s]);
            let (ok_p, out_p) = run_quick("kill", &["-KILL", &s]);
            if !ok_p && !out_p.trim().is_empty() {
                last_err = out_p.trim().to_string();
            } else if !ok_pg && !out_pg.trim().is_empty() {
                last_err = out_pg.trim().to_string();
            }
            for _ in 0..5 {
                if !pid_alive(pid) && !pgid_alive(pid) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
        let alive = pid_alive(pid) || pgid_alive(pid);
        invalidate_launch_pid_cache(pid);
        invalidate_port_cache();
        if alive {
            return Err(if last_err.is_empty() {
                format!("结束进程 PID {} 失败，进程或进程组仍在运行", pid)
            } else {
                format!("结束进程 PID {} 失败：{}", pid, last_err)
            });
        }
        Ok(())
    }
}

/// 尝试停止由本启动器记录的某个条目进程树；仅在成功停止或进程已不在时移除 PID 记录。
pub fn try_kill_launch_pid(key: &str) -> (bool, Option<String>) {
    let rec = launch_pids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .cloned();
    match rec {
        Some(p) if launch_pid_still_ours(&p) => match kill_pid_tree(p.pid) {
            Ok(()) => {
                launch_pids()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(key);
                save_launch_pids();
                (true, None)
            }
            Err(e) => (false, Some(e)),
        },
        Some(_) => {
            launch_pids()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(key);
            save_launch_pids();
            (false, None)
        }
        None => (false, None),
    }
}

/// 停止由本启动器记录的某个条目（脚本或模型库直启）对应的进程树，并清理其 PID 记录。
/// 返回是否真的执行了 kill（PID 复用 / 进程已退出时不杀，只清记录）。
#[cfg(target_os = "windows")]
pub fn kill_launch_pid(key: &str) -> bool {
    try_kill_launch_pid(key).0
}

/// 若该条目记录了监听端口，顺带收掉仍占着该端口的子服务进程（解决 Strata cmd 退出后子服务残留）。
/// 杀前校验进程指纹；当原记录 PID 已退出/复用（`!pid_was_ours`）时，仅在能提取模型/脚本标识且命令行命中时才动手，绝不误杀外部无关服务。
fn kill_recorded_port_owner(key: &str, pid_was_ours: bool) -> bool {
    let expected_stem: Option<String> = if let Some(mname) = key.strip_prefix("m:") {
        let t = mname.trim();
        (!t.is_empty()).then(|| t.to_string())
    } else if !key.starts_with("tune:") {
        Path::new(key)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    } else {
        None
    };
    if !pid_was_ours
        && expected_stem
            .as_deref()
            .is_none_or(|s| s.chars().count() < 3)
    {
        return false;
    }
    if let Some(port) = port_override_for(key) {
        if let Some((pid, pname)) = port_proc(&port) {
            if pid == std::process::id() {
                return false;
            }
            let snap = crate::system::all_processes();
            let cmdline = super::launch::find_cmdline_for_pid(&snap, pid);
            if pid_was_ours {
                // 原记录 PID 已确认属于本启动器，不再拿显示名/脚本名误拦自家改名模型或对话脚本的孤儿进程。
                if super::launch::is_killable_engine_proc(&pname, &cmdline, None) {
                    return kill_pid_tree(pid).is_ok();
                }
            } else if let Some(stem) = expected_stem.as_deref().filter(|s| s.chars().count() >= 3) {
                // !pid_was_ours：原 PID 已退出/复用，仅在命令行非空且按边界明确命中条目指纹时动手，杜绝短名误杀。
                let cmd_lc = cmdline.trim().to_ascii_lowercase();
                let stem_lc = stem.to_ascii_lowercase();
                if !cmd_lc.is_empty()
                    && super::launch::cmd_has_stem_boundary(&cmd_lc, &stem_lc)
                    && super::launch::is_killable_engine_proc(&pname, &cmdline, Some(stem))
                {
                    return kill_pid_tree(pid).is_ok();
                }
            }
        }
    }
    false
}

/// 判断 LAUNCH_PIDS 中的脚本路径 key 是否属于对话类脚本（llama / strata）。
fn is_dialog_script_path(path: &Path) -> bool {
    let kind = read_script_text(path)
        .and_then(|c| {
            parse_meta(&c, "@kind")
                .as_deref()
                .map(ScriptKind::from_str)
                .or_else(|| detect_kind_from_content(&c))
        })
        .or_else(|| detect_kind_from_dir(&scripts_dir(), path))
        .or_else(|| detect_kind_from_path(path));
    kind.is_some_and(|k| kind_group(k) == 0)
}

/// 收集仍在 `launch_pids` 中受保护条目的端口覆盖集合（先释放 `launch_pids` 锁再调用，避免嵌套锁）。
fn collect_protected_ports(remaining_keys: &[String]) -> std::collections::HashSet<String> {
    remaining_keys
        .iter()
        .filter_map(|k| port_override_for(k))
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// 停止由本启动器拉起的对话类脚本（scripts/llama 与 scripts/strata），避免统一路由冷启模型库模型时发生显存 OOM 或端口冲突。
pub fn kill_owned_dialog_script_pids() -> bool {
    let (pids, remaining_keys, changed) = {
        let candidates: Vec<String> = {
            let g = launch_pids().lock().unwrap_or_else(|e| e.into_inner());
            g.keys()
                .filter(|k| !k.starts_with("m:") && !k.starts_with("tune:"))
                .cloned()
                .collect()
        };
        // 在锁外执行脚本文件内容探测，避免慢盘阻塞 launch_pid_alive()
        let keys: Vec<String> = candidates
            .into_iter()
            .filter(|k| is_dialog_script_path(Path::new(k)))
            .collect();
        let mut g = launch_pids().lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for k in keys {
            if let Some(p) = g.remove(&k) {
                out.push((k, p));
            }
        }
        let remaining: Vec<String> = g.keys().cloned().collect();
        let changed = !out.is_empty();
        (out, remaining, changed)
    };
    if changed {
        save_launch_pids();
    }
    let protected_ports = collect_protected_ports(&remaining_keys);
    let mut killed_any = false;
    for (k, rec) in pids {
        let prev_port = port_override_for(&k);
        let port_protected = prev_port
            .as_deref()
            .is_some_and(|pt| protected_ports.contains(pt.trim()));
        let pid_ours = launch_pid_still_ours(&rec);
        if pid_ours && kill_pid_tree(rec.pid).is_ok() {
            killed_any = true;
        }
        if !port_protected && kill_recorded_port_owner(&k, pid_ours) {
            killed_any = true;
        }
        let replaced = launch_pids()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&k);
        if !replaced {
            clear_port_override(&k);
            clear_launch_mark(&k);
            if !port_protected {
                if let Some(pt) = prev_port {
                    metrics::set_port_api_key(&pt, "");
                }
            }
        }
    }
    if killed_any {
        invalidate_port_cache();
    }
    killed_any
}

/// 仅停止本启动器「模型库直启」拉起的进程（key 以 `m:` 开头），不碰任何外部进程。
pub fn kill_owned_model_pids() {
    kill_owned_model_pids_except(&[]);
}

/// 清理本启动器拉起的模型库进程，但跳过 `keep_names` 中的常驻小模型（忽略大小写）。
pub fn kill_owned_model_pids_except(keep_names: &[String]) {
    let (pids, remaining_keys, changed) = {
        let mut g = launch_pids().lock().unwrap_or_else(|e| e.into_inner());
        let keys: Vec<String> = g
            .keys()
            .filter(|k| {
                if let Some(mname) = k.strip_prefix("m:") {
                    !keep_names.iter().any(|keep| keep.eq_ignore_ascii_case(mname))
                } else {
                    false
                }
            })
            .cloned()
            .collect();
        let mut out = Vec::new();
        for k in keys {
            if let Some(p) = g.remove(&k) {
                out.push((k, p));
            }
        }
        let remaining: Vec<String> = g.keys().cloned().collect();
        let changed = !out.is_empty();
        (out, remaining, changed)
    };
    if changed {
        save_launch_pids();
    }
    let protected_ports = collect_protected_ports(&remaining_keys);
    for (k, rec) in pids {
        let prev_port = port_override_for(&k);
        let port_protected = prev_port
            .as_deref()
            .is_some_and(|pt| protected_ports.contains(pt.trim()));
        let pid_ours = launch_pid_still_ours(&rec);
        if pid_ours {
            let _ = kill_pid_tree(rec.pid);
        }
        if !port_protected {
            kill_recorded_port_owner(&k, pid_ours);
        }
        let replaced = launch_pids()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&k);
        if !replaced {
            clear_port_override(&k);
            clear_launch_mark(&k);
            if !port_protected {
                if let Some(pt) = prev_port {
                    metrics::set_port_api_key(&pt, "");
                }
            }
        }
    }
    invalidate_port_cache();
}

/// 退出程序时收尾：只杀由本启动器记录拉起的全部进程树，绝不误杀外部同名进程。
pub fn kill_all_owned_pids() {
    let pids: Vec<(String, LaunchPidRec)> = {
        let mut g = launch_pids().lock().unwrap_or_else(|e| e.into_inner());
        g.drain().collect()
    };
    if !pids.is_empty() {
        save_launch_pids();
    }
    for (k, rec) in pids {
        let prev_port = port_override_for(&k);
        let pid_ours = launch_pid_still_ours(&rec);
        if pid_ours {
            let _ = kill_pid_tree(rec.pid);
        }
        if !k.starts_with("tune:") {
            kill_recorded_port_owner(&k, pid_ours);
        }
        clear_port_override(&k);
        clear_launch_mark(&k);
        if let Some(pt) = prev_port {
            metrics::set_port_api_key(&pt, "");
        }
    }
    invalidate_port_cache();
}

/// 这个脚本当初起的 cmd 还活着吗？同时校验进程启动身份指纹，防 OS PID 复用导致假「运行/加载中」。
pub fn launch_pid_alive(key: &str) -> bool {
    let Some(rec) = launch_pids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .cloned()
    else {
        return false;
    };
    launch_pid_still_ours_cached(&rec)
}

type LaunchPidAliveCache =
    std::sync::Mutex<std::collections::HashMap<(u32, String), (std::time::Instant, bool)>>;

fn launch_pid_alive_cache() -> &'static LaunchPidAliveCache {
    static CACHE: std::sync::OnceLock<LaunchPidAliveCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(Default::default()))
}

fn invalidate_launch_pid_cache(pid: u32) {
    launch_pid_alive_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(p, _), _| *p != pid);
}

fn launch_pid_still_ours_cached(rec: &LaunchPidRec) -> bool {
    let now = std::time::Instant::now();
    let cache_key = (rec.pid, rec.start_ref.clone());
    let c = launch_pid_alive_cache();
    {
        let g = c.lock().unwrap_or_else(|e| e.into_inner());
        // 2 秒内同一个 (pid, start_ref) 只查一次
        if let Some((t, v)) = g.get(&cache_key) {
            if now.duration_since(*t) < std::time::Duration::from_millis(2000) {
                return *v;
            }
        }
    }
    let alive = launch_pid_still_ours(rec);
    {
        let mut g = c.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 128 {
            g.retain(|_, (t, _)| now.duration_since(*t) < std::time::Duration::from_secs(30));
        }
        g.insert(cache_key, (now, alive));
    }
    alive
}

/// 解析 `ps -o stat= -p <pid>` 输出，排除空输出与僵尸/已退出状态（Z/X）。
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(super) fn parse_unix_ps_stat_alive(stat: &str) -> bool {
    let s = stat.trim();
    if s.is_empty() {
        return false;
    }
    !matches!(s.chars().next(), Some('Z') | Some('X') | Some('x'))
}

/// 解析 Linux `/proc/<pid>/stat` 判断该进程是否仍存活且属于目标进程组 `target_pgid`（纯函数，便于单测）。
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
pub(super) fn parse_linux_proc_stat_pgrp_alive(stat: &str, target_pgid: u32) -> bool {
    let Some(rp) = stat.rfind(')') else {
        return false;
    };
    let mut it = stat[rp + 1..].split_whitespace();
    let Some(state) = it.next() else {
        return false;
    };
    if matches!(state.chars().next(), Some('Z') | Some('X') | Some('x') | None) {
        return false;
    }
    let _ppid = it.next();
    it.next()
        .and_then(|s| s.parse::<u32>().ok())
        .is_some_and(|pg| pg == target_pgid)
}

/// Linux 检查进程组 `pgid` 内是否仍有任意非僵尸存活成员。
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn pgid_alive(pgid: u32) -> bool {
    if pgid == 0 {
        return false;
    }
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for entry in rd.flatten() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if !s.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) {
                if parse_linux_proc_stat_pgrp_alive(&stat, pgid) {
                    return true;
                }
            }
        }
        return false;
    }
    let mut cmd = crate::proc::hidden("kill");
    cmd.args(["-0", "--", &format!("-{}", pgid)]);
    let (ok, _) = crate::system::run_cmd_timeout(cmd, std::time::Duration::from_secs(2), false);
    ok
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        const STILL_ACTIVE: u32 = 259;
        // 直接内核查询，并用 GetExitCodeProcess 排除已退出但句柄未释的残留对象
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(h, &mut code);
            CloseHandle(h);
            ok != 0 && code == STILL_ACTIVE
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if std::path::Path::new("/proc").is_dir() {
            let stat = match std::fs::read_to_string(format!("/proc/{}/stat", pid)) {
                Ok(s) => s,
                Err(_) => return false,
            };
            // /proc/<pid>/stat 格式：`pid (comm) state ...`，从最后一个 ')' 后取状态字符，排除僵尸 Z / 已死 X
            let Some(rp) = stat.rfind(')') else {
                return false;
            };
            let state = stat[rp + 1..].trim_start().chars().next();
            !matches!(state, Some('Z') | Some('X') | Some('x') | None)
        } else {
            // macOS 等无 /proc 平台：`kill -0` 对僵尸进程仍返回 0，改用 `ps -o stat= -p <pid>` 排除 Z/X
            let mut cmd = crate::proc::hidden("ps");
            cmd.args(["-o", "stat=", "-p", &pid.to_string()]);
            let (ok, out) = crate::system::run_cmd_timeout(cmd, std::time::Duration::from_secs(3), false);
            ok && parse_unix_ps_stat_alive(&out)
        }
    }
}

/// 90 秒内点过启动：cmd /c 会一直等到 python 退出，这段等待期该显示「加载中」。
pub fn launch_recent(key: &str) -> bool {
    launch_marks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(90))
}

pub fn script_key(s: &ModelScript) -> String {
    s.path.to_string_lossy().to_string()
}

pub fn set_port_override(key: &str, port: &str) {
    let norm = super::normalize_port_token(port);
    let p = if norm.is_empty() { port.trim().to_string() } else { norm };
    {
        let mut g = overrides().lock().unwrap_or_else(|e| e.into_inner());
        g.insert(key.to_string(), p);
    }
    save_overrides();
}

pub fn clear_port_override(key: &str) {
    let changed = overrides()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key)
        .is_some();
    if changed {
        save_overrides();
    }
}

pub fn port_override_for(key: &str) -> Option<String> {
    overrides()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .cloned()
}

/// 脚本文件被移动/改分类后，把按「脚本路径」记录的 pid 与端口覆盖迁到新 key。
///
/// 不迁的话：旧记录停不掉进程，还会被将来恰好占用旧路径的新脚本继承（端口覆盖会被
/// refresh 当成这条脚本实际在跑的端口），状态与启停都会错位。
pub fn transfer_script_key(old: &str, new: &str) {
    if old == new {
        return;
    }
    let pid_changed = {
        let mut g = launch_pids().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rec) = g.remove(old) {
            g.insert(new.to_string(), rec);
            true
        } else {
            false
        }
    };
    if pid_changed {
        save_launch_pids();
    }
    let port_changed = {
        let mut g = overrides().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(port) = g.remove(old) {
            g.insert(new.to_string(), port);
            true
        } else {
            false
        }
    };
    if port_changed {
        save_overrides();
    }
    let mut g = launch_marks().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = g.remove(old) {
        g.insert(new.to_string(), t);
    }
}

pub fn lan_host() -> &'static str {
    if lan_share() {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    }
}

/// 判断脚本运行状态：返回 (running, loading)。
/// running = 端口已监听且模型指纹命中；loading = 进程在跑但端口还没就绪。
/// 进程快照里是否有某个可执行文件在跑（比较 "名字|命令行" 的名字段）。
/// 进程行统一格式：Windows/Linux 都是 "PID|Name|CommandLine"；
/// 个别兜底路径（tasklist CSV）没有 PID，退化成 "Name|CommandLine"。
/// Windows 上把裸命令名换成 System32 下的绝对路径。
/// GUI 进程（尤其从资源管理器/其他启动器拉起时）的 PATH 未必含 System32，
/// 裸名找不到会让端口检测静默失败——表现就是明明在跑却显示「已停止」。
#[cfg(target_os = "windows")]
pub(super) fn sys_tool(name: &str) -> String {
    crate::proc::sys_tool(name)
}

fn split_proc_line(l: &str) -> (&str, &str) {
    let parts: Vec<&str> = l.splitn(3, '|').collect();
    match parts.len() {
        3 => (parts[1], parts[2]),
        2 => (parts[0], parts[1]),
        _ => ("", l),
    }
}

fn has_proc(procs: &str, names: &[&str]) -> bool {
    procs.lines().any(|l| {
        let (n, _) = split_proc_line(l);
        names.iter().any(|want| n.eq_ignore_ascii_case(want))
    })
}

/// 解析 `lsof -nP -iTCP -sTCP:LISTEN -F pcn` 输出，返回 `(port, pid, command)` 列表（纯函数，便于单测）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn parse_lsof_pcn(text: &str) -> Vec<(String, u32, String)> {
    let mut out = Vec::new();
    let mut cur_pid: u32 = 0;
    let mut cur_cmd = String::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix('p') {
            cur_pid = rest.trim().parse::<u32>().unwrap_or(0);
            cur_cmd.clear();
        } else if let Some(rest) = line.strip_prefix('c') {
            cur_cmd = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix('n') {
            // 形如 `127.0.0.1:8092` / `*:8092` / `[::1]:8092`
            let host_port = rest.split("->").next().unwrap_or(rest).trim();
            if cur_pid > 0 {
                if let Some((_, p)) = host_port.rsplit_once(':') {
                    if let Ok(port_num) = p.parse::<u16>() {
                        if port_num > 0 {
                            out.push((port_num.to_string(), cur_pid, cur_cmd.clone()));
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn lsof_listening_entries_checked() -> Option<Vec<(String, u32, String)>> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let mut cmd = crate::proc::hidden("lsof");
    cmd.args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pcn"]) 
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.process_group(0);
    let mut child = cmd.spawn().ok()?;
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
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let pid = child.id();
                    if pid > 1 {
                        let _ = crate::proc::hidden("kill")
                            .args(["-KILL", "--", &format!("-{}", pid)])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status();
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let grace = std::time::Duration::from_secs(2);
    let stdout = out_rx
        .and_then(|r| r.recv_timeout(grace).ok())
        .unwrap_or_default();
    let stderr = err_rx
        .and_then(|r| r.recv_timeout(grace).ok())
        .unwrap_or_default();
    // lsof 在无任何监听套接字时以状态码 1 退出且 stderr 为空，属于正常空结果
    if status.success() || (status.code() == Some(1) && stderr.is_empty()) {
        let text = String::from_utf8_lossy(&stdout);
        Some(parse_lsof_pcn(&text))
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn lsof_listening_entries() -> Vec<(String, u32, String)> {
    lsof_listening_entries_checked().unwrap_or_default()
}

/// 端口上的 LISTENING 进程：(PID, 进程名)。
#[allow(dead_code)]
pub fn port_proc(port: &str) -> Option<(u32, String)> {
    let want_owned = normalize_port_str(port);
    let want = want_owned.as_str();
    if want.is_empty() {
        return None;
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = crate::proc::hidden(sys_tool("netstat"));
        cmd.args(["-ano"]);
        let (ok, text) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(5),
            false,
        );
        if !ok && text.is_empty() {
            return None;
        }
        let pid = text.lines().find_map(|line| {
            let mut it = line.split_whitespace();
            if it.next() != Some("TCP") {
                return None;
            }
            let local = it.next()?;
            it.next()?; // foreign
            if it.next() != Some("LISTENING") {
                return None;
            }
            if local.rsplit(':').next() != Some(want) {
                return None;
            }
            it.next()?.parse::<u32>().ok()
        })?;
        let mut tl_cmd = crate::proc::hidden(sys_tool("tasklist"));
        tl_cmd.args(["/FI", &format!("PID eq {}", pid), "/FO", "CSV", "/NH"]);
        let (_, t) = crate::system::run_cmd_timeout(
            tl_cmd,
            std::time::Duration::from_secs(5),
            false,
        );
        let name = t
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with('"') && l.contains("\",\""))
            .and_then(|l| l.trim_matches('"').split("\",\"").next())
            .unwrap_or("")
            .to_string();
        Some((pid, name))
    }
    #[cfg(target_os = "macos")]
    {
        lsof_listening_entries()
            .into_iter()
            .find(|(p, pid, _)| p == want && *pid != 0)
            .map(|(_, pid, name)| (pid, name))
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let mut cmd = crate::proc::hidden("ss");
        cmd.args(["-ltnp"]);
        let (ok, text) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(5),
            false,
        );
        if !ok && text.is_empty() {
            return None;
        }
        let line = text.lines().find(|l| {
            let mut it = l.split_whitespace();
            let state = it.next().unwrap_or("");
            if state != "LISTEN" {
                return false;
            }
            let _recv_q = it.next();
            let _send_q = it.next();
            let local = it.next().unwrap_or("");
            local.rsplit(':').next() == Some(want)
        })?;
        let pid = line
            .split("pid=")
            .nth(1)
            .and_then(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<u32>().ok());
        let name = line
            .split("users:")
            .nth(1)
            .and_then(|r| r.split('"').nth(1))
            .unwrap_or("")
            .to_string();
        pid.map(|p| (p, name))
    }
}

/// 端口上的进程是不是本类引擎。被别人占用时返回 false —— 这样状态不会假装
/// 「运行中」，启动时的端口冲突提醒也才有机会触发。
/// 从命令行里抠出 `--port N` / `--port=N` / `-p N`。ComfyUI 这类脚本
/// 可能同时起好几个实例（本机就有 8081 和 8188 两个），只按进程名判
/// 会把「别人起的那个」算成自己的，于是别的脚本条目一律显示「加载中」。
pub(crate) fn cmd_port(cmd: &str) -> Option<String> {
    let t = tune::split_cmd_tokens(cmd);
    let mut found: Option<String> = None;
    for (i, raw_w) in t.iter().enumerate() {
        // 逐参数加引号的写法（Strata 生成的 run-*.bat）：`"--port" "8080"`
        let w = raw_w.trim_matches('"').trim_matches('\'');
        if w == "--port" || w == "-p" {
            if let Some(v) = t.get(i + 1).map(|s| s.trim_matches('"').trim_matches('\'')) {
                if let Ok(n) = v.parse::<u16>() {
                    if n > 0 {
                        found = Some(n.to_string());
                    }
                }
            }
        }
        if let Some(rest) = w.strip_prefix("--port=").or_else(|| w.strip_prefix("-p=")) {
            let v = rest.trim_matches('"').trim_matches('\'');
            if let Ok(n) = v.parse::<u16>() {
                if n > 0 {
                    found = Some(n.to_string());
                }
            }
        }
    }
    found
}

pub(super) fn proc_matches_kind(name: &str, cmd: &str, kind: ScriptKind) -> bool {
    let low = name.to_lowercase();
    match kind {
        ScriptKind::Llama => low.starts_with("llama-server"),
        // strata 的 HTTP 服务实际由它自带的 python 起（cmdline 形如
        // `python.exe -m serve.server --engine strata --port 8080`），
        // engine 本体 strata.exe 只是算力进程，光看名字会判成「不是我们的」。
        ScriptKind::Strata => {
            let is_py = low.starts_with("python") || low.starts_with("pythonw");
            let c = cmd.to_lowercase();
            low.starts_with("strata") || (is_py && (c.contains("strata") || c.contains("serve.server")))
        }
        ScriptKind::Diffusers => {
            let is_py = low.starts_with("python") || low.starts_with("pythonw");
            let c = cmd.to_lowercase();
            low.starts_with("sd-server")
                || low == "sd.exe"
                || low == "sd"
                || (is_py && (c.contains("serve_saya.py") || c.contains("diffusers")))
        }
        ScriptKind::Sd => {
            let is_py = low.starts_with("python") || low.starts_with("pythonw");
            let c = cmd.to_lowercase();
            is_py && (c.contains("comfyui") || c.contains("main.py"))
        }
    }
}

/// 从运行中进程的命令行提取 `--config <path>` / `--config=<path>`（供 Strata 精准归属判定，后写优先）。
fn extract_cli_config_arg(cmd: &str) -> Option<String> {
    let toks = tune::split_cmd_tokens(cmd);
    let mut found: Option<String> = None;
    for (i, tok) in toks.iter().enumerate() {
        if let Some(v) = tok.strip_prefix("--config=") {
            let clean = v.trim().trim_matches('"').trim_matches('\'');
            if !clean.is_empty() {
                found = Some(clean.to_string());
            }
        } else if tok == "--config" {
            if let Some(v) = toks.get(i + 1) {
                let clean = v.trim().trim_matches('"').trim_matches('\'');
                if !clean.is_empty() && !clean.starts_with('-') {
                    found = Some(clean.to_string());
                }
            }
        }
    }
    found
}

/// 规范化配置路径（统一斜杠、去 `\\?\` 与多余引号），比较两个 `--config` 指向是否为同一配置文件。
pub fn paths_match_config(script_cfg: &str, running_cfg: &str) -> bool {
    let norm = |p: &str| -> String {
        let trimmed = p.trim().trim_matches('"').trim_matches('\'');
        let s = crate::script::strip_win_extended_prefix(trimmed).replace('\\', "/");
        s.to_ascii_lowercase()
    };
    let a = norm(script_cfg);
    let b = norm(running_cfg);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    // 其中一方为相对路径时，比较文件名（如 `strata-iq3_xxs.json`）
    let a_has_dir = a.contains('/');
    let b_has_dir = b.contains('/');
    if !a_has_dir || !b_has_dir {
        let af = a.rsplit('/').next().unwrap_or("");
        let bf = b.rsplit('/').next().unwrap_or("");
        return !af.is_empty() && af == bf;
    }
    false
}

/// 进程快照中是否存在任意 Strata 进程行包含指定关键词（不区分大小写）。
fn strata_procs_mention(procs: &str, needle: &str) -> bool {
    let n = needle.trim().to_ascii_lowercase();
    if n.is_empty() {
        return false;
    }
    procs.lines().any(|l| {
        let (name, cmd) = split_proc_line(l);
        proc_matches_kind(name, cmd, ScriptKind::Strata) && cmd.to_ascii_lowercase().contains(&n)
    })
}

/// 校验监听在端口上的进程是否真正属于当前脚本（纯函数，便于单测）。
/// 解决「用未导入启动器的外部脚本启动同端口 Strata/llama，导致列表第一条同端口脚本误亮绿灯」的问题。
pub(super) fn port_matches_script(
    s: &ModelScript,
    pid: u32,
    procs: &str,
    owned_by_launcher: bool,
) -> bool {
    if pid == 0 {
        return false;
    }
    let Some(line) = procs.lines().find(|l| {
        l.split('|')
            .next()
            .and_then(|p| p.trim().parse::<u32>().ok())
            == Some(pid)
    }) else {
        // 进程快照尚未刷新到新 PID 时，仅对本启动器拉起的条目放行，避免误点亮外部进程
        return owned_by_launcher;
    };
    let (name, cmd) = split_proc_line(line);
    if !proc_matches_kind(name, cmd, s.kind) {
        return false;
    }
    let cmd_low = cmd.to_ascii_lowercase();

    match s.kind {
        ScriptKind::Strata => {
            let running_cfg = extract_cli_config_arg(cmd);
            if let Some(ref my_cfg) = s.strata_config {
                if let Some(ref rc) = running_cfg {
                    // 两边都有 --config 时必须指向同一配置文件，哪怕有过期端口覆盖也不能串台
                    return paths_match_config(my_cfg, rc);
                }
                if owned_by_launcher {
                    return true;
                }
                if s.model_files
                    .iter()
                    .any(|f| strata_procs_mention(procs, f))
                {
                    return true;
                }
                if let Some(ref m) = s.strata_model {
                    if strata_procs_mention(procs, m) {
                        return true;
                    }
                }
                return false;
            }
            if let Some(ref my_model) = s.strata_model {
                let stem = std::path::Path::new(my_model)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(my_model);
                if let Some(ref rc) = running_cfg {
                    if rc.to_ascii_lowercase().contains(&stem.to_ascii_lowercase())
                        || strata_procs_mention(procs, stem)
                        || s.model_files.iter().any(|f| strata_procs_mention(procs, f))
                    {
                        return true;
                    }
                    return owned_by_launcher;
                }
                if strata_procs_mention(procs, stem)
                    || s.model_files.iter().any(|f| strata_procs_mention(procs, f))
                {
                    return true;
                }
                return owned_by_launcher;
            }
            if !s.model_files.is_empty() {
                if s.model_files
                    .iter()
                    .any(|f| strata_procs_mention(procs, f))
                {
                    return true;
                }
                return owned_by_launcher;
            }
            // 无任何配置或模型指纹的裸 Strata 脚本：仅当由本启动器拉起时才认领该端口
            owned_by_launcher
        }
        ScriptKind::Llama => {
            if let Some(main_model) = s.model_files.first() {
                if !cmd_low.is_empty() {
                    return cmd_low.contains(&main_model.to_ascii_lowercase());
                }
            }
            owned_by_launcher
        }
        ScriptKind::Diffusers => {
            if let Some(main_model) = s.model_files.first() {
                if !cmd_low.is_empty() {
                    return cmd_low.contains(&main_model.to_ascii_lowercase());
                }
            }
            true
        }
        ScriptKind::Sd => true,
    }
}

pub fn run_state(s: &ModelScript, procs: &str, launching: &std::collections::HashSet<String>) -> (bool, bool) {
    // 端口在监听 + 属主确是本类引擎且配置/模型指纹匹配 = 运行中。
    // 只看端口或只看进程名，会在外部未导入脚本使用相同端口时误点亮同端口第一条脚本。
    let key = script_key(s);
    let override_port = port_override_for(&key);
    let actual = override_port.clone().unwrap_or_else(|| s.port.clone());
    let actual_port = normalize_port_str(&actual);
    let owned_by_launcher = launching.contains(&key) || launch_pid_alive(&key);
    if let Some(&pid) = listening_port_pids().get(actual_port.as_str()) {
        return (port_matches_script(s, pid, procs, owned_by_launcher), false);
    }
    // 端口还没监听：再看引擎进程在不在，在就是加载中。
    // 只看进程名（all_processes 输出 "名字|命令行"），避免撞上命令行里
    // 恰好提到 llama-server / sd-server 的 shell、编辑器等无关进程。
    let actual_port = actual_port.as_str();
    let engine_alive = if !s.model_files.is_empty() {
        // 命令行里带着本脚本的全部模型文件才算「自己的」进程。
        // 但同一个 gguf 常被几个脚本共用（测试/对话各一条），子串判定会让
        // 它们一起变「加载中」——所以命令行里能解析出端口时，必须等于本脚本端口。
        procs.lines().any(|l| {
            let (n, cmd) = split_proc_line(l);
            let cmd_low = cmd.to_ascii_lowercase();
            proc_matches_kind(n, cmd, s.kind)
                && s.model_files
                    .iter()
                    .all(|f| cmd_low.contains(&f.to_ascii_lowercase()))
                && cmd_port(cmd).is_none_or(|p| p == actual_port)
        })
    } else {
        match s.kind {
            ScriptKind::Strata => procs.lines().any(|l| {
                let (n, cmd) = split_proc_line(l);
                proc_matches_kind(n, cmd, ScriptKind::Strata)
            }),
            ScriptKind::Sd => procs.lines().any(|l| {
                let (n, cmd) = split_proc_line(l);
                let nl = n.to_ascii_lowercase();
                let cl = cmd.to_ascii_lowercase();
                (nl.starts_with("python") || nl.starts_with("pythonw"))
                    && cl.contains("comfyui")
                    && cl.contains("main.py")
                    // 端口对得上才算：本机可能同时有 8081 和 8188 两个 ComfyUI
                    && cmd_port(cmd).is_none_or(|p| p == actual_port)
            }),
            ScriptKind::Diffusers => {
                has_proc(procs, &["sd-server.exe", "sd-server", "sd.exe", "sd", "_saya-proxy"])
                    || procs.lines().any(|l| {
                        let (n, cmd) = split_proc_line(l);
                        let nl = n.to_ascii_lowercase();
                        let cl = cmd.to_ascii_lowercase();
                        (nl.starts_with("python") || nl.starts_with("pythonw"))
                            && (cl.contains("serve_saya.py") || cl.contains("diffusers"))
                            && cmd_port(cmd).is_none_or(|p| p == actual_port)
                    })
            }
            ScriptKind::Llama => has_proc(procs, &["llama-server.exe", "llama-server"]),
        }
    };
    // 「加载中」还要认启动者：同端口/同 gguf 的两个脚本共用一个进程时，
    // 光看进程活着会让没点的那个也变黄。只有本程序点过启动的条目才认领。
    //
    // 再补上「刚点完、python 还没出现」的空窗：这段时间 engine_alive 为假，
    // 但用户眼里已经点过启动了，显示成未启动就会诱使他再点一次。
    let recent = launch_recent(&script_key(s));
    let mine = launching.contains(&script_key(s));
    // strata 的引擎是单实例：别的 Strata 条目在跑时它也会被算成 engine_alive。
    // 所以「加载中」必须再要求「本条目点过启动」——S40 不该因为 S65 在跑就变黄。
    let loading = (engine_alive || recent) && mine;
    (false, loading)
}

type PortMap = std::collections::HashMap<String, u32>;
type PortCache = std::sync::Mutex<(Option<std::time::Instant>, std::sync::Arc<PortMap>)>;

/// 本机正在监听的端口 → PID 映射（缓存 1.2 秒，后台线程采集）。
///
/// 不能用 TcpStream::connect 探测：本机对未监听端口是丢包而不是 RST，
/// 一次 `connect_timeout` 就要等满超时（实测 200ms），界面每帧查几个端口就卡死。
fn port_cache() -> &'static PortCache {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<PortCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new((None, Arc::new(std::collections::HashMap::new()))))
}

static PORT_CACHE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 立即使端口缓存失效（停机/清场后调用，避免紧接着的启动检查命中 1.2s 旧快照误报端口冲突）。
pub fn invalidate_port_cache() {
    PORT_CACHE_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    port_cache().lock().unwrap_or_else(|e| e.into_inner()).0 = None;
}

fn listening_port_pids() -> std::sync::Arc<PortMap> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    /// 后台采集进行中，防止多个线程同时 spawn netstat。
    static REFRESHING: AtomicBool = AtomicBool::new(false);
    let cell = port_cache();
    // 只读缓存快照（Arc 引用计数 +1，零 HashMap 克隆），绝不在这里 spawn 子进程：
    // 一次 netstat 就要 150–500ms，拖动窗口时每 3 秒卡一下就是这么来的。
    let (stale, snapshot) = {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        (
            g.0.is_none_or(|t| t.elapsed() >= Duration::from_millis(1200)),
            Arc::clone(&g.1),
        )
    };
    if stale && !REFRESHING.swap(true, Ordering::SeqCst) {
        let gen = PORT_CACHE_GEN.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            let _guard = crate::proc::StaticBusyGuard::new(&REFRESHING);
            let fresh = collect_listening_ports();
            if PORT_CACHE_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
            // 仅在采集命令本身失败（None）时保留上一次缓存，避免安全软件偶发拦截导致状态全灭；
            // 采集成功但为空（Some(empty)）说明所有端口已释放，必须如实刷新。
            if let Some(fresh) = fresh {
                *g = (Some(Instant::now()), Arc::new(fresh));
            } else {
                g.0 = Some(Instant::now());
            }
        });
    }
    snapshot
}

/// 本机正在监听的端口集合（走后台 1.2 秒缓存）。
/// 仅诊断测试用（tests.rs 手工打印），运行时请走 listening_port_pids。
#[cfg(test)]
pub(super) fn listening_ports() -> std::collections::HashSet<String> {
    listening_port_pids().keys().cloned().collect()
}

fn collect_listening_ports() -> Option<std::collections::HashMap<String, u32>> {
    let mut map = std::collections::HashMap::new();
    #[cfg(target_os = "windows")]
    {
        let mut cmd = crate::proc::hidden(sys_tool("netstat"));
        cmd.args(["-ano"]);
        let (ok, text) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(5),
            false,
        );
        let mut collected_ok = ok;
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if it.next() != Some("TCP") {
                continue;
            }
            let local = match it.next() {
                Some(v) => v,
                None => continue,
            };
            if it.next().is_none() {
                continue;
            }
            if it.next() != Some("LISTENING") {
                continue;
            }
            let pid = it
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            if let Some(p) = local.rsplit(':').next() {
                // 同端口可能同时有 IPv4/IPv6 监听行，优先保留非 0 PID
                map.entry(p.to_string())
                    .and_modify(|v| {
                        if *v == 0 && pid != 0 {
                            *v = pid;
                        }
                    })
                    .or_insert(pid);
            }
        }
        // netstat 不可用时的兜底：PowerShell 直接列监听端口与 OwningProcess
        if !collected_ok && map.is_empty() {
            let mut ps = crate::proc::hidden(sys_tool("powershell"));
            ps.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-NetTCPConnection -State Listen | ForEach-Object { \"$($_.LocalPort) $($_.OwningProcess)\" }",
            ]);
            let (ps_ok, text) = crate::system::run_cmd_timeout(
                ps,
                std::time::Duration::from_secs(5),
                false,
            );
            collected_ok = ps_ok;
            for line in text.lines() {
                let mut it = line.split_whitespace();
                let Some(p) = it.next() else { continue };
                if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                    let pid = it.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                    map.entry(p.to_string())
                        .and_modify(|v| {
                            if *v == 0 && pid != 0 {
                                *v = pid;
                            }
                        })
                        .or_insert(pid);
                }
            }
        }
        if !collected_ok && map.is_empty() {
            return None;
        }
    }
    #[cfg(target_os = "macos")]
    {
        let entries = lsof_listening_entries_checked()?;
        for (p, pid, _) in entries {
            map.entry(p)
                .and_modify(|v| {
                    if *v == 0 && pid != 0 {
                        *v = pid;
                    }
                })
                .or_insert(pid);
        }
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let mut cmd = crate::proc::hidden("ss");
        cmd.args(["-ltnp"]);
        let (ok, text) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(5),
            false,
        );
        if !ok && text.is_empty() {
            return None;
        }
        for line in text.lines().skip(1) {
            let mut it = line.split_whitespace();
            if it.next() != Some("LISTEN") {
                continue;
            }
            it.next();
            it.next();
            if let Some(local) = it.next() {
                let pid = line
                    .split("pid=")
                    .nth(1)
                    .and_then(|r| {
                        r.chars()
                            .take_while(|c| c.is_ascii_digit())
                            .collect::<String>()
                            .parse::<u32>()
                            .ok()
                    })
                    .unwrap_or(0);
                if let Some(p) = local.rsplit(':').next() {
                    map.entry(p.to_string())
                        .and_modify(|v| {
                            if *v == 0 && pid != 0 {
                                *v = pid;
                            }
                        })
                        .or_insert(pid);
                }
            }
        }
    }
    Some(map)
}

/// 端口是否在监听。走 1.2 秒缓存的监听端口映射，微秒级（仅用于 UI 展示）。
pub fn port_listening(port: &str) -> bool {
    let p = normalize_port_str(port);
    if p.is_empty() {
        return false;
    }
    listening_port_pids().contains_key(&p)
}

/// 同步实时检查端口是否正在监听，并顺带刷新缓存（供后台启停路径做准确冲突检测）。
pub fn port_listening_fresh(port: &str) -> bool {
    let p = normalize_port_str(port);
    if p.is_empty() {
        return false;
    }
    if let Some(fresh) = collect_listening_ports() {
        let fresh = std::sync::Arc::new(fresh);
        {
            let mut g = port_cache().lock().unwrap_or_else(|e| e.into_inner());
            *g = (Some(std::time::Instant::now()), std::sync::Arc::clone(&fresh));
        }
        fresh.contains_key(&p)
    } else {
        listening_port_pids().contains_key(&p)
    }
}
/// 查明是谁占着端口，给「端口已占用」的提示补一句人话。
pub fn port_owner(port: &str) -> String {
    let want_owned = normalize_port_str(port);
    let want = want_owned.as_str();
    if want.is_empty() {
        return String::new();
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = crate::proc::hidden(sys_tool("netstat"));
        cmd.args(["-ano"]);
        let (_, out) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(5),
            false,
        );
        let pid = out.lines().find_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            if cols.len() >= 5
                && cols[0].eq_ignore_ascii_case("TCP")
                && cols[1].rsplit(':').next() == Some(want)
                && cols[3].eq_ignore_ascii_case("LISTENING")
            {
                Some(cols[4].to_string())
            } else {
                None
            }
        });
        if let Some(pid) = pid {
            let mut tl_cmd = crate::proc::hidden(sys_tool("tasklist"));
            tl_cmd.args(["/FI", &format!("PID eq {}", pid), "/FO", "CSV", "/NH"]);
            let (_, tl) = crate::system::run_cmd_timeout(
                tl_cmd,
                std::time::Duration::from_secs(5),
                false,
            );
            let name = tl
                .lines()
                .map(str::trim)
                .find(|l| l.starts_with('"') && l.contains("\",\""))
                .and_then(|l| l.trim_matches('"').split("\",\"").next())
                .unwrap_or("")
                .to_string();
            if !name.is_empty() {
                return crate::tf!("（被 {} PID {} 占用）", name, pid);
            }
            return crate::tf!("（被 PID {} 占用）", pid);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some((_, pid, name)) = lsof_listening_entries().into_iter().find(|(p, _, _)| p == want) {
            if !name.is_empty() && pid != 0 {
                return crate::tf!("（被 {} PID {} 占用）", name, pid);
            }
            if pid != 0 {
                return crate::tf!("（被 PID {} 占用）", pid);
            }
        }
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let mut cmd = crate::proc::hidden("ss");
        cmd.args(["-ltnp"]);
        let (_, out) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(5),
            false,
        );
        if let Some(line) = out.lines().find(|l| {
            let mut it = l.split_whitespace();
            if it.next() != Some("LISTEN") {
                return false;
            }
            let _ = it.next();
            let _ = it.next();
            it.next().and_then(|local| local.rsplit(':').next()) == Some(want)
        }) {
            if let Some(i) = line.find("users:((") {
                let tail = &line[i + 8..];
                if let Some(end) = tail.find(')') {
                    let inner = tail[..end].replace('"', "");
                    // ss 的格式是 users:(("python3",pid=14577,fd=3))
                    let mut name = String::new();
                    let mut pid = String::new();
                    for part in inner.split(',') {
                        if let Some(v) = part.strip_prefix("pid=") {
                            pid = v.to_string();
                        } else if !part.starts_with("fd=") && name.is_empty() {
                            name = part.to_string();
                        }
                    }
                    if !name.is_empty() && !pid.is_empty() {
                        return crate::tf!("（被 {} PID {} 占用）", name, pid);
                    }
                    return crate::tf!("（被 {} 占用）", inner);
                }
            }
        }
    }
    String::new()
}

/// 外部占用端口的进程摘要（零子进程开销，直接从端口缓存 + 进程快照解析）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalPortOccupant {
    pub pid: u32,
    pub name: String,
    /// 若该外部进程是 Strata `serve.server --config <path.json>`，记录其 JSON 配置路径。
    pub strata_config: Option<std::path::PathBuf>,
}

pub(super) fn external_port_info_from_pid(pid: u32, procs: &str) -> Option<ExternalPortOccupant> {
    if pid == 0 {
        return None;
    }
    let line = procs.lines().find(|l| {
        l.split('|')
            .next()
            .and_then(|p| p.trim().parse::<u32>().ok())
            == Some(pid)
    });
    let Some(line) = line else {
        return Some(ExternalPortOccupant {
            pid,
            name: String::new(),
            strata_config: None,
        });
    };
    let (name, cmd) = split_proc_line(line);
    let strata_config = if proc_matches_kind(name, cmd, ScriptKind::Strata) {
        extract_cli_config_arg(cmd)
            .filter(|p| p.to_ascii_lowercase().ends_with(".json"))
            .map(std::path::PathBuf::from)
    } else {
        None
    };
    Some(ExternalPortOccupant {
        pid,
        name: name.to_string(),
        strata_config,
    })
}

/// 查询指定端口上当前监听的进程信息（走 1.2s 缓存与现有进程快照，零 UI 阻塞）。
pub fn external_port_info(port: &str, procs: &str) -> Option<ExternalPortOccupant> {
    let want = normalize_port_str(port);
    if want.is_empty() {
        return None;
    }
    let pids = listening_port_pids();
    let &pid = pids.get(&want)?;
    external_port_info_from_pid(pid, procs)
}

/// 结合端口监听 PID 与进程快照判断模型库直启条目是否在跑（纯逻辑，便于单测）。
#[cfg(test)]
pub(super) fn match_model_in_procs(
    model: &crate::model_store::LlamaModel,
    pid: u32,
    procs: &str,
    owned_by_launcher: bool,
) -> bool {
    match_model_in_procs_with_cfg(model, pid, procs, owned_by_launcher, None)
}

/// 结合端口监听 PID、进程快照及可选的关联 `strata-*.json` 路径判断模型库条目是否在跑。
pub(super) fn match_model_in_procs_with_cfg(
    model: &crate::model_store::LlamaModel,
    pid: u32,
    procs: &str,
    owned_by_launcher: bool,
    matched_cfg: Option<&std::path::Path>,
) -> bool {
    if pid == 0 {
        return false;
    }
    if procs.is_empty() {
        return false;
    }
    let name = std::path::Path::new(&model.path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let pid_line = procs.lines().find(|l| {
        l.split('|')
            .next()
            .and_then(|p| p.trim().parse::<u32>().ok())
            == Some(pid)
    });
    // Strata 直启服务的监听进程通常是 `python.exe -m serve.server ...`，命令行里常不含模型文件名；
    // 校验监听进程确属 Strata 引擎，并匹配本启动器 PID、Strata 进程命令行模型名、或关联 `strata-*.json`（适配重启后恢复识别）。
    if resolve_engine(model) == "strata" {
        let Some(line) = pid_line else {
            return owned_by_launcher;
        };
        let (pname, cmd) = split_proc_line(line);
        if !proc_matches_kind(pname, cmd, ScriptKind::Strata) {
            // 未锁定引擎的 GGUF 在本机无 Strata 时可自动回落至 llama-server 启动，此处同步允许匹配该回落进程
            if !is_strata_file(&model.path)
                && model.engine.trim().is_empty()
                && proc_matches_kind(pname, cmd, ScriptKind::Llama)
                && !name.is_empty()
            {
                return cmd.to_ascii_lowercase().contains(&name.to_ascii_lowercase());
            }
            return false;
        }
        if owned_by_launcher || (!name.is_empty() && strata_procs_mention(procs, name)) {
            return true;
        }
        if let Some(cfg) = matched_cfg {
            let cfg_s = cfg.to_string_lossy();
            if let Some(running_cfg) = extract_cli_config_arg(cmd) {
                if paths_match_config(&cfg_s, &running_cfg) {
                    return true;
                }
            }
            if let Some(cfg_primary) = strata_primary_model_file_from_config(cfg) {
                if let Some(fname) = std::path::Path::new(&cfg_primary)
                    .file_name()
                    .and_then(|n| n.to_str())
                {
                    if strata_procs_mention(procs, fname) {
                        return true;
                    }
                }
            }
        }
        return false;
    }
    if name.is_empty() {
        return false;
    }
    if let Some(line) = pid_line {
        let (pname, cmd) = split_proc_line(line);
        if !proc_matches_kind(pname, cmd, ScriptKind::Llama) {
            return false;
        }
        return line
            .to_ascii_lowercase()
            .contains(&name.to_ascii_lowercase());
    }
    owned_by_launcher
}

/// 模型库里直接启动的模型是否在跑（按端口与进程快照判断）。
pub fn model_running(model: &crate::model_store::LlamaModel, procs: &str) -> bool {
    let key = format!("m:{}", model.name);
    let port_override = port_override_for(&key);
    let port = match &port_override {
        Some(p) if !p.trim().is_empty() => normalize_port_str(p),
        _ if model.port.trim().is_empty() => model_default_port(model).to_string(),
        _ => normalize_port_str(&model.port),
    };
    let pids = listening_port_pids();
    let Some(&pid) = pids.get(&port) else {
        return false;
    };
    // 仅当本启动器记录的 PID 仍存活时才视为本条目归属，不拿可能过期的持久化 port_override 误认外部进程
    let owned = launch_pid_alive(&key);
    let matched_cfg = if !owned && resolve_engine(model) == "strata" {
        find_installed_strata_config_for_model(&model.path, "")
    } else {
        None
    };
    match_model_in_procs_with_cfg(model, pid, procs, owned, matched_cfg.as_deref())
}

/// 模型库里直接启动的模型是否正在加载（端口未监听，但刚点过启动或记录的启动 PID 仍存活）。
pub fn model_loading(model: &crate::model_store::LlamaModel, procs: &str) -> bool {
    if model_running(model, procs) {
        return false;
    }
    let key = format!("m:{}", model.name);
    // 自愈：有记录的启动 PID 但已死、且已过 4 秒「在途」窗口、端口也未监听（上面
    // model_running==false 已保证）——说明引擎在 400ms 早退检测之后悄悄退出，mark 没有任何
    // 路径清理。先克隆原记录再校验并加锁比对移除，避免 TOCTOU 误删并发刚写入的新启动记录。
    let stale_rec = {
        let g = launch_pids().lock().unwrap_or_else(|e| e.into_inner());
        g.get(&key).cloned()
    };
    if let Some(rec) = stale_rec {
        if !launch_pid_still_ours_cached(&rec) && !launch_in_flight(&key) {
            let removed = {
                let mut g = launch_pids().lock().unwrap_or_else(|e| e.into_inner());
                if g.get(&key) == Some(&rec) && !launch_in_flight(&key) {
                    g.remove(&key).is_some()
                } else {
                    false
                }
            };
            if removed {
                save_launch_pids();
                clear_launch_mark(&key);
                clear_port_override(&key);
                return false;
            }
        }
    }
    launch_pid_alive(&key) || launch_recent(&key)
}

#[cfg(test)]
mod process_tests {
    use super::*;

    #[test]
    fn test_proc_matches_kind_diffusers_and_sd_alignment() {
        assert!(proc_matches_kind("sd-server", "sd-server --port 8292", ScriptKind::Diffusers));
        assert!(proc_matches_kind("sd.exe", "sd.exe --port 8292", ScriptKind::Diffusers));
        assert!(proc_matches_kind("python3", "python3 serve_saya.py --port 8292", ScriptKind::Diffusers));
        assert!(proc_matches_kind("python3", "python3 -m diffusers_srv --port 8292", ScriptKind::Diffusers));
        assert!(!proc_matches_kind("python3", "python3 ComfyUI/main.py --port 8188", ScriptKind::Diffusers));

        assert!(proc_matches_kind("python3", "python3 ComfyUI/main.py --port 8188", ScriptKind::Sd));
        assert!(!proc_matches_kind("sd-server", "sd-server --port 8292", ScriptKind::Sd));
        assert!(!proc_matches_kind("python3", "python3 serve_saya.py --port 8292", ScriptKind::Sd));

        assert_eq!(detect_kind_from_content("sd-server --port 8292 -m flux.gguf"), Some(ScriptKind::Diffusers));
        assert_eq!(detect_kind_from_content("python3 serve_saya.py --port 8292"), Some(ScriptKind::Diffusers));
        assert_eq!(detect_kind_from_content("stable-diffusion-cli --port 8292"), Some(ScriptKind::Diffusers));
        assert_eq!(detect_kind_from_content("python3 ComfyUI/main.py --port 8188"), Some(ScriptKind::Sd));
    }

    #[test]
    fn test_parse_linux_proc_stat_pgrp_alive() {
        // 正常存活且 pgrp 命中（含带空格和括号的进程名）
        assert!(parse_linux_proc_stat_pgrp_alive(
            "4321 (llama server (1)) S 1 4000 4000 0 -1 4194304",
            4000
        ));
        // 僵尸进程 Z / 已死 X 必须视为不存活
        assert!(!parse_linux_proc_stat_pgrp_alive(
            "4321 (llama-server) Z 1 4000 4000 0 -1",
            4000
        ));
        assert!(!parse_linux_proc_stat_pgrp_alive(
            "4321 (llama-server) X 1 4000 4000 0 -1",
            4000
        ));
        // 属于其它进程组不命中
        assert!(!parse_linux_proc_stat_pgrp_alive(
            "4321 (llama-server) R 1 9999 9999 0 -1",
            4000
        ));
        // 畸形输出安全返回 false
        assert!(!parse_linux_proc_stat_pgrp_alive("malformed", 4000));
    }

    #[test]
    fn test_cmd_port_parses_short_equals_and_quoted() {
        assert_eq!(cmd_port("llama-server -p=8088 -m a.gguf").as_deref(), Some("8088"));
        assert_eq!(cmd_port("llama-server --port=\"08090\" -m a.gguf").as_deref(), Some("8090"));
        assert_eq!(cmd_port("llama-server -p 8091 -m a.gguf").as_deref(), Some("8091"));
        assert_eq!(cmd_port("llama-server --port 0 -m a.gguf"), None);
        assert_eq!(cmd_port("llama-server --port 99999 -m a.gguf"), None);
        assert_eq!(normalize_port_str(" 08092 "), "8092");
        assert_eq!(
            cmd_port("llama-server --port 8080 --port 8095 -m a.gguf").as_deref(),
            Some("8095")
        );
        assert_eq!(
            extract_cli_config_arg("python server.py --config /a.json --config /b.json").as_deref(),
            Some("/b.json")
        );
    }

    #[test]
    fn test_parse_linux_stat_starttime_skips_itrealvalue() {
        // comm 含空格和括号；field 21 (itrealvalue) = 0；field 22 (starttime) = 987654321
        let stat = "1234 (llama server (1)) S 1 1234 1234 0 -1 4194304 1234 0 0 0 100 50 0 0 20 0 8 0 987654321 1048576 256";
        assert_eq!(
            parse_linux_stat_starttime(stat).as_deref(),
            Some("987654321")
        );
        // 缺少第 22 字段时安全返回 None
        assert_eq!(
            parse_linux_stat_starttime("1234 (proc) S 1 1234 1234 0 -1"),
            None
        );
    }

    #[test]
    fn test_strip_win_extended_prefix() {
        assert_eq!(
            crate::script::strip_win_extended_prefix(r"\\?\UNC\Server\Share\model.gguf"),
            r"\\Server\Share\model.gguf"
        );
        assert_eq!(
            crate::script::strip_win_extended_prefix(r"\\?\unc\server\share\cfg.json"),
            r"\\server\share\cfg.json"
        );
        assert_eq!(
            crate::script::strip_win_extended_prefix(r"\\?\D:\models\qwen.gguf"),
            r"D:\models\qwen.gguf"
        );
        assert_eq!(
            crate::script::strip_win_extended_prefix("/opt/models/qwen.gguf"),
            "/opt/models/qwen.gguf"
        );
        assert_eq!(
            crate::script::strip_win_extended_prefix(r"C:\models\qwen.gguf"),
            r"C:\models\qwen.gguf"
        );
    }
}


