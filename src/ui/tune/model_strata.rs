//! 模型库 Strata 引擎调参页。

use super::{companion_missing_warn, param_label, render_vram_estimate_row};
use crate::*;

impl App {
    pub(super) fn model_tune_strata(&mut self, ui: &mut egui::Ui, m: &model_store::LlamaModel) {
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
                        .on_hover_text(i18n::t("Strata 0.2.29+ 可选 DFlash2 投机采样器（RTX 20+ 约占 0.8GB）：64k + int8 KV + dflash2"))
                        .clicked()
                    {
                        script::StrataScenePreset::Qwen4DFlash2.apply_to_model_params(&mut self.m_edit);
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
                        render_vram_estimate_row(ui, &self.status.vram, w_b, kv_b, tot_b, ctx_tokens, kv_eff);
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
    }
}
