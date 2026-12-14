//! 设置页：基本、引擎管理、网络、关于。

mod about;
mod basic;
mod engines;
mod network;

use crate::*;

impl App {
    /// 独立全宽「引擎」管理页（不再嵌套设置中间二级菜单栏）。
    pub(crate) fn engines_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            theme::icon_label(ui, egui_phosphor::regular::CPU, 18.0, theme::ACCENT);
            ui.label(egui::RichText::new(i18n::t("引擎")).size(17.0).strong());
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .id_salt("engines_standalone_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.settings_engines(ui);
            });
    }

    pub(crate) fn settings_tab(&mut self, ui: &mut egui::Ui) {
        if self.settings_section == 1 {
            self.settings_section = 0;
        }
        let th = theme::Theme::from_ctx(ui.ctx());
        ui.horizontal(|ui| {
            if theme::icon_button(
                ui,
                egui_phosphor::regular::ARROW_LEFT,
                i18n::t("返回"),
                false,
            )
            .clicked()
            {
                self.tab = Tab::Detail;
            }
            ui.add_space(4.0);
            ui.label(egui::RichText::new(i18n::t("设置")).size(16.0).strong());
        });
        ui.add_space(10.0);

        // 左侧卡片式二级菜单（与左下角弹出菜单同源）+ 右侧内容区。
        let sections = crate::ui::panels::nav_rail::settings_submenu_items();
        let mut picked: Option<usize> = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(236.0);
                theme::card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(
                        egui::RichText::new(i18n::t("设置"))
                            .size(12.0)
                            .color(th.text_weak)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    for (idx, icon, title, subtitle) in sections {
                        if theme::submenu_item(ui, icon, title, subtitle, self.settings_section == idx)
                            .clicked()
                        {
                            picked = Some(idx);
                        }
                    }
                });
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(2.0);
                        match self.settings_section {
                            0 => self.settings_basic(ui),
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

    /// 判断当前是否有任意 llama.cpp 脚本、模型库直启实例或后台调优/测速/启停任务正在运行。
    pub(super) fn any_llama_active(&self) -> bool {
        use std::sync::atomic::Ordering;
        if self.engine_action_busy()
            || self.tune_busy.load(Ordering::SeqCst)
            || self.bench_busy.load(Ordering::SeqCst)
            || self.bench_running
        {
            return true;
        }
        if self.scripts.iter().any(|s| {
            s.kind == script::ScriptKind::Llama
                && (s.running || s.loading || self.launching.contains(&script::script_key(s)))
        }) {
            return true;
        }
        self.model_store.models.iter().any(|m| {
            if script::resolve_engine(m) == "strata" {
                return false;
            }
            let (r, l, _) = self.model_state(m);
            r || l || self.launching.contains(&format!("m:{}", m.name))
        })
    }

    /// 判断当前是否有任意 Strata 脚本、模型库直启实例或后台调参/对比/启停任务正在运行。
    pub(super) fn any_strata_active(&self) -> bool {
        use std::sync::atomic::Ordering;
        if self.engine_action_busy() || self.strata_tune_busy.load(Ordering::SeqCst) {
            return true;
        }
        if self.scripts.iter().any(|s| {
            s.kind == script::ScriptKind::Strata
                && (s.running || s.loading || self.launching.contains(&script::script_key(s)))
        }) {
            return true;
        }
        self.model_store.models.iter().any(|m| {
            if script::resolve_engine(m) != "strata" {
                return false;
            }
            let (r, l, _) = self.model_state(m);
            r || l || self.launching.contains(&format!("m:{}", m.name))
        })
    }
}

static STRATA_ENGINE_EXE_GEN: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

fn strata_engine_exe_cache(
) -> &'static std::sync::Mutex<(Option<std::time::Instant>, Option<String>)> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<(Option<std::time::Instant>, Option<String>)>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new((None, None)))
}

/// 清空设置页 Strata 引擎路径缓存（在切换/清空路径、重扫目录或自动安装完成后调用）。
pub(crate) fn invalidate_strata_engine_exe_cache() {
    STRATA_ENGINE_EXE_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    *strata_engine_exe_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = (None, None);
}

/// 缓存 Strata 引擎可执行文件探测结果（5 秒 TTL，后台异步刷新），避免设置页 UI 线程同步 read_dir。
pub(super) fn strata_engine_exe_cached(ctx: &egui::Context) -> Option<String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    static PROBING: AtomicBool = AtomicBool::new(false);
    let cell = strata_engine_exe_cache();
    let now = Instant::now();
    let cached: Option<String>;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        cached = g.1.clone();
        if let Some(t) = g.0 {
            if now.duration_since(t) < Duration::from_secs(5) {
                stale = false;
            }
        }
    }
    if stale && !PROBING.swap(true, Ordering::SeqCst) {
        let gen = STRATA_ENGINE_EXE_GEN.load(Ordering::SeqCst);
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _guard = crate::proc::StaticBusyGuard::new(&PROBING);
            let val = crate::system::strata_engine_exe().map(|p| p.display().to_string());
            if STRATA_ENGINE_EXE_GEN.load(Ordering::SeqCst) == gen {
                *cell.lock().unwrap_or_else(|e| e.into_inner()) = (Some(Instant::now()), val);
            }
            ctx2.request_repaint();
        });
    }
    cached
}
