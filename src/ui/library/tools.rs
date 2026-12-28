//! 模型库残留临时文件、重复伴随文件提示与批量操作工具条。

use super::*;
use egui_phosphor::regular as icons;

/// 写 Strata JSON 前快照原文，供 models.json 保存失败时整体回滚，避免跨文件半提交。
fn snapshot_strata_cfg_contents(paths: impl Iterator<Item = std::path::PathBuf>) -> Vec<(std::path::PathBuf, String)> {
    let mut out: Vec<(std::path::PathBuf, String)> = Vec::new();
    for p in paths {
        if out.iter().any(|(q, _)| *q == p) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&p) {
            out.push((p, text));
        }
    }
    out
}

fn restore_strata_cfg_contents(snaps: &[(std::path::PathBuf, String)]) -> usize {
    snaps
        .iter()
        .filter(|(p, text)| crate::config::atomic_write(p, text.as_bytes()).is_ok())
        .count()
}

impl App {
    pub(super) fn render_leftover_and_dup_panels(
        &mut self,
        ui: &mut egui::Ui,
        th: theme::Theme,
        shared_list: &[SharedCompanion],
    ) {
        let mut_busy = self.engine_job.running
            || self.engine_action_busy()
            || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        if self.show_health_panel {
            let fixable_n = self.health_issues.iter().filter(|x| x.auto_fixable).count();
            let mut do_re_audit = false;
            let mut do_fix_all = false;
            let mut do_close_health = false;
            let mut fix_one: Option<ModelHealthIssue> = None;
            let mut jump_model: Option<String> = None;
            theme::card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let (hdr_ico, hdr_col, hdr) = if self.health_issues.is_empty() {
                        (
                            icons::CHECK_CIRCLE,
                            theme::readable_accent(theme::OK, th.dark),
                            i18n::t("模型库体检报告：状态健康").to_string(),
                        )
                    } else {
                        (
                            icons::HEARTBEAT,
                            theme::readable_accent(theme::WARN, th.dark),
                            crate::tf!("模型库体检报告 ({} 项)", self.health_issues.len()),
                        )
                    };
                    theme::icon_label(ui, hdr_ico, 14.0, hdr_col);
                    ui.label(egui::RichText::new(hdr).strong().size(13.0));
                    if fixable_n > 0
                        && theme::small_soft_accent_button_enabled(
                            ui,
                            !mut_busy,
                            icons::WRENCH,
                            &crate::tf!("一键修复全部可自动项 ({})", fixable_n),
                        )
                        .on_disabled_hover_text(i18n::t("正在启动、切换、测速或调优中，请稍候"))
                        .clicked()
                    {
                        do_fix_all = true;
                    }
                    if theme::small_icon_button(ui, icons::ARROWS_CLOCKWISE, i18n::t("重新体检"), false).clicked() {
                        do_re_audit = true;
                    }
                    if theme::small_icon_button(ui, icons::X, i18n::t("关闭"), false).clicked() {
                        do_close_health = true;
                    }
                });
                if self.health_issues.is_empty() {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t(
                                "未检测到空 -ngl、显存超限、引擎错配、伴随失效或端口冲突。",
                            ))
                            .weak()
                            .size(11.5),
                        )
                        .wrap(),
                    );
                } else {
                    ui.add_space(4.0);
                    for iss in &self.health_issues {
                        ui.horizontal_wrapped(|ui| {
                            theme::chip(ui, iss.kind.label(), theme::readable_accent(iss.kind.color(), th.dark));
                            ui.label(egui::RichText::new(&iss.model_name).strong().size(11.5));
                            ui.add(egui::Label::new(egui::RichText::new(&iss.summary).weak().size(11.5)).wrap());
                            if theme::small_icon_button(ui, icons::CROSSHAIR, i18n::t("定位"), false).clicked() {
                                jump_model = Some(iss.model_name.clone());
                            }
                            if iss.auto_fixable
                                && theme::small_soft_accent_button_enabled(
                                    ui,
                                    !mut_busy,
                                    icons::WRENCH,
                                    i18n::t("修复"),
                                )
                                .on_disabled_hover_text(i18n::t("正在启动、切换、测速或调优中，请稍候"))
                                .clicked()
                            {
                                fix_one = Some(iss.clone());
                            }
                        });
                    }
                }
            });
            ui.add_space(6.0);
            if let Some(mname) = jump_model {
                self.selected = Some(SelectedItem::Model(mname));
                self.edit_key = None;
                self.tab = Tab::Detail;
            }
            if do_close_health {
                self.show_health_panel = false;
            }
            if do_fix_all || fix_one.is_some() {
                if mut_busy {
                    self.set_msg(i18n::t("正在启动、切换、测速或调优中，请稍后再执行自动修复"), true);
                    return;
                }
                let active_names: std::collections::HashSet<String> = self
                    .model_store
                    .models
                    .iter()
                    .filter(|m| {
                        let (r, l, _) = self.model_state(m);
                        r || l || self.launching.contains(&format!("m:{}", m.name))
                    })
                    .map(|m| m.name.clone())
                    .collect();
                let mut reserved = vec![
                    script::normalize_port_token(&self.config.lan_port_chat),
                    script::normalize_port_token(&self.config.lan_port_strata),
                    script::normalize_port_token(&self.config.lan_port_draw),
                ];
                if self.config.router_enabled {
                    let rp = script::normalize_port_token(&self.config.router_port);
                    reserved.push(if rp.is_empty() { "8000".to_string() } else { rp });
                }
                let strata_hint = {
                    let cached = self.strata_bin_cached();
                    if cached.is_empty() {
                        self.config.strata_path.clone()
                    } else {
                        cached
                    }
                };
                let prev_models = self.model_store.models.clone();
                // StrataConfigDrift 修复会直接写 strata-*.json；先快照全部可能被写的配置，
                // models.json 落盘失败时恢复原文，避免「JSON 已改、模型库仍旧」的半提交。
                let cfg_snaps = snapshot_strata_cfg_contents(self.model_store.models.iter().filter_map(|m| {
                    script::find_installed_strata_config_for_model(&m.path, &strata_hint)
                }));
                let mut used_ports =
                    collect_used_ports(&self.model_store.models, &self.scripts, &reserved);
                let mut fixed = 0usize;
                if let Some(iss) = fix_one {
                    if auto_fix_model_issue(
                        &mut self.model_store.models,
                        &active_names,
                        &mut used_ports,
                        &iss,
                        &strata_hint,
                    ) {
                        fixed = 1;
                    }
                } else {
                    for iss in &self.health_issues {
                        if iss.auto_fixable
                            && auto_fix_model_issue(
                                &mut self.model_store.models,
                                &active_names,
                                &mut used_ports,
                                iss,
                                &strata_hint,
                            )
                        {
                            fixed += 1;
                        }
                    }
                }
                if fixed > 0 {
                    if self.save_models() {
                        self.edit_key = None;
                        self.strata_params_num = None;
                        self.detail_strata_cfg_key = None;
                        self.sync_router();
                        do_re_audit = true;
                        self.set_msg(crate::tf!("已自动修复 {} 项体检问题", fixed), false);
                    } else {
                        self.model_store.models = prev_models;
                        let restored = restore_strata_cfg_contents(&cfg_snaps);
                        for (p, _) in &cfg_snaps {
                            invalidate_strata_cfg_companions_cache(p);
                        }
                        crate::ui::invalidate_matched_strata_cfg_cache();
                        do_re_audit = true;
                        if restored < cfg_snaps.len() {
                            self.set_msg(
                                i18n::t("修复失败：模型库保存未成功，部分 Strata 配置 JSON 也未能回滚，请手动检查"),
                                true,
                            );
                        }
                    }
                } else {
                    self.set_msg(i18n::t("选定项暂无可自动变更的字段（运行中模型不会自动换端口）"), false);
                }
            }
            if do_re_audit {
                let total_gb = parse_total_vram_gb(&self.status.vram);
                let mut reserved = vec![
                    script::normalize_port_token(&self.config.lan_port_chat),
                    script::normalize_port_token(&self.config.lan_port_strata),
                    script::normalize_port_token(&self.config.lan_port_draw),
                ];
                if self.config.router_enabled {
                    let rp = script::normalize_port_token(&self.config.router_port);
                    reserved.push(if rp.is_empty() { "8000".to_string() } else { rp });
                }
                let strata_hint = {
                    let cached = self.strata_bin_cached();
                    if cached.is_empty() {
                        self.config.strata_path.clone()
                    } else {
                        cached
                    }
                };
                self.health_issues = audit_models(
                    &self.model_store.models,
                    &self.scripts,
                    total_gb,
                    &reserved,
                    &strata_hint,
                );
            }
        }
        if !self.leftover_files.is_empty() {
            let mut reveal_lo: Option<std::path::PathBuf> = None;
            let mut do_confirm_clean = false;
            let mut do_close_lo = false;
            let mut do_sel_all_lo = false;
            let mut do_sel_none_lo = false;
            let bg_busy_lo = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.hub_dl_busy.load(std::sync::atomic::Ordering::SeqCst);
            let lo_total: u64 = self
                .leftover_files
                .iter()
                .map(|(_, s, _)| *s)
                .fold(0u64, u64::saturating_add);
            let lo_sel_cnt = self.leftover_files.iter().filter(|(_, _, c)| *c).count();
            let lo_sel_bytes: u64 = self
                .leftover_files
                .iter()
                .filter(|(_, _, c)| *c)
                .map(|(_, s, _)| *s)
                .fold(0u64, u64::saturating_add);
            egui::CollapsingHeader::new(
                egui::RichText::new(crate::tf!(
                    "⚠ 残留临时文件 ({} 个 · 共 {})",
                    self.leftover_files.len(),
                    fmt_bytes(lo_total)
                ))
                .color(theme::readable_accent(theme::WARN, ui.visuals().dark_mode)),
            )
            .id_salt("library_leftover_files")
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if theme::small_icon_button(ui, icons::CHECK_SQUARE, i18n::t("全选"), false).clicked() {
                        do_sel_all_lo = true;
                    }
                    if theme::small_icon_button(ui, icons::SQUARE, i18n::t("取消全选"), false).clicked() {
                        do_sel_none_lo = true;
                    }
                    let clean_lbl = if lo_sel_bytes > 0 {
                        crate::tf!("确认清理选中 ({} · {})", lo_sel_cnt, fmt_bytes(lo_sel_bytes))
                    } else {
                        crate::tf!("确认清理选中 ({})", lo_sel_cnt)
                    };
                    if theme::small_danger_button_enabled(
                        ui,
                        !bg_busy_lo && lo_sel_cnt > 0,
                        icons::TRASH,
                        &clean_lbl,
                    )
                    .on_hover_text(i18n::t("永久删除已勾选的 .part / .download 临时文件，请确认没有其它窗口正在下载"))
                    .on_disabled_hover_text(i18n::t("后台下载或清理任务进行中，或尚未勾选文件"))
                    .clicked()
                    {
                        do_confirm_clean = true;
                    }
                    if theme::small_icon_button(ui, icons::X, i18n::t("关闭"), false).clicked() {
                        do_close_lo = true;
                    }
                });
                for (path, sz, checked) in self.leftover_files.iter_mut() {
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(checked, "");
                        if *sz > 0 {
                            theme::chip(ui, &fmt_bytes(*sz), th.text_weak);
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(path.display().to_string())
                                    .monospace()
                                    .size(11.0),
                            )
                            .wrap(),
                        );
                        if theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("打开所在位置"), false).clicked() {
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
                .color(theme::readable_accent(theme::WARN, ui.visuals().dark_mode)),
            )
            .id_salt("library_dup_companions")
            .default_open(true)
            .show(ui, |ui| {
                for (gi, g) in self.dup_companions.iter().enumerate() {
                    theme::card(ui, |ui| {
                        let kind_lbl = if g.kind == "视觉" { i18n::t("视觉") } else { g.kind };
                        let save_bytes = g.file_size.saturating_mul(g.paths.len().saturating_sub(1) as u64);
                        ui.horizontal_wrapped(|ui| {
                            theme::chip(ui, kind_lbl, theme::readable_accent(theme::WARN, th.dark));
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
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(crate::tf!("涉及模型：{}", g.models.join("、")))
                                        .weak()
                                        .size(11.0),
                                )
                                .wrap(),
                            );
                            if theme::small_soft_accent_button_enabled(
                                ui,
                                !mut_busy,
                                icons::LINK,
                                i18n::t("统一指向首个"),
                            )
                            .on_hover_text(i18n::t("将组内所有模型与 Strata JSON 引用统一改为首个保留路径（不会删除磁盘文件）"))
                            .on_disabled_hover_text(i18n::t("正在启动、切换、测速或调优中，请稍候"))
                            .clicked()
                            {
                                unify_idx = Some(gi);
                            }
                        });
                        for (pi, p) in g.paths.iter().enumerate() {
                            ui.horizontal_wrapped(|ui| {
                                if pi == 0 {
                                    theme::chip(ui, i18n::t("保留"), theme::readable_accent(theme::OK, th.dark));
                                } else {
                                    theme::chip(ui, i18n::t("重复"), th.text_weak);
                                }
                                ui.add(egui::Label::new(egui::RichText::new(p).monospace().size(11.0)).wrap());
                                if theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("打开所在位置"), false).clicked() {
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
                if mut_busy {
                    self.set_msg(i18n::t("正在启动、切换、测速或调优中，请稍后再统一伴随引用"), true);
                } else if let Some(g) = self.dup_companions.get(gi).cloned() {
                    if let Some(canonical) = g.paths.first() {
                        let prev_models = self.model_store.models.clone();
                        // Strata JSON 会先于 models.json 落盘；快照原文，保存失败时回滚。
                        let cfg_snaps = snapshot_strata_cfg_contents(self.scripts.iter().filter(|s| s.kind == ScriptKind::Strata).filter_map(|s| {
                            s.strata_config
                                .as_deref()
                                .map(str::trim)
                                .filter(|p| !p.is_empty())
                                .map(std::path::PathBuf::from)
                        }));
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
                            for prof in [&mut m.llama_profile, &mut m.strata_profile] {
                                if let Some(p) = prof.as_mut() {
                                    for field in [
                                        &mut p.params.shard,
                                        &mut p.params.ple_gguf,
                                        &mut p.params.ngram,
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
                                }
                            }
                            if touched {
                                if m.llama_profile.is_some() || m.strata_profile.is_some() {
                                    m.sync_active_profile();
                                }
                                updated_models += 1;
                            }
                        }
                        let mut updated_cfgs = 0usize;
                        let mut cfg_errs = 0usize;
                        let mut first_cfg_err: Option<String> = None;
                        for s in &self.scripts {
                            if s.kind != ScriptKind::Strata {
                                continue;
                            }
                            let Some(cp) = s.strata_config.as_deref().map(str::trim).filter(|p| !p.is_empty()) else {
                                continue;
                            };
                            let cfg_path = std::path::Path::new(cp);
                            match script::repoint_strata_config_companion(
                                cfg_path,
                                redundant,
                                canonical,
                                same_model_path,
                            ) {
                                Ok(true) => {
                                    invalidate_strata_cfg_companions_cache(cfg_path);
                                    invalidate_script_health_cache(&s.path);
                                    updated_cfgs += 1;
                                }
                                Ok(false) => {}
                                Err(e) => {
                                    cfg_errs += 1;
                                    if first_cfg_err.is_none() {
                                        first_cfg_err = Some(e.to_string());
                                    }
                                }
                            }
                        }
                        if updated_cfgs > 0 {
                            self.strata_params_num = None;
                            self.detail_strata_cfg_key = None;
                        }
                        let models_saved = updated_models == 0 || self.save_models();
                        if models_saved && (updated_models > 0 || updated_cfgs > 0) && cfg_errs == 0 {
                            self.dup_companions.remove(gi);
                        } else if !models_saved {
                            self.model_store.models = prev_models;
                            let restored = restore_strata_cfg_contents(&cfg_snaps);
                            for (p, _) in &cfg_snaps {
                                invalidate_strata_cfg_companions_cache(p);
                            }
                            crate::ui::invalidate_matched_strata_cfg_cache();
                            for s in self.scripts.iter().filter(|s| s.kind == ScriptKind::Strata) {
                                invalidate_script_health_cache(&s.path);
                            }
                            if restored < cfg_snaps.len() {
                                self.set_msg(
                                    i18n::t("统一指向失败：模型库保存未成功，部分 Strata 配置 JSON 也未能回滚，请手动检查"),
                                    true,
                                );
                            }
                        }
                        if (updated_models > 0 || updated_cfgs > 0) && models_saved {
                            if updated_models > 0 {
                                self.edit_key = None;
                                self.sync_router();
                            }
                            let cname = std::path::Path::new(canonical)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(canonical);
                            let msg = if cfg_errs > 0 {
                                crate::tf!(
                                    "已更新 {} 个模型、{} 份 Strata 配置指向 {}，另有 {} 份 Strata 配置写入失败：{}",
                                    updated_models,
                                    updated_cfgs,
                                    cname,
                                    cfg_errs,
                                    first_cfg_err.unwrap_or_default()
                                )
                            } else if updated_models > 0 && updated_cfgs > 0 {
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
                            self.set_msg(msg, cfg_errs > 0);
                        } else if cfg_errs > 0 {
                            self.set_msg(
                                crate::tf!(
                                    "Strata 配置写入失败（{} 份）：{}",
                                    cfg_errs,
                                    first_cfg_err.unwrap_or_default()
                                ),
                                true,
                            );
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
                    egui::ScrollArea::vertical()
                        .id_salt("library_shared_companions_scroll")
                        .max_height(280.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            for sc in shared_list {
                                let sc_kind_lbl = if sc.kind == "视觉" { i18n::t("视觉") } else { sc.kind };
                                let fname = std::path::Path::new(&sc.path)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(&sc.path);
                                let sz = file_size_async_cached(ui.ctx(), &sc.path);
                                let name_txt = if sz > 0 {
                                    format!("{} ({})", fname, fmt_bytes(sz))
                                } else {
                                    fname.to_string()
                                };
                                egui::Frame::none()
                                    .fill(th.surface)
                                    .stroke(egui::Stroke::new(1.0_f32, th.border))
                                    .rounding(egui::Rounding::same(8.0))
                                    .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        let row_w = ui.available_width().max(120.0);
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(row_w, 24.0),
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if theme::small_icon_button(
                                                    ui,
                                                    icons::FOLDER_OPEN,
                                                    i18n::t("打开所在位置"),
                                                    false,
                                                )
                                                .clicked()
                                                {
                                                    reveal_shared =
                                                        Some(std::path::PathBuf::from(&sc.path));
                                                }
                                                let left_w = ui.available_width().max(40.0);
                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(left_w, 24.0),
                                                    egui::Layout::left_to_right(egui::Align::Center),
                                                    |ui| {
                                                        theme::chip(
                                                            ui,
                                                            sc_kind_lbl,
                                                            theme::readable_accent(
                                                                egui::Color32::from_rgb(
                                                                    80, 195, 220,
                                                                ),
                                                                th.dark,
                                                            ),
                                                        );
                                                        theme::chip_mono(
                                                            ui,
                                                            &format!("×{}", sc.models.len()),
                                                            th.text_weak,
                                                        );
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(&name_txt)
                                                                    .strong()
                                                                    .size(11.5),
                                                            )
                                                            .truncate(),
                                                        )
                                                        .on_hover_text(&sc.path);
                                                    },
                                                );
                                            },
                                        );
                                        ui.add_space(2.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(crate::tf!(
                                                    "被 {} 个模型共享：{}",
                                                    sc.models.len(),
                                                    sc.models.join("、")
                                                ))
                                                .weak()
                                                .size(11.0),
                                            )
                                            .wrap(),
                                        );
                                    });
                            }
                        });
                });
            if let Some(p) = reveal_shared {
                match script::reveal_file(&p) {
                    Ok(m) => self.set_msg(m, false),
                    Err(e) => self.set_msg(e, true),
                }
            }
        }
    }

    pub(super) fn render_batch_actions_bar(&mut self, ui: &mut egui::Ui, filtered_indices: &[usize]) -> bool {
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
            let busy_now = self.engine_job.running
                || self.engine_action_busy()
                || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_running;
            theme::card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(crate::tf!("已选 {} 个", sel_n))
                            .strong()
                            .color(theme::readable_accent(theme::ACCENT, ui.visuals().dark_mode)),
                    );
                    if theme::small_icon_button(ui, icons::CHECK_SQUARE, i18n::t("全选当前"), false).clicked() {
                        do_sel_all = true;
                    }
                    if sel_n > 0 && theme::small_icon_button(ui, icons::X, i18n::t("清空选择"), false).clicked() {
                        do_clear_sel = true;
                    }
                    theme::btn_divider(ui);
                    let batch_disabled_tip = if busy_now {
                        i18n::t("正在启动、切换、测速或调优中，请稍候")
                    } else {
                        i18n::t("请先勾选至少一个模型")
                    };
                    ui.add_enabled(
                        !busy_now,
                        egui::TextEdit::singleline(&mut self.batch_tag_buf)
                            .desired_width((ui.available_width() - 8.0).clamp(80.0, 130.0))
                            .hint_text(i18n::t("输入标签…")),
                    );
                    if ui
                        .add_enabled(
                            sel_n > 0 && !busy_now && !self.batch_tag_buf.trim().is_empty(),
                            egui::Button::new(i18n::t("批量加标签")).small(),
                        )
                        .on_disabled_hover_text(if !busy_now && sel_n > 0 {
                            i18n::t("请先输入要添加的标签")
                        } else {
                            batch_disabled_tip
                        })
                        .clicked()
                    {
                        do_batch_tag = true;
                    }
                    if ui
                        .add_enabled(sel_n > 0 && !busy_now, egui::Button::new(i18n::t("批量清标签")).small())
                        .on_hover_text(i18n::t("清空所选模型的全部自定义标签"))
                        .on_disabled_hover_text(batch_disabled_tip)
                        .clicked()
                    {
                        do_batch_clear_tags = true;
                    }
                    theme::btn_divider(ui);
                    if ui
                        .add_enabled(sel_n > 0 && !busy_now, egui::Button::new(i18n::t("设为自动")).small())
                        .on_disabled_hover_text(batch_disabled_tip)
                        .clicked()
                    {
                        batch_engine = Some("");
                    }
                    if ui
                        .add_enabled(sel_n > 0 && !busy_now, egui::Button::new("llama.cpp").small())
                        .on_disabled_hover_text(batch_disabled_tip)
                        .clicked()
                    {
                        batch_engine = Some("llama");
                    }
                    if ui
                        .add_enabled(sel_n > 0 && !busy_now, egui::Button::new("Strata").small())
                        .on_disabled_hover_text(batch_disabled_tip)
                        .clicked()
                    {
                        batch_engine = Some("strata");
                    }
                    if ui
                        .add_enabled(sel_n > 0 && !busy_now, egui::Button::new(i18n::t("重排端口")).small())
                        .on_hover_text(i18n::t("为所选非运行中模型重新分配不冲突的连续端口"))
                        .on_disabled_hover_text(batch_disabled_tip)
                        .clicked()
                    {
                        do_batch_repack_ports = true;
                    }
                    if ui
                        .add_enabled(sel_n > 0 && !busy_now, egui::Button::new(i18n::t("批量重扫伴随")).small())
                        .on_hover_text(i18n::t("仅对所选模型重扫同目录视觉与伴随分片（mmproj / --shard / PLE / N-gram）并清理失效引用"))
                        .on_disabled_hover_text(batch_disabled_tip)
                        .clicked()
                    {
                        do_batch_rescan_comp = true;
                    }
                    if sel_n > 0 && !busy_now && !presets_snap.is_empty() {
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
                    theme::btn_divider(ui);
                    let confirming_rem = self.confirm_batch_remove.is_some();
                    let rem_resp = if confirming_rem {
                        ui.add_enabled(
                            sel_n > 0 && !busy_now,
                            egui::Button::new(
                                egui::RichText::new(crate::tf!("确认移除 {} 个？", sel_n))
                                    .color(egui::Color32::WHITE)
                                    .strong(),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .fill(theme::ERR)
                            .rounding(egui::Rounding::same(6.0))
                            .small(),
                        )
                    } else {
                        theme::small_danger_button_enabled(
                            ui,
                            sel_n > 0 && !busy_now,
                            icons::TRASH,
                            i18n::t("批量移除"),
                        )
                    };
                    let rem_resp = rem_resp.on_disabled_hover_text(if busy_now {
                        i18n::t("正在启动、切换、测速或调优中，稍后再批量移除")
                    } else {
                        batch_disabled_tip
                    });
                    if rem_resp.clicked() {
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
                for &idx in filtered_indices {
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
                    let prev_models = self.model_store.models.clone();
                    let mut updated = 0usize;
                    for m in self.model_store.models.iter_mut() {
                        if self.library_selected.contains(&m.name) {
                            let mut added_any = false;
                            for t in &new_tags {
                                if !m.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) && m.tags.len() < 10 {
                                    m.tags.push(t.to_string());
                                    added_any = true;
                                }
                            }
                            if added_any {
                                updated += 1;
                            }
                        }
                    }
                    if updated > 0 {
                        if self.save_models() {
                            self.edit_key = None;
                            self.batch_tag_buf.clear();
                            self.set_msg(crate::tf!("已为 {} 个模型添加标签", updated), false);
                        } else {
                            self.model_store.models = prev_models;
                        }
                    } else {
                        self.set_msg(i18n::t("所选模型已包含这些标签（或已达标签数量上限）"), false);
                    }
                }
            }
            if do_batch_clear_tags {
                let prev_models = self.model_store.models.clone();
                let mut updated = 0usize;
                for m in self.model_store.models.iter_mut() {
                    if self.library_selected.contains(&m.name) && !m.tags.is_empty() {
                        m.tags.clear();
                        updated += 1;
                    }
                }
                if updated > 0 {
                    if self.save_models() {
                        self.edit_key = None;
                        self.set_msg(crate::tf!("已清空 {} 个模型的自定义标签", updated), false);
                    } else {
                        self.model_store.models = prev_models;
                    }
                } else {
                    self.set_msg(i18n::t("所选模型没有自定义标签"), false);
                }
            }
            if let Some(eng) = batch_engine {
                if busy_now {
                    self.set_msg(i18n::t("正在启动、切换、测速或调优中，请稍后再批量切换引擎"), true);
                    return true;
                }
                let active_names: std::collections::HashSet<String> = self
                    .model_store
                    .models
                    .iter()
                    .filter(|m| {
                        let (r, l, _) = self.model_state(m);
                        r || l || self.launching.contains(&format!("m:{}", m.name))
                    })
                    .map(|m| m.name.clone())
                    .collect();
                let prev_models = self.model_store.models.clone();
                let mut updated = 0usize;
                let mut skipped_strata = 0usize;
                let mut skipped_running = 0usize;
                for m in self.model_store.models.iter_mut() {
                    if self.library_selected.contains(&m.name) {
                        if active_names.contains(&m.name) {
                            skipped_running += 1;
                            continue;
                        }
                        match m.switch_engine(eng) {
                            model_store::EngineSwitchResult::RejectedStrataOnly => {
                                skipped_strata += 1;
                            }
                            model_store::EngineSwitchResult::Unchanged => {}
                            _ => {
                                updated += 1;
                            }
                        }
                    }
                }
                if updated > 0 {
                    if self.save_models() {
                        self.edit_key = None;
                        self.sync_router();
                        let msg = if skipped_running > 0 && skipped_strata > 0 {
                            crate::tf!(
                                "已批量更新 {} 个模型的引擎设置（跳过 {} 个运行中、{} 个仅支持 Strata 的模型）",
                                updated,
                                skipped_running,
                                skipped_strata
                            )
                        } else if skipped_running > 0 {
                            crate::tf!(
                                "已批量更新 {} 个模型的引擎设置（跳过 {} 个运行中模型）",
                                updated,
                                skipped_running
                            )
                        } else if skipped_strata > 0 {
                            crate::tf!(
                                "已批量更新 {} 个模型的引擎设置（跳过 {} 个仅支持 Strata 的 .strata 模型）",
                                updated,
                                skipped_strata
                            )
                        } else {
                            crate::tf!("已批量更新 {} 个模型的引擎设置", updated)
                        };
                        self.set_msg(msg, false);
                    } else {
                        self.model_store.models = prev_models;
                    }
                } else if skipped_running > 0 {
                    self.set_msg(i18n::t("所选模型正在运行或加载中，请先停止后再切换引擎"), true);
                } else if skipped_strata > 0 {
                    self.set_msg(i18n::t(".strata 格式模型仅支持 Strata 引擎"), true);
                }
            }
            if do_batch_repack_ports {
                if busy_now {
                    self.set_msg(i18n::t("正在启动、切换、测速或调优中，请稍后再重排端口"), true);
                    return true;
                }
                let prev_models = self.model_store.models.clone();
                let active_names: std::collections::HashSet<String> = self
                    .model_store
                    .models
                    .iter()
                    .filter(|m| {
                        let (r, l, _) = self.model_state(m);
                        r || l || self.launching.contains(&format!("m:{}", m.name))
                    })
                    .map(|m| m.name.clone())
                    .collect();
                let mut used_ports: std::collections::HashSet<String> = std::collections::HashSet::new();
                for s in &self.scripts {
                    let p = script::normalize_port_token(&s.port);
                    if !p.is_empty() {
                        used_ports.insert(p);
                    }
                    let cfg_p = script::normalize_port_token(&script::configured_port(s));
                    if !cfg_p.is_empty() {
                        used_ports.insert(cfg_p);
                    }
                    if let Some(ov) = script::port_override_for(&script::script_key(s)) {
                        let ov = script::normalize_port_token(&ov);
                        if !ov.is_empty() {
                            used_ports.insert(ov);
                        }
                    }
                }
                for lp in [
                    &self.config.lan_port_chat,
                    &self.config.lan_port_strata,
                    &self.config.lan_port_draw,
                ] {
                    let norm = script::normalize_port_token(lp);
                    if !norm.is_empty() {
                        used_ports.insert(norm);
                    }
                }
                if self.config.router_enabled {
                    let rp = script::normalize_port_token(&self.config.router_port);
                    used_ports.insert(if rp.is_empty() { "8000".to_string() } else { rp });
                }
                for m in &self.model_store.models {
                    if !self.library_selected.contains(&m.name) || active_names.contains(&m.name) {
                        let mp_norm = script::normalize_port_token(&m.port);
                        let eff = if mp_norm.is_empty() {
                            script::model_default_port(m).to_string()
                        } else {
                            mp_norm
                        };
                        used_ports.insert(eff);
                        if let Some(ov) = script::port_override_for(&format!("m:{}", m.name)) {
                            let ov = script::normalize_port_token(&ov);
                            if !ov.is_empty() {
                                used_ports.insert(ov);
                            }
                        }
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
                        if !used_ports.contains(&ps) {
                            used_ports.insert(ps.clone());
                            m.port = ps;
                            if m.llama_profile.is_some() || m.strata_profile.is_some() {
                                m.sync_active_profile();
                            }
                            updated += 1;
                        }
                    }
                }
                if updated > 0 {
                    if self.save_models() {
                        self.edit_key = None;
                        self.sync_router();
                        self.set_msg(crate::tf!("已为 {} 个模型重排端口", updated), false);
                    } else {
                        self.model_store.models = prev_models;
                    }
                } else {
                    self.set_msg(i18n::t("所选模型均在运行或加载中，未重排端口"), false);
                }
            }
            if let Some(preset) = batch_apply_preset {
                let prev_models = self.model_store.models.clone();
                let mut applied = 0usize;
                let mut skipped = 0usize;
                for m in self.model_store.models.iter_mut() {
                    if !self.library_selected.contains(&m.name) {
                        continue;
                    }
                    let eng = script::resolve_engine(m);
                    if !eng.eq_ignore_ascii_case(preset.engine.trim()) {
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
                    if np.cache_disk.trim().is_empty() {
                        np.cache_disk = m.params.cache_disk.clone();
                    }
                    if np.no_api_key {
                        np.api_key.clear();
                    } else if np.api_key.trim().is_empty() {
                        np.api_key = m.params.api_key.clone();
                        np.no_api_key = m.params.no_api_key;
                    }
                    if eng.eq_ignore_ascii_case("strata") {
                        np.qwen4_route.clear();
                        let shape = script::identify_strata_model(m)
                            .map(|si| si.shape)
                            .unwrap_or_default();
                        np.reasoning_effort =
                            model_store::normalize_effort_for_strata_shape(
                                &np.reasoning_effort,
                                &shape,
                            )
                            .unwrap_or_default();
                    }
                    m.params = np;
                    if m.llama_profile.is_some() || m.strata_profile.is_some() {
                        m.sync_active_profile();
                    }
                    applied += 1;
                }
                if applied > 0 {
                    if self.save_models() {
                        self.edit_key = None;
                        self.sync_router();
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
                    } else {
                        self.model_store.models = prev_models;
                    }
                } else {
                    self.set_msg(i18n::t("所选模型与该预设的引擎不匹配"), true);
                }
            }
            if do_batch_rescan_comp {
                script::invalidate_companion_dir_snapshot();
                let prev_models = self.model_store.models.clone();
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
                if linked > 0 || cleared > 0 || comp_linked > 0 {
                    if self.save_models() {
                        crate::invalidate_all_companion_caches();
                        self.edit_key = None;
                        self.sync_router();
                        self.set_msg(
                            crate::tf!(
                                "已关联 {} 个视觉文件、{} 个伴随分片，并清理 {} 条失效引用",
                                linked,
                                comp_linked,
                                cleared
                            ),
                            false,
                        );
                    } else {
                        self.model_store.models = prev_models;
                    }
                } else {
                    self.set_msg(i18n::t("所选模型未发现新的伴随或视觉文件"), false);
                }
            }
            if do_batch_remove {
                // 启动/切换/引擎任务/A-B 测速/调优进行中时禁止批量移除，避免删掉目标模型
                if busy_now {
                    self.set_msg(i18n::t("正在启动、切换、测速或调优中，稍后再批量移除"), true);
                    return true;
                }
                let mut targets: Vec<String> = Vec::new();
                let mut skipped = 0usize;
                for m in self.model_store.models.iter() {
                    if !self.library_selected.contains(&m.name) {
                        continue;
                    }
                    let (r, l, _) = self.model_state(m);
                    if r || l || self.launching.contains(&format!("m:{}", m.name)) {
                        skipped += 1;
                    } else {
                        targets.push(m.name.clone());
                    }
                }
                match self.purge_models_ui_state(&targets) {
                    Ok(removed) if !removed.is_empty() => {
                        let msg = if skipped > 0 {
                            crate::tf!(
                                "已批量移除 {} 个模型，跳过 {} 个运行中模型（不删除磁盘文件）",
                                removed.len(),
                                skipped
                            )
                        } else {
                            crate::tf!("已批量移除 {} 个模型（不删除磁盘文件）", removed.len())
                        };
                        self.set_msg(msg, false);
                    }
                    Ok(_) if skipped > 0 => {
                        self.set_msg(i18n::t("所选模型均在运行或加载中，请先停止后再移除"), true);
                    }
                    Ok(_) => {}
                    Err(e) => self.set_msg(e, true),
                }
                return true;
            }
        }
        false
    }
}
