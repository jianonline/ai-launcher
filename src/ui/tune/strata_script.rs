//! Strata 脚本调参页：启动参数、场景预设与模型库同步。

use super::{tune_label_width, tune_row};
use crate::*;
use egui_phosphor::regular as icons;

impl App {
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
            self.strata_has_launch = script::has_launch_line(&content);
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
            self.strata_vision_saved = self.strata_vision_cfg.clone();
            self.strata_extra_cfg = self
                .strata_cfg_path
                .as_deref()
                .and_then(script::load_strata_extra_from_config)
                .unwrap_or_default();
            self.strata_extra_saved = self.strata_extra_cfg.clone();
            self.strata_extra_origin = self.strata_extra_cfg.clone();
        }
        // 轮询后台「查看调参计划」输出
        let plan_opt = self
            .strata_plan_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some((plan_key, plan_out)) = plan_opt {
            self.strata_plan = Some((plan_key, plan_out));
            self.set_msg(i18n::t("已生成调参计划"), false);
        }
        let model = self.strata_model_cache.clone();
        let bin = self
            .strata_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|i| i.bin.clone())
            .unwrap_or_default();

        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("Strata 自带调参：测量本机、逐轮试单参数、只保留超过噪声的收益，最后存成 preset，以后每次启动自动应用"))
                    .weak(),
            )
            .wrap(),
        );
        ui.add_space(6.0);

        let dark = ui.visuals().dark_mode;
        let th = theme::Theme::from_ctx(ui.ctx());
        let mut hdr_job = egui::text::LayoutJob::default();
        hdr_job.append(
            i18n::t("调参对象："),
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(12.5),
                color: th.text,
                ..Default::default()
            },
        );
        if model.is_empty() {
            hdr_job.append(
                i18n::t("未指定 --model（仅可改启动参数）"),
                0.0,
                egui::TextFormat {
                    font_id: egui::FontId::proportional(12.5),
                    color: theme::readable_accent(theme::WARN, dark),
                    ..Default::default()
                },
            );
        } else {
            hdr_job.append(
                &model,
                0.0,
                egui::TextFormat {
                    font_id: egui::FontId::proportional(12.5),
                    color: th.text,
                    ..Default::default()
                },
            );
        }
        let bin_text = crate::tf!(
            "（引擎：{}）",
            if bin.is_empty() {
                i18n::t("未检测到")
            } else {
                bin.as_str()
            }
        );
        hdr_job.append(
            &format!("  {}", bin_text),
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(12.0),
                color: th.text_weak,
                ..Default::default()
            },
        );
        ui.add(egui::Label::new(hdr_job).wrap())
            .on_hover_text(format!(
                "{}\n{}",
                model,
                if bin.is_empty() { i18n::t("未检测到") } else { bin.as_str() }
            ));
        ui.add_space(4.0);

        // 启动参数：直接写回脚本，下次启动生效（自动调参之外的手动控制）
        if self.strata_params_num.as_deref() != Some(skey.as_str()) {
            self.strata_params_num = Some(skey.clone());
            let from_cfg = self
                .strata_cfg_path
                .as_deref()
                .and_then(script::load_strata_params_from_config);
            let parsed = match from_cfg {
                Some(p) => p,
                None => script::StrataTuneParams::from_content(&s.read_content()),
            };
            self.strata_params_saved = Some(parsed.clone());
            self.strata_params_origin = Some(parsed.clone());
            self.strata_params = Some(parsed);
        }
        let custom_strata_presets: Vec<(String, model_store::ModelParams)> = self
            .model_store
            .presets
            .iter()
            .filter(|pr| pr.engine.eq_ignore_ascii_case("strata"))
            .map(|pr| (pr.name.clone(), pr.params.clone()))
            .collect();
        let linked_strata_model: Option<String> = self
            .find_linked_model_for_script(ui.ctx(), s)
            .map(|m| m.name.clone())
            .or_else(|| {
                if model.trim().is_empty() {
                    None
                } else {
                    self.model_store
                        .models
                        .iter()
                        .find(|m| m.name.eq_ignore_ascii_case(model.trim()))
                        .map(|m| m.name.clone())
                }
            });
        let mut strata_pending_msg: Option<(String, bool)> = None;
        let mut save_strata_preset: Option<(String, script::StrataTuneParams)> = None;
        let mut sync_strata_to_model: Option<(String, script::StrataTuneParams)> = None;
        let engine_busy = self.engine_action_busy() || self.engine_job.running;
        let strata_mut_busy = engine_busy
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        let p = self.strata_params.get_or_insert_with(Default::default);
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        let params_title = if self.strata_cfg_path.is_some() {
            i18n::t("启动参数（修改即时自动写回 Strata 运行配置，下次启动生效）")
        } else {
            i18n::t("启动参数（修改即时自动写回脚本，下次启动生效）")
        };
        ui.add(egui::Label::new(egui::RichText::new(params_title).strong()).wrap());
        ui.add_space(4.0);
        ui.add_enabled_ui(!strata_mut_busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("场景预设")).weak());
                if ui
                    .small_button(i18n::t("超长上下文省显存"))
                    .on_hover_text(i18n::t("256k 上下文 + q4_0 KV + KV 自动卸载 + 单并发"))
                    .clicked()
                {
                    script::StrataScenePreset::LongCtx.apply_to_strata_params(p);
                }
                if ui
                    .small_button(i18n::t("代码 / 速度优先"))
                    .on_hover_text(i18n::t("128k 上下文 + int8 KV + 自动预测草稿 + --turbo + 单并发"))
                    .clicked()
                {
                    script::StrataScenePreset::CodeSpeed.apply_to_strata_params(p);
                }
                if ui
                    .small_button(i18n::t("Qwen4-35B 推荐"))
                    .on_hover_text(i18n::t("64k 上下文 + int8 KV + 阿里官方新版 MTP 草稿 + 单并发"))
                    .clicked()
                {
                    script::StrataScenePreset::Qwen4Mtp.apply_to_strata_params(p);
                }
                if ui
                    .small_button(i18n::t("Qwen4 DFlash2 加速"))
                    .on_hover_text(i18n::t("Strata 0.2.37+（CUDA / HIP / SYCL / Metal 4）Qwen4 DFlash2 投机采样器（约占 0.8GB）：64k + int8 KV + dflash2"))
                    .clicked()
                {
                    script::StrataScenePreset::Qwen4DFlash2.apply_to_strata_params(p);
                }
                if ui
                    .small_button(i18n::t("Qwen4 主引擎卸载"))
                    .on_hover_text(i18n::t("Strata 0.2.30+ Qwen4 走主引擎并卸载专家到内存（适合 12G~24G 显存）：64k + q4_0 KV + 预留 4G 内存"))
                    .clicked()
                {
                    script::StrataScenePreset::Qwen4MainOffload.apply_to_strata_params(p);
                }
                if ui
                    .small_button(i18n::t("多并发服务"))
                    .on_hover_text(i18n::t("64k 上下文 + int8 KV + 4 并行槽 + KV 自动卸载"))
                    .clicked()
                {
                    script::StrataScenePreset::MultiSlot.apply_to_strata_params(p);
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("自定义预设")).weak());
                for (pname, pparams) in &custom_strata_presets {
                    if ui
                        .small_button(pname)
                        .on_hover_text(i18n::t("点击一键套用该自定义预设（修改即时自动保存）"))
                        .clicked()
                    {
                        script::apply_model_preset_to_strata(p, pparams);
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
                    let enter = (r.lost_focus() || r.has_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let trimmed = self.preset_name_buf.trim().to_string();
                    if ui.add_enabled(!trimmed.is_empty(), egui::Button::new(i18n::t("保存预设"))).clicked()
                        || (enter && !trimmed.is_empty())
                    {
                        save_strata_preset = Some((trimmed, p.clone()));
                        ui.close_menu();
                    }
                });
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
        let draft_label = match p.drafting.trim().to_ascii_lowercase().as_str() {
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
        let lw = tune_label_width(ui);
        ui.add_enabled_ui(!strata_mut_busy, |ui| {
                tune_row(
                    ui,
                    lw,
                    i18n::t("上下文"),
                    i18n::t("单次对话可容纳的最大上下文长度（token 数），越长越占显存；支持 8k~512k"),
                    |ui| {
                        egui::ComboBox::from_id_salt("st_ctx")
                            .selected_text(ctx_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut p.context, String::new(), i18n::t("引擎默认"));
                                for v in ["8k", "16k", "32k", "64k", "96k", "128k", "192k", "256k", "512k"] {
                                    ui.selectable_value(&mut p.context, v.to_string(), v);
                                }
                            });
                    },
                );

                tune_row(
                    ui,
                    lw,
                    i18n::t("并发槽"),
                    i18n::t("同时处理的并发请求数；单人使用建议 1 或自动。Qwen4 固定走主引擎，写入主引擎 --batch N；其他引擎写 --parallel"),
                    |ui| {
                        egui::ComboBox::from_id_salt("st_parallel")
                            .selected_text(par_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut p.parallel, String::new(), i18n::t("自动（引擎决定）"));
                                for n in [1u32, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64] {
                                    let v = n.to_string();
                                    ui.selectable_value(&mut p.parallel, v.clone(), v);
                                }
                            });
                    },
                );

                tune_row(
                    ui,
                    lw,
                    i18n::t("KV 缓存"),
                    i18n::t("KV Cache 存储精度：int8 / fp8 几乎无损且省一半显存；q4_0 / k8v4 更省显存；fp16 精度最高但占一倍显存"),
                    |ui| {
                        egui::ComboBox::from_id_salt("st_kv")
                            .selected_text(kv_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut p.kv, String::new(), i18n::t("引擎默认"));
                                for v in [
                                    "auto", "int8", "q8_0", "q5_0", "q4_0", "q4_1", "k8v4", "fp8",
                                    "k8v8", "nvfp4", "fp16", "bf16",
                                ] {
                                    ui.selectable_value(&mut p.kv, v.to_string(), v);
                                }
                            });
                    },
                );

                tune_row(
                    ui,
                    lw,
                    i18n::t("预测草稿"),
                    i18n::t("投机解码策略：用轻量草稿头/MTP 预先猜测后续 token 再并行校验，无损提升解码速度"),
                    |ui| {
                        let cur_drafting = p.drafting.trim().to_ascii_lowercase();
                        ui.horizontal_wrapped(|ui| {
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
                                        if ui.selectable_label(cur_drafting == v, l).clicked() {
                                            p.drafting = v.to_string();
                                        }
                                    }
                                });
                            if cur_drafting == "dflash2" {
                                ui.label(
                                    egui::RichText::new(i18n::t(
                                        "Qwen4 需 Strata v0.2.33+（0.2.37+ 默认支持 CUDA / HIP / SYCL / Metal 4，通过 q4_lite 包分发 strata）",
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
                                if theme::pill(ui, l, p.draft.trim().eq_ignore_ascii_case(v)).clicked() {
                                    p.draft = v.to_string();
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
                                if theme::pill(ui, l, p.mtp.trim().eq_ignore_ascii_case(v)).clicked() {
                                    p.mtp = v.to_string();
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
                                if theme::pill(ui, l, p.split_engine.trim().eq_ignore_ascii_case(v)).clicked() {
                                    p.split_engine = v.to_string();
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
                        ui.add(
                            egui::TextEdit::singleline(&mut p.gpu)
                                .desired_width(ui.available_width().clamp(80.0, 120.0))
                                .hint_text(i18n::t("如 0 或 0,1")),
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
                                if theme::pill(ui, l, p.kv_offload.trim().eq_ignore_ascii_case(v)).clicked() {
                                    p.kv_offload = v.to_string();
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
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut p.kv_resident)
                                    .desired_width(ui.available_width().clamp(80.0, 120.0))
                                    .hint_text(i18n::t("如 32768")),
                            );
                            let kvr = p.kv_resident.trim();
                            if !kvr.is_empty()
                                && script::ctx_label_tokens(kvr).is_none()
                                && !kvr.parse::<u64>().is_ok_and(|n| n > 0)
                            {
                                ui.colored_label(
                                    theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                    i18n::t("需为非负整数（0=关）或如 32k"),
                                );
                            }
                        });
                    },
                );

                tune_row(
                    ui,
                    lw,
                    i18n::t("空闲自动卸载 (idle-unload)"),
                    i18n::t("连续空闲达到指定分钟数后自动释放显存，下次请求时自动重载"),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut p.idle_unload)
                                    .desired_width(ui.available_width().clamp(80.0, 120.0))
                                    .hint_text(i18n::t("分钟，如 60")),
                            );
                            let idle = p.idle_unload.trim();
                            if !idle.is_empty() && idle.parse::<u64>().is_err() {
                                ui.colored_label(
                                    theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                    i18n::t("需为非负整数"),
                                );
                            }
                        });
                    },
                );

                // Strata 0.2.34 起移除 strata-q4-lite 与 STRATA_QWEN4_ON_MAIN：Qwen4 全平台固定走主引擎 strata，
                // 不再提供引擎路由切换（旧配置里的路由值由迁移函数清理）。

                tune_row(
                    ui,
                    lw,
                    i18n::t("内存预留 GiB (STRATA_RAM_KEEP_GIB)"),
                    i18n::t("专家权重卸载到系统内存时为操作系统预留的 RAM 容量（GiB，如 4 或 6），留空由引擎自动决定"),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut p.ram_keep_gib)
                                    .desired_width(ui.available_width().clamp(80.0, 120.0))
                                    .hint_text(i18n::t("如 4")),
                            );
                            let rk = p.ram_keep_gib.trim();
                            if !rk.is_empty()
                                && !rk.parse::<f64>().is_ok_and(|n| n.is_finite() && n > 0.0)
                            {
                                ui.colored_label(
                                    theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                    i18n::t("需为正数"),
                                );
                            }
                        });
                    },
                );

                tune_row(
                    ui,
                    lw,
                    i18n::t("思考开关 (--thinking)"),
                    i18n::t("控制 Qwen4 等支持原生思考链的模型是否启用思考输出（on / off）"),
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let cur_th = p.thinking.trim().to_ascii_lowercase();
                            for (v, l) in [
                                ("", i18n::t("引擎默认")),
                                ("on", "on"),
                                ("off", "off"),
                            ] {
                                if theme::pill(ui, l, cur_th == v).clicked() {
                                    p.thinking = v.to_string();
                                }
                            }
                        });
                    },
                );

                let has_known_family = s
                    .strata_series
                    .as_ref()
                    .is_some_and(|si| si.cli_family.is_some());
                let eff_shape = if has_known_family {
                    s.strata_series
                        .as_ref()
                        .map(|si| si.shape.as_str())
                        .unwrap_or("")
                } else {
                    ""
                };
                let eff_tip = model_store::strata_effort_tooltip(eff_shape);
                tune_row(
                    ui,
                    lw,
                    i18n::t("推理强度 (--effort)"),
                    i18n::t(eff_tip),
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let cur_ef = if has_known_family {
                                model_store::normalize_effort_for_strata_shape(
                                    &p.effort,
                                    eff_shape,
                                )
                                .unwrap_or_default()
                            } else {
                                script::normalize_strata_effort_union(&p.effort)
                            };
                            for &(v, l) in model_store::strata_effort_choices(eff_shape) {
                                let label = if v.is_empty() { i18n::t(l) } else { l };
                                if theme::pill(ui, label, cur_ef == v).clicked() {
                                    p.effort = v.to_string();
                                }
                            }
                        });
                    },
                );

                tune_row(
                    ui,
                    lw,
                    i18n::t("专家剪枝加速"),
                    i18n::t("MoE 模型跳过低权重专家计算：--turbo 提速约 3% 几乎无感，--turbo-max 提速约 16% 轻微影响措辞"),
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (v, l) in [
                                ("", i18n::t("关闭（精确）")),
                                ("turbo", "--turbo (~3%)"),
                                ("turbo-max", "--turbo-max (~16%)"),
                            ] {
                                if theme::pill(ui, l, p.turbo.trim().eq_ignore_ascii_case(v)).clicked() {
                                    p.turbo = v.to_string();
                                }
                            }
                        });
                    },
                );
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
        });
        ui.add_space(4.0);
        let mut strata_reset = false;
        let can_write_script_launch = self.strata_cfg_path.is_some() || self.strata_has_launch;

        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(!strata_mut_busy, |ui| {
                    theme::small_icon_button(ui, icons::ARROW_COUNTER_CLOCKWISE, i18n::t("还原"), false)
                })
                .inner
                .on_disabled_hover_text(i18n::t("引擎或后台任务执行中，请稍候"))
                .clicked()
            {
                strata_reset = true;
            }
            if let Some(ref mname) = linked_strata_model {
                if ui
                    .add_enabled_ui(!strata_mut_busy, |ui| {
                        theme::small_soft_accent_button(ui, icons::ARROWS_CLOCKWISE, i18n::t("同步到模型库"))
                    })
                    .inner
                    .on_hover_text(crate::tf!("将当前调参写回模型库中的同名模型「{}」", mname))
                    .on_disabled_hover_text(i18n::t("引擎或后台任务执行中，请稍候"))
                    .clicked()
                {
                sync_strata_to_model = Some((mname.clone(), p.clone()));
                }
            }
        });
        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("修改即时自动保存；上下文 8K→512K；并行最高 64（Inkling-2-Mini）；清空选项恢复引擎默认"))
                    .weak()
                    .size(12.0),
            )
            .wrap(),
        );
        if !can_write_script_launch {
            ui.colored_label(
                theme::readable_accent(theme::WARN, dark),
                i18n::t("这个脚本里没有可写回的 launch 行，也没有 --config 运行配置，参数存不了"),
            );
        }
        let trim_strata = |mut sp: script::StrataTuneParams| -> script::StrataTuneParams {
            sp.context = sp.context.trim().to_string();
            sp.parallel = sp.parallel.trim().to_string();
            sp.kv = sp.kv.trim().to_string();
            sp.drafting = sp.drafting.trim().to_string();
            sp.draft = sp.draft.trim().to_string();
            sp.draft_vocab = sp.draft_vocab.trim().to_string();
            let mtp_v = sp.mtp.trim().to_ascii_lowercase();
            sp.mtp = if matches!(mtp_v.as_str(), "on" | "off" | "auto") {
                mtp_v
            } else {
                String::new()
            };
            sp.qwen4_route.clear();
            sp.split_engine = sp.split_engine.trim().to_string();
            sp.gpu = sp.gpu.trim().to_string();
            sp.kv_offload = sp.kv_offload.trim().to_string();
            sp.kv_resident = sp.kv_resident.trim().to_string();
            sp.idle_unload = sp.idle_unload.trim().to_string();
            sp.ram_keep_gib = sp.ram_keep_gib.trim().to_string();
            sp.turbo = sp.turbo.trim().to_string();
            sp.thinking = sp.thinking.trim().to_string();
            sp.effort = match s.strata_series.as_ref() {
                Some(si) if si.cli_family.is_some() => {
                    model_store::normalize_effort_for_strata_shape(&sp.effort, &si.shape)
                        .unwrap_or_default()
                }
                _ => script::normalize_strata_effort_union(&sp.effort),
            };
            sp
        };
        let p_snapshot = trim_strata(p.clone());
        if strata_reset {
            if let Some(orig) = self.strata_params_origin.clone() {
                if let Some(cfg) = self.strata_cfg_path.clone() {
                    match script::save_strata_params_to_config(&cfg, &orig) {
                        Ok(ignored) => {
                            self.strata_params = Some(orig.clone());
                            self.strata_params_saved = Some(orig);
                            self.clear_tune_autosave_retry();
                            if let Some(fresh_extra) = script::load_strata_extra_from_config(&cfg) {
                                self.strata_extra_cfg.env_vars = fresh_extra.env_vars.clone();
                                self.strata_extra_saved.env_vars = fresh_extra.env_vars;
                                self.strata_extra_cfg.qwen4_mtp_mode = fresh_extra.qwen4_mtp_mode.clone();
                                self.strata_extra_saved.qwen4_mtp_mode = fresh_extra.qwen4_mtp_mode;
                                self.strata_extra_cfg.thinking = fresh_extra.thinking.clone();
                                self.strata_extra_saved.thinking = fresh_extra.thinking;
                                self.strata_extra_cfg.effort = fresh_extra.effort.clone();
                                self.strata_extra_saved.effort = fresh_extra.effort;
                                // 并发槽与高级页的 --batch 是同一个底层参数：同步快照，避免高级页下次保存把刚写的 --batch 当空值清掉
                                self.strata_extra_cfg.batch = fresh_extra.batch.clone();
                                self.strata_extra_saved.batch = fresh_extra.batch;
                            }
                            invalidate_strata_cfg_companions_cache(&cfg);
                            invalidate_matched_strata_cfg_cache();
                            invalidate_script_health_cache(&s.path);
                            let note = if ignored.is_empty() {
                                String::new()
                            } else {
                                crate::tf!("；该脚本形态不支持：{}", ignored.join("、"))
                            };
                            strata_pending_msg = Some((crate::tf!("已还原启动参数{}", note), false));
                        }
                        Err(e) => {
                            strata_pending_msg = Some((crate::tf!("还原失败：{}", e), true));
                        }
                    }
                } else if can_write_script_launch {
                    let content = s.read_content();
                    let fresh = script::apply_strata_tune(&content, &orig);
                    if fresh != content {
                        match s.write_content(&fresh) {
                            Ok(_) => {
                                self.strata_params = Some(orig.clone());
                                self.strata_params_saved = Some(orig);
                                self.clear_tune_autosave_retry();
                                invalidate_script_health_cache(&s.path);
                                strata_pending_msg = Some((i18n::t("已还原启动参数").to_string(), false));
                            }
                            Err(e) => {
                                strata_pending_msg = Some((crate::tf!("还原失败：{}", e), true));
                            }
                        }
                    } else {
                        self.strata_params = Some(orig.clone());
                        self.strata_params_saved = Some(orig);
                        self.clear_tune_autosave_retry();
                        strata_pending_msg = Some((i18n::t("已还原启动参数").to_string(), false));
                    }
                } else {
                    self.strata_params = Some(orig.clone());
                    self.strata_params_saved = Some(orig);
                    self.clear_tune_autosave_retry();
                }
            }
        } else if !strata_mut_busy
            && self.strata_params_saved.as_ref() != Some(&p_snapshot)
            && self.autosave_ready(ui.ctx())
            && self.tune_autosave_retry_ready(ui.ctx())
        {
            let kvr_s = p_snapshot.kv_resident.trim();
            let kvr_ok = kvr_s.is_empty()
                || script::ctx_label_tokens(kvr_s).is_some()
                || kvr_s.parse::<u64>().is_ok_and(|n| n > 0);
            let idle_s = p_snapshot.idle_unload.trim();
            let idle_ok = idle_s.is_empty() || idle_s.parse::<u64>().is_ok();
            let rk_s = p_snapshot.ram_keep_gib.trim();
            let rk_ok = rk_s.is_empty() || rk_s.parse::<f64>().is_ok_and(|n| n.is_finite() && n > 0.0);
            let mut to_save = p_snapshot.clone();
            if !kvr_ok {
                to_save.kv_resident = self
                    .strata_params_saved
                    .as_ref()
                    .map(|p| p.kv_resident.clone())
                    .unwrap_or_default();
                strata_pending_msg = Some((
                    i18n::t("流式 KV 常驻需为非负整数（0=关闭自动常驻）或如 32k，留空为默认").to_string(),
                    true,
                ));
            }
            if !idle_ok {
                to_save.idle_unload = self
                    .strata_params_saved
                    .as_ref()
                    .map(|p| p.idle_unload.clone())
                    .unwrap_or_default();
                if strata_pending_msg.is_none() {
                    strata_pending_msg = Some((
                        i18n::t("空闲自动卸载需为非负整数（分钟），留空为常驻").to_string(),
                        true,
                    ));
                }
            }
            if !rk_ok {
                to_save.ram_keep_gib = self
                    .strata_params_saved
                    .as_ref()
                    .map(|p| p.ram_keep_gib.clone())
                    .unwrap_or_default();
                if strata_pending_msg.is_none() {
                    strata_pending_msg = Some((
                        i18n::t("内存预留 GiB 需为正数（如 4），留空为自动").to_string(),
                        true,
                    ));
                }
            }
            if self.strata_params_saved.as_ref() != Some(&to_save) {
                if let Some(cfg) = self.strata_cfg_path.clone() {
                    match script::save_strata_params_to_config(&cfg, &to_save) {
                        Ok(ignored) => {
                            if kvr_ok && idle_ok && rk_ok {
                                self.strata_params = Some(p_snapshot.clone());
                            }
                            self.strata_params_saved = Some(to_save);
                            if let Some(fresh_extra) = script::load_strata_extra_from_config(&cfg) {
                                self.strata_extra_cfg.env_vars = fresh_extra.env_vars.clone();
                                self.strata_extra_saved.env_vars = fresh_extra.env_vars;
                                self.strata_extra_cfg.qwen4_mtp_mode = fresh_extra.qwen4_mtp_mode.clone();
                                self.strata_extra_saved.qwen4_mtp_mode = fresh_extra.qwen4_mtp_mode;
                                self.strata_extra_cfg.thinking = fresh_extra.thinking.clone();
                                self.strata_extra_saved.thinking = fresh_extra.thinking;
                                self.strata_extra_cfg.effort = fresh_extra.effort.clone();
                                self.strata_extra_saved.effort = fresh_extra.effort;
                                // 同上：并发槽写主引擎 --batch 后同步高级页快照，防止被旧的空 batch 覆盖
                                self.strata_extra_cfg.batch = fresh_extra.batch.clone();
                                self.strata_extra_saved.batch = fresh_extra.batch;
                            }
                            self.clear_tune_autosave_retry();
                            invalidate_strata_cfg_companions_cache(&cfg);
                            invalidate_matched_strata_cfg_cache();
                            invalidate_script_health_cache(&s.path);
                            if !ignored.is_empty() && strata_pending_msg.is_none() {
                                strata_pending_msg = Some((
                                    crate::tf!(
                                        "已保存，但该脚本形态不支持：{}",
                                        ignored.join("、")
                                    ),
                                    false,
                                ));
                            }
                        }
                        Err(e) => {
                            // 保留 dirty 快照差异，并延迟重试，避免失败时每帧刷盘。
                            self.schedule_tune_autosave_retry(ui.ctx());
                            strata_pending_msg = Some((crate::tf!("保存失败：{}", e), true));
                        }
                    }
                } else if can_write_script_launch {
                    let content = s.read_content();
                    let fresh = script::apply_strata_tune(&content, &to_save);
                    if fresh != content {
                        match s.write_content(&fresh) {
                            Ok(_) => {
                                if kvr_ok && idle_ok && rk_ok {
                                    self.strata_params = Some(p_snapshot.clone());
                                }
                                self.strata_params_saved = Some(to_save);
                                self.clear_tune_autosave_retry();
                                invalidate_script_health_cache(&s.path);
                            }
                            Err(e) => {
                                // 保留 dirty 快照差异，并延迟重试，避免失败时每帧刷盘。
                                self.schedule_tune_autosave_retry(ui.ctx());
                                strata_pending_msg = Some((crate::tf!("保存失败：{}", e), true));
                            }
                        }
                    } else {
                        if kvr_ok && idle_ok && rk_ok {
                            self.strata_params = Some(p_snapshot.clone());
                        }
                        self.strata_params_saved = Some(to_save);
                        self.clear_tune_autosave_retry();
                    }
                } else {
                    if kvr_ok && idle_ok && rk_ok {
                        self.strata_params = Some(p_snapshot.clone());
                    }
                    self.strata_params_saved = Some(to_save);
                    self.clear_tune_autosave_retry();
                }
            }
        }
        if let Some((mname, sp)) = sync_strata_to_model {
            let sp = trim_strata(sp);
            if let Some(idx) = self
                .model_store
                .models
                .iter()
                .position(|x| x.name == mname)
            {
                let prev_models = self.model_store.models.clone();
                script::sync_strata_params_to_model(&mut self.model_store.models[idx], &sp);
                if self.save_models() {
                    self.edit_key = None;
                    self.sync_router();
                    strata_pending_msg = Some((crate::tf!("已将参数同步到模型库：{}", mname), false));
                } else {
                    self.model_store.models = prev_models;
                }
            }
        }
        if let Some((name, sp)) = save_strata_preset {
            let sp = trim_strata(sp);
            let prev_presets = self.model_store.presets.clone();
            self.model_store.upsert_preset(model_store::TunePreset {
                name: name.clone(),
                engine: "strata".to_string(),
                params: script::strata_params_to_model_params(&sp),
            });
            if self.save_models() {
                self.preset_name_buf.clear();
                strata_pending_msg = Some((crate::tf!("已保存自定义预设：{}", name), false));
            } else {
                self.model_store.presets = prev_presets;
            }
        }
        if let Some((msg, err)) = strata_pending_msg {
            self.set_msg(msg, err);
        }
        self.strata_config_extra_section(ui, s, &skey);
        self.strata_auto_tune_section(ui, s, &skey, &model, &bin);
    }
}
