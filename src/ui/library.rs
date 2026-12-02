//! 模型库标签页：导入、列表与快捷操作。

use crate::*;

impl App {
    /// 模型库：直接添加/调优/启动本地模型（llama.cpp / Strata 自动分流，不依赖脚本）。
    /// 把一个或多个 .gguf 加进模型库（「添加模型」按钮和拖拽共用）。
    /// 多个一起拖时只入库、不自动调优——调优一次要 1~3 分钟，串着跑界面会像卡死。
    pub(crate) fn add_models_from_paths(&mut self, paths: Vec<std::path::PathBuf>, llama_dir: &str) {
        let mut added: Vec<(String, String, String)> = Vec::new(); // (name, path, port)
        for model_path in paths {
            let name = model_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model")
                .trim_end_matches(".gguf")
                .to_string();
            let path_str = model_path.display().to_string();
            // 同一个文件拖两次不要变成两条
            if self.model_store.models.iter().any(|m| m.path == path_str) {
                continue;
            }
            // 自动检测同目录的 mmproj（视觉）文件
            let mmproj = script::find_mmproj(&path_str).unwrap_or_default();
            // 端口自动避开已占用的（从 8092 起往上找）
            let mut port = 8092u16;
            while self
                .model_store
                .models
                .iter()
                .any(|m| m.port == port.to_string())
            {
                port += 1;
            }
            // 读 gguf 头的架构，用来判断该用哪个引擎（读不到就留空，走 llama.cpp）
            let arch = script::read_gguf_meta(&path_str)
                .map(|g| g.arch)
                .unwrap_or_default();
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
            added.push((name, path_str, port.to_string()));
        }

        if added.is_empty() {
            self.message = i18n::t("这些模型已经在库里了").to_string();
            return;
        }
        let _ = self.model_store.save();

        if added.len() > 1 || llama_dir.is_empty() {
            let names: Vec<String> = added
                .iter()
                .map(|(n, _, p)| format!("{}(:{})", n, p))
                .collect();
            self.message = crate::tf!("已添加 {}", names.join("、"));
            return;
        }

        // 单个且配置好了 llama.cpp：保持「添加即自动调优」
        let (name, path_str, port) = added.into_iter().next().unwrap();
        self.message = crate::tf!(
            "已添加 {}（端口 {}），正在自动调优（约 1~3 分钟）…",
            name,
            port
        );
        let llama = llama_dir.to_string();
        let handle = std::sync::Arc::new(std::sync::Mutex::new(None));
        let h2 = handle.clone();
        std::thread::spawn(move || {
            let res = script::auto_tune_model(&llama, &path_str);
            if let Ok(mut g) = h2.lock() {
                *g = res.map(|p| (name.clone(), p));
            }
        });
        self.tune_result_handle = Some(handle);
    }

    pub(crate) fn library_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(i18n::t("管理本地模型")).strong());
        ui.label(
            egui::RichText::new(i18n::t("选 .gguf 文件 → 自动判断引擎 → 调优参数 → 一键启动，无需脚本")).weak(),
        );
        // 当前这台机器上 Strata 能接管哪些架构（每次启动探测一次，引擎更新后重启生效）
        let strata_archs = crate::system::strata_supported_archs();
        if !strata_archs.is_empty() {
            ui.label(
                egui::RichText::new(crate::tf!("Strata 可接管：{}", strata_archs.join(" / ")))
                    .weak()
                    .size(11.0),
            );
        }
        ui.add_space(8.0);

        // 检查 llama.cpp 路径是否已设置
        let llama_dir = {
            let d = script::llama_dir_resolved(&self.config.llama_path);
            if d.is_empty() {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 180, 60),
                    i18n::t("⚠ 找不到 llama.cpp：请在「设置」页指定路径，或建好 D:\\\\llama\\\\current.txt"),
                );
                ui.add_space(6.0);
                String::new()
            } else {
                d
            }
        };

        // 添加模型按钮
        let mut do_add = false;
        ui.horizontal(|ui| {
            if ui.add_sized([160.0, 32.0], egui::Button::new(i18n::t("添加模型"))).clicked() {
                do_add = true;
            }
            ui.label(egui::RichText::new(i18n::t("（选 .gguf 文件）")).weak());
        });
        ui.label(
            egui::RichText::new(i18n::t("可以把 .gguf 文件直接拖进这个窗口"))
                .weak()
                .size(11.0),
        );

        if do_add {
            if let Some(model_path) = pick_gguf_file() {
                self.add_models_from_paths(vec![model_path], &llama_dir);
            }
        }

        // 把 .gguf 文件拖进窗口就直接收下（只有停在「模型库」页时生效）
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("gguf"))
                        .unwrap_or(false)
                })
                .collect()
        });
        if !dropped.is_empty() {
            self.add_models_from_paths(dropped, &llama_dir);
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
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&m.name).strong());
                    ui.label(egui::RichText::new(format!(":{}", m.port)).weak());
                });
                ui.label(egui::RichText::new(&m.path).weak().size(11.0));

                // 视觉状态
                let mmproj = script::find_mmproj(&m.path);
                let vision_supported = mmproj.is_some() || !m.mmproj.is_empty();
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

                // 参数摘要
                let p = &m.params;
                let summary = format!(
                    "ngl={} fa={} ctx={} threads={}",
                    if p.ngl.is_empty() { "-" } else { &p.ngl },
                    if p.fa.is_empty() { "-" } else { &p.fa },
                    if p.ctx.is_empty() { "-" } else { &p.ctx },
                    if p.threads.is_empty() { "-" } else { &p.threads },
                );
                ui.label(egui::RichText::new(summary).weak().size(11.0));

                ui.horizontal(|ui| {
                    if !llama_dir.is_empty() && ui.button(i18n::t("▶ 启动")).clicked() {
                        action_idx = Some((idx, "start"));
                    }
                    if ui.button(i18n::t("停止")).clicked() {
                        action_idx = Some((idx, "stop"));
                    }
                    if !llama_dir.is_empty() && ui.button(i18n::t("自动调优")).clicked() {
                        action_idx = Some((idx, "tune"));
                    }
                    // 视觉按钮：支持→可点，不支持→灰色禁用
                    if vision_supported {
                        if ui.button(i18n::t("添加视觉")).clicked() {
                            action_idx = Some((idx, "add_vision"));
                        }
                    } else {
                        ui.add_enabled(false, egui::Button::new(i18n::t("添加视觉")))
                            .on_hover_text(i18n::t("此模型不支持视觉（无 mmproj 文件）"));
                    }
                    if ui.button(i18n::t("删除")).clicked() {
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
                    let eng = script::resolve_engine(&m);
                    if eng == "strata" {
                        let sb = self
                            .strata_slot
                            .lock()
                            .ok()
                            .and_then(|g| g.as_ref().map(|s| s.bin.clone()))
                            .unwrap_or_default();
                        self.message = script::start_strata_direct(
                            &sb,
                            &m,
                            self.lan_port_for(script::ScriptKind::Llama).as_deref(),
                        );
                    } else {
                        self.message = script::start_llama_direct(&llama_dir, &m, self.lan_port_for(script::ScriptKind::Llama).as_deref());
                    }
                }
                "stop" => {
                    self.message = script::stop_llama_direct(&m);
                }
                "tune" => {
                    use std::sync::{Arc, Mutex};
                    self.message = crate::tf!("正在对 {} 调优（约 1~3 分钟）…", m.name);
                    let llama = llama_dir.clone();
                    let model_path = m.path.clone();
                    let name = m.name.clone();
                    let handle = Arc::new(Mutex::new(None));
                    let h2 = handle.clone();
                    std::thread::spawn(move || {
                        let res = script::auto_tune_model(&llama, &model_path);
                        if let Ok(mut guard) = h2.lock() {
                            *guard = res.map(|p| (name.clone(), p));
                        }
                    });
                    self.tune_result_handle = Some(handle);
                }
                "delete" => {
                    self.model_store.remove(&m.name);
                    let _ = self.model_store.save();
                    self.message = crate::tf!("已删除 {}", m.name);
                }
                "add_vision" => {
                    // 自动找同目录 mmproj 文件并关联
                    if let Some(mmproj) = script::find_mmproj(&m.path) {
                        if let Some(existing) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
                            existing.mmproj = mmproj.clone();
                            let _ = self.model_store.save();
                            self.message = crate::tf!("已为 {} 添加视觉：{}", m.name, mmproj);
                        }
                    } else {
                        self.message = "未找到 mmproj 文件".to_string();
                    }
                }
                _ => {}
            }
        }
    }
}
