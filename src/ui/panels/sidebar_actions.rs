//! 侧边栏右键菜单、启停、收藏、标签、删除与双击改名动作处理。

use crate::*;

pub(super) struct SidebarActions {
    pub(super) delete_target: Option<SelectedItem>,
    pub(super) batch_delete: bool,
    pub(super) reveal_target: Option<std::path::PathBuf>,
    pub(super) open_editor_target: Option<std::path::PathBuf>,
    pub(super) copy_url_target: Option<String>,
    pub(super) copy_cmd_script: Option<std::path::PathBuf>,
    pub(super) copy_cmd_model: Option<String>,
    pub(super) ctx_export_model: Option<String>,
    pub(super) ctx_start_script: Option<std::path::PathBuf>,
    pub(super) ctx_stop_script: Option<std::path::PathBuf>,
    pub(super) ctx_start_model: Option<String>,
    pub(super) ctx_stop_model: Option<String>,
    pub(super) ctx_pin_model: Option<String>,
    pub(super) ctx_toggle_tag_model: Option<(String, String)>,
    pub(super) ctx_relocate_model: Option<String>,
    pub(super) ctx_tune_model: Option<String>,
    pub(super) ctx_log_model: Option<String>,
    pub(super) to_select: Option<SelectedItem>,
    pub(super) commit_edit: Option<SelectedItem>,
    pub(super) side_llama_dir: String,
}

impl App {
    pub(super) fn handle_sidebar_actions(&mut self, ctx: &egui::Context, act: SidebarActions) {
        let SidebarActions {
            delete_target,
            batch_delete,
            reveal_target,
            open_editor_target,
            copy_url_target,
            copy_cmd_script,
            copy_cmd_model,
            ctx_export_model,
            ctx_start_script,
            ctx_stop_script,
            ctx_start_model,
            ctx_stop_model,
            ctx_pin_model,
            ctx_toggle_tag_model,
            ctx_relocate_model,
            ctx_tune_model,
            ctx_log_model,
            to_select,
            commit_edit,
            side_llama_dir,
        } = act;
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
                let strata_bin = self.strata_bin_cached();
                let eff_strata = script::resolve_engine(m) == "strata"
                    && !script::can_fallback_strata_to_llama(m, &strata_bin, &side_llama_dir);
                let model_kind = if eff_strata {
                    ScriptKind::Strata
                } else {
                    ScriptKind::Llama
                };
                let lan_port = self.lan_port_for(model_kind);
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
                } else if self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_running
                    || self.engine_job.running
                {
                    self.set_msg(i18n::t("正在执行调优或压测，请稍候再启动模型"), true);
                } else if !self.switch_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    let tkey = script::script_key(&s);
                    let group = script::kind_group(s.kind);
                    if group == 0 {
                        self.router.clear_active();
                        *self
                            .llama_stats_cache
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = None;
                    }
                    let residents = self.config.router_resident_models.clone();
                    let mut stopped_keys: Vec<String> = self
                        .scripts
                        .iter()
                        .filter(|o| {
                            let ok = script::script_key(o);
                            ok != tkey
                                && (o.running || o.loading || self.launching.contains(&ok))
                                && script::kind_group(o.kind) == group
                        })
                        .map(script::script_key)
                        .collect();
                    if group == 0 {
                        for om in &self.model_store.models {
                            if residents.iter().any(|r| r.eq_ignore_ascii_case(&om.name)) {
                                continue;
                            }
                            let mk = format!("m:{}", om.name);
                            let (r, l, _) = self.model_state(om);
                            if r || l || self.launching.contains(&mk) {
                                stopped_keys.push(mk);
                            }
                        }
                    }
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
                    let no = format!("{}{}", script::no_prefix(s.kind), s.num);
                    self.set_msg(crate::tf!("正在启动 {} 号…", no), false);
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(busy);
                        let res = script::start_script_keeping(
                            &s,
                            &all_scripts,
                            &paths2,
                            lan_port.as_deref(),
                            &residents,
                        );
                        let failed = res.is_err();
                        let msg = res.unwrap_or_else(|e| e);
                        *slot.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(BgActionResult::StartScript {
                                tkey,
                                stopped: stopped_keys,
                                msg,
                                failed,
                            });
                        ctx2.request_repaint();
                    });
                }
            }
        }
        if let Some(sp) = ctx_stop_script {
            if let Some(s) = self.scripts.iter().find(|x| x.path == sp).cloned() {
                if self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_running
                    || self.engine_job.running
                    || self.switch_busy.swap(true, std::sync::atomic::Ordering::SeqCst)
                {
                    self.set_msg(i18n::t("正在启动、切换、测速或调优中，请稍候"), false);
                } else {
                    let stop_key = script::script_key(&s);
                    let busy = self.switch_busy.clone();
                    let slot = self.switch_result.clone();
                    let ctx2 = ctx.clone();
                    let no = format!("{}{}", script::no_prefix(s.kind), s.num);
                    self.set_msg(crate::tf!("正在停止 {} 号…", no), false);
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(busy);
                        let msg = script::stop_script(&s);
                        *slot.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(BgActionResult::Stop {
                                keys: vec![stop_key],
                                msg,
                                reset_tab: false,
                            });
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
            if let Some(idx) = self.model_store.models.iter().position(|x| x.name == mname) {
                let prev_pinned = self.model_store.models[idx].pinned;
                let now_pinned = !prev_pinned;
                self.model_store.models[idx].pinned = now_pinned;
                if self.save_models() {
                    let msg = if now_pinned {
                        crate::tf!("已收藏置顶 {}", mname)
                    } else {
                        crate::tf!("已取消收藏 {}", mname)
                    };
                    self.set_msg(msg, false);
                } else {
                    self.model_store.models[idx].pinned = prev_pinned;
                }
            }
        }
        if let Some((mname, tag)) = ctx_toggle_tag_model {
            if let Some(idx) = self.model_store.models.iter().position(|x| x.name == mname) {
                let prev_tags = self.model_store.models[idx].tags.clone();
                let entry = &mut self.model_store.models[idx];
                let mut at_limit = false;
                let removed = if let Some(pos) = entry.tags.iter().position(|t| t.eq_ignore_ascii_case(&tag)) {
                    entry.tags.remove(pos);
                    true
                } else if entry.tags.len() < 10 {
                    entry.tags.push(tag.clone());
                    false
                } else {
                    at_limit = true;
                    false
                };
                if at_limit {
                    self.set_msg(i18n::t("每个模型最多添加 10 个标签"), true);
                } else if self.save_models() {
                    self.edit_key = None;
                    let msg = if removed {
                        crate::tf!("已从 {} 移除标签 #{}", mname, tag)
                    } else {
                        crate::tf!("已为 {} 添加标签 #{}", mname, tag)
                    };
                    self.set_msg(msg, false);
                } else {
                    self.model_store.models[idx].tags = prev_tags;
                }
            }
        }
        if let Some(mname) = ctx_relocate_model {
            let mkey = format!("m:{}", mname);
            let is_running = self.launching.contains(&mkey)
                || self
                    .model_store
                    .models
                    .iter()
                    .find(|x| x.name == mname)
                    .is_some_and(|m| {
                        let (r, l, _) = self.model_state(m);
                        r || l
                    });
            let mut_busy = self.engine_action_busy()
                || self.engine_job.running
                || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_running;
            if is_running || mut_busy {
                self.set_msg(i18n::t("模型正在运行、切换或调优，请先停止再重新定位"), true);
            } else {
                self.spawn_picker(ctx, move || BgUiResult::PickedModelRelocate {
                    model_name: mname,
                    path: pick_gguf_file(),
                });
            }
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
        if batch_delete {
            self.delete_sidebar_selected_batch();
        } else if let Some(sel) = delete_target {
            match sel {
                SelectedItem::Script(path) => match self.delete_sidebar_script(&path) {
                    Ok(no) => {
                        self.set_msg(crate::tf!("已删除 {} 号脚本", no), false);
                        self.refresh();
                    }
                    Err(e) => self.set_msg(e, true),
                },
                SelectedItem::Model(name) => match self.delete_sidebar_model(&name) {
                    Ok(_removed) => {
                        self.set_msg(crate::tf!("已删除模型 {}", name), false);
                    }
                    Err(e) => self.set_msg(e, true),
                },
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
            let new: String = self
                .editing_buf
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .to_string();
            self.editing = None;
            match &item {
                SelectedItem::Model(old) => {
                    let old_mkey = format!("m:{}", old);
                    let is_running = self.launching.contains(&old_mkey)
                        || self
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
                        .load(std::sync::atomic::Ordering::SeqCst)
                        || self
                            .strata_tune_busy
                            .load(std::sync::atomic::Ordering::SeqCst)
                        || self
                            .bench_busy
                            .load(std::sync::atomic::Ordering::SeqCst)
                        || self
                            .ab_bench_busy
                            .load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running
                        || self.engine_job.running;
                    if new == *old {
                        // 名称未改动，直接结束编辑而不提示重名错误
                    } else if is_running || is_tuning || self.engine_action_busy() {
                        self.set_msg(i18n::t("模型正在运行、切换或调优，请先停止再改名"), true);
                    } else {
                        match self.rename_model_transactionally(old, &new) {
                            Ok(true) => {
                                let old_key = format!("m:{}", old);
                                let new_key = format!("m:{}", new);
                                self.router.clear_resident(old);
                                script::clear_launch_pid(&old_key);
                                script::clear_launch_mark(&old_key);
                                script::clear_port_override(&old_key);
                                self.was_running.remove(&old_key);
                                if self.last_launch.as_ref().is_some_and(|(k, _)| k == &old_key) {
                                    self.last_launch = None;
                                }
                                if self.quick_chat_history.0 == old_key {
                                    self.quick_chat_history.0 = new_key.clone();
                                }
                                if let Some((rk, _)) = self.quick_chat_result.as_mut() {
                                    if *rk == old_key {
                                        *rk = new_key.clone();
                                    }
                                }
                                if self.strata_monitor_pinned_key.as_deref() == Some(old_key.as_str()) {
                                    self.strata_monitor_pinned_key = Some(new_key.clone());
                                }
                                let mut chat_migrated = false;
                                for sess in &mut self.chat_store.sessions {
                                    if sess.model_key == old_key {
                                        sess.model_key = new_key.clone();
                                        sess.model_name = new.clone();
                                        chat_migrated = true;
                                    }
                                }
                                if chat_migrated {
                                    let _ = self.chat_store.save();
                                }
                                if self.chat_ui.filter_model_key.as_deref() == Some(old_key.as_str()) {
                                    self.chat_ui.filter_model_key = Some(new_key.clone());
                                }
                                if self.chat_ui.draft_model_key.as_deref() == Some(old_key.as_str()) {
                                    self.chat_ui.draft_model_key = Some(new_key.clone());
                                }
                                if self.chat_ui.last_auto_model_key.as_deref() == Some(old_key.as_str()) {
                                    self.chat_ui.last_auto_model_key = Some(new_key.clone());
                                }
                                if self.chat_ui.synced_model_key.as_deref() == Some(old_key.as_str()) {
                                    self.chat_ui.synced_model_key = Some(new_key);
                                }
                                let strata_is_old = self
                                    .strata_cache
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .as_ref()
                                    .is_some_and(|(k, _)| k == &old_key)
                                    || self.strata_probe_at.as_ref().is_some_and(|(k, _)| k == &old_key);
                                if strata_is_old {
                                    self.reset_strata_probe_state(true);
                                }
                                self.model_states.remove(old);
                                // 同步依赖模型名的其它 UI 状态：健康体检条目、重复伴随组、库内/侧栏选中集与锚点
                                for iss in self.health_issues.iter_mut() {
                                    if iss.model_name == *old {
                                        iss.model_name = new.clone();
                                    }
                                }
                                for g in self.dup_companions.iter_mut() {
                                    for n in g.models.iter_mut() {
                                        if n == old {
                                            *n = new.clone();
                                        }
                                    }
                                }
                                if self.library_selected.remove(old) {
                                    self.library_selected.insert(new.clone());
                                }
                                if self.sidebar_selected.remove(&SelectedItem::Model(old.clone())) {
                                    self.sidebar_selected.insert(SelectedItem::Model(new.clone()));
                                }
                                if matches!(&self.sidebar_anchor, Some(SelectedItem::Model(n)) if n == old) {
                                    self.sidebar_anchor = Some(SelectedItem::Model(new.clone()));
                                }
                                self.sync_router();
                                if matches!(&self.selected, Some(SelectedItem::Model(n)) if n == old) {
                                    self.selected = Some(SelectedItem::Model(new.clone()));
                                }
                                self.edit_key = None;
                                self.set_msg(crate::tf!("已改名为 {}", new), false);
                            }
                            Ok(false) => {
                                self.set_msg(i18n::t("改名失败：名字为空或重名"), true);
                            }
                            Err(e) => self.set_msg(e, true),
                        }
                    }
                }
                SelectedItem::Script(path) => {
                    let mut_busy = self.engine_action_busy()
                        || self.engine_job.running
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running;
                    if new.is_empty() {
                        self.set_msg(i18n::t("名字不能为空"), true);
                    } else if let Some(sc) = self.scripts.iter().find(|x| &x.path == path).cloned() {
                        if new != sc.name {
                            let is_running = sc.running
                                || sc.loading
                                || self.launching.contains(&script::script_key(&sc));
                            if is_running || mut_busy {
                                self.set_msg(i18n::t("脚本正在运行、切换或调优，请先停止再改名"), true);
                            } else {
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
            }
        }
    }

    fn delete_sidebar_script(&mut self, path: &std::path::Path) -> Result<String, String> {
        // 启动/切换线程可能正停同组脚本（文件即将被读写），此时删文件有竞态
        if self.engine_action_busy() || self.engine_job.running {
            return Err(i18n::t("正在启动、切换或更新引擎中，稍后再删除").to_string());
        }
        let Some(s) = self.scripts.iter().find(|x| x.path == path).cloned() else {
            return Err(i18n::t("删除失败：脚本不存在").to_string());
        };
        let skey_check = script::script_key(&s);
        if s.running || s.loading || self.launching.contains(&skey_check) {
            return Err(i18n::t("模型在运行，先停止再删除").to_string());
        }
        if self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running
        {
            return Err(i18n::t("正在调优或压测中，稍后再删除").to_string());
        }
        if let Err(e) = std::fs::remove_file(&s.path) {
            return Err(crate::tf!("删除失败：{}", e));
        }
        invalidate_script_health_cache(&s.path);
        let skey = script::script_key(&s);
        let eff_port = script::port_override_for(&skey).unwrap_or_else(|| s.port.clone());
        script::clear_launch_pid(&skey);
        script::clear_launch_mark(&skey);
        script::clear_port_override(&skey);
        self.clear_port_api_key_if_unused(&s.port);
        if script::normalize_port_token(&eff_port) != script::normalize_port_token(&s.port) {
            self.clear_port_api_key_if_unused(&eff_port);
        }
        self.launching.remove(&skey);
        self.was_running.remove(&skey);
        if self.last_launch.as_ref().is_some_and(|(kk, _)| kk == &skey) {
            self.last_launch = None;
        }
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
        if self.detail_strata_cfg_key.as_deref() == Some(skey.as_str()) {
            self.detail_strata_cfg_key = None;
        }
        if self.comfy_num.as_deref() == Some(skey.as_str()) {
            self.comfy_num = None;
        }
        let qkey = format!("s:{}", skey);
        if self.quick_chat_history.0 == qkey {
            self.quick_chat_history = (String::new(), Vec::new());
            self.quick_chat_pending_prompt.clear();
        }
        if self.quick_chat_result.as_ref().is_some_and(|(k, _)| k == &qkey) {
            self.quick_chat_result = None;
        }
        if self.strata_monitor_pinned_key.as_deref() == Some(skey.as_str()) {
            self.strata_monitor_pinned_key = None;
        }
        let strata_is_target = self
            .strata_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|(k, _)| k == &skey)
            || self.strata_probe_at.as_ref().is_some_and(|(k, _)| k == &skey);
        if strata_is_target {
            self.reset_strata_probe_state(true);
        }
        if matches!(&self.selected, Some(SelectedItem::Script(p)) if p == path) {
            self.selected = None;
        }
        if matches!(&self.editing, Some(SelectedItem::Script(p)) if p == path) {
            self.editing = None;
            self.editing_buf.clear();
        }
        if matches!(&self.sidebar_anchor, Some(SelectedItem::Script(p)) if p == path) {
            self.sidebar_anchor = None;
        }
        self.sidebar_selected
            .remove(&SelectedItem::Script(path.to_path_buf()));
        Ok(format!("{}{}", script::no_prefix(s.kind), s.num))
    }

    fn rename_model_transactionally(&mut self, old: &str, new: &str) -> Result<bool, String> {
        let prev_models = self.model_store.clone();
        let prev_residents = self.config.router_resident_models.clone();
        if !self.model_store.rename(old, new) {
            return Ok(false);
        }
        self.model_store.sync_all_active_profiles();
        if let Err(e) = self.model_store.save() {
            self.model_store = prev_models;
            return Err(crate::tf!("保存模型库失败：{}", e));
        }

        for resident in &mut self.config.router_resident_models {
            if resident.eq_ignore_ascii_case(old) {
                *resident = new.to_string();
            }
        }
        if self.config.router_resident_models != prev_residents {
            if let Err(e) = self.config.save() {
                self.config.router_resident_models = prev_residents;
                self.model_store = prev_models;
                let rollback_error = self.model_store.save().err();
                self.sync_router();
                return Err(match rollback_error {
                    Some(rollback) => crate::tf!(
                        "保存配置失败：{}；恢复模型库也失败：{}",
                        e,
                        rollback
                    ),
                    None => crate::tf!("保存配置失败：{}", e),
                });
            }
        }
        Ok(true)
    }

    fn delete_sidebar_model(&mut self, name: &str) -> Result<model_store::LlamaModel, String> {
        // 启动/切换线程进行中（预检→停同组脚本→Strata 探测的窗口里运行态仍是 false），
        // 此时删除会让引擎起来后条目已不存在，必须一并拒绝
        if self.engine_action_busy() || self.engine_job.running {
            return Err(i18n::t("正在启动、切换或更新引擎中，稍后再删除").to_string());
        }
        let mkey = format!("m:{}", name);
        let is_running = self.launching.contains(&mkey)
            || self
                .model_store
                .models
                .iter()
                .find(|x| x.name == name)
                .is_some_and(|m| {
                    let (r, l, _) = self.model_state(m);
                    r || l
                });
        let is_tuning = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        if is_running || is_tuning {
            return Err(i18n::t("模型在运行，先停止再删除").to_string());
        }
        // 统一清理：运行态记录、端口 api key、model_states、last_launch、edit_key、
        // selected、sidebar_selected、library_selected、health_issues、dup_companions
        self.purge_model_ui_state(name)
    }

    fn delete_sidebar_selected_batch(&mut self) {
        // 与单删同理：启动/切换线程进行中时批量删除可能命中「尚未标运行」的条目
        if self.engine_action_busy() || self.engine_job.running {
            self.set_msg(i18n::t("正在启动、切换或更新引擎中，稍后再批量删除"), true);
            self.confirm_sidebar_batch_delete = None;
            return;
        }
        let targets: Vec<SelectedItem> = self.sidebar_selected.iter().cloned().collect();
        if targets.is_empty() {
            return;
        }
        let mut del_scripts = 0usize;
        let mut del_models = 0usize;
        let mut skipped = 0usize;
        let mut failed = 0usize;
        let mut remaining: std::collections::HashSet<SelectedItem> =
            std::collections::HashSet::new();

        let any_tune_or_bench = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        let mut model_targets: Vec<String> = Vec::new();
        for item in targets {
            match &item {
                SelectedItem::Script(path) => {
                    let active = self
                        .scripts
                        .iter()
                        .find(|x| &x.path == path)
                        .is_some_and(|s| {
                            s.running || s.loading || self.launching.contains(&script::script_key(s))
                        })
                        || any_tune_or_bench;
                    if active {
                        skipped += 1;
                        remaining.insert(item);
                    } else if self.delete_sidebar_script(path).is_ok() {
                        del_scripts += 1;
                    } else {
                        failed += 1;
                        remaining.insert(item);
                    }
                }
                SelectedItem::Model(name) => {
                    let active = self.launching.contains(&format!("m:{}", name))
                        || self
                            .model_store
                            .models
                            .iter()
                            .find(|x| &x.name == name)
                            .is_some_and(|m| {
                                let (r, l, _) = self.model_state(m);
                                r || l
                            })
                        || any_tune_or_bench;
                    if active {
                        skipped += 1;
                        remaining.insert(item);
                    } else {
                        model_targets.push(name.clone());
                    }
                }
            }
        }
        if !model_targets.is_empty() {
            match self.purge_models_ui_state(&model_targets) {
                Ok(removed) => {
                    del_models = removed.len();
                }
                Err(_) => {
                    failed += model_targets.len();
                    for name in model_targets {
                        remaining.insert(SelectedItem::Model(name));
                    }
                }
            }
        }

        if del_scripts > 0 {
            self.refresh();
        }
        self.sidebar_selected = remaining;
        self.confirm_sidebar_batch_delete = None;
        if self.sidebar_selected.is_empty() {
            self.sidebar_multi_mode = false;
        }

        let total = del_scripts + del_models;
        if total > 0 {
            let mut msg = crate::tf!("已批量删除 {} 项（脚本 {}、模型 {}）", total, del_scripts, del_models);
            if skipped > 0 {
                msg.push_str(&crate::tf!("，跳过 {} 项运行/调优中", skipped));
            }
            if failed > 0 {
                msg.push_str(&crate::tf!("，{} 项删除失败", failed));
            }
            self.set_msg(msg, failed > 0);
        } else if skipped > 0 && failed == 0 {
            self.set_msg(i18n::t("所选条目均在运行或调优中，已跳过"), true);
        } else if failed > 0 {
            self.set_msg(crate::tf!("删除失败：{} 项", failed), true);
        }
    }
}
