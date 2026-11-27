//! 配置读写：llama.cpp 路径等设置，存 config.json（项目根目录）。

use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct Config {
    /// 用户指定的 llama.cpp bin 目录（空 = 用脚本默认值）
    pub llama_path: String,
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
                let llama_path = v
                    .get("llama_path")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                return Config { llama_path };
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
        });
        std::fs::write(&path, serde_json::to_string_pretty(&json).unwrap())
    }
}
