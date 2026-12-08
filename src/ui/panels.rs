//! 主窗口布局与帧更新（顶部栏、左侧列表、右侧详情与标签分发）。

use crate::*;

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _probe = FrameProbe(std::time::Instant::now(), "update");
        if self.applied_top != self.config.always_on_top {
            self.applied_top = self.config.always_on_top;
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                if self.applied_top {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                },
            ));
        }
        self.frame_ms = ctx.input(|i| i.stable_dt) * 1000.0;
        // 顶部消息几秒后自动消失（「llama.cpp 已更新到 …」这类提示不该常驻）
        if self.message != self.message_seen {
            self.message_seen = self.message.clone();
            self.message_since = if self.message.is_empty() {
                self.message_err = false;
                None
            } else {
                Some(std::time::Instant::now())
            };
        }
        if let Some(t) = self.message_since {
            let window = if self.message_err {
                std::time::Duration::from_secs(15)
            } else {
                std::time::Duration::from_secs(5)
            };
            if t.elapsed() > window {
                self.message.clear();
                self.message_seen.clear();
                self.message_err = false;
                self.message_since = None;
            } else {
                ctx.request_repaint_after(window.saturating_sub(t.elapsed()));
            }
        }
        if !self.fonts_warmed {
            self.fonts_warmed = true;
            let mut names: Vec<String> = self
                .scripts
                .iter()
                .map(|s| format!("{} {}", s.num, s.name))
                .collect();
            for m in self.model_store.models.iter() {
                names.push(m.name.clone());
            }
            warm_up_fonts(ctx, &names);
        }
        if !self.startup_probed {
            self.startup_probed = true;
            self.spawn_proc_probe(ctx);
            self.spawn_status_probe(ctx);
            self.spawn_scan(ctx);
            if self.config.auto_sync_model_dirs && !self.config.model_dirs.is_empty() {
                self.spawn_startup_model_sync(ctx);
            }
            if self.config.auto_check_update {
                let _ = self.spawn_app_update_check(ctx, false);
            }
            let results = self.bg_ui_results.clone();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let ips = system::lan_ips();
                if let Ok(mut g) = results.lock() {
                    g.push(BgUiResult::LanIps(ips));
                }
                ctx2.request_repaint();
            });
        }
        // 有运行/加载中的服务时保持 3 秒轮询；完全空闲时放宽到 10 秒，降低后台唤醒与 PowerShell 频次。
        // 注意必须同时计入模型库直启的模型（active_models）：它们不在 self.scripts 里，
        // 漏掉会让「只跑一个直启模型」被当成空闲，状态卡片与退出检测慢到 10 秒。
        let has_active = !self.launching.is_empty()
            || self.scripts.iter().any(|s| s.running || s.loading)
            || self.active_models > 0
            || self.switch_busy.load(std::sync::atomic::Ordering::Relaxed);
        let poll_interval = if has_active {
            std::time::Duration::from_secs(3)
        } else {
            std::time::Duration::from_secs(10)
        };

        // 后台进程/GPU 探测、scripts 扫描完成后立刻同步到界面（不触发 UI 线程同步扫盘）
        let probe_ready = self
            .probe_dirty
            .swap(false, std::sync::atomic::Ordering::SeqCst);
        let scan_ready = self
            .scan_dirty
            .swap(false, std::sync::atomic::Ordering::SeqCst);
        if probe_ready || scan_ready {
            self.refresh_from_bg(scan_ready);
        }

        // 按活跃/空闲间隔触发后台探测（由 probe_dirty 驱动 refresh，避免同步重刷）
        if self.last_refresh.elapsed() >= poll_interval {
            self.spawn_proc_probe(ctx);
            self.spawn_status_probe(ctx);
            self.spawn_scan(ctx);
            self.last_refresh = std::time::Instant::now();
        }
        // 放在重置 last_refresh 之后再安排下一次定时唤醒，避免每到轮询点多触发一帧 0ms 重绘干扰 GPU 采样
        ctx.request_repaint_after(poll_interval.saturating_sub(self.last_refresh.elapsed()));

        // 轮询 bench 结果（后台完成时会主动 request_repaint，这里仅 250ms 兜底防空转抢 GPU）
        if self.bench_running {
            self.poll_bench();
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        // 轮询模型库调优结果
        if self.tune_result_handle.is_some() {
            self.poll_tune_result();
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        // 消费后台 UI 辅助任务结果（文件选择器 / 代理测试 / 防火墙 / IP / 版本探测 / 复制 Token）
        let ui_results: Vec<BgUiResult> = self
            .bg_ui_results
            .lock()
            .ok()
            .map(|mut g| g.drain(..).collect())
            .unwrap_or_default();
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
                        match script::import_strata_json_config(
                            &src,
                            &self.scripts,
                            &self.config.strata_path,
                        ) {
                            Ok(dst) => {
                                let fname = dst
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                self.selected = Some(SelectedItem::Script(dst));
                                self.tab = Tab::Tune;
                                self.strata_meta_path = None;
                                self.strata_params_num = None;
                                self.set_msg(crate::tf!("已导入 Strata 配置：{}", fname), false);
                                self.refresh();
                            }
                            Err(e) => self.set_msg(e, true),
                        }
                    } else if let Some(orig_name) = src.file_name().and_then(|n| n.to_str()) {
                        // 判定优先级：@kind 注释 > 内容特征（--engine strata 等）> 来源路径 > Llama 兜底
                        let kind = script::read_meta(&src, "@kind")
                            .as_deref()
                            .map(script::ScriptKind::from_str)
                            .or_else(|| {
                                script::read_script_text(&src)
                                    .and_then(|c| script::detect_kind_from_content(&c))
                            })
                            .or_else(|| script::detect_kind_from_path(&src))
                            .unwrap_or(script::ScriptKind::Llama);
                        let root = script::scripts_dir();
                        let dir = root.join(script::kind_dir(kind));
                        // 确保文件名带 NN- 前缀，否则 scan_scripts 不会识别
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
                        // 防止自拷贝（Linux 下 fs::copy(p, p) 会 O_TRUNC 清空成 0 字节）
                        let same_file = match (std::fs::canonicalize(&src), std::fs::canonicalize(&dst)) {
                            (Ok(a), Ok(b)) => a == b,
                            _ => src == dst,
                        };
                        if same_file {
                            self.set_msg(i18n::t("该脚本已在脚本目录中，无需重复导入"), false);
                            self.refresh();
                        } else {
                            // 若目标目录已有同名脚本，自动追加序号避免静默覆盖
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
                            }
                            let copied = std::fs::create_dir_all(&dir).and_then(|_| {
                                let raw_bytes = std::fs::read(&src)?;
                                if let (Ok(text), Some(src_dir)) = (std::str::from_utf8(&raw_bytes), src.parent()) {
                                    let fixed = script::absolutize_imported_script_paths(text, src_dir);
                                    crate::config::atomic_write(&dst, fixed.as_bytes()).map(|_| fixed.len() as u64)
                                } else {
                                    std::fs::copy(&src, &dst)
                                }
                            });
                            if let Err(e) = copied {
                                self.set_msg(crate::tf!("导入失败（目标目录 {}）：{}", dir.display(), e), true);
                            } else {
                                #[cfg(not(target_os = "windows"))]
                                let _ = std::fs::set_permissions(
                                    &dst,
                                    std::os::unix::fs::PermissionsExt::from_mode(0o755),
                                );
                                self.set_msg(crate::tf!("已导入 {}（{}）", target_name, dir.display()), false);
                                self.refresh();
                            }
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
                    self.hub_download_dir = s.clone();
                    self.config.hub_download_dir = s;
                    let _ = self.save_config();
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
                        let pre = preselect_file.filter(|pf| list.iter().any(|f| &f.path == pf));
                        let first_model = pre.or_else(|| {
                            crate::model_hub::visible_model_files(&list)
                                .first()
                                .map(|f| f.path.clone())
                        });
                        self.hub_selected_model = first_model.unwrap_or_default();
                        self.hub_selected_vision = crate::model_hub::visible_vision_files(&list)
                            .first()
                            .map(|f| f.path.clone())
                            .unwrap_or_default();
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
                        if let Some(existing) = self
                            .model_store
                            .models
                            .iter_mut()
                            .find(|m| super::library::same_model_path(&m.path, &primary_str))
                        {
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
                                let msg = if updated_vis {
                                    crate::tf!("已更新模型 {} 并关联新下载的视觉文件", ename)
                                } else {
                                    crate::tf!("模型 {} 下载校验完成（已在模型库中）", ename)
                                };
                                self.set_msg(msg, false);
                            }
                        } else {
                            let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                            self.add_scanned_models(ctx, vec![sm], &llama_dir);
                        }
                    } else if let Some(vp) = mmproj_path {
                        let vp_str = vp.display().to_string();
                        invalidate_file_exists_cache(&vp_str);
                        let mut linked_name: Option<String> = None;
                        if let Some(vdir) = vp.parent() {
                            for m in self.model_store.models.iter_mut() {
                                let same_dir = std::path::Path::new(&m.path)
                                    .parent()
                                    .is_some_and(|p| p == vdir);
                                if same_dir && m.mmproj.trim().is_empty() {
                                    m.mmproj = vp_str.clone();
                                    linked_name = Some(m.name.clone());
                                    break;
                                }
                            }
                        }
                        if let Some(name) = linked_name {
                            if self.save_models() {
                                self.edit_key = None;
                                self.set_msg(crate::tf!("视觉文件已下载并自动关联到 {}", name), false);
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
                            i18n::t("仅支持拖入 .gguf / .strata 模型文件（或文件夹）及 Strata 配置文件 (.json)")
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
                                .any(|m| super::library::same_model_path(&m.path, &p))
                        })
                        .collect();
                    if !new_items.is_empty() {
                        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                        self.add_scanned_models(ctx, new_items, &llama_dir);
                    }
                }
                BgUiResult::RefreshedModelsMeta(items) => {
                    let mut updated = 0usize;
                    for (name, fsz, arch) in items {
                        if let Some(m) = self.model_store.models.iter_mut().find(|x| x.name == name) {
                            invalidate_gguf_meta_cache(&m.path);
                            let mut changed = false;
                            if fsz > 0 && m.file_size != fsz {
                                m.file_size = fsz;
                                changed = true;
                            }
                            if !arch.is_empty() && m.arch != arch {
                                m.arch = arch;
                                changed = true;
                            }
                            if changed {
                                updated += 1;
                            }
                        }
                    }
                    if updated > 0 {
                        if self.save_models() {
                            self.set_msg(crate::tf!("已刷新 {} 个模型的元数据", updated), false);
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
                BgUiResult::PickedModelRelocate { model_name, path: Some(new_path) } => {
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
                    if let Some(entry) = self
                        .model_store
                        .models
                        .iter_mut()
                        .find(|x| x.name == model_name)
                    {
                        invalidate_model_file_status_cache(&entry.path);
                        invalidate_model_file_status_cache(&npath);
                        entry.path = npath.clone();
                        entry.arch = arch;
                        if fsz > 0 {
                            entry.file_size = fsz;
                        }
                        let mm_missing = !entry.mmproj.trim().is_empty()
                            && !file_exists_cached(&entry.mmproj);
                        if entry.mmproj.trim().is_empty() || mm_missing {
                            if let Some(mm) = script::find_mmproj(&npath) {
                                invalidate_file_exists_cache(&entry.mmproj);
                                invalidate_file_exists_cache(&mm);
                                entry.mmproj = mm;
                                linked_mm = true;
                            }
                        }
                    }
                    if self.save_models() {
                        self.edit_key = None;
                        let msg = if linked_mm {
                            crate::tf!("已重新定位 {}（并自动关联同目录视觉文件）", model_name)
                        } else {
                            crate::tf!("已重新定位 {}：{}", model_name, npath)
                        };
                        self.set_msg(msg, false);
                    }
                }
                BgUiResult::PickedModelRelocate { path: None, .. } => {}
                BgUiResult::KilledExternalPid { pid, port } => {
                    self.confirm_kill_pid = None;
                    self.set_msg(crate::tf!("已结束占用端口 {} 的外部进程（PID {}）", port, pid), false);
                    self.spawn_proc_probe(ctx);
                }
                BgUiResult::PickedGgufForEdit { model_key, path: Some(p) } => {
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
                    let mm = p.display().to_string();
                    let mkey = format!("m:{}", model_name);
                    let prefix = format!("{}|", mkey);
                    if self
                        .edit_key
                        .as_deref()
                        .is_some_and(|k| k == mkey || k.starts_with(&prefix))
                    {
                        self.edit_mmproj = mm.clone();
                    }
                    if let Some(entry) = self
                        .model_store
                        .models
                        .iter_mut()
                        .find(|x| x.name == model_name)
                    {
                        invalidate_file_exists_cache(&entry.mmproj);
                        invalidate_file_exists_cache(&mm);
                        entry.mmproj = mm.clone();
                        if self.save_models() {
                            self.set_msg(crate::tf!("已为 {} 指定视觉文件：{}", model_name, mm), false);
                        }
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
                    let ps = p.display().to_string();
                    if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == model_name) {
                        invalidate_file_exists_cache(&entry.params.shard);
                        invalidate_file_exists_cache(&ps);
                        entry.params.shard = ps.clone();
                    }
                    let mkey = format!("m:{}", model_name);
                    if self.edit_key.as_deref() == Some(mkey.as_str()) {
                        self.m_edit.shard = ps.clone();
                    }
                    if self.save_models() {
                        self.set_msg(crate::tf!("已为 {} 设置 --shard 伴随分片", model_name), false);
                    }
                }
                BgUiResult::PickedShardForModel { path: None, .. } => {}
                BgUiResult::PickedShardForScript { script_key, path: Some(p) } => {
                    if self.tune_num.as_deref() == Some(script_key.as_str()) {
                        let tp = self.tune_params.get_or_insert_with(TuneParams::default);
                        tp.shard = p.display().to_string();
                    }
                }
                BgUiResult::PickedShardForScript { path: None, .. } => {}
                BgUiResult::PickedModelCompanion { model_name, field, path: Some(p) } => {
                    let ps = p.display().to_string();
                    if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == model_name) {
                        if field == 0 {
                            invalidate_file_exists_cache(&entry.params.ple_gguf);
                            entry.params.ple_gguf = ps.clone();
                        } else {
                            invalidate_file_exists_cache(&entry.params.ngram);
                            entry.params.ngram = ps.clone();
                        }
                        invalidate_file_exists_cache(&ps);
                    }
                    let mkey = format!("m:{}", model_name);
                    if self.edit_key.as_deref() == Some(mkey.as_str()) {
                        if field == 0 {
                            self.m_edit.ple_gguf = ps.clone();
                        } else {
                            self.m_edit.ngram = ps.clone();
                        }
                    }
                    if self.save_models() {
                        let lbl = if field == 0 { "--ple-gguf" } else { "--ngram" };
                        self.set_msg(crate::tf!("已为 {} 设置 {}", model_name, lbl), false);
                    }
                }
                BgUiResult::PickedModelCompanion { path: None, .. } => {}
                BgUiResult::PickedStrataExtraFile { cfg_path, field, path: Some(p) } => {
                    if self.strata_cfg_path.as_ref() == Some(&cfg_path) {
                        let ps = p.display().to_string();
                        match field {
                            0 => self.strata_extra_cfg.qwen4_mtp = ps,
                            1 => self.strata_extra_cfg.ple_gguf = ps,
                            2 => self.strata_extra_cfg.ngram = ps,
                            _ => self.strata_extra_cfg.dflash = ps,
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
                BgUiResult::QuickChatDone { target_key, res } => {
                    self.quick_chat_busy = false;
                    self.quick_chat_result = Some((target_key, res));
                }
                BgUiResult::PickedStrataJsonForScript { script_path, path: Some(new_json) } => {
                    if !script::is_strata_json_config(&new_json) {
                        self.set_msg(i18n::t("不是有效的 Strata 配置文件（缺少 args 参数数组）"), true);
                    } else if let Some(sc) = self.scripts.iter().find(|x| x.path == script_path).cloned() {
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
                            let clean = abs.strip_prefix(r"\\?\").unwrap_or(&abs).to_string();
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
                BgUiResult::PickedBackupImport(Some(src)) => {
                    match config::import_backup(&src) {
                        Ok(bak) => {
                            let snap_name = config::snapshot_before_import(&self.config, &self.model_store)
                                .ok()
                                .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string));
                            self.config = bak.config;
                            self.model_store = bak.models;
                            engine::set_proxy(&self.config.proxy);
                            engine::set_github_token(&self.config.github_token);
                            system::set_strata_hint(&self.config.strata_path);
                            script::set_lan_share(self.config.lan_share);
                            super::settings::invalidate_strata_engine_exe_cache();
                            i18n::set(match i18n::Lang::from_code(&self.config.lang) {
                                Some(l) => l,
                                None => i18n::detect(),
                            });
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
                            self.proxy_buf = self.config.proxy.clone();
                            self.proxy_synced = self.config.proxy.clone();
                            self.lan_port_chat_buf = self.config.lan_port_chat.clone();
                            self.lan_port_draw_buf = self.config.lan_port_draw.clone();
                            self.llama_ver = None;
                            self.sd_ver = None;
                            self.comfy_ver = None;
                            self.edit_key = None;
                            let ok1 = self.save_config();
                            let ok2 = self.save_models();
                            self.sync_path_env_files();
                            self.refresh();
                            if ok1 && ok2 {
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
                            self.config.llama_path = script::resolve_llama_dir(&raw);
                            self.llama_ver = None;
                            match self.config.save() {
                                Ok(_) => {
                                    self.sync_path_env_files();
                                    let msg = if slot == 5 {
                                        i18n::t("llama.cpp 路径已保存")
                                    } else {
                                        i18n::t("路径已保存")
                                    };
                                    self.set_msg(msg, false);
                                }
                                Err(e) => {
                                    self.set_msg(crate::tf!("保存配置失败：{}", e), true);
                                }
                            }
                        }
                        1 => {
                            self.config.sd_path = script::resolve_sd_dir(&raw);
                            self.sd_ver = None;
                            match self.config.save() {
                                Ok(_) => {
                                    self.sync_path_env_files();
                                    self.set_msg(i18n::t("路径已保存"), false);
                                }
                                Err(e) => {
                                    self.set_msg(crate::tf!("保存配置失败：{}", e), true);
                                }
                            }
                        }
                        2 => {
                            self.config.comfy_path = raw;
                            self.comfy_ver = None;
                            if let Err(e) = self.config.save() {
                                self.set_msg(crate::tf!("保存配置失败：{}", e), true);
                            } else {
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
                            }
                        }
                        3 => {
                            self.config.output_path = raw.clone();
                            self.output_path_buf = raw.clone();
                            self.output_path_synced = raw;
                            match self.config.save() {
                                Ok(_) => {
                                    let now = script::resolve_output_dir(
                                        &self.config.comfy_path,
                                        &self.config.output_path,
                                    );
                                    self.set_msg(crate::tf!("出图目录已保存：{}", now), false);
                                }
                                Err(e) => {
                                    self.set_msg(crate::tf!("保存失败：{}", e), true);
                                }
                            }
                        }
                        _ => {
                            self.config.strata_path = raw;
                            if let Ok(mut g) = self.strata_slot.lock() {
                                *g = None;
                            }
                            if let Ok(mut g) = self.strata_engines.lock() {
                                *g = None;
                            }
                            if let Ok(mut g) = self.strata_archs_cache.lock() {
                                *g = None;
                            }
                            system::set_strata_hint(&self.config.strata_path);
                            super::settings::invalidate_strata_engine_exe_cache();
                            match self.config.save() {
                                Ok(_) => {
                                    self.sync_path_env_files();
                                    self.set_msg(i18n::t("Strata 路径已保存"), false);
                                }
                                Err(e) => {
                                    self.set_msg(crate::tf!("保存配置失败：{}", e), true);
                                }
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
                BgUiResult::UpdateDownload { version, temp, error } => {
                    self.update_busy.store(false, std::sync::atomic::Ordering::SeqCst);
                    match (temp, error) {
                        (Some(tmp), None) => {
                            self.update_ready = Some((tmp, version));
                            self.update_error = None;
                        }
                        (_, Some(e)) => {
                            self.update_ready = None;
                            self.update_error = Some(e);
                        }
                        (None, None) => {}
                    }
                }
            }
        }

        // 轮询后台启停/切换/一键停止结果（不阻塞 UI 线程）
        if let Some(res) = self.switch_result.lock().ok().and_then(|mut g| g.take()) {
            let (msg, failed) = match res {
                BgActionResult::StartScript { tkey, stopped, msg, failed } => {
                    for k in &stopped {
                        self.launching.remove(k);
                        if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == k) {
                            self.last_launch = None;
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
                    (msg, failed)
                }
                BgActionResult::Stop {
                    keys,
                    msg,
                    reset_tab,
                } => {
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
                        }
                    }
                    if reset_tab {
                        self.tab = Tab::Detail;
                    }
                    (msg, false)
                }
                BgActionResult::Message { stopped, msg, failed } => {
                    for k in &stopped {
                        self.launching.remove(k);
                        self.was_running.remove(k);
                        if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == k) {
                            self.last_launch = None;
                        }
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
                self.engine_applied = true;
                if job.kind == "llama" {
                    self.config.llama_path = job.new_path.clone();
                    self.set_msg(crate::tf!("llama.cpp 已更新到 {}", job.version), false);
                } else if job.kind == "strata" {
                    self.config.strata_path = job.new_path.clone();
                    if let Ok(mut g) = self.strata_slot.lock() {
                        *g = None;
                    }
                    if let Ok(mut g) = self.strata_engines.lock() {
                        *g = None;
                    }
                    if let Ok(mut g) = self.strata_archs_cache.lock() {
                        *g = None;
                    }
                    system::set_strata_hint(&self.config.strata_path);
                    super::settings::invalidate_strata_engine_exe_cache();
                    self.set_msg(crate::tf!("Strata 已就绪：{}", job.version), false);
                }
                let _ = self.save_config();
                self.sync_path_env_files();
                self.refresh();
            }
            if job.done && !job.ok {
                self.engine_applied = false;
            }
            self.engine_job = job;
        }

        let th = theme::Theme::from_ctx(ctx);
        egui::TopBottomPanel::top("top")
            .frame(
                egui::Frame::none()
                    .fill(th.surface)
                    .inner_margin(egui::Margin::symmetric(16.0, 9.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(3.0);
                    ui.add(
                        egui::Image::new((self.saya_logo.id(), egui::vec2(32.0, 32.0)))
                            .rounding(egui::Rounding::same(8.0)),
                    );
                    ui.add_space(7.0);
                    ui.label(egui::RichText::new(i18n::t("模型启动器")).size(17.0).strong());
                    ui.add_space(12.0);
                    let mem_chip = if cfg!(target_os = "macos") {
                        crate::tf!("内存 {}", self.status.vram)
                    } else {
                        crate::tf!("显存 {}", self.status.vram)
                    };
                    theme::chip(ui, &mem_chip, th.text_weak);
                    theme::chip(ui, &self.status.temp, th.text_weak);
                    let gpu_chip = theme::chip(ui, &format!("GPU {}", self.status.util), th.text_weak);
                    if cfg!(target_os = "windows") {
                        gpu_chip.on_hover_text(i18n::t(
                            "GPU 利用率（NVIDIA 低功耗 P8 空闲时按频率折算；非 N 卡自动回落 AMD/Intel 性能计数器）",
                        ));
                    }
                    if let Some((_, ver)) = self.update_ready.clone() {
                        ui.add_space(6.0);
                        let btn = egui::Button::new(
                            egui::RichText::new(crate::tf!("⬆ 重启更新 v{}", ver))
                                .size(11.5)
                                .color(egui::Color32::from_rgb(80, 200, 120))
                                .strong(),
                        )
                        .rounding(egui::Rounding::same(12.0));
                        if ui
                            .add(btn)
                            .on_hover_text(i18n::t("新版本已下载，点击前往「设置 → 关于」重启安装"))
                            .clicked()
                        {
                            self.tab = Tab::Settings;
                            self.settings_section = 3;
                        }
                    } else if let Some(upd) = self.app_update.clone() {
                        ui.add_space(6.0);
                        let btn = egui::Button::new(
                            egui::RichText::new(crate::tf!("⬆ 新版本 v{}", upd.latest))
                                .size(11.5)
                                .color(egui::Color32::from_rgb(240, 185, 70))
                                .strong(),
                        )
                        .rounding(egui::Rounding::same(12.0));
                        if ui
                            .add(btn)
                            .on_hover_text(i18n::t("点击前往 GitHub Releases 下载新版本"))
                            .clicked()
                        {
                            if upd.asset_url.is_some() {
                                self.tab = Tab::Settings;
                                self.settings_section = 3;
                            } else {
                                open_in_browser(&upd.url);
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !self.message.is_empty() {
                            ui.label(
                                egui::RichText::new(&self.message)
                                    .size(12.0)
                                    .color(if self.message_err { theme::ERR } else { theme::OK }),
                            );
                        }
                    });
                });
            });

        let screen_w = ctx.screen_rect().width();
        let side_max = if screen_w > 500.0 {
            (screen_w - 420.0).clamp(280.0, 560.0)
        } else {
            520.0
        };
        egui::SidePanel::left("list")
            .resizable(true)
            .default_width(320.0)
            .min_width(240.0)
            .max_width(side_max)
            .frame(
                egui::Frame::none()
                    .fill(th.bg)
                    .inner_margin(egui::Margin::symmetric(10.0, 8.0)),
            )
            .show(ctx, |ui| {
                // 设置入口固定在左下角：设置页越堆越多，占顶部 tab 会越来越挤
                egui::TopBottomPanel::bottom("side_settings")
                    .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 6.0)))
                    .show_inside(ui, |ui| {
                        let mut btn = egui::Button::new(
                            egui::RichText::new(i18n::t("设置")).size(13.0),
                        );
                        if self.tab == Tab::Settings {
                            btn = btn.fill(th.accent_soft);
                        }
                        if ui
                            .add_sized([ui.available_width(), 30.0], btn)
                            .on_hover_text(i18n::t("语言、主题、路径、局域网共享都在这里"))
                            .clicked()
                        {
                            self.tab = if self.tab == Tab::Settings {
                                Tab::Detail
                            } else {
                                Tab::Settings
                            };
                        }
                    });
                ui.add_space(4.0);
                // 分组过滤按钮
                let prev_filter = self.filter;
                ui.horizontal_wrapped(|ui| {
                    filter_button(ui, i18n::t("全部"), Filter::All, &mut self.filter);
                    filter_button(ui, "llama", Filter::Kind(ScriptKind::Llama), &mut self.filter);
                    filter_button(ui, "strata", Filter::Kind(ScriptKind::Strata), &mut self.filter);
                    // 路径没指定、列表里也没这种条目时，标签就不占地方
                    let has_comfy = !self.config.comfy_path.is_empty()
                        || self.scripts.iter().any(|s| s.kind == ScriptKind::Sd);
                    if has_comfy {
                        filter_button(ui, "ComfyUI", Filter::Kind(ScriptKind::Sd), &mut self.filter);
                    }
                    let has_sd = !self.config.sd_path.is_empty()
                        || self.scripts.iter().any(|s| s.kind == ScriptKind::Diffusers);
                    if has_sd {
                        filter_button(ui, "SD", Filter::Kind(ScriptKind::Diffusers), &mut self.filter);
                    }
                });
                if self.filter != prev_filter {
                    self.editing = None;
                    self.edit_focus = false;
                }
                ui.separator();

                // 侧边栏快速搜索框（Cmd/Ctrl+F 聚焦，Esc 清空）+「仅看运行中」过滤开关
                // 注意：使用固定总宽的 right_to_left 容器，避免 desired_width(available - 常量) 触发 SidePanel 逐帧正反馈撑大。
                if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
                    self.sidebar_search_focus = true;
                }
                let row_w = ui.available_width().max(180.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(row_w, 28.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if theme::pill(ui, i18n::t("仅看运行中"), self.sidebar_running_only)
                            .on_hover_text(i18n::t("只显示当前运行中或加载中的模型与脚本"))
                            .clicked()
                        {
                            self.sidebar_running_only = !self.sidebar_running_only;
                        }
                        if !self.sidebar_search.is_empty()
                            && ui
                                .small_button("×")
                                .on_hover_text(i18n::t("清空搜索"))
                                .clicked()
                        {
                            self.sidebar_search.clear();
                        }
                        let text_w = ui.available_width().max(60.0);
                        let resp = ui.add_sized(
                            [text_w, 24.0],
                            egui::TextEdit::singleline(&mut self.sidebar_search)
                                .hint_text(i18n::t("搜索名称 / 编号 / 端口… (Ctrl+F)")),
                        );
                        if self.sidebar_search_focus {
                            resp.request_focus();
                            self.sidebar_search_focus = false;
                        }
                        if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            self.sidebar_search.clear();
                        }
                    },
                );
                ui.add_space(3.0);
                // 自定义标签筛选行（仅当模型库中存在自定义标签时展示）
                let mut sidebar_custom_tags: Vec<(String, usize)> = Vec::new();
                for m in &self.model_store.models {
                    for tag in &m.tags {
                        if let Some(entry) = sidebar_custom_tags
                            .iter_mut()
                            .find(|(k, _)| k.eq_ignore_ascii_case(tag))
                        {
                            entry.1 += 1;
                        } else {
                            sidebar_custom_tags.push((tag.clone(), 1));
                        }
                    }
                }
                sidebar_custom_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                if !self.sidebar_tag_filter.is_empty()
                    && !sidebar_custom_tags
                        .iter()
                        .any(|(k, _)| k.eq_ignore_ascii_case(&self.sidebar_tag_filter))
                {
                    self.sidebar_tag_filter.clear();
                }
                if !sidebar_custom_tags.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("标签")).weak().size(11.0));
                        for (tag, cnt) in &sidebar_custom_tags {
                            let active = self.sidebar_tag_filter.eq_ignore_ascii_case(tag);
                            let lbl = format!("#{} ({})", tag, cnt);
                            if theme::pill(ui, &lbl, active).clicked() {
                                if active {
                                    self.sidebar_tag_filter.clear();
                                } else {
                                    self.sidebar_tag_filter = tag.clone();
                                }
                            }
                        }
                    });
                    ui.add_space(3.0);
                }
                let search_q = self.sidebar_search.trim().to_ascii_lowercase();
                let tag_filter_active = !self.sidebar_tag_filter.is_empty();

                // 导入/删除按钮（右键菜单与顶部「删除选中」共用 delete_target）
                let mut delete_target: Option<SelectedItem> = None;
                let mut reveal_target: Option<std::path::PathBuf> = None;
                let mut open_editor_target: Option<std::path::PathBuf> = None;
                let mut copy_url_target: Option<String> = None;
                let mut copy_cmd_script: Option<std::path::PathBuf> = None;
                let mut copy_cmd_model: Option<String> = None;
                let mut ctx_export_model: Option<String> = None;
                let mut ctx_start_script: Option<std::path::PathBuf> = None;
                let mut ctx_stop_script: Option<std::path::PathBuf> = None;
                let mut ctx_start_model: Option<String> = None;
                let mut ctx_stop_model: Option<String> = None;
                let mut ctx_pin_model: Option<String> = None;
                let mut ctx_toggle_tag_model: Option<(String, String)> = None;
                let mut ctx_relocate_model: Option<String> = None;
                let mut ctx_tune_model: Option<String> = None;
                let mut ctx_log_model: Option<String> = None;
                let mut do_import_model = false;
                let mut do_import = false;
                let side_action_busy = self.switch_busy.load(std::sync::atomic::Ordering::SeqCst);
                let side_picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                let side_llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !side_picking,
                            egui::Button::new(egui::RichText::new(i18n::t("导入模型")).size(12.0)),
                        )
                        .on_hover_text(i18n::t("直接导入 .gguf / .strata 模型文件（自动分类并关联同目录视觉文件）"))
                        .clicked()
                    {
                        do_import_model = true;
                    }
                    if ui
                        .add_enabled(
                            !side_picking,
                            egui::Button::new(egui::RichText::new(i18n::t("导入脚本")).size(12.0)),
                        )
                        .on_hover_text(i18n::t("支持导入 .bat / .sh 脚本或 Strata 运行配置 (.json)"))
                        .clicked()
                    {
                        do_import = true;
                    }
                    if ui
                        .add_enabled(
                            self.selected.is_some(),
                            egui::Button::new(egui::RichText::new(i18n::t("删除选中")).size(12.0)),
                        )
                        .clicked()
                    {
                        delete_target = self.selected.clone();
                    }
                });

                if do_import_model {
                    self.spawn_picker(ctx, || BgUiResult::PickedGgufForAdd(pick_gguf_file()));
                }
                if do_import {
                    // 选脚本文件放后台线程（Windows 是 .bat，Linux 是 .sh），弹窗期间窗口保持响应
                    self.spawn_picker(ctx, || BgUiResult::PickedScript(pick_sh_file()));
                }

                egui::ScrollArea::vertical()
                    .id_salt("sidebar_list_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                    let mut to_select: Option<SelectedItem> = None;
                    let mut commit_edit: Option<SelectedItem> = None;

                    // 第一段：脚本条目
                    // 选了「全部」时用引擎分组标题代替大标题，避免「脚本 / llama」两级跳。
                    // 用 refresh() 预先算好的轻量快照：不再每帧深拷贝 self.scripts
                    // （那会连每条脚本的 model_files 完整路径一起复制）。
                    let all_scripts: Vec<script::ScriptView> = self.scripts_view.clone();
                    let broken_scripts: Vec<String> = all_scripts
                        .iter()
                        .filter(|s| !s.running && !s.loading)
                        .filter_map(|s| {
                            script_health_cached(ctx, &s.path, s.kind)
                                .map(|r| format!("{} — {}", s.name, r))
                        })
                        .collect();
                    if broken_scripts.is_empty() {
                        self.sidebar_broken_only = false;
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            let lbl = crate::tf!("⚠ 失效脚本 ({})", broken_scripts.len());
                            let tip = format!(
                                "{}\n\n{}",
                                i18n::t("点击切换仅看失效脚本"),
                                broken_scripts.join("\n")
                            );
                            if theme::pill(ui, &lbl, self.sidebar_broken_only)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                self.sidebar_broken_only = !self.sidebar_broken_only;
                            }
                        });
                        ui.add_space(2.0);
                    }
                    // 按引擎分组（对应 scripts/ 下的 llama、strata、comfyui、sd 子目录）。
                    // 选了具体标签时就只剩一组，不再重复画分组标题。
                    let grouped = matches!(self.filter, Filter::All);
                    let kind_order = [
                        script::ScriptKind::Llama,
                        script::ScriptKind::Strata,
                        script::ScriptKind::Sd,
                        script::ScriptKind::Diffusers,
                    ];
                    let groups: Vec<Option<script::ScriptKind>> = if grouped {
                        kind_order.iter().map(|k| Some(*k)).collect()
                    } else {
                        vec![None]
                    };
                    let mut shown_any = false;
                    for kind_opt in groups {
                        if tag_filter_active {
                            break;
                        }
                        let rows: Vec<&script::ScriptView> = all_scripts
                            .iter()
                            .filter(|s| kind_opt.map(|k| s.kind == k).unwrap_or(true))
                            .filter(|s| match self.filter {
                                Filter::Kind(k) => s.kind == k,
                                _ => true,
                            })
                            .filter(|s| !self.sidebar_running_only || s.running || s.loading)
                            .filter(|s| {
                                !self.sidebar_broken_only
                                    || (!s.running
                                        && !s.loading
                                        && script_health_cached(ctx, &s.path, s.kind).is_some())
                            })
                            .filter(|s| {
                                search_q.is_empty()
                                    || s.name.to_ascii_lowercase().contains(&search_q)
                                    || s.num.to_ascii_lowercase().contains(&search_q)
                                    || s.port.to_ascii_lowercase().contains(&search_q)
                                    || s.kind.label().to_ascii_lowercase().contains(&search_q)
                            })
                            .collect();
                        if rows.is_empty() {
                            continue;
                        }
                        shown_any = true;
                        if grouped {
                            if let Some(k) = kind_opt {
                                theme::section(ui, k.label());
                            }
                        }
                        for s in rows {
                            let item = SelectedItem::Script(s.path.clone());
                            // 正在原地改名：用输入框顶掉这一行
                            if self.editing.as_ref() == Some(&item) {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut self.editing_buf)
                                        .desired_width(ui.available_width() - 12.0),
                                );
                                if self.edit_focus {
                                    resp.request_focus();
                                    self.edit_focus = false;
                                    continue;
                                }
                                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    self.editing = None;
                                } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) || resp.lost_focus() {
                                    commit_edit = Some(item.clone());
                                }
                                continue;
                            }
                            let is_sel = matches!(&self.selected, Some(SelectedItem::Script(p)) if p == &s.path);
                            let broken_reason = if !s.running && !s.loading {
                                script_health_cached(ctx, &s.path, s.kind)
                            } else {
                                None
                            };
                            let color = if s.running {
                                egui::Color32::from_rgb(70, 200, 120)
                            } else if s.loading {
                                egui::Color32::from_rgb(230, 180, 60)
                            } else if broken_reason.is_some() {
                                theme::ERR
                            } else {
                                egui::Color32::from_rgb(150, 150, 150)
                            };
                            let no = format!("{}{}", script::no_prefix(s.kind), s.num);
                            let port_lbl = if broken_reason.is_some() {
                                format!("⚠ :{}", s.port)
                            } else {
                                format!(":{}", s.port)
                            };
                            let mut resp = theme::list_row(
                                ui,
                                &no,
                                &s.name,
                                &port_lbl,
                                color,
                                is_sel,
                                s.running,
                            );
                            if let Some(ref reason) = broken_reason {
                                resp = resp.on_hover_text(reason);
                            }
                            if resp.clicked() {
                                to_select = Some(SelectedItem::Script(s.path.clone()));
                                let now = std::time::Instant::now();
                                let dbl = matches!(
                                    &self.last_click,
                                    Some((prev, t)) if prev == &item
                                        && now.duration_since(*t) < std::time::Duration::from_millis(500)
                                );
                                if dbl {
                                    self.editing = Some(item.clone());
                                    self.editing_buf = s.name.clone();
                                    self.edit_focus = true;
                                    self.last_click = None;
                                } else {
                                    self.last_click = Some((item.clone(), now));
                                }
                            }
                            resp.context_menu(|ui| {
                                let active = s.running || s.loading;
                                if active {
                                    if ui
                                        .add_enabled(!side_action_busy, egui::Button::new(i18n::t("停止")))
                                        .clicked()
                                    {
                                        ctx_stop_script = Some(s.path.clone());
                                        ui.close_menu();
                                    }
                                } else if ui
                                    .add_enabled(!side_action_busy, egui::Button::new(i18n::t("▶ 启动")))
                                    .clicked()
                                {
                                    ctx_start_script = Some(s.path.clone());
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button(i18n::t("打开所在位置")).clicked() {
                                    reveal_target = Some(s.path.clone());
                                    ui.close_menu();
                                }
                                if ui.button(i18n::t("用默认编辑器打开")).clicked() {
                                    open_editor_target = Some(s.path.clone());
                                    ui.close_menu();
                                }
                                if ui.button(i18n::t("改名")).clicked() {
                                    self.editing = Some(item.clone());
                                    self.editing_buf = s.name.clone();
                                    self.edit_focus = true;
                                    ui.close_menu();
                                }
                                let api_suffix = if s.kind == ScriptKind::Sd { "/" } else { "/v1" };
                                let api_url = format!("http://127.0.0.1:{}{}", s.port, api_suffix);
                                if ui.button(i18n::t("复制接口地址")).clicked() {
                                    copy_url_target = Some(api_url);
                                    ui.close_menu();
                                }
                                if ui.button(i18n::t("复制启动命令")).clicked() {
                                    copy_cmd_script = Some(s.path.clone());
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui
                                    .add_enabled(
                                        !active,
                                        egui::Button::new(
                                            egui::RichText::new(i18n::t("删除")).color(if active {
                                                th.text_weak
                                            } else {
                                                theme::ERR
                                            }),
                                        ),
                                    )
                                    .clicked()
                                {
                                    delete_target = Some(SelectedItem::Script(s.path.clone()));
                                    ui.close_menu();
                                }
                            });
                        }
                    }

                    // 第二段：模型库模型（按解析出的实际引擎匹配「全部」「llama」「strata」筛选，支持自定义标签筛选，收藏置顶排前并透出微标）
                    if !self.model_store.models.is_empty() && !self.sidebar_broken_only {
                        let mut models: Vec<(LlamaModel, super::library::ModelTags)> = self
                            .model_store
                            .models
                            .iter()
                            .filter(|m| match self.filter {
                                Filter::All => true,
                                Filter::Kind(ScriptKind::Llama) => script::resolve_engine(m) != "strata",
                                Filter::Kind(ScriptKind::Strata) => script::resolve_engine(m) == "strata",
                                _ => false,
                            })
                            .filter(|m| {
                                !tag_filter_active
                                    || m.tags
                                        .iter()
                                        .any(|t| t.eq_ignore_ascii_case(&self.sidebar_tag_filter))
                            })
                            .filter(|m| {
                                if !self.sidebar_running_only {
                                    return true;
                                }
                                let (r, l, _) = self.model_state(m);
                                r || l
                            })
                            .filter_map(|m| {
                                let tags = super::library::classify_model(m);
                                let hit = search_q.is_empty()
                                    || m.name.to_ascii_lowercase().contains(&search_q)
                                    || m.port.to_ascii_lowercase().contains(&search_q)
                                    || m.note.to_ascii_lowercase().contains(&search_q)
                                    || m.tags.iter().any(|t| t.to_ascii_lowercase().contains(&search_q))
                                    || tags.family.to_ascii_lowercase().contains(&search_q)
                                    || tags.quant.to_ascii_lowercase().contains(&search_q)
                                    || tags.size_tag.to_ascii_lowercase().contains(&search_q)
                                    || tags.engine.to_ascii_lowercase().contains(&search_q)
                                    || tags.category.label().to_ascii_lowercase().contains(&search_q);
                                if hit {
                                    Some((m.clone(), tags))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        models.sort_by_key(|a| std::cmp::Reverse(a.0.pinned));
                        if !models.is_empty() {
                            shown_any = true;
                            ui.add_space(6.0);
                            theme::section(ui, i18n::t("模型库"));
                            let tune_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst);
                            for (m, tags) in models.iter() {
                                let item = SelectedItem::Model(m.name.clone());
                                if self.editing.as_ref() == Some(&item) {
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut self.editing_buf)
                                            .desired_width(ui.available_width() - 12.0),
                                    );
                                    if self.edit_focus {
                                        resp.request_focus();
                                        self.edit_focus = false;
                                        continue;
                                    }
                                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                        self.editing = None;
                                    } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) || resp.lost_focus() {
                                        commit_edit = Some(item.clone());
                                    }
                                    continue;
                                }
                                let is_sel = matches!(&self.selected, Some(SelectedItem::Model(n)) if n == &m.name);
                                // 读取 refresh_state() 预计算的模型运行态与生效端口
                                let (running, loading, mport_owned) = self.model_state(m);
                                let mport = &mport_owned;
                                let file_exists = model_file_status_cached(ui.ctx(), &m.path)
                                    .map(|(e, _)| e)
                                    .unwrap_or(true);
                                let dot_color = if running {
                                    egui::Color32::from_rgb(150, 240, 190)
                                } else if loading {
                                    egui::Color32::from_rgb(230, 180, 60)
                                } else if !file_exists {
                                    theme::ERR
                                } else {
                                    egui::Color32::from_rgb(200, 180, 255)
                                };
                                let (badge, badge_color) = if !file_exists {
                                    (i18n::t("缺失").to_string(), theme::ERR)
                                } else {
                                    tags.sidebar_badge()
                                };
                                let resp = theme::model_list_row(
                                    ui,
                                    &m.name,
                                    &badge,
                                    badge_color,
                                    &format!(":{}", mport),
                                    dot_color,
                                    is_sel,
                                    running,
                                    m.pinned,
                                    !file_exists,
                                );
                                if resp.clicked() {
                                    to_select = Some(SelectedItem::Model(m.name.clone()));
                                    let now = std::time::Instant::now();
                                    let dbl = matches!(
                                        &self.last_click,
                                        Some((prev, t)) if prev == &item
                                            && now.duration_since(*t) < std::time::Duration::from_millis(500)
                                    );
                                    if dbl {
                                        self.editing = Some(item.clone());
                                        self.editing_buf = m.name.clone();
                                        self.edit_focus = true;
                                        self.last_click = None;
                                    } else {
                                        self.last_click = Some((item.clone(), now));
                                    }
                                }
                                let is_strata_m = script::resolve_engine(m) == "strata";
                                let can_start_m = file_exists && (is_strata_m || !side_llama_dir.is_empty());
                                resp.context_menu(|ui| {
                                    let active = running || loading;
                                    if active {
                                        if ui
                                            .add_enabled(!side_action_busy, egui::Button::new(i18n::t("停止")))
                                            .clicked()
                                        {
                                            ctx_stop_model = Some(m.name.clone());
                                            ui.close_menu();
                                        }
                                    } else if ui
                                        .add_enabled(
                                            can_start_m && !side_action_busy,
                                            egui::Button::new(i18n::t("▶ 启动")),
                                        )
                                        .clicked()
                                    {
                                        ctx_start_model = Some(m.name.clone());
                                        ui.close_menu();
                                    }
                                    let pin_lbl = if m.pinned {
                                        i18n::t("取消收藏")
                                    } else {
                                        i18n::t("置顶收藏")
                                    };
                                    if ui.button(pin_lbl).clicked() {
                                        ctx_pin_model = Some(m.name.clone());
                                        ui.close_menu();
                                    }
                                    if !sidebar_custom_tags.is_empty() {
                                        ui.menu_button(i18n::t("标签"), |ui| {
                                            for (tag, _) in &sidebar_custom_tags {
                                                let has = m.tags.iter().any(|t| t.eq_ignore_ascii_case(tag));
                                                if ui.selectable_label(has, format!("#{}", tag)).clicked() {
                                                    ctx_toggle_tag_model = Some((m.name.clone(), tag.clone()));
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                    }
                                    if !file_exists
                                        && ui
                                            .add_enabled(!side_picking && !active, egui::Button::new(i18n::t("重新定位")))
                                            .clicked()
                                    {
                                        ctx_relocate_model = Some(m.name.clone());
                                        ui.close_menu();
                                    }
                                    if ui.button(i18n::t("查看日志")).clicked() {
                                        ctx_log_model = Some(m.name.clone());
                                        ui.close_menu();
                                    }
                                    if file_exists
                                        && !is_strata_m
                                        && !side_llama_dir.is_empty()
                                        && ui
                                            .add_enabled(!active && !tune_busy, egui::Button::new(i18n::t("自动调优")))
                                            .clicked()
                                    {
                                        ctx_tune_model = Some(m.name.clone());
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button(i18n::t("打开所在位置")).clicked() {
                                        reveal_target = Some(std::path::PathBuf::from(&m.path));
                                        ui.close_menu();
                                    }
                                    if ui.button(i18n::t("改名")).clicked() {
                                        self.editing = Some(item.clone());
                                        self.editing_buf = m.name.clone();
                                        self.edit_focus = true;
                                        ui.close_menu();
                                    }
                                    let api_url = format!("http://127.0.0.1:{}/v1", mport);
                                    if ui.button(i18n::t("复制接口地址")).clicked() {
                                        copy_url_target = Some(api_url);
                                        ui.close_menu();
                                    }
                                    if ui.button(i18n::t("复制启动命令")).clicked() {
                                        copy_cmd_model = Some(m.name.clone());
                                        ui.close_menu();
                                    }
                                    if ui.button(i18n::t("导出为脚本")).clicked() {
                                        ctx_export_model = Some(m.name.clone());
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    let locked = active || tune_busy;
                                    if ui
                                        .add_enabled(
                                            !locked,
                                            egui::Button::new(
                                                egui::RichText::new(i18n::t("删除")).color(if locked {
                                                    th.text_weak
                                                } else {
                                                    theme::ERR
                                                }),
                                            ),
                                        )
                                        .clicked()
                                    {
                                        delete_target = Some(SelectedItem::Model(m.name.clone()));
                                        ui.close_menu();
                                    }
                                });
                            }
                        }
                    }

                    if (!search_q.is_empty() || self.sidebar_running_only || tag_filter_active) && !shown_any {
                        ui.add_space(14.0);
                        let empty_tip = if tag_filter_active && search_q.is_empty() && !self.sidebar_running_only {
                            i18n::t("当前标签筛选下没有匹配的模型")
                        } else if self.sidebar_running_only && search_q.is_empty() && !tag_filter_active {
                            i18n::t("当前没有正在运行的模型或脚本")
                        } else {
                            i18n::t("没有匹配的脚本或模型")
                        };
                        ui.label(
                            egui::RichText::new(empty_tip)
                                .size(12.0)
                                .color(th.text_weak),
                        );
                        if tag_filter_active {
                            ui.add_space(4.0);
                            if ui.small_button(i18n::t("清除标签筛选")).clicked() {
                                self.sidebar_tag_filter.clear();
                            }
                        }
                    }

                    if let Some(p) = reveal_target {
                        match script::reveal_file(&p) {
                            Ok(m) => self.set_msg(m, false),
                            Err(e) => self.set_msg(e, true),
                        }
                    }
                    if let Some(p) = open_editor_target {
                        match script::open_with_default_app(&p) {
                            Ok(m) => self.set_msg(m, false),
                            Err(e) => self.set_msg(e, true),
                        }
                    }
                    if let Some(url) = copy_url_target {
                        ctx.copy_text(url.clone());
                        self.set_msg(crate::tf!("已复制 {}", url), false);
                    }
                    if let Some(sp) = copy_cmd_script {
                        if let Some(sc) = self.scripts.iter().find(|x| x.path == sp) {
                            let cmd = script::format_script_launch_command(sc);
                            ctx.copy_text(cmd);
                            self.set_msg(i18n::t("已复制完整启动命令"), false);
                        }
                    }
                    if let Some(mname) = copy_cmd_model {
                        if let Some(m) = self.model_store.models.iter().find(|x| x.name == mname) {
                            let strata_bin = self
                                .strata_slot
                                .lock()
                                .ok()
                                .and_then(|g| g.as_ref().map(|i| i.bin.clone()))
                                .unwrap_or_default();
                            let lan_port = self.lan_port_for(ScriptKind::Llama);
                            let cmd = script::format_model_launch_command(
                                &side_llama_dir,
                                &strata_bin,
                                m,
                                lan_port.as_deref(),
                            );
                            ctx.copy_text(cmd);
                            self.set_msg(i18n::t("已复制完整启动命令"), false);
                        }
                    }
                    if let Some(mname) = ctx_export_model {
                        if let Some(m) = self.model_store.models.iter().find(|x| x.name == mname).cloned() {
                            self.export_model_script_action(&m);
                        }
                    }
                    if let Some(sp) = ctx_start_script {
                        if let Some(s) = self.scripts.iter().find(|x| x.path == sp).cloned() {
                            if let Some(reason) = check_script_health(&s.path, s.kind) {
                                invalidate_script_health_cache(&s.path);
                                self.set_msg(crate::tf!("启动失败：{}", reason), true);
                            } else if !self.switch_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                                let tkey = script::script_key(&s);
                                let all_scripts = self.scripts.clone();
                                let paths2 = script::LaunchPaths {
                                    llama: side_llama_dir.clone(),
                                    sd: self.config.sd_path.clone(),
                                    comfy: self.config.comfy_path.clone(),
                                    strata: self.config.strata_path.clone(),
                                    comfy_pure: self.config.comfy_pure,
                                    open_browser: self.config.open_browser,
                                };
                                let lan_port = self.lan_port_for(s.kind);
                                let busy = self.switch_busy.clone();
                                let slot = self.switch_result.clone();
                                let ctx2 = ctx.clone();
                                self.set_msg(crate::tf!("正在启动 {} 号…", s.num), false);
                                std::thread::spawn(move || {
                                    let _guard = proc::BusyGuard::new(busy);
                                    let res = script::start_script(&s, &all_scripts, &paths2, lan_port.as_deref());
                                    let failed = res.is_err();
                                    let msg = res.unwrap_or_else(|e| e);
                                    if let Ok(mut g) = slot.lock() {
                                        *g = Some(BgActionResult::StartScript {
                                            tkey,
                                            stopped: Vec::new(),
                                            msg,
                                            failed,
                                        });
                                    }
                                    ctx2.request_repaint();
                                });
                            }
                        }
                    }
                    if let Some(sp) = ctx_stop_script {
                        if let Some(s) = self.scripts.iter().find(|x| x.path == sp).cloned() {
                            if !self.switch_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                                let stop_key = script::script_key(&s);
                                let busy = self.switch_busy.clone();
                                let slot = self.switch_result.clone();
                                let ctx2 = ctx.clone();
                                self.set_msg(crate::tf!("正在停止 {} 号…", s.num), false);
                                std::thread::spawn(move || {
                                    let _guard = proc::BusyGuard::new(busy);
                                    let msg = script::stop_script(&s);
                                    if let Ok(mut g) = slot.lock() {
                                        *g = Some(BgActionResult::Stop {
                                            keys: vec![stop_key],
                                            msg,
                                            reset_tab: false,
                                        });
                                    }
                                    ctx2.request_repaint();
                                });
                            }
                        }
                    }
                    if let Some(mname) = ctx_start_model {
                        if let Some(m) = self.model_store.models.iter().find(|x| x.name == mname).cloned() {
                            self.spawn_model_start(ctx, side_llama_dir.clone(), m);
                        }
                    }
                    if let Some(mname) = ctx_stop_model {
                        if let Some(m) = self.model_store.models.iter().find(|x| x.name == mname).cloned() {
                            self.spawn_model_stop(ctx, m);
                        }
                    }
                    if let Some(mname) = ctx_pin_model {
                        if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == mname) {
                            entry.pinned = !entry.pinned;
                            let now_pinned = entry.pinned;
                            if self.save_models() {
                                let msg = if now_pinned {
                                    crate::tf!("已收藏置顶 {}", mname)
                                } else {
                                    crate::tf!("已取消收藏 {}", mname)
                                };
                                self.set_msg(msg, false);
                            }
                        }
                    }
                    if let Some((mname, tag)) = ctx_toggle_tag_model {
                        if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == mname) {
                            let removed = if let Some(pos) = entry.tags.iter().position(|t| t.eq_ignore_ascii_case(&tag)) {
                                entry.tags.remove(pos);
                                true
                            } else {
                                if entry.tags.len() < 10 {
                                    entry.tags.push(tag.clone());
                                }
                                false
                            };
                            if self.save_models() {
                                self.edit_key = None;
                                let msg = if removed {
                                    crate::tf!("已从 {} 移除标签 #{}", mname, tag)
                                } else {
                                    crate::tf!("已为 {} 添加标签 #{}", mname, tag)
                                };
                                self.set_msg(msg, false);
                            }
                        }
                    }
                    if let Some(mname) = ctx_relocate_model {
                        self.spawn_picker(ctx, move || BgUiResult::PickedModelRelocate {
                            model_name: mname,
                            path: pick_gguf_file(),
                        });
                    }
                    if let Some(mname) = ctx_log_model {
                        self.selected = Some(SelectedItem::Model(mname));
                        self.tab = Tab::Log;
                        self.refresh_selected_log();
                    }
                    if let Some(mname) = ctx_tune_model {
                        if let Some(m) = self.model_store.models.iter().find(|x| x.name == mname).cloned() {
                            if self.spawn_auto_tune(ctx, side_llama_dir.clone(), m.path.clone(), m.name.clone()) {
                                self.set_msg(crate::tf!("正在对 {} 调优（约 1~3 分钟）…", m.name), false);
                            }
                        }
                    }
                    if let Some(sel) = delete_target {
                        match sel.clone() {
                            SelectedItem::Script(path) => {
                                if let Some(s) = self.scripts.iter().find(|x| x.path == path).cloned() {
                                    if s.running || s.loading {
                                        self.set_msg(i18n::t("模型在运行，先停止再删除"), true);
                                    } else if let Err(e) = std::fs::remove_file(&s.path) {
                                        self.set_msg(crate::tf!("删除失败：{}", e), true);
                                    } else {
                                        let skey = script::script_key(&s);
                                        script::clear_launch_pid(&skey);
                                        script::clear_launch_mark(&skey);
                                        script::clear_port_override(&skey);
                                        self.launching.remove(&skey);
                                        self.was_running.remove(&skey);
                                        if self.edit_script_port_key.as_deref() == Some(skey.as_str()) {
                                            self.edit_script_port_key = None;
                                        }
                                        if self.tune_num.as_deref() == Some(skey.as_str()) {
                                            self.tune_num = None;
                                        }
                                        if self.strata_params_num.as_deref() == Some(skey.as_str()) {
                                            self.strata_params_num = None;
                                        }
                                        if self.strata_meta_path.as_ref() == Some(&s.path) {
                                            self.strata_meta_path = None;
                                        }
                                        if self.comfy_num.as_deref() == Some(skey.as_str()) {
                                            self.comfy_num = None;
                                        }
                                        self.set_msg(crate::tf!("已删除 {} 号脚本", s.num), false);
                                        if self.selected.as_ref() == Some(&sel) {
                                            self.selected = None;
                                        }
                                        self.refresh();
                                    }
                                }
                            }
                            SelectedItem::Model(name) => {
                                let is_running = self
                                    .model_store
                                    .models
                                    .iter()
                                    .find(|x| x.name == name)
                                    .is_some_and(|m| {
                                        let (r, l, _) = self.model_state(m);
                                        r || l
                                    });
                                let is_tuning = self
                                    .tune_busy
                                    .load(std::sync::atomic::Ordering::SeqCst);
                                if is_running || is_tuning {
                                    self.set_msg(i18n::t("模型在运行，先停止再删除"), true);
                                } else {
                                    let mkey = format!("m:{}", name);
                                    script::clear_launch_pid(&mkey);
                                    script::clear_launch_mark(&mkey);
                                    script::clear_port_override(&mkey);
                                    self.model_states.remove(&name);
                                    if self
                                        .edit_key
                                        .as_deref()
                                        .is_some_and(|k| k == mkey || k.starts_with(&format!("{}|", mkey)))
                                    {
                                        self.edit_key = None;
                                    }
                                    self.model_store.remove(&name);
                                    if self.save_models() {
                                        self.set_msg(crate::tf!("已删除模型 {}", name), false);
                                    }
                                    if self.selected.as_ref() == Some(&sel) {
                                        self.selected = None;
                                    }
                                }
                            }
                        }
                    }

                    if let Some(n) = to_select {
                        let changed = self.selected.as_ref() != Some(&n);
                        self.selected = Some(n);
                        if changed {
                            self.refresh_selected_log();
                        }
                        if matches!(self.tab, Tab::Settings | Tab::Library) {
                            self.tab = Tab::Detail;
                        }
                    }
                    if let Some(item) = commit_edit {
                        let new = self.editing_buf.trim().to_string();
                        self.editing = None;
                        match &item {
                            SelectedItem::Model(old) => {
                                let is_running = self
                                    .model_store
                                    .models
                                    .iter()
                                    .find(|x| &x.name == old)
                                    .is_some_and(|m| {
                                        let (r, l, _) = self.model_state(m);
                                        r || l
                                    });
                                let is_tuning = self
                                    .tune_busy
                                    .load(std::sync::atomic::Ordering::SeqCst);
                                if is_running || is_tuning {
                                    self.set_msg(i18n::t("模型正在运行或调优，请先停止再改名"), true);
                                } else if self.model_store.rename(old, &new) {
                                    self.model_states.remove(old);
                                    if self.save_models() {
                                        if matches!(&self.selected, Some(SelectedItem::Model(n)) if n == old) {
                                            self.selected = Some(SelectedItem::Model(new.clone()));
                                        }
                                        self.edit_key = None;
                                        self.set_msg(crate::tf!("已改名为 {}", new), false);
                                    }
                                } else {
                                    self.set_msg(i18n::t("改名失败：名字为空或重名"), true);
                                }
                            }
                            SelectedItem::Script(path) => {
                                if new.is_empty() {
                                    self.set_msg(i18n::t("名字不能为空"), true);
                                } else if let Some(sc) = self.scripts.iter().find(|x| &x.path == path) {
                                    match script::set_meta(&sc.path, "@name", &new) {
                                        Ok(_) => {
                                            self.set_msg(crate::tf!("已改名为 {}", new), false);
                                            self.refresh();
                                        }
                                        Err(e) => self.set_msg(crate::tf!("改名失败：{}", e), true),
                                    }
                                }
                            }
                        }
                    }

                    // 当前筛选下既没有脚本也没有模型库条目时再提示，避免只放了模型库模型却误报为空（且与上方搜索/标签空态不重复）
                    if self.filter != Filter::All && search_q.is_empty() && !self.sidebar_running_only && !tag_filter_active {
                        let n_scripts = self
                            .scripts
                            .iter()
                            .filter(|s| matches!(self.filter, Filter::Kind(k) if s.kind == k))
                            .count();
                        let n_models = self
                            .model_store
                            .models
                            .iter()
                            .filter(|m| match self.filter {
                                Filter::Kind(ScriptKind::Llama) => script::resolve_engine(m) != "strata",
                                Filter::Kind(ScriptKind::Strata) => script::resolve_engine(m) == "strata",
                                _ => false,
                            })
                            .count();
                        if n_scripts == 0 && n_models == 0 {
                            ui.add_space(14.0);
                            ui.label(
                                egui::RichText::new(i18n::t("这个筛选下没有脚本"))
                                    .size(12.0)
                                    .color(th.text_weak),
                            );
                            ui.label(
                                egui::RichText::new(i18n::t("点上面的「全部」看全部脚本"))
                                    .size(11.0)
                                    .color(th.text_weak),
                            );
                        }
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(th.surface)
                    .inner_margin(egui::Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
            // 闭包里构造的 LaunchPaths 要带出去给「先停后起」用
            let mut switch_paths: Option<script::LaunchPaths> = None;
            let mut action: Option<(String, bool)> = None;
            // 这一帧点了「切换到此」的脚本路径：先停其它运行中的脚本与直启模型，再起它
            let mut switch_to: Option<std::path::PathBuf> = None;

            // 全局 tab 栏（设置页/模型库不依赖选中模型）
            // 未选中任何脚本或模型时隐藏只对单个条目有意义的标签（调参/日志/用量），避免点过去只看到空提示。
            let has_item = self.selected_script().is_some() || self.selected_model().is_some();
            let tune_ok = if self.selected_model().is_some() {
                true
            } else {
                self.selected_script()
                    .map(|s| {
                        matches!(
                            s.kind,
                            ScriptKind::Llama
                                | ScriptKind::Sd
                                | ScriptKind::Diffusers
                                | ScriptKind::Strata
                        )
                    })
                    .unwrap_or(false)
            };
            if (!has_item && matches!(self.tab, Tab::Tune | Tab::Log | Tab::Usage))
                || (!tune_ok && self.tab == Tab::Tune)
            {
                self.tab = Tab::Detail;
            }
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (Tab::Detail, i18n::t("详情")),
                    (Tab::Tune, i18n::t("调参")),
                    (Tab::Log, i18n::t("日志/速度")),
                    (Tab::Usage, i18n::t("用量")),
                    (Tab::Library, i18n::t("模型库")),
                ] {
                    if !has_item && matches!(tab, Tab::Tune | Tab::Log | Tab::Usage) {
                        continue;
                    }
                    if tab == Tab::Tune && !tune_ok {
                        continue;
                    }
                    if theme::pill(ui, label, self.tab == tab).clicked() {
                        self.tab = tab;
                    }
                }
            });
            ui.add_space(6.0);

            // 右侧底部固定条：无论选中脚本、模型库还是未选中条目，只要有运行中/加载中的服务就显示「■ 一键停止」。
            let any_script_active = self.scripts.iter().any(|s| s.running || s.loading);
            let running_models_now: Vec<LlamaModel> = self
                .model_store
                .models
                .iter()
                .filter(|m| {
                    let (r, l, _) = self.model_state(m);
                    r || l
                })
                .cloned()
                .collect();
            if any_script_active || !running_models_now.is_empty() {
                let action_busy = self.switch_busy.load(std::sync::atomic::Ordering::SeqCst);
                egui::TopBottomPanel::bottom("runbar")
                    .frame(egui::Frame::none())
                    .show_inside(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(s) = self.scripts.iter().find(|s| s.running || s.loading) {
                                let kind = match s.kind {
                                    script::ScriptKind::Llama => "llamacpp",
                                    script::ScriptKind::Strata => "strata",
                                    script::ScriptKind::Sd => "sd",
                                    script::ScriptKind::Diffusers => "diffusers",
                                };
                                let label = egui::RichText::new(format!("{} | {}", kind, s.name))
                                    .size(15.0)
                                    .color(th.text);
                                let resp = ui
                                    .add(egui::Label::new(label).sense(egui::Sense::click()))
                                    .on_hover_text(i18n::t("点击复制模型名"));
                                if resp.clicked() {
                                    ui.ctx().copy_text(s.name.clone());
                                    self.set_msg(i18n::t("已复制模型名"), false);
                                }
                            } else if let Some(m) = running_models_now.first() {
                                let eng = if script::resolve_engine(m) == "strata" {
                                    "strata"
                                } else {
                                    "llamacpp"
                                };
                                let label = egui::RichText::new(format!("{} | {}", eng, m.name))
                                    .size(15.0)
                                    .color(th.text);
                                let resp = ui
                                    .add(egui::Label::new(label).sense(egui::Sense::click()))
                                    .on_hover_text(i18n::t("点击复制模型名"));
                                if resp.clicked() {
                                    ui.ctx().copy_text(m.name.clone());
                                    self.set_msg(i18n::t("已复制模型名"), false);
                                }
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            !action_busy,
                                            egui::Button::new(
                                                egui::RichText::new(i18n::t("■ 一键停止"))
                                                    .color(if th.dark {
                                                        egui::Color32::from_rgb(255, 92, 92)
                                                    } else {
                                                        egui::Color32::from_rgb(185, 28, 28)
                                                    }),
                                            )
                                            .fill(if th.dark {
                                                egui::Color32::from_rgb(36, 18, 18)
                                            } else {
                                                egui::Color32::from_rgb(254, 226, 226)
                                            })
                                            .min_size(egui::vec2(130.0, 30.0)),
                                        )
                                        .clicked()
                                        && !self
                                            .switch_busy
                                            .swap(true, std::sync::atomic::Ordering::SeqCst)
                                        {
                                            let scripts_snap = self.scripts.clone();
                                            let models_snap = running_models_now.clone();
                                            let busy = self.switch_busy.clone();
                                            let slot = self.switch_result.clone();
                                            let ctx2 = ctx.clone();
                                            self.set_msg(i18n::t("正在停止全部运行中的模型…"), false);
                                            std::thread::spawn(move || {
                                                let _guard = proc::BusyGuard::new(busy);
                                                let mut n = 0usize;
                                                for s in &scripts_snap {
                                                    if s.running || s.loading {
                                                        let _ = script::stop_script(s);
                                                        n += 1;
                                                    }
                                                }
                                                for m in &models_snap {
                                                    let _ = script::stop_llama_direct(m);
                                                    n += 1;
                                                }
                                                script::kill_owned_model_pids();
                                                let msg = if n == 0 {
                                                    i18n::t("没有正在运行的模型").to_string()
                                                } else {
                                                    crate::tf!("已停止 {} 个运行中的模型", n)
                                                };
                                                if let Ok(mut g) = slot.lock() {
                                                    *g = Some(BgActionResult::Stop {
                                                        keys: Vec::new(),
                                                        msg,
                                                        reset_tab: true,
                                                    });
                                                }
                                                ctx2.request_repaint();
                                            });
                                        }
                                },
                            );
                        });
                    });
            }

            if self.tab == Tab::Settings {
                let t0 = std::time::Instant::now();
                self.settings_tab(ui);
                dbg_slow("settings_tab", t0);
                return;
            }
            if self.tab == Tab::Library {
                let t0 = std::time::Instant::now();
                self.library_tab(ui);
                dbg_slow("library_tab", t0);
                return;
            }


            if let Some(s) = self.selected_script() {
                let no = format!("{}{}", script::no_prefix(s.kind), s.num);
                ui.label(
                    egui::RichText::new(crate::tf!("{} 号 · {}", no, s.name))
                        .size(20.0)
                        .strong(),
                );
                ui.label(
                    egui::RichText::new(crate::tf!(
                        "{} · 端口 {}",
                        s.kind.label(),
                        s.port,
                    ))
                    .weak(),
                );
                ui.add_space(8.0);

                // 状态卡片
                ui.horizontal(|ui| {
                    let (state, sc) = if s.running {
                        (i18n::t("运行中"), egui::Color32::from_rgb(70, 200, 120))
                    } else if s.loading {
                        (i18n::t("加载中…"), egui::Color32::from_rgb(230, 180, 60))
                    } else {
                        (i18n::t("已停止"), egui::Color32::from_rgb(150, 150, 150))
                    };
                    status_card(ui, i18n::t("状态"), state, sc);
                    status_card(ui, i18n::t("端口"), &format!(":{}", s.port), egui::Color32::WHITE);
                    let mem_label = if cfg!(target_os = "macos") {
                        i18n::t("统一内存")
                    } else {
                        i18n::t("显存")
                    };
                    status_card(ui, mem_label, &self.status.vram, egui::Color32::WHITE);
                    status_card(ui, i18n::t("温度"), &self.status.temp, egui::Color32::WHITE);
                    status_card(ui, "GPU", &self.status.util, egui::Color32::WHITE);
                });

                // 运行时指标（状态下方一排小方块，一直显示，无数据 -/-）
                // llama 从日志字段解析；strata 走 `strata monitor --once --json`。
                if s.kind == ScriptKind::Strata && (s.running || s.loading) {
                    self.spawn_strata_probe(ui.ctx(), &s);
                    let cur_skey = script::script_key(&s);
                    let snap = self
                        .strata_cache
                        .lock()
                        .ok()
                        .and_then(|g| match g.as_ref() {
                            Some((k, v)) if k == &cur_skey => Some(v.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    let dash = "-/-".to_string();
                    let pv = snap
                        .prefill_tok_s
                        .map(|v| format!("{:.1} t/s", v))
                        .unwrap_or_else(|| dash.clone());
                    let ev = snap
                        .answer_tok_s
                        .map(|v| format!("{:.1} t/s", v))
                        .unwrap_or_else(|| dash.clone());
                    let ctx_s = snap
                        .context
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| dash.clone());
                    let occ = match (snap.held_tokens, snap.context) {
                        (Some(h), Some(c)) if c > 0 => {
                            format!("{:.0}%", (h as f64 / c as f64) * 100.0)
                        }
                        _ => dash.clone(),
                    };
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        status_card(ui, i18n::t("预填速度"), &pv, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("解码速度"), &ev, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("上下文占用"), &occ, egui::Color32::from_rgb(120, 170, 255));
                        status_card(ui, i18n::t("上下文"), &ctx_s, egui::Color32::from_rgb(200, 160, 255));
                    });
                    ui.add_space(6.0);
                    let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
                    if ui.add_enabled(!bg_busy, egui::Button::new(i18n::t("复制 API Token"))).clicked() {
                        let fixed = script::read_meta(&s.path, "@api_key").unwrap_or_default();
                        if !fixed.trim().is_empty() {
                            let k = fixed.trim().to_string();
                            ui.ctx().copy_text(k.clone());
                            self.set_msg(crate::tf!("已复制 API Token：{}", k), false);
                        } else {
                            let s_clone = s.clone();
                            if self.spawn_bg_ui(ui.ctx(), move || match script::strata_api_key(&s_clone) {
                                Some(k) => BgUiResult::CopyText {
                                    msg: crate::tf!("已复制 API Token：{}", k),
                                    text: k,
                                },
                                None => BgUiResult::Toast {
                                    msg: i18n::t("取不到 API Token：该模型还没启动过（或脚本里没有 --save-preset），先启动模型再复制").to_string(),
                                    err: true,
                                },
                            }) {
                                self.set_msg(i18n::t("正在读取 API Token…"), false);
                            }
                        }
                    }
                } else if s.kind == ScriptKind::Llama {
                    let stats = self.llama_runtime_stats(ui.ctx(), &s.port, s.running);
                    let dash = "-/-".to_string();
                    let pv = if stats.prompt_speed.is_empty() { &dash } else { &stats.prompt_speed };
                    let ev = if stats.eval_speed.is_empty() { &dash } else { &stats.eval_speed };
                    let da = if stats.draft_accept.is_empty() { &dash } else { &stats.draft_accept };
                    let kv = if stats.kv_ctx.is_empty() { &dash } else { &stats.kv_ctx };
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        status_card(ui, i18n::t("预填速度"), pv, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("解码速度"), ev, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("草稿接受率"), da, egui::Color32::from_rgb(120, 170, 255));
                        status_card(ui, i18n::t("KV 缓存"), kv, egui::Color32::from_rgb(200, 160, 255));
                    });
                }

                ui.add_space(12.0);

                // 操作按钮（加大）
                let paths = script::LaunchPaths {
                    llama: script::llama_dir_resolved(&self.config.llama_path),
                    sd: self.config.sd_path.clone(),
                    comfy: self.config.comfy_path.clone(),
                    strata: self.config.strata_path.clone(),
                    comfy_pure: self.config.comfy_pure,
                    open_browser: self.config.open_browser,
                };
                switch_paths = Some(paths.clone());
                let action_busy = self.switch_busy.load(std::sync::atomic::Ordering::SeqCst);
                ui.horizontal(|ui| {
                    if s.running || s.loading {
                        if ui
                            .add_enabled(!action_busy, egui::Button::new(i18n::t("停止")).min_size(egui::vec2(110.0, 40.0)))
                            .clicked()
                            && !self
                                .switch_busy
                                .swap(true, std::sync::atomic::Ordering::SeqCst)
                            {
                                let stop_key = script::script_key(&s);
                                let s2 = s.clone();
                                let busy = self.switch_busy.clone();
                                let slot = self.switch_result.clone();
                                let ctx2 = ctx.clone();
                                self.set_msg(crate::tf!("正在停止 {} 号…", s.num), false);
                                std::thread::spawn(move || {
                                    let _guard = proc::BusyGuard::new(busy);
                                    let msg = script::stop_script(&s2);
                                    if let Ok(mut g) = slot.lock() {
                                        *g = Some(BgActionResult::Stop {
                                            keys: vec![stop_key],
                                            msg,
                                            reset_tab: false,
                                        });
                                    }
                                    ctx2.request_repaint();
                                });
                            }
                        if s.running && ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("打开网页"))).clicked() {
                            // 直接开服务自己带的网页（ComfyUI 是它的前端，llama/strata 是内置页），
                            // 不再用程序内置的 chat.html
                            open_in_browser(&comfy_url_with_workflow(&s));
                        }
                    } else if ui
                        .add_enabled(!action_busy, egui::Button::new(i18n::t("▶ 启动")).min_size(egui::vec2(110.0, 40.0)))
                        .clicked()
                    {
                        if let Some(reason) = check_script_health(&s.path, s.kind) {
                            invalidate_script_health_cache(&s.path);
                            self.set_msg(crate::tf!("启动失败：{}", reason), true);
                        } else if !self
                            .switch_busy
                            .swap(true, std::sync::atomic::Ordering::SeqCst)
                        {
                            let s2 = s.clone();
                            let tkey = script::script_key(&s);
                            let all_scripts = self.scripts.clone();
                            let paths2 = paths.clone();
                            let lan_port = self.lan_port_for(s.kind);
                            let busy = self.switch_busy.clone();
                            let slot = self.switch_result.clone();
                            let ctx2 = ctx.clone();
                            self.set_msg(crate::tf!("正在启动 {} 号…", s.num), false);
                            std::thread::spawn(move || {
                                let _guard = proc::BusyGuard::new(busy);
                                let res = script::start_script(
                                    &s2,
                                    &all_scripts,
                                    &paths2,
                                    lan_port.as_deref(),
                                );
                                let failed = res.is_err();
                                let msg = res.unwrap_or_else(|e| e);
                                if let Ok(mut g) = slot.lock() {
                                    *g = Some(BgActionResult::StartScript {
                                        tkey,
                                        stopped: Vec::new(),
                                        msg,
                                        failed,
                                    });
                                }
                                ctx2.request_repaint();
                            });
                        }
                    }
                    if ui
                        .add_enabled(!action_busy, egui::Button::new(i18n::t("切换到此")).min_size(egui::vec2(110.0, 40.0)))
                        .clicked()
                    {
                        // 真正的「先停别的、只留它」在闭包外面做（这里借不到 self.scripts 的写权限）
                        switch_to = Some(s.path.clone());
                    }
                    if action_busy {
                        ui.spinner();
                    }
                    // 出图类脚本：直接开它的出图文件夹
                    if matches!(s.kind, script::ScriptKind::Sd | script::ScriptKind::Diffusers) {
                        let out_dir = script::resolve_output_dir(
                            &self.config.comfy_path,
                            &self.config.output_path,
                        );
                        if ui
                            .add_sized([130.0, 40.0], egui::Button::new(i18n::t("出图文件夹")))
                            .on_hover_text(if out_dir.is_empty() {
                                i18n::t("先在设置里填 ComfyUI 目录，或指定出图目录").to_string()
                            } else {
                                out_dir.clone()
                            })
                            .clicked()
                        {
                            action = Some(match script::open_folder(&out_dir) {
                                Ok(m) => (m, false),
                                Err(e) => (e, true),
                            });
                        }
                    }
                });

                if !s.running && !s.loading {
                    self.external_port_banner(ui, &s.port);
                }
                ui.add_space(8.0);

                match self.tab {
                    Tab::Detail => {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            // 接口地址（点击复制）
                            let api_suffix = if s.kind == ScriptKind::Sd { "/" } else { "/v1" };
                            let api_url = format!("http://127.0.0.1:{}{}", s.port, api_suffix);
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(i18n::t("接口地址")).weak());
                                if ui
                                    .selectable_label(false, egui::RichText::new(&api_url).color(egui::Color32::from_rgb(120, 170, 255)))
                                    .on_hover_text(i18n::t("点击复制"))
                                    .clicked()
                                {
                                    ui.output_mut(|o| o.copied_text = api_url.clone());
                                    self.set_msg(crate::tf!("已复制 {}", api_url), false);
                                }
                            });
                            if self.config.lan_share {
                                if let Some(ip) = self.lan_ips.first() {
                                    let lp = self
                                        .lan_port_for(s.kind)
                                        .unwrap_or_else(|| s.port.clone());
                                    let lan_url = format!("http://{}:{}{}", ip, lp, api_suffix);
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(i18n::t("局域网")).weak());
                                        if ui
                                            .selectable_label(
                                                false,
                                                egui::RichText::new(&lan_url)
                                                    .color(egui::Color32::from_rgb(120, 170, 255)),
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

                            ui.horizontal(|ui| {
                                if ui.button(i18n::t("改名")).clicked() {
                                    self.editing = Some(SelectedItem::Script(s.path.clone()));
                                    self.editing_buf = s.name.clone();
                                    self.edit_focus = true;
                                    self.filter = Filter::All;
                                }
                                if ui.button(i18n::t("复制启动命令")).clicked() {
                                    let cmd = script::format_script_launch_command(&s);
                                    ui.output_mut(|o| o.copied_text = cmd);
                                    self.set_msg(i18n::t("已复制完整启动命令"), false);
                                }
                            });

                            // 端口修改（跨帧持久缓冲，避免每帧 clone 覆盖用户输入）
                            // 显示的是脚本里配置的端口，而不是局域网共享时实际监听的端口；
                            // 否则用户点一下「保存端口」就会把共享端口（如 8090）永久写进脚本。
                            let port_key = script::script_key(&s);
                            if self.edit_script_port_key.as_deref() != Some(port_key.as_str()) {
                                self.edit_script_port_key = Some(port_key);
                                self.edit_script_port = script::configured_port(&s);
                            }
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(i18n::t("端口")).weak());
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut self.edit_script_port)
                                        .desired_width(80.0),
                                );
                                let mut do_save_port = false;
                                if ui.button(i18n::t("保存端口")).clicked() {
                                    do_save_port = true;
                                }
                                // 回车也保存
                                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    do_save_port = true;
                                }
                                if do_save_port {
                                    let p = self.edit_script_port.trim().to_string();
                                    if !p.parse::<u16>().is_ok_and(|n| n > 0) {
                                        self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                                    } else {
                                        let content = s.read_content();
                                        let new_content = script::update_port(&content, &p);
                                        match s.write_content(&new_content) {
                                            Ok(_) => {
                                                // 导入的 Strata 脚本：运行配置里的 port 一并同步，
                                                // 否则 Strata 的实例记录/监控还盯着旧端口。
                                                let mut sync_warn: Option<String> = None;
                                                if s.kind == ScriptKind::Strata {
                                                    if let Some(dir) = s.path.parent() {
                                                        if let Some(cfg) =
                                                            script::strata_run_config_path(&content, dir)
                                                        {
                                                            if let Err(e) = script::set_strata_config_port(&cfg, &p) {
                                                                sync_warn = Some(crate::tf!("运行配置端口同步失败：{}", e));
                                                            }
                                                        }
                                                    }
                                                }
                                                self.edit_script_port = p.clone();
                                                self.edit_script_port_key =
                                                    Some(script::script_key(&s));
                                                match sync_warn {
                                                    Some(w) => self.set_msg(crate::tf!("端口已改为 {}，{}", p, w), true),
                                                    None => self.set_msg(crate::tf!("端口已改为 {}，下次启动生效", p), false),
                                                }
                                                self.refresh();
                                            }
                                            Err(e) => {
                                                self.set_msg(crate::tf!("保存失败：{}", e), true);
                                            }
                                        }
                                    }
                                }
                            });

                            ui.separator();
                            if let Some(reason) = script_health_cached(ctx, &s.path, s.kind) {
                                ui.group(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(
                                            theme::ERR,
                                            crate::tf!("⚠ 检测到脚本引用已失效：{}", reason),
                                        );
                                        if matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata)
                                            && ui.small_button(i18n::t("去调参修复")).clicked()
                                        {
                                            self.tab = Tab::Tune;
                                        }
                                    });
                                });
                                ui.add_space(4.0);
                            }

                            for (k, v) in s.details() {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(k).weak());
                                    ui.monospace(v);
                                });
                            }
                            if s.kind == ScriptKind::Strata {
                                let dkey = script::script_key(&s);
                                if self.detail_strata_cfg_key.as_deref() != Some(dkey.as_str()) {
                                    let sc_content = s.read_content();
                                    let found = s
                                        .path
                                        .parent()
                                        .and_then(|d| script::strata_run_config_path(&sc_content, d));
                                    self.detail_strata_cfg_exists = found.as_deref().is_some_and(|p| p.is_file());
                                    self.detail_strata_cfg_path = found;
                                    self.detail_strata_cfg_key = Some(dkey);
                                }
                                if let Some(cfg_path) = self.detail_strata_cfg_path.clone() {
                                    let exists = self.detail_strata_cfg_exists;
                                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(i18n::t("Strata 配置文件")).weak());
                                        ui.monospace(cfg_path.display().to_string());
                                    });
                                    ui.horizontal(|ui| {
                                        if exists {
                                            if ui.small_button(i18n::t("打开所在位置")).clicked() {
                                                match script::reveal_file(&cfg_path) {
                                                    Ok(m) => self.set_msg(m, false),
                                                    Err(e) => self.set_msg(e, true),
                                                }
                                            }
                                            if ui.small_button(i18n::t("用默认编辑器打开")).clicked() {
                                                match script::open_with_default_app(&cfg_path) {
                                                    Ok(m) => self.set_msg(m, false),
                                                    Err(e) => self.set_msg(e, true),
                                                }
                                            }
                                        } else {
                                            ui.colored_label(
                                                theme::ERR,
                                                i18n::t("⚠ 配置文件不存在（可能已被移动或删除）"),
                                            );
                                        }
                                        if ui
                                            .add_enabled(!picking, egui::Button::new(i18n::t("重新指定 JSON")).small())
                                            .clicked()
                                        {
                                            let sp = s.path.clone();
                                            self.spawn_picker(ui.ctx(), move || {
                                                BgUiResult::PickedStrataJsonForScript {
                                                    script_path: sp,
                                                    path: pick_json_file(),
                                                }
                                            });
                                        }
                                    });
                                    if exists {
                                        let comps = strata_cfg_companions_cached(ui.ctx(), &cfg_path);
                                        if !comps.is_empty() {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(egui::RichText::new(i18n::t("关联组件")).weak().size(11.5));
                                                for (lbl, cpath, ok) in &comps {
                                                    let disp_lbl = match lbl.as_str() {
                                                        "模型" => i18n::t("模型"),
                                                        "视觉" => i18n::t("视觉"),
                                                        other => other,
                                                    };
                                                    let (chip_txt, chip_col) = if *ok {
                                                        (format!("{} ✓", disp_lbl), egui::Color32::from_rgb(70, 200, 120))
                                                    } else {
                                                        (crate::tf!("⚠ {} 缺失", disp_lbl), theme::ERR)
                                                    };
                                                    theme::chip(ui, &chip_txt, chip_col).on_hover_text(cpath);
                                                }
                                            });
                                        }
                                    }
                                } else {
                                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(i18n::t("Strata 配置文件")).weak());
                                        if ui
                                            .add_enabled(!picking, egui::Button::new(i18n::t("关联 Strata 配置 (.json)")).small())
                                            .clicked()
                                        {
                                            let sp = s.path.clone();
                                            self.spawn_picker(ui.ctx(), move || {
                                                BgUiResult::PickedStrataJsonForScript {
                                                    script_path: sp,
                                                    path: pick_json_file(),
                                                }
                                            });
                                        }
                                    });
                                }
                            }
                            // 分类：点一下即写 @kind 并把脚本挪进对应子目录（运行/加载中锁定）
                            ui.separator();
                            let kind_locked = s.running || s.loading;
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(i18n::t("分类")).weak());
                                for k in [
                                    script::ScriptKind::Llama,
                                    script::ScriptKind::Strata,
                                    script::ScriptKind::Sd,
                                    script::ScriptKind::Diffusers,
                                ] {
                                    let mut resp = theme::pill(ui, k.label(), s.kind == k);
                                    resp = if kind_locked {
                                        resp.on_hover_text(i18n::t("运行中不能改分类"))
                                    } else {
                                        resp.on_hover_text(i18n::t(
                                            "点击把脚本归到该分类（写 @kind 并移动文件）",
                                        ))
                                    };
                                    if resp.clicked() && s.kind != k && !kind_locked {
                                        let old_key = script::script_key(&s);
                                        match script::move_script_kind(&s.path, k) {
                                            Ok(new_path) => {
                                                // pid 与端口覆盖都按路径 key 索引，换目录后要跟着搬
                                                script::transfer_script_key(
                                                    &old_key,
                                                    &new_path.to_string_lossy(),
                                                );
                                                self.selected =
                                                    Some(SelectedItem::Script(new_path));
                                                self.refresh();
                                                self.set_msg(
                                                    tf!("已把「{}」归到 {}", s.name, k.label()),
                                                    false,
                                                );
                                            }
                                            Err(e) => {
                                                self.set_msg(tf!("改分类失败：{}", e), true);
                                            }
                                        }
                                    }
                                }
                            });
                            if !s.model_files.is_empty() {
                                ui.separator();
                                ui.label(egui::RichText::new(i18n::t("模型文件")).weak());
                                for m in &s.model_files {
                                    ui.monospace(m);
                                }
                            }

                            // 备注（写回脚本的 # @note / rem @note）
                            ui.separator();
                            let note_key = format!("s:{}", script::script_key(&s));
                            if self.edit_key.as_deref() != Some(note_key.as_str()) {
                                self.edit_key = Some(note_key.clone());
                                self.edit_note = script::read_meta(&s.path, "@note").unwrap_or_default();
                            }
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(i18n::t("备注")).weak());
                                let note_w = ui.available_width().clamp(200.0, 430.0);
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.edit_note)
                                        .desired_rows(2)
                                        .desired_width(note_w),
                                );
                            });
                            ui.horizontal(|ui| {
                                if ui.button(i18n::t("保存备注")).clicked() {
                                    match script::set_meta(&s.path, "@note", &self.edit_note) {
                                        Ok(_) => self.set_msg(i18n::t("备注已保存"), false),
                                        Err(e) => self.set_msg(crate::tf!("保存失败：{}", e), true),
                                    }
                                }
                                if matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata)
                                    && ui
                                        .button(i18n::t("转入模型库"))
                                        .on_hover_text(i18n::t(
                                            "提取脚本中的主模型、视觉、--shard 与调优参数，一键导入为模型库条目",
                                        ))
                                        .clicked()
                                {
                                    self.import_script_to_model_store(&s);
                                }
                            });
                            if s.running && matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata) {
                                let strata_opt = if s.kind == ScriptKind::Strata {
                                    Some(UsageStrata::Script(s.clone()))
                                } else {
                                    None
                                };
                                let qkey = format!("s:{}", script::script_key(&s));
                                self.quick_chat_drawer(ui, &qkey, &s.port, strata_opt);
                            }
                        });
                    }
                    Tab::Tune => {
                        if s.kind == ScriptKind::Strata {
                            self.strata_tab(ui, &s);
                        } else if s.kind == ScriptKind::Llama {
                            if let Some(bench_s) = self.tune_tab(ui, &s) {
                                self.start_bench(ctx, bench_s);
                            }
                        } else {
                            // ComfyUI / SD：参数是 main.py 的，写到 @comfy_args，启动时追加
                            if let Some(args) = self.comfy_tab(ui, &s) {
                                match script::set_meta(&s.path, "@comfy_args", &args) {
                                    Ok(_) => {
                                        let msg = if args.trim().is_empty() {
                                            i18n::t("已清空 ComfyUI 参数").to_string()
                                        } else {
                                            crate::tf!("已保存 ComfyUI 参数：{}", args)
                                        };
                                        self.set_msg(msg, false);
                                    }
                                    Err(e) => self.set_msg(crate::tf!("保存失败：{}", e), true),
                                }
                            }
                        }
                    }
                    Tab::Log => {
                        self.log_tab(ui, &s);
                    }
                    Tab::Usage => {
                        let strata_opt = if s.kind == ScriptKind::Strata {
                            Some(UsageStrata::Script(s.clone()))
                        } else {
                            None
                        };
                        self.usage_tab(ui, &s.port, strata_opt);
                    }
                    Tab::Settings => {
                        self.settings_tab(ui);
                    }
                    Tab::Library => {
                        self.library_tab(ui);
                    }
                }
            } else if let Some(m) = self.selected_model() {
                // 选中模型库模型：和脚本一样有状态卡 / 指标 / 调参
                let (model_file_exists, live_sz) =
                    model_file_status_cached(ui.ctx(), &m.path).unwrap_or((true, m.file_size));
                let eff_sz = if live_sz > 0 { live_sz } else { m.file_size };
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&m.name).size(20.0).strong());
                    let star_lbl = if m.pinned { "★" } else { "☆" };
                    let star_color = if m.pinned { theme::WARN } else { th.text_weak };
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(star_lbl).color(star_color).size(16.0),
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
                        if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
                            entry.pinned = !entry.pinned;
                            let now_pinned = entry.pinned;
                            if self.save_models() {
                                let msg = if now_pinned {
                                    crate::tf!("已收藏置顶 {}", m.name)
                                } else {
                                    crate::tf!("已取消收藏 {}", m.name)
                                };
                                self.set_msg(msg, false);
                            }
                        }
                    }
                    if eff_sz > 0 {
                        theme::chip(ui, &fmt_bytes(eff_sz), th.text_weak);
                        if let Some(total_gb) = super::library::parse_total_vram_gb(&self.status.vram) {
                            if let Some((fit, est_gb)) = super::library::estimate_model_fit(
                                eff_sz,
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
                });
                let (mrunning, mloading, mport) = self.model_state(&m);
                let mactive = mrunning || mloading;
                let is_strata = script::resolve_engine(&m) == "strata";
                let eng_label = if is_strata { "strata" } else { "llama" };
                ui.label(egui::RichText::new(crate::tf!("{} · 端口 {}", eng_label, mport)).weak());
                ui.add_space(8.0);

                // 状态卡片（和脚本详情一致）
                ui.horizontal(|ui| {
                    let (state, sc) = if mrunning {
                        (i18n::t("运行中"), egui::Color32::from_rgb(70, 200, 120))
                    } else if mloading {
                        (i18n::t("加载中…"), egui::Color32::from_rgb(230, 180, 60))
                    } else {
                        (i18n::t("已停止"), egui::Color32::from_rgb(150, 150, 150))
                    };
                    status_card(ui, i18n::t("状态"), state, sc);
                    status_card(ui, i18n::t("端口"), &format!(":{}", mport), egui::Color32::WHITE);
                    let mem_label = if cfg!(target_os = "macos") {
                        i18n::t("统一内存")
                    } else {
                        i18n::t("显存")
                    };
                    status_card(ui, mem_label, &self.status.vram, egui::Color32::WHITE);
                    status_card(ui, i18n::t("温度"), &self.status.temp, egui::Color32::WHITE);
                    status_card(ui, "GPU", &self.status.util, egui::Color32::WHITE);
                });

                // 运行时指标：Strata 走 strata monitor，llama.cpp 走日志 + /metrics + /props
                if is_strata {
                    if mactive {
                        self.spawn_strata_model_probe(ui.ctx(), &m, &mport);
                    }
                    let mkey = format!("m:{}", m.name);
                    let snap = self
                        .strata_cache
                        .lock()
                        .ok()
                        .and_then(|g| match g.as_ref() {
                            Some((k, v)) if k == &mkey => Some(v.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    let dash = "-/-".to_string();
                    let pv = snap
                        .prefill_tok_s
                        .map(|v| format!("{:.1} t/s", v))
                        .unwrap_or_else(|| dash.clone());
                    let ev = snap
                        .answer_tok_s
                        .map(|v| format!("{:.1} t/s", v))
                        .unwrap_or_else(|| dash.clone());
                    let ctx_s = snap
                        .context
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| dash.clone());
                    let occ = match (snap.held_tokens, snap.context) {
                        (Some(h), Some(c)) if c > 0 => format!("{:.0}%", (h as f64 / c as f64) * 100.0),
                        _ => dash.clone(),
                    };
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        status_card(ui, i18n::t("预填速度"), &pv, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("解码速度"), &ev, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("上下文占用"), &occ, egui::Color32::from_rgb(120, 170, 255));
                        status_card(ui, i18n::t("上下文"), &ctx_s, egui::Color32::from_rgb(200, 160, 255));
                    });
                    if mactive {
                        ui.add_space(6.0);
                        let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
                        if ui
                            .add_enabled(!bg_busy, egui::Button::new(i18n::t("复制 API Token")))
                            .clicked()
                        {
                            if m.params.no_api_key {
                                self.set_msg(i18n::t("当前模型以 --no-api-key 启动，无需 API Token"), false);
                            } else if !m.params.api_key.trim().is_empty() {
                                let k = m.params.api_key.trim().to_string();
                                ui.ctx().copy_text(k.clone());
                                self.set_msg(crate::tf!("已复制 API Token：{}", k), false);
                            } else {
                                let preset = script::strata_model_preset(&m);
                                if self.spawn_bg_ui(ui.ctx(), move || {
                                    match script::strata_api_key_for_preset(&preset) {
                                        Some(k) => BgUiResult::CopyText {
                                            msg: crate::tf!("已复制 API Token：{}", k),
                                            text: k,
                                        },
                                        None => BgUiResult::Toast {
                                            msg: i18n::t("取不到 API Token：请先启动一次该 Strata 模型再复制")
                                                .to_string(),
                                            err: true,
                                        },
                                    }
                                }) {
                                    self.set_msg(i18n::t("正在读取 API Token…"), false);
                                }
                            }
                        }
                    }
                } else {
                    let stats = self.llama_runtime_stats(ui.ctx(), &mport, mrunning);
                    let dash = "-/-".to_string();
                    let pv = if stats.prompt_speed.is_empty() { &dash } else { &stats.prompt_speed };
                    let ev = if stats.eval_speed.is_empty() { &dash } else { &stats.eval_speed };
                    let da = if stats.draft_accept.is_empty() { &dash } else { &stats.draft_accept };
                    let kv = if stats.kv_ctx.is_empty() { &dash } else { &stats.kv_ctx };
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        status_card(ui, i18n::t("预填速度"), pv, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("解码速度"), ev, egui::Color32::from_rgb(80, 200, 120));
                        status_card(ui, i18n::t("草稿接受率"), da, egui::Color32::from_rgb(120, 170, 255));
                        status_card(ui, i18n::t("KV 缓存"), kv, egui::Color32::from_rgb(200, 160, 255));
                    });
                }

                if model_file_exists {
                    if let Some(st) = model_shard_status_cached(ui.ctx(), &m.path) {
                        if !st.missing.is_empty() {
                            ui.add_space(4.0);
                            if st.missing.len() == 1 && model_has_external_shard(&m) {
                                ui.horizontal_wrapped(|ui| {
                                    theme::chip(
                                        ui,
                                        i18n::t("--shard 已挂载 ✓"),
                                        egui::Color32::from_rgb(70, 200, 120),
                                    )
                                    .on_hover_text(&m.params.shard);
                                    ui.label(
                                        egui::RichText::new(i18n::t(
                                            "已用 --shard 替代缺失分片，无需手动硬链接 00002",
                                        ))
                                        .weak()
                                        .size(11.5),
                                    );
                                });
                            } else {
                                ui.colored_label(
                                    theme::ERR,
                                    crate::tf!(
                                        "⚠ 分片模型不完整（{}/{}），缺少分片：{}",
                                        st.present,
                                        st.total,
                                        format_missing_shards(&st.missing)
                                    ),
                                );
                            }
                        }
                    }
                }
                if model_file_exists && !script::is_strata_file(&m.path) {
                    if let Some(meta) = gguf_meta_cached(ui.ctx(), &m.path) {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(i18n::t("GGUF 规格")).weak().size(11.5));
                            if !meta.arch.is_empty() {
                                theme::chip(ui, &meta.arch, th.text_weak);
                            }
                            if !meta.size_label.is_empty() {
                                theme::chip(ui, &meta.size_label, egui::Color32::from_rgb(120, 170, 255));
                            }
                            if let Some(qname) = meta.quant_name() {
                                theme::chip(ui, qname, egui::Color32::from_rgb(200, 160, 255));
                            }
                            if meta.block_count > 0 {
                                theme::chip(ui, &crate::tf!("{} 层", meta.block_count), th.text_weak);
                            }
                            if meta.embedding_length > 0 {
                                let r = theme::chip(ui, &format!("dim {}", meta.embedding_length), th.text_weak);
                                if meta.feed_forward_length > 0 {
                                    r.on_hover_text(crate::tf!(
                                        "隐藏层维度 {} · FFN 维度 {}",
                                        meta.embedding_length,
                                        meta.feed_forward_length
                                    ));
                                }
                            }
                            if meta.context_length > 0 {
                                let ctx_lbl = if meta.context_length >= 1024 && meta.context_length % 1024 == 0 {
                                    format!("{}K", meta.context_length / 1024)
                                } else {
                                    meta.context_length.to_string()
                                };
                                theme::chip(ui, &crate::tf!("原生 ctx {}", ctx_lbl), th.text_weak);
                            }
                            if meta.head_count > 0 {
                                let r = theme::chip(
                                    ui,
                                    &format!("Q {} / KV {}", meta.head_count, meta.head_count_kv),
                                    th.text_weak,
                                );
                                if meta.key_length > 0 || meta.value_length > 0 {
                                    r.on_hover_text(format!(
                                        "head_dim K={} / V={}",
                                        meta.key_length,
                                        meta.value_length
                                    ));
                                }
                            }
                            let kv_per_k = meta.kv_bytes_per_token().saturating_mul(1024);
                            if kv_per_k > 0 {
                                let kv_str = fmt_bytes(kv_per_k);
                                theme::chip(ui, &crate::tf!("KV/1K ≈ {}", kv_str), th.text_weak).on_hover_text(
                                    crate::tf!(
                                        "F16 KV 缓存理论开销：每 1024 token 约 {}（量化 KV 如 Q8_0/Q4_0 可减半或更低）",
                                        kv_str
                                    ),
                                );
                            }
                            if meta.vocab_size > 0 {
                                let v_lbl = if meta.vocab_size >= 1000 {
                                    format!("{}K", (meta.vocab_size + 500) / 1000)
                                } else {
                                    meta.vocab_size.to_string()
                                };
                                theme::chip(ui, &crate::tf!("词表 {}", v_lbl), th.text_weak)
                                    .on_hover_text(crate::tf!("词表大小：{} tokens", fmt_num(meta.vocab_size)));
                            }
                            if meta.rope_freq_base > 0.0 {
                                let rope_lbl = if meta.rope_freq_base >= 1_000_000.0 {
                                    let m_val = meta.rope_freq_base / 1_000_000.0;
                                    if (m_val - m_val.round()).abs() < 0.01 {
                                        format!("RoPE {}M", m_val.round() as u64)
                                    } else {
                                        format!("RoPE {:.1}M", m_val)
                                    }
                                } else if meta.rope_freq_base >= 1_000.0 {
                                    let k_val = meta.rope_freq_base / 1_000.0;
                                    if (k_val - k_val.round()).abs() < 0.01 {
                                        format!("RoPE {}K", k_val.round() as u64)
                                    } else {
                                        format!("RoPE {:.1}K", k_val)
                                    }
                                } else {
                                    format!("RoPE {:.0}", meta.rope_freq_base)
                                };
                                theme::chip(ui, &rope_lbl, th.text_weak);
                            }
                            if meta.full_attention_interval > 1 {
                                theme::chip(
                                    ui,
                                    &crate::tf!("混合注意力 1/{}", meta.full_attention_interval),
                                    th.text_weak,
                                );
                            }
                            if meta.sliding_window > 0 {
                                let sw_lbl = if meta.sliding_window >= 1024 && meta.sliding_window % 1024 == 0 {
                                    format!("{}K", meta.sliding_window / 1024)
                                } else {
                                    meta.sliding_window.to_string()
                                };
                                theme::chip(ui, &crate::tf!("滑窗 {}", sw_lbl), th.text_weak);
                            }
                            if meta.expert_count > 0 {
                                let moe_lbl = if meta.expert_used_count > 0 {
                                    crate::tf!("MoE {}/{} 专家", meta.expert_used_count, meta.expert_count)
                                } else {
                                    crate::tf!("MoE {} 专家", meta.expert_count)
                                };
                                theme::chip(ui, &moe_lbl, th.text_weak);
                            }
                            if meta.tensor_count > 0 {
                                theme::chip(ui, &crate::tf!("{} 张量", meta.tensor_count), th.text_weak);
                            }
                            let tpl_lbl = if meta.has_chat_template {
                                i18n::t("内置聊天模板 ✓")
                            } else {
                                i18n::t("无内置模板")
                            };
                            let tpl_color = if meta.has_chat_template {
                                egui::Color32::from_rgb(80, 200, 120)
                            } else {
                                th.text_weak
                            };
                            theme::chip(ui, tpl_lbl, tpl_color);
                        });
                        let mut sub_parts: Vec<&str> = Vec::new();
                        if !meta.name.trim().is_empty() {
                            sub_parts.push(meta.name.trim());
                        }
                        if !meta.organization.trim().is_empty() {
                            sub_parts.push(meta.organization.trim());
                        }
                        if !meta.license.trim().is_empty() {
                            sub_parts.push(meta.license.trim());
                        }
                        if !sub_parts.is_empty() {
                            ui.label(
                                egui::RichText::new(sub_parts.join(" · "))
                                    .weak()
                                    .size(11.0),
                            );
                        }
                        if !meta.chat_template.is_empty() {
                            egui::CollapsingHeader::new(i18n::t("查看聊天模板"))
                                .id_salt(format!("chat_tpl_{}", m.name))
                                .default_open(false)
                                .show(ui, |ui| {
                                    if ui.small_button(i18n::t("复制模板")).clicked() {
                                        ui.ctx().copy_text(meta.chat_template.clone());
                                        self.set_msg(i18n::t("已复制聊天模板"), false);
                                    }
                                    egui::ScrollArea::vertical()
                                        .id_salt(format!("chat_tpl_scroll_{}", m.name))
                                        .max_height(140.0)
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(&meta.chat_template)
                                                    .monospace()
                                                    .size(11.0),
                                            );
                                        });
                                });
                        }
                    }
                }

                ui.add_space(10.0);

                let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                let action_busy = self.switch_busy.load(std::sync::atomic::Ordering::SeqCst);
                let tune_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst);
                let can_start = model_file_exists && (is_strata || !llama_dir.is_empty());
                ui.horizontal(|ui| {
                    if can_start
                        && !mactive
                        && ui
                            .add_enabled(!action_busy, egui::Button::new(i18n::t("▶ 启动")).min_size(egui::vec2(110.0, 40.0)))
                            .clicked()
                    {
                        self.spawn_model_start(ctx, llama_dir.clone(), m.clone());
                    }
                    if mactive
                        && ui
                            .add_enabled(!action_busy, egui::Button::new(i18n::t("停止")).min_size(egui::vec2(110.0, 40.0)))
                            .clicked()
                    {
                        self.spawn_model_stop(ctx, m.clone());
                    }
                    if ui
                        .add_enabled(mrunning, egui::Button::new(i18n::t("打开网页")).min_size(egui::vec2(110.0, 40.0)))
                        .clicked()
                    {
                        open_in_browser(&format!("http://127.0.0.1:{}/", mport));
                    }
                    if model_file_exists
                        && !llama_dir.is_empty()
                        && !is_strata
                        && ui
                            .add_enabled(!mactive && !tune_busy, egui::Button::new(i18n::t("自动调优")).min_size(egui::vec2(110.0, 40.0)))
                            .clicked()
                        && self.spawn_auto_tune(
                            ui.ctx(),
                            llama_dir.clone(),
                            m.path.clone(),
                            m.name.clone(),
                        ) {
                            self.set_msg(crate::tf!("正在对 {} 调优（约 1~3 分钟）…", m.name), false);
                        }
                    if action_busy || tune_busy {
                        ui.spinner();
                    }
                });

                if !model_file_exists && !mactive {
                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                    ui.add_space(6.0);
                    egui::Frame::none()
                        .fill(if th.dark {
                            egui::Color32::from_rgb(58, 24, 24)
                        } else {
                            egui::Color32::from_rgb(254, 226, 226)
                        })
                        .stroke(egui::Stroke::new(1.0_f32, theme::ERR))
                        .rounding(8.0)
                        .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(i18n::t(
                                        "⚠ 模型文件不存在（可能已被移动、删除或外接盘未挂载）",
                                    ))
                                    .size(12.0)
                                    .color(theme::ERR),
                                );
                                if ui
                                    .add_enabled(
                                        !picking,
                                        egui::Button::new(i18n::t("重新定位文件")).small(),
                                    )
                                    .clicked()
                                {
                                    let model_name = m.name.clone();
                                    self.spawn_picker(ui.ctx(), move || {
                                        BgUiResult::PickedModelRelocate {
                                            model_name,
                                            path: pick_gguf_file(),
                                        }
                                    });
                                }
                            });
                        });
                }

                if !mactive {
                    self.external_port_banner(ui, &mport);
                }
                ui.add_space(8.0);

                if self.tab == Tab::Tune {
                    self.model_tune_tab(ui, &m);
                } else if self.tab == Tab::Log {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(&mut self.log_show_launch, false, i18n::t("运行日志"));
                        ui.selectable_value(&mut self.log_show_launch, true, i18n::t("操作记录"));
                        ui.separator();
                        if !self.log_show_launch {
                            for (lvl, label) in [(0u8, i18n::t("全部")), (1u8, "WARN+"), (2u8, "ERROR")] {
                                if theme::pill(ui, label, self.log_level_filter == lvl).clicked() {
                                    self.log_level_filter = lvl;
                                }
                            }
                            ui.separator();
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut self.log_search)
                                .hint_text(i18n::t("搜索日志关键词…"))
                                .desired_width(145.0),
                        );
                        if !self.log_search.is_empty()
                            && ui
                                .small_button("×")
                                .on_hover_text(i18n::t("清空搜索"))
                                .clicked()
                        {
                            self.log_search.clear();
                        }
                        if theme::pill(ui, i18n::t("自动换行"), self.log_wrap).clicked() {
                            self.log_wrap = !self.log_wrap;
                        }
                        ui.separator();
                        if ui.button(i18n::t("刷新日志")).clicked() {
                            self.log_cache = script::read_model_log_tail(&m, 200);
                            self.log_gen = self.log_gen.wrapping_add(1);
                        }
                        if ui.button(i18n::t("复制全部")).clicked() {
                            let text = if self.log_show_launch {
                                let joined = self.launch_log.join("\n");
                                super::logs::filter_log_lines(&joined, 0, &self.log_search)
                            } else {
                                super::logs::filter_log_lines(
                                    &self.log_cache,
                                    self.log_level_filter,
                                    &self.log_search,
                                )
                            };
                            if text.trim().is_empty() {
                                self.set_msg(i18n::t("暂无可复制的日志内容"), false);
                            } else {
                                ui.ctx().copy_text(text);
                                self.set_msg(i18n::t("已复制全部日志"), false);
                            }
                        }
                        if ui.button(i18n::t("清空日志")).clicked() {
                            if script::clear_model_log(&m) {
                                self.log_cache.clear();
                                self.log_gen = self.log_gen.wrapping_add(1);
                                self.set_msg(i18n::t("日志已清空"), false);
                            } else {
                                self.set_msg(i18n::t("日志被占用，等模型停稳再清"), true);
                            }
                        }
                        let mlog = script::model_log_path_display(&m);
                        if !mlog.is_empty()
                            && ui
                                .small_button(i18n::t("打开所在位置"))
                                .on_hover_text(&mlog)
                                .clicked()
                        {
                            match script::reveal_file(std::path::Path::new(&mlog)) {
                                Ok(msg) => self.set_msg(msg, false),
                                Err(e) => self.set_msg(e, true),
                            }
                        }
                        ui.label(egui::RichText::new(i18n::t("日志文件")).weak());
                        ui.monospace(mlog);
                    });
                    // 用满剩余高度：日志短的时候也不会在下方留一大块空白
                    if self.log_show_launch {
                        if self.launch_log.is_empty() {
                            ui.label(egui::RichText::new(i18n::t("还没有启动记录")).weak());
                        } else {
                            let joined = self.launch_log.join("\n");
                            let filtered = super::logs::filter_log_lines(&joined, 0, &self.log_search);
                            let shown: &str = if filtered.is_empty() {
                                i18n::t("（当前筛选下没有匹配的日志行）")
                            } else {
                                filtered.as_str()
                            };
                            super::logs::show_log_scroll(ui, "model_log_launch", shown, self.log_wrap);
                        }
                    } else {
                        let filtered = super::logs::filter_log_lines(
                            &self.log_cache,
                            self.log_level_filter,
                            &self.log_search,
                        );
                        let text: &str = if self.log_cache.is_empty() {
                            i18n::t("（暂无日志，启动模型后写入）")
                        } else if filtered.is_empty() {
                            i18n::t("（当前筛选下没有匹配的日志行）")
                        } else {
                            filtered.as_str()
                        };
                        super::logs::show_log_scroll(ui, "model_log_live", text, self.log_wrap);
                    }
                } else if self.tab == Tab::Usage {
                    let strata_opt = if is_strata {
                        Some(UsageStrata::ModelPreset {
                            cache_id: format!("m:{}", m.name),
                            preset: script::strata_model_preset(&m),
                        })
                    } else {
                        None
                    };
                    self.usage_tab(ui, &mport, strata_opt);
                } else {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        // key 里带上生效参数与基础字段：调优/保存后变了就重新预填，
                        // 用户手动改输入框不会动 m，所以不会被打断。
                        let key = format!("m:{}", m.name);
                        if self.edit_key.as_deref() != Some(key.as_str()) {
                            self.edit_key = Some(key);
                            self.edit_path = m.path.clone();
                            self.edit_mmproj = m.mmproj.clone();
                            // 端口输入框预填模型自身配置的端口，避免把临时局域网共享端口写死进配置
                            self.edit_port = if m.port.is_empty() {
                                script::model_default_port(&m).to_string()
                            } else {
                                m.port.clone()
                            };
                            self.edit_note = m.note.clone();
                            self.edit_tags = m.tags.join(", ");
                            self.m_edit = m.params.clone();
                        }

                        // 接口地址（点击复制）
                        let api_url = format!("http://127.0.0.1:{}/v1", mport);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("接口地址")).weak());
                            if ui
                                .selectable_label(
                                    false,
                                    egui::RichText::new(&api_url)
                                        .color(egui::Color32::from_rgb(120, 170, 255)),
                                )
                                .on_hover_text(i18n::t("点击复制"))
                                .clicked()
                            {
                                ui.output_mut(|o| o.copied_text = api_url.clone());
                                self.set_msg(crate::tf!("已复制 {}", api_url), false);
                            }
                        });
                        if self.config.lan_share {
                            if let Some(ip) = self.lan_ips.first() {
                                let lp = self
                                    .lan_port_for(ScriptKind::Llama)
                                    .unwrap_or_else(|| mport.clone());
                                let lan_url = format!("http://{}:{}/v1", ip, lp);
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(i18n::t("局域网")).weak());
                                    if ui
                                        .selectable_label(
                                            false,
                                            egui::RichText::new(&lan_url)
                                                .color(egui::Color32::from_rgb(120, 170, 255)),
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
                        ui.horizontal(|ui| {
                            if ui.button(i18n::t("改名")).clicked() {
                                self.editing = Some(SelectedItem::Model(m.name.clone()));
                                self.editing_buf = m.name.clone();
                                self.edit_focus = true;
                                self.filter = Filter::All;
                            }
                            if ui.button(i18n::t("复制启动命令")).clicked() {
                                let strata_bin = self
                                    .strata_slot
                                    .lock()
                                    .ok()
                                    .and_then(|g| g.as_ref().map(|i| i.bin.clone()))
                                    .unwrap_or_default();
                                let lan_port = self.lan_port_for(ScriptKind::Llama);
                                let cmd = script::format_model_launch_command(
                                    &llama_dir,
                                    &strata_bin,
                                    &m,
                                    lan_port.as_deref(),
                                );
                                ui.output_mut(|o| o.copied_text = cmd);
                                self.set_msg(i18n::t("已复制完整启动命令"), false);
                            }
                            if ui
                                .button(i18n::t("导出为脚本"))
                                .on_hover_text(i18n::t("从模型库生成独立的 .bat/.sh 启动脚本（含完整元数据与参数）"))
                                .clicked()
                            {
                                self.export_model_script_action(&m);
                            }
                        });

                        ui.separator();

                        // 引擎选择：自动按 gguf 架构判断，也可以手动钉死
                        let mut engine_pick: Option<String> = None;
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("引擎")).weak());
                            let cur = m.engine.clone();
                            for (val, label) in
                                [("", i18n::t("自动")), ("llama", "llama.cpp"), ("strata", "Strata")]
                            {
                                if theme::pill(ui, label, cur == val).clicked() {
                                    engine_pick = Some(val.to_string());
                                }
                            }
                            let resolved = script::resolve_engine(&m);
                            let shown = if resolved == "strata" { "Strata" } else { "llama.cpp" };
                            let why = if m.engine.is_empty() {
                                if script::is_strata_file(&m.path) {
                                    crate::tf!("实际用 {}（.strata 格式）", shown)
                                } else if m.arch.is_empty() {
                                    crate::tf!("实际用 {}（架构未知）", shown)
                                } else {
                                    crate::tf!("实际用 {}（架构 {}）", shown, m.arch)
                                }
                            } else {
                                crate::tf!("已手动指定 {}", shown)
                            };
                            ui.label(egui::RichText::new(why).weak().size(11.0));
                        });
                        if let Some(v) = engine_pick {
                            if let Some(entry) =
                                self.model_store.models.iter_mut().find(|x| x.name == m.name)
                            {
                                entry.engine = v.clone();
                            }
                            if self.save_models() {
                                let shown = match v.as_str() {
                                    "llama" => "llama.cpp",
                                    "strata" => "Strata",
                                    _ => i18n::t("自动"),
                                };
                                self.set_msg(crate::tf!("{} 的引擎已设为 {}", m.name, shown), false);
                            }
                        }
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("端口")).weak());
                            ui.add(egui::TextEdit::singleline(&mut self.edit_port).desired_width(80.0));
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(i18n::t("模型路径")).weak());
                            let path_w = (ui.available_width() - 160.0).clamp(160.0, 440.0);
                            ui.add(egui::TextEdit::singleline(&mut self.edit_path).desired_width(path_w));
                            let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                            if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                let model_key = format!("m:{}", m.name);
                                self.spawn_picker(ui.ctx(), move || BgUiResult::PickedGgufForEdit {
                                    model_key,
                                    path: pick_gguf_file(),
                                });
                            }
                            let p_trim = self.edit_path.trim().to_string();
                            if ui
                                .add_enabled(!p_trim.is_empty(), egui::Button::new(i18n::t("打开所在位置")))
                                .clicked()
                            {
                                match script::reveal_file(std::path::Path::new(&p_trim)) {
                                    Ok(msg) => self.set_msg(msg, false),
                                    Err(e) => self.set_msg(e, true),
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("备注")).weak());
                            let note_w = ui.available_width().clamp(200.0, 430.0);
                            ui.add(
                                egui::TextEdit::multiline(&mut self.edit_note)
                                    .desired_rows(2)
                                    .desired_width(note_w),
                            );
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(i18n::t("视觉文件 (mmproj)")).weak())
                                .on_hover_text(i18n::t("可指定任意目录下的 .gguf / .strata 视觉投影文件，同目录视觉文件会自动发现"));
                            let mm_w = ui.available_width().clamp(180.0, 450.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut self.edit_mmproj)
                                    .desired_width(mm_w)
                                    .hint_text(i18n::t("可选，支持浏览任意目录下的 .gguf / .strata 视觉文件")),
                            );
                            let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                            if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                let model_name = m.name.clone();
                                self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForModel {
                                    model_name,
                                    path: pick_mmproj_file(),
                                });
                            }
                            if !self.edit_mmproj.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                                self.edit_mmproj.clear();
                            }
                            let sibling_mms = sibling_mmproj_cached(ui.ctx(), &self.edit_path);
                            if !sibling_mms.is_empty() {
                                let mut pick_sibling_mm: Option<String> = None;
                                ui.menu_button(i18n::t("快速切换视觉"), |ui| {
                                    for smp in &sibling_mms {
                                        let sname = std::path::Path::new(smp)
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or(smp.as_str());
                                        let active = self.edit_mmproj.trim() == smp.as_str();
                                        if ui.selectable_label(active, sname).clicked() {
                                            pick_sibling_mm = Some(smp.clone());
                                            ui.close_menu();
                                        }
                                    }
                                });
                                if let Some(smp) = pick_sibling_mm {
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
                                        let fname = std::path::Path::new(&smp)
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or(&smp);
                                        self.set_msg(crate::tf!("已切换视觉文件：{}", fname), false);
                                    }
                                }
                            }
                        });
                        let mm_check = self.edit_mmproj.trim().to_string();
                        if !mm_check.is_empty() && !file_exists_cached(&mm_check) {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(
                                    theme::ERR,
                                    i18n::t("⚠ 视觉文件不存在（可能已被移动或删除）"),
                                );
                                if ui.small_button(i18n::t("清理失效视觉")).clicked() {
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
                                        self.set_msg(i18n::t("已清理失效视觉文件引用"), false);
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
                                let sh_w = ui.available_width().clamp(180.0, 430.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.shard)
                                        .desired_width(sh_w)
                                        .hint_text(i18n::t("可选，如 ngram/*-ngram-*.gguf")),
                                );
                                if ui.add_enabled(!picking_sh, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                    let model_name = m.name.clone();
                                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedShardForModel {
                                        model_name,
                                        path: pick_mmproj_file(),
                                    });
                                }
                                if ui
                                    .button(i18n::t("自动扫描"))
                                    .on_hover_text(i18n::t("扫描模型同目录及 ngram/ 子目录自动填入 --shard 与视觉文件"))
                                    .clicked()
                                {
                                    let comps = script::find_model_companions(&self.edit_path);
                                    let mut found_any = false;
                                    if let Some(v) = comps.ngram {
                                        invalidate_file_exists_cache(&self.m_edit.shard);
                                        invalidate_file_exists_cache(&v);
                                        self.m_edit.shard = v.clone();
                                        if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
                                            entry.params.shard = v;
                                        }
                                        found_any = true;
                                    }
                                    if self.edit_mmproj.trim().is_empty() {
                                        if let Some(mm) = script::find_mmproj(&self.edit_path) {
                                            invalidate_file_exists_cache(&mm);
                                            self.edit_mmproj = mm.clone();
                                            if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
                                                entry.mmproj = mm;
                                            }
                                            found_any = true;
                                        }
                                    }
                                    if found_any {
                                        self.save_models();
                                        self.set_msg(i18n::t("已自动扫描并绑定伴随文件"), false);
                                    } else {
                                        self.set_msg(i18n::t("未发现可自动绑定的 ngram / 视觉文件"), false);
                                    }
                                }
                                if !self.m_edit.shard.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                                    self.m_edit.shard.clear();
                                }
                            });
                            let sh_check = self.m_edit.shard.trim().to_string();
                            if !sh_check.is_empty() && !file_exists_cached(&sh_check) {
                                ui.colored_label(
                                    theme::ERR,
                                    i18n::t("⚠ 伴随文件不存在（可能已被移动或删除）"),
                                );
                            }
                            if let Some(st) = model_shard_status_cached(ui.ctx(), &m.path) {
                                if !st.missing.is_empty() {
                                    let has_ext_sh = model_has_external_shard(&m) || !sh_check.is_empty();
                                    if st.missing.len() == 1 && has_ext_sh {
                                        ui.horizontal_wrapped(|ui| {
                                            theme::chip(
                                                ui,
                                                i18n::t("--shard 已挂载 ✓"),
                                                egui::Color32::from_rgb(70, 200, 120),
                                            );
                                            ui.label(
                                                egui::RichText::new(i18n::t(
                                                    "已用 --shard 替代缺失分片，无需手动硬链接 00002",
                                                ))
                                                .weak()
                                                .size(11.5),
                                            );
                                        });
                                    } else if st.missing.len() == 1 {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.colored_label(
                                                theme::WARN,
                                                crate::tf!(
                                                    "⚠ 缺少分片 {}：若为 Qwen4 N-gram 等外部伴随分片，可直接指定 --shard，无需硬链接",
                                                    format_missing_shards(&st.missing)
                                                ),
                                            );
                                            if ui
                                                .add_enabled(!picking_sh, egui::Button::new(i18n::t("指定 --shard…")).small())
                                                .clicked()
                                            {
                                                let model_name = m.name.clone();
                                                self.spawn_picker(ui.ctx(), move || {
                                                    BgUiResult::PickedShardForModel {
                                                        model_name,
                                                        path: pick_mmproj_file(),
                                                    }
                                                });
                                            }
                                        });
                                    } else {
                                        ui.colored_label(
                                            theme::ERR,
                                            crate::tf!(
                                                "⚠ 缺少分片：{}（{}/{}）",
                                                format_missing_shards(&st.missing),
                                                st.present,
                                                st.total
                                            ),
                                        );
                                    }
                                }
                            }
                        }

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("自定义标签")).weak());
                            let tags_w = ui.available_width().clamp(200.0, 430.0);
                            ui.add(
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
                                    let ok_col = egui::Color32::from_rgb(70, 200, 120);
                                    if let Some(p) = &comps.ple_gguf {
                                        theme::chip(ui, "PLE ✓", ok_col).on_hover_text(p);
                                        if is_strata && self.m_edit.ple_gguf.trim().is_empty()
                                            && ui.small_button(i18n::t("写入 --ple-gguf")).clicked()
                                        {
                                            self.m_edit.ple_gguf = p.clone();
                                            self.set_msg(i18n::t("已填入 --ple-gguf（点「保存修改」生效）"), false);
                                        } else if !is_strata && self.m_edit.shard.trim().is_empty()
                                            && ui.small_button(i18n::t("设为 --shard")).clicked()
                                        {
                                            self.m_edit.shard = p.clone();
                                            self.set_msg(i18n::t("已填入 --shard（点「保存修改」生效）"), false);
                                        }
                                    }
                                    if let Some(p) = &comps.mtp {
                                        theme::chip(ui, "MTP ✓", ok_col).on_hover_text(p);
                                    }
                                    if let Some(p) = &comps.ngram {
                                        theme::chip(ui, "N-gram ✓", ok_col).on_hover_text(p);
                                        if is_strata && self.m_edit.ngram.trim().is_empty()
                                            && ui.small_button(i18n::t("写入 --ngram")).clicked()
                                        {
                                            self.m_edit.ngram = p.clone();
                                            self.set_msg(i18n::t("已填入 --ngram（点「保存修改」生效）"), false);
                                        } else if !is_strata && self.m_edit.shard.trim().is_empty()
                                            && ui.small_button(i18n::t("设为 --shard")).clicked()
                                        {
                                            self.m_edit.shard = p.clone();
                                            self.set_msg(i18n::t("已填入 --shard（点「保存修改」生效）"), false);
                                        }
                                    }
                                    if let Some(p) = &comps.tokenizer {
                                        theme::chip(ui, "Tokenizer ✓", ok_col).on_hover_text(p);
                                    }
                                });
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
                            }
                        });
                        if let Some((pname, mut pparams)) = copy_from_peer {
                            // 保留当前模型自身的伴随文件路径，避免跨模型串用 --shard / --ple-gguf / --ngram
                            pparams.shard = self.m_edit.shard.clone();
                            pparams.ple_gguf = self.m_edit.ple_gguf.clone();
                            pparams.ngram = self.m_edit.ngram.clone();
                            self.m_edit = pparams;
                            self.set_msg(
                                crate::tf!("已从 {} 复制参数到编辑区（点「保存修改」生效）", pname),
                                false,
                            );
                        }
                        if self.custom_presets_bar(ui, if is_strata { "strata" } else { "llama" }) {
                            if let Some(entry) =
                                self.model_store.models.iter_mut().find(|x| x.name == m.name)
                            {
                                entry.params = self.m_edit.clone();
                            }
                            self.save_models();
                        }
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
                                    i18n::t("如 --jinja --temp 0.7 --no-mmap\n可以换行写，也可以一次填很多个")
                                }),
                        );
                        ui.label(
                            egui::RichText::new(if is_strata {
                                i18n::t("整段原样追加到 strata launch 命令行最后；换行当空格处理")
                            } else {
                                i18n::t(
                                    "整段原样追加到 llama-server 命令行最后；换行当空格处理，后面的参数覆盖前面的",
                                )
                            })
                            .weak()
                            .size(11.0),
                        );

                        ui.add_space(8.0);
                        if ui.button(i18n::t("保存修改")).clicked() {
                            let np = self.edit_port.trim().to_string();
                            let port_ok = np.is_empty() || np.parse::<u16>().is_ok_and(|n| n > 0);
                            if !port_ok {
                                self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                            } else {
                                let npath = self.edit_path.trim().to_string();
                                let nmmproj = self.edit_mmproj.trim().to_string();
                                let nnote = self.edit_note.clone();
                                self.m_edit.shard = self.m_edit.shard.trim().to_string();
                                self.m_edit.ple_gguf = self.m_edit.ple_gguf.trim().to_string();
                                self.m_edit.ngram = self.m_edit.ngram.trim().to_string();
                                let nparams = self.m_edit.clone();
                                if let Some(entry) =
                                    self.model_store.models.iter_mut().find(|x| x.name == m.name)
                                {
                                    let path_changed = entry.path != npath;
                                    let mmproj_edited = entry.mmproj != nmmproj;
                                    let old_path = entry.path.clone();
                                    let old_mmproj = entry.mmproj.clone();
                                    entry.port = np.clone();
                                    entry.path = npath.clone();
                                    entry.mmproj = nmmproj.clone();
                                    entry.note = nnote.clone();
                                    entry.tags = super::library::parse_tags_input(&self.edit_tags);
                                    // m_edit 完整承载当前参数（含调参页开关与「复制参数自…」导入的值）
                                    entry.params = nparams;
                                    if mmproj_edited {
                                        invalidate_file_exists_cache(&old_mmproj);
                                        invalidate_file_exists_cache(&nmmproj);
                                    }
                                    if path_changed {
                                        invalidate_model_file_status_cache(&old_path);
                                        invalidate_model_file_status_cache(&npath);
                                        let fsz = total_model_file_size(std::path::Path::new(&npath));
                                        if fsz > 0 {
                                            entry.file_size = fsz;
                                        }
                                        let is_strata_ext = script::is_strata_file(&npath);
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
                                                entry.mmproj = mm;
                                            }
                                        }
                                    }
                                }
                                if self.save_models() {
                                    self.edit_key = None;
                                    self.set_msg(crate::tf!("{} 已保存", m.name), false);
                                }
                            }
                        }
                        if mrunning {
                            let strata_opt = if is_strata {
                                Some(UsageStrata::ModelPreset {
                                    cache_id: format!("m:{}", m.name),
                                    preset: script::strata_model_preset(&m),
                                })
                            } else {
                                None
                            };
                            let qkey = format!("m:{}", m.name);
                            self.quick_chat_drawer(ui, &qkey, &mport, strata_opt);
                        }
                    });
                }
            } else {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        let t = theme::Theme::from_ctx(ui.ctx());
                        ui.label(egui::RichText::new("").size(38.0).color(t.text_weak));
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new(i18n::t("从左侧选一个模型或脚本"))
                                .size(14.0)
                                .color(t.text_weak),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(i18n::t("双击条目可以原地改名"))
                                .size(12.0)
                                .color(t.text_weak),
                        );
                    });
                });
            }

            if let Some(target_path) = switch_to {
                if let Some(idx) = self.scripts.iter().position(|x| x.path == target_path) {
                    if let Some(reason) = check_script_health(&self.scripts[idx].path, self.scripts[idx].kind) {
                        invalidate_script_health_cache(&self.scripts[idx].path);
                        self.set_msg(crate::tf!("启动失败：{}", reason), true);
                    } else if self
                        .switch_busy
                        .swap(true, std::sync::atomic::Ordering::SeqCst)
                    {
                        self.set_msg(i18n::t("正在切换模型，请稍候…"), false);
                    } else {
                        let target = self.scripts[idx].clone();
                        let tpath = target.path.clone();
                        let tkey = script::script_key(&target);
                        let all_scripts = self.scripts.clone();
                        let active_models = running_models_now.clone();
                        let paths = switch_paths.clone().unwrap_or_default();
                        let lan_port = self.lan_port_for(target.kind);
                        let busy = self.switch_busy.clone();
                        let slot = self.switch_result.clone();
                        let ctx2 = ctx.clone();
                        self.set_msg(crate::tf!("正在切换到 {}…", target.name), false);
                        std::thread::spawn(move || {
                            let _guard = proc::BusyGuard::new(busy);
                            // 先把其它正在跑或加载中的脚本与直启模型全部收掉（真正释放显存/端口）
                            let mut killed = false;
                            let mut stopped_keys: Vec<String> = Vec::new();
                            for o in all_scripts
                                .iter()
                                .filter(|x| (x.running || x.loading) && x.path != tpath)
                            {
                                let _ = script::stop_script(o);
                                stopped_keys.push(script::script_key(o));
                                killed = true;
                            }
                            for m in &active_models {
                                let _ = script::stop_llama_direct(m);
                                killed = true;
                            }
                            script::kill_owned_model_pids();
                            if killed {
                                std::thread::sleep(std::time::Duration::from_millis(900));
                            }
                            let res = script::start_script(
                                &target,
                                &all_scripts,
                                &paths,
                                lan_port.as_deref(),
                            );
                            let failed = res.is_err();
                            let msg = res.unwrap_or_else(|e| e);
                            if let Ok(mut g) = slot.lock() {
                                *g = Some(BgActionResult::StartScript {
                                    tkey,
                                    stopped: stopped_keys,
                                    msg,
                                    failed,
                                });
                            }
                            ctx2.request_repaint();
                        });
                    }
                }
            }
            if let Some((msg, err)) = action {
                self.launch_log.push(msg.clone());
                if self.launch_log.len() > 200 {
                    self.launch_log.drain(..50);
                }
                self.set_msg(msg, err);
            }
        });

        // 全局拖拽导入：支持 .gguf / .strata 模型文件（或文件夹）以及 Strata 运行配置 .json
        let raw_dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !raw_dropped.is_empty() {
            let mut strata_jsons: Vec<std::path::PathBuf> = Vec::new();
            let mut other_paths: Vec<std::path::PathBuf> = Vec::new();
            for p in raw_dropped {
                if script::is_strata_json_config(&p) {
                    strata_jsons.push(p);
                } else {
                    other_paths.push(p);
                }
            }
            let mut imported_strata: Vec<std::path::PathBuf> = Vec::new();
            let mut strata_err: Option<String> = None;
            for jp in strata_jsons {
                match script::import_strata_json_config(&jp, &self.scripts, &self.config.strata_path) {
                    Ok(dst) => {
                        imported_strata.push(dst);
                        self.refresh();
                    }
                    Err(e) => strata_err = Some(e),
                }
            }
            if let Some(last) = imported_strata.last().cloned() {
                let fname = last
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                self.selected = Some(SelectedItem::Script(last));
                self.tab = Tab::Tune;
                self.strata_meta_path = None;
                self.strata_params_num = None;
                self.set_msg(crate::tf!("已导入 Strata 配置：{}", fname), false);
            }
            if !other_paths.is_empty() {
                self.spawn_import_scan(ctx, other_paths, false);
            } else if imported_strata.is_empty() {
                if let Some(e) = strata_err {
                    self.set_msg(e, true);
                } else {
                    self.set_msg(
                        i18n::t("仅支持拖入 .gguf / .strata 模型文件（或文件夹）及 Strata 配置文件 (.json)"),
                        true,
                    );
                }
            }
        }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("model_drop_overlay"),
            ));
            painter.rect_filled(
                screen,
                egui::Rounding::ZERO,
                egui::Color32::from_rgba_unmultiplied(12, 16, 24, 185),
            );
            painter.rect_stroke(
                screen.shrink(28.0),
                egui::Rounding::same(14.0),
                egui::Stroke::new(2.0_f32, theme::ACCENT),
            );
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                i18n::t("松开即可导入（支持 .gguf / .strata 模型与 Strata .json 配置）"),
                egui::FontId::proportional(20.0),
                egui::Color32::WHITE,
            );
        }
    }
}

impl App {
    /// 将模型库条目一键导出为独立可运行的 `.bat` / `.sh` 脚本（含完整 `@kind`/`@name`/`@port`/`@note` 元数据与参数）。
    pub(crate) fn export_model_script_action(&mut self, m: &LlamaModel) {
        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
        let strata_bin = self
            .strata_slot
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|i| i.bin.clone()))
            .unwrap_or_default();
        match script::export_model_to_script(&llama_dir, &strata_bin, m) {
            Ok(dst) => {
                let fname = dst
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                self.selected = Some(SelectedItem::Script(dst));
                self.tab = Tab::Detail;
                self.refresh();
                self.set_msg(crate::tf!("已导出为独立脚本：{}", fname), false);
            }
            Err(e) => self.set_msg(e, true),
        }
    }

    /// 当目标端口正被未纳入本启动器管理的外部进程占用时，在详情页展示告警横幅；
    /// 若该外部进程是带 `--config <path.json>` 的 Strata 实例且文件存在，提供一键导入按钮。
    fn external_port_banner(&mut self, ui: &mut egui::Ui, port: &str) {
        let port = port.trim();
        if port.is_empty() {
            return;
        }
        let managed_on_port = self
            .scripts
            .iter()
            .any(|x| (x.running || x.loading) && x.port.trim() == port)
            || self
                .model_states
                .values()
                .any(|(r, l, p)| (*r || *l) && p.trim() == port);
        if managed_on_port {
            return;
        }
        let procs = self.procs_now();
        let Some(occ) = script::external_port_info(port, &procs) else {
            return;
        };
        let th = theme::Theme::from_ctx(ui.ctx());
        let banner_text = if occ.name.is_empty() {
            crate::tf!("⚠ 端口 {} 正被外部进程占用（PID {}）", port, occ.pid)
        } else {
            crate::tf!(
                "⚠ 端口 {} 正被外部进程占用（{} · PID {}）",
                port,
                occ.name,
                occ.pid
            )
        };
        let mut import_cfg: Option<std::path::PathBuf> = None;
        let mut kill_pid_now: Option<u32> = None;
        let confirming = self.confirm_kill_pid.is_some_and(|(p, t)| {
            p == occ.pid && t.elapsed() < std::time::Duration::from_secs(6)
        });
        if self
            .confirm_kill_pid
            .is_some_and(|(_, t)| t.elapsed() >= std::time::Duration::from_secs(6))
        {
            self.confirm_kill_pid = None;
        }
        let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
        ui.add_space(6.0);
        egui::Frame::none()
            .fill(if th.dark {
                egui::Color32::from_rgb(56, 42, 18)
            } else {
                egui::Color32::from_rgb(254, 243, 199)
            })
            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(230, 180, 60)))
            .rounding(8.0)
            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(banner_text)
                            .size(12.0)
                            .color(if th.dark {
                                egui::Color32::from_rgb(252, 211, 77)
                            } else {
                                egui::Color32::from_rgb(146, 64, 14)
                            }),
                    );
                    if let Some(cfg_path) = occ.strata_config.as_ref() {
                        let pstr = cfg_path.display().to_string();
                        if file_exists_cached(&pstr)
                            && ui
                                .small_button(i18n::t("导入该 Strata 配置"))
                                .on_hover_text(&pstr)
                                .clicked()
                        {
                            import_cfg = Some(cfg_path.clone());
                        }
                    }
                    let kill_btn = if confirming {
                        egui::Button::new(
                            egui::RichText::new(crate::tf!("确认结束 PID {}？", occ.pid))
                                .color(theme::ERR)
                                .strong(),
                        )
                        .small()
                    } else {
                        egui::Button::new(i18n::t("结束进程")).small()
                    };
                    if ui
                        .add_enabled(!bg_busy, kill_btn)
                        .on_hover_text(i18n::t("连续点击两次以结束占用该端口的外部进程树"))
                        .clicked()
                    {
                        if confirming {
                            kill_pid_now = Some(occ.pid);
                        } else {
                            self.confirm_kill_pid = Some((occ.pid, std::time::Instant::now()));
                        }
                    }
                });
            });
        if let Some(pid) = kill_pid_now {
            let port_owned = port.to_string();
            if self.spawn_bg_ui(ui.ctx(), move || {
                script::kill_pid_tree(pid);
                script::invalidate_port_cache();
                BgUiResult::KilledExternalPid {
                    pid,
                    port: port_owned,
                }
            }) {
                self.confirm_kill_pid = None;
                self.set_msg(crate::tf!("正在结束进程 PID {}…", pid), false);
            }
        }
        if let Some(cfg_path) = import_cfg {
            match script::import_strata_json_config(
                &cfg_path,
                &self.scripts,
                &self.config.strata_path,
            ) {
                Ok(dst) => {
                    let fname = dst
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_string();
                    self.selected = Some(SelectedItem::Script(dst));
                    self.tab = Tab::Detail;
                    self.strata_meta_path = None;
                    self.strata_params_num = None;
                    self.set_msg(crate::tf!("已导入 Strata 配置：{}", fname), false);
                    self.refresh();
                }
                Err(e) => self.set_msg(e, true),
            }
        }
    }

    /// 内置轻量「快速测试对话」抽屉：对运行中的 OpenAI 兼容端点发一条短请求，验收推理、耗时与速度。
    fn quick_chat_drawer(
        &mut self,
        ui: &mut egui::Ui,
        target_key: &str,
        port: &str,
        strata_target: Option<UsageStrata>,
    ) {
        ui.add_space(6.0);
        ui.separator();
        let mut send_now = false;
        let mut clear_res = false;
        let mut copy_reply: Option<String> = None;
        egui::CollapsingHeader::new(i18n::t("快速测试对话"))
            .id_salt(format!("quick_chat_{}", target_key))
            .default_open(false)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(i18n::t(
                        "向当前运行中的 /v1/chat/completions 发一条轻量请求，快速验收推理是否正常（无需打开外部客户端）",
                    ))
                    .weak()
                    .size(11.0),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("max_tokens").weak().size(11.0));
                    for n in [64u32, 128, 256] {
                        if theme::pill(ui, &n.to_string(), self.quick_chat_max_tokens == n).clicked() {
                            self.quick_chat_max_tokens = n;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.quick_chat_prompt)
                            .desired_width((ui.available_width() - 100.0).clamp(160.0, 420.0))
                            .hint_text(i18n::t("输入一句测试提示词…")),
                    );
                    let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let can_send = !self.quick_chat_busy && !self.quick_chat_prompt.trim().is_empty();
                    if ui.add_enabled(can_send, egui::Button::new(i18n::t("发送测试"))).clicked()
                        || (enter && can_send)
                    {
                        send_now = true;
                    }
                    if self.quick_chat_busy {
                        ui.spinner();
                    }
                });
                if let Some((rk, res)) = &self.quick_chat_result {
                    if rk == target_key {
                        ui.add_space(4.0);
                        match res {
                            Ok(rep) => {
                                let meta = if let Some(tps) = rep.tps {
                                    crate::tf!(
                                        "耗时 {} ms · 输出 {} tokens · {} t/s",
                                        rep.elapsed_ms,
                                        rep.completion_tokens,
                                        format!("{:.1}", tps)
                                    )
                                } else if rep.completion_tokens > 0 {
                                    crate::tf!(
                                        "耗时 {} ms · 输出 {} tokens",
                                        rep.elapsed_ms,
                                        rep.completion_tokens
                                    )
                                } else {
                                    crate::tf!("耗时 {} ms", rep.elapsed_ms)
                                };
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(egui::Color32::from_rgb(70, 200, 120), meta);
                                    if !rep.content.trim().is_empty()
                                        && ui.small_button(i18n::t("复制回复")).clicked()
                                    {
                                        copy_reply = Some(rep.content.trim().to_string());
                                    }
                                    if ui.small_button(i18n::t("清空")).clicked() {
                                        clear_res = true;
                                    }
                                });
                                if !rep.reasoning.trim().is_empty() {
                                    egui::CollapsingHeader::new(i18n::t("思考过程"))
                                        .id_salt(format!("quick_chat_reason_{}", target_key))
                                        .default_open(false)
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(rep.reasoning.trim())
                                                    .weak()
                                                    .size(11.5),
                                            );
                                        });
                                }
                                let reply_txt = if rep.content.trim().is_empty() {
                                    i18n::t("（无正文输出）")
                                } else {
                                    rep.content.trim()
                                };
                                ui.label(reply_txt);
                            }
                            Err(err) => {
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(theme::ERR, err);
                                    if ui.small_button(i18n::t("清空")).clicked() {
                                        clear_res = true;
                                    }
                                });
                            }
                        }
                    }
                }
            });
        if let Some(txt) = copy_reply {
            ui.ctx().copy_text(txt);
            self.set_msg(i18n::t("已复制测试回复"), false);
        }
        if clear_res {
            self.quick_chat_result = None;
        }
        if send_now && !self.quick_chat_busy {
            self.quick_chat_busy = true;
            let prompt = self.quick_chat_prompt.trim().to_string();
            let max_tok = self.quick_chat_max_tokens;
            let port_owned = port.to_string();
            let tk = target_key.to_string();
            let results = self.bg_ui_results.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let bearer = match strata_target {
                    Some(UsageStrata::Script(sc)) => script::resolve_strata_api_key(&sc),
                    Some(UsageStrata::ModelPreset { cache_id, preset }) => {
                        script::resolve_strata_preset_key(&cache_id, &preset)
                    }
                    None => None,
                };
                let res = script::quick_chat_test(&port_owned, &prompt, bearer.as_deref(), max_tok);
                if let Ok(mut g) = results.lock() {
                    g.push(BgUiResult::QuickChatDone {
                        target_key: tk,
                        res,
                    });
                }
                ctx.request_repaint();
            });
        }
    }

    /// 从 llama.cpp / Strata 脚本一键提取主模型、伴随文件与调优参数，转入模型库。
    fn import_script_to_model_store(&mut self, s: &ModelScript) {
        let content = s.read_content();
        let cfg_path = s
            .path
            .parent()
            .and_then(|d| script::strata_run_config_path(&content, d));
        let model_path = script::extract_model_path_in(&content, s.path.parent()).or_else(|| {
            cfg_path.as_deref().and_then(|cp| {
                script::load_strata_config_companions(cp)
                    .into_iter()
                    .find(|(lbl, _, _)| lbl == "模型" || lbl == "主模型")
                    .map(|(_, p, _)| p)
            })
        });
        let Some(mpath) = model_path.filter(|p| !p.trim().is_empty()) else {
            self.set_msg(i18n::t("脚本中未找到主模型文件路径，无法转入模型库"), true);
            return;
        };
        let is_strata = s.kind == ScriptKind::Strata;
        let mut mmproj = String::new();
        let params = if is_strata {
            let sp = cfg_path
                .as_deref()
                .and_then(script::load_strata_params_from_config)
                .unwrap_or_else(|| script::StrataTuneParams::from_content(&content));
            let mut ple_gguf = String::new();
            let mut ngram = String::new();
            if let Some(cp) = &cfg_path {
                if let Some(ex) = script::load_strata_extra_from_config(cp) {
                    ple_gguf = ex.ple_gguf;
                    ngram = ex.ngram;
                }
                if let Some(vc) = script::load_strata_vision_from_config(cp) {
                    mmproj = vc.mmproj;
                }
            }
            model_store::ModelParams {
                ctx: sp.context,
                parallel: sp.parallel,
                kv: sp.kv,
                drafting: sp.drafting,
                draft: sp.draft,
                draft_vocab: sp.draft_vocab,
                mtp: sp.mtp,
                split_engine: sp.split_engine,
                gpu: sp.gpu,
                kv_offload: sp.kv_offload,
                kv_resident: sp.kv_resident,
                idle_unload: sp.idle_unload,
                turbo: sp.turbo,
                fast_kernels: sp.fast_kernels,
                deterministic: sp.deterministic,
                kv_prealloc: sp.kv_prealloc,
                lazy_load: sp.lazy_load,
                no_api_key: sp.no_api_key,
                tune_allow_small: sp.tune_allow_small,
                ple_gguf,
                ngram,
                ..Default::default()
            }
        } else {
            let tp = TuneParams::from_content_in(&content, s.path.parent());
            if tp.vision != "off" {
                mmproj = tp.mmproj;
            }
            model_store::ModelParams {
                ctx: tp.ctx,
                kv: tp.kv,
                fa: tp.fa,
                ngl: tp.ngl,
                threads: tp.threads,
                batch: tp.batch,
                ubatch: tp.ubatch,
                parallel: tp.parallel,
                n_cpu_moe: tp.n_cpu_moe,
                fit: tp.fit,
                fit_target: tp.fit_target,
                fit_ctx: tp.fit_ctx,
                cache_ram: tp.cache_ram,
                cache_reuse: tp.cache_reuse,
                kv_unified: tp.kv_unified,
                context_shift: tp.context_shift,
                split_mode: tp.split_mode,
                main_gpu: tp.main_gpu,
                api_key: tp.api_key,
                reasoning: tp.think,
                reasoning_format: tp.reasoning_format,
                reasoning_budget: tp.reasoning_budget,
                reasoning_effort: tp.reasoning_effort,
                shard: tp.shard,
                spec_type: tp.spec_type,
                spec_draft_n_max: tp.spec_draft_n_max,
                jinja: tp.jinja,
                no_mmap: tp.no_mmap,
                mlock: tp.mlock,
                no_warmup: tp.no_warmup,
                ..Default::default()
            }
        };
        let base_name = if s.name.trim().is_empty() {
            std::path::Path::new(&mpath)
                .file_stem()
                .and_then(|x| x.to_str())
                .unwrap_or("Model")
                .to_string()
        } else {
            s.name.trim().to_string()
        };
        let mut name = base_name.clone();
        let mut suffix = 2u32;
        while self.model_store.models.iter().any(|x| x.name == name) {
            name = format!("{} ({})", base_name, suffix);
            suffix += 1;
        }
        let file_size = total_model_file_size(std::path::Path::new(&mpath));
        let arch = if script::is_strata_file(&mpath) {
            String::new()
        } else {
            script::read_gguf_meta(&mpath)
                .map(|g| g.arch)
                .unwrap_or_default()
        };
        let note = script::read_meta(&s.path, "@note").unwrap_or_default();
        let model = model_store::LlamaModel {
            name: name.clone(),
            path: mpath,
            mmproj,
            port: s.port.clone(),
            params,
            tuned: Default::default(),
            note,
            engine: if is_strata { "strata".into() } else { "llama".into() },
            arch,
            pinned: false,
            last_used: 0,
            file_size,
            tags: Vec::new(),
        };
        self.model_store.upsert(model);
        if self.save_models() {
            self.selected = Some(SelectedItem::Model(name.clone()));
            self.edit_key = None;
            self.tab = Tab::Detail;
            self.set_msg(crate::tf!("已将「{}」转入模型库", name), false);
        }
    }
}

