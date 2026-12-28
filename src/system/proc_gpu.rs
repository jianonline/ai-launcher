//! GPU 状态与进程快照探测（Windows / macOS / Linux）。

use super::*;

// ============ macOS：统一内存探测与进程解析 ============
/// 解析 macOS `vm_stat` 输出与总物理内存字节数，返回 `(已用 MB, 总计 MB)`。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn parse_macos_vm_stat(vm_stat: &str, total_bytes: u64) -> Option<(u64, u64)> {
    if total_bytes == 0 {
        return None;
    }
    let mut page_size: u64 = 16384;
    let mut active: u64 = 0;
    let mut wired: u64 = 0;
    let mut compressed: u64 = 0;
    for line in vm_stat.lines() {
        if let Some(pos) = line.find("page size of ") {
            let rest = &line[pos + 13..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(ps) = digits.parse::<u64>() {
                if ps > 0 {
                    page_size = ps;
                }
            }
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let pages = v
            .trim()
            .trim_end_matches('.')
            .parse::<u64>()
            .unwrap_or(0);
        match k.trim() {
            "Pages active" => active = pages,
            "Pages wired down" => wired = pages,
            "Pages occupied by compressor" => compressed = pages,
            _ => {}
        }
    }
    let used_bytes = active
        .saturating_add(wired)
        .saturating_add(compressed)
        .saturating_mul(page_size);
    let total_mb = total_bytes / (1024 * 1024);
    let used_mb = (used_bytes / (1024 * 1024)).min(total_mb);
    Some((used_mb, total_mb))
}

/// macOS 统一内存占用：返回 `(已用 MB, 总计 MB)`。
#[cfg(target_os = "macos")]
pub(crate) fn macos_memory_mb() -> Option<(u64, u64)> {
    let total_bytes = run_stdout_timeout(
        "sysctl",
        &["-n", "hw.memsize"],
        std::time::Duration::from_secs(3),
    )
    .trim()
    .parse::<u64>()
    .ok()?;
    let vm = run_stdout_timeout("vm_stat", &[], std::time::Duration::from_secs(3));
    parse_macos_vm_stat(&vm, total_bytes)
}

/// 从 macOS `ioreg -r -d 1 -w 0 -c IOAccelerator` 输出中解析 GPU 利用率(%)、温度(°C) 与 Metal 占用字节数。
/// 无需 root 权限，适用于 Apple Silicon (M1~M4 / arm64) Mac。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn parse_macos_gpu_stats(raw: &str) -> (Option<u64>, Option<u64>, Option<u64>) {
    let extract_num = |line: &str, key: &str| -> Option<u64> {
        let mut search = line;
        while let Some(pos) = search.find(key) {
            let after = &search[pos + key.len()..];
            let trimmed = after.trim_start();
            if let Some(rest) = trimmed.strip_prefix('=') {
                let digits: String = rest
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(v) = digits.parse::<u64>() {
                    return Some(v);
                }
            }
            search = after;
        }
        None
    };
    let mut max_util: Option<u64> = None;
    let mut max_temp: Option<u64> = None;
    let mut max_metal_bytes: Option<u64> = None;
    for line in raw.lines() {
        if !line.contains("PerformanceStatistics") {
            continue;
        }
        let util = extract_num(line, "\"Device Utilization %\"")
            .or_else(|| extract_num(line, "\"Renderer Utilization %\""))
            .or_else(|| extract_num(line, "\"GPU Activity(%)\""));
        if let Some(u) = util {
            let clamped = u.min(100);
            max_util = Some(max_util.map_or(clamped, |prev| prev.max(clamped)));
        }
        if let Some(t) = extract_num(line, "\"Temperature(C)\"") {
            if t > 0 && t < 150 {
                max_temp = Some(max_temp.map_or(t, |prev| prev.max(t)));
            }
        }
        if let Some(bytes) = extract_num(line, "\"In use system memory\"") {
            if bytes > 0 {
                max_metal_bytes = Some(max_metal_bytes.map_or(bytes, |prev| prev.max(bytes)));
            }
        }
    }
    (max_util, max_temp, max_metal_bytes)
}

#[cfg(target_os = "macos")]
pub(super) fn probe_macos_memory() -> SystemStatus {
    let ioreg_out = run_stdout_timeout(
        "ioreg",
        &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"],
        std::time::Duration::from_secs(3),
    );
    let (util_opt, temp_opt, metal_opt) = parse_macos_gpu_stats(&ioreg_out);
    let mem_mb = macos_memory_mb();
    let vram = match (mem_mb, metal_opt) {
        (Some((used, total)), Some(metal_bytes)) if metal_bytes >= 10 * 1024 * 1024 => format!(
            "{:.1}/{:.1} GB (Metal {:.1}G)",
            used as f64 / 1024.0,
            total as f64 / 1024.0,
            metal_bytes as f64 / 1_073_741_824.0,
        ),
        (Some((used, total)), _) => format!("{:.1} / {:.1} GB", used as f64 / 1024.0, total as f64 / 1024.0),
        (None, Some(metal_bytes)) => format!("Metal {:.1} GB", metal_bytes as f64 / 1_073_741_824.0),
        (None, None) => "-".to_string(),
    };
    let mut ext = HardwareExtra::default();
    if let Some((used, total)) = mem_mb {
        ext.ram_used_gb = Some(used as f32 / 1024.0);
        ext.ram_total_gb = Some(total as f32 / 1024.0);
    }
    SystemStatus {
        vram,
        temp: temp_opt.map(|t| format!("{}°C", t)).unwrap_or_else(|| "-".to_string()),
        util: util_opt.map(|u| format!("{}%", u)).unwrap_or_else(|| "-".to_string()),
        ext,
    }
}

/// 解析 macOS `ps -axo pid=,ucomm=,args=` 为统一的 `PID|Name|Args` 行协议。
/// macOS 的 `comm=` 会输出带空格的完整路径，改用 `ucomm=` 只取短进程名，同时兼容含空格的进程名。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn parse_macos_ps(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.lines() {
        let line = line.trim_start();
        if line.is_empty() {
            continue;
        }
        let Some((pid, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let pid = pid.trim();
        if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let rest = rest.trim_start();
        fn fallback_split(s: &str) -> (&str, &str) {
            match s.split_once(char::is_whitespace) {
                Some((n, a)) => (n.trim(), a.trim_start()),
                None => (s.trim(), ""),
            }
        }
        let (name, args) = if !rest.starts_with('/') {
            // ps 的 ucomm 列通常以 2+ 空格与 args 分隔，优先按双空格切分，
            // 避免相对命令带绝对路径参数（如 `python3  python3 serve.py /a.gguf`）被 " /" 误切。
            if let Some(pos) = rest.find("  ") {
                let cand = rest[..pos].trim();
                let dup_first = cand
                    .split_once(char::is_whitespace)
                    .is_some_and(|(first, tail)| tail.trim_start().starts_with(first));
                if !cand.is_empty() && cand.len() <= 32 && !cand.contains(" -") && !dup_first {
                    (cand, rest[pos..].trim_start())
                } else {
                    fallback_split(rest)
                }
            } else if let Some(pos) = rest.find(" /") {
                let cand = rest[..pos].trim();
                let dup_first = cand
                    .split_once(char::is_whitespace)
                    .is_some_and(|(first, tail)| tail.trim_start().starts_with(first));
                if !cand.is_empty() && cand.len() <= 32 && !cand.contains(" -") && !dup_first {
                    (cand, rest[pos + 1..].trim_start())
                } else {
                    fallback_split(rest)
                }
            } else {
                fallback_split(rest)
            }
        } else {
            fallback_split(rest)
        };
        out.push_str(pid);
        out.push('|');
        out.push_str(name);
        out.push('|');
        out.push_str(args);
        out.push('\n');
    }
    out
}

#[cfg(target_os = "macos")]
pub fn all_processes() -> String {
    let raw = run_stdout_timeout(
        "ps",
        &["-axo", "pid=,ucomm=,args="],
        std::time::Duration::from_secs(5),
    );
    parse_macos_ps(&raw)
}

// ============ Linux：AMD ROCm sysfs ============
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub(super) fn read_vram() -> String {
    let mut sum_used = 0.0_f64;
    let mut sum_total = 0.0_f64;
    let mut cards = 0usize;
    let mut total_cards = 0usize;
    for card in 0..8 {
        let used_path = format!("/sys/class/drm/card{}/device/mem_info_vram_used", card);
        let total_path = format!("/sys/class/drm/card{}/device/mem_info_vram_total", card);
        if let Ok(used) = std::fs::read_to_string(&used_path) {
            if let Ok(used) = used.trim().parse::<f64>() {
                if used.is_finite() && used >= 0.0 {
                    cards += 1;
                    sum_used += used / 1073741824.0;
                    if let Ok(total) = std::fs::read_to_string(&total_path) {
                        if let Ok(total) = total.trim().parse::<f64>() {
                            if total.is_finite() && total > 0.0 {
                                sum_total += total / 1073741824.0;
                                total_cards += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    if cards == 0 {
        return "?".to_string();
    }
    // 仅当全部计数卡都读出 total 时才聚合展示总量，避免多卡缺 total 时总量严重偏小
    if total_cards == cards {
        if cards > 1 {
            format!("{:.1} / {:.1} GB ({}x)", sum_used, sum_total, cards)
        } else {
            format!("{:.1} / {:.1} GB", sum_used, sum_total)
        }
    } else {
        format!("{:.1} GB", sum_used)
    }
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub(super) fn read_temp() -> String {
    let mut max_t: Option<f64> = None;
    for card in 0..8 {
        let dir = format!("/sys/class/drm/card{}/device/hwmon", card);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path().join("temp1_input");
            if let Ok(v) = std::fs::read_to_string(&p) {
                if let Ok(t) = v.trim().parse::<f64>() {
                    if t.is_finite() {
                        let c = t / 1000.0;
                        max_t = Some(max_t.map_or(c, |prev| prev.max(c)));
                        break;
                    }
                }
            }
        }
    }
    max_t
        .map(|t| format!("{:.0}°C", t))
        .unwrap_or_else(|| "-".to_string())
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub(super) fn read_gpu_util() -> String {
    let mut max_u: Option<i64> = None;
    for card in 0..8 {
        let p = format!("/sys/class/drm/card{}/device/gpu_busy_percent", card);
        if let Ok(v) = std::fs::read_to_string(&p) {
            if let Ok(u) = v.trim().parse::<i64>() {
                max_u = Some(max_u.map_or(u, |prev| prev.max(u)));
            }
        }
    }
    max_u
        .map(|u| format!("{}%", u))
        .unwrap_or_else(|| "-".to_string())
}

/// Linux GPU 状态合并：优先使用 AMD ROCm sysfs 有效显存读数；若 sysfs 仅采到核显温度/缺显存（`vram == "?"`），仍允许回退解析 `nvidia-smi` CSV，避免核显+NVIDIA 独显混合平台丢失独显监控。
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
pub(super) fn resolve_linux_gpu_status(
    sysfs: (String, String, String),
    nv_csv: Option<&str>,
) -> SystemStatus {
    let (vram, temp, util) = sysfs;
    if vram != "?" {
        return SystemStatus {
            vram,
            temp,
            util,
            ext: HardwareExtra::default(),
        };
    }
    if let Some((nv_vram, max_temp, max_util, ext)) = nv_csv.and_then(parse_extended_nvidia_csv) {
        return SystemStatus {
            vram: nv_vram,
            temp: max_temp
                .map(|t| format!("{:.0}°C", t))
                .unwrap_or_else(|| temp.clone()),
            util: max_util
                .map(|u| format!("{:.0}%", u))
                .unwrap_or_else(|| util.clone()),
            ext,
        };
    }
    if let Some((nv_vram, max_temp, max_util)) = nv_csv.and_then(parse_windows_gpu_csv) {
        return SystemStatus {
            vram: nv_vram,
            temp: max_temp
                .map(|t| format!("{:.0}°C", t))
                .unwrap_or_else(|| temp.clone()),
            util: max_util
                .map(|u| format!("{:.0}%", u))
                .unwrap_or_else(|| util.clone()),
            ext: HardwareExtra::default(),
        };
    }
    if temp != "-" || util != "-" {
        return SystemStatus {
            vram,
            temp,
            util,
            ext: HardwareExtra::default(),
        };
    }
    SystemStatus::default()
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub(super) fn probe_linux_gpu() -> SystemStatus {
    let sysfs = (read_vram(), read_temp(), read_gpu_util());
    if sysfs.0 != "?" {
        return resolve_linux_gpu_status(sysfs, None);
    }
    static NO_NV_UNTIL: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
        std::sync::OnceLock::new();
    let neg_nv = NO_NV_UNTIL.get_or_init(|| std::sync::Mutex::new(None));
    let skip_nv = neg_nv
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|until| std::time::Instant::now() < until);
    if skip_nv {
        return resolve_linux_gpu_status(sysfs, None);
    }
    let out = run_stdout_timeout(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.used,memory.total,temperature.gpu,utilization.gpu,pstate,clocks.current.graphics,clocks.max.graphics,power.draw,power.limit,fan.speed,pcie.link.gen.current,pcie.link.width.current",
            "--format=csv,noheader,nounits",
        ],
        std::time::Duration::from_secs(5),
    );
    let nv_csv = if parse_extended_nvidia_csv(&out).is_some() {
        Some(out)
    } else {
        let out7 = run_stdout_timeout(
            "nvidia-smi",
            &[
                "--query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu,pstate,clocks.current.graphics,clocks.max.graphics",
                "--format=csv,noheader,nounits",
            ],
            std::time::Duration::from_secs(5),
        );
        if parse_windows_gpu_csv(&out7).is_some() {
            Some(out7)
        } else {
            let fallback = run_stdout_timeout(
                "nvidia-smi",
                &[
                    "--query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu",
                    "--format=csv,noheader,nounits",
                ],
                std::time::Duration::from_secs(5),
            );
            if parse_windows_gpu_csv(&fallback).is_some() {
                Some(fallback)
            } else {
                *neg_nv.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
                None
            }
        }
    };
    resolve_linux_gpu_status(sysfs, nv_csv.as_deref())
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub fn all_processes() -> String {
    // Linux 上直接遍历 /proc/<pid>，避免每 3 秒 spawn `ps` 子进程；无 /proc 时回退 `ps`。
    if let Ok(rd) = std::fs::read_dir("/proc") {
        let mut out = String::new();
        for entry in rd.flatten() {
            let pid_os = entry.file_name();
            let pid_str = pid_os.to_string_lossy();
            if !pid_str.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let p = entry.path();
            let Ok(comm_raw) = std::fs::read_to_string(p.join("comm")) else {
                continue;
            };
            let name = comm_raw
                .trim_end_matches(&['\r', '\n'][..])
                .replace(['\r', '\n'], " ");
            let args = std::fs::read(p.join("cmdline"))
                .map(|bytes| {
                    let mut s = String::with_capacity(bytes.len());
                    for chunk in bytes.split(|&b| b == 0) {
                        if chunk.is_empty() {
                            continue;
                        }
                        if !s.is_empty() {
                            s.push(' ');
                        }
                        s.push_str(&String::from_utf8_lossy(chunk));
                    }
                    s.replace(['\r', '\n'], " ")
                })
                .unwrap_or_default();
            out.push_str(&pid_str);
            out.push('|');
            out.push_str(&name);
            out.push('|');
            out.push_str(&args);
            out.push('\n');
        }
        if !out.is_empty() {
            return out;
        }
    }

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
                out.push('|');
                out.push_str(line);
                out.push_str("|\n");
            }
        }
    }
    out
}

// ============ Windows：NVIDIA nvidia-smi ============
/// 解析 `nvidia-smi --query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu[,pstate,clocks.current.graphics,clocks.max.graphics]`
/// 的 CSV 输出，返回 `(vram_text, max_temp, max_util)`。
/// Windows WDDM 下 GPU 空闲降频到低功耗档（P5~P12，常见 P8 仅 210 MHz）时，
/// 少量桌面合成/OpenGL 帧就会让 NVML `utilization.gpu` 飙到 20%~45%；
/// 仅在低功耗 P-state（>= P5）按 `cur_clock / max_clock` 折算等效占用，高负载 P0~P3 保持原值。
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(super) fn parse_windows_gpu_csv(out: &str) -> Option<(String, Option<f64>, Option<f64>)> {
    let mut sum_used = 0.0_f64;
    let mut sum_total = 0.0_f64;
    let mut cards = 0usize;
    let mut max_temp: Option<f64> = None;
    let mut max_util: Option<f64> = None;
    for line in out.lines() {
        let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if parts.len() >= 2 {
            if let (Ok(used), Ok(total)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                if used.is_finite() && total.is_finite() && used >= 0.0 && total > 0.0 {
                    sum_used += used / 1024.0;
                    sum_total += total / 1024.0;
                    cards += 1;
                }
            }
        }
        if let Some(Ok(t)) = parts.get(2).map(|s| s.parse::<f64>()) {
            if t.is_finite() {
                max_temp = Some(max_temp.map_or(t, |prev| prev.max(t)));
            }
        }
        if let Some(Ok(raw_u)) = parts.get(3).map(|s| s.parse::<f64>()) {
            if !raw_u.is_finite() {
                continue;
            }
            let mut u = raw_u.clamp(0.0, 100.0);
            if let (Some(ps), Some(cur_s), Some(max_s)) = (parts.get(4), parts.get(5), parts.get(6)) {
                let plevel = ps
                    .trim()
                    .strip_prefix(['P', 'p'])
                    .and_then(|d| d.parse::<u32>().ok());
                if let (Some(pl), Ok(cur_clk), Ok(max_clk)) = (
                    plevel,
                    cur_s.parse::<f64>(),
                    max_s.parse::<f64>(),
                ) {
                    if pl >= 5
                        && cur_clk.is_finite()
                        && max_clk.is_finite()
                        && cur_clk > 0.0
                        && max_clk > cur_clk
                    {
                        u = (u * (cur_clk / max_clk)).clamp(0.0, 100.0);
                    }
                }
            }
            max_util = Some(max_util.map_or(u, |prev| prev.max(u)));
        }
    }
    if cards == 0 && max_temp.is_none() && max_util.is_none() {
        return None;
    }
    let vram = if cards == 0 {
        "?".to_string()
    } else if cards > 1 {
        format!("{:.1} / {:.1} GB ({}x)", sum_used, sum_total, cards)
    } else {
        format!("{:.1} / {:.1} GB", sum_used, sum_total)
    };
    Some((vram, max_temp, max_util))
}

fn opt_finite_f32(s: Option<&&str>) -> Option<f32> {
    s.and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|x| x.is_finite() && *x >= 0.0)
}

fn opt_u32(s: Option<&&str>) -> Option<u32> {
    s.and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|x| x.is_finite() && *x >= 0.0)
        .map(|x| x.round() as u32)
}

/// 解析 13 列扩展 `nvidia-smi` CSV：
/// `name,memory.used,memory.total,temperature.gpu,utilization.gpu,pstate,clocks.current.graphics,clocks.max.graphics,power.draw,power.limit,fan.speed,pcie.link.gen.current,pcie.link.width.current`
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(super) fn parse_extended_nvidia_csv(
    out: &str,
) -> Option<(String, Option<f64>, Option<f64>, HardwareExtra)> {
    let mut sum_used = 0.0_f64;
    let mut sum_total = 0.0_f64;
    let mut cards = 0usize;
    let mut max_temp: Option<f64> = None;
    let mut max_util: Option<f64> = None;
    let mut ext = HardwareExtra::default();
    let mut sum_power_w: f32 = 0.0;
    let mut sum_limit_w: f32 = 0.0;
    let mut any_power = false;
    let mut any_limit = false;

    for line in out.lines() {
        let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if parts.len() < 13 {
            continue;
        }
        // `name` 列是唯一可能含逗号的字段；尾部 12 列固定为数值/状态字段，从右侧锚定避免列错位。
        let base = parts.len() - 12;
        let raw_name = parts[..base].join(", ");
        if ext.gpu_name.is_empty() && !raw_name.is_empty() && !raw_name.starts_with('[') {
            ext.gpu_name = raw_name;
        }
        let cols = &parts[base..];
        if let (Ok(used), Ok(total)) = (cols[0].parse::<f64>(), cols[1].parse::<f64>()) {
            if used.is_finite() && total.is_finite() && used >= 0.0 && total > 0.0 {
                sum_used += used / 1024.0;
                sum_total += total / 1024.0;
                cards += 1;
            }
        }
        if let Ok(t) = cols[2].parse::<f64>() {
            if t.is_finite() {
                max_temp = Some(max_temp.map_or(t, |prev| prev.max(t)));
            }
        }
        if let Ok(raw_u) = cols[3].parse::<f64>() {
            if raw_u.is_finite() {
                let mut u = raw_u.clamp(0.0, 100.0);
                let plevel = cols[4]
                    .trim()
                    .strip_prefix(['P', 'p'])
                    .and_then(|d| d.parse::<u32>().ok());
                if let (Some(pl), Ok(cur_clk), Ok(max_clk)) = (
                    plevel,
                    cols[5].parse::<f64>(),
                    cols[6].parse::<f64>(),
                ) {
                    if pl >= 5
                        && cur_clk.is_finite()
                        && max_clk.is_finite()
                        && cur_clk > 0.0
                        && max_clk > cur_clk
                    {
                        u = (u * (cur_clk / max_clk)).clamp(0.0, 100.0);
                    }
                }
                max_util = Some(max_util.map_or(u, |prev| prev.max(u)));
            }
        }
        if let Some(clk) = opt_u32(cols.get(5)) {
            ext.clock_mhz = Some(ext.clock_mhz.map_or(clk, |prev| prev.max(clk)));
        }
        if let Some(pw) = opt_finite_f32(cols.get(7)) {
            sum_power_w += pw;
            any_power = true;
        }
        if let Some(plim) = opt_finite_f32(cols.get(8)) {
            sum_limit_w += plim;
            any_limit = true;
        }
        if let Some(fan) = opt_u32(cols.get(9)) {
            ext.fan_pct = Some(ext.fan_pct.map_or(fan.min(100), |p| p.max(fan.min(100))));
        }
        if ext.pcie_gen.is_none() {
            ext.pcie_gen = opt_u32(cols.get(10));
        }
        if ext.pcie_width.is_none() {
            ext.pcie_width = opt_u32(cols.get(11));
        }
    }
    if cards == 0 && max_temp.is_none() && max_util.is_none() {
        return None;
    }
    if any_power {
        ext.power_w = Some(sum_power_w);
    }
    if any_limit {
        ext.power_limit_w = Some(sum_limit_w);
    }
    let vram = if cards == 0 {
        "?".to_string()
    } else if cards > 1 {
        format!("{:.1} / {:.1} GB ({}x)", sum_used, sum_total, cards)
    } else {
        format!("{:.1} / {:.1} GB", sum_used, sum_total)
    };
    Some((vram, max_temp, max_util, ext))
}

/// Windows GPU 利用率轻度平滑：滤除单帧毛刺，但在推理起停（跳变 >= 35%）时立刻跟进。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn smooth_windows_gpu_util(prev: Option<f64>, cur: f64) -> f64 {
    let cur = cur.clamp(0.0, 100.0);
    match prev {
        Some(p) if (cur - p).abs() < 35.0 => (p * 0.4 + cur * 0.6).clamp(0.0, 100.0),
        _ => cur,
    }
}

/// 解析 Windows 非 NVIDIA 显卡（AMD / Intel）通过 PowerShell 性能计数器与 WMI 采回的单行摘要：
/// 格式：`USED_MB|TOTAL_MB|UTIL_PCT`（任一字段缺失或为 `-` 时按 None 处理）。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn parse_windows_fallback_gpu(out: &str) -> Option<(String, Option<f64>, Option<f64>)> {
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    let parts: Vec<&str> = line.split('|').map(str::trim).collect();
    if parts.len() < 3 {
        return None;
    }
    let used_mb = parts[0]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0);
    let total_mb = parts[1]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0);
    let util = parts[2]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 100.0));
    if used_mb.is_none() && total_mb.is_none() && util.is_none() {
        return None;
    }
    let vram = match (used_mb, total_mb) {
        (Some(u), Some(t)) => format!("{:.1} / {:.1} GB", u / 1024.0, t / 1024.0),
        (Some(u), None) => format!("{:.1} GB", u / 1024.0),
        (None, Some(t)) => format!("- / {:.1} GB", t / 1024.0),
        (None, None) => "-".to_string(),
    };
    Some((vram, None, util))
}

/// Windows 非 NVIDIA 显卡（AMD Radeon / Intel Arc / 核显）兜底探测：
/// 通过与系统语言无关的 CIM 性能类（`Win32_PerfFormattedData_GPUPerformanceCounters_*`）
/// 与注册表/CIM 总显存采集显存占用与 GPU 利用率，并用 InvariantCulture 格式化浮点小数点。
#[cfg(target_os = "windows")]
fn probe_windows_fallback_gpu() -> Option<(String, Option<f64>, Option<f64>)> {
    let ps = "\
$ci = [System.Globalization.CultureInfo]::InvariantCulture; \
$used = 0.0; $hasUsed = $false; \
try { \
  $m = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory -ErrorAction Stop; \
  $s = ($m | Measure-Object -Property DedicatedUsage -Sum).Sum; \
  if ($null -ne $s -and $s -ge 0) { $used = [double]$s / 1048576.0; $hasUsed = $true } \
} catch {}; \
$total = 0.0; $hasTotal = $false; \
try { \
  $reg = Get-ItemProperty 'HKLM:\\SYSTEM\\ControlSet001\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0*' -ErrorAction SilentlyContinue; \
  $bytes = [uint64]0; \
  foreach ($item in $reg) { \
    $v = $item.'HardwareInformation.qwMemorySize'; \
    if ($null -eq $v) { continue }; \
    $b = [uint64]0; \
    if ($v -is [byte[]]) { \
      if ($v.Length -ge 8) { $b = [BitConverter]::ToUInt64($v, 0) } \
      elseif ($v.Length -ge 4) { $b = [uint64][BitConverter]::ToUInt32($v, 0) } \
    } else { \
      try { $b = [uint64]$v } catch {} \
    }; \
    if ($b -gt $bytes) { $bytes = $b } \
  }; \
  if ($bytes -gt 0) { $total = [double]$bytes / 1048576.0; $hasTotal = $true } \
} catch {}; \
if (-not $hasTotal) { \
  try { \
    $vc = Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Where-Object { $_.AdapterRAM -gt 0 }; \
    $bytes = ($vc | Measure-Object -Property AdapterRAM -Maximum).Maximum; \
    if ($bytes -gt 0) { $total = [double]$bytes / 1048576.0; $hasTotal = $true } \
  } catch {} \
}; \
$util = -1.0; \
try { \
  $e = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction Stop | Where-Object { $_.UtilizationPercentage -gt 0 }; \
  if ($e) { \
    $byEng = $e | Group-Object { if ($_.Name -match 'engtype_([^_]+)') { $matches[1] } else { 'other' } } | \
      ForEach-Object { ($_.Group | Measure-Object -Property UtilizationPercentage -Sum).Sum }; \
    $mx = ($byEng | Measure-Object -Maximum).Maximum; \
    if ($null -ne $mx) { $util = [Math]::Min(100.0, [double]$mx) } \
  } else { $util = 0.0 } \
} catch {}; \
$uStr = if ($hasUsed) { ([double]$used).ToString('F1', $ci) } else { '-' }; \
$tStr = if ($hasTotal) { ([double]$total).ToString('F1', $ci) } else { '-' }; \
$gStr = if ($util -ge 0) { ([double]$util).ToString('F1', $ci) } else { '-' }; \
Write-Output \"$uStr|$tStr|$gStr\"";
    let out = run_stdout_timeout(
        &crate::proc::sys_tool("powershell"),
        &["-NoProfile", "-NonInteractive", "-Command", ps],
        std::time::Duration::from_secs(5),
    );
    parse_windows_fallback_gpu(&out)
}

#[cfg(target_os = "windows")]
fn probe_windows_ram_gb() -> Option<(f32, f32)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut st: MEMORYSTATUSEX = std::mem::zeroed();
        st.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut st) == 0 || st.ullTotalPhys == 0 {
            return None;
        }
        const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
        let total = st.ullTotalPhys as f64 / GIB;
        let used = st.ullTotalPhys.saturating_sub(st.ullAvailPhys) as f64 / GIB;
        Some((used as f32, total as f32))
    }
}

#[cfg(target_os = "windows")]
fn probe_windows_cpu_pct() -> Option<f32> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    static PREV: std::sync::OnceLock<std::sync::Mutex<Option<(u64, u64, u64)>>> =
        std::sync::OnceLock::new();
    let to_u64 = |ft: FILETIME| -> u64 { ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64) };
    let (idle, kernel, user) = unsafe {
        let mut i: FILETIME = std::mem::zeroed();
        let mut k: FILETIME = std::mem::zeroed();
        let mut u: FILETIME = std::mem::zeroed();
        if GetSystemTimes(&mut i, &mut k, &mut u) == 0 {
            return None;
        }
        (to_u64(i), to_u64(k), to_u64(u))
    };
    let cell = PREV.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
    let pct = guard.and_then(|(pi, pk, pu)| {
        let di = idle.saturating_sub(pi);
        let dk = kernel.saturating_sub(pk);
        let du = user.saturating_sub(pu);
        let total = dk.saturating_add(du);
        if total == 0 {
            None
        } else {
            let busy = total.saturating_sub(di);
            Some(((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32)
        }
    });
    *guard = Some((idle, kernel, user));
    pct
}

#[cfg(target_os = "windows")]
fn cached_windows_cpu_info() -> String {
    static INFO: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    INFO.get_or_init(|| {
        let (ok, out) = run_stdout_timeout_checked(
            &crate::proc::sys_tool("reg"),
            &[
                "query",
                r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                "/v",
                "ProcessorNameString",
            ],
            std::time::Duration::from_secs(2),
        );
        let mut brand = String::new();
        if ok {
            for line in out.lines() {
                if let Some(pos) = line.find("REG_SZ") {
                    brand = line[pos + 6..].trim().to_string();
                    if !brand.is_empty() {
                        break;
                    }
                }
            }
        }
        if brand.is_empty() {
            brand = std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default();
        }
        let cores = crate::script::physical_cores();
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(cores);
        if brand.is_empty() {
            format!("{} cores · {} threads", cores, threads)
        } else {
            format!("{} · {} cores · {} threads", brand, cores, threads)
        }
    })
    .clone()
}

#[cfg(target_os = "windows")]
fn fill_windows_host_extra(ext: &mut HardwareExtra) {
    if let Some((used, total)) = probe_windows_ram_gb() {
        ext.ram_used_gb = Some(used);
        ext.ram_total_gb = Some(total);
    }
    ext.cpu_pct = probe_windows_cpu_pct();
    ext.cpu_info = cached_windows_cpu_info();
}

#[cfg(target_os = "windows")]
pub(super) fn probe_windows_gpu() -> SystemStatus {
    // 优先 NVIDIA（nvidia-smi）；失败时自动回落 AMD/Intel 性能计数器，并保留短期负缓存避免反复空跑。
    static NO_NV_UNTIL: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
        std::sync::OnceLock::new();
    static NO_ANY_UNTIL: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
        std::sync::OnceLock::new();
    static PREV_UTIL: std::sync::OnceLock<std::sync::Mutex<Option<f64>>> =
        std::sync::OnceLock::new();
    let neg_any = NO_ANY_UNTIL.get_or_init(|| std::sync::Mutex::new(None));
    if let Some(until) = *neg_any.lock().unwrap_or_else(|e| e.into_inner()) {
        if std::time::Instant::now() < until {
            let mut st = SystemStatus::default();
            fill_windows_host_extra(&mut st.ext);
            return st;
        }
    }
    let neg_nv = NO_NV_UNTIL.get_or_init(|| std::sync::Mutex::new(None));
    let skip_nv = neg_nv
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|until| std::time::Instant::now() < until);

    let mut ext = HardwareExtra::default();
    let mut parsed = if skip_nv {
        None
    } else {
        let (_, out13) = run_nvidia_smi_timeout(
            &[
                "--query-gpu=name,memory.used,memory.total,temperature.gpu,utilization.gpu,pstate,clocks.current.graphics,clocks.max.graphics,power.draw,power.limit,fan.speed,pcie.link.gen.current,pcie.link.width.current",
                "--format=csv,noheader,nounits",
            ],
            std::time::Duration::from_secs(5),
        );
        let nv = if let Some((vram, temp, util, nv_ext)) = parse_extended_nvidia_csv(&out13) {
            ext = nv_ext;
            Some((vram, temp, util))
        } else {
            let (_, out7) = run_nvidia_smi_timeout(
                &[
                    "--query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu,pstate,clocks.current.graphics,clocks.max.graphics",
                    "--format=csv,noheader,nounits",
                ],
                std::time::Duration::from_secs(5),
            );
            // 极少数老驱动/虚拟 GPU 若不支持 clocks/pstate 字段导致解析失败，回退到基础 4 列查询
            parse_windows_gpu_csv(&out7).or_else(|| {
                let (_, fallback) = run_nvidia_smi_timeout(
                    &[
                        "--query-gpu=memory.used,memory.total,temperature.gpu,utilization.gpu",
                        "--format=csv,noheader,nounits",
                    ],
                    std::time::Duration::from_secs(5),
                );
                parse_windows_gpu_csv(&fallback)
            })
        };
        if nv.is_none() {
            *neg_nv.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
        }
        nv
    };

    if parsed.is_none() {
        parsed = probe_windows_fallback_gpu();
    }

    fill_windows_host_extra(&mut ext);

    let Some((vram, max_temp, raw_util)) = parsed else {
        *neg_any.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(20));
        return SystemStatus {
            ext,
            ..SystemStatus::default()
        };
    };
    let util_val = raw_util.map(|cur| {
        let cell = PREV_UTIL.get_or_init(|| std::sync::Mutex::new(None));
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        let smoothed = smooth_windows_gpu_util(*g, cur);
        *g = Some(smoothed);
        smoothed
    });
    SystemStatus {
        vram,
        temp: max_temp.map(|t| format!("{:.0}°C", t)).unwrap_or_else(|| "-".to_string()),
        util: util_val.map(|u| format!("{:.0}%", u)).unwrap_or_else(|| "-".to_string()),
        ext,
    }
}

// ============ Windows：原生进程枚举（Toolhelp 快照 + ntdll 读命令行） ============
//
// 取代 3 秒一次的 PowerShell Get-CimInstance 冷启动（每次几百 ms）：原生路径
// 不开子进程，约 1ms。过滤行为对齐原 WQL：
//   Name LIKE 'llama%'/'strata%'/'python%'/'sd%'/'ai-launcher%'
//   OR Name='cmd.exe'/'bash.exe'/'sh.exe'
//   OR CommandLine LIKE '%.gguf%'/'%--wrap%'
// WQL 的 LIKE / = 一律不区分大小写，这里统一转小写比较；名字命中的直接收，
// 名字未命中的读命令行做子串兜底，命中集合 = 两者并集（与 WQL 的 OR 等价）。
//
// 命令行读取用 ntdll 的 NtQueryInformationProcess(ProcessCommandLineInformation)，
// 命令行读取走双机制，new() 用「读自身命令行」自检后在整次快照期间固定其中一条：
// 1) NtQueryInformationProcess(ProcessCommandLineInformation=75)——Win8.1 起的主流
//    内核侧读法：只需 PROCESS_QUERY_LIMITED_INFORMATION，内核代为钻目标 PEB，提权
//    目标同样能读，WOW64 由内核按调用方位数回填，读写都在自家缓冲（sysinfo crate
//    现行做法，PEB 直读曾只留给 Win8.0 兜底）；
// 2) PEB 直读兜底——实测 Windows 11 26200（25H2）已把类 75 废掉（任何缓冲尺寸都
//    返回 STATUS_INFO_LENGTH_MISMATCH 且 ReturnLength=0），此时改走
//    OpenProcess(QUERY_INFORMATION|VM_READ) + ProcessBasicInformation 拿 PEB（经典
//    布局，请求长度必须正好等于结构体大小：26200 上多给会拿到 PEB 在 +16 的另一种
//    64 字节扩展布局或直接 mismatch）→ ReadProcessMemory 钻 ProcessParameters
//    （x64 +0x20 / x86 +0x10）→ CommandLine UNICODE_STRING（x64 +0x70 / x86 +0x40；
//    WOW64 目标经 ProcessWow64Information 取 PEB32 后走 32 位布局）→ 按 Length 读
//    UTF-16 原始命令行。
// 权限不足 / 目标已退出读不到命令行 → 该进程命令行留空（与 WQL 的 CommandLine 为
// NULL 行为一致）。两条机制都读不出自身命令行（机制性失败）→ None，调用方退回
// PowerShell 原实现。
#[cfg(target_os = "windows")]
mod native_proc_probe {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{
        IsWow64Process, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_VM_READ,
    };

    /// NtQueryInformationProcess 签名（ntdll 导出，windows-sys 未声明，运行时解析）。
    type NtQueryInformationProcessFn = unsafe extern "system" fn(
        process_handle: HANDLE,
        process_information_class: u32,
        process_information: *mut c_void,
        process_information_length: u32,
        return_length: *mut u32,
    ) -> i32; // NTSTATUS

    /// ProcessInformationClass::ProcessCommandLineInformation（机制一，主流 Win10/11）。
    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 75;
    /// ProcessInformationClass::ProcessBasicInformation（机制二，PEB 基址，经典布局）。
    const PROCESS_BASIC_INFORMATION_CLASS: u32 = 0;
    /// ProcessInformationClass::ProcessWow64Information（输出 = 32 位目标的 PEB32 地址，
    /// 原生 64 位目标输出 NULL）。
    const PROCESS_WOW64_INFORMATION_CLASS: u32 = 26;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
    const STATUS_BUFFER_OVERFLOW: i32 = 0x8000_0005u32 as i32;
    const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023u32 as i32;
    /// 命令行缓冲防御上限：CreateProcess 限 32767 字符，实际远用不到 1MB。
    const MAX_CMDLINE_BYTES: u32 = 1 << 20;

    /// 本机位宽的 PEB→ProcessParameters 偏移。
    #[cfg(target_pointer_width = "64")]
    const PEB_PROCESS_PARAMETERS_OFFSET: usize = 0x20;
    #[cfg(target_pointer_width = "32")]
    const PEB_PROCESS_PARAMETERS_OFFSET: usize = 0x10;
    /// 本机位宽的 RTL_USER_PROCESS_PARAMETERS.CommandLine 偏移与 UNICODE_STRING 布局。
    #[cfg(target_pointer_width = "64")]
    const NATIVE_COMMAND_LINE_OFFSET: usize = 0x70;
    #[cfg(target_pointer_width = "32")]
    const NATIVE_COMMAND_LINE_OFFSET: usize = 0x40;
    #[cfg(target_pointer_width = "64")]
    const NATIVE_UNICODE_STRING_SIZE: usize = 16;
    #[cfg(target_pointer_width = "32")]
    const NATIVE_UNICODE_STRING_SIZE: usize = 8;
    #[cfg(target_pointer_width = "64")]
    const NATIVE_UNICODE_STRING_BUF_OFFSET: usize = 8;
    #[cfg(target_pointer_width = "32")]
    const NATIVE_UNICODE_STRING_BUF_OFFSET: usize = 4;
    /// WOW64 目标的 32 位布局常量（与本机位宽无关）。
    const PEB32_PROCESS_PARAMETERS_OFFSET: usize = 0x10;
    const WOW64_COMMAND_LINE_OFFSET: usize = 0x40;
    const WOW64_UNICODE_STRING_BUF_OFFSET: usize = 4;

    /// PROCESS_BASIC_INFORMATION（x64 48 字节 / x86 24 字节经典布局，PEB 基址在
    /// exit_status 之后第一个指针位）。请求长度必须正好是 size_of：26200 上传 64
    /// 会拿到 PEB 在 +16 的扩展布局，上传 128 直接 mismatch。
    #[repr(C)]
    #[derive(Default)]
    struct ProcessBasicInformation {
        exit_status: i32,
        peb_base_address: *mut c_void,
        affinity_mask: usize,
        base_priority: i32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    /// WQL Name 前缀集合：Name LIKE 'xxx%'（不区分大小写）。
    const NAME_PREFIXES: &[&str] = &["llama", "strata", "python", "sd", "ai-launcher"];
    /// WQL Name 精确集合：Name='xxx'（不区分大小写）。
    const NAME_EXACTS: &[&str] = &["cmd.exe", "bash.exe", "sh.exe"];

    /// 枚举成功 → Some("pid|name|cmdline\n"…)；机制性失败（快照打不开 / ntdll
    /// 缺失 / 类号不支持）→ None，调用方退回 PowerShell。结果为空 = 确实无匹配进程。
    pub(super) fn snapshot_processes() -> Option<String> {
        let query = CmdLineQuery::new()?;
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut out = String::new();
        unsafe {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    collect_process(&query, &entry, &mut out);
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        Some(out)
    }

    /// 一条进程：名字命中的直接收；名字未命中的读命令行兜底。
    /// 无论命中方式，第三列都带完整命令行（run_state 指纹匹配要用），与 WQL 输出一致。
    fn collect_process(query: &CmdLineQuery, entry: &PROCESSENTRY32W, out: &mut String) {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        if name.is_empty() {
            return;
        }
        let cmdline = query.cmdline_of(entry.th32ProcessID);
        // 命令行里可能带换行（如 pwsh -Command 的多行脚本、python -c 的多行代码）：
        // 行协议一行一进程，必须先把 \r/\n 压成空格，否则本行在首个换行处被截断
        // （指纹匹配丢内容），余下行还会以碎片形式污染下游 splitn(3,'|') 解析。
        let cmdline = cmdline.replace(['\r', '\n'], " ");
        if name_matches(&name.to_ascii_lowercase()) || cmd_matches(&cmdline.to_ascii_lowercase()) {
            out.push_str(&entry.th32ProcessID.to_string());
            out.push('|');
            out.push_str(&name);
            out.push('|');
            out.push_str(&cmdline);
            out.push('\n');
        }
    }

    /// WQL 的 Name 集合（LIKE 前缀 + 精确匹配），入参须已转小写。
    fn name_matches(name_lower: &str) -> bool {
        NAME_PREFIXES.iter().any(|p| name_lower.starts_with(p))
            || NAME_EXACTS.contains(&name_lower)
    }

    /// WQL 的 CommandLine 兜底子串（'%.gguf%' / '%.strata%' / '%--wrap%'），入参须已转小写。
    fn cmd_matches(cmd_lower: &str) -> bool {
        cmd_lower.contains(".gguf") || cmd_lower.contains(".strata") || cmd_lower.contains("--wrap")
    }

    /// ntdll 命令行查询器：GetModuleHandleW + GetProcAddress 解析一次，整个快照期间复用。
    /// use_peb=false 走类 75 内核侧读法；true 走 PEB 直读兜底（见模块头注释）。
    struct CmdLineQuery {
        nt_query_information_process: NtQueryInformationProcessFn,
        use_peb: bool,
    }

    /// ReadProcessMemory 薄封装：地址为 0 / 读不满都算失败。
    unsafe fn read_remote(handle: HANDLE, address: usize, buffer: *mut c_void, size: usize) -> bool {
        if address == 0 || size == 0 {
            return false;
        }
        let mut got: usize = 0;
        ReadProcessMemory(handle, address as *const c_void, buffer, size, &mut got) != 0
            && got == size
    }

    impl CmdLineQuery {
        /// 解析 ntdll 的 NtQueryInformationProcess（windows-sys 未声明，运行时取）。
        fn resolve_nt_query() -> Option<NtQueryInformationProcessFn> {
            unsafe {
                let ntdll_name: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
                let ntdll = GetModuleHandleW(ntdll_name.as_ptr());
                if ntdll.is_null() {
                    return None;
                }
                let fn_name = b"NtQueryInformationProcess\0";
                let f: NtQueryInformationProcessFn =
                    std::mem::transmute(GetProcAddress(ntdll, fn_name.as_ptr())?);
                Some(f)
            }
        }

        /// 解析失败，或两条机制都读不出自身命令行（机制性失败）→ None → 退回 PowerShell。
        fn new() -> Option<Self> {
            let f = Self::resolve_nt_query()?;
            // 自检：读自身命令行。本程序启动必然带 argv，读出来为空说明该机制不可用。
            // 类 75 优先（内核侧读、提权目标也能读、无跨进程指针运算），被废的机器
            // （实测 Win11 26200）退到 PEB 直读。
            let with_class75 = Self {
                nt_query_information_process: f,
                use_peb: false,
            };
            if !with_class75.cmdline_of(std::process::id()).is_empty() {
                return Some(with_class75);
            }
            let with_peb = Self {
                nt_query_information_process: f,
                use_peb: true,
            };
            if !with_peb.cmdline_of(std::process::id()).is_empty() {
                return Some(with_peb);
            }
            None
        }

        /// 读一个进程的完整命令行。读不到（权限不足/已退出/系统进程）返回空串，
        /// 与 WQL 里 CommandLine 为 NULL 的行为一致（匹配不上、第三列输出为空）。
        fn cmdline_of(&self, pid: u32) -> String {
            let access = if self.use_peb {
                PROCESS_QUERY_INFORMATION | PROCESS_VM_READ
            } else {
                PROCESS_QUERY_LIMITED_INFORMATION
            };
            unsafe {
                let handle = OpenProcess(access, 0, pid);
                if handle.is_null() {
                    return String::new();
                }
                let s = if self.use_peb {
                    self.query_cmdline_via_peb(handle)
                } else {
                    self.query_cmdline_via_class75(handle)
                };
                CloseHandle(handle);
                s
            }
        }

        /// 机制一：类 75 两次调用协商缓冲——先空缓冲拿所需字节数（STATUS_INFO_LENGTH_
        /// MISMATCH 且回填 ReturnLength），再按长度实取，内核把 UNICODE_STRING +
        /// 字符串整体回填进我们的缓冲（sysinfo ph_query_process_variable_size 同款）。
        unsafe fn query_cmdline_via_class75(&self, handle: HANDLE) -> String {
            let mut need: u32 = 0;
            let st = (self.nt_query_information_process)(
                handle,
                PROCESS_COMMAND_LINE_INFORMATION,
                std::ptr::null_mut(),
                0,
                &mut need,
            );
            if st != STATUS_INFO_LENGTH_MISMATCH
                && st != STATUS_BUFFER_OVERFLOW
                && st != STATUS_BUFFER_TOO_SMALL
            {
                return String::new();
            }
            if need == 0 || need > MAX_CMDLINE_BYTES {
                return String::new();
            }
            let mut buf = vec![0u8; need as usize];
            let mut got: u32 = 0;
            let st = (self.nt_query_information_process)(
                handle,
                PROCESS_COMMAND_LINE_INFORMATION,
                buf.as_mut_ptr() as *mut c_void,
                need,
                &mut got,
            );
            if st != 0 {
                return String::new();
            }
            parse_command_line(&buf)
        }

        /// 机制二：PEB 直读。ProcessBasicInformation（经典布局）拿 PEB 基址，再钻
        /// ProcessParameters → CommandLine UNICODE_STRING → 按长度读出 UTF-16。
        /// WOW64（32 位）目标经 ProcessWow64Information 拿 PEB32 后按 32 位布局读。
        unsafe fn query_cmdline_via_peb(&self, handle: HANDLE) -> String {
            let mut pbi = ProcessBasicInformation::default();
            let mut ret: u32 = 0;
            let st = (self.nt_query_information_process)(
                handle,
                PROCESS_BASIC_INFORMATION_CLASS,
                &mut pbi as *mut _ as *mut c_void,
                std::mem::size_of::<ProcessBasicInformation>() as u32,
                &mut ret,
            );
            if st != 0 {
                return String::new();
            }
            let peb = pbi.peb_base_address as usize;
            if peb == 0 {
                return String::new();
            }
            let mut wow64: i32 = 0;
            if IsWow64Process(handle, &mut wow64) != 0 && wow64 != 0 {
                // 输出缓冲收到的是 PEB32 地址（PVOID，64 位调用方写 8 字节）。
                let mut peb32: usize = 0;
                let st = (self.nt_query_information_process)(
                    handle,
                    PROCESS_WOW64_INFORMATION_CLASS,
                    &mut peb32 as *mut usize as *mut c_void,
                    std::mem::size_of::<usize>() as u32,
                    &mut ret,
                );
                if st != 0 || peb32 == 0 {
                    return String::new();
                }
                let mut params: u32 = 0;
                if !read_remote(
                    handle,
                    peb32 + PEB32_PROCESS_PARAMETERS_OFFSET,
                    &mut params as *mut u32 as *mut c_void,
                    4,
                ) {
                    return String::new();
                }
                self.read_remote_command_line(handle, params as usize, true)
            } else {
                let mut params: usize = 0;
                if !read_remote(
                    handle,
                    peb + PEB_PROCESS_PARAMETERS_OFFSET,
                    &mut params as *mut usize as *mut c_void,
                    std::mem::size_of::<usize>(),
                ) {
                    return String::new();
                }
                self.read_remote_command_line(handle, params, false)
            }
        }

        /// 从 ProcessParameters 地址读 CommandLine（UNICODE_STRING）再读字符串。
        /// remote_32bit：WOW64 目标走 32 位布局（UNICODE_STRING 8 字节、Buffer 是
        /// 32 位地址、偏移 0x40）；否则按本机位宽布局（偏移 0x70/0x40）。
        unsafe fn read_remote_command_line(
            &self,
            handle: HANDLE,
            params: usize,
            remote_32bit: bool,
        ) -> String {
            let (us_size, cmd_off, buf_off, buf_width) = if remote_32bit {
                (
                    8usize,
                    WOW64_COMMAND_LINE_OFFSET,
                    WOW64_UNICODE_STRING_BUF_OFFSET,
                    4usize,
                )
            } else {
                (
                    NATIVE_UNICODE_STRING_SIZE,
                    NATIVE_COMMAND_LINE_OFFSET,
                    NATIVE_UNICODE_STRING_BUF_OFFSET,
                    std::mem::size_of::<usize>(),
                )
            };
            let mut us = [0u8; 16];
            if !read_remote(handle, params + cmd_off, us.as_mut_ptr() as *mut c_void, us_size) {
                return String::new();
            }
            let length = u16::from_le_bytes([us[0], us[1]]) as usize;
            if length == 0 || !length.is_multiple_of(2) || length > MAX_CMDLINE_BYTES as usize {
                return String::new();
            }
            // 不假设布局常量正确：缓冲头只有 16 字节，任何偏移超出时安静返回空串
            let address = if buf_width == 4 {
                let Some(w) = us.get(4..8) else {
                    return String::new();
                };
                u32::from_le_bytes([w[0], w[1], w[2], w[3]]) as usize
            } else {
                let Some(w) = us.get(buf_off..buf_off + 8) else {
                    return String::new();
                };
                let mut b = [0u8; 8];
                b.copy_from_slice(w);
                usize::from_le_bytes(b)
            };
            if address == 0 {
                return String::new();
            }
            let mut units = vec![0u16; length / 2];
            if !read_remote(handle, address, units.as_mut_ptr() as *mut c_void, length) {
                return String::new();
            }
            utf16_lossy_trimmed(&units)
        }
    }

    /// 返回缓冲头部是内核按调用方位数回填的 UNICODE_STRING：
    /// { Length（字节，不含 NUL）, MaximumLength, pad, Buffer }，Buffer 指向同一
    /// 分配内的字符串数据。按 Length 精确切出原始命令行（引号原样保留，不做
    /// CommandLineToArgvW 重组——WQL 的 CommandLine 就是原始串）。
    unsafe fn parse_command_line(buf: &[u8]) -> String {
        #[repr(C)]
        struct UnicodeString {
            length: u16,
            #[allow(dead_code)]
            maximum_length: u16,
            buffer: *mut u16,
        }
        if buf.len() < std::mem::size_of::<UnicodeString>() {
            return String::new();
        }
        let us = std::ptr::read_unaligned(buf.as_ptr() as *const UnicodeString);
        let bytes = us.length as usize;
        if bytes == 0 || !bytes.is_multiple_of(2) || us.buffer.is_null() {
            return String::new();
        }
        // Buffer 必须落在本缓冲内（内核保证），越界或地址溢出视为布局异常直接放弃。
        let base = buf.as_ptr() as usize;
        let start = us.buffer as usize;
        let Some(end) = start.checked_add(bytes) else {
            return String::new();
        };
        let Some(buf_end) = base.checked_add(buf.len()) else {
            return String::new();
        };
        if start < base || end > buf_end {
            return String::new();
        }
        let rel_start = start - base;
        let rel_end = end - base;
        let units: Vec<u16> = buf[rel_start..rel_end]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        utf16_lossy_trimmed(&units)
    }

    /// UTF-16 → String（有损），去掉个别路径计入 Length 的结尾 NUL 以免污染子串匹配。
    fn utf16_lossy_trimmed(units: &[u16]) -> String {
        let mut s = String::from_utf16_lossy(units);
        while s.ends_with('\0') {
            s.pop();
        }
        s
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 原生枚举机制自检：ntdll 解析、类号支持、快照创建、全量遍历、
        /// 每条读到的命令行解析都不得崩；行格式必须是 pid|name|cmdline。
        #[test]
        fn snapshot_machinery_works() {
            let out = snapshot_processes().expect("原生枚举不应整体失败");
            for line in out.lines() {
                let parts: Vec<&str> = line.splitn(3, '|').collect();
                assert_eq!(parts.len(), 3, "行格式必须是 pid|name|cmdline: {line}");
                assert!(
                    parts[0].chars().all(|c| c.is_ascii_digit()),
                    "pid 应为纯数字: {line}"
                );
                assert!(!parts[1].is_empty(), "进程名不应为空: {line}");
            }
        }

        /// 自身命令行必须读得到（new() 自检路径），且是原始串（含完整路径）。
        #[test]
        fn self_cmdline_is_read_verbatim() {
            let q = CmdLineQuery::new().expect("ntdll 命令行路径应可用");
            let own = q.cmdline_of(std::process::id());
            assert!(!own.is_empty(), "自身命令行不应为空");
            assert!(
                own.to_ascii_lowercase().contains(".exe"),
                "自身命令行应包含测试二进制路径: {own}"
            );
        }

        /// PEB 直读路径单独验证：类 75 被废的机器（实测 Win11 26200）上它是唯一
        /// 机制，必须能读出自身命令行，防止这条兜底悄悄烂掉。
        #[test]
        fn peb_route_reads_self_cmdline() {
            let Some(f) = CmdLineQuery::resolve_nt_query() else {
                panic!("ntdll 应可解析");
            };
            let q = CmdLineQuery {
                nt_query_information_process: f,
                use_peb: true,
            };
            let own = q.cmdline_of(std::process::id());
            assert!(!own.is_empty(), "PEB 路径应能读出自身命令行");
            assert!(
                own.to_ascii_lowercase().contains(".exe"),
                "自身命令行应包含测试二进制路径: {own}"
            );
        }
    }
}

#[cfg(target_os = "windows")]
pub fn all_processes() -> String {
    // 必须拿到完整命令行：run_state 用 model_files 里的模型路径做指纹匹配，
    // 而 tasklist 只有进程名，model_files 非空时永远匹配不上 → 状态永远「未运行」。
    // 仅拉取与模型引擎/脚本相关的进程，把上百 KB 的全量进程表缩减至数 KB。
    // 除了按进程名，还按命令行兜底（`.gguf` / 启动器日志标记）：用户常把推理程序改名
    // （server.exe、my-llama.exe…），只按名字过滤会漏匹配 → 明明在跑却显示「未运行」。
    //
    // 优先原生枚举（Toolhelp + ntdll，约 1ms）；机制性失败才退回下面的 PowerShell。
    // 原生成功但结果为空 = 真的没有匹配进程，直接返回——不能为空结果去吃一次
    // PowerShell 冷启动，否则 3 秒一次的探活又慢回去。
    if let Some(native) = native_proc_probe::snapshot_processes() {
        return native;
    }
    // 兜底：wmic 在 Win11 24H2 起已移除，改用 Get-CimInstance，并强制 UTF-8 输出避免中文路径变乱码。
    let ps = run_stdout_timeout(
        &crate::proc::sys_tool("powershell"),
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Get-CimInstance Win32_Process -Filter \"Name LIKE 'llama%' OR Name LIKE 'strata%' OR Name LIKE 'python%' OR Name LIKE 'sd%' OR Name='cmd.exe' OR Name='bash.exe' OR Name='sh.exe' OR Name LIKE 'ai-launcher%' OR CommandLine LIKE '%.gguf%' OR CommandLine LIKE '%.strata%' OR CommandLine LIKE '%--wrap%'\" | ForEach-Object { '{0}|{1}|{2}' -f $_.ProcessId, $_.Name, (([string]$_.CommandLine) -replace '[\\r\\n]+', ' ') }",
        ],
        std::time::Duration::from_secs(6),
    );
    if !ps.trim().is_empty() {
        return ps;
    }
    // 兜底：PowerShell 不可用时用 tasklist CSV 转为统一的 `PID|Name|` 格式供 process.rs 解析
    let csv = run_stdout(&crate::proc::sys_tool("tasklist"), &["/FO", "CSV", "/NH"]);
    let mut out = String::new();
    for line in csv.lines() {
        let mut cols = line.split("\",\"");
        let name = cols.next().unwrap_or("").trim().trim_matches('"');
        let pid = cols.next().unwrap_or("").trim().trim_matches('"');
        if !name.is_empty() && !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(pid);
            out.push('|');
            out.push_str(name);
            out.push_str("|\n");
        }
    }
    out
}

#[cfg(test)]
mod macos_ps_tests {
    use super::parse_macos_ps;

    #[test]
    fn double_space_heuristic_rejects_duplicated_first_token() {
        let ps = "  792 python3 python3 serve.py  arg2\n  793 Google Chrome He  /Applications/Google Chrome.app/Contents/MacOS/Google Chrome\n";
        let parsed = parse_macos_ps(ps);
        assert!(
            parsed.contains("792|python3|python3 serve.py  arg2\n"),
            "实际输出: {}",
            parsed
        );
        assert!(
            parsed.contains("793|Google Chrome He|/Applications/Google Chrome.app/Contents/MacOS/Google Chrome\n"),
            "实际输出: {}",
            parsed
        );
    }
}

