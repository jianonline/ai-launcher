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
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("常用模型目录")).strong().size(12.0));
                    if ui
                        .add_enabled(!picking, egui::Button::new(i18n::t("添加目录")).small())
                        .clicked()
                    {
                        do_add_root_dir = true;
                    }
                });
                if self.config.model_dirs.is_empty() {
                    ui.label(
                        egui::RichText::new(i18n::t("尚未添加常用目录；每次「导入文件夹」也会自动记住目录"))
                            .weak()
                            .size(11.0),
                    );
                } else {
                    for (i, d) in self.config.model_dirs.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let ok = dir_exists_cached(ui.ctx(), d);
                            ui.label(
                                egui::RichText::new(d)
                                    .monospace()
                                    .size(11.0)
                                    .color(if ok { th.text } else { theme::ERR }),
                            );
                            if ui.small_button("×").on_hover_text(i18n::t("移除该目录")).clicked() {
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
                            if ui.small_button(format!("+ {}", s)).clicked() {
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
                } else {
                    self.config.model_dirs.insert(i, removed);
                }
            }
            if let Some(s) = add_suggested {
                self.register_model_dir(std::path::Path::new(&s));
                invalidate_common_model_dirs_cache();
            }
        do_add_root_dir
    }
}
