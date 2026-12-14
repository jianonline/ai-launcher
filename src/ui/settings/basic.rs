//! 设置页：基本设置（语言、主题、行为）。

use crate::*;

impl App {
    /// 设置 · 基本：语言、主题、窗口置顶、字号。
    pub(super) fn settings_basic(&mut self, ui: &mut egui::Ui) {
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
                    let _ = i18n::set_by_code("zh");
                    self.config.lang = "zh".to_string();
                    let _ = self.save_config();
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
            let prev_lang = self.config.lang.clone();
            i18n::set_by_code(&code);
            self.config.lang = i18n::current_code();
            let switched_msg = i18n::switched_msg_for(&self.config.lang);
            if self.save_config() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(
                    i18n::t("模型启动器").to_string(),
                ));
                self.set_msg(switched_msg, false);
            } else {
                let _ = i18n::set_by_code(&prev_lang);
                self.config.lang = prev_lang;
            }
        }
        if let Some(key) = theme_change {
            let prev_theme = self.config.theme.clone();
            self.config.theme = key.clone();
            if self.save_config() {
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
            } else {
                self.config.theme = prev_theme;
            }
        }
        ui.horizontal_wrapped(|ui| {
            let mut top = self.config.always_on_top;
            if ui.checkbox(&mut top, i18n::t("窗口置顶")).changed() {
                let prev = self.config.always_on_top;
                self.config.always_on_top = top;
                if !self.save_config() {
                    self.config.always_on_top = prev;
                }
            }
            ui.label(
                egui::RichText::new(i18n::t("保持窗口一直在最前面"))
                    .weak()
                    .size(11.0),
            );
        });
        if cfg!(target_os = "windows") {
            ui.horizontal_wrapped(|ui| {
                let mut ctt = self.config.close_to_tray;
                if ui
                    .checkbox(&mut ctt, i18n::t("关闭窗口时最小化到系统托盘"))
                    .changed()
                {
                    let prev = self.config.close_to_tray;
                    self.config.close_to_tray = ctt;
                    if !self.save_config() {
                        self.config.close_to_tray = prev;
                    }
                }
                ui.label(
                    egui::RichText::new(i18n::t(
                        "点右上角关闭仅隐藏主窗口，后台保持模型与统一路由运行（右键托盘图标可彻底退出）",
                    ))
                    .weak()
                    .size(11.0),
                );
            });
        }
        ui.horizontal_wrapped(|ui| {
            let mut ob = self.config.open_browser;
            if ui
                .checkbox(&mut ob, i18n::t("启动后自动打开浏览器"))
                .changed()
            {
                let prev = self.config.open_browser;
                self.config.open_browser = ob;
                if self.save_config() {
                    self.sync_path_env_files();
                } else {
                    self.config.open_browser = prev;
                }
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
                let prev = self.config.auto_check_update;
                self.config.auto_check_update = acu;
                if !self.save_config() {
                    self.config.auto_check_update = prev;
                }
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
                let prev = self.config.auto_update;
                self.config.auto_update = au;
                if !self.save_config() {
                    self.config.auto_update = prev;
                }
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
                let prev = self.config.auto_sync_model_dirs;
                self.config.auto_sync_model_dirs = asd;
                if !self.save_config() {
                    self.config.auto_sync_model_dirs = prev;
                }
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
                    let clamped = v.min(3650);
                    if clamped != self.config.log_retention_days {
                        let prev = self.config.log_retention_days;
                        self.config.log_retention_days = clamped;
                        if self.save_config() {
                            self.log_days_buf = clamped.to_string();
                        } else {
                            self.config.log_retention_days = prev;
                            self.log_days_buf = prev.to_string();
                        }
                    } else {
                        self.log_days_buf = clamped.to_string();
                    }
                } else {
                    self.log_days_buf = self.config.log_retention_days.to_string();
                    self.set_msg(i18n::t("请输入非负整数（0 表示不清理）"), true);
                }
            }
            if ui.button(i18n::t("清空日志")).clicked() {
                let n = script::clear_logs();
                self.log_cache.clear();
                self.log_file_sig = None;
                self.log_gen = self.log_gen.wrapping_add(1);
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
            if self.engine_action_busy() {
                self.set_msg(i18n::t("正在启动或切换中，请稍后再修正脚本引用"), true);
            } else {
                let issues = self.path_issues.clone();
                let mut ok = 0usize;
                let mut bad: Vec<String> = Vec::new();
                for sc in self.scripts.clone() {
                    let skey = script::script_key(&sc);
                    if sc.running || sc.loading || self.launching.contains(&skey) {
                        bad.push(format!("{}: {}", sc.name, i18n::t("运行中已跳过")));
                        continue;
                    }
                    match script::fix_script_paths(&sc, &issues) {
                        Ok(n) => {
                            if n > 0 {
                                invalidate_script_health_cache(&sc.path);
                            }
                            ok += n;
                        }
                        Err(e) => bad.push(format!("{}: {}", sc.name, e)),
                    }
                }
                self.refresh();
                if bad.is_empty() {
                    self.path_issues.clear();
                    self.set_msg(
                        crate::tf!("已修正 {} 处引用（原文件已备份为 .bak）", ok),
                        false,
                    );
                } else {
                    let (lp, sp, cp, tp) = (
                        script::llama_dir_resolved(&self.config.llama_path),
                        self.config.sd_path.clone(),
                        self.config.comfy_path.clone(),
                        self.config.strata_path.clone(),
                    );
                    self.path_issues = script::check_script_paths(&self.scripts, &lp, &sp, &cp, &tp);
                    self.set_msg(
                        crate::tf!("修正 {} 处，失败：{}", ok, bad.join("; ")),
                        true,
                    );
                }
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

}
