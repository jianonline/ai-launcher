//! 模型库标签页：直接导入（单文件 / 文件夹后台递归扫描 / 拖拽）、自动分类、收藏排序与缺失定位。

use crate::*;

/// 后台目录/拖拽扫描产出的单条模型元数据（避免 UI 线程同步读盘与解析 GGUF 头）。
#[derive(Clone, Debug)]
pub(crate) struct ScannedModel {
    pub path: std::path::PathBuf,
    pub arch: String,
    pub mmproj: String,
    pub shard: String,
    pub ple_gguf: String,
    pub ngram: String,
    pub file_size: u64,
    pub display_name: Option<String>,
}

/// 判断路径是否是模型库支持的模型文件（`.gguf` 或 `.strata`）。
pub(crate) fn is_supported_model_file(p: &std::path::Path) -> bool {
    p.is_file()
        && p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("gguf") || e.eq_ignore_ascii_case("strata"))
            .unwrap_or(false)
}

/// 判断路径是否是辅助伴随权重（视觉投影、Qwen4 PLE / MTP / N-gram），
/// 拖拽或扫目录时自动跳过以免误当独立模型入库。
pub(crate) fn is_mmproj_file(p: &std::path::Path) -> bool {
    script::is_auxiliary_model_file(p)
}

/// 判断路径是否是分片 GGUF 的非首片（如 `model-00002-of-00004.gguf`）。
/// `llama-server` 只需传入首片（`00001`），后续分片会自动加载，拖拽目录时应跳过后续分片。
pub(crate) fn is_secondary_gguf_shard(p: &std::path::Path) -> bool {
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let low = name.to_ascii_lowercase();
    let Some(stem) = low.strip_suffix(".gguf") else {
        return false;
    };
    let Some((before_of, total_str)) = stem.rsplit_once("-of-") else {
        return false;
    };
    if total_str.is_empty() || !total_str.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let Some((_, idx_str)) = before_of.rsplit_once('-') else {
        return false;
    };
    if idx_str.is_empty() || !idx_str.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    idx_str.parse::<u32>().is_ok_and(|idx| idx > 1)
}

/// 路径归一化去重键（统一分隔符；Windows / macOS 按不区分大小写比较）。
fn normalized_path_key(p: &str) -> String {
    let resolved = std::fs::canonicalize(p)
        .map(|c| c.display().to_string())
        .unwrap_or_else(|_| p.trim().to_string());
    let cleaned = resolved
        .strip_prefix(r"\\?\")
        .unwrap_or(&resolved)
        .replace('\\', "/");
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        cleaned.to_ascii_lowercase()
    } else {
        cleaned
    }
}

/// 判断两个模型文件路径是否指向同一文件。
pub(crate) fn same_model_path(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && normalized_path_key(a) == normalized_path_key(b)
}

/// 递归扫描目录（限制最大深度为 3，跳过隐藏目录与常见无关目录）。
fn walk_model_dir(
    dir: &std::path::Path,
    depth: usize,
    out: &mut Vec<std::path::PathBuf>,
    seen: &mut std::collections::HashSet<String>,
    counter: Option<&std::sync::atomic::AtomicUsize>,
) {
    if depth > 3 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for child in entries {
        if child.is_dir() {
            let name = child.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with('.')
                || name.eq_ignore_ascii_case("node_modules")
                || name.eq_ignore_ascii_case("__pycache__")
                || name.eq_ignore_ascii_case("target")
            {
                continue;
            }
            walk_model_dir(&child, depth + 1, out, seen, counter);
        } else if is_supported_model_file(&child)
            && !is_mmproj_file(&child)
            && !is_secondary_gguf_shard(&child)
        {
            let key = normalized_path_key(&child.display().to_string());
            if seen.insert(key) {
                out.push(child);
                if let Some(c) = counter {
                    c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
    }
}

/// 从拖入或选择的文件/文件夹路径中提取全部可入库的模型文件（支持 `.gguf` / `.strata`、最多 3 层目录扫描，
/// 自动过滤 `.gguf`/`.strata` 视觉文件、分片 GGUF 后续分片与重复路径）。
#[cfg(test)]
pub(crate) fn collect_dropped_model_paths(raw_paths: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    collect_dropped_model_paths_counted(raw_paths, None)
}

fn collect_dropped_model_paths_counted(
    raw_paths: Vec<std::path::PathBuf>,
    counter: Option<&std::sync::atomic::AtomicUsize>,
) -> Vec<std::path::PathBuf> {
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for p in raw_paths {
        if p.is_dir() {
            walk_model_dir(&p, 0, &mut out, &mut seen, counter);
        } else if is_supported_model_file(&p)
            && !is_mmproj_file(&p)
            && !is_secondary_gguf_shard(&p)
        {
            let key = normalized_path_key(&p.display().to_string());
            if seen.insert(key) {
                out.push(p);
                if let Some(c) = counter {
                    c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
    }
    out
}

/// 在后台线程中为单条模型路径读取体积、GGUF 架构与同目录视觉文件。
pub(crate) fn probe_scanned_model(path: std::path::PathBuf) -> ScannedModel {
    let path_str = path.display().to_string();
    let file_size = total_model_file_size(&path);
    let is_strata_ext = script::is_strata_file(&path_str);
    let mmproj = script::find_mmproj(&path_str).unwrap_or_default();
    let comps = script::find_model_companions(&path_str);
    let ple_gguf = comps.ple_gguf.unwrap_or_default();
    let ngram = comps.ngram.unwrap_or_default();
    let shard = if !is_strata_ext {
        ngram.clone()
    } else {
        String::new()
    };
    let arch = if is_strata_ext {
        String::new()
    } else {
        script::read_gguf_meta(&path_str)
            .map(|g| g.arch)
            .unwrap_or_default()
    };
    ScannedModel {
        path,
        arch,
        mmproj,
        shard,
        ple_gguf,
        ngram,
        file_size,
        display_name: None,
    }
}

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
        if up.contains(pat) {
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
        let body_clean = body.strip_prefix('A').unwrap_or(body);
        if !body_clean.is_empty()
            && body_clean
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == 'X')
            && body_clean.chars().any(|c| c.is_ascii_digit())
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
    let fname = std::path::Path::new(&m.path)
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
    {
        "Mistral".to_string()
    } else if low.contains("hunyuan") || low.contains("hy_v3") || low.contains("hy4") {
        "Hunyuan".to_string()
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
        || tokens.contains(&"vl")
        || tokens.contains(&"vision")
        || low.contains("multimodal")
        || low.contains("llava")
        || low.contains("minicpm-v");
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

    ModelTags {
        engine,
        category,
        family,
        quant,
        size_tag,
        is_vision,
        is_code,
        is_reasoning,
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
    let mut num = String::new();
    for ch in right.trim().chars() {
        if ch.is_ascii_digit() || ch == '.' {
            num.push(ch);
        } else {
            break;
        }
    }
    let val = num.parse::<f64>().ok()?;
    if val > 0.0 {
        Some(val)
    } else {
        None
    }
}

/// 根据模型文件体积估算运行显存需求（权重 + ~18% KV/激活余量），并与本机显存/统一内存预算对比。
/// 返回 `(VramFit, estimated_gb)`。
pub(crate) fn estimate_model_fit(
    file_size: u64,
    total_vram_gb: f64,
    is_macos: bool,
) -> Option<(VramFit, f64)> {
    if file_size == 0 || total_vram_gb <= 0.0 {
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

/// 探测本机存在但尚未加入常用目录列表的常见模型目录（零阻塞、少量 stat）。
fn discover_common_model_dirs(existing: &[String]) -> Vec<String> {
    let mut cands: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        let h = std::path::PathBuf::from(home);
        cands.push(h.join("Models"));
        cands.push(h.join("models"));
        cands.push(h.join(".lmstudio").join("models"));
        cands.push(h.join(".cache").join("lm-studio").join("models"));
    }
    #[cfg(target_os = "windows")]
    {
        for d in ["D:\\Models", "E:\\Models", "C:\\Models"] {
            cands.push(std::path::PathBuf::from(d));
        }
    }
    let mut out = Vec::new();
    for p in cands {
        if !p.is_dir() {
            continue;
        }
        let s = p.display().to_string();
        if existing.iter().any(|e| same_model_path(e, &s)) {
            continue;
        }
        if !out.iter().any(|e: &String| same_model_path(e, &s)) {
            out.push(s);
        }
    }
    out
}

/// 快速校验文件前 4 字节是否为 `GGUF` 魔数（用于过滤 Ollama 非模型 blob）。
fn is_gguf_header(p: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(p) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && &magic == b"GGUF"
}

fn walk_ollama_manifests(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    blobs_dir: &std::path::Path,
    out: &mut Vec<(String, std::path::PathBuf)>,
    seen: &mut std::collections::HashSet<String>,
) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for child in entries {
        if child.is_dir() {
            walk_ollama_manifests(root, &child, depth + 1, blobs_dir, out, seen);
            continue;
        }
        if !child.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&child) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(layers) = v.get("layers").and_then(|l| l.as_array()) else {
            continue;
        };
        let mut model_digest: Option<&str> = None;
        for layer in layers {
            if layer.get("mediaType").and_then(|m| m.as_str())
                == Some("application/vnd.ollama.image.model")
            {
                model_digest = layer.get("digest").and_then(|d| d.as_str());
                break;
            }
        }
        let Some(digest) = model_digest else {
            continue;
        };
        let blob_name = digest.replace(':', "-");
        let blob_path = blobs_dir.join(&blob_name);
        if !blob_path.is_file() || !is_gguf_header(&blob_path) {
            continue;
        }
        let key = normalized_path_key(&blob_path.display().to_string());
        if !seen.insert(key) {
            continue;
        }
        let rel = child.strip_prefix(root).unwrap_or(&child);
        let comps: Vec<String> = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str().map(str::to_string))
            .collect();
        let friendly = if comps.len() >= 4 && comps[1] == "library" {
            format!("{}-{}", comps[2], comps[3])
        } else if comps.len() >= 4 {
            format!("{}-{}-{}", comps[1], comps[2], comps[3])
        } else {
            comps.join("-")
        };
        let clean: String = friendly
            .chars()
            .map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c })
            .collect();
        out.push((format!("ollama/{}", clean), blob_path));
    }
}

/// 从指定 Ollama `models` 根目录（含 `manifests/` 与 `blobs/`）解析可用 GGUF 模型。
pub(crate) fn collect_ollama_models_in(root: &std::path::Path) -> Vec<(String, std::path::PathBuf)> {
    let manifests = root.join("manifests");
    let blobs = root.join("blobs");
    if !manifests.is_dir() || !blobs.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    walk_ollama_manifests(&manifests, &manifests, 0, &blobs, &mut out, &mut seen);
    out
}

fn discover_ollama_dirs() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(env_dir) = std::env::var("OLLAMA_MODELS") {
        let p = std::path::PathBuf::from(env_dir.trim());
        if p.is_dir() {
            out.push(p);
        }
    }
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        let p = std::path::PathBuf::from(home).join(".ollama").join("models");
        if p.is_dir() && !out.iter().any(|x| x == &p) {
            out.push(p);
        }
    }
    out
}

fn discover_lmstudio_dirs() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        let h = std::path::PathBuf::from(home);
        for p in [
            h.join(".lmstudio").join("models"),
            h.join(".cache").join("lm-studio").join("models"),
        ] {
            if p.is_dir() {
                out.push(p);
            }
        }
    }
    out
}

impl App {
    /// 记录一个常用模型根目录到 `config.model_dirs`（自动去重并持久化）。
    pub(crate) fn register_model_dir(&mut self, dir: &std::path::Path) -> bool {
        let s = dir.display().to_string();
        if s.trim().is_empty()
            || self
                .config
                .model_dirs
                .iter()
                .any(|d| same_model_path(d, &s))
        {
            return false;
        }
        self.config.model_dirs.push(s);
        let _ = self.save_config();
        true
    }

    /// 后台一键导入 Ollama（manifests+blobs）与 LM Studio 本地模型。
    pub(crate) fn spawn_ollama_lmstudio_import(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.import_scan_busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("正在扫描模型目录，请稍候…"), false);
            return;
        }
        self.import_scan_found.store(0, Ordering::Relaxed);
        let busy = self.import_scan_busy.clone();
        let found = self.import_scan_found.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        self.set_msg(i18n::t("正在扫描 Ollama / LM Studio 本地模型…"), false);
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let mut items: Vec<ScannedModel> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for root in discover_ollama_dirs() {
                for (name, blob_path) in collect_ollama_models_in(&root) {
                    let k = normalized_path_key(&blob_path.display().to_string());
                    if seen.insert(k) {
                        found.fetch_add(1, Ordering::Relaxed);
                        let mut sm = probe_scanned_model(blob_path);
                        sm.display_name = Some(name);
                        items.push(sm);
                    }
                }
            }
            let lms_dirs = discover_lmstudio_dirs();
            if !lms_dirs.is_empty() {
                for p in collect_dropped_model_paths_counted(lms_dirs, Some(&found)) {
                    let k = normalized_path_key(&p.display().to_string());
                    if seen.insert(k) {
                        items.push(probe_scanned_model(p));
                    }
                }
            }
            if let Ok(mut g) = results.lock() {
                g.push(BgUiResult::ScannedImportModels {
                    items,
                    from_folder: true,
                });
            }
            ctx2.request_repaint();
        });
    }

    /// 启动时后台静默增量同步已登记的常用模型目录（不弹无新增提示）。
    pub(crate) fn spawn_startup_model_sync(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        let dirs: Vec<std::path::PathBuf> = self
            .config
            .model_dirs
            .iter()
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
        if dirs.is_empty() || self.import_scan_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let busy = self.import_scan_busy.clone();
        let found = self.import_scan_found.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let paths = collect_dropped_model_paths_counted(dirs, Some(&found));
            let mut items: Vec<ScannedModel> = Vec::with_capacity(paths.len());
            for p in paths {
                items.push(probe_scanned_model(p));
            }
            if let Ok(mut g) = results.lock() {
                g.push(BgUiResult::StartupSyncModels(items));
            }
            ctx2.request_repaint();
        });
    }

    /// 后台扫描文件夹或拖入路径，收集模型、解析 GGUF 架构、体积与同目录视觉文件，绝不阻塞 UI 主线程。
    pub(crate) fn spawn_import_scan(
        &mut self,
        ctx: &egui::Context,
        raw_paths: Vec<std::path::PathBuf>,
        from_folder: bool,
    ) {
        use std::sync::atomic::Ordering;
        if self.import_scan_busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("正在扫描模型目录，请稍候…"), false);
            return;
        }
        self.import_scan_found.store(0, Ordering::Relaxed);
        let busy = self.import_scan_busy.clone();
        let found = self.import_scan_found.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        self.set_msg(i18n::t("正在后台扫描模型目录…"), false);
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let paths = collect_dropped_model_paths_counted(raw_paths, Some(&found));
            ctx2.request_repaint();
            let mut items: Vec<ScannedModel> = Vec::with_capacity(paths.len());
            for p in paths {
                items.push(probe_scanned_model(p));
            }
            if let Ok(mut g) = results.lock() {
                g.push(BgUiResult::ScannedImportModels { items, from_folder });
            }
            ctx2.request_repaint();
        });
    }

    /// 把一个或多个 `.gguf` / `.strata` 加进模型库（单文件选择快捷入口）。
    pub(crate) fn add_models_from_paths(
        &mut self,
        ctx: &egui::Context,
        paths: Vec<std::path::PathBuf>,
        llama_dir: &str,
    ) {
        let items: Vec<ScannedModel> = paths.into_iter().map(probe_scanned_model).collect();
        self.add_scanned_models(ctx, items, llama_dir);
    }

    /// 把后台扫描好的模型列表批量入库（「添加模型」「导入文件夹」和全局拖拽共用）。
    /// 多个一起导入时只入库、不自动调优——调优一次要 1~3 分钟，串着跑界面会像卡死。
    pub(crate) fn add_scanned_models(
        &mut self,
        ctx: &egui::Context,
        items: Vec<ScannedModel>,
        llama_dir: &str,
    ) {
        let mut added: Vec<(String, String, String, bool, bool)> = Vec::new();
        for item in items {
            let model_path = item.path;
            let raw_name = model_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model");
            let base_name: &str = if let Some(ref dn) = item.display_name {
                dn.as_str()
            } else if raw_name.len() > 7
                && raw_name.is_char_boundary(raw_name.len() - 7)
                && raw_name[raw_name.len() - 7..].eq_ignore_ascii_case(".strata")
            {
                &raw_name[..raw_name.len() - 7]
            } else if raw_name.len() > 5
                && raw_name.is_char_boundary(raw_name.len() - 5)
                && raw_name[raw_name.len() - 5..].eq_ignore_ascii_case(".gguf")
            {
                &raw_name[..raw_name.len() - 5]
            } else {
                raw_name
            };
            let path_str = model_path.display().to_string();
            // 同一个文件拖两次不要变成两条（大小写与分隔符归一化比较）
            if self
                .model_store
                .models
                .iter()
                .any(|m| same_model_path(&m.path, &path_str))
            {
                continue;
            }
            // 不同路径但重名的模型文件自动加序号后缀（不区分 ASCII 大小写，防止 upsert 静默覆盖已调优模型）
            let mut name = base_name.to_string();
            if self
                .model_store
                .models
                .iter()
                .any(|m| m.name.eq_ignore_ascii_case(&name))
            {
                let mut n = 2usize;
                loop {
                    let cand = format!("{} ({})", base_name, n);
                    if !self
                        .model_store
                        .models
                        .iter()
                        .any(|m| m.name.eq_ignore_ascii_case(&cand))
                    {
                        name = cand;
                        break;
                    }
                    n += 1;
                }
            }
            let is_strata_ext = script::is_strata_file(&path_str);
            let has_mmproj = !item.mmproj.is_empty();
            let is_strata = is_strata_ext
                || (!item.arch.is_empty() && script::engine_for_arch(&item.arch) == "strata");
            // 端口自动避开已占用的（Strata 从 8192 起，llama.cpp 从 8092 起，同时避开脚本与局域网端口）
            let mut port = if is_strata { 8192u16 } else { 8092u16 };
            while port < u16::MAX
                && (self
                    .model_store
                    .models
                    .iter()
                    .any(|m| m.port == port.to_string())
                    || self.scripts.iter().any(|s| s.port == port.to_string())
                    || self.config.lan_port_chat.trim() == port.to_string()
                    || self.config.lan_port_draw.trim() == port.to_string())
            {
                port += 1;
            }
            let params = if is_strata {
                model_store::ModelParams {
                    ple_gguf: item.ple_gguf,
                    ngram: item.ngram,
                    ..Default::default()
                }
            } else {
                model_store::ModelParams {
                    shard: item.shard,
                    ..Default::default()
                }
            };
            let model = LlamaModel {
                name: name.clone(),
                path: path_str.clone(),
                mmproj: item.mmproj,
                port: port.to_string(),
                params,
                tuned: Default::default(),
                note: String::new(),
                engine: String::new(),
                arch: item.arch,
                pinned: false,
                last_used: 0,
                file_size: item.file_size,
                tags: Vec::new(),
            };
            self.model_store.upsert(model);
            added.push((name, path_str, port.to_string(), is_strata, has_mmproj));
        }

        if added.is_empty() {
            self.set_msg(i18n::t("这些模型已经在库里了"), false);
            return;
        }
        let saved_ok = self.save_models();
        if added.len() == 1 {
            self.selected = Some(SelectedItem::Model(added[0].0.clone()));
            self.edit_key = None;
            if self.tab == Tab::Settings {
                self.tab = Tab::Detail;
            }
        }
        if !saved_ok {
            return;
        }

        let vision_n = added.iter().filter(|x| x.4).count();
        if added.len() > 1 || llama_dir.is_empty() || added[0].3 {
            let names: Vec<String> = added
                .iter()
                .take(4)
                .map(|(n, _, p, _, _)| format!("{}(:{})", n, p))
                .collect();
            let mut summary = if added.len() > 4 {
                crate::tf!("{} 等共 {} 个模型", names.join("、"), added.len())
            } else {
                names.join("、")
            };
            if vision_n > 0 {
                summary.push_str(&crate::tf!("（自动关联 {} 个视觉文件）", vision_n));
            }
            self.set_msg(crate::tf!("已添加 {}", summary), false);
            return;
        }

        // 单个 llama.cpp 模型且配置好了 llama.cpp：保持「添加即自动调优」
        if let Some((name, path_str, port, _, has_mm)) = added.into_iter().next() {
            if self.spawn_auto_tune(ctx, llama_dir.to_string(), path_str, name.clone()) {
                let msg = if has_mm {
                    crate::tf!(
                        "已添加 {}（端口 {}，已自动关联视觉文件），正在自动调优（约 1~3 分钟）…",
                        name,
                        port
                    )
                } else {
                    crate::tf!(
                        "已添加 {}（端口 {}），正在自动调优（约 1~3 分钟）…",
                        name,
                        port
                    )
                };
                self.set_msg(msg, false);
            }
        }
    }

    pub(crate) fn library_tab(&mut self, ui: &mut egui::Ui) {
        let th = theme::Theme::from_ctx(ui.ctx());
        ui.label(egui::RichText::new(i18n::t("管理本地模型")).strong());
        ui.label(
            egui::RichText::new(i18n::t(
                "选 .gguf / .strata 文件或目录 → 自动识别引擎与分类 → 自动关联同目录视觉文件 → 一键启动",
            ))
            .weak(),
        );
        // 当前这台机器上 Strata 能接管哪些架构（后台线程探测一次，不阻塞 UI）
        if let Some(strata_archs) = self.strata_archs_cached(ui.ctx()) {
            if !strata_archs.is_empty() {
                ui.label(
                    egui::RichText::new(crate::tf!("Strata 可接管：{}", strata_archs.join(" / ")))
                        .weak()
                        .size(11.0),
                );
            }
        }
        ui.add_space(8.0);

        // 检查 llama.cpp 路径是否已设置
        let llama_dir = {
            let d = script::llama_dir_resolved(&self.config.llama_path);
            if d.is_empty() {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 180, 60),
                    i18n::t("⚠ 找不到 llama.cpp：请在「设置」页指定路径，或建好 D:\\llama\\current.txt"),
                );
                ui.add_space(6.0);
                String::new()
            } else {
                d
            }
        };

        // 导入操作栏（单文件 / 文件夹后台递归扫描 / 一键同步常用目录 / 模型目录管理 / 重扫同目录视觉）
        let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        let scanning = self
            .import_scan_busy
            .load(std::sync::atomic::Ordering::SeqCst);
        let mut do_add = false;
        let mut do_add_folder = false;
        let mut do_import_ollama = false;
        let mut do_sync_dirs = false;
        let mut do_add_root_dir = false;
        let mut do_rescan_vision = false;
        let mut do_refresh_meta = false;
        let mut do_detect_dups = false;
        let mut do_clean_parts = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !picking && !scanning,
                    egui::Button::new(i18n::t("添加模型")).min_size(egui::vec2(100.0, 32.0)),
                )
                .on_hover_text(i18n::t("选择单个 .gguf / .strata 模型文件"))
                .clicked()
            {
                do_add = true;
            }
            if ui
                .add_enabled(
                    !picking && !scanning,
                    egui::Button::new(i18n::t("导入文件夹")).min_size(egui::vec2(100.0, 32.0)),
                )
                .on_hover_text(i18n::t(
                    "后台递归扫描文件夹（最多 3 层）批量导入 .gguf / .strata 模型，自动跳过视觉分片与后续分片",
                ))
                .clicked()
            {
                do_add_folder = true;
            }
            if ui
                .add_enabled(
                    !picking && !scanning,
                    egui::Button::new(i18n::t("导入 Ollama / LM Studio")).min_size(egui::vec2(130.0, 32.0)),
                )
                .on_hover_text(i18n::t("自动扫描本机 Ollama (manifests/blobs) 与 LM Studio 本地模型目录并导入"))
                .clicked()
            {
                do_import_ollama = true;
            }
            if !self.config.model_dirs.is_empty()
                && ui
                    .add_enabled(
                        !picking && !scanning,
                        egui::Button::new(i18n::t("一键同步新增")).min_size(egui::vec2(100.0, 32.0)),
                    )
                    .on_hover_text(i18n::t("扫描全部已登记的常用模型目录，自动增量导入新增模型"))
                    .clicked()
            {
                do_sync_dirs = true;
            }
            let dir_btn = format!("{} ({})", i18n::t("模型目录"), self.config.model_dirs.len());
            if theme::pill(ui, &dir_btn, self.show_model_dirs)
                .on_hover_text(i18n::t("管理常用模型根目录，方便日后一键同步新增模型"))
                .clicked()
            {
                self.show_model_dirs = !self.show_model_dirs;
            }
            if theme::pill(ui, i18n::t("下载模型 (HF / MS)"), self.show_hub_download)
                .on_hover_text(i18n::t("从 HuggingFace / ModelScope 或直链断点续传下载 .gguf / .strata 模型并自动入库"))
                .clicked()
            {
                self.show_hub_download = !self.show_hub_download;
            }
            if !self.model_store.models.is_empty()
                && ui
                    .button(i18n::t("重扫同目录视觉"))
                    .on_hover_text(i18n::t(
                        "为未关联或视觉文件已失效的模型自动扫描并关联同目录下的 .strata / .gguf 视觉文件（无可用替换时自动清理失效引用）",
                    ))
                    .clicked()
            {
                do_rescan_vision = true;
            }
            if !self.model_store.models.is_empty()
                && theme::pill(ui, i18n::t("批量操作"), self.library_batch_mode)
                    .on_hover_text(i18n::t("勾选多个模型进行批量加标签、切换引擎、重排端口或批量移除"))
                    .clicked()
            {
                self.library_batch_mode = !self.library_batch_mode;
                self.confirm_batch_remove = None;
            }
            let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
            if !self.model_store.models.is_empty()
                && ui
                    .add_enabled(
                        !picking && !scanning && !bg_busy,
                        egui::Button::new(i18n::t("刷新元数据")),
                    )
                    .on_hover_text(i18n::t("后台重新扫描模型库条目的文件大小与 GGUF 架构信息"))
                    .clicked()
            {
                do_refresh_meta = true;
            }
            if !self.model_store.models.is_empty()
                && ui
                    .add_enabled(
                        !picking && !scanning && !bg_busy,
                        egui::Button::new(i18n::t("检测重复伴随")),
                    )
                    .on_hover_text(i18n::t("后台比对各模型引用的视觉与伴随权重，识别内容完全一致的重复副本并支持一键统一引用"))
                    .clicked()
            {
                do_detect_dups = true;
            }
            let hub_dl_now = self.hub_dl_busy.load(std::sync::atomic::Ordering::SeqCst);
            if ui
                .add_enabled(
                    !hub_dl_now && !bg_busy,
                    egui::Button::new(i18n::t("清理残留")),
                )
                .on_hover_text(i18n::t("后台扫描并清理下载目录与模型目录中残留的 .part 与 Strata .download 临时文件"))
                .clicked()
            {
                do_clean_parts = true;
            }
            if scanning {
                ui.spinner();
                let found_n = self
                    .import_scan_found
                    .load(std::sync::atomic::Ordering::Relaxed);
                ui.label(
                    egui::RichText::new(crate::tf!("正在扫描目录… 已发现 {} 个模型", found_n))
                        .color(theme::ACCENT)
                        .size(12.0),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
        });
        ui.label(
            egui::RichText::new(i18n::t("可以把 .gguf / .strata 文件或文件夹直接拖进任意页面"))
                .weak()
                .size(11.0),
        );

        if self.show_model_dirs {
            ui.add_space(4.0);
            let mut remove_dir_idx: Option<usize> = None;
            let mut add_suggested: Option<String> = None;
            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("常用模型目录")).strong().size(12.0));
                    if ui
                        .add_enabled(!picking, egui::Button::new(i18n::t("添加目录")).small())
                        .clicked()
                    {
                        do_add_root_dir = true;
                    }
                });
                if self.config.model_dirs.is_empty() {
                    ui.label(
                        egui::RichText::new(i18n::t("尚未添加常用目录；每次「导入文件夹」也会自动记住目录"))
                            .weak()
                            .size(11.0),
                    );
                } else {
                    for (i, d) in self.config.model_dirs.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let ok = dir_exists_cached(ui.ctx(), d);
                            ui.label(
                                egui::RichText::new(d)
                                    .monospace()
                                    .size(11.0)
                                    .color(if ok { th.text } else { theme::ERR }),
                            );
                            if ui.small_button("×").on_hover_text(i18n::t("移除该目录")).clicked() {
                                remove_dir_idx = Some(i);
                            }
                        });
                    }
                }
                let suggested = common_model_dirs_cached(ui.ctx(), &self.config.model_dirs);
                if !suggested.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("发现本机目录：")).weak().size(11.0));
                        for s in suggested {
                            if ui.small_button(format!("+ {}", s)).clicked() {
                                add_suggested = Some(s);
                            }
                        }
                    });
                }
            });
            if let Some(i) = remove_dir_idx {
                self.config.model_dirs.remove(i);
                invalidate_common_model_dirs_cache();
                let _ = self.save_config();
            }
            if let Some(s) = add_suggested {
                self.register_model_dir(std::path::Path::new(&s));
                invalidate_common_model_dirs_cache();
            }
        }

        let hub_fetching = self.hub_fetch_busy.load(std::sync::atomic::Ordering::SeqCst);
        let hub_downloading = self.hub_dl_busy.load(std::sync::atomic::Ordering::SeqCst);
        if self.show_hub_download || hub_downloading {
            ui.add_space(4.0);
            let mut do_hub_fetch = false;
            let mut do_hub_pick_dir = false;
            let mut do_hub_start_dl = false;
            let mut do_hub_cancel_dl = false;
            let bg_busy_hub = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("在线下载模型")).strong().size(12.5));
                    for (src, lbl) in [
                        (crate::model_hub::HubSource::HuggingFace, "HuggingFace"),
                        (crate::model_hub::HubSource::ModelScope, "ModelScope"),
                    ] {
                        if theme::pill(ui, lbl, self.hub_source == src).clicked() {
                            self.hub_source = src;
                        }
                    }
                    ui.checkbox(&mut self.hub_hf_mirror, "HF-Mirror");
                    if ui
                        .add_enabled(!hub_downloading && !bg_busy_hub, egui::Button::new(i18n::t("清理残留 (.part / .download)")).small())
                        .on_hover_text(i18n::t("后台扫描并清理下载目录与模型目录中残留的 .part 与 Strata .download 临时文件"))
                        .clicked()
                    {
                        do_clean_parts = true;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let in_w = ui.available_width().clamp(200.0, 420.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.hub_input)
                            .desired_width(in_w)
                            .hint_text(i18n::t("输入 owner/repo、HuggingFace / ModelScope 链接或 .gguf 直链…")),
                    );
                    if ui
                        .add_enabled(!hub_fetching && !hub_downloading, egui::Button::new(i18n::t("解析文件列表")))
                        .clicked()
                        || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !hub_fetching && !hub_downloading)
                    {
                        do_hub_fetch = true;
                    }
                    if hub_fetching {
                        ui.spinner();
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("保存目录")).weak().size(11.5));
                    let dir_w = ui.available_width().clamp(180.0, 380.0);
                    let dir_resp = ui.add_enabled(
                        !hub_downloading,
                        egui::TextEdit::singleline(&mut self.hub_download_dir).desired_width(dir_w),
                    );
                    let commit_dir = dir_resp.lost_focus()
                        || (dir_resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if commit_dir {
                        let trimmed = self.hub_download_dir.trim().to_string();
                        if trimmed != self.config.hub_download_dir {
                            self.config.hub_download_dir = trimmed.clone();
                            self.hub_download_dir = trimmed;
                            let _ = self.save_config();
                        }
                    }
                    if ui
                        .add_enabled(!picking && !hub_downloading, egui::Button::new(i18n::t("浏览…")).small())
                        .clicked()
                    {
                        do_hub_pick_dir = true;
                    }
                });
                if !self.hub_repo_files.is_empty() {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if !self.hub_repo_label.is_empty() {
                            ui.label(egui::RichText::new(&self.hub_repo_label).weak().size(11.5));
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut self.hub_file_filter)
                                .desired_width(170.0)
                                .hint_text(i18n::t("筛选量化 / 文件名…")),
                        );
                        if !self.hub_file_filter.is_empty() && ui.small_button("×").clicked() {
                            self.hub_file_filter.clear();
                        }
                    });
                    let visible_models = crate::model_hub::visible_model_files(&self.hub_repo_files);
                    let fq = self.hub_file_filter.trim().to_ascii_lowercase();
                    let hub_vram_gb = parse_total_vram_gb(&self.status.vram);
                    egui::ScrollArea::vertical()
                        .id_salt("hub_files_scroll")
                        .max_height(190.0)
                        .show(ui, |ui| {
                            let mut matched = 0usize;
                            for mf in &visible_models {
                                if !fq.is_empty() && !mf.path.to_ascii_lowercase().contains(&fq) {
                                    continue;
                                }
                                matched += 1;
                                let total_sz = crate::model_hub::grouped_model_size(&self.hub_repo_files, mf);
                                let sz_str = if total_sz > 0 { fmt_bytes(total_sz) } else { String::new() };
                                let shard_note = mf
                                    .shard_group
                                    .as_ref()
                                    .map(|(_, _, t)| format!(" · {} shards", t))
                                    .unwrap_or_default();
                                let label = if sz_str.is_empty() {
                                    format!("{}{}", mf.path, shard_note)
                                } else {
                                    format!("{}  ({}{})", mf.path, sz_str, shard_note)
                                };
                                let selected = self.hub_selected_model == mf.path;
                                ui.horizontal_wrapped(|ui| {
                                    if ui.selectable_label(selected, label).clicked() {
                                        self.hub_selected_model = mf.path.clone();
                                    }
                                    if let Some(total_gb) = hub_vram_gb {
                                        if let Some((fit, est_gb)) = estimate_model_fit(
                                            total_sz,
                                            total_gb,
                                            cfg!(target_os = "macos"),
                                        ) {
                                            theme::chip(ui, fit.label(), fit.color()).on_hover_text(
                                                crate::tf!(
                                                    "预计显存占用约 {} GB / 本机 {} GB",
                                                    format!("{:.1}", est_gb),
                                                    format!("{:.1}", total_gb)
                                                ),
                                            );
                                        }
                                    }
                                });
                            }
                            if matched == 0 {
                                ui.label(egui::RichText::new(i18n::t("没有匹配的模型文件")).weak().size(11.5));
                            }
                        });
                    let vis_files = crate::model_hub::visible_vision_files(&self.hub_repo_files);
                    if !vis_files.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(i18n::t("附带视觉文件")).weak().size(11.5));
                            if theme::pill(ui, i18n::t("不下载"), self.hub_selected_vision.is_empty()).clicked() {
                                self.hub_selected_vision.clear();
                            }
                            for vf in &vis_files {
                                let lbl = if vf.size > 0 {
                                    format!("{} ({})", vf.name, fmt_bytes(vf.size))
                                } else {
                                    vf.name.clone()
                                };
                                if theme::pill(ui, &lbl, self.hub_selected_vision == vf.path).clicked() {
                                    self.hub_selected_vision = vf.path.clone();
                                }
                            }
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !self.hub_selected_model.is_empty() && !hub_downloading,
                                egui::Button::new(i18n::t("开始下载并入库")),
                            )
                            .clicked()
                        {
                            do_hub_start_dl = true;
                        }
                    });
                }
                if hub_downloading {
                    let prog = self
                        .hub_dl_progress
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_default();
                    let frac = if prog.total_all > 0 && prog.total_files > 1 {
                        (prog.total_done as f32 / prog.total_all as f32).clamp(0.0, 1.0)
                    } else if prog.current_total > 0 {
                        (prog.current_done as f32 / prog.current_total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        let done_s = fmt_bytes(prog.current_done);
                        let tot_s = if prog.current_total > 0 { fmt_bytes(prog.current_total) } else { "?".into() };
                        let speed_s = if prog.speed_bps >= 1024 {
                            format!(" · {}/s", fmt_bytes(prog.speed_bps))
                        } else {
                            String::new()
                        };
                        let eta_s = prog
                            .eta_secs
                            .map(|sec| format!(" · ETA {}", fmt_eta(sec)))
                            .unwrap_or_default();
                        ui.label(
                            egui::RichText::new(crate::tf!(
                                "正在下载 ({}/{}) {} — {} / {}{}{}",
                                prog.file_idx.max(1).to_string(),
                                prog.total_files.max(1).to_string(),
                                prog.current_name,
                                done_s,
                                tot_s,
                                speed_s,
                                eta_s
                            ))
                            .color(theme::ACCENT)
                            .size(12.0),
                        );
                        if ui.small_button(i18n::t("取消下载")).clicked() {
                            do_hub_cancel_dl = true;
                        }
                    });
                    if prog.current_total > 0 || prog.total_all > 0 {
                        let pb_w = ui.available_width().clamp(160.0, 360.0);
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .desired_width(pb_w)
                                .show_percentage(),
                        );
                    }
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                }
            });
            if do_hub_pick_dir {
                self.spawn_picker(ui.ctx(), || BgUiResult::PickedHubDownloadDir(pick_directory()));
            }
            if do_hub_cancel_dl {
                self.hub_dl_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }

            if do_hub_fetch {
                match crate::model_hub::parse_hub_input(&self.hub_input, self.hub_hf_mirror, self.hub_source) {
                    Ok(target) => {
                        if !self.hub_fetch_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                            let (label, repo_id) = match &target {
                                crate::model_hub::HubTarget::Repo { source, repo_id, .. } => {
                                    (format!("{} · {}", source.label(), repo_id), Some(repo_id.clone()))
                                }
                                crate::model_hub::HubTarget::DirectFile { filename, .. } => {
                                    (filename.clone(), None)
                                }
                            };
                            let preselect = match &target {
                                crate::model_hub::HubTarget::Repo { preselect_file, .. } => preselect_file.clone(),
                                crate::model_hub::HubTarget::DirectFile { filename, .. } => Some(filename.clone()),
                            };
                            let proxy = self.config.proxy.clone();
                            let hf_token = self.config.hf_token.clone();
                            let busy = self.hub_fetch_busy.clone();
                            let results = self.bg_ui_results.clone();
                            let ctx2 = ui.ctx().clone();
                            self.set_msg(i18n::t("正在获取仓库文件列表…"), false);
                            std::thread::spawn(move || {
                                let _guard = proc::BusyGuard::new(busy);
                                let files = crate::model_hub::fetch_repo_files(&target, &proxy, &hf_token);
                                if let Ok(mut g) = results.lock() {
                                    g.push(BgUiResult::HubRepoFiles {
                                        label,
                                        repo_id,
                                        files,
                                        preselect_file: preselect,
                                    });
                                }
                                ctx2.request_repaint();
                            });
                        }
                    }
                    Err(e) => self.set_msg(e, true),
                }
            }
            if do_hub_start_dl {
                let vis_selected = if self.hub_selected_vision.trim().is_empty() {
                    None
                } else {
                    Some(self.hub_selected_vision.clone())
                };
                let queue = crate::model_hub::expand_download_queue(
                    &self.hub_repo_files,
                    &self.hub_selected_model,
                    vis_selected.as_deref(),
                );
                let raw_dir = self.hub_download_dir.trim().to_string();
                let eff_dir = if !raw_dir.is_empty() {
                    raw_dir
                } else if let Some(first) = self.config.model_dirs.first() {
                    self.hub_download_dir = first.clone();
                    first.clone()
                } else {
                    String::new()
                };
                if queue.is_empty() {
                    self.set_msg(i18n::t("请先选择要下载的模型文件"), true);
                } else if eff_dir.is_empty() {
                    self.set_msg(i18n::t("请先指定模型保存目录"), true);
                } else if !self.hub_dl_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    if self.config.hub_download_dir != eff_dir {
                        self.config.hub_download_dir = eff_dir.clone();
                        let _ = self.save_config();
                    }
                    self.hub_dl_cancel.store(false, std::sync::atomic::Ordering::Relaxed);
                    let base_root = std::path::PathBuf::from(&eff_dir);
                    let dest_root = if !self.hub_repo_id.trim().is_empty() {
                        base_root.join(crate::model_hub::safe_repo_subdir(&self.hub_repo_id))
                    } else {
                        base_root
                    };
                    let total_all: u64 = queue.iter().map(|it| it.size).sum();
                    let proxy = self.config.proxy.clone();
                    let hf_token = self.config.hf_token.clone();
                    let busy = self.hub_dl_busy.clone();
                    let cancel = self.hub_dl_cancel.clone();
                    let prog = self.hub_dl_progress.clone();
                    let results = self.bg_ui_results.clone();
                    let ctx2 = ui.ctx().clone();
                    self.set_msg(i18n::t("已开始后台断点续传下载…"), false);
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(busy);
                        if let Ok(mut g) = prog.lock() {
                            g.active = true;
                            g.total_files = queue.len();
                            g.total_done = 0;
                            g.total_all = total_all;
                            g.speed_bps = 0;
                            g.eta_secs = None;
                        }
                        let mut model_paths: Vec<std::path::PathBuf> = Vec::new();
                        let mut mmproj_path: Option<std::path::PathBuf> = None;
                        let mut err_out: Option<String> = None;
                        let mut completed_before: u64 = 0;
                        for (idx, item) in queue.iter().enumerate() {
                            if let Ok(mut g) = prog.lock() {
                                g.file_idx = idx + 1;
                                g.current_name = item.name.clone();
                                g.current_done = 0;
                                g.current_total = item.size;
                            }
                            let dest = dest_root.join(&item.name);
                            match crate::model_hub::download_file_resumable(
                                &item.url,
                                &dest,
                                item.size,
                                item.sha256.as_deref(),
                                completed_before,
                                &proxy,
                                &hf_token,
                                &cancel,
                                &prog,
                                Some(&ctx2),
                            ) {
                                Ok(p) => {
                                    let sz = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(item.size);
                                    completed_before = completed_before.saturating_add(sz);
                                    if vis_selected.as_deref() == Some(item.path.as_str()) || item.is_vision {
                                        mmproj_path = Some(p);
                                    } else {
                                        model_paths.push(p);
                                    }
                                }
                                Err(e) => {
                                    err_out = Some(e);
                                    break;
                                }
                            }
                        }
                        if let Ok(mut g) = prog.lock() {
                            g.active = false;
                        }
                        let scanned_models = if err_out.is_none() {
                            if let Some(primary) = model_paths.first().cloned() {
                                let mut sm = probe_scanned_model(primary);
                                if let Some(ref vp) = mmproj_path {
                                    sm.mmproj = vp.display().to_string();
                                }
                                vec![sm]
                            } else {
                                Vec::new()
                            }
                        } else {
                            Vec::new()
                        };
                        if let Ok(mut g) = results.lock() {
                            g.push(BgUiResult::HubDownloadDone {
                                scanned_models,
                                mmproj_path,
                                error: err_out,
                            });
                        }
                        ctx2.request_repaint();
                    });
                }
            }
        }
        if do_add {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedGgufForAdd(pick_gguf_file()));
        }
        if do_add_folder {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedModelFolder(pick_directory()));
        }
        if do_import_ollama {
            self.spawn_ollama_lmstudio_import(ui.ctx());
        }
        if do_add_root_dir {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedModelRootDir(pick_directory()));
        }
        if do_sync_dirs {
            let dirs: Vec<std::path::PathBuf> = self
                .config
                .model_dirs
                .iter()
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_dir())
                .collect();
            if dirs.is_empty() {
                self.set_msg(i18n::t("已登记的模型目录均不可访问，请检查路径或外接盘"), true);
            } else {
                self.spawn_import_scan(ui.ctx(), dirs, true);
            }
        }
        if do_rescan_vision {
            let mut linked = 0usize;
            let mut cleared = 0usize;
            let mut comp_linked = 0usize;
            for entry in self.model_store.models.iter_mut() {
                let (l, c, cl) = rescan_model_companions(entry);
                linked += l;
                cleared += c;
                comp_linked += cl;
            }
            if (linked > 0 || cleared > 0 || comp_linked > 0) && self.save_models() {
                self.edit_key = None;
                let msg = if comp_linked > 0 {
                    crate::tf!(
                        "已关联 {} 个视觉文件、{} 个伴随分片，并清理 {} 条失效引用",
                        linked,
                        comp_linked,
                        cleared
                    )
                } else {
                    match (linked, cleared) {
                        (l, c) if l > 0 && c > 0 => {
                            crate::tf!("已为 {} 个模型关联同目录视觉文件，并清理 {} 条失效视觉引用", l, c)
                        }
                        (l, _) if l > 0 => crate::tf!("已为 {} 个模型自动关联同目录视觉文件", l),
                        (_, c) => crate::tf!("已清理 {} 条失效视觉文件引用", c),
                    }
                };
                self.set_msg(msg, false);
            } else if linked == 0 && cleared == 0 && comp_linked == 0 {
                self.set_msg(i18n::t("未发现新的同目录视觉文件"), false);
            }
        }
        if do_refresh_meta {
            let pairs: Vec<(String, String)> = self
                .model_store
                .models
                .iter()
                .map(|m| (m.name.clone(), m.path.clone()))
                .collect();
            if self.spawn_bg_ui(ui.ctx(), move || {
                let mut out = Vec::with_capacity(pairs.len());
                for (name, path) in pairs {
                    let sz = total_model_file_size(std::path::Path::new(&path));
                    let arch = if script::is_strata_file(&path) {
                        String::new()
                    } else {
                        script::read_gguf_meta(&path)
                            .map(|g| g.arch)
                            .unwrap_or_default()
                    };
                    out.push((name, sz, arch));
                }
                BgUiResult::RefreshedModelsMeta(out)
            }) {
                self.set_msg(i18n::t("正在后台刷新模型元数据…"), false);
            }
        }
        if do_detect_dups {
            let mut entries: Vec<(&'static str, String, String)> = Vec::new();
            for m in &self.model_store.models {
                if !m.mmproj.trim().is_empty() {
                    entries.push(("视觉", m.mmproj.trim().to_string(), m.name.clone()));
                }
                if !m.params.shard.trim().is_empty() {
                    entries.push(("--shard", m.params.shard.trim().to_string(), m.name.clone()));
                }
                if !m.params.ple_gguf.trim().is_empty() {
                    entries.push(("PLE", m.params.ple_gguf.trim().to_string(), m.name.clone()));
                }
                if !m.params.ngram.trim().is_empty() {
                    entries.push(("N-gram", m.params.ngram.trim().to_string(), m.name.clone()));
                }
            }
            let strata_cfgs: Vec<(String, std::path::PathBuf)> = self
                .scripts
                .iter()
                .filter(|s| s.kind == ScriptKind::Strata)
                .filter_map(|s| {
                    s.strata_config
                        .as_deref()
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(|p| (s.name.clone(), std::path::PathBuf::from(p)))
                })
                .collect();
            if self.spawn_bg_ui(ui.ctx(), move || {
                for (sname, cfg_path) in strata_cfgs {
                    for (lbl, cpath, ok) in script::load_strata_config_companions(&cfg_path) {
                        if !ok {
                            continue;
                        }
                        let kind: Option<&'static str> = match lbl.as_str() {
                            "视觉" => Some("视觉"),
                            "PLE" => Some("PLE"),
                            "MTP" => Some("MTP"),
                            "DFlash2" => Some("DFlash2"),
                            "N-gram" => Some("N-gram"),
                            _ => None,
                        };
                        if let Some(k) = kind {
                            entries.push((k, cpath, format!("Strata: {}", sname)));
                        }
                    }
                }
                BgUiResult::DuplicateCompanions(detect_duplicate_companions(entries))
            }) {
                self.set_msg(i18n::t("正在后台检测重复伴随文件…"), false);
            }
        }
        if do_clean_parts {
            let mut scan_dirs: Vec<std::path::PathBuf> = Vec::new();
            let dl_dir = self.hub_download_dir.trim();
            if !dl_dir.is_empty() {
                scan_dirs.push(std::path::PathBuf::from(dl_dir));
            }
            for d in &self.config.model_dirs {
                if !d.trim().is_empty() {
                    scan_dirs.push(std::path::PathBuf::from(d));
                }
            }
            for m in &self.model_store.models {
                if let Some(parent) = std::path::Path::new(&m.path).parent() {
                    if !parent.as_os_str().is_empty() {
                        scan_dirs.push(parent.to_path_buf());
                    }
                }
            }
            if self.spawn_bg_ui(ui.ctx(), move || {
                let found = crate::model_hub::scan_part_files(&scan_dirs);
                BgUiResult::ScannedLeftoverFiles(found)
            }) {
                self.set_msg(i18n::t("正在后台扫描残留临时文件…"), false);
            }
        }
        ui.add_space(6.0);

        if self.model_store.models.is_empty() {
            ui.separator();
            ui.label(
                egui::RichText::new(i18n::t("（模型库为空，点「添加模型」或「导入文件夹」）")).weak(),
            );
            return;
        }

        // 预计算每个模型的自动分类标签、异步文件存在性与体积
        let mut tags_all: Vec<ModelTags> = Vec::with_capacity(self.model_store.models.len());
        let mut status_all: Vec<(bool, u64)> = Vec::with_capacity(self.model_store.models.len());
        for m in &self.model_store.models {
            tags_all.push(classify_model(m));
            let (exists, live_sz) =
                model_file_status_cached(ui.ctx(), &m.path).unwrap_or((true, m.file_size));
            let eff_sz = if live_sz > 0 { live_sz } else { m.file_size };
            status_all.push((exists, eff_sz));
        }

        let total_n = tags_all.len();
        let llama_n = tags_all.iter().filter(|t| t.engine != "Strata").count();
        let strata_n = tags_all.iter().filter(|t| t.engine == "Strata").count();
        let vision_n = tags_all.iter().filter(|t| t.is_vision).count();
        let code_n = tags_all.iter().filter(|t| t.is_code).count();
        let reason_n = tags_all.iter().filter(|t| t.is_reasoning).count();
        let pinned_n = self.model_store.models.iter().filter(|m| m.pinned).count();
        let missing_n = status_all.iter().filter(|(exists, _)| !*exists).count();
        let total_bytes: u64 = status_all
            .iter()
            .filter(|(exists, _)| *exists)
            .map(|(_, sz)| *sz)
            .sum();
        let comps_all: Vec<script::ModelCompanions> = self
            .model_store
            .models
            .iter()
            .enumerate()
            .map(|(i, m)| {
                if status_all[i].0 {
                    model_companions_cached(ui.ctx(), &m.path)
                } else {
                    script::ModelCompanions::default()
                }
            })
            .collect();
        let (shared_list, shared_map) = collect_shared_companions(&self.model_store.models, &comps_all);
        if total_bytes > 0 || !shared_list.is_empty() || !self.dup_companions.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if total_bytes > 0 {
                    ui.label(
                        egui::RichText::new(crate::tf!(
                            "共 {} 个模型 · 占用 {}",
                            total_n,
                            fmt_bytes(total_bytes)
                        ))
                        .weak()
                        .size(11.5),
                    );
                }
                if !shared_list.is_empty() {
                    theme::chip(
                        ui,
                        &crate::tf!("共享伴随 ×{}", shared_list.len()),
                        egui::Color32::from_rgb(80, 195, 220),
                    );
                }
                if !self.dup_companions.is_empty() {
                    let dup_wasted: u64 = self
                        .dup_companions
                        .iter()
                        .map(|g| g.file_size.saturating_mul(g.paths.len().saturating_sub(1) as u64))
                        .fold(0u64, u64::saturating_add);
                    theme::chip(
                        ui,
                        &crate::tf!("重复伴随 ×{} · 可省 {}", self.dup_companions.len(), fmt_bytes(dup_wasted)),
                        theme::WARN,
                    );
                }
            });
        }
        if !self.leftover_files.is_empty() {
            let mut reveal_lo: Option<std::path::PathBuf> = None;
            let mut do_confirm_clean = false;
            let mut do_close_lo = false;
            let mut do_sel_all_lo = false;
            let mut do_sel_none_lo = false;
            let bg_busy_lo = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
            let lo_total: u64 = self.leftover_files.iter().map(|(_, s, _)| *s).sum();
            let lo_sel_cnt = self.leftover_files.iter().filter(|(_, _, c)| *c).count();
            let lo_sel_bytes: u64 = self
                .leftover_files
                .iter()
                .filter(|(_, _, c)| *c)
                .map(|(_, s, _)| *s)
                .sum();
            egui::CollapsingHeader::new(
                egui::RichText::new(crate::tf!(
                    "⚠ 残留临时文件 ({} 个 · 共 {})",
                    self.leftover_files.len(),
                    fmt_bytes(lo_total)
                ))
                .color(theme::WARN),
            )
            .id_salt("library_leftover_files")
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button(i18n::t("全选")).clicked() {
                        do_sel_all_lo = true;
                    }
                    if ui.small_button(i18n::t("取消全选")).clicked() {
                        do_sel_none_lo = true;
                    }
                    let clean_lbl = if lo_sel_bytes > 0 {
                        crate::tf!("确认清理选中 ({} · {})", lo_sel_cnt, fmt_bytes(lo_sel_bytes))
                    } else {
                        crate::tf!("确认清理选中 ({})", lo_sel_cnt)
                    };
                    if ui
                        .add_enabled(
                            !bg_busy_lo && lo_sel_cnt > 0,
                            egui::Button::new(egui::RichText::new(clean_lbl).color(theme::ERR)).small(),
                        )
                        .on_hover_text(i18n::t("永久删除已勾选的 .part / .download 临时文件，请确认没有其它窗口正在下载"))
                        .clicked()
                    {
                        do_confirm_clean = true;
                    }
                    if ui.small_button(i18n::t("关闭")).clicked() {
                        do_close_lo = true;
                    }
                });
                for (path, sz, checked) in self.leftover_files.iter_mut() {
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(checked, "");
                        if *sz > 0 {
                            theme::chip(ui, &fmt_bytes(*sz), th.text_weak);
                        }
                        ui.label(egui::RichText::new(path.display().to_string()).monospace().size(11.0));
                        if ui.small_button(i18n::t("打开所在位置")).clicked() {
                            reveal_lo = Some(path.clone());
                        }
                    });
                }
            });
            if do_sel_all_lo {
                for (_, _, c) in self.leftover_files.iter_mut() {
                    *c = true;
                }
            }
            if do_sel_none_lo {
                for (_, _, c) in self.leftover_files.iter_mut() {
                    *c = false;
                }
            }
            if let Some(p) = reveal_lo {
                match script::reveal_file(&p) {
                    Ok(m) => self.set_msg(m, false),
                    Err(e) => self.set_msg(e, true),
                }
            }
            if do_close_lo {
                self.leftover_files.clear();
            } else if do_confirm_clean {
                let targets: Vec<(std::path::PathBuf, u64)> = self
                    .leftover_files
                    .iter()
                    .filter(|(_, _, c)| *c)
                    .map(|(p, s, _)| (p.clone(), *s))
                    .collect();
                if self.spawn_bg_ui(ui.ctx(), move || {
                    let mut removed = Vec::new();
                    let mut freed = 0u64;
                    let mut failed = 0usize;
                    for (p, _) in targets {
                        let (cnt, bytes) = crate::model_hub::remove_part_files(std::slice::from_ref(&p));
                        if cnt > 0 {
                            removed.push(p);
                            freed = freed.saturating_add(bytes);
                        } else {
                            failed += 1;
                        }
                    }
                    BgUiResult::CleanedLeftoverFiles {
                        removed,
                        freed,
                        failed,
                    }
                }) {
                    self.set_msg(i18n::t("正在后台清理选中的残留临时文件…"), false);
                }
            }
        }
        if !self.dup_companions.is_empty() {
            let mut reveal_dup: Option<std::path::PathBuf> = None;
            let mut unify_idx: Option<usize> = None;
            let dup_wasted: u64 = self
                .dup_companions
                .iter()
                .map(|g| g.file_size.saturating_mul(g.paths.len().saturating_sub(1) as u64))
                .fold(0u64, u64::saturating_add);
            egui::CollapsingHeader::new(
                egui::RichText::new(crate::tf!(
                    "⚠ 重复伴随文件 ({} 组 · 可省 {})",
                    self.dup_companions.len(),
                    fmt_bytes(dup_wasted)
                ))
                .color(theme::WARN),
            )
            .id_salt("library_dup_companions")
            .default_open(true)
            .show(ui, |ui| {
                for (gi, g) in self.dup_companions.iter().enumerate() {
                    ui.group(|ui| {
                        let kind_lbl = if g.kind == "视觉" { i18n::t("视觉") } else { g.kind };
                        let save_bytes = g.file_size.saturating_mul(g.paths.len().saturating_sub(1) as u64);
                        ui.horizontal_wrapped(|ui| {
                            theme::chip(ui, kind_lbl, theme::WARN);
                            ui.label(
                                egui::RichText::new(crate::tf!(
                                    "{} × {} 份（可省 {}）",
                                    fmt_bytes(g.file_size),
                                    g.paths.len(),
                                    fmt_bytes(save_bytes)
                                ))
                                .strong()
                                .size(11.5),
                            );
                            ui.label(
                                egui::RichText::new(crate::tf!("涉及模型：{}", g.models.join("、")))
                                    .weak()
                                    .size(11.0),
                            );
                            if ui
                                .small_button(i18n::t("统一指向首个"))
                                .on_hover_text(i18n::t("将组内所有模型与 Strata JSON 引用统一改为首个保留路径（不会删除磁盘文件）"))
                                .clicked()
                            {
                                unify_idx = Some(gi);
                            }
                        });
                        for (pi, p) in g.paths.iter().enumerate() {
                            ui.horizontal_wrapped(|ui| {
                                if pi == 0 {
                                    theme::chip(ui, i18n::t("保留"), egui::Color32::from_rgb(70, 200, 120));
                                } else {
                                    theme::chip(ui, i18n::t("重复"), th.text_weak);
                                }
                                ui.label(egui::RichText::new(p).monospace().size(11.0));
                                if ui.small_button(i18n::t("打开所在位置")).clicked() {
                                    reveal_dup = Some(std::path::PathBuf::from(p));
                                }
                            });
                        }
                    });
                }
            });
            if let Some(p) = reveal_dup {
                match script::reveal_file(&p) {
                    Ok(m) => self.set_msg(m, false),
                    Err(e) => self.set_msg(e, true),
                }
            }
            if let Some(gi) = unify_idx {
                if let Some(g) = self.dup_companions.get(gi).cloned() {
                    if let Some(canonical) = g.paths.first() {
                        let redundant = &g.paths[1..];
                        let mut updated_models = 0usize;
                        for m in self.model_store.models.iter_mut() {
                            let mut touched = false;
                            for field in [
                                &mut m.mmproj,
                                &mut m.params.shard,
                                &mut m.params.ple_gguf,
                                &mut m.params.ngram,
                            ] {
                                if !field.trim().is_empty()
                                    && redundant.iter().any(|rp| same_model_path(field, rp))
                                {
                                    invalidate_file_exists_cache(field);
                                    invalidate_file_exists_cache(canonical);
                                    *field = canonical.clone();
                                    touched = true;
                                }
                            }
                            if touched {
                                updated_models += 1;
                            }
                        }
                        let mut updated_cfgs = 0usize;
                        for s in &self.scripts {
                            if s.kind != ScriptKind::Strata {
                                continue;
                            }
                            let Some(cp) = s.strata_config.as_deref().map(str::trim).filter(|p| !p.is_empty()) else {
                                continue;
                            };
                            let cfg_path = std::path::Path::new(cp);
                            if matches!(
                                script::repoint_strata_config_companion(
                                    cfg_path,
                                    redundant,
                                    canonical,
                                    same_model_path
                                ),
                                Ok(true)
                            ) {
                                invalidate_strata_cfg_companions_cache(cfg_path);
                                invalidate_script_health_cache(&s.path);
                                updated_cfgs += 1;
                            }
                        }
                        if updated_cfgs > 0 {
                            self.strata_params_num = None;
                            self.detail_strata_cfg_key = None;
                        }
                        self.dup_companions.remove(gi);
                        let models_saved = updated_models == 0 || self.save_models();
                        if (updated_models > 0 || updated_cfgs > 0) && models_saved {
                            if updated_models > 0 {
                                self.edit_key = None;
                            }
                            let cname = std::path::Path::new(canonical)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(canonical);
                            let msg = if updated_models > 0 && updated_cfgs > 0 {
                                crate::tf!(
                                    "已将 {} 个模型与 {} 份 Strata 配置的伴随引用统一指向 {}（未删除原文件，可手动清理多余副本）",
                                    updated_models,
                                    updated_cfgs,
                                    cname
                                )
                            } else if updated_cfgs > 0 {
                                crate::tf!(
                                    "已将 {} 份 Strata 配置的伴随引用统一指向 {}（未删除原文件，可手动清理多余副本）",
                                    updated_cfgs,
                                    cname
                                )
                            } else {
                                crate::tf!(
                                    "已将 {} 个模型的伴随引用统一指向 {}（未删除原文件，可手动清理多余副本）",
                                    updated_models,
                                    cname
                                )
                            };
                            self.set_msg(msg, false);
                        } else if updated_models == 0 && updated_cfgs == 0 {
                            self.set_msg(i18n::t("没有需要更新的模型引用"), false);
                        }
                    }
                }
            }
        }
        if !shared_list.is_empty() {
            let mut reveal_shared: Option<std::path::PathBuf> = None;
            egui::CollapsingHeader::new(crate::tf!("共享伴随文件 ({})", shared_list.len()))
                .id_salt("library_shared_companions")
                .default_open(false)
                .show(ui, |ui| {
                    for sc in &shared_list {
                        ui.horizontal_wrapped(|ui| {
                            theme::chip(ui, sc.kind, egui::Color32::from_rgb(80, 195, 220));
                            let fname = std::path::Path::new(&sc.path)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&sc.path);
                            let sz = file_size_cached(&sc.path);
                            let name_txt = if sz > 0 {
                                format!("{} ({})", fname, fmt_bytes(sz))
                            } else {
                                fname.to_string()
                            };
                            ui.label(egui::RichText::new(name_txt).strong().size(11.5))
                                .on_hover_text(&sc.path);
                            ui.label(
                                egui::RichText::new(crate::tf!(
                                    "被 {} 个模型共享：{}",
                                    sc.models.len(),
                                    sc.models.join("、")
                                ))
                                .weak()
                                .size(11.0),
                            );
                            if ui.small_button(i18n::t("打开所在位置")).clicked() {
                                reveal_shared = Some(std::path::PathBuf::from(&sc.path));
                            }
                        });
                    }
                });
            if let Some(p) = reveal_shared {
                match script::reveal_file(&p) {
                    Ok(m) => self.set_msg(m, false),
                    Err(e) => self.set_msg(e, true),
                }
            }
        }

        // 自动分类筛选栏 + 搜索框
        ui.horizontal_wrapped(|ui| {
            let pills: [(u8, String, usize); 8] = [
                (0, format!("{} ({})", i18n::t("全部"), total_n), total_n),
                (6, format!("★ {} ({})", i18n::t("收藏"), pinned_n), pinned_n),
                (1, format!("llama.cpp ({})", llama_n), llama_n),
                (2, format!("Strata ({})", strata_n), strata_n),
                (3, format!("{} ({})", i18n::t("视觉"), vision_n), vision_n),
                (4, format!("{} ({})", i18n::t("代码"), code_n), code_n),
                (5, format!("{} ({})", i18n::t("推理"), reason_n), reason_n),
                (7, format!("⚠ {} ({})", i18n::t("文件缺失"), missing_n), missing_n),
            ];
            for (fid, label, count) in pills {
                if fid != 0 && count == 0 && self.library_filter != fid {
                    continue;
                }
                if theme::pill(ui, &label, self.library_filter == fid).clicked() {
                    self.library_filter = fid;
                }
            }
            ui.add_space(6.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.library_search)
                    .hint_text(i18n::t("搜索模型名 / 家族 / 量化…"))
                    .desired_width(180.0),
            );
            if !self.library_search.is_empty()
                && ui
                    .small_button("×")
                    .on_hover_text(i18n::t("清空搜索"))
                    .clicked()
            {
                self.library_search.clear();
            }
        });

        // 自定义标签筛选行（仅在模型库存在自定义标签时展示）
        let mut custom_tags: Vec<(String, usize)> = Vec::new();
        for m in &self.model_store.models {
            for tag in &m.tags {
                if let Some(entry) = custom_tags
                    .iter_mut()
                    .find(|(k, _)| k.eq_ignore_ascii_case(tag))
                {
                    entry.1 += 1;
                } else {
                    custom_tags.push((tag.clone(), 1));
                }
            }
        }
        custom_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        if !self.library_tag_filter.is_empty()
            && !custom_tags
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case(&self.library_tag_filter))
        {
            self.library_tag_filter.clear();
        }
        if !custom_tags.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("标签")).weak().size(11.5));
                for (tag, cnt) in &custom_tags {
                    let active = self.library_tag_filter.eq_ignore_ascii_case(tag);
                    let lbl = format!("#{} ({})", tag, cnt);
                    if theme::pill(ui, &lbl, active).clicked() {
                        if active {
                            self.library_tag_filter.clear();
                        } else {
                            self.library_tag_filter = tag.clone();
                        }
                    }
                }
            });
        }

        // 排序栏 + 缺失模型二次确认清理
        if self
            .confirm_prune_missing
            .is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(6))
        {
            self.confirm_prune_missing = None;
        }
        let mut do_prune_missing = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("排序")).weak().size(11.5));
            for (sid, label) in [
                (0u8, i18n::t("默认")),
                (1u8, i18n::t("名称")),
                (2u8, i18n::t("最近使用")),
                (3u8, i18n::t("文件大小")),
                (4u8, i18n::t("引擎")),
            ] {
                if theme::pill(ui, label, self.library_sort == sid).clicked() {
                    self.library_sort = sid;
                }
            }
            if missing_n > 0 {
                ui.add_space(8.0);
                let confirming = self.confirm_prune_missing.is_some();
                let btn = if confirming {
                    egui::Button::new(
                        egui::RichText::new(crate::tf!("确认移除 {} 个缺失模型？", missing_n))
                            .color(theme::ERR)
                            .strong(),
                    )
                    .small()
                } else {
                    egui::Button::new(
                        egui::RichText::new(crate::tf!("清理缺失 ({})", missing_n))
                            .color(theme::ERR),
                    )
                    .small()
                };
                if ui
                    .add(btn)
                    .on_hover_text(i18n::t("连续点击两次，从模型库中移除磁盘上已不存在的条目（不会删除任何文件）"))
                    .clicked()
                {
                    if confirming {
                        do_prune_missing = true;
                        self.confirm_prune_missing = None;
                    } else {
                        self.confirm_prune_missing = Some(std::time::Instant::now());
                    }
                }
            }
        });

        if do_prune_missing {
            let mut removed = 0usize;
            let mut keep: Vec<LlamaModel> = Vec::with_capacity(self.model_store.models.len());
            for (idx, m) in self.model_store.models.iter().enumerate() {
                let (exists, _) = status_all[idx];
                let (mrunning, mloading, _) = self.model_state(m);
                if !exists && !mrunning && !mloading {
                    let mkey = format!("m:{}", m.name);
                    script::clear_launch_pid(&mkey);
                    script::clear_launch_mark(&mkey);
                    script::clear_port_override(&mkey);
                    self.model_states.remove(&m.name);
                    if self.selected == Some(SelectedItem::Model(m.name.clone())) {
                        self.selected = None;
                    }
                    if self
                        .edit_key
                        .as_deref()
                        .is_some_and(|k| k == mkey || k.starts_with(&format!("{}|", mkey)))
                    {
                        self.edit_key = None;
                    }
                    removed += 1;
                } else {
                    keep.push(m.clone());
                }
            }
            if removed > 0 {
                self.model_store.models = keep;
                if self.save_models() {
                    self.set_msg(crate::tf!("已清理 {} 个文件缺失的模型条目", removed), false);
                }
                return;
            }
        }

        ui.add_space(4.0);
        ui.separator();

        // 计算展示顺序：收藏置顶始终排在前面，再按选定排序规则排
        let mut order: Vec<usize> = (0..self.model_store.models.len()).collect();
        order.sort_by(|&a, &b| {
            let ma = &self.model_store.models[a];
            let mb = &self.model_store.models[b];
            mb.pinned
                .cmp(&ma.pinned)
                .then_with(|| match self.library_sort {
                    1 => ma
                        .name
                        .to_ascii_lowercase()
                        .cmp(&mb.name.to_ascii_lowercase()),
                    2 => mb
                        .last_used
                        .cmp(&ma.last_used)
                        .then_with(|| a.cmp(&b)),
                    3 => status_all[b]
                        .1
                        .cmp(&status_all[a].1)
                        .then_with(|| a.cmp(&b)),
                    4 => tags_all[a]
                        .engine
                        .cmp(tags_all[b].engine)
                        .then_with(|| {
                            ma.name
                                .to_ascii_lowercase()
                                .cmp(&mb.name.to_ascii_lowercase())
                        }),
                    _ => a.cmp(&b),
                })
        });

        let q = self.library_search.trim().to_ascii_lowercase();
        let filtered_indices: Vec<usize> = order
            .into_iter()
            .filter(|&idx| {
                let m = &self.model_store.models[idx];
                let tags = &tags_all[idx];
                let (file_exists, _) = status_all[idx];
                let filter_ok = match self.library_filter {
                    1 => tags.engine != "Strata",
                    2 => tags.engine == "Strata",
                    3 => tags.is_vision,
                    4 => tags.is_code,
                    5 => tags.is_reasoning,
                    6 => m.pinned,
                    7 => !file_exists,
                    _ => true,
                };
                if !filter_ok {
                    return false;
                }
                if !self.library_tag_filter.is_empty()
                    && !m
                        .tags
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case(&self.library_tag_filter))
                {
                    return false;
                }
                if !q.is_empty() {
                    let hit = m.name.to_ascii_lowercase().contains(&q)
                        || m.path.to_ascii_lowercase().contains(&q)
                        || m.port.to_ascii_lowercase().contains(&q)
                        || m.note.to_ascii_lowercase().contains(&q)
                        || m.tags.iter().any(|t| t.to_ascii_lowercase().contains(&q))
                        || tags.family.to_ascii_lowercase().contains(&q)
                        || tags.quant.to_ascii_lowercase().contains(&q)
                        || tags.size_tag.to_ascii_lowercase().contains(&q)
                        || tags.engine.to_ascii_lowercase().contains(&q)
                        || tags.category.label().to_ascii_lowercase().contains(&q);
                    if !hit {
                        return false;
                    }
                }
                true
            })
            .collect();

        if self
            .confirm_batch_remove
            .is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(6))
        {
            self.confirm_batch_remove = None;
        }
        if self.library_batch_mode {
            // 清理已不存在于模型库中的选中名
            let valid_names: std::collections::HashSet<&str> = self
                .model_store
                .models
                .iter()
                .map(|m| m.name.as_str())
                .collect();
            self.library_selected
                .retain(|n| valid_names.contains(n.as_str()));
            let sel_n = self.library_selected.len();
            let mut do_sel_all = false;
            let mut do_clear_sel = false;
            let mut do_batch_tag = false;
            let mut do_batch_clear_tags = false;
            let mut batch_engine: Option<&'static str> = None;
            let mut do_batch_repack_ports = false;
            let mut do_batch_rescan_comp = false;
            let mut batch_apply_preset: Option<model_store::TunePreset> = None;
            let mut do_batch_remove = false;
            let presets_snap: Vec<model_store::TunePreset> = self.model_store.presets.clone();
            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(crate::tf!("已选 {} 个", sel_n))
                            .strong()
                            .color(theme::ACCENT),
                    );
                    if ui.small_button(i18n::t("全选当前")).clicked() {
                        do_sel_all = true;
                    }
                    if sel_n > 0 && ui.small_button(i18n::t("清空选择")).clicked() {
                        do_clear_sel = true;
                    }
                    ui.separator();
                    ui.add(
                        egui::TextEdit::singleline(&mut self.batch_tag_buf)
                            .desired_width(130.0)
                            .hint_text(i18n::t("输入标签…")),
                    );
                    if ui
                        .add_enabled(
                            sel_n > 0 && !self.batch_tag_buf.trim().is_empty(),
                            egui::Button::new(i18n::t("批量加标签")).small(),
                        )
                        .clicked()
                    {
                        do_batch_tag = true;
                    }
                    if ui
                        .add_enabled(sel_n > 0, egui::Button::new(i18n::t("批量清标签")).small())
                        .on_hover_text(i18n::t("清空所选模型的全部自定义标签"))
                        .clicked()
                    {
                        do_batch_clear_tags = true;
                    }
                    ui.separator();
                    if ui
                        .add_enabled(sel_n > 0, egui::Button::new(i18n::t("设为自动")).small())
                        .clicked()
                    {
                        batch_engine = Some("");
                    }
                    if ui
                        .add_enabled(sel_n > 0, egui::Button::new("llama.cpp").small())
                        .clicked()
                    {
                        batch_engine = Some("llama");
                    }
                    if ui
                        .add_enabled(sel_n > 0, egui::Button::new("Strata").small())
                        .clicked()
                    {
                        batch_engine = Some("strata");
                    }
                    if ui
                        .add_enabled(sel_n > 0, egui::Button::new(i18n::t("重排端口")).small())
                        .on_hover_text(i18n::t("为所选非运行中模型重新分配不冲突的连续端口"))
                        .clicked()
                    {
                        do_batch_repack_ports = true;
                    }
                    if ui
                        .add_enabled(sel_n > 0, egui::Button::new(i18n::t("批量重扫伴随")).small())
                        .on_hover_text(i18n::t("仅对所选模型重扫同目录视觉与伴随分片（mmproj / --shard / PLE / N-gram）并清理失效引用"))
                        .clicked()
                    {
                        do_batch_rescan_comp = true;
                    }
                    if sel_n > 0 && !presets_snap.is_empty() {
                        ui.menu_button(i18n::t("批量套用预设"), |ui| {
                            for pr in &presets_snap {
                                let eng_lbl = if pr.engine == "strata" { "Strata" } else { "llama" };
                                if ui.button(format!("{} [{}]", pr.name, eng_lbl)).clicked() {
                                    batch_apply_preset = Some(pr.clone());
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                    let confirming_rem = self.confirm_batch_remove.is_some();
                    let rem_btn = if confirming_rem {
                        egui::Button::new(
                            egui::RichText::new(crate::tf!("确认移除 {} 个？", sel_n))
                                .color(theme::ERR)
                                .strong(),
                        )
                        .small()
                    } else {
                        egui::Button::new(
                            egui::RichText::new(i18n::t("批量移除")).color(theme::ERR),
                        )
                        .small()
                    };
                    if ui.add_enabled(sel_n > 0, rem_btn).clicked() {
                        if confirming_rem {
                            do_batch_remove = true;
                            self.confirm_batch_remove = None;
                        } else {
                            self.confirm_batch_remove = Some(std::time::Instant::now());
                        }
                    }
                });
            });
            if do_sel_all {
                for &idx in &filtered_indices {
                    self.library_selected
                        .insert(self.model_store.models[idx].name.clone());
                }
            }
            if do_clear_sel {
                self.library_selected.clear();
                self.confirm_batch_remove = None;
            }
            if do_batch_tag {
                let new_tags = parse_tags_input(&self.batch_tag_buf);
                if !new_tags.is_empty() {
                    let mut updated = 0usize;
                    for m in self.model_store.models.iter_mut() {
                        if self.library_selected.contains(&m.name) {
                            for t in &new_tags {
                                if !m.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) && m.tags.len() < 10 {
                                    m.tags.push(t.clone());
                                }
                            }
                            updated += 1;
                        }
                    }
                    if updated > 0 && self.save_models() {
                        self.edit_key = None;
                        self.batch_tag_buf.clear();
                        self.set_msg(crate::tf!("已为 {} 个模型添加标签", updated), false);
                    }
                }
            }
            if do_batch_clear_tags {
                let mut updated = 0usize;
                for m in self.model_store.models.iter_mut() {
                    if self.library_selected.contains(&m.name) && !m.tags.is_empty() {
                        m.tags.clear();
                        updated += 1;
                    }
                }
                if updated > 0 && self.save_models() {
                    self.edit_key = None;
                    self.set_msg(crate::tf!("已清空 {} 个模型的自定义标签", updated), false);
                } else if updated == 0 {
                    self.set_msg(i18n::t("所选模型没有自定义标签"), false);
                }
            }
            if let Some(eng) = batch_engine {
                let mut updated = 0usize;
                for m in self.model_store.models.iter_mut() {
                    if self.library_selected.contains(&m.name) {
                        m.engine = eng.to_string();
                        updated += 1;
                    }
                }
                if updated > 0 && self.save_models() {
                    self.edit_key = None;
                    self.set_msg(crate::tf!("已批量更新 {} 个模型的引擎设置", updated), false);
                }
            }
            if do_batch_repack_ports {
                let active_names: std::collections::HashSet<String> = self
                    .model_store
                    .models
                    .iter()
                    .filter(|m| {
                        let (r, l, _) = self.model_state(m);
                        r || l
                    })
                    .map(|m| m.name.clone())
                    .collect();
                let mut used_ports: std::collections::HashSet<String> = self
                    .scripts
                    .iter()
                    .map(|s| s.port.clone())
                    .collect();
                used_ports.insert(self.config.lan_port_chat.trim().to_string());
                used_ports.insert(self.config.lan_port_draw.trim().to_string());
                for m in &self.model_store.models {
                    if !self.library_selected.contains(&m.name) || active_names.contains(&m.name) {
                        used_ports.insert(m.port.clone());
                    }
                }
                let mut updated = 0usize;
                for m in self.model_store.models.iter_mut() {
                    if self.library_selected.contains(&m.name) && !active_names.contains(&m.name) {
                        let is_s = script::resolve_engine(m) == "strata";
                        let mut p = if is_s { 8192u16 } else { 8092u16 };
                        while p < u16::MAX && used_ports.contains(&p.to_string()) {
                            p += 1;
                        }
                        let ps = p.to_string();
                        used_ports.insert(ps.clone());
                        m.port = ps;
                        updated += 1;
                    }
                }
                if updated > 0 && self.save_models() {
                    self.edit_key = None;
                    self.set_msg(crate::tf!("已为 {} 个模型重排端口", updated), false);
                }
            }
            if let Some(preset) = batch_apply_preset {
                let mut applied = 0usize;
                let mut skipped = 0usize;
                for m in self.model_store.models.iter_mut() {
                    if !self.library_selected.contains(&m.name) {
                        continue;
                    }
                    let eng = script::resolve_engine(m);
                    if eng != preset.engine {
                        skipped += 1;
                        continue;
                    }
                    let mut np = preset.params.clone();
                    if np.shard.trim().is_empty() {
                        np.shard = m.params.shard.clone();
                    }
                    if np.ple_gguf.trim().is_empty() {
                        np.ple_gguf = m.params.ple_gguf.clone();
                    }
                    if np.ngram.trim().is_empty() {
                        np.ngram = m.params.ngram.clone();
                    }
                    m.params = np;
                    applied += 1;
                }
                if applied > 0 && self.save_models() {
                    self.edit_key = None;
                    let msg = if skipped > 0 {
                        crate::tf!(
                            "已为 {} 个模型套用预设「{}」（跳过 {} 个不同引擎模型）",
                            applied,
                            preset.name,
                            skipped
                        )
                    } else {
                        crate::tf!("已为 {} 个模型套用预设「{}」", applied, preset.name)
                    };
                    self.set_msg(msg, false);
                } else if applied == 0 {
                    self.set_msg(i18n::t("所选模型与该预设的引擎不匹配"), true);
                }
            }
            if do_batch_rescan_comp {
                let mut linked = 0usize;
                let mut cleared = 0usize;
                let mut comp_linked = 0usize;
                for m in self.model_store.models.iter_mut() {
                    if self.library_selected.contains(&m.name) {
                        let (l, c, cl) = rescan_model_companions(m);
                        linked += l;
                        cleared += c;
                        comp_linked += cl;
                    }
                }
                if (linked > 0 || cleared > 0 || comp_linked > 0) && self.save_models() {
                    self.edit_key = None;
                    self.set_msg(
                        crate::tf!(
                            "已关联 {} 个视觉文件、{} 个伴随分片，并清理 {} 条失效引用",
                            linked,
                            comp_linked,
                            cleared
                        ),
                        false,
                    );
                } else if linked == 0 && cleared == 0 && comp_linked == 0 {
                    self.set_msg(i18n::t("所选模型未发现新的伴随或视觉文件"), false);
                }
            }
            if do_batch_remove {
                let mut removed = 0usize;
                let mut keep = Vec::with_capacity(self.model_store.models.len());
                for m in self.model_store.models.iter() {
                    let (r, l, _) = self.model_state(m);
                    if self.library_selected.contains(&m.name) && !r && !l {
                        let mkey = format!("m:{}", m.name);
                        script::clear_launch_pid(&mkey);
                        script::clear_launch_mark(&mkey);
                        script::clear_port_override(&mkey);
                        self.model_states.remove(&m.name);
                        if self.selected == Some(SelectedItem::Model(m.name.clone())) {
                            self.selected = None;
                        }
                        if self
                            .edit_key
                            .as_deref()
                            .is_some_and(|k| k == mkey || k.starts_with(&format!("{}|", mkey)))
                        {
                            self.edit_key = None;
                        }
                        removed += 1;
                    } else {
                        keep.push(m.clone());
                    }
                }
                if removed > 0 {
                    self.model_store.models = keep;
                    self.library_selected.clear();
                    if self.save_models() {
                        self.set_msg(crate::tf!("已批量移除 {} 个模型（不删除磁盘文件）", removed), false);
                    }
                }
                return;
            }
        }

        let total_vram_gb = parse_total_vram_gb(&self.status.vram);
        let mut action_idx: Option<(usize, &'static str)> = None;
        let mut shown = 0usize;

        egui::ScrollArea::vertical()
            .id_salt("library_models_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for &idx in &filtered_indices {
                    let m = &self.model_store.models[idx];
                    let tags = &tags_all[idx];
                    let (file_exists, eff_size) = status_all[idx];
                    shown += 1;

                    let (mrunning, mloading, _) = self.model_state(m);
                    let mactive = mrunning || mloading;
                    let is_strata = tags.engine == "Strata";
                    ui.group(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            if self.library_batch_mode {
                                let mut checked = self.library_selected.contains(&m.name);
                                if ui.checkbox(&mut checked, "").changed() {
                                    if checked {
                                        self.library_selected.insert(m.name.clone());
                                    } else {
                                        self.library_selected.remove(&m.name);
                                    }
                                }
                            }
                            let star_lbl = if m.pinned { "★" } else { "☆" };
                            let star_color = if m.pinned { theme::WARN } else { th.text_weak };
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(star_lbl).color(star_color).size(13.0),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text(if m.pinned {
                                    i18n::t("取消收藏置顶")
                                } else {
                                    i18n::t("星标收藏置顶")
                                })
                                .clicked()
                            {
                                action_idx = Some((idx, "pin"));
                            }
                            if ui
                                .add(
                                    egui::Label::new(egui::RichText::new(&m.name).strong())
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text(i18n::t("点击查看详情"))
                                .clicked()
                            {
                                action_idx = Some((idx, "detail"));
                            }
                            ui.label(egui::RichText::new(format!(":{}", m.port)).weak());
                            // 自动分类徽标
                            let eng_color = if is_strata {
                                egui::Color32::from_rgb(190, 145, 255)
                            } else {
                                egui::Color32::from_rgb(120, 170, 255)
                            };
                            theme::chip(ui, tags.engine, eng_color);
                            theme::chip(ui, tags.category.label(), tags.category.color());
                            if !tags.family.is_empty() {
                                theme::chip(ui, &tags.family, th.text_weak);
                            }
                            let gguf_fallback = if (tags.size_tag.is_empty() || tags.quant.is_empty())
                                && file_exists
                                && !script::is_strata_file(&m.path)
                            {
                                gguf_meta_cached(ui.ctx(), &m.path)
                            } else {
                                None
                            };
                            let eff_size_tag = if !tags.size_tag.is_empty() {
                                tags.size_tag.as_str()
                            } else {
                                gguf_fallback
                                    .as_ref()
                                    .map(|g| g.size_label.as_str())
                                    .unwrap_or("")
                            };
                            let eff_quant = if !tags.quant.is_empty() {
                                tags.quant.as_str()
                            } else {
                                gguf_fallback
                                    .as_ref()
                                    .and_then(|g| g.quant_name())
                                    .unwrap_or("")
                            };
                            if !eff_size_tag.is_empty() {
                                theme::chip(ui, eff_size_tag, th.text_weak);
                            }
                            if !eff_quant.is_empty() {
                                theme::chip(ui, eff_quant, th.text_weak);
                            }
                            if eff_size > 0 {
                                theme::chip(ui, &fmt_bytes(eff_size), th.text_weak);
                                if let Some(total_gb) = total_vram_gb {
                                    if let Some((fit, est_gb)) = estimate_model_fit(
                                        eff_size,
                                        total_gb,
                                        cfg!(target_os = "macos"),
                                    ) {
                                        theme::chip(ui, fit.label(), fit.color()).on_hover_text(
                                            crate::tf!(
                                                "预计显存占用约 {} GB / 本机 {} GB",
                                                format!("{:.1}", est_gb),
                                                format!("{:.1}", total_gb)
                                            ),
                                        );
                                    }
                                }
                            }
                            for utag in &m.tags {
                                theme::chip(ui, &format!("#{}", utag), theme::ACCENT);
                            }
                            if !file_exists {
                                theme::chip(ui, i18n::t("⚠ 文件缺失"), theme::ERR);
                            } else if let Some(st) = model_shard_status_cached(ui.ctx(), &m.path) {
                                if !st.missing.is_empty() {
                                    if st.missing.len() == 1 && model_has_external_shard(m) {
                                        theme::chip(
                                            ui,
                                            i18n::t("--shard 已挂载 ✓"),
                                            egui::Color32::from_rgb(80, 200, 120),
                                        )
                                        .on_hover_text(&m.params.shard);
                                    } else {
                                        theme::chip(
                                            ui,
                                            &crate::tf!("⚠ 缺分片 ({}/{})", st.present, st.total),
                                            theme::ERR,
                                        )
                                        .on_hover_text(crate::tf!(
                                            "缺少分片：{}",
                                            format_missing_shards(&st.missing)
                                        ));
                                    }
                                }
                            }
                            if mrunning {
                                ui.label(
                                    egui::RichText::new(i18n::t("运行中"))
                                        .color(egui::Color32::from_rgb(70, 200, 120))
                                        .size(11.0),
                                );
                            } else if mloading {
                                ui.label(
                                    egui::RichText::new(i18n::t("加载中…"))
                                        .color(egui::Color32::from_rgb(230, 180, 60))
                                        .size(11.0),
                                );
                            }
                        });
                        ui.label(
                            egui::RichText::new(&m.path)
                                .color(if file_exists { th.text_weak } else { theme::ERR })
                                .size(11.0),
                        );

                        // 视觉状态（同时支持 llama.cpp .gguf 与 Strata .strata/.gguf 同目录自动识别、手动指定与缺失告警）
                        let vision_supported =
                            !m.mmproj.is_empty() || (file_exists && has_mmproj_cached(ui.ctx(), &m.path));
                        let vision_text = if !m.mmproj.is_empty() {
                            let vname = std::path::Path::new(&m.mmproj)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("");
                            if file_exists_cached(&m.mmproj) {
                                egui::RichText::new(crate::tf!("视觉 ✓ ({})", vname))
                                    .color(egui::Color32::from_rgb(80, 200, 120))
                            } else {
                                egui::RichText::new(crate::tf!("⚠ 视觉文件缺失 ({})", vname))
                                    .color(theme::ERR)
                            }
                        } else if vision_supported {
                            egui::RichText::new(i18n::t("视觉（检测到同目录文件，可一键关联）"))
                                .color(egui::Color32::from_rgb(120, 170, 255))
                        } else {
                            egui::RichText::new(i18n::t("未关联视觉文件")).weak()
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(vision_text.size(11.0));
                            if !m.mmproj.trim().is_empty() {
                                let vk = fast_path_key(&m.mmproj);
                                if let Some(sharers) = shared_map.get(&vk) {
                                    theme::chip(
                                        ui,
                                        &crate::tf!("共享 ×{}", sharers.len()),
                                        egui::Color32::from_rgb(80, 195, 220),
                                    )
                                    .on_hover_text(crate::tf!(
                                        "被 {} 个模型共享：{}",
                                        sharers.len(),
                                        sharers.join("、")
                                    ));
                                }
                            }
                        });

                        // 同目录 Qwen4 / Strata 伴随组件（PLE / MTP / DFlash2 / N-gram / Tokenizer）
                        if file_exists {
                            let comps = &comps_all[idx];
                            if !comps.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    let comp_color = egui::Color32::from_rgb(130, 195, 255);
                                    for (lbl, opt) in [
                                        ("PLE ✓", comps.ple_gguf.as_deref()),
                                        ("MTP ✓", comps.mtp.as_deref()),
                                        ("DFlash2 ✓", comps.dflash.as_deref()),
                                        ("N-gram ✓", comps.ngram.as_deref()),
                                        ("Tokenizer ✓", comps.tokenizer.as_deref()),
                                    ] {
                                        if let Some(p) = opt {
                                            let key = fast_path_key(p);
                                            if let Some(sharers) = shared_map.get(&key) {
                                                let chip_lbl = format!("{} ×{}", lbl, sharers.len());
                                                let tip = format!(
                                                    "{}\n{}",
                                                    p,
                                                    crate::tf!(
                                                        "被 {} 个模型共享：{}",
                                                        sharers.len(),
                                                        sharers.join("、")
                                                    )
                                                );
                                                theme::chip(ui, &chip_lbl, egui::Color32::from_rgb(80, 195, 220))
                                                    .on_hover_text(tip);
                                            } else {
                                                theme::chip(ui, lbl, comp_color).on_hover_text(p);
                                            }
                                        }
                                    }
                                });
                            }
                        }

                        // 参数摘要（按引擎展示对应参数）
                        let p = &m.params;
                        let summary = if is_strata {
                            let mut s = format!(
                                "strata · ctx={} kv={} parallel={}",
                                if p.ctx.is_empty() { "128k" } else { &p.ctx },
                                if p.kv.is_empty() { "auto" } else { &p.kv },
                                if p.parallel.is_empty() { "auto" } else { &p.parallel },
                            );
                            if !p.turbo.trim().is_empty() {
                                s.push_str(&format!(" --{}", p.turbo.trim()));
                            }
                            s
                        } else {
                            let mut s = format!(
                                "ngl={} fa={} ctx={} threads={}",
                                if p.ngl.is_empty() { "-" } else { &p.ngl },
                                if p.fa.is_empty() { "-" } else { &p.fa },
                                if p.ctx.is_empty() { "-" } else { &p.ctx },
                                if p.threads.is_empty() { "-" } else { &p.threads },
                            );
                            if !p.shard.trim().is_empty() {
                                s.push_str(" --shard");
                            }
                            if !p.spec_type.trim().is_empty() {
                                s.push_str(&format!(" spec={}", p.spec_type.trim()));
                            }
                            s
                        };
                        ui.label(egui::RichText::new(summary).weak().size(11.0));

                        let action_busy = self.switch_busy.load(std::sync::atomic::Ordering::SeqCst);
                        let tune_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst);
                        let can_start = file_exists && (is_strata || !llama_dir.is_empty());
                        ui.horizontal_wrapped(|ui| {
                            if !file_exists
                                && ui
                                    .add_enabled(
                                        !picking && !mactive,
                                        egui::Button::new(
                                            egui::RichText::new(i18n::t("重新定位"))
                                                .color(theme::WARN),
                                        ),
                                    )
                                    .on_hover_text(i18n::t("原文件已移动或删除，点击重新指定模型文件并保留原有调参"))
                                    .clicked()
                            {
                                action_idx = Some((idx, "relocate"));
                            }
                            if can_start
                                && ui
                                    .add_enabled(
                                        !mactive && !action_busy,
                                        egui::Button::new(i18n::t("▶ 启动")),
                                    )
                                    .clicked()
                            {
                                action_idx = Some((idx, "start"));
                            }
                            if ui
                                .add_enabled(mactive && !action_busy, egui::Button::new(i18n::t("停止")))
                                .clicked()
                            {
                                action_idx = Some((idx, "stop"));
                            }
                            if file_exists
                                && !llama_dir.is_empty()
                                && !is_strata
                                && ui
                                    .add_enabled(
                                        !mactive && !tune_busy,
                                        egui::Button::new(i18n::t("自动调优")),
                                    )
                                    .clicked()
                            {
                                action_idx = Some((idx, "tune"));
                            }
                            // 视觉按钮：llama.cpp 与 Strata 均可一键关联同目录或浏览任意目录 .gguf/.strata 视觉文件
                            let vbtn_lbl = if !m.mmproj.is_empty() {
                                i18n::t("更换视觉")
                            } else {
                                i18n::t("添加视觉")
                            };
                            let tip = if !m.mmproj.is_empty() {
                                m.mmproj.clone()
                            } else if vision_supported {
                                i18n::t("检测到同目录视觉文件，点击立即关联").to_string()
                            } else {
                                i18n::t("点击浏览任意目录下的 .gguf / .strata 视觉投影文件")
                                    .to_string()
                            };
                            if ui
                                .add_enabled(!picking, egui::Button::new(vbtn_lbl))
                                .on_hover_text(tip)
                                .clicked()
                            {
                                action_idx = Some((idx, "add_vision"));
                            }
                            if ui
                                .button(i18n::t("导出为脚本"))
                                .on_hover_text(i18n::t("从模型库生成独立的 .bat/.sh 启动脚本（含完整元数据与参数）"))
                                .clicked()
                            {
                                action_idx = Some((idx, "export_script"));
                            }
                            if ui.button(i18n::t("查看详情")).clicked() {
                                action_idx = Some((idx, "detail"));
                            }
                            if ui
                                .add_enabled(
                                    !mactive && !tune_busy && !action_busy,
                                    egui::Button::new(i18n::t("删除")),
                                )
                                .clicked()
                            {
                                action_idx = Some((idx, "delete"));
                            }
                        });
                    });
                    ui.add_space(6.0);
                }

                if shown == 0 {
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new(i18n::t("当前筛选条件下没有匹配的模型"))
                            .weak()
                            .size(12.0),
                    );
                }
            });

        // 处理动作
        if let Some((i, act)) = action_idx {
            let m = self.model_store.models[i].clone();
            match act {
                "pin" => {
                    if let Some(entry) = self.model_store.models.get_mut(i) {
                        entry.pinned = !entry.pinned;
                        let now_pinned = entry.pinned;
                        let name = entry.name.clone();
                        if self.save_models() {
                            let msg = if now_pinned {
                                crate::tf!("已收藏置顶 {}", name)
                            } else {
                                crate::tf!("已取消收藏 {}", name)
                            };
                            self.set_msg(msg, false);
                        }
                    }
                }
                "relocate" => {
                    let model_name = m.name.clone();
                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedModelRelocate {
                        model_name,
                        path: pick_gguf_file(),
                    });
                }
                "start" => {
                    self.spawn_model_start(ui.ctx(), llama_dir.clone(), m);
                }
                "stop" => {
                    self.spawn_model_stop(ui.ctx(), m);
                }
                "tune" => {
                    if self.spawn_auto_tune(
                        ui.ctx(),
                        llama_dir.clone(),
                        m.path.clone(),
                        m.name.clone(),
                    ) {
                        self.set_msg(
                            crate::tf!("正在对 {} 调优（约 1~3 分钟）…", m.name),
                            false,
                        );
                    }
                }
                "export_script" => {
                    self.export_model_script_action(&m);
                }
                "detail" => {
                    self.selected = Some(SelectedItem::Model(m.name.clone()));
                    self.tab = Tab::Detail;
                    self.refresh_selected_log();
                }
                "delete" => {
                    if self.selected == Some(SelectedItem::Model(m.name.clone())) {
                        self.selected = None;
                    }
                    let mkey = format!("m:{}", m.name);
                    script::clear_launch_pid(&mkey);
                    script::clear_launch_mark(&mkey);
                    script::clear_port_override(&mkey);
                    self.model_states.remove(&m.name);
                    if self
                        .edit_key
                        .as_deref()
                        .is_some_and(|k| k == mkey || k.starts_with(&format!("{}|", mkey)))
                    {
                        self.edit_key = None;
                    }
                    self.model_store.remove(&m.name);
                    if self.save_models() {
                        self.set_msg(crate::tf!("已删除 {}", m.name), false);
                    }
                }
                "add_vision" => {
                    // 未关联或旧视觉已缺失且同目录有视觉文件时一键关联；否则弹出文件选择器允许指定任意目录下的 .gguf/.strata 视觉文件
                    let mm_missing = !m.mmproj.is_empty() && !file_exists_cached(&m.mmproj);
                    if m.mmproj.is_empty() || mm_missing {
                        if let Some(mmproj) = script::find_mmproj(&m.path) {
                            if let Some(existing) =
                                self.model_store.models.iter_mut().find(|x| x.name == m.name)
                            {
                                invalidate_file_exists_cache(&existing.mmproj);
                                invalidate_file_exists_cache(&mmproj);
                                existing.mmproj = mmproj.clone();
                                if self.save_models() {
                                    self.edit_key = None;
                                    self.set_msg(
                                        crate::tf!("已为 {} 添加视觉：{}", m.name, mmproj),
                                        false,
                                    );
                                }
                            }
                        } else {
                            let model_name = m.name.clone();
                            self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForModel {
                                model_name,
                                path: pick_mmproj_file(),
                            });
                        }
                    } else {
                        let model_name = m.name.clone();
                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForModel {
                            model_name,
                            path: pick_mmproj_file(),
                        });
                    }
                }
                _ => {}
            }
        }
    }
}

/// 零磁盘 IO 的路径归一化键（供 UI 每帧统计共享伴随文件使用，避免 `canonicalize` 阻塞界面）。
fn fast_path_key(p: &str) -> String {
    let s = p.trim();
    let cleaned = s
        .strip_prefix(r"\\?\")
        .unwrap_or(s)
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        cleaned.to_ascii_lowercase()
    } else {
        cleaned
    }
}

/// 内容完全一致的重复伴随文件组（如不同目录下的 mmproj-BF16.gguf 与 mmproj-Qwen4-35B-A3B-BF16.gguf）。
#[derive(Clone, Debug)]
pub(crate) struct DuplicateCompanionGroup {
    pub(crate) kind: &'static str,
    pub(crate) file_size: u64,
    pub(crate) paths: Vec<String>,
    pub(crate) models: Vec<String>,
}

/// 读取文件头部 64 KiB + 尾部 64 KiB 作为轻量内容指纹（零新增依赖，毫秒级完成）。
fn file_head_tail_fingerprint(p: &std::path::Path, size: u64) -> Option<(Vec<u8>, Vec<u8>)> {
    use std::io::{Read, Seek, SeekFrom};
    const CHUNK: usize = 64 * 1024;
    let mut f = std::fs::File::open(p).ok()?;
    let head_len = size.min(CHUNK as u64) as usize;
    let mut head = vec![0u8; head_len];
    f.read_exact(&mut head).ok()?;
    let tail = if size > CHUNK as u64 {
        f.seek(SeekFrom::Start(size - CHUNK as u64)).ok()?;
        let mut buf = vec![0u8; CHUNK];
        f.read_exact(&mut buf).ok()?;
        buf
    } else {
        Vec::new()
    };
    Some((head, tail))
}

/// 后台检测内容完全一致但路径不同的重复伴随文件组（按文件大小 + 首尾 64 KiB 指纹精确匹配）。
pub(crate) fn detect_duplicate_companions(
    entries: Vec<(&'static str, String, String)>,
) -> Vec<DuplicateCompanionGroup> {
    use std::collections::HashMap;
    type UniqueEntry = (&'static str, String, Vec<String>);
    let mut unique: HashMap<String, UniqueEntry> = HashMap::new();
    for (kind, path, model_name) in entries {
        let p = path.trim();
        if p.is_empty() {
            continue;
        }
        let key = normalized_path_key(p);
        let e = unique
            .entry(key)
            .or_insert_with(|| (kind, p.to_string(), Vec::new()));
        if !e.2.iter().any(|n| n == &model_name) {
            e.2.push(model_name);
        }
    }
    let mut by_size: HashMap<u64, Vec<UniqueEntry>> = HashMap::new();
    for (_, item) in unique {
        let Ok(meta) = std::fs::metadata(&item.1) else {
            continue;
        };
        if meta.is_file() && meta.len() > 0 {
            by_size.entry(meta.len()).or_default().push(item);
        }
    }
    let mut groups: Vec<DuplicateCompanionGroup> = Vec::new();
    for (size, items) in by_size {
        if items.len() < 2 {
            continue;
        }
        let mut by_fp: HashMap<(Vec<u8>, Vec<u8>), Vec<UniqueEntry>> = HashMap::new();
        for item in items {
            if let Some(fp) = file_head_tail_fingerprint(std::path::Path::new(&item.1), size) {
                by_fp.entry(fp).or_default().push(item);
            }
        }
        for (_, mut dup_items) in by_fp {
            if dup_items.len() < 2 {
                continue;
            }
            dup_items.sort_by(|a, b| {
                b.2.len()
                    .cmp(&a.2.len())
                    .then_with(|| a.1.len().cmp(&b.1.len()))
                    .then_with(|| a.1.cmp(&b.1))
            });
            let kind = dup_items[0].0;
            let mut paths = Vec::with_capacity(dup_items.len());
            let mut models: Vec<String> = Vec::new();
            for (_, p, ms) in dup_items {
                paths.push(p);
                for mn in ms {
                    if !models.iter().any(|x| x == &mn) {
                        models.push(mn);
                    }
                }
            }
            groups.push(DuplicateCompanionGroup {
                kind,
                file_size: size,
                paths,
                models,
            });
        }
    }
    groups.sort_by(|a, b| {
        let wa = a.file_size.saturating_mul(a.paths.len().saturating_sub(1) as u64);
        let wb = b.file_size.saturating_mul(b.paths.len().saturating_sub(1) as u64);
        wb.cmp(&wa).then_with(|| a.paths.cmp(&b.paths))
    });
    groups
}

/// 被多个模型共享的伴随文件摘要（视觉 / MTP / DFlash2 / 分片 / PLE / N-gram）。
struct SharedCompanion {
    kind: &'static str,
    path: String,
    models: Vec<String>,
}

/// 统计被 2 个及以上模型共享的伴随文件，返回 `(共享列表, 归一化路径 -> 共享模型名列表)`。
fn collect_shared_companions(
    models: &[LlamaModel],
    comps_all: &[script::ModelCompanions],
) -> (Vec<SharedCompanion>, std::collections::HashMap<String, Vec<String>>) {
    use std::collections::HashMap;
    let mut groups: HashMap<String, (&'static str, String, Vec<String>)> = HashMap::new();
    let mut record = |kind: &'static str, raw_path: &str, model_name: &str| {
        let p = raw_path.trim();
        if p.is_empty() {
            return;
        }
        let key = fast_path_key(p);
        let entry = groups
            .entry(key)
            .or_insert_with(|| (kind, p.to_string(), Vec::new()));
        if !entry.2.iter().any(|n| n == model_name) {
            entry.2.push(model_name.to_string());
        }
    };
    for (idx, m) in models.iter().enumerate() {
        record(i18n::t("视觉"), &m.mmproj, &m.name);
        record("--shard", &m.params.shard, &m.name);
        record("PLE", &m.params.ple_gguf, &m.name);
        record("N-gram", &m.params.ngram, &m.name);
        if let Some(c) = comps_all.get(idx) {
            if let Some(ref p) = c.mtp {
                record("MTP", p, &m.name);
            }
            if let Some(ref p) = c.dflash {
                record("DFlash2", p, &m.name);
            }
            if let Some(ref p) = c.ple_gguf {
                record("PLE", p, &m.name);
            }
            if let Some(ref p) = c.ngram {
                record("N-gram", p, &m.name);
            }
        }
    }
    let mut list: Vec<SharedCompanion> = Vec::new();
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for (key, (kind, path, names)) in groups {
        if names.len() >= 2 {
            map.insert(key, names.clone());
            list.push(SharedCompanion {
                kind,
                path,
                models: names,
            });
        }
    }
    list.sort_by(|a, b| b.models.len().cmp(&a.models.len()).then_with(|| a.path.cmp(&b.path)));
    (list, map)
}

/// 重扫单个模型同目录及子目录的视觉与伴随权重（mmproj / --shard / --ple-gguf / --ngram），
/// 返回 `(新关联视觉数, 清理失效引用数, 新关联伴随文件数)`。
fn rescan_model_companions(entry: &mut LlamaModel) -> (usize, usize, usize) {
    let mut linked = 0usize;
    let mut cleared = 0usize;
    let mut comp_linked = 0usize;
    let mm_missing = !entry.mmproj.trim().is_empty() && !file_exists_cached(&entry.mmproj);
    if entry.mmproj.trim().is_empty() || mm_missing {
        if let Some(found) = script::find_mmproj(&entry.path) {
            invalidate_file_exists_cache(&entry.mmproj);
            invalidate_file_exists_cache(&found);
            entry.mmproj = found;
            linked += 1;
        } else if mm_missing {
            invalidate_file_exists_cache(&entry.mmproj);
            entry.mmproj.clear();
            cleared += 1;
        }
    }
    let is_strata = script::resolve_engine(entry) == "strata";
    let comps = script::find_model_companions(&entry.path);
    if is_strata {
        let ple_missing = !entry.params.ple_gguf.trim().is_empty()
            && !file_exists_cached(&entry.params.ple_gguf);
        if entry.params.ple_gguf.trim().is_empty() || ple_missing {
            if let Some(v) = comps.ple_gguf {
                invalidate_file_exists_cache(&entry.params.ple_gguf);
                invalidate_file_exists_cache(&v);
                entry.params.ple_gguf = v;
                comp_linked += 1;
            } else if ple_missing {
                invalidate_file_exists_cache(&entry.params.ple_gguf);
                entry.params.ple_gguf.clear();
                cleared += 1;
            }
        }
        let ng_missing = !entry.params.ngram.trim().is_empty()
            && !file_exists_cached(&entry.params.ngram);
        if entry.params.ngram.trim().is_empty() || ng_missing {
            if let Some(v) = comps.ngram {
                invalidate_file_exists_cache(&entry.params.ngram);
                invalidate_file_exists_cache(&v);
                entry.params.ngram = v;
                comp_linked += 1;
            } else if ng_missing {
                invalidate_file_exists_cache(&entry.params.ngram);
                entry.params.ngram.clear();
                cleared += 1;
            }
        }
    } else {
        let sh_missing = !entry.params.shard.trim().is_empty()
            && !file_exists_cached(&entry.params.shard);
        if entry.params.shard.trim().is_empty() || sh_missing {
            if let Some(v) = comps.ngram {
                invalidate_file_exists_cache(&entry.params.shard);
                invalidate_file_exists_cache(&v);
                entry.params.shard = v;
                comp_linked += 1;
            } else if sh_missing {
                invalidate_file_exists_cache(&entry.params.shard);
                entry.params.shard.clear();
                cleared += 1;
            }
        }
    }
    (linked, cleared, comp_linked)
}

/// 格式化预计剩余时间（如 `02:15` 或 `1:05:30`）。
fn fmt_eta(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

/// 后台缓存目录存在性（8 秒 TTL），避免「常用模型目录」展开时每帧在 UI 线程同步 stat 磁盘。
fn dir_exists_cached(ctx: &egui::Context, dir: &str) -> bool {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let mut cached = true;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((t, v)) = g.get(dir) {
            cached = *v;
            if now.duration_since(*t) < Duration::from_secs(8) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(dir.to_string()))
            .unwrap_or(false);
        if start {
            let owned = dir.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let ok = std::path::Path::new(&owned).is_dir();
                let ts = Instant::now();
                if let Ok(mut g) = cell.lock() {
                    if g.len() > 128 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(owned.clone(), (ts, ok));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

type CommonDirsEntry = (std::time::Instant, Vec<String>, Vec<String>);
static COMMON_DIRS_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<CommonDirsEntry>>> =
    std::sync::OnceLock::new();
static COMMON_DIRS_BUSY: std::sync::OnceLock<std::sync::atomic::AtomicBool> =
    std::sync::OnceLock::new();

fn invalidate_common_model_dirs_cache() {
    if let Some(cell) = COMMON_DIRS_CACHE.get() {
        if let Ok(mut g) = cell.lock() {
            *g = None;
        }
    }
}

/// 后台异步探测本机常见模型目录（10 秒 TTL），避免 Windows 下休眠盘/网络盘阻塞 UI 渲染。
fn common_model_dirs_cached(ctx: &egui::Context, existing: &[String]) -> Vec<String> {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    let cell = COMMON_DIRS_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    let busy = COMMON_DIRS_BUSY.get_or_init(|| std::sync::atomic::AtomicBool::new(false));
    let now = Instant::now();
    let mut cached = Vec::new();
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((t, ref snap_existing, ref found)) = *g {
            if snap_existing.as_slice() == existing {
                cached = found.clone();
                if now.duration_since(t) < Duration::from_secs(10) {
                    stale = false;
                }
            }
        }
    }
    if stale && !busy.swap(true, Ordering::SeqCst) {
        let ex_owned = existing.to_vec();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let found = discover_common_model_dirs(&ex_owned);
            if let Ok(mut g) = cell.lock() {
                *g = Some((Instant::now(), ex_owned, found));
            }
            busy.store(false, Ordering::SeqCst);
            ctx2.request_repaint();
        });
    }
    cached
}

/// 缓存同目录视觉文件探测结果（5 秒 TTL，后台异步刷新），避免模型库页面在 UI 线程同步 read_dir。
fn has_mmproj_cached(ctx: &egui::Context, model_path: &str) -> bool {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let mut cached = false;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((t, v)) = g.get(model_path) {
            cached = *v;
            if now.duration_since(*t) < Duration::from_secs(5) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(model_path.to_string()))
            .unwrap_or(false);
        if start {
            let path_owned = model_path.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let found = script::find_mmproj(&path_owned).is_some();
                let ts = Instant::now();
                if let Ok(mut g) = cell.lock() {
                    if g.len() > 256 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(30));
                    }
                    g.insert(path_owned.clone(), (ts, found));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&path_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

#[cfg(test)]
mod library_tests {
    use super::*;

    #[test]
    fn test_classify_model_auto_tags() {
        let mut m = LlamaModel {
            name: "Inkling-2-Mini-SQ-20".into(),
            path: "/models/Inkling-2-Mini-SQ-20.strata".into(),
            mmproj: "/models/Inkling-2-Mini-Vision-v2.strata".into(),
            ..Default::default()
        };
        let t = classify_model(&m);
        assert_eq!(t.engine, "Strata");
        assert_eq!(t.category, ModelCategory::Vision);
        assert_eq!(t.family, "Inkling");
        assert_eq!(t.quant, "SQ-20");
        assert_eq!(t.sidebar_badge().0, "SQ-20");
        assert_eq!(t.sidebar_badge().1, ModelCategory::Vision.color());

        // 关联了 mmproj 的 Q4_K_XL 模型：侧边栏必须优先显示量化参数而非被 VL 覆盖
        let m_q4xl = LlamaModel {
            name: "Qwen4-35B-A3B-UD-Q4_K_XL".into(),
            path: "/models/Qwen4-35B-A3B-UD-Q4_K_XL.gguf".into(),
            mmproj: "/models/mmproj-Qwen4-35B-A3B-BF16.gguf".into(),
            ..Default::default()
        };
        let t_q4xl = classify_model(&m_q4xl);
        assert_eq!(t_q4xl.category, ModelCategory::Vision);
        assert_eq!(t_q4xl.quant, "UD-Q4_K_XL");
        assert_eq!(t_q4xl.sidebar_badge().0, "UD-Q4_K_XL");

        m = LlamaModel {
            name: "Qwen2.5-Coder-32B-Instruct-Q4_K_M".into(),
            path: "/models/Qwen2.5-Coder-32B-Instruct-Q4_K_M.gguf".into(),
            arch: "qwen2".into(),
            ..Default::default()
        };
        let t2 = classify_model(&m);
        assert_eq!(t2.engine, "llama.cpp");
        assert_eq!(t2.category, ModelCategory::Code);
        assert_eq!(t2.family, "Qwen");
        assert_eq!(t2.size_tag, "32B");
        assert_eq!(t2.quant, "Q4_K_M");
        assert_eq!(t2.sidebar_badge().0, "Q4_K_M");
        assert_eq!(t2.sidebar_badge().1, ModelCategory::Code.color());

        m = LlamaModel {
            name: "DeepSeek-R1-Distill-Qwen-14B-IQ3_XXS".into(),
            path: "/models/DeepSeek-R1-Distill-Qwen-14B-IQ3_XXS.gguf".into(),
            ..Default::default()
        };
        let t3 = classify_model(&m);
        assert_eq!(t3.category, ModelCategory::Reasoning);
        assert_eq!(t3.size_tag, "14B");
        assert_eq!(t3.quant, "IQ3_XXS");
        assert_eq!(t3.sidebar_badge().0, "IQ3_XXS");
        assert_eq!(t3.sidebar_badge().1, ModelCategory::Reasoning.color());

        m = LlamaModel {
            name: "Qwen3-8B-Q4_K_M".into(),
            path: "/models/Qwen3-8B-Q4_K_M.gguf".into(),
            ..Default::default()
        };
        let t4 = classify_model(&m);
        assert_eq!(t4.category, ModelCategory::Chat);
        assert_eq!(t4.sidebar_badge().0, "Q4_K_M");

        // 文件名不含量化标签时：视觉模型回退显示 VL，或通过 GGUF 回退显示量化
        let m_no_quant = LlamaModel {
            name: "LLaVA-1.6".into(),
            path: "/models/llava.gguf".into(),
            mmproj: "/models/mmproj.gguf".into(),
            ..Default::default()
        };
        let t5 = classify_model(&m_no_quant);
        assert_eq!(t5.sidebar_badge().0, "VL");
        assert_eq!(t5.sidebar_badge_with_fallback(Some("Q4_K_XL")).0, "Q4_K_XL");
    }

    #[test]
    fn test_vram_fit_and_custom_tags_parser() {
        assert_eq!(parse_total_vram_gb("12.3/24.0G"), Some(24.0));
        assert_eq!(parse_total_vram_gb("18.2/64.0G (Metal 4.2G)"), Some(64.0));
        assert_eq!(parse_total_vram_gb("4.1/16G (2x)"), Some(16.0));
        assert_eq!(parse_total_vram_gb("-"), None);

        let gb = 1024u64 * 1024 * 1024;
        assert_eq!(estimate_model_fit(5 * gb, 24.0, false).map(|x| x.0), Some(VramFit::FullGpu));
        assert_eq!(estimate_model_fit(20 * gb, 24.0, false).map(|x| x.0), Some(VramFit::PartialOffload));
        assert_eq!(estimate_model_fit(32 * gb, 24.0, false).map(|x| x.0), Some(VramFit::TightOom));

        assert_eq!(
            parse_tags_input("主力, #翻译，工作 主力"),
            vec!["主力".to_string(), "翻译".to_string(), "工作".to_string()]
        );
    }

    #[test]
    fn test_fmt_bytes_and_collect_dropped_model_paths() {
        assert_eq!(fmt_bytes(0), "");
        assert_eq!(fmt_bytes(512), "512 B");
        assert_eq!(fmt_bytes(2048), "2 KB");
        assert_eq!(fmt_bytes(640 * 1024 * 1024), "640 MB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024 * 1024), "5.0 GB");

        let base = std::env::temp_dir().join(format!(
            "ai-launcher-lib-test-{}",
            std::process::id()
        ));
        let sub = base.join("inkling");
        let hidden = base.join(".git");
        if std::fs::create_dir_all(&sub).is_err() || std::fs::create_dir_all(&hidden).is_err() {
            return;
        }
        let main_strata = sub.join("Inkling-2-Mini-SQ-20.strata");
        let vis_strata = sub.join("Inkling-2-Mini-Vision-v2.strata");
        let shard1 = base.join("Big-00001-of-00002.gguf");
        let shard2 = base.join("Big-00002-of-00002.gguf");
        let mm_gguf = base.join("mmproj-F16.gguf");
        let hidden_m = hidden.join("skip.gguf");
        let _ = std::fs::write(&main_strata, b"x");
        let _ = std::fs::write(&vis_strata, b"x");
        let _ = std::fs::write(&shard1, b"x");
        let _ = std::fs::write(&shard2, b"x");
        let _ = std::fs::write(&mm_gguf, b"x");
        let _ = std::fs::write(&hidden_m, b"x");

        let got = collect_dropped_model_paths(vec![base.clone()]);
        let names: Vec<String> = got
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
            .collect();
        assert!(names.contains(&"Inkling-2-Mini-SQ-20.strata".to_string()));
        assert!(names.contains(&"Big-00001-of-00002.gguf".to_string()));
        assert!(!names.contains(&"Inkling-2-Mini-Vision-v2.strata".to_string()));
        assert!(!names.contains(&"Big-00002-of-00002.gguf".to_string()));
        assert!(!names.contains(&"mmproj-F16.gguf".to_string()));
        assert!(!names.contains(&"skip.gguf".to_string()));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_collect_ollama_models_in() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-ollama-test-{}",
            std::process::id()
        ));
        let manifest_dir = base
            .join("manifests")
            .join("registry.ollama.ai")
            .join("library")
            .join("qwen2.5");
        let blobs_dir = base.join("blobs");
        if std::fs::create_dir_all(&manifest_dir).is_err()
            || std::fs::create_dir_all(&blobs_dir).is_err()
        {
            return;
        }
        let blob = blobs_dir.join("sha256-deadbeef");
        let _ = std::fs::write(&blob, b"GGUF\x03\x00\x00\x00");
        let manifest = manifest_dir.join("7b");
        let _ = std::fs::write(
            &manifest,
            r#"{"layers":[{"mediaType":"application/vnd.ollama.image.model","digest":"sha256:deadbeef"}]}"#,
        );
        let got = collect_ollama_models_in(&base);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "ollama/qwen2.5-7b");
        assert_eq!(got[0].1, blob);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_detect_duplicate_companions() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-dup-comp-{}",
            std::process::id()
        ));
        let d1 = base.join("a");
        let d2 = base.join("b");
        if std::fs::create_dir_all(&d1).is_err() || std::fs::create_dir_all(&d2).is_err() {
            return;
        }
        let f1 = d1.join("mmproj-BF16.gguf");
        let f2 = d2.join("mmproj-Qwen4-BF16.gguf");
        let f3 = d2.join("mmproj-diff.gguf");
        let _ = std::fs::write(&f1, b"GGUF_IDENTICAL_PAYLOAD_12345");
        let _ = std::fs::write(&f2, b"GGUF_IDENTICAL_PAYLOAD_12345");
        let _ = std::fs::write(&f3, b"GGUF_DIFFERENT_PAYLOAD_99999");

        let groups = detect_duplicate_companions(vec![
            ("视觉", f1.display().to_string(), "ModelA".into()),
            ("视觉", f2.display().to_string(), "ModelB".into()),
            ("视觉", f3.display().to_string(), "ModelC".into()),
        ]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].paths.len(), 2);
        assert_eq!(groups[0].models.len(), 2);

        let _ = std::fs::remove_dir_all(&base);
    }
}
