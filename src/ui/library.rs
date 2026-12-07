//! 模型库标签页：直接导入（单文件 / 文件夹 / 拖拽）、自动分类与快捷操作。

use crate::*;

/// 判断路径是否是模型库支持的模型文件（`.gguf` 或 `.strata`）。
pub(crate) fn is_supported_model_file(p: &std::path::Path) -> bool {
    p.is_file()
        && p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("gguf") || e.eq_ignore_ascii_case("strata"))
            .unwrap_or(false)
}

/// 判断路径是否是多模态视觉投影文件（`mmproj-*.gguf` 或 `.strata` 视觉分片），
/// 拖拽或扫目录时自动跳过以免误当独立模型入库。
pub(crate) fn is_mmproj_file(p: &std::path::Path) -> bool {
    script::is_vision_projector_file(p)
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
            let name = child
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            if name.starts_with('.')
                || name.eq_ignore_ascii_case("node_modules")
                || name.eq_ignore_ascii_case("__pycache__")
                || name.eq_ignore_ascii_case("target")
            {
                continue;
            }
            walk_model_dir(&child, depth + 1, out, seen);
        } else if is_supported_model_file(&child)
            && !is_mmproj_file(&child)
            && !is_secondary_gguf_shard(&child)
        {
            let key = normalized_path_key(&child.display().to_string());
            if seen.insert(key) {
                out.push(child);
            }
        }
    }
}

/// 从拖入或选择的文件/文件夹路径中提取全部可入库的模型文件（支持 `.gguf` / `.strata`、最多 3 层目录扫描，
/// 自动过滤 `.gguf`/`.strata` 视觉文件、分片 GGUF 后续分片与重复路径）。
pub(crate) fn collect_dropped_model_paths(raw_paths: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for p in raw_paths {
        if p.is_dir() {
            walk_model_dir(&p, 0, &mut out, &mut seen);
        } else if is_supported_model_file(&p)
            && !is_mmproj_file(&p)
            && !is_secondary_gguf_shard(&p)
        {
            let key = normalized_path_key(&p.display().to_string());
            if seen.insert(key) {
                out.push(p);
            }
        }
    }
    out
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

/// 从模型名/文件名中提取量化规格标签（如 `SQ-20`、`UD-Q4_K_XL`、`IQ3_XXS`、`Q4_K_M`、`Q8_0`、`FP8`、`BF16`）。
fn extract_quant_tag(text: &str) -> String {
    let up = text.to_ascii_uppercase();
    for pat in [
        "UD-Q8_K_XL", "UD-Q6_K_XL", "UD-Q5_K_XL", "UD-Q4_K_XL", "UD-Q3_K_XL", "UD-Q2_K_XL",
        "UD-IQ4_XS", "UD-IQ3_XXS", "UD-IQ2_XXS", "UD-IQ1_S", "UD-IQ1_M",
        "SQ-128", "SQ-96", "SQ-64", "SQ-20", "SQ-15", "SQ-10",
        "SQ128", "SQ96", "SQ64", "SQ20", "SQ15", "SQ10",
        "IQ4_XS", "IQ4_NL", "IQ3_XXS", "IQ3_XS", "IQ3_S", "IQ3_M",
        "IQ2_XXS", "IQ2_XS", "IQ2_S", "IQ2_M", "IQ1_S", "IQ1_M",
        "Q8_0", "Q6_K", "Q5_K_M", "Q5_K_S", "Q5_K_L", "Q5_0", "Q5_1",
        "Q4_K_M", "Q4_K_S", "Q4_K_L", "Q4_0", "Q4_1",
        "Q3_K_M", "Q3_K_S", "Q3_K_L", "Q2_K",
        "TQ2_0", "TQ1_0", "MXFP4", "BF16", "F16", "FP16", "FP8", "INT8", "INT4",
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
    } else if low.contains("mistral") || low.contains("mixtral") || low.contains("codestral") || low.contains("devstral") {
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

impl App {
    /// 模型库：直接添加/调优/启动本地模型（llama.cpp / Strata 自动分流，不依赖脚本）。
    /// 把一个或多个 `.gguf` / `.strata` 加进模型库（「添加模型」「导入文件夹」和全局拖拽共用）。
    /// 多个一起导入时只入库、不自动调优——调优一次要 1~3 分钟，串着跑界面会像卡死。
    pub(crate) fn add_models_from_paths(
        &mut self,
        ctx: &egui::Context,
        paths: Vec<std::path::PathBuf>,
        llama_dir: &str,
    ) {
        let mut added: Vec<(String, String, String, bool, bool)> = Vec::new(); // (name, path, port, is_strata, has_mmproj)
        for model_path in paths {
            let raw_name = model_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model");
            let base_name = if raw_name.len() > 7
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
            // 自动检测同目录的视觉投影文件（支持 .strata 视觉分片与 .gguf mmproj）
            let mmproj = script::find_mmproj(&path_str).unwrap_or_default();
            let has_mmproj = !mmproj.is_empty();
            // 流式读 gguf 头的架构（.strata 格式跳过 GGUF 头解析，直接走 Strata 引擎）
            let arch = if is_strata_ext {
                String::new()
            } else {
                script::read_gguf_meta(&path_str)
                    .map(|g| g.arch)
                    .unwrap_or_default()
            };
            let is_strata = is_strata_ext
                || (!arch.is_empty() && script::engine_for_arch(&arch) == "strata");
            // 端口自动避开已占用的（Strata 从 8192 起，llama.cpp 从 8092 起，同时避开脚本与局域网端口）
            let mut port = if is_strata { 8192u16 } else { 8092u16 };
            while self
                .model_store
                .models
                .iter()
                .any(|m| m.port == port.to_string())
                || self.scripts.iter().any(|s| s.port == port.to_string())
                || self.config.lan_port_chat.trim() == port.to_string()
                || self.config.lan_port_draw.trim() == port.to_string()
            {
                port += 1;
            }
            let model = LlamaModel {
                name: name.clone(),
                path: path_str.clone(),
                mmproj,
                port: port.to_string(),
                params: Default::default(),
                tuned: Default::default(),
                note: String::new(),
                engine: String::new(),
                arch,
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

        // 导入操作栏（单文件 / 文件夹递归扫描 / 重扫同目录视觉）
        let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        let mut do_add = false;
        let mut do_add_folder = false;
        let mut do_rescan_vision = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !picking,
                    egui::Button::new(i18n::t("添加模型")).min_size(egui::vec2(120.0, 32.0)),
                )
                .on_hover_text(i18n::t("选择单个 .gguf / .strata 模型文件"))
                .clicked()
            {
                do_add = true;
            }
            if ui
                .add_enabled(
                    !picking,
                    egui::Button::new(i18n::t("导入文件夹")).min_size(egui::vec2(120.0, 32.0)),
                )
                .on_hover_text(i18n::t("递归扫描文件夹（最多 3 层）批量导入 .gguf / .strata 模型，自动跳过视觉分片与后续分片"))
                .clicked()
            {
                do_add_folder = true;
            }
            if !self.model_store.models.is_empty()
                && ui
                    .button(i18n::t("重扫同目录视觉"))
                    .on_hover_text(i18n::t("为已有模型自动扫描并关联同目录下的 .strata / .gguf 视觉文件"))
                    .clicked()
            {
                do_rescan_vision = true;
            }
        });
        ui.label(
            egui::RichText::new(i18n::t("可以把 .gguf / .strata 文件或文件夹直接拖进任意页面"))
                .weak()
                .size(11.0),
        );

        if do_add {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedGgufForAdd(pick_gguf_file()));
        }
        if do_add_folder {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedModelFolder(pick_directory()));
        }
        if do_rescan_vision {
            let mut linked = 0usize;
            for entry in self.model_store.models.iter_mut() {
                if entry.mmproj.trim().is_empty() {
                    if let Some(found) = script::find_mmproj(&entry.path) {
                        entry.mmproj = found;
                        linked += 1;
                    }
                }
            }
            if linked > 0 {
                if self.save_models() {
                    self.edit_key = None;
                    self.set_msg(crate::tf!("已为 {} 个模型自动关联同目录视觉文件", linked), false);
                }
            } else {
                self.set_msg(i18n::t("未发现新的同目录视觉文件"), false);
            }
        }
        ui.add_space(6.0);

        if self.model_store.models.is_empty() {
            ui.separator();
            ui.label(egui::RichText::new(i18n::t("（模型库为空，点「添加模型」或「导入文件夹」）")).weak());
            return;
        }

        // 预计算每个模型的自动分类标签，统计各分类数量
        let tags_all: Vec<ModelTags> = self
            .model_store
            .models
            .iter()
            .map(classify_model)
            .collect();
        let total_n = tags_all.len();
        let llama_n = tags_all.iter().filter(|t| t.engine != "Strata").count();
        let strata_n = tags_all.iter().filter(|t| t.engine == "Strata").count();
        let vision_n = tags_all.iter().filter(|t| t.is_vision).count();
        let code_n = tags_all.iter().filter(|t| t.is_code).count();
        let reason_n = tags_all.iter().filter(|t| t.is_reasoning).count();

        // 自动分类筛选栏 + 搜索框
        ui.horizontal_wrapped(|ui| {
            let pills: [(u8, String); 6] = [
                (0, format!("{} ({})", i18n::t("全部"), total_n)),
                (1, format!("llama.cpp ({})", llama_n)),
                (2, format!("Strata ({})", strata_n)),
                (3, format!("{} ({})", i18n::t("视觉"), vision_n)),
                (4, format!("{} ({})", i18n::t("代码"), code_n)),
                (5, format!("{} ({})", i18n::t("推理"), reason_n)),
            ];
            for (fid, label) in pills {
                if fid != 0 {
                    let count = match fid {
                        1 => llama_n,
                        2 => strata_n,
                        3 => vision_n,
                        4 => code_n,
                        5 => reason_n,
                        _ => total_n,
                    };
                    if count == 0 && self.library_filter != fid {
                        continue;
                    }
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
        ui.add_space(4.0);
        ui.separator();

        let q = self.library_search.trim().to_ascii_lowercase();
        let mut action_idx: Option<(usize, &'static str)> = None;
        let mut shown = 0usize;

        egui::ScrollArea::vertical()
            .id_salt("library_models_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for idx in 0..self.model_store.models.len() {
                    let m = &self.model_store.models[idx];
                    let tags = &tags_all[idx];
                    let filter_ok = match self.library_filter {
                        1 => tags.engine != "Strata",
                        2 => tags.engine == "Strata",
                        3 => tags.is_vision,
                        4 => tags.is_code,
                        5 => tags.is_reasoning,
                        _ => true,
                    };
                    if !filter_ok {
                        continue;
                    }
                    if !q.is_empty() {
                        let hit = m.name.to_ascii_lowercase().contains(&q)
                            || m.path.to_ascii_lowercase().contains(&q)
                            || m.port.to_ascii_lowercase().contains(&q)
                            || tags.family.to_ascii_lowercase().contains(&q)
                            || tags.quant.to_ascii_lowercase().contains(&q)
                            || tags.size_tag.to_ascii_lowercase().contains(&q)
                            || tags.engine.to_ascii_lowercase().contains(&q);
                        if !hit {
                            continue;
                        }
                    }
                    shown += 1;

                    let (mrunning, mloading, _) = self.model_state(m);
                    let mactive = mrunning || mloading;
                    let is_strata = tags.engine == "Strata";
                    ui.group(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(&m.name).strong());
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
                            if !tags.size_tag.is_empty() {
                                theme::chip(ui, &tags.size_tag, th.text_weak);
                            }
                            if !tags.quant.is_empty() {
                                theme::chip(ui, &tags.quant, th.text_weak);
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
                        ui.label(egui::RichText::new(&m.path).weak().size(11.0));

                        // 视觉状态（同时支持 llama.cpp .gguf 与 Strata .strata/.gguf 同目录自动识别与手动指定）
                        let vision_supported =
                            !m.mmproj.is_empty() || has_mmproj_cached(ui.ctx(), &m.path);
                        let vision_text = if !m.mmproj.is_empty() {
                            let vname = std::path::Path::new(&m.mmproj)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("");
                            egui::RichText::new(crate::tf!("视觉 ✓ ({})", vname))
                                .color(egui::Color32::from_rgb(80, 200, 120))
                        } else if vision_supported {
                            egui::RichText::new(i18n::t("视觉（检测到同目录文件，可一键关联）"))
                                .color(egui::Color32::from_rgb(120, 170, 255))
                        } else {
                            egui::RichText::new(i18n::t("未关联视觉文件")).weak()
                        };
                        ui.label(vision_text.size(11.0));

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
                            format!(
                                "ngl={} fa={} ctx={} threads={}",
                                if p.ngl.is_empty() { "-" } else { &p.ngl },
                                if p.fa.is_empty() { "-" } else { &p.fa },
                                if p.ctx.is_empty() { "-" } else { &p.ctx },
                                if p.threads.is_empty() { "-" } else { &p.threads },
                            )
                        };
                        ui.label(egui::RichText::new(summary).weak().size(11.0));

                        let action_busy = self.switch_busy.load(std::sync::atomic::Ordering::SeqCst);
                        let tune_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst);
                        let can_start = is_strata || !llama_dir.is_empty();
                        ui.horizontal(|ui| {
                            if can_start
                                && ui
                                    .add_enabled(!mactive && !action_busy, egui::Button::new(i18n::t("▶ 启动")))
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
                            if !llama_dir.is_empty()
                                && !is_strata
                                && ui
                                    .add_enabled(!mactive && !tune_busy, egui::Button::new(i18n::t("自动调优")))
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
                                i18n::t("点击浏览任意目录下的 .gguf / .strata 视觉投影文件").to_string()
                            };
                            if ui
                                .add_enabled(!picking, egui::Button::new(vbtn_lbl))
                                .on_hover_text(tip)
                                .clicked()
                            {
                                action_idx = Some((idx, "add_vision"));
                            }
                            if ui.button(i18n::t("查看详情")).clicked() {
                                action_idx = Some((idx, "detail"));
                            }
                            if ui
                                .add_enabled(!mactive && !tune_busy && !action_busy, egui::Button::new(i18n::t("删除")))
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
                    // 未关联且同目录有视觉文件时一键关联；否则弹出文件选择器允许指定任意目录下的 .gguf/.strata 视觉文件
                    if m.mmproj.is_empty() {
                        if let Some(mmproj) = script::find_mmproj(&m.path) {
                            if let Some(existing) =
                                self.model_store.models.iter_mut().find(|x| x.name == m.name)
                            {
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

        m = LlamaModel {
            name: "DeepSeek-R1-Distill-Qwen-14B-IQ3_XXS".into(),
            path: "/models/DeepSeek-R1-Distill-Qwen-14B-IQ3_XXS.gguf".into(),
            ..Default::default()
        };
        let t3 = classify_model(&m);
        assert_eq!(t3.category, ModelCategory::Reasoning);
        assert_eq!(t3.size_tag, "14B");
        assert_eq!(t3.quant, "IQ3_XXS");
    }

    #[test]
    fn test_collect_dropped_model_paths_recursive_and_skips_strata_vision() {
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
}
