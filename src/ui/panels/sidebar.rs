//! 左侧边栏：筛选栏、搜索、自定义标签、脚本与模型列表及右键菜单。

use super::sidebar_actions::SidebarActions;
use crate::*;

impl App {
    pub(super) fn draw_sidebar(&mut self, ctx: &egui::Context, th: theme::Theme) {
        let screen_w = ctx.screen_rect().width();
        let side_max = if screen_w > 500.0 {
            (screen_w - 420.0).clamp(280.0, 560.0)
        } else {
            520.0
        };
        egui::SidePanel::left("list")
            .resizable(true)
            .default_width(320.0)
            .min_width(240.0)
            .max_width(side_max)
            .frame(
                egui::Frame::none()
                    .fill(th.bg)
                    .inner_margin(egui::Margin::symmetric(10.0, 8.0)),
            )
            .show(ctx, |ui| {
                let dark = ui.visuals().dark_mode;
                ui.add_space(2.0);
                // 分组过滤按钮
                let prev_filter = self.filter;
                ui.horizontal_wrapped(|ui| {
                    filter_button(ui, i18n::t("全部"), Filter::All, &mut self.filter);
                    filter_button(ui, "llama", Filter::Kind(ScriptKind::Llama), &mut self.filter);
                    filter_button(ui, "strata", Filter::Kind(ScriptKind::Strata), &mut self.filter);
                    // 路径没指定、列表里也没这种条目时，标签就不占地方
                    let has_comfy = !self.config.comfy_path.is_empty()
                        || self.scripts.iter().any(|s| s.kind == ScriptKind::Sd);
                    if has_comfy {
                        filter_button(ui, "ComfyUI", Filter::Kind(ScriptKind::Sd), &mut self.filter);
                    }
                    let has_sd = !self.config.sd_path.is_empty()
                        || self.scripts.iter().any(|s| s.kind == ScriptKind::Diffusers);
                    if has_sd {
                        filter_button(ui, "SD", Filter::Kind(ScriptKind::Diffusers), &mut self.filter);
                    }
                });
                if self.filter != prev_filter {
                    self.editing = None;
                    self.edit_focus = false;
                }
                ui.separator();

                // 侧边栏快速搜索框（Cmd/Ctrl+F 聚焦，Esc 清空）+「仅看运行中」过滤开关
                // 注意：使用固定总宽的 right_to_left 容器，避免 desired_width(available - 常量) 触发 SidePanel 逐帧正反馈撑大。
                if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
                    self.sidebar_search_focus = true;
                }
                let mut search_consumed_esc = false;
                let row_w = ui.available_width().max(180.0);
                let row_h = ui.spacing().interact_size.y.max(28.0);
                let text_h = ui.spacing().interact_size.y.max(24.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(row_w, row_h),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if theme::pill(ui, i18n::t("仅看运行中"), self.sidebar_running_only)
                            .on_hover_text(i18n::t("只显示当前运行中或加载中的模型与脚本"))
                            .clicked()
                        {
                            self.sidebar_running_only = !self.sidebar_running_only;
                        }
                        if !self.sidebar_search.is_empty()
                            && theme::ghost_icon_button(ui, egui_phosphor::regular::X, "")
                                .on_hover_text(i18n::t("清空搜索"))
                                .clicked()
                        {
                            self.sidebar_search.clear();
                        }
                        let text_w = ui.available_width().max(60.0);
                        let resp = ui.add_sized(
                            [text_w, text_h],
                            egui::TextEdit::singleline(&mut self.sidebar_search)
                                .hint_text(i18n::t("搜索名称 / 编号 / 端口… (Ctrl+F)")),
                        );
                        if self.sidebar_search_focus {
                            resp.request_focus();
                            self.sidebar_search_focus = false;
                        }
                        if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            self.sidebar_search.clear();
                            search_consumed_esc = true;
                        }
                    },
                );
                ui.add_space(3.0);
                // 自定义标签筛选行（仅当模型库中存在自定义标签时展示）
                let mut sidebar_custom_tags: Vec<(String, usize)> = Vec::new();
                for m in &self.model_store.models {
                    for tag in &m.tags {
                        if let Some(entry) = sidebar_custom_tags
                            .iter_mut()
                            .find(|(k, _)| k.eq_ignore_ascii_case(tag))
                        {
                            entry.1 += 1;
                        } else {
                            sidebar_custom_tags.push((tag.clone(), 1));
                        }
                    }
                }
                sidebar_custom_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                if !self.sidebar_tag_filter.is_empty()
                    && !sidebar_custom_tags
                        .iter()
                        .any(|(k, _)| k.eq_ignore_ascii_case(&self.sidebar_tag_filter))
                {
                    self.sidebar_tag_filter.clear();
                }
                if !sidebar_custom_tags.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("标签")).weak().size(11.0));
                        for (tag, cnt) in &sidebar_custom_tags {
                            let active = self.sidebar_tag_filter.eq_ignore_ascii_case(tag);
                            let lbl = format!("#{} ({})", tag, cnt);
                            if theme::pill(ui, &lbl, active).clicked() {
                                if active {
                                    self.sidebar_tag_filter.clear();
                                } else {
                                    self.sidebar_tag_filter = tag.clone();
                                }
                            }
                        }
                    });
                    ui.add_space(3.0);
                }
                let search_q = self.sidebar_search.trim().to_ascii_lowercase();
                let tag_filter_active = !self.sidebar_tag_filter.is_empty();

                // 导入/删除/多选按钮（右键菜单与顶部「删除选中」共用 delete_target）
                if let Some(t) = self.confirm_sidebar_batch_delete {
                    let timeout = std::time::Duration::from_secs(6);
                    if t.elapsed() >= timeout {
                        self.confirm_sidebar_batch_delete = None;
                    } else {
                        ctx.request_repaint_after(timeout.saturating_sub(t.elapsed()));
                    }
                }
                if self.sidebar_multi_mode
                    && self.editing.is_none()
                    && !search_consumed_esc
                    && ctx.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    self.sidebar_multi_mode = false;
                    self.sidebar_selected.clear();
                    self.sidebar_anchor = self.selected.clone();
                    self.confirm_sidebar_batch_delete = None;
                }
                self.sidebar_selected.retain(|it| match it {
                    SelectedItem::Script(p) => self.scripts_view.iter().any(|s| &s.path == p),
                    SelectedItem::Model(n) => self.model_store.models.iter().any(|m| &m.name == n),
                });

                let mut delete_target: Option<SelectedItem> = None;
                let mut batch_delete = false;
                let mut do_select_all_visible = false;
                let mut reveal_target: Option<std::path::PathBuf> = None;
                let mut open_editor_target: Option<std::path::PathBuf> = None;
                let mut copy_url_target: Option<String> = None;
                let mut copy_cmd_script: Option<std::path::PathBuf> = None;
                let mut copy_cmd_model: Option<String> = None;
                let mut ctx_export_model: Option<String> = None;
                let mut ctx_start_script: Option<std::path::PathBuf> = None;
                let mut ctx_stop_script: Option<std::path::PathBuf> = None;
                let mut ctx_start_model: Option<String> = None;
                let mut ctx_stop_model: Option<String> = None;
                let mut ctx_pin_model: Option<String> = None;
                let mut ctx_toggle_tag_model: Option<(String, String)> = None;
                let mut ctx_relocate_model: Option<String> = None;
                let mut ctx_tune_model: Option<String> = None;
                let mut ctx_log_model: Option<String> = None;
                let mut do_import_model = false;
                let mut do_import = false;
                let side_action_busy = self.engine_action_busy();
                let side_ab_busy = self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst);
                let side_bg_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || side_ab_busy
                    || self.bench_running
                    || self.engine_job.running;
                let side_picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                let side_llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                ui.horizontal_wrapped(|ui| {
                    use egui_phosphor::regular as icons;
                    if ui
                        .add_enabled_ui(!side_picking, |ui| {
                            theme::small_icon_button(ui, icons::FILE_PLUS, i18n::t("导入模型"), false)
                        })
                        .inner
                        .on_hover_text(i18n::t("直接导入 .gguf / .strata 模型文件（自动分类并关联同目录视觉文件）"))
                        .on_disabled_hover_text(i18n::t("文件选择器已打开，请先完成选择"))
                        .clicked()
                    {
                        do_import_model = true;
                    }
                    if ui
                        .add_enabled_ui(!side_picking, |ui| {
                            theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("导入脚本"), false)
                        })
                        .inner
                        .on_hover_text(i18n::t("支持导入 .bat / .sh 脚本或 Strata 运行配置 (.json)"))
                        .on_disabled_hover_text(i18n::t("文件选择器已打开，请先完成选择"))
                        .clicked()
                    {
                        do_import = true;
                    }
                    if !self.sidebar_multi_mode {
                        let del_sel_resp = ui
                            .add_enabled_ui(
                                self.selected.is_some() && !side_action_busy && !side_bg_busy,
                                |ui| theme::small_danger_button(ui, icons::TRASH, i18n::t("删除选中")),
                            )
                            .inner
                            .on_disabled_hover_text(if side_action_busy || side_bg_busy {
                                i18n::t("正在启动、调优或压测中，稍后再删除")
                            } else {
                                i18n::t("请先选择左侧脚本或模型")
                            });
                        if del_sel_resp.clicked() {
                            delete_target = self.selected.clone();
                        }
                    }
                    if theme::pill(ui, i18n::t("多选"), self.sidebar_multi_mode)
                        .on_hover_text(i18n::t("进入多选模式批量删除左侧脚本或模型（支持 Ctrl+点选 / Shift+区间连选）"))
                        .clicked()
                    {
                        self.sidebar_multi_mode = !self.sidebar_multi_mode;
                        self.confirm_sidebar_batch_delete = None;
                        self.sidebar_anchor = self.selected.clone();
                        if !self.sidebar_multi_mode {
                            self.sidebar_selected.clear();
                        }
                    }
                });
                if self.sidebar_multi_mode {
                    let sel_cnt = self.sidebar_selected.len();
                    ui.horizontal_wrapped(|ui| {
                        use egui_phosphor::regular as icons;
                        if theme::small_icon_button(ui, icons::CHECK_SQUARE, i18n::t("全选可见"), false).clicked() {
                            do_select_all_visible = true;
                        }
                        if ui
                            .add_enabled_ui(sel_cnt > 0, |ui| {
                                theme::small_icon_button(ui, icons::X, i18n::t("清空"), false)
                            })
                            .inner
                            .clicked()
                        {
                            self.sidebar_selected.clear();
                            self.confirm_sidebar_batch_delete = None;
                        }
                        let confirming = self.confirm_sidebar_batch_delete.is_some();
                        let del_lbl = if confirming {
                            crate::tf!("确认删除 ({})?", sel_cnt)
                        } else {
                            crate::tf!("批量删除 ({})", sel_cnt)
                        };
                        let del_resp = ui
                            .add_enabled_ui(sel_cnt > 0 && !side_action_busy && !side_bg_busy, |ui| {
                                if confirming {
                                    ui.add(
                                        egui::Button::new(
                                            egui::RichText::new(&del_lbl)
                                                .size(11.5)
                                                .color(egui::Color32::WHITE)
                                                .strong(),
                                        )
                                        .fill(theme::ERR)
                                        .rounding(6.0),
                                    )
                                } else {
                                    theme::small_danger_button(ui, icons::TRASH, &del_lbl)
                                }
                            })
                            .inner;
                        let del_resp = del_resp.on_disabled_hover_text(if side_action_busy || side_bg_busy {
                            i18n::t("正在启动、调优或压测中，稍后再删除")
                        } else {
                            i18n::t("请先勾选至少一项")
                        });
                        if del_resp.clicked() {
                            if confirming {
                                self.confirm_sidebar_batch_delete = None;
                                batch_delete = true;
                            } else {
                                self.confirm_sidebar_batch_delete = Some(std::time::Instant::now());
                                self.set_msg(
                                    i18n::t("再点一次确认删除（模型库条目仅移除记录，不删磁盘文件）"),
                                    false,
                                );
                            }
                        }
                        if sel_cnt > 0 {
                            ui.label(
                                egui::RichText::new(crate::tf!("已选择 {} 项", sel_cnt))
                                    .weak()
                                    .size(11.0),
                            );
                        }
                    });
                    ui.add_space(2.0);
                }

                if do_import_model {
                    self.spawn_picker(ctx, || BgUiResult::PickedGgufForAdd(pick_gguf_file()));
                }
                if do_import {
                    // 选脚本文件放后台线程（Windows 是 .bat，Linux 是 .sh），弹窗期间窗口保持响应
                    self.spawn_picker(ctx, || BgUiResult::PickedScript(pick_sh_file()));
                }

                let mut visible_items: Vec<SelectedItem> = Vec::new();
                let mut toggle_multi_item: Option<SelectedItem> = None;
                let mut enter_multi_with: Option<SelectedItem> = None;
                let mut range_select_to: Option<SelectedItem> = None;
                let cmd_held = ctx.input(|i| i.modifiers.command);
                let shift_held = ctx.input(|i| i.modifiers.shift);

                egui::ScrollArea::vertical()
                    .id_salt("sidebar_list_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                    let mut to_select: Option<SelectedItem> = None;
                    let mut commit_edit: Option<SelectedItem> = None;

                    // 第一段：脚本条目
                    // 选了「全部」时用引擎分组标题代替大标题，避免「脚本 / llama」两级跳。
                    // 用 refresh() 预先算好的轻量快照：不再每帧深拷贝 self.scripts
                    // （那会连每条脚本的 model_files 完整路径一起复制）。
                    let all_scripts: Vec<script::ScriptView> = self.scripts_view.clone();
                    let broken_scripts: Vec<String> = all_scripts
                        .iter()
                        .filter(|s| !s.running && !s.loading)
                        .filter_map(|s| {
                            script_health_cached(ctx, &s.path, s.kind)
                                .map(|r| format!("{} — {}", s.name, r))
                        })
                        .collect();
                    if broken_scripts.is_empty() {
                        self.sidebar_broken_only = false;
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            let lbl = crate::tf!("⚠ 失效脚本 ({})", broken_scripts.len());
                            let tip = format!(
                                "{}\n\n{}",
                                i18n::t("点击切换仅看失效脚本"),
                                broken_scripts.join("\n")
                            );
                            if theme::pill(ui, &lbl, self.sidebar_broken_only)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                self.sidebar_broken_only = !self.sidebar_broken_only;
                            }
                        });
                        ui.add_space(2.0);
                    }
                    // 按引擎分组（对应 scripts/ 下的 llama、strata、comfyui、sd 子目录）。
                    // 选了具体标签时就只剩一组，不再重复画分组标题。
                    let grouped = matches!(self.filter, Filter::All);
                    let kind_order = [
                        script::ScriptKind::Llama,
                        script::ScriptKind::Strata,
                        script::ScriptKind::Sd,
                        script::ScriptKind::Diffusers,
                    ];
                    let groups: Vec<Option<script::ScriptKind>> = if grouped {
                        kind_order.iter().map(|k| Some(*k)).collect()
                    } else {
                        vec![None]
                    };
                    let mut shown_any = false;
                    for kind_opt in groups {
                        if tag_filter_active {
                            break;
                        }
                        let rows: Vec<&script::ScriptView> = all_scripts
                            .iter()
                            .filter(|s| kind_opt.map(|k| s.kind == k).unwrap_or(true))
                            .filter(|s| match self.filter {
                                Filter::Kind(k) => s.kind == k,
                                _ => true,
                            })
                            .filter(|s| !self.sidebar_running_only || s.running || s.loading)
                            .filter(|s| {
                                !self.sidebar_broken_only
                                    || (!s.running
                                        && !s.loading
                                        && script_health_cached(ctx, &s.path, s.kind).is_some())
                            })
                            .filter(|s| {
                                if search_q.is_empty() {
                                    return true;
                                }
                                let eff_p = script::port_override_for(&s.path.to_string_lossy());
                                s.name.to_ascii_lowercase().contains(&search_q)
                                    || s.num.to_ascii_lowercase().contains(&search_q)
                                    || s.port.to_ascii_lowercase().contains(&search_q)
                                    || eff_p
                                        .as_deref()
                                        .is_some_and(|p| p.to_ascii_lowercase().contains(&search_q))
                                    || s.kind.label().to_ascii_lowercase().contains(&search_q)
                                    || s.strata_tag.to_ascii_lowercase().contains(&search_q)
                            })
                            .collect();
                        if rows.is_empty() {
                            continue;
                        }
                        shown_any = true;
                        if grouped {
                            if let Some(k) = kind_opt {
                                theme::section(ui, k.label());
                            }
                        }
                        for s in rows {
                            let item = SelectedItem::Script(s.path.clone());
                            // 正在原地改名：用输入框顶掉这一行
                            if self.editing.as_ref() == Some(&item) {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut self.editing_buf)
                                        .desired_width((ui.available_width() - 12.0).max(80.0)),
                                );
                                if self.edit_focus {
                                    resp.request_focus();
                                    self.edit_focus = false;
                                    continue;
                                }
                                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    self.editing = None;
                                } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) || resp.lost_focus() {
                                    commit_edit = Some(item.clone());
                                }
                                continue;
                            }
                            let is_sel = if self.sidebar_multi_mode {
                                self.sidebar_selected.contains(&item)
                            } else {
                                matches!(&self.selected, Some(SelectedItem::Script(p)) if p == &s.path)
                            };
                            visible_items.push(item.clone());
                            let broken_reason = if !s.running && !s.loading {
                                script_health_cached(ctx, &s.path, s.kind)
                            } else {
                                None
                            };
                            let color = if s.running {
                                theme::readable_accent(theme::OK, dark)
                            } else if s.loading {
                                theme::readable_accent(theme::WARN, dark)
                            } else if broken_reason.is_some() {
                                theme::readable_accent(theme::ERR, dark)
                            } else {
                                th.text_weak
                            };
                            let no = format!("{}{}", script::no_prefix(s.kind), s.num);
                            let eff_port = script::port_override_for(&s.path.to_string_lossy())
                                .unwrap_or_else(|| s.port.clone());
                            let port_lbl = if broken_reason.is_some() {
                                format!("⚠ :{}", eff_port)
                            } else {
                                format!(":{}", eff_port)
                            };
                            let mut resp = if self.sidebar_multi_mode {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let mut checked = self.sidebar_selected.contains(&item);
                                    if ui.checkbox(&mut checked, "").changed() {
                                        toggle_multi_item = Some(item.clone());
                                    }
                                    theme::list_row(
                                        ui,
                                        &no,
                                        &s.name,
                                        &port_lbl,
                                        color,
                                        is_sel,
                                        s.running,
                                    )
                                })
                                .inner
                            } else {
                                theme::list_row(
                                    ui,
                                    &no,
                                    &s.name,
                                    &port_lbl,
                                    color,
                                    is_sel,
                                    s.running,
                                )
                            };
                            if resp.hovered() {
                                let linked_model_tip = self
                                    .scripts
                                    .iter()
                                    .find(|full| full.path == s.path)
                                    .and_then(|full| self.find_linked_model_for_script(ctx, full))
                                    .map(|lm| {
                                        let (mr, ml, mp) = self.model_state(lm);
                                        if !s.running && !s.loading && (mr || ml) {
                                            crate::tf!("关联模型库：{}（运行中 :{}）", lm.name, mp)
                                        } else {
                                            crate::tf!("关联模型库：{}", lm.name)
                                        }
                                    });
                                match (&broken_reason, &linked_model_tip) {
                                    (Some(reason), Some(ltip)) => {
                                        resp = resp.on_hover_text(format!("{}\n{}", reason, ltip));
                                    }
                                    (Some(reason), None) => {
                                        resp = resp.on_hover_text(reason);
                                    }
                                    (None, Some(ltip)) => {
                                        resp = resp.on_hover_text(ltip);
                                    }
                                    (None, None) => {}
                                }
                            } else if let Some(reason) = &broken_reason {
                                resp = resp.on_hover_text(reason);
                            }
                            if resp.clicked() {
                                if shift_held {
                                    range_select_to = Some(item.clone());
                                } else if self.sidebar_multi_mode {
                                    toggle_multi_item = Some(item.clone());
                                } else if cmd_held {
                                    enter_multi_with = Some(item.clone());
                                } else {
                                    to_select = Some(SelectedItem::Script(s.path.clone()));
                                    self.sidebar_anchor = Some(item.clone());
                                    let now = std::time::Instant::now();
                                    let dbl = matches!(
                                        &self.last_click,
                                        Some((prev, t)) if prev == &item
                                            && now.duration_since(*t) < std::time::Duration::from_millis(500)
                                    );
                                    if dbl {
                                        self.editing = Some(item.clone());
                                        self.editing_buf = s.name.clone();
                                        self.edit_focus = true;
                                        self.last_click = None;
                                    } else {
                                        self.last_click = Some((item.clone(), now));
                                    }
                                }
                            }
                            resp.context_menu(|ui| {
                                use egui_phosphor::regular as icons;
                                let active = s.running || s.loading;
                                if active {
                                    let can_stop = !side_action_busy && !side_bg_busy;
                                    if ui
                                        .add_enabled(
                                            can_stop,
                                            egui::Button::new(theme::icon_rich_job(
                                                icons::STOP,
                                                12.5,
                                                i18n::t("停止"),
                                                12.5,
                                                if can_stop { th.text } else { th.text_weak },
                                            )),
                                        )
                                        .on_disabled_hover_text(i18n::t("正在启动、切换、测速或调优中，请稍候"))
                                        .clicked()
                                    {
                                        ctx_stop_script = Some(s.path.clone());
                                        ui.close_menu();
                                    }
                                } else {
                                    let can_start = !side_action_busy && !side_bg_busy;
                                    if ui
                                        .add_enabled(
                                            can_start,
                                            egui::Button::new(theme::icon_rich_job(
                                                icons::PLAY,
                                                12.5,
                                                i18n::t("启动"),
                                                12.5,
                                                if can_start { th.text } else { th.text_weak },
                                            )),
                                        )
                                        .on_disabled_hover_text(i18n::t("正在启动、切换、测速或调优中，请稍候"))
                                        .clicked()
                                    {
                                        ctx_start_script = Some(s.path.clone());
                                        ui.close_menu();
                                    }
                                }
                                ui.separator();
                                if ui.button(i18n::t("打开所在位置")).clicked() {
                                    reveal_target = Some(s.path.clone());
                                    ui.close_menu();
                                }
                                if ui.button(i18n::t("用默认编辑器打开")).clicked() {
                                    open_editor_target = Some(s.path.clone());
                                    ui.close_menu();
                                }
                                let rename_locked = active || side_action_busy || side_bg_busy;
                                if ui
                                    .add_enabled(!rename_locked, egui::Button::new(i18n::t("改名")))
                                    .on_disabled_hover_text(i18n::t("运行、切换或调优中暂不可改名"))
                                    .clicked()
                                {
                                    self.editing = Some(item.clone());
                                    self.editing_buf = s.name.clone();
                                    self.edit_focus = true;
                                    ui.close_menu();
                                }
                                let api_suffix = if matches!(s.kind, ScriptKind::Sd | ScriptKind::Diffusers) { "/" } else { "/v1" };
                                let api_url = format!("http://127.0.0.1:{}{}", eff_port, api_suffix);
                                if ui.button(i18n::t("复制接口地址")).clicked() {
                                    copy_url_target = Some(api_url);
                                    ui.close_menu();
                                }
                                if ui.button(i18n::t("复制启动命令")).clicked() {
                                    copy_cmd_script = Some(s.path.clone());
                                    ui.close_menu();
                                }
                                ui.separator();
                                let locked = active || side_action_busy || side_bg_busy;
                                let del_color = if locked {
                                    th.text_weak
                                } else {
                                    theme::readable_accent(theme::ERR, dark)
                                };
                                if ui
                                    .add_enabled(
                                        !locked,
                                        egui::Button::new(theme::icon_rich_job(
                                            icons::TRASH,
                                            12.5,
                                            i18n::t("删除"),
                                            12.5,
                                            del_color,
                                        )),
                                    )
                                    .clicked()
                                {
                                    delete_target = Some(SelectedItem::Script(s.path.clone()));
                                    ui.close_menu();
                                }
                            });
                        }
                    }

                    // 第二段：模型库模型（按解析出的实际引擎匹配「全部」「llama」「strata」筛选，支持自定义标签筛选，收藏置顶排前并透出微标）
                    if !self.model_store.models.is_empty() && !self.sidebar_broken_only {
                        let mut model_rows: Vec<(usize, crate::ui::library::ModelTags)> = self
                            .model_store
                            .models
                            .iter()
                            .enumerate()
                            .filter(|(_, m)| match self.filter {
                                Filter::All => true,
                                Filter::Kind(ScriptKind::Llama) => script::resolve_engine(m) != "strata",
                                Filter::Kind(ScriptKind::Strata) => script::resolve_engine(m) == "strata",
                                _ => false,
                            })
                            .filter(|(_, m)| {
                                !tag_filter_active
                                    || m.tags
                                        .iter()
                                        .any(|t| t.eq_ignore_ascii_case(&self.sidebar_tag_filter))
                            })
                            .filter(|(_, m)| {
                                if !self.sidebar_running_only {
                                    return true;
                                }
                                let (r, l, _) = self.model_state(m);
                                r || l
                            })
                            .filter_map(|(idx, m)| {
                                let tags = crate::ui::library::classify_model(m);
                                let (_, _, eff_port) = self.model_state(m);
                                let hit = search_q.is_empty()
                                    || m.name.to_ascii_lowercase().contains(&search_q)
                                    || m.port.to_ascii_lowercase().contains(&search_q)
                                    || eff_port.to_ascii_lowercase().contains(&search_q)
                                    || m.note.to_ascii_lowercase().contains(&search_q)
                                    || m.tags.iter().any(|t| t.to_ascii_lowercase().contains(&search_q))
                                    || tags.family.to_ascii_lowercase().contains(&search_q)
                                    || tags.quant.to_ascii_lowercase().contains(&search_q)
                                    || tags.size_tag.to_ascii_lowercase().contains(&search_q)
                                    || tags.engine.to_ascii_lowercase().contains(&search_q)
                                    || tags.category.label().to_ascii_lowercase().contains(&search_q)
                                    || tags.strata_series.as_ref().is_some_and(|si| {
                                        si.series.to_ascii_lowercase().contains(&search_q)
                                            || si.component.to_ascii_lowercase().contains(&search_q)
                                            || si.shape.to_ascii_lowercase().contains(&search_q)
                                    });
                                if hit {
                                    Some((idx, tags))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        model_rows.sort_by_key(|a| std::cmp::Reverse(self.model_store.models[a.0].pinned));
                        if !model_rows.is_empty() {
                            shown_any = true;
                            ui.add_space(6.0);
                            theme::section(ui, i18n::t("模型库"));
                            for (idx, tags) in model_rows.iter() {
                                let (m_name, m_path, m_pinned, m_is_strata_file) = {
                                    let m = &self.model_store.models[*idx];
                                    (
                                        m.name.clone(),
                                        m.path.clone(),
                                        m.pinned,
                                        script::is_strata_file(&m.path),
                                    )
                                };
                                let item = SelectedItem::Model(m_name.clone());
                                if self.editing.as_ref() == Some(&item) {
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut self.editing_buf)
                                            .desired_width((ui.available_width() - 12.0).max(80.0)),
                                    );
                                    if self.edit_focus {
                                        resp.request_focus();
                                        self.edit_focus = false;
                                        continue;
                                    }
                                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                        self.editing = None;
                                    } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) || resp.lost_focus() {
                                        commit_edit = Some(item.clone());
                                    }
                                    continue;
                                }
                                let is_sel = if self.sidebar_multi_mode {
                                    self.sidebar_selected.contains(&item)
                                } else {
                                    matches!(&self.selected, Some(SelectedItem::Model(n)) if n == &m_name)
                                };
                                visible_items.push(item.clone());
                                // 读取 refresh_state() 预计算的模型运行态与生效端口
                                let (running, loading, mport_owned) = self.model_state(&self.model_store.models[*idx]);
                                let mport = &mport_owned;
                                let file_exists = model_file_status_cached(ui.ctx(), &m_path)
                                    .map(|(e, _)| e)
                                    .unwrap_or(true);
                                let dot_color = if running {
                                    theme::readable_accent(theme::OK, dark)
                                } else if loading {
                                    theme::readable_accent(theme::WARN, dark)
                                } else if !file_exists {
                                    theme::readable_accent(theme::ERR, dark)
                                } else {
                                    theme::readable_accent(theme::ACCENT, dark)
                                };
                                let (badge, badge_color) = if !file_exists {
                                    (i18n::t("缺失").to_string(), theme::readable_accent(theme::ERR, dark))
                                } else {
                                    let fallback_quant = if tags.quant.is_empty() && !m_is_strata_file {
                                        gguf_meta_cached(ui.ctx(), &m_path)
                                            .and_then(|g| g.quant_name())
                                    } else {
                                        None
                                    };
                                    let (b_txt, b_col) = tags.sidebar_badge_with_fallback(fallback_quant);
                                    (b_txt, theme::readable_accent(b_col, dark))
                                };
                                let mut resp = if self.sidebar_multi_mode {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let mut checked = self.sidebar_selected.contains(&item);
                                        if ui.checkbox(&mut checked, "").changed() {
                                            toggle_multi_item = Some(item.clone());
                                        }
                                        theme::model_list_row(
                                            ui,
                                            &m_name,
                                            &badge,
                                            badge_color,
                                            &format!(":{}", mport),
                                            dot_color,
                                            is_sel,
                                            running,
                                            m_pinned,
                                            !file_exists,
                                        )
                                    })
                                    .inner
                                } else {
                                    theme::model_list_row(
                                        ui,
                                        &m_name,
                                        &badge,
                                        badge_color,
                                        &format!(":{}", mport),
                                        dot_color,
                                        is_sel,
                                        running,
                                        m_pinned,
                                        !file_exists,
                                    )
                                };
                                if resp.hovered() {
                                    let mut tip_parts: Vec<String> = vec![
                                        m_name.clone(),
                                        tags.engine.to_string(),
                                        tags.category.label().to_string(),
                                    ];
                                    if !tags.size_tag.is_empty() {
                                        tip_parts.push(tags.size_tag.clone());
                                    }
                                    if !badge.is_empty() && file_exists {
                                        tip_parts.push(badge.clone());
                                    }
                                    if !file_exists {
                                        tip_parts.push(i18n::t("⚠ 文件缺失").to_string());
                                    }
                                    if let Some(ls) = self.find_linked_script_for_model(ctx, &self.model_store.models[*idx]) {
                                        let lno = format!("{}{}", script::no_prefix(ls.kind), ls.num);
                                        let eff_ls_port = script::port_override_for(&script::script_key(ls))
                                            .unwrap_or_else(|| ls.port.clone());
                                        if !running && !loading && (ls.running || ls.loading) {
                                            tip_parts.push(crate::tf!(
                                                "关联脚本：{} · {}（运行中 :{}）",
                                                lno,
                                                ls.name,
                                                eff_ls_port
                                            ));
                                        } else {
                                            tip_parts.push(crate::tf!("关联脚本：{} · {}", lno, ls.name));
                                        }
                                    }
                                    let note_one_line: String = self.model_store.models[*idx]
                                        .note
                                        .split_whitespace()
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    if !note_one_line.is_empty() {
                                        let short_note: String = if note_one_line.chars().count() > 60 {
                                            format!("{}…", note_one_line.chars().take(60).collect::<String>())
                                        } else {
                                            note_one_line
                                        };
                                        tip_parts.push(crate::tf!("备注：{}", short_note));
                                    }
                                    resp = resp.on_hover_text(tip_parts.join(" · "));
                                }
                                if resp.clicked() {
                                    if shift_held {
                                        range_select_to = Some(item.clone());
                                    } else if self.sidebar_multi_mode {
                                        toggle_multi_item = Some(item.clone());
                                    } else if cmd_held {
                                        enter_multi_with = Some(item.clone());
                                    } else {
                                        to_select = Some(SelectedItem::Model(m_name.clone()));
                                        self.sidebar_anchor = Some(item.clone());
                                        let now = std::time::Instant::now();
                                        let dbl = matches!(
                                            &self.last_click,
                                            Some((prev, t)) if prev == &item
                                                && now.duration_since(*t) < std::time::Duration::from_millis(500)
                                        );
                                        if dbl {
                                            self.editing = Some(item.clone());
                                            self.editing_buf = m_name.clone();
                                            self.edit_focus = true;
                                            self.last_click = None;
                                        } else {
                                            self.last_click = Some((item.clone(), now));
                                        }
                                    }
                                }
                                let is_strata_m = tags.engine == "Strata";
                                let can_start_m = file_exists && (is_strata_m || !side_llama_dir.is_empty());
                                resp.context_menu(|ui| {
                                    use egui_phosphor::regular as icons;
                                    let active = running || loading;
                                    if active {
                                        let can_stop = !side_action_busy && !side_bg_busy;
                                        if ui
                                            .add_enabled(
                                                can_stop,
                                                egui::Button::new(theme::icon_rich_job(
                                                    icons::STOP,
                                                    12.5,
                                                    i18n::t("停止"),
                                                    12.5,
                                                    if can_stop { th.text } else { th.text_weak },
                                                )),
                                            )
                                            .on_disabled_hover_text(i18n::t("正在启动、切换、测速或调优中，请稍候"))
                                            .clicked()
                                        {
                                            ctx_stop_model = Some(m_name.clone());
                                            ui.close_menu();
                                        }
                                    } else {
                                        let can_start = can_start_m && !side_action_busy && !side_bg_busy;
                                        if ui
                                            .add_enabled(
                                                can_start,
                                                egui::Button::new(theme::icon_rich_job(
                                                    icons::PLAY,
                                                    12.5,
                                                    i18n::t("启动"),
                                                    12.5,
                                                    if can_start { th.text } else { th.text_weak },
                                                )),
                                            )
                                            .on_disabled_hover_text(if !can_start_m {
                                                i18n::t("文件缺失或尚未配置 llama.cpp 路径")
                                            } else {
                                                i18n::t("正在启动、切换、测速或调优中，请稍候")
                                            })
                                            .clicked()
                                        {
                                            ctx_start_model = Some(m_name.clone());
                                            ui.close_menu();
                                        }
                                    }
                                    let pin_lbl = if m_pinned {
                                        i18n::t("取消收藏")
                                    } else {
                                        i18n::t("置顶收藏")
                                    };
                                    if ui.button(pin_lbl).clicked() {
                                        ctx_pin_model = Some(m_name.clone());
                                        ui.close_menu();
                                    }
                                    if !sidebar_custom_tags.is_empty() {
                                        ui.menu_button(i18n::t("标签"), |ui| {
                                            for (tag, _) in &sidebar_custom_tags {
                                                let has = self.model_store.models[*idx]
                                                    .tags
                                                    .iter()
                                                    .any(|t| t.eq_ignore_ascii_case(tag));
                                                if ui.selectable_label(has, format!("#{}", tag)).clicked() {
                                                    ctx_toggle_tag_model = Some((m_name.clone(), tag.clone()));
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                    }
                                    if !file_exists
                                        && ui
                                            .add_enabled(
                                                !side_picking
                                                    && !active
                                                    && !side_bg_busy
                                                    && !side_action_busy,
                                                egui::Button::new(i18n::t("重新定位")),
                                            )
                                            .clicked()
                                    {
                                        ctx_relocate_model = Some(m_name.clone());
                                        ui.close_menu();
                                    }
                                    if ui.button(i18n::t("查看日志")).clicked() {
                                        ctx_log_model = Some(m_name.clone());
                                        ui.close_menu();
                                    }
                                    if file_exists
                                        && !is_strata_m
                                        && !side_llama_dir.is_empty()
                                        && ui
                                            .add_enabled(
                                                !active
                                                    && !side_bg_busy
                                                    && !side_action_busy,
                                                egui::Button::new(i18n::t("自动调优")),
                                            )
                                            .clicked()
                                    {
                                        ctx_tune_model = Some(m_name.clone());
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button(i18n::t("打开所在位置")).clicked() {
                                        reveal_target = Some(std::path::PathBuf::from(&m_path));
                                        ui.close_menu();
                                    }
                                    let rename_locked = active || side_bg_busy || side_action_busy;
                                    if ui
                                        .add_enabled(!rename_locked, egui::Button::new(i18n::t("改名")))
                                        .on_disabled_hover_text(i18n::t("运行、切换或调优中暂不可改名"))
                                        .clicked()
                                    {
                                        self.editing = Some(item.clone());
                                        self.editing_buf = m_name.clone();
                                        self.edit_focus = true;
                                        ui.close_menu();
                                    }
                                    let api_url = format!("http://127.0.0.1:{}/v1", mport);
                                    if ui.button(i18n::t("复制接口地址")).clicked() {
                                        copy_url_target = Some(api_url);
                                        ui.close_menu();
                                    }
                                    if ui.button(i18n::t("复制启动命令")).clicked() {
                                        copy_cmd_model = Some(m_name.clone());
                                        ui.close_menu();
                                    }
                                    if ui.button(i18n::t("导出为脚本")).clicked() {
                                        ctx_export_model = Some(m_name.clone());
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    let locked = active || side_bg_busy || side_action_busy;
                                    let del_color = if locked {
                                        th.text_weak
                                    } else {
                                        theme::readable_accent(theme::ERR, dark)
                                    };
                                    if ui
                                        .add_enabled(
                                            !locked,
                                            egui::Button::new(theme::icon_rich_job(
                                                icons::TRASH,
                                                12.5,
                                                i18n::t("删除"),
                                                12.5,
                                                del_color,
                                            )),
                                        )
                                        .clicked()
                                    {
                                        delete_target = Some(SelectedItem::Model(m_name.clone()));
                                        ui.close_menu();
                                    }
                                });
                            }
                        }
                    }

                    if (!search_q.is_empty() || self.sidebar_running_only || self.sidebar_broken_only || tag_filter_active) && !shown_any {
                        ui.add_space(14.0);
                        let empty_tip = if self.sidebar_broken_only && search_q.is_empty() && !self.sidebar_running_only && !tag_filter_active {
                            i18n::t("当前筛选下没有失效脚本")
                        } else if tag_filter_active && search_q.is_empty() && !self.sidebar_running_only {
                            i18n::t("当前标签筛选下没有匹配的模型")
                        } else if self.sidebar_running_only && search_q.is_empty() && !tag_filter_active {
                            i18n::t("当前没有正在运行的模型或脚本")
                        } else {
                            i18n::t("没有匹配的脚本或模型")
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(empty_tip)
                                    .size(12.0)
                                    .color(th.text_weak),
                            )
                            .wrap(),
                        );
                        if tag_filter_active {
                            ui.add_space(4.0);
                            if theme::small_soft_accent_button(ui, egui_phosphor::regular::X, i18n::t("清除标签筛选")).clicked() {
                                self.sidebar_tag_filter.clear();
                            }
                        }
                        if self.sidebar_broken_only {
                            ui.add_space(4.0);
                            if theme::small_soft_accent_button(ui, egui_phosphor::regular::LIST, i18n::t("显示全部")).clicked() {
                                self.sidebar_broken_only = false;
                            }
                        }
                    }


                    if do_select_all_visible {
                        self.sidebar_selected = visible_items.iter().cloned().collect();
                        self.confirm_sidebar_batch_delete = None;
                    }
                    if let Some(target) = range_select_to {
                        let was_multi = self.sidebar_multi_mode;
                        self.sidebar_multi_mode = true;
                        let anchor = self.sidebar_anchor.clone().or_else(|| self.selected.clone());
                        let anchor_idx = anchor
                            .as_ref()
                            .and_then(|a| visible_items.iter().position(|x| x == a));
                        let target_idx = visible_items.iter().position(|x| x == &target);
                        match (anchor_idx, target_idx) {
                            (Some(a), Some(b)) => {
                                if !was_multi && !cmd_held {
                                    self.sidebar_selected.clear();
                                }
                                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                                for it in &visible_items[lo..=hi] {
                                    self.sidebar_selected.insert(it.clone());
                                }
                                if self.sidebar_anchor.is_none() {
                                    self.sidebar_anchor = anchor;
                                }
                            }
                            _ => {
                                if !was_multi && !cmd_held {
                                    self.sidebar_selected.clear();
                                }
                                self.sidebar_selected.insert(target.clone());
                                self.sidebar_anchor = Some(target);
                            }
                        }
                        self.confirm_sidebar_batch_delete = None;
                    } else if let Some(it) = enter_multi_with {
                        self.sidebar_multi_mode = true;
                        self.sidebar_selected.clear();
                        if let Some(cur) = self.selected.clone() {
                            self.sidebar_selected.insert(cur);
                        }
                        self.sidebar_selected.insert(it.clone());
                        self.sidebar_anchor = Some(it);
                        self.confirm_sidebar_batch_delete = None;
                    } else if let Some(it) = toggle_multi_item {
                        if !self.sidebar_selected.remove(&it) {
                            self.sidebar_selected.insert(it.clone());
                        }
                        self.sidebar_anchor = Some(it);
                        self.confirm_sidebar_batch_delete = None;
                    }

                    self.handle_sidebar_actions(
                        ctx,
                        SidebarActions {
                            delete_target,
                            batch_delete,
                            reveal_target,
                            open_editor_target,
                            copy_url_target,
                            copy_cmd_script,
                            copy_cmd_model,
                            ctx_export_model,
                            ctx_start_script,
                            ctx_stop_script,
                            ctx_start_model,
                            ctx_stop_model,
                            ctx_pin_model,
                            ctx_toggle_tag_model,
                            ctx_relocate_model,
                            ctx_tune_model,
                            ctx_log_model,
                            to_select,
                            commit_edit,
                            side_llama_dir,
                        },
                    );

                    // 当前筛选下既没有脚本也没有模型库条目时再提示，避免只放了模型库模型却误报为空（且与上方搜索/标签空态不重复）
                    if self.filter != Filter::All
                        && search_q.is_empty()
                        && !self.sidebar_running_only
                        && !tag_filter_active
                        && !self.sidebar_broken_only
                    {
                        let n_scripts = self
                            .scripts
                            .iter()
                            .filter(|s| matches!(self.filter, Filter::Kind(k) if s.kind == k))
                            .count();
                        let n_models = self
                            .model_store
                            .models
                            .iter()
                            .filter(|m| match self.filter {
                                Filter::Kind(ScriptKind::Llama) => script::resolve_engine(m) != "strata",
                                Filter::Kind(ScriptKind::Strata) => script::resolve_engine(m) == "strata",
                                _ => false,
                            })
                            .count();
                        if n_scripts == 0 && n_models == 0 {
                            ui.add_space(14.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(i18n::t("这个筛选下没有脚本"))
                                        .size(12.0)
                                        .color(th.text_weak),
                                )
                                .wrap(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(i18n::t("点上面的「全部」看全部脚本"))
                                        .size(11.0)
                                        .color(th.text_weak),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
            });
    }
}
