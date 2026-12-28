//! 左侧「工具」标签页：硬链接查询（单文件 / 文件夹 / 常用模型目录）、手动创建与安全删除。

use super::file_hash::{compute_file_digests, quick_file_fingerprint, FileDigests};
use crate::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// 一组指向同一底层物理文件的硬链接集合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HardlinkGroup {
    pub(crate) file_size: u64,
    pub(crate) nlinks: u64,
    pub(crate) paths: Vec<String>,
}

/// 硬链接查询/扫描结果摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HardlinkScanReport {
    pub(crate) target_label: String,
    pub(crate) targets: Vec<PathBuf>,
    pub(crate) scanned_files: usize,
    pub(crate) is_single_file: bool,
    pub(crate) groups: Vec<HardlinkGroup>,
}

impl HardlinkScanReport {
    pub(crate) fn total_links(&self) -> usize {
        self.groups.iter().map(|g| g.paths.len()).sum()
    }

    pub(crate) fn total_saved_bytes(&self) -> u64 {
        self.groups
            .iter()
            .filter(|g| g.nlinks >= 2)
            .map(|g| g.file_size.saturating_mul(g.nlinks - 1))
            .fold(0u64, u64::saturating_add)
    }
}

/// 双文件查重比对结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PairCompareVerdict {
    SamePath,
    Hardlink { nlinks: u64 },
    DifferentSize,
    SameContent { digests: FileDigests, same_volume: bool },
    DifferentContent { digests_a: FileDigests, digests_b: FileDigests },
}

/// 双文件查重比对报告。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PairCompareReport {
    pub(crate) path_a: String,
    pub(crate) path_b: String,
    pub(crate) size_a: u64,
    pub(crate) size_b: u64,
    pub(crate) verdict: PairCompareVerdict,
}

/// 同一底层物理文件的一组硬链接路径集合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DupPhysicalCopy {
    pub(crate) vol_idx: (u64, u64),
    pub(crate) nlinks: u64,
    pub(crate) paths: Vec<String>,
    pub(crate) same_volume_as_first: bool,
}

/// 一组内容完全相同（或共享硬链接）的文件集合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DupFileGroup {
    pub(crate) file_size: u64,
    pub(crate) digests: Option<FileDigests>,
    pub(crate) copies: Vec<DupPhysicalCopy>,
}

impl DupFileGroup {
    pub(crate) fn wasted_bytes(&self) -> u64 {
        self.file_size
            .saturating_mul(self.copies.len().saturating_sub(1) as u64)
    }
}

/// 目录重复文件扫描报告（区分「独立重复副本」与「已通过硬链接共享」）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DupScanReport {
    pub(crate) target_label: String,
    pub(crate) targets: Vec<PathBuf>,
    pub(crate) min_bytes: u64,
    pub(crate) scanned_files: usize,
    pub(crate) dup_groups: Vec<DupFileGroup>,
    pub(crate) hardlink_only_groups: Vec<DupFileGroup>,
}

impl DupScanReport {
    pub(crate) fn total_wasted_bytes(&self) -> u64 {
        self.dup_groups
            .iter()
            .map(DupFileGroup::wasted_bytes)
            .fold(0u64, u64::saturating_add)
    }

    /// 当 `replace_dst` 已成功转为指向 `keep_src` 的硬链接后，原地更新已扫描的报告数据：
    /// 将 `replace_dst` 从旧物理副本中移除并并入 `keep_src` 所在副本；
    /// 若该组剩余独立物理副本 ≤ 1，则立刻从 `dup_groups` 中移除（列表中自动消失）并转入 `hardlink_only_groups`。
    pub(crate) fn apply_hardlink_conversion(&mut self, keep_src: &str, replace_dst: &str) -> bool {
        let nkeep = script::norm_path_cmp(keep_src);
        let nrep = script::norm_path_cmp(replace_dst);
        if nkeep.is_empty() || nrep.is_empty() || nkeep == nrep {
            return false;
        }
        let live_keep_nlinks = file_identity_and_links(Path::new(keep_src)).map(|(_, _, nl)| nl);
        let mut changed = false;
        let mut next_dup_groups: Vec<DupFileGroup> = Vec::with_capacity(self.dup_groups.len());

        for mut grp in std::mem::take(&mut self.dup_groups) {
            let has_rep = grp
                .copies
                .iter()
                .any(|c| c.paths.iter().any(|p| script::norm_path_cmp(p) == nrep));
            if !has_rep {
                next_dup_groups.push(grp);
                continue;
            }
            let Some(keep_idx) = grp
                .copies
                .iter()
                .position(|c| c.paths.iter().any(|p| script::norm_path_cmp(p) == nkeep))
            else {
                // keep_src 不在当前重复组内：保留 replace_dst 与该组不误删，仅尝试刷新其真实 nlinks / vol_idx
                if let Some((v, i, nl)) = file_identity_and_links(Path::new(replace_dst)) {
                    for copy in &mut grp.copies {
                        if copy.paths.iter().any(|p| script::norm_path_cmp(p) == nrep) {
                            if copy.paths.len() == 1
                                && is_valid_file_identity(v, i)
                                && copy.vol_idx != (v, i)
                            {
                                copy.vol_idx = (v, i);
                                changed = true;
                            }
                            if copy.nlinks != nl {
                                copy.nlinks = nl;
                                changed = true;
                            }
                        }
                    }
                }
                next_dup_groups.push(grp);
                continue;
            };
            if grp.copies[keep_idx]
                .paths
                .iter()
                .any(|p| script::norm_path_cmp(p) == nrep)
            {
                if let Some(nl) = live_keep_nlinks {
                    if grp.copies[keep_idx].nlinks != nl {
                        grp.copies[keep_idx].nlinks = nl;
                        changed = true;
                    }
                }
                next_dup_groups.push(grp);
                continue;
            }

            let mut rep_display: Option<String> = None;
            for (cidx, copy) in grp.copies.iter_mut().enumerate() {
                if cidx == keep_idx {
                    continue;
                }
                let before = copy.paths.len();
                copy.paths.retain(|p| {
                    if script::norm_path_cmp(p) == nrep {
                        if rep_display.is_none() {
                            rep_display = Some(p.clone());
                        }
                        false
                    } else {
                        true
                    }
                });
                if copy.paths.len() < before {
                    if let Some(first_rem) = copy.paths.first() {
                        copy.nlinks = file_identity_and_links(Path::new(first_rem))
                            .map(|(_, _, nl)| nl)
                            .unwrap_or_else(|| copy.nlinks.saturating_sub(1).max(1));
                    }
                }
            }
            changed = true;

            let rep_path = rep_display.unwrap_or_else(|| replace_dst.to_string());
            let keep_copy = &mut grp.copies[keep_idx];
            if !keep_copy.paths.iter().any(|p| script::norm_path_cmp(p) == nrep) {
                keep_copy.paths.push(rep_path);
                keep_copy.paths.sort();
            }
            keep_copy.nlinks = live_keep_nlinks.unwrap_or_else(|| {
                keep_copy
                    .nlinks
                    .saturating_add(1)
                    .max(keep_copy.paths.len() as u64)
            });
            grp.copies.retain(|c| !c.paths.is_empty());

            if grp.copies.len() >= 2 {
                grp.copies.sort_by(|a, b| {
                    b.paths
                        .len()
                        .cmp(&a.paths.len())
                        .then_with(|| a.paths.first().cmp(&b.paths.first()))
                });
                let first_sample = grp.copies[0].paths.first().cloned().unwrap_or_default();
                let first_vol = grp.copies[0].vol_idx.0;
                for (i, copy) in grp.copies.iter_mut().enumerate() {
                    copy.same_volume_as_first = if i == 0 {
                        true
                    } else if !first_sample.is_empty() {
                        copy.paths
                            .first()
                            .and_then(|p| {
                                same_filesystem_volume(Path::new(&first_sample), Path::new(p))
                            })
                            .unwrap_or(false)
                    } else {
                        first_vol != u64::MAX && copy.vol_idx.0 == first_vol
                    };
                }
                next_dup_groups.push(grp);
            } else if let Some(mut only) = grp.copies.into_iter().next() {
                if only.paths.len() >= 2 {
                    only.same_volume_as_first = true;
                    self.hardlink_only_groups.push(DupFileGroup {
                        file_size: grp.file_size,
                        digests: grp.digests,
                        copies: vec![only],
                    });
                }
            }
        }

        if changed {
            next_dup_groups.sort_by(|a, b| {
                b.wasted_bytes()
                    .cmp(&a.wasted_bytes())
                    .then_with(|| b.file_size.cmp(&a.file_size))
            });
            self.hardlink_only_groups
                .sort_by_key(|a| std::cmp::Reverse(a.file_size));
        }
        self.dup_groups = next_dup_groups;
        changed
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CachedFileDigest {
    size: u64,
    mtime_ns: u128,
    vol_idx: Option<(u64, u64)>,
    md5: String,
    sha256: String,
}

fn dup_digest_cache_file_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::config::Config::config_path()
        .parent()
        .map(|p| p.join("dup_digest_cache.json"))
}

static DUP_DIGEST_CACHE_DIRTY: AtomicBool = AtomicBool::new(false);

fn is_valid_hex_digest(s: &str, expected_len: usize) -> bool {
    s.len() == expected_len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn load_dup_digest_cache_from_disk() -> HashMap<String, CachedFileDigest> {
    let Some(path) = dup_digest_cache_file_path() else {
        return HashMap::new();
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return HashMap::new();
    };
    let mut map =
        serde_json::from_str::<HashMap<String, CachedFileDigest>>(&raw).unwrap_or_default();
    map.retain(|_, v| is_valid_hex_digest(&v.md5, 32) && is_valid_hex_digest(&v.sha256, 64));
    for v in map.values_mut() {
        v.md5.make_ascii_lowercase();
        v.sha256.make_ascii_lowercase();
    }
    map
}

fn save_dup_digest_cache_to_disk(map: &HashMap<String, CachedFileDigest>) -> bool {
    let Some(path) = dup_digest_cache_file_path() else {
        return true;
    };
    match serde_json::to_vec(map) {
        Ok(bytes) => crate::config::atomic_write(&path, &bytes).is_ok(),
        Err(_) => false,
    }
}

fn dup_digest_write_lock() -> &'static Mutex<()> {
    static CELL: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    CELL.get_or_init(|| Mutex::new(()))
}

struct FlushDigestCacheGuard;

impl Drop for FlushDigestCacheGuard {
    fn drop(&mut self) {
        flush_dup_digest_cache();
    }
}

/// 批量将内存中变更过的重复文件哈希缓存原子落盘（串行化写盘，避免与 clear/invalidate 乱序覆盖）。
pub(crate) fn flush_dup_digest_cache() {
    let _w = dup_digest_write_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !DUP_DIGEST_CACHE_DIRTY.swap(false, Ordering::AcqRel) {
        return;
    }
    let snap = dup_digest_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if !save_dup_digest_cache_to_disk(&snap) {
        DUP_DIGEST_CACHE_DIRTY.store(true, Ordering::Release);
    }
}

fn dup_digest_cache() -> &'static Mutex<HashMap<String, CachedFileDigest>> {
    static CELL: std::sync::OnceLock<Mutex<HashMap<String, CachedFileDigest>>> =
        std::sync::OnceLock::new();
    CELL.get_or_init(|| Mutex::new(load_dup_digest_cache_from_disk()))
}

pub(crate) fn dup_digest_cache_len() -> usize {
    dup_digest_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .len()
}

pub(crate) fn clear_dup_digest_cache() {
    let _w = dup_digest_write_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    DUP_DIGEST_CACHE_DIRTY.store(false, Ordering::Release);
    let mut g = dup_digest_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    g.clear();
    let _ = save_dup_digest_cache_to_disk(&g);
}

type FileDigestMetaKey = (String, u64, u128, Option<(u64, u64)>);

fn file_digest_meta_key(p: &Path) -> Option<FileDigestMetaKey> {
    let meta = std::fs::metadata(p).ok()?;
    let size = meta.len();
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .filter(|&ns| ns > 0)?;
    let vol_idx = file_identity_and_links(p).map(|(v, i, _)| (v, i));
    let key = script::norm_path_cmp(&p.to_string_lossy());
    Some((key, size, mtime_ns, vol_idx))
}

/// 清理指定路径的已扫描文件哈希缓存（在文件被替换/删除后调用）。
pub(crate) fn invalidate_dup_digest_cache_path(path: &str) {
    let key = script::norm_path_cmp(path);
    if !key.is_empty() {
        let _w = dup_digest_write_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut g = dup_digest_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if g.remove(&key).is_some() {
            let _ = save_dup_digest_cache_to_disk(&g);
        }
    }
}

/// 带元数据校验的已扫描文件哈希缓存：文件大小、修改时间与底层索引均未变化时直接复用已算好的 MD5 / SHA-256。
pub(crate) fn compute_file_digests_cached<F>(
    path: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<FileDigests, String>
where
    F: FnMut(u64),
{
    let meta_key = file_digest_meta_key(path);
    if let Some((ref key, size, mtime_ns, vol_idx)) = meta_key {
        let g = dup_digest_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = g.get(key) {
            if hit.size == size && hit.mtime_ns == mtime_ns && hit.vol_idx == vol_idx {
                on_progress(size);
                return Ok(FileDigests {
                    md5: hit.md5.clone(),
                    sha256: hit.sha256.clone(),
                });
            }
        }
    }
    let digests = compute_file_digests(path, cancel, on_progress)?;
    let post_meta = file_digest_meta_key(path);
    if meta_key.is_some() && post_meta == meta_key {
        if let Some((key, size, mtime_ns, vol_idx)) = meta_key {
            let mut g = dup_digest_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if g.len() >= 4096 {
                g.clear();
            }
            g.insert(
                key,
                CachedFileDigest {
                    size,
                    mtime_ns,
                    vol_idx,
                    md5: digests.md5.clone(),
                    sha256: digests.sha256.clone(),
                },
            );
            DUP_DIGEST_CACHE_DIRTY.store(true, Ordering::Release);
        }
    }
    Ok(digests)
}

/// 指纹反查命中条目（来自已扫描缓存的文件指纹）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReverseDigestMatch {
    /// 缓存键（规范化路径：Windows 下为小写反斜杠形式）。
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) md5: String,
    pub(crate) sha256: String,
    pub(crate) state: ReverseMatchState,
}

/// 命中文件当前的实际状态（按缓存元数据与当前文件元数据比对）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReverseMatchState {
    /// 文件仍在且大小/修改时间/底层索引与缓存时一致，指纹可信。
    Fresh,
    /// 文件仍在但元数据已变动，指纹可能过期。
    Changed,
    /// 文件已不存在（可能被移动/删除/改名）。
    Missing,
}

/// 指纹反查报告。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReverseLookupReport {
    /// "MD5" 或 "SHA-256"。
    pub(crate) algo: &'static str,
    /// 规范化后的小写十六进制指纹。
    pub(crate) query: String,
    pub(crate) matches: Vec<ReverseDigestMatch>,
}

/// 解析用户输入的指纹查询：接受 32 位 MD5 / 64 位 SHA-256（大小写不限，
/// 可带 `md5:` / `sha256:` / `sha-256:` 前缀），返回 `(算法名, 小写十六进制)`。
fn normalize_digest_query(raw: &str) -> Result<(&'static str, String), String> {
    // 先整体转小写：指纹只含十六进制字符，前缀（md5: / sha256: / sha-256:）也大小写不敏感。
    let t = raw.trim().to_ascii_lowercase();
    let (prefix_algo, body) = if let Some(rest) = t.strip_prefix("md5:") {
        (Some("MD5"), rest.trim())
    } else if let Some(rest) = t.strip_prefix("sha256:") {
        (Some("SHA-256"), rest.trim())
    } else if let Some(rest) = t.strip_prefix("sha-256:") {
        (Some("SHA-256"), rest.trim())
    } else {
        (None, t.as_str())
    };
    let low = body.to_string();
    let len_algo = match low.len() {
        32 => "MD5",
        64 => "SHA-256",
        _ => {
            return Err(crate::tf!(
                "不是有效的指纹：需要 32 位 MD5 或 64 位 SHA-256 十六进制（当前 {} 个字符）",
                low.len()
            ));
        }
    };
    if !low.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(i18n::t("不是有效的指纹：仅允许十六进制字符 0-9 / a-f").to_string());
    }
    if let Some(declared) = prefix_algo {
        if declared != len_algo {
            return Err(crate::tf!("输入前缀（{}）与指纹实际位数不一致", declared));
        }
    }
    Ok((len_algo, low))
}

/// 在已扫描文件指纹缓存中反查 MD5 / SHA-256 对应的文件。
/// 缓存来自目录查重与双文件比对（`compute_file_digests_cached`），未扫描过的文件不在其中。
pub(crate) fn reverse_lookup_digest(raw_query: &str) -> Result<ReverseLookupReport, String> {
    let (algo, low) = normalize_digest_query(raw_query)?;
    let g = dup_digest_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut matches: Vec<ReverseDigestMatch> = g
        .iter()
        .filter(|(_, hit)| {
            if algo == "MD5" {
                hit.md5 == low
            } else {
                hit.sha256 == low
            }
        })
        .map(|(key, hit)| {
            let state = match file_digest_meta_key(Path::new(key)) {
                None => ReverseMatchState::Missing,
                Some((_, size, mtime_ns, vol_idx)) => {
                    if size == hit.size && mtime_ns == hit.mtime_ns && vol_idx == hit.vol_idx {
                        ReverseMatchState::Fresh
                    } else {
                        ReverseMatchState::Changed
                    }
                }
            };
            ReverseDigestMatch {
                path: key.clone(),
                size: hit.size,
                md5: hit.md5.clone(),
                sha256: hit.sha256.clone(),
                state,
            }
        })
        .collect();
    matches.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    drop(g);
    Ok(ReverseLookupReport {
        algo,
        query: low,
        matches,
    })
}

/// 查重与哈希校验实时进度。
#[derive(Clone, Debug, Default)]
pub(crate) struct DupCheckProgress {
    pub(crate) phase: String,
    pub(crate) current_file: String,
    pub(crate) bytes_done: u64,
    pub(crate) bytes_total: u64,
    pub(crate) files_done: usize,
    pub(crate) files_total: usize,
}

/// 工具页运行时 UI 状态。
pub(crate) struct HardlinkToolState {
    pub(crate) subtab: u8,
    pub(crate) query_path: String,
    pub(crate) filter: String,
    pub(crate) busy: Arc<AtomicBool>,
    pub(crate) report: Option<HardlinkScanReport>,
    pub(crate) last_error: Option<String>,
    pub(crate) create_src: String,
    pub(crate) create_dst_dir: String,
    pub(crate) create_dst_name: String,
    pub(crate) last_auto_dst_name: String,
    pub(crate) create_vol_cache: Option<(String, String, Option<bool>)>,
    pub(crate) confirm_delete_path: Option<(String, std::time::Instant)>,
    pub(crate) dup_path_a: String,
    pub(crate) dup_path_b: String,
    pub(crate) dup_pair_busy: Arc<AtomicBool>,
    pub(crate) dup_pair_cancel: Arc<AtomicBool>,
    pub(crate) dup_pair_progress: Arc<Mutex<DupCheckProgress>>,
    pub(crate) dup_pair_report: Option<PairCompareReport>,
    pub(crate) dup_pair_error: Option<String>,
    pub(crate) dup_scan_dir: String,
    pub(crate) dup_min_bytes: u64,
    pub(crate) dup_filter: String,
    pub(crate) dup_show_hardlink_only: bool,
    pub(crate) dup_scan_busy: Arc<AtomicBool>,
    pub(crate) dup_scan_cancel: Arc<AtomicBool>,
    pub(crate) dup_scan_progress: Arc<Mutex<DupCheckProgress>>,
    pub(crate) dup_scan_report: Option<DupScanReport>,
    pub(crate) dup_scan_error: Option<String>,
    pub(crate) dup_dedupe_busy: Arc<AtomicBool>,
    pub(crate) dup_dedupe_cancel: Arc<AtomicBool>,
    pub(crate) dup_dedupe_progress: Arc<Mutex<DupCheckProgress>>,
    pub(crate) confirm_dedupe: Option<(String, String, std::time::Instant)>,
    pub(crate) rev_query: String,
    pub(crate) rev_report: Option<ReverseLookupReport>,
    pub(crate) rev_error: Option<String>,
}

impl Default for HardlinkToolState {
    fn default() -> Self {
        Self {
            subtab: 0,
            query_path: String::new(),
            filter: String::new(),
            busy: Arc::new(AtomicBool::new(false)),
            report: None,
            last_error: None,
            create_src: String::new(),
            create_dst_dir: String::new(),
            create_dst_name: String::new(),
            last_auto_dst_name: String::new(),
            create_vol_cache: None,
            confirm_delete_path: None,
            dup_path_a: String::new(),
            dup_path_b: String::new(),
            dup_pair_busy: Arc::new(AtomicBool::new(false)),
            dup_pair_cancel: Arc::new(AtomicBool::new(false)),
            dup_pair_progress: Arc::new(Mutex::new(DupCheckProgress::default())),
            dup_pair_report: None,
            dup_pair_error: None,
            dup_scan_dir: String::new(),
            dup_min_bytes: 1024 * 1024,
            dup_filter: String::new(),
            dup_show_hardlink_only: false,
            dup_scan_busy: Arc::new(AtomicBool::new(false)),
            dup_scan_cancel: Arc::new(AtomicBool::new(false)),
            dup_scan_progress: Arc::new(Mutex::new(DupCheckProgress::default())),
            dup_scan_report: None,
            dup_scan_error: None,
            dup_dedupe_busy: Arc::new(AtomicBool::new(false)),
            dup_dedupe_cancel: Arc::new(AtomicBool::new(false)),
            dup_dedupe_progress: Arc::new(Mutex::new(DupCheckProgress::default())),
            confirm_dedupe: None,
            rev_query: String::new(),
            rev_report: None,
            rev_error: None,
        }
    }
}

/// 判断底层文件标识 `(vol, idx)` 是否有效（排除 SMB/exFAT/FAT32/FUSE/Dokan 上常见的 `idx == 0` 占位值）。
pub(crate) fn is_valid_file_identity(_vol: u64, idx: u64) -> bool {
    idx != 0
}

/// 判断硬链接身份是否可信（要求有效物理索引 `idx != 0` 且硬链接计数 `nlinks >= 2`）。
pub(crate) fn is_valid_hardlink_identity(vol: u64, idx: u64, nlinks: u64) -> bool {
    is_valid_file_identity(vol, idx) && nlinks >= 2
}

/// 读取文件底层 `(volume/dev, file_index/ino, nlinks)`。
pub(crate) fn file_identity_and_links(p: &Path) -> Option<(u64, u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(p).ok()?;
        Some((m.dev(), m.ino(), m.nlink()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let f = std::fs::File::open(p).ok()?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } != 0 {
            let idx = ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64);
            Some((
                info.dwVolumeSerialNumber as u64,
                idx,
                info.nNumberOfLinks as u64,
            ))
        } else {
            None
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        None
    }
}

#[cfg(windows)]
fn strip_win_extended_prefix(s: &str) -> String {
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", unc)
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(s).to_string()
    }
}

#[cfg(windows)]
fn utf16_cstr_lossy(buf: &[u16]) -> String {
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..nul])
}

#[cfg(windows)]
fn resolve_windows_volume_prefix(p: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetVolumePathNameW;

    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let wide: Vec<u16> = abs
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut vol_buf = vec![0u16; 512];
    let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), vol_buf.as_mut_ptr(), vol_buf.len() as u32) };
    if ok != 0 {
        let raw = utf16_cstr_lossy(&vol_buf);
        let cleaned = strip_win_extended_prefix(&raw);
        let trimmed = cleaned.trim_end_matches('\\').to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    let abs_str = strip_win_extended_prefix(&abs.display().to_string());
    if abs_str.len() >= 2 && abs_str.as_bytes()[1] == b':' {
        Some(abs_str[..2].to_string())
    } else {
        None
    }
}

/// 在 Windows NTFS 上枚举与 `p` 共享同一物理文件的全部硬链接完整路径。
#[cfg(windows)]
fn enumerate_windows_hardlinks(p: &Path) -> Vec<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_MORE_DATA, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstFileNameW, FindNextFileNameW,
    };

    struct FindHandle(HANDLE);
    impl Drop for FindHandle {
        fn drop(&mut self) {
            if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
                unsafe {
                    FindClose(self.0);
                }
            }
        }
    }

    let Some(vol_prefix) = resolve_windows_volume_prefix(p) else {
        return vec![strip_win_extended_prefix(&p.display().to_string())];
    };
    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let wide: Vec<u16> = abs
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut buf: Vec<u16> = vec![0; 512];
    let mut handle: Option<FindHandle> = None;
    for _ in 0..3 {
        let mut len = buf.len() as u32;
        let h = unsafe { FindFirstFileNameW(wide.as_ptr(), 0, &mut len, buf.as_mut_ptr()) };
        if h != INVALID_HANDLE_VALUE && !h.is_null() {
            handle = Some(FindHandle(h));
            break;
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_MORE_DATA && len as usize > buf.len() && len <= 32768 {
            buf.resize(len as usize, 0);
        } else {
            break;
        }
    }

    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_rel = |rel: String| {
        if rel.is_empty() {
            return;
        }
        let full = if rel.starts_with('\\') || rel.starts_with('/') {
            format!("{}{}", vol_prefix, rel)
        } else {
            format!(r"{}\{}", vol_prefix, rel)
        };
        let norm = script::norm_path_cmp(&full);
        if seen.insert(norm) {
            out.push(full);
        }
    };

    if let Some(fh) = handle {
        push_rel(utf16_cstr_lossy(&buf));
        loop {
            let mut next_len = buf.len() as u32;
            let ok = unsafe { FindNextFileNameW(fh.0, &mut next_len, buf.as_mut_ptr()) };
            if ok != 0 {
                push_rel(utf16_cstr_lossy(&buf));
                continue;
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_MORE_DATA && next_len as usize > buf.len() && next_len <= 32768 {
                buf.resize(next_len as usize, 0);
                let mut retry_len = buf.len() as u32;
                if unsafe { FindNextFileNameW(fh.0, &mut retry_len, buf.as_mut_ptr()) } != 0 {
                    push_rel(utf16_cstr_lossy(&buf));
                    continue;
                }
            }
            break;
        }
    }

    if out.is_empty() {
        out.push(strip_win_extended_prefix(&abs.display().to_string()));
    }
    out.sort();
    out
}

fn is_symlink_path(p: &Path) -> bool {
    std::fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

#[cfg(not(windows))]
fn should_skip_unix_hardlink_root(root: &Path) -> bool {
    let s = root.to_string_lossy();
    if matches!(
        s.as_ref(),
        "" | "/" | "/Users" | "/home" | "/tmp" | "/var" | "/Volumes" | "/mnt" | "/media" | "/proc" | "/sys" | "/dev"
    ) {
        return true;
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() && s.as_ref() == home.trim_end_matches('/') {
            return true;
        }
    }
    false
}

#[cfg(not(windows))]
fn enumerate_unix_hardlinks(p: &Path, target_id: (u64, u64)) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let parent_opt = canon.parent().filter(|d| !d.as_os_str().is_empty());
    let root_opt = parent_opt
        .and_then(|d| d.parent())
        .filter(|gp| !gp.as_os_str().is_empty() && !should_skip_unix_hardlink_root(gp))
        .or(parent_opt);

    if let Some(root) = root_opt {
        const MAX_SCAN_FILES: usize = 20_000;
        const MAX_SCAN_DIRS: usize = 2_000;
        let mut scanned_files = 0usize;
        let mut scanned_dirs = 0usize;
        let mut visited_dirs: HashSet<String> = HashSet::new();
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            if out.len() >= 128
                || depth > 3
                || scanned_files >= MAX_SCAN_FILES
                || scanned_dirs >= MAX_SCAN_DIRS
            {
                continue;
            }
            let dkey = script::norm_path_cmp(&dir.to_string_lossy());
            if !visited_dirs.insert(dkey) {
                continue;
            }
            scanned_dirs += 1;
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                if out.len() >= 128 || scanned_files >= MAX_SCAN_FILES {
                    break;
                }
                let Ok(ft) = e.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                let ep = e.path();
                if ft.is_dir() {
                    let sub_low = ep
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !should_skip_scan_dir(&sub_low)
                        && !matches!(sub_low.as_str(), "proc" | "sys" | "dev")
                    {
                        stack.push((ep, depth + 1));
                    }
                } else if ft.is_file() {
                    scanned_files += 1;
                    if let Some((dev, ino, _)) = file_identity_and_links(&ep) {
                        if (dev, ino) == target_id {
                            let s = ep.display().to_string();
                            if seen.insert(script::norm_path_cmp(&s)) {
                                out.push(s);
                            }
                        }
                    }
                }
            }
        }
    }
    let self_s = canon.display().to_string();
    if seen.insert(script::norm_path_cmp(&self_s)) {
        out.push(self_s);
    }
    out.sort();
    out
}

fn should_skip_scan_dir(name_low: &str) -> bool {
    name_low.starts_with('.')
        || matches!(
            name_low,
            "node_modules" | "target" | "__pycache__" | "$recycle.bin" | "system volume information"
        )
}

/// 查询单个文件或一个/多个目录中的全部硬链接关系。
pub(crate) fn query_hardlinks_for_paths(
    targets: &[PathBuf],
    label: String,
) -> Result<HardlinkScanReport, String> {
    if targets.is_empty() {
        return Err(i18n::t("请先选择要查询的文件或目录").to_string());
    }

    let files: Vec<PathBuf> = targets
        .iter()
        .filter(|p| !is_symlink_path(p) && p.is_file())
        .cloned()
        .collect();
    let dirs: Vec<PathBuf> = targets
        .iter()
        .filter(|p| !is_symlink_path(p) && p.is_dir())
        .cloned()
        .collect();

    if files.len() == 1 && dirs.is_empty() && targets.len() == 1 {
        let p = &files[0];
        let meta = std::fs::metadata(p).map_err(|e| crate::tf!("读取文件信息失败：{}", e))?;
        let (vol, idx, nlinks) =
            file_identity_and_links(p).ok_or_else(|| i18n::t("无法读取文件底层索引与链接计数").to_string())?;
        let _ = (vol, idx);
        #[cfg(windows)]
        let paths = enumerate_windows_hardlinks(p);
        #[cfg(not(windows))]
        let paths = enumerate_unix_hardlinks(p, (vol, idx));
        let eff_links = nlinks.max(paths.len() as u64);
        return Ok(HardlinkScanReport {
            target_label: label,
            targets: targets.to_vec(),
            scanned_files: 1,
            is_single_file: true,
            groups: vec![HardlinkGroup {
                file_size: meta.len(),
                nlinks: eff_links,
                paths,
            }],
        });
    }

    if files.is_empty() && dirs.is_empty() {
        let missing = targets[0].display().to_string();
        return Err(crate::tf!("目标文件或目录不存在：{}", missing));
    }

    const MAX_WALK_FILES: usize = 50_000;
    const MAX_WALK_DEPTH: usize = 6;
    type InodeEntry = (u64, u64, Vec<String>, PathBuf);
    let mut visited_dirs: HashSet<String> = HashSet::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut by_inode: BTreeMap<(u64, u64), InodeEntry> = BTreeMap::new();
    let mut scanned_files = 0usize;

    let mut record_file = |p: &Path, is_explicit: bool| -> bool {
        if scanned_files >= MAX_WALK_FILES {
            return true;
        }
        scanned_files += 1;
        let Ok(meta) = std::fs::metadata(p) else {
            return scanned_files >= MAX_WALK_FILES;
        };
        let Some((vol, idx, nlinks)) = file_identity_and_links(p) else {
            return scanned_files >= MAX_WALK_FILES;
        };
        if nlinks < 2 && !is_explicit {
            return scanned_files >= MAX_WALK_FILES;
        }
        let s = p.display().to_string();
        let norm_p = script::norm_path_cmp(&s);
        if !seen_paths.insert(norm_p) {
            return scanned_files >= MAX_WALK_FILES;
        }
        let entry = by_inode
            .entry((vol, idx))
            .or_insert_with(|| (meta.len(), nlinks, Vec::new(), p.to_path_buf()));
        entry.1 = entry.1.max(nlinks);
        entry.2.push(s);
        scanned_files >= MAX_WALK_FILES
    };

    let mut hit_cap = false;
    for fp in &files {
        if record_file(fp, true) {
            hit_cap = true;
            break;
        }
    }

    let mut queue: std::collections::VecDeque<(PathBuf, usize)> = std::collections::VecDeque::new();
    for d in dirs {
        queue.push_back((d, 0));
    }
    while let Some((cur, depth)) = queue.pop_front() {
        if hit_cap {
            break;
        }
        let dir_key = script::norm_path_cmp(&cur.to_string_lossy());
        if !visited_dirs.insert(dir_key) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&cur) else {
            continue;
        };
        let mut entries: Vec<(PathBuf, bool, bool)> = rd
            .flatten()
            .filter_map(|e| {
                let ft = e.file_type().ok()?;
                if ft.is_symlink() {
                    return None;
                }
                Some((e.path(), ft.is_dir(), ft.is_file()))
            })
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (p, is_dir, is_file) in entries {
            if is_dir {
                if depth < MAX_WALK_DEPTH {
                    let sub_low = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !should_skip_scan_dir(&sub_low) {
                        queue.push_back((p, depth + 1));
                    }
                }
                continue;
            }
            if !is_file {
                continue;
            }
            if record_file(&p, false) {
                hit_cap = true;
                break;
            }
        }
    }
    drop(record_file);

    let mut groups: Vec<HardlinkGroup> = Vec::with_capacity(by_inode.len());
    for (_, (sz, nlinks, mut local_paths, sample_path)) in by_inode {
        #[cfg(windows)]
        let paths = {
            let canon_win = |p: &str| -> String {
                std::fs::canonicalize(p)
                    .map(|c| strip_win_extended_prefix(&c.display().to_string()))
                    .unwrap_or_else(|_| strip_win_extended_prefix(p))
            };
            let mut merged: Vec<String> = Vec::new();
            let mut mseen: HashSet<String> = HashSet::new();
            for mp in enumerate_windows_hardlinks(&sample_path) {
                let cmp_key = script::norm_path_cmp(&canon_win(&mp));
                if mseen.insert(cmp_key) {
                    merged.push(mp);
                }
            }
            for lp in local_paths.drain(..) {
                let clean = canon_win(&lp);
                if mseen.insert(script::norm_path_cmp(&clean)) {
                    merged.push(clean);
                }
            }
            merged.sort();
            merged
        };
        #[cfg(not(windows))]
        let paths = {
            let _ = sample_path;
            local_paths.sort();
            local_paths
        };
        let eff_links = nlinks.max(paths.len() as u64);
        groups.push(HardlinkGroup {
            file_size: sz,
            nlinks: eff_links,
            paths,
        });
    }

    groups.sort_by(|a, b| {
        let sa = a.file_size.saturating_mul(a.nlinks.saturating_sub(1));
        let sb = b.file_size.saturating_mul(b.nlinks.saturating_sub(1));
        sb.cmp(&sa).then_with(|| a.paths.cmp(&b.paths))
    });

    Ok(HardlinkScanReport {
        target_label: label,
        targets: targets.to_vec(),
        scanned_files,
        is_single_file: false,
        groups,
    })
}

/// 校检并创建硬链接（不覆盖目标已有文件；同一底层磁盘 0 额外空间）。
pub(crate) fn create_hardlink_checked(
    src: &Path,
    dst_dir: &Path,
    dst_name: &str,
) -> Result<PathBuf, String> {
    if is_symlink_path(src) || !src.is_file() {
        return Err(crate::tf!("源文件不存在或不是普通文件：{}", src.display()));
    }
    if is_symlink_path(dst_dir) || !dst_dir.is_dir() {
        return Err(crate::tf!("目标目录不存在：{}", dst_dir.display()));
    }
    let clean_name = dst_name.trim();
    if clean_name.is_empty() {
        return Err(i18n::t("请填写目标文件名").to_string());
    }
    let mut comps = Path::new(clean_name).components();
    let single_normal =
        matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none();
    let has_illegal = clean_name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    if !single_normal || has_illegal || clean_name.ends_with('.') {
        return Err(i18n::t("目标文件名只能是单个合法文件名，不能包含路径分隔符、.. 或非法字符").to_string());
    }
    if cfg!(windows) && crate::script::is_win_reserved_name(clean_name) {
        return Err(i18n::t("目标文件名是 Windows 保留设备名，请更换其他名称").to_string());
    }
    let dst = dst_dir.join(clean_name);
    if dst.symlink_metadata().is_ok() || dst.exists() {
        return Err(crate::tf!("目标路径已存在文件：{}，为保护数据未覆写", dst.display()));
    }
    match std::fs::hard_link(src, &dst) {
        Ok(()) => Ok(dst),
        Err(e) => {
            #[cfg(windows)]
            let cross_dev = e.raw_os_error() == Some(17);
            #[cfg(not(windows))]
            let cross_dev = e.raw_os_error() == Some(18);
            if cross_dev {
                Err(crate::tf!(
                    "创建硬链接失败：源文件和目标目录不在同一盘符/文件系统，硬链接只能在同一磁盘分区内创建（{}）",
                    e
                ))
            } else {
                Err(crate::tf!("创建硬链接失败：{}", e))
            }
        }
    }
}

/// 安全删除硬链接路径：仅当底层文件仍有至少 2 个链接（删除后数据仍保留在其它链接）时才允许删除。
pub(crate) fn delete_hardlink_safe(path: &Path) -> Result<u64, String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FileDispositionInfo, GetFileInformationByHandle,
            SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE,
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };

        struct FileHandleGuard(HANDLE);
        impl Drop for FileHandleGuard {
            fn drop(&mut self) {
                if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
                    unsafe {
                        CloseHandle(self.0);
                    }
                }
            }
        }

        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let h = unsafe {
            CreateFileW(
                wide.as_ptr(),
                DELETE | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            let e = std::io::Error::last_os_error();
            return Err(crate::tf!("目标硬链接不存在或无法打开：{}（{}）", path.display(), e));
        }
        let guard = FileHandleGuard(h);
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(guard.0, &mut info) } == 0 {
            return Err(i18n::t("无法校验文件链接计数，出于安全已取消删除").to_string());
        }
        if (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0 {
            return Err(crate::tf!("目标硬链接不是普通文件或为符号链接/重解析点：{}", path.display()));
        }
        let vol = info.dwVolumeSerialNumber as u64;
        let idx = ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64);
        let nlinks = info.nNumberOfLinks as u64;
        if !is_valid_file_identity(vol, idx) {
            return Err(i18n::t("无法获取有效的文件底层索引，出于安全已取消删除").to_string());
        }
        if nlinks <= 1 {
            return Err(i18n::t(
                "安全拒绝删除：该文件当前链接数仅为 1（已是最后一份真实文件，删除会永久丢失数据）",
            )
            .to_string());
        }
        let disp = FILE_DISPOSITION_INFO { DeleteFile: true };
        let ok = unsafe {
            SetFileInformationByHandle(
                guard.0,
                FileDispositionInfo,
                &disp as *const FILE_DISPOSITION_INFO as *const std::ffi::c_void,
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if ok == 0 {
            let e = std::io::Error::last_os_error();
            return Err(crate::tf!("删除硬链接失败：{}", e));
        }
        drop(guard);
        Ok(nlinks.saturating_sub(1))
    }
    #[cfg(not(windows))]
    {
        if is_symlink_path(path) || !path.is_file() {
            return Err(crate::tf!("目标硬链接不存在或不是普通文件：{}", path.display()));
        }
        let (vol, idx, nlinks) = file_identity_and_links(path)
            .ok_or_else(|| i18n::t("无法校验文件链接计数，出于安全已取消删除").to_string())?;
        if !is_valid_file_identity(vol, idx) {
            return Err(i18n::t("无法获取有效的文件底层索引，出于安全已取消删除").to_string());
        }
        if nlinks <= 1 {
            return Err(i18n::t(
                "安全拒绝删除：该文件当前链接数仅为 1（已是最后一份真实文件，删除会永久丢失数据）",
            )
            .to_string());
        }
        std::fs::remove_file(path).map_err(|e| crate::tf!("删除硬链接失败：{}", e))?;
        Ok(nlinks.saturating_sub(1))
    }
}

/// 删除一条硬链接后决定自动刷新的目标：
/// 若之前按单文件查询且删掉的正是查询目标本身，则切到组内仍在的一条兄弟路径再刷，避免刷出"文件不存在"误报。
pub(crate) fn next_hardlink_refresh_target(
    rep: &HardlinkScanReport,
    deleted_path: &str,
) -> Option<(Vec<PathBuf>, String, bool)> {
    if rep.targets.is_empty() {
        return None;
    }
    let del_norm = script::norm_path_cmp(deleted_path);
    if rep.is_single_file
        && script::norm_path_cmp(&rep.targets[0].to_string_lossy()) == del_norm
    {
        let survivor = rep
            .groups
            .iter()
            .flat_map(|g| g.paths.iter())
            .find(|p| script::norm_path_cmp(p) != del_norm)?;
        return Some((vec![PathBuf::from(survivor)], survivor.clone(), true));
    }
    Some((rep.targets.clone(), rep.target_label.clone(), false))
}

fn same_filesystem_volume(a: &Path, b: &Path) -> Option<bool> {
    #[cfg(windows)]
    {
        let va = resolve_windows_volume_prefix(a)?;
        let vb = resolve_windows_volume_prefix(b)?;
        Some(va.eq_ignore_ascii_case(&vb))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ma = std::fs::metadata(a).ok()?;
        let mb = std::fs::metadata(b).ok()?;
        Some(ma.dev() == mb.dev())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (a, b);
        None
    }
}

fn update_dup_progress(
    cell: &Arc<Mutex<DupCheckProgress>>,
    phase: &str,
    file: &str,
    bytes_done: u64,
    bytes_total: u64,
    files_done: usize,
    files_total: usize,
) {
    let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
    g.phase = phase.to_string();
    g.current_file = file.to_string();
    g.bytes_done = bytes_done;
    g.bytes_total = bytes_total;
    g.files_done = files_done;
    g.files_total = files_total;
}

/// 比对两个文件是否重复：
/// 1. 同一路径或相同底层物理索引（`(vol, idx)`）时直接识别为**硬链接**（免哈希）；
/// 2. 大小不同直接判定不重复；
/// 3. 大小一致时单遍流式计算 MD5 与 SHA-256 确认是否为相同文件。
pub(crate) fn compare_two_files(
    path_a: &Path,
    path_b: &Path,
    cancel: &AtomicBool,
    progress: &Arc<Mutex<DupCheckProgress>>,
) -> Result<PairCompareReport, String> {
    if !path_a.is_file() {
        return Err(crate::tf!("文件 A 不存在或不是普通文件：{}", path_a.display()));
    }
    if !path_b.is_file() {
        return Err(crate::tf!("文件 B 不存在或不是普通文件：{}", path_b.display()));
    }
    let meta_a = std::fs::metadata(path_a).map_err(|e| crate::tf!("读取文件 A 失败：{}", e))?;
    let meta_b = std::fs::metadata(path_b).map_err(|e| crate::tf!("读取文件 B 失败：{}", e))?;
    let size_a = meta_a.len();
    let size_b = meta_b.len();
    let pa_s = path_a.display().to_string();
    let pb_s = path_b.display().to_string();

    if script::norm_path_cmp(&pa_s) == script::norm_path_cmp(&pb_s) {
        return Ok(PairCompareReport {
            path_a: pa_s,
            path_b: pb_s,
            size_a,
            size_b,
            verdict: PairCompareVerdict::SamePath,
        });
    }

    let a_sym = is_symlink_path(path_a);
    let b_sym = is_symlink_path(path_b);
    if !a_sym && !b_sym {
        if let (Some((va, ia, la)), Some((vb, ib, lb))) =
            (file_identity_and_links(path_a), file_identity_and_links(path_b))
        {
            let eff_links = la.max(lb);
            if (va, ia) == (vb, ib)
                && is_valid_hardlink_identity(va, ia, eff_links)
                && is_valid_hardlink_identity(vb, ib, eff_links)
            {
                return Ok(PairCompareReport {
                    path_a: pa_s,
                    path_b: pb_s,
                    size_a,
                    size_b,
                    verdict: PairCompareVerdict::Hardlink { nlinks: eff_links },
                });
            }
        }
    }

    if size_a != size_b {
        return Ok(PairCompareReport {
            path_a: pa_s,
            path_b: pb_s,
            size_a,
            size_b,
            verdict: PairCompareVerdict::DifferentSize,
        });
    }

    let total_bytes = size_a.saturating_add(size_b);
    let name_a = path_a
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("A")
        .to_string();
    let name_b = path_b
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("B")
        .to_string();

    update_dup_progress(
        progress,
        i18n::t("计算 MD5 / SHA-256"),
        &name_a,
        0,
        total_bytes,
        0,
        2,
    );
    let digests_a = compute_file_digests_cached(path_a, cancel, |read_b| {
        update_dup_progress(
            progress,
            i18n::t("计算 MD5 / SHA-256"),
            &name_a,
            read_b,
            total_bytes,
            0,
            2,
        );
    })?;

    update_dup_progress(
        progress,
        i18n::t("计算 MD5 / SHA-256"),
        &name_b,
        size_a,
        total_bytes,
        1,
        2,
    );
    let _flush_guard = FlushDigestCacheGuard;
    let digests_b = compute_file_digests_cached(path_b, cancel, |read_b| {
        update_dup_progress(
            progress,
            i18n::t("计算 MD5 / SHA-256"),
            &name_b,
            size_a.saturating_add(read_b),
            total_bytes,
            1,
            2,
        );
    })?;
    flush_dup_digest_cache();
    update_dup_progress(
        progress,
        i18n::t("比对完成"),
        "",
        total_bytes,
        total_bytes,
        2,
        2,
    );

    let verdict = if digests_a.md5 == digests_b.md5 && digests_a.sha256 == digests_b.sha256 {
        PairCompareVerdict::SameContent {
            digests: digests_a,
            same_volume: !a_sym && !b_sym && same_filesystem_volume(path_a, path_b).unwrap_or(false),
        }
    } else {
        PairCompareVerdict::DifferentContent {
            digests_a,
            digests_b,
        }
    };

    Ok(PairCompareReport {
        path_a: pa_s,
        path_b: pb_s,
        size_a,
        size_b,
        verdict,
    })
}

/// 扫描目录内的重复文件：
/// 先按文件大小分桶，再按底层物理索引聚合已共享硬链接的副本；
/// 对同大小但不同物理索引的候选做头中尾采样与全量 MD5/SHA-256 校验，区分真重复与不同文件。
pub(crate) fn scan_duplicate_files(
    targets: &[PathBuf],
    label: String,
    min_bytes: u64,
    cancel: &AtomicBool,
    progress: &Arc<Mutex<DupCheckProgress>>,
) -> Result<DupScanReport, String> {
    let dirs: Vec<PathBuf> = targets
        .iter()
        .filter(|p| !is_symlink_path(p) && p.is_dir())
        .cloned()
        .collect();
    if dirs.is_empty() {
        return Err(i18n::t("请先选择有效的文件夹进行重复文件扫描").to_string());
    }

    const MAX_WALK_FILES: usize = 50_000;
    const MAX_WALK_DEPTH: usize = 6;
    let eff_min = min_bytes.max(1);
    let mut visited_dirs: HashSet<String> = HashSet::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut by_size: BTreeMap<u64, Vec<PathBuf>> = BTreeMap::new();
    let mut scanned_files = 0usize;

    let mut queue: std::collections::VecDeque<(PathBuf, usize)> = std::collections::VecDeque::new();
    for d in dirs {
        queue.push_back((d, 0));
    }

    update_dup_progress(progress, i18n::t("遍历目录…"), "", 0, 0, 0, 0);
    while let Some((cur, depth)) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            return Err(i18n::t("已取消目录查重扫描").to_string());
        }
        if scanned_files >= MAX_WALK_FILES {
            break;
        }
        let dkey = script::norm_path_cmp(&cur.to_string_lossy());
        if !visited_dirs.insert(dkey) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&cur) else {
            continue;
        };
        let mut entries: Vec<(PathBuf, bool, bool)> = rd
            .flatten()
            .filter_map(|e| {
                let ft = e.file_type().ok()?;
                if ft.is_symlink() {
                    return None;
                }
                Some((e.path(), ft.is_dir(), ft.is_file()))
            })
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (p, is_dir, is_file) in entries {
            if is_dir {
                if depth < MAX_WALK_DEPTH {
                    let sub_low = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !should_skip_scan_dir(&sub_low) {
                        queue.push_back((p, depth + 1));
                    }
                }
                continue;
            }
            if !is_file {
                continue;
            }
            if scanned_files >= MAX_WALK_FILES {
                break;
            }
            scanned_files += 1;
            if scanned_files.is_multiple_of(128) {
                update_dup_progress(
                    progress,
                    i18n::t("遍历目录…"),
                    &cur.display().to_string(),
                    0,
                    0,
                    scanned_files,
                    0,
                );
            }
            let Ok(meta) = std::fs::metadata(&p) else {
                continue;
            };
            let sz = meta.len();
            if sz < eff_min {
                continue;
            }
            let norm_p = script::norm_path_cmp(&p.to_string_lossy());
            if seen_paths.insert(norm_p) {
                by_size.entry(sz).or_default().push(p);
            }
        }
    }

    struct SizeCluster {
        size: u64,
        copy_groups: Vec<DupPhysicalCopy>,
    }

    let mut need_hash_clusters: Vec<SizeCluster> = Vec::new();
    let mut hardlink_only_groups: Vec<DupFileGroup> = Vec::new();
    let mut total_hash_bytes = 0u64;
    let mut total_hash_files = 0usize;

    for (sz, paths) in by_size {
        if paths.len() < 2 {
            continue;
        }
        let mut by_inode: BTreeMap<(u64, u64), DupPhysicalCopy> = BTreeMap::new();
        let mut fallback_idx = 0u64;
        for p in paths {
            let s = p.display().to_string();
            let (vol_idx, nlinks) = match file_identity_and_links(&p) {
                Some((v, i, nl)) if is_valid_file_identity(v, i) => ((v, i), nl),
                Some((_, _, nl)) => {
                    fallback_idx += 1;
                    ((u64::MAX, fallback_idx), nl)
                }
                None => {
                    fallback_idx += 1;
                    ((u64::MAX, fallback_idx), 1)
                }
            };
            let e = by_inode.entry(vol_idx).or_insert_with(|| DupPhysicalCopy {
                vol_idx,
                nlinks,
                paths: Vec::new(),
                same_volume_as_first: false,
            });
            e.nlinks = e.nlinks.max(nlinks);
            e.paths.push(s);
        }

        if by_inode.len() == 1 {
            if let Some(mut only) = by_inode.into_values().next() {
                only.same_volume_as_first = true;
                if only.paths.len() >= 2 {
                    hardlink_only_groups.push(DupFileGroup {
                        file_size: sz,
                        digests: None,
                        copies: vec![only],
                    });
                }
            }
            continue;
        }

        // 先对每个物理副本做 64KiB 头/中/尾快速指纹初筛，消除大部分不同文件
        type QuickFp = super::file_hash::QuickFileFingerprint;
        let mut by_fp: HashMap<QuickFp, Vec<DupPhysicalCopy>> = HashMap::new();
        for mut copy in by_inode.into_values() {
            copy.paths.sort();
            let Some(sample_s) = copy.paths.first() else {
                continue;
            };
            if let Some(fp) = quick_file_fingerprint(Path::new(sample_s), sz) {
                by_fp.entry(fp).or_default().push(copy);
            } else if copy.paths.len() >= 2 {
                copy.same_volume_as_first = true;
                hardlink_only_groups.push(DupFileGroup {
                    file_size: sz,
                    digests: None,
                    copies: vec![copy],
                });
            }
        }
        for (_, fp_copies) in by_fp {
            if fp_copies.len() >= 2 {
                total_hash_files += fp_copies.len();
                total_hash_bytes = total_hash_bytes
                    .saturating_add(sz.saturating_mul(fp_copies.len() as u64));
                need_hash_clusters.push(SizeCluster {
                    size: sz,
                    copy_groups: fp_copies,
                });
            } else if let Some(mut only) = fp_copies.into_iter().next() {
                if only.paths.len() >= 2 {
                    only.same_volume_as_first = true;
                    hardlink_only_groups.push(DupFileGroup {
                        file_size: sz,
                        digests: None,
                        copies: vec![only],
                    });
                }
            }
        }
    }

    let mut dup_groups: Vec<DupFileGroup> = Vec::new();
    let _flush_guard = FlushDigestCacheGuard;
    let mut hashed_bytes_base = 0u64;
    let mut hashed_files_done = 0usize;

    for cluster in need_hash_clusters {
        let mut by_digest: BTreeMap<(String, String), (FileDigests, Vec<DupPhysicalCopy>)> =
            BTreeMap::new();
        for mut copy in cluster.copy_groups {
            if cancel.load(Ordering::Relaxed) {
                return Err(i18n::t("已取消目录查重扫描").to_string());
            }
            let Some(sample_s) = copy.paths.first().cloned() else {
                continue;
            };
            let sample_name = Path::new(&sample_s)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&sample_s)
                .to_string();
            let res = match compute_file_digests_cached(Path::new(&sample_s), cancel, |read_b| {
                update_dup_progress(
                    progress,
                    i18n::t("计算 MD5 / SHA-256"),
                    &sample_name,
                    hashed_bytes_base.saturating_add(read_b),
                    total_hash_bytes,
                    hashed_files_done,
                    total_hash_files,
                );
            }) {
                Ok(d) => d,
                Err(e) => {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(e);
                    }
                    hashed_bytes_base = hashed_bytes_base.saturating_add(cluster.size);
                    hashed_files_done += 1;
                    if copy.paths.len() >= 2 {
                        copy.same_volume_as_first = true;
                        hardlink_only_groups.push(DupFileGroup {
                            file_size: cluster.size,
                            digests: None,
                            copies: vec![copy],
                        });
                    }
                    continue;
                }
            };
            hashed_bytes_base = hashed_bytes_base.saturating_add(cluster.size);
            hashed_files_done += 1;
            let key = (res.md5.clone(), res.sha256.clone());
            by_digest
                .entry(key)
                .or_insert_with(|| (res, Vec::new()))
                .1
                .push(copy);
        }
        for (_, (digests, mut copies)) in by_digest {
            if copies.len() >= 2 {
                copies.sort_by(|a, b| {
                    b.paths
                        .len()
                        .cmp(&a.paths.len())
                        .then_with(|| a.paths.first().cmp(&b.paths.first()))
                });
                let first_sample = copies[0].paths.first().cloned().unwrap_or_default();
                for (i, copy) in copies.iter_mut().enumerate() {
                    copy.same_volume_as_first = if i == 0 {
                        true
                    } else if !first_sample.is_empty() {
                        copy.paths.first().is_some_and(|p| {
                            same_filesystem_volume(Path::new(&first_sample), Path::new(p))
                                == Some(true)
                        })
                    } else {
                        false
                    };
                }
                dup_groups.push(DupFileGroup {
                    file_size: cluster.size,
                    digests: Some(digests),
                    copies,
                });
            } else if let Some(mut only) = copies.into_iter().next() {
                if only.paths.len() >= 2 {
                    only.same_volume_as_first = true;
                    hardlink_only_groups.push(DupFileGroup {
                        file_size: cluster.size,
                        digests: Some(digests),
                        copies: vec![only],
                    });
                }
            }
        }
    }
    flush_dup_digest_cache();

    dup_groups.sort_by(|a, b| {
        b.wasted_bytes()
            .cmp(&a.wasted_bytes())
            .then_with(|| b.file_size.cmp(&a.file_size))
    });
    hardlink_only_groups.sort_by_key(|a| std::cmp::Reverse(a.file_size));

    Ok(DupScanReport {
        target_label: label,
        targets: targets.to_vec(),
        min_bytes: eff_min,
        scanned_files,
        dup_groups,
        hardlink_only_groups,
    })
}

/// 将已确认重复的 `replace_dst` 安全替换为指向 `keep_src` 的硬链接以释放重复磁盘占用（供单测及无需进度回调的调用方）。
#[cfg(test)]
pub(crate) fn replace_duplicate_with_hardlink(keep_src: &Path, replace_dst: &Path) -> Result<(), String> {
    let cancel = AtomicBool::new(false);
    let progress = Arc::new(Mutex::new(DupCheckProgress::default()));
    replace_duplicate_with_hardlink_with_progress(keep_src, replace_dst, &cancel, &progress)
}

/// 将已确认重复的 `replace_dst` 安全替换为指向 `keep_src` 的硬链接以释放重复磁盘占用：
/// 重新核验两文件底层物理索引不同且大小与 MD5/SHA-256 完全一致（双线程并行重算，支持取消与实时进度），
/// 再采用「先试建临时硬链接 -> 备份原文件 -> 换入硬链接 -> 清理备份」的安全流程。
pub(crate) fn replace_duplicate_with_hardlink_with_progress(
    keep_src: &Path,
    replace_dst: &Path,
    cancel: &AtomicBool,
    progress: &Arc<Mutex<DupCheckProgress>>,
) -> Result<(), String> {
    if is_symlink_path(keep_src) || !keep_src.is_file() {
        return Err(crate::tf!("保留文件不存在或为符号链接：{}", keep_src.display()));
    }
    if is_symlink_path(replace_dst) || !replace_dst.is_file() {
        return Err(crate::tf!("待替换副本不存在或为符号链接：{}", replace_dst.display()));
    }
    if script::norm_path_cmp(&keep_src.to_string_lossy())
        == script::norm_path_cmp(&replace_dst.to_string_lossy())
    {
        return Err(i18n::t("源路径与目标路径相同，无需转换").to_string());
    }
    let Some((va, ia, la)) = file_identity_and_links(keep_src) else {
        return Err(i18n::t("无法校验源文件底层索引，出于安全已取消替换").to_string());
    };
    let Some((vb, ib, lb)) = file_identity_and_links(replace_dst) else {
        return Err(i18n::t("无法校验待替换文件底层索引，出于安全已取消替换").to_string());
    };
    if !is_valid_file_identity(va, ia) || !is_valid_file_identity(vb, ib) {
        return Err(i18n::t("无法获取有效的文件底层索引，出于安全已取消替换").to_string());
    }
    if (va, ia) == (vb, ib) {
        if is_valid_hardlink_identity(va, ia, la.max(lb)) {
            return Err(i18n::t("这两个路径已经是硬链接了，无需重复转换").to_string());
        }
        return Err(i18n::t("无法可靠校验两文件的底层索引，出于安全已取消替换").to_string());
    }
    let Some(pre_key_a) = file_digest_meta_key(keep_src) else {
        return Err(i18n::t("无法读取保留文件元数据（大小/修改时间/索引），出于安全已取消替换").to_string());
    };
    let Some(pre_key_b) = file_digest_meta_key(replace_dst) else {
        return Err(i18n::t("无法读取待替换副本元数据（大小/修改时间/索引），出于安全已取消替换").to_string());
    };
    let sz_a = pre_key_a.1;
    let sz_b = pre_key_b.1;
    if sz_a != sz_b {
        return Err(i18n::t("安全拒绝替换：两文件字节大小不一致").to_string());
    }
    match (
        quick_file_fingerprint(keep_src, sz_a),
        quick_file_fingerprint(replace_dst, sz_b),
    ) {
        (Some(fa), Some(fb)) if fa == fb => {}
        _ => {
            return Err(i18n::t("安全拒绝替换：文件内容快速指纹不一致或读取失败").to_string());
        }
    }
    // 破坏性替换前强制实时双线程并行重算双哈希：避免低精度 mtime 或过期磁盘缓存导致误替换，同时显著缩短超大文件等待时间
    let total_bytes = sz_a.saturating_add(sz_b);
    let done_a = std::sync::atomic::AtomicU64::new(0);
    let done_b = std::sync::atomic::AtomicU64::new(0);
    let name_a = keep_src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("A")
        .to_string();
    let name_b = replace_dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("B")
        .to_string();
    update_dup_progress(
        progress,
        i18n::t("复核 MD5 / SHA-256"),
        &name_b,
        0,
        total_bytes,
        0,
        2,
    );
    let (res_a, res_b) = std::thread::scope(|s| {
        let ha = s.spawn(|| {
            let r = compute_file_digests(keep_src, cancel, |b| {
                done_a.store(b, Ordering::Relaxed);
                let sum = b.saturating_add(done_b.load(Ordering::Relaxed));
                update_dup_progress(
                    progress,
                    i18n::t("复核 MD5 / SHA-256"),
                    &name_a,
                    sum,
                    total_bytes,
                    0,
                    2,
                );
            });
            if r.is_err() {
                cancel.store(true, Ordering::Relaxed);
            }
            r
        });
        let hb = s.spawn(|| {
            let r = compute_file_digests(replace_dst, cancel, |b| {
                done_b.store(b, Ordering::Relaxed);
                let sum = done_a.load(Ordering::Relaxed).saturating_add(b);
                update_dup_progress(
                    progress,
                    i18n::t("复核 MD5 / SHA-256"),
                    &name_b,
                    sum,
                    total_bytes,
                    0,
                    2,
                );
            });
            if r.is_err() {
                cancel.store(true, Ordering::Relaxed);
            }
            r
        });
        let ra = ha
            .join()
            .unwrap_or_else(|_| Err(i18n::t("校验源文件线程异常退出").to_string()));
        let rb = hb
            .join()
            .unwrap_or_else(|_| Err(i18n::t("校验目标副本线程异常退出").to_string()));
        (ra, rb)
    });
    let da = res_a?;
    let db = res_b?;
    update_dup_progress(
        progress,
        i18n::t("正在切换硬链接…"),
        &name_b,
        total_bytes,
        total_bytes,
        2,
        2,
    );
    if da.md5 != db.md5 || da.sha256 != db.sha256 {
        return Err(i18n::t("安全拒绝替换：文件内容校验不一致（MD5 / SHA-256 不匹配）").to_string());
    }
    // 哈希完成后、执行破坏性切换前再次核验两文件的元数据与底层物理索引未被替换/修改
    if is_symlink_path(keep_src) || is_symlink_path(replace_dst) {
        return Err(i18n::t("安全拒绝替换：校验期间文件变为符号链接，已取消操作").to_string());
    }
    let post_key_a = file_digest_meta_key(keep_src);
    let post_id_a = file_identity_and_links(keep_src);
    if post_key_a.as_ref() != Some(&pre_key_a)
        || !matches!(post_id_a, Some((v, i, _)) if (v, i) == (va, ia))
    {
        return Err(i18n::t("安全拒绝替换：校验期间保留文件发生变动，已取消操作").to_string());
    }
    let post_key_b = file_digest_meta_key(replace_dst);
    let post_id_b = file_identity_and_links(replace_dst);
    if post_key_b.as_ref() != Some(&pre_key_b)
        || !matches!(post_id_b, Some((v, i, _)) if (v, i) == (vb, ib))
    {
        return Err(i18n::t("安全拒绝替换：校验期间待替换文件发生变动，已取消操作").to_string());
    }
    let Some(dst_dir) = replace_dst.parent() else {
        return Err(i18n::t("无法解析目标文件所在目录").to_string());
    };
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nonce = format!(
        "{}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        seq
    );
    let tmp_link = dst_dir.join(format!(".ai_launcher_hl_{}.tmp", nonce));
    let tmp_bak = dst_dir.join(format!(".ai_launcher_bak_{}.tmp", nonce));

    if let Err(e) = std::fs::hard_link(keep_src, &tmp_link) {
        #[cfg(windows)]
        let cross_dev = e.raw_os_error() == Some(17);
        #[cfg(not(windows))]
        let cross_dev = e.raw_os_error() == Some(18);
        if cross_dev {
            return Err(crate::tf!(
                "转为硬链接失败：两文件不在同一磁盘分区，硬链接不能跨盘（{}）",
                e
            ));
        }
        return Err(crate::tf!("创建临时硬链接失败（已取消，未改动原文件）：{}", e));
    }

    if let Err(e) = std::fs::rename(replace_dst, &tmp_bak) {
        let _ = std::fs::remove_file(&tmp_link);
        return Err(crate::tf!("暂存待替换文件失败（已还原）：{}", e));
    }
    let verify_tmp_bak = |bak: &Path| -> bool {
        if is_symlink_path(bak) {
            return false;
        }
        let bak_id = file_identity_and_links(bak);
        let bak_key = file_digest_meta_key(bak);
        matches!(bak_id, Some((v, i, _)) if (v, i) == (vb, ib))
            && matches!(
                bak_key,
                Some((_, sz, mt, vi))
                    if sz == pre_key_b.1 && mt == pre_key_b.2 && vi == pre_key_b.3
            )
    };
    if !verify_tmp_bak(&tmp_bak) {
        let _ = std::fs::remove_file(&tmp_link);
        return Err(crate::tf!(
            "安全拒绝替换：暂存备份 {} 的底层身份或元数据与校验时不一致，为避免覆盖并发变更已跳过回滚并保留备份未删除",
            tmp_bak.display()
        ));
    }
    if let Err(e) = std::fs::rename(&tmp_link, replace_dst) {
        let _ = std::fs::rename(&tmp_bak, replace_dst);
        let _ = std::fs::remove_file(&tmp_link);
        return Err(crate::tf!("切换硬链接目标失败（已自动回滚原文件）：{}", e));
    }
    if !verify_tmp_bak(&tmp_bak) {
        return Err(crate::tf!(
            "已切换硬链接，但暂存备份 {} 的底层身份或元数据与校验时不一致，出于安全未删除该备份",
            tmp_bak.display()
        ));
    }
    // Windows 下杀毒软件/索引服务可能短暂占用刚重命名的备份文件，稍作重试减少误报
    let mut rm_err = None;
    for attempt in 0..4 {
        match std::fs::remove_file(&tmp_bak) {
            Ok(()) => {
                rm_err = None;
                break;
            }
            Err(e) => {
                rm_err = Some(e);
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
            }
        }
    }
    if let Some(e) = rm_err {
        return Err(crate::tf!(
            "已转为硬链接，但清理临时备份 {}（.ai_launcher_bak_*.tmp 残留）失败，备份文件仍保留在原目录，请确认未被占用后手动删除：{}",
            tmp_bak.display(),
            e
        ));
    }
    Ok(())
}

impl App {
    pub(crate) fn spawn_hardlink_query(
        &mut self,
        ctx: &egui::Context,
        targets: Vec<PathBuf>,
        label: String,
    ) {
        use std::sync::atomic::Ordering;
        if self.hardlink_tool.busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("正在查询硬链接，请稍候…"), false);
            return;
        }
        self.hardlink_tool.last_error = None;
        let busy = self.hardlink_tool.busy.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        let label_bg = label.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let res = query_hardlinks_for_paths(&targets, label_bg.clone());
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::HardlinkQueryDone {
                    target: label_bg,
                    res,
                });
            ctx2.request_repaint();
        });
    }

    pub(crate) fn spawn_dup_pair_compare(
        &mut self,
        ctx: &egui::Context,
        path_a: PathBuf,
        path_b: PathBuf,
    ) {
        if self.hardlink_tool.dup_dedupe_busy.load(Ordering::SeqCst) {
            self.set_msg(i18n::t("正在执行硬链接去重，请等待完成后再比对"), false);
            return;
        }
        if self.hardlink_tool.dup_pair_busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("正在比对重复文件，请稍候…"), false);
            return;
        }
        self.hardlink_tool.dup_pair_cancel.store(false, Ordering::SeqCst);
        self.hardlink_tool.dup_pair_error = None;
        *self
            .hardlink_tool
            .dup_pair_progress
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = DupCheckProgress::default();
        let busy = self.hardlink_tool.dup_pair_busy.clone();
        let cancel = self.hardlink_tool.dup_pair_cancel.clone();
        let progress = self.hardlink_tool.dup_pair_progress.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let res = compare_two_files(&path_a, &path_b, &cancel, &progress);
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::DupPairCompareDone(res));
            ctx2.request_repaint();
        });
    }

    pub(crate) fn spawn_dup_dir_scan(
        &mut self,
        ctx: &egui::Context,
        targets: Vec<PathBuf>,
        label: String,
    ) {
        if self.hardlink_tool.dup_dedupe_busy.load(Ordering::SeqCst) {
            self.set_msg(i18n::t("正在执行硬链接去重，请等待完成后再扫描"), false);
            return;
        }
        if self.hardlink_tool.dup_scan_busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("正在扫描重复文件，请稍候…"), false);
            return;
        }
        self.hardlink_tool.dup_scan_cancel.store(false, Ordering::SeqCst);
        self.hardlink_tool.dup_scan_error = None;
        *self
            .hardlink_tool
            .dup_scan_progress
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = DupCheckProgress::default();
        let busy = self.hardlink_tool.dup_scan_busy.clone();
        let cancel = self.hardlink_tool.dup_scan_cancel.clone();
        let progress = self.hardlink_tool.dup_scan_progress.clone();
        let min_bytes = self.hardlink_tool.dup_min_bytes;
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let res = scan_duplicate_files(&targets, label, min_bytes, &cancel, &progress);
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::DupDirScanDone(res));
            ctx2.request_repaint();
        });
    }

    pub(crate) fn spawn_dup_dedupe_hardlink(
        &mut self,
        ctx: &egui::Context,
        keep_src: PathBuf,
        replace_dst: PathBuf,
    ) {
        if self.hardlink_tool.dup_scan_busy.load(Ordering::SeqCst)
            || self.hardlink_tool.dup_pair_busy.load(Ordering::SeqCst)
        {
            self.set_msg(i18n::t("正在执行扫描或比对，请等待完成后再转为硬链接"), false);
            return;
        }
        if self.hardlink_tool.dup_dedupe_busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("正在校验并转为硬链接，请稍候…"), false);
            return;
        }
        self.hardlink_tool.dup_dedupe_cancel.store(false, Ordering::SeqCst);
        {
            let mut g = self
                .hardlink_tool
                .dup_dedupe_progress
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *g = DupCheckProgress {
                phase: i18n::t("准备复核校验…").to_string(),
                current_file: replace_dst
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string(),
                ..Default::default()
            };
        }
        let busy = self.hardlink_tool.dup_dedupe_busy.clone();
        let cancel = self.hardlink_tool.dup_dedupe_cancel.clone();
        let progress = self.hardlink_tool.dup_dedupe_progress.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        let ks_s = keep_src.display().to_string();
        let rd_s = replace_dst.display().to_string();
        self.set_msg(i18n::t("正在并行复核校验并替换为硬链接…"), false);
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let res = replace_duplicate_with_hardlink_with_progress(
                &keep_src,
                &replace_dst,
                &cancel,
                &progress,
            );
            let already_linked = res.is_ok()
                || matches!(
                    (file_identity_and_links(&keep_src), file_identity_and_links(&replace_dst)),
                    (Some((va, ia, la)), Some((vb, ib, lb)))
                        if (va, ia) == (vb, ib)
                            && is_valid_hardlink_identity(va, ia, la.max(lb))
                );
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::DupDedupeDone {
                    keep_src: ks_s,
                    replace_dst: rd_s,
                    already_linked,
                    res,
                });
            ctx2.request_repaint();
        });
    }

    pub(super) fn tools_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, th: theme::Theme) {
        use egui_phosphor::regular as icons;
        use std::sync::atomic::Ordering;

        let dark = ui.visuals().dark_mode;
        let ok_col = theme::readable_accent(theme::OK, dark);
        let warn_col = theme::readable_accent(theme::WARN, dark);
        let err_col = theme::readable_accent(theme::ERR, dark);
        let info_col = theme::readable_accent(egui::Color32::from_rgb(90, 180, 240), dark);

        let picking = self.picker_busy.load(Ordering::SeqCst);
        let querying = self.hardlink_tool.busy.load(Ordering::SeqCst);

        if let Some((_, at)) = self.hardlink_tool.confirm_delete_path {
            let timeout = std::time::Duration::from_secs(6);
            if at.elapsed() >= timeout {
                self.hardlink_tool.confirm_delete_path = None;
            } else {
                ctx.request_repaint_after(timeout.saturating_sub(at.elapsed()));
            }
        }
        if let Some((_, _, at)) = self.hardlink_tool.confirm_dedupe {
            let timeout = std::time::Duration::from_secs(6);
            if at.elapsed() >= timeout {
                self.hardlink_tool.confirm_dedupe = None;
            } else {
                ctx.request_repaint_after(timeout.saturating_sub(at.elapsed()));
            }
        }

        let mut start_query: Option<(Vec<PathBuf>, String)> = None;
        let mut do_create = false;
        let mut delete_target: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("tools_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(i18n::t("实用工具")).size(18.0).strong());
                    ui.add_space(4.0);
                    if theme::pill(ui, i18n::t("硬链接管理"), self.hardlink_tool.subtab == 0).clicked() {
                        self.hardlink_tool.subtab = 0;
                    }
                    if theme::pill(ui, i18n::t("重复文件查询"), self.hardlink_tool.subtab == 1).clicked() {
                        self.hardlink_tool.subtab = 1;
                    }
                    if theme::pill(ui, i18n::t("指纹反查"), self.hardlink_tool.subtab == 2).clicked() {
                        self.hardlink_tool.subtab = 2;
                    }
                });
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(match self.hardlink_tool.subtab {
                            0 => i18n::t("跨模型文件夹共享 PLE / N-gram / mmproj / 权重分片（0 额外磁盘空间）"),
                            1 => i18n::t("先检底层索引判硬链接，再算 MD5 / SHA-256 核验是否为相同文件"),
                            _ => i18n::t("按 MD5 / SHA-256 反查已扫描缓存中对应的文件"),
                        })
                        .weak()
                        .size(12.0),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);

                if self.hardlink_tool.subtab == 1 {
                    self.draw_duplicate_checker_subtab(ctx, ui, th);
                    return;
                }
                if self.hardlink_tool.subtab == 2 {
                    self.draw_reverse_lookup_subtab(ctx, ui, th);
                    return;
                }

                // 1. 创建 / 设定硬链接卡片
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(theme::icon_rich_job(
                        icons::LINK_SIMPLE,
                        14.0,
                        i18n::t("创建 / 设定硬链接"),
                        13.5,
                        th.text,
                    ));
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t(
                                "需源文件和目标目录位于同一磁盘分区；支持直接改名成期望的分片名（如 *-00002-of-00002.gguf）",
                            ))
                            .weak()
                            .size(11.5),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);

                    let has_model_dirs = !self.config.model_dirs.is_empty();
                    let col2_avail = (ui.available_width() - 96.0).max(120.0);
                    let w_single_btn = (col2_avail - 98.0).clamp(100.0, 560.0);
                    let w_dst_dir = (col2_avail - if has_model_dirs { 208.0 } else { 98.0 }).clamp(100.0, 560.0);
                    let w_dst_name = (col2_avail - 88.0).clamp(140.0, 560.0);
                    egui::Grid::new("hardlink_create_grid")
                        .num_columns(2)
                        .spacing([10.0, 8.0])
                        .min_row_height(28.0)
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(i18n::t("源文件")).weak());
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.hardlink_tool.create_src)
                                        .desired_width(w_single_btn)
                                        .hint_text(i18n::t("已有真实文件的完整路径（也可直接从下方查询结果点「+ 新增硬链接」）")),
                                );
                                if ui
                                    .add_enabled_ui(!picking, |ui| {
                                        theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("选文件…"), false)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    self.spawn_picker(ctx, || {
                                        BgUiResult::PickedHardlinkSrcFile(pick_any_file())
                                    });
                                }
                            });
                            ui.end_row();

                            ui.label(egui::RichText::new(i18n::t("目标目录")).weak());
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.hardlink_tool.create_dst_dir)
                                        .desired_width(w_dst_dir)
                                        .hint_text(i18n::t("要生成硬链接的目标文件夹路径")),
                                );
                                if ui
                                    .add_enabled_ui(!picking, |ui| {
                                        theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("选目录…"), false)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    self.spawn_picker(ctx, || {
                                        BgUiResult::PickedHardlinkDstDir(pick_directory())
                                    });
                                }
                                if has_model_dirs {
                                    let dirs_snap = self.config.model_dirs.clone();
                                    ui.menu_button(i18n::t("常用目录 ▾"), |ui| {
                                        for d in &dirs_snap {
                                            if ui.selectable_label(self.hardlink_tool.create_dst_dir.trim() == d.as_str(), d).clicked() {
                                                self.hardlink_tool.create_dst_dir = d.clone();
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                }
                            });
                            ui.end_row();

                            ui.label(egui::RichText::new(i18n::t("目标文件名")).weak());
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.hardlink_tool.create_dst_name)
                                        .desired_width(w_dst_name)
                                        .hint_text(i18n::t("留空则与源文件名相同，可自定义（例如改名为 *-00002-of-00002.gguf）")),
                                );
                                if ui
                                    .add_enabled_ui(!self.hardlink_tool.create_src.trim().is_empty(), |ui| {
                                        theme::small_icon_button(ui, icons::ARROWS_CLOCKWISE, i18n::t("同名"), false)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    if let Some(fname) = Path::new(self.hardlink_tool.create_src.trim())
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                    {
                                        self.hardlink_tool.create_dst_name = fname.to_string();
                                        self.hardlink_tool.last_auto_dst_name = fname.to_string();
                                    }
                                }
                            });
                            ui.end_row();
                        });

                    let src_trim = self.hardlink_tool.create_src.trim().to_string();
                    let dst_dir_trim = self.hardlink_tool.create_dst_dir.trim().to_string();
                    let eff_name = if self.hardlink_tool.create_dst_name.trim().is_empty() {
                        Path::new(&src_trim)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_string()
                    } else {
                        self.hardlink_tool.create_dst_name.trim().to_string()
                    };
                    if !dst_dir_trim.is_empty() && !eff_name.is_empty() {
                        let preview = Path::new(&dst_dir_trim).join(&eff_name);
                        let preview_str = preview.display().to_string();
                        let same_vol = if !src_trim.is_empty() {
                            let need_recompute = match &self.hardlink_tool.create_vol_cache {
                                Some((cs, cd, _)) => cs != &src_trim || cd != &dst_dir_trim,
                                None => true,
                            };
                            if need_recompute {
                                let sp = Path::new(&src_trim);
                                let dp = Path::new(&dst_dir_trim);
                                let res = if sp.is_file() && dp.is_dir() {
                                    same_filesystem_volume(sp, dp)
                                } else {
                                    None
                                };
                                self.hardlink_tool.create_vol_cache =
                                    Some((src_trim.clone(), dst_dir_trim.clone(), res));
                                res
                            } else {
                                self.hardlink_tool
                                    .create_vol_cache
                                    .as_ref()
                                    .and_then(|(_, _, res)| *res)
                            }
                        } else {
                            None
                        };
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(i18n::t("目标路径：")).weak().size(11.5));
                            match same_vol {
                                Some(true) => {
                                    theme::chip(ui, i18n::t("同分区 ✓"), ok_col);
                                }
                                Some(false) => {
                                    theme::chip(ui, i18n::t("跨分区（无法硬链接）"), err_col);
                                }
                                None => {}
                            }
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&preview_str).monospace().size(11.5),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&preview_str);
                        });
                    }

                    ui.add_space(6.0);
                    let can_create = !src_trim.is_empty() && !dst_dir_trim.is_empty() && !eff_name.is_empty();
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled_ui(can_create, |ui| {
                                theme::small_icon_button(ui, icons::PLUS, i18n::t("创建硬链接"), true)
                            })
                            .inner
                            .clicked()
                        {
                            do_create = true;
                        }
                        if (!src_trim.is_empty() || !dst_dir_trim.is_empty() || !self.hardlink_tool.create_dst_name.is_empty())
                            && theme::small_icon_button(ui, icons::X, i18n::t("清空"), false).clicked()
                        {
                            self.hardlink_tool.create_src.clear();
                            self.hardlink_tool.create_dst_dir.clear();
                            self.hardlink_tool.create_dst_name.clear();
                            self.hardlink_tool.last_auto_dst_name.clear();
                            self.hardlink_tool.create_vol_cache = None;
                        }
                    });
                });

                ui.add_space(10.0);

                // 2. 硬链接查询与结果列表卡片
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(theme::icon_rich_job(
                        icons::MAGNIFYING_GLASS,
                        14.0,
                        i18n::t("硬链接查询"),
                        13.5,
                        th.text,
                    ));
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::t(
                                "可输入/拖入单个文件（查它的全部兄弟硬链接）或文件夹（扫描目录内全部硬链接组）",
                            ))
                            .weak()
                            .size(11.5),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);

                    let q_w = (ui.available_width() - 256.0).clamp(140.0, 620.0);
                    ui.horizontal(|ui| {
                        let te = ui.add(
                            egui::TextEdit::singleline(&mut self.hardlink_tool.query_path)
                                .desired_width(q_w)
                                .hint_text(i18n::t("输入文件或文件夹路径，支持直接拖拽文件/目录到窗口")),
                        );
                        if te.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && !querying
                            && !self.hardlink_tool.query_path.trim().is_empty()
                        {
                            let qt = self.hardlink_tool.query_path.trim().to_string();
                            start_query = Some((vec![PathBuf::from(&qt)], qt));
                        }
                        if ui
                            .add_enabled_ui(!picking && !querying, |ui| {
                                theme::small_icon_button(ui, icons::FILE, i18n::t("选文件…"), false)
                            })
                            .inner
                            .clicked()
                        {
                            self.spawn_picker(ctx, || {
                                BgUiResult::PickedHardlinkQueryPath(pick_any_file())
                            });
                        }
                        if ui
                            .add_enabled_ui(!picking && !querying, |ui| {
                                theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("选目录…"), false)
                            })
                            .inner
                            .clicked()
                        {
                            self.spawn_picker(ctx, || {
                                BgUiResult::PickedHardlinkQueryPath(pick_directory())
                            });
                        }
                        if ui
                            .add_enabled_ui(!querying && !self.hardlink_tool.query_path.trim().is_empty(), |ui| {
                                theme::small_icon_button(ui, icons::MAGNIFYING_GLASS, i18n::t("查询"), true)
                            })
                            .inner
                            .clicked()
                        {
                            let qt = self.hardlink_tool.query_path.trim().to_string();
                            start_query = Some((vec![PathBuf::from(&qt)], qt));
                        }
                    });
                    if !self.config.model_dirs.is_empty() || querying {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if !self.config.model_dirs.is_empty()
                                && ui
                                    .add_enabled_ui(!querying, |ui| {
                                        theme::small_soft_accent_button(
                                            ui,
                                            icons::BOOKS,
                                            i18n::t("扫描已配置模型目录"),
                                        )
                                    })
                                    .inner
                                    .clicked()
                            {
                                let dirs: Vec<PathBuf> = self
                                    .config
                                    .model_dirs
                                    .iter()
                                    .map(PathBuf::from)
                                    .filter(|p| p.is_dir())
                                    .collect();
                                if dirs.is_empty() {
                                    self.set_msg(i18n::t("已登记的模型目录均不可访问，请检查路径或外接盘"), true);
                                } else {
                                    start_query = Some((dirs, i18n::t("全部已配置模型目录").to_string()));
                                }
                            }
                            if querying {
                                ui.spinner();
                            }
                        });
                    }

                    if let Some(ref err) = self.hardlink_tool.last_error {
                        ui.add_space(4.0);
                        ui.colored_label(err_col, err);
                    }

                    if let Some(rep) = self.hardlink_tool.report.clone() {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(crate::tf!("查询目标：{}", rep.target_label))
                                        .strong()
                                        .size(12.5),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&rep.target_label);
                            if !rep.is_single_file {
                                theme::chip(
                                    ui,
                                    &crate::tf!("扫描文件 {}", rep.scanned_files),
                                    th.text_weak,
                                );
                            }
                            theme::chip(
                                ui,
                                &crate::tf!("{} 组 / {} 条路径", rep.groups.len(), rep.total_links()),
                                info_col,
                            );
                            let saved = rep.total_saved_bytes();
                            if saved > 0 {
                                theme::chip(
                                    ui,
                                    &crate::tf!("已节省空间 {}", fmt_bytes(saved)),
                                    ok_col,
                                );
                            }
                        });
                        if !rep.targets.is_empty() || !rep.groups.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if !rep.targets.is_empty()
                                    && ui
                                        .add_enabled_ui(!querying, |ui| {
                                            theme::small_icon_button(
                                                ui,
                                                icons::ARROWS_CLOCKWISE,
                                                i18n::t("刷新"),
                                                false,
                                            )
                                        })
                                        .inner
                                        .clicked()
                                {
                                    start_query = Some((rep.targets.clone(), rep.target_label.clone()));
                                }
                                if !rep.groups.is_empty() {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.hardlink_tool.filter)
                                            .desired_width(220.0)
                                            .hint_text(i18n::t("按文件名或路径筛选…")),
                                    );
                                }
                            });
                        }

                        let q_filter = self.hardlink_tool.filter.trim().to_ascii_lowercase();
                        let shown_groups: Vec<&HardlinkGroup> = rep
                            .groups
                            .iter()
                            .filter(|g| {
                                q_filter.is_empty()
                                    || g.paths
                                        .iter()
                                        .any(|p| p.to_ascii_lowercase().contains(&q_filter))
                            })
                            .collect();

                        if shown_groups.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(if rep.groups.is_empty() {
                                    i18n::t("未发现链接数 ≥ 2 的硬链接文件")
                                } else {
                                    i18n::t("没有匹配当前筛选条件的硬链接记录")
                                })
                                .weak(),
                            );
                        } else {
                            for (gidx, g) in shown_groups.iter().enumerate() {
                                ui.add_space(6.0);
                                theme::card(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        let sample_name = g
                                            .paths
                                            .first()
                                            .and_then(|p| Path::new(p).file_name())
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("file");
                                        ui.label(
                                            egui::RichText::new(format!("#{}  {}", gidx + 1, sample_name))
                                                .strong()
                                                .size(12.5),
                                        );
                                        theme::chip(
                                            ui,
                                            &crate::tf!("单份 {}", fmt_bytes(g.file_size)),
                                            th.text_weak,
                                        );
                                        if g.nlinks >= 2 {
                                            theme::chip(
                                                ui,
                                                &crate::tf!("链接数 {}", g.nlinks),
                                                ok_col,
                                            );
                                            theme::chip(
                                                ui,
                                                &crate::tf!(
                                                    "省 {}",
                                                    fmt_bytes(g.file_size.saturating_mul(g.nlinks - 1))
                                                ),
                                                info_col,
                                            );
                                        } else {
                                            theme::chip(ui, i18n::t("仅 1 份（未硬链接）"), warn_col);
                                        }
                                        if let Some(first_p) = g.paths.first() {
                                            if theme::small_soft_accent_button(
                                                ui,
                                                icons::PLUS,
                                                i18n::t("新增硬链接"),
                                            )
                                            .on_hover_text(i18n::t("将该文件填入上方「创建硬链接」源路径"))
                                            .clicked()
                                            {
                                                self.hardlink_tool.create_src = first_p.clone();
                                                self.hardlink_tool.create_vol_cache = None;
                                                if let Some(fname) =
                                                    Path::new(first_p).file_name().and_then(|n| n.to_str())
                                                {
                                                    if self.hardlink_tool.create_dst_name.trim().is_empty()
                                                        || self.hardlink_tool.create_dst_name
                                                            == self.hardlink_tool.last_auto_dst_name
                                                    {
                                                        self.hardlink_tool.create_dst_name = fname.to_string();
                                                        self.hardlink_tool.last_auto_dst_name = fname.to_string();
                                                    }
                                                }
                                            }
                                        }
                                    });
                                    ui.add_space(4.0);
                                    let can_delete_any = g.nlinks >= 2;
                                    for p_str in &g.paths {
                                        let row_w = ui.available_width().max(120.0);
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(row_w, 26.0),
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let confirming = self
                                                    .hardlink_tool
                                                    .confirm_delete_path
                                                    .as_ref()
                                                    .is_some_and(|(cp, _)| cp == p_str);
                                                let del_lbl = if confirming {
                                                    i18n::t("确认删除？")
                                                } else {
                                                    i18n::t("删除硬链接")
                                                };
                                                let dedupe_active = self
                                                    .hardlink_tool
                                                    .dup_dedupe_busy
                                                    .load(std::sync::atomic::Ordering::SeqCst);
                                                let del_btn = ui.add_enabled_ui(can_delete_any && !dedupe_active, |ui| {
                                                    theme::small_icon_button(
                                                        ui,
                                                        icons::TRASH,
                                                        del_lbl,
                                                        confirming,
                                                    )
                                                });
                                                let del_resp = if !can_delete_any {
                                                    del_btn.inner.on_disabled_hover_text(i18n::t(
                                                        "最后 1 份真实文件，禁止从硬链接工具删除以防丢数据",
                                                    ))
                                                } else {
                                                    del_btn.inner
                                                };
                                                if can_delete_any && !dedupe_active && del_resp.clicked() {
                                                    if confirming {
                                                        self.hardlink_tool.confirm_delete_path = None;
                                                        delete_target = Some(p_str.clone());
                                                    } else {
                                                        self.hardlink_tool.confirm_delete_path =
                                                            Some((p_str.clone(), std::time::Instant::now()));
                                                    }
                                                }
                                                if theme::small_icon_button(
                                                    ui,
                                                    icons::COPY,
                                                    i18n::t("复制"),
                                                    false,
                                                )
                                                .clicked()
                                                {
                                                    ctx.copy_text(p_str.clone());
                                                    self.set_msg(i18n::t("已复制路径"), false);
                                                }
                                                if theme::small_icon_button(
                                                    ui,
                                                    icons::ARROW_SQUARE_OUT,
                                                    i18n::t("定位"),
                                                    false,
                                                )
                                                .on_hover_text(i18n::t("在文件管理器中显示该文件"))
                                                .clicked()
                                                {
                                                    match script::reveal_file(Path::new(p_str)) {
                                                        Ok(msg) => self.set_msg(msg, false),
                                                        Err(e) => self.set_msg(e, true),
                                                    }
                                                }
                                                let left_w = ui.available_width().max(40.0);
                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(left_w, 26.0),
                                                    egui::Layout::left_to_right(egui::Align::Center),
                                                    |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(p_str)
                                                                    .monospace()
                                                                    .size(11.5),
                                                            )
                                                            .truncate(),
                                                        )
                                                        .on_hover_text(p_str);
                                                    },
                                                );
                                            },
                                        );
                                    }
                                });
                            }
                        }
                    }
                });
            });

        if do_create {
            let src = PathBuf::from(self.hardlink_tool.create_src.trim());
            let dst_dir = PathBuf::from(self.hardlink_tool.create_dst_dir.trim());
            let dst_name = if self.hardlink_tool.create_dst_name.trim().is_empty() {
                src.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string()
            } else {
                self.hardlink_tool.create_dst_name.trim().to_string()
            };
            match create_hardlink_checked(&src, &dst_dir, &dst_name) {
                Ok(created_path) => {
                    let created_s = created_path.display().to_string();
                    self.hardlink_tool.create_vol_cache = None;
                    invalidate_file_exists_cache(&created_s);
                    invalidate_all_companion_caches();
                    self.set_msg(crate::tf!("已创建硬链接：{}", created_s), false);
                    if let Some(ref rep) = self.hardlink_tool.report {
                        if !rep.targets.is_empty() && start_query.is_none() {
                            start_query = Some((rep.targets.clone(), rep.target_label.clone()));
                        }
                    } else if start_query.is_none() {
                        self.hardlink_tool.query_path = created_s.clone();
                        start_query = Some((vec![created_path], created_s));
                    }
                }
                Err(e) => {
                    self.set_msg(e, true);
                }
            }
        }

        if let Some(del_p) = delete_target {
            match delete_hardlink_safe(Path::new(&del_p)) {
                Ok(rem) => {
                    self.hardlink_tool.create_vol_cache = None;
                    invalidate_file_exists_cache(&del_p);
                    invalidate_all_companion_caches();
                    self.set_msg(
                        crate::tf!("已删除硬链接：{}（剩余链接数 {}）", del_p, rem),
                        false,
                    );
                    if start_query.is_none() {
                        if let Some(ref rep) = self.hardlink_tool.report {
                            if let Some((targets, label, update_q)) =
                                next_hardlink_refresh_target(rep, &del_p)
                            {
                                if update_q {
                                    self.hardlink_tool.query_path = label.clone();
                                }
                                start_query = Some((targets, label));
                            }
                        }
                    }
                }
                Err(e) => {
                    self.set_msg(e, true);
                }
            }
        }

        if let Some((targets, label)) = start_query {
            self.spawn_hardlink_query(ctx, targets, label);
        }
    }

    fn draw_duplicate_checker_subtab(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        th: theme::Theme,
    ) {
        use egui_phosphor::regular as icons;

        let dark = ui.visuals().dark_mode;
        let ok_col = theme::readable_accent(theme::OK, dark);
        let warn_col = theme::readable_accent(theme::WARN, dark);
        let err_col = theme::readable_accent(theme::ERR, dark);
        let info_col = theme::readable_accent(egui::Color32::from_rgb(90, 180, 240), dark);

        let picking = self.picker_busy.load(Ordering::SeqCst);
        let pair_busy = self.hardlink_tool.dup_pair_busy.load(Ordering::SeqCst);
        let scan_busy = self.hardlink_tool.dup_scan_busy.load(Ordering::SeqCst);
        let dedupe_busy = self.hardlink_tool.dup_dedupe_busy.load(Ordering::SeqCst);
        if pair_busy || scan_busy || dedupe_busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }

        let mut start_pair: Option<(PathBuf, PathBuf)> = None;
        let mut start_scan: Option<(Vec<PathBuf>, String)> = None;
        let mut do_dedupe: Option<(PathBuf, PathBuf)> = None;

        // 卡片 1：双文件直接比对（硬链接 + MD5 / SHA-256）
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::icon_rich_job(
                icons::LINK_SIMPLE,
                14.0,
                i18n::t("双文件重复比对（硬链接检测 + MD5 / SHA-256）"),
                13.5,
                th.text,
            ));
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "先检查是否为硬链接；若不是硬链接则对比体积并流式计算 MD5 与 SHA-256 核验内容",
                    ))
                    .weak()
                    .size(11.5),
                )
                .wrap(),
            );
            ui.add_space(6.0);

            let field_w = (ui.available_width() - 196.0).clamp(140.0, 620.0);
            let mut enter_pair = false;
            egui::Grid::new("dup_pair_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .min_row_height(28.0)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(i18n::t("文件 A")).weak());
                    ui.horizontal(|ui| {
                        let te_a = ui.add_enabled(
                            !pair_busy,
                            egui::TextEdit::singleline(&mut self.hardlink_tool.dup_path_a)
                                .desired_width(field_w)
                                .hint_text(i18n::t("第一个文件路径（支持直接拖入 1~2 个文件）")),
                        );
                        if te_a.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            enter_pair = true;
                        }
                        if ui
                            .add_enabled_ui(!picking && !pair_busy, |ui| {
                                theme::small_icon_button(ui, icons::FILE, i18n::t("选文件…"), false)
                            })
                            .inner
                            .clicked()
                        {
                            self.spawn_picker(ctx, || BgUiResult::PickedDupFileA(pick_any_file()));
                        }
                    });
                    ui.end_row();

                    ui.label(egui::RichText::new(i18n::t("文件 B")).weak());
                    ui.horizontal(|ui| {
                        let te_b = ui.add_enabled(
                            !pair_busy,
                            egui::TextEdit::singleline(&mut self.hardlink_tool.dup_path_b)
                                .desired_width(field_w)
                                .hint_text(i18n::t("第二个文件路径（将比对是否硬链接或内容相同）")),
                        );
                        if te_b.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            enter_pair = true;
                        }
                        if ui
                            .add_enabled_ui(!picking && !pair_busy, |ui| {
                                theme::small_icon_button(ui, icons::FILE, i18n::t("选文件…"), false)
                            })
                            .inner
                            .clicked()
                        {
                            self.spawn_picker(ctx, || BgUiResult::PickedDupFileB(pick_any_file()));
                        }
                    });
                    ui.end_row();
                });

            ui.add_space(6.0);
            let a_trim = self.hardlink_tool.dup_path_a.trim().to_string();
            let b_trim = self.hardlink_tool.dup_path_b.trim().to_string();
            let dedupe_busy_pair = self
                .hardlink_tool
                .dup_dedupe_busy
                .load(std::sync::atomic::Ordering::SeqCst);
            if enter_pair && !pair_busy && !dedupe_busy_pair && !a_trim.is_empty() && !b_trim.is_empty() {
                start_pair = Some((PathBuf::from(&a_trim), PathBuf::from(&b_trim)));
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled_ui(!pair_busy && !dedupe_busy_pair && !a_trim.is_empty() && !b_trim.is_empty(), |ui| {
                        theme::small_icon_button(
                            ui,
                            icons::MAGNIFYING_GLASS,
                            i18n::t("开始比对"),
                            true,
                        )
                    })
                    .inner
                    .clicked()
                {
                    start_pair = Some((PathBuf::from(&a_trim), PathBuf::from(&b_trim)));
                }
                if ui
                    .add_enabled_ui(!pair_busy && (!a_trim.is_empty() || !b_trim.is_empty()), |ui| {
                        theme::small_icon_button(
                            ui,
                            icons::ARROWS_CLOCKWISE,
                            i18n::t("交换 A/B"),
                            false,
                        )
                    })
                    .inner
                    .clicked()
                {
                    std::mem::swap(
                        &mut self.hardlink_tool.dup_path_a,
                        &mut self.hardlink_tool.dup_path_b,
                    );
                    self.hardlink_tool.dup_pair_report = None;
                    self.hardlink_tool.dup_pair_error = None;
                    self.hardlink_tool.confirm_dedupe = None;
                }
                if !pair_busy
                    && (!a_trim.is_empty()
                        || !b_trim.is_empty()
                        || self.hardlink_tool.dup_pair_report.is_some())
                    && theme::small_icon_button(ui, icons::X, i18n::t("清空"), false).clicked()
                {
                    self.hardlink_tool.dup_path_a.clear();
                    self.hardlink_tool.dup_path_b.clear();
                    self.hardlink_tool.dup_pair_report = None;
                    self.hardlink_tool.dup_pair_error = None;
                    self.hardlink_tool.confirm_dedupe = None;
                }
                if pair_busy {
                    ui.spinner();
                    let prog = self
                        .hardlink_tool
                        .dup_pair_progress
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let pct = if prog.bytes_total > 0 {
                        (prog.bytes_done as f64 * 100.0 / prog.bytes_total as f64).min(100.0)
                    } else {
                        0.0
                    };
                    let ptxt = if prog.bytes_total > 0 {
                        crate::tf!(
                            "{} {} ({}% · {}/{})",
                            prog.phase,
                            prog.current_file,
                            format!("{:.0}", pct),
                            fmt_bytes(prog.bytes_done),
                            fmt_bytes(prog.bytes_total)
                        )
                    } else {
                        prog.phase
                    };
                    ui.label(egui::RichText::new(ptxt).weak().size(11.5));
                    if theme::small_icon_button(ui, icons::X, i18n::t("取消"), false).clicked() {
                        self.hardlink_tool.dup_pair_cancel.store(true, Ordering::SeqCst);
                    }
                }
            });

            if let Some(ref err) = self.hardlink_tool.dup_pair_error {
                ui.add_space(4.0);
                ui.colored_label(err_col, err);
            }

            if let Some(rep) = self.hardlink_tool.dup_pair_report.clone() {
                ui.add_space(6.0);
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match &rep.verdict {
                        PairCompareVerdict::SamePath => {
                            theme::chip(ui, i18n::t("同一文件路径"), info_col);
                            ui.add(egui::Label::new(i18n::t("文件 A 与文件 B 指向同一路径。")).wrap());
                        }
                        PairCompareVerdict::Hardlink { nlinks } => {
                            ui.horizontal_wrapped(|ui| {
                                theme::chip(ui, i18n::t("是硬链接 ✓"), ok_col);
                                theme::chip(ui, &crate::tf!("链接数 {}", nlinks), info_col);
                                theme::chip(ui, &crate::tf!("单份 {}", fmt_bytes(rep.size_a)), th.text_weak);
                            });
                            ui.add(
                                egui::Label::new(i18n::t(
                                    "两路径共享同一底层物理数据（0 额外磁盘占用），无需再计算 MD5 / SHA-256。",
                                ))
                                .wrap(),
                            );
                        }
                        PairCompareVerdict::DifferentSize => {
                            ui.horizontal_wrapped(|ui| {
                                theme::chip(ui, i18n::t("不是相同文件"), warn_col);
                                theme::chip(ui, &crate::tf!("A: {}", fmt_bytes(rep.size_a)), th.text_weak);
                                theme::chip(ui, &crate::tf!("B: {}", fmt_bytes(rep.size_b)), th.text_weak);
                            });
                            ui.add(
                                egui::Label::new(i18n::t(
                                    "两者不是硬链接，且文件字节大小不同，内容一定不同。",
                                ))
                                .wrap(),
                            );
                        }
                        PairCompareVerdict::SameContent { digests, same_volume } => {
                            ui.horizontal_wrapped(|ui| {
                                theme::chip(ui, i18n::t("重复文件（内容完全相同）"), err_col);
                                theme::chip(
                                    ui,
                                    &crate::tf!("可释放 {}", fmt_bytes(rep.size_a)),
                                    warn_col,
                                );
                                if *same_volume {
                                    theme::chip(ui, i18n::t("同分区 · 可转硬链接"), info_col);
                                } else {
                                    theme::chip(ui, i18n::t("跨分区"), th.text_weak);
                                }
                            });
                            ui.add(
                                egui::Label::new(i18n::t(
                                    "两者不是硬链接，但 MD5 与 SHA-256 完全一致，磁盘上存放了两份独立副本。",
                                ))
                                .wrap(),
                            );
                            draw_digest_copy_row(ui, ctx, None, digests, &mut |msg| {
                                self.set_msg(msg, false);
                            });
                            if *same_volume {
                                let confirming = self
                                    .hardlink_tool
                                    .confirm_dedupe
                                    .as_ref()
                                    .is_some_and(|(a, b, _)| a == &rep.path_a && b == &rep.path_b);
                                let lbl = if confirming {
                                    i18n::t("确认将 B 转为指向 A 的硬链接？")
                                } else {
                                    i18n::t("将 B 转为硬链接（保留 A，释放空间）")
                                };
                                if ui
                                    .add_enabled_ui(!dedupe_busy && !scan_busy && !pair_busy, |ui| {
                                        theme::small_icon_button(ui, icons::LINK_SIMPLE, lbl, confirming)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    if confirming {
                                        self.hardlink_tool.confirm_dedupe = None;
                                        do_dedupe = Some((
                                            PathBuf::from(&rep.path_a),
                                            PathBuf::from(&rep.path_b),
                                        ));
                                    } else {
                                        self.hardlink_tool.confirm_dedupe = Some((
                                            rep.path_a.clone(),
                                            rep.path_b.clone(),
                                            std::time::Instant::now(),
                                        ));
                                    }
                                }
                            }
                        }
                        PairCompareVerdict::DifferentContent { digests_a, digests_b } => {
                            ui.horizontal_wrapped(|ui| {
                                theme::chip(ui, i18n::t("不是相同文件"), ok_col);
                                theme::chip(
                                    ui,
                                    &crate::tf!("同大小 {}", fmt_bytes(rep.size_a)),
                                    th.text_weak,
                                );
                            });
                            ui.add(
                                egui::Label::new(i18n::t(
                                    "两者不是硬链接，虽文件大小相同，但 MD5 / SHA-256 不一致，内容不同。",
                                ))
                                .wrap(),
                            );
                            draw_digest_copy_row(ui, ctx, Some("A:"), digests_a, &mut |msg| {
                                self.set_msg(msg, false);
                            });
                            draw_digest_copy_row(ui, ctx, Some("B:"), digests_b, &mut |msg| {
                                self.set_msg(msg, false);
                            });
                        }
                    }
                });
            }
        });

        ui.add_space(10.0);

        // 卡片 2：目录重复文件扫描（自动剔除已硬链接副本 + MD5/SHA-256 核验）
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::icon_rich_job(
                icons::MAGNIFYING_GLASS,
                14.0,
                i18n::t("目录重复文件扫描"),
                13.5,
                th.text,
            ));
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "自动区分「已是硬链接」与「真重复副本」（按大小 -> 头中尾采样 -> MD5 / SHA-256）",
                    ))
                    .weak()
                    .size(11.5),
                )
                .wrap(),
            );
            ui.add_space(6.0);

            let dir_w = (ui.available_width() - 256.0).clamp(160.0, 620.0);
            ui.horizontal_wrapped(|ui| {
                let dedupe_busy_scan = self
                    .hardlink_tool
                    .dup_dedupe_busy
                    .load(std::sync::atomic::Ordering::SeqCst);
                let te_scan = ui.add_enabled(
                    !scan_busy && !dedupe_busy_scan,
                    egui::TextEdit::singleline(&mut self.hardlink_tool.dup_scan_dir)
                        .desired_width(dir_w)
                        .hint_text(i18n::t("要查重扫描的文件夹路径（也可直接拖拽文件夹到窗口）")),
                );
                let d_trim = self.hardlink_tool.dup_scan_dir.trim().to_string();
                if te_scan.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !scan_busy
                    && !dedupe_busy_scan
                    && !d_trim.is_empty()
                {
                    start_scan = Some((vec![PathBuf::from(&d_trim)], d_trim.clone()));
                }
                if ui
                    .add_enabled_ui(!picking && !scan_busy && !dedupe_busy_scan, |ui| {
                        theme::small_icon_button(ui, icons::FOLDER_OPEN, i18n::t("选目录…"), false)
                    })
                    .inner
                    .clicked()
                {
                    self.spawn_picker(ctx, || BgUiResult::PickedDupScanDir(pick_directory()));
                }
                if ui
                    .add_enabled_ui(!scan_busy && !dedupe_busy_scan && !d_trim.is_empty(), |ui| {
                        theme::small_icon_button(
                            ui,
                            icons::MAGNIFYING_GLASS,
                            i18n::t("扫描重复文件"),
                            true,
                        )
                    })
                    .inner
                    .clicked()
                {
                    start_scan = Some((vec![PathBuf::from(&d_trim)], d_trim));
                }
            });

            ui.add_space(4.0);
            let mut scan_bar_frac: Option<f32> = None;
            ui.horizontal_wrapped(|ui| {
                if !self.config.model_dirs.is_empty()
                    && ui
                        .add_enabled_ui(!scan_busy, |ui| {
                            theme::small_soft_accent_button(
                                ui,
                                icons::BOOKS,
                                i18n::t("扫描已配置模型目录"),
                            )
                        })
                        .inner
                        .clicked()
                {
                    let dirs: Vec<PathBuf> = self
                        .config
                        .model_dirs
                        .iter()
                        .map(PathBuf::from)
                        .filter(|p| p.is_dir())
                        .collect();
                    if dirs.is_empty() {
                        self.set_msg(i18n::t("已登记的模型目录均不可访问，请检查路径或外接盘"), true);
                    } else {
                        start_scan = Some((dirs, i18n::t("全部已配置模型目录").to_string()));
                    }
                }
                ui.label(egui::RichText::new(i18n::t("最小体积过滤：")).weak().size(11.5));
                for (lbl, sz) in [
                    (i18n::t("全部 (≥1 B)"), 1u64),
                    ("≥ 1 MB", 1024 * 1024),
                    ("≥ 100 MB", 100 * 1024 * 1024),
                ] {
                    if ui
                        .add_enabled(!scan_busy, |ui: &mut egui::Ui| {
                            theme::pill(ui, lbl, self.hardlink_tool.dup_min_bytes == sz)
                        })
                        .clicked()
                    {
                        self.hardlink_tool.dup_min_bytes = sz;
                    }
                }
                let cached_n = dup_digest_cache_len();
                if cached_n > 0 {
                    theme::chip(
                        ui,
                        &crate::tf!("已缓存 {} 条指纹", cached_n),
                        info_col,
                    );
                    if ui
                        .add_enabled_ui(!scan_busy && !pair_busy && !dedupe_busy, |ui| {
                            theme::small_icon_button(ui, icons::TRASH, i18n::t("清空缓存"), false)
                        })
                        .inner
                        .clicked()
                    {
                        clear_dup_digest_cache();
                        self.set_msg(i18n::t("已清空扫描文件指纹缓存"), false);
                    }
                }
                if scan_busy {
                    ui.spinner();
                    let prog = self
                        .hardlink_tool
                        .dup_scan_progress
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let ptxt = if prog.bytes_total > 0 {
                        let pct = (prog.bytes_done as f64 * 100.0 / prog.bytes_total as f64).min(100.0);
                        scan_bar_frac = Some((pct / 100.0) as f32);
                        crate::tf!(
                            "{} {}/{} ({}% · {})",
                            prog.phase,
                            prog.files_done,
                            prog.files_total,
                            format!("{:.0}", pct),
                            prog.current_file
                        )
                    } else if prog.files_done > 0 {
                        crate::tf!("{} {}", prog.phase, prog.files_done)
                    } else {
                        prog.phase
                    };
                    ui.label(egui::RichText::new(ptxt).weak().size(11.5));
                    if theme::small_icon_button(ui, icons::X, i18n::t("取消"), false).clicked() {
                        self.hardlink_tool.dup_scan_cancel.store(true, Ordering::SeqCst);
                    }
                }
            });
            if let Some(frac) = scan_bar_frac {
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .desired_height(6.0)
                        .animate(true),
                );
            }

            if let Some(ref err) = self.hardlink_tool.dup_scan_error {
                ui.add_space(4.0);
                ui.colored_label(err_col, err);
            }

            if let Some(rep) = self.hardlink_tool.dup_scan_report.clone() {
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(crate::tf!("扫描目标：{}", rep.target_label))
                                .strong()
                                .size(12.5),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&rep.target_label);
                    theme::chip(
                        ui,
                        &crate::tf!("扫描文件 {}", rep.scanned_files),
                        th.text_weak,
                    );
                    theme::chip(
                        ui,
                        &crate::tf!("独立重复组 {}", rep.dup_groups.len()),
                        if rep.dup_groups.is_empty() { ok_col } else { warn_col },
                    );
                    let wasted = rep.total_wasted_bytes();
                    if wasted > 0 {
                        theme::chip(ui, &crate::tf!("可释放 {}", fmt_bytes(wasted)), err_col);
                    }
                    theme::chip(
                        ui,
                        &crate::tf!("已硬链接组 {}", rep.hardlink_only_groups.len()),
                        info_col,
                    );
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if !rep.targets.is_empty()
                        && ui
                            .add_enabled_ui(!scan_busy, |ui| {
                                theme::small_icon_button(
                                    ui,
                                    icons::ARROWS_CLOCKWISE,
                                    i18n::t("刷新"),
                                    false,
                                )
                            })
                            .inner
                            .clicked()
                    {
                        start_scan = Some((rep.targets.clone(), rep.target_label.clone()));
                    }
                    ui.checkbox(
                        &mut self.hardlink_tool.dup_show_hardlink_only,
                        i18n::t("显示已硬链接组"),
                    );
                    let filter_w = (ui.available_width() - 40.0).clamp(130.0, 240.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.hardlink_tool.dup_filter)
                            .desired_width(filter_w)
                            .hint_text(i18n::t("按文件名或路径筛选…")),
                    );
                    if !self.hardlink_tool.dup_filter.is_empty()
                        && theme::small_icon_button(ui, icons::X, i18n::t("清空"), false).clicked()
                    {
                        self.hardlink_tool.dup_filter.clear();
                    }
                });

                if dedupe_busy {
                    ui.add_space(6.0);
                    let dp = self
                        .hardlink_tool
                        .dup_dedupe_progress
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let frac = if dp.bytes_total > 0 {
                        (dp.bytes_done as f64 / dp.bytes_total as f64).clamp(0.0, 1.0) as f32
                    } else {
                        0.0
                    };
                    let dtxt = if dp.bytes_total > 0 {
                        crate::tf!(
                            "{}（{} / {} · {}% · {}）",
                            dp.phase,
                            fmt_bytes(dp.bytes_done),
                            fmt_bytes(dp.bytes_total),
                            format!("{:.0}", frac * 100.0),
                            dp.current_file
                        )
                    } else {
                        crate::tf!("{}（{}）", dp.phase, dp.current_file)
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label(egui::RichText::new(dtxt).color(info_col).size(11.5));
                        if theme::small_icon_button(ui, icons::X, i18n::t("取消"), false).clicked() {
                            self.hardlink_tool.dup_dedupe_cancel.store(true, Ordering::SeqCst);
                        }
                    });
                    if dp.bytes_total > 0 {
                        ui.add(egui::ProgressBar::new(frac).desired_height(5.0).animate(true));
                    }
                }
                let qf = self.hardlink_tool.dup_filter.trim().to_ascii_lowercase();
                let group_matches = |g: &DupFileGroup| -> bool {
                    qf.is_empty()
                        || g.copies
                            .iter()
                            .flat_map(|c| c.paths.iter())
                            .any(|p| p.to_ascii_lowercase().contains(&qf))
                };

                let shown_dups: Vec<&DupFileGroup> =
                    rep.dup_groups.iter().filter(|g| group_matches(g)).collect();
                if shown_dups.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(if rep.dup_groups.is_empty() {
                            i18n::t("太好了，未发现浪费空间的独立重复文件 ✓")
                        } else {
                            i18n::t("没有匹配当前筛选条件的重复文件组")
                        })
                        .weak(),
                    );
                } else {
                    for (idx, g) in shown_dups.iter().enumerate() {
                        ui.add_space(6.0);
                        theme::card(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let sample_name = g
                                .copies
                                .first()
                                .and_then(|c| c.paths.first())
                                .and_then(|p| Path::new(p).file_name())
                                .and_then(|n| n.to_str())
                                .unwrap_or("file");
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("#{}  {}", idx + 1, sample_name))
                                        .strong()
                                        .size(12.5),
                                );
                                theme::chip(ui, &crate::tf!("单份 {}", fmt_bytes(g.file_size)), th.text_weak);
                                theme::chip(
                                    ui,
                                    &crate::tf!("{} 份独立副本", g.copies.len()),
                                    warn_col,
                                );
                                theme::chip(
                                    ui,
                                    &crate::tf!("可省 {}", fmt_bytes(g.wasted_bytes())),
                                    err_col,
                                );
                            });
                            if let Some(ref d) = g.digests {
                                draw_digest_copy_row(
                                    ui,
                                    ctx,
                                    None,
                                    d,
                                    &mut |msg| self.set_msg(msg, false),
                                );
                            }
                            let keep_sample = g
                                .copies
                                .first()
                                .and_then(|c| c.paths.first())
                                .cloned()
                                .unwrap_or_default();
                            for (cidx, copy) in g.copies.iter().enumerate() {
                                for p_str in &copy.paths {
                                    let row_w = ui.available_width().max(120.0);
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(row_w, 26.0),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if cidx > 0
                                                && !keep_sample.is_empty()
                                                && copy.same_volume_as_first
                                            {
                                                let confirming = self
                                                    .hardlink_tool
                                                    .confirm_dedupe
                                                    .as_ref()
                                                    .is_some_and(|(a, b, _)| a == &keep_sample && b == p_str);
                                                let lbl = if confirming {
                                                    i18n::t("确认替换为硬链接？")
                                                } else {
                                                    i18n::t("转为硬链接")
                                                };
                                                if ui
                                                    .add_enabled_ui(!dedupe_busy && !scan_busy && !pair_busy, |ui| {
                                                        theme::small_icon_button(
                                                            ui,
                                                            icons::LINK_SIMPLE,
                                                            lbl,
                                                            confirming,
                                                        )
                                                    })
                                                    .inner
                                                    .on_hover_text(i18n::t(
                                                        "将此副本转为指向保留样本的 0 额外空间硬链接",
                                                    ))
                                                    .clicked()
                                                {
                                                    if confirming {
                                                        self.hardlink_tool.confirm_dedupe = None;
                                                        do_dedupe = Some((
                                                            PathBuf::from(&keep_sample),
                                                            PathBuf::from(p_str),
                                                        ));
                                                    } else {
                                                        self.hardlink_tool.confirm_dedupe = Some((
                                                            keep_sample.clone(),
                                                            p_str.clone(),
                                                            std::time::Instant::now(),
                                                        ));
                                                    }
                                                }
                                            }
                                            if theme::small_icon_button(
                                                ui,
                                                icons::COPY,
                                                i18n::t("复制"),
                                                false,
                                            )
                                            .clicked()
                                            {
                                                ctx.copy_text(p_str.clone());
                                                self.set_msg(i18n::t("已复制路径"), false);
                                            }
                                            if theme::small_icon_button(
                                                ui,
                                                icons::ARROW_SQUARE_OUT,
                                                i18n::t("定位"),
                                                false,
                                            )
                                            .clicked()
                                            {
                                                match script::reveal_file(Path::new(p_str)) {
                                                    Ok(msg) => self.set_msg(msg, false),
                                                    Err(e) => self.set_msg(e, true),
                                                }
                                            }
                                            let left_w = ui.available_width().max(40.0);
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(left_w, 26.0),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    if cidx == 0 {
                                                        theme::chip(ui, i18n::t("保留样本"), ok_col);
                                                    } else {
                                                        theme::chip(
                                                            ui,
                                                            &crate::tf!("副本 {}", cidx + 1),
                                                            warn_col,
                                                        );
                                                    }
                                                    if copy.nlinks >= 2 {
                                                        theme::chip(
                                                            ui,
                                                            &crate::tf!("含 {} 个硬链接", copy.nlinks),
                                                            info_col,
                                                        );
                                                    }
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(p_str)
                                                                .monospace()
                                                                .size(11.5),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(p_str);
                                                },
                                            );
                                        },
                                    );
                                }
                            }
                        });
                    }
                }

                if self.hardlink_tool.dup_show_hardlink_only && !rep.hardlink_only_groups.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(i18n::t("以下文件已经通过硬链接共享，无额外磁盘浪费："))
                            .weak()
                            .size(12.0),
                    );
                    for (idx, g) in rep
                        .hardlink_only_groups
                        .iter()
                        .filter(|g| group_matches(g))
                        .enumerate()
                    {
                        ui.add_space(4.0);
                        theme::card(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                theme::chip(ui, i18n::t("已是硬链接 ✓"), ok_col);
                                theme::chip(ui, &crate::tf!("单份 {}", fmt_bytes(g.file_size)), th.text_weak);
                                let links = g.copies.first().map(|c| c.paths.len()).unwrap_or(0);
                                theme::chip(ui, &crate::tf!("{} 条路径", links), info_col);
                                let _ = idx;
                            });
                            if let Some(copy) = g.copies.first() {
                                for p_str in &copy.paths {
                                    let row_w = ui.available_width().max(120.0);
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(row_w, 24.0),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if theme::small_icon_button(
                                                ui,
                                                icons::COPY,
                                                i18n::t("复制"),
                                                false,
                                            )
                                            .clicked()
                                            {
                                                ctx.copy_text(p_str.clone());
                                                self.set_msg(i18n::t("已复制路径"), false);
                                            }
                                            if theme::small_icon_button(
                                                ui,
                                                icons::ARROW_SQUARE_OUT,
                                                i18n::t("定位"),
                                                false,
                                            )
                                            .clicked()
                                            {
                                                match script::reveal_file(Path::new(p_str)) {
                                                    Ok(msg) => self.set_msg(msg, false),
                                                    Err(e) => self.set_msg(e, true),
                                                }
                                            }
                                            let left_w = ui.available_width().max(40.0);
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(left_w, 24.0),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(p_str)
                                                                .monospace()
                                                                .size(11.0),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(p_str);
                                                },
                                            );
                                        },
                                    );
                                }
                            }
                        });
                    }
                }
            }
        });

        if let Some((a, b)) = start_pair {
            self.spawn_dup_pair_compare(ctx, a, b);
        }
        if let Some((targets, label)) = start_scan {
            self.spawn_dup_dir_scan(ctx, targets, label);
        }
        if let Some((keep_src, replace_dst)) = do_dedupe {
            self.spawn_dup_dedupe_hardlink(ctx, keep_src, replace_dst);
        }
    }

    /// 子页 3：指纹反查（输入 MD5 / SHA-256，在查重扫描缓存中反查对应文件）。
    fn draw_reverse_lookup_subtab(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        th: theme::Theme,
    ) {
        use egui_phosphor::regular as icons;
        let dark = ui.visuals().dark_mode;
        let ok_col = theme::readable_accent(theme::OK, dark);
        let warn_col = theme::readable_accent(theme::WARN, dark);
        let err_col = theme::readable_accent(theme::ERR, dark);
        let info_col = theme::readable_accent(egui::Color32::from_rgb(90, 180, 240), dark);

        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::icon_rich_job(
                icons::MAGNIFYING_GLASS,
                14.0,
                i18n::t("指纹反查（MD5 / SHA-256 → 文件）"),
                13.5,
                th.text,
            ));
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(
                        "在目录查重与双文件比对时缓存的文件指纹中，反查此哈希对应的文件；未扫描过的文件不在缓存里",
                    ))
                    .weak()
                    .size(11.5),
                )
                .wrap(),
            );
            ui.add_space(6.0);

            let input_w = (ui.available_width() - 190.0).clamp(160.0, 620.0);
            let mut enter_hit = false;
            let mut start_lookup = false;
            ui.horizontal_wrapped(|ui| {
                let te = ui.add(
                    egui::TextEdit::singleline(&mut self.hardlink_tool.rev_query)
                        .desired_width(input_w)
                        .hint_text(i18n::t(
                            "粘贴 32 位 MD5 或 64 位 SHA-256（大小写、md5:/sha256: 前缀均可）",
                        )),
                );
                if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    enter_hit = true;
                }
                if ui
                    .add_enabled_ui(!self.hardlink_tool.rev_query.trim().is_empty(), |ui| {
                        theme::small_icon_button(ui, icons::MAGNIFYING_GLASS, i18n::t("反查"), true)
                    })
                    .inner
                    .clicked()
                {
                    start_lookup = true;
                }
                if (!self.hardlink_tool.rev_query.is_empty()
                    || self.hardlink_tool.rev_report.is_some()
                    || self.hardlink_tool.rev_error.is_some())
                    && theme::small_icon_button(ui, icons::X, i18n::t("清空"), false).clicked()
                {
                    self.hardlink_tool.rev_query.clear();
                    self.hardlink_tool.rev_report = None;
                    self.hardlink_tool.rev_error = None;
                }
            });
            if enter_hit && !self.hardlink_tool.rev_query.trim().is_empty() {
                start_lookup = true;
            }

            ui.add_space(4.0);
            let cached_n = dup_digest_cache_len();
            ui.horizontal_wrapped(|ui| {
                theme::chip(
                    ui,
                    &crate::tf!("已缓存 {} 条指纹", cached_n),
                    if cached_n > 0 { info_col } else { th.text_weak },
                );
                ui.label(
                    egui::RichText::new(i18n::t("缓存来自「重复文件查询」中的双文件比对与目录扫描"))
                        .weak()
                        .size(11.5),
                );
            });

            if start_lookup {
                let q = self.hardlink_tool.rev_query.trim().to_string();
                match reverse_lookup_digest(&q) {
                    Ok(rep) => {
                        let (algo, n) = (rep.algo, rep.matches.len());
                        self.hardlink_tool.rev_error = None;
                        self.hardlink_tool.rev_report = Some(rep);
                        self.set_msg(
                            crate::tf!("指纹反查完成（{}）：命中 {} 个文件", algo, n),
                            false,
                        );
                    }
                    Err(e) => {
                        self.hardlink_tool.rev_report = None;
                        self.hardlink_tool.rev_error = Some(e.clone());
                        self.set_msg(e, true);
                    }
                }
            }

            if let Some(ref err) = self.hardlink_tool.rev_error {
                ui.add_space(4.0);
                ui.colored_label(err_col, err);
            }

            if let Some(rep) = self.hardlink_tool.rev_report.clone() {
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    theme::chip(ui, &crate::tf!("算法 {}", rep.algo), info_col);
                    theme::chip(
                        ui,
                        &crate::tf!("命中 {} 个文件", rep.matches.len()),
                        if rep.matches.is_empty() { warn_col } else { ok_col },
                    );
                    ui.add(
                        egui::Label::new(egui::RichText::new(&rep.query).monospace().size(11.0).weak())
                            .truncate(),
                    )
                    .on_hover_text(&rep.query);
                });
                if rep.matches.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(i18n::t(
                            "指纹缓存中没有匹配的文件（缓存仅覆盖查重扫描/比对过的文件）",
                        ))
                        .weak(),
                    );
                } else {
                    let mut remove_missing_path: Option<String> = None;
                    for m in &rep.matches {
                        ui.add_space(6.0);
                        theme::card(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                match m.state {
                                    ReverseMatchState::Fresh => {
                                        theme::chip(ui, i18n::t("文件未变动 ✓"), ok_col);
                                    }
                                    ReverseMatchState::Changed => {
                                        theme::chip(ui, i18n::t("文件已变动（指纹可能过期）"), warn_col);
                                    }
                                    ReverseMatchState::Missing => {
                                        theme::chip(
                                            ui,
                                            i18n::t("文件已不存在（可能已被移动或删除）"),
                                            err_col,
                                        );
                                        if theme::small_icon_button(
                                            ui,
                                            icons::TRASH,
                                            i18n::t("清理失效缓存"),
                                            false,
                                        )
                                        .clicked()
                                        {
                                            remove_missing_path = Some(m.path.clone());
                                        }
                                    }
                                }
                                theme::chip(ui, &crate::tf!("大小 {}", fmt_bytes(m.size)), th.text_weak);
                            });
                            draw_digest_copy_row(
                                ui,
                                ctx,
                                None,
                                &FileDigests {
                                    md5: m.md5.clone(),
                                    sha256: m.sha256.clone(),
                                },
                                &mut |msg| self.set_msg(msg, false),
                            );
                            let row_w = ui.available_width().max(120.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(row_w, 26.0),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::small_icon_button(ui, icons::COPY, i18n::t("复制"), false).clicked() {
                                        ctx.copy_text(m.path.clone());
                                        self.set_msg(i18n::t("已复制路径"), false);
                                    }
                                    if theme::small_icon_button(
                                        ui,
                                        icons::ARROW_SQUARE_OUT,
                                        i18n::t("定位"),
                                        false,
                                    )
                                    .clicked()
                                    {
                                        match script::reveal_file(Path::new(&m.path)) {
                                            Ok(msg) => self.set_msg(msg, false),
                                            Err(e) => self.set_msg(e, true),
                                        }
                                    }
                                    let left_w = ui.available_width().max(40.0);
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(left_w, 26.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&m.path).monospace().size(11.5),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&m.path);
                                        },
                                    );
                                },
                            );
                        });
                    }
                    if let Some(rm_p) = remove_missing_path {
                        invalidate_dup_digest_cache_path(&rm_p);
                        if let Some(ref mut live_rep) = self.hardlink_tool.rev_report {
                            live_rep.matches.retain(|m| m.path != rm_p);
                        }
                        self.set_msg(i18n::t("已清理失效指纹缓存"), false);
                    }
                }
            }
        });
    }
}

fn draw_digest_copy_row(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    prefix: Option<&str>,
    digests: &FileDigests,
    notify: &mut dyn FnMut(String),
) {
    use egui_phosphor::regular as icons;
    ui.horizontal_wrapped(|ui| {
        if let Some(pre) = prefix {
            ui.label(egui::RichText::new(pre).strong().size(11.0));
        }
        ui.label(egui::RichText::new("MD5:").weak().size(11.0));
        ui.label(egui::RichText::new(&digests.md5).monospace().size(11.0));
        if theme::small_icon_button(ui, icons::COPY, i18n::t("复制 MD5"), false).clicked() {
            ctx.copy_text(digests.md5.clone());
            notify(i18n::t("已复制 MD5").to_string());
        }
        ui.label(egui::RichText::new("SHA-256:").weak().size(11.0));
        let short_sha = if digests.sha256.chars().count() > 24 && digests.sha256.is_ascii() {
            format!("{}…{}", &digests.sha256[..12], &digests.sha256[digests.sha256.len() - 8..])
        } else {
            digests.sha256.clone()
        };
        ui.label(egui::RichText::new(short_sha).monospace().size(11.0))
            .on_hover_text(&digests.sha256);
        if theme::small_icon_button(ui, icons::COPY, i18n::t("复制 SHA-256"), false).clicked() {
            ctx.copy_text(digests.sha256.clone());
            notify(i18n::t("已复制 SHA-256").to_string());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai_launcher_tools_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_hardlink_create_query_and_safe_delete() {
        let root = tool_test_dir("hardlink_crud");
        let dir_a = root.join("Model-A");
        let dir_b = root.join("Model-B");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        let src_file = dir_a.join("Qwen4-PLE-Q8_0.gguf");
        std::fs::write(&src_file, b"HARDLINK_TEST_PAYLOAD_64").unwrap();
        let solo_file = dir_a.join("solo.gguf");
        std::fs::write(&solo_file, b"SOLO").unwrap();

        // 1) 未创建硬链接前单文件查询应返回 nlinks == 1
        let q1 = query_hardlinks_for_paths(
            std::slice::from_ref(&src_file),
            src_file.display().to_string(),
        )
        .unwrap();
        assert!(q1.is_single_file);
        assert_eq!(q1.groups.len(), 1);
        assert_eq!(q1.groups[0].nlinks, 1);

        // 2) 安全删除应拒绝删掉最后 1 份真实文件
        let refuse = delete_hardlink_safe(&solo_file).unwrap_err();
        assert!(refuse.contains("1"), "{refuse}");
        assert!(solo_file.is_file());

        // 3) 非法文件名和已存在目标均应拒绝
        assert!(create_hardlink_checked(&src_file, &dir_b, "../escape.gguf").is_err());
        assert!(create_hardlink_checked(&src_file, &dir_b, "").is_err());

        // 4) 跨子目录创建硬链接并支持自定义文件名
        let dst_file = create_hardlink_checked(&src_file, &dir_b, "Qwen4-00002-of-00002.gguf").unwrap();
        assert!(dst_file.is_file());
        assert_eq!(std::fs::read(&dst_file).unwrap(), b"HARDLINK_TEST_PAYLOAD_64");
        // 已存在目标不再覆写
        assert!(create_hardlink_checked(&src_file, &dir_b, "Qwen4-00002-of-00002.gguf").is_err());

        // 5) 单文件查询能通过同一文件索引发现另一个子目录下的硬链接
        let q2 = query_hardlinks_for_paths(
            std::slice::from_ref(&src_file),
            src_file.display().to_string(),
        )
        .unwrap();
        assert_eq!(q2.groups[0].nlinks, 2);
        assert_eq!(q2.groups[0].paths.len(), 2);

        // 6) 目录查询仅列出 nlinks >= 2 的组（solo_file 被过滤），并正确计算节省空间
        let q_dir = query_hardlinks_for_paths(
            std::slice::from_ref(&root),
            root.display().to_string(),
        )
        .unwrap();
        assert!(!q_dir.is_single_file);
        assert_eq!(q_dir.groups.len(), 1);
        assert_eq!(q_dir.groups[0].nlinks, 2);
        assert_eq!(q_dir.total_saved_bytes(), 24);

        // 7) 删除其中一个硬链接成功并保留另一份真实文件内容，随后再删最后 1 份应继续被拒绝
        let rem = delete_hardlink_safe(&dst_file).unwrap();
        assert_eq!(rem, 1);
        assert!(!dst_file.exists());
        assert_eq!(std::fs::read(&src_file).unwrap(), b"HARDLINK_TEST_PAYLOAD_64");
        let rem = delete_hardlink_safe(&src_file);
        assert!(rem.is_err());
        assert!(src_file.is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_duplicate_checker_hardlink_md5_sha256_and_dedupe() {
        let root = tool_test_dir("dup_checker");
        let dir_a = root.join("FolderA");
        let dir_b = root.join("FolderB");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        let file_a = dir_a.join("weights.gguf");
        let file_b_dup = dir_b.join("weights-copy.gguf");
        let file_c_diff_same_sz = dir_b.join("weights-other.gguf");
        let file_d_diff_sz = dir_b.join("weights-small.gguf");
        let file_e_hl = dir_b.join("weights-hl.gguf");

        let payload_a = vec![0x41u8; 4096];
        let payload_c = vec![0x42u8; 4096];
        std::fs::write(&file_a, &payload_a).unwrap();
        std::fs::write(&file_b_dup, &payload_a).unwrap();
        std::fs::write(&file_c_diff_same_sz, &payload_c).unwrap();
        std::fs::write(&file_d_diff_sz, b"tiny").unwrap();
        std::fs::hard_link(&file_a, &file_e_hl).unwrap();

        let cancel = AtomicBool::new(false);
        let prog = Arc::new(Mutex::new(DupCheckProgress::default()));

        // 1) 同路径直接识别为 SamePath
        let r_same = compare_two_files(&file_a, &file_a, &cancel, &prog).unwrap();
        assert_eq!(r_same.verdict, PairCompareVerdict::SamePath);

        // 2) 硬链接直接返回 Hardlink（无需浪费 IO 哈希）
        let r_hl = compare_two_files(&file_a, &file_e_hl, &cancel, &prog).unwrap();
        assert_eq!(r_hl.verdict, PairCompareVerdict::Hardlink { nlinks: 2 });

        // 3) 不同大小直接判 DifferentSize
        let r_sz = compare_two_files(&file_a, &file_d_diff_sz, &cancel, &prog).unwrap();
        assert_eq!(r_sz.verdict, PairCompareVerdict::DifferentSize);

        // 4) 同大小但内容不同：MD5 & SHA-256 不同
        let r_diff = compare_two_files(&file_a, &file_c_diff_same_sz, &cancel, &prog).unwrap();
        assert!(matches!(r_diff.verdict, PairCompareVerdict::DifferentContent { .. }));

        // 5) 独立重复副本：MD5 & SHA-256 一致
        let r_dup = compare_two_files(&file_a, &file_b_dup, &cancel, &prog).unwrap();
        match &r_dup.verdict {
            PairCompareVerdict::SameContent { digests, same_volume } => {
                assert!(*same_volume);
                assert_eq!(digests.md5.len(), 32);
                assert_eq!(digests.sha256.len(), 64);
            }
            other => panic!("expected SameContent, got {other:?}"),
        }

        // 6) 目录查重能将 file_a+file_e_hl 合并为 1 份物理副本，与 file_b_dup 组成 1 组可释放重复（1*4096），并排除 file_c_diff_same_sz
        let scan = scan_duplicate_files(
            std::slice::from_ref(&root),
            root.display().to_string(),
            1,
            &cancel,
            &prog,
        )
        .unwrap();
        assert_eq!(scan.dup_groups.len(), 1);
        assert_eq!(scan.dup_groups[0].copies.len(), 2);
        assert!(scan.dup_groups[0].copies.iter().all(|c| c.same_volume_as_first));
        assert_eq!(scan.total_wasted_bytes(), 4096);

        // 7) 内容不同的文件绝不允许被 replace_duplicate_with_hardlink 覆盖
        assert!(replace_duplicate_with_hardlink(&file_a, &file_c_diff_same_sz).is_err());
        assert_eq!(std::fs::read(&file_c_diff_same_sz).unwrap(), payload_c);

        // 8) 将独立重复副本 file_b_dup 安全转为硬链接后，compare_two_files 立即判定为 Hardlink（nlinks=3）
        replace_duplicate_with_hardlink(&file_a, &file_b_dup).unwrap();
        let after = compare_two_files(&file_a, &file_b_dup, &cancel, &prog).unwrap();
        assert_eq!(after.verdict, PairCompareVerdict::Hardlink { nlinks: 3 });

        let scan_after = scan_duplicate_files(
            std::slice::from_ref(&root),
            root.display().to_string(),
            1,
            &cancel,
            &prog,
        )
        .unwrap();
        assert!(scan_after.dup_groups.is_empty());
        assert_eq!(scan_after.hardlink_only_groups.len(), 1);
        assert_eq!(scan_after.hardlink_only_groups[0].copies[0].paths.len(), 3);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_next_hardlink_refresh_target_switches_to_surviving_sibling() {
        let single_rep = HardlinkScanReport {
            target_label: r"D:\Models\A\weights.gguf".to_string(),
            targets: vec![PathBuf::from(r"D:\Models\A\weights.gguf")],
            scanned_files: 1,
            is_single_file: true,
            groups: vec![HardlinkGroup {
                file_size: 1024,
                nlinks: 2,
                paths: vec![
                    r"D:\Models\A\weights.gguf".to_string(),
                    r"D:\Models\B\weights.gguf".to_string(),
                ],
            }],
        };

        // 删除单文件查询目标本身时，应自动切到仍存在的兄弟链接路径并通知更新输入框
        let del_same = if cfg!(windows) {
            r"d:\models\a\weights.gguf"
        } else {
            r"D:\Models\A\weights.gguf"
        };
        let next = next_hardlink_refresh_target(&single_rep, del_same)
            .expect("should fall back to surviving sibling");
        assert_eq!(next.0, vec![PathBuf::from(r"D:\Models\B\weights.gguf")]);
        assert_eq!(next.1, r"D:\Models\B\weights.gguf");
        assert!(next.2);

        // 删除的是兄弟路径时，原单文件查询目标仍在，无需改写 query_path
        let keep = next_hardlink_refresh_target(&single_rep, r"D:\Models\B\weights.gguf")
            .expect("should keep original single target");
        assert_eq!(keep.0, vec![PathBuf::from(r"D:\Models\A\weights.gguf")]);
        assert!(!keep.2);

        // 目录扫描保留原目录作为刷新目标
        let dir_rep = HardlinkScanReport {
            target_label: r"D:\Models".to_string(),
            targets: vec![PathBuf::from(r"D:\Models")],
            scanned_files: 10,
            is_single_file: false,
            groups: single_rep.groups.clone(),
        };
        let dir_next = next_hardlink_refresh_target(&dir_rep, r"D:\Models\A\weights.gguf")
            .expect("should keep directory target");
        assert_eq!(dir_next.0, vec![PathBuf::from(r"D:\Models")]);
        assert!(!dir_next.2);
    }

    #[test]
    fn test_is_valid_hardlink_identity_checks_idx_and_nlinks() {
        assert!(!is_valid_file_identity(1, 0));
        assert!(is_valid_file_identity(1, 42));
        assert!(!is_valid_hardlink_identity(1, 0, 2));
        assert!(!is_valid_hardlink_identity(1, 0, 1));
        assert!(!is_valid_hardlink_identity(1, 42, 0));
        assert!(!is_valid_hardlink_identity(1, 42, 1));
        assert!(is_valid_hardlink_identity(1, 42, 2));
        assert!(is_valid_hardlink_identity(0, 42, 3));
    }

    #[test]
    fn test_dup_report_apply_hardlink_conversion_keeps_group_when_keep_outside() {
        let mut rep = DupScanReport {
            target_label: "test".to_string(),
            targets: vec![PathBuf::from("/tmp")],
            scanned_files: 2,
            min_bytes: 0,
            dup_groups: vec![DupFileGroup {
                file_size: 4096,
                digests: Some(FileDigests {
                    md5: "m1".to_string(),
                    sha256: "s1".to_string(),
                }),
                copies: vec![
                    DupPhysicalCopy {
                        vol_idx: (1, 10),
                        nlinks: 1,
                        same_volume_as_first: true,
                        paths: vec!["/scan/a.bin".to_string()],
                    },
                    DupPhysicalCopy {
                        vol_idx: (1, 20),
                        nlinks: 1,
                        same_volume_as_first: true,
                        paths: vec!["/scan/b.bin".to_string()],
                    },
                ],
            }],
            hardlink_only_groups: Vec::new(),
        };

        assert!(!rep.apply_hardlink_conversion("/outside/keep.bin", "/scan/b.bin"));
        assert_eq!(rep.dup_groups.len(), 1);
        assert_eq!(rep.dup_groups[0].copies.len(), 2);
        assert!(rep.dup_groups[0]
            .copies
            .iter()
            .any(|c| c.paths == vec!["/scan/b.bin".to_string()]));
        assert!(rep.hardlink_only_groups.is_empty());
    }

    #[test]
    fn test_dup_report_apply_hardlink_conversion_removes_resolved_group_and_updates_multi() {
        let mut rep = DupScanReport {
            target_label: "test".to_string(),
            targets: vec![PathBuf::from("/tmp")],
            scanned_files: 5,
            min_bytes: 0,
            dup_groups: vec![
                DupFileGroup {
                    file_size: 1024,
                    digests: Some(FileDigests {
                        md5: "m1".to_string(),
                        sha256: "s1".to_string(),
                    }),
                    copies: vec![
                        DupPhysicalCopy {
                            vol_idx: (1, 10),
                            nlinks: 1,
                            same_volume_as_first: true,
                            paths: vec!["/a/keep.bin".to_string()],
                        },
                        DupPhysicalCopy {
                            vol_idx: (1, 20),
                            nlinks: 1,
                            same_volume_as_first: true,
                            paths: vec!["/a/dup.bin".to_string()],
                        },
                    ],
                },
                DupFileGroup {
                    file_size: 2048,
                    digests: Some(FileDigests {
                        md5: "m2".to_string(),
                        sha256: "s2".to_string(),
                    }),
                    copies: vec![
                        DupPhysicalCopy {
                            vol_idx: (1, 30),
                            nlinks: 1,
                            same_volume_as_first: true,
                            paths: vec!["/b/keep.bin".to_string()],
                        },
                        DupPhysicalCopy {
                            vol_idx: (1, 40),
                            nlinks: 1,
                            same_volume_as_first: true,
                            paths: vec!["/b/dup1.bin".to_string()],
                        },
                        DupPhysicalCopy {
                            vol_idx: (1, 50),
                            nlinks: 1,
                            same_volume_as_first: true,
                            paths: vec!["/b/dup2.bin".to_string()],
                        },
                    ],
                },
            ],
            hardlink_only_groups: Vec::new(),
        };

        // 2-copy group becomes resolved -> removed from dup_groups and moved to hardlink_only_groups
        assert!(rep.apply_hardlink_conversion("/a/keep.bin", "/a/dup.bin"));
        assert_eq!(rep.dup_groups.len(), 1);
        assert_eq!(rep.dup_groups[0].file_size, 2048);
        assert_eq!(rep.hardlink_only_groups.len(), 1);
        assert_eq!(rep.hardlink_only_groups[0].copies[0].paths.len(), 2);

        // 3-copy group loses 1 duplicate copy -> remains in dup_groups with 2 physical copies
        assert!(rep.apply_hardlink_conversion("/b/keep.bin", "/b/dup1.bin"));
        assert_eq!(rep.dup_groups.len(), 1);
        assert_eq!(rep.dup_groups[0].copies.len(), 2);
        assert_eq!(rep.dup_groups[0].copies[0].paths.len(), 2);

        // Converting the final duplicate copy removes the last group cleanly
        assert!(rep.apply_hardlink_conversion("/b/keep.bin", "/b/dup2.bin"));
        assert!(rep.dup_groups.is_empty());
        assert_eq!(rep.hardlink_only_groups.len(), 2);
    }

    #[test]
    fn test_compute_file_digests_cached_reuses_and_invalidates_on_change() {
        let dir = std::env::temp_dir().join(format!(
            "ai_launcher_dup_cache_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("sample.bin");
        std::fs::write(&f, b"hello cached digest").unwrap();

        let cancel = AtomicBool::new(false);
        let d1 = compute_file_digests_cached(&f, &cancel, |_| {}).unwrap();
        let d2 = compute_file_digests_cached(&f, &cancel, |_| {}).unwrap();
        assert_eq!(d1.md5, d2.md5);
        assert_eq!(d1.sha256, d2.sha256);

        // Overwrite with different length -> cache must miss and return new hash
        std::fs::write(&f, b"hello cached digest UPDATED").unwrap();
        let d3 = compute_file_digests_cached(&f, &cancel, |_| {}).unwrap();
        assert_ne!(d1.sha256, d3.sha256);

        invalidate_dup_digest_cache_path(&f.to_string_lossy());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_reverse_lookup_digest_md5_sha256_and_states() {
        let root = tool_test_dir("rev_lookup");
        let f = root.join("cached-model.bin");
        std::fs::write(&f, b"reverse lookup payload").unwrap();
        let cancel = AtomicBool::new(false);
        let d = compute_file_digests_cached(&f, &cancel, |_| {}).unwrap();
        let want_key = script::norm_path_cmp(&f.to_string_lossy());

        // 1) MD5 反查命中缓存，路径/摘要/大小/状态均正确
        let rep_md5 = reverse_lookup_digest(&d.md5).unwrap();
        assert_eq!(rep_md5.algo, "MD5");
        assert_eq!(rep_md5.query, d.md5);
        assert_eq!(rep_md5.matches.len(), 1);
        let m = &rep_md5.matches[0];
        assert_eq!(m.path, want_key);
        assert_eq!(m.md5, d.md5);
        assert_eq!(m.sha256, d.sha256);
        assert_eq!(m.size, b"reverse lookup payload".len() as u64);
        assert_eq!(m.state, ReverseMatchState::Fresh);

        // 2) SHA-256 大写 + 前缀同样可查
        let rep_sha = reverse_lookup_digest(&format!("SHA256:{}", d.sha256.to_uppercase())).unwrap();
        assert_eq!(rep_sha.algo, "SHA-256");
        assert_eq!(rep_sha.query, d.sha256);
        assert_eq!(rep_sha.matches.len(), 1);
        assert_eq!(rep_sha.matches[0].path, want_key);
        let rep_dash = reverse_lookup_digest(&format!("sha-256: {}", d.sha256)).unwrap();
        assert_eq!(rep_dash.matches.len(), 1);

        // 3) 合法但不在缓存中的指纹 -> 空命中
        let absent = reverse_lookup_digest(&"0".repeat(64)).unwrap();
        assert!(absent.matches.is_empty());

        // 4) 非法输入：长度不对 / 非十六进制 / 前缀与位数矛盾
        assert!(reverse_lookup_digest("").is_err());
        assert!(reverse_lookup_digest("abc123").is_err());
        assert!(reverse_lookup_digest(&"g".repeat(32)).is_err());
        assert!(reverse_lookup_digest(&format!("md5:{}", d.sha256)).is_err());
        assert!(reverse_lookup_digest(&format!("sha256:{}", d.md5)).is_err());
        // 前缀 md5: + 32 位合法，sha-256: + 32 位不合法
        assert!(reverse_lookup_digest(&format!("md5:{}", d.md5)).is_ok());
        assert!(reverse_lookup_digest(&format!("sha256:{}", d.md5)).is_err());

        // 5) 文件内容变动后 -> Changed（指纹可能过期）
        std::fs::write(&f, b"reverse lookup payload UPDATED").unwrap();
        let rep_changed = reverse_lookup_digest(&d.md5).unwrap();
        assert_eq!(rep_changed.matches.len(), 1);
        assert_eq!(rep_changed.matches[0].state, ReverseMatchState::Changed);

        // 6) 文件被删除后 -> Missing；清掉缓存项后不再命中
        std::fs::remove_file(&f).unwrap();
        let rep_missing = reverse_lookup_digest(&d.md5).unwrap();
        assert_eq!(rep_missing.matches.len(), 1);
        assert_eq!(rep_missing.matches[0].state, ReverseMatchState::Missing);
        invalidate_dup_digest_cache_path(&f.to_string_lossy());
        let rep_after = reverse_lookup_digest(&d.md5).unwrap();
        assert!(rep_after.matches.is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_is_valid_hex_digest() {
        assert!(is_valid_hex_digest("0123456789abcdefABCDEF0123456789", 32));
        assert!(is_valid_hex_digest(&"a".repeat(64), 64));
        assert!(!is_valid_hex_digest(&"a".repeat(31), 32));
        assert!(!is_valid_hex_digest(&"a".repeat(63), 64));
        assert!(!is_valid_hex_digest(&format!("{}g", "a".repeat(31)), 32));
        assert!(!is_valid_hex_digest("", 32));
    }

    #[cfg(unix)]
    #[test]
    fn test_compare_two_files_symlink_disables_same_volume_hardlink() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!(
            "ai_launcher_sym_cmp_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let f_a = root.join("real_a.bin");
        let f_real_b = root.join("real_b.bin");
        let f_sym_b = root.join("sym_b.bin");
        std::fs::write(&f_a, b"same content payload").unwrap();
        std::fs::write(&f_real_b, b"same content payload").unwrap();
        symlink(&f_real_b, &f_sym_b).unwrap();

        let cancel = AtomicBool::new(false);
        let prog = Arc::new(Mutex::new(DupCheckProgress::default()));
        let rep = compare_two_files(&f_a, &f_sym_b, &cancel, &prog).unwrap();
        match rep.verdict {
            PairCompareVerdict::SameContent { same_volume, .. } => {
                assert!(!same_volume, "symlink input must not enable same-volume hardlink conversion");
            }
            other => panic!("expected SameContent, got {:?}", other),
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
