//! 引擎（llama.cpp / Strata）的检查更新、下载与安装。
//!
//! Windows 通过 PowerShell 下载安装；macOS/Linux 的 Strata 通过官方 `install.sh` 自动安装，
//! 进度统一经 `appdata_dir()/engine-job.json` 回传，界面轮询读取。

use std::path::PathBuf;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 后台任务的状态，字段与 json 一一对应。
#[derive(Clone, Debug, Default)]
pub struct Job {
    pub running: bool,
    pub kind: String,
    pub phase: String,
    pub pct: f32,
    pub detail: String,
    pub done: bool,
    pub ok: bool,
    pub version: String,
    pub new_path: String,
}

/// 如果 `exe` 位于 macOS `.app` 包内部（`<dir>/<Name>.app/Contents/MacOS/<bin>`），
/// 返回 `.app` 包本身的路径（`<dir>/<Name>.app`）；否则返回 `None`。
pub fn macos_app_bundle_root(exe: &std::path::Path) -> Option<PathBuf> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let app_dir = contents_dir.parent()?;
    if app_dir.extension().and_then(|e| e.to_str()) == Some("app") {
        Some(app_dir.to_path_buf())
    } else {
        None
    }
}

pub fn appdata_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(base).join("ai-launcher")
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("ai-launcher")
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("ai-launcher");
            }
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".local").join("share").join("ai-launcher")
    }
}

/// 程序自己所在的目录（引擎默认装到这里的子目录）。
/// 若运行在 macOS `.app` 包内部，不向包内写入数据：旁边已有便携 `scripts/` 则用包所在目录，否则落到 Application Support。
pub fn exe_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(app_bundle) = macos_app_bundle_root(&exe) {
            if let Some(parent) = app_bundle.parent() {
                if parent.join("scripts").is_dir() {
                    return parent.to_path_buf();
                }
            }
            return appdata_dir();
        }
        if let Some(d) = exe.parent() {
            return d.to_path_buf();
        }
    }
    PathBuf::from(".")
}

pub fn llama_root() -> PathBuf {
    exe_dir().join("llamacpp")
}

pub fn strata_root() -> PathBuf {
    exe_dir().join("strata")
}

pub fn job_file() -> PathBuf {
    appdata_dir().join("engine-job.json")
}

/// 读回进度；文件不存在时返回默认值，若文件正被写入导致短暂解析失败则保留 `prev`。
pub fn read_job() -> Job {
    read_job_checked(&Job::default())
}

static ENGINE_JOB_STARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn read_job_checked(prev: &Job) -> Job {
    let path = job_file();
    let raw = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Job::default(),
        Err(_) => return prev.clone(),
    };
    let text = String::from_utf8_lossy(&raw);
    let clean = text.trim_start_matches('\u{FEFF}');
    let Ok(v) = serde_json::from_str::<serde_json::Value>(clean) else {
        return prev.clone();
    };
    let mut running = v["running"].as_bool().unwrap_or(false);
    // 若 PowerShell 中途异常退出导致 running 永久卡在 true，超过 180 秒无进度更新即判定已失活
    if running {
        if let Ok(meta) = std::fs::metadata(&path) {
            if let Ok(mtime) = meta.modified() {
                // mtime 位于未来（时钟回拨/复制时间戳）时 elapsed() 返回 Err：
                // 容忍 ≤5 秒的时钟/文件系统微幅抖动，避免刚写入的任务被误判失活；超出则视为失活
                let stale = match mtime.elapsed() {
                    Ok(age) => age > std::time::Duration::from_secs(180),
                    Err(e) => e.duration() > std::time::Duration::from_secs(5),
                };
                if stale {
                    running = false;
                }
            }
        }
    }
    Job {
        running,
        kind: v["kind"].as_str().unwrap_or("").to_string(),
        phase: v["phase"].as_str().unwrap_or("").to_string(),
        pct: v["pct"].as_f64().filter(|x| x.is_finite()).unwrap_or(0.0).clamp(0.0, 100.0) as f32,
        detail: v["detail"].as_str().unwrap_or("").to_string(),
        done: v["done"].as_bool().unwrap_or(false),
        ok: v["ok"].as_bool().unwrap_or(false),
        version: v["version"].as_str().unwrap_or("").to_string(),
        new_path: v["new_path"].as_str().unwrap_or("").to_string(),
    }
}

pub fn clear_job() {
    let _ = std::fs::remove_file(job_file());
}

#[cfg(any(target_os = "windows", test))]
fn ps_quote(p: &str) -> String {
    format!("'{}'", p.replace('\'', "''"))
}

/// 自动更新保留的 llama.cpp 最大历史槽位数（`latest` + `prev-1` + `prev-2`）。
pub const MAX_LLAMA_VERSIONS: usize = 3;
pub const LLAMA_LATEST_DIR: &str = "latest";
pub const LLAMA_PREV_DIRS: [&str; 2] = ["prev-1", "prev-2"];
pub const LLAMA_VERSION_FILE: &str = "version.txt";

/// 已安装在 `llamacpp/` 目录下的单个 llama.cpp 版本条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlamaInstalledVersion {
    /// 槽位名（`latest` / `prev-1` / `prev-2`）或旧版 `llama-b*` 目录名
    pub slot_name: String,
    /// 版本标签（优先读 `version.txt`，回落从目录名提取 `b<数字>`）
    pub tag: String,
    /// 实际引擎目录路径（含 `llama-server` 时为其所在目录）
    pub path: PathBuf,
    /// 占用磁盘字节数
    pub size_bytes: u64,
    /// 是否为旧版 `llama-b*` 命名目录
    pub is_legacy: bool,
}

fn dir_size_bounded(dir: &std::path::Path, depth: u8) -> u64 {
    if depth == 0 {
        return 0;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total: u64 = 0;
    for entry in rd.flatten() {
        let Ok(meta) = entry.path().symlink_metadata() else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() {
            total = total.saturating_add(dir_size_bounded(&entry.path(), depth - 1));
        }
    }
    total
}

/// 读取目录下的 `version.txt` 第一行非空版本号；没有则返回 None。
fn read_version_txt(dir: &std::path::Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join(LLAMA_VERSION_FILE)).ok()?;
    let line = raw
        .trim_start_matches('\u{FEFF}')
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())?
        .to_string();
    Some(line)
}

fn extract_b_tag(name: &str) -> Option<String> {
    // 抓第一段独立词边界上的 b<数字>（首尾边界均须为非字母数字，避免把 sub1 / lib2 / 十六进制哈希 b4f9a2 误判为版本号）
    let bytes: Vec<char> = name.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        let boundary_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if boundary_ok
            && matches!(bytes[i], 'b' | 'B')
            && i + 1 < bytes.len()
            && bytes[i + 1].is_ascii_digit()
        {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let end_ok = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            if end_ok {
                let digits: String = bytes[i + 1..j].iter().collect();
                return Some(format!("b{}", digits));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    None
}

/// llama.cpp 当前目录的版本标签：优先读取目录（及最多两级父目录）内 `version.txt`，
/// 否则从目录名（同样向上回溯最多 3 级以兼容 `.../llama-b12833.../build/bin`）提取 `b<数字>`。
pub fn llama_tag_of(dir: &str) -> String {
    let t = dir.trim();
    if t.is_empty() {
        return String::new();
    }
    let p = std::path::Path::new(t);
    let mut cur = Some(p);
    for _ in 0..3 {
        let Some(dir) = cur else { break };
        if let Some(v) = read_version_txt(dir) {
            return v;
        }
        cur = dir.parent();
    }
    let mut cur = Some(p);
    for _ in 0..3 {
        let Some(dir) = cur else { break };
        if let Some(name) = dir.file_name().map(|s| s.to_string_lossy()) {
            if let Some(tag) = extract_b_tag(&name) {
                return tag;
            }
        }
        cur = dir.parent();
    }
    String::new()
}

/// 带 5 秒内存缓存的 `llama_tag_of`，供设置页每帧展示而不触发同步读盘。
pub fn llama_tag_of_cached(dir: &str) -> String {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = dir.trim();
    if key.is_empty() {
        return String::new();
    }
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, tag)) = g.get(key) {
            if now.duration_since(*at) < Duration::from_secs(5) {
                return tag.clone();
            }
        }
    }
    let tag = llama_tag_of(key);
    {
        let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 64 {
            g.clear();
        }
        g.insert(key.to_string(), (now, tag.clone()));
    }
    tag
}

/// 检查指定目录集合中是否存在某一前缀/后缀模式的 DLL（大小写不敏感）。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn has_dll_matching(dirs: &[&std::path::Path], prefix: &str, suffix: &str) -> bool {
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else {
            continue;
        };
        for entry in rd.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_ascii_lowercase) else {
                continue;
            };
            if name.starts_with(prefix) && name.ends_with(suffix) && entry.path().is_file() {
                return true;
            }
        }
    }
    false
}

/// 检查给定 llama.cpp 目录是否具备所需的 CUDA 运行库 DLL。
/// 非 CUDA 构建（无 `ggml-cuda.dll`）视为已就绪；存在 `ggml-cuda.dll` 时，
/// 需要本目录或额外搜索目录（如 `CUDA_PATH\bin` / `PATH`）中同时具备
/// `cudart64_*.dll`、`cublas64_*.dll` 与 `cublasLt64_*.dll`，否则运行时会退回纯 CPU。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn llama_dir_cuda_runtime_ok_in(
    dir: &std::path::Path,
    extra_search_dirs: &[PathBuf],
) -> bool {
    if !dir.join("ggml-cuda.dll").is_file() {
        return true;
    }
    let mut dirs: Vec<&std::path::Path> = Vec::with_capacity(1 + extra_search_dirs.len());
    dirs.push(dir);
    for d in extra_search_dirs {
        dirs.push(d.as_path());
    }
    has_dll_matching(&dirs, "cudart64_", ".dll")
        && has_dll_matching(&dirs, "cublas64_", ".dll")
        && has_dll_matching(&dirs, "cublaslt64_", ".dll")
}

/// Windows 检查当前配置/解析后的 llama.cpp 目录是否缺少 CUDA 运行库 DLL（带 5 秒缓存）。
pub fn llama_cuda_runtime_ok_cached(dir: &str) -> bool {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dir;
        true
    }
    #[cfg(target_os = "windows")]
    {
        use std::collections::HashMap;
        use std::sync::{Mutex, OnceLock};
        use std::time::{Duration, Instant};
        let key = dir.trim();
        if key.is_empty() {
            return true;
        }
        static CACHE: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
        let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let now = Instant::now();
        {
            let g = cell.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, ok)) = g.get(key) {
                if now.duration_since(*at) < Duration::from_secs(5) {
                    return *ok;
                }
            }
        }
        let resolved = crate::script::resolve_llama_dir(key);
        let ok = if resolved.is_empty() {
            true
        } else {
            let mut extra: Vec<PathBuf> = Vec::new();
            if let Ok(cp) = std::env::var("CUDA_PATH") {
                let cp = cp.trim();
                if !cp.is_empty() {
                    let bin = PathBuf::from(cp).join("bin");
                    let x64 = bin.join("x64");
                    if x64.is_dir() {
                        extra.push(x64);
                    }
                    if bin.is_dir() {
                        extra.push(bin);
                    }
                }
            }
            if let Ok(path_env) = std::env::var("PATH") {
                for seg in std::env::split_paths(&path_env) {
                    if seg.is_dir() {
                        extra.push(seg);
                    }
                }
            }
            llama_dir_cuda_runtime_ok_in(std::path::Path::new(&resolved), &extra)
        };
        {
            let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
            if g.len() > 64 {
                g.clear();
            }
            g.insert(key.to_string(), (now, ok));
        }
        ok
    }
}

/// 扫描指定根目录（如 `llamacpp/`）下所有已保存的 llama.cpp 版本（固定槽位优先，兼容旧版目录）。
pub fn list_llama_versions_in(root: &std::path::Path) -> Vec<LlamaInstalledVersion> {
    let mut out = Vec::new();
    if !root.is_dir() {
        return out;
    }
    let push_slot = |dir: PathBuf, slot_name: String, is_legacy: bool, out: &mut Vec<LlamaInstalledVersion>| {
        let resolved = crate::script::resolve_llama_dir(&dir.to_string_lossy());
        if resolved.is_empty() {
            return;
        }
        let resolved_p = PathBuf::from(&resolved);
        let mut tag = llama_tag_of(&resolved);
        if tag.is_empty() {
            tag = llama_tag_of(&dir.to_string_lossy());
        }
        let size_bytes = dir_size_bounded(&dir, 4);
        out.push(LlamaInstalledVersion {
            slot_name,
            tag,
            path: resolved_p,
            size_bytes,
            is_legacy,
        });
    };

    for slot in [LLAMA_LATEST_DIR, LLAMA_PREV_DIRS[0], LLAMA_PREV_DIRS[1]] {
        let p = root.join(slot);
        if p.symlink_metadata().is_ok_and(|m| m.file_type().is_dir()) {
            push_slot(p, slot.to_string(), false, &mut out);
        }
    }

    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    let mut legacy_dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            if !p.symlink_metadata().is_ok_and(|m| m.file_type().is_dir()) {
                return false;
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            !matches!(
                name.as_str(),
                "latest" | "prev-1" | "prev-2" | "downloads" | "_rot_latest" | "latest.old"
            ) && !name.starts_with("_tmp-")
                && !name.ends_with(".old")
        })
        .collect();
    legacy_dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    for p in legacy_dirs {
        let slot_name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        push_slot(p, slot_name, true, &mut out);
    }
    out
}

/// 扫描程序默认 `llamacpp/` 目录下已保存的 llama.cpp 版本列表。
pub fn list_llama_versions() -> Vec<LlamaInstalledVersion> {
    list_llama_versions_in(&llama_root())
}

/// 安全删除 `root`（`llamacpp/`）下的某个版本目录（禁止删除 `downloads` 或越界路径）。
pub fn delete_llama_version_in(root: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    let target_meta = std::fs::symlink_metadata(target)
        .map_err(|e| crate::tf!("目标版本目录不存在：{}", e))?;
    if target_meta.file_type().is_symlink() || !target_meta.is_dir() {
        return Err(crate::i18n::t("目标不是有效目录").to_string());
    }
    let canon_root = std::fs::canonicalize(root)
        .map_err(|e| crate::tf!("无法访问引擎目录：{}", e))?;
    // target 可能指向子目录（如 build/bin），往上回溯到 root 的直接子目录再删整个版本包
    let canon_target = std::fs::canonicalize(target)
        .map_err(|e| crate::tf!("目标版本目录不存在：{}", e))?;
    let rel = canon_target
        .strip_prefix(&canon_root)
        .map_err(|_| crate::i18n::t("拒绝删除：目标不在 llamacpp 管理目录内").to_string())?;
    let Some(first_comp) = rel.components().next() else {
        return Err(crate::i18n::t("拒绝删除引擎根目录本身").to_string());
    };
    let slot_dir = root.join(first_comp.as_os_str());
    let slot_name = first_comp
        .as_os_str()
        .to_string_lossy()
        .to_ascii_lowercase();
    if slot_name == "downloads" || slot_name.is_empty() {
        return Err(crate::i18n::t("拒绝删除 downloads 缓存目录").to_string());
    }
    let meta = std::fs::symlink_metadata(&slot_dir)
        .map_err(|e| crate::tf!("读取版本目录失败：{}", e))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(crate::i18n::t("目标不是有效目录").to_string());
    }
    std::fs::remove_dir_all(&slot_dir)
        .map_err(|e| crate::tf!("删除失败（请先停止占用该引擎的模型）：{}", e))
}

/// 删除程序 `llamacpp/` 目录下的指定版本。
pub fn delete_llama_version(target: &std::path::Path) -> Result<(), String> {
    delete_llama_version_in(&llama_root(), target)
}

/// 将新解压出的引擎目录装入 `root/latest` 并轮转最多 3 份历史版本（`latest` → `prev-1` → `prev-2`）。
#[cfg(test)]
pub(crate) fn rotate_llama_install_dir(
    root: &std::path::Path,
    src_dir: &std::path::Path,
    tag: &str,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    let dst = root.join(LLAMA_LATEST_DIR);
    let prev1 = root.join(LLAMA_PREV_DIRS[0]);
    let prev2 = root.join(LLAMA_PREV_DIRS[1]);
    let bak = root.join("latest.old");
    let rot_tmp = root.join("_rot_latest");
    let _ = std::fs::remove_dir_all(&bak);
    let _ = std::fs::remove_dir_all(&rot_tmp);

    let old_tag = read_version_txt(&dst).unwrap_or_default();
    let same_tag = !old_tag.is_empty() && old_tag == tag.trim();
    if same_tag && dst.is_dir() {
        std::fs::rename(&dst, &bak)?;
        if let Err(e) = std::fs::rename(src_dir, &dst) {
            let _ = std::fs::rename(&bak, &dst);
            return Err(e);
        }
        let _ = std::fs::write(dst.join(LLAMA_VERSION_FILE), tag.trim().as_bytes());
        let _ = std::fs::remove_dir_all(&bak);
    } else {
        let had_latest = dst.is_dir();
        if had_latest {
            std::fs::rename(&dst, &rot_tmp)?;
        }
        if let Err(e) = std::fs::rename(src_dir, &dst) {
            if had_latest {
                let _ = std::fs::rename(&rot_tmp, &dst);
            }
            return Err(e);
        }
        let _ = std::fs::write(dst.join(LLAMA_VERSION_FILE), tag.trim().as_bytes());
        if had_latest && rot_tmp.is_dir() {
            if prev1.is_dir() {
                let _ = std::fs::remove_dir_all(&prev2);
                let _ = std::fs::rename(&prev1, &prev2);
            }
            let _ = std::fs::rename(&rot_tmp, &prev1);
        }
    }
    Ok(dst)
}

#[cfg(target_os = "windows")]
fn write_script(name: &str, body: &str) -> std::io::Result<PathBuf> {
    let dir = appdata_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    // PowerShell 5.1 读无 BOM 的 UTF-8 会把中文弄乱，带 BOM 最稳
    let mut bytes = Vec::with_capacity(body.len() + 3);
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(body.as_bytes());
    std::fs::write(&path, bytes)?;
    Ok(path)
}

fn proxy_store() -> &'static std::sync::Mutex<String> {
    static STORE: std::sync::OnceLock<std::sync::Mutex<String>> = std::sync::OnceLock::new();
    STORE.get_or_init(|| std::sync::Mutex::new(String::new()))
}

pub(crate) fn current_proxy() -> String {
    proxy_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn github_token_store() -> &'static std::sync::Mutex<String> {
    static STORE: std::sync::OnceLock<std::sync::Mutex<String>> = std::sync::OnceLock::new();
    STORE.get_or_init(|| std::sync::Mutex::new(String::new()))
}

/// 设置 GitHub API Token：保存在进程内互斥锁中，启动下载子进程时经环境变量传入。
pub fn set_github_token(t: &str) {
    let v: String = t
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    let mut g = github_token_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    g.clear();
    g.push_str(&v);
}

fn current_github_token() -> String {
    github_token_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

#[cfg(target_os = "windows")]
fn run_hidden(script: &PathBuf) -> std::io::Result<()> {
    let mut cmd = Command::new(crate::proc::sys_tool("powershell"));
    cmd.arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-ExecutionPolicy")
        .arg("Bypass")
        .arg("-File")
        .arg(script);
    let proxy = current_proxy();
    if proxy.is_empty() {
        cmd.env_remove("AI_LAUNCHER_PROXY")
            .env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .env_remove("HTTPS_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("http_proxy")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy");
    } else {
        cmd.env("AI_LAUNCHER_PROXY", proxy)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy");
    }
    let gh_token = current_github_token();
    if gh_token.is_empty() {
        cmd.env_remove("AI_LAUNCHER_GH_TOKEN");
    } else {
        cmd.env("AI_LAUNCHER_GH_TOKEN", gh_token);
    }
    cmd.creation_flags(CREATE_NO_WINDOW);
    // 不阻塞当前线程：后台运行并由跨平台 helper 回收
    crate::proc::spawn_and_reap(&mut cmd)?;
    Ok(())
}

#[cfg(any(target_os = "windows", test))]
fn progress_fn(kind: &str) -> String {
    format!(
        r#"
function SetProg([string]$phase, [double]$pct, [string]$detail, [bool]$done, [bool]$ok, [string]$ver, [string]$np) {{
  $o = [ordered]@{{
    running = (-not $done); kind = '{kind}'; phase = $phase; pct = $pct
    detail = $detail; done = $done; ok = $ok; version = $ver; new_path = $np
  }}
  $json = $o | ConvertTo-Json -Compress
  $tmp = $prog + '.' + $PID + '.tmp'
  for ($try = 0; $try -lt 4; $try++) {{
    try {{
      [IO.File]::WriteAllText($tmp, $json, (New-Object System.Text.UTF8Encoding($false)))
      Move-Item -LiteralPath $tmp -Destination $prog -Force
      break
    }} catch {{
      Start-Sleep -Milliseconds 30
    }}
  }}
}}
"#
    )
}

/// 设置下载代理：保存在进程内互斥锁中，启动下载子进程时经 `.env("AI_LAUNCHER_PROXY", ...)` 传入，
/// 避免多线程运行期调用 `std::env::set_var` 触发数据竞争。留空则直连。
pub fn set_proxy(p: &str) {
    let v: String = p.trim().chars().filter(|c| !c.is_control()).collect();
    let mut g = proxy_store().lock().unwrap_or_else(|e| e.into_inner());
    g.clear();
    g.push_str(&v);
}

/// Windows PowerShell 下载代理与 URL/ZIP 安全校验辅助函数。
#[cfg(any(target_os = "windows", test))]
fn ps_net_helpers() -> &'static str {
    r#"
$AllowedDownloadHosts = @(
  'github.com',
  'objects.githubusercontent.com',
  'api.github.com',
  'release-assets.githubusercontent.com'
)
function Test-AllowedDownloadUrl([string]$url) {
  if ([string]::IsNullOrWhiteSpace($url)) { return $false }
  if ($url -match '[\s\x00-\x1f\x7f]') { return $false }
  try {
    $u = [Uri]$url
    if (-not $u.IsAbsoluteUri) { return $false }
    if ($u.Scheme -ne 'https') { return $false }
    if (-not [string]::IsNullOrEmpty($u.UserInfo)) { return $false }
    if ($u.Port -ne 443) { return $false }
    $h = $u.Host.ToLowerInvariant()
    return ($AllowedDownloadHosts -contains $h)
  } catch {
    return $false
  }
}
function Clear-InheritedProxyEnv {
  foreach ($k in @('HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','NO_PROXY','http_proxy','https_proxy','all_proxy','no_proxy')) {
    Remove-Item -Path ('Env:' + $k) -ErrorAction SilentlyContinue
  }
}
function Parse-LauncherProxy([string]$raw) {
  if ($raw -match '^socks5h?://') {
    throw 'Windows 暂不支持 SOCKS5 下载代理，请改用 http:// 或 https://'
  }
  $u = [Uri]$raw
  $user = ''
  $pass = ''
  $hasCred = $false
  if (-not [string]::IsNullOrEmpty($u.UserInfo)) {
    $hasCred = $true
    $idx = $u.UserInfo.IndexOf(':')
    if ($idx -ge 0) {
      $user = [Uri]::UnescapeDataString($u.UserInfo.Substring(0, $idx))
      $pass = [Uri]::UnescapeDataString($u.UserInfo.Substring($idx + 1))
    } else {
      $user = [Uri]::UnescapeDataString($u.UserInfo)
    }
  }
  $ub = New-Object System.UriBuilder($u)
  $ub.UserName = ''
  $ub.Password = ''
  return @{ Uri = $ub.Uri; HasCred = $hasCred; User = $user; Pass = $pass }
}
function New-LauncherWebProxy([string]$raw) {
  $info = Parse-LauncherProxy $raw
  $wp = New-Object System.Net.WebProxy($info.Uri, $true)
  if ($info.HasCred) {
    $wp.Credentials = New-Object System.Net.NetworkCredential($info.User, $info.Pass)
  }
  return $wp
}
function Get-RestProxyParams {
  $ht = @{}
  if ($env:AI_LAUNCHER_PROXY) {
    $info = Parse-LauncherProxy $env:AI_LAUNCHER_PROXY
    $ht['Proxy'] = $info.Uri
    if ($info.HasCred) {
      $sec = if ($info.Pass.Length -gt 0) { ConvertTo-SecureString -String $info.Pass -AsPlainText -Force } else { New-Object System.Security.SecureString }
      $ht['ProxyCredential'] = New-Object System.Management.Automation.PSCredential($info.User, $sec)
    }
  } else {
    [System.Net.WebRequest]::DefaultWebProxy = $null
  }
  return $ht
}
function Test-ZipEntriesSafe([string]$zipPath) {
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $za = [IO.Compression.ZipFile]::OpenRead($zipPath)
  try {
    foreach ($e in $za.Entries) {
      $n = [string]$e.FullName
      if ([string]::IsNullOrEmpty($n)) { continue }
      if ($n.StartsWith('/') -or $n.StartsWith('\') -or ($n -match '^[A-Za-z]:')) { return $false }
      $parts = $n -split '[\\/]'
      if ($parts -contains '..') { return $false }
      $unixMode = ($e.ExternalAttributes -shr 16) -band 0xF000
      if ($unixMode -eq 0xA000) { return $false }
    }
    return $true
  } finally {
    $za.Dispose()
  }
}
"#
}

/// 通用的分块下载（每 1 MB 回一次进度，带 3 次重试与 45s 读超时）。有代理就走代理。
#[cfg(any(target_os = "windows", test))]
fn download_fn() -> &'static str {
    r#"
function Get-File([string]$url, [string]$out, [int64]$size, [string]$phase, [string]$ver) {
  if (-not (Test-AllowedDownloadUrl $url)) {
    throw ('非法的下载地址（仅允许 GitHub HTTPS）：' + $url)
  }
  Add-Type -AssemblyName System.Net.Http
  [System.Net.ServicePointManager]::SecurityProtocol = [System.Net.SecurityProtocolType]::Tls12
  $proxyObj = $null
  $useProxy = $false
  if ($env:AI_LAUNCHER_PROXY) {
    $proxyObj = New-LauncherWebProxy $env:AI_LAUNCHER_PROXY
    $useProxy = $true
  }
  $maxAttempts = 3
  $lastErr = $null
  for ($attempt = 1; $attempt -le $maxAttempts; $attempt++) {
    $handler = $null
    $client = $null
    $req = $null
    $resp = $null
    $src = $null
    $fs = $null
    try {
      $handler = New-Object System.Net.Http.HttpClientHandler
      $handler.AllowAutoRedirect = $false
      if ($useProxy) {
        $handler.Proxy = $proxyObj
        $handler.UseProxy = $true
      } else {
        $handler.UseProxy = $false
      }
      $client = New-Object System.Net.Http.HttpClient($handler)
      $client.Timeout = [TimeSpan]::FromHours(3)
      # 断点续传：已存在半截文件时发 Range 请求从断点继续（416 = 仅在大小匹配时视为已完成，否则删坏文件重下）
      $exist = 0
      if ([IO.File]::Exists($out)) { $exist = (Get-Item -LiteralPath $out).Length }
      if ($size -gt 0 -and $exist -gt $size) {
        Remove-Item -LiteralPath $out -Force -ErrorAction SilentlyContinue
        $exist = 0
      }
      $curUri = [Uri]$url
      for ($redir = 0; $redir -lt 10; $redir++) {
        if (-not (Test-AllowedDownloadUrl $curUri.AbsoluteUri)) {
          throw ('重定向目标不在允许的 GitHub HTTPS 域名内：' + $curUri.AbsoluteUri)
        }
        if ($req) { $req.Dispose(); $req = $null }
        $req = New-Object System.Net.Http.HttpRequestMessage([System.Net.Http.HttpMethod]::Get, $curUri)
        if ($exist -gt 0) { $req.Headers.Range = New-Object System.Net.Http.Headers.RangeHeaderValue($exist, $null) }
        $resp = $client.SendAsync($req, [System.Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
        $code = [int]$resp.StatusCode
        if ($code -in @(301, 302, 303, 307, 308) -and $resp.Headers.Location) {
          $nextUri = if ($resp.Headers.Location.IsAbsoluteUri) { $resp.Headers.Location } else { [Uri]::new($curUri, $resp.Headers.Location) }
          $resp.Dispose(); $resp = $null
          $curUri = $nextUri
          continue
        }
        break
      }
      if (-not $resp) { throw '重定向次数过多' }
      if ($resp.StatusCode -eq [System.Net.HttpStatusCode]::RequestedRangeNotSatisfiable) {
        $resp.Dispose(); $resp = $null
        if ($req) { $req.Dispose(); $req = $null }
        if ($size -gt 0 -and $exist -eq $size) { return }
        Remove-Item -LiteralPath $out -Force -ErrorAction SilentlyContinue
        $exist = 0
        $curUri = [Uri]$url
        for ($redir = 0; $redir -lt 10; $redir++) {
          if (-not (Test-AllowedDownloadUrl $curUri.AbsoluteUri)) {
            throw ('重定向目标不在允许的 GitHub HTTPS 域名内：' + $curUri.AbsoluteUri)
          }
          if ($req) { $req.Dispose(); $req = $null }
          $req = New-Object System.Net.Http.HttpRequestMessage([System.Net.Http.HttpMethod]::Get, $curUri)
          $resp = $client.SendAsync($req, [System.Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
          $code = [int]$resp.StatusCode
          if ($code -in @(301, 302, 303, 307, 308) -and $resp.Headers.Location) {
            $nextUri = if ($resp.Headers.Location.IsAbsoluteUri) { $resp.Headers.Location } else { [Uri]::new($curUri, $resp.Headers.Location) }
            $resp.Dispose(); $resp = $null
            $curUri = $nextUri
            continue
          }
          break
        }
        if (-not $resp) { throw '重定向次数过多' }
      }
      $resp.EnsureSuccessStatusCode() | Out-Null
      $resume = $resp.StatusCode -eq [System.Net.HttpStatusCode]::PartialContent
      if (-not $resume -and $exist -gt 0) { $exist = 0 }
      if ($size -le 0 -and $resp.Content.Headers.ContentLength) { $size = [int64]$resp.Content.Headers.ContentLength + $exist }
      $src = $resp.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
      if ($resume -and $exist -gt 0) {
        $fs = New-Object IO.FileStream($out, [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::Read)
      } else {
        $fs = [IO.File]::Create($out)
      }
      $buf = New-Object byte[] (1048576)
      $got = $exist
      $last = -10.0
      $lastBytes = -1048576
      $lastBeat = -999.0
      $last_d = ''
      $sw = [Diagnostics.Stopwatch]::StartNew()
      while ($true) {
        $cts = New-Object System.Threading.CancellationTokenSource(45000)
        try {
          $readTask = $src.ReadAsync($buf, 0, $buf.Length, $cts.Token)
          if (-not $readTask.Wait(45000)) {
            $cts.Cancel()
            throw '下载连接超时（45 秒未收到数据）'
          }
          $n = $readTask.GetAwaiter().GetResult()
        } finally {
          $cts.Dispose()
        }
        if ($n -le 0) { break }
        $fs.Write($buf, 0, $n)
        $got += $n
        $pct = 0.0
        $d = ''
        if ($size -gt 0) {
          $pct = [math]::Round($got * 100.0 / $size, 1)
          if (($pct - $last) -ge 1.0) {
            $d = ('{0:N0} / {1:N0} MB' -f ($got / 1MB), ($size / 1MB))
          }
        } elseif (($got - $lastBytes) -ge 1048576) {
          $d = ('{0:N0} MB' -f ($got / 1MB))
        }
        if ($d -ne '') {
          $last_d = $d
          if ($size -gt 0) { $last = $pct } else { $lastBytes = $got }
        }
        # 即使进度未跨步也每 30 秒强制心跳一次：网络慢时 job 文件 mtime 若超 180 秒
        # 不刷新，会被 read_job_checked 看门狗误判已死并放行第二个下载进程
        $now = $sw.Elapsed.TotalSeconds
        if (($d -ne '') -or (($now - $lastBeat) -ge 30.0)) {
          SetProg $phase $pct $last_d $false $false $ver ''
          $lastBeat = $now
        }
      }
      if ($size -gt 0 -and $got -ne $size) {
        if ($fs) { $fs.Dispose(); $fs = $null }
        Remove-Item -LiteralPath $out -Force -ErrorAction SilentlyContinue
        throw ("下载不完整：收到 $got / $size 字节")
      }
      return
    } catch {
      $lastErr = $_
      if ($_.Exception.Message -match '允许的 GitHub HTTPS|非法的下载地址|SOCKS5') {
        throw
      }
      if ($attempt -lt $maxAttempts) {
        Start-Sleep -Seconds (2 * $attempt)
      }
    } finally {
      if ($fs) { $fs.Dispose() }
      if ($src) { $src.Dispose() }
      if ($resp) { $resp.Dispose() }
      if ($req) { $req.Dispose() }
      if ($client) { $client.Dispose() }
      if ($handler) { $handler.Dispose() }
    }
  }
  throw $lastErr
}
"#
}

/// 启动 llama.cpp 更新：
/// - Windows：自动检测 CUDA 13/12 / AMD HIP / Vulkan / CPU 并下载最新二进制包；
/// - macOS：自动匹配 Apple Silicon (arm64 / Metal) 预编译包并清除隔离属性；
/// - Linux：自动检测 CUDA / ROCm / Vulkan / CPU 与 x64/ARM64 架构下载最新发行版。
pub fn spawn_llama_update() -> std::io::Result<()> {
    if ENGINE_JOB_STARTING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            crate::i18n::t("已有引擎下载或安装任务正在运行"),
        ));
    }
    let _guard = crate::proc::StaticBusyGuard::new(&ENGINE_JOB_STARTING);
    if read_job().running {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            crate::i18n::t("已有引擎下载或安装任务正在运行"),
        ));
    }
    write_initial_job("llama")?;
    std::thread::spawn(move || {
        if let Err(e) = spawn_llama_update_worker() {
            write_failed_job("llama", &e.to_string());
        }
    });
    Ok(())
}

#[cfg(target_os = "windows")]
fn spawn_llama_update_worker() -> std::io::Result<()> {
    let backend = crate::system::detect_llama_download_backend();
    let (pats_ps, backend_desc) = match &backend {
        crate::system::LlamaDownloadBackend::NvidiaCuda13 => (
            "@('llama-b*-bin-win-cuda-13.*-x64.zip', 'llama-b*-bin-win-cuda-12.*-x64.zip', 'llama-b*-bin-win-vulkan-x64.zip', 'llama-b*-bin-win-cpu-x64.zip')",
            "CUDA 13+".to_string(),
        ),
        crate::system::LlamaDownloadBackend::NvidiaCuda12 => (
            "@('llama-b*-bin-win-cuda-12.*-x64.zip', 'llama-b*-bin-win-vulkan-x64.zip', 'llama-b*-bin-win-cpu-x64.zip')",
            "CUDA 12".to_string(),
        ),
        crate::system::LlamaDownloadBackend::AmdHip(ver) => (
            "@('llama-b*-bin-win-hip-radeon-x64.zip', 'llama-b*-bin-win-rocm-*-x64.zip', 'llama-b*-bin-win-hip-*-x64.zip', 'llama-b*-bin-win-vulkan-x64.zip', 'llama-b*-bin-win-cpu-x64.zip')",
            if ver.is_empty() {
                "AMD HIP / ROCm".to_string()
            } else {
                format!("AMD HIP {}", ver)
            },
        ),
        crate::system::LlamaDownloadBackend::Vulkan => (
            "@('llama-b*-bin-win-vulkan-x64.zip', 'llama-b*-bin-win-cpu-x64.zip')",
            "Vulkan".to_string(),
        ),
        crate::system::LlamaDownloadBackend::Cpu => (
            "@('llama-b*-bin-win-cpu-x64.zip')",
            "CPU".to_string(),
        ),
    };
    let body = build_win_llama_update_script(
        &job_file().to_string_lossy(),
        &llama_root().to_string_lossy(),
        pats_ps,
        &backend_desc,
    );
    let script = write_script("engine-llama.ps1", &body)?;
    run_hidden(&script)?;
    Ok(())
}

/// 构造 Windows 的 llama.cpp 自动下载与更新脚本（纯函数，便于单测）。
/// 选中 CUDA 构建时，会同步配对同一 release 下的 `cudart-llama-bin-win-cuda-*.zip`
/// （含 `cublas64_*.dll` / `cublasLt64_*.dll` / `cudart64_*.dll`）并缓存于 `downloads/`。
#[cfg(any(target_os = "windows", test))]
pub(crate) fn build_win_llama_update_script(
    prog_path: &str,
    root_path: &str,
    pats_ps: &str,
    backend_desc: &str,
) -> String {
    let prog = ps_quote(prog_path);
    let root = ps_quote(root_path);
    let check_msg = ps_quote(&format!(
        "正在读取 llama.cpp 的 release 列表（目标：{}）",
        backend_desc
    ));
    format!(
        r#"$ErrorActionPreference = 'Stop'
$prog = {prog}
$root = {root}
$dlDir = Join-Path $root 'downloads'
{net_helpers}{progress}{download}
Clear-InheritedProxyEnv
$HT = Get-RestProxyParams
function Test-FileSha256([string]$path, [string]$digest, [string]$phase, [string]$tag) {{
  if ($digest -notmatch '^(?:sha256:)?([0-9a-fA-F]{{64}})$') {{
    return $false
  }}
  SetProg $phase 100 '正在校验 sha256' $false $false $tag ''
  $wantHash = $Matches[1].ToLower()
  $gotHash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLower()
  return ($gotHash -eq $wantHash)
}}
try {{
  New-Item -ItemType Directory -Force -Path $dlDir | Out-Null
  $dst = Join-Path $root 'latest'
  $prev1 = Join-Path $root 'prev-1'
  $prev2 = Join-Path $root 'prev-2'
  $verFile = Join-Path $dst 'version.txt'
  $bak = Join-Path $root 'latest.old'
  $rotTmp = Join-Path $root '_rot_latest'
  function Test-LlamaInstall([string]$path) {{
    $exePath = Join-Path $path 'llama-server.exe'
    $versionPath = Join-Path $path 'version.txt'
    if (-not (Test-Path -LiteralPath $exePath -PathType Leaf) -or -not (Test-Path -LiteralPath $versionPath -PathType Leaf)) {{ return $false }}
    try {{ return ((Get-Item -LiteralPath $exePath).Length -gt 0 -and -not [string]::IsNullOrWhiteSpace([IO.File]::ReadAllText($versionPath).Trim())) }} catch {{ return $false }}
  }}
  function Test-LlamaBackup([string]$path) {{
    $exePath = Join-Path $path 'llama-server.exe'
    try {{ return ((Test-Path -LiteralPath $exePath -PathType Leaf) -and (Get-Item -LiteralPath $exePath).Length -gt 0) }} catch {{ return $false }}
  }}
  # 上次更新若在 latest 移走后中断，先恢复最近一份完整目录；有效 latest + _rot_latest 表示提交已完成但版本轮转中断。
  if (-not (Test-LlamaInstall $dst)) {{
    $restore = $null
    if (Test-LlamaBackup $bak) {{ $restore = $bak }} elseif (Test-LlamaBackup $rotTmp) {{ $restore = $rotTmp }}
    if ($restore) {{
      if (Test-Path -LiteralPath $dst) {{ Remove-Item -LiteralPath $dst -Recurse -Force }}
      if (Test-Path -LiteralPath $dst) {{ throw ('无法清理损坏的目录：' + $dst + '，请先关闭占用进程') }}
      Move-Item -LiteralPath $restore -Destination $dst -Force
    }}
  }}
  if (Test-LlamaInstall $dst) {{
    if (Test-LlamaBackup $rotTmp) {{
      try {{
        if (Test-Path -LiteralPath $prev1) {{
          if (Test-Path -LiteralPath $prev2) {{ Remove-Item -LiteralPath $prev2 -Recurse -Force -ErrorAction SilentlyContinue }}
          if (-not (Test-Path -LiteralPath $prev2)) {{
            Move-Item -LiteralPath $prev1 -Destination $prev2 -Force
          }} else {{
            Write-Warning ('无法删除旧槽位 ' + $prev2 + '，跳过历史版本轮转')
          }}
        }}
        if (-not (Test-Path -LiteralPath $prev1)) {{
          Move-Item -LiteralPath $rotTmp -Destination $prev1 -Force
        }} else {{
          Write-Warning ('旧槽位 ' + $prev1 + ' 仍存在，跳过历史版本轮转')
        }}
      }} catch {{
        Write-Warning ('恢复历史版本轮转失败：' + $_.Exception.Message)
      }}
    }}
    if (Test-Path -LiteralPath $bak) {{ Remove-Item -LiteralPath $bak -Recurse -Force -ErrorAction SilentlyContinue }}
  }}
  [System.Net.ServicePointManager]::SecurityProtocol = [System.Net.SecurityProtocolType]::Tls12
  if ($env:AI_LAUNCHER_PROXY -and ($env:AI_LAUNCHER_PROXY -match '^socks5h?://')) {{
    throw 'Windows 暂不支持 SOCKS5 下载代理，请改用 http:// 或 https://'
  }}
  SetProg '检查更新' 0 {check_msg} $false $false '' ''
  $HDR = @{{ 'User-Agent' = 'ai-launcher' }}
  if ($env:AI_LAUNCHER_GH_TOKEN) {{ $HDR['Authorization'] = 'Bearer ' + $env:AI_LAUNCHER_GH_TOKEN }}
  $rels = Invoke-RestMethod -Uri 'https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=20' -Headers $HDR -TimeoutSec 40 @HT
  $pats = {pats_ps}
  $pick = $null
  $pickRel = $null
  foreach ($r in $rels) {{
    if ($r.draft) {{ continue }}
    $tagStr = [string]$r.tag_name
    if ([string]::IsNullOrWhiteSpace($tagStr) -or ($tagStr -notmatch '^[A-Za-z0-9._-]+$') -or ($tagStr -eq '.') -or ($tagStr -eq '..')) {{ continue }}
    foreach ($pat in $pats) {{
      $a = $r.assets | Where-Object {{ ($_.name -like $pat) -and ($_.name -notmatch '[/\\]') -and ($_.name -notlike '*..*') }} | Select-Object -First 1
      if ($a) {{
        $pick = [ordered]@{{ tag = $tagStr; name = $a.name; url = $a.browser_download_url; size = [int64]$a.size; digest = [string]$a.digest }}
        $pickRel = $r
        break
      }}
    }}
    if ($pick) {{ break }}
  }}
  if (-not $pick) {{ throw '上游没有找到 Windows 版 llama.cpp 二进制包' }}
  $zip = Join-Path $dlDir $pick.name
  $ok = $false
  if (($pick.size -gt 0) -and (Test-Path -LiteralPath $zip) -and ((Get-Item -LiteralPath $zip).Length -eq $pick.size)) {{
    if (Test-FileSha256 $zip $pick.digest '校验' $pick.tag) {{
      $ok = $true
      (Get-Item -LiteralPath $zip).LastWriteTimeUtc = [DateTime]::UtcNow
      SetProg '下载' 100 '压缩包已存在，跳过下载' $false $false $pick.tag ''
    }} else {{
      Remove-Item -LiteralPath $zip -Force -ErrorAction SilentlyContinue
    }}
  }}
  if (-not $ok) {{
    if (-not (Test-AllowedDownloadUrl $pick.url)) {{ throw ('非法的 llama.cpp 下载地址：' + $pick.url) }}
    SetProg '下载' 0 $pick.name $false $false $pick.tag ''
    Get-File $pick.url $zip $pick.size '下载' $pick.tag
    if (-not (Test-FileSha256 $zip $pick.digest '校验' $pick.tag)) {{
      Remove-Item -LiteralPath $zip -Force -ErrorAction SilentlyContinue
      throw ('sha256 校验失败：' + $pick.name)
    }}
  }}
  $cudartPick = $null
  $cudartZip = $null
  if ($pick.name -match '-bin-win-(cuda-[^-]+)-(x64|arm64)\.zip$') {{
    $cudaFlavor = $Matches[1]
    $cudaArch = $Matches[2]
    $exactCudart = 'cudart-llama-bin-win-' + $cudaFlavor + '-' + $cudaArch + '.zip'
    $ca = $pickRel.assets | Where-Object {{ $_.name -eq $exactCudart }} | Select-Object -First 1
    if ((-not $ca) -and ($cudaFlavor -match '^cuda-(\d+)')) {{
      $majorPat = 'cudart-llama-bin-win-cuda-' + $Matches[1] + '.*-' + $cudaArch + '.zip'
      $ca = $pickRel.assets | Where-Object {{ $_.name -like $majorPat }} | Select-Object -First 1
    }}
    if ($ca) {{
      $cudartPick = [ordered]@{{ name = $ca.name; url = $ca.browser_download_url; size = [int64]$ca.size; digest = [string]$ca.digest }}
      $cudartZip = Join-Path $dlDir $cudartPick.name
      $legacyCudart = Join-Path $root $cudartPick.name
      if (($cudartPick.size -gt 0) -and (-not (Test-Path -LiteralPath $cudartZip)) -and (Test-Path -LiteralPath $legacyCudart) -and ((Get-Item -LiteralPath $legacyCudart).Length -eq $cudartPick.size)) {{
        Move-Item -LiteralPath $legacyCudart -Destination $cudartZip -Force
      }}
      $rtOk = $false
      if (($cudartPick.size -gt 0) -and (Test-Path -LiteralPath $cudartZip) -and ((Get-Item -LiteralPath $cudartZip).Length -eq $cudartPick.size)) {{
        if (Test-FileSha256 $cudartZip $cudartPick.digest '校验 CUDA 运行库' $pick.tag) {{
          $rtOk = $true
          (Get-Item -LiteralPath $cudartZip).LastWriteTimeUtc = [DateTime]::UtcNow
          SetProg '下载 CUDA 运行库' 100 'CUDA 运行库压缩包已存在，跳过下载' $false $false $pick.tag ''
        }} else {{
          Remove-Item -LiteralPath $cudartZip -Force -ErrorAction SilentlyContinue
        }}
      }}
      if (-not $rtOk) {{
        if (-not (Test-AllowedDownloadUrl $cudartPick.url)) {{ throw ('非法的 CUDA 运行库下载地址：' + $cudartPick.url) }}
        SetProg '下载 CUDA 运行库' 0 $cudartPick.name $false $false $pick.tag ''
        Get-File $cudartPick.url $cudartZip $cudartPick.size '下载 CUDA 运行库' $pick.tag
        if (-not (Test-FileSha256 $cudartZip $cudartPick.digest '校验 CUDA 运行库' $pick.tag)) {{
          Remove-Item -LiteralPath $cudartZip -Force -ErrorAction SilentlyContinue
          throw ('CUDA 运行库 sha256 校验失败：' + $cudartPick.name)
        }}
      }}
    }}
  }}
  SetProg '解压' 100 '正在展开压缩包' $false $false $pick.tag ''
  $tmp = Join-Path $root ('_tmp-' + $pick.tag)
  if (Test-Path -LiteralPath $tmp) {{ Remove-Item -LiteralPath $tmp -Recurse -Force }}
  try {{
    if (-not (Test-ZipEntriesSafe $zip)) {{ throw ('压缩包包含不安全路径或符号链接：' + $pick.name) }}
    Expand-Archive -LiteralPath $zip -DestinationPath $tmp -Force
  }} catch {{
    Remove-Item -LiteralPath $zip -Force -ErrorAction SilentlyContinue
    throw
  }}
  $exe = Get-ChildItem -LiteralPath $tmp -Recurse -Filter 'llama-server.exe' | Select-Object -First 1
  if (-not $exe) {{
    Remove-Item -LiteralPath $zip -Force -ErrorAction SilentlyContinue
    throw '压缩包里没有 llama-server.exe'
  }}
  $srcDir = $exe.Directory.FullName
  if ($cudartZip -and (Test-Path -LiteralPath $cudartZip)) {{
    SetProg '解压 CUDA 运行库' 100 ('正在注入 ' + $cudartPick.name) $false $false $pick.tag ''
    $rtTmp = Join-Path $tmp '_cudart'
    if (Test-Path -LiteralPath $rtTmp) {{ Remove-Item -LiteralPath $rtTmp -Recurse -Force }}
    try {{
      if (-not (Test-ZipEntriesSafe $cudartZip)) {{ throw ('CUDA 运行库压缩包包含不安全路径或符号链接：' + $cudartPick.name) }}
      Expand-Archive -LiteralPath $cudartZip -DestinationPath $rtTmp -Force
    }} catch {{
      Remove-Item -LiteralPath $cudartZip -Force -ErrorAction SilentlyContinue
      throw
    }}
    Get-ChildItem -LiteralPath $rtTmp -Recurse -File -Filter '*.dll' | Move-Item -Destination $srcDir -Force
    Remove-Item -LiteralPath $rtTmp -Recurse -Force -ErrorAction SilentlyContinue
  }}
  $oldTag = ''
  if (Test-Path -LiteralPath $verFile) {{
    $oldTag = ([IO.File]::ReadAllText($verFile).Trim())
  }}
  $sameTag = (-not [string]::IsNullOrEmpty($oldTag)) -and ($oldTag -eq $pick.tag)
  if (Test-Path -LiteralPath $bak) {{ Remove-Item -LiteralPath $bak -Recurse -Force -ErrorAction SilentlyContinue }}
  if (Test-Path -LiteralPath $rotTmp) {{ Remove-Item -LiteralPath $rotTmp -Recurse -Force -ErrorAction SilentlyContinue }}
  if ($sameTag -and (Test-Path -LiteralPath $dst)) {{
    if (Test-Path -LiteralPath $bak) {{ throw ('无法清理旧备份目录：' + $bak + '，请先关闭占用进程') }}
    Move-Item -LiteralPath $dst -Destination $bak -Force
    try {{
      New-Item -ItemType Directory -Force -Path $dst | Out-Null
      Get-ChildItem -LiteralPath $srcDir -Force | Move-Item -Destination $dst -Force
      [IO.File]::WriteAllText((Join-Path $dst 'version.txt'), $pick.tag, (New-Object System.Text.UTF8Encoding($false)))
      if (Test-Path -LiteralPath $bak) {{ Remove-Item -LiteralPath $bak -Recurse -Force -ErrorAction SilentlyContinue }}
    }} catch {{
      Remove-Item -LiteralPath $dst -Recurse -Force -ErrorAction SilentlyContinue
      if ((Test-Path -LiteralPath $bak) -and (-not (Test-Path -LiteralPath $dst))) {{
        Move-Item -LiteralPath $bak -Destination $dst -Force -ErrorAction SilentlyContinue
      }}
      throw
    }}
  }} else {{
    $hadLatest = Test-Path -LiteralPath $dst
    if ($hadLatest) {{
      if (Test-Path -LiteralPath $rotTmp) {{ throw ('无法清理临时轮转目录：' + $rotTmp + '，请先关闭占用进程') }}
      Move-Item -LiteralPath $dst -Destination $rotTmp -Force
    }}
    $installed = $false
    try {{
      New-Item -ItemType Directory -Force -Path $dst | Out-Null
      Get-ChildItem -LiteralPath $srcDir -Force | Move-Item -Destination $dst -Force
      [IO.File]::WriteAllText((Join-Path $dst 'version.txt'), $pick.tag, (New-Object System.Text.UTF8Encoding($false)))
      $installed = $true
    }} catch {{
      if (-not $installed) {{
        Remove-Item -LiteralPath $dst -Recurse -Force -ErrorAction SilentlyContinue
        if ($hadLatest -and (Test-Path -LiteralPath $rotTmp) -and (-not (Test-Path -LiteralPath $dst))) {{
          Move-Item -LiteralPath $rotTmp -Destination $dst -Force -ErrorAction SilentlyContinue
        }}
      }}
      throw
    }}
    if ($installed -and $hadLatest -and (Test-Path -LiteralPath $rotTmp)) {{
      try {{
        if (Test-Path -LiteralPath $prev1) {{
          if (Test-Path -LiteralPath $prev2) {{ Remove-Item -LiteralPath $prev2 -Recurse -Force -ErrorAction SilentlyContinue }}
          if (-not (Test-Path -LiteralPath $prev2)) {{
            Move-Item -LiteralPath $prev1 -Destination $prev2 -Force
          }} else {{
            Write-Warning ('无法删除旧槽位 ' + $prev2 + '，跳过历史版本轮转')
          }}
        }}
        if (-not (Test-Path -LiteralPath $prev1)) {{
          Move-Item -LiteralPath $rotTmp -Destination $prev1 -Force
        }} else {{
          Write-Warning ('旧槽位 ' + $prev1 + ' 仍存在，跳过历史版本轮转')
        }}
      }} catch {{
        Write-Warning ('历史版本轮转失败，已保留新版 latest：' + $_.Exception.Message)
      }}
    }}
  }}
  Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath $dlDir) {{
    Get-ChildItem -LiteralPath $dlDir -File -ErrorAction SilentlyContinue |
      Where-Object {{ ($_.Name -like 'llama-*') -and ($_.Name -like '*.zip' -or $_.Name -like '*.tar.gz' -or $_.Name -like '*.tgz') }} |
      Sort-Object LastWriteTimeUtc -Descending |
      Select-Object -Skip 3 |
      Remove-Item -Force -ErrorAction SilentlyContinue
    Get-ChildItem -LiteralPath $dlDir -File -ErrorAction SilentlyContinue |
      Where-Object {{ ($_.Name -like 'cudart-*') -and ($_.Name -like '*.zip') }} |
      Sort-Object LastWriteTimeUtc -Descending |
      Select-Object -Skip 2 |
      Remove-Item -Force -ErrorAction SilentlyContinue
  }}
  $doneDetail = if ($cudartPick) {{ '已安装 llama.cpp ' + $pick.tag + '（含 CUDA 运行库）' }} else {{ '已安装 llama.cpp ' + $pick.tag }}
  SetProg '完成' 100 $doneDetail $true $true $pick.tag $dst
}} catch {{
  SetProg '失败' 0 $_.Exception.Message $true $false '' ''
}}
"#,
        prog = prog,
        root = root,
        check_msg = check_msg,
        pats_ps = pats_ps,
        net_helpers = ps_net_helpers(),
        progress = progress_fn("llama"),
        download = download_fn()
    )
}

#[cfg(not(target_os = "windows"))]
fn spawn_llama_update_worker() -> std::io::Result<()> {
    let (pats, backend_desc): (Vec<&'static str>, String) = if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            (
                vec!["llama-b*-bin-macos-arm64.tar.gz", "llama-b*-bin-macos-arm64.zip"],
                "macOS Apple Silicon (Metal)".to_string(),
            )
        } else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "macOS only supports Apple Silicon (arm64)",
            ));
        }
    } else if cfg!(target_arch = "aarch64") {
        (
            vec![
                "llama-b*-bin-ubuntu-cuda-*-arm64.tar.gz",
                "llama-b*-bin-ubuntu-vulkan-arm64.tar.gz",
                "llama-b*-bin-ubuntu-arm64.tar.gz",
            ],
            "Linux ARM64".to_string(),
        )
    } else {
        match crate::system::detect_llama_download_backend() {
            crate::system::LlamaDownloadBackend::NvidiaCuda13 => (
                vec![
                    "llama-b*-bin-ubuntu-cuda-13.*-x64.tar.gz",
                    "llama-b*-bin-ubuntu-cuda-12.*-x64.tar.gz",
                    "llama-b*-bin-ubuntu-vulkan-x64.tar.gz",
                    "llama-b*-bin-ubuntu-x64.tar.gz",
                ],
                "Linux CUDA 13+".to_string(),
            ),
            crate::system::LlamaDownloadBackend::NvidiaCuda12 => (
                vec![
                    "llama-b*-bin-ubuntu-cuda-12.*-x64.tar.gz",
                    "llama-b*-bin-ubuntu-vulkan-x64.tar.gz",
                    "llama-b*-bin-ubuntu-x64.tar.gz",
                ],
                "Linux CUDA 12".to_string(),
            ),
            crate::system::LlamaDownloadBackend::AmdHip(ver) => (
                vec![
                    "llama-b*-bin-ubuntu-rocm-*-x64.tar.gz",
                    "llama-b*-bin-ubuntu-vulkan-x64.tar.gz",
                    "llama-b*-bin-ubuntu-x64.tar.gz",
                ],
                if ver.is_empty() {
                    "Linux AMD ROCm".to_string()
                } else {
                    format!("Linux AMD ROCm {}", ver)
                },
            ),
            crate::system::LlamaDownloadBackend::Vulkan => (
                vec![
                    "llama-b*-bin-ubuntu-vulkan-x64.tar.gz",
                    "llama-b*-bin-ubuntu-x64.tar.gz",
                ],
                "Linux Vulkan".to_string(),
            ),
            crate::system::LlamaDownloadBackend::Cpu => (
                vec!["llama-b*-bin-ubuntu-x64.tar.gz"],
                "Linux CPU".to_string(),
            ),
        }
    };
    let body = build_unix_llama_update_script(
        &job_file().to_string_lossy(),
        &llama_root().to_string_lossy(),
        &pats,
        &backend_desc,
    );
    let script = write_unix_script("engine-llama.sh", &body)?;
    run_unix_script(&script)?;
    Ok(())
}

/// Unix 更新进程被中断后，优先把唯一完整的 llama-server 备份恢复到 latest。
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn unix_llama_recovery_functions() -> &'static str {
    r#"
llama_install_complete() {
  [ -s "$1/llama-server" ] && [ -s "$1/version.txt" ] &&
  [ -n "$(tr -d '[:space:]' < "$1/version.txt" 2>/dev/null)" ]
}

llama_backup_complete() {
  [ -s "$1/llama-server" ]
}

recover_llama_install() {
  _ll_dst="$root/latest"
  _ll_prev1="$root/prev-1"
  _ll_prev2="$root/prev-2"
  _ll_bak="$root/latest.old"
  _ll_rot_tmp="$root/_rot_latest"

  if ! llama_install_complete "$_ll_dst"; then
    _ll_restore=""
    if llama_backup_complete "$_ll_bak"; then
      _ll_restore="$_ll_bak"
    elif llama_backup_complete "$_ll_rot_tmp"; then
      _ll_restore="$_ll_rot_tmp"
    fi
    if [ -n "$_ll_restore" ]; then
      rm -rf "$_ll_dst" || return 1
      mv -f "$_ll_restore" "$_ll_dst" || return 1
    fi
  fi

  # latest 已提交而轮转中断：把旧 latest 推入 prev-1，保留最近两代。
  if llama_install_complete "$_ll_dst"; then
    if llama_backup_complete "$_ll_rot_tmp"; then
      if [ -d "$_ll_prev1" ]; then
        rm -rf "$_ll_prev2" || return 1
        mv -f "$_ll_prev1" "$_ll_prev2" || return 1
      fi
      mv -f "$_ll_rot_tmp" "$_ll_prev1" || return 1
    fi
    rm -rf "$_ll_bak" || return 1
  fi
}
"#
}

/// 构造 macOS / Linux 的 llama.cpp 自动下载与更新脚本（纯函数，便于单测）。
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn build_unix_llama_update_script(
    prog_path: &str,
    root_path: &str,
    patterns: &[&str],
    backend_desc: &str,
) -> String {
    let prog = sh_quote(prog_path);
    let root = sh_quote(root_path);
    let pats_joined = sh_quote(&patterns.join("\n"));
    let check_msg = sh_quote(&format!("正在读取 llama.cpp 的 release 列表（目标：{}）", backend_desc));
    let recovery = unix_llama_recovery_functions();
    format!(
        r#"#!/bin/sh
set -u
trap '' HUP
prog={prog}
root={root}
pats_raw={pats_joined}
PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export PATH

json_esc() {{
  printf '%s' "$1" | tr '\000-\037' ' ' | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'
}}

set_prog() {{
  _run="$1"
  _phase="$(json_esc "$2")"
  _pct="$3"
  _detail="$(json_esc "$4")"
  _done="$5"
  _ok="$6"
  _ver="$(json_esc "$7")"
  _np="$(json_esc "$8")"
  _tmp="${{prog}}.$$.tmp"
  printf '{{"running":%s,"kind":"llama","phase":"%s","pct":%s,"detail":"%s","done":%s,"ok":%s,"version":"%s","new_path":"%s"}}\n' \
    "$_run" "$_phase" "$_pct" "$_detail" "$_done" "$_ok" "$_ver" "$_np" >"$_tmp" 2>/dev/null \
    && mv -f "$_tmp" "$prog" 2>/dev/null || true
}}

workdir="$(mktemp -d /tmp/ai-launcher-llama.XXXXXX)"
errf="$workdir/err.log"
relf="$workdir/releases.json"
hb_pid=""

cleanup() {{
  if [ -n "$hb_pid" ]; then
    kill "$hb_pid" 2>/dev/null || true
    wait "$hb_pid" 2>/dev/null || true
    hb_pid=""
  fi
  rm -rf "$workdir" 2>/dev/null || true
}}

fail() {{
  cleanup
  set_prog false "失败" 0 "$1" true false "" ""
  exit 1
}}

{recovery}

command -v curl >/dev/null 2>&1 || fail "系统缺少 curl，无法下载 llama.cpp"
command -v python3 >/dev/null 2>&1 || fail "系统缺少 python3，无法解析 llama.cpp 发行版列表"

mkdir -p "$root/downloads" || fail "无法创建目录：$root/downloads"
if ! recover_llama_install; then
  fail "恢复上次未完成的 llama.cpp 安装失败；现有备份仍保留，请检查目录权限"
fi
set_prog true "检查更新" 5 {check_msg} false false "" ""

if [ -n "${{AI_LAUNCHER_GH_TOKEN:-}}" ]; then
  printf 'header = "Authorization: Bearer %s"\n' "$AI_LAUNCHER_GH_TOKEN" | curl -fsSL --proto =https --proto-redir =https --connect-timeout 15 --max-time 45 \
    -H "User-Agent: ai-launcher" --config - \
    "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=20" \
    -o "$relf" 2>"$errf" || {{
      msg="$(tail -n 3 "$errf" 2>/dev/null | tr '\r\n' '  ')"
      [ -n "$msg" ] || msg="读取 GitHub Releases 失败，请检查网络或代理"
      fail "$msg"
    }}
else
  curl -fsSL --proto =https --proto-redir =https --connect-timeout 15 --max-time 45 \
    -H "User-Agent: ai-launcher" \
    "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=20" \
    -o "$relf" 2>"$errf" || {{
      msg="$(tail -n 3 "$errf" 2>/dev/null | tr '\r\n' '  ')"
      [ -n "$msg" ] || msg="读取 GitHub Releases 失败，请检查网络或代理"
      fail "$msg"
    }}
fi

pick="$(python3 - "$relf" "$pats_raw" <<'PY'
import fnmatch, json, re, sys, urllib.parse
ALLOWED = {{'github.com', 'objects.githubusercontent.com', 'api.github.com', 'release-assets.githubusercontent.com'}}
def allowed_url(u):
    if not isinstance(u, str) or not u or any(c.isspace() or ord(c) < 0x20 for c in u):
        return False
    p = urllib.parse.urlparse(u)
    if p.scheme.lower() != 'https' or p.username is not None or p.password is not None:
        return False
    if p.port not in (None, 443):
        return False
    return (p.hostname or '').lower() in ALLOWED
with open(sys.argv[1], 'r', encoding='utf-8') as f:
    rels = json.load(f)
pats = [p.strip() for p in sys.argv[2].splitlines() if p.strip()]
for r in rels:
    if not isinstance(r, dict) or r.get('draft'):
        continue
    tag = str(r.get('tag_name') or '').strip()
    if not tag or tag in ('.', '..') or not re.fullmatch(r'[A-Za-z0-9._-]+', tag):
        continue
    assets = r.get('assets') or []
    for pat in pats:
        for a in assets:
            name = a.get('name') or ''
            if '/' in name or '\\' in name or '..' in name:
                continue
            dl_url = a.get('browser_download_url') or ''
            if fnmatch.fnmatch(name, pat) and allowed_url(dl_url):
                print(f"{{tag}}\t{{name}}\t{{dl_url}}\t{{int(a.get('size') or 0)}}\t{{a.get('digest') or ''}}")
                sys.exit(0)
PY
)"

[ -n "$pick" ] || fail "上游没有找到适配当前系统的 llama.cpp 二进制包"

tag="$(printf '%s' "$pick" | cut -f 1)"
name="$(printf '%s' "$pick" | cut -f 2)"
url="$(printf '%s' "$pick" | cut -f 3)"
size="$(printf '%s' "$pick" | cut -f 4)"
digest="$(printf '%s' "$pick" | cut -f 5)"
archive="$root/downloads/$name"

want_hash="$(printf '%s' "$digest" | tr -d '[:space:]' | tr 'A-F' 'a-f' | sed 's/^sha256://')"
case "$want_hash" in *[!0-9a-f]*) want_hash="" ;; esac
got_hash=""
verify_archive_hash() {{
  got_hash=""
  [ "${{#want_hash}}" = "64" ] || return 1
  set_prog true "校验" 100 "正在校验 sha256" false false "$tag" ""
  if command -v shasum >/dev/null 2>&1; then
    got_hash="$(shasum -a 256 -- "$archive" 2>/dev/null | awk '{{print $1}}' | tr 'A-F' 'a-f')"
    [ -n "$got_hash" ] && [ "$got_hash" = "$want_hash" ] || return 1
  elif command -v sha256sum >/dev/null 2>&1; then
    got_hash="$(sha256sum -- "$archive" 2>/dev/null | awk '{{print $1}}' | tr 'A-F' 'a-f')"
    [ -n "$got_hash" ] && [ "$got_hash" = "$want_hash" ] || return 1
  else
    got_hash="$(python3 -c 'import hashlib,sys; h=hashlib.sha256();
with open(sys.argv[1],"rb") as f:
 for b in iter(lambda: f.read(1048576), b""): h.update(b)
print(h.hexdigest())' "$archive" 2>/dev/null | tr 'A-F' 'a-f')"
    [ -n "$got_hash" ] && [ "$got_hash" = "$want_hash" ] || return 1
  fi
  return 0
}}

validate_archive_entries() {{
  python3 - "$1" <<'PY'
import sys, tarfile, zipfile
path = sys.argv[1]
def bad_name(n):
    if not n:
        return False
    if n.startswith(('/', '\\')) or (len(n) >= 2 and n[1] == ':' and n[0].isalpha()):
        return True
    parts = n.replace('\\', '/').split('/')
    return '..' in parts
if path.endswith(('.tar.gz', '.tgz')):
    with tarfile.open(path, 'r:gz') as tf:
        for m in tf.getmembers():
            if bad_name(m.name) or m.issym() or m.islnk():
                sys.exit(1)
elif path.endswith('.zip'):
    with zipfile.ZipFile(path, 'r') as zf:
        for info in zf.infolist():
            if bad_name(info.filename):
                sys.exit(1)
            if ((info.external_attr >> 16) & 0o170000) == 0o120000:
                sys.exit(1)
else:
    sys.exit(1)
PY
}}

need_dl=1
if [ -f "$archive" ] && [ "$size" -gt 0 ] 2>/dev/null; then
  cur_sz="$(wc -c < "$archive" 2>/dev/null | tr -d ' ')"
  if [ "$cur_sz" = "$size" ]; then
    if verify_archive_hash; then
      need_dl=0
      touch "$archive" 2>/dev/null || true
      set_prog true "下载" 100 "压缩包已存在，跳过下载" false false "$tag" ""
    else
      rm -f "$archive"
    fi
  fi
fi

if [ "$need_dl" = "1" ]; then
  rm -f "$archive"
  set_prog true "下载" 0 "$name" false false "$tag" ""
  (
    while true; do
      sleep 2
      if [ -f "$archive" ]; then
        got="$(wc -c < "$archive" 2>/dev/null | tr -d ' ')"
        case "$got" in ''|*[!0-9]*) got=0 ;; esac
        if [ "$size" -gt 0 ] 2>/dev/null; then
          pct=$((got * 100 / size))
          [ "$pct" -le 99 ] || pct=99
          got_mb=$((got / 1048576))
          tot_mb=$((size / 1048576))
          set_prog true "下载" "$pct" "${{got_mb}} / ${{tot_mb}} MB" false false "$tag" ""
        else
          got_mb=$((got / 1048576))
          set_prog true "下载" 0 "${{got_mb}} MB" false false "$tag" ""
        fi
      fi
    done
  ) &
  hb_pid=$!
  if ! curl -fsSL --proto =https --proto-redir =https --connect-timeout 15 --max-time 1800 -o "$archive" -- "$url" 2>"$errf"; then
    rm -f "$archive"
    msg="$(tail -n 3 "$errf" 2>/dev/null | tr '\r\n' '  ')"
    [ -n "$msg" ] || msg="下载 $name 失败"
    fail "$msg"
  fi
  if [ -n "$hb_pid" ]; then
    kill "$hb_pid" 2>/dev/null || true
    wait "$hb_pid" 2>/dev/null || true
    hb_pid=""
  fi
  if [ "$size" -gt 0 ] 2>/dev/null; then
    got="$(wc -c < "$archive" 2>/dev/null | tr -d ' ')"
    if [ "$got" != "$size" ]; then
      rm -f "$archive"
      fail "下载不完整：收到 $got / $size 字节"
    fi
  fi
  if ! verify_archive_hash; then
    rm -f "$archive"
    fail "sha256 校验失败（缺失、格式异常或不匹配）：$got_hash"
  fi
fi

set_prog true "解压" 100 "正在展开压缩包" false false "$tag" ""
tmpdir="$root/_tmp-$tag"
rm -rf "$tmpdir"
mkdir -p "$tmpdir"
if ! validate_archive_entries "$archive" 2>"$errf"; then
  rm -f "$archive"
  rm -rf "$tmpdir"
  fail "压缩包包含不安全路径或符号链接：$name"
fi
case "$name" in
  *.tar.gz|*.tgz)
    if ! tar -xzf "$archive" -C "$tmpdir" 2>"$errf"; then
      rm -f "$archive"
      rm -rf "$tmpdir"
      fail "解压 $name 失败"
    fi
    ;;
  *.zip)
    if ! (ditto -x -k "$archive" "$tmpdir" 2>"$errf" || unzip -qo "$archive" -d "$tmpdir" 2>"$errf"); then
      rm -f "$archive"
      rm -rf "$tmpdir"
      fail "解压 $name 失败"
    fi
    ;;
  *)
    rm -rf "$tmpdir"
    fail "不支持的压缩包格式：$name"
    ;;
esac

server_bin="$(find "$tmpdir" -name 'llama-server' -type f | head -n 1)"
if [ -z "$server_bin" ]; then
  rm -f "$archive"
  rm -rf "$tmpdir"
  fail "压缩包里没有 llama-server"
fi

src_dir="$(dirname "$server_bin")"
dst="$root/latest"
prev1="$root/prev-1"
prev2="$root/prev-2"
bak="$root/latest.old"
rot_tmp="$root/_rot_latest"
old_tag=""
if [ -f "$dst/version.txt" ]; then
  old_tag="$(tr -d '\r\n' < "$dst/version.txt" 2>/dev/null || true)"
fi
rm -rf "$bak" "$rot_tmp" 2>/dev/null || true
if [ -n "$old_tag" ] && [ "$old_tag" = "$tag" ] && [ -d "$dst" ]; then
  if [ -e "$bak" ] || [ -L "$bak" ]; then
    rm -rf "$tmpdir" 2>/dev/null || true
    fail "无法清理旧备份目录 $bak"
  fi
  if ! mv -f "$dst" "$bak"; then
    rm -rf "$tmpdir" 2>/dev/null || true
    fail "备份旧版本目录 $dst 失败"
  fi
  if mv -f "$src_dir" "$dst"; then
    printf '%s' "$tag" > "$dst/version.txt"
    rm -rf "$bak" 2>/dev/null || true
  else
    rm -rf "$dst" 2>/dev/null || true
    [ ! -e "$dst" ] && mv -f "$bak" "$dst" 2>/dev/null || true
    rm -rf "$tmpdir" 2>/dev/null || true
    fail "移动解压目录到 $dst 失败"
  fi
else
  had_latest=0
  if [ -d "$dst" ]; then
    if [ -e "$rot_tmp" ] || [ -L "$rot_tmp" ]; then
      rm -rf "$tmpdir" 2>/dev/null || true
      fail "无法清理临时轮转目录 $rot_tmp"
    fi
    if mv -f "$dst" "$rot_tmp"; then
      had_latest=1
    else
      rm -rf "$tmpdir" 2>/dev/null || true
      fail "暂存旧版本目录 $dst 失败"
    fi
  fi
  if mv -f "$src_dir" "$dst"; then
    printf '%s' "$tag" > "$dst/version.txt"
    if [ "$had_latest" = "1" ] && [ -d "$rot_tmp" ]; then
      if [ -d "$prev1" ]; then
        rm -rf "$prev2" 2>/dev/null || true
        if [ ! -e "$prev2" ] && [ ! -L "$prev2" ]; then
          mv -f "$prev1" "$prev2" 2>/dev/null || printf 'warning: 无法将 %s 轮转到 %s\n' "$prev1" "$prev2" >&2
        else
          printf 'warning: 无法删除旧槽位 %s，跳过历史版本轮转\n' "$prev2" >&2
        fi
      fi
      if [ ! -e "$prev1" ] && [ ! -L "$prev1" ]; then
        mv -f "$rot_tmp" "$prev1" 2>/dev/null || printf 'warning: 无法将 %s 轮转到 %s\n' "$rot_tmp" "$prev1" >&2
      else
        printf 'warning: 旧槽位 %s 仍存在，跳过历史版本轮转\n' "$prev1" >&2
      fi
    fi
  else
    rm -rf "$dst" 2>/dev/null || true
    [ "$had_latest" = "1" ] && [ ! -e "$dst" ] && mv -f "$rot_tmp" "$dst" 2>/dev/null || true
    rm -rf "$tmpdir" 2>/dev/null || true
    fail "移动解压目录到 $dst 失败"
  fi
fi
rm -rf "$tmpdir" 2>/dev/null || true
(cd "$root/downloads" 2>/dev/null && ls -1t *.tar.gz *.tgz *.zip 2>/dev/null | sed -n '4,$p' | while IFS= read -r old_arc; do rm -f "$old_arc"; done) || true
chmod +x "$dst"/llama-* 2>/dev/null || true
if command -v xattr >/dev/null 2>&1; then
  xattr -dr com.apple.quarantine "$dst" 2>/dev/null || true
fi

cleanup
set_prog false "完成" 100 "已安装 llama.cpp $tag" true true "$tag" "$dst"
"#,
        prog = prog,
        root = root,
        pats_joined = pats_joined,
        check_msg = check_msg,
        recovery = recovery,
    )
}

fn write_failed_job(kind: &str, detail: &str) {
    let dir = appdata_dir();
    let _ = std::fs::create_dir_all(&dir);
    let failed = serde_json::json!({
        "running": false,
        "kind": kind,
        "phase": "失败",
        "pct": 0.0,
        "detail": detail,
        "done": true,
        "ok": false,
        "version": "",
        "new_path": "",
    });
    if let Ok(text) = serde_json::to_string(&failed) {
        let _ = crate::config::atomic_write(&job_file(), text.as_bytes());
    }
}

/// 写一份初始运行态进度，防止 PowerShell 冷启动期间 UI 轮询读到空文件把按钮重新解锁。
fn write_initial_job(kind: &str) -> std::io::Result<()> {
    let dir = appdata_dir();
    std::fs::create_dir_all(&dir)?;
    let init = serde_json::json!({
        "running": true,
        "kind": kind,
        "phase": "检查更新",
        "pct": 0.0,
        "detail": "",
        "done": false,
        "ok": false,
        "version": "",
        "new_path": "",
    });
    let text = serde_json::to_string(&init)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    crate::config::atomic_write(&job_file(), text.as_bytes())
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn sh_quote(p: &str) -> String {
    format!("'{}'", p.replace('\'', "'\\''"))
}

/// 构造 Linux / macOS (Apple Silicon) 的 Strata 官方安装脚本（纯函数，便于单测）。
/// 调用 `https://github.com/Niko1221/Strata/releases/latest/download/install.sh` 无管理员权限安装到
/// `~/.local/bin/strata` 与用户数据目录，并持续更新 `engine-job.json` 防止超过 180 秒失活。
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn build_unix_strata_install_script(prog_path: &str) -> String {
    let prog = sh_quote(prog_path);
    format!(
        r#"#!/bin/sh
set -u
trap '' HUP
prog={prog}
PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export PATH

json_esc() {{
  printf '%s' "$1" | tr '\000-\037' ' ' | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'
}}

set_prog() {{
  _run="$1"
  _phase="$(json_esc "$2")"
  _pct="$3"
  _detail="$(json_esc "$4")"
  _done="$5"
  _ok="$6"
  _ver="$(json_esc "$7")"
  _np="$(json_esc "$8")"
  _tmp="${{prog}}.$$.tmp"
  printf '{{"running":%s,"kind":"strata","phase":"%s","pct":%s,"detail":"%s","done":%s,"ok":%s,"version":"%s","new_path":"%s"}}\n' \
    "$_run" "$_phase" "$_pct" "$_detail" "$_done" "$_ok" "$_ver" "$_np" >"$_tmp" 2>/dev/null \
    && mv -f "$_tmp" "$prog" 2>/dev/null || true
}}

workdir="$(mktemp -d /tmp/ai-launcher-strata.XXXXXX)"
installer="$workdir/install.sh"
errf="$workdir/err.log"
logf="$workdir/install.log"
hb_pid=""

cleanup() {{
  if [ -n "$hb_pid" ]; then
    kill "$hb_pid" 2>/dev/null || true
    wait "$hb_pid" 2>/dev/null || true
    hb_pid=""
  fi
  rm -rf "$workdir" 2>/dev/null || true
}}

fail() {{
  cleanup
  set_prog false "失败" 0 "$1" true false "" ""
  exit 1
}}

if ! command -v curl >/dev/null 2>&1; then
  fail "系统缺少 curl，无法下载 Strata 安装脚本"
fi

set_prog true "检查更新" 10 "正在下载 Strata 官方安装脚本 (install.sh)…" false false "" ""
if ! curl -fsSL --proto =https --proto-redir =https --connect-timeout 15 --max-time 120 \
  "https://github.com/Niko1221/Strata/releases/latest/download/install.sh" \
  -o "$installer" 2>"$errf"; then
  msg="$(tail -n 3 "$errf" 2>/dev/null | tr '\r\n' '  ')"
  [ -n "$msg" ] || msg="下载 Strata install.sh 失败，请检查网络或代理设置"
  fail "$msg"
fi
if [ ! -s "$installer" ]; then
  fail "下载的 Strata 安装脚本为空"
fi
head_low="$(head -c 256 "$installer" 2>/dev/null | tr -d '\r\n' | sed 's/^[[:space:]]*//' | tr 'A-Z' 'a-z')"
case "$head_low" in
  '<!doctype html'*|'<html'*|'<head'*|'<body'*|'<?xml'*)
    fail "下载的 Strata 安装脚本为 HTML/XML 错误页，已拒绝执行"
    ;;
esac
chmod +x "$installer" 2>/dev/null || true

utf8_trunc_120() {{
  if command -v python3 >/dev/null 2>&1; then
    python3 -c 'import sys; s=sys.stdin.buffer.read().decode("utf-8","replace"); sys.stdout.write(s[:120])' 2>/dev/null
  else
    awk '{{ print substr($0, 1, 120) }}' 2>/dev/null | head -n 1
  fi
}}

set_prog true "安装" 35 "正在运行 Strata 官方安装程序（首次将下载运行环境，请耐心等待）…" false false "" ""
(
  pct=40
  while true; do
    sleep 8
    if [ "$pct" -lt 90 ]; then pct=$((pct + 5)); fi
    last="$(tail -n 1 "$logf" 2>/dev/null | tr '\r\n' '  ' | utf8_trunc_120)"
    [ -n "$last" ] || last="正在下载并安装 Strata 组件…"
    set_prog true "安装" "$pct" "$last" false false "" ""
  done
) &
hb_pid=$!

sh "$installer" >"$logf" 2>&1
rc=$?
if [ "$rc" -ne 0 ]; then
  msg="$(tail -n 4 "$logf" 2>/dev/null | tr '\r\n' '  ')"
  [ -n "$msg" ] || msg="Strata 官方安装脚本返回退出码 $rc"
  fail "$msg"
fi

if [ -n "$hb_pid" ]; then
  kill "$hb_pid" 2>/dev/null || true
  wait "$hb_pid" 2>/dev/null || true
  hb_pid=""
fi

strata_bin=""
if [ -x "$HOME/.local/bin/strata" ]; then
  strata_bin="$HOME/.local/bin/strata"
elif command -v strata >/dev/null 2>&1; then
  strata_bin="$(command -v strata)"
fi
if [ -z "$strata_bin" ]; then
  msg="$(tail -n 4 "$logf" 2>/dev/null | tr '\r\n' '  ')"
  [ -n "$msg" ] || msg="安装完成但未找到 strata 可执行文件"
  fail "$msg"
fi

ver="$("$strata_bin" --version 2>/dev/null | head -n 1 | tr -d '\r')"
[ -n "$ver" ] || ver="latest"

strata_dir=""
if [ -d "$HOME/Library/Application Support/Strata" ]; then
  strata_dir="$HOME/Library/Application Support/Strata"
elif [ -d "$HOME/.local/share/strata" ]; then
  strata_dir="$HOME/.local/share/strata"
else
  strata_dir="$(dirname "$strata_bin")"
fi

cleanup
set_prog false "完成" 100 "已安装 Strata $ver" true true "$ver" "$strata_dir"
"#,
        prog = prog
    )
}

#[cfg(not(target_os = "windows"))]
fn write_unix_script(name: &str, body: &str) -> std::io::Result<PathBuf> {
    let dir = appdata_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    // POSIX sh 不能带 UTF-8 BOM，直接写纯 UTF-8 并加可执行位
    std::fs::write(&path, body.as_bytes())?;
    let _ = std::fs::set_permissions(
        &path,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    );
    Ok(path)
}

#[cfg(not(target_os = "windows"))]
fn run_unix_script(script: &PathBuf) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(crate::proc::sys_tool("sh"));
    cmd.arg(script)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0);
    let proxy = current_proxy();
    if !proxy.is_empty() {
        cmd.env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .env("HTTPS_PROXY", &proxy)
            .env("https_proxy", &proxy)
            .env("HTTP_PROXY", &proxy)
            .env("http_proxy", &proxy);
    } else {
        cmd.env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .env_remove("HTTPS_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("http_proxy");
    }
    let gh_token = current_github_token();
    if gh_token.is_empty() {
        cmd.env_remove("AI_LAUNCHER_GH_TOKEN");
    } else {
        cmd.env("AI_LAUNCHER_GH_TOKEN", gh_token);
    }
    crate::proc::spawn_and_reap(&mut cmd)?;
    Ok(())
}

/// 启动 Strata 安装/更新：
/// - Windows：下载官方 setup.exe 并校验 sha256，静默安装到程序子目录；
/// - macOS (Apple Silicon) / Linux：下载并运行官方 `install.sh` 安装到 `~/.local/bin` 与用户数据目录。
pub fn spawn_strata_install() -> std::io::Result<()> {
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            crate::i18n::t("Strata 在 macOS 上目前仅支持 Apple Silicon (M 系列芯片)"),
        ));
    }
    if ENGINE_JOB_STARTING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            crate::i18n::t("已有引擎下载或安装任务正在运行"),
        ));
    }
    let _guard = crate::proc::StaticBusyGuard::new(&ENGINE_JOB_STARTING);
    if read_job().running {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            crate::i18n::t("已有引擎下载或安装任务正在运行"),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        let prog = ps_quote(&job_file().to_string_lossy());
        let root = ps_quote(&strata_root().to_string_lossy());
        let body = format!(
            r#"$ErrorActionPreference = 'Stop'
$prog = {prog}
$root = {root}
{net_helpers}{progress}{download}
Clear-InheritedProxyEnv
$HT = Get-RestProxyParams
try {{
  New-Item -ItemType Directory -Force -Path $root | Out-Null
  [System.Net.ServicePointManager]::SecurityProtocol = [System.Net.SecurityProtocolType]::Tls12
  SetProg '检查更新' 0 '正在读取 Strata 最新版本信息' $false $false '' ''
  $j = Invoke-RestMethod -Uri 'https://github.com/Niko1221/Strata/releases/latest/download/latest.json' -TimeoutSec 40 @HT
  $p = $j.platforms.'windows-x86_64'
  if (-not $p) {{ throw 'Strata 没有提供 Windows 安装包' }}
  $ver = ([string]$j.version).Trim()
  if ([string]::IsNullOrWhiteSpace($ver) -or ($ver -notmatch '^[A-Za-z0-9._-]+$') -or ($ver -eq '.') -or ($ver -eq '..')) {{ throw 'Strata 发布清单版本号异常' }}
  if (-not (Test-AllowedDownloadUrl $p.url)) {{ throw ('非法的 Strata 下载地址：' + $p.url) }}
  $exe = Join-Path $root ('Strata-' + $ver + '-windows-x64-setup.exe')
  $size = [int64]$p.size
  $rawDigest = if ($p.sha256) {{ ([string]$p.sha256).Trim().ToLower() }} else {{ '' }}
  if ($rawDigest -notmatch '^(?:sha256:)?([0-9a-f]{{64}})$') {{ throw 'Strata 发布清单缺少有效 sha256 校验值' }}
  $wantHash = $Matches[1]
  $ok = $false
  if (($size -gt 0) -and (Test-Path -LiteralPath $exe) -and ((Get-Item -LiteralPath $exe).Length -eq $size)) {{
    SetProg '校验' 100 '正在校验缓存安装包 sha256' $false $false $ver ''
    $cachedHash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLower()
    if ($cachedHash -eq $wantHash) {{
      $ok = $true
      SetProg '下载' 100 '安装包已存在，跳过下载' $false $false $ver ''
    }} else {{
      Remove-Item -LiteralPath $exe -Force -ErrorAction SilentlyContinue
    }}
  }}
  if (-not $ok) {{
    SetProg '下载' 0 ('Strata ' + $ver) $false $false $ver ''
    Get-File $p.url $exe $size '下载' $ver
    SetProg '校验' 100 '正在校验 sha256' $false $false $ver ''
    $h = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLower()
    if ($h -ne $wantHash) {{
      Remove-Item -LiteralPath $exe -Force -ErrorAction SilentlyContinue
      throw ('sha256 不匹配：' + $h)
    }}
  }}
  SetProg '安装' 100 '正在静默安装到程序目录' $false $false $ver ''
  # NSIS 规定 /D= 必须是最后一个参数且绝不能带引号，传单字符串可避免 PowerShell 对含空格路径自动加引号
  $proc = Start-Process -FilePath $exe -ArgumentList ('/S /D=' + $root) -Wait -PassThru
  if ($proc.ExitCode -ne 0) {{ throw ('安装器返回 ' + $proc.ExitCode) }}
  $cmd = Join-Path $root 'control\bin\strata.cmd'
  if (-not (Test-Path -LiteralPath $cmd)) {{ throw '安装完成但没找到 control\bin\strata.cmd' }}
  Remove-Item -LiteralPath $exe -Force -ErrorAction SilentlyContinue
  SetProg '完成' 100 ('已安装 Strata ' + $ver) $true $true $ver $root
}} catch {{
  SetProg '失败' 0 $_.Exception.Message $true $false '' ''
}}
"#,
            prog = prog,
            root = root,
            net_helpers = ps_net_helpers(),
            progress = progress_fn("strata"),
            download = download_fn()
        );
        let script = write_script("engine-strata.ps1", &body)?;
        write_initial_job("strata")?;
        if let Err(e) = run_hidden(&script) {
            clear_job();
            return Err(e);
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let body = build_unix_strata_install_script(&job_file().to_string_lossy());
        let script = write_unix_script("engine-strata.sh", &body)?;
        write_initial_job("strata")?;
        if let Err(e) = run_unix_script(&script) {
            clear_job();
            return Err(e);
        }
        Ok(())
    }
}

/// 路径里是否有 Strata 启动命令（Windows 认 `strata.cmd`，macOS/Linux 认 `strata` 或 `components/`，也支持直接指向可执行文件）。
pub fn has_strata_cmd(dir: &str) -> bool {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return false;
    }
    let base = std::path::Path::new(trimmed);
    #[cfg(target_os = "windows")]
    {
        if base.is_file() {
            return base
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| {
                    n.eq_ignore_ascii_case("strata.cmd") || n.eq_ignore_ascii_case("strata.exe")
                });
        }
        base.join("control").join("bin").join("strata.cmd").is_file()
            || base.join("bin").join("strata.cmd").is_file()
            || base.join("strata.cmd").is_file()
            || base.join("strata.exe").is_file()
    }
    #[cfg(not(target_os = "windows"))]
    {
        if base.is_file() {
            return base
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "strata");
        }
        base.join("control").join("bin").join("strata").is_file()
            || base.join("bin").join("strata").is_file()
            || base.join("strata").is_file()
            || base.join("components").is_dir()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_strata_install_script_contains_official_url_and_heartbeat() {
        let sh = build_unix_strata_install_script("/tmp/ai launcher/engine-job.json");
        assert!(sh.starts_with("#!/bin/sh\n"));
        assert!(sh.contains("trap '' HUP"));
        assert!(sh.contains("prog='/tmp/ai launcher/engine-job.json'"));
        assert!(sh.contains("https://github.com/Niko1221/Strata/releases/latest/download/install.sh"));
        assert!(sh.contains("hb_pid=$!"));
        assert!(sh.contains("mv -f \"$_tmp\" \"$prog\""));
    }

    #[test]
    fn unix_llama_update_script_contains_patterns_and_quarantine_strip() {
        let sh = build_unix_llama_update_script(
            "/tmp/ai launcher/engine-job.json",
            "/tmp/ai launcher/llamacpp",
            &["llama-b*-bin-macos-arm64.tar.gz", "llama-b*-bin-macos-arm64.zip"],
            "macOS Apple Silicon (Metal)",
        );
        assert!(sh.starts_with("#!/bin/sh\n"));
        assert!(sh.contains("verify_archive_hash"));
        assert!(sh.contains("touch \"$archive\""));
        assert!(sh.contains("llama-b*-bin-macos-arm64.tar.gz"));
        assert!(sh.contains("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=20"));
        assert!(sh.contains("dst=\"$root/latest\""));
        assert!(sh.contains("prev1=\"$root/prev-1\""));
        assert!(sh.contains("prev2=\"$root/prev-2\""));
        assert!(sh.contains("version.txt"));
        assert!(sh.contains("xattr -dr com.apple.quarantine"));
        assert!(sh.contains("hb_pid=$!"));
    }

    #[cfg(unix)]
    #[test]
    fn unix_llama_update_recovers_interrupted_install_backups_before_cleanup() {
        let td = std::env::temp_dir().join(format!("ai_launcher_recovery_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(td.join("latest")).unwrap();
        std::fs::write(td.join("latest").join("partial"), b"partial").unwrap();
        std::fs::create_dir_all(td.join("_rot_latest")).unwrap();
        std::fs::write(td.join("_rot_latest").join("llama-server"), b"old-server").unwrap();
        std::fs::write(td.join("_rot_latest").join("version.txt"), "b125").unwrap();

        let script = format!(
            "set -e\nroot={}\n{}\nrecover_llama_install\n",
            sh_quote(&td.display().to_string()),
            unix_llama_recovery_functions()
        );
        let output = Command::new("sh").arg("-c").arg(&script).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(std::fs::read(td.join("latest/llama-server")).unwrap(), b"old-server");
        assert_eq!(std::fs::read_to_string(td.join("latest/version.txt")).unwrap(), "b125");
        assert!(!td.join("_rot_latest").exists());

        let _ = std::fs::remove_dir_all(&td);
        for (dir, server, version) in [
            ("latest", b"new-server".as_slice(), Some("b126")),
            ("_rot_latest", b"rot-server".as_slice(), None),
            ("prev-1", b"prev-one".as_slice(), Some("b124")),
            ("prev-2", b"prev-two".as_slice(), Some("b123")),
        ] {
            let path = td.join(dir);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("llama-server"), server).unwrap();
            if let Some(version) = version {
                std::fs::write(path.join("version.txt"), version).unwrap();
            }
        }
        let output = Command::new("sh").arg("-c").arg(&script).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(std::fs::read(td.join("latest/llama-server")).unwrap(), b"new-server");
        assert_eq!(std::fs::read(td.join("prev-1/llama-server")).unwrap(), b"rot-server");
        assert_eq!(std::fs::read(td.join("prev-2/llama-server")).unwrap(), b"prev-one");
        assert!(!td.join("_rot_latest").exists());

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn has_strata_cmd_rejects_empty_and_missing_dir() {
        assert!(!has_strata_cmd(""));
        assert!(!has_strata_cmd("   "));
        assert!(!has_strata_cmd("/nonexistent/strata/dir/123456"));

        let td = std::env::temp_dir().join(format!("ai_launcher_strata_cmd_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();
        let bin = if cfg!(windows) { td.join("strata.cmd") } else { td.join("strata") };
        std::fs::write(&bin, b"echo ok").unwrap();
        assert!(has_strata_cmd(&bin.to_string_lossy()));
        let other = td.join("other.txt");
        std::fs::write(&other, b"nope").unwrap();
        assert!(!has_strata_cmd(&other.to_string_lossy()));
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn llama_tag_of_prefers_version_txt_and_falls_back_to_dirname() {
        let td = std::env::temp_dir().join(format!("ai_launcher_tag_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        let latest = td.join("latest");
        std::fs::create_dir_all(&latest).unwrap();
        std::fs::write(latest.join(LLAMA_VERSION_FILE), "b13089\n").unwrap();
        assert_eq!(llama_tag_of(&latest.to_string_lossy()), "b13089");
        assert_eq!(
            llama_tag_of(r"D:\llama\llama-b12833-windows-cuda135-x64"),
            "b12833"
        );
        // 嵌套子目录（如 build/bin）无 version.txt 时应向上回溯提取祖先目录中的 b<数字>
        assert_eq!(
            llama_tag_of("/opt/llama-b12833-macos-arm64/build/bin"),
            "b12833"
        );
        // 目录名中的 sub1 / lib2 / 十六进制提交哈希 b4f9a2c 不应被误识别为版本号
        assert_eq!(llama_tag_of("/opt/llama/sub1"), "");
        assert_eq!(llama_tag_of("/opt/llama/lib2"), "");
        assert_eq!(llama_tag_of("/opt/llama/llama-b4f9a2c"), "");
        assert_eq!(llama_tag_of("/opt/llama/llama-b4f9a2c-b12833"), "b12833");
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn rotate_llama_install_dir_caps_at_three_and_handles_reinstall_and_gaps() {
        let td = std::env::temp_dir().join(format!("ai_launcher_rot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();

        let mk_src = |name: &str| {
            let p = td.join(name);
            std::fs::create_dir_all(&p).unwrap();
            let bin = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
            std::fs::write(p.join(bin), name.as_bytes()).unwrap();
            p
        };

        // 依次安装 b1 -> b2 -> b3 -> b4：始终最多保留 3 份，latest 总是最新
        let s1 = mk_src("_src1");
        let dst = rotate_llama_install_dir(&td, &s1, "b100").unwrap();
        assert_eq!(dst, td.join("latest"));
        assert_eq!(llama_tag_of(&td.join("latest").to_string_lossy()), "b100");
        assert!(!td.join("prev-1").exists());

        let s2 = mk_src("_src2");
        rotate_llama_install_dir(&td, &s2, "b101").unwrap();
        assert_eq!(llama_tag_of(&td.join("latest").to_string_lossy()), "b101");
        assert_eq!(llama_tag_of(&td.join("prev-1").to_string_lossy()), "b100");

        let s3 = mk_src("_src3");
        rotate_llama_install_dir(&td, &s3, "b102").unwrap();
        assert_eq!(llama_tag_of(&td.join("latest").to_string_lossy()), "b102");
        assert_eq!(llama_tag_of(&td.join("prev-1").to_string_lossy()), "b101");
        assert_eq!(llama_tag_of(&td.join("prev-2").to_string_lossy()), "b100");

        let s4 = mk_src("_src4");
        rotate_llama_install_dir(&td, &s4, "b103").unwrap();
        assert_eq!(llama_tag_of(&td.join("latest").to_string_lossy()), "b103");
        assert_eq!(llama_tag_of(&td.join("prev-1").to_string_lossy()), "b102");
        assert_eq!(llama_tag_of(&td.join("prev-2").to_string_lossy()), "b101");

        // 同版本号重装 b103：prev-1 / prev-2 保持不变，不被顶掉
        let s4_re = mk_src("_src4_re");
        rotate_llama_install_dir(&td, &s4_re, "b103").unwrap();
        assert_eq!(llama_tag_of(&td.join("latest").to_string_lossy()), "b103");
        assert_eq!(llama_tag_of(&td.join("prev-1").to_string_lossy()), "b102");
        assert_eq!(llama_tag_of(&td.join("prev-2").to_string_lossy()), "b101");

        // 手动删掉 prev-1 再升级 b104：prev-2 应原样保留，latest 进入 prev-1
        delete_llama_version_in(&td, &td.join("prev-1")).unwrap();
        assert!(!td.join("prev-1").exists());
        let s5 = mk_src("_src5");
        rotate_llama_install_dir(&td, &s5, "b104").unwrap();
        assert_eq!(llama_tag_of(&td.join("latest").to_string_lossy()), "b104");
        assert_eq!(llama_tag_of(&td.join("prev-1").to_string_lossy()), "b103");
        assert_eq!(llama_tag_of(&td.join("prev-2").to_string_lossy()), "b101");

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn list_and_delete_llama_versions_safety() {
        let td = std::env::temp_dir().join(format!("ai_launcher_list_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(td.join("downloads")).unwrap();
        std::fs::write(td.join("downloads").join("llama.zip"), b"123").unwrap();

        let bin = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
        for (dir, ver) in [
            ("latest", Some("b200")),
            ("prev-1", Some("b199")),
            ("llama-b190-win", None),
        ] {
            let p = td.join(dir);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join(bin), b"bin").unwrap();
            if let Some(v) = ver {
                std::fs::write(p.join(LLAMA_VERSION_FILE), v).unwrap();
            }
        }

        let list = list_llama_versions_in(&td);
        assert_eq!(list.len(), 3, "{list:?}");
        assert_eq!(list[0].slot_name, "latest");
        assert_eq!(list[0].tag, "b200");
        assert!(!list[0].is_legacy);
        assert_eq!(list[1].slot_name, "prev-1");
        assert_eq!(list[1].tag, "b199");
        assert!(!list[1].is_legacy);
        assert_eq!(list[2].slot_name, "llama-b190-win");
        assert_eq!(list[2].tag, "b190");
        assert!(list[2].is_legacy);

        assert!(delete_llama_version_in(&td, &td.join("downloads")).is_err());
        assert!(delete_llama_version_in(&td, &td).is_err());
        delete_llama_version_in(&td, &td.join("prev-1")).unwrap();
        assert!(!td.join("prev-1").exists());

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn win_llama_update_script_pairs_cuda_runtime_and_caches_separately() {
        let ps = build_win_llama_update_script(
            r"C:\Users\demo\AppData\Local\ai-launcher\engine-job.json",
            r"D:\ai-launcher\llamacpp",
            "@('llama-b*-bin-win-cuda-13.*-x64.zip', 'llama-b*-bin-win-cuda-12.*-x64.zip')",
            "CUDA 13+",
        );
        assert!(ps.contains("cudart-llama-bin-win-"));
        assert!(ps.contains("-bin-win-(cuda-[^-]+)-(x64|arm64)\\.zip$"));
        assert!(ps.contains("$cudartZip"));
        assert!(ps.contains("Expand-Archive -LiteralPath $cudartZip -DestinationPath $rtTmp -Force"));
        assert!(ps.contains("$_.Name -like 'llama-*'"));
        assert!(ps.contains("$_.Name -like 'cudart-*'"));
        assert!(ps.contains("function Test-LlamaInstall"));
        assert!(ps.contains("function Test-LlamaBackup"));
        assert!(ps.contains("if (-not (Test-LlamaInstall $dst))"));
        assert!(ps.contains("Move-Item -LiteralPath $restore -Destination $dst -Force"));
        assert!(ps.contains("if (Test-LlamaBackup $rotTmp)"));
        assert!(ps.contains("($pick.size -gt 0)"));
        assert!(ps.contains("($cudartPick.size -gt 0)"));
        assert!(ps.contains("$sameTag = (-not [string]::IsNullOrEmpty($oldTag)) -and ($oldTag -eq $pick.tag)\n  if (Test-Path -LiteralPath $bak)"));
        assert!(ps.contains("if (Test-Path -LiteralPath $bak) { throw ('无法清理旧备份目录：'"));
        assert!(ps.contains("if (Test-Path -LiteralPath $rotTmp) { throw ('无法清理临时轮转目录：'"));
        // 历史槽位轮转必须在提交 $installed = $true 后的独立 try/catch 内，绝不能触发 $dst 回滚
        let installed_pos = ps.find("$installed = $true").unwrap();
        let catch_pos = installed_pos + ps[installed_pos..].find("} catch {").unwrap();
        let rotate_pos = ps.find("if ($installed -and $hadLatest -and (Test-Path -LiteralPath $rotTmp))").unwrap();
        assert!(rotate_pos > catch_pos, "rotation must be outside install rollback catch");
        assert!(ps.contains("if (-not (Test-Path -LiteralPath $prev2))"));
        assert!(ps.contains("if (-not (Test-Path -LiteralPath $prev1))"));

        let sh = build_unix_llama_update_script(
            "/tmp/job.json",
            "/tmp/llamacpp",
            &["llama-b*-bin-macos-arm64.tar.gz"],
            "macOS",
        );
        assert!(sh.contains("[ ! -e \"$prev2\" ] && [ ! -L \"$prev2\" ]"));
        assert!(sh.contains("[ ! -e \"$prev1\" ] && [ ! -L \"$prev1\" ]"));
        assert!(sh.contains("warning: 无法删除旧槽位"));
    }

    #[test]
    fn llama_cuda_runtime_ok_detects_missing_and_present_dlls() {
        let td = std::env::temp_dir().join(format!("ai_launcher_cudart_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();

        // 非 CUDA 构建（无 ggml-cuda.dll）直接视为就绪
        std::fs::write(td.join("llama-server.exe"), b"bin").unwrap();
        assert!(llama_dir_cuda_runtime_ok_in(&td, &[]));

        // 存在 ggml-cuda.dll 但缺少 cublas64 / cublasLt64 / cudart64 时返回 false
        std::fs::write(td.join("ggml-cuda.dll"), b"cuda").unwrap();
        assert!(!llama_dir_cuda_runtime_ok_in(&td, &[]));

        // 只放部分 DLL 仍算不完整
        std::fs::write(td.join("cudart64_13.dll"), b"rt").unwrap();
        assert!(!llama_dir_cuda_runtime_ok_in(&td, &[]));

        // 三件套齐备（同目录）则返回 true
        std::fs::write(td.join("cublas64_13.dll"), b"bl").unwrap();
        std::fs::write(td.join("cublasLt64_13.dll"), b"lt").unwrap();
        assert!(llama_dir_cuda_runtime_ok_in(&td, &[]));

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_extract_b_tag_uppercase_and_read_version_txt_bom() {
        assert_eq!(extract_b_tag("llama-B8500-bin-win-cuda.zip"), Some("b8500".into()));
        let td = std::env::temp_dir().join(format!("ai_launcher_ver_bom_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();
        std::fs::write(td.join("version.txt"), "\u{FEFF}b8500\r\n").unwrap();
        assert_eq!(read_version_txt(&td).as_deref(), Some("b8500"));
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn fail_closed_sha256_and_https_hardening_in_generated_scripts() {
        let ps = build_win_llama_update_script(
            r"C:\job.json",
            r"D:\llamacpp",
            "@('llama-b*-bin-win-cpu-x64.zip')",
            "CPU",
        );
        assert!(ps.contains("if ($digest -notmatch '^(?:sha256:)?([0-9a-fA-F]{64})$') {\n    return $false\n  }"));
        assert!(ps.contains("Test-AllowedDownloadUrl"));
        assert!(ps.contains("Test-ZipEntriesSafe"));
        assert!(ps.contains("New-LauncherWebProxy"));
        assert!(ps.contains("NetworkCredential"));
        assert!(ps.contains("$handler.UseProxy = $false"));
        assert!(ps.contains("[System.Net.WebRequest]::DefaultWebProxy = $null"));
        assert!(ps.contains("ReadAsync"));
        assert!(ps.contains("CancellationTokenSource(45000)"));

        let sh_llama = build_unix_llama_update_script(
            "/tmp/job.json",
            "/tmp/llamacpp",
            &["llama-b*-bin-ubuntu-x64.tar.gz"],
            "Linux CPU",
        );
        assert!(sh_llama.contains("[ \"${#want_hash}\" = \"64\" ] || return 1"));
        assert!(sh_llama.contains("validate_archive_entries"));
        assert_eq!(
            sh_llama.matches("--proto =https --proto-redir =https").count(),
            3,
            "all 3 curl invocations in unix llama script must enforce HTTPS"
        );
        assert!(sh_llama.contains("release-assets.githubusercontent.com"));

        let sh_strata = build_unix_strata_install_script("/tmp/job.json");
        assert!(sh_strata.contains("--proto =https --proto-redir =https"));
        assert!(sh_strata.contains("utf8_trunc_120"));
        assert!(!sh_strata.contains("cut -c 1-120"));
        assert!(sh_strata.contains("HTML/XML"));
    }
}
