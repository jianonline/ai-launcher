//! 跨子目录可复用伴随文件（mmproj / tokenizer / PLE / N-gram / MTP / DFlash2 / Expert）与分片自动发现引擎。

use super::{is_strata_file, is_vision_projector_file, norm_path_cmp};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_COMPANION_SCAN_DIRS: usize = 512;
const DIR_SNAPSHOT_TTL: Duration = Duration::from_secs(8);
const DIR_SNAPSHOT_CAP: usize = 2048;

type DirEntriesList = Arc<Vec<(PathBuf, bool, bool, bool)>>;
type DirSnapshotMap = HashMap<String, (Instant, DirEntriesList)>;

fn dir_snapshot_cell() -> &'static Mutex<DirSnapshotMap> {
    static CELL: OnceLock<Mutex<DirSnapshotMap>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 清空伴随文件/分片扫盘目录项短时快照（在新建/删除硬链接、保存目录配置或测试刷新目录后调用）。
pub fn invalidate_companion_dir_snapshot() {
    dir_snapshot_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// 8 秒 TTL 的共享目录条目快照：`(path, is_dir, is_file)`。
/// 多个模型同时在后台探测同一模型根目录时直接复用缓存，避免上百次重复 `read_dir`。
fn dir_entries_cached(dir: &Path) -> DirEntriesList {
    dir_entries_cached_in(dir_snapshot_cell(), dir)
}

/// 在指定快照表上执行目录条目缓存查询（生产用全局表；单测用独立表，避免并行测试互相失效）。
fn dir_entries_cached_in(map: &Mutex<DirSnapshotMap>, dir: &Path) -> DirEntriesList {
    let key = norm_path_cmp(&dir.to_string_lossy());
    let now = Instant::now();
    {
        let g = map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, list)) = g.get(&key) {
            if now.duration_since(*at) < DIR_SNAPSHOT_TTL {
                return Arc::clone(list);
            }
        }
    }
    let list = match std::fs::read_dir(dir) {
        Ok(rd) => {
            let mut items = Vec::new();
            for e in rd.flatten() {
                let p = e.path();
                let ft = e.file_type();
                let is_symlink = ft.as_ref().map(|t| t.is_symlink()).unwrap_or(false);
                let is_dir = ft.as_ref().map_or_else(
                    |_| p.is_dir(),
                    |t| if t.is_symlink() { p.is_dir() } else { t.is_dir() },
                );
                let is_file = ft.as_ref().map_or_else(
                    |_| p.is_file(),
                    |t| if t.is_symlink() { p.is_file() } else { t.is_file() },
                );
                items.push((p, is_dir, is_file, is_symlink));
            }
            Arc::new(items)
        }
        Err(_) => Arc::new(Vec::new()),
    };
    let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
    if g.len() >= DIR_SNAPSHOT_CAP {
        g.retain(|_, (at, _)| now.duration_since(*at) < DIR_SNAPSHOT_TTL);
        if g.len() >= DIR_SNAPSHOT_CAP {
            g.clear();
        }
    }
    g.insert(key, (now, Arc::clone(&list)));
    list
}

fn global_model_dirs_cell() -> &'static Mutex<Vec<String>> {
    static CELL: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(Vec::new()))
}

/// 同步已配置的模型根目录列表，供跨子目录伴随文件与分片自动发现使用。
pub fn set_global_model_dirs(dirs: Vec<String>) {
    let cleaned: Vec<String> = dirs
        .into_iter()
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty())
        .collect();
    *global_model_dirs_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = cleaned;
}

/// 读取当前记录的常用模型根目录列表。
pub fn global_model_dirs() -> Vec<String> {
    global_model_dirs_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// 解析分片 GGUF 文件名：`*-<idx>-of-<total>.gguf`，保留原文件名中的 `-of-` 大小写，
/// 返回 `(prefix, idx, total, width, of_sep, ext)`。
pub fn parse_gguf_shard_parts_with_sep(
    name: &str,
) -> Option<(String, u32, u32, usize, String, String)> {
    let low = name.to_ascii_lowercase();
    let ext_idx = low.rfind(".gguf")?;
    if ext_idx + 5 != low.len() {
        return None;
    }
    let stem = &name[..ext_idx];
    let stem_low = &low[..ext_idx];
    let of_pos = stem_low.rfind("-of-")?;
    let before_of = &stem[..of_pos];
    let of_sep = &stem[of_pos..of_pos + 4];
    let total_str = &stem[of_pos + 4..];
    if total_str.is_empty() || !total_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (prefix, idx_str) = before_of.rsplit_once('-')?;
    if idx_str.is_empty() || !idx_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let idx = idx_str.parse::<u32>().ok()?;
    let total = total_str.parse::<u32>().ok()?;
    if idx == 0 || idx > total || total <= 1 || total > 1024 {
        return None;
    }
    let width = idx_str.len().max(total_str.len());
    let ext = name[ext_idx..].to_string();
    Some((prefix.to_string(), idx, total, width, of_sep.to_string(), ext))
}

/// 解析分片 GGUF 文件名：`*-<idx>-of-<total>.gguf`，返回 `(prefix, idx, total, width, ext)`。
pub fn parse_gguf_shard_parts(name: &str) -> Option<(String, u32, u32, usize, String)> {
    parse_gguf_shard_parts_with_sep(name).map(|(p, i, t, w, _, ext)| (p, i, t, w, ext))
}

/// 按主模型分片命名规则拼出第 `idx` 分片的期望文件名。
pub fn expected_gguf_shard_filename(
    prefix: &str,
    idx: u32,
    total: u32,
    width: usize,
    of_sep: &str,
    ext: &str,
) -> String {
    format!(
        "{}-{:0width$}{}{:0width$}{}",
        prefix,
        idx,
        of_sep,
        total,
        ext,
        width = width
    )
}

/// 文件名是否属于「常驻内存的查表类伴随文件」（N-gram 预测表 / PLE 逐层嵌入表），这类文件不占显存。
pub fn is_ram_table_companion_path(path: &str) -> bool {
    let name = path
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    name.contains("ngram")
        || name.contains("n-gram")
        || name.contains("n_gram")
        || name.contains("ngrm")
        || name.contains("engram")
        || name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|t| t == "ple")
}

/// 模型同目录下及跨子目录自动探测到的伴随组件（PLE、MTP、DFlash2、N-gram、Expert 路由表、Tokenizer）。
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct ModelCompanions {
    pub ple_gguf: Option<String>,
    pub mtp: Option<String>,
    pub dflash: Option<String>,
    pub ngram: Option<String>,
    pub engram: Option<String>,
    pub expert_profile: Option<String>,
    pub tokenizer: Option<String>,
}

impl ModelCompanions {
    pub fn is_empty(&self) -> bool {
        self.ple_gguf.is_none()
            && self.mtp.is_none()
            && self.dflash.is_none()
            && self.ngram.is_none()
            && self.engram.is_none()
            && self.expert_profile.is_none()
            && self.tokenizer.is_none()
    }
}

/// 单个模型分片的解析来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShardSource {
    Local,
    Manual,
    AutoReused,
    Missing,
}

/// 单个模型分片（`1..=total`）的自动识别与手动指定解析结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedShard {
    pub index: u32,
    pub total: u32,
    pub expected_filename: String,
    pub source: ShardSource,
    pub path: Option<String>,
    pub candidates: Vec<String>,
}

/// 分片 GGUF 模型的完整分片解析摘要（本地分片 + 手动指定 + 跨目录自动复用 + 仍缺失）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedShardSummary {
    pub total: u32,
    pub present: u32,
    pub reused: u32,
    pub manual: u32,
    pub missing: Vec<u32>,
    pub broken_manual: Vec<u32>,
    pub shards: Vec<ResolvedShard>,
}

#[derive(Clone, Debug, Default)]
struct ModelIdentity {
    family: Option<String>,
    size_tag: Option<String>,
    active_tag: Option<String>,
    quant_tag: Option<String>,
    tokens: HashSet<String>,
}

fn is_quant_token(tok: &str) -> bool {
    let t = tok.trim().to_ascii_lowercase();
    if matches!(
        t.as_str(),
        "f32" | "f16" | "fp16" | "bf16" | "fp8" | "fp4" | "mxfp4" | "q8_0" | "q6_k" | "q5_0"
            | "q5_1" | "q4_0" | "q4_1" | "tq1_0" | "tq2_0"
    ) {
        return true;
    }
    if (t.starts_with("q2_")
        || t.starts_with("q3_")
        || t.starts_with("q4_")
        || t.starts_with("q5_")
        || t.starts_with("q6_")
        || t.starts_with("q8_")
        || t.starts_with("iq1_")
        || t.starts_with("iq2_")
        || t.starts_with("iq3_")
        || t.starts_with("iq4_"))
        && t.len() >= 4
    {
        return true;
    }
    false
}

fn is_noise_token(tok: &str) -> bool {
    if tok.len() < 2 {
        return true;
    }
    if tok.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if is_quant_token(tok) {
        return true;
    }
    if let Some(rest) = tok.strip_prefix("sq") {
        if rest.is_empty() || rest.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    matches!(
        tok,
        "gguf"
            | "strata"
            | "bin"
            | "mmproj"
            | "vision"
            | "proj"
            | "projector"
            | "ple"
            | "ngram"
            | "ngrm"
            | "mtp"
            | "dmtp"
            | "dmtp5"
            | "dflash"
            | "dflash2"
            | "tokenizer"
            | "tok"
            | "vocab"
            | "of"
            | "model"
            | "models"
            | "moden"
            | "instruct"
            | "chat"
            | "base"
            | "abliterated"
            | "uncensored"
            | "balanced"
            | "compact"
            | "fast"
            | "thinking"
            | "heretic"
            | "ud"
            | "xl"
            | "ggml"
            | "expert"
            | "profile"
            | "rt"
            | "prepared"
            | "companions"
            | "draft"
            | "shared"
            | "engram"
            | "dspark"
            | "dfly"
            | "dfly2"
    )
}

fn detect_family_in_text(text_low: &str) -> Option<String> {
    let mut normalized = String::with_capacity(text_low.len());
    for c in text_low.chars() {
        if c.is_ascii_alphanumeric() || c == '.' {
            normalized.push(c);
        } else {
            normalized.push(' ');
        }
    }
    const FAMILIES: &[(&str, &str)] = &[
        ("qwen3.8", "qwen3.8"),
        ("qwen38", "qwen3.8"),
        ("qwen3.6", "qwen3.6"),
        ("qwen36", "qwen3.6"),
        ("qwen3.5", "qwen3.5"),
        ("qwen2.5", "qwen2.5"),
        ("qwen4", "qwen4"),
        ("qwen3", "qwen3"),
        ("qwen2", "qwen2"),
        ("qwen", "qwen"),
        ("gemma4", "gemma4"),
        ("gemma3", "gemma3"),
        ("gemma2", "gemma2"),
        ("gemma", "gemma"),
        ("llama4", "llama4"),
        ("llama3.3", "llama3"),
        ("llama3.2", "llama3"),
        ("llama3.1", "llama3"),
        ("llama3", "llama3"),
        ("llama2", "llama2"),
        ("deepseek", "deepseek"),
        ("deepseek41", "deepseek"),
        ("dsv41", "deepseek"),
        ("glm5", "glm5"),
        ("glm4.5", "glm4"),
        ("glm4", "glm4"),
        ("minimax", "minimax"),
        ("mixtral", "mixtral"),
        ("mistral", "mistral"),
        ("nemochonk", "nemochonk"),
        ("phi4", "phi4"),
        ("phi3", "phi3"),
        ("internvl", "internvl"),
        ("kimi", "kimi"),
        ("step3", "step"),
        ("step2", "step"),
        ("hunyuan", "hunyuan"),
        ("hy4.1", "hunyuan"),
        ("hy4", "hunyuan"),
        ("muse-glimmer", "glimmer"),
        ("muse_glimmer", "glimmer"),
        ("glimmer", "glimmer"),
        ("ling3.2", "ling32"),
        ("ling32", "ling32"),
        ("inkling", "inkling"),
        ("olmo", "olmo"),
        ("smollm", "smollm"),
    ];
    let matches_with_boundary = |haystack: &str, pat: &str| -> bool {
        let Some(rest) = haystack.strip_prefix(pat) else {
            return false;
        };
        if rest.is_empty() {
            return true;
        }
        let pat_ends_digit = pat.as_bytes().last().is_some_and(|b| b.is_ascii_digit());
        if pat_ends_digit {
            let next = rest.as_bytes()[0];
            // 避免 `qwen35b` / `qwen27b` 误命中 `qwen3` / `qwen2`
            if next.is_ascii_digit() || next == b'.' {
                return false;
            }
        }
        true
    };
    let words: Vec<&str> = normalized.split_whitespace().collect();
    // 优先合并带连字符/空格的版本写法，如 `qwen-4` / `qwen-3.5` / `gemma-4` / `llama-3.3`
    for pair in words.windows(2) {
        let ver = pair[1];
        if !ver.is_empty()
            && ver.chars().all(|c| c.is_ascii_digit() || c == '.')
            && ver.chars().any(|c| c.is_ascii_digit())
        {
            let joined = format!("{}{}", pair[0], ver);
            if joined == "qwen36" {
                return Some("qwen3.6".to_string());
            }
            if joined == "qwen38" {
                return Some("qwen3.8".to_string());
            }
            for &(pat, canon) in FAMILIES {
                if pat.as_bytes().last().is_some_and(|b| b.is_ascii_digit())
                    && matches_with_boundary(&joined, pat)
                {
                    return Some(canon.to_string());
                }
            }
        }
    }
    for &word in &words {
        for &(pat, canon) in FAMILIES {
            if matches_with_boundary(word, pat) {
                return Some(canon.to_string());
            }
        }
    }
    let squashed: String = text_low
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
        .collect();
    for &(pat, canon) in FAMILIES {
        let mut search_from = 0usize;
        while let Some(rel) = squashed[search_from..].find(pat) {
            let pos = search_from + rel;
            if matches_with_boundary(&squashed[pos..], pat) {
                return Some(canon.to_string());
            }
            let step = squashed[pos..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
            search_from = pos + step;
        }
    }
    None
}

fn is_size_b_token(tok: &str, require_prefix: Option<char>) -> bool {
    let t = tok.trim();
    let body = match require_prefix {
        Some(pfx) => {
            let Some(rest) = t.strip_prefix(pfx) else {
                return false;
            };
            rest
        }
        None => t.strip_prefix('e').unwrap_or(t),
    };
    let Some(num) = body.strip_suffix('b') else {
        return false;
    };
    !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit() || c == '.')
        && num.chars().any(|c| c.is_ascii_digit())
}

fn extract_identity_fields(text_low: &str) -> ModelIdentity {
    let mut id = ModelIdentity {
        family: detect_family_in_text(text_low),
        ..Default::default()
    };
    // 量化模式允许内部 `_`（如 q4_k_m / q8_0 / iq4_nl），但参数量标签需按 `_` 切分以免 35B_A3B 粘连丢失校验
    for raw_tok in text_low.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.') {
        let tok = raw_tok.trim_matches(|c: char| c == '.' || c == '_');
        if tok.is_empty() {
            continue;
        }
        if is_quant_token(tok) {
            if id.quant_tag.is_none() {
                id.quant_tag = Some(tok.to_string());
            }
            continue;
        }
        for sub in tok.split('_') {
            if sub.is_empty() {
                continue;
            }
            if is_quant_token(sub) {
                if id.quant_tag.is_none() {
                    id.quant_tag = Some(sub.to_string());
                }
            } else if is_size_b_token(sub, Some('a')) {
                if id.active_tag.is_none() {
                    id.active_tag = Some(sub.to_string());
                }
            } else if is_size_b_token(sub, None) && id.size_tag.is_none() {
                id.size_tag = Some(sub.to_string());
            }
        }
    }
    for tok in text_low.split(|c: char| !c.is_ascii_alphanumeric()) {
        if !is_noise_token(tok) {
            id.tokens.insert(tok.to_string());
        }
    }
    id
}

fn extract_path_identity(p: &Path, include_parent: bool) -> ModelIdentity {
    let stem_low = p
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut id = extract_identity_fields(&stem_low);
    if include_parent {
        if let Some(parent_name) = p.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()) {
            let p_low = parent_name.to_ascii_lowercase();
            let pid = extract_identity_fields(&p_low);
            if id.family.is_none() {
                id.family = pid.family;
            }
            if id.size_tag.is_none() {
                id.size_tag = pid.size_tag;
            }
            if id.active_tag.is_none() {
                id.active_tag = pid.active_tag;
            }
            if id.quant_tag.is_none() {
                id.quant_tag = pid.quant_tag;
            }
            for tok in pid.tokens {
                id.tokens.insert(tok);
            }
        }
    }
    id
}

fn extract_dir_identity(dir: &Path) -> ModelIdentity {
    let dir_low = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let generic = matches!(
        dir_low.as_str(),
        "tokenizer" | "tok" | "vocab" | "ple" | "ngram" | "ngrm" | "mtp" | "dmtp" | "dmtp5"
            | "dflash" | "dflash2" | "companions" | "draft"
    ) || dir_low.starts_with("tokenizer-") || dir_low.starts_with("tokenizer_");
    let mut id = extract_identity_fields(&dir_low);
    if generic || id.tokens.is_empty() {
        if let Some(parent) = dir.parent() {
            let parent_low = parent
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let pid = extract_identity_fields(&parent_low);
            if id.family.is_none() {
                id.family = pid.family;
            }
            if id.size_tag.is_none() {
                id.size_tag = pid.size_tag;
            }
            if id.active_tag.is_none() {
                id.active_tag = pid.active_tag;
            }
            if id.quant_tag.is_none() {
                id.quant_tag = pid.quant_tag;
            }
            for tok in pid.tokens {
                id.tokens.insert(tok);
            }
        }
    }
    id
}

/// 跨目录匹配评分：
/// - 只要双方存在冲突的 `family` / `size_tag` / `active_tag`，立刻拒绝 (`None`)；
/// - 返回 `Some(score)` 表示属于同类型/同家族可复用组件。
fn cross_folder_match_score(model: &ModelIdentity, cand: &ModelIdentity) -> Option<usize> {
    if let (Some(mf), Some(cf)) = (&model.family, &cand.family) {
        if mf != cf {
            return None;
        }
    }
    if let (Some(ms), Some(cs)) = (&model.size_tag, &cand.size_tag) {
        if ms != cs {
            return None;
        }
    }
    if let (Some(ma), Some(ca)) = (&model.active_tag, &cand.active_tag) {
        if ma != ca {
            return None;
        }
    }
    let overlap = cand
        .tokens
        .iter()
        .filter(|t| model.tokens.contains(*t))
        .count();
    let same_family = model.family.is_some() && model.family == cand.family;
    let same_size = model.size_tag.is_some() && model.size_tag == cand.size_tag;
    if (same_family && same_size) || overlap >= 2 || (same_family && overlap >= 1) {
        let bonus = usize::from(same_family) * 2 + usize::from(same_size) * 2;
        Some(overlap + bonus)
    } else {
        None
    }
}

fn precision_rank(fname_low: &str) -> u8 {
    if fname_low.contains("q8") {
        0
    } else if fname_low.contains("bf16") {
        1
    } else if fname_low.contains("f16") || fname_low.contains("fp16") {
        2
    } else if fname_low.contains("q6") {
        3
    } else if fname_low.contains("q4") {
        4
    } else {
        5
    }
}

fn should_skip_subdir(name_low: &str) -> bool {
    name_low.starts_with('.')
        || matches!(
            name_low,
            "node_modules" | "target" | "__pycache__" | "$recycle.bin" | "system volume information"
        )
}

fn is_broad_auto_parent_dir(dir: &Path) -> bool {
    if dir.parent().is_none() {
        return true;
    }
    let dn = norm_path_cmp(&dir.to_string_lossy());
    let temp = std::env::temp_dir();
    if dn == norm_path_cmp(&temp.to_string_lossy()) {
        return true;
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        if !home.trim().is_empty() && dn == norm_path_cmp(&home) {
            return true;
        }
    }
    false
}

/// 分层收集伴随文件与分片搜索目录：
/// - Tier 0: 模型所在目录
/// - Tier 1: 模型目录的直接伴随/量化子目录（及 HF `parent/ngram`、`parent/ngrm`）
/// - Tier 2: 父目录下的其它兄弟模型子目录（受限于广义根目录保护，不自动扫盘根 / `%TEMP%` / `%USERPROFILE%`）
/// - Tier 3: 显式传入的 `extra_dirs` 与全局已配置 `model_dirs` 下的子目录（递归深度 <= 4，总目录数封顶 512）
fn collect_companion_search_dirs(model_path: &Path, extra_dirs: &[String]) -> Vec<(u8, PathBuf)> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<(u8, PathBuf)> = Vec::new();
    let mut push_dir = |tier: u8, d: PathBuf| -> bool {
        if out.len() >= MAX_COMPANION_SCAN_DIRS || !d.is_dir() {
            return false;
        }
        let key = norm_path_cmp(&d.to_string_lossy());
        if seen.insert(key) {
            out.push((tier, d));
            return true;
        }
        false
    };

    let Some(model_dir) = model_path.parent().filter(|d| d.is_dir()) else {
        return out;
    };
    push_dir(0, model_dir.to_path_buf());

    let mut expanded: HashSet<String> = HashSet::new();
    // Tier 1: 模型目录下 1..=2 层子目录 + HF 仓库布局的 parent/{ngram,ngrm}
    let enqueue_subtree = |root: &Path,
                           tier: u8,
                           max_depth: usize,
                           include_root: bool,
                           seen: &mut HashSet<String>,
                           expanded: &mut HashSet<String>,
                           out: &mut Vec<(u8, PathBuf)>| {
        let mut queue: std::collections::VecDeque<(PathBuf, usize)> = std::collections::VecDeque::new();
        queue.push_back((root.to_path_buf(), 0));
        while let Some((cur, depth)) = queue.pop_front() {
            if out.len() >= MAX_COMPANION_SCAN_DIRS {
                break;
            }
            let key = norm_path_cmp(&cur.to_string_lossy());
            if (depth > 0 || include_root) && cur.is_dir() && seen.insert(key.clone()) {
                out.push((tier, cur.clone()));
            }
            if depth >= max_depth || !expanded.insert(key) {
                continue;
            }
            let entries = dir_entries_cached(&cur);
            let mut subs: Vec<PathBuf> = entries
                .iter()
                .filter(|(p, is_dir, _, is_sym)| {
                    *is_dir
                        && !*is_sym
                        && p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| !should_skip_subdir(&n.to_ascii_lowercase()))
                            .unwrap_or(false)
                })
                .map(|(p, _, _, _)| p.clone())
                .collect();
            subs.sort();
            for sub in subs {
                queue.push_back((sub, depth + 1));
            }
        }
    };

    enqueue_subtree(model_dir, 1, 2, false, &mut seen, &mut expanded, &mut out);
    if let Some(parent) = model_dir.parent().filter(|p| p.is_dir()) {
        for sub_name in ["ngram", "ngrm"] {
            let p = parent.join(sub_name);
            if p.is_dir() {
                let key = norm_path_cmp(&p.to_string_lossy());
                if seen.insert(key) && out.len() < MAX_COMPANION_SCAN_DIRS {
                    // parent/ngram 与 parent/ngrm 是同级共享目录，须按 tier 2 强制家族/规格校验
                    out.push((2, p));
                }
            }
        }
        // Tier 2: 同父目录下的兄弟模型文件夹（排除磁盘根 / temp / 用户主目录）
        if !is_broad_auto_parent_dir(parent) {
            enqueue_subtree(parent, 2, 3, true, &mut seen, &mut expanded, &mut out);
        }
    }

    // Tier 3: 显式传入的 extra_dirs + 全局配置的 model_dirs
    let mut combined_roots: Vec<String> = extra_dirs.to_vec();
    for gd in global_model_dirs() {
        combined_roots.push(gd);
    }
    for raw in combined_roots {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let base = PathBuf::from(t);
        if base.is_dir() {
            enqueue_subtree(&base, 3, 4, true, &mut seen, &mut expanded, &mut out);
        }
    }

    out
}

fn raw_stem_overlap(model_tokens: &HashSet<&str>, p: &Path) -> usize {
    let cand_stem = p
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    cand_stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2 && model_tokens.contains(t))
        .count()
}

fn dir_has_tokenizer_vocab(dir: &Path) -> bool {
    dir.is_dir()
        && (dir.join("tokenizer.json").is_file()
            || dir.join("tokenizer_config.json").is_file()
            || dir.join("tokenizer.model").is_file()
            || dir.join("vocab.json").is_file())
}

/// 在同目录及指定根目录的所有子文件夹中查找全部兼容的视觉投影文件（支持 `.gguf` 与 `.strata`）。
///
/// - `.strata` 模型优先匹配 `.strata` 视觉文件，其次回退 `.gguf` mmproj；
/// - `.gguf` 模型仅匹配 `.gguf` mmproj（避免向 `llama-server` 传入不兼容的 `.strata` 视觉文件）；
/// - 跨子目录搜索时强制校验模型家族与规模兼容性，防止不同类型模型互相错绑。
pub fn find_all_mmproj_in_dirs(model_path: &str, extra_dirs: &[String]) -> Vec<String> {
    let model = Path::new(model_path.trim());
    if model.parent().is_none() {
        return Vec::new();
    }
    let model_name_low = model
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let model_stem_low = model
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let model_tokens: HashSet<&str> = model_stem_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .collect();
    let model_id = extract_path_identity(model, true);
    let strata_model = is_strata_file(model_path);

    let dirs = collect_companion_search_dirs(model, extra_dirs);
    let mut seen_files: HashSet<String> = HashSet::new();
    // (ext_rank, tier_bucket, neg_score, prec_rank, fname_low, path_str)
    let mut candidates: Vec<(u8, u8, usize, u8, String, String)> = Vec::new();

    for (tier, dir) in dirs {
        let entries = dir_entries_cached(&dir);
        for (p, _, is_file, _) in entries.iter() {
            if !*is_file {
                continue;
            }
            let p = p.as_path();
            let fname_low = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if fname_low == model_name_low
                || fname_low.ends_with(".part")
                || fname_low.ends_with(".done")
                || !is_vision_projector_file(p)
                || !p.is_file()
            {
                continue;
            }
            let cand_is_strata = fname_low.ends_with(".strata");
            if !strata_model && cand_is_strata {
                continue;
            }
            let path_str = p.display().to_string();
            let norm_k = norm_path_cmp(&path_str);
            if !seen_files.insert(norm_k) {
                continue;
            }
            let ext_rank: u8 = if strata_model == cand_is_strata { 0 } else { 1 };
            let raw_ov = raw_stem_overlap(&model_tokens, p);
            let cand_id = extract_path_identity(p, true);
            let score = if tier == 0 {
                let compat = cross_folder_match_score(&model_id, &cand_id).unwrap_or(0);
                compat.max(raw_ov)
            } else {
                let Some(compat) = cross_folder_match_score(&model_id, &cand_id) else {
                    continue;
                };
                compat.max(raw_ov)
            };
            let tier_bucket = if tier <= 1 { 0 } else { tier };
            candidates.push((
                ext_rank,
                tier_bucket,
                score,
                precision_rank(&fname_low),
                fname_low,
                path_str,
            ));
        }
    }

    // 兼容把共享 mmproj 放在直接父目录且没有其它子目录命中的旧布局（要求至少 2 个词元重合）
    if candidates.is_empty() {
        if let Some(parent) = model.parent().and_then(|d| d.parent()) {
            let entries = dir_entries_cached(parent);
            for (p, _, is_file, _) in entries.iter() {
                if !*is_file || !is_vision_projector_file(p) || !p.is_file() {
                    continue;
                }
                let p = p.as_path();
                let fname_low = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if fname_low == model_name_low {
                    continue;
                }
                let cand_is_strata = fname_low.ends_with(".strata");
                if !strata_model && cand_is_strata {
                    continue;
                }
                let cand_id = extract_path_identity(p, true);
                if cross_folder_match_score(&model_id, &cand_id).is_none() {
                    continue;
                }
                let ov = raw_stem_overlap(&model_tokens, p);
                if ov < 2 {
                    continue;
                }
                let ext_rank: u8 = if strata_model == cand_is_strata { 0 } else { 1 };
                let path_str = p.display().to_string();
                candidates.push((
                    ext_rank,
                    1,
                    ov,
                    precision_rank(&fname_low),
                    fname_low,
                    path_str,
                ));
            }
        }
    }

    candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
            .then_with(|| a.4.cmp(&b.4))
            .then_with(|| a.5.cmp(&b.5))
    });
    candidates.into_iter().map(|(_, _, _, _, _, path)| path).collect()
}

/// 查找同目录全部匹配的视觉投影文件（支持 `.gguf` 与 `.strata`），按匹配度降序排列。
pub fn find_all_mmproj(model_path: &str) -> Vec<String> {
    find_all_mmproj_in_dirs(model_path, &[])
}

/// 在指定根目录列表下查找最匹配的视觉投影文件。
pub fn find_mmproj_in_dirs(model_path: &str, extra_dirs: &[String]) -> Option<String> {
    find_all_mmproj_in_dirs(model_path, extra_dirs).into_iter().next()
}

/// 检测模型是否支持视觉：检查同目录与常见位置是否有匹配的视觉投影文件（支持 `.gguf` 与 `.strata`）。
pub fn find_mmproj(model_path: &str) -> Option<String> {
    find_all_mmproj(model_path).into_iter().next()
}

/// 在同目录及 `extra_dirs` / 全局模型目录下的其它子文件夹中，
/// 按模型类型/家族兼容性自动发现可复用的 PLE、MTP、DFlash2、N-gram、Expert 路由表与 Tokenizer。
pub fn find_model_companions_in_dirs(model_path: &str, extra_dirs: &[String]) -> ModelCompanions {
    let mut out = ModelCompanions::default();
    let model = Path::new(model_path.trim());
    let Some(model_dir) = model.parent() else {
        return out;
    };
    let model_name_low = model
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let model_stem_low = model
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let model_tokens: HashSet<&str> = model_stem_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .collect();
    let model_id = extract_path_identity(model, true);
    let strata_model = is_strata_file(model_path);

    let dirs = collect_companion_search_dirs(model, extra_dirs);
    let mut ple_cands: Vec<(u8, usize, u8, String, String)> = Vec::new();
    let mut mtp_dir_cands: Vec<(u8, usize, String, String)> = Vec::new();
    let mut mtp_cands: Vec<(u8, u8, usize, String, String)> = Vec::new();
    let mut dflash_cands: Vec<(u8, u8, usize, String, String)> = Vec::new();
    let mut ngram_cands: Vec<(u8, u8, usize, String, String)> = Vec::new();
    let mut engram_cands: Vec<(u8, u8, usize, String, String)> = Vec::new();
    let mut expert_cands: Vec<(u8, usize, String, String)> = Vec::new();
    let mut tok_cands: Vec<(u8, usize, String, String)> = Vec::new();

    if dir_has_tokenizer_vocab(&model_dir.join("tokenizer")) {
        let p = model_dir.join("tokenizer");
        tok_cands.push((0, 99, "tokenizer".to_string(), p.display().to_string()));
    } else if dir_has_tokenizer_vocab(model_dir) {
        tok_cands.push((0, 98, "tokenizer.json".to_string(), model_dir.display().to_string()));
    }

    let mut seen_files: HashSet<String> = HashSet::new();
    for (tier, dir) in dirs {
        let dir_name_low = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        // Tokenizer 目录识别（本地直接命中；跨子目录需模型家族/规格兼容）
        if tier >= 1 && dir_has_tokenizer_vocab(&dir) {
            let dir_id = extract_dir_identity(&dir);
            let is_tok_name = dir_name_low == "tokenizer"
                || dir_name_low.starts_with("tokenizer-")
                || dir_name_low.starts_with("tokenizer_");
            let is_direct_tok = tier == 1 && dir.parent() == Some(model_dir) && is_tok_name;
            if is_direct_tok {
                tok_cands.push((0, 99, dir_name_low.clone(), dir.display().to_string()));
            } else if let Some(score) = cross_folder_match_score(&model_id, &dir_id) {
                let tier_b = if tier <= 1 { 0 } else { tier };
                tok_cands.push((tier_b, score, dir_name_low.clone(), dir.display().to_string()));
            }
        }

        // Strata 0.2.29+ 运行时目录式 MTP（如 mtp-rt-blk40/）
        if dir_name_low.starts_with("mtp-rt")
            && (dir.join("experts.bin").is_file()
                || dir.join("dense.bin").is_file()
                || dir.join("draft_vocab.bin").is_file())
        {
            let dir_id = extract_dir_identity(&dir);
            if tier == 0
                || (tier == 1
                    && dir.parent().is_some_and(|p| p == model_dir)
                    && dir_id.family.is_none()
                    && dir_id.size_tag.is_none())
            {
                mtp_dir_cands.push((0, 99, dir_name_low.clone(), dir.display().to_string()));
            } else if let Some(score) = cross_folder_match_score(&model_id, &dir_id) {
                mtp_dir_cands.push((tier, score, dir_name_low.clone(), dir.display().to_string()));
            }
        }

        let entries = dir_entries_cached(&dir);
        for (p, _, is_file, _) in entries.iter() {
            if !*is_file {
                continue;
            }
            let p = p.as_path();
            let fname_low = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if fname_low == model_name_low || fname_low.ends_with(".part") || fname_low.ends_with(".done") {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(
                ext.as_str(),
                "gguf" | "strata" | "bin" | "ngram" | "dat" | "df2p" | "pack"
            ) {
                continue;
            }
            let path_str = p.display().to_string();
            let norm_k = norm_path_cmp(&path_str);
            if !seen_files.insert(norm_k) {
                continue;
            }

            let cand_stem = p
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let tokens: Vec<&str> = cand_stem
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| !t.is_empty())
                .collect();
            let raw_ov = raw_stem_overlap(&model_tokens, p);
            let cand_id = extract_path_identity(p, true);

            // 仅 tier == 0（模型自身目录）豁免硬冲突；tier >= 1（子目录或兄弟目录）必须通过模型家族/规格校验
            let score = if tier == 0 {
                let compat = cross_folder_match_score(&model_id, &cand_id).unwrap_or(0);
                compat.max(raw_ov)
            } else {
                let Some(compat) = cross_folder_match_score(&model_id, &cand_id) else {
                    continue;
                };
                compat.max(raw_ov)
            };
            let tier_b = tier;

            if ext == "bin" && tokens.contains(&"expert") && tokens.contains(&"profile") {
                expert_cands.push((tier_b, score, fname_low, path_str));
            } else if ext == "gguf" && tokens.contains(&"ple") {
                ple_cands.push((tier_b, score, precision_rank(&fname_low), fname_low, path_str));
            } else if matches!(ext.as_str(), "strata" | "gguf")
                && (tokens.contains(&"mtp")
                    || tokens.contains(&"dmtp")
                    || tokens.contains(&"dmtp5"))
            {
                let ext_rank: u8 = if strata_model == (ext == "strata") { 0 } else { 1 };
                mtp_cands.push((ext_rank, tier_b, score, fname_low, path_str));
            } else if matches!(ext.as_str(), "df2p" | "pack" | "strata" | "gguf")
                && (ext == "df2p"
                    || tokens.contains(&"dflash")
                    || tokens.contains(&"dflash2")
                    || cand_stem.contains("dflash"))
            {
                let ext_rank: u8 = if ext == "df2p" {
                    0
                } else if strata_model == (ext == "strata") {
                    1
                } else {
                    2
                };
                dflash_cands.push((ext_rank, tier_b, score, fname_low, path_str));
            } else if tokens.contains(&"engram") && matches!(ext.as_str(), "gguf" | "strata" | "bin")
            {
                let ext_rank: u8 = if strata_model == (ext == "strata") {
                    0
                } else {
                    1
                };
                engram_cands.push((ext_rank, tier_b, score, fname_low, path_str));
            } else if ext == "ngram"
                || tokens.contains(&"ngram")
                || tokens.contains(&"ngrm")
                || cand_stem.contains("n-gram")
                || cand_stem.contains("n_gram")
            {
                let ext_rank: u8 = if ext == "ngram" || strata_model == (ext == "strata") {
                    0
                } else {
                    1
                };
                ngram_cands.push((ext_rank, tier_b, score, fname_low, path_str));
            }
        }
    }

    expert_cands.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
    out.expert_profile = expert_cands
        .into_iter()
        .map(|(_, _, _, p)| p)
        .find(|p| Path::new(p).is_file());

    ple_cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    out.ple_gguf = ple_cands
        .into_iter()
        .map(|(_, _, _, _, p)| p)
        .find(|p| Path::new(p).is_file());

    mtp_dir_cands.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
    mtp_cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    out.mtp = mtp_dir_cands
        .into_iter()
        .map(|(_, _, _, p)| p)
        .find(|p| Path::new(p).is_dir())
        .or_else(|| {
            mtp_cands
                .into_iter()
                .map(|(_, _, _, _, p)| p)
                .find(|p| Path::new(p).is_file())
        });

    dflash_cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    out.dflash = dflash_cands
        .into_iter()
        .map(|(_, _, _, _, p)| p)
        .find(|p| Path::new(p).is_file());

    ngram_cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    out.ngram = ngram_cands
        .into_iter()
        .map(|(_, _, _, _, p)| p)
        .find(|p| Path::new(p).is_file());

    engram_cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    out.engram = engram_cands
        .into_iter()
        .map(|(_, _, _, _, p)| p)
        .find(|p| Path::new(p).is_file());

    tok_cands.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
    out.tokenizer = tok_cands
        .into_iter()
        .map(|(_, _, _, p)| p)
        .find(|p| Path::new(p).exists());

    out
}

/// 扫描模型同目录（及父目录 `ngram/`）自动关联 PLE、MTP、DFlash2、N-gram、Expert 与 Tokenizer。
#[cfg(test)]
pub fn find_model_companions(model_path: &str) -> ModelCompanions {
    find_model_companions_in_dirs(model_path, &[])
}

/// 在同目录、父目录的兄弟模型目录以及用户配置的 `extra_dirs` 中查找与 `model_path` 匹配的共享 PLE 权重文件。
pub fn find_shared_ple_file(model_path: &str, extra_dirs: &[String]) -> Option<String> {
    find_model_companions_in_dirs(model_path, extra_dirs).ple_gguf
}

struct CollectedGgufFile {
    tier: u8,
    is_same_dir: bool,
    fname_low: String,
    path_str: String,
    identity: ModelIdentity,
}

/// 一次收集模型关联目录中的全部有效 GGUF 候选并预提取标识，避免多分片模型逐片重复扫盘。
fn collect_gguf_candidates_in_dirs(model: &Path, extra_dirs: &[String]) -> Vec<CollectedGgufFile> {
    let model_norm = norm_path_cmp(&model.to_string_lossy());
    let model_dir_norm = model
        .parent()
        .map(|d| norm_path_cmp(&d.to_string_lossy()))
        .unwrap_or_default();
    let dirs = collect_companion_search_dirs(model, extra_dirs);
    let mut seen_files: HashSet<String> = HashSet::new();
    let mut out = Vec::new();

    for (tier, dir) in dirs {
        let is_same_dir = norm_path_cmp(&dir.to_string_lossy()) == model_dir_norm;
        let entries = dir_entries_cached(&dir);
        for (p, _, is_file, _) in entries.iter() {
            if !*is_file {
                continue;
            }
            let p = p.as_path();
            let fname_low = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !fname_low.ends_with(".gguf")
                || fname_low.ends_with(".part")
                || fname_low.ends_with(".done")
            {
                continue;
            }
            let path_str = p.display().to_string();
            let norm_k = norm_path_cmp(&path_str);
            if norm_k == model_norm || !seen_files.insert(norm_k) {
                continue;
            }
            let identity = extract_path_identity(p, true);
            out.push(CollectedGgufFile {
                tier,
                is_same_dir,
                fname_low,
                path_str,
                identity,
            });
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn match_reusable_shard_candidates(
    collected: &[CollectedGgufFile],
    model_id: &ModelIdentity,
    prefix: &str,
    shard_index: u32,
    total: u32,
    width: usize,
    of_sep: &str,
    ext: &str,
) -> Vec<String> {
    if shard_index <= 1 || shard_index > total {
        return Vec::new();
    }
    let expected_name = expected_gguf_shard_filename(prefix, shard_index, total, width, of_sep, ext);
    let expected_low = expected_name.to_ascii_lowercase();
    let allow_cross_quant_shard2 =
        total == 2 && shard_index == 2 && model_id.family.as_deref() == Some("qwen4");

    // (kind_rank, tier, quant_mismatch, prec_rank, neg_score, path_str)
    let mut cands: Vec<(u8, u8, u8, u8, usize, String)> = Vec::new();

    for f in collected {
        if f.is_same_dir && f.fname_low == expected_low {
            // 同目录同名本地分片由 ShardSource::Local 直接处理，不放进外部候选
            continue;
        }

        let has_identity_conflict = (model_id.family.is_some()
            && f.identity.family.is_some()
            && model_id.family != f.identity.family)
            || (model_id.size_tag.is_some()
                && f.identity.size_tag.is_some()
                && model_id.size_tag != f.identity.size_tag)
            || (model_id.active_tag.is_some()
                && f.identity.active_tag.is_some()
                && model_id.active_tag != f.identity.active_tag);

        if f.fname_low == expected_low {
            if !has_identity_conflict {
                let positive_id_match = (model_id.family.is_some()
                    && model_id.family == f.identity.family)
                    || (model_id.size_tag.is_some()
                        && model_id.size_tag == f.identity.size_tag);
                if !positive_id_match
                    && cross_folder_match_score(model_id, &f.identity).is_none()
                {
                    continue;
                }
                let quant_mismatch = match (&model_id.quant_tag, &f.identity.quant_tag) {
                    (Some(mq), Some(cq)) if mq != cq => {
                        let is_ram = is_ram_table_companion_path(&f.path_str);
                        if !allow_cross_quant_shard2 && !is_ram {
                            continue;
                        }
                        1
                    }
                    _ => 0,
                };
                cands.push((
                    0,
                    f.tier,
                    quant_mismatch,
                    precision_rank(&f.fname_low),
                    999,
                    f.path_str.clone(),
                ));
            }
            continue;
        }

        let Some(score) = cross_folder_match_score(model_id, &f.identity) else {
            continue;
        };

        if let Some((_, c_idx, c_total, _, _, _)) = parse_gguf_shard_parts_with_sep(&f.fname_low) {
            if c_idx == shard_index && c_total == total {
                let quant_mismatch = match (&model_id.quant_tag, &f.identity.quant_tag) {
                    (Some(mq), Some(cq)) if mq != cq => {
                        let is_ram = is_ram_table_companion_path(&f.path_str);
                        if !allow_cross_quant_shard2 && !is_ram {
                            continue;
                        }
                        1
                    }
                    _ => 0,
                };
                cands.push((
                    1,
                    f.tier,
                    quant_mismatch,
                    precision_rank(&f.fname_low),
                    score,
                    f.path_str.clone(),
                ));
                continue;
            }
        }

        if total == 2 && shard_index == 2 && is_ram_table_companion_path(&f.path_str) {
            let quant_mismatch = match (&model_id.quant_tag, &f.identity.quant_tag) {
                (Some(mq), Some(cq)) if mq != cq => 1,
                _ => 0,
            };
            cands.push((
                2,
                f.tier,
                quant_mismatch,
                precision_rank(&f.fname_low),
                score,
                f.path_str.clone(),
            ));
        }
    }

    cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
            .then_with(|| b.4.cmp(&a.4))
            .then_with(|| a.5.cmp(&b.5))
    });
    cands.into_iter().map(|(_, _, _, _, _, p)| p).collect()
}

/// 综合解析分片 GGUF 模型全部分片 `1..=N`：
/// 优先级：`Manual (shard_overrides)` > `Local (同目录原文件名)` > `Legacy (--shard)` > `AutoReused (其它子目录复用)` > `Missing`。
pub fn resolve_model_shards(
    model_path: &str,
    shard_overrides: &BTreeMap<u32, String>,
    legacy_shard: &str,
    extra_dirs: &[String],
) -> Option<ResolvedShardSummary> {
    let mp_trim = model_path.trim();
    if mp_trim.is_empty() {
        return None;
    }
    let p = Path::new(mp_trim);
    let fname = p.file_name().and_then(|n| n.to_str())?;
    let (prefix, _, total, width, of_sep, ext) = parse_gguf_shard_parts_with_sep(fname)?;
    let model_dir = p.parent()?;
    let model_id = extract_path_identity(p, true);
    let collected_ggufs = if total > 1 {
        collect_gguf_candidates_in_dirs(p, extra_dirs)
    } else {
        Vec::new()
    };

    let mut present = 0u32;
    let mut reused = 0u32;
    let mut manual = 0u32;
    let mut missing = Vec::new();
    let mut broken_manual = Vec::new();
    let mut shards = Vec::with_capacity(total as usize);

    for i in 1..=total {
        let expected_filename = expected_gguf_shard_filename(&prefix, i, total, width, &of_sep, &ext);
        let local_path = model_dir.join(&expected_filename);
        let unpadded_filename = format!("{}-{}{}{}{}", prefix, i, of_sep, total, ext);
        let unpadded_path = (width > 1 && unpadded_filename != expected_filename)
            .then(|| model_dir.join(&unpadded_filename));
        if i == 1 {
            let exists = if norm_path_cmp(&local_path.to_string_lossy()) == norm_path_cmp(mp_trim) {
                p.is_file()
            } else {
                local_path.is_file()
            };
            if exists {
                present += 1;
                shards.push(ResolvedShard {
                    index: 1,
                    total,
                    expected_filename,
                    source: ShardSource::Local,
                    path: Some(local_path.display().to_string()),
                    candidates: Vec::new(),
                });
            } else if let Some(up) = unpadded_path.as_ref().filter(|up| {
                if norm_path_cmp(&up.to_string_lossy()) == norm_path_cmp(mp_trim) {
                    p.is_file()
                } else {
                    up.is_file()
                }
            }) {
                present += 1;
                shards.push(ResolvedShard {
                    index: 1,
                    total,
                    expected_filename: unpadded_filename,
                    source: ShardSource::Local,
                    path: Some(up.display().to_string()),
                    candidates: Vec::new(),
                });
            } else {
                missing.push(1);
                shards.push(ResolvedShard {
                    index: 1,
                    total,
                    expected_filename,
                    source: ShardSource::Missing,
                    path: None,
                    candidates: Vec::new(),
                });
            }
            continue;
        }

        let candidates = match_reusable_shard_candidates(
            &collected_ggufs,
            &model_id,
            &prefix,
            i,
            total,
            width,
            &of_sep,
            &ext,
        );
        if let Some(ov_raw) = shard_overrides.get(&i).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let ov_p = Path::new(ov_raw);
            if ov_p.is_file() {
                present += 1;
                manual += 1;
                shards.push(ResolvedShard {
                    index: i,
                    total,
                    expected_filename,
                    source: ShardSource::Manual,
                    path: Some(ov_raw.to_string()),
                    candidates,
                });
            } else {
                broken_manual.push(i);
                missing.push(i);
                shards.push(ResolvedShard {
                    index: i,
                    total,
                    expected_filename,
                    source: ShardSource::Missing,
                    path: Some(ov_raw.to_string()),
                    candidates,
                });
            }
            continue;
        }

        if local_path.is_file() {
            present += 1;
            shards.push(ResolvedShard {
                index: i,
                total,
                expected_filename,
                source: ShardSource::Local,
                path: Some(local_path.display().to_string()),
                candidates,
            });
            continue;
        }

        if let Some(up) = unpadded_path.as_ref().filter(|up| up.is_file()) {
            present += 1;
            shards.push(ResolvedShard {
                index: i,
                total,
                expected_filename: unpadded_filename,
                source: ShardSource::Local,
                path: Some(up.display().to_string()),
                candidates,
            });
            continue;
        }

        let legacy_trim = legacy_shard.trim();
        if total == 2 && i == 2 && !legacy_trim.is_empty() && Path::new(legacy_trim).is_file() {
            present += 1;
            manual += 1;
            shards.push(ResolvedShard {
                index: i,
                total,
                expected_filename,
                source: ShardSource::Manual,
                path: Some(legacy_trim.to_string()),
                candidates,
            });
            continue;
        }

        if let Some(best) = candidates.first().cloned() {
            present += 1;
            reused += 1;
            shards.push(ResolvedShard {
                index: i,
                total,
                expected_filename,
                source: ShardSource::AutoReused,
                path: Some(best),
                candidates,
            });
        } else {
            missing.push(i);
            shards.push(ResolvedShard {
                index: i,
                total,
                expected_filename,
                source: ShardSource::Missing,
                path: None,
                candidates,
            });
        }
    }

    Some(ResolvedShardSummary {
        total,
        present,
        reused,
        manual,
        missing,
        broken_manual,
        shards,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dir_entries_cached_and_invalidation() {
        let dir = std::env::temp_dir().join(format!(
            "ailauncher_dir_snap_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let f1 = dir.join("first.gguf");
        std::fs::write(&f1, b"1").unwrap();

        // 用独立快照表测试缓存语义：全局表会被并行测试的 invalidate 清掉，导致断言假失败
        let snap_map: Mutex<DirSnapshotMap> = Mutex::new(HashMap::new());
        let snap1 = dir_entries_cached_in(&snap_map, &dir);
        assert_eq!(snap1.len(), 1);
        assert_eq!(snap1[0].0, f1);
        assert!(!snap1[0].1);
        assert!(snap1[0].2);

        // 在 TTL 内新增文件，未显式失效前应命中同一快照
        let f2 = dir.join("second.gguf");
        std::fs::write(&f2, b"2").unwrap();
        let snap2 = dir_entries_cached_in(&snap_map, &dir);
        assert_eq!(snap2.len(), 1);

        // 显式失效后立即看到新文件
        snap_map.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let snap3 = dir_entries_cached_in(&snap_map, &dir);
        assert_eq!(snap3.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_generic_shard_name_not_reused_across_conflicting_models() {
        let dir = std::env::temp_dir().join(format!(
            "ailauncher_shard_conflict_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let d_llama = dir.join("Llama3-8B-Q4_K_M");
        let d_qwen = dir.join("Qwen3-32B-Q4_K_M");
        std::fs::create_dir_all(&d_llama).unwrap();
        std::fs::create_dir_all(&d_qwen).unwrap();
        let m1 = d_llama.join("model-00001-of-00002.gguf");
        let wrong_s2 = d_qwen.join("model-00002-of-00002.gguf");
        std::fs::write(&m1, b"s1").unwrap();
        std::fs::write(&wrong_s2, b"s2").unwrap();

        invalidate_companion_dir_snapshot();
        let extras = vec![dir.display().to_string()];
        let sum = resolve_model_shards(
            &m1.display().to_string(),
            &BTreeMap::new(),
            "",
            &extras,
        )
        .expect("shard summary");
        assert_eq!(sum.missing, vec![2]);
        assert_eq!(sum.reused, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_find_companions_discovers_df2p_dflash2_pack() {
        let dir = std::env::temp_dir().join(format!(
            "ai_launcher_df2p_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("Qwen4-35B-A3B-Q3_K_XL.strata");
        let df2p = dir.join("qwen4-35b-a3b-dflash2-onpolicy-q4_0.df2p");
        std::fs::write(&model, b"strata").unwrap();
        std::fs::write(&df2p, b"df2p").unwrap();

        let comps = find_model_companions(&model.display().to_string());
        assert_eq!(comps.dflash.as_deref(), Some(df2p.to_string_lossy().as_ref()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_detect_family_hyphenated_and_quant_mismatch_exact_shard() {
        assert_eq!(detect_family_in_text("qwen-4-35b-a3b-q4_k_m"), Some("qwen4".to_string()));
        assert_eq!(detect_family_in_text("gemma-4-27b-it"), Some("gemma4".to_string()));
        assert_eq!(detect_family_in_text("qwen-3.5-27b"), Some("qwen3.5".to_string()));
        assert_eq!(detect_family_in_text("qwen-27b-q4_k_m"), Some("qwen".to_string()));

        let dir = std::env::temp_dir().join(format!(
            "ailauncher_quant_shard_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let d_q4 = dir.join("Qwen3-32B-Q4_K_M");
        let d_q8 = dir.join("Qwen3-32B-Q8_0");
        std::fs::create_dir_all(&d_q4).unwrap();
        std::fs::create_dir_all(&d_q8).unwrap();
        let m1 = d_q4.join("model-00001-of-00002.gguf");
        let wrong_q8_s2 = d_q8.join("model-00002-of-00002.gguf");
        std::fs::write(&m1, b"s1").unwrap();
        std::fs::write(&wrong_q8_s2, b"s2").unwrap();

        invalidate_companion_dir_snapshot();
        let extras = vec![dir.display().to_string()];
        let sum = resolve_model_shards(&m1.display().to_string(), &BTreeMap::new(), "", &extras)
            .expect("shard summary");
        assert_eq!(sum.missing, vec![2]);
        assert_eq!(sum.reused, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_parent_mmproj_fallback_rejects_size_mismatch() {
        let dir = std::env::temp_dir().join(format!(
            "ailauncher_parent_mmproj_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let model = sub.join("Qwen3-8B-Instruct-Q4_K_M.gguf");
        let wrong_mmproj = dir.join("Qwen3-32B-Instruct-mmproj-BF16.gguf");
        std::fs::write(&model, b"m").unwrap();
        std::fs::write(&wrong_mmproj, b"v").unwrap();
        invalidate_companion_dir_snapshot();
        let found = find_all_mmproj_in_dirs(&model.display().to_string(), &[]);
        assert!(found.is_empty(), "8B 模型不应误绑父目录的 32B mmproj: {found:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_resolve_model_shards_unpadded_width_gt_1() {
        let dir = std::env::temp_dir().join(format!(
            "ailauncher_unpadded_shards_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let s1 = dir.join("Model-1-of-10.gguf");
        let s2 = dir.join("Model-2-of-10.gguf");
        let s10 = dir.join("Model-10-of-10.gguf");
        std::fs::write(&s1, b"1").unwrap();
        std::fs::write(&s2, b"2").unwrap();
        std::fs::write(&s10, b"10").unwrap();

        invalidate_companion_dir_snapshot();
        let sum = resolve_model_shards(&s1.display().to_string(), &BTreeMap::new(), "", &[])
            .expect("shard summary");
        assert_eq!(sum.total, 10);
        assert_eq!(sum.shards[0].source, ShardSource::Local);
        assert_eq!(sum.shards[1].source, ShardSource::Local);
        assert_eq!(sum.shards[9].source, ShardSource::Local);
        assert!(!sum.missing.contains(&1));
        assert!(!sum.missing.contains(&2));
        assert!(!sum.missing.contains(&10));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_detect_family_in_text_checks_subsequent_occurrences() {
        assert_eq!(
            detect_family_in_text("myqwen35bmyqwen3").as_deref(),
            Some("qwen3")
        );
    }
}
