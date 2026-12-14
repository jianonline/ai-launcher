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

/// 后台缓存目录存在性（8 秒 TTL），避免「常用模型目录」展开时每帧在 UI 线程同步 stat 磁盘。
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
    if let Ok(g) = cell.lock() {
        if let Some((t, v)) = g.get(dir) {
            cached = *v;
            if now.duration_since(*t) < Duration::from_secs(8) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(dir.to_string()))
            .unwrap_or(false);
        if start {
            let owned = dir.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let ok = std::path::Path::new(&owned).is_dir();
                let ts = Instant::now();
                if let Ok(mut g) = cell.lock() {
                    if g.len() > 128 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(owned.clone(), (ts, ok));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&owned);
                }
                ctx2.request_repaint();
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

pub(crate) fn invalidate_common_model_dirs_cache() {
    if let Some(cell) = COMMON_DIRS_CACHE.get() {
        if let Ok(mut g) = cell.lock() {
            *g = None;
        }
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
    if let Ok(g) = cell.lock() {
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
        let ex_owned = existing.to_vec();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _guard = crate::proc::StaticBusyGuard::new(busy);
            let found = discover_common_model_dirs(&ex_owned);
            if let Ok(mut g) = cell.lock() {
                *g = Some((Instant::now(), ex_owned, found));
            }
            ctx2.request_repaint();
        });
    }
    cached
}

/// 缓存同目录视觉文件探测结果（5 秒 TTL，后台异步刷新），避免模型库页面在 UI 线程同步 read_dir。
pub(crate) fn has_mmproj_cached(ctx: &egui::Context, model_path: &str) -> bool {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let mut cached = false;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((t, v)) = g.get(model_path) {
            cached = *v;
            if now.duration_since(*t) < Duration::from_secs(5) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(model_path.to_string()))
            .unwrap_or(false);
        if start {
            let path_owned = model_path.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let found = script::find_mmproj(&path_owned).is_some();
                let ts = Instant::now();
                if let Ok(mut g) = cell.lock() {
                    if g.len() > 256 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(30));
                    }
                    g.insert(path_owned.clone(), (ts, found));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&path_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

