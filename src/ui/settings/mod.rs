//! 设置页：基本、引擎管理、网络、关于。

mod about;
mod basic;
mod engines;
mod network;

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
