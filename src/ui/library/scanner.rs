//! 模型目录扫描、Ollama/LM Studio 导入、重复伴随文件去重与重扫逻辑。

use crate::*;

/// 后台目录/拖拽扫描产出的单条模型元数据（避免 UI 线程同步读盘与解析 GGUF 头）。
#[derive(Clone, Debug)]
pub(crate) struct ScannedModel {
    pub path: std::path::PathBuf,
    pub arch: String,
    pub mmproj: String,
    pub shard: String,
    pub ple_gguf: String,
    pub ngram: String,
    pub mtp: String,
    pub file_size: u64,
    pub display_name: Option<String>,
    pub matched_strata_cfg: Option<std::path::PathBuf>,
}

/// 判断路径是否是模型库支持的模型文件（`.gguf` 或 `.strata`）。
pub(crate) fn is_supported_model_file(p: &std::path::Path) -> bool {
    p.is_file()
        && p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("gguf") || e.eq_ignore_ascii_case("strata"))
            .unwrap_or(false)
}

/// 判断路径是否是辅助伴随权重（视觉投影、Qwen4 PLE / MTP / N-gram），
/// 拖拽或扫目录时自动跳过以免误当独立模型入库。
pub(crate) fn is_mmproj_file(p: &std::path::Path) -> bool {
    script::is_auxiliary_model_file(p)
}

/// 判断路径是否是分片 GGUF 的非首片（兼容 `-00002-of-00004.gguf` 与 `_00002_of_00004.gguf`）。
/// `llama-server` 只需传入首片（`00001`），后续分片会自动加载，拖拽目录时应跳过后续分片。
pub(crate) fn is_secondary_gguf_shard(p: &std::path::Path) -> bool {
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    script::parse_gguf_shard_parts(name)
        .or_else(|| {
            name.contains('_')
                .then(|| script::parse_gguf_shard_parts(&name.replace('_', "-")))
                .flatten()
        })
        .is_some_and(|(_, idx, total, _, _)| total >= 2 && idx > 1 && idx <= total)
}

/// 路径归一化去重键（统一分隔符、去除末尾多余斜杠；Windows / macOS 按不区分大小写比较）。
fn normalized_path_key(p: &str) -> String {
    let trimmed = p.trim();
    let resolved = std::fs::canonicalize(trimmed)
        .map(|c| c.display().to_string())
        .unwrap_or_else(|_| trimmed.to_string());
    let mut cleaned = crate::script::strip_win_extended_prefix(&resolved).replace('\\', "/");
    let min_len = if cfg!(windows) { 3 } else { 1 };
    while cleaned.len() > min_len && cleaned.ends_with('/') {
        cleaned.pop();
    }
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        cleaned.to_ascii_lowercase()
    } else {
        cleaned
    }
}

/// 判断两个模型文件路径是否指向同一文件。
pub(crate) fn same_model_path(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && normalized_path_key(a) == normalized_path_key(b)
}

/// 递归扫描目录（限制最大深度为 3，跳过隐藏目录与常见无关目录）。
fn walk_model_dir(
    dir: &std::path::Path,
    depth: usize,
    out: &mut Vec<std::path::PathBuf>,
    seen: &mut std::collections::HashSet<String>,
    counter: Option<&std::sync::atomic::AtomicUsize>,
) {
    if depth > 3 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(std::path::PathBuf, std::io::Result<std::fs::FileType>)> = rd
        .flatten()
        .map(|e| (e.path(), e.file_type()))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (child, ft) in entries {
        let Ok(ft) = ft else {
            continue;
        };
        // 跳过符号链接目录防止循环递归，但允许符号链接模型文件（如 HuggingFace Hub snapshots/ 指向 blobs/ 的软链）
        if ft.is_symlink() && child.is_dir() {
            continue;
        }
        if !ft.is_symlink() && ft.is_dir() {
            let name = child.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with('.')
                || name.eq_ignore_ascii_case("node_modules")
                || name.eq_ignore_ascii_case("__pycache__")
                || name.eq_ignore_ascii_case("target")
            {
                continue;
            }
            walk_model_dir(&child, depth + 1, out, seen, counter);
        } else if is_supported_model_file(&child)
            && !is_mmproj_file(&child)
            && !is_secondary_gguf_shard(&child)
        {
            let key = normalized_path_key(&child.display().to_string());
            if seen.insert(key) {
                out.push(child);
                if let Some(c) = counter {
                    c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
    }
}

/// 从拖入或选择的文件/文件夹路径中提取全部可入库的模型文件（支持 `.gguf` / `.strata`、最多 3 层目录扫描，
/// 自动过滤 `.gguf`/`.strata` 视觉文件、分片 GGUF 后续分片与重复路径）。
#[cfg(test)]
pub(crate) fn collect_dropped_model_paths(raw_paths: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    collect_dropped_model_paths_counted(raw_paths, None)
}

fn collect_dropped_model_paths_counted(
    raw_paths: Vec<std::path::PathBuf>,
    counter: Option<&std::sync::atomic::AtomicUsize>,
) -> Vec<std::path::PathBuf> {
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for p in raw_paths {
        if p.is_dir() {
            walk_model_dir(&p, 0, &mut out, &mut seen, counter);
        } else if is_supported_model_file(&p)
            && !is_mmproj_file(&p)
            && !is_secondary_gguf_shard(&p)
        {
            let key = normalized_path_key(&p.display().to_string());
            if seen.insert(key) {
                out.push(p);
                if let Some(c) = counter {
                    c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
    }
    out
}

/// 在后台线程中为单条模型路径读取体积、GGUF 架构与跨子目录伴随文件。
pub(crate) fn probe_scanned_model(path: std::path::PathBuf) -> ScannedModel {
    probe_scanned_model_in_dirs(path, &script::global_model_dirs())
}

/// 在后台线程中为单条模型路径探测跨 `extra_dirs` 子文件夹的可复用视觉、PLE、N-gram 与分片大小。
pub(crate) fn probe_scanned_model_in_dirs(
    path: std::path::PathBuf,
    extra_dirs: &[String],
) -> ScannedModel {
    let path_str = path.display().to_string();
    let is_strata_ext = script::is_strata_file(&path_str);
    let mmproj = script::find_mmproj_in_dirs(&path_str, extra_dirs).unwrap_or_default();
    let comps = script::find_model_companions_in_dirs(&path_str, extra_dirs);
    let ple_gguf = comps.ple_gguf.unwrap_or_default();
    let ngram = comps.ngram.unwrap_or_default();
    // ModelParams.mtp 是开关枚举（"on" | "off" | "auto"），绝不写入文件/目录路径
    let mtp = String::new();
    let shard = if !is_strata_ext {
        if !ngram.is_empty() {
            ngram.clone()
        } else if !ple_gguf.is_empty()
            && check_gguf_shards(&path).is_some_and(|st| st.total == 2 && !st.missing.is_empty())
        {
            ple_gguf.clone()
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    let file_size = total_model_file_size(&path);
    let arch = if is_strata_ext {
        String::new()
    } else {
        script::read_gguf_meta(&path_str)
            .map(|g| g.arch)
            .unwrap_or_default()
    };
    let is_strata_candidate =
        is_strata_ext || (!arch.is_empty() && script::engine_for_arch(&arch) == "strata");
    let matched_strata_cfg = if is_strata_candidate {
        script::find_installed_strata_config_for_model(&path_str, "")
    } else {
        None
    };
    ScannedModel {
        path,
        arch,
        mmproj,
        shard,
        ple_gguf,
        ngram,
        mtp,
        file_size,
        display_name: None,
        matched_strata_cfg,
    }
}


/// 探测本机存在但尚未加入常用目录列表的常见模型目录（零阻塞、少量 stat）。
pub(super) fn discover_common_model_dirs(existing: &[String]) -> Vec<String> {
    let mut cands: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        let h = std::path::PathBuf::from(home);
        cands.push(h.join("Models"));
        cands.push(h.join("models"));
        cands.push(h.join(".lmstudio").join("models"));
        cands.push(h.join(".cache").join("lm-studio").join("models"));
    }
    #[cfg(target_os = "windows")]
    {
        for d in ["D:\\Models", "E:\\Models", "C:\\Models"] {
            cands.push(std::path::PathBuf::from(d));
        }
    }
    let mut out = Vec::new();
    for p in cands {
        if !p.is_dir() {
            continue;
        }
        let s = p.display().to_string();
        if existing.iter().any(|e| same_model_path(e, &s)) {
            continue;
        }
        if !out.iter().any(|e: &String| same_model_path(e, &s)) {
            out.push(s);
        }
    }
    out
}

/// 快速校验文件前 4 字节是否为 `GGUF` 魔数（用于过滤 Ollama 非模型 blob）。
fn is_gguf_header(p: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(p) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && &magic == b"GGUF"
}

fn walk_ollama_manifests(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    blobs_dir: &std::path::Path,
    out: &mut Vec<(String, std::path::PathBuf)>,
    seen: &mut std::collections::HashSet<String>,
) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(std::path::PathBuf, std::io::Result<std::fs::FileType>)> = rd
        .flatten()
        .map(|e| (e.path(), e.file_type()))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (child, ft) in entries {
        let Ok(ft) = ft else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            walk_ollama_manifests(root, &child, depth + 1, blobs_dir, out, seen);
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&child) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.strip_prefix('\u{FEFF}').unwrap_or(&raw)) else {
            continue;
        };
        let Some(layers) = v.get("layers").and_then(|l| l.as_array()) else {
            continue;
        };
        let mut model_digest: Option<&str> = None;
        for layer in layers {
            if layer.get("mediaType").and_then(|m| m.as_str())
                == Some("application/vnd.ollama.image.model")
            {
                model_digest = layer.get("digest").and_then(|d| d.as_str());
                break;
            }
        }
        let Some(digest) = model_digest else {
            continue;
        };
        let hex = match digest.trim().get(..7) {
            Some(p) if p.eq_ignore_ascii_case("sha256:") => &digest.trim()[7..],
            _ => continue,
        };
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let hex_low = hex.to_ascii_lowercase();
        let dash_path = blobs_dir.join(format!("sha256-{}", hex_low));
        let blob_path = if dash_path.is_file() {
            dash_path
        } else {
            let colon_path = blobs_dir.join(format!("sha256:{}", hex_low));
            if colon_path.is_file() {
                colon_path
            } else {
                continue;
            }
        };
        if !is_gguf_header(&blob_path) {
            continue;
        }
        let key = normalized_path_key(&blob_path.display().to_string());
        if !seen.insert(key) {
            continue;
        }
        let rel = child.strip_prefix(root).unwrap_or(&child);
        let comps: Vec<String> = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str().map(str::to_string))
            .collect();
        let friendly = if comps.len() >= 4 && comps[1] == "library" {
            comps[2..].join("-")
        } else if comps.len() >= 4 {
            comps[1..].join("-")
        } else {
            comps.join("-")
        };
        let clean: String = friendly
            .chars()
            .map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c })
            .collect();
        out.push((format!("ollama/{}", clean), blob_path));
    }
}

/// 从指定 Ollama `models` 根目录（含 `manifests/` 与 `blobs/`）解析可用 GGUF 模型。
pub(crate) fn collect_ollama_models_in(root: &std::path::Path) -> Vec<(String, std::path::PathBuf)> {
    let manifests = root.join("manifests");
    let blobs = root.join("blobs");
    if !manifests.is_dir() || !blobs.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    walk_ollama_manifests(&manifests, &manifests, 0, &blobs, &mut out, &mut seen);
    out
}

fn discover_ollama_dirs() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(env_dir) = std::env::var("OLLAMA_MODELS") {
        let p = std::path::PathBuf::from(env_dir.trim());
        if p.is_dir() {
            out.push(p);
        }
    }
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        let p = std::path::PathBuf::from(home).join(".ollama").join("models");
        let ps = p.display().to_string();
        if p.is_dir() && !out.iter().any(|x| same_model_path(&x.display().to_string(), &ps)) {
            out.push(p);
        }
    }
    out
}

fn discover_lmstudio_dirs() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        let h = std::path::PathBuf::from(home);
        for p in [
            h.join(".lmstudio").join("models"),
            h.join(".cache").join("lm-studio").join("models"),
        ] {
            if p.is_dir() {
                out.push(p);
            }
        }
    }
    out
}

impl App {
    /// 记录一个常用模型根目录到 `config.model_dirs`（自动去重并持久化）。
    pub(crate) fn register_model_dir(&mut self, dir: &std::path::Path) -> bool {
        let s = dir.display().to_string();
        if s.trim().is_empty()
            || self
                .config
                .model_dirs
                .iter()
                .any(|d| same_model_path(d, &s))
        {
            return false;
        }
        self.config.model_dirs.push(s);
        if !self.save_config() {
            self.config.model_dirs.pop();
            return false;
        }
        super::cache::invalidate_common_model_dirs_cache();
        crate::invalidate_all_companion_caches();
        true
    }

    /// 后台一键导入 Ollama（manifests+blobs）与 LM Studio 本地模型。
    pub(crate) fn spawn_ollama_lmstudio_import(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.import_scan_busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("正在扫描模型目录，请稍候…"), false);
            return;
        }
        self.import_scan_found.store(0, Ordering::Relaxed);
        let busy = self.import_scan_busy.clone();
        let found = self.import_scan_found.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        self.set_msg(i18n::t("正在扫描 Ollama / LM Studio 本地模型…"), false);
        let scan_extra_dirs = self.config.model_dirs.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let mut items: Vec<ScannedModel> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for root in discover_ollama_dirs() {
                for (name, blob_path) in collect_ollama_models_in(&root) {
                    let k = normalized_path_key(&blob_path.display().to_string());
                    if seen.insert(k) {
                        found.fetch_add(1, Ordering::Relaxed);
                        let mut sm = probe_scanned_model_in_dirs(blob_path, &scan_extra_dirs);
                        sm.display_name = Some(name);
                        items.push(sm);
                    }
                }
            }
            let lms_dirs = discover_lmstudio_dirs();
            if !lms_dirs.is_empty() {
                let mut lms_extra = scan_extra_dirs;
                for d in &lms_dirs {
                    lms_extra.push(d.display().to_string());
                }
                for p in collect_dropped_model_paths_counted(lms_dirs, Some(&found)) {
                    let k = normalized_path_key(&p.display().to_string());
                    if seen.insert(k) {
                        items.push(probe_scanned_model_in_dirs(p, &lms_extra));
                    }
                }
            }
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::ScannedImportModels {
                    items,
                    from_folder: true,
                });
            ctx2.request_repaint();
        });
    }

    /// 启动时后台静默增量同步已登记的常用模型目录（不弹无新增提示）。
    pub(crate) fn spawn_startup_model_sync(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        let dirs: Vec<std::path::PathBuf> = self
            .config
            .model_dirs
            .iter()
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
        if dirs.is_empty() || self.import_scan_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        self.import_scan_found.store(0, Ordering::Relaxed);
        let busy = self.import_scan_busy.clone();
        let found = self.import_scan_found.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        let sync_extra = self.config.model_dirs.clone();
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let paths = collect_dropped_model_paths_counted(dirs, Some(&found));
            let mut items: Vec<ScannedModel> = Vec::with_capacity(paths.len());
            for p in paths {
                items.push(probe_scanned_model_in_dirs(p, &sync_extra));
            }
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::StartupSyncModels(items));
            ctx2.request_repaint();
        });
    }

    /// 后台扫描文件夹或拖入路径，收集模型、解析 GGUF 架构、体积与同目录视觉文件，绝不阻塞 UI 主线程。
    pub(crate) fn spawn_import_scan(
        &mut self,
        ctx: &egui::Context,
        raw_paths: Vec<std::path::PathBuf>,
        from_folder: bool,
    ) {
        use std::sync::atomic::Ordering;
        if self.import_scan_busy.swap(true, Ordering::SeqCst) {
            self.set_msg(i18n::t("正在扫描模型目录，请稍候…"), false);
            return;
        }
        self.import_scan_found.store(0, Ordering::Relaxed);
        let busy = self.import_scan_busy.clone();
        let found = self.import_scan_found.clone();
        let results = self.bg_ui_results.clone();
        let ctx2 = ctx.clone();
        self.set_msg(i18n::t("正在后台扫描模型目录…"), false);
        let mut scan_roots = self.config.model_dirs.clone();
        for rp in &raw_paths {
            let root = if rp.is_dir() {
                Some(rp.display().to_string())
            } else {
                rp.parent().map(|d| d.display().to_string())
            };
            if let Some(rs) = root {
                if !rs.trim().is_empty() && !scan_roots.iter().any(|x| same_model_path(x, &rs)) {
                    scan_roots.push(rs);
                }
            }
        }
        std::thread::spawn(move || {
            let _guard = proc::BusyGuard::new(busy);
            let paths = collect_dropped_model_paths_counted(raw_paths, Some(&found));
            ctx2.request_repaint();
            let mut items: Vec<ScannedModel> = Vec::with_capacity(paths.len());
            for p in paths {
                items.push(probe_scanned_model_in_dirs(p, &scan_roots));
            }
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(BgUiResult::ScannedImportModels { items, from_folder });
            ctx2.request_repaint();
        });
    }

    /// 把一个或多个 `.gguf` / `.strata` 加进模型库（单文件选择快捷入口）。
    pub(crate) fn add_models_from_paths(
        &mut self,
        ctx: &egui::Context,
        paths: Vec<std::path::PathBuf>,
        llama_dir: &str,
    ) {
        let dirs = self.config.model_dirs.clone();
        let items: Vec<ScannedModel> = paths
            .into_iter()
            .map(|p| probe_scanned_model_in_dirs(p, &dirs))
            .collect();
        self.add_scanned_models(ctx, items, llama_dir);
    }

    /// 把后台扫描好的模型列表批量入库（「添加模型」「导入文件夹」和全局拖拽共用）。
    /// 多个一起导入时只入库、不自动调优——调优一次要 1~3 分钟，串着跑界面会像卡死。
    pub(crate) fn add_scanned_models(
        &mut self,
        ctx: &egui::Context,
        items: Vec<ScannedModel>,
        llama_dir: &str,
    ) {
        let prev_models = self.model_store.models.clone();
        let mut added: Vec<(String, String, String, bool, bool)> = Vec::new();
        for item in items {
            let model_path = item.path;
            let raw_name = model_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model");
            let base_name: &str = if let Some(ref dn) = item.display_name {
                dn.as_str()
            } else if raw_name.len() > 7
                && raw_name.is_char_boundary(raw_name.len() - 7)
                && raw_name[raw_name.len() - 7..].eq_ignore_ascii_case(".strata")
            {
                &raw_name[..raw_name.len() - 7]
            } else if raw_name.len() > 5
                && raw_name.is_char_boundary(raw_name.len() - 5)
                && raw_name[raw_name.len() - 5..].eq_ignore_ascii_case(".gguf")
            {
                &raw_name[..raw_name.len() - 5]
            } else {
                raw_name
            };
            let path_str = model_path.display().to_string();
            // 同一个文件拖两次不要变成两条（大小写与分隔符归一化比较）
            if self
                .model_store
                .models
                .iter()
                .any(|m| same_model_path(&m.path, &path_str))
            {
                continue;
            }
            // 不同路径但重名的模型文件自动加序号后缀（不区分 ASCII 大小写，防止 upsert 静默覆盖已调优模型）
            let mut name = base_name.to_string();
            if self
                .model_store
                .models
                .iter()
                .any(|m| m.name.eq_ignore_ascii_case(&name))
            {
                let mut n = 2usize;
                loop {
                    let cand = format!("{} ({})", base_name, n);
                    if !self
                        .model_store
                        .models
                        .iter()
                        .any(|m| m.name.eq_ignore_ascii_case(&cand))
                    {
                        name = cand;
                        break;
                    }
                    n += 1;
                }
            }
            let is_strata_ext = script::is_strata_file(&path_str);
            let is_strata = is_strata_ext
                || (!item.arch.is_empty() && script::engine_for_arch(&item.arch) == "strata");
            let router_port_eff = if self.config.router_enabled {
                let rp = script::normalize_port_token(&self.config.router_port);
                if rp.is_empty() {
                    "8000".to_string()
                } else {
                    rp
                }
            } else {
                String::new()
            };
            let lan_chat = script::normalize_port_token(&self.config.lan_port_chat);
            let lan_strata = script::normalize_port_token(&self.config.lan_port_strata);
            let lan_draw = script::normalize_port_token(&self.config.lan_port_draw);
            // 端口自动避开已占用的（Strata 从 8192 起，llama.cpp 从 8092 起，同时避开留空默认端口、运行覆盖端口、脚本与局域网/路由端口）
            let mut port = if is_strata { 8192u16 } else { 8092u16 };
            while port < u16::MAX {
                let ps = port.to_string();
                let taken = self.model_store.models.iter().any(|m| {
                    let mp_norm = script::normalize_port_token(&m.port);
                    let mp = if mp_norm.is_empty() {
                        script::model_default_port(m)
                    } else {
                        mp_norm.as_str()
                    };
                    mp == ps
                        || script::port_override_for(&format!("m:{}", m.name))
                            .is_some_and(|ov| script::normalize_port_token(&ov) == ps)
                }) || self.scripts.iter().any(|s| {
                    script::normalize_port_token(&s.port) == ps
                        || script::normalize_port_token(&script::configured_port(s)) == ps
                        || script::port_override_for(&script::script_key(s))
                            .is_some_and(|ov| script::normalize_port_token(&ov) == ps)
                }) || lan_chat == ps
                    || lan_strata == ps
                    || lan_draw == ps
                    || (!router_port_eff.is_empty() && router_port_eff == ps);
                if !taken {
                    break;
                }
                port += 1;
            }
            let mut mmproj = item.mmproj;
            let mtp_enum = {
                let t = item.mtp.trim().to_ascii_lowercase();
                if matches!(t.as_str(), "on" | "off" | "auto") {
                    t
                } else {
                    String::new()
                }
            };
            let mut params = if is_strata {
                model_store::ModelParams {
                    ple_gguf: item.ple_gguf,
                    ngram: item.ngram,
                    mtp: mtp_enum,
                    ..Default::default()
                }
            } else {
                model_store::ModelParams {
                    shard: item.shard,
                    ..Default::default()
                }
            };
            if is_strata {
                if let Some(ref cfg_path) = item.matched_strata_cfg {
                    script::apply_strata_config_to_model(cfg_path, &mut params, &mut mmproj);
                }
            }
            let has_mmproj = !mmproj.is_empty();
            let model = LlamaModel {
                name: name.clone(),
                path: path_str.clone(),
                mmproj,
                port: port.to_string(),
                params,
                tuned: Default::default(),
                note: String::new(),
                engine: String::new(),
                arch: item.arch,
                pinned: false,
                last_used: 0,
                file_size: item.file_size,
                tags: Vec::new(),
                ..Default::default()
            };
            self.model_store.upsert(model);
            added.push((name, path_str, port.to_string(), is_strata, has_mmproj));
        }

        if added.is_empty() {
            self.set_msg(i18n::t("这些模型已经在库里了"), false);
            return;
        }
        let saved_ok = self.save_models();
        if !saved_ok {
            self.model_store.models = prev_models;
            return;
        }
        self.sync_router();
        if added.len() == 1 {
            self.selected = Some(SelectedItem::Model(added[0].0.clone()));
            self.edit_key = None;
            if self.tab == Tab::Settings {
                self.tab = Tab::Detail;
            }
        }

        let vision_n = added.iter().filter(|x| x.4).count();
        if added.len() > 1 || llama_dir.is_empty() || added[0].3 {
            let names: Vec<String> = added
                .iter()
                .take(4)
                .map(|(n, _, p, _, _)| format!("{}(:{})", n, p))
                .collect();
            let mut summary = if added.len() > 4 {
                crate::tf!("{} 等共 {} 个模型", names.join("、"), added.len())
            } else {
                names.join("、")
            };
            if vision_n > 0 {
                summary.push_str(&crate::tf!("（自动关联 {} 个视觉文件）", vision_n));
            }
            self.set_msg(crate::tf!("已添加 {}", summary), false);
            return;
        }

        // 单个 llama.cpp 模型且配置好了 llama.cpp：保持「添加即自动调优」
        if let Some((name, path_str, port, _, has_mm)) = added.into_iter().next() {
            if self.spawn_auto_tune(ctx, llama_dir.to_string(), path_str, name.clone()) {
                let msg = if has_mm {
                    crate::tf!(
                        "已添加 {}（端口 {}，已自动关联视觉文件），正在自动调优（约 1~3 分钟）…",
                        name,
                        port
                    )
                } else {
                    crate::tf!(
                        "已添加 {}（端口 {}），正在自动调优（约 1~3 分钟）…",
                        name,
                        port
                    )
                };
                self.set_msg(msg, false);
            }
        }
    }
}

/// 零磁盘 IO 的路径归一化键（供 UI 每帧统计共享伴随文件使用，避免 `canonicalize` 阻塞界面）。
pub(super) fn fast_path_key(p: &str) -> String {
    let s = p.trim();
    let mut cleaned = crate::script::strip_win_extended_prefix(s).replace('\\', "/");
    let min_len = if cfg!(windows) { 3 } else { 1 };
    while cleaned.len() > min_len && cleaned.ends_with('/') {
        cleaned.pop();
    }
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        cleaned.to_ascii_lowercase()
    } else {
        cleaned
    }
}

/// 内容完全一致的重复伴随文件组（如不同目录下的 mmproj-BF16.gguf 与 mmproj-Qwen4-35B-A3B-BF16.gguf）。
#[derive(Clone, Debug)]
pub(crate) struct DuplicateCompanionGroup {
    pub(crate) kind: &'static str,
    pub(crate) file_size: u64,
    pub(crate) paths: Vec<String>,
    pub(crate) models: Vec<String>,
}

type FileFingerprint = (Vec<u8>, Vec<u8>, Vec<u8>);

/// 读取文件头部 64 KiB + 中部 64 KiB（大于 128 KiB 时）+ 尾部 64 KiB 作为轻量内容指纹（零新增依赖，毫秒级完成），
/// 防止仅头部元数据与尾部填充一致的不同伴随权重文件被误判为重复并删除。
fn file_head_tail_fingerprint(p: &std::path::Path, size: u64) -> Option<FileFingerprint> {
    use std::io::{Read, Seek, SeekFrom};
    const CHUNK: usize = 64 * 1024;
    let mut f = std::fs::File::open(p).ok()?;
    let head_len = size.min(CHUNK as u64) as usize;
    let mut head = vec![0u8; head_len];
    f.read_exact(&mut head).ok()?;
    let mid = if size > (CHUNK as u64) * 2 {
        let mid_off = (size / 2).saturating_sub((CHUNK / 2) as u64);
        f.seek(SeekFrom::Start(mid_off)).ok()?;
        let mut buf = vec![0u8; CHUNK];
        f.read_exact(&mut buf).ok()?;
        buf
    } else {
        Vec::new()
    };
    let tail = if size > CHUNK as u64 {
        f.seek(SeekFrom::Start(size - CHUNK as u64)).ok()?;
        let mut buf = vec![0u8; CHUNK];
        f.read_exact(&mut buf).ok()?;
        buf
    } else {
        Vec::new()
    };
    Some((head, mid, tail))
}

/// 读取文件底层物理标识（用于识别跨目录硬链接，避免把同一物理文件误报为重复副本）。
/// 在 SMB/exFAT/FAT32/FUSE/Dokan 等文件系统上索引号可能恒为 0，此时返回 `None` 以防误合并无关文件。
fn file_identity(p: &std::path::Path, meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        let _ = p;
        use std::os::unix::fs::MetadataExt;
        let ino = meta.ino();
        if ino == 0 {
            return None;
        }
        Some((meta.dev(), ino))
    }
    #[cfg(windows)]
    {
        let _ = meta;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let f = std::fs::File::open(p).ok()?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } != 0 {
            let index = ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64);
            if index == 0 {
                return None;
            }
            Some((info.dwVolumeSerialNumber as u64, index))
        } else {
            None
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (p, meta);
        None
    }
}

/// 流式计算文件完整 SHA-256（确认大小一致且读取期间未变动），防止头中尾采样碰撞误删不同文件。
fn file_full_sha256(p: &std::path::Path, expected_size: u64) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.len() != expected_size {
        return None;
    }
    let mut hasher = crate::ui::panels::file_hash::Sha256Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut read_total = 0u64;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
                read_total = read_total.saturating_add(n as u64);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    if read_total != expected_size {
        return None;
    }
    Some(hasher.finalize_hex())
}

/// 后台检测内容完全一致但路径不同的重复伴随文件组（按文件大小 -> 首中尾 64 KiB 采样 -> 全量 SHA-256 精确匹配，自动合并硬链接）。
pub(crate) fn detect_duplicate_companions(
    entries: Vec<(&'static str, String, String)>,
) -> Vec<DuplicateCompanionGroup> {
    use std::collections::HashMap;
    type UniqueEntry = (&'static str, String, Vec<String>);
    let mut unique: HashMap<String, UniqueEntry> = HashMap::new();
    for (kind, path, model_name) in entries {
        let p = path.trim();
        if p.is_empty() {
            continue;
        }
        let key = normalized_path_key(p);
        let e = unique
            .entry(key)
            .or_insert_with(|| (kind, p.to_string(), Vec::new()));
        if !e.2.iter().any(|n| n == &model_name) {
            e.2.push(model_name);
        }
    }
    let mut by_size: HashMap<u64, Vec<UniqueEntry>> = HashMap::new();
    let mut seen_inode: HashMap<(u64, u64), (u64, usize)> = HashMap::new();
    let mut sorted_unique: Vec<(String, UniqueEntry)> = unique.into_iter().collect();
    sorted_unique.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, item) in sorted_unique {
        let path_ref = std::path::Path::new(&item.1);
        let Ok(meta) = std::fs::metadata(path_ref) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let sz = meta.len();
        if let Some(fid) = file_identity(path_ref, &meta) {
            if let Some(&(prev_sz, idx)) = seen_inode.get(&fid) {
                if let Some(bucket) = by_size.get_mut(&prev_sz) {
                    if let Some(existing) = bucket.get_mut(idx) {
                        for mn in item.2 {
                            if !existing.2.iter().any(|x| x == &mn) {
                                existing.2.push(mn);
                            }
                        }
                    }
                }
                continue;
            }
            let bucket = by_size.entry(sz).or_default();
            let idx = bucket.len();
            bucket.push(item);
            seen_inode.insert(fid, (sz, idx));
        } else {
            by_size.entry(sz).or_default().push(item);
        }
    }
    let mut groups: Vec<DuplicateCompanionGroup> = Vec::new();
    for (size, items) in by_size {
        if items.len() < 2 {
            continue;
        }
        let mut by_fp: HashMap<FileFingerprint, Vec<UniqueEntry>> = HashMap::new();
        for item in items {
            if let Some(fp) = file_head_tail_fingerprint(std::path::Path::new(&item.1), size) {
                by_fp.entry(fp).or_default().push(item);
            }
        }
        for (_, fp_items) in by_fp {
            if fp_items.len() < 2 {
                continue;
            }
            let mut by_sha: HashMap<String, Vec<UniqueEntry>> = HashMap::new();
            for item in fp_items {
                if let Some(sha) = file_full_sha256(std::path::Path::new(&item.1), size) {
                    by_sha.entry(sha).or_default().push(item);
                }
            }
            for (_, mut dup_items) in by_sha {
                if dup_items.len() < 2 {
                    continue;
                }
                dup_items.sort_by(|a, b| {
                    b.2.len()
                        .cmp(&a.2.len())
                        .then_with(|| a.1.len().cmp(&b.1.len()))
                        .then_with(|| a.1.cmp(&b.1))
                });
                let kind = dup_items[0].0;
                let mut paths = Vec::with_capacity(dup_items.len());
                let mut models: Vec<String> = Vec::new();
                for (_, p, ms) in dup_items {
                    paths.push(p);
                    for mn in ms {
                        if !models.iter().any(|x| x == &mn) {
                            models.push(mn);
                        }
                    }
                }
                groups.push(DuplicateCompanionGroup {
                    kind,
                    file_size: size,
                    paths,
                    models,
                });
            }
        }
    }
    groups.sort_by(|a, b| {
        let wa = a.file_size.saturating_mul(a.paths.len().saturating_sub(1) as u64);
        let wb = b.file_size.saturating_mul(b.paths.len().saturating_sub(1) as u64);
        wb.cmp(&wa).then_with(|| a.paths.cmp(&b.paths))
    });
    groups
}

/// 被多个模型共享的伴随文件摘要（视觉 / MTP / DFlash2 / 分片 / PLE / N-gram）。
pub(super) struct SharedCompanion {
    pub(super) kind: &'static str,
    pub(super) path: String,
    pub(super) models: Vec<String>,
}

/// 统计被 2 个及以上模型共享的伴随文件，返回 `(共享列表, 归一化路径 -> 共享模型名列表)`。
pub(super) fn collect_shared_companions(
    models: &[LlamaModel],
    comps_all: &[script::ModelCompanions],
) -> (Vec<SharedCompanion>, std::collections::HashMap<String, Vec<String>>) {
    use std::collections::HashMap;
    let mut groups: HashMap<String, (&'static str, String, Vec<String>)> = HashMap::new();
    let mut record = |kind: &'static str, raw_path: &str, model_name: &str| {
        let p = raw_path.trim();
        if p.is_empty() {
            return;
        }
        let key = fast_path_key(p);
        let entry = groups
            .entry(key)
            .or_insert_with(|| (kind, p.to_string(), Vec::new()));
        if !entry.2.iter().any(|n| n == model_name) {
            entry.2.push(model_name.to_string());
        }
    };
    for (idx, m) in models.iter().enumerate() {
        record(i18n::t("视觉"), &m.mmproj, &m.name);
        record("--shard", &m.params.shard, &m.name);
        record("PLE", &m.params.ple_gguf, &m.name);
        record("N-gram", &m.params.ngram, &m.name);
        for ov_path in m.shard_overrides.values() {
            record(i18n::t("分片"), ov_path, &m.name);
        }
        if let Some(c) = comps_all.get(idx) {
            if let Some(ref p) = c.mtp {
                record("MTP", p, &m.name);
            }
            if let Some(ref p) = c.dflash {
                record("DFlash2", p, &m.name);
            }
            if let Some(ref p) = c.ple_gguf {
                record("PLE", p, &m.name);
            }
            if let Some(ref p) = c.ngram {
                record("N-gram", p, &m.name);
            }
            if let Some(ref p) = c.engram {
                record("Engram", p, &m.name);
            }
            if let Some(ref p) = c.tokenizer {
                record("Tokenizer", p, &m.name);
            }
        }
    }
    let mut list: Vec<SharedCompanion> = Vec::new();
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for (key, (kind, path, names)) in groups {
        if names.len() >= 2 {
            map.insert(key, names.clone());
            list.push(SharedCompanion {
                kind,
                path,
                models: names,
            });
        }
    }
    list.sort_by(|a, b| b.models.len().cmp(&a.models.len()).then_with(|| a.path.cmp(&b.path)));
    (list, map)
}

/// 重扫单个模型同目录及常用模型目录子文件夹中的视觉与伴随权重（mmproj / --shard / --ple-gguf / --ngram），
/// 同时清理失效的手动分片覆盖以恢复自动识别；返回 `(新关联视觉数, 清理失效引用数, 新关联伴随文件数)`。
pub(super) fn rescan_model_companions(entry: &mut LlamaModel) -> (usize, usize, usize) {
    rescan_model_companions_in_dirs(entry, &script::global_model_dirs())
}

/// 同 `rescan_model_companions`，显式指定跨子目录扫描根列表 `extra_dirs`。
pub(super) fn rescan_model_companions_in_dirs(
    entry: &mut LlamaModel,
    extra_dirs: &[String],
) -> (usize, usize, usize) {
    let mut linked = 0usize;
    let mut cleared = 0usize;
    let mut comp_linked = 0usize;
    let prev_overrides_len = entry.shard_overrides.len();
    entry.shard_overrides.retain(|idx, path| {
        let p = path.trim();
        let ok = *idx >= 2 && !p.is_empty() && std::path::Path::new(p).is_file();
        if !ok && !p.is_empty() {
            invalidate_file_exists_cache(p);
        }
        ok
    });
    if entry.shard_overrides.len() < prev_overrides_len {
        cleared += prev_overrides_len - entry.shard_overrides.len();
        invalidate_resolved_shards_cache(&entry.path);
    }

    let mm_missing = !entry.mmproj.trim().is_empty()
        && !std::path::Path::new(entry.mmproj.trim()).is_file();
    if entry.mmproj.trim().is_empty() || mm_missing {
        if let Some(found) = script::find_mmproj_in_dirs(&entry.path, extra_dirs) {
            invalidate_file_exists_cache(&entry.mmproj);
            invalidate_file_exists_cache(&found);
            entry.mmproj = found;
            linked += 1;
        } else if mm_missing {
            invalidate_file_exists_cache(&entry.mmproj);
            entry.mmproj.clear();
            cleared += 1;
        }
    }
    let is_strata = script::resolve_engine(entry) == "strata";
    let comps = script::find_model_companions_in_dirs(&entry.path, extra_dirs);
    if is_strata {
        let ple_missing = !entry.params.ple_gguf.trim().is_empty()
            && !std::path::Path::new(entry.params.ple_gguf.trim()).is_file();
        if entry.params.ple_gguf.trim().is_empty() || ple_missing {
            if let Some(v) = comps.ple_gguf {
                invalidate_file_exists_cache(&entry.params.ple_gguf);
                invalidate_file_exists_cache(&v);
                entry.params.ple_gguf = v;
                comp_linked += 1;
            } else if ple_missing {
                invalidate_file_exists_cache(&entry.params.ple_gguf);
                entry.params.ple_gguf.clear();
                cleared += 1;
            }
        }
        let ng_missing = !entry.params.ngram.trim().is_empty()
            && !std::path::Path::new(entry.params.ngram.trim()).is_file();
        if entry.params.ngram.trim().is_empty() || ng_missing {
            if let Some(v) = comps.ngram {
                invalidate_file_exists_cache(&entry.params.ngram);
                invalidate_file_exists_cache(&v);
                entry.params.ngram = v;
                comp_linked += 1;
            } else if ng_missing {
                invalidate_file_exists_cache(&entry.params.ngram);
                entry.params.ngram.clear();
                cleared += 1;
            }
        }
        // ModelParams.mtp 是开关枚举（"on" | "off" | "auto"），绝不写入 comps.mtp 路径
        let mtp_cur = entry.params.mtp.trim();
        if !mtp_cur.is_empty()
            && !matches!(mtp_cur.to_ascii_lowercase().as_str(), "auto" | "on" | "off")
        {
            invalidate_file_exists_cache(&entry.params.mtp);
            entry.params.mtp.clear();
            cleared += 1;
        }
    } else {
        let sh_missing = !entry.params.shard.trim().is_empty()
            && !std::path::Path::new(entry.params.shard.trim()).is_file();
        if entry.params.shard.trim().is_empty() || sh_missing {
            let pick = comps.ngram.or_else(|| {
                let p = std::path::Path::new(entry.path.trim());
                if check_gguf_shards(p).is_some_and(|st| st.total == 2 && !st.missing.is_empty()) {
                    comps.ple_gguf
                } else {
                    None
                }
            });
            if let Some(v) = pick {
                invalidate_file_exists_cache(&entry.params.shard);
                invalidate_file_exists_cache(&v);
                entry.params.shard = v;
                comp_linked += 1;
            } else if sh_missing {
                invalidate_file_exists_cache(&entry.params.shard);
                entry.params.shard.clear();
                cleared += 1;
            }
        }
    }
    if (linked > 0 || cleared > 0 || comp_linked > 0)
        && (entry.llama_profile.is_some() || entry.strata_profile.is_some())
    {
        entry.sync_active_profile();
    }
    (linked, cleared, comp_linked)
}

#[cfg(test)]
mod scanner_regression_tests {
    use super::*;

    #[test]
    fn test_is_secondary_gguf_shard_handles_underscores_and_hyphens() {
        assert!(!is_secondary_gguf_shard(std::path::Path::new("Foo-00001-of-00004.gguf")));
        assert!(is_secondary_gguf_shard(std::path::Path::new("Foo-00002-of-00004.gguf")));
        assert!(!is_secondary_gguf_shard(std::path::Path::new("Foo_00001_of_00004.gguf")));
        assert!(is_secondary_gguf_shard(std::path::Path::new("Foo_00002_of_00004.gguf")));
    }

    #[test]
    fn test_scanner_does_not_assign_mtp_path_into_params() {
        let root = std::env::temp_dir().join(format!(
            "ai_launcher_scanner_mtp_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let mtp_dir = root.join("mtp");
        std::fs::create_dir_all(&mtp_dir).unwrap();
        let model_path = root.join("qwen4.strata");
        std::fs::write(&model_path, b"dummy strata").unwrap();
        std::fs::write(mtp_dir.join("mtp.bin"), b"dummy mtp").unwrap();

        let extra_dirs = vec![root.display().to_string()];
        let scanned = probe_scanned_model_in_dirs(model_path.clone(), &extra_dirs);
        assert!(
            scanned.mtp.is_empty(),
            "probe_scanned_model_in_dirs 不应把 MTP 路径写入 ScannedModel.mtp，实际得到: {}",
            scanned.mtp
        );

        let mut model = LlamaModel {
            name: "MtpTest".into(),
            path: model_path.display().to_string(),
            engine: "strata".into(),
            ..Default::default()
        };
        rescan_model_companions_in_dirs(&mut model, &extra_dirs);
        assert!(
            model.params.mtp.is_empty(),
            "rescan_model_companions_in_dirs 不应把 MTP 路径写入 params.mtp，实际得到: {}",
            model.params.mtp
        );

        model.params.mtp = "auto".into();
        rescan_model_companions_in_dirs(&mut model, &extra_dirs);
        assert_eq!(model.params.mtp, "auto", "合法的 mtp=auto 必须保留");

        model.params.mtp = mtp_dir.display().to_string();
        let (_, cleared, _) = rescan_model_companions_in_dirs(&mut model, &extra_dirs);
        assert!(model.params.mtp.is_empty(), "历史误写入的 MTP 路径应被清空");
        assert!(cleared >= 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_detect_duplicate_companions_verifies_full_sha256() {
        let root = std::env::temp_dir().join(format!(
            "ai_launcher_dup_comp_sha256_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let size = 512 * 1024;
        let data_a = vec![0x33u8; size];
        let mut data_b = data_a.clone();
        // 位于头部 64 KiB 与中部 64 KiB 采样区间之外的字节差异
        data_b[96 * 1024] = 0x99;

        let fa = root.join("mmproj-a.gguf");
        let fb = root.join("mmproj-b.gguf");
        let fc = root.join("mmproj-a-copy.gguf");
        std::fs::write(&fa, &data_a).unwrap();
        std::fs::write(&fb, &data_b).unwrap();
        std::fs::write(&fc, &data_a).unwrap();

        // 头/中/尾完全一致但内部 1 字节不同的两文件绝不能被归为重复组
        let diff_groups = detect_duplicate_companions(vec![
            ("视觉", fa.display().to_string(), "M1".to_string()),
            ("视觉", fb.display().to_string(), "M2".to_string()),
        ]);
        assert!(
            diff_groups.is_empty(),
            "头/中/尾相同但内部字节不同的文件不应被判定为重复: {diff_groups:?}"
        );

        // 加入真正相同的第三份副本后，应仅将 fa 与 fc 分为 1 组，排除 fb
        let mixed_groups = detect_duplicate_companions(vec![
            ("视觉", fa.display().to_string(), "M1".to_string()),
            ("视觉", fb.display().to_string(), "M2".to_string()),
            ("视觉", fc.display().to_string(), "M3".to_string()),
        ]);
        assert_eq!(mixed_groups.len(), 1);
        assert_eq!(mixed_groups[0].paths.len(), 2);
        assert!(!mixed_groups[0].paths.iter().any(|p| p.contains("mmproj-b")));

        let _ = std::fs::remove_dir_all(&root);
    }
}

