//! 模型库 Strata 引擎调参页。

use super::{render_vram_estimate_row, tune_label_width, tune_row, tune_row_plain};
use crate::*;
use egui_phosphor::regular as icons;

impl App {
    pub(super) fn model_tune_strata(&mut self, ui: &mut egui::Ui, m: &model_store::LlamaModel) {
        egui::ScrollArea::vertical()
            .id_salt("strata_model_tune_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "Strata 自己分配显存与专家路由，无需调 ngl / fa / 批大小；支持新版 Strata 全部启动参数与加速开关，修改即时自动保存。",
                        ))
                        .weak()
                        .size(12.0),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);

                // 与详情页共用 self.m_edit 跨帧缓冲，消除切页回写旧值与文本框逐帧重置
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
                let dark = ui.visuals().dark_mode;
                let mut_busy = self.engine_action_busy()
                    || self.engine_job.running
                    || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.bench_running;

                let strata_bin = self.strata_bin_cached();
                let matched_cfg = matched_strata_cfg_cached(ui.ctx(), &m.path, &strata_bin);
                if let Some(ref cfg_path) = matched_cfg {
                    let cfg_name = cfg_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("strata.json")
                        .to_string();
                    let mut write_json = false;
                    let mut reload_json = false;
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(crate::tf!(
                                    "直启将复用已安装的 Strata 运行配置：{}",
                                    cfg_name
                                ))
                                .size(11.5),
                            )
                            .wrap(),
                        )
                        .on_hover_text(cfg_path.display().to_string());
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(
                                &mut self.strata_auto_sync_json,
                                i18n::t("改参自动写回关联 JSON"),
                            )
                            .on_hover_text(i18n::t(
                                "开启后修改下方 Strata 参数会自动同步到该 JSON，确保下次直启真正生效",
                            ));
                            if theme::small_soft_accent_button_enabled(
                                ui,
                                !mut_busy,
                                icons::FLOPPY_DISK,
                                i18n::t("立即写入关联 JSON"),
                            )
                            .on_disabled_hover_text(i18n::t("引擎或后台任务执行中，请稍候"))
                            .clicked()
                            {
                                write_json = true;
                            }
                            if theme::small_icon_button_enabled(
                                ui,
                                !mut_busy,
                                icons::ARROWS_CLOCKWISE,
                                i18n::t("从关联 JSON 重新读取"),
                                false,
                            )
                            .on_disabled_hover_text(i18n::t("引擎或后台任务执行中，请稍候"))
                            .clicked()
                            {
                                reload_json = true;
                            }
                        });
                    });
                    if write_json {
                        let mut trimmed = self.m_edit.clone();
                        trimmed.ctx = trimmed.ctx.trim().to_string();
                        trimmed.parallel = trimmed.parallel.trim().to_string();
                        trimmed.gpu = trimmed.gpu.trim().to_string();
                        trimmed.idle_unload = trimmed.idle_unload.trim().to_string();
                        trimmed.kv_resident = trimmed.kv_resident.trim().to_string();
                        trimmed.ram_keep_gib = trimmed.ram_keep_gib.trim().to_string();
                        trimmed.ple_gguf = trimmed.ple_gguf.trim().to_string();
                        trimmed.ngram = trimmed.ngram.trim().to_string();
                        trimmed.api_key = trimmed.api_key.trim().to_string();
                        trimmed.reasoning = trimmed.reasoning.trim().to_ascii_lowercase();
                        let cfg_eff_shape = strata_cfg_effort_shape_cached(ui.ctx(), cfg_path)
                            .or_else(|| model_store::known_strata_shape(m));
                        trimmed.reasoning_effort = match cfg_eff_shape {
                            Some(eff_shape) => model_store::normalize_effort_for_strata_shape(
                                &trimmed.reasoning_effort,
                                &eff_shape,
                            )
                            .unwrap_or_default(),
                            None => script::normalize_strata_effort_union(&trimmed.reasoning_effort),
                        };
                        let mtp_v = trimmed.mtp.trim().to_ascii_lowercase();
                        trimmed.mtp = if matches!(mtp_v.as_str(), "on" | "off" | "auto") {
                            mtp_v
                        } else {
                            String::new()
                        };
                        trimmed.qwen4_route.clear();
                        let ctx_ok = trimmed.ctx.is_empty()
                            || script::ctx_label_tokens(&trimmed.ctx)
                                .and_then(|s| s.parse::<u64>().ok())
                                .is_some_and(|n| n > 0);
                        let par_ok = trimmed.parallel.is_empty()
                            || trimmed
                                .parallel
                                .parse::<u32>()
                                .is_ok_and(|n| (1..=64).contains(&n));
                        let kvr_ok = trimmed.kv_resident.is_empty()
                            || script::ctx_label_tokens(&trimmed.kv_resident).is_some()
                            || trimmed.kv_resident.parse::<u64>().is_ok_and(|n| n > 0);
                        let idle_ok = trimmed.idle_unload.is_empty()
                            || trimmed.idle_unload.parse::<u64>().is_ok();
                        let rk_ok = trimmed.ram_keep_gib.is_empty()
                            || trimmed
                                .ram_keep_gib
                                .parse::<f64>()
                                .is_ok_and(|n| n.is_finite() && n > 0.0);
                        if !trimmed.no_api_key && !script::valid_api_key(&trimmed.api_key) {
                            self.set_msg(i18n::t("API Key 不能包含空格、引号或特殊符号"), true);
                        } else if !ctx_ok {
                            self.set_msg(i18n::t("上下文需为正整数或如 128k"), true);
                        } else if !par_ok {
                            self.set_msg(i18n::t("并行槽需为 1~64 整数"), true);
                        } else if !kvr_ok {
                            self.set_msg(i18n::t("流式 KV 常驻需为非负整数（0=关闭自动常驻）或如 32k，留空为默认"), true);
                        } else if !idle_ok {
                            self.set_msg(i18n::t("空闲自动卸载需为非负整数（分钟），留空为常驻"), true);
                        } else if !rk_ok {
                            self.set_msg(i18n::t("内存预留需为正数（如 16 或 24），留空为默认"), true);
                        } else {
                            let sp = script::model_params_to_strata_params(&trimmed);
                            match script::save_strata_params_to_config(cfg_path, &sp) {
                                Ok(ignored) => {
                                    invalidate_strata_cfg_companions_cache(cfg_path);
                                    invalidate_matched_strata_cfg_cache();
                                    if self.strata_cfg_path.as_deref() == Some(cfg_path.as_path()) {
                                        if self.strata_extra_cfg == self.strata_extra_saved {
                                            if let Some(ex) = script::load_strata_extra_from_config(cfg_path) {
                                                self.strata_extra_cfg = ex.clone();
                                                self.strata_extra_saved = ex;
                                            }
                                        }
                                        if self.strata_vision_cfg == self.strata_vision_saved {
                                            if let Some(vis) = script::load_strata_vision_from_config(cfg_path) {
                                                self.strata_vision_cfg = vis.clone();
                                                self.strata_vision_saved = vis;
                                            }
                                        }
                                    }
                                    let note = if ignored.is_empty() {
                                        String::new()
                                    } else {
                                        crate::tf!("；该脚本形态不支持：{}", ignored.join("、"))
                                    };
                                    self.set_msg(
                                        crate::tf!("已将参数写回 {}，下次启动生效{}", cfg_name, note),
                                        false,
                                    );
                                }
                                Err(e) => self.set_msg(crate::tf!("保存失败：{}", e), true),
                            }
                        }
                    }
                    if reload_json {
                        if let Some(idx) =
                            self.model_store.models.iter().position(|x| x.name == m.name)
                        {
                            let prev = self.model_store.models[idx].clone();
                            let applied = {
                                let entry = &mut self.model_store.models[idx];
                                script::apply_strata_config_to_model(
                                    cfg_path,
                                    &mut entry.params,
                                    &mut entry.mmproj,
                                )
                            };
                            if applied {
                                let entry = &mut self.model_store.models[idx];
                                if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                                    entry.sync_active_profile();
                                }
                                let new_params = entry.params.clone();
                                let new_mmproj = entry.mmproj.clone();
                                if self.save_models() {
                                    if prev.mmproj != new_mmproj {
                                        invalidate_file_exists_cache(&prev.mmproj);
                                        invalidate_file_exists_cache(&new_mmproj);
                                    }
                                    if prev.params.ple_gguf != new_params.ple_gguf {
                                        invalidate_file_exists_cache(&prev.params.ple_gguf);
                                        invalidate_file_exists_cache(&new_params.ple_gguf);
                                    }
                                    if prev.params.ngram != new_params.ngram {
                                        invalidate_file_exists_cache(&prev.params.ngram);
                                        invalidate_file_exists_cache(&new_params.ngram);
                                    }
                                    self.m_edit = new_params;
                                    self.edit_mmproj = new_mmproj;
                                    invalidate_strata_cfg_companions_cache(cfg_path);
                                    invalidate_matched_strata_cfg_cache();
                                    self.strata_cfg_path = Some(cfg_path.to_path_buf());
                                    self.strata_meta_path = None;
                                    self.strata_params_num = None;
                                    self.strata_extra_cfg =
                                        script::load_strata_extra_from_config(cfg_path)
                                            .unwrap_or_default();
                                    self.strata_extra_saved = self.strata_extra_cfg.clone();
                                    self.strata_extra_origin = self.strata_extra_cfg.clone();
                                    self.strata_vision_cfg =
                                        script::load_strata_vision_from_config(cfg_path)
                                            .unwrap_or_default();
                                    self.strata_vision_saved = self.strata_vision_cfg.clone();
                                    self.sync_router();
                                    self.set_msg(
                                        crate::tf!("已从 {} 重新读取 Strata 参数", cfg_name),
                                        false,
                                    );
                                } else {
                                    self.model_store.models[idx] = prev;
                                }
                            } else {
                                self.set_msg(
                                    crate::tf!("未能从 {} 读取 Strata 参数", cfg_name),
                                    true,
                                );
                            }
                        }
                    }
                    ui.add_space(4.0);
                }

                // 常用场景一键预设
                ui.add_enabled_ui(!mut_busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let (_, total_vram) =
                        crate::ui::panels::telemetry_chart::parse_vram_pair(&self.status.vram);
                    if total_vram > 0.0
                        && theme::small_soft_accent_button(
                            ui,
                            icons::SPARKLE,
                            &crate::tf!("按本机 {}G 显存配参", format!("{:.0}", total_vram)),
                        )
                        .on_hover_text(i18n::t("根据本机显存与模型权重大小，一键填入最优安全的 Strata ctx / KV / 卸载参数"))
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
                            "",
                        );
                        let (gpu_weight, _) = estimate_gpu_weight_bytes_with_resolved(
                            m,
                            &self.m_edit,
                            eff_sz,
                            resolved.as_ref(),
                            |p| file_size_async_cached(ui.ctx(), p),
                        );
                        // Strata 0.2.34：Qwen4 全平台固定走主引擎 strata，不再有 q4-lite 独立引擎 / 路由开关；
                        // 推荐配参时 Qwen4 仍禁用仅 Inkling/兼容引擎支持的 --kv-offload / --turbo，但主引擎的 --kv-resident 可用。
                        let si = script::identify_strata_model(m);
                        let is_qwen4 = si
                            .as_ref()
                            .is_some_and(|s| s.component.eq_ignore_ascii_case("strata-q4-lite"));
                        let is_other_shape = si.as_ref().is_some_and(|s| {
                            matches!(
                                s.component.to_ascii_lowercase().as_str(),
                                "strata-nemochonk"
                                    | "strata-glimmer"
                                    | "strata-dsv41"
                                    | "strata-hy4"
                                    | "strata-ling32"
                            )
                        });
                        let has_gpu_vision = !self.edit_mmproj.trim().is_empty()
                            && !self.m_edit.vision.trim().eq_ignore_ascii_case("off")
                            && !self.m_edit.vision.trim().eq_ignore_ascii_case("cpu");
                        let (rec, desc) = recommend_optimal_params_with_strata_caps(
                            &self.m_edit,
                            gpu_weight,
                            has_gpu_vision,
                            meta.as_ref(),
                            f64::from(total_vram),
                            true,
                            !is_qwen4 && !is_other_shape,
                            si.as_ref().is_none_or(|s| {
                                !matches!(
                                    s.component.to_ascii_lowercase().as_str(),
                                    "strata-glimmer" | "strata-dsv41" | "strata-ling32"
                                )
                            }),
                        );
                        self.m_edit = rec;
                        dirty = true;
                        self.set_msg(crate::tf!("已按本机显存推荐配参：{}", desc), false);
                    }
                    ui.label(egui::RichText::new(i18n::t("场景预设")).weak());
                    if ui
                        .small_button(i18n::t("超长上下文省显存"))
                        .on_hover_text(i18n::t("256k 上下文 + q4_0 KV + KV 自动卸载 + 单并发"))
                        .clicked()
                    {
                        script::StrataScenePreset::LongCtx.apply_to_model_params(&mut self.m_edit);
                        dirty = true;
                    }
                    if ui
                        .small_button(i18n::t("代码 / 速度优先"))
                        .on_hover_text(i18n::t("128k 上下文 + int8 KV + 自动预测草稿 + --turbo + 单并发"))
                        .clicked()
                    {
                        script::StrataScenePreset::CodeSpeed.apply_to_model_params(&mut self.m_edit);
                        dirty = true;
                    }
                    if ui
                        .small_button(i18n::t("Qwen4-35B 推荐"))
                        .on_hover_text(i18n::t("64k 上下文 + int8 KV + 阿里官方新版 MTP 草稿 + 单并发"))
                        .clicked()
                    {
                        script::StrataScenePreset::Qwen4Mtp.apply_to_model_params(&mut self.m_edit);
                        dirty = true;
                    }
                    if ui
                        .small_button(i18n::t("Qwen4 DFlash2 加速"))
                        .on_hover_text(i18n::t("Strata 0.2.37+（CUDA / HIP / SYCL / Metal 4）Qwen4 DFlash2 投机采样器（约占 0.8GB）：64k + int8 KV + dflash2"))
                        .clicked()
                    {
                        script::StrataScenePreset::Qwen4DFlash2.apply_to_model_params(&mut self.m_edit);
                        dirty = true;
                    }
                    if ui
                        .small_button(i18n::t("Qwen4 主引擎卸载"))
                        .on_hover_text(i18n::t("Strata 0.2.30+ Qwen4 走主引擎并卸载专家到内存（适合 12G~24G 显存）：64k + q4_0 KV + 预留 4G 内存"))
                        .clicked()
                    {
                        script::StrataScenePreset::Qwen4MainOffload.apply_to_model_params(&mut self.m_edit);
                        dirty = true;
                    }
                    if ui
                        .small_button(i18n::t("多并发服务"))
                        .on_hover_text(i18n::t("64k 上下文 + int8 KV + 4 并行槽 + KV 自动卸载"))
                        .clicked()
                    {
                        script::StrataScenePreset::MultiSlot.apply_to_model_params(&mut self.m_edit);
                        dirty = true;
                    }
                });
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
                                meta.context_length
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
                            model_store::strata_default_kv_tag(m)
                        } else {
                            self.m_edit.kv.trim()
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
                            "",
                        );
                        let (gpu_w, ram_tbl) = estimate_gpu_weight_bytes_with_resolved(
                            m,
                            &self.m_edit,
                            eff_sz,
                            resolved.as_ref(),
                            |p| file_size_async_cached(ui.ctx(), p),
                        );
                        let kv_tokens =
                            effective_kv_vram_tokens(true, ctx_tokens, &self.m_edit.kv_resident);
                        let (w_b, kv_b, tot_b) = script::estimate_vram_usage(
                            gpu_w.saturating_add(mmproj_sz),
                            kv_per_tok,
                            kv_tokens,
                            kv_eff,
                            parallel,
                            false,
                        );
                        render_vram_estimate_row(ui, &self.status.vram, w_b, kv_b, tot_b, ctx_tokens, kv_eff);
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

                // 上下文与全部参数控件在后台任务执行期统一禁用，防止竞态回写
                let lw = tune_label_width(ui);
                let mut pick_ple = false;
                let mut auto_scan_ple = false;
                ui.add_enabled_ui(!mut_busy, |ui| {
                tune_row(
                    ui,
                    lw,
                    i18n::t("上下文"),
                    i18n::t("单次对话可容纳的最大上下文长度（token 数），越长越占显存；支持 32k~512k 或直接填数字"),
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (v, toks) in [
                                ("32k", "32768"),
                                ("64k", "65536"),
                                ("128k", "131072"),
                                ("256k", "262144"),
                                ("512k", "524288"),
                            ] {
                                let sel = self.m_edit.ctx.trim().eq_ignore_ascii_case(v)
                                    || self.m_edit.ctx.trim() == toks;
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
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(i18n::t("可填 128k 或数字"))
                                    .weak()
                                    .size(11.0),
                            )
                            .wrap(),
                        );
                    },
                );

                // KV 缓存类型（含 fp8 / k8v8；留空交由引擎按模型自动选优）
                tune_row_plain(ui, lw, i18n::t("KV 缓存"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (val, lbl) in [
                            ("", i18n::t("引擎默认")),
                            ("auto", "auto"),
                            ("int8", "int8"),
                            ("q8_0", "q8_0"),
                            ("q5_0", "q5_0"),
                            ("q4_0", "q4_0"),
                            ("q4_1", "q4_1"),
                            ("k8v4", "k8v4"),
                            ("fp8", "fp8"),
                            ("k8v8", "k8v8"),
                            ("nvfp4", "nvfp4"),
                            ("fp16", "fp16"),
                            ("bf16", "bf16"),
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
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t(
                                "留空=引擎默认（Qwen 默认 int8，Inkling N 卡默认 fp8，NemoChonk 默认 bf16，0.2.47+ 亦支持 q8_0/q4_0/fp8）；fp16/bf16 精度更高但 KV 占更多显存",
                            ))
                            .weak()
                            .size(11.0),
                        )
                        .wrap(),
                    );
                });

                tune_row_plain(ui, lw, i18n::t("并行槽"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.m_edit.parallel)
                                .desired_width(70.0)
                                .hint_text(i18n::t("自动")),
                        );
                        if resp.lost_focus() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            dirty = true;
                        }
                        let par_s = self.m_edit.parallel.trim();
                        if !par_s.is_empty()
                            && !par_s.parse::<u32>().is_ok_and(|n| (1..=64).contains(&n))
                        {
                            ui.colored_label(
                                theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                i18n::t("需为 1~64 整数"),
                            );
                        }
                        for v in ["", "1", "2", "4", "8", "16", "32", "64"] {
                            let lbl = if v.is_empty() { i18n::t("自动") } else { v };
                            if theme::pill(ui, lbl, self.m_edit.parallel.trim() == v).clicked() {
                                self.m_edit.parallel = v.to_string();
                                dirty = true;
                            }
                        }
                    });
                });

                tune_row_plain(ui, lw, i18n::t("视觉"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (val, lbl) in [
                            ("", i18n::t("自动（推荐）")),
                            ("on", i18n::t("开启")),
                            ("gpu", "GPU"),
                            ("cpu", "CPU"),
                            ("off", i18n::t("关闭")),
                        ] {
                            let sel = if val.is_empty() {
                                self.m_edit.vision.trim().is_empty()
                                    || self.m_edit.vision.trim().eq_ignore_ascii_case("auto")
                            } else {
                                self.m_edit.vision.trim().eq_ignore_ascii_case(val)
                            };
                            if theme::pill(ui, lbl, sel).clicked() {
                                self.m_edit.vision = val.to_string();
                                dirty = true;
                            }
                        }
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t(
                                "Strata 0.2.47+ 活跃系列全 GPU 弹性视觉（CUDA / HIP / SYCL / Metal，空闲 0 MiB 显存、编码后即释放、OOM 自动回退 CPU）；Qwen3.8-Flash-Next 仍沿用 <23 GB / Intel 走 CPU 规则",
                            ))
                            .weak()
                            .size(11.0),
                        )
                        .wrap(),
                    );
                });

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(egui::RichText::new(i18n::t("草稿与多卡 / KV 策略")).strong());
                ui.add_space(6.0);
                        tune_row(
                            ui,
                            lw,
                            i18n::t("预测草稿 (--drafting)"),
                            i18n::t("投机解码策略：用轻量草稿头/MTP 预先猜测后续 token 再并行校验，无损提升解码速度"),
                            |ui| {
                                let cur_drafting = self.m_edit.drafting.trim().to_ascii_lowercase();
                                let draft_lbl = match cur_drafting.as_str() {
                                    "auto" => i18n::t("自动（MTP/DFlash2）"),
                                    "dflash2" => i18n::t("DFlash2"),
                                    "mtp" => i18n::t("MTP"),
                                    "dfly" => "Dfly (Hy4)",
                                    "off" => i18n::t("关闭"),
                                    _ => i18n::t("引擎默认"),
                                };
                                ui.horizontal_wrapped(|ui| {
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
                                                if ui.selectable_label(cur_drafting == v, l).clicked() {
                                                    self.m_edit.drafting = v.to_string();
                                                    dirty = true;
                                                }
                                            }
                                        });
                                    if cur_drafting == "dflash2" {
                                        ui.label(
                                            egui::RichText::new(i18n::t(
                                                "Qwen4 需 Strata v0.2.33+（0.2.37+ 已默认支持 CUDA / HIP / SYCL / Metal 4）",
                                            ))
                                            .size(11.0)
                                            .weak(),
                                        );
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("Inkling 草稿 (--draft)"),
                            i18n::t("控制 Inkling-2-Mini 的 DFlash 2 投机草稿开关；关闭可省少量显存"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("on", i18n::t("强制开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.draft.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.draft = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("草稿词表 (--draft-vocab)"),
                            i18n::t("按语言习惯选择草稿高频词表子集（cjk 适合中英混合，en 适合英文与代码），提高命中率"),
                            |ui| {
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
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("MTP 层 (--mtp)"),
                            i18n::t("Multi-Token Prediction 多步预测层：开启可加速解码，关闭可释放部分显存"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭（省显存）")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.mtp.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.mtp = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("多卡切分 (--split-engine)"),
                            i18n::t("多张显卡时自动将模型层切分到不同 GPU 协同推理"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("auto", i18n::t("自动")),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.split_engine.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.split_engine = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("GPU 设备 (--gpu)"),
                            i18n::t("指定使用的显卡序号（如 0 或 0,1），留空由引擎自动选择"),
                            |ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.gpu)
                                        .desired_width(100.0)
                                        .hint_text(i18n::t("如 0 或 0,1")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t("留空=自动选择显卡")).weak().size(11.0),
                                    )
                                    .wrap(),
                                );
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("KV 卸载 (--set kv-offload)"),
                            i18n::t("显存不足时将部分 KV Cache 卸载到系统内存，防止超长上下文 OOM"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("auto", i18n::t("自动")),
                                        ("on", i18n::t("开启")),
                                        ("off", i18n::t("关闭（纯显存）")),
                                    ] {
                                        if theme::pill(ui, l, self.m_edit.kv_offload.trim().eq_ignore_ascii_case(v)).clicked() {
                                            self.m_edit.kv_offload = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        tune_row(
                            ui,
                            lw,
                            i18n::t("流式 KV 常驻 (kv-resident)"),
                            i18n::t("超长上下文时固定常驻显存的 KV token 数（如 32768），其余流式放内存"),
                            |ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.kv_resident)
                                        .desired_width(100.0)
                                        .hint_text(i18n::t("如 32768")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                let kvr_s = self.m_edit.kv_resident.trim();
                                if !kvr_s.is_empty()
                                    && script::ctx_label_tokens(kvr_s).is_none()
                                    && !kvr_s.parse::<u64>().is_ok_and(|n| n > 0)
                                {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为非负整数（0=关）或如 32k"),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t(
                                            "超长上下文时显存保留 token 数，其余流式放内存",
                                        ))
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
                            i18n::t("空闲自动卸载 (idle-unload)"),
                            i18n::t("连续空闲达到指定分钟数后自动释放显存，下次请求时自动重载"),
                            |ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.idle_unload)
                                        .desired_width(90.0)
                                        .hint_text(i18n::t("分钟，如 60")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                let idle_s = self.m_edit.idle_unload.trim();
                                if !idle_s.is_empty() && idle_s.parse::<u64>().is_err() {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为非负整数"),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t("空闲超时自动释放显存；留空=常驻"))
                                            .weak()
                                            .size(11.0),
                                    )
                                    .wrap(),
                                );
                            },
                        );

                        // Strata 0.2.34：STRATA_QWEN4_ON_MAIN / strata-q4-lite 已彻底移除，Qwen4 固定主引擎，无路由可选

                        tune_row(
                            ui,
                            lw,
                            i18n::t("内存预留 GiB (STRATA_RAM_KEEP_GIB)"),
                            i18n::t("专家权重卸载到系统内存时为操作系统预留的 RAM 容量（GiB，如 4 或 6），留空由引擎自动决定"),
                            |ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.m_edit.ram_keep_gib)
                                        .desired_width(90.0)
                                        .hint_text(i18n::t("如 4")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                let rk_s = self.m_edit.ram_keep_gib.trim();
                                if !rk_s.is_empty()
                                    && !rk_s.parse::<f64>().is_ok_and(|n| n.is_finite() && n > 0.0)
                                {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为正数"),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t("留空=引擎自动预留系统内存"))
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
                            i18n::t("思考开关 (--thinking)"),
                            i18n::t("控制 Qwen4 等支持原生思考链的模型是否启用思考输出（on / off）"),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let cur_th = self.m_edit.reasoning.trim().to_ascii_lowercase();
                                    for (v, l) in [
                                        ("", i18n::t("引擎默认")),
                                        ("on", "on"),
                                        ("off", "off"),
                                    ] {
                                        if theme::pill(ui, l, cur_th == v).clicked() {
                                            self.m_edit.reasoning = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        let cfg_eff_shape = matched_cfg
                            .as_deref()
                            .and_then(|p| strata_cfg_effort_shape_cached(ui.ctx(), p))
                            .or_else(|| model_store::known_strata_shape(m));
                        let eff_shape = cfg_eff_shape.as_deref().unwrap_or("");
                        let eff_tip = model_store::strata_effort_tooltip(eff_shape);
                        tune_row(
                            ui,
                            lw,
                            i18n::t("推理强度 (--effort)"),
                            i18n::t(eff_tip),
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let cur_ef = match cfg_eff_shape.as_deref() {
                                        Some(s) => model_store::normalize_effort_for_strata_shape(
                                            &self.m_edit.reasoning_effort,
                                            s,
                                        )
                                        .unwrap_or_default(),
                                        None => script::normalize_strata_effort_union(
                                            &self.m_edit.reasoning_effort,
                                        ),
                                    };
                                    for &(v, l) in model_store::strata_effort_choices(eff_shape) {
                                        let label = if v.is_empty() { i18n::t(l) } else { l };
                                        if theme::pill(ui, label, cur_ef == v).clicked() {
                                            self.m_edit.reasoning_effort = v.to_string();
                                            dirty = true;
                                        }
                                    }
                                });
                            },
                        );

                        let picking_ple = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                        let bg_busy_ple = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
                        tune_row(
                            ui,
                            lw,
                            i18n::t("PLE 权重 (--ple-gguf)"),
                            i18n::t("Qwen4 等模型所需的 Per-Layer Embeddings 权重（*-PLE-*.gguf）；若在其他模型目录，启动 Strata 时会自动在当前模型目录创建 0 空间硬链接"),
                            |ui| {
                                ui.horizontal(|ui| {
                                    let btns_w = if self.m_edit.ple_gguf.trim().is_empty() { 188.0 } else { 248.0 };
                                    let ple_w = (ui.available_width() - btns_w).clamp(90.0, 340.0);
                                    let r = ui.add_enabled(
                                        !mut_busy,
                                        egui::TextEdit::singleline(&mut self.m_edit.ple_gguf)
                                            .desired_width(ple_w)
                                            .hint_text(i18n::t("可选，如 *-PLE-Q8_0.gguf")),
                                    );
                                    if r.lost_focus()
                                        || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                    {
                                        dirty = true;
                                    }
                                    if ui
                                        .add_enabled_ui(!picking_ple && !mut_busy, |ui| {
                                            theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("浏览…"), false)
                                        })
                                        .inner
                                        .on_disabled_hover_text(i18n::t("文件选择器或后台任务执行中，请稍候"))
                                        .clicked()
                                    {
                                        pick_ple = true;
                                    }
                                    if ui
                                        .add_enabled_ui(!bg_busy_ple && !mut_busy, |ui| {
                                            theme::small_soft_accent_button(
                                                ui,
                                                icons::MAGNIFYING_GLASS,
                                                i18n::t("自动查找"),
                                            )
                                        })
                                        .inner
                                        .on_hover_text(i18n::t(
                                            "扫描当前目录、兄弟模型目录及已配置模型目录中共享的 *-PLE-*.gguf",
                                        ))
                                        .on_disabled_hover_text(i18n::t("后台任务执行中，请稍候"))
                                        .clicked()
                                    {
                                        auto_scan_ple = true;
                                    }
                                    if !self.m_edit.ple_gguf.trim().is_empty()
                                        && ui
                                            .add_enabled_ui(!mut_busy, |ui| {
                                                theme::small_icon_button(ui, icons::X, i18n::t("清除"), false)
                                            })
                                            .inner
                                            .on_disabled_hover_text(i18n::t("引擎或后台任务执行中，请稍候"))
                                            .clicked()
                                    {
                                        self.m_edit.ple_gguf.clear();
                                        dirty = true;
                                    }
                                });
                                let ple_check = self.m_edit.ple_gguf.trim().to_string();
                                if !ple_check.is_empty() && !file_exists_cached(&ple_check) {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(i18n::t("⚠ PLE 权重文件不存在（可能已被移动或删除）"))
                                                .color(theme::readable_accent(theme::ERR, dark)),
                                        )
                                        .wrap(),
                                    );
                                }
                            },
                        );

                        tune_row_plain(ui, lw, "API Key (--api-key)", |ui| {
                            ui.horizontal(|ui| {
                                let r = ui.add_enabled(
                                    !self.m_edit.no_api_key && !mut_busy,
                                    egui::TextEdit::singleline(&mut self.m_edit.api_key)
                                        .password(true)
                                        .desired_width((ui.available_width() - 120.0).clamp(90.0, 200.0))
                                        .hint_text(i18n::t("留空 = strata 自动生成")),
                                );
                                if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    dirty = true;
                                }
                                if ui.checkbox(&mut self.m_edit.no_api_key, "--no-api-key").changed() {
                                    dirty = true;
                                }
                            });
                            if !self.m_edit.no_api_key
                                && !self.m_edit.api_key.trim().is_empty()
                                && !script::valid_api_key(&self.m_edit.api_key)
                            {
                                ui.colored_label(
                                    theme::readable_accent(theme::ERR, dark),
                                    i18n::t("API Key 不能包含空格、引号或特殊符号"),
                                );
                            }
                            if !self.config.strata_api_key.trim().is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(i18n::t(
                                            "已由设置页全局 Strata API Key 接管（清除全局 Key 后此处才生效）",
                                        ))
                                        .color(theme::readable_accent(theme::WARN, dark))
                                        .size(11.0),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "提示：PLE 权重可直接在上方浏览或自动查找（启动时自动硬链接至模型目录）；如需手动覆盖 --ngram 或自定义其它伴随参数，请导入 Strata 运行配置 (.json)。",
                        ))
                        .weak()
                        .size(11.0),
                    )
                    .wrap(),
                );

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(egui::RichText::new(i18n::t("新引擎加速与实验开关")).strong());
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("专家剪枝加速")).weak());
                    for (v, l) in [
                        ("", i18n::t("关闭（精确）")),
                        ("turbo", "--turbo (~3%)"),
                        ("turbo-max", "--turbo-max (~16%)"),
                    ] {
                        if theme::pill(ui, l, self.m_edit.turbo.trim().eq_ignore_ascii_case(v)).clicked() {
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
                ui.horizontal_wrapped(|ui| {
                    let cur = if self.m_edit.tune.trim().is_empty() {
                        "skip".to_string()
                    } else {
                        self.m_edit.tune.trim().to_string()
                    };
                    for (v, label) in [
                        ("skip", i18n::t("不调参（最快启动）")),
                        ("quick", i18n::t("quick（首次启动约 20 分钟）")),
                        ("thorough", i18n::t("thorough（最多 2 小时，更准）")),
                    ] {
                        if theme::pill(ui, label, cur.eq_ignore_ascii_case(v)).clicked() {
                            self.m_edit.tune = v.to_string();
                            dirty = true;
                        }
                    }
                });
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "Strata 没有独立调参命令，它是启动时顺手测的：选 quick 后第一次启动会测一轮并存成 preset，之后启动直接套用。",
                        ))
                        .weak()
                        .size(11.0),
                    )
                    .wrap(),
                );
                });
                if pick_ple {
                    let model_name = m.name.clone();
                    self.spawn_picker(ui.ctx(), move || BgUiResult::PickedPleForModel {
                        model_name,
                        path: pick_gguf_file(),
                    });
                }
                if auto_scan_ple {
                    let mname = m.name.clone();
                    let mpath = m.path.clone();
                    let mdirs = self.config.model_dirs.clone();
                    if self.spawn_bg_ui(ui.ctx(), move || {
                        let ple = script::find_shared_ple_file(&mpath, &mdirs);
                        BgUiResult::AutoFindSharedPle {
                            model_path: mpath.clone(),
                            model_name: mname,
                            ple,
                        }
                    }) {
                        self.set_msg(i18n::t("正在扫描共享 PLE 权重…"), false);
                    }
                }

                ui.add_space(12.0);
                if let Some(ref cfg_path) = matched_cfg {
                    self.render_strata_config_extra_panel(
                        ui,
                        cfg_path,
                        &format!("m_{}", m.name),
                        None,
                    );
                    ui.add_space(8.0);
                }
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
                candidate.parallel = candidate.parallel.trim().to_string();
                candidate.gpu = candidate.gpu.trim().to_string();
                candidate.idle_unload = candidate.idle_unload.trim().to_string();
                candidate.kv_resident = candidate.kv_resident.trim().to_string();
                candidate.ram_keep_gib = candidate.ram_keep_gib.trim().to_string();
                candidate.ple_gguf = candidate.ple_gguf.trim().to_string();
                candidate.ngram = candidate.ngram.trim().to_string();
                candidate.api_key = candidate.api_key.trim().to_string();
                candidate.reasoning = candidate.reasoning.trim().to_string();
                let cfg_eff_shape = matched_cfg
                    .as_deref()
                    .and_then(|p| strata_cfg_effort_shape_cached(ui.ctx(), p))
                    .or_else(|| model_store::known_strata_shape(m));
                candidate.reasoning_effort = match cfg_eff_shape {
                    Some(eff_shape) => model_store::normalize_effort_for_strata_shape(
                        &candidate.reasoning_effort,
                        &eff_shape,
                    )
                    .unwrap_or_default(),
                    None => script::normalize_strata_effort_union(&candidate.reasoning_effort),
                };
                let mtp_v = candidate.mtp.trim().to_ascii_lowercase();
                candidate.mtp = if matches!(mtp_v.as_str(), "on" | "off" | "auto") {
                    mtp_v
                } else {
                    String::new()
                };
                candidate.qwen4_route.clear();
                let ctx_ok = candidate.ctx.is_empty()
                    || script::ctx_label_tokens(&candidate.ctx)
                        .and_then(|s| s.parse::<u64>().ok())
                        .is_some_and(|n| n > 0);
                let par_ok = candidate.parallel.is_empty()
                    || candidate
                        .parallel
                        .parse::<u32>()
                        .is_ok_and(|n| (1..=64).contains(&n));
                let kvr_ok = candidate.kv_resident.is_empty()
                    || script::ctx_label_tokens(&candidate.kv_resident).is_some()
                    || candidate.kv_resident.parse::<u64>().is_ok_and(|n| n > 0);
                let idle_ok = candidate.idle_unload.is_empty()
                    || candidate.idle_unload.parse::<u64>().is_ok();
                let rk_ok = candidate.ram_keep_gib.is_empty()
                    || candidate
                        .ram_keep_gib
                        .parse::<f64>()
                        .is_ok_and(|n| n.is_finite() && n > 0.0);
                let api_ok = candidate.no_api_key || script::valid_api_key(&candidate.api_key);
                let live_params = self
                    .model_store
                    .models
                    .iter()
                    .find(|x| x.name == m.name)
                    .map(|x| x.params.clone())
                    .unwrap_or_else(|| m.params.clone());
                let mut err_msg: Option<&str> = None;
                if !ctx_ok {
                    candidate.ctx = live_params.ctx.clone();
                    if dirty {
                        err_msg.get_or_insert(i18n::t("上下文需为正整数或如 128k"));
                    }
                }
                if !par_ok {
                    candidate.parallel = live_params.parallel.clone();
                    if dirty {
                        err_msg.get_or_insert(i18n::t("并行槽需为 1~64 整数"));
                    }
                }
                if !kvr_ok {
                    candidate.kv_resident = live_params.kv_resident.clone();
                    if dirty {
                        err_msg.get_or_insert(i18n::t("流式 KV 常驻需为非负整数（0=关闭自动常驻）或如 32k，留空为默认"));
                    }
                }
                if !idle_ok {
                    candidate.idle_unload = live_params.idle_unload.clone();
                    if dirty {
                        err_msg.get_or_insert(i18n::t("空闲自动卸载需为非负整数（分钟），留空为常驻"));
                    }
                }
                if !rk_ok {
                    candidate.ram_keep_gib = live_params.ram_keep_gib.clone();
                    if dirty {
                        err_msg.get_or_insert(i18n::t("内存预留 GiB 需为正数（如 4），留空为自动"));
                    }
                }
                if !api_ok {
                    candidate.api_key = live_params.api_key.clone();
                    if dirty {
                        err_msg.get_or_insert(i18n::t("API Key 不能包含空格、引号或特殊符号"));
                    }
                }
                if let Some(msg) = err_msg {
                    self.set_msg(msg, true);
                }
                if candidate != live_params && !mut_busy && self.autosave_ready(ui.ctx()) {
                    let synced_params = candidate.clone();
                    if let Some(idx) =
                        self.model_store.models.iter().position(|x| x.name == m.name)
                    {
                        let prev = self.model_store.models[idx].clone();
                        let entry = &mut self.model_store.models[idx];
                        entry.params = candidate;
                        if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                            entry.sync_active_profile();
                        }
                        if self.save_models() {
                            if prev.params.ple_gguf != synced_params.ple_gguf {
                                invalidate_file_exists_cache(&prev.params.ple_gguf);
                                invalidate_file_exists_cache(&synced_params.ple_gguf);
                            }
                            if prev.params.ngram != synced_params.ngram {
                                invalidate_file_exists_cache(&prev.params.ngram);
                                invalidate_file_exists_cache(&synced_params.ngram);
                            }
                            if self.strata_auto_sync_json {
                                if let Some(ref cfg_path) = matched_cfg {
                                    let sp = script::model_params_to_strata_params(&synced_params);
                                    match script::save_strata_params_to_config(cfg_path, &sp) {
                                        Ok(ignored) => {
                                            invalidate_strata_cfg_companions_cache(cfg_path);
                                            invalidate_matched_strata_cfg_cache();
                                            if self.strata_cfg_path.as_deref() == Some(cfg_path.as_path()) {
                                                if self.strata_extra_cfg == self.strata_extra_saved {
                                                    if let Some(ex) = script::load_strata_extra_from_config(cfg_path) {
                                                        self.strata_extra_cfg = ex.clone();
                                                        self.strata_extra_saved = ex;
                                                    }
                                                }
                                                if self.strata_vision_cfg == self.strata_vision_saved {
                                                    if let Some(vis) = script::load_strata_vision_from_config(cfg_path) {
                                                        self.strata_vision_cfg = vis.clone();
                                                        self.strata_vision_saved = vis;
                                                    }
                                                }
                                            }
                                            if !ignored.is_empty() && err_msg.is_none() {
                                                self.set_msg(
                                                    crate::tf!(
                                                        "已同步写入关联 Strata JSON，但该脚本形态不支持：{}",
                                                        ignored.join("、")
                                                    ),
                                                    false,
                                                );
                                            }
                                        }
                                        Err(e) => {
                                            self.set_msg(
                                                crate::tf!("同步写入关联 Strata JSON 失败：{}", e),
                                                true,
                                            );
                                        }
                                    }
                                }
                            }
                            if ctx_ok && par_ok && kvr_ok && idle_ok && rk_ok && api_ok {
                                self.m_edit = synced_params;
                            }
                            self.sync_router();
                        } else {
                            self.m_edit = prev.params.clone();
                            self.model_store.models[idx] = prev;
                        }
                    }
                }
            });
    }
}
