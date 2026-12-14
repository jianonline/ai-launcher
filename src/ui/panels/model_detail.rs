//! 模型库详情面板：头部徽章、显存适配、运行时指标、启停按钮与日志/用量页。

use super::model_form::ModelFormCtx;
use crate::*;

fn parse_tps_str(raw: &str) -> Option<f64> {
    raw.split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|x| x.is_finite() && *x > 0.0)
}

fn estimate_model_runtime_vram(
    ctx: &egui::Context,
    m: &LlamaModel,
    eff_sz: u64,
    is_strata: bool,
) -> Option<(u64, u64, u64, u64)> {
    if eff_sz == 0 {
        return None;
    }
    let meta = if script::is_strata_file(&m.path) {
        None
    } else {
        gguf_meta_cached(ctx, &m.path)
    };
    let vis_gpu = !m.params.vision.trim().eq_ignore_ascii_case("off")
        && !m.params.vision.trim().eq_ignore_ascii_case("cpu");
    let mmproj_sz = if vis_gpu {
        file_size_cached(&m.mmproj)
    } else {
        0
    };
    let mtp_sz = if !is_strata && m.params.spec_type.trim().eq_ignore_ascii_case("draft-mtp") {
        520 * 1024 * 1024
    } else {
        0
    };
    let (mut gpu_w, _ram) = estimate_gpu_weight_bytes(m, &m.params, eff_sz, file_size_cached);
    let cpu_only = !is_strata && m.params.ngl.trim() == "0";
    if let Some(meta) = meta {
        if !is_strata {
            gpu_w = apply_ngl_gpu_weight(gpu_w, &m.params.ngl, meta.block_count);
            gpu_w = apply_moe_cpu_offload_weight(gpu_w, &m.params.n_cpu_moe, meta.block_count);
        }
        let kv_per_tok = meta.kv_bytes_per_token();
        if kv_per_tok > 0 {
            let default_ctx = if meta.context_length > 0 {
                meta.context_length
            } else if is_strata {
                65536
            } else {
                8192
            };
            let ctx_tokens = script::ctx_label_tokens(&m.params.ctx)
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&v| v > 0)
                .unwrap_or(default_ctx);
            let parallel = m.params.parallel.trim().parse::<u64>().unwrap_or(1).max(1);
            let kv_unified = !is_strata && m.params.kv_unified.trim().eq_ignore_ascii_case("on");
            let kv_tag = if is_strata && m.params.kv.trim().is_empty() {
                "int8"
            } else {
                m.params.kv.trim()
            };
            let kv_tokens = effective_kv_vram_tokens(is_strata, ctx_tokens, &m.params.kv_resident);
            let comp_sz = if cpu_only {
                mmproj_sz
            } else {
                mmproj_sz.saturating_add(mtp_sz)
            };
            let (w_b, kv_b, tot_b) = script::estimate_vram_usage(
                gpu_w.saturating_add(comp_sz),
                if cpu_only { 0 } else { kv_per_tok },
                kv_tokens,
                kv_tag,
                parallel,
                kv_unified,
            );
            return Some((w_b, kv_b, tot_b, ctx_tokens));
        }
    }
    None
}

impl App {
    pub(super) fn draw_model_panel(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        th: theme::Theme,
        mut m: LlamaModel,
    ) {
        // 选中模型库模型：和脚本一样有状态卡 / 指标 / 调参
        let (model_file_exists, live_sz) =
            model_file_status_cached(ui.ctx(), &m.path).unwrap_or((true, m.file_size));
        let eff_sz = if live_sz > 0 { live_sz } else { m.file_size };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&m.name).size(20.0).strong());
            let star_lbl = if m.pinned { "★" } else { "☆" };
            let star_color = if m.pinned { theme::WARN } else { th.text_weak };
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(star_lbl).color(star_color).size(16.0),
                    )
                    .frame(false),
                )
                .on_hover_text(if m.pinned {
                    i18n::t("取消收藏置顶")
                } else {
                    i18n::t("星标收藏置顶")
                })
                .clicked()
            {
                if let Some(idx) = self.model_store.models.iter().position(|x| x.name == m.name) {
                    let prev_pinned = self.model_store.models[idx].pinned;
                    let now_pinned = !prev_pinned;
                    self.model_store.models[idx].pinned = now_pinned;
                    if self.save_models() {
                        m.pinned = now_pinned;
                        let msg = if now_pinned {
                            crate::tf!("已收藏置顶 {}", m.name)
                        } else {
                            crate::tf!("已取消收藏 {}", m.name)
                        };
                        self.set_msg(msg, false);
                    } else {
                        self.model_store.models[idx].pinned = prev_pinned;
                    }
                }
            }
            if eff_sz > 0 {
                let (hdr_gpu_w, hdr_ram) =
                    estimate_gpu_weight_bytes(&m, &m.params, eff_sz, file_size_cached);
                let size_chip = theme::chip(ui, &fmt_bytes(eff_sz), th.text_weak);
                if hdr_ram > 0 {
                    size_chip.on_hover_text(crate::tf!(
                        "磁盘总计 {}（显存权重约 {} + 内存态 N-gram/PLE 表 {}）",
                        fmt_bytes(eff_sz),
                        fmt_bytes(hdr_gpu_w),
                        fmt_bytes(hdr_ram)
                    ));
                }
                if let Some(total_gb) = crate::ui::library::parse_total_vram_gb(&self.status.vram) {
                    if let Some((fit, est_gb)) = crate::ui::library::estimate_model_fit(
                        hdr_gpu_w,
                        total_gb,
                        cfg!(target_os = "macos"),
                    ) {
                        theme::chip(ui, fit.label(), fit.color()).on_hover_text(
                            crate::tf!(
                                "预计显存占用约 {} GB / 本机 {} GB",
                                format!("{:.1}", est_gb),
                                format!("{:.1}", total_gb)
                            ),
                        );
                    }
                }
            }
        });
        let (mrunning, mloading, mport) = self.model_state(&m);
        let mactive = mrunning || mloading;
        let is_strata = script::resolve_engine(&m) == "strata";
        let strata_series = if is_strata {
            script::identify_strata_model(&m)
        } else {
            None
        };
        if let Some(ref si) = strata_series {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(crate::tf!(
                        "strata · {} ({}) · 端口 {}",
                        si.series,
                        si.component,
                        mport
                    ))
                    .weak(),
                );
                if let Ok(guard) = self.strata_engines.lock() {
                    if let Some(engines) = guard.as_ref() {
                        let matched = engines.iter().find(|e| {
                            (!si.shape.is_empty() && e.shape == si.shape)
                                || (!si.component.is_empty()
                                    && e.component_id.eq_ignore_ascii_case(&si.component))
                        });
                        if let Some(eng) = matched {
                            theme::chip(
                                ui,
                                &format!("✓ {} {}", si.component, eng.version),
                                egui::Color32::from_rgb(80, 200, 120),
                            );
                        } else if si.component.eq_ignore_ascii_case("strata-q4-lite") {
                            if let Some(main_eng) = engines.iter().find(|e| {
                                e.shape.is_empty()
                                    || e.component_id.eq_ignore_ascii_case("strata-engine")
                            }) {
                                theme::chip(
                                    ui,
                                    &crate::tf!("✓ 主引擎回落 strata-engine {}", main_eng.version),
                                    egui::Color32::from_rgb(80, 200, 120),
                                );
                            } else if !si.shape.is_empty() {
                                theme::chip(
                                    ui,
                                    &crate::tf!("⚠ 缺少 {}", si.component),
                                    theme::WARN,
                                );
                            }
                        } else if !si.shape.is_empty() {
                            theme::chip(
                                ui,
                                &crate::tf!("⚠ 缺少 {}", si.component),
                                theme::WARN,
                            );
                        }
                    }
                }
                if si.component.eq_ignore_ascii_case("strata-q4-lite")
                    && m.params.qwen4_route.trim().eq_ignore_ascii_case("main")
                {
                    theme::chip(
                        ui,
                        i18n::t("主引擎路由"),
                        egui::Color32::from_rgb(120, 170, 255),
                    );
                }
            });
        } else {
            let eng_label = if is_strata { "strata" } else { "llama" };
            ui.label(egui::RichText::new(crate::tf!("{} · 端口 {}", eng_label, mport)).weak());
        }
        let linked_script_info: Option<(std::path::PathBuf, String, String, bool, bool, String)> = self
            .find_linked_script_for_model(ctx, &m)
            .map(|ls| {
                let lno = format!("{}{}", script::no_prefix(ls.kind), ls.num);
                (
                    ls.path.clone(),
                    lno,
                    ls.name.clone(),
                    ls.running,
                    ls.loading,
                    ls.port.clone(),
                )
            });
        if let Some((ref lpath, ref lno, ref lname, ls_r, ls_l, ref lport)) = linked_script_info {
            let mut jump_to_script = false;
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                theme::chip(
                    ui,
                    &crate::tf!("关联脚本：{} · {}", lno, lname),
                    egui::Color32::from_rgb(120, 170, 255),
                );
                if ui.small_button(i18n::t("跳转脚本")).clicked() {
                    jump_to_script = true;
                }
                if !mactive && (ls_r || ls_l) {
                    ui.colored_label(
                        theme::WARN,
                        crate::tf!("同模型正通过脚本 {} 运行中（:{}）", lno, lport),
                    );
                }
            });
            if jump_to_script {
                self.selected = Some(SelectedItem::Script(lpath.clone()));
                self.edit_key = None;
                self.tab = Tab::Detail;
                self.refresh_selected_log();
                return;
            }
        }
        ui.add_space(8.0);

        // 状态卡片（和脚本详情一致，窄窗自动换行防裁切）
        ui.horizontal_wrapped(|ui| {
            let (state, sc) = if mrunning {
                (i18n::t("运行中"), egui::Color32::from_rgb(70, 200, 120))
            } else if mloading {
                (i18n::t("加载中…"), egui::Color32::from_rgb(230, 180, 60))
            } else {
                (i18n::t("已停止"), egui::Color32::from_rgb(150, 150, 150))
            };
            status_card(ui, i18n::t("状态"), state, sc);
            status_card(ui, i18n::t("端口"), &format!(":{}", mport), egui::Color32::WHITE);
            let mem_label = if cfg!(target_os = "macos") {
                i18n::t("统一内存")
            } else {
                i18n::t("显存")
            };
            status_card(ui, mem_label, &self.status.vram, egui::Color32::WHITE);
            status_card(ui, i18n::t("温度"), &self.status.temp, egui::Color32::WHITE);
            status_card(ui, "GPU", &self.status.util, egui::Color32::WHITE);
        });

        // 运行时指标：Strata 走 HTTP /v1/telemetry，llama.cpp 走日志 + /metrics + /props
        let mut live_speed: Option<(f64, f64)> = None;
        if is_strata {
            let mkey = format!("m:{}", m.name);
            if mrunning && !self.strata_stream.is_connected_for(&mkey) {
                self.spawn_strata_model_probe(ui.ctx(), &m, &mport);
            }
            let snap = self
                .strata_cache
                .lock()
                .ok()
                .and_then(|g| match g.as_ref() {
                    Some((k, v)) if k == &mkey => Some(v.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            let dash = "-/-".to_string();
            let pv = snap
                .prefill_tok_s
                .map(|v| format!("{:.1} t/s", v))
                .unwrap_or_else(|| dash.clone());
            let ev = snap
                .answer_tok_s
                .map(|v| format!("{:.1} t/s", v))
                .unwrap_or_else(|| dash.clone());
            if let Some(tg) = snap.answer_tok_s.filter(|x| x.is_finite() && *x > 0.0) {
                live_speed = Some((snap.prefill_tok_s.filter(|x| x.is_finite() && *x > 0.0).unwrap_or(0.0), tg));
            }
            let ctx_s = snap
                .context
                .map(|c| c.to_string())
                .unwrap_or_else(|| dash.clone());
            let max_held = snap
                .max_slot_held_tokens
                .or(snap.held_tokens)
                .or_else(|| snap.slot_rows.iter().filter_map(|r| r.held_tokens).max());
            let occ = match (max_held, snap.context) {
                (Some(h), Some(c)) if c > 0 => format!("{:.0}%", (h as f64 / c as f64) * 100.0),
                _ => dash.clone(),
            };
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                status_card(ui, i18n::t("预填速度"), &pv, egui::Color32::from_rgb(80, 200, 120));
                status_card(ui, i18n::t("解码速度"), &ev, egui::Color32::from_rgb(80, 200, 120));
                status_card(ui, i18n::t("上下文占用"), &occ, egui::Color32::from_rgb(120, 170, 255));
                status_card(ui, i18n::t("上下文"), &ctx_s, egui::Color32::from_rgb(200, 160, 255));
            });
            if mactive {
                ui.add_space(6.0);
                let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
                if ui
                    .add_enabled(!bg_busy, egui::Button::new(i18n::t("复制 API Token")))
                    .clicked()
                {
                    let global = script::global_strata_api_key();
                    let g_trim = global.trim();
                    let m_trim = m.params.api_key.trim();
                    if !g_trim.is_empty() && script::valid_api_key(g_trim) {
                        let k = g_trim.to_string();
                        ui.ctx().copy_text(k.clone());
                        self.set_msg(crate::tf!("已复制 API Token：{}", k), false);
                    } else if m.params.no_api_key {
                        self.set_msg(i18n::t("当前模型以 --no-api-key 启动，无需 API Token"), false);
                    } else if !m_trim.is_empty() && script::valid_api_key(m_trim) {
                        let k = m_trim.to_string();
                        ui.ctx().copy_text(k.clone());
                        self.set_msg(crate::tf!("已复制 API Token：{}", k), false);
                    } else if let Some(pk) =
                        script::port_api_key_for(&mport).filter(|s| !s.trim().is_empty())
                    {
                        let k = pk.trim().to_string();
                        ui.ctx().copy_text(k.clone());
                        self.set_msg(crate::tf!("已复制 API Token：{}", k), false);
                    } else {
                        let preset = script::strata_model_preset(&m);
                        if self.spawn_bg_ui(ui.ctx(), move || {
                            match script::strata_api_key_for_preset(&preset) {
                                Some(k) => BgUiResult::CopyText {
                                    msg: crate::tf!("已复制 API Token：{}", k),
                                    text: k,
                                },
                                None if mrunning => BgUiResult::Toast {
                                    msg: i18n::t("当前 Strata 配置未启用 API Key（免鉴权）")
                                        .to_string(),
                                    err: false,
                                },
                                None => BgUiResult::Toast {
                                    msg: i18n::t("取不到 API Token：请先启动一次该 Strata 模型再复制")
                                        .to_string(),
                                    err: true,
                                },
                            }
                        }) {
                            self.set_msg(i18n::t("正在读取 API Token…"), false);
                        }
                    }
                }
            }
        } else {
            let stats = self.llama_runtime_stats(ui.ctx(), &mport, mrunning);
            let dash = "-/-".to_string();
            let pv = if stats.prompt_speed.is_empty() { &dash } else { &stats.prompt_speed };
            let ev = if stats.eval_speed.is_empty() { &dash } else { &stats.eval_speed };
            if let Some(tg) = parse_tps_str(&stats.eval_speed) {
                live_speed = Some((parse_tps_str(&stats.prompt_speed).unwrap_or(0.0), tg));
            }
            let da = if stats.draft_accept.is_empty() { &dash } else { &stats.draft_accept };
            let kv = if stats.kv_ctx.is_empty() { &dash } else { &stats.kv_ctx };
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                status_card(ui, i18n::t("预填速度"), pv, egui::Color32::from_rgb(80, 200, 120));
                status_card(ui, i18n::t("解码速度"), ev, egui::Color32::from_rgb(80, 200, 120));
                status_card(ui, i18n::t("草稿接受率"), da, egui::Color32::from_rgb(120, 170, 255));
                status_card(ui, i18n::t("KV 缓存"), kv, egui::Color32::from_rgb(200, 160, 255));
            });
        }

        if model_file_exists {
            if let Some(st) = model_shard_status_cached(ui.ctx(), &m.path) {
                if !st.missing.is_empty() {
                    ui.add_space(4.0);
                    if st.missing.len() == 1 && model_has_external_shard(&m) {
                        ui.horizontal_wrapped(|ui| {
                            theme::chip(
                                ui,
                                i18n::t("--shard 已挂载 ✓"),
                                egui::Color32::from_rgb(70, 200, 120),
                            )
                            .on_hover_text(&m.params.shard);
                            ui.label(
                                egui::RichText::new(i18n::t(
                                    "已用 --shard 替代缺失分片，无需手动硬链接 00002",
                                ))
                                .weak()
                                .size(11.5),
                            );
                        });
                    } else {
                        ui.colored_label(
                            theme::ERR,
                            crate::tf!(
                                "⚠ 分片模型不完整（{}/{}），缺少分片：{}",
                                st.present,
                                st.total,
                                format_missing_shards(&st.missing)
                            ),
                        );
                    }
                }
            }
        }
        if model_file_exists && !script::is_strata_file(&m.path) {
            if let Some(meta) = gguf_meta_cached(ui.ctx(), &m.path) {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("GGUF 规格")).weak().size(11.5));
                    if !meta.arch.is_empty() {
                        theme::chip(ui, &meta.arch, th.text_weak);
                    }
                    if !meta.size_label.is_empty() {
                        theme::chip(ui, &meta.size_label, egui::Color32::from_rgb(120, 170, 255));
                    }
                    if let Some(qname) = meta.quant_name() {
                        theme::chip(ui, qname, egui::Color32::from_rgb(200, 160, 255));
                    }
                    if meta.block_count > 0 {
                        theme::chip(ui, &crate::tf!("{} 层", meta.block_count), th.text_weak);
                    }
                    if meta.embedding_length > 0 {
                        let r = theme::chip(ui, &format!("dim {}", meta.embedding_length), th.text_weak);
                        if meta.feed_forward_length > 0 {
                            r.on_hover_text(crate::tf!(
                                "隐藏层维度 {} · FFN 维度 {}",
                                meta.embedding_length,
                                meta.feed_forward_length
                            ));
                        }
                    }
                    if meta.context_length > 0 {
                        let ctx_lbl = if meta.context_length >= 1024 && meta.context_length % 1024 == 0 {
                            format!("{}K", meta.context_length / 1024)
                        } else {
                            meta.context_length.to_string()
                        };
                        theme::chip(ui, &crate::tf!("原生 ctx {}", ctx_lbl), th.text_weak);
                    }
                    if meta.head_count > 0 {
                        let r = theme::chip(
                            ui,
                            &format!("Q {} / KV {}", meta.head_count, meta.head_count_kv),
                            th.text_weak,
                        );
                        if meta.key_length > 0 || meta.value_length > 0 {
                            r.on_hover_text(format!(
                                "head_dim K={} / V={}",
                                meta.key_length,
                                meta.value_length
                            ));
                        }
                    }
                    let kv_per_k = meta.kv_bytes_per_token().saturating_mul(1024);
                    if kv_per_k > 0 {
                        let kv_str = fmt_bytes(kv_per_k);
                        theme::chip(ui, &crate::tf!("KV/1K ≈ {}", kv_str), th.text_weak).on_hover_text(
                            crate::tf!(
                                "F16 KV 缓存理论开销：每 1024 token 约 {}（量化 KV 如 Q8_0/Q4_0 可减半或更低）",
                                kv_str
                            ),
                        );
                    }
                    if meta.vocab_size > 0 {
                        let v_lbl = if meta.vocab_size >= 1000 {
                            format!("{}K", (meta.vocab_size + 500) / 1000)
                        } else {
                            meta.vocab_size.to_string()
                        };
                        theme::chip(ui, &crate::tf!("词表 {}", v_lbl), th.text_weak)
                            .on_hover_text(crate::tf!("词表大小：{} tokens", fmt_num(meta.vocab_size)));
                    }
                    if meta.rope_freq_base > 0.0 {
                        let rope_lbl = if meta.rope_freq_base >= 1_000_000.0 {
                            let m_val = meta.rope_freq_base / 1_000_000.0;
                            if (m_val - m_val.round()).abs() < 0.01 {
                                format!("RoPE {}M", m_val.round() as u64)
                            } else {
                                format!("RoPE {:.1}M", m_val)
                            }
                        } else if meta.rope_freq_base >= 1_000.0 {
                            let k_val = meta.rope_freq_base / 1_000.0;
                            if (k_val - k_val.round()).abs() < 0.01 {
                                format!("RoPE {}K", k_val.round() as u64)
                            } else {
                                format!("RoPE {:.1}K", k_val)
                            }
                        } else {
                            format!("RoPE {:.0}", meta.rope_freq_base)
                        };
                        theme::chip(ui, &rope_lbl, th.text_weak);
                    }
                    if meta.full_attention_interval > 1 {
                        theme::chip(
                            ui,
                            &crate::tf!("混合注意力 1/{}", meta.full_attention_interval),
                            th.text_weak,
                        );
                    }
                    if meta.sliding_window > 0 {
                        let sw_lbl = if meta.sliding_window >= 1024 && meta.sliding_window % 1024 == 0 {
                            format!("{}K", meta.sliding_window / 1024)
                        } else {
                            meta.sliding_window.to_string()
                        };
                        theme::chip(ui, &crate::tf!("滑窗 {}", sw_lbl), th.text_weak);
                    }
                    if meta.expert_count > 0 {
                        let moe_lbl = if meta.expert_used_count > 0 {
                            crate::tf!("MoE {}/{} 专家", meta.expert_used_count, meta.expert_count)
                        } else {
                            crate::tf!("MoE {} 专家", meta.expert_count)
                        };
                        theme::chip(ui, &moe_lbl, th.text_weak);
                    }
                    if meta.tensor_count > 0 {
                        theme::chip(ui, &crate::tf!("{} 张量", meta.tensor_count), th.text_weak);
                    }
                    let tpl_lbl = if meta.has_chat_template {
                        i18n::t("内置聊天模板 ✓")
                    } else {
                        i18n::t("无内置模板")
                    };
                    let tpl_color = if meta.has_chat_template {
                        egui::Color32::from_rgb(80, 200, 120)
                    } else {
                        th.text_weak
                    };
                    theme::chip(ui, tpl_lbl, tpl_color);
                });
                let mut sub_parts: Vec<&str> = Vec::new();
                if !meta.name.trim().is_empty() {
                    sub_parts.push(meta.name.trim());
                }
                if !meta.organization.trim().is_empty() {
                    sub_parts.push(meta.organization.trim());
                }
                if !meta.license.trim().is_empty() {
                    sub_parts.push(meta.license.trim());
                }
                if !sub_parts.is_empty() {
                    ui.label(
                        egui::RichText::new(sub_parts.join(" · "))
                            .weak()
                            .size(11.0),
                    );
                }
                if !meta.chat_template.is_empty() {
                    egui::CollapsingHeader::new(i18n::t("查看聊天模板"))
                        .id_salt(format!("chat_tpl_{}", m.name))
                        .default_open(false)
                        .show(ui, |ui| {
                            if ui.small_button(i18n::t("复制模板")).clicked() {
                                ui.ctx().copy_text(meta.chat_template.clone());
                                self.set_msg(i18n::t("已复制聊天模板"), false);
                            }
                            egui::ScrollArea::vertical()
                                .id_salt(format!("chat_tpl_scroll_{}", m.name))
                                .max_height(140.0)
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(&meta.chat_template)
                                            .monospace()
                                            .size(11.0),
                                    );
                                });
                        });
                }
            }
        }

        ui.add_space(10.0);

        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
        let action_busy = self.engine_action_busy();
        let tune_busy = self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        let can_start = model_file_exists && (is_strata || !llama_dir.is_empty());
        ui.horizontal_wrapped(|ui| {
            if can_start
                && !mactive
                && ui
                    .add_enabled(!action_busy && !tune_busy, egui::Button::new(i18n::t("▶ 启动")).min_size(egui::vec2(110.0, 40.0)))
                    .clicked()
            {
                self.spawn_model_start(ctx, llama_dir.clone(), m.clone());
            }
            if mactive
                && ui
                    .add_enabled(!action_busy, egui::Button::new(i18n::t("停止")).min_size(egui::vec2(110.0, 40.0)))
                    .clicked()
            {
                self.spawn_model_stop(ctx, m.clone());
            }
            if ui
                .add_enabled(mrunning, egui::Button::new(i18n::t("打开网页")).min_size(egui::vec2(110.0, 40.0)))
                .clicked()
            {
                open_in_browser(&format!("http://127.0.0.1:{}/", mport));
            }
            if model_file_exists
                && !llama_dir.is_empty()
                && !is_strata
                && ui
                    .add_enabled(!mactive && !tune_busy && !action_busy, egui::Button::new(i18n::t("自动调优")).min_size(egui::vec2(110.0, 40.0)))
                    .clicked()
                && self.spawn_auto_tune(
                    ui.ctx(),
                    llama_dir.clone(),
                    m.path.clone(),
                    m.name.clone(),
                ) {
                    self.set_msg(crate::tf!("正在对 {} 调优（约 1~3 分钟）…", m.name), false);
                }
            if action_busy || tune_busy {
                ui.spinner();
            }
        });

        if mrunning && self.telemetry_history.len() >= 2 {
            ui.add_space(6.0);
            self.telemetry_history.draw_card(ui, th);
        }

        if !model_file_exists && !mactive {
            let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
            ui.add_space(6.0);
            egui::Frame::none()
                .fill(if th.dark {
                    egui::Color32::from_rgb(58, 24, 24)
                } else {
                    egui::Color32::from_rgb(254, 226, 226)
                })
                .stroke(egui::Stroke::new(1.0_f32, theme::ERR))
                .rounding(8.0)
                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(i18n::t(
                                "⚠ 模型文件不存在（可能已被移动、删除或外接盘未挂载）",
                            ))
                            .size(12.0)
                            .color(theme::ERR),
                        );
                        if ui
                            .add_enabled(
                                !picking,
                                egui::Button::new(i18n::t("重新定位文件")).small(),
                            )
                            .clicked()
                        {
                            let model_name = m.name.clone();
                            self.spawn_picker(ui.ctx(), move || {
                                BgUiResult::PickedModelRelocate {
                                    model_name,
                                    path: pick_gguf_file(),
                                }
                            });
                        }
                    });
                });
        }

        if !mactive {
            self.external_port_banner(ui, &mport);
        }

        // 启动前显存超限与空 -ngl 预警（避免无声掉回纯 CPU 跑 10 t/s）
        if model_file_exists && !mactive {
            let total_gb = crate::ui::library::parse_total_vram_gb(&self.status.vram);
            let empty_ngl = !is_strata
                && total_gb.is_some()
                && (m.params.ngl.trim().is_empty() || m.params.ngl.trim() == "0");
            let vram_est = estimate_model_runtime_vram(ui.ctx(), &m, eff_sz, is_strata);
            let vram_over = match (total_gb, vram_est) {
                (Some(tot_gb), Some((_, _, tot_b, ctx_toks))) if tot_gb > 0.0 => {
                    let est_gb = tot_b as f64 / (1024.0 * 1024.0 * 1024.0);
                    let mitigated = if is_strata {
                        crate::ui::library::strata_vram_already_mitigated(&m)
                    } else {
                        m.params.fit.trim().eq_ignore_ascii_case("on")
                    };
                    if !mitigated && est_gb > tot_gb * 0.95 {
                        Some((est_gb, tot_gb, ctx_toks))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if empty_ngl || vram_over.is_some() {
                let mut set_ngl_99 = false;
                let mut enable_fit = false;
                let mut set_vis_cpu = false;
                let mut set_kv_q4 = false;
                let mut set_ctx_64k = false;
                ui.add_space(6.0);
                egui::Frame::none()
                    .fill(if th.dark {
                        egui::Color32::from_rgb(56, 42, 18)
                    } else {
                        egui::Color32::from_rgb(254, 243, 199)
                    })
                    .stroke(egui::Stroke::new(1.0_f32, theme::WARN))
                    .rounding(8.0)
                    .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                    .show(ui, |ui| {
                        if empty_ngl {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(i18n::t(
                                        "⚠ 当前 llama.cpp 未设置 -ngl（GPU 层数），启动时可能退回纯 CPU 导致速度骤降",
                                    ))
                                    .size(12.0)
                                    .color(theme::WARN),
                                );
                                if ui.small_button(i18n::t("一键设为 -ngl 99")).clicked() {
                                    set_ngl_99 = true;
                                }
                            });
                        }
                        if let Some((est_gb, tot_gb, ctx_toks)) = vram_over {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(crate::tf!(
                                        "⚠ 预计显存占用 {} GB 超出本机 {} GB，可能 OOM 或部分回退 CPU",
                                        format!("{:.1}", est_gb),
                                        format!("{:.1}", tot_gb)
                                    ))
                                    .size(12.0)
                                    .color(theme::WARN),
                                );
                                if !is_strata
                                    && !m.params.fit.trim().eq_ignore_ascii_case("on")
                                    && ui.small_button(i18n::t("开启 --fit")).clicked()
                                {
                                    enable_fit = true;
                                }
                                if !m.mmproj.trim().is_empty()
                                    && !m.params.vision.trim().eq_ignore_ascii_case("cpu")
                                    && !m.params.vision.trim().eq_ignore_ascii_case("off")
                                    && ui.small_button(i18n::t("视觉切 CPU")).clicked()
                                {
                                    set_vis_cpu = true;
                                }
                                if !m.params.kv.trim().eq_ignore_ascii_case("q4_0")
                                    && ui.small_button(i18n::t("KV 改 q4_0")).clicked()
                                {
                                    set_kv_q4 = true;
                                }
                                if ctx_toks > 65536
                                    && ui.small_button(i18n::t("上下文降 64K")).clicked()
                                {
                                    set_ctx_64k = true;
                                }
                            });
                        }
                    });
                if set_ngl_99 || enable_fit || set_vis_cpu || set_kv_q4 || set_ctx_64k {
                    if let Some(idx) = self
                        .model_store
                        .models
                        .iter()
                        .position(|x| x.name == m.name)
                    {
                        let prev = self.model_store.models[idx].clone();
                        let entry = &mut self.model_store.models[idx];
                        if set_ngl_99 {
                            entry.params.ngl = "99".to_string();
                        }
                        if enable_fit {
                            entry.params.fit = "on".to_string();
                        }
                        if set_vis_cpu {
                            entry.params.vision = "cpu".to_string();
                        }
                        if set_kv_q4 {
                            entry.params.kv = "q4_0".to_string();
                            let is_qwen4 = strata_series.as_ref().is_some_and(|si| {
                                si.component.eq_ignore_ascii_case("strata-q4-lite")
                            });
                            if is_strata && !is_qwen4 && entry.params.kv_offload.trim().is_empty() {
                                entry.params.kv_offload = "auto".to_string();
                            } else if !is_strata
                                && (entry.params.fa.trim().is_empty()
                                    || entry.params.fa.trim().eq_ignore_ascii_case("off"))
                            {
                                entry.params.fa = "on".to_string();
                            }
                        }
                        if set_ctx_64k {
                            entry.params.ctx = if is_strata {
                                "64k".to_string()
                            } else {
                                "65536".to_string()
                            };
                        }
                        if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
                            entry.sync_active_profile();
                        }
                        if self.save_models() {
                            m = self.model_store.models[idx].clone();
                            self.m_edit = m.params.clone();
                            self.edit_key = None;
                            self.sync_router();
                            self.set_msg(crate::tf!("已优化 {} 的显存配置", m.name), false);
                        } else {
                            self.model_store.models[idx] = prev;
                        }
                    }
                }
            }
        }

        // 同模型 llama.cpp vs Strata 双引擎实测对比卡
        let llama_bench = m.llama_profile.as_ref().and_then(|p| p.bench.as_ref()).cloned();
        let strata_bench = m.strata_profile.as_ref().and_then(|p| p.bench.as_ref()).cloned();
        let ab_busy = self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst);
        let ab_status_txt = if ab_busy {
            self.ab_bench_status
                .lock()
                .ok()
                .map(|g| g.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let chat_busy = self
            .quick_chat_busy
            .load(std::sync::atomic::Ordering::SeqCst);
        if !script::is_strata_file(&m.path)
            && (mrunning || ab_busy || llama_bench.is_some() || strata_bench.is_some() || (model_file_exists && !llama_dir.is_empty()))
        {
            let mut run_std_bench = false;
            let mut run_auto_ab = false;
            let mut save_live_bench = false;
            ui.add_space(6.0);
            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("双引擎实测对比")).strong().size(12.0));
                    let fmt_bench = |lbl: &str, b: Option<&model_store::EngineBench>| -> String {
                        match b {
                            Some(x) => {
                                let mut s = if x.pp_tps > 0.0 {
                                    crate::tf!(
                                        "{}：解码 {} t/s · 预填 {} t/s",
                                        lbl,
                                        format!("{:.1}", x.tg_tps),
                                        format!("{:.1}", x.pp_tps)
                                    )
                                } else {
                                    crate::tf!("{}：解码 {} t/s", lbl, format!("{:.1}", x.tg_tps))
                                };
                                if x.ttft_ms > 0 {
                                    s.push_str(&crate::tf!(" · TTFT {}ms", x.ttft_ms));
                                }
                                if x.peak_vram_gb > 0.0 {
                                    s.push_str(&crate::tf!(
                                        " · 显存 {}G",
                                        format!("{:.1}", x.peak_vram_gb)
                                    ));
                                }
                                s
                            }
                            None => crate::tf!("{}：未测", lbl),
                        }
                    };
                    theme::chip(
                        ui,
                        &fmt_bench("llama.cpp", llama_bench.as_ref()),
                        if llama_bench.is_some() {
                            egui::Color32::from_rgb(120, 170, 255)
                        } else {
                            th.text_weak
                        },
                    );
                    theme::chip(
                        ui,
                        &fmt_bench("Strata", strata_bench.as_ref()),
                        if strata_bench.is_some() {
                            egui::Color32::from_rgb(80, 200, 120)
                        } else {
                            th.text_weak
                        },
                    );
                    if let (Some(lb), Some(sb)) = (llama_bench.as_ref(), strata_bench.as_ref()) {
                        if lb.tg_tps > 0.0 && sb.tg_tps > 0.0 {
                            let ratio_lbl = if sb.tg_tps >= lb.tg_tps * 1.05 {
                                crate::tf!("Strata 快 {}x", format!("{:.1}", sb.tg_tps / lb.tg_tps))
                            } else if lb.tg_tps >= sb.tg_tps * 1.05 {
                                crate::tf!("llama.cpp 快 {}x", format!("{:.1}", lb.tg_tps / sb.tg_tps))
                            } else {
                                i18n::t("两引擎速度接近").to_string()
                            };
                            theme::chip(ui, &ratio_lbl, egui::Color32::from_rgb(80, 200, 120));
                        }
                    }
                    if mrunning {
                        if ui
                            .add_enabled(
                                !chat_busy && !ab_busy,
                                egui::Button::new(i18n::t("⚡ 一键测速")).small(),
                            )
                            .on_hover_text(i18n::t(
                                "对当前运行中引擎发一条标准测试请求，测完自动写入当前引擎对比记录",
                            ))
                            .clicked()
                        {
                            run_std_bench = true;
                        }
                        if live_speed.is_some()
                            && ui
                                .small_button(i18n::t("记录当前速度"))
                                .on_hover_text(i18n::t("把上面刚显示的实时吞吐速度写入当前引擎对比记录"))
                                .clicked()
                        {
                            save_live_bench = true;
                        }
                        if chat_busy {
                            ui.spinner();
                        }
                    }
                    if model_file_exists && !llama_dir.is_empty() {
                        if ui
                            .add_enabled(
                                !mactive && !action_busy && !ab_busy && !chat_busy && !tune_busy,
                                egui::Button::new(i18n::t("🏁 自动双引擎对比")).small(),
                            )
                            .on_hover_text(i18n::t(
                                "全自动依次启动 llama.cpp 与 Strata 跑同一条流式测试，记录 TTFT / 预填 / 解码 / 峰值显存并生成对比",
                            ))
                            .clicked()
                        {
                            run_auto_ab = true;
                        }
                        if ab_busy {
                            ui.spinner();
                            if !ab_status_txt.is_empty() {
                                ui.label(egui::RichText::new(&ab_status_txt).weak().size(11.0));
                            }
                        }
                    }
                });
            });
            if run_auto_ab {
                let any_other_chat = self
                    .scripts
                    .iter()
                    .any(|x| (x.running || x.loading) && script::kind_group(x.kind) == 0)
                    || self.model_store.models.iter().any(|om| {
                        let (r, l, _) = self.model_state(om);
                        r || l
                    });
                if any_other_chat {
                    self.set_msg(i18n::t("当前有其他对话模型在运行，请先停止再执行双引擎对比"), true);
                    run_auto_ab = false;
                } else if self.switch_busy.load(std::sync::atomic::Ordering::SeqCst) {
                    self.set_msg(i18n::t("正在启动或切换其它模型，请稍候"), false);
                    run_auto_ab = false;
                } else if tune_busy {
                    self.set_msg(i18n::t("正在自动调优或测速中，请稍候"), false);
                    run_auto_ab = false;
                }
            }
            if run_auto_ab
                && !self
                    .ab_bench_busy
                    .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                self.router.clear_active();
                let m_clone = m.clone();
                let llama_dir_bg = llama_dir.clone();
                let mut strata_bin_bg = self.strata_bin_cached();
                let strata_hint = if self.config.strata_path.trim().is_empty() {
                    None
                } else {
                    Some(self.config.strata_path.clone())
                };
                let strata_slot = self.strata_slot.clone();
                let busy = self.ab_bench_busy.clone();
                let st_slot = self.ab_bench_status.clone();
                let results = self.bg_ui_results.clone();
                let ctx2 = ui.ctx().clone();
                let prompt = i18n::t("请用约100字简要介绍大语言模型推理中的 KV Cache 原理。").to_string();
                let set_st = |slot: &std::sync::Arc<std::sync::Mutex<String>>, msg: String, c: &egui::Context| {
                    if let Ok(mut g) = slot.lock() {
                        *g = msg;
                    }
                    c.request_repaint();
                };
                set_st(&st_slot, i18n::t("正在启动 llama.cpp…").to_string(), &ctx2);
                self.set_msg(crate::tf!("开始对 {} 执行全自动双引擎对比…", m.name), false);
                std::thread::spawn(move || {
                    let _guard = proc::BusyGuard::new(busy);
                    let mut run_one = |engine: &str, base: &LlamaModel| -> Result<model_store::EngineBench, String> {
                        let mut m_eng = base.clone();
                        if m_eng.switch_engine(engine) == model_store::EngineSwitchResult::RejectedStrataOnly {
                            return Err(i18n::t(".strata 格式模型仅支持 Strata 引擎").to_string());
                        }
                        let is_s = engine == "strata";
                        let port = if !m_eng.port.trim().is_empty() {
                            m_eng.port.trim().to_string()
                        } else {
                            script::model_default_port(&m_eng).to_string()
                        };
                        if let Ok(mut g) = st_slot.lock() {
                            *g = if is_s {
                                i18n::t("正在启动 Strata…").to_string()
                            } else {
                                i18n::t("正在启动 llama.cpp…").to_string()
                            };
                        }
                        ctx2.request_repaint();
                        if is_s {
                            if strata_bin_bg.is_empty() {
                                let info = system::StrataInfo::probe_with_hint(strata_hint.as_deref());
                                strata_bin_bg = info.bin.clone();
                                if let Ok(mut g) = strata_slot.lock() {
                                    *g = Some(info);
                                }
                            }
                            script::start_strata_direct(&strata_bin_bg, &m_eng, Some(&port))?;
                        } else {
                            script::start_llama_direct(&llama_dir_bg, &m_eng, Some(&port))?;
                        }
                        // 等待端口就绪（llama 最长 90 秒、Strata 最长 180 秒；3 秒后若子进程已提前退出则快速失败并提取日志末尾报错）
                        let mkey = format!("m:{}", m_eng.name);
                        let timeout_secs: u64 = if is_s { 180 } else { 90 };
                        let started_at = std::time::Instant::now();
                        let deadline = started_at + std::time::Duration::from_secs(timeout_secs);
                        let mut ready = false;
                        let mut exited_early = false;
                        while std::time::Instant::now() < deadline {
                            if script::port_listening_fresh(&port) {
                                // 再探一下 /v1/models 确认加载完毕
                                if let Ok(sock_addr) = format!("127.0.0.1:{}", port).parse::<std::net::SocketAddr>() {
                                    if let Ok(mut s) = std::net::TcpStream::connect_timeout(
                                        &sock_addr,
                                        std::time::Duration::from_millis(400),
                                    ) {
                                        use std::io::{Read, Write};
                                        let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(600)));
                                        let _ = s.write_all(b"GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
                                        let mut buf = [0u8; 128];
                                        let read_res = loop {
                                            match s.read(&mut buf) {
                                                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                                                other => break other,
                                            }
                                        };
                                        if let Ok(n) = read_res {
                                            let h = String::from_utf8_lossy(&buf[..n]);
                                            let first_line = h.lines().next().unwrap_or("");
                                            let code = first_line.split_whitespace().nth(1);
                                            if matches!(code, Some("200" | "401" | "403")) {
                                                ready = true;
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                            if started_at.elapsed() >= std::time::Duration::from_secs(3)
                                && !script::launch_pid_alive(&mkey)
                                && !script::launch_in_flight(&mkey)
                                && !script::port_listening_fresh(&port)
                            {
                                exited_early = true;
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(400));
                        }
                        if !ready {
                            // 只停掉本次对比启动的引擎，绝不 kill_owned_model_pids() 误杀用户手动启动的其他模型
                            let _ = script::stop_llama_direct(&m_eng);
                            if exited_early {
                                let tail = script::read_model_log_tail(&m_eng, 8);
                                let brief: String = tail
                                    .lines()
                                    .rev()
                                    .map(str::trim)
                                    .find(|l| !l.is_empty())
                                    .unwrap_or("")
                                    .chars()
                                    .take(140)
                                    .collect();
                                if !brief.is_empty() {
                                    return Err(crate::tf!("{} 启动后异常退出：{}", engine, brief));
                                }
                                return Err(crate::tf!("{} 启动后异常退出", engine));
                            }
                            return Err(crate::tf!("{} 启动超时（{}秒）", engine, timeout_secs));
                        }
                        if let Ok(mut g) = st_slot.lock() {
                            *g = if is_s {
                                i18n::t("正在测速 Strata…").to_string()
                            } else {
                                i18n::t("正在测速 llama.cpp…").to_string()
                            };
                        }
                        ctx2.request_repaint();
                        let bearer = if is_s {
                            let k = script::global_strata_api_key();
                            let kt = k.trim();
                            if !kt.is_empty() && script::valid_api_key(kt) {
                                Some(kt.to_string())
                            } else if m_eng.params.no_api_key {
                                None
                            } else {
                                script::port_api_key_for(&port).or_else(|| {
                                    let preset = script::strata_model_preset(&m_eng);
                                    script::resolve_strata_preset_key(&mkey, &preset)
                                })
                            }
                        } else if m_eng.params.no_api_key {
                            None
                        } else {
                            script::port_api_key_for(&port)
                        };
                        let res = script::quick_chat_bench_stream(&port, &prompt, bearer.as_deref(), 128);
                        let sys_st = system::SystemStatus::probe();
                        let (peak_vram, _) =
                            crate::ui::panels::telemetry_chart::parse_vram_pair(&sys_st.vram);
                        let _ = script::stop_llama_direct(&m_eng);
                        std::thread::sleep(std::time::Duration::from_millis(600));
                        let r = res?;
                        Ok(model_store::EngineBench {
                            pp_tps: r.pp_tps,
                            tg_tps: r.tg_tps,
                            ttft_ms: r.ttft_ms,
                            peak_vram_gb: f64::from(peak_vram),
                            ctx: m_eng.params.ctx.clone(),
                            measured_at: 0,
                        })
                    };

                    let llama_res = run_one("llama", &m_clone);
                    let strata_res = run_one("strata", &m_clone);
                    if let Ok(mut g) = st_slot.lock() {
                        g.clear();
                    }
                    if let Ok(mut g) = results.lock() {
                        g.push(BgUiResult::AbBenchDone {
                            model_name: m_clone.name,
                            llama: llama_res,
                            strata: strata_res,
                        });
                    }
                    ctx2.request_repaint();
                });
            }
            if save_live_bench {
                if let Some((pp, tg)) = live_speed {
                    if let Some(idx) =
                        self.model_store.models.iter().position(|x| x.name == m.name)
                    {
                        let prev = self.model_store.models[idx].clone();
                        let eng = script::resolve_engine(&self.model_store.models[idx]);
                        self.model_store.models[idx].record_engine_bench(eng, pp, tg);
                        if self.save_models() {
                            self.set_msg(
                                crate::tf!(
                                    "已记录 {} 当前引擎实测速度（{} t/s）",
                                    m.name,
                                    format!("{:.1}", tg)
                                ),
                                false,
                            );
                        } else {
                            self.model_store.models[idx] = prev;
                        }
                    }
                }
            }
            if run_std_bench
                && !self
                    .quick_chat_busy
                    .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                let busy_q = self.quick_chat_busy.clone();
                let prompt = i18n::t("请用约100字简要介绍大语言模型推理中的 KV Cache 原理。").to_string();
                let port_owned = mport.clone();
                let tk = format!("m:{}", m.name);
                let no_api_key = m.params.no_api_key;
                let strata_target = if is_strata {
                    Some(UsageStrata::ModelPreset {
                        cache_id: tk.clone(),
                        preset: script::strata_model_preset(&m),
                        no_api_key,
                    })
                } else {
                    None
                };
                let results = self.bg_ui_results.clone();
                let ctx2 = ui.ctx().clone();
                std::thread::spawn(move || {
                    let _guard = proc::BusyGuard::new(busy_q);
                    let bearer = match strata_target {
                        Some(UsageStrata::ModelPreset { cache_id, preset, no_api_key }) => {
                            let gk = script::global_strata_api_key();
                            let gkt = gk.trim();
                            if !gkt.is_empty() && script::valid_api_key(gkt) {
                                Some(gkt.to_string())
                            } else if no_api_key {
                                None
                            } else {
                                script::port_api_key_for(&port_owned).or_else(|| {
                                    script::resolve_strata_preset_key(&cache_id, &preset)
                                })
                            }
                        }
                        _ if no_api_key => None,
                        _ => script::port_api_key_for(&port_owned),
                    };
                    let res = script::quick_chat_test(&port_owned, &prompt, bearer.as_deref(), 128);
                    if let Ok(mut g) = results.lock() {
                        g.push(BgUiResult::QuickChatDone {
                            target_key: tk,
                            res,
                        });
                    }
                    ctx2.request_repaint();
                });
                self.set_msg(crate::tf!("正在对 {} 运行标准测速…", m.name), false);
            }
        }
        ui.add_space(8.0);

        if self.tab == Tab::Tune {
            self.model_tune_tab(ui, &m);
        } else if self.tab == Tab::Log {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.log_show_launch, false, i18n::t("运行日志"));
                ui.selectable_value(&mut self.log_show_launch, true, i18n::t("操作记录"));
                ui.separator();
                if !self.log_show_launch {
                    for (lvl, label) in [(0u8, i18n::t("全部")), (1u8, "WARN+"), (2u8, "ERROR")] {
                        if theme::pill(ui, label, self.log_level_filter == lvl).clicked() {
                            self.log_level_filter = lvl;
                        }
                    }
                    ui.separator();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.log_search)
                        .hint_text(i18n::t("搜索日志关键词…"))
                        .desired_width(145.0),
                );
                if !self.log_search.is_empty()
                    && ui
                        .small_button("×")
                        .on_hover_text(i18n::t("清空搜索"))
                        .clicked()
                {
                    self.log_search.clear();
                }
                if theme::pill(ui, i18n::t("自动换行"), self.log_wrap).clicked() {
                    self.log_wrap = !self.log_wrap;
                }
                ui.separator();
                if ui.button(i18n::t("刷新日志")).clicked() {
                    self.log_cache = script::read_model_log_tail(&m, 200);
                    self.log_gen = self.log_gen.wrapping_add(1);
                }
                if ui.button(i18n::t("复制全部")).clicked() {
                    let text = if self.log_show_launch {
                        let joined = self.launch_log.join("\n");
                        crate::ui::logs::filter_log_lines(&joined, 0, &self.log_search)
                    } else {
                        crate::ui::logs::filter_log_lines(
                            &self.log_cache,
                            self.log_level_filter,
                            &self.log_search,
                        )
                    };
                    if text.trim().is_empty() {
                        self.set_msg(i18n::t("暂无可复制的日志内容"), false);
                    } else {
                        ui.ctx().copy_text(text);
                        self.set_msg(i18n::t("已复制全部日志"), false);
                    }
                }
                if ui.button(i18n::t("清空日志")).clicked() {
                    if self.log_show_launch {
                        self.launch_log.clear();
                        self.set_msg(i18n::t("操作记录已清空"), false);
                    } else if script::clear_model_log(&m) {
                        self.log_cache.clear();
                        self.log_gen = self.log_gen.wrapping_add(1);
                        self.set_msg(i18n::t("日志已清空"), false);
                    } else {
                        self.set_msg(i18n::t("日志被占用，等模型停稳再清"), true);
                    }
                }
                let mlog = script::model_log_path_display(&m);
                if !mlog.is_empty()
                    && ui
                        .small_button(i18n::t("打开所在位置"))
                        .on_hover_text(&mlog)
                        .clicked()
                {
                    match script::reveal_file(std::path::Path::new(&mlog)) {
                        Ok(msg) => self.set_msg(msg, false),
                        Err(e) => self.set_msg(e, true),
                    }
                }
                ui.label(egui::RichText::new(i18n::t("日志文件")).weak());
                ui.monospace(mlog);
            });
            // 用满剩余高度：日志短的时候也不会在下方留一大块空白
            if self.log_show_launch {
                if self.launch_log.is_empty() {
                    ui.label(egui::RichText::new(i18n::t("还没有启动记录")).weak());
                } else {
                    let joined = self.launch_log.join("\n");
                    let filtered = crate::ui::logs::filter_log_lines(&joined, 0, &self.log_search);
                    let shown: &str = if filtered.is_empty() {
                        i18n::t("（当前筛选下没有匹配的日志行）")
                    } else {
                        filtered.as_str()
                    };
                    crate::ui::logs::show_log_scroll(ui, "model_log_launch", shown, self.log_wrap);
                }
            } else {
                if !self.log_cache.trim().is_empty() {
                    self.render_strata_crash_banner(ui, "model_strata_crash");
                }
                let filtered = crate::ui::logs::filter_log_lines(
                    &self.log_cache,
                    self.log_level_filter,
                    &self.log_search,
                );
                let text: &str = if self.log_cache.is_empty() {
                    i18n::t("（暂无日志，启动模型后写入）")
                } else if filtered.is_empty() {
                    i18n::t("（当前筛选下没有匹配的日志行）")
                } else {
                    filtered.as_str()
                };
                crate::ui::logs::show_log_scroll(ui, "model_log_live", text, self.log_wrap);
            }
        } else if self.tab == Tab::Usage {
            let strata_opt = if is_strata {
                Some(UsageStrata::ModelPreset {
                    cache_id: format!("m:{}", m.name),
                    preset: script::strata_model_preset(&m),
                    no_api_key: m.params.no_api_key,
                })
            } else {
                None
            };
            self.usage_tab(ui, &mport, strata_opt);
        } else {
            self.draw_model_detail_form(
                ui,
                ModelFormCtx {
                    m: &m,
                    mport: &mport,
                    is_strata,
                    mrunning,
                    model_file_exists,
                },
            );
        }
    }
}
