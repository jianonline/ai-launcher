//! 日志与速度页、用量统计页、关于页。

use crate::*;

/// 人类可读的字节大小（B/KB/MB/GB）。
fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", n)
    } else {
        format!("{:.1} {}", v, UNITS[i])
    }
}

/// 格式化投机解码草稿接受率；当后端计数重置或异常导致 `accepted > draft` 时钳制到 `100.0%`。
pub(crate) fn format_accept_rate(accepted: u64, draft: u64) -> String {
    if draft == 0 {
        "—".to_string()
    } else {
        let clamped = accepted.min(draft);
        format!("{:.1}%", clamped as f64 / draft as f64 * 100.0)
    }
}

/// 按日志级别与关键词过滤行：`level = 0` 不限级别，`1` 保留 WARN/ERROR，`2` 仅保留 ERROR/FATAL/OOM；
/// `keyword` 非空时再按不区分大小写的子串匹配。
pub(crate) fn filter_log_lines(text: &str, level: u8, keyword: &str) -> String {
    let kw = keyword.trim().to_lowercase();
    if (level == 0 && kw.is_empty()) || text.is_empty() {
        return text.to_string();
    }
    let contains_ascii_word = |hay: &str, word: &str| -> bool {
        let bytes = hay.as_bytes();
        let wlen = word.len();
        let mut pos = 0usize;
        while let Some(rel) = hay[pos..].find(word) {
            let idx = pos + rel;
            let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
            let right_ok = idx + wlen >= bytes.len() || !bytes[idx + wlen].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
            pos = idx + wlen;
        }
        false
    };
    let is_err = |low: &str| -> bool {
        low.contains("error")
            || low.contains("err:")
            || low.contains("fatal")
            || low.contains("panic")
            || low.contains("failed")
            || contains_ascii_word(low, "oom")
            || low.contains("out of memory")
            || low.contains("cuda error")
            || low.contains("exception")
            || low.contains("traceback")
            || low.contains("enginedied")
            || low.contains("access violation")
            || low.contains("0xc000")
            || low.contains("is not a strata")
            || low.contains("exit code")
    };
    let mut out = String::new();
    for line in text.lines() {
        let low = if kw.is_ascii() {
            line.to_ascii_lowercase()
        } else {
            line.to_lowercase()
        };
        let level_ok = if level == 0 {
            true
        } else if level >= 2 {
            is_err(&low)
        } else {
            low.contains("warn") || is_err(&low)
        };
        if level_ok && (kw.is_empty() || low.contains(&kw)) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
        }
    }
    out
}

/// 从 Strata 运行日志中提取引擎崩溃摘要与内层引擎日志路径（如 `EngineDied: ... (see C:\...\strata-*.log)`）。
pub(crate) fn extract_strata_crash_info(log: &str) -> Option<(String, Option<String>)> {
    let mut summary_parts: Vec<String> = Vec::new();
    let mut inner_log: Option<String> = None;
    for raw in log.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let low = line.to_ascii_lowercase();
        if let Some(pos) = low.find("enginedied:") {
            let msg = line[pos..].trim().to_string();
            if let Some(rel) = low[pos..].find("(see ") {
                let after = &line[pos + rel + 5..];
                let mut depth = 1usize;
                let mut match_end = None;
                for (idx, ch) in after.char_indices() {
                    match ch {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                match_end = Some(idx);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(end) = match_end.or_else(|| after.rfind(')')) {
                    let cand = after[..end].trim();
                    if !cand.is_empty() {
                        inner_log = Some(cand.to_string());
                    }
                }
            }
            if !summary_parts.contains(&msg) {
                if summary_parts.len() >= 4 {
                    summary_parts.remove(0);
                }
                summary_parts.push(msg);
            }
        } else if low.contains("exit code 0x")
            || low.contains("access violation")
            || low.contains("is not a strata launch option")
        {
            let s = line.to_string();
            if !summary_parts.contains(&s) {
                if summary_parts.len() >= 4 {
                    summary_parts.remove(0);
                }
                summary_parts.push(s);
            }
        }
    }
    if summary_parts.is_empty() {
        None
    } else {
        Some((summary_parts.join(" · "), inner_log))
    }
}

/// 渲染等宽日志文本（包在深/浅自适应终端框内）：支持自动换行（纵向滚动）与不换行（双向滚动）。
pub(crate) fn show_log_scroll(ui: &mut egui::Ui, id: &str, text: &str, wrap: bool) {
    let th = theme::Theme::from_ctx(ui.ctx());
    let max_h = (ui.available_height() - 26.0).max(120.0);
    theme::terminal_frame(th).show(ui, |ui| {
        let scroll = if wrap {
            egui::ScrollArea::vertical()
        } else {
            egui::ScrollArea::both()
        };
        scroll
            .id_salt(id)
            .max_height(max_h)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let rich = egui::RichText::new(text).monospace().size(11.5).color(th.text);
                let lbl = if wrap {
                    egui::Label::new(rich).wrap()
                } else {
                    egui::Label::new(rich).extend()
                };
                ui.add(lbl);
            });
    });
}

impl App {
    /// 当日志中检测到 Strata 引擎异常退出时，渲染统一诊断横幅（含一键打开/复制与内层引擎日志尾部折叠预览）。
    pub(crate) fn render_strata_crash_banner(&mut self, ui: &mut egui::Ui, id_salt: &str) {
        let Some((reason, inner_log)) = extract_strata_crash_info(&self.log_cache) else {
            return;
        };
        let th = theme::Theme::from_ctx(ui.ctx());
        let err_col = theme::readable_accent(theme::ERR, th.dark);
        let inner_tail = inner_log
            .as_deref()
            .and_then(|lp| inner_log_tail_cached(ui.ctx(), lp, 40));
        let mut open_lp: Option<String> = None;
        let mut copy_inner: Option<String> = None;
        theme::card_bordered(ui, err_col, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(crate::tf!("⚠ 检测到引擎异常退出：{}", reason))
                            .color(err_col),
                    )
                    .wrap(),
                );
                if let Some(ref lp) = inner_log {
                    if theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::FOLDER_OPEN,
                        i18n::t("打开引擎日志"),
                        false,
                    )
                    .on_hover_text(lp)
                    .clicked()
                    {
                        open_lp = Some(lp.clone());
                    }
                    if let Some(ref tail) = inner_tail {
                        if !tail.trim().is_empty()
                            && theme::small_icon_button(
                                ui,
                                egui_phosphor::regular::COPY,
                                i18n::t("复制引擎日志"),
                                false,
                            )
                            .clicked()
                        {
                            copy_inner = Some(tail.clone());
                        }
                    }
                }
            });
            if let Some(ref tail) = inner_tail {
                if !tail.trim().is_empty() {
                    egui::CollapsingHeader::new(i18n::t("查看内层引擎日志尾部"))
                        .id_salt(id_salt)
                        .default_open(false)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt(format!("{}_scroll", id_salt))
                                .max_height(160.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(tail.trim()).monospace().size(11.0),
                                        )
                                        .wrap(),
                                    );
                                });
                        });
                }
            }
        });
        if let Some(lp) = open_lp {
            let p = std::path::PathBuf::from(&lp);
            match script::open_with_default_app(&p) {
                Ok(m) => self.set_msg(m, false),
                Err(_) => match script::reveal_file(&p) {
                    Ok(m) => self.set_msg(m, false),
                    Err(e) => self.set_msg(e, true),
                },
            }
        }
        if let Some(txt) = copy_inner {
            ui.ctx().copy_text(txt);
            self.set_msg(i18n::t("已复制引擎日志尾部"), false);
        }
        ui.add_space(4.0);
    }

    /// 日志/速度页：显示模型运行日志尾部（含速度信息）。
    pub(crate) fn log_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) {
        let th = theme::Theme::from_ctx(ui.ctx());
        let ok_col = theme::readable_accent(theme::OK, th.dark);

        // 顶部固定一行：运行日志 / 操作记录 切换 + 级别筛选 + 关键词搜索 + 自动换行 + 复制全部 + 清空日志
        ui.horizontal_wrapped(|ui| {
            if theme::pill(ui, i18n::t("运行日志"), !self.log_show_launch).clicked() {
                self.log_show_launch = false;
            }
            if theme::pill(ui, i18n::t("操作记录"), self.log_show_launch).clicked() {
                self.log_show_launch = true;
            }
            ui.separator();
            if !self.log_show_launch {
                for (lvl, label) in [(0u8, i18n::t("全部")), (1u8, "WARN+"), (2u8, "ERROR")] {
                    if theme::pill(ui, label, self.log_level_filter == lvl).clicked() {
                        self.log_level_filter = lvl;
                    }
                }
                ui.separator();
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.log_search)
                    .hint_text(i18n::t("搜索日志关键词…"))
                    .desired_width(145.0_f32.min((ui.available_width() - 24.0).max(90.0))),
            );
            if !self.log_search.is_empty()
                && theme::ghost_icon_button(
                    ui,
                    egui_phosphor::regular::X,
                    i18n::t("清空搜索"),
                )
                .clicked()
            {
                self.log_search.clear();
            }
            if theme::pill(ui, i18n::t("自动换行"), self.log_wrap).clicked() {
                self.log_wrap = !self.log_wrap;
            }
            ui.separator();
            if theme::small_icon_button(
                ui,
                egui_phosphor::regular::COPY,
                i18n::t("复制全部"),
                false,
            )
            .clicked()
            {
                let text = if self.log_show_launch {
                    let joined = self.launch_log.join("\n");
                    filter_log_lines(&joined, 0, &self.log_search)
                } else {
                    filter_log_lines(&self.log_cache, self.log_level_filter, &self.log_search)
                };
                if text.trim().is_empty() {
                    self.set_msg(i18n::t("暂无可复制的日志内容"), false);
                } else {
                    let is_filtered = (!self.log_show_launch && self.log_level_filter > 0)
                        || !self.log_search.trim().is_empty();
                    ui.ctx().copy_text(text);
                    self.set_msg(
                        if is_filtered {
                            i18n::t("已复制筛选后的日志")
                        } else {
                            i18n::t("已复制全部日志")
                        },
                        false,
                    );
                }
            }
            if theme::small_danger_button(
                ui,
                egui_phosphor::regular::TRASH,
                i18n::t("清空日志"),
            )
            .clicked()
            {
                if self.log_show_launch {
                    self.launch_log.clear();
                    self.set_msg(i18n::t("操作记录已清空"), false);
                } else if script::clear_log(s) {
                    self.log_cache.clear();
                    self.log_file_sig = None;
                    self.log_gen = self.log_gen.wrapping_add(1);
                    self.set_msg(i18n::t("日志已清空"), false);
                } else {
                    self.set_msg(i18n::t("日志被占用，等模型停稳再清"), true);
                }
            }
            if !self.log_actual_path_cache.is_empty() {
                if theme::small_icon_button(
                    ui,
                    egui_phosphor::regular::FOLDER_OPEN,
                    i18n::t("打开所在位置"),
                    false,
                )
                .on_hover_text(&self.log_actual_path_cache)
                .clicked()
                {
                    let p = std::path::PathBuf::from(&self.log_actual_path_cache);
                    match script::reveal_file(&p) {
                        Ok(m) => self.set_msg(m, false),
                        Err(e) => self.set_msg(e, true),
                    }
                }
                let log_fname = std::path::Path::new(&self.log_actual_path_cache)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&self.log_actual_path_cache);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(log_fname)
                            .monospace()
                            .weak()
                            .size(10.5),
                    )
                    .truncate(),
                )
                .on_hover_text(&self.log_actual_path_cache);
            }
        });
        ui.separator();
        if self.log_show_launch {
            if self.launch_log.is_empty() {
                ui.label(egui::RichText::new(i18n::t("还没有启动记录")).weak());
            } else {
                let joined = self.launch_log.join("\n");
                let filtered = filter_log_lines(&joined, 0, &self.log_search);
                let shown: &str = if filtered.is_empty() {
                    i18n::t("（当前筛选下没有匹配的日志行）")
                } else {
                    filtered.as_str()
                };
                show_log_scroll(ui, "log_launch", shown, self.log_wrap);
            }
        } else if s.running || s.loading {
            // 从日志 + 运行中 /metrics 提取速度
            let (prompt, eval) = if s.kind == ScriptKind::Llama {
                let eff_port = script::port_override_for(&script::script_key(s))
                    .unwrap_or_else(|| s.port.clone());
                let st = self.llama_runtime_stats(ui.ctx(), &eff_port, s.running);
                (st.prompt_speed, st.eval_speed)
            } else if s.kind == ScriptKind::Strata {
                let skey = script::script_key(s);
                if s.running && !self.strata_stream.is_connected_for(&skey) {
                    self.spawn_strata_probe(ui.ctx(), s);
                }
                let snap = match self
                    .strata_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    Some((k, v)) if k == &skey => v.clone(),
                    _ => Default::default(),
                };
                let (log_p, log_e) = script::extract_speed(&self.log_cache);
                let p = snap
                    .prefill_tok_s
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|v| format!("{:.1} t/s", v))
                    .unwrap_or(log_p);
                let e = snap
                    .answer_tok_s
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|v| format!("{:.1} t/s", v))
                    .unwrap_or(log_e);
                (p, e)
            } else {
                script::extract_speed(&self.log_cache)
            };
            if !prompt.is_empty() || !eval.is_empty() {
                let pv = if prompt.is_empty() {
                    "--".to_string()
                } else {
                    prompt.clone()
                };
                let ev = if eval.is_empty() {
                    "--".to_string()
                } else {
                    eval.clone()
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("预填")).weak());
                    ui.label(egui::RichText::new(pv).color(ok_col).monospace().strong());
                    ui.label(egui::RichText::new(i18n::t("· 解码")).weak());
                    ui.label(egui::RichText::new(ev).color(ok_col).monospace().strong());
                });
                ui.separator();
            }
            self.render_strata_crash_banner(ui, "script_strata_crash_live");
            let filtered =
                filter_log_lines(&self.log_cache, self.log_level_filter, &self.log_search);
            let log_text: &str = if self.log_cache.is_empty() {
                i18n::t("（日志为空，模型可能还在初始化）")
            } else if filtered.is_empty() {
                i18n::t("（当前筛选下没有匹配的日志行）")
            } else {
                filtered.as_str()
            };
            show_log_scroll(ui, "log_live", log_text, self.log_wrap);
        } else {
            // 未运行：直接展示已缓存的日志尾部（切换条目与定时刷新时更新，避免每帧全量读盘）
            if self.log_cache.trim().is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(egui::RichText::new(i18n::t("模型未运行，没有日志")).weak());
                });
            } else {
                self.render_strata_crash_banner(ui, "script_strata_crash_hist");
                ui.label(
                    egui::RichText::new(i18n::t("历史日志（模型未运行）"))
                        .weak()
                        .size(11.0),
                );
                ui.separator();
                let filtered =
                    filter_log_lines(&self.log_cache, self.log_level_filter, &self.log_search);
                let shown: &str = if filtered.is_empty() {
                    i18n::t("（当前筛选下没有匹配的日志行）")
                } else {
                    filtered.as_str()
                };
                show_log_scroll(ui, "log_hist", shown, self.log_wrap);
            }
        }
    }

    /// 全局用量页：自动采集所有运行过且产生用量数据的模型，以汇总卡 + 明细表格形式展示。
    pub(crate) fn usage_table_tab(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        th: theme::Theme,
    ) {
        self.spawn_all_running_usage_probe(ctx, std::time::Duration::from_secs(2));
        if self.scripts.iter().any(|s| s.running)
            || self.model_store.models.iter().any(|m| self.model_state(m).0)
        {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }

        let (totals, records) = script::all_model_usage();
        let running_names: std::collections::HashSet<String> = self
            .scripts
            .iter()
            .filter(|s| s.running)
            .map(|s| s.name.clone())
            .chain(
                self.model_store
                    .models
                    .iter()
                    .filter(|m| self.model_state(m).0)
                    .map(|m| m.name.clone()),
            )
            .collect();

        let mut clear_all = false;
        let mut clear_one: Option<String> = None;

        ui.horizontal_wrapped(|ui| {
            theme::icon_label(
                ui,
                egui_phosphor::regular::CHART_BAR,
                18.0,
                theme::readable_accent(theme::ACCENT, th.dark),
            );
            ui.label(egui::RichText::new(i18n::t("用量统计")).size(17.0).strong());
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t("自动记录所有运行过且产生用量数据的模型，重启不丢失"))
                        .size(11.5)
                        .color(th.text_weak),
                )
                .wrap(),
            );
            if !records.is_empty() {
                ui.add_space(8.0);
                if theme::danger_button(
                    ui,
                    egui_phosphor::regular::TRASH,
                    i18n::t("清空全部"),
                )
                .clicked()
                {
                    clear_all = true;
                }
            }
        });
        ui.add_space(10.0);

        // 顶部汇总卡片（宽屏 4 列，窄屏/高缩放自动降为 2×2，避免文字挤压错位）
        let accept_total = format_accept_rate(totals.accepted, totals.draft);
        let cache_col = theme::readable_accent(theme::ACCENT, th.dark);
        let ok_col = theme::readable_accent(theme::OK, th.dark);
        let draft_col = theme::readable_accent(egui::Color32::from_rgb(200, 160, 255), th.dark);
        let strata_chip_col =
            theme::readable_accent(egui::Color32::from_rgb(190, 145, 255), th.dark);
        let llama_chip_col =
            theme::readable_accent(egui::Color32::from_rgb(120, 170, 255), th.dark);

        theme::card(ui, |ui| {
            if ui.available_width() >= 560.0 {
                ui.columns(4, |cols| {
                    draw_usage_sum(&mut cols[0], th, i18n::t("累计输入"), &fmt_num(totals.prompt), ok_col);
                    draw_usage_sum(&mut cols[1], th, i18n::t("累计输出"), &fmt_num(totals.output), th.text);
                    draw_usage_sum(&mut cols[2], th, i18n::t("缓存命中"), &fmt_num(totals.cached), cache_col);
                    draw_usage_sum(&mut cols[3], th, i18n::t("草稿接受率"), &accept_total, draft_col);
                });
            } else {
                ui.columns(2, |cols| {
                    draw_usage_sum(&mut cols[0], th, i18n::t("累计输入"), &fmt_num(totals.prompt), ok_col);
                    draw_usage_sum(&mut cols[1], th, i18n::t("累计输出"), &fmt_num(totals.output), th.text);
                });
                ui.add_space(8.0);
                ui.columns(2, |cols| {
                    draw_usage_sum(&mut cols[0], th, i18n::t("缓存命中"), &fmt_num(totals.cached), cache_col);
                    draw_usage_sum(&mut cols[1], th, i18n::t("草稿接受率"), &accept_total, draft_col);
                });
            }
        });
        ui.add_space(10.0);

        // 模型用量表格
        theme::card(ui, |ui| {
            if records.is_empty() {
                ui.add_space(28.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(i18n::t(
                            "暂无用量数据，启动模型并对话后会自动记录到此处",
                        ))
                        .size(13.0)
                        .color(th.text_weak),
                    );
                });
                ui.add_space(28.0);
            } else {
                egui::ScrollArea::both()
                    .id_salt("usage_models_table_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("usage_models_table")
                            .num_columns(9)
                            .striped(true)
                            .spacing([20.0, 10.0])
                            .show(ui, |ui| {
                                for h in [
                                    i18n::t("模型"),
                                    i18n::t("引擎"),
                                    i18n::t("端口"),
                                    i18n::t("输入 Token"),
                                    i18n::t("缓存命中"),
                                    i18n::t("输出 Token"),
                                    i18n::t("草稿 Tokens"),
                                    i18n::t("草稿接受率"),
                                    i18n::t("操作"),
                                ] {
                                    ui.label(
                                        egui::RichText::new(h)
                                            .size(11.5)
                                            .color(th.text_muted)
                                            .strong(),
                                    );
                                }
                                ui.end_row();

                                for rec in &records {
                                    let is_run = running_names.contains(&rec.name);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let (r, _) = ui.allocate_exact_size(
                                            egui::vec2(8.0, 8.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().circle_filled(
                                            r.center(),
                                            3.5,
                                            if is_run { ok_col } else { th.text_muted },
                                        );
                                        ui.label(
                                            egui::RichText::new(&rec.name)
                                                .size(12.5)
                                                .strong()
                                                .color(if is_run { ok_col } else { th.text }),
                                        );
                                    });
                                    let eng_lbl = if rec.engine.is_empty() {
                                        "—"
                                    } else {
                                        rec.engine.as_str()
                                    };
                                    let eng_col = if eng_lbl.eq_ignore_ascii_case("strata") {
                                        strata_chip_col
                                    } else {
                                        llama_chip_col
                                    };
                                    theme::chip(ui, eng_lbl, eng_col);

                                    let port_txt = if rec.port.is_empty() {
                                        "—".to_string()
                                    } else {
                                        format!(":{}", rec.port)
                                    };
                                    ui.label(
                                        egui::RichText::new(port_txt)
                                            .size(12.0)
                                            .monospace()
                                            .color(th.text_weak),
                                    );
                                    ui.label(
                                        egui::RichText::new(fmt_num(rec.usage.prompt))
                                            .size(12.5)
                                            .monospace(),
                                    );
                                    ui.label(
                                        egui::RichText::new(fmt_num(rec.usage.cached))
                                            .size(12.5)
                                            .monospace()
                                            .color(cache_col),
                                    );
                                    ui.label(
                                        egui::RichText::new(fmt_num(rec.usage.output))
                                            .size(12.5)
                                            .monospace()
                                            .strong(),
                                    );
                                    ui.label(
                                        egui::RichText::new(fmt_num(rec.usage.draft))
                                            .size(12.5)
                                            .monospace()
                                            .color(th.text_weak),
                                    );
                                    let acc =
                                        format_accept_rate(rec.usage.accepted, rec.usage.draft);
                                    ui.label(
                                        egui::RichText::new(acc)
                                            .size(12.5)
                                            .monospace()
                                            .color(draft_col),
                                    );
                                    if theme::ghost_icon_button(
                                        ui,
                                        egui_phosphor::regular::X,
                                        i18n::t("移除该模型用量记录"),
                                    )
                                    .clicked()
                                    {
                                        clear_one = Some(rec.name.clone());
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            }
        });

        if clear_all {
            self.usage_gen
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            script::clear_usage();
            self.usage_poll_at = None;
            self.set_msg(i18n::t("已清空用量统计"), false);
        } else if let Some(name) = clear_one {
            self.usage_gen
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            script::clear_model_usage(&name);
            self.usage_poll_at = None;
            self.set_msg(crate::tf!("已移除 {} 的用量记录", name), false);
        }
    }

    /// 关于正文：在设置页的「关于」分区展示。
    pub(crate) fn about_body(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_width();
        let pic_w = 236.0_f32.min((avail * 0.34).max(160.0));
        let side_by_side = avail >= 600.0;
        let render_portrait = |ui: &mut egui::Ui, w: f32| {
            ui.vertical(|ui| {
                ui.add(
                    egui::Image::new(egui::ImageSource::Bytes {
                        uri: "bytes://saya-portrait.png".into(),
                        bytes: egui::load::Bytes::Static(include_bytes!("../saya.png")),
                    })
                    .max_width(w)
                    .rounding(12.0),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(i18n::t("Saya · 本程序的搭档"))
                        .size(11.0)
                        .weak(),
                );
            });
        };
        let mut render_text = |ui: &mut egui::Ui| {
            let th = theme::Theme::from_ctx(ui.ctx());
            let ok_col = theme::readable_accent(theme::OK, th.dark);
            let warn_col = theme::readable_accent(theme::WARN, th.dark);
            let err_col = theme::readable_accent(theme::ERR, th.dark);
            let update_install_locked = self.engine_job.running
                || self.engine_action_busy()
                || self.hub_dl_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self
                    .strata_tune_busy
                    .load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                || self.bench_running;

            ui.label(egui::RichText::new(i18n::t("模型启动器")).size(22.0).strong());
            let upd_busy = self
                .app_update_busy
                .load(std::sync::atomic::Ordering::SeqCst);
            let upd_snap = self.app_update.clone();
            let update_ready_snap = self.update_ready.clone();
            let update_error_snap = self.update_error.clone();
            let update_warn_snap = self.update_warn.clone();
            let update_busy_snap = self.update_busy.load(std::sync::atomic::Ordering::SeqCst);
            ui.horizontal_wrapped(|ui| {
                theme::chip_mono(
                    ui,
                    &format!("v{}", env!("CARGO_PKG_VERSION")),
                    theme::readable_accent(theme::ACCENT, th.dark),
                );
                if ui
                    .add_enabled_ui(!upd_busy, |ui| {
                        theme::small_icon_button(
                            ui,
                            egui_phosphor::regular::ARROWS_CLOCKWISE,
                            i18n::t("检查更新"),
                            false,
                        )
                    })
                    .inner
                    .on_disabled_hover_text(i18n::t("正在检查新版本…"))
                    .clicked()
                    && self.spawn_app_update_check(ui.ctx(), true)
                {
                    self.set_msg(i18n::t("正在检查新版本…"), false);
                }
                let upd_log = engine::appdata_dir().join("update.log");
                if file_exists_cached(&upd_log.display().to_string())
                    && theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::FOLDER_OPEN,
                        i18n::t("查看更新日志"),
                        false,
                    )
                    .clicked()
                {
                    match script::reveal_file(&upd_log) {
                        Ok(m) => self.set_msg(m, false),
                        Err(e) => self.set_msg(e, true),
                    }
                }
                if upd_busy {
                    ui.spinner();
                } else if let Some(upd) = upd_snap.as_ref() {
                    if ui
                        .selectable_label(
                            false,
                            egui::RichText::new(crate::tf!(
                                "发现新版本 v{} · 前往下载",
                                upd.latest
                            ))
                            .color(warn_col)
                            .size(12.0)
                            .strong(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        open_in_browser(&upd.url);
                    }
                } else if self.app_update_checked {
                    ui.label(
                        egui::RichText::new(i18n::t("当前已是最新版本"))
                            .color(ok_col)
                            .size(11.5),
                    );
                }
            });
            ui.add_space(4.0);
            if update_busy_snap {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(i18n::t("正在下载更新…"));
                });
            } else if let Some((tmp, ver)) = &update_ready_snap {
                let asset_hint = upd_snap
                    .as_ref()
                    .and_then(|u| u.asset_name.clone())
                    .map(|a| format!("（{}）", a))
                    .unwrap_or_default();
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(crate::tf!(
                                "新版本 v{} 已下载{}",
                                ver,
                                asset_hint
                            ))
                            .color(ok_col)
                            .size(12.0)
                            .strong(),
                        )
                        .wrap(),
                    );
                    let install_resp = ui
                        .add_enabled_ui(!update_install_locked, |ui| {
                            theme::small_soft_accent_button(
                                ui,
                                egui_phosphor::regular::DOWNLOAD_SIMPLE,
                                &crate::tf!("重启安装更新（v{}）", ver),
                            )
                        })
                        .inner;
                    let install_resp = if update_install_locked {
                        install_resp.on_disabled_hover_text(i18n::t(
                            "正在执行引擎下载、调优或压测任务，请等待完成后再安装更新",
                        ))
                    } else {
                        install_resp
                    };
                    if install_resp.clicked() {
                        if !tmp.is_file() {
                            self.update_ready = None;
                            self.set_msg(i18n::t("更新安装包已失效，请重新下载"), true);
                        } else {
                            match crate::update::current_exe() {
                                Some(exe) => match crate::update::spawn_helper(tmp, &exe) {
                                    Ok(()) => {
                                        // std::process::exit(0) 不会触发 App::drop，退出前必须先停掉路由与全部模型子进程，防止孤儿进程继续占显存与端口
                                        self.router.stop();
                                        self.strata_stream.stop();
                                        let active: Vec<ModelScript> = self
                                            .scripts
                                            .iter()
                                            .filter(|s| s.running || s.loading)
                                            .cloned()
                                            .collect();
                                        let active_models: Vec<model_store::LlamaModel> = self
                                            .model_store
                                            .models
                                            .iter()
                                            .filter(|m| {
                                                let (r, l, _) = self.model_state(m);
                                                r || l
                                            })
                                            .cloned()
                                            .collect();
                                        let (tx, rx) = std::sync::mpsc::channel();
                                        std::thread::spawn(move || {
                                            for s in &active {
                                                let _ = script::stop_script(s);
                                            }
                                            for m in &active_models {
                                                let _ = script::stop_llama_direct(m);
                                            }
                                            script::kill_all_owned_pids();
                                            let _ = tx.send(());
                                        });
                                        let _ = rx.recv_timeout(std::time::Duration::from_secs(4));
                                        script::flush_usage();
                                        self.tray.cleanup();
                                        std::process::exit(0);
                                    }
                                    Err(e) => {
                                        self.set_msg(crate::tf!("无法启动更新程序：{}", e), true)
                                    }
                                },
                                None => self.set_msg(
                                    i18n::t("无法定位当前程序路径，无法安装更新"),
                                    true,
                                ),
                            }
                        }
                    }
                });
                if let Some(w) = &update_warn_snap {
                    ui.add(egui::Label::new(egui::RichText::new(w.as_str()).color(warn_col).size(11.5)).wrap());
                }
            } else if let Some(err) = &update_error_snap {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(crate::tf!("更新下载失败：{}", err))
                                .color(err_col)
                                .size(11.5),
                        )
                        .wrap(),
                    );
                    if theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::ARROWS_CLOCKWISE,
                        i18n::t("重试下载"),
                        false,
                    )
                    .clicked()
                    {
                        if let Some(upd) = upd_snap.as_ref().filter(|u| u.asset_url.is_some()) {
                            let _ = self.spawn_update_download(ui.ctx(), upd);
                        }
                    }
                });
            } else if let Some(upd) = upd_snap.as_ref().filter(|u| u.asset_url.is_some()) {
                let size_label = upd
                    .asset_size
                    .map(|s| format!(" · {}", fmt_bytes(s)))
                    .unwrap_or_default();
                if theme::small_soft_accent_button(
                    ui,
                    egui_phosphor::regular::DOWNLOAD_SIMPLE,
                    &crate::tf!("下载更新 v{}{}", upd.latest, size_label),
                )
                .clicked()
                {
                    let upd2 = upd.clone();
                    let _ = self.spawn_update_download(ui.ctx(), &upd2);
                }
            }
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "本地模型的一键启动器：扫描脚本目录、模型库直启、局域网共享、ComfyUI 工作流。",
                    ))
                    .size(13.0),
                )
                .wrap(),
            );
            ui.add_space(12.0);

            let project = "https://github.com/jianonline/ai-launcher";
            let issues = "https://github.com/jianonline/ai-launcher/issues";
            theme::card(ui, |ui| {
                egui::Grid::new("about_grid")
                    .num_columns(3)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(i18n::t("作者")).size(12.0).weak());
                        ui.label(egui::RichText::new("Hitomi Saya").size(13.0));
                        ui.label("");
                        ui.end_row();

                        ui.label(egui::RichText::new(i18n::t("项目地址")).size(12.0).weak());
                        ui.add(egui::Label::new(egui::RichText::new(project).size(13.0)).wrap());
                        if theme::small_icon_button(
                            ui,
                            egui_phosphor::regular::ARROW_SQUARE_OUT,
                            i18n::t("打开"),
                            false,
                        )
                        .clicked()
                        {
                            open_in_browser(project);
                        }
                        ui.end_row();

                        ui.label(egui::RichText::new(i18n::t("问题反馈")).size(12.0).weak());
                        ui.add(egui::Label::new(egui::RichText::new(issues).size(13.0)).wrap());
                        if theme::small_icon_button(
                            ui,
                            egui_phosphor::regular::ARROW_SQUARE_OUT,
                            i18n::t("打开"),
                            false,
                        )
                        .clicked()
                        {
                            open_in_browser(issues);
                        }
                        ui.end_row();

                        ui.label(egui::RichText::new(i18n::t("技术栈")).size(12.0).weak());
                        ui.label(egui::RichText::new("Rust / eframe / egui 0.29").size(13.0));
                        ui.label("");
                        ui.end_row();

                        ui.label(egui::RichText::new(i18n::t("许可证")).size(12.0).weak());
                        ui.label(egui::RichText::new("MIT").size(13.0));
                        ui.label("");
                        ui.end_row();
                    });
            });

            ui.add_space(12.0);
            theme::card(ui, |ui| {
                theme::section(ui, i18n::t("协助"));
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "界面设计、跨平台适配与大部分功能实现，由 AI 助手 Saya 一起完成。",
                        ))
                        .size(13.0),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t("就是那个嘴上嫌弃、手上不停的小狐狸。"))
                            .size(12.0)
                            .weak(),
                    )
                    .wrap(),
                );
            });

            ui.add_space(12.0);
            theme::card(ui, |ui| {
                theme::section(ui, i18n::t("依赖的开源项目"));
                ui.add_space(4.0);
                egui::ScrollArea::horizontal()
                    .id_salt("about_deps_scroll")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Grid::new("about_deps_grid")
                            .num_columns(4)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                for (name, repo, author, lic) in [
                                    (
                                        "llama.cpp",
                                        "ggml-org/llama.cpp",
                                        i18n::t("Georgi Gerganov 与贡献者"),
                                        "MIT",
                                    ),
                                    ("Strata", "Niko1221/Strata", "Niko1221", "MIT"),
                                    ("ComfyUI", "comfyanonymous/ComfyUI", "comfyanonymous", "GPL-3.0"),
                                    (
                                        "stable-diffusion.cpp",
                                        "leejet/stable-diffusion.cpp",
                                        "leejet",
                                        "MIT",
                                    ),
                                ] {
                                    ui.label(egui::RichText::new(name).size(12.5).strong());
                                    ui.label(egui::RichText::new(author).size(11.5).weak());
                                    ui.label(
                                        egui::RichText::new(format!("{} · {}", repo, lic))
                                            .size(11.0)
                                            .weak(),
                                    );
                                    if theme::small_icon_button(
                                        ui,
                                        egui_phosphor::regular::ARROW_SQUARE_OUT,
                                        i18n::t("打开"),
                                        false,
                                    )
                                    .clicked()
                                    {
                                        open_in_browser(&format!("https://github.com/{}", repo));
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "没有这几个项目，这个启动器没有任何东西可启动；引擎与格式都归它们所有，本项目只负责起停与参数。",
                        ))
                        .size(11.5)
                        .weak(),
                    )
                    .wrap(),
                );
            });

            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "本程序只管起停与参数，模型和脚本都留在你自己的机器上。",
                    ))
                    .size(12.0)
                    .weak(),
                )
                .wrap(),
            );
        };
        if side_by_side {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2((avail - pic_w - 28.0).max(240.0), ui.available_height()),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| render_text(ui),
                );
                ui.add_space(10.0);
                render_portrait(ui, pic_w);
            });
        } else {
            render_text(ui);
            ui.add_space(14.0);
            render_portrait(ui, 200.0_f32.min(avail));
        }
    }
}

fn draw_usage_sum(
    ui: &mut egui::Ui,
    th: theme::Theme,
    title: &str,
    value: &str,
    col: egui::Color32,
) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(title).size(11.5).color(th.text_weak));
        ui.add_space(3.0);
        ui.label(
            egui::RichText::new(value)
                .size(18.0)
                .monospace()
                .strong()
                .color(col),
        );
    });
}

#[cfg(test)]
mod log_filter_tests {
    use super::{extract_strata_crash_info, filter_log_lines, format_accept_rate};

    #[test]
    fn test_format_accept_rate_clamps_overflow() {
        assert_eq!(format_accept_rate(0, 0), "—");
        assert_eq!(format_accept_rate(75, 100), "75.0%");
        assert_eq!(format_accept_rate(150, 100), "100.0%");
    }

    #[test]
    fn test_filter_log_lines_levels() {
        let log = "INFO server listening on 8080\nWARN kv cache tight\nERROR CUDA out of memory\nnormal line\n";
        assert_eq!(filter_log_lines(log, 0, ""), log);
        assert_eq!(
            filter_log_lines(log, 1, ""),
            "WARN kv cache tight\nERROR CUDA out of memory"
        );
        assert_eq!(filter_log_lines(log, 2, ""), "ERROR CUDA out of memory");
        assert_eq!(
            filter_log_lines(log, 0, "8080"),
            "INFO server listening on 8080"
        );
        assert_eq!(filter_log_lines(log, 1, "cuda"), "ERROR CUDA out of memory");
        assert_eq!(filter_log_lines(log, 2, "kv cache"), "");

        let crash = "serve.server_parts.engines.EngineDied: the engine exited before it was ready (see C:\\Strata\\install\\strata-qwen4.log)\nthe engine process ended: exit code 0xC0000005: access violation\n";
        assert!(filter_log_lines(crash, 2, "").contains("EngineDied"));
        assert!(filter_log_lines(crash, 2, "").contains("0xC0000005"));
        let (summary, inner) = extract_strata_crash_info(crash).expect("应提取 Strata 崩溃信息");
        assert!(summary.contains("EngineDied"));
        assert!(summary.contains("0xC0000005"));
        assert_eq!(
            inner.as_deref(),
            Some("C:\\Strata\\install\\strata-qwen4.log")
        );

        let crash_x86 = "EngineDied: crash (see C:\\Program Files (x86)\\Strata\\strata.log)";
        let (_, inner_x86) = extract_strata_crash_info(crash_x86).expect("应兼容含括号路径");
        assert_eq!(
            inner_x86.as_deref(),
            Some("C:\\Program Files (x86)\\Strata\\strata.log")
        );

        let crash_trailing =
            "EngineDied: crash (see C:\\Program Files (x86)\\Strata\\strata.log) (exit code 1)";
        let (_, inner_trailing) =
            extract_strata_crash_info(crash_trailing).expect("应兼容路径后跟随括号说明");
        assert_eq!(
            inner_trailing.as_deref(),
            Some("C:\\Program Files (x86)\\Strata\\strata.log")
        );

        // 非相邻重复行（如循环重试交替产生）也应去重，不能无限拼接横幅
        let repeated = format!("{}{}", crash, crash);
        let (rep_summary, _) = extract_strata_crash_info(&repeated).expect("重复崩溃日志应提取");
        assert_eq!(rep_summary, summary);

        // 超过 4 条崩溃记录时应保留最新的 4 条，而非停留在最早 4 条
        let many = (1..=6)
            .map(|i| format!("EngineDied: err {} (see C:\\logs\\c{}.log)", i, i))
            .collect::<Vec<_>>()
            .join("\n");
        let (latest_summary, latest_inner) =
            extract_strata_crash_info(&many).expect("应提取最新崩溃摘要");
        assert!(!latest_summary.contains("err 1"));
        assert!(latest_summary.contains("err 6"));
        assert_eq!(latest_inner.as_deref(), Some("C:\\logs\\c6.log"));

        // "oom" 仅按词边界匹配，避免把 headroom/bloom 误判成 ERROR
        let benign = "INFO kv headroom 4096 MB\nINFO bloom filter ready\nCUDA_OOM on gpu 0\n";
        assert_eq!(filter_log_lines(benign, 2, ""), "CUDA_OOM on gpu 0");
    }
}
