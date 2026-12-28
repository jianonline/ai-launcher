//! 跨面板共享操作：导出脚本、外部端口占用横幅、快捷对话测试抽屉与脚本导入模型库。

use crate::*;
use egui_phosphor::regular as icons;

/// 统一解析运行中推理端口的 Bearer API Key（Strata 脚本 / Strata 直启预设 / llama.cpp 模型或端口密钥）。
pub(super) fn resolve_chat_bearer(
    strata_target: Option<&UsageStrata>,
    port: &str,
    model_api_key: &str,
    no_api_key: bool,
) -> Option<String> {
    match strata_target {
        Some(UsageStrata::Script(sc)) => {
            script::resolve_strata_api_key(sc).or_else(|| {
                if script::script_has_no_api_key(&sc.read_content()) {
                    None
                } else {
                    script::port_api_key_for(port)
                }
            })
        }
        Some(UsageStrata::ModelPreset {
            cache_id,
            preset,
            no_api_key,
            api_key,
        }) => crate::router::resolve_backend_bearer(
            api_key,
            *no_api_key,
            true,
            &script::global_strata_api_key(),
            script::port_api_key_for(port),
            || script::resolve_strata_preset_key(cache_id, preset),
        ),
        None => crate::router::resolve_backend_bearer(
            model_api_key,
            no_api_key,
            false,
            "",
            script::port_api_key_for(port),
            || None,
        ),
    }
}

pub(crate) enum StrataImportResult {
    Imported(std::path::PathBuf),
    Jumped(std::path::PathBuf),
    Failed,
}

impl App {
    pub(crate) fn strata_bin_cached(&self) -> String {
        self.strata_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|i| i.bin.clone())
            .unwrap_or_default()
    }

    /// 查找与当前启动脚本指向同一模型的模型库条目（利用 UI 缓存避免每帧扫盘）。
    pub(crate) fn find_linked_model_for_script(
        &self,
        ctx: &egui::Context,
        s: &ModelScript,
    ) -> Option<&LlamaModel> {
        if !matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata) {
            return None;
        }
        let strata_bin = if s.kind == ScriptKind::Strata {
            self.strata_bin_cached()
        } else {
            String::new()
        };
        self.model_store.models.iter().find(|m| {
            let model_cfg = if script::resolve_engine(m) == "strata" {
                matched_strata_cfg_cached(ctx, &m.path, &strata_bin)
            } else {
                None
            };
            script::script_matches_model(s, m, model_cfg.as_deref())
        })
    }

    /// 查找与当前模型库条目指向同一模型的启动脚本（利用 UI 缓存避免每帧扫盘）。
    pub(crate) fn find_linked_script_for_model(
        &self,
        ctx: &egui::Context,
        m: &LlamaModel,
    ) -> Option<&ModelScript> {
        let model_cfg = if script::resolve_engine(m) == "strata" {
            let strata_bin = self.strata_bin_cached();
            matched_strata_cfg_cached(ctx, &m.path, &strata_bin)
        } else {
            None
        };
        self.scripts
            .iter()
            .find(|s| script::script_matches_model(s, m, model_cfg.as_deref()))
    }

    /// 导入 Strata JSON 配置，若已导入同一 JSON 则直接跳转到现有脚本，避免重复生成。
    pub(crate) fn import_or_jump_strata_json(
        &mut self,
        cfg_path: &std::path::Path,
        target_tab: Tab,
    ) -> StrataImportResult {
        if let Some(existing) =
            script::find_existing_script_for_strata_json(&self.scripts, cfg_path)
        {
            let no = format!("{}{}", script::no_prefix(existing.kind), existing.num);
            let name = existing.name.clone();
            let path = existing.path.clone();
            self.selected = Some(SelectedItem::Script(path.clone()));
            self.tab = target_tab;
            self.strata_meta_path = None;
            self.strata_params_num = None;
            self.strata_cfg_path = None;
            self.detail_strata_cfg_key = None;
            self.set_msg(
                crate::tf!("该 Strata 配置已导入为脚本 {} · {}，已为你跳转", no, name),
                false,
            );
            return StrataImportResult::Jumped(path);
        }
        match script::import_strata_json_config(
            cfg_path,
            &self.scripts,
            &self.config.strata_path,
        ) {
            Ok(dst) => {
                let fname = dst
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                self.selected = Some(SelectedItem::Script(dst.clone()));
                self.tab = target_tab;
                self.strata_meta_path = None;
                self.strata_params_num = None;
                self.strata_cfg_path = None;
                self.detail_strata_cfg_key = None;
                self.set_msg(crate::tf!("已导入 Strata 配置：{}", fname), false);
                self.refresh();
                StrataImportResult::Imported(dst)
            }
            Err(e) => {
                self.set_msg(e, true);
                StrataImportResult::Failed
            }
        }
    }

    /// 将模型库条目一键导出为独立可运行的 `.bat` / `.sh` 脚本（含完整 `@kind`/`@name`/`@port`/`@note` 元数据与参数）。
    pub(crate) fn export_model_script_action(&mut self, m: &LlamaModel) {
        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
        let strata_bin = self.strata_bin_cached();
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
    pub(crate) fn external_port_banner(&mut self, ui: &mut egui::Ui, port: &str) {
        let port = script::normalize_port_token(port);
        if port.is_empty() {
            return;
        }
        let port = port.as_str();
        let router_st = self.router.status();
        let managed_on_port = (router_st.running
            && script::normalize_port_token(&router_st.port) == port)
            || self.scripts.iter().any(|x| {
                let sk = script::script_key(x);
                if !(x.running || x.loading || self.launching.contains(&sk)) {
                    return false;
                }
                let eff_port = script::port_override_for(&sk).unwrap_or_else(|| x.port.clone());
                script::normalize_port_token(&eff_port) == port
            })
            || self.model_store.models.iter().any(|m| {
                let mk = format!("m:{}", m.name);
                let (r, l, p) = self.model_state(m);
                let active = r || l || self.launching.contains(&mk);
                if !active {
                    return false;
                }
                let eff_port = script::port_override_for(&mk).unwrap_or_else(|| {
                    if p.trim().is_empty() {
                        m.port.clone()
                    } else {
                        p
                    }
                });
                script::normalize_port_token(&eff_port) == port
            });
        if managed_on_port {
            return;
        }
        let procs = self.procs_now();
        let Some(occ) = script::external_port_info(port, &procs) else {
            return;
        };
        // 防止任何情况下将启动器自身进程当作外部占用进程并误杀自己
        if occ.pid == std::process::id() {
            return;
        }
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
        let confirm_timeout = std::time::Duration::from_secs(6);
        let confirming = self
            .confirm_kill_pid
            .is_some_and(|(p, t)| p == occ.pid && t.elapsed() < confirm_timeout);
        if let Some((_, t)) = self.confirm_kill_pid {
            if t.elapsed() >= confirm_timeout {
                self.confirm_kill_pid = None;
            } else {
                ui.ctx()
                    .request_repaint_after(confirm_timeout.saturating_sub(t.elapsed()));
            }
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
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(banner_text)
                                .size(12.0)
                                .color(if th.dark {
                                    egui::Color32::from_rgb(252, 211, 77)
                                } else {
                                    egui::Color32::from_rgb(146, 64, 14)
                                }),
                        )
                        .wrap(),
                    );
                    if let Some(cfg_path) = occ.strata_config.as_ref() {
                        let pstr = cfg_path.display().to_string();
                        if file_exists_cached(&pstr)
                            && theme::small_soft_accent_button(
                                ui,
                                icons::DOWNLOAD_SIMPLE,
                                i18n::t("导入该 Strata 配置"),
                            )
                            .on_hover_text(&pstr)
                            .clicked()
                        {
                            import_cfg = Some(cfg_path.clone());
                        }
                    }
                    let kill_clicked = ui
                        .add_enabled_ui(!bg_busy, |ui| {
                            if confirming {
                                ui.add(
                                    egui::Button::new(
                                        egui::RichText::new(crate::tf!(
                                            "确认结束 PID {}？",
                                            occ.pid
                                        ))
                                        .size(11.5)
                                        .color(egui::Color32::WHITE)
                                        .strong(),
                                    )
                                    .fill(theme::ERR)
                                    .rounding(6.0)
                                    .small(),
                                )
                            } else {
                                theme::small_danger_button(ui, icons::X, i18n::t("结束进程"))
                            }
                        })
                        .inner
                        .on_hover_text(i18n::t("连续点击两次以结束占用该端口的外部进程树"))
                        .on_disabled_hover_text(i18n::t("后台操作进行中，请稍候"))
                        .clicked();
                    if kill_clicked {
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
                if script::port_proc(&port_owned).is_some_and(|(cur_pid, _)| cur_pid == pid) {
                    let res = script::kill_pid_tree(pid);
                    script::invalidate_port_cache();
                    match res {
                        Ok(()) => BgUiResult::KilledExternalPid {
                            pid,
                            port: port_owned,
                        },
                        Err(e) => BgUiResult::Toast {
                            msg: crate::tf!("结束外部进程（PID {}）失败：{}", pid, e),
                            err: true,
                        },
                    }
                } else {
                    script::invalidate_port_cache();
                    BgUiResult::Toast {
                        msg: crate::tf!(
                            "端口 {} 已不再由 PID {} 占用，已取消结束进程",
                            port_owned,
                            pid
                        ),
                        err: false,
                    }
                }
            }) {
                self.confirm_kill_pid = None;
                self.set_msg(crate::tf!("正在结束进程 PID {}…", pid), false);
            }
        }
        if let Some(cfg_path) = import_cfg {
            let _ = self.import_or_jump_strata_json(&cfg_path, Tab::Detail);
        }
    }

    /// 内置轻量「快速测试对话」抽屉：对运行中的 OpenAI 兼容端点发一条短请求，验收推理、耗时与速度。
    pub(crate) fn quick_chat_drawer(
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
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "支持多轮上下文测试与视觉图片验证（可直接拖入 .png/.jpg 图片验证 mmproj 是否生效）",
                        ))
                        .weak()
                        .size(11.0),
                    )
                    .wrap(),
                );
                let mut clear_history = false;
                let mut pick_img = false;
                let mut clear_img = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("max_tokens").weak().size(11.0));
                    for n in [128u32, 256, 512, 1024, 2048] {
                        if theme::pill(ui, &n.to_string(), self.quick_chat_max_tokens == n).clicked() {
                            self.quick_chat_max_tokens = n;
                        }
                    }
                    ui.add_space(6.0);
                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                    let chat_busy = self
                        .quick_chat_busy
                        .load(std::sync::atomic::Ordering::SeqCst);
                    if ui
                        .add_enabled_ui(!picking && !chat_busy, |ui| {
                            theme::small_icon_button(ui, icons::IMAGE, i18n::t("附带图片"), false)
                        })
                        .inner
                        .on_hover_text(i18n::t(
                            "选择本地图片（或直接拖拽到窗口）测试多模态视觉推理",
                        ))
                        .on_disabled_hover_text(if picking {
                            i18n::t("文件选择窗口已打开")
                        } else {
                            i18n::t("正在等待模型回复，请稍候")
                        })
                        .clicked()
                    {
                        pick_img = true;
                    }
                    if let Some(ref img_p) = self.quick_chat_image {
                        let fname = img_p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("image");
                        let dark_img = ui.visuals().dark_mode;
                        theme::chip(
                            ui,
                            &crate::tf!("图片：{}", fname),
                            theme::readable_accent(egui::Color32::from_rgb(120, 170, 255), dark_img),
                        );
                        if ui
                            .add_enabled_ui(!chat_busy, |ui| {
                                theme::ghost_icon_button(ui, icons::X, i18n::t("移除测试图片"))
                            })
                            .inner
                            .clicked()
                        {
                            clear_img = true;
                        }
                    }
                    if self.quick_chat_history.0 == target_key && !self.quick_chat_history.1.is_empty() {
                        ui.label(
                            egui::RichText::new(crate::tf!("已累积 {} 轮", self.quick_chat_history.1.len()))
                                .weak()
                                .size(11.0),
                        );
                        if ui
                            .add_enabled_ui(!chat_busy, |ui| {
                                theme::small_icon_button(ui, icons::TRASH, i18n::t("清空对话"), false)
                            })
                            .inner
                            .on_disabled_hover_text(i18n::t("正在等待模型回复，请稍候"))
                            .clicked()
                        {
                            clear_history = true;
                        }
                    }
                });
                if clear_img {
                    self.quick_chat_image = None;
                }
                if clear_history {
                    self.quick_chat_history = (target_key.to_string(), Vec::new());
                    self.quick_chat_pending_prompt.clear();
                    clear_res = true;
                }
                if pick_img && !self.picker_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    let busy = self.picker_busy.clone();
                    let results = self.bg_ui_results.clone();
                    let ctx2 = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(busy);
                        let p = pick_image_file();
                        results
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(BgUiResult::PickedChatImage(p));
                        ctx2.request_repaint();
                    });
                }
                if self.quick_chat_history.0 == target_key && self.quick_chat_history.1.len() > 1 {
                    egui::CollapsingHeader::new(crate::tf!(
                        "历史对话（{} 轮）",
                        self.quick_chat_history.1.len().saturating_sub(1)
                    ))
                    .id_salt(format!("quick_chat_hist_{}", target_key))
                    .default_open(false)
                    .show(ui, |ui| {
                        let hist_len = self.quick_chat_history.1.len();
                        for (u, a) in &self.quick_chat_history.1[..hist_len.saturating_sub(1)] {
                            ui.add(
                                egui::Label::new(egui::RichText::new(format!("Q: {}", u)).weak().size(11.5))
                                    .wrap(),
                            );
                            ui.add(
                                egui::Label::new(egui::RichText::new(format!("A: {}", a)).size(11.5))
                                    .wrap(),
                            );
                            ui.add_space(2.0);
                        }
                    });
                }
                let dark = ui.visuals().dark_mode;
                ui.horizontal_wrapped(|ui| {
                    let prompt_w = (ui.available_width() - 120.0)
                        .clamp(120.0, 420.0)
                        .min((ui.available_width() - 8.0).max(80.0));
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.quick_chat_prompt)
                            .desired_width(prompt_w)
                            .hint_text(i18n::t("输入一句测试提示词…")),
                    );
                    let enter = (r.lost_focus() || r.has_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let chat_busy = self
                        .quick_chat_busy
                        .load(std::sync::atomic::Ordering::SeqCst);
                    let can_send = !chat_busy
                        && !self.quick_chat_prompt.trim().is_empty()
                        && !script::normalize_port_token(port).is_empty();
                    let send_disabled_tip = if chat_busy {
                        i18n::t("正在等待模型回复，请稍候")
                    } else if script::normalize_port_token(port).is_empty() {
                        i18n::t("当前目标未配置有效端口")
                    } else {
                        i18n::t("请先输入测试提示词")
                    };
                    let btn_clicked = ui
                        .add_enabled_ui(can_send, |ui| {
                            theme::small_icon_button(ui, icons::PLAY, i18n::t("发送测试"), true)
                        })
                        .inner
                        .on_disabled_hover_text(send_disabled_tip)
                        .clicked();
                    if btn_clicked || (enter && can_send) {
                        send_now = true;
                    }
                    if chat_busy {
                        ui.spinner();
                    }
                });
                if let Some((rk, res)) = &self.quick_chat_result {
                    if rk == target_key {
                        ui.add_space(4.0);
                        match res {
                            Ok(rep) => {
                                let meta = if let Some(tps) = rep.tps.filter(|v| v.is_finite() && *v >= 0.0) {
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
                                    ui.colored_label(theme::readable_accent(theme::OK, dark), meta);
                                    if !rep.content.trim().is_empty()
                                        && theme::small_soft_accent_button(ui, icons::COPY, i18n::t("复制回复")).clicked()
                                    {
                                        copy_reply = Some(rep.content.trim().to_string());
                                    }
                                    if theme::small_icon_button(ui, icons::X, i18n::t("清空"), false).clicked() {
                                        clear_res = true;
                                    }
                                });
                                if !rep.reasoning.trim().is_empty() {
                                    egui::CollapsingHeader::new(i18n::t("思考过程"))
                                        .id_salt(format!("quick_chat_reason_{}", target_key))
                                        .default_open(false)
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(rep.reasoning.trim())
                                                        .weak()
                                                        .size(11.5),
                                                )
                                                .wrap(),
                                            );
                                        });
                                }
                                let reply_txt = if !rep.content.trim().is_empty() {
                                    rep.content.trim()
                                } else if !rep.reasoning.trim().is_empty() {
                                    i18n::t("（思考过程占满了 max_tokens，请调大上方 max_tokens 后重试，或展开上方「思考过程」查看）")
                                } else {
                                    i18n::t("（无正文输出）")
                                };
                                ui.add(egui::Label::new(reply_txt).wrap());
                            }
                            Err(err) => {
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(err)
                                                .color(theme::readable_accent(theme::ERR, dark)),
                                        )
                                        .wrap(),
                                    );
                                    if theme::small_icon_button(ui, icons::X, i18n::t("清空"), false).clicked() {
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
        if send_now
            && !self
                .quick_chat_busy
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let busy_q = self.quick_chat_busy.clone();
            let prompt = self.quick_chat_prompt.trim().to_string();
            self.quick_chat_pending_prompt = prompt.clone();
            let hist = if self.quick_chat_history.0 == target_key {
                self.quick_chat_history.1.clone()
            } else {
                Vec::new()
            };
            let img_opt = self.quick_chat_image.clone();
            let max_tok = self.quick_chat_max_tokens;
            let port_owned = script::normalize_port_token(port);
            let tk = target_key.to_string();
            let (model_api_key, model_no_api_key) = if strata_target.is_none() {
                if let Some(mname) = target_key.strip_prefix("m:") {
                    self.model_store
                        .models
                        .iter()
                        .find(|m| m.name == mname)
                        .map(|m| (m.params.api_key.clone(), m.params.no_api_key))
                        .unwrap_or_default()
                } else if let Some(skey) = target_key.strip_prefix("s:") {
                    let no_key = self
                        .scripts
                        .iter()
                        .find(|s| script::script_key(s) == skey)
                        .is_some_and(|s| script::script_has_no_api_key(&s.read_content()));
                    (String::new(), no_key)
                } else {
                    (String::new(), false)
                }
            } else {
                (String::new(), false)
            };
            let results = self.bg_ui_results.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(busy_q);
                let bearer = resolve_chat_bearer(
                    strata_target.as_ref(),
                    &port_owned,
                    &model_api_key,
                    model_no_api_key,
                );
                let res = script::quick_chat_messages_test(
                    &port_owned,
                    &hist,
                    &prompt,
                    img_opt.as_deref(),
                    bearer.as_deref(),
                    max_tok,
                );
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(BgUiResult::QuickChatDone {
                        target_key: tk,
                        res,
                        is_bench: false,
                    });
                ctx.request_repaint();
            });
        }
    }

    /// 从 llama.cpp / Strata 脚本一键提取主模型、伴随文件与调优参数，转入模型库。
    pub(crate) fn import_script_to_model_store(&mut self, s: &ModelScript) {
        let content = s.read_content();
        let cfg_path = s
            .path
            .parent()
            .and_then(|d| script::strata_run_config_path(&content, d));
        let model_path = script::extract_model_path_in(&content, s.path.parent()).or_else(|| {
            cfg_path.as_deref().and_then(|cp| {
                script::strata_primary_model_file_from_config(cp).or_else(|| {
                    script::load_strata_config_companions(cp)
                        .into_iter()
                        .find(|(lbl, _, _)| lbl == "模型" || lbl == "主模型")
                        .map(|(_, p, _)| p)
                })
            })
        });
        let Some(mpath) = model_path.filter(|p| !p.trim().is_empty()) else {
            self.set_msg(i18n::t("脚本中未找到主模型文件路径，无法转入模型库"), true);
            return;
        };
        if let Some(existing_name) = self
            .model_store
            .models
            .iter()
            .find(|x| {
                script::paths_same_model(&x.path, &mpath)
                    || script::script_matches_model(s, x, cfg_path.as_deref())
            })
            .map(|x| x.name.clone())
        {
            self.selected = Some(SelectedItem::Model(existing_name.clone()));
            self.edit_key = None;
            self.tab = Tab::Detail;
            self.set_msg(
                crate::tf!("模型库中已存在同一模型「{}」，已为你跳转（未重复创建）", existing_name),
                false,
            );
            return;
        }
        let is_strata = s.kind == ScriptKind::Strata || script::is_strata_file(&mpath);
        let mut mmproj = String::new();
        let params = if is_strata {
            let mut p = model_store::ModelParams::default();
            if let Some(cp) = &cfg_path {
                script::apply_strata_config_to_model(cp, &mut p, &mut mmproj);
            } else {
                let sp = script::StrataTuneParams::from_content(&content);
                p = script::strata_params_to_model_params(&sp);
            }
            if let Some(meta_key) = script::read_meta(&s.path, "@api_key")
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
            {
                p.api_key = meta_key;
                p.no_api_key = false;
            } else if !p.no_api_key && p.api_key.trim().is_empty() {
                if let Some(inline_key) = script::extract_inline_api_key(&content) {
                    p.api_key = inline_key;
                } else if script::script_has_no_api_key(&content) {
                    p.no_api_key = true;
                }
            }
            if !script::is_strata_file(&mpath) && p.shard.trim().is_empty() && !p.ngram.trim().is_empty() {
                p.shard = p.ngram.clone();
            }
            p
        } else {
            let tp = TuneParams::from_content_in(&content, s.path.parent());
            mmproj = tp.mmproj;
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
                vision: tp.vision,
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
        while self
            .model_store
            .models
            .iter()
            .any(|x| x.name.eq_ignore_ascii_case(&name))
        {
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
        let mut model = model_store::LlamaModel {
            name: name.clone(),
            path: mpath,
            mmproj,
            port: script::configured_port(s),
            params,
            tuned: Default::default(),
            note,
            engine: if is_strata { "strata".into() } else { "llama".into() },
            arch,
            pinned: false,
            last_used: 0,
            file_size,
            tags: Vec::new(),
            ..Default::default()
        };
        model.sync_active_profile();
        self.model_store.upsert(model);
        if self.save_models() {
            self.selected = Some(SelectedItem::Model(name.clone()));
            self.edit_key = None;
            self.tab = Tab::Detail;
            self.sync_router();
            self.set_msg(crate::tf!("已将「{}」转入模型库", name), false);
        } else {
            self.model_store.models.retain(|m| m.name != name);
        }
    }
}

