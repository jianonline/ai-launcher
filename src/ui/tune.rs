//! 调参标签页：ComfyUI / 模型库 / Strata / llama.cpp。

use crate::*;

impl App {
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
                        .desired_width(430.0),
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
                .width(380.0)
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
                        self.edit_port = if m.port.is_empty() {
                            script::model_default_port(m).to_string()
                        } else {
                            m.port.clone()
                        };
                        self.edit_note = m.note.clone();
                        self.m_edit = m.params.clone();
                    }
                    let mut dirty = false;

                    // 上下文
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(i18n::t("上下文")).weak());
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
                    egui::Grid::new("strata_model_adv_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(i18n::t("预测草稿 (--drafting)"));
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

                            ui.label(i18n::t("Inkling 草稿 (--draft)"));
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

                            ui.label(i18n::t("草稿词表 (--draft-vocab)"));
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

                            ui.label(i18n::t("MTP 层 (--mtp)"));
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

                            ui.label(i18n::t("多卡切分 (--split-engine)"));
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

                            ui.label(i18n::t("GPU 设备 (--gpu)"));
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

                            ui.label(i18n::t("KV 卸载 (--set kv-offload)"));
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

                            ui.label(i18n::t("流式 KV 常驻 (kv-resident)"));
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

                            ui.label(i18n::t("空闲自动卸载 (idle-unload)"));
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
                        self.edit_port = if m.port.is_empty() {
                            script::model_default_port(m).to_string()
                        } else {
                            m.port.clone()
                        };
                        self.edit_note = m.note.clone();
                        self.m_edit = m.params.clone();
                    }
                    let mut dirty = false;

                    egui::Grid::new("llama_model_tune_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(i18n::t("FlashAttn fa"));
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

                            ui.label(i18n::t("KV 量化 (-ctk/-ctv)"));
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

                            ui.label(i18n::t("统一共享 KV (--kv-unified)"));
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

                            ui.label(i18n::t("物理批大小 (-ub)"));
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut self.m_edit.ubatch)
                                    .desired_width(110.0)
                                    .hint_text(i18n::t("如 512 / 1024")),
                            );
                            if r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                dirty = true;
                            }
                            ui.end_row();

                            ui.label(i18n::t("MoE CPU 卸载 (--n-cpu-moe)"));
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

                            ui.label(i18n::t("显存自适应 (--fit)"));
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

                            ui.label(i18n::t("自适应余量 / 最小上下文"));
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

                            ui.label(i18n::t("思考开关 (--reasoning)"));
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

                            ui.label(i18n::t("思考格式 (--reasoning-format)"));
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

                            ui.label(i18n::t("思考预算 (--reasoning-budget)"));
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

                            ui.label(i18n::t("思考强度 (--reasoning-effort)"));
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

                            ui.label(i18n::t("Prompt 缓存 (--cache-ram)"));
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

                            ui.label(i18n::t("缓存位移复用 (--cache-reuse)"));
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

                            ui.label(i18n::t("上下文滚动 (--context-shift)"));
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

                            ui.label(i18n::t("多卡切分 (--split-mode)"));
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

                            ui.label(i18n::t("主卡 (--main-gpu)"));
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

                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.checkbox(&mut self.m_edit.jinja, "--jinja").changed() {
                            dirty = true;
                        }
                        if ui.checkbox(&mut self.m_edit.no_mmap, "--no-mmap").changed() {
                            dirty = true;
                        }
                        if ui.checkbox(&mut self.m_edit.mlock, "--mlock").changed() {
                            dirty = true;
                        }
                        if ui.checkbox(&mut self.m_edit.no_warmup, "--no-warmup").changed() {
                            dirty = true;
                        }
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
                            if let Some(entry) = self.model_store.models.iter_mut().find(|x| x.name == m.name) {
                                entry.params = self.m_edit.clone();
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
            self.strata_model_cache = script::strata_model_of(&content);
            self.strata_vision_cache = script::read_meta(&s.path, "@vision").unwrap_or_default();
            let key = script::read_meta(&s.path, "@api_key").unwrap_or_default();
            self.strata_api_key_buf = key.clone();
            self.strata_api_key_saved = key;
            // 导入的 Strata 脚本（run-*.bat）参数在 `--config` 指向的运行配置里
            self.strata_cfg_path = s
                .path
                .parent()
                .and_then(|d| script::strata_run_config_path(&content, d));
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
                ui.label(i18n::t("上下文"));
                egui::ComboBox::from_id_salt("st_ctx")
                    .selected_text(ctx_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut p.context, String::new(), i18n::t("引擎默认"));
                        for v in ["8k", "16k", "32k", "64k", "128k", "256k", "512k"] {
                            ui.selectable_value(&mut p.context, v.to_string(), v);
                        }
                    });
                ui.end_row();

                ui.label(i18n::t("并行槽"));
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

                ui.label(i18n::t("KV 缓存"));
                egui::ComboBox::from_id_salt("st_kv")
                    .selected_text(kv_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut p.kv, String::new(), i18n::t("引擎默认"));
                        for v in ["int8", "q4_0", "k8v4", "fp8", "k8v8", "fp16"] {
                            ui.selectable_value(&mut p.kv, v.to_string(), v);
                        }
                    });
                ui.end_row();

                ui.label(i18n::t("预测草稿"));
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

                ui.label(i18n::t("Inkling 草稿 (--draft)"));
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

                ui.label(i18n::t("草稿词表 (--draft-vocab)"));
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

                ui.label(i18n::t("MTP 层 (--mtp)"));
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

                ui.label(i18n::t("多卡切分 (--split-engine)"));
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

                ui.label(i18n::t("GPU 设备 (--gpu)"));
                ui.add(
                    egui::TextEdit::singleline(&mut p.gpu)
                        .desired_width(120.0)
                        .hint_text(i18n::t("如 0 或 0,1")),
                );
                ui.end_row();

                ui.label(i18n::t("KV 卸载 (--set kv-offload)"));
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

                ui.label(i18n::t("流式 KV 常驻 (kv-resident)"));
                ui.add(
                    egui::TextEdit::singleline(&mut p.kv_resident)
                        .desired_width(120.0)
                        .hint_text(i18n::t("如 32768")),
                );
                ui.end_row();

                ui.label(i18n::t("空闲自动卸载 (idle-unload)"));
                ui.add(
                    egui::TextEdit::singleline(&mut p.idle_unload)
                        .desired_width(120.0)
                        .hint_text(i18n::t("分钟，如 60")),
                );
                ui.end_row();

                ui.label(i18n::t("专家剪枝加速"));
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
        let mut strata_pending_msg: Option<(String, bool)> = None;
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
            ui.label(
                egui::RichText::new(i18n::t("上下文 8K→512K；并行最高 64（Inkling-2-Mini）；清空选项恢复引擎默认"))
                    .weak()
                    .size(12.0),
            );
        });
        if strata_reset {
            self.strata_params_num = None;
        }
        if let Some((msg, err)) = strata_pending_msg {
            self.set_msg(msg, err);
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

                ui.label(i18n::t("视觉"));
                if self.strata_cfg_path.is_some() {
                    // 导入脚本的看图开关是运行配置里的图像设置，不是 launch 的 --vision
                    ui.label(
                        egui::RichText::new(i18n::t("导入脚本的看图开关在 Strata 运行配置里，本页不改"))
                            .weak(),
                    );
                } else {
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
                }
                ui.end_row();

                ui.label(i18n::t("API Key"));
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.strata_api_key_buf)
                            .desired_width(280.0)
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
            theme::section(ui, i18n::t("调参输出"));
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
            let parsed = TuneParams::from_content(&content);
            self.tune_origin = Some(parsed.clone());
            self.tune_params = Some(parsed);
        }
        let params = self.tune_params.get_or_insert_with(TuneParams::default);
        let origin = self.tune_origin.clone().unwrap_or_default();

        ui.label(egui::RichText::new(i18n::t("只填想改的项，留空 = 用脚本原值；改动会标黄，脚本里没有的项会自动追加")).weak());
        ui.add_space(6.0);

        // 布局：每行 [标签 | 输入框 | 原值提示]
        let none_lbl = i18n::t("无");
        egui::Grid::new("tune_grid")
            .num_columns(3)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let fields: Vec<(&str, &mut String, &str, bool)> = vec![
                    (i18n::t("上下文 ctx"), &mut params.ctx, &origin.ctx, true),
                    (i18n::t("KV 缓存 kv"), &mut params.kv, &origin.kv, false),
                    (i18n::t("GPU 层数 ngl"), &mut params.ngl, &origin.ngl, false),
                    (i18n::t("线程 threads"), &mut params.threads, &origin.threads, false),
                    (i18n::t("批大小 batch"), &mut params.batch, &origin.batch, false),
                    (i18n::t("物理批大小 (-ub)"), &mut params.ubatch, &origin.ubatch, false),
                    (i18n::t("并行槽 parallel"), &mut params.parallel, &origin.parallel, false),
                    (i18n::t("MoE CPU 卸载 (--n-cpu-moe)"), &mut params.n_cpu_moe, &origin.n_cpu_moe, false),
                    (i18n::t("自适应余量 (--fit-target)"), &mut params.fit_target, &origin.fit_target, false),
                    (i18n::t("自适应最小 ctx (--fit-ctx)"), &mut params.fit_ctx, &origin.fit_ctx, false),
                    (i18n::t("Prompt 缓存 (--cache-ram)"), &mut params.cache_ram, &origin.cache_ram, false),
                    (i18n::t("缓存位移复用 (--cache-reuse)"), &mut params.cache_reuse, &origin.cache_reuse, false),
                    (i18n::t("思考预算 (--reasoning-budget)"), &mut params.reasoning_budget, &origin.reasoning_budget, false),
                    (i18n::t("多卡切分 (--split-mode)"), &mut params.split_mode, &origin.split_mode, false),
                    (i18n::t("主卡 (--main-gpu)"), &mut params.main_gpu, &origin.main_gpu, false),
                    ("API Key (--api-key)", &mut params.api_key, &origin.api_key, false),
                ];

                let normal_text = ui.visuals().text_color();
                for (label, val, origin_val, _is_num) in fields {
                    ui.label(label);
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
                ui.label(i18n::t("FlashAttn fa"));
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
                ui.label(i18n::t("统一共享 KV (--kv-unified)"));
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
                ui.label(i18n::t("上下文滚动 (--context-shift)"));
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
                ui.label(i18n::t("显存自适应 (--fit)"));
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
                ui.label(i18n::t("思考 think"));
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
                ui.label(i18n::t("思考格式 (--reasoning-format)"));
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
                ui.label(i18n::t("思考强度 (--reasoning-effort)"));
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

                // vision 开关
                ui.label(i18n::t("视觉 vision"));
                let mut vision_on = params.vision == "on";
                let vision_changed = !params.vision.is_empty() && params.vision != origin.vision;
                let resp = ui.checkbox(&mut vision_on, if vision_changed { i18n::t("开（已改）") } else { i18n::t("开") });
                if resp.changed() {
                    params.vision = if vision_on { "on".to_string() } else { "off".to_string() };
                }
                ui.label(egui::RichText::new(crate::tf!("原值: {}", if origin.vision.is_empty() { none_lbl } else { &origin.vision })).weak());
                ui.end_row();
            });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut params.jinja, "--jinja");
            ui.checkbox(&mut params.no_mmap, "--no-mmap");
            ui.checkbox(&mut params.mlock, "--mlock");
            ui.checkbox(&mut params.no_warmup, "--no-warmup");
        });

        ui.add_space(10.0);
        let mut tune_pending_msg: Option<(String, bool)> = None;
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
        if tune_reset {
            self.tune_num = None;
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
