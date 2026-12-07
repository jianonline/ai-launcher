//! 多语言 i18n：支持简体中文、繁體中文、English、日本語、한국어。
//!
//! 用法：
//! - 静态文案：`i18n::t("详情")`
//! - 带占位符：`tf!("已导入 {}（{}）", src, dst)` —— `{}` 按顺序填。
//!
//! 语言在启动时按宿主机自动判定（Windows 读 `GetUserDefaultUILanguage`，
//! macOS 读环境变量或 `AppleLanguages`，Linux 读 `LC_ALL`/`LC_MESSAGES`/`LANG`），
//! 也能在设置页手动切换（存 config.json 的 `lang`）。

mod en;
mod ja;
mod ko;
mod zh_tw;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh,
    ZhTw,
    En,
    Ja,
    Ko,
}

impl Lang {
    pub const ALL: &'static [Lang] = &[Lang::Zh, Lang::ZhTw, Lang::En, Lang::Ja, Lang::Ko];

    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::ZhTw => "zh-tw",
            Lang::En => "en",
            Lang::Ja => "ja",
            Lang::Ko => "ko",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Lang::Zh => "简体中文",
            Lang::ZhTw => "繁體中文",
            Lang::En => "English",
            Lang::Ja => "日本語",
            Lang::Ko => "한국어",
        }
    }

    pub fn switched_msg(self) -> &'static str {
        match self {
            Lang::Zh => "已切换到简体中文",
            Lang::ZhTw => "已切換至繁體中文",
            Lang::En => "Switched to English",
            Lang::Ja => "日本語に切り替えました",
            Lang::Ko => "한국어로 전환했습니다",
        }
    }

    pub fn from_code(s: &str) -> Option<Lang> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "zh-sg" | "chinese" => Some(Lang::Zh),
            "zh-tw" | "zh_tw" | "zh-hk" | "zh_hk" | "zh-mo" | "zh_mo" | "zh-hant" => {
                Some(Lang::ZhTw)
            }
            "en" | "en-us" | "en_us" | "en-gb" | "en_gb" | "english" => Some(Lang::En),
            "ja" | "ja-jp" | "ja_jp" | "jp" | "japanese" => Some(Lang::Ja),
            "ko" | "ko-kr" | "ko_kr" | "kr" | "korean" => Some(Lang::Ko),
            _ => None,
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Lang::Zh => 0,
            Lang::En => 1,
            Lang::ZhTw => 2,
            Lang::Ja => 3,
            Lang::Ko => 4,
        }
    }

    fn from_u8(v: u8) -> Lang {
        match v {
            1 => Lang::En,
            2 => Lang::ZhTw,
            3 => Lang::Ja,
            4 => Lang::Ko,
            _ => Lang::Zh,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set(l: Lang) {
    LANG.store(l.to_u8(), Ordering::Relaxed);
}

pub fn lang() -> Lang {
    Lang::from_u8(LANG.load(Ordering::Relaxed))
}

/// 从 POSIX / macOS locale 字符串识别语言（如 `zh_TW.UTF-8`、`zh-Hant-TW`、`ja-JP`、`ko_KR.UTF-8`）。
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn detect_from_locale_str(raw: &str) -> Option<Lang> {
    let s = raw
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c == ',')
        .to_ascii_lowercase();
    if s.is_empty() || s == "c" || s == "posix" || s.starts_with("c.") {
        return None;
    }
    if s.starts_with("zh") {
        if s.contains("hant")
            || s.contains("_tw")
            || s.contains("-tw")
            || s.contains("_hk")
            || s.contains("-hk")
            || s.contains("_mo")
            || s.contains("-mo")
        {
            return Some(Lang::ZhTw);
        }
        return Some(Lang::Zh);
    }
    if s.starts_with("ja") {
        return Some(Lang::Ja);
    }
    if s.starts_with("ko") {
        return Some(Lang::Ko);
    }
    Some(Lang::En)
}

/// 按宿主机语言判定默认值。
pub fn detect() -> Lang {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let lcid = unsafe { GetUserDefaultUILanguage() };
        let primary = lcid & 0x3ff;
        match primary {
            0x04 => {
                // 0x0404 (zh-TW), 0x0c04 (zh-HK), 0x1404 (zh-MO) -> 繁體中文
                if matches!(lcid, 0x0404 | 0x0c04 | 0x1404) {
                    Lang::ZhTw
                } else {
                    Lang::Zh
                }
            }
            0x11 => Lang::Ja,
            0x12 => Lang::Ko,
            _ => Lang::En,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var) {
                if let Some(l) = detect_from_locale_str(&val) {
                    return l;
                }
            }
        }
        // macOS 从 Finder / Dock 启动 GUI 应用时 LANG 常为空，回退读 AppleLanguages 首选语言
        #[cfg(target_os = "macos")]
        {
            if let Ok(o) = crate::proc::hidden("defaults")
                .args(["read", "-g", "AppleLanguages"])
                .output()
            {
                if o.status.success() {
                    let s = String::from_utf8_lossy(&o.stdout);
                    for line in s.lines() {
                        let t = line.trim();
                        if t == "(" || t == ")" || t.is_empty() {
                            continue;
                        }
                        if let Some(l) = detect_from_locale_str(t) {
                            return l;
                        }
                    }
                }
            }
        }
        Lang::En
    }
}

fn en_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| en::EN.iter().copied().collect())
}

fn zh_tw_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| zh_tw::ZH_TW.iter().copied().collect())
}

fn ja_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| ja::JA.iter().copied().collect())
}

fn ko_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| ko::KO.iter().copied().collect())
}

/// 翻译一条静态文案。简体中文原样返回，其他语言 O(1) 哈希查找（缺项回落英文再回落中文）。
pub fn t(zh: &'static str) -> &'static str {
    match lang() {
        Lang::Zh => zh,
        Lang::ZhTw => zh_tw_map().get(zh).copied().unwrap_or(zh),
        Lang::En => en_map().get(zh).copied().unwrap_or(zh),
        Lang::Ja => ja_map()
            .get(zh)
            .copied()
            .or_else(|| en_map().get(zh).copied())
            .unwrap_or(zh),
        Lang::Ko => ko_map()
            .get(zh)
            .copied()
            .or_else(|| en_map().get(zh).copied())
            .unwrap_or(zh),
    }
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
    use std::collections::HashSet;

    fn check_table(name: &str, table: &[(&str, &str)]) {
        let mut seen = HashSet::new();
        for &(k, v) in table {
            assert!(seen.insert(k), "{name} 表存在重复键: {k}");
            assert!(!v.is_empty(), "{name} 表译文为空: {k}");
            assert_eq!(
                k.matches("{}").count(),
                v.matches("{}").count(),
                "{name} 表占位符数量不匹配: key={k} val={v}"
            );
        }
    }

    #[test]
    fn all_translation_tables_are_consistent() {
        check_table("EN", en::EN);
        check_table("ZH_TW", zh_tw::ZH_TW);
        check_table("JA", ja::JA);
        check_table("KO", ko::KO);

        let en_keys: HashSet<&str> = en::EN.iter().map(|&(k, _)| k).collect();
        for (name, table) in [
            ("ZH_TW", zh_tw::ZH_TW),
            ("JA", ja::JA),
            ("KO", ko::KO),
        ] {
            let keys: HashSet<&str> = table.iter().map(|&(k, _)| k).collect();
            let missing: Vec<&&str> = en_keys.difference(&keys).collect();
            assert!(
                missing.is_empty(),
                "{name} 表缺少 {} 个键，例如: {:?}",
                missing.len(),
                missing.iter().take(5).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn lang_codes_and_locale_detection() {
        assert_eq!(Lang::from_code("zh"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("zh-TW"), Some(Lang::ZhTw));
        assert_eq!(Lang::from_code("en"), Some(Lang::En));
        assert_eq!(Lang::from_code("ja"), Some(Lang::Ja));
        assert_eq!(Lang::from_code("ko"), Some(Lang::Ko));
        assert_eq!(detect_from_locale_str("zh_CN.UTF-8"), Some(Lang::Zh));
        assert_eq!(detect_from_locale_str("zh-Hant-TW"), Some(Lang::ZhTw));
        assert_eq!(detect_from_locale_str("zh_HK.UTF-8"), Some(Lang::ZhTw));
        assert_eq!(detect_from_locale_str("ja_JP.UTF-8"), Some(Lang::Ja));
        assert_eq!(detect_from_locale_str("ko-KR"), Some(Lang::Ko));
        assert_eq!(detect_from_locale_str("en_US.UTF-8"), Some(Lang::En));
        assert_eq!(detect_from_locale_str("C.UTF-8"), None);
    }
}
