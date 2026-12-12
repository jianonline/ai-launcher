//! 设置页：关于、性能探针与致谢。

use crate::*;

impl App {
    /// 设置 · 关于：环境检测、界面诊断、版本与致谢。
    pub(super) fn settings_about(&mut self, ui: &mut egui::Ui) {
                let env_busy = self.env_busy.load(std::sync::atomic::Ordering::SeqCst);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!env_busy, egui::Button::new(i18n::t("检测本机环境")))
                        .on_hover_text(i18n::t("系统 / CPU / 内存 / 显卡 / 磁盘 / 各引擎 / 端口 / 局域网"))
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
                            if let Ok(mut g) = slot.lock() {
                                *g = Some(items);
                            }
                            ctx2.request_repaint();
                        });
                    }
                    if self.env_busy.load(std::sync::atomic::Ordering::SeqCst) {
                        ui.spinner();
                        ui.label(egui::RichText::new(i18n::t("检测中…")).weak());
                    }
                    let snapshot = self
                        .env_items
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().cloned());
                    if let Some(items) = &snapshot {
                        if ui.button(i18n::t("复制报告")).clicked() {
                            let mut txt = format!("{}\n", i18n::t("ai-launcher 环境检测"));
                            for it in items {
                                txt.push_str(&format!("{}：{}\n", it.label, it.value));
                            }
                            ui.ctx().copy_text(txt);
                            self.set_msg(i18n::t("环境报告已复制到剪贴板"), false);
                        }
                    }
                });

                if let Some(items) = self.env_items.lock().ok().and_then(|g| g.as_ref().cloned()) {
                    ui.add_space(4.0);
                    egui::Grid::new("env_grid")
                        .num_columns(2)
                        .spacing([10.0, 4.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for it in &items {
                                let (icon, color) = match it.ok {
                                    Some(true) => ("✅", egui::Color32::from_rgb(70, 170, 90)),
                                    Some(false) => ("⚠", egui::Color32::from_rgb(210, 140, 50)),
                                    None => ("·", ui.visuals().weak_text_color()),
                                };
                                ui.label(egui::RichText::new(format!("{} {}", icon, it.label)));
                                ui.label(egui::RichText::new(&it.value).color(color));
                                ui.end_row();
                            }
                        });
                }

        // ---- 界面诊断 ----
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("界面")).strong());
            ui.label(
                egui::RichText::new(i18n::t("渲染耗时；正常 <20ms，超过 50ms 拖动就会发顿")).weak(),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("  上一帧：")).weak());
            let ms = self.frame_ms;
            let color = if ms > 50.0 {
                egui::Color32::from_rgb(220, 90, 90)
            } else if ms > 20.0 {
                theme::WARN
            } else {
                theme::OK
            };
            ui.label(egui::RichText::new(format!("{:.1} ms", ms)).color(color).strong());
            ui.label(
                egui::RichText::new(i18n::t("（单帧 UI 构建耗时，正常应 <16ms；后台空闲时不再误算休眠间隔）")).weak(),
            );
        });

        ui.add_space(10.0);
        ui.separator();
        self.about_body(ui);
    }

}
