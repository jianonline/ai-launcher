//! 模型自动分类、量化/参数规模提取、显存预判与自定义标签解析。

use crate::*;

/// 模型自动分类标签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelCategory {
    Vision,
    Code,
    Reasoning,
    Chat,
}

impl ModelCategory {
    pub(crate) fn label(self) -> &'static str {
        match self {
            ModelCategory::Vision => i18n::t("视觉"),
            ModelCategory::Code => i18n::t("代码"),
            ModelCategory::Reasoning => i18n::t("推理"),
            ModelCategory::Chat => i18n::t("对话"),
        }
    }

    pub(crate) fn short_code(self) -> &'static str {
        match self {
            ModelCategory::Vision => "VL",
            ModelCategory::Code => "Code",
            ModelCategory::Reasoning => "R1",
            ModelCategory::Chat => "",
        }
    }

    pub(crate) fn color(self) -> egui::Color32 {
        match self {
            ModelCategory::Vision => egui::Color32::from_rgb(80, 200, 120),
            ModelCategory::Code => egui::Color32::from_rgb(120, 170, 255),
            ModelCategory::Reasoning => egui::Color32::from_rgb(200, 160, 255),
            ModelCategory::Chat => egui::Color32::from_rgb(155, 165, 180),
        }
    }
}

/// 从模型名称、路径与 GGUF 架构自动推断的分类与规格摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModelTags {
    pub(crate) engine: &'static str,
    pub(crate) category: ModelCategory,
    pub(crate) family: String,
    pub(crate) quant: String,
    pub(crate) size_tag: String,
    pub(crate) is_vision: bool,
    pub(crate) is_code: bool,
    pub(crate) is_reasoning: bool,
    pub(crate) strata_series: Option<script::StrataSeriesInfo>,
}

impl ModelTags {
    /// 生成用于左侧边栏的紧凑微标文案与配色：优先显示量化规格（如 `UD-Q4_K_XL` / `Q4_K_XL` / `IQ3_XXS` / `SQ-20`），
    /// 通过徽标颜色保留能力分类信号（视觉绿 / 代码蓝 / 推理紫）；仅在无量化信息时回退显示 `VL` / `Code` / `R1`。
    #[cfg(test)]
    pub(crate) fn sidebar_badge(&self) -> (String, egui::Color32) {
        self.sidebar_badge_with_fallback(None)
    }

    pub(crate) fn sidebar_badge_with_fallback(
        &self,
        fallback_quant: Option<&str>,
    ) -> (String, egui::Color32) {
        let eff_quant = if !self.quant.is_empty() {
            self.quant.as_str()
        } else {
            fallback_quant.unwrap_or("").trim()
        };
        if !eff_quant.is_empty() {
            let color = if self.category != ModelCategory::Chat {
                self.category.color()
            } else if self.engine == "Strata" {
                egui::Color32::from_rgb(190, 145, 255)
            } else {
                egui::Color32::from_rgb(148, 155, 168)
            };
            return (eff_quant.to_string(), color);
        }
        let cat = self.category.short_code();
        if !cat.is_empty() {
            return (cat.to_string(), self.category.color());
        }
        if !self.size_tag.is_empty() {
            return (self.size_tag.clone(), egui::Color32::from_rgb(148, 155, 168));
        }
        if self.engine == "Strata" {
            return ("Strata".to_string(), egui::Color32::from_rgb(190, 145, 255));
        }
        (String::new(), egui::Color32::from_rgb(148, 155, 168))
    }
}

/// 在大写文本中按非字母数字边界匹配量化标签（避免如 `Sprint4` 误命中 `INT4`、`Staff16` 误命中 `F16`）。
fn contains_quant_token(up: &str, pat: &str) -> bool {
    let bytes = up.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = up[start..].find(pat) {
        let idx = start + rel;
        let end = idx + pat.len();
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// 从模型名/文件名中提取量化规格标签（如 `SQ-20`、`UD-Q4_K_XL`、`IQ3_XXS`、`Q4_K_M`、`Q8_0`、`FP8`、`BF16`）。
fn extract_quant_tag(text: &str) -> String {
    let up = text.to_ascii_uppercase();
    for pat in [
        "UD-Q8_K_XL", "UD-Q6_K_XL", "UD-Q5_K_XL", "UD-Q4_K_XL", "UD-Q3_K_XL", "UD-Q2_K_XL",
        "UD-Q8_0", "UD-Q6_K", "UD-Q5_K_M", "UD-Q4_K_M", "UD-Q3_K_M", "UD-Q2_K",
        "UD-IQ4_XS", "UD-IQ4_NL", "UD-IQ3_XXS", "UD-IQ3_XS", "UD-IQ3_S", "UD-IQ3_M",
        "UD-IQ2_XXS", "UD-IQ2_XS", "UD-IQ2_S", "UD-IQ2_M", "UD-IQ1_S", "UD-IQ1_M",
        "Q8_K_XL", "Q6_K_XL", "Q5_K_XL", "Q4_K_XL", "Q3_K_XL", "Q2_K_XL",
        "SQ-128", "SQ-96", "SQ-64", "SQ-20", "SQ-15", "SQ-10",
        "SQ128", "SQ96", "SQ64", "SQ20", "SQ15", "SQ10",
        "IQ4_XS", "IQ4_NL", "IQ4_S", "IQ3_XXS", "IQ3_XS", "IQ3_S", "IQ3_M",
        "IQ2_XXS", "IQ2_XS", "IQ2_S", "IQ2_M", "IQ1_S", "IQ1_M",
        "Q8_0", "Q6_K", "Q5_K_M", "Q5_K_S", "Q5_K_L", "Q5_K", "Q5_0", "Q5_1",
        "Q4_K_M", "Q4_K_S", "Q4_K_L", "Q4_K", "Q4_0", "Q4_1",
        "Q3_K_M", "Q3_K_S", "Q3_K_L", "Q3_K", "Q2_K_S", "Q2_K_L", "Q2_K",
        "TQ2_0", "TQ1_0", "MXFP4_MOE", "MXFP4", "BF16", "F32", "FP32", "F16", "FP16", "FP8", "INT8", "INT4",
    ] {
        if contains_quant_token(&up, pat) {
            return pat.to_string();
        }
    }
    String::new()
}

/// 从模型名/文件名中提取参数规模标签（如 `32B`、`122B`、`9B`、`A3B`、`8x7B`）。
fn extract_size_tag(text: &str) -> String {
    for raw in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '.') {
        let tok = raw.to_ascii_uppercase();
        if tok.len() < 2 || tok.len() > 8 || !tok.ends_with('B') {
            continue;
        }
        let body = &tok[..tok.len() - 1];
        let body_clean = body.strip_prefix(['A', 'E']).unwrap_or(body);
        let parts: Vec<&str> = body_clean.split('X').collect();
        if (parts.len() == 1 || parts.len() == 2)
            && parts.iter().all(|p| {
                !p.is_empty()
                    && p.chars().all(|c| c.is_ascii_digit() || c == '.')
                    && p.parse::<f64>().is_ok_and(|v| v.is_finite() && v > 0.0)
            })
        {
            return tok;
        }
    }
    String::new()
}

/// 自动识别模型家族、能力分类与量化规格（纯函数，无磁盘 IO）。
pub(crate) fn classify_model(m: &LlamaModel) -> ModelTags {
    let eng_id = script::resolve_engine(m);
    let engine = if eng_id == "strata" { "Strata" } else { "llama.cpp" };
    let base = m.path.trim().rsplit(['\\', '/']).next().unwrap_or("");
    let fname = std::path::Path::new(base)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let combined = format!("{} {} {}", m.name, fname, m.arch);
    let low = combined.to_ascii_lowercase();
    let tokens: Vec<&str> = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    let family = if low.contains("inkling") {
        "Inkling".to_string()
    } else if low.contains("qwen") || low.contains("qwq") {
        "Qwen".to_string()
    } else if low.contains("deepseek") {
        "DeepSeek".to_string()
    } else if low.contains("gemma") {
        "Gemma".to_string()
    } else if low.contains("llama") {
        "Llama".to_string()
    } else if low.contains("mistral")
        || low.contains("mixtral")
        || low.contains("codestral")
        || low.contains("devstral")
        || low.contains("nemochonk")
    {
        "Mistral".to_string()
    } else if low.contains("hunyuan") || low.contains("hy_v3") || low.contains("hy4") {
        "Hunyuan".to_string()
    } else if low.contains("ling-3") || low.contains("ling_3") || low.contains("ling32") {
        "Ling".to_string()
    } else if low.contains("glm") || low.contains("chatglm") {
        "GLM".to_string()
    } else if low.contains("minimax") {
        "MiniMax".to_string()
    } else if low.contains("gpt-oss") || low.contains("gpt_oss") {
        "GPT-OSS".to_string()
    } else if tokens.contains(&"phi") || low.contains("phi3") || low.contains("phi4") {
        "Phi".to_string()
    } else if !m.arch.trim().is_empty() {
        m.arch.trim().to_string()
    } else {
        String::new()
    };

    let is_vision = !m.mmproj.trim().is_empty()
        || tokens.iter().any(|t| *t == "vl" || (*t != "lvl" && t.ends_with("vl")))
        || tokens.contains(&"vision")
        || tokens.contains(&"4v")
        || low.contains("multimodal")
        || low.contains("llava")
        || low.contains("minicpm-v")
        || low.contains("internvl");
    let is_code = tokens.contains(&"coder")
        || tokens.contains(&"code")
        || low.contains("codestral")
        || low.contains("starcoder")
        || low.contains("devstral")
        || low.contains("codegemma")
        || low.contains("codellama");
    let is_reasoning = tokens.contains(&"r1")
        || tokens.contains(&"qwq")
        || low.contains("thinking")
        || low.contains("reasoner")
        || low.contains("reasoning");

    let category = if is_vision {
        ModelCategory::Vision
    } else if is_code {
        ModelCategory::Code
    } else if is_reasoning {
        ModelCategory::Reasoning
    } else {
        ModelCategory::Chat
    };

    let quant = extract_quant_tag(&format!("{} {}", m.name, fname));
    let size_tag = extract_size_tag(&format!("{} {}", m.name, fname));
    let strata_series = script::identify_strata_model(m);

    ModelTags {
        engine,
        category,
        family,
        quant,
        size_tag,
        is_vision,
        is_code,
        is_reasoning,
        strata_series,
    }
}

/// 显存 / 统一内存可运行性预判等级。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VramFit {
    FullGpu,
    PartialOffload,
    TightOom,
}

impl VramFit {
    pub(crate) fn label(self) -> &'static str {
        match self {
            VramFit::FullGpu => i18n::t("全卡"),
            VramFit::PartialOffload => i18n::t("部分卸载"),
            VramFit::TightOom => i18n::t("显存紧张"),
        }
    }

    pub(crate) fn color(self) -> egui::Color32 {
        match self {
            VramFit::FullGpu => egui::Color32::from_rgb(70, 200, 120),
            VramFit::PartialOffload => egui::Color32::from_rgb(230, 180, 60),
            VramFit::TightOom => theme::ERR,
        }
    }
}

/// 从 `SystemStatus::vram`（如 `12.3/24.0G`、`18.2/64.0G (Metal 4.2G)`、`4.1/16G (2x)`）解析本机总显存/统一内存（GB）。
pub(crate) fn parse_total_vram_gb(vram: &str) -> Option<f64> {
    let (_, right) = vram.split_once('/')?;
    let trimmed = right.trim();
    let mut num = String::new();
    let mut rest_idx = 0usize;
    for (i, ch) in trimmed.char_indices() {
        if ch.is_ascii_digit() || ch == '.' {
            num.push(ch);
            rest_idx = i + ch.len_utf8();
        } else {
            break;
        }
    }
    let val = num.parse::<f64>().ok()?;
    if !val.is_finite() || val <= 0.0 {
        return None;
    }
    let unit = trimmed[rest_idx..].trim_start();
    if unit.starts_with(['t', 'T']) {
        Some(val * 1024.0)
    } else if unit.starts_with(['m', 'M']) {
        Some(val / 1024.0)
    } else if unit.starts_with(['k', 'K']) {
        Some(val / (1024.0 * 1024.0))
    } else {
        Some(val)
    }
}

/// 根据模型文件体积估算运行显存需求（权重 + ~18% KV/激活余量），并与本机显存/统一内存预算对比。
/// 返回 `(VramFit, estimated_gb)`。
pub(crate) fn estimate_model_fit(
    file_size: u64,
    total_vram_gb: f64,
    is_macos: bool,
) -> Option<(VramFit, f64)> {
    if file_size == 0 || !total_vram_gb.is_finite() || total_vram_gb <= 0.0 {
        return None;
    }
    let weight_gb = file_size as f64 / (1024.0 * 1024.0 * 1024.0);
    let est_gb = (weight_gb * 1.18).max(0.1);
    let budget = total_vram_gb * if is_macos { 0.75 } else { 0.92 };
    let fit = if est_gb <= budget * 0.90 {
        VramFit::FullGpu
    } else if est_gb <= budget * 1.35 {
        VramFit::PartialOffload
    } else {
        VramFit::TightOom
    };
    Some((fit, est_gb))
}

/// 解析用户输入的自定义标签（支持中英文逗号、分号或空格分隔，自动去重并限制最多 10 个）。
pub(crate) fn parse_tags_input(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(|c: char| matches!(c, ',' | '，' | ';' | '；') || c.is_whitespace()) {
        let t = part.trim().trim_start_matches('#').trim();
        if t.is_empty() {
            continue;
        }
        if !out.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
            if out.len() >= 10 {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_size_tag_gemma_effective_params() {
        assert_eq!(extract_size_tag("gemma-4-E4B-it-Q4_K_M"), "E4B");
        assert_eq!(extract_size_tag("gemma-3n-E2B-it"), "E2B");
        assert_eq!(extract_size_tag("Qwen3-30B-A3B-Q4_K_M"), "30B");
    }
}

