//! 模型库目录、视觉存在性与预计剩余时间 UI 缓存。

use super::*;

/// 格式化预计剩余时间（如 `02:15` 或 `1:05:30`）。
pub(crate) fn fmt_eta(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

struct InFlightGuard<'a> {
    set: &'a std::sync::Mutex<std::collections::HashSet<String>>,
    key: String,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
    }
}

/// 后台缓存目录存在性（30 秒 TTL），避免「常用模型目录」展开时每帧在 UI 线程同步 stat 磁盘。
pub(crate) fn dir_exists_cached(ctx: &egui::Context, dir: &str) -> bool {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let mut cached = true;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((t, v)) = g.get(dir) {
            cached = *v;
            if now.duration_since(*t) < Duration::from_secs(30) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(dir.to_string());
        if start {
            let owned = dir.to_string();
            let ctx2 = ctx.clone();
            enqueue_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: owned.clone(),
                };
                let ok = std::path::Path::new(&owned).is_dir();
                let ts = Instant::now();
                {
                    let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
                    if g.len() >= 128 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        if g.len() >= 128 {
                            g.clear();
                        }
                    }
                    g.insert(owned, (ts, ok));
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

type CommonDirsEntry = (std::time::Instant, Vec<String>, Vec<String>);
static COMMON_DIRS_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<CommonDirsEntry>>> =
    std::sync::OnceLock::new();
static COMMON_DIRS_BUSY: std::sync::OnceLock<std::sync::atomic::AtomicBool> =
    std::sync::OnceLock::new();
static COMMON_DIRS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn invalidate_common_model_dirs_cache() {
    COMMON_DIRS_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Some(cell) = COMMON_DIRS_CACHE.get() {
        *cell.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// 后台异步探测本机常见模型目录（10 秒 TTL），避免 Windows 下休眠盘/网络盘阻塞 UI 渲染。
pub(crate) fn common_model_dirs_cached(ctx: &egui::Context, existing: &[String]) -> Vec<String> {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    let cell = COMMON_DIRS_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    let busy = COMMON_DIRS_BUSY.get_or_init(|| std::sync::atomic::AtomicBool::new(false));
    let now = Instant::now();
    let mut cached = Vec::new();
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((t, ref snap_existing, ref found)) = *g {
            if snap_existing.as_slice() == existing {
                cached = found.clone();
                if now.duration_since(t) < Duration::from_secs(10) {
                    stale = false;
                }
            }
        }
    }
    if stale && !busy.swap(true, Ordering::SeqCst) {
        let gen = COMMON_DIRS_GEN.load(Ordering::SeqCst);
        let ex_owned = existing.to_vec();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _guard = crate::proc::StaticBusyGuard::new(busy);
            let found = discover_common_model_dirs(&ex_owned);
            if COMMON_DIRS_GEN.load(Ordering::SeqCst) == gen {
                *cell.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((Instant::now(), ex_owned, found));
            }
            ctx2.request_repaint();
        });
    }
    cached
}

type HasMmprojMap = std::collections::HashMap<String, (std::time::Instant, bool)>;
static HAS_MMPROJ_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn has_mmproj_cache_cell() -> &'static std::sync::Mutex<HasMmprojMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HasMmprojMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_has_mmproj_cache() {
    HAS_MMPROJ_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    has_mmproj_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// 缓存同目录/跨目录视觉文件探测结果（60 秒 TTL，走共享有界后台池刷新），避免模型库页面卡顿与线程风暴。
pub(crate) fn has_mmproj_cached(ctx: &egui::Context, model_path: &str) -> bool {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = has_mmproj_cache_cell();
    let now = Instant::now();
    let mut cached = false;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((t, v)) = g.get(model_path) {
            cached = *v;
            if now.duration_since(*t) < Duration::from_secs(60) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(model_path.to_string());
        if start {
            let gen = HAS_MMPROJ_GEN.load(Ordering::Acquire);
            let path_owned = model_path.to_string();
            let ctx2 = ctx.clone();
            enqueue_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: path_owned.clone(),
                };
                let found = script::find_mmproj(&path_owned).is_some();
                let ts = Instant::now();
                {
                    let mut g = has_mmproj_cache_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if HAS_MMPROJ_GEN.load(Ordering::Acquire) == gen {
                        if g.len() >= 256 {
                            g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                            if g.len() >= 256 {
                                g.clear();
                            }
                        }
                        g.insert(path_owned, (ts, found));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

