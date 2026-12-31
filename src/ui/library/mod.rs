//! 模型库标签页：直接导入、自动分类、收藏排序、批处理与在线下载。

use crate::*;

mod classify;
mod cache;
mod cards;
mod dirs_bar;
mod health;
mod hub;
mod scanner;
mod tools;
#[cfg(test)]
mod tests;

pub(crate) use classify::*;
pub(crate) use cache::*;
pub(crate) use health::*;
pub(crate) use scanner::*;

impl App {
    /// 从模型库移除一个条目时统一清理全部关联状态（所有移除路径必须走这里）：
    /// 运行态记录（launch pid/mark/port_override/port api key）、model_states、
    /// last_launch、edit_key、selected、sidebar_selected、library_selected、
    /// health_issues、dup_companions 参与记录。
    /// 返回被移除的条目（供调用方在写盘失败时回滚，避免重启后条目复活）。
    /// 仅当 `port` 当前不被任何运行/加载中的脚本或模型占用时，才清除该端口的运行时 API Key，
    /// 避免删除已停止条目时误删同端口活跃进程的鉴权密钥。
    pub(crate) fn clear_port_api_key_if_unused(&self, port: &str) {
        let p = script::normalize_port_token(port);
        if p.is_empty() {
            return;
        }
        let used_by_script = self.scripts.iter().any(|sc| {
            if !(sc.running || sc.loading) {
                return false;
            }
            let sk = script::script_key(sc);
            let eff = script::port_override_for(&sk).unwrap_or_else(|| sc.port.clone());
            script::normalize_port_token(&sc.port) == p || script::normalize_port_token(&eff) == p
        });
        if used_by_script {
            return;
        }
        let used_by_model = self.model_store.models.iter().any(|mm| {
            let (r, l, state_port) = self.model_state(mm);
            if !(r || l) {
                return false;
            }
            let mk = format!("m:{}", mm.name);
            let mp_norm = script::normalize_port_token(&mm.port);
            let base_port = if mp_norm.is_empty() {
                script::model_default_port(mm)
            } else {
                mp_norm.as_str()
            };
            let eff = script::port_override_for(&mk)
                .map(|ov| script::normalize_port_token(&ov))
                .filter(|s| !s.is_empty());
            base_port == p
                || script::normalize_port_token(&state_port) == p
                || eff.as_deref() == Some(p.as_str())
        });
        if !used_by_model {
            script::clear_port_api_key(&p);
        }
    }

    /// 按失败回滚持久化模型移除及常驻列表变更；两份文件都写入成功后才清理 UI/运行态。
    pub(crate) fn purge_models_ui_state(&mut self, names: &[String]) -> Result<Vec<LlamaModel>, String> {
        let prev_models = self.model_store.clone();
        let prev_residents = self.config.router_resident_models.clone();
        let mut removed = Vec::new();
        self.model_store.models.retain(|m| {
            if names.iter().any(|name| name == &m.name) {
                removed.push(m.clone());
                false
            } else {
                true
            }
        });
        if removed.is_empty() {
            return Ok(removed);
        }

        self.config
            .router_resident_models
            .retain(|x| !names.iter().any(|name| x.eq_ignore_ascii_case(name)));
        let config_changed = self.config.router_resident_models != prev_residents;
        if config_changed {
            if let Err(e) = self.config.save() {
                self.model_store = prev_models;
                self.config.router_resident_models = prev_residents;
                self.sync_router();
                return Err(crate::tf!("保存配置失败：{}", e));
            }
        }

        self.model_store.sync_all_active_profiles();
        if let Err(e) = self.model_store.save() {
            self.model_store = prev_models;
            self.config.router_resident_models = prev_residents;
            let rollback_error = if config_changed {
                self.config.save().err().map(|rollback| rollback.to_string())
            } else {
                None
            };
            self.sync_router();
            return Err(match rollback_error {
                Some(rollback) => crate::tf!(
                    "保存模型库失败：{}；恢复常驻配置也失败：{}",
                    e,
                    rollback
                ),
                None => crate::tf!("保存模型库失败：{}", e),
            });
        }

        for m in &removed {
            self.clear_purged_model_ui_state(m);
        }
        self.sync_router();
        Ok(removed)
    }

    pub(crate) fn purge_model_ui_state(&mut self, name: &str) -> Result<LlamaModel, String> {
        self.purge_models_ui_state(&[name.to_string()])?
            .into_iter()
            .next()
            .ok_or_else(|| i18n::t("删除失败：模型不存在").to_string())
    }

    fn clear_purged_model_ui_state(&mut self, m: &LlamaModel) {
        let name = &m.name;
        let mkey = format!("m:{}", name);
        let base_port = {
            let norm = script::normalize_port_token(&m.port);
            if norm.is_empty() {
                script::model_default_port(m).to_string()
            } else {
                norm
            }
        };
        let eff_port = script::port_override_for(&mkey)
            .map(|ov| script::normalize_port_token(&ov))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| base_port.clone());
        script::clear_launch_pid(&mkey);
        script::clear_launch_mark(&mkey);
        script::clear_port_override(&mkey);
        self.clear_port_api_key_if_unused(&base_port);
        if eff_port != base_port {
            self.clear_port_api_key_if_unused(&eff_port);
        }
        self.router.clear_resident(name);
        self.model_states.remove(name);
        self.was_running.remove(&mkey);
        self.launching.remove(&mkey);
        if self.quick_chat_history.0 == mkey {
            self.quick_chat_history = (String::new(), Vec::new());
            self.quick_chat_pending_prompt.clear();
        }
        if self.quick_chat_result.as_ref().is_some_and(|(k, _)| k == &mkey) {
            self.quick_chat_result = None;
        }
        if self.strata_monitor_pinned_key.as_deref() == Some(mkey.as_str()) {
            self.strata_monitor_pinned_key = None;
        }
        if self.chat_ui.draft_model_key.as_deref() == Some(mkey.as_str()) {
            self.chat_ui.draft_model_key = None;
        }
        if self.chat_ui.filter_model_key.as_deref() == Some(mkey.as_str()) {
            self.chat_ui.filter_model_key = None;
        }
        if self.chat_ui.last_auto_model_key.as_deref() == Some(mkey.as_str()) {
            self.chat_ui.last_auto_model_key = None;
        }
        if self.chat_ui.synced_model_key.as_deref() == Some(mkey.as_str()) {
            self.chat_ui.synced_model_key = None;
        }
        let strata_is_target = self
            .strata_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|(k, _)| k == &mkey)
            || self.strata_probe_at.as_ref().is_some_and(|(k, _)| k == &mkey);
        if strata_is_target {
            self.reset_strata_probe_state(true);
        }
        if self.last_launch.as_ref().is_some_and(|(k, _)| k == &mkey) {
            self.last_launch = None;
        }
        if self
            .edit_key
            .as_deref()
            .is_some_and(|k| k == mkey || k.starts_with(&format!("{}|", mkey)))
        {
            self.edit_key = None;
        }
        if matches!(&self.selected, Some(SelectedItem::Model(n)) if n == name) {
            self.selected = None;
        }
        if matches!(&self.sidebar_anchor, Some(SelectedItem::Model(n)) if n == name) {
            self.sidebar_anchor = None;
        }
        self.sidebar_selected
            .remove(&SelectedItem::Model(name.to_string()));
        self.library_selected.remove(name);
        self.health_issues.retain(|x| x.model_name != *name);
        for g in self.dup_companions.iter_mut() {
            g.models.retain(|n| n != name);
        }
        self.dup_companions.retain(|g| g.models.len() >= 2);
    }

    pub(crate) fn library_tab(&mut self, ui: &mut egui::Ui) {
        let th = theme::Theme::from_ctx(ui.ctx());
        let dark = ui.visuals().dark_mode;
        ui.label(egui::RichText::new(i18n::t("管理本地模型")).strong());
        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t(
                    "选 .gguf / .strata 文件或目录 → 自动识别引擎与分类 → 自动关联同目录视觉文件 → 一键启动",
                ))
                .weak(),
            )
            .wrap(),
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
            let d = llama_dir_resolved_cached(&self.config.llama_path);
            if d.is_empty() {
                ui.colored_label(
                    theme::readable_accent(theme::WARN, dark),
                    i18n::t("⚠ 找不到 llama.cpp：请在「设置」页指定路径，或建好 D:\\llama\\current.txt"),
                );
                ui.add_space(6.0);
                String::new()
            } else {
                d
            }
        };

        // 预计算每个模型的自动分类标签、异步文件存在性与体积（复用于顶部「一键清除缺失」与下方筛选/卡片）
        let mut tags_all: Vec<ModelTags> = Vec::with_capacity(self.model_store.models.len());
        let mut status_all: Vec<(bool, u64)> = Vec::with_capacity(self.model_store.models.len());
        for m in &self.model_store.models {
            tags_all.push(classify_model(m));
            let (exists, live_sz) =
                model_file_status_cached(ui.ctx(), &m.path).unwrap_or((true, m.file_size));
            let eff_sz = if live_sz > 0 { live_sz } else { m.file_size };
            status_all.push((exists, eff_sz));
        }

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
        let mut do_health_audit = false;
        let mut do_prune_missing = false;
        let missing_top_n = status_all.iter().filter(|(exists, _)| !*exists).count();
        let row1_enabled = !picking && !scanning;
        ui.horizontal_wrapped(|ui| {
            use egui_phosphor::regular as icons;
            if theme::icon_button_sized_enabled(
                ui,
                row1_enabled,
                icons::PLUS,
                i18n::t("添加模型"),
                true,
                egui::vec2(108.0, 32.0),
            )
            .on_hover_text(i18n::t("选择单个 .gguf / .strata 模型文件"))
            .on_disabled_hover_text(i18n::t("文件选择器或目录扫描进行中，请稍候"))
            .clicked()
            {
                do_add = true;
            }
            if theme::soft_accent_button_sized_enabled(
                ui,
                row1_enabled,
                icons::FOLDER_PLUS,
                i18n::t("导入文件夹"),
                egui::vec2(112.0, 32.0),
            )
            .on_hover_text(i18n::t(
                "后台递归扫描文件夹（最多 3 层）批量导入 .gguf / .strata 模型，自动跳过视觉分片与后续分片",
            ))
            .on_disabled_hover_text(i18n::t("文件选择器或目录扫描进行中，请稍候"))
            .clicked()
            {
                do_add_folder = true;
            }
            if theme::icon_button_sized_enabled(
                ui,
                row1_enabled,
                icons::DOWNLOAD_SIMPLE,
                i18n::t("导入 Ollama / LM Studio"),
                false,
                egui::vec2(146.0, 32.0),
            )
            .on_hover_text(i18n::t("自动扫描本机 Ollama (manifests/blobs) 与 LM Studio 本地模型目录并导入"))
            .on_disabled_hover_text(i18n::t("文件选择器或目录扫描进行中，请稍候"))
            .clicked()
            {
                do_import_ollama = true;
            }
            if !self.config.model_dirs.is_empty()
                && theme::icon_button_sized_enabled(
                    ui,
                    row1_enabled,
                    icons::ARROW_CLOCKWISE,
                    i18n::t("一键同步新增"),
                    false,
                    egui::vec2(118.0, 32.0),
                )
                .on_hover_text(i18n::t("扫描全部已登记的常用模型目录，自动增量导入新增模型"))
                .on_disabled_hover_text(i18n::t("文件选择器或目录扫描进行中，请稍候"))
                .clicked()
            {
                do_sync_dirs = true;
            }
            theme::btn_divider(ui);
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
        });
        ui.add_space(4.0);
        let lib_mut_busy = self.engine_action_busy()
            || self.engine_job.running
            || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
        let hub_dl_now = self.hub_dl_busy.load(std::sync::atomic::Ordering::SeqCst);
        ui.horizontal_wrapped(|ui| {
            use egui_phosphor::regular as icons;
            if !self.model_store.models.is_empty()
                && theme::pill(ui, i18n::t("批量操作"), self.library_batch_mode)
                    .on_hover_text(i18n::t("勾选多个模型进行批量加标签、切换引擎、重排端口或批量移除"))
                    .clicked()
            {
                self.library_batch_mode = !self.library_batch_mode;
                self.confirm_batch_remove = None;
            }
            if !self.model_store.models.is_empty()
                && theme::pill(ui, i18n::t("一键体检"), self.show_health_panel)
                    .on_hover_text(i18n::t(
                        "全面扫描空 -ngl、显存超限、.strata 引擎错配、伴随失效与端口冲突，并支持一键自动修复",
                    ))
                    .clicked()
            {
                if self.show_health_panel {
                    self.show_health_panel = false;
                } else {
                    do_health_audit = true;
                }
            }
            if !self.model_store.models.is_empty() {
                theme::btn_divider(ui);
                if theme::small_icon_button_enabled(
                    ui,
                    !picking && !scanning && !lib_mut_busy,
                    icons::EYE,
                    i18n::t("重扫同目录视觉"),
                    false,
                )
                .on_hover_text(i18n::t(
                    "为未关联或视觉文件已失效的模型自动扫描并关联同目录下的 .strata / .gguf 视觉文件（无可用替换时自动清理失效引用）",
                ))
                .on_disabled_hover_text(i18n::t("当前有扫描、启停、调优或测速任务进行中，请稍候"))
                .clicked()
                {
                    do_rescan_vision = true;
                }
                if theme::small_icon_button_enabled(
                    ui,
                    !picking && !scanning && !bg_busy,
                    icons::ARROW_CLOCKWISE,
                    i18n::t("刷新元数据"),
                    false,
                )
                .on_hover_text(i18n::t("后台重新扫描模型库条目的文件大小与 GGUF 架构信息"))
                .on_disabled_hover_text(i18n::t("后台扫描或刷新任务进行中，请稍候"))
                .clicked()
                {
                    do_refresh_meta = true;
                }
                if theme::small_icon_button_enabled(
                    ui,
                    !picking && !scanning && !bg_busy,
                    icons::COPY,
                    i18n::t("检测重复伴随"),
                    false,
                )
                .on_hover_text(i18n::t("后台比对各模型引用的视觉与伴随权重，识别内容完全一致的重复副本并支持一键统一引用"))
                .on_disabled_hover_text(i18n::t("后台扫描或检测任务进行中，请稍候"))
                .clicked()
                {
                    do_detect_dups = true;
                }
            }
            if theme::small_icon_button_enabled(
                ui,
                !hub_dl_now && !bg_busy,
                icons::BROOM,
                i18n::t("清理残留"),
                false,
            )
            .on_hover_text(i18n::t("后台扫描并清理下载目录与模型目录中残留的 .part 与 Strata .download 临时文件"))
            .on_disabled_hover_text(i18n::t("下载或后台清理任务进行中，请稍候"))
            .clicked()
            {
                do_clean_parts = true;
            }
            if missing_top_n == 0 {
                self.confirm_prune_missing = None;
            } else {
                let confirming = self.confirm_prune_missing.is_some();
                let resp = if confirming {
                    ui.add_enabled(
                        !lib_mut_busy,
                        egui::Button::new(
                            egui::RichText::new(crate::tf!(
                                "确认清除 {} 个缺失模型？",
                                missing_top_n
                            ))
                            .size(11.5)
                            .color(egui::Color32::WHITE)
                            .strong(),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .fill(theme::ERR)
                        .rounding(6.0),
                    )
                } else {
                    theme::small_danger_button_enabled(
                        ui,
                        !lib_mut_busy,
                        icons::TRASH,
                        &crate::tf!("一键清除缺失 ({})", missing_top_n),
                    )
                };
                if resp
                    .on_hover_text(i18n::t(
                        "连续点击两次，从模型库中移除磁盘上已不存在的条目（不会删除任何文件，运行/加载中的条目会跳过）",
                    ))
                    .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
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
            if scanning {
                ui.spinner();
                let found_n = self
                    .import_scan_found
                    .load(std::sync::atomic::Ordering::Relaxed);
                ui.label(
                    egui::RichText::new(crate::tf!("正在扫描目录… 已发现 {} 个模型", found_n))
                        .color(theme::readable_accent(theme::ACCENT, dark))
                        .size(12.0),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
        });
        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("可以把 .gguf / .strata 文件或文件夹直接拖进任意页面"))
                    .weak()
                    .size(11.0),
            )
            .wrap(),
        );

        if self.show_model_dirs && self.render_model_dirs_panel(ui, th, picking) {
            do_add_root_dir = true;
        }
        if self.render_hub_download_panel(ui, picking) {
            do_clean_parts = true;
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
            script::invalidate_companion_dir_snapshot();
            let prev_models = self.model_store.models.clone();
            let mut linked = 0usize;
            let mut cleared = 0usize;
            let mut comp_linked = 0usize;
            for entry in self.model_store.models.iter_mut() {
                let (l, c, cl) = rescan_model_companions(entry);
                linked += l;
                cleared += c;
                comp_linked += cl;
            }
            if linked > 0 || cleared > 0 || comp_linked > 0 {
                if self.save_models() {
                    crate::invalidate_all_companion_caches();
                    self.edit_key = None;
                    self.sync_router();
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
                } else {
                    self.model_store.models = prev_models;
                }
            } else {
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
                    out.push((name, path, sz, arch));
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
        if do_health_audit {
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
            self.show_health_panel = true;
            if self.health_issues.is_empty() {
                self.set_msg(i18n::t("体检通过：模型库全部状态健康 ✓"), false);
            } else {
                self.set_msg(
                    crate::tf!("体检完成：发现 {} 项可优化或异常配置", self.health_issues.len()),
                    false,
                );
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
            .fold(0u64, u64::saturating_add);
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
                        theme::readable_accent(egui::Color32::from_rgb(80, 195, 220), dark),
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
                        theme::readable_accent(theme::WARN, dark),
                    );
                }
            });
        }
        self.render_leftover_and_dup_panels(ui, th, &shared_list);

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
            let search_w = ui.available_width().clamp(100.0, 180.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.library_search)
                    .hint_text(i18n::t("搜索模型名 / 家族 / 量化…"))
                    .desired_width(search_w),
            );
            if !self.library_search.is_empty()
                && theme::ghost_icon_button(ui, egui_phosphor::regular::X, "")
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

        // 排序栏
        if let Some(t) = self.confirm_prune_missing {
            let timeout = std::time::Duration::from_secs(6);
            if t.elapsed() >= timeout {
                self.confirm_prune_missing = None;
            } else {
                ui.ctx()
                    .request_repaint_after(timeout.saturating_sub(t.elapsed()));
            }
        }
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
        });

        if do_prune_missing {
            if self.engine_action_busy()
                || self.engine_job.running
                || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_running
            {
                self.set_msg(i18n::t("正在启动、切换、测速或调优中，稍后再清除缺失条目"), true);
                return;
            }
            let mut targets: Vec<String> = Vec::new();
            for (idx, m) in self.model_store.models.iter().enumerate() {
                let (exists, _) = status_all[idx];
                let (mrunning, mloading, _) = self.model_state(m);
                if !exists && !mrunning && !mloading && !self.launching.contains(&format!("m:{}", m.name)) {
                    targets.push(m.name.clone());
                }
            }
            match self.purge_models_ui_state(&targets) {
                Ok(removed) if !removed.is_empty() => {
                    // 「文件缺失」筛选下清空后列表会变空，自动回到「全部」
                    if self.library_filter == 7 {
                        self.library_filter = 0;
                    }
                    self.set_msg(
                        crate::tf!("已清除 {} 个文件缺失的模型条目", removed.len()),
                        false,
                    );
                    return;
                }
                Ok(_) => {}
                Err(e) => {
                    self.set_msg(e, true);
                    return;
                }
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

        let q_tokens: Vec<String> = self
            .library_search
            .split_whitespace()
            .map(|s| s.to_lowercase())
            .collect();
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
                if !q_tokens.is_empty() {
                    let name_l = m.name.to_lowercase();
                    let path_l = m.path.to_lowercase();
                    let port_l = m.port.to_ascii_lowercase();
                    let note_l = m.note.to_lowercase();
                    let fam_l = tags.family.to_lowercase();
                    let quant_l = tags.quant.to_ascii_lowercase();
                    let size_l = tags.size_tag.to_ascii_lowercase();
                    let eng_l = tags.engine.to_ascii_lowercase();
                    let cat_l = tags.category.label().to_lowercase();
                    let hit = q_tokens.iter().all(|tok| {
                        name_l.contains(tok)
                            || path_l.contains(tok)
                            || port_l.contains(tok)
                            || note_l.contains(tok)
                            || m.tags.iter().any(|t| t.to_lowercase().contains(tok))
                            || fam_l.contains(tok)
                            || quant_l.contains(tok)
                            || size_l.contains(tok)
                            || eng_l.contains(tok)
                            || cat_l.contains(tok)
                    });
                    if !hit {
                        return false;
                    }
                }
                true
            })
            .collect();

        let has_active_filter = self.library_filter != 0
            || !self.library_tag_filter.is_empty()
            || !self.library_search.trim().is_empty();
        if has_active_filter {
            ui.horizontal_wrapped(|ui| {
                theme::chip(
                    ui,
                    &crate::tf!("匹配 {} / {}", filtered_indices.len(), self.model_store.models.len()),
                    theme::readable_accent(theme::ACCENT, dark),
                );
                if theme::small_icon_button(
                    ui,
                    egui_phosphor::regular::X,
                    i18n::t("重置筛选"),
                    false,
                )
                .clicked()
                {
                    self.library_filter = 0;
                    self.library_tag_filter.clear();
                    self.library_search.clear();
                }
            });
            ui.add_space(2.0);
        }

        if self.render_batch_actions_bar(ui, &filtered_indices) {
            return;
        }
        self.render_model_cards_list(
            ui,
            cards::LibraryCardsCtx {
                th,
                llama_dir: &llama_dir,
                filtered_indices: &filtered_indices,
                tags_all: &tags_all,
                status_all: &status_all,
                comps_all: &comps_all,
                shared_map: &shared_map,
            },
        );
    }
}
