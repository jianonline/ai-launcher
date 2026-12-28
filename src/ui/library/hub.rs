//! 模型库 HuggingFace / ModelScope 在线下载面板。

use super::*;

impl App {
    pub(super) fn render_hub_download_panel(&mut self, ui: &mut egui::Ui, picking: bool) -> bool {
        let mut do_clean_parts = false;
        let hub_fetching = self.hub_fetch_busy.load(std::sync::atomic::Ordering::SeqCst);
        let hub_downloading = self.hub_dl_busy.load(std::sync::atomic::Ordering::SeqCst);
        if self.show_hub_download || hub_downloading {
            ui.add_space(4.0);
            let mut do_hub_fetch = false;
            let mut do_hub_pick_dir = false;
            let mut do_hub_start_dl = false;
            let mut do_hub_cancel_dl = false;
            let bg_busy_hub = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
            let dark = ui.visuals().dark_mode;
            theme::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("在线下载模型")).strong().size(12.5));
                    ui.add_enabled_ui(!hub_fetching && !hub_downloading, |ui| {
                        for (src, lbl) in [
                            (crate::model_hub::HubSource::HuggingFace, "HuggingFace"),
                            (crate::model_hub::HubSource::ModelScope, "ModelScope"),
                        ] {
                            if theme::pill(ui, lbl, self.hub_source == src).clicked() {
                                self.hub_source = src;
                            }
                        }
                        if self.hub_source == crate::model_hub::HubSource::HuggingFace {
                            ui.checkbox(&mut self.hub_hf_mirror, "HF-Mirror");
                        }
                    });
                    if ui
                        .add_enabled_ui(!hub_downloading && !bg_busy_hub, |ui| {
                            theme::small_icon_button(
                                ui,
                                egui_phosphor::regular::BROOM,
                                i18n::t("清理残留 (.part / .download)"),
                                false,
                            )
                        })
                        .inner
                        .on_hover_text(i18n::t("后台扫描并清理下载目录与模型目录中残留的 .part 与 Strata .download 临时文件"))
                        .on_disabled_hover_text(i18n::t("正在下载或执行后台任务，请稍候"))
                        .clicked()
                    {
                        do_clean_parts = true;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let in_w = (ui.available_width() - 120.0)
                        .clamp(140.0, 420.0)
                        .min(ui.available_width().max(80.0));
                    let resp = ui.add_enabled(
                        !hub_fetching && !hub_downloading,
                        egui::TextEdit::singleline(&mut self.hub_input)
                            .desired_width(in_w)
                            .hint_text(i18n::t("输入 owner/repo、HuggingFace / ModelScope 链接或 .gguf 直链…")),
                    );
                    if ui
                        .add_enabled_ui(!hub_fetching && !hub_downloading, |ui| {
                            theme::small_soft_accent_button(
                                ui,
                                egui_phosphor::regular::MAGNIFYING_GLASS,
                                i18n::t("解析文件列表"),
                            )
                        })
                        .inner
                        .on_disabled_hover_text(i18n::t("正在解析或下载中，请稍候"))
                        .clicked()
                        || ((resp.lost_focus() || resp.has_focus())
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && !hub_fetching
                            && !hub_downloading)
                    {
                        do_hub_fetch = true;
                    }
                    if hub_fetching {
                        ui.spinner();
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("保存目录")).weak().size(11.5));
                    let dir_w = (ui.available_width() - 100.0)
                        .clamp(120.0, 380.0)
                        .min(ui.available_width().max(80.0));
                    let dir_resp = ui.add_enabled(
                        !hub_downloading,
                        egui::TextEdit::singleline(&mut self.hub_download_dir).desired_width(dir_w),
                    );
                    let commit_dir = dir_resp.lost_focus()
                        || (dir_resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if commit_dir {
                        let trimmed: String = self
                            .hub_download_dir
                            .trim()
                            .chars()
                            .filter(|c| !c.is_control())
                            .collect();
                        if trimmed != self.config.hub_download_dir {
                            let prev = self.config.hub_download_dir.clone();
                            self.config.hub_download_dir = trimmed.clone();
                            if self.save_config() {
                                self.hub_download_dir = trimmed;
                            } else {
                                self.config.hub_download_dir = prev.clone();
                                self.hub_download_dir = prev;
                            }
                        } else {
                            self.hub_download_dir = trimmed;
                        }
                    }
                    if ui
                        .add_enabled_ui(!picking && !hub_downloading, |ui| {
                            theme::small_icon_button(
                                ui,
                                egui_phosphor::regular::FOLDER_OPEN,
                                i18n::t("浏览…"),
                                false,
                            )
                        })
                        .inner
                        .on_disabled_hover_text(i18n::t("下载进行中或文件选择器已打开，请稍候"))
                        .clicked()
                    {
                        do_hub_pick_dir = true;
                    }
                });
                if !self.hub_repo_files.is_empty() {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if !self.hub_repo_label.is_empty() {
                            ui.add(egui::Label::new(egui::RichText::new(&self.hub_repo_label).weak().size(11.5)).wrap());
                        }
                        let filter_w = ui.available_width().clamp(90.0, 170.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.hub_file_filter)
                                .desired_width(filter_w)
                                .hint_text(i18n::t("筛选量化 / 文件名…")),
                        );
                        if !self.hub_file_filter.is_empty()
                            && theme::ghost_icon_button(ui, egui_phosphor::regular::X, "")
                                .on_hover_text(i18n::t("清空筛选"))
                                .clicked()
                        {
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
                                    if ui
                                        .add_enabled(
                                            !hub_downloading && !hub_fetching,
                                            egui::SelectableLabel::new(selected, label),
                                        )
                                        .on_hover_text(&mf.path)
                                        .clicked()
                                    {
                                        self.hub_selected_model = mf.path.clone();
                                    }
                                    if let Some(total_gb) = hub_vram_gb {
                                        if let Some((fit, est_gb)) = estimate_model_fit(
                                            total_sz,
                                            total_gb,
                                            cfg!(target_os = "macos"),
                                        ) {
                                            theme::chip(
                                                ui,
                                                fit.label(),
                                                theme::readable_accent(fit.color(), dark),
                                            )
                                            .on_hover_text(crate::tf!(
                                                "预计显存占用约 {} GB / 本机 {} GB",
                                                format!("{:.1}", est_gb),
                                                format!("{:.1}", total_gb)
                                            ));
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
                            ui.add_enabled_ui(!hub_downloading && !hub_fetching, |ui| {
                                if theme::pill(ui, i18n::t("不下载"), self.hub_selected_vision.is_empty()).clicked() {
                                    self.hub_selected_vision.clear();
                                }
                                for vf in &vis_files {
                                    let lbl = if vf.size > 0 {
                                        format!("{} ({})", vf.name, fmt_bytes(vf.size))
                                    } else {
                                        vf.name.clone()
                                    };
                                    if theme::pill(ui, &lbl, self.hub_selected_vision == vf.path)
                                        .on_hover_text(&vf.path)
                                        .clicked()
                                    {
                                        self.hub_selected_vision = vf.path.clone();
                                    }
                                }
                            });
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled_ui(
                                (!self.hub_selected_model.is_empty()
                                    || !self.hub_selected_vision.is_empty())
                                    && !hub_downloading
                                    && !hub_fetching
                                    && !bg_busy_hub,
                                |ui| {
                                    theme::icon_button_sized(
                                        ui,
                                        egui_phosphor::regular::DOWNLOAD_SIMPLE,
                                        i18n::t("开始下载并入库"),
                                        true,
                                        egui::vec2(142.0, 32.0),
                                    )
                                },
                            )
                            .inner
                            .on_disabled_hover_text(if hub_downloading || hub_fetching || bg_busy_hub {
                                i18n::t("正在获取列表、下载或执行后台任务，请稍候")
                            } else {
                                i18n::t("请先选择要下载的模型或视觉文件")
                            })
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
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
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
                        ui.add(
                            egui::Label::new(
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
                                .color(theme::readable_accent(theme::ACCENT, dark))
                                .size(12.0),
                            )
                            .wrap(),
                        );
                        let canceling = self.hub_dl_cancel.load(std::sync::atomic::Ordering::SeqCst);
                        if ui
                            .add_enabled_ui(!canceling, |ui| {
                                theme::small_danger_button(
                                    ui,
                                    egui_phosphor::regular::X_CIRCLE,
                                    if canceling {
                                        i18n::t("正在取消…")
                                    } else {
                                        i18n::t("取消下载")
                                    },
                                )
                            })
                            .inner
                            .clicked()
                        {
                            do_hub_cancel_dl = true;
                        }
                    });
                    if prog.current_total > 0 || prog.total_all > 0 {
                        let pb_w = ui.available_width().clamp(80.0, 360.0);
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
                self.hub_dl_cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                self.set_msg(i18n::t("正在取消下载…"), false);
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
                                results
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push(BgUiResult::HubRepoFiles {
                                        label,
                                        repo_id,
                                        files,
                                        preselect_file: preselect,
                                    });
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
                let raw_dir: String = self
                    .hub_download_dir
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                let eff_dir = if !raw_dir.is_empty() {
                    self.hub_download_dir = raw_dir.clone();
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
                } else if self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst) {
                    self.set_msg(i18n::t("正在执行后台任务，请稍候再开始下载"), false);
                } else if !self.hub_dl_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    if self.config.hub_download_dir != eff_dir {
                        let prev = self.config.hub_download_dir.clone();
                        self.config.hub_download_dir = eff_dir.clone();
                        if !self.save_config() {
                            self.config.hub_download_dir = prev;
                        }
                    }
                    self.hub_dl_cancel.store(false, std::sync::atomic::Ordering::SeqCst);
                    let base_root = std::path::PathBuf::from(&eff_dir);
                    let dest_root = if !self.hub_repo_id.trim().is_empty() {
                        base_root.join(crate::model_hub::safe_repo_subdir(&self.hub_repo_id))
                    } else {
                        base_root
                    };
                    let total_all: u64 = queue.iter().fold(0u64, |acc, it| acc.saturating_add(it.size));
                    {
                        let mut g = self.hub_dl_progress.lock().unwrap_or_else(|e| e.into_inner());
                        g.active = true;
                        g.file_idx = 1;
                        g.total_files = queue.len();
                        g.current_name = queue.first().map(|it| it.name.clone()).unwrap_or_default();
                        g.current_done = 0;
                        g.current_total = queue.first().map(|it| it.size).unwrap_or(0);
                        g.total_done = 0;
                        g.total_all = total_all;
                        g.speed_bps = 0;
                        g.eta_secs = None;
                    }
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
                        {
                            let mut g = prog.lock().unwrap_or_else(|e| e.into_inner());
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
                            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                                err_out = Some(i18n::t("已取消下载").to_string());
                                break;
                            }
                            {
                                let mut g = prog.lock().unwrap_or_else(|e| e.into_inner());
                                g.file_idx = idx + 1;
                                g.current_name = item.name.clone();
                                g.current_done = 0;
                                g.current_total = item.size;
                            }
                            let mut dest_dir = dest_root.clone();
                            let mut path_bad = false;
                            if let Some(parent) = std::path::Path::new(&item.path).parent() {
                                for comp in parent.components() {
                                    match comp {
                                        std::path::Component::CurDir => {}
                                        std::path::Component::Normal(seg) => {
                                            if let Some(s) = seg.to_str().filter(|s| crate::model_hub::safe_hub_file_name(s)) {
                                                dest_dir.push(s);
                                            } else {
                                                path_bad = true;
                                                break;
                                            }
                                        }
                                        _ => {
                                            path_bad = true;
                                            break;
                                        }
                                    }
                                }
                            }
                            if path_bad || !crate::model_hub::safe_hub_file_name(&item.name) {
                                err_out = Some(crate::tf!("非法下载路径：{}", item.path));
                                break;
                            }
                            let dest = dest_dir.join(&item.name);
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
                        {
                            let mut g = prog.lock().unwrap_or_else(|e| e.into_inner());
                            g.active = false;
                        }
                        let scanned_models = if err_out.is_none() {
                            let primary_opt = model_paths
                                .iter()
                                .find(|p| {
                                    p.file_name()
                                        .and_then(|n| n.to_str())
                                        .and_then(script::parse_gguf_shard_parts)
                                        .is_some_and(|(_, idx, _, _, _)| idx == 1)
                                })
                                .cloned()
                                .or_else(|| {
                                    let mut sorted = model_paths.clone();
                                    sorted.sort();
                                    sorted.into_iter().next()
                                });
                            if let Some(primary) = primary_opt {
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
                        results.lock().unwrap_or_else(|e| e.into_inner()).push(
                            BgUiResult::HubDownloadDone {
                                scanned_models,
                                mmproj_path,
                                error: err_out,
                            },
                        );
                        ctx2.request_repaint();
                    });
                }
            }
        }
        do_clean_parts
    }
}
