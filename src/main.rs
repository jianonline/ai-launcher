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
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // 设置中文字体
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
        }
    }

    fn refresh(&mut self) {
        self.scripts = script::scan_scripts();
        // 更新运行状态
        let procs = system::all_processes();
        for s in self.scripts.iter_mut() {
            s.running = script::is_running(s, &procs);
        }
        self.status = SystemStatus::probe();
    }

    fn selected_script(&self) -> Option<ModelScript> {
        self.selected.as_ref().and_then(|num| {
            self.scripts.iter().find(|s| s.num == *num).cloned()
        })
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
                        let dot = if s.running { "●" } else { "○" };
                        let color = if s.running {
                            egui::Color32::from_rgb(70, 200, 120)
                        } else {
                            egui::Color32::from_rgb(150, 150, 150)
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
                    let state = if s.running { "运行中" } else { "已停止" };
                    let sc = if s.running {
                        egui::Color32::from_rgb(70, 200, 120)
                    } else {
                        egui::Color32::from_rgb(150, 150, 150)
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
                    if s.running {
                        if ui.button("⏹ 停止").clicked() {
                            action = Some(script::stop_script(&s));
                        }
                        if ui.button("打开网页").clicked() {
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

                ui.add_space(12.0);
                ui.separator();

                // 详情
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
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label(egui::RichText::new("从左侧选择一个模型").weak());
                });
            }

            // 底部：一键组合按钮
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("一键组合").weak());
                if ui.button("聊天+自拍").clicked() {
                    action = Some(script::combo("all"));
                }
                if ui.button("只聊天").clicked() {
                    action = Some(script::combo("chat"));
                }
                if ui.button("只自拍").clicked() {
                    action = Some(script::combo("draw"));
                }
                if ui.button("全部停止").clicked() {
                    action = Some(script::combo("stop"));
                }
            });

            if let Some(msg) = action {
                self.message = msg;
            }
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
