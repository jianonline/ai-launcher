//! 系统状态探测：显存、温度、GPU 利用率、进程列表。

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

/// 读显存占用（AMD sysfs）。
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

/// 读 GPU 温度（AMD hwmon）。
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

/// 读 GPU 利用率（AMD gpu_busy_percent）。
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

/// 获取所有进程命令行（用于运行状态指纹匹配）。
pub fn all_processes() -> String {
    Command::new("ps")
        .args(["-eo", "args="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}
