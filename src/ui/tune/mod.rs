//! 调参标签页：ComfyUI / 模型库 / Strata / llama.cpp。

use crate::*;

mod comfy;
mod llama_script;
mod model_llama;
mod model_strata;
mod strata_config;
mod strata_script;

/// 响应式计算参数表单左侧标签列宽度，避免在窄窗下挤压控件或在宽窗下过度留白。
pub(super) fn tune_label_width(ui: &egui::Ui) -> f32 {
    (ui.available_width() * 0.34).clamp(155.0, 235.0)
}

/// 不重叠的纯标签参数行（左侧固定宽度可截断标签 + 右侧独立纵向控件区，彻底避免 `egui::Grid` 折行文字与下一行重叠）。
pub(super) fn tune_row_plain(
    ui: &mut egui::Ui,
    label_w: f32,
    label: &str,
    add_value: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let lw = label_w.min((ui.available_width() - 140.0).max(90.0));
        ui.allocate_ui_with_layout(
            egui::vec2(lw, 28.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add(egui::Label::new(label).truncate()).on_hover_text(label);
            },
        );
        let right_w = ui.available_width().max(120.0);
        ui.allocate_ui_with_layout(
            egui::vec2(right_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(right_w);
                add_value(ui);
            },
        );
    });
    ui.add_space(6.0);
}

/// 不重叠的带提示（ⓘ）参数行：左侧固定宽度可截断标签 + ⓘ，右侧为自适应高度的可折行控件区。
pub(super) fn tune_row(
    ui: &mut egui::Ui,
    label_w: f32,
    label: &str,
    tip: &str,
    add_value: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let lw = label_w.min((ui.available_width() - 140.0).max(90.0));
        ui.allocate_ui_with_layout(
            egui::vec2(lw, 28.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let max_text_w = (lw - 18.0).max(60.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(max_text_w, 28.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(egui::Label::new(label).truncate())
                            .on_hover_text(format!("{}\n{}", label, tip));
                    },
                );
                ui.label(egui::RichText::new("ⓘ").weak().size(11.0))
                    .on_hover_text(tip);
            },
        );
        let right_w = ui.available_width().max(120.0);
        ui.allocate_ui_with_layout(
            egui::vec2(right_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(right_w);
                add_value(ui);
            },
        );
    });
    ui.add_space(6.0);
}

/// 带「原值」说明的参数行：把原值字幕放在右侧控件正下方并自动换行，避免 3 列 Grid 横向碰撞或上下重叠。
pub(super) fn tune_row_origin(
    ui: &mut egui::Ui,
    label_w: f32,
    label: &str,
    tip: &str,
    origin_text: &str,
    add_value: impl FnOnce(&mut egui::Ui),
) {
    tune_row(ui, label_w, label, tip, |ui| {
        add_value(ui);
        ui.add(
            egui::Label::new(egui::RichText::new(origin_text).weak().size(11.0)).wrap(),
        );
    });
}

/// 带悬浮参数说明（ⓘ）的参数标签：鼠标悬停文字或 ⓘ 图标即可查看详细作用。
#[allow(dead_code)]
pub(super) fn param_label(ui: &mut egui::Ui, label: &str, tip: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(label).on_hover_text(tip);
        ui.label(egui::RichText::new("ⓘ").weak().size(11.0))
            .on_hover_text(tip);
    });
}

/// 非空自定义视觉文件路径不存在时显示红色告警（走 4 秒 TTL 缓存，避免每帧 stat 磁盘）。
pub(super) fn mmproj_missing_warn(ui: &mut egui::Ui, path: &str) {
    let p = path.trim();
    if !p.is_empty() && !file_exists_cached(p) {
        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("⚠ 视觉文件不存在（可能已被移动或删除）"))
                    .color(theme::readable_accent(theme::ERR, ui.visuals().dark_mode)),
            )
            .wrap(),
        );
    }
}

/// 非空自定义伴随/分片文件路径不存在时显示红色告警（走 4 秒 TTL 缓存）。
pub(super) fn companion_missing_warn(ui: &mut egui::Ui, path: &str) {
    let p = path.trim();
    if !p.is_empty() && !file_exists_cached(p) {
        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("⚠ 伴随文件不存在（可能已被移动或删除）"))
                    .color(theme::readable_accent(theme::ERR, ui.visuals().dark_mode)),
            )
            .wrap(),
        );
    }
}

/// 缓存脚本内主模型路径（10 秒 TTL），供 llama.cpp 脚本调优页实时估算显存，避免每帧读盘。
pub(super) fn script_model_path_cached(s: &ModelScript) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    type ScriptPathCache = HashMap<std::path::PathBuf, (Instant, Option<String>)>;
    static CACHE: OnceLock<Mutex<ScriptPathCache>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, val)) = g.get(&s.path) {
            if now.duration_since(*at) < Duration::from_secs(10) {
                return val.clone();
            }
        }
    }
    let content = s.read_content();
    let val = script::extract_model_path_in(&content, s.path.parent());
    {
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 128 {
            g.retain(|_, (t, _)| now.duration_since(*t) < Duration::from_secs(60));
        }
        g.insert(s.path.clone(), (now, val.clone()));
    }
    val
}

/// 渲染实时显存预估行（按本机可用显存 / 统一内存预算自动着色）。
pub(super) fn render_vram_estimate_row(
    ui: &mut egui::Ui,
    vram_status: &str,
    w_b: u64,
    kv_b: u64,
    tot_b: u64,
    ctx_tokens: u64,
    kv_tag: &str,
) {
    let tot_gb = tot_b as f64 / (1024.0 * 1024.0 * 1024.0);
    let th = theme::Theme::from_ctx(ui.ctx());
    let total_vram_gb = crate::ui::library::parse_total_vram_gb(vram_status);
    let color = if let Some(vgb) = total_vram_gb {
        let budget = vgb * if cfg!(target_os = "macos") { 0.75 } else { 0.92 };
        if tot_gb <= budget * 0.90 {
            theme::readable_accent(theme::OK, th.dark)
        } else if tot_gb <= budget * 1.25 {
            theme::readable_accent(theme::WARN, th.dark)
        } else {
            theme::readable_accent(theme::ERR, th.dark)
        }
    } else {
        th.text
    };
    let est_txt = if let Some(vgb) = total_vram_gb {
        crate::tf!(
            "约 {} / 本机 {} GB（权重 {} + KV {} · ctx {} · {}）",
            fmt_bytes(tot_b),
            format!("{:.1}", vgb),
            fmt_bytes(w_b),
            fmt_bytes(kv_b),
            ctx_tokens,
            kv_tag
        )
    } else {
        crate::tf!(
            "约 {}（权重 {} + KV {} · ctx {} · {}）",
            fmt_bytes(tot_b),
            fmt_bytes(w_b),
            fmt_bytes(kv_b),
            ctx_tokens,
            kv_tag
        )
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &format!("{}  ", i18n::t("实时显存预估")),
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(11.5),
            color: th.text_weak,
            ..Default::default()
        },
    );
    job.append(
        &est_txt,
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(11.5),
            color,
            ..Default::default()
        },
    );
    ui.add(egui::Label::new(job).wrap());
    ui.add_space(4.0);
}

impl App {
    /// 模型库自定义调参预设栏（按引擎过滤）：支持一键套用、删除、将当前参数另存为命名预设。
    /// 返回 true 表示当前 `self.m_edit` 已被套用并需要落盘。
    pub(crate) fn custom_presets_bar(&mut self, ui: &mut egui::Ui, engine: &str) -> bool {
        let list: Vec<(String, model_store::ModelParams)> = self
            .model_store
            .presets
            .iter()
            .filter(|p| p.engine.eq_ignore_ascii_case(engine))
            .map(|p| (p.name.clone(), p.params.clone()))
            .collect();
        let mut apply_preset: Option<(String, model_store::ModelParams)> = None;
        let mut del_preset: Option<String> = None;
        let mut save_preset_name: Option<String> = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("自定义预设")).weak());
            for (pname, pparams) in &list {
                if ui
                    .small_button(pname)
                    .on_hover_text(i18n::t("点击一键套用该自定义预设（保留当前模型的伴随文件路径）"))
                    .clicked()
                {
                    apply_preset = Some((pname.clone(), pparams.clone()));
                }
                if theme::ghost_icon_button(
                    ui,
                    egui_phosphor::regular::X,
                    i18n::t("删除此预设"),
                )
                .clicked()
                {
                    del_preset = Some(pname.clone());
                }
            }
            ui.menu_button(i18n::t("存为预设"), |ui| {
                ui.set_min_width(200.0);
                ui.label(egui::RichText::new(i18n::t("将当前参数保存为可复用预设")).weak().size(11.0));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.preset_name_buf)
                        .hint_text(i18n::t("输入预设名称，如 35B-128K"))
                        .desired_width(180.0),
                );
                let enter = (r.lost_focus() || r.has_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let trimmed: String = self
                    .preset_name_buf
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                if ui.add_enabled(!trimmed.is_empty(), egui::Button::new(i18n::t("保存预设"))).clicked()
                    || (enter && !trimmed.is_empty())
                {
                    save_preset_name = Some(trimmed);
                    ui.close_menu();
                }
            });
        });
        if let Some(name) = del_preset {
            let prev_presets = self.model_store.presets.clone();
            if self.model_store.remove_preset(engine, &name) {
                if self.save_models() {
                    self.set_msg(crate::tf!("已删除预设：{}", name), false);
                } else {
                    self.model_store.presets = prev_presets;
                }
            }
        }
        if let Some(name) = save_preset_name {
            let prev_presets = self.model_store.presets.clone();
            let mut saved_params = self.m_edit.clone();
            // 剥离模型专属伴随文件路径与独立 API Key，保证预设跨模型安全复用
            saved_params.shard.clear();
            saved_params.ple_gguf.clear();
            saved_params.ngram.clear();
            saved_params.draft.clear();
            saved_params.draft_vocab.clear();
            saved_params.mtp.clear();
            saved_params.api_key.clear();
            self.model_store.upsert_preset(model_store::TunePreset {
                name: name.clone(),
                engine: engine.to_string(),
                params: saved_params,
            });
            if self.save_models() {
                self.preset_name_buf.clear();
                self.set_msg(crate::tf!("已保存自定义预设：{}", name), false);
            } else {
                self.model_store.presets = prev_presets;
            }
        }
        if let Some((name, mut pparams)) = apply_preset {
            if pparams.shard.trim().is_empty() {
                pparams.shard = self.m_edit.shard.clone();
            }
            if pparams.ple_gguf.trim().is_empty() {
                pparams.ple_gguf = self.m_edit.ple_gguf.clone();
            }
            if pparams.ngram.trim().is_empty() {
                pparams.ngram = self.m_edit.ngram.clone();
            }
            if pparams.draft.trim().is_empty() {
                pparams.draft = self.m_edit.draft.clone();
            }
            if pparams.draft_vocab.trim().is_empty() {
                pparams.draft_vocab = self.m_edit.draft_vocab.clone();
            }
            if pparams.mtp.trim().is_empty() {
                pparams.mtp = self.m_edit.mtp.clone();
            }
            if pparams.no_api_key {
                pparams.api_key.clear();
            } else if pparams.api_key.trim().is_empty() {
                pparams.api_key = self.m_edit.api_key.clone();
                pparams.no_api_key = self.m_edit.no_api_key;
            }
            self.m_edit = pparams;
            self.set_msg(crate::tf!("已套用自定义预设：{}", name), false);
            return true;
        }
        false
    }

    /// 模型库条目的调参页：按引擎切换可用参数。
    pub(crate) fn model_tune_tab(&mut self, ui: &mut egui::Ui, m: &model_store::LlamaModel) {
        let eng = script::resolve_engine(m);
        ui.add(
            egui::Label::new(
                egui::RichText::new(crate::tf!("{} · 调参", m.name))
                    .size(17.0)
                    .strong(),
            )
            .wrap(),
        );
        let eng_label = if eng == "strata" { "Strata" } else { "llama.cpp" };
        ui.label(
            egui::RichText::new(crate::tf!("当前引擎：{}", eng_label))
                .weak()
                .size(12.0),
        );
        ui.add_space(10.0);

        if eng == "strata" {
            self.model_tune_strata(ui, m);
        } else {
            self.model_tune_llama(ui, m);
        }
    }
}
