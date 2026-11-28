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
/// 跑 strata 命令。Windows 上 CLI 是 .cmd，必须交给 cmd /c，否则直接 spawn 会报错。
fn run_strata_cmd(bin: &str, args: &[&str]) -> String {
    #[cfg(target_os = "windows")]
    {
        let low = bin.to_ascii_lowercase();
        if low.ends_with(".cmd") || low.ends_with(".bat") {
            let mut v: Vec<&str> = vec!["/c", bin];
            v.extend_from_slice(args);
            return run_stdout("cmd", &v);
        }
    }
    run_stdout(bin, args)
}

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
        // 1. 找 strata 命令（显式目录 → 注册表 → 常见安装位置 → PATH）
        let bin = find_strata_bin(hint);

        // 2. 读版本（.cmd 必须经 cmd /c 才能执行）
        let version = match &bin {
            Some(b) => {
                let out = run_strata_cmd(b, &["--version"]);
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

/// 从 `reg query` 的一行里抠值：`    InstallLocation    REG_SZ    "C:\xxx"`
fn reg_value_line(line: &str, name: &str) -> Option<String> {
    let t = line.trim();
    let rest = t.strip_prefix(name)?;
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("REG_SZ")
        .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))?;
    let v = rest.trim().trim_matches('"').trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

/// 从注册表的卸载信息里读 strata 的安装目录。
/// `HKCU\...\Uninstall\Strata` 里 InstallLocation 就是真身（实测
/// `"C:\Users\HERMIT\AppData\Local\Programs\Strata"`），这比猜目录名靠谱得多。
#[cfg(target_os = "windows")]
fn strata_install_from_registry() -> Option<String> {
    const KEY: &str =
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Strata";
    let direct = run_stdout("reg", &["query", KEY, "/v", "InstallLocation"]);
    for line in direct.lines() {
        if let Some(v) = reg_value_line(line, "InstallLocation") {
            return Some(v);
        }
    }
    // 键名不一定是 Strata，退一步扫整个 Uninstall 树里所有提到 strata 的项
    for hive in [
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall",
    ] {
        let out = run_stdout("reg", &["query", hive, "/s", "/f", "Strata"]);
        for line in out.lines() {
            if let Some(v) = reg_value_line(line, "InstallLocation") {
                return Some(v);
            }
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn strata_install_from_registry() -> Option<String> {
    None
}

/// 找 strata 可执行文件（PATH 优先，其次注册表与常见位置）。
fn find_strata_bin(hint: Option<&str>) -> Option<String> {
    use std::path::{Path, PathBuf};

    // 新版 strata 的 CLI 是 control\bin\strata.cmd，引擎才是 strata.exe。
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["strata.cmd", "strata.exe", "strata.bat", "strata"]
    } else {
        &["strata"]
    };

    /// 在一个目录里找：直接、bin/、control/bin/、term/bin/、以及版本子目录
    fn look_in_dir(dir: &Path, names: &[&str]) -> Option<String> {
        let mut tries: Vec<PathBuf> = vec![dir.to_path_buf()];
        for sub in [&["bin"][..], &["control", "bin"][..], &["control"][..], &["term", "bin"][..]] {
            let mut p = dir.to_path_buf();
            for seg in sub {
                p = p.join(seg);
            }
            tries.push(p);
        }
        for t in &tries {
            for n in names {
                let cand = t.join(n);
                if cand.is_file() {
                    return Some(cand.display().to_string());
                }
            }
        }
        // 版本号子目录：engine-0.1.69 / 0.1.69 之类
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut subs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            subs.sort();
            subs.reverse(); // 版本号大的排前面
            for sub in subs {
                if !sub.is_dir() {
                    continue;
                }
                for t in [sub.clone(), sub.join("bin"), sub.join("control").join("bin")] {
                    for n in names {
                        let cand = t.join(n);
                        if cand.is_file() {
                            return Some(cand.display().to_string());
                        }
                    }
                }
            }
        }
        None
    }

    // 0. 设置页指定的目录优先
    if let Some(dir) = hint {
        let d = dir.trim();
        if !d.is_empty() && Path::new(d).is_dir() {
            if let Some(p) = look_in_dir(Path::new(d), names) {
                return Some(p);
            }
        }
    }

    // 1. 注册表里的安装目录（最准）
    if let Some(root) = strata_install_from_registry() {
        if let Some(p) = look_in_dir(Path::new(&root), names) {
            return Some(p);
        }
    }

    // 2. ~/.local/bin（Linux 常见安装位置）
    if let Some(home) = std::env::var_os("HOME") {
        for n in names {
            let path = PathBuf::from(&home).join(".local").join("bin").join(n);
            if path.is_file() {
                return Some(path.display().to_string());
            }
        }
    }

    // 3. Windows 常见安装目录（Programs\Strata 是当前版本装的地方）
    #[cfg(target_os = "windows")]
    {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(v) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(&v).join("Programs").join("Strata"));
            dirs.push(PathBuf::from(&v).join("Programs").join("strata"));
            dirs.push(PathBuf::from(&v).join("Strata"));
            dirs.push(PathBuf::from(&v).join("strata"));
        }
        if let Some(v) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(&v).join("strata"));
        }
        for drive in ["C:", "D:", "E:"] {
            dirs.push(PathBuf::from(format!("{}{}strata-official", drive, "\\")));
            dirs.push(PathBuf::from(format!("{}{}Strata", drive, "\\")));
            dirs.push(PathBuf::from(format!("{}{}strata", drive, "\\")));
        }
        for d in dirs {
            if let Some(p) = look_in_dir(&d, names) {
                return Some(p);
            }
        }
    }

    // 4. PATH
    for n in names {
        #[cfg(target_os = "windows")]
        let out = run_stdout("where", &[n]);
        #[cfg(not(target_os = "windows"))]
        let out = run_stdout("sh", &["-c", &format!("command -v {}", n)]);
        if let Some(p) = out.lines().next().map(|s| s.trim().to_string()) {
            if !p.is_empty() && Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// 从 `strata --version` 输出解析版本号。
/// 格式：`strata 0.2.22 (build 0.1.69; python 3.12.15 ...)`
fn parse_strata_version(out: &str) -> String {
    // `strata --version` 实际输出：`strata 0.2.22 (build 0.1.69; python 3.12.15 at ...)`
    // 0.2.22 是应用（CLI/桌面壳）版本，0.1.69 才是真正跑推理的引擎 build，
    // 引擎 exe 在 components/engine/0.1.69-windows-x86_64-cuda-cuda12/strata.exe。
    // 两个都报出来，免得看到 `0.2.22` 又看到引擎日志里的 `0.1.69` 对不上。
    let mut app = String::new();
    let mut build = String::new();
    for line in out.lines() {
        let line = line.trim();
        if app.is_empty() {
            if let Some(rest) = line.strip_prefix("strata ") {
                let v: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                if !v.is_empty() {
                    app = v;
                }
            }
        }
        if build.is_empty() {
            if let Some(idx) = line.find("build ") {
                let rest = &line[idx + 6..];
                let v: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                if !v.is_empty() {
                    build = v;
                }
            }
        }
    }
    match (app.is_empty(), build.is_empty()) {
        (false, false) => format!("{} · 引擎 {}", app, build),
        (false, true) => app,
        (true, false) => format!("build {}", build),
        (true, true) => String::new(),
    }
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
        // 应用版本在前，引擎 build 在括号里，两个都要报出来：
        // 引擎日志里写的是 0.1.69，设置页只显示 0.2.22 会让人以为对不上。
        let out = "strata 0.2.22 (build 0.1.69; python 3.12.15 at /home/x/.local/share/strata/components/control/0.1.69/python/bin/python3.12)";
        assert_eq!(parse_strata_version(out), "0.2.22 · 引擎 0.1.69");
        // 只有应用版本时照旧
        assert_eq!(parse_strata_version("strata 0.2.22"), "0.2.22");
        // 只有 build 时标出来
        assert_eq!(parse_strata_version("strata (build 0.1.69)"), "build 0.1.69");
        assert_eq!(parse_strata_version("nothing here"), "");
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
            crate::tf!("已放行 TCP {}（规则名 ai-launcher-lan）", port_range)
        } else {
            crate::tf!("放行防火墙失败（可能需要在管理员权限下运行）：{}", out.trim())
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

/// 只体检「跑大模型必需的硬件环境」：显卡 / CUDA / HIP(ROCm)。
/// 会起子进程，必须在后台线程调用。
pub fn env_report(_cfg: &crate::config::Config) -> Vec<EnvItem> {
    let mut items: Vec<EnvItem> = Vec::new();

    // ── 显卡 ───────────────────────────────────────────────────
    let gpu = run_stdout(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ],
    );
    let gpu = gpu.trim();
    let has_nv = !gpu.is_empty();
    if has_nv {
        let count = gpu.lines().count();
        let first = gpu.lines().next().unwrap_or("");
        let parts: Vec<&str> = first.split(',').map(|x| x.trim()).collect();
        if parts.len() >= 3 {
            let mb: f64 = parts[1].parse().unwrap_or(0.0);
            let mut v = crate::tf!("{} / {:.1} GB 显存 / 驱动 {}", parts[0], mb / 1024.0, parts[2]);
            if count > 1 {
                v.push_str(&crate::tf!("（共 {} 张）", count));
            }
            items.push(EnvItem::good("显卡", v));
        } else {
            items.push(EnvItem::good("显卡", first));
        }
    }

    // ── CUDA ───────────────────────────────────────────────────
    if has_nv {
        // nvidia-smi 头部那行写着驱动支持的最高 CUDA 版本
        let head = run_stdout("nvidia-smi", &[]);
        // 新驱动（621.x 起）把表头改叫 "CUDA UMD Version:"，老驱动是 "CUDA Version:"，两种都认
        let cuda = head
            .split("CUDA UMD Version:")
            .nth(1)
            .or_else(|| head.split("CUDA Version:").nth(1))
            .map(|r| r.split('|').next().unwrap_or("").trim().to_string())
            .unwrap_or_default();
        // nvcc 只有装了 CUDA Toolkit 才有；llama.cpp 用官方预编译版不需要它
        let nvcc = run_stdout("nvcc", &["--version"]);
        let nvcc_ver = nvcc
            .lines()
            .find(|l| l.to_lowercase().contains("release"))
            .and_then(|l| l.split("release").nth(1))
            .map(|r| r.split(',').next().unwrap_or("").trim().to_string())
            .unwrap_or_default();
        let mut val = if cuda.is_empty() {
            "驱动可用，但读不出支持的 CUDA 版本".to_string()
        } else {
            crate::tf!("驱动支持 CUDA {}", cuda)
        };
        if nvcc_ver.is_empty() {
            val.push_str("；未装 nvcc（跑预编译 llama.cpp 不需要，自己编译才要）");
        } else {
            val.push_str(&format!("；nvcc {}", nvcc_ver));
        }
        items.push(EnvItem::good("CUDA", val));
    } else {
        items.push(EnvItem::warn("CUDA", "没检测到 NVIDIA 驱动（nvidia-smi 不可用）"));
    }

    // ── HIP / ROCm（A 卡）───────────────────────────────────────
    let hip = run_stdout("hipconfig", &["--version"]);
    let hip = hip.trim();
    if !hip.is_empty() {
        let line = hip.lines().next().unwrap_or(hip);
        items.push(EnvItem::good("HIP / ROCm", truncate_utf8(line, 140)));
    } else if cfg!(windows) && std::path::Path::new("C:/Program Files/AMD/ROCm").is_dir() {
        items.push(EnvItem::info(
            "HIP / ROCm",
            "找到 C:\\Program Files\\AMD\\ROCm（hipconfig 不在 PATH，重开终端试试）",
        ));
    } else if has_nv {
        items.push(EnvItem::info("HIP / ROCm", "未检测到（N 卡走 CUDA，正常）"));
    } else {
        items.push(EnvItem::warn("HIP / ROCm", "未检测到，也没有 NVIDIA 显卡"));
    }

    items
}

/// 系统是不是深色模式（Windows 读注册表 AppsUseLightTheme；其它平台按深色算）。
pub fn system_dark() -> bool {
    #[cfg(target_os = "windows")]
    {
        let out = crate::proc::hidden("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output();
        if let Ok(o) = out {
            let s = String::from_utf8_lossy(&o.stdout);
            if let Some(pos) = s.find("AppsUseLightTheme") {
                let tail = &s[pos..];
                if let Some(idx) = tail.find("0x") {
                    let v: String = tail[idx + 2..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
                    return u32::from_str_radix(&v, 16).map(|n| n == 0).unwrap_or(false);
                }
            }
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        // KDE Plasma：kdeglobals 里的配色方案名一般以 Dark/BreezeDark 结尾
        for exe in ["kreadconfig6", "kreadconfig5"] {
            if let Ok(o) = crate::proc::hidden(exe)
                .args(["--file", "kdeglobals", "--group", "General", "--key", "ColorScheme"])
                .output()
            {
                if o.status.success() {
                    let s = String::from_utf8_lossy(&o.stdout).trim().to_lowercase();
                    if !s.is_empty() {
                        return s.contains("dark");
                    }
                }
            }
        }
        // GNOME / GTK：color-scheme 直接给 prefer-dark / default
        if let Ok(o) = crate::proc::hidden("gsettings")
            .args(["get", "org.gnome.desktop.interface", "color-scheme"])
            .output()
        {
            let s = String::from_utf8_lossy(&o.stdout).to_lowercase();
            if s.contains("dark") {
                return true;
            }
            if s.contains("default") || s.contains("light") {
                return false;
            }
        }
        // 认不出来就按深色（终端用户多半是深色主题）
        true
    }
}

#[cfg(test)]
mod strata_probe_tests {
    #[test]
    fn test_probe_strata() {
        let info = super::StrataInfo::probe_with_hint(None);
        println!("ROOT=[{}] VER=[{}] BIN=[{}]", info.root, info.version, info.bin);
    }
}
