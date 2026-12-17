//! 多语言 i18n：默认内置简体中文；其他语言（含 English）通过外部 `lang/<代码>.json` 按需加载。
//!
//! 用法：
//! - 静态文案：`i18n::t("详情")`
//! - 带占位符：`tf!("已导入 {}（{}）", src, dst)` —— `{}` 按顺序填。
//!
//! 热路径 `t()` 使用无锁原子指针：默认简体中文为空指针，零哈希开销直接原样返回；
//! 仅当存在外部语言文件并切到该语言时，才查表返回对应译文（缺项自动回落简体中文）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{OnceLock, RwLock};

/// 可选界面语言描述（内置简体中文 + `lang/` 目录下扫描到的外部语言包）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LangOption {
    pub code: String,
    pub label: String,
    pub switched_msg: String,
}

type LeakMap = HashMap<String, &'static str>;

struct Registry {
    active_code: String,
    options: Vec<LangOption>,
    /// 已驻留的语言包：(原始键值映射，泄露为 `'static` 后供热路径无锁读取的指针)
    packs: HashMap<String, (HashMap<String, String>, usize)>,
}

static ACTIVE_MAP: AtomicPtr<LeakMap> = AtomicPtr::new(std::ptr::null_mut());

fn registry() -> &'static RwLock<Registry> {
    static REG: OnceLock<RwLock<Registry>> = OnceLock::new();
    REG.get_or_init(|| {
        RwLock::new(Registry {
            active_code: "zh".to_string(),
            options: vec![builtin_zh_option()],
            packs: HashMap::new(),
        })
    })
}

fn builtin_zh_option() -> LangOption {
    LangOption {
        code: "zh".to_string(),
        label: "简体中文".to_string(),
        switched_msg: "已切换到简体中文".to_string(),
    }
}

/// 外部语言包目录：与 `config.json` 同级的 `lang/` 文件夹。
pub fn lang_dir() -> PathBuf {
    let cfg = crate::config::Config::config_path();
    cfg.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("lang"))
        .unwrap_or_else(|| PathBuf::from("lang"))
}

fn is_builtin_zh_code(code: &str) -> bool {
    let norm = code.trim().to_ascii_lowercase().replace('_', "-");
    matches!(norm.as_str(), "" | "zh" | "zh-cn" | "zh-hans" | "chinese")
}

/// 解析单个语言 JSON 文件（要求 `{ ... }` 顶层对象；跳过 `_` 保留元字段与 `{}` 占位符数不匹配的条目）。
pub fn parse_lang_pack_json(code: &str, raw: &str) -> Option<(LangOption, HashMap<String, String>)> {
    let code_clean = code.trim().to_ascii_lowercase().replace('_', "-");
    if is_builtin_zh_code(&code_clean) {
        return None;
    }
    let clean = raw.trim_start_matches('\u{FEFF}');
    let val: serde_json::Value = serde_json::from_str(clean).ok()?;
    let obj = val.as_object()?;
    let label = obj
        .get("_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&code_clean)
        .to_string();
    let switched_msg = obj
        .get("_switched")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("已切换到 {}", label));

    let mut map = HashMap::new();
    for (k, v) in obj {
        if k.starts_with('_') {
            continue;
        }
        let Some(text) = v.as_str() else {
            continue;
        };
        if text.is_empty() || k.matches("{}").count() != text.matches("{}").count() {
            continue;
        }
        map.insert(k.clone(), text.to_string());
    }
    Some((
        LangOption {
            code: code_clean,
            label,
            switched_msg,
        },
        map,
    ))
}

/// 扫描指定目录下的 `*.json` 语言包，返回 `(语言信息, 译文映射)` 列表（纯函数，便于单测）。
pub fn load_packs_from_dir(dir: &Path) -> Vec<(LangOption, HashMap<String, String>)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let ext = p.extension().and_then(|s| s.to_str())?;
            if !ext.eq_ignore_ascii_case("json") {
                return None;
            }
            let stem = p.file_stem().and_then(|s| s.to_str())?.trim().to_ascii_lowercase();
            if stem.is_empty() {
                return None;
            }
            Some((stem, p))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = Vec::new();
    for (stem, path) in files {
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(pack) = parse_lang_pack_json(&stem, &raw) {
            out.push(pack);
        }
    }
    out
}

fn build_leak_map_ptr(raw_map: &HashMap<String, String>) -> usize {
    let mut leaked: LeakMap = HashMap::with_capacity(raw_map.len());
    for (k, v) in raw_map {
        let vs: &'static str = Box::leak(v.clone().into_boxed_str());
        leaked.insert(k.clone(), vs);
    }
    let boxed = Box::new(leaked);
    Box::into_raw(boxed) as usize
}

/// 重新扫描 `lang/` 目录并同步可用语言清单；若当前选中语言文件已删除，自动回落简体中文。
pub fn reload_packs() {
    reload_packs_from(&lang_dir());
}

fn reload_packs_from(dir: &Path) {
    let loaded = load_packs_from_dir(dir);
    // 先按规范化代码去重（保留最后一条），避免同代码多文件（如 en_US.json 与 en-us.json）重复泄露 LeakMap
    let mut deduped: Vec<(LangOption, HashMap<String, String>)> = Vec::with_capacity(loaded.len());
    for (opt, raw_map) in loaded {
        if let Some(existing) = deduped.iter_mut().find(|(o, _)| o.code == opt.code) {
            *existing = (opt, raw_map);
        } else {
            deduped.push((opt, raw_map));
        }
    }
    let mut reg = registry().write().unwrap_or_else(|e| e.into_inner());
    let mut options = Vec::with_capacity(deduped.len() + 1);
    options.push(builtin_zh_option());

    let mut next_packs: HashMap<String, (HashMap<String, String>, usize)> = HashMap::new();
    for (opt, raw_map) in deduped {
        let ptr_addr = match reg.packs.get(&opt.code) {
            Some((prev_raw, prev_ptr)) if prev_raw == &raw_map => *prev_ptr,
            _ => build_leak_map_ptr(&raw_map),
        };
        next_packs.insert(opt.code.clone(), (raw_map, ptr_addr));
        options.push(opt);
    }
    reg.options = options;
    reg.packs = next_packs;

    let active = reg.active_code.clone();
    if is_builtin_zh_code(&active) {
        reg.active_code = "zh".to_string();
        ACTIVE_MAP.store(std::ptr::null_mut(), Ordering::Release);
    } else if let Some((_, ptr_addr)) = reg.packs.get(&active) {
        ACTIVE_MAP.store(*ptr_addr as *mut LeakMap, Ordering::Release);
    } else {
        reg.active_code = "zh".to_string();
        ACTIVE_MAP.store(std::ptr::null_mut(), Ordering::Release);
    }
}

/// 列出当前可选语言（首项恒为内置「简体中文」，其余来自已扫描到的 `lang/*.json`）。
pub fn available() -> Vec<LangOption> {
    registry()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .options
        .clone()
}

/// 当前生效的语言代码（默认 `"zh"`）。
pub fn current_code() -> String {
    registry()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .active_code
        .clone()
}

fn find_matching_pack_code(
    options: &[LangOption],
    packs: &HashMap<String, (HashMap<String, String>, usize)>,
    norm: &str,
) -> Option<String> {
    if packs.contains_key(norm) {
        return Some(norm.to_string());
    }
    let base = norm.split('-').next().unwrap_or("");
    if base.is_empty() {
        return None;
    }
    if packs.contains_key(base) {
        return Some(base.to_string());
    }
    let prefix = format!("{}-", base);
    options
        .iter()
        .find(|o| o.code.starts_with(&prefix) && packs.contains_key(&o.code))
        .map(|o| o.code.clone())
}

/// 按语言代码切换界面语言；未找到对应语言包时自动回落 `"zh"` 并返回 `false`。
pub fn set_by_code(code: &str) -> bool {
    let mut reg = registry().write().unwrap_or_else(|e| e.into_inner());
    let norm = code.trim().to_ascii_lowercase().replace('_', "-");
    if is_builtin_zh_code(&norm) {
        reg.active_code = "zh".to_string();
        ACTIVE_MAP.store(std::ptr::null_mut(), Ordering::Release);
        return true;
    }
    let matched_key = find_matching_pack_code(&reg.options, &reg.packs, &norm);
    if let Some(key) = matched_key {
        let ptr_addr = reg.packs.get(&key).map(|(_, p)| *p).unwrap_or(0);
        reg.active_code = key;
        ACTIVE_MAP.store(ptr_addr as *mut LeakMap, Ordering::Release);
        true
    } else {
        reg.active_code = "zh".to_string();
        ACTIVE_MAP.store(std::ptr::null_mut(), Ordering::Release);
        false
    }
}

/// 返回指定语言代码的切换提示文案（未找到时回落 `"已切换到简体中文"`）。
pub fn switched_msg_for(code: &str) -> String {
    let norm = code.trim().to_ascii_lowercase().replace('_', "-");
    let reg = registry().read().unwrap_or_else(|e| e.into_inner());
    if let Some(opt) = reg.options.iter().find(|o| o.code == norm) {
        return opt.switched_msg.clone();
    }
    let base = norm.split('-').next().unwrap_or("");
    if !base.is_empty() {
        if let Some(opt) = reg.options.iter().find(|o| o.code == base) {
            return opt.switched_msg.clone();
        }
        let prefix = format!("{}-", base);
        if let Some(opt) = reg.options.iter().find(|o| o.code.starts_with(&prefix)) {
            return opt.switched_msg.clone();
        }
    }
    builtin_zh_option().switched_msg
}

/// 翻译一条静态文案。默认简体中文零开销原样返回；若已加载外部语言包则查表（缺项回落中文）。
pub fn t(zh: &'static str) -> &'static str {
    let ptr = ACTIVE_MAP.load(Ordering::Acquire);
    if ptr.is_null() {
        return zh;
    }
    // SAFETY: ptr points to an immutable &'static HashMap created via Box::into_raw and never freed.
    let map = unsafe { &*ptr };
    map.get(zh).copied().unwrap_or(zh)
}

/// 把模板里的 `{}` 按顺序替换成参数。
pub fn fill(tpl: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut rest = tpl;
    for a in args {
        match rest.find("{}") {
            Some(i) => {
                out.push_str(&rest[..i]);
                out.push_str(&a.to_string());
                rest = &rest[i + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// 带占位符的文案：`tf!("已导入 {}（{}）", src, dst)`
#[macro_export]
macro_rules! tf {
    ($tpl:literal $(, $arg:expr)* $(,)?) => {{
        $crate::i18n::fill($crate::i18n::t($tpl), &[$(&$arg as &dyn ::std::fmt::Display),*])
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_zh_and_external_packs_work() {
        // 默认未加载任何语言包时，或切换回 zh 时应保持简体中文
        assert!(set_by_code("zh"));
        assert_eq!(current_code(), "zh");
        assert_eq!(t("设置"), "设置");
        assert!(!set_by_code("fr"));
        assert_eq!(current_code(), "zh");

        // 使用纯解析与目录加载验证外部语言包：含占位符一致性校验、损坏 JSON 忽略
        let td = std::env::temp_dir().join(format!("ai_launcher_i18n_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(&td).unwrap();

        std::fs::write(
            td.join("ja.json"),
            r#"{
  "_name": "日本語",
  "_switched": "日本語に切り替えました",
  "设置": "設定",
  "已导入 {}（{}）": "{} をインポート（{}）",
  "损坏占位符 {}": "占位符数量不对"
}"#,
        )
        .unwrap();
        std::fs::write(td.join("broken.json"), "{not valid json").unwrap();
        std::fs::write(td.join("zh.json"), r#"{"设置":"ignored"}"#).unwrap();

        let packs = load_packs_from_dir(&td);
        assert_eq!(packs.len(), 1);
        let (opt, map) = &packs[0];
        assert_eq!(opt.code, "ja");
        assert_eq!(opt.label, "日本語");
        assert_eq!(opt.switched_msg, "日本語に切り替えました");
        assert_eq!(map.get("设置").map(String::as_str), Some("設定"));
        assert_eq!(
            map.get("已导入 {}（{}）").map(String::as_str),
            Some("{} をインポート（{}）")
        );
        assert!(!map.contains_key("损坏占位符 {}"));

        // 切到外部语言再切回 zh
        reload_packs_from(&td);
        assert!(set_by_code("ja"));
        assert_eq!(current_code(), "ja");
        assert_eq!(t("设置"), "設定");
        assert_eq!(t("未翻译保留中文"), "未翻译保留中文");
        assert!(set_by_code("zh"));
        assert_eq!(t("设置"), "设置");

        // 同规范化代码的两个文件（en_US.json 与 en-us.json）在 options 中应去重
        std::fs::write(
            td.join("en_US.json"),
            "{\"_name\":\"English (US) 1\",\"设置\":\"Settings 1\"}",
        )
        .unwrap();
        std::fs::write(
            td.join("en-us.json"),
            "{\"_name\":\"English (US) 2\",\"设置\":\"Settings 2\"}",
        )
        .unwrap();
        reload_packs_from(&td);
        let en_opts: Vec<_> = available().into_iter().filter(|o| o.code == "en-us").collect();
        assert_eq!(en_opts.len(), 1, "同规范化语言代码不应在选项列表中重复出现");
        // Round 9 回归：基础语言代码 "en" 应能匹配仅有的地区包 "en-us"
        assert!(set_by_code("en"));
        assert_eq!(current_code(), "en-us");
        assert!(switched_msg_for("en").contains("English (US)"));
        assert!(set_by_code("zh"));

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn repo_en_lang_pack_is_consistent_if_present() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("lang").join("en.json");
        if !p.is_file() {
            return;
        }
        let raw = std::fs::read_to_string(&p).unwrap();
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let obj = val.as_object().unwrap();
        assert_eq!(obj.get("_name").and_then(|v| v.as_str()), Some("English"));
        for (k, v) in obj {
            let text = v.as_str().expect("lang entry value must be string");
            assert!(!text.is_empty(), "empty translation for {k}");
            assert_eq!(
                k.matches("{}").count(),
                text.matches("{}").count(),
                "placeholder count mismatch for {k} -> {text}"
            );
        }
    }
}
