//! 运行环境自检、AMD HIP/CUDA 后端探测与系统深浅色检测。

use super::*;

/// 一条环境检测结果：标签 / 值 / 是否正常（None = 纯信息，不判好坏）。
#[derive(Clone)]
pub struct EnvItem {
    pub label: String,
    pub value: String,
    pub ok: Option<bool>,
}

impl EnvItem {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn info(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: None }
    }
    fn good(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: Some(true) }
    }
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn warn(label: &str, value: impl Into<String>) -> Self {
        EnvItem { label: label.to_string(), value: value.into(), ok: Some(false) }
    }
}

/// 只体检「跑大模型必需的硬件环境」：显卡 / CUDA / HIP(ROCm) / macOS Metal。
/// 会起子进程，必须在后台线程调用。
pub fn env_report(_cfg: &crate::config::Config) -> Vec<EnvItem> {
    let mut items: Vec<EnvItem> = Vec::new();

    #[cfg(target_os = "macos")]
    {
        let cpu = run_stdout_timeout(
            "sysctl",
            &["-n", "machdep.cpu.brand_string"],
            std::time::Duration::from_secs(3),
        );
        let cpu = cpu.trim();
        let cores = crate::script::physical_cores();
        if !cpu.is_empty() {
            items.push(EnvItem::good("CPU", format!("{} ({} cores)", cpu, cores)));
        }
        if let Some((used_mb, total_mb)) = macos_memory_mb() {
            items.push(EnvItem::good(
                crate::i18n::t("统一内存"),
                format!("{:.1} / {:.1} GB", used_mb as f64 / 1024.0, total_mb as f64 / 1024.0),
            ));
        }
        let sp = run_stdout_timeout(
            "system_profiler",
            &["SPDisplaysDataType"],
            std::time::Duration::from_secs(6),
        );
        let mut chip = String::new();
        let mut metal = String::new();
        for line in sp.lines() {
            let t = line.trim();
            if chip.is_empty() {
                if let Some(v) = t.strip_prefix("Chipset Model:") {
                    chip = v.trim().to_string();
                }
            }
            if metal.is_empty() {
                if let Some(v) = t.strip_prefix("Metal Support:").or_else(|| t.strip_prefix("Metal:")) {
                    metal = v.trim().to_string();
                }
            }
        }
        if !chip.is_empty() {
            let desc = if metal.is_empty() {
                chip
            } else {
                format!("{} / {}", chip, metal)
            };
            items.push(EnvItem::good("GPU / Metal", desc));
        } else {
            items.push(EnvItem::info("GPU / Metal", crate::i18n::t("未检测到")));
        }
        items
    }

    #[cfg(not(target_os = "macos"))]
    {
        // ── 显卡 ───────────────────────────────────────────────────
        let (nv_q_ok, gpu_raw) = run_nvidia_smi(&[
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ]);
        let gpu = if nv_q_ok { gpu_raw.trim() } else { "" };
        let has_nv = !gpu.is_empty();
        if has_nv {
            let lines: Vec<&str> = gpu.lines().filter(|l| !l.trim().is_empty()).collect();
            let count = lines.len();
            let first = lines.first().copied().unwrap_or("");
            if let Some((name, mb, driver)) = parse_nvidia_env_csv_line(first) {
                let vram_gb = if mb > 0.0 {
                    format!("{:.1}", mb / 1024.0)
                } else {
                    "?".to_string()
                };
                let mut v = crate::tf!("{} / {} GB 显存 / 驱动 {}", name, vram_gb, driver);
                if count > 1 {
                    let total_mb: f64 = lines
                        .iter()
                        .filter_map(|l| parse_nvidia_env_csv_line(l))
                        .map(|(_, card_mb, _)| card_mb)
                        .sum();
                    if total_mb > mb + 1.0 {
                        v.push_str(&crate::tf!(
                            "（共 {} 张，总显存 {} GB）",
                            count,
                            format!("{:.1}", total_mb / 1024.0)
                        ));
                    } else {
                        v.push_str(&crate::tf!("（共 {} 张）", count));
                    }
                }
                items.push(EnvItem::good(crate::i18n::t("显卡"), v));
            } else {
                items.push(EnvItem::good(crate::i18n::t("显卡"), first));
            }
        }

        // ── CUDA ───────────────────────────────────────────────────
        if has_nv {
            // nvidia-smi 头部那行写着驱动支持的最高 CUDA 版本
            let (_, head) = run_nvidia_smi(&[]);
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
                .find_map(|l| {
                    let low = l.to_ascii_lowercase();
                    let idx = low.find("release")?;
                    Some(
                        l[idx + "release".len()..]
                            .split(',')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_string(),
                    )
                })
                .unwrap_or_default();
            let mut val = if cuda.is_empty() {
                crate::i18n::t("驱动可用，但读不出支持的 CUDA 版本").to_string()
            } else {
                crate::tf!("驱动支持 CUDA {}", cuda)
            };
            if nvcc_ver.is_empty() {
                val.push_str(crate::i18n::t("；未装 nvcc（跑预编译 llama.cpp 不需要，自己编译才要）"));
            } else {
                val.push_str(&format!(" ; nvcc {}", nvcc_ver));
            }
            items.push(EnvItem::good("CUDA", val));
        } else {
            items.push(EnvItem::warn("CUDA", crate::i18n::t("没检测到 NVIDIA 驱动（nvidia-smi 不可用）")));
        }

        // ── HIP / ROCm（A 卡）───────────────────────────────────────
        if let Some(hip_ver) = detect_amd_hip_version() {
            items.push(EnvItem::good("HIP / ROCm", hip_ver));
        } else if cfg!(windows) && std::path::Path::new("C:/Program Files/AMD/ROCm").is_dir() {
            items.push(EnvItem::info(
                "HIP / ROCm",
                crate::i18n::t("找到 C:\\Program Files\\AMD\\ROCm（hipconfig 不在 PATH，重开终端试试）"),
            ));
        } else if has_nv {
            items.push(EnvItem::info("HIP / ROCm", crate::i18n::t("未检测到（N 卡走 CUDA，正常）")));
        } else {
            items.push(EnvItem::warn("HIP / ROCm", crate::i18n::t("未检测到，也没有 NVIDIA 显卡")));
        }

        items
    }
}

/// llama.cpp 自动下载的目标后端。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlamaDownloadBackend {
    NvidiaCuda13,
    NvidiaCuda12,
    AmdHip(String),
    Vulkan,
    Cpu,
}

/// 自动检测本机 AMD HIP / ROCm 版本（支持 `hipconfig`、`HIP_PATH`、Windows `C:\Program Files\AMD\ROCm`、
/// 系统目录 `amdhip64*.dll` 以及 Linux `/opt/rocm/.info/version`）。
pub fn detect_amd_hip_version() -> Option<String> {
    let (ok, hip) = run_stdout_checked("hipconfig", &["--version"]);
    if ok {
        let hip = hip.trim();
        if !hip.is_empty() {
            if let Some(line) = hip.lines().next() {
                return Some(truncate_utf8(line.trim(), 140));
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(hp) = std::env::var("HIP_PATH") {
            let hp = hp.trim();
            if !hp.is_empty() && std::path::Path::new(hp).is_dir() {
                let hc = std::path::Path::new(hp).join("bin").join("hipconfig.exe");
                if hc.is_file() {
                    let (hc_ok, out) = run_stdout_checked(&hc.to_string_lossy(), &["--version"]);
                    if hc_ok {
                        if let Some(line) = out.trim().lines().next() {
                            if !line.is_empty() {
                                return Some(truncate_utf8(line.trim(), 140));
                            }
                        }
                    }
                }
                if let Some(name) = std::path::Path::new(hp).file_name().and_then(|n| n.to_str()) {
                    return Some(name.to_string());
                }
            }
        }
        let rocm_root = std::path::Path::new("C:/Program Files/AMD/ROCm");
        if rocm_root.is_dir() {
            if let Ok(rd) = std::fs::read_dir(rocm_root) {
                let mut vers: Vec<String> = rd
                    .flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| n.chars().next().is_some_and(|c| c.is_ascii_digit()))
                    .collect();
                vers.sort_by_key(|a| std::cmp::Reverse(version_sort_key(a)));
                if let Some(best) = vers.into_iter().next() {
                    let hc = rocm_root.join(&best).join("bin").join("hipconfig.exe");
                    if hc.is_file() {
                        let (hc_ok, out) =
                            run_stdout_checked(&hc.to_string_lossy(), &["--version"]);
                        if hc_ok {
                            if let Some(line) = out.trim().lines().next() {
                                if !line.is_empty() {
                                    return Some(truncate_utf8(line.trim(), 140));
                                }
                            }
                        }
                    }
                    return Some(best);
                }
            }
        }
        // AMD Adrenalin 驱动或 HIP 运行时会在 System32 安装 amdhip64*.dll
        if let Ok(sys_root) = std::env::var("SystemRoot") {
            let sys32 = std::path::Path::new(&sys_root).join("System32");
            if let Ok(rd) = std::fs::read_dir(&sys32) {
                let mut dlls: Vec<String> = rd
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| {
                        let low = n.to_ascii_lowercase();
                        low.starts_with("amdhip64") && low.ends_with(".dll")
                    })
                    .collect();
                dlls.sort_by_key(|a| amdhip_dll_version_key(a));
                if let Some(last) = dlls.pop() {
                    let low = last.to_ascii_lowercase();
                    let stem = low.strip_prefix("amdhip64").unwrap_or(&low);
                    let ver = stem
                        .trim_end_matches(".dll")
                        .trim_matches(|c: char| c == '_' || c == '-' || c == '.')
                        .to_string();
                    return Some(if ver.is_empty() { last } else { format!("HIP {} ({})", ver, last) });
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        for p in ["/opt/rocm/.info/version", "/opt/rocm/.info/version-hip"] {
            if let Ok(s) = std::fs::read_to_string(p) {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(truncate_utf8(t, 140));
                }
            }
        }
    }

    None
}

/// 调用 `nvidia-smi`：优先走 PATH，Windows 上不在 PATH 时兜底常见驱动安装路径。
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn run_nvidia_smi_timeout(
    args: &[&str],
    timeout: std::time::Duration,
) -> (bool, String) {
    let mut c = crate::proc::hidden("nvidia-smi");
    c.args(args);
    let (ok, out) = run_cmd_timeout(c, timeout, false);
    if ok {
        return (true, out);
    }
    #[cfg(target_os = "windows")]
    {
        let mut cands: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(sr) = std::env::var("SystemRoot") {
            cands.push(std::path::PathBuf::from(sr).join("System32").join("nvidia-smi.exe"));
        }
        cands.push(std::path::PathBuf::from(
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe",
        ));
        for bin in cands {
            if bin.is_file() {
                let mut fb = crate::proc::hidden(&bin);
                fb.args(args);
                let (fb_ok, fb_out) = run_cmd_timeout(fb, timeout, false);
                if fb_ok {
                    return (true, fb_out);
                }
            }
        }
    }
    (false, out)
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn run_nvidia_smi(args: &[&str]) -> (bool, String) {
    run_nvidia_smi_timeout(args, std::time::Duration::from_secs(10))
}

/// 根据本机显卡与驱动自动选择 llama.cpp 下载包后端：
/// NVIDIA -> CUDA 13/12；AMD + HIP -> HIP(Radeon)；其他独显/A 卡无 HIP -> Vulkan；无独显 -> CPU。
pub fn detect_llama_download_backend() -> LlamaDownloadBackend {
    // 1. NVIDIA CUDA（必须退出码为 0 且成功解析出 CUDA 版本行，防止错误信息误判为 CUDA 12）
    let (nv_ok, nv_head) = run_nvidia_smi(&[]);
    if nv_ok {
        if let Some(cuda_raw) = nv_head
            .split("CUDA UMD Version:")
            .nth(1)
            .or_else(|| nv_head.split("CUDA Version:").nth(1))
        {
            let cuda = cuda_raw.split('|').next().unwrap_or("").trim();
            let major = cuda
                .split('.')
                .next()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(12);
            return if major >= 13 {
                LlamaDownloadBackend::NvidiaCuda13
            } else {
                LlamaDownloadBackend::NvidiaCuda12
            };
        }
        // nvidia-smi 成功退出但未能解析版本号时（如输出格式变动），默认回落 CUDA 12，绝不静默下成 CPU-only 包
        if nv_head.to_ascii_lowercase().contains("nvidia") {
            return LlamaDownloadBackend::NvidiaCuda12;
        }
    }

    // 2. AMD HIP / ROCm
    if let Some(ver) = detect_amd_hip_version() {
        return LlamaDownloadBackend::AmdHip(ver);
    }

    // 3. 检测是否有 AMD / Intel / 其他独立显卡可走 Vulkan
    #[cfg(target_os = "windows")]
    {
        let gpus = run_stdout(
            &crate::proc::sys_tool("powershell"),
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name }",
            ],
        );
        for line in gpus.lines() {
            let low = line.trim().to_ascii_lowercase();
            if low.contains("amd") || low.contains("radeon") || low.contains("intel") || low.contains("arc") {
                return LlamaDownloadBackend::Vulkan;
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        for card in 0..8 {
            let p = format!("/sys/class/drm/card{}/device/vendor", card);
            if let Ok(v) = std::fs::read_to_string(&p) {
                let t = v.trim().to_ascii_lowercase();
                if t == "0x1002" || t == "0x8086" {
                    return LlamaDownloadBackend::Vulkan;
                }
            }
        }
    }

    LlamaDownloadBackend::Cpu
}

/// 系统是不是深色模式（进程内 OnceLock 缓存，避免重复起 reg/gsettings/kreadconfig）。
pub fn system_dark() -> bool {
    static DARK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DARK.get_or_init(system_dark_uncached)
}

fn system_dark_uncached() -> bool {
    let timeout = std::time::Duration::from_secs(2);
    #[cfg(target_os = "windows")]
    {
        let mut cmd = crate::proc::hidden(crate::proc::sys_tool("reg"));
        cmd.args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "/v",
            "AppsUseLightTheme",
        ]);
        let (ok, s) = run_cmd_timeout(cmd, timeout, false);
        if ok {
            if let Some(pos) = s.find("AppsUseLightTheme") {
                let tail = &s[pos..];
                if let Some(idx) = tail.find("0x") {
                    let v: String = tail[idx + 2..]
                        .chars()
                        .take_while(|c| c.is_ascii_hexdigit())
                        .collect();
                    return u32::from_str_radix(&v, 16).map(|n| n == 0).unwrap_or(false);
                }
            }
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        // macOS 深色模式时 AppleInterfaceStyle 为 "Dark"；浅色模式该键不存在（返回非 0）
        let mut cmd = crate::proc::hidden("defaults");
        cmd.args(["read", "-g", "AppleInterfaceStyle"]);
        let (ok, s) = run_cmd_timeout(cmd, timeout, false);
        if ok {
            return s.to_ascii_lowercase().contains("dark");
        }
        false
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        // KDE Plasma：kdeglobals 里的配色方案名一般以 Dark/BreezeDark 结尾
        for exe in ["kreadconfig6", "kreadconfig5"] {
            let mut cmd = crate::proc::hidden(exe);
            cmd.args(["--file", "kdeglobals", "--group", "General", "--key", "ColorScheme"]);
            let (ok, out) = run_cmd_timeout(cmd, timeout, false);
            if ok {
                let s = out.trim().to_lowercase();
                if !s.is_empty() {
                    return s.contains("dark");
                }
            }
        }
        // GNOME / GTK：color-scheme 直接给 prefer-dark / default
        let mut cmd = crate::proc::hidden("gsettings");
        cmd.args(["get", "org.gnome.desktop.interface", "color-scheme"]);
        let (ok, out) = run_cmd_timeout(cmd, timeout, false);
        if ok {
            let s = out.to_lowercase();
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

/// 解析 3 列 `nvidia-smi --query-gpu=name,memory.total,driver_version --format=csv,noheader,nounits` 单行。
/// 从右侧锚定最后 2 列（`memory.total`、`driver_version`），避免 GPU 名称本身含逗号导致列错位。
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(super) fn parse_nvidia_env_csv_line(line: &str) -> Option<(String, f64, String)> {
    let parts: Vec<&str> = line.split(',').map(|x| x.trim()).collect();
    if parts.len() < 3 {
        return None;
    }
    let base = parts.len() - 2;
    let name = parts[..base].join(", ");
    let mb = parts[base]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    let driver = parts[base + 1].to_string();
    Some((name, mb, driver))
}

/// 提取 `amdhip64*.dll` 文件名里的版本数值段（跳过 `amdhip64` 中的 `64`），
/// 使 `amdhip64.dll` < `amdhip64_6.dll` < `amdhip64_7.dll` < `amdhip64_10.dll`。
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(super) fn amdhip_dll_version_key(name: &str) -> Vec<u64> {
    let low = name.to_ascii_lowercase();
    let stem = low.strip_prefix("amdhip64").unwrap_or(&low);
    let stem = stem.strip_suffix(".dll").unwrap_or(stem);
    let stem = stem.trim_matches(|c: char| c == '_' || c == '-' || c == '.');
    stem.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u64>().unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amdhip_dll_version_key_orders_numeric_suffixes() {
        let mut names = vec![
            "amdhip64_10.dll",
            "amdhip64_7.dll",
            "amdhip64.dll",
            "AMDHIP64_6.dll",
        ];
        names.sort_by_key(|n| amdhip_dll_version_key(n));
        assert_eq!(
            names,
            vec!["amdhip64.dll", "AMDHIP64_6.dll", "amdhip64_7.dll", "amdhip64_10.dll"]
        );
    }

    #[test]
    fn parse_nvidia_env_csv_line_anchors_from_right() {
        let (name, mb, drv) =
            parse_nvidia_env_csv_line("NVIDIA H100, SXM5, 81559, 550.54.15").unwrap();
        assert_eq!(name, "NVIDIA H100, SXM5");
        assert_eq!(mb, 81559.0);
        assert_eq!(drv, "550.54.15");
        assert!(parse_nvidia_env_csv_line("bad line").is_none());
    }
}

