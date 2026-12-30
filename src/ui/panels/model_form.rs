//! 模型库详情表单：基础属性编辑、伴随文件与视觉路径、端口/备注/标签与快捷对话抽屉。

use crate::*;

pub(super) struct ModelFormCtx<'a> {
    pub(super) m: &'a LlamaModel,
    pub(super) mport: &'a str,
    pub(super) is_strata: bool,
    pub(super) mrunning: bool,
    pub(super) model_file_exists: bool,
}

impl App {
    pub(super) fn draw_model_detail_form(
        &mut self,
        ui: &mut egui::Ui,
        fctx: ModelFormCtx<'_>,
    ) {
        let ModelFormCtx {
            m,
            mport,
            is_strata,
            mrunning,
            model_file_exists,
        } = fctx;
        let dark = ui.visuals().dark_mode;
        egui::ScrollArea::vertical()
            .id_salt("model_detail_scroll")
            .show(ui, |ui| {
            // key 里带上生效参数与基础字段：调优/保存后变了就重新预填，
            // 用户手动改输入框不会动 m，所以不会被打断；优先读取 model_store 实时快照防止同帧旧拷贝回填。
            let key = format!("m:{}", m.name);
            let mut saved_in_frame = false;
            if self.edit_key.as_deref() != Some(key.as_str()) {
                let live_init = self
                    .model_store
                    .models
                    .iter()
                    .find(|x| x.name == m.name)
                    .cloned()
                    .unwrap_or_else(|| m.clone());
                self.edit_key = Some(key);
                self.edit_path = live_init.path.clone();
                self.edit_mmproj = live_init.mmproj.clone();
                // 端口输入框预填模型自身配置的端口，避免把临时局域网共享端口写死进配置
                let init_port = script::normalize_port_token(&live_init.port);
                self.edit_port = if init_port.is_empty() {
                    script::model_default_port(&live_init).to_string()
                } else {
                    init_port
                };
                self.edit_note = live_init.note.clone();
                self.edit_tags = live_init.tags.join(", ");
                self.m_edit = live_init.params.clone();
            }

            // 接口地址（点击复制）
            let api_url = format!("http://127.0.0.1:{}/v1", mport);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("接口地址")).weak());
                if ui
                    .selectable_label(
                        false,
                        egui::RichText::new(&api_url)
                            .monospace()
                            .color(theme::readable_accent(theme::ACCENT, dark)),
                    )
                    .on_hover_text(i18n::t("点击复制"))
                    .clicked()
                {
                    ui.output_mut(|o| o.copied_text = api_url.clone());
                    self.set_msg(crate::tf!("已复制 {}", api_url), false);
                }
            });
            let connect_key = if is_strata {
                let gk = self.config.strata_api_key.trim();
                if !gk.is_empty() && script::valid_api_key(gk) {
                    Some(gk.to_string())
                } else if m.params.no_api_key {
                    None
                } else {
                    let mk = m.params.api_key.trim();
                    if !mk.is_empty() && script::valid_api_key(mk) {
                        Some(mk.to_string())
                    } else {
                        script::port_api_key_for(mport)
                    }
                }
            } else if m.params.no_api_key {
                None
            } else {
                let mk = m.params.api_key.trim();
                if !mk.is_empty() && script::valid_api_key(mk) {
                    Some(mk.to_string())
                } else {
                    script::port_api_key_for(mport)
                }
            };
            if let Some((txt, msg)) = draw_client_connect_card(
                ui,
                &format!("connect_{}", m.name),
                &api_url,
                &m.name,
                connect_key.as_deref(),
            ) {
                ui.ctx().copy_text(txt);
                self.set_msg(msg, false);
            }
            if self.config.lan_share {
                if let Some(ip) = self.lan_ips.first() {
                    let lp = self
                        .lan_port_for(if is_strata {
                            ScriptKind::Strata
                        } else {
                            ScriptKind::Llama
                        })
                        .unwrap_or_else(|| mport.to_string());
                    let lan_url = format!("http://{}:{}/v1", ip, lp);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("局域网")).weak());
                        if ui
                            .selectable_label(
                                false,
                                egui::RichText::new(&lan_url)
                                    .monospace()
                                    .color(theme::readable_accent(theme::ACCENT, dark)),
                            )
                            .on_hover_text(i18n::t("点击复制"))
                            .clicked()
                        {
                            ui.output_mut(|o| o.copied_text = lan_url.clone());
                            self.set_msg(crate::tf!("已复制 {}", lan_url), false);
                        }
                    });
                }
            }
            let (mr, ml, _) = self.model_state(m);
            let model_active = mrunning || mr || ml || self.launching.contains(&format!("m:{}", m.name));
            let engine_switch_busy = self.engine_action_busy()
                || self.engine_job.running
                || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_running;
            ui.horizontal_wrapped(|ui| {
                use egui_phosphor::regular as icons;
                if ui
                    .add_enabled_ui(!model_active && !engine_switch_busy, |ui| {
                        theme::small_icon_button(ui, icons::PENCIL_SIMPLE, i18n::t("改名"), false)
                    })
                    .inner
                    .on_disabled_hover_text(i18n::t("运行中或操作进行中，不能改名"))
                    .clicked()
                {
                    self.editing = Some(SelectedItem::Model(m.name.clone()));
                    self.editing_buf = m.name.clone();
                    self.edit_focus = true;
                    self.filter = Filter::All;
                }
                if theme::small_icon_button(ui, icons::COPY, i18n::t("复制启动命令"), false).clicked() {
                    let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                    let strata_bin = self.strata_bin_cached();
                    let eff_strata = is_strata
                        && !script::can_fallback_strata_to_llama(m, &strata_bin, &llama_dir);
                    let lan_port = self.lan_port_for(if eff_strata {
                        ScriptKind::Strata
                    } else {
                        ScriptKind::Llama
                    });
                    let cmd = script::format_model_launch_command(
                        &llama_dir,
                        &strata_bin,
                        m,
                        lan_port.as_deref(),
                    );
                    ui.output_mut(|o| o.copied_text = cmd);
                    self.set_msg(i18n::t("已复制完整启动命令"), false);
                }
                if ui
                    .add_enabled_ui(!engine_switch_busy, |ui| {
                        theme::small_icon_button(ui, icons::EXPORT, i18n::t("导出为脚本"), false)
                    })
                    .inner
                    .on_hover_text(i18n::t("从模型库生成独立的 .bat/.sh 启动脚本（含完整元数据与参数）"))
                    .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
                    .clicked()
                {
                    self.export_model_script_action(m);
                }
            });

            ui.separator();

            // 引擎选择：自动按 gguf 架构判断，也可以手动钉死（.strata 文件强制走 Strata）
            let mut engine_pick: Option<String> = None;
            let strata_only = script::is_strata_file(&m.path);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("引擎")).weak());
                let cur = if strata_only && m.engine == "llama" {
                    "strata".to_string()
                } else {
                    m.engine.clone()
                };
                for (val, label) in
                    [("", i18n::t("自动")), ("llama", "llama.cpp"), ("strata", "Strata")]
                {
                    let enabled = !model_active && !engine_switch_busy && !(strata_only && val == "llama");
                    if ui
                        .add_enabled(enabled, |ui: &mut egui::Ui| {
                            theme::pill(ui, label, cur == val)
                        })
                        .on_disabled_hover_text(if strata_only && val == "llama" {
                            i18n::t(".strata 格式模型仅支持 Strata 引擎")
                        } else if model_active {
                            i18n::t("运行中不可切换引擎，请先停止")
                        } else {
                            i18n::t("当前有启停、调优或测速任务进行中，请稍候")
                        })
                        .clicked()
                    {
                        engine_pick = Some(val.to_string());
                    }
                }
                let resolved = script::resolve_engine(m);
                let shown = if resolved == "strata" { "Strata" } else { "llama.cpp" };
                if model_active {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t("运行中不可切换引擎，请先停止"))
                                .color(theme::readable_accent(theme::WARN, dark))
                                .size(11.0),
                        )
                        .wrap(),
                    );
                } else {
                    let why = if strata_only {
                        crate::tf!("实际用 {}（.strata 格式）", shown)
                    } else if m.engine.is_empty() {
                        if m.arch.is_empty() {
                            crate::tf!("实际用 {}（架构未知）", shown)
                        } else {
                            crate::tf!("实际用 {}（架构 {}）", shown, m.arch)
                        }
                    } else {
                        crate::tf!("已手动指定 {}", shown)
                    };
                    ui.add(egui::Label::new(egui::RichText::new(why).weak().size(11.0)).wrap());
                }
            });
            if let Some(v) = engine_pick {
                let prev_models = self.model_store.models.clone();
                let mkey = format!("m:{}", m.name);
                let editing_this = self.edit_key.as_deref() == Some(mkey.as_str());
                let switch_res = if let Some(entry) =
                    self.model_store.models.iter_mut().find(|x| x.name == m.name)
                {
                    if editing_this {
                        entry.params = self.m_edit.clone();
                        let ep = script::normalize_port_token(&self.edit_port);
                        let ep_ok = ep.is_empty()
                            || ep.parse::<u16>().ok().is_some_and(|n| n > 0);
                        let cur_p = script::normalize_port_token(&entry.port);
                        let def_p = script::model_default_port(entry).to_string();
                        if ep_ok && (!cur_p.is_empty() || ep != def_p) {
                            if !ep.is_empty() {
                                entry.port = ep;
                            } else if self.edit_port.trim().is_empty() {
                                entry.port.clear();
                            }
                        }
                        if self.edit_note != entry.note {
                            entry.note = self.edit_note.clone();
                        }
                        let ntags = crate::ui::library::parse_tags_input(&self.edit_tags);
                        if ntags != entry.tags {
                            entry.tags = ntags;
                        }
                        let nmmproj = self.edit_mmproj.trim().to_string();
                        if nmmproj != entry.mmproj {
                            invalidate_file_exists_cache(&entry.mmproj);
                            invalidate_file_exists_cache(&nmmproj);
                            entry.mmproj = nmmproj;
                        }
                    }
                    let res = entry.switch_engine(&v);
                    if res != model_store::EngineSwitchResult::RejectedStrataOnly {
                        self.m_edit = entry.params.clone();
                        self.edit_mmproj = entry.mmproj.clone();
                        let switched_p = script::normalize_port_token(&entry.port);
                        self.edit_port = if switched_p.is_empty() {
                            script::model_default_port(entry).to_string()
                        } else {
                            switched_p
                        };
                        self.edit_key = None;
                    }
                    Some(res)
                } else {
                    None
                };
                match switch_res {
                    Some(model_store::EngineSwitchResult::RejectedStrataOnly) => {
                        self.set_msg(i18n::t(".strata 格式模型仅支持 Strata 引擎"), true);
                    }
                    Some(res) => {
                        if self.save_models() {
                            if !matches!(res, model_store::EngineSwitchResult::Unchanged) {
                                saved_in_frame = true;
                            }
                            self.sync_router();
                            let shown = match v.as_str() {
                                "llama" => "llama.cpp",
                                "strata" => "Strata",
                                _ => i18n::t("自动"),
                            };
                            let msg = match res {
                                model_store::EngineSwitchResult::Restored(_) => crate::tf!(
                                    "{} 已切至 {}（已恢复该引擎独立参数）",
                                    m.name,
                                    shown
                                ),
                                model_store::EngineSwitchResult::Seeded(_) => crate::tf!(
                                    "{} 已切至 {}（已自动迁移并补齐推荐参数）",
                                    m.name,
                                    shown
                                ),
                                _ => crate::tf!("{} 的引擎已设为 {}", m.name, shown),
                            };
                            self.set_msg(msg, false);
                        } else {
                            self.model_store.models = prev_models;
                            self.edit_key = None;
                        }
                    }
                    None => {}
                }
            }
            let id_locked = model_active || engine_switch_busy;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("端口")).weak());
                ui.add_enabled(
                    !id_locked,
                    egui::TextEdit::singleline(&mut self.edit_port).desired_width(80.0),
                );
                let raw_p = self.edit_port.trim();
                if !raw_p.is_empty()
                    && script::normalize_port_token(raw_p)
                        .parse::<u16>()
                        .ok()
                        .filter(|&n| n > 0)
                        .is_none()
                {
                    ui.colored_label(
                        theme::readable_accent(theme::ERR, dark),
                        i18n::t("端口号必须是 1~65535 的整数"),
                    );
                }
            });
            ui.horizontal_wrapped(|ui| {
                use egui_phosphor::regular as icons;
                ui.label(egui::RichText::new(i18n::t("模型路径")).weak());
                let path_w = (ui.available_width() - 180.0)
                    .clamp(120.0, 440.0)
                    .min(ui.available_width().max(80.0));
                ui.add_enabled(
                    !id_locked,
                    egui::TextEdit::singleline(&mut self.edit_path).desired_width(path_w),
                );
                let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                if ui
                    .add_enabled_ui(!picking && !id_locked, |ui| {
                        theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("浏览…"), false)
                    })
                    .inner
                    .clicked()
                {
                    let model_key = format!("m:{}", m.name);
                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedGgufForEdit {
                        model_key,
                        path: pick_gguf_file(),
                    });
                }
                let p_trim = self.edit_path.trim().to_string();
                if ui
                    .add_enabled_ui(!p_trim.is_empty(), |ui| {
                        theme::small_icon_button(ui, icons::ARROW_SQUARE_OUT, i18n::t("打开所在位置"), false)
                    })
                    .inner
                    .clicked()
                {
                    match script::reveal_file(std::path::Path::new(&p_trim)) {
                        Ok(msg) => self.set_msg(msg, false),
                        Err(e) => self.set_msg(e, true),
                    }
                }
            });
            let path_check = self.edit_path.trim().to_string();
            if path_check.is_empty() {
                ui.colored_label(
                    theme::readable_accent(theme::ERR, dark),
                    i18n::t("模型路径不能为空"),
                );
            } else if !file_exists_cached(&path_check) {
                ui.colored_label(
                    theme::readable_accent(theme::ERR, dark),
                    i18n::t("⚠ 模型文件不存在（可能已被移动或删除）"),
                );
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("备注")).weak());
                let note_w = (ui.available_width() - 4.0).clamp(120.0, 430.0);
                ui.add_enabled(
                    !engine_switch_busy,
                    egui::TextEdit::multiline(&mut self.edit_note)
                        .desired_rows(2)
                        .desired_width(note_w),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("视觉文件 (mmproj)")).weak())
                    .on_hover_text(i18n::t("可指定任意目录下的 .gguf / .strata 视觉投影文件，同目录视觉文件会自动发现"));
                let mm_w = (ui.available_width() - 140.0)
                    .clamp(120.0, 430.0)
                    .min(ui.available_width().max(80.0));
                ui.add_enabled(
                    !engine_switch_busy,
                    egui::TextEdit::singleline(&mut self.edit_mmproj)
                        .desired_width(mm_w)
                        .hint_text(i18n::t("可选，支持浏览任意目录下的 .gguf / .strata 视觉文件")),
                );
                use egui_phosphor::regular as icons;
                let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                if ui
                    .add_enabled_ui(!picking && !engine_switch_busy, |ui| {
                        theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("浏览…"), false)
                    })
                    .inner
                    .clicked()
                {
                    let model_name = m.name.clone();
                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForModel {
                        model_name,
                        path: pick_mmproj_file(),
                    });
                }
                if !self.edit_mmproj.trim().is_empty()
                    && ui
                        .add_enabled_ui(!engine_switch_busy, |ui| {
                            theme::small_icon_button(ui, icons::X, i18n::t("清除"), false)
                        })
                        .inner
                        .clicked()
                {
                    self.edit_mmproj.clear();
                }
                let sibling_mms = sibling_mmproj_cached(ui.ctx(), &self.edit_path);
                if !sibling_mms.is_empty() && !engine_switch_busy {
                    let model_dir_cmp = std::path::Path::new(&self.edit_path)
                        .parent()
                        .map(|d| script::norm_path_cmp(&d.to_string_lossy()))
                        .unwrap_or_default();
                    let mut pick_sibling_mm: Option<String> = None;
                    ui.menu_button(i18n::t("快速切换视觉"), |ui| {
                        for smp in &sibling_mms {
                            let sp = std::path::Path::new(smp);
                            let sname = sp
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(smp.as_str());
                            let same_dir = sp
                                .parent()
                                .map(|d| script::norm_path_cmp(&d.to_string_lossy()) == model_dir_cmp)
                                .unwrap_or(true);
                            let disp = if same_dir {
                                sname.to_string()
                            } else {
                                let pfolder = sp
                                    .parent()
                                    .and_then(|d| d.file_name())
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("");
                                if pfolder.is_empty() {
                                    sname.to_string()
                                } else {
                                    format!("{}  [{}]", sname, pfolder)
                                }
                            };
                            let active = self.edit_mmproj.trim() == smp.as_str();
                            if ui.selectable_label(active, disp).on_hover_text(smp).clicked() {
                                pick_sibling_mm = Some(smp.clone());
                                ui.close_menu();
                            }
                        }
                    });
                    if let Some(smp) = pick_sibling_mm {
                        let prev_models = self.model_store.models.clone();
                        let prev_mmproj = self.edit_mmproj.clone();
                        self.edit_mmproj = smp.clone();
                        if let Some(entry) = self
                            .model_store
                            .models
                            .iter_mut()
                            .find(|x| x.name == m.name)
                        {
                            invalidate_file_exists_cache(&entry.mmproj);
                            invalidate_file_exists_cache(&smp);
                            entry.mmproj = smp.clone();
                        }
                        if self.save_models() {
                            saved_in_frame = true;
                            self.sync_router();
                            let fname = std::path::Path::new(&smp)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&smp);
                            self.set_msg(crate::tf!("已切换视觉文件：{}", fname), false);
                        } else {
                            self.model_store.models = prev_models;
                            self.edit_mmproj = prev_mmproj;
                        }
                    }
                }
            });
            let mm_check = self.edit_mmproj.trim().to_string();
            if !mm_check.is_empty() && !file_exists_cached(&mm_check) {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        theme::readable_accent(theme::ERR, dark),
                        i18n::t("⚠ 视觉文件不存在（可能已被移动或删除）"),
                    );
                    if ui
                        .add_enabled_ui(!engine_switch_busy, |ui| {
                            theme::small_danger_button(ui, egui_phosphor::regular::TRASH, i18n::t("清理失效视觉"))
                        })
                        .inner
                        .clicked()
                    {
                        let prev_models = self.model_store.models.clone();
                        let prev_mmproj = self.edit_mmproj.clone();
                        invalidate_file_exists_cache(&mm_check);
                        self.edit_mmproj.clear();
                        if let Some(entry) = self
                            .model_store
                            .models
                            .iter_mut()
                            .find(|x| x.name == m.name)
                        {
                            entry.mmproj.clear();
                        }
                        if self.save_models() {
                            saved_in_frame = true;
                            self.sync_router();
                            self.set_msg(i18n::t("已清理失效视觉文件引用"), false);
                        } else {
                            self.model_store.models = prev_models;
                            self.edit_mmproj = prev_mmproj;
                        }
                    }
                });
            }
            if !is_strata {
                let picking_sh = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("伴随分片 / N-gram (--shard)")).weak())
                        .on_hover_text(i18n::t(
                            "Qwen4 等模型的附加分片或 N-gram GGUF 文件路径（如 ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf），可保留原名不必改名成 00002",
                        ));
                    let sh_btns_w = if self.m_edit.shard.trim().is_empty() { 185.0 } else { 245.0 };
                    let sh_w = (ui.available_width() - sh_btns_w)
                        .clamp(120.0, 430.0)
                        .min(ui.available_width().max(80.0));
                    ui.add_enabled(
                        !engine_switch_busy,
                        egui::TextEdit::singleline(&mut self.m_edit.shard)
                            .desired_width(sh_w)
                            .hint_text(i18n::t("可选，如 ngram/*-ngram-*.gguf")),
                    );
                    use egui_phosphor::regular as icons;
                    if ui
                        .add_enabled_ui(!picking_sh && !engine_switch_busy, |ui| {
                            theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("浏览…"), false)
                        })
                        .inner
                        .clicked()
                    {
                        let model_name = m.name.clone();
                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedShardForModel {
                            model_name,
                            path: pick_mmproj_file(),
                        });
                    }
                    let bg_busy_scan = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
                    if ui
                        .add_enabled_ui(!bg_busy_scan && !engine_switch_busy, |ui| {
                            theme::small_icon_button(ui, icons::MAGNIFYING_GLASS, i18n::t("自动扫描"), false)
                        })
                        .inner
                        .on_hover_text(i18n::t("扫描同目录及已配置模型目录下的其它子文件夹，自动填入可复用的 --shard 与视觉文件"))
                        .clicked()
                    {
                        let ep = self.edit_path.clone();
                        let dirs = self.config.model_dirs.clone();
                        let mname = m.name.clone();
                        let need_mm = self.edit_mmproj.trim().is_empty();
                        if self.spawn_bg_ui(ui.ctx(), move || {
                            let comps = script::find_model_companions_in_dirs(&ep, &dirs);
                            let mmproj = if need_mm {
                                script::find_mmproj_in_dirs(&ep, &dirs)
                            } else {
                                None
                            };
                            BgUiResult::AutoScanModelCompanions {
                                model_name: mname,
                                model_path: ep,
                                shard: comps.ngram,
                                mmproj,
                            }
                        }) {
                            self.set_msg(i18n::t("正在后台扫描伴随文件…"), false);
                        }
                    }
                    if !self.m_edit.shard.trim().is_empty()
                        && ui
                            .add_enabled_ui(!engine_switch_busy, |ui| {
                                theme::small_icon_button(ui, icons::X, i18n::t("清除"), false)
                            })
                            .inner
                            .clicked()
                    {
                        self.m_edit.shard.clear();
                    }
                });
                let sh_check = self.m_edit.shard.trim().to_string();
                if !sh_check.is_empty() && !file_exists_cached(&sh_check) {
                    ui.colored_label(
                        theme::readable_accent(theme::ERR, dark),
                        i18n::t("⚠ 伴随文件不存在（可能已被移动或删除）"),
                    );
                }
            } else {
                let picking_ple = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                let mut auto_find_ple = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("PLE 权重 (--ple-gguf)")).weak())
                        .on_hover_text(i18n::t(
                            "Qwen4 等模型所需的 Per-Layer Embeddings 权重（*-PLE-*.gguf）；若在其他模型目录，启动 Strata 时会自动在当前模型目录创建 0 空间硬链接",
                        ));
                    let ple_btns_w = if self.m_edit.ple_gguf.trim().is_empty() { 185.0 } else { 245.0 };
                    let ple_w = (ui.available_width() - ple_btns_w)
                        .clamp(120.0, 430.0)
                        .min(ui.available_width().max(80.0));
                    ui.add_enabled(
                        !engine_switch_busy,
                        egui::TextEdit::singleline(&mut self.m_edit.ple_gguf)
                            .desired_width(ple_w)
                            .hint_text(i18n::t("可选，如 *-PLE-Q8_0.gguf")),
                    );
                    use egui_phosphor::regular as icons;
                    if ui
                        .add_enabled_ui(!picking_ple && !engine_switch_busy, |ui| {
                            theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("浏览…"), false)
                        })
                        .inner
                        .clicked()
                    {
                        let model_name = m.name.clone();
                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedPleForModel {
                            model_name,
                            path: pick_gguf_file(),
                        });
                    }
                    let bg_busy_ple = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
                    if ui
                        .add_enabled_ui(!bg_busy_ple && !engine_switch_busy, |ui| {
                            theme::small_icon_button(ui, icons::MAGNIFYING_GLASS, i18n::t("自动查找"), false)
                        })
                        .inner
                        .on_hover_text(i18n::t("扫描当前目录、兄弟模型目录及已配置模型目录中共享的 *-PLE-*.gguf"))
                        .clicked()
                    {
                        auto_find_ple = true;
                    }
                    if !self.m_edit.ple_gguf.trim().is_empty()
                        && ui
                            .add_enabled_ui(!engine_switch_busy, |ui| {
                                theme::small_icon_button(ui, icons::X, i18n::t("清除"), false)
                            })
                            .inner
                            .clicked()
                    {
                        self.m_edit.ple_gguf.clear();
                    }
                });
                if auto_find_ple {
                    let ep = self.edit_path.clone();
                    let dirs = self.config.model_dirs.clone();
                    let mname = m.name.clone();
                    if self.spawn_bg_ui(ui.ctx(), move || {
                        let ple = script::find_shared_ple_file(&ep, &dirs);
                        BgUiResult::AutoFindSharedPle {
                            model_name: mname,
                            model_path: ep,
                            ple,
                        }
                    }) {
                        self.set_msg(i18n::t("正在后台查找共享 PLE 权重…"), false);
                    }
                }
                let ple_check = self.m_edit.ple_gguf.trim().to_string();
                if !ple_check.is_empty() && !file_exists_cached(&ple_check) {
                    ui.colored_label(
                        theme::readable_accent(theme::ERR, dark),
                        i18n::t("⚠ PLE 权重文件不存在（可能已被移动或删除）"),
                    );
                } else if !ple_check.is_empty() {
                    let ple_dir = std::path::Path::new(&ple_check).parent();
                    let mod_dir = std::path::Path::new(self.edit_path.trim()).parent();
                    if ple_dir.is_some() && mod_dir.is_some() && ple_dir != mod_dir {
                        ui.label(
                            egui::RichText::new(i18n::t(
                                "启动 Strata 时将自动在模型目录创建硬链接（0 额外磁盘占用）供 strata launch 识别",
                            ))
                            .weak()
                            .size(11.5),
                        );
                    }
                }
            }

            // 分片管理（多片 GGUF）：优先自动跨子目录复用，也支持逐个分片手动浏览/挑选或恢复自动
            let live_shard_overrides = self
                .model_store
                .models
                .iter()
                .find(|x| x.name == m.name)
                .map(|x| x.shard_overrides.clone())
                .unwrap_or_else(|| m.shard_overrides.clone());
            let eff_legacy_shard = if is_strata { "" } else { self.m_edit.shard.trim() };
            if let Some(sh_sum) = resolved_model_shards_cached(
                ui.ctx(),
                &self.edit_path,
                &live_shard_overrides,
                eff_legacy_shard,
            ) {
                let mut pick_slot: Option<u32> = None;
                let mut set_slot: Option<(u32, String)> = None;
                let mut clear_slot: Option<u32> = None;
                let mut clear_all_slots = false;
                let mut rescan_shards = false;
                let picking_slot = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                let ok_col = theme::readable_accent(egui::Color32::from_rgb(70, 200, 120), dark);
                let info_col = theme::readable_accent(egui::Color32::from_rgb(90, 180, 240), dark);
                let warn_col = theme::readable_accent(theme::WARN, dark);
                let err_col = theme::readable_accent(theme::ERR, dark);

                ui.add_space(4.0);
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(crate::tf!(
                                "分片管理 ({}/{})",
                                sh_sum.present,
                                sh_sum.total
                            ))
                            .strong()
                            .size(12.0),
                        );
                        if sh_sum.missing.is_empty() && sh_sum.broken_manual.is_empty() {
                            if sh_sum.manual > 0 {
                                theme::chip(
                                    ui,
                                    &crate::tf!("手动指定 {} ✓", sh_sum.manual),
                                    info_col,
                                );
                            } else if sh_sum.reused > 0 {
                                theme::chip(
                                    ui,
                                    &crate::tf!("跨目录复用 {} ✓", sh_sum.reused),
                                    ok_col,
                                );
                            } else {
                                theme::chip(ui, i18n::t("全部就绪 ✓"), ok_col);
                            }
                        } else {
                            theme::chip(
                                ui,
                                &crate::tf!("缺 {} 个分片", sh_sum.missing.len()),
                                if sh_sum.missing.len() == 1 && !is_strata {
                                    warn_col
                                } else {
                                    err_col
                                },
                            );
                        }
                        if theme::small_icon_button_enabled(
                            ui,
                            !engine_switch_busy,
                            egui_phosphor::regular::ARROWS_CLOCKWISE,
                            i18n::t("重新识别"),
                            false,
                        )
                        .on_hover_text(i18n::t(
                            "重新扫描当前目录与已配置模型目录下的其它子文件夹寻找可复用分片",
                        ))
                        .clicked()
                        {
                            rescan_shards = true;
                        }
                        if !live_shard_overrides.is_empty()
                            && theme::small_icon_button_enabled(
                                ui,
                                !engine_switch_busy,
                                egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE,
                                i18n::t("恢复全部自动"),
                                false,
                            )
                            .clicked()
                        {
                            clear_all_slots = true;
                        }
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t(
                                "优先自动识别同目录与模型目录子文件夹中的可复用分片，也可逐片手动指定（启动时自动 0 字节硬链接挂载）",
                            ))
                            .weak()
                            .size(11.0),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    for s in &sh_sum.shards {
                        if s.index <= 1 {
                            continue;
                        }
                        let row_w = ui.available_width().max(160.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(row_w, 26.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if live_shard_overrides.contains_key(&s.index)
                                    && ui
                                        .add_enabled_ui(!engine_switch_busy, |ui| {
                                            theme::small_icon_button(
                                                ui,
                                                egui_phosphor::regular::X,
                                                i18n::t("恢复自动"),
                                                false,
                                            )
                                        })
                                        .inner
                                        .clicked()
                                {
                                    clear_slot = Some(s.index);
                                }
                                let show_cand_menu = !s.candidates.is_empty()
                                    && (s.candidates.len() > 1
                                        || s.source != script::ShardSource::AutoReused);
                                if show_cand_menu && !engine_switch_busy {
                                    ui.menu_button(i18n::t("候选 ▾"), |ui| {
                                        for cand in &s.candidates {
                                            let cp = std::path::Path::new(cand);
                                            let cname = cp
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or(cand.as_str());
                                            let cparent = cp
                                                .parent()
                                                .and_then(|d| d.file_name())
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("");
                                            let clabel = if cparent.is_empty() {
                                                cname.to_string()
                                            } else {
                                                format!("{}  [{}]", cname, cparent)
                                            };
                                            let active = s.path.as_deref() == Some(cand.as_str());
                                            if ui
                                                .selectable_label(active, clabel)
                                                .on_hover_text(cand)
                                                .clicked()
                                            {
                                                set_slot = Some((s.index, cand.clone()));
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                }
                                if ui
                                    .add_enabled_ui(!picking_slot && !engine_switch_busy, |ui| {
                                        theme::small_icon_button(
                                            ui,
                                            egui_phosphor::regular::FOLDER_OPEN,
                                            i18n::t("浏览…"),
                                            false,
                                        )
                                    })
                                    .inner
                                    .clicked()
                                {
                                    pick_slot = Some(s.index);
                                }
                                let left_w = ui.available_width().max(40.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(left_w, 26.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(format!("#{:05}", s.index))
                                                .monospace()
                                                .strong()
                                                .size(11.5),
                                        );
                                        let is_broken = sh_sum.broken_manual.contains(&s.index);
                                        let (badge_txt, badge_col) = match s.source {
                                            script::ShardSource::Local => (i18n::t("同目录"), ok_col),
                                            script::ShardSource::AutoReused => (i18n::t("跨目录复用"), ok_col),
                                            script::ShardSource::Manual => (i18n::t("手动指定"), info_col),
                                            script::ShardSource::Missing if is_broken => {
                                                (i18n::t("路径失效"), err_col)
                                            }
                                            script::ShardSource::Missing => (i18n::t("缺失"), err_col),
                                        };
                                        theme::chip(ui, badge_txt, badge_col);
                                        if let Some(ref sp) = s.path {
                                            let p = std::path::Path::new(sp);
                                            let fname = p
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or(sp.as_str());
                                            let parent = p
                                                .parent()
                                                .and_then(|d| d.file_name())
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("");
                                            let shown = if matches!(
                                                s.source,
                                                script::ShardSource::AutoReused
                                                    | script::ShardSource::Manual
                                            ) && !parent.is_empty()
                                            {
                                                format!("{}  [{}]", fname, parent)
                                            } else {
                                                fname.to_string()
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(shown)
                                                        .monospace()
                                                        .size(11.0),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(sp);
                                        } else {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&s.expected_filename)
                                                        .weak()
                                                        .monospace()
                                                        .size(11.0),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    },
                                );
                            },
                        );
                    }
                });

                if rescan_shards {
                    invalidate_model_file_status_cache(&self.edit_path);
                    self.set_msg(i18n::t("已刷新跨目录分片识别缓存"), false);
                }
                if let Some(idx) = pick_slot {
                    let model_name = m.name.clone();
                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedShardSlotForModel {
                        model_name,
                        shard_index: idx,
                        path: pick_gguf_file(),
                    });
                }
                if set_slot.is_some() || clear_slot.is_some() || clear_all_slots {
                    let prev_models = self.model_store.models.clone();
                    if let Some(entry) =
                        self.model_store.models.iter_mut().find(|x| x.name == m.name)
                    {
                        if clear_all_slots {
                            for old in entry.shard_overrides.values() {
                                invalidate_file_exists_cache(old);
                            }
                            entry.shard_overrides.clear();
                        } else if let Some(cidx) = clear_slot {
                            if let Some(old) = entry.shard_overrides.remove(&cidx) {
                                invalidate_file_exists_cache(&old);
                            }
                        } else if let Some((sidx, spath)) = set_slot.clone() {
                            if let Some(old) = entry.shard_overrides.get(&sidx) {
                                invalidate_file_exists_cache(old);
                            }
                            invalidate_file_exists_cache(&spath);
                            entry.shard_overrides.insert(sidx, spath);
                        }
                    }
                    invalidate_model_file_status_cache(&self.edit_path);
                    invalidate_resolved_shards_cache(&self.edit_path);
                    if self.save_models() {
                        saved_in_frame = true;
                        self.sync_router();
                        if clear_all_slots {
                            self.set_msg(i18n::t("已清除所有手动分片指定，恢复自动识别"), false);
                        } else if let Some(cidx) = clear_slot {
                            self.set_msg(
                                crate::tf!("第 {} 分片已恢复自动识别", format!("{:05}", cidx)),
                                false,
                            );
                        } else if let Some((sidx, _)) = set_slot {
                            self.set_msg(
                                crate::tf!("已指定第 {} 分片文件", format!("{:05}", sidx)),
                                false,
                            );
                        }
                    } else {
                        self.model_store.models = prev_models;
                    }
                }
            }

            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("自定义标签")).weak());
                let tags_w = (ui.available_width() - 4.0).clamp(120.0, 430.0);
                ui.add_enabled(
                    !engine_switch_busy,
                    egui::TextEdit::singleline(&mut self.edit_tags)
                        .desired_width(tags_w)
                        .hint_text(i18n::t("如 主力, 翻译, 工作（逗号或空格分隔）")),
                );
            });
            if !m.tags.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for utag in &m.tags {
                        let active = self.sidebar_tag_filter.eq_ignore_ascii_case(utag);
                        if theme::pill(ui, &format!("#{}", utag), active)
                            .on_hover_text(i18n::t("点击筛选该标签"))
                            .clicked()
                        {
                            if active {
                                self.sidebar_tag_filter.clear();
                            } else {
                                self.sidebar_tag_filter = utag.clone();
                            }
                        }
                    }
                });
            }
            if model_file_exists {
                let comps = model_companions_cached(ui.ctx(), &self.edit_path);
                if !comps.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("关联组件")).weak().size(11.5));
                        let ok_col = theme::readable_accent(egui::Color32::from_rgb(70, 200, 120), dark);
                        if let Some(p) = &comps.ple_gguf {
                            theme::chip(ui, "PLE ✓", ok_col).on_hover_text(p);
                            if !is_strata
                                && !engine_switch_busy
                                && self.m_edit.shard.trim().is_empty()
                                && theme::small_soft_accent_button(
                                    ui,
                                    egui_phosphor::regular::LINK_SIMPLE,
                                    i18n::t("设为 --shard"),
                                )
                                .clicked()
                            {
                                self.m_edit.shard = p.clone();
                                self.set_msg(i18n::t("已填入 --shard（点「保存修改」生效）"), false);
                            } else if is_strata
                                && !engine_switch_busy
                                && self.m_edit.ple_gguf.trim().is_empty()
                                && theme::small_soft_accent_button(
                                    ui,
                                    egui_phosphor::regular::LINK_SIMPLE,
                                    i18n::t("设为 --ple-gguf"),
                                )
                                .clicked()
                            {
                                self.m_edit.ple_gguf = p.clone();
                                self.set_msg(i18n::t("已填入 --ple-gguf（点「保存修改」生效）"), false);
                            }
                        }
                        if let Some(p) = &comps.mtp {
                            theme::chip(ui, "MTP ✓", ok_col).on_hover_text(p);
                            if is_strata
                                && !engine_switch_busy
                                && !self.m_edit.mtp.trim().eq_ignore_ascii_case("on")
                                && theme::small_soft_accent_button(
                                    ui,
                                    egui_phosphor::regular::LINK_SIMPLE,
                                    i18n::t("开启 --mtp"),
                                )
                                .clicked()
                            {
                                self.m_edit.mtp = "on".to_string();
                                self.set_msg(i18n::t("已开启 --mtp on（点「保存修改」生效）"), false);
                            }
                        }
                        if let Some(p) = &comps.dflash {
                            theme::chip(ui, "DFlash2 ✓", ok_col).on_hover_text(p);
                        }
                        if let Some(p) = &comps.expert_profile {
                            theme::chip(ui, "Expert ✓", ok_col).on_hover_text(p);
                        }
                        if let Some(p) = &comps.ngram {
                            theme::chip(ui, "N-gram ✓", ok_col).on_hover_text(p);
                            if !is_strata
                                && !engine_switch_busy
                                && self.m_edit.shard.trim().is_empty()
                                && theme::small_soft_accent_button(
                                    ui,
                                    egui_phosphor::regular::LINK_SIMPLE,
                                    i18n::t("设为 --shard"),
                                )
                                .clicked()
                            {
                                self.m_edit.shard = p.clone();
                                self.set_msg(i18n::t("已填入 --shard（点「保存修改」生效）"), false);
                            }
                        }
                        if let Some(p) = &comps.engram {
                            theme::chip(ui, "Engram ✓", ok_col).on_hover_text(p);
                        }
                        if let Some(p) = &comps.tokenizer {
                            theme::chip(ui, "Tokenizer ✓", ok_col).on_hover_text(p);
                        }
                    });
                }
            }
            if is_strata {
                let strata_bin = self.strata_bin_cached();
                if let Some(cfg_path) = matched_strata_cfg_cached(ui.ctx(), &m.path, &strata_bin) {
                    let cfg_str = cfg_path.display().to_string();
                    let cfg_name = cfg_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&cfg_str)
                        .to_string();
                    let cfg_comps = strata_cfg_companions_cached(ui.ctx(), &cfg_path);
                    let mut sync_from_json = false;
                    let mut import_as_script = false;
                    let mut reveal_json = false;
                    ui.add_space(4.0);
                    theme::card(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(i18n::t("关联 Strata 运行配置"))
                                    .strong()
                                    .size(12.0),
                            );
                            ui.monospace(&cfg_name).on_hover_text(&cfg_str);
                        });
                        if !cfg_comps.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for (lbl, cpath, ok) in &cfg_comps {
                                    let disp_lbl = companion_display_label(lbl);
                                    let (chip_txt, chip_col) = if *ok {
                                        (
                                            format!("{} ✓", disp_lbl),
                                            theme::readable_accent(egui::Color32::from_rgb(70, 200, 120), dark),
                                        )
                                    } else {
                                        (
                                            crate::tf!("⚠ {} 缺失", disp_lbl),
                                            theme::readable_accent(theme::ERR, dark),
                                        )
                                    };
                                    theme::chip(ui, &chip_txt, chip_col).on_hover_text(cpath);
                                }
                            });
                        }
                        ui.horizontal_wrapped(|ui| {
                            use egui_phosphor::regular as icons;
                            if ui
                                .add_enabled_ui(!engine_switch_busy, |ui| {
                                    theme::small_soft_accent_button(
                                        ui,
                                        icons::ARROWS_CLOCKWISE,
                                        i18n::t("从 JSON 同步参数"),
                                    )
                                })
                                .inner
                                .on_hover_text(i18n::t(
                                    "重新读取关联 JSON 中的上下文、KV、投机草稿、视觉及 PLE/N-gram 路径",
                                ))
                                .clicked()
                            {
                                sync_from_json = true;
                            }
                            let already_script =
                                script::find_existing_script_for_strata_json(&self.scripts, &cfg_path).is_some();
                            let script_btn_lbl = if already_script {
                                i18n::t("打开关联脚本")
                            } else {
                                i18n::t("导入为脚本")
                            };
                            let script_btn_tip = if already_script {
                                i18n::t("该 Strata 配置已导入为脚本，点击直接跳转")
                            } else {
                                i18n::t(
                                    "导入为脚本后可直接在脚本调参页编辑 JSON 专属加载项（PLE/MTP/Expert/Pack/环境变量）",
                                )
                            };
                            if theme::small_icon_button(
                                ui,
                                if already_script { icons::ARROW_SQUARE_OUT } else { icons::FILE_PLUS },
                                script_btn_lbl,
                                false,
                            )
                            .on_hover_text(script_btn_tip)
                            .clicked()
                            {
                                import_as_script = true;
                            }
                            if theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("打开所在位置"), false).clicked() {
                                reveal_json = true;
                            }
                        });
                    });
                    if reveal_json {
                        match script::reveal_file(&cfg_path) {
                            Ok(msg) => self.set_msg(msg, false),
                            Err(e) => self.set_msg(e, true),
                        }
                    }
                    if sync_from_json {
                        let prev_models = self.model_store.models.clone();
                        let mut changed_paths: Vec<(String, String)> = Vec::new();
                        let applied = if let Some(entry) =
                            self.model_store.models.iter_mut().find(|x| x.name == m.name)
                        {
                            let old_mmproj = entry.mmproj.clone();
                            let old_ple = entry.params.ple_gguf.clone();
                            let old_ngram = entry.params.ngram.clone();
                            if script::apply_strata_config_to_model(
                                &cfg_path,
                                &mut entry.params,
                                &mut entry.mmproj,
                            ) {
                                if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                                    entry.sync_active_profile();
                                }
                                for (old, new) in [
                                    (old_mmproj, entry.mmproj.clone()),
                                    (old_ple, entry.params.ple_gguf.clone()),
                                    (old_ngram, entry.params.ngram.clone()),
                                ] {
                                    if old != new {
                                        changed_paths.push((old, new));
                                    }
                                }
                                self.m_edit = entry.params.clone();
                                self.edit_mmproj = entry.mmproj.clone();
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if applied {
                            if self.save_models() {
                                for (old, new) in changed_paths {
                                    invalidate_file_exists_cache(&old);
                                    invalidate_file_exists_cache(&new);
                                }
                                saved_in_frame = true;
                                self.sync_router();
                                invalidate_matched_strata_cfg_cache();
                                invalidate_strata_cfg_companions_cache(&cfg_path);
                                self.set_msg(
                                    crate::tf!("已从 {} 同步 Strata 参数与伴随文件", cfg_name),
                                    false,
                                );
                            } else {
                                self.model_store.models = prev_models;
                                self.edit_key = None;
                            }
                        } else {
                            self.set_msg(i18n::t("读取关联 Strata 配置失败"), true);
                        }
                    }
                    if import_as_script {
                        let _ = self.import_or_jump_strata_json(&cfg_path, Tab::Tune);
                    }
                }
            }

            ui.separator();
            let mut copy_from_peer: Option<(String, model_store::ModelParams)> = None;
            let peers: Vec<(String, model_store::ModelParams)> = self
                .model_store
                .models
                .iter()
                .filter(|x| {
                    x.name != m.name
                        && (script::resolve_engine(x) == "strata") == is_strata
                })
                .map(|x| (x.name.clone(), x.params.clone()))
                .collect();
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("启动参数（改完点保存，下次启动生效）")).weak());
                if !peers.is_empty() {
                    ui.add_enabled_ui(!engine_switch_busy, |ui| {
                        ui.menu_button(i18n::t("复制参数自…"), |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(240.0)
                                .show(ui, |ui| {
                                    for (pname, pparams) in &peers {
                                        if ui.button(pname).clicked() {
                                            copy_from_peer = Some((pname.clone(), pparams.clone()));
                                            ui.close_menu();
                                        }
                                    }
                                });
                        });
                    });
                }
            });
            if let Some((pname, mut pparams)) = copy_from_peer {
                // 保留当前模型自身的伴随文件路径与独立鉴权设置，避免跨模型串用
                pparams.shard = self.m_edit.shard.clone();
                pparams.ple_gguf = self.m_edit.ple_gguf.clone();
                pparams.ngram = self.m_edit.ngram.clone();
                pparams.cache_disk = self.m_edit.cache_disk.clone();
                pparams.api_key = self.m_edit.api_key.clone();
                pparams.no_api_key = self.m_edit.no_api_key;
                self.m_edit = pparams;
                self.set_msg(
                    crate::tf!("已从 {} 复制参数到编辑区（点「保存修改」生效）", pname),
                    false,
                );
            }
            if ui
                .add_enabled_ui(!engine_switch_busy, |ui| {
                    self.custom_presets_bar(ui, if is_strata { "strata" } else { "llama" })
                })
                .inner
            {
                let prev_models = self.model_store.models.clone();
                if let Some(entry) =
                    self.model_store.models.iter_mut().find(|x| x.name == m.name)
                {
                    entry.params = self.m_edit.clone();
                    if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                        entry.sync_active_profile();
                    }
                }
                if self.save_models() {
                    saved_in_frame = true;
                    self.sync_router();
                } else {
                    self.model_store.models = prev_models;
                    self.edit_key = None;
                }
            }
            ui.add_enabled_ui(!engine_switch_busy, |ui| {
                egui::Grid::new("model_param_grid")
                    .num_columns(3)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        let t = m.tuned.clone();
                        if is_strata {
                            param_row(ui, i18n::t("上下文 ctx"), &mut self.m_edit.ctx, i18n::t("如 128k"), "");
                            param_row(ui, i18n::t("并发 parallel"), &mut self.m_edit.parallel, i18n::t("留空=自动"), "");
                        } else {
                            param_row(ui, i18n::t("上下文 ctx"), &mut self.m_edit.ctx, i18n::t("如 8192"), &t.ctx);
                            param_row(ui, i18n::t("GPU 层数 ngl"), &mut self.m_edit.ngl, i18n::t("如 99"), &t.ngl);
                            param_row(ui, i18n::t("FlashAttn fa"), &mut self.m_edit.fa, "auto / on / off", &t.fa);
                            param_row(ui, i18n::t("线程数 threads"), &mut self.m_edit.threads, i18n::t("如 12"), &t.threads);
                            param_row(ui, i18n::t("批大小 batch"), &mut self.m_edit.batch, i18n::t("如 2048"), &t.batch);
                            param_row(ui, i18n::t("并发 parallel"), &mut self.m_edit.parallel, i18n::t("如 1"), &t.parallel);
                        }
                    });

                // 额外参数用多行框：参数多了能换行，不会被遮住
                ui.add_space(4.0);
                ui.label(egui::RichText::new(i18n::t("额外参数")).weak());
                ui.add(
                    egui::TextEdit::multiline(&mut self.m_edit.extra)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text(if is_strata {
                            i18n::t("如 --turbo --kv fp8\n可以换行写，更多 Strata 选项请到「调参」页设置")
                        } else {
                            i18n::t("如 --jinja --temp 0.7 --load-mode none\n可以换行写，也可以一次填很多个")
                        }),
                );
            });
            ui.add(
                egui::Label::new(
                    egui::RichText::new(if is_strata {
                        i18n::t("整段原样追加到 strata launch 命令行最后；换行当空格处理")
                    } else {
                        i18n::t(
                            "整段原样追加到 llama-server 命令行最后；换行当空格处理，后面的参数覆盖前面的",
                        )
                    })
                    .weak()
                    .size(11.0),
                )
                .wrap(),
            );

            ui.add_space(8.0);
            let manual_save = ui
                .horizontal_wrapped(|ui| {
                    let clicked = ui
                        .add_enabled_ui(!engine_switch_busy, |ui| {
                            theme::small_icon_button(
                                ui,
                                egui_phosphor::regular::FLOPPY_DISK,
                                i18n::t("保存修改"),
                                true,
                            )
                        })
                        .inner
                        .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
                        .clicked();
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t("端口、备注、标签与常用参数修改后自动保存"))
                                .weak()
                                .size(11.0),
                        )
                        .wrap(),
                    );
                    clicked
                })
                .inner;
            let raw_np = self.edit_port.trim();
            let (np, port_ok) = if raw_np.is_empty() {
                (String::new(), true)
            } else if let Some(n) = script::normalize_port_token(raw_np)
                .parse::<u16>()
                .ok()
                .filter(|&n| n > 0)
            {
                (n.to_string(), true)
            } else {
                (raw_np.to_string(), false)
            };
            let npath = self.edit_path.trim().to_string();
            let nmmproj = self.edit_mmproj.trim().to_string();
            let ntags = crate::ui::library::parse_tags_input(&self.edit_tags);
            let mut nparams = self.m_edit.clone();
            nparams.shard = nparams.shard.trim().to_string();
            nparams.ple_gguf = nparams.ple_gguf.trim().to_string();
            nparams.ngram = nparams.ngram.trim().to_string();
            let live_cur = self
                .model_store
                .models
                .iter()
                .find(|x| x.name == m.name)
                .unwrap_or(m);
            let cur_port = script::normalize_port_token(&live_cur.port);
            let eff_old_port = if cur_port.is_empty() {
                script::model_default_port(live_cur).to_string()
            } else {
                cur_port.clone()
            };
            let port_changed = if np.is_empty() {
                !cur_port.is_empty()
            } else {
                np != eff_old_port
            };
            let identity_locked_change =
                model_active && (port_changed || npath != live_cur.path);
            let non_identity_changed = nmmproj != live_cur.mmproj
                || self.edit_note != live_cur.note
                || ntags != live_cur.tags
                || nparams != live_cur.params;
            let auto_save_changed = non_identity_changed || (!model_active && port_changed);
            let do_auto_save = !manual_save
                && !saved_in_frame
                && !engine_switch_busy
                && auto_save_changed
                && (model_active || port_ok)
                && self.autosave_ready(ui.ctx());
            if manual_save || do_auto_save {
                if manual_save && identity_locked_change {
                    self.set_msg(i18n::t("模型运行中，需先停止后才能修改路径或端口"), true);
                } else if !model_active && !port_ok {
                    self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                } else if manual_save && npath.is_empty() {
                    self.set_msg(i18n::t("模型路径不能为空"), true);
                } else {
                    let prev_models = self.model_store.models.clone();
                    let nnote = self.edit_note.clone();
                    if let Some(entry) =
                        self.model_store.models.iter_mut().find(|x| x.name == m.name)
                    {
                        let path_changed = manual_save && entry.path != npath;
                        let mmproj_edited = entry.mmproj != nmmproj;
                        let old_path = entry.path.clone();
                        let old_mmproj = entry.mmproj.clone();
                        let old_shard = entry.params.shard.clone();
                        let old_ple = entry.params.ple_gguf.clone();
                        let old_ngram = entry.params.ngram.clone();
                        if !model_active
                            && (port_changed
                                || (manual_save
                                    && (!script::normalize_port_token(&entry.port).is_empty()
                                        || np.is_empty())))
                        {
                            entry.port = np.clone();
                        }
                        if manual_save {
                            entry.path = npath.clone();
                        }
                        entry.mmproj = nmmproj.clone();
                        entry.note = nnote;
                        entry.tags = ntags;
                        entry.params = nparams;
                        if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                            entry.sync_active_profile();
                        }
                        if mmproj_edited {
                            invalidate_file_exists_cache(&old_mmproj);
                            invalidate_file_exists_cache(&nmmproj);
                        }
                        if old_shard != entry.params.shard {
                            invalidate_file_exists_cache(&old_shard);
                            invalidate_file_exists_cache(&entry.params.shard);
                        }
                        if old_ple != entry.params.ple_gguf {
                            invalidate_file_exists_cache(&old_ple);
                            invalidate_file_exists_cache(&entry.params.ple_gguf);
                        }
                        if old_ngram != entry.params.ngram {
                            invalidate_file_exists_cache(&old_ngram);
                            invalidate_file_exists_cache(&entry.params.ngram);
                        }
                        if path_changed {
                            if !entry.shard_overrides.is_empty() {
                                let old_stem = std::path::Path::new(&old_path)
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_ascii_lowercase();
                                let new_stem = std::path::Path::new(&npath)
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_ascii_lowercase();
                                if old_stem != new_stem {
                                    entry.shard_overrides.clear();
                                }
                            }
                            invalidate_file_exists_cache(&old_path);
                            invalidate_file_exists_cache(&npath);
                            invalidate_model_file_status_cache(&old_path);
                            invalidate_model_file_status_cache(&npath);
                            invalidate_gguf_meta_cache(&old_path);
                            invalidate_gguf_meta_cache(&npath);
                            crate::invalidate_all_companion_caches();
                            crate::ui::invalidate_matched_strata_cfg_cache();
                            let fsz = total_model_file_size(std::path::Path::new(&npath));
                            if fsz > 0 {
                                entry.file_size = fsz;
                            }
                            let is_strata_ext = script::is_strata_file(&npath);
                            if is_strata_ext && entry.engine.trim().eq_ignore_ascii_case("llama") {
                                let _ = entry.switch_engine("strata");
                            }
                            entry.arch = if is_strata_ext {
                                String::new()
                            } else {
                                script::read_gguf_meta(&npath)
                                    .map(|g| g.arch)
                                    .unwrap_or_default()
                            };
                            let mm_missing = !entry.mmproj.is_empty()
                                && !file_exists_cached(&entry.mmproj);
                            if !mmproj_edited && (entry.mmproj.is_empty() || mm_missing) {
                                if let Some(mm) = script::find_mmproj(&npath) {
                                    invalidate_file_exists_cache(&entry.mmproj);
                                    invalidate_file_exists_cache(&mm);
                                    entry.mmproj = mm;
                                }
                            }
                        }
                    }
                    if self.save_models() {
                        self.sync_router();
                        if manual_save {
                            self.edit_key = None;
                            self.set_msg(crate::tf!("{} 已保存", m.name), false);
                        }
                    } else {
                        self.model_store.models = prev_models;
                        self.edit_key = None;
                    }
                }
            }
            if mrunning {
                let strata_opt = if is_strata {
                    Some(UsageStrata::ModelPreset {
                        cache_id: format!("m:{}", m.name),
                        preset: script::strata_model_preset(m),
                        no_api_key: m.params.no_api_key,
                        api_key: m.params.api_key.clone(),
                    })
                } else {
                    None
                };
                let qkey = format!("m:{}", m.name);
                self.quick_chat_drawer(ui, &qkey, mport, strata_opt);
            }
        });
    }
}
