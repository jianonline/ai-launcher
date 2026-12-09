//! 设置页：基本、引擎管理、网络、关于。

use crate::*;

impl App {
    pub(crate) fn settings_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button(i18n::t("← 返回")).clicked() {
                self.tab = Tab::Detail;
            }
            ui.label(egui::RichText::new(i18n::t("设置")).size(15.0).strong());
        });
        ui.add_space(8.0);

        // 左侧竖排导航 + 右侧内容区。分区只做视觉分组，设置项和以前完全一样，
        // 想找哪一项按「基本 / 引擎 / 网络 / 关于」四个语义块走就行。
        let sections: [(usize, &str); 4] = [
            (0, i18n::t("基本")),
            (1, i18n::t("引擎")),
            (2, i18n::t("网络")),
            (3, i18n::t("关于")),
        ];
        let mut picked: Option<usize> = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(126.0);
                ui.add_space(2.0);
                for (idx, label) in sections.iter() {
                    if theme::pill(ui, label, self.settings_section == *idx).clicked() {
                        picked = Some(*idx);
                    }
                    ui.add_space(3.0);
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(2.0);
                        match self.settings_section {
                            0 => self.settings_basic(ui),
                            1 => self.settings_engines(ui),
                            2 => self.settings_network(ui),
                            _ => self.settings_about(ui),
                        }
                    });
            });
        });
        if let Some(v) = picked {
            self.settings_section = v;
        }
    }

    /// 设置 · 基本：语言、主题、窗口置顶、字号。
    fn settings_basic(&mut self, ui: &mut egui::Ui) {
        // ---- 界面：语言 / 主题 ----
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("界面")).strong());
        ui.add_space(4.0);
        let mut lang_change: Option<String> = None;
        let mut theme_change: Option<String> = None;
        let cur_lang = i18n::current_code();
        let langs = i18n::available();
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{}：", i18n::t("语言")));
            for opt in &langs {
                if theme::pill(ui, &opt.label, cur_lang == opt.code).clicked() {
                    lang_change = Some(opt.code.clone());
                }
            }
            if ui
                .small_button(i18n::t("刷新"))
                .on_hover_text(i18n::t("重新扫描 lang 目录下的语言文件 (.json)"))
                .clicked()
            {
                i18n::reload_packs();
                if !i18n::set_by_code(&self.config.lang) {
                    self.config.lang = "zh".to_string();
                }
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(
                    i18n::t("模型启动器").to_string(),
                ));
                let ext_cnt = i18n::available().len().saturating_sub(1);
                self.set_msg(crate::tf!("已刷新语言列表（发现 {} 个外部语言文件）", ext_cnt), false);
            }
            if ui
                .small_button(i18n::t("语言目录"))
                .on_hover_text(i18n::lang_dir().display().to_string())
                .clicked()
            {
                let ld = i18n::lang_dir();
                let _ = std::fs::create_dir_all(&ld);
                match script::open_folder(&ld.display().to_string()) {
                    Ok(m) => self.set_msg(m, false),
                    Err(e) => self.set_msg(e, true),
                }
            }
        });
        ui.label(
            egui::RichText::new(i18n::t(
                "默认简体中文；将 <代码>.json（如 en.json、ja.json）放入 lang 目录后点刷新即可加载",
            ))
            .weak()
            .size(11.0),
        );
        let cur_theme = if self.config.theme.is_empty() {
            i18n::t("跟随系统")
        } else if self.config.theme == "light" {
            i18n::t("浅色")
        } else {
            i18n::t("深色")
        };
        ui.horizontal(|ui| {
            ui.label(format!("{}：", i18n::t("主题")));
            for key in ["", "light", "dark"] {
                let label = match key {
                    "" => i18n::t("跟随系统"),
                    "light" => i18n::t("浅色"),
                    _ => i18n::t("深色"),
                };
                if theme::pill(ui, label, self.config.theme == key).clicked() {
                    theme_change = Some(key.to_string());
                }
            }
            ui.label(egui::RichText::new(format!("（{}）", cur_theme)).weak().size(11.0));
        });
        if let Some(code) = lang_change {
            i18n::set_by_code(&code);
            self.config.lang = i18n::current_code();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(
                i18n::t("模型启动器").to_string(),
            ));
            let switched_msg = i18n::switched_msg_for(&self.config.lang);
            if self.save_config() {
                self.set_msg(switched_msg, false);
            }
        }
        if let Some(key) = theme_change {
            self.config.theme = key.clone();
            match key.as_str() {
                "light" => ui.ctx().set_theme(egui::ThemePreference::Light),
                "dark" => ui.ctx().set_theme(egui::ThemePreference::Dark),
                _ => {
                    if system::system_dark() {
                        ui.ctx().set_theme(egui::ThemePreference::Dark);
                    } else {
                        ui.ctx().set_theme(egui::ThemePreference::Light);
                    }
                }
            }
            theme::apply(ui.ctx());
            let _ = self.save_config();
        }
        ui.horizontal_wrapped(|ui| {
            let mut top = self.config.always_on_top;
            if ui.checkbox(&mut top, i18n::t("窗口置顶")).changed() {
                self.config.always_on_top = top;
                let _ = self.save_config();
            }
            ui.label(
                egui::RichText::new(i18n::t("保持窗口一直在最前面"))
                    .weak()
                    .size(11.0),
            );
        });
        ui.horizontal_wrapped(|ui| {
            let mut ob = self.config.open_browser;
            if ui
                .checkbox(&mut ob, i18n::t("启动后自动打开浏览器"))
                .changed()
            {
                self.config.open_browser = ob;
                let _ = self.save_config();
            }
            ui.label(
                egui::RichText::new(i18n::t("默认关；开着时模型起来后会自己开一次网页"))
                    .weak()
                    .size(11.0),
            );
        });
        ui.horizontal_wrapped(|ui| {
            let mut acu = self.config.auto_check_update;
            if ui
                .checkbox(&mut acu, i18n::t("启动时自动检查新版本"))
                .changed()
            {
                self.config.auto_check_update = acu;
                let _ = self.save_config();
            }
            ui.label(
                egui::RichText::new(i18n::t("后台静默查询 GitHub Releases，有新版会在顶部栏提示"))
                    .weak()
                    .size(11.0),
            );
        });
        ui.horizontal_wrapped(|ui| {
            let mut au = self.config.auto_update;
            if ui
                .checkbox(&mut au, i18n::t("检测到新版本时自动下载"))
                .changed()
            {
                self.config.auto_update = au;
                let _ = self.save_config();
            }
            ui.label(
                egui::RichText::new(i18n::t("后台下载新版本，下载完成后在「关于」页一键重启安装"))
                    .weak()
                    .size(11.0),
            );
        });
        ui.horizontal_wrapped(|ui| {
            let mut asd = self.config.auto_sync_model_dirs;
            if ui
                .checkbox(&mut asd, i18n::t("启动时自动同步常用模型目录"))
                .changed()
            {
                self.config.auto_sync_model_dirs = asd;
                let _ = self.save_config();
            }
            ui.label(
                egui::RichText::new(i18n::t("开启后每次启动在后台增量扫描已登记目录的新下载模型"))
                    .weak()
                    .size(11.0),
            );
        });
        // ---- 日志保留 ----
        ui.horizontal_wrapped(|ui| {
            ui.label(i18n::t("日志保留（天）"));
            let resp = ui.add(egui::TextEdit::singleline(&mut self.log_days_buf).desired_width(60.0));
            let commit = resp.lost_focus()
                || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if commit {
                if let Ok(v) = self.log_days_buf.trim().parse::<u32>() {
                    if v != self.config.log_retention_days {
                        self.config.log_retention_days = v;
                        let _ = self.save_config();
                    }
                    self.log_days_buf = v.to_string();
                } else {
                    self.log_days_buf = self.config.log_retention_days.to_string();
                }
            }
            if ui.button(i18n::t("清空日志")).clicked() {
                let n = script::clear_logs();
                self.set_msg(crate::tf!("已清空 {} 个日志文件", n), false);
            }
            ui.label(
                egui::RichText::new(i18n::t("启动时自动清理超过该天数的日志；0 表示不清理"))
                    .weak()
                    .size(11.0),
            );
        });
        ui.add_space(6.0);
        ui.label(egui::RichText::new(i18n::t("脚本引用")).strong());
        let mut do_check = false;
        let mut do_fix = false;
        ui.horizontal(|ui| {
            if ui.small_button(i18n::t("检查脚本引用")).clicked() {
                do_check = true;
            }
            if !self.path_issues.is_empty() && ui.small_button(i18n::t("全部修正")).clicked() {
                do_fix = true;
            }
        });
        if do_check {
            let (lp, sp, cp, tp) = (
                script::llama_dir_resolved(&self.config.llama_path),
                self.config.sd_path.clone(),
                self.config.comfy_path.clone(),
                self.config.strata_path.clone(),
            );
            self.path_issues = script::check_script_paths(&self.scripts, &lp, &sp, &cp, &tp);
            self.set_msg(
                if self.path_issues.is_empty() {
                    i18n::t("脚本里没有失效的引擎路径").to_string()
                } else {
                    crate::tf!("发现 {} 处失效引用", self.path_issues.len())
                },
                false,
            );
        }
        if do_fix {
            let issues = self.path_issues.clone();
            let mut ok = 0usize;
            let mut bad: Vec<String> = Vec::new();
            for sc in self.scripts.clone() {
                match script::fix_script_paths(&sc, &issues) {
                    Ok(n) => ok += n,
                    Err(e) => bad.push(format!("{}: {}", sc.name, e)),
                }
            }
            self.path_issues.clear();
            self.refresh();
            if bad.is_empty() {
                self.set_msg(
                    crate::tf!("已修正 {} 处引用（原文件已备份为 .bak）", ok),
                    false,
                );
            } else {
                self.set_msg(
                    crate::tf!("修正 {} 处，失败：{}", ok, bad.join("; ")),
                    true,
                );
            }
        }
        if self.path_issues.is_empty() {
            ui.label(
                egui::RichText::new(i18n::t(
                    "引擎搬家后，脚本里写死的旧路径会在这里列出来，可以一键改成设置里的新路径",
                ))
                .weak()
                .size(11.0),
            );
        } else {
            for it in self.path_issues.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(it.file.clone()).size(12.0));
                    ui.label(egui::RichText::new(it.engine.clone()).weak().size(11.0));
                    ui.label(
                        egui::RichText::new(format!("{} → {}", it.path, it.fix_to))
                            .size(11.0)
                            .color(crate::theme::WARN),
                    );
                });
            }
        }
        ui.add_space(10.0);
        ui.separator();
        ui.label(egui::RichText::new(i18n::t("备份与还原")).strong());
        let picking_bak = self.picker_busy.load(std::sync::atomic::Ordering::SeqCst);
        let mut do_export_bak = false;
        let mut do_import_bak = false;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!picking_bak, egui::Button::new(i18n::t("导出配置备份")))
                .clicked()
            {
                do_export_bak = true;
            }
            if ui
                .add_enabled(!picking_bak, egui::Button::new(i18n::t("导入配置备份")))
                .clicked()
            {
                do_import_bak = true;
            }
        });
        ui.label(
            egui::RichText::new(i18n::t(
                "一键导出或还原 config.json 与 models.json（含路径、模型库与调参配置），方便换机迁移",
            ))
            .weak()
            .size(11.0),
        );
        if do_export_bak {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedBackupExport(pick_save_backup_file()));
        }
        if do_import_bak {
            self.spawn_picker(ui.ctx(), || BgUiResult::PickedBackupImport(pick_json_file()));
        }
        ui.add_space(10.0);

    }

    /// 设置 · 引擎：数据目录、ComfyUI 界面、程序路径、出图目录、Strata、一键更新。
    fn settings_engines(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(i18n::t("数据目录")).strong());
        let data_dir = script::scripts_dir();
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(data_dir.display().to_string()).weak().size(12.0));
            if ui.small_button(i18n::t("打开")).clicked() {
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
            self.config.comfy_pure = pure;
            if self.save_config() {
                self.set_msg(
                    if pure {
                        i18n::t("已开启纯净模式：从启动器起的 ComfyUI 是原版界面（其他自定义节点照常加载）")
                    } else {
                        i18n::t("已关闭纯净模式：ComfyUI 会加载全部插件，装过网页接管类插件的话首页会被它接管")
                    },
                    false,
                );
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
                if let Ok(mut g) = results.lock() {
                    g.extend(batch);
                }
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
            ui.horizontal(|ui| {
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
                ui.monospace(&cur);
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
                    ui.label(egui::RichText::new(&cur_ver).color(egui::Color32::from_rgb(80, 200, 120)));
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
                    ui.label(egui::RichText::new(hint).color(egui::Color32::from_rgb(220, 160, 60)));
                }
            });

            let mut pick = false;
            let mut clear = false;
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!picking, egui::Button::new(i18n::t("选择文件夹")).min_size(egui::vec2(140.0, 30.0)))
                    .clicked()
                {
                    pick = true;
                }
                if !path.is_empty() && ui.button(i18n::t("清除")).clicked() {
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
                ui.monospace(&resolved_out);
            }
            if !resolved_out.is_empty() && ui.button(i18n::t("打开")).clicked() {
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
                let w = (ui.available_width() - 160.0).clamp(180.0, 520.0);
                let resp = ui.add_sized([w, 24.0], egui::TextEdit::singleline(&mut self.output_path_buf));
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    do_save = true;
                }
                if ui.button(i18n::t("保存")).clicked() {
                    do_save = true;
                }
                if ui.add_enabled(!picking, egui::Button::new(i18n::t("选择"))).clicked() {
                    do_pick = true;
                }
                if !self.output_path_buf.trim().is_empty() && ui.button(i18n::t("清除")).clicked() {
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
                let v = self.output_path_buf.trim().to_string();
                self.config.output_path = v.clone();
                self.output_path_buf = v.clone();
                self.output_path_synced = v;
                if self.save_config() {
                    let now = script::resolve_output_dir(&self.config.comfy_path, &self.config.output_path);
                    self.set_msg(crate::tf!("出图目录已保存：{}", now), false);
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
                match i {
                    0 => {
                        self.config.llama_path.clear();
                        self.llama_ver = None;
                    }
                    1 => {
                        self.config.sd_path.clear();
                        self.sd_ver = None;
                    }
                    _ => {
                        self.config.comfy_path.clear();
                        self.comfy_ver = None;
                    }
                }
                let saved = self.save_config();
                self.sync_path_env_files();
                if saved {
                    self.set_msg(i18n::t("已清除，恢复默认值"), false);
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
        ui.separator();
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
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        let probing = self.strata_busy.load(std::sync::atomic::Ordering::SeqCst);

        // 首次进来：后台扫一遍引擎目录（加并发守卫，避免扫描完成前每帧狂起线程）
        if self
            .strata_engines
            .lock()
            .map(|g| g.is_none())
            .unwrap_or(false)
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
                if let Ok(mut g) = slot.lock() {
                    *g = Some(list);
                }
                ctx.request_repaint();
            });
        }
        let engines = self
            .strata_engines
            .lock()
            .ok()
            .and_then(|g| g.clone())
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
                .add_enabled(!scanning_engines, egui::Button::new("↻").small())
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
            if let Ok(mut g) = self.strata_archs_cache.lock() {
                *g = None;
            }
            system::invalidate_strata_archs_cache();
            invalidate_strata_engine_exe_cache();
            let slot = self.strata_engines.clone();
            let busy = self.strata_engines_busy.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _guard = proc::BusyGuard::new(busy);
                let list = system::list_strata_engines();
                if let Ok(mut g) = slot.lock() {
                    *g = Some(list);
                }
                ctx.request_repaint();
            });
        }

        if engines.is_empty() {
            let (text, color) = if probing || scanning_engines {
                (i18n::t("检测中…").to_string(), egui::Color32::from_rgb(150, 150, 150))
            } else {
                (
                    i18n::t("未检测到 Strata 引擎").to_string(),
                    egui::Color32::from_rgb(200, 160, 80),
                )
            };
            ui.label(egui::RichText::new(text).color(color).size(FONT_BODY));
        } else {
            for e in engines.iter() {
                let fam_color = egui::Color32::from_rgb(139, 157, 255);
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(12.0);
                    let fam_display = if e.is_primary() {
                        i18n::t("Qwen3.8 / Qwen3.6 主引擎").to_string()
                    } else {
                        e.family.clone()
                    };
                    ui.label(
                        egui::RichText::new(fam_display)
                            .color(fam_color)
                            .strong()
                            .size(FONT_TITLE_S),
                    );
                    if !e.component_id.is_empty() {
                        theme::chip(ui, &e.component_id, ui.visuals().weak_text_color());
                    }
                    if !e.backend.is_empty() {
                        theme::chip(ui, &e.backend, egui::Color32::from_rgb(120, 170, 255));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(22.0);
                    ui.label(
                        egui::RichText::new(&e.version)
                            .color(egui::Color32::from_rgb(80, 200, 120))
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
                    ui.monospace(
                        egui::RichText::new(&e.path)
                            .size(FONT_PATH)
                            .color(ui.visuals().weak_text_color()),
                    );
                });
                ui.add_space(5.0);
            }
            // 给后续下载的引擎留位置：说明目录规则
            ui.horizontal_wrapped(|ui| {
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(i18n::t(
                        "新引擎装进 components/engine、components/shapes/<系列>/engine 或 engine-dsv41 后，点 ↻ 即可识别",
                    ))
                    .weak()
                    .size(FONT_HINT),
                );
            });
        }

        ui.add_space(6.0);
        let mut do_check_latest = false;
        let checking = self
            .strata_busy
            .load(std::sync::atomic::Ordering::SeqCst);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!checking, egui::Button::new(i18n::t("检测最新版")))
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
            if let Some(info) = self.strata_latest.lock().ok().and_then(|g| g.clone()) {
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
                if let Ok(mut g) = slot.lock() {
                    *g = Some(info);
                }
                if let Ok(mut g) = latest_slot.lock() {
                    *g = latest;
                }
                ctx.request_repaint();
            });
        }

        if let Some(latest) = self.strata_latest.lock().ok().and_then(|g| g.clone()) {
            ui.add_space(2.0);
            let blue = egui::Color32::from_rgb(120, 170, 255);
            let amber = egui::Color32::from_rgb(230, 180, 60);
            let green = egui::Color32::from_rgb(80, 200, 120);
            ui.horizontal(|ui| {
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
                if latest.engine_outdated() {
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
            if !latest.control_installed.is_empty() {
                ui.horizontal(|ui| {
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
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [86.0, 18.0],
                        egui::Label::new(
                            egui::RichText::new(i18n::t("桌面 App")).weak().size(12.0),
                        ),
                    );
                    ui.label(egui::RichText::new(&latest.app_offered).color(blue).strong());
                    if ui
                        .selectable_label(
                            false,
                            egui::RichText::new(i18n::t("前往下载页面"))
                                .color(blue)
                                .size(11.5),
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
            ui.monospace(&strata_cur);
        });

        let mut strata_pick = false;
        let mut strata_clear = false;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !picking,
                    egui::Button::new(i18n::t("选择文件夹")).min_size(egui::vec2(140.0, 30.0)),
                )
                .clicked()
            {
                strata_pick = true;
            }
            if !self.config.strata_path.is_empty() && ui.button(i18n::t("清除")).clicked() {
                strata_clear = true;
            }
        });


        if strata_clear {
            self.config.strata_path.clear();
            if let Ok(mut g) = self.strata_slot.lock() {
                *g = None;
            }
            if let Ok(mut g) = self.strata_engines.lock() {
                *g = None;
            }
            if let Ok(mut g) = self.strata_archs_cache.lock() {
                *g = None;
            }
            system::set_strata_hint("");
            invalidate_strata_engine_exe_cache();
            let saved = self.save_config();
            self.sync_path_env_files();
            if saved {
                self.set_msg(i18n::t("已清除 Strata 路径，恢复自动识别"), false);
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
            let kw = (ui.available_width() - 230.0).clamp(160.0, 320.0);
            let resp = ui.add_sized(
                [kw, 22.0],
                egui::TextEdit::singleline(&mut self.strata_api_key_cfg_buf)
                    .password(!self.show_strata_api_key)
                    .hint_text(i18n::t("留空 = 按各模型/脚本默认；填了后所有 Strata 启动统一用此 Key")),
            );
            let enter = (resp.lost_focus() || resp.has_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui
                .button(if self.show_strata_api_key {
                    i18n::t("隐藏")
                } else {
                    i18n::t("显示")
                })
                .clicked()
            {
                self.show_strata_api_key = !self.show_strata_api_key;
            }
            if ui.button(i18n::t("保存")).clicked() || enter {
                commit_strata_key = true;
            }
            if !self.config.strata_api_key.trim().is_empty()
                && ui.button(i18n::t("复制")).clicked()
            {
                copy_strata_key = true;
            }
            if (!self.strata_api_key_cfg_buf.trim().is_empty()
                || !self.config.strata_api_key.trim().is_empty())
                && ui.button(i18n::t("清除")).clicked()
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
            ui.ctx().copy_text(k.clone());
            self.set_msg(crate::tf!("已复制 API Token：{}", k), false);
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
                self.config.strata_api_key = v.clone();
                self.strata_api_key_cfg_buf = v.clone();
                self.strata_api_key_cfg_synced = v.clone();
                script::set_strata_api_key(&v);
                if self.save_config() {
                    self.set_msg(
                        if v.is_empty() {
                            i18n::t("已清除全局 Strata API Key（恢复各模型默认设置）")
                        } else {
                            i18n::t("全局 Strata API Key 已保存（所有 Strata 启动将统一使用此 Key）")
                        },
                        false,
                    );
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

        if self
            .confirm_del_llama_ver
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() >= std::time::Duration::from_secs(6))
        {
            self.confirm_del_llama_ver = None;
        }
        if self
            .llama_versions
            .lock()
            .map(|g| g.is_none())
            .unwrap_or(false)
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
                if let Ok(mut g) = slot.lock() {
                    *g = Some(list);
                }
                ctx.request_repaint();
            });
        }
        let llama_vers = self
            .llama_versions
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        let scanning_llama_vers = self
            .llama_versions_busy
            .load(std::sync::atomic::Ordering::SeqCst);
        let llama_running_now = self.any_llama_active();

        let cur_llama = script::llama_dir_resolved(&self.config.llama_path);
        let cur_tag = engine::llama_tag_of(&cur_llama);
        let cur_llama_has_bin = !cur_llama.is_empty()
            && !script::resolve_llama_dir(&cur_llama).is_empty();
        let mut switch_llama_ver: Option<engine::LlamaInstalledVersion> = None;
        let mut delete_llama_ver: Option<engine::LlamaInstalledVersion> = None;
        let mut rescan_llama_vers = false;
        let card_fill = if th.dark {
            egui::Color32::from_rgb(36, 39, 47)
        } else {
            egui::Color32::from_rgb(247, 248, 251)
        };
        let warn = egui::Color32::from_rgb(230, 180, 60);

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
                        ui.label(egui::RichText::new(&cur_llama).weak().size(11.0));
                    } else if cur_llama_has_bin {
                        ui.colored_label(egui::Color32::from_rgb(80, 200, 120), i18n::t("已就绪"));
                        ui.label(egui::RichText::new(&cur_llama).weak().size(11.0));
                    } else {
                        ui.colored_label(warn, i18n::t("未找到"));
                    }
                });
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    let llama_hover = if cfg!(target_os = "windows") {
                        i18n::t("拉取最新带 Windows CUDA 二进制的 pre-release，装到 llamacpp\\latest（旧版本自动轮转保留最多 3 份）")
                    } else {
                        i18n::t("自动匹配本机架构与 GPU（Metal / CUDA / ROCm / Vulkan / CPU），装到 llamacpp/latest 并保留最多 3 份历史版本")
                    };
                    if ui
                        .add_enabled(!busy, egui::Button::new(i18n::t("检查并更新")))
                        .on_hover_text(llama_hover)
                        .clicked()
                    {
                        act_llama = true;
                    }
                    if ui.add_enabled(!busy && !picking, egui::Button::new(i18n::t("指定目录"))).clicked() {
                        pick_llama = true;
                    }
                    if ui.button(i18n::t("打开目录")).clicked() {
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
                        .add_enabled(!scanning_llama_vers, egui::Button::new("↻").small())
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
                            "latest" => (i18n::t("最新").to_string(), egui::Color32::from_rgb(80, 200, 120)),
                            "prev-1" => (i18n::t("上一版").to_string(), egui::Color32::from_rgb(120, 170, 255)),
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
                                theme::chip(ui, i18n::t("当前使用"), egui::Color32::from_rgb(80, 200, 120));
                            } else if ui
                                .add_enabled(!busy, egui::Button::new(i18n::t("切换")).small())
                                .clicked()
                            {
                                switch_llama_ver = Some(ver.clone());
                            }
                            let del_disabled = busy || (active && llama_running_now);
                            let del_lbl = if confirming {
                                i18n::t("确认删除?")
                            } else {
                                i18n::t("删除")
                            };
                            let del_btn = if confirming {
                                egui::Button::new(
                                    egui::RichText::new(del_lbl).color(theme::ERR),
                                )
                                .small()
                            } else {
                                egui::Button::new(del_lbl).small()
                            };
                            let resp = ui.add_enabled(!del_disabled, del_btn);
                            let resp = if active && llama_running_now {
                                resp.on_hover_text(i18n::t("当前有 llama.cpp 模型正在运行，请先停止后再删除"))
                            } else {
                                resp.on_hover_text(ver.path.display().to_string())
                            };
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
                if let Ok(mut g) = slot.lock() {
                    *g = Some(list);
                }
                ctx.request_repaint();
            });
        }
        if let Some(ver) = switch_llama_ver {
            let pstr = ver.path.display().to_string();
            let label = if ver.tag.is_empty() {
                ver.slot_name.clone()
            } else {
                ver.tag.clone()
            };
            self.config.llama_path = pstr;
            self.llama_ver = None;
            self.confirm_del_llama_ver = None;
            if self.save_config() {
                self.sync_path_env_files();
                self.set_msg(crate::tf!("已切换 llama.cpp 到 {}", label), false);
            }
        }
        if let Some(ver) = delete_llama_ver {
            self.confirm_del_llama_ver = None;
            let was_active = !cur_llama.is_empty()
                && script::paths_same_model(&ver.path.to_string_lossy(), &cur_llama);
            match engine::delete_llama_version(&ver.path) {
                Ok(()) => {
                    let updated_list = engine::list_llama_versions();
                    if was_active {
                        if let Some(next) = updated_list.first() {
                            self.config.llama_path = next.path.display().to_string();
                        } else {
                            self.config.llama_path.clear();
                        }
                        self.llama_ver = None;
                        let _ = self.save_config();
                        self.sync_path_env_files();
                    }
                    if let Ok(mut g) = self.llama_versions.lock() {
                        *g = Some(updated_list);
                    }
                    let label = if ver.tag.is_empty() {
                        ver.slot_name.clone()
                    } else {
                        ver.tag.clone()
                    };
                    self.set_msg(crate::tf!("已删除 llama.cpp 版本 {}", label), false);
                }
                Err(e) => self.set_msg(e, true),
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
                        ui.label(egui::RichText::new(&shown).weak().size(11.0));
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
                        .add_enabled(!busy, egui::Button::new(strata_btn_label))
                        .on_hover_text(strata_btn_hover)
                        .clicked()
                    {
                        act_strata = true;
                    }
                    if ui.add_enabled(!busy && !picking, egui::Button::new(i18n::t("指定目录"))).clicked() {
                        pick_strata = true;
                    }
                    if ui.button(i18n::t("打开目录")).clicked() {
                        open_dir = Some(engine::strata_root());
                    }
                });
            });

        if !job.phase.is_empty() {
            ui.add_space(8.0);
            let text = if job.running {
                format!("{}  {:.0}%", job.phase, job.pct)
            } else {
                job.phase.clone()
            };
            ui.add(
                egui::ProgressBar::new((job.pct / 100.0).clamp(0.0, 1.0))
                    .text(text)
                    .desired_width(ui.available_width().clamp(180.0, 380.0)),
            );
            if !job.detail.is_empty() {
                ui.label(egui::RichText::new(&job.detail).weak().size(11.0));
            }
            if job.done {
                ui.horizontal(|ui| {
                    if job.ok {
                        ui.colored_label(
                            egui::Color32::from_rgb(90, 190, 120),
                            crate::tf!("完成：{}", job.version),
                        );
                    } else {
                        ui.colored_label(egui::Color32::from_rgb(230, 110, 110), i18n::t("失败"));
                    }
                    if ui.small_button(i18n::t("清除")).clicked() {
                        engine::clear_job();
                        self.engine_job = engine::Job::default();
                    }
                });
            }
        }

        if act_llama {
            if self.any_llama_active() {
                self.set_msg(i18n::t("请先停止正在运行的 llama.cpp 模型，再更新引擎"), true);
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
        ui.label(i18n::t("· 选根目录时，llama.cpp 和 sd.cpp 会自动识别含可执行文件的子目录"));
        ui.label(i18n::t("· ComfyUI 直接使用所选目录（不自动识别）"));
        ui.label(i18n::t("· Strata 自动探测安装目录和版本号，也可手动指定"));
        ui.label(i18n::t("· 留空则用脚本里写死的默认版本"));
        ui.label(i18n::t("· 配置保存在项目根目录 config.json"));
    }

    /// 设置 · 网络：局域网共享、GitHub token、下载代理。
    fn settings_network(&mut self, ui: &mut egui::Ui) {
        // —— 局域网共享 ——
        ui.label(egui::RichText::new(i18n::t("局域网共享")).strong());
        let mut lan = self.config.lan_share;
        if ui
            .checkbox(&mut lan, i18n::t("允许局域网内其他设备访问（服务监听 0.0.0.0）"))
            .changed()
        {
            self.config.lan_share = lan;
            script::set_lan_share(lan);
            if self.save_config() {
                self.set_msg(
                    if lan {
                        i18n::t("已开启局域网共享：启动后局域网设备可用下面的地址访问")
                    } else {
                        i18n::t("已关闭局域网共享：服务只监听 127.0.0.1")
                    },
                    false,
                );
            }
        }
        ui.label(
            egui::RichText::new(i18n::t("共享时服务跑在独立端口上（不和本机默认端口抢），本机仍走原端口"))
                .weak()
                .size(11.0),
        );
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("llama 端口")).weak());
            let r_chat = ui.add(
                egui::TextEdit::singleline(&mut self.lan_port_chat_buf).desired_width(64.0),
            );
            let commit_chat = r_chat.lost_focus()
                || (r_chat.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if commit_chat {
                let p = self.lan_port_chat_buf.trim().to_string();
                if p.parse::<u16>().is_ok_and(|n| n > 0) {
                    if p != self.config.lan_port_chat {
                        self.config.lan_port_chat = p.clone();
                        let _ = self.save_config();
                        if p == self.config.lan_port_strata {
                            self.set_msg(
                                i18n::t("Strata 端口与 llama 端口相同，切换引擎打开网页时浏览器缓存可能串页"),
                                false,
                            );
                        }
                    }
                    self.lan_port_chat_buf = p;
                } else {
                    self.lan_port_chat_buf = self.config.lan_port_chat.clone();
                    self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                }
            }
            ui.add_space(14.0);
            ui.label(egui::RichText::new(i18n::t("Strata 端口")).weak());
            let r_strata = ui.add(
                egui::TextEdit::singleline(&mut self.lan_port_strata_buf).desired_width(64.0),
            );
            let commit_strata = r_strata.lost_focus()
                || (r_strata.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if commit_strata {
                let p = self.lan_port_strata_buf.trim().to_string();
                if p.parse::<u16>().is_ok_and(|n| n > 0) {
                    if p != self.config.lan_port_strata {
                        self.config.lan_port_strata = p.clone();
                        let _ = self.save_config();
                        if p == self.config.lan_port_chat {
                            self.set_msg(
                                i18n::t("Strata 端口与 llama 端口相同，切换引擎打开网页时浏览器缓存可能串页"),
                                false,
                            );
                        }
                    }
                    self.lan_port_strata_buf = p;
                } else {
                    self.lan_port_strata_buf = self.config.lan_port_strata.clone();
                    self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                }
            }
            ui.add_space(14.0);
            ui.label(egui::RichText::new(i18n::t("绘图端口")).weak());
            let r_draw = ui.add(
                egui::TextEdit::singleline(&mut self.lan_port_draw_buf).desired_width(64.0),
            );
            let commit_draw = r_draw.lost_focus()
                || (r_draw.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if commit_draw {
                let p = self.lan_port_draw_buf.trim().to_string();
                if p.parse::<u16>().is_ok_and(|n| n > 0) {
                    if p != self.config.lan_port_draw {
                        self.config.lan_port_draw = p.clone();
                        let _ = self.save_config();
                    }
                    self.lan_port_draw_buf = p;
                } else {
                    self.lan_port_draw_buf = self.config.lan_port_draw.clone();
                    self.set_msg(i18n::t("端口号必须是 1~65535 的整数"), true);
                }
            }
            ui.add_space(14.0);
            let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
            if ui.add_enabled(!bg_busy, egui::Button::new(i18n::t("放行防火墙")).small()).clicked() {
                let mut ports = vec!["8090-8299".to_string()];
                for p in [
                    &self.config.lan_port_chat,
                    &self.config.lan_port_strata,
                    &self.config.lan_port_draw,
                ] {
                    if let Ok(n) = p.trim().parse::<u16>() {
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
            if ui.add_enabled(!bg_busy, egui::Button::new(i18n::t("刷新 IP")).small()).clicked() {
                self.spawn_bg_ui(ui.ctx(), || BgUiResult::LanIps(system::lan_ips()));
            }
        });
        if self.config.lan_share {
            if self.lan_ips.is_empty() {
                ui.label(
                    egui::RichText::new(i18n::t("没检测到局域网 IP（网线/无线没连？）"))
                        .color(egui::Color32::from_rgb(210, 150, 70))
                        .size(12.0),
                );
            } else {
                for ip in self.lan_ips.iter().take(3) {
                    ui.label(
                        egui::RichText::new(crate::tf!(
                            "llama http://{}:{}   Strata http://{}:{}   绘图 http://{}:{}",
                            ip,
                            self.config.lan_port_chat,
                            ip,
                            self.config.lan_port_strata,
                            ip,
                            self.config.lan_port_draw
                        ))
                        .color(egui::Color32::from_rgb(120, 170, 255))
                        .size(12.0),
                    );
                }
            }
        }

        ui.add_space(10.0);

        // GitHub token：只在自带 feed 不可用、退回 GitHub API 时才用得上
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("GitHub token：")).weak());
            let gw = (ui.available_width() - 150.0).clamp(160.0, 320.0);
            let resp = ui.add_sized(
                [gw, 22.0],
                egui::TextEdit::singleline(&mut self.config.github_token)
                    .password(true)
                    .hint_text(i18n::t("可选，留空则只用 Strata 自带 feed")),
            );
            let enter_save = (resp.lost_focus() || resp.has_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button(i18n::t("保存")).clicked() || enter_save {
                self.config.github_token = self.config.github_token.trim().to_string();
                engine::set_github_token(&self.config.github_token);
                if self.save_config() {
                    self.set_msg(i18n::t("GitHub token 已保存"), false);
                }
            }
            if ui
                .selectable_label(
                    false,
                    egui::RichText::new(i18n::t("怎么获取"))
                        .color(egui::Color32::from_rgb(120, 170, 255))
                        .size(11.5),
                )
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
            let hw = (ui.available_width() - 150.0).clamp(160.0, 320.0);
            let resp = ui.add_sized(
                [hw, 22.0],
                egui::TextEdit::singleline(&mut self.config.hf_token)
                    .password(true)
                    .hint_text(i18n::t("可选，用于访问 HuggingFace 受限 (Gated) 或私有仓库")),
            );
            let enter_save = (resp.lost_focus() || resp.has_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button(i18n::t("保存")).clicked() || enter_save {
                self.config.hf_token = self.config.hf_token.trim().to_string();
                if self.save_config() {
                    self.set_msg(i18n::t("HuggingFace Token 已保存"), false);
                }
            }
            if ui
                .selectable_label(
                    false,
                    egui::RichText::new(i18n::t("怎么获取"))
                        .color(egui::Color32::from_rgb(120, 170, 255))
                        .size(11.5),
                )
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
        ui.label(egui::RichText::new(i18n::t("下载代理")).strong());
        ui.label(
            egui::RichText::new(i18n::t("留空 = 直连；填 http://127.0.0.1:7890 这类地址，llama.cpp / Strata 的下载会走它"))
                .weak()
                .size(11.0),
        );
        if self.config.proxy != self.proxy_synced {
            self.proxy_buf = self.config.proxy.clone();
            self.proxy_synced = self.config.proxy.clone();
        }
        let bg_busy = self.bg_ui_busy.load(std::sync::atomic::Ordering::SeqCst);
        let mut commit_proxy = false;
        let mut proxy_save_btn = false;
        let mut run_proxy_test = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("  代理：")).weak());
            let pw = (ui.available_width() - 140.0).clamp(160.0, 320.0);
            let resp = ui.add_sized(
                [pw, 22.0],
                egui::TextEdit::singleline(&mut self.proxy_buf).hint_text("http://127.0.0.1:7890"),
            );
            let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
            if resp.lost_focus() || (resp.has_focus() && enter_pressed) {
                commit_proxy = true;
                if enter_pressed {
                    proxy_save_btn = true;
                }
            }
            if ui.button(i18n::t("保存")).clicked() {
                commit_proxy = true;
                proxy_save_btn = true;
            }
            if ui.add_enabled(!bg_busy, egui::Button::new(i18n::t("测试"))).clicked() {
                commit_proxy = true;
                run_proxy_test = true;
            }
            if bg_busy {
                ui.spinner();
            }
        });
        if commit_proxy {
            let v = self.proxy_buf.trim().to_string();
            let mut saved_ok = true;
            if v != self.config.proxy {
                self.config.proxy = v.clone();
                self.proxy_buf = v.clone();
                self.proxy_synced = v.clone();
                engine::set_proxy(&v);
                saved_ok = self.save_config();
            }
            if saved_ok && proxy_save_btn && !run_proxy_test {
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
        if run_proxy_test {
            let p = self.config.proxy.clone();
            if self.spawn_bg_ui(ui.ctx(), move || {
                let (ok, msg) = system::test_proxy(&p);
                BgUiResult::Toast { msg, err: !ok }
            }) {
                self.set_msg(i18n::t("正在测试代理连接…"), false);
            }
        }
    }

    /// 设置 · 关于：环境检测、界面诊断、版本与致谢。
    fn settings_about(&mut self, ui: &mut egui::Ui) {
                ui.horizontal(|ui| {
                    if ui
                        .button(i18n::t("检测本机环境"))
                        .on_hover_text(i18n::t("系统 / CPU / 内存 / 显卡 / 磁盘 / 各引擎 / 端口 / 局域网"))
                        .clicked()
                        && !self.env_busy.swap(true, std::sync::atomic::Ordering::SeqCst)
                    {
                        let slot = self.env_items.clone();
                        let busy = self.env_busy.clone();
                        let cfg = self.config.clone();
                        let ctx2 = ui.ctx().clone();
                        std::thread::spawn(move || {
                            let _guard = proc::BusyGuard::new(busy);
                            let items = system::env_report(&cfg);
                            if let Ok(mut g) = slot.lock() {
                                *g = Some(items);
                            }
                            ctx2.request_repaint();
                        });
                    }
                    if self.env_busy.load(std::sync::atomic::Ordering::SeqCst) {
                        ui.spinner();
                        ui.label(egui::RichText::new(i18n::t("检测中…")).weak());
                    }
                    let snapshot = self
                        .env_items
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().cloned());
                    if let Some(items) = &snapshot {
                        if ui.button(i18n::t("复制报告")).clicked() {
                            let mut txt = format!("{}\n", i18n::t("ai-launcher 环境检测"));
                            for it in items {
                                txt.push_str(&format!("{}：{}\n", it.label, it.value));
                            }
                            ui.ctx().copy_text(txt);
                            self.set_msg(i18n::t("环境报告已复制到剪贴板"), false);
                        }
                    }
                });

                if let Some(items) = self.env_items.lock().ok().and_then(|g| g.as_ref().cloned()) {
                    ui.add_space(4.0);
                    egui::Grid::new("env_grid")
                        .num_columns(2)
                        .spacing([10.0, 4.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for it in &items {
                                let (icon, color) = match it.ok {
                                    Some(true) => ("✅", egui::Color32::from_rgb(70, 170, 90)),
                                    Some(false) => ("⚠", egui::Color32::from_rgb(210, 140, 50)),
                                    None => ("·", ui.visuals().weak_text_color()),
                                };
                                ui.label(egui::RichText::new(format!("{} {}", icon, it.label)));
                                ui.label(egui::RichText::new(&it.value).color(color));
                                ui.end_row();
                            }
                        });
                }

        // ---- 界面诊断 ----
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("界面")).strong());
            ui.label(
                egui::RichText::new(i18n::t("渲染耗时；正常 <20ms，超过 50ms 拖动就会发顿")).weak(),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("  上一帧：")).weak());
            let ms = self.frame_ms;
            let color = if ms > 50.0 {
                egui::Color32::from_rgb(220, 90, 90)
            } else if ms > 20.0 {
                theme::WARN
            } else {
                theme::OK
            };
            ui.label(egui::RichText::new(format!("{:.1} ms", ms)).color(color).strong());
            ui.label(
                egui::RichText::new(i18n::t("（单帧 UI 构建耗时，正常应 <16ms；后台空闲时不再误算休眠间隔）")).weak(),
            );
        });

        ui.add_space(10.0);
        ui.separator();
        self.about_body(ui);
    }

    /// 判断当前是否有任意 llama.cpp 脚本或模型库直启实例正在运行或加载中。
    fn any_llama_active(&self) -> bool {
        if self.scripts.iter().any(|s| {
            s.kind == script::ScriptKind::Llama
                && (s.running || s.loading || self.launching.contains(&script::script_key(s)))
        }) {
            return true;
        }
        self.model_states.iter().any(|(name, (r, l, _))| {
            (*r || *l)
                && self
                    .model_store
                    .models
                    .iter()
                    .any(|m| m.name == *name && script::resolve_engine(m) != "strata")
        })
    }
}

fn strata_engine_exe_cache(
) -> &'static std::sync::Mutex<(Option<std::time::Instant>, Option<String>)> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<(Option<std::time::Instant>, Option<String>)>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new((None, None)))
}

/// 清空设置页 Strata 引擎路径缓存（在切换/清空路径、重扫目录或自动安装完成后调用）。
pub(crate) fn invalidate_strata_engine_exe_cache() {
    if let Ok(mut g) = strata_engine_exe_cache().lock() {
        *g = (None, None);
    }
}

/// 缓存 Strata 引擎可执行文件探测结果（5 秒 TTL，后台异步刷新），避免设置页 UI 线程同步 read_dir。
fn strata_engine_exe_cached(ctx: &egui::Context) -> Option<String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    static PROBING: AtomicBool = AtomicBool::new(false);
    let cell = strata_engine_exe_cache();
    let now = Instant::now();
    let mut cached: Option<String> = None;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        cached = g.1.clone();
        if let Some(t) = g.0 {
            if now.duration_since(t) < Duration::from_secs(5) {
                stale = false;
            }
        }
    }
    if stale && !PROBING.swap(true, Ordering::SeqCst) {
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _guard = crate::proc::StaticBusyGuard::new(&PROBING);
            let val = crate::system::strata_engine_exe().map(|p| p.display().to_string());
            if let Ok(mut g) = cell.lock() {
                *g = (Some(Instant::now()), val);
            }
            ctx2.request_repaint();
        });
    }
    cached
}
