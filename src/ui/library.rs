//! 模型库标签页：导入、列表与快捷操作。

use crate::*;

/// 判断路径是否是模型库支持的模型文件（`.gguf` 或 `.strata`）。
pub(crate) fn is_supported_model_file(p: &std::path::Path) -> bool {
    p.is_file()
        && p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("gguf") || e.eq_ignore_ascii_case("strata"))
            .unwrap_or(false)
}

/// 判断路径是否是多模态视觉投影文件（`mmproj-*.gguf`），拖拽或扫目录时自动跳过以免误当独立模型入库。
pub(crate) fn is_mmproj_file(p: &std::path::Path) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .map(|n| {
            let low = n.to_ascii_lowercase();
            low.ends_with(".gguf") && low.contains("mmproj")
        })
        .unwrap_or(false)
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

/// 从拖入的文件/文件夹路径中提取全部可入库的模型文件（支持 `.gguf` / `.strata`、单层目录扫描，自动过滤 `mmproj`、分片 GGUF 后续分片与重复路径）。
pub(crate) fn collect_dropped_model_paths(raw_paths: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    let mut seen: std::collections::HashSet<std::path::PathBuf> = std::collections::HashSet::new();
    let mut push_if_ok = |p: std::path::PathBuf| {
        if is_supported_model_file(&p)
            && !is_mmproj_file(&p)
            && !is_secondary_gguf_shard(&p)
            && seen.insert(p.clone())
        {
            out.push(p);
        }
    };
    for p in raw_paths {
        if p.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                let mut entries: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).collect();
                entries.sort();
                for child in entries {
                    push_if_ok(child);
                }
            }
        } else {
            push_if_ok(p);
        }
    }
    out
}

impl App {
    /// 模型库：直接添加/调优/启动本地模型（llama.cpp / Strata 自动分流，不依赖脚本）。
    /// 把一个或多个 `.gguf` / `.strata` 加进模型库（「添加模型」按钮和全局拖拽共用）。
    /// 多个一起拖时只入库、不自动调优——调优一次要 1~3 分钟，串着跑界面会像卡死。
    pub(crate) fn add_models_from_paths(
        &mut self,
        ctx: &egui::Context,
        paths: Vec<std::path::PathBuf>,
        llama_dir: &str,
    ) {
        let mut added: Vec<(String, String, String, bool)> = Vec::new(); // (name, path, port, is_strata)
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
            // 同一个文件拖两次不要变成两条
            if self.model_store.models.iter().any(|m| m.path == path_str) {
                continue;
            }
            // 不同路径但重名的模型文件自动加序号后缀，避免 upsert 静默覆盖已调优模型
            let mut name = base_name.to_string();
            if self.model_store.models.iter().any(|m| m.name == name) {
                let mut n = 2usize;
                loop {
                    let cand = format!("{} ({})", base_name, n);
                    if !self.model_store.models.iter().any(|m| m.name == cand) {
                        name = cand;
                        break;
                    }
                    n += 1;
                }
            }
            let is_strata_ext = script::is_strata_file(&path_str);
            // 自动检测同目录的 mmproj（视觉）文件
            let mmproj = if is_strata_ext {
                String::new()
            } else {
                script::find_mmproj(&path_str).unwrap_or_default()
            };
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
            added.push((name, path_str, port.to_string(), is_strata));
        }

        if added.is_empty() {
            self.set_msg(i18n::t("这些模型已经在库里了"), false);
            return;
        }
        let saved_ok = self.save_models();
        if added.len() == 1 {
            self.selected = Some(SelectedItem::Model(added[0].0.clone()));
            self.edit_key = None;
            if matches!(self.tab, Tab::Settings | Tab::About) {
                self.tab = Tab::Detail;
            }
        }
        if !saved_ok {
            return;
        }

        if added.len() > 1 || llama_dir.is_empty() || added[0].3 {
            let names: Vec<String> = added
                .iter()
                .map(|(n, _, p, _)| format!("{}(:{})", n, p))
                .collect();
            self.set_msg(crate::tf!("已添加 {}", names.join("、")), false);
            return;
        }

        // 单个 llama.cpp 模型且配置好了 llama.cpp：保持「添加即自动调优」
        if let Some((name, path_str, port, _)) = added.into_iter().next() {
            if self.spawn_auto_tune(ctx, llama_dir.to_string(), path_str, name.clone()) {
                self.set_msg(
                    crate::tf!(
                        "已添加 {}（端口 {}），正在自动调优（约 1~3 分钟）…",
                        name,
                        port
                    ),
                    false,
                );
            }
        }
    }

    pub(crate) fn library_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(i18n::t("管理本地模型")).strong());
        ui.label(
            egui::RichText::new(i18n::t("选 .gguf / .strata 文件 → 自动判断引擎 → 调优参数 → 一键启动，无需脚本")).weak(),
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

        // 添加模型按钮（文件对话框放后台线程，弹窗期间窗口保持响应）
        let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        let mut do_add = false;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!picking, egui::Button::new(i18n::t("添加模型")).min_size(egui::vec2(160.0, 32.0)))
                .clicked()
            {
                do_add = true;
            }
            ui.label(egui::RichText::new(i18n::t("（选 .gguf / .strata 文件）")).weak());
        });
        ui.label(
            egui::RichText::new(i18n::t("可以把 .gguf / .strata 文件或文件夹直接拖进任意页面"))
                .weak()
                .size(11.0),
        );

        if do_add {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedGgufForAdd(pick_gguf_file()));
        }
        ui.add_space(8.0);
        ui.separator();

        // 模型列表
        if self.model_store.models.is_empty() {
            ui.label(egui::RichText::new(i18n::t("（模型库为空，点「添加模型」）")).weak());
            return;
        }

        // 逐个展示模型
        let mut action_idx: Option<(usize, &'static str)> = None; // (索引, "start"/"stop"/"tune"/"delete")
        let mut idx = 0;
        while idx < self.model_store.models.len() {
            let m = &self.model_store.models[idx];
            let (mrunning, mloading, _) = self.model_state(m);
            let mactive = mrunning || mloading;
            let is_strata = script::resolve_engine(m) == "strata";
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&m.name).strong());
                    ui.label(egui::RichText::new(format!(":{}", m.port)).weak());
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

                // 视觉状态（仅 llama.cpp 使用 mmproj；Strata 在「调参」页用 --vision 控制）
                let vision_supported = if is_strata {
                    false
                } else {
                    !m.mmproj.is_empty() || has_mmproj_cached(ui.ctx(), &m.path)
                };
                if !is_strata {
                    let vision_text = if !m.mmproj.is_empty() {
                        egui::RichText::new(i18n::t("视觉 ✓"))
                            .color(egui::Color32::from_rgb(80, 200, 120))
                    } else if vision_supported {
                        egui::RichText::new(i18n::t("视觉（可添加）"))
                            .color(egui::Color32::from_rgb(120, 170, 255))
                    } else {
                        egui::RichText::new(i18n::t("不支持视觉")).weak()
                    };
                    ui.label(vision_text.size(11.0));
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
                    // 视觉按钮仅针对 llama.cpp（mmproj），支持自动关联或浏览任意目录指定
                    if !is_strata {
                        let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                        let vbtn_lbl = if !m.mmproj.is_empty() {
                            i18n::t("更换视觉")
                        } else {
                            i18n::t("添加视觉")
                        };
                        let tip = if !m.mmproj.is_empty() {
                            m.mmproj.clone()
                        } else if vision_supported {
                            i18n::t("检测到同目录 mmproj，点击立即关联").to_string()
                        } else {
                            i18n::t("点击浏览任意目录下的 mmproj 视觉投影文件").to_string()
                        };
                        if ui
                            .add_enabled(!picking, egui::Button::new(vbtn_lbl))
                            .on_hover_text(tip)
                            .clicked()
                        {
                            action_idx = Some((idx, "add_vision"));
                        }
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
            idx += 1;
        }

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
                    // 未关联且同目录有 mmproj 时一键关联；否则弹出文件选择器允许指定任意目录下的 mmproj
                    if m.mmproj.is_empty() {
                        if let Some(mmproj) = script::find_mmproj(&m.path) {
                            if let Some(existing) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
                                existing.mmproj = mmproj.clone();
                                if self.save_models() {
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

/// 缓存同目录 mmproj 探测结果（5 秒 TTL，后台异步刷新），避免模型库页面在 UI 线程同步 read_dir。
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
