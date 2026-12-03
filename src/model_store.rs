//! 模型库：直接管理的 llama 模型（不依赖脚本）。
//! 存 models.json（项目根目录），模型文件本身不移动，只记录路径。

use std::path::PathBuf;

/// 一个 llama 模型的完整信息。
#[derive(Clone, Debug, Default)]
pub struct LlamaModel {
    pub name: String,
    /// 模型 .gguf 文件路径
    pub path: String,
    /// 视觉 mmproj .gguf（可选）
    pub mmproj: String,
    /// 端口
    pub port: String,
    /// 调优后的参数（当前生效值）
    pub params: ModelParams,
    /// 自动调优算出来的原始值：用来对比「你改过没有」，改过就在界面上标黄
    pub tuned: ModelParams,
    /// 备注（详情页可编辑）
    pub note: String,
    /// 引擎选择：auto / llama / strata（auto = 按 gguf 架构自动判断）
    pub engine: String,
    /// 导入时从 gguf 头读到的 general.architecture（判定引擎用，缓存下来免得每次读文件）
    pub arch: String,
}

/// llama.cpp 启动参数。
#[derive(Clone, Debug, Default)]
pub struct ModelParams {
    pub ctx: String,      // --ctx-size
    pub ngl: String,      // -ngl
    pub fa: String,       // -fa on/off
    pub threads: String,  // -t
    pub batch: String,    // -b
    pub parallel: String, // -np
    /// 用户自己追加的其它 llama-server 参数（原样拼到命令行最后）
    pub extra: String,
    /// Strata 专用：KV 缓存类型 int8 / q4_0 / k8v4 / fp16
    pub kv: String,
    /// Strata 专用：启动时是否附带调参 skip / quick / thorough
    pub tune: String,
}

/// 模型库（多个 llama 模型）。
#[derive(Clone, Debug, Default)]
pub struct ModelStore {
    pub models: Vec<LlamaModel>,
}

impl ModelStore {
    pub fn store_path() -> PathBuf {
        let dir = crate::script::scripts_dir();
        dir.parent()
            .map(|p| p.join("models.json"))
            .unwrap_or_else(|| PathBuf::from("models.json"))
    }

    pub fn load() -> Self {
        let path = Self::store_path();
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&content) {
                let mut store = ModelStore::default();
                if let Some(arr) = v.get("models").and_then(|x| x.as_array()) {
                    for item in arr {
                        let get = |k: &str| -> String {
                            item.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
                        };
                        let pget = |k: &str| -> String {
                            item.get("params")
                                .and_then(|p| p.get(k))
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_string()
                        };
                        let tget = |k: &str| -> String {
                            item.get("tuned")
                                .and_then(|p| p.get(k))
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_string()
                        };
                        store.models.push(LlamaModel {
                            name: get("name"),
                            path: get("path"),
                            mmproj: get("mmproj"),
                            port: get("port"),
                            note: get("note"),
                            engine: get("engine"),
                            arch: get("arch"),
                            params: ModelParams {
                                ctx: pget("ctx"),
                                ngl: pget("ngl"),
                                fa: pget("fa"),
                                threads: pget("threads"),
                                batch: pget("batch"),
                                parallel: pget("parallel"),
                                extra: pget("extra"),
                                kv: pget("kv"),
                                tune: pget("tune"),
                            },
                            tuned: ModelParams {
                                ctx: tget("ctx"),
                                ngl: tget("ngl"),
                                fa: tget("fa"),
                                threads: tget("threads"),
                                batch: tget("batch"),
                                parallel: tget("parallel"),
                                extra: tget("extra"),
                                kv: tget("kv"),
                                tune: tget("tune"),
                            },
                        });
                    }
                }
                return store;
            } else if !content.trim().is_empty() {
                crate::config::backup_corrupt_file(&path);
            }
        }
        ModelStore::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::store_path();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let models: Vec<serde_json::Value> = self
            .models
            .iter()
            .map(|m| {
                serde_json::json!({
                    "name": m.name,
                    "path": m.path,
                    "mmproj": m.mmproj,
                    "port": m.port,
                    "engine": m.engine,
                    "arch": m.arch,
                    "params": {
                        "ctx": m.params.ctx,
                        "ngl": m.params.ngl,
                        "fa": m.params.fa,
                        "threads": m.params.threads,
                        "batch": m.params.batch,
                        "parallel": m.params.parallel,
                        "extra": m.params.extra,
                        "kv": m.params.kv,
                        "tune": m.params.tune,
                    },
                    "tuned": {
                        "ctx": m.tuned.ctx,
                        "ngl": m.tuned.ngl,
                        "fa": m.tuned.fa,
                        "threads": m.tuned.threads,
                        "batch": m.tuned.batch,
                        "parallel": m.tuned.parallel,
                        "extra": m.tuned.extra,
                        "kv": m.tuned.kv,
                        "tune": m.tuned.tune,
                    },
                    "note": m.note,
                })
            })
            .collect();
        let json = serde_json::json!({ "models": models });
        let text = serde_json::to_string_pretty(&json)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        crate::config::atomic_write(&path, text.as_bytes())
    }

    /// 添加或更新一个模型（按 name 去重）。
    pub fn upsert(&mut self, model: LlamaModel) {
        if let Some(existing) = self.models.iter_mut().find(|m| m.name == model.name) {
            *existing = model;
        } else {
            self.models.push(model);
        }
    }

    /// 删除一个模型（按 name）。
    pub fn remove(&mut self, name: &str) {
        self.models.retain(|m| m.name != name);
    }

    /// 重命名模型（name 是主键，重名则不生效）。
    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        let new = new.trim();
        if old.is_empty() || new.is_empty() || old == new {
            return false;
        }
        if self.models.iter().any(|m| m.name == new) {
            return false;
        }
        if let Some(m) = self.models.iter_mut().find(|m| m.name == old) {
            m.name = new.to_string();
            true
        } else {
            false
        }
    }
}
