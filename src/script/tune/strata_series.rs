//! Strata 模型系列、组件代号识别与模型引擎自动路由。

use std::path::Path;

/// Strata 模型的具体系列与底层子引擎识别结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrataSeriesInfo {
    /// 模型系列展示名（如 `Qwen4-35B-A3B`、`Inkling-2-Mini`、`Hy4-Flash`、`Ling-3.2-Air`、`DeepSeek-V4.1`、`NemoChonk-Nano-95B-A7B`、`Qwen3.8-Flash-Next`）
    pub series: String,
    /// 所属 Strata 引擎组件 ID（如 `strata-engine`、`strata-q4-lite`、`strata-inkling`、`strata-hy4`、`strata-ling32`、`strata-dsv41`、`strata-nemochonk`）
    pub component: String,
    /// 形状/架构目录代号（主引擎为空 `""`，分引擎如 `"q4_lite"`、`"inkling2"`、`"hy4"`、`"ling32"`、`"dsv41"`、`"nemochonk"`）
    pub shape: String,
    /// 列表与卡片上的紧凑引擎标签（如 `"主引擎"`、`"q4_lite 专用"`、`"inkling2 专用"`）
    pub engine_tag: String,
    /// `strata launch --family` CLI 家族名（已知则返回）
    pub cli_family: Option<&'static str>,
    /// `strata launch --model` 构建档位名（如 `"GSQ-RCO-IQ3_XXS"` / `"SQ-20"` / `"SQ-64"`）
    pub cli_build: Option<&'static str>,
}

fn contains_ci(hay: &str, needle: &str) -> bool {
    hay.to_ascii_lowercase().contains(&needle.to_ascii_lowercase())
}

/// 从架构名、可执行文件/组件引用、模型名称与文件路径综合识别 Strata 具体模型系列与子引擎类型（纯函数，无磁盘 IO）。
pub fn identify_strata_series_from_fields(
    arch: &str,
    exe: &str,
    name: &str,
    path: &str,
) -> Option<StrataSeriesInfo> {
    let arch_low = arch.trim().to_ascii_lowercase();
    let exe_low = exe.trim().replace('\\', "/").to_ascii_lowercase();
    let exe_name = exe_low.rsplit('/').next().unwrap_or("");
    let parent = std::path::Path::new(path.trim())
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let fname = std::path::Path::new(path.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let combined = format!("{} {} {} {}", name.trim(), fname, parent, arch.trim());
    let low = combined.to_ascii_lowercase();

    let fname_low = fname.to_ascii_lowercase();
    let name_low = name.trim().to_ascii_lowercase();
    let id_text = format!("{} {}", name_low, fname_low);
    let other_explicit = exe_name.contains("glimmer")
        || matches!(arch_low.as_str(), "muse-glimmer" | "muse_glimmer" | "glimmer")
        || id_text.contains("glimmer")
        || exe_name.contains("inkling")
        || matches!(arch_low.as_str(), "inkling2" | "inkling2_loop")
        || id_text.contains("inkling")
        || exe_name.contains("hy4")
        || matches!(arch_low.as_str(), "hy4flash" | "hy_v4_flash" | "hy4-flash" | "hy4_flash" | "hy4.1-flash" | "hy4.1_flash" | "hy4.1" | "hy4")
        || id_text.contains("hy4.1-flash")
        || id_text.contains("hy4.1_flash")
        || id_text.contains("hy4-flash")
        || id_text.contains("hy4_flash")
        || id_text.contains("hy4flash")
        || id_text.contains("hy_v4_flash")
        || exe_name.contains("ling32")
        || arch_low == "ling32"
        || id_text.contains("ling32")
        || id_text.contains("ling-3.2")
        || id_text.contains("ling_3.2")
        || exe_name.contains("dsv41")
        || exe_name.contains("deepseek41")
        || matches!(arch_low.as_str(), "dsv41" | "deepseek41")
        || id_text.contains("dsv41")
        || id_text.contains("deepseek41")
        || id_text.contains("deepseek-v4.1")
        || id_text.contains("deepseek_v4_1")
        || exe_name.contains("nemochonk")
        || arch_low == "nemochonk"
        || arch_low.starts_with("nemochonk_")
        || id_text.contains("nemochonk")
        || id_text.contains("nemo-chonk")
        || arch_low == "qwen35moe"
        || id_text.contains("qwen3.6")
        || id_text.contains("qwen3-6")
        || id_text.contains("qwen3_6")
        || id_text.contains("qwen3.8")
        || id_text.contains("flash-next");
    let qwen4_explicit = exe_name.contains("q4-lite")
        || exe_name.contains("q4_lite")
        || matches!(arch_low.as_str(), "qwen4exp_q4_lite" | "qwen4_moe")
        || (!other_explicit
            && (low.contains("qwen4-35b-a3b")
                || low.contains("qwen4_35b_a3b")
                || (arch_low == "qwen4exp" && low.contains("35b") && low.contains("a3b"))));
    let is_qwen4 = qwen4_explicit
        || (!other_explicit && (low.contains("q4_lite") || low.contains("q4-lite")));
    if is_qwen4 {
        const QWEN4_BUILDS: &[&str] = &[
            "UkisAI-GSQ-RCO-IQ3_XXS",
            "UkisAI-GSQ-RCO-IQ3_S",
            "UkisAI-GSQ-RCO-Q2_K_XL",
            "UkisAI-GSQ-RCO-IQ2_S",
            "GSQ-RCO-Q4_K_S-abliterated",
            "GSQ-RCO-IQ3_XXS-abliterated",
            "GSQ-RCO-IQ2_S-abliterated",
            "AD-Uncensored-IQ2_XXS",
            "AD-Uncensored-IQ2_XS",
            "AD-Uncensored-IQ3_S",
            "AD-Uncensored-IQ4_XS",
            "AD-Uncensored-Q4_K_M",
            "AD-Uncensored-Q5_K_M",
            "AD-Uncensored-Q6_K",
            "AD-Uncensored-Q8_0",
            "GSQ-RCO-Q3_K_XXS",
            "GSQ-RCO-Q3_K_XL",
            "GSQ-RCO-Q3_K",
            "GSQ-RCO-Q4_K_S",
            "GSQ-RCO-Q2_K_XL",
            "GSQ-RCO-IQ3_XXS",
            "GSQ-RCO-IQ3_S",
            "GSQ-RCO-IQ2_S",
            "UD-IQ1_S",
            "UD-IQ1_M",
            "UD-IQ2_XXS",
            "UD-IQ2_XS",
            "UD-IQ2_S",
            "UD-IQ2_M",
            "UD-Q2_K_XL",
            "UD-IQ3_XXS",
            "UD-IQ3_S",
            "UD-Q3_K_XL",
            "UD-Q4_K_XL",
            "UD-Q4_K_M",
            "UD-Q4_K_S",
            "UD-IQ4_XS",
            "UD-IQ4_NL",
            "UD-Q5_K_XL",
            "UD-Q5_K_M",
            "UD-Q5_K_S",
            "UD-Q6_K_XL",
            "UD-Q6_K",
            "UD-Q8_K_XL",
            "Q8_0",
            "Compact",
            "Balanced",
            "Ultra",
        ];
        let mut cli_build = QWEN4_BUILDS
            .iter()
            .copied()
            .find(|b| contains_ci(&combined, b));
        if low.contains("swift") && !low.contains("abliterated") {
            cli_build = match cli_build {
                Some("GSQ-RCO-IQ3_XXS") => Some("UkisAI-GSQ-RCO-IQ3_XXS"),
                Some("GSQ-RCO-IQ3_S") => Some("UkisAI-GSQ-RCO-IQ3_S"),
                Some("GSQ-RCO-Q2_K_XL") => Some("UkisAI-GSQ-RCO-Q2_K_XL"),
                Some("GSQ-RCO-IQ2_S") => Some("UkisAI-GSQ-RCO-IQ2_S"),
                other => other,
            };
        }
        let is_standalone_q4_lite = exe_low == "strata-q4-lite"
            || exe_low == "strata-q4-lite.exe"
            || exe_low.contains("strata-q4-lite/strata-q4-lite")
            || exe_low.ends_with("/strata-q4-lite")
            || exe_low.ends_with("/strata-q4-lite.exe");
        let engine_tag = if is_standalone_q4_lite {
            "q4-lite 独立".to_string()
        } else {
            "主引擎".to_string()
        };
        return Some(StrataSeriesInfo {
            series: "Qwen4-35B-A3B".to_string(),
            component: "strata-q4-lite".to_string(),
            shape: "q4_lite".to_string(),
            engine_tag,
            cli_family: Some("qwen4-35b-a3b"),
            cli_build,
        });
    }

    let is_glimmer = exe_name.contains("glimmer")
        || matches!(arch_low.as_str(), "muse-glimmer" | "muse_glimmer" | "glimmer")
        || low.contains("muse-glimmer")
        || low.contains("muse_glimmer")
        || low.contains("glimmer");
    if is_glimmer {
        const GLIMMER_BUILDS: &[&str] = &[
            "GSQ-RCO-IQ3_S",
            "GSQ-RCO-IQ3_XXS",
            "GSQ-RCO-IQ2_S",
            "GSQ-RCO-IQ2_XS",
            "INT4-Q4_K",
            "NVFP4",
            "UD-Q8_K_XL",
            "UD-Q6_K_XL",
            "UD-Q5_K_XL",
            "UD-Q4_K_XL",
            "UD-Q4_K_M",
            "UD-Q3_K_XL",
            "UD-IQ3_XXS",
            "UD-IQ2_XXS",
        ];
        let cli_build = GLIMMER_BUILDS
            .iter()
            .copied()
            .find(|b| contains_ci(&combined, b));
        return Some(StrataSeriesInfo {
            series: "Muse-Glimmer 1.5 30B".to_string(),
            component: "strata-glimmer".to_string(),
            shape: "glimmer".to_string(),
            engine_tag: "glimmer 专用".to_string(),
            cli_family: Some("glimmer"),
            cli_build,
        });
    }

    let is_inkling = exe_name.contains("inkling")
        || matches!(arch_low.as_str(), "inkling2" | "inkling2_loop")
        || low.contains("inkling");
    if is_inkling {
        let cli_build = if contains_ci(&combined, "sqv2-20") || contains_ci(&combined, "sq-20") {
            Some("SQ-20")
        } else {
            ["SQ-15", "SQ-10", "GSQ-RCO-IQ3_S", "UD-Q4_K_XL"]
                .into_iter()
                .find(|b| contains_ci(&combined, b))
        };
        return Some(StrataSeriesInfo {
            series: "Inkling-2-Mini".to_string(),
            component: "strata-inkling".to_string(),
            shape: "inkling2".to_string(),
            engine_tag: "inkling2 专用".to_string(),
            cli_family: Some("inkling-2-mini"),
            cli_build,
        });
    }

    let is_hy4 = exe_name.contains("hy4")
        || matches!(arch_low.as_str(), "hy4flash" | "hy_v4_flash" | "hy4-flash" | "hy4_flash" | "hy4.1-flash" | "hy4.1_flash" | "hy4.1" | "hy4")
        || low.contains("hy4.1-flash")
        || low.contains("hy4.1_flash")
        || low.contains("hy4-flash")
        || low.contains("hy4_flash")
        || low.contains("hy4flash")
        || low.contains("hy_v4_flash");
    if is_hy4 {
        let cli_build = [
            "GSQ-RCO-IQ2_XXS",
            "GSQ-RCO-IQ2_S",
            "GSQ-RCO-Q2_K_XL",
            "GSQ-RCO-Q3_K_XXS",
            "GSQ-RCO-Q3_K_S",
            "GSQ-RCO-Q3_K",
            "GSQ-RCO-2.25",
            "GSQ-RCO-2.75",
            "GSQ-RCO-3.0",
            "GSQ-RCO-3.5",
            "IQ2_CH",
            "IQ2_AH",
            "Q4_K_M",
            "SQ-64",
            "SQ-96",
            "SQ-128",
        ]
            .into_iter()
            .find(|b| contains_ci(&combined, b));
        let is_v41 = low.contains("hy4.1")
            || cli_build.is_some_and(|b| {
                b.starts_with("GSQ-RCO-") || matches!(b, "IQ2_CH" | "IQ2_AH" | "Q4_K_M")
            });
        return Some(StrataSeriesInfo {
            series: if is_v41 {
                "Hy4.1-Flash".to_string()
            } else {
                "Hy4-Flash".to_string()
            },
            component: "strata-hy4".to_string(),
            shape: "hy4".to_string(),
            engine_tag: "hy4 专用".to_string(),
            cli_family: Some("hy4-flash"),
            cli_build,
        });
    }

    let is_ling32 = exe_name.contains("ling32")
        || arch_low == "ling32"
        || low.contains("ling-3.2")
        || low.contains("ling_3.2")
        || low.contains("ling32");
    if is_ling32 {
        let cli_build = contains_ci(&combined, "SQ-96").then_some("SQ-96");
        return Some(StrataSeriesInfo {
            series: "Ling-3.2-Air".to_string(),
            component: "strata-ling32".to_string(),
            shape: "ling32".to_string(),
            engine_tag: "ling32 专用".to_string(),
            cli_family: Some("ling-3.2-air"),
            cli_build,
        });
    }

    let is_dsv41 = exe_name.contains("dsv41")
        || exe_name.contains("deepseek41")
        || matches!(arch_low.as_str(), "dsv41" | "deepseek41")
        || low.contains("deepseek-v4.1")
        || low.contains("deepseek_v4_1")
        || low.contains("deepseek41")
        || low.contains("dsv41");
    if is_dsv41 {
        let cli_build = [
            "GSQ-RCO-IQ2_XXS",
            "GSQ-RCO-IQ1_M",
            "GSQ-RCO-IQ1_S",
            "GSQ-RCO-2.25",
            "GSQ-RCO-2.0",
            "GSQ-RCO-1.75",
            "GSQ-RCO-1.5",
            "GSQ-RCO-1.25",
        ]
        .into_iter()
        .find(|b| contains_ci(&combined, b));
        return Some(StrataSeriesInfo {
            series: if low.contains("flash") || cli_build.is_some() {
                "DeepSeek-V4.1-Flash".to_string()
            } else {
                "DeepSeek-V4.1".to_string()
            },
            component: "strata-dsv41".to_string(),
            shape: "dsv41".to_string(),
            engine_tag: "dsv41 专用".to_string(),
            cli_family: Some("deepseek41"),
            cli_build,
        });
    }

    let is_nemochonk = exe_name.contains("nemochonk")
        || arch_low == "nemochonk"
        || arch_low.starts_with("nemochonk_")
        || low.contains("nemochonk")
        || low.contains("nemo-chonk");
    if is_nemochonk {
        let cli_build = [
            "GSQ-RCO-IQ3_XXS",
            "GSQ-RCO-IQ3_S",
            "GSQ-RCO-IQ2_XXS",
            "GSQ-RCO-IQ2_XS",
            "GSQ-RCO-IQ2_S",
            "CHiPS-Ultra",
            "CHiPS-Compact",
            "Ultra",
            "Compact",
            "UD-Q4_K_XL",
            "Q4_K_M",
            "BF16-MXFP4",
        ]
        .into_iter()
        .find(|b| contains_ci(&combined, b));
        return Some(StrataSeriesInfo {
            series: "NemoChonk-Nano-95B-A7B".to_string(),
            component: "strata-nemochonk".to_string(),
            shape: "nemochonk".to_string(),
            engine_tag: "nemochonk 专用".to_string(),
            cli_family: Some("nemochonk"),
            cli_build,
        });
    }

    let is_qwen36 = arch_low == "qwen35moe"
        || low.contains("qwen3.6")
        || low.contains("qwen3-6")
        || low.contains("qwen3_6");
    if is_qwen36 {
        return Some(StrataSeriesInfo {
            series: "Qwen3.6-35B-A3B".to_string(),
            component: "strata-engine".to_string(),
            shape: String::new(),
            engine_tag: "主引擎".to_string(),
            cli_family: Some("qwen3.6"),
            cli_build: None,
        });
    }

    if low.contains("swift") && (low.contains("qwen3.8") || low.contains("flash-next") || arch_low == "qwen4exp") {
        return Some(StrataSeriesInfo {
            series: "Swift 1.5".to_string(),
            component: "strata-engine".to_string(),
            shape: String::new(),
            engine_tag: "主引擎".to_string(),
            cli_family: Some("swift"),
            cli_build: None,
        });
    }

    if low.contains("coder") && (low.contains("qwen3.8") || low.contains("flash-next") || arch_low == "qwen4exp") {
        return Some(StrataSeriesInfo {
            series: "Qwen3.8-Flash-Next Coder".to_string(),
            component: "strata-engine".to_string(),
            shape: String::new(),
            engine_tag: "主引擎".to_string(),
            cli_family: Some("coder"),
            cli_build: None,
        });
    }

    if arch_low == "qwen4exp" || low.contains("qwen3.8") || low.contains("flash-next") {
        return Some(StrataSeriesInfo {
            series: "Qwen3.8-Flash-Next".to_string(),
            component: "strata-engine".to_string(),
            shape: String::new(),
            engine_tag: "主引擎".to_string(),
            cli_family: Some("qwen"),
            cli_build: None,
        });
    }

    if is_strata_file(path) || !exe_low.is_empty() {
        return Some(StrataSeriesInfo {
            series: "Strata 模型".to_string(),
            component: "strata-engine".to_string(),
            shape: String::new(),
            engine_tag: "主引擎".to_string(),
            cli_family: None,
            cli_build: None,
        });
    }

    None
}

/// 识别模型库条目所属的具体 Strata 模型系列与专用引擎组件（非 Strata 引擎模型返回 `None`）。
pub fn identify_strata_model(m: &crate::model_store::LlamaModel) -> Option<StrataSeriesInfo> {
    if resolve_engine(m) != "strata" {
        return None;
    }
    identify_strata_series_from_fields(&m.arch, "", &m.name, &m.path).or_else(|| {
        Some(StrataSeriesInfo {
            series: "Strata 模型".to_string(),
            component: "strata-engine".to_string(),
            shape: String::new(),
            engine_tag: "主引擎".to_string(),
            cli_family: None,
            cli_build: None,
        })
    })
}

/// 从 Strata 运行配置 JSON（`strata-*.json`）识别对应的模型系列与底层引擎组件。
pub fn identify_strata_config(cfg_path: &Path) -> Option<StrataSeriesInfo> {
    let raw = std::fs::read_to_string(cfg_path).ok()?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    let arch = v
        .get("arch")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            v.get("architecture")
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let exe = v.get("exe").and_then(|x| x.as_str()).unwrap_or("");
    let model = v.get("model").and_then(|x| x.as_str()).unwrap_or("");
    let family = v.get("family").and_then(|x| x.as_str()).unwrap_or("");
    let model_name = v.get("model_name").and_then(|x| x.as_str()).unwrap_or("");
    let shape_title = v.get("shape_title").and_then(|x| x.as_str()).unwrap_or("");
    let display_name = v.get("display_name").and_then(|x| x.as_str()).unwrap_or("");
    let base_family = v.get("base_family").and_then(|x| x.as_str()).unwrap_or("");
    let base_model = v.get("base_model").and_then(|x| x.as_str()).unwrap_or("");
    let args_strs: Vec<&str> = v
        .get("args")
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_str()).collect())
        .unwrap_or_default();
    let mut arg_model = "";
    let mut arg_native = "";
    let mut arg_ple = "";
    for pair in args_strs.windows(2) {
        if pair[0] == "--model" && arg_model.is_empty() {
            arg_model = pair[1].trim();
        } else if pair[0] == "--native" && arg_native.is_empty() {
            arg_native = pair[1].trim();
        } else if pair[0] == "--ple-gguf" && arg_ple.is_empty() {
            arg_ple = pair[1].trim();
        }
    }
    let shard1 = v
        .get("own_gguf_files")
        .and_then(|o| o.get("shard1"))
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let dir = v.get("own_gguf_dir").and_then(|x| x.as_str()).unwrap_or("");
    let fname_fallback = cfg_path.file_stem().and_then(|n| n.to_str()).unwrap_or("");
    let has_qwen4_hint = v.as_object().is_some_and(|obj| {
        obj.contains_key("qwen4_mtp")
            || obj.contains_key("qwen4_mtp_mode")
            || obj.contains_key("qwen4_mtp_spec")
            || obj.contains_key("qwen4_ple")
            || obj.contains_key("qwen4_loop")
            || obj.contains_key("qwen4_ngram")
    }) || arg_ple.to_ascii_lowercase().contains("qwen4");
    let has_nemochonk_hint = v.as_object().is_some_and(|obj| {
        obj.contains_key("nemochonk_dmtp5")
            || obj.contains_key("nemochonk_vision")
            || obj.contains_key("nemochonk_vision_device")
            || obj.contains_key("nemochonk_tier")
    });
    let has_hy4_hint = v.as_object().is_some_and(|obj| {
        obj.contains_key("hy4_engram")
            || obj.contains_key("hy4_engram_quant")
            || obj.contains_key("hy4_dfly")
            || obj.contains_key("hy4_vision")
            || obj.contains_key("hy4_gguf_build")
    });
    let has_glimmer_hint = v.as_object().is_some_and(|obj| {
        obj.contains_key("glimmer_mmproj")
            || obj.contains_key("glimmer_vision_device")
            || obj.contains_key("glimmer_draft")
    });
    let has_dsv41_hint = v.as_object().is_some_and(|obj| {
        obj.contains_key("dsv41_engram")
            || obj.contains_key("dsv41_dspark")
            || obj.contains_key("dsv41_mmproj")
            || obj.contains_key("dsv41_vision_device")
    });
    let mut display = format!(
        "{} {} {} {} {} {} {} {}",
        family, model, model_name, shape_title, display_name, base_family, base_model, fname_fallback
    );
    let disp_low = display.to_ascii_lowercase();
    if has_qwen4_hint
        && !(has_nemochonk_hint || has_hy4_hint || has_glimmer_hint || has_dsv41_hint)
        && !disp_low.contains("qwen4-35b-a3b")
    {
        display.push_str(" qwen4-35b-a3b");
    }
    if has_nemochonk_hint && !disp_low.contains("nemochonk") {
        display.push_str(" nemochonk");
    }
    if has_hy4_hint
        && !disp_low.contains("hy4.1-flash")
        && !disp_low.contains("hy4.1_flash")
        && !disp_low.contains("hy4-flash")
        && !disp_low.contains("hy4_flash")
        && !disp_low.contains("hy4flash")
        && !disp_low.contains("hy_v4_flash")
    {
        display.push_str(" hy4.1-flash");
    }
    if has_glimmer_hint && !disp_low.contains("glimmer") {
        display.push_str(" glimmer");
    }
    if has_dsv41_hint && !disp_low.contains("dsv41") && !disp_low.contains("deepseek41") {
        display.push_str(" dsv41");
    }
    let path_hint = [arg_model, arg_native, shard1, dir, arg_ple]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cfg_path.to_str().unwrap_or(""));
    identify_strata_series_from_fields(arch, exe, &display, path_hint)
}

/// gguf 架构 → 该用哪个引擎跑。
///
/// Strata 只认它自己实现过的模型类，支持的架构名由
/// `system::is_known_strata_arch()` + `system::strata_supported_archs()`（分系列引擎目录 + 主引擎内置）判定，
/// 其它架构（qwen2 / gemma4 / hy_v3 / hunyuan-dense …）扔给 Strata 会直接报错，所以这些只能走 llama.cpp。
pub fn engine_for_arch(arch: &str) -> &'static str {
    let a = arch.trim().to_ascii_lowercase();
    if a.is_empty() {
        return "llama";
    }
    if crate::system::is_known_strata_arch(&a) {
        return "strata";
    }
    let supported = crate::system::strata_supported_archs();
    if supported.iter().any(|s| s == &a) {
        "strata"
    } else {
        "llama"
    }
}

/// 判断路径是否为 Strata 专属模型格式（`.strata`）。
pub fn is_strata_file(path: &str) -> bool {
    std::path::Path::new(path.trim())
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("strata"))
        .unwrap_or(false)
}

/// 这个模型最终该用哪个引擎：`.strata` 文件强制走 Strata（llama-server 无法加载），
/// 否则用户手选优先，未指定时按缓存的 GGUF arch 判断（读不到就 llama.cpp）。
pub fn resolve_engine(m: &crate::model_store::LlamaModel) -> &'static str {
    if is_strata_file(&m.path) {
        return "strata";
    }
    match m.engine.trim().to_ascii_lowercase().as_str() {
        "llama" => "llama",
        "strata" => "strata",
        _ => {
            if m.arch.is_empty() {
                "llama"
            } else {
                engine_for_arch(&m.arch)
            }
        }
    }
}

/// 模型库条目没写端口时的默认值：按解析出的引擎给（llama 8092 / strata 8192）。
pub fn model_default_port(m: &crate::model_store::LlamaModel) -> &'static str {
    if resolve_engine(m) == "strata" {
        "8192"
    } else {
        "8092"
    }
}

/// Strata Qwen4 引擎路由解析结果（0.2.34 兼容形态）。
/// Strata 0.2.34 起 `strata-q4-lite` 二进制与 `STRATA_QWEN4_ON_MAIN` 环境变量均已彻底移除，
/// 全系硬件（含 AMD 单/多并发）统一固定走主引擎 `component:strata`；本结构保留只为兼容旧调用方与只读提示。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Qwen4RouteResolution {
    /// 0.2.34 起恒为 `None`：不再向 env / `--set` 写入 `STRATA_QWEN4_ON_MAIN`。
    pub env_val: Option<&'static str>,
    /// 若请求了已被移除的旧路由，返回面向用户的说明文本。
    pub fallback_note: Option<String>,
    /// 最终生效的目标引擎组件 ID，0.2.34 起恒为 `"strata-engine"`。
    pub resolved_component: &'static str,
}

/// 只读兼容识别：判断一个已安装的 `StrataEngine` 目录是否仍带独立的 `strata-q4-lite` 可执行文件。
/// Strata 0.2.32+ 非 AMD 平台已移除该二进制；0.2.34 起全平台（含 AMD HIP）均已移除。
/// 仅用于旧环境展示/诊断，启动与配置写入都不再走这条路由。
pub fn engine_has_standalone_q4_lite(e: &crate::system::StrataEngine) -> bool {
    if e.shape != "q4_lite" && !e.component_id.eq_ignore_ascii_case("strata-q4-lite") {
        return false;
    }
    if e.programs
        .iter()
        .any(|p| p.to_ascii_lowercase().starts_with("strata-q4-lite"))
    {
        return true;
    }
    if !e.programs.is_empty()
        && e.programs
            .iter()
            .any(|p| p.eq_ignore_ascii_case("strata") || p.eq_ignore_ascii_case("strata.exe"))
    {
        return false;
    }
    true
}

/// 解析 Qwen4 路由。Strata 0.2.34 起 `strata-q4-lite` 与 `STRATA_QWEN4_ON_MAIN` 已彻底移除：
/// 无论请求 `""` 自动 / `"main"` / 旧的 `"q4_lite"`（含 `"q4-lite"` 别名），一律固定返回主引擎 `strata-engine`，
/// 永不输出 `STRATA_QWEN4_ON_MAIN`；仅当请求的是已退役的旧路由时附一条说明文本告知用户已自动改走主引擎。
#[allow(dead_code)]
pub fn resolve_qwen4_strata_route(
    requested_route: &str,
    _engines: &[crate::system::StrataEngine],
) -> Qwen4RouteResolution {
    let requested = requested_route.trim().to_ascii_lowercase();
    let fallback_note = if matches!(requested.as_str(), "q4_lite" | "q4-lite") {
        Some(
            crate::i18n::t(
                "Strata 0.2.34 已彻底移除 strata-q4-lite 与 STRATA_QWEN4_ON_MAIN，Qwen4 统一改走主引擎 strata",
            )
            .to_string(),
        )
    } else {
        None
    };
    Qwen4RouteResolution {
        env_val: None,
        fallback_note,
        resolved_component: "strata-engine",
    }
}

#[cfg(test)]
mod strata_series_route_tests {
    use super::*;

    fn engine(shape: &str, component_id: &str, programs: &[&str]) -> crate::system::StrataEngine {
        crate::system::StrataEngine {
            family: "main".to_string(),
            shape: shape.to_string(),
            component_id: component_id.to_string(),
            backend: String::new(),
            programs: programs.iter().map(|s| s.to_string()).collect(),
            version: "0.2.34".to_string(),
            path: "/tmp/strata-engine".to_string(),
            variant: "0.2.34".to_string(),
        }
    }

    #[test]
    fn resolve_qwen4_route_always_targets_main_engine() {
        let with_legacy = vec![
            engine("", "strata-engine", &["strata"]),
            engine("q4_lite", "strata-q4-lite", &["strata-q4-lite"]),
        ];
        let only_main = vec![engine("", "strata-engine", &["strata"])];
        let empty: Vec<crate::system::StrataEngine> = vec![chrome_empty()];
        for engines in [&with_legacy, &only_main, &empty] {
            for req in ["", "main", "q4_lite", "q4-lite", " Q4_LITE "] {
                let res = resolve_qwen4_strata_route(req, engines);
                assert_eq!(res.env_val, None, "0.2.34 不得再写 STRATA_QWEN4_ON_MAIN (req={req:?})");
                assert_eq!(res.resolved_component, "strata-engine");
                if req.trim().eq_ignore_ascii_case("q4_lite") || req.trim().eq_ignore_ascii_case("q4-lite") {
                    assert!(res.fallback_note.is_some(), "旧路由应给出迁移说明");
                } else {
                    assert!(res.fallback_note.is_none());
                }
            }
        }
    }

    fn chrome_empty() -> crate::system::StrataEngine {
        crate::system::StrataEngine {
            family: String::new(),
            shape: String::new(),
            component_id: String::new(),
            backend: String::new(),
            programs: vec![],
            version: String::new(),
            path: String::new(),
            variant: String::new(),
        }
    }

    #[test]
    fn engine_has_standalone_q4_lite_is_read_only_compat() {
        assert!(engine_has_standalone_q4_lite(&engine("q4_lite", "strata-q4-lite", &["strata-q4-lite.exe"])));
        assert!(!engine_has_standalone_q4_lite(&engine("q4_lite", "strata-q4-lite", &["strata.exe"])));
        assert!(!engine_has_standalone_q4_lite(&engine("", "strata-engine", &["strata"])));
    }
}

