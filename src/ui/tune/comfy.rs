//! ComfyUI / SD 脚本调参页与工作流启动项生成。

use super::{tune_label_width, tune_row_plain};
use crate::*;
use egui_phosphor::regular as icons;

impl App {
    /// 调参页：win11 式表单（开关 + 输入框），默认加载脚本原值，改动标黄。
    /// 返回 Some(脚本) 表示用户点了「一键优化」。
    ///
    /// ComfyUI / SD 的调参页。这些参数由脚本启动时追加到 main.py 启动行，
    /// 原脚本不动（生成 scripts/.lan 下的副本），所以随时能改回来。
    pub(crate) fn comfy_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) -> Option<String> {
        egui::ScrollArea::vertical()
            .id_salt("comfy_tune_scroll")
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

        ui.add(
            egui::Label::new(
                egui::RichText::new(i18n::t(
                    "ComfyUI 自己的启动优化参数（切到 --help 里实际存在的那些）。留「默认」= 不加参数；保存后下次启动生效，原脚本不会被改动。",
                ))
                .weak(),
            )
            .wrap(),
        );
        ui.add_space(6.0);

        let comfy_mut_busy = self.engine_action_busy()
            || self.engine_job.running
            || self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        let lw = tune_label_width(ui);
        ui.add_enabled_ui(!comfy_mut_busy, |ui| {
                let combo_w = (ui.available_width() - lw - 24.0).clamp(120.0, 240.0);
                tune_row_plain(ui, lw, i18n::t("显存模式"), |ui| {
                    egui::ComboBox::from_id_salt("cvram")
                        .selected_text(if p.vram.is_empty() {
                            i18n::t("默认（自动）")
                        } else {
                            p.vram.as_str()
                        })
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.comfy_edit.vram, String::new(), i18n::t("默认（自动）"));
                            ui.selectable_value(&mut self.comfy_edit.vram, "normalvram".into(), i18n::t("--normalvram 标准显存"));
                            ui.selectable_value(&mut self.comfy_edit.vram, "highvram".into(), i18n::t("--highvram 全进显存"));
                            ui.selectable_value(&mut self.comfy_edit.vram, "lowvram".into(), i18n::t("--lowvram 省显存"));
                            ui.selectable_value(&mut self.comfy_edit.vram, "novram".into(), i18n::t("--novram 几乎全放内存"));
                            ui.selectable_value(&mut self.comfy_edit.vram, "gpu-only".into(), i18n::t("--gpu-only 只留 GPU"));
                            ui.selectable_value(&mut self.comfy_edit.vram, "cpu".into(), i18n::t("--cpu 纯 CPU"));
                        });
                });

                tune_row_plain(ui, lw, i18n::t("预留显存(G)"), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.comfy_edit.reserve)
                                .hint_text(i18n::t("空=默认，例如 1.5"))
                                .desired_width(120.0),
                        );
                        let res_s = self.comfy_edit.reserve.trim();
                        if !res_s.is_empty()
                            && !res_s.parse::<f64>().is_ok_and(|v| v.is_finite() && v >= 0.0)
                        {
                            ui.colored_label(
                                theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                i18n::t("需为非负数字"),
                            );
                        }
                    });
                });

                tune_row_plain(ui, lw, "Attention", |ui| {
                    egui::ComboBox::from_id_salt("cattn")
                        .selected_text(if p.attention.is_empty() {
                            i18n::t("默认")
                        } else {
                            p.attention.as_str()
                        })
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.comfy_edit.attention, String::new(), i18n::t("默认"));
                            ui.selectable_value(&mut self.comfy_edit.attention, "pytorch".into(), "--use-pytorch-cross-attention");
                            ui.selectable_value(&mut self.comfy_edit.attention, "sage".into(), i18n::t("--use-sage-attention（快）"));
                            ui.selectable_value(&mut self.comfy_edit.attention, "flash".into(), "--use-flash-attention");
                            ui.selectable_value(&mut self.comfy_edit.attention, "split".into(), "--use-split-cross-attention");
                            ui.selectable_value(&mut self.comfy_edit.attention, "quad".into(), "--use-quad-cross-attention");
                            ui.selectable_value(&mut self.comfy_edit.attention, "ck".into(), "--use-ck-attention");
                        });
                });

                tune_row_plain(ui, lw, i18n::t("内存缓存"), |ui| {
                    egui::ComboBox::from_id_salt("ccache")
                        .selected_text(match p.cache.as_str() {
                            "ram" => "--cache-ram",
                            "none" => "--cache-none",
                            "classic" => "--cache-classic",
                            _ => i18n::t("默认"),
                        })
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.comfy_edit.cache, String::new(), i18n::t("默认"));
                            ui.selectable_value(&mut self.comfy_edit.cache, "ram".into(), "--cache-ram");
                            ui.selectable_value(&mut self.comfy_edit.cache, "none".into(), i18n::t("--cache-none（最省内存）"));
                            ui.selectable_value(&mut self.comfy_edit.cache, "classic".into(), "--cache-classic");
                        });
                });

                tune_row_plain(ui, lw, i18n::t("LRU 缓存 (--cache-lru)"), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.comfy_edit.cache_lru)
                                .hint_text(i18n::t("空=默认，例如 10"))
                                .desired_width(120.0),
                        );
                        let lru_s = self.comfy_edit.cache_lru.trim();
                        if !lru_s.is_empty() && lru_s.parse::<u64>().is_err() {
                            ui.colored_label(
                                theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                                i18n::t("需为非负整数"),
                            );
                        }
                    });
                });

                tune_row_plain(ui, lw, i18n::t("UNet 精度"), |ui| {
                    egui::ComboBox::from_id_salt("cunet")
                        .selected_text(match p.unet.as_str() {
                            "fp16" => "--fp16-unet",
                            "bf16" => "--bf16-unet",
                            "fp8_e4m3fn" => "--fp8_e4m3fn-unet",
                            "fp8_e5m2" => "--fp8_e5m2-unet",
                            _ => i18n::t("默认"),
                        })
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.comfy_edit.unet, String::new(), i18n::t("默认"));
                            ui.selectable_value(&mut self.comfy_edit.unet, "bf16".into(), "--bf16-unet");
                            ui.selectable_value(&mut self.comfy_edit.unet, "fp16".into(), "--fp16-unet");
                            ui.selectable_value(&mut self.comfy_edit.unet, "fp8_e4m3fn".into(), i18n::t("--fp8_e4m3fn-unet（省显存）"));
                            ui.selectable_value(&mut self.comfy_edit.unet, "fp8_e5m2".into(), "--fp8_e5m2-unet");
                        });
                });

                tune_row_plain(ui, lw, i18n::t("VAE 精度"), |ui| {
                    egui::ComboBox::from_id_salt("cvae")
                        .selected_text(if p.vae.is_empty() {
                            i18n::t("默认")
                        } else {
                            p.vae.as_str()
                        })
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.comfy_edit.vae, String::new(), i18n::t("默认"));
                            ui.selectable_value(&mut self.comfy_edit.vae, "fp16".into(), i18n::t("--fp16-vae（省显存）"));
                            ui.selectable_value(&mut self.comfy_edit.vae, "bf16".into(), "--bf16-vae");
                            ui.selectable_value(&mut self.comfy_edit.vae, "fp32".into(), i18n::t("--fp32-vae（质量优先）"));
                            ui.selectable_value(&mut self.comfy_edit.vae, "cpu".into(), "--cpu-vae");
                        });
                });

                tune_row_plain(ui, lw, i18n::t("Text Encoder 精度"), |ui| {
                    egui::ComboBox::from_id_salt("ctextenc")
                        .selected_text(if p.text_enc.is_empty() {
                            i18n::t("默认")
                        } else {
                            p.text_enc.as_str()
                        })
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.comfy_edit.text_enc, String::new(), i18n::t("默认"));
                            ui.selectable_value(
                                &mut self.comfy_edit.text_enc,
                                "fp8_e4m3fn".into(),
                                i18n::t("--fp8_e4m3fn-text-enc（省显存）"),
                            );
                            ui.selectable_value(&mut self.comfy_edit.text_enc, "fp8_e5m2".into(), "--fp8_e5m2-text-enc");
                            ui.selectable_value(&mut self.comfy_edit.text_enc, "fp16".into(), "--fp16-text-enc");
                            ui.selectable_value(&mut self.comfy_edit.text_enc, "bf16".into(), "--bf16-text-enc");
                            ui.selectable_value(&mut self.comfy_edit.text_enc, "fp32".into(), "--fp32-text-enc");
                        });
                });

                tune_row_plain(ui, lw, i18n::t("采样预览"), |ui| {
                    egui::ComboBox::from_id_salt("cprev")
                        .selected_text(if p.preview.is_empty() {
                            i18n::t("默认")
                        } else {
                            p.preview.as_str()
                        })
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.comfy_edit.preview, String::new(), i18n::t("默认"));
                            ui.selectable_value(&mut self.comfy_edit.preview, "none".into(), "--preview-method none");
                            ui.selectable_value(&mut self.comfy_edit.preview, "auto".into(), "--preview-method auto");
                            ui.selectable_value(&mut self.comfy_edit.preview, "latent2rgb".into(), "--preview-method latent2rgb");
                            ui.selectable_value(&mut self.comfy_edit.preview, "taesd".into(), "--preview-method taesd");
                        });
                });

                tune_row_plain(ui, lw, "CUDA malloc", |ui| {
                    egui::ComboBox::from_id_salt("cmalloc")
                        .selected_text(match p.cuda_malloc.as_str() {
                            "on" => "--cuda-malloc",
                            "off" => "--disable-cuda-malloc",
                            _ => i18n::t("默认"),
                        })
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.comfy_edit.cuda_malloc, String::new(), i18n::t("默认"));
                            ui.selectable_value(&mut self.comfy_edit.cuda_malloc, "on".into(), "--cuda-malloc");
                            ui.selectable_value(&mut self.comfy_edit.cuda_malloc, "off".into(), "--disable-cuda-malloc");
                        });
                });

                tune_row_plain(ui, lw, i18n::t("其他开关"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut self.comfy_edit.fast, "--fast");
                        ui.checkbox(&mut self.comfy_edit.no_smart_memory, "--disable-smart-memory");
                        ui.checkbox(&mut self.comfy_edit.async_offload, "--async-offload");
                        ui.checkbox(&mut self.comfy_edit.no_auto_launch, "--disable-auto-launch");
                        ui.checkbox(&mut self.comfy_edit.disable_metadata, "--disable-metadata");
                        ui.checkbox(&mut self.comfy_edit.supports_fp8_compute, "--supports-fp8-compute");
                        ui.checkbox(&mut self.comfy_edit.mmap_torch_files, "--mmap-torch-files");
                    });
                });

                tune_row_plain(ui, lw, i18n::t("额外参数"), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.comfy_edit.extra)
                            .hint_text(i18n::t("原样追加，例如 --fast fp16_accumulation --cache-ram 16"))
                            .desired_width(ui.available_width().clamp(80.0, 430.0)),
                    );
                });
        });

        let args = self.comfy_edit.to_args();
        let dark = ui.visuals().dark_mode;
        ui.add_space(8.0);
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(i18n::t("将要追加到启动行：")).weak().size(11.5));
            ui.add_space(3.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(if args.is_empty() {
                        i18n::t("（无参数，按原脚本启动）").to_string()
                    } else {
                        args.clone()
                    })
                    .monospace()
                    .color(if args.is_empty() {
                        ui.visuals().weak_text_color()
                    } else {
                        theme::readable_accent(theme::ACCENT, dark)
                    }),
                )
                .wrap(),
            );
        });
        ui.add_space(8.0);
        let mut out: Option<String> = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(!comfy_mut_busy, |ui| {
                    theme::small_icon_button(ui, icons::FLOPPY_DISK, i18n::t("保存参数"), true)
                })
                .inner
                .on_disabled_hover_text(i18n::t("引擎或后台任务执行中，请稍候"))
                .clicked()
            {
                let reserve_trim = self.comfy_edit.reserve.trim();
                let reserve_ok = reserve_trim.is_empty()
                    || reserve_trim
                        .parse::<f64>()
                        .map(|v| v.is_finite() && v >= 0.0)
                        .unwrap_or(false);
                let lru_trim = self.comfy_edit.cache_lru.trim();
                let lru_ok = lru_trim.is_empty() || lru_trim.parse::<u64>().is_ok();
                if !reserve_ok {
                    self.set_msg(i18n::t("预留显存需为非负数字（如 1.5），留空为默认"), true);
                } else if !lru_ok {
                    self.set_msg(i18n::t("LRU 缓存数需为非负整数（如 10），留空为默认"), true);
                } else {
                    let clean_args: String = args
                        .chars()
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect();
                    out = Some(clean_args.trim().to_string());
                }
            }
            if ui
                .add_enabled_ui(!comfy_mut_busy, |ui| {
                    theme::small_icon_button(ui, icons::X, i18n::t("清空"), false)
                })
                .inner
                .on_disabled_hover_text(i18n::t("引擎或后台任务执行中，请稍候"))
                .clicked()
            {
                self.comfy_edit = script::ComfyParams::default();
                out = Some(String::new());
            }
        });
        ui.add(egui::Label::new(egui::RichText::new(i18n::t("保存后需要重新启动该脚本才生效")).weak()).wrap());

        // ---- 工作流：选中一个就生成独立启动项 ----
        ui.add_space(10.0);
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(i18n::t("工作流")).strong());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "选一个工作流生成独立条目：启动它就是启动 ComfyUI，并在浏览器里直接打开这个工作流。",
                    ))
                    .weak()
                    .size(11.0),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            let root = self.config.comfy_path.clone();
            if self.comfy_wf_root != root {
                self.comfy_wf_root = root.clone();
                self.comfy_wf = script::list_comfy_workflows(&root);
                self.comfy_wf_sel = 0;
            }
            ui.horizontal_wrapped(|ui| {
                if theme::small_icon_button(ui, icons::ARROWS_CLOCKWISE, i18n::t("扫描工作流"), false).clicked() {
                    self.comfy_wf = script::list_comfy_workflows(&self.config.comfy_path);
                    self.comfy_wf_sel = 0;
                    if self.comfy_wf.is_empty() {
                        self.set_msg(i18n::t("未扫描到 ComfyUI 工作流文件"), false);
                    } else {
                        self.set_msg(crate::tf!("共扫到 {} 个工作流", self.comfy_wf.len()), false);
                    }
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
                let wf_w = (ui.available_width() - 180.0)
                    .clamp(80.0, 380.0)
                    .min(ui.available_width().max(80.0));
                egui::ComboBox::from_id_salt("comfy_wf_sel")
                    .selected_text(cur)
                    .width(wf_w)
                    .show_ui(ui, |ui| {
                        let n = self.comfy_wf.len();
                        for i in 0..n {
                            let name = self.comfy_wf[i].name.clone();
                            ui.selectable_value(&mut self.comfy_wf_sel, i, name);
                        }
                    });
                let picked = self.comfy_wf.get(self.comfy_wf_sel).cloned();
                let can = picked.is_some() && !comfy_mut_busy;
                if ui
                    .add_enabled_ui(can, |ui| {
                        theme::small_soft_accent_button(ui, icons::PLUS_CIRCLE, i18n::t("生成为启动项"))
                    })
                    .inner
                    .on_disabled_hover_text(if comfy_mut_busy {
                        i18n::t("引擎或后台任务执行中，请稍候")
                    } else {
                        i18n::t("请先扫描并选择一个工作流")
                    })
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
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(crate::tf!("共扫到 {} 个工作流", self.comfy_wf.len()))
                        .weak()
                        .size(11.0),
                );
            }
        });
        out
    }

}
