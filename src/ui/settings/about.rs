//! 设置页：关于、性能探针与致谢。

use crate::*;
use egui_phosphor::regular as icons;

impl App {
    /// 设置 · 关于：环境检测、界面诊断、版本与致谢。
    pub(super) fn settings_about(&mut self, ui: &mut egui::Ui) {
        let env_busy = self.env_busy.load(std::sync::atomic::Ordering::SeqCst);
        let snapshot = self
            .env_items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(!env_busy, |ui| {
                    theme::soft_accent_button_sized(
                        ui,
                        icons::MAGNIFYING_GLASS,
                        i18n::t("检测本机环境"),
                        egui::vec2(126.0, 30.0),
                    )
                })
                .inner
                .on_hover_text(i18n::t("系统 / CPU / 内存 / 显卡 / 磁盘 / 各引擎 / 端口 / 局域网"))
                .on_disabled_hover_text(i18n::t("正在检测本机环境，请稍候…"))
                .clicked()
                && !self.env_busy.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                let slot = self.env_items.clone();
                let busy = self.env_busy.clone();
                let cfg = self.config.clone();
                let ctx2 = ui.ctx().clone();
                std::thread::spawn(move || {
                    let _guard = proc::BusyGuard::new(busy);
                    let items = system::env_report(&cfg);
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(items);
                    ctx2.request_repaint();
                });
            }
            if self.env_busy.load(std::sync::atomic::Ordering::SeqCst) {
                ui.spinner();
                ui.label(egui::RichText::new(i18n::t("检测中…")).weak());
            }
            if let Some(items) = &snapshot {
                if theme::small_icon_button(ui, icons::COPY, i18n::t("复制报告"), false).clicked() {
                    let mut txt = format!("{}\n", i18n::t("ai-launcher 环境检测"));
                    for it in items {
                        txt.push_str(&format!("{}：{}\n", it.label, it.value));
                    }
                    ui.ctx().copy_text(txt);
                    self.set_msg(i18n::t("环境报告已复制到剪贴板"), false);
                }
            }
        });

        let dark = ui.visuals().dark_mode;
        if let Some(items) = &snapshot {
            ui.add_space(6.0);
            theme::card(ui, |ui| {
                ui.set_width(ui.available_width());
                let val_max_w = (ui.available_width() - 160.0).max(160.0);
                egui::Grid::new("env_grid")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .max_col_width(val_max_w)
                    .striped(true)
                    .show(ui, |ui| {
                        for it in items {
                            let (icon, color) = match it.ok {
                                Some(true) => (
                                    icons::CHECK_CIRCLE,
                                    theme::readable_accent(theme::OK, dark),
                                ),
                                Some(false) => (
                                    icons::WARNING,
                                    theme::readable_accent(theme::WARN, dark),
                                ),
                                None => (icons::DOT_OUTLINE, ui.visuals().weak_text_color()),
                            };
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(icon).color(color));
                                ui.label(egui::RichText::new(&it.label));
                            });
                            ui.add(
                                egui::Label::new(egui::RichText::new(&it.value).color(color))
                                    .wrap(),
                            );
                            ui.end_row();
                        }
                    });
            });
        }

        // ---- 界面诊断 ----
        ui.add_space(8.0);
        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("界面")).strong());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t("渲染耗时；正常 <20ms，超过 50ms 拖动就会发顿"))
                            .weak(),
                    )
                    .wrap(),
                );
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("上一帧：")).weak());
                let ms = if self.frame_ms.is_finite() {
                    self.frame_ms.max(0.0)
                } else {
                    0.0
                };
                let color = if ms > 50.0 {
                    theme::readable_accent(theme::ERR, dark)
                } else if ms > 20.0 {
                    theme::readable_accent(theme::WARN, dark)
                } else {
                    theme::readable_accent(theme::OK, dark)
                };
                ui.label(egui::RichText::new(format!("{:.1} ms", ms)).color(color).strong());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "（单帧 UI 构建耗时，正常应 <16ms；后台空闲时不再误算休眠间隔）",
                        ))
                        .weak(),
                    )
                    .wrap(),
                );
            });
        });

        ui.add_space(10.0);
        ui.separator();
        self.about_body(ui);
    }
}
