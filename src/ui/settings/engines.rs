//! 设置页：引擎管理（llama.cpp、Strata、目录与版本管理）。

use crate::*;
use super::{invalidate_strata_engine_exe_cache, strata_engine_exe_cached};
use egui_phosphor::regular as icons;

impl App {
    /// 设置 · 引擎：数据目录、ComfyUI 界面、程序路径、出图目录、Strata、一键更新。
    pub(super) fn settings_engines(&mut self, ui: &mut egui::Ui) {
        let dark = ui.visuals().dark_mode;
        let ok_col = theme::readable_accent(theme::OK, dark);
        let warn_col = theme::readable_accent(theme::WARN, dark);
        let err_col = theme::readable_accent(theme::ERR, dark);
        let engine_job_running = self.engine_job.running;
        let eng_mut_busy = self.engine_action_busy()
            || self.tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.strata_tune_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.ab_bench_busy.load(std::sync::atomic::Ordering::SeqCst)
            || self.bench_running;
        ui.label(egui::RichText::new(i18n::t("数据目录")).strong());
        let data_dir = script::scripts_dir();
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(data_dir.display().to_string())
                        .weak()
                        .size(12.0),
                )
                .wrap(),
            );
            if theme::small_icon_button(ui, icons::ARROW_SQUARE_OUT, i18n::t("打开"), false)
                .clicked()
            {
                match script::open_folder(&data_dir.display().to_string()) {
                    Ok(m) => self.set_msg(m, false),
                    Err(e) => self.set_msg(e, true),
                }
            }
        });
        ui.label(
            egui::RichText::new(i18n::t("绿色软件：脚本、models.json、config.json 都放在 exe 旁边，整个文件夹拷走即可搬家"))
                .weak()
                .size(11.0),
        );
        ui.add_space(10.0);
        // —— ComfyUI 界面 ——
        ui.label(egui::RichText::new(i18n::t("ComfyUI 界面")).strong());
        let mut pure = self.config.comfy_pure;
        if ui
            .checkbox(&mut pure, i18n::t("纯净模式：不加载会接管整个网页界面的插件"))
            .changed()
        {
            let prev = self.config.comfy_pure;
            self.config.comfy_pure = pure;
            if self.save_config() {
                self.sync_path_env_files();
                self.set_msg(
                    if pure {
                        i18n::t("已开启纯净模式：从启动器起的 ComfyUI 是原版界面（其他自定义节点照常加载）")
                    } else {
                        i18n::t("已关闭纯净模式：ComfyUI 会加载全部插件，装过网页接管类插件的话首页会被它接管")
                    },
                    false,
                );
            } else {
                self.config.comfy_pure = prev;
            }
        }
        ui.label(
            egui::RichText::new(i18n::t("用第三方启动器打开时不受这里影响，仍走它自己的界面"))
                .weak()
                .size(11.0),
        );
        ui.add_space(10.0);

        ui.label(egui::RichText::new(i18n::t("程序路径")).strong());
        ui.label(
            egui::RichText::new(i18n::t("可指定各推理程序的目录，选根目录会自动识别 bin 子目录；llama.cpp 留空则跟随 D:\\llama\\current.txt 里的版本")).weak(),
        );
        ui.add_space(8.0);

        // llama.cpp / sd.cpp / ComfyUI 版本：路径变化时在后台线程探测，绝不阻塞 UI 主线程。
        let llama_dir_now = script::llama_dir_resolved(&self.config.llama_path);
        let need_llama = !llama_dir_now.is_empty()
            && !matches!(&self.llama_ver, Some((p, _)) if p == &llama_dir_now);
        let need_sd = !self.config.sd_path.is_empty()
            && !matches!(&self.sd_ver, Some((p, _)) if p == &self.config.sd_path);
        let need_comfy = !self.config.comfy_path.is_empty()
            && !matches!(&self.comfy_ver, Some((p, _)) if p == &self.config.comfy_path);
        if (need_llama || need_sd || need_comfy)
            && !self
                .ver_probe_busy
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let llama_p = if need_llama { Some(llama_dir_now.clone()) } else { None };
            let sd_p = if need_sd { Some(self.config.sd_path.clone()) } else { None };
            let comfy_p = if need_comfy { Some(self.config.comfy_path.clone()) } else { None };
            let busy = self.ver_probe_busy.clone();
            let results = self.bg_ui_results.clone();
            let ctx2 = ui.ctx().clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(busy);
                let mut batch = Vec::new();
                if let Some(p) = llama_p {
                    let v = script::llama_version(&p);
                    batch.push(BgUiResult::EngineVer { kind: 0, path: p, ver: v });
                }
                if let Some(p) = sd_p {
                    let v = system::sd_version(&p);
                    batch.push(BgUiResult::EngineVer { kind: 1, path: p, ver: v });
                }
                if let Some(p) = comfy_p {
                    let v = system::comfyui_version(&p);
                    batch.push(BgUiResult::EngineVer { kind: 2, path: p, ver: v });
                }
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .extend(batch);
                ctx2.request_repaint();
            });
        }
        let llama_ver = match &self.llama_ver {
            Some((p, v)) if p == &llama_dir_now => v.clone(),
            _ => String::new(),
        };
        let sd_ver = match &self.sd_ver {
            Some((p, v)) if p == &self.config.sd_path => v.clone(),
            _ => String::new(),
        };
        let comfy_ver = match &self.comfy_ver {
            Some((p, v)) if p == &self.config.comfy_path => v.clone(),
            _ => String::new(),
        };

        // 三个路径选择行（llama / sd / comfy）
        let mut actions: Vec<(usize, bool, bool)> = Vec::new(); // (索引, 选择, 清除)
        // 0=llama, 1=sd, 2=comfy
        let mut path_rows: Vec<(String, String, &mut String)> = vec![
            ("llama.cpp".to_string(), i18n::t("含 llama-server 的目录").to_string(), &mut self.config.llama_path),
            ("sd.cpp".to_string(), i18n::t("含 sd-server 的目录").to_string(), &mut self.config.sd_path),
            ("ComfyUI".to_string(), i18n::t("ComfyUI 工作目录").to_string(), &mut self.config.comfy_path),
        ];

        let mut out_open = false;
        let picking = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        for (i, (_label, _hint, path)) in path_rows.iter_mut().enumerate() {
            ui.separator();
            let name = match i {
                0 => "llama.cpp",
                1 => "sd.cpp",
                _ => "ComfyUI",
            };
            let hint = match i {
                0 => i18n::t("含 llama-server 的目录"),
                1 => i18n::t("含 sd-server 的目录"),
                _ => i18n::t("ComfyUI 工作目录"),
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(name).strong());
                ui.label(egui::RichText::new(hint).weak());
            });

            let cur = if path.is_empty() {
                i18n::t("（未指定，用默认值）").to_string()
            } else {
                path.clone()
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("  路径：")).weak());
                ui.add(egui::Label::new(egui::RichText::new(&cur).monospace()).wrap());
            });

            // 三个程序都显示版本号
            let cur_ver = match i {
                0 => llama_ver.clone(),
                1 => sd_ver.clone(),
                _ => comfy_ver.clone(),
            };
            let probed = match i {
                0 => !need_llama,
                1 => !need_sd,
                _ => !need_comfy,
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("  版本：")).weak());
                if !cur_ver.is_empty() {
                    ui.label(egui::RichText::new(&cur_ver).color(ok_col));
                } else if path.is_empty() {
                    ui.label(egui::RichText::new(i18n::t("选择文件夹后自动检测")).weak());
                } else if !probed {
                    ui.label(egui::RichText::new(i18n::t("检测中…")).weak());
                } else {
                    let hint = match i {
                        0 => {
                            if cfg!(target_os = "windows") {
                                i18n::t("⚠ 该目录下没找到 llama-server.exe（会向下找两层）")
                            } else {
                                i18n::t("⚠ 该目录下没找到 llama-server（会向下找两层）")
                            }
                        }
                        1 => i18n::t("⚠ 该目录下没找到 sd-server / sd"),
                        _ => i18n::t("⚠ 该目录下没找到 comfyui_version.py"),
                    };
                    ui.label(egui::RichText::new(hint).color(warn_col));
                }
            });

            let mut pick = false;
            let mut clear = false;
            let path_locked = picking || engine_job_running || eng_mut_busy;
            ui.horizontal_wrapped(|ui| {
                if theme::small_soft_accent_button_enabled(
                    ui,
                    !path_locked,
                    icons::FOLDER_OPEN,
                    i18n::t("选择文件夹"),
                )
                .on_disabled_hover_text(i18n::t("当前有引擎更新、调优或启停任务进行中，请稍候"))
                .clicked()
                {
                    pick = true;
                }
                if !path.is_empty()
                    && theme::small_icon_button_enabled(
                        ui,
                        !engine_job_running && !eng_mut_busy,
                        icons::X,
                        i18n::t("清除"),
                        false,
                    )
                    .on_disabled_hover_text(i18n::t("当前有引擎更新、调优或启停任务进行中，请稍候"))
                    .clicked()
                {
                    clear = true;
                }
            });
            actions.push((i, pick, clear));
        }


        // ---- 出图目录（可自定义；留空就用 ComfyUI 自己的 output）----
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("出图目录")).strong());
            ui.label(
                egui::RichText::new(i18n::t("ComfyUI 生成的图片放这里；留空 = 用 ComfyUI 自带的 output"))
                    .weak(),
            );
        });
        let resolved_out = script::resolve_output_dir(&self.config.comfy_path, &self.config.output_path);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("  当前：")).weak());
            if resolved_out.is_empty() {
                ui.label(egui::RichText::new(i18n::t("（先设置 ComfyUI 目录）")).weak());
            } else {
                ui.add(egui::Label::new(egui::RichText::new(&resolved_out).monospace()).wrap());
            }
            if !resolved_out.is_empty()
                && theme::small_icon_button(ui, icons::ARROW_SQUARE_OUT, i18n::t("打开"), false)
                    .clicked()
            {
                out_open = true;
            }
        });
        if self.config.output_path != self.output_path_synced {
            self.output_path_buf = self.config.output_path.clone();
            self.output_path_synced = self.config.output_path.clone();
        }
        {
            let mut do_save = false;
            let mut do_pick = false;
            let mut do_clear = false;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("  自定义：")).weak());
                let w = (ui.available_width() - 220.0)
                    .clamp(120.0, 520.0)
                    .min(ui.available_width().max(80.0));
                let resp = ui.add_sized([w, 24.0], egui::TextEdit::singleline(&mut self.output_path_buf));
                if (resp.lost_focus() || resp.has_focus())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                {
                    do_save = true;
                }
                if theme::small_soft_accent_button(ui, icons::FLOPPY_DISK, i18n::t("保存")).clicked() {
                    do_save = true;
                }
                if theme::small_icon_button_enabled(
                    ui,
                    !picking,
                    icons::FOLDER_OPEN,
                    i18n::t("选择"),
                    false,
                )
                .clicked()
                {
                    do_pick = true;
                }
                if !self.output_path_buf.trim().is_empty()
                    && theme::small_icon_button(ui, icons::X, i18n::t("清除"), false).clicked()
                {
                    do_clear = true;
                }
            });
            if do_pick {
                self.spawn_picker(ui.ctx(), || BgUiResult::PickedDir {
                    slot: 3,
                    dir: pick_directory(),
                });
            }
            if do_clear {
                self.output_path_buf.clear();
                do_save = true;
            }
            if do_save {
                let prev = self.config.output_path.clone();
                let v: String = self
                    .output_path_buf
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                self.config.output_path = v.clone();
                if self.save_config() {
                    self.output_path_buf = v.clone();
                    self.output_path_synced = v;
                    let now = script::resolve_output_dir(&self.config.comfy_path, &self.config.output_path);
                    let msg = if now.is_empty() {
                        i18n::t("已清除，恢复默认值").to_string()
                    } else {
                        crate::tf!("出图目录已保存：{}", now)
                    };
                    self.set_msg(msg, false);
                } else {
                    self.config.output_path = prev.clone();
                    self.output_path_buf = prev.clone();
                    self.output_path_synced = prev;
                }
            }
        }
        if out_open {
            let d = script::resolve_output_dir(&self.config.comfy_path, &self.config.output_path);
            match script::open_folder(&d) {
                Ok(m) => self.set_msg(m, false),
                Err(e) => self.set_msg(e, true),
            }
        }

        // 处理动作（在借用结束后）
        for (i, pick, clear) in actions {
            if clear {
                let prev = match i {
                    0 => std::mem::take(&mut self.config.llama_path),
                    1 => std::mem::take(&mut self.config.sd_path),
                    _ => std::mem::take(&mut self.config.comfy_path),
                };
                if self.save_config() {
                    match i {
                        0 => self.llama_ver = None,
                        1 => self.sd_ver = None,
                        _ => self.comfy_ver = None,
                    }
                    self.sync_path_env_files();
                    self.set_msg(i18n::t("已清除，恢复默认值"), false);
                } else {
                    match i {
                        0 => self.config.llama_path = prev,
                        1 => self.config.sd_path = prev,
                        _ => self.config.comfy_path = prev,
                    }
                }
            } else if pick {
                let slot = i as u8;
                self.spawn_picker(ui.ctx(), move || BgUiResult::PickedDir {
                    slot,
                    dir: pick_directory(),
                });
            }
        }

        ui.add_space(12.0);
        ui.separator();

        // ---- Strata 引擎：按引擎分开列出 ----
        // Strata 按模型架构分引擎：Qwen 及其他模型一套，inkling2 另一套，
        // 版本号各自独立（本机 0.1.70 vs 0.1.71），只报一个会让人以为另一个丢了。
        ui.label(egui::RichText::new(i18n::t("Strata 引擎")).strong());
        ui.label(
            egui::RichText::new(i18n::t("Strata 按模型架构分引擎，版本号各自独立，这里分开列出"))
                .weak(),
        );
        ui.add_space(4.0);

        self.ensure_strata_probe(ui.ctx());
        let strata_info = self
            .strata_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default();
        let probing = self.strata_busy.load(std::sync::atomic::Ordering::SeqCst);

        // 首次进来：后台扫一遍引擎目录（加并发守卫，避免扫描完成前每帧狂起线程）
        if self
            .strata_engines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
            && !self
                .strata_engines_busy
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let slot = self.strata_engines.clone();
            let busy = self.strata_engines_busy.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(busy);
                let list = system::list_strata_engines();
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
                ctx.request_repaint();
            });
        }
        let engines = self
            .strata_engines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default();

        // 引擎列表头：刷新按钮（下载了新引擎后不用重启就能识别）
        let mut rescan = false;
        let scanning_engines = self
            .strata_engines_busy
            .load(std::sync::atomic::Ordering::SeqCst);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(i18n::t("已安装引擎"))
                    .strong()
                    .size(FONT_TITLE_S),
            );
            if ui
                .add_enabled_ui(!scanning_engines, |ui| {
                    theme::ghost_icon_button(ui, icons::ARROWS_CLOCKWISE, "")
                })
                .inner
                .on_hover_text(i18n::t("重新扫描引擎目录"))
                .clicked()
            {
                rescan = true;
            }
            ui.label(
                egui::RichText::new(crate::tf!("{} 个", engines.len()))
                    .weak()
                    .size(FONT_HINT),
            );
        });
        if rescan
            && !self
                .strata_engines_busy
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            *self.strata_archs_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            self.router_strata_synced = false;
            system::invalidate_strata_archs_cache();
            invalidate_strata_engine_exe_cache();
            let slot = self.strata_engines.clone();
            let strata_slot = self.strata_slot.clone();
            let hint = if self.config.strata_path.is_empty() {
                None
            } else {
                Some(self.config.strata_path.clone())
            };
            let busy = self.strata_engines_busy.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(busy);
                let list = system::list_strata_engines();
                let info = system::StrataInfo::probe_with_hint(hint.as_deref());
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
                *strata_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(info);
                ctx.request_repaint();
            });
        }

        if engines.is_empty() {
            let (text, color) = if probing || scanning_engines {
                (i18n::t("检测中…").to_string(), ui.visuals().weak_text_color())
            } else {
                (i18n::t("未检测到 Strata 引擎").to_string(), warn_col)
            };
            ui.label(egui::RichText::new(text).color(color).size(FONT_BODY));
        } else {
            let fam_color = theme::readable_accent(egui::Color32::from_rgb(139, 157, 255), dark);
            let has_primary = engines.iter().any(|e| e.is_primary());
            let has_standalone_q4 = engines.iter().any(script::engine_has_standalone_q4_lite);
            for e in engines.iter() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(12.0);
                    let fam_display = if e.is_primary() {
                        if has_standalone_q4 {
                            i18n::t("Qwen3.8 / Qwen3.6 主引擎").to_string()
                        } else {
                            i18n::t("Strata 统一主引擎（含 Qwen4 / Qwen3.8 / Qwen3.6）").to_string()
                        }
                    } else {
                        e.family.clone()
                    };
                    ui.label(
                        egui::RichText::new(fam_display)
                            .color(fam_color)
                            .strong()
                            .size(FONT_TITLE_S),
                    );
                    if e.is_primary() && !has_standalone_q4 {
                        theme::chip(ui, i18n::t("已合并 Qwen4"), ok_col);
                    }
                    if e.shape == "q4_lite" {
                        if script::engine_has_standalone_q4_lite(e) {
                            theme::chip(ui, i18n::t("旧版独立二进制"), warn_col);
                        } else {
                            theme::chip(ui, i18n::t("q4_lite 包 · strata"), ok_col);
                        }
                    }
                    if e.shape == "hy4"
                        && e.programs.iter().any(|p| {
                            let pl = p.to_ascii_lowercase();
                            pl == "strata-hy4" || pl == "strata-hy4.exe"
                        })
                        && e.programs.iter().any(|p| {
                            let pl = p.to_ascii_lowercase();
                            pl == "strata-hy4-gguf" || pl == "strata-hy4-gguf.exe"
                        })
                    {
                        theme::chip(ui, i18n::t("双引擎 · SQ + GGUF"), ok_col);
                    }
                    if !e.component_id.is_empty() {
                        theme::chip(ui, &e.component_id, ui.visuals().weak_text_color());
                    }
                    if !e.backend.is_empty() {
                        theme::chip(
                            ui,
                            &e.backend,
                            theme::readable_accent(egui::Color32::from_rgb(120, 170, 255), dark),
                        );
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(22.0);
                    ui.label(
                        egui::RichText::new(&e.version)
                            .color(ok_col)
                            .size(FONT_BODY),
                    );
                    ui.label(egui::RichText::new(&e.variant).weak().size(FONT_BODY));
                    if e.is_primary() {
                        ui.label(
                            egui::RichText::new(i18n::t("默认引擎"))
                                .weak()
                                .size(FONT_HINT),
                        );
                    }
                    if e.programs.len() > 1 {
                        ui.label(
                            egui::RichText::new(format!("({})", e.programs.join(" + ")))
                                .weak()
                                .size(FONT_HINT),
                        );
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(22.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&e.path)
                                .monospace()
                                .size(FONT_PATH)
                                .color(ui.visuals().weak_text_color()),
                        )
                        .wrap(),
                    );
                });
                ui.add_space(5.0);
            }
            if has_primary || has_standalone_q4 {
                let merge_note = if has_standalone_q4 {
                    i18n::t("检测到旧版 strata-q4-lite 独立二进制（遗留安装文件）；Strata 0.2.34+ 已移除该二进制与 STRATA_QWEN4_ON_MAIN，Qwen4 改用新版 strata（仍通过 component:strata-q4-lite 形状包分发），相关配置会自动迁移。")
                } else {
                    i18n::t("Strata 0.2.34+ 已移除旧独立 strata-q4-lite 二进制与 STRATA_QWEN4_ON_MAIN（0.2.45+ 文档已正式标注 retired），但 Qwen4 仍通过 component:strata-q4-lite 形状包分发新版 strata.exe；配置中会保留 component:strata-q4-lite，避免误降级到旧版 components/engine。NemoChonk-Nano-95B-A7B 使用专用分引擎 strata-nemochonk。")
                };
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.add(egui::Label::new(egui::RichText::new(merge_note).weak().size(FONT_HINT)).wrap());
                });
            }
            // 给后续下载的引擎留位置：说明目录规则
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(
                            "新引擎装进 components/engine、components/shapes/<系列>/engine（如 nemochonk / inkling2 / hy4 / ling32）或 engine-dsv41 后，点 ↻ 即可识别",
                        ))
                        .weak()
                        .size(FONT_HINT),
                    )
                    .wrap(),
                );
            });
        }

        ui.add_space(6.0);
        let mut do_check_latest = false;
        let checking = self
            .strata_busy
            .load(std::sync::atomic::Ordering::SeqCst);
        ui.horizontal_wrapped(|ui| {
            if theme::small_soft_accent_button_enabled(
                ui,
                !checking,
                icons::ARROWS_CLOCKWISE,
                i18n::t("检测最新版"),
            )
            .clicked()
            {
                do_check_latest = true;
            }
            if checking {
                ui.spinner();
                ui.label(
                    egui::RichText::new(i18n::t("查询 Strata 官方 feed…"))
                        .weak()
                        .size(11.5),
                );
            }
            if let Some(info) = self
                .strata_latest
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                ui.label(
                    egui::RichText::new(crate::tf!("经由 {}", info.via))
                        .weak()
                        .size(11.0),
                );
            }
        });

        if do_check_latest && !self.strata_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
            // 走 strata 自己的签名 feed 要起子进程，同样丢后台
            let slot = self.strata_slot.clone();
            let latest_slot = self.strata_latest.clone();
            let busy = self.strata_busy.clone();
            let hint = if self.config.strata_path.is_empty() {
                None
            } else {
                Some(self.config.strata_path.clone())
            };
            let token = if self.config.github_token.trim().is_empty() {
                None
            } else {
                Some(self.config.github_token.clone())
            };
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(busy);
                let info = system::StrataInfo::probe_with_hint(hint.as_deref());
                let latest = system::check_strata_latest(token.as_deref(), hint.as_deref());
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(info);
                *latest_slot.lock().unwrap_or_else(|e| e.into_inner()) = latest;
                ctx.request_repaint();
            });
        }

        if let Some(latest) = self
            .strata_latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            ui.add_space(2.0);
            let blue = theme::readable_accent(egui::Color32::from_rgb(120, 170, 255), dark);
            let amber = warn_col;
            let green = ok_col;
            if !latest.engine_installed.is_empty() || !latest.engine_offered.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    [86.0, 18.0],
                    egui::Label::new(egui::RichText::new(i18n::t("引擎")).weak().size(12.0)),
                );
                ui.label(
                    egui::RichText::new(&latest.engine_installed)
                        .strong()
                        .size(FONT_BODY),
                );
                ui.label(egui::RichText::new("→").weak().size(FONT_BODY));
                if latest.engine_offered.trim().is_empty() {
                    ui.label(
                        egui::RichText::new(i18n::t("（暂不可用）"))
                            .color(ui.visuals().weak_text_color())
                            .size(FONT_HINT),
                    );
                } else if latest.engine_outdated() {
                    ui.label(
                        egui::RichText::new(&latest.engine_offered)
                            .color(amber)
                            .strong()
                            .size(FONT_BODY),
                    );
                    ui.label(
                        egui::RichText::new(i18n::t("（有更新）"))
                            .color(amber)
                            .size(FONT_HINT),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(&latest.engine_offered)
                            .color(green)
                            .strong()
                            .size(FONT_BODY),
                    );
                    ui.label(
                        egui::RichText::new(i18n::t("（已是最新）"))
                            .color(green)
                            .size(FONT_HINT),
                    );
                }
            });
            }
            for se in &latest.shape_engines {
                let label = if !se.title.trim().is_empty() {
                    se.title.clone()
                } else {
                    system::strata_shape_display_name(&se.shape)
                };
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [130.0, 18.0],
                        egui::Label::new(egui::RichText::new(label).weak().size(11.5)).wrap(),
                    );
                    let ins_empty = se.installed.trim().is_empty();
                    let ins = if ins_empty {
                        i18n::t("未安装")
                    } else {
                        se.installed.as_str()
                    };
                    ui.label(egui::RichText::new(ins).strong().size(FONT_BODY));
                    ui.label(egui::RichText::new("→").weak().size(FONT_BODY));
                    let status_low = se.status.trim().to_ascii_lowercase();
                    let non_installable = !status_low.is_empty()
                        && !matches!(
                            status_low.as_str(),
                            "available" | "update-available" | "current" | "installed"
                        );
                    if se.offered.trim().is_empty() || non_installable {
                        let note_low = se.note.to_ascii_lowercase();
                        let is_withdrawn = status_low == "withdrawn" || note_low.contains("withdrawn");
                        let is_rollback = note_low.contains("rolled back") || note_low.contains("rollback");
                        let is_warn = is_withdrawn || is_rollback;
                        let badge = if is_withdrawn {
                            i18n::t("（已撤回）")
                        } else if is_rollback {
                            i18n::t("（等待新版）")
                        } else {
                            i18n::t("（暂不可用）")
                        };
                        let resp = ui.label(
                            egui::RichText::new(badge)
                                .color(if is_warn { amber } else { ui.visuals().weak_text_color() })
                                .size(FONT_HINT),
                        );
                        if !se.note.trim().is_empty() {
                            resp.on_hover_text(se.note.trim());
                        }
                    } else if ins_empty {
                        let resp = ui.label(
                            egui::RichText::new(&se.offered)
                                .color(blue)
                                .strong()
                                .size(FONT_BODY),
                        );
                        if !se.note.trim().is_empty() {
                            resp.on_hover_text(se.note.trim());
                        }
                        ui.label(
                            egui::RichText::new(i18n::t("（可安装）"))
                                .color(blue)
                                .size(FONT_HINT),
                        );
                    } else if se.outdated() {
                        let resp = ui.label(
                            egui::RichText::new(&se.offered)
                                .color(amber)
                                .strong()
                                .size(FONT_BODY),
                        );
                        if !se.note.trim().is_empty() {
                            resp.on_hover_text(se.note.trim());
                        }
                        ui.label(
                            egui::RichText::new(i18n::t("（有更新）"))
                                .color(amber)
                                .size(FONT_HINT),
                        );
                    } else {
                        let resp = ui.label(
                            egui::RichText::new(&se.offered)
                                .color(green)
                                .strong()
                                .size(FONT_BODY),
                        );
                        if !se.note.trim().is_empty() {
                            resp.on_hover_text(se.note.trim());
                        }
                        ui.label(
                            egui::RichText::new(i18n::t("（已是最新）"))
                                .color(green)
                                .size(FONT_HINT),
                        );
                    }
                });
            }
            if !latest.control_installed.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [86.0, 18.0],
                        egui::Label::new(egui::RichText::new("Control").weak().size(12.0)),
                    );
                    ui.label(
                        egui::RichText::new(&latest.control_installed)
                            .strong()
                            .size(FONT_BODY),
                    );
                    ui.label(egui::RichText::new("→").weak().size(FONT_BODY));
                    if latest.control_outdated() {
                        ui.label(
                            egui::RichText::new(&latest.control_offered)
                                .color(amber)
                                .strong()
                                .size(FONT_BODY),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(&latest.control_offered)
                                .color(green)
                                .strong()
                                .size(FONT_BODY),
                        );
                    }
                });
            }
            if !latest.app_offered.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [86.0, 18.0],
                        egui::Label::new(
                            egui::RichText::new(i18n::t("桌面 App")).weak().size(12.0),
                        ),
                    );
                    ui.label(egui::RichText::new(&latest.app_offered).color(blue).strong());
                    if theme::small_icon_button(
                        ui,
                        icons::ARROW_SQUARE_OUT,
                        i18n::t("前往下载页面"),
                        false,
                    )
                    .clicked()
                    {
                        open_in_browser("https://github.com/Niko1221/Strata/releases/latest");
                    }
                });
            }
            if latest.feed_sequence > 0 {
                ui.label(
                    egui::RichText::new(crate::tf!("签名 feed 序号 {}", latest.feed_sequence))
                        .weak()
                        .size(11.0),
                );
            }
        }

        // 路径显示（用户指定的优先，否则显示探测到的）
        let strata_cur = if !self.config.strata_path.is_empty() {
            self.config.strata_path.clone()
        } else if !strata_info.root.is_empty() {
            crate::tf!("{}（自动识别）", strata_info.root)
        } else {
            i18n::t("（未指定，也未检测到）").to_string()
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("  路径：")).weak());
            ui.add(egui::Label::new(egui::RichText::new(&strata_cur).monospace()).wrap());
        });

        let mut strata_pick = false;
        let mut strata_clear = false;
        ui.horizontal_wrapped(|ui| {
            if theme::small_soft_accent_button_enabled(
                ui,
                !picking && !engine_job_running && !eng_mut_busy,
                icons::FOLDER_OPEN,
                i18n::t("选择文件夹"),
            )
            .on_disabled_hover_text(i18n::t("当前有引擎更新、调优或启停任务进行中，请稍候"))
            .clicked()
            {
                strata_pick = true;
            }
            if !self.config.strata_path.is_empty()
                && theme::small_icon_button_enabled(
                    ui,
                    !engine_job_running && !eng_mut_busy,
                    icons::X,
                    i18n::t("清除"),
                    false,
                )
                .on_disabled_hover_text(i18n::t("当前有引擎更新、调优或启停任务进行中，请稍候"))
                .clicked()
            {
                strata_clear = true;
            }
        });


        if strata_clear {
            let prev = std::mem::take(&mut self.config.strata_path);
            if self.save_config() {
                *self.strata_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                *self.strata_engines.lock().unwrap_or_else(|e| e.into_inner()) = None;
                *self.strata_archs_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
                *self.strata_latest.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.router_strata_synced = false;
                system::set_strata_hint("");
                invalidate_strata_engine_exe_cache();
                script::invalidate_strata_config_match_cache();
                crate::ui::invalidate_matched_strata_cfg_cache();
                self.sync_router();
                self.sync_path_env_files();
                self.set_msg(i18n::t("已清除 Strata 路径，恢复自动识别"), false);
            } else {
                self.config.strata_path = prev;
            }
        } else if strata_pick {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedDir {
                slot: 4,
                dir: pick_directory(),
            });
        }

        // ---- 全局固定 Strata API Key ----
        ui.add_space(6.0);
        if self.config.strata_api_key != self.strata_api_key_cfg_synced {
            self.strata_api_key_cfg_buf = self.config.strata_api_key.clone();
            self.strata_api_key_cfg_synced = self.config.strata_api_key.clone();
        }
        let mut commit_strata_key = false;
        let mut clear_strata_key = false;
        let mut copy_strata_key = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("固定 API Key：")).weak());
            let kw = (ui.available_width() - 230.0)
                .clamp(120.0, 320.0)
                .min(ui.available_width().max(80.0));
            let resp = ui.add_sized(
                [kw, 22.0],
                egui::TextEdit::singleline(&mut self.strata_api_key_cfg_buf)
                    .password(!self.show_strata_api_key)
                    .hint_text(i18n::t("留空 = 按各模型/脚本默认；填了后所有 Strata 启动统一用此 Key")),
            );
            let sk_s = self.strata_api_key_cfg_buf.trim();
            if !sk_s.is_empty() && !script::valid_api_key(sk_s) {
                ui.colored_label(
                    theme::readable_accent(theme::ERR, ui.visuals().dark_mode),
                    i18n::t("API Key 格式无效"),
                );
            }
            let enter = (resp.lost_focus() || resp.has_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if theme::small_icon_button(
                ui,
                if self.show_strata_api_key {
                    icons::EYE_SLASH
                } else {
                    icons::EYE
                },
                if self.show_strata_api_key {
                    i18n::t("隐藏")
                } else {
                    i18n::t("显示")
                },
                false,
            )
            .clicked()
            {
                self.show_strata_api_key = !self.show_strata_api_key;
            }
            if theme::small_soft_accent_button(ui, icons::FLOPPY_DISK, i18n::t("保存")).clicked()
                || enter
            {
                commit_strata_key = true;
            }
            if !self.config.strata_api_key.trim().is_empty()
                && theme::small_icon_button(ui, icons::COPY, i18n::t("复制"), false).clicked()
            {
                copy_strata_key = true;
            }
            if (!self.strata_api_key_cfg_buf.trim().is_empty()
                || !self.config.strata_api_key.trim().is_empty())
                && theme::small_icon_button(ui, icons::X, i18n::t("清除"), false).clicked()
            {
                clear_strata_key = true;
            }
        });
        ui.label(
            egui::RichText::new(i18n::t(
                "固定后，所有 Strata 脚本、导入配置与模型库直启 Strata 服务均统一使用此 API Key",
            ))
            .weak()
            .size(FONT_HINT),
        );
        if copy_strata_key {
            let k = self.config.strata_api_key.trim().to_string();
            ui.ctx().copy_text(k);
            self.set_msg(i18n::t("已复制 Strata API Token"), false);
        }
        if clear_strata_key {
            self.strata_api_key_cfg_buf.clear();
            commit_strata_key = true;
        }
        if commit_strata_key {
            let v = self.strata_api_key_cfg_buf.trim().to_string();
            if !script::valid_api_key(&v) {
                self.strata_api_key_cfg_buf = self.config.strata_api_key.clone();
                self.set_msg(i18n::t("API Key 不能包含空格、引号或特殊符号"), true);
            } else {
                let prev = self.config.strata_api_key.clone();
                self.config.strata_api_key = v.clone();
                if self.save_config() {
                    self.strata_api_key_cfg_buf = v.clone();
                    self.strata_api_key_cfg_synced = v.clone();
                    script::set_strata_api_key(&v);
                    self.strata_probe_gen
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    self.strata_probe_at = None;
                    self.strata_probe_fails
                        .store(0, std::sync::atomic::Ordering::Relaxed);
                    if let Some(t) = self.active_strata_monitor_target() {
                        self.strata_stream.force_reconnect(&t.cache_key());
                    }
                    self.set_msg(
                        if v.is_empty() {
                            i18n::t("已清除全局 Strata API Key（恢复各模型默认设置）")
                        } else {
                            i18n::t("全局 Strata API Key 已保存（所有 Strata 启动将统一使用此 Key）")
                        },
                        false,
                    );
                } else {
                    self.config.strata_api_key = prev.clone();
                    self.strata_api_key_cfg_buf = prev.clone();
                    self.strata_api_key_cfg_synced = prev;
                }
            }
        }

        ui.add_space(10.0);
        // ---- 引擎：检查更新 / 下载安装到程序目录 ----
        let th = theme::Theme::from_ctx(ui.ctx());
        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("引擎")).strong());
        ui.label(
            egui::RichText::new(i18n::t(
                "本机没有、或想升级时，直接下到程序目录的 llamacpp\\latest（最多保留 3 个版本）/ strata\\，装完自动改指向。",
            ))
            .weak()
            .size(11.5),
        );
        ui.add_space(6.0);

        let job = self.engine_job.clone();
        let busy = job.running;
        let mut act_llama = false;
        let mut act_strata = false;
        let mut pick_llama = false;
        let mut pick_strata = false;
        let mut open_dir: Option<std::path::PathBuf> = None;

        if let Some((_, t)) = self.confirm_del_llama_ver {
            let timeout = std::time::Duration::from_secs(6);
            if t.elapsed() >= timeout {
                self.confirm_del_llama_ver = None;
            } else {
                ui.ctx()
                    .request_repaint_after(timeout.saturating_sub(t.elapsed()));
            }
        }
        if self
            .llama_versions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
            && !self
                .llama_versions_busy
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let slot = self.llama_versions.clone();
            let vbusy = self.llama_versions_busy.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(vbusy);
                let list = engine::list_llama_versions();
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
                ctx.request_repaint();
            });
        }
        let llama_vers = self
            .llama_versions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default();
        let scanning_llama_vers = self
            .llama_versions_busy
            .load(std::sync::atomic::Ordering::SeqCst);
        let llama_running_now = self.any_llama_active();

        let cur_llama = script::llama_dir_resolved(&self.config.llama_path);
        let cur_tag = engine::llama_tag_of_cached(&cur_llama);
        let llama_exe_name = if cfg!(target_os = "windows") {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        let cur_llama_has_bin = !cur_llama.is_empty()
            && file_exists_cached(
                &std::path::Path::new(&cur_llama)
                    .join(llama_exe_name)
                    .to_string_lossy(),
            );
        let mut switch_llama_ver: Option<engine::LlamaInstalledVersion> = None;
        let mut delete_llama_ver: Option<engine::LlamaInstalledVersion> = None;
        let mut rescan_llama_vers = false;
        let card_fill = if th.dark {
            egui::Color32::from_rgb(36, 39, 47)
        } else {
            egui::Color32::from_rgb(247, 248, 251)
        };
        let warn = warn_col;

        egui::Frame::none()
            .fill(card_fill)
            .stroke(egui::Stroke::new(1.0_f32, th.border))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("llama.cpp").size(13.5).strong());
                    if !cur_tag.is_empty() {
                        ui.label(egui::RichText::new(format!("v{}", cur_tag)).size(12.5));
                        ui.add(
                            egui::Label::new(egui::RichText::new(&cur_llama).weak().size(11.0))
                                .wrap(),
                        );
                    } else if cur_llama_has_bin {
                        ui.colored_label(ok_col, i18n::t("已就绪"));
                        ui.add(
                            egui::Label::new(egui::RichText::new(&cur_llama).weak().size(11.0))
                                .wrap(),
                        );
                    } else {
                        ui.colored_label(warn, i18n::t("未找到"));
                    }
                });
                let cur_cuda_rt_ok = if cfg!(target_os = "windows") && !cur_llama.is_empty() {
                    engine::llama_cuda_runtime_ok_cached(&cur_llama)
                } else {
                    true
                };
                if !cur_cuda_rt_ok {
                    ui.add_space(4.0);
                    ui.colored_label(
                        warn,
                        i18n::t("当前 CUDA 版 llama.cpp 缺少运行库 DLL（cublas64 / cudart64），运行将退回 CPU；点「检查并更新」可自动补齐"),
                    );
                }
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    let llama_hover = if cfg!(target_os = "windows") {
                        i18n::t("自动匹配本机显卡与 CUDA 版本，拉取最新 llama.cpp 及对应 CUDA 运行库（cudart），装到 llamacpp\\latest（旧版本自动轮转保留最多 3 份）")
                    } else {
                        i18n::t("自动匹配本机架构与 GPU（Metal / CUDA / ROCm / Vulkan / CPU），装到 llamacpp/latest 并保留最多 3 份历史版本")
                    };
                    if ui
                        .add_enabled_ui(!busy && !eng_mut_busy, |ui| {
                            theme::soft_accent_button_sized(ui, icons::CLOUD_ARROW_DOWN, i18n::t("检查并更新"), egui::vec2(124.0, 28.0))
                        })
                        .inner
                        .on_hover_text(llama_hover)
                        .on_disabled_hover_text(i18n::t("当前有引擎更新、调优或启停任务进行中，请稍候"))
                        .clicked()
                    {
                        act_llama = true;
                    }
                    if ui
                        .add_enabled_ui(!busy && !picking && !eng_mut_busy, |ui| {
                            theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("指定目录"), false)
                        })
                        .inner
                        .on_disabled_hover_text(i18n::t("当前有文件选择、引擎更新或启停任务进行中，请稍候"))
                        .clicked()
                    {
                        pick_llama = true;
                    }
                    if theme::small_icon_button(ui, icons::ARROW_SQUARE_OUT, i18n::t("打开目录"), false).clicked() {
                        open_dir = Some(engine::llama_root());
                    }
                });
                ui.add_space(6.0);
                let managed_cnt = llama_vers.iter().filter(|v| !v.is_legacy).count();
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(crate::tf!(
                            "已保存版本（{} / {}）",
                            managed_cnt.min(engine::MAX_LLAMA_VERSIONS),
                            engine::MAX_LLAMA_VERSIONS
                        ))
                        .strong()
                        .size(11.5),
                    );
                    if llama_vers.len() > managed_cnt {
                        ui.label(
                            egui::RichText::new(crate::tf!("+ {} 个旧目录", llama_vers.len() - managed_cnt))
                                .weak()
                                .size(11.0),
                        );
                    }
                    if ui
                        .add_enabled_ui(!scanning_llama_vers, |ui| {
                            theme::ghost_icon_button(ui, icons::ARROWS_CLOCKWISE, "")
                        })
                        .inner
                        .on_hover_text(i18n::t("重新扫描 llamacpp/ 版本列表"))
                        .clicked()
                    {
                        rescan_llama_vers = true;
                    }
                });
                if llama_vers.is_empty() {
                    ui.label(
                        egui::RichText::new(i18n::t("（llamacpp/ 目录暂无已安装版本；点「检查并更新」即可安装到 latest）"))
                            .weak()
                            .size(11.0),
                    );
                } else {
                    for ver in &llama_vers {
                        let active = !cur_llama.is_empty()
                            && script::paths_same_model(&ver.path.to_string_lossy(), &cur_llama);
                        let (slot_lbl, slot_col) = match ver.slot_name.as_str() {
                            "latest" => (
                                i18n::t("最新").to_string(),
                                theme::readable_accent(egui::Color32::from_rgb(80, 200, 120), dark),
                            ),
                            "prev-1" => (
                                i18n::t("上一版").to_string(),
                                theme::readable_accent(egui::Color32::from_rgb(120, 170, 255), dark),
                            ),
                            "prev-2" => (i18n::t("更早").to_string(), ui.visuals().weak_text_color()),
                            _ => (i18n::t("旧目录").to_string(), warn),
                        };
                        let ver_disp = if !ver.tag.is_empty() {
                            ver.tag.clone()
                        } else {
                            ver.slot_name.clone()
                        };
                        let sz_disp = fmt_bytes(ver.size_bytes);
                        let confirming = self
                            .confirm_del_llama_ver
                            .as_ref()
                            .is_some_and(|(p, _)| p == &ver.path);
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(6.0);
                            theme::chip(ui, &slot_lbl, slot_col);
                            ui.label(egui::RichText::new(&ver_disp).strong().size(12.0))
                                .on_hover_text(ver.path.display().to_string());
                            ui.label(
                                egui::RichText::new(format!("({})", sz_disp))
                                    .weak()
                                    .size(11.0),
                            );
                            if active {
                                theme::chip(
                                    ui,
                                    i18n::t("当前使用"),
                                    theme::readable_accent(egui::Color32::from_rgb(80, 200, 120), dark),
                                );
                            } else if ui
                                .add_enabled_ui(!busy && !eng_mut_busy, |ui| {
                                    theme::small_soft_accent_button(ui, icons::ARROWS_LEFT_RIGHT, i18n::t("切换"))
                                })
                                .inner
                                .on_disabled_hover_text(i18n::t("当前有引擎更新、调优或启停任务进行中，请稍候"))
                                .clicked()
                            {
                                switch_llama_ver = Some(ver.clone());
                            }
                            let del_disabled = busy
                                || eng_mut_busy
                                || self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst)
                                || llama_running_now;
                            let resp = ui
                                .add_enabled_ui(!del_disabled, |ui| {
                                    if confirming {
                                        ui.add(
                                            egui::Button::new(
                                                egui::RichText::new(i18n::t("确认删除?"))
                                                    .color(egui::Color32::WHITE)
                                                    .strong(),
                                            )
                                            .fill(theme::ERR)
                                            .rounding(egui::Rounding::same(6.0))
                                            .small(),
                                        )
                                    } else {
                                        theme::small_danger_button(
                                            ui,
                                            icons::TRASH,
                                            i18n::t("删除"),
                                        )
                                    }
                                })
                                .inner
                                .on_hover_text(ver.path.display().to_string())
                                .on_disabled_hover_text(if llama_running_now {
                                    i18n::t("当前有 llama.cpp 模型正在运行，请先停止后再删除")
                                } else {
                                    i18n::t("当前有引擎更新、调优或后台任务进行中，请稍候")
                                });
                            if resp.clicked() {
                                if confirming {
                                    delete_llama_ver = Some(ver.clone());
                                } else {
                                    self.confirm_del_llama_ver =
                                        Some((ver.path.clone(), std::time::Instant::now()));
                                }
                            }
                        });
                    }
                }
            });
        if rescan_llama_vers
            && !self
                .llama_versions_busy
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let slot = self.llama_versions.clone();
            let vbusy = self.llama_versions_busy.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(vbusy);
                let list = engine::list_llama_versions();
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
                ctx.request_repaint();
            });
        }
        if let Some(ver) = switch_llama_ver {
            if eng_mut_busy {
                self.set_msg(i18n::t("正在启动、切换、测速或调优中，请稍后再切换引擎版本"), true);
            } else {
                let pstr = ver.path.display().to_string();
                let label = if ver.tag.is_empty() {
                    ver.slot_name.clone()
                } else {
                    ver.tag.clone()
                };
                let prev = std::mem::replace(&mut self.config.llama_path, pstr);
                if self.save_config() {
                    self.llama_ver = None;
                    self.confirm_del_llama_ver = None;
                    self.sync_path_env_files();
                    self.set_msg(crate::tf!("已切换 llama.cpp 到 {}", label), false);
                } else {
                    self.config.llama_path = prev;
                }
            }
        }
        if let Some(ver) = delete_llama_ver {
            self.confirm_del_llama_ver = None;
            if self.any_llama_active() || eng_mut_busy {
                self.set_msg(i18n::t("请先停止正在运行的 llama.cpp 模型，再删除引擎版本"), true);
            } else if !self
                .bg_ui_busy
                .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                let was_active = !cur_llama.is_empty()
                    && script::paths_same_model(&ver.path.to_string_lossy(), &cur_llama);
                let fallback_path = if was_active {
                    llama_vers
                        .iter()
                        .find(|candidate| {
                            candidate.path.is_dir()
                                && !script::paths_same_model(
                                    &candidate.path.to_string_lossy(),
                                    &ver.path.to_string_lossy(),
                                )
                        })
                        .map(|candidate| candidate.path.display().to_string())
                } else {
                    None
                };
                let mut prev_llama_path: Option<String> = None;
                let mut fallback_llama_path: Option<String> = None;
                let path_committed = if was_active {
                    let prev_llama = self.config.llama_path.clone();
                    let next_llama = fallback_path.unwrap_or_default();
                    self.config.llama_path = next_llama.clone();
                    if self.save_config() {
                        self.llama_ver = None;
                        self.sync_path_env_files();
                        prev_llama_path = Some(prev_llama);
                        fallback_llama_path = Some(next_llama);
                        true
                    } else {
                        self.config.llama_path = prev_llama;
                        false
                    }
                } else {
                    true
                };
                if path_committed {
                    let label = if ver.tag.is_empty() {
                        ver.slot_name.clone()
                    } else {
                        ver.tag.clone()
                    };
                    let del_path = ver.path.clone();
                    let busy = self.bg_ui_busy.clone();
                    let results = self.bg_ui_results.clone();
                    let ctx2 = ui.ctx().clone();
                    self.set_msg(crate::tf!("正在后台删除 llama.cpp 版本 {}…", label), false);
                    std::thread::spawn(move || {
                        let _guard = proc::BusyGuard::new(busy);
                        let res = engine::delete_llama_version(&del_path)
                            .map(|()| engine::list_llama_versions());
                        results
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(BgUiResult::LlamaVersionDeleted {
                                label,
                                was_active,
                                prev_llama_path,
                                fallback_llama_path,
                                res,
                            });
                        ctx2.request_repaint();
                    });
                } else {
                    self.bg_ui_busy
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                }
            } else {
                self.set_msg(i18n::t("后台任务正在执行，请稍后再试"), true);
            }
        }

        ui.add_space(8.0);

        let cur_strata = self.config.strata_path.clone();
        let detected_strata_exe = strata_engine_exe_cached(ui.ctx());
        // 两套检测要对齐：既认 strata.cmd / components/engine/*/strata(.exe)，也认 probe 到的 strata_info.bin（覆盖 Linux/PATH）
        let strata_ok = engine::has_strata_cmd(&cur_strata)
            || detected_strata_exe.is_some()
            || !strata_info.bin.is_empty();
        egui::Frame::none()
            .fill(card_fill)
            .stroke(egui::Stroke::new(1.0_f32, th.border))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Strata").size(13.5).strong());
                    if strata_ok {
                        // 没手动指定路径时，显示实际找到的引擎本体，别显示空串
                        let shown = if cur_strata.trim().is_empty() {
                            detected_strata_exe
                                .clone()
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| strata_info.bin.clone())
                        } else {
                            cur_strata.clone()
                        };
                        ui.add(
                            egui::Label::new(egui::RichText::new(&shown).weak().size(11.0)).wrap(),
                        );
                    } else {
                        ui.colored_label(warn, i18n::t("未找到"));
                    }
                });
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    let strata_btn_label = if cfg!(target_os = "windows") {
                        i18n::t("下载并装到程序目录")
                    } else {
                        i18n::t("自动下载并安装")
                    };
                    let strata_btn_hover = if cfg!(target_os = "windows") {
                        i18n::t("下官方 setup.exe 并静默安装到 strata\\，校验 sha256")
                    } else {
                        i18n::t("运行 Strata 官方 install.sh 安装到 ~/.local/bin 与用户数据目录（支持 Linux 与 macOS Apple Silicon）")
                    };
                    if ui
                        .add_enabled_ui(!busy && !eng_mut_busy, |ui| {
                            theme::soft_accent_button_sized(ui, icons::CLOUD_ARROW_DOWN, strata_btn_label, egui::vec2(148.0, 28.0))
                        })
                        .inner
                        .on_hover_text(strata_btn_hover)
                        .on_disabled_hover_text(i18n::t("当前有引擎更新、调优或启停任务进行中，请稍候"))
                        .clicked()
                    {
                        act_strata = true;
                    }
                    if ui
                        .add_enabled_ui(!busy && !picking && !eng_mut_busy, |ui| {
                            theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("指定目录"), false)
                        })
                        .inner
                        .on_disabled_hover_text(i18n::t("当前有文件选择、引擎更新或启停任务进行中，请稍候"))
                        .clicked()
                    {
                        pick_strata = true;
                    }
                    if theme::small_icon_button(ui, icons::ARROW_SQUARE_OUT, i18n::t("打开目录"), false).clicked() {
                        open_dir = Some(engine::strata_root());
                    }
                });
            });

        if !job.phase.is_empty() {
            ui.add_space(8.0);
            let pct = if job.pct.is_finite() {
                job.pct.clamp(0.0, 100.0)
            } else {
                0.0
            };
            let text = if job.running {
                format!("{}  {:.0}%", job.phase, pct)
            } else {
                job.phase.clone()
            };
            ui.add(
                egui::ProgressBar::new(pct / 100.0)
                    .text(text)
                    .desired_width(ui.available_width().clamp(80.0, 380.0)),
            );
            if !job.detail.is_empty() {
                ui.add(egui::Label::new(egui::RichText::new(&job.detail).weak().size(11.0)).wrap());
            }
            if job.done {
                ui.horizontal_wrapped(|ui| {
                    if job.ok {
                        ui.colored_label(ok_col, crate::tf!("完成：{}", job.version));
                    } else {
                        ui.colored_label(err_col, i18n::t("失败"));
                    }
                    if theme::small_icon_button(ui, icons::X, i18n::t("清除"), false).clicked() {
                        engine::clear_job();
                        self.engine_job = engine::Job::default();
                    }
                });
            }
        }

        if act_llama {
            if self.any_llama_active() || eng_mut_busy {
                self.set_msg(i18n::t("请先停止正在运行的 llama.cpp 模型或等待调优/测速结束，再更新引擎"), true);
            } else {
                match engine::spawn_llama_update() {
                    Ok(_) => {
                        self.engine_applied = false;
                        self.engine_job = engine::Job {
                            running: true,
                            kind: "llama".to_string(),
                            phase: i18n::t("检测中…").to_string(),
                            ..Default::default()
                        };
                        self.engine_poll_at = std::time::Instant::now();
                        self.set_msg(i18n::t("已开始下载 llama.cpp，进度见下方"), false);
                    }
                    Err(e) => self.set_msg(crate::tf!("启动失败：{}", e), true),
                }
            }
        }
        if act_strata {
            if self.any_strata_active() || eng_mut_busy {
                self.set_msg(i18n::t("有 Strata 模型正在运行或加载中，请先停止后再更新引擎"), true);
            } else {
                match engine::spawn_strata_install() {
                    Ok(_) => {
                        self.engine_applied = false;
                        self.engine_job = engine::Job {
                            running: true,
                            kind: "strata".to_string(),
                            phase: i18n::t("检测中…").to_string(),
                            ..Default::default()
                        };
                        self.engine_poll_at = std::time::Instant::now();
                        self.set_msg(i18n::t("已开始下载 Strata 安装包，进度见下方"), false);
                    }
                    Err(e) => self.set_msg(crate::tf!("启动失败：{}", e), true),
                }
            }
        }
        if pick_llama {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedDir {
                slot: 5,
                dir: pick_directory(),
            });
        }
        if pick_strata {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedDir {
                slot: 6,
                dir: pick_directory(),
            });
        }
        if let Some(p) = open_dir {
            let _ = std::fs::create_dir_all(&p);
            match script::open_folder(&p.display().to_string()) {
                Ok(m) => self.set_msg(m, false),
                Err(e) => self.set_msg(e, true),
            }
        }

        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("说明")).weak());
        for tip in [
            i18n::t("· 选根目录时，llama.cpp 和 sd.cpp 会自动识别含可执行文件的子目录"),
            i18n::t("· ComfyUI 直接使用所选目录（不自动识别）"),
            i18n::t("· Strata 自动探测安装目录和版本号，也可手动指定"),
            i18n::t("· 留空则用脚本里写死的默认版本"),
            i18n::t("· 配置保存在项目根目录 config.json"),
        ] {
            ui.add(egui::Label::new(tip).wrap());
        }
    }

}
