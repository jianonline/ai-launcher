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

/// f64 字段：兼容浮点数、整数与数字字符串，非有限值、负数或其它类型回落 0.0。
fn f64_or_zero<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = match serde_json::Value::deserialize(d)? {
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0),
        serde_json::Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    };
    Ok(if v.is_finite() && v >= 0.0 { v } else { 0.0 })
}

/// bench：对象则逐字段宽松解析，null 或非对象回落 None（防单个字段异常导致整份 models.json 被判损坏）。
fn bench_or_none<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<EngineBench>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    Ok(serde_json::from_value(v).ok())
}

/// profile：对象则逐字段宽松解析，null 或非对象回落 None（防手改或损坏单个参数舱导致整份 models.json 被判损坏）。
fn profile_or_none<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<EngineProfile>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    if !v.is_object() {
        return Ok(None);
    }
    Ok(serde_json::from_value(v).ok())
}

/// shard_overrides：解析 `{"2": "path", ...}` 为 `BTreeMap<u32, String>`，非对象、非法序号(<=1)或空路径自动跳过。
fn shard_overrides_or_default<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<std::collections::BTreeMap<u32, String>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let mut out = std::collections::BTreeMap::new();
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            let Ok(idx) = k.trim().parse::<u32>() else {
                continue;
            };
            if idx <= 1 {
                continue;
            }
            if let Some(s) = val.as_str() {
                let t = s.trim();
                if !t.is_empty() {
                    out.insert(idx, t.to_string());
                }
            }
        }
    }
    Ok(out)
}

/// 单引擎最近一次测速记录（用于模型详情页对比 llama.cpp 与 Strata 的实际吞吐）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineBench {
    #[serde(deserialize_with = "f64_or_zero")]
    pub pp_tps: f64,
    #[serde(deserialize_with = "f64_or_zero")]
    pub tg_tps: f64,
    /// 首字延迟（毫秒），0 表示未记录
    #[serde(default, skip_serializing_if = "is_zero_u64", deserialize_with = "u64_or_zero")]
    pub ttft_ms: u64,
    /// 测速期间记录的峰值显存（GB），0.0 表示未记录
    #[serde(default, skip_serializing_if = "is_zero_f64", deserialize_with = "f64_or_zero")]
    pub peak_vram_gb: f64,
    #[serde(default, skip_serializing_if = "String::is_empty", deserialize_with = "string_or_number")]
    pub ctx: String,
    #[serde(default, deserialize_with = "u64_or_zero")]
    pub measured_at: u64,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_zero_f64(v: &f64) -> bool {
    *v <= 0.0
}

/// 单引擎（llama.cpp / Strata）独立的端口、参数与最近测速快照。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineProfile {
    #[serde(default, skip_serializing_if = "String::is_empty", deserialize_with = "string_or_number")]
    pub port: String,
    #[serde(default, deserialize_with = "params_or_default")]
    pub params: ModelParams,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "bench_or_none")]
    pub bench: Option<EngineBench>,
}

/// 切换引擎时的状态变化。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineSwitchResult {
    /// 引擎设置与实际解析引擎均未变化
    Unchanged,
    /// 仅更新了 engine 标记（实际运行引擎未切换，无需切换参数舱）
    EngineTagOnly,
    /// 已切换到目标引擎并恢复了该引擎独立保存的参数舱
    Restored(&'static str),
    /// 首次切换到目标引擎：已智能迁移公共参数并补齐推荐参数
    Seeded(&'static str),
    /// `.strata` 专有格式模型不支持切换为 llama.cpp
    RejectedStrataOnly,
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
    /// llama.cpp 独立参数舱（切到 Strata 时冻结保存，切回时原样恢复）
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "profile_or_none")]
    pub llama_profile: Option<EngineProfile>,
    /// Strata 独立参数舱（切到 llama.cpp 时冻结保存，切回时原样恢复）
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "profile_or_none")]
    pub strata_profile: Option<EngineProfile>,
    /// 手动指定的分片路径映射（分片序号 2..=N -> 文件路径）；空时不序列化以保持旧版 JSON 兼容。
    #[serde(
        default,
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        deserialize_with = "shard_overrides_or_default"
    )]
    pub shard_overrides: std::collections::BTreeMap<u32, String>,
}

fn translate_kv_to_llama(kv: &str) -> String {
    match kv.trim().to_ascii_lowercase().as_str() {
        "int8" | "k8v8" | "q8_0" => "q8_0".to_string(),
        "fp16" | "f16" => "f16".to_string(),
        "fp8" | "f8_e4m3" => "f8_e4m3".to_string(),
        "bf16" => "bf16".to_string(),
        "q5_0" => "q5_0".to_string(),
        "q4_0" | "k4v4" | "int4" => "q4_0".to_string(),
        _ => String::new(),
    }
}

fn translate_kv_to_strata(kv: &str) -> String {
    match kv.trim().to_ascii_lowercase().as_str() {
        "q8_0" | "int8" | "k8v8" => "int8".to_string(),
        "f16" | "fp16" => "fp16".to_string(),
        "q4_0" | "k4v4" | "int4" => "q4_0".to_string(),
        "k8v4" => "k8v4".to_string(),
        "fp8" | "f8_e4m3" => "fp8".to_string(),
        "bf16" | "q5_0" | "q4_1" | "nvfp4" | "auto" => kv.trim().to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// 按 Strata shape 家族规范化 `reasoning_effort`（保留 Glimmer `medium`、DSV41 `none/medium/max`、NemoChonk `max`）。
pub(crate) fn normalize_effort_for_strata_shape(raw: &str, shape: &str) -> Option<String> {
    let low = raw.trim().to_ascii_lowercase();
    if low.is_empty() {
        return Some(String::new());
    }
    let mapped = match shape.trim().to_ascii_lowercase().as_str() {
        "glimmer" => match low.as_str() {
            "none" | "off" => "off",
            "minimal" | "low" => "low",
            "medium" => "medium",
            "high" => "high",
            "max" | "xhigh" => "xhigh",
            _ => return None,
        },
        "dsv41" => match low.as_str() {
            "none" | "off" => "none",
            "minimal" | "low" => "low",
            "medium" => "medium",
            "high" => "high",
            "max" | "xhigh" => "max",
            _ => return None,
        },
        "hy4" => match low.as_str() {
            "none" | "off" | "no_think" | "no-think" | "nothink" => "none",
            "minimal" | "low" => "low",
            "medium" | "high" => "high",
            "max" | "xhigh" => "max",
            _ => return None,
        },
        "nemochonk" => match low.as_str() {
            "none" | "off" => "",
            "minimal" | "low" => "low",
            "medium" | "high" => "high",
            "max" | "xhigh" => "max",
            _ => return None,
        },
        _ => match low.as_str() {
            "none" | "off" => "off",
            "minimal" | "low" => "low",
            "medium" | "high" => "high",
            "xhigh" | "max" => "xhigh",
            _ => return None,
        },
    };
    Some(mapped.to_string())
}

/// 返回 Strata 指定 shape 家族支持的 `effort` 档位 `(value, label)`。
pub(crate) fn strata_effort_choices(shape: &str) -> &'static [(&'static str, &'static str)] {
    match shape.trim().to_ascii_lowercase().as_str() {
        "glimmer" => &[
            ("", "引擎默认"),
            ("off", "off"),
            ("low", "low"),
            ("medium", "medium"),
            ("high", "high"),
            ("xhigh", "xhigh"),
        ],
        "dsv41" => &[
            ("", "引擎默认"),
            ("none", "none"),
            ("low", "low"),
            ("medium", "medium"),
            ("high", "high"),
            ("max", "max"),
        ],
        "hy4" => &[
            ("", "引擎默认"),
            ("none", "none"),
            ("low", "low"),
            ("high", "high"),
            ("max", "max"),
        ],
        "nemochonk" => &[
            ("", "引擎默认"),
            ("low", "low"),
            ("high", "high"),
            ("max", "max"),
        ],
        _ => &[
            ("", "引擎默认"),
            ("off", "off"),
            ("low", "low"),
            ("high", "high"),
            ("xhigh", "xhigh"),
        ],
    }
}

/// 返回 Strata 指定 shape 家族的 `effort` 提示文本 key。
pub(crate) fn strata_effort_tooltip(shape: &str) -> &'static str {
    match shape.trim().to_ascii_lowercase().as_str() {
        "glimmer" => "推理强度档位（Muse-Glimmer 支持 off / low / medium / high / xhigh）",
        "dsv41" => "推理强度档位（DeepSeek-V4.1-Flash 支持 none / low / medium / high / max）",
        "hy4" => "推理强度档位（Hy4.1-Flash 支持 none / low / high / max）",
        "nemochonk" => "推理强度档位（NemoChonk 支持 low / high / max；关闭思考请使用思考开关）",
        _ => "推理强度档位（主引擎 / Qwen4 支持 off / low / high / xhigh）",
    }
}

/// 将 llama.cpp 的 reasoning_effort 规范化为 Strata 主引擎/Qwen4 `strata launch --effort` 支持的值（off/low/high/xhigh）。
pub(crate) fn normalize_effort_for_strata(raw: &str) -> Option<String> {
    normalize_effort_for_strata_shape(raw, "")
}

#[allow(dead_code)]
pub(crate) fn normalize_strata_effort_str(raw: &str) -> String {
    normalize_effort_for_strata(raw).unwrap_or_default()
}

fn normalize_ctx_for_strata(raw: &str) -> String {
    let t = raw.trim();
    match t {
        "8192" => "8k".to_string(),
        "16384" => "16k".to_string(),
        "32768" => "32k".to_string(),
        "65536" => "64k".to_string(),
        "98304" => "96k".to_string(),
        "131072" => "128k".to_string(),
        "196608" => "192k".to_string(),
        "262144" => "256k".to_string(),
        "524288" => "512k".to_string(),
        _ => t.to_string(),
    }
}

/// 默认空 KV 时的显存估算类型：NemoChonk 默认 `bf16`，其余 Strata 引擎默认 `int8`。
pub(crate) fn strata_default_kv_tag(m: &LlamaModel) -> &'static str {
    if crate::script::identify_strata_model(m)
        .is_some_and(|si| si.shape == "nemochonk")
    {
        "bf16"
    } else {
        "int8"
    }
}

/// 判断 Strata 模型是否支持 `--kv-offload`（`.strata` 专属包及 Qwen4/NemoChonk/Glimmer/DSV41/Hy4/Ling32 均不支持）。
pub(crate) fn strata_supports_kv_offload(m: &LlamaModel) -> bool {
    if crate::script::is_strata_file(&m.path) {
        return false;
    }
    if let Some(si) = crate::script::identify_strata_model(m) {
        if matches!(
            si.shape.as_str(),
            "q4_lite" | "nemochonk" | "glimmer" | "dsv41" | "hy4" | "ling32"
        ) {
            return false;
        }
    }
    let arch = m.arch.trim().to_ascii_lowercase();
    let name = m.name.trim().to_ascii_lowercase();
    let path = m.path.trim().to_ascii_lowercase();
    let any_has = |k: &str| arch.contains(k) || name.contains(k) || path.contains(k);
    !(any_has("qwen4")
        || any_has("q4_lite")
        || any_has("q4-lite")
        || any_has("nemochonk")
        || any_has("nemo-chonk")
        || any_has("glimmer")
        || any_has("dsv41")
        || any_has("deepseek41")
        || any_has("deepseek-v4.1")
        || any_has("deepseek_v4_1")
        || any_has("hy4")
        || any_has("hy_v4_flash")
        || any_has("ling32")
        || any_has("ling-3.2")
        || any_has("ling_3.2"))
}

impl LlamaModel {
    fn sync_shared_params_to_other(
        active_is_strata: bool,
        is_strata_file: bool,
        shape: Option<&str>,
        prev: &ModelParams,
        curr: &ModelParams,
        other: &mut ModelParams,
    ) {
        if prev.ctx.trim() != curr.ctx.trim() {
            let t = curr.ctx.trim();
            if t.is_empty() {
                other.ctx.clear();
            } else if active_is_strata {
                other.ctx =
                    crate::script::ctx_label_tokens(t).unwrap_or_else(|| t.to_string());
            } else {
                other.ctx = normalize_ctx_for_strata(t);
            }
        }
        if prev.parallel.trim() != curr.parallel.trim() {
            other.parallel = curr.parallel.trim().to_string();
        }
        if prev.kv.trim() != curr.kv.trim() {
            if curr.kv.trim().is_empty() {
                other.kv.clear();
            } else if active_is_strata {
                other.kv = translate_kv_to_llama(&curr.kv);
                if !other.kv.is_empty()
                    && !matches!(other.kv.as_str(), "f32" | "f16" | "bf16")
                    && (other.fa.trim().is_empty() || other.fa.trim().eq_ignore_ascii_case("off"))
                {
                    other.fa = "on".to_string();
                }
            } else {
                other.kv = translate_kv_to_strata(&curr.kv);
            }
        }
        if !prev.vision.trim().eq_ignore_ascii_case(curr.vision.trim()) {
            let v = curr.vision.trim().to_ascii_lowercase();
            other.vision = if v == "off" {
                "off".to_string()
            } else if v == "cpu" {
                "cpu".to_string()
            } else if active_is_strata {
                String::new()
            } else if matches!(v.as_str(), "auto" | "on" | "gpu") {
                v
            } else {
                String::new()
            };
        }
        if !prev.reasoning.trim().eq_ignore_ascii_case(curr.reasoning.trim()) {
            let r = curr.reasoning.trim().to_ascii_lowercase();
            if matches!(r.as_str(), "" | "on" | "off" | "auto") {
                other.reasoning = r.clone();
                if active_is_strata && r == "on" && other.reasoning_format.trim().is_empty() {
                    other.reasoning_format = "deepseek".to_string();
                }
            }
        }
        if !prev
            .reasoning_effort
            .trim()
            .eq_ignore_ascii_case(curr.reasoning_effort.trim())
        {
            let e = curr.reasoning_effort.trim().to_ascii_lowercase();
            if active_is_strata {
                // llama.cpp --reasoning-effort 不接受 "off"/"none"/"no_think"，Strata 切关闭时清空 effort 防止启动报错
                if matches!(e.as_str(), "off" | "none" | "no_think" | "no-think" | "nothink") {
                    other.reasoning_effort.clear();
                } else if matches!(
                    e.as_str(),
                    "" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
                ) {
                    other.reasoning_effort = e;
                }
            } else if let Some(s) = shape {
                if let Some(norm) = normalize_effort_for_strata_shape(&e, s) {
                    other.reasoning_effort = norm;
                }
            } else {
                let u = crate::script::normalize_strata_effort_union(&e);
                if !u.is_empty() || e.is_empty() {
                    other.reasoning_effort = u;
                }
            }
        }
        if !is_strata_file {
            if active_is_strata {
                if prev.ngram.trim() != curr.ngram.trim() {
                    other.shard = curr.ngram.trim().to_string();
                }
            } else if prev.shard.trim() != curr.shard.trim() {
                other.ngram = curr.shard.trim().to_string();
            }
        }
        if prev.no_api_key != curr.no_api_key {
            other.no_api_key = curr.no_api_key;
            if curr.no_api_key {
                other.api_key.clear();
            } else if !curr.api_key.trim().is_empty() {
                other.api_key = curr.api_key.trim().to_string();
            }
        }
        if prev.api_key.trim() != curr.api_key.trim() {
            if curr.no_api_key {
                other.api_key.clear();
            } else {
                other.api_key = curr.api_key.trim().to_string();
                if !other.api_key.is_empty() {
                    other.no_api_key = false;
                }
            }
        }
    }

    fn is_unseeded_profile(p: &EngineProfile) -> bool {
        p.port.trim().is_empty() && p.params == ModelParams::default()
    }

    /// 把当前激活引擎的 `(port, params)` 同步快照到对应的独立参数舱，并将「本次修改过的相通参数」增量同步到另一引擎的参数舱。
    pub fn sync_active_profile(&mut self) {
        let is_strata = crate::script::resolve_engine(self) == "strata";
        let is_s_file = crate::script::is_strata_file(&self.path);
        let (prev_params, prev_bench) = if is_strata {
            self.strata_profile
                .as_ref()
                .map(|p| (Some(p.params.clone()), p.bench.clone()))
                .unwrap_or((None, None))
        } else {
            self.llama_profile
                .as_ref()
                .map(|p| (Some(p.params.clone()), p.bench.clone()))
                .unwrap_or((None, None))
        };
        let profile = EngineProfile {
            port: self.port.clone(),
            params: self.params.clone(),
            bench: prev_bench,
        };
        let shape = known_strata_shape(self);
        if is_strata {
            self.strata_profile = Some(profile);
            if let (Some(prev), Some(other)) = (prev_params.as_ref(), self.llama_profile.as_mut()) {
                if !Self::is_unseeded_profile(other) {
                    Self::sync_shared_params_to_other(
                        true,
                        is_s_file,
                        shape.as_deref(),
                        prev,
                        &self.params,
                        &mut other.params,
                    );
                }
            }
        } else {
            self.llama_profile = Some(profile);
            if let (Some(prev), Some(other)) = (prev_params.as_ref(), self.strata_profile.as_mut())
            {
                if !Self::is_unseeded_profile(other) {
                    Self::sync_shared_params_to_other(
                        false,
                        is_s_file,
                        shape.as_deref(),
                        prev,
                        &self.params,
                        &mut other.params,
                    );
                }
            }
        }
    }

    /// 记录指定引擎的实测 prefill / decode 速度（保留该引擎独立参数与端口）。
    pub fn record_engine_bench(&mut self, engine: &str, pp_tps: f64, tg_tps: f64) {
        self.record_engine_bench_full(engine, pp_tps, tg_tps, 0, 0.0);
    }

    pub fn record_engine_bench_full(
        &mut self,
        engine: &str,
        pp_tps: f64,
        tg_tps: f64,
        ttft_ms: u64,
        peak_vram_gb: f64,
    ) {
        if !tg_tps.is_finite() || tg_tps <= 0.0 {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let active_is_strata = crate::script::resolve_engine(self) == "strata";
        let target_is_strata = engine.eq_ignore_ascii_case("strata");
        let slot = if target_is_strata {
            &mut self.strata_profile
        } else {
            &mut self.llama_profile
        };
        let profile = slot.get_or_insert_with(|| {
            if active_is_strata == target_is_strata {
                EngineProfile {
                    port: self.port.clone(),
                    params: self.params.clone(),
                    bench: None,
                }
            } else {
                EngineProfile::default()
            }
        });
        let ctx_s = if active_is_strata == target_is_strata {
            self.params.ctx.trim().to_string()
        } else {
            profile.params.ctx.trim().to_string()
        };
        profile.bench = Some(EngineBench {
            pp_tps: if pp_tps.is_finite() && pp_tps > 0.0 {
                pp_tps
            } else {
                0.0
            },
            tg_tps,
            ttft_ms,
            peak_vram_gb: if peak_vram_gb.is_finite() && peak_vram_gb > 0.0 {
                peak_vram_gb
            } else {
                0.0
            },
            ctx: ctx_s,
            measured_at: now,
        });
    }

    /// 是否属于 Qwen4（或 Qwen3.5+ MTP 兼容架构，按 arch / name / path 匹配）。
    pub fn is_qwen4_like(&self) -> bool {
        self.arch.to_ascii_lowercase().contains("qwen4")
            || self.name.to_ascii_lowercase().contains("qwen4")
            || self.path.to_ascii_lowercase().contains("qwen4")
    }

    /// 生成用于自动回落到 llama.cpp 的启动副本（不修改模型库原条目）：
    /// 优先使用已初始化的 `llama_profile`，否则通过 `seed_llama_from_strata` 补齐 `-ngl 99` / `-fa on` / `batch` / `draft-mtp` 等必需项。
    pub(crate) fn prepare_llama_fallback_clone(&self) -> Self {
        let mut fb = self.clone();
        fb.engine = "llama".to_string();
        if let Some(saved) = self
            .llama_profile
            .as_ref()
            .filter(|p| !Self::is_unseeded_profile(p))
        {
            fb.params = saved.params.clone();
            if !saved.port.trim().is_empty() {
                fb.port = saved.port.clone();
            }
        } else {
            fb.params = self.seed_llama_from_strata(&self.params);
        }
        fb
    }

    pub(crate) fn seed_llama_from_strata(&self, old: &ModelParams) -> ModelParams {
        let mut np = ModelParams::default();
        let ctx_trimmed = old.ctx.trim();
        if !ctx_trimmed.is_empty() {
            np.ctx = crate::script::ctx_label_tokens(ctx_trimmed)
                .unwrap_or_else(|| ctx_trimmed.to_string());
        }
        // Strata 会自动分配显存与内核，而 llama.cpp 必须显式给足 -ngl / -fa / batch，否则会退回 CPU。
        np.ngl = "99".to_string();
        np.fa = "on".to_string();
        np.batch = "2048".to_string();
        np.ubatch = "256".to_string();
        np.jinja = true;
        if !old.parallel.trim().is_empty() {
            np.parallel = old.parallel.trim().to_string();
        }
        np.kv = translate_kv_to_llama(&old.kv);
        if !crate::script::is_strata_file(&self.path) && !old.ngram.trim().is_empty() {
            np.shard = old.ngram.trim().to_string();
        }
        let vis = old.vision.trim().to_ascii_lowercase();
        if vis == "off" {
            np.vision = "off".to_string();
        } else if vis == "cpu" {
            np.vision = "cpu".to_string();
        }
        let rea = old.reasoning.trim().to_ascii_lowercase();
        if matches!(rea.as_str(), "on" | "off" | "auto") {
            np.reasoning = rea.clone();
            if rea == "on" {
                np.reasoning_format = "deepseek".to_string();
            }
        }
        let eff = old.reasoning_effort.trim().to_ascii_lowercase();
        if matches!(eff.as_str(), "minimal" | "low" | "medium" | "high" | "xhigh" | "max") {
            np.reasoning_effort = eff;
        } else if (eff == "off" || eff == "none") && np.reasoning.trim().is_empty() {
            np.reasoning = "off".to_string();
        }
        if old.no_api_key {
            np.no_api_key = true;
        } else if !old.api_key.trim().is_empty() {
            np.api_key = old.api_key.trim().to_string();
        }
        if self.is_qwen4_like()
            && !old.drafting.trim().eq_ignore_ascii_case("off")
            && !old.mtp.trim().eq_ignore_ascii_case("off")
        {
            np.spec_type = "draft-mtp".to_string();
            np.spec_draft_n_max = "3".to_string();
        }
        np
    }

    fn seed_strata_from_llama(&mut self, old: &ModelParams) -> ModelParams {
        let mut np = ModelParams::default();
        if let Some(cfg_path) = crate::script::find_installed_strata_config_for_model(&self.path, "")
        {
            let _ = crate::script::apply_strata_config_to_model(
                &cfg_path,
                &mut np,
                &mut self.mmproj,
            );
        }
        if np.ctx.trim().is_empty() && !old.ctx.trim().is_empty() {
            np.ctx = normalize_ctx_for_strata(&old.ctx);
        }
        if np.parallel.trim().is_empty() && !old.parallel.trim().is_empty() {
            np.parallel = old.parallel.trim().to_string();
        }
        if np.kv.trim().is_empty() {
            np.kv = translate_kv_to_strata(&old.kv);
        }
        if np.ngram.trim().is_empty() && !old.shard.trim().is_empty() {
            np.ngram = old.shard.trim().to_string();
        }
        if np.vision.trim().is_empty() {
            let vis = old.vision.trim().to_ascii_lowercase();
            if vis == "off" || vis == "cpu" {
                np.vision = vis;
            }
        }
        if np.reasoning.trim().is_empty() {
            let rea = old.reasoning.trim().to_ascii_lowercase();
            if matches!(rea.as_str(), "on" | "off" | "auto") {
                np.reasoning = rea;
            }
        }
        if np.reasoning_effort.trim().is_empty() {
            let norm = match known_strata_shape(self) {
                Some(shape) => normalize_effort_for_strata_shape(&old.reasoning_effort, &shape),
                None => {
                    let u = crate::script::normalize_strata_effort_union(&old.reasoning_effort);
                    (!u.is_empty()).then_some(u)
                }
            };
            if let Some(val) = norm {
                if !val.is_empty() {
                    np.reasoning_effort = val;
                }
            }
        }
        if np.drafting.trim().is_empty() && old.spec_type.to_ascii_lowercase().contains("mtp") {
            np.drafting = "auto".to_string();
        }
        if old.no_api_key {
            np.no_api_key = true;
            np.api_key.clear();
        } else if np.api_key.trim().is_empty() && !np.no_api_key && !old.api_key.trim().is_empty() {
            np.api_key = old.api_key.trim().to_string();
        }
        np
    }

    /// 切换运行引擎并隔离保存/恢复各自参数舱（首次切换到另一引擎时智能迁移公共参数）。
    pub fn switch_engine(&mut self, new_engine: &str) -> EngineSwitchResult {
        let normalized = match new_engine.trim().to_ascii_lowercase().as_str() {
            "llama" => "llama",
            "strata" => "strata",
            _ => "",
        };
        if normalized == "llama" && crate::script::is_strata_file(&self.path) {
            return EngineSwitchResult::RejectedStrataOnly;
        }
        let old_resolved: &'static str = if crate::script::resolve_engine(self) == "strata" {
            "strata"
        } else {
            "llama"
        };
        let prev_engine = self.engine.clone();
        self.engine = normalized.to_string();
        let new_resolved: &'static str = if crate::script::resolve_engine(self) == "strata" {
            "strata"
        } else {
            "llama"
        };
        if prev_engine == self.engine && old_resolved == new_resolved {
            return EngineSwitchResult::Unchanged;
        }
        if old_resolved == new_resolved {
            if self.llama_profile.is_some() || self.strata_profile.is_some() {
                self.sync_active_profile();
            }
            return EngineSwitchResult::EngineTagOnly;
        }

        // 引擎确实发生跨界切换（llama <-> strata）：先切回旧引擎标签，冻结旧引擎参数舱并同步变化过的相通参数，再正式切到目标引擎
        self.engine = prev_engine;
        self.sync_active_profile();
        self.engine = normalized.to_string();
        let old_bench = if old_resolved == "strata" {
            self.strata_profile.as_ref().and_then(|p| p.bench.clone())
        } else {
            self.llama_profile.as_ref().and_then(|p| p.bench.clone())
        };
        let old_profile = EngineProfile {
            port: self.port.clone(),
            params: self.params.clone(),
            bench: old_bench,
        };
        if old_resolved == "strata" {
            self.strata_profile = Some(old_profile.clone());
        } else {
            self.llama_profile = Some(old_profile.clone());
        }

        let target_saved = if new_resolved == "strata" {
            self.strata_profile.clone()
        } else {
            self.llama_profile.clone()
        };
        let unseeded = target_saved.as_ref().is_none_or(Self::is_unseeded_profile);
        if let (Some(saved), false) = (target_saved.clone(), unseeded) {
            self.port = saved.port;
            self.params = saved.params;
            if new_resolved == "strata" {
                self.strata_profile = Some(EngineProfile {
                    port: self.port.clone(),
                    params: self.params.clone(),
                    bench: saved.bench,
                });
            } else {
                self.llama_profile = Some(EngineProfile {
                    port: self.port.clone(),
                    params: self.params.clone(),
                    bench: saved.bench,
                });
            }
            EngineSwitchResult::Restored(new_resolved)
        } else {
            let preserved_bench = target_saved.and_then(|s| s.bench);
            let seeded = if new_resolved == "llama" {
                self.seed_llama_from_strata(&old_profile.params)
            } else {
                self.seed_strata_from_llama(&old_profile.params)
            };
            self.port.clear();
            self.params = seeded;
            if new_resolved == "strata" {
                self.strata_profile = Some(EngineProfile {
                    port: self.port.clone(),
                    params: self.params.clone(),
                    bench: preserved_bench,
                });
            } else {
                self.llama_profile = Some(EngineProfile {
                    port: self.port.clone(),
                    params: self.params.clone(),
                    bench: preserved_bench,
                });
            }
            EngineSwitchResult::Seeded(new_resolved)
        }
    }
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
    /// llama.cpp 专用：禁用 mmap 一次性读入内存 (--load-mode none / mlock，旧 --no-mmap)
    #[serde(deserialize_with = "bool_or_false")]
    pub no_mmap: bool,
    /// llama.cpp 专用：锁定模型权重在物理内存防换出 (--load-mode mlock / mmap+mlock，旧 --mlock)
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
    /// Strata 0.2.30 引入的 Qwen4 引擎路由。Strata 0.2.34 起 STRATA_QWEN4_ON_MAIN 与 strata-q4-lite 已彻底退役
    /// （全系固定主引擎 strata）；字段仅为旧模型库 JSON 只读兼容保留，恒为空、不再写出。
    #[serde(deserialize_with = "string_or_number")]
    pub qwen4_route: String,
    /// Strata 0.2.30+ 专家卸载到内存时为操作系统预留的内存 GiB (STRATA_RAM_KEEP_GIB)
    #[serde(deserialize_with = "string_or_number")]
    pub ram_keep_gib: String,
    /// llama.cpp b13559+ 专用：自动从空闲内存和 CPU 选择 MoE 缓存参数 (--moe-cache-fit)
    #[serde(deserialize_with = "bool_or_false")]
    pub moe_cache_fit: bool,
    /// llama.cpp b13559+ 专用：磁盘 Prompt 缓存目录 (-cdisk / --cache-disk)
    #[serde(deserialize_with = "string_or_number")]
    pub cache_disk: String,
    /// llama.cpp b13559+ 专用：磁盘 Prompt 缓存上限 MiB，-1 不限 (--cache-disk-max-size)
    #[serde(deserialize_with = "string_or_number")]
    pub cache_disk_max_size: String,
    /// llama.cpp b13559+ 专用：写入/读取磁盘 Prompt 缓存的最小 token 数 (--cache-disk-min-tokens)
    #[serde(deserialize_with = "string_or_number")]
    pub cache_disk_min_tokens: String,
    /// llama.cpp b13559+ 专用：统一 KV 满时暂停并稍后重算 ""(默认) / on (--kv-unified-preempt) / off (--no-kv-unified-preempt)
    #[serde(deserialize_with = "string_or_number")]
    pub kv_unified_preempt: String,
    /// llama.cpp b13559+ 专用：空闲槽保存到 Prompt 缓存 ""(默认) / on (--cache-idle-slots) / off (--no-cache-idle-slots)
    #[serde(deserialize_with = "string_or_number")]
    pub cache_idle_slots: String,
    /// llama.cpp b13559+ 专用：实验性禁止在 chat completions 用户消息中解析特殊 token (--no-chat-input-special)
    #[serde(deserialize_with = "bool_or_false")]
    pub no_chat_input_special: bool,
    /// llama.cpp 专用：禁止将 KV 缓存卸载到 GPU，保留在系统内存省显存 (-nkvo / --no-kv-offload)
    #[serde(deserialize_with = "bool_or_false")]
    pub no_kv_offload: bool,
    /// llama.cpp 专用：使用 Direct I/O 绕过系统页缓存加载超大 GGUF (--direct-io)
    #[serde(deserialize_with = "bool_or_false")]
    pub direct_io: bool,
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

thread_local! {
    static MODELS_LOAD_DROPPED_ENTRIES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn mark_dropped_entry() {
    MODELS_LOAD_DROPPED_ENTRIES.with(|c| c.set(true));
}

fn presets_or_default<'de, D>(deserializer: D) -> Result<Vec<TunePreset>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    let Some(items) = value.as_array() else {
        if !value.is_null() {
            mark_dropped_entry();
        }
        return Ok(Vec::new());
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if !item.is_object() {
            mark_dropped_entry();
            continue;
        }
        if let Ok(mut preset) = serde_json::from_value::<TunePreset>(item.clone()) {
            preset.name = preset.name.trim().to_string();
            preset.engine = preset.engine.trim().to_ascii_lowercase();
            if preset.name.is_empty() {
                mark_dropped_entry();
                continue;
            }
            if seen.insert((preset.engine.clone(), preset.name.to_ascii_lowercase())) {
                out.push(preset);
            }
        } else {
            mark_dropped_entry();
        }
    }
    Ok(out)
}

fn models_or_default<'de, D>(deserializer: D) -> Result<Vec<LlamaModel>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    let Some(items) = value.as_array() else {
        if !value.is_null() {
            mark_dropped_entry();
        }
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in items {
        if !item.is_object() {
            mark_dropped_entry();
            continue;
        }
        match serde_json::from_value::<LlamaModel>(item.clone()) {
            Ok(m) => out.push(m),
            Err(_) => {
                mark_dropped_entry();
            }
        }
    }
    Ok(out)
}

/// 模型库（多个 llama / Strata 模型及自定义调参预设）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelStore {
    #[serde(default, deserialize_with = "models_or_default")]
    pub models: Vec<LlamaModel>,
    #[serde(default, deserialize_with = "presets_or_default")]
    pub presets: Vec<TunePreset>,
}

static MODELS_LOAD_IO_FAILED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 规范化无绑定具体 shape（预设或无法识别系列的自定义 Strata 模型）的 `reasoning_effort`：
/// 保留各家族合法档位的并集（`"" | "none" | "off" | "low" | "medium" | "high" | "xhigh" | "max"`），
/// 将 `"minimal"` 映射为 `"low"`，其余非法值清空。
fn normalize_shapeless_strata_effort(raw: &str) -> String {
    let eff = raw.trim().to_ascii_lowercase();
    match eff.as_str() {
        "minimal" => "low".to_string(),
        "" | "none" | "off" | "low" | "medium" | "high" | "xhigh" | "max" => eff,
        _ => String::new(),
    }
}

/// 解析模型对应的已知 Strata shape；若模型未识别出具体家族（如重命名的 `.strata` 文件，
/// `identify_strata_series_from_fields` 返回 `None` 或仅命中 `cli_family == None` 的泛型兜底），
/// 返回 `None`，以便上层保留各家族合法 `reasoning_effort` 的并集。
pub(crate) fn known_strata_shape(m: &LlamaModel) -> Option<String> {
    crate::script::identify_strata_series_from_fields(&m.arch, "", &m.name, &m.path)
        .filter(|si| si.cli_family.is_some())
        .map(|si| si.shape)
}

/// 清洗 Strata 引擎参数：清空已退役的 `qwen4_route`、按 shape（`None` 时保留各家族合法并集）
/// 规范化 `reasoning_effort`，并剔除误写入文件路径的非枚举 `--mtp`（仅保留 `on`/`off`/`auto`）。
pub(crate) fn sanitize_strata_params(p: &mut ModelParams, shape: Option<&str>) {
    p.qwen4_route.clear();
    p.reasoning_effort = match shape {
        Some(s) => normalize_effort_for_strata_shape(&p.reasoning_effort, s).unwrap_or_default(),
        None => normalize_shapeless_strata_effort(&p.reasoning_effort),
    };
    let mtp = p.mtp.trim();
    if !mtp.is_empty()
        && !mtp.eq_ignore_ascii_case("on")
        && !mtp.eq_ignore_ascii_case("off")
        && !mtp.eq_ignore_ascii_case("auto")
    {
        p.mtp.clear();
    }
}

/// 加载后自愈历史脏字段（已退役的 qwen4_route、按 shape 规范化的 reasoning_effort、
/// 误写入文件路径的 --mtp（允许 on/off/auto）、.strata 误配 llama 引擎、以及非标准端口字符串）。
fn sanitize_loaded_store_inner(store: &mut ModelStore) {
    for m in &mut store.models {
        // 自愈历史异常：.strata 文件不可指定为 llama 引擎
        if crate::script::is_strata_file(&m.path)
            && m.engine.trim().eq_ignore_ascii_case("llama")
        {
            m.engine = "strata".to_string();
        }
        // 自愈手工编辑或历史配置中的脏端口（前导零/空白/非法字符）
        m.port = crate::script::normalize_port_token(&m.port);
        for prof in [&mut m.llama_profile, &mut m.strata_profile]
            .into_iter()
            .flatten()
        {
            prof.port = crate::script::normalize_port_token(&prof.port);
            prof.params.qwen4_route.clear();
        }
        m.params.qwen4_route.clear();
        m.tuned.qwen4_route.clear();
        let shape = known_strata_shape(m);
        if crate::script::resolve_engine(m) == "strata" {
            sanitize_strata_params(&mut m.params, shape.as_deref());
            sanitize_strata_params(&mut m.tuned, shape.as_deref());
        }
        if let Some(sp) = m.strata_profile.as_mut() {
            sanitize_strata_params(&mut sp.params, shape.as_deref());
        }
    }
    for p in &mut store.presets {
        p.params.qwen4_route.clear();
        if p.engine.trim().eq_ignore_ascii_case("strata") {
            sanitize_strata_params(&mut p.params, None);
        }
    }
}

impl ModelStore {
    pub fn store_path() -> PathBuf {
        let dir = crate::script::scripts_dir();
        dir.parent()
            .map(|p| p.join("models.json"))
            .unwrap_or_else(|| PathBuf::from("models.json"))
    }

    fn parse_with_drop_flag(clean: &str) -> Result<(Self, bool), serde_json::Error> {
        MODELS_LOAD_DROPPED_ENTRIES.with(|c| c.set(false));
        let res = serde_json::from_str::<ModelStore>(clean);
        let dropped = MODELS_LOAD_DROPPED_ENTRIES.with(|c| c.replace(false));
        res.map(|s| (s, dropped))
    }

    /// 加载后自愈历史脏字段（已退役的 qwen4_route、按 shape 规范化的 reasoning_effort、
    /// 误写入文件路径的 --mtp（允许 on/off/auto）、.strata 误配 llama 引擎、以及非标准端口字符串）。
    fn sanitize_loaded_store(store: &mut Self) {
        sanitize_loaded_store_inner(store);
    }

    pub fn load() -> Self {
        let path = Self::store_path();
        match crate::config::read_to_string_retry(&path) {
            Ok(content) => {
                MODELS_LOAD_IO_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
                let clean = content.trim_start_matches('\u{FEFF}');
                // 顶层形状检查（与旧逻辑一致）：有 "models" 数组才交给 serde
                // 解析（元素内部由宽松 helper 逐字段回落），否则按损坏文件备份。
                let has_models_array = serde_json::from_str::<serde_json::Value>(clean)
                    .map(|v| v.get("models").and_then(|x| x.as_array()).is_some())
                    .unwrap_or(false);
                if has_models_array {
                    if let Ok((mut store, dropped)) = Self::parse_with_drop_flag(clean) {
                        if dropped {
                            crate::config::backup_corrupt_file(&path);
                        }
                        Self::sanitize_loaded_store(&mut store);
                        return store;
                    }
                }
                if !clean.trim().is_empty() {
                    crate::config::backup_corrupt_file(&path);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                MODELS_LOAD_IO_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            Err(_) => {
                MODELS_LOAD_IO_FAILED.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        ModelStore::default()
    }

    /// 用户主动从备份恢复有效模型库后，清除启动读取失败保护标志，允许保存新库。
    pub fn clear_load_io_error() {
        MODELS_LOAD_IO_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn save(&self) -> std::io::Result<()> {
        if MODELS_LOAD_IO_FAILED.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "models.json 启动读取失败（可能被占用），已阻止空库覆盖以保护原模型库，请重启应用重试",
            ));
        }
        let path = Self::store_path();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        crate::config::atomic_write_private(&path, text.as_bytes())
    }

    /// 同步所有已启用引擎隔离舱模型的当前生效配置。
    pub fn sync_all_active_profiles(&mut self) {
        for m in &mut self.models {
            if m.llama_profile.is_some() || m.strata_profile.is_some() {
                m.sync_active_profile();
            }
        }
    }

    /// 添加或更新一个模型（按 name 忽略 ASCII 大小写去重，避免 Windows/macOS 大小写不敏感路径冲突；空白名忽略）。
    pub fn upsert(&mut self, mut model: LlamaModel) {
        let trimmed = model.name.trim();
        if trimmed.is_empty() {
            return;
        }
        if trimmed.len() != model.name.len() {
            model.name = trimmed.to_string();
        }
        if let Some(existing) = self
            .models
            .iter_mut()
            .find(|m| m.name.trim().eq_ignore_ascii_case(&model.name))
        {
            *existing = model;
        } else {
            self.models.push(model);
        }
    }

    /// 重命名模型（name 是主键，重名则不生效；允许仅调整自身大小写）。
    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        let old = old.trim();
        let new = new.trim();
        if old.is_empty() || new.is_empty() || old == new {
            return false;
        }
        if !old.eq_ignore_ascii_case(new)
            && self
                .models
                .iter()
                .any(|m| m.name.trim().eq_ignore_ascii_case(new))
        {
            return false;
        }
        if let Some(m) = self.models.iter_mut().find(|m| m.name.trim() == old) {
            m.name = new.to_string();
            true
        } else {
            false
        }
    }

    /// 新增或更新自定义调参预设（按 engine + name 不区分大小写去重；空名称直接忽略）。
    pub fn upsert_preset(&mut self, mut preset: TunePreset) {
        preset.name = preset.name.trim().to_string();
        preset.engine = preset.engine.trim().to_ascii_lowercase();
        if preset.name.is_empty() {
            return;
        }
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
        let engine = engine.trim();
        let name = name.trim();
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

    /// ModelParams 全部 60 个 JSON key（含 b13559 新增的 moe_cache_fit / cache_disk* / kv_unified_preempt / cache_idle_slots / no_chat_input_special）。
    const PARAM_KEYS: [&str; 62] = [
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
        "qwen4_route",
        "ram_keep_gib",
        "moe_cache_fit",
        "cache_disk",
        "cache_disk_max_size",
        "cache_disk_min_tokens",
        "kv_unified_preempt",
        "cache_idle_slots",
        "no_chat_input_special",
        "no_kv_offload",
        "direct_io",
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
            name: " qwen4-128k ".into(),
            engine: " LLAMA ".into(),
            params: p2,
        });
        assert_eq!(store.presets.len(), 1, "同名不区分大小写应覆盖而非重复");
        assert_eq!(store.presets[0].engine, "llama");
        assert_eq!(store.presets[0].params.spec_draft_n_max, "3");

        assert!(store.remove_preset(" llama ", " Qwen4-128K "));
        assert!(store.presets.is_empty());
    }

    #[test]
    fn test_engine_profile_compartments_isolate_and_seed_qwen4() {
        let mut m = LlamaModel {
            name: "Qwen4-35B-A3B".into(),
            path: "E:/models/Qwen4-35B-A3B-IQ3_XXS-00001-of-00002.gguf".into(),
            arch: "qwen4exp".into(),
            engine: "strata".into(),
            port: "8195".into(),
            params: ModelParams {
                ctx: "128k".into(),
                kv: "int8".into(),
                vision: "cpu".into(),
                ngram: "E:/models/ngram.gguf".into(),
                reasoning: "on".into(),
                reasoning_effort: "high".into(),
                extra: "--turbo".into(),
                api_key: "sk-test".into(),
                ..Default::default()
            },
            ..Default::default()
        };

        // 首次切换到 llama：自动冻结 Strata 参数舱，并智能补齐 llama.cpp 必需项（避免 CPU 回退）
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Seeded("llama"));
        assert_eq!(m.engine, "llama");
        assert!(m.port.is_empty(), "首次切引擎应清空旧端口以便改用目标引擎默认端口");
        assert_eq!(m.params.ctx, "131072");
        assert_eq!(m.params.ngl, "99");
        assert_eq!(m.params.fa, "on");
        assert_eq!(m.params.batch, "2048");
        assert_eq!(m.params.ubatch, "256");
        assert!(m.params.jinja);
        assert_eq!(m.params.kv, "q8_0");
        assert_eq!(m.params.shard, "E:/models/ngram.gguf");
        assert_eq!(m.params.vision, "cpu");
        assert_eq!(m.params.spec_type, "draft-mtp");
        assert_eq!(m.params.spec_draft_n_max, "3");
        assert_eq!(m.params.reasoning, "on");
        assert_eq!(m.params.reasoning_format, "deepseek");
        assert_eq!(m.params.reasoning_effort, "high");
        assert_eq!(m.params.api_key, "sk-test");
        assert!(m.params.extra.is_empty(), "禁止跨引擎污染 extra 参数");

        // 在 llama 舱里独立调参
        m.port = "8099".into();
        m.params.ctx = "65536".into();
        m.params.extra = "--cache-reuse 256".into();
        m.sync_active_profile();

        // 切回 Strata（auto 对 qwen4exp 解析为 strata）：恢复 Strata 专有参数/端口，同时同步在 llama 改过的相通项 ctx
        assert_eq!(m.switch_engine(""), EngineSwitchResult::Restored("strata"));
        assert_eq!(m.port, "8195");
        assert_eq!(m.params.ctx, "64k");
        assert_eq!(m.params.kv, "int8");
        assert_eq!(m.params.extra, "--turbo");
        assert!(m.params.ngl.is_empty());

        // 再切回 llama：恢复刚刚保存的 llama 参数舱，不被 Strata 覆盖
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Restored("llama"));
        assert_eq!(m.port, "8099");
        assert_eq!(m.params.ctx, "65536");
        assert_eq!(m.params.extra, "--cache-reuse 256");
        assert_eq!(m.params.ngl, "99");

        // JSON 往返必须保留双引擎隔离舱，同时空舱模型仍向后兼容
        let json = serde_json::to_string(&m).unwrap();
        let back: LlamaModel = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn test_strata_file_rejects_switch_to_llama_and_tag_only_switch() {
        let mut s_model = LlamaModel {
            name: "Inkling".into(),
            path: "E:/models/Inkling.strata".into(),
            engine: "".into(),
            port: "8192".into(),
            params: ModelParams {
                ctx: "64k".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            s_model.switch_engine("llama"),
            EngineSwitchResult::RejectedStrataOnly
        );
        assert_eq!(s_model.engine, "");
        assert_eq!(s_model.params.ctx, "64k");

        let mut g_model = LlamaModel {
            name: "Qwen3-8B".into(),
            path: "E:/models/Qwen3-8B.gguf".into(),
            arch: "qwen3".into(),
            engine: "".into(),
            port: "8095".into(),
            params: ModelParams {
                ctx: "32768".into(),
                ngl: "99".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        // auto 对 qwen3 本就解析为 llama，钉死为 llama 仅更新 engine 标记，不动参数
        assert_eq!(g_model.switch_engine("llama"), EngineSwitchResult::EngineTagOnly);
        assert_eq!(g_model.engine, "llama");
        assert_eq!(g_model.port, "8095");
        assert_eq!(g_model.params.ngl, "99");
    }

    #[test]
    fn test_shared_params_sync_across_engines_without_touching_isolated_fields() {
        let mut m = LlamaModel {
            name: "Qwen4-35B-SharedSync".into(),
            path: "E:/models/Qwen4-35B.gguf".into(),
            arch: "qwen4exp".into(),
            engine: "strata".into(),
            port: "8190".into(),
            params: ModelParams {
                ctx: "64k".into(),
                kv: "int8".into(),
                vision: "cpu".into(),
                parallel: "1".into(),
                ngram: "E:/models/ng-old.gguf".into(),
                turbo: "turbo".into(),
                extra: "--strata-only".into(),
                ..Default::default()
            },
            ..Default::default()
        };

        // 首次切到 llama：建立双舱，在 llama 舱里设置专有 extra/ngl/port
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Seeded("llama"));
        m.port = "8091".into();
        m.params.extra = "--llama-only".into();
        m.params.ngl = "99".into();
        m.sync_active_profile();

        // 在 llama 舱里修改相通参数 ctx / kv / vision / parallel / shard / reasoning / reasoning_effort / api_key
        m.params.ctx = "131072".into();
        m.params.kv = "q4_0".into();
        m.params.vision = "off".into();
        m.params.parallel = "2".into();
        m.params.shard = "E:/models/ng-new.gguf".into();
        m.params.reasoning = "on".into();
        m.params.reasoning_effort = "medium".into();
        m.params.api_key = "sk-shared".into();
        m.sync_active_profile();

        // 切回 Strata：改变的相通参数已同步过来，而专有参数（extra / turbo / port）原封不动
        assert_eq!(m.switch_engine("strata"), EngineSwitchResult::Restored("strata"));
        assert_eq!(m.port, "8190");
        assert_eq!(m.params.ctx, "128k");
        assert_eq!(m.params.kv, "q4_0");
        assert_eq!(m.params.vision, "off");
        assert_eq!(m.params.parallel, "2");
        assert_eq!(m.params.ngram, "E:/models/ng-new.gguf");
        assert_eq!(m.params.reasoning, "on");
        assert_eq!(m.params.reasoning_effort, "high");
        assert_eq!(m.params.api_key, "sk-shared");
        assert_eq!(m.params.turbo, "turbo");
        assert_eq!(m.params.extra, "--strata-only");

        // 反方向：在 Strata 里把 ctx 改成 256k、kv 改成 int8，切回 llama 同样实时同步，extra/ngl 保留
        m.params.ctx = "256k".into();
        m.params.kv = "int8".into();
        m.sync_active_profile();
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Restored("llama"));
        assert_eq!(m.port, "8091");
        assert_eq!(m.params.ctx, "262144");
        assert_eq!(m.params.kv, "q8_0");
        assert_eq!(m.params.extra, "--llama-only");
        assert_eq!(m.params.ngl, "99");
    }

    #[test]
    fn test_record_engine_bench_isolated_per_engine() {
        let mut m = LlamaModel {
            name: "Qwen4-Bench".into(),
            path: "E:/models/Qwen4.gguf".into(),
            arch: "qwen4exp".into(),
            engine: "strata".into(),
            params: ModelParams {
                ctx: "128k".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        m.record_engine_bench("strata", 1400.0, 209.5);
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Seeded("llama"));
        m.record_engine_bench("llama", 480.0, 112.0);
        // 切回 Strata 必须仍然保留双引擎各自的 bench 数据
        assert_eq!(m.switch_engine("strata"), EngineSwitchResult::Restored("strata"));
        assert_eq!(m.strata_profile.as_ref().unwrap().bench.as_ref().unwrap().tg_tps, 209.5);
        assert_eq!(m.llama_profile.as_ref().unwrap().bench.as_ref().unwrap().tg_tps, 112.0);

        let json = serde_json::to_string(&m).unwrap();
        let back: LlamaModel = serde_json::from_str(&json).unwrap();
        assert_eq!(back.strata_profile.as_ref().unwrap().bench.as_ref().unwrap().pp_tps, 1400.0);
    }

    #[test]
    fn test_engine_bench_ttft_and_vram_roundtrip_and_legacy() {
        let mut m = LlamaModel {
            name: "Qwen4-AB".into(),
            path: "E:/models/Qwen4.gguf".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        m.record_engine_bench_full("strata", 1520.0, 214.8, 185, 17.6);
        let b = m.strata_profile.as_ref().unwrap().bench.as_ref().unwrap();
        assert_eq!(b.ttft_ms, 185);
        assert!((b.peak_vram_gb - 17.6).abs() < 0.01);

        let json = serde_json::to_string(&m).unwrap();
        let back: LlamaModel = serde_json::from_str(&json).unwrap();
        let bb = back.strata_profile.as_ref().unwrap().bench.as_ref().unwrap();
        assert_eq!(bb.ttft_ms, 185);
        assert!((bb.peak_vram_gb - 17.6).abs() < 0.01);

        // 旧版 JSON 缺少 ttft_ms / peak_vram_gb 时平滑回落 0
        let legacy: EngineBench = serde_json::from_str(r#"{"pp_tps":500.0,"tg_tps":95.2}"#).unwrap();
        assert_eq!(legacy.ttft_ms, 0);
        assert_eq!(legacy.peak_vram_gb, 0.0);
    }

    #[test]
    fn test_ab_bench_before_first_switch_still_seeds_and_preserves_bench() {
        let mut m = LlamaModel {
            name: "Qwen4-AB-FirstSwitch".into(),
            path: "E:/models/Qwen4-35B-A3B.gguf".into(),
            arch: "qwen4exp".into(),
            engine: "strata".into(),
            port: "8195".into(),
            params: ModelParams {
                ctx: "64k".into(),
                kv: "int8".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        // 从未切到过 llama 时先跑 A/B 测速，写入仅含 bench 的占位 llama_profile
        m.record_engine_bench_full("llama", 510.0, 108.5, 220, 18.2);
        // 期间继续调整 Strata 公共参数，不应把空壳 llama_profile 误标为已初始化
        m.params.ctx = "128k".into();
        m.sync_active_profile();

        // 首次真正切到 llama：仍应走 Seeded 迁移公共参数并补齐 ngl/fa/batch，同时保留测速记录
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Seeded("llama"));
        assert_eq!(m.params.ngl, "99");
        assert_eq!(m.params.fa, "on");
        assert_eq!(m.params.batch, "2048");
        assert_eq!(m.params.ctx, "131072");
        assert_eq!(m.params.kv, "q8_0");
        let lb = m.llama_profile.as_ref().unwrap().bench.as_ref().unwrap();
        assert!((lb.tg_tps - 108.5).abs() < 0.01);
        assert_eq!(lb.ttft_ms, 220);
    }

    #[test]
    fn damaged_presets_do_not_discard_valid_models() {
        let with_bad_item: ModelStore = serde_json::from_str(
            r#"{"models":[{"name":"keep-me","path":"/models/keep.gguf"}],"presets":[null,{"name":"valid","engine":"llama","params":{}}]}"#,
        )
        .unwrap();
        assert_eq!(with_bad_item.models.len(), 1);
        assert_eq!(with_bad_item.models[0].name, "keep-me");
        assert_eq!(with_bad_item.presets.len(), 1);
        assert_eq!(with_bad_item.presets[0].name, "valid");

        for malformed in ["null", "{}", "\"not-an-array\""] {
            let json = format!(
                r#"{{"models":[{{"name":"keep-me","path":"/models/keep.gguf"}}],"presets":{malformed}}}"#
            );
            let store: ModelStore = serde_json::from_str(&json).unwrap();
            assert_eq!(store.models.len(), 1, "presets shape: {malformed}");
            assert!(store.presets.is_empty(), "presets shape: {malformed}");
        }

        // 单个损坏的 model 条目或损坏的 llama_profile/strata_profile 不应丢弃整个模型库
        let partial_bad: ModelStore = serde_json::from_str(
            r#"{"models":[null,"bad",{"name":"ok-model","path":"/models/ok.gguf","llama_profile":"corrupt","strata_profile":123}]}"#,
        )
        .unwrap();
        assert_eq!(partial_bad.models.len(), 1);
        assert_eq!(partial_bad.models[0].name, "ok-model");
        assert!(partial_bad.models[0].llama_profile.is_none());
        assert!(partial_bad.models[0].strata_profile.is_none());

        // presets 反序列化时应过滤空白名称并按 (engine, name) 忽略大小写去重
        let dup_presets: ModelStore = serde_json::from_str(
            r#"{"models":[],"presets":[{"name":"  ","engine":"llama"},{"name":"Fast","engine":" LLAMA "},{"name":"fast","engine":"llama"},{"name":"Fast","engine":"STRATA"}]}"#,
        )
        .unwrap();
        assert_eq!(dup_presets.presets.len(), 2);
        assert_eq!(dup_presets.presets[0].engine, "llama");
        assert_eq!(dup_presets.presets[1].engine, "strata");
    }

    #[test]
    fn test_seed_engine_respects_no_api_key_over_stale_key() {
        let mut s = LlamaModel {
            name: "StrataNoAuth".into(),
            path: "E:/models/qwen4.gguf".into(),
            arch: "qwen4exp".into(),
            engine: "strata".into(),
            params: ModelParams {
                no_api_key: true,
                api_key: "sk-stale-secret".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let fb = s.prepare_llama_fallback_clone();
        assert!(fb.params.no_api_key);
        assert!(fb.params.api_key.is_empty());

        assert_eq!(s.switch_engine("llama"), EngineSwitchResult::Seeded("llama"));
        assert!(s.params.no_api_key);
        assert!(s.params.api_key.is_empty());

        let mut l = LlamaModel {
            name: "LlamaNoAuth".into(),
            path: "E:/models/qwen4.gguf".into(),
            arch: "qwen3".into(),
            engine: "llama".into(),
            params: ModelParams {
                no_api_key: true,
                api_key: "sk-stale-llama".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(l.switch_engine("strata"), EngineSwitchResult::Seeded("strata"));
        assert!(l.params.no_api_key);
        assert!(l.params.api_key.is_empty());
    }

    #[test]
    fn test_sync_shared_params_handles_extended_ctx_and_no_api_key() {
        assert_eq!(normalize_ctx_for_strata("98304"), "96k");
        assert_eq!(normalize_ctx_for_strata("196608"), "192k");
        assert_eq!(normalize_ctx_for_strata("524288"), "512k");

        let mut m = LlamaModel {
            name: "Qwen4-512K".into(),
            path: "E:/models/Qwen4-35B.gguf".into(),
            arch: "qwen4exp".into(),
            engine: "strata".into(),
            params: ModelParams {
                ctx: "128k".into(),
                api_key: "sk-init".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Seeded("llama"));
        m.params.ctx = "524288".into();
        m.params.no_api_key = true;
        m.sync_active_profile();

        assert_eq!(m.switch_engine("strata"), EngineSwitchResult::Restored("strata"));
        assert_eq!(m.params.ctx, "512k");
        assert!(m.params.no_api_key);
        assert!(m.params.api_key.is_empty());

        m.params.no_api_key = false;
        m.params.api_key = "sk-restored".into();
        m.sync_active_profile();
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Restored("llama"));
        assert!(!m.params.no_api_key);
        assert_eq!(m.params.api_key, "sk-restored");
    }

    #[test]
    fn test_shard_overrides_roundtrip_and_lenient_deser() {
        // 空 shard_overrides 序列化时省略，确保旧版 JSON 结构保持不变
        let base = LlamaModel::default();
        let v_empty = serde_json::to_value(&base).unwrap();
        assert!(v_empty.get("shard_overrides").is_none());

        // 含有效映射时往返保留
        let mut with_ov = base.clone();
        with_ov.shard_overrides.insert(2, "E:/models/shared/s2.gguf".into());
        with_ov.shard_overrides.insert(3, "E:/models/shared/s3.gguf".into());
        let raw = serde_json::to_string(&with_ov).unwrap();
        let back: LlamaModel = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.shard_overrides.get(&2).map(String::as_str), Some("E:/models/shared/s2.gguf"));
        assert_eq!(back.shard_overrides.get(&3).map(String::as_str), Some("E:/models/shared/s3.gguf"));

        // 宽松反序列化：忽略 <=1 序号、非数字键、空白值及非对象结构
        let dirty: ModelStore = serde_json::from_str(
            r#"{"models":[
                {"name":"ok1","path":"/m-00001-of-00003.gguf","shard_overrides":{"0":"/bad0","1":"/bad1","bad":"/badk","2":"  ","3":" D:/s3.gguf "}},
                {"name":"ok2","path":"/m2.gguf","shard_overrides":["not","an","object"]}
            ]}"#,
        )
        .unwrap();
        assert_eq!(dirty.models[0].shard_overrides.len(), 1);
        assert_eq!(dirty.models[0].shard_overrides.get(&3).map(String::as_str), Some("D:/s3.gguf"));
        assert!(dirty.models[1].shard_overrides.is_empty());
    }

    #[test]
    fn test_negative_bench_rejected_and_strata_effort_off_sync() {
        let neg: EngineBench = serde_json::from_str(
            r#"{"pp_tps":-10.0,"tg_tps":"-5.5","peak_vram_gb":-1.2}"#,
        )
        .unwrap();
        assert_eq!(neg.pp_tps, 0.0);
        assert_eq!(neg.tg_tps, 0.0);
        assert_eq!(neg.peak_vram_gb, 0.0);

        let mut m = LlamaModel {
            name: "Qwen4-EffortOff".into(),
            path: "E:/models/Qwen4.gguf".into(),
            arch: "qwen4exp".into(),
            engine: "strata".into(),
            params: ModelParams {
                reasoning_effort: "off".into(),
                api_key: "sk-keep".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Seeded("llama"));
        assert_eq!(m.params.reasoning_effort, "");
        assert_eq!(m.params.reasoning, "off");

        m.params.reasoning_effort = "high".into();
        m.sync_active_profile();
        assert_eq!(m.switch_engine("strata"), EngineSwitchResult::Restored("strata"));
        m.params.reasoning_effort = "off".into();
        m.params.no_api_key = true;
        m.sync_active_profile();
        m.params.no_api_key = false;
        m.sync_active_profile();
        assert_eq!(m.switch_engine("llama"), EngineSwitchResult::Restored("llama"));
        assert_eq!(m.params.reasoning_effort, "");
        assert!(!m.params.no_api_key);
        assert_eq!(m.params.api_key, "sk-keep");
    }

    #[test]
    fn test_parse_with_drop_flag_detects_corrupt_entries() {
        let clean = r#"{"models":[{"name":"Good","path":"a.gguf"}],"presets":[{"name":"Fast","engine":"llama"}]}"#;
        let (st, dropped) = ModelStore::parse_with_drop_flag(clean).unwrap();
        assert!(!dropped);
        assert_eq!(st.models.len(), 1);
        assert_eq!(st.presets.len(), 1);

        let dirty_model = r#"{"models":[{"name":"Good","path":"a.gguf"},"broken",123],"presets":[{"name":"","engine":"llama"}]}"#;
        let (st2, dropped2) = ModelStore::parse_with_drop_flag(dirty_model).unwrap();
        assert!(dropped2);
        assert_eq!(st2.models.len(), 1);
        assert_eq!(st2.models[0].name, "Good");
        assert!(st2.presets.is_empty());

        let dirty_presets_shape = r#"{"models":[{"name":"Good","path":"a.gguf"}],"presets":"oops"}"#;
        let (_, dropped3) = ModelStore::parse_with_drop_flag(dirty_presets_shape).unwrap();
        assert!(dropped3);
    }

    #[test]
    fn test_sanitize_loaded_store_cleans_retired_and_invalid_fields() {
        let mut m = LlamaModel {
            name: "Qwen4-35B-A3B".into(),
            path: "/tmp/qwen4.strata".into(),
            engine: "llama".into(),
            port: "08080".into(),
            ..Default::default()
        };
        m.params.qwen4_route = "0".into();
        m.params.reasoning_effort = "medium".into();
        m.params.mtp = "/tmp/qwen4.mtp.gguf".into();
        m.tuned = m.params.clone();
        m.tuned.mtp = "on".into();
        m.strata_profile = Some(EngineProfile {
            port: "08081".into(),
            params: ModelParams {
                qwen4_route: "1".into(),
                reasoning_effort: "medium".into(),
                mtp: "/bad/path.gguf".into(),
                ..ModelParams::default()
            },
            ..Default::default()
        });
        let preset = TunePreset {
            name: "StrataOld".into(),
            engine: "strata".into(),
            params: ModelParams {
                qwen4_route: "0".into(),
                reasoning_effort: "medium".into(),
                mtp: "/legacy.mtp".into(),
                ..ModelParams::default()
            },
        };
        let mut store = ModelStore {
            models: vec![m],
            presets: vec![preset],
        };
        ModelStore::sanitize_loaded_store(&mut store);
        let m = &store.models[0];
        assert_eq!(m.engine, "strata");
        assert_eq!(m.port, "8080");
        assert!(m.params.qwen4_route.is_empty());
        assert_eq!(m.params.reasoning_effort, "high");
        assert!(m.params.mtp.is_empty());
        assert_eq!(m.tuned.mtp, "on");
        assert_eq!(m.tuned.reasoning_effort, "high");
        let sp = m.strata_profile.as_ref().unwrap();
        assert_eq!(sp.port, "8081");
        assert!(sp.params.qwen4_route.is_empty());
        assert_eq!(sp.params.reasoning_effort, "high");
        assert!(sp.params.mtp.is_empty());
        let p = &store.presets[0];
        assert!(p.params.qwen4_route.is_empty());
        assert_eq!(p.params.reasoning_effort, "medium");
        assert!(p.params.mtp.is_empty());
    }

    #[test]
    fn test_sanitize_loaded_store_preserves_valid_shapeless_preset_efforts() {
        let valid_efforts = ["", "none", "off", "low", "medium", "high", "xhigh", "max"];
        let mut presets: Vec<TunePreset> = valid_efforts
            .iter()
            .map(|e| TunePreset {
                name: format!("p_{e}"),
                engine: "strata".into(),
                params: ModelParams {
                    reasoning_effort: format!(" {} ", e.to_ascii_uppercase()),
                    ..ModelParams::default()
                },
            })
            .collect();
        presets.push(TunePreset {
            name: "p_minimal".into(),
            engine: "strata".into(),
            params: ModelParams {
                reasoning_effort: "minimal".into(),
                ..ModelParams::default()
            },
        });
        presets.push(TunePreset {
            name: "p_invalid".into(),
            engine: "strata".into(),
            params: ModelParams {
                reasoning_effort: "ultra".into(),
                ..ModelParams::default()
            },
        });
        let mut store = ModelStore {
            models: Vec::new(),
            presets,
        };
        ModelStore::sanitize_loaded_store(&mut store);
        for (i, expected) in valid_efforts.iter().enumerate() {
            assert_eq!(store.presets[i].params.reasoning_effort, *expected);
        }
        assert_eq!(store.presets[valid_efforts.len()].params.reasoning_effort, "low");
        assert!(store.presets.last().unwrap().params.reasoning_effort.is_empty());
    }

    #[test]
    fn test_sanitize_loaded_store_preserves_renamed_strata_model_efforts() {
        let cases = [
            ("medium", "medium"),
            ("none", "none"),
            ("max", "max"),
            ("minimal", "low"),
            ("ultra", ""),
        ];
        for (raw, expected) in cases {
            let mut m = LlamaModel {
                name: "MyCustom".into(),
                path: "custom.strata".into(),
                arch: String::new(),
                engine: "strata".into(),
                ..Default::default()
            };
            m.params.reasoning_effort = raw.into();
            m.tuned.reasoning_effort = raw.into();
            m.strata_profile = Some(EngineProfile {
                params: ModelParams {
                    reasoning_effort: raw.into(),
                    ..ModelParams::default()
                },
                ..Default::default()
            });
            let mut store = ModelStore {
                models: vec![m],
                presets: Vec::new(),
            };
            ModelStore::sanitize_loaded_store(&mut store);
            let m = &store.models[0];
            assert_eq!(m.params.reasoning_effort, expected, "params effort for {raw}");
            assert_eq!(m.tuned.reasoning_effort, expected, "tuned effort for {raw}");
            assert_eq!(
                m.strata_profile.as_ref().unwrap().params.reasoning_effort,
                expected,
                "strata_profile effort for {raw}"
            );
        }
    }
}
