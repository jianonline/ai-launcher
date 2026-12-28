//! Strata 运行配置高级参数（资源/投机/Qwen4 伴随组件）、视觉配置与自动调参。

use super::{mmproj_missing_warn, tune_label_width, tune_row, tune_row_plain};
use crate::*;

impl App {
    pub(super) fn strata_config_extra_section(
        &mut self,
        ui: &mut egui::Ui,
        s: &ModelScript,
        skey: &str,
    ) {
        if let Some(cfg_path) = self.strata_cfg_path.clone() {
            self.render_strata_config_extra_panel(ui, &cfg_path, skey, Some(&s.path));
        }
    }

    pub(super) fn render_strata_config_extra_panel(
        &mut self,
        ui: &mut egui::Ui,
        cfg_path: &std::path::Path,
        salt_key: &str,
        script_path_for_health: Option<&std::path::Path>,
    ) {
        if self.strata_cfg_path.as_deref() != Some(cfg_path) {
            self.strata_cfg_path = Some(cfg_path.to_path_buf());
            if script_path_for_health.is_none() {
                // 从模型库切到模型级 JSON 时失效脚本页缓存，防止回到原脚本后误写模型 JSON
                self.strata_meta_path = None;
                self.strata_params_num = None;
            }
            self.strata_extra_cfg =
                script::load_strata_extra_from_config(cfg_path).unwrap_or_default();
            self.strata_extra_saved = self.strata_extra_cfg.clone();
            self.strata_extra_origin = self.strata_extra_cfg.clone();
            self.strata_vision_cfg =
                script::load_strata_vision_from_config(cfg_path).unwrap_or_default();
            self.strata_vision_saved = self.strata_vision_cfg.clone();
        }
        let cfg_path = cfg_path.to_path_buf();
        let th = theme::Theme::from_ctx(ui.ctx());
        let ok_col = theme::readable_accent(theme::OK, th.dark);
        let err_col = theme::readable_accent(theme::ERR, th.dark);
        ui.add_space(6.0);
        let mut reset_extra = false;
        let mut pick_extra_file: Option<u8> = None;
        let mut pick_extra_mtp_dir = false;
        let mut pick_extra_pack_dir = false;
        let mut pick_extra_tok_dir = false;
        let mut auto_scan_extra = false;
        let picking_extra = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        let extra_mut_busy = self.engine_action_busy()
            || self.engine_job.running
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        let has_qwen4_extra = !self.strata_extra_cfg.ple_gguf.trim().is_empty()
            || !self.strata_extra_cfg.qwen4_ple.trim().is_empty()
            || !self.strata_extra_cfg.ple_io.trim().is_empty()
            || !self.strata_extra_cfg.pcie_frac.trim().is_empty()
            || !self.strata_extra_cfg.batch.trim().is_empty()
            || self.strata_extra_cfg.kv_grow
            || !self.strata_extra_cfg.qwen4_mtp.trim().is_empty()
            || !self.strata_extra_cfg.dflash.trim().is_empty()
            || !self.strata_extra_cfg.ngram.trim().is_empty()
            || !self.strata_extra_cfg.expert_profile.trim().is_empty()
            || !self.strata_extra_cfg.pack.trim().is_empty()
            || !self.strata_extra_cfg.native_gguf.trim().is_empty()
            || !self.strata_extra_cfg.native_dense_gguf.trim().is_empty()
            || !self.strata_extra_cfg.tokenizer.trim().is_empty()
            || !self.strata_extra_cfg.env_vars.trim().is_empty();
        let cfg_comps = strata_cfg_companions_cached(ui.ctx(), &cfg_path);
        let extra_busy_tip = i18n::t("正在执行引擎、调优或压测任务，请稍候");
        let legacy_q4_no_bin = strata_cfg_legacy_q4_cached(ui.ctx(), &cfg_path)
            && self
                .strata_engines
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .is_some_and(|engines| !engines.iter().any(script::engine_has_standalone_q4_lite));
        egui::CollapsingHeader::new(i18n::t("Strata 运行配置高级参数（资源与投机）"))
            .id_salt(format!("strata_cfg_extra_{}", salt_key))
            .default_open(has_qwen4_extra)
            .show(ui, |ui| {
                if legacy_q4_no_bin {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t(
                                "此配置仍指向旧版独立 strata-q4-lite 二进制；Strata 0.2.34+ 已改为同包内 strata.exe（保留 component:strata-q4-lite 引用以防降级），保存、调优或启动时会自动迁移（先备份为 .bak）",
                            ))
                            .size(11.5)
                            .color(theme::readable_accent(theme::WARN, th.dark)),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                }
                let lw = tune_label_width(ui);
                ui.add_enabled_ui(!extra_mut_busy, |ui| {
                            ui.add_space(2.0);
                            ui.label(egui::RichText::new(i18n::t("资源与调度")).weak().size(11.0));
                            ui.add_space(2.0);
                            tune_row(
                                ui,
                                lw,
                                i18n::t("显存预留 (vram_reserve_mib)"),
                                i18n::t("为系统桌面与其它程序预留的显存容量（MiB，如 1024），避免显存吃满卡顿"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.vram_reserve_mib)
                                                .desired_width(120.0)
                                                .hint_text("1024"),
                                        );
                                        let s = self.strata_extra_cfg.vram_reserve_mib.trim();
                                        if !s.is_empty() && s.parse::<u64>().is_err() {
                                            ui.colored_label(err_col, i18n::t("需为非负整数"));
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("资源档位 (ui_resource_profile)"),
                                i18n::t("Strata 原生 UI 的资源调度预设：performance 性能优先 / balanced 均衡 / memory 省内存"),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (v, l) in [
                                            ("", i18n::t("引擎默认")),
                                            ("performance", "performance"),
                                            ("balanced", "balanced"),
                                            ("memory", "memory"),
                                        ] {
                                            if theme::pill(ui, l, self.strata_extra_cfg.resource_profile.trim().eq_ignore_ascii_case(v)).clicked() {
                                                self.strata_extra_cfg.resource_profile = v.to_string();
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("投机步数 (--spec)"),
                                i18n::t("每次投机解码向前猜测的 token 步数（如 4），越大潜在加速越高但校验开销增加"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.spec)
                                                .desired_width(120.0)
                                                .hint_text(i18n::t("如 4")),
                                        );
                                        let s = self.strata_extra_cfg.spec.trim();
                                        if !s.is_empty() && !s.parse::<u32>().is_ok_and(|n| n > 0) {
                                            ui.colored_label(err_col, i18n::t("需为正整数"));
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("投机概率阈值 (--spec-min-p)"),
                                i18n::t("草稿 token 的最小置信概率阈值（如 0.5），越高越保守、接受率越稳"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.spec_min_p)
                                                .desired_width(120.0)
                                                .hint_text(i18n::t("如 0.5")),
                                        );
                                        let s = self.strata_extra_cfg.spec_min_p.trim();
                                        if !s.is_empty()
                                            && !s.parse::<f64>().is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
                                        {
                                            ui.colored_label(err_col, i18n::t("需为 0~1 小数"));
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("专家缓存 (--expert-cache)"),
                                i18n::t("MoE 活跃专家在显存中的缓存策略（auto 自动 / on / off 或指定大小）"),
                                |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.strata_extra_cfg.expert_cache)
                                            .desired_width(120.0)
                                            .hint_text("auto"),
                                    );
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("预填策略 (--prefill)"),
                                i18n::t("长提示词预填（Prefill）调度模式（常用 auto）"),
                                |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.strata_extra_cfg.prefill)
                                            .desired_width(120.0)
                                            .hint_text("auto"),
                                    );
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("思考开关 (thinking)"),
                                i18n::t("控制 Qwen4 等支持原生思考开关的配置（on 开启 / off 关闭）"),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (v, l) in [
                                            ("", i18n::t("引擎默认")),
                                            ("on", "on"),
                                            ("off", "off"),
                                        ] {
                                            if theme::pill(ui, l, self.strata_extra_cfg.thinking.trim().eq_ignore_ascii_case(v)).clicked() {
                                                self.strata_extra_cfg.thinking = v.to_string();
                                            }
                                        }
                                    });
                                },
                            );

                            let eff_shape = strata_cfg_shape_cached(ui.ctx(), &cfg_path);
                            let eff_tip = model_store::strata_effort_tooltip(&eff_shape);
                            tune_row(
                                ui,
                                lw,
                                i18n::t("推理强度 (effort)"),
                                i18n::t(eff_tip),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let cur_ef = model_store::normalize_effort_for_strata_shape(
                                            &self.strata_extra_cfg.effort,
                                            &eff_shape,
                                        )
                                        .unwrap_or_default();
                                        for &(v, l) in model_store::strata_effort_choices(&eff_shape) {
                                            let label = if v.is_empty() { i18n::t(l) } else { l };
                                            if theme::pill(ui, label, cur_ef == v).clicked() {
                                                self.strata_extra_cfg.effort = v.to_string();
                                            }
                                        }
                                    });
                                },
                            );

                            ui.separator();
                            ui.label(egui::RichText::new(i18n::t("投机与加载项")).weak().size(11.0));
                            ui.add_space(2.0);
                            tune_row(
                                ui,
                                lw,
                                i18n::t("Qwen4 MTP 模式 (qwen4_mtp_mode)"),
                                i18n::t("Qwen4 多步预测草稿模式（auto 自动 / on 开启 / off 关闭；与 drafting 联动）及步数 qwen4_mtp_spec（24GB 及以下推荐 3，32GB+ 可试 4）"),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (v, l) in [
                                            ("", i18n::t("引擎默认")),
                                            ("auto", "auto"),
                                            ("on", "on"),
                                            ("off", "off"),
                                        ] {
                                            if theme::pill(ui, l, self.strata_extra_cfg.qwen4_mtp_mode.trim().eq_ignore_ascii_case(v)).clicked() {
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
                                        let ms = self.strata_extra_cfg.qwen4_mtp_spec.trim();
                                        if !ms.is_empty() && !ms.parse::<u32>().is_ok_and(|n| n > 0) {
                                            ui.colored_label(err_col, i18n::t("需为正整数"));
                                        }
                                    });
                                },
                            );

                            let mtp_row_lbl = if self.strata_extra_cfg.mtp_uses_cli_flag {
                                i18n::t("MTP 路径 (--mtp)")
                            } else {
                                i18n::t("Qwen4 MTP 文件 (qwen4_mtp)")
                            };
                            tune_row(
                                ui,
                                lw,
                                mtp_row_lbl,
                                i18n::t("Qwen4 / Strata MTP 草稿权重文件（*-MTP.strata）或运行时目录（如 mtp-rt-* / mtp/rt）路径"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let p = self.strata_extra_cfg.qwen4_mtp.trim();
                                        let btns_w = if p.is_empty() { 150.0 } else { 245.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.qwen4_mtp)
                                                .desired_width((ui.available_width() - btns_w).clamp(100.0, 320.0))
                                                .hint_text(i18n::t("可选，*-MTP.strata 或 mtp-rt-* 目录")),
                                        );
                                        if ui
                                            .add_enabled(!picking_extra && !extra_mut_busy, egui::Button::new(i18n::t("浏览…")))
                                            .clicked()
                                        {
                                            pick_extra_file = Some(0);
                                        }
                                        if ui
                                            .add_enabled(!picking_extra && !extra_mut_busy, egui::Button::new(i18n::t("选目录…")))
                                            .clicked()
                                        {
                                            pick_extra_mtp_dir = true;
                                        }
                                        if !self.strata_extra_cfg.qwen4_mtp.trim().is_empty()
                                            && ui.add_enabled(!extra_mut_busy, egui::Button::new(i18n::t("清除"))).clicked()
                                        {
                                            self.strata_extra_cfg.qwen4_mtp.clear();
                                        }
                                        let p = self.strata_extra_cfg.qwen4_mtp.trim();
                                        if !p.is_empty() {
                                            if path_exists_cached(p) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("PLE 权重 (--ple-gguf)"),
                                i18n::t("Qwen4 Per-Layer Embeddings 权重文件（*-PLE-*.gguf）路径"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let p = self.strata_extra_cfg.ple_gguf.trim();
                                        let btns_w = if p.is_empty() { 80.0 } else { 175.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.ple_gguf)
                                                .desired_width((ui.available_width() - btns_w).clamp(100.0, 340.0))
                                                .hint_text(i18n::t("可选，*-PLE-*.gguf 路径")),
                                        );
                                        if ui
                                            .add_enabled(!picking_extra && !extra_mut_busy, egui::Button::new(i18n::t("浏览…")))
                                            .clicked()
                                        {
                                            pick_extra_file = Some(1);
                                        }
                                        if !self.strata_extra_cfg.ple_gguf.trim().is_empty()
                                            && ui.add_enabled(!extra_mut_busy, egui::Button::new(i18n::t("清除"))).clicked()
                                        {
                                            self.strata_extra_cfg.ple_gguf.clear();
                                        }
                                        let p = self.strata_extra_cfg.ple_gguf.trim();
                                        if !p.is_empty() {
                                            if file_exists_cached(p) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("Qwen4 词表精度 (qwen4_ple)"),
                                i18n::t("GGUF 构建可选词表精度：default 为标准词表，bf16 为全精度 BF16 词表（约 41 GB）；.strata 档位（Compact/Balanced/Ultra）请使用 strata launch --ple q4|q8"),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (v, l) in [
                                            ("", i18n::t("引擎默认")),
                                            ("default", i18n::t("标准 8-bit")),
                                            ("bf16", "BF16 (~41 GB)"),
                                        ] {
                                            if theme::pill(
                                                ui,
                                                l,
                                                self.strata_extra_cfg.qwen4_ple.trim().eq_ignore_ascii_case(v),
                                            )
                                            .clicked()
                                            {
                                                self.strata_extra_cfg.qwen4_ple = v.to_string();
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("PLE 读取模式 (--ple-io)"),
                                i18n::t("静态词表的磁盘读取方式：direct（绕过系统缓存直读）/ mmap / ram（常驻内存）"),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (v, l) in [
                                            ("", i18n::t("引擎默认")),
                                            ("direct", "direct"),
                                            ("mmap", "mmap"),
                                            ("ram", "ram"),
                                        ] {
                                            if theme::pill(
                                                ui,
                                                l,
                                                self.strata_extra_cfg.ple_io.trim().eq_ignore_ascii_case(v),
                                            )
                                            .clicked()
                                            {
                                                self.strata_extra_cfg.ple_io = v.to_string();
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("PCIe 专家搬运占比 (--pcie-frac)"),
                                i18n::t("显存未命中专家经 PCIe 实时搬运到 GPU 计算的比例上限（如 0.5 或 1）"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.pcie_frac)
                                                .desired_width(120.0)
                                                .hint_text("0.5"),
                                        );
                                        let s = self.strata_extra_cfg.pcie_frac.trim();
                                        if !s.is_empty()
                                            && !s
                                                .parse::<f64>()
                                                .is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
                                        {
                                            ui.colored_label(err_col, i18n::t("需为 0~1 小数"));
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("批处理窗口 (--batch)"),
                                i18n::t("主引擎并发槽位/批处理窗口大小（如 2~8；留空由显存与上下文自动决定）"),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.batch)
                                                .desired_width(120.0)
                                                .hint_text(i18n::t("自动（如 2~8）")),
                                        );
                                        let s = self.strata_extra_cfg.batch.trim();
                                        if !s.is_empty() && !s.parse::<u32>().is_ok_and(|n| n >= 1) {
                                            ui.colored_label(err_col, i18n::t("需为正整数"));
                                        }
                                        ui.checkbox(
                                            &mut self.strata_extra_cfg.kv_grow,
                                            i18n::t("按需增长 KV 显存 (--kv-grow)"),
                                        );
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("N-gram 权重 (--ngram)"),
                                i18n::t("Qwen4 N-gram 词表/加速权重文件（*-ngram* / *-ngrm*）路径"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let p = self.strata_extra_cfg.ngram.trim();
                                        let btns_w = if p.is_empty() { 80.0 } else { 175.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.ngram)
                                                .desired_width((ui.available_width() - btns_w).clamp(100.0, 340.0))
                                                .hint_text(i18n::t("可选，*-ngram* / *-ngrm* 路径")),
                                        );
                                        if ui
                                            .add_enabled(!picking_extra && !extra_mut_busy, egui::Button::new(i18n::t("浏览…")))
                                            .clicked()
                                        {
                                            pick_extra_file = Some(2);
                                        }
                                        if !self.strata_extra_cfg.ngram.trim().is_empty()
                                            && ui.add_enabled(!extra_mut_busy, egui::Button::new(i18n::t("清除"))).clicked()
                                        {
                                            self.strata_extra_cfg.ngram.clear();
                                        }
                                        let p = self.strata_extra_cfg.ngram.trim();
                                        if !p.is_empty() {
                                            if file_exists_cached(p) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("DFlash2 权重 (--dflash / dflash2.pack)"),
                                i18n::t("Strata 0.2.37+ 默认启用（CUDA / HIP / SYCL / Metal 4）的可选 DFlash2 投机草稿权重包（.df2p / .pack / .strata / .gguf）路径"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let p = self.strata_extra_cfg.dflash.trim();
                                        let btns_w = if p.is_empty() { 80.0 } else { 175.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.dflash)
                                                .desired_width((ui.available_width() - btns_w).clamp(100.0, 340.0))
                                                .hint_text(i18n::t("可选，*.df2p / *dflash2* 权重路径")),
                                        );
                                        if ui
                                            .add_enabled(!picking_extra && !extra_mut_busy, egui::Button::new(i18n::t("浏览…")))
                                            .clicked()
                                        {
                                            pick_extra_file = Some(3);
                                        }
                                        if !self.strata_extra_cfg.dflash.trim().is_empty()
                                            && ui.add_enabled(!extra_mut_busy, egui::Button::new(i18n::t("清除"))).clicked()
                                        {
                                            self.strata_extra_cfg.dflash.clear();
                                        }
                                        let p = self.strata_extra_cfg.dflash.trim();
                                        if !p.is_empty() {
                                            if file_exists_cached(p) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("DFlash2 置信阈值 / 窗口上限"),
                                i18n::t("--draft-conf 推荐 0.35~0.5；--draft-cap 为单步最大草稿窗口（默认 6 或 8）"),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.draft_conf)
                                                .desired_width(80.0)
                                                .hint_text("0.45"),
                                        );
                                        let dc_s = self.strata_extra_cfg.draft_conf.trim();
                                        if !dc_s.is_empty()
                                            && !dc_s
                                                .parse::<f64>()
                                                .is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
                                        {
                                            ui.colored_label(err_col, i18n::t("需为 0~1 小数"));
                                        }
                                        ui.label(egui::RichText::new("--draft-cap").weak().size(11.0));
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.draft_cap)
                                                .desired_width(70.0)
                                                .hint_text("8"),
                                        );
                                        let cap_s = self.strata_extra_cfg.draft_cap.trim();
                                        if !cap_s.is_empty() && !cap_s.parse::<u32>().is_ok_and(|n| n >= 1) {
                                            ui.colored_label(err_col, i18n::t("需为正整数"));
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("Expert 路由表 (--expert-profile)"),
                                i18n::t("MoE 专家路由统计文件（expert-profile-*.bin）路径，用于加速专家缓存预热与路由命中"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let p = self.strata_extra_cfg.expert_profile.trim();
                                        let btns_w = if p.is_empty() { 80.0 } else { 175.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.expert_profile)
                                                .desired_width((ui.available_width() - btns_w).clamp(100.0, 340.0))
                                                .hint_text(i18n::t("可选，expert-profile-*.bin 路径")),
                                        );
                                        if ui
                                            .add_enabled(!picking_extra && !extra_mut_busy, egui::Button::new(i18n::t("浏览…")))
                                            .clicked()
                                        {
                                            pick_extra_file = Some(4);
                                        }
                                        if !self.strata_extra_cfg.expert_profile.trim().is_empty()
                                            && ui.add_enabled(!extra_mut_busy, egui::Button::new(i18n::t("清除"))).clicked()
                                        {
                                            self.strata_extra_cfg.expert_profile.clear();
                                        }
                                        let p = self.strata_extra_cfg.expert_profile.trim();
                                        if !p.is_empty() {
                                            if file_exists_cached(p) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("Pack 目录 (--pack)"),
                                i18n::t("Strata 模型 pack 目录路径（含 tokenizer/manifest 等元信息）"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let p = self.strata_extra_cfg.pack.trim();
                                        let btns_w = if p.is_empty() { 90.0 } else { 185.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.pack)
                                                .desired_width((ui.available_width() - btns_w).clamp(100.0, 340.0))
                                                .hint_text(i18n::t("可选，pack 目录路径")),
                                        );
                                        if ui
                                            .add_enabled(!picking_extra && !extra_mut_busy, egui::Button::new(i18n::t("选目录…")))
                                            .clicked()
                                        {
                                            pick_extra_pack_dir = true;
                                        }
                                        if !self.strata_extra_cfg.pack.trim().is_empty()
                                            && ui.add_enabled(!extra_mut_busy, egui::Button::new(i18n::t("清除"))).clicked()
                                        {
                                            self.strata_extra_cfg.pack.clear();
                                        }
                                        let p = self.strata_extra_cfg.pack.trim();
                                        if !p.is_empty() {
                                            if path_exists_cached(p) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("Native / Dense 权重"),
                                i18n::t("--native 与 --native-dense-gguf 对应的主干 / 稠密层权重文件路径（Qwen4 GSQ-RCO 使用）"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new("--native").weak().size(11.0));
                                        let was_empty = self.strata_extra_cfg.native_gguf.trim().is_empty();
                                        let extra_w = if was_empty { 64.0 } else { 156.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.native_gguf)
                                                .desired_width((ui.available_width() - extra_w).clamp(100.0, 320.0))
                                                .hint_text(i18n::t("可选，trunk*.gguf / 主权重路径")),
                                        );
                                        if !self.strata_extra_cfg.native_gguf.trim().is_empty() {
                                            if file_exists_cached(self.strata_extra_cfg.native_gguf.trim()) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                            if ui.small_button(i18n::t("清除")).clicked() {
                                                self.strata_extra_cfg.native_gguf.clear();
                                            }
                                        }
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new("--native-dense-gguf").weak().size(11.0));
                                        let was_empty = self.strata_extra_cfg.native_dense_gguf.trim().is_empty();
                                        let extra_w = if was_empty { 132.0 } else { 224.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.native_dense_gguf)
                                                .desired_width((ui.available_width() - extra_w).clamp(90.0, 280.0))
                                                .hint_text(i18n::t("可选，稠密层 .gguf 路径")),
                                        );
                                        if !self.strata_extra_cfg.native_dense_gguf.trim().is_empty() {
                                            if file_exists_cached(self.strata_extra_cfg.native_dense_gguf.trim()) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                            if ui.small_button(i18n::t("清除")).clicked() {
                                                self.strata_extra_cfg.native_dense_gguf.clear();
                                            }
                                        }
                                    });
                                },
                            );

                            ui.separator();
                            ui.label(egui::RichText::new(i18n::t("分词与环境")).weak().size(11.0));
                            ui.add_space(2.0);
                            tune_row(
                                ui,
                                lw,
                                i18n::t("Tokenizer 目录 (tokenizer)"),
                                i18n::t("Qwen4 等 Strata 包外置分词器目录路径"),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let p = self.strata_extra_cfg.tokenizer.trim();
                                        let btns_w = if p.is_empty() { 80.0 } else { 175.0 };
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.strata_extra_cfg.tokenizer)
                                                .desired_width((ui.available_width() - btns_w).clamp(100.0, 340.0))
                                                .hint_text(i18n::t("可选，tokenizer 目录路径")),
                                        );
                                        if ui
                                            .add_enabled(!picking_extra && !extra_mut_busy, egui::Button::new(i18n::t("浏览…")))
                                            .clicked()
                                        {
                                            pick_extra_tok_dir = true;
                                        }
                                        if !self.strata_extra_cfg.tokenizer.trim().is_empty()
                                            && ui.add_enabled(!extra_mut_busy, egui::Button::new(i18n::t("清除"))).clicked()
                                        {
                                            self.strata_extra_cfg.tokenizer.clear();
                                        }
                                        let p = self.strata_extra_cfg.tokenizer.trim();
                                        if !p.is_empty() {
                                            if path_exists_cached(p) {
                                                ui.colored_label(ok_col, "✓");
                                            } else {
                                                ui.colored_label(err_col, i18n::t("⚠ 缺失"));
                                            }
                                        }
                                    });
                                },
                            );

                            tune_row(
                                ui,
                                lw,
                                i18n::t("环境变量 (env)"),
                                i18n::t("写入运行配置 env 对象的引擎环境变量，每行一条 KEY=VALUE（如 STRATA_PCIE_FAST_LINK=1 / STRATA_HIP_MMVQ_IL=1 / STRATA_SOURCE=modelscope / NCXV_THREADS=4 / NCX_PEER_POOL=1）"),
                                |ui| {
                                    ui.add(
                                        egui::TextEdit::multiline(&mut self.strata_extra_cfg.env_vars)
                                            .desired_rows(2)
                                            .desired_width(ui.available_width().clamp(140.0, 380.0))
                                            .hint_text("STRATA_PCIE_FAST_LINK=1"),
                                    );
                                },
                            );
                });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled_ui(!extra_mut_busy, |ui| {
                                theme::small_soft_accent_button(
                                    ui,
                                    egui_phosphor::regular::MAGNIFYING_GLASS,
                                    i18n::t("自动扫描补全"),
                                )
                            })
                            .inner
                            .on_hover_text(i18n::t("扫描主模型同目录、ngram/ple/mtp 子目录及已配置模型目录下的可复用组件，自动填入 MTP / PLE / N-gram / Tokenizer"))
                            .on_disabled_hover_text(extra_busy_tip)
                            .clicked()
                        {
                            auto_scan_extra = true;
                        }
                        if ui
                            .add_enabled_ui(!extra_mut_busy, |ui| {
                                theme::small_icon_button(
                                    ui,
                                    egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE,
                                    i18n::t("还原"),
                                    false,
                                )
                            })
                            .inner
                            .on_disabled_hover_text(extra_busy_tip)
                            .clicked()
                        {
                            reset_extra = true;
                        }
                        ui.label(
                            egui::RichText::new(i18n::t("修改即时自动保存，下次启动生效"))
                                .weak()
                                .size(11.0),
                        );
                    });
                });
            if let Some(field) = pick_extra_file {
                let cp = cfg_path.clone();
                self.spawn_picker(ui.ctx(), move || BgUiResult::PickedStrataExtraFile {
                    cfg_path: cp,
                    field,
                    path: match field {
                        3 => pick_dflash_file(),
                        4 => pick_bin_file(),
                        _ => pick_mmproj_file(),
                    },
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
            if pick_extra_pack_dir {
                let cp = cfg_path.clone();
                self.spawn_picker(ui.ctx(), move || BgUiResult::PickedStrataExtraFile {
                    cfg_path: cp,
                    field: 5,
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
            let invalidate_extra_paths = |old: &script::StrataConfigExtra, new: &script::StrataConfigExtra| {
                for (a, b) in [
                    (&old.qwen4_mtp, &new.qwen4_mtp),
                    (&old.ple_gguf, &new.ple_gguf),
                    (&old.ngram, &new.ngram),
                    (&old.dflash, &new.dflash),
                    (&old.expert_profile, &new.expert_profile),
                    (&old.pack, &new.pack),
                    (&old.native_gguf, &new.native_gguf),
                    (&old.native_dense_gguf, &new.native_dense_gguf),
                    (&old.tokenizer, &new.tokenizer),
                ] {
                    if a != b {
                        invalidate_file_exists_cache(a);
                        invalidate_file_exists_cache(b);
                    }
                }
            };
            if auto_scan_extra {
                let primary_path = script::strata_primary_model_file_from_config(&cfg_path)
                    .filter(|p| std::path::Path::new(p).exists())
                    .or_else(|| {
                        cfg_comps
                            .iter()
                            .find(|(lbl, _, ok)| *ok && (lbl == "模型" || lbl == "主模型"))
                            .map(|(_, cp, _)| cp.clone())
                    })
                    .or_else(|| {
                        if script_path_for_health.is_some()
                            && !self.strata_model_cache.trim().is_empty()
                            && std::path::Path::new(&self.strata_model_cache).exists()
                        {
                            Some(self.strata_model_cache.clone())
                        } else {
                            None
                        }
                    });
                if let Some(mp) = primary_path {
                    let comps = script::find_model_companions_in_dirs(&mp, &self.config.model_dirs);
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
                    if self.strata_extra_cfg.expert_profile.trim().is_empty() {
                        if let Some(v) = comps.expert_profile {
                            self.strata_extra_cfg.expert_profile = v;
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
                        let mut to_save = self.strata_extra_cfg.clone();
                        let skipped =
                            sanitize_strata_extra_for_save(&mut to_save, &self.strata_extra_saved);
                        match script::save_strata_extra_to_config(&cfg_path, &to_save) {
                            Ok(_) => {
                                invalidate_extra_paths(&self.strata_extra_saved, &to_save);
                                self.strata_extra_saved = to_save;
                                self.sync_strata_env_params_from_config(&cfg_path, salt_key);
                                invalidate_strata_cfg_companions_cache(&cfg_path);
                                invalidate_matched_strata_cfg_cache();
                                crate::invalidate_all_companion_caches();
                                if let Some(sp) = script_path_for_health {
                                    invalidate_script_health_cache(sp);
                                }
                                if skipped.is_empty() {
                                    self.set_msg(
                                        crate::tf!("已自动补全并保存 {} 项伴随文件", filled),
                                        false,
                                    );
                                } else {
                                    self.set_msg(
                                        crate::tf!(
                                            "已自动补全并保存 {} 项伴随文件（跳过非法字段：{}）",
                                            filled,
                                            skipped.join("、")
                                        ),
                                        false,
                                    );
                                }
                            }
                            Err(e) => {
                                self.strata_extra_cfg = self.strata_extra_saved.clone();
                                self.set_msg(crate::tf!("自动补全保存失败：{}", e), true);
                            }
                        }
                    } else {
                        self.set_msg(i18n::t("未发现可补全的新伴随文件（或字段均已填写）"), false);
                    }
                } else {
                    self.set_msg(i18n::t("未定位到主模型文件路径，无法自动扫描伴随文件"), true);
                }
            }
            if reset_extra {
                self.strata_extra_cfg = self.strata_extra_origin.clone();
                match script::save_strata_extra_to_config(&cfg_path, &self.strata_extra_cfg) {
                    Ok(_) => {
                        invalidate_extra_paths(&self.strata_extra_saved, &self.strata_extra_cfg);
                        self.strata_extra_saved = self.strata_extra_cfg.clone();
                        self.sync_strata_env_params_from_config(&cfg_path, salt_key);
                        invalidate_strata_cfg_companions_cache(&cfg_path);
                        invalidate_matched_strata_cfg_cache();
                        if let Some(sp) = script_path_for_health {
                            invalidate_script_health_cache(sp);
                        }
                        self.set_msg(i18n::t("已还原高级参数"), false);
                    }
                    Err(e) => {
                        self.strata_extra_cfg = self.strata_extra_saved.clone();
                        self.set_msg(crate::tf!("还原失败：{}", e), true);
                    }
                }
            } else if !extra_mut_busy
                && self.strata_extra_cfg != self.strata_extra_saved
                && self.autosave_ready(ui.ctx())
            {
                let mut to_save = self.strata_extra_cfg.clone();
                let _ = sanitize_strata_extra_for_save(&mut to_save, &self.strata_extra_saved);
                if to_save != self.strata_extra_saved {
                    match script::save_strata_extra_to_config(&cfg_path, &to_save) {
                        Ok(_) => {
                            invalidate_extra_paths(&self.strata_extra_saved, &to_save);
                            self.strata_extra_saved = to_save;
                            self.sync_strata_env_params_from_config(&cfg_path, salt_key);
                            invalidate_strata_cfg_companions_cache(&cfg_path);
                            invalidate_matched_strata_cfg_cache();
                            if let Some(sp) = script_path_for_health {
                                invalidate_script_health_cache(sp);
                            }
                        }
                        Err(e) => {
                            self.strata_extra_cfg = self.strata_extra_saved.clone();
                            self.set_msg(crate::tf!("保存失败：{}", e), true);
                        }
                    }
                }
            }
    }

    fn sync_strata_env_params_from_config(&mut self, cfg_path: &std::path::Path, salt_key: &str) {
        let Some(reloaded) = script::load_strata_params_from_config(cfg_path) else {
            return;
        };
        // Strata 0.2.34：路由字段已退役，只同步仍有效的并发槽、RAM 预留、投机模式与思考/推理强度；旧 qwen4_route 残留一律清空
        if let Some(ref mut sp) = self.strata_params {
            sp.qwen4_route.clear();
            sp.parallel = reloaded.parallel.clone();
            sp.ram_keep_gib = reloaded.ram_keep_gib.clone();
            sp.drafting = reloaded.drafting.clone();
            sp.thinking = reloaded.thinking.clone();
            sp.effort = reloaded.effort.clone();
        }
        if let Some(ref mut sp) = self.strata_params_saved {
            sp.qwen4_route.clear();
            sp.parallel = reloaded.parallel.clone();
            sp.ram_keep_gib = reloaded.ram_keep_gib.clone();
            sp.drafting = reloaded.drafting.clone();
            sp.thinking = reloaded.thinking.clone();
            sp.effort = reloaded.effort.clone();
        }
        if let Some(mname) = salt_key.strip_prefix("m_") {
            let reloaded_extra = script::load_strata_extra_from_config(cfg_path);
            let mkey = format!("m:{}", mname);
            let prefix = format!("{}|", mkey);
            if self
                .edit_key
                .as_deref()
                .is_some_and(|k| k == mkey || k.starts_with(&prefix))
            {
                self.m_edit.qwen4_route.clear();
                self.m_edit.parallel = reloaded.parallel.clone();
                self.m_edit.ram_keep_gib = reloaded.ram_keep_gib.clone();
                self.m_edit.drafting = reloaded.drafting.clone();
                self.m_edit.reasoning = reloaded.thinking.clone();
                self.m_edit.reasoning_effort = reloaded.effort.clone();
                if let Some(ref ex) = reloaded_extra {
                    let new_ple = ex.ple_gguf.trim();
                    let new_ng = ex.ngram.trim();
                    if self.m_edit.ple_gguf.trim() != new_ple {
                        invalidate_file_exists_cache(&self.m_edit.ple_gguf);
                        invalidate_file_exists_cache(new_ple);
                        self.m_edit.ple_gguf = new_ple.to_string();
                    }
                    if self.m_edit.ngram.trim() != new_ng {
                        invalidate_file_exists_cache(&self.m_edit.ngram);
                        invalidate_file_exists_cache(new_ng);
                        self.m_edit.ngram = new_ng.to_string();
                    }
                }
            }
            if let Some(idx) = self
                .model_store
                .models
                .iter()
                .position(|x| x.name == mname)
            {
                let prev = self.model_store.models[idx].clone();
                let mut changed = apply_strata_env_to_model_params(
                    &mut self.model_store.models[idx].params,
                    &reloaded.ram_keep_gib,
                );
                if self.model_store.models[idx].params.parallel != reloaded.parallel {
                    self.model_store.models[idx].params.parallel = reloaded.parallel.clone();
                    changed = true;
                }
                if self.model_store.models[idx].params.drafting != reloaded.drafting {
                    self.model_store.models[idx].params.drafting = reloaded.drafting.clone();
                    changed = true;
                }
                if self.model_store.models[idx].params.reasoning != reloaded.thinking {
                    self.model_store.models[idx].params.reasoning = reloaded.thinking.clone();
                    changed = true;
                }
                if self.model_store.models[idx].params.reasoning_effort != reloaded.effort {
                    self.model_store.models[idx].params.reasoning_effort = reloaded.effort.clone();
                    changed = true;
                }
                if let Some(ref ex) = reloaded_extra {
                    let new_ple = ex.ple_gguf.trim();
                    let new_ng = ex.ngram.trim();
                    if self.model_store.models[idx].params.ple_gguf != new_ple {
                        invalidate_file_exists_cache(&self.model_store.models[idx].params.ple_gguf);
                        invalidate_file_exists_cache(new_ple);
                        self.model_store.models[idx].params.ple_gguf = new_ple.to_string();
                        changed = true;
                    }
                    if self.model_store.models[idx].params.ngram != new_ng {
                        invalidate_file_exists_cache(&self.model_store.models[idx].params.ngram);
                        invalidate_file_exists_cache(new_ng);
                        self.model_store.models[idx].params.ngram = new_ng.to_string();
                        changed = true;
                    }
                }
                if changed {
                    let entry = &mut self.model_store.models[idx];
                    if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                        entry.sync_active_profile();
                    }
                    if !self.save_models() {
                        self.model_store.models[idx] = prev;
                    }
                }
            }
        }
    }

    pub(super) fn strata_auto_tune_section(
        &mut self,
        ui: &mut egui::Ui,
        s: &ModelScript,
        skey: &str,
        model: &str,
        bin: &str,
    ) {
        let th = theme::Theme::from_ctx(ui.ctx());
        let ok_col = theme::readable_accent(theme::OK, th.dark);
        let warn_col = theme::readable_accent(theme::WARN, th.dark);
        let busy = self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst);
        let plan_busy = self.strata_plan_busy.load(std::sync::atomic::Ordering::SeqCst);
        let engine_updating = self.engine_job.running;
        let other_task_busy = self.engine_action_busy()
            || self.bench_running
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst);
        let tune_mut_busy = busy || plan_busy || engine_updating || other_task_busy;
        let tune_busy_tip = i18n::t("正在执行引擎、调优或压测任务，请稍候");
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        let tune_lw = tune_label_width(ui);
        ui.add_enabled_ui(!tune_mut_busy, |ui| {
                tune_row_plain(ui, tune_lw, i18n::t("模式"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (v, l) in [
                            ("quick", i18n::t("quick（约 20 分钟）")),
                            ("thorough", i18n::t("thorough（最多 2 小时，更准）")),
                        ] {
                            if theme::pill(ui, l, self.strata_mode == v).clicked() {
                                self.strata_mode = v.to_string();
                            }
                        }
                    });
                });

                tune_row_plain(ui, tune_lw, i18n::t("目标"), |ui| {
                    ui.horizontal_wrapped(|ui| {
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
                });

                tune_row_plain(ui, tune_lw, i18n::t("用途"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (v, l) in [
                            ("chat", i18n::t("聊天")),
                            ("coding", i18n::t("写代码（也算长提示词速度）")),
                        ] {
                            if theme::pill(ui, l, self.strata_use == v).clicked() {
                                self.strata_use = v.to_string();
                            }
                        }
                    });
                });

                if let Some(cfg_path) = self.strata_cfg_path.clone() {
                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                    let mut pick_vis_mmproj = false;
                    tune_row(
                        ui,
                        tune_lw,
                        i18n::t("视觉"),
                        i18n::t("启用多模态看图能力；Strata 运行配置支持直接指定任意目录下的 mmproj 文件并选择 GPU/CPU 运行"),
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(&mut self.strata_vision_cfg.enabled, i18n::t("启用视觉"));
                                ui.add_space(6.0);
                                ui.label(egui::RichText::new(i18n::t("设备")).weak());
                                if theme::pill(ui, "CPU", !self.strata_vision_cfg.gpu).clicked() {
                                    self.strata_vision_cfg.gpu = false;
                                }
                                if theme::pill(ui, "GPU", self.strata_vision_cfg.gpu).clicked() {
                                    self.strata_vision_cfg.gpu = true;
                                }
                                ui.add_space(6.0);
                                ui.label(egui::RichText::new("max_tokens").weak())
                                    .on_hover_text(i18n::t("视觉编码器单张图片描述最大 token 数（如 300）"));
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_vision_cfg.max_tokens)
                                        .desired_width(56.0)
                                        .hint_text("300"),
                                );
                                let vmt = self.strata_vision_cfg.max_tokens.trim();
                                if !vmt.is_empty() && !vmt.parse::<u32>().is_ok_and(|n| n > 0) {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为正整数"),
                                    );
                                }
                                ui.label(egui::RichText::new("threads").weak())
                                    .on_hover_text(i18n::t("视觉编码器 CPU 推理线程数（如 12）"));
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_vision_cfg.threads)
                                        .desired_width(48.0)
                                        .hint_text("12"),
                                );
                                let vth = self.strata_vision_cfg.threads.trim();
                                if !vth.is_empty() && !vth.parse::<u32>().is_ok_and(|n| n > 0) {
                                    ui.colored_label(
                                        theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                        i18n::t("需为正整数"),
                                    );
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let btns_w = if self.strata_vision_cfg.mmproj.trim().is_empty() {
                                    72.0
                                } else {
                                    135.0
                                };
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.strata_vision_cfg.mmproj)
                                        .desired_width((ui.available_width() - btns_w).clamp(110.0, 360.0))
                                        .hint_text(i18n::t("指定任意目录下的 .gguf / .strata 视觉文件路径")),
                                );
                                if ui
                                    .add_enabled(!picking && !tune_mut_busy, egui::Button::new(i18n::t("浏览…")))
                                    .on_disabled_hover_text(if picking { i18n::t("文件选择窗口已打开") } else { tune_busy_tip })
                                    .clicked()
                                {
                                    pick_vis_mmproj = true;
                                }
                                if !self.strata_vision_cfg.mmproj.trim().is_empty()
                                    && ui
                                        .add_enabled(!tune_mut_busy, egui::Button::new(i18n::t("清除")))
                                        .on_disabled_hover_text(tune_busy_tip)
                                        .clicked()
                                {
                                    self.strata_vision_cfg.mmproj.clear();
                                }
                            });
                            mmproj_missing_warn(ui, &self.strata_vision_cfg.mmproj);
                        },
                    );
                    if pick_vis_mmproj {
                        let cp = cfg_path.clone();
                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedMmprojForStrataCfg {
                            cfg_path: cp,
                            path: pick_mmproj_file(),
                        });
                    }
                    if !tune_mut_busy
                        && self.strata_vision_cfg != self.strata_vision_saved
                        && self.autosave_ready(ui.ctx())
                    {
                        let vmt_s = self.strata_vision_cfg.max_tokens.trim();
                        let vmt_ok = vmt_s.is_empty() || vmt_s.parse::<u32>().is_ok_and(|n| n > 0);
                        let vth_s = self.strata_vision_cfg.threads.trim();
                        let vth_ok = vth_s.is_empty() || vth_s.parse::<u32>().is_ok_and(|n| n > 0);
                        let mut vis_save = self.strata_vision_cfg.clone();
                        if !vmt_ok {
                            vis_save.max_tokens = self.strata_vision_saved.max_tokens.clone();
                        }
                        if !vth_ok {
                            vis_save.threads = self.strata_vision_saved.threads.clone();
                        }
                        if vis_save != self.strata_vision_saved {
                            let old_mm = self.strata_vision_saved.mmproj.clone();
                            let new_mm = vis_save.mmproj.clone();
                            match script::save_strata_vision_to_config(&cfg_path, &vis_save) {
                                Ok(_) => {
                                    self.strata_vision_saved = vis_save;
                                    if old_mm != new_mm {
                                        invalidate_file_exists_cache(&old_mm);
                                        invalidate_file_exists_cache(&new_mm);
                                    }
                                    invalidate_strata_cfg_companions_cache(&cfg_path);
                                    invalidate_matched_strata_cfg_cache();
                                    invalidate_script_health_cache(&s.path);
                                }
                                Err(e) => {
                                    self.strata_vision_cfg = self.strata_vision_saved.clone();
                                    self.set_msg(crate::tf!("保存失败：{}", e), true);
                                }
                            }
                        }
                    }
                } else {
                    let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
                    let mut pick_link_json = false;
                    tune_row(
                        ui,
                        tune_lw,
                        i18n::t("视觉"),
                        i18n::t("启用多模态看图能力；Strata 运行配置支持直接指定任意目录下的 mmproj 文件并选择 GPU/CPU 运行"),
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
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
                            ui.add_space(4.0);
                            if ui
                                .add_enabled(!picking && !tune_mut_busy, egui::Button::new(i18n::t("关联 Strata 配置 (.json)")).small())
                                .on_disabled_hover_text(if picking { i18n::t("文件选择窗口已打开") } else { tune_busy_tip })
                                .clicked()
                            {
                                pick_link_json = true;
                            }
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(i18n::t(
                                        "关联后可直接编辑自定义 mmproj、资源预留与投机参数",
                                    ))
                                    .weak()
                                    .size(11.0),
                                )
                                .wrap(),
                            );
                        },
                    );
                    if pick_link_json {
                        let sp = s.path.clone();
                        self.spawn_picker(ui.ctx(), move || BgUiResult::PickedStrataJsonForScript {
                            script_path: sp,
                            path: pick_json_file(),
                        });
                    }
                }

                tune_row_plain(ui, tune_lw, i18n::t("API Key"), |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.strata_api_key_buf)
                            .password(true)
                            .desired_width(ui.available_width().clamp(120.0, 280.0))
                            .hint_text(i18n::t("留空 = strata 自动生成")),
                    );
                    let commit = !tune_mut_busy
                        && (r.lost_focus()
                            || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))));
                    if commit {
                        let trimmed = self.strata_api_key_buf.trim().to_string();
                        let bad = !script::valid_api_key(&trimmed);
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
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t("固定 key：填了就用它启动，留空则随机"))
                                .weak()
                                .size(11.0),
                        )
                        .wrap(),
                    );
                    if !self.config.strata_api_key.trim().is_empty() {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(i18n::t(
                                    "已由设置页全局 Strata API Key 接管（清除全局 Key 后此处才生效）",
                                ))
                                .color(warn_col)
                                .size(11.0),
                            )
                            .wrap(),
                        );
                    }
                });
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let can_plan_or_tune = !tune_mut_busy
                && !bin.is_empty()
                && !model.is_empty();
            if ui
                .add_enabled_ui(can_plan_or_tune, |ui| {
                    theme::icon_button(
                        ui,
                        egui_phosphor::regular::LIST_BULLETS,
                        i18n::t("查看调参计划"),
                        false,
                    )
                })
                .inner
                .on_disabled_hover_text(i18n::t("正在执行其他引擎、调优或压测任务，或未定位引擎/模型路径"))
                .clicked()
                && !self
                    .strata_plan_busy
                    .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                let slot = self.strata_plan_slot.clone();
                let pbusy = self.strata_plan_busy.clone();
                let bin2 = bin.to_string();
                let model2 = model.to_string();
                let skey2 = skey.to_string();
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
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((skey2, text));
                    ctx.request_repaint();
                });
                self.set_msg(i18n::t("正在生成调参计划…"), false);
            }
            if ui
                .add_enabled_ui(can_plan_or_tune, |ui| {
                    theme::soft_accent_button_sized(
                        ui,
                        egui_phosphor::regular::SPARKLE,
                        i18n::t("开始自动调参"),
                        egui::vec2(130.0, 28.0),
                    )
                })
                .inner
                .on_disabled_hover_text(i18n::t("正在执行其他引擎、调优或压测任务，或未定位引擎/模型路径"))
                .clicked()
            {
                let any_other_running = !self.launching.is_empty()
                    || self.scripts.iter().any(|x| x.running || x.loading)
                    || self.model_store.models.iter().any(|m| {
                        let (r, l, _) = self.model_state(m);
                        r || l
                    });
                let eff_port = script::normalize_port_token(
                    &script::port_override_for(skey).unwrap_or_else(|| s.port.clone()),
                );
                if self.engine_action_busy()
                    || self.engine_job.running
                    || self.bench_running
                    || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
                    || plan_busy
                    || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
                {
                    self.set_msg(i18n::t("正在启动、切换或执行其他调优任务，请稍候再开始调参"), true);
                } else if !eff_port.is_empty() && script::port_listening_fresh(&eff_port) {
                    self.set_msg(
                        crate::tf!("端口 {} 上有引擎在跑，调参要独占显卡，先把它停掉", eff_port),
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
                    *self.strata_tune_key.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(skey.to_string());
                    self.strata_tune_out
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear();
                    *self.strata_tune_done.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    let args: Vec<String> = vec![
                        "tune".into(),
                        "auto".into(),
                        model.to_string(),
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
                    let bin2 = bin.to_string();
                    let skey2 = skey.to_string();
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(busy_flag);
                        let started = std::time::Instant::now();
                        let low_bin = bin2.to_ascii_lowercase();
                        let is_batch = low_bin.ends_with(".cmd") || low_bin.ends_with(".bat");
                        if is_batch
                            && (crate::proc::has_win_cmd_meta(&bin2)
                                || args.iter().any(|a| crate::proc::has_win_cmd_meta(a)))
                        {
                            let msg = i18n::t("引擎或模型路径包含 cmd 特殊字符，已拒绝通过 .bat 启动").to_string();
                            *done.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some((skey2, false, msg));
                            ctx.request_repaint();
                            return;
                        }
                        #[cfg(target_os = "windows")]
                        let mut cmd = if is_batch {
                            crate::proc::win_cmd_batch(&bin2, &args)
                        } else {
                            let mut c = crate::proc::hidden(&bin2);
                            c.args(&args);
                            c
                        };
                        #[cfg(not(target_os = "windows"))]
                        let mut cmd = {
                            let mut c = crate::proc::hidden(&bin2);
                            c.args(&args);
                            c
                        };
                        cmd.stdin(std::process::Stdio::null())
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
                        *done.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some((skey2, ok, summary));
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
            if plan_key.as_str() == skey {
                ui.add_space(8.0);
                theme::section(ui, i18n::t("计划"));
                theme::terminal_frame(th).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("strata_plan")
                        .max_height(200.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(plan)
                                    .monospace()
                                    .size(12.0)
                                    .color(th.text),
                            );
                        });
                });
            }
        }

        let tune_matches = self
            .strata_tune_key
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_deref()
            == Some(skey);
        let out_text = if tune_matches {
            self.strata_tune_out
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        } else {
            String::new()
        };
        let done = self
            .strata_tune_done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|(k, _, _)| k.as_str() == skey);
        if !out_text.trim().is_empty() || done.is_some() {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                theme::section(ui, i18n::t("调参输出"));
                if !out_text.trim().is_empty()
                    && theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::COPY,
                        i18n::t("复制全部"),
                        false,
                    )
                    .clicked()
                {
                    ui.ctx().copy_text(out_text.clone());
                    self.set_msg(i18n::t("已复制全部日志"), false);
                }
            });
            if let Some((_, ok, d)) = done {
                ui.colored_label(if ok { ok_col } else { warn_col }, d);
            }
            theme::terminal_frame(th).show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("strata_out")
                    .max_height(220.0)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(&out_text)
                                .monospace()
                                .size(11.0)
                                .color(th.text),
                        );
                    });
            });
        }

        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t("调参期间会独占显卡并反复起停引擎，别同时开别的模型；结果存成 preset 后，下次启动会自动带上"))
                    .weak()
                    .size(11.0),
            )
            .wrap(),
        );
    }
}

fn sanitize_strata_extra_for_save(
    to_save: &mut script::StrataConfigExtra,
    saved: &script::StrataConfigExtra,
) -> Vec<&'static str> {
    let mut skipped = Vec::new();
    let spec_s = to_save.spec.trim();
    if !spec_s.is_empty() && !spec_s.parse::<u32>().is_ok_and(|n| n > 0) {
        to_save.spec = saved.spec.clone();
        skipped.push("--spec");
    }
    let minp_s = to_save.spec_min_p.trim();
    if !minp_s.is_empty()
        && !minp_s
            .parse::<f64>()
            .is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
    {
        to_save.spec_min_p = saved.spec_min_p.clone();
        skipped.push("--spec-min-p");
    }
    let mtp_s = to_save.qwen4_mtp_spec.trim();
    if !mtp_s.is_empty() && !mtp_s.parse::<u32>().is_ok_and(|n| n > 0) {
        to_save.qwen4_mtp_spec = saved.qwen4_mtp_spec.clone();
        skipped.push("qwen4_mtp_spec");
    }
    let vr_s = to_save.vram_reserve_mib.trim();
    if !vr_s.is_empty() && vr_s.parse::<u64>().is_err() {
        to_save.vram_reserve_mib = saved.vram_reserve_mib.clone();
        skipped.push("vram_reserve_mib");
    }
    let batch_s = to_save.batch.trim();
    if !batch_s.is_empty() && !batch_s.parse::<u32>().is_ok_and(|n| n >= 1) {
        to_save.batch = saved.batch.clone();
        skipped.push("--batch");
    }
    let cap_s = to_save.draft_cap.trim();
    if !cap_s.is_empty() && !cap_s.parse::<u32>().is_ok_and(|n| n >= 1) {
        to_save.draft_cap = saved.draft_cap.clone();
        skipped.push("--draft-cap");
    }
    let pcie_s = to_save.pcie_frac.trim();
    if !pcie_s.is_empty()
        && !pcie_s
            .parse::<f64>()
            .is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
    {
        to_save.pcie_frac = saved.pcie_frac.clone();
        skipped.push("--pcie-frac");
    }
    let dc_s = to_save.draft_conf.trim();
    if !dc_s.is_empty()
        && !dc_s
            .parse::<f64>()
            .is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
    {
        to_save.draft_conf = saved.draft_conf.clone();
        skipped.push("--draft-conf");
    }
    skipped
}

fn apply_strata_env_to_model_params(
    params: &mut model_store::ModelParams,
    ram_keep_gib: &str,
) -> bool {
    let mut changed = false;
    // Strata 0.2.34：STRATA_QWEN4_ON_MAIN 已退役，同步时顺手清掉模型库里残留的旧路由值
    if !params.qwen4_route.is_empty() {
        params.qwen4_route.clear();
        changed = true;
    }
    if params.ram_keep_gib != ram_keep_gib {
        params.ram_keep_gib = ram_keep_gib.to_string();
        changed = true;
    }
    changed
}

#[cfg(test)]
mod strata_config_tests {
    use super::apply_strata_env_to_model_params;

    #[test]
    fn test_apply_strata_env_to_model_params_tracks_changes() {
        let mut p = crate::model_store::ModelParams::default();
        assert!(!apply_strata_env_to_model_params(&mut p, ""));
        assert!(apply_strata_env_to_model_params(&mut p, "6"));
        assert_eq!(p.ram_keep_gib, "6");
        assert_eq!(p.qwen4_route, "");
        assert!(!apply_strata_env_to_model_params(&mut p, "6"));
        // 旧模型库残留的路由值在同步时被清掉，且视为有变更
        p.qwen4_route = "main".into();
        assert!(apply_strata_env_to_model_params(&mut p, "6"));
        assert_eq!(p.qwen4_route, "");
        assert_eq!(p.ram_keep_gib, "6");
    }
}
