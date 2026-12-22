//! llama.cpp 脚本调参页：参数表单、场景预设、显存预估与一键基准优化。

use super::{
    companion_missing_warn, mmproj_missing_warn, render_vram_estimate_row, script_model_path_cached,
    tune_label_width, tune_row_origin,
};
use crate::*;

impl App {
    pub(crate) fn tune_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) -> Option<ModelScript> {
        egui::ScrollArea::vertical()
            .id_salt("llama_script_tune_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| self.tune_tab_inner(ui, s))
            .inner
    }

    fn tune_tab_inner(&mut self, ui: &mut egui::Ui, s: &ModelScript) -> Option<ModelScript> {
        // 切换脚本时重新加载该脚本的当前参数与原值快照（避免每帧读盘）
        let key = script::script_key(s);
        if self.tune_num.as_deref() != Some(key.as_str()) {
            self.tune_num = Some(key.clone());
            self.tune_autosave_at = None;
            self.clear_tune_autosave_retry();
            let content = s.read_content();
            let parsed = TuneParams::from_content_in(&content, s.path.parent());
            self.tune_origin = Some(parsed.clone());
            self.tune_saved = Some(parsed.clone());
            self.tune_params = Some(parsed);
        }
        let custom_llama_presets: Vec<(String, model_store::ModelParams)> = self
            .model_store
            .presets
            .iter()
            .filter(|pr| pr.engine.eq_ignore_ascii_case("llama"))
            .map(|pr| (pr.name.clone(), pr.params.clone()))
            .collect();
        let linked_model_name: Option<String> = self
            .find_linked_model_for_script(ui.ctx(), s)
            .map(|m| m.name.clone());
        let th = theme::Theme::from_ctx(ui.ctx());
        let changed_col = theme::readable_accent(theme::WARN, th.dark);
        let best_col = theme::readable_accent(theme::OK, th.dark);
        let script_mut_busy = self.engine_job.running
            || self.engine_action_busy()
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        let can_bench = !s.running && !s.loading && !script_mut_busy;
        let mut tune_pending_msg: Option<(String, bool)> = None;
        let mut save_llama_preset: Option<(String, TuneParams)> = None;
        let mut sync_to_model: Option<(String, TuneParams)> = None;
        let params = self.tune_params.get_or_insert_with(TuneParams::default);
        let origin = self.tune_origin.clone().unwrap_or_default();

        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("只填想改的项，留空 = 用脚本原值；改动会标黄，修改即时自动保存")).weak(),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        ui.add_enabled_ui(!script_mut_busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("场景预设")).weak());
                if ui
                    .small_button(i18n::t("超长上下文省显存"))
                    .on_hover_text(i18n::t("q4_0 KV + FlashAttn + 显存自适应 + 上下文滚动 + 单并发"))
                    .clicked()
                {
                    script::LlamaScenePreset::LongCtx.apply_to_tune_params(params);
                }
                if ui
                    .small_button(i18n::t("代码 / 思考优先"))
                    .on_hover_text(i18n::t("q8_0 KV + FlashAttn + 开启思考(deepseek) + Jinja + 缓存复用 256"))
                    .clicked()
                {
                    script::LlamaScenePreset::CodeThink.apply_to_tune_params(params);
                }
                if ui
                    .small_button(i18n::t("Qwen4 / 3.5 推荐"))
                    .on_hover_text(i18n::t("-ngl 99 + draft-mtp(3) + 64k 上下文 + q8_0 KV + FlashAttn + Jinja + deepseek + 缓存复用 256 + 单并发"))
                    .clicked()
                {
                    script::LlamaScenePreset::Qwen4Rec.apply_to_tune_params(params);
                }
                if ui
                    .small_button(i18n::t("多并发服务"))
                    .on_hover_text(i18n::t("q8_0 KV + FlashAttn + 统一共享 KV + 4 并发 + 8G Prompt 缓存"))
                    .clicked()
                {
                    script::LlamaScenePreset::MultiSlot.apply_to_tune_params(params);
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("自定义预设")).weak());
                for (pname, pparams) in &custom_llama_presets {
                    if ui
                        .small_button(pname)
                        .on_hover_text(i18n::t("点击一键套用该自定义预设（保留当前脚本的视觉与伴随文件路径）"))
                        .clicked()
                    {
                        script::apply_model_preset_to_tune(params, pparams);
                        tune_pending_msg = Some((crate::tf!("已套用自定义预设：{}", pname), false));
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
                    let trimmed = self.preset_name_buf.trim().to_string();
                    if ui.add_enabled(!trimmed.is_empty(), egui::Button::new(i18n::t("保存预设"))).clicked()
                        || (enter && !trimmed.is_empty())
                    {
                        save_llama_preset = Some((trimmed, params.clone()));
                        ui.close_menu();
                    }
                });
            });
        });
        ui.add_space(4.0);

        // 实时显存预估（基于脚本内解析出的主 GGUF 与当前调优参数）
        if let Some(mp) = script_model_path_cached(s) {
            if let Some(meta) = gguf_meta_cached(ui.ctx(), &mp) {
                let eff_sz = model_file_status_cached(ui.ctx(), &mp)
                    .map(|(_, sz)| sz)
                    .unwrap_or(0);
                let kv_per_tok = meta.kv_bytes_per_token();
                if eff_sz > 0 && kv_per_tok > 0 {
                    let ctx_raw = if params.ctx.trim().is_empty() {
                        origin.ctx.as_str()
                    } else {
                        params.ctx.as_str()
                    };
                    let kv_raw = if params.kv.trim().is_empty() {
                        origin.kv.as_str()
                    } else {
                        params.kv.as_str()
                    };
                    let par_raw = if params.parallel.trim().is_empty() {
                        origin.parallel.as_str()
                    } else {
                        params.parallel.as_str()
                    };
                    let uni_raw = if params.kv_unified.trim().is_empty() {
                        origin.kv_unified.as_str()
                    } else {
                        params.kv_unified.as_str()
                    };
                    let ctx_tokens = script::ctx_label_tokens(ctx_raw)
                        .and_then(|s| s.parse::<u64>().ok())
                        .filter(|&v| v > 0)
                        .unwrap_or(if meta.context_length > 0 {
                            meta.context_length
                        } else {
                            8192
                        });
                    let parallel = par_raw.trim().parse::<u64>().unwrap_or(1).max(1);
                    let kv_unified = uni_raw.trim().eq_ignore_ascii_case("on");
                    let spec_raw = if params.spec_type.trim().is_empty() {
                        origin.spec_type.as_str()
                    } else {
                        params.spec_type.as_str()
                    };
                    let mtp_extra = if spec_raw.trim().eq_ignore_ascii_case("draft-mtp") {
                        520 * 1024 * 1024
                    } else {
                        0
                    };
                    let vis_raw = if !params.vision.trim().is_empty() {
                        params.vision.as_str()
                    } else {
                        origin.vision.as_str()
                    };
                    let vis_gpu = !vis_raw.trim().eq_ignore_ascii_case("off")
                        && !vis_raw.trim().eq_ignore_ascii_case("cpu");
                    let mm_raw = if !vis_gpu {
                        ""
                    } else if !params.mmproj.trim().is_empty() {
                        params.mmproj.as_str()
                    } else {
                        origin.mmproj.as_str()
                    };
                    let sh_raw = if !params.shard.trim().is_empty() {
                        params.shard.as_str()
                    } else {
                        origin.shard.as_str()
                    };
                    let tmp_model = model_store::LlamaModel {
                        path: mp.clone(),
                        arch: meta.arch.clone(),
                        ..Default::default()
                    };
                    let tmp_params = model_store::ModelParams {
                        shard: sh_raw.to_string(),
                        ..Default::default()
                    };
                    let resolved = resolved_model_shards_cached(
                        ui.ctx(),
                        &tmp_model.path,
                        &tmp_model.shard_overrides,
                        &tmp_params.shard,
                    );
                    let (gpu_w, ram_tbl) = estimate_gpu_weight_bytes_with_resolved(
                        &tmp_model,
                        &tmp_params,
                        eff_sz,
                        resolved.as_ref(),
                        |p| file_size_async_cached(ui.ctx(), p),
                    );
                    let ngl_raw = if !params.ngl.trim().is_empty() {
                        params.ngl.as_str()
                    } else {
                        origin.ngl.as_str()
                    };
                    let cpu_only = ngl_raw.trim() == "0";
                    let gpu_w = apply_ngl_gpu_weight(gpu_w, ngl_raw, meta.block_count);
                    let n_cpu_moe_raw = if !params.n_cpu_moe.trim().is_empty() {
                        params.n_cpu_moe.as_str()
                    } else {
                        origin.n_cpu_moe.as_str()
                    };
                    let gpu_w = apply_moe_cpu_offload_weight(gpu_w, n_cpu_moe_raw, meta.block_count);
                    let mmproj_sz = file_size_async_cached(ui.ctx(), mm_raw);
                    let comp_sz = if cpu_only {
                        mmproj_sz
                    } else {
                        mmproj_sz.saturating_add(mtp_extra)
                    };
                    let (w_b, kv_b, tot_b) = script::estimate_vram_usage(
                        gpu_w.saturating_add(comp_sz),
                        if cpu_only || params.no_kv_offload {
                            0
                        } else {
                            kv_per_tok
                        },
                        ctx_tokens,
                        kv_raw,
                        parallel,
                        kv_unified,
                    );
                    let kv_tag = if kv_raw.trim().is_empty() {
                        "f16"
                    } else {
                        kv_raw.trim()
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
        }

        // 布局：每行 [标签 | 输入框 | 原值提示]
        let none_lbl = i18n::t("无");
        let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        let mut pick_script_mmproj = false;
        let mut pick_script_shard = false;
        let mut pick_script_cache_disk = false;
        let busy_tip = i18n::t("正在执行引擎、调优或压测任务，请稍候");
        let pick_tip = if picking {
            i18n::t("文件选择窗口已打开")
        } else {
            busy_tip
        };
        ui.add_enabled_ui(!script_mut_busy, |ui| {
        let lw = tune_label_width(ui);
        let fields: Vec<(&str, &str, &mut String, &str, u8)> = vec![
            (i18n::t("上下文 ctx"), i18n::t("单次对话最大上下文长度（token 数），越大越占显存"), &mut params.ctx, &origin.ctx, 0),
            (i18n::t("GPU 层数 ngl"), i18n::t("卸载到 GPU 显存的模型层数；99 表示全放 GPU，0 表示纯 CPU"), &mut params.ngl, &origin.ngl, 1),
            (i18n::t("线程 threads"), i18n::t("CPU 推理线程数，建议设为 CPU 物理核心数"), &mut params.threads, &origin.threads, 2),
            (i18n::t("批大小 batch"), i18n::t("逻辑批处理大小，影响长提示词预填吞吐，常用 2048"), &mut params.batch, &origin.batch, 2),
            (i18n::t("物理批大小 (-ub)"), i18n::t("单次前向计算的物理微批大小（如 512/1024），适当调大可加快预填"), &mut params.ubatch, &origin.ubatch, 2),
            (i18n::t("并行槽 parallel"), i18n::t("同时处理的并发请求槽位数，单人使用建议 1"), &mut params.parallel, &origin.parallel, 2),
            (i18n::t("MoE CPU 卸载 (--n-cpu-moe)"), i18n::t("将大 MoE 模型前 N 层专家权重放内存由 CPU 计算，显著省显存"), &mut params.n_cpu_moe, &origin.n_cpu_moe, 1),
        ];

        let normal_text = ui.visuals().text_color();
        for (label, tip, val, origin_val, kind) in fields {
            let orig_txt = crate::tf!("原值: {}", if origin_val.is_empty() { none_lbl } else { origin_val });
            let changed = !val.is_empty() && val != origin_val;
            let text_color = if changed { changed_col } else { normal_text };
            tune_row_origin(ui, lw, label, tip, &orig_txt, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(val)
                            .hint_text(i18n::t("留空=原值"))
                            .text_color(text_color)
                            .desired_width(160.0),
                    );
                    let s = val.trim();
                    let err_msg = if s.is_empty() {
                        None
                    } else {
                        match kind {
                            0 if script::ctx_label_tokens(s).is_none()
                                && !s.parse::<u64>().is_ok_and(|n| n > 0) =>
                            {
                                Some(i18n::t("需为正整数或如 128k"))
                            }
                            1 if s.parse::<u32>().is_err() => Some(i18n::t("需为非负整数")),
                            2 if !s.parse::<u32>().is_ok_and(|n| n > 0) => Some(i18n::t("需为正整数")),
                            _ => None,
                        }
                    };
                    if let Some(msg) = err_msg {
                        ui.colored_label(
                            theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                            msg,
                        );
                    }
                });
            });
        }

        // KV 缓存精度（与模型库对齐：提供 f8_e4m3 等常用快捷 pill，并保留自定义输入框）
        tune_row_origin(
            ui,
            lw,
            i18n::t("KV 缓存 kv"),
            i18n::t("KV Cache 量化精度（f16/bf16/f8_e4m3/q8_0/q5_0/q4_0），q8_0 / f8_e4m3 省一半 KV 显存"),
            &crate::tf!("原值: {}", if origin.kv.is_empty() { none_lbl } else { &origin.kv }),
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
                        if theme::pill(ui, l, params.kv.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.kv = v.to_string();
                            let fa_t = params.fa.trim();
                            if !v.is_empty()
                                && !matches!(v, "f16" | "bf16" | "f32")
                                && (fa_t.is_empty()
                                    || fa_t.eq_ignore_ascii_case("off")
                                    || fa_t == "0"
                                    || fa_t.eq_ignore_ascii_case("false"))
                            {
                                params.fa = "on".to_string();
                            }
                        }
                    }
                    let changed = !params.kv.is_empty() && params.kv != origin.kv;
                    let mut te = egui::TextEdit::singleline(&mut params.kv)
                        .hint_text(i18n::t("留空=原值"))
                        .desired_width(84.0);
                    if changed {
                        te = te.text_color(changed_col);
                    }
                    ui.add(te);
                });
            },
        );

        // FA 选项（支持 auto / on / off）
        tune_row_origin(
            ui,
            lw,
            i18n::t("FlashAttn fa"),
            i18n::t("Flash Attention 加速：显著降低长上下文显存占用并提升速度，建议开启或 auto"),
            &crate::tf!("原值: {}", if origin.fa.is_empty() { none_lbl } else { &origin.fa }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("auto", "auto"),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭")),
                    ] {
                        if theme::pill(ui, l, params.fa.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.fa = v.to_string();
                        }
                    }
                });
            },
        );

        // 统一共享 KV 池
        tune_row_origin(
            ui,
            lw,
            i18n::t("统一共享 KV (--kv-unified)"),
            i18n::t("多个并发槽位共享同一块 KV 缓存池，提升显存利用率"),
            &crate::tf!("原值: {}", if origin.kv_unified.is_empty() { none_lbl } else { &origin.kv_unified }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭")),
                    ] {
                        if theme::pill(ui, l, params.kv_unified.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.kv_unified = v.to_string();
                        }
                    }
                });
            },
        );

        // fit 显存自适应开关
        tune_row_origin(
            ui,
            lw,
            i18n::t("显存自适应 (--fit)"),
            i18n::t("启动时自动测量可用显存，动态调整 GPU 层数与上下文长度防止 OOM"),
            &crate::tf!("原值: {}", if origin.fit.is_empty() { none_lbl } else { &origin.fit }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭")),
                    ] {
                        if theme::pill(ui, l, params.fit.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.fit = v.to_string();
                        }
                    }
                });
            },
        );

        // think 开关
        tune_row_origin(
            ui,
            lw,
            i18n::t("思考 think"),
            i18n::t("控制支持深度思考的模型（如 DeepSeek-R1 / Qwen3）是否输出思考过程"),
            &crate::tf!("原值: {}", if origin.think.is_empty() { none_lbl } else { &origin.think }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("auto", "auto"),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭")),
                    ] {
                        if theme::pill(ui, l, params.think.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.think = v.to_string();
                        }
                    }
                });
            },
        );

        // 思考输出格式
        tune_row_origin(
            ui,
            lw,
            i18n::t("思考格式 (--reasoning-format)"),
            i18n::t("指定思考内容在 OpenAI API 中的返回字段格式（如 deepseek 拆分为 reasoning_content）"),
            &crate::tf!("原值: {}", if origin.reasoning_format.is_empty() { none_lbl } else { &origin.reasoning_format }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("auto", "auto"),
                        ("deepseek", "deepseek"),
                        ("deepseek-legacy", "legacy"),
                        ("none", "none"),
                    ] {
                        if theme::pill(ui, l, params.reasoning_format.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.reasoning_format = v.to_string();
                        }
                    }
                });
            },
        );

        // 思考强度
        tune_row_origin(
            ui,
            lw,
            i18n::t("思考强度 (--reasoning-effort)"),
            i18n::t("控制推理深度档位（minimal → max），越高思考越充分但耗时更长"),
            &crate::tf!("原值: {}", if origin.reasoning_effort.is_empty() { none_lbl } else { &origin.reasoning_effort }),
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
                        if theme::pill(ui, l, params.reasoning_effort.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.reasoning_effort = v.to_string();
                        }
                    }
                });
            },
        );

        // 投机解码类型 (--spec-type)
        tune_row_origin(
            ui,
            lw,
            i18n::t("投机解码 (--spec-type)"),
            i18n::t("Qwen4 内置 MTP 投机解码选 draft-mtp（约占 0.49 GB 显存），也支持 ngram-simple / ngram-map-k / ngram-mod"),
            &crate::tf!("原值: {}", if origin.spec_type.is_empty() { none_lbl } else { &origin.spec_type }),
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
                        if theme::pill(ui, l, params.spec_type.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.spec_type = v.to_string();
                        }
                    }
                });
            },
        );

        // 投机步数 (--spec-draft-n-max)
        tune_row_origin(
            ui,
            lw,
            i18n::t("投机步数 (--spec-draft-n-max)"),
            i18n::t("投机解码单步最多预测的草稿 token 数（Qwen4 draft-mtp 推荐 3）"),
            &crate::tf!("原值: {}", if origin.spec_draft_n_max.is_empty() { none_lbl } else { &origin.spec_draft_n_max }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("3", "3"),
                        ("4", "4"),
                        ("8", "8"),
                        ("16", "16"),
                    ] {
                        if theme::pill(ui, l, params.spec_draft_n_max.trim() == v).clicked() {
                            params.spec_draft_n_max = v.to_string();
                        }
                    }
                    let changed = !params.spec_draft_n_max.is_empty()
                        && params.spec_draft_n_max != origin.spec_draft_n_max;
                    let mut te = egui::TextEdit::singleline(&mut params.spec_draft_n_max)
                        .hint_text("3")
                        .desired_width(60.0);
                    if changed {
                        te = te.text_color(changed_col);
                    }
                    ui.add(te);
                    let sn = params.spec_draft_n_max.trim();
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

        // vision 开关（支持 GPU / CPU --no-mmproj-offload / 关闭）
        tune_row_origin(
            ui,
            lw,
            i18n::t("视觉 vision"),
            i18n::t("GPU 默认将视觉编码器放显存；CPU (--no-mmproj-offload) 省约 0.9GB 显存；关闭则不加载 --mmproj 以保留 --cache-reuse"),
            &crate::tf!("原值: {}", if origin.vision.is_empty() { none_lbl } else { &origin.vision }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (v, l) in [
                        ("on", i18n::t("GPU (默认)")),
                        ("cpu", i18n::t("CPU (--no-mmproj-offload)")),
                        ("off", i18n::t("关闭 (不加载)")),
                    ] {
                        if theme::pill(ui, l, params.vision.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.vision = v.to_string();
                        }
                    }
                });
            },
        );

        // 自定义 --mmproj 文件路径
        tune_row_origin(
            ui,
            lw,
            i18n::t("视觉文件 (--mmproj)"),
            i18n::t("指定任意目录下的 mmproj-*.gguf 视觉投影文件，保存后写入脚本的 --mmproj 参数"),
            &crate::tf!("原值: {}", if origin.mmproj.is_empty() { none_lbl } else { &origin.mmproj }),
            |ui| {
                ui.horizontal(|ui| {
                    let mm_changed = params.mmproj.trim() != origin.mmproj.trim();
                    let btns_w = if params.mmproj.trim().is_empty() { 92.0 } else { 154.0 };
                    let mut te = egui::TextEdit::singleline(&mut params.mmproj)
                        .hint_text(i18n::t("可选，支持浏览任意目录下的 mmproj-*.gguf"))
                        .desired_width((ui.available_width() - btns_w).clamp(110.0, 360.0));
                    if mm_changed {
                        te = te.text_color(changed_col);
                    }
                    ui.add(te);
                    if ui
                        .add_enabled_ui(!picking && !script_mut_busy, |ui| {
                            theme::small_icon_button(
                                ui,
                                egui_phosphor::regular::FOLDER_OPEN,
                                i18n::t("浏览…"),
                                false,
                            )
                        })
                        .inner
                        .on_disabled_hover_text(pick_tip)
                        .clicked()
                    {
                        pick_script_mmproj = true;
                    }
                    if !params.mmproj.trim().is_empty()
                        && ui
                            .add_enabled_ui(!script_mut_busy, |ui| {
                                theme::small_icon_button(
                                    ui,
                                    egui_phosphor::regular::X,
                                    i18n::t("清除"),
                                    false,
                                )
                            })
                            .inner
                            .on_disabled_hover_text(busy_tip)
                            .clicked()
                    {
                        params.mmproj.clear();
                        params.vision = "off".to_string();
                    }
                });
                mmproj_missing_warn(ui, &params.mmproj);
            },
        );

        // 自定义 --shard 伴随分片 / N-gram 文件路径
        tune_row_origin(
            ui,
            lw,
            i18n::t("伴随分片 / N-gram (--shard)"),
            i18n::t("Qwen4 等模型的附加分片或 N-gram GGUF 文件路径，保存后写入脚本的 --shard 参数"),
            &crate::tf!("原值: {}", if origin.shard.is_empty() { none_lbl } else { &origin.shard }),
            |ui| {
                ui.horizontal(|ui| {
                    let sh_changed = params.shard.trim() != origin.shard.trim();
                    let btns_w = if params.shard.trim().is_empty() { 92.0 } else { 154.0 };
                    let mut te = egui::TextEdit::singleline(&mut params.shard)
                        .hint_text(i18n::t("可选，如 ngram/*-ngram-*.gguf"))
                        .desired_width((ui.available_width() - btns_w).clamp(110.0, 360.0));
                    if sh_changed {
                        te = te.text_color(changed_col);
                    }
                    ui.add(te);
                    if ui
                        .add_enabled_ui(!picking && !script_mut_busy, |ui| {
                            theme::small_icon_button(
                                ui,
                                egui_phosphor::regular::FOLDER_OPEN,
                                i18n::t("浏览…"),
                                false,
                            )
                        })
                        .inner
                        .on_disabled_hover_text(pick_tip)
                        .clicked()
                    {
                        pick_script_shard = true;
                    }
                    if !params.shard.trim().is_empty()
                        && ui
                            .add_enabled_ui(!script_mut_busy, |ui| {
                                theme::small_icon_button(
                                    ui,
                                    egui_phosphor::regular::X,
                                    i18n::t("清除"),
                                    false,
                                )
                            })
                            .inner
                            .on_disabled_hover_text(busy_tip)
                            .clicked()
                    {
                        params.shard.clear();
                    }
                });
                companion_missing_warn(ui, &params.shard);
            },
        );

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut params.jinja, "--jinja")
                .on_hover_text(i18n::t("启用 GGUF 内置 Jinja 聊天模板（工具调用与深度思考模型建议开启）"));
        });
        ui.add_space(4.0);
        let has_adv_script = !params.fit_target.trim().is_empty()
            || !params.fit_ctx.trim().is_empty()
            || !params.cache_ram.trim().is_empty()
            || !params.cache_reuse.trim().is_empty()
            || !params.cache_disk.trim().is_empty()
            || !params.cache_disk_max_size.trim().is_empty()
            || !params.cache_disk_min_tokens.trim().is_empty()
            || !params.kv_unified_preempt.trim().is_empty()
            || !params.cache_idle_slots.trim().is_empty()
            || !params.context_shift.trim().is_empty()
            || !params.reasoning_budget.trim().is_empty()
            || !params.split_mode.trim().is_empty()
            || !params.main_gpu.trim().is_empty()
            || !params.api_key.trim().is_empty()
            || params.no_mmap
            || params.mlock
            || params.no_warmup
            || params.moe_cache_fit
            || params.no_chat_input_special
            || params.no_kv_offload
            || params.direct_io;
        egui::CollapsingHeader::new(i18n::t("高级缓存 / 多卡与内存开关"))
            .id_salt(format!("llama_script_adv_{}", key))
            .default_open(has_adv_script)
            .show(ui, |ui| {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(i18n::t("缓存与 KV 调度")).weak().size(11.0));
                ui.add_space(2.0);
                let adv_cache_fields: Vec<(&str, &str, &mut String, &str, u8)> = vec![
                    (i18n::t("自适应余量 (--fit-target)"), i18n::t("--fit 模式每张显卡预留的显存安全余量（MiB，如 1024）"), &mut params.fit_target, &origin.fit_target, 0),
                    (i18n::t("自适应最小 ctx (--fit-ctx)"), i18n::t("--fit 自动缩减上下文时允许的最小长度（如 4096）"), &mut params.fit_ctx, &origin.fit_ctx, 1),
                    (i18n::t("Prompt 缓存 (--cache-ram)"), i18n::t("内存中缓存历史 Prompt KV 的上限（MiB）；0 关闭，-1 不限"), &mut params.cache_ram, &origin.cache_ram, 2),
                    (i18n::t("缓存位移复用 (--cache-reuse)"), i18n::t("切换系统提示词或截断历史时按最小块复用已有 KV 缓存"), &mut params.cache_reuse, &origin.cache_reuse, 3),
                ];
                for (label, tip, val, origin_val, kind) in adv_cache_fields {
                    let orig_txt = crate::tf!("原值: {}", if origin_val.is_empty() { none_lbl } else { origin_val });
                    let changed = !val.is_empty() && val != origin_val;
                    let text_color = if changed { changed_col } else { normal_text };
                    tune_row_origin(ui, lw, label, tip, &orig_txt, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(val)
                                    .hint_text(i18n::t("留空=原值"))
                                    .text_color(text_color)
                                    .desired_width(140.0),
                            );
                            let s = val.trim();
                            let err_msg = if s.is_empty() {
                                None
                            } else {
                                match kind {
                                    0 if !s.split(',').all(|part| part.trim().parse::<u64>().is_ok()) => {
                                        Some(i18n::t("需为非负整数"))
                                    }
                                    1 if !s.parse::<u64>().is_ok_and(|n| n > 0) => {
                                        Some(i18n::t("需为正整数"))
                                    }
                                    2 if !s.parse::<i64>().is_ok_and(|n| n >= -1) => {
                                        Some(i18n::t("需为 -1、0 或正整数"))
                                    }
                                    3 if s.parse::<u32>().is_err() => Some(i18n::t("需为非负整数")),
                                    _ => None,
                                }
                            };
                            if let Some(msg) = err_msg {
                                ui.colored_label(
                                    theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                    msg,
                                );
                            }
                        });
                    });
                }
                {
                    let orig_txt = crate::tf!(
                        "原值: {}",
                        if origin.reasoning_budget.is_empty() {
                            none_lbl
                        } else {
                            &origin.reasoning_budget
                        }
                    );
                    let changed = !params.reasoning_budget.is_empty()
                        && params.reasoning_budget != origin.reasoning_budget;
                    let text_color = if changed { changed_col } else { normal_text };
                    tune_row_origin(
                        ui,
                        lw,
                        i18n::t("思考预算 (--reasoning-budget)"),
                        i18n::t("深度思考 token 上限：-1 不限，0 立即停止思考，正数为上限"),
                        &orig_txt,
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut params.reasoning_budget)
                                        .hint_text(i18n::t("留空=原值"))
                                        .text_color(text_color)
                                        .desired_width(140.0),
                                );
                                let rb = params.reasoning_budget.trim();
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
                            });
                        },
                    );
                }
                // --cache-disk 带实时目录存在性检查（b13559 不存在直接报错退出）
                let cd_orig = crate::tf!("原值: {}", if origin.cache_disk.is_empty() { none_lbl } else { &origin.cache_disk });
                let cd_changed = !params.cache_disk.is_empty() && params.cache_disk != origin.cache_disk;
                tune_row_origin(
                    ui,
                    lw,
                    i18n::t("磁盘缓存 (--cache-disk)"),
                    i18n::t("实验性：内存 Prompt 缓存溢出的历史状态持久化到该已存在目录，重启后可复用（需开启 --cache-ram）"),
                    &cd_orig,
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let btns_w = if params.cache_disk.trim().is_empty() { 92.0 } else { 154.0 };
                            ui.add(
                                egui::TextEdit::singleline(&mut params.cache_disk)
                                    .hint_text(i18n::t("已存在的目录路径"))
                                    .text_color(if cd_changed { changed_col } else { normal_text })
                                    .desired_width((ui.available_width() - btns_w).clamp(110.0, 280.0)),
                            );
                            if ui
                                .add_enabled_ui(!picking && !script_mut_busy, |ui| {
                                    theme::small_icon_button(
                                        ui,
                                        egui_phosphor::regular::FOLDER_OPEN,
                                        i18n::t("浏览…"),
                                        false,
                                    )
                                })
                                .inner
                                .on_disabled_hover_text(pick_tip)
                                .clicked()
                            {
                                pick_script_cache_disk = true;
                            }
                            if !params.cache_disk.trim().is_empty()
                                && ui
                                    .add_enabled_ui(!script_mut_busy, |ui| {
                                        theme::small_icon_button(
                                            ui,
                                            egui_phosphor::regular::X,
                                            i18n::t("清除"),
                                            false,
                                        )
                                    })
                                    .inner
                                    .on_disabled_hover_text(busy_tip)
                                    .clicked()
                            {
                                params.cache_disk.clear();
                            }
                            let cd = params.cache_disk.trim();
                            if !cd.is_empty() && !ui::library::dir_exists_cached(ui.ctx(), cd) {
                                ui.colored_label(
                                    theme::readable_accent(theme::ERR, th.dark),
                                    i18n::t("⚠ 目录不存在"),
                                );
                            }
                        });
                    },
                );
                let cd_lim_orig = crate::tf!(
                    "原值: {} / {}",
                    if origin.cache_disk_max_size.is_empty() { none_lbl } else { &origin.cache_disk_max_size },
                    if origin.cache_disk_min_tokens.is_empty() { none_lbl } else { &origin.cache_disk_min_tokens }
                );
                tune_row_origin(
                    ui,
                    lw,
                    i18n::t("磁盘缓存上限 / 阈值"),
                    i18n::t("--cache-disk-max-size：磁盘缓存最大 MiB（-1 不限）；--cache-disk-min-tokens：最小写入/读取 token 数"),
                    &cd_lim_orig,
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(i18n::t("上限")).weak().size(11.0));
                            let c1 = !params.cache_disk_max_size.is_empty() && params.cache_disk_max_size != origin.cache_disk_max_size;
                            ui.add(
                                egui::TextEdit::singleline(&mut params.cache_disk_max_size)
                                    .hint_text(i18n::t("MiB/-1"))
                                    .text_color(if c1 { changed_col } else { normal_text })
                                    .desired_width(82.0),
                            );
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new(i18n::t("最小")).weak().size(11.0));
                            let c2 = !params.cache_disk_min_tokens.is_empty() && params.cache_disk_min_tokens != origin.cache_disk_min_tokens;
                            ui.add(
                                egui::TextEdit::singleline(&mut params.cache_disk_min_tokens)
                                    .hint_text("1024")
                                    .text_color(if c2 { changed_col } else { normal_text })
                                    .desired_width(82.0),
                            );
                            ui.label(egui::RichText::new("tok").weak().size(11.0));
                            let cd_max_bad = {
                                let s = params.cache_disk_max_size.trim();
                                !s.is_empty() && !matches!(s.parse::<i64>(), Ok(n) if n > 0 || n == -1)
                            };
                            let cd_min_bad = {
                                let s = params.cache_disk_min_tokens.trim();
                                !s.is_empty() && !matches!(s.parse::<i64>(), Ok(n) if n >= 0)
                            };
                            if cd_max_bad || cd_min_bad {
                                let msg = if cd_max_bad {
                                    i18n::t("⚠ 上限需为正整数或 -1")
                                } else {
                                    i18n::t("⚠ 最小 token 需为非负整数")
                                };
                                ui.colored_label(theme::readable_accent(theme::ERR, th.dark), msg);
                            }
                        });
                    },
                );
                for (label, tip, val, orig_v) in [
                    (
                        i18n::t("KV 抢占 (--kv-unified-preempt)"),
                        i18n::t("统一 KV 池满时暂停最新请求并稍后重算，避免直接报错（llama.cpp b13559+，需开启统一 KV）"),
                        &mut params.kv_unified_preempt,
                        origin.kv_unified_preempt.as_str(),
                    ),
                    (
                        i18n::t("空闲槽缓存 (--cache-idle-slots)"),
                        i18n::t("新任务到来时将空闲槽保存到 Prompt 缓存（统一 KV 时清空）（需开启 --cache-ram）"),
                        &mut params.cache_idle_slots,
                        origin.cache_idle_slots.as_str(),
                    ),
                    (
                        i18n::t("上下文滚动 (--context-shift)"),
                        i18n::t("对话超过上下文上限时自动滑动窗口丢弃最早内容，避免报错中断"),
                        &mut params.context_shift,
                        origin.context_shift.as_str(),
                    ),
                ] {
                    tune_row_origin(
                        ui,
                        lw,
                        label,
                        tip,
                        &crate::tf!("原值: {}", if orig_v.is_empty() { none_lbl } else { orig_v }),
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("on", i18n::t("开启")),
                                    ("off", i18n::t("关闭")),
                                ] {
                                    if theme::pill(ui, l, val.trim().eq_ignore_ascii_case(v)).clicked() {
                                        *val = v.to_string();
                                    }
                                }
                            });
                        },
                    );
                }
                ui.separator();
                ui.label(egui::RichText::new(i18n::t("多卡与鉴权")).weak().size(11.0));
                ui.add_space(2.0);
                tune_row_origin(
                    ui,
                    lw,
                    i18n::t("多卡切分 (--split-mode)"),
                    i18n::t("多卡策略：layer 按层切分（推荐）、row 张量并行、none 仅主卡"),
                    &crate::tf!("原值: {}", if origin.split_mode.is_empty() { none_lbl } else { &origin.split_mode }),
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (v, l) in [
                                ("", i18n::t("引擎默认")),
                                ("none", "none"),
                                ("layer", "layer"),
                                ("row", "row"),
                                ("tensor", "tensor"),
                            ] {
                                if theme::pill(ui, l, params.split_mode.trim().eq_ignore_ascii_case(v)).clicked() {
                                    params.split_mode = v.to_string();
                                }
                            }
                        });
                    },
                );
                let adv_gpu_fields: Vec<(&str, &str, &mut String, &str)> = vec![
                    (i18n::t("主卡 (--main-gpu)"), i18n::t("指定主显卡序号（从 0 开始）"), &mut params.main_gpu, &origin.main_gpu),
                    ("API Key (--api-key)", i18n::t("为 OpenAI 兼容接口设置 Bearer 访问密钥，留空不鉴权"), &mut params.api_key, &origin.api_key),
                ];
                for (label, tip, val, origin_val) in adv_gpu_fields {
                    let orig_txt = crate::tf!("原值: {}", if origin_val.is_empty() { none_lbl } else { origin_val });
                    let changed = !val.is_empty() && val != origin_val;
                    let text_color = if changed { changed_col } else { normal_text };
                    let is_api_key = label.starts_with("API Key");
                    tune_row_origin(ui, lw, label, tip, &orig_txt, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let mut te = egui::TextEdit::singleline(val)
                                .hint_text(i18n::t("留空=原值"))
                                .text_color(text_color)
                                .desired_width(160.0);
                            if is_api_key {
                                te = te.password(true);
                            }
                            ui.add(te);
                            if !is_api_key {
                                let mg = val.trim();
                                if !mg.is_empty() && mg.parse::<u32>().is_err() {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为非负整数"),
                                    );
                                }
                            }
                        });
                    });
                }
                ui.separator();
                ui.label(egui::RichText::new(i18n::t("内存与实验开关")).weak().size(11.0));
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut params.no_mmap, "--load-mode none")
                        .on_hover_text(i18n::t("禁用内存映射（llama.cpp b13559+ 替代原 --no-mmap）；机械硬盘或部分系统下可减少加载卡顿"));
                    ui.checkbox(&mut params.mlock, "mlock (--load-mode)")
                        .on_hover_text(i18n::t("将模型权重锁定在物理内存防换出（llama.cpp b13559+ 自动写出 --load-mode mmap+mlock 或 mlock）"));
                    ui.checkbox(&mut params.no_warmup, "--no-warmup")
                        .on_hover_text(i18n::t("跳过启动时的空跑预热，加快冷启动速度"));
                    ui.checkbox(&mut params.moe_cache_fit, "--moe-cache-fit")
                        .on_hover_text(i18n::t("llama.cpp b13559+：按空闲内存和 CPU 自动选择 MoE 缓存参数（--load-mode / threads / batch 等）"));
                    ui.checkbox(&mut params.no_chat_input_special, "--no-chat-input-special")
                        .on_hover_text(i18n::t("实验性：在 chat completions 用户消息中不解析特殊 token（非安全边界，勿依赖防注入）"));
                    ui.checkbox(&mut params.no_kv_offload, "--no-kv-offload")
                        .on_hover_text(i18n::t("禁止将 KV 缓存卸载到 GPU（-nkvo），留在系统内存以节省显存"));
                    ui.checkbox(&mut params.direct_io, "--direct-io")
                        .on_hover_text(i18n::t("使用 Direct I/O 绕过系统页缓存加载超大 GGUF，减少双份内存占用"));
                });
            });
        });

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(!script_mut_busy, |ui| {
                    theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE,
                        i18n::t("还原"),
                        false,
                    )
                })
                .inner
                .on_disabled_hover_text(busy_tip)
                .clicked()
            {
                *params = origin.clone();
                tune_pending_msg = Some((i18n::t("已还原为进入本页时的初始参数").to_string(), false));
            }
            if let Some(ref mname) = linked_model_name {
                if ui
                    .add_enabled_ui(!script_mut_busy, |ui| {
                        theme::small_soft_accent_button(
                            ui,
                            egui_phosphor::regular::ARROWS_CLOCKWISE,
                            i18n::t("同步到模型库"),
                        )
                    })
                    .inner
                    .on_hover_text(crate::tf!("将当前调参写回模型库中的同名模型「{}」", mname))
                    .on_disabled_hover_text(busy_tip)
                    .clicked()
                {
                    sync_to_model = Some((mname.clone(), params.clone()));
                }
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
        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("注意：vision/fa 等开关改动后，需重启模型才生效")).weak(),
            )
            .wrap(),
        );

        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("一键优化（实测基准）")).strong());
        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("跑 llama-bench 对比 GPU/CPU、FlashAttn 开关的实测速度，选最优")).weak(),
            )
            .wrap(),
        );
        ui.add_space(4.0);

        let mut do_bench = false;
        // 一键优化按钮
        if self.bench_running {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(&self.bench_msg);
            });
        } else {
            let bench_btn = ui
                .add_enabled_ui(can_bench, |ui| {
                    theme::soft_accent_button_sized(
                        ui,
                        egui_phosphor::regular::GAUGE,
                        i18n::t("一键优化"),
                        egui::vec2(150.0, 32.0),
                    )
                })
                .inner;
            let bench_btn = if s.running || s.loading {
                bench_btn.on_disabled_hover_text(i18n::t("请先停止当前模型再运行实测基准"))
            } else if !can_bench {
                bench_btn.on_disabled_hover_text(i18n::t("正在执行其他引擎、调优或压测任务，请稍候"))
            } else {
                bench_btn
            };
            if bench_btn.clicked() {
                do_bench = true;
            }
        }

        // 结果展示（仅展示当前脚本的 bench 结果，防止切脚本后误应用到别的模型）
        let mut apply_best: Option<(i32, String)> = None;
        if let Some((res_key, results)) = &self.bench_results {
            if res_key == &key {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(i18n::t("实测结果（按生成速度降序）")).weak());
                let normal_text = ui.visuals().text_color();
                for (i, r) in results.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        let color = if i == 0 { best_col } else { normal_text };
                        if i == 0 {
                            theme::icon_label(ui, egui_phosphor::regular::TROPHY, 13.5, color);
                        } else {
                            ui.add_space(17.0);
                        }
                        let tps_txt = if r.tps.is_finite() && r.tps >= 0.0 {
                            format!("{:.1} t/s", r.tps)
                        } else {
                            "—".to_string()
                        };
                        ui.label(
                            egui::RichText::new(format!("{} : {}", r.label, tps_txt))
                                .color(color),
                        );
                    });
                }
                if !results.is_empty() {
                    let best = &results[0];
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled_ui(!script_mut_busy, |ui| {
                                theme::small_soft_accent_button(
                                    ui,
                                    egui_phosphor::regular::CHECK,
                                    &crate::tf!("应用最优（{}）", best.label),
                                )
                            })
                            .inner
                            .on_disabled_hover_text(busy_tip)
                            .clicked()
                        {
                            apply_best = Some((best.ngl, best.fa.clone()));
                        }
                    });
                }
            }
        }
        if let Some((ngl, fa)) = apply_best {
            // 把最优 ngl/fa 写入调参表单，保留对比表格供继续查看
            params.ngl = ngl.to_string();
            params.fa = fa.clone();
            tune_pending_msg = Some((
                crate::tf!("已填入并自动保存最优参数 ngl={} fa={}，下次启动生效", ngl, fa),
                false,
            ));
        }
        let trim_tune = |mut tp: TuneParams| -> TuneParams {
            tp.ctx = tp.ctx.trim().to_string();
            tp.kv = tp.kv.trim().to_string();
            tp.ngl = tp.ngl.trim().to_string();
            tp.threads = tp.threads.trim().to_string();
            tp.batch = tp.batch.trim().to_string();
            tp.ubatch = tp.ubatch.trim().to_string();
            tp.parallel = tp.parallel.trim().to_string();
            tp.n_cpu_moe = tp.n_cpu_moe.trim().to_string();
            tp.fit_target = tp.fit_target.trim().to_string();
            tp.fit_ctx = tp.fit_ctx.trim().to_string();
            tp.cache_ram = tp.cache_ram.trim().to_string();
            tp.cache_reuse = tp.cache_reuse.trim().to_string();
            tp.cache_disk = tp.cache_disk.trim().to_string();
            tp.cache_disk_max_size = tp.cache_disk_max_size.trim().to_string();
            tp.cache_disk_min_tokens = tp.cache_disk_min_tokens.trim().to_string();
            tp.reasoning_budget = tp.reasoning_budget.trim().to_string();
            tp.spec_draft_n_max = tp.spec_draft_n_max.trim().to_string();
            tp.split_mode = tp.split_mode.trim().to_string();
            tp.main_gpu = tp.main_gpu.trim().to_string();
            tp.api_key = tp.api_key.trim().to_string();
            tp.mmproj = tp.mmproj.trim().to_string();
            tp.shard = tp.shard.trim().to_string();
            tp
        };
        let params_snapshot = trim_tune(params.clone());
        if pick_script_mmproj {
            let sk = key.clone();
            self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForScript {
                script_key: sk,
                path: pick_mmproj_file(),
            });
        }
        if pick_script_shard {
            let sk = key.clone();
            self.spawn_picker(ui.ctx(), move || BgUiResult::PickedShardForScript {
                script_key: sk,
                path: pick_mmproj_file(),
            });
        }
        if pick_script_cache_disk {
            let sk = key.clone();
            self.spawn_picker(ui.ctx(), move || BgUiResult::PickedCacheDiskForScript {
                script_key: sk,
                dir: pick_directory(),
            });
        }
        if !script_mut_busy
            && self.tune_saved.as_ref() != Some(&params_snapshot)
            && self.autosave_ready(ui.ctx())
            && self.tune_autosave_retry_ready(ui.ctx())
        {
            let ctx_s = params_snapshot.ctx.trim();
            let ctx_ok = ctx_s.is_empty()
                || script::ctx_label_tokens(ctx_s).is_some()
                || ctx_s.parse::<u64>().is_ok_and(|n| n > 0);
            let ngl_ok = params_snapshot.ngl.is_empty() || params_snapshot.ngl.parse::<u32>().is_ok();
            let threads_ok = params_snapshot.threads.is_empty()
                || params_snapshot.threads.parse::<u32>().is_ok_and(|n| n > 0);
            let batch_ok = params_snapshot.batch.is_empty()
                || params_snapshot.batch.parse::<u32>().is_ok_and(|n| n > 0);
            let ubatch_ok = params_snapshot.ubatch.is_empty()
                || params_snapshot.ubatch.parse::<u32>().is_ok_and(|n| n > 0);
            let parallel_ok = params_snapshot.parallel.is_empty()
                || params_snapshot.parallel.parse::<u32>().is_ok_and(|n| n > 0);
            let moe_ok = params_snapshot.n_cpu_moe.is_empty()
                || params_snapshot.n_cpu_moe.parse::<u32>().is_ok();
            let ft_s = params_snapshot.fit_target.trim();
            let ft_ok = ft_s.is_empty()
                || ft_s.split(',').all(|part| part.trim().parse::<u64>().is_ok());
            let fc_s = params_snapshot.fit_ctx.trim();
            let fc_ok = fc_s.is_empty() || fc_s.parse::<u64>().is_ok_and(|n| n > 0);
            let cr_s = params_snapshot.cache_ram.trim();
            let cr_ok = cr_s.is_empty() || cr_s.parse::<i64>().is_ok_and(|n| n >= -1);
            let cru_s = params_snapshot.cache_reuse.trim();
            let cru_ok = cru_s.is_empty() || cru_s.parse::<u32>().is_ok();
            let mg_s = params_snapshot.main_gpu.trim();
            let mg_ok = mg_s.is_empty() || mg_s.parse::<u32>().is_ok();
            let cd_max_s = params_snapshot.cache_disk_max_size.trim();
            let cd_max_ok = cd_max_s.is_empty()
                || cd_max_s.parse::<i64>().is_ok_and(|n| n == -1 || n > 0);
            let cd_min_s = params_snapshot.cache_disk_min_tokens.trim();
            let cd_min_ok = cd_min_s.is_empty() || cd_min_s.parse::<u64>().is_ok();
            let rb_s = params_snapshot.reasoning_budget.trim();
            let rb_ok = rb_s.is_empty() || rb_s.parse::<i64>().is_ok_and(|n| n >= -1);
            let spec_n_s = params_snapshot.spec_draft_n_max.trim();
            let spec_n_ok = spec_n_s.is_empty() || spec_n_s.parse::<u32>().is_ok_and(|n| n > 0);
            let key_ok = script::valid_api_key(&params_snapshot.api_key);
            // 校验失败时保留用户输入草稿（不覆写回旧值），仅拦截非法字段落盘
            let mut to_save = params_snapshot.clone();
            if !ctx_ok {
                to_save.ctx = self.tune_saved.as_ref().map(|p| p.ctx.clone()).unwrap_or_default();
                tune_pending_msg = Some((i18n::t("上下文需为正整数或如 128k").to_string(), true));
            }
            if !ngl_ok {
                to_save.ngl = self.tune_saved.as_ref().map(|p| p.ngl.clone()).unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("GPU 层数需为非负整数").to_string(), true));
                }
            }
            if !threads_ok {
                to_save.threads = self.tune_saved.as_ref().map(|p| p.threads.clone()).unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("线程数需为正整数").to_string(), true));
                }
            }
            if !batch_ok {
                to_save.batch = self.tune_saved.as_ref().map(|p| p.batch.clone()).unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("批大小需为正整数").to_string(), true));
                }
            }
            if !ubatch_ok {
                to_save.ubatch = self.tune_saved.as_ref().map(|p| p.ubatch.clone()).unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("物理批大小需为正整数").to_string(), true));
                }
            }
            if !parallel_ok {
                to_save.parallel = self.tune_saved.as_ref().map(|p| p.parallel.clone()).unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("并行槽需为正整数").to_string(), true));
                }
            }
            if !moe_ok {
                to_save.n_cpu_moe = self.tune_saved.as_ref().map(|p| p.n_cpu_moe.clone()).unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("MoE CPU 卸载层数需为非负整数").to_string(), true));
                }
            }
            if !ft_ok {
                to_save.fit_target = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.fit_target.clone())
                    .unwrap_or_default();
                tune_pending_msg = Some((i18n::t("自适应余量需为非负整数（MiB）").to_string(), true));
            }
            if !fc_ok {
                to_save.fit_ctx = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.fit_ctx.clone())
                    .unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("自适应最小 ctx 需为正整数").to_string(), true));
                }
            }
            if !cr_ok {
                to_save.cache_ram = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.cache_ram.clone())
                    .unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("Prompt 缓存需为 -1、0 或正整数").to_string(), true));
                }
            }
            if !cru_ok {
                to_save.cache_reuse = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.cache_reuse.clone())
                    .unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("缓存位移复用需为非负整数").to_string(), true));
                }
            }
            if !mg_ok {
                to_save.main_gpu = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.main_gpu.clone())
                    .unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((i18n::t("主卡序号需为非负整数").to_string(), true));
                }
            }
            if !key_ok {
                to_save.api_key = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.api_key.clone())
                    .unwrap_or_default();
                tune_pending_msg = Some((
                    i18n::t("API Key 不能包含空格、引号或特殊符号").to_string(),
                    true,
                ));
            }
            if !cd_max_ok {
                to_save.cache_disk_max_size = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.cache_disk_max_size.clone())
                    .unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((
                        i18n::t("磁盘缓存上限需为正整数（MiB）或 -1，留空为默认").to_string(),
                        true,
                    ));
                }
            }
            if !cd_min_ok {
                to_save.cache_disk_min_tokens = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.cache_disk_min_tokens.clone())
                    .unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((
                        i18n::t("落盘最小 token 数需为非负整数，留空为默认").to_string(),
                        true,
                    ));
                }
            }
            if !rb_ok {
                to_save.reasoning_budget = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.reasoning_budget.clone())
                    .unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((
                        i18n::t("思考预算需为 -1（不限）、0（关闭）或正整数").to_string(),
                        true,
                    ));
                }
            }
            if !spec_n_ok {
                to_save.spec_draft_n_max = self
                    .tune_saved
                    .as_ref()
                    .map(|p| p.spec_draft_n_max.clone())
                    .unwrap_or_default();
                if tune_pending_msg.is_none() {
                    tune_pending_msg = Some((
                        i18n::t("投机最大步数需为正整数（如 4 或 8），留空为默认").to_string(),
                        true,
                    ));
                }
            }
            let prev_saved = self.tune_saved.clone();
            if prev_saved.as_ref() != Some(&to_save) {
                let content = s.read_content();
                let new_content = script::apply_tune(&content, &to_save);
                if new_content != content {
                    match s.write_content(&new_content) {
                        Ok(_) => {
                            if let Some(prev) = prev_saved {
                                if prev.mmproj != to_save.mmproj {
                                    invalidate_file_exists_cache(&prev.mmproj);
                                    invalidate_file_exists_cache(&to_save.mmproj);
                                }
                                if prev.shard != to_save.shard {
                                    invalidate_file_exists_cache(&prev.shard);
                                    invalidate_file_exists_cache(&to_save.shard);
                                }
                                if prev.cache_disk != to_save.cache_disk {
                                    invalidate_file_exists_cache(&prev.cache_disk);
                                    invalidate_file_exists_cache(&to_save.cache_disk);
                                }
                            }
                            let all_ok = ctx_ok
                                && ngl_ok
                                && threads_ok
                                && batch_ok
                                && ubatch_ok
                                && parallel_ok
                                && moe_ok
                                && key_ok
                                && cd_max_ok
                                && cd_min_ok
                                && rb_ok
                                && spec_n_ok
                                && ft_ok
                                && fc_ok
                                && cr_ok
                                && cru_ok
                                && mg_ok;
                            if all_ok {
                                self.tune_params = Some(params_snapshot.clone());
                            }
                            self.tune_saved = Some(to_save);
                            self.clear_tune_autosave_retry();
                            invalidate_script_health_cache(&s.path);
                        }
                        Err(e) => {
                            // 保留 dirty 快照差异，并延迟重试，避免失败时每帧刷盘。
                            self.schedule_tune_autosave_retry(ui.ctx());
                            tune_pending_msg = Some((crate::tf!("保存失败：{}", e), true));
                        }
                    }
                } else {
                    let all_ok = ctx_ok
                        && ngl_ok
                        && threads_ok
                        && batch_ok
                        && ubatch_ok
                        && parallel_ok
                        && moe_ok
                        && key_ok
                        && cd_max_ok
                        && cd_min_ok
                        && rb_ok
                        && spec_n_ok
                        && ft_ok
                        && fc_ok
                        && cr_ok
                        && cru_ok
                        && mg_ok;
                    if all_ok {
                        self.tune_params = Some(params_snapshot.clone());
                    }
                    self.tune_saved = Some(to_save);
                    self.clear_tune_autosave_retry();
                }
            } else {
                self.clear_tune_autosave_retry();
            }
        }
        if let Some((name, tp)) = save_llama_preset {
            let tp = trim_tune(tp);
            let prev_presets = self.model_store.presets.clone();
            self.model_store.upsert_preset(model_store::TunePreset {
                name: name.clone(),
                engine: "llama".to_string(),
                params: script::tune_params_to_model_params(&tp),
            });
            if self.save_models() {
                self.preset_name_buf.clear();
                tune_pending_msg = Some((crate::tf!("已保存自定义预设：{}", name), false));
            } else {
                self.model_store.presets = prev_presets;
            }
        }
        if let Some((mname, tp)) = sync_to_model {
            let tp = trim_tune(tp);
            if !script::valid_api_key(&tp.api_key) {
                tune_pending_msg = Some((
                    i18n::t("API Key 不能包含空格、引号或特殊符号").to_string(),
                    true,
                ));
            } else if let Some(idx) = self
                .model_store
                .models
                .iter()
                .position(|x| x.name == mname)
            {
                let prev_models = self.model_store.models.clone();
                let old_mmproj = self.model_store.models[idx].mmproj.clone();
                let old_shard = self.model_store.models[idx].params.shard.clone();
                let old_cdisk = self.model_store.models[idx].params.cache_disk.clone();
                script::sync_tune_params_to_model(&mut self.model_store.models[idx], &tp);
                let new_mmproj = self.model_store.models[idx].mmproj.clone();
                let new_shard = self.model_store.models[idx].params.shard.clone();
                let new_cdisk = self.model_store.models[idx].params.cache_disk.clone();
                if self.save_models() {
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
                    self.edit_key = None;
                    self.sync_router();
                    tune_pending_msg = Some((crate::tf!("已将参数同步到模型库：{}", mname), false));
                } else {
                    self.model_store.models = prev_models;
                }
            }
        }
        if let Some((msg, err)) = tune_pending_msg {
            self.set_msg(msg, err);
        }

        if do_bench {
            Some(s.clone())
        } else {
            None
        }
    }
}
