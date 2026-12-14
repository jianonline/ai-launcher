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
        let no = format!("{}{}", script::no_prefix(s.kind), s.num);
        ui.label(
            egui::RichText::new(crate::tf!("{} 号 · {}", no, s.name))
                .size(20.0)
                .strong(),
        );
        let subtitle = if s.kind == ScriptKind::Strata {
            if let Some(ref si) = s.strata_series {
                crate::tf!("Strata · {} ({}) · 端口 {}", si.series, si.component, s.port)
            } else {
                crate::tf!("{} · 端口 {}", s.kind.label(), s.port)
            }
        } else {
            crate::tf!("{} · 端口 {}", s.kind.label(), s.port)
        };
        ui.label(egui::RichText::new(subtitle).weak());
        let linked_model_info: Option<(String, bool, bool, String)> = self
            .find_linked_model_for_script(ctx, &s)
            .cloned()
            .map(|lm| {
                let (mr, ml, mp) = self.model_state(&lm);
                (lm.name, mr, ml, mp)
            });
        if let Some((ref lm_name, lm_r, lm_l, ref lm_p)) = linked_model_info {
            let mut jump_to_model = false;
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                theme::chip(
                    ui,
                    &crate::tf!("关联模型库：{}", lm_name),
                    egui::Color32::from_rgb(120, 170, 255),
                );
                if ui.small_button(i18n::t("跳转模型库")).clicked() {
                    jump_to_model = true;
                }
                if !s.running && !s.loading && (lm_r || lm_l) {
                    ui.colored_label(
                        theme::WARN,
                        crate::tf!("同模型正通过模型库「{}」运行中（:{}）", lm_name, lm_p),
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
        ui.add_space(8.0);

        // 状态卡片（窄窗自动换行防裁切）
        ui.horizontal_wrapped(|ui| {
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
        // llama 从日志字段 + /metrics 解析；strata 直接通过 HTTP GET /v1/telemetry 拉取（零子进程）。
        if s.kind == ScriptKind::Strata && (s.running || s.loading) {
            let cur_skey = script::script_key(&s);
            if s.running && !self.strata_stream.is_connected_for(&cur_skey) {
                self.spawn_strata_probe(ui.ctx(), &s);
            }
            let snap = match self
                .strata_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
            {
                Some((k, v)) if k == &cur_skey => v.clone(),
                _ => Default::default(),
            };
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
            let max_held = super::strata_monitor::single_slot_max_held_tokens(&snap);
            let occ = match (max_held, snap.context) {
                (Some(h), Some(c)) if c > 0 => {
                    format!("{:.0}%", (h as f64 / c as f64) * 100.0)
                }
                _ => dash.clone(),
            };
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                status_card(ui, i18n::t("预填速度"), &pv, egui::Color32::from_rgb(80, 200, 120));
                status_card(ui, i18n::t("解码速度"), &ev, egui::Color32::from_rgb(80, 200, 120));
                status_card(ui, i18n::t("上下文占用"), &occ, egui::Color32::from_rgb(120, 170, 255));
                status_card(ui, i18n::t("上下文"), &ctx_s, egui::Color32::from_rgb(200, 160, 255));
            });
            ui.add_space(6.0);
            let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
            if ui.add_enabled(!bg_busy, egui::Button::new(i18n::t("复制 API Token"))).clicked() {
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
        } else if s.kind == ScriptKind::Llama {
            let stats = self.llama_runtime_stats(ui.ctx(), &s.port, s.running);
            let dash = "-/-".to_string();
            let pv = if stats.prompt_speed.is_empty() { &dash } else { &stats.prompt_speed };
            let ev = if stats.eval_speed.is_empty() { &dash } else { &stats.eval_speed };
            let da = if stats.draft_accept.is_empty() { &dash } else { &stats.draft_accept };
            let kv = if stats.kv_ctx.is_empty() { &dash } else { &stats.kv_ctx };
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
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
        *switch_paths = Some(paths.clone());
        let action_busy = self.engine_action_busy();
        let tune_or_bench_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        ui.horizontal_wrapped(|ui| {
            if s.running || s.loading {
                if ui
                    .add_enabled(!action_busy, egui::Button::new(i18n::t("停止")).min_size(egui::vec2(110.0, 40.0)))
                    .clicked()
                    && !self
                        .ab_bench_busy
                        .load(std::sync::atomic::Ordering::SeqCst)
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
                if s.running && ui.add_sized([110.0, 40.0], egui::Button::new(i18n::t("打开网页"))).clicked() {
                    // 直接开服务自己带的网页（ComfyUI 是它的前端，llama/strata 是内置页），
                    // 不再用程序内置的 chat.html
                    open_in_browser(&comfy_url_with_workflow(&s));
                }
            } else if ui
                .add_enabled(!action_busy && !tune_or_bench_busy, egui::Button::new(i18n::t("▶ 启动")).min_size(egui::vec2(110.0, 40.0)))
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
            if ui
                .add_enabled(!action_busy && !tune_or_bench_busy, egui::Button::new(i18n::t("切换到此")).min_size(egui::vec2(110.0, 40.0)))
                .clicked()
            {
                // 真正的「先停别的、只留它」在闭包外面做（这里借不到 self.scripts 的写权限）
                *switch_to = Some(s.path.clone());
            }
            if action_busy || tune_or_bench_busy {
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
                    *action = Some(match script::open_folder(&out_dir) {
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
                    let api_suffix = if matches!(s.kind, ScriptKind::Sd | ScriptKind::Diffusers) {
                        "/"
                    } else {
                        "/v1"
                    };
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
                    ui.horizontal_wrapped(|ui| {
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
                            let Some(n) = self
                                .edit_script_port
                                .trim()
                                .parse::<u16>()
                                .ok()
                                .filter(|&n| n > 0)
                            else {
                                self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                                return;
                            };
                            let p = n.to_string();
                            {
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
                        ui.horizontal_wrapped(|ui| {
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
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(i18n::t("Strata 配置文件")).weak());
                                ui.monospace(cfg_path.display().to_string());
                            });
                            ui.horizontal_wrapped(|ui| {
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
                                            let disp_lbl = companion_display_label(lbl);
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
                                                *rk = new_qkey;
                                            }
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
                        if let Some((ref lm_name, _, _, _)) = linked_model_info {
                            if ui
                                .button(i18n::t("跳转模型库"))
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
            Tab::Log => {
                self.log_tab(ui, &s);
            }
            Tab::Usage => {
                let strata_opt = if s.kind == ScriptKind::Strata {
                    Some(UsageStrata::Script(Box::new(s.clone())))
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
    }
}
