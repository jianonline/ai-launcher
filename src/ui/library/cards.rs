//! 模型库模型卡片列表与卡片操作分发。

use super::*;

pub(super) struct LibraryCardsCtx<'a> {
    pub(super) th: theme::Theme,
    pub(super) llama_dir: &'a str,
    pub(super) filtered_indices: &'a [usize],
    pub(super) tags_all: &'a [ModelTags],
    pub(super) status_all: &'a [(bool, u64)],
    pub(super) comps_all: &'a [script::ModelCompanions],
    pub(super) shared_map: &'a std::collections::HashMap<String, Vec<String>>,
}

impl App {
    pub(super) fn render_model_cards_list(
        &mut self,
        ui: &mut egui::Ui,
        lctx: LibraryCardsCtx<'_>,
    ) {
        let LibraryCardsCtx {
            th,
            llama_dir,
            filtered_indices,
            tags_all,
            status_all,
            comps_all,
            shared_map,
        } = lctx;
        let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        let action_busy = self.engine_action_busy();
        let tune_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst);
        let strata_tune_busy = self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst);
        let ab_busy = self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst);
        let bench_busy = self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || ab_busy
            || self.bench_running;
        let total_vram_gb = parse_total_vram_gb(&self.status.vram);
        let mut action_idx: Option<(usize, &'static str)> = None;
        let mut shown = 0usize;

        egui::ScrollArea::vertical()
            .id_salt("library_models_scroll")
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let avail_w = ui.available_width().max(240.0);
                let width_bucket = (avail_w / 4.0).round() as i32;
                let lang_code = i18n::current_code();
                let height_cache_id = egui::Id::new("library_card_heights_v3");
                #[derive(Clone, Copy, PartialEq, Eq)]
                struct CardSig {
                    file_exists: bool,
                    comps_nonempty: bool,
                    tags_len: usize,
                    tags_digest: u64,
                    has_mmproj: bool,
                    has_shards: bool,
                    shards_missing: usize,
                    shards_shared: usize,
                    active_state: u8,
                    note_len: usize,
                    note_newlines: usize,
                    identity_digest: u64,
                }
                type CardHeightMap = std::collections::HashMap<String, (CardSig, f32)>;
                type CardHeightCache = (i32, bool, String, CardHeightMap);
                let mut cached_heights: CardHeightMap = ui.ctx().data_mut(|d| {
                    let (prev_wb, prev_batch, prev_lang, map) = d
                        .get_temp::<CardHeightCache>(height_cache_id)
                        .unwrap_or_else(|| {
                            (
                                width_bucket,
                                self.library_batch_mode,
                                lang_code.clone(),
                                std::collections::HashMap::new(),
                            )
                        });
                    if prev_wb != width_bucket
                        || prev_batch != self.library_batch_mode
                        || prev_lang != lang_code
                    {
                        std::collections::HashMap::new()
                    } else {
                        map
                    }
                });
                let origin_y = ui.cursor().top();
                let overscan = 380.0_f32;
                for &idx in filtered_indices {
                    let m = &self.model_store.models[idx];
                    let tags = &tags_all[idx];
                    let (file_exists, eff_size) = status_all[idx];
                    let is_strata = tags.engine == "Strata";
                    let comps_nonempty = comps_all
                        .get(idx)
                        .is_some_and(|c| !c.is_empty());
                    let resolved_shards = if file_exists {
                        resolved_model_shards_cached(
                            ui.ctx(),
                            &m.path,
                            &m.shard_overrides,
                            if is_strata { "" } else { &m.params.shard },
                        )
                    } else {
                        None
                    };
                    let (mrunning, mloading, mport) = self.model_state(m);
                    let mlaunching = self.launching.contains(&format!("m:{}", m.name));
                    let mactive = mrunning || mloading || mlaunching;
                    let (shards_missing, shards_shared) = resolved_shards
                        .as_ref()
                        .map(|st| (st.missing.len(), (st.manual + st.reused) as usize))
                        .unwrap_or((0, 0));
                    let tags_digest = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        m.tags.hash(&mut h);
                        h.finish()
                    };
                    let identity_digest = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        m.name.hash(&mut h);
                        m.path.hash(&mut h);
                        h.finish()
                    };
                    let active_state = if mrunning {
                        2
                    } else if mloading || mlaunching {
                        1
                    } else {
                        0
                    };
                    let card_sig = CardSig {
                        file_exists,
                        comps_nonempty,
                        tags_len: m.tags.len(),
                        tags_digest,
                        has_mmproj: !m.mmproj.trim().is_empty(),
                        has_shards: resolved_shards.is_some(),
                        shards_missing,
                        shards_shared,
                        active_state,
                        note_len: m.note.len(),
                        note_newlines: m.note.matches('\n').count(),
                        identity_digest,
                    };
                    shown += 1;
                    let y = ui.cursor().top() - origin_y;
                    if let Some(&(prev_sig, cached_h)) = cached_heights.get(&m.name) {
                        if prev_sig == card_sig
                            && cached_h > 0.0
                            && (y + cached_h < viewport.min.y - overscan
                                || y > viewport.max.y + overscan)
                        {
                            ui.allocate_space(egui::vec2(avail_w, cached_h));
                            ui.add_space(6.0);
                            continue;
                        }
                    }

                    let dark = ui.visuals().dark_mode;
                    let card_border = if mrunning {
                        egui::Color32::from_rgba_unmultiplied(52, 211, 153, if dark { 140 } else { 180 })
                    } else if mloading || mlaunching {
                        egui::Color32::from_rgba_unmultiplied(245, 158, 11, if dark { 140 } else { 180 })
                    } else if !file_exists {
                        theme::readable_accent(theme::ERR, dark)
                    } else {
                        th.border
                    };
                    let card_resp = theme::card_bordered(ui, card_border, |ui| {
                        use egui_phosphor::regular as icons;
                        ui.set_width(ui.available_width());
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
                            let star_color = if m.pinned {
                                theme::readable_accent(theme::WARN, dark)
                            } else {
                                th.text_muted
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(icons::STAR)
                                            .font(theme::icon_font(14.0))
                                            .color(star_color),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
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
                                        .wrap()
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(i18n::t("点击查看详情"))
                                .clicked()
                            {
                                action_idx = Some((idx, "detail"));
                            }
                            ui.label(egui::RichText::new(format!(":{}", mport)).monospace().weak());
                            // 自动分类徽标
                            let eng_color = theme::readable_accent(
                                if is_strata {
                                    egui::Color32::from_rgb(190, 145, 255)
                                } else {
                                    egui::Color32::from_rgb(120, 170, 255)
                                },
                                dark,
                            );
                            if let Some(ref si) = tags.strata_series {
                                let chip_lbl = crate::tf!("Strata · {}", si.engine_tag);
                                theme::chip(ui, &chip_lbl, eng_color).on_hover_text(crate::tf!(
                                    "系列：{} · 引擎组件：{}",
                                    si.series,
                                    si.component
                                ));
                            } else {
                                theme::chip(ui, tags.engine, eng_color);
                            }
                            theme::chip(
                                ui,
                                tags.category.label(),
                                theme::readable_accent(tags.category.color(), dark),
                            );
                            if let Some(ref si) = tags.strata_series {
                                theme::chip(ui, &si.series, th.text_weak);
                            } else if !tags.family.is_empty() {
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
                                    let (card_gpu_w, _) = estimate_gpu_weight_bytes_with_resolved(
                                        m,
                                        &m.params,
                                        eff_size,
                                        resolved_shards.as_ref(),
                                        |p| file_size_async_cached(ui.ctx(), p),
                                    );
                                    if let Some((fit, est_gb)) = estimate_model_fit(
                                        card_gpu_w,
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
                            }
                            for utag in &m.tags {
                                theme::chip(
                                    ui,
                                    &format!("#{}", utag),
                                    theme::readable_accent(theme::ACCENT, dark),
                                );
                            }
                            if !file_exists {
                                theme::status_badge(ui, theme::StatusKind::Error, i18n::t("文件缺失"));
                            } else if let Some(st) = resolved_shards {
                                if !st.missing.is_empty() {
                                    if st.missing.len() == 1 && model_has_external_shard(m) {
                                        theme::chip(
                                            ui,
                                            i18n::t("--shard 已挂载 ✓"),
                                            theme::readable_accent(
                                                egui::Color32::from_rgb(80, 200, 120),
                                                dark,
                                            ),
                                        )
                                        .on_hover_text(&m.params.shard);
                                    } else {
                                        theme::chip(
                                            ui,
                                            &crate::tf!("⚠ 缺分片 ({}/{})", st.present, st.total),
                                            theme::readable_accent(theme::ERR, dark),
                                        )
                                        .on_hover_text(crate::tf!(
                                            "缺少分片：{}",
                                            format_missing_shards(&st.missing)
                                        ));
                                    }
                                } else if st.manual > 0 || st.reused > 0 {
                                    let tip: Vec<String> = st
                                        .shards
                                        .iter()
                                        .filter(|s| {
                                            matches!(
                                                s.source,
                                                script::ShardSource::Manual
                                                    | script::ShardSource::AutoReused
                                            )
                                        })
                                        .filter_map(|s| {
                                            s.path
                                                .as_ref()
                                                .map(|p| format!("#{:05}: {}", s.index, p))
                                        })
                                        .collect();
                                    let chip_lbl = if st.manual > 0 {
                                        i18n::t("手动分片 ✓")
                                    } else {
                                        i18n::t("分片复用 ✓")
                                    };
                                    theme::chip(
                                        ui,
                                        chip_lbl,
                                        theme::readable_accent(
                                            egui::Color32::from_rgb(80, 200, 120),
                                            dark,
                                        ),
                                    )
                                    .on_hover_text(tip.join("\n"));
                                }
                            }
                            if mrunning {
                                theme::status_badge(ui, theme::StatusKind::Running, i18n::t("运行中"));
                            } else if mloading || mlaunching {
                                theme::status_badge(ui, theme::StatusKind::Loading, i18n::t("加载中…"));
                            }
                        });
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&m.path)
                                    .color(if file_exists {
                                        th.text_weak
                                    } else {
                                        theme::readable_accent(theme::ERR, dark)
                                    })
                                    .size(11.0),
                            )
                            .wrap(),
                        );

                        // 视觉状态（同时支持 llama.cpp .gguf 与 Strata .strata/.gguf 同目录自动识别、手动指定与缺失告警）
                        let vision_supported =
                            !m.mmproj.is_empty() || (file_exists && has_mmproj_cached(ui.ctx(), &m.path));
                        let vision_text = if !m.mmproj.is_empty() {
                            let vname = std::path::Path::new(&m.mmproj)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("");
                            if file_exists_async_cached(ui.ctx(), &m.mmproj) {
                                egui::RichText::new(crate::tf!("视觉 ✓ ({})", vname))
                                    .color(theme::readable_accent(theme::OK, dark))
                            } else {
                                egui::RichText::new(crate::tf!("⚠ 视觉文件缺失 ({})", vname))
                                    .color(theme::readable_accent(theme::ERR, dark))
                            }
                        } else if vision_supported {
                            egui::RichText::new(i18n::t("视觉（检测到同目录文件，可一键关联）"))
                                .color(theme::readable_accent(theme::ACCENT, dark))
                        } else {
                            egui::RichText::new(i18n::t("未关联视觉文件")).weak()
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.add(egui::Label::new(vision_text.size(11.0)).wrap());
                            if !m.mmproj.trim().is_empty() {
                                let vk = fast_path_key(&m.mmproj);
                                if let Some(sharers) = shared_map.get(&vk) {
                                    theme::chip(
                                        ui,
                                        &crate::tf!("共享 ×{}", sharers.len()),
                                        theme::readable_accent(
                                            egui::Color32::from_rgb(80, 195, 220),
                                            dark,
                                        ),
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
                                    let comp_color = theme::readable_accent(
                                        egui::Color32::from_rgb(130, 195, 255),
                                        dark,
                                    );
                                    let shared_color = theme::readable_accent(
                                        egui::Color32::from_rgb(80, 195, 220),
                                        dark,
                                    );
                                    for (lbl, opt) in [
                                        ("PLE ✓", comps.ple_gguf.as_deref()),
                                        ("MTP ✓", comps.mtp.as_deref()),
                                        ("DFlash2 ✓", comps.dflash.as_deref()),
                                        ("Expert ✓", comps.expert_profile.as_deref()),
                                        ("N-gram ✓", comps.ngram.as_deref()),
                                        ("Engram ✓", comps.engram.as_deref()),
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
                                                theme::chip(ui, &chip_lbl, shared_color)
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
                        ui.add(
                            egui::Label::new(egui::RichText::new(summary).weak().size(11.0)).wrap(),
                        );
                        let note_trimmed = m.note.trim();
                        if !note_trimmed.is_empty() {
                            let one_line: String = note_trimmed
                                .lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .collect::<Vec<_>>()
                                .join(" · ");
                            let truncated = if one_line.chars().count() > 72 {
                                let head: String = one_line.chars().take(70).collect();
                                format!("{}…", head)
                            } else {
                                one_line
                            };
                            let nlbl = ui.add(
                                egui::Label::new(
                                    egui::RichText::new(truncated)
                                        .italics()
                                        .color(th.text_weak)
                                        .size(11.0),
                                )
                                .wrap(),
                            );
                            if note_trimmed.chars().count() > 72 || note_trimmed.contains('\n') {
                                nlbl.on_hover_text(note_trimmed);
                            }
                        }

                        let can_start = file_exists && (is_strata || !llama_dir.is_empty());
                        let bg_locked =
                            tune_busy || strata_tune_busy || bench_busy || self.engine_job.running;
                        ui.horizontal_wrapped(|ui| {
                            let has_primary_btn = !file_exists || mactive || can_start;
                            if !file_exists
                                && theme::small_soft_accent_button_enabled(
                                    ui,
                                    !picking && !mactive && !action_busy && !bg_locked,
                                    icons::FOLDER_OPEN,
                                    i18n::t("重新定位"),
                                )
                                .on_hover_text(i18n::t("原文件已移动或删除，点击重新指定模型文件并保留原有调参"))
                                .on_disabled_hover_text(i18n::t("当前有文件选择、启停、调优或测速任务进行中，请稍候"))
                                .clicked()
                            {
                                action_idx = Some((idx, "relocate"));
                            }
                            if mactive {
                                if theme::small_danger_button_enabled(
                                    ui,
                                    !action_busy && !bg_locked,
                                    icons::STOP_CIRCLE,
                                    i18n::t("停止"),
                                )
                                .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
                                .clicked()
                                {
                                    action_idx = Some((idx, "stop"));
                                }
                            } else if can_start
                                && theme::small_icon_button_enabled(
                                    ui,
                                    !action_busy && !bg_locked,
                                    icons::PLAY,
                                    i18n::t("启动"),
                                    true,
                                )
                                .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
                                .clicked()
                            {
                                action_idx = Some((idx, "start"));
                            }
                            if has_primary_btn {
                                theme::btn_divider(ui);
                            }
                            if file_exists
                                && !llama_dir.is_empty()
                                && !is_strata
                                && theme::small_icon_button_enabled(
                                    ui,
                                    !mactive && !action_busy && !bg_locked,
                                    icons::SPARKLE,
                                    i18n::t("自动调优"),
                                    false,
                                )
                                .on_disabled_hover_text(if mactive {
                                    i18n::t("请先停止当前模型再执行自动调优")
                                } else {
                                    i18n::t("当前有启停、调优或测速任务进行中，请稍候")
                                })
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
                            if theme::small_icon_button_enabled(
                                ui,
                                !picking && !action_busy && !bg_locked,
                                icons::EYE,
                                vbtn_lbl,
                                false,
                            )
                            .on_hover_text(tip)
                            .on_disabled_hover_text(i18n::t("当前有文件选择、启停、调优或测速任务进行中，请稍候"))
                            .clicked()
                            {
                                action_idx = Some((idx, "add_vision"));
                            }
                            if theme::small_icon_button_enabled(
                                ui,
                                !action_busy && !bg_locked,
                                icons::FILE_PLUS,
                                i18n::t("导出为脚本"),
                                false,
                            )
                            .on_hover_text(i18n::t("从模型库生成独立的 .bat/.sh 启动脚本（含完整元数据与参数）"))
                            .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
                            .clicked()
                            {
                                action_idx = Some((idx, "export_script"));
                            }
                            if theme::small_icon_button(
                                ui,
                                icons::ARROW_SQUARE_OUT,
                                i18n::t("查看详情"),
                                false,
                            )
                            .clicked()
                            {
                                action_idx = Some((idx, "detail"));
                            }
                            theme::btn_divider(ui);
                            if theme::small_danger_button_enabled(
                                ui,
                                !mactive && !bg_locked && !action_busy,
                                icons::TRASH,
                                i18n::t("删除"),
                            )
                            .on_disabled_hover_text(if mactive {
                                i18n::t("运行中不能删除，请先停止")
                            } else {
                                i18n::t("当前有启停、调优或测速任务进行中，请稍候")
                            })
                            .clicked()
                            {
                                action_idx = Some((idx, "delete"));
                            }
                        });
                    });
                    cached_heights.insert(m.name.clone(), (card_sig, card_resp.response.rect.height()));
                    ui.add_space(6.0);
                }
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        height_cache_id,
                        (width_bucket, self.library_batch_mode, lang_code, cached_heights),
                    );
                });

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
                        let prev_pinned = entry.pinned;
                        entry.pinned = !prev_pinned;
                        let now_pinned = entry.pinned;
                        let name = entry.name.clone();
                        if self.save_models() {
                            let msg = if now_pinned {
                                crate::tf!("已收藏置顶 {}", name)
                            } else {
                                crate::tf!("已取消收藏 {}", name)
                            };
                            self.set_msg(msg, false);
                        } else if let Some(entry) = self.model_store.models.get_mut(i) {
                            entry.pinned = prev_pinned;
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
                    self.spawn_model_start(ui.ctx(), llama_dir.to_string(), m);
                }
                "stop" => {
                    self.spawn_model_stop(ui.ctx(), m);
                }
                "tune" => {
                    if self.spawn_auto_tune(
                        ui.ctx(),
                        llama_dir.to_string(),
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
                    let name = m.name.clone();
                    match self.purge_model_ui_state(&name) {
                        Ok(_) => self.set_msg(crate::tf!("已删除 {}", name), false),
                        Err(e) => self.set_msg(e, true),
                    }
                }
                "add_vision" => {
                    // 未关联或旧视觉已缺失且同目录有视觉文件时一键关联；否则弹出文件选择器允许指定任意目录下的 .gguf/.strata 视觉文件
                    let mm_missing = !m.mmproj.is_empty() && !file_exists_cached(&m.mmproj);
                    if m.mmproj.is_empty() || mm_missing {
                        if let Some(mmproj) = script::find_mmproj(&m.path) {
                            if let Some(idx) =
                                self.model_store.models.iter().position(|x| x.name == m.name)
                            {
                                let prev_mmproj = self.model_store.models[idx].mmproj.clone();
                                self.model_store.models[idx].mmproj = mmproj.clone();
                                if self.save_models() {
                                    invalidate_file_exists_cache(&prev_mmproj);
                                    invalidate_file_exists_cache(&mmproj);
                                    self.edit_key = None;
                                    self.sync_router();
                                    self.set_msg(
                                        crate::tf!("已为 {} 添加视觉：{}", m.name, mmproj),
                                        false,
                                    );
                                } else {
                                    self.model_store.models[idx].mmproj = prev_mmproj;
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
