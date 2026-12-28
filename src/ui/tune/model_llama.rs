//! 模型库 llama.cpp 引擎调参页。

use super::{
    companion_missing_warn, mmproj_missing_warn, render_vram_estimate_row, tune_label_width,
    tune_row,
};
use crate::*;

impl App {
    pub(super) fn model_tune_llama(&mut self, ui: &mut egui::Ui, m: &model_store::LlamaModel) {
        egui::ScrollArea::vertical()
            .id_salt("llama_model_tune_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "支持最新版 llama-server 常用参数与加速开关；修改即时自动保存，留空表示交由引擎默认决定，下次启动生效。",
                        ))
                        .weak()
                        .size(12.0),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);

                // 复用 self.m_edit 作为跨帧缓冲：文本输入只在失焦/回车/点保存时落盘，并与「详情」页天然同步。
                let mkey = format!("m:{}", m.name);
                if self.edit_key.as_deref() != Some(mkey.as_str()) {
                    self.edit_key = Some(mkey);
                    self.edit_path = m.path.clone();
                    self.edit_mmproj = m.mmproj.clone();
                    let norm_port = script::normalize_port_token(&m.port);
                    self.edit_port = if norm_port.is_empty() {
                        script::model_default_port(m).to_string()
                    } else {
                        norm_port
                    };
                    self.edit_note = m.note.clone();
                    self.edit_tags = m.tags.join(", ");
                    self.m_edit = m.params.clone();
                }
                let mut dirty = false;
                let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                let tuning = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst);
                let mut_busy = self.engine_action_busy()
                    || self.engine_job.running
                    || tuning
                    || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_running;

                ui.add_enabled_ui(!mut_busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("场景预设")).weak());
                        if ui
                            .small_button(i18n::t("超长上下文省显存"))
                            .on_hover_text(i18n::t("q4_0 KV + FlashAttn + 显存自适应 + 上下文滚动 + 单并发"))
                            .clicked()
                        {
                            script::LlamaScenePreset::LongCtx.apply_to_model_params(&mut self.m_edit);
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("代码 / 思考优先"))
                            .on_hover_text(i18n::t("q8_0 KV + FlashAttn + 开启思考(deepseek) + Jinja + 缓存复用 256"))
                            .clicked()
                        {
                            script::LlamaScenePreset::CodeThink.apply_to_model_params(&mut self.m_edit);
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("Qwen4 / 3.5 推荐"))
                            .on_hover_text(i18n::t("-ngl 99 + draft-mtp(3) + 64k 上下文 + q8_0 KV + FlashAttn + Jinja + deepseek + 缓存复用 256 + 单并发"))
                            .clicked()
                        {
                            script::LlamaScenePreset::Qwen4Rec.apply_to_model_params(&mut self.m_edit);
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("多并发服务"))
                            .on_hover_text(i18n::t("q8_0 KV + FlashAttn + 统一共享 KV + 4 并发 + 8G Prompt 缓存"))
                            .clicked()
                        {
                            script::LlamaScenePreset::MultiSlot.apply_to_model_params(&mut self.m_edit);
                            dirty = true;
                        }
                        let (_, total_vram) =
                            crate::ui::panels::telemetry_chart::parse_vram_pair(&self.status.vram);
                        if total_vram > 0.0
                            && theme::small_soft_accent_button(
                                ui,
                                egui_phosphor::regular::SPARKLE,
                                &crate::tf!("按本机 {}G 显存配参", format!("{:.0}", total_vram)),
                            )
                            .on_hover_text(i18n::t("根据本机显存与模型权重大小，一键填入最优安全的 ctx / KV / ngl / MoE 卸载参数"))
                            .clicked()
                        {
                            let meta = gguf_meta_cached(ui.ctx(), &m.path);
                            let eff_sz = model_file_status_cached(ui.ctx(), &m.path)
                                .map(|(_, sz)| sz)
                                .filter(|&sz| sz > 0)
                                .unwrap_or(m.file_size);
                            let resolved = resolved_model_shards_cached(
                                ui.ctx(),
                                &m.path,
                                &m.shard_overrides,
                                &self.m_edit.shard,
                            );
                            let (gpu_weight, _) = estimate_gpu_weight_bytes_with_resolved(
                                m,
                                &self.m_edit,
                                eff_sz,
                                resolved.as_ref(),
                                |p| file_size_async_cached(ui.ctx(), p),
                            );
                            let has_gpu_vision = !self.edit_mmproj.trim().is_empty()
                                && !self.m_edit.vision.trim().eq_ignore_ascii_case("off")
                                && !self.m_edit.vision.trim().eq_ignore_ascii_case("cpu");
                            let (rec, desc) = recommend_optimal_params(
                                &self.m_edit,
                                gpu_weight,
                                has_gpu_vision,
                                meta.as_ref(),
                                f64::from(total_vram),
                                false,
                            );
                            self.m_edit = rec;
                            dirty = true;
                            self.set_msg(crate::tf!("已按本机显存推荐配参：{}", desc), false);
                        }
                    });
                    if self.custom_presets_bar(ui, "llama") {
                        dirty = true;
                    }
                });
                ui.add_space(4.0);

                if let Some(meta) = gguf_meta_cached(ui.ctx(), &m.path) {
                    let eff_sz = model_file_status_cached(ui.ctx(), &m.path)
                        .map(|(_, sz)| sz)
                        .filter(|&sz| sz > 0)
                        .unwrap_or(m.file_size);
                    let kv_per_tok = meta.kv_bytes_per_token();
                    if eff_sz > 0 && kv_per_tok > 0 {
                        let ctx_tokens = script::ctx_label_tokens(&self.m_edit.ctx)
                            .and_then(|s| s.parse::<u64>().ok())
                            .filter(|&v| v > 0)
                            .unwrap_or(if meta.context_length > 0 {
                                meta.context_length
                            } else {
                                8192
                            });
                        let parallel = self
                            .m_edit
                            .parallel
                            .trim()
                            .parse::<u64>()
                            .unwrap_or(1)
                            .max(1);
                        let kv_unified = self.m_edit.kv_unified.trim().eq_ignore_ascii_case("on");
                        let mtp_extra = if self.m_edit.spec_type.trim().eq_ignore_ascii_case("draft-mtp") {
                            520 * 1024 * 1024
                        } else {
                            0
                        };
                        let vis_gpu = !self.m_edit.vision.trim().eq_ignore_ascii_case("off")
                            && !self.m_edit.vision.trim().eq_ignore_ascii_case("cpu");
                        let mmproj_sz = if vis_gpu {
                            file_size_async_cached(ui.ctx(), &self.edit_mmproj)
                        } else {
                            0
                        };
                        let resolved = resolved_model_shards_cached(
                            ui.ctx(),
                            &m.path,
                            &m.shard_overrides,
                            &self.m_edit.shard,
                        );
                        let (gpu_w, ram_tbl) = estimate_gpu_weight_bytes_with_resolved(
                            m,
                            &self.m_edit,
                            eff_sz,
                            resolved.as_ref(),
                            |p| file_size_async_cached(ui.ctx(), p),
                        );
                        let cpu_only = self.m_edit.ngl.trim() == "0";
                        let gpu_w = apply_ngl_gpu_weight(gpu_w, &self.m_edit.ngl, meta.block_count);
                        let gpu_w = apply_moe_cpu_offload_weight(
                            gpu_w,
                            &self.m_edit.n_cpu_moe,
                            meta.block_count,
                        );
                        let comp_sz = if cpu_only {
                            mmproj_sz
                        } else {
                            mmproj_sz.saturating_add(mtp_extra)
                        };
                        let (w_b, kv_b, tot_b) = script::estimate_vram_usage(
                            gpu_w.saturating_add(comp_sz),
                            if cpu_only || self.m_edit.no_kv_offload { 0 } else { kv_per_tok },
                            ctx_tokens,
                            &self.m_edit.kv,
                            parallel,
                            kv_unified,
                        );
                        let kv_tag = if self.m_edit.kv.trim().is_empty() {
                            "f16"
                        } else {
                            self.m_edit.kv.trim()
                        };
                        render_vram_estimate_row(ui, &self.status.vram, w_b, kv_b, tot_b, ctx_tokens, kv_tag);
                        if ram_tbl > 0 {
                            ui.label(
                                egui::RichText::new(crate::tf!(
                                    "含内存态 PLE/N-gram 表 {}（不占显存）",
                                    fmt_bytes(ram_tbl)
                                ))
                                .weak()
                                .size(11.0),
                            );
                        }
                    }
                }

                let mut pick_model_shard = false;
                let mut pick_model_mmproj = false;
                let mut pick_model_cache_disk = false;
                let lw = tune_label_width(ui);
                ui.add_enabled_ui(!mut_busy, |ui| {
                        tune_row(
                            ui,
                            lw,
                            i18n::t("视觉文件 (--mmproj)"),
                            i18n::t("指定多模态视觉投影文件（mmproj-*.gguf）路径，可位于任意目录，无需放在模型同目录下"),
                            |ui| {
                                ui.horizontal(|ui| {
                                    let btns_w = if self.edit_mmproj.trim().is_empty() { 92.0 } else { 154.0 };
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.edit_mmproj)
                                            .desired_width((ui.available_width() - btns_w).clamp(110.0, 380.0))
                                            .hint_text(i18n::t("可选，支持浏览任意目录下的 mmproj-*.gguf")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    if ui
                                        .add_enabled_ui(!picking && !mut_busy, |ui| {
                                            theme::small_icon_button(
                                                ui,
                                                egui_phosphor::regular::FOLDER_OPEN,
                                                i18n::t("浏览…"),
                                                false,
                                            )
                                        })
                                        .inner
                                        .on_disabled_hover_text(i18n::t("文件选择器已打开或正在执行引擎/调优任务"))
                                        .clicked()
                                    {
                                        pick_model_mmproj = true;
                                    }
                                    if !self.edit_mmproj.trim().is_empty()
                                        && ui
                                            .add_enabled_ui(!mut_busy, |ui| {
                                                theme::small_icon_button(
                                                    ui,
                                                    egui_phosphor::regular::X,
                                                    i18n::t("清除"),
                                                    false,
                                                )
                                            })
                                            .inner
                                            .on_disabled_hover_text(i18n::t("正在执行引擎、调优或压测任务，请稍候"))
                                            .clicked()
                                    {
                                        self.edit_mmproj.clear();
                                        dirty = true;
                                    }
                                });
                                mmproj_missing_warn(ui, &self.edit_mmproj);
                            },
                        );

                        if !self.edit_mmproj.trim().is_empty() {
                            tune_row(
                                ui,
                                lw,
                                i18n::t("视觉加载模式"),
                                i18n::t("GPU 默认将视觉编码器放显存；CPU (--no-mmproj-offload) 省约 0.9GB 显存；关闭则不加载 --mmproj 以保留 --cache-reuse"),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (v, l) in [
                                            ("", i18n::t("GPU (默认)")),
                                            ("cpu", i18n::t("CPU (--no-mmproj-offload)")),
                                            ("off", i18n::t("关闭 (不加载)")),
                                        ] {
                                            let active = if v.is_empty() {
                                                !self.m_edit.vision.trim().eq_ignore_ascii_case("cpu")
                                                    && !self.m_edit.vision.trim().eq_ignore_ascii_case("off")
                                            } else {
                                                self.m_edit.vision.trim().eq_ignore_ascii_case(v)
                                            };
                                            if theme::pill(ui, l, active).clicked() {
                                                self.m_edit.vision = v.to_string();
                                                dirty = true;
                                            }
                                        }
                                    });
                                },
                            );
                        }

                        tune_row(
                            ui,
                            lw,
                            i18n::t("伴随分片 / N-gram (--shard)"),
                            i18n::t("Qwen4 等模型的附加分片或 N-gram GGUF 文件路径（如 ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf），可保留原名不必改名成 00002"),
                            |ui| {
                                ui.horizontal(|ui| {
                                    let btns_w = if self.m_edit.shard.trim().is_empty() { 92.0 } else { 154.0 };
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.shard)
                                            .desired_width((ui.available_width() - btns_w).clamp(110.0, 380.0))
                                            .hint_text(i18n::t("可选，如 ngram/*-ngram-*.gguf")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    if ui
                                        .add_enabled_ui(!picking && !mut_busy, |ui| {
                                            theme::small_icon_button(
                                                ui,
                                                egui_phosphor::regular::FOLDER_OPEN,
                                                i18n::t("浏览…"),
                                                false,
                                            )
                                        })
                                        .inner
                                        .on_disabled_hover_text(i18n::t("文件选择器已打开或正在执行引擎/调优任务"))
                                        .clicked()
                                    {
                                        pick_model_shard = true;
                                    }
                                    if !self.m_edit.shard.trim().is_empty()
                                        && ui
                                            .add_enabled_ui(!mut_busy, |ui| {
                                                theme::small_icon_button(
                                                    ui,
                                                    egui_phosphor::regular::X,
                                                    i18n::t("清除"),
                                                    false,
                                                )
                                            })
                                            .inner
                                            .on_disabled_hover_text(i18n::t("正在执行引擎、调优或压测任务，请稍候"))
                                            .clicked()
                                    {
                                        self.m_edit.shard.clear();
                                        dirty = true;
                                    }
                                });
                                companion_missing_warn(ui, &self.m_edit.shard);
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("上下文 ctx"),
                            i18n::t("单次对话最大上下文长度（token 数），支持直接填数字或 64k/128k"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (lbl, toks) in [
                                        ("8k", "8192"),
                                        ("16k", "16384"),
                                        ("32k", "32768"),
                                        ("64k", "65536"),
                                        ("128k", "131072"),
                                        ("256k", "262144"),
                                    ] {
                                        let sel = self.m_edit.ctx.trim().eq_ignore_ascii_case(lbl)
                                            || self.m_edit.ctx.trim() == toks;
                                        if theme::pill(ui, lbl, sel).clicked() {
                                            self.m_edit.ctx = toks.to_string();
                                            dirty = true;
                                        }
                                    }
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.ctx)
                                            .desired_width(90.0)
                                            .hint_text("32768"),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let ctx_s = self.m_edit.ctx.trim();
                                    if !ctx_s.is_empty()
                                        && script::ctx_label_tokens(ctx_s).is_none()
                                        && !ctx_s.parse::<u64>().is_ok_and(|n| n > 0)
                                    {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("需为正整数或如 128k"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("GPU 层数 ngl"),
                            i18n::t("卸载到 GPU 显存的模型层数；99 表示全放 GPU，0 表示纯 CPU"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [("99", "99"), ("0", "0")] {
                                        if theme::pill(ui, l, self.m_edit.ngl.trim() == v).clicked() {
                                            self.m_edit.ngl = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.ngl)
                                            .desired_width(80.0)
                                            .hint_text("99"),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let ngl_s = self.m_edit.ngl.trim();
                                    if !ngl_s.is_empty() && ngl_s.parse::<u32>().is_err() {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("需为非负整数"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("线程 threads"),
                            i18n::t("CPU 推理线程数，建议设为 CPU 物理核心数"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.threads)
                                            .desired_width(90.0)
                                            .hint_text(i18n::t("留空=自动")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let th_s = self.m_edit.threads.trim();
                                    if !th_s.is_empty() && !th_s.parse::<u32>().is_ok_and(|n| n > 0) {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("需为正整数"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("批大小 batch"),
                            i18n::t("逻辑批处理大小，影响长提示词预填吞吐，常用 2048"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for v in ["512", "1024", "2048"] {
                                        if theme::pill(ui, v, self.m_edit.batch.trim() == v).clicked() {
                                            self.m_edit.batch = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.batch)
                                            .desired_width(80.0)
                                            .hint_text("2048"),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let b_s = self.m_edit.batch.trim();
                                    if !b_s.is_empty() && !b_s.parse::<u32>().is_ok_and(|n| n > 0) {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("需为正整数"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("并行槽 parallel"),
                            i18n::t("同时处理的并发请求槽位数，单人使用建议 1"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for v in ["1", "2", "4"] {
                                        if theme::pill(ui, v, self.m_edit.parallel.trim() == v).clicked() {
                                            self.m_edit.parallel = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.parallel)
                                            .desired_width(70.0)
                                            .hint_text("1"),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let p_s = self.m_edit.parallel.trim();
                                    if !p_s.is_empty() && !p_s.parse::<u32>().is_ok_and(|n| n > 0) {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("需为正整数"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("FlashAttn fa"),
                            i18n::t("Flash Attention 加速：显著降低长上下文显存占用并提升速度，建议开启或 auto"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("auto", "auto"),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.fa.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.fa = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("KV 量化 (-ctk/-ctv)"),
                            i18n::t("KV Cache 量化精度：q8_0 / f8_e4m3 省一半 KV 显存，q4_0 更省显存，f16/bf16 精度最高"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("f16", "f16"),
                                        ("bf16", "bf16"),
                                        ("f8_e4m3", "f8_e4m3"),
                                        ("q8_0", "q8_0"),
                                        ("q5_0", "q5_0"),
                                        ("q4_0", "q4_0"),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.kv.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.kv = v.to_string();
                                            let fa_t = self.m_edit.fa.trim();
                                            if !v.is_empty()
                                                && !matches!(v, "f16" | "bf16" | "f32")
                                                && (fa_t.is_empty()
                                                    || fa_t.eq_ignore_ascii_case("off")
                                                    || fa_t == "0"
                                                    || fa_t.eq_ignore_ascii_case("false"))
                                            {
                                                self.m_edit.fa = "on".to_string();
                                            }
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("统一共享 KV (--kv-unified)"),
                            i18n::t("多个并发槽位共享同一块 KV 缓存池，提升显存利用率"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.kv_unified.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.kv_unified = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("物理批大小 (-ub)"),
                            i18n::t("单次前向计算的物理微批大小（如 512/1024），适当调大可加快预填"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.ubatch)
                                            .desired_width(110.0)
                                            .hint_text(i18n::t("如 512 / 1024")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let ub_s = self.m_edit.ubatch.trim();
                                    if !ub_s.is_empty() && !ub_s.parse::<u32>().is_ok_and(|n| n > 0) {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("需为正整数"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("MoE CPU 卸载 (--n-cpu-moe)"),
                            i18n::t("将大 MoE 模型前 N 层专家权重放内存由 CPU 计算，显著省显存"),
                            |ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.n_cpu_moe)
                                        .desired_width(90.0)
                                        .hint_text(i18n::t("留空=不卸载")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                let moe_s = self.m_edit.n_cpu_moe.trim();
                                if !moe_s.is_empty() && moe_s.parse::<u32>().is_err() {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为非负整数"),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t("大 MoE 模型显存不足时填卸载层数"))
                                            .weak()
                                            .size(11.0),
                                    )
                                    .wrap(),
                                );
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("显存自适应 (--fit)"),
                            i18n::t("启动时自动测量可用显存，动态调整 GPU 层数与上下文长度防止 OOM"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.fit.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.fit = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("自适应余量 / 最小上下文"),
                            i18n::t("--fit 模式每卡预留的显存余量（MiB）与允许缩减到的最小上下文"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let r1 = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.fit_target)
                                            .desired_width(90.0)
                                            .hint_text("1024 MiB"),
                                    );
                                    if r1.lost_focus() || (r1.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    ui.label(egui::RichText::new("--fit-ctx").weak().size(11.0));
                                    let r2 = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.fit_ctx)
                                            .desired_width(90.0)
                                            .hint_text("4096"),
                                    );
                                    if r2.lost_focus() || (r2.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let ft_s = self.m_edit.fit_target.trim();
                                    let ft_bad = !ft_s.is_empty()
                                        && !ft_s.split(',').all(|part| part.trim().parse::<u64>().is_ok());
                                    let fc_s = self.m_edit.fit_ctx.trim();
                                    let fc_bad = !fc_s.is_empty() && !fc_s.parse::<u64>().is_ok_and(|n| n > 0);
                                    if ft_bad || fc_bad {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("余量需为非负整数，最小 ctx 需为正整数"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("思考开关 (--reasoning)"),
                            i18n::t("控制支持深度思考的模型（如 DeepSeek-R1 / Qwen3）是否输出思考过程"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("auto", "auto"),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.reasoning.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.reasoning = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("思考格式 (--reasoning-format)"),
                            i18n::t("指定思考内容在 OpenAI API 中的返回字段格式（如 deepseek 拆分为 reasoning_content）"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("auto", "auto"),
                                        ("deepseek", "deepseek"),
                                        ("deepseek-legacy", "legacy"),
                                        ("none", "none"),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.reasoning_format.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.reasoning_format = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("思考预算 (--reasoning-budget)"),
                            i18n::t("深度思考 token 上限：-1 不限，0 立即停止思考，正数为上限"),
                            |ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.reasoning_budget)
                                        .desired_width(90.0)
                                        .hint_text("-1"),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                let rb = self.m_edit.reasoning_budget.trim();
                                if !rb.is_empty() && !rb.parse::<i64>().is_ok_and(|n| n >= -1) {
                                    let err_col = if ui.visuals().dark_mode {
                                        egui::Color32::from_rgb(248, 113, 113)
                                    } else {
                                        egui::Color32::from_rgb(190, 38, 38)
                                    };
                                    ui.label(
                                        egui::RichText::new(i18n::t("需为 -1、0 或正整数"))
                                            .size(11.0)
                                            .color(err_col),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t("-1=不限，0=立即停止思考，正数=token 上限"))
                                            .weak()
                                            .size(11.0),
                                    )
                                    .wrap(),
                                );
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("思考强度 (--reasoning-effort)"),
                            i18n::t("控制推理深度档位（minimal → max），越高思考越充分但耗时更长"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("minimal", "minimal"),
                                        ("low", "low"),
                                        ("medium", "medium"),
                                        ("high", "high"),
                                        ("xhigh", "xhigh"),
                                        ("max", "max"),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.reasoning_effort.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.reasoning_effort = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("投机解码 (--spec-type)"),
                            i18n::t("Qwen4 内置 MTP 投机解码选 draft-mtp（约占 0.49 GB 显存），也支持 ngram-simple / ngram-map-k / ngram-mod"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("draft-mtp", "draft-mtp"),
                                        ("draft-dflash", "draft-dflash"),
                                        ("draft-dflash2", "draft-dflash2"),
                                        ("draft-eagle3", "draft-eagle3"),
                                        ("ngram-simple", "ngram-simple"),
                                        ("ngram-map-k", "ngram-map-k"),
                                        ("ngram-mod", "ngram-mod"),
                                        ("none", "none"),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.spec_type.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.spec_type = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("投机步数 (--spec-draft-n-max)"),
                            i18n::t("投机解码单步最多预测的草稿 token 数（Qwen4 draft-mtp 推荐 3）"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("3", "3"),
                                        ("4", "4"),
                                        ("8", "8"),
                                        ("16", "16"),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.spec_draft_n_max.trim() == v).clicked() {
                                            self.m_edit.spec_draft_n_max = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.spec_draft_n_max)
                                            .desired_width(70.0)
                                            .hint_text("3"),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let sn = self.m_edit.spec_draft_n_max.trim();
                                    if !sn.is_empty() && !sn.parse::<u32>().is_ok_and(|n| n > 0) {
                                        let err_col = if ui.visuals().dark_mode {
                                            egui::Color32::from_rgb(248, 113, 113)
                                        } else {
                                            egui::Color32::from_rgb(190, 38, 38)
                                        };
                                        ui.label(
                                            egui::RichText::new(i18n::t("需为正整数"))
                                                .size(11.0)
                                                .color(err_col),
                                        );
                                    }
                                });
                            },
                        );
                if pick_model_mmproj {
                    let model_name = m.name.clone();
                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForModel {
                        model_name,
                        path: pick_mmproj_file(),
                    });
                }
                if pick_model_shard {
                    let model_name = m.name.clone();
                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedShardForModel {
                        model_name,
                        path: pick_mmproj_file(),
                    });
                }

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .checkbox(&mut self.m_edit.jinja, "--jinja")
                        .on_hover_text(i18n::t("启用 GGUF 内置 Jinja 聊天模板（工具调用与深度思考模型建议开启）"))
                        .changed()
                    {
                        dirty = true;
                    }
                });
                ui.add_space(4.0);
                let has_adv_llama = !self.m_edit.cache_ram.trim().is_empty()
                    || !self.m_edit.cache_reuse.trim().is_empty()
                    || !self.m_edit.cache_disk.trim().is_empty()
                    || !self.m_edit.cache_disk_max_size.trim().is_empty()
                    || !self.m_edit.cache_disk_min_tokens.trim().is_empty()
                    || !self.m_edit.context_shift.trim().is_empty()
                    || !self.m_edit.kv_unified_preempt.trim().is_empty()
                    || !self.m_edit.cache_idle_slots.trim().is_empty()
                    || !self.m_edit.split_mode.trim().is_empty()
                    || !self.m_edit.main_gpu.trim().is_empty()
                    || !self.m_edit.api_key.trim().is_empty()
                    || self.m_edit.no_mmap
                    || self.m_edit.mlock
                    || self.m_edit.no_warmup
                    || self.m_edit.moe_cache_fit
                    || self.m_edit.no_chat_input_special
                    || self.m_edit.no_kv_offload
                    || self.m_edit.direct_io;
                egui::CollapsingHeader::new(i18n::t("高级缓存 / 多卡与内存开关"))
                    .id_salt(format!("llama_model_adv_{}", m.name))
                    .default_open(has_adv_llama)
                    .show(ui, |ui| {
                        let adv_lw = tune_label_width(ui);
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(i18n::t("缓存与 KV 调度")).weak().size(11.0));
                        ui.add_space(2.0);
                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("Prompt 缓存 (--cache-ram)"),
                            i18n::t("内存中缓存历史 Prompt KV 的上限（MiB）；0 关闭，-1 不限"),
                            |ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.cache_ram)
                                        .desired_width(90.0)
                                        .hint_text("8192"),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                let cr_s = self.m_edit.cache_ram.trim();
                                if !cr_s.is_empty() && !cr_s.parse::<i64>().is_ok_and(|n| n >= -1) {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为 -1、0 或正整数"),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t("MiB；0=关闭，-1=不限"))
                                            .weak()
                                            .size(11.0),
                                    )
                                    .wrap(),
                                );
                            },
                        );

                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("缓存位移复用 (--cache-reuse)"),
                            i18n::t("切换系统提示词或截断历史时按最小块复用已有 KV 缓存"),
                            |ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.cache_reuse)
                                        .desired_width(90.0)
                                        .hint_text(i18n::t("如 256")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                let cru_s = self.m_edit.cache_reuse.trim();
                                if !cru_s.is_empty() && cru_s.parse::<u32>().is_err() {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为非负整数"),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t("切换系统提示词时按最小块复用 KV"))
                                            .weak()
                                            .size(11.0),
                                    )
                                    .wrap(),
                                );
                            },
                        );

                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("磁盘缓存 (--cache-disk)"),
                            i18n::t("实验性：内存 Prompt 缓存溢出的历史状态持久化到该已存在目录，重启后可复用（需开启 --cache-ram）"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let btns_w = if self.m_edit.cache_disk.trim().is_empty() { 92.0 } else { 154.0 };
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.cache_disk)
                                            .desired_width((ui.available_width() - btns_w).clamp(110.0, 280.0))
                                            .hint_text(i18n::t("已存在的目录路径")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    if ui
                                        .add_enabled_ui(!picking && !mut_busy, |ui| {
                                            theme::small_icon_button(
                                                ui,
                                                egui_phosphor::regular::FOLDER_OPEN,
                                                i18n::t("浏览…"),
                                                false,
                                            )
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        pick_model_cache_disk = true;
                                    }
                                    if !self.m_edit.cache_disk.trim().is_empty()
                                        && ui
                                            .add_enabled_ui(!mut_busy, |ui| {
                                                theme::small_icon_button(
                                                    ui,
                                                    egui_phosphor::regular::X,
                                                    i18n::t("清除"),
                                                    false,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                    {
                                        self.m_edit.cache_disk.clear();
                                        dirty = true;
                                    }
                                    let cd = self.m_edit.cache_disk.trim();
                                    if !cd.is_empty() && !ui::library::dir_exists_cached(ui.ctx(), cd) {
                                        let dark = theme::Theme::from_ctx(ui.ctx()).dark;
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, dark),
                                            i18n::t("⚠ 目录不存在"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("磁盘缓存上限 / 阈值"),
                            i18n::t("--cache-disk-max-size：磁盘缓存最大 MiB（-1 不限）；--cache-disk-min-tokens：最小写入/读取 token 数"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new(i18n::t("上限")).weak().size(11.0));
                                    let r1 = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.cache_disk_max_size)
                                            .desired_width(82.0)
                                            .hint_text(i18n::t("MiB/-1")),
                                    );
                                    if r1.lost_focus() || (r1.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    ui.add_space(6.0);
                                    ui.label(egui::RichText::new(i18n::t("最小")).weak().size(11.0));
                                    let r2 = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.cache_disk_min_tokens)
                                            .desired_width(82.0)
                                            .hint_text("1024"),
                                    );
                                    if r2.lost_focus() || (r2.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    ui.label(egui::RichText::new("tok").weak().size(11.0));
                                    let cd_max_bad = {
                                        let s = self.m_edit.cache_disk_max_size.trim();
                                        !s.is_empty() && !matches!(s.parse::<i64>(), Ok(n) if n > 0 || n == -1)
                                    };
                                    let cd_min_bad = {
                                        let s = self.m_edit.cache_disk_min_tokens.trim();
                                        !s.is_empty() && !matches!(s.parse::<i64>(), Ok(n) if n >= 0)
                                    };
                                    if cd_max_bad || cd_min_bad {
                                        let dark = theme::Theme::from_ctx(ui.ctx()).dark;
                                        let msg = if cd_max_bad {
                                            i18n::t("⚠ 上限需为正整数或 -1")
                                        } else {
                                            i18n::t("⚠ 最小 token 需为非负整数")
                                        };
                                        ui.colored_label(theme::readable_accent(theme::ERR, dark), msg);
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("KV 抢占 (--kv-unified-preempt)"),
                            i18n::t("统一 KV 池满时暂停最新请求并稍后重算，避免直接报错（llama.cpp b13559+，需开启统一 KV）"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.kv_unified_preempt.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.kv_unified_preempt = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("空闲槽缓存 (--cache-idle-slots)"),
                            i18n::t("新任务到来时将空闲槽保存到 Prompt 缓存（统一 KV 时清空）（需开启 --cache-ram）"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.cache_idle_slots.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.cache_idle_slots = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("上下文滚动 (--context-shift)"),
                            i18n::t("对话超过上下文上限时自动滑动窗口丢弃最早内容，避免报错中断"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.context_shift.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.context_shift = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        ui.separator();
                        ui.label(egui::RichText::new(i18n::t("多卡与鉴权")).weak().size(11.0));
                        ui.add_space(2.0);
                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("多卡切分 (--split-mode)"),
                            i18n::t("多卡策略：layer 按层切分（推荐）、row 张量并行、none 仅主卡"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("none", "none"),
                                        ("layer", "layer"),
                                        ("row", "row"),
                                        ("tensor", "tensor"),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.split_mode.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.split_mode = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            adv_lw,
                            i18n::t("主卡 (--main-gpu)"),
                            i18n::t("指定主显卡序号（从 0 开始）"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.main_gpu)
                                            .desired_width(90.0)
                                            .hint_text("0"),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    let mg_s = self.m_edit.main_gpu.trim();
                                    if !mg_s.is_empty() && mg_s.parse::<u32>().is_err() {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("需为非负整数"),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            adv_lw,
                            "API Key (--api-key)",
                            i18n::t("为 OpenAI 兼容接口设置 Bearer 访问密钥，留空不鉴权"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.api_key)
                                            .password(true)
                                            .desired_width(220.0_f32.min((ui.available_width() - 8.0).max(80.0)))
                                            .hint_text(i18n::t("留空=不鉴权")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    if !self.m_edit.no_api_key
                                        && !self.m_edit.api_key.trim().is_empty()
                                        && !script::valid_api_key(&self.m_edit.api_key)
                                    {
                                        ui.colored_label(
                                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                            i18n::t("API Key 不能包含空格、引号或特殊符号"),
                                        );
                                    }
                                });
                            },
                        );
                        ui.separator();
                        ui.label(egui::RichText::new(i18n::t("内存与实验开关")).weak().size(11.0));
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .checkbox(&mut self.m_edit.no_mmap, "--load-mode none")
                                .on_hover_text(i18n::t("禁用内存映射（llama.cpp b13559+ 替代原 --no-mmap）；机械硬盘或部分系统下可减少加载卡顿"))
                                .changed()
                            {
                                dirty = true;
                            }
                            if ui
                                .checkbox(&mut self.m_edit.mlock, "mlock (--load-mode)")
                                .on_hover_text(i18n::t("将模型权重锁定在物理内存防换出（llama.cpp b13559+ 自动写出 --load-mode mmap+mlock 或 mlock）"))
                                .changed()
                            {
                                dirty = true;
                            }
                            if ui
                                .checkbox(&mut self.m_edit.no_warmup, "--no-warmup")
                                .on_hover_text(i18n::t("跳过启动时的空跑预热，加快冷启动速度"))
                                .changed()
                            {
                                dirty = true;
                            }
                            if ui
                                .checkbox(&mut self.m_edit.moe_cache_fit, "--moe-cache-fit")
                                .on_hover_text(i18n::t("llama.cpp b13559+：按空闲内存和 CPU 自动选择 MoE 缓存参数（--load-mode / threads / batch 等）"))
                                .changed()
                            {
                                dirty = true;
                            }
                            if ui
                                .checkbox(&mut self.m_edit.no_chat_input_special, "--no-chat-input-special")
                                .on_hover_text(i18n::t("实验性：在 chat completions 用户消息中不解析特殊 token（非安全边界，勿依赖防注入）"))
                                .changed()
                            {
                                dirty = true;
                            }
                            if ui
                                .checkbox(&mut self.m_edit.no_kv_offload, "--no-kv-offload")
                                .on_hover_text(i18n::t("禁止将 KV 缓存卸载到 GPU（-nkvo），留在系统内存以节省显存"))
                                .changed()
                            {
                                dirty = true;
                            }
                            if ui
                                .checkbox(&mut self.m_edit.direct_io, "--direct-io")
                                .on_hover_text(i18n::t("使用 Direct I/O 绕过系统页缓存加载超大 GGUF，减少双份内存占用"))
                                .changed()
                            {
                                dirty = true;
                            }
                        });
                    });
                });
                if pick_model_cache_disk {
                    let model_name = m.name.clone();
                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedCacheDiskForModel {
                        model_name,
                        dir: pick_directory(),
                    });
                }

                ui.add_space(10.0);
                let llama_dir = llama_dir_resolved_cached(&self.config.llama_path);
                let (mrunning, mloading, _) = self.model_state(m);
                let mactive = mrunning || mloading;
                ui.horizontal_wrapped(|ui| {
                    let tune_btn = ui
                        .add_enabled_ui(!mactive && !mut_busy, |ui| {
                            theme::soft_accent_button_sized(
                                ui,
                                egui_phosphor::regular::SPARKLE,
                                i18n::t("重新自动调优"),
                                egui::vec2(130.0, 28.0),
                            )
                        })
                        .inner;
                    let tune_btn = if mactive {
                        tune_btn.on_disabled_hover_text(i18n::t("请先停止当前模型再进行自动调优"))
                    } else if mut_busy {
                        tune_btn.on_disabled_hover_text(i18n::t("正在执行其他引擎、调优或压测任务，请稍候"))
                    } else {
                        tune_btn
                    };
                    if tune_btn.clicked()
                    {
                        if llama_dir.is_empty() {
                            self.set_msg(i18n::t("请先在设置里指定 llama.cpp 目录"), true);
                        } else if self.spawn_auto_tune(
                            ui.ctx(),
                            llama_dir.clone(),
                            m.path.clone(),
                            m.name.clone(),
                        ) {
                            self.set_msg(
                                crate::tf!("正在重新调优 {}（约 1~3 分钟）…", m.name),
                                false,
                            );
                        }
                    }
                    if tuning {
                        ui.spinner();
                    }
                });
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t("修改即时自动保存，下次启动生效"))
                            .weak()
                            .size(11.5),
                    )
                    .wrap(),
                );

                let mut candidate = self.m_edit.clone();
                candidate.ctx = candidate.ctx.trim().to_string();
                candidate.ngl = candidate.ngl.trim().to_string();
                candidate.threads = candidate.threads.trim().to_string();
                candidate.batch = candidate.batch.trim().to_string();
                candidate.ubatch = candidate.ubatch.trim().to_string();
                candidate.parallel = candidate.parallel.trim().to_string();
                candidate.n_cpu_moe = candidate.n_cpu_moe.trim().to_string();
                candidate.fit_target = candidate.fit_target.trim().to_string();
                candidate.fit_ctx = candidate.fit_ctx.trim().to_string();
                candidate.cache_ram = candidate.cache_ram.trim().to_string();
                candidate.cache_reuse = candidate.cache_reuse.trim().to_string();
                candidate.cache_disk = candidate.cache_disk.trim().to_string();
                candidate.cache_disk_max_size = candidate.cache_disk_max_size.trim().to_string();
                candidate.cache_disk_min_tokens = candidate.cache_disk_min_tokens.trim().to_string();
                candidate.reasoning_budget = candidate.reasoning_budget.trim().to_string();
                candidate.spec_draft_n_max = candidate.spec_draft_n_max.trim().to_string();
                candidate.main_gpu = candidate.main_gpu.trim().to_string();
                candidate.api_key = candidate.api_key.trim().to_string();
                candidate.shard = candidate.shard.trim().to_string();
                let nmmproj = self.edit_mmproj.trim().to_string();
                if !mut_busy && (candidate != m.params || nmmproj != m.mmproj) {
                    let ctx_ok = candidate.ctx.is_empty()
                        || script::ctx_label_tokens(&candidate.ctx).is_some()
                        || candidate.ctx.parse::<u64>().is_ok_and(|n| n > 0);
                    let ngl_ok = candidate.ngl.is_empty() || candidate.ngl.parse::<u32>().is_ok();
                    let threads_ok = candidate.threads.is_empty()
                        || candidate.threads.parse::<u32>().is_ok_and(|n| n > 0);
                    let batch_ok = candidate.batch.is_empty()
                        || candidate.batch.parse::<u32>().is_ok_and(|n| n > 0);
                    let ubatch_ok = candidate.ubatch.is_empty()
                        || candidate.ubatch.parse::<u32>().is_ok_and(|n| n > 0);
                    let parallel_ok = candidate.parallel.is_empty()
                        || candidate.parallel.parse::<u32>().is_ok_and(|n| n > 0);
                    let moe_ok = candidate.n_cpu_moe.is_empty()
                        || candidate.n_cpu_moe.parse::<u32>().is_ok();
                    let ft_ok = candidate.fit_target.is_empty()
                        || candidate
                            .fit_target
                            .split(',')
                            .all(|part| part.trim().parse::<u64>().is_ok());
                    let fc_ok = candidate.fit_ctx.is_empty()
                        || candidate.fit_ctx.parse::<u64>().is_ok_and(|n| n > 0);
                    let cr_ok = candidate.cache_ram.is_empty()
                        || candidate.cache_ram.parse::<i64>().is_ok_and(|n| n >= -1);
                    let cru_ok = candidate.cache_reuse.is_empty()
                        || candidate.cache_reuse.parse::<u32>().is_ok();
                    let mg_ok = candidate.main_gpu.is_empty()
                        || candidate.main_gpu.parse::<u32>().is_ok();
                    let cd_max_s = candidate.cache_disk_max_size.trim();
                    let cd_max_ok = cd_max_s.is_empty()
                        || cd_max_s.parse::<i64>().is_ok_and(|n| n == -1 || n > 0);
                    let cd_min_s = candidate.cache_disk_min_tokens.trim();
                    let cd_min_ok = cd_min_s.is_empty() || cd_min_s.parse::<u64>().is_ok();
                    let rb_s = candidate.reasoning_budget.trim();
                    let rb_ok = rb_s.is_empty() || rb_s.parse::<i64>().is_ok_and(|n| n >= -1);
                    let spec_n_s = candidate.spec_draft_n_max.trim();
                    let spec_n_ok = spec_n_s.is_empty()
                        || spec_n_s.parse::<u32>().is_ok_and(|n| n > 0);
                    let key_ok = script::valid_api_key(&candidate.api_key);
                    if !ctx_ok {
                        candidate.ctx = m.params.ctx.clone();
                        if dirty {
                            self.set_msg(i18n::t("上下文需为正整数或如 128k"), true);
                        }
                    }
                    if !ngl_ok {
                        candidate.ngl = m.params.ngl.clone();
                        if dirty {
                            self.set_msg(i18n::t("GPU 层数需为非负整数"), true);
                        }
                    }
                    if !threads_ok {
                        candidate.threads = m.params.threads.clone();
                        if dirty {
                            self.set_msg(i18n::t("线程数需为正整数"), true);
                        }
                    }
                    if !batch_ok {
                        candidate.batch = m.params.batch.clone();
                        if dirty {
                            self.set_msg(i18n::t("批大小需为正整数"), true);
                        }
                    }
                    if !ubatch_ok {
                        candidate.ubatch = m.params.ubatch.clone();
                        if dirty {
                            self.set_msg(i18n::t("物理批大小需为正整数"), true);
                        }
                    }
                    if !parallel_ok {
                        candidate.parallel = m.params.parallel.clone();
                        if dirty {
                            self.set_msg(i18n::t("并行槽需为正整数"), true);
                        }
                    }
                    if !moe_ok {
                        candidate.n_cpu_moe = m.params.n_cpu_moe.clone();
                        if dirty {
                            self.set_msg(i18n::t("MoE CPU 卸载层数需为非负整数"), true);
                        }
                    }
                    if !ft_ok {
                        candidate.fit_target = m.params.fit_target.clone();
                        if dirty {
                            self.set_msg(i18n::t("自适应余量需为非负整数（MiB）"), true);
                        }
                    }
                    if !fc_ok {
                        candidate.fit_ctx = m.params.fit_ctx.clone();
                        if dirty {
                            self.set_msg(i18n::t("自适应最小 ctx 需为正整数"), true);
                        }
                    }
                    if !cr_ok {
                        candidate.cache_ram = m.params.cache_ram.clone();
                        if dirty {
                            self.set_msg(i18n::t("Prompt 缓存需为 -1、0 或正整数"), true);
                        }
                    }
                    if !cru_ok {
                        candidate.cache_reuse = m.params.cache_reuse.clone();
                        if dirty {
                            self.set_msg(i18n::t("缓存位移复用需为非负整数"), true);
                        }
                    }
                    if !mg_ok {
                        candidate.main_gpu = m.params.main_gpu.clone();
                        if dirty {
                            self.set_msg(i18n::t("主卡序号需为非负整数"), true);
                        }
                    }
                    if !key_ok {
                        candidate.api_key = m.params.api_key.clone();
                        if dirty {
                            self.set_msg(i18n::t("API Key 不能包含空格、引号或特殊符号"), true);
                        }
                    }
                    if !cd_max_ok {
                        candidate.cache_disk_max_size = m.params.cache_disk_max_size.clone();
                        if dirty {
                            self.set_msg(i18n::t("磁盘缓存上限需为正整数（MiB）或 -1，留空为默认"), true);
                        }
                    }
                    if !cd_min_ok {
                        candidate.cache_disk_min_tokens = m.params.cache_disk_min_tokens.clone();
                        if dirty {
                            self.set_msg(i18n::t("落盘最小 token 数需为非负整数，留空为默认"), true);
                        }
                    }
                    if !rb_ok {
                        candidate.reasoning_budget = m.params.reasoning_budget.clone();
                        if dirty {
                            self.set_msg(i18n::t("思考预算需为 -1（不限）、0（关闭）或正整数"), true);
                        }
                    }
                    if !spec_n_ok {
                        candidate.spec_draft_n_max = m.params.spec_draft_n_max.clone();
                        if dirty {
                            self.set_msg(i18n::t("投机最大步数需为正整数（如 4 或 8），留空为默认"), true);
                        }
                    }
                    let all_ok = ctx_ok
                        && ngl_ok
                        && threads_ok
                        && batch_ok
                        && ubatch_ok
                        && parallel_ok
                        && moe_ok
                        && ft_ok
                        && fc_ok
                        && cr_ok
                        && cru_ok
                        && mg_ok
                        && key_ok
                        && cd_max_ok
                        && cd_min_ok
                        && rb_ok
                        && spec_n_ok;
                    if (candidate != m.params || nmmproj != m.mmproj) && self.autosave_ready(ui.ctx()) {
                        if let Some(idx) =
                            self.model_store.models.iter().position(|x| x.name == m.name)
                        {
                            let prev = self.model_store.models[idx].clone();
                            let old_mmproj = prev.mmproj.clone();
                            let old_shard = prev.params.shard.clone();
                            let old_cdisk = prev.params.cache_disk.clone();
                            let new_mmproj = nmmproj.clone();
                            let new_shard = candidate.shard.clone();
                            let new_cdisk = candidate.cache_disk.clone();
                            let entry = &mut self.model_store.models[idx];
                            entry.params = candidate;
                            entry.mmproj = nmmproj;
                            if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                                entry.sync_active_profile();
                            }
                            let saved_params = entry.params.clone();
                            let saved_mmproj = entry.mmproj.clone();
                            if self.save_models() {
                                if all_ok {
                                    self.m_edit = saved_params;
                                }
                                self.edit_mmproj = saved_mmproj;
                                if old_mmproj != new_mmproj {
                                    invalidate_file_exists_cache(&old_mmproj);
                                    invalidate_file_exists_cache(&new_mmproj);
                                }
                                if old_shard != new_shard {
                                    invalidate_file_exists_cache(&old_shard);
                                    invalidate_file_exists_cache(&new_shard);
                                }
                                if old_cdisk != new_cdisk {
                                    invalidate_file_exists_cache(&old_cdisk);
                                    invalidate_file_exists_cache(&new_cdisk);
                                }
                                self.sync_router();
                            } else {
                                self.m_edit = prev.params.clone();
                                self.edit_mmproj = prev.mmproj.clone();
                                self.model_store.models[idx] = prev;
                            }
                        }
                    }
                }
            });
    }
}
