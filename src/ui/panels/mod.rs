//! 主界面主循环与面板编排（eframe::App::update、顶栏、中栏调度与全局拖放）。

use crate::*;

mod actions;
mod bg_results;
mod model_detail;
mod model_form;
mod script_detail;
mod sidebar;
mod sidebar_actions;
pub(crate) mod strata_monitor;
pub(crate) mod telemetry_chart;

pub(super) struct CentralActionState {
    pub(super) switch_paths: Option<script::LaunchPaths>,
    pub(super) action: Option<(String, bool)>,
    pub(super) switch_to: Option<std::path::PathBuf>,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let frame_t0 = std::time::Instant::now();
        let _probe = FrameProbe(frame_t0, "update");
        // 处理系统托盘指令与关闭最小化到托盘
        while let Some(cmd) = self.tray.try_recv() {
            match cmd {
                tray::TrayCmd::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                tray::TrayCmd::StopAll => {
                    if !self
                        .ab_bench_busy
                        .load(std::sync::atomic::Ordering::SeqCst)
                        && !self
                            .switch_busy
                            .swap(true, std::sync::atomic::Ordering::SeqCst)
                    {
                        self.router.clear_all();
                        *self.llama_stats_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        let scripts_snap = self.scripts.clone();
                        let models_snap: Vec<LlamaModel> = self
                            .model_store
                            .models
                            .iter()
                            .filter(|m| {
                                let (r, l, _) = self.model_state(m);
                                r || l
                            })
                            .cloned()
                            .collect();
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
                            *slot.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(BgActionResult::Stop {
                                    keys: Vec::new(),
                                    msg,
                                    reset_tab: false,
                                });
                            ctx2.request_repaint();
                        });
                    }
                }
                tray::TrayCmd::Quit => {
                    self.tray_force_quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        if cfg!(target_os = "windows")
            && self.config.close_to_tray
            && !self.tray_force_quit
            && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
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
        if !self.router_strata_synced && !self.strata_bin_cached().is_empty() {
            self.router_strata_synced = true;
            self.sync_router();
        }
        if !self.startup_probed {
            self.startup_probed = true;
            self.sync_router();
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
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(BgUiResult::LanIps(ips));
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
            if self.last_telemetry_at.elapsed() >= std::time::Duration::from_secs(2) {
                self.last_telemetry_at = std::time::Instant::now();
                let live_tps = self
                    .llama_stats_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .and_then(|(_, m)| telemetry_chart::parse_first_f32(&m.eval_speed))
                    .or_else(|| {
                        self.strata_cache
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .as_ref()
                            .and_then(|(_, s)| s.answer_tok_s.map(|v| v as f32))
                    })
                    .unwrap_or(0.0);
                self.telemetry_history.push_from_status(&self.status, live_tps);
            }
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


        self.consume_bg_results(ctx);

        let th = theme::Theme::from_ctx(ctx);
        self.draw_top_bar(ctx, th);
        self.draw_sidebar(ctx, th);
        self.draw_strata_monitor_panel(ctx, th);
        self.draw_central_panel(ctx, th);
        self.handle_drag_and_drop(ctx);
        // 统计本帧 UI 实际构建耗时，而非空闲休眠间隔 stable_dt
        self.frame_ms = frame_t0.elapsed().as_secs_f32() * 1000.0;
    }
}

impl App {
    fn draw_top_bar(&mut self, ctx: &egui::Context, th: theme::Theme) {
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
                    let rst = self.router.status();
                    if rst.running {
                        ui.add_space(4.0);
                        let lbl = if let Some(sw) = &rst.switching_to {
                            crate::tf!("路由 :{} 切换 {}…", rst.port, sw)
                        } else if let Some(act) = &rst.active_model {
                            crate::tf!("路由 :{} · {}", rst.port, act)
                        } else {
                            crate::tf!("路由 :{}", rst.port)
                        };
                        let rbtn = egui::Button::new(
                            egui::RichText::new(lbl)
                                .size(11.0)
                                .color(theme::OK),
                        )
                        .rounding(egui::Rounding::same(10.0));
                        if ui
                            .add(rbtn)
                            .on_hover_text(i18n::t("内置 OpenAI 统一路由运行中，点击复制接口地址"))
                            .clicked()
                        {
                            let url = format!("http://127.0.0.1:{}/v1", rst.port);
                            ui.ctx().copy_text(url.clone());
                            self.set_msg(crate::tf!("已复制统一路由地址：{}", url), false);
                        }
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
                        if let Some(target) = self.active_strata_monitor_target() {
                            let arrow = if self.strata_monitor_open { "▸" } else { "◂" };
                            let alert_sev = if target.running() {
                                self.strata_target_alert_severity(&target.cache_key())
                            } else {
                                None
                            };
                            let dot = match alert_sev {
                                Some(_) => "⚠",
                                None if target.running() => "●",
                                None if target.loading() => "◐",
                                None => "○",
                            };
                            let lbl = format!("{} {} {}", dot, i18n::t("Strata 监控"), arrow);
                            let (txt_col, fill_col, stroke) = match alert_sev {
                                Some(strata_monitor::StrataAlertSeverity::Crit) => (
                                    theme::ERR,
                                    egui::Color32::from_rgba_unmultiplied(
                                        theme::ERR.r(),
                                        theme::ERR.g(),
                                        theme::ERR.b(),
                                        34,
                                    ),
                                    egui::Stroke::new(1.0_f32, theme::ERR),
                                ),
                                Some(strata_monitor::StrataAlertSeverity::Warn) => (
                                    theme::WARN,
                                    egui::Color32::from_rgba_unmultiplied(
                                        theme::WARN.r(),
                                        theme::WARN.g(),
                                        theme::WARN.b(),
                                        32,
                                    ),
                                    egui::Stroke::new(1.0_f32, theme::WARN),
                                ),
                                None => (
                                    if self.strata_monitor_open {
                                        theme::ACCENT
                                    } else {
                                        th.text_weak
                                    },
                                    if self.strata_monitor_open {
                                        egui::Color32::from_rgba_unmultiplied(
                                            theme::ACCENT.r(),
                                            theme::ACCENT.g(),
                                            theme::ACCENT.b(),
                                            28,
                                        )
                                    } else {
                                        th.bg
                                    },
                                    egui::Stroke::NONE,
                                ),
                            };
                            let btn = egui::Button::new(
                                egui::RichText::new(lbl)
                                    .size(11.5)
                                    .color(txt_col)
                                    .strong(),
                            )
                            .fill(fill_col)
                            .stroke(stroke)
                            .rounding(egui::Rounding::same(10.0));
                            let hover = if ctx.screen_rect().width() < 920.0 {
                                i18n::t("展开/折叠右侧 Strata 原生监控面板（当前窗口较窄，拉宽至 920px 以上自动显示）")
                            } else {
                                i18n::t("展开/折叠右侧 Strata 原生监控面板")
                            };
                            if ui.add(btn).on_hover_text(hover).clicked() {
                                self.strata_monitor_open = !self.strata_monitor_open;
                                let prev_open = self.config.strata_monitor_open;
                                self.config.strata_monitor_open = self.strata_monitor_open;
                                if !self.save_config() {
                                    self.config.strata_monitor_open = prev_open;
                                }
                                if !self.strata_monitor_open {
                                    self.strata_stream.stop();
                                }
                            }
                            ui.add_space(6.0);
                        }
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
    }

    fn draw_central_panel(&mut self, ctx: &egui::Context, th: theme::Theme) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(th.surface)
                    .inner_margin(egui::Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
            let mut st = CentralActionState {
                switch_paths: None,
                action: None,
                switch_to: None,
            };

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
                let action_busy = self.engine_action_busy();
                egui::TopBottomPanel::bottom("runbar")
                    .frame(egui::Frame::none())
                    .show_inside(ui, |ui| {
                        ui.horizontal(|ui| {
                            let active_script_info: Option<(&'static str, String)> = {
                                let sel_path = match &self.selected {
                                    Some(SelectedItem::Script(p)) => Some(p.as_path()),
                                    _ => None,
                                };
                                self.last_launch
                                    .as_ref()
                                    .and_then(|(k, _)| {
                                        self.scripts
                                            .iter()
                                            .find(|s| (s.running || s.loading) && script::script_key(s) == *k)
                                    })
                                    .or_else(|| {
                                        sel_path.and_then(|p| {
                                            self.scripts
                                                .iter()
                                                .find(|s| s.path == p && (s.running || s.loading))
                                        })
                                    })
                                    .or_else(|| self.scripts.iter().find(|s| s.running || s.loading))
                                    .map(|s| {
                                        let kind = match s.kind {
                                            script::ScriptKind::Llama => "llamacpp",
                                            script::ScriptKind::Strata => "strata",
                                            script::ScriptKind::Sd => "sd",
                                            script::ScriptKind::Diffusers => "diffusers",
                                        };
                                        (kind, s.name.clone())
                                    })
                            };
                            if let Some((kind, sname)) = active_script_info {
                                let label = egui::RichText::new(format!("{} | {}", kind, sname))
                                    .size(15.0)
                                    .color(th.text);
                                let resp = ui
                                    .add(egui::Label::new(label).sense(egui::Sense::click()))
                                    .on_hover_text(i18n::t("点击复制模型名"));
                                if resp.clicked() {
                                    ui.ctx().copy_text(sname);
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
                                            .ab_bench_busy
                                            .load(std::sync::atomic::Ordering::SeqCst)
                                        && !self
                                            .switch_busy
                                            .swap(true, std::sync::atomic::Ordering::SeqCst)
                                        {
                                            self.router.clear_all();
                                            *self
                                                .llama_stats_cache
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner()) = None;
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
                                                *slot.lock().unwrap_or_else(|e| e.into_inner()) =
                                                    Some(BgActionResult::Stop {
                                                        keys: Vec::new(),
                                                        msg,
                                                        reset_tab: true,
                                                    });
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
                self.draw_script_panel(ctx, ui, s, &mut st);
            } else if let Some(m) = self.selected_model() {
                self.draw_model_panel(ctx, ui, th, m);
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

            let CentralActionState {
                switch_paths,
                action,
                switch_to,
            } = st;
            if let Some(target_path) = switch_to {
                if let Some(idx) = self.scripts.iter().position(|x| x.path == target_path) {
                    if let Some(reason) = check_script_health(&self.scripts[idx].path, self.scripts[idx].kind) {
                        invalidate_script_health_cache(&self.scripts[idx].path);
                        self.set_msg(crate::tf!("启动失败：{}", reason), true);
                    } else if self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running
                    {
                        self.set_msg(i18n::t("正在执行调优或压测，请稍候再切换模型"), true);
                    } else if self
                        .ab_bench_busy
                        .load(std::sync::atomic::Ordering::SeqCst)
                        || self
                            .switch_busy
                            .swap(true, std::sync::atomic::Ordering::SeqCst)
                    {
                        self.set_msg(i18n::t("正在切换模型，请稍候…"), false);
                    } else {
                        self.router.clear_all();
                        *self.llama_stats_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
                                stopped_keys.push(format!("m:{}", m.name));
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
            if let Some((msg, err)) = action {
                self.launch_log.push(msg.clone());
                if self.launch_log.len() > 200 {
                    self.launch_log.drain(..50);
                }
                self.set_msg(msg, err);
            }
        });
    }

    fn handle_drag_and_drop(&mut self, ctx: &egui::Context) {
        // 全局拖拽导入：支持 .gguf / .strata 模型文件（或文件夹）、Strata 运行配置 .json 及 .bat/.sh 脚本
        let raw_dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !raw_dropped.is_empty() {
            let mut strata_jsons: Vec<std::path::PathBuf> = Vec::new();
            let mut script_files: Vec<std::path::PathBuf> = Vec::new();
            let mut image_files: Vec<std::path::PathBuf> = Vec::new();
            let mut other_paths: Vec<std::path::PathBuf> = Vec::new();
            for p in raw_dropped {
                if script::is_strata_json_config(&p) {
                    strata_jsons.push(p);
                } else if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| {
                            matches!(
                                e.to_ascii_lowercase().as_str(),
                                "png" | "jpg" | "jpeg" | "webp" | "gif"
                            )
                        })
                {
                    image_files.push(p);
                } else if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| {
                            script::script_exts()
                                .iter()
                                .any(|ext| ext.eq_ignore_ascii_case(e))
                        })
                {
                    script_files.push(p);
                } else {
                    other_paths.push(p);
                }
            }
            let has_image = !image_files.is_empty();
            if let Some(img) = image_files.into_iter().next() {
                let fname = img
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("image")
                    .to_string();
                self.quick_chat_image = Some(img);
                if self.quick_chat_prompt.trim().is_empty()
                    || self.quick_chat_prompt == i18n::t("你好，请用一句话介绍一下你自己。")
                {
                    self.quick_chat_prompt = i18n::t("请简要描述这张图片里的内容。").to_string();
                }
                self.set_msg(crate::tf!("已挂载视觉测试图片：{}（请在快速对话测试中点发送）", fname), false);
            }
            let mut imported_strata: Vec<std::path::PathBuf> = Vec::new();
            let mut imported_scripts: Vec<(std::path::PathBuf, String)> = Vec::new();
            let mut strata_err: Option<String> = None;
            for jp in strata_jsons {
                if !self.import_or_jump_strata_json(&jp, Tab::Tune) {
                    strata_err = Some(self.message.clone());
                } else if let Some(SelectedItem::Script(p)) = &self.selected {
                    imported_strata.push(p.clone());
                }
            }
            for sp in script_files {
                match self.import_script_file(&sp) {
                    Ok((dst, msg)) => {
                        imported_scripts.push((dst, msg));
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
                self.strata_cfg_path = None;
                self.set_msg(crate::tf!("已导入 Strata 配置：{}", fname), false);
            } else if let Some((last, msg)) = imported_scripts.last().cloned() {
                self.selected = Some(SelectedItem::Script(last));
                self.tab = Tab::Detail;
                self.tune_num = None;
                self.strata_meta_path = None;
                self.strata_params_num = None;
                self.strata_cfg_path = None;
                self.refresh_selected_log();
                self.set_msg(msg, false);
            }
            if !other_paths.is_empty() {
                self.spawn_import_scan(ctx, other_paths, false);
            } else if !has_image && imported_strata.is_empty() && imported_scripts.is_empty() {
                if let Some(e) = strata_err {
                    self.set_msg(e, true);
                } else {
                    self.set_msg(
                        i18n::t("仅支持拖入 .gguf / .strata 模型文件（或文件夹）、Strata 配置 (.json) 及启动脚本 (.bat/.sh)"),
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
                i18n::t("松开即可导入（支持 .gguf / .strata 模型、Strata .json 配置与 .bat/.sh 脚本）"),
                egui::FontId::proportional(20.0),
                egui::Color32::WHITE,
            );
        }
    }
}
