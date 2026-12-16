//! 最左侧竖排图标导航轨与左下角「设置」二级弹出菜单。

use crate::*;
use egui_phosphor::regular as icons;

/// 二级设置菜单项定义：`(settings_section, icon, title, subtitle)`。
/// 引擎已独立为一级菜单页，设置仅保留网络 / 通用 / 关于三项。
pub(crate) fn settings_submenu_items() -> [(usize, &'static str, &'static str, &'static str); 3] {
    [
        (
            2,
            icons::GLOBE,
            i18n::t("网络"),
            i18n::t("代理、令牌与局域网"),
        ),
        (
            0,
            icons::SLIDERS_HORIZONTAL,
            i18n::t("通用"),
            i18n::t("启动、日志与主题"),
        ),
        (
            3,
            icons::INFO,
            i18n::t("关于"),
            i18n::t("版本与项目信息"),
        ),
    ]
}

impl App {
    /// 判断当前选中项是否支持「调参」和「详情/日志/用量」页面，供导航栏与中央面板共用。
    pub(super) fn central_nav_caps(&self) -> (bool, bool) {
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
        (has_item, tune_ok)
    }

    /// 最左侧固定竖排导航栏（72px 宽，顶部 Logo + 核心功能图标 + 底部设置入口）。
    pub(super) fn draw_nav_rail(&mut self, ctx: &egui::Context, th: theme::Theme) {
        let (has_item, tune_ok) = self.central_nav_caps();

        egui::SidePanel::left("nav_rail")
            .resizable(false)
            .exact_width(72.0)
            .frame(
                egui::Frame::none()
                    .fill(th.bg_rail)
                    .inner_margin(egui::Margin::symmetric(8.0, 12.0)),
            )
            .show(ctx, |ui| {
                // 右侧 1px 分隔线，拉开导航轨与列表/内容区边界
                let panel_rect = ui.max_rect().expand2(egui::vec2(8.0, 12.0));
                ui.painter().line_segment(
                    [
                        egui::pos2(panel_rect.right(), panel_rect.top()),
                        egui::pos2(panel_rect.right(), panel_rect.bottom()),
                    ],
                    egui::Stroke::new(1.0_f32, th.border),
                );

                // 底部固定「设置」按钮（必须先于上方主区域声明，保证贴底）
                egui::TopBottomPanel::bottom("nav_rail_bottom")
                    .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 4.0)))
                    .show_inside(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            let settings_active =
                                self.settings_menu_open || self.tab == Tab::Settings;
                            let settings_tip = if self.update_ready.is_some() {
                                i18n::t("新版本已就绪，点击进入「关于」重启更新")
                            } else if self.app_update.is_some() {
                                i18n::t("发现新版本可更新（设置 → 关于）")
                            } else {
                                i18n::t("语言、主题、路径、局域网共享都在这里")
                            };
                            let resp = theme::nav_rail_item(
                                ui,
                                icons::GEAR_SIX,
                                i18n::t("设置"),
                                settings_active,
                                true,
                            )
                            .on_hover_text(settings_tip);
                            if self.update_ready.is_some() || self.app_update.is_some() {
                                let dark = ui.visuals().dark_mode;
                                let dot_col = if self.update_ready.is_some() {
                                    theme::readable_accent(theme::OK, dark)
                                } else {
                                    theme::readable_accent(theme::WARN, dark)
                                };
                                let dot_pos = egui::pos2(resp.rect.right() - 10.0, resp.rect.top() + 9.0);
                                ui.painter().circle_filled(dot_pos, 4.0, dot_col);
                                ui.painter().circle_stroke(
                                    dot_pos,
                                    4.0,
                                    egui::Stroke::new(1.5_f32, th.bg_rail),
                                );
                            }
                            self.settings_btn_rect = Some(resp.rect);
                            if resp.clicked() {
                                self.settings_menu_open = !self.settings_menu_open;
                                self.settings_menu_toggled = true;
                            }
                        });
                    });

                // 顶部 Saya 圆角图标 + 中部竖排主菜单（小屏/高缩放时自动内部滚动，不与底部设置按钮重叠）
                egui::ScrollArea::vertical()
                    .id_salt("nav_rail_items_scroll")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let logo_resp = ui
                                .add(
                                    egui::Image::new((self.saya_logo.id(), egui::vec2(40.0, 40.0)))
                                        .rounding(egui::Rounding::same(10.0))
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text(i18n::t("模型启动器"));
                            if logo_resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if logo_resp.clicked() {
                                self.tab = Tab::Detail;
                                self.settings_menu_open = false;
                            }
                            ui.add_space(4.0);

                            if theme::nav_rail_item(
                                ui,
                                icons::CHAT_CIRCLE_TEXT,
                                i18n::t("对话"),
                                self.tab == Tab::Chat,
                                true,
                            )
                            .on_hover_text(i18n::t("与当前运行中的模型直接对话并按模型保存记录"))
                            .clicked()
                            {
                                self.tab = Tab::Chat;
                                self.settings_menu_open = false;
                                self.chat_ui.user_browsed_model = false;
                            }

                            if theme::nav_rail_item(
                                ui,
                                icons::SQUARES_FOUR,
                                i18n::t("模型"),
                                self.tab == Tab::Detail,
                                true,
                            )
                            .clicked()
                            {
                                self.tab = Tab::Detail;
                                self.settings_menu_open = false;
                            }

                            if theme::nav_rail_item(
                                ui,
                                icons::BOOKS,
                                i18n::t("模型库"),
                                self.tab == Tab::Library,
                                true,
                            )
                            .clicked()
                            {
                                self.tab = Tab::Library;
                                self.settings_menu_open = false;
                            }

                            let tune_enabled = has_item && tune_ok;
                            let mut tune_resp = theme::nav_rail_item(
                                ui,
                                icons::SLIDERS_HORIZONTAL,
                                i18n::t("调参"),
                                self.tab == Tab::Tune,
                                tune_enabled,
                            );
                            if !tune_enabled {
                                tune_resp = tune_resp
                                    .on_hover_text(i18n::t("请先在左侧选择可调参的模型或脚本"));
                            }
                            if tune_enabled && tune_resp.clicked() {
                                self.tab = Tab::Tune;
                                self.settings_menu_open = false;
                            }

                            if theme::nav_rail_item(
                                ui,
                                icons::GAUGE,
                                i18n::t("监测"),
                                self.tab == Tab::Monitor,
                                true,
                            )
                            .clicked()
                            {
                                self.tab = Tab::Monitor;
                                self.settings_menu_open = false;
                            }

                            let mut log_resp = theme::nav_rail_item(
                                ui,
                                icons::TERMINAL_WINDOW,
                                i18n::t("日志"),
                                self.tab == Tab::Log,
                                has_item,
                            );
                            if !has_item {
                                log_resp = log_resp
                                    .on_hover_text(i18n::t("请先在左侧选择一个模型或脚本"));
                            }
                            if has_item && log_resp.clicked() {
                                self.tab = Tab::Log;
                                self.settings_menu_open = false;
                            }

                            if theme::nav_rail_item(
                                ui,
                                icons::CHART_BAR,
                                i18n::t("用量"),
                                self.tab == Tab::Usage,
                                true,
                            )
                            .clicked()
                            {
                                self.tab = Tab::Usage;
                                self.settings_menu_open = false;
                            }

                            if theme::nav_rail_item(
                                ui,
                                icons::CPU,
                                i18n::t("引擎"),
                                self.tab == Tab::Engines,
                                true,
                            )
                            .clicked()
                            {
                                self.tab = Tab::Engines;
                                self.settings_menu_open = false;
                            }

                            if theme::nav_rail_item(
                                ui,
                                icons::WRENCH,
                                i18n::t("工具"),
                                self.tab == Tab::Tools,
                                true,
                            )
                            .on_hover_text(i18n::t("硬链接管理、重复文件对比与扫描"))
                            .clicked()
                            {
                                self.tab = Tab::Tools;
                                self.settings_menu_open = false;
                            }
                        });
                    });
            });
    }

    /// 左下角「设置」弹出二级菜单浮层。
    pub(super) fn draw_settings_popover(&mut self, ctx: &egui::Context, th: theme::Theme) {
        if !self.settings_menu_open {
            return;
        }
        let screen = ctx.screen_rect();
        let pop_id = egui::Id::new("settings_submenu_popover");
        let height_id = egui::Id::new("settings_submenu_popover_h");
        let est_h = ctx
            .data(|d| d.get_temp::<f32>(height_id))
            .unwrap_or(204.0);

        let (x, bottom_y) = if let Some(btn_rect) = self.settings_btn_rect {
            let x = (btn_rect.right() + 8.0).min((screen.right() - 252.0).max(screen.left() + 8.0));
            let bottom_y = btn_rect.bottom().min(screen.bottom() - 12.0);
            (x, bottom_y)
        } else {
            (80.0, screen.bottom() - 12.0)
        };
        let y = (bottom_y - est_h).clamp(screen.top() + 12.0, (screen.bottom() - 60.0).max(screen.top() + 12.0));

        let mut picked: Option<usize> = None;
        let area_resp = egui::Area::new(pop_id)
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(x, y))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(th.surface)
                    .stroke(egui::Stroke::new(1.0_f32, th.border_strong))
                    .rounding(egui::Rounding::same(12.0))
                    .shadow(ctx.style().visuals.popup_shadow)
                    .inner_margin(egui::Margin::same(12.0))
                    .show(ui, |ui| {
                        let pop_w = (screen.width() - 40.0).clamp(184.0, 224.0);
                        ui.set_width(pop_w);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.label(
                            egui::RichText::new(i18n::t("设置"))
                                .size(12.0)
                                .color(th.text_weak)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        let has_update = self.update_ready.is_some() || self.app_update.is_some();
                        for (sec_idx, icon, title, subtitle) in settings_submenu_items() {
                            let active = self.tab == Tab::Settings && self.settings_section == sec_idx;
                            let sub_text = if sec_idx == 3 && self.update_ready.is_some() {
                                i18n::t("新版本已就绪，点击重启更新")
                            } else if sec_idx == 3 && has_update {
                                i18n::t("发现新版本可更新")
                            } else {
                                subtitle
                            };
                            let item_resp = theme::submenu_item(ui, icon, title, sub_text, active);
                            if sec_idx == 3 && has_update {
                                let dark = ui.visuals().dark_mode;
                                let dot_col = if self.update_ready.is_some() {
                                    theme::readable_accent(theme::OK, dark)
                                } else {
                                    theme::readable_accent(theme::WARN, dark)
                                };
                                let dot_pos = egui::pos2(
                                    item_resp.rect.right() - 10.0,
                                    item_resp.rect.center().y,
                                );
                                ui.painter().circle_filled(dot_pos, 4.0, dot_col);
                                ui.painter().circle_stroke(
                                    dot_pos,
                                    4.0,
                                    egui::Stroke::new(1.5_f32, th.surface),
                                );
                            }
                            if item_resp.clicked() {
                                picked = Some(sec_idx);
                            }
                        }
                    });
            });

        let pop_rect = area_resp.response.rect;
        ctx.data_mut(|d| d.insert_temp(height_id, pop_rect.height()));

        if let Some(sec) = picked {
            self.tab = Tab::Settings;
            self.settings_section = sec;
            self.settings_menu_open = false;
            return;
        }

        if !self.settings_menu_toggled {
            let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            let clicked_outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !pop_rect.contains(p))
            });
            if esc || clicked_outside {
                self.settings_menu_open = false;
            }
        }
    }
}
