//! 模型库常用模型目录管理栏。

use super::{common_model_dirs_cached, dir_exists_cached, invalidate_common_model_dirs_cache};
use crate::*;

impl App {
    pub(super) fn render_model_dirs_panel(&mut self, ui: &mut egui::Ui, th: theme::Theme, picking: bool) -> bool {
        let mut do_add_root_dir = false;
            ui.add_space(4.0);
            let mut remove_dir_idx: Option<usize> = None;
            let mut add_suggested: Option<String> = None;
            theme::card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("常用模型目录")).strong().size(12.0));
                    if theme::small_soft_accent_button_enabled(
                        ui,
                        !picking,
                        egui_phosphor::regular::FOLDER_PLUS,
                        i18n::t("添加目录"),
                    )
                    .on_disabled_hover_text(i18n::t("文件选择器已打开，请先完成当前选择"))
                    .clicked()
                    {
                        do_add_root_dir = true;
                    }
                });
                if self.config.model_dirs.is_empty() {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t("尚未添加常用目录；每次「导入文件夹」也会自动记住目录"))
                                .weak()
                                .size(11.0),
                        )
                        .wrap(),
                    );
                } else {
                    let dark = ui.visuals().dark_mode;
                    for (i, d) in self.config.model_dirs.iter().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            let ok = dir_exists_cached(ui.ctx(), d);
                            let lbl = ui.add(
                                egui::Label::new(
                                    egui::RichText::new(if ok {
                                        d.clone()
                                    } else {
                                        format!("⚠ {}", d)
                                    })
                                    .monospace()
                                    .size(11.0)
                                    .color(if ok {
                                        th.text
                                    } else {
                                        theme::readable_accent(theme::ERR, dark)
                                    }),
                                )
                                .wrap(),
                            );
                            if !ok {
                                lbl.on_hover_text(i18n::t("目录不存在或无法访问"));
                            }
                            if theme::ghost_icon_button(ui, egui_phosphor::regular::X, "")
                                .on_hover_text(i18n::t("移除该目录"))
                                .clicked()
                            {
                                remove_dir_idx = Some(i);
                            }
                        });
                    }
                }
                let suggested = common_model_dirs_cached(ui.ctx(), &self.config.model_dirs);
                if !suggested.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("发现本机目录：")).weak().size(11.0));
                        for s in suggested {
                            let char_cnt = s.chars().count();
                            let short_s = if char_cnt > 32 {
                                let tail: String = s.chars().skip(char_cnt - 30).collect();
                                format!("…{tail}")
                            } else {
                                s.clone()
                            };
                            if theme::small_icon_button(
                                ui,
                                egui_phosphor::regular::PLUS,
                                &short_s,
                                false,
                            )
                            .on_hover_text(crate::tf!("添加模型目录：{}", s))
                            .clicked()
                            {
                                add_suggested = Some(s);
                            }
                        }
                    });
                }
            });
            if let Some(i) = remove_dir_idx {
                let removed = self.config.model_dirs.remove(i);
                if self.save_config() {
                    invalidate_common_model_dirs_cache();
                    invalidate_all_companion_caches();
                } else {
                    self.config.model_dirs.insert(i, removed);
                }
            }
            if let Some(s) = add_suggested {
                if self.register_model_dir(std::path::Path::new(&s)) {
                    invalidate_all_companion_caches();
                }
                invalidate_common_model_dirs_cache();
            }
        do_add_root_dir
    }
}
