//! 文件状态、GGUF 元数据、伴生文件与脚本健康度的带 TTL 异步缓存。

use crate::*;
use super::vram::*;

type CacheQueue = (
    std::sync::Mutex<std::collections::VecDeque<Box<dyn FnOnce() + Send>>>,
    std::sync::Condvar,
);

fn spawn_cache_pool(prefix: &'static str, threads: usize) -> &'static CacheQueue {
    let q: &'static CacheQueue = Box::leak(Box::new((
        std::sync::Mutex::new(std::collections::VecDeque::new()),
        std::sync::Condvar::new(),
    )));
    for idx in 0..threads {
        let _ = std::thread::Builder::new()
            .name(format!("{}-{}", prefix, idx))
            .spawn(move || loop {
                let task = {
                    let (lock, cv) = q;
                    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while g.is_empty() {
                        g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                    }
                    g.pop_front()
                };
                if let Some(f) = task {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
                }
            });
    }
    q
}

fn push_cache_job(pool: &'static CacheQueue, job: impl FnOnce() + Send + 'static) {
    let (lock, cv) = pool;
    {
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        g.push_back(Box::new(job));
    }
    cv.notify_one();
}

/// 快速元数据工作池（固定 3 条线程）：仅处理单文件 stat / tail 等轻量查询，避免被慢速目录扫描饿死。
pub(crate) fn enqueue_cache_job(job: impl FnOnce() + Send + 'static) {
    static META_POOL: std::sync::OnceLock<&'static CacheQueue> = std::sync::OnceLock::new();
    let pool = *META_POOL.get_or_init(|| spawn_cache_pool("ai-launcher-cache-meta", 3));
    push_cache_job(pool, job);
}

/// 重型扫描工作池（固定 3 条线程）：处理目录扫描、GGUF 头解析、伴生/分片探测、Strata 配置探测与脚本健康检查。
fn enqueue_heavy_cache_job(job: impl FnOnce() + Send + 'static) {
    static SCAN_POOL: std::sync::OnceLock<&'static CacheQueue> = std::sync::OnceLock::new();
    let pool = *SCAN_POOL.get_or_init(|| spawn_cache_pool("ai-launcher-cache-scan", 3));
    push_cache_job(pool, job);
}

/// 合并突发缓存回填的 UI 重绘请求（约 20Hz），避免 100 次缓存完成触发 100 次连续全量重绘。
pub(crate) fn notify_cache_repaint(ctx: &egui::Context) {
    ctx.request_repaint_after(std::time::Duration::from_millis(50));
}

/// RAII 守卫：后台探测线程正常结束或发生 panic 时均自动从 `IN_FLIGHT` 移除键，防止永久卡死无法刷新。
struct InFlightGuard<'a, K: Eq + std::hash::Hash> {
    set: &'a std::sync::Mutex<std::collections::HashSet<K>>,
    key: Option<K>,
}

impl<K: Eq + std::hash::Hash> Drop for InFlightGuard<'_, K> {
    fn drop(&mut self) {
        if let Some(k) = self.key.take() {
            let mut g = self.set.lock().unwrap_or_else(|e| e.into_inner());
            g.remove(&k);
        }
    }
}

/// 缓存超限时先淘汰过期条目；若突发扫描导致全部条目均在 TTL 内仍超限，则清空兜底，防止内存无界增长。
fn evict_if_over_cap<K, V, F>(map: &mut std::collections::HashMap<K, V>, cap: usize, keep_fresh: F)
where
    F: Fn(&V) -> bool,
{
    if map.len() >= cap {
        map.retain(|_, v| keep_fresh(v));
        if map.len() >= cap {
            map.clear();
        }
    }
}

/// 带 4 秒 TTL 的文件存在性检查缓存（避免每帧在休眠机械盘/SMB 共享盘上重复 stat mmproj 路径）。
fn file_exists_cache_cell(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, bool)>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, (std::time::Instant, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn file_exists_cached(path: &str) -> bool {
    use std::time::{Duration, Instant};
    let raw = path.trim();
    if raw.is_empty() {
        return false;
    }
    let key = script::norm_path_cmp(raw);
    let cell = file_exists_cache_cell();
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, exists)) = g.get(&key) {
            if now.duration_since(*at) < Duration::from_secs(4) {
                return *exists;
            }
        }
    }
    let exists = std::path::Path::new(raw).is_file();
    let ts = Instant::now();
    {
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        evict_if_over_cap(&mut g, 512, |(at, _)| ts.duration_since(*at) < Duration::from_secs(4));
        g.insert(key, (ts, exists));
    }
    exists
}

fn path_exists_cache_cell(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, bool)>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, (std::time::Instant, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn file_size_cache_cell(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, u64)>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, (std::time::Instant, u64)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_file_exists_cache(path: &str) {
    let raw = path.trim();
    if raw.is_empty() {
        return;
    }
    let key = script::norm_path_cmp(raw);
    FILE_EXISTS_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    FILE_SIZE_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    file_exists_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    path_exists_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    file_size_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
}

static FILE_EXISTS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static FILE_SIZE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 异步后台缓存文件存在性（30 秒 TTL），供模型库卡片等高频 UI 路径零阻塞读取；
/// 首次尚未探测完时返回 `true`（避免闪烁误报红标），探测完成后自动触发合并重绘。
pub(crate) fn file_exists_async_cached(ctx: &egui::Context, path: &str) -> bool {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let raw = path.trim();
    if raw.is_empty() {
        return false;
    }
    let key = script::norm_path_cmp(raw);
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = file_exists_cache_cell();
    let now = Instant::now();
    let mut cached = true;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, exists)) = g.get(&key) {
            cached = *exists;
            if now.duration_since(*at) < Duration::from_secs(30) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = FILE_EXISTS_GEN.load(Ordering::Acquire);
            let p_owned = raw.to_string();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let exists = std::path::Path::new(&p_owned).is_file();
                let ts = Instant::now();
                {
                    let mut g = file_exists_cache_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if FILE_EXISTS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 512, |(at, _)| ts.duration_since(*at) < Duration::from_secs(120));
                        g.insert(k_owned, (ts, exists));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

/// 异步后台缓存文件/目录字节大小（60 秒 TTL），供模型库显存估算零 UI 阻塞使用。
pub(crate) fn file_size_async_cached(ctx: &egui::Context, path: &str) -> u64 {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let raw = path.trim();
    if raw.is_empty() {
        return 0;
    }
    let key = script::norm_path_cmp(raw);
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = file_size_cache_cell();
    let now = Instant::now();
    let mut cached = 0u64;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(at, sz)) = g.get(&key) {
            cached = sz;
            if now.duration_since(at) < Duration::from_secs(60) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = FILE_SIZE_GEN.load(Ordering::Acquire);
            let p_owned = raw.to_string();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let sz = match std::fs::metadata(&p_owned) {
                    Ok(m) if m.is_file() => m.len(),
                    Ok(m) if m.is_dir() => std::fs::read_dir(&p_owned)
                        .ok()
                        .map(|rd| {
                            rd.flatten()
                                .filter_map(|e| std::fs::metadata(e.path()).ok())
                                .filter(|em| em.is_file())
                                .map(|em| em.len())
                                .fold(0u64, u64::saturating_add)
                        })
                        .unwrap_or(0),
                    _ => 0,
                };
                let ts = Instant::now();
                {
                    let mut g = file_size_cache_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if FILE_SIZE_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned, (ts, sz));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

/// 带 10 秒 TTL 的 `llama_dir_resolved` 缓存（仅在 `configured` 留空需读 `current.txt` 时缓存，避免模型库每帧读盘）。
pub(crate) fn llama_dir_resolved_cached(configured: &str) -> String {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let c = configured.trim();
    if !c.is_empty() {
        return c.to_string();
    }
    static CACHE: OnceLock<Mutex<Option<(Instant, String)>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(None));
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, ref val)) = *g {
            if now.duration_since(at) < Duration::from_secs(10) {
                return val.clone();
            }
        }
    }
    let val = script::llama_dir_resolved("");
    *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some((now, val.clone()));
    val
}

/// 带 4 秒 TTL 的路径存在性检查缓存（同时兼容文件与目录，如 Strata 0.2.29 的 `mtp-rt-blk40/` 与 `tokenizer/` 目录）。
pub(crate) fn path_exists_cached(path: &str) -> bool {
    use std::time::{Duration, Instant};
    let raw = path.trim();
    if raw.is_empty() {
        return false;
    }
    let key = script::norm_path_cmp(raw);
    let cell = path_exists_cache_cell();
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, exists)) = g.get(&key) {
            if now.duration_since(*at) < Duration::from_secs(4) {
                return *exists;
            }
        }
    }
    let exists = std::path::Path::new(raw).exists();
    let ts = Instant::now();
    {
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        evict_if_over_cap(&mut g, 512, |(at, _)| ts.duration_since(*at) < Duration::from_secs(4));
        g.insert(key, (ts, exists));
    }
    exists
}

type ModelFileStatusMap = std::collections::HashMap<String, (std::time::Instant, bool, u64)>;

static MODEL_FILE_STATUS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 异步后台缓存模型文件的存在性与字节大小（10 秒 TTL），避免侧边栏/模型库在 NAS 或机械盘上每帧同步 stat。
/// 首次尚未探测完时返回 `None`（UI 视作正常不误报红标），探测完成后返回 `Some((exists, file_size))`。
fn model_file_status_cell() -> &'static std::sync::Mutex<ModelFileStatusMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ModelFileStatusMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn model_file_status_cached(ctx: &egui::Context, path: &str) -> Option<(bool, u64)> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let raw = path.trim();
    if raw.is_empty() {
        return Some((false, 0));
    }
    let key = script::norm_path_cmp(raw);
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = model_file_status_cell();
    let now = Instant::now();
    let mut cached: Option<(bool, u64)> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, exists, sz)) = g.get(&key) {
            cached = Some((*exists, *sz));
            if now.duration_since(*at) < Duration::from_secs(60) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = MODEL_FILE_STATUS_GEN.load(Ordering::Acquire);
            let p_owned = raw.to_string();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let p = std::path::Path::new(&p_owned);
                let (exists, sz) = match std::fs::metadata(p) {
                    Ok(m) if m.is_file() => {
                        let total = total_model_file_size(p);
                        (true, if total > 0 { total } else { m.len() })
                    }
                    _ => (false, 0),
                };
                let ts = Instant::now();
                {
                    let mut g = model_file_status_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if MODEL_FILE_STATUS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 512, |(t, _, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned, (ts, exists, sz));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

pub(crate) fn invalidate_model_file_status_cache(path: &str) {
    use std::sync::atomic::Ordering;
    let raw = path.trim();
    if raw.is_empty() {
        return;
    }
    let key = script::norm_path_cmp(raw);
    MODEL_FILE_STATUS_GEN.fetch_add(1, Ordering::AcqRel);
    model_file_status_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    sibling_mmproj_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    script::invalidate_companion_dir_snapshot();
    crate::ui::library::invalidate_has_mmproj_cache();
    invalidate_gguf_meta_cache(raw);
    invalidate_model_companions_cache(raw);
    invalidate_resolved_shards_cache(raw);
    invalidate_file_exists_cache(raw);
}


/// 缓存单个文件的字节大小（10 秒 TTL），供显存估算计入 `--mmproj` / `--shard` / `--ple-gguf` / `--ngram` 体积。
#[allow(dead_code)]
pub(crate) fn file_size_cached(path: &str) -> u64 {
    use std::time::{Duration, Instant};
    let raw = path.trim();
    if raw.is_empty() {
        return 0;
    }
    let key = script::norm_path_cmp(raw);
    let cell = file_size_cache_cell();
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(at, sz)) = g.get(&key) {
            if now.duration_since(at) < Duration::from_secs(10) {
                return sz;
            }
        }
    }
    let sz = match std::fs::metadata(raw) {
        Ok(m) if m.is_file() => m.len(),
        Ok(m) if m.is_dir() => std::fs::read_dir(raw)
            .ok()
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| std::fs::metadata(e.path()).ok())
                    .filter(|em| em.is_file())
                    .map(|em| em.len())
                    .fold(0u64, u64::saturating_add)
            })
            .unwrap_or(0),
        _ => 0,
    };
    let ts = Instant::now();
    {
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(60));
        g.insert(key, (ts, sz));
    }
    sz
}


type SiblingMmprojMap = std::collections::HashMap<String, (std::time::Instant, Vec<String>)>;

fn sibling_mmproj_cache_cell() -> &'static std::sync::Mutex<SiblingMmprojMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<SiblingMmprojMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 异步后台缓存同目录可用视觉投影文件列表（10 秒 TTL），供详情页「快速切换视觉」菜单使用。
pub(crate) fn sibling_mmproj_cached(ctx: &egui::Context, model_path: &str) -> Vec<String> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let raw = model_path.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let key = script::norm_path_cmp(raw);
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = sibling_mmproj_cache_cell();
    let now = Instant::now();
    let mut cached: Vec<String> = Vec::new();
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, list)) = g.get(&key) {
            cached = list.clone();
            if now.duration_since(*at) < Duration::from_secs(60) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = MODEL_FILE_STATUS_GEN.load(Ordering::Acquire);
            let p_owned = raw.to_string();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let list = script::find_all_mmproj_in_dirs(&p_owned, &script::global_model_dirs());
                let ts = Instant::now();
                {
                    let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
                    if MODEL_FILE_STATUS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned, (ts, list));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

type GgufMetaCacheMap = std::collections::HashMap<String, (std::time::Instant, Option<script::GgufMeta>)>;

static GGUF_META_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn gguf_meta_cache_cell() -> &'static std::sync::Mutex<GgufMetaCacheMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<GgufMetaCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_gguf_meta_cache(path: &str) {
    use std::sync::atomic::Ordering;
    let raw = path.trim();
    if raw.is_empty() {
        return;
    }
    let key = script::norm_path_cmp(raw);
    GGUF_META_GEN.fetch_add(1, Ordering::AcqRel);
    gguf_meta_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
}

/// 异步后台缓存 GGUF 头部元数据（30 秒 TTL），避免详情页每帧同步解析文件头。
pub(crate) fn gguf_meta_cached(ctx: &egui::Context, path: &str) -> Option<script::GgufMeta> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let raw = path.trim();
    if raw.is_empty() || script::is_strata_file(raw) {
        return None;
    }
    let key = script::norm_path_cmp(raw);
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = gguf_meta_cache_cell();
    let now = Instant::now();
    let mut cached: Option<script::GgufMeta> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, meta)) = g.get(&key) {
            cached = meta.clone();
            if now.duration_since(*at) < Duration::from_secs(120) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = GGUF_META_GEN.load(Ordering::Acquire);
            let p_owned = raw.to_string();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let meta = script::read_gguf_meta(&p_owned);
                let ts = Instant::now();
                {
                    let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
                    if GGUF_META_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(240));
                        g.insert(k_owned, (ts, meta));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

type ModelCompanionsCacheMap = std::collections::HashMap<String, (std::time::Instant, script::ModelCompanions)>;

static MODEL_COMPANIONS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn model_companions_cache_cell() -> &'static std::sync::Mutex<ModelCompanionsCacheMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ModelCompanionsCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_model_companions_cache(path: &str) {
    use std::sync::atomic::Ordering;
    let raw = path.trim();
    if raw.is_empty() {
        return;
    }
    let key = script::norm_path_cmp(raw);
    MODEL_COMPANIONS_GEN.fetch_add(1, Ordering::AcqRel);
    model_companions_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
}

/// 异步后台缓存同目录 Qwen4 / Strata 伴随组件（PLE、MTP、N-gram、Tokenizer，10 秒 TTL）。
pub(crate) fn model_companions_cached(ctx: &egui::Context, model_path: &str) -> script::ModelCompanions {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let raw = model_path.trim();
    if raw.is_empty() {
        return script::ModelCompanions::default();
    }
    let key = script::norm_path_cmp(raw);
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = model_companions_cache_cell();
    let now = Instant::now();
    let mut cached = script::ModelCompanions::default();
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, comp)) = g.get(&key) {
            cached = comp.clone();
            if now.duration_since(*at) < Duration::from_secs(60) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = MODEL_COMPANIONS_GEN.load(Ordering::Acquire);
            let p_owned = raw.to_string();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let comp = script::find_model_companions_in_dirs(&p_owned, &script::global_model_dirs());
                let ts = Instant::now();
                {
                    let mut g = model_companions_cache_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if MODEL_COMPANIONS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned, (ts, comp));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

type ResolvedShardsCacheMap =
    std::collections::HashMap<String, (std::time::Instant, Option<script::ResolvedShardSummary>)>;

static RESOLVED_SHARDS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn resolved_shards_cache_cell() -> &'static std::sync::Mutex<ResolvedShardsCacheMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ResolvedShardsCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn resolved_shards_cache_key(
    path: &str,
    overrides: &std::collections::BTreeMap<u32, String>,
    legacy_shard: &str,
) -> String {
    let mut k = format!(
        "{}|{}|",
        script::norm_path_cmp(path),
        script::norm_path_cmp(legacy_shard)
    );
    for (idx, val) in overrides {
        k.push_str(&format!("{}={};", idx, script::norm_path_cmp(val)));
    }
    k
}

pub(crate) fn invalidate_resolved_shards_cache(path: &str) {
    use std::sync::atomic::Ordering;
    let raw = path.trim();
    if raw.is_empty() {
        return;
    }
    let prefix = format!("{}|", script::norm_path_cmp(raw));
    RESOLVED_SHARDS_GEN.fetch_add(1, Ordering::AcqRel);
    resolved_shards_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|k, _| !k.starts_with(&prefix));
}

/// 当模型目录列表变更时统一清空跨目录伴随与分片探测缓存，触发下一帧重算。
pub(crate) fn invalidate_all_companion_caches() {
    use std::sync::atomic::Ordering;
    script::invalidate_companion_dir_snapshot();
    crate::ui::library::invalidate_has_mmproj_cache();
    MODEL_FILE_STATUS_GEN.fetch_add(1, Ordering::AcqRel);
    MODEL_COMPANIONS_GEN.fetch_add(1, Ordering::AcqRel);
    RESOLVED_SHARDS_GEN.fetch_add(1, Ordering::AcqRel);
    FILE_EXISTS_GEN.fetch_add(1, Ordering::AcqRel);
    FILE_SIZE_GEN.fetch_add(1, Ordering::AcqRel);
    sibling_mmproj_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    model_companions_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    resolved_shards_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    model_file_status_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    file_exists_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    path_exists_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    file_size_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    invalidate_matched_strata_cfg_cache();
}

/// 异步后台缓存分片 GGUF 跨目录自动复用与手动覆盖解析结果（60 秒 TTL）。
pub(crate) fn resolved_model_shards_cached(
    ctx: &egui::Context,
    model_path: &str,
    shard_overrides: &std::collections::BTreeMap<u32, String>,
    legacy_shard: &str,
) -> Option<script::ResolvedShardSummary> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let mp = model_path.trim();
    if mp.is_empty() {
        return None;
    }
    let fname = std::path::Path::new(mp).file_name().and_then(|n| n.to_str())?;
    parse_gguf_shard_parts(fname)?;
    let key = resolved_shards_cache_key(mp, shard_overrides, legacy_shard);
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = resolved_shards_cache_cell();
    let now = Instant::now();
    let mut cached: Option<script::ResolvedShardSummary> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, st)) = g.get(&key) {
            cached = st.clone();
            if now.duration_since(*at) < Duration::from_secs(60) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = RESOLVED_SHARDS_GEN.load(Ordering::Acquire);
            let mp_owned = mp.to_string();
            let ov_owned = shard_overrides.clone();
            let leg_owned = legacy_shard.to_string();
            let dirs_owned = script::global_model_dirs();
            let key_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(key_owned.clone()),
                };
                let st = script::resolve_model_shards(&mp_owned, &ov_owned, &leg_owned, &dirs_owned);
                let ts = Instant::now();
                {
                    let mut g = resolved_shards_cache_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if RESOLVED_SHARDS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(key_owned, (ts, st));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

type MatchedStrataCfgMap = std::collections::HashMap<String, (std::time::Instant, Option<std::path::PathBuf>)>;

static MATCHED_STRATA_CFG_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn matched_strata_cfg_cell() -> &'static std::sync::Mutex<MatchedStrataCfgMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<MatchedStrataCfgMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_matched_strata_cfg_cache() {
    use std::sync::atomic::Ordering;
    MATCHED_STRATA_CFG_GEN.fetch_add(1, Ordering::AcqRel);
    script::invalidate_strata_config_match_cache();
    matched_strata_cfg_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// 异步后台缓存模型关联的本机已安装 `strata-*.json`（15 秒 TTL），避免详情/调参页每帧扫盘。
pub(crate) fn matched_strata_cfg_cached(
    ctx: &egui::Context,
    model_path: &str,
    strata_bin: &str,
) -> Option<std::path::PathBuf> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let mp = model_path.trim();
    if mp.is_empty() {
        return None;
    }
    let key = format!(
        "{}|{}",
        crate::script::norm_path_cmp(mp),
        crate::script::norm_path_cmp(strata_bin.trim())
    );
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = matched_strata_cfg_cell();
    let now = Instant::now();
    let mut cached: Option<std::path::PathBuf> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, res)) = g.get(&key) {
            cached = res.clone();
            if now.duration_since(*at) < Duration::from_secs(45) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = MATCHED_STRATA_CFG_GEN.load(Ordering::Acquire);
            let mp_owned = mp.to_string();
            let sb_owned = strata_bin.trim().to_string();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let res = script::find_installed_strata_config_for_model(&mp_owned, &sb_owned);
                let ts = Instant::now();
                {
                    let mut g = matched_strata_cfg_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if MATCHED_STRATA_CFG_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 128, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned.clone(), (ts, res));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

type StrataCfgCompanionsMap = std::collections::HashMap<String, (std::time::Instant, Vec<(String, String, bool)>)>;

static STRATA_CFG_COMPANIONS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn strata_cfg_companions_cell() -> &'static std::sync::Mutex<StrataCfgCompanionsMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<StrataCfgCompanionsMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

type StrataCfgLegacyQ4Map = std::collections::HashMap<String, (std::time::Instant, bool)>;

fn strata_cfg_legacy_q4_cell() -> &'static std::sync::Mutex<StrataCfgLegacyQ4Map> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<StrataCfgLegacyQ4Map>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

type StrataCfgShapeMap = std::collections::HashMap<String, (std::time::Instant, String)>;

fn strata_cfg_shape_cell() -> &'static std::sync::Mutex<StrataCfgShapeMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<StrataCfgShapeMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

type StrataCfgEffortShapeMap =
    std::collections::HashMap<String, (std::time::Instant, Option<String>)>;

fn strata_cfg_effort_shape_cell() -> &'static std::sync::Mutex<StrataCfgEffortShapeMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<StrataCfgEffortShapeMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_strata_cfg_companions_cache(cfg_path: &std::path::Path) {
    use std::sync::atomic::Ordering;
    let key = crate::script::norm_path_cmp(&cfg_path.display().to_string());
    STRATA_CFG_COMPANIONS_GEN.fetch_add(1, Ordering::AcqRel);
    strata_cfg_companions_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    strata_cfg_legacy_q4_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    strata_cfg_shape_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    strata_cfg_effort_shape_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
}

/// 异步后台缓存 Strata JSON 可确认的 effort 家族（`Some("")` 表示已确认为主引擎 Qwen，`None` 表示加载中或未知），避免调参页每帧读盘。
pub(crate) fn strata_cfg_effort_shape_cached(
    ctx: &egui::Context,
    cfg_path: &std::path::Path,
) -> Option<String> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = crate::script::norm_path_cmp(&cfg_path.display().to_string());
    if key.is_empty() {
        return None;
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = strata_cfg_effort_shape_cell();
    let now = Instant::now();
    let mut cached: Option<String> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, val)) = g.get(&key) {
            cached = val.clone();
            if now.duration_since(*at) < Duration::from_secs(30) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = STRATA_CFG_COMPANIONS_GEN.load(Ordering::Acquire);
            let p_owned = cfg_path.to_path_buf();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let val = script::identify_strata_config(&p_owned)
                    .filter(|si| si.cli_family.is_some())
                    .map(|si| si.shape);
                let ts = Instant::now();
                {
                    let mut g = strata_cfg_effort_shape_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if STRATA_CFG_COMPANIONS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 128, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned, (ts, val));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

/// 异步后台缓存 Strata JSON 识别出的 shape 代号（30 秒 TTL），避免调参页每帧同步读盘解析 JSON。
pub(crate) fn strata_cfg_shape_cached(ctx: &egui::Context, cfg_path: &std::path::Path) -> String {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = crate::script::norm_path_cmp(&cfg_path.display().to_string());
    if key.is_empty() {
        return String::new();
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = strata_cfg_shape_cell();
    let now = Instant::now();
    let mut cached = String::new();
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, val)) = g.get(&key) {
            cached = val.clone();
            if now.duration_since(*at) < Duration::from_secs(30) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = STRATA_CFG_COMPANIONS_GEN.load(Ordering::Acquire);
            let p_owned = cfg_path.to_path_buf();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let val = script::identify_strata_config(&p_owned)
                    .map(|si| si.shape)
                    .unwrap_or_default();
                let ts = Instant::now();
                {
                    let mut g = strata_cfg_shape_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if STRATA_CFG_COMPANIONS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 128, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned, (ts, val));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

/// 异步后台缓存 Strata JSON 是否指向旧版 `strata-q4-lite`（30 秒 TTL），避免调参页每帧同步读盘解析 JSON。
pub(crate) fn strata_cfg_legacy_q4_cached(ctx: &egui::Context, cfg_path: &std::path::Path) -> bool {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = crate::script::norm_path_cmp(&cfg_path.display().to_string());
    if key.is_empty() {
        return false;
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = strata_cfg_legacy_q4_cell();
    let now = Instant::now();
    let mut cached = false;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(at, val)) = g.get(&key) {
            cached = val;
            if now.duration_since(at) < Duration::from_secs(30) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = STRATA_CFG_COMPANIONS_GEN.load(Ordering::Acquire);
            let p_owned = cfg_path.to_path_buf();
            let k_owned = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let val = script::strata_cfg_uses_legacy_q4_lite(&p_owned);
                let ts = Instant::now();
                {
                    let mut g = strata_cfg_legacy_q4_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if STRATA_CFG_COMPANIONS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 128, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned, (ts, val));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

/// 异步后台缓存 Strata 运行配置 JSON 中关联的组件与存在状态（30 秒 TTL），避免详情页每帧同步读盘。
pub(crate) fn strata_cfg_companions_cached(
    ctx: &egui::Context,
    cfg_path: &std::path::Path,
) -> Vec<(String, String, bool)> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = crate::script::norm_path_cmp(&cfg_path.display().to_string());
    if key.is_empty() {
        return Vec::new();
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = strata_cfg_companions_cell();
    let now = Instant::now();
    let mut cached: Vec<(String, String, bool)> = Vec::new();
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, list)) = g.get(&key) {
            cached = list.clone();
            if now.duration_since(*at) < Duration::from_secs(30) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = STRATA_CFG_COMPANIONS_GEN.load(Ordering::Acquire);
            let p_owned = cfg_path.to_path_buf();
            let k_owned = key.clone();
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(k_owned.clone()),
                };
                let list = script::load_strata_config_companions(&p_owned);
                let ts = Instant::now();
                {
                    let mut g = strata_cfg_companions_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if STRATA_CFG_COMPANIONS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 128, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(k_owned.clone(), (ts, list));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

pub(crate) fn companion_display_label(label: &str) -> &str {
    match label {
        "模型" | "主模型" => i18n::t("模型"),
        "视觉" => i18n::t("视觉"),
        "分片2" => i18n::t("分片2"),
        other => other,
    }
}

/// 同步校验单个脚本的外部引用是否有效（脚本文件、主模型、Strata 运行配置、视觉/分片伴随文件）。
/// 返回 `None` 表示健康，`Some(原因)` 表示已失效。
pub(crate) fn check_script_health(path: &std::path::Path, kind: script::ScriptKind) -> Option<String> {
    if !path.is_file() {
        return Some(i18n::t("脚本文件已缺失").to_string());
    }
    let Some(content) = script::read_script_text(path) else {
        return Some(i18n::t("脚本文件无法读取（可能被占用或无权限）").to_string());
    };
    let parent = path.parent();
    let resolve_rel = |raw: &str| -> std::path::PathBuf {
        let p = std::path::Path::new(raw);
        if p.is_absolute() {
            p.to_path_buf()
        } else if let Some(dir) = parent {
            dir.join(p)
        } else {
            p.to_path_buf()
        }
    };
    match kind {
        script::ScriptKind::Strata => {
            if let Some(cfg) = parent.and_then(|d| script::strata_run_config_path(&content, d)) {
                if !cfg.is_file() {
                    return Some(crate::tf!("Strata 运行配置缺失：{}", cfg.display()));
                }
                let vis_enabled = script::load_strata_vision_from_config(&cfg)
                    .map(|v| v.enabled)
                    .unwrap_or(true);
                let mtp_off = script::load_strata_extra_from_config(&cfg)
                    .is_some_and(|e| e.qwen4_mtp_mode.eq_ignore_ascii_case("off"));
                let strata_params = script::load_strata_params_from_config(&cfg);
                let drafting_mode = strata_params
                    .as_ref()
                    .map(|p| p.drafting.trim().to_ascii_lowercase())
                    .unwrap_or_default();
                let draft_flag_off = strata_params
                    .as_ref()
                    .is_some_and(|p| p.draft.trim().eq_ignore_ascii_case("off"));
                for (label, cpath, exists) in script::load_strata_config_companions(&cfg) {
                    if exists {
                        continue;
                    }
                    if label == "视觉" && !vis_enabled {
                        continue;
                    }
                    let draft_off = draft_flag_off
                        || matches!(drafting_mode.as_str(), "off" | "none" | "disabled");
                    let draft_is_dflash = matches!(drafting_mode.as_str(), "dflash2" | "dflash");
                    if label == "MTP" && (mtp_off || draft_off || draft_is_dflash) {
                        continue;
                    }
                    if label == "DFlash2" && (draft_off || drafting_mode == "mtp") {
                        continue;
                    }
                    let disp = companion_display_label(&label);
                    return Some(crate::tf!("Strata 配置组件缺失（{}）：{}", disp, cpath));
                }
            } else if let Some(mp) = script::extract_model_path_in(&content, parent) {
                let low = mp.to_ascii_lowercase();
                let looks_path = mp.contains('/')
                    || mp.contains('\\')
                    || low.ends_with(".gguf")
                    || low.ends_with(".strata");
                if looks_path
                    && !mp.contains('%')
                    && !mp.contains('$')
                    && !resolve_rel(&mp).is_file()
                {
                    return Some(crate::tf!("模型文件缺失：{}", mp));
                }
            }
        }
        script::ScriptKind::Llama => {
            let tp = script::TuneParams::from_content_in(&content, parent);
            if let Some(mp) = script::extract_model_path_in(&content, parent) {
                if !mp.contains('%') && !mp.contains('$') {
                    let mp_path = resolve_rel(&mp);
                    if !mp_path.is_file() {
                        return Some(crate::tf!("模型文件缺失：{}", mp));
                    }
                    if let Some(st) = check_gguf_shards(&mp_path) {
                        let sh_trim = tp.shard.trim();
                        let shard_covered = st.missing.len() == 1
                            && !sh_trim.is_empty()
                            && !sh_trim.contains('%')
                            && !sh_trim.contains('$')
                            && resolve_rel(sh_trim).is_file();
                        if !st.missing.is_empty() && !shard_covered {
                            return Some(crate::tf!(
                                "分片模型不完整（{}/{}），缺少：{}",
                                st.present,
                                st.total,
                                format_missing_shards(&st.missing)
                            ));
                        }
                    }
                }
            }
            if !tp.vision.trim().eq_ignore_ascii_case("off") {
                let mm = tp.mmproj.trim();
                if !mm.is_empty()
                    && !mm.contains('%')
                    && !mm.contains('$')
                    && !resolve_rel(mm).is_file()
                {
                    return Some(crate::tf!("视觉文件缺失：{}", mm));
                }
            }
            let sh = tp.shard.trim();
            if !sh.is_empty()
                && !sh.contains('%')
                && !sh.contains('$')
                && !resolve_rel(sh).is_file()
            {
                return Some(crate::tf!("伴随分片 (--shard) 缺失：{}", sh));
            }
        }
        _ => {}
    }
    None
}

type ScriptHealthKey = (String, script::ScriptKind);
type ScriptHealthMap =
    std::collections::HashMap<ScriptHealthKey, (std::time::Instant, Option<String>)>;

static SCRIPT_HEALTH_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn script_health_cache_cell() -> &'static std::sync::Mutex<ScriptHealthMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ScriptHealthMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_script_health_cache(path: &std::path::Path) {
    use std::sync::atomic::Ordering;
    let norm = crate::script::norm_path_cmp(&path.display().to_string());
    SCRIPT_HEALTH_GEN.fetch_add(1, Ordering::AcqRel);
    script_health_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(p, _), _| p != &norm);
}

/// 异步后台缓存脚本健康状态（10 秒 TTL），避免侧边栏与详情页每帧同步读盘。
pub(crate) fn script_health_cached(
    ctx: &egui::Context,
    path: &std::path::Path,
    kind: script::ScriptKind,
) -> Option<String> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static IN_FLIGHT: OnceLock<Mutex<HashSet<ScriptHealthKey>>> = OnceLock::new();
    let cell = script_health_cache_cell();
    let key = (crate::script::norm_path_cmp(&path.display().to_string()), kind);
    let now = Instant::now();
    let mut cached: Option<String> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, res)) = g.get(&key) {
            cached = res.clone();
            if now.duration_since(*at) < Duration::from_secs(30) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let gen = SCRIPT_HEALTH_GEN.load(Ordering::Acquire);
            let raw_path = path.to_path_buf();
            let key_bg = key;
            let ctx2 = ctx.clone();
            enqueue_heavy_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(key_bg.clone()),
                };
                let res = check_script_health(&raw_path, key_bg.1);
                let ts = Instant::now();
                {
                    let mut g = script_health_cache_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if SCRIPT_HEALTH_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(key_bg.clone(), (ts, res));
                    }
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

type InnerLogTailMap = std::collections::HashMap<(String, usize), (std::time::Instant, String)>;

/// 异步后台缓存内层引擎日志尾部（5 秒 TTL），供 Strata 崩溃诊断横幅折叠预览而零 UI 阻塞。
pub(crate) fn inner_log_tail_cached(ctx: &egui::Context, path: &str, max_lines: usize) -> Option<String> {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let p_trimmed = path.trim();
    if p_trimmed.is_empty() {
        return None;
    }
    let key = (crate::script::norm_path_cmp(p_trimmed), max_lines);
    static CACHE: OnceLock<Mutex<InnerLogTailMap>> = OnceLock::new();
    static IN_FLIGHT: OnceLock<Mutex<HashSet<(String, usize)>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let mut cached: Option<String> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, text)) = g.get(&key) {
            cached = Some(text.clone());
            if now.duration_since(*at) < Duration::from_secs(5) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if start {
            let p_owned = p_trimmed.to_string();
            let key_bg = key;
            let ctx2 = ctx.clone();
            enqueue_cache_job(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(key_bg.clone()),
                };
                let tail = script::read_tail_lines(std::path::Path::new(&p_owned), max_lines);
                let ts = Instant::now();
                {
                    let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
                    evict_if_over_cap(&mut g, 64, |(t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    g.insert(key_bg.clone(), (ts, tail));
                }
                notify_cache_repaint(&ctx2);
            });
        }
    }
    cached
}

#[cfg(test)]
mod cache_health_tests {
    use super::*;

    #[test]
    fn test_check_script_health_skips_inactive_strata_draft_companions_and_resolves_llama_relpaths() {
        let td = std::env::temp_dir().join(format!(
            "ai-launcher-cache-health-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&td).unwrap();

        let model_f = td.join("qwen4.gguf");
        std::fs::write(&model_f, b"GGUF").unwrap();
        let cfg_f = td.join("strata-qwen4.json");
        let sh_strata = td.join("01-qwen4.sh");
        std::fs::write(
            &sh_strata,
            format!("python3 serve/server.py --engine strata --config \"{}\"\n", cfg_f.display()),
        )
        .unwrap();

        // drafting=off 时，缺失的 DFlash2 / MTP 伴随文件不应误报失效。
        // 注意：必须用 serde_json 构造，直接 format! 会把 Windows 路径的反斜杠
        // 塞成非法 JSON 转义（\U），导致整个配置解析失败、伴随表为空。
        std::fs::write(
            &cfg_f,
            serde_json::json!({
                "args": ["--model", model_f.display().to_string(), "--dflash", "/nonexistent/dflash.gguf"],
                "qwen4_mtp": "/nonexistent/mtp",
                "drafting": "off"
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(check_script_health(&sh_strata, script::ScriptKind::Strata), None);

        // drafting=mtp 时，缺失的 DFlash2 不应误报；drafting=dflash2 时，缺失的 DFlash2 应报错
        std::fs::write(
            &cfg_f,
            serde_json::json!({
                "args": ["--model", model_f.display().to_string(), "--dflash", "/nonexistent/dflash.gguf"],
                "drafting": "mtp"
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(check_script_health(&sh_strata, script::ScriptKind::Strata), None);

        std::fs::write(
            &cfg_f,
            serde_json::json!({
                "args": ["--model", model_f.display().to_string(), "--dflash", "/nonexistent/dflash.gguf"],
                "drafting": "dflash2"
            })
            .to_string(),
        )
        .unwrap();
        let err = check_script_health(&sh_strata, script::ScriptKind::Strata)
            .expect("drafting=dflash2 且缺少 DFlash2 应报错");
        assert!(err.contains("DFlash2"), "实际错误：{err}");

        // llama.cpp 脚本中使用相对路径 --mmproj / --shard 时，应基于脚本目录解析而非进程 CWD
        let mm_f = td.join("mmproj.gguf");
        let sh_f = td.join("shard2.gguf");
        std::fs::write(&mm_f, b"GGUF").unwrap();
        std::fs::write(&sh_f, b"GGUF").unwrap();
        let sh_llama = td.join("02-llama.sh");
        std::fs::write(
            &sh_llama,
            "llama-server -m qwen4.gguf --mmproj mmproj.gguf --shard shard2.gguf\n",
        )
        .unwrap();
        assert_eq!(check_script_health(&sh_llama, script::ScriptKind::Llama), None);

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_evict_if_over_cap_bounds_burst_entries() {
        let mut map = std::collections::HashMap::new();
        for i in 0..8 {
            map.insert(i, true);
        }
        // 全部条目都在 TTL 内（keep_fresh 全返回 true）时，仍应触发兜底清空防止无界增长
        evict_if_over_cap(&mut map, 8, |&fresh| fresh);
        assert!(map.is_empty());

        // 若过期条目淘汰后低于上限，则保留新鲜条目
        map.insert(1, true);
        map.insert(2, false);
        map.insert(3, false);
        evict_if_over_cap(&mut map, 3, |&fresh| fresh);
        assert_eq!(map.len(), 1);
        assert!(map.contains_key(&1));
    }

    #[test]
    fn test_enqueue_cache_job_and_async_file_caches() {
        let (tx, rx) = std::sync::mpsc::channel();
        enqueue_cache_job(move || {
            let _ = tx.send(42usize);
        });
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(3))
                .expect("worker pool should execute queued job"),
            42
        );

        let dir = std::env::temp_dir().join(format!(
            "ailauncher_async_cache_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.gguf");
        std::fs::write(&file, b"hello-cache").unwrap();
        let path_str = file.to_string_lossy().to_string();
        let ctx = egui::Context::default();

        // 首次调用入队异步刷新，等待后台工作线程完成
        let _ = file_exists_async_cached(&ctx, &path_str);
        let _ = file_size_async_cached(&ctx, &path_str);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if file_exists_async_cached(&ctx, &path_str)
                && file_size_async_cached(&ctx, &path_str) == 11
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(file_exists_async_cached(&ctx, &path_str));
        assert_eq!(file_size_async_cached(&ctx, &path_str), 11);

        // 删除文件并显式失效后应能重新探测到不存在
        let _ = std::fs::remove_file(&file);
        invalidate_file_exists_cache(&path_str);
        let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline2 {
            if !file_exists_async_cached(&ctx, &path_str) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!file_exists_async_cached(&ctx, &path_str));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
