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
    run_stdout("ps", &["-eo", "args="])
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
            "Get-CimInstance Win32_Process | ForEach-Object { $_.CommandLine }",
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
        let exe = if cfg!(target_os = "windows") { "strata.exe" } else { "strata" };

        // 1. 找 strata 命令（PATH 或常见位置）
        let bin = find_strata_bin(exe);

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
fn find_strata_bin(exe: &str) -> Option<String> {
    // PATH 里找
    if let Some(home) = std::env::var_os("HOME") {
        let path = std::path::PathBuf::from(&home)
            .join(".local/bin")
            .join(exe);
        if path.exists() {
            return Some(path.display().to_string());
        }
    }
    // which/where
    let out = run_stdout("sh", &["-c", &format!("command -v {}", exe)]);
    let first = out.lines().next().map(|s| s.trim().to_string());
    if let Some(p) = first {
        if !p.is_empty() {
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
        if name.eq_ignore_ascii_case("strata") {
            return dir.display().to_string();
        }
        // 检查是否在 .local/share/strata 下（terminal/current/bin 结构）
        if dir.ends_with("share") {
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

