//! 独立「监测」页面：
//! - 非 Strata 引擎（llama.cpp / ComfyUI / SD）：展示双排状态栏 + 60 秒趋势图 + 硬件摘要。
//! - Strata 引擎：还原 Strata 原版全宽监控大屏（概览/详细切换、保存快照、模型状态、4×2 KPI 卡片、能耗/风扇/频率、上下文占用圆环 + 最近请求 + 对话缓存）。

use super::strata_monitor::{
    evaluate_strata_alerts, highest_strata_alert, single_slot_max_held_tokens, StrataAlertSeverity,
    StrataMonitorTarget,
};
use crate::*;
use egui_phosphor::regular as icons;
use std::time::{Duration, Instant};

impl App {
    /// 单条目页（调参 / 日志 / 用量）顶部轻量目标切换条，方便在隐藏侧边栏时直接切换模型或脚本。
    pub(super) fn draw_target_switcher_bar(&mut self, ui: &mut egui::Ui, th: theme::Theme) {
        let mut next_sel: Option<SelectedItem> = None;
        let current_label = self.current_target_label();
        egui::Frame::none()
            .fill(th.surface)
            .stroke(egui::Stroke::new(1.0_f32, th.border))
            .rounding(egui::Rounding::same(10.0))
            .inner_margin(egui::Margin::symmetric(12.0, 6.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::icon_label(ui, icons::CUBE, 14.0, th.text_weak);
                    ui.label(
                        egui::RichText::new(i18n::t("当前目标"))
                            .size(12.0)
                            .color(th.text_weak),
                    );
                    let sw_w = (ui.available_width() - 10.0)
                        .clamp(120.0, 380.0)
                        .min((ui.available_width() - 10.0).max(80.0));
                    egui::ComboBox::from_id_salt("global_target_switcher")
                        .width(sw_w)
                        .selected_text(egui::RichText::new(&current_label).size(12.5).strong())
                        .show_ui(ui, |ui| {
                            self.render_target_combo_items(ui, &mut next_sel);
                        });
                });
            });
        ui.add_space(8.0);
        if let Some(sel) = next_sel {
            self.apply_monitor_target_selection(sel);
        }
    }

    fn current_target_label(&self) -> String {
        if let Some(s) = self.selected_script() {
            let no = format!("{}{}", script::no_prefix(s.kind), s.num);
            let eff_port = script::port_override_for(&script::script_key(&s))
                .unwrap_or_else(|| s.port.clone());
            format!("{} {} (:{})", no, s.name, eff_port)
        } else if let Some(m) = self.selected_model() {
            let (_, _, port) = self.model_state(&m);
            format!("{} (:{})", m.name, port)
        } else {
            i18n::t("未选择目标").to_string()
        }
    }

    fn apply_monitor_target_selection(&mut self, sel: SelectedItem) {
        self.selected = Some(sel);
        self.edit_key = None;
        self.strata_monitor_paused = false;
        self.refresh_selected_log();
    }

    fn render_target_combo_items(
        &self,
        ui: &mut egui::Ui,
        next_sel: &mut Option<SelectedItem>,
    ) {
        for s in &self.scripts {
            let item = SelectedItem::Script(s.path.clone());
            let selected = self.selected.as_ref() == Some(&item);
            let dot = if s.running {
                "●"
            } else if s.loading {
                "◐"
            } else {
                "○"
            };
            let no = format!("{}{}", script::no_prefix(s.kind), s.num);
            let eng = match s.kind {
                ScriptKind::Llama => "llama",
                ScriptKind::Strata => "strata",
                ScriptKind::Sd => "ComfyUI",
                ScriptKind::Diffusers => "SD",
            };
            let eff_port = script::port_override_for(&script::script_key(s))
                .unwrap_or_else(|| s.port.clone());
            let lbl = format!("{} [{}] {} {} :{}", dot, eng, no, s.name, eff_port);
            if ui.selectable_label(selected, lbl).clicked() {
                *next_sel = Some(item);
            }
        }
        for m in &self.model_store.models {
            let item = SelectedItem::Model(m.name.clone());
            let selected = self.selected.as_ref() == Some(&item);
            let (r, l, port) = self.model_state(m);
            let dot = if r {
                "●"
            } else if l {
                "◐"
            } else {
                "○"
            };
            let eng = if script::resolve_engine(m) == "strata" {
                "strata"
            } else {
                "llama"
            };
            let lbl = format!("{} [{}] {} :{}", dot, eng, m.name, port);
            if ui.selectable_label(selected, lbl).clicked() {
                *next_sel = Some(item);
            }
        }
    }

    fn resolve_monitor_strata_target(&self) -> Option<StrataMonitorTarget> {
        if let Some(s) = self.selected_script() {
            if s.kind == ScriptKind::Strata {
                return Some(StrataMonitorTarget::Script(Box::new(s)));
            }
            return None;
        }
        if let Some(m) = self.selected_model() {
            let strata_bin = self.strata_bin_cached();
            let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
            if script::resolve_engine(&m) == "strata"
                && !script::can_fallback_strata_to_llama(&m, &strata_bin, &llama_dir)
            {
                let (running, loading, port) = self.model_state(&m);
                return Some(StrataMonitorTarget::Model {
                    model: Box::new(m),
                    running,
                    loading,
                    port,
                });
            }
            return None;
        }
        self.active_strata_monitor_target()
    }

    pub(super) fn draw_monitor_tab(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        th: theme::Theme,
    ) {
        if let Some(target) = self.resolve_monitor_strata_target() {
            self.draw_strata_monitor_page(ctx, ui, th, target);
        } else {
            self.draw_standard_monitor_page(ctx, ui, th);
        }
    }

    // ==================== 非 Strata：统一 Strata 风格大屏 ====================

    fn draw_standard_monitor_page(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        th: theme::Theme,
    ) {
        let mut next_sel: Option<SelectedItem> = None;

        enum StdTarget {
            Script(Box<ModelScript>),
            Model {
                model: Box<LlamaModel>,
                running: bool,
                loading: bool,
                port: String,
            },
            Overview,
        }

        let target = if let Some(s) = self.selected_script() {
            StdTarget::Script(Box::new(s))
        } else if let Some(m) = self.selected_model() {
            let (running, loading, port) = self.model_state(&m);
            StdTarget::Model {
                model: Box::new(m),
                running,
                loading,
                port,
            }
        } else {
            StdTarget::Overview
        };

        let (target_title, port_str, running, loading, is_llama, llama_port) = match &target {
            StdTarget::Script(s) => {
                let eff_port = script::port_override_for(&script::script_key(s))
                    .unwrap_or_else(|| s.port.clone());
                let is_l = s.kind == ScriptKind::Llama;
                (
                    s.name.clone(),
                    eff_port.clone(),
                    s.running,
                    s.loading,
                    is_l,
                    is_l.then_some(eff_port),
                )
            }
            StdTarget::Model {
                model,
                running,
                loading,
                port,
            } => (
                model.name.clone(),
                port.clone(),
                *running,
                *loading,
                true,
                Some(port.clone()),
            ),
            StdTarget::Overview => (
                i18n::t("系统概览").to_string(),
                "—".to_string(),
                false,
                false,
                false,
                None,
            ),
        };

        if !running && self.strata_monitor_paused {
            self.strata_monitor_paused = false;
        }
        let stats = if let Some(ref lp) = llama_port {
            self.llama_runtime_stats(ctx, lp, running)
        } else {
            script::RuntimeStats::default()
        };

        // 顶部头栏（与 Strata 监控大屏统一：监控 + 模型名称 + 目标切换器 | 保存快照 + 暂停/恢复 + 概览/详细）
        let hdr_w = ui.available_width();
        let sub_name = if running && !stats.model_alias.is_empty() {
            stats.model_alias.as_str()
        } else if !matches!(target, StdTarget::Overview) {
            target_title.as_str()
        } else {
            i18n::t("未加载模型")
        };
        let draw_std_left = |ui: &mut egui::Ui, max_combo: f32, next_sel: &mut Option<SelectedItem>| {
            ui.label(egui::RichText::new(i18n::t("监控")).size(15.5).strong());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(sub_name)
                        .size(12.5)
                        .color(th.text_weak),
                )
                .truncate(),
            );
            ui.add_space(4.0);
            let combo_w = (ui.available_width() - 12.0).clamp(110.0, max_combo);
            egui::ComboBox::from_id_salt("monitor_std_target_sel")
                .width(combo_w)
                .selected_text(egui::RichText::new(self.current_target_label()).size(11.5))
                .show_ui(ui, |ui| {
                    self.render_target_combo_items(ui, next_sel);
                });
        };
        let draw_std_right = |ui: &mut egui::Ui,
                              monitor_detailed: &mut bool,
                              paused: &mut bool,
                              llama_stats_at: &mut Option<(String, std::time::Instant)>,
                              pending_msg: &mut Option<(String, bool)>| {
            if theme::icon_button(ui, icons::CAMERA, i18n::t("保存快照"), false).clicked() {
                let payload = serde_json::json!({
                    "target": target_title,
                    "port": port_str,
                    "running": running,
                    "gpu": {
                        "name": self.status.ext.gpu_name,
                        "vram": self.status.vram,
                        "temp": self.status.temp,
                        "util": self.status.util,
                        "power_w": self.status.ext.power_w,
                        "power_limit_w": self.status.ext.power_limit_w,
                        "fan_pct": self.status.ext.fan_pct,
                        "clock_mhz": self.status.ext.clock_mhz,
                        "pcie_gen": self.status.ext.pcie_gen,
                        "pcie_width": self.status.ext.pcie_width,
                        "energy_wh": if self.monitor_energy_wh.is_finite() {
                            self.monitor_energy_wh
                        } else {
                            0.0
                        },
                    },
                    "host": {
                        "cpu_pct": self.status.ext.cpu_pct,
                        "cpu_info": self.status.ext.cpu_info,
                        "ram_used_gb": self.status.ext.ram_used_gb,
                        "ram_total_gb": self.status.ext.ram_total_gb,
                    },
                    "llama": {
                        "model_alias": stats.model_alias,
                        "prompt_speed": stats.prompt_speed,
                        "eval_speed": stats.eval_speed,
                        "draft_accept": stats.draft_accept,
                        "kv_ctx": stats.kv_ctx,
                        "n_ctx": stats.n_ctx,
                        "total_slots": stats.total_slots,
                        "requests_processing": stats.requests_processing,
                        "requests_deferred": stats.requests_deferred,
                        "kv_cache_usage_ratio": stats.kv_cache_usage_ratio,
                        "kv_cache_tokens": stats.kv_cache_tokens,
                        "prompt_tokens_total": stats.prompt_tokens_total,
                        "predicted_tokens_total": stats.predicted_tokens_total,
                    }
                });
                let pretty = serde_json::to_string_pretty(&payload).unwrap_or_default();
                ctx.copy_text(pretty);
                *pending_msg = Some((i18n::t("已复制监控快照 JSON 到剪贴板").to_string(), false));
            }
            if running && is_llama {
                let (p_icon, p_lbl) = if *paused {
                    (icons::PLAY, i18n::t("恢复采样"))
                } else {
                    (icons::PAUSE, i18n::t("暂停采样"))
                };
                if theme::small_icon_button(ui, p_icon, p_lbl, *paused).clicked() {
                    *paused = !*paused;
                    if !*paused {
                        *llama_stats_at = None;
                    }
                }
            }
            theme::btn_divider(ui);
            egui::Frame::none()
                .fill(th.control)
                .stroke(egui::Stroke::new(1.0_f32, th.border))
                .rounding(egui::Rounding::same(16.0))
                .inner_margin(egui::Margin::symmetric(3.0, 2.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if draw_seg_pill(ui, th, i18n::t("概览"), !*monitor_detailed).clicked() {
                            *monitor_detailed = false;
                        }
                        if draw_seg_pill(ui, th, i18n::t("详细"), *monitor_detailed).clicked() {
                            *monitor_detailed = true;
                        }
                    });
                });
        };
        let mut pending_msg: Option<(String, bool)> = None;
        let mut md = self.monitor_detailed;
        let mut mp = self.strata_monitor_paused;
        let mut la = self.llama_stats_at.clone();
        if hdr_w >= 760.0 {
            ui.allocate_ui_with_layout(
                egui::vec2(hdr_w, 30.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    draw_std_right(ui, &mut md, &mut mp, &mut la, &mut pending_msg);
                    let lw = ui.available_width().max(120.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(lw, 30.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| draw_std_left(ui, 220.0, &mut next_sel),
                    );
                },
            );
        } else {
            ui.horizontal_wrapped(|ui| draw_std_left(ui, 220.0, &mut next_sel));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                draw_std_right(ui, &mut md, &mut mp, &mut la, &mut pending_msg);
            });
        }
        self.monitor_detailed = md;
        self.strata_monitor_paused = mp;
        self.llama_stats_at = la;
        if let Some((msg, err)) = pending_msg {
            self.set_msg(msg, err);
        }
        ui.add_space(10.0);

        egui::ScrollArea::vertical()
            .id_salt("std_monitor_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. 全宽「模型状态」卡片
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let (st_kind, st_txt, sub_txt, bar_frac, bar_col) = if loading && !running {
                        (
                            theme::StatusKind::Loading,
                            i18n::t("加载中"),
                            i18n::t("正在启动并加载模型权重…"),
                            0.35_f32,
                            theme::WARN,
                        )
                    } else if matches!(target, StdTarget::Overview) {
                        (
                            theme::StatusKind::Stopped,
                            i18n::t("系统概览"),
                            i18n::t("硬件与系统实时遥测（点击上方目标切换运行实例）"),
                            0.0_f32,
                            theme::ACCENT,
                        )
                    } else if !running {
                        (
                            theme::StatusKind::Stopped,
                            i18n::t("已停止"),
                            i18n::t("服务未启动"),
                            0.0_f32,
                            theme::ACCENT,
                        )
                    } else if is_llama && stats.requests_processing.unwrap_or(0) > 0 {
                        (
                            theme::StatusKind::Running,
                            i18n::t("推理中"),
                            i18n::t("正在处理推理请求"),
                            0.68_f32,
                            theme::OK,
                        )
                    } else {
                        (
                            theme::StatusKind::Running,
                            i18n::t("空闲"),
                            i18n::t("等待请求"),
                            0.0_f32,
                            theme::OK,
                        )
                    };

                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(i18n::t("模型状态")).size(14.0).strong());
                        ui.add_space(6.0);
                        theme::status_badge(ui, st_kind, st_txt);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let tgt_lbl = if port_str == "—" {
                                target_title.clone()
                            } else {
                                format!("{} :{}", target_title, port_str)
                            };
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&tgt_lbl)
                                        .size(11.5)
                                        .monospace()
                                        .color(th.text_weak),
                                )
                                .truncate(),
                            )
                            .on_hover_text(tgt_lbl);
                        });
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(egui::RichText::new(sub_txt).size(12.0).color(th.text_weak))
                            .wrap(),
                    );
                    ui.add_space(8.0);
                    draw_thin_bar(ui, th, bar_frac, theme::readable_accent(bar_col, th.dark));

                    if running && is_llama {
                        let def_n = stats.requests_deferred.unwrap_or(0);
                        let kv_high = stats.kv_cache_usage_ratio.is_some_and(|r| r >= 0.85);
                        if def_n > 0 || kv_high {
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if def_n > 0 {
                                    theme::chip(
                                        ui,
                                        &crate::tf!("排队等待请求 {} 个", fmt_num(def_n)),
                                        theme::readable_accent(theme::WARN, th.dark),
                                    );
                                }
                                if let Some(r) = stats.kv_cache_usage_ratio.filter(|&v| v >= 0.85) {
                                    let col = if r >= 0.95 {
                                        theme::readable_accent(theme::ERR, th.dark)
                                    } else {
                                        theme::readable_accent(theme::WARN, th.dark)
                                    };
                                    theme::chip(
                                        ui,
                                        &crate::tf!("KV 缓存占用 {}%", format!("{:.0}", r * 100.0)),
                                        col,
                                    );
                                }
                            });
                        }
                    }
                });
                ui.add_space(10.0);

                // 2. KPI 卡片网格（概览前 4 张，详细全部 8 张 4×2）
                let avail_w = ui.available_width();
                let cols = if avail_w >= 860.0 { 4 } else if avail_w >= 380.0 { 2 } else { 1 };
                let gap = 10.0;
                let card_w = ((avail_w - gap * (cols - 1) as f32) / cols as f32).max(120.0);
                let card_h = (ui.text_style_height(&egui::TextStyle::Body) * 7.2).max(132.0);

                let hist_samples = self.telemetry_history.samples();
                let ext = &self.status.ext;

                let vram_pts: Vec<f32> = hist_samples.iter().map(|s| s.vram_used_gb).collect();
                let util_pts: Vec<f32> = hist_samples.iter().map(|s| s.util_pct).collect();
                let temp_pts: Vec<f32> = hist_samples.iter().map(|s| s.temp_c).collect();
                let power_pts: Vec<f32> = hist_samples.iter().map(|s| s.power_w).collect();
                let cpu_pts: Vec<f32> = hist_samples.iter().map(|s| s.cpu_pct).collect();
                let decode_pts: Vec<f32> = hist_samples.iter().map(|s| s.decode_tps).collect();

                let col_green = theme::readable_accent(egui::Color32::from_rgb(34, 197, 94), th.dark);
                let col_amber = theme::readable_accent(egui::Color32::from_rgb(245, 158, 11), th.dark);
                let col_indigo = theme::readable_accent(theme::ACCENT, th.dark);
                let col_err = theme::readable_accent(theme::ERR, th.dark);

                let render_card = |ui: &mut egui::Ui, idx: usize| match idx {
                    0 => draw_speed_kpi_card(
                        ui,
                        th,
                        card_w,
                        card_h,
                        stats.eval_tps,
                        stats.prompt_tps,
                        &decode_pts,
                        col_green,
                        running,
                        loading,
                        false,
                    ),
                    1..=6 => draw_hardware_kpi_card(
                        ui,
                        th,
                        card_w,
                        card_h,
                        idx,
                        &self.status,
                        &util_pts,
                        &vram_pts,
                        &temp_pts,
                        &power_pts,
                        &cpu_pts,
                        col_green,
                        col_amber,
                        col_indigo,
                    ),
                    _ if is_llama => {
                        let (kv_ok, kv_val, kv_unit, kv_sub, kv_col) =
                            if let Some(ratio) = stats
                                .kv_cache_usage_ratio
                                .filter(|r| r.is_finite())
                                .map(|r| r.clamp(0.0, 1.0))
                            {
                                let col = if ratio >= 0.92 {
                                    col_err
                                } else if ratio >= 0.80 {
                                    col_amber
                                } else {
                                    col_indigo
                                };
                                let sub = match (stats.requests_processing, stats.total_slots) {
                                    (Some(a), Some(t)) => {
                                        crate::tf!("活跃槽位 {}/{}", fmt_num(a), fmt_num(t))
                                    }
                                    _ if !stats.kv_ctx.is_empty() => {
                                        crate::tf!("上下文上限 {}", stats.kv_ctx)
                                    }
                                    _ => i18n::t("KV 缓存使用率").to_string(),
                                };
                                (
                                    true,
                                    format!("{:.0}", ratio * 100.0),
                                    "%",
                                    sub,
                                    col,
                                )
                            } else if !stats.kv_ctx.is_empty() {
                                let sub = stats
                                    .total_slots
                                    .map(|t| crate::tf!("{} 个并发槽位", fmt_num(t)))
                                    .unwrap_or_else(|| i18n::t("上下文槽位容量").to_string());
                                (true, stats.kv_ctx.clone(), "", sub, col_indigo)
                            } else {
                                (
                                    false,
                                    "—".to_string(),
                                    "",
                                    i18n::t("暂无 KV / 槽位数据").to_string(),
                                    col_indigo,
                                )
                            };
                        draw_kpi_card(
                            ui,
                            th,
                            card_w,
                            card_h,
                            icons::DATABASE,
                            i18n::t("KV 缓存"),
                            kv_ok,
                            &kv_val,
                            kv_unit,
                            &kv_sub,
                            &[],
                            None,
                            kv_col,
                        );
                    }
                    _ => {
                        let (ram_ok, ram_val, ram_unit, ram_sub) =
                            match (ext.ram_used_gb, ext.ram_total_gb) {
                                (Some(u), Some(t)) if t > 0.0 => (
                                    true,
                                    format!("{:.1}", u),
                                    format!("/ {:.0} GB", t),
                                    i18n::t("处理器系统内存").to_string(),
                                ),
                                _ => (
                                    false,
                                    "—".to_string(),
                                    String::new(),
                                    i18n::t("处理器系统内存").to_string(),
                                ),
                            };
                        draw_kpi_card(
                            ui,
                            th,
                            card_w,
                            card_h,
                            icons::STACK,
                            i18n::t("系统内存"),
                            ram_ok,
                            &ram_val,
                            &ram_unit,
                            &ram_sub,
                            &[],
                            None,
                            col_indigo,
                        );
                    }
                };

                let total_cards = if self.monitor_detailed { 8 } else { 4 };
                let mut idx = 0usize;
                while idx < total_cards {
                    if idx > 0 {
                        ui.add_space(gap);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for c in 0..cols {
                            if idx + c < total_cards {
                                render_card(ui, idx + c);
                            }
                        }
                    });
                    idx += cols;
                }

                if self.monitor_detailed {
                    ui.add_space(10.0);
                    // 3. 3 列硬件摘要条卡（复用 Strata 共享条）
                    draw_hardware_summary_strip(ui, th, avail_w, self.monitor_energy_wh, ext);
                }

                ui.add_space(10.0);

                // 4. 双栏主体：左侧「上下文占用」+ 右侧「推理指标与槽位 / 运行概览」
                let safe_kv_ratio = stats
                    .kv_cache_usage_ratio
                    .filter(|r| r.is_finite())
                    .map(|r| r.clamp(0.0, 1.0));
                let ctx_pct = safe_kv_ratio
                    .map(|r| r as f32)
                    .or_else(|| match (stats.kv_cache_tokens, stats.n_ctx) {
                        (Some(k), Some(c)) if c > 0 => Some((k as f32 / c as f32).clamp(0.0, 1.0)),
                        _ => None,
                    });
                let kv_held = stats.kv_cache_tokens.or_else(|| {
                    match (safe_kv_ratio, stats.n_ctx) {
                        (Some(r), Some(c)) => Some((r * c as f64).round().max(0.0) as u64),
                        _ => None,
                    }
                });
                let draw_std_context_card = |ui: &mut egui::Ui| {
                    draw_context_ring_card(
                        ui,
                        th,
                        ctx_pct,
                        kv_held,
                        stats.n_ctx,
                        ext,
                        col_green,
                    );
                };

                let draw_std_detail_card = |ui: &mut egui::Ui| {
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(216.0);
                        let card_title = if is_llama {
                            i18n::t("推理指标与槽位")
                        } else {
                            i18n::t("运行概览")
                        };
                        ui.label(egui::RichText::new(card_title).size(13.5).strong());
                        ui.add_space(8.0);
                        let wide_cells = ui.available_width() >= 480.0;
                        let draw_kv = |ui: &mut egui::Ui, label: &str, val: &str, col: egui::Color32| {
                            ui.vertical(|ui| {
                                ui.label(egui::RichText::new(label).size(11.5).color(th.text_weak));
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(val)
                                            .size(13.5)
                                            .monospace()
                                            .strong()
                                            .color(col),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(val);
                            });
                        };
                        fn or_dash(s: &str) -> &str {
                            if s.is_empty() { "—" } else { s }
                        }
                        if is_llama {
                            let act_txt = stats
                                .requests_processing
                                .map(fmt_num)
                                .unwrap_or_else(|| "—".to_string());
                            let def_n = stats.requests_deferred.unwrap_or(0);
                            let def_txt = stats
                                .requests_deferred
                                .map(fmt_num)
                                .unwrap_or_else(|| "—".to_string());
                            let slot_txt = match (stats.requests_processing, stats.total_slots) {
                                (Some(a), Some(t)) => format!("{} / {}", fmt_num(a), fmt_num(t)),
                                (_, Some(t)) => fmt_num(t),
                                _ => "—".to_string(),
                            };
                            let alias_txt = or_dash(&stats.model_alias);
                            let p_txt = or_dash(&stats.prompt_speed);
                            let e_txt = or_dash(&stats.eval_speed);
                            let d_txt = or_dash(&stats.draft_accept);
                            let k_txt = or_dash(&stats.kv_ctx);

                            if wide_cells {
                                ui.columns(4, |cols| {
                                    draw_kv(&mut cols[0], i18n::t("预填速度"), p_txt, col_green);
                                    draw_kv(&mut cols[1], i18n::t("解码速度"), e_txt, col_green);
                                    draw_kv(&mut cols[2], i18n::t("草稿接受率"), d_txt, col_indigo);
                                    draw_kv(&mut cols[3], i18n::t("KV 上下文"), k_txt, th.text);
                                });
                                ui.add_space(12.0);
                                ui.columns(4, |cols| {
                                    draw_kv(&mut cols[0], i18n::t("活跃请求"), &act_txt, th.text);
                                    draw_kv(
                                        &mut cols[1],
                                        i18n::t("排队请求"),
                                        &def_txt,
                                        if def_n > 0 { col_amber } else { th.text },
                                    );
                                    draw_kv(&mut cols[2], i18n::t("并发槽位"), &slot_txt, th.text);
                                    draw_kv(&mut cols[3], i18n::t("模型标识"), alias_txt, th.text_weak);
                                });
                            } else {
                                ui.columns(2, |cols| {
                                    draw_kv(&mut cols[0], i18n::t("预填速度"), p_txt, col_green);
                                    draw_kv(&mut cols[1], i18n::t("解码速度"), e_txt, col_green);
                                });
                                ui.add_space(8.0);
                                ui.columns(2, |cols| {
                                    draw_kv(&mut cols[0], i18n::t("草稿接受率"), d_txt, col_indigo);
                                    draw_kv(&mut cols[1], i18n::t("KV 上下文"), k_txt, th.text);
                                });
                                ui.add_space(8.0);
                                ui.columns(2, |cols| {
                                    draw_kv(&mut cols[0], i18n::t("活跃 / 并发槽位"), &slot_txt, th.text);
                                    draw_kv(
                                        &mut cols[1],
                                        i18n::t("排队请求"),
                                        &def_txt,
                                        if def_n > 0 { col_amber } else { th.text },
                                    );
                                });
                            }
                            ui.add_space(12.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(i18n::t(
                                        "数据由运行日志尾部与 llama-server /metrics /props 实时聚合；需要更详尽的槽位分布请在运行参数启用 --metrics。",
                                    ))
                                    .size(11.5)
                                    .color(th.text_muted),
                                )
                                .wrap(),
                            );
                        } else {
                            let state_lbl = if running {
                                i18n::t("运行中")
                            } else if loading {
                                i18n::t("加载中")
                            } else {
                                i18n::t("已停止")
                            };
                            let state_col = if running {
                                col_green
                            } else if loading {
                                col_amber
                            } else {
                                th.text_weak
                            };
                            let cpu_txt = ext
                                .cpu_pct
                                .map(|c| format!("{:.0}%", c))
                                .unwrap_or_else(|| "—".to_string());
                            let ram_txt = match (ext.ram_used_gb, ext.ram_total_gb) {
                                (Some(u), Some(t)) => format!("{:.1} / {:.0} GB", u, t),
                                _ => "—".to_string(),
                            };
                            ui.columns(2, |cols| {
                                draw_kv(&mut cols[0], i18n::t("状态"), state_lbl, state_col);
                                draw_kv(&mut cols[1], i18n::t("端口"), &port_str, th.text);
                            });
                            ui.add_space(10.0);
                            ui.columns(2, |cols| {
                                draw_kv(&mut cols[0], "CPU", &cpu_txt, th.text);
                                draw_kv(&mut cols[1], i18n::t("系统内存"), &ram_txt, th.text);
                            });
                        }
                    });
                };

                if avail_w >= 760.0 {
                    let left_w = (avail_w * 0.30).clamp(220.0, 320.0);
                    let right_w = (avail_w - left_w - gap).max(320.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            draw_std_context_card,
                        );
                        ui.allocate_ui_with_layout(
                            egui::vec2(right_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            draw_std_detail_card,
                        );
                    });
                } else {
                    draw_std_context_card(ui);
                    ui.add_space(10.0);
                    draw_std_detail_card(ui);
                }

                if is_llama {
                    ui.add_space(10.0);
                    // 5. 底部全宽「累计推理统计」卡片（呼应 Strata「对话缓存」卡片）
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new(i18n::t("累计推理统计")).size(13.5).strong());
                        ui.add_space(8.0);
                        let p_tot_txt = stats
                            .prompt_tokens_total
                            .map(|n| format!("{} tokens", fmt_num(n)))
                            .unwrap_or_else(|| "—".to_string());
                        let g_tot_txt = stats
                            .predicted_tokens_total
                            .map(|n| format!("{} tokens", fmt_num(n)))
                            .unwrap_or_else(|| "—".to_string());
                        let draft_tot_txt = match (stats.draft_accepted, stats.draft_offered) {
                            (Some(a), Some(o)) if o > 0 => format!(
                                "{} / {} ({:.1}%)",
                                fmt_num(a),
                                fmt_num(o),
                                (a.min(o) as f64 / o as f64) * 100.0
                            ),
                            _ => "—".to_string(),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(i18n::t("本次累计提示词"))
                                    .size(12.0)
                                    .color(th.text_weak),
                            );
                            ui.label(
                                egui::RichText::new(p_tot_txt)
                                    .size(12.0)
                                    .monospace()
                                    .strong(),
                            );
                            ui.add_space(12.0);
                            ui.label(
                                egui::RichText::new(i18n::t("本次累计输出"))
                                    .size(12.0)
                                    .color(th.text_weak),
                            );
                            ui.label(
                                egui::RichText::new(g_tot_txt)
                                    .size(12.0)
                                    .monospace()
                                    .strong(),
                            );
                            ui.add_space(12.0);
                            ui.label(
                                egui::RichText::new(i18n::t("投机草稿"))
                                    .size(12.0)
                                    .color(th.text_weak),
                            );
                            ui.label(
                                egui::RichText::new(draft_tot_txt)
                                    .size(12.0)
                                    .monospace()
                                    .color(th.text),
                            );
                        });
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(i18n::t(
                                    "与上方「上下文占用」联动展示当前会话与进程生命周期内的推理累计吞吐。",
                                ))
                                .size(11.5)
                                .color(th.text_muted),
                            )
                            .wrap(),
                        );
                    });
                }

                // 6. 详细模式：保留 60 秒硬件与解码趋势多曲线卡片
                if self.monitor_detailed && self.telemetry_history.len() >= 2 {
                    ui.add_space(10.0);
                    self.telemetry_history.draw_card(ui, th);
                }
            });

        if let Some(sel) = next_sel {
            self.apply_monitor_target_selection(sel);
        }
    }

    // ==================== Strata：原版监控大屏 ====================

    fn draw_strata_monitor_page(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        th: theme::Theme,
        target: StrataMonitorTarget,
    ) {
        let target_key = target.cache_key();
        let running = target.running();
        let loading = target.loading();

        if running && !self.strata_monitor_paused {
            self.strata_stream
                .ensure_running(ctx, &target, &self.strata_cache, &self.strata_probe_fails);
            if !self.strata_stream.is_connected_for(&target_key) {
                match &target {
                    StrataMonitorTarget::Script(s) => self.spawn_strata_probe(ctx, s),
                    StrataMonitorTarget::Model { model, port, .. } => {
                        self.spawn_strata_model_probe(ctx, model, port);
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(1500));
            }
        } else {
            self.strata_stream.stop();
        }

        let sse_live = !self.strata_monitor_paused && self.strata_stream.is_connected_for(&target_key);
        let (snap_opt, probe_seq_now): (Option<script::StrataSnapshot>, u64) = {
            let g = self.strata_cache.lock().unwrap_or_else(|e| e.into_inner());
            let snap = match g.as_ref() {
                Some((k, v)) if k == &target_key => Some(v.clone()),
                _ => None,
            };
            let pseq = self.strata_probe_seq.load(std::sync::atomic::Ordering::Acquire);
            (snap, pseq)
        };

        if running && !self.strata_monitor_paused {
            if let Some(ref snap) = snap_opt {
                if snap.probe_status != script::StrataProbeStatus::AuthRequired {
                    let probe_at = self
                        .strata_probe_at
                        .as_ref()
                        .filter(|(k, _)| k == &target_key)
                        .map(|(_, t)| *t);
                    let (probe_seq, stream_seq) = if sse_live {
                        (None, Some(self.strata_stream.seq()))
                    } else {
                        (Some(probe_seq_now), None)
                    };
                    self.strata_monitor_history.ingest(
                        &target_key,
                        probe_at,
                        probe_seq,
                        stream_seq,
                        snap,
                        Instant::now(),
                    );
                }
            }
        }

        if !running && !loading && self.strata_monitor_paused {
            self.strata_monitor_paused = false;
        }
        let snap = if running || loading {
            snap_opt.unwrap_or_default()
        } else {
            script::StrataSnapshot::default()
        };
        let mut next_sel: Option<SelectedItem> = None;

        // 顶部头栏：监控 + 模型名称 + 目标切换器 | 概览/详细切换 + 保存快照
        let hdr_w = ui.available_width();
        let sub_name = if !snap.model_id.is_empty() {
            snap.model_id.clone()
        } else if running || loading {
            target.title()
        } else {
            i18n::t("未加载模型").to_string()
        };
        let draw_strata_left = |ui: &mut egui::Ui, max_combo: f32, next_sel: &mut Option<SelectedItem>| {
            ui.label(egui::RichText::new(i18n::t("监控")).size(15.5).strong());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&sub_name)
                        .size(12.5)
                        .color(th.text_weak),
                )
                .truncate(),
            );
            ui.add_space(4.0);
            let combo_w = (ui.available_width() - 12.0).clamp(110.0, max_combo);
            egui::ComboBox::from_id_salt("monitor_strata_target_sel")
                .width(combo_w)
                .selected_text(egui::RichText::new(self.current_target_label()).size(11.5))
                .show_ui(ui, |ui| {
                    self.render_target_combo_items(ui, next_sel);
                });
        };
        let draw_strata_right = |ui: &mut egui::Ui,
                                 monitor_detailed: &mut bool,
                                 paused: &mut bool,
                                 strata_probe_at: &mut Option<(String, Instant)>,
                                 pending_msg: &mut Option<(String, bool)>| {
            if theme::icon_button(ui, icons::CAMERA, i18n::t("保存快照"), false).clicked() {
                let payload = serde_json::json!({
                    "target": target.title(),
                    "port": target.port(),
                    "running": running,
                    "gpu": {
                        "name": self.status.ext.gpu_name,
                        "vram": self.status.vram,
                        "temp": self.status.temp,
                        "util": self.status.util,
                        "power_w": self.status.ext.power_w,
                        "power_limit_w": self.status.ext.power_limit_w,
                        "fan_pct": self.status.ext.fan_pct,
                        "clock_mhz": self.status.ext.clock_mhz,
                        "pcie_gen": self.status.ext.pcie_gen,
                        "pcie_width": self.status.ext.pcie_width,
                        "energy_wh": if self.monitor_energy_wh.is_finite() {
                            self.monitor_energy_wh
                        } else {
                            0.0
                        },
                    },
                    "host": {
                        "cpu_pct": self.status.ext.cpu_pct,
                        "cpu_info": self.status.ext.cpu_info,
                        "ram_used_gb": self.status.ext.ram_used_gb,
                        "ram_total_gb": self.status.ext.ram_total_gb,
                    },
                    "strata": {
                        "instance_state": snap.instance_state,
                        "model_id": snap.model_id,
                        "prefill_tok_s": snap.prefill_tok_s,
                        "answer_tok_s": snap.answer_tok_s,
                        "context": snap.context,
                        "held_tokens": snap.held_tokens,
                        "active": snap.active,
                        "slots": snap.slots,
                        "totals_requests": snap.totals_requests,
                        "totals_prompt_tokens": snap.totals_prompt_tokens,
                        "totals_output_tokens": snap.totals_output_tokens,
                        "last_hit_rate": snap.last_hit_rate,
                        "last_pcie_share": snap.last_pcie_share,
                        "last_ram_blobs": snap.last_ram_blobs,
                        "last_file_blobs": snap.last_file_blobs,
                        "last_file_mb": snap.last_file_mb,
                        "last_drafts_offered": snap.last_drafts_offered,
                        "last_drafts_accepted": snap.last_drafts_accepted,
                        "totals_drafts_offered": snap.totals_drafts_offered,
                        "totals_drafts_accepted": snap.totals_drafts_accepted,
                    }
                });
                let pretty = serde_json::to_string_pretty(&payload).unwrap_or_default();
                ctx.copy_text(pretty);
                *pending_msg = Some((i18n::t("已复制监控快照 JSON 到剪贴板").to_string(), false));
            }
            if running {
                let (p_icon, p_lbl) = if *paused {
                    (icons::PLAY, i18n::t("恢复采样"))
                } else {
                    (icons::PAUSE, i18n::t("暂停采样"))
                };
                if theme::small_icon_button(ui, p_icon, p_lbl, *paused).clicked() {
                    *paused = !*paused;
                    if !*paused {
                        *strata_probe_at = None;
                    }
                }
            }
            theme::btn_divider(ui);
            egui::Frame::none()
                .fill(th.control)
                .stroke(egui::Stroke::new(1.0_f32, th.border))
                .rounding(egui::Rounding::same(16.0))
                .inner_margin(egui::Margin::symmetric(3.0, 2.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if draw_seg_pill(ui, th, i18n::t("概览"), !*monitor_detailed).clicked() {
                            *monitor_detailed = false;
                        }
                        if draw_seg_pill(ui, th, i18n::t("详细"), *monitor_detailed).clicked() {
                            *monitor_detailed = true;
                        }
                    });
                });
        };
        let mut pending_msg: Option<(String, bool)> = None;
        let mut md = self.monitor_detailed;
        let mut mp = self.strata_monitor_paused;
        let mut spa = self.strata_probe_at.clone();
        if hdr_w >= 760.0 {
            ui.allocate_ui_with_layout(
                egui::vec2(hdr_w, 30.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    draw_strata_right(ui, &mut md, &mut mp, &mut spa, &mut pending_msg);
                    let lw = ui.available_width().max(120.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(lw, 30.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| draw_strata_left(ui, 220.0, &mut next_sel),
                    );
                },
            );
        } else {
            ui.horizontal_wrapped(|ui| draw_strata_left(ui, 220.0, &mut next_sel));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                draw_strata_right(ui, &mut md, &mut mp, &mut spa, &mut pending_msg);
            });
        }
        self.monitor_detailed = md;
        self.strata_monitor_paused = mp;
        self.strata_probe_at = spa;
        if let Some((msg, err)) = pending_msg {
            self.set_msg(msg, err);
        }
        ui.add_space(10.0);

        egui::ScrollArea::vertical()
            .id_salt("strata_full_monitor_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. 全宽「模型状态」卡片
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let (st_kind, st_txt, sub_txt, bar_frac, bar_col) = if loading && !running {
                        (
                            theme::StatusKind::Loading,
                            i18n::t("加载中"),
                            i18n::t("正在启动并加载模型权重…"),
                            0.35_f32,
                            theme::WARN,
                        )
                    } else if !running {
                        (
                            theme::StatusKind::Stopped,
                            i18n::t("已停止"),
                            i18n::t("服务未启动"),
                            0.0_f32,
                            theme::ACCENT,
                        )
                    } else if snap.probe_status == script::StrataProbeStatus::AuthRequired {
                        (
                            theme::StatusKind::Error,
                            i18n::t("需鉴权"),
                            i18n::t("请在「引擎」页填写全局 Strata API Key"),
                            1.0_f32,
                            theme::ERR,
                        )
                    } else if snap.active.unwrap_or(0) > 0 {
                            (
                                theme::StatusKind::Running,
                                i18n::t("推理中"),
                                i18n::t("正在处理推理请求"),
                                0.68_f32,
                                theme::OK,
                            )
                        } else {
                            (
                                theme::StatusKind::Running,
                                i18n::t("空闲"),
                                i18n::t("等待请求"),
                                0.0_f32,
                                theme::OK,
                            )
                        };

                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(i18n::t("模型状态")).size(14.0).strong());
                        ui.add_space(6.0);
                        theme::status_badge(ui, st_kind, st_txt);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let tgt_lbl = format!("{} :{}", target.title(), target.port());
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&tgt_lbl)
                                        .size(11.5)
                                        .monospace()
                                        .color(th.text_weak),
                                )
                                .truncate(),
                            )
                            .on_hover_text(tgt_lbl);
                        });
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(egui::RichText::new(sub_txt).size(12.0).color(th.text_weak))
                            .wrap(),
                    );
                    ui.add_space(8.0);
                    draw_thin_bar(ui, th, bar_frac, theme::readable_accent(bar_col, th.dark));

                    if running {
                        let alerts = evaluate_strata_alerts(&snap);
                        if highest_strata_alert(&alerts).is_some() {
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                for al in alerts.iter().take(3) {
                                    let col = match al.severity {
                                        StrataAlertSeverity::Crit => {
                                            theme::readable_accent(theme::ERR, th.dark)
                                        }
                                        StrataAlertSeverity::Warn => {
                                            theme::readable_accent(theme::WARN, th.dark)
                                        }
                                    };
                                    theme::chip(ui, &al.summary, col);
                                }
                            });
                        }
                    }
                });
                ui.add_space(10.0);

                // 2. KPI 卡片网格（概览展示前 4 张，详细展示全部 8 张 4×2）
                let avail_w = ui.available_width();
                let cols = if avail_w >= 860.0 { 4 } else if avail_w >= 380.0 { 2 } else { 1 };
                let gap = 10.0;
                let card_w = ((avail_w - gap * (cols - 1) as f32) / cols as f32).max(120.0);
                let card_h = (ui.text_style_height(&egui::TextStyle::Body) * 7.2).max(132.0);

                let hist_samples = self.telemetry_history.samples();
                let rate_samples = self.strata_monitor_history.samples();
                let ext = &self.status.ext;

                let vram_pts: Vec<f32> = hist_samples.iter().map(|s| s.vram_used_gb).collect();
                let util_pts: Vec<f32> = hist_samples.iter().map(|s| s.util_pct).collect();
                let temp_pts: Vec<f32> = hist_samples.iter().map(|s| s.temp_c).collect();
                let power_pts: Vec<f32> = hist_samples.iter().map(|s| s.power_w).collect();
                let cpu_pts: Vec<f32> = hist_samples.iter().map(|s| s.cpu_pct).collect();
                let speed_pts: Vec<f32> = rate_samples
                    .iter()
                    .map(|s| s.answer_tps.max(s.agg_tps))
                    .collect();

                let col_green = theme::readable_accent(egui::Color32::from_rgb(34, 197, 94), th.dark);
                let col_amber = theme::readable_accent(egui::Color32::from_rgb(245, 158, 11), th.dark);
                let col_indigo = theme::readable_accent(theme::ACCENT, th.dark);

                let eff_decode_tps = snap
                    .answer_tok_s
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .or_else(|| {
                        self.strata_monitor_history
                            .last_agg_tps
                            .filter(|v| v.is_finite() && *v > 0.0)
                    })
                    .or_else(|| {
                        snap.recent_requests.first().and_then(|r| {
                            match (r.generated_tokens, r.duration_s) {
                                (Some(g), Some(d)) if g > 0 && d.is_finite() && d > 0.05 => {
                                    Some(g as f64 / d)
                                }
                                _ => None,
                            }
                        })
                    })
                    .or(snap.answer_tok_s);
                let strata_auth_err = snap.probe_status == script::StrataProbeStatus::AuthRequired;

                let render_card = |ui: &mut egui::Ui, idx: usize| match idx {
                    0 => draw_speed_kpi_card(
                        ui,
                        th,
                        card_w,
                        card_h,
                        eff_decode_tps,
                        snap.prefill_tok_s,
                        &speed_pts,
                        col_green,
                        running,
                        loading,
                        strata_auth_err,
                    ),
                    1..=6 => draw_hardware_kpi_card(
                        ui,
                        th,
                        card_w,
                        card_h,
                        idx,
                        &self.status,
                        &util_pts,
                        &vram_pts,
                        &temp_pts,
                        &power_pts,
                        &cpu_pts,
                        col_green,
                        col_amber,
                        col_indigo,
                    ),
                    _ => {
                        let (disk_ok, disk_val, disk_unit, disk_sub, disk_col) =
                            if snap.last_file_mb.is_some() || snap.last_file_blobs.is_some() {
                                let mb = snap.last_file_mb.unwrap_or(0.0);
                                let blobs = snap.last_file_blobs.unwrap_or(0);
                                let sub = if blobs == 0 && mb <= 0.05 {
                                    i18n::t("0 硬盘读取（常驻 RAM/显存）").to_string()
                                } else {
                                    crate::tf!("{} 块专家从 SSD 流式读取", fmt_num(blobs))
                                };
                                let col = if blobs == 0 && mb <= 0.05 {
                                    col_green
                                } else {
                                    col_amber
                                };
                                (true, format!("{:.1}", mb), "MB", sub, col)
                            } else {
                                (
                                    false,
                                    "—".to_string(),
                                    "",
                                    i18n::t("读取吞吐量").to_string(),
                                    col_indigo,
                                )
                            };
                        draw_kpi_card(
                            ui,
                            th,
                            card_w,
                            card_h,
                            icons::HARD_DRIVES,
                            i18n::t("磁盘读取"),
                            disk_ok,
                            &disk_val,
                            disk_unit,
                            &disk_sub,
                            &[],
                            None,
                            disk_col,
                        );
                    }
                };

                let total_cards = if self.monitor_detailed { 8 } else { 4 };
                let mut idx = 0usize;
                while idx < total_cards {
                    if idx > 0 {
                        ui.add_space(gap);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for c in 0..cols {
                            if idx + c < total_cards {
                                render_card(ui, idx + c);
                            }
                        }
                    });
                    idx += cols;
                }
                if self.monitor_detailed {
                    ui.add_space(10.0);
                    // 3. 3 列硬件摘要条卡
                    draw_hardware_summary_strip(ui, th, avail_w, self.monitor_energy_wh, ext);
                }

                ui.add_space(10.0);

                // 4. 双栏主体：左侧「上下文占用」+ 右侧「最近请求」
                let draw_context_card = |ui: &mut egui::Ui| {
                    let max_held = single_slot_max_held_tokens(&snap);
                    let ctx_pct = match (max_held, snap.context) {
                        (Some(h), Some(c)) if c > 0 => Some((h as f32 / c as f32).clamp(0.0, 1.0)),
                        _ => None,
                    };
                    draw_context_ring_card(
                        ui,
                        th,
                        ctx_pct,
                        max_held,
                        snap.context,
                        ext,
                        col_green,
                    );
                };

                let draw_recent_requests_card = |ui: &mut egui::Ui| {
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(216.0);
                        ui.label(egui::RichText::new(i18n::t("最近请求")).size(13.5).strong());
                        ui.add_space(8.0);
                        let mut rows: Vec<&script::StrataRequestInfo> = Vec::new();
                        rows.extend(snap.active_requests.iter());
                        rows.extend(snap.recent_requests.iter());

                        egui::ScrollArea::horizontal()
                            .id_salt("strata_recent_reqs_x")
                            .show(ui, |ui| {
                                egui::Grid::new("strata_recent_reqs_grid")
                                    .num_columns(7)
                                    .spacing([18.0, 8.0])
                                    .show(ui, |ui| {
                                        for h in [
                                            i18n::t("时间"),
                                            i18n::t("状态"),
                                            i18n::t("提示词"),
                                            i18n::t("已复用"),
                                            i18n::t("输出"),
                                            i18n::t("词元/秒"),
                                            i18n::t("时长"),
                                        ] {
                                            ui.label(
                                                egui::RichText::new(h)
                                                    .size(11.5)
                                                    .color(th.text_muted),
                                            );
                                        }
                                        ui.end_row();

                                        if rows.is_empty() {
                                            ui.label(
                                                egui::RichText::new(i18n::t("暂无请求"))
                                                    .size(12.0)
                                                    .color(th.text_weak),
                                            );
                                            for _ in 0..6 {
                                                ui.label("");
                                            }
                                            ui.end_row();
                                        } else {
                                            for req in rows.iter().take(8) {
                                                let tm = if req.id.is_empty() {
                                                    "—".to_string()
                                                } else {
                                                    req.id.chars().take(10).collect()
                                                };
                                                let st_lbl = if !req.outcome.is_empty() {
                                                    req.outcome.as_str()
                                                } else if !req.state.is_empty() {
                                                    req.state.as_str()
                                                } else {
                                                    "—"
                                                };
                                                let st_col = match st_lbl.to_ascii_lowercase().as_str()
                                                {
                                                    "ok" | "done" | "completed" | "finished" => {
                                                        theme::readable_accent(theme::OK, th.dark)
                                                    }
                                                    "running" | "prefill" | "decode" | "active" => {
                                                        theme::readable_accent(theme::ACCENT, th.dark)
                                                    }
                                                    "error" | "failed" | "timeout" | "rejected" => {
                                                        theme::readable_accent(theme::ERR, th.dark)
                                                    }
                                                    _ => th.text_weak,
                                                };
                                                let pt = req
                                                    .prompt_tokens
                                                    .map(fmt_num)
                                                    .unwrap_or_else(|| "—".to_string());
                                                let ru = req
                                                    .reused_tokens
                                                    .map(fmt_num)
                                                    .unwrap_or_else(|| "—".to_string());
                                                let ot = req
                                                    .generated_tokens
                                                    .map(fmt_num)
                                                    .unwrap_or_else(|| "—".to_string());
                                                let tps = match (req.generated_tokens, req.duration_s) {
                                                    (Some(g), Some(d)) if d.is_finite() && d > 0.05 => {
                                                        format!("{:.1}", g as f64 / d)
                                                    }
                                                    _ => "—".to_string(),
                                                };
                                                let dur = req
                                                    .duration_s
                                                    .filter(|d| d.is_finite() && *d >= 0.0)
                                                    .map(|d| format!("{:.2}s", d))
                                                    .unwrap_or_else(|| "—".to_string());

                                                let id_lbl = ui.label(
                                                    egui::RichText::new(tm)
                                                        .size(11.5)
                                                        .monospace()
                                                        .color(th.text_weak),
                                                );
                                                if !req.id.is_empty() {
                                                    id_lbl.on_hover_text(&req.id);
                                                }
                                                ui.label(
                                                    egui::RichText::new(st_lbl)
                                                        .size(11.5)
                                                        .color(st_col),
                                                );
                                                ui.label(
                                                    egui::RichText::new(pt).size(11.5).monospace(),
                                                );
                                                ui.label(
                                                    egui::RichText::new(ru)
                                                        .size(11.5)
                                                        .monospace()
                                                        .color(th.text_weak),
                                                );
                                                ui.label(
                                                    egui::RichText::new(ot).size(11.5).monospace(),
                                                );
                                                ui.label(
                                                    egui::RichText::new(tps)
                                                        .size(11.5)
                                                        .monospace()
                                                        .color(col_green),
                                                );
                                                ui.label(
                                                    egui::RichText::new(dur)
                                                        .size(11.5)
                                                        .monospace()
                                                        .color(th.text_weak),
                                                );
                                                ui.end_row();
                                            }
                                        }
                                    });
                            });
                    });
                };

                if avail_w >= 760.0 {
                    let left_w = (avail_w * 0.30).clamp(220.0, 320.0);
                    let right_w = (avail_w - left_w - gap).max(320.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            draw_context_card,
                        );
                        ui.allocate_ui_with_layout(
                            egui::vec2(right_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            draw_recent_requests_card,
                        );
                    });
                } else {
                    draw_context_card(ui);
                    ui.add_space(10.0);
                    draw_recent_requests_card(ui);
                }

                // 4.5. Strata 0.2.32 四级专家调度与投机采样遥测卡（有任意指标时展示）
                let has_tier_metrics = snap.last_hit_rate.is_some()
                    || snap.last_pcie_share.is_some()
                    || snap.last_ram_blobs.is_some()
                    || snap.last_file_blobs.is_some()
                    || snap.last_file_mb.is_some()
                    || snap.last_drafts_offered.is_some()
                    || snap.totals_drafts_offered.is_some();
                if has_tier_metrics {
                    ui.add_space(10.0);
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(i18n::t("四级专家调度与投机采样"))
                                .size(13.5)
                                .strong(),
                        );
                        ui.add_space(8.0);
                        let col_err = theme::readable_accent(theme::ERR, th.dark);
                        let hit_txt = snap
                            .last_hit_rate
                            .filter(|v| v.is_finite() && *v >= 0.0)
                            .map(|r| format!("{:.1}%", r * 100.0))
                            .unwrap_or_else(|| "—".to_string());
                        let hit_col = match snap.last_hit_rate {
                            Some(r) if r >= 0.70 => col_green,
                            Some(r) if r >= 0.40 => col_amber,
                            Some(_) => col_err,
                            None => th.text_weak,
                        };
                        let pcie_txt = snap
                            .last_pcie_share
                            .filter(|v| v.is_finite() && *v >= 0.0)
                            .map(|r| format!("{:.1}%", r * 100.0))
                            .unwrap_or_else(|| "—".to_string());
                        let ram_b = snap.last_ram_blobs.unwrap_or(0);
                        let ssd_b = snap.last_file_blobs.unwrap_or(0);
                        let ssd_mb = snap.last_file_mb.unwrap_or(0.0);
                        let blob_txt = if snap.last_ram_blobs.is_some()
                            || snap.last_file_blobs.is_some()
                            || snap.last_file_mb.is_some()
                        {
                            format!(
                                "RAM {} · SSD {} ({:.1} MB)",
                                fmt_num(ram_b),
                                fmt_num(ssd_b),
                                ssd_mb
                            )
                        } else {
                            "—".to_string()
                        };
                        let blob_col = if ssd_b > 0 || ssd_mb > 0.5 {
                            col_amber
                        } else {
                            th.text
                        };
                        let (draft_txt, draft_sub) = match (
                            snap.last_drafts_offered.filter(|&o| o > 0),
                            snap.last_drafts_accepted,
                            snap.totals_drafts_offered.filter(|&o| o > 0),
                            snap.totals_drafts_accepted,
                        ) {
                            (Some(lo), Some(la), Some(to), Some(ta)) => (
                                format!(
                                    "{:.1}% ({}/{})",
                                    (la.min(lo) as f64 / lo as f64) * 100.0,
                                    fmt_num(la),
                                    fmt_num(lo)
                                ),
                                Some(crate::tf!(
                                    "累计 {}%",
                                    format!("{:.1}", (ta.min(to) as f64 / to as f64) * 100.0)
                                )),
                            ),
                            (Some(lo), Some(la), _, _) => (
                                format!(
                                    "{:.1}% ({}/{})",
                                    (la.min(lo) as f64 / lo as f64) * 100.0,
                                    fmt_num(la),
                                    fmt_num(lo)
                                ),
                                None,
                            ),
                            (_, _, Some(to), Some(ta)) => (
                                format!(
                                    "{:.1}% ({}/{})",
                                    (ta.min(to) as f64 / to as f64) * 100.0,
                                    fmt_num(ta),
                                    fmt_num(to)
                                ),
                                None,
                            ),
                            _ => ("—".to_string(), None),
                        };

                        let draw_metric_cell = |ui: &mut egui::Ui,
                                                title: &str,
                                                val: &str,
                                                col: egui::Color32,
                                                sub: Option<&str>| {
                            ui.vertical(|ui| {
                                ui.label(egui::RichText::new(title).size(11.5).color(th.text_weak));
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(val)
                                            .size(13.5)
                                            .monospace()
                                            .strong()
                                            .color(col),
                                    )
                                    .wrap(),
                                );
                                if let Some(s) = sub {
                                    ui.label(egui::RichText::new(s).size(10.5).color(th.text_muted));
                                }
                            });
                        };

                        if avail_w >= 640.0 {
                            ui.columns(4, |cols| {
                                draw_metric_cell(
                                    &mut cols[0],
                                    i18n::t("显存热点命中率"),
                                    &hit_txt,
                                    hit_col,
                                    None,
                                );
                                draw_metric_cell(
                                    &mut cols[1],
                                    i18n::t("PCIe 搬运占比"),
                                    &pcie_txt,
                                    th.text,
                                    None,
                                );
                                draw_metric_cell(
                                    &mut cols[2],
                                    i18n::t("RAM / SSD 专家块"),
                                    &blob_txt,
                                    blob_col,
                                    None,
                                );
                                draw_metric_cell(
                                    &mut cols[3],
                                    i18n::t("投机草稿接受率"),
                                    &draft_txt,
                                    col_green,
                                    draft_sub.as_deref(),
                                );
                            });
                        } else {
                            draw_metric_cell(ui, i18n::t("显存热点命中率"), &hit_txt, hit_col, None);
                            ui.add_space(6.0);
                            draw_metric_cell(ui, i18n::t("PCIe 搬运占比"), &pcie_txt, th.text, None);
                            ui.add_space(6.0);
                            draw_metric_cell(ui, i18n::t("RAM / SSD 专家块"), &blob_txt, blob_col, None);
                            ui.add_space(6.0);
                            draw_metric_cell(
                                ui,
                                i18n::t("投机草稿接受率"),
                                &draft_txt,
                                col_green,
                                draft_sub.as_deref(),
                            );
                        }
                    });
                }

                ui.add_space(10.0);

                // 5. 底部全宽「对话缓存」卡片
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new(i18n::t("对话缓存")).size(13.5).strong());
                    ui.add_space(8.0);
                    let last_reused = snap
                        .recent_requests
                        .first()
                        .and_then(|r| r.reused_tokens);
                    let total_reused: u64 = snap
                        .recent_requests
                        .iter()
                        .filter_map(|r| r.reused_tokens)
                        .fold(0u64, u64::saturating_add);
                    let last_txt = match last_reused {
                        Some(r) if r > 0 => crate::tf!("复用 {} tokens", fmt_num(r)),
                        _ => i18n::t("未报告复用情况").to_string(),
                    };
                    let tot_txt = if total_reused > 0 {
                        format!("{} tokens", fmt_num(total_reused))
                    } else {
                        "—".to_string()
                    };
                    let reused_lbl = if snap.recent_requests.is_empty() {
                        i18n::t("近期请求复用量").to_string()
                    } else {
                        crate::tf!("近期 {} 条请求复用量", snap.recent_requests.len())
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(i18n::t("上次请求"))
                                .size(12.0)
                                .color(th.text_weak),
                        );
                        ui.label(egui::RichText::new(last_txt).size(12.0).color(th.text));
                        ui.add_space(12.0);
                        ui.label(
                            egui::RichText::new(reused_lbl)
                                .size(12.0)
                                .color(th.text_weak),
                        );
                        ui.label(
                            egui::RichText::new(tot_txt)
                                .size(12.0)
                                .monospace()
                                .strong(),
                        );
                    });
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t("引擎报告提示词复用时，将显示缓存详情。"))
                                .size(11.5)
                                .color(th.text_muted),
                        )
                        .wrap(),
                    );
                });

                // 6. 详细模式附加：槽位与活动事件折叠排查区
                if self.monitor_detailed
                    && (!snap.slot_rows.is_empty()
                        || !self.strata_monitor_history.merged_events.is_empty())
                {
                    ui.add_space(10.0);
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::CollapsingHeader::new(
                            egui::RichText::new(i18n::t("槽位与活动事件")).size(13.0).strong(),
                        )
                        .id_salt("strata_full_slots_events")
                        .default_open(false)
                        .show(ui, |ui| {
                            if !snap.slot_rows.is_empty() {
                                for row in &snap.slot_rows {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!("#{}", row.index))
                                                .size(11.5)
                                                .monospace()
                                                .strong(),
                                        );
                                        if !row.state.is_empty() {
                                            theme::chip(ui, &row.state, th.text_weak);
                                        }
                                        if let Some(h) = row.held_tokens {
                                            ui.label(
                                                egui::RichText::new(format!("KV {}", fmt_num(h)))
                                                    .size(11.5)
                                                    .monospace(),
                                            );
                                        }
                                        if let Some(t) = row.tok_s.filter(|v| v.is_finite() && *v >= 0.0) {
                                            ui.label(
                                                egui::RichText::new(format!("{:.1} t/s", t))
                                                    .size(11.5)
                                                    .monospace()
                                                    .color(col_green),
                                            );
                                        }
                                    });
                                }
                            }
                            if !self.strata_monitor_history.merged_events.is_empty() {
                                ui.add_space(6.0);
                                for ev in self.strata_monitor_history.merged_events.iter().rev().take(10) {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "[{}] {} {}",
                                                ev.ts, ev.kind, ev.detail
                                            ))
                                            .size(11.0)
                                            .monospace()
                                            .color(th.text_weak),
                                        )
                                        .wrap(),
                                    );
                                }
                            }
                        });
                    });
                }
            });

        if let Some(sel) = next_sel {
            self.apply_monitor_target_selection(sel);
        }
    }
}

// ==================== 监测页原生绘图辅助组件 ====================

/// Strata 与 llama.cpp 共用的 KPI 槽位 1..=6（GPU 负载 / 显存 / 温度 / 功率 / PCIe / CPU）。
#[allow(clippy::too_many_arguments)]
fn draw_hardware_kpi_card(
    ui: &mut egui::Ui,
    th: theme::Theme,
    card_w: f32,
    card_h: f32,
    slot: usize,
    status: &system::SystemStatus,
    util_pts: &[f32],
    vram_pts: &[f32],
    temp_pts: &[f32],
    power_pts: &[f32],
    cpu_pts: &[f32],
    col_green: egui::Color32,
    col_amber: egui::Color32,
    col_indigo: egui::Color32,
) {
    let ext = &status.ext;
    let (vram_used, vram_tot) = super::telemetry_chart::parse_vram_pair(&status.vram);
    let util_num = super::telemetry_chart::parse_first_f32(&status.util);
    let temp_num = super::telemetry_chart::parse_first_f32(&status.temp);
    let gpu_sub = if ext.gpu_name.is_empty() {
        i18n::t("本机 GPU").to_string()
    } else {
        ext.gpu_name.clone()
    };

    match slot {
        1 => {
            let (u_val, u_unit, u_ok) = match util_num {
                Some(u) => (format!("{:.0}", u), "%", true),
                None => ("—".to_string(), "", false),
            };
            draw_kpi_card(
                ui,
                th,
                card_w,
                card_h,
                icons::CPU,
                i18n::t("GPU 负载"),
                u_ok,
                &u_val,
                u_unit,
                &gpu_sub,
                util_pts,
                Some(100.0),
                col_green,
            );
        }
        2 => {
            let (v_val, v_unit, v_ok) = if vram_tot > 0.0 {
                (
                    format!("{:.1}", vram_used),
                    format!("/ {:.0} GB", vram_tot),
                    true,
                )
            } else if !status.vram.is_empty() && status.vram != "-" {
                (status.vram.clone(), String::new(), true)
            } else {
                ("—".to_string(), String::new(), false)
            };
            let (mem_title, mem_sub) = if cfg!(target_os = "macos") {
                (i18n::t("统一内存"), i18n::t("统一内存"))
            } else {
                (i18n::t("显存"), i18n::t("GPU 显存"))
            };
            draw_kpi_card(
                ui,
                th,
                card_w,
                card_h,
                icons::STACK,
                mem_title,
                v_ok,
                &v_val,
                &v_unit,
                mem_sub,
                vram_pts,
                if vram_tot > 0.0 { Some(vram_tot) } else { None },
                col_green,
            );
        }
        3 => {
            let (t_val, t_unit, t_ok) = match temp_num {
                Some(t) => (format!("{:.0}", t), "°C", true),
                None => ("—".to_string(), "", false),
            };
            draw_kpi_card(
                ui,
                th,
                card_w,
                card_h,
                icons::THERMOMETER,
                i18n::t("GPU 温度"),
                t_ok,
                &t_val,
                t_unit,
                &gpu_sub,
                temp_pts,
                Some(100.0),
                col_amber,
            );
        }
        4 => {
            let (p_val, p_unit, p_ok) = match ext.power_w {
                Some(pw) => (format!("{:.0}", pw), "W", true),
                None => ("—".to_string(), "", false),
            };
            let p_sub = match ext.power_limit_w {
                Some(lim) => crate::tf!("/ {} W 上限", format!("{:.0}", lim)),
                None => i18n::t("功耗上限未知").to_string(),
            };
            draw_kpi_card(
                ui,
                th,
                card_w,
                card_h,
                icons::LIGHTNING,
                i18n::t("功率"),
                p_ok,
                &p_val,
                p_unit,
                &p_sub,
                power_pts,
                ext.power_limit_w,
                col_green,
            );
        }
        5 => {
            let (pcie_val, pcie_unit, pcie_ok, pcie_sub) = match (ext.pcie_gen, ext.pcie_width) {
                (Some(g), Some(w)) => (
                    format!("Gen{}", g),
                    format!("x{}", w),
                    true,
                    i18n::t("当前 PCIe 链路"),
                ),
                _ => (
                    "—".to_string(),
                    String::new(),
                    false,
                    i18n::t("无法显示传输至 GPU 的数据"),
                ),
            };
            draw_kpi_card(
                ui,
                th,
                card_w,
                card_h,
                icons::LINK_SIMPLE,
                "PCIe",
                pcie_ok,
                &pcie_val,
                &pcie_unit,
                pcie_sub,
                &[],
                None,
                col_indigo,
            );
        }
        _ => {
            let (c_val, c_unit, c_ok) = match ext.cpu_pct {
                Some(cp) => (format!("{:.0}", cp), "%", true),
                None => ("—".to_string(), "", false),
            };
            let c_sub = if ext.cpu_info.is_empty() {
                i18n::t("处理器").to_string()
            } else {
                ext.cpu_info.clone()
            };
            draw_kpi_card(
                ui,
                th,
                card_w,
                card_h,
                icons::CPU,
                "CPU",
                c_ok,
                &c_val,
                c_unit,
                &c_sub,
                cpu_pts,
                Some(100.0),
                col_green,
            );
        }
    }
}

fn draw_hardware_summary_strip(
    ui: &mut egui::Ui,
    th: theme::Theme,
    avail_w: f32,
    energy_wh: f64,
    ext: &system::HardwareExtra,
) {
    theme::card(ui, |ui| {
        ui.set_width(ui.available_width());
        let energy_txt = if energy_wh.is_finite() && (energy_wh > 0.0 || ext.power_w.is_some()) {
            format!("{:.1} Wh", energy_wh)
        } else {
            "—".to_string()
        };
        let fan_txt = ext
            .fan_pct
            .map(|f| format!("{}%", f))
            .unwrap_or_else(|| "—".to_string());
        let clk_txt = ext
            .clock_mhz
            .map(|c| format!("{} MHz", fmt_num(c as u64)))
            .unwrap_or_else(|| "—".to_string());
        if avail_w >= 480.0 {
            ui.columns(3, |cols| {
                draw_summary_kv(&mut cols[0], th, i18n::t("启动以来的能耗"), &energy_txt);
                draw_summary_kv(&mut cols[1], th, i18n::t("GPU 风扇"), &fan_txt);
                draw_summary_kv(&mut cols[2], th, i18n::t("GPU 频率"), &clk_txt);
            });
        } else {
            draw_summary_kv(ui, th, i18n::t("启动以来的能耗"), &energy_txt);
            ui.add_space(6.0);
            draw_summary_kv(ui, th, i18n::t("GPU 风扇"), &fan_txt);
            ui.add_space(6.0);
            draw_summary_kv(ui, th, i18n::t("GPU 频率"), &clk_txt);
        }
    });
}

fn draw_context_ring_card(
    ui: &mut egui::Ui,
    th: theme::Theme,
    ctx_pct: Option<f32>,
    held_tokens: Option<u64>,
    ctx_limit: Option<u64>,
    ext: &system::HardwareExtra,
    col_green: egui::Color32,
) {
    theme::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(216.0);
        ui.label(egui::RichText::new(i18n::t("上下文占用")).size(13.5).strong());
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            draw_context_ring(ui, th, ctx_pct, held_tokens, ctx_limit);
        });
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        let (ram_txt, ram_frac) = match (ext.ram_used_gb, ext.ram_total_gb) {
            (Some(u), Some(t)) if t > 0.0 => {
                (format!("{:.1} / {:.0} GB", u, t), (u / t).clamp(0.0, 1.0))
            }
            _ => ("—".to_string(), 0.0),
        };
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(i18n::t("系统内存"))
                    .size(11.5)
                    .color(th.text_weak),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(ram_txt)
                        .size(11.5)
                        .monospace()
                        .color(th.text),
                );
            });
        });
        ui.add_space(4.0);
        draw_thin_bar(ui, th, ram_frac, col_green);
    });
}

fn draw_seg_pill(ui: &mut egui::Ui, th: theme::Theme, text: &str, active: bool) -> egui::Response {
    let font = egui::FontId::proportional(11.5);
    let fg = if active { th.text } else { th.text_weak };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, fg);
    let h = (galley.size().y + 10.0).max(24.0);
    let r = h * 0.5;
    let size = egui::vec2(galley.size().x + 20.0, h);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, egui::Rounding::same(r), th.surface);
        ui.painter().rect_stroke(
            rect,
            egui::Rounding::same(r),
            egui::Stroke::new(1.0_f32, th.border),
        );
    }
    let pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(pos, galley, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn draw_summary_kv(ui: &mut egui::Ui, th: theme::Theme, title: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(title).size(11.5).color(th.text_weak));
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(value)
                .size(14.5)
                .monospace()
                .strong()
                .color(th.text),
        );
    });
}

fn draw_thin_bar(ui: &mut egui::Ui, th: theme::Theme, frac: f32, col: egui::Color32) {
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 4.0), egui::Sense::hover());
    let track = if th.dark {
        egui::Color32::from_rgb(38, 43, 55)
    } else {
        egui::Color32::from_rgb(230, 234, 242)
    };
    ui.painter()
        .rect_filled(rect, egui::Rounding::same(2.0), track);
    let f = if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if f > 0.0 {
        let fill_w = (rect.width() * f).max(4.0);
        let fill_rect = egui::Rect::from_min_size(rect.min, egui::vec2(fill_w, rect.height()));
        ui.painter()
            .rect_filled(fill_rect, egui::Rounding::same(2.0), col);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_kpi_card(
    ui: &mut egui::Ui,
    th: theme::Theme,
    width: f32,
    height: f32,
    icon: &str,
    title: &str,
    available: bool,
    value: &str,
    unit: &str,
    subtitle: &str,
    pts: &[f32],
    max_hint: Option<f32>,
    line_col: egui::Color32,
) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            egui::Frame::none()
                .fill(th.surface)
                .stroke(egui::Stroke::new(1.0_f32, th.border))
                .rounding(egui::Rounding::same(12.0))
                .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                .show(ui, |ui| {
                    ui.set_min_size(egui::vec2((width - 28.0).max(80.0), (height - 20.0).max(80.0)));
                    ui.horizontal(|ui| {
                        theme::icon_label(ui, icon, 14.0, th.text_weak);
                        ui.add(
                            egui::Label::new(egui::RichText::new(title).size(12.0).color(th.text_weak))
                                .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let tag = if available {
                                i18n::t("实测")
                            } else {
                                i18n::t("不可用")
                            };
                            let tag_c = if available { th.text_weak } else { th.text_muted };
                            ui.label(egui::RichText::new(tag).size(11.0).color(tag_c));
                        });
                    });
                    ui.add_space(4.0);
                    let val_sz = if width < 185.0 { 18.0 } else { 22.0 };
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(value)
                                    .size(val_sz)
                                    .monospace()
                                    .strong()
                                    .color(if available { th.text } else { th.text_muted }),
                            )
                            .truncate(),
                        );
                        if !unit.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(unit)
                                        .size(11.5)
                                        .monospace()
                                        .color(th.text_weak),
                                )
                                .truncate(),
                            );
                        }
                    });
                    let sub_resp = ui.add(
                        egui::Label::new(
                            egui::RichText::new(subtitle)
                                .size(11.0)
                                .color(th.text_muted),
                        )
                        .truncate(),
                    );
                    if !subtitle.is_empty() {
                        sub_resp.on_hover_text(subtitle);
                    }
                    ui.add_space(6.0);
                    draw_sparkline(ui, th, pts, max_hint, line_col);
                });
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_speed_kpi_card(
    ui: &mut egui::Ui,
    th: theme::Theme,
    width: f32,
    height: f32,
    decode_tps: Option<f64>,
    prefill_tps: Option<f64>,
    pts: &[f32],
    line_col: egui::Color32,
    running: bool,
    loading: bool,
    auth_err: bool,
) {
    let decode_tps = decode_tps.filter(|v| v.is_finite() && *v >= 0.0);
    let prefill_tps = prefill_tps.filter(|v| v.is_finite() && *v >= 0.0);
    let available = decode_tps.is_some() || prefill_tps.is_some();
    let d_txt = decode_tps
        .map(|v| format!("{:.1}", v))
        .unwrap_or_else(|| "—".to_string());
    let p_txt = prefill_tps
        .map(|v| format!("{:.1}", v))
        .unwrap_or_else(|| "—".to_string());

    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            egui::Frame::none()
                .fill(th.surface)
                .stroke(egui::Stroke::new(1.0_f32, th.border))
                .rounding(egui::Rounding::same(12.0))
                .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                .show(ui, |ui| {
                    ui.set_min_size(egui::vec2((width - 28.0).max(80.0), (height - 20.0).max(80.0)));
                    ui.horizontal(|ui| {
                        theme::icon_label(ui, icons::GAUGE, 14.0, th.text_weak);
                        ui.label(
                            egui::RichText::new(i18n::t("速度"))
                                .size(12.0)
                                .color(th.text_weak),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let has_nonzero = decode_tps.is_some_and(|v| v > 0.0)
                                || prefill_tps.is_some_and(|v| v > 0.0);
                            let (tag, tag_c) = if has_nonzero {
                                (i18n::t("实测"), th.text_weak)
                            } else if loading && !running {
                                (i18n::t("加载中"), theme::readable_accent(theme::WARN, th.dark))
                            } else if running && !auth_err {
                                (i18n::t("待推理"), th.text_weak)
                            } else if available {
                                (i18n::t("实测"), th.text_weak)
                            } else {
                                (i18n::t("不可用"), th.text_muted)
                            };
                            ui.label(egui::RichText::new(tag).size(11.0).color(tag_c));
                        });
                    });
                    ui.add_space(4.0);
                    let sp_sz = if width < 210.0 { 16.5 } else { 20.0 };
                    let dec_lbl = if width >= 220.0 { i18n::t("解码 tok/s") } else { i18n::t("解码") };
                    let pre_lbl = if width >= 220.0 { i18n::t("预填充 tok/s") } else { i18n::t("预填充") };
                    ui.columns(2, |cols| {
                        cols[0].vertical(|ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&d_txt)
                                        .size(sp_sz)
                                        .monospace()
                                        .strong()
                                        .color(if decode_tps.is_some() {
                                            th.text
                                        } else {
                                            th.text_muted
                                        }),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(dec_lbl)
                                        .size(11.0)
                                        .color(th.text_muted),
                                )
                                .truncate(),
                            );
                        });
                        cols[1].with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&p_txt)
                                        .size(sp_sz)
                                        .monospace()
                                        .strong()
                                        .color(if prefill_tps.is_some() {
                                            th.text
                                        } else {
                                            th.text_muted
                                        }),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(pre_lbl)
                                        .size(11.0)
                                        .color(th.text_muted),
                                )
                                .truncate(),
                            );
                        });
                    });
                    ui.add_space(6.0);
                    draw_sparkline(ui, th, pts, None, line_col);
                });
        },
    );
}

fn draw_sparkline(
    ui: &mut egui::Ui,
    th: theme::Theme,
    pts: &[f32],
    max_hint: Option<f32>,
    col: egui::Color32,
) {
    let w = ui.available_width().max(40.0);
    let h = 24.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let painter = ui.painter_at(rect);

    let baseline_y = rect.bottom() - 2.0;
    let base_col = egui::Color32::from_rgba_unmultiplied(
        th.text_muted.r(),
        th.text_muted.g(),
        th.text_muted.b(),
        75,
    );
    if pts.len() < 2 {
        // 虚线底线
        let mut x = rect.left();
        while x < rect.right() {
            let x2 = (x + 3.0).min(rect.right());
            painter.line_segment(
                [egui::pos2(x, baseline_y), egui::pos2(x2, baseline_y)],
                egui::Stroke::new(1.0_f32, base_col),
            );
            x += 6.0;
        }
        return;
    }

    let data_max = pts
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .fold(0.0f32, f32::max);
    let hint = max_hint.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
    let max_v = hint.max(data_max * 1.15).max(1.0);
    let n = pts.len();
    let step_x = rect.width() / (n.saturating_sub(1).max(1) as f32);
    let inner_h = (rect.height() - 4.0).max(6.0);

    let line_pts: Vec<egui::Pos2> = pts
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + i as f32 * step_x;
            let safe_v = if v.is_finite() && *v >= 0.0 { *v } else { 0.0 };
            let norm = (safe_v / max_v).clamp(0.0, 1.0);
            let y = baseline_y - norm * inner_h;
            egui::pos2(x, y)
        })
        .collect();

    // 半透明面积填充（合并为单个 Mesh 逐梯形绘制，安全支持凹折线且减少绘制调用）
    let fill_col = egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 32);
    let mut mesh = egui::Mesh::default();
    for seg in line_pts.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(a, fill_col);
        mesh.colored_vertex(b, fill_col);
        mesh.colored_vertex(egui::pos2(b.x, baseline_y), fill_col);
        mesh.colored_vertex(egui::pos2(a.x, baseline_y), fill_col);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.add(egui::Shape::line(line_pts, egui::Stroke::new(1.6_f32, col)));
}

fn draw_context_ring(
    ui: &mut egui::Ui,
    th: theme::Theme,
    pct: Option<f32>,
    held: Option<u64>,
    ctx_limit: Option<u64>,
) {
    let size = 116.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let painter = ui.painter();
    let center = rect.center();
    let radius = size * 0.5 - 8.0_f32;
    let stroke_w = 8.0_f32;

    let track_col = if th.dark {
        egui::Color32::from_rgb(38, 43, 55)
    } else {
        egui::Color32::from_rgb(229, 233, 240)
    };
    painter.circle_stroke(center, radius, egui::Stroke::new(stroke_w, track_col));

    if let Some(p) = pct.filter(|v| v.is_finite()) {
        let f = p.clamp(0.0, 1.0);
        if f > 0.0 {
            let segs = ((f * 48.0).ceil() as usize).max(2);
            let start = -std::f32::consts::FRAC_PI_2;
            let span = f * std::f32::consts::TAU;
            let arc_col = theme::readable_accent(
                if f >= 0.92 {
                    theme::ERR
                } else if f >= 0.80 {
                    theme::WARN
                } else {
                    theme::ACCENT
                },
                th.dark,
            );
            let pts: Vec<egui::Pos2> = (0..=segs)
                .map(|i| {
                    let a = start + span * (i as f32 / segs as f32);
                    egui::pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(pts, egui::Stroke::new(stroke_w, arc_col)));
        }

        let pct_txt = format!("{:.0}%", f * 100.0);
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            pct_txt,
            egui::FontId::monospace(18.0),
            th.text,
        );
        if let (Some(h), Some(c)) = (held, ctx_limit) {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!("{} / {}", fmt_num(h), fmt_num(c)))
                    .size(11.0)
                    .monospace()
                    .color(th.text_weak),
            );
        }
    } else {
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            "—",
            egui::FontId::monospace(20.0),
            th.text_weak,
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(i18n::t("暂无请求用量记录"))
                .size(11.0)
                .color(th.text_muted),
        );
    }
}
