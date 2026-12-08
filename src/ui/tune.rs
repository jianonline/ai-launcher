//! 调参标签页：ComfyUI / 模型库 / Strata / llama.cpp。

use crate::*;

/// 带悬浮参数说明（ⓘ）的参数标签：鼠标悬停文字或 ⓘ 图标即可查看详细作用。
fn param_label(ui: &mut egui::Ui, label: &str, tip: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(label).on_hover_text(tip);
        ui.label(egui::RichText::new("ⓘ").weak().size(11.0))
            .on_hover_text(tip);
    });
}

/// 非空自定义视觉文件路径不存在时显示红色告警（走 4 秒 TTL 缓存，避免每帧 stat 磁盘）。
fn mmproj_missing_warn(ui: &mut egui::Ui, path: &str) {
    let p = path.trim();
    if !p.is_empty() && !file_exists_cached(p) {
        ui.colored_label(
            theme::ERR,
            i18n::t("⚠ 视觉文件不存在（可能已被移动或删除）"),
        );
    }
}

/// 非空自定义伴随/分片文件路径不存在时显示红色告警（走 4 秒 TTL 缓存）。
fn companion_missing_warn(ui: &mut egui::Ui, path: &str) {
    let p = path.trim();
    if !p.is_empty() && !file_exists_cached(p) {
        ui.colored_label(
            theme::ERR,
            i18n::t("⚠ 伴随文件不存在（可能已被移动或删除）"),
        );
    }
}

/// 缓存脚本内主模型路径（10 秒 TTL），供 llama.cpp 脚本调优页实时估算显存，避免每帧读盘。
fn script_model_path_cached(s: &ModelScript) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    type ScriptPathCache = HashMap<std::path::PathBuf, (Instant, Option<String>)>;
    static CACHE: OnceLock<Mutex<ScriptPathCache>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    if let Ok(g) = cell.lock() {
        if let Some((at, val)) = g.get(&s.path) {
            if now.duration_since(*at) < Duration::from_secs(10) {
                return val.clone();
            }
        }
    }
    let content = s.read_content();
    let val = script::extract_model_path_in(&content, s.path.parent());
    if let Ok(mut g) = cell.lock() {
        if g.len() > 128 {
            g.retain(|_, (t, _)| now.duration_since(*t) < Duration::from_secs(60));
        }
        g.insert(s.path.clone(), (now, val.clone()));
    }
    val
}

/// 将模型库自定义 llama 预设套用到脚本调参表单（仅覆盖非空文本项与布尔开关，保留脚本原有视觉/分片路径）。
fn apply_model_preset_to_tune(params: &mut TuneParams, p: &model_store::ModelParams) {
    if !p.ctx.trim().is_empty() {
        params.ctx = script::ctx_label_tokens(&p.ctx).unwrap_or_else(|| p.ctx.trim().to_string());
    }
    for (dst, src) in [
        (&mut params.kv, &p.kv),
        (&mut params.fa, &p.fa),
        (&mut params.ngl, &p.ngl),
        (&mut params.threads, &p.threads),
        (&mut params.batch, &p.batch),
        (&mut params.ubatch, &p.ubatch),
        (&mut params.parallel, &p.parallel),
        (&mut params.n_cpu_moe, &p.n_cpu_moe),
        (&mut params.fit, &p.fit),
        (&mut params.fit_target, &p.fit_target),
        (&mut params.fit_ctx, &p.fit_ctx),
        (&mut params.cache_ram, &p.cache_ram),
        (&mut params.cache_reuse, &p.cache_reuse),
        (&mut params.kv_unified, &p.kv_unified),
        (&mut params.context_shift, &p.context_shift),
        (&mut params.split_mode, &p.split_mode),
        (&mut params.main_gpu, &p.main_gpu),
        (&mut params.api_key, &p.api_key),
        (&mut params.think, &p.reasoning),
        (&mut params.reasoning_format, &p.reasoning_format),
        (&mut params.reasoning_budget, &p.reasoning_budget),
        (&mut params.reasoning_effort, &p.reasoning_effort),
        (&mut params.spec_type, &p.spec_type),
        (&mut params.spec_draft_n_max, &p.spec_draft_n_max),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    params.jinja = p.jinja;
    params.no_mmap = p.no_mmap;
    params.mlock = p.mlock;
    params.no_warmup = p.no_warmup;
}

/// 将模型库自定义 Strata 预设套用到脚本启动参数表单（仅覆盖非空文本项与布尔开关）。
fn apply_model_preset_to_strata(
    params: &mut script::StrataTuneParams,
    p: &model_store::ModelParams,
) {
    for (dst, src) in [
        (&mut params.context, &p.ctx),
        (&mut params.parallel, &p.parallel),
        (&mut params.kv, &p.kv),
        (&mut params.drafting, &p.drafting),
        (&mut params.draft, &p.draft),
        (&mut params.draft_vocab, &p.draft_vocab),
        (&mut params.mtp, &p.mtp),
        (&mut params.split_engine, &p.split_engine),
        (&mut params.gpu, &p.gpu),
        (&mut params.idle_unload, &p.idle_unload),
        (&mut params.kv_resident, &p.kv_resident),
        (&mut params.turbo, &p.turbo),
        (&mut params.kv_offload, &p.kv_offload),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    params.no_api_key = p.no_api_key;
    params.lazy_load = p.lazy_load;
    params.fast_kernels = p.fast_kernels;
    params.deterministic = p.deterministic;
    params.kv_prealloc = p.kv_prealloc;
    params.tune_allow_small = p.tune_allow_small;
}

/// 将 llama.cpp 脚本调参表单转为可跨模型复用的自定义预设（剥离视觉与伴随分片路径）。
fn tune_params_to_model_params(p: &TuneParams) -> model_store::ModelParams {
    model_store::ModelParams {
        ctx: p.ctx.trim().to_string(),
        kv: p.kv.trim().to_string(),
        fa: p.fa.trim().to_string(),
        ngl: p.ngl.trim().to_string(),
        threads: p.threads.trim().to_string(),
        batch: p.batch.trim().to_string(),
        ubatch: p.ubatch.trim().to_string(),
        parallel: p.parallel.trim().to_string(),
        n_cpu_moe: p.n_cpu_moe.trim().to_string(),
        fit: p.fit.trim().to_string(),
        fit_target: p.fit_target.trim().to_string(),
        fit_ctx: p.fit_ctx.trim().to_string(),
        cache_ram: p.cache_ram.trim().to_string(),
        cache_reuse: p.cache_reuse.trim().to_string(),
        kv_unified: p.kv_unified.trim().to_string(),
        context_shift: p.context_shift.trim().to_string(),
        split_mode: p.split_mode.trim().to_string(),
        main_gpu: p.main_gpu.trim().to_string(),
        api_key: p.api_key.trim().to_string(),
        reasoning: p.think.trim().to_string(),
        reasoning_format: p.reasoning_format.trim().to_string(),
        reasoning_budget: p.reasoning_budget.trim().to_string(),
        reasoning_effort: p.reasoning_effort.trim().to_string(),
        spec_type: p.spec_type.trim().to_string(),
        spec_draft_n_max: p.spec_draft_n_max.trim().to_string(),
        jinja: p.jinja,
        no_mmap: p.no_mmap,
        mlock: p.mlock,
        no_warmup: p.no_warmup,
        ..Default::default()
    }
}

/// 将 Strata 脚本启动参数表单转为可跨模型复用的自定义预设。
fn strata_params_to_model_params(p: &script::StrataTuneParams) -> model_store::ModelParams {
    model_store::ModelParams {
        ctx: p.context.trim().to_string(),
        parallel: p.parallel.trim().to_string(),
        kv: p.kv.trim().to_string(),
        drafting: p.drafting.trim().to_string(),
        draft: p.draft.trim().to_string(),
        draft_vocab: p.draft_vocab.trim().to_string(),
        mtp: p.mtp.trim().to_string(),
        split_engine: p.split_engine.trim().to_string(),
        gpu: p.gpu.trim().to_string(),
        idle_unload: p.idle_unload.trim().to_string(),
        kv_resident: p.kv_resident.trim().to_string(),
        no_api_key: p.no_api_key,
        lazy_load: p.lazy_load,
        turbo: p.turbo.trim().to_string(),
        fast_kernels: p.fast_kernels,
        deterministic: p.deterministic,
        kv_prealloc: p.kv_prealloc,
        kv_offload: p.kv_offload.trim().to_string(),
        tune_allow_small: p.tune_allow_small,
        ..Default::default()
    }
}

/// 将 llama.cpp 脚本调参表单回写到模型库中的同名/同路径模型条目。
fn sync_tune_params_to_model(entry: &mut model_store::LlamaModel, tp: &TuneParams) {
    for (dst, src) in [
        (&mut entry.params.ctx, &tp.ctx),
        (&mut entry.params.kv, &tp.kv),
        (&mut entry.params.fa, &tp.fa),
        (&mut entry.params.ngl, &tp.ngl),
        (&mut entry.params.threads, &tp.threads),
        (&mut entry.params.batch, &tp.batch),
        (&mut entry.params.ubatch, &tp.ubatch),
        (&mut entry.params.parallel, &tp.parallel),
        (&mut entry.params.n_cpu_moe, &tp.n_cpu_moe),
        (&mut entry.params.fit, &tp.fit),
        (&mut entry.params.fit_target, &tp.fit_target),
        (&mut entry.params.fit_ctx, &tp.fit_ctx),
        (&mut entry.params.cache_ram, &tp.cache_ram),
        (&mut entry.params.cache_reuse, &tp.cache_reuse),
        (&mut entry.params.kv_unified, &tp.kv_unified),
        (&mut entry.params.context_shift, &tp.context_shift),
        (&mut entry.params.split_mode, &tp.split_mode),
        (&mut entry.params.main_gpu, &tp.main_gpu),
        (&mut entry.params.api_key, &tp.api_key),
        (&mut entry.params.reasoning, &tp.think),
        (&mut entry.params.reasoning_format, &tp.reasoning_format),
        (&mut entry.params.reasoning_budget, &tp.reasoning_budget),
        (&mut entry.params.reasoning_effort, &tp.reasoning_effort),
        (&mut entry.params.spec_type, &tp.spec_type),
        (&mut entry.params.spec_draft_n_max, &tp.spec_draft_n_max),
        (&mut entry.params.shard, &tp.shard),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    entry.params.jinja = tp.jinja;
    entry.params.no_mmap = tp.no_mmap;
    entry.params.mlock = tp.mlock;
    entry.params.no_warmup = tp.no_warmup;
    if tp.vision != "off" && !tp.mmproj.trim().is_empty() {
        entry.mmproj = tp.mmproj.trim().to_string();
    }
}

/// 将 Strata 脚本启动参数表单回写到模型库中的匹配模型条目。
fn sync_strata_params_to_model(entry: &mut model_store::LlamaModel, sp: &script::StrataTuneParams) {
    for (dst, src) in [
        (&mut entry.params.ctx, &sp.context),
        (&mut entry.params.parallel, &sp.parallel),
        (&mut entry.params.kv, &sp.kv),
        (&mut entry.params.drafting, &sp.drafting),
        (&mut entry.params.draft, &sp.draft),
        (&mut entry.params.draft_vocab, &sp.draft_vocab),
        (&mut entry.params.mtp, &sp.mtp),
        (&mut entry.params.split_engine, &sp.split_engine),
        (&mut entry.params.gpu, &sp.gpu),
        (&mut entry.params.idle_unload, &sp.idle_unload),
        (&mut entry.params.kv_resident, &sp.kv_resident),
        (&mut entry.params.turbo, &sp.turbo),
        (&mut entry.params.kv_offload, &sp.kv_offload),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    entry.params.no_api_key = sp.no_api_key;
    entry.params.lazy_load = sp.lazy_load;
    entry.params.fast_kernels = sp.fast_kernels;
    entry.params.deterministic = sp.deterministic;
    entry.params.kv_prealloc = sp.kv_prealloc;
    entry.params.tune_allow_small = sp.tune_allow_small;
}

impl App {
    /// 模型库自定义调参预设栏（按引擎过滤）：支持一键套用、删除、将当前参数另存为命名预设。
    /// 返回 true 表示当前 `self.m_edit` 已被套用并需要落盘。
    pub(crate) fn custom_presets_bar(&mut self, ui: &mut egui::Ui, engine: &str) -> bool {
        let list: Vec<(String, model_store::ModelParams)> = self
            .model_store
            .presets
            .iter()
            .filter(|p| p.engine == engine)
            .map(|p| (p.name.clone(), p.params.clone()))
            .collect();
        let mut apply_preset: Option<(String, model_store::ModelParams)> = None;
        let mut del_preset: Option<String> = None;
        let mut save_preset_name: Option<String> = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("自定义预设")).weak());
            for (pname, pparams) in &list {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if ui
                        .small_button(pname)
                        .on_hover_text(i18n::t("点击一键套用该自定义预设（保留当前模型的伴随文件路径）"))
                        .clicked()
                    {
                        apply_preset = Some((pname.clone(), pparams.clone()));
                    }
                    if ui
                        .small_button("×")
                        .on_hover_text(i18n::t("删除此预设"))
                        .clicked()
                    {
                        del_preset = Some(pname.clone());
                    }
                });
            }
            ui.menu_button(i18n::t("存为预设"), |ui| {
                ui.set_min_width(200.0);
                ui.label(egui::RichText::new(i18n::t("将当前参数保存为可复用预设")).weak().size(11.0));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.preset_name_buf)
                        .hint_text(i18n::t("输入预设名称，如 35B-128K"))
                        .desired_width(180.0),
                );
                let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let trimmed = self.preset_name_buf.trim().to_string();
                if ui.add_enabled(!trimmed.is_empty(), egui::Button::new(i18n::t("保存预设"))).clicked()
                    || (enter && !trimmed.is_empty())
                {
                    save_preset_name = Some(trimmed);
                    ui.close_menu();
                }
            });
        });
        if let Some(name) = del_preset {
            if self.model_store.remove_preset(engine, &name) {
                self.save_models();
                self.set_msg(crate::tf!("已删除预设：{}", name), false);
            }
        }
        if let Some(name) = save_preset_name {
            let mut saved_params = self.m_edit.clone();
            // 剥离模型专属伴随文件路径，保证预设跨模型安全复用
            saved_params.shard.clear();
            saved_params.ple_gguf.clear();
            saved_params.ngram.clear();
            self.model_store.upsert_preset(model_store::TunePreset {
                name: name.clone(),
                engine: engine.to_string(),
                params: saved_params,
            });
            self.preset_name_buf.clear();
            if self.save_models() {
                self.set_msg(crate::tf!("已保存自定义预设：{}", name), false);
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
            self.m_edit = pparams;
            self.set_msg(crate::tf!("已套用自定义预设：{}", name), false);
            return true;
        }
        false
    }
    /// 调参页：win11 式表单（开关 + 输入框），默认加载脚本原值，改动标黄。
    /// 返回 Some(脚本) 表示用户点了「一键优化」。
    ///
    /// ComfyUI / SD 的调参页。这些参数由脚本启动时追加到 main.py 启动行，
    /// 原脚本不动（生成 scripts/.lan 下的副本），所以随时能改回来。
    pub(crate) fn comfy_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) -> Option<String> {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| self.comfy_tab_inner(ui, s))
            .inner
    }

    fn comfy_tab_inner(&mut self, ui: &mut egui::Ui, s: &ModelScript) -> Option<String> {
        let skey = script::script_key(s);
        if self.comfy_num.as_deref() != Some(skey.as_str()) {
            self.comfy_num = Some(skey);
            let cur = script::read_meta(&s.path, "@comfy_args").unwrap_or_default();
            self.comfy_edit = script::ComfyParams::from_args(&cur);
        }
        let p = self.comfy_edit.clone();

        ui.label(
            egui::RichText::new(i18n::t(
                "ComfyUI 自己的启动优化参数（切到 --help 里实际存在的那些）。留「默认」= 不加参数；保存后下次启动生效，原脚本不会被改动。",
            ))
            .weak(),
        );
        ui.add_space(6.0);

        egui::Grid::new("comfy_grid")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label(i18n::t("显存模式"));
                egui::ComboBox::from_id_salt("cvram")
                    .selected_text(if p.vram.is_empty() {
                        i18n::t("默认（自动）")
                    } else {
                        p.vram.as_str()
                    })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.vram, String::new(), i18n::t("默认（自动）"));
                        ui.selectable_value(&mut self.comfy_edit.vram, "highvram".into(), i18n::t("--highvram 全进显存"));
                        ui.selectable_value(&mut self.comfy_edit.vram, "lowvram".into(), i18n::t("--lowvram 省显存"));
                        ui.selectable_value(&mut self.comfy_edit.vram, "novram".into(), i18n::t("--novram 几乎全放内存"));
                        ui.selectable_value(&mut self.comfy_edit.vram, "gpu-only".into(), i18n::t("--gpu-only 只留 GPU"));
                        ui.selectable_value(&mut self.comfy_edit.vram, "cpu".into(), i18n::t("--cpu 纯 CPU"));
                    });
                ui.end_row();

                ui.label(i18n::t("预留显存(G)"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.comfy_edit.reserve)
                        .hint_text(i18n::t("空=默认，例如 1.5"))
                        .desired_width(120.0),
                );
                ui.end_row();

                ui.label("Attention");
                egui::ComboBox::from_id_salt("cattn")
                    .selected_text(if p.attention.is_empty() {
                        i18n::t("默认")
                    } else {
                        p.attention.as_str()
                    })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.attention, String::new(), i18n::t("默认"));
                        ui.selectable_value(&mut self.comfy_edit.attention, "pytorch".into(), "--use-pytorch-cross-attention");
                        ui.selectable_value(&mut self.comfy_edit.attention, "sage".into(), i18n::t("--use-sage-attention（快）"));
                        ui.selectable_value(&mut self.comfy_edit.attention, "flash".into(), "--use-flash-attention");
                        ui.selectable_value(&mut self.comfy_edit.attention, "split".into(), "--use-split-cross-attention");
                        ui.selectable_value(&mut self.comfy_edit.attention, "quad".into(), "--use-quad-cross-attention");
                        ui.selectable_value(&mut self.comfy_edit.attention, "ck".into(), "--use-ck-attention");
                    });
                ui.end_row();

                ui.label(i18n::t("内存缓存"));
                egui::ComboBox::from_id_salt("ccache")
                    .selected_text(match p.cache.as_str() {
                        "ram" => "--cache-ram",
                        "none" => "--cache-none",
                        "high" => "--high-ram",
                        "classic" => "--cache-classic",
                        _ => i18n::t("默认"),
                    })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.cache, String::new(), i18n::t("默认"));
                        ui.selectable_value(&mut self.comfy_edit.cache, "ram".into(), "--cache-ram");
                        ui.selectable_value(&mut self.comfy_edit.cache, "high".into(), "--high-ram");
                        ui.selectable_value(&mut self.comfy_edit.cache, "none".into(), i18n::t("--cache-none（最省内存）"));
                        ui.selectable_value(&mut self.comfy_edit.cache, "classic".into(), "--cache-classic");
                    });
                ui.end_row();

                ui.label(i18n::t("VAE 精度"));
                egui::ComboBox::from_id_salt("cvae")
                    .selected_text(if p.vae.is_empty() {
                        i18n::t("默认")
                    } else {
                        p.vae.as_str()
                    })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.vae, String::new(), i18n::t("默认"));
                        ui.selectable_value(&mut self.comfy_edit.vae, "fp16".into(), i18n::t("--fp16-vae（省显存）"));
                        ui.selectable_value(&mut self.comfy_edit.vae, "bf16".into(), "--bf16-vae");
                        ui.selectable_value(&mut self.comfy_edit.vae, "fp32".into(), i18n::t("--fp32-vae（质量优先）"));
                        ui.selectable_value(&mut self.comfy_edit.vae, "cpu".into(), "--cpu-vae");
                    });
                ui.end_row();

                ui.label(i18n::t("采样预览"));
                egui::ComboBox::from_id_salt("cprev")
                    .selected_text(if p.preview.is_empty() {
                        i18n::t("默认")
                    } else {
                        p.preview.as_str()
                    })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.preview, String::new(), i18n::t("默认"));
                        ui.selectable_value(&mut self.comfy_edit.preview, "none".into(), "--preview-method none");
                        ui.selectable_value(&mut self.comfy_edit.preview, "auto".into(), "--preview-method auto");
                        ui.selectable_value(&mut self.comfy_edit.preview, "latent2rgb".into(), "--preview-method latent2rgb");
                        ui.selectable_value(&mut self.comfy_edit.preview, "taesd".into(), "--preview-method taesd");
                    });
                ui.end_row();

                ui.label("CUDA malloc");
                egui::ComboBox::from_id_salt("cmalloc")
                    .selected_text(match p.cuda_malloc.as_str() {
                        "on" => "--cuda-malloc",
                        "off" => "--disable-cuda-malloc",
                        _ => i18n::t("默认"),
                    })
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.comfy_edit.cuda_malloc, String::new(), i18n::t("默认"));
                        ui.selectable_value(&mut self.comfy_edit.cuda_malloc, "on".into(), "--cuda-malloc");
                        ui.selectable_value(&mut self.comfy_edit.cuda_malloc, "off".into(), "--disable-cuda-malloc");
                    });
                ui.end_row();

                ui.label(i18n::t("其他开关"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.comfy_edit.fast, "--fast");
                    ui.checkbox(&mut self.comfy_edit.no_smart_memory, "--disable-smart-memory");
                    ui.checkbox(&mut self.comfy_edit.async_offload, "--async-offload");
                    ui.checkbox(&mut self.comfy_edit.no_auto_launch, "--disable-auto-launch");
                });
                ui.end_row();

                ui.label(i18n::t("额外参数"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.comfy_edit.extra)
                        .hint_text(i18n::t("原样追加，例如 --fp8_e4m3fn-unet --enable-triton-backend"))
                        .desired_width(ui.available_width().clamp(180.0, 430.0)),
                );
                ui.end_row();
            });

        let args = self.comfy_edit.to_args();
        ui.add_space(8.0);
        ui.label(egui::RichText::new(i18n::t("将要追加到启动行：")).weak());
        ui.label(
            egui::RichText::new(if args.is_empty() {
                i18n::t("（无参数，按原脚本启动）").to_string()
            } else {
                args.clone()
            })
            .monospace()
            .color(egui::Color32::from_rgb(80, 160, 220)),
        );
        ui.add_space(8.0);
        let mut out: Option<String> = None;
        ui.horizontal(|ui| {
            if ui.button(i18n::t("保存参数")).clicked() {
                out = Some(args.clone());
            }
            if ui.button(i18n::t("清空")).clicked() {
                self.comfy_edit = script::ComfyParams::default();
                out = Some(String::new());
            }
            ui.label(egui::RichText::new(i18n::t("保存后需要重新启动该脚本才生效")).weak());
        });

        // ---- 工作流：选中一个就生成独立启动项 ----
        ui.add_space(10.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("工作流")).strong());
        ui.label(
            egui::RichText::new(i18n::t(
                "选一个工作流生成独立条目：启动它就是启动 ComfyUI，并在浏览器里直接打开这个工作流。",
            ))
            .weak()
            .size(11.0),
        );
        let root = self.config.comfy_path.clone();
        if self.comfy_wf_root != root {
            self.comfy_wf_root = root.clone();
            self.comfy_wf = script::list_comfy_workflows(&root);
            self.comfy_wf_sel = 0;
        }
        ui.horizontal(|ui| {
            if ui.button(i18n::t("扫描工作流")).clicked() {
                self.comfy_wf = script::list_comfy_workflows(&self.config.comfy_path);
                self.comfy_wf_sel = 0;
            }
            let cur = self
                .comfy_wf
                .get(self.comfy_wf_sel)
                .map(|w| w.name.clone())
                .unwrap_or_else(|| {
                    if self.config.comfy_path.trim().is_empty() {
                        i18n::t("（先在设置里填 ComfyUI 目录）").to_string()
                    } else {
                        i18n::t("（没扫到工作流）").to_string()
                    }
                });
            egui::ComboBox::from_id_salt("comfy_wf_sel")
                .selected_text(cur)
                .width((ui.available_width() - 180.0).clamp(160.0, 380.0))
                .show_ui(ui, |ui| {
                    let n = self.comfy_wf.len();
                    for i in 0..n {
                        let name = self.comfy_wf[i].name.clone();
                        ui.selectable_value(&mut self.comfy_wf_sel, i, name);
                    }
                });
            let picked = self.comfy_wf.get(self.comfy_wf_sel).cloned();
            let can = picked.is_some();
            if ui
                .add_enabled(can, egui::Button::new(i18n::t("生成为启动项")))
                .clicked()
            {
                if let Some(w) = picked {
                    match script::make_workflow_script(s, &w.file, &w.name, &self.scripts) {
                        Ok(path) => {
                            let fname = path
                                .file_name()
                                .and_then(|x| x.to_str())
                                .unwrap_or("")
                                .to_string();
                            self.set_msg(
                                crate::tf!("已生成启动项：{}（启动后自动打开该工作流）", fname),
                                false,
                            );
                            self.refresh();
                        }
                        Err(e) => self.set_msg(crate::tf!("生成失败：{}", e), true),
                    }
                }
            }
        });
        if !self.comfy_wf.is_empty() {
            ui.label(
                egui::RichText::new(crate::tf!("共扫到 {} 个工作流", self.comfy_wf.len()))
                    .weak()
                    .size(11.0),
            );
        }
        out
    }

    /// Strata 调参页。
    ///
    /// 包的是 strata 自带的 `strata tune auto <模型>`：它自己测量本机、
    /// 逐轮试单参数改动、只保留超过噪声的收益，最后存成 preset，之后每次
    /// 启动自动应用。quick 约 20 分钟，thorough 最多 2 小时。
    /// 模型库条目的调参页：按引擎切换可用参数。
    ///
    /// llama.cpp 那边参数多（ctx/ngl/fa/threads/batch/parallel + 额外参数），还有自动调优；
    /// Strata 那边这几项它自己都不管，只认 context / kv / parallel，调参也只能靠启动时附带。
    pub(crate) fn model_tune_tab(&mut self, ui: &mut egui::Ui, m: &model_store::LlamaModel) {
        let eng = script::resolve_engine(m);
        ui.label(
            egui::RichText::new(crate::tf!("{} · 调参", m.name))
                .size(17.0)
                .strong(),
        );
        let eng_label = if eng == "strata" { "Strata" } else { "llama.cpp" };
        ui.label(
            egui::RichText::new(crate::tf!("当前引擎：{}", eng_label))
                .weak()
                .size(12.0),
        );
        ui.add_space(10.0);

        if eng == "strata" {
            egui::ScrollArea::vertical()
                .id_salt("strata_model_tune_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(i18n::t(
                            "Strata 自己分配显存与专家路由，无需调 ngl / fa / 批大小；支持新版 Strata 全部启动参数与加速开关。",
                        ))
                        .weak()
                        .size(12.0),
                    );
                    ui.add_space(8.0);

                    // 与详情页共用 self.m_edit 跨帧缓冲，消除切页回写旧值与文本框逐帧重置
                    let mkey = format!("m:{}", m.name);
                    if self.edit_key.as_deref() != Some(mkey.as_str()) {
                        self.edit_key = Some(mkey);
                        self.edit_path = m.path.clone();
                        self.edit_mmproj = m.mmproj.clone();
                        self.edit_port = if m.port.is_empty() {
                            script::model_default_port(m).to_string()
                        } else {
                            m.port.clone()
                        };
                        self.edit_note = m.note.clone();
                        self.m_edit = m.params.clone();
                    }
                    let mut dirty = false;
                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);

                    // 常用场景一键预设
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("场景预设")).weak());
                        if ui
                            .small_button(i18n::t("超长上下文省显存"))
                            .on_hover_text(i18n::t("256k 上下文 + q4_0 KV + KV 自动卸载 + 单并发"))
                            .clicked()
                        {
                            self.m_edit.ctx = "256k".to_string();
                            self.m_edit.kv = "q4_0".to_string();
                            self.m_edit.kv_offload = "auto".to_string();
                            self.m_edit.parallel = "1".to_string();
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("代码 / 速度优先"))
                            .on_hover_text(i18n::t("128k 上下文 + int8 KV + 自动预测草稿 + --turbo + 单并发"))
                            .clicked()
                        {
                            self.m_edit.ctx = "128k".to_string();
                            self.m_edit.kv = "int8".to_string();
                            self.m_edit.drafting = "auto".to_string();
                            self.m_edit.turbo = "turbo".to_string();
                            self.m_edit.parallel = "1".to_string();
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("Qwen4-35B 推荐"))
                            .on_hover_text(i18n::t("64k 上下文 + int8 KV + 阿里官方新版 MTP 草稿 + 单并发"))
                            .clicked()
                        {
                            self.m_edit.ctx = "64k".to_string();
                            self.m_edit.kv = "int8".to_string();
                            self.m_edit.drafting = "mtp".to_string();
                            self.m_edit.parallel = "1".to_string();
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("Qwen4 DFlash2 加速"))
                            .on_hover_text(i18n::t("Strata 0.2.29+ 可选 DFlash2 投机采样器（RTX 20+ 约占 0.8GB）：64k + int8 KV + dflash2"))
                            .clicked()
                        {
                            self.m_edit.ctx = "64k".to_string();
                            self.m_edit.kv = "int8".to_string();
                            self.m_edit.drafting = "dflash2".to_string();
                            self.m_edit.parallel = "1".to_string();
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("多并发服务"))
                            .on_hover_text(i18n::t("64k 上下文 + int8 KV + 4 并行槽 + KV 自动卸载"))
                            .clicked()
                        {
                            self.m_edit.ctx = "64k".to_string();
                            self.m_edit.kv = "int8".to_string();
                            self.m_edit.parallel = "4".to_string();
                            self.m_edit.kv_offload = "auto".to_string();
                            dirty = true;
                        }
                    });
                    if self.custom_presets_bar(ui, "strata") {
                        dirty = true;
                    }
                    ui.add_space(4.0);

                    // 实时显存预估（GGUF 精确估算，.strata 使用权重 + 经验 KV 估算）
                    {
                        let eff_sz = model_file_status_cached(ui.ctx(), &m.path)
                            .map(|(_, sz)| sz)
                            .filter(|&sz| sz > 0)
                            .unwrap_or(m.file_size);
                        if eff_sz > 0 {
                            let meta_opt = gguf_meta_cached(ui.ctx(), &m.path);
                            let (kv_per_tok, default_ctx) = if let Some(ref meta) = meta_opt {
                                let k = meta.kv_bytes_per_token();
                                let dc = if meta.context_length > 0 {
                                    meta.context_length.min(32768)
                                } else {
                                    32768
                                };
                                (if k > 0 { k } else { 131_072 }, dc)
                            } else {
                                (131_072u64, 65536u64)
                            };
                            let ctx_tokens = script::ctx_label_tokens(&self.m_edit.ctx)
                                .and_then(|s| s.parse::<u64>().ok())
                                .filter(|&v| v > 0)
                                .unwrap_or(default_ctx);
                            let parallel = self
                                .m_edit
                                .parallel
                                .trim()
                                .parse::<u64>()
                                .unwrap_or(1)
                                .max(1);
                            let kv_eff = if self.m_edit.kv.trim().is_empty() {
                                "int8"
                            } else {
                                self.m_edit.kv.trim()
                            };
                            let comp_sz = file_size_cached(&self.edit_mmproj)
                                .saturating_add(file_size_cached(&self.m_edit.ple_gguf))
                                .saturating_add(file_size_cached(&self.m_edit.ngram));
                            let (w_b, kv_b, tot_b) = script::estimate_vram_usage(
                                eff_sz.saturating_add(comp_sz),
                                kv_per_tok,
                                ctx_tokens,
                                kv_eff,
                                parallel,
                                false,
                            );
                            let tot_gb = tot_b as f64 / (1024.0 * 1024.0 * 1024.0);
                            let th = theme::Theme::from_ctx(ui.ctx());
                            let total_vram_gb = super::library::parse_total_vram_gb(&self.status.vram);
                            let color = if let Some(vgb) = total_vram_gb {
                                let budget = vgb * if cfg!(target_os = "macos") { 0.75 } else { 0.92 };
                                if tot_gb <= budget * 0.90 {
                                    egui::Color32::from_rgb(70, 200, 120)
                                } else if tot_gb <= budget * 1.25 {
                                    egui::Color32::from_rgb(230, 180, 60)
                                } else {
                                    theme::ERR
                                }
                            } else {
                                th.text
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(i18n::t("实时显存预估")).weak().size(11.5));
                                let est_txt = if let Some(vgb) = total_vram_gb {
                                    crate::tf!(
                                        "约 {} / 本机 {} GB（权重 {} + KV {} · ctx {} · {}）",
                                        fmt_bytes(tot_b),
                                        format!("{:.1}", vgb),
                                        fmt_bytes(w_b),
                                        fmt_bytes(kv_b),
                                        ctx_tokens,
                                        kv_eff
                                    )
                                } else {
                                    crate::tf!(
                                        "约 {}（权重 {} + KV {} · ctx {} · {}）",
                                        fmt_bytes(tot_b),
                                        fmt_bytes(w_b),
                                        fmt_bytes(kv_b),
                                        ctx_tokens,
                                        kv_eff
                                    )
                                };
                                ui.label(egui::RichText::new(est_txt).size(11.5).color(color));
                            });
                            ui.add_space(4.0);
                        }
                    }

                    // 上下文
                    ui.horizontal(|ui| {
                        param_label(
                            ui,
                            i18n::t("上下文"),
                            i18n::t("单次对话可容纳的最大上下文长度（token 数），越长越占显存；支持 32k~512k 或直接填数字"),
                        );
                        for v in ["32k", "64k", "128k", "256k", "512k"] {
                            let sel = self.m_edit.ctx.trim().eq_ignore_ascii_case(v);
                            if theme::pill(ui, v, sel).clicked() {
                                self.m_edit.ctx = v.to_string();
                                dirty = true;
                            }
                        }
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.m_edit.ctx)
                                .desired_width(90.0)
                                .hint_text("128k"),
                        );
                        if resp.lost_focus() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            dirty = true;
                        }
                        ui.label(egui::RichText::new(i18n::t("可填 128k 或数字")).weak().size(11.0));
                    });

                    // KV 缓存类型（含 fp8 / k8v8；留空交由引擎按模型自动选优）
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(i18n::t("KV 缓存")).weak());
                        for (val, lbl) in [
                            ("", i18n::t("引擎默认")),
                            ("int8", "int8"),
                            ("q4_0", "q4_0"),
                            ("k8v4", "k8v4"),
                            ("fp8", "fp8"),
                            ("k8v8", "k8v8"),
                            ("fp16", "fp16"),
                        ] {
                            let sel = if val.is_empty() {
                                self.m_edit.kv.trim().is_empty()
                            } else {
                                self.m_edit.kv.trim().eq_ignore_ascii_case(val)
                            };
                            if theme::pill(ui, lbl, sel).clicked() {
                                self.m_edit.kv = val.to_string();
                                dirty = true;
                            }
                        }
                    });
                    ui.label(
                        egui::RichText::new(i18n::t(
                            "留空=引擎默认（Qwen 默认 int8，Inkling N 卡默认 fp8）；fp16 精度最高但 KV 占一倍",
                        ))
                        .weak()
                        .size(11.0),
                    );

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(i18n::t("并行槽")).weak());
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.m_edit.parallel)
                                .desired_width(70.0)
                                .hint_text(i18n::t("自动")),
                        );
                        if resp.lost_focus() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            dirty = true;
                        }
                        for v in ["", "1", "2", "4", "8", "16", "32", "64"] {
                            let lbl = if v.is_empty() { i18n::t("自动") } else { v };
                            if theme::pill(ui, lbl, self.m_edit.parallel.trim() == v).clicked() {
                                self.m_edit.parallel = v.to_string();
                                dirty = true;
                            }
                        }
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(i18n::t("视觉")).weak());
                        for (val, lbl) in [
                            ("", i18n::t("自动（推荐）")),
                            ("on", i18n::t("开启")),
                            ("gpu", "GPU"),
                            ("cpu", "CPU"),
                            ("off", i18n::t("关闭")),
                        ] {
                            let sel = if val.is_empty() {
                                self.m_edit.vision.trim().is_empty() || self.m_edit.vision.trim() == "auto"
                            } else {
                                self.m_edit.vision.trim() == val
                            };
                            if theme::pill(ui, lbl, sel).clicked() {
                                self.m_edit.vision = val.to_string();
                                dirty = true;
                            }
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(i18n::t("草稿与多卡 / KV 策略")).strong());
                    ui.add_space(4.0);
                    let mut pick_strata_comp: Option<u8> = None;
                    egui::Grid::new("strata_model_adv_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            param_label(
                                ui,
                                i18n::t("预测草稿 (--drafting)"),
                                i18n::t("投机解码策略：用轻量草稿头/MTP 预先猜测后续 token 再并行校验，无损提升解码速度"),
                            );
                            let draft_lbl = match self.m_edit.drafting.as_str() {
                                "auto" => i18n::t("自动（MTP/DFlash2）"),
                                "dflash2" => i18n::t("DFlash2"),
                                "mtp" => i18n::t("MTP"),
                                "dfly" => "Dfly (Hy4)",
                                "off" => i18n::t("关闭"),
                                _ => i18n::t("引擎默认"),
                            };
                            egui::ComboBox::from_id_salt("sm_drafting")
                                .selected_text(draft_lbl)
                                .show_ui(ui, |ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("auto", i18n::t("自动（MTP/DFlash2）")),
                                        ("dflash2", i18n::t("DFlash2")),
                                        ("mtp", i18n::t("MTP")),
                                        ("dfly", "Dfly (Hy4)"),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if ui.selectable_value(&mut self.m_edit.drafting, v.to_string(), l).changed() {
                                            dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("Inkling 草稿 (--draft)"),
                                i18n::t("控制 Inkling-2-Mini 的 DFlash 2 投机草稿开关；关闭可省少量显存"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("on", i18n::t("强制开启")),
                                    ("off", i18n::t("关闭")),
                                ] {
                                    if theme::pill(ui, l, self.m_edit.draft == v).clicked() {
                                        self.m_edit.draft = v.to_string();
                                        dirty = true;
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("草稿词表 (--draft-vocab)"),
                                i18n::t("按语言习惯选择草稿高频词表子集（cjk 适合中英混合，en 适合英文与代码），提高命中率"),
                            );
                            let vocab_lbl = if self.m_edit.draft_vocab.is_empty() {
                                i18n::t("引擎默认")
                            } else {
                                self.m_edit.draft_vocab.as_str()
                            };
                            egui::ComboBox::from_id_salt("sm_vocab")
                                .selected_text(vocab_lbl)
                                .show_ui(ui, |ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("cjk", i18n::t("cjk（中日韩+英文）")),
                                        ("en", i18n::t("en（英文/代码）")),
                                        ("cyrillic", "cyrillic"),
                                        ("fr", "fr"),
                                        ("latin", "latin"),
                                        ("arabic", "arabic"),
                                    ] {
                                        if ui.selectable_value(&mut self.m_edit.draft_vocab, v.to_string(), l).changed() {
                                            dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("MTP 层 (--mtp)"),
                                i18n::t("Multi-Token Prediction 多步预测层：开启可加速解码，关闭可释放部分显存"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("on", i18n::t("开启")),
                                    ("off", i18n::t("关闭（省显存）")),
                                ] {
                                    if theme::pill(ui, l, self.m_edit.mtp == v).clicked() {
                                        self.m_edit.mtp = v.to_string();
                                        dirty = true;
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("多卡切分 (--split-engine)"),
                                i18n::t("多张显卡时自动将模型层切分到不同 GPU 协同推理"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("auto", i18n::t("自动")),
                                    ("on", i18n::t("开启")),
                                    ("off", i18n::t("关闭")),
                                ] {
                                    if theme::pill(ui, l, self.m_edit.split_engine == v).clicked() {
                                        self.m_edit.split_engine = v.to_string();
                                        dirty = true;
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("GPU 设备 (--gpu)"),
                                i18n::t("指定使用的显卡序号（如 0 或 0,1），留空由引擎自动选择"),
                            );
                            ui.horizontal(|ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.gpu)
                                        .desired_width(100.0)
                                        .hint_text(i18n::t("如 0 或 0,1")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                ui.label(egui::RichText::new(i18n::t("留空=自动选择显卡")).weak().size(11.0));
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("KV 卸载 (--set kv-offload)"),
                                i18n::t("显存不足时将部分 KV Cache 卸载到系统内存，防止超长上下文 OOM"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("auto", i18n::t("自动")),
                                    ("on", i18n::t("开启")),
                                    ("off", i18n::t("关闭（纯显存）")),
                                ] {
                                    if theme::pill(ui, l, self.m_edit.kv_offload == v).clicked() {
                                        self.m_edit.kv_offload = v.to_string();
                                        dirty = true;
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("流式 KV 常驻 (kv-resident)"),
                                i18n::t("超长上下文时固定常驻显存的 KV token 数（如 32768），其余流式放内存"),
                            );
                            ui.horizontal(|ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.kv_resident)
                                        .desired_width(100.0)
                                        .hint_text(i18n::t("如 32768")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                ui.label(egui::RichText::new(i18n::t("超长上下文时显存保留 token 数，其余流式放内存")).weak().size(11.0));
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("空闲自动卸载 (idle-unload)"),
                                i18n::t("连续空闲达到指定分钟数后自动释放显存，下次请求时自动重载"),
                            );
                            ui.horizontal(|ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.idle_unload)
                                        .desired_width(90.0)
                                        .hint_text(i18n::t("分钟，如 60")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                ui.label(egui::RichText::new(i18n::t("空闲超时自动释放显存；留空=常驻")).weak().size(11.0));
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("PLE 权重 (--ple-gguf)"),
                                i18n::t("Qwen4 Per-Layer Embeddings 伴随权重文件（*-PLE-*.gguf），直启 Strata 时自动附带"),
                            );
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.ple_gguf)
                                            .desired_width((ui.available_width() - 140.0).clamp(150.0, 320.0))
                                            .hint_text(i18n::t("可选，*-PLE-*.gguf 路径")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                        pick_strata_comp = Some(0);
                                    }
                                    if !self.m_edit.ple_gguf.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                                        self.m_edit.ple_gguf.clear();
                                        dirty = true;
                                    }
                                });
                                companion_missing_warn(ui, &self.m_edit.ple_gguf);
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("N-gram 权重 (--ngram)"),
                                i18n::t("Qwen4 N-gram 词表/加速权重文件（*-ngram* / *-ngrm*），直启 Strata 时自动附带"),
                            );
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.ngram)
                                            .desired_width((ui.available_width() - 140.0).clamp(150.0, 320.0))
                                            .hint_text(i18n::t("可选，*-ngram* / *-ngrm* 路径")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                        pick_strata_comp = Some(1);
                                    }
                                    if !self.m_edit.ngram.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                                        self.m_edit.ngram.clear();
                                        dirty = true;
                                    }
                                });
                                companion_missing_warn(ui, &self.m_edit.ngram);
                            });
                            ui.end_row();

                            ui.label("API Key (--api-key)");
                            ui.horizontal(|ui| {
                                let r = ui.add_enabled(
                                    !self.m_edit.no_api_key,
                                    egui::TextEdit::singleline(&mut self.m_edit.api_key)
                                        .password(true)
                                        .desired_width(180.0)
                                        .hint_text(i18n::t("留空 = strata 自动生成")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                if ui.checkbox(&mut self.m_edit.no_api_key, "--no-api-key").changed() {
                                    dirty = true;
                                }
                            });
                            ui.end_row();
                        });
                    if let Some(field) = pick_strata_comp {
                        let model_name = m.name.clone();
                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedModelCompanion {
                            model_name,
                            field,
                            path: pick_mmproj_file(),
                        });
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(i18n::t("新引擎加速与实验开关")).strong());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(i18n::t("专家剪枝加速")).weak());
                        for (v, l) in [
                            ("", i18n::t("关闭（精确）")),
                            ("turbo", "--turbo (~3%)"),
                            ("turbo-max", "--turbo-max (~16%)"),
                        ] {
                            if theme::pill(ui, l, self.m_edit.turbo == v).clicked() {
                                self.m_edit.turbo = v.to_string();
                                dirty = true;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .checkbox(&mut self.m_edit.fast_kernels, i18n::t("--fast-kernels（R9700 快速核）"))
                            .on_hover_text(i18n::t(
                                "Inkling-2-Mini 在 Radeon AI PRO R9700 上启用整套快速核（解码提速 23%~55%，回答措辞略有差异）",
                            ))
                            .changed()
                        {
                            dirty = true;
                        }
                        if ui
                            .checkbox(&mut self.m_edit.deterministic, i18n::t("--deterministic（Qwen 确定性输出）"))
                            .on_hover_text(i18n::t(
                                "Qwen 在 NVIDIA/AMD 上同提示词每次给出完全一致的回答（略降速约 2%~3%）",
                            ))
                            .changed()
                        {
                            dirty = true;
                        }
                        if ui
                            .checkbox(&mut self.m_edit.kv_prealloc, i18n::t("KV 预分配 (STRATA_INK_KV_PREALLOC)"))
                            .on_hover_text(i18n::t(
                                "NVIDIA 单槽启动时一次性映射全部上下文 KV 显存，避免推理途中虚拟内存动态扩容",
                            ))
                            .changed()
                        {
                            dirty = true;
                        }
                        if ui
                            .checkbox(&mut self.m_edit.lazy_load, i18n::t("按需延迟加载 (lazy-load)"))
                            .on_hover_text(i18n::t(
                                "仅启动 HTTP 接口，收到首个推理请求时再加载模型权重与视觉编码器",
                            ))
                            .changed()
                        {
                            dirty = true;
                        }
                        if ui
                            .checkbox(&mut self.m_edit.tune_allow_small, i18n::t("--tune-allow-small（调参含微变项）"))
                            .on_hover_text(i18n::t(
                                "启用启动调参时允许尝试可能轻微改变措辞的加速参数",
                            ))
                            .changed()
                        {
                            dirty = true;
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(i18n::t("启动时调参")).weak());
                    ui.horizontal(|ui| {
                        let cur = if self.m_edit.tune.trim().is_empty() {
                            "skip".to_string()
                        } else {
                            self.m_edit.tune.clone()
                        };
                        for (v, label) in [
                            ("skip", i18n::t("不调参（最快启动）")),
                            ("quick", i18n::t("quick（首次启动约 20 分钟）")),
                            ("thorough", i18n::t("thorough（最多 2 小时，更准）")),
                        ] {
                            if theme::pill(ui, label, cur == v).clicked() {
                                self.m_edit.tune = v.to_string();
                                dirty = true;
                            }
                        }
                    });
                    ui.label(
                        egui::RichText::new(i18n::t(
                            "Strata 没有独立调参命令，它是启动时顺手测的：选 quick 后第一次启动会测一轮并存成 preset，之后启动直接套用。",
                        ))
                        .weak()
                        .size(11.0),
                    );

                    ui.add_space(12.0);
                    let save_clicked = ui.button(i18n::t("保存参数")).clicked();
                    if save_clicked || dirty {
                        let trimmed_key = self.m_edit.api_key.trim().to_string();
                        if !script::valid_api_key(&trimmed_key) {
                            self.m_edit.api_key = m.params.api_key.clone();
                            self.set_msg(i18n::t("API Key 不能包含空格、引号或特殊符号"), true);
                        } else {
                            self.m_edit.ctx = self.m_edit.ctx.trim().to_string();
                            self.m_edit.parallel = self.m_edit.parallel.trim().to_string();
                            self.m_edit.gpu = self.m_edit.gpu.trim().to_string();
                            self.m_edit.idle_unload = self.m_edit.idle_unload.trim().to_string();
                            self.m_edit.kv_resident = self.m_edit.kv_resident.trim().to_string();
                            self.m_edit.ple_gguf = self.m_edit.ple_gguf.trim().to_string();
                            self.m_edit.ngram = self.m_edit.ngram.trim().to_string();
                            self.m_edit.api_key = trimmed_key;
                            if let Some(entry) =
                                self.model_store.models.iter_mut().find(|x| x.name == m.name)
                            {
                                entry.params = self.m_edit.clone();
                            }
                            if self.save_models() && save_clicked {
                                self.set_msg(crate::tf!("已保存 {} 的 Strata 参数", m.name), false);
                            }
                        }
                    }
                });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("llama_model_tune_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(i18n::t(
                            "支持最新版 llama-server 常用参数与加速开关；留空表示交由引擎默认决定，保存后下次启动生效。",
                        ))
                        .weak()
                        .size(12.0),
                    );
                    ui.add_space(8.0);

                    // 复用 self.m_edit 作为跨帧缓冲：文本输入只在失焦/回车/点保存时落盘，并与「详情」页天然同步。
                    let mkey = format!("m:{}", m.name);
                    if self.edit_key.as_deref() != Some(mkey.as_str()) {
                        self.edit_key = Some(mkey);
                        self.edit_path = m.path.clone();
                        self.edit_mmproj = m.mmproj.clone();
                        self.edit_port = if m.port.is_empty() {
                            script::model_default_port(m).to_string()
                        } else {
                            m.port.clone()
                        };
                        self.edit_note = m.note.clone();
                        self.m_edit = m.params.clone();
                    }
                    let mut dirty = false;
                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("场景预设")).weak());
                        if ui
                            .small_button(i18n::t("超长上下文省显存"))
                            .on_hover_text(i18n::t("q4_0 KV + FlashAttn + 显存自适应 + 上下文滚动 + 单并发"))
                            .clicked()
                        {
                            self.m_edit.kv = "q4_0".to_string();
                            self.m_edit.fa = "on".to_string();
                            self.m_edit.fit = "on".to_string();
                            self.m_edit.context_shift = "on".to_string();
                            self.m_edit.parallel = "1".to_string();
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("代码 / 思考优先"))
                            .on_hover_text(i18n::t("q8_0 KV + FlashAttn + 开启思考(deepseek) + Jinja + 缓存复用 256"))
                            .clicked()
                        {
                            self.m_edit.kv = "q8_0".to_string();
                            self.m_edit.fa = "on".to_string();
                            self.m_edit.reasoning = "on".to_string();
                            self.m_edit.reasoning_format = "deepseek".to_string();
                            self.m_edit.jinja = true;
                            self.m_edit.cache_reuse = "256".to_string();
                            self.m_edit.parallel = "1".to_string();
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("Qwen4 / 3.5 推荐"))
                            .on_hover_text(i18n::t("64k 上下文 + q8_0 KV + FlashAttn + Jinja + deepseek 思考格式 + 缓存复用 256 + 单并发"))
                            .clicked()
                        {
                            if self.m_edit.ctx.trim().is_empty() {
                                self.m_edit.ctx = "65536".to_string();
                            }
                            self.m_edit.kv = "q8_0".to_string();
                            self.m_edit.fa = "on".to_string();
                            self.m_edit.reasoning = "on".to_string();
                            self.m_edit.reasoning_format = "deepseek".to_string();
                            self.m_edit.jinja = true;
                            self.m_edit.cache_reuse = "256".to_string();
                            self.m_edit.parallel = "1".to_string();
                            dirty = true;
                        }
                        if ui
                            .small_button(i18n::t("多并发服务"))
                            .on_hover_text(i18n::t("q8_0 KV + FlashAttn + 统一共享 KV + 4 并发 + 8G Prompt 缓存"))
                            .clicked()
                        {
                            self.m_edit.kv = "q8_0".to_string();
                            self.m_edit.fa = "on".to_string();
                            self.m_edit.kv_unified = "on".to_string();
                            self.m_edit.parallel = "4".to_string();
                            self.m_edit.cache_ram = "8192".to_string();
                            dirty = true;
                        }
                    });
                    if self.custom_presets_bar(ui, "llama") {
                        dirty = true;
                    }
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
                                .unwrap_or_else(|| {
                                    if meta.context_length > 0 {
                                        meta.context_length.min(32768)
                                    } else {
                                        8192
                                    }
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
                            let comp_sz = file_size_cached(&self.edit_mmproj)
                                .saturating_add(file_size_cached(&self.m_edit.shard))
                                .saturating_add(mtp_extra);
                            let (w_b, kv_b, tot_b) = script::estimate_vram_usage(
                                eff_sz.saturating_add(comp_sz),
                                kv_per_tok,
                                ctx_tokens,
                                &self.m_edit.kv,
                                parallel,
                                kv_unified,
                            );
                            let tot_gb = tot_b as f64 / (1024.0 * 1024.0 * 1024.0);
                            let th = theme::Theme::from_ctx(ui.ctx());
                            let total_vram_gb = super::library::parse_total_vram_gb(&self.status.vram);
                            let color = if let Some(vgb) = total_vram_gb {
                                let budget = vgb * if cfg!(target_os = "macos") { 0.75 } else { 0.92 };
                                if tot_gb <= budget * 0.90 {
                                    egui::Color32::from_rgb(70, 200, 120)
                                } else if tot_gb <= budget * 1.25 {
                                    egui::Color32::from_rgb(230, 180, 60)
                                } else {
                                    theme::ERR
                                }
                            } else {
                                th.text
                            };
                            let kv_tag = if self.m_edit.kv.trim().is_empty() {
                                "f16"
                            } else {
                                self.m_edit.kv.trim()
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(i18n::t("实时显存预估")).weak().size(11.5));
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
                                ui.label(egui::RichText::new(est_txt).size(11.5).color(color));
                            });
                            ui.add_space(4.0);
                        }
                    }

                    let mut pick_model_shard = false;
                    egui::Grid::new("llama_model_tune_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            param_label(
                                ui,
                                i18n::t("视觉文件 (--mmproj)"),
                                i18n::t("指定多模态视觉投影文件（mmproj-*.gguf）路径，可位于任意目录，无需放在模型同目录下"),
                            );
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.edit_mmproj)
                                            .desired_width((ui.available_width() - 130.0).clamp(160.0, 340.0))
                                            .hint_text(i18n::t("可选，支持浏览任意目录下的 mmproj-*.gguf")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                        let model_name = m.name.clone();
                                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForModel {
                                            model_name,
                                            path: pick_mmproj_file(),
                                        });
                                    }
                                    if !self.edit_mmproj.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                                        self.edit_mmproj.clear();
                                        dirty = true;
                                    }
                                });
                                mmproj_missing_warn(ui, &self.edit_mmproj);
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("伴随分片 / N-gram (--shard)"),
                                i18n::t("Qwen4 等模型的附加分片或 N-gram GGUF 文件路径（如 ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf），可保留原名不必改名成 00002"),
                            );
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.shard)
                                            .desired_width((ui.available_width() - 130.0).clamp(160.0, 340.0))
                                            .hint_text(i18n::t("可选，如 ngram/*-ngram-*.gguf")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                        pick_model_shard = true;
                                    }
                                    if !self.m_edit.shard.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                                        self.m_edit.shard.clear();
                                        dirty = true;
                                    }
                                });
                                companion_missing_warn(ui, &self.m_edit.shard);
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("上下文 ctx"),
                                i18n::t("单次对话最大上下文长度（token 数），支持直接填数字或 64k/128k"),
                            );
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
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("GPU 层数 ngl"),
                                i18n::t("卸载到 GPU 显存的模型层数；99 表示全放 GPU，0 表示纯 CPU"),
                            );
                            ui.horizontal(|ui| {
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
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("线程 threads"),
                                i18n::t("CPU 推理线程数，建议设为 CPU 物理核心数"),
                            );
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut self.m_edit.threads)
                                    .desired_width(90.0)
                                    .hint_text(i18n::t("留空=自动")),
                            );
                            if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                dirty = true;
                            }
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("批大小 batch"),
                                i18n::t("逻辑批处理大小，影响长提示词预填吞吐，常用 2048"),
                            );
                            ui.horizontal(|ui| {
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
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("并行槽 parallel"),
                                i18n::t("同时处理的并发请求槽位数，单人使用建议 1"),
                            );
                            ui.horizontal(|ui| {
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
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("FlashAttn fa"),
                                i18n::t("Flash Attention 加速：显著降低长上下文显存占用并提升速度，建议开启或 auto"),
                            );
                            ui.horizontal(|ui| {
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
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("KV 量化 (-ctk/-ctv)"),
                                i18n::t("KV Cache 量化精度：q8_0 几乎无损且省一半 KV 显存，q4_0 更省显存，f16/bf16 精度最高"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("f16", "f16"),
                                    ("bf16", "bf16"),
                                    ("q8_0", "q8_0"),
                                    ("q5_0", "q5_0"),
                                    ("q4_0", "q4_0"),
                                ] {
                                    if theme::pill(ui, l, self.m_edit.kv.trim().eq_ignore_ascii_case(v)).clicked() {
                                        self.m_edit.kv = v.to_string();
                                        dirty = true;
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("统一共享 KV (--kv-unified)"),
                                i18n::t("多个并发槽位共享同一块 KV 缓存池，提升显存利用率"),
                            );
                            ui.horizontal(|ui| {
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
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("物理批大小 (-ub)"),
                                i18n::t("单次前向计算的物理微批大小（如 512/1024），适当调大可加快预填"),
                            );
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut self.m_edit.ubatch)
                                    .desired_width(110.0)
                                    .hint_text(i18n::t("如 512 / 1024")),
                            );
                            if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                dirty = true;
                            }
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("MoE CPU 卸载 (--n-cpu-moe)"),
                                i18n::t("将大 MoE 模型前 N 层专家权重放内存由 CPU 计算，显著省显存"),
                            );
                            ui.horizontal(|ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.n_cpu_moe)
                                        .desired_width(90.0)
                                        .hint_text(i18n::t("留空=不卸载")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                ui.label(egui::RichText::new(i18n::t("大 MoE 模型显存不足时填卸载层数")).weak().size(11.0));
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("显存自适应 (--fit)"),
                                i18n::t("启动时自动测量可用显存，动态调整 GPU 层数与上下文长度防止 OOM"),
                            );
                            ui.horizontal(|ui| {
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
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("自适应余量 / 最小上下文"),
                                i18n::t("--fit 模式每卡预留的显存余量（MiB）与允许缩减到的最小上下文"),
                            );
                            ui.horizontal(|ui| {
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
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("思考开关 (--reasoning)"),
                                i18n::t("控制支持深度思考的模型（如 DeepSeek-R1 / Qwen3）是否输出思考过程"),
                            );
                            ui.horizontal(|ui| {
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
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("思考格式 (--reasoning-format)"),
                                i18n::t("指定思考内容在 OpenAI API 中的返回字段格式（如 deepseek 拆分为 reasoning_content）"),
                            );
                            ui.horizontal(|ui| {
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
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("思考预算 (--reasoning-budget)"),
                                i18n::t("深度思考 token 上限：-1 不限，0 立即停止思考，正数为上限"),
                            );
                            ui.horizontal(|ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.reasoning_budget)
                                        .desired_width(90.0)
                                        .hint_text("-1"),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                ui.label(egui::RichText::new(i18n::t("-1=不限，0=立即停止思考，正数=token 上限")).weak().size(11.0));
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("思考强度 (--reasoning-effort)"),
                                i18n::t("控制推理深度档位（minimal → max），越高思考越充分但耗时更长"),
                            );
                            ui.horizontal(|ui| {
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
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("投机解码 (--spec-type)"),
                                i18n::t("Qwen4 内置 MTP 投机解码选 draft-mtp（约占 0.49 GB 显存），也支持 ngram-simple / ngram-map-k / ngram-mod"),
                            );
                            ui.horizontal_wrapped(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("draft-mtp", "draft-mtp"),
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
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("投机步数 (--spec-draft-n-max)"),
                                i18n::t("投机解码单步最多预测的草稿 token 数（Qwen4 draft-mtp 推荐 3）"),
                            );
                            ui.horizontal(|ui| {
                                for v in ["3", "4", "8", "16"] {
                                    if theme::pill(ui, v, self.m_edit.spec_draft_n_max.trim() == v).clicked() {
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
                            });
                            ui.end_row();
                        });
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
                        || !self.m_edit.context_shift.trim().is_empty()
                        || !self.m_edit.split_mode.trim().is_empty()
                        || !self.m_edit.main_gpu.trim().is_empty()
                        || !self.m_edit.api_key.trim().is_empty()
                        || self.m_edit.no_mmap
                        || self.m_edit.mlock
                        || self.m_edit.no_warmup;
                    egui::CollapsingHeader::new(i18n::t("高级缓存 / 多卡与内存开关"))
                        .id_salt(format!("llama_model_adv_{}", m.name))
                        .default_open(has_adv_llama)
                        .show(ui, |ui| {
                            egui::Grid::new("llama_model_tune_adv_grid")
                                .num_columns(2)
                                .spacing([12.0, 8.0])
                                .show(ui, |ui| {
                                    param_label(
                                        ui,
                                        i18n::t("Prompt 缓存 (--cache-ram)"),
                                        i18n::t("内存中缓存历史 Prompt KV 的上限（MiB）；0 关闭，-1 不限"),
                                    );
                                    ui.horizontal(|ui| {
                                        let r = ui.add(
                                            egui::TextEdit::singleline(&mut self.m_edit.cache_ram)
                                                .desired_width(90.0)
                                                .hint_text("8192"),
                                        );
                                        if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                            dirty = true;
                                        }
                                        ui.label(egui::RichText::new(i18n::t("MiB；0=关闭，-1=不限")).weak().size(11.0));
                                    });
                                    ui.end_row();

                                    param_label(
                                        ui,
                                        i18n::t("缓存位移复用 (--cache-reuse)"),
                                        i18n::t("切换系统提示词或截断历史时按最小块复用已有 KV 缓存"),
                                    );
                                    ui.horizontal(|ui| {
                                        let r = ui.add(
                                            egui::TextEdit::singleline(&mut self.m_edit.cache_reuse)
                                                .desired_width(90.0)
                                                .hint_text(i18n::t("如 256")),
                                        );
                                        if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                            dirty = true;
                                        }
                                        ui.label(egui::RichText::new(i18n::t("切换系统提示词时按最小块复用 KV")).weak().size(11.0));
                                    });
                                    ui.end_row();

                                    param_label(
                                        ui,
                                        i18n::t("上下文滚动 (--context-shift)"),
                                        i18n::t("对话超过上下文上限时自动滑动窗口丢弃最早内容，避免报错中断"),
                                    );
                                    ui.horizontal(|ui| {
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
                                    ui.end_row();

                                    param_label(
                                        ui,
                                        i18n::t("多卡切分 (--split-mode)"),
                                        i18n::t("多卡策略：layer 按层切分（推荐）、row 张量并行、none 仅主卡"),
                                    );
                                    ui.horizontal(|ui| {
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
                                    ui.end_row();

                                    param_label(
                                        ui,
                                        i18n::t("主卡 (--main-gpu)"),
                                        i18n::t("指定主显卡序号（从 0 开始）"),
                                    );
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.main_gpu)
                                            .desired_width(90.0)
                                            .hint_text("0"),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    ui.end_row();

                                    ui.label("API Key (--api-key)");
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut self.m_edit.api_key)
                                            .password(true)
                                            .desired_width(220.0)
                                            .hint_text(i18n::t("留空=不鉴权")),
                                    );
                                    if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        dirty = true;
                                    }
                                    ui.end_row();
                                });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .checkbox(&mut self.m_edit.no_mmap, "--no-mmap")
                                    .on_hover_text(i18n::t("禁用内存映射，一次性读入内存；机械硬盘或部分系统下可减少加载卡顿"))
                                    .changed()
                                {
                                    dirty = true;
                                }
                                if ui
                                    .checkbox(&mut self.m_edit.mlock, "--mlock")
                                    .on_hover_text(i18n::t("将模型权重锁定在物理内存中，防止系统将其换出到磁盘"))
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
                            });
                        });

                    ui.add_space(10.0);
                    let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                    let (mrunning, mloading, _) = self.model_state(m);
                    let mactive = mrunning || mloading;
                    let tuning = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst);
                    let mut save_clicked = false;
                    ui.horizontal(|ui| {
                        if ui.button(i18n::t("保存参数")).clicked() {
                            save_clicked = true;
                        }
                        if ui
                            .add_enabled(!mactive && !tuning, egui::Button::new(i18n::t("重新自动调优")))
                            .clicked()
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

                    if save_clicked || dirty {
                        let trimmed_key = self.m_edit.api_key.trim().to_string();
                        if !script::valid_api_key(&trimmed_key) {
                            self.m_edit.api_key = m.params.api_key.clone();
                            self.set_msg(i18n::t("API Key 不能包含空格、引号或特殊符号"), true);
                        } else {
                            self.m_edit.api_key = trimmed_key;
                            self.m_edit.shard = self.m_edit.shard.trim().to_string();
                            let nmmproj = self.edit_mmproj.trim().to_string();
                            if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
                                entry.params = self.m_edit.clone();
                                entry.mmproj = nmmproj;
                            }
                            if self.save_models() && save_clicked {
                                self.set_msg(crate::tf!("已保存 {} 的 llama.cpp 参数", m.name), false);
                            }
                        }
                    }
                });
        }
    }

    pub(crate) fn strata_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) {
        egui::ScrollArea::vertical()
            .id_salt("strata_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| self.strata_tab_inner(ui, s));
    }

    fn strata_tab_inner(&mut self, ui: &mut egui::Ui, s: &ModelScript) {
        self.ensure_strata_probe(ui.ctx());
        let skey = script::script_key(s);
        // 切换脚本时再读盘一次并缓存，避免每帧重复 read_content / read_meta
        if self.strata_meta_path.as_ref() != Some(&s.path) {
            self.strata_meta_path = Some(s.path.clone());
            let content = s.read_content();
            self.strata_vision_cache = script::read_meta(&s.path, "@vision").unwrap_or_default();
            let key = script::read_meta(&s.path, "@api_key").unwrap_or_default();
            self.strata_api_key_buf = key.clone();
            self.strata_api_key_saved = key;
            // 导入的 Strata 脚本（run-*.bat / 导入的 .json 包装脚本）参数在 `--config` 指向的运行配置里
            self.strata_cfg_path = s
                .path
                .parent()
                .and_then(|d| script::strata_run_config_path(&content, d));
            // 调参对象：优先 `--model <name>`，缺失时从 `--config` JSON 的 `model_name` 或 `--model-path` 补齐
            let mut resolved_model = script::strata_model_of(&content);
            if resolved_model.is_empty() {
                if let Some(cfg_model) = self
                    .strata_cfg_path
                    .as_deref()
                    .and_then(script::strata_model_from_config)
                {
                    resolved_model = cfg_model;
                }
            }
            if resolved_model.is_empty() {
                if let Some(mp) = script::extract_model_path_in(&content, s.path.parent()) {
                    resolved_model = mp;
                }
            }
            self.strata_model_cache = resolved_model;
            self.strata_vision_cfg = self
                .strata_cfg_path
                .as_deref()
                .and_then(script::load_strata_vision_from_config)
                .unwrap_or_default();
            self.strata_extra_cfg = self
                .strata_cfg_path
                .as_deref()
                .and_then(script::load_strata_extra_from_config)
                .unwrap_or_default();
        }
        // 轮询后台「查看调参计划」输出
        if let Some((plan_key, plan_out)) =
            self.strata_plan_slot.lock().ok().and_then(|mut g| g.take())
        {
            self.strata_plan = Some((plan_key, plan_out));
            self.set_msg(i18n::t("已生成调参计划"), false);
        }
        let model = self.strata_model_cache.clone();
        let bin = self
            .strata_slot
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|i| i.bin.clone()))
            .unwrap_or_default();
        let busy = self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst);
        let plan_busy = self.strata_plan_busy.load(std::sync::atomic::Ordering::SeqCst);

        ui.label(
            egui::RichText::new(i18n::t("Strata 自带调参：测量本机、逐轮试单参数、只保留超过噪声的收益，最后存成 preset，以后每次启动自动应用"))
                .weak(),
        );
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(i18n::t("调参对象："));
            if model.is_empty() {
                ui.colored_label(
                    egui::Color32::from_rgb(210, 140, 50),
                    i18n::t("未指定 --model（仅可改启动参数）"),
                );
            } else {
                ui.label(egui::RichText::new(&model).strong());
            }
            ui.label(egui::RichText::new(crate::tf!("（引擎：{}）", if bin.is_empty() { i18n::t("未检测到") } else { bin.as_str() })).weak());
        });
        ui.add_space(4.0);

        // 启动参数：直接写回脚本，下次启动生效（自动调参之外的手动控制）
        if self.strata_params_num.as_deref() != Some(skey.as_str()) {
            self.strata_params_num = Some(skey.clone());
            let from_cfg = self
                .strata_cfg_path
                .as_deref()
                .and_then(script::load_strata_params_from_config);
            self.strata_params = Some(match from_cfg {
                Some(p) => p,
                None => script::StrataTuneParams::from_content(&s.read_content()),
            });
        }
        let custom_strata_presets: Vec<(String, model_store::ModelParams)> = self
            .model_store
            .presets
            .iter()
            .filter(|pr| pr.engine == "strata")
            .map(|pr| (pr.name.clone(), pr.params.clone()))
            .collect();
        let linked_strata_model: Option<String> = if model.trim().is_empty() {
            None
        } else {
            self.model_store
                .models
                .iter()
                .find(|m| {
                    super::library::same_model_path(&m.path, &model)
                        || m.name.eq_ignore_ascii_case(model.trim())
                })
                .map(|m| m.name.clone())
        };
        let mut strata_pending_msg: Option<(String, bool)> = None;
        let mut save_strata_preset: Option<(String, script::StrataTuneParams)> = None;
        let mut sync_strata_to_model: Option<(String, script::StrataTuneParams)> = None;
        let p = self.strata_params.get_or_insert_with(Default::default);
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        let params_title = if self.strata_cfg_path.is_some() {
            i18n::t("启动参数（保存后写回 Strata 运行配置，下次启动生效）")
        } else {
            i18n::t("启动参数（保存后写回脚本，下次启动生效）")
        };
        ui.label(egui::RichText::new(params_title).strong());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(i18n::t("场景预设")).weak());
            if ui
                .small_button(i18n::t("超长上下文省显存"))
                .on_hover_text(i18n::t("256k 上下文 + q4_0 KV + KV 自动卸载 + 单并发"))
                .clicked()
            {
                p.context = "256k".to_string();
                p.kv = "q4_0".to_string();
                p.kv_offload = "auto".to_string();
                p.parallel = "1".to_string();
            }
            if ui
                .small_button(i18n::t("代码 / 速度优先"))
                .on_hover_text(i18n::t("128k 上下文 + int8 KV + 自动预测草稿 + --turbo + 单并发"))
                .clicked()
            {
                p.context = "128k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "auto".to_string();
                p.turbo = "turbo".to_string();
                p.parallel = "1".to_string();
            }
            if ui
                .small_button(i18n::t("Qwen4-35B 推荐"))
                .on_hover_text(i18n::t("64k 上下文 + int8 KV + 阿里官方新版 MTP 草稿 + 单并发"))
                .clicked()
            {
                p.context = "64k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "mtp".to_string();
                p.parallel = "1".to_string();
            }
            if ui
                .small_button(i18n::t("Qwen4 DFlash2 加速"))
                .on_hover_text(i18n::t("Strata 0.2.29+ 可选 DFlash2 投机采样器（RTX 20+ 约占 0.8GB）：64k + int8 KV + dflash2"))
                .clicked()
            {
                p.context = "64k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "dflash2".to_string();
                p.parallel = "1".to_string();
            }
            if ui
                .small_button(i18n::t("多并发服务"))
                .on_hover_text(i18n::t("64k 上下文 + int8 KV + 4 并行槽 + KV 自动卸载"))
                .clicked()
            {
                p.context = "64k".to_string();
                p.kv = "int8".to_string();
                p.parallel = "4".to_string();
                p.kv_offload = "auto".to_string();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("自定义预设")).weak());
            for (pname, pparams) in &custom_strata_presets {
                if ui
                    .small_button(pname)
                    .on_hover_text(i18n::t("点击一键套用该自定义预设（需点「保存启动参数」生效）"))
                    .clicked()
                {
                    apply_model_preset_to_strata(p, pparams);
                    strata_pending_msg = Some((crate::tf!("已套用自定义预设：{}", pname), false));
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
                let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let trimmed = self.preset_name_buf.trim().to_string();
                if ui.add_enabled(!trimmed.is_empty(), egui::Button::new(i18n::t("保存预设"))).clicked()
                    || (enter && !trimmed.is_empty())
                {
                    save_strata_preset = Some((trimmed, p.clone()));
                    ui.close_menu();
                }
            });
        });
        ui.add_space(4.0);
        let ctx_label = if p.context.is_empty() {
            i18n::t("引擎默认").to_string()
        } else {
            p.context.clone()
        };
        let par_label = if p.parallel.is_empty() {
            i18n::t("自动（引擎决定）").to_string()
        } else {
            p.parallel.clone()
        };
        let kv_label = if p.kv.is_empty() {
            i18n::t("引擎默认").to_string()
        } else {
            p.kv.clone()
        };
        let draft_label = match p.drafting.as_str() {
            "auto" => i18n::t("自动（MTP/DFlash2）"),
            "dflash2" => i18n::t("DFlash2"),
            "mtp" => i18n::t("MTP"),
            "dfly" => "Dfly (Hy4)",
            "off" => i18n::t("关闭"),
            _ => i18n::t("引擎默认"),
        }
        .to_string();
        let vocab_label = if p.draft_vocab.is_empty() {
            i18n::t("引擎默认").to_string()
        } else {
            p.draft_vocab.clone()
        };
        egui::Grid::new("strata_launch_params")
            .num_columns(2)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                param_label(
                    ui,
                    i18n::t("上下文"),
                    i18n::t("单次对话可容纳的最大上下文长度（token 数），越长越占显存；支持 8k~512k"),
                );
                egui::ComboBox::from_id_salt("st_ctx")
                    .selected_text(ctx_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut p.context, String::new(), i18n::t("引擎默认"));
                        for v in ["8k", "16k", "32k", "64k", "128k", "256k", "512k"] {
                            ui.selectable_value(&mut p.context, v.to_string(), v);
                        }
                    });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("并行槽"),
                    i18n::t("同时处理的并发请求槽位数；单人使用建议 1 或自动，槽位越多显存占用越高"),
                );
                egui::ComboBox::from_id_salt("st_parallel")
                    .selected_text(par_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut p.parallel, String::new(), i18n::t("自动（引擎决定）"));
                        for n in [1u32, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64] {
                            let v = n.to_string();
                            ui.selectable_value(&mut p.parallel, v.clone(), v);
                        }
                    });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("KV 缓存"),
                    i18n::t("KV Cache 存储精度：int8 / fp8 几乎无损且省一半显存；q4_0 / k8v4 更省显存；fp16 精度最高但占一倍显存"),
                );
                egui::ComboBox::from_id_salt("st_kv")
                    .selected_text(kv_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut p.kv, String::new(), i18n::t("引擎默认"));
                        for v in ["int8", "q4_0", "k8v4", "fp8", "k8v8", "fp16"] {
                            ui.selectable_value(&mut p.kv, v.to_string(), v);
                        }
                    });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("预测草稿"),
                    i18n::t("投机解码策略：用轻量草稿头/MTP 预先猜测后续 token 再并行校验，无损提升解码速度"),
                );
                egui::ComboBox::from_id_salt("st_draft")
                    .selected_text(draft_label)
                    .show_ui(ui, |ui| {
                        for (v, l) in [
                            ("", i18n::t("引擎默认")),
                            ("auto", i18n::t("自动（MTP/DFlash2）")),
                            ("dflash2", i18n::t("DFlash2")),
                            ("mtp", i18n::t("MTP")),
                            ("dfly", "Dfly (Hy4)"),
                            ("off", i18n::t("关闭")),
                        ] {
                            ui.selectable_value(&mut p.drafting, v.to_string(), l);
                        }
                    });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("Inkling 草稿 (--draft)"),
                    i18n::t("控制 Inkling-2-Mini 的 DFlash 2 投机草稿开关；关闭可省少量显存"),
                );
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("on", i18n::t("强制开启")),
                        ("off", i18n::t("关闭")),
                    ] {
                        if theme::pill(ui, l, p.draft == v).clicked() {
                            p.draft = v.to_string();
                        }
                    }
                });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("草稿词表 (--draft-vocab)"),
                    i18n::t("按语言习惯选择草稿高频词表子集（cjk 适合中英混合，en 适合英文与代码），提高命中率"),
                );
                egui::ComboBox::from_id_salt("st_vocab")
                    .selected_text(vocab_label)
                    .show_ui(ui, |ui| {
                        for (v, l) in [
                            ("", i18n::t("引擎默认")),
                            ("cjk", i18n::t("cjk（中日韩+英文）")),
                            ("en", i18n::t("en（英文/代码）")),
                            ("cyrillic", "cyrillic"),
                            ("fr", "fr"),
                            ("latin", "latin"),
                            ("arabic", "arabic"),
                        ] {
                            ui.selectable_value(&mut p.draft_vocab, v.to_string(), l);
                        }
                    });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("MTP 层 (--mtp)"),
                    i18n::t("Multi-Token Prediction 多步预测层：开启可加速解码，关闭可释放部分显存"),
                );
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭（省显存）")),
                    ] {
                        if theme::pill(ui, l, p.mtp == v).clicked() {
                            p.mtp = v.to_string();
                        }
                    }
                });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("多卡切分 (--split-engine)"),
                    i18n::t("多张显卡时自动将模型层切分到不同 GPU 协同推理"),
                );
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("auto", i18n::t("自动")),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭")),
                    ] {
                        if theme::pill(ui, l, p.split_engine == v).clicked() {
                            p.split_engine = v.to_string();
                        }
                    }
                });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("GPU 设备 (--gpu)"),
                    i18n::t("指定使用的显卡序号（如 0 或 0,1），留空由引擎自动选择"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut p.gpu)
                        .desired_width(120.0)
                        .hint_text(i18n::t("如 0 或 0,1")),
                );
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("KV 卸载 (--set kv-offload)"),
                    i18n::t("显存不足时将部分 KV Cache 卸载到系统内存，防止超长上下文 OOM"),
                );
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("auto", i18n::t("自动")),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭（纯显存）")),
                    ] {
                        if theme::pill(ui, l, p.kv_offload == v).clicked() {
                            p.kv_offload = v.to_string();
                        }
                    }
                });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("流式 KV 常驻 (kv-resident)"),
                    i18n::t("超长上下文时固定常驻显存的 KV token 数（如 32768），其余流式放内存"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut p.kv_resident)
                        .desired_width(120.0)
                        .hint_text(i18n::t("如 32768")),
                );
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("空闲自动卸载 (idle-unload)"),
                    i18n::t("连续空闲达到指定分钟数后自动释放显存，下次请求时自动重载"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut p.idle_unload)
                        .desired_width(120.0)
                        .hint_text(i18n::t("分钟，如 60")),
                );
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("专家剪枝加速"),
                    i18n::t("MoE 模型跳过低权重专家计算：--turbo 提速约 3% 几乎无感，--turbo-max 提速约 16% 轻微影响措辞"),
                );
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("", i18n::t("关闭（精确）")),
                        ("turbo", "--turbo (~3%)"),
                        ("turbo-max", "--turbo-max (~16%)"),
                    ] {
                        if theme::pill(ui, l, p.turbo == v).clicked() {
                            p.turbo = v.to_string();
                        }
                    }
                });
                ui.end_row();
            });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut p.fast_kernels, i18n::t("--fast-kernels（R9700 快速核）"))
                .on_hover_text(i18n::t(
                    "Inkling-2-Mini 在 Radeon AI PRO R9700 上启用整套快速核（解码提速 23%~55%，回答措辞略有差异）",
                ));
            ui.checkbox(&mut p.deterministic, i18n::t("--deterministic（Qwen 确定性输出）"))
                .on_hover_text(i18n::t(
                    "Qwen 在 NVIDIA/AMD 上同提示词每次给出完全一致的回答（略降速约 2%~3%）",
                ));
            ui.checkbox(&mut p.kv_prealloc, i18n::t("KV 预分配 (STRATA_INK_KV_PREALLOC)"))
                .on_hover_text(i18n::t(
                    "NVIDIA 单槽启动时一次性映射全部上下文 KV 显存，避免推理途中虚拟内存动态扩容",
                ));
            ui.checkbox(&mut p.lazy_load, i18n::t("按需延迟加载 (lazy-load)"))
                .on_hover_text(i18n::t(
                    "仅启动 HTTP 接口，收到首个推理请求时再加载模型权重与视觉编码器",
                ));
            ui.checkbox(&mut p.no_api_key, "--no-api-key");
            ui.checkbox(&mut p.tune_allow_small, i18n::t("--tune-allow-small（调参含微变项）"))
                .on_hover_text(i18n::t(
                    "启用启动调参时允许尝试可能轻微改变措辞的加速参数",
                ));
        });
        ui.add_space(4.0);
        let mut strata_reset = false;
        ui.horizontal(|ui| {
            if ui.button(i18n::t("保存启动参数")).clicked() {
                if let Some(cfg) = self.strata_cfg_path.clone() {
                    // 导入脚本：写进 Strata 运行配置的 user_args（引擎启动时覆盖 args）
                    match script::save_strata_params_to_config(&cfg, p) {
                        Ok(ignored) => {
                            let note = if ignored.is_empty() {
                                String::new()
                            } else {
                                crate::tf!("；该脚本形态不支持：{}", ignored.join("、"))
                            };
                            strata_pending_msg = Some((
                                crate::tf!(
                                    "已保存 {} 号启动参数到 {}，下次启动生效{}",
                                    s.num,
                                    cfg.display(),
                                    note
                                ),
                                false,
                            ));
                            strata_reset = true;
                        }
                        Err(e) => strata_pending_msg = Some((crate::tf!("保存失败：{}", e), true)),
                    }
                } else {
                    let content = s.read_content();
                    let fresh = script::apply_strata_tune(&content, p);
                    if fresh == content {
                        let has_launch = script::has_launch_line(&content);
                        let msg = if has_launch {
                            i18n::t("参数没有变化，无需保存").to_string()
                        } else {
                            i18n::t("这个脚本里没有可写回的 launch 行，也没有 --config 运行配置，参数存不了")
                                .to_string()
                        };
                        strata_pending_msg = Some((msg, !has_launch));
                    } else {
                        match s.write_content(&fresh) {
                            Ok(_) => {
                                strata_pending_msg = Some((
                                    crate::tf!("已保存 {} 号启动参数，下次启动生效", s.num),
                                    false,
                                ));
                                strata_reset = true;
                            }
                            Err(e) => {
                                strata_pending_msg = Some((crate::tf!("保存失败：{}", e), true))
                            }
                        }
                    }
                }
            }
            if ui.button(i18n::t("还原")).clicked() {
                strata_reset = true;
            }
            if let Some(ref mname) = linked_strata_model {
                if ui
                    .button(i18n::t("同步到模型库"))
                    .on_hover_text(crate::tf!("将当前调参写回模型库中的同名模型「{}」", mname))
                    .clicked()
                {
                    sync_strata_to_model = Some((mname.clone(), p.clone()));
                }
            }
            ui.label(
                egui::RichText::new(i18n::t("上下文 8K→512K；并行最高 64（Inkling-2-Mini）；清空选项恢复引擎默认"))
                    .weak()
                    .size(12.0),
            );
        });
        if strata_reset {
            self.strata_params_num = None;
            invalidate_script_health_cache(&s.path);
        }
        if let Some((mname, sp)) = sync_strata_to_model {
            if let Some(entry) = self
                .model_store
                .models
                .iter_mut()
                .find(|x| x.name == mname)
            {
                sync_strata_params_to_model(entry, &sp);
                if self.save_models() {
                    self.edit_key = None;
                    strata_pending_msg = Some((crate::tf!("已将参数同步到模型库：{}", mname), false));
                }
            }
        }
        if let Some((name, sp)) = save_strata_preset {
            self.model_store.upsert_preset(model_store::TunePreset {
                name: name.clone(),
                engine: "strata".to_string(),
                params: strata_params_to_model_params(&sp),
            });
            self.preset_name_buf.clear();
            if self.save_models() {
                strata_pending_msg = Some((crate::tf!("已保存自定义预设：{}", name), false));
            }
        }
        if let Some((msg, err)) = strata_pending_msg {
            self.set_msg(msg, err);
        }
        if let Some(cfg_path) = self.strata_cfg_path.clone() {
            ui.add_space(6.0);
            let mut save_extra = false;
            let mut reset_extra = false;
            let mut pick_extra_file: Option<u8> = None;
            let mut pick_extra_mtp_dir = false;
            let mut pick_extra_tok_dir = false;
            let mut auto_scan_extra = false;
            let picking_extra = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
            let has_qwen4_extra = !self.strata_extra_cfg.ple_gguf.trim().is_empty()
                || !self.strata_extra_cfg.qwen4_mtp.trim().is_empty()
                || !self.strata_extra_cfg.dflash.trim().is_empty()
                || !self.strata_extra_cfg.ngram.trim().is_empty()
                || !self.strata_extra_cfg.tokenizer.trim().is_empty();
            let cfg_comps = strata_cfg_companions_cached(ui.ctx(), &cfg_path);
            egui::CollapsingHeader::new(i18n::t("Strata 运行配置高级参数（资源与投机）"))
                .id_salt(format!("strata_cfg_extra_{}", skey))
                .default_open(has_qwen4_extra)
                .show(ui, |ui| {
                    egui::Grid::new("strata_cfg_extra_grid")
                        .num_columns(2)
                        .spacing([10.0, 8.0])
                        .show(ui, |ui| {
                            param_label(
                                ui,
                                i18n::t("显存预留 (vram_reserve_mib)"),
                                i18n::t("为系统桌面与其它程序预留的显存容量（MiB，如 1024），避免显存吃满卡顿"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.strata_extra_cfg.vram_reserve_mib)
                                    .desired_width(120.0)
                                    .hint_text("1024"),
                            );
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("资源档位 (ui_resource_profile)"),
                                i18n::t("Strata 原生 UI 的资源调度预设：performance 性能优先 / balanced 均衡 / memory 省内存"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("performance", "performance"),
                                    ("balanced", "balanced"),
                                    ("memory", "memory"),
                                ] {
                                    if theme::pill(ui, l, self.strata_extra_cfg.resource_profile == v).clicked() {
                                        self.strata_extra_cfg.resource_profile = v.to_string();
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("投机步数 (--spec)"),
                                i18n::t("每次投机解码向前猜测的 token 步数（如 4），越大潜在加速越高但校验开销增加"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.strata_extra_cfg.spec)
                                    .desired_width(120.0)
                                    .hint_text(i18n::t("如 4")),
                            );
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("投机概率阈值 (--spec-min-p)"),
                                i18n::t("草稿 token 的最小置信概率阈值（如 0.5），越高越保守、接受率越稳"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.strata_extra_cfg.spec_min_p)
                                    .desired_width(120.0)
                                    .hint_text(i18n::t("如 0.5")),
                            );
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("专家缓存 (--expert-cache)"),
                                i18n::t("MoE 活跃专家在显存中的缓存策略（auto 自动 / on / off 或指定大小）"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.strata_extra_cfg.expert_cache)
                                    .desired_width(120.0)
                                    .hint_text("auto"),
                            );
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("预填策略 (--prefill)"),
                                i18n::t("长提示词预填（Prefill）调度模式（常用 auto）"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.strata_extra_cfg.prefill)
                                    .desired_width(120.0)
                                    .hint_text("auto"),
                            );
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("思考开关 (thinking)"),
                                i18n::t("控制 Qwen4 等支持原生思考开关的配置（on 开启 / off 关闭）"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("on", "on"),
                                    ("off", "off"),
                                ] {
                                    if theme::pill(ui, l, self.strata_extra_cfg.thinking == v).clicked() {
                                        self.strata_extra_cfg.thinking = v.to_string();
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("推理强度 (effort)"),
                                i18n::t("思考推理强度档位（low / medium / high）"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("low", "low"),
                                    ("medium", "medium"),
                                    ("high", "high"),
                                ] {
                                    if theme::pill(ui, l, self.strata_extra_cfg.effort == v).clicked() {
                                        self.strata_extra_cfg.effort = v.to_string();
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("Qwen4 MTP 模式 (qwen4_mtp_mode)"),
                                i18n::t("Qwen4 多步预测草稿模式（auto 自动 / on 开启 / off 关闭）及步数 qwen4_mtp_spec（推荐 3）"),
                            );
                            ui.horizontal(|ui| {
                                for (v, l) in [
                                    ("", i18n::t("引擎默认")),
                                    ("auto", "auto"),
                                    ("on", "on"),
                                    ("off", "off"),
                                ] {
                                    if theme::pill(ui, l, self.strata_extra_cfg.qwen4_mtp_mode == v).clicked() {
                                        self.strata_extra_cfg.qwen4_mtp_mode = v.to_string();
                                    }
                                }
                                ui.add_space(6.0);
                                ui.label(egui::RichText::new("qwen4_mtp_spec").weak().size(11.0));
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_extra_cfg.qwen4_mtp_spec)
                                        .desired_width(48.0)
                                        .hint_text("3"),
                                );
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("Qwen4 MTP 文件 (qwen4_mtp)"),
                                i18n::t("Qwen4 MTP 草稿权重文件（*-MTP.strata）或运行时目录（如 mtp-rt-blk40）路径"),
                            );
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_extra_cfg.qwen4_mtp)
                                        .desired_width((ui.available_width() - 230.0).clamp(130.0, 280.0))
                                        .hint_text(i18n::t("可选，*-MTP.strata 或 mtp-rt-* 目录")),
                                );
                                if ui.add_enabled(!picking_extra, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                    pick_extra_file = Some(0);
                                }
                                if ui.add_enabled(!picking_extra, egui::Button::new(i18n::t("选目录…"))).clicked() {
                                    pick_extra_mtp_dir = true;
                                }
                                if !self.strata_extra_cfg.qwen4_mtp.trim().is_empty()
                                    && ui.button(i18n::t("清除")).clicked()
                                {
                                    self.strata_extra_cfg.qwen4_mtp.clear();
                                }
                                let p = self.strata_extra_cfg.qwen4_mtp.trim();
                                if !p.is_empty() {
                                    if path_exists_cached(p) {
                                        ui.colored_label(egui::Color32::from_rgb(70, 200, 120), "✓");
                                    } else {
                                        ui.colored_label(theme::ERR, i18n::t("⚠ 缺失"));
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("PLE 权重 (--ple-gguf)"),
                                i18n::t("Qwen4 Per-Layer Embeddings 权重文件（*-PLE-*.gguf）路径"),
                            );
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_extra_cfg.ple_gguf)
                                        .desired_width((ui.available_width() - 170.0).clamp(140.0, 300.0))
                                        .hint_text(i18n::t("可选，*-PLE-*.gguf 路径")),
                                );
                                if ui.add_enabled(!picking_extra, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                    pick_extra_file = Some(1);
                                }
                                if !self.strata_extra_cfg.ple_gguf.trim().is_empty()
                                    && ui.button(i18n::t("清除")).clicked()
                                {
                                    self.strata_extra_cfg.ple_gguf.clear();
                                }
                                let p = self.strata_extra_cfg.ple_gguf.trim();
                                if !p.is_empty() {
                                    if file_exists_cached(p) {
                                        ui.colored_label(egui::Color32::from_rgb(70, 200, 120), "✓");
                                    } else {
                                        ui.colored_label(theme::ERR, i18n::t("⚠ 缺失"));
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("N-gram 权重 (--ngram)"),
                                i18n::t("Qwen4 N-gram 词表/加速权重文件（*-ngram* / *-ngrm*）路径"),
                            );
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_extra_cfg.ngram)
                                        .desired_width((ui.available_width() - 170.0).clamp(140.0, 300.0))
                                        .hint_text(i18n::t("可选，*-ngram* / *-ngrm* 路径")),
                                );
                                if ui.add_enabled(!picking_extra, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                    pick_extra_file = Some(2);
                                }
                                if !self.strata_extra_cfg.ngram.trim().is_empty()
                                    && ui.button(i18n::t("清除")).clicked()
                                {
                                    self.strata_extra_cfg.ngram.clear();
                                }
                                let p = self.strata_extra_cfg.ngram.trim();
                                if !p.is_empty() {
                                    if file_exists_cached(p) {
                                        ui.colored_label(egui::Color32::from_rgb(70, 200, 120), "✓");
                                    } else {
                                        ui.colored_label(theme::ERR, i18n::t("⚠ 缺失"));
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("DFlash2 权重 (--dflash)"),
                                i18n::t("Strata 0.2.29+ 可选 DFlash2 投机草稿模型（如 Qwen4-35B-A3B-Dflash2）路径"),
                            );
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_extra_cfg.dflash)
                                        .desired_width((ui.available_width() - 170.0).clamp(140.0, 300.0))
                                        .hint_text(i18n::t("可选，*dflash2* 权重路径")),
                                );
                                if ui.add_enabled(!picking_extra, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                    pick_extra_file = Some(3);
                                }
                                if !self.strata_extra_cfg.dflash.trim().is_empty()
                                    && ui.button(i18n::t("清除")).clicked()
                                {
                                    self.strata_extra_cfg.dflash.clear();
                                }
                                let p = self.strata_extra_cfg.dflash.trim();
                                if !p.is_empty() {
                                    if file_exists_cached(p) {
                                        ui.colored_label(egui::Color32::from_rgb(70, 200, 120), "✓");
                                    } else {
                                        ui.colored_label(theme::ERR, i18n::t("⚠ 缺失"));
                                    }
                                }
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("DFlash2 置信阈值 / 窗口上限"),
                                i18n::t("--draft-conf 推荐 0.35；--draft-cap 为单步最大草稿窗口（默认 6）"),
                            );
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_extra_cfg.draft_conf)
                                        .desired_width(80.0)
                                        .hint_text("0.35"),
                                );
                                ui.label(egui::RichText::new("--draft-cap").weak().size(11.0));
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_extra_cfg.draft_cap)
                                        .desired_width(70.0)
                                        .hint_text("6"),
                                );
                            });
                            ui.end_row();

                            param_label(
                                ui,
                                i18n::t("Tokenizer 目录 (tokenizer)"),
                                i18n::t("Qwen4 等 Strata 包外置分词器目录路径"),
                            );
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_extra_cfg.tokenizer)
                                        .desired_width((ui.available_width() - 170.0).clamp(140.0, 300.0))
                                        .hint_text(i18n::t("可选，tokenizer 目录路径")),
                                );
                                if ui.add_enabled(!picking_extra, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                    pick_extra_tok_dir = true;
                                }
                                if !self.strata_extra_cfg.tokenizer.trim().is_empty()
                                    && ui.button(i18n::t("清除")).clicked()
                                {
                                    self.strata_extra_cfg.tokenizer.clear();
                                }
                                let p = self.strata_extra_cfg.tokenizer.trim();
                                if !p.is_empty() {
                                    if path_exists_cached(p) {
                                        ui.colored_label(egui::Color32::from_rgb(70, 200, 120), "✓");
                                    } else {
                                        ui.colored_label(theme::ERR, i18n::t("⚠ 缺失"));
                                    }
                                }
                            });
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button(i18n::t("保存高级配置")).clicked() {
                            save_extra = true;
                        }
                        if ui
                            .button(i18n::t("自动扫描补全"))
                            .on_hover_text(i18n::t("扫描主模型同目录及 ngram/ple/mtp 子目录，自动填入未设置的 MTP / PLE / N-gram / Tokenizer"))
                            .clicked()
                        {
                            auto_scan_extra = true;
                        }
                        if ui.button(i18n::t("还原")).clicked() {
                            reset_extra = true;
                        }
                    });
                });
            if let Some(field) = pick_extra_file {
                let cp = cfg_path.clone();
                self.spawn_picker(ui.ctx(), move || BgUiResult::PickedStrataExtraFile {
                    cfg_path: cp,
                    field,
                    path: pick_mmproj_file(),
                });
            }
            if pick_extra_mtp_dir {
                let cp = cfg_path.clone();
                self.spawn_picker(ui.ctx(), move || BgUiResult::PickedStrataExtraFile {
                    cfg_path: cp,
                    field: 0,
                    path: pick_directory(),
                });
            }
            if pick_extra_tok_dir {
                let cp = cfg_path.clone();
                self.spawn_picker(ui.ctx(), move || BgUiResult::PickedStrataTokenizerDir {
                    cfg_path: cp,
                    dir: pick_directory(),
                });
            }
            if auto_scan_extra {
                let primary_path = cfg_comps
                    .iter()
                    .find(|(lbl, _, ok)| *ok && (lbl == "模型" || lbl == "主模型"))
                    .map(|(_, cp, _)| cp.clone())
                    .or_else(|| {
                        if std::path::Path::new(&self.strata_model_cache).exists() {
                            Some(self.strata_model_cache.clone())
                        } else {
                            None
                        }
                    });
                if let Some(mp) = primary_path {
                    let comps = script::find_model_companions(&mp);
                    let mut filled = 0usize;
                    if self.strata_extra_cfg.qwen4_mtp.trim().is_empty() {
                        if let Some(v) = comps.mtp {
                            self.strata_extra_cfg.qwen4_mtp = v;
                            filled += 1;
                        }
                    }
                    if self.strata_extra_cfg.ple_gguf.trim().is_empty() {
                        if let Some(v) = comps.ple_gguf {
                            self.strata_extra_cfg.ple_gguf = v;
                            filled += 1;
                        }
                    }
                    if self.strata_extra_cfg.dflash.trim().is_empty() {
                        if let Some(v) = comps.dflash {
                            self.strata_extra_cfg.dflash = v;
                            filled += 1;
                        }
                    }
                    if self.strata_extra_cfg.ngram.trim().is_empty() {
                        if let Some(v) = comps.ngram {
                            self.strata_extra_cfg.ngram = v;
                            filled += 1;
                        }
                    }
                    if self.strata_extra_cfg.tokenizer.trim().is_empty() {
                        if let Some(v) = comps.tokenizer {
                            self.strata_extra_cfg.tokenizer = v;
                            filled += 1;
                        }
                    }
                    if filled > 0 {
                        self.set_msg(
                            crate::tf!("已自动补全 {} 项伴随文件，点「保存高级配置」生效", filled),
                            false,
                        );
                    } else {
                        self.set_msg(i18n::t("未发现可补全的新伴随文件（或字段均已填写）"), false);
                    }
                } else {
                    self.set_msg(i18n::t("未定位到主模型文件路径，无法自动扫描伴随文件"), true);
                }
            }
            if reset_extra {
                self.strata_extra_cfg = script::load_strata_extra_from_config(&cfg_path).unwrap_or_default();
            }
            if save_extra {
                match script::save_strata_extra_to_config(&cfg_path, &self.strata_extra_cfg) {
                    Ok(_) => {
                        invalidate_strata_cfg_companions_cache(&cfg_path);
                        invalidate_script_health_cache(&s.path);
                        self.set_msg(i18n::t("高级配置已写回 Strata 运行配置，下次启动生效"), false);
                    }
                    Err(e) => self.set_msg(crate::tf!("保存失败：{}", e), true),
                }
            }
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        egui::Grid::new("strata_tune_grid")
            .num_columns(2)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                ui.label(i18n::t("模式"));
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("quick", i18n::t("quick（约 20 分钟）")),
                        ("thorough", i18n::t("thorough（最多 2 小时，更准）")),
                    ] {
                        if theme::pill(ui, l, self.strata_mode == v).clicked() {
                            self.strata_mode = v.to_string();
                        }
                    }
                });
                ui.end_row();

                ui.label(i18n::t("目标"));
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("speed", i18n::t("最快")),
                        ("room", i18n::t("多留显存")),
                        ("room:2048", i18n::t("留 2G 显存")),
                    ] {
                        if theme::pill(ui, l, self.strata_goal == v).clicked() {
                            self.strata_goal = v.to_string();
                        }
                    }
                });
                ui.end_row();

                ui.label(i18n::t("用途"));
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("chat", i18n::t("聊天")),
                        ("coding", i18n::t("写代码（也算长提示词速度）")),
                    ] {
                        if theme::pill(ui, l, self.strata_use == v).clicked() {
                            self.strata_use = v.to_string();
                        }
                    }
                });
                ui.end_row();

                param_label(
                    ui,
                    i18n::t("视觉"),
                    i18n::t("启用多模态看图能力；Strata 运行配置支持直接指定任意目录下的 mmproj 文件并选择 GPU/CPU 运行"),
                );
                if let Some(cfg_path) = self.strata_cfg_path.clone() {
                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                    let mut save_vis = false;
                    let mut pick_vis_mmproj = false;
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.strata_vision_cfg.enabled, i18n::t("启用视觉"));
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new(i18n::t("设备")).weak());
                            if theme::pill(ui, "CPU", !self.strata_vision_cfg.gpu).clicked() {
                                self.strata_vision_cfg.gpu = false;
                            }
                            if theme::pill(ui, "GPU", self.strata_vision_cfg.gpu).clicked() {
                                self.strata_vision_cfg.gpu = true;
                            }
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("max_tokens").weak())
                                .on_hover_text(i18n::t("视觉编码器单张图片描述最大 token 数（如 300）"));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.strata_vision_cfg.max_tokens)
                                    .desired_width(56.0)
                                    .hint_text("300"),
                            );
                            ui.label(egui::RichText::new("threads").weak())
                                .on_hover_text(i18n::t("视觉编码器 CPU 推理线程数（如 12）"));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.strata_vision_cfg.threads)
                                    .desired_width(48.0)
                                    .hint_text("12"),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.strata_vision_cfg.mmproj)
                                    .desired_width((ui.available_width() - 210.0).clamp(160.0, 340.0))
                                    .hint_text(i18n::t("指定任意目录下的 .gguf / .strata 视觉文件路径")),
                            );
                            if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                                pick_vis_mmproj = true;
                            }
                            if !self.strata_vision_cfg.mmproj.trim().is_empty()
                                && ui.button(i18n::t("清除")).clicked()
                            {
                                self.strata_vision_cfg.mmproj.clear();
                            }
                            if ui.button(i18n::t("保存视觉配置")).clicked() {
                                save_vis = true;
                            }
                        });
                        mmproj_missing_warn(ui, &self.strata_vision_cfg.mmproj);
                    });
                    if pick_vis_mmproj {
                        let cp = cfg_path.clone();
                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForStrataCfg {
                            cfg_path: cp,
                            path: pick_mmproj_file(),
                        });
                    }
                    if save_vis {
                        match script::save_strata_vision_to_config(&cfg_path, &self.strata_vision_cfg) {
                            Ok(_) => {
                                invalidate_strata_cfg_companions_cache(&cfg_path);
                                invalidate_script_health_cache(&s.path);
                                self.set_msg(i18n::t("视觉配置已写回 Strata 运行配置，下次启动生效"), false);
                            }
                            Err(e) => self.set_msg(crate::tf!("保存失败：{}", e), true),
                        }
                    }
                } else {
                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                    let mut pick_link_json = false;
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let cur = self.strata_vision_cache.clone();
                            for (v, l) in [
                                ("auto", i18n::t("自动（推荐）")),
                                ("on", i18n::t("开启")),
                                ("gpu", "GPU"),
                                ("cpu", "CPU"),
                                ("off", i18n::t("关闭")),
                            ] {
                                let selected = if v == "auto" {
                                    cur.trim().is_empty() || cur.trim() == "auto"
                                } else {
                                    cur.trim() == v
                                };
                                if theme::pill(ui, l, selected).clicked() {
                                    let val = if v == "auto" { "" } else { v };
                                    match script::set_meta(&s.path, "@vision", val) {
                                        Ok(_) => self.strata_vision_cache = val.to_string(),
                                        Err(e) => self.set_msg(crate::tf!("保存失败：{}", e), true),
                                    }
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!picking, egui::Button::new(i18n::t("关联 Strata 配置 (.json)")).small())
                                .clicked()
                            {
                                pick_link_json = true;
                            }
                            ui.label(
                                egui::RichText::new(i18n::t(
                                    "关联后可直接编辑自定义 mmproj、资源预留与投机参数",
                                ))
                                .weak()
                                .size(11.0),
                            );
                        });
                    });
                    if pick_link_json {
                        let sp = s.path.clone();
                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedStrataJsonForScript {
                            script_path: sp,
                            path: pick_json_file(),
                        });
                    }
                }
                ui.end_row();

                ui.label(i18n::t("API Key"));
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.strata_api_key_buf)
                            .desired_width((ui.available_width() - 180.0).clamp(150.0, 280.0))
                            .hint_text(i18n::t("留空 = strata 自动生成")),
                    );
                    let commit = r.lost_focus()
                        || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if commit {
                        let trimmed = self.strata_api_key_buf.trim().to_string();
                        let bad = trimmed.chars().any(|c| {
                            c.is_whitespace()
                                || matches!(
                                    c,
                                    '"' | '\'' | '&' | '|' | ';' | '<' | '>' | '^' | '$' | '`' | '%'
                                )
                        });
                        if bad {
                            self.strata_api_key_buf = self.strata_api_key_saved.clone();
                            self.set_msg(i18n::t("API Key 不能包含空格、引号或特殊符号"), true);
                        } else if trimmed != self.strata_api_key_saved {
                            match script::set_meta(&s.path, "@api_key", &trimmed) {
                                Ok(_) => {
                                    self.strata_api_key_saved = trimmed.clone();
                                    self.strata_api_key_buf = trimmed;
                                }
                                Err(e) => {
                                    self.strata_api_key_buf = self.strata_api_key_saved.clone();
                                    self.set_msg(crate::tf!("保存失败：{}", e), true);
                                }
                            }
                        }
                    }
                    ui.label(
                        egui::RichText::new(i18n::t("固定 key：填了就用它启动，留空则随机"))
                            .weak()
                            .size(11.0),
                    );
                });
                ui.end_row();
            });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !busy && !plan_busy && !bin.is_empty() && !model.is_empty(),
                    egui::Button::new(i18n::t("查看调参计划")),
                )
                .clicked()
                && !self
                    .strata_plan_busy
                    .swap(true, std::sync::atomic::Ordering::SeqCst)
                {
                    let slot = self.strata_plan_slot.clone();
                    let pbusy = self.strata_plan_busy.clone();
                    let bin2 = bin.clone();
                    let model2 = model.clone();
                    let skey2 = skey.clone();
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(pbusy);
                        let out = script::run_strata_cli(
                            &bin2,
                            &["tune", "auto", &model2, "--plan"],
                        );
                        let text = if out.trim().is_empty() {
                            i18n::t("没有输出（引擎可能不支持调参）").to_string()
                        } else {
                            out
                        };
                        if let Ok(mut g) = slot.lock() {
                            *g = Some((skey2, text));
                        }
                        ctx.request_repaint();
                    });
                    self.set_msg(i18n::t("正在生成调参计划…"), false);
                }
            if ui
                .add_enabled(
                    !busy && !bin.is_empty() && !model.is_empty(),
                    egui::Button::new(i18n::t("开始自动调参")),
                )
                .clicked()
            {
                let any_other_running = self.scripts.iter().any(|x| x.running || x.loading)
                    || self.model_store.models.iter().any(|m| {
                        let (r, l, _) = self.model_state(m);
                        r || l
                    });
                if script::port_listening(&s.port) {
                    self.set_msg(
                        crate::tf!("端口 {} 上有引擎在跑，调参要独占显卡，先把它停掉", s.port),
                        true,
                    );
                } else if any_other_running {
                    self.set_msg(
                        i18n::t("当前有其他模型在运行，调参要独占显卡，请先全部停掉"),
                        true,
                    );
                } else if self.strata_tune_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    self.set_msg(i18n::t("已有调参任务在跑"), true);
                } else {
                    if let Ok(mut g) = self.strata_tune_key.lock() {
                        *g = Some(skey.clone());
                    }
                    if let Ok(mut g) = self.strata_tune_out.lock() {
                        g.clear();
                    }
                    if let Ok(mut g) = self.strata_tune_done.lock() {
                        *g = None;
                    }
                    let args: Vec<String> = vec![
                        "tune".into(),
                        "auto".into(),
                        model.clone(),
                        "--mode".into(),
                        self.strata_mode.clone(),
                        "--goal".into(),
                        self.strata_goal.clone(),
                        "--use".into(),
                        self.strata_use.clone(),
                        "--output".into(),
                        "human".into(),
                    ];
                    let out = self.strata_tune_out.clone();
                    let done = self.strata_tune_done.clone();
                    let busy_flag = self.strata_tune_busy.clone();
                    let ctx = ui.ctx().clone();
                    let bin2 = bin.clone();
                    let skey2 = skey.clone();
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(busy_flag);
                        let started = std::time::Instant::now();
                        let mut cmd = if bin2.ends_with(".cmd") || bin2.ends_with(".bat") {
                            let mut c = crate::proc::hidden(crate::proc::sys_tool("cmd"));
                            c.arg("/c").arg(&bin2);
                            c
                        } else {
                            crate::proc::hidden(&bin2)
                        };
                        cmd.args(&args)
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::piped())
                            .stderr(std::process::Stdio::piped());
                        let (ok, summary) = match cmd.spawn() {
                            Ok(mut child) => {
                                let tune_pid_key = format!("tune:{}", skey2);
                                script::record_launch_pid(&tune_pid_key, child.id());
                                let err_handle = child.stderr.take().map(|err| {
                                    let out2 = out.clone();
                                    std::thread::spawn(move || Self::pump_output(err, out2))
                                });
                                if let Some(stdout) = child.stdout.take() {
                                    Self::pump_output(stdout, out.clone());
                                }
                                let code = child.wait().map(|st| st.code().unwrap_or(-1)).unwrap_or(-1);
                                if let Some(h) = err_handle {
                                    let _ = h.join();
                                }
                                script::clear_launch_pid(&tune_pid_key);
                                if code == 0 {
                                    (
                                        true,
                                        crate::tf!(
                                            "调参完成，已保存 preset（用时 {} 分）",
                                            started.elapsed().as_secs() / 60
                                        ),
                                    )
                                } else {
                                    (
                                        false,
                                        crate::tf!("调参失败（退出码 {}），看下面的输出", code),
                                    )
                                }
                            }
                            Err(e) => (false, crate::tf!("启动失败：{}", e)),
                        };
                        if let Ok(mut g) = done.lock() {
                            *g = Some((skey2, ok, summary));
                        }
                        ctx.request_repaint();
                    });
                    self.set_msg(crate::tf!("已开始调参（{}），会跑一段时间", self.strata_mode.clone()), false);
                }
            }
            if busy || plan_busy {
                ui.spinner();
                ui.label(egui::RichText::new(if busy { i18n::t("调参中…") } else { i18n::t("生成计划中…") }).weak());
            }
        });

        if let Some((plan_key, plan)) = &self.strata_plan {
            if plan_key == &skey {
                ui.add_space(8.0);
                theme::section(ui, i18n::t("计划"));
                egui::ScrollArea::vertical()
                    .id_salt("strata_plan")
                    .max_height(200.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(plan).monospace().size(12.0));
                    });
            }
        }

        let tune_matches = self
            .strata_tune_key
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .as_deref()
            == Some(skey.as_str());
        let out_text = if tune_matches {
            self.strata_tune_out
                .lock()
                .ok()
                .map(|g| g.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let done = self
            .strata_tune_done
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .filter(|(k, _, _)| k == &skey);
        if !out_text.trim().is_empty() || done.is_some() {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                theme::section(ui, i18n::t("调参输出"));
                if !out_text.trim().is_empty() && ui.small_button(i18n::t("复制全部")).clicked() {
                    ui.ctx().copy_text(out_text.clone());
                    self.set_msg(i18n::t("已复制全部日志"), false);
                }
            });
            if let Some((_, ok, d)) = done {
                ui.colored_label(
                    if ok {
                        egui::Color32::from_rgb(70, 200, 120)
                    } else {
                        egui::Color32::from_rgb(210, 140, 50)
                    },
                    d,
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("strata_out")
                .max_height(220.0)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(&out_text).monospace().size(11.0));
                });
        }

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(i18n::t("调参期间会独占显卡并反复起停引擎，别同时开别的模型；结果存成 preset 后，下次启动会自动带上"))
                .weak()
                .size(11.0),
        );
    }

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
            let content = s.read_content();
            let parsed = TuneParams::from_content_in(&content, s.path.parent());
            self.tune_origin = Some(parsed.clone());
            self.tune_params = Some(parsed);
        }
        let custom_llama_presets: Vec<(String, model_store::ModelParams)> = self
            .model_store
            .presets
            .iter()
            .filter(|pr| pr.engine == "llama")
            .map(|pr| (pr.name.clone(), pr.params.clone()))
            .collect();
        let linked_model_name: Option<String> = script_model_path_cached(s).and_then(|mp| {
            self.model_store
                .models
                .iter()
                .find(|m| super::library::same_model_path(&m.path, &mp))
                .map(|m| m.name.clone())
        });
        let mut tune_pending_msg: Option<(String, bool)> = None;
        let mut save_llama_preset: Option<(String, TuneParams)> = None;
        let mut sync_to_model: Option<(String, TuneParams)> = None;
        let params = self.tune_params.get_or_insert_with(TuneParams::default);
        let origin = self.tune_origin.clone().unwrap_or_default();

        ui.label(egui::RichText::new(i18n::t("只填想改的项，留空 = 用脚本原值；改动会标黄，脚本里没有的项会自动追加")).weak());
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("场景预设")).weak());
            if ui
                .small_button(i18n::t("超长上下文省显存"))
                .on_hover_text(i18n::t("q4_0 KV + FlashAttn + 显存自适应 + 上下文滚动 + 单并发"))
                .clicked()
            {
                params.kv = "q4_0".to_string();
                params.fa = "on".to_string();
                params.fit = "on".to_string();
                params.context_shift = "on".to_string();
                params.parallel = "1".to_string();
            }
            if ui
                .small_button(i18n::t("代码 / 思考优先"))
                .on_hover_text(i18n::t("q8_0 KV + FlashAttn + 开启思考(deepseek) + Jinja + 缓存复用 256"))
                .clicked()
            {
                params.kv = "q8_0".to_string();
                params.fa = "on".to_string();
                params.think = "on".to_string();
                params.reasoning_format = "deepseek".to_string();
                params.jinja = true;
                params.cache_reuse = "256".to_string();
                params.parallel = "1".to_string();
            }
            if ui
                .small_button(i18n::t("Qwen4 / 3.5 推荐"))
                .on_hover_text(i18n::t("64k 上下文 + q8_0 KV + FlashAttn + Jinja + deepseek 思考格式 + 缓存复用 256 + 单并发"))
                .clicked()
            {
                if params.ctx.trim().is_empty() {
                    params.ctx = "65536".to_string();
                }
                params.kv = "q8_0".to_string();
                params.fa = "on".to_string();
                params.think = "on".to_string();
                params.reasoning_format = "deepseek".to_string();
                params.jinja = true;
                params.cache_reuse = "256".to_string();
                params.parallel = "1".to_string();
            }
            if ui
                .small_button(i18n::t("多并发服务"))
                .on_hover_text(i18n::t("q8_0 KV + FlashAttn + 统一共享 KV + 4 并发 + 8G Prompt 缓存"))
                .clicked()
            {
                params.kv = "q8_0".to_string();
                params.fa = "on".to_string();
                params.kv_unified = "on".to_string();
                params.parallel = "4".to_string();
                params.cache_ram = "8192".to_string();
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
                    apply_model_preset_to_tune(params, pparams);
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
                let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let trimmed = self.preset_name_buf.trim().to_string();
                if ui.add_enabled(!trimmed.is_empty(), egui::Button::new(i18n::t("保存预设"))).clicked()
                    || (enter && !trimmed.is_empty())
                {
                    save_llama_preset = Some((trimmed, params.clone()));
                    ui.close_menu();
                }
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
                        .unwrap_or_else(|| {
                            if meta.context_length > 0 {
                                meta.context_length.min(32768)
                            } else {
                                8192
                            }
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
                    let mm_raw = if params.vision == "off" {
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
                    let comp_sz = file_size_cached(mm_raw)
                        .saturating_add(file_size_cached(sh_raw))
                        .saturating_add(mtp_extra);
                    let (w_b, kv_b, tot_b) = script::estimate_vram_usage(
                        eff_sz.saturating_add(comp_sz),
                        kv_per_tok,
                        ctx_tokens,
                        kv_raw,
                        parallel,
                        kv_unified,
                    );
                    let tot_gb = tot_b as f64 / (1024.0 * 1024.0 * 1024.0);
                    let th = theme::Theme::from_ctx(ui.ctx());
                    let total_vram_gb = super::library::parse_total_vram_gb(&self.status.vram);
                    let color = if let Some(vgb) = total_vram_gb {
                        let budget = vgb * if cfg!(target_os = "macos") { 0.75 } else { 0.92 };
                        if tot_gb <= budget * 0.90 {
                            egui::Color32::from_rgb(70, 200, 120)
                        } else if tot_gb <= budget * 1.25 {
                            egui::Color32::from_rgb(230, 180, 60)
                        } else {
                            theme::ERR
                        }
                    } else {
                        th.text
                    };
                    let kv_tag = if kv_raw.trim().is_empty() {
                        "f16"
                    } else {
                        kv_raw.trim()
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("实时显存预估")).weak().size(11.5));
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
                        ui.label(egui::RichText::new(est_txt).size(11.5).color(color));
                    });
                    ui.add_space(4.0);
                }
            }
        }

        // 布局：每行 [标签 | 输入框 | 原值提示]
        let none_lbl = i18n::t("无");
        let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        let mut pick_script_mmproj = false;
        let mut pick_script_shard = false;
        egui::Grid::new("tune_grid")
            .num_columns(3)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let fields: Vec<(&str, &str, &mut String, &str)> = vec![
                    (i18n::t("上下文 ctx"), i18n::t("单次对话最大上下文长度（token 数），越大越占显存"), &mut params.ctx, &origin.ctx),
                    (i18n::t("KV 缓存 kv"), i18n::t("KV Cache 量化精度（f16/bf16/q8_0/q5_0/q4_0），q8_0 几乎无损且省一半 KV 显存"), &mut params.kv, &origin.kv),
                    (i18n::t("GPU 层数 ngl"), i18n::t("卸载到 GPU 显存的模型层数；99 表示全放 GPU，0 表示纯 CPU"), &mut params.ngl, &origin.ngl),
                    (i18n::t("线程 threads"), i18n::t("CPU 推理线程数，建议设为 CPU 物理核心数"), &mut params.threads, &origin.threads),
                    (i18n::t("批大小 batch"), i18n::t("逻辑批处理大小，影响长提示词预填吞吐，常用 2048"), &mut params.batch, &origin.batch),
                    (i18n::t("物理批大小 (-ub)"), i18n::t("单次前向计算的物理微批大小（如 512/1024），适当调大可加快预填"), &mut params.ubatch, &origin.ubatch),
                    (i18n::t("并行槽 parallel"), i18n::t("同时处理的并发请求槽位数，单人使用建议 1"), &mut params.parallel, &origin.parallel),
                    (i18n::t("MoE CPU 卸载 (--n-cpu-moe)"), i18n::t("将大 MoE 模型前 N 层专家权重放内存由 CPU 计算，显著省显存"), &mut params.n_cpu_moe, &origin.n_cpu_moe),
                    (i18n::t("自适应余量 (--fit-target)"), i18n::t("--fit 模式每张显卡预留的显存安全余量（MiB，如 1024）"), &mut params.fit_target, &origin.fit_target),
                    (i18n::t("自适应最小 ctx (--fit-ctx)"), i18n::t("--fit 自动缩减上下文时允许的最小长度（如 4096）"), &mut params.fit_ctx, &origin.fit_ctx),
                    (i18n::t("Prompt 缓存 (--cache-ram)"), i18n::t("内存中缓存历史 Prompt KV 的上限（MiB）；0 关闭，-1 不限"), &mut params.cache_ram, &origin.cache_ram),
                    (i18n::t("缓存位移复用 (--cache-reuse)"), i18n::t("切换系统提示词或截断历史时按最小块复用已有 KV 缓存"), &mut params.cache_reuse, &origin.cache_reuse),
                    (i18n::t("思考预算 (--reasoning-budget)"), i18n::t("深度思考 token 上限：-1 不限，0 立即停止思考，正数为上限"), &mut params.reasoning_budget, &origin.reasoning_budget),
                    (i18n::t("多卡切分 (--split-mode)"), i18n::t("多卡策略：layer 按层切分（推荐）、row 张量并行、none 仅主卡"), &mut params.split_mode, &origin.split_mode),
                    (i18n::t("主卡 (--main-gpu)"), i18n::t("指定主显卡序号（从 0 开始）"), &mut params.main_gpu, &origin.main_gpu),
                    ("API Key (--api-key)", i18n::t("为 OpenAI 兼容接口设置 Bearer 访问密钥，留空不鉴权"), &mut params.api_key, &origin.api_key),
                ];

                let normal_text = ui.visuals().text_color();
                for (label, tip, val, origin_val) in fields {
                    param_label(ui, label, tip);
                    // 判断是否改动（标黄）
                    let changed = !val.is_empty() && val != origin_val;
                    let text_color = if changed {
                        egui::Color32::from_rgb(230, 180, 60)
                    } else {
                        normal_text
                    };
                    let mut te = egui::TextEdit::singleline(val)
                        .hint_text(i18n::t("留空=原值"))
                        .text_color(text_color)
                        .desired_width(140.0);
                    if label.starts_with("API Key") {
                        te = te.password(true);
                    }
                    ui.add(te);
                    ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin_val.is_empty() { none_lbl } else { origin_val })).weak());
                    ui.end_row();
                }

                // FA 选项（支持 auto / on / off）
                param_label(
                    ui,
                    i18n::t("FlashAttn fa"),
                    i18n::t("Flash Attention 加速：显著降低长上下文显存占用并提升速度，建议开启或 auto"),
                );
                ui.horizontal(|ui| {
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
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.fa.is_empty() { none_lbl } else { &origin.fa })).weak());
                ui.end_row();

                // 统一共享 KV 池
                param_label(
                    ui,
                    i18n::t("统一共享 KV (--kv-unified)"),
                    i18n::t("多个并发槽位共享同一块 KV 缓存池，提升显存利用率"),
                );
                ui.horizontal(|ui| {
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
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.kv_unified.is_empty() { none_lbl } else { &origin.kv_unified })).weak());
                ui.end_row();

                // 上下文滚动
                param_label(
                    ui,
                    i18n::t("上下文滚动 (--context-shift)"),
                    i18n::t("对话超过上下文上限时自动滑动窗口丢弃最早内容，避免报错中断"),
                );
                ui.horizontal(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("on", i18n::t("开启")),
                        ("off", i18n::t("关闭")),
                    ] {
                        if theme::pill(ui, l, params.context_shift.trim().eq_ignore_ascii_case(v)).clicked() {
                            params.context_shift = v.to_string();
                        }
                    }
                });
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.context_shift.is_empty() { none_lbl } else { &origin.context_shift })).weak());
                ui.end_row();

                // fit 显存自适应开关
                param_label(
                    ui,
                    i18n::t("显存自适应 (--fit)"),
                    i18n::t("启动时自动测量可用显存，动态调整 GPU 层数与上下文长度防止 OOM"),
                );
                ui.horizontal(|ui| {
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
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.fit.is_empty() { none_lbl } else { &origin.fit })).weak());
                ui.end_row();

                // think 开关
                param_label(
                    ui,
                    i18n::t("思考 think"),
                    i18n::t("控制支持深度思考的模型（如 DeepSeek-R1 / Qwen3）是否输出思考过程"),
                );
                ui.horizontal(|ui| {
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
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.think.is_empty() { none_lbl } else { &origin.think })).weak());
                ui.end_row();

                // 思考输出格式
                param_label(
                    ui,
                    i18n::t("思考格式 (--reasoning-format)"),
                    i18n::t("指定思考内容在 OpenAI API 中的返回字段格式（如 deepseek 拆分为 reasoning_content）"),
                );
                ui.horizontal(|ui| {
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
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.reasoning_format.is_empty() { none_lbl } else { &origin.reasoning_format })).weak());
                ui.end_row();

                // 思考强度
                param_label(
                    ui,
                    i18n::t("思考强度 (--reasoning-effort)"),
                    i18n::t("控制推理深度档位（minimal → max），越高思考越充分但耗时更长"),
                );
                ui.horizontal(|ui| {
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
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.reasoning_effort.is_empty() { none_lbl } else { &origin.reasoning_effort })).weak());
                ui.end_row();

                // 投机解码类型 (--spec-type)
                param_label(
                    ui,
                    i18n::t("投机解码 (--spec-type)"),
                    i18n::t("Qwen4 内置 MTP 投机解码选 draft-mtp（约占 0.49 GB 显存），也支持 ngram-simple / ngram-map-k / ngram-mod"),
                );
                ui.horizontal_wrapped(|ui| {
                    for (v, l) in [
                        ("", i18n::t("引擎默认")),
                        ("draft-mtp", "draft-mtp"),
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
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.spec_type.is_empty() { none_lbl } else { &origin.spec_type })).weak());
                ui.end_row();

                // 投机步数 (--spec-draft-n-max)
                param_label(
                    ui,
                    i18n::t("投机步数 (--spec-draft-n-max)"),
                    i18n::t("投机解码单步最多预测的草稿 token 数（Qwen4 draft-mtp 推荐 3）"),
                );
                ui.horizontal(|ui| {
                    for v in ["3", "4", "8", "16"] {
                        if theme::pill(ui, v, params.spec_draft_n_max.trim() == v).clicked() {
                            params.spec_draft_n_max = v.to_string();
                        }
                    }
                    let changed = !params.spec_draft_n_max.is_empty()
                        && params.spec_draft_n_max != origin.spec_draft_n_max;
                    let mut te = egui::TextEdit::singleline(&mut params.spec_draft_n_max)
                        .hint_text("3")
                        .desired_width(60.0);
                    if changed {
                        te = te.text_color(egui::Color32::from_rgb(230, 180, 60));
                    }
                    ui.add(te);
                });
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.spec_draft_n_max.is_empty() { none_lbl } else { &origin.spec_draft_n_max })).weak());
                ui.end_row();

                // vision 开关
                param_label(
                    ui,
                    i18n::t("视觉 vision"),
                    i18n::t("开启后加载 --mmproj 视觉投影文件以支持看图"),
                );
                let mut vision_on = params.vision == "on";
                let vision_changed = !params.vision.is_empty() && params.vision != origin.vision;
                let resp = ui.checkbox(&mut vision_on, if vision_changed { i18n::t("开（已改）") } else { i18n::t("开") });
                if resp.changed() {
                    params.vision = if vision_on { "on".to_string() } else { "off".to_string() };
                }
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.vision.is_empty() { none_lbl } else { &origin.vision })).weak());
                ui.end_row();

                // 自定义 --mmproj 文件路径
                param_label(
                    ui,
                    i18n::t("视觉文件 (--mmproj)"),
                    i18n::t("指定任意目录下的 mmproj-*.gguf 视觉投影文件，保存后写入脚本的 --mmproj 参数"),
                );
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let mm_changed = params.mmproj.trim() != origin.mmproj.trim();
                        let mut te = egui::TextEdit::singleline(&mut params.mmproj)
                            .hint_text(i18n::t("可选，支持浏览任意目录下的 mmproj-*.gguf"))
                            .desired_width((ui.available_width() - 140.0).clamp(140.0, 260.0));
                        if mm_changed {
                            te = te.text_color(egui::Color32::from_rgb(230, 180, 60));
                        }
                        ui.add(te);
                        if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                            pick_script_mmproj = true;
                        }
                        if !params.mmproj.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                            params.mmproj.clear();
                            params.vision = "off".to_string();
                        }
                    });
                    mmproj_missing_warn(ui, &params.mmproj);
                });
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.mmproj.is_empty() { none_lbl } else { &origin.mmproj })).weak());
                ui.end_row();

                // 自定义 --shard 伴随分片 / N-gram 文件路径
                param_label(
                    ui,
                    i18n::t("伴随分片 / N-gram (--shard)"),
                    i18n::t("Qwen4 等模型的附加分片或 N-gram GGUF 文件路径，保存后写入脚本的 --shard 参数"),
                );
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let sh_changed = params.shard.trim() != origin.shard.trim();
                        let mut te = egui::TextEdit::singleline(&mut params.shard)
                            .hint_text(i18n::t("可选，如 ngram/*-ngram-*.gguf"))
                            .desired_width((ui.available_width() - 140.0).clamp(140.0, 260.0));
                        if sh_changed {
                            te = te.text_color(egui::Color32::from_rgb(230, 180, 60));
                        }
                        ui.add(te);
                        if ui.add_enabled(!picking, egui::Button::new(i18n::t("浏览…"))).clicked() {
                            pick_script_shard = true;
                        }
                        if !params.shard.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
                            params.shard.clear();
                        }
                    });
                    companion_missing_warn(ui, &params.shard);
                });
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.shard.is_empty() { none_lbl } else { &origin.shard })).weak());
                ui.end_row();
            });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut params.jinja, "--jinja")
                .on_hover_text(i18n::t("启用 GGUF 内置 Jinja 聊天模板（工具调用与深度思考模型建议开启）"));
            ui.checkbox(&mut params.no_mmap, "--no-mmap")
                .on_hover_text(i18n::t("禁用内存映射，一次性读入内存；机械硬盘或部分系统下可减少加载卡顿"));
            ui.checkbox(&mut params.mlock, "--mlock")
                .on_hover_text(i18n::t("将模型权重锁定在物理内存中，防止系统将其换出到磁盘"));
            ui.checkbox(&mut params.no_warmup, "--no-warmup")
                .on_hover_text(i18n::t("跳过启动时的空跑预热，加快冷启动速度"));
        });

        ui.add_space(10.0);
        let mut tune_reset = false;
        ui.horizontal(|ui| {
            if ui.button(i18n::t("保存并应用")).clicked() {
                let trimmed_key = params.api_key.trim().to_string();
                if !script::valid_api_key(&trimmed_key) {
                    tune_pending_msg = Some((
                        i18n::t("API Key 不能包含空格、引号或特殊符号").to_string(),
                        true,
                    ));
                } else {
                    params.api_key = trimmed_key;
                    let content = s.read_content();
                    let new_content = script::apply_tune(&content, params);
                    match s.write_content(&new_content) {
                        Ok(_) => {
                            tune_pending_msg = Some((
                                crate::tf!("已保存 {} 号参数，下次启动生效", s.num),
                                false,
                            ));
                            tune_reset = true;
                        }
                        Err(e) => {
                            tune_pending_msg = Some((crate::tf!("保存失败：{}", e), true));
                        }
                    }
                }
            }
            if ui.button(i18n::t("还原")).clicked() {
                tune_reset = true;
            }
            if let Some(ref mname) = linked_model_name {
                if ui
                    .button(i18n::t("同步到模型库"))
                    .on_hover_text(crate::tf!("将当前调参写回模型库中的同名模型「{}」", mname))
                    .clicked()
                {
                    sync_to_model = Some((mname.clone(), params.clone()));
                }
            }
        });
        ui.label(egui::RichText::new(i18n::t("注意：vision/fa 等开关改动后，需重启模型才生效")).weak());

        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("一键优化（实测基准）")).strong());
        ui.label(egui::RichText::new(i18n::t("跑 llama-bench 对比 GPU/CPU、FlashAttn 开关的实测速度，选最优")).weak());
        ui.add_space(4.0);

        let mut do_bench = false;
        // 一键优化按钮
        if self.bench_running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(&self.bench_msg);
            });
        } else {
            if ui.add_sized([160.0, 36.0], egui::Button::new(i18n::t("一键优化"))).clicked() {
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
                    ui.horizontal(|ui| {
                        let mark = if i == 0 { "🏆" } else { "  " };
                        let color = if i == 0 {
                            egui::Color32::from_rgb(80, 200, 120)
                        } else {
                            normal_text
                        };
                        ui.label(
                            egui::RichText::new(format!("{} {} : {:.1} t/s", mark, r.label, r.tps))
                                .color(color),
                        );
                    });
                }
                if !results.is_empty() {
                    let best = &results[0];
                    ui.horizontal(|ui| {
                        if ui.button(crate::tf!("应用最优（{}）", best.label)).clicked() {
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
                crate::tf!("已填入最优参数 ngl={} fa={}，点「保存并应用」生效", ngl, fa),
                false,
            ));
        }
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
        if tune_reset {
            self.tune_num = None;
            invalidate_script_health_cache(&s.path);
        }
        if let Some((name, tp)) = save_llama_preset {
            self.model_store.upsert_preset(model_store::TunePreset {
                name: name.clone(),
                engine: "llama".to_string(),
                params: tune_params_to_model_params(&tp),
            });
            self.preset_name_buf.clear();
            if self.save_models() {
                tune_pending_msg = Some((crate::tf!("已保存自定义预设：{}", name), false));
            }
        }
        if let Some((mname, tp)) = sync_to_model {
            let trimmed_key = tp.api_key.trim();
            if !script::valid_api_key(trimmed_key) {
                tune_pending_msg = Some((
                    i18n::t("API Key 不能包含空格、引号或特殊符号").to_string(),
                    true,
                ));
            } else if let Some(entry) = self
                .model_store
                .models
                .iter_mut()
                .find(|x| x.name == mname)
            {
                sync_tune_params_to_model(entry, &tp);
                if self.save_models() {
                    self.edit_key = None;
                    tune_pending_msg = Some((crate::tf!("已将参数同步到模型库：{}", mname), false));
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
