//! 配置读写：llama.cpp 路径等设置，存 config.json（项目根目录）。

use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    /// 用户指定的 llama.cpp bin 目录（空 = 用脚本默认值）
    pub llama_path: String,
    /// 用户指定的 sd.cpp 目录（空 = 用脚本默认值）
    pub sd_path: String,
    /// 用户指定的 ComfyUI 工作目录（空 = 用脚本默认值）
    pub comfy_path: String,
    /// 用户指定的 Strata 引擎安装根目录（空 = 自动探测）
    pub strata_path: String,
    /// 局域网共享：开着的话服务监听 0.0.0.0，局域网内其他设备也能连
    pub lan_share: bool,
    /// 局域网共享时对话类服务用的端口（默认 8090，和本机 8092 岔开）
    pub lan_port_chat: String,
    /// 局域网共享时绘图类服务用的端口（默认 8091，和本机 8292 岔开）
    pub lan_port_draw: String,
    /// ComfyUI 纯净模式：不加载 FreeVideo 这类会接管整个网页界面的插件（默认开）
    pub comfy_pure: bool,
    /// 出图目录（空 = 自动用 ComfyUI 的 output 文件夹）
    pub output_path: String,
    /// 界面语言："zh" / "en"（空 = 启动时按宿主机语言自动判定）
    pub lang: String,
    /// 主题："light" / "dark"（空 = 跟随系统）
    pub theme: String,
    /// 窗口是否置顶（一直浮在其他窗口上方）
    pub always_on_top: bool,
    /// GitHub API token（可选）。填了能提高匿名调用限流上限，
    /// 只在 strata 自带 feed 不可用、退回 GitHub API 时才用到。
    pub github_token: String,
    /// 下载代理（http://127.0.0.1:7890 之类），空 = 直连
    pub proxy: String,
    /// 模型启动后自动打开浏览器（默认关）。
    /// 想开的时候脚本里也能自己设 AI_OPEN_BROWSER=1，这里只是给界面一个统一开关。
    pub open_browser: bool,
    /// 日志保留天数：启动时清理比这更旧的 .log（默认 3；0 = 不清理）
    pub log_retention_days: u32,
    /// 启动时自动在后台检查 ai-launcher 新版本（默认开）
    pub auto_check_update: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            llama_path: String::new(),
            sd_path: String::new(),
            comfy_path: String::new(),
            strata_path: String::new(),
            lan_share: false,
            lan_port_chat: "8090".to_string(),
            lan_port_draw: "8091".to_string(),
            comfy_pure: true,
            output_path: String::new(),
            lang: String::new(),
            theme: String::new(),
            always_on_top: false,
            github_token: String::new(),
            proxy: String::new(),
            open_browser: false,
            log_retention_days: 3,
            auto_check_update: true,
        }
    }
}

impl Config {
    /// 配置文件路径：项目根目录下的 config.json。
    pub fn config_path() -> PathBuf {
        let dir = crate::script::scripts_dir();
        dir.parent()
            .map(|p| p.join("config.json"))
            .unwrap_or_else(|| PathBuf::from("config.json"))
    }

    /// 从 config.json 加载；若文件损坏则自动备份为 `.corrupt.<ts>` 再回落默认，避免下次保存永久覆盖丢失数据。
    pub fn load() -> Self {
        let path = Self::config_path();
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                let clean = content.trim_start_matches('\u{FEFF}');
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(clean) {
                    let get = |k: &str| -> String {
                        v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
                    };
                    return Config {
                        llama_path: get("llama_path"),
                        sd_path: get("sd_path"),
                        comfy_path: get("comfy_path"),
                        strata_path: get("strata_path"),
                        lan_share: v.get("lan_share").and_then(|x| x.as_bool()).unwrap_or(false),
                        lan_port_chat: {
                            let t = get("lan_port_chat");
                            if t.is_empty() { "8090".to_string() } else { t }
                        },
                        lan_port_draw: {
                            let t = get("lan_port_draw");
                            if t.is_empty() { "8091".to_string() } else { t }
                        },
                        comfy_pure: v.get("comfy_pure").and_then(|x| x.as_bool()).unwrap_or(true),
                        output_path: get("output_path"),
                        lang: get("lang"),
                        theme: get("theme"),
                        github_token: get("github_token"),
                        proxy: get("proxy"),
                        always_on_top: v
                            .get("always_on_top")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                        open_browser: v
                            .get("open_browser")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                        log_retention_days: v
                            .get("log_retention_days")
                            .and_then(|x| x.as_u64())
                            .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
                            .unwrap_or(3),
                        auto_check_update: v
                            .get("auto_check_update")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true),
                    };
                } else if !clean.trim().is_empty() {
                    backup_corrupt_file(&path);
                }
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                backup_corrupt_file(&path);
            }
            Err(_) => {}
        }
        Config::default()
    }

    /// 保存到 config.json。
    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::json!({
            "llama_path": self.llama_path,
            "sd_path": self.sd_path,
            "comfy_path": self.comfy_path,
            "strata_path": self.strata_path,
            "lan_share": self.lan_share,
            "lan_port_chat": self.lan_port_chat,
            "lan_port_draw": self.lan_port_draw,
            "comfy_pure": self.comfy_pure,
            "output_path": self.output_path,
            "lang": self.lang,
            "theme": self.theme,
            "github_token": self.github_token,
            "proxy": self.proxy,
            "always_on_top": self.always_on_top,
            "open_browser": self.open_browser,
            "log_retention_days": self.log_retention_days,
            "auto_check_update": self.auto_check_update,
        });
        let text = serde_json::to_string_pretty(&json)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write(&path, text.as_bytes())
    }
}

/// 损坏的 JSON 配置文件在回落默认值之前先保留一份 `.corrupt.<ts>` 备份，防止下次保存永久抹掉原内容。
pub fn backup_corrupt_file(path: &std::path::Path) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data");
    let bak = path.with_file_name(format!("{}.corrupt.{}", name, ts));
    let _ = std::fs::copy(path, &bak);
}

/// 原子写文件：先写同目录临时文件再替换目标文件，防止写入中途崩溃把配置/模型库截断成空文件。
pub fn atomic_write(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data");
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{}.{}.{}.tmp", name, std::process::id(), seq));

    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        let _ = f.sync_all();
    }

    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            // Windows 上目标已存在时 rename 会失败：先备份旧文件再替换，失败时回滚
            if path.exists() {
                let bak = path.with_file_name(format!(".{}.{}.{}.bak", name, std::process::id(), seq));
                let _ = std::fs::remove_file(&bak);
                if std::fs::rename(path, &bak).is_ok() {
                    match std::fs::rename(&tmp, path) {
                        Ok(()) => {
                            let _ = std::fs::remove_file(&bak);
                            return Ok(());
                        }
                        Err(e2) => {
                            let _ = std::fs::rename(&bak, path);
                            let _ = std::fs::remove_file(&tmp);
                            return Err(e2);
                        }
                    }
                }
            }
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}
