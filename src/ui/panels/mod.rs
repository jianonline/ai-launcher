//! 主界面主循环与面板编排（eframe::App::update、顶栏、中栏调度与全局拖放）。

use crate::*;

mod actions;
mod bg_results;
pub(crate) mod chat;
pub(crate) mod file_hash;
mod model_detail;
mod model_form;
mod monitor;
pub(crate) mod nav_rail;
mod script_detail;
mod sidebar;
mod sidebar_actions;
pub(crate) mod strata_monitor;
pub(crate) mod telemetry_chart;
pub(crate) mod tools;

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
                    let stop_blocked = self
                        .ab_bench_busy
                        .load(std::sync::atomic::Ordering::SeqCst)
                        || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self
                            .strata_tune_busy
                            .load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running
                        || self.engine_job.running;
                    if !stop_blocked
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
        let poll_interval = if self.tab == Tab::Monitor {
            std::time::Duration::from_secs(2)
        } else if has_active {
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
            let monitor_paused = self.tab == Tab::Monitor && self.strata_monitor_paused;
            if monitor_paused {
                self.monitor_last_energy_at = None;
            } else if probe_ready {
                let now = std::time::Instant::now();
                if let Some(pw) = self.status.ext.power_w.filter(|v| v.is_finite() && *v >= 0.0) {
                    if let Some(prev) = self.monitor_last_energy_at {
                        let dt_s = now.duration_since(prev).as_secs_f64().min(30.0);
                        self.monitor_energy_wh += (pw as f64) * (dt_s / 3600.0);
                    }
                    self.monitor_last_energy_at = Some(now);
                }
            }
            if !monitor_paused
                && self.last_telemetry_at.elapsed() >= std::time::Duration::from_secs(2)
            {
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
        // 自动采集所有运行中 LLM 的增量用量并按模型持久化（不依赖是否停留在「用量」页）
        if has_active {
            let usage_interval = if self.tab == Tab::Usage {
                std::time::Duration::from_secs(2)
            } else {
                std::time::Duration::from_secs(6)
            };
            self.spawn_all_running_usage_probe(ctx, usage_interval);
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
        self.sync_router_pause();

        let th = theme::Theme::from_ctx(ctx);
        self.settings_menu_toggled = false;
        self.draw_nav_rail(ctx, th);
        self.draw_top_bar(ctx, th);
        if self.tab == Tab::Detail {
            self.draw_sidebar(ctx, th);
        } else if self.tab == Tab::Chat {
            self.draw_chat_sidebar(ctx, th);
        }
        if self.tab != Tab::Monitor {
            self.strata_stream.stop();
        }
        self.draw_central_panel(ctx, th);
        self.draw_settings_popover(ctx, th);
        self.handle_drag_and_drop(ctx);
        // 统计本帧 UI 实际构建耗时，而非空闲休眠间隔 stable_dt
        self.frame_ms = frame_t0.elapsed().as_secs_f32() * 1000.0;
    }
}

impl App {
    fn draw_top_bar(&mut self, ctx: &egui::Context, th: theme::Theme) {
        let panel_resp = egui::TopBottomPanel::top("top")
            .frame(
                egui::Frame::none()
                    .fill(th.surface)
                    .inner_margin(egui::Margin::symmetric(16.0, 9.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                    ui.label(egui::RichText::new(i18n::t("模型启动器")).size(16.0).strong());
                    ui.add_space(4.0);
                    let mem_chip = if cfg!(target_os = "macos") {
                        crate::tf!("内存 {}", self.status.vram)
                    } else {
                        crate::tf!("显存 {}", self.status.vram)
                    };
                    theme::chip_mono(ui, &mem_chip, th.text_weak);
                    theme::chip_mono(ui, &self.status.temp, th.text_weak);
                    let gpu_chip = theme::chip_mono(ui, &format!("GPU {}", self.status.util), th.text_weak);
                    if cfg!(target_os = "windows") {
                        gpu_chip.on_hover_text(i18n::t(
                            "GPU 利用率（NVIDIA 低功耗 P8 空闲时按频率折算；非 N 卡自动回落 AMD/Intel 性能计数器）",
                        ));
                    }
                    let rst = self.router.status();
                    if rst.running {
                        let trunc_name = |s: &str| -> String {
                            let mut chars = s.chars();
                            let head: String = chars.by_ref().take(24).collect();
                            if chars.next().is_some() {
                                format!("{head}…")
                            } else {
                                head
                            }
                        };
                        let (kind, lbl, hover) = if let Some(sw) = &rst.switching_to {
                            (
                                theme::StatusKind::Loading,
                                crate::tf!("路由 :{} 切换 {}…", rst.port, trunc_name(sw)),
                                crate::tf!("内置 OpenAI 统一路由正在切换到 {}，点击复制接口地址", sw),
                            )
                        } else if let Some(act) = &rst.active_model {
                            (
                                theme::StatusKind::Running,
                                crate::tf!("路由 :{} · {}", rst.port, trunc_name(act)),
                                crate::tf!("内置 OpenAI 统一路由运行中（当前模型：{}），点击复制接口地址", act),
                            )
                        } else {
                            (
                                theme::StatusKind::Running,
                                crate::tf!("路由 :{}", rst.port),
                                i18n::t("内置 OpenAI 统一路由运行中，点击复制接口地址").to_string(),
                            )
                        };
                        if theme::status_badge(ui, kind, &lbl)
                            .on_hover_text(hover)
                            .clicked()
                        {
                            let url = format!("http://127.0.0.1:{}/v1", rst.port);
                            ui.ctx().copy_text(url.clone());
                            self.set_msg(crate::tf!("已复制统一路由地址：{}", url), false);
                        }
                    }
                    if let Some((_, ver)) = self.update_ready.clone() {
                        let ok_fg = theme::readable_accent(theme::OK, th.dark);
                        let btn = egui::Button::new(theme::icon_rich_job(
                            egui_phosphor::regular::ARROW_UP,
                            12.5,
                            &crate::tf!("重启更新 v{}", ver),
                            11.5,
                            ok_fg,
                        ))
                        .fill(theme::tint(theme::OK, 0.14))
                        .stroke(egui::Stroke::new(1.0_f32, theme::tint(theme::OK, 0.45)))
                        .rounding(egui::Rounding::same(12.0));
                        let resp = ui
                            .add(btn)
                            .on_hover_text(i18n::t("新版本已下载，点击前往「设置 → 关于」重启安装"));
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            self.tab = Tab::Settings;
                            self.settings_section = 3;
                        }
                    } else if let Some(upd) = self.app_update.clone() {
                        let warn_fg = theme::readable_accent(theme::WARN, th.dark);
                        let btn = egui::Button::new(theme::icon_rich_job(
                            egui_phosphor::regular::ARROW_UP,
                            12.5,
                            &crate::tf!("新版本 v{}", upd.latest),
                            11.5,
                            warn_fg,
                        ))
                        .fill(theme::tint(theme::WARN, 0.14))
                        .stroke(egui::Stroke::new(1.0_f32, theme::tint(theme::WARN, 0.45)))
                        .rounding(egui::Rounding::same(12.0));
                        let upd_tip = if upd.asset_url.is_some() {
                            i18n::t("发现新版本，点击前往「设置 → 关于」一键下载更新")
                        } else {
                            i18n::t("点击前往 GitHub Releases 下载新版本")
                        };
                        let resp = ui.add(btn).on_hover_text(upd_tip);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            if upd.asset_url.is_some() {
                                self.tab = Tab::Settings;
                                self.settings_section = 3;
                            } else {
                                open_in_browser(&upd.url);
                            }
                        }
                    }
                    if !self.message.is_empty() {
                        if ui.available_width() < 160.0 {
                            ui.end_row();
                        }
                        let msg_col = if self.message_err { theme::ERR } else { theme::OK };
                        let msg_fg = theme::readable_accent(msg_col, th.dark);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            egui::Frame::none()
                                .fill(theme::tint(msg_col, 0.10))
                                .stroke(egui::Stroke::new(1.0_f32, theme::tint(msg_col, 0.35)))
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(8.0, 2.5))
                                .show(ui, |ui| {
                                    let resp = ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&self.message)
                                                .size(12.0)
                                                .color(msg_fg),
                                        )
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                    );
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if resp.on_hover_text(&self.message).clicked() {
                                        self.message.clear();
                                        self.message_seen.clear();
                                        self.message_err = false;
                                        self.message_since = None;
                                    }
                                });
                        });
                    }
                });
            });
        // 在完整面板底边绘制 1px 分隔线，顶栏换行时也不会穿插到文字中间
        let bar_rect = panel_resp.response.rect;
        ctx.layer_painter(panel_resp.response.layer_id).line_segment(
            [
                egui::pos2(bar_rect.left(), bar_rect.bottom()),
                egui::pos2(bar_rect.right(), bar_rect.bottom()),
            ],
            egui::Stroke::new(1.0_f32, th.border),
        );
    }

    fn draw_central_panel(&mut self, ctx: &egui::Context, th: theme::Theme) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(th.bg)
                    .inner_margin(egui::Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
            let mut st = CentralActionState {
                switch_paths: None,
                action: None,
                switch_to: None,
            };

            // 未选中任何脚本或模型时，从只对单条目有效的页面自动回退到详情页。
            let (has_item, tune_ok) = self.central_nav_caps();
            if (!has_item && matches!(self.tab, Tab::Tune | Tab::Log))
                || (!tune_ok && self.tab == Tab::Tune)
            {
                self.tab = Tab::Detail;
            }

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
                let stop_all_busy = self.engine_action_busy()
                    || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self
                        .strata_tune_busy
                        .load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_running
                    || self.engine_job.running;
                egui::TopBottomPanel::bottom("runbar")
                    .frame(
                        egui::Frame::none()
                            .fill(th.surface)
                            .stroke(egui::Stroke::new(1.0_f32, th.border))
                            .rounding(egui::Rounding::same(10.0))
                            .inner_margin(egui::Margin::symmetric(12.0, 7.0))
                            .outer_margin(egui::Margin { top: 8.0, ..Default::default() }),
                    )
                    .show_inside(ui, |ui| {
                        let active_total = self
                            .scripts
                            .iter()
                            .filter(|s| s.running || s.loading)
                            .count()
                            + running_models_now.len();
                        let active_label_info: Option<(&'static str, String, bool)> = {
                            let sel_path = match &self.selected {
                                Some(SelectedItem::Script(p)) => Some(p.as_path()),
                                _ => None,
                            };
                            let sel_model = match &self.selected {
                                Some(SelectedItem::Model(n)) => Some(n.as_str()),
                                _ => None,
                            };
                            let model_info = |m: &LlamaModel| {
                                let eng = if script::resolve_engine(m) == "strata" {
                                    "strata"
                                } else {
                                    "llamacpp"
                                };
                                let (r, l, _) = self.model_state(m);
                                (eng, m.name.clone(), l && !r)
                            };
                            let script_info = |s: &ModelScript| {
                                let kind = match s.kind {
                                    script::ScriptKind::Llama => "llamacpp",
                                    script::ScriptKind::Strata => "strata",
                                    script::ScriptKind::Sd => "sd",
                                    script::ScriptKind::Diffusers => "diffusers",
                                };
                                (kind, s.name.clone(), s.loading && !s.running)
                            };
                            self.last_launch
                                .as_ref()
                                .and_then(|(k, _)| {
                                    self.scripts
                                        .iter()
                                        .find(|s| (s.running || s.loading) && script::script_key(s) == *k)
                                        .map(script_info)
                                        .or_else(|| {
                                            running_models_now
                                                .iter()
                                                .find(|m| format!("m:{}", m.name) == *k)
                                                .map(model_info)
                                        })
                                })
                                .or_else(|| {
                                    sel_path.and_then(|p| {
                                        self.scripts
                                            .iter()
                                            .find(|s| s.path == p && (s.running || s.loading))
                                            .map(script_info)
                                    })
                                })
                                .or_else(|| {
                                    sel_model.and_then(|n| {
                                        running_models_now
                                            .iter()
                                            .find(|m| m.name == n)
                                            .map(model_info)
                                    })
                                })
                                .or_else(|| {
                                    self.scripts
                                        .iter()
                                        .find(|s| s.running || s.loading)
                                        .map(script_info)
                                })
                                .or_else(|| running_models_now.first().map(model_info))
                        };
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                    if ui
                                        .add_enabled_ui(!stop_all_busy, |ui| {
                                            theme::danger_button(
                                                ui,
                                                egui_phosphor::regular::STOP_CIRCLE,
                                                i18n::t("一键停止"),
                                            )
                                        })
                                        .inner
                                        .on_disabled_hover_text(i18n::t("当前有启停、调优、测速或引擎任务进行中，请稍候"))
                                        .clicked()
                                        && !stop_all_busy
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
                                if let Some((kind, sname, is_loading)) = active_label_info {
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        let st_kind = if is_loading {
                                            theme::StatusKind::Loading
                                        } else {
                                            theme::StatusKind::Running
                                        };
                                        theme::status_badge(ui, st_kind, kind);
                                        let resp = ui
                                            .add(
                                                egui::Label::new(
                                                    egui::RichText::new(&sname)
                                                        .size(13.5)
                                                        .strong()
                                                        .color(th.text),
                                                )
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                            )
                                            .on_hover_text(i18n::t("点击复制模型名"));
                                        if resp.hovered() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if resp.clicked() {
                                            ui.ctx().copy_text(sname);
                                            self.set_msg(i18n::t("已复制模型名"), false);
                                        }
                                        if active_total > 1 {
                                            theme::chip_mono(
                                                ui,
                                                &format!("+{}", active_total - 1),
                                                th.text_weak,
                                            );
                                        }
                                    });
                                }
                            },
                        );
                    });
            }

            if self.tab == Tab::Engines {
                let t0 = std::time::Instant::now();
                self.engines_tab(ui);
                dbg_slow("engines_tab", t0);
                return;
            }
            if self.tab == Tab::Tools {
                let t0 = std::time::Instant::now();
                self.tools_tab(ctx, ui, th);
                dbg_slow("tools_tab", t0);
                return;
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
            if self.tab == Tab::Monitor {
                let t0 = std::time::Instant::now();
                self.draw_monitor_tab(ctx, ui, th);
                dbg_slow("monitor_tab", t0);
                return;
            }
            if self.tab == Tab::Usage {
                let t0 = std::time::Instant::now();
                self.usage_table_tab(ctx, ui, th);
                dbg_slow("usage_tab", t0);
                return;
            }
            if self.tab == Tab::Chat {
                let t0 = std::time::Instant::now();
                self.draw_chat_panel(ctx, ui, th, &mut st);
                dbg_slow("chat_tab", t0);
                let CentralActionState {
                    switch_paths,
                    switch_to,
                    ..
                } = st;
                if let Some(target_path) = switch_to {
                    if let Some(idx) = self.scripts.iter().position(|x| x.path == target_path) {
                        if let Some(reason) = check_script_health(&self.scripts[idx].path, self.scripts[idx].kind) {
                            invalidate_script_health_cache(&self.scripts[idx].path);
                            self.set_msg(crate::tf!("启动失败：{}", reason), true);
                        } else if !self.engine_action_busy()
                            && !self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                            && !self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                            && !self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                            && !self.bench_running
                            && !self.engine_job.running
                            && !self.switch_busy.swap(true, std::sync::atomic::Ordering::SeqCst)
                        {
                            self.router.clear_all();
                            *self.llama_stats_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            let target = self.scripts[idx].clone();
                            let tpath = target.path.clone();
                            let tkey = script::script_key(&target);
                            let all_scripts = self.scripts.clone();
                            let active_models = running_models_now.clone();
                            let paths = switch_paths.unwrap_or_default();
                            let lan_port = self.lan_port_for(target.kind);
                            let busy = self.switch_busy.clone();
                            let slot = self.switch_result.clone();
                            let ctx2 = ctx.clone();
                            self.set_msg(crate::tf!("正在切换到 {}…", target.name), false);
                            std::thread::spawn(move || {
                                let _guard = proc::BusyGuard::new(busy);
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
                return;
            }
            if matches!(self.tab, Tab::Tune | Tab::Log) {
                self.draw_target_switcher_bar(ui, th);
            }


            if let Some(s) = self.selected_script() {
                self.draw_script_panel(ctx, ui, s, &mut st);
            } else if let Some(m) = self.selected_model() {
                self.draw_model_panel(ctx, ui, th, m);
            } else {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        let t = theme::Theme::from_ctx(ui.ctx());
                        let (badge_rect, _) = ui.allocate_exact_size(
                            egui::vec2(56.0, 56.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(
                            badge_rect,
                            egui::Rounding::same(16.0),
                            theme::tint(theme::ACCENT, 0.12),
                        );
                        ui.painter().rect_stroke(
                            badge_rect,
                            egui::Rounding::same(16.0),
                            egui::Stroke::new(1.0_f32, theme::tint(theme::ACCENT, 0.28)),
                        );
                        ui.painter().text(
                            badge_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            egui_phosphor::regular::SQUARES_FOUR,
                            egui::FontId::proportional(28.0),
                            theme::readable_accent(theme::ACCENT, t.dark),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            egui::RichText::new(i18n::t("从左侧选一个模型或脚本"))
                                .size(15.0)
                                .strong()
                                .color(t.text),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(i18n::t("双击条目可以原地改名，也可直接拖入 .gguf / .strata 文件导入"))
                                    .size(12.0)
                                    .color(t.text_weak),
                            )
                            .wrap(),
                        );
                        ui.add_space(12.0);
                        if theme::soft_accent_button_sized(
                            ui,
                            egui_phosphor::regular::BOOKS,
                            i18n::t("前往模型库"),
                            egui::vec2(124.0, 32.0),
                        )
                        .clicked()
                        {
                            self.tab = Tab::Library;
                        }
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
                        || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                        || self.bench_running
                        || self.engine_job.running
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
            if self.tab == Tab::Tools {
                if self.hardlink_tool.subtab == 2 {
                    self.set_msg(
                        i18n::t("指纹反查页请粘贴 MD5 / SHA-256 哈希，拖入文件请切至「硬链接」或「查重」页"),
                        false,
                    );
                    return;
                }
                if self.hardlink_tool.subtab == 1 {
                    if self
                        .hardlink_tool
                        .dup_dedupe_busy
                        .load(std::sync::atomic::Ordering::SeqCst)
                    {
                        self.set_msg(i18n::t("正在执行硬链接去重，请等待完成后再拖入"), true);
                        return;
                    }
                    let dirs: Vec<std::path::PathBuf> =
                        raw_dropped.iter().filter(|p| p.is_dir()).cloned().collect();
                    let files: Vec<std::path::PathBuf> =
                        raw_dropped.iter().filter(|p| p.is_file()).cloned().collect();
                    if !dirs.is_empty() {
                        if self
                            .hardlink_tool
                            .dup_scan_busy
                            .load(std::sync::atomic::Ordering::SeqCst)
                        {
                            self.set_msg(i18n::t("正在扫描重复文件，请稍候…"), false);
                            return;
                        }
                        let first_s = dirs[0].display().to_string();
                        self.hardlink_tool.dup_scan_dir = first_s.clone();
                        let label = if dirs.len() == 1 {
                            first_s
                        } else {
                            crate::tf!("拖入的 {} 个目录", dirs.len())
                        };
                        self.spawn_dup_dir_scan(ctx, dirs, label);
                    } else if files.len() >= 2 {
                        if self
                            .hardlink_tool
                            .dup_pair_busy
                            .load(std::sync::atomic::Ordering::SeqCst)
                        {
                            self.set_msg(i18n::t("正在比对重复文件，请稍候…"), false);
                            return;
                        }
                        self.hardlink_tool.dup_path_a = files[0].display().to_string();
                        self.hardlink_tool.dup_path_b = files[1].display().to_string();
                        self.spawn_dup_pair_compare(ctx, files[0].clone(), files[1].clone());
                    } else if let Some(f) = files.into_iter().next() {
                        if self
                            .hardlink_tool
                            .dup_pair_busy
                            .load(std::sync::atomic::Ordering::SeqCst)
                        {
                            self.set_msg(i18n::t("正在比对重复文件，请稍候…"), false);
                            return;
                        }
                        if self.hardlink_tool.dup_path_a.trim().is_empty()
                            || !self.hardlink_tool.dup_path_b.trim().is_empty()
                        {
                            self.hardlink_tool.dup_path_a = f.display().to_string();
                            self.hardlink_tool.dup_path_b.clear();
                        } else {
                            self.hardlink_tool.dup_path_b = f.display().to_string();
                            let a = std::path::PathBuf::from(self.hardlink_tool.dup_path_a.trim());
                            self.spawn_dup_pair_compare(ctx, a, f);
                        }
                    }
                    return;
                }
                if self
                    .hardlink_tool
                    .busy
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    self.set_msg(i18n::t("正在查询硬链接，请稍候…"), false);
                    return;
                }
                if let Some(first) = raw_dropped.first().cloned() {
                    let s = first.display().to_string();
                    self.hardlink_tool.query_path = s;
                }
                let label = if raw_dropped.len() == 1 {
                    raw_dropped[0].display().to_string()
                } else {
                    crate::tf!("拖入的 {} 项", raw_dropped.len())
                };
                self.spawn_hardlink_query(ctx, raw_dropped, label);
                return;
            }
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
                                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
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
                let img_len = std::fs::metadata(&img).map(|m| m.len()).unwrap_or(0);
                if img_len == 0 {
                    self.set_msg(i18n::t("所选图片无效或为空文件"), true);
                } else if img_len > 8 * 1024 * 1024 {
                    self.set_msg(i18n::t("图片不能超过 8 MB"), true);
                } else if self.tab == Tab::Chat {
                    if self.chat_ui.streaming.is_some() {
                        self.set_msg(i18n::t("模型正在回复中，请等待完成后再更换图片"), true);
                    } else {
                        let fname = img
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("image")
                            .to_string();
                        self.chat_ui.pending_image = Some(img);
                        self.set_msg(crate::tf!("已附加图片到当前对话：{}", fname), false);
                    }
                } else if self.quick_chat_busy.load(std::sync::atomic::Ordering::Relaxed) {
                    self.set_msg(i18n::t("正在执行快速对话测试，请等待回复后再更换图片"), true);
                } else {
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
            }
            let mut_busy = self.engine_action_busy()
                || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_running
                || self.engine_job.running;
            let mut last_strata: Option<(std::path::PathBuf, bool, String)> = None;
            let mut imported_scripts: Vec<(std::path::PathBuf, String)> = Vec::new();
            let mut strata_err: Option<String> = None;
            if mut_busy && (!strata_jsons.is_empty() || !script_files.is_empty()) {
                strata_err = Some(i18n::t("正在执行调优、压测或切换操作，请稍候再导入配置或脚本").to_string());
            } else {
                for jp in strata_jsons {
                    match self.import_or_jump_strata_json(&jp, Tab::Tune) {
                        actions::StrataImportResult::Imported(p) => {
                            last_strata = Some((p, false, self.message.clone()));
                        }
                        actions::StrataImportResult::Jumped(p) => {
                            last_strata = Some((p, true, self.message.clone()));
                        }
                        actions::StrataImportResult::Failed => {
                            strata_err = Some(self.message.clone());
                        }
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
            }
            let has_strata = last_strata.is_some();
            if let Some((last, is_jumped, strata_msg)) = last_strata {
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
                self.detail_strata_cfg_key = None;
                let msg = if is_jumped || !strata_msg.is_empty() {
                    strata_msg
                } else {
                    crate::tf!("已导入 Strata 配置：{}", fname)
                };
                self.set_msg(msg, false);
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
            let has_other = !other_paths.is_empty();
            if has_other {
                self.spawn_import_scan(ctx, other_paths, false);
            }
            if let Some(e) = strata_err {
                self.set_msg(e, true);
            } else if !has_other
                && !has_image
                && !has_strata
                && imported_scripts.is_empty()
            {
                self.set_msg(
                    i18n::t("仅支持拖入 .gguf / .strata 模型文件（或文件夹）、Strata 配置 (.json) 及启动脚本 (.bat/.sh)"),
                    true,
                );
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
                egui::Color32::from_rgba_unmultiplied(12, 16, 24, 195),
            );
            let inner = screen.shrink(28.0);
            painter.rect_filled(
                inner,
                egui::Rounding::same(16.0),
                theme::tint(theme::ACCENT, 0.08),
            );
            painter.rect_stroke(
                inner,
                egui::Rounding::same(16.0),
                egui::Stroke::new(2.0_f32, theme::ACCENT),
            );
            let center = screen.center();
            painter.text(
                center - egui::vec2(0.0, 36.0),
                egui::Align2::CENTER_CENTER,
                egui_phosphor::regular::DOWNLOAD_SIMPLE,
                egui::FontId::proportional(34.0),
                theme::ACCENT,
            );
            painter.text(
                center + egui::vec2(0.0, 2.0),
                egui::Align2::CENTER_CENTER,
                if self.tab == Tab::Tools {
                    if self.hardlink_tool.subtab == 2 {
                        i18n::t("指纹反查页不支持文件拖放")
                    } else if self.hardlink_tool.subtab == 1 {
                        i18n::t("松开即可查重")
                    } else {
                        i18n::t("松开即可查询硬链接")
                    }
                } else if self.tab == Tab::Chat {
                    i18n::t("松开即可附加视觉图片")
                } else {
                    i18n::t("松开即可导入")
                },
                egui::FontId::proportional(21.0),
                egui::Color32::WHITE,
            );
            painter.text(
                center + egui::vec2(0.0, 30.0),
                egui::Align2::CENTER_CENTER,
                if self.tab == Tab::Tools {
                    if self.hardlink_tool.subtab == 2 {
                        i18n::t("请粘贴 MD5 / SHA-256 哈希，或切至「硬链接」/「查重」页再拖入文件")
                    } else if self.hardlink_tool.subtab == 1 {
                        i18n::t("支持拖入 1~2 个文件进行硬链接与 MD5/SHA-256 比对，或拖入文件夹扫描重复")
                    } else {
                        i18n::t("支持拖入任意文件（查兄弟硬链接）或文件夹（扫描目录内硬链接组）")
                    }
                } else if self.tab == Tab::Chat {
                    i18n::t("支持拖入 .png / .jpg / .webp / .gif 图片作为当前对话视觉提问")
                } else {
                    i18n::t("支持 .gguf / .strata 模型、Strata .json 配置、脚本与视觉图片")
                },
                egui::FontId::proportional(13.0),
                egui::Color32::from_rgb(205, 214, 230),
            );
        }
    }
}
