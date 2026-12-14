//! 模型脚本扫描、解析与启停。

use std::path::{Path, PathBuf};

mod comfy;
mod launch;
mod metrics;
mod process;
mod tune;
#[cfg(test)]
mod tests;

pub use comfy::*;
pub use launch::*;
pub use metrics::*;
pub use process::*;
pub use tune::*;

// 供兄弟子模块（及测试）共享的内部辅助函数
use comfy::inject_extra_args;
#[cfg(test)]
use metrics::{
    apply_usage_sample, parse_llama_metrics_text, parse_strata_telemetry_json,
    parse_usage_prometheus, parse_usage_state_json, runtime_stats_from_metrics,
    serialize_usage_state,
};
#[cfg(test)]
use process::listening_ports;
#[cfg(test)]
use tune::{estimate_ctx, parse_bench_tg};

/// 脚本目录（相对可执行文件所在目录）
pub const SCRIPTS_DIR: &str = "scripts";

/// 当前平台可识别的脚本扩展名，按优先级排列。
/// Windows 只认 .bat：从 Linux 侧带过来的 .sh 已弃用，模型改用「模型库」直接管理。
pub fn script_exts() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        &["bat"]
    } else {
        &["sh"]
    }
}

/// 是否为 Windows。
pub fn is_windows() -> bool {
    cfg!(target_os = "windows")
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ScriptKind {
    Llama,
    Strata,
    Sd,
    Diffusers,
}

impl ScriptKind {
    pub fn label(&self) -> &'static str {
        match self {
            ScriptKind::Llama => "llama",
            ScriptKind::Strata => "strata",
            ScriptKind::Sd => "ComfyUI",
            ScriptKind::Diffusers => "SD",
        }
    }
    // 存量 API：@kind 解析依赖这个名字，改名会波及调用点；lib 化后 clippy 才扫到，先压住。
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "strata" => ScriptKind::Strata,
            "sd" | "saya" | "comfyui" => ScriptKind::Sd,
            "diffusers" => ScriptKind::Diffusers,
            _ => ScriptKind::Llama,
        }
    }

    /// 写进 `@kind` 的值：必须能被 [`ScriptKind::from_str`] 原样读回来。
    ///
    /// 不能直接用目录名：Diffusers 的目录是 `sd`，而 `@kind sd` 历来指 ComfyUI
    /// （历史脚本里 `sd/` 放 diffusers、`comfyui/` 里也有写 `@kind sd` 的），
    /// 拿目录名当元数据会让「归到 SD」的脚本下次扫描变成 ComfyUI。
    pub fn meta_token(&self) -> &'static str {
        match self {
            ScriptKind::Llama => "llama",
            ScriptKind::Strata => "strata",
            ScriptKind::Sd => "sd",
            ScriptKind::Diffusers => "diffusers",
        }
    }
}

/// 无 @kind 元数据时，从脚本内容猜测引擎类别。
///
/// 为什么需要它：Strata 自己生成的 run-*.bat 没有 @kind 注释，
/// 只认 @kind 会把 `--engine strata` 的脚本全塞进 llama 组。
/// 特征按特异性排序：strata → llama.cpp 明确可执行名 → ComfyUI / diffusers → llama.cpp 弱特征；
/// 把 `llama-server` / `llama-cli` 等明确可执行名排在 `comfyui` 前面，避免 llama 脚本里
/// `torch\lib` 或工具路径顺带提到 `ComfyUI` 时被误归进 ComfyUI 组。
/// 全不命中返回 None，调用方再按所在目录或 Llama 兜底。
pub fn detect_kind_from_content(content: &str) -> Option<ScriptKind> {
    let low = content.to_ascii_lowercase();
    // 去掉引号，兼容 `"--engine" "strata"` 这种逐参数加引号的写法
    let sq = low.replace(['"', '\''], "");
    if sq.contains("--engine strata")
        || sq.contains("--engine=strata")
        || sq.contains("strata.cmd")
        || sq.contains("strata.exe")
        || sq.contains("\\strata\\")
        || sq.contains("/strata/")
        || low.contains("strata_")
        || sq.contains("strata launch")
        || sq.contains("strata run")
        || sq.contains("strata monitor")
        || sq.contains("strata tune")
    {
        return Some(ScriptKind::Strata);
    }
    if low.contains("llama-server")
        || low.contains("llama-cli")
        || low.contains("llama-bench")
        || low.contains("llama-completion")
        || low.contains("llama-mtmd-cli")
    {
        return Some(ScriptKind::Llama);
    }
    if low.contains("comfyui") || low.contains("comfy_ui") || low.contains("comfy-ui") {
        return Some(ScriptKind::Sd);
    }
    if low.contains("diffusers")
        || low.contains("sd-server")
        || low.contains("stable-diffusion")
        || low.contains("serve_saya.py")
    {
        return Some(ScriptKind::Diffusers);
    }
    if low.contains("llamacpp") {
        return Some(ScriptKind::Llama);
    }
    None
}

/// 从脚本来源路径猜类别（导入外部脚本、内容无特征时的辅助信号）。
/// 例：`...\AppData\Local\Strata\install\run-xxx.bat` → Strata。
pub fn detect_kind_from_path(path: &Path) -> Option<ScriptKind> {
    let p = path.to_string_lossy().to_ascii_lowercase();
    if p.contains("\\strata\\") || p.contains("/strata/") {
        return Some(ScriptKind::Strata);
    }
    if p.contains("comfyui") || p.contains("comfy_ui") {
        return Some(ScriptKind::Sd);
    }
    if p.contains("diffusers") {
        return Some(ScriptKind::Diffusers);
    }
    if p.contains("llamacpp") || p.contains("llama.cpp") {
        return Some(ScriptKind::Llama);
    }
    None
}

/// 各组默认端口：llama 8092，strata 8192，出图类（ComfyUI / SD）8292。
/// 脚本里没写 @port 时用它兜底，用户仍可在详情页改。
pub fn default_port(kind: ScriptKind) -> &'static str {
    match kind {
        ScriptKind::Llama => "8092",
        ScriptKind::Strata => "8192",
        ScriptKind::Sd | ScriptKind::Diffusers => "8292",
    }
}

/// 互斥分组：0 = 对话类（llama / strata 只能同时开一个），
/// 1 = 出图类（ComfyUI / SD 只能同时开一个）。
/// 两组之间互不影响——可以各跑一个。
/// 编号前缀：分类目录各自从 01 起编号，扁平列表里会重号，
/// 给非 llama 分类加一个字母前缀，左侧一眼能分清归属。
pub fn no_prefix(kind: ScriptKind) -> &'static str {
    match kind {
        ScriptKind::Llama => "",
        ScriptKind::Strata => "S",
        ScriptKind::Sd => "D",
        ScriptKind::Diffusers => "X",
    }
}

pub fn kind_group(kind: ScriptKind) -> u8 {
    match kind {
        ScriptKind::Llama | ScriptKind::Strata => 0,
        ScriptKind::Sd | ScriptKind::Diffusers => 1,
    }
}

#[derive(Clone)]
pub struct ModelScript {
    pub num: String,
    pub name: String,
    pub kind: ScriptKind,
    pub port: String,
    pub path: PathBuf,
    pub running: bool,
    pub loading: bool,
    pub model_files: Vec<String>,
    /// 主模型完整路径（直启参数或 Strata JSON 内解析），用于同模型双向关联识别。
    pub primary_model_path: Option<String>,
    /// Strata 运行配置 JSON 路径（来自 `--config`，用于在同端口多脚本或外部启动时精准识别归属）。
    pub strata_config: Option<String>,
    /// Strata `--model` 参数（用于无 `--config` 时精准匹配正在运行的 Strata 实例）。
    pub strata_model: Option<String>,
    /// Strata 脚本对应的具体模型系列与底层引擎组件识别结果。
    pub strata_series: Option<StrataSeriesInfo>,
}

/// 左侧列表用的轻量视图：只含列表要显示的那几个字段。
/// 原来每帧 `self.scripts.clone()` 会连 `model_files`（每条脚本若干条完整模型路径）
/// 一起深拷贝；这里把它省掉，且由 `refresh()` 预先算好，渲染时不再解析。
#[derive(Clone)]
pub struct ScriptView {
    pub num: String,
    pub name: String,
    pub kind: ScriptKind,
    pub port: String,
    pub path: PathBuf,
    pub running: bool,
    pub loading: bool,
    pub strata_tag: String,
}

impl ScriptView {
    pub fn of(s: &ModelScript) -> Self {
        let strata_tag = s
            .strata_series
            .as_ref()
            .map(|si| format!("{} {} {}", si.series, si.component, si.shape))
            .unwrap_or_default();
        Self {
            num: s.num.clone(),
            name: s.name.clone(),
            kind: s.kind,
            port: s.port.clone(),
            path: s.path.clone(),
            running: s.running,
            loading: s.loading,
            strata_tag,
        }
    }
}

impl ModelScript {
    pub fn details(&self) -> Vec<(String, String)> {
        vec![
            ("脚本".to_string(), self.path.display().to_string()),
            ("编号".to_string(), self.num.clone()),
        ]
    }
    /// 读取脚本全文（供调参页展示/编辑）。
    /// 非 UTF-8（老 ANSI/GBK 脚本）用有损解码：至少能扫描、启动、看元数据，
    /// 不会因为一处中文注释编码不对就从列表里消失。
    pub fn read_content(&self) -> String {
        read_script_text(&self.path).unwrap_or_default()
    }
    /// 原子写入脚本内容，避免写入中途崩溃或断电截断用户脚本。
    /// 非 UTF-8 脚本拒绝改写：有损解码后的文本写回会把中文注释永久变成 `�`。
    pub fn write_content(&self, content: &str) -> std::io::Result<()> {
        ensure_utf8_script(&self.path)?;
        crate::config::atomic_write(&self.path, content.as_bytes())
    }
    /// 日志文件路径（llama/sd 组写入 ~/.cache/ai-launcher/，saya 组在 saya-launcher）。
    pub fn log_path(&self) -> PathBuf {
        #[cfg(target_os = "windows")]
        let home = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        #[cfg(not(target_os = "windows"))]
        let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());

        let sep = std::path::MAIN_SEPARATOR;
        let dir = if self.kind == ScriptKind::Sd && self.name.contains("Saya") {
            format!("{}{}ai-launcher{}saya-launcher", home, sep, sep)
        } else {
            format!("{}{}ai-launcher", home, sep)
        };
        let stem = self.path.file_stem().and_then(|n| n.to_str()).unwrap_or("x");
        PathBuf::from(dir).join(format!("{}.log", stem))
    }

    /// 读日志时该看的那个文件：主日志，或主日志被旧实例占着时写出的备用日志
    /// （`<stem>.<pid>.log`），取修改时间最新的那份。
    ///
    /// 为什么需要它：ComfyUI/llama 冷启动要几十秒，这期间端口还没 listen、
    /// 旧实例却已经独占着主日志，用户再点一次启动就会拿到 os error 5（拒绝访问）。
    /// 这时我们改写到备用名，但如果日志页还咬住主日志，用户看到的就是上一次的旧输出，
    /// 看起来像「新实例没打日志 / 起来又停了」。
    pub fn log_actual_path(&self) -> PathBuf {
        let main = self.log_path();
        let Some(parent) = main.parent() else {
            return main;
        };
        let Some(stem) = main.file_stem().and_then(|n| n.to_str()) else {
            return main;
        };
        let mut best = main.clone();
        let mut best_time = std::fs::metadata(&main).and_then(|m| m.modified()).ok();
        if let Ok(rd) = std::fs::read_dir(parent) {
            for e in rd.flatten() {
                let p = e.path();
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                // 只认 `<stem>.<数字>.log`，别把别的脚本的日志认进来
                let Some(mid) = name
                    .strip_prefix(stem)
                    .and_then(|rest| rest.strip_suffix(".log"))
                else {
                    continue;
                };
                if !(mid.len() > 1
                    && mid.starts_with('.')
                    && mid[1..].chars().all(|c| c.is_ascii_digit()))
                {
                    continue;
                }
                let t = e.metadata().and_then(|m| m.modified()).ok();
                if t.gt(&best_time) {
                    best_time = t;
                    best = p;
                }
            }
        }
        best
    }
}

/// 扫描 scripts 目录，解析所有模型脚本。
/// 脚本按引擎分类存放的子目录名。
pub fn kind_dir(kind: ScriptKind) -> &'static str {
    match kind {
        ScriptKind::Llama => "llama",
        ScriptKind::Strata => "strata",
        ScriptKind::Sd => "comfyui",
        ScriptKind::Diffusers => "sd",
    }
}

/// 全部脚本子目录（顺序固定，扫描和迁移都用它）。
pub fn kind_dirs() -> [&'static str; 4] {
    ["llama", "strata", "comfyui", "sd"]
}

/// 把 scripts/ 根目录下平铺的脚本，按 @kind 挪进对应子目录。
///
/// 幂等：根目录没有脚本就什么都不做。返回挪动的个数。
/// 只在启动时调一次——之后新导入的脚本直接落到子目录，不会再堆在根上。
pub fn migrate_flat_scripts() -> usize {
    let dir = scripts_dir();
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return 0,
    };
    let mut moved = 0;
    for e in entries.filter_map(|x| x.ok()) {
        let path = e.path();
        if !path.is_file() {
            continue;
        }
        // 两个平台的扩展名都认：Windows 上也要把遗留的 .sh 一起归位，
        // 否则 scripts/ 根目录永远躺着几十个用不上的文件
        let is_script = path
            .extension()
            .and_then(|x| x.to_str())
            .map(|x| ["bat", "sh"].iter().any(|s| s.eq_ignore_ascii_case(x)))
            .unwrap_or(false);
        if !is_script {
            continue;
        }
        // 文件名不以两位数字开头的（README 之类）不动
        let name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };
        let num: String = name.chars().take(2).collect();
        if num.len() != 2 || !num.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Some(content) = read_script_text(&path) else {
            continue;
        };
        let kind = parse_meta(&content, "@kind")
            .as_deref()
            .map(ScriptKind::from_str)
            .or_else(|| detect_kind_from_content(&content))
            .unwrap_or(ScriptKind::Llama);
        let sub = dir.join(kind_dir(kind));
        if std::fs::create_dir_all(&sub).is_err() {
            continue;
        }
        let dest = sub.join(&name);
        if dest.exists() {
            continue; // 目标已有同名文件，不动手，免得覆盖用户的东西
        }
        if std::fs::rename(&path, &dest).is_ok() {
            moved += 1;
        }
    }
    moved
}

pub fn scan_scripts() -> Vec<ModelScript> {
    scan_scripts_in(&scripts_dir())
}

/// 扫描指定目录下的启动脚本，支持单元测试直接传入临时目录。
pub(crate) fn scan_scripts_in(dir: &Path) -> Vec<ModelScript> {
    let dir = dir.to_path_buf();
    let mut out = Vec::new();
    // 根目录 + 四个分类子目录。只扫一层，不动 .lan 这类隐藏目录。
    let mut scan_dirs: Vec<PathBuf> = vec![dir.clone()];
    for k in kind_dirs() {
        scan_dirs.push(dir.join(k));
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    for d in &scan_dirs {
        let Ok(entries) = std::fs::read_dir(d) else {
            continue;
        };
        for e in entries.filter_map(|x| x.ok()) {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let ok = p
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| script_exts().iter().any(|s| s.eq_ignore_ascii_case(x)))
                .unwrap_or(false);
            if ok {
                paths.push(p);
            }
        }
    }
    paths.sort();
    // 去重按「相对 scripts/ 的路径（去掉扩展名）」：
    // 同一目录下的 .bat/.sh 只留排序在前的（.bat 先），但不同子目录里各自的 01 号可以并存。
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    paths.retain(|p| {
        let rel = p.strip_prefix(&dir).unwrap_or(p);
        let key = rel
            .with_extension("")
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        seen.insert(key)
    });

    type FileSig = (Option<std::time::SystemTime>, u64);
    type ScriptCacheEntry = (Option<FileSig>, Option<FileSig>, ModelScript);
    static SCRIPT_META_CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, ScriptCacheEntry>>,
    > = std::sync::OnceLock::new();
    let mut cache = SCRIPT_META_CACHE
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // 记录本轮实际存在的脚本，循环后仅清掉本目录下已删除/改名的条目。
    let mut live_paths: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();

    let stat_sig = |p: &Path| -> Option<FileSig> {
        std::fs::metadata(p).ok().map(|m| (m.modified().ok(), m.len()))
    };

    for path in paths {
        live_paths.insert(path.clone());
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // 只处理 NN-xxx.sh / NN-xxx.bat 格式（两位数字开头）
        let num: String = name.chars().take(2).collect();
        if num.len() != 2 || !num.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let meta_sig = stat_sig(&path);
        if let Some(ref msig) = meta_sig {
            if let Some((Some(cm), cached_cfg_sig, cached)) = cache.get(&path) {
                let cfg_ok = match &cached.strata_config {
                    Some(cp) => *cached_cfg_sig == stat_sig(Path::new(cp)),
                    None => cached_cfg_sig.is_none(),
                };
                if cm == msig && cfg_ok {
                    out.push(cached.clone());
                    continue;
                }
            }
        }
        let Some(content) = read_script_text(&path) else {
            continue;
        };
        // 解析元数据。判定优先级：@kind 注释 > 内容特征 > 所在分类子目录 > Llama 兜底
        // （scripts/strata/ 下的脚本没有 @kind 也归 strata，手动挪目录也能归对组。）
        let kind = parse_meta(&content, "@kind")
            .as_deref()
            .map(ScriptKind::from_str)
            .or_else(|| detect_kind_from_content(&content))
            .or_else(|| detect_kind_from_dir(&dir, &path))
            .unwrap_or(ScriptKind::Llama);
        let label = parse_meta(&content, "@name").unwrap_or_else(|| {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
            stem.get(3..).unwrap_or(stem).trim().to_string()
        });
        let mut model_files = extract_model_files(&content);
        let strata_config = if kind == ScriptKind::Strata {
            path.parent()
                .and_then(|d| strata_run_config_path(&content, d))
                .map(|p| p.display().to_string())
        } else {
            None
        };
        let mut primary_model_path = extract_model_path_in(&content, path.parent());
        if primary_model_path.is_none() {
            if let Some(ref cp) = strata_config {
                let cpath = Path::new(cp);
                primary_model_path = strata_primary_model_file_from_config(cpath).or_else(|| {
                    load_strata_config_companions(cpath)
                        .into_iter()
                        .find(|(lbl, _, _)| lbl == "模型" || lbl == "主模型")
                        .map(|(_, p, _)| p)
                });
            }
        }
        if let Some(ref mp) = primary_model_path {
            if let Some(fname) = Path::new(mp).file_name().and_then(|n| n.to_str()) {
                let low = fname.to_ascii_lowercase();
                if (low.ends_with(".gguf")
                    || low.ends_with(".strata")
                    || low.ends_with(".safetensors")
                    || low.ends_with(".bin"))
                    && !model_files.iter().any(|x| x.eq_ignore_ascii_case(fname))
                {
                    model_files.insert(0, fname.to_string());
                }
            }
        }
        let port = parse_port(&content)
            .or_else(|| {
                strata_config
                    .as_deref()
                    .and_then(|cp| load_strata_port_from_config(Path::new(cp)))
            })
            .unwrap_or_else(|| default_port(kind).to_string());
        let strata_model = if kind == ScriptKind::Strata {
            let m = strata_model_of(&content);
            if m.is_empty() { None } else { Some(m) }
        } else {
            None
        };
        let strata_series = if kind == ScriptKind::Strata {
            strata_config
                .as_deref()
                .and_then(|cp| identify_strata_config(Path::new(cp)))
                .or_else(|| {
                    let hint = strata_model
                        .as_deref()
                        .or_else(|| model_files.first().map(String::as_str))
                        .unwrap_or("");
                    identify_strata_series_from_fields("", &content, &label, hint)
                })
        } else {
            None
        };
        let item = ModelScript {
            num,
            name: label,
            kind,
            port,
            path: path.clone(),
            running: false,
            loading: false,
            model_files,
            primary_model_path,
            strata_config: strata_config.clone(),
            strata_model,
            strata_series,
        };
        if meta_sig.is_some() {
            let cfg_sig = strata_config.as_deref().and_then(|cp| stat_sig(Path::new(cp)));
            cache.insert(path, (meta_sig, cfg_sig, item.clone()));
        }
        out.push(item);
    }
    cache.retain(|p, _| !p.starts_with(&dir) || live_paths.contains(p));
    out
}


/// 脚本位于 scripts/<分类>/ 子目录时按目录推断类别。
/// （scripts/strata/ 下的脚本没有 @kind 也归 strata，手动挪目录同样能归对组。）
fn detect_kind_from_dir(root: &Path, path: &Path) -> Option<ScriptKind> {
    let rel = path.strip_prefix(root).ok()?;
    let first = rel
        .components()
        .next()?
        .as_os_str()
        .to_string_lossy()
        .to_ascii_lowercase();
    [
        ScriptKind::Llama,
        ScriptKind::Strata,
        ScriptKind::Sd,
        ScriptKind::Diffusers,
    ]
    .into_iter()
    .find(|k| kind_dir(*k) == first)
}

/// 手动改脚本分类：写 `@kind` 元数据（判定第一优先级），并把文件挪进对应分类子目录。
/// 返回移动后的路径；脚本不在 scripts/ 树内时只写元数据不动文件。
pub fn move_script_kind(path: &Path, kind: ScriptKind) -> std::io::Result<PathBuf> {
    move_script_kind_in(&scripts_dir(), path, kind)
}

pub fn move_script_kind_in(root: &Path, path: &Path, kind: ScriptKind) -> std::io::Result<PathBuf> {
    // @kind 的值用 meta_token()：必须能被 from_str 读回同一种类。
    // （Diffusers 的目录叫 sd，但 `@kind sd` 历史上指 ComfyUI，不能混用。）
    set_meta(path, "@kind", kind.meta_token())?;
    let target_dir = root.join(kind_dir(kind));
    if !path.starts_with(root) || path.parent() == Some(target_dir.as_path()) {
        return Ok(path.to_path_buf());
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Ok(path.to_path_buf());
    };
    std::fs::create_dir_all(&target_dir)?;
    let mut dst = target_dir.join(name);
    // 目标目录已有同名脚本：追加序号避让，绝不静默覆盖
    if dst.exists() {
        let p = std::path::Path::new(name);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("script");
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
        for n in 2u32..=999 {
            let cand = if ext.is_empty() {
                format!("{}-{}", stem, n)
            } else {
                format!("{}-{}.{}", stem, n, ext)
            };
            let c = target_dir.join(cand);
            if !c.exists() {
                dst = c;
                break;
            }
        }
    }
    if dst.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "目标目录同名脚本已满，拒绝覆盖",
        ));
    }
    std::fs::rename(path, &dst)?;
    Ok(dst)
}

static SCRIPTS_DIR_CACHE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 缓存版：设置页每帧都要显示数据目录，原实现每次调用都要做一串
/// `is_dir()` 探测甚至 `create_dir_all()`，白白吃系统调用。
pub fn scripts_dir() -> PathBuf {
    SCRIPTS_DIR_CACHE.get_or_init(compute_scripts_dir).clone()
}

fn compute_scripts_dir() -> PathBuf {
    // 1. 环境变量优先（可手动指定）
    if let Ok(dir) = std::env::var("AI_SCRIPTS_DIR") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return p;
        }
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));

    // 1.5 macOS `.app` 包：绝不把 scripts/、config.json 写进 `*.app/Contents/MacOS/`
    //     （写入会破坏代码签名，且升级覆盖 `.app` 时会丢失全部脚本与配置）。
    //     若 `.app` 同级已手动放置了便携 `scripts/` 则沿用，否则落到 `~/Library/Application Support/ai-launcher/scripts`。
    if let Some(app_bundle) = crate::engine::macos_app_bundle_root(&exe) {
        if let Some(parent) = app_bundle.parent() {
            let sibling = parent.join(SCRIPTS_DIR);
            if sibling.is_dir() {
                return sibling;
            }
        }
        let appdata_scripts = crate::engine::appdata_dir().join(SCRIPTS_DIR);
        let _ = std::fs::create_dir_all(&appdata_scripts);
        return appdata_scripts;
    }

    let exe_dir = exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    // 2. 绿色软件：exe 同级的 scripts/ 就是数据目录，整个文件夹拷走即可搬家
    let portable = exe_dir.join(SCRIPTS_DIR);
    if portable.is_dir() {
        return portable;
    }
    // 3. 开发布局：从 exe 上一级开始向上找含 scripts/ 的目录
    //    （cargo 的 target/release 往上会回到仓库根）
    let mut cur = exe_dir.parent().map(|p| p.to_path_buf());
    while let Some(dir) = cur {
        let cand = dir.join(SCRIPTS_DIR);
        if cand.is_dir() {
            return cand;
        }
        cur = dir.parent().map(|p| p.to_path_buf());
    }
    // 4. 绿色软件（首次）：exe 旁边当场建一个，数据跟着程序走。
    //    旧版本把数据放在 %LOCALAPPDATA%\ai-launcher，这里顺手抄一份过来。
    if std::fs::create_dir_all(&portable).is_ok() {
        migrate_legacy_data(&portable);
        return portable;
    }
    // 5. 兜底：exe 所在目录不可写（比如装在 Program Files 或系统目录）才退到 appdata
    #[cfg(target_os = "windows")]
    {
        for var in ["LOCALAPPDATA", "APPDATA"] {
            if let Ok(base) = std::env::var(var) {
                let p = PathBuf::from(base).join("ai-launcher").join(SCRIPTS_DIR);
                if p.is_dir() || std::fs::create_dir_all(&p).is_ok() {
                    return p;
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let p = crate::engine::appdata_dir().join(SCRIPTS_DIR);
        if p.is_dir() || std::fs::create_dir_all(&p).is_ok() {
            return p;
        }
    }
    // 6. 兜底：当前工作目录 + 常见项目根
    for base in [".", "/mnt/raid0/AI", "../..", "../../.."] {
        let p = PathBuf::from(base).join(SCRIPTS_DIR);
        if p.is_dir() {
            return p;
        }
    }
    // 7. 最后：exe 旁边（绝对路径，保证 copy 一定能落地）
    let p = exe_dir.join(SCRIPTS_DIR);
    let _ = std::fs::create_dir_all(&p);
    p
}

/// 老版本的数据目录是 `%LOCALAPPDATA%\ai-launcher`；切成绿色模式后首次在
/// exe 旁边新建 scripts/ 时，把旧数据复制一份过来（只复制不删，带标记文件防重复）。
#[cfg(target_os = "windows")]
fn migrate_legacy_data(portable: &std::path::Path) {
    let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return;
    };
    let legacy = base.join("ai-launcher");
    if !legacy.is_dir() {
        return;
    }
    let marker = portable.join(".migrated-from-appdata");
    if marker.exists() {
        return;
    }
    let root = portable.parent().unwrap_or(portable);
    for name in ["models.json", "config.json"] {
        let src = legacy.join(name);
        let dst = root.join(name);
        if src.is_file() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
    if let Ok(rd) = std::fs::read_dir(legacy.join(SCRIPTS_DIR)) {
        for e in rd.flatten() {
            let src = e.path();
            if !src.is_file() {
                continue;
            }
            let dst = portable.join(e.file_name());
            if !dst.exists() {
                let _ = std::fs::copy(&src, &dst);
            }
        }
    }
    let _ = std::fs::write(&marker, "migrated from %LOCALAPPDATA%\\ai-launcher\n");
}

#[cfg(not(target_os = "windows"))]
fn migrate_legacy_data(_portable: &std::path::Path) {}

fn strip_meta_key<'a>(rest: &'a str, key: &str) -> Option<&'a str> {
    let v = rest.strip_prefix(key)?;
    if v.is_empty() || v.starts_with(char::is_whitespace) || v.starts_with(':') {
        Some(v.trim_start().trim_start_matches(':').trim())
    } else {
        None
    }
}

fn strip_comment_prefix(line: &str) -> &str {
    let mut s = line.trim();
    loop {
        if let Some(rest) = s.strip_prefix('#') {
            s = rest.trim_start();
        } else if let Some(rest) = s.strip_prefix("::") {
            s = rest.trim_start();
        } else if s.len() >= 4
            && s.as_bytes()[..3].eq_ignore_ascii_case(b"rem")
            && s.as_bytes()[3].is_ascii_whitespace()
        {
            s = s[4..].trim_start();
        } else {
            break;
        }
    }
    s
}

fn parse_meta(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        let rest = strip_comment_prefix(trimmed);
        // 元数据行必须以注释前缀开头（# / rem / REM / ::）
        if rest.len() == trimmed.len() {
            continue;
        }
        if let Some(v) = strip_meta_key(rest, key) {
            return Some(v.to_string());
        }
    }
    None
}

/// 将端口字符串归一化为规范十进制端口（去掉前后空白与前导零，如 `" 08092 "` → `"8092"`）；
/// 若不是合法的 1..=65535 端口则回退返回 `s.trim()`。
pub(crate) fn normalize_port_token(s: &str) -> String {
    let t = s.trim();
    match t.parse::<u16>() {
        Ok(n) if n > 0 => n.to_string(),
        _ => t.to_string(),
    }
}

pub(in crate::script) fn parse_valid_port(s: &str) -> Option<String> {
    let t = s.trim();
    t.parse::<u16>().ok().filter(|&n| n > 0).map(|n| n.to_string())
}

/// 脚本里实际配置的端口（@port / PORT= / --port），解析不到时用该组的默认端口。
/// 局域网共享时 `ModelScript::port` 会被刷成「正在监听的共享端口」，
/// 端口编辑框要用这个函数取值，否则点一下保存就把共享端口写回脚本了。
pub fn configured_port(s: &ModelScript) -> String {
    parse_port(&s.read_content())
        .or_else(|| {
            s.strata_config
                .as_deref()
                .and_then(|cp| load_strata_port_from_config(Path::new(cp)))
        })
        .unwrap_or_else(|| default_port(s.kind).to_string())
}

fn parse_port(content: &str) -> Option<String> {
    // 优先读 @port 元数据
    if let Some(p) = parse_meta(content, "@port") {
        if let Some(norm) = parse_valid_port(&p) {
            return Some(norm);
        }
    }
    // 找 PORT=xxx（兼容 .sh 的 PORT=8092 和 .bat 的 set "PORT=8292"）
    if let Some(v) = extract_var(content, "PORT") {
        // 处理 ${SAYA_PORT:-8081} 这种
        if v.contains(":-") {
            if let Some(start) = v.rfind(":-") {
                let num = v[start + 2..].trim_matches('}').trim();
                if let Some(norm) = parse_valid_port(num) {
                    return Some(norm);
                }
            }
        } else if let Some(norm) = parse_valid_port(&v) {
            return Some(norm);
        }
    }
    // 兜底：非注释命令行里的 --port N / --port=N / "--port" "8080"
    // （Strata 自己生成的 run-*.bat 把每个参数单独加引号，纯按 token 相等会漏掉。）
    for line in content.lines() {
        if tune::is_script_comment(line) {
            continue;
        }
        if let Some(p) = cli_port_value(line) {
            if let Some(norm) = parse_valid_port(&p) {
                return Some(norm);
            }
        }
    }
    None
}

/// 匹配命令行里的 `--port`：`--port 8080` / `--port=8080` / `"--port" "8080"`。
/// 第 2 个捕获组是端口数字本身（改写时只替换它，引号与分隔符原样保留）。
fn cli_port_regex() -> &'static regex::Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"(?i)((?:^|[\s"'])--port(?:["']?\s*=\s*|["']?\s+["']?))(\d+)([^0-9]|$)"#)
            .expect("valid cli port regex")
    })
}

fn cli_port_value(line: &str) -> Option<String> {
    cli_port_regex().captures(line).map(|c| c[2].to_string())
}

/// 把一行里的 `--port` 值换成新端口，其余字符（引号/等号）不动。
fn set_cli_port_in_line(line: &str, new_port: &str) -> Option<String> {
    let caps = cli_port_regex().captures(line)?;
    let num = caps.get(2)?;
    Some(format!(
        "{}{}{}",
        &line[..num.start()],
        new_port,
        &line[num.end()..]
    ))
}

/// 提取变量值，兼容两种格式：
///   .sh:  `VAR=value` 或 `VAR="value"`
///   .bat: `set "VAR=value"` 或 `set VAR=value`
fn extract_var(content: &str, var: &str) -> Option<String> {
    for line in content.lines() {
        let line = line.trim();
        let low = line.to_ascii_lowercase();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with("::")
            || low == "rem"
            || low.starts_with("rem ")
            || low.starts_with("rem\t")
        {
            continue;
        }
        // .bat: set "VAR=value" / set VAR=value（Windows 环境变量名不区分大小写，按字节切片避免非 ASCII 越界）
        if line.len() >= 4
            && line.as_bytes()[..3].eq_ignore_ascii_case(b"set")
            && line.as_bytes()[3].is_ascii_whitespace()
        {
            let rest = line[4..].trim();
            let rest = rest.trim_start_matches('"');
            if rest.len() >= var.len()
                && rest.is_char_boundary(var.len())
                && rest[..var.len()].eq_ignore_ascii_case(var)
            {
                let after = rest[var.len()..].trim_start();
                if let Some(v) = after.strip_prefix('=') {
                    let v = v.trim().trim_matches('"').trim_matches('\'');
                    return Some(v.to_string());
                }
            }
        }
        // .sh: VAR=value 或 export VAR=value
        let sh_line = if line.len() >= 7
            && line.as_bytes()[..6].eq_ignore_ascii_case(b"export")
            && line.as_bytes()[6].is_ascii_whitespace()
        {
            line[7..].trim_start()
        } else {
            line
        };
        if let Some(rest) = sh_line.strip_prefix(var) {
            if let Some(v) = rest.strip_prefix('=') {
                let v = v.trim().trim_matches('"').trim_matches('\'');
                return Some(v.to_string());
            }
        }
    }
    None
}

fn extract_model_files(content: &str) -> Vec<String> {
    let mut files = Vec::new();
    for key in ["MODEL", "MMPROJ", "NGRAM", "SHARD", "PLE", "MTP", "DIFFUSION", "LLM", "VAE", "LORA_FILE"] {
        if let Some(v) = extract_var(content, key) {
            if let Some(name) = v.rsplit(['\\', '/']).next().filter(|n| !n.is_empty()) {
                let low = name.to_ascii_lowercase();
                if low.ends_with(".gguf")
                    || low.ends_with(".strata")
                    || low.ends_with(".safetensors")
                    || low.ends_with(".bin")
                {
                    files.push(name.to_string());
                }
            }
        }
    }
    files
}

/// 脚本里引用了已经不存在的引擎路径（把 llama.cpp / ComfyUI / strata 搬了家之后最常见）。
#[derive(Clone, Debug)]
pub struct PathIssue {
    /// 脚本显示名
    pub file: String,
    /// 脚本完整路径（防同名脚本互相串改）
    pub script_path: PathBuf,
    /// 脚本里写的、现在已经不存在的路径
    pub path: String,
    /// 归到哪个引擎：llama / sd / comfy / strata
    pub engine: String,
    /// 设置页里那个引擎的当前路径
    pub fix_to: String,
}

/// 从文本里抠出形如 `X:\...` 的绝对路径（Windows 盘符路径）。
fn abs_paths(text: &str) -> Vec<String> {
    let cs: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i + 2 < cs.len() {
        let c = cs[i];
        let is_drive = c.is_ascii_alphabetic()
            && cs[i + 1] == ':'
            && (cs[i + 2] == '\\' || cs[i + 2] == '/');
        // 排除 `http://` 之类：前一个字符不能是字母（否则是协议名的一部分）
        let prev_ok = i == 0 || !cs[i - 1].is_alphanumeric();
        if is_drive && prev_ok {
            let in_quotes = i > 0 && (cs[i - 1] == '"' || cs[i - 1] == '\'');
            let quote_ch = if in_quotes { cs[i - 1] } else { '\0' };
            let mut j = i;
            while j < cs.len() {
                let d = cs[j];
                if in_quotes {
                    if d == quote_ch || matches!(d, '\n' | '\r' | '<' | '>' | '|' | '*' | '?') {
                        break;
                    }
                } else if matches!(
                    d,
                    '"' | '<' | '>' | '|' | '*' | '?' | '\n' | '\r' | '%' | ')' | '(' | ';' | ' '
                ) {
                    break;
                }
                j += 1;
            }
            let p: String = cs[i..j].iter().collect();
            let p = p.trim().trim_end_matches(['\\', '/']).to_string();
            if p.len() > 3 {
                out.push(p);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out.sort();
    out.dedup();
    out
}

/// 扫所有脚本，找出引用了「不存在的引擎路径」的地方。
pub fn check_script_paths(
    scripts: &[ModelScript],
    llama: &str,
    sd: &str,
    comfy: &str,
    strata: &str,
) -> Vec<PathIssue> {
    let rules: [(&str, &str, &[&str]); 4] = [
        ("llama", llama.trim(), &["llama-server", "llama.cpp", "\\llama\\", "/llama/"]),
        ("sd", sd.trim(), &["sd-server", "stable-diffusion"]),
        ("comfy", comfy.trim(), &["comfyui"]),
        ("strata", strata.trim(), &["strata"]),
    ];
    let mut out: Vec<PathIssue> = Vec::new();
    for s in scripts {
        let Some(content) = read_script_text(&s.path) else {
            continue;
        };
        for path in abs_paths(&content) {
            if std::path::Path::new(&path).exists() {
                continue;
            }
            let low = path.to_ascii_lowercase();
            for (engine, target, keys) in rules {
                if target.is_empty() {
                    continue;
                }
                if !keys.iter().any(|k| low.contains(k)) {
                    continue;
                }
                if low.contains(&target.to_ascii_lowercase()) {
                    continue; // 已经是新路径了，只是里面的文件缺失，不归这里管
                }
                out.push(PathIssue {
                    file: s.name.clone(),
                    script_path: s.path.clone(),
                    path: path.clone(),
                    engine: engine.to_string(),
                    fix_to: target.to_string(),
                });
                break;
            }
        }
    }
    out
}

/// 按 check_script_paths 的结果改脚本：把失效路径换成设置里的新路径。
/// 保留原来的换行风格（.bat 必须 CRLF），并先写一份 .bak；若原路径指向可执行文件，保留其文件名后缀。
pub fn fix_script_paths(s: &ModelScript, issues: &[PathIssue]) -> std::io::Result<usize> {
    let content = read_script_text(&s.path)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "脚本读不到"))?;
    let mut fixed = content.clone();
    let mut n = 0usize;
    for it in issues {
        if it.script_path != s.path {
            continue;
        }
        let sep = if it.path.contains('/') { "/" } else { "\\" };
        let mut to = if it.path.contains('/') {
            it.fix_to.replace('\\', "/")
        } else {
            it.fix_to.clone()
        };
        let old_low = it.path.to_ascii_lowercase();
        if old_low.ends_with(".exe") || old_low.ends_with(".cmd") || old_low.ends_with(".bat") {
            let to_low = to.to_ascii_lowercase();
            if !(to_low.ends_with(".exe") || to_low.ends_with(".cmd") || to_low.ends_with(".bat")) {
                if let Some(fname) = it.path.rsplit(['\\', '/']).next() {
                    to = format!("{}{}{}", to.trim_end_matches(['\\', '/']), sep, fname);
                }
            }
        }
        if fixed.contains(&it.path) {
            fixed = fixed.replace(&it.path, &to);
            n += 1;
        }
    }
    if n == 0 {
        return Ok(0);
    }
    ensure_utf8_script(&s.path)?;
    let bak = s.path.with_extension("bak");
    let _ = std::fs::copy(&s.path, &bak);
    let crlf = content.contains("\r\n");
    let mut out = String::new();
    for line in fixed.replace("\r\n", "\n").lines() {
        out.push_str(line);
        out.push_str(if crlf { "\r\n" } else { "\n" });
    }
    crate::config::atomic_write(&s.path, out.as_bytes())?;
    Ok(n)
}

/// Windows 上找一个可用的 bash.exe（Git for Windows / MSYS2）。
#[cfg(target_os = "windows")]
pub fn find_bash() -> Option<String> {
    for cand in [
        "C:\\Program Files\\Git\\bin\\bash.exe",
        "C:\\Program Files\\Git\\usr\\bin\\bash.exe",
        "C:\\Program Files (x86)\\Git\\bin\\bash.exe",
    ] {
        if std::path::Path::new(cand).exists() {
            return Some(cand.to_string());
        }
    }
    // PATH 里的 bash.exe（经 sys_tool + 超时保护避免挂起）
    let mut cmd = crate::proc::hidden(crate::proc::sys_tool("where"));
    cmd.arg("bash.exe");
    let (ok, s) = crate::system::run_cmd_timeout(cmd, std::time::Duration::from_secs(5), false);
    if ok {
        if let Some(line) = s.lines().map(|l| l.trim()).find(|l| !l.is_empty()) {
            return Some(line.to_string());
        }
    }
    None
}

/// 非 Windows 平台没有 bash 探测需求（脚本本身就是 .sh，直接 setsid 起）。
#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn find_bash() -> Option<String> {
    None
}

/// 读脚本正文：UTF-8 优先，非 UTF-8（老 ANSI/GBK 脚本）用有损解码。
///
/// 以前统一 `read_to_string`，一个 GBK 编码的中文注释就让整个脚本在扫描时被
/// 静默丢弃（导入成功但列表里没有）。有损解码只用于读路径（识别/启动/看元数据），
/// 真正要改写时会先过 `ensure_utf8_script`。
pub(crate) fn read_script_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// 改写守门：原文件不是 UTF-8 就拒绝写入。
/// 有损解码后的文本写回，会把原文里的中文注释/名称永久变成 `�`。
fn ensure_utf8_script(path: &Path) -> std::io::Result<()> {
    let bytes = std::fs::read(path)?;
    if std::str::from_utf8(&bytes).is_err() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "脚本不是 UTF-8 编码，启动器不改写它（会破坏中文内容）；请先另存为 UTF-8",
        ));
    }
    Ok(())
}

/// 读取脚本的元数据注释行值（`@name` / `@note` 等）。
pub fn read_meta(path: &std::path::Path, key: &str) -> Option<String> {
    let content = read_script_text(path)?;
    parse_meta(&content, key).filter(|v| !v.is_empty())
}

/// CMD 会在 `rem` 注释被识别前解析行内元字符；生成 BAT 注释时将其替换为空格。
pub(crate) fn sanitize_bat_metadata_value(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if matches!(c, '\r' | '\n' | '%' | '!' | '&' | '|' | '<' | '>' | '^' | '(' | ')' | '"') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// 写入或替换脚本的元数据注释行（`@name` / `@note` 等）。
/// .bat 用 `rem @key value` 前缀，其他用 `# @key value`；没有该行时插在文件开头（跳过 shebang / @echo off）。
pub fn set_meta(path: &std::path::Path, key: &str, value: &str) -> std::io::Result<()> {
    let content = read_script_text(path)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "脚本读不到"))?;
    let is_bat = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
        .unwrap_or(false);
    let prefix = if is_bat { "rem" } else { "#" };
    let clean = if is_bat {
        let safe = sanitize_bat_metadata_value(value);
        if safe != value {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "BAT 元数据不能包含 CMD 控制字符或换行",
            ));
        }
        safe
    } else {
        value.chars().filter(|c| *c != '\r' && *c != '\n').collect()
    };
    let new_line = format!("{} {} {}", prefix, key, clean.trim());

    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
    let mut replaced = false;
    for line in lines.iter_mut() {
        let trimmed = line.trim();
        let rest = strip_comment_prefix(trimmed);
        if rest.len() < trimmed.len() && strip_meta_key(rest, key).is_some() {
            *line = new_line.clone();
            replaced = true;
            break;
        }
    }
    if !replaced {
        let mut at = 0usize;
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim();
            if t.starts_with("#!") || t.eq_ignore_ascii_case("@echo off") {
                at = i + 1;
            } else if t.is_empty() {
                continue;
            } else {
                break;
            }
        }
        lines.insert(at, new_line);
    }
    // 保持原文件的换行风格：Windows 的 .bat 写成纯 LF 会被 cmd 按块撕行
    let sep = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let text = lines.join(sep) + sep;
    ensure_utf8_script(path)?;
    crate::config::atomic_write(path, text.as_bytes())
}

/// 修改脚本端口：改写 PORT= 变量和 @port 元数据（同时兼容 .sh 与 .bat，保留原引号与换行风格）。
pub fn update_port(content: &str, new_port: &str) -> String {
    use regex::Regex;
    use std::sync::OnceLock;
    let sep = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');

    static RE_META: OnceLock<Regex> = OnceLock::new();
    static RE_BAT: OnceLock<Regex> = OnceLock::new();
    static RE_SH: OnceLock<Regex> = OnceLock::new();
    static RE_SH_DEFAULT: OnceLock<Regex> = OnceLock::new();
    // @port 元数据：支持 `# @port 8092` / `rem @port 8292` / `REM @port 8292` / `:: @port 8292`
    let re_meta = RE_META.get_or_init(|| {
        Regex::new(r"^(?P<pfx>\s*(?:#|(?i:rem)\s+|::)\s*@port\s+)\d+(?P<sfx>\s*)$")
            .expect("valid meta port regex")
    });
    // .bat: `set "PORT=8292"` / `set PORT=8292`
    let re_bat = RE_BAT.get_or_init(|| {
        Regex::new(r#"^(?P<pfx>\s*(?i:set\s+"?PORT=))\d+(?P<sfx>"?\s*)$"#)
            .expect("valid bat port regex")
    });
    // .sh: `PORT=8092` / `export PORT=8092` / `PORT="8092"`
    let re_sh = RE_SH.get_or_init(|| {
        Regex::new(r#"^(?P<pfx>\s*(?:export\s+)?PORT="?'?)\d+(?P<sfx>"?'?\s*)$"#)
            .expect("valid sh port regex")
    });
    // .sh 带环境变量默认值：`PORT=${SAYA_PORT:-8081}` / `PORT="${PORT:-8081}"`
    let re_sh_default = RE_SH_DEFAULT.get_or_init(|| {
        Regex::new(r#"^(?P<pfx>\s*(?:export\s+)?PORT=["']?\$\{[A-Za-z_][A-Za-z0-9_]*:-)\d+(?P<sfx>\}["']?\s*)$"#)
            .expect("valid sh default port regex")
    });

    let mut updated_var = false;
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        let replaced = if let Some(caps) = re_meta.captures(line) {
            format!("{}{}{}", &caps["pfx"], new_port, &caps["sfx"])
        } else if let Some(caps) = re_bat.captures(line) {
            updated_var = true;
            format!("{}{}{}", &caps["pfx"], new_port, &caps["sfx"])
        } else if let Some(caps) = re_sh.captures(line) {
            updated_var = true;
            format!("{}{}{}", &caps["pfx"], new_port, &caps["sfx"])
        } else if let Some(caps) = re_sh_default.captures(line) {
            updated_var = true;
            format!("{}{}{}", &caps["pfx"], new_port, &caps["sfx"])
        } else {
            line.to_string()
        };
        lines.push(replaced);
    }

    // 未定义 PORT= 变量时，兜底改写非注释命令行里直接写死的 --port N / --port=N
    // （也识别 Strata 导入脚本那类 `"--port" "8080"` 的写法）
    if !updated_var {
        for line in &mut lines {
            if tune::is_script_comment(line) {
                continue;
            }
            if let Some(next) = set_cli_port_in_line(line, new_port) {
                *line = next;
                break;
            }
        }
    }

    let mut out = lines.join(sep);
    if trailing_nl {
        out.push_str(sep);
    }
    out
}

/// 从脚本内容提取模型文件的完整路径（优先读 `MODEL=` 变量，否则解析命令行 `-m` / `--model` / `--model-path`，
/// 并展开脚本内 `set` 变量、`%~dp0`、`$HOME`、`%USERPROFILE%`、`%LOCALAPPDATA%`）。
pub fn extract_model_path_in(content: &str, script_dir: Option<&Path>) -> Option<String> {
    if let Some(raw) = extract_var(content, "MODEL") {
        let expanded = tune::expand_script_vars(&raw, content, script_dir);
        if !expanded.is_empty() {
            return Some(expanded);
        }
    }
    for line in content.lines() {
        if tune::is_script_comment(line) {
            continue;
        }
        let toks = tune::split_cmd_tokens(line);
        for (i, tok) in toks.iter().enumerate() {
            let cand = if let Some(v) = tok
                .strip_prefix("--model-path=")
                .or_else(|| tok.strip_prefix("--model="))
                .or_else(|| tok.strip_prefix("-m="))
            {
                v
            } else if tok == "-m" || tok == "--model" || tok == "--model-path" {
                toks.get(i + 1).map(|s| s.as_str()).unwrap_or("")
            } else {
                continue;
            };
            if cand.is_empty() || cand.starts_with('-') || cand == "^" || cand == "\\" {
                continue;
            }
            let expanded = tune::expand_script_vars(cand, content, script_dir);
            if !expanded.is_empty() {
                return Some(expanded);
            }
        }
    }
    None
}

/// 自动识别根目录：从给定根目录找含目标可执行文件的目录。
/// 规则：先看根目录本身，再看 bin/ 子目录，再递归查找（最多 2 层）。
/// 返回找到的目录（含可执行文件），找不到返回原根目录。
pub fn find_exec_dir(root: &str, exe: &str) -> String {
    use std::path::Path;
    let root_path = Path::new(root);
    if !root_path.is_dir() {
        return root.to_string();
    }

    // 1. 根目录本身
    if root_path.join(exe).is_file() {
        return root.to_string();
    }

    // 2. 递归查找（最多 2 层深），优先 bin/ 目录
    let mut found_bin: Option<std::path::PathBuf> = None;
    let mut found_other: Option<std::path::PathBuf> = None;
    let mut stack: Vec<(std::path::PathBuf, usize)> = vec![(root_path.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 2 {
            continue;
        }
        let ok = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in ok.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            if p.join(exe).is_file() {
                let is_bin = p.file_name().map(|n| n == "bin").unwrap_or(false);
                if is_bin && found_bin.is_none() {
                    found_bin = Some(p.clone());
                } else if found_other.is_none() {
                    found_other = Some(p.clone());
                }
            }
            stack.push((p, depth + 1));
        }
    }

    if let Some(p) = found_bin {
        return p.display().to_string();
    }
    if let Some(p) = found_other {
        return p.display().to_string();
    }

    // 找不到就返回原根目录（用户自己判断）
    root.to_string()
}

/// 平台当前的可执行文件后缀。
fn exe_suffix() -> &'static str {
    if is_windows() {
        ".exe"
    } else {
        ""
    }
}

/// 找 llama.cpp 目录（自动识别 bin，含 llama-server）。
pub fn resolve_llama_dir(root: &str) -> String {
    find_exec_dir(root, &format!("llama-server{}", exe_suffix()))
}

/// 找 sd.cpp 目录（含 sd-server）。
pub fn resolve_sd_dir(root: &str) -> String {
    find_exec_dir(root, &format!("sd-server{}", exe_suffix()))
}

/// 获取 llama.cpp 版本号：运行 llama-server --version 并解析。
/// 返回版本字符串（如 "1.0.0-dev (build 1, commit b1b770d)"），找不到返回空。
/// llama.cpp 的「当前版本」指针：`current.txt` 里写构建目录名（如 llama-b12833-windows-cuda135-x64）。
/// 升级 llama.cpp 只需改这一个文件，启动器不用重新配置。
pub fn llama_current_pointer() -> Option<String> {
    type PtrCache = std::sync::Mutex<Option<(std::time::Instant, Option<String>)>>;
    static PTR_CACHE: std::sync::OnceLock<PtrCache> = std::sync::OnceLock::new();
    let cell = PTR_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    {
        let g = cell.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, ref val)) = *g {
            if at.elapsed() < std::time::Duration::from_secs(5) {
                return val.clone();
            }
        }
    }
    let mut found: Option<String> = None;
    #[allow(unused_mut)]
    let mut roots: Vec<std::path::PathBuf> = vec![crate::engine::exe_dir()];
    #[cfg(target_os = "windows")]
    {
        roots.push(std::path::PathBuf::from(r"D:\llama"));
        roots.push(std::path::PathBuf::from(r"C:\llama"));
    }
    for root in roots {
        let ptr = root.join("current.txt");
        // 按字节读入：记事本可能存成 ANSI/GBK，或 UTF-8 带 BOM；
        // 直接 read_to_string 遇 GBK 会 Err 静默回落、带 BOM 时首字符 \u{feff} 不被 trim 去掉 → 配置静默失效
        let Ok(raw) = std::fs::read(&ptr) else {
            continue;
        };
        let raw = raw.strip_prefix(&[0xEFu8, 0xBB, 0xBF]).unwrap_or(&raw);
        let text = String::from_utf8_lossy(raw);
        let name = text.trim().trim_matches('"');
        if name.is_empty() {
            continue;
        }
        let dir = root.join(name);
        if dir.exists() {
            found = Some(dir.display().to_string());
            break;
        }
    }
    // 若未命中 current.txt，自动回落到程序自带的 llamacpp/latest 槽位
    if found.is_none() {
        let latest_dir = crate::engine::llama_root().join(crate::engine::LLAMA_LATEST_DIR);
        let resolved = resolve_llama_dir(&latest_dir.to_string_lossy());
        if !resolved.is_empty()
            && Path::new(&resolved)
                .join(format!("llama-server{}", exe_suffix()))
                .is_file()
        {
            found = Some(resolved);
        }
    }
    // macOS / Linux：若未配置路径且无 current.txt / latest，自动探测 Homebrew / 系统 PATH 中的 llama-server
    #[cfg(not(target_os = "windows"))]
    if found.is_none() {
        for cand in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
            let dir = std::path::Path::new(cand);
            if dir.join("llama-server").is_file() {
                found = Some(cand.to_string());
                break;
            }
        }
    }
    *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), found.clone()));
    found
}

/// 实际使用的 llama.cpp 目录：配置里填了就用手填的，留空则跟随 `current.txt` 或 `llamacpp/latest`。
pub fn llama_dir_resolved(configured: &str) -> String {
    let c = configured.trim();
    if !c.is_empty() {
        return c.to_string();
    }
    llama_current_pointer().unwrap_or_default()
}

/// 把「版本路径」写成脚本可以 `call` 的单一来源文件。
///
/// 动机：llama.cpp 每升级一次，几十个脚本里写死的 `set "LLAMA_DIR=D:\llama\llama-bxxxxx-..."`
/// 就全部过期，挨个改不现实。改成脚本统一 `call "%~dp0..\llama-path.bat"` 之后，
/// 升级只要改 scripts\llama-path.bat 里那一行。
///
/// strata-path.bat **不在这里生成**：strata 的安装位置由主人自己维护，程序不覆盖它。
/// 清理写入 `.bat` `set "VAR=VAL"` 的路径值：剔除换行与双引号，转义 `%` 为 `%%`。
fn escape_bat_set_val(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\r' | '\n' | '"' => {}
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out
}

pub fn write_path_env_files(paths: &LaunchPaths) -> std::io::Result<()> {
    let dir = scripts_dir();
    std::fs::create_dir_all(&dir)?;
    let llama = llama_dir_resolved(&paths.llama);
    let items = [
        ("llama-path.bat", "LLAMA_DIR", llama),
        ("comfy-path.bat", "WORK_DIR", paths.comfy.clone()),
        ("sd-path.bat", "SD_DIR", paths.sd.clone()),
    ];
    for (name, var, val) in items {
        let safe_val = escape_bat_set_val(&val);
        let mut body = String::with_capacity(200);
        body.push_str("@echo off\r\n");
        body.push_str(&format!(
            "rem 全启动器 {var} 的唯一来源：升级／搬家只改这一行，所有脚本自动跟随\r\n"
        ));
        body.push_str(&format!("set \"{var}={safe_val}\"\r\n"));
        crate::config::atomic_write(&dir.join(name), body.as_bytes())?;
    }

    // Strata 特殊：路径是「安装根目录」，脚本要用 STRATA_ROOT + STRATA 两个变量；
    // 设置页选过目录就自动重写，没选（空）则保留主人手写的那份，不覆盖。
    //
    // 注意：设置页的文件夹选择器很容易选到 `<Strata>\control`（bin 就在它下面），
    // 以前直接把它当根写进 STRATA_ROOT，脚本展开成
    // `<Strata>\control\control\bin\strata.cmd`，cmd 找不到文件、退出码 0，
    // 界面上就表现为「启动后立刻退出（退出码 0）」。这里两种层级都认。
    if !paths.strata.trim().is_empty() {
        let raw = paths.strata.trim();
        let direct = std::path::Path::new(raw)
            .join("control")
            .join("bin")
            .join("strata.cmd");
        let as_control = std::path::Path::new(raw).join("bin").join("strata.cmd");
        // 不像安装根、也不像 control 目录（路径敲错/还没装）时不覆盖，免得越写越坏
        if !direct.is_file() && !as_control.is_file() {
            return Ok(());
        }
        let root = if !direct.is_file() && as_control.is_file() {
            std::path::Path::new(raw)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| raw.to_string())
        } else {
            raw.to_string()
        };
        let cmd = std::path::Path::new(&root)
            .join("control")
            .join("bin")
            .join("strata.cmd");
        let safe_root = escape_bat_set_val(&root);
        let safe_cmd = escape_bat_set_val(&cmd.display().to_string());
        let mut body = String::with_capacity(320);
        body.push_str("@echo off\r\n");
        body.push_str("rem 全启动器 STRATA_ROOT / STRATA 的唯一来源：设置页选 Strata 目录后自动重写\r\n");
        body.push_str(&format!("set \"STRATA_ROOT={safe_root}\"\r\n"));
        body.push_str(&format!("set \"STRATA={safe_cmd}\"\r\n"));
        crate::config::atomic_write(&dir.join("strata-path.bat"), body.as_bytes())?;
    }
    Ok(())
}

pub fn llama_version(llama_dir: &str) -> String {
    let server = std::path::Path::new(llama_dir).join(format!("llama-server{}", exe_suffix()));
    if !server.exists() {
        return String::new();
    }
    // llama-server 把 --version 打到 stderr，带 8 秒超时防止损坏/被拦的二进制永久锁死探测线程
    let mut cmd = crate::proc::hidden(&server);
    cmd.arg("--version");
    let (_, text) = crate::system::run_cmd_timeout(cmd, std::time::Duration::from_secs(8), true);
    parse_llama_version(&text)
}

/// 从 llama-server --version 输出解析版本号。
/// 格式：`version: 1.0.0-dev (build 1, commit b1b770d)`
fn parse_llama_version(out: &str) -> String {
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("version:") {
            let v = rest.trim();
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    String::new()
}

/// 判断文件是否为多模态视觉投影文件（支持 `.gguf` 与 `.strata` 两种格式）。
/// 识别规则：
/// - `.gguf`：文件名含 `mmproj`（如 `mmproj-F16.gguf`、`model.mmproj-Q8_0.gguf`）。
/// - `.strata`：文件名含 `mmproj` / `projector` / `vision-proj` / `vision_proj` /
///   `vision-encoder` / `vision_encoder` / `vl-proj` / `vl_proj`，或包含独立 `vision` 分段
///   （如 `Inkling-2-Mini-Vision-v2.strata`、`Inkling-2-Mini-Vision.strata`）且不含主模型特征
///   （`instruct` / `chat` / `base` / `sq10` / `sq15` / `sq20` / `sq64` / `sq96` / `sq128` / `sq-`）。
pub fn is_vision_projector_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let low = name.to_ascii_lowercase();
    if low.ends_with(".gguf") {
        return low.contains("mmproj");
    }
    let Some(stem) = low.strip_suffix(".strata") else {
        return false;
    };
    if stem.contains("mmproj")
        || stem.contains("projector")
        || stem.contains("vision-proj")
        || stem.contains("vision_proj")
        || stem.contains("vision-encoder")
        || stem.contains("vision_encoder")
        || stem.contains("vl-proj")
        || stem.contains("vl_proj")
    {
        return true;
    }
    // 识别 Strata 原生视觉分片（如 `Inkling-2-Mini-Vision-v2.strata`），同时避免误伤含 Vision 的主模型
    let tokens: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let has_vision_tok = tokens.contains(&"vision");
    if !has_vision_tok {
        return false;
    }
    let looks_main_model = tokens.iter().any(|t| {
        matches!(
            *t,
            "instruct" | "chat" | "base" | "sq" | "sq10" | "sq15" | "sq20" | "sq64" | "sq96" | "sq128"
        )
    });
    !looks_main_model
}

/// 查找同目录全部匹配的视觉投影文件（支持 `.gguf` 与 `.strata`），按匹配度降序排列。
///
/// - `.strata` 模型优先匹配同目录 `.strata` 视觉文件，其次回退 `.gguf` mmproj；
/// - `.gguf` 模型仅自动匹配 `.gguf` mmproj（避免给 `llama-server` 传入不兼容的 `.strata` 视觉文件）。
///
/// 同目录存在多个候选时，优先按扩展名一致性和文件名前缀/词元重合度排序。
pub fn find_all_mmproj(model_path: &str) -> Vec<String> {
    let model = std::path::Path::new(model_path);
    let Some(dir) = model.parent() else {
        return Vec::new();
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
    let model_tokens: std::collections::HashSet<&str> = model_stem_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .collect();
    let strata_model = is_strata_file(model_path);

    let mut candidates: Vec<(u8, usize, String, String)> = Vec::new();
    let collect_mmproj_in = |scan_dir: &Path, min_overlap: usize, out: &mut Vec<(u8, usize, String, String)>| {
        let Ok(entries) = std::fs::read_dir(scan_dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let fname_low = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if fname_low == model_name_low || !is_vision_projector_file(&p) {
                continue;
            }
            let cand_is_strata = fname_low.ends_with(".strata");
            if !strata_model && cand_is_strata {
                continue;
            }
            // 优先级：0 = 与模型同扩展名，1 = 跨扩展名回退（仅 .strata 模型回退 .gguf）
            let ext_rank: u8 = if strata_model == cand_is_strata { 0 } else { 1 };
            let cand_stem = p
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let overlap = cand_stem
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| t.len() >= 2 && model_tokens.contains(t))
                .count();
            if overlap < min_overlap {
                continue;
            }
            out.push((ext_rank, overlap, fname_low, p.display().to_string()));
        }
    };
    collect_mmproj_in(dir, 0, &mut candidates);
    // 兼容把模型放在独立子目录、共享 mmproj 放在上一级模型的仓库布局（仅高词元重合时匹配，避免错挂其它模型视觉）
    if candidates.is_empty() {
        if let Some(parent) = dir.parent() {
            collect_mmproj_in(parent, 2, &mut candidates);
        }
    }
    candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    candidates.into_iter().map(|(_, _, _, path)| path).collect()
}

/// 检测模型是否支持视觉：检查同目录是否有匹配的视觉投影文件（支持 `.gguf` 与 `.strata`）。
///
/// 同目录存在多个候选时，优先按文件名前缀/词元重合度匹配当前模型。
pub fn find_mmproj(model_path: &str) -> Option<String> {
    find_all_mmproj(model_path).into_iter().next()
}

/// 判断文件是否为模型的伴随辅助权重（视觉投影、Qwen4 PLE、MTP、N-gram 等），
/// 扫描/拖放模型目录时应跳过这些文件，避免误导入为独立对话模型。
pub fn is_auxiliary_model_file(path: &Path) -> bool {
    if is_vision_projector_file(path) {
        return true;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let low = name.to_ascii_lowercase();
    let stem = if let Some(s) = low.strip_suffix(".gguf") {
        s
    } else if let Some(s) = low.strip_suffix(".strata") {
        s
    } else if let Some(s) = low.strip_suffix(".bin") {
        s
    } else {
        return false;
    };
    if stem.contains("n-gram") || stem.contains("n_gram") {
        return true;
    }
    // 跳过 Strata prepared/ 目录下的内部拆分 trunk 文件（如 trunk40-GSQ-RCO-IQ3_XXS.gguf）
    if let Some(rest) = stem.strip_prefix("trunk") {
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    stem.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| matches!(t, "ple" | "mtp" | "ngram" | "ngrm" | "dflash" | "dflash2"))
}

/// 模型同目录下自动探测到的 Qwen4 / Strata 伴随组件（PLE、MTP、DFlash2、N-gram、Expert 路由表、Tokenizer）。
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct ModelCompanions {
    pub ple_gguf: Option<String>,
    pub mtp: Option<String>,
    pub dflash: Option<String>,
    pub ngram: Option<String>,
    pub expert_profile: Option<String>,
    pub tokenizer: Option<String>,
}

impl ModelCompanions {
    pub fn is_empty(&self) -> bool {
        self.ple_gguf.is_none()
            && self.mtp.is_none()
            && self.dflash.is_none()
            && self.ngram.is_none()
            && self.expert_profile.is_none()
            && self.tokenizer.is_none()
    }
}

/// 扫描模型同目录，按词元重合度自动关联 PLE（`*-PLE-*.gguf`）、MTP（`*-MTP.strata/.gguf` 或 `mtp-rt-*` 目录）、
/// N-gram（`*ngram*`/`*ngrm*`）与 Tokenizer 目录。
pub fn find_model_companions(model_path: &str) -> ModelCompanions {
    let mut out = ModelCompanions::default();
    let model = Path::new(model_path);
    let Some(dir) = model.parent() else {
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
    let model_tokens: std::collections::HashSet<&str> = model_stem_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .collect();
    let strata_model = is_strata_file(model_path);

    let tok_sub = dir.join("tokenizer");
    if tok_sub.is_dir()
        && (tok_sub.join("tokenizer.json").is_file()
            || tok_sub.join("tokenizer_config.json").is_file())
    {
        out.tokenizer = Some(tok_sub.display().to_string());
    } else if dir.join("tokenizer.json").is_file() {
        out.tokenizer = Some(dir.display().to_string());
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut scan_files: Vec<PathBuf> = Vec::new();
    let mut mtp_dir_cands: Vec<(String, String)> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_file() {
            scan_files.push(p);
        } else if p.is_dir() {
            let sub = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            // Strata 0.2.29+ 运行时目录式 MTP（如 prepared/GSQ-RCO-IQ3_XXS/mtp-rt-blk40/）
            if sub.starts_with("mtp-rt")
                && (p.join("experts.bin").is_file()
                    || p.join("dense.bin").is_file()
                    || p.join("draft_vocab.bin").is_file())
            {
                mtp_dir_cands.push((sub, p.display().to_string()));
            } else if matches!(sub.as_str(), "ngram" | "ngrm" | "ple" | "mtp" | "dflash" | "dflash2" | "draft" | "companions") {
                if let Ok(sub_rd) = std::fs::read_dir(p) {
                    for se in sub_rd.flatten() {
                        let sp = se.path();
                        if sp.is_file() {
                            scan_files.push(sp);
                        }
                    }
                }
            }
        }
    }
    // 兼容 HuggingFace 仓库把量化权重放子文件夹、ngram/ 放仓库根目录的布局
    if let Some(parent) = dir.parent() {
        for sub_name in ["ngram", "ngrm"] {
            let p = parent.join(sub_name);
            if p.is_dir() {
                if let Ok(sub_rd) = std::fs::read_dir(p) {
                    for se in sub_rd.flatten() {
                        let sp = se.path();
                        if sp.is_file() {
                            scan_files.push(sp);
                        }
                    }
                }
            }
        }
    }
    let mut ple_cands: Vec<(usize, String, String)> = Vec::new();
    let mut mtp_cands: Vec<(u8, usize, String, String)> = Vec::new();
    let mut dflash_cands: Vec<(u8, usize, String, String)> = Vec::new();
    let mut ngram_cands: Vec<(u8, usize, String, String)> = Vec::new();
    let mut expert_cands: Vec<(usize, String, String)> = Vec::new();

    for p in scan_files {
        let fname_low = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if fname_low == model_name_low {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "gguf" | "strata" | "bin" | "ngram" | "dat") {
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
        let overlap = tokens
            .iter()
            .filter(|t| t.len() >= 2 && model_tokens.contains(**t))
            .count();
        let path_str = p.display().to_string();

        if ext == "bin" && tokens.contains(&"expert") && tokens.contains(&"profile") {
            expert_cands.push((overlap, fname_low, path_str));
        } else if ext == "gguf" && tokens.contains(&"ple") {
            ple_cands.push((overlap, fname_low, path_str));
        } else if matches!(ext.as_str(), "strata" | "gguf") && tokens.contains(&"mtp") {
            let ext_rank: u8 = if strata_model == (ext == "strata") { 0 } else { 1 };
            mtp_cands.push((ext_rank, overlap, fname_low, path_str));
        } else if matches!(ext.as_str(), "strata" | "gguf")
            && (tokens.contains(&"dflash") || tokens.contains(&"dflash2") || cand_stem.contains("dflash"))
        {
            let ext_rank: u8 = if strata_model == (ext == "strata") { 0 } else { 1 };
            dflash_cands.push((ext_rank, overlap, fname_low, path_str));
        } else if tokens.contains(&"ngram")
            || tokens.contains(&"ngrm")
            || cand_stem.contains("n-gram")
            || cand_stem.contains("n_gram")
        {
            let ext_rank: u8 = if strata_model == (ext == "strata") { 0 } else { 1 };
            ngram_cands.push((ext_rank, overlap, fname_low, path_str));
        }
    }

    expert_cands.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    out.expert_profile = expert_cands.into_iter().next().map(|(_, _, p)| p);

    ple_cands.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    out.ple_gguf = ple_cands.into_iter().next().map(|(_, _, p)| p);

    mtp_dir_cands.sort_by(|a, b| a.0.cmp(&b.0));
    mtp_cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    out.mtp = mtp_dir_cands
        .into_iter()
        .next()
        .map(|(_, p)| p)
        .or_else(|| mtp_cands.into_iter().next().map(|(_, _, _, p)| p));

    dflash_cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    out.dflash = dflash_cands.into_iter().next().map(|(_, _, _, p)| p);

    ngram_cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    out.ngram = ngram_cands.into_iter().next().map(|(_, _, _, p)| p);

    out
}

/// 在同目录、父目录的兄弟模型目录以及用户配置的 `extra_dirs`（及其一级子目录）中
/// 查找与 `model_path` 匹配的共享 PLE 权重文件（如 `*-PLE-Q8_0.gguf`），按词元重合度与 Q8 优先排序。
pub fn find_shared_ple_file(model_path: &str, extra_dirs: &[String]) -> Option<String> {
    if let Some(local) = find_model_companions(model_path).ple_gguf {
        return Some(local);
    }
    let model = Path::new(model_path.trim());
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
    let model_tokens: std::collections::HashSet<&str> = model_stem_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .collect();

    let mut seen_dirs: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut scan_dirs: Vec<PathBuf> = Vec::new();
    let mut push_dir = |d: PathBuf| {
        if !d.is_dir() {
            return;
        }
        let key = norm_path_cmp(&d.to_string_lossy());
        if seen_dirs.insert(key) {
            scan_dirs.push(d);
        }
    };

    if let Some(parent_root) = model.parent().and_then(|d| d.parent()) {
        if let Ok(rd) = std::fs::read_dir(parent_root) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    push_dir(p);
                }
            }
        }
    }
    for raw in extra_dirs {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let base = PathBuf::from(t);
        push_dir(base.clone());
        if let Ok(rd) = std::fs::read_dir(&base) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    push_dir(p);
                }
            }
        }
    }

    let mut cands: Vec<(usize, u8, String, String)> = Vec::new();
    for dir in scan_dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let fname_low = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if fname_low == model_name_low || fname_low.ends_with(".part") || fname_low.ends_with(".done") {
                continue;
            }
            let ext_ok = p
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| x.eq_ignore_ascii_case("gguf"));
            if !ext_ok {
                continue;
            }
            if !(fname_low.contains("ple-") || fname_low.contains("-ple") || fname_low.contains("_ple")) {
                continue;
            }
            let stem_low = p
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let overlap = stem_low
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| t.len() >= 2 && model_tokens.contains(*t))
                .count();
            if !model_tokens.is_empty() && overlap == 0 {
                continue;
            }
            let q8_rank: u8 = if fname_low.contains("q8") { 1 } else { 0 };
            let path_str = p.display().to_string();
            let path_low = path_str.to_ascii_lowercase();
            cands.push((overlap, q8_rank, path_low, path_str));
        }
    }
    cands.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    cands.into_iter().next().map(|(_, _, _, p)| p)
}

/// 从 strata 脚本内容里解析 `--model XXX`（`strata tune auto` 的 target）。
///
/// 只认命令意义上的行（跳过 `rem` / `#` / `::` 注释），支持 `--model x`、`--model=x`、
/// 逐参数加引号（`"--model" "x"`）以及带单/双引号的值，避免把 `--model-path` 误匹配成 `-path`；取不到返回空串。
pub fn strata_model_of(content: &str) -> String {
    for raw in content.lines() {
        if tune::is_script_comment(raw) {
            continue;
        }
        let toks = tune::split_cmd_tokens(raw);
        for (i, tok) in toks.iter().enumerate() {
            let cand = if let Some(v) = tok.strip_prefix("--model=") {
                v.trim_matches('"').trim_matches('\'')
            } else if tok == "--model" {
                toks.get(i + 1)
                    .map(|s| s.trim_matches('"').trim_matches('\''))
                    .unwrap_or("")
            } else {
                continue;
            };
            if !cand.is_empty() && !cand.starts_with('-') && cand != "^" && cand != "\\" {
                return cand.to_string();
            }
        }
    }
    String::new()
}

/// 同步跑一次 strata CLI，返回 stdout+stderr 合并文本。
///
/// 只用于 `--plan` / `presets list` 这类几秒钟就返回的命令；真正跑调参用
/// 后台线程（它会跑二十分钟）。
pub fn run_strata_cli(bin: &str, args: &[&str]) -> String {
    let bin = bin.trim();
    if bin.is_empty() {
        return String::new();
    }
    #[cfg(target_os = "windows")]
    let cmd = {
        let low = bin.to_ascii_lowercase();
        if low.ends_with(".cmd") || low.ends_with(".bat") {
            if args.iter().any(|a| crate::proc::has_win_cmd_meta(a)) {
                return crate::i18n::t("参数包含不安全的批处理元字符（& | ^ % ! < > \" 或换行），已拒绝执行").to_string();
            }
            crate::proc::win_cmd_batch(bin, args)
        } else {
            let mut c = crate::proc::hidden(bin);
            c.args(args);
            c
        }
    };
    #[cfg(not(target_os = "windows"))]
    let cmd = {
        let mut c = crate::proc::hidden(bin);
        c.args(args);
        c
    };
    let (_ok, out) = crate::system::run_cmd_timeout(
        cmd,
        std::time::Duration::from_secs(30),
        true,
    );
    out
}

fn same_model_norm(na: &str, nb: &str) -> bool {
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    // 若双方都是多分片 GGUF（如 *-00001-of-00002.gguf 与 *-00002-of-00002.gguf），同一目录且分片前缀相同也视为同一模型
    let pa = Path::new(na);
    let pb = Path::new(nb);
    if let (Some(da), Some(db), Some(fa), Some(fb)) = (
        pa.parent(),
        pb.parent(),
        pa.file_name().and_then(|n| n.to_str()),
        pb.file_name().and_then(|n| n.to_str()),
    ) {
        if da == db {
            if let (Some((sa, _, ta, _, _)), Some((sb, _, tb, _, _))) = (
                crate::ui::parse_gguf_shard_parts(fa),
                crate::ui::parse_gguf_shard_parts(fb),
            ) {
                return ta == tb && sa.eq_ignore_ascii_case(&sb);
            }
        }
    }
    false
}

fn canonicalize_norm_cached(cleaned: &str) -> String {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = launch::norm_path_cmp(cleaned);
    let now = Instant::now();
    if let Ok(g) = cell.lock() {
        if let Some((at, canon)) = g.get(&key) {
            if now.duration_since(*at) < Duration::from_secs(30) {
                return canon.clone();
            }
        }
    }
    let resolved = std::fs::canonicalize(cleaned)
        .map(|c| launch::norm_path_cmp(&c.to_string_lossy()))
        .unwrap_or_else(|_| key.clone());
    if let Ok(mut g) = cell.lock() {
        if g.len() > 1024 {
            g.clear();
        }
        g.insert(key, (now, resolved.clone()));
    }
    resolved
}

/// 比较两个模型文件路径是否指向同一模型（先走零 IO 字符串快速路径，不命中再查带 30 秒 TTL 的 canonicalize 缓存）。
pub fn paths_same_model(a: &str, b: &str) -> bool {
    let ca = a.trim().trim_matches('"').trim_matches('\'');
    let cb = b.trim().trim_matches('"').trim_matches('\'');
    if ca.is_empty() || cb.is_empty() {
        return false;
    }
    let na = launch::norm_path_cmp(ca);
    let nb = launch::norm_path_cmp(cb);
    if same_model_norm(&na, &nb) {
        return true;
    }
    let ra = canonicalize_norm_cached(ca);
    let rb = canonicalize_norm_cached(cb);
    same_model_norm(&ra, &rb)
}

/// 判断启动脚本与模型库条目是否指向同一模型（覆盖 llama.cpp 直连路径、Strata JSON 共享配置与多分片匹配）。
pub fn script_matches_model(
    s: &ModelScript,
    m: &crate::model_store::LlamaModel,
    model_matched_cfg: Option<&Path>,
) -> bool {
    if !matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata) {
        return false;
    }
    if let Some(ref sp) = s.primary_model_path {
        if paths_same_model(sp, &m.path) {
            return true;
        }
    }
    if let Some(ref sc) = s.strata_config {
        if let Some(mc) = model_matched_cfg {
            if paths_match_config(sc, &mc.to_string_lossy()) {
                return true;
            }
        }
        if resolve_engine(m) == "strata" && launch::strata_config_matches_model_path(Path::new(sc), &m.path) {
            return true;
        }
    }
    if s.primary_model_path.is_none() {
        if let Some(mname) = Path::new(&m.path).file_name().and_then(|n| n.to_str()) {
            if s.model_files.iter().any(|f| {
                if f.eq_ignore_ascii_case(mname) {
                    return true;
                }
                match (
                    crate::ui::parse_gguf_shard_parts(f),
                    crate::ui::parse_gguf_shard_parts(mname),
                ) {
                    (Some((sa, _, ta, _, _)), Some((sb, _, tb, _, _))) => {
                        ta == tb && sa.eq_ignore_ascii_case(&sb)
                    }
                    _ => false,
                }
            }) {
                return true;
            }
        }
    }
    false
}

/// 查找已导入列表中是否已有指向同一 `strata-*.json` 运行配置的脚本，防止重复导入产生 `02-`/`03-` 副本。
pub fn find_existing_script_for_strata_json<'a>(
    scripts: &'a [ModelScript],
    cfg_path: &Path,
) -> Option<&'a ModelScript> {
    let target = cfg_path
        .canonicalize()
        .unwrap_or_else(|_| cfg_path.to_path_buf())
        .to_string_lossy()
        .to_string();
    scripts.iter().find(|s| {
        s.kind == ScriptKind::Strata
            && s.strata_config.as_deref().is_some_and(|sc| {
                let sc_canon = Path::new(sc)
                    .canonicalize()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| sc.to_string());
                paths_match_config(&sc_canon, &target)
            })
    })
}

