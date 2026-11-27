//! 系统状态探测：显存、温度、GPU 利用率、进程列表。
//! 跨平台：Linux 读 sysfs（AMD ROCm），Windows 读 nvidia-smi。

use std::process::Command;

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
    Command::new(cmd)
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
    // tasklist 列出进程名，wmic 或 powershell 拿命令行更全
    run_stdout("tasklist", &["/FO", "CSV"])
}
