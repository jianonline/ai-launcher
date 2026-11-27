//! 本地模型启动器（Rust 版）
//!
//! 扫描 scripts/ 目录里的模型脚本，点一下启动/切换模型。
//! 功能对齐原 Python 版：分组、启动/停止（互斥）、实时状态（显存/温度/GPU）、一键组合。

mod script;
mod system;

use eframe::egui;
use script::{ModelScript, ScriptKind};
use system::SystemStatus;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 640.0])
            .with_min_inner_size([760.0, 520.0])
            .with_title("模型启动器"),
        ..Default::default()
    };
    eframe::run_native(
        "ai-launcher",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

/// 当前选中的脚本编号（None 表示未选中）
#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Kind(ScriptKind),
}

struct App {
    scripts: Vec<ModelScript>,
    selected: Option<String>,
    filter: Filter,
    status: SystemStatus,
    /// 上次刷新状态的时间
    last_refresh: std::time::Instant,
    /// 操作反馈消息
    message: String,
    /// 右侧当前 tab
    tab: Tab,
    /// 调参页：正在编辑的脚本内容（None 表示未进入编辑）
    tune_content: Option<String>,
    /// 调参页：编辑的脚本编号
    tune_num: Option<String>,
    /// 日志缓存
    log_cache: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Detail,
    Tune,
    Log,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        let scripts = script::scan_scripts();
        let status = SystemStatus::probe();
        Self {
            scripts,
            selected: None,
            filter: Filter::All,
            status,
            last_refresh: std::time::Instant::now(),
            message: String::new(),
            tab: Tab::Detail,
            tune_content: None,
            tune_num: None,
            log_cache: String::new(),
        }
    }

    fn refresh(&mut self) {
        self.scripts = script::scan_scripts();
        let procs = system::all_processes();
        for s in self.scripts.iter_mut() {
            let (running, loading) = script::run_state(s, &procs);
            s.running = running;
            s.loading = loading;
        }
        self.status = SystemStatus::probe();
        // 更新日志缓存
        if let Some(s) = self.selected_script() {
            self.log_cache = script::read_log_tail(&s, 30);
        }
    }

    fn selected_script(&self) -> Option<ModelScript> {
        self.selected.as_ref().and_then(|num| {
            self.scripts.iter().find(|s| s.num == *num).cloned()
        })
    }

    /// 调参页：展示脚本参数并允许编辑保存。
    fn tune_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) {
        // 进入编辑时加载脚本内容
        if self.tune_num.as_deref() != Some(s.num.as_str()) || self.tune_content.is_none() {
            self.tune_num = Some(s.num.clone());
            self.tune_content = Some(s.read_content());
        }

        ui.label(egui::RichText::new("直接编辑脚本参数，保存后下次启动生效").weak());
        ui.add_space(4.0);

        let mut save = false;

        // 多行文本编辑框（显示脚本内容）
        let content = self.tune_content.as_deref().unwrap_or("");
        let mut text = content.to_string();
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .show(ui, |ui| {
                let resp = ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .desired_rows(18),
                );
                // 记录是否在编辑（有焦点）
                let _ = resp;
            });
        self.tune_content = Some(text.clone());

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("💾 保存修改").clicked() {
                save = true;
            }
            if ui.button("还原").clicked() {
                self.tune_content = Some(s.read_content());
            }
        });

        if save {
            if let Some(c) = &self.tune_content {
                match s.write_content(c) {
                    Ok(_) => {
                        self.message = format!("已保存 {} 号脚本，下次启动生效", s.num);
                        self.refresh();
                    }
                    Err(e) => self.message = format!("保存失败：{}", e),
                }
            }
        }
    }

    /// 日志/速度页：显示模型运行日志尾部（含速度信息）。
    fn log_tab(&mut self, ui: &mut egui::Ui, s: &ModelScript) {
        if s.running || s.loading {
            // 从日志提取速度
            let speed = script::extract_speed(&self.log_cache);
            if !speed.is_empty() {
                ui.label(
                    egui::RichText::new(format!("最新速度：{}", speed))
                        .color(egui::Color32::from_rgb(80, 200, 120))
                        .strong(),
                );
                ui.separator();
            }
            let log = if self.log_cache.is_empty() {
                "（日志为空，模型可能还在初始化）".to_string()
            } else {
                self.log_cache.clone()
            };
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    ui.monospace(log);
                });
        } else {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("模型未运行，没有日志").weak());
            });
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 每 3 秒刷新一次状态
        if self.last_refresh.elapsed().as_secs() >= 3 {
            self.refresh();
            self.last_refresh = std::time::Instant::now();
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("模型启动器");
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("显存 {} · 温度 {} · GPU {}", self.status.vram, self.status.temp, self.status.util))
                        .weak(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(&self.message).color(egui::Color32::from_rgb(80, 200, 120)));
                });
            });
        });

        egui::SidePanel::left("list")
            .resizable(true)
            .default_width(320.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                // 分组过滤按钮
                ui.horizontal(|ui| {
                    filter_button(ui, "全部", Filter::All, &mut self.filter);
                    filter_button(ui, "llama", Filter::Kind(ScriptKind::Llama), &mut self.filter);
                    filter_button(ui, "strata", Filter::Kind(ScriptKind::Strata), &mut self.filter);
                    filter_button(ui, "出图", Filter::Kind(ScriptKind::Sd), &mut self.filter);
                    filter_button(ui, "diffusers", Filter::Kind(ScriptKind::Diffusers), &mut self.filter);
                });
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut to_select: Option<String> = None;
                    for s in self.scripts.iter() {
                        if let Filter::Kind(k) = self.filter {
                            if s.kind != k {
                                continue;
                            }
                        }
                        let is_sel = self.selected.as_deref() == Some(s.num.as_str());
                        let (dot, color) = if s.running {
                            ("●", egui::Color32::from_rgb(70, 200, 120))
                        } else if s.loading {
                            ("◐", egui::Color32::from_rgb(230, 180, 60))
                        } else {
                            ("○", egui::Color32::from_rgb(150, 150, 150))
                        };
                        let text = format!(
                            "{}  {}  {}   :{}",
                            dot, s.num, s.name, s.port
                        );
                        let resp = ui.selectable_label(is_sel, egui::RichText::new(text).color(color));
                        if resp.clicked() {
                            to_select = Some(s.num.clone());
                        }
                    }
                    if let Some(n) = to_select {
                        self.selected = Some(n);
                    }
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            let mut action: Option<String> = None;
            if let Some(s) = self.selected_script() {
                ui.heading(format!("{} 号 · {}", s.num, s.name));
                ui.label(
                    egui::RichText::new(format!(
                        "{} · 端口 {}",
                        s.kind.label(),
                        s.port,
                    ))
                    .weak(),
                );
                ui.add_space(8.0);

                // 状态卡片
                ui.horizontal(|ui| {
                    let (state, sc) = if s.running {
                        ("运行中", egui::Color32::from_rgb(70, 200, 120))
                    } else if s.loading {
                        ("加载中…", egui::Color32::from_rgb(230, 180, 60))
                    } else {
                        ("已停止", egui::Color32::from_rgb(150, 150, 150))
                    };
                    status_card(ui, "状态", state, sc);
                    status_card(ui, "端口", &format!(":{}", s.port), egui::Color32::WHITE);
                    status_card(ui, "显存", &self.status.vram, egui::Color32::WHITE);
                    status_card(ui, "温度", &self.status.temp, egui::Color32::WHITE);
                    status_card(ui, "GPU", &self.status.util, egui::Color32::WHITE);
                });

                ui.add_space(12.0);

                // 操作按钮
                ui.horizontal(|ui| {
                    if s.running || s.loading {
                        if ui.button("⏹ 停止").clicked() {
                            action = Some(script::stop_script(&s));
                        }
                        if s.running && ui.button("打开网页").clicked() {
                            let _ = std::process::Command::new("xdg-open")
                                .arg(format!("http://127.0.0.1:{}/", s.port))
                                .spawn();
                        }
                    } else {
                        if ui.button("▶ 启动").clicked() {
                            action = Some(script::start_script(&s, &self.scripts));
                        }
                    }
                    if ui.button("切换到此").clicked() {
                        action = Some(script::start_script(&s, &self.scripts));
                    }
                });

                ui.add_space(8.0);

                // Tab 切换
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Detail, "详情");
                    ui.selectable_value(&mut self.tab, Tab::Tune, "调参");
                    ui.selectable_value(&mut self.tab, Tab::Log, "日志/速度");
                });
                ui.separator();

                match self.tab {
                    Tab::Detail => {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for (k, v) in s.details() {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(k).weak());
                                    ui.monospace(v);
                                });
                            }
                            if !s.model_files.is_empty() {
                                ui.separator();
                                ui.label(egui::RichText::new("模型文件").weak());
                                for m in &s.model_files {
                                    ui.monospace(m);
                                }
                            }
                        });
                    }
                    Tab::Tune => {
                        self.tune_tab(ui, &s);
                    }
                    Tab::Log => {
                        self.log_tab(ui, &s);
                    }
                }
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label(egui::RichText::new("从左侧选择一个模型").weak());
                });
            }

            if let Some(msg) = action {
                self.message = msg;
            }
        });

        // 底部：一键组合按钮
        egui::TopBottomPanel::bottom("combo").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("一键组合").weak());
                if ui.button("聊天+自拍").clicked() {
                    self.message = script::combo("all");
                }
                if ui.button("只聊天").clicked() {
                    self.message = script::combo("chat");
                }
                if ui.button("只自拍").clicked() {
                    self.message = script::combo("draw");
                }
                if ui.button("全部停止").clicked() {
                    self.message = script::combo("stop");
                }
            });
            ui.add_space(4.0);
        });
    }
}

fn filter_button(ui: &mut egui::Ui, label: &str, filter: Filter, current: &mut Filter) {
    let active = *current == filter;
    if ui.selectable_label(active, label).clicked() {
        *current = filter;
    }
}

fn status_card(ui: &mut egui::Ui, label: &str, value: &str, color: egui::Color32) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width(70.0);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(label).size(11.0).weak());
            ui.label(egui::RichText::new(value).size(18.0).color(color).strong());
        });
    });
}

fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    // 尝试加载系统 CJK 字体
    let candidates = [
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Light.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Medium.ttc",
        "/usr/share/fonts/sarasa-gothic/Sarasa-Regular.ttc",
        "/usr/share/fonts/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ];
    for path in candidates {
        if std::path::Path::new(path).exists() {
            if let Ok(bytes) = std::fs::read(path) {
                fonts.font_data.insert(
                    "cjk".to_owned(),
                    egui::FontData::from_owned(bytes),
                );
                for family in [FontFamily::Proportional, FontFamily::Monospace] {
                    fonts.families.entry(family).or_default().push("cjk".to_owned());
                }
                break;
            }
        }
    }
    ctx.set_fonts(fonts);
}
