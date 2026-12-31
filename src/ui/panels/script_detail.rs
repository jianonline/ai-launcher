//! 脚本详情面板：状态卡、运行时指标、启停切换按钮与标签页分发。

use super::CentralActionState;
use crate::*;

impl App {
    pub(super) fn draw_script_panel(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        s: ModelScript,
        st: &mut CentralActionState,
    ) {
        let switch_paths = &mut st.switch_paths;
        let action = &mut st.action;
        let switch_to = &mut st.switch_to;
        let th = theme::Theme::from_ctx(ui.ctx());
        let no = format!("{}{}", script::no_prefix(s.kind), s.num);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(crate::tf!("{} 号 · {}", no, s.name))
                        .size(20.0)
                        .strong(),
                )
                .wrap(),
            );
            let (st_kind, st_lbl) = if s.running {
                (theme::StatusKind::Running, i18n::t("运行中"))
            } else if s.loading {
                (theme::StatusKind::Loading, i18n::t("加载中…"))
            } else {
                (theme::StatusKind::Stopped, i18n::t("已停止"))
            };
            theme::status_badge(ui, st_kind, st_lbl);
            theme::chip_mono(ui, &format!(":{}", s.port), th.text_weak);
        });
        let subtitle = if s.kind == ScriptKind::Strata {
            if let Some(ref si) = s.strata_series {
                let has_standalone_q4 = self
                    .strata_engines
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .is_some_and(|list| list.iter().any(script::engine_has_standalone_q4_lite));
                let comp_disp = if si.component.eq_ignore_ascii_case("strata-q4-lite")
                    && !has_standalone_q4
                {
                    "strata"
                } else {
                    si.component.as_str()
                };
                format!("Strata · {} ({})", si.series, comp_disp)
            } else {
                s.kind.label().to_string()
            }
        } else {
            s.kind.label().to_string()
        };
        ui.label(egui::RichText::new(subtitle).weak().size(12.0));
        let linked_model_info: Option<(String, bool, bool, String)> = self
            .find_linked_model_for_script(ctx, &s)
            .cloned()
            .map(|lm| {
                let (mr, ml, mp) = self.model_state(&lm);
                (lm.name, mr, ml, mp)
            });
        if let Some((ref lm_name, lm_r, lm_l, ref lm_p)) = linked_model_info {
            let mut jump_to_model = false;
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                theme::chip(
                    ui,
                    &crate::tf!("关联模型库：{}", lm_name),
                    theme::readable_accent(egui::Color32::from_rgb(120, 170, 255), th.dark),
                );
                if theme::small_soft_accent_button(
                    ui,
                    egui_phosphor::regular::ARROW_SQUARE_OUT,
                    i18n::t("跳转模型库"),
                )
                .clicked()
                {
                    jump_to_model = true;
                }
                if !s.running && !s.loading && (lm_r || lm_l) {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(crate::tf!(
                                "同模型正通过模型库「{}」运行中（:{}）",
                                lm_name,
                                lm_p
                            ))
                            .color(theme::readable_accent(theme::WARN, th.dark)),
                        )
                        .wrap(),
                    );
                }
            });
            if jump_to_model {
                self.selected = Some(SelectedItem::Model(lm_name.clone()));
                self.edit_key = None;
                self.tab = Tab::Detail;
                self.refresh_selected_log();
                return;
            }
        }
        // 状态栏卡片已收归「监测」页；此处保留 Strata 后台探活
        if s.kind == ScriptKind::Strata && s.running {
            let cur_skey = script::script_key(&s);
            if !self.strata_stream.is_connected_for(&cur_skey) {
                self.spawn_strata_probe(ui.ctx(), &s);
            }
        }

        ui.add_space(10.0);

        // 操作按钮栏（主操作 | 分隔线 | 次操作）
        let paths = script::LaunchPaths {
            llama: script::llama_dir_resolved(&self.config.llama_path),
            sd: self.config.sd_path.clone(),
            comfy: self.config.comfy_path.clone(),
            strata: self.config.strata_path.clone(),
            comfy_pure: self.config.comfy_pure,
            open_browser: self.config.open_browser,
        };
        *switch_paths = Some(paths.clone());
        let action_busy = self.engine_action_busy();
        let ab_busy = self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst);
        let tune_or_bench_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || ab_busy
            || self.bench_running
            || self.engine_job.running;
        ui.horizontal_wrapped(|ui| {
            use egui_phosphor::regular as icons;
            if s.running || s.loading {
                if ui
                    .add_enabled_ui(!action_busy && !tune_or_bench_busy, |ui| {
                        theme::danger_button_sized(
                            ui,
                            icons::STOP_CIRCLE,
                            i18n::t("停止"),
                            egui::vec2(110.0, 36.0),
                        )
                    })
                    .inner
                    .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
                    .clicked()
                    && !tune_or_bench_busy
                    && !self
                        .switch_busy
                        .swap(true, std::sync::atomic::Ordering::SeqCst)
                    {
                        let stop_key = script::script_key(&s);
                        let s2 = s.clone();
                        let busy = self.switch_busy.clone();
                        let slot = self.switch_result.clone();
                        let ctx2 = ctx.clone();
                        self.set_msg(crate::tf!("正在停止 {} 号…", no), false);
                        std::thread::spawn(move || {
                            let _guard = proc::BusyGuard::new(busy);
                            let msg = script::stop_script(&s2);
                            *slot.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(BgActionResult::Stop {
                                    keys: vec![stop_key],
                                    msg,
                                    reset_tab: false,
                                });
                            ctx2.request_repaint();
                        });
                    }
                if s.running
                    && theme::soft_accent_button_sized(
                        ui,
                        icons::ARROW_SQUARE_OUT,
                        i18n::t("打开网页"),
                        egui::vec2(110.0, 36.0),
                    )
                    .clicked()
                {
                    // 直接开服务自己带的网页（ComfyUI 是它的前端，llama/strata 是内置页），
                    // 不再用程序内置的 chat.html
                    open_in_browser(&comfy_url_with_workflow(&s));
                }
            } else if ui
                .add_enabled_ui(!action_busy && !tune_or_bench_busy, |ui| {
                    theme::icon_button_sized(
                        ui,
                        icons::PLAY,
                        i18n::t("启动"),
                        true,
                        egui::vec2(110.0, 36.0),
                    )
                })
                .inner
                .clicked()
            {
                if let Some(reason) = check_script_health(&s.path, s.kind) {
                    invalidate_script_health_cache(&s.path);
                    self.set_msg(crate::tf!("启动失败：{}", reason), true);
                } else if !self
                    .ab_bench_busy
                    .load(std::sync::atomic::Ordering::SeqCst)
                    && !self
                        .switch_busy
                        .swap(true, std::sync::atomic::Ordering::SeqCst)
                {
                    let s2 = s.clone();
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
                    let paths2 = paths.clone();
                    let lan_port = self.lan_port_for(s.kind);
                    let busy = self.switch_busy.clone();
                    let slot = self.switch_result.clone();
                    let ctx2 = ctx.clone();
                    self.set_msg(crate::tf!("正在启动 {} 号…", no), false);
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(busy);
                        let res = script::start_script_keeping(
                            &s2,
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
            theme::btn_divider(ui);
            if ui
                .add_enabled_ui(!action_busy && !tune_or_bench_busy, |ui| {
                    theme::icon_button_sized(
                        ui,
                        icons::SWAP,
                        i18n::t("切换到此"),
                        false,
                        egui::vec2(110.0, 36.0),
                    )
                })
                .inner
                .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
                .clicked()
            {
                // 真正的「先停别的、只留它」在闭包外面做（这里借不到 self.scripts 的写权限）
                *switch_to = Some(s.path.clone());
            }
            if s.kind == ScriptKind::Strata && (s.running || s.loading) {
                let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
                if ui
                    .add_enabled_ui(!bg_busy, |ui| {
                        theme::icon_button_sized(
                            ui,
                            icons::COPY,
                            i18n::t("复制 API Token"),
                            false,
                            egui::vec2(138.0, 36.0),
                        )
                    })
                    .inner
                    .clicked()
                {
                    let global = script::global_strata_api_key();
                    let g_trim = global.trim();
                    let fixed = script::read_meta(&s.path, "@api_key").unwrap_or_default();
                    let f_trim = fixed.trim();
                    if !g_trim.is_empty() && script::valid_api_key(g_trim) {
                        let k = g_trim.to_string();
                        ui.ctx().copy_text(k.clone());
                        self.set_msg(crate::tf!("已复制 API Token：{}", k), false);
                    } else if !f_trim.is_empty() && script::valid_api_key(f_trim) {
                        let k = f_trim.to_string();
                        ui.ctx().copy_text(k.clone());
                        self.set_msg(crate::tf!("已复制 API Token：{}", k), false);
                    } else {
                        let s_clone = s.clone();
                        if self.spawn_bg_ui(ui.ctx(), move || match script::resolve_strata_api_key(&s_clone) {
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
            }
            // 出图类脚本：直接开它的出图文件夹
            if matches!(s.kind, script::ScriptKind::Sd | script::ScriptKind::Diffusers) {
                let out_dir = script::resolve_output_dir(
                    &self.config.comfy_path,
                    &self.config.output_path,
                );
                if theme::icon_button_sized(
                    ui,
                    icons::FOLDER_OPEN,
                    i18n::t("出图文件夹"),
                    false,
                    egui::vec2(126.0, 36.0),
                )
                    .on_hover_text(if out_dir.is_empty() {
                        i18n::t("先在设置里填 ComfyUI 目录，或指定出图目录").to_string()
                    } else {
                        out_dir.clone()
                    })
                    .clicked()
                {
                    *action = Some(match script::open_folder(&out_dir) {
                        Ok(m) => (m, false),
                        Err(e) => (e, true),
                    });
                }
            }
            if action_busy || tune_or_bench_busy {
                ui.spinner();
            }
        });

        if !s.running && !s.loading {
            self.external_port_banner(ui, &s.port);
        }
        ui.add_space(8.0);

        match self.tab {
            Tab::Detail => {
                egui::ScrollArea::vertical()
                    .id_salt("script_detail_scroll")
                    .show(ui, |ui| {
                    // 接口与端口配置卡片
                    let api_suffix = if matches!(s.kind, ScriptKind::Sd | ScriptKind::Diffusers) {
                        "/"
                    } else {
                        "/v1"
                    };
                    let api_url = format!("http://127.0.0.1:{}{}", s.port, api_suffix);
                    theme::card(ui, |ui| {
                        use egui_phosphor::regular as icons;
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(i18n::t("接口地址")).weak());
                            if ui
                                .selectable_label(
                                    false,
                                    egui::RichText::new(&api_url)
                                        .monospace()
                                        .color(theme::readable_accent(theme::ACCENT, th.dark)),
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
                                    .lan_port_for(s.kind)
                                    .unwrap_or_else(|| s.port.clone());
                                let lan_url = format!("http://{}:{}{}", ip, lp, api_suffix);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new(i18n::t("局域网")).weak());
                                    if ui
                                        .selectable_label(
                                            false,
                                            egui::RichText::new(&lan_url)
                                                .monospace()
                                                .color(theme::readable_accent(theme::ACCENT, th.dark)),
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

                        let script_key = script::script_key(&s);
                        let script_locked = s.running
                            || s.loading
                            || self.launching.contains(&script_key)
                            || action_busy
                            || tune_or_bench_busy;
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled_ui(!script_locked, |ui| {
                                    theme::small_icon_button(ui, icons::PENCIL_SIMPLE, i18n::t("改名"), false)
                                })
                                .inner
                                .on_disabled_hover_text(i18n::t("运行中或操作进行中，不能改名"))
                                .clicked()
                            {
                                self.editing = Some(SelectedItem::Script(s.path.clone()));
                                self.editing_buf = s.name.clone();
                                self.edit_focus = true;
                                self.filter = Filter::All;
                            }
                            if theme::small_icon_button(ui, icons::COPY, i18n::t("复制启动命令"), false).clicked() {
                                let cmd = script::format_script_launch_command(&s);
                                ui.output_mut(|o| o.copied_text = cmd);
                                self.set_msg(i18n::t("已复制完整启动命令"), false);
                            }
                        });

                        // 端口修改（跨帧持久缓冲，避免每帧 clone 覆盖用户输入）
                        if self.edit_script_port_key.as_deref() != Some(script_key.as_str()) {
                            self.edit_script_port_key = Some(script_key.clone());
                            self.edit_script_port = script::configured_port(&s);
                        }
                        ui.horizontal_wrapped(|ui| {
                            let port_locked = script_locked;
                            ui.label(egui::RichText::new(i18n::t("端口")).weak());
                            let resp = ui.add_enabled(
                                !port_locked,
                                egui::TextEdit::singleline(&mut self.edit_script_port)
                                    .desired_width(80.0),
                            );
                            let mut do_save_port = false;
                            if ui
                                .add_enabled_ui(!port_locked, |ui| {
                                    theme::small_icon_button(ui, icons::FLOPPY_DISK, i18n::t("保存端口"), false)
                                })
                                .inner
                                .on_disabled_hover_text(i18n::t("运行中或操作进行中，不能修改端口"))
                                .clicked()
                            {
                                do_save_port = true;
                            }
                            if !port_locked
                                && resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                do_save_port = true;
                            }
                            if do_save_port {
                                if let Some(n) = script::normalize_port_token(&self.edit_script_port)
                                    .parse::<u16>()
                                    .ok()
                                    .filter(|&n| n > 0)
                                {
                                    let p = n.to_string();
                                    let content = s.read_content();
                                    let new_content = script::update_port(&content, &p);
                                    match s.write_content(&new_content) {
                                        Ok(_) => {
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
                                                self.strata_params_num = None;
                                            }
                                            invalidate_script_health_cache(&s.path);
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
                                } else {
                                    self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                                }
                            }
                        });
                    });

                    ui.add_space(6.0);
                    if let Some(reason) = script_health_cached(ctx, &s.path, s.kind) {
                        theme::card_bordered(ui, theme::readable_accent(theme::ERR, th.dark), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(crate::tf!("⚠ 检测到脚本引用已失效：{}", reason))
                                            .color(theme::readable_accent(theme::ERR, th.dark)),
                                    )
                                    .wrap(),
                                );
                                if matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata)
                                    && theme::small_soft_accent_button(
                                        ui,
                                        egui_phosphor::regular::WRENCH,
                                        i18n::t("去调参修复"),
                                    )
                                    .clicked()
                                {
                                    self.tab = Tab::Tune;
                                }
                            });
                        });
                        ui.add_space(6.0);
                    }

                    theme::card(ui, |ui| {
                        for (k, v) in s.details() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(k).weak());
                            ui.add(egui::Label::new(egui::RichText::new(v).monospace().size(11.5)).wrap());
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
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(i18n::t("Strata 配置文件")).weak());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(cfg_path.display().to_string())
                                            .monospace()
                                            .size(11.5),
                                    )
                                    .wrap(),
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                use egui_phosphor::regular as icons;
                                if exists {
                                    if theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("打开所在位置"), false).clicked() {
                                        match script::reveal_file(&cfg_path) {
                                            Ok(m) => self.set_msg(m, false),
                                            Err(e) => self.set_msg(e, true),
                                        }
                                    }
                                    if theme::small_icon_button(ui, icons::FILE_CODE, i18n::t("用默认编辑器打开"), false).clicked() {
                                        match script::open_with_default_app(&cfg_path) {
                                            Ok(m) => self.set_msg(m, false),
                                            Err(e) => self.set_msg(e, true),
                                        }
                                    }
                                } else {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(i18n::t("⚠ 配置文件不存在（可能已被移动或删除）"))
                                                .color(theme::readable_accent(theme::ERR, th.dark)),
                                        )
                                        .wrap(),
                                    );
                                }
                                if ui
                                    .add_enabled_ui(!picking && !s.running && !s.loading && !action_busy && !tune_or_bench_busy, |ui| {
                                        theme::small_icon_button(ui, icons::SWAP, i18n::t("重新指定 JSON"), false)
                                    })
                                    .inner
                                    .on_disabled_hover_text(i18n::t("运行中或操作进行中，暂不可重新指定配置"))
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
                                            let disp_lbl = companion_display_label(lbl);
                                            let (chip_txt, chip_col) = if *ok {
                                                (
                                                    format!("{} ✓", disp_lbl),
                                                    theme::readable_accent(egui::Color32::from_rgb(70, 200, 120), th.dark),
                                                )
                                            } else {
                                                (
                                                    crate::tf!("⚠ {} 缺失", disp_lbl),
                                                    theme::readable_accent(theme::ERR, th.dark),
                                                )
                                            };
                                            theme::chip(ui, &chip_txt, chip_col).on_hover_text(cpath);
                                        }
                                    });
                                }
                            }
                        } else {
                            let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(i18n::t("Strata 配置文件")).weak());
                                if ui
                                    .add_enabled_ui(!picking && !s.running && !s.loading && !action_busy && !tune_or_bench_busy, |ui| {
                                        theme::small_icon_button(
                                            ui,
                                            egui_phosphor::regular::LINK_SIMPLE,
                                            i18n::t("关联 Strata 配置 (.json)"),
                                            false,
                                        )
                                    })
                                    .inner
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
                    let kind_locked = s.running
                        || s.loading
                        || self.launching.contains(&script::script_key(&s))
                        || action_busy
                        || tune_or_bench_busy;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("分类")).weak());
                        for k in [
                            script::ScriptKind::Llama,
                            script::ScriptKind::Strata,
                            script::ScriptKind::Sd,
                            script::ScriptKind::Diffusers,
                        ] {
                            let mut resp = ui
                                .add_enabled_ui(!kind_locked, |ui| theme::pill(ui, k.label(), s.kind == k))
                                .inner;
                            resp = if kind_locked {
                                resp.on_disabled_hover_text(i18n::t("运行中或操作进行中，不能改分类"))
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
                                        let new_key = new_path.to_string_lossy().to_string();
                                        script::transfer_script_key(&old_key, &new_key);
                                        invalidate_script_health_cache(&s.path);
                                        invalidate_script_health_cache(&new_path);
                                        if self.launching.remove(&old_key) {
                                            self.launching.insert(new_key.clone());
                                        }
                                        if self.was_running.remove(&old_key) {
                                            self.was_running.insert(new_key.clone());
                                        }
                                        let old_qkey = format!("s:{}", old_key);
                                        let new_qkey = format!("s:{}", new_key);
                                        if self.quick_chat_history.0 == old_qkey {
                                            self.quick_chat_history.0 = new_qkey.clone();
                                        }
                                        if let Some((rk, _)) = self.quick_chat_result.as_mut() {
                                            if *rk == old_qkey {
                                                *rk = new_qkey.clone();
                                            }
                                        }
                                        let mut chat_migrated = false;
                                        for sess in &mut self.chat_store.sessions {
                                            if sess.model_key == old_qkey {
                                                sess.model_key = new_qkey.clone();
                                                chat_migrated = true;
                                            }
                                        }
                                        if chat_migrated {
                                            let _ = self.chat_store.save();
                                        }
                                        if self.chat_ui.filter_model_key.as_deref()
                                            == Some(old_qkey.as_str())
                                        {
                                            self.chat_ui.filter_model_key = Some(new_qkey.clone());
                                        }
                                        if self.chat_ui.draft_model_key.as_deref()
                                            == Some(old_qkey.as_str())
                                        {
                                            self.chat_ui.draft_model_key = Some(new_qkey.clone());
                                        }
                                        if self.chat_ui.last_auto_model_key.as_deref()
                                            == Some(old_qkey.as_str())
                                        {
                                            self.chat_ui.last_auto_model_key = Some(new_qkey.clone());
                                        }
                                        if self.chat_ui.synced_model_key.as_deref()
                                            == Some(old_qkey.as_str())
                                        {
                                            self.chat_ui.synced_model_key = Some(new_qkey);
                                        }
                                        self.edit_key = None;
                                        self.edit_script_port_key = None;
                                        self.strata_params_num = None;
                                        self.strata_meta_path = None;
                                        self.detail_strata_cfg_key = None;
                                        self.tune_num = None;
                                        self.comfy_num = None;
                                        if self
                                            .sidebar_selected
                                            .remove(&SelectedItem::Script(s.path.clone()))
                                        {
                                            self.sidebar_selected
                                                .insert(SelectedItem::Script(new_path.clone()));
                                        }
                                        if matches!(
                                            &self.sidebar_anchor,
                                            Some(SelectedItem::Script(p)) if p == &s.path
                                        ) {
                                            self.sidebar_anchor =
                                                Some(SelectedItem::Script(new_path.clone()));
                                        }
                                        if matches!(
                                            &self.editing,
                                            Some(SelectedItem::Script(p)) if p == &s.path
                                        ) {
                                            self.editing = None;
                                        }
                                        if self.strata_monitor_pinned_key.as_deref()
                                            == Some(old_key.as_str())
                                        {
                                            self.strata_monitor_pinned_key = if k == ScriptKind::Strata {
                                                Some(new_key.clone())
                                            } else {
                                                None
                                            };
                                        }
                                        let strata_is_old = self
                                            .strata_cache
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .as_ref()
                                            .is_some_and(|(ck, _)| ck == &old_key)
                                            || self
                                                .strata_probe_at
                                                .as_ref()
                                                .is_some_and(|(ck, _)| ck == &old_key);
                                        if strata_is_old {
                                            self.reset_strata_probe_state(true);
                                        }
                                        if let Some((ref mut lk, _)) = self.last_launch {
                                            if lk == &old_key {
                                                *lk = new_key;
                                            }
                                        }
                                        self.selected =
                                            Some(SelectedItem::Script(new_path));
                                        self.refresh();
                                        self.refresh_selected_log();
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
                            ui.add(egui::Label::new(egui::RichText::new(m).monospace().size(11.5)).wrap());
                        }
                    }

                    // 备注（写回脚本的 # @note / rem @note）
                    ui.separator();
                    let note_key = format!("s:{}", script::script_key(&s));
                    if self.edit_key.as_deref() != Some(note_key.as_str()) {
                        self.edit_key = Some(note_key.clone());
                        self.edit_note = script::read_meta(&s.path, "@note").unwrap_or_default();
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("备注")).weak());
                        let note_w = (ui.available_width() - 4.0).clamp(120.0, 430.0);
                        ui.add(
                            egui::TextEdit::multiline(&mut self.edit_note)
                                .desired_rows(2)
                                .desired_width(note_w),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled_ui(!kind_locked, |ui| {
                                theme::small_icon_button(ui, egui_phosphor::regular::FLOPPY_DISK, i18n::t("保存备注"), false)
                            })
                            .inner
                            .on_disabled_hover_text(i18n::t("运行中或操作进行中，不能保存备注"))
                            .clicked()
                        {
                            match script::set_meta(&s.path, "@note", &self.edit_note) {
                                Ok(_) => self.set_msg(i18n::t("备注已保存"), false),
                                Err(e) => self.set_msg(crate::tf!("保存失败：{}", e), true),
                            }
                        }
                        if let Some((ref lm_name, _, _, _)) = linked_model_info {
                            if theme::small_icon_button(
                                ui,
                                egui_phosphor::regular::ARROW_SQUARE_OUT,
                                i18n::t("跳转模型库"),
                                false,
                            )
                            .on_hover_text(crate::tf!("查看已关联的模型库条目：{}", lm_name))
                            .clicked()
                            {
                                self.selected = Some(SelectedItem::Model(lm_name.clone()));
                                self.edit_key = None;
                                self.tab = Tab::Detail;
                                self.refresh_selected_log();
                            }
                        } else if matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata)
                            && ui
                                .add_enabled_ui(!action_busy && !tune_or_bench_busy, |ui| {
                                    theme::small_icon_button(
                                        ui,
                                        egui_phosphor::regular::FOLDER_PLUS,
                                        i18n::t("转入模型库"),
                                        false,
                                    )
                                })
                                .inner
                                .on_hover_text(i18n::t(
                                    "提取脚本中的主模型、视觉、--shard 与调优参数，一键导入为模型库条目",
                                ))
                                .on_disabled_hover_text(i18n::t("当前有启停、调优或测速任务进行中，请稍候"))
                                .clicked()
                        {
                            self.import_script_to_model_store(&s);
                        }
                    });
                    });
                    if s.running && matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata) {
                        let strata_opt = if s.kind == ScriptKind::Strata {
                            Some(UsageStrata::Script(Box::new(s.clone())))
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
                            Err(e) => {
                                self.comfy_num = None;
                                self.set_msg(crate::tf!("保存失败：{}", e), true);
                            }
                        }
                    }
                }
            }
            Tab::Monitor => {}
            Tab::Log => {
                self.log_tab(ui, &s);
            }
            Tab::Chat | Tab::Usage | Tab::Engines | Tab::Tools | Tab::Settings | Tab::Library => {}
        }
    }
}
