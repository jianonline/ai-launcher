//! 配置读写：llama.cpp 路径等设置，存 config.json（项目根目录）。

use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct Config {
    /// 用户指定的 llama.cpp bin 目录（空 = 用脚本默认值）
    pub llama_path: String,
    /// 用户指定的 sd.cpp 目录（空 = 用脚本默认值）
    pub sd_path: String,
    /// 用户指定的 ComfyUI 工作目录（空 = 用脚本默认值）
    pub comfy_path: String,
    /// 用户指定的 Strata 引擎安装根目录（空 = 自动探测）
    pub strata_path: String,
}

impl Config {
    /// 配置文件路径：项目根目录下的 config.json。
    pub fn config_path() -> PathBuf {
        let dir = crate::script::scripts_dir();
        dir.parent()
            .map(|p| p.join("config.json"))
            .unwrap_or_else(|| PathBuf::from("config.json"))
    }

    /// 从 config.json 加载。
    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&content) {
                let get = |k: &str| -> String {
                    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
                };
                return Config {
                    llama_path: get("llama_path"),
                    sd_path: get("sd_path"),
                    comfy_path: get("comfy_path"),
                    strata_path: get("strata_path"),
                };
            }
        }
        Config::default()
    }

    /// 保存到 config.json。
    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::json!({
            "llama_path": self.llama_path,
            "sd_path": self.sd_path,
            "comfy_path": self.comfy_path,
            "strata_path": self.strata_path,
        });
        std::fs::write(&path, serde_json::to_string_pretty(&json).unwrap())
    }
}
