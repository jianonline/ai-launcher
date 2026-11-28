//! 系统状态探测：显存、温度、GPU 利用率、进程列表。
//! 跨平台：Linux 读 sysfs（AMD ROCm），Windows 读 nvidia-smi。


#[derive(Default, Clone)]
pub struct SystemStatus {
    pub vram: String,
    pub temp: String,
    pub util: String,
}

impl SystemStatus {
    pub fn probe() -> Self {
        Self {
            vram: read_vram(),
            temp: read_temp(),
            util: read_gpu_util(),
        }
    }
}

/// 运行一个命令并返回 stdout 字符串。
fn run_stdout(cmd: &str, args: &[&str]) -> String {
    crate::proc::hidden(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

// ============ Linux：AMD ROCm sysfs ============
#[cfg(not(target_os = "windows"))]
fn read_vram() -> String {
    for card in 0..8 {
        let used_path = format!("/sys/class/drm/card{}/device/mem_info_vram_used", card);
        let total_path = format!("/sys/class/drm/card{}/device/mem_info_vram_total", card);
        if let Ok(used) = std::fs::read_to_string(&used_path) {
            if let Ok(used) = used.trim().parse::<f64>() {
                let used_gb = used / 1073741824.0;
                if let Ok(total) = std::fs::read_to_string(&total_path) {
                    if let Ok(total) = total.trim().parse::<f64>() {
                        let total_gb = total / 1073741824.0;
                        return format!("{:.1} / {:.1} GB", used_gb, total_gb);
                    }
                }
                return format!("{:.1} GB", used_gb);
            }
        }
    }
    "?".to_string()
}

#[cfg(not(target_os = "windows"))]
fn read_temp() -> String {
    for card in 0..8 {
        for hwmon in 0..8 {
            let p = format!("/sys/class/drm/card{}/device/hwmon/hwmon{}/temp1_input", card, hwmon);
            if let Ok(v) = std::fs::read_to_string(&p) {
                if let Ok(t) = v.trim().parse::<f64>() {
                    return format!("{:.0}°C", t / 1000.0);
                }
            }
        }
    }
    "-".to_string()
}

#[cfg(not(target_os = "windows"))]
fn read_gpu_util() -> String {
    for card in 0..8 {
        let p = format!("/sys/class/drm/card{}/device/gpu_busy_percent", card);
        if let Ok(v) = std::fs::read_to_string(&p) {
            if let Ok(u) = v.trim().parse::<i64>() {
                return format!("{}%", u);
            }
        }
    }
    "-".to_string()
}

#[cfg(not(target_os = "windows"))]
pub fn all_processes() -> String {
    // 输出 "<进程名>|<命令行>"：run_state 靠进程名精确判断引擎在不在跑，
    // 只匹配命令行会撞上「命令行里恰好提到 llama-server」的无关进程。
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
                out.push_str("|");
                out.push_str(line);
                out.push_str("|\n");
            }
        }
    }
    out
}

// ============ Windows：NVIDIA nvidia-smi ============
#[cfg(target_os = "windows")]
fn read_vram() -> String {
    // nvidia-smi --query-gpu=memory.used,memory.total --format=csv,noheader,nounits
    let out = run_stdout(
        "nvidia-smi",
        &["--query-gpu=memory.used,memory.total", "--format=csv,noheader,nounits"],
    );
    if let Some(line) = out.lines().next() {
        let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if parts.len() >= 2 {
            if let (Ok(used), Ok(total)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                // nvidia-smi 单位是 MiB
                return format!("{:.1} / {:.1} GB", used / 1024.0, total / 1024.0);
            }
        }
    }
    "?".to_string()
}

#[cfg(target_os = "windows")]
fn read_temp() -> String {
    let out = run_stdout(
        "nvidia-smi",
        &["--query-gpu=temperature.gpu", "--format=csv,noheader,nounits"],
    );
    if let Some(t) = out.lines().next().and_then(|l| l.trim().parse::<f64>().ok()) {
        return format!("{:.0}°C", t);
    }
    "-".to_string()
}

#[cfg(target_os = "windows")]
fn read_gpu_util() -> String {
    let out = run_stdout(
        "nvidia-smi",
        &["--query-gpu=utilization.gpu", "--format=csv,noheader,nounits"],
    );
    if let Some(u) = out.lines().next().and_then(|l| l.trim().parse::<f64>().ok()) {
        return format!("{:.0}%", u);
    }
    "-".to_string()
}

#[cfg(target_os = "windows")]
pub fn all_processes() -> String {
    // 必须拿到完整命令行：run_state 用 model_files 里的模型路径做指纹匹配，
    // 而 tasklist 只有进程名，model_files 非空时永远匹配不上 → 状态永远「未运行」。
    // wmic 在 Win11 24H2 起已移除，改用 Get-CimInstance。
    let ps = run_stdout(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            // 同样带上进程名："<Name>|<CommandLine>"
            "Get-CimInstance Win32_Process | ForEach-Object { '{0}|{1}|{2}' -f $_.ProcessId, $_.Name, $_.CommandLine }",
        ],
    );
    if !ps.trim().is_empty() {
        return ps;
    }
    // 兜底：PowerShell 不可用时至少给进程名（命令行指纹会失效，但列表不至于全空）
    run_stdout("tasklist", &["/FO", "CSV"])
}

// ============ Strata 引擎探测（跨平台） ============

/// Strata 引擎探测结果。
#[derive(Clone, Debug, Default)]
pub struct StrataInfo {
    /// 安装根目录（如 ~/.local/share/strata）
    pub root: String,
    /// 版本号（如 0.2.22 或 build 0.1.69）
    pub version: String,
    /// 可执行文件路径（预留，供以后直接启动 Strata 用）
    #[allow(dead_code)]
    pub bin: String,
}

impl StrataInfo {
    /// 探测 Strata 引擎的安装位置和版本号。
    /// 优先用 `strata --version` 拿版本，找不到命令则尝试常见安装目录。
    pub fn probe() -> Self {
        Self::probe_with_hint(None)
    }

    /// 带目录提示的探测：设置页填了 strata 目录时优先用那里的可执行文件。
    pub fn probe_with_hint(hint: Option<&str>) -> Self {
        let exe = if cfg!(target_os = "windows") { "strata.exe" } else { "strata" };

        // 1. 找 strata 命令（显式目录 → PATH → 常见安装位置）
        let bin = find_strata_bin(exe, hint);

        // 2. 读版本
        let version = match &bin {
            Some(b) => {
                let out = run_stdout(b, &["--version"]);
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

/// 找 strata 可执行文件路径（PATH 优先，其次常见位置）。
fn find_strata_bin(exe: &str, hint: Option<&str>) -> Option<String> {
    use std::path::{Path, PathBuf};

    /// 在一个目录里找 exe 本身、bin/exe、以及 engine-*/ 子目录里的 exe
    fn look_in_dir(dir: &Path, exe: &str) -> Option<String> {
        let direct = dir.join(exe);
        if direct.is_file() {
            return Some(direct.display().to_string());
        }
        let in_bin = dir.join("bin").join(exe);
        if in_bin.is_file() {
            return Some(in_bin.display().to_string());
        }
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut subs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            subs.sort();
            subs.reverse(); // 版本号大的排前面
            for sub in subs {
                if !sub.is_dir() {
                    continue;
                }
                let cand = sub.join(exe);
                if cand.is_file() {
                    return Some(cand.display().to_string());
                }
                let cand2 = sub.join("bin").join(exe);
                if cand2.is_file() {
                    return Some(cand2.display().to_string());
                }
            }
        }
        None
    }

    // 0. 设置页指定的目录优先
    if let Some(dir) = hint {
        let d = dir.trim();
        if !d.is_empty() {
            if let Some(p) = look_in_dir(Path::new(d), exe) {
                return Some(p);
            }
        }
    }

    // 1. ~/.local/bin（Linux 常见安装位置）
    if let Some(home) = std::env::var_os("HOME") {
        let path = PathBuf::from(&home).join(".local").join("bin").join(exe);
        if path.is_file() {
            return Some(path.display().to_string());
        }
    }

    // 2. Windows 常见安装目录
    #[cfg(target_os = "windows")]
    {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(v) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(&v).join("strata"));
            dirs.push(PathBuf::from(&v).join("Strata"));
        }
        if let Some(v) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(&v).join("strata"));
        }
        for drive in ["D:", "C:", "E:"] {
            dirs.push(PathBuf::from(format!("{}{}strata-official", drive, "\\")));
            dirs.push(PathBuf::from(format!("{}{}Strata", drive, "\\")));
            dirs.push(PathBuf::from(format!("{}{}strata", drive, "\\")));
        }
        for d in dirs {
            if let Some(p) = look_in_dir(&d, exe) {
                return Some(p);
            }
        }
    }

    // 3. PATH：Windows 用 where，其他用 sh -c command -v
    #[cfg(target_os = "windows")]
    let out = run_stdout("where", &[exe]);
    #[cfg(not(target_os = "windows"))]
    let out = run_stdout("sh", &["-c", &format!("command -v {}", exe)]);
    if let Some(p) = out.lines().next().map(|s| s.trim().to_string()) {
        if !p.is_empty() && std::path::Path::new(&p).is_file() {
            return Some(p);
        }
    }
    None
}

/// 从 `strata --version` 输出解析版本号。
/// 格式：`strata 0.2.22 (build 0.1.69; python 3.12.15 ...)`
fn parse_strata_version(out: &str) -> String {
    // 找 "strata X.Y.Z" 或 "build X.Y.Z"
    for line in out.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("strata ") {
            let v: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            if !v.is_empty() {
                return v;
            }
        }
        if line.contains("build ") {
            if let Some(idx) = line.find("build ") {
                let rest = &line[idx + 6..];
                let v: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                if !v.is_empty() {
                    return format!("build {}", v);
                }
            }
        }
    }
    String::new()
}

/// 从 bin 路径推断安装根目录：往上找名字含 "strata" 的目录。
fn infer_strata_root(bin: &str) -> String {
    let path = std::path::Path::new(bin);
    let mut cur = path.parent();
    while let Some(dir) = cur {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let lower = name.to_ascii_lowercase();
        // 安装根目录本身
        if lower.contains("strata") && !lower.starts_with("engine") {
            return dir.display().to_string();
        }
        // D:\strata-official\engine-0.1.59\strata.exe → 根目录是 engine-* 的父目录
        if lower.starts_with("engine-") || lower.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
            if let Some(parent) = dir.parent() {
                let pname = parent.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !pname.is_empty() {
                    return parent.display().to_string();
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
    String::new()
}

/// Strata 最新版本查询结果。
#[derive(Clone, Debug, Default)]
pub struct StrataLatest {
    /// 最新版本号（如 0.2.22）
    pub version: String,
    /// 是否比当前已安装版本新
    pub is_newer: bool,
}

/// 检测 Strata 最新版本：查 GitHub releases/latest API。
/// 返回 None 表示查询失败（无网络等）。
/// 跨平台：Windows 用 PowerShell Invoke-RestMethod，Linux 用 curl。
pub fn check_strata_latest() -> Option<StrataLatest> {
    let url = "https://api.github.com/repos/Niko1221/Strata/releases/latest";

    #[cfg(target_os = "windows")]
    let body = {
        // Windows 用 PowerShell 的 Invoke-RestMethod（系统自带，无依赖）
        let ps = format!(
            "try {{ (Invoke-RestMethod -Uri '{}' -TimeoutSec 10) | ConvertTo-Json -Compress }} catch {{ exit 1 }}",
            url
        );
        let out = crate::proc::hidden("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    #[cfg(not(target_os = "windows"))]
    let body = {
        let out = crate::proc::hidden("curl")
            .args(["-sL", "--max-time", "10", url])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    // 解析 tag_name（如 "v0.2.22"）
    let tag = extract_json_string(&body, "tag_name")?;
    let version = tag.trim_start_matches('v').to_string();

    // 对比当前版本
    let cur = StrataInfo::probe().version;
    let is_newer = !cur.is_empty() && version != cur;

    Some(StrataLatest { version, is_newer })
}

/// 从 JSON 文本里提取某个字符串字段的值（极简解析，够用即可）。
fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let idx = json.find(&needle)?;
    let rest = &json[idx + needle.len()..];
    let colon = rest.find(':')?;
    let val_start = &rest[colon + 1..];
    let val_start = val_start.trim_start();
    if !val_start.starts_with('"') {
        return None;
    }
    let after_quote = &val_start[1..];
    let end = after_quote.find('"')?;
    Some(after_quote[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_strata_version() {
        let out = "strata 0.2.22 (build 0.1.69; python 3.12.15 at /home/x/.local/share/strata/components/control/0.1.69/python/bin/python3.12)";
        assert_eq!(parse_strata_version(out), "0.2.22");
    }

    #[test]
    fn test_infer_strata_root() {
        // 模拟 ~/.local/share/strata/terminal/current/bin/strata
        let bin = "/home/x/.local/share/strata/terminal/current/bin/strata";
        let root = infer_strata_root(bin);
        assert_eq!(root, "/home/x/.local/share/strata");
    }

    #[test]
    fn test_extract_json_string() {
        let json = r#"{"url":"x","tag_name":"v0.2.22","name":"Strata 0.2.22"}"#;
        assert_eq!(extract_json_string(json, "tag_name"), Some("v0.2.22".to_string()));
        assert_eq!(extract_json_string(json, "name"), Some("Strata 0.2.22".to_string()));
        assert_eq!(extract_json_string(json, "nonexistent"), None);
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

/// 读 .git/HEAD 猜版本：返回 7 位 commit。
fn git_head_short(base: &std::path::Path) -> Option<String> {
    let head = base.join(".git").join("HEAD");
    let s = std::fs::read_to_string(head).ok()?;
    let s = s.trim();
    if let Some(r) = s.strip_prefix("ref: ") {
        let p = base.join(".git").join(r);
        let t = std::fs::read_to_string(&p).ok()?;
        let t = t.trim();
        if t.len() >= 7 {
            return Some(t[..7].to_string());
        }
        None
    } else if s.len() >= 7 {
        Some(s[..7].to_string())
    } else {
        None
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
            if let Ok(o) = crate::proc::hidden(&exe).arg("--version").output() {
                let txt = format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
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

/// 本机局域网 IPv4 地址（去掉回环和 169.254 自动地址）。
pub fn lan_ips() -> Vec<String> {
    #[cfg(target_os = "windows")]
    let raw = run_stdout(
        "powershell",
        &[
            "-NoProfile",
            "-Command",
            "Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' } | ForEach-Object { $_.IPAddress }",
        ],
    );
    #[cfg(not(target_os = "windows"))]
    let raw = run_stdout("hostname", &["-I"]);
    let mut out: Vec<String> = raw
        .split_whitespace()
        .filter(|s| !s.is_empty() && !s.starts_with("127.") && !s.starts_with("169.254."))
        .map(|s| s.to_string())
        .collect();
    out.dedup();
    out
}

/// 让 Windows 防火墙放行一段端口（局域网共享用）。返回给用户看的提示。
pub fn open_firewall(port_range: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        let port = format!("localport={}", port_range);
        let out = run_stdout(
            "netsh",
            &[
                "advfirewall", "firewall", "add", "rule",
                "name=ai-launcher-lan", "dir=in", "action=allow",
                "protocol=TCP", &port, "profile=private,domain",
            ],
        );
        let low = out.to_lowercase();
        if low.contains("确定") || low.contains("ok") || low.contains("okay") || low.contains("done") {
            format!("已放行 TCP {}（规则名 ai-launcher-lan）", port_range)
        } else {
            format!("放行防火墙失败（可能需要在管理员权限下运行）：{}", out.trim())
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = port_range;
        "非 Windows 平台无需此操作，请自行检查 ufw/firewalld 规则".to_string()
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
    fn info(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: None }
    }
    fn good(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: Some(true) }
    }
    fn warn(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: Some(false) }
    }
}

/// 一键体检：系统 / CPU / 内存 / GPU / 磁盘 / 各引擎是否就绪 / 端口占用 / 局域网。
/// 会起若干子进程，**必须在后台线程调用**，别放主线程。
pub fn env_report(cfg: &crate::config::Config) -> Vec<EnvItem> {
    let mut items: Vec<EnvItem> = Vec::new();

    // ── 系统 / CPU / 内存（一条 PowerShell 全拿）────────────────
    let ps = "#ENV\n\
              [Console]::OutputEncoding=[Text.Encoding]::UTF8\n\
              $os=Get-CimInstance Win32_OperatingSystem\n\
              $cpu=Get-CimInstance Win32_Processor | Select-Object -First 1\n\
              ('OS=' + $os.Caption + ' (build ' + $os.BuildNumber + ')').Trim()\n\
              ('CPU=' + $cpu.Name.Trim() + ' / ' + $cpu.NumberOfCores + ' 核 ' + $cpu.NumberOfLogicalProcessors + ' 线程')\n\
              ('MEM=' + [math]::Round($os.TotalVisibleMemorySize/1MB,1) + ' GB 总，' + [math]::Round($os.FreePhysicalMemory/1MB,1) + ' GB 可用')\n\
              ('ARCH=' + $os.OSArchitecture)";
    let sys = run_stdout("powershell", &["-NoProfile", "-NonInteractive", "-Command", ps]);
    for line in sys.lines() {
        let line = line.trim();
        if let Some((k, v)) = line.split_once('=') {
            match k {
                "OS" => items.push(EnvItem::info("系统", v)),
                "CPU" => items.push(EnvItem::info("处理器", v)),
                "MEM" => items.push(EnvItem::info("内存", v)),
                "ARCH" => items.push(EnvItem::info("架构", v)),
                _ => {}
            }
        }
    }

    // ── GPU ────────────────────────────────────────────────────
    let gpu = run_stdout(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ],
    );
    let gpu = gpu.trim();
    if !gpu.is_empty() {
        let parts: Vec<&str> = gpu.lines().next().unwrap_or("").split(',').map(|x| x.trim()).collect();
        if parts.len() >= 3 {
            let mb: f64 = parts[1].parse().unwrap_or(0.0);
            items.push(EnvItem::good(
                "显卡",
                format!("{} / {:.1} GB 显存 / 驱动 {}", parts[0], mb / 1024.0, parts[2]),
            ));
        }
    } else {
        items.push(EnvItem::warn("显卡", "nvidia-smi 不可用（非 N 卡或驱动缺失）"));
    }

    // ── 数据目录所在盘剩余空间 ─────────────────────────────────
    let dir = crate::script::scripts_dir();
    let drive = dir
        .to_string_lossy()
        .chars()
        .next()
        .unwrap_or('C')
        .to_ascii_uppercase();
    let disk = run_stdout(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!(
                "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
                 $d=Get-PSDrive -Name {} -ErrorAction SilentlyContinue; \
                 if ($d) {{ [math]::Round($d.Free/1GB,1) }} else {{ '' }}",
                drive
            ),
        ],
    );
    let disk = disk.trim();
    if !disk.is_empty() {
        let free: f64 = disk.parse().unwrap_or(0.0);
        if free >= 5.0 {
            items.push(EnvItem::good("数据盘", format!("{}: 剩余 {:.1} GB", drive, free)));
        } else {
            items.push(EnvItem::warn("数据盘", format!("{}: 只剩 {:.1} GB，模型可能放不下", drive, free)));
        }
    }

    // ── llama.cpp ──────────────────────────────────────────────
    if cfg.llama_path.trim().is_empty() {
        items.push(EnvItem::warn("llama.cpp", "还没在设置里指定目录"));
    } else {
        let ver = crate::script::llama_version(&cfg.llama_path);
        if ver.is_empty() {
            items.push(EnvItem::warn(
                "llama.cpp",
                format!("{} 下没找到 llama-server.exe", cfg.llama_path),
            ));
        } else {
            items.push(EnvItem::good("llama.cpp", ver));
        }
    }

    // ── Strata ─────────────────────────────────────────────────
    let strata = StrataInfo::probe_with_hint(if cfg.strata_path.trim().is_empty() {
        None
    } else {
        Some(cfg.strata_path.as_str())
    });
    if strata.version.is_empty() {
        items.push(EnvItem::warn("Strata", "没探测到 strata.exe"));
    } else {
        items.push(EnvItem::good(
            "Strata",
            format!("{} · {}", strata.version, strata.root),
        ));
    }

    // ── ComfyUI ────────────────────────────────────────────────
    if cfg.comfy_path.trim().is_empty() {
        items.push(EnvItem::info("ComfyUI", "还没指定目录（不设置也行，任务栏里没有 ComfyUI 标签）"));
    } else {
        let ver = comfyui_version(&cfg.comfy_path);
        let py = {
            let p = std::path::Path::new(&cfg.comfy_path)
                .join("python_embeded")
                .join("python.exe");
            if p.is_file() {
                Some(p)
            } else {
                let p2 = std::path::Path::new(&cfg.comfy_path).join("python_embeded").join("python");
                if p2.is_file() { Some(p2) } else { None }
            }
        };
        match (&ver.is_empty(), &py.is_some()) {
            (false, true) => items.push(EnvItem::good("ComfyUI", format!("v{} · python_embeded 就绪", ver))),
            (false, false) => items.push(EnvItem::warn("ComfyUI", format!("v{}，但没找到 python_embeded", ver))),
            (true, true) => items.push(EnvItem::warn("ComfyUI", "找到 python_embeded，但读不到版本")),
            (true, false) => items.push(EnvItem::warn("ComfyUI", format!("{} 下没找到 ComfyUI", cfg.comfy_path))),
        }
    }

    // ── SD (sd.cpp) ────────────────────────────────────────────
    if !cfg.sd_path.trim().is_empty() {
        let ver = sd_version(&cfg.sd_path);
        if ver.is_empty() {
            items.push(EnvItem::warn("SD (sd.cpp)", "目录里没找到 sd-server / sd.exe"));
        } else {
            items.push(EnvItem::good("SD (sd.cpp)", ver));
        }
    }

    // ── 依赖：Git Bash（.sh 脚本要它）───────────────────────────
    if cfg!(windows) {
        match crate::script::find_bash() {
            Some(b) => items.push(EnvItem::good("Git Bash", b)),
            None => items.push(EnvItem::warn("Git Bash", "没找到 bash，.sh 脚本无法启动（.bat 不受影响）")),
        }
    }

    // ── 端口占用情况 ───────────────────────────────────────────
    let mut occupied: Vec<String> = Vec::new();
    let mut free: Vec<String> = Vec::new();
    let chat = if cfg.lan_share && !cfg.lan_port_chat.is_empty() { cfg.lan_port_chat.clone() } else { "8080".into() };
    let draw = if cfg.lan_share && !cfg.lan_port_draw.is_empty() { cfg.lan_port_draw.clone() } else { "8081".into() };
    for p in [chat.as_str(), draw.as_str()] {
        if crate::script::port_listening(p) {
            occupied.push(format!("{}{}", p, crate::script::port_owner(p)));
        } else {
            free.push(p.to_string());
        }
    }
    if occupied.is_empty() {
        items.push(EnvItem::good("端口", format!("{} 空闲", free.join(" / "))));
    } else {
        items.push(EnvItem::info("端口", format!("占用：{}；空闲：{}", occupied.join("、"), free.join(" / "))));
    }

    // ── 局域网 ─────────────────────────────────────────────────
    let ips = lan_ips();
    let v4: Vec<String> = ips
        .iter()
        .filter(|ip| !ip.starts_with("172.1") && !ip.starts_with("169.254"))
        .cloned()
        .collect();
    if v4.is_empty() {
        items.push(EnvItem::info("局域网", "没检测到 IPv4（未联网或只有虚拟网卡）"));
    } else {
        items.push(EnvItem::info("局域网", v4.join(" / ")));
    }

    // ── 防火墙规则 ─────────────────────────────────────────────
    if cfg!(windows) {
        let fw = run_stdout(
            "netsh",
            &[
                "advfirewall",
                "firewall",
                "show",
                "rule",
                "name=ai-launcher-lan",
            ],
        );
        if fw.contains("ai-launcher-lan") {
            items.push(EnvItem::good("防火墙", "已有 ai-launcher-lan 放行规则"));
        } else {
            items.push(EnvItem::info("防火墙", "没有放行规则（局域网共享前点一下「🔓 放行防火墙」）"));
        }
    }

    items
}
