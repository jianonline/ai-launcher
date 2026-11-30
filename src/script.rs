//! 模型脚本扫描、解析与启停。

use std::path::{Path, PathBuf};

/// 脚本目录（相对可执行文件所在目录）
pub const SCRIPTS_DIR: &str = "scripts";

/// 当前平台优先的脚本扩展名（日志文件名等只要单值的场景用）。
pub fn script_ext() -> &'static str {
    script_exts()[0]
}

/// 当前平台可识别的脚本扩展名，按优先级排列。
/// Windows 只认 .bat：从 Linux 侧带过来的 .sh 已弃用，模型改用「模型库」直接管理。
pub fn script_exts() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        &["bat"]
    } else {
        &["sh"]
    }
}

/// 是否为 Windows。
pub fn is_windows() -> bool {
    cfg!(target_os = "windows")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScriptKind {
    Llama,
    Strata,
    Sd,
    Diffusers,
}

impl ScriptKind {
    pub fn label(&self) -> &'static str {
        match self {
            ScriptKind::Llama => "llama",
            ScriptKind::Strata => "strata",
            ScriptKind::Sd => "ComfyUI",
            ScriptKind::Diffusers => "SD",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "strata" => ScriptKind::Strata,
            "sd" | "saya" | "comfyui" => ScriptKind::Sd,
            "diffusers" => ScriptKind::Diffusers,
            _ => ScriptKind::Llama,
        }
    }
}

/// 各组默认端口：llama 8092，strata 8192，出图类（ComfyUI / SD）8292。
/// 脚本里没写 @port 时用它兜底，用户仍可在详情页改。
pub fn default_port(kind: ScriptKind) -> &'static str {
    match kind {
        ScriptKind::Llama => "8092",
        ScriptKind::Strata => "8192",
        ScriptKind::Sd | ScriptKind::Diffusers => "8292",
    }
}

/// 互斥分组：0 = 对话类（llama / strata 只能同时开一个），
/// 1 = 出图类（ComfyUI / SD 只能同时开一个）。
/// 两组之间互不影响——可以各跑一个。
/// 编号前缀：分类目录各自从 01 起编号，扁平列表里会重号，
/// 给非 llama 分类加一个字母前缀，左侧一眼能分清归属。
pub fn no_prefix(kind: ScriptKind) -> &'static str {
    match kind {
        ScriptKind::Llama => "",
        ScriptKind::Strata => "S",
        ScriptKind::Sd => "D",
        ScriptKind::Diffusers => "X",
    }
}

pub fn kind_group(kind: ScriptKind) -> u8 {
    match kind {
        ScriptKind::Llama | ScriptKind::Strata => 0,
        ScriptKind::Sd | ScriptKind::Diffusers => 1,
    }
}

#[derive(Clone)]
pub struct ModelScript {
    pub num: String,
    pub name: String,
    pub kind: ScriptKind,
    pub port: String,
    pub path: PathBuf,
    pub running: bool,
    pub loading: bool,
    pub model_files: Vec<String>,
}

impl ModelScript {
    pub fn details(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        v.push(("脚本".to_string(), self.path.display().to_string()));
        v.push(("编号".to_string(), self.num.clone()));
        v
    }
    /// 读取脚本全文（供调参页展示/编辑）。
    pub fn read_content(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap_or_default()
    }
    /// 写入脚本内容。
    pub fn write_content(&self, content: &str) -> std::io::Result<()> {
        std::fs::write(&self.path, content)
    }
    /// 日志文件路径（llama/sd 组写入 ~/.cache/ai-launcher/，saya 组在 saya-launcher）。
    pub fn log_path(&self) -> PathBuf {
        #[cfg(target_os = "windows")]
        let home = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        #[cfg(not(target_os = "windows"))]
        let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());

        let sep = std::path::MAIN_SEPARATOR;
        let dir = if self.kind == ScriptKind::Sd && self.name.contains("Saya") {
            format!("{}{}ai-launcher{}saya-launcher", home, sep, sep)
        } else {
            format!("{}{}ai-launcher", home, sep)
        };
        let fname = self.path.file_name().and_then(|n| n.to_str()).unwrap_or("x");
        let ext = format!(".{}", script_ext());
        PathBuf::from(dir).join(format!("{}.log", fname.trim_end_matches(&ext)))
    }

    /// 读日志时该看的那个文件：主日志，或主日志被旧实例占着时写出的备用日志
    /// （`<stem>.<pid>.log`），取修改时间最新的那份。
    ///
    /// 为什么需要它：ComfyUI/llama 冷启动要几十秒，这期间端口还没 listen、
    /// 旧实例却已经独占着主日志，用户再点一次启动就会拿到 os error 5（拒绝访问）。
    /// 这时我们改写到备用名，但如果日志页还咬住主日志，用户看到的就是上一次的旧输出，
    /// 看起来像「新实例没打日志 / 起来又停了」。
    pub fn log_actual_path(&self) -> PathBuf {
        let main = self.log_path();
        let Some(parent) = main.parent() else {
            return main;
        };
        let Some(stem) = main.file_stem().and_then(|n| n.to_str()) else {
            return main;
        };
        let mut best = main.clone();
        let mut best_time = std::fs::metadata(&main).and_then(|m| m.modified()).ok();
        if let Ok(rd) = std::fs::read_dir(parent) {
            for e in rd.flatten() {
                let p = e.path();
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !name.starts_with(stem) || !name.ends_with(".log") {
                    continue;
                }
                // 只认 `<stem>.<数字>.log`，别把别的脚本的日志认进来
                let mid = &name[stem.len()..name.len() - 4];
                if !(mid.len() > 1
                    && mid.starts_with('.')
                    && mid[1..].chars().all(|c| c.is_ascii_digit()))
                {
                    continue;
                }
                let t = e.metadata().and_then(|m| m.modified()).ok();
                if t.gt(&best_time) {
                    best_time = t;
                    best = p;
                }
            }
        }
        best
    }
}

/// 日志目录（脚本日志默认落在这里）。
pub fn log_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let home = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    #[cfg(not(target_os = "windows"))]
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());
    PathBuf::from(format!("{}{}ai-launcher", home, std::path::MAIN_SEPARATOR))
}

/// 清理 log_dir 下修改时间早于 days 天的 .log，返回删除个数。days=0 不清理。
pub fn prune_logs(days: u32) -> usize {
    if days == 0 {
        return 0;
    }
    let dir = log_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(days as u64 * 86400))
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    let mut n = 0usize;
    for en in entries.flatten() {
        let p = en.path();
        if p.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if let Ok(md) = en.metadata() {
            if md.is_file()
                && md.modified().map(|m| m < cutoff).unwrap_or(false)
                && std::fs::remove_file(&p).is_ok()
            {
                n += 1;
            }
        }
    }
    n
}

/// 手动清空：删掉 log_dir 下全部 .log，返回删除个数。
pub fn clear_logs() -> usize {
    let dir = log_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut n = 0usize;
    for en in entries.flatten() {
        let p = en.path();
        if p.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if en.metadata().map(|m| m.is_file()).unwrap_or(false) && std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    n
}

/// 用量累计的落盘文件：`<日志目录>/usage.json`。
/// 启动器重启后接着累计，只有手动「清空用量」才归零。
fn usage_store_path() -> PathBuf {
    log_dir().join("usage.json")
}

struct UsageState {
    /// 每个端口上一次读到的原始 /metrics 值（用于算增量；模型重启时值会回落）
    last: std::collections::HashMap<String, TokenUsage>,
    /// 累计总量（持久化）
    totals: TokenUsage,
}

static USAGE_STATE: std::sync::OnceLock<std::sync::Mutex<UsageState>> = std::sync::OnceLock::new();

fn usage_state() -> &'static std::sync::Mutex<UsageState> {
    USAGE_STATE.get_or_init(|| {
        std::sync::Mutex::new(UsageState {
            last: std::collections::HashMap::new(),
            totals: load_usage_totals(),
        })
    })
}

fn load_usage_totals() -> TokenUsage {
    let Ok(text) = std::fs::read_to_string(usage_store_path()) else {
        return TokenUsage::default();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return TokenUsage::default();
    };
    let get = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    TokenUsage {
        prompt: get("prompt"),
        cached: get("cached"),
        output: get("output"),
        draft: get("draft"),
        accepted: get("accepted"),
    }
}

fn save_usage_totals(t: &TokenUsage) {
    let path = usage_store_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let json = serde_json::json!({
        "prompt": t.prompt,
        "cached": t.cached,
        "output": t.output,
        "draft": t.draft,
        "accepted": t.accepted,
    });
    if let Ok(s) = serde_json::to_string_pretty(&json) {
        let _ = std::fs::write(&path, s);
    }
}

/// 读某端口的 /metrics，把「相对上次的增量」累加进持久总量，返回累计总量。
/// 端口没开返回 None（不做任何累加）。调用方应按秒级节流，不要每帧无节制调用。
pub fn usage_tick(port: &str) -> Option<TokenUsage> {
    let u = fetch_usage(port)?;
    let mut st = usage_state().lock().ok()?;
    let (dp, dc, dout, dd, da) = match st.last.get(port) {
        // 模型进程重启：指标回落，这一段整个算新增
        Some(p) if u.prompt < p.prompt || u.output < p.output => {
            (u.prompt, u.cached, u.output, u.draft, u.accepted)
        }
        Some(p) => (
            u.prompt.saturating_sub(p.prompt),
            u.cached.saturating_sub(p.cached),
            u.output.saturating_sub(p.output),
            u.draft.saturating_sub(p.draft),
            u.accepted.saturating_sub(p.accepted),
        ),
        // 第一次看到这个端口：从 0 开始记，这段也全算
        None => (u.prompt, u.cached, u.output, u.draft, u.accepted),
    };
    st.totals.prompt = st.totals.prompt.saturating_add(dp);
    st.totals.cached = st.totals.cached.saturating_add(dc);
    st.totals.output = st.totals.output.saturating_add(dout);
    st.totals.draft = st.totals.draft.saturating_add(dd);
    st.totals.accepted = st.totals.accepted.saturating_add(da);
    st.last.insert(port.to_string(), u);
    Some(st.totals.clone())
}

/// 把内存里的累计用量写盘（停止模型 / 退出启动器时调用）。
pub fn flush_usage() {
    if let Ok(st) = usage_state().lock() {
        save_usage_totals(&st.totals);
    }
}

/// 清空累计用量（保留每端口基线，之后只累加新增部分）。
pub fn clear_usage() {
    if let Ok(mut st) = usage_state().lock() {
        st.totals = TokenUsage::default();
        save_usage_totals(&st.totals);
    }
}

/// 从 llama-server 的 /metrics 读到的一次用量快照（该进程本次启动以来的累计）。
#[derive(Clone, Default)]
pub struct TokenUsage {
    pub prompt: u64,
    pub cached: u64,
    pub output: u64,
    pub draft: u64,
    pub accepted: u64,
}

/// 读一个端口的 /metrics（Prometheus 文本），解析累计 token。
/// 端口没开 / 未实现 metrics（HTTP 501）/ 解析失败时返回 None。
pub fn fetch_usage(port: &str) -> Option<TokenUsage> {
    let body = http_get(port, "/metrics")?;
    let mut u = TokenUsage::default();
    // 至少认出一条指标才算解析成功：空响应/HTML 错误页之类一律当失败
    let mut hit = false;
    for line in body.lines() {
        let line = line.trim();
        // 注释行（# HELP / # TYPE）和空行跳过
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let Some(name) = it.next() else { continue };
        // 没有值（例如 chunked 的分块长度行）直接跳过
        let Some(raw) = it.next() else { continue };
        // 值可能带小数点（0、123.0），一律 f64 解析后取整；解析不了说明不是指标行
        let Ok(v) = raw.parse::<f64>() else { continue };
        let v = v as u64;
        match name {
            "llamacpp:prompt_tokens_total" => u.prompt = v,
            "llamacpp:prompt_tokens_cached_total" => u.cached = v,
            "llamacpp:tokens_predicted_total" => u.output = v,
            "llamacpp:spec_decode_num_draft_tokens_total" => u.draft = v,
            "llamacpp:spec_decode_num_accepted_tokens_total" => u.accepted = v,
            // 其它指标（以及 chunked 编码残留的半截行）一律忽略
            _ => continue,
        }
        hit = true;
    }
    if hit {
        Some(u)
    } else {
        None
    }
}

/// 对本机端口发一个极简 HTTP GET，只返回 200 响应体；连不上/非 200 一律 None。
fn http_get(port: &str, path: &str) -> Option<String> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    let addr = format!("127.0.0.1:{}", port);
    let sock: SocketAddr = addr.parse().ok()?;
    // 端口没开时本机可能丢包而不是回 RST，所以必须带超时，不能裸 connect
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_millis(500)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(800)))
        .ok()?;
    // 写也设个上限，避免对端不读时卡住调用线程
    stream
        .set_write_timeout(Some(Duration::from_millis(800)))
        .ok()?;

    let req = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        path, port
    );
    stream.write_all(req.as_bytes()).ok()?;

    // 对端不一定按 Connection: close 收尾，读超时后 read_to_end 会返回 Err，
    // 但已经读到的字节仍留在 buf 里，所以这里忽略错误、只看 buf。
    let mut buf = Vec::new();
    let _ = stream.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);

    // 只认 200：501（未实现 metrics）等一律判失败
    if !(text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200")) {
        return None;
    }
    // 头体分隔固定是 CRLFCRLF，取体；可能带 chunked 编码，交给上层按行过滤
    let (_, body) = text.split_once("\r\n\r\n")?;
    Some(body.to_string())
}

/// 操作记录文件（启动/停止/失败等消息的落盘版，按保留天数管理）。
pub fn ops_log_path() -> PathBuf {
    log_dir().join("ops.log")
}

/// 本地「YYYY-MM-DD HH:MM:SS」时间戳。
pub fn now_stamp() -> String {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        String::new()
    }
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// days 天前的本地日期（YYYY-MM-DD），用于按行过滤旧操作记录。
fn cutoff_day(days: u32) -> String {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        let (mut y, mut m, mut d) = (st.wYear as i64, st.wMonth as u32, st.wDay as u32);
        for _ in 0..days {
            if d > 1 {
                d -= 1;
            } else if m > 1 {
                m -= 1;
                d = days_in_month(y, m);
            } else {
                y -= 1;
                m = 12;
                d = 31;
            }
        }
        format!("{:04}-{:02}-{:02}", y, m, d)
    }
    #[cfg(not(target_os = "windows"))]
    {
        String::new()
    }
}

/// 追加一条操作记录（单行，带时间戳）。
pub fn append_ops_log(msg: &str) {
    let line = format!(
        "{} | {}\n",
        now_stamp(),
        msg.replace('\r', " ").replace('\n', " ")
    );
    let _ = std::fs::create_dir_all(log_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ops_log_path())
    {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
}

/// 读取操作记录，剔除早于 days 天的行（days=0 不剔除）并回写文件。
pub fn load_ops_log(days: u32) -> Vec<String> {
    let path = ops_log_path();
    let Ok(s) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let cutoff = if days == 0 { String::new() } else { cutoff_day(days) };
    let mut out = Vec::new();
    let mut dropped = false;
    for line in s.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !cutoff.is_empty() && line.len() >= 10 && &line[..10] < cutoff.as_str() {
            dropped = true;
            continue;
        }
        out.push(line.to_string());
    }
    if dropped {
        let content: String = out.iter().map(|l| format!("{}\n", l)).collect();
        let _ = std::fs::write(&path, content);
    }
    out
}

/// 扫描 scripts 目录，解析所有模型脚本。
/// 脚本按引擎分类存放的子目录名。
pub fn kind_dir(kind: ScriptKind) -> &'static str {
    match kind {
        ScriptKind::Llama => "llama",
        ScriptKind::Strata => "strata",
        ScriptKind::Sd => "comfyui",
        ScriptKind::Diffusers => "sd",
    }
}

/// 全部脚本子目录（顺序固定，扫描和迁移都用它）。
pub fn kind_dirs() -> [&'static str; 4] {
    ["llama", "strata", "comfyui", "sd"]
}

/// 把 scripts/ 根目录下平铺的脚本，按 @kind 挪进对应子目录。
///
/// 幂等：根目录没有脚本就什么都不做。返回挪动的个数。
/// 只在启动时调一次——之后新导入的脚本直接落到子目录，不会再堆在根上。
pub fn migrate_flat_scripts() -> usize {
    let dir = scripts_dir();
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return 0,
    };
    let mut moved = 0;
    for e in entries.filter_map(|x| x.ok()) {
        let path = e.path();
        if !path.is_file() {
            continue;
        }
        // 两个平台的扩展名都认：Windows 上也要把遗留的 .sh 一起归位，
        // 否则 scripts/ 根目录永远躺着几十个用不上的文件
        let is_script = path
            .extension()
            .and_then(|x| x.to_str())
            .map(|x| ["bat", "sh"].iter().any(|s| s.eq_ignore_ascii_case(x)))
            .unwrap_or(false);
        if !is_script {
            continue;
        }
        // 文件名不以两位数字开头的（README 之类）不动
        let name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };
        let num: String = name.chars().take(2).collect();
        if num.len() != 2 || !num.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let kind = parse_meta(&content, "@kind")
            .as_deref()
            .map(ScriptKind::from_str)
            .unwrap_or(ScriptKind::Llama);
        let sub = dir.join(kind_dir(kind));
        if std::fs::create_dir_all(&sub).is_err() {
            continue;
        }
        let dest = sub.join(&name);
        if dest.exists() {
            continue; // 目标已有同名文件，不动手，免得覆盖用户的东西
        }
        if std::fs::rename(&path, &dest).is_ok() {
            moved += 1;
        }
    }
    moved
}

pub fn scan_scripts() -> Vec<ModelScript> {
    let dir = scripts_dir();
    let mut out = Vec::new();
    // 根目录 + 四个分类子目录。只扫一层，不动 .lan 这类隐藏目录。
    let mut scan_dirs: Vec<PathBuf> = vec![dir.clone()];
    for k in kind_dirs() {
        scan_dirs.push(dir.join(k));
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    for d in &scan_dirs {
        let Ok(entries) = std::fs::read_dir(d) else {
            continue;
        };
        for e in entries.filter_map(|x| x.ok()) {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let ok = p
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| script_exts().iter().any(|s| s.eq_ignore_ascii_case(x)))
                .unwrap_or(false);
            if ok {
                paths.push(p);
            }
        }
    }
    paths.sort();
    // 去重按「相对 scripts/ 的路径（去掉扩展名）」：
    // 同一目录下的 .bat/.sh 只留排序在前的（.bat 先），但不同子目录里各自的 01 号可以并存。
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    paths.retain(|p| {
        let rel = p.strip_prefix(&dir).unwrap_or(p);
        let key = rel
            .with_extension("")
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        seen.insert(key)
    });

    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // 只处理 NN-xxx.sh / NN-xxx.bat 格式（两位数字开头）
        let num: String = name.chars().take(2).collect();
        if num.len() != 2 || !num.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        // 解析元数据
        let kind = parse_meta(&content, "@kind")
            .as_deref()
            .map(ScriptKind::from_str)
            .unwrap_or(ScriptKind::Llama);
        let label = parse_meta(&content, "@name").unwrap_or_else(|| {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
            stem.get(3..).unwrap_or(stem).trim().to_string()
        });
        let port = parse_port(&content).unwrap_or_else(|| default_port(kind).to_string());
        let model_files = extract_model_files(&content);
        out.push(ModelScript {
            num,
            name: label,
            kind,
            port,
            path,
            running: false,
            loading: false,
            model_files,
        });
    }
    out
}


static SCRIPTS_DIR_CACHE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 缓存版：设置页每帧都要显示数据目录，原实现每次调用都要做一串
/// `is_dir()` 探测甚至 `create_dir_all()`，白白吃系统调用。
/// 局域网共享开关：开启时服务监听 0.0.0.0（局域网可连），关闭时只听 127.0.0.1。
/// 用全局量而不是往每个函数签名里加参数——启动路径太多，容易漏一处。
static LAN_SHARE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_lan_share(on: bool) {
    LAN_SHARE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn lan_share() -> bool {
    LAN_SHARE.load(std::sync::atomic::Ordering::Relaxed)
}

/// 传给脚本/引擎的监听地址。
/// 每个条目这次实际用的端口（局域网共享时是 8090/8091）。
/// ComfyUI 的启动入口：返回 (python 可执行文件, main.py 完整路径)
///
/// 便携版是 `<root>\python_embeded\python.exe` + `<root>\ComfyUI\main.py`；
/// 也有人直接选 ComfyUI 本体目录，那时 main.py 就在 root 下。
pub fn comfy_entry(root: &str) -> (String, String) {
    let r = root.trim().trim_end_matches(|c| c == '/' || c == '\\').to_string();
    let sep = std::path::MAIN_SEPARATOR;
    let main_in_sub = format!("{}{}ComfyUI{}main.py", r, sep, sep);
    let main_in_root = format!("{}{}main.py", r, sep);
    let main = if std::path::Path::new(&main_in_sub).is_file() {
        main_in_sub
    } else if std::path::Path::new(&main_in_root).is_file() {
        main_in_root
    } else {
        main_in_sub
    };
    let py_embedded = format!("{}{}python_embeded{}python.exe", r, sep, sep);
    let py = if std::path::Path::new(&py_embedded).is_file() {
        py_embedded
    } else if cfg!(windows) {
        "python".to_string()
    } else {
        "python3".to_string()
    };
    (py, main)
}

/// 生成 ComfyUI 启动脚本正文（纯函数，方便单测）
pub fn render_comfy_script(root: &str, num: &str) -> String {
    let (py, main) = comfy_entry(root);
    let name = "出图-ComfyUI";
    if cfg!(windows) {
        format!(
"@echo off\r\nchcp 65001 >nul\r\nrem @num {num}\r\nrem @name {name}\r\nrem @kind comfyui\r\nrem @port 8292\r\nrem @note 由「设置 - ComfyUI 路径」自动生成，端口和参数在详情页改\r\n\r\nset \"WORK_DIR={root}\"\r\nset \"PORT=8292\"\r\ncd /d \"%WORK_DIR%\"\r\n\"{py}\" -s \"{main}\" --port %PORT%\r\n"
        )
    } else {
        format!(
"#!/usr/bin/env bash\n# @num {num}\n# @name {name}\n# @kind comfyui\n# @port 8292\n# @note 由「设置 - ComfyUI 路径」自动生成\n\nWORK_DIR=\"{root}\"\nPORT=8292\ncd \"$WORK_DIR\" || exit 1\n\"{py}\" -s \"{main}\" --port \"$PORT\"\n"
        )
    }
}

/// 指定了 ComfyUI 目录后，如果列表里还没有出图类脚本，就自动生成一个
///
/// 已经有 `kind == Sd` 的条目就不动（避免重复生成，也避免覆盖用户改过的端口）。
pub fn ensure_comfy_script(
    root: &str,
    all: &[ModelScript],
) -> std::io::Result<Option<std::path::PathBuf>> {
    if root.trim().is_empty() {
        return Ok(None);
    }
    if all.iter().any(|s| s.kind == ScriptKind::Sd) {
        return Ok(None);
    }
    let dir = scripts_dir().join(kind_dir(ScriptKind::Sd));
    std::fs::create_dir_all(&dir)?;
    // 编号优先用 20（出图类惯例），被占就往后找
    let used: Vec<String> = all.iter().map(|s| s.num.clone()).collect();
    let mut num = String::from("99");
    for n in 20..=99 {
        let c = format!("{:02}", n);
        if !used.iter().any(|u| u == &c) {
            num = c;
            break;
        }
    }
    let file = if cfg!(windows) {
        format!("{}-出图-ComfyUI.bat", num)
    } else {
        format!("{}-出图-ComfyUI.sh", num)
    };
    let path = dir.join(file);
    std::fs::write(&path, render_comfy_script(root, &num))?;
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    Ok(Some(path))
}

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

fn save_overrides(g: &std::collections::HashMap<String, String>) {
    let p = overrides_file();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(t) = serde_json::to_string_pretty(g) {
        let _ = std::fs::write(&p, t);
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
    if let Ok(mut g) = launch_marks().lock() {
        g.insert(key.to_string(), std::time::Instant::now());
    }
}

pub fn clear_launch_mark(key: &str) {
    if let Ok(mut g) = launch_marks().lock() {
        g.remove(key);
    }
}

/// 4 秒内点过启动 → 认为还在起，直接挡掉重复启动。
pub fn launch_in_flight(key: &str) -> bool {
    launch_marks()
        .lock()
        .ok()
        .and_then(|g| {
            g.get(key)
                .map(|t| t.elapsed() < std::time::Duration::from_secs(4))
        })
        .unwrap_or(false)
}

/// 启动记录：脚本 key → 启动它的 cmd 进程 pid。
///
/// 「端口在监听」不等于「这个条目在跑」：8091 上只有一个 ComfyUI，但 D01/D02
/// 都记着 8091 的端口覆盖。光凭覆盖记录去认领，会变成「点 D02、结果 D01 变绿」。
/// 只有真正点过启动、并且那个 cmd 进程还活着，才算这个脚本认领了这个端口。
static LAUNCH_PIDS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, u32>>,
> = std::sync::OnceLock::new();

fn launch_pids_file() -> std::path::PathBuf {
    scripts_dir()
        .parent()
        .map(|p| p.join("launch_pids.json"))
        .unwrap_or_else(|| std::path::PathBuf::from("launch_pids.json"))
}

fn load_launch_pids() -> std::collections::HashMap<String, u32> {
    std::fs::read_to_string(launch_pids_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_launch_pids(g: &std::collections::HashMap<String, u32>) {
    if let Ok(t) = serde_json::to_string_pretty(g) {
        let _ = std::fs::write(launch_pids_file(), t);
    }
}

fn launch_pids() -> &'static std::sync::Mutex<std::collections::HashMap<String, u32>> {
    LAUNCH_PIDS.get_or_init(|| std::sync::Mutex::new(load_launch_pids()))
}

pub fn record_launch_pid(key: &str, pid: u32) {
    if let Ok(mut g) = launch_pids().lock() {
        g.insert(key.to_string(), pid);
        save_launch_pids(&g);
    }
}

pub fn clear_launch_pid(key: &str) {
    if let Ok(mut g) = launch_pids().lock() {
        if g.remove(key).is_some() {
            save_launch_pids(&g);
        }
    }
}

/// 这个脚本当初起的 cmd 还活着吗？活着才认领它占着的端口。
pub fn launch_pid_alive(key: &str) -> bool {
    let pid = match launch_pids().lock() {
        Ok(g) => match g.get(key) {
            Some(p) => *p,
            None => return false,
        },
        Err(_) => return false,
    };
    pid_alive_cached(pid)
}

fn pid_alive_cached(pid: u32) -> bool {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<(std::time::Instant, std::collections::HashMap<u32, bool>)>,
    > = std::sync::OnceLock::new();
    let now = std::time::Instant::now();
    let c = CACHE.get_or_init(|| std::sync::Mutex::new((now, Default::default())));
    if let Ok(g) = c.lock() {
        // 2 秒内同一个 pid 只查一次：refresh 每帧都会问，但 tasklist 不能每帧 spawn。
        if now.duration_since(g.0) < std::time::Duration::from_millis(2000) {
            if let Some(v) = g.1.get(&pid) {
                return *v;
            }
        }
    }
    let alive = pid_alive(pid);
    if let Ok(mut g) = c.lock() {
        g.0 = now;
        g.1.insert(pid, alive);
    }
    alive
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        // 直接内核查询，不再 spawn tasklist（每次 30–100ms，主线程刷新时同样会卡）。
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            CloseHandle(h);
            true
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::path::Path::new(&format!("/proc/{}", pid)).exists()
    }
}

/// 90 秒内点过启动：cmd /c 会一直等到 python 退出，这段等待期该显示「加载中」。
pub fn launch_recent(key: &str) -> bool {
    launch_marks()
        .lock()
        .ok()
        .and_then(|g| {
            g.get(key)
                .map(|t| t.elapsed() < std::time::Duration::from_secs(90))
        })
        .unwrap_or(false)
}

pub fn script_key(s: &ModelScript) -> String {
    s.path.to_string_lossy().to_string()
}

pub fn set_port_override(key: &str, port: &str) {
    if let Ok(mut g) = overrides().lock() {
        g.insert(key.to_string(), port.to_string());
        save_overrides(&g);
    }
}

pub fn clear_port_override(key: &str) {
    if let Ok(mut g) = overrides().lock() {
        g.remove(key);
        save_overrides(&g);
    }
}

pub fn port_override_for(key: &str) -> Option<String> {
    overrides().lock().ok().and_then(|g| g.get(key).cloned())
}

pub fn lan_host() -> &'static str {
    if lan_share() {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    }
}

pub fn scripts_dir() -> PathBuf {
    SCRIPTS_DIR_CACHE.get_or_init(compute_scripts_dir).clone()
}

fn compute_scripts_dir() -> PathBuf {
    // 1. 环境变量优先（可手动指定）
    if let Ok(dir) = std::env::var("AI_SCRIPTS_DIR") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return p;
        }
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    let exe_dir = exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    // 2. 绿色软件：exe 同级的 scripts/ 就是数据目录，整个文件夹拷走即可搬家
    let portable = exe_dir.join(SCRIPTS_DIR);
    if portable.is_dir() {
        return portable;
    }
    // 3. 开发布局：从 exe 上一级开始向上找含 scripts/ 的目录
    //    （cargo 的 target/release 往上会回到仓库根）
    let mut cur = exe_dir.parent().map(|p| p.to_path_buf());
    while let Some(dir) = cur {
        let cand = dir.join(SCRIPTS_DIR);
        if cand.is_dir() {
            return cand;
        }
        cur = dir.parent().map(|p| p.to_path_buf());
    }
    // 4. 绿色软件（首次）：exe 旁边当场建一个，数据跟着程序走。
    //    旧版本把数据放在 %LOCALAPPDATA%\ai-launcher，这里顺手抄一份过来。
    if std::fs::create_dir_all(&portable).is_ok() {
        migrate_legacy_data(&portable);
        return portable;
    }
    // 5. 兜底：exe 所在目录不可写（比如装在 Program Files）才退到 appdata
    #[cfg(target_os = "windows")]
    {
        for var in ["LOCALAPPDATA", "APPDATA"] {
            if let Ok(base) = std::env::var(var) {
                let p = PathBuf::from(base).join("ai-launcher").join(SCRIPTS_DIR);
                if p.is_dir() || std::fs::create_dir_all(&p).is_ok() {
                    return p;
                }
            }
        }
    }
    // 6. 兜底：当前工作目录 + 常见项目根
    for base in [".", "/mnt/raid0/AI", "../..", "../../.."] {
        let p = PathBuf::from(base).join(SCRIPTS_DIR);
        if p.is_dir() {
            return p;
        }
    }
    // 7. 最后：exe 旁边（绝对路径，保证 copy 一定能落地）
    let p = exe_dir.join(SCRIPTS_DIR);
    let _ = std::fs::create_dir_all(&p);
    p
}

/// 老版本的数据目录是 `%LOCALAPPDATA%\ai-launcher`；切成绿色模式后首次在
/// exe 旁边新建 scripts/ 时，把旧数据复制一份过来（只复制不删，带标记文件防重复）。
#[cfg(target_os = "windows")]
fn migrate_legacy_data(portable: &std::path::Path) {
    let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return;
    };
    let legacy = base.join("ai-launcher");
    if !legacy.is_dir() {
        return;
    }
    let marker = portable.join(".migrated-from-appdata");
    if marker.exists() {
        return;
    }
    let root = portable.parent().unwrap_or(portable);
    for name in ["models.json", "config.json"] {
        let src = legacy.join(name);
        let dst = root.join(name);
        if src.is_file() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
    if let Ok(rd) = std::fs::read_dir(legacy.join(SCRIPTS_DIR)) {
        for e in rd.flatten() {
            let src = e.path();
            if !src.is_file() {
                continue;
            }
            let dst = portable.join(e.file_name());
            if !dst.exists() {
                let _ = std::fs::copy(&src, &dst);
            }
        }
    }
    let _ = std::fs::write(&marker, "migrated from %LOCALAPPDATA%\\ai-launcher\n");
}

#[cfg(not(target_os = "windows"))]
fn migrate_legacy_data(_portable: &std::path::Path) {}

fn parse_meta(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let mut line = line.trim();
        // .bat 注释前缀：rem / REM / ::，语义等同 .sh 的 #
        if let Some(rest) = line
            .strip_prefix("rem ")
            .or_else(|| line.strip_prefix("REM "))
            .or_else(|| line.strip_prefix("Rem "))
        {
            line = rest.trim();
        } else if let Some(rest) = line.strip_prefix("::") {
            line = rest.trim();
        }
        let line = line.trim_start_matches('#').trim();
        if let Some(rest) = line.strip_prefix(key) {
            return Some(rest.trim().to_string());
        }
    }
    None
}

fn parse_port(content: &str) -> Option<String> {
    // 优先读 @port 元数据
    if let Some(p) = parse_meta(content, "@port") {
        if p.chars().all(|c| c.is_ascii_digit()) {
            return Some(p);
        }
    }
    // 找 PORT=xxx（兼容 .sh 的 PORT=8092 和 .bat 的 set "PORT=8292"）
    if let Some(v) = extract_var(content, "PORT") {
        // 处理 ${SAYA_PORT:-8081} 这种
        if v.contains(":-") {
            if let Some(start) = v.rfind(":-") {
                let num = v[start + 2..].trim_matches('}');
                if num.chars().all(|c| c.is_ascii_digit()) {
                    return Some(num.to_string());
                }
            }
        } else if v.chars().all(|c| c.is_ascii_digit()) {
            return Some(v.to_string());
        }
    }
    None
}

/// 提取变量值，兼容两种格式：
///   .sh:  `VAR=value` 或 `VAR="value"`
///   .bat: `set "VAR=value"` 或 `set VAR=value`
fn extract_var(content: &str, var: &str) -> Option<String> {
    for line in content.lines() {
        let line = line.trim();
        // .bat: set "VAR=value" / set VAR=value
        if line.starts_with("set ") || line.starts_with("SET ") {
            let rest = line[4..].trim();
            let rest = rest.trim_start_matches('"');
            if let Some(stripped) = rest.strip_prefix(var) {
                let after = stripped.trim_start();
                if after.starts_with('=') {
                    let v = after[1..].trim();
                    let v = v.trim_matches('"').trim_matches('\'');
                    return Some(v.to_string());
                }
            }
        }
        // .sh: VAR=value
        if line.starts_with(var) {
            let rest = &line[var.len()..];
            if rest.starts_with('=') {
                let v = rest[1..].trim().trim_matches('"').trim_matches('\'');
                return Some(v.to_string());
            }
        }
    }
    None
}

fn extract_model_files(content: &str) -> Vec<String> {
    let mut files = Vec::new();
    for key in ["MODEL", "MMPROJ", "MTP", "DIFFUSION", "LLM", "VAE", "LORA_FILE"] {
        if let Some(v) = extract_var(content, key) {
            if let Some(name) = Path::new(&v).file_name().and_then(|n| n.to_str()) {
                if name.ends_with(".gguf") || name.ends_with(".safetensors") || name.ends_with(".bin") {
                    files.push(name.to_string());
                }
            }
        }
    }
    files
}

/// 判断脚本运行状态：返回 (running, loading)。
/// running = 端口已监听且模型指纹命中；loading = 进程在跑但端口还没就绪。
/// 进程快照里是否有某个可执行文件在跑（比较 "名字|命令行" 的名字段）。
/// 进程行统一格式：Windows/Linux 都是 "PID|Name|CommandLine"；
/// 个别兜底路径（tasklist CSV）没有 PID，退化成 "Name|CommandLine"。
/// Windows 上把裸命令名换成 System32 下的绝对路径。
/// GUI 进程（尤其从资源管理器/其他启动器拉起时）的 PATH 未必含 System32，
/// 裸名找不到会让端口检测静默失败——表现就是明明在跑却显示「已停止」。
fn sys_tool(name: &str) -> String {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        format!("{}\\System32\\{}.exe", root, name)
    } else {
        name.to_string()
    }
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

/// 端口上的 LISTENING 进程：(PID, 进程名)。
pub fn port_proc(port: &str) -> Option<(u32, String)> {
    let needle = format!(":{}", port);
    if cfg!(windows) {
        let out = crate::proc::hidden("netstat").args(["-ano"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let pid = text
            .lines()
            .find(|l| l.contains(&needle) && l.contains("LISTENING"))
            .and_then(|l| l.split_whitespace().last())
            .and_then(|p| p.parse::<u32>().ok())?;
        let tl = crate::proc::hidden("tasklist")
            .args(["/FI", &format!("PID eq {}", pid), "/FO", "CSV", "/NH"])
            .output()
            .ok()?;
        let t = String::from_utf8_lossy(&tl.stdout);
        let name = t
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"')
            .to_string();
        Some((pid, name))
    } else {
        let out = crate::proc::hidden("ss").args(["-ltnp"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().find(|l| l.contains(&format!("{} ", needle)))?;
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
fn cmd_port(cmd: &str) -> Option<String> {
    let t: Vec<&str> = cmd.split_whitespace().collect();
    for (i, w) in t.iter().enumerate() {
        if *w == "--port" || *w == "-p" {
            return t.get(i + 1).map(|s| s.trim_matches('"').to_string());
        }
        if let Some(rest) = w.strip_prefix("--port=") {
            return Some(rest.trim_matches('"').to_string());
        }
    }
    None
}

pub fn port_owned_by_kind(port: &str, kind: ScriptKind, procs: &str) -> bool {
    let Some((pid, name)) = port_proc(port) else {
        return true;
    };
    let cmd = procs
        .lines()
        .find(|l| {
            l.split('|')
                .next()
                .and_then(|p| p.trim().parse::<u32>().ok())
                == Some(pid)
        })
        .map(|l| l.splitn(3, '|').nth(2).unwrap_or(""))
        .unwrap_or("");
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
        ScriptKind::Diffusers => low.starts_with("sd-server") || low == "sd.exe" || low == "sd",
        ScriptKind::Sd => {
            let is_py = low.starts_with("python") || low.starts_with("pythonw");
            let c = cmd.to_lowercase();
            is_py && (c.contains("comfyui") || c.contains("main.py"))
        }
    }
}

/// ComfyUI 的启动优化参数。这些是 main.py 自己的参数（--help 实测于 0.45.2），
/// 和 llama-server 那套完全无关，所以单独一套结构、单独一页 UI。
#[derive(Clone, Default)]
pub struct ComfyParams {
    /// "" | highvram | lowvram | novram | gpu-only | cpu
    pub vram: String,
    /// 预留显存（GB），空 = 默认
    pub reserve: String,
    /// "" | split | quad | pytorch | sage | flash | ck
    pub attention: String,
    /// "" | ram | none | high | classic
    pub cache: String,
    /// "" | fp16 | fp32 | bf16 | cpu
    pub vae: String,
    /// "" | none | auto | latent2rgb | taesd
    pub preview: String,
    /// "" | on | off
    pub cuda_malloc: String,
    pub fast: bool,
    pub no_smart_memory: bool,
    pub no_auto_launch: bool,
    pub async_offload: bool,
    /// 原样追加的其他参数
    pub extra: String,
}

impl ComfyParams {
    pub fn to_args(&self) -> String {
        let mut v: Vec<String> = Vec::new();
        match self.vram.as_str() {
            "highvram" => v.push("--highvram".into()),
            "lowvram" => v.push("--lowvram".into()),
            "novram" => v.push("--novram".into()),
            "gpu-only" => v.push("--gpu-only".into()),
            "cpu" => v.push("--cpu".into()),
            _ => {}
        }
        if !self.reserve.trim().is_empty() {
            v.push(format!("--reserve-vram {}", self.reserve.trim()));
        }
        if !self.attention.is_empty() {
            v.push(format!("--use-{}-attention", self.attention));
        }
        match self.cache.as_str() {
            "ram" => v.push("--cache-ram".into()),
            "none" => v.push("--cache-none".into()),
            "high" => v.push("--high-ram".into()),
            "classic" => v.push("--cache-classic".into()),
            _ => {}
        }
        match self.vae.as_str() {
            "fp16" => v.push("--fp16-vae".into()),
            "fp32" => v.push("--fp32-vae".into()),
            "bf16" => v.push("--bf16-vae".into()),
            "cpu" => v.push("--cpu-vae".into()),
            _ => {}
        }
        if !self.preview.is_empty() {
            v.push(format!("--preview-method {}", self.preview));
        }
        match self.cuda_malloc.as_str() {
            "on" => v.push("--cuda-malloc".into()),
            "off" => v.push("--disable-cuda-malloc".into()),
            _ => {}
        }
        if self.fast {
            v.push("--fast".into());
        }
        if self.no_smart_memory {
            v.push("--disable-smart-memory".into());
        }
        if self.no_auto_launch {
            v.push("--disable-auto-launch".into());
        }
        if self.async_offload {
            v.push("--async-offload".into());
        }
        let extra = self.extra.trim();
        if !extra.is_empty() {
            v.push(extra.to_string());
        }
        v.join(" ")
    }

    /// 从已有参数串反推（打开调参页时用）。
    pub fn from_args(args: &str) -> Self {
        let mut p = ComfyParams::default();
        let toks: Vec<&str> = args.split_whitespace().collect();
        let mut i = 0;
        while i < toks.len() {
            let t = toks[i];
            match t {
                "--highvram" => p.vram = "highvram".into(),
                "--lowvram" => p.vram = "lowvram".into(),
                "--novram" => p.vram = "novram".into(),
                "--gpu-only" => p.vram = "gpu-only".into(),
                "--cpu" => p.vram = "cpu".into(),
                "--reserve-vram" => {
                    if let Some(v) = toks.get(i + 1) {
                        p.reserve = v.to_string();
                        i += 1;
                    }
                }
                "--cache-ram" => p.cache = "ram".into(),
                "--cache-none" => p.cache = "none".into(),
                "--high-ram" => p.cache = "high".into(),
                "--cache-classic" => p.cache = "classic".into(),
                "--fp16-vae" => p.vae = "fp16".into(),
                "--fp32-vae" => p.vae = "fp32".into(),
                "--bf16-vae" => p.vae = "bf16".into(),
                "--cpu-vae" => p.vae = "cpu".into(),
                "--preview-method" => {
                    if let Some(v) = toks.get(i + 1) {
                        p.preview = v.to_string();
                        i += 1;
                    }
                }
                "--cuda-malloc" => p.cuda_malloc = "on".into(),
                "--disable-cuda-malloc" => p.cuda_malloc = "off".into(),
                "--fast" => p.fast = true,
                "--disable-smart-memory" => p.no_smart_memory = true,
                "--disable-auto-launch" => p.no_auto_launch = true,
                "--async-offload" => p.async_offload = true,
                other => {
                    if let Some(rest) = other.strip_prefix("--use-") {
                        if let Some(a) = rest.strip_suffix("-attention") {
                            p.attention = a.to_string();
                        }
                    } else if other.starts_with("--")
                        && other != "--port"
                        && other != "--listen"
                    {
                        p.extra.push_str(other);
                        p.extra.push(' ');
                    }
                }
            }
            i += 1;
        }
        p.extra = p.extra.trim().to_string();
        p
    }
}

/// 把额外参数塞进启动行（含 main.py 的那一行），其余行不动。
fn inject_extra_args(content: &str, extra: &str) -> String {
    let extra = extra.trim();
    if extra.is_empty() {
        return content.to_string();
    }
    let mut out = String::with_capacity(content.len() + extra.len() + 2);
    for (i, line) in content.lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let t = line.trim_start();
        let is_call = !t.starts_with("rem")
            && !t.starts_with("::")
            && (line.contains("main.py")
                || (line.contains("%STRATA%") && line.contains("launch")));
        if is_call {
            out.push_str(line.trim_end());
            out.push(' ');
            out.push_str(extra);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// 脚本里引用了已经不存在的引擎路径（把 llama.cpp / ComfyUI / strata 搬了家之后最常见）。
#[derive(Clone, Debug)]
pub struct PathIssue {
    /// 脚本文件名
    pub file: String,
    /// 脚本里写的、现在已经不存在的路径
    pub path: String,
    /// 归到哪个引擎：llama / sd / comfy / strata
    pub engine: String,
    /// 设置页里那个引擎的当前路径
    pub fix_to: String,
}

/// 从文本里抠出形如 `X:\...` 的绝对路径（Windows 盘符路径）。
fn abs_paths(text: &str) -> Vec<String> {
    let cs: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i + 2 < cs.len() {
        let c = cs[i];
        let is_drive = (c.is_ascii_alphabetic() || c.is_ascii_digit())
            && cs[i + 1] == ':'
            && (cs[i + 2] == '\\' || cs[i + 2] == '/');
        // 排除 `http://` 之类：前一个字符不能是字母（否则是协议名的一部分）
        let prev_ok = i == 0 || !cs[i - 1].is_alphanumeric();
        if is_drive && prev_ok {
            let mut j = i;
            while j < cs.len() {
                let d = cs[j];
                if matches!(
                    d,
                    '"' | '<' | '>' | '|' | '*' | '?' | '\n' | '\r' | '%' | ')' | '(' | ';' | ' '
                ) {
                    break;
                }
                j += 1;
            }
            let p: String = cs[i..j].iter().collect();
            let p = p.trim_end_matches(['\\', '/']).to_string();
            if p.len() > 3 {
                out.push(p);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out.sort();
    out.dedup();
    out
}

/// 扫所有脚本，找出引用了「不存在的引擎路径」的地方。
pub fn check_script_paths(
    scripts: &[ModelScript],
    llama: &str,
    sd: &str,
    comfy: &str,
    strata: &str,
) -> Vec<PathIssue> {
    let rules: [(&str, &str, &[&str]); 4] = [
        ("llama", llama.trim(), &["llama-server", "llama.cpp", "\\llama\\", "/llama/"]),
        ("sd", sd.trim(), &["sd-server", "stable-diffusion"]),
        ("comfy", comfy.trim(), &["comfyui"]),
        ("strata", strata.trim(), &["strata"]),
    ];
    let mut out: Vec<PathIssue> = Vec::new();
    for s in scripts {
        let content = match std::fs::read_to_string(&s.path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        for path in abs_paths(&content) {
            if std::path::Path::new(&path).exists() {
                continue;
            }
            let low = path.to_ascii_lowercase();
            for (engine, target, keys) in rules {
                if target.is_empty() {
                    continue;
                }
                if !keys.iter().any(|k| low.contains(k)) {
                    continue;
                }
                if low.contains(&target.to_ascii_lowercase()) {
                    continue; // 已经是新路径了，只是里面的文件缺失，不归这里管
                }
                out.push(PathIssue {
                    file: s.name.clone(),
                    path: path.clone(),
                    engine: engine.to_string(),
                    fix_to: target.to_string(),
                });
                break;
            }
        }
    }
    out
}

/// 按 check_script_paths 的结果改脚本：把失效路径换成设置里的新路径。
/// 保留原来的换行风格（.bat 必须 CRLF），并先写一份 .bak。
pub fn fix_script_paths(s: &ModelScript, issues: &[PathIssue]) -> std::io::Result<usize> {
    let content = std::fs::read_to_string(&s.path)?;
    let mut fixed = content.clone();
    let mut n = 0usize;
    for it in issues {
        if it.file != s.name {
            continue;
        }
        let to = if it.path.contains('/') {
            it.fix_to.replace('\\', "/")
        } else {
            it.fix_to.clone()
        };
        if fixed.contains(&it.path) {
            fixed = fixed.replace(&it.path, &to);
            n += 1;
        }
    }
    if n == 0 {
        return Ok(0);
    }
    let bak = s.path.with_extension("bak");
    let _ = std::fs::copy(&s.path, &bak);
    let crlf = content.contains("\r\n");
    let mut out = String::new();
    for line in fixed.replace("\r\n", "\n").lines() {
        out.push_str(line);
        out.push_str(if crlf { "\r\n" } else { "\n" });
    }
    std::fs::write(&s.path, out)?;
    Ok(n)
}

pub fn run_state(s: &ModelScript, procs: &str, launching: &std::collections::HashSet<String>) -> (bool, bool) {
    // 端口在监听 + 属主确是本类引擎 = 运行中。只看端口会被别人的 python
    // 之类的服务骗过去（明明不是我们起的却显示「运行中」），也会盖掉冲突提醒；
    // 只看引擎指纹又会因为 ComfyUI 跑的是 python.exe 而漏判。
    //
    // 「现在真在监听的端口」不一定等于脚本里写的端口：启动时会把脚本临时改到
    // 局域网共享端口（如脚本 @port 8292、实际跑 8091），覆盖记录才是事实。
    // 只看 s.port 会把正在跑的判成「已停止」，进而误报、还会让下次启动去截断
    // 那个端口上旧进程正占着的日志。
    let key = script_key(s);
    let override_port = port_override_for(&key);
    let actual = override_port.clone().unwrap_or_else(|| s.port.clone());
    if port_listening(&actual) {
        // 端口在监听 + 属主确是本类引擎 = 运行中。只看端口会被别人的 python
        // 之类的服务骗过去（明明不是我们起的却显示「运行中」），也会盖掉冲突提醒；
        // 只看引擎指纹又会因为 ComfyUI 跑的是 python.exe 而漏判。
        //
        // 不再额外要求「本条目的 cmd 还活着」：strata 的 launch 是「发命令→cmd 退出、
        // python 服务继续跑」，只看 cmd 会把它永远判成已停止。同端口多脚本的歧义
        // 由 refresh 的「同端口只留一个运行中」兜底。
        return (port_owned_by_kind(&actual, s.kind, procs), false);
    }
    // 端口还没监听：再看引擎进程在不在，在就是加载中。
    // 只看进程名（all_processes 输出 "名字|命令行"），避免撞上命令行里
    // 恰好提到 llama-server / sd-server 的 shell、编辑器等无关进程。
    let engine_alive = if !s.model_files.is_empty() {
        // 命令行里带着本脚本的全部模型文件才算「自己的」进程。
        // 但同一个 gguf 常被几个脚本共用（测试/对话各一条），子串判定会让
        // 它们一起变「加载中」——所以命令行里能解析出端口时，必须等于本脚本端口。
        procs.lines().any(|l| {
            let (_, cmd) = split_proc_line(l);
            s.model_files.iter().all(|f| cmd.contains(f.as_str()))
                && cmd_port(cmd).map_or(true, |p| p == actual.as_str())
        })
    } else {
        match s.kind {
            ScriptKind::Strata => {
                has_proc(procs, &["strata.exe", "strata"])
                    || procs.lines().any(|l| {
                        let (n, cmd) = split_proc_line(l);
                        let nl = n.to_ascii_lowercase();
                        (nl.starts_with("python") || nl.starts_with("pythonw"))
                            && (cmd.contains("strata") || cmd.contains("serve.server"))
                    })
            }
            ScriptKind::Sd => {
                has_proc(procs, &["sd-server.exe", "sd-server", "_saya-proxy"])
                    || procs.lines().any(|l| {
                        let (n, cmd) = split_proc_line(l);
                        n.to_ascii_lowercase().starts_with("python")
                            && cmd.contains("ComfyUI")
                            && cmd.contains("main.py")
                            // 端口对得上才算：本机可能同时有 8081 和 8188 两个 ComfyUI
                            && cmd_port(cmd).map_or(true, |p| p == actual.as_str())
                    })
            }
            ScriptKind::Diffusers => procs.lines().any(|l| {
                let (n, cmd) = split_proc_line(l);
                n.to_ascii_lowercase().starts_with("python") && cmd.contains("serve_saya.py")
            }),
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

/// 读日志尾部，挑一行能解释「为什么退出了」的证据。
///
/// ComfyUI 启动失败（端口被占、缺节点、显存不够）往往要几十秒后才退出，
/// 350ms 的早退检查抓不到；等状态从「运行中」掉回「已停止」时用它把原因带出来。
pub fn log_tail_reason(s: &ModelScript) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let path = s.log_actual_path();
    let mut f = std::fs::File::open(&path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(8 * 1024);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    let raw = String::from_utf8_lossy(&bytes);
    // 去掉 ANSI 颜色码，否则返回的字符串在界面里是一堆 [32m
    let mut clean = String::with_capacity(raw.len());
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            if it.peek() == Some(&'[') {
                it.next();
                for ch in it.by_ref() {
                    if ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            clean.push(c);
        }
    }
    // 只看「最后一个非空行」：正常退出时那里是 To see the GUI…，
    // 崩溃时才是 OSError/ImportError/Traceback 这类行。比在末尾几行里
    // 找关键词更准——ComfyUI 日志里常有被忽略的旧 ImportError，不能拿来定罪。
    let last = clean.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    let hit = [
        "already in use",
        "Traceback",
        "Exception",
        "Error",
        "error",
        "Failed",
        "failed",
        "失败",
    ]
    .iter()
    .any(|k| last.contains(k));
    if !hit {
        return None;
    }
    Some(last.chars().take(160).collect())
}

/// 本机正在监听的端口集合（缓存 1.2 秒）。
///
/// 不能用 TcpStream::connect 探测：本机对未监听端口是丢包而不是 RST，
/// 一次 `connect_timeout` 就要等满超时（实测 200ms），界面每帧查几个端口就卡死。
fn listening_ports() -> std::collections::HashSet<String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<(Instant, std::collections::HashSet<String>)>> = OnceLock::new();
    /// 后台采集进行中，防止多个线程同时 spawn netstat。
    static REFRESHING: AtomicBool = AtomicBool::new(false);
    let cell = CACHE.get_or_init(|| {
        Mutex::new((
            Instant::now() - Duration::from_secs(60),
            std::collections::HashSet::new(),
        ))
    });
    // 只读缓存快照，绝不在这里 spawn 子进程：调用方是刷新主线程，
    // 一次 netstat 就要 150–500ms，拖动窗口时每 3 秒卡一下就是这么来的。
    let (stale, snapshot) = match cell.lock() {
        Ok(g) => (g.0.elapsed() >= Duration::from_millis(1200), g.1.clone()),
        Err(_) => (true, std::collections::HashSet::new()),
    };
    if stale && !REFRESHING.swap(true, Ordering::SeqCst) {
        std::thread::spawn(move || {
            let fresh = collect_listening_ports();
            if let Ok(mut g) = cell.lock() {
                // 采集失败（偶尔被安全软件拦）时保留上一次的结果，避免状态全灭
                let keep = if fresh.is_empty() { g.1.clone() } else { fresh.clone() };
                *g = (Instant::now(), keep);
            }
            REFRESHING.store(false, Ordering::SeqCst);
        });
    }
    snapshot
}

fn collect_listening_ports() -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    #[cfg(target_os = "windows")]
    {
        if let Ok(o) = crate::proc::hidden(sys_tool("netstat"))
            .args(["-ano"])
            .output()
        {
            let text = String::from_utf8_lossy(&o.stdout);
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
                if let Some(p) = local.rsplit(':').next() {
                    set.insert(p.to_string());
                }
            }
        }
        // netstat 不可用时的兜底：PowerShell 直接列监听端口
        if set.is_empty() {
            if let Ok(o) = crate::proc::hidden(sys_tool("powershell"))
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Get-NetTCPConnection -State Listen | ForEach-Object { $_.LocalPort }",
                ])
                .output()
            {
                let text = String::from_utf8_lossy(&o.stdout);
                for line in text.lines() {
                    let t = line.trim();
                    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
                        set.insert(t.to_string());
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(o) = crate::proc::hidden("ss").args(["-ltn"]).output() {
            let text = String::from_utf8_lossy(&o.stdout);
            for line in text.lines().skip(1) {
                let mut it = line.split_whitespace();
                if it.next() != Some("LISTEN") {
                    continue;
                }
                it.next();
                it.next();
                if let Some(local) = it.next() {
                    if let Some(p) = local.rsplit(':').next() {
                        set.insert(p.to_string());
                    }
                }
            }
        }
    }
    set
}

/// 端口是否在监听。走 1.2 秒缓存的监听端口集合，微秒级。
pub fn port_listening(port: &str) -> bool {
    let p = port.trim();
    if p.is_empty() {
        return false;
    }
    listening_ports().contains(p)
}
/// 查明是谁占着端口，给「端口已占用」的提示补一句人话。
pub fn port_owner(port: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        let out = crate::proc::hidden("netstat")
            .args(["-ano"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        let pid = out.lines().find_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            if cols.len() >= 5
                && cols[0].eq_ignore_ascii_case("TCP")
                && cols[1].ends_with(&format!(":{}", port))
                && cols[3].eq_ignore_ascii_case("LISTENING")
            {
                Some(cols[4].to_string())
            } else {
                None
            }
        });
        if let Some(pid) = pid {
            let tl = crate::proc::hidden("tasklist")
                .args(["/FI", &format!("PID eq {}", pid), "/FO", "CSV", "/NH"])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                .unwrap_or_default();
            let name = tl
                .lines()
                .next()
                .and_then(|l| l.trim().trim_matches('"').split("\",\"").next())
                .unwrap_or("")
                .to_string();
            if !name.is_empty() {
                return crate::tf!("（被 {} PID {} 占用）", name, pid);
            }
            return crate::tf!("（被 PID {} 占用）", pid);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let out = crate::proc::hidden("ss")
            .args(["-ltnp"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        if let Some(line) = out.lines().find(|l| l.contains(&format!(":{} ", port))) {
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

/// 查出监听某个端口的进程 PID（Linux：ss -ltnp）。
#[cfg(not(target_os = "windows"))]
fn port_pid(port: &str) -> Option<String> {
    let out = crate::proc::hidden("ss")
        .args(["-ltnp"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    for line in out.lines() {
        if !line.contains(&format!(":{} ", port)) {
            continue;
        }
        if let Some(i) = line.find("pid=") {
            let pid: String = line[i + 4..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if !pid.is_empty() {
                return Some(pid);
            }
        }
    }
    None
}

/// 启动时用到的可覆盖路径（来自设置页配置）。
#[derive(Clone, Default)]
pub struct LaunchPaths {
    pub llama: String,  // llama.cpp bin 目录
    pub sd: String,     // sd.cpp 目录
    pub comfy: String,  // ComfyUI 工作目录
    pub strata: String, // Strata 安装目录（含 control\bin）
    /// ComfyUI 纯净模式：用白名单把 FreeVideo 这类接管网页的插件排除在外
    pub comfy_pure: bool,
    /// 启动后自动打开浏览器（默认关，开关在设置页）
    pub open_browser: bool,
}

/// 生成「纯净 ComfyUI」的启动参数：只禁 FreeVideo，其他自定义节点照常加载。
///
/// FreeVideo 不是节点问题，是它往 `/` 塞了 middleware + 前端扩展，一加载就把首页换成聊天窗口，
/// 纯 ComfyUI 启动也跟着变。ComfyUI 的 `--disable-all-custom-nodes` 会把节点全砍掉，
/// 所以配 `--whitelist-custom-nodes` 把除 FreeVideo 以外的目录列进去。
pub fn comfy_pure_args(root: &str) -> String {
    let root = root.trim();
    if root.is_empty() {
        return String::new();
    }
    let base = PathBuf::from(root);
    let dir = if base.join("custom_nodes").is_dir() {
        base.join("custom_nodes")
    } else if base.join("ComfyUI").join("custom_nodes").is_dir() {
        base.join("ComfyUI").join("custom_nodes")
    } else {
        return String::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return String::new();
    };
    let mut names: Vec<String> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with('.') || n == "__pycache__" {
            continue;
        }
        if n.to_ascii_lowercase().contains("freevideo") {
            continue;
        }
        names.push(n);
    }
    if names.is_empty() {
        return "--disable-all-custom-nodes".to_string();
    }
    names.sort();
    // 命令行有长度上限，节点特别多时宁可不启用纯净模式也不要拼出跑不起来的命令
    if names.iter().map(|n| n.len() + 1).sum::<usize>() > 6000 {
        return String::new();
    }
    format!(
        "--disable-all-custom-nodes --whitelist-custom-nodes {}",
        names.join(" ")
    )
}

/// Windows 上找一个可用的 bash.exe（Git for Windows / MSYS2）。
#[cfg(target_os = "windows")]
pub fn find_bash() -> Option<String> {
    for cand in [
        "C:\\Program Files\\Git\\bin\\bash.exe",
        "C:\\Program Files\\Git\\usr\\bin\\bash.exe",
        "C:\\Program Files (x86)\\Git\\bin\\bash.exe",
    ] {
        if std::path::Path::new(cand).exists() {
            return Some(cand.to_string());
        }
    }
    // PATH 里的 bash.exe
    if let Ok(out) = crate::proc::hidden("where").arg("bash.exe").output() {
        let s = String::from_utf8_lossy(&out.stdout);
        if let Some(line) = s.lines().map(|l| l.trim()).find(|l| !l.is_empty()) {
            return Some(line.to_string());
        }
    }
    None
}

/// 非 Windows 平台没有 bash 探测需求（脚本本身就是 .sh，直接 setsid 起）。
#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn find_bash() -> Option<String> {
    None
}

/// 把脚本里的端口写法替换成新端口。
/// 脚本自己 `set "PORT=8080"` 是硬编码的，环境变量盖不住，只能改文本。
fn rewrite_port_text(content: &str, old: &str, new: &str) -> String {
    if old.trim().is_empty() || old == new {
        return content.to_string();
    }
    let mut out = content.to_string();
    for pat in [
        format!("PORT=\"{}\"", old),
        format!("PORT={}", old),
        format!("--port {}", old),
        format!("--port={}", old),
        format!("-p {}", old),
        format!("@port {}", old),
    ] {
        if pat.contains(old) {
            out = out.replace(&pat, &pat.replace(old, new));
        }
    }
    out
}

/// 局域网共享时用独立端口：复制一份脚本、把端口改掉，再启动这一份。
/// 直接改原脚本会污染用户的文件，所以放 scripts/.lan/ 下。
fn make_port_override_script(
    s: &ModelScript,
    new_port: &str,
    extra_args: &str,
) -> std::io::Result<std::path::PathBuf> {
    let content = std::fs::read_to_string(&s.path)?;
    let rewritten = rewrite_port_text(&content, &s.port, new_port);
    let rewritten = inject_extra_args(&rewritten, extra_args);
    let dir = scripts_dir().join(".lan");
    std::fs::create_dir_all(&dir)?;
    let name = s
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("lan-{}.bat", s.num));
    let work = dir.join(&name);
    #[cfg(target_os = "windows")]
    {
        // Windows 的 cmd 对纯 LF 换行的 .bat 会按块乱读（set "PORT=..." 被拆成碎片），
        // 一律转成 CRLF 再写。
        let mut crlf = String::with_capacity(rewritten.len() + rewritten.len() / 8);
        for line in rewritten.lines() {
            crlf.push_str(line);
            crlf.push_str("\r\n");
        }
        std::fs::write(&work, crlf)?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        // 反过来：Linux 的 bash 见到 CRLF 会报 bad interpreter，必须原样（LF）写。
        std::fs::write(&work, &rewritten)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&work, std::fs::Permissions::from_mode(0o755));
        }
    }

    // 不再套 _run 包装器：启动器自己把 cmd 的 stdout/stderr 指向日志文件，
    // 包装器里再 >> 一次会开两个句柄写同一个文件，内容会交错。
    Ok(work)
}

/// 调试追踪：启动流程的每个决策点落到 %TEMP%\ai-launcher-launch.log，
/// 用来回答「点了启动、提示已启动、一会儿又变已停止」到底死在哪一步。
pub fn trace(msg: &str) {
    // 默认不落盘：设 AI_LAUNCHER_TRACE=1 才写，排查「点了没起」时临时打开。
    if std::env::var_os("AI_LAUNCHER_TRACE").is_none() {
        return;
    }
    let path = std::env::temp_dir().join("ai-launcher-launch.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
}

/// 启动时日志降级的提示（主日志打不开 → 写了备用名），由 start_script 设置、
/// 调用方取走拼进成功消息。放在库里是因为 start_script 里那块 Windows 分支是
/// 独立作用域，局部变量带不出来。
fn log_note_slot() -> &'static std::sync::Mutex<Option<String>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

pub fn script_log_note(msg: String) {
    if let Ok(mut g) = log_note_slot().lock() {
        *g = Some(msg);
    }
}

pub fn take_script_log_note() -> Option<String> {
    log_note_slot().lock().ok().and_then(|mut g| g.take())
}

/// 启动脚本：先停掉其他正在运行的（互斥），然后后台启动。
/// 通过环境变量覆盖脚本默认路径（llama/sd/comfy）。
pub fn start_script(
    s: &ModelScript,
    all: &[ModelScript],
    paths: &LaunchPaths,
    port_override: Option<&str>,
) -> Result<String, String> {
    // 只在同一互斥组内清场：llama/strata 一组、ComfyUI/SD 一组，两组可各跑一个
    let _ = take_script_log_note();
    let group = kind_group(s.kind);
    let mut stopped = Vec::new();
    for other in all {
        if other.num != s.num && other.running && kind_group(other.kind) == group {
            stop_script(other);
            stopped.push(other.num.clone());
        }
    }
    // 对话类还要清掉「模型库直接启动」的 llama-server 与残留 strata，否则端口会撞
    #[cfg(target_os = "windows")]
    if group == 0 {
        let _ = crate::proc::hidden("taskkill")
            .args(["/F", "/IM", "llama-server.exe"])
            .output();
        let _ = crate::proc::hidden("taskkill")
            .args(["/F", "/IM", "strata.exe"])
            .output();
    }

    // 同一脚本还在「启动中/运行中」就别再起第二份：ComfyUI 冷启动要 20~30 秒，
    // 用户等不及再点一次会拉起第二个 python，它和第一个抢 ComfyUI 自己的
    // user/comfyui.log，两秒后报「启动后立刻退出（退出码 1）」，界面反而变回「已停止」。
    let skey = script_key(s);
    if launch_pid_alive(&skey) {
        return Ok(crate::tf!(
            "{} 号已经在启动或运行中，要重来请先点「停止」",
            s.num
        ));
    }

    // 端口冲突提醒：同组已经停了，端口还占着就是别的程序在用。
    // 注意要检查「实际要启动的端口」——局域网共享时是共享端口，不是脚本里的原端口。
    let want_port = port_override
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .unwrap_or(s.port.as_str());
    trace(&format!(
        "[enter] num={} want_port={} override={:?}",
        s.num,
        want_port,
        port_override
    ));
    if port_listening(want_port) {
        trace(&format!("[exit] 端口 {} 已被占用 -> Err", want_port));
        return Err(format!(
            "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情页换个端口",
            want_port,
            port_owner(want_port)
        ));
    }

    // 连点保护：从 cmd 拉起到 python 监听有 1~3 秒（ComfyUI 冷启动更久），
    // 这期间端口还没 listen、进程指纹也对不上，界面会显示成未启动；
    // 用户再点一次就会起第二个实例抢同一个端口，第二个必崩 → 「提示已启动却没起来」。
    let skey = script_key(s);
    if launch_in_flight(&skey) {
        trace("[exit] in_flight -> Ok(正在启动中)");
        return Ok(crate::tf!("{} 号正在启动中，请稍候…", s.num));
    }
    mark_launch(&skey);
    trace("[pass] 端口空闲、非连点");

    // 脚本里不再写死 llama.cpp 版本，统一 call scripts\llama-path.bat —— 每次启动刷新一次，
    // 保证设置里改了路径之后，所有脚本立刻跟着走。
    let _ = write_path_env_files(paths);

    // 每次启动从空日志开始：先截断上一次的追加内容，日志页就只会显示这一次。
    // 截断失败（文件还被旧进程占着之类）不拦启动，继续追加即可。
    {
        let logf = s.log_path();
        if let Some(d) = logf.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::File::create(&logf);
    }

    // 局域网共享 / ComfyUI 调参都是「不碰原脚本，生成一份副本再跑」：
    // 共享时改端口，调参时把 @comfy_args 追加到启动行。
    let mut extra_args = read_meta(&s.path, "@comfy_args").unwrap_or_default();
    // Strata 的视觉开关：@vision 非空且不是 auto 时追加 --vision <值>（off/on/gpu/cpu）。
    // 默认（不配置）交给 strata 自己判断：模型能读图、引擎有 picture reader 就自动开。
    if s.kind == ScriptKind::Strata {
        if let Some(v) = read_meta(&s.path, "@vision") {
            let v = v.trim().to_string();
            if !v.is_empty() && v != "auto" {
                if !extra_args.trim().is_empty() {
                    extra_args.push(' ');
                }
                extra_args.push_str("--vision ");
                extra_args.push_str(&v);
            }
        }
        // 固定 API Key：@api_key 非空时追加 --api-key <值>，否则让 strata 随机生成。
        if let Some(k) = read_meta(&s.path, "@api_key") {
            let k = k.trim().to_string();
            if !k.is_empty() {
                if !extra_args.trim().is_empty() {
                    extra_args.push(' ');
                }
                extra_args.push_str("--api-key ");
                extra_args.push_str(&k);
            }
        }
    }
    // 纯净 ComfyUI：把 FreeVideo 这类接管网页的插件排除掉（用户在 @comfy_args 里
    // 自己写了 --disable-all-custom-nodes 就尊重他的选择，不重复追加）
    if s.kind == ScriptKind::Sd
        && paths.comfy_pure
        && !extra_args.contains("--disable-all-custom-nodes")
    {
        let pure = comfy_pure_args(&paths.comfy);
        if !pure.is_empty() {
            if !extra_args.trim().is_empty() {
                extra_args.push(' ');
            }
            extra_args.push_str(&pure);
        }
    }
    let override_port = port_override
        .map(|np| np.trim().to_string())
        .filter(|np| !np.is_empty() && np != &s.port);
    let launch_path = if override_port.is_some() || !extra_args.trim().is_empty() {
        let np = override_port.unwrap_or_else(|| s.port.clone());
        match make_port_override_script(s, &np, &extra_args) {
            Ok(p) => p,
            Err(e) => return Err(crate::tf!("生成启动副本失败：{}", e)),
        }
    } else {
        s.path.clone()
    };

    #[allow(unused_variables)]
    #[cfg(target_os = "windows")]
    let out = {
        // Windows: .bat 用 cmd start 直接跑；.sh 需要 bash（Git Bash / MSYS2）
        let is_sh = s
            .path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("sh"))
            .unwrap_or(false);
        let bash = if is_sh { find_bash() } else { None };
        if is_sh && bash.is_none() {
            return Err(format!(
                "{} 是 .sh 脚本，需要 bash 才能启动：请安装 Git for Windows，或改用同编号的 .bat",
                launch_path.display()
            ));
        }
        let mut cmd = crate::proc::hidden("cmd");
        // 显式给 cmd 定工作目录：脚本里那句 cd /d "%WORK_DIR%" 靠不住——
        // 工作流自动生成的副本、路径带空格、行尾标点吃掉 CR 都会让它失效，
        // 一旦失效 python.exe 就会去 D:\codex\ai-launcher\ComfyUI\main.py 找文件。
        // 启动器自己把 cwd 定对，脚本里 cd 成不成功都不影响。
        let want_cwd = if s.kind == ScriptKind::Sd {
            if paths.comfy.is_empty() { None } else { Some(paths.comfy.clone()) }
        } else if paths.llama.is_empty() {
            None
        } else {
            Some(paths.llama.clone())
        };
        if let Some(d) = want_cwd {
            let p = std::path::PathBuf::from(&d);
            if p.is_dir() {
                cmd.current_dir(p);
            }
        }
        // 脚本里可以用 %LAN_HOST% 决定监听地址（局域网共享开关）
        cmd.env("LAN_HOST", lan_host());
        // 让 llama-server 默认暴露 Prometheus /metrics（--metrics 的环境变量形式），
        // 用量统计 tab 靠它读 token 累计；不支持 metrics 的引擎会忽略这个变量。
        cmd.env("LLAMA_ARG_ENDPOINT_METRICS", "1");
        // 脚本里的 start "" "http://..." 只在 AI_OPEN_BROWSER=1 时才执行
        cmd.env(
            "AI_OPEN_BROWSER",
            if paths.open_browser { "1" } else { "0" },
        );
        if let Some(bash) = bash {
            cmd.args(["/c"]).arg(&bash).arg(&launch_path);
            // .sh 脚本认 LLAMA / SD / WORK
            if !paths.llama.is_empty() {
                cmd.env("LLAMA", &paths.llama);
            }
            if !paths.sd.is_empty() {
                cmd.env("SD", &paths.sd);
            }
            if !paths.comfy.is_empty() {
                cmd.env("WORK", &paths.comfy);
            }
        } else {
            // 别给 cmd 传带引号的复合命令串：Rust 会把内层引号转义成 \"，cmd 不认。
            // 中文乱码的真正原因是 bat 行尾全角标点（UTF-8 尾字节撞 GBK 前导字节吞 CR），
            // 已在 scripts/llama/*.bat 里把 echo 行尾统一成半角。
            cmd.args(["/c"]).arg(&launch_path);
            if !paths.llama.is_empty() {
                cmd.env("LLAMA_DIR", &paths.llama);
            }
            if !paths.sd.is_empty() {
                cmd.env("SD_DIR", &paths.sd);
            }
            if !paths.comfy.is_empty() {
                cmd.env("WORK_DIR", &paths.comfy);
            }
        }
        // 不再 `start /min` 弹黑框：cmd 在自己的隐藏窗口里跑，输出直接进日志文件，
        // 日志页就能看到原先黑框里的全部内容。stdin 给 null 是为了脚本末尾的 pause
        // 立刻收到 EOF 退出，不会挂在后台。
        cmd.stdin(std::process::Stdio::null());
        let logf = s.log_path();
        if let Some(dir) = logf.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let log_file: Option<std::fs::File> = match std::fs::File::create(&logf) {
            Ok(f) => Some(f),
            Err(first) => {
                // 打不开的常见原因：旧实例独占着它、文件带了只读属性、安全软件短暂锁住，
                // 或者 %LOCALAPPDATA% 目录被清理过。先删掉重建，再不行换备用文件名——
                // 日志只是诊断手段，不该因为它把模型挡在门外。
                let _ = std::fs::remove_file(&logf);
                match std::fs::File::create(&logf) {
                    Ok(f) => Some(f),
                    Err(second) => {
                        let alt = logf.with_file_name(format!(
                            "{}.{}.log",
                            logf.file_stem()
                                .and_then(|n| n.to_str())
                                .unwrap_or("launcher"),
                            std::process::id()
                        ));
                        match std::fs::File::create(&alt) {
                            Ok(f) => {
                                crate::script::script_log_note(format!(
                                    "提示：主日志被旧实例占用，本次日志写在 {}",
                                    alt.display()
                                ));
                                trace(&format!("[log] fallback -> {}", alt.display()));
                                Some(f)
                            }
                            Err(third) => {
                                // 最后兜底：连日志目录整个都不可写（组策略/权限/目录被锁），
                                // 退到临时目录。日志只是诊断手段，不该把模型挡在门外。
                                let tmp_dir = std::env::temp_dir().join("ai-launcher");
                                let _ = std::fs::create_dir_all(&tmp_dir);
                                let tmp = tmp_dir.join(format!(
                                    "{}.{}.log",
                                    logf
                                        .file_stem()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("launcher"),
                                    std::process::id()
                                ));
                                match std::fs::File::create(&tmp) {
                                    Ok(f) => {
                                        crate::script::script_log_note(format!(
                                            "提示：日志目录不可写，本次日志写在 {}",
                                            tmp.display()
                                        ));
                                        trace(&format!("[log] fallback temp -> {}", tmp.display()));
                                        Some(f)
                                    }
                                    Err(fourth) => {
                                        // 四级全失败也不该挡住模型：日志只是诊断手段。
                                        // 真遇到「刚开机就 AccessDenied」这种怪事，宁可少一份
                                        // 日志，也不能让用户点半天起不来。
                                        trace(&format!(
                                            "[log] create FAIL: {} / {} / {} / {} (path {})",
                                            first,
                                            second,
                                            third,
                                            fourth,
                                            logf.display()
                                        ));
                                        crate::script::script_log_note(format!(
                                            "提示：日志文件打不开（{}），本次启动不写日志",
                                            first
                                        ));
                                        None
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
        match log_file {
            Some(f) => {
                trace("[log] create+truncate ok");
                if let Ok(f2) = f.try_clone() {
                    cmd.stdout(std::process::Stdio::from(f2));
                }
                cmd.stderr(std::process::Stdio::from(f));
            }
            None => {
                cmd.stdout(std::process::Stdio::null());
                cmd.stderr(std::process::Stdio::null());
            }
        }
        let sp = cmd.spawn();
        match &sp {
            Ok(c) => trace(&format!("[spawn] ok pid={:?}", c.id())),
            Err(e) => trace(&format!("[spawn] FAIL: {}", e)),
        }
        sp
    };

    #[cfg(not(target_os = "windows"))]
    let out = {
        // Linux: setsid bash 脱离进程组，stdin 重定向 null
        let mut cmd = crate::proc::hidden("setsid");
        cmd.arg("bash")
            .env("LAN_HOST", lan_host())
            .env(
                "AI_OPEN_BROWSER",
                if paths.open_browser { "1" } else { "0" },
            )
            .arg(&launch_path)
            .env("AI_IN_TERMINAL", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if !paths.llama.is_empty() {
            cmd.env("LLAMA", &paths.llama);
        }
        if !paths.sd.is_empty() {
            cmd.env("SD", &paths.sd);
        }
        if !paths.comfy.is_empty() {
            cmd.env("WORK", &paths.comfy);
        }
        cmd.spawn()
    };

    match out {
        Ok(mut child) => {
            // 起完等一小会儿：脚本里 cd / %WRAP% 失败会在毫秒级退出。
            // 这时若照报「已启动」就是在骗人，把退出码直接说出来。
            std::thread::sleep(std::time::Duration::from_millis(350));
            let early = child.try_wait();
            if let Ok(Some(st)) = early {
                trace(&format!("[exit] 350ms 内已退出 code={:?}", st.code()));
                return Err(crate::tf!(
                    "启动后立刻退出（退出码 {}），脚本没跑起来",
                    st.code().unwrap_or(-1),
                ));
            }
            trace("[pass] 350ms 后仍存活");
            let want = port_override
                .map(|p| p.trim())
                .filter(|p| !p.is_empty())
                .unwrap_or(s.port.as_str());
            set_port_override(&script_key(s), want);
            // 记下这个脚本自己起的 cmd pid：以后靠它认领端口，而不是靠端口覆盖记录。
            record_launch_pid(&script_key(s), child.id());
            let lan_note = if launch_path != s.path {
                crate::tf!("，局域网端口 {}", port_override.unwrap_or("").trim())
            } else {
                String::new()
            };
            let note = take_script_log_note()
                .map(|n| format!("；{}", n))
                .unwrap_or_default();
            if stopped.is_empty() {
                Ok(crate::tf!("已发出启动 {} 号{}（加载中，起来后列表会变绿）{}", s.num, lan_note, note))
            } else {
                Ok(crate::tf!("已发出启动 {} 号（停掉 {}，加载中）{}", s.num, stopped.join(","), note))
            }
        }
        Err(e) => Err(crate::tf!("启动失败：{}", e)),
    }
}

/// 直接启动 llama 模型（不依赖脚本）：用 llama.cpp 路径 + 模型参数拼命令。
/// `llama_bin_dir` 为含 llama-server 的目录，`model` 为模型库条目。
/// ComfyUI 的一个工作流（user/default/workflows 下的 .json）。
#[derive(Clone, Debug)]
pub struct ComfyWorkflow {
    pub file: String,
    pub name: String,
}

/// 列出 ComfyUI 的工作流。root 可以是便携版根目录，也可以是 ComfyUI/ 本身。
pub fn list_comfy_workflows(root: &str) -> Vec<ComfyWorkflow> {
    let root = root.trim_end_matches(['/', '\\']);
    if root.is_empty() {
        return Vec::new();
    }
    let mut dirs = vec![
        std::path::PathBuf::from(format!("{}/user/default/workflows", root)),
        std::path::PathBuf::from(format!("{}/ComfyUI/user/default/workflows", root)),
    ];
    dirs.dedup();
    let mut out: Vec<ComfyWorkflow> = Vec::new();
    for d in dirs {
        let rd = match std::fs::read_dir(&d) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for e in rd.flatten() {
            let path = e.path();
            let is_json = path
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.eq_ignore_ascii_case("json"))
                .unwrap_or(false);
            if !is_json || !path.is_file() {
                continue;
            }
            let file = match path.file_name().and_then(|x| x.to_str()) {
                Some(f) => f.to_string(),
                None => continue,
            };
            if out.iter().any(|w| w.file == file) {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|x| x.to_str())
                .unwrap_or(&file)
                .to_string();
            out.push(ComfyWorkflow { file, name });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 以某个 ComfyUI 启动脚本为模板，生成「启动后直接进入这个工作流」的独立条目。
/// 内容原样复制（端口、--listen、纯正模式都继承），只改元数据头部；.bat 保持 CRLF。
/// 工作流显示名：去掉开头的编号（"01_文生图…" → "文生图…"），避免生成出 "01-01_…"
pub fn wf_display_name(display: &str) -> String {
    let disp = display.trim();
    let lead: usize = disp.chars().take_while(|c| c.is_ascii_digit()).count();
    if lead > 0 && lead < disp.len() {
        let rest = &disp[lead..];
        if let Some(first) = rest.chars().next() {
            if first == '_' || first == '-' || first == '.' || first == ' ' {
                let t = rest[first.len_utf8()..].trim_start();
                if !t.is_empty() {
                    return t.to_string();
                }
            }
        }
    }
    disp.to_string()
}

/// 百分号编码（工作流名里有中文）
pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// ComfyUI 的访问地址：指定了工作流就带 ?workflow= 参数，让前端直接打开它
pub fn comfy_url_with_workflow_at(port: &str, workflow: Option<&str>) -> String {
    match workflow.map(|w| w.trim()).filter(|w| !w.is_empty()) {
        Some(w) => format!("http://127.0.0.1:{}/?workflow={}", port, url_encode(w)),
        None => format!("http://127.0.0.1:{}/", port),
    }
}

/// 出图目录：用户没指定就用 ComfyUI 自带的 output 文件夹（两种常见布局都试）
pub fn resolve_output_dir(comfy_path: &str, configured: &str) -> String {
    let cfg = configured.trim();
    if !cfg.is_empty() {
        return cfg.to_string();
    }
    let root = comfy_path.trim().trim_end_matches(['/', '\\']);
    if root.is_empty() {
        return String::new();
    }
    let direct = format!("{}\\output", root);
    if std::path::Path::new(&direct).is_dir() {
        return direct;
    }
    let nested = format!("{}\\ComfyUI\\output", root);
    if std::path::Path::new(&nested).is_dir() {
        return nested;
    }
    direct
}

/// 在文件管理器里打开一个目录（拿不到就退回打开它的父目录）
pub fn open_folder(path: &str) -> String {
    let p = path.trim();
    if p.is_empty() {
        return "还没设置出图目录".to_string();
    }
    let path_obj = std::path::Path::new(p);
    let target = if path_obj.is_dir() {
        path_obj.to_path_buf()
    } else if let Some(parent) = path_obj.parent() {
        if parent.is_dir() {
            parent.to_path_buf()
        } else {
            return crate::tf!("目录不存在：{}", p);
        }
    } else {
        return crate::tf!("目录不存在：{}", p);
    };
    let t = target.to_string_lossy().to_string();
    #[cfg(target_os = "windows")]
    {
        let _ = crate::proc::hidden("explorer").arg(&t).spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = crate::proc::hidden("xdg-open").arg(&t).spawn();
    }
    crate::tf!("已打开 {}", t)
}

pub fn make_workflow_script(
    base: &ModelScript,
    file: &str,
    display: &str,
    all: &[ModelScript],
) -> std::io::Result<std::path::PathBuf> {
    // ComfyUI 工作流脚本统一落在 scripts/comfyui/ 下
    let dir = scripts_dir().join(kind_dir(ScriptKind::Sd));
    let _ = std::fs::create_dir_all(&dir);
    // 找一个还没被占用的两位数编号（只看 comfyui/SD 组：不同引擎的编号空间是独立的）
    let used: std::collections::HashSet<String> = all
        .iter()
        .filter(|s| s.kind == ScriptKind::Sd)
        .map(|s| s.num.clone())
        .collect();
    let mut num = String::new();
    for n in 1..=99 {
        let cand = format!("{:02}", n);
        if !used.contains(&cand) {
            num = cand;
            break;
        }
    }
    if num.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "编号 01-99 都占满了",
        ));
    }
    let disp = wf_display_name(display);
    let safe: String = disp
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let safe = safe.trim().to_string();
    let ext = base
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("bat");
    let path = dir.join(format!("{}-{}.{}", num, safe, ext));

    let content = std::fs::read_to_string(&base.path)?;
    let mut out = String::new();
    for line in content.lines() {
        out.push_str(line);
        out.push_str("\r\n");
    }
    std::fs::write(&path, out)?;
    set_meta(&path, "@num", &num)?;
    set_meta(&path, "@name", &safe)?;
    set_meta(&path, "@workflow", file)?;
    Ok(path)
}

/// 把「额外参数」这一串拆成 argv：支持用双引号包住带空格的值，
/// 例如 `--chat-template "chatml" --temp 0.7`。引号本身不进结果。
pub fn parse_extra_args(extra: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut has = false;
    for ch in extra.chars() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                has = true;
            }
            c if c.is_whitespace() && !in_quote => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn start_llama_direct(
    llama_bin_dir: &str,
    model: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> String {
    let exe = if is_windows() { "llama-server.exe" } else { "llama-server" };
    let server = std::path::Path::new(llama_bin_dir).join(exe);

    if !server.exists() {
        return crate::tf!("找不到 {}，请先在设置里指定正确的 llama.cpp 路径", server.display());
    }
    if !std::path::Path::new(&model.path).exists() {
        return crate::tf!("模型文件不存在：{}", model.path);
    }

    // 拼参数
    let mut args: Vec<String> = Vec::new();
    args.push("-m".into());
    args.push(model.path.clone());
    if !model.mmproj.is_empty() {
        args.push("--mmproj".into());
        args.push(model.mmproj.clone());
    }
    // 局域网共享时跑在独立端口上，避免和本机 8080/8081 上的东西撞
    let port = match port_override.map(|p| p.trim()).filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None if model.port.is_empty() => model_default_port(model).to_string(),
        None => model.port.clone(),
    };
    args.push("--port".into());
    args.push(port.to_string());
    args.push("--host".into());
    args.push(lan_host().to_string());
    args.push("--metrics".into());

    let p = &model.params;
    if !p.ctx.is_empty() {
        args.push("--ctx-size".into());
        args.push(p.ctx.clone());
    }
    if !p.ngl.is_empty() {
        args.push("-ngl".into());
        args.push(p.ngl.clone());
    }
    if !p.fa.is_empty() {
        args.push("-fa".into());
        args.push(p.fa.clone());
    }
    if !p.threads.is_empty() {
        args.push("-t".into());
        args.push(p.threads.clone());
    }
    if !p.batch.is_empty() {
        args.push("-b".into());
        args.push(p.batch.clone());
    }
    if !p.parallel.is_empty() {
        args.push("-np".into());
        args.push(p.parallel.clone());
    }
    // 用户自己加的额外参数，放最后（后面的覆盖前面的，方便临时改行为）
    args.extend(parse_extra_args(&p.extra));

    // 日志：写文件，UI 的「日志/速度」和运行指标（预填/解码）都靠它
    let log = model_log_path(model);
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }

    #[cfg(target_os = "windows")]
    let out = {
        // 对话类同时只能有一个引擎：先清场
        let _ = crate::proc::hidden("taskkill")
            .args(["/F", "/IM", "llama-server.exe"])
            .output();
        let _ = crate::proc::hidden("taskkill")
            .args(["/F", "/IM", "strata.exe"])
            .output();
        let want_port = match port_override.map(|p| p.trim()).filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None if model.port.is_empty() => model_default_port(model).to_string(),
        None => model.port.clone(),
    };
    if port_listening(&want_port) {
        return format!(
            "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情里换个端口",
            want_port,
            port_owner(&want_port)
        );
    }

    let mut cmd = crate::proc::hidden(&server);
        cmd.args(&args);
        match std::fs::File::create(&log) {
            Ok(f) => {
                if let Ok(f2) = f.try_clone() {
                    cmd.stdout(std::process::Stdio::from(f2));
                }
                cmd.stderr(std::process::Stdio::from(f));
            }
            Err(_) => {
                cmd.stdout(std::process::Stdio::null());
                cmd.stderr(std::process::Stdio::null());
            }
        }
        cmd.spawn()
    };

    #[cfg(not(target_os = "windows"))]
    let out = {
        let mut cmd = crate::proc::hidden("setsid");
        cmd.arg(&server).args(&args).stdin(std::process::Stdio::null());
        match std::fs::File::create(&log) {
            Ok(f) => {
                if let Ok(f2) = f.try_clone() {
                    cmd.stdout(std::process::Stdio::from(f2));
                }
                cmd.stderr(std::process::Stdio::from(f));
            }
            Err(_) => {
                cmd.stdout(std::process::Stdio::null());
                cmd.stderr(std::process::Stdio::null());
            }
        }
        cmd.spawn()
    };
    match out {
        Ok(mut child) => {
            // 参数写错（比如填了这版不认识的 flag）时 llama-server 会立刻退出，
            // 这里等一下看它是不是还活着，别让界面傻乎乎显示「加载中」
            std::thread::sleep(std::time::Duration::from_millis(400));
            if let Ok(Some(st)) = child.try_wait() {
                let tail = read_tail_lines(&log, 3);
                let last = tail
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("没有任何输出")
                    .trim()
                    .to_string();
                let code = match st.code() {
                    Some(c) => crate::tf!("退出码 {}", c),
                    None => "被中断".to_string(),
                };
                return crate::tf!("启动失败（{}）：{}", code, last);
            }
            set_port_override(&format!("m:{}", model.name), &port);
            crate::tf!("已启动模型 {}（端口 {}，加载中）", model.name, port)
        }
        Err(e) => crate::tf!("启动失败：{}", e),
    }
}

/// 用 Strata 引擎直启模型库里的模型。
///
/// 和 llama.cpp 那套参数完全不同：Strata 自己管 KV 量化、显存、并行，
/// 只认 `--context / --kv / --parallel / --access`。
pub fn start_strata_direct(
    strata_bin: &str,
    m: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> String {
    if strata_bin.trim().is_empty() {
        return "Strata 引擎路径未知，请到设置页点「检测最新版」".to_string();
    }
    if !std::path::Path::new(strata_bin).exists() {
        return format!("找不到 Strata 可执行文件：{}", strata_bin);
    }
    if !std::path::Path::new(&m.path).exists() {
        return format!("模型文件不存在：{}", m.path);
    }

    let port = port_override
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| p.to_string())
        .unwrap_or_else(|| model_default_port(m).to_string());
    if port_listening(&port) {
        return format!("端口 {} 已被占用{}", port, port_owner(&port));
    }

    // 同组互斥：llama.cpp 和 Strata 都算「对话」，同时只能有一个
    let _ = crate::proc::hidden("taskkill").args(["-F", "-IM", "llama-server.exe"]).output();
    let _ = crate::proc::hidden("taskkill").args(["-F", "-IM", "strata.exe"]).output();
    std::thread::sleep(std::time::Duration::from_millis(300));

    let ctx = {
        let v = m.params.ctx.trim();
        if v.is_empty() { "128k".to_string() } else { v.to_string() }
    };
    let parallel = {
        let v = m.params.parallel.trim();
        if v.is_empty() { "4".to_string() } else { v.to_string() }
    };
    let kv = {
        let v = m.params.kv.trim();
        if v.is_empty() { "int8".to_string() } else { v.to_string() }
    };
    let tune = {
        let v = m.params.tune.trim();
        if v.is_empty() { "skip".to_string() } else { v.to_string() }
    };
    let access = if lan_share() { "lan" } else { "local" };
    let preset = format!("{}-{}", m.name.replace(' ', "-"), ctx);

    let log = model_log_path(m);
    if let Some(parent) = std::path::Path::new(&log).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let out = std::fs::OpenOptions::new().create(true).append(true).open(&log).ok();

    let args: Vec<String> = vec![
        "/c".into(),
        strata_bin.to_string(),
        "launch".into(),
        "--model-path".into(),
        m.path.clone(),
        "--context".into(),
        ctx.clone(),
        "--kv".into(),
        kv,
        "--access".into(),
        access.into(),
        "--port".into(),
        port.clone(),
        "--parallel".into(),
        parallel,
        "--tune".into(),
        tune,
        "--save-preset".into(),
        preset,
        "--no-tui".into(),
        "--yes".into(),
    ];

    let mut cmd = crate::proc::hidden("cmd");
    cmd.args(&args);
    if let Some(f) = out {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(f2);
            cmd.stderr(f);
        }
    }

    match cmd.spawn() {
        Ok(child) => {
            let pid = child.id();
            drop(child);
            set_port_override(&format!("m:{}", m.name), &port);
            let url = format!("http://127.0.0.1:{}/v1", port);
            let lan_note = if lan_share() { "，局域网可访问" } else { "" };
            format!(
                "已用 Strata 启动 {}（端口 {}{}，PID {}），接口 {}；Strata 加载要两三分钟",
                m.name, port, lan_note, pid, url
            )
        }
        Err(e) => format!("启动失败：{}", e),
    }
}

/// 停止直接启动的 llama 模型（按端口 pkill / taskkill）。
pub fn stop_llama_direct(model: &crate::model_store::LlamaModel) -> String {
    flush_usage();
    clear_port_override(&format!("m:{}", model.name));
    #[cfg(target_os = "windows")]
    {
        let _ = crate::proc::hidden("taskkill").args(["/F", "/IM", "llama-server.exe"]).output();
        crate::tf!("已停止 {}", model.name)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let port = if model.port.is_empty() {
            model_default_port(model)
        } else {
            model.port.as_str()
        };
        let _ = crate::proc::hidden("pkill")
            .args(["-f", &format!("llama-server .*--port {}", port)])
            .output();
        crate::tf!("已停止 {}", model.name)
    }
}

/// 直接启动模型的日志路径。
fn model_log_path(model: &crate::model_store::LlamaModel) -> PathBuf {
    #[cfg(target_os = "windows")]
    let home = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    #[cfg(not(target_os = "windows"))]
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());

    let safe_name = model.name.replace(['/', '\\', ' '], "_");
    PathBuf::from(format!("{}/ai-launcher", home)).join(format!("{}.log", safe_name))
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
    clear_launch_mark(&script_key(s));
    #[cfg(target_os = "windows")]
    {
        // 1. 按端口找进程、再按脚本名收掉 cmd 窗口。
        //    ComfyUI 这种跑在 python.exe 上的引擎，光按进程名杀是杀不掉的。
        //    端口必须用「实际监听的那个」：局域网共享时脚本跑在 8091，而脚本里
        //    写的是 8081，只看 s.port 会漏掉真正占着端口的 python——它一残留，
        //    下次启动就会撞端口、还攥着日志句柄，于是「点启动 → 日志打不开」。
        let port = port_override_for(&script_key(s)).unwrap_or_else(|| s.port.clone());
        let script_name = s
            .path
            .file_name()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .replace('\'', "''");
        if !script_name.is_empty() {
            let ps = format!(
                "$ids=@(); if ('{p}' -ne '') {{ $ids += (Get-NetTCPConnection -LocalPort {p} -State Listen -ErrorAction SilentlyContinue).OwningProcess }}; \
                 $ids += (Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -like '*{sn}*' }}).ProcessId; \
                 $ids += (Get-CimInstance Win32_Process | Where-Object {{ $_.Name -like 'python*' -and $_.CommandLine -like '*ComfyUI\\main.py*' -and $_.CommandLine -like '*--port {p}*' }}).ProcessId; \
                 $ids | Where-Object {{ $_ }} | Select-Object -Unique | ForEach-Object {{ Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }}",
                p = port,
                sn = script_name
            );
            let _ = crate::proc::hidden("powershell")
                .args(["-NoProfile", "-Command", &ps])
                .output();
        }
        // 2. 按引擎名兜底
        let exe = match s.kind {
            ScriptKind::Strata => "strata",
            ScriptKind::Sd | ScriptKind::Diffusers => "sd-server",
            ScriptKind::Llama => "llama-server",
        };
        let _ = crate::proc::hidden("taskkill")
            .args(["/F", "/IM", &format!("{}.exe", exe)])
            .output();
        // 停止成功后清掉「上次跑在哪个端口」和「pid 记录」：留着它们，下次启动前
        // 若端口被别的东西占着，会误判成「我们起的」，状态又变成假的运行中。
        clear_port_override(&script_key(s));
        clear_launch_pid(&script_key(s));
        crate::tf!("已停止 {} 号", s.num)
    }

    #[cfg(not(target_os = "windows"))]
    {
        // 局域网共享时服务跑在 8090 之类的新端口上，脚本自己的 --stop 只会找原端口，
        // 所以先按「实际监听的端口」把进程收掉。
        let port = port_override_for(&script_key(s)).unwrap_or_else(|| s.port.clone());
        let mut killed = false;
        if let Some(pid) = port_pid(&port) {
            let _ = crate::proc::hidden("kill").args(["-TERM", &pid]).output();
            std::thread::sleep(std::time::Duration::from_millis(900));
            let _ = crate::proc::hidden("kill").args(["-KILL", &pid]).output();
            killed = true;
        }
        // 顺手跑脚本自己的 --stop，清掉它维护的附带状态
        let _ = crate::proc::hidden("bash").arg(&s.path).arg("--stop").output();
        if !killed {
            match s.kind {
                ScriptKind::Strata => {
                    let _ = crate::proc::hidden("pkill").args(["-f", "strata-host"]).output();
                }
                ScriptKind::Sd | ScriptKind::Diffusers => {
                    let _ = crate::proc::hidden("pkill").args(["-f", "sd-server"]).output();
                    let _ = crate::proc::hidden("pkill").args(["-f", "_saya-proxy.py"]).output();
                    let _ = crate::proc::hidden("pkill").args(["-f", "serve_saya.py"]).output();
                }
                ScriptKind::Llama => {
                    let _ = crate::proc::hidden("pkill")
                        .args(["-f", &format!("llama-server .*--port {}", port)])
                        .output();
                }
            }
        }
        clear_port_override(&script_key(s));
        crate::tf!("已停止 {} 号", s.num)
    }
}

/// 一键组合：调用 50-一键脚本。
#[allow(dead_code)] // 一键组合按钮已从界面移除，函数留着备用
pub fn combo(mode: &str) -> String {
    let arg = match mode {
        "all" => "",
        "chat" => "--chat-only",
        "draw" => "--draw-only",
        "stop" => "--stop",
        "status" => "--status",
        _ => "",
    };
    let script = scripts_dir().parent().map(|p| p.join("50-一键-聊天加自拍.sh"));
    let script = match script {
        Some(p) if p.exists() => p,
        _ => {
            // 兜底：从旧目录找
            let old = std::path::PathBuf::from("/home/hermit/Desktop/AI/50-一键-聊天加自拍.sh");
            if old.exists() {
                old
            } else {
                return "找不到 50-一键脚本".to_string();
            }
        }
    };
    let mut cmd = crate::proc::hidden("bash");
    cmd.arg(&script).env("AI_IN_TERMINAL", "1");
    if !arg.is_empty() {
        cmd.arg(arg);
    }
    match cmd.output() {
        Ok(_o) => crate::tf!("一键组合 {} 完成", mode),
        Err(e) => crate::tf!("失败：{}", e),
    }
}

/// 读取日志尾部（供右下角速度/日志显示）。
/// 只读文件尾部（最多 64 KiB）再取最后 N 行。
/// 原来 `read_to_string` 把整个日志读进内存：llama-server 跑久了日志能到
/// 几十上百 MB，而 refresh 每 3 秒在主线程调一次，界面就会一顿一顿的。
fn read_tail_lines(path: &std::path::Path, lines: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return String::new(),
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let cap = 64 * 1024u64;
    let start = len.saturating_sub(cap);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let all: Vec<&str> = text.lines().collect();
    // 从中间截断时第一行可能是半行，丢掉
    let skip = if start > 0 && all.len() > 1 { 1 } else { 0 };
    let tail = &all[skip..];
    let from = tail.len().saturating_sub(lines);
    tail[from..].join("\n")
}

#[derive(Clone, Default)]
pub struct StrataSnapshot {
    pub prefill_tok_s: Option<f64>,
    pub answer_tok_s: Option<f64>,
    pub context: Option<u64>,
    pub held_tokens: Option<u64>,
    pub active: Option<u64>,
    pub slots: Option<u64>,
}

/// 从 scripts/strata-path.bat 里取 strata.cmd 的真实路径（设置页可能填的是
/// `<Strata 目录>/control`，`write_path_env_files` 已把它写对）。
fn strata_cmd_from_env() -> Option<std::path::PathBuf> {
    let bat = scripts_dir().join("strata-path.bat");
    let text = std::fs::read_to_string(bat).ok()?;
    for line in text.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("set \"STRATA=") {
            let p = v.trim_end_matches('"').trim();
            if !p.is_empty() {
                return Some(std::path::PathBuf::from(p));
            }
        }
    }
    None
}

fn strata_preset_from_script(s: &ModelScript) -> Option<String> {
    let text = std::fs::read_to_string(&s.path).ok()?;
    let re = regex::Regex::new("--save-preset\\s+\\\"?([A-Za-z0-9_.-]+)").ok()?;
    re.captures(&text)?.get(1).map(|m| m.as_str().to_string())
}

/// 取 strata 真实 API key（日志里是星号，用 `strata launch --show-key` 拿）。
pub fn strata_api_key(s: &ModelScript) -> Option<String> {
    let cmd = strata_cmd_from_env()?;
    let preset = strata_preset_from_script(s)?;
    // 注意：不能把整条命令拼成一个带引号的字符串塞进 cmd /c——Windows 会对
    // 含引号的参数做 MSVCRT 转义（\"），而 cmd 不认反斜杠转义，会把 \" 当命令名。
    // 分开传参，让 Rust 只给真正含空格的 strata.cmd 路径加引号。
    let key_out = crate::proc::hidden("cmd")
        .args(["/c"])
        .arg(&cmd)
        .args(["launch", "--show-key", "--preset"])
        .arg(&preset)
        .output()
        .ok()?;
    let key = String::from_utf8_lossy(&key_out.stdout).trim().to_string();
    if key.is_empty() {
        None
    } else {
        Some(key)
    }
}

/// 拉一次 strata 服务快照（`strata monitor --once --json`）。
pub fn strata_snapshot(s: &ModelScript) -> Option<StrataSnapshot> {
    let cmd = strata_cmd_from_env()?;
    let _preset = strata_preset_from_script(s)?;
    let key = strata_api_key(s)?;
    let out = crate::proc::hidden("cmd")
        .args(["/c"])
        .arg(&cmd)
        .args([
            "monitor",
            "--once",
            "--output",
            "json",
            "--url",
            &format!("http://127.0.0.1:{}", s.port),
            "--credential-env",
            "STRATA_API_KEY",
            "--timeout",
            "4",
        ])
        .env("STRATA_API_KEY", &key)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let start = text.find('{')?;
    let v: serde_json::Value = serde_json::from_str(&text[start..]).ok()?;
    let snap = &v["snapshot"];
    let mut s = StrataSnapshot::default();
    s.prefill_tok_s = snap["rates"]["prefill_tok_s"].as_f64();
    s.answer_tok_s = snap["rates"]["answer_tok_s"].as_f64();
    s.context = snap["model"]["context"].as_u64();
    s.active = snap["work"]["active"].as_u64();
    s.slots = snap["work"]["slots_effective"].as_u64();
    s.held_tokens = snap["work"]["slots"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|x| x["held_tokens"].as_u64()).sum());
    Some(s)
}

pub fn read_log_tail(s: &ModelScript, lines: usize) -> String {
    read_tail_lines(&s.log_actual_path(), lines)
}

/// 清空某个脚本的日志文件（详情页「清空日志」按钮）。
/// 文件被运行中的进程占着时返回 false，界面提示一下即可。
pub fn clear_log(s: &ModelScript) -> bool {
    std::fs::File::create(s.log_path()).is_ok()
}

/// 从日志里提取速度信息（预填/解码速度，llama.cpp 的 print_timing 行）。
/// 返回 (预填速度, 解码速度)，未推理过则为空字符串。
/// llama.cpp 格式：`prompt eval time = ... (170.69 tokens per second)` / `eval time = ... (56.25 tokens per second)`。
pub fn extract_speed(log: &str) -> (String, String) {
    let mut prompt = String::new(); // 预填速度
    let mut eval = String::new();   // 解码速度

    for line in log.lines() {
        // 匹配 "tokens per second" 或 "t/s"
        let is_prompt = line.contains("prompt eval");
        let is_eval = line.contains("eval time") && !line.contains("prompt eval");

        let speed = if line.contains("tokens per second") {
            // 找 "NNN.NN tokens per second"，提取 NNN.NN
            if let Some(idx) = line.find("tokens per second") {
                let prefix = &line[..idx];
                let mut num = String::new();
                for ch in prefix.chars().rev() {
                    if ch.is_ascii_digit() || ch == '.' {
                        num.push(ch);
                    } else if !num.is_empty() {
                        break;
                    }
                }
                let num: String = num.chars().rev().collect();
                if num.is_empty() {
                    None
                } else {
                    Some(format!("{} t/s", num))
                }
            } else {
                None
            }
        } else if line.contains("t/s") {
            // 兜底：兼容 "t/s" 格式
            if let Some(idx) = line.find("t/s") {
                let prefix = &line[..idx];
                let mut num = String::new();
                for ch in prefix.chars().rev() {
                    if ch.is_ascii_digit() || ch == '.' {
                        num.push(ch);
                    } else if !num.is_empty() {
                        break;
                    }
                }
                let num: String = num.chars().rev().collect();
                if num.is_empty() {
                    None
                } else {
                    Some(format!("{} t/s", num))
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some(sp) = speed {
            if is_prompt && prompt.is_empty() {
                prompt = sp;
            } else if is_eval && eval.is_empty() {
                eval = sp;
            } else if prompt.is_empty() {
                prompt = sp;
            } else if eval.is_empty() {
                eval = sp;
            }
        }
    }

    (prompt, eval)
}

/// 运行时统计（预填/解码速度、草稿接受率、KV 上下文）。
#[derive(Clone, Default)]
pub struct RuntimeStats {
    pub prompt_speed: String,
    pub eval_speed: String,
    pub draft_accept: String,
    pub kv_ctx: String,
}

/// 从日志提取运行时统计。各项无数据则为空字符串。
pub fn extract_stats(log: &str) -> RuntimeStats {
    let (prompt_speed, eval_speed) = extract_speed(log);

    // 草稿接受率：draft acceptance = 0.75926 ( 41 accepted / 54 generated)
    let mut draft_accept = String::new();
    for line in log.lines() {
        if line.contains("draft acceptance") {
            if let Some(idx) = line.find("draft acceptance") {
                let rest = &line[idx + "draft acceptance".len()..];
                // 找 = 后面的数字
                if let Some(eq) = rest.find('=') {
                    let num = rest[eq + 1..].trim().split_whitespace().next().unwrap_or("");
                    if let Ok(v) = num.parse::<f64>() {
                        draft_accept = format!("{:.1}%", v * 100.0);
                    }
                }
            }
            break;
        }
    }

    // KV 上下文：n_ctx_slot = 262144
    let mut kv_ctx = String::new();
    for line in log.lines() {
        if line.contains("n_ctx_slot") {
            if let Some(idx) = line.find("n_ctx_slot") {
                let rest = &line[idx + "n_ctx_slot".len()..];
                if let Some(eq) = rest.find('=') {
                    // 提取数字（去掉逗号等）
                    let raw = rest[eq + 1..].trim().split_whitespace().next().unwrap_or("");
                    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
                    if let Ok(v) = digits.parse::<u64>() {
                        // 转成 K 显示
                        if v % 1024 == 0 {
                            kv_ctx = format!("{}K", v / 1024);
                        } else {
                            kv_ctx = format!("{}", v);
                        }
                    }
                }
            }
            break;
        }
    }

    RuntimeStats {
        prompt_speed,
        eval_speed,
        draft_accept,
        kv_ctx,
    }
}

/// 调参参数（对齐 win11 版）。只针对 llama.cpp 组。
#[derive(Clone, Default)]
pub struct TuneParams {
    pub ctx: String,        // -c / --ctx-size
    pub kv: String,         // -ctk/-ctv
    pub fa: String,         // -fa on/off
    pub ngl: String,        // -ngl
    pub threads: String,    // -t
    pub batch: String,      // -b
    pub parallel: String,   // -np
    pub think: String,      // --reasoning on/off 或 -rea
    pub vision: String,     // --mmproj 有无
}

impl TuneParams {
    /// 从脚本内容解析当前参数值（未设置则空字符串）。
    pub fn from_content(content: &str) -> Self {
        let get_flag = |flags: &[&str]| -> String {
            // 返回标志后面的值，或 "on"（开关型）
            for line in content.lines() {
                let line = line.trim();
                for f in flags {
                    if line.starts_with(f) {
                        let rest = line.trim_start_matches(f).trim();
                        // 取第一个 token
                        let val = rest.split_whitespace().next().unwrap_or("").trim_matches('"').trim_matches('\'');
                        if val.is_empty() {
                            return "on".to_string();
                        }
                        return val.to_string();
                    }
                }
            }
            String::new()
        };
        let get_num = |flags: &[&str]| -> String {
            get_flag(flags).trim_matches(|c: char| !c.is_ascii_digit()).to_string()
        };

        // ctx
        let ctx = get_num(&["--ctx-size", "-c "]);
        // kv: 从 -ctk/-ctv 取值（两者通常一致）
        let kv = get_flag(&["-ctk ", "-ctv ", "--cache-type-k "]);
        // fa
        let fa = get_flag(&["-fa ", "--flash-attn "]);
        // ngl
        let ngl = get_num(&["-ngl ", "--gpu-layers "]);
        // threads
        let threads = get_num(&["-t ", "--threads "]);
        // batch
        let batch = get_num(&["-b ", "--batch-size "]);
        // parallel
        let parallel = get_num(&["-np ", "--parallel "]);
        // think: --reasoning 或 -rea
        let think = get_flag(&["--reasoning ", "-rea "]);
        // vision: 是否有 --mmproj
        let vision = if content.contains("--mmproj") { "on".to_string() } else { "off".to_string() };

        TuneParams { ctx, kv, fa, ngl, threads, batch, parallel, think, vision }
    }
}

/// 把调参结果写回脚本（只改 llama.cpp 组，用正则替换 ARGS 里的参数值）。
/// 返回新的脚本内容。
pub fn apply_tune(content: &str, p: &TuneParams) -> String {
    use regex::Regex;
    let mut out = content.to_string();

    // (参数名, 新值)；新值非空才替换
    let flag_value: Vec<(&str, &str)> = vec![
        ("--ctx-size", &p.ctx),
        ("-ctk", &p.kv),
        ("-ctv", &p.kv),
        ("-fa", &p.fa),
        ("-ngl", &p.ngl),
        ("-t", &p.threads),
        ("-b", &p.batch),
        ("-np", &p.parallel),
        ("--reasoning", &p.think),
    ];

    for (flag, val) in flag_value {
        if val.trim().is_empty() {
            continue;
        }
        let re = Regex::new(&format!(r"{}\s+\S+", regex::escape(flag))).unwrap();
        out = re.replace(&out, format!("{} {}", flag, val.trim())).to_string();
    }

    // vision 开关：off 时摘掉 --mmproj 行
    if p.vision == "off" {
        let re = Regex::new(r#"(?m)^\s*--mmproj\s+\S+.*\n"#).unwrap();
        out = re.replace_all(&out, "").to_string();
    }

    out
}

/// Strata 引擎启动前可改的参数（对齐 `strata launch` 的 --context/--parallel/--kv/--drafting）。
#[derive(Clone, Default)]
pub struct StrataTuneParams {
    pub context: String,  // --context 8k..512k
    pub parallel: String, // --parallel 1..16（空=引擎按显卡决定）
    pub kv: String,       // --kv int8/q4_0/k8v4/fp16
    pub drafting: String, // --drafting auto/mtp/dflash2/off
}

impl StrataTuneParams {
    pub fn from_content(content: &str) -> Self {
        let get = |flag: &str| -> String {
            for line in content.lines() {
                let l = line.trim();
                if let Some(idx) = l.find(&format!("{} ", flag)) {
                    let rest = &l[idx + flag.len()..];
                    let v = rest.trim_start().split_whitespace().next().unwrap_or("");
                    let v = v.trim_matches('"').trim_matches('\'');
                    if !v.is_empty() && !v.starts_with('%') && !v.starts_with('^') {
                        return v.to_string();
                    }
                }
            }
            String::new()
        };
        StrataTuneParams {
            context: get("--context"),
            parallel: get("--parallel"),
            kv: get("--kv"),
            drafting: get("--drafting"),
        }
    }
}

/// 把 Strata 调参写回脚本：已有参数就替换值，没有就插在 `launch` 后面。
pub fn apply_strata_tune(content: &str, p: &StrataTuneParams) -> String {
    use regex::Regex;
    let mut out = content.to_string();
    for (flag, val) in [
        ("--context", &p.context),
        ("--parallel", &p.parallel),
        ("--kv", &p.kv),
        ("--drafting", &p.drafting),
    ] {
        let v = val.trim();
        if v.is_empty() {
            continue;
        }
        let re = Regex::new(&format!(r"{}\s+\S+", regex::escape(flag))).unwrap();
        if re.is_match(&out) {
            out = re.replace(&out, format!("{} {}", flag, v)).to_string();
        } else if let Some(pos) = out.find(" launch ") {
            let ins = format!(" launch {} {}", flag, v);
            out.replace_range(pos..pos + " launch".len(), &ins);
        }
    }
    out
}

/// 读取脚本的元数据注释行值（`@name` / `@note` 等）。
pub fn read_meta(path: &std::path::Path, key: &str) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    for line in content.lines() {
        let mut rest = line.trim();
        for pre in ["#", "rem ", "REM ", "Rem ", "::"] {
            if let Some(r) = rest.strip_prefix(pre) {
                rest = r.trim_start();
            }
        }
        if let Some(v) = rest.strip_prefix(key) {
            if v.is_empty() || v.starts_with(char::is_whitespace) || v.starts_with(':') {
                let v = v.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// 写入或替换脚本的元数据注释行（`@name` / `@note` 等）。
/// .bat 用 `rem @key value` 前缀，其他用 `# @key value`；没有该行时插在文件开头（跳过 shebang / @echo off）。
pub fn set_meta(path: &std::path::Path, key: &str, value: &str) -> std::io::Result<()> {
    let content = std::fs::read_to_string(path)?;
    let is_bat = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("bat"))
        .unwrap_or(false);
    let prefix = if is_bat { "rem" } else { "#" };
    let clean: String = value.chars().filter(|c| *c != '\r' && *c != '\n').collect();
    let new_line = format!("{} {} {}", prefix, key, clean.trim());

    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
    let mut replaced = false;
    for line in lines.iter_mut() {
        let mut rest = line.trim();
        for pre in ["#", "rem ", "REM ", "Rem ", "::"] {
            if let Some(r) = rest.strip_prefix(pre) {
                rest = r.trim_start();
            }
        }
        if rest.starts_with(key) {
            *line = new_line.clone();
            replaced = true;
            break;
        }
    }
    if !replaced {
        let mut at = 0usize;
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim();
            if t.starts_with("#!") || t.eq_ignore_ascii_case("@echo off") {
                at = i + 1;
            } else if t.is_empty() {
                continue;
            } else {
                break;
            }
        }
        lines.insert(at, new_line);
    }
    // 保持原文件的换行风格：Windows 的 .bat 写成纯 LF 会被 cmd 按块撕行
    let sep = if content.contains("\r\n") { "\r\n" } else { "\n" };
    std::fs::write(path, lines.join(sep) + sep)
}

/// 模型库里直接启动的模型是否在跑（按端口判断）。
pub fn model_running(model: &crate::model_store::LlamaModel, procs: &str) -> bool {
    let key = format!("m:{}", model.name);
    let port = match port_override_for(&key) {
        Some(p) => p,
        None if model.port.is_empty() => model_default_port(model).to_string(),
        None => model.port.clone(),
    };
    if !port_listening(&port) {
        return false;
    }
    // 端口在监听也可能是别的程序占着（比如 ComfyUI 也占 8081），再看模型文件名确认一下
    let name = std::path::Path::new(&model.path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if name.is_empty() || procs.is_empty() {
        return true;
    }
    procs.contains(name)
}

/// 修改脚本端口：改写 PORT= 变量和 @port 元数据。
pub fn update_port(content: &str, new_port: &str) -> String {
    use regex::Regex;
    let mut out = content.to_string();

    // 1. 改 @port 元数据
    let meta = Regex::new(r"(?m)^# @port \d+\s*$").unwrap();
    if meta.is_match(&out) {
        out = meta.replace(&out, format!("# @port {}", new_port)).to_string();
    } else {
        // 没有 @port 元数据就在文件开头加（简单起见跳过，靠 PORT= 变量）
    }

    // 2. 改 PORT= 变量（.sh: PORT=8092 / .bat: set "PORT=8292"）
    let sh = Regex::new(r"(?m)^PORT=\d+\s*$").unwrap();
    if sh.is_match(&out) {
        out = sh.replace(&out, format!("PORT={}", new_port)).to_string();
    }
    let bat = Regex::new(r#"(?m)^(set\s+")?PORT=\d+(")?\s*$"#).unwrap();
    if bat.is_match(&out) {
        out = bat.replace(&out, format!("PORT={}", new_port)).to_string();
    }

    out
}

/// 从脚本内容提取模型文件的完整路径（展开 $HOME）。
pub fn extract_model_path(content: &str) -> Option<String> {
    let v = extract_var(content, "MODEL")?;
    // 展开 $HOME / %USERPROFILE%
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    let v = v.replace("$HOME", &home).replace("${HOME}", &home);
    if !v.is_empty() {
        return Some(v);
    }
    None
}

/// 基准测试单组结果。
#[derive(Clone, Debug)]
pub struct BenchPoint {
    pub label: String,
    pub ngl: i32,
    pub fa: String,
    pub tps: f64, // tokens per second（tg 生成速度）
}

/// 实测基准优化：跑 llama-bench 测多组参数，返回结果列表（按 tps 降序）。
/// 返回 None 表示无法获取模型路径。
pub fn bench_optimize(s: &ModelScript) -> Option<Vec<BenchPoint>> {
    let content = s.read_content();
    let model = extract_model_path(&content)?;

    // llama-bench 路径：优先从脚本的 LLAMA_DIR 提取，否则用默认路径
    let llama_bin = {
        if let Some(dir) = extract_var(&content, "LLAMA_DIR") {
            let exe = if is_windows() { "llama-bench.exe" } else { "llama-bench" };
            format!("{}/{}", dir.trim_end_matches(['/', '\\']), exe)
        } else {
            #[cfg(target_os = "windows")]
            { "llama-bench.exe".to_string() }
            #[cfg(not(target_os = "windows"))]
            {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());
                format!("{}/llama.cpp/build-v100/bin/llama-bench", home)
            }
        }
    };

    // 测试矩阵：ngl 99（全 GPU）配 fa on/off，ngl 0（纯 CPU）对照
    let combos: Vec<(i32, &str)> = vec![
        (99, "on"),
        (99, "off"),
        (0, "on"),
    ];

    let mut results = Vec::new();
    for (ngl, fa) in combos {
        let label = if ngl == 99 {
            format!("GPU(ngl99) fa={}", fa)
        } else {
            format!("CPU(ngl0) fa={}", fa)
        };
        let mut cmd = crate::proc::hidden(&llama_bin);
        cmd.arg("-m").arg(&model)
            .arg("-ngl").arg(ngl.to_string())
            .arg("-fa").arg(fa)
            .arg("-n").arg("128")
            .arg("-p").arg("256")
            .arg("-r").arg("1")
            .arg("--no-warmup");
        // AMD ROCm 需要指定 GFX 版本（仅 Linux AMD）
        #[cfg(not(target_os = "windows"))]
        cmd.env("HSA_OVERRIDE_GFX_VERSION", "10.3.0");
        let out = cmd.output().ok()?;

        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let tps = parse_bench_tg(&stdout);
        results.push(BenchPoint {
            label,
            ngl,
            fa: fa.to_string(),
            tps,
        });
    }

    // 按 tps 降序
    results.sort_by(|a, b| b.tps.partial_cmp(&a.tps).unwrap_or(std::cmp::Ordering::Equal));
    Some(results)
}

/// 对任意 .gguf 模型自动调优：跑 llama-bench 测 ngl/fa 组合，返回最优参数集。
/// `llama_bin_dir` 为含 llama-bench 的目录，`model_path` 为 .gguf 路径。
/// 返回 None 表示 bench 失败（如找不到 llama-bench）。
// ============ GGUF 头解析：算 KV cache 好定 ctx ============

/// GGUF 头里挑出来的、算 KV cache 用得上的几个数。
#[derive(Clone, Default)]
pub struct GgufMeta {
    /// general.architecture，比如 qwen4exp / qwen35 / qwen35moe / gemma4 / hy_v3
    pub arch: String,
    pub block_count: u64,
    pub head_count: u64,
    pub head_count_kv: u64,
    pub embedding_length: u64,
    pub context_length: u64,
    /// 显式给的 key/value 维度（Qwen 这类会给，比 embedding/heads 更准）
    pub key_length: u64,
    pub value_length: u64,
    /// 混合注意力模型（Qwen3.5 这类）：每隔 N 层才有一层全注意力，只有这些层占 KV
    pub full_attention_interval: u64,
}

impl GgufMeta {
    /// 每 token 的 KV cache 字节数（f16 存 K 和 V，各一份）。
    pub fn kv_bytes_per_token(&self) -> u64 {
        if self.head_count_kv == 0 || self.head_count == 0 || self.embedding_length == 0 {
            return 0;
        }
        let head_dim = self.embedding_length / self.head_count;
        let k = if self.key_length > 0 { self.key_length } else { head_dim };
        let v = if self.value_length > 0 { self.value_length } else { head_dim };
        // 混合注意力：只有 1/full_attention_interval 的层真正存 KV（SSM 层没有）
        let layers = if self.full_attention_interval > 0 {
            self.block_count / self.full_attention_interval
        } else {
            self.block_count
        };
        if layers == 0 {
            return 0;
        }
        // k + v 两份，每份 f16 两个字节
        layers * self.head_count_kv * (k + v) * 2
    }
}

struct GgufCursor<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> GgufCursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.p;
        let e = s.checked_add(n)?;
        if e > self.d.len() {
            return None;
        }
        self.p = e;
        Some(&self.d[s..e])
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Option<u64> {
        let b = self.take(8)?;
        Some(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u64()? as usize;
        let b = self.take(n)?;
        Some(String::from_utf8_lossy(b).to_string())
    }
    /// 按 GGUF 的类型编号跳过一段值。
    fn skip(&mut self, ty: u32) -> Option<()> {
        match ty {
            0 | 1 | 7 => {
                self.take(1)?;
            }
            2 | 3 => {
                self.take(2)?;
            }
            4 | 5 | 6 => {
                self.take(4)?;
            }
            10 | 11 | 12 => {
                self.take(8)?;
            }
            8 => {
                self.string()?;
            }
            9 => {
                let et = self.u32()?;
                let n = self.u64()?;
                for _ in 0..n {
                    self.skip(et)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// 只读 gguf 头部的 metadata（不加载权重）。失败返回 None，调用方当「不知道」处理。
///
/// 注意 key 的前缀跟着 `general.architecture` 走：llama 模型是 `llama.block_count`，
/// Qwen3.5 是 `qwen35.block_count`，所以必须先读出架构名再按 `<arch>.<字段>` 取值。
pub fn read_gguf_meta(path: &str) -> Option<GgufMeta> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 64 * 1024 * 1024];
    let mut filled = 0usize;
    while filled < buf.len() {
        match f.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => break,
        }
    }
    buf.truncate(filled);
    let mut c = GgufCursor { d: &buf, p: 0 };
    if c.take(4)? != b"GGUF" {
        return None;
    }
    let _version = c.u32()?;
    let _tensor_count = c.u64()?;
    let kv_count = c.u64()?;

    let mut meta = GgufMeta::default();
    let mut arch = String::new();
    for _ in 0..kv_count {
        let key = c.string()?;
        let ty = c.u32()?;
        let mut num: Option<u64> = None;
        let mut text: Option<String> = None;
        let mut arr_max: Option<u64> = None;
        match ty {
            4 => num = c.u32().map(|v| v as u64),
            10 => num = c.u64(),
            8 => text = c.string(),
            9 => {
                // head_count_kv / full_attention_interval 这类有时是每层一个值的数组，取最大值
                let et = c.u32()?;
                let n = c.u64()?;
                if et == 4 {
                    for _ in 0..n {
                        let v = c.u32()? as u64;
                        arr_max = Some(arr_max.map_or(v, |m: u64| m.max(v)));
                    }
                } else {
                    for _ in 0..n {
                        c.skip(et)?;
                    }
                }
            }
            _ => {
                c.skip(ty)?;
            }
        }
        if key == "general.architecture" {
            arch = text.unwrap_or_default();
            continue;
        }
        let n = num.or(arr_max).unwrap_or(0);
        let suffix = if arch.is_empty() {
            key.as_str()
        } else if let Some(rest) = key.strip_prefix(&format!("{}.", arch)) {
            rest
        } else {
            continue; // tokenizer./general.* 之类的其他命名空间
        };
        match suffix {
            "block_count" => meta.block_count = n,
            "attention.head_count" => meta.head_count = n,
            "attention.head_count_kv" => meta.head_count_kv = n,
            "embedding_length" => meta.embedding_length = n,
            "context_length" => meta.context_length = n,
            "attention.key_length" => meta.key_length = n,
            "attention.value_length" => meta.value_length = n,
            "full_attention_interval" => meta.full_attention_interval = n,
            _ => {}
        }
    }
    meta.arch = arch;
    if meta.block_count == 0 || meta.head_count == 0 {
        return None;
    }
    // 老模型可能缺 head_count_kv，退化成 MHA
    if meta.head_count_kv == 0 {
        meta.head_count_kv = meta.head_count;
    }
    Some(meta)
}

/// gguf 架构 → 该用哪个引擎跑。
///
/// Strata 只认它自己实现过的模型类，支持的架构名由
/// `system::strata_supported_archs()` 在运行时探测（分架构引擎目录 + 主引擎内置），
/// 其它架构（qwen35 / qwen2 / gemma4 / hy_v3 / hunyuan-dense …）扔给 Strata 会直接报
/// 「this model type is not supported by the Strata engine」，所以这些只能走 llama.cpp。
pub fn engine_for_arch(arch: &str) -> &'static str {
    let a = arch.trim().to_ascii_lowercase();
    if a.is_empty() {
        return "llama";
    }
    static CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let supported = CACHE.get_or_init(crate::system::strata_supported_archs);
    if supported.iter().any(|s| s == &a) {
        "strata"
    } else {
        "llama"
    }
}

/// 这个模型最终该用哪个引擎：用户手选优先，否则按缓存的 arch 判断（读不到就 llama.cpp，
/// llama.cpp 覆盖面更广，失败率更低）。
pub fn resolve_engine(m: &crate::model_store::LlamaModel) -> &'static str {
    match m.engine.trim().to_ascii_lowercase().as_str() {
        "llama" => "llama",
        "strata" => "strata",
        _ => {
            if m.arch.is_empty() {
                "llama"
            } else {
                engine_for_arch(&m.arch)
            }
        }
    }
}

/// 模型库条目没写端口时的默认值：按解析出的引擎给（llama 8092 / strata 8192）。
pub fn model_default_port(m: &crate::model_store::LlamaModel) -> &'static str {
    if resolve_engine(m) == "strata" {
        "8192"
    } else {
        "8092"
    }
}

/// 显存（MB）：返回 (已用, 总共)。
fn vram_mb() -> Option<(u64, u64)> {
    #[cfg(target_os = "windows")]
    {
        let out = crate::proc::hidden("nvidia-smi")
            .args([
                "--query-gpu=memory.used,memory.total",
                "--format=csv,noheader,nounits",
            ])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().next()?;
        let mut it = line.split(',');
        let used = it.next()?.trim().parse::<u64>().ok()?;
        let total = it.next()?.trim().parse::<u64>().ok()?;
        return Some((used, total));
    }
    #[cfg(not(target_os = "windows"))]
    {
        for card in 0..8 {
            let u = format!("/sys/class/drm/card{}/device/mem_info_vram_used", card);
            let t = format!("/sys/class/drm/card{}/device/mem_info_vram_total", card);
            if let (Ok(u), Ok(t)) = (std::fs::read_to_string(&u), std::fs::read_to_string(&t)) {
                if let (Ok(u), Ok(t)) = (u.trim().parse::<u64>(), t.trim().parse::<u64>()) {
                    return Some((u / 1048576, t / 1048576));
                }
            }
        }
        None
    }
}

/// CPU 物理核数（不是超线程数，llama.cpp 用物理核最快）。
pub fn physical_cores() -> usize {
    #[cfg(target_os = "windows")]
    {
        let out = crate::proc::hidden("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-CimInstance Win32_Processor | Measure-Object -Property NumberOfCores -Sum).Sum",
            ])
            .output();
        if let Ok(o) = out {
            if let Ok(n) = String::from_utf8_lossy(&o.stdout).trim().parse::<usize>() {
                if n > 0 {
                    return n;
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(t) = std::fs::read_to_string("/proc/cpuinfo") {
            let n = t
                .lines()
                .filter(|l| l.starts_with("cpu cores"))
                .filter_map(|l| l.split(':').nth(1))
                .filter_map(|v| v.trim().parse::<usize>().ok())
                .max()
                .unwrap_or(0);
            if n > 0 {
                return n;
            }
        }
    }
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).max(1))
        .unwrap_or(4)
}

/// 按显存余量估一个能塞下的 ctx（取 2 的幂，且不超过模型训练长度）。
fn estimate_ctx(model_path: &str, meta: &GgufMeta) -> String {
    let kv = meta.kv_bytes_per_token();
    let file_size = std::fs::metadata(model_path).map(|m| m.len()).unwrap_or(0);
    let Some((used, total)) = vram_mb() else {
        return String::new();
    };
    if kv == 0 {
        return String::new();
    }
    // 当前占用里含桌面/浏览器，按调优时的实测占用留出来
    let free = total.saturating_sub(used) as u64 * 1024 * 1024;
    // 权重按 1.1 倍（激活/量化开销）；再留 3GB 给 CUDA context / compute buffer
    // （实测 9B Q4 + 262144 ctx 会把 20GB 卡吃到 19.5GB，必须留足余量）
    let usable = free
        .saturating_sub(file_size + file_size / 10)
        .saturating_sub(3 * 1024 * 1024 * 1024);
    // 再打 85 折，避免刚好卡在边界上导致启动即 OOM
    let usable = usable * 85 / 100;
    let mut ctx = (usable / kv) as u64;
    if meta.context_length > 0 {
        ctx = ctx.min(meta.context_length);
    }
    // 取不超过它的最大 2 的幂，夹在 2048..262144
    let mut pow = 2048u64;
    while pow * 2 <= ctx && pow * 2 <= 262144 {
        pow *= 2;
    }
    ctx = pow.max(2048).min(262144);
    ctx.to_string()
}

pub fn auto_tune_model(llama_bin_dir: &str, model_path: &str) -> Option<crate::model_store::ModelParams> {
    let exe = if is_windows() { "llama-bench.exe" } else { "llama-bench" };
    let bench = std::path::Path::new(llama_bin_dir).join(exe);
    if !bench.exists() {
        return None;
    }

    // 测试矩阵
    let combos: Vec<(i32, &str)> = vec![
        (99, "on"),
        (99, "off"),
        (0, "on"),
    ];

    let mut best_ngl = 99;
    let mut best_fa = "on".to_string();
    let mut best_tps = 0.0;

    for (ngl, fa) in combos {
        let mut cmd = crate::proc::hidden(&bench);
        cmd.arg("-m").arg(model_path)
            .arg("-ngl").arg(ngl.to_string())
            .arg("-fa").arg(fa)
            .arg("-n").arg("128")
            .arg("-p").arg("256")
            .arg("-r").arg("1")
            .arg("--no-warmup");
        #[cfg(not(target_os = "windows"))]
        cmd.env("HSA_OVERRIDE_GFX_VERSION", "10.3.0");
        let out = cmd.output().ok()?;
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let tps = parse_bench_tg(&stdout);
        if tps > best_tps {
            best_tps = tps;
            best_ngl = ngl;
            best_fa = fa.to_string();
        }
    }

    // ctx 按 gguf 头 + 当前显存余量估；读不出头就留空（= 用 llama.cpp 默认）
    let ctx = match read_gguf_meta(model_path) {
        Some(meta) => estimate_ctx(model_path, &meta),
        None => String::new(),
    };
    Some(crate::model_store::ModelParams {
        ctx,
        ngl: best_ngl.to_string(),
        fa: best_fa,
        // 物理核数：超线程对 llama.cpp 反而慢
        threads: physical_cores().to_string(),
        // 显存宽松给 2048，紧就退到 512
        batch: "2048".to_string(),
        parallel: "1".to_string(),
        extra: String::new(),
        // llama.cpp 的自动调优不碰 Strata 专用项，留空即用默认（int8 / skip）
        kv: String::new(),
        tune: String::new(),
    })
}

/// 从 llama-bench 的 md 输出解析生成速度（tg 行的 t/s）。
fn parse_bench_tg(md: &str) -> f64 {
    for line in md.lines() {
        if !line.contains("tg") {
            continue;
        }
        // 排除表头行（含 "test" 或 "t/s"）
        if line.contains("test") || line.contains("t/s") {
            continue;
        }
        // 取最后一个 |...| 单元格的数值
        let cells: Vec<&str> = line.split('|').collect();
        if let Some(last) = cells.iter().rev().find(|c| !c.trim().is_empty()) {
            let last = last.trim();
            // 提取数字（可能带 ± 误差，取第一个数字）
            let num: String = last.chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if let Ok(v) = num.parse::<f64>() {
                return v;
            }
        }
    }
    0.0
}

/// 自动识别根目录：从给定根目录找含目标可执行文件的目录。
/// 规则：先看根目录本身，再看 bin/ 子目录，再递归查找（最多 2 层）。
/// 返回找到的目录（含可执行文件），找不到返回原根目录。
pub fn find_exec_dir(root: &str, exe: &str) -> String {
    use std::path::Path;
    let root_path = Path::new(root);
    if !root_path.is_dir() {
        return root.to_string();
    }

    // 1. 根目录本身
    if root_path.join(exe).exists() {
        return root.to_string();
    }

    // 2. 递归查找（最多 2 层深），优先 bin/ 目录
    let mut found_bin: Option<std::path::PathBuf> = None;
    let mut found_other: Option<std::path::PathBuf> = None;
    let mut stack: Vec<(std::path::PathBuf, usize)> = vec![(root_path.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 2 {
            continue;
        }
        let ok = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in ok.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            if p.join(exe).exists() {
                let is_bin = p.file_name().map(|n| n == "bin").unwrap_or(false);
                if is_bin && found_bin.is_none() {
                    found_bin = Some(p.clone());
                } else if found_other.is_none() {
                    found_other = Some(p.clone());
                }
            }
            stack.push((p, depth + 1));
        }
    }

    if let Some(p) = found_bin {
        return p.display().to_string();
    }
    if let Some(p) = found_other {
        return p.display().to_string();
    }

    // 找不到就返回原根目录（用户自己判断）
    root.to_string()
}

/// 平台当前的可执行文件后缀。
fn exe_suffix() -> &'static str {
    if is_windows() {
        ".exe"
    } else {
        ""
    }
}

/// 找 llama.cpp 目录（自动识别 bin，含 llama-server）。
pub fn resolve_llama_dir(root: &str) -> String {
    find_exec_dir(root, &format!("llama-server{}", exe_suffix()))
}

/// 找 sd.cpp 目录（含 sd-server）。
pub fn resolve_sd_dir(root: &str) -> String {
    find_exec_dir(root, &format!("sd-server{}", exe_suffix()))
}

/// 获取 llama.cpp 版本号：运行 llama-server --version 并解析。
/// 返回版本字符串（如 "1.0.0-dev (build 1, commit b1b770d)"），找不到返回空。
/// llama.cpp 的「当前版本」指针：`current.txt` 里写构建目录名（如 llama-b12833-windows-cuda135-x64）。
/// 升级 llama.cpp 只需改这一个文件，启动器不用重新配置。
pub fn llama_current_pointer() -> Option<String> {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            roots.push(d.to_path_buf());
        }
    }
    roots.push(std::path::PathBuf::from(r"D:\llama"));
    roots.push(std::path::PathBuf::from(r"C:\llama"));
    for root in roots {
        let ptr = root.join("current.txt");
        let Ok(text) = std::fs::read_to_string(&ptr) else {
            continue;
        };
        let name = text.trim().trim_matches('"');
        if name.is_empty() {
            continue;
        }
        let dir = root.join(name);
        if dir.exists() {
            return Some(dir.display().to_string());
        }
    }
    None
}

/// 实际使用的 llama.cpp 目录：配置里填了就用手填的，留空则跟随 `current.txt`。
pub fn llama_dir_resolved(configured: &str) -> String {
    let c = configured.trim();
    if !c.is_empty() {
        return c.to_string();
    }
    llama_current_pointer().unwrap_or_default()
}

/// 把「版本路径」写成脚本可以 `call` 的单一来源文件。
///
/// 动机：llama.cpp 每升级一次，几十个脚本里写死的 `set "LLAMA_DIR=D:\llama\llama-bxxxxx-..."`
/// 就全部过期，挨个改不现实。改成脚本统一 `call "%~dp0..\llama-path.bat"` 之后，
/// 升级只要改 scripts\llama-path.bat 里那一行。
///
/// strata-path.bat **不在这里生成**：strata 的安装位置由主人自己维护，程序不覆盖它。
pub fn write_path_env_files(paths: &LaunchPaths) -> std::io::Result<()> {
    let dir = scripts_dir();
    std::fs::create_dir_all(&dir)?;
    let llama = llama_dir_resolved(&paths.llama);
    let items = [
        ("llama-path.bat", "LLAMA_DIR", llama),
        ("comfy-path.bat", "WORK_DIR", paths.comfy.clone()),
        ("sd-path.bat", "SD_DIR", paths.sd.clone()),
    ];
    for (name, var, val) in items {
        let mut body = String::with_capacity(200);
        body.push_str("@echo off\r\n");
        body.push_str(&format!(
            "rem 全启动器 {var} 的唯一来源：升级／搬家只改这一行，所有脚本自动跟随\r\n"
        ));
        body.push_str(&format!("set \"{var}={val}\"\r\n"));
        std::fs::write(dir.join(name), body)?;
    }

    // Strata 特殊：路径是「安装根目录」，脚本要用 STRATA_ROOT + STRATA 两个变量；
    // 设置页选过目录就自动重写，没选（空）则保留主人手写的那份，不覆盖。
    //
    // 注意：设置页的文件夹选择器很容易选到 `<Strata>\control`（bin 就在它下面），
    // 以前直接把它当根写进 STRATA_ROOT，脚本展开成
    // `<Strata>\control\control\bin\strata.cmd`，cmd 找不到文件、退出码 0，
    // 界面上就表现为「启动后立刻退出（退出码 0）」。这里两种层级都认。
    if !paths.strata.trim().is_empty() {
        let raw = paths.strata.trim();
        let direct = std::path::Path::new(raw)
            .join("control")
            .join("bin")
            .join("strata.cmd");
        let as_control = std::path::Path::new(raw).join("bin").join("strata.cmd");
        // 不像安装根、也不像 control 目录（路径敲错/还没装）时不覆盖，免得越写越坏
        if !direct.is_file() && !as_control.is_file() {
            return Ok(());
        }
        let root = if !direct.is_file() && as_control.is_file() {
            std::path::Path::new(raw)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| raw.to_string())
        } else {
            raw.to_string()
        };
        let cmd = std::path::Path::new(&root)
            .join("control")
            .join("bin")
            .join("strata.cmd");
        let mut body = String::with_capacity(320);
        body.push_str("@echo off\r\n");
        body.push_str("rem 全启动器 STRATA_ROOT / STRATA 的唯一来源：设置页选 Strata 目录后自动重写\r\n");
        body.push_str(&format!("set \"STRATA_ROOT={root}\"\r\n"));
        body.push_str(&format!("set \"STRATA={}\"\r\n", cmd.display()));
        std::fs::write(dir.join("strata-path.bat"), body)?;
    }
    Ok(())
}

pub fn llama_version(llama_dir: &str) -> String {
    let server = std::path::Path::new(llama_dir).join(format!("llama-server{}", exe_suffix()));
    if !server.exists() {
        return String::new();
    }
    let out = crate::proc::hidden(&server).arg("--version").output();
    match out {
        Ok(o) => {
            // llama-server 把 --version 打到 stderr（stdout 是空的），两边都要读
            let mut text = String::from_utf8_lossy(&o.stdout).to_string();
            text.push_str(&String::from_utf8_lossy(&o.stderr));
            parse_llama_version(&text)
        }
        Err(_) => String::new(),
    }
}

/// 从 llama-server --version 输出解析版本号。
/// 格式：`version: 1.0.0-dev (build 1, commit b1b770d)`
fn parse_llama_version(out: &str) -> String {
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("version:") {
            let v = rest.trim();
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    String::new()
}

/// 检测模型是否支持视觉：检查同目录是否有 mmproj 文件。
/// 返回找到的 mmproj 路径（None = 不支持视觉）。
pub fn find_mmproj(model_path: &str) -> Option<String> {
    let model = std::path::Path::new(model_path);
    let dir = model.parent()?;
    let entries = std::fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
        if name.ends_with(".gguf") && name.contains("mmproj") {
            return Some(p.display().to_string());
        }
    }
    None
}

    #[test]
    fn test_render_comfy_script() {
        let body = render_comfy_script("D:\\ComfyUI_windows_portable", "20");
        assert!(body.contains("@num 20"), "缺少编号头");
        assert!(body.contains("@kind comfyui"), "缺少 kind 头");
        assert!(body.contains("--port"), "缺少端口参数");
        assert!(body.contains("ComfyUI"), "缺少 main.py 路径");
        if cfg!(windows) {
            assert!(body.contains("\r\n"), "bat 必须 CRLF");
            assert!(!body.replace("\r\n", "").contains('\n'), "不能混入裸 LF");
        }
    }

/// 从 strata 脚本内容里解析 `--model XXX`（`strata tune auto` 的 target）。
///
/// 只认命令意义上的行（跳过 `rem` / `#` / `::` 注释），支持 `--model x` 与
/// `--model=x` 两种写法；取不到返回空串，调用方据此禁用调参按钮。
pub fn strata_model_of(content: &str) -> String {
    for raw in content.lines() {
        let t = raw.trim();
        if t.is_empty()
            || t.starts_with('#')
            || t.starts_with("::")
            || t.to_lowercase().starts_with("rem ")
            || t == "rem"
        {
            continue;
        }
        if let Some(pos) = t.find("--model") {
            let mut rest = &t[pos + "--model".len()..];
            rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix('=') {
                rest = r.trim_start();
            }
            let v: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
                .collect();
            if !v.is_empty() {
                return v;
            }
        }
    }
    String::new()
}

/// 同步跑一次 strata CLI，返回 stdout+stderr 合并文本。
///
/// 只用于 `--plan` / `presets list` 这类几秒钟就返回的命令；真正跑调参用
/// 后台线程（它会跑二十分钟）。
pub fn run_strata_cli(bin: &str, args: &[&str]) -> String {
    let bin = bin.trim();
    if bin.is_empty() {
        return String::new();
    }
    let mut cmd = if bin.ends_with(".cmd") || bin.ends_with(".bat") {
        let mut c = crate::proc::hidden("cmd");
        c.arg("/c").arg(bin);
        c
    } else {
        crate::proc::hidden(bin)
    };
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    match cmd.output() {
        Ok(o) => {
            let mut t = String::from_utf8_lossy(&o.stdout).to_string();
            let e = String::from_utf8_lossy(&o.stderr);
            if !e.trim().is_empty() {
                if !t.trim().is_empty() {
                    t.push('\n');
                }
                t.push_str(&e);
            }
            t
        }
        Err(e) => format!("执行失败：{}", e),
    }
}

#[cfg(test)]
mod engine_tests {
    use super::*;

    #[test]
    fn test_engine_for_arch() {
        // Strata 引擎实现过的三类
        assert_eq!(engine_for_arch("qwen4exp"), "strata");
        assert_eq!(engine_for_arch("inkling2"), "strata");
        assert_eq!(engine_for_arch("qwen35moe"), "strata");
        assert_eq!(engine_for_arch("Qwen35MoE"), "strata", "大小写不敏感");
        // 只有 llama.cpp 认识的
        assert_eq!(engine_for_arch("qwen35"), "llama");
        assert_eq!(engine_for_arch("qwen2"), "llama");
        assert_eq!(engine_for_arch("gemma4"), "llama");
        assert_eq!(engine_for_arch("hy_v3"), "llama");
        assert_eq!(engine_for_arch("hunyuan-dense"), "llama");
        assert_eq!(engine_for_arch(""), "llama", "架构读不到要保守退回 llama.cpp");
    }

    #[test]
    fn test_resolve_engine() {
        let mk = |engine: &str, arch: &str| crate::model_store::LlamaModel {
            engine: engine.to_string(),
            arch: arch.to_string(),
            ..Default::default()
        };
        // auto：按架构
        assert_eq!(resolve_engine(&mk("", "qwen4exp")), "strata");
        assert_eq!(resolve_engine(&mk("", "qwen2")), "llama");
        assert_eq!(resolve_engine(&mk("", "")), "llama");
        // 手选优先，架构再支持也听人的
        assert_eq!(resolve_engine(&mk("llama", "qwen4exp")), "llama");
        // 手选 strata 就算架构不支持也照办（用户知道自己在干嘛）
        assert_eq!(resolve_engine(&mk("strata", "qwen2")), "strata");
        // 认不出的值当自动
        assert_eq!(resolve_engine(&mk("whatever", "qwen35moe")), "strata");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_read_gguf_meta_real() {
        // 本机有模型文件时才跑（CI / 别的机器上跳过）
        let candidates = [
            r"E:\Moden\models\qwen35-9b-defiant-fable\Qwen3.5-9B-The-Defiant-Fable-Uncnr-Heretic-NEO-MAX-Q4_K_M.gguf",
            r"E:\Moden\models\index-mt9b\Index-Translate-9B-Q4_K_M.gguf",
        ];
        let Some(path) = candidates.iter().find(|p| std::path::Path::new(p).exists()) else {
            eprintln!("skip: 本机没有测试用的 gguf");
            return;
        };
        let meta = super::read_gguf_meta(path).expect("应该能读出 gguf 头");
        eprintln!(
            "blocks={} heads={} heads_kv={} embd={} k={} v={} moe_interval={} n_ctx_train={} kv_per_token={}B",
            meta.block_count,
            meta.head_count,
            meta.head_count_kv,
            meta.embedding_length,
            meta.key_length,
            meta.value_length,
            meta.full_attention_interval,
            meta.context_length,
            meta.kv_bytes_per_token()
        );
        assert!(meta.block_count > 0);
        assert!(meta.head_count > 0);
        assert!(meta.head_count_kv > 0 && meta.head_count_kv <= meta.head_count);
        assert!(meta.embedding_length > 0);
        assert!(meta.kv_bytes_per_token() > 0);
        eprintln!("估算 ctx = {}", super::estimate_ctx(path, &meta));
    }

    #[test]
    fn test_comfy_pure_args() {
        let base = std::env::temp_dir().join("ai_launcher_pure_test");
        let nodes = base.join("custom_nodes");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(nodes.join("FreeVideo")).unwrap();
        std::fs::create_dir_all(nodes.join("comfyui-kjnodes")).unwrap();
        std::fs::create_dir_all(nodes.join("ComfyUI-Manager")).unwrap();
        std::fs::create_dir_all(nodes.join("__pycache__")).unwrap();

        let args = super::comfy_pure_args(&base.to_string_lossy());
        assert!(args.contains("--disable-all-custom-nodes"), "{}", args);
        assert!(args.contains("--whitelist-custom-nodes"), "{}", args);
        assert!(args.contains("comfyui-kjnodes"), "{}", args);
        assert!(args.contains("ComfyUI-Manager"), "{}", args);
        // FreeVideo 必须被排除在外，__pycache__ 也不该进白名单
        assert!(!args.contains("FreeVideo"), "{}", args);
        assert!(!args.contains("__pycache__"), "{}", args);

        // 目录不存在时安静返回空串，不能 panic
        assert_eq!(super::comfy_pure_args("C:/__no_such_dir__"), "");
        assert_eq!(super::comfy_pure_args(""), "");
        let _ = std::fs::remove_dir_all(&base);
    }

    use super::*;

    #[test]
    fn test_find_exec_dir() {
        // 用临时目录模拟：root/build-v100/bin/llama-server
        let tmp = std::env::temp_dir().join("ai-launcher-test-find");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("build-v100/bin")).unwrap();
        std::fs::create_dir_all(tmp.join("build/bin")).unwrap();
        std::fs::write(tmp.join("build-v100/bin/llama-server"), "x").unwrap();
        std::fs::write(tmp.join("build/bin/llama-server"), "x").unwrap();

        let root = tmp.display().to_string();
        let found = find_exec_dir(&root, "llama-server");
        // 应找到某个 bin 目录（含 llama-server）
        assert!(found.contains("bin"), "应找到 bin 子目录，实际: {}", found);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_find_mmproj() {
        let tmp = std::env::temp_dir().join("ai-launcher-test-mmproj");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("model.gguf"), "x").unwrap();
        std::fs::write(tmp.join("model.mmproj-Q8_0.gguf"), "x").unwrap();

        let found = find_mmproj(&tmp.join("model.gguf").display().to_string());
        assert!(found.is_some(), "应找到 mmproj 文件");
        assert!(found.unwrap().contains("mmproj"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_scripts_dir_is_usable() {
        // 目录必须存在且可写：否则导入脚本时 std::fs::copy 会报 os error 3
        let d = scripts_dir();
        assert!(d.is_dir(), "scripts_dir 不存在: {}", d.display());
        let probe = d.join(".write_probe");
        std::fs::write(&probe, b"x").expect("scripts_dir 不可写");
        let _ = std::fs::remove_file(&probe);
    }

    #[test]
    fn test_check_and_fix_script_paths() {
        let dir = std::env::temp_dir().join("ail_path_test");
        let _ = std::fs::create_dir_all(&dir);
        let fp = dir.join("98-test.bat");
        std::fs::write(
            &fp,
            "@echo off\r\nset \"LLAMA=D:\\llama\\llama-OLD-1\"\r\n\"%LLAMA%\\llama-server.exe\"\r\n",
        )
        .unwrap();
        let s = ModelScript {
            num: "98".into(),
            name: "98-test".into(),
            kind: ScriptKind::Llama,
            port: "8099".into(),
            path: fp.clone(),
            running: false,
            loading: false,
            model_files: Vec::new(),
        };
        let issues = check_script_paths(&[s.clone()], "D:\\llama\\llama-NEW-2", "", "", "");
        assert_eq!(issues.len(), 1, "{:?}", issues);
        assert!(issues[0].path.contains("llama-OLD-1"), "{:?}", issues[0]);
        let n = fix_script_paths(&s, &issues).unwrap();
        assert_eq!(n, 1);
        let after = std::fs::read_to_string(&fp).unwrap();
        assert!(after.contains("llama-NEW-2"), "{}", after);
        assert!(after.contains("\r\n"), "必须保留 CRLF");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_debug_listening_ports() {
        let set = listening_ports();
        let mut v: Vec<&String> = set.iter().collect();
        v.sort();
        println!("COUNT={} PORTS={:?}", set.len(), v);
    }

    #[test]
    fn test_meta_roundtrip() {
        let tmp = std::env::temp_dir().join("ai-launcher-test-meta");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // .bat：已有 @name 行，改值后读回
        let bat = tmp.join("30-x.bat");
        std::fs::write(&bat, "@echo off\r\nrem @name 旧名字\r\nrem @port 8080\r\n").unwrap();
        set_meta(&bat, "@name", "新名字").unwrap();
        assert_eq!(read_meta(&bat, "@name").as_deref(), Some("新名字"));
        let txt = std::fs::read_to_string(&bat).unwrap();
        assert!(txt.contains("rem @name 新名字"));
        assert!(!txt.contains("旧名字"));

        // .sh：没有该行时插在 shebang 之后
        let sh = tmp.join("31-y.sh");
        std::fs::write(&sh, "#!/bin/bash\nPORT=8080\n").unwrap();
        set_meta(&sh, "@note", "备注内容").unwrap();
        assert_eq!(read_meta(&sh, "@note").as_deref(), Some("备注内容"));
        let txt2 = std::fs::read_to_string(&sh).unwrap();
        assert!(txt2.contains("# @note 备注内容"));
        assert_eq!(txt2.lines().next(), Some("#!/bin/bash"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_resolve_output_dir() {
        // 用户指定了就原样用（前后空白会被去掉）
        assert_eq!(resolve_output_dir("C:\\X", "  D:\\pics  "), "D:\\pics");
        // 没指定 + 目录不存在：仍然给出 <root>\output 这个约定路径
        let auto = resolve_output_dir("C:\\definitely-not-here-9x8", "");
        assert!(auto.ends_with("output"), "got {auto}");
        // 连 ComfyUI 目录都没设 → 空
        assert_eq!(resolve_output_dir("", ""), "");
    }

    #[test]
    fn test_workflow_name_strip() {
        // 工作流文件名带编号时，生成的条目名不该重复编号
        assert_eq!(wf_display_name("01_文生图_Z-Image-Turbo-INT8"), "文生图_Z-Image-Turbo-INT8");
        assert_eq!(wf_display_name("10-只做立绘_狐耳少女生图"), "只做立绘_狐耳少女生图");
        assert_eq!(wf_display_name("无编号工作流"), "无编号工作流");
        assert_eq!(wf_display_name("01"), "01");
    }

    #[test]
    fn test_comfy_url_with_workflow_encodes() {
        let u = comfy_url_with_workflow_at("8081", Some("02_文生图_Qwen-Image-2.1-无审查.json"));
        assert!(u.starts_with("http://127.0.0.1:8081/?workflow="), "{}", u);
        assert!(u.contains("%E6%96%87"), "中文应被百分号编码: {}", u);
        assert!(!u.contains(' '), "不该有裸空格: {}", u);
        let plain = comfy_url_with_workflow_at("8090", None);
        assert_eq!(plain, "http://127.0.0.1:8090/");
    }

    #[test]
    fn test_model_rename() {
        let mut store = crate::model_store::ModelStore::default();
        for name in ["a", "b"] {
            store.models.push(crate::model_store::LlamaModel {
                name: name.to_string(),
                ..Default::default()
            });
        }
        assert!(store.rename("a", "c"));
        assert!(store.models.iter().any(|x| x.name == "c"));
        assert!(!store.rename("c", "b"), "重名应失败");
        assert!(!store.rename("nope", "z"), "不存在的名字应失败");
    }

    #[test]
    fn test_update_port() {
        let content = "# @num 01\n# @port 8080\n\n#!/bin/bash\nPORT=8080\n";
        let updated = update_port(content, "8088");
        assert!(updated.contains("# @port 8088"), "元数据 @port 应改为 8088");
        assert!(updated.contains("PORT=8088"), "PORT 变量应改为 8088");
        assert!(!updated.contains("8080"), "不应残留 8080");
    }

    #[test]
    fn test_parse_llama_version() {
        let out = "version: 1.0.0-dev (build 1, commit b1b770d)\nbuilt with Clang 22.0.0 for Linux x86_64\n";
        assert_eq!(parse_llama_version(out), "1.0.0-dev (build 1, commit b1b770d)");
    }

    #[test]
    fn test_scan() {
        let scripts = scan_scripts();
        println!("扫描到 {} 个脚本", scripts.len());
        for s in &scripts {
            println!("  {} [{}] :{}  {}", s.num, s.kind.label(), s.port, s.name);
            assert_eq!(s.num.len(), 2, "编号应为两位数字");
            assert!(!s.name.is_empty(), "名字不应为空");
        }
    }


    #[test]
    fn test_extract_speed() {
        let log = r#"0.06.528.701 I slot print_timing: id 0 | task 0 | prompt eval time = 82.02 ms / 14 tokens ( 5.86 ms per token, 170.69 tokens per second)
0.06.528.705 I slot print_timing: id 0 | task 0 | eval time = 515.51 ms / 30 tokens ( 17.78 ms per token, 56.25 tokens per second)
"#;
        let (prompt, eval) = extract_speed(log);
        assert_eq!(prompt, "170.69 t/s", "预填速度应为 170.69 t/s，实际: {}", prompt);
        assert_eq!(eval, "56.25 t/s", "解码速度应为 56.25 t/s，实际: {}", eval);
    }

    #[test]
    fn test_extract_stats() {
        let log = r#"0.02.816.647 I srv load_model: initializing, n_slots = 1, n_ctx_slot = 262144, kv_unified = 'false'
0.07.404.431 I slot print_timing: prompt eval time = 77.88 ms / 18 tokens ( 231.14 tokens per second)
0.07.404.435 I slot print_timing: eval time = 1397.93 ms / 80 tokens ( 56.51 tokens per second)
0.12.660.130 I slot print_timing: draft acceptance = 0.75926 ( 41 accepted / 54 generated), mean len = 3.28
"#;
        let stats = extract_stats(log);
        assert_eq!(stats.prompt_speed, "231.14 t/s");
        assert_eq!(stats.eval_speed, "56.51 t/s");
        assert_eq!(stats.draft_accept, "75.9%");
        assert_eq!(stats.kv_ctx, "256K");
    }

    #[test]
    fn test_parse_bench_tg() {
        let md = r#"| model                          |       size |     params | backend    | ngl |  fa |            test |                  t/s |
| ------------------------------ | ---------: | ---------: | ---------- | --: | --: | --------------: | -------------------: |
| qwen35 9B Q6_K                 |   7.03 GiB |     9.20 B | ROCm       |  99 |   1 |           pp256 |        893.16 ± 0.00 |
| qwen35 9B Q6_K                 |   7.03 GiB |     9.20 B | ROCm       |  99 |   1 |           tg128 |         57.85 ± 0.00 |
"#;
        let tps = parse_bench_tg(md);
        assert_eq!(tps, 57.85, "应解析出 tg128 的 57.85，实际: {}", tps);
    }

    #[test]
    fn test_tune_parse_and_apply() {
        let content = r#"ARGS=(
  --ctx-size 8192
  -ngl 99
  -fa on
  -t 6
)
"#;
        let p = TuneParams::from_content(content);
        assert_eq!(p.ctx, "8192");
        assert_eq!(p.ngl, "99");
        assert_eq!(p.fa, "on");
        assert_eq!(p.threads, "6");

        // 修改 ctx 和 threads
        let mut p2 = p.clone();
        p2.ctx = "16384".to_string();
        p2.threads = "8".to_string();
        let out = apply_tune(content, &p2);
        assert!(out.contains("--ctx-size 16384"), "ctx 应替换为 16384，实际: {}", out);
        assert!(out.contains("-t 8"), "threads 应替换为 8，实际: {}", out);
        assert!(out.contains("-ngl 99"), "未改的 ngl 应保留");
    }
    /// 真实起停测试：只在 Linux 上手动跑（会真的拉起 llama-server 读 7GB 模型）。
    /// 用法：AI_LAUNCHER_LIVE_TEST=1 cargo test --release --target-dir ... test_live_start_stop -- --ignored --nocapture
    #[test]
    #[ignore = "会真的启动引擎，需要 AI_LAUNCHER_LIVE_TEST=1"]
    #[cfg(not(target_os = "windows"))]
    fn test_live_start_stop_linux() {
        if std::env::var("AI_LAUNCHER_LIVE_TEST").is_err() {
            println!("未设置 AI_LAUNCHER_LIVE_TEST=1，跳过");
            return;
        }
        let all = super::scan_scripts();
        let s = match all.iter().find(|x| x.num == "01") {
            Some(v) => v.clone(),
            None => {
                println!("没有 01 号脚本，跳过");
                return;
            }
        };
        println!("[目标] {} {} :{}", s.num, s.name, s.port);
        let paths = super::LaunchPaths {
            llama: String::new(),
            sd: String::new(),
            comfy: String::new(),
            strata: String::new(),
            comfy_pure: true,
            open_browser: false,
        };
        let msg = super::start_script(&s, &all, &paths, None).unwrap_or_else(|e| e);
        println!("[start] {}", msg);

        let mut up = false;
        for i in 1..=40 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let procs = crate::system::all_processes();
            let (running, loading) = super::run_state(&s, &procs, &std::collections::HashSet::new());
            let listening = super::port_listening(&s.port);
            println!("[{:2}s] running={} loading={} listening={}", i, running, loading, listening);
            if running {
                up = true;
                break;
            }
        }
        let log = s.log_path();
        let tail = super::read_tail_lines(&log, 5);
        if !tail.trim().is_empty() {
            println!("[日志尾部]\n{}", tail);
        }
        assert!(up, "40 秒内没有起来");

        let msg2 = super::stop_script(&s);
        println!("[stop] {}", msg2);
        std::thread::sleep(std::time::Duration::from_secs(5));
        assert!(!super::port_listening(&s.port), "停止后端口仍被占用");
        println!("[OK] 起停闭环通过");
    }
    /// 真实端口冲突测试：占住 8080 后启动应被拒绝。
    #[test]
    #[ignore = "需要 AI_LAUNCHER_LIVE_TEST=1"]
    #[cfg(not(target_os = "windows"))]
    fn test_live_port_conflict_linux() {
        if std::env::var("AI_LAUNCHER_LIVE_TEST").is_err() {
            println!("未设置 AI_LAUNCHER_LIVE_TEST=1，跳过");
            return;
        }
        let mut hog = match std::process::Command::new("python3")
            .args([
                "-c",
                "import socket,time;s=socket.socket();s.bind(('0.0.0.0',8080));s.listen(1);time.sleep(120)",
            ])
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                println!("python3 起不来，跳过: {}", e);
                return;
            }
        };
        std::thread::sleep(std::time::Duration::from_secs(2));
        // 端口缓存 TTL 1200ms，等它过期再看
        std::thread::sleep(std::time::Duration::from_millis(1400));
        println!("[占用检查] 8080 listening = {}", super::port_listening("8080"));
        let all = super::scan_scripts();
        let s = all.iter().find(|x| x.num == "01").unwrap().clone();
        let paths = super::LaunchPaths {
            llama: String::new(),
            sd: String::new(),
            comfy: String::new(),
            strata: String::new(),
            comfy_pure: true,
            open_browser: false,
        };
        let msg = super::start_script(&s, &all, &paths, None).unwrap_or_else(|e| e);
        println!("[冲突提示] {}", msg);
        let _ = hog.kill();
        let _ = hog.wait();
        assert!(msg.contains("已被占用"), "应提示端口冲突，实际: {}", msg);
    }

    /// 调优相关探测：物理核心、显存、GGUF 头。
    #[test]
    #[ignore = "需要 AI_LAUNCHER_LIVE_TEST=1"]
    #[cfg(not(target_os = "windows"))]
    fn test_live_tune_probe_linux() {
        if std::env::var("AI_LAUNCHER_LIVE_TEST").is_err() {
            println!("未设置 AI_LAUNCHER_LIVE_TEST=1，跳过");
            return;
        }
        let cores = super::physical_cores();
        let vram = super::vram_mb();
        println!("[核心] {}", cores);
        println!("[显存] {:?}", vram);
        assert!(cores > 0, "物理核心数应大于 0");

        let model = "/home/hermit/Documents/Strata/Models/index-mt9b/Index-Translate-9B.Q6_K.gguf";
        if !std::path::Path::new(model).exists() {
            println!("[gguf] {} 不存在，跳过", model);
            return;
        }
        let meta = super::read_gguf_meta(model).expect("应能读出 gguf 头");
        println!(
            "[gguf] blocks={} heads={} heads_kv={} k={} v={} interval={} n_ctx_train={}",
            meta.block_count,
            meta.head_count,
            meta.head_count_kv,
            meta.key_length,
            meta.value_length,
            meta.full_attention_interval,
            meta.context_length
        );
        println!("[kv] 每 token {} 字节", meta.kv_bytes_per_token());
        assert!(meta.block_count > 0 && meta.context_length > 0);
        let ctx = super::estimate_ctx(model, &meta);
        println!("[估算 ctx] {:?}", ctx);
    }

    /// 局域网共享时走独立端口：应真的监听到 8090 而不是脚本里的 8080。
    #[test]
    #[ignore = "需要 AI_LAUNCHER_LIVE_TEST=1，会真的启动引擎"]
    #[cfg(not(target_os = "windows"))]
    fn test_live_lan_override_linux() {
        if std::env::var("AI_LAUNCHER_LIVE_TEST").is_err() {
            println!("未设置 AI_LAUNCHER_LIVE_TEST=1，跳过");
            return;
        }
        let all = super::scan_scripts();
        let s = all.iter().find(|x| x.num == "01").unwrap().clone();
        let paths = super::LaunchPaths {
            llama: String::new(),
            sd: String::new(),
            comfy: String::new(),
            strata: String::new(),
            comfy_pure: true,
            open_browser: false,
        };
        super::set_lan_share(true);
        let msg = super::start_script(&s, &all, &paths, Some("8090")).unwrap_or_else(|e| e);
        println!("[start] {}", msg);
        let mut ok = false;
        for i in 1..=40 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let listening = super::port_listening("8090");
            println!("[{:2}s] 8090 listening={}", i, listening);
            if listening {
                ok = true;
                break;
            }
        }
        let stop_msg = super::stop_script(&s);
        println!("[stop] {}", stop_msg);
        super::set_lan_share(false);
        assert!(ok, "局域网端口 8090 没监听");
        std::thread::sleep(std::time::Duration::from_secs(4));
        assert!(!super::port_listening("8090"), "停止后 8090 仍占用");
    }

}
