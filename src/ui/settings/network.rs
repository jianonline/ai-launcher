//! 设置页：网络、代理与统一 API 路由。

use crate::*;

impl App {
    /// 设置 · 网络：统一 API 路由、局域网共享、GitHub token、下载代理。
    pub(super) fn settings_network(&mut self, ui: &mut egui::Ui) {
        let th = theme::Theme::from_ctx(ui.ctx());
        let link_col = theme::readable_accent(theme::ACCENT, th.dark);
        let ok_col = theme::readable_accent(theme::OK, th.dark);
        let warn_col = theme::readable_accent(theme::WARN, th.dark);
        let err_col = theme::readable_accent(theme::ERR, th.dark);
        let resident_col =
            theme::readable_accent(egui::Color32::from_rgb(120, 170, 255), th.dark);

        let eff_router_port = {
            let p = script::normalize_port_token(&self.config.router_port);
            if p.is_empty() {
                "8000".to_string()
            } else {
                p
            }
        };
        let norm_lan_chat = script::normalize_port_token(&self.config.lan_port_chat);
        let norm_lan_strata = script::normalize_port_token(&self.config.lan_port_strata);
        let norm_lan_draw = script::normalize_port_token(&self.config.lan_port_draw);

        // —— 卡片 1：内置 OpenAI 兼容统一路由代理 ——
        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::icon_label(ui, egui_phosphor::regular::GLOBE, 16.0, link_col);
                ui.label(
                    egui::RichText::new(i18n::t("统一 API 路由（OpenAI 兼容）"))
                        .size(14.0)
                        .strong(),
                );
                let rst = self.router.status();
                if rst.last_error.is_some() {
                    theme::chip(ui, i18n::t("异常"), err_col);
                } else if rst.running {
                    theme::chip(ui, i18n::t("运行中"), ok_col);
                }
            });
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "开启后在固定端口暴露 /v1/models 与 /v1/chat/completions，客户端按 model 字段自动冷启或热切换模型库中的模型（支持流式 SSE 透传）",
                    ))
                    .weak()
                    .size(11.0),
                )
                .wrap(),
            );
            ui.add_space(6.0);

            let mut r_en = self.config.router_enabled;
            if ui
                .checkbox(&mut r_en, i18n::t("启用内置统一路由代理"))
                .changed()
            {
                let prev = self.config.router_enabled;
                self.config.router_enabled = r_en;
                if self.save_config() {
                    if r_en {
                        if let Some(err) = self.router.status().last_error {
                            self.set_msg(err, true);
                        } else if eff_router_port == norm_lan_chat
                            || eff_router_port == norm_lan_strata
                            || eff_router_port == norm_lan_draw
                        {
                            self.set_msg(
                                i18n::t(
                                    "路由端口与局域网服务端口相同，同时开启时会发生端口冲突",
                                ),
                                true,
                            );
                        } else {
                            self.set_msg(
                                crate::tf!(
                                    "统一路由已开启：http://127.0.0.1:{}/v1",
                                    eff_router_port
                                ),
                                false,
                            );
                        }
                    } else {
                        self.set_msg(i18n::t("统一路由已关闭").to_string(), false);
                    }
                } else {
                    self.config.router_enabled = prev;
                }
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("路由端口")).weak());
                let rp = ui.add(
                    egui::TextEdit::singleline(&mut self.router_port_buf).desired_width(64.0),
                );
                let commit_rp = rp.lost_focus()
                    || (rp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if commit_rp {
                    if let Some(n) = self
                        .router_port_buf
                        .trim()
                        .parse::<u16>()
                        .ok()
                        .filter(|&n| n > 0)
                    {
                        let p = n.to_string();
                        if p != self.config.router_port {
                            let prev = self.config.router_port.clone();
                            self.config.router_port = p.clone();
                            if self.save_config() {
                                self.router_port_buf = p.clone();
                                if self.config.router_enabled {
                                    if let Some(err) = self.router.status().last_error {
                                        self.set_msg(err, true);
                                    } else if p == norm_lan_chat
                                        || p == norm_lan_strata
                                        || p == norm_lan_draw
                                    {
                                        self.set_msg(
                                            i18n::t(
                                                "路由端口与局域网服务端口相同，同时开启时会发生端口冲突",
                                            ),
                                            true,
                                        );
                                    }
                                }
                            } else {
                                self.config.router_port = prev.clone();
                                self.router_port_buf = prev;
                            }
                        } else {
                            self.router_port_buf = p;
                        }
                    } else {
                        self.router_port_buf = self.config.router_port.clone();
                        self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                    }
                }
                let rp_s = self.router_port_buf.trim();
                if !rp_s.is_empty() && rp_s.parse::<u16>().ok().filter(|&n| n > 0).is_none() {
                    ui.colored_label(err_col, i18n::t("需为 1~65535"));
                } else if self.config.router_enabled
                    && (eff_router_port == norm_lan_chat
                        || eff_router_port == norm_lan_strata
                        || eff_router_port == norm_lan_draw)
                {
                    ui.colored_label(warn_col, i18n::t("与局域网端口冲突"));
                }
                ui.add_space(12.0);
                ui.label(egui::RichText::new(i18n::t("空闲自动卸载（分钟）")).weak());
                let ri = ui.add(
                    egui::TextEdit::singleline(&mut self.router_idle_buf)
                        .desired_width(52.0)
                        .hint_text("0"),
                );
                let commit_ri = ri.lost_focus()
                    || (ri.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if commit_ri {
                    let s = self.router_idle_buf.trim();
                    let parsed = if s.is_empty() {
                        Some(0u32)
                    } else {
                        s.parse::<u32>().ok().map(|v| v.min(43_200))
                    };
                    if let Some(n) = parsed {
                        if n != self.config.router_idle_unload_min {
                            let prev = self.config.router_idle_unload_min;
                            self.config.router_idle_unload_min = n;
                            if self.save_config() {
                                self.router_idle_buf = n.to_string();
                            } else {
                                self.config.router_idle_unload_min = prev;
                                self.router_idle_buf = prev.to_string();
                            }
                        } else {
                            self.router_idle_buf = n.to_string();
                        }
                    } else {
                        self.router_idle_buf = self.config.router_idle_unload_min.to_string();
                        self.set_msg(i18n::t("请输入非负整数（0 表示不自动卸载）"), true);
                    }
                }
                let ri_s = self.router_idle_buf.trim();
                if !ri_s.is_empty() && ri_s.parse::<u32>().is_err() {
                    ui.colored_label(err_col, i18n::t("需为非负整数"));
                }
                ui.label(
                    egui::RichText::new(i18n::t("（0 = 不卸载）"))
                        .weak()
                        .size(11.0),
                );
                let eff_port_now = {
                    let p = script::normalize_port_token(&self.config.router_port);
                    if p.is_empty() {
                        "8000".to_string()
                    } else {
                        p
                    }
                };
                let router_url = format!("http://127.0.0.1:{}/v1", eff_port_now);
                if theme::small_icon_button(
                    ui,
                    egui_phosphor::regular::COPY,
                    i18n::t("复制接口地址"),
                    false,
                )
                .clicked()
                {
                    ui.ctx().copy_text(router_url.clone());
                    self.set_msg(crate::tf!("已复制统一路由地址：{}", router_url), false);
                }
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("路由 API Key")).weak());
                let show_rk_id = egui::Id::new("settings_show_router_api_key");
                let show_rk = ui.ctx().data(|d| d.get_temp::<bool>(show_rk_id).unwrap_or(false));
                let kw = (ui.available_width() - 280.0).clamp(130.0, 280.0);
                let rk = ui.add(
                    egui::TextEdit::singleline(&mut self.router_api_key_buf)
                        .desired_width(kw)
                        .password(!show_rk)
                        .hint_text(if self.config.lan_share {
                            i18n::t("局域网共享已开启，保存或启用时会自动生成")
                        } else {
                            i18n::t("留空 = 本机监听免鉴权；填写后所有请求须带 Key")
                        }),
                );
                if theme::ghost_icon_button(
                    ui,
                    if show_rk {
                        egui_phosphor::regular::EYE_SLASH
                    } else {
                        egui_phosphor::regular::EYE
                    },
                    if show_rk {
                        i18n::t("隐藏密钥")
                    } else {
                        i18n::t("显示密钥")
                    },
                )
                .clicked()
                {
                    ui.ctx().data_mut(|d| d.insert_temp(show_rk_id, !show_rk));
                }
                let enter_rk = (rk.lost_focus() || rk.has_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut save_rk = theme::small_soft_accent_button(
                    ui,
                    egui_phosphor::regular::FLOPPY_DISK,
                    i18n::t("保存"),
                )
                .clicked()
                    || enter_rk;
                if theme::small_icon_button(
                    ui,
                    egui_phosphor::regular::KEY,
                    i18n::t("生成"),
                    false,
                )
                .on_hover_text(i18n::t("随机生成一个新的路由 API Key"))
                .clicked()
                {
                    match config::generate_router_api_key() {
                        Ok(key) => {
                            self.router_api_key_buf = key;
                            save_rk = true;
                        }
                        Err(e) => {
                            self.set_msg(crate::tf!("生成路由 API Key 失败：{}", e), true);
                        }
                    }
                }
                if !self.config.router_api_key.trim().is_empty()
                    && theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::COPY,
                        i18n::t("复制"),
                        false,
                    )
                    .clicked()
                {
                    let k = self.config.router_api_key.trim().to_string();
                    ui.ctx().copy_text(k);
                    self.set_msg(i18n::t("已复制路由 API Key"), false);
                }
                if (!self.router_api_key_buf.trim().is_empty()
                    || !self.config.router_api_key.is_empty())
                    && theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::X,
                        i18n::t("清除"),
                        false,
                    )
                    .clicked()
                {
                    self.router_api_key_buf.clear();
                    save_rk = true;
                }
                let rk_s = self.router_api_key_buf.trim();
                if !rk_s.is_empty() && !script::valid_api_key(rk_s) {
                    ui.colored_label(err_col, i18n::t("路由 API Key 格式无效"));
                }
                if save_rk {
                    let cleaned: String = self
                        .router_api_key_buf
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
                    if !cleaned.is_empty() && !script::valid_api_key(&cleaned) {
                        self.set_msg(
                            i18n::t("路由 API Key 格式无效（仅允许可见 ASCII 且不含空格）"),
                            true,
                        );
                    } else {
                        let prev = self.config.router_api_key.clone();
                        self.config.router_api_key = cleaned.clone();
                        self.router_api_key_buf = cleaned.clone();
                        if self.save_config() {
                            self.router_api_key_buf = self.config.router_api_key.clone();
                            if cleaned.is_empty()
                                && self.config.router_enabled
                                && self.config.lan_share
                            {
                                self.set_msg(
                                    i18n::t("局域网共享开启时须保留路由 API Key，已自动重新生成"),
                                    false,
                                );
                            } else if cleaned.is_empty() {
                                self.set_msg(i18n::t("已清除路由 API Key"), false);
                            } else {
                                self.set_msg(i18n::t("路由 API Key 已保存"), false);
                            }
                        } else {
                            self.config.router_api_key = prev.clone();
                            self.router_api_key_buf = prev;
                        }
                    }
                }
            });
            if self.config.lan_share {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "局域网共享已开启：除 /health 外，所有路由请求须携带 Authorization: Bearer <Key> 或 x-api-key",
                        ))
                        .color(warn_col)
                        .size(11.0),
                    )
                    .wrap(),
                );
            }

            let eff_port_now = {
                let p = script::normalize_port_token(&self.config.router_port);
                if p.is_empty() {
                    "8000".to_string()
                } else {
                    p
                }
            };
            let router_url = format!("http://127.0.0.1:{}/v1", eff_port_now);
            let sample_model = self
                .model_store
                .models
                .first()
                .map(|m| m.name.clone())
                .unwrap_or_else(|| "auto".to_string());
            let router_key_owned = self.config.router_api_key.trim().to_string();
            let router_key_opt = (!router_key_owned.is_empty()).then_some(router_key_owned.as_str());
            if let Some((txt, msg)) = draw_client_connect_card(
                ui,
                "connect_unified_router",
                &router_url,
                &sample_model,
                router_key_opt,
            ) {
                ui.ctx().copy_text(txt);
                self.set_msg(msg, false);
            }

            ui.add_space(4.0);
            let mut copied_cc = false;
            ui.horizontal_wrapped(|ui| {
                let anth_base = format!("http://127.0.0.1:{}", eff_port_now);
                if theme::small_icon_button(
                    ui,
                    egui_phosphor::regular::COPY,
                    i18n::t("复制 Claude Code 环境变量"),
                    false,
                )
                .on_hover_text(i18n::t(
                    "统一路由原生支持 Anthropic /v1/messages 协议转译，可直接接入 Claude Code",
                ))
                .clicked()
                {
                    let safe_model = sample_model.replace(['\r', '\n'], "");
                    let anth_token = router_key_opt.unwrap_or("local");
                    let env_txt = if cfg!(target_os = "windows") {
                        let esc = |s: &str| s.replace('\'', "''");
                        format!(
                            "$env:ANTHROPIC_BASE_URL='{}'\n$env:ANTHROPIC_AUTH_TOKEN='{}'\n$env:ANTHROPIC_MODEL='{}'",
                            esc(&anth_base),
                            esc(anth_token),
                            esc(&safe_model)
                        )
                    } else {
                        let esc = |s: &str| s.replace('\'', "'\\''");
                        format!(
                            "export ANTHROPIC_BASE_URL='{}'\nexport ANTHROPIC_AUTH_TOKEN='{}'\nexport ANTHROPIC_MODEL='{}'",
                            esc(&anth_base),
                            esc(anth_token),
                            esc(&safe_model)
                        )
                    };
                    ui.ctx().copy_text(env_txt);
                    copied_cc = true;
                }
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "支持 Anthropic /v1/messages 转译，以及 model@fast / @longctx / @think / @multi 按后缀切档位",
                        ))
                        .weak()
                        .size(11.0),
                    )
                    .wrap(),
                );
            });
            if copied_cc {
                self.set_msg(i18n::t("已复制 Claude Code 接入环境变量"), false);
            }

            let rst = self.router.status();
            if let Some(err) = &rst.last_error {
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(err).color(err_col).size(11.5)).wrap());
            } else if rst.running {
                ui.add_space(4.0);
                let act_txt = rst
                    .active_model
                    .as_deref()
                    .unwrap_or(i18n::t("暂无（首次请求自动加载）"));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(crate::tf!(
                            "运行中 · 监听 {} · 当前模型：{} · 已转发 {} 次请求",
                            rst.bind_addr,
                            act_txt,
                            rst.requests_served
                        ))
                        .color(ok_col)
                        .size(11.5),
                    )
                    .wrap(),
                );
            }

            // 常驻小模型分组（不与主大模型互斥切换）
            if !self.model_store.models.is_empty() {
                ui.add_space(4.0);
                egui::CollapsingHeader::new(crate::tf!(
                    "常驻小模型（{} 个，不与主大模型互斥切换）",
                    self.config.router_resident_models.len()
                ))
                .id_salt("router_resident_models_hdr")
                .default_open(false)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t(
                                "勾选 Embedding / Rerank 等小模型并为其设置独立端口（如 8095），路由调用时不会卸载当前运行的主大模型",
                            ))
                            .weak()
                            .size(11.0),
                        )
                        .wrap(),
                    );
                    ui.add_space(3.0);
                    let mut changed = false;
                    let mut cleared_residents: Vec<String> = Vec::new();
                    let prev_residents = self.config.router_resident_models.clone();
                    egui::ScrollArea::vertical()
                        .id_salt("router_resident_models_scroll")
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for m in &self.model_store.models {
                                let mut is_res = self
                                    .config
                                    .router_resident_models
                                    .iter()
                                    .any(|x| x.eq_ignore_ascii_case(&m.name));
                                let p = {
                                    let norm = script::normalize_port_token(&m.port);
                                    if norm.is_empty() {
                                        script::model_default_port(m).to_string()
                                    } else {
                                        norm
                                    }
                                };
                                if ui
                                    .checkbox(&mut is_res, format!("{} (:{})", m.name, p))
                                    .changed()
                                {
                                    self.config
                                        .router_resident_models
                                        .retain(|x| !x.eq_ignore_ascii_case(&m.name));
                                    if is_res {
                                        self.config.router_resident_models.push(m.name.clone());
                                    } else {
                                        cleared_residents.push(m.name.clone());
                                    }
                                    changed = true;
                                }
                            }
                        });
                    if changed {
                        if self.save_config() {
                            for name in cleared_residents {
                                self.router.clear_resident(&name);
                            }
                        } else {
                            self.config.router_resident_models = prev_residents;
                        }
                    }
                });
            }

            // 最近路由请求记录（最多 50 条）
            let rlogs = self.router.recent_logs();
            ui.add_space(2.0);
            egui::CollapsingHeader::new(crate::tf!("最近路由请求记录（{} 条）", rlogs.len()))
                .id_salt("router_recent_logs_hdr")
                .default_open(false)
                .show(ui, |ui| {
                    if rlogs.is_empty() {
                        ui.label(
                            egui::RichText::new(i18n::t("暂无路由请求记录"))
                                .weak()
                                .size(11.5),
                        );
                    } else {
                        if theme::small_danger_button(
                            ui,
                            egui_phosphor::regular::TRASH,
                            i18n::t("清空记录"),
                        )
                        .clicked()
                        {
                            self.router.clear_logs();
                        }
                        ui.add_space(3.0);
                        egui::ScrollArea::vertical()
                            .id_salt("router_logs_scroll")
                            .max_height(150.0)
                            .show(ui, |ui| {
                                for entry in rlogs.iter().rev() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            egui::RichText::new(&entry.time_hms).weak().size(11.0),
                                        );
                                        let sc_col = if (200..300).contains(&entry.status) {
                                            ok_col
                                        } else {
                                            err_col
                                        };
                                        ui.label(
                                            egui::RichText::new(entry.status.to_string())
                                                .color(sc_col)
                                                .strong()
                                                .size(11.0),
                                        );
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} [{}]",
                                                entry.model, entry.engine
                                            ))
                                            .size(11.5),
                                        );
                                        if entry.switched {
                                            theme::chip(ui, i18n::t("热切"), warn_col);
                                        }
                                        if entry.resident {
                                            theme::chip(ui, i18n::t("常驻"), resident_col);
                                        }
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} · {}ms",
                                                entry.path, entry.elapsed_ms
                                            ))
                                            .weak()
                                            .size(11.0),
                                        );
                                    });
                                }
                            });
                    }
                });
        });

        ui.add_space(10.0);

        // —— 卡片 2：局域网共享 ——
        let eff_port_now = {
            let p = script::normalize_port_token(&self.config.router_port);
            if p.is_empty() {
                "8000".to_string()
            } else {
                p
            }
        };
        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::icon_label(ui, egui_phosphor::regular::WIFI_HIGH, 16.0, link_col);
                ui.label(
                    egui::RichText::new(i18n::t("局域网共享"))
                        .size(14.0)
                        .strong(),
                );
                if self.config.lan_share {
                    theme::chip(ui, i18n::t("已开启"), ok_col);
                }
            });
            ui.add_space(4.0);
            let mut lan = self.config.lan_share;
            if ui
                .checkbox(
                    &mut lan,
                    i18n::t("允许局域网内其他设备访问（服务监听 0.0.0.0）"),
                )
                .changed()
            {
                let prev = self.config.lan_share;
                self.config.lan_share = lan;
                script::set_lan_share(lan);
                if self.save_config() {
                    self.set_msg(
                        if lan {
                            if self.config.router_enabled {
                                i18n::t(
                                    "已开启局域网共享：统一路由已要求携带 API Key（/health 除外）",
                                )
                            } else {
                                i18n::t("已开启局域网共享：启动后局域网设备可用下面的地址访问")
                            }
                        } else {
                            i18n::t("已关闭局域网共享：服务只监听 127.0.0.1")
                        },
                        false,
                    );
                } else {
                    self.config.lan_share = prev;
                    script::set_lan_share(prev);
                }
            }
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "共享时服务跑在独立端口上（不和本机默认端口抢），本机仍走原端口",
                    ))
                    .weak()
                    .size(11.0),
                )
                .wrap(),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("llama 端口")).weak());
                let r_chat = ui.add(
                    egui::TextEdit::singleline(&mut self.lan_port_chat_buf).desired_width(64.0),
                );
                let commit_chat = r_chat.lost_focus()
                    || (r_chat.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if commit_chat {
                    if let Some(n) = self
                        .lan_port_chat_buf
                        .trim()
                        .parse::<u16>()
                        .ok()
                        .filter(|&n| n > 0)
                    {
                        let p = n.to_string();
                        if p != self.config.lan_port_chat {
                            let prev = self.config.lan_port_chat.clone();
                            self.config.lan_port_chat = p.clone();
                            if self.save_config() {
                                self.lan_port_chat_buf = p.clone();
                                let cur_draw =
                                    script::normalize_port_token(&self.config.lan_port_draw);
                                let cur_strata =
                                    script::normalize_port_token(&self.config.lan_port_strata);
                                if p == cur_draw {
                                    self.set_msg(
                                        i18n::t(
                                            "llama 端口与绘图端口相同，两者同时运行时会发生端口冲突",
                                        ),
                                        true,
                                    );
                                } else if self.config.router_enabled && p == eff_port_now {
                                    self.set_msg(
                                        i18n::t(
                                            "llama 端口与统一路由端口相同，同时开启时会发生端口冲突",
                                        ),
                                        true,
                                    );
                                } else if p == cur_strata {
                                    self.set_msg(
                                        i18n::t(
                                            "Strata 端口与 llama 端口相同，切换引擎打开网页时浏览器缓存可能串页",
                                        ),
                                        false,
                                    );
                                }
                            } else {
                                self.config.lan_port_chat = prev.clone();
                                self.lan_port_chat_buf = prev;
                            }
                        } else {
                            self.lan_port_chat_buf = p;
                        }
                    } else {
                        self.lan_port_chat_buf = self.config.lan_port_chat.clone();
                        self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                    }
                }
                let lc_s = self.lan_port_chat_buf.trim();
                if !lc_s.is_empty() && lc_s.parse::<u16>().ok().filter(|&n| n > 0).is_none() {
                    ui.colored_label(err_col, i18n::t("需为 1~65535"));
                }
                ui.add_space(12.0);
                ui.label(egui::RichText::new(i18n::t("Strata 端口")).weak());
                let r_strata = ui.add(
                    egui::TextEdit::singleline(&mut self.lan_port_strata_buf).desired_width(64.0),
                );
                let commit_strata = r_strata.lost_focus()
                    || (r_strata.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if commit_strata {
                    if let Some(n) = self
                        .lan_port_strata_buf
                        .trim()
                        .parse::<u16>()
                        .ok()
                        .filter(|&n| n > 0)
                    {
                        let p = n.to_string();
                        if p != self.config.lan_port_strata {
                            let prev = self.config.lan_port_strata.clone();
                            self.config.lan_port_strata = p.clone();
                            if self.save_config() {
                                self.lan_port_strata_buf = p.clone();
                                let cur_draw =
                                    script::normalize_port_token(&self.config.lan_port_draw);
                                let cur_chat =
                                    script::normalize_port_token(&self.config.lan_port_chat);
                                if p == cur_draw {
                                    self.set_msg(
                                        i18n::t(
                                            "Strata 端口与绘图端口相同，两者同时运行时会发生端口冲突",
                                        ),
                                        true,
                                    );
                                } else if self.config.router_enabled && p == eff_port_now {
                                    self.set_msg(
                                        i18n::t(
                                            "Strata 端口与统一路由端口相同，同时开启时会发生端口冲突",
                                        ),
                                        true,
                                    );
                                } else if p == cur_chat {
                                    self.set_msg(
                                        i18n::t(
                                            "Strata 端口与 llama 端口相同，切换引擎打开网页时浏览器缓存可能串页",
                                        ),
                                        false,
                                    );
                                }
                            } else {
                                self.config.lan_port_strata = prev.clone();
                                self.lan_port_strata_buf = prev;
                            }
                        } else {
                            self.lan_port_strata_buf = p;
                        }
                    } else {
                        self.lan_port_strata_buf = self.config.lan_port_strata.clone();
                        self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                    }
                }
                let ls_s = self.lan_port_strata_buf.trim();
                if !ls_s.is_empty() && ls_s.parse::<u16>().ok().filter(|&n| n > 0).is_none() {
                    ui.colored_label(err_col, i18n::t("需为 1~65535"));
                }
                ui.add_space(12.0);
                ui.label(egui::RichText::new(i18n::t("绘图端口")).weak());
                let r_draw = ui.add(
                    egui::TextEdit::singleline(&mut self.lan_port_draw_buf).desired_width(64.0),
                );
                let commit_draw = r_draw.lost_focus()
                    || (r_draw.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if commit_draw {
                    if let Some(n) = self
                        .lan_port_draw_buf
                        .trim()
                        .parse::<u16>()
                        .ok()
                        .filter(|&n| n > 0)
                    {
                        let p = n.to_string();
                        if p != self.config.lan_port_draw {
                            let prev = self.config.lan_port_draw.clone();
                            self.config.lan_port_draw = p.clone();
                            if self.save_config() {
                                self.lan_port_draw_buf = p.clone();
                                let cur_chat =
                                    script::normalize_port_token(&self.config.lan_port_chat);
                                let cur_strata =
                                    script::normalize_port_token(&self.config.lan_port_strata);
                                if p == cur_chat || p == cur_strata {
                                    self.set_msg(
                                        i18n::t(
                                            "绘图端口与对话模型端口相同，两者同时运行时会发生端口冲突",
                                        ),
                                        true,
                                    );
                                } else if self.config.router_enabled && p == eff_port_now {
                                    self.set_msg(
                                        i18n::t(
                                            "绘图端口与统一路由端口相同，同时开启时会发生端口冲突",
                                        ),
                                        true,
                                    );
                                }
                            } else {
                                self.config.lan_port_draw = prev.clone();
                                self.lan_port_draw_buf = prev;
                            }
                        } else {
                            self.lan_port_draw_buf = p;
                        }
                    } else {
                        self.lan_port_draw_buf = self.config.lan_port_draw.clone();
                        self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                    }
                }
                let ld_s = self.lan_port_draw_buf.trim();
                if !ld_s.is_empty() && ld_s.parse::<u16>().ok().filter(|&n| n > 0).is_none() {
                    ui.colored_label(err_col, i18n::t("需为 1~65535"));
                }
                if self.config.lan_share {
                    let cur_c = script::normalize_port_token(&self.config.lan_port_chat);
                    let cur_s = script::normalize_port_token(&self.config.lan_port_strata);
                    let cur_d = script::normalize_port_token(&self.config.lan_port_draw);
                    if !cur_d.is_empty() && (cur_d == cur_c || cur_d == cur_s) {
                        ui.colored_label(err_col, i18n::t("绘图端口与模型端口冲突"));
                    } else if !cur_c.is_empty() && cur_c == cur_s {
                        ui.colored_label(warn_col, i18n::t("llama 与 Strata 端口相同"));
                    }
                }
                ui.add_space(12.0);
                let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
                if ui
                    .add_enabled_ui(!bg_busy, |ui| {
                        theme::small_icon_button(
                            ui,
                            egui_phosphor::regular::SHIELD_CHECK,
                            i18n::t("放行防火墙"),
                            false,
                        )
                    })
                    .inner
                    .on_disabled_hover_text(i18n::t("后台网络操作进行中，请稍候…"))
                    .clicked()
                {
                    let mut ports = vec!["8090-8299".to_string()];
                    let router_fw_port = {
                        let norm = script::normalize_port_token(&self.config.router_port);
                        if norm.is_empty() {
                            "8000".to_string()
                        } else {
                            norm
                        }
                    };
                    let fw_chat = script::normalize_port_token(&self.config.lan_port_chat);
                    let fw_strata = script::normalize_port_token(&self.config.lan_port_strata);
                    let fw_draw = script::normalize_port_token(&self.config.lan_port_draw);
                    for p in [
                        fw_chat.as_str(),
                        fw_strata.as_str(),
                        fw_draw.as_str(),
                        router_fw_port.as_str(),
                    ] {
                        if let Ok(n) = p.parse::<u16>() {
                            if n > 0 && !(8090..=8299).contains(&n) {
                                let s = n.to_string();
                                if !ports.contains(&s) {
                                    ports.push(s);
                                }
                            }
                        }
                    }
                    let port_spec = ports.join(",");
                    if self.spawn_bg_ui(ui.ctx(), move || {
                        let (ok, msg) = system::open_firewall(&port_spec);
                        BgUiResult::Toast { msg, err: !ok }
                    }) {
                        self.set_msg(i18n::t("正在放行防火墙…"), false);
                    }
                }
                if ui
                    .add_enabled_ui(!bg_busy, |ui| {
                        theme::small_icon_button(
                            ui,
                            egui_phosphor::regular::ARROWS_CLOCKWISE,
                            i18n::t("刷新 IP"),
                            false,
                        )
                    })
                    .inner
                    .on_disabled_hover_text(i18n::t("后台网络操作进行中，请稍候…"))
                    .clicked()
                {
                    self.spawn_bg_ui(ui.ctx(), || BgUiResult::LanIps(system::lan_ips()));
                }
            });

            if self.config.lan_share {
                ui.add_space(6.0);
                if self.lan_ips.is_empty() {
                    ui.label(
                        egui::RichText::new(i18n::t("没检测到局域网 IP（网线/无线没连？）"))
                            .color(warn_col)
                            .size(12.0),
                    );
                } else {
                    let disp_chat = {
                        let p = script::normalize_port_token(&self.config.lan_port_chat);
                        if p.is_empty() {
                            self.config.lan_port_chat.trim().to_string()
                        } else {
                            p
                        }
                    };
                    let disp_strata = {
                        let p = script::normalize_port_token(&self.config.lan_port_strata);
                        if p.is_empty() {
                            self.config.lan_port_strata.trim().to_string()
                        } else {
                            p
                        }
                    };
                    let disp_draw = {
                        let p = script::normalize_port_token(&self.config.lan_port_draw);
                        if p.is_empty() {
                            self.config.lan_port_draw.trim().to_string()
                        } else {
                            p
                        }
                    };
                    let mut copied_lan_url: Option<String> = None;
                    for ip in self.lan_ips.iter().take(3) {
                        ui.horizontal_wrapped(|ui| {
                            let mut entries = vec![
                                (format!("llama http://{}:{}", ip, disp_chat), format!("http://{}:{}", ip, disp_chat)),
                                (format!("Strata http://{}:{}", ip, disp_strata), format!("http://{}:{}", ip, disp_strata)),
                                (crate::tf!("绘图 http://{}:{}", ip, disp_draw), format!("http://{}:{}", ip, disp_draw)),
                            ];
                            if self.config.router_enabled {
                                entries.push((
                                    crate::tf!("路由 http://{}:{}/v1", ip, eff_port_now),
                                    format!("http://{}:{}/v1", ip, eff_port_now),
                                ));
                            }
                            for (label, url) in entries {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(label)
                                                .color(link_col)
                                                .monospace()
                                                .size(11.5),
                                        )
                                        .fill(theme::tint(link_col, if th.dark { 0.12 } else { 0.08 }))
                                        .stroke(egui::Stroke::new(1.0_f32, theme::tint(link_col, 0.30)))
                                        .rounding(6.0),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(i18n::t("点击复制地址"))
                                    .clicked()
                                {
                                    ui.ctx().copy_text(url.clone());
                                    copied_lan_url = Some(url);
                                }
                            }
                        });
                    }
                    if let Some(u) = copied_lan_url {
                        self.set_msg(crate::tf!("已复制地址：{}", u), false);
                    }
                }
            }
        });

        ui.add_space(10.0);

        // —— 卡片 3：访问令牌与下载代理 ——
        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::icon_label(ui, egui_phosphor::regular::KEY, 16.0, link_col);
                ui.label(
                    egui::RichText::new(i18n::t("访问令牌与下载代理"))
                        .size(14.0)
                        .strong(),
                );
            });
            ui.add_space(6.0);

            // GitHub token：只在自带 feed 不可用、退回 GitHub API 时才用得上
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("GitHub token：")).weak());
                let gw = (ui.available_width() - 160.0)
                    .clamp(120.0, 320.0)
                    .min((ui.available_width() - 8.0).max(80.0));
                let resp = ui.add_sized(
                    [gw, 24.0],
                    egui::TextEdit::singleline(&mut self.github_token_buf)
                        .password(true)
                        .hint_text(i18n::t("可选，留空则只用 Strata 自带 feed")),
                );
                let enter_save = (resp.lost_focus() || resp.has_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut save_gh = theme::small_soft_accent_button(
                    ui,
                    egui_phosphor::regular::FLOPPY_DISK,
                    i18n::t("保存"),
                )
                .clicked()
                    || enter_save;
                if (!self.github_token_buf.trim().is_empty()
                    || !self.config.github_token.is_empty())
                    && theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::X,
                        i18n::t("清除"),
                        false,
                    )
                    .clicked()
                {
                    self.github_token_buf.clear();
                    save_gh = true;
                }
                let gh_s = self.github_token_buf.trim();
                if !gh_s.is_empty() && !script::valid_api_key(gh_s) {
                    ui.colored_label(err_col, i18n::t("Token 格式无效"));
                }
                if save_gh {
                    let cleaned: String = self
                        .github_token_buf
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
                    if !cleaned.is_empty() && !script::valid_api_key(&cleaned) {
                        self.set_msg(
                            i18n::t("GitHub token 格式无效（仅允许可见 ASCII 且不含空格）"),
                            true,
                        );
                    } else {
                        let prev = self.config.github_token.clone();
                        self.github_token_buf = cleaned.clone();
                        self.config.github_token = cleaned;
                        engine::set_github_token(&self.config.github_token);
                        if self.save_config() {
                            self.set_msg(
                                if self.config.github_token.is_empty() {
                                    i18n::t("已清除 GitHub token")
                                } else {
                                    i18n::t("GitHub token 已保存")
                                },
                                false,
                            );
                        } else {
                            self.config.github_token = prev.clone();
                            self.github_token_buf = prev;
                            engine::set_github_token(&self.config.github_token);
                        }
                    }
                }
                if ui
                    .selectable_label(
                        false,
                        egui::RichText::new(i18n::t("怎么获取"))
                            .color(link_col)
                            .size(11.5),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(i18n::t(
                        "GitHub → Settings → Developer settings → Personal access tokens → Generate new token，只需 public_repo 即可",
                    ))
                    .clicked()
                {
                    open_in_browser("https://github.com/settings/tokens");
                }
            });

            ui.add_space(6.0);
            // HuggingFace Token：用于拉取/下载受限（Gated）或私有仓库模型（如 Llama / Gemma）
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("HuggingFace Token：")).weak());
                let hw = (ui.available_width() - 160.0)
                    .clamp(120.0, 320.0)
                    .min((ui.available_width() - 8.0).max(80.0));
                let resp = ui.add_sized(
                    [hw, 24.0],
                    egui::TextEdit::singleline(&mut self.hf_token_buf)
                        .password(true)
                        .hint_text(i18n::t("可选，用于访问 HuggingFace 受限 (Gated) 或私有仓库")),
                );
                let enter_save = (resp.lost_focus() || resp.has_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut save_hf = theme::small_soft_accent_button(
                    ui,
                    egui_phosphor::regular::FLOPPY_DISK,
                    i18n::t("保存"),
                )
                .clicked()
                    || enter_save;
                if (!self.hf_token_buf.trim().is_empty() || !self.config.hf_token.is_empty())
                    && theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::X,
                        i18n::t("清除"),
                        false,
                    )
                    .clicked()
                {
                    self.hf_token_buf.clear();
                    save_hf = true;
                }
                let hf_s = self.hf_token_buf.trim();
                if !hf_s.is_empty() && !script::valid_api_key(hf_s) {
                    ui.colored_label(err_col, i18n::t("Token 格式无效"));
                }
                if save_hf {
                    let cleaned: String = self
                        .hf_token_buf
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
                    if !cleaned.is_empty() && !script::valid_api_key(&cleaned) {
                        self.set_msg(
                            i18n::t("HuggingFace Token 格式无效（仅允许可见 ASCII 且不含空格）"),
                            true,
                        );
                    } else {
                        let prev = self.config.hf_token.clone();
                        self.hf_token_buf = cleaned.clone();
                        self.config.hf_token = cleaned;
                        if self.save_config() {
                            self.set_msg(
                                if self.config.hf_token.is_empty() {
                                    i18n::t("已清除 HuggingFace Token")
                                } else {
                                    i18n::t("HuggingFace Token 已保存")
                                },
                                false,
                            );
                        } else {
                            self.config.hf_token = prev.clone();
                            self.hf_token_buf = prev;
                        }
                    }
                }
                if ui
                    .selectable_label(
                        false,
                        egui::RichText::new(i18n::t("怎么获取"))
                            .color(link_col)
                            .size(11.5),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(i18n::t(
                        "HuggingFace → Settings → Access Tokens → Create new token（Read 权限即可）",
                    ))
                    .clicked()
                {
                    open_in_browser("https://huggingface.co/settings/tokens");
                }
            });

            // ---- 下载代理：引擎更新走 PowerShell 下载，给它一个代理出口 ----
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(egui::RichText::new(i18n::t("下载代理")).strong());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "留空 = 直连；填 http://127.0.0.1:7890 这类地址，llama.cpp / Strata 的下载会走它",
                    ))
                    .weak()
                    .size(11.0),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            if self.config.proxy != self.proxy_synced {
                self.proxy_buf = self.config.proxy.clone();
                self.proxy_synced = self.config.proxy.clone();
            }
            let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
            let mut commit_proxy = false;
            let mut proxy_save_btn = false;
            let mut run_proxy_test = false;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("代理：")).weak());
                let pw = (ui.available_width() - 160.0)
                    .clamp(120.0, 320.0)
                    .min((ui.available_width() - 8.0).max(80.0));
                let resp = ui.add_sized(
                    [pw, 24.0],
                    egui::TextEdit::singleline(&mut self.proxy_buf)
                        .hint_text("http://127.0.0.1:7890"),
                );
                let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
                if resp.lost_focus() || (resp.has_focus() && enter_pressed) {
                    commit_proxy = true;
                    if enter_pressed {
                        proxy_save_btn = true;
                    }
                }
                if theme::small_soft_accent_button(
                    ui,
                    egui_phosphor::regular::FLOPPY_DISK,
                    i18n::t("保存"),
                )
                .clicked()
                {
                    commit_proxy = true;
                    proxy_save_btn = true;
                }
                if ui
                    .add_enabled_ui(!bg_busy, |ui| {
                        theme::small_icon_button(
                            ui,
                            egui_phosphor::regular::PLUG,
                            i18n::t("测试"),
                            false,
                        )
                    })
                    .inner
                    .on_disabled_hover_text(i18n::t("后台网络操作进行中，请稍候…"))
                    .clicked()
                {
                    commit_proxy = true;
                    run_proxy_test = true;
                }
                if (!self.proxy_buf.trim().is_empty() || !self.config.proxy.is_empty())
                    && theme::small_icon_button(
                        ui,
                        egui_phosphor::regular::X,
                        i18n::t("清除"),
                        false,
                    )
                    .clicked()
                {
                    self.proxy_buf.clear();
                    commit_proxy = true;
                    proxy_save_btn = true;
                }
                if bg_busy {
                    ui.spinner();
                }
                let px_s = self.proxy_buf.trim();
                if !px_s.is_empty() && !config::is_valid_proxy_url(px_s) {
                    ui.colored_label(err_col, i18n::t("代理地址格式无效"));
                }
            });
            let mut proxy_saved_ok = true;
            if commit_proxy {
                let v: String = self
                    .proxy_buf
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                let proxy_valid = v.is_empty() || config::is_valid_proxy_url(&v);
                if !proxy_valid {
                    proxy_saved_ok = false;
                    self.proxy_buf = self.config.proxy.clone();
                    self.set_msg(
                        i18n::t("代理地址格式无效（示例：http://127.0.0.1:7890）"),
                        true,
                    );
                } else {
                    self.proxy_buf = v.clone();
                    if v != self.config.proxy {
                        let prev = self.config.proxy.clone();
                        self.config.proxy = v.clone();
                        self.proxy_synced = v.clone();
                        engine::set_proxy(&v);
                        proxy_saved_ok = self.save_config();
                        if !proxy_saved_ok {
                            self.config.proxy = prev.clone();
                            self.proxy_buf = prev.clone();
                            self.proxy_synced = prev;
                            engine::set_proxy(&self.config.proxy);
                        }
                    }
                    if proxy_saved_ok && proxy_save_btn && !run_proxy_test {
                        self.set_msg(
                            if self.config.proxy.is_empty() {
                                i18n::t("已清除代理（恢复直连）")
                            } else {
                                i18n::t("代理已保存")
                            },
                            false,
                        );
                    }
                }
            }
            if run_proxy_test && proxy_saved_ok {
                let p = self.config.proxy.clone();
                if self.spawn_bg_ui(ui.ctx(), move || {
                    let (ok, msg) = system::test_proxy(&p);
                    BgUiResult::Toast { msg, err: !ok }
                }) {
                    self.set_msg(i18n::t("正在测试代理连接…"), false);
                }
            }
        });
    }
}
