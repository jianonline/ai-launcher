//! 持久化对话历史仓库：按模型分组记录、搜索与 Markdown 导出（存 `chat_history.json`）。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static CHAT_LOAD_IO_FAILED: AtomicBool = AtomicBool::new(false);
static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn de_version() -> u32 {
    1
}

fn string_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_str()
        .unwrap_or("")
        .to_string())
}

fn u64_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_u64()
        .unwrap_or(0))
}

fn u32_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_u64()
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        .unwrap_or(0))
}

fn opt_f64_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Number(n) => n.as_f64().filter(|v| v.is_finite() && *v >= 0.0),
        _ => None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    #[default]
    User,
    Assistant,
}

fn chat_role_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ChatRole, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) if s.trim().eq_ignore_ascii_case("assistant") => {
            ChatRole::Assistant
        }
        _ => ChatRole::User,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatMessage {
    #[serde(deserialize_with = "chat_role_default")]
    pub role: ChatRole,
    #[serde(deserialize_with = "string_default")]
    pub content: String,
    #[serde(deserialize_with = "string_default")]
    pub reasoning: String,
    #[serde(deserialize_with = "string_default")]
    pub image_path: String,
    #[serde(deserialize_with = "u64_default")]
    pub created_at: u64,
    #[serde(deserialize_with = "u64_default")]
    pub elapsed_ms: u64,
    #[serde(deserialize_with = "u32_default")]
    pub completion_tokens: u32,
    #[serde(deserialize_with = "opt_f64_default")]
    pub tps: Option<f64>,
}

fn version_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
        .unwrap_or(1))
}

fn messages_default<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<ChatMessage>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let Some(arr) = v.as_array() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Ok(msg) = serde_json::from_value::<ChatMessage>(item.clone()) {
            out.push(msg);
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatSession {
    #[serde(deserialize_with = "string_default")]
    pub id: String,
    #[serde(deserialize_with = "string_default")]
    pub model_key: String,
    #[serde(deserialize_with = "string_default")]
    pub model_name: String,
    #[serde(deserialize_with = "string_default")]
    pub engine: String,
    #[serde(deserialize_with = "string_default")]
    pub title: String,
    #[serde(deserialize_with = "string_default")]
    pub system_prompt: String,
    #[serde(deserialize_with = "string_default")]
    pub thinking_effort: String,
    #[serde(deserialize_with = "u64_default")]
    pub created_at: u64,
    #[serde(deserialize_with = "u64_default")]
    pub updated_at: u64,
    #[serde(default, deserialize_with = "messages_default")]
    pub messages: Vec<ChatMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatModelGroup {
    pub model_key: String,
    pub model_name: String,
    pub engine: String,
    pub session_count: usize,
    pub latest_updated_at: u64,
}

fn sessions_default<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<ChatSession>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let Some(arr) = v.as_array() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if !item.is_object() {
            continue;
        }
        if let Ok(sess) = serde_json::from_value::<ChatSession>(item.clone()) {
            out.push(sess);
        }
    }
    Ok(out)
}

fn parse_session_id_key(id: &str) -> Option<(u128, u64)> {
    let rest = id.strip_prefix("chat_")?;
    let (ms, seq) = rest.split_once('_')?;
    Some((ms.parse::<u128>().ok()?, seq.parse::<u64>().ok()?))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatStore {
    #[serde(default = "de_version", deserialize_with = "version_default")]
    pub version: u32,
    #[serde(default, deserialize_with = "sessions_default")]
    pub sessions: Vec<ChatSession>,
}

impl Default for ChatStore {
    fn default() -> Self {
        Self {
            version: 1,
            sessions: Vec::new(),
        }
    }
}

/// 从首条用户提问提炼精简标题（去换行、合并空白，超长按字符截断）。
pub fn auto_title_from_prompt(prompt: &str) -> String {
    let normalized: String = prompt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return crate::i18n::t("新对话").to_string();
    }
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(24).collect();
    if chars.next().is_some() {
        format!("{}…", head)
    } else {
        head
    }
}

fn escape_closing_details_tag(s: &str) -> String {
    let low = s.to_ascii_lowercase();
    let needle = "</details";
    if !low.contains(needle) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 16);
    let mut pos = 0usize;
    while let Some(rel) = low[pos..].find(needle) {
        let idx = pos + rel;
        out.push_str(&s[pos..idx]);
        let after_name = idx + needle.len();
        let rest_bytes = &s.as_bytes()[after_name..];
        let ws_len = rest_bytes
            .iter()
            .take_while(|b| b.is_ascii_whitespace())
            .count();
        if rest_bytes.get(ws_len) == Some(&b'>') {
            out.push_str("&lt;");
            out.push_str(&s[idx + 1..after_name + ws_len]);
            out.push_str("&gt;");
            pos = after_name + ws_len + 1;
        } else {
            out.push_str("&lt;");
            out.push_str(&s[idx + 1..after_name]);
            pos = after_name;
        }
    }
    out.push_str(&s[pos..]);
    out
}

/// 导出单条对话为完整可读 Markdown。
pub fn format_session_markdown(session: &ChatSession) -> String {
    let mut out = String::new();
    let title_norm: String = session.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = if title_norm.is_empty() {
        "新对话"
    } else {
        title_norm.as_str()
    };
    let model_norm: String = session.model_name.split_whitespace().collect::<Vec<_>>().join(" ");
    out.push_str(&format!("# {}\n\n", title));
    out.push_str(&format!(
        "- 模型：{}\n- 引擎：{}\n",
        model_norm,
        if session.engine.is_empty() { "llama" } else { session.engine.as_str() }
    ));
    let sp = session.system_prompt.trim();
    if !sp.is_empty() {
        if sp.contains('\n') {
            out.push_str("\n### System Prompt\n\n");
            for line in sp.lines() {
                out.push_str("> ");
                out.push_str(line);
                out.push('\n');
            }
        } else {
            out.push_str(&format!("- System Prompt：{}\n", sp));
        }
    }
    out.push('\n');
    for msg in &session.messages {
        match msg.role {
            ChatRole::User => {
                out.push_str("## User\n\n");
                if !msg.image_path.trim().is_empty() {
                    out.push_str(&format!("*[图片：{}]*\n\n", msg.image_path.trim()));
                }
                out.push_str(msg.content.trim());
                out.push_str("\n\n");
            }
            ChatRole::Assistant => {
                out.push_str(&format!("## {}\n\n", if session.model_name.is_empty() { "Assistant" } else { session.model_name.as_str() }));
                if !msg.reasoning.trim().is_empty() {
                    let safe_reasoning = escape_closing_details_tag(msg.reasoning.trim());
                    out.push_str("<details>\n<summary>思考过程</summary>\n\n");
                    out.push_str(&safe_reasoning);
                    out.push_str("\n\n</details>\n\n");
                }
                out.push_str(msg.content.trim());
                out.push_str("\n\n");
            }
        }
    }
    out
}

impl ChatStore {
    pub fn store_path() -> PathBuf {
        let dir = crate::script::scripts_dir();
        dir.parent()
            .map(|p| p.join("chat_history.json"))
            .unwrap_or_else(|| PathBuf::from("chat_history.json"))
    }

    pub fn load() -> Self {
        Self::load_from_with_flag(&Self::store_path(), Some(&CHAT_LOAD_IO_FAILED))
    }

    #[cfg(test)]
    pub fn load_from(path: &Path) -> Self {
        Self::load_from_with_flag(path, None)
    }

    fn load_from_with_flag(path: &Path, io_flag: Option<&AtomicBool>) -> Self {
        match crate::config::read_to_string_retry(path) {
            Ok(content) => {
                if let Some(f) = io_flag {
                    f.store(false, Ordering::SeqCst);
                }
                let clean = content.trim_start_matches('\u{FEFF}');
                let has_sessions = serde_json::from_str::<serde_json::Value>(clean)
                    .map(|v| v.get("sessions").and_then(|x| x.as_array()).is_some())
                    .unwrap_or(false);
                if has_sessions {
                    if let Ok(store) = serde_json::from_str::<ChatStore>(clean) {
                        return store;
                    }
                }
                if !clean.trim().is_empty() {
                    crate::config::backup_corrupt_file(path);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(f) = io_flag {
                    f.store(false, Ordering::SeqCst);
                }
            }
            Err(_) => {
                if let Some(f) = io_flag {
                    f.store(true, Ordering::SeqCst);
                }
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        if CHAT_LOAD_IO_FAILED.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "chat_history.json 启动读取失败（可能被占用），已阻止空库覆盖以保护对话历史，请重启应用重试",
            ));
        }
        self.save_to(&Self::store_path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        crate::config::atomic_write_private(path, text.as_bytes())
    }

    pub fn create_session(
        &mut self,
        model_key: &str,
        model_name: &str,
        engine: &str,
        system_prompt: &str,
    ) -> String {
        let ts = now_secs();
        let seq = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("chat_{}_{}", now_millis(), seq);
        self.sessions.push(ChatSession {
            id: id.clone(),
            model_key: model_key.to_string(),
            model_name: model_name.to_string(),
            engine: engine.to_string(),
            title: crate::i18n::t("新对话").to_string(),
            system_prompt: system_prompt.to_string(),
            thinking_effort: String::new(),
            created_at: ts,
            updated_at: ts,
            messages: Vec::new(),
        });
        id
    }

    pub fn get(&self, id: &str) -> Option<&ChatSession> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut ChatSession> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    pub fn append_message(&mut self, session_id: &str, msg: ChatMessage) -> bool {
        let Some(sess) = self.get_mut(session_id) else {
            return false;
        };
        let ts = now_secs();
        if msg.role == ChatRole::User
            && !sess.messages.iter().any(|m| m.role == ChatRole::User)
            && (sess.title.trim().is_empty()
                || sess.title == "新对话"
                || sess.title == "New Chat"
                || sess.title == crate::i18n::t("新对话"))
        {
            sess.title = auto_title_from_prompt(&msg.content);
        }
        sess.messages.push(msg);
        sess.updated_at = ts;
        true
    }

    pub fn rename_session(&mut self, id: &str, new_title: &str) -> bool {
        let normalized: String = new_title.split_whitespace().collect::<Vec<_>>().join(" ");
        if normalized.is_empty() {
            return false;
        }
        let Some(sess) = self.get_mut(id) else {
            return false;
        };
        sess.title = normalized;
        sess.updated_at = now_secs();
        true
    }

    pub fn delete_session(&mut self, id: &str) -> bool {
        let prev = self.sessions.len();
        self.sessions.retain(|s| s.id != id);
        self.sessions.len() != prev
    }

    pub fn clear_messages(&mut self, id: &str) -> bool {
        let Some(sess) = self.get_mut(id) else {
            return false;
        };
        sess.messages.clear();
        sess.title = crate::i18n::t("新对话").to_string();
        sess.updated_at = now_secs();
        true
    }

    pub fn sessions_for_model(&self, model_key: Option<&str>) -> Vec<&ChatSession> {
        let mut out: Vec<&ChatSession> = self
            .sessions
            .iter()
            .filter(|s| model_key.is_none_or(|k| s.model_key == k))
            .collect();
        out.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.created_at.cmp(&a.created_at))
                .then_with(|| match (parse_session_id_key(&a.id), parse_session_id_key(&b.id)) {
                    (Some(ka), Some(kb)) => kb.cmp(&ka),
                    _ => b.id.cmp(&a.id),
                })
        });
        out
    }

    pub fn latest_session_id_for_model(&self, model_key: &str) -> Option<String> {
        self.sessions_for_model(Some(model_key))
            .into_iter()
            .next()
            .map(|s| s.id.clone())
    }

    pub fn model_groups(&self) -> Vec<ChatModelGroup> {
        let mut map: HashMap<&str, ChatModelGroup> = HashMap::new();
        for s in &self.sessions {
            let entry = map.entry(s.model_key.as_str()).or_insert_with(|| ChatModelGroup {
                model_key: s.model_key.clone(),
                model_name: s.model_name.clone(),
                engine: s.engine.clone(),
                session_count: 0,
                latest_updated_at: s.updated_at,
            });
            entry.session_count += 1;
            if s.updated_at >= entry.latest_updated_at {
                entry.latest_updated_at = s.updated_at;
                if !s.model_name.is_empty() {
                    entry.model_name = s.model_name.clone();
                }
                if !s.engine.is_empty() {
                    entry.engine = s.engine.clone();
                }
            }
        }
        let mut out: Vec<ChatModelGroup> = map.into_values().collect();
        out.sort_by(|a, b| {
            b.latest_updated_at
                .cmp(&a.latest_updated_at)
                .then_with(|| a.model_name.cmp(&b.model_name))
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chat_store_crud_grouping_markdown_and_persistence() {
        let mut store = ChatStore::default();
        let s1 = store.create_session("m:Qwen3-8B", "Qwen3-8B", "llama", "Be concise.");
        let s2 = store.create_session("m:Qwen4-35B", "Qwen4-35B", "strata", "");

        assert!(store.append_message(
            &s1,
            ChatMessage {
                role: ChatRole::User,
                content: "你好，请帮我检查一下\n  Rust 异步代码 ".into(),
                created_at: 10,
                ..Default::default()
            }
        ));
        assert!(store.append_message(
            &s1,
            ChatMessage {
                role: ChatRole::Assistant,
                content: "没问题，贴出来看看。".into(),
                reasoning: "先看用户上下文".into(),
                elapsed_ms: 420,
                completion_tokens: 18,
                tps: Some(42.8),
                created_at: 11,
                ..Default::default()
            }
        ));
        assert!(store.append_message(
            &s2,
            ChatMessage {
                role: ChatRole::User,
                content: "写一个快速排序示例，并且加上详细中文注释说明边界条件与时间复杂度分析".into(),
                created_at: 20,
                ..Default::default()
            }
        ));

        let g = store.model_groups();
        assert_eq!(g.len(), 2);
        let q1 = store.get(&s1).unwrap();
        assert_eq!(q1.title, "你好，请帮我检查一下 Rust 异步代码");
        let q2 = store.get(&s2).unwrap();
        assert!(q2.title.ends_with('…'));
        assert!(q2.title.chars().count() <= 25);

        assert_eq!(store.sessions_for_model(Some("m:Qwen3-8B")).len(), 1);
        assert_eq!(store.latest_session_id_for_model("m:Qwen4-35B"), Some(s2.clone()));

        let md = format_session_markdown(q1);
        assert!(md.contains("# 你好，请帮我检查一下 Rust 异步代码"));
        assert!(md.contains("思考过程"));
        assert!(md.contains("没问题，贴出来看看。"));

        assert!(store.rename_session(&s1, "自定义标题"));
        assert_eq!(store.get(&s1).unwrap().title, "自定义标题");

        // 持久化与损坏文件保护测试
        let dir = std::env::temp_dir().join(format!(
            "ailauncher_chat_store_{}_{}",
            std::process::id(),
            now_millis()
        ));
        let path = dir.join("chat_history.json");
        store.save_to(&path).unwrap();
        let loaded = ChatStore::load_from(&path);
        assert_eq!(loaded.sessions.len(), 2);
        assert_eq!(loaded.get(&s1).unwrap().messages.len(), 2);

        // 清理与删除
        assert!(store.clear_messages(&s1));
        assert!(store.get(&s1).unwrap().messages.is_empty());
        assert!(store.delete_session(&s2));
        assert_eq!(store.sessions.len(), 1);

        // 写入损坏 JSON 应备份并返回空 store
        std::fs::write(&path, b"{not valid json").unwrap();
        let recovered = ChatStore::load_from(&path);
        assert!(recovered.sessions.is_empty());
        let has_bak = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains(".corrupt."));
        assert!(has_bak);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_format_session_markdown_multiline_system_and_details_escape() {
        let sess = ChatSession {
            id: "s1".to_string(),
            title: "Markdown Test".to_string(),
            model_key: "m:qwen".to_string(),
            model_name: "Qwen4".to_string(),
            engine: "strata".to_string(),
            system_prompt: "Line 1\nLine 2".to_string(),
            thinking_effort: String::new(),
            created_at: 0,
            updated_at: 0,
            messages: vec![ChatMessage {
                role: ChatRole::Assistant,
                content: "Answer".to_string(),
                reasoning: "Think </details> safely".to_string(),
                image_path: String::new(),
                created_at: 0,
                elapsed_ms: 0,
                completion_tokens: 0,
                tps: None,
            }],
        };
        let md = format_session_markdown(&sess);
        assert!(md.contains("### System Prompt\n\n> Line 1\n> Line 2\n"));
        assert!(md.contains("Think &lt;/details&gt; safely"));
    }

    #[test]
    fn test_chat_store_resilient_null_messages_and_mixed_case_details_escape() {
        let dir = std::env::temp_dir().join(format!("ai-launcher-chat-null-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("chat_history.json");
        std::fs::write(
            &path,
            r#"{"version":null,"sessions":[{"id":"s1","title":"T","messages":null}]}"#,
        )
        .unwrap();
        let loaded = ChatStore::load_from(&path);
        assert_eq!(loaded.version, 1);
        assert_eq!(loaded.sessions.len(), 1);
        assert!(loaded.sessions[0].messages.is_empty());
        let _ = std::fs::remove_dir_all(&dir);

        let sess = ChatSession {
            id: "s2".to_string(),
            title: "Mixed".to_string(),
            model_name: "Qwen".to_string(),
            messages: vec![ChatMessage {
                role: ChatRole::Assistant,
                content: "Ok".to_string(),
                reasoning: "A </Details > B </DeTaIlS>".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let md = format_session_markdown(&sess);
        assert!(md.contains("A &lt;/Details &gt; B &lt;/DeTaIlS&gt;"));
    }

    #[test]
    fn test_chat_store_resilient_sessions_numeric_id_order_and_title_normalization() {
        let dir = std::env::temp_dir().join(format!("ai-launcher-chat-resilient-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("chat_history.json");
        std::fs::write(
            &path,
            r#"{"version":1,"sessions":[null,"bad",{"id":"chat_1000_9","model_key":"m:q","title":"New Chat","created_at":5,"updated_at":5},{"id":"chat_1000_10","model_key":"m:q","title":"T10","created_at":5,"updated_at":5}]}"#,
        )
        .unwrap();
        let mut loaded = ChatStore::load_from(&path);
        assert_eq!(loaded.sessions.len(), 2);
        assert_eq!(
            loaded.latest_session_id_for_model("m:q").as_deref(),
            Some("chat_1000_10")
        );
        assert!(loaded.append_message(
            "chat_1000_9",
            ChatMessage {
                role: ChatRole::User,
                content: "First question".into(),
                ..Default::default()
            }
        ));
        assert_eq!(loaded.get("chat_1000_9").unwrap().title, "First question");
        assert!(loaded.rename_session("chat_1000_10", " Line1 \r\n Line2 "));
        assert_eq!(loaded.get("chat_1000_10").unwrap().title, "Line1 Line2");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
