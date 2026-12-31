//! Strata 引擎定位、组件扫描、版本与架构支持探测。

use super::*;

// ============ Strata 引擎探测（跨平台） ============

/// Strata 引擎探测结果。
#[derive(Clone, Debug, Default)]
pub struct StrataInfo {
    /// 安装根目录（如 ~/.local/share/strata）
    pub root: String,
    /// 版本号（如 0.2.22 或 build 0.1.69）。探测时真的会跑 `--version` 填充，
    /// 结果完整性保留（设置页后续展示），当前暂无读者。
    #[allow(dead_code)]
    pub version: String,
    /// 可执行文件路径（strata.cmd / strata.exe）
    pub bin: String,
}

impl StrataInfo {
    /// 带目录提示的探测：设置页填了 strata 目录时优先用那里的可执行文件。
    pub fn probe_with_hint(hint: Option<&str>) -> Self {
        // 1. 找 strata 命令（显式目录 → 注册表 → 常见安装位置 → PATH）
        let bin = find_strata_bin(hint);

        // 2. 读版本（.cmd 必须经 cmd /c 才能执行）
        let version = match &bin {
            Some(b) => {
                let out = run_strata_cmd(b, &["--version"]);
                parse_strata_version(&out)
            }
            None => String::new(),
        };

        // 3. 解析安装根目录（从 bin 路径往上找含 "strata" 的目录）
        let root = match &bin {
            Some(b) => infer_strata_root(b),
            None => String::new(),
        };

        StrataInfo {
            root,
            version,
            bin: bin.unwrap_or_default(),
        }
    }
}


/// 从注册表的卸载信息里读 strata 的安装目录。
/// 通过 UTF-8 PowerShell 读取，避免中文用户名在 `reg.exe` OEM/GBK 编码下变乱码。
#[cfg(target_os = "windows")]
fn strata_install_from_registry() -> Option<String> {
    let ps = "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
$roots=@('HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall','HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall'); \
foreach($r in $roots){ \
  $direct = Join-Path $r 'Strata'; \
  if(Test-Path $direct){ $v=(Get-ItemProperty $direct -ErrorAction SilentlyContinue).InstallLocation; if($v){ Write-Output $v; exit 0 } } \
}; \
foreach($r in $roots){ \
  if(Test-Path $r){ \
    foreach($k in (Get-ChildItem $r -ErrorAction SilentlyContinue)){ \
      $p = Get-ItemProperty $k.PSPath -ErrorAction SilentlyContinue; \
      if(($k.PSChildName -like '*Strata*' -or $p.DisplayName -like '*Strata*') -and $p.InstallLocation){ Write-Output $p.InstallLocation; exit 0 } \
    } \
  } \
}";
    let out = run_stdout(&crate::proc::sys_tool("powershell"), &["-NoProfile", "-NonInteractive", "-Command", ps]);
    for line in out.lines() {
        let v = line.trim().trim_matches('"').trim();
        if !v.is_empty() {
            return Some(v.to_string());
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn strata_install_from_registry() -> Option<String> {
    None
}

type StrataBinCache = std::sync::RwLock<Option<(Option<String>, Option<String>)>>;

pub(super) fn strata_bin_cache() -> &'static StrataBinCache {
    static CACHE: std::sync::OnceLock<StrataBinCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(None))
}

/// 找 strata 可执行文件（带进程内缓存，修改 Strata 目录或安装后失效）。
pub(super) fn find_strata_bin(hint: Option<&str>) -> Option<String> {
    let hint_key = hint.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    {
        let g = strata_bin_cache().read().unwrap_or_else(|e| e.into_inner());
        if let Some((ref cached_hint, ref cached_bin)) = *g {
            if cached_hint == &hint_key {
                return cached_bin.clone();
            }
        }
    }
    let gen0 = STRATA_ARCHS_GEN.load(std::sync::atomic::Ordering::SeqCst);
    let found = find_strata_bin_uncached(hint);
    {
        let mut g = strata_bin_cache().write().unwrap_or_else(|e| e.into_inner());
        if STRATA_ARCHS_GEN.load(std::sync::atomic::Ordering::SeqCst) == gen0 {
            *g = Some((hint_key, found.clone()));
        }
    }
    found
}

pub(super) fn find_strata_bin_uncached(hint: Option<&str>) -> Option<String> {
    use std::path::{Path, PathBuf};

    // 新版 strata 的 CLI 是 control\bin\strata.cmd，引擎才是 strata.exe。
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["strata.cmd", "strata.exe", "strata.bat", "strata"]
    } else {
        &["strata"]
    };

    /// 在一个目录里找：直接、bin/、control/bin/、term/bin/、以及版本子目录
    fn look_in_dir(dir: &Path, names: &[&str]) -> Option<String> {
        let mut tries: Vec<PathBuf> = vec![dir.to_path_buf()];
        for sub in [&["bin"][..], &["control", "bin"][..], &["control"][..], &["term", "bin"][..]] {
            let mut p = dir.to_path_buf();
            for seg in sub {
                p = p.join(seg);
            }
            tries.push(p);
        }
        for t in &tries {
            for n in names {
                let cand = t.join(n);
                if cand.is_file() {
                    return Some(cand.display().to_string());
                }
            }
        }
        // 版本号子目录：engine-0.1.69 / 0.1.100 之类，按数值版本号降序
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut subs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            subs.sort_by(|a, b| {
                let ka = version_sort_key(&a.file_name().unwrap_or_default().to_string_lossy());
                let kb = version_sort_key(&b.file_name().unwrap_or_default().to_string_lossy());
                kb.cmp(&ka).then_with(|| b.cmp(a))
            });
            for sub in subs {
                if !sub.is_dir() {
                    continue;
                }
                for t in [sub.clone(), sub.join("bin"), sub.join("control").join("bin")] {
                    for n in names {
                        let cand = t.join(n);
                        if cand.is_file() {
                            return Some(cand.display().to_string());
                        }
                    }
                }
            }
        }
        None
    }

    // 0. 设置页指定的目录或可执行文件优先
    if let Some(dir) = hint {
        let d = dir.trim();
        if !d.is_empty() {
            let hp = Path::new(d);
            if hp.is_file() {
                if let Some(fname) = hp.file_name().and_then(|n| n.to_str()) {
                    if names.iter().any(|n| fname.eq_ignore_ascii_case(n)) {
                        return Some(hp.display().to_string());
                    }
                }
            } else if hp.is_dir() {
                if let Some(p) = look_in_dir(hp, names) {
                    return Some(p);
                }
            }
        }
    }

    // 1. 注册表里的安装目录（最准）
    if let Some(root) = strata_install_from_registry() {
        if let Some(p) = look_in_dir(Path::new(&root), names) {
            return Some(p);
        }
    }

    // 2. ~/.local/bin（Linux / macOS 常见安装位置）及 macOS Homebrew / Application Support
    if let Some(home) = std::env::var_os("HOME") {
        for n in names {
            let path = PathBuf::from(&home).join(".local").join("bin").join(n);
            if path.is_file() {
                return Some(path.display().to_string());
            }
        }
        #[cfg(target_os = "macos")]
        {
            let app_sup = PathBuf::from(&home)
                .join("Library")
                .join("Application Support")
                .join("Strata");
            if let Some(p) = look_in_dir(&app_sup, names) {
                return Some(p);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            for n in names {
                let path = Path::new(dir).join(n);
                if path.is_file() {
                    return Some(path.display().to_string());
                }
            }
        }
    }

    // 3. Windows 常见安装目录（Programs\Strata 是当前版本装的地方）
    #[cfg(target_os = "windows")]
    {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(v) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(&v).join("Programs").join("Strata"));
            dirs.push(PathBuf::from(&v).join("Programs").join("strata"));
            dirs.push(PathBuf::from(&v).join("Strata"));
            dirs.push(PathBuf::from(&v).join("strata"));
        }
        if let Some(v) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(&v).join("strata"));
        }
        for drive in ["C:", "D:", "E:"] {
            dirs.push(PathBuf::from(format!("{}{}strata-official", drive, "\\")));
            dirs.push(PathBuf::from(format!("{}{}Strata", drive, "\\")));
            dirs.push(PathBuf::from(format!("{}{}strata", drive, "\\")));
        }
        for d in dirs {
            if let Some(p) = look_in_dir(&d, names) {
                return Some(p);
            }
        }
    }

    // 4. PATH
    for n in names {
        #[cfg(target_os = "windows")]
        let out = run_stdout(&crate::proc::sys_tool("where"), &[n]);
        #[cfg(not(target_os = "windows"))]
        let out = run_stdout("sh", &["-c", &format!("command -v {}", n)]);
        if let Some(p) = out.lines().next().map(|s| s.trim().to_string()) {
            if !p.is_empty() && Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// 从 `strata --version` 输出解析版本号。
/// 格式：`strata 0.2.22 (build 0.1.69; python 3.12.15 ...)`
pub(super) fn parse_strata_version(out: &str) -> String {
    // `strata --version` 实际输出：`strata 0.2.22 (build 0.1.69; python 3.12.15 at ...)`
    // 0.2.22 是应用（CLI/桌面壳）版本，0.1.69 才是真正跑推理的引擎 build，
    // 引擎 exe 在 components/engine/0.1.69-windows-x86_64-cuda-cuda12/strata.exe。
    // 两个都报出来，免得看到 `0.2.22` 又看到引擎日志里的 `0.1.69` 对不上。
    let mut app = String::new();
    let mut build = String::new();
    for line in out.lines() {
        let line = line.trim();
        if app.is_empty() {
            if let Some(rest) = line.strip_prefix("strata ") {
                let v: String = rest
                    .trim_start_matches(['v', 'V'])
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect::<String>()
                    .trim_end_matches('.')
                    .to_string();
                if !v.is_empty() {
                    app = v;
                }
            }
        }
        if build.is_empty() {
            if let Some(idx) = line.find("build ") {
                let rest = &line[idx + 6..];
                let v: String = rest
                    .trim_start_matches(['v', 'V'])
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect::<String>()
                    .trim_end_matches('.')
                    .to_string();
                if !v.is_empty() {
                    build = v;
                }
            }
        }
    }
    match (app.is_empty(), build.is_empty()) {
        (false, false) => format!("{} · 引擎 {}", app, build),
        (false, true) => app,
        (true, false) => format!("build {}", build),
        (true, true) => String::new(),
    }
}

/// 从 bin 路径推断安装根目录：往上找名字含 "strata" 的目录。
pub(super) fn infer_strata_root(bin: &str) -> String {
    let path = std::path::Path::new(bin);
    if let Some(parent) = path.parent() {
        if parent.file_name().and_then(|n| n.to_str()) == Some("bin") {
            if let Some(local) = parent.parent() {
                if local.file_name().and_then(|n| n.to_str()) == Some(".local") {
                    let sibling = local.join("share").join("strata");
                    if sibling.is_dir() {
                        return sibling.display().to_string();
                    }
                }
            }
        }
    }
    let mut fallback: Option<String> = None;
    let mut cur = path.parent();
    while let Some(dir) = cur {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let lower = name.to_ascii_lowercase();
        // 安装根目录本身（优先最外层或含 strata 的目录，跳过 engine-*）
        if lower.contains("strata") && !lower.starts_with("engine") {
            return dir.display().to_string();
        }
        if fallback.is_none()
            && (lower.starts_with("engine-")
                || lower.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false))
        {
            if let Some(parent) = dir.parent() {
                let pname = parent.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !pname.is_empty() {
                    fallback = Some(parent.display().to_string());
                }
            }
        }
        // ~/.local/share/strata/terminal/current/bin
        if name.eq_ignore_ascii_case("share") {
            let strata = dir.join("strata");
            if strata.is_dir() {
                return strata.display().to_string();
            }
        }
        cur = dir.parent();
    }
    fallback.unwrap_or_default()
}

/// 单个分系列/几何引擎（`shape_engines[]`）的最新版本状态。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StrataShapeUpdate {
    pub shape: String,
    pub title: String,
    pub component: String,
    pub installed: String,
    pub offered: String,
    /// `strata update --check` 返回的状态（如 `available` / `current` / `none-for-this-pc`）
    pub status: String,
    /// 附加说明（如签名 feed 撤回 `withdrawn` 或自动回滚等待新版的原因）
    pub note: String,
}

impl StrataShapeUpdate {
    pub fn outdated(&self) -> bool {
        let st = self.status.trim().to_ascii_lowercase();
        if !st.is_empty() && st != "available" && st != "update-available" && st != "installed" {
            return false;
        }
        StrataLatest::version_outdated(&self.offered, &self.installed)
    }
}

/// Strata 最新版本查询结果。
#[derive(Clone, Debug, Default)]
pub struct StrataLatest {
    /// feed 里给这台机器选的引擎版本（Qwen3.8 / Qwen3.6 主引擎）
    pub engine_installed: String,
    pub engine_offered: String,
    /// 分系列/几何引擎（如 `q4_lite` / `nemochonk` / `inkling2`）
    pub shape_engines: Vec<StrataShapeUpdate>,
    /// Control 组件
    pub control_installed: String,
    pub control_offered: String,
    /// 桌面 App 的最新版本
    pub app_offered: String,
    /// 签名 feed 的序号，用来确认这次真的读到了 feed
    pub feed_sequence: u64,
    /// 这次走的是哪条路：`strata feed` 还是 `github api`
    pub via: String,
}

impl StrataLatest {
    fn version_outdated(offered: &str, installed: &str) -> bool {
        let off = offered.trim();
        let ins = installed.trim();
        if off.is_empty() {
            return false;
        }
        if ins.is_empty() {
            return true;
        }
        let off_key = version_sort_key(off);
        let ins_key = version_sort_key(ins);
        if !off_key.is_empty() && !ins_key.is_empty() {
            return is_newer_version(off, ins);
        }
        off.trim_start_matches(['v', 'V']) != ins.trim_start_matches(['v', 'V'])
    }

    pub fn engine_outdated(&self) -> bool {
        Self::version_outdated(&self.engine_offered, &self.engine_installed)
    }

    pub fn control_outdated(&self) -> bool {
        Self::version_outdated(&self.control_offered, &self.control_installed)
    }
}

/// 把 Strata 分引擎几何代号映射为用户易懂的模型系列名称。
pub fn strata_shape_display_name(shape: &str) -> String {
    match shape.trim().to_ascii_lowercase().as_str() {
        "" => "Qwen4 / Qwen3.8 / Qwen3.6 主引擎".to_string(),
        "q4_lite" => "Qwen4-35B-A3B".to_string(),
        "glimmer" => "Muse-Glimmer 1.5 30B (glimmer)".to_string(),
        "inkling2" => "Inkling-2-Mini (inkling2)".to_string(),
        "hy4" => "Hy4.1-Flash (hy4)".to_string(),
        "ling32" => "Ling-3.2-Air (ling32)".to_string(),
        "dsv41" => "DeepSeek-V4.1-Flash (dsv41)".to_string(),
        "nemochonk" => "NemoChonk-Nano-95B-A7B (nemochonk)".to_string(),
        other => format!("{} 专用引擎", other),
    }
}

/// 已知由 Strata 负责（含各模型系列专用引擎）的架构标识。
pub fn is_known_strata_arch(arch: &str) -> bool {
    matches!(
        arch.trim().to_ascii_lowercase().as_str(),
        "qwen4exp"
            | "qwen4exp_q4_lite"
            | "qwen4_moe"
            | "qwen35moe"
            | "muse-glimmer"
            | "muse_glimmer"
            | "glimmer"
            | "inkling2"
            | "inkling2_loop"
            | "hy4flash"
            | "hy_v4_flash"
            | "hy4-flash"
            | "hy4_flash"
            | "hy4.1-flash"
            | "hy4.1_flash"
            | "hy4.1"
            | "hy4"
            | "ling32"
            | "dsv41"
            | "deepseek41"
            | "nemochonk"
    )
}

/// 一套已安装的 Strata 引擎。
///
/// Strata 按模型系列/架构分引擎：
/// - 主引擎：`components/engine/<variant>`（Qwen3.8 / Swift / Coder / Qwen3.6）
/// - 分系列/几何引擎：`components/shapes/<shape>/engine/<variant>`（q4_lite / inkling2 / hy4 / ling32 / nemochonk）
/// - DeepSeek 引擎：`engine-dsv41/<variant>`
#[derive(Clone, Debug)]
pub struct StrataEngine {
    /// 友好归属名（如 "Qwen3.8 / Qwen3.6 主引擎"、"Qwen4-35B-A3B (q4_lite)"、"Inkling-2-Mini (inkling2)"）
    pub family: String,
    /// 几何/架构代号（主引擎为空 ""，分引擎如 "q4_lite" / "inkling2" / "hy4" / "ling32" / "dsv41"）
    pub shape: String,
    /// 组件 ID（来自 engine-component.json 的 id，如 "strata-engine" / "strata-q4-lite" / "strata-inkling"）
    pub component_id: String,
    /// 后端与变体标签（如 "cuda / cuda13"）
    pub backend: String,
    /// 目录内包含的所有推理引擎可执行文件名（已排除 strata-vision）
    pub programs: Vec<String>,
    /// 版本号（优先取 engine-component.json version，否则目录名首段）
    pub version: String,
    /// 入口引擎 exe 完整路径
    pub path: String,
    /// 变体目录名，如 "0.1.77-windows-x86_64-cuda-cuda13"
    pub variant: String,
}

impl StrataEngine {
    /// 主引擎（覆盖 Qwen3.8 / Swift / Qwen3.6 等使用标准 Strata 引擎的模型）
    pub fn is_primary(&self) -> bool {
        self.shape.is_empty()
    }
}

fn is_executable_strata_bin(p: &std::path::Path) -> bool {
    if !p.is_file() {
        return false;
    }
    let Some(fname) = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) else {
        return false;
    };
    if !fname.starts_with("strata") || fname.starts_with("strata-vision") {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        matches!(ext.as_str(), "exe" | "cmd" | "bat")
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
}

/// 检查单个 Strata 引擎包目录（读取 engine-component.json、排除 strata-vision、收集全部引擎程序）。
pub(crate) fn inspect_strata_engine_dir(dir: &std::path::Path, default_shape: &str) -> Option<StrataEngine> {
    if !dir.is_dir() {
        return None;
    }
    let dir_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();

    let mut manifest_id = String::new();
    let mut manifest_ver = String::new();
    let mut manifest_entry = String::new();
    let mut manifest_shape = String::new();
    let mut backend_str = String::new();
    let mut variant_str = String::new();

    if let Ok(raw) = std::fs::read_to_string(dir.join("engine-component.json")) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{FEFF}')) {
            manifest_id = v.get("id").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            manifest_ver = v.get("version").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            manifest_entry = v.get("entrypoint").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            manifest_shape = v.get("shape").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            backend_str = v.get("backend").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            variant_str = v.get("variant").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        }
    }

    let shape = if default_shape.trim().is_empty() {
        manifest_shape
    } else {
        default_shape.trim().to_string()
    };

    let mut programs: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if is_executable_strata_bin(&p) {
                if let Some(n) = p.file_name().and_then(|x| x.to_str()) {
                    programs.push(n.to_string());
                }
            }
        }
    }
    programs.sort_by_key(|a| a.to_ascii_lowercase());
    programs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

    let ext_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
    let mut candidates: Vec<String> = Vec::new();
    if !manifest_entry.is_empty()
        && !manifest_entry.contains(['/', '\\'])
        && manifest_entry != "."
        && manifest_entry != ".."
        && !manifest_entry.to_ascii_lowercase().starts_with("strata-vision")
    {
        candidates.push(manifest_entry.clone());
        if !ext_suffix.is_empty() && !manifest_entry.to_ascii_lowercase().ends_with(ext_suffix) {
            candidates.push(format!("{}{}", manifest_entry, ext_suffix));
        }
    }
    if !shape.is_empty() {
        let hyphen = shape.replace('_', "-");
        candidates.push(format!("strata-{}{}", hyphen, ext_suffix));
        candidates.push(format!("strata-{}{}", shape, ext_suffix));
        if shape == "inkling2" {
            candidates.push(format!("strata-inkling{}", ext_suffix));
        }
        if !manifest_id.is_empty() {
            candidates.push(format!("{}{}", manifest_id, ext_suffix));
        }
    }
    candidates.push(format!("strata{}", ext_suffix));

    let mut chosen_exe: Option<std::path::PathBuf> = None;
    for cand in &candidates {
        let p = dir.join(cand);
        if is_executable_strata_bin(&p) {
            chosen_exe = Some(p);
            break;
        }
    }
    if chosen_exe.is_none() {
        if let Some(first) = programs.first() {
            chosen_exe = Some(dir.join(first));
        }
    }
    let exe = chosen_exe?;

    let component_id = if !manifest_id.is_empty() {
        manifest_id
    } else if shape.is_empty() {
        "strata-engine".to_string()
    } else if shape == "inkling2" {
        "strata-inkling".to_string()
    } else {
        format!("strata-{}", shape.replace('_', "-"))
    };
    let version = if !manifest_ver.is_empty() {
        manifest_ver
    } else {
        version_from_dir(&dir_name)
    };
    let backend = match (backend_str.is_empty(), variant_str.is_empty()) {
        (false, false) if !variant_str.eq_ignore_ascii_case(&backend_str) => {
            format!("{} / {}", backend_str, variant_str)
        }
        (false, _) => backend_str,
        (true, false) => variant_str,
        _ => String::new(),
    };

    Some(StrataEngine {
        family: strata_shape_display_name(&shape),
        shape,
        component_id,
        backend,
        programs,
        version,
        path: exe.to_string_lossy().to_string(),
        variant: dir_name,
    })
}

/// 列出本机所有已安装的 Strata 引擎：主引擎 + 各模型系列分引擎 + DeepSeek-V4.1 引擎。
pub fn list_strata_engines() -> Vec<StrataEngine> {
    let mut out = Vec::new();
    let Some(comp) = strata_components_dir() else {
        return out;
    };

    // 1. 主引擎：components/engine/<variant>/
    let eng_root = comp.join("engine");
    if let Ok(rd) = std::fs::read_dir(&eng_root) {
        for e in rd.flatten() {
            if let Some(item) = inspect_strata_engine_dir(&e.path(), "") {
                out.push(item);
            }
        }
    }

    // 2. 分系列/几何引擎：components/shapes/<shape>/engine/<variant>/
    let shapes = comp.join("shapes");
    if let Ok(rd) = std::fs::read_dir(&shapes) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            let shape = e.file_name().to_string_lossy().to_string();
            let eng = p.join("engine");
            if let Ok(rd2) = std::fs::read_dir(&eng) {
                for v in rd2.flatten() {
                    if let Some(item) = inspect_strata_engine_dir(&v.path(), &shape) {
                        out.push(item);
                    }
                }
            }
        }
    }

    // 3. DeepSeek-V4.1 专用引擎：<data>/engine-dsv41/<variant>/ 或 components/engine-dsv41/<variant>/
    let mut dsv_dirs = vec![comp.join("engine-dsv41")];
    if let Some(parent) = comp.parent() {
        dsv_dirs.push(parent.join("engine-dsv41"));
    }
    for dsv_root in dsv_dirs {
        if let Ok(rd) = std::fs::read_dir(&dsv_root) {
            for v in rd.flatten() {
                if let Some(item) = inspect_strata_engine_dir(&v.path(), "dsv41") {
                    if !out.iter().any(|x| x.path.eq_ignore_ascii_case(&item.path)) {
                        out.push(item);
                    }
                }
            }
        }
    }

    // 排序：主引擎优先，随后按 shape 分组、同系列优先按 manifest/目录版本号降序
    out.sort_by(|a, b| {
        b.is_primary()
            .cmp(&a.is_primary())
            .then_with(|| a.shape.cmp(&b.shape))
            .then_with(|| version_sort_key(&b.version).cmp(&version_sort_key(&a.version)))
            .then_with(|| version_sort_key(&b.variant).cmp(&version_sort_key(&a.variant)))
            .then_with(|| b.variant.cmp(&a.variant))
    });
    out
}

/// 从引擎目录名（"0.1.70-windows-x86_64-cuda-cuda12"）取出版本号。
pub(super) fn version_from_dir(name: &str) -> String {
    name.split(['-', '_']).next().unwrap_or(name).to_string()
}

fn strata_hint_cell() -> &'static std::sync::RwLock<Option<String>> {
    static HINT: std::sync::OnceLock<std::sync::RwLock<Option<String>>> =
        std::sync::OnceLock::new();
    HINT.get_or_init(|| std::sync::RwLock::new(None))
}

/// 更新进程内 Strata 安装目录提示（同步清空架构探测缓存，使自定义路径立即生效）。
pub fn set_strata_hint(path: &str) {
    let trimmed = path.trim();
    let next = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    };
    *strata_hint_cell().write().unwrap_or_else(|e| e.into_inner()) = next;
    invalidate_strata_archs_cache();
}

/// 读取当前进程内 Strata 安装目录提示。
pub fn current_strata_hint() -> Option<String> {
    strata_hint_cell()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Strata 组件目录：`hint/components` 或 `%LOCALAPPDATA%\Strata\components` / `~/.local/share/strata/components`。
fn strata_components_dir() -> Option<std::path::PathBuf> {
    let hint = current_strata_hint();
    strata_components_dir_with_hint(hint.as_deref())
}

pub(crate) fn strata_components_dir_with_hint(hint: Option<&str>) -> Option<std::path::PathBuf> {
    if let Some(h) = hint {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            let hp = std::path::PathBuf::from(trimmed);
            if hp
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("components"))
                && hp.is_dir()
            {
                return Some(hp);
            }
            let mut cur: Option<&std::path::Path> = Some(hp.as_path());
            for _ in 0..5 {
                let Some(dir) = cur else { break };
                let comp = dir.join("components");
                if comp.is_dir() {
                    return Some(comp);
                }
                cur = dir.parent();
            }
        }
    }
    if let Ok(v) = std::env::var("STRATA_COMPONENTS_DIR") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            let p = std::path::PathBuf::from(trimmed);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(la) = std::env::var("LOCALAPPDATA") {
        let p = std::path::PathBuf::from(la).join("Strata").join("components");
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let p = std::path::PathBuf::from(&home)
            .join(".local")
            .join("share")
            .join("strata")
            .join("components");
        if p.is_dir() {
            return Some(p);
        }
        #[cfg(target_os = "macos")]
        {
            let mac_p = std::path::PathBuf::from(&home)
                .join("Library")
                .join("Application Support")
                .join("Strata")
                .join("components");
            if mac_p.is_dir() {
                return Some(mac_p);
            }
        }
    }
    None
}


fn strata_archs_cell() -> &'static std::sync::RwLock<Option<Vec<String>>> {
    static CACHE: std::sync::OnceLock<std::sync::RwLock<Option<Vec<String>>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(None))
}

/// 清空 Strata 架构与可执行文件缓存（在安装 Strata 或修改 Strata 目录后调用，触发重新探测）。
static STRATA_ARCHS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn invalidate_strata_archs_cache() {
    STRATA_ARCHS_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    *strata_archs_cell().write().unwrap_or_else(|e| e.into_inner()) = None;
    *strata_bin_cache().write().unwrap_or_else(|e| e.into_inner()) = None;
}

/// 同步探测 Strata 支持的架构清单并写入进程缓存（带 generation 校验，防止在飞旧探测覆盖失效后的新缓存）。
pub fn probe_strata_supported_archs_sync() -> Vec<String> {
    let gen0 = STRATA_ARCHS_GEN.load(std::sync::atomic::Ordering::SeqCst);
    let v = compute_strata_supported_archs();
    {
        let mut g = strata_archs_cell().write().unwrap_or_else(|e| e.into_inner());
        if STRATA_ARCHS_GEN.load(std::sync::atomic::Ordering::SeqCst) == gen0 {
            *g = Some(v.clone());
        }
    }
    v
}

pub fn strata_supported_archs() -> Vec<String> {
    // 结果进程内缓存且首次探测放后台，避免 UI 主线程首帧同步 spawn `strata --families`。
    static PROBING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let cell = strata_archs_cell();
    {
        let g = cell.read().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = g.as_ref() {
            return v.clone();
        }
    }
    if !PROBING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(move || {
            let _guard = crate::proc::StaticBusyGuard::new(&PROBING);
            let _ = probe_strata_supported_archs_sync();
        });
    }
    vec!["qwen4exp".to_string(), "qwen35moe".to_string()]
}

/// 把形如 `"0.1.100-windows-..."` 或 `"engine-0.1.70"` 的版本字符串拆成数值元组，避免 `"0.1.99" > "0.1.100"` 字典序错判。
pub(super) fn version_sort_key(name: &str) -> Vec<u64> {
    let start = name.find(|c: char| c.is_ascii_digit()).unwrap_or(name.len());
    let ver_part = name[start..]
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()
        .unwrap_or("");
    ver_part
        .split('.')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u64>().unwrap_or(0))
        .collect()
}

pub(super) fn find_latest_main_engine_exe(engines: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut best: Option<(Vec<u64>, Vec<u64>, String, std::path::PathBuf)> = None;
    for e in std::fs::read_dir(engines).ok()?.flatten() {
        let Some(item) = inspect_strata_engine_dir(&e.path(), "") else {
            continue;
        };
        let ver = version_sort_key(&item.version);
        let var_ver = version_sort_key(&item.variant);
        let key = (&ver, &var_ver, &item.variant);
        if best
            .as_ref()
            .map(|(bv, bvv, bn, _)| key > (bv, bvv, bn))
            .unwrap_or(true)
        {
            best = Some((ver, var_ver, item.variant, std::path::PathBuf::from(item.path)));
        }
    }
    best.map(|(_, _, _, p)| p)
}

/// 真正干活的版本：主引擎 `--families` ∪ shapes 目录名。
/// 从 `components/engine/<ver>/` 里按 manifest/目录版本号挑最新的一版主引擎。
/// 只用来问 `--families`，不加载模型，所以挑哪版都行，取最新最稳。
pub fn strata_engine_exe() -> Option<std::path::PathBuf> {
    let engines = strata_components_dir()?.join("engine");
    find_latest_main_engine_exe(&engines)
}

/// Strata 引擎到底支持哪些 gguf 架构（`general.architecture` 的值）。
///
/// 没有官方机读清单，实测两条来源可用、一条不行：
/// - **可用**：`components/shapes/<family>/` 是分架构引擎，目录名就是 gguf 架构名
///   （本机装过 `inkling2`）。
/// - **可用**：主引擎里编译进去的 `qwen4exp` / `qwen35moe`（`strata.exe` 二进制里
///   能 grep 到；`qwen2` / `gemma4` / `hy_v3` / `hunyuan-dense` 一个都没有）。
/// - **不可用**：`strata.exe --help` 只打印 `generate` 子命令的参数，不列模型架构；
///   `engine-component.json` 里的 `archs` 是 GPU 的 `sm_XX`，不是模型架构。
fn collect_families_from_exe(exe: &std::path::Path, set: &mut Vec<String>) {
    let (ok, out) = run_strata_cmd_checked(&exe.to_string_lossy(), &["--families"]);
    if !ok {
        return;
    }
    let line = out
        .lines()
        .map(|l| l.trim())
        .find(|l| {
            let low = l.to_ascii_lowercase();
            !l.is_empty() && !low.contains("unknown") && !low.contains("strata generate")
        });
    if let Some(line) = line {
        for tok in line.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
            let n = tok.to_ascii_lowercase();
            if !n.is_empty()
                && !n.starts_with('-')
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && !set.iter().any(|s| s == &n)
            {
                set.push(n);
            }
        }
    }
}

pub(super) fn push_unique_arch(set: &mut Vec<String>, arch: &str) {
    let n = arch.trim().to_ascii_lowercase();
    if !n.is_empty() && !set.iter().any(|s| s == &n) {
        set.push(n);
    }
}

/// 在单个 `shapes/<shape>/engine/` 目录下定位版本号最新的分引擎入口（兼容 `strata-q4-lite` / `strata-inkling` / manifest entrypoint / `strata`）。
pub(super) fn find_latest_shape_engine_exe(
    shape_dir: &std::path::Path,
    shape: &str,
) -> Option<std::path::PathBuf> {
    let eng = shape_dir.join("engine");
    let rd = std::fs::read_dir(&eng).ok()?;
    let mut best: Option<(Vec<u64>, Vec<u64>, String, std::path::PathBuf)> = None;
    for v in rd.flatten() {
        let Some(item) = inspect_strata_engine_dir(&v.path(), shape) else {
            continue;
        };
        let ver = version_sort_key(&item.version);
        let var_ver = version_sort_key(&item.variant);
        let key = (&ver, &var_ver, &item.variant);
        if best
            .as_ref()
            .map(|(bv, bvv, bn, _)| key > (bv, bvv, bn))
            .unwrap_or(true)
        {
            best = Some((ver, var_ver, item.variant, std::path::PathBuf::from(item.path)));
        }
    }
    best.map(|(_, _, _, p)| p)
}

fn compute_strata_supported_archs() -> Vec<String> {
    let mut set: Vec<String> = vec!["qwen4exp".to_string(), "qwen35moe".to_string()];
    // 1) 主引擎自报：`strata.exe --families`
    if let Some(exe) = strata_engine_exe() {
        collect_families_from_exe(&exe, &mut set);
    }
    // 2) 分系列/几何引擎目录（shapes/<shape>/engine/<ver>/）：既收集目录架构别名，也探测自带分引擎 `--families`
    if let Some(comp) = strata_components_dir() {
        if let Ok(rd) = std::fs::read_dir(comp.join("shapes")) {
            for e in rd.flatten() {
                if !e.path().is_dir() {
                    continue;
                }
                let n = e.file_name().to_string_lossy().to_lowercase();
                push_unique_arch(&mut set, &n);
                match n.as_str() {
                    "q4_lite" => {
                        push_unique_arch(&mut set, "qwen4exp_q4_lite");
                        push_unique_arch(&mut set, "qwen4_moe");
                    }
                    "glimmer" => {
                        push_unique_arch(&mut set, "muse-glimmer");
                        push_unique_arch(&mut set, "muse_glimmer");
                    }
                    "dsv41" => push_unique_arch(&mut set, "deepseek41"),
                    "inkling2" => push_unique_arch(&mut set, "inkling2_loop"),
                    "hy4" => {
                        push_unique_arch(&mut set, "hy4flash");
                        push_unique_arch(&mut set, "hy_v4_flash");
                        push_unique_arch(&mut set, "hy4-flash");
                        push_unique_arch(&mut set, "hy4_flash");
                        push_unique_arch(&mut set, "hy4.1-flash");
                        push_unique_arch(&mut set, "hy4.1_flash");
                        push_unique_arch(&mut set, "hy4.1");
                    }
                    _ => {}
                }
                if let Some(shape_strata) = find_latest_shape_engine_exe(&e.path(), &n) {
                    collect_families_from_exe(&shape_strata, &mut set);
                }
            }
        }
        let mut best_dsv41: Option<(Vec<u64>, Vec<u64>, String, std::path::PathBuf)> = None;
        for dsv_dir in [
            Some(comp.join("engine-dsv41")),
            comp.parent().map(|p| p.join("engine-dsv41")),
        ]
        .into_iter()
        .flatten()
        {
            if let Ok(rd) = std::fs::read_dir(&dsv_dir) {
                for v in rd.flatten() {
                    let Some(item) = inspect_strata_engine_dir(&v.path(), "dsv41") else {
                        continue;
                    };
                    push_unique_arch(&mut set, "dsv41");
                    push_unique_arch(&mut set, "deepseek41");
                    let ver = version_sort_key(&item.version);
                    let var_ver = version_sort_key(&item.variant);
                    let key = (&ver, &var_ver, &item.variant);
                    if best_dsv41
                        .as_ref()
                        .map(|(bv, bvv, bn, _)| key > (bv, bvv, bn))
                        .unwrap_or(true)
                    {
                        best_dsv41 = Some((ver, var_ver, item.variant, std::path::PathBuf::from(item.path)));
                    }
                }
            }
        }
        if let Some((_, _, _, p)) = best_dsv41 {
            collect_families_from_exe(&p, &mut set);
        }
    }
    set.sort();
    set
}

#[cfg(test)]
mod strata_version_tests {
    use super::*;

    #[test]
    fn test_strata_version_outdated_ignores_platform_suffix_when_numeric_equal() {
        let mut latest = StrataLatest {
            engine_installed: "0.1.82".into(),
            engine_offered: "0.1.82-windows-x86_64-cuda-cuda12".into(),
            control_installed: "v0.2.33".into(),
            control_offered: "0.2.33".into(),
            ..Default::default()
        };
        assert!(!latest.engine_outdated());
        assert!(!latest.control_outdated());

        latest.engine_installed = "0.1.81".into();
        latest.control_installed = "0.2.32".into();
        assert!(latest.engine_outdated());
        assert!(latest.control_outdated());

        let parsed = parse_strata_version("strata v0.2.33 (build v0.1.82.)");
        assert!(parsed.contains("0.2.33") && parsed.contains("0.1.82"));
        assert!(!parsed.contains("v0.") && !parsed.ends_with('.'));
    }

    #[test]
    fn test_inspect_strata_engine_dir_rejects_traversal_entrypoint() {
        let td = std::env::temp_dir().join(format!(
            "ai-launcher-strata-ep-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&td);
        let dir = td.join("0.1.82");
        std::fs::create_dir_all(&dir).unwrap();
        let outside = td.join("evil");
        std::fs::write(&outside, b"x").unwrap();
        std::fs::write(
            dir.join("engine-component.json"),
            r#"{"entrypoint":"../evil","version":"0.1.82"}"#,
        )
        .unwrap();
        assert!(inspect_strata_engine_dir(&dir, "strata").is_none());
        let _ = std::fs::remove_dir_all(&td);
    }
}
