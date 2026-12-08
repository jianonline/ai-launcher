//! 模型库：直接管理的 llama 模型（不依赖脚本）。
//! 存 models.json（项目根目录），模型文件本身不移动，只记录路径。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// ---- 字段级宽松反序列化 helper（旧版 models.json 兼容）----
// 旧文件里字符串参数可能被写成数字（如 "port": 8092、"ctx": 4096），
// 旧版 from_json/get 对此逐字段回落；下面 helper 保持同一语义，
// 保证旧 models.json 不会因单个字段类型变化整份解析失败。

/// 字符串字段：String 取原值、Number 转 to_string、其余回落 ""。
fn string_or_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
}

/// bool 字段：非 bool 回落 false（旧 as_bool().unwrap_or(false) 语义）。
fn bool_or_false<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_bool().unwrap_or(false))
}

/// u64 字段：兼容整数与数字字符串，其余回落 0。
fn u64_or_zero<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Number(n) => n.as_u64().unwrap_or(0),
        serde_json::Value::String(s) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    })
}

/// 字符串数组字段：非数组回落空，自动去除空白项。
fn string_vec_or_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default())
}

/// params/tuned：对象则逐字段宽松解析，非对象整体回落默认（旧 from_json 遇 None/非对象 的语义）。
fn params_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ModelParams, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

/// 一个 llama 模型的完整信息。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlamaModel {
    #[serde(deserialize_with = "string_or_number")]
    pub name: String,
    /// 模型 .gguf 文件路径
    #[serde(deserialize_with = "string_or_number")]
    pub path: String,
    /// 视觉 mmproj .gguf / .strata（可选）
    #[serde(deserialize_with = "string_or_number")]
    pub mmproj: String,
    /// 端口
    #[serde(deserialize_with = "string_or_number")]
    pub port: String,
    /// 调优后的参数（当前生效值）
    #[serde(deserialize_with = "params_or_default")]
    pub params: ModelParams,
    /// 自动调优算出来的原始值：用来对比「你改过没有」，改过就在界面上标黄
    #[serde(deserialize_with = "params_or_default")]
    pub tuned: ModelParams,
    /// 备注（详情页可编辑）
    #[serde(deserialize_with = "string_or_number")]
    pub note: String,
    /// 引擎选择：auto / llama / strata（auto = 按 gguf 架构自动判断）
    #[serde(deserialize_with = "string_or_number")]
    pub engine: String,
    /// 导入时从 gguf 头读到的 general.architecture（判定引擎用，缓存下来免得每次读文件）
    #[serde(deserialize_with = "string_or_number")]
    pub arch: String,
    /// 是否星标置顶（侧边栏与模型库优先排前）
    #[serde(deserialize_with = "bool_or_false")]
    pub pinned: bool,
    /// 最近一次启动时间戳（Unix 秒，用于按「最近使用」排序）
    #[serde(deserialize_with = "u64_or_zero")]
    pub last_used: u64,
    /// 缓存的模型文件大小（字节，用于展示体积与按大小排序）
    #[serde(deserialize_with = "u64_or_zero")]
    pub file_size: u64,
    /// 用户自定义分组标签（如「主力」「翻译」「工作」）
    #[serde(deserialize_with = "string_vec_or_empty")]
    pub tags: Vec<String>,
}

/// llama.cpp 与 Strata 启动参数。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelParams {
    #[serde(deserialize_with = "string_or_number")]
    pub ctx: String, // --ctx-size / --context
    #[serde(deserialize_with = "string_or_number")]
    pub ngl: String, // -ngl
    #[serde(deserialize_with = "string_or_number")]
    pub fa: String, // -fa auto/on/off
    #[serde(deserialize_with = "string_or_number")]
    pub threads: String, // -t
    #[serde(deserialize_with = "string_or_number")]
    pub batch: String, // -b
    #[serde(deserialize_with = "string_or_number")]
    pub parallel: String, // -np / --parallel (Strata 最高 64)
    /// 用户自己追加的其它引擎参数（原样拼到命令行最后）
    #[serde(deserialize_with = "string_or_number")]
    pub extra: String,
    /// KV 缓存类型：llama.cpp (-ctk/-ctv: f16/q8_0/q4_0)；Strata (--kv: int8/q4_0/k8v4/fp8/k8v8/fp16)；空=引擎默认
    #[serde(deserialize_with = "string_or_number")]
    pub kv: String,
    /// llama.cpp 专用：伴随分片 / Qwen4 N-gram 权重 (--shard)
    #[serde(deserialize_with = "string_or_number")]
    pub shard: String,
    /// llama.cpp 专用：投机解码类型（如 draft-mtp / ngram-simple / ngram-map-k / ngram-mod / none）(--spec-type)
    #[serde(deserialize_with = "string_or_number")]
    pub spec_type: String,
    /// llama.cpp 专用：投机解码最大草稿步数（如 3 / 4 / 8）(--spec-draft-n-max)
    #[serde(deserialize_with = "string_or_number")]
    pub spec_draft_n_max: String,
    /// llama.cpp 专用：物理批大小 (-ub / --ubatch-size)
    #[serde(deserialize_with = "string_or_number")]
    pub ubatch: String,
    /// llama.cpp 专用：MoE 专家卸载到 CPU 的层数 (--n-cpu-moe)
    #[serde(deserialize_with = "string_or_number")]
    pub n_cpu_moe: String,
    /// llama.cpp 专用：显存自适应 ""(默认) / on / off (--fit)
    #[serde(deserialize_with = "string_or_number")]
    pub fit: String,
    /// llama.cpp 专用：思考开关 ""(默认) / on / off (--reasoning)
    #[serde(deserialize_with = "string_or_number")]
    pub reasoning: String,
    /// llama.cpp 专用：Prompt KV 内存缓存上限 MiB (--cache-ram)
    #[serde(deserialize_with = "string_or_number")]
    pub cache_ram: String,
    /// llama.cpp 专用：多卡切分模式 ""(默认) / none / layer / row / tensor (--split-mode)
    #[serde(deserialize_with = "string_or_number")]
    pub split_mode: String,
    /// llama.cpp 专用：主卡序号 (--main-gpu)
    #[serde(deserialize_with = "string_or_number")]
    pub main_gpu: String,
    /// llama.cpp 专用：服务访问 API Key (--api-key)
    #[serde(deserialize_with = "string_or_number")]
    pub api_key: String,
    /// llama.cpp 专用：启用 GGUF 内置 Jinja 聊天模板 (--jinja)
    #[serde(deserialize_with = "bool_or_false")]
    pub jinja: bool,
    /// llama.cpp 专用：禁用 mmap 一次性读入内存 (--no-mmap)
    #[serde(deserialize_with = "bool_or_false")]
    pub no_mmap: bool,
    /// llama.cpp 专用：锁定模型权重在物理内存防换出 (--mlock)
    #[serde(deserialize_with = "bool_or_false")]
    pub mlock: bool,
    /// llama.cpp 专用：跳过启动预热加快冷启动 (--no-warmup)
    #[serde(deserialize_with = "bool_or_false")]
    pub no_warmup: bool,
    /// llama.cpp 专用：思考输出格式 ""(默认) / auto / deepseek / deepseek-legacy / none (--reasoning-format)
    #[serde(deserialize_with = "string_or_number")]
    pub reasoning_format: String,
    /// llama.cpp 专用：思考 Token 预算 (-1 不限 / 0 立即结束 / N>0 上限) (--reasoning-budget)
    #[serde(deserialize_with = "string_or_number")]
    pub reasoning_budget: String,
    /// llama.cpp 专用：思考强度 ""(默认) / minimal / low / medium / high / xhigh / max (--reasoning-effort)
    #[serde(deserialize_with = "string_or_number")]
    pub reasoning_effort: String,
    /// llama.cpp 专用：统一共享 KV 池 ""(默认) / on (--kv-unified) / off (--no-kv-unified)
    #[serde(deserialize_with = "string_or_number")]
    pub kv_unified: String,
    /// llama.cpp 专用：--fit 每卡目标预留显存 MiB (--fit-target)
    #[serde(deserialize_with = "string_or_number")]
    pub fit_target: String,
    /// llama.cpp 专用：--fit 允许缩减到的最小上下文 (--fit-ctx)
    #[serde(deserialize_with = "string_or_number")]
    pub fit_ctx: String,
    /// llama.cpp 专用：KV 缓存位移复用最小块大小 (--cache-reuse)
    #[serde(deserialize_with = "string_or_number")]
    pub cache_reuse: String,
    /// llama.cpp 专用：超长生成上下文滚动 ""(默认) / on (--context-shift) / off (--no-context-shift)
    #[serde(deserialize_with = "string_or_number")]
    pub context_shift: String,
    /// Strata 专用：启动时是否附带调参 skip / quick / thorough
    #[serde(deserialize_with = "string_or_number")]
    pub tune: String,
    /// Strata 专用：视觉模式 ""(默认) / on / gpu / cpu / off
    #[serde(deserialize_with = "string_or_number")]
    pub vision: String,
    /// Strata 专用：草稿策略 ""(默认) / auto / mtp / dflash2 / dfly / off
    #[serde(deserialize_with = "string_or_number")]
    pub drafting: String,
    /// Strata 专用：Inkling-2-Mini DFlash 2 强制开关 ""(默认) / on / off
    #[serde(deserialize_with = "string_or_number")]
    pub draft: String,
    /// Strata 专用：草稿词表 ""(默认) / cjk / en / cyrillic / fr / latin / arabic
    #[serde(deserialize_with = "string_or_number")]
    pub draft_vocab: String,
    /// Strata 专用：MTP 层开关 ""(默认) / on / off
    #[serde(deserialize_with = "string_or_number")]
    pub mtp: String,
    /// Strata 专用：多卡层切分引擎 ""(默认) / auto / on / off
    #[serde(deserialize_with = "string_or_number")]
    pub split_engine: String,
    /// Strata 专用：指定使用的 GPU 编号，如 0 或 0,1 (--gpu)
    #[serde(deserialize_with = "string_or_number")]
    pub gpu: String,
    /// Strata 专用：空闲自动卸载分钟数，如 30 / 60 (--set idle-unload=N)
    #[serde(deserialize_with = "string_or_number")]
    pub idle_unload: String,
    /// Strata 专用：流式 KV 常驻显存 token 数，如 32768 (--set kv-resident=N)
    #[serde(deserialize_with = "string_or_number")]
    pub kv_resident: String,
    /// Strata 专用：显式无鉴权启动 (--no-api-key)
    #[serde(deserialize_with = "bool_or_false")]
    pub no_api_key: bool,
    /// Strata 专用：按需延迟加载权重 (--set lazy-load=1 / lazy_load)
    #[serde(deserialize_with = "bool_or_false")]
    pub lazy_load: bool,
    /// Strata 专用：Inkling 专家剪枝加速 ""(关闭) / turbo / turbo-max
    #[serde(deserialize_with = "string_or_number")]
    pub turbo: String,
    /// Strata 专用：Inkling R9700 快速核 (--fast-kernels)
    #[serde(deserialize_with = "bool_or_false")]
    pub fast_kernels: bool,
    /// Strata 专用：Qwen 确定性输出 (--deterministic)
    #[serde(deserialize_with = "bool_or_false")]
    pub deterministic: bool,
    /// Strata 专用：启动时一次性映射全部 KV 显存 (--set STRATA_INK_KV_PREALLOC=1)
    #[serde(deserialize_with = "bool_or_false")]
    pub kv_prealloc: bool,
    /// Strata 专用：KV 内存卸载策略 ""(默认) / auto / on / off (--set kv-offload=...)
    #[serde(deserialize_with = "string_or_number")]
    pub kv_offload: String,
    /// Strata 专用：自动调参允许尝试轻微改变措辞的加速项 (--tune-allow-small)
    #[serde(deserialize_with = "bool_or_false")]
    pub tune_allow_small: bool,
    /// Strata 专用：Qwen4 PLE 权重路径 (--ple-gguf)
    #[serde(deserialize_with = "string_or_number")]
    pub ple_gguf: String,
    /// Strata 专用：Qwen4 N-gram 权重路径 (--ngram)
    #[serde(deserialize_with = "string_or_number")]
    pub ngram: String,
}

/// 用户自定义调参预设（持久化在 models.json，可跨模型一键套用）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunePreset {
    #[serde(deserialize_with = "string_or_number")]
    pub name: String,
    /// 适用引擎："llama" 或 "strata"
    #[serde(deserialize_with = "string_or_number")]
    pub engine: String,
    #[serde(deserialize_with = "params_or_default")]
    pub params: ModelParams,
}

/// 模型库（多个 llama / Strata 模型及自定义调参预设）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelStore {
    #[serde(default)]
    pub models: Vec<LlamaModel>,
    #[serde(default)]
    pub presets: Vec<TunePreset>,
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
                // 顶层形状检查（与旧逻辑一致）：有 "models" 数组才交给 serde
                // 解析（元素内部由宽松 helper 逐字段回落），否则按损坏文件备份。
                let has_models_array = serde_json::from_str::<serde_json::Value>(clean)
                    .map(|v| v.get("models").and_then(|x| x.as_array()).is_some())
                    .unwrap_or(false);
                if has_models_array {
                    if let Ok(store) = serde_json::from_str::<ModelStore>(clean) {
                        return store;
                    }
                }
                if !clean.trim().is_empty() {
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
        let text = serde_json::to_string_pretty(self)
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

    /// 新增或更新自定义调参预设（按 engine + name 不区分大小写去重）。
    pub fn upsert_preset(&mut self, preset: TunePreset) {
        if let Some(existing) = self.presets.iter_mut().find(|p| {
            p.engine.eq_ignore_ascii_case(&preset.engine)
                && p.name.eq_ignore_ascii_case(&preset.name)
        }) {
            *existing = preset;
        } else {
            self.presets.push(preset);
        }
    }

    /// 删除指定引擎下的自定义预设（返回是否实际删除）。
    pub fn remove_preset(&mut self, engine: &str, name: &str) -> bool {
        let before = self.presets.len();
        self.presets.retain(|p| {
            !(p.engine.eq_ignore_ascii_case(engine) && p.name.eq_ignore_ascii_case(name))
        });
        self.presets.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ModelParams 全部 49 个 JSON key（含 shard / ple_gguf / ngram）。
    const PARAM_KEYS: [&str; 51] = [
        "ctx",
        "ngl",
        "fa",
        "threads",
        "batch",
        "parallel",
        "extra",
        "kv",
        "shard",
        "spec_type",
        "spec_draft_n_max",
        "ubatch",
        "n_cpu_moe",
        "fit",
        "reasoning",
        "cache_ram",
        "split_mode",
        "main_gpu",
        "api_key",
        "jinja",
        "no_mmap",
        "mlock",
        "no_warmup",
        "reasoning_format",
        "reasoning_budget",
        "reasoning_effort",
        "kv_unified",
        "fit_target",
        "fit_ctx",
        "cache_reuse",
        "context_shift",
        "tune",
        "vision",
        "drafting",
        "draft",
        "draft_vocab",
        "mtp",
        "split_engine",
        "gpu",
        "idle_unload",
        "kv_resident",
        "no_api_key",
        "lazy_load",
        "turbo",
        "fast_kernels",
        "deterministic",
        "kv_prealloc",
        "kv_offload",
        "tune_allow_small",
        "ple_gguf",
        "ngram",
    ];

    #[test]
    fn test_param_keys_unchanged() {
        let v = serde_json::to_value(ModelParams::default()).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected = PARAM_KEYS.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected, "params 的 JSON key 必须与旧版完全一致");

        let m = serde_json::to_value(LlamaModel::default()).unwrap();
        for key in [
            "name",
            "path",
            "mmproj",
            "port",
            "params",
            "tuned",
            "note",
            "engine",
            "arch",
            "pinned",
            "last_used",
            "file_size",
            "tags",
        ] {
            assert!(m.get(key).is_some(), "LlamaModel 缺少 key: {}", key);
        }
        assert_eq!(m.as_object().unwrap().len(), 13);
    }

    #[test]
    fn test_old_json_with_numbers_still_parses() {
        // 旧 models.json：字符串字段可能是数字，params/tuned 也可能不是对象，且不含新字段
        let src = r#"{"models":[
            {"name":"demo","path":123,"port":8092,
             "params":{"ctx":4096,"ngl":99,"jinja":"yes","extra":"--verbose"},
             "tuned":"oops"}
        ]}"#;
        let store: ModelStore = serde_json::from_str(src).unwrap();
        let m = &store.models[0];
        assert_eq!(m.path, "123");
        assert_eq!(m.port, "8092");
        assert_eq!(m.params.ctx, "4096");
        assert_eq!(m.params.ngl, "99");
        assert!(!m.params.jinja, "bool 字段非 bool 回落 false");
        assert_eq!(m.params.extra, "--verbose");
        assert_eq!(m.tuned, ModelParams::default(), "非对象 params/tuned 回落默认");
        assert!(!m.pinned);
        assert_eq!(m.last_used, 0);
        assert_eq!(m.file_size, 0);
        assert!(m.tags.is_empty());
    }

    #[test]
    fn test_roundtrip_preserves_values() {
        let mut store = ModelStore::default();
        let mut m = LlamaModel {
            name: "demo".into(),
            path: "D:/models/demo.gguf".into(),
            port: "8092".into(),
            ..Default::default()
        };
        m.params.ctx = "4096".into();
        m.params.jinja = true;
        m.tuned.ngl = "99".into();
        store.upsert(m);
        let text = serde_json::to_string_pretty(&store).unwrap();
        let back: ModelStore = serde_json::from_str(&text).unwrap();
        assert_eq!(back, store);
    }

    #[test]
    fn test_custom_presets_crud_and_backwards_compat() {
        let legacy_json = r#"{"models":[]}"#;
        let mut store: ModelStore = serde_json::from_str(legacy_json).unwrap();
        assert!(store.presets.is_empty());

        let p1 = ModelParams {
            ctx: "131072".into(),
            spec_type: "draft-mtp".into(),
            ..Default::default()
        };
        store.upsert_preset(TunePreset {
            name: "Qwen4-128K".into(),
            engine: "llama".into(),
            params: p1.clone(),
        });
        assert_eq!(store.presets.len(), 1);
        assert_eq!(store.presets[0].params.spec_type, "draft-mtp");

        let mut p2 = p1;
        p2.spec_draft_n_max = "3".into();
        store.upsert_preset(TunePreset {
            name: "qwen4-128k".into(),
            engine: "llama".into(),
            params: p2,
        });
        assert_eq!(store.presets.len(), 1, "同名不区分大小写应覆盖而非重复");
        assert_eq!(store.presets[0].params.spec_draft_n_max, "3");

        assert!(store.remove_preset("llama", "Qwen4-128K"));
        assert!(store.presets.is_empty());
    }
}
