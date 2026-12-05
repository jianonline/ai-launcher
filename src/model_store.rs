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

/// llama.cpp 与 Strata 启动参数。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelParams {
    pub ctx: String,      // --ctx-size / --context
    pub ngl: String,      // -ngl
    pub fa: String,       // -fa auto/on/off
    pub threads: String,  // -t
    pub batch: String,    // -b
    pub parallel: String, // -np / --parallel (Strata 最高 64)
    /// 用户自己追加的其它引擎参数（原样拼到命令行最后）
    pub extra: String,
    /// KV 缓存类型：llama.cpp (-ctk/-ctv: f16/q8_0/q4_0)；Strata (--kv: int8/q4_0/k8v4/fp8/k8v8/fp16)；空=引擎默认
    pub kv: String,
    /// llama.cpp 专用：物理批大小 (-ub / --ubatch-size)
    pub ubatch: String,
    /// llama.cpp 专用：MoE 专家卸载到 CPU 的层数 (--n-cpu-moe)
    pub n_cpu_moe: String,
    /// llama.cpp 专用：显存自适应 ""(默认) / on / off (--fit)
    pub fit: String,
    /// llama.cpp 专用：思考开关 ""(默认) / on / off (--reasoning)
    pub reasoning: String,
    /// llama.cpp 专用：Prompt KV 内存缓存上限 MiB (--cache-ram)
    pub cache_ram: String,
    /// llama.cpp 专用：多卡切分模式 ""(默认) / none / layer / row / tensor (--split-mode)
    pub split_mode: String,
    /// llama.cpp 专用：主卡序号 (--main-gpu)
    pub main_gpu: String,
    /// llama.cpp 专用：服务访问 API Key (--api-key)
    pub api_key: String,
    /// llama.cpp 专用：启用 GGUF 内置 Jinja 聊天模板 (--jinja)
    pub jinja: bool,
    /// llama.cpp 专用：禁用 mmap 一次性读入内存 (--no-mmap)
    pub no_mmap: bool,
    /// llama.cpp 专用：锁定模型权重在物理内存防换出 (--mlock)
    pub mlock: bool,
    /// llama.cpp 专用：跳过启动预热加快冷启动 (--no-warmup)
    pub no_warmup: bool,
    /// Strata 专用：启动时是否附带调参 skip / quick / thorough
    pub tune: String,
    /// Strata 专用：视觉模式 ""(默认) / on / gpu / cpu / off
    pub vision: String,
    /// Strata 专用：草稿策略 ""(默认) / auto / mtp / dflash2 / dfly / off
    pub drafting: String,
    /// Strata 专用：Inkling-2-Mini DFlash 2 强制开关 ""(默认) / on / off
    pub draft: String,
    /// Strata 专用：草稿词表 ""(默认) / cjk / en / cyrillic / fr / latin / arabic
    pub draft_vocab: String,
    /// Strata 专用：MTP 层开关 ""(默认) / on / off
    pub mtp: String,
    /// Strata 专用：多卡层切分引擎 ""(默认) / auto / on / off
    pub split_engine: String,
    /// Strata 专用：Inkling 专家剪枝加速 ""(关闭) / turbo / turbo-max
    pub turbo: String,
    /// Strata 专用：Inkling R9700 快速核 (--fast-kernels)
    pub fast_kernels: bool,
    /// Strata 专用：Qwen 确定性输出 (--deterministic)
    pub deterministic: bool,
    /// Strata 专用：启动时一次性映射全部 KV 显存 (--set STRATA_INK_KV_PREALLOC=1)
    pub kv_prealloc: bool,
    /// Strata 专用：KV 内存卸载策略 ""(默认) / auto / on / off (--set kv-offload=...)
    pub kv_offload: String,
    /// Strata 专用：自动调参允许尝试轻微改变措辞的加速项 (--tune-allow-small)
    pub tune_allow_small: bool,
}

impl ModelParams {
    fn from_json(obj: Option<&serde_json::Value>) -> Self {
        let s = |k: &str| -> String {
            match obj.and_then(|p| p.get(k)) {
                Some(serde_json::Value::String(v)) => v.clone(),
                Some(serde_json::Value::Number(n)) => n.to_string(),
                _ => String::new(),
            }
        };
        let b = |k: &str| -> bool {
            obj.and_then(|p| p.get(k))
                .and_then(|x| x.as_bool())
                .unwrap_or(false)
        };
        Self {
            ctx: s("ctx"),
            ngl: s("ngl"),
            fa: s("fa"),
            threads: s("threads"),
            batch: s("batch"),
            parallel: s("parallel"),
            extra: s("extra"),
            kv: s("kv"),
            ubatch: s("ubatch"),
            n_cpu_moe: s("n_cpu_moe"),
            fit: s("fit"),
            reasoning: s("reasoning"),
            cache_ram: s("cache_ram"),
            split_mode: s("split_mode"),
            main_gpu: s("main_gpu"),
            api_key: s("api_key"),
            jinja: b("jinja"),
            no_mmap: b("no_mmap"),
            mlock: b("mlock"),
            no_warmup: b("no_warmup"),
            tune: s("tune"),
            vision: s("vision"),
            drafting: s("drafting"),
            draft: s("draft"),
            draft_vocab: s("draft_vocab"),
            mtp: s("mtp"),
            split_engine: s("split_engine"),
            turbo: s("turbo"),
            fast_kernels: b("fast_kernels"),
            deterministic: b("deterministic"),
            kv_prealloc: b("kv_prealloc"),
            kv_offload: s("kv_offload"),
            tune_allow_small: b("tune_allow_small"),
        }
    }

    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "ctx": self.ctx,
            "ngl": self.ngl,
            "fa": self.fa,
            "threads": self.threads,
            "batch": self.batch,
            "parallel": self.parallel,
            "extra": self.extra,
            "kv": self.kv,
            "ubatch": self.ubatch,
            "n_cpu_moe": self.n_cpu_moe,
            "fit": self.fit,
            "reasoning": self.reasoning,
            "cache_ram": self.cache_ram,
            "split_mode": self.split_mode,
            "main_gpu": self.main_gpu,
            "api_key": self.api_key,
            "jinja": self.jinja,
            "no_mmap": self.no_mmap,
            "mlock": self.mlock,
            "no_warmup": self.no_warmup,
            "tune": self.tune,
            "vision": self.vision,
            "drafting": self.drafting,
            "draft": self.draft,
            "draft_vocab": self.draft_vocab,
            "mtp": self.mtp,
            "split_engine": self.split_engine,
            "turbo": self.turbo,
            "fast_kernels": self.fast_kernels,
            "deterministic": self.deterministic,
            "kv_prealloc": self.kv_prealloc,
            "kv_offload": self.kv_offload,
            "tune_allow_small": self.tune_allow_small,
        })
    }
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
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                let clean = content.trim_start_matches('\u{FEFF}');
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(clean) {
                    if let Some(arr) = v.get("models").and_then(|x| x.as_array()) {
                        let mut store = ModelStore::default();
                        for item in arr {
                            let get = |k: &str| -> String {
                                match item.get(k) {
                                    Some(serde_json::Value::String(v)) => v.clone(),
                                    Some(serde_json::Value::Number(n)) => n.to_string(),
                                    _ => String::new(),
                                }
                            };
                            store.models.push(LlamaModel {
                                name: get("name"),
                                path: get("path"),
                                mmproj: get("mmproj"),
                                port: get("port"),
                                note: get("note"),
                                engine: get("engine"),
                                arch: get("arch"),
                                params: ModelParams::from_json(item.get("params")),
                                tuned: ModelParams::from_json(item.get("tuned")),
                            });
                        }
                        return store;
                    } else if !clean.trim().is_empty() {
                        crate::config::backup_corrupt_file(&path);
                    }
                } else if !clean.trim().is_empty() {
                    crate::config::backup_corrupt_file(&path);
                }
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                crate::config::backup_corrupt_file(&path);
            }
            Err(_) => {}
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
                    "params": m.params.to_json(),
                    "tuned": m.tuned.to_json(),
                    "note": m.note,
                })
            })
            .collect();
        let json = serde_json::json!({ "models": models });
        let text = serde_json::to_string_pretty(&json)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        crate::config::atomic_write(&path, text.as_bytes())
    }

    /// 添加或更新一个模型（按 name 忽略 ASCII 大小写去重，避免 Windows/macOS 大小写不敏感路径冲突）。
    pub fn upsert(&mut self, model: LlamaModel) {
        if let Some(existing) = self
            .models
            .iter_mut()
            .find(|m| m.name.eq_ignore_ascii_case(&model.name))
        {
            *existing = model;
        } else {
            self.models.push(model);
        }
    }

    /// 删除一个模型（按 name）。
    pub fn remove(&mut self, name: &str) {
        self.models.retain(|m| !m.name.eq_ignore_ascii_case(name));
    }

    /// 重命名模型（name 是主键，重名则不生效；允许仅调整自身大小写）。
    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        let new = new.trim();
        if old.is_empty() || new.is_empty() || old == new {
            return false;
        }
        if !old.eq_ignore_ascii_case(new)
            && self.models.iter().any(|m| m.name.eq_ignore_ascii_case(new))
        {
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
