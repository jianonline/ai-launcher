//! 文件状态、GGUF 元数据、伴生文件与脚本健康度的带 TTL 异步缓存。

use crate::*;
use super::vram::*;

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
    let key = path.trim();
    if key.is_empty() {
        return false;
    }
    let cell = file_exists_cache_cell();
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, exists)) = g.get(key) {
            if now.duration_since(*at) < Duration::from_secs(4) {
                return *exists;
            }
        }
    }
    let exists = std::path::Path::new(key).is_file();
    {
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        evict_if_over_cap(&mut g, 512, |(at, _)| now.duration_since(*at) < Duration::from_secs(4));
        g.insert(key.to_string(), (now, exists));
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
    let key = path.trim();
    if key.is_empty() {
        return;
    }
    file_exists_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
    path_exists_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
    file_size_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
}

/// 带 4 秒 TTL 的路径存在性检查缓存（同时兼容文件与目录，如 Strata 0.2.29 的 `mtp-rt-blk40/` 与 `tokenizer/` 目录）。
pub(crate) fn path_exists_cached(path: &str) -> bool {
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return false;
    }
    let cell = path_exists_cache_cell();
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, exists)) = g.get(key) {
            if now.duration_since(*at) < Duration::from_secs(4) {
                return *exists;
            }
        }
    }
    let exists = std::path::Path::new(key).exists();
    {
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        evict_if_over_cap(&mut g, 512, |(at, _)| now.duration_since(*at) < Duration::from_secs(4));
        g.insert(key.to_string(), (now, exists));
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
    let key = path.trim();
    if key.is_empty() {
        return Some((false, 0));
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = model_file_status_cell();
    let now = Instant::now();
    let mut cached: Option<(bool, u64)> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, exists, sz)) = g.get(key) {
            cached = Some((*exists, *sz));
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string());
        if start {
            let gen = MODEL_FILE_STATUS_GEN.load(Ordering::Acquire);
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(p_owned.clone()),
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
                        evict_if_over_cap(&mut g, 512, |(t, _, _)| ts.duration_since(*t) < Duration::from_secs(60));
                        g.insert(p_owned.clone(), (ts, exists, sz));
                    }
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

type ModelShardCacheMap = std::collections::HashMap<String, (std::time::Instant, Option<GgufShardStatus>)>;

fn model_shard_status_cell() -> &'static std::sync::Mutex<ModelShardCacheMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ModelShardCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_model_file_status_cache(path: &str) {
    use std::sync::atomic::Ordering;
    let key = path.trim();
    if key.is_empty() {
        return;
    }
    MODEL_FILE_STATUS_GEN.fetch_add(1, Ordering::AcqRel);
    model_file_status_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
    model_shard_status_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
    sibling_mmproj_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
    invalidate_gguf_meta_cache(key);
    invalidate_model_companions_cache(key);
    invalidate_file_exists_cache(key);
}


/// 缓存单个文件的字节大小（10 秒 TTL），供显存估算计入 `--mmproj` / `--shard` / `--ple-gguf` / `--ngram` 体积。
pub(crate) fn file_size_cached(path: &str) -> u64 {
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return 0;
    }
    let cell = file_size_cache_cell();
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(at, sz)) = g.get(key) {
            if now.duration_since(at) < Duration::from_secs(10) {
                return sz;
            }
        }
    }
    let sz = match std::fs::metadata(key) {
        Ok(m) if m.is_file() => m.len(),
        Ok(m) if m.is_dir() => std::fs::read_dir(key)
            .ok()
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| e.metadata().ok())
                    .filter(|em| em.is_file())
                    .map(|em| em.len())
                    .fold(0u64, u64::saturating_add)
            })
            .unwrap_or(0),
        _ => 0,
    };
    {
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        evict_if_over_cap(&mut g, 256, |(t, _)| now.duration_since(*t) < Duration::from_secs(60));
        g.insert(key.to_string(), (now, sz));
    }
    sz
}


/// 异步后台缓存分片 GGUF 完整性检查（10 秒 TTL；非分片模型零开销直接返回 `None`）。
pub(crate) fn model_shard_status_cached(ctx: &egui::Context, path: &str) -> Option<GgufShardStatus> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return None;
    }
    let name = std::path::Path::new(key).file_name().and_then(|n| n.to_str())?;
    parse_gguf_shard_parts(name)?;
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = model_shard_status_cell();
    let now = Instant::now();
    let mut cached: Option<GgufShardStatus> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, st)) = g.get(key) {
            cached = st.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string());
        if start {
            let gen = MODEL_FILE_STATUS_GEN.load(Ordering::Acquire);
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(p_owned.clone()),
                };
                let st = check_gguf_shards(std::path::Path::new(&p_owned));
                let ts = Instant::now();
                {
                    let mut g = model_shard_status_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if MODEL_FILE_STATUS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                        g.insert(p_owned.clone(), (ts, st));
                    }
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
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
    let key = model_path.trim();
    if key.is_empty() {
        return Vec::new();
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = sibling_mmproj_cache_cell();
    let now = Instant::now();
    let mut cached: Vec<String> = Vec::new();
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, list)) = g.get(key) {
            cached = list.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string());
        if start {
            let gen = MODEL_FILE_STATUS_GEN.load(Ordering::Acquire);
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(p_owned.clone()),
                };
                let list = script::find_all_mmproj(&p_owned);
                let ts = Instant::now();
                {
                    let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
                    if MODEL_FILE_STATUS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                        g.insert(p_owned.clone(), (ts, list));
                    }
                }
                ctx2.request_repaint();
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
    let key = path.trim();
    if key.is_empty() {
        return;
    }
    GGUF_META_GEN.fetch_add(1, Ordering::AcqRel);
    gguf_meta_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
}

/// 异步后台缓存 GGUF 头部元数据（30 秒 TTL），避免详情页每帧同步解析文件头。
pub(crate) fn gguf_meta_cached(ctx: &egui::Context, path: &str) -> Option<script::GgufMeta> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() || script::is_strata_file(key) {
        return None;
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = gguf_meta_cache_cell();
    let now = Instant::now();
    let mut cached: Option<script::GgufMeta> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, meta)) = g.get(key) {
            cached = meta.clone();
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
            .insert(key.to_string());
        if start {
            let gen = GGUF_META_GEN.load(Ordering::Acquire);
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(p_owned.clone()),
                };
                let meta = script::read_gguf_meta(&p_owned);
                let ts = Instant::now();
                {
                    let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
                    if GGUF_META_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                        g.insert(p_owned.clone(), (ts, meta));
                    }
                }
                ctx2.request_repaint();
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
    let key = path.trim();
    if key.is_empty() {
        return;
    }
    MODEL_COMPANIONS_GEN.fetch_add(1, Ordering::AcqRel);
    model_companions_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
}

/// 异步后台缓存同目录 Qwen4 / Strata 伴随组件（PLE、MTP、N-gram、Tokenizer，10 秒 TTL）。
pub(crate) fn model_companions_cached(ctx: &egui::Context, model_path: &str) -> script::ModelCompanions {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = model_path.trim();
    if key.is_empty() {
        return script::ModelCompanions::default();
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = model_companions_cache_cell();
    let now = Instant::now();
    let mut cached = script::ModelCompanions::default();
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, comp)) = g.get(key) {
            cached = comp.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string());
        if start {
            let gen = MODEL_COMPANIONS_GEN.load(Ordering::Acquire);
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(p_owned.clone()),
                };
                let comp = script::find_model_companions(&p_owned);
                let ts = Instant::now();
                {
                    let mut g = model_companions_cache_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if MODEL_COMPANIONS_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                        g.insert(p_owned.clone(), (ts, comp));
                    }
                }
                ctx2.request_repaint();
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
    let key = format!("{}|{}", mp, strata_bin.trim());
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = matched_strata_cfg_cell();
    let now = Instant::now();
    let mut cached: Option<std::path::PathBuf> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, res)) = g.get(&key) {
            cached = res.clone();
            if now.duration_since(*at) < Duration::from_secs(15) {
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
            std::thread::spawn(move || {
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
                        evict_if_over_cap(&mut g, 128, |(t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                        g.insert(k_owned.clone(), (ts, res));
                    }
                }
                ctx2.request_repaint();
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

pub(crate) fn invalidate_strata_cfg_companions_cache(cfg_path: &std::path::Path) {
    use std::sync::atomic::Ordering;
    let key = cfg_path.display().to_string();
    STRATA_CFG_COMPANIONS_GEN.fetch_add(1, Ordering::AcqRel);
    strata_cfg_companions_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
}

/// 异步后台缓存 Strata 运行配置 JSON 中关联的组件与存在状态（10 秒 TTL），避免详情页每帧同步读盘。
pub(crate) fn strata_cfg_companions_cached(
    ctx: &egui::Context,
    cfg_path: &std::path::Path,
) -> Vec<(String, String, bool)> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = cfg_path.display().to_string();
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
            if now.duration_since(*at) < Duration::from_secs(10) {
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
            std::thread::spawn(move || {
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
                        evict_if_over_cap(&mut g, 128, |(t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                        g.insert(k_owned.clone(), (ts, list));
                    }
                }
                ctx2.request_repaint();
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
                let drafting_mode = script::load_strata_params_from_config(&cfg)
                    .map(|p| p.drafting.trim().to_ascii_lowercase())
                    .unwrap_or_default();
                for (label, cpath, exists) in script::load_strata_config_companions(&cfg) {
                    if exists {
                        continue;
                    }
                    if label == "视觉" && !vis_enabled {
                        continue;
                    }
                    if label == "MTP"
                        && (mtp_off || drafting_mode == "off" || drafting_mode == "dflash2")
                    {
                        continue;
                    }
                    if label == "DFlash2"
                        && (drafting_mode == "off" || drafting_mode == "mtp")
                    {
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

type ScriptHealthKey = (std::path::PathBuf, script::ScriptKind);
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
    SCRIPT_HEALTH_GEN.fetch_add(1, Ordering::AcqRel);
    script_health_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(p, _), _| p != path);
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
    let key = (path.to_path_buf(), kind);
    let now = Instant::now();
    let mut cached: Option<String> = None;
    let mut stale = true;
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, res)) = g.get(&key) {
            cached = res.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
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
            let key_bg = key;
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let _guard = InFlightGuard {
                    set: flight,
                    key: Some(key_bg.clone()),
                };
                let res = check_script_health(&key_bg.0, key_bg.1);
                let ts = Instant::now();
                {
                    let mut g = script_health_cache_cell()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if SCRIPT_HEALTH_GEN.load(Ordering::Acquire) == gen {
                        evict_if_over_cap(&mut g, 256, |(t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                        g.insert(key_bg.clone(), (ts, res));
                    }
                }
                ctx2.request_repaint();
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
    let key = (p_trimmed.to_string(), max_lines);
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
            let p_owned = key.0.clone();
            let key_bg = key;
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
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
                ctx2.request_repaint();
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
}
