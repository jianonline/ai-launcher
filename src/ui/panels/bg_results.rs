//! 后台异步结果消费（文件选择器 / 代理 / 更新 / 启动切换 / 引擎安装任务）。

use crate::*;

impl App {
    pub(super) fn consume_bg_results(&mut self, ctx: &egui::Context) {
        self.poll_chat_stream(ctx);
        // 消费后台 UI 辅助任务结果（文件选择器 / 代理测试 / 防火墙 / IP / 版本探测 / 复制 Token）
        let ui_results: Vec<BgUiResult> = self
            .bg_ui_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        for res in ui_results {
            match res {
                BgUiResult::Toast { msg, err } => {
                    self.set_msg(msg, err);
                }
                BgUiResult::CopyText { text, msg } => {
                    ctx.copy_text(text);
                    self.set_msg(msg, false);
                }
                BgUiResult::LanIps(ips) => {
                    self.lan_ips = ips;
                }
                BgUiResult::EngineVer { kind, path, ver } => match kind {
                    0 => self.llama_ver = Some((path, ver)),
                    1 => self.sd_ver = Some((path, ver)),
                    _ => self.comfy_ver = Some((path, ver)),
                },
                BgUiResult::PickedScript(None) => {
                    self.set_msg(i18n::t("没有选择文件（或读取到的路径无效）"), false);
                }
                BgUiResult::PickedScript(Some(src)) => {
                    let is_json = src
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
                    if is_json {
                        let _ = self.import_or_jump_strata_json(&src, Tab::Tune);
                    } else {
                        match self.import_script_file(&src) {
                            Ok((dst, msg)) => {
                                self.selected = Some(SelectedItem::Script(dst));
                                self.set_msg(msg, false);
                                self.refresh();
                            }
                            Err(e) => self.set_msg(e, true),
                        }
                    }
                }
                BgUiResult::PickedGgufForAdd(Some(model_path)) => {
                    let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                    self.add_models_from_paths(ctx, vec![model_path], &llama_dir);
                }
                BgUiResult::PickedGgufForAdd(None) => {}
                BgUiResult::PickedModelFolder(Some(folder)) => {
                    self.register_model_dir(&folder);
                    self.spawn_import_scan(ctx, vec![folder], true);
                }
                BgUiResult::PickedModelFolder(None) => {}
                BgUiResult::PickedModelRootDir(Some(dir)) => {
                    let s = dir.display().to_string();
                    if self.register_model_dir(&dir) {
                        self.set_msg(crate::tf!("已添加常用模型目录：{}", s), false);
                    } else {
                        self.set_msg(i18n::t("该目录已在常用模型目录列表中"), false);
                    }
                }
                BgUiResult::PickedModelRootDir(None) => {}
                BgUiResult::PickedHubDownloadDir(Some(dir)) => {
                    let s = dir.display().to_string();
                    let prev_ui = self.hub_download_dir.clone();
                    let prev_cfg = self.config.hub_download_dir.clone();
                    self.hub_download_dir = s.clone();
                    self.config.hub_download_dir = s;
                    if !self.save_config() {
                        self.hub_download_dir = prev_ui;
                        self.config.hub_download_dir = prev_cfg;
                    }
                }
                BgUiResult::PickedHubDownloadDir(None) => {}
                BgUiResult::HubRepoFiles {
                    label,
                    repo_id,
                    files,
                    preselect_file,
                } => match files {
                    Ok(list) => {
                        let count = crate::model_hub::visible_model_files(&list).len();
                        self.hub_repo_label = label;
                        self.hub_repo_id = repo_id.unwrap_or_default();
                        self.hub_file_filter.clear();
                        let (sel_model, sel_vision) = crate::model_hub::resolve_hub_preselect(
                            &list,
                            preselect_file.as_deref(),
                        );
                        self.hub_selected_model = sel_model;
                        self.hub_selected_vision = sel_vision;
                        self.hub_repo_files = list;
                        self.set_msg(crate::tf!("已加载仓库文件列表（{} 个可选模型）", count), false);
                    }
                    Err(e) => {
                        self.hub_repo_files.clear();
                        self.hub_repo_id.clear();
                        self.hub_selected_model.clear();
                        self.hub_selected_vision.clear();
                        self.set_msg(e, true);
                    }
                },
                BgUiResult::HubDownloadDone {
                    scanned_models,
                    mmproj_path,
                    error,
                } => {
                    if let Some(e) = error {
                        self.set_msg(e, true);
                    } else if let Some(sm) = scanned_models.into_iter().next() {
                        let primary_str = sm.path.display().to_string();
                        if let Some(parent) = sm.path.parent() {
                            self.register_model_dir(parent);
                        }
                        invalidate_model_file_status_cache(&primary_str);
                        invalidate_gguf_meta_cache(&primary_str);
                        if let Some(idx) = self
                            .model_store
                            .models
                            .iter()
                            .position(|m| crate::ui::library::same_model_path(&m.path, &primary_str))
                        {
                            let prev = self.model_store.models[idx].clone();
                            let existing = &mut self.model_store.models[idx];
                            let mut updated_vis = false;
                            if !sm.mmproj.is_empty() && existing.mmproj != sm.mmproj {
                                invalidate_file_exists_cache(&existing.mmproj);
                                invalidate_file_exists_cache(&sm.mmproj);
                                existing.mmproj = sm.mmproj.clone();
                                updated_vis = true;
                            }
                            if sm.file_size > 0 {
                                existing.file_size = sm.file_size;
                            }
                            let ename = existing.name.clone();
                            if self.save_models() {
                                self.edit_key = None;
                                self.sync_router();
                                let msg = if updated_vis {
                                    crate::tf!("已更新模型 {} 并关联新下载的视觉文件", ename)
                                } else {
                                    crate::tf!("模型 {} 下载校验完成（已在模型库中）", ename)
                                };
                                self.set_msg(msg, false);
                            } else {
                                self.model_store.models[idx] = prev;
                            }
                        } else {
                            let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                            self.add_scanned_models(ctx, vec![sm], &llama_dir);
                        }
                    } else if let Some(vp) = mmproj_path {
                        let vp_str = vp.display().to_string();
                        invalidate_file_exists_cache(&vp_str);
                        let mut linked_idx: Option<usize> = None;
                        if let Some(vdir) = vp.parent() {
                            let vdir_s = vdir.display().to_string();
                            for (idx, m) in self.model_store.models.iter().enumerate() {
                                let same_dir = std::path::Path::new(&m.path)
                                    .parent()
                                    .is_some_and(|p| {
                                        crate::ui::library::same_model_path(
                                            &p.display().to_string(),
                                            &vdir_s,
                                        )
                                    });
                                if same_dir && m.mmproj.trim().is_empty() {
                                    linked_idx = Some(idx);
                                    break;
                                }
                            }
                        }
                        if let Some(idx) = linked_idx {
                            let prev_mm = self.model_store.models[idx].mmproj.clone();
                            let prev_vis = self.model_store.models[idx].params.vision.clone();
                            let name = self.model_store.models[idx].name.clone();
                            self.model_store.models[idx].mmproj = vp_str.clone();
                            if prev_vis.eq_ignore_ascii_case("off") {
                                self.model_store.models[idx].params.vision.clear();
                                self.model_store.models[idx].sync_active_profile();
                            }
                            if self.save_models() {
                                self.edit_key = None;
                                self.sync_router();
                                self.set_msg(crate::tf!("视觉文件已下载并自动关联到 {}", name), false);
                            } else {
                                self.model_store.models[idx].mmproj = prev_mm;
                                if prev_vis.eq_ignore_ascii_case("off") {
                                    self.model_store.models[idx].params.vision = prev_vis;
                                    self.model_store.models[idx].sync_active_profile();
                                }
                            }
                        } else {
                            let fname = vp
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&vp_str);
                            self.set_msg(crate::tf!("已下载视觉文件：{}", fname), false);
                        }
                    }
                }
                BgUiResult::ScannedImportModels { items, from_folder } => {
                    if items.is_empty() {
                        let msg = if from_folder {
                            i18n::t("该目录（含 3 层子目录）下未找到可导入的 .gguf / .strata 模型文件")
                        } else {
                            i18n::t("仅支持拖入 .gguf / .strata 模型文件（或文件夹）、Strata 配置 (.json) 及启动脚本 (.bat/.sh)")
                        };
                        self.set_msg(msg, true);
                    } else {
                        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                        self.add_scanned_models(ctx, items, &llama_dir);
                    }
                }
                BgUiResult::StartupSyncModels(items) => {
                    let new_items: Vec<ScannedModel> = items
                        .into_iter()
                        .filter(|it| {
                            let p = it.path.display().to_string();
                            !self
                                .model_store
                                .models
                                .iter()
                                .any(|m| crate::ui::library::same_model_path(&m.path, &p))
                        })
                        .collect();
                    if !new_items.is_empty() {
                        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                        self.add_scanned_models(ctx, new_items, &llama_dir);
                    }
                }
                BgUiResult::RefreshedModelsMeta(items) => {
                    let prev_models = self.model_store.models.clone();
                    let mut updated = 0usize;
                    let mut arch_changed = false;
                    for (name, scanned_path, fsz, arch) in items {
                        if let Some(m) = self.model_store.models.iter_mut().find(|x| {
                            x.name == name
                                && crate::ui::library::same_model_path(&x.path, &scanned_path)
                        }) {
                            invalidate_gguf_meta_cache(&m.path);
                            invalidate_model_file_status_cache(&m.path);
                            invalidate_resolved_shards_cache(&m.path);
                            let mut changed = false;
                            if fsz > 0 && m.file_size != fsz {
                                m.file_size = fsz;
                                changed = true;
                            }
                            if !arch.is_empty() && m.arch != arch {
                                m.arch = arch;
                                changed = true;
                                arch_changed = true;
                            }
                            if changed {
                                updated += 1;
                            }
                        }
                    }
                    if updated > 0 {
                        if self.save_models() {
                            if arch_changed {
                                self.sync_router();
                            }
                            self.set_msg(crate::tf!("已刷新 {} 个模型的元数据", updated), false);
                        } else {
                            self.model_store.models = prev_models;
                        }
                    } else {
                        self.set_msg(i18n::t("模型库元数据均已是最新"), false);
                    }
                }
                BgUiResult::DuplicateCompanions(groups) => {
                    if groups.is_empty() {
                        self.dup_companions.clear();
                        self.set_msg(i18n::t("未发现重复的伴随文件"), false);
                    } else {
                        let wasted: u64 = groups
                            .iter()
                            .map(|g| g.file_size.saturating_mul(g.paths.len().saturating_sub(1) as u64))
                            .fold(0u64, u64::saturating_add);
                        let n = groups.len();
                        self.dup_companions = groups;
                        self.set_msg(
                            crate::tf!("发现 {} 组重复伴随文件，统一引用后可省 {}", n, fmt_bytes(wasted)),
                            false,
                        );
                    }
                }
                BgUiResult::ScannedLeftoverFiles(items) => {
                    if items.is_empty() {
                        self.leftover_files.clear();
                        self.set_msg(i18n::t("未发现残留 .part / .download 临时文件"), false);
                    } else {
                        let total: u64 = items
                            .iter()
                            .map(|(_, s)| *s)
                            .fold(0u64, u64::saturating_add);
                        let n = items.len();
                        self.leftover_files = items.into_iter().map(|(p, s)| (p, s, true)).collect();
                        self.set_msg(
                            crate::tf!(
                                "发现 {} 个残留临时文件（共 {}），请在下方确认清理",
                                n,
                                fmt_bytes(total)
                            ),
                            false,
                        );
                    }
                }
                BgUiResult::CleanedLeftoverFiles {
                    removed,
                    freed,
                    failed,
                } => {
                    if !removed.is_empty() {
                        let rem_set: std::collections::HashSet<std::path::PathBuf> =
                            removed.iter().cloned().collect();
                        self.leftover_files.retain(|(p, _, _)| !rem_set.contains(p));
                    }
                    let cnt = removed.len();
                    if cnt > 0 && failed == 0 {
                        self.set_msg(
                            crate::tf!(
                                "已清理 {} 个临时残留文件，释放 {}",
                                cnt.to_string(),
                                fmt_bytes(freed)
                            ),
                            false,
                        );
                    } else if cnt > 0 {
                        self.set_msg(
                            crate::tf!(
                                "已清理 {} 个临时残留文件（释放 {}），另有 {} 个清理失败",
                                cnt.to_string(),
                                fmt_bytes(freed),
                                failed.to_string()
                            ),
                            true,
                        );
                    } else {
                        self.set_msg(i18n::t("临时残留文件清理失败，请检查文件占用或权限"), true);
                    }
                }
                BgUiResult::PickedModelRelocate { model_name, path: Some(new_path) } => {
                    let mkey = format!("m:{}", model_name);
                    let is_running = self.launching.contains(&mkey)
                        || self
                            .model_store
                            .models
                            .iter()
                            .find(|x| x.name == model_name)
                            .is_some_and(|m| {
                                let (r, l, _) = self.model_state(m);
                                r || l
                            });
                    let mut_busy = self.engine_job.running
                        || self.engine_action_busy()
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if is_running || mut_busy {
                        self.set_msg(
                            i18n::t("模型正在运行、切换或调优，已取消重新定位"),
                            true,
                        );
                        continue;
                    }
                    let npath = new_path.display().to_string();
                    let fsz = total_model_file_size(&new_path);
                    let is_strata_ext = script::is_strata_file(&npath);
                    let arch = if is_strata_ext {
                        String::new()
                    } else {
                        script::read_gguf_meta(&npath)
                            .map(|g| g.arch)
                            .unwrap_or_default()
                    };
                    let mut linked_mm = false;
                    if let Some(idx) = self
                        .model_store
                        .models
                        .iter()
                        .position(|x| x.name == model_name)
                    {
                        let prev = self.model_store.models[idx].clone();
                        let entry = &mut self.model_store.models[idx];
                        let old_stem = std::path::Path::new(&entry.path)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let new_stem = std::path::Path::new(&npath)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if !entry.shard_overrides.is_empty() && old_stem != new_stem {
                            for ov in entry.shard_overrides.values() {
                                invalidate_file_exists_cache(ov);
                            }
                            entry.shard_overrides.clear();
                        }
                        invalidate_model_file_status_cache(&entry.path);
                        invalidate_model_file_status_cache(&npath);
                        invalidate_gguf_meta_cache(&entry.path);
                        invalidate_gguf_meta_cache(&npath);
                        invalidate_resolved_shards_cache(&entry.path);
                        invalidate_resolved_shards_cache(&npath);
                        if is_strata_ext && entry.engine.trim().eq_ignore_ascii_case("llama") {
                            let _ = entry.switch_engine("strata");
                        }
                        entry.path = npath.clone();
                        entry.arch = arch;
                        if fsz > 0 {
                            entry.file_size = fsz;
                        }
                        crate::ui::invalidate_matched_strata_cfg_cache();
                        let mm_missing = !entry.mmproj.trim().is_empty()
                            && !file_exists_cached(&entry.mmproj);
                        if entry.mmproj.trim().is_empty() || mm_missing {
                            if let Some(mm) = script::find_mmproj_in_dirs(&npath, &self.config.model_dirs) {
                                invalidate_file_exists_cache(&entry.mmproj);
                                invalidate_file_exists_cache(&mm);
                                entry.mmproj = mm;
                                linked_mm = true;
                            }
                        }
                        if self.save_models() {
                            self.edit_key = None;
                            self.sync_router();
                            let msg = if linked_mm {
                                crate::tf!("已重新定位 {}（并自动关联同目录视觉文件）", model_name)
                            } else {
                                crate::tf!("已重新定位 {}：{}", model_name, npath)
                            };
                            self.set_msg(msg, false);
                        } else {
                            self.model_store.models[idx] = prev;
                        }
                    } else {
                        // 选择器打开期间模型被改名/删除：找不到就明确提示，别静默吞掉
                        self.set_msg(
                            crate::tf!("模型 {} 不存在（可能已被改名或删除），重定位未生效", model_name),
                            true,
                        );
                    }
                }
                BgUiResult::PickedModelRelocate { path: None, .. } => {}
                BgUiResult::KilledExternalPid { pid, port } => {
                    self.confirm_kill_pid = None;
                    self.set_msg(crate::tf!("已结束占用端口 {} 的外部进程（PID {}）", port, pid), false);
                    self.spawn_proc_probe(ctx);
                }
                BgUiResult::PickedGgufForEdit { model_key, path: Some(p) } => {
                    let mut_busy = self.engine_job.running
                        || self.engine_action_busy()
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    let mname = model_key.strip_prefix("m:").unwrap_or(&model_key);
                    let is_running = self.launching.contains(&model_key)
                        || self
                            .model_store
                            .models
                            .iter()
                            .find(|x| x.name == mname)
                            .is_some_and(|m| {
                                let (r, l, _) = self.model_state(m);
                                r || l
                            });
                    if is_running || mut_busy {
                        self.set_msg(i18n::t("模型正在运行、切换或调优，已取消路径修改"), true);
                        continue;
                    }
                    let prefix = format!("{}|", model_key);
                    if self
                        .edit_key
                        .as_deref()
                        .is_some_and(|k| k == model_key || k.starts_with(&prefix))
                    {
                        self.edit_path = p.display().to_string();
                    }
                }
                BgUiResult::PickedGgufForEdit { path: None, .. } => {}
                BgUiResult::PickedMmprojForModel { model_name, path: Some(p) } => {
                    let mut_busy = self.engine_job.running
                        || self.engine_action_busy()
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if mut_busy {
                        self.set_msg(i18n::t("正在启动、切换、测速或调优中，已取消视觉文件修改"), true);
                        continue;
                    }
                    let mm = p.display().to_string();
                    let mkey = format!("m:{}", model_name);
                    let prefix = format!("{}|", mkey);
                    if let Some(idx) = self
                        .model_store
                        .models
                        .iter()
                        .position(|x| x.name == model_name)
                    {
                        let old_mm = self.model_store.models[idx].mmproj.clone();
                        invalidate_file_exists_cache(&old_mm);
                        invalidate_file_exists_cache(&mm);
                        self.model_store.models[idx].mmproj = mm.clone();
                        let prev_vis = self.model_store.models[idx].params.vision.clone();
                        if prev_vis.eq_ignore_ascii_case("off") {
                            self.model_store.models[idx].params.vision.clear();
                            self.model_store.models[idx].sync_active_profile();
                        }
                        if self.save_models() {
                            if self
                                .edit_key
                                .as_deref()
                                .is_some_and(|k| k == mkey || k.starts_with(&prefix))
                            {
                                self.edit_mmproj = mm.clone();
                                if prev_vis.eq_ignore_ascii_case("off") {
                                    self.m_edit.vision.clear();
                                }
                            }
                            self.sync_router();
                            self.set_msg(crate::tf!("已为 {} 指定视觉文件：{}", model_name, mm), false);
                        } else {
                            self.model_store.models[idx].mmproj = old_mm;
                            if prev_vis.eq_ignore_ascii_case("off") {
                                self.model_store.models[idx].params.vision = prev_vis;
                                self.model_store.models[idx].sync_active_profile();
                            }
                        }
                    } else {
                        self.set_msg(
                            crate::tf!("模型 {} 不存在（可能已被改名或删除），视觉文件未关联", model_name),
                            true,
                        );
                    }
                }
                BgUiResult::PickedMmprojForModel { path: None, .. } => {}
                BgUiResult::PickedMmprojForScript { script_key, path: Some(p) } => {
                    if self.tune_num.as_deref() == Some(script_key.as_str()) {
                        let tp = self.tune_params.get_or_insert_with(TuneParams::default);
                        tp.mmproj = p.display().to_string();
                        tp.vision = "on".to_string();
                    }
                }
                BgUiResult::PickedMmprojForScript { path: None, .. } => {}
                BgUiResult::PickedMmprojForStrataCfg { cfg_path, path: Some(p) } => {
                    if self.strata_cfg_path.as_ref() == Some(&cfg_path) {
                        self.strata_vision_cfg.mmproj = p.display().to_string();
                        self.strata_vision_cfg.enabled = true;
                    }
                }
                BgUiResult::PickedMmprojForStrataCfg { path: None, .. } => {}
                BgUiResult::PickedShardForModel { model_name, path: Some(p) } => {
                    let mut_busy = self.engine_job.running
                        || self.engine_action_busy()
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if mut_busy {
                        self.set_msg(i18n::t("正在启动、切换、测速或调优中，已取消 --shard 修改"), true);
                        continue;
                    }
                    let ps = p.display().to_string();
                    if let Some(idx) = self
                        .model_store
                        .models
                        .iter()
                        .position(|x| x.name == model_name)
                    {
                        let prev = self.model_store.models[idx].clone();
                        let entry = &mut self.model_store.models[idx];
                        invalidate_file_exists_cache(&entry.params.shard);
                        invalidate_file_exists_cache(&ps);
                        invalidate_resolved_shards_cache(&entry.path);
                        entry.params.shard = ps.clone();
                        if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                            entry.sync_active_profile();
                        }
                        if self.save_models() {
                            let mkey = format!("m:{}", model_name);
                            let prefix = format!("{}|", mkey);
                            if self
                                .edit_key
                                .as_deref()
                                .is_some_and(|k| k == mkey || k.starts_with(&prefix))
                            {
                                self.m_edit.shard = ps;
                            }
                            self.sync_router();
                            self.set_msg(crate::tf!("已为 {} 设置 --shard 伴随分片", model_name), false);
                        } else {
                            self.model_store.models[idx] = prev;
                        }
                    } else {
                        self.set_msg(
                            crate::tf!("模型 {} 不存在（可能已被改名或删除），--shard 未设置", model_name),
                            true,
                        );
                    }
                }
                BgUiResult::PickedShardForModel { path: None, .. } => {}
                BgUiResult::PickedShardSlotForModel {
                    model_name,
                    shard_index,
                    path: Some(p),
                } => {
                    let mut_busy = self.engine_job.running
                        || self.engine_action_busy()
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if mut_busy {
                        self.set_msg(i18n::t("正在启动、切换、测速或调优中，已取消分片路径修改"), true);
                        continue;
                    }
                    if shard_index < 2 {
                        self.set_msg(i18n::t("主分片 00001 不可在分片槽位中覆盖"), true);
                        continue;
                    }
                    let is_gguf = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("gguf"));
                    if !p.is_file() || !is_gguf {
                        self.set_msg(i18n::t("请选择有效的 .gguf 分片文件"), true);
                        continue;
                    }
                    let ps = p.display().to_string();
                    if let Some(idx) = self
                        .model_store
                        .models
                        .iter()
                        .position(|x| x.name == model_name)
                    {
                        let prev = self.model_store.models[idx].clone();
                        if crate::ui::library::same_model_path(&ps, &prev.path) {
                            self.set_msg(i18n::t("不能把主分片本身设为其它分片槽位"), true);
                            continue;
                        }
                        if prev
                            .shard_overrides
                            .iter()
                            .any(|(&k, v)| k != shard_index && crate::ui::library::same_model_path(&ps, v))
                        {
                            self.set_msg(i18n::t("该分片文件已被指定给其它分片槽位"), true);
                            continue;
                        }
                        let entry = &mut self.model_store.models[idx];
                        if let Some(old) = entry.shard_overrides.get(&shard_index) {
                            invalidate_file_exists_cache(old);
                        }
                        invalidate_file_exists_cache(&ps);
                        invalidate_model_file_status_cache(&entry.path);
                        invalidate_resolved_shards_cache(&entry.path);
                        entry.shard_overrides.insert(shard_index, ps);
                        if self.save_models() {
                            self.sync_router();
                            self.set_msg(
                                crate::tf!(
                                    "已为 {} 手动指定第 {} 分片",
                                    model_name,
                                    format!("{:05}", shard_index)
                                ),
                                false,
                            );
                        } else {
                            self.model_store.models[idx] = prev;
                        }
                    } else {
                        self.set_msg(
                            crate::tf!("模型 {} 不存在（可能已被改名或删除），分片未设置", model_name),
                            true,
                        );
                    }
                }
                BgUiResult::PickedShardSlotForModel { path: None, .. } => {}
                BgUiResult::PickedPleForModel { model_name, path: Some(p) } => {
                    let mut_busy = self.engine_job.running
                        || self.engine_action_busy()
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if mut_busy {
                        self.set_msg(i18n::t("正在启动、切换、测速或调优中，已取消 PLE 权重修改"), true);
                        continue;
                    }
                    let ps = p.display().to_string();
                    if let Some(idx) = self
                        .model_store
                        .models
                        .iter()
                        .position(|x| x.name == model_name)
                    {
                        let prev = self.model_store.models[idx].clone();
                        let entry = &mut self.model_store.models[idx];
                        invalidate_file_exists_cache(&entry.params.ple_gguf);
                        invalidate_file_exists_cache(&ps);
                        entry.params.ple_gguf = ps.clone();
                        if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                            entry.sync_active_profile();
                        }
                        if self.save_models() {
                            let mkey = format!("m:{}", model_name);
                            let prefix = format!("{}|", mkey);
                            if self
                                .edit_key
                                .as_deref()
                                .is_some_and(|k| k == mkey || k.starts_with(&prefix))
                            {
                                self.m_edit.ple_gguf = ps;
                            }
                            self.sync_router();
                            self.set_msg(crate::tf!("已为 {} 设置 PLE 权重文件", model_name), false);
                        } else {
                            self.model_store.models[idx] = prev;
                        }
                    } else {
                        self.set_msg(
                            crate::tf!("模型 {} 不存在（可能已被改名或删除），PLE 权重未设置", model_name),
                            true,
                        );
                    }
                }
                BgUiResult::PickedPleForModel { path: None, .. } => {}
                BgUiResult::PickedShardForScript { script_key, path: Some(p) } => {
                    if self.tune_num.as_deref() == Some(script_key.as_str()) {
                        let tp = self.tune_params.get_or_insert_with(TuneParams::default);
                        tp.shard = p.display().to_string();
                    }
                }
                BgUiResult::PickedShardForScript { path: None, .. } => {}
                BgUiResult::PickedCacheDiskForModel { model_name, dir: Some(d) } => {
                    let mut_busy = self.engine_job.running
                        || self.engine_action_busy()
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if mut_busy {
                        self.set_msg(i18n::t("正在启动、切换、测速或调优中，已取消磁盘缓存目录修改"), true);
                        continue;
                    }
                    let ds = d.display().to_string();
                    if let Some(idx) = self.model_store.models.iter().position(|x| x.name == model_name) {
                        let prev = self.model_store.models[idx].clone();
                        let entry = &mut self.model_store.models[idx];
                        entry.params.cache_disk = ds.clone();
                        if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                            entry.sync_active_profile();
                        }
                        if self.save_models() {
                            let mkey = format!("m:{}", model_name);
                            let prefix = format!("{}|", mkey);
                            if self
                                .edit_key
                                .as_deref()
                                .is_some_and(|k| k == mkey || k.starts_with(&prefix))
                            {
                                self.m_edit.cache_disk = ds;
                            }
                            self.set_msg(crate::tf!("已为 {} 设置磁盘缓存目录", model_name), false);
                        } else {
                            self.model_store.models[idx] = prev;
                        }
                    } else {
                        self.set_msg(
                            crate::tf!("模型 {} 不存在（可能已被改名或删除），磁盘缓存目录未设置", model_name),
                            true,
                        );
                    }
                }
                BgUiResult::PickedCacheDiskForModel { dir: None, .. } => {}
                BgUiResult::PickedCacheDiskForScript { script_key, dir: Some(d) } => {
                    if self.tune_num.as_deref() == Some(script_key.as_str()) {
                        let tp = self.tune_params.get_or_insert_with(TuneParams::default);
                        tp.cache_disk = d.display().to_string();
                    }
                }
                BgUiResult::PickedCacheDiskForScript { dir: None, .. } => {}

                BgUiResult::PickedStrataExtraFile { cfg_path, field, path: Some(p) } => {
                    if self.strata_cfg_path.as_ref() == Some(&cfg_path) {
                        let ps = p.display().to_string();
                        match field {
                            0 => self.strata_extra_cfg.qwen4_mtp = ps,
                            1 => self.strata_extra_cfg.ple_gguf = ps,
                            2 => self.strata_extra_cfg.ngram = ps,
                            3 => self.strata_extra_cfg.dflash = ps,
                            4 => self.strata_extra_cfg.expert_profile = ps,
                            _ => self.strata_extra_cfg.pack = ps,
                        }
                    }
                }
                BgUiResult::PickedStrataExtraFile { path: None, .. } => {}
                BgUiResult::PickedStrataTokenizerDir { cfg_path, dir: Some(d) } => {
                    if self.strata_cfg_path.as_ref() == Some(&cfg_path) {
                        self.strata_extra_cfg.tokenizer = d.display().to_string();
                    }
                }
                BgUiResult::PickedStrataTokenizerDir { dir: None, .. } => {}
                BgUiResult::PickedChatImage(img) => {
                    if let Some(p) = img {
                        let img_len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        if img_len == 0 {
                            self.set_msg(i18n::t("所选图片无效或为空文件"), true);
                        } else if img_len > 8 * 1024 * 1024 {
                            self.set_msg(i18n::t("图片不能超过 8 MB"), true);
                        } else {
                            let fname = p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("image")
                                .to_string();
                            self.quick_chat_image = Some(p);
                            if self.quick_chat_prompt.trim().is_empty()
                                || self.quick_chat_prompt == i18n::t("你好，请用一句话介绍一下你自己。")
                            {
                                self.quick_chat_prompt = i18n::t("请简要描述这张图片里的内容。").to_string();
                            }
                            self.set_msg(crate::tf!("已挂载视觉测试图片：{}", fname), false);
                        }
                    }
                }
                BgUiResult::PickedChatPanelImage(img) => {
                    if let Some(p) = img {
                        let img_len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        if img_len == 0 {
                            self.set_msg(i18n::t("所选图片无效或为空文件"), true);
                        } else if img_len > 8 * 1024 * 1024 {
                            self.set_msg(i18n::t("图片不能超过 8 MB"), true);
                        } else {
                            let fname = p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("image")
                                .to_string();
                            self.chat_ui.pending_image = Some(p);
                            self.set_msg(crate::tf!("已附加图片到当前对话：{}", fname), false);
                        }
                    }
                }
                BgUiResult::QuickChatDone {
                    target_key,
                    res,
                    is_bench,
                } => {
                    self.quick_chat_busy
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                    if is_bench {
                        match res {
                            Ok(ref rep) => {
                                let mname_opt = target_key.strip_prefix("m:");
                                let tg_opt = rep.tps.filter(|x| x.is_finite() && *x > 0.0);
                                let mut saved_ok = true;
                                if let (Some(mname), Some(tg)) = (mname_opt, tg_opt) {
                                    if let Some(idx) =
                                        self.model_store.models.iter().position(|x| x.name == mname)
                                    {
                                        let prev = self.model_store.models[idx].clone();
                                        let eng = script::resolve_engine(&self.model_store.models[idx]);
                                        let pp = rep
                                            .prompt_tps
                                            .filter(|x| x.is_finite() && *x >= 0.0)
                                            .unwrap_or(0.0);
                                        self.model_store.models[idx].record_engine_bench(eng, pp, tg);
                                        if !self.save_models() {
                                            self.model_store.models[idx] = prev;
                                            saved_ok = false;
                                        }
                                    }
                                }
                                if saved_ok {
                                    let label = mname_opt.unwrap_or(&target_key);
                                    if let Some(tg) = tg_opt {
                                        self.set_msg(
                                            crate::tf!(
                                                "标准测速完成：{} 解码 {} t/s",
                                                label,
                                                format!("{:.1}", tg)
                                            ),
                                            false,
                                        );
                                    } else {
                                        self.set_msg(
                                            crate::tf!("标准测速完成：{}", label),
                                            false,
                                        );
                                    }
                                }
                            }
                            Err(ref e) => {
                                self.set_msg(crate::tf!("标准测速失败：{}", e), true);
                            }
                        }
                    } else {
                        if let Ok(ref rep) = res {
                            let pending = std::mem::take(&mut self.quick_chat_pending_prompt);
                            if !pending.is_empty() {
                                if self.quick_chat_history.0 != target_key {
                                    self.quick_chat_history = (target_key.clone(), Vec::new());
                                }
                                let still_same_prompt = self.quick_chat_prompt.trim() == pending;
                                self.quick_chat_history
                                    .1
                                    .push((pending, rep.content.trim().to_string()));
                                if self.quick_chat_history.1.len() > 10 {
                                    self.quick_chat_history.1.remove(0);
                                }
                                if still_same_prompt {
                                    self.quick_chat_image = None;
                                    self.quick_chat_prompt.clear();
                                }
                            }
                            if let Some(mname) = target_key.strip_prefix("m:") {
                                if let Some(tg) = rep.tps.filter(|x| x.is_finite() && *x > 0.0) {
                                    if let Some(idx) =
                                        self.model_store.models.iter().position(|x| x.name == mname)
                                    {
                                        let prev = self.model_store.models[idx].clone();
                                        let eng = script::resolve_engine(&self.model_store.models[idx]);
                                        let pp = rep
                                            .prompt_tps
                                            .filter(|x| x.is_finite() && *x >= 0.0)
                                            .unwrap_or(0.0);
                                        self.model_store.models[idx].record_engine_bench(eng, pp, tg);
                                        if !self.save_models() {
                                            self.model_store.models[idx] = prev;
                                        }
                                    }
                                }
                            }
                        } else if let Err(ref e) = res {
                            self.quick_chat_pending_prompt.clear();
                            self.set_msg(crate::tf!("请求失败：{}", e), true);
                        }
                        self.quick_chat_result = Some((target_key, res));
                    }
                }
                BgUiResult::AutoScanModelCompanions {
                    model_name,
                    model_path,
                    shard,
                    mmproj,
                } => {
                    let mkey = format!("m:{}", model_name);
                    let prefix = format!("{}|", mkey);
                    let editing = self
                        .edit_key
                        .as_deref()
                        .is_some_and(|k| k == mkey || k.starts_with(&prefix));
                    if let Some(idx) = self
                        .model_store
                        .models
                        .iter()
                        .position(|x| x.name == model_name)
                    {
                        let stored_path_matches = crate::ui::library::same_model_path(
                            &self.model_store.models[idx].path,
                            &model_path,
                        );
                        let edit_path_matches = !editing
                            || crate::ui::library::same_model_path(&self.edit_path, &model_path);
                        if !stored_path_matches || !edit_path_matches {
                            self.set_msg(i18n::t("扫描结果已过期，未修改模型"), true);
                            continue;
                        }
                        let prev = self.model_store.models[idx].clone();
                        let mut found_any = false;
                        let mut new_shard: Option<String> = None;
                        let mut new_mm: Option<String> = None;
                        if let Some(v) = shard {
                            invalidate_file_exists_cache(&v);
                            let entry = &mut self.model_store.models[idx];
                            invalidate_file_exists_cache(&entry.params.shard);
                            entry.params.shard = v.clone();
                            if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                                entry.sync_active_profile();
                            }
                            new_shard = Some(v);
                            found_any = true;
                        }
                        if let Some(mm) = mmproj {
                            invalidate_file_exists_cache(&mm);
                            let entry = &mut self.model_store.models[idx];
                            if entry.mmproj.trim().is_empty() {
                                entry.mmproj = mm.clone();
                                new_mm = Some(mm);
                                found_any = true;
                            }
                        }
                        if found_any {
                            if self.save_models() {
                                if editing {
                                    if let Some(v) = new_shard {
                                        self.m_edit.shard = v;
                                    }
                                    if let Some(mm) = new_mm {
                                        if self.edit_mmproj.trim().is_empty() {
                                            self.edit_mmproj = mm;
                                        }
                                    }
                                }
                                invalidate_resolved_shards_cache(&model_path);
                                self.sync_router();
                                self.set_msg(i18n::t("已自动扫描并绑定伴随文件"), false);
                            } else {
                                self.model_store.models[idx] = prev;
                            }
                        } else {
                            self.set_msg(i18n::t("未发现可自动绑定的 ngram / 视觉文件"), false);
                        }
                    } else {
                        self.set_msg(i18n::t("未发现可自动绑定的 ngram / 视觉文件"), false);
                    }
                }
                BgUiResult::AutoFindSharedPle { model_name, model_path, ple } => {
                    if let Some(found_ple) = ple {
                        let mkey = format!("m:{}", model_name);
                        let prefix = format!("{}|", mkey);
                        let editing = self
                            .edit_key
                            .as_deref()
                            .is_some_and(|k| k == mkey || k.starts_with(&prefix));
                        if let Some(idx) = self
                            .model_store
                            .models
                            .iter()
                            .position(|x| x.name == model_name)
                        {
                            let stored_path_matches = crate::ui::library::same_model_path(
                                &self.model_store.models[idx].path,
                                &model_path,
                            );
                            let edit_path_matches = !editing
                                || crate::ui::library::same_model_path(&self.edit_path, &model_path);
                            if !stored_path_matches || !edit_path_matches {
                                self.set_msg(i18n::t("扫描结果已过期，未修改模型"), true);
                                continue;
                            }
                            invalidate_file_exists_cache(&found_ple);
                            let prev = self.model_store.models[idx].clone();
                            let entry = &mut self.model_store.models[idx];
                            invalidate_file_exists_cache(&entry.params.ple_gguf);
                            entry.params.ple_gguf = found_ple.clone();
                            if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                                entry.sync_active_profile();
                            }
                            if self.save_models() {
                                if editing {
                                    self.m_edit.ple_gguf = found_ple.clone();
                                }
                                self.sync_router();
                                let fname = std::path::Path::new(&found_ple)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(&found_ple);
                                self.set_msg(crate::tf!("已自动绑定 PLE 权重：{}", fname), false);
                            } else {
                                self.model_store.models[idx] = prev;
                            }
                        }
                    } else {
                        self.set_msg(i18n::t("未在同目录或模型目录中发现 *-PLE-*.gguf 文件"), false);
                    }
                }
                BgUiResult::AbBenchDone {
                    model_name,
                    llama,
                    strata,
                } => {
                    let mut saved_ok = true;
                    if llama.is_ok() || strata.is_ok() {
                        if let Some(idx) =
                            self.model_store.models.iter().position(|x| x.name == model_name)
                        {
                            let prev = self.model_store.models[idx].clone();
                            let entry = &mut self.model_store.models[idx];
                            if let Ok(ref lb) = llama {
                                entry.record_engine_bench_full(
                                    "llama",
                                    lb.pp_tps,
                                    lb.tg_tps,
                                    lb.ttft_ms,
                                    lb.peak_vram_gb,
                                );
                            }
                            if let Ok(ref sb) = strata {
                                entry.record_engine_bench_full(
                                    "strata",
                                    sb.pp_tps,
                                    sb.tg_tps,
                                    sb.ttft_ms,
                                    sb.peak_vram_gb,
                                );
                            }
                            if !self.save_models() {
                                self.model_store.models[idx] = prev;
                                saved_ok = false;
                            }
                        }
                    }
                    if saved_ok {
                    match (&llama, &strata) {
                        (Ok(lb), Ok(sb)) => {
                            self.set_msg(
                                crate::tf!(
                                    "双引擎 A/B 对比完成：llama {} t/s vs Strata {} t/s",
                                    format!("{:.1}", lb.tg_tps),
                                    format!("{:.1}", sb.tg_tps)
                                ),
                                false,
                            );
                        }
                        (Ok(lb), Err(e)) => {
                            self.set_msg(
                                crate::tf!(
                                    "已保存 llama.cpp 成绩（{} t/s），但 Strata 测速失败：{}",
                                    format!("{:.1}", lb.tg_tps),
                                    e
                                ),
                                true,
                            );
                        }
                        (Err(e), Ok(sb)) => {
                            self.set_msg(
                                crate::tf!(
                                    "已保存 Strata 成绩（{} t/s），但 llama.cpp 测速失败：{}",
                                    format!("{:.1}", sb.tg_tps),
                                    e
                                ),
                                true,
                            );
                        }
                        (Err(e1), Err(e2)) => {
                            self.set_msg(
                                crate::tf!("双引擎对比均失败：llama ({}) / Strata ({})", e1, e2),
                                true,
                            );
                        }
                    }
                    }
                    self.refresh();
                }
                BgUiResult::PickedStrataJsonForScript { script_path, path: Some(new_json) } => {
                    let mut_busy = self.engine_job.running
                        || self.engine_action_busy()
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if !script::is_strata_json_config(&new_json) {
                        self.set_msg(i18n::t("不是有效的 Strata 配置文件（缺少 args 参数数组）"), true);
                    } else if let Some(sc) = self.scripts.iter().find(|x| x.path == script_path).cloned() {
                        let sc_active = sc.running
                            || sc.loading
                            || self.launching.contains(&script::script_key(&sc));
                        if sc_active || mut_busy {
                            self.set_msg(i18n::t("脚本正在运行、切换或调优中，已取消配置文件修改"), true);
                            continue;
                        }
                        let content = sc.read_content();
                        let has_cfg = sc
                            .path
                            .parent()
                            .and_then(|d| script::strata_run_config_path(&content, d))
                            .is_some();
                        let res: Result<String, String> = if has_cfg {
                            let abs = std::fs::canonicalize(&new_json)
                                .unwrap_or(new_json)
                                .display()
                                .to_string();
                            let clean = if let Some(unc) = abs.strip_prefix(r"\\?\UNC\") {
                                format!(r"\\{}", unc)
                            } else {
                                abs.strip_prefix(r"\\?\").unwrap_or(&abs).to_string()
                            };
                            let updated = script::update_strata_run_config_path(&content, &clean);
                            sc.write_content(&updated)
                                .map(|_| clean)
                                .map_err(|e| crate::tf!("保存失败：{}", e))
                        } else {
                            script::convert_script_to_strata_config(&sc, &new_json, &self.config.strata_path)
                        };
                        match res {
                            Ok(clean) => {
                                invalidate_script_health_cache(&script_path);
                                invalidate_strata_cfg_companions_cache(std::path::Path::new(&clean));
                                self.strata_meta_path = None;
                                self.strata_params_num = None;
                                self.strata_cfg_path = None;
                                self.detail_strata_cfg_key = None;
                                self.set_msg(crate::tf!("已重新指定 Strata 配置文件：{}", clean), false);
                                self.refresh();
                            }
                            Err(e) => self.set_msg(e, true),
                        }
                    }
                }
                BgUiResult::PickedStrataJsonForScript { path: None, .. } => {}
                BgUiResult::PickedBackupExport(Some(dst)) => {
                    match config::export_backup(&dst, &self.config, &self.model_store) {
                        Ok(_) => self.set_msg(crate::tf!("已导出配置备份：{}", dst.display()), false),
                        Err(e) => self.set_msg(crate::tf!("导出备份失败：{}", e), true),
                    }
                }
                BgUiResult::PickedBackupExport(None) => {}
                BgUiResult::LlamaVersionDeleted {
                    label,
                    was_active,
                    prev_llama_path,
                    fallback_llama_path,
                    res,
                } => match res {
                    Ok(updated_list) => {
                        if was_active {
                            self.llama_ver = None;
                            // 活动版本路径在启动删除后台任务前已持久化切换；此处绝不回滚到已删除目录。
                            self.sync_path_env_files();
                            self.sync_router();
                        }
                        *self.llama_versions.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(updated_list);
                        self.set_msg(crate::tf!("已删除 llama.cpp 版本 {}", label), false);
                    }
                    Err(e) => {
                        if was_active {
                            if let Some(prev) = prev_llama_path {
                                let still_on_fallback = fallback_llama_path
                                    .as_deref()
                                    .is_none_or(|fb| self.config.llama_path == fb);
                                if still_on_fallback
                                    && (prev.is_empty() || std::path::Path::new(&prev).is_dir())
                                {
                                    self.config.llama_path = prev;
                                    let _ = self.save_config();
                                    self.llama_ver = None;
                                    self.sync_path_env_files();
                                }
                            }
                        }
                        self.set_msg(e, true);
                    }
                },
                BgUiResult::PickedBackupImport(Some(src)) => {
                    let mut_busy = self.engine_action_busy()
                        || self.engine_job.running
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if mut_busy {
                        self.set_msg(
                            i18n::t("正在启动、切换、调优或安装引擎，请稍后再还原配置备份"),
                            true,
                        );
                        continue;
                    }
                    match config::import_backup(&src) {
                        Ok(bak) => {
                            let snap_name = config::snapshot_before_import(&self.config, &self.model_store)
                                .ok()
                                .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string));
                            // 两阶段提交：先把备份原子写入两份磁盘文件，任一失败就回滚已写入的一半；
                            // 磁盘全部提交成功后才改内存与 UI 状态，避免跨文件半提交。
                            config::Config::clear_load_io_error();
                            model_store::ModelStore::clear_load_io_error();
                            let ok1 = bak.config.save().is_ok();
                            let ok2 = if ok1 { bak.models.save().is_ok() } else { false };
                            if !ok1 || !ok2 {
                                if ok1 {
                                    // 内存里仍是旧配置，用它回滚已写入的新 config.json
                                    let _ = self.config.save();
                                }
                                self.set_msg(
                                    match snap_name {
                                        Some(sn) => crate::tf!(
                                            "导入备份失败：磁盘写入未全部成功，已回滚（原配置已快照为 {}）",
                                            sn
                                        ),
                                        None => "导入备份失败：磁盘写入未全部成功，已回滚".to_string(),
                                    },
                                    true,
                                );
                            } else {
                            self.config = bak.config;
                            self.model_store = bak.models;
                            engine::set_proxy(&self.config.proxy);
                            engine::set_github_token(&self.config.github_token);
                            system::set_strata_hint(&self.config.strata_path);
                            script::set_lan_share(self.config.lan_share);
                            script::set_strata_api_key(&self.config.strata_api_key);
                            script::set_global_model_dirs(self.config.model_dirs.clone());
                            crate::invalidate_all_companion_caches();
                            crate::ui::settings::invalidate_strata_engine_exe_cache();
                            script::invalidate_strata_config_match_cache();
                            crate::ui::invalidate_matched_strata_cfg_cache();
                            i18n::reload_packs();
                            if !i18n::set_by_code(&self.config.lang) {
                                self.config.lang = "zh".to_string();
                                let _ = self.config.save();
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                                i18n::t("模型启动器").to_string(),
                            ));
                            self.applied_top = self.config.always_on_top;
                            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                                if self.config.always_on_top {
                                    egui::WindowLevel::AlwaysOnTop
                                } else {
                                    egui::WindowLevel::Normal
                                },
                            ));
                            match self.config.theme.as_str() {
                                "light" => ctx.set_theme(egui::ThemePreference::Light),
                                "dark" => ctx.set_theme(egui::ThemePreference::Dark),
                                _ => {
                                    if system::system_dark() {
                                        ctx.set_theme(egui::ThemePreference::Dark);
                                    } else {
                                        ctx.set_theme(egui::ThemePreference::Light);
                                    }
                                }
                            }
                            theme::apply(ctx);
                            self.log_days_buf = self.config.log_retention_days.to_string();
                            self.output_path_buf = self.config.output_path.clone();
                            self.output_path_synced = self.config.output_path.clone();
                            self.github_token_buf = self.config.github_token.clone();
                            self.hf_token_buf = self.config.hf_token.clone();
                            self.router_port_buf = self.config.router_port.clone();
                            self.router_idle_buf = self.config.router_idle_unload_min.to_string();
                            self.router_api_key_buf = self.config.router_api_key.clone();
                            self.proxy_buf = self.config.proxy.clone();
                            self.proxy_synced = self.config.proxy.clone();
                            self.lan_port_chat_buf = self.config.lan_port_chat.clone();
                            self.lan_port_strata_buf = self.config.lan_port_strata.clone();
                            self.lan_port_draw_buf = self.config.lan_port_draw.clone();
                            self.strata_api_key_cfg_buf = self.config.strata_api_key.clone();
                            self.strata_api_key_cfg_synced = self.config.strata_api_key.clone();
                            self.strata_monitor_pinned_key = None;
                            self.reset_strata_probe_state(true);
                            self.hub_download_dir = if !self.config.hub_download_dir.trim().is_empty() {
                                self.config.hub_download_dir.clone()
                            } else {
                                script::scripts_dir()
                                    .parent()
                                    .map(|p| p.join("models").display().to_string())
                                    .unwrap_or_default()
                            };
                            self.llama_ver = None;
                            *self.llama_versions.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            self.sd_ver = None;
                            self.comfy_ver = None;
                            *self.strata_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            *self.strata_engines.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            *self.strata_archs_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            *self.strata_latest.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            self.router_strata_synced = false;
                            self.edit_key = None;
                            self.editing = None;
                            self.editing_buf.clear();
                            self.tune_num = None;
                            self.tune_params = None;
                            self.tune_saved = None;
                            self.tune_origin = None;
                            self.strata_meta_path = None;
                            self.strata_params_num = None;
                            self.strata_cfg_path = None;
                            self.detail_strata_cfg_key = None;
                            *self.llama_stats_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            self.health_issues.clear();
                            self.dup_companions.clear();
                            self.leftover_files.clear();
                            self.library_selected.clear();
                            self.sidebar_selected.clear();
                            self.sidebar_anchor = None;
                            self.confirm_batch_remove = None;
                            self.confirm_sidebar_batch_delete = None;
                            self.confirm_prune_missing = None;
                            self.confirm_kill_pid = None;
                            self.confirm_del_llama_ver = None;
                            self.edit_script_port_key = None;
                            self.comfy_num = None;
                            self.quick_chat_history = (String::new(), Vec::new());
                            self.quick_chat_pending_prompt.clear();
                            self.quick_chat_result = None;
                            if let Some(SelectedItem::Model(ref name)) = self.selected {
                                if !self.model_store.models.iter().any(|m| m.name == *name) {
                                    self.selected = None;
                                }
                            }
                            self.sync_path_env_files();
                            self.router.clear_all();
                            self.sync_router();
                            self.refresh();
                            let msg = match snap_name {
                                Some(sn) => crate::tf!(
                                    "已还原配置备份（共 {} 个模型；原配置已快照为 {}）",
                                    self.model_store.models.len(),
                                    sn
                                ),
                                None => crate::tf!(
                                    "已还原配置备份（共 {} 个模型）",
                                    self.model_store.models.len()
                                ),
                            };
                            self.set_msg(msg, false);
                            }
                        }
                        Err(e) => self.set_msg(crate::tf!("导入备份失败：{}", e), true),
                    }
                }
                BgUiResult::PickedBackupImport(None) => {}
                BgUiResult::PickedDir { slot, dir: Some(dir) } => {
                    let raw = dir.display().to_string();
                    match slot {
                        0 | 5 => {
                            let prev = self.config.llama_path.clone();
                            self.config.llama_path = script::resolve_llama_dir(&raw);
                            if self.save_config() {
                                self.llama_ver = None;
                                *self.llama_versions.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                self.sync_path_env_files();
                                self.sync_router();
                                let msg = if slot == 5 {
                                    i18n::t("llama.cpp 路径已保存")
                                } else {
                                    i18n::t("路径已保存")
                                };
                                self.set_msg(msg, false);
                            } else {
                                self.config.llama_path = prev;
                            }
                        }
                        1 => {
                            let prev = self.config.sd_path.clone();
                            self.config.sd_path = script::resolve_sd_dir(&raw);
                            if self.save_config() {
                                self.sd_ver = None;
                                self.sync_path_env_files();
                                self.set_msg(i18n::t("路径已保存"), false);
                            } else {
                                self.config.sd_path = prev;
                            }
                        }
                        2 => {
                            let prev = self.config.comfy_path.clone();
                            self.config.comfy_path = raw;
                            if self.save_config() {
                                self.comfy_ver = None;
                                self.sync_path_env_files();
                                self.set_msg(i18n::t("路径已保存"), false);
                                match script::ensure_comfy_script(&self.config.comfy_path, &self.scripts) {
                                    Ok(Some(p)) => {
                                        let name = p
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("")
                                            .to_string();
                                        self.set_msg(crate::tf!("路径已保存，并自动生成启动项：{}", name), false);
                                        self.refresh();
                                    }
                                    Ok(None) => {}
                                    Err(e) => {
                                        self.set_msg(crate::tf!("自动生成 ComfyUI 启动项失败：{}", e), true);
                                    }
                                }
                            } else {
                                self.config.comfy_path = prev;
                            }
                        }
                        3 => {
                            let prev_cfg = self.config.output_path.clone();
                            let prev_buf = self.output_path_buf.clone();
                            let prev_sync = self.output_path_synced.clone();
                            self.config.output_path = raw.clone();
                            self.output_path_buf = raw.clone();
                            self.output_path_synced = raw;
                            if self.save_config() {
                                let now = script::resolve_output_dir(
                                    &self.config.comfy_path,
                                    &self.config.output_path,
                                );
                                self.set_msg(crate::tf!("出图目录已保存：{}", now), false);
                            } else {
                                self.config.output_path = prev_cfg;
                                self.output_path_buf = prev_buf;
                                self.output_path_synced = prev_sync;
                            }
                        }
                        _ => {
                            let prev = self.config.strata_path.clone();
                            self.config.strata_path = raw;
                            if self.save_config() {
                                *self.strata_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                *self.strata_engines.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                *self.strata_archs_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                *self.strata_latest.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                self.router_strata_synced = false;
                                system::set_strata_hint(&self.config.strata_path);
                                crate::ui::settings::invalidate_strata_engine_exe_cache();
                                script::invalidate_strata_config_match_cache();
                                crate::ui::invalidate_matched_strata_cfg_cache();
                                self.sync_path_env_files();
                                self.sync_router();
                                self.set_msg(i18n::t("Strata 路径已保存"), false);
                            } else {
                                self.config.strata_path = prev;
                            }
                        }
                    }
                }
                BgUiResult::PickedDir { dir: None, .. } => {}
                BgUiResult::AppUpdate { info, manual } => {
                    match info {
                        Some(u) if system::is_newer_version(&u.latest, env!("CARGO_PKG_VERSION")) => {
                            self.app_update_checked = true;
                            let ver = u.latest.clone();
                            let u_clone = u.clone();
                            self.app_update = Some(u);
                            if manual {
                                self.set_msg(crate::tf!("发现新版本 v{}", ver), false);
                            }
                            if self.config.auto_update {
                                let _ = self.spawn_update_download(ctx, &u_clone);
                            }
                        }
                        Some(_) => {
                            self.app_update_checked = true;
                            self.app_update = None;
                            if manual {
                                self.set_msg(i18n::t("当前已是最新版本"), false);
                            }
                        }
                        None => {
                            if manual {
                                self.set_msg(i18n::t("检查更新失败，请稍后重试或配置代理"), true);
                            }
                        }
                    }
                }
                BgUiResult::UpdateDownload { version, temp, error, warning } => {
                    self.update_busy.store(false, std::sync::atomic::Ordering::SeqCst);
                    match (temp, error) {
                        (Some(tmp), None) => {
                            self.update_ready = Some((tmp, version));
                            self.update_error = None;
                            self.update_warn = warning.clone();
                            if let Some(w) = warning {
                                self.set_msg(w, false);
                            }
                        }
                        (_, Some(e)) => {
                            self.update_ready = None;
                            self.update_error = Some(e);
                            self.update_warn = None;
                        }
                        (None, None) => {}
                    }
                }
                BgUiResult::PickedHardlinkQueryPath(Some(p)) => {
                    if !self.hardlink_tool.busy.load(std::sync::atomic::Ordering::SeqCst) {
                        let s = p.display().to_string();
                        self.hardlink_tool.query_path = s.clone();
                        self.spawn_hardlink_query(ctx, vec![p], s);
                    }
                }
                BgUiResult::PickedHardlinkQueryPath(None) => {}
                BgUiResult::PickedHardlinkSrcFile(Some(p)) => {
                    let s = p.display().to_string();
                    self.hardlink_tool.create_src = s;
                    if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                        if self.hardlink_tool.create_dst_name.trim().is_empty()
                            || self.hardlink_tool.create_dst_name == self.hardlink_tool.last_auto_dst_name
                        {
                            self.hardlink_tool.create_dst_name = fname.to_string();
                            self.hardlink_tool.last_auto_dst_name = fname.to_string();
                        }
                    }
                }
                BgUiResult::PickedHardlinkSrcFile(None) => {}
                BgUiResult::PickedHardlinkDstDir(Some(p)) => {
                    self.hardlink_tool.create_dst_dir = p.display().to_string();
                }
                BgUiResult::PickedHardlinkDstDir(None) => {}
                BgUiResult::HardlinkQueryDone { target, res } => {
                    match res {
                        Ok(rep) => {
                            let msg = if rep.is_single_file {
                                let links = rep.groups.first().map(|g| g.nlinks).unwrap_or(0);
                                crate::tf!("硬链接查询完成：{}（链接数 {}）", target, links)
                            } else {
                                crate::tf!(
                                    "硬链接扫描完成：{}，发现 {} 组硬链接",
                                    target,
                                    rep.groups.len()
                                )
                            };
                            self.hardlink_tool.last_error = None;
                            self.hardlink_tool.report = Some(rep);
                            self.set_msg(msg, false);
                        }
                        Err(e) => {
                            self.hardlink_tool.last_error = Some(e.clone());
                            self.set_msg(e, true);
                        }
                    }
                }
                BgUiResult::PickedDupFileA(Some(p)) => {
                    if !self.hardlink_tool.dup_pair_busy.load(std::sync::atomic::Ordering::SeqCst) {
                        self.hardlink_tool.dup_path_a = p.display().to_string();
                        self.hardlink_tool.dup_pair_report = None;
                        self.hardlink_tool.dup_pair_error = None;
                        self.hardlink_tool.confirm_dedupe = None;
                    }
                }
                BgUiResult::PickedDupFileA(None) => {}
                BgUiResult::PickedDupFileB(Some(p)) => {
                    if !self.hardlink_tool.dup_pair_busy.load(std::sync::atomic::Ordering::SeqCst) {
                        self.hardlink_tool.dup_path_b = p.display().to_string();
                        self.hardlink_tool.dup_pair_report = None;
                        self.hardlink_tool.dup_pair_error = None;
                        self.hardlink_tool.confirm_dedupe = None;
                    }
                }
                BgUiResult::PickedDupFileB(None) => {}
                BgUiResult::PickedDupScanDir(Some(p)) => {
                    if self.hardlink_tool.dup_dedupe_busy.load(std::sync::atomic::Ordering::SeqCst) {
                        self.set_msg(i18n::t("正在执行硬链接去重，请等待完成后再扫描"), true);
                    } else if !self.hardlink_tool.dup_scan_busy.load(std::sync::atomic::Ordering::SeqCst) {
                        let s = p.display().to_string();
                        self.hardlink_tool.dup_scan_dir = s.clone();
                        self.spawn_dup_dir_scan(ctx, vec![p], s);
                    }
                }
                BgUiResult::PickedDupScanDir(None) => {}
                BgUiResult::DupPairCompareDone(res) => match res {
                    Ok(rep) => {
                        let cur_a = script::norm_path_cmp(self.hardlink_tool.dup_path_a.trim());
                        let cur_b = script::norm_path_cmp(self.hardlink_tool.dup_path_b.trim());
                        let rep_a = script::norm_path_cmp(rep.path_a.trim());
                        let rep_b = script::norm_path_cmp(rep.path_b.trim());
                        if cur_a != rep_a || cur_b != rep_b {
                            continue;
                        }
                        let msg = match &rep.verdict {
                            crate::ui::panels::tools::PairCompareVerdict::SamePath => {
                                i18n::t("比对完成：两路径指向同一文件").to_string()
                            }
                            crate::ui::panels::tools::PairCompareVerdict::Hardlink { nlinks } => {
                                crate::tf!("比对完成：两者是硬链接（链接数 {}）", nlinks)
                            }
                            crate::ui::panels::tools::PairCompareVerdict::DifferentSize => {
                                i18n::t("比对完成：大小不同，不是相同文件").to_string()
                            }
                            crate::ui::panels::tools::PairCompareVerdict::SameContent { .. } => {
                                i18n::t("比对完成：不是硬链接，MD5 / SHA-256 完全相同（重复文件）")
                                    .to_string()
                            }
                            crate::ui::panels::tools::PairCompareVerdict::DifferentContent {
                                ..
                            } => i18n::t("比对完成：不是硬链接，MD5 / SHA-256 不一致（内容不同）")
                                .to_string(),
                        };
                        self.hardlink_tool.dup_pair_error = None;
                        self.hardlink_tool.dup_pair_report = Some(rep);
                        self.set_msg(msg, false);
                    }
                    Err(e) => {
                        self.hardlink_tool.dup_pair_report = None;
                        self.hardlink_tool.confirm_dedupe = None;
                        self.hardlink_tool.dup_pair_error = Some(e.clone());
                        self.set_msg(e, true);
                    }
                },
                BgUiResult::DupDirScanDone(res) => match res {
                    Ok(rep) => {
                        let msg = crate::tf!(
                            "目录查重完成：发现 {} 组独立重复文件，{} 组已硬链接",
                            rep.dup_groups.len(),
                            rep.hardlink_only_groups.len()
                        );
                        self.hardlink_tool.confirm_dedupe = None;
                        self.hardlink_tool.dup_scan_error = None;
                        self.hardlink_tool.dup_scan_report = Some(rep);
                        self.set_msg(msg, false);
                    }
                    Err(e) => {
                        self.hardlink_tool.confirm_dedupe = None;
                        self.hardlink_tool.dup_scan_error = Some(e.clone());
                        self.set_msg(e, true);
                    }
                },
                BgUiResult::DupDedupeDone {
                    keep_src,
                    replace_dst,
                    already_linked,
                    res,
                } => {
                    let is_ok = res.is_ok();
                    match res {
                        Ok(()) => {
                            self.set_msg(crate::tf!("已将副本转为硬链接：{}", replace_dst), false);
                        }
                        Err(e) => {
                            self.set_msg(e, true);
                        }
                    }
                    if is_ok || already_linked {
                        invalidate_file_exists_cache(&keep_src);
                        invalidate_file_exists_cache(&replace_dst);
                        crate::ui::panels::tools::invalidate_dup_digest_cache_path(&replace_dst);
                        invalidate_all_companion_caches();
                        self.hardlink_tool.confirm_dedupe = None;

                        let nkeep = script::norm_path_cmp(&keep_src);
                        let nrep = script::norm_path_cmp(&replace_dst);
                        if let Some(ref mut rep) = self.hardlink_tool.dup_scan_report {
                            rep.apply_hardlink_conversion(&keep_src, &replace_dst);
                        }

                        let a_trim = self.hardlink_tool.dup_path_a.trim().to_string();
                        let b_trim = self.hardlink_tool.dup_path_b.trim().to_string();
                        if !a_trim.is_empty() && !b_trim.is_empty() {
                            let na = script::norm_path_cmp(&a_trim);
                            let nb = script::norm_path_cmp(&b_trim);
                            let direct_pair = (na == nkeep && nb == nrep) || (na == nrep && nb == nkeep);
                            if direct_pair {
                                if let Some(ref mut pr) = self.hardlink_tool.dup_pair_report {
                                    let nl = crate::ui::panels::tools::file_identity_and_links(
                                        std::path::Path::new(&keep_src),
                                    )
                                    .map(|(_, _, n)| n)
                                    .unwrap_or(2);
                                    pr.verdict =
                                        crate::ui::panels::tools::PairCompareVerdict::Hardlink {
                                            nlinks: nl,
                                        };
                                }
                            } else if na == nrep || nb == nrep || na == nkeep || nb == nkeep {
                                self.spawn_dup_pair_compare(
                                    ctx,
                                    std::path::PathBuf::from(&a_trim),
                                    std::path::PathBuf::from(&b_trim),
                                );
                            }
                        }
                    }
                }
            }
        }

        // 轮询后台启停/切换/一键停止结果（不阻塞 UI 线程）
        let switch_res = self
            .switch_result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(res) = switch_res {
            let (msg, failed) = match res {
                BgActionResult::StartScript { tkey, stopped, msg, failed } => {
                    let key_is_dialog = |k: &str| {
                        self.scripts
                            .iter()
                            .find(|s| script::script_key(s) == k)
                            .is_none_or(|s| script::kind_group(s.kind) == 0)
                    };
                    let affects_dialog =
                        key_is_dialog(&tkey) || stopped.iter().any(|k| key_is_dialog(k));
                    for k in &stopped {
                        self.launching.remove(k);
                        self.was_running.remove(k);
                        if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == k) {
                            self.last_launch = None;
                        }
                        if let Some(mname) = k.strip_prefix("m:") {
                            self.router.clear_resident(mname);
                        }
                    }
                    if failed {
                        self.launching.remove(&tkey);
                        if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == &tkey) {
                            self.last_launch = None;
                        }
                        script::clear_port_override(&tkey);
                        script::clear_launch_mark(&tkey);
                    } else {
                        self.launching.insert(tkey.clone());
                        self.last_launch = Some((tkey, std::time::Instant::now()));
                    }
                    if affects_dialog {
                        self.router.clear_active();
                        self.reset_strata_probe_state(true);
                        *self.llama_stats_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    }
                    (msg, failed)
                }
                BgActionResult::Stop {
                    keys,
                    msg,
                    reset_tab,
                } => {
                    let affects_dialog = keys.is_empty()
                        || keys.iter().any(|k| {
                            self.scripts
                                .iter()
                                .find(|s| script::script_key(s) == *k)
                                .is_none_or(|s| script::kind_group(s.kind) == 0)
                        });
                    if keys.is_empty() {
                        self.launching.clear();
                        self.last_launch = None;
                        self.was_running.clear();
                    } else {
                        for k in &keys {
                            self.launching.remove(k);
                            self.was_running.remove(k);
                            if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == k) {
                                self.last_launch = None;
                            }
                            if let Some(mname) = k.strip_prefix("m:") {
                                self.router.clear_resident(mname);
                            }
                        }
                    }
                    if keys.is_empty() {
                        self.router.clear_all();
                    } else if affects_dialog {
                        self.router.clear_active();
                    }
                    if affects_dialog {
                        self.reset_strata_probe_state(true);
                        *self.llama_stats_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    }
                    if reset_tab {
                        self.tab = Tab::Detail;
                    }
                    (msg, false)
                }
                BgActionResult::Message {
                    target_key,
                    is_stop,
                    stopped,
                    msg,
                    failed,
                } => {
                    let key_is_dialog = |k: &str| {
                        self.scripts
                            .iter()
                            .find(|s| script::script_key(s) == k)
                            .is_none_or(|s| script::kind_group(s.kind) == 0)
                    };
                    let stopped_dialog = stopped.iter().any(|k| key_is_dialog(k));
                    for k in &stopped {
                        self.launching.remove(k);
                        self.was_running.remove(k);
                        if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == k) {
                            self.last_launch = None;
                        }
                        if let Some(mname) = k.strip_prefix("m:") {
                            self.router.clear_resident(mname);
                        }
                    }
                    let is_res = target_key
                        .as_deref()
                        .and_then(|k| k.strip_prefix("m:"))
                        .is_some_and(|n| {
                            self.config
                                .router_resident_models
                                .iter()
                                .any(|r| r.eq_ignore_ascii_case(n))
                        });
                    let matches_strata = target_key.as_deref().is_some_and(|tk| {
                        self.strata_probe_at.as_ref().is_some_and(|(k, _)| k == tk)
                            || self
                                .strata_cache
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .as_ref()
                                .is_some_and(|(k, _)| k == tk)
                    });
                    if let Some(ref tk) = target_key {
                        if is_stop {
                            self.launching.remove(tk);
                            self.was_running.remove(tk);
                            if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == tk) {
                                self.last_launch = None;
                            }
                        } else if failed {
                            self.launching.remove(tk);
                            if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == tk) {
                                self.last_launch = None;
                            }
                        } else {
                            self.last_launch = Some((tk.clone(), std::time::Instant::now()));
                        }
                    }
                    if stopped_dialog {
                        self.router.clear_active();
                    }
                    if stopped_dialog
                        || matches_strata
                        || (!is_res && target_key.is_some() && !failed)
                    {
                        self.reset_strata_probe_state(true);
                    }
                    if stopped_dialog || (!is_res && target_key.is_some() && !failed) {
                        *self.llama_stats_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    }
                    (msg, failed)
                }
            };
            script::append_ops_log(&msg);
            self.launch_log.push(msg.clone());
            if self.launch_log.len() > 200 {
                self.launch_log.drain(..50);
            }
            self.set_msg(msg, failed);
            self.spawn_proc_probe(ctx);
            self.refresh();
        }

        // 轮询引擎下载进度：仅在后台下载任务运行时每 0.5 秒读一次 engine-job.json
        if self.engine_job.running && self.engine_poll_at.elapsed().as_millis() >= 500 {
            self.engine_poll_at = std::time::Instant::now();
            let job = engine::read_job_checked(&self.engine_job);
            if job.running {
                ctx.request_repaint_after(std::time::Duration::from_millis(400));
            }
            if job.done && job.ok && !self.engine_applied && !job.new_path.is_empty() {
                if job.kind == "llama" {
                    let prev = self.config.llama_path.clone();
                    self.config.llama_path = job.new_path.clone();
                    if self.save_config() {
                        self.engine_applied = true;
                        self.llama_ver = None;
                        *self.llama_versions.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        self.sync_path_env_files();
                        self.sync_router();
                        self.set_msg(crate::tf!("llama.cpp 已更新到 {}", job.version), false);
                    } else {
                        self.config.llama_path = prev;
                        self.set_msg(
                            i18n::t("新引擎已就绪，但写入 config.json 失败，请检查文件权限后重启重试"),
                            true,
                        );
                    }
                } else if job.kind == "strata" {
                    let prev = self.config.strata_path.clone();
                    self.config.strata_path = job.new_path.clone();
                    if self.save_config() {
                        self.engine_applied = true;
                        *self.strata_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        *self.strata_engines.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        *self.strata_archs_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        *self.strata_latest.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        self.router_strata_synced = false;
                        system::set_strata_hint(&self.config.strata_path);
                        crate::ui::settings::invalidate_strata_engine_exe_cache();
                        script::invalidate_strata_config_match_cache();
                        crate::ui::invalidate_matched_strata_cfg_cache();
                        self.sync_path_env_files();
                        self.sync_router();
                        self.set_msg(crate::tf!("Strata 已就绪：{}", job.version), false);
                    } else {
                        self.config.strata_path = prev;
                        self.set_msg(
                            i18n::t("新引擎已就绪，但写入 config.json 失败，请检查文件权限后重启重试"),
                            true,
                        );
                    }
                }
                self.refresh();
            }
            if job.done && !job.ok {
                self.engine_applied = false;
                let eng_label = if job.kind == "strata" { "Strata" } else { "llama.cpp" };
                let msg = if job.detail.trim().is_empty() {
                    crate::tf!("{} 安装/更新失败", eng_label)
                } else {
                    crate::tf!("{} 安装/更新失败：{}", eng_label, job.detail.trim())
                };
                self.set_msg(msg, true);
            }
            self.engine_job = job;
        }
    }

    /// 将外部 `.bat` / `.sh` 启动脚本导入 `scripts/<kind>/` 目录（供「导入脚本」与全局拖放共用）。
    pub(super) fn import_script_file(
        &mut self,
        src: &std::path::Path,
    ) -> Result<(std::path::PathBuf, String), String> {
        let Some(orig_name) = src.file_name().and_then(|n| n.to_str()) else {
            return Err(i18n::t("没有选择文件（或读取到的路径无效）").to_string());
        };
        // 判定优先级：@kind 注释 > 内容特征（--engine strata 等）> 来源路径 > Llama 兜底
        let kind = script::read_meta(src, "@kind")
            .as_deref()
            .map(script::ScriptKind::from_str)
            .or_else(|| {
                script::read_script_text(src)
                    .and_then(|c| script::detect_kind_from_content(&c))
            })
            .or_else(|| script::detect_kind_from_path(src))
            .unwrap_or(script::ScriptKind::Llama);
        let root = script::scripts_dir();
        let dir = root.join(script::kind_dir(kind));
        let has_num_prefix = orig_name.len() >= 3
            && orig_name.as_bytes()[0].is_ascii_digit()
            && orig_name.as_bytes()[1].is_ascii_digit()
            && orig_name.as_bytes()[2] == b'-';
        let mut target_name = if has_num_prefix {
            orig_name.to_string()
        } else {
            let used: std::collections::HashSet<u32> = self
                .scripts
                .iter()
                .filter(|s| s.kind == kind)
                .filter_map(|s| s.num.parse::<u32>().ok())
                .collect();
            let next = (1u32..=99).find(|n| !used.contains(n)).unwrap_or(99);
            format!("{:02}-{}", next, orig_name)
        };
        let mut dst = dir.join(&target_name);
        let same_file = match (std::fs::canonicalize(src), std::fs::canonicalize(&dst)) {
            (Ok(a), Ok(b)) => a == b,
            _ => src == dst,
        };
        if same_file {
            return Ok((
                dst,
                i18n::t("该脚本已在脚本目录中，无需重复导入").to_string(),
            ));
        }
        if dst.exists() {
            let stem = std::path::Path::new(&target_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("script");
            let ext = std::path::Path::new(&target_name)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            for n in 2usize..=999 {
                let cand = if ext.is_empty() {
                    format!("{}-{}", stem, n)
                } else {
                    format!("{}-{}.{}", stem, n, ext)
                };
                let p = dir.join(&cand);
                if !p.exists() {
                    target_name = cand;
                    dst = p;
                    break;
                }
            }
            if dst.exists() {
                return Err(crate::tf!(
                    "导入失败：目标目录 {} 中同名脚本过多（已达 999 份上限）",
                    dir.display()
                ));
            }
        }
        let mut non_utf8_warn = false;
        let copied = std::fs::create_dir_all(&dir).and_then(|_| {
            let raw_bytes = std::fs::read(src)?;
            let stripped = raw_bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw_bytes);
            if let (Ok(text), Some(src_dir)) = (std::str::from_utf8(stripped), src.parent()) {
                let fixed = script::absolutize_imported_script_paths(text, src_dir);
                crate::config::atomic_write(&dst, fixed.as_bytes()).map(|_| fixed.len() as u64)
            } else if let Some(src_dir) = src.parent().filter(|p| p.to_string_lossy().is_ascii()) {
                // 非 UTF-8（如 GBK 含中文注释）且原目录为纯 ASCII：无损单字节映射后仍可安全绝对化相对路径
                let mapped: String = raw_bytes.iter().map(|&b| b as char).collect();
                let fixed = script::absolutize_imported_script_paths(&mapped, src_dir);
                let mut out = Vec::with_capacity(fixed.len());
                let mut tmp = [0u8; 4];
                for ch in fixed.chars() {
                    if (ch as u32) <= 0xFF {
                        out.push(ch as u8);
                    } else {
                        out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                    }
                }
                crate::config::atomic_write(&dst, &out).map(|_| out.len() as u64)
            } else {
                non_utf8_warn = true;
                std::fs::copy(src, &dst)
            }
        });
        if let Err(e) = copied {
            return Err(crate::tf!("导入失败（目标目录 {}）：{}", dir.display(), e));
        }
        #[cfg(not(target_os = "windows"))]
        let _ = std::fs::set_permissions(
            &dst,
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        );
        let ok_msg = if non_utf8_warn {
            crate::tf!(
                "已导入 {}（{}；非 UTF-8 编码且路径含非 ASCII，未自动展开相对路径，若启动找不到文件请另存 UTF-8 后重导）",
                target_name,
                dir.display()
            )
        } else {
            crate::tf!("已导入 {}（{}）", target_name, dir.display())
        };
        Ok((dst, ok_msg))
    }
}
