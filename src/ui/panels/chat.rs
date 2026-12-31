//! 内置「对话」页：默认自动连接当前运行中模型，流式 SSE 输出并持久化记录；
//! 左侧提供二级模型历史菜单（按模型筛选/切换历史会话、搜索、重命名、清空与导出 Markdown）。

use super::actions::resolve_chat_bearer;
use super::CentralActionState;
use crate::chat_store::{ChatMessage, ChatRole, ChatSession};
use crate::*;
use egui_phosphor::regular as icons;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub(crate) struct ActiveChatTarget {
    pub(crate) model_key: String,
    pub(crate) model_name: String,
    pub(crate) engine: String,
    pub(crate) strata_shape: String,
    pub(crate) port: String,
    pub(crate) running: bool,
    pub(crate) loading: bool,
    pub(crate) strata_target: Option<UsageStrata>,
    pub(crate) api_key: String,
    pub(crate) no_api_key: bool,
    pub(crate) is_vision: bool,
    pub(crate) default_reasoning: String,
    pub(crate) default_effort: String,
}

#[derive(Default)]
pub(crate) struct ChatStreamBuf {
    pub(crate) content: String,
    pub(crate) reasoning: String,
    pub(crate) result: Option<Result<script::QuickChatReply, String>>,
    pub(crate) last_repaint: Option<Instant>,
}

pub(crate) struct ActiveChatStream {
    pub(crate) session_id: String,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) buf: Arc<Mutex<ChatStreamBuf>>,
}

type ScriptReasoningCacheEntry = (
    Option<(u64, u128)>,
    Option<(PathBuf, Option<(u64, u128)>)>,
    (String, String, bool),
);

fn file_meta_sig(p: &std::path::Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(p).ok()?;
    let mod_ns = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((m.len(), mod_ns))
}

pub(crate) struct ChatPanelState {
    pub(crate) active_session_id: Option<String>,
    pub(crate) filter_model_key: Option<String>,
    pub(crate) draft_model_key: Option<String>,
    pub(crate) last_auto_model_key: Option<String>,
    pub(crate) user_browsed_model: bool,
    pub(crate) search: String,
    pub(crate) input: String,
    pub(crate) pending_image: Option<PathBuf>,
    pub(crate) show_params: bool,
    pub(crate) temperature: f32,
    pub(crate) max_tokens: u32,
    pub(crate) thinking_effort: String,
    pub(crate) system_prompt_draft: String,
    pub(crate) synced_session_id: Option<String>,
    pub(crate) synced_model_key: Option<String>,
    pub(crate) script_reasoning_cache: std::collections::HashMap<PathBuf, ScriptReasoningCacheEntry>,
    pub(crate) renaming_session: Option<(String, String)>,
    pub(crate) rename_focus_id: Option<String>,
    pub(crate) confirm_delete_session: Option<(String, Instant)>,
    pub(crate) confirm_clear_session: Option<(String, Instant)>,
    pub(crate) ime_composing: bool,
    pub(crate) streaming: Option<ActiveChatStream>,
}

impl Default for ChatPanelState {
    fn default() -> Self {
        Self {
            active_session_id: None,
            filter_model_key: None,
            draft_model_key: None,
            last_auto_model_key: None,
            user_browsed_model: false,
            search: String::new(),
            input: String::new(),
            pending_image: None,
            show_params: false,
            temperature: 0.7,
            max_tokens: 2048,
            thinking_effort: String::new(),
            system_prompt_draft: String::new(),
            synced_session_id: None,
            synced_model_key: None,
            script_reasoning_cache: std::collections::HashMap::new(),
            renaming_session: None,
            rename_focus_id: None,
            confirm_delete_session: None,
            confirm_clear_session: None,
            ime_composing: false,
            streaming: None,
        }
    }
}

fn format_relative_time(ts: u64) -> String {
    if ts == 0 {
        return String::new();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let diff = now.saturating_sub(ts);
    if diff < 60 {
        i18n::t("刚刚").to_string()
    } else if diff < 3600 {
        crate::tf!("{} 分钟前", diff / 60)
    } else if diff < 86400 {
        crate::tf!("{} 小时前", diff / 3600)
    } else {
        crate::tf!("{} 天前", diff / 86400)
    }
}

fn chat_key_for_script(s: &ModelScript) -> String {
    format!("s:{}", script::script_key(s))
}

fn chat_key_for_model(m: &LlamaModel) -> String {
    format!("m:{}", m.name)
}

impl App {
    fn script_reasoning_defaults(&mut self, s: &ModelScript) -> (String, String, bool) {
        let script_sig = file_meta_sig(&s.path);
        if let Some((cached_s_sig, cached_cfg, triple)) = self.chat_ui.script_reasoning_cache.get(&s.path)
        {
            if *cached_s_sig == script_sig {
                let cfg_ok = match cached_cfg {
                    None => true,
                    Some((cp, c_sig)) => file_meta_sig(cp) == *c_sig,
                };
                if cfg_ok {
                    return triple.clone();
                }
            }
        }
        let mut cfg_entry: Option<(PathBuf, Option<(u64, u128)>)> = None;
        let triple = if s.kind == ScriptKind::Strata {
            let content = s.read_content();
            if let Some(cp) = s
                .path
                .parent()
                .and_then(|d| script::strata_run_config_path(&content, d))
            {
                let c_sig = file_meta_sig(&cp);
                cfg_entry = Some((cp.clone(), c_sig));
                let has_vis = script::load_strata_config_companions(&cp)
                    .iter()
                    .any(|(lbl, p, ok)| lbl == "视觉" && !p.trim().is_empty() && *ok);
                if let Some(ex) = script::load_strata_extra_from_config(&cp) {
                    (ex.thinking, ex.effort, has_vis)
                } else {
                    (String::new(), String::new(), has_vis)
                }
            } else {
                let sp = script::StrataTuneParams::from_content(&content);
                (sp.thinking, sp.effort, false)
            }
        } else {
            let tp = TuneParams::from_content_in(&s.read_content(), s.path.parent());
            let has_vis = !tp.mmproj.trim().is_empty();
            (tp.think, tp.reasoning_effort, has_vis)
        };
        self.chat_ui
            .script_reasoning_cache
            .insert(s.path.clone(), (script_sig, cfg_entry, triple.clone()));
        triple
    }

    /// 收集当前所有正在运行或加载中的 LLM 对话目标，并按「最近启动 > 当前选中 > 运行中 > 加载中」排序。
    pub(crate) fn resolve_running_chat_targets(&mut self) -> Vec<ActiveChatTarget> {
        let mut raw: Vec<(u8, ActiveChatTarget)> = Vec::new();
        let last_k = self.last_launch.as_ref().map(|(k, _)| k.as_str());

        for m in &self.model_store.models {
            let (r, l, port) = self.model_state(m);
            let mkey = chat_key_for_model(m);
            let launching = self.launching.contains(&mkey);
            if !(r || l || launching) {
                continue;
            }
            let eng = script::resolve_engine(m);
            let strata_target = if eng == "strata" {
                Some(UsageStrata::ModelPreset {
                    cache_id: mkey.clone(),
                    preset: script::strata_model_preset(m),
                    no_api_key: m.params.no_api_key,
                    api_key: m.params.api_key.clone(),
                })
            } else {
                None
            };
            let is_last = last_k == Some(mkey.as_str());
            let is_sel = matches!(&self.selected, Some(SelectedItem::Model(n)) if n == &m.name);
            let prio = match (r, is_last, is_sel) {
                (true, true, _) => 0,
                (true, false, true) => 1,
                (true, false, false) => 2,
                (false, true, _) => 3,
                (false, false, true) => 4,
                (false, false, false) => 5,
            };
            raw.push((
                prio,
                ActiveChatTarget {
                    model_key: mkey,
                    model_name: m.name.clone(),
                    engine: if eng == "strata" { "strata" } else { "llama" }.to_string(),
                    strata_shape: if eng == "strata" {
                        script::identify_strata_model(m)
                            .map(|si| si.shape)
                            .unwrap_or_default()
                    } else {
                        String::new()
                    },
                    port,
                    running: r,
                    loading: l || launching,
                    strata_target,
                    api_key: m.params.api_key.clone(),
                    no_api_key: m.params.no_api_key,
                    is_vision: !m.mmproj.trim().is_empty(),
                    default_reasoning: m.params.reasoning.trim().to_ascii_lowercase(),
                    default_effort: m.params.reasoning_effort.trim().to_ascii_lowercase(),
                },
            ));
        }

        let active_scripts: Vec<(ModelScript, String, bool, bool)> = self
            .scripts
            .iter()
            .filter_map(|s| {
                if !matches!(s.kind, ScriptKind::Llama | ScriptKind::Strata) {
                    return None;
                }
                let skey = script::script_key(s);
                let launching = self.launching.contains(&skey);
                if !(s.running || s.loading || launching) {
                    return None;
                }
                Some((s.clone(), skey, s.running, s.loading || launching))
            })
            .collect();

        let last_k = self.last_launch.as_ref().map(|(k, _)| k.clone());
        let sel_path = match &self.selected {
            Some(SelectedItem::Script(p)) => Some(p.clone()),
            _ => None,
        };
        for (s, skey, is_running, is_loading) in active_scripts {
            let port = script::port_override_for(&skey).unwrap_or_else(|| s.port.clone());
            let is_last = last_k.as_deref() == Some(skey.as_str());
            let is_sel = sel_path.as_ref() == Some(&s.path);
            let prio = match (is_running, is_last, is_sel) {
                (true, true, _) => 0,
                (true, false, true) => 1,
                (true, false, false) => 2,
                (false, true, _) => 3,
                (false, false, true) => 4,
                (false, false, false) => 5,
            };
            let strata_target = if s.kind == ScriptKind::Strata {
                Some(UsageStrata::Script(Box::new(s.clone())))
            } else {
                None
            };
            let (def_r, def_e, has_vis) = self.script_reasoning_defaults(&s);
            raw.push((
                prio,
                ActiveChatTarget {
                    model_key: chat_key_for_script(&s),
                    model_name: s.name.clone(),
                    engine: if s.kind == ScriptKind::Strata { "strata" } else { "llama" }.to_string(),
                    strata_shape: if s.kind == ScriptKind::Strata {
                        s.strata_series
                            .as_ref()
                            .map(|si| si.shape.clone())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    },
                    port,
                    running: is_running,
                    loading: is_loading,
                    strata_target,
                    api_key: String::new(),
                    no_api_key: s.kind == ScriptKind::Llama
                        && script::script_has_no_api_key(&s.read_content()),
                    is_vision: has_vis,
                    default_reasoning: def_r.trim().to_ascii_lowercase(),
                    default_effort: def_e.trim().to_ascii_lowercase(),
                },
            ));
        }

        raw.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.model_name.cmp(&b.1.model_name)));
        raw.into_iter().map(|(_, t)| t).collect()
    }

    /// 每次进入「对话」页或切换运行中模型时自动把默认对话目标对准当前已启动的模型。
    pub(crate) fn sync_chat_default_target(&mut self) {
        let targets = self.resolve_running_chat_targets();
        let primary = targets.first().cloned();
        let primary_key = primary.as_ref().map(|t| t.model_key.clone());

        if let Some(ref cur_sess_id) = self.chat_ui.active_session_id {
            if self.chat_store.get(cur_sess_id).is_none() {
                self.chat_ui.active_session_id = None;
            }
        }

        let is_streaming = self.chat_ui.streaming.is_some();
        if !is_streaming && !self.chat_ui.user_browsed_model {
            if let Some(ref pk) = primary_key {
                let changed = self.chat_ui.last_auto_model_key.as_ref() != Some(pk);
                let nothing_selected =
                    self.chat_ui.active_session_id.is_none() && self.chat_ui.draft_model_key.is_none();
                if changed || nothing_selected {
                    self.chat_ui.last_auto_model_key = Some(pk.clone());
                    self.chat_ui.filter_model_key = Some(pk.clone());
                    self.chat_ui.draft_model_key = Some(pk.clone());
                    let active_matches_pk = self
                        .chat_ui
                        .active_session_id
                        .as_deref()
                        .and_then(|id| self.chat_store.get(id))
                        .is_some_and(|s| &s.model_key == pk);
                    if !active_matches_pk {
                        self.chat_ui.active_session_id =
                            self.chat_store.latest_session_id_for_model(pk);
                    }
                }
            } else if self.chat_ui.active_session_id.is_none()
                && self.chat_ui.draft_model_key.is_none()
            {
                if let Some(first_grp) = self.chat_store.model_groups().first() {
                    self.chat_ui.filter_model_key = Some(first_grp.model_key.clone());
                    self.chat_ui.draft_model_key = Some(first_grp.model_key.clone());
                    self.chat_ui.active_session_id =
                        self.chat_store.latest_session_id_for_model(&first_grp.model_key);
                }
            }
        }

        // 同步系统提示词与思考强度草稿与当前选中会话/模型一致（防止两个无会话模型切换时草稿串漏）
        let active_id_now = self.chat_ui.active_session_id.clone();
        let active_model_now = self
            .chat_ui
            .draft_model_key
            .clone()
            .or_else(|| self.chat_ui.filter_model_key.clone());
        if self.chat_ui.synced_session_id != active_id_now
            || self.chat_ui.synced_model_key != active_model_now
        {
            if let Some(sess) = active_id_now.as_deref().and_then(|id| self.chat_store.get(id)) {
                self.chat_ui.system_prompt_draft = sess.system_prompt.clone();
                self.chat_ui.thinking_effort = sess.thinking_effort.clone();
            } else {
                self.chat_ui.system_prompt_draft.clear();
                self.chat_ui.thinking_effort.clear();
            }
            self.chat_ui.synced_session_id = active_id_now;
            self.chat_ui.synced_model_key = active_model_now;
        }
    }

    /// 轮询后台流式对话缓冲区：完成时持久化到 `chat_history.json`，即使切出对话页也不会丢失回复。
    pub(crate) fn poll_chat_stream(&mut self, ctx: &egui::Context) {
        let finished_res = {
            let Some(ref st) = self.chat_ui.streaming else {
                return;
            };
            let mut g = st.buf.lock().unwrap_or_else(|e| e.into_inner());
            g.result.take()
        };

        if let Some(res) = finished_res {
            let Some(st) = self.chat_ui.streaming.take() else {
                return;
            };
            let now_ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            match res {
                Ok(rep) => {
                    if !rep.content.is_empty() || !rep.reasoning.is_empty() {
                        self.chat_store.append_message(
                            &st.session_id,
                            ChatMessage {
                                role: ChatRole::Assistant,
                                content: rep.content,
                                reasoning: rep.reasoning,
                                image_path: String::new(),
                                created_at: now_ts,
                                elapsed_ms: rep.elapsed_ms,
                                completion_tokens: rep.completion_tokens.min(u32::MAX as u64) as u32,
                                tps: rep.tps,
                            },
                        );
                        if let Err(e) = self.chat_store.save() {
                            self.set_msg(crate::tf!("保存对话记录失败：{}", e), true);
                        }
                    }
                }
                Err(err) => {
                    let user_cancelled = st.cancel.load(Ordering::SeqCst);
                    let (partial_c, partial_r) = {
                        let g = st.buf.lock().unwrap_or_else(|e| e.into_inner());
                        (g.content.clone(), g.reasoning.clone())
                    };
                    let mut save_err_msg: Option<String> = None;
                    if !partial_c.trim().is_empty() || !partial_r.trim().is_empty() {
                        self.chat_store.append_message(
                            &st.session_id,
                            ChatMessage {
                                role: ChatRole::Assistant,
                                content: partial_c,
                                reasoning: partial_r,
                                created_at: now_ts,
                                ..Default::default()
                            },
                        );
                        if let Err(e) = self.chat_store.save() {
                            save_err_msg = Some(crate::tf!("保存对话记录失败：{}", e));
                        }
                    }
                    if user_cancelled {
                        if let Some(se) = save_err_msg {
                            self.set_msg(se, true);
                        } else {
                            self.set_msg(i18n::t("已停止生成"), false);
                        }
                    } else {
                        self.set_msg(err, true);
                    }
                }
            }
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(if self.tab == Tab::Chat {
                33
            } else {
                200
            }));
        }
    }

    fn model_meta_by_key(&self, key: &str) -> (String, String, bool) {
        if let Some(mname) = key.strip_prefix("m:") {
            if let Some(m) = self.model_store.models.iter().find(|x| x.name == mname) {
                let eng = if script::resolve_engine(m) == "strata" {
                    "strata"
                } else {
                    "llama"
                };
                return (m.name.clone(), eng.to_string(), true);
            }
            return (mname.to_string(), String::new(), false);
        }
        if let Some(skey) = key.strip_prefix("s:") {
            if let Some(s) = self
                .scripts
                .iter()
                .find(|x| script::script_key(x) == skey)
            {
                let eng = if s.kind == ScriptKind::Strata {
                    "strata"
                } else {
                    "llama"
                };
                return (s.name.clone(), eng.to_string(), true);
            }
            return (skey.to_string(), String::new(), false);
        }
        (key.to_string(), String::new(), false)
    }

    fn start_chat_model_by_key(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        st: &mut CentralActionState,
    ) {
        if let Some(mname) = key.strip_prefix("m:") {
            if let Some(m) = self
                .model_store
                .models
                .iter()
                .find(|x| x.name == mname)
                .cloned()
            {
                let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
                self.spawn_model_start(ctx, llama_dir, m);
                self.chat_ui.user_browsed_model = false;
                return;
            }
        } else if let Some(skey) = key.strip_prefix("s:") {
            if let Some(s) = self
                .scripts
                .iter()
                .find(|x| script::script_key(x) == skey)
                .cloned()
            {
                st.switch_paths = Some(script::LaunchPaths {
                    llama: script::llama_dir_resolved(&self.config.llama_path),
                    sd: self.config.sd_path.clone(),
                    comfy: self.config.comfy_path.clone(),
                    strata: self.config.strata_path.clone(),
                    comfy_pure: self.config.comfy_pure,
                    open_browser: self.config.open_browser,
                });
                st.switch_to = Some(s.path);
                self.chat_ui.user_browsed_model = false;
                return;
            }
        }
        self.set_msg(i18n::t("该模型已从模型库或脚本目录移除，无法直接启动"), true);
    }

    fn spawn_chat_stream_for_session(
        &mut self,
        ctx: &egui::Context,
        session_id: &str,
        target: &ActiveChatTarget,
    ) {
        if self.chat_ui.streaming.is_some() {
            return;
        }
        let Some(sess) = self.chat_store.get(session_id) else {
            return;
        };
        let system_prompt = sess.system_prompt.clone();
        let req_msgs: Vec<script::ChatCompletionMsg> = sess
            .messages
            .iter()
            .map(|m| script::ChatCompletionMsg {
                role: match m.role {
                    ChatRole::User => "user".to_string(),
                    ChatRole::Assistant => "assistant".to_string(),
                },
                content: m.content.clone(),
                image_path: (!m.image_path.trim().is_empty())
                    .then(|| PathBuf::from(m.image_path.trim())),
            })
            .collect();
        if req_msgs.is_empty() {
            return;
        }

        let port_owned = script::normalize_port_token(&target.port);
        if port_owned.is_empty() {
            self.set_msg(i18n::t("当前目标未配置有效端口"), true);
            return;
        }
        let engine_owned = target.engine.clone();
        let shape_owned = target.strata_shape.clone();
        let strata_target = target.strata_target.clone();
        let api_key_owned = target.api_key.clone();
        let no_api_key = target.no_api_key;
        let temp = self.chat_ui.temperature;
        let max_tok = self.chat_ui.max_tokens;
        let raw_effort = if !sess.thinking_effort.trim().is_empty() {
            sess.thinking_effort.as_str()
        } else {
            self.chat_ui.thinking_effort.as_str()
        };
        let eff_effort = script::normalize_thinking_effort_for_engine_with_shape(
            &engine_owned,
            raw_effort,
            &shape_owned,
        )
        .to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        let buf = Arc::new(Mutex::new(ChatStreamBuf::default()));
        let cancel_bg = cancel.clone();
        let buf_bg = buf.clone();
        let ctx_bg = ctx.clone();

        self.chat_ui.streaming = Some(ActiveChatStream {
            session_id: session_id.to_string(),
            cancel,
            buf,
        });

        std::thread::spawn(move || {
            let bearer = resolve_chat_bearer(
                strata_target.as_ref(),
                &port_owned,
                &api_key_owned,
                no_api_key,
            );
            let res = script::stream_chat_completion_with_shape(
                &engine_owned,
                &shape_owned,
                &port_owned,
                &system_prompt,
                &req_msgs,
                bearer.as_deref(),
                temp,
                max_tok,
                &eff_effort,
                &cancel_bg,
                |dc, dr| {
                    let mut g = buf_bg.lock().unwrap_or_else(|e| e.into_inner());
                    if !dc.is_empty() {
                        g.content.push_str(dc);
                    }
                    if !dr.is_empty() {
                        g.reasoning.push_str(dr);
                    }
                    let should_paint = g
                        .last_repaint
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(33));
                    if should_paint {
                        g.last_repaint = Some(Instant::now());
                        ctx_bg.request_repaint();
                    }
                },
            );
            {
                let mut g = buf_bg.lock().unwrap_or_else(|e| e.into_inner());
                g.result = Some(res);
            }
            ctx_bg.request_repaint();
        });
    }

    /// 左侧二级菜单与对话记录栏。
    pub(crate) fn draw_chat_sidebar(&mut self, ctx: &egui::Context, th: theme::Theme) {
        self.sync_chat_default_target();
        let running_targets = self.resolve_running_chat_targets();
        let groups = self.chat_store.model_groups();
        let total_sessions = self.chat_store.sessions.len();
        let is_streaming = self.chat_ui.streaming.is_some();
        let dark = ui_dark_ctx(ctx);

        let confirm_timeout = Duration::from_secs(5);
        if let Some((_, t)) = self.chat_ui.confirm_delete_session {
            if t.elapsed() >= confirm_timeout {
                self.chat_ui.confirm_delete_session = None;
            } else {
                ctx.request_repaint_after(confirm_timeout.saturating_sub(t.elapsed()));
            }
        }
        if let Some((_, t)) = self.chat_ui.confirm_clear_session {
            if t.elapsed() >= confirm_timeout {
                self.chat_ui.confirm_clear_session = None;
            } else {
                ctx.request_repaint_after(confirm_timeout.saturating_sub(t.elapsed()));
            }
        }

        let screen_w = ctx.screen_rect().width();
        let side_max = if screen_w > 500.0 {
            (screen_w - 420.0).clamp(240.0, 380.0)
        } else {
            340.0
        };

        egui::SidePanel::left("chat_sidebar")
            .resizable(true)
            .default_width(276.0)
            .min_width(232.0)
            .max_width(side_max)
            .frame(
                egui::Frame::none()
                    .fill(th.bg)
                    .inner_margin(egui::Margin::symmetric(10.0, 10.0)),
            )
            .show(ctx, |ui| {
                // 顶部：新建对话 + 搜索框
                let full_w = ui.available_width().max(180.0);
                let new_target_key = self
                    .chat_ui
                    .filter_model_key
                    .clone()
                    .or_else(|| self.chat_ui.draft_model_key.clone())
                    .or_else(|| running_targets.first().map(|t| t.model_key.clone()));
                if theme::icon_button_sized_enabled(
                    ui,
                    !is_streaming && new_target_key.is_some(),
                    icons::PLUS,
                    i18n::t("新建对话"),
                    true,
                    egui::vec2(full_w, 32.0),
                )
                .on_disabled_hover_text(if is_streaming {
                    i18n::t("模型正在回复中，请先停止或等待完成")
                } else {
                    i18n::t("请先在模型库或左侧启动一个对话模型")
                })
                .clicked()
                {
                    if let Some(mk) = new_target_key {
                        let (mname, eng, _) = self.model_meta_by_key(&mk);
                        let sid = self.chat_store.create_session(
                            &mk,
                            &mname,
                            &eng,
                            &self.chat_ui.system_prompt_draft,
                        );
                        if let Some(s) = self.chat_store.get_mut(&sid) {
                            s.thinking_effort = self.chat_ui.thinking_effort.clone();
                        }
                        let _ = self.chat_store.save();
                        self.chat_ui.active_session_id = Some(sid.clone());
                        self.chat_ui.synced_session_id = Some(sid);
                        self.chat_ui.filter_model_key = Some(mk.clone());
                        self.chat_ui.draft_model_key = Some(mk.clone());
                        self.chat_ui.synced_model_key = Some(mk);
                        self.chat_ui.renaming_session = None;
                    }
                }

                ui.add_space(6.0);
                let row_h = ui.spacing().interact_size.y.max(26.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(full_w, row_h),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if !self.chat_ui.search.is_empty()
                            && theme::ghost_icon_button(ui, icons::X, "")
                                .on_hover_text(i18n::t("清空搜索"))
                                .clicked()
                        {
                            self.chat_ui.search.clear();
                        }
                        let text_w = ui.available_width().max(60.0);
                        ui.add_sized(
                            [text_w, 26.0],
                            egui::TextEdit::singleline(&mut self.chat_ui.search)
                                .hint_text(i18n::t("搜索对话或模型…")),
                        );
                    },
                );

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // 二级菜单：按模型筛选历史记录
                ui.label(
                    egui::RichText::new(i18n::t("模型记录"))
                        .size(11.5)
                        .strong()
                        .color(th.text_weak),
                );
                ui.add_space(4.0);

                // 合并运行中模型 + 有历史记录的模型（运行中置顶）
                struct ModelMenuItem {
                    key: String,
                    name: String,
                    engine: String,
                    running: bool,
                    loading: bool,
                    count: usize,
                }
                let mut seen_keys: HashSet<String> = HashSet::new();
                let mut menu_items: Vec<ModelMenuItem> = Vec::new();
                for t in &running_targets {
                    if seen_keys.insert(t.model_key.clone()) {
                        let count = groups
                            .iter()
                            .find(|g| g.model_key == t.model_key)
                            .map(|g| g.session_count)
                            .unwrap_or(0);
                        menu_items.push(ModelMenuItem {
                            key: t.model_key.clone(),
                            name: t.model_name.clone(),
                            engine: t.engine.clone(),
                            running: t.running,
                            loading: t.loading,
                            count,
                        });
                    }
                }
                for g in &groups {
                    if seen_keys.insert(g.model_key.clone()) {
                        menu_items.push(ModelMenuItem {
                            key: g.model_key.clone(),
                            name: if g.model_name.is_empty() {
                                self.model_meta_by_key(&g.model_key).0
                            } else {
                                g.model_name.clone()
                            },
                            engine: g.engine.clone(),
                            running: false,
                            loading: false,
                            count: g.session_count,
                        });
                    }
                }

                let models_max_h = (ui.available_height() * 0.36).clamp(88.0, 210.0);
                egui::ScrollArea::vertical()
                    .id_salt("chat_model_submenu_scroll")
                    .max_height(models_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        let all_selected = self.chat_ui.filter_model_key.is_none();
                        if draw_model_menu_row(
                            ui,
                            th,
                            all_selected,
                            theme::readable_accent(theme::ACCENT, dark),
                            i18n::t("全部模型"),
                            "",
                            total_sessions,
                        )
                        .clicked()
                        {
                            self.chat_ui.filter_model_key = None;
                            self.chat_ui.user_browsed_model = true;
                        }

                        for it in &menu_items {
                            let selected = self.chat_ui.filter_model_key.as_ref() == Some(&it.key);
                            let dot_col = if it.running {
                                theme::readable_accent(theme::OK, dark)
                            } else if it.loading {
                                theme::readable_accent(theme::WARN, dark)
                            } else {
                                th.text_muted
                            };
                            let eng_tag = if it.engine == "strata" {
                                "Strata"
                            } else if !it.engine.is_empty() {
                                "llama"
                            } else {
                                ""
                            };
                            if draw_model_menu_row(
                                ui,
                                th,
                                selected,
                                dot_col,
                                &it.name,
                                eng_tag,
                                it.count,
                            )
                            .clicked()
                            {
                                self.chat_ui.filter_model_key = Some(it.key.clone());
                                self.chat_ui.draft_model_key = Some(it.key.clone());
                                // 仅点击正在运行的主模型时清除 browse 锁定，浏览其它模型保留选中焦点
                                let is_primary = running_targets
                                    .first()
                                    .is_some_and(|t| t.model_key == it.key);
                                self.chat_ui.user_browsed_model = !is_primary;
                                self.chat_ui.active_session_id =
                                    self.chat_store.latest_session_id_for_model(&it.key);
                                self.chat_ui.renaming_session = None;
                            }
                        }
                    });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // 会话列表区
                let filter_ref = self.chat_ui.filter_model_key.as_deref();
                let show_model_badge = filter_ref.is_none();
                let sq = self.chat_ui.search.trim().to_ascii_lowercase();
                let sessions: Vec<ChatSession> = self
                    .chat_store
                    .sessions_for_model(filter_ref)
                    .into_iter()
                    .filter(|s| {
                        if sq.is_empty() {
                            return true;
                        }
                        s.title.to_ascii_lowercase().contains(&sq)
                            || s.model_name.to_ascii_lowercase().contains(&sq)
                            || s.messages
                                .iter()
                                .any(|m| m.content.to_ascii_lowercase().contains(&sq))
                    })
                    .cloned()
                    .collect();

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(i18n::t("对话记录"))
                            .size(11.5)
                            .strong()
                            .color(th.text_weak),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(crate::tf!("{} 条会话", sessions.len()))
                                .size(11.0)
                                .color(th.text_muted),
                        );
                    });
                });
                ui.add_space(4.0);

                let mut switch_sid: Option<(String, String)> = None;
                let mut start_rename: Option<(String, String)> = None;
                let mut commit_rename: Option<(String, String)> = None;
                let mut cancel_rename = false;
                let mut delete_sid: Option<String> = None;

                egui::ScrollArea::vertical()
                    .id_salt("chat_sessions_list_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        if sessions.is_empty() {
                            ui.add_space(12.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(if sq.is_empty() {
                                        i18n::t("该模型暂无对话记录，右侧输入内容即可开始并自动保存。")
                                    } else {
                                        i18n::t("未找到匹配的对话记录")
                                    })
                                    .size(11.5)
                                    .color(th.text_muted),
                                )
                                .wrap(),
                            );
                        }

                        for sess in &sessions {
                            let is_active =
                                self.chat_ui.active_session_id.as_deref() == Some(sess.id.as_str());
                            let is_renaming = self
                                .chat_ui
                                .renaming_session
                                .as_ref()
                                .is_some_and(|(id, _)| id == &sess.id);
                            let is_confirm_del = self
                                .chat_ui
                                .confirm_delete_session
                                .as_ref()
                                .is_some_and(|(id, _)| id == &sess.id);
                            let fill = if is_active {
                                if th.dark {
                                    egui::Color32::from_rgba_unmultiplied(99, 102, 241, 36)
                                } else {
                                    th.accent_soft
                                }
                            } else {
                                th.surface
                            };
                            let stroke_col = if is_active {
                                egui::Color32::from_rgba_unmultiplied(
                                    99,
                                    102,
                                    241,
                                    if th.dark { 115 } else { 95 },
                                )
                            } else {
                                th.border
                            };

                            egui::Frame::none()
                                .fill(fill)
                                .stroke(egui::Stroke::new(1.0_f32, stroke_col))
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if is_renaming {
                                        if let Some((_, ref mut draft)) = self.chat_ui.renaming_session {
                                            let r = ui.add(
                                                egui::TextEdit::singleline(draft)
                                                    .desired_width(ui.available_width()),
                                            );
                                            if self.chat_ui.rename_focus_id.as_deref()
                                                == Some(sess.id.as_str())
                                            {
                                                r.request_focus();
                                                self.chat_ui.rename_focus_id = None;
                                            }
                                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                                cancel_rename = true;
                                            } else if r.lost_focus()
                                                || (r.has_focus()
                                                    && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                            {
                                                commit_rename = Some((sess.id.clone(), draft.clone()));
                                            }
                                        }
                                    } else {
                                        let title_txt = if sess.title.trim().is_empty() {
                                            i18n::t("新对话")
                                        } else {
                                            sess.title.trim()
                                        };
                                        let resp = ui
                                            .add(
                                                egui::Label::new(
                                                    egui::RichText::new(title_txt)
                                                        .size(12.5)
                                                        .strong()
                                                        .color(if is_active {
                                                            theme::readable_accent(theme::ACCENT, dark)
                                                        } else {
                                                            th.text
                                                        }),
                                                )
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                            )
                                            .on_hover_text(title_txt);
                                        if resp.hovered() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if resp.clicked() {
                                            switch_sid = Some((sess.id.clone(), sess.model_key.clone()));
                                        }
                                    }

                                    ui.add_space(2.0);
                                    ui.horizontal(|ui| {
                                        let rel = format_relative_time(sess.updated_at);
                                        let meta = if rel.is_empty() {
                                            crate::tf!("{} 条", sess.messages.len())
                                        } else {
                                            crate::tf!("{} · {} 条", rel, sess.messages.len())
                                        };
                                        ui.label(
                                            egui::RichText::new(meta)
                                                .size(10.5)
                                                .color(th.text_muted),
                                        );
                                        if show_model_badge && !sess.model_name.is_empty() {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&sess.model_name)
                                                        .size(10.5)
                                                        .color(th.text_weak),
                                                )
                                                .truncate(),
                                            );
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let stream_here = self
                                                    .chat_ui
                                                    .streaming
                                                    .as_ref()
                                                    .is_some_and(|st| st.session_id == sess.id);
                                                if is_confirm_del {
                                                    if theme::small_danger_button_enabled(
                                                        ui,
                                                        !stream_here,
                                                        icons::TRASH,
                                                        i18n::t("确认"),
                                                    )
                                                    .clicked()
                                                    {
                                                        delete_sid = Some(sess.id.clone());
                                                    }
                                                } else if ui
                                                    .add_enabled(
                                                        !stream_here,
                                                        egui::Button::new(
                                                            egui::RichText::new(icons::TRASH)
                                                                .font(theme::icon_font(12.5))
                                                                .color(th.text_muted),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text(i18n::t("删除对话"))
                                                    .clicked()
                                                {
                                                    self.chat_ui.confirm_delete_session =
                                                        Some((sess.id.clone(), Instant::now()));
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new(icons::PENCIL_SIMPLE)
                                                                .font(theme::icon_font(12.5))
                                                                .color(th.text_muted),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text(i18n::t("重命名对话"))
                                                    .clicked()
                                                {
                                                    start_rename =
                                                        Some((sess.id.clone(), sess.title.clone()));
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                    });

                if let Some((sid, mkey)) = switch_sid {
                    self.chat_ui.active_session_id = Some(sid);
                    self.chat_ui.draft_model_key = Some(mkey.clone());
                    let is_primary = running_targets
                        .first()
                        .is_some_and(|t| t.model_key == mkey);
                    self.chat_ui.user_browsed_model = !is_primary;
                    self.chat_ui.confirm_delete_session = None;
                }
                if let Some((sid, cur)) = start_rename {
                    self.chat_ui.rename_focus_id = Some(sid.clone());
                    self.chat_ui.renaming_session = Some((sid, cur));
                }
                if cancel_rename {
                    self.chat_ui.renaming_session = None;
                }
                if let Some((sid, new_t)) = commit_rename {
                    if self.chat_store.rename_session(&sid, &new_t) {
                        let _ = self.chat_store.save();
                    }
                    self.chat_ui.renaming_session = None;
                }
                if let Some(sid) = delete_sid {
                    if let Some(ref st) = self.chat_ui.streaming {
                        if st.session_id == sid {
                            st.cancel.store(true, Ordering::SeqCst);
                        }
                    }
                    if self.chat_store.delete_session(&sid) {
                        let _ = self.chat_store.save();
                    }
                    if self.chat_ui.active_session_id.as_deref() == Some(sid.as_str()) {
                        let mk = self.chat_ui.filter_model_key.as_deref();
                        self.chat_ui.active_session_id = self
                            .chat_store
                            .sessions_for_model(mk)
                            .first()
                            .map(|s| s.id.clone());
                    }
                    self.chat_ui.confirm_delete_session = None;
                }
            });
    }

    /// 中央完整对话工作区。
    pub(super) fn draw_chat_panel(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        th: theme::Theme,
        st: &mut CentralActionState,
    ) {
        self.sync_chat_default_target();
        let running_targets = self.resolve_running_chat_targets();
        let primary_running = running_targets.iter().find(|t| t.running).cloned();
        let primary_any = running_targets.first().cloned();
        let dark = th.dark;

        let active_sess = self
            .chat_ui
            .active_session_id
            .as_deref()
            .and_then(|id| self.chat_store.get(id))
            .cloned();

        let viewed_model_key = active_sess
            .as_ref()
            .map(|s| s.model_key.clone())
            .or_else(|| self.chat_ui.draft_model_key.clone())
            .or_else(|| self.chat_ui.filter_model_key.clone())
            .or_else(|| primary_any.as_ref().map(|t| t.model_key.clone()));

        let matched_running = viewed_model_key
            .as_deref()
            .and_then(|k| running_targets.iter().find(|t| t.model_key == k).cloned());

        let (disp_name, disp_engine, model_known) = match (&active_sess, viewed_model_key.as_deref()) {
            (Some(s), _) => {
                let (live_name, live_eng, known) = self.model_meta_by_key(&s.model_key);
                let eff_name = if known { &live_name } else { &s.model_name };
                let eff_eng = matched_running
                    .as_ref()
                    .map(|t| t.engine.clone())
                    .filter(|e| !e.is_empty())
                    .unwrap_or_else(|| if known && !live_eng.is_empty() { live_eng } else { s.engine.clone() });
                (eff_name.clone(), eff_eng, known)
            }
            (None, Some(mk)) => {
                let (mname, meng, known) = self.model_meta_by_key(mk);
                let eff_eng = matched_running
                    .as_ref()
                    .map(|t| t.engine.clone())
                    .filter(|e| !e.is_empty())
                    .unwrap_or(meng);
                (mname, eff_eng, known)
            }
            (None, None) => (i18n::t("未选择模型").to_string(), String::new(), false),
        };

        let is_streaming = self.chat_ui.streaming.is_some();
        let stream_here = active_sess
            .as_ref()
            .zip(self.chat_ui.streaming.as_ref())
            .is_some_and(|(sess, act)| sess.id == act.session_id);

        // 1. 顶部栏：连接状态 + 模型名 + 参数开关 / 复制 Markdown / 清空
        let mut do_copy_md = false;
        let mut do_clear_sess = false;
        egui::Frame::none()
            .fill(th.surface)
            .stroke(egui::Stroke::new(1.0_f32, th.border))
            .rounding(egui::Rounding::same(10.0))
            .inner_margin(egui::Margin::symmetric(14.0, 9.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let row_w = ui.available_width().max(180.0);
                let has_msgs = active_sess.as_ref().is_some_and(|s| !s.messages.is_empty());
                let render_status_title = |ui: &mut egui::Ui| {
                    let (st_kind, st_txt) = if let Some(ref rt) = matched_running {
                        if rt.running {
                            (
                                theme::StatusKind::Running,
                                crate::tf!("已连接 :{}", rt.port),
                            )
                        } else {
                            (theme::StatusKind::Loading, i18n::t("加载中…").to_string())
                        }
                    } else if viewed_model_key.is_some() {
                        (theme::StatusKind::Stopped, i18n::t("离线历史").to_string())
                    } else {
                        (theme::StatusKind::Stopped, i18n::t("未启动").to_string())
                    };
                    theme::status_badge(ui, st_kind, &st_txt);
                    ui.add(egui::Label::new(egui::RichText::new(&disp_name).size(14.0).strong()).truncate())
                        .on_hover_text(&disp_name);
                    if !disp_engine.is_empty() {
                        let eng_lbl = if disp_engine == "strata" { "Strata" } else { "llama.cpp" };
                        theme::chip(
                            ui,
                            eng_lbl,
                            theme::readable_accent(
                                if disp_engine == "strata" {
                                    egui::Color32::from_rgb(190, 145, 255)
                                } else {
                                    egui::Color32::from_rgb(120, 170, 255)
                                },
                                dark,
                            ),
                        );
                    }
                    if matched_running.as_ref().is_some_and(|t| t.is_vision) {
                        theme::chip(
                            ui,
                            i18n::t("视觉"),
                            theme::readable_accent(egui::Color32::from_rgb(80, 200, 120), dark),
                        );
                    }
                    if let Some(ref sess) = active_sess {
                        if !sess.title.trim().is_empty() && sess.title != disp_name {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("· {}", sess.title))
                                        .size(12.0)
                                        .color(th.text_weak),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&sess.title);
                        }
                    }
                };
                let mut render_top_actions = |ui: &mut egui::Ui| {
                    if let Some(ref sess) = active_sess {
                        if has_msgs {
                            let confirming = self
                                .chat_ui
                                .confirm_clear_session
                                .as_ref()
                                .is_some_and(|(id, _)| id == &sess.id);
                            let clr_resp = if confirming {
                                theme::small_danger_button_enabled(
                                    ui,
                                    !is_streaming,
                                    icons::TRASH,
                                    i18n::t("确认清空？"),
                                )
                            } else {
                                theme::small_icon_button_enabled(
                                    ui,
                                    !is_streaming,
                                    icons::TRASH,
                                    i18n::t("清空"),
                                    false,
                                )
                            };
                            if clr_resp.clicked() {
                                if confirming {
                                    do_clear_sess = true;
                                    self.chat_ui.confirm_clear_session = None;
                                } else {
                                    self.chat_ui.confirm_clear_session =
                                        Some((sess.id.clone(), Instant::now()));
                                }
                            }
                            if theme::small_icon_button(
                                ui,
                                icons::COPY,
                                i18n::t("复制 Markdown"),
                                false,
                            )
                            .clicked()
                            {
                                do_copy_md = true;
                            }
                        }
                    }
                    if theme::pill(ui, i18n::t("对话参数"), self.chat_ui.show_params).clicked() {
                        self.chat_ui.show_params = !self.chat_ui.show_params;
                    }
                };

                if row_w >= 720.0 {
                    ui.allocate_ui_with_layout(
                        egui::vec2(row_w, 28.0),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            render_top_actions(ui);
                            let left_w = ui.available_width().max(120.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(left_w, 28.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                render_status_title,
                            );
                        },
                    );
                } else {
                    ui.horizontal_wrapped(render_status_title);
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| render_top_actions(ui));
                }

                if self.chat_ui.show_params {
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(i18n::t("温度")).size(11.5).color(th.text_weak));
                        ui.add(
                            egui::Slider::new(&mut self.chat_ui.temperature, 0.0..=1.5)
                                .step_by(0.05)
                                .max_decimals(2),
                        );
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new("max_tokens").size(11.5).color(th.text_weak));
                        for n in [512u32, 1024, 2048, 4096, 8192] {
                            if theme::pill(ui, &n.to_string(), self.chat_ui.max_tokens == n).clicked() {
                                self.chat_ui.max_tokens = n;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("System Prompt")
                                .size(11.5)
                                .color(th.text_weak),
                        );
                        let w = ui.available_width().max(120.0);
                        let resp = ui.add_sized(
                            [w, 26.0],
                            egui::TextEdit::singleline(&mut self.chat_ui.system_prompt_draft)
                                .hint_text(i18n::t("可选系统提示词（如：请始终用中文简洁回答）")),
                        );
                        if resp.changed() {
                            if let Some(ref sid) = self.chat_ui.active_session_id {
                                if let Some(s) = self.chat_store.get_mut(sid) {
                                    s.system_prompt = self.chat_ui.system_prompt_draft.clone();
                                }
                            }
                        }
                        if resp.lost_focus() {
                            if let Some(ref sid) = self.chat_ui.active_session_id {
                                if self.chat_store.get(sid).is_some() {
                                    let _ = self.chat_store.save();
                                }
                            }
                        }
                    });
                }
            });

        if do_copy_md {
            if let Some(ref sess) = active_sess {
                ctx.copy_text(chat_store::format_session_markdown(sess));
                self.set_msg(i18n::t("已复制完整对话 Markdown 到剪贴板"), false);
            }
        }
        if do_clear_sess {
            if let Some(ref sid) = self.chat_ui.active_session_id {
                if self.chat_store.clear_messages(sid) {
                    let _ = self.chat_store.save();
                }
            }
        }

        // 2. 离线/模型切换横幅
        if matched_running.as_ref().is_none_or(|t| !t.running) {
            let mut action_switch_running: Option<String> = None;
            let mut action_rebind_running: Option<ActiveChatTarget> = None;
            let mut action_start_key: Option<String> = None;
            let mut action_goto_lib = false;
            let start_busy = self.engine_action_busy()
                || self.switch_busy.load(Ordering::SeqCst)
                || self.engine_job.running
                || self.tune_busy.load(Ordering::SeqCst)
                || self.strata_tune_busy.load(Ordering::SeqCst)
                || self.bench_busy.load(Ordering::SeqCst)
                || self.bench_running;

            ui.add_space(6.0);
            let is_loading_now = matched_running.as_ref().is_some_and(|t| t.loading);
            let banner_col = if is_loading_now { theme::ACCENT } else { theme::WARN };
            egui::Frame::none()
                .fill(theme::tint(banner_col, if dark { 0.14 } else { 0.10 }))
                .stroke(egui::Stroke::new(1.0_f32, theme::tint(banner_col, 0.35)))
                .rounding(egui::Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(12.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let txt = if is_loading_now {
                            crate::tf!("模型「{}」正在加载中，就绪后即可直接发送消息…", disp_name)
                        } else if let Some(ref pr) = primary_running {
                            crate::tf!(
                                "当前浏览「{}」的历史记录（未启动）；现在运行中的是「{}」",
                                disp_name,
                                pr.model_name
                            )
                        } else if viewed_model_key.is_some() {
                            crate::tf!("模型「{}」当前未启动，可随时查看记录或一键启动继续对话", disp_name)
                        } else {
                            i18n::t("当前没有运行中的对话模型，请先启动模型").to_string()
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(txt)
                                    .size(12.0)
                                    .color(theme::readable_accent(banner_col, dark)),
                            )
                            .wrap(),
                        );
                        if !is_loading_now {
                            if let Some(ref pr) = primary_running {
                                if theme::small_soft_accent_button_enabled(
                                    ui,
                                    !is_streaming,
                                    icons::SWAP,
                                    &crate::tf!("切换到当前运行模型（{}）", pr.model_name),
                                )
                                .clicked()
                                {
                                    action_switch_running = Some(pr.model_key.clone());
                                }
                                if active_sess.is_some()
                                    && theme::small_icon_button_enabled(
                                        ui,
                                        !is_streaming,
                                        icons::ARROW_CLOCKWISE,
                                        i18n::t("改用当前模型继续此对话"),
                                        false,
                                    )
                                    .clicked()
                                {
                                    action_rebind_running = Some(pr.clone());
                                }
                            }
                            if model_known {
                                if let Some(ref mk) = viewed_model_key {
                                    if theme::small_icon_button_enabled(
                                        ui,
                                        !start_busy && !is_streaming,
                                        icons::PLAY,
                                        i18n::t("启动该模型"),
                                        primary_running.is_none(),
                                    )
                                    .clicked()
                                    {
                                        action_start_key = Some(mk.clone());
                                    }
                                }
                            } else if primary_running.is_none()
                                && theme::small_soft_accent_button(
                                    ui,
                                    icons::BOOKS,
                                    i18n::t("前往模型库"),
                                )
                                .clicked()
                            {
                                action_goto_lib = true;
                            }
                        }
                    });
                });

            if let Some(pk) = action_switch_running {
                self.chat_ui.user_browsed_model = false;
                self.chat_ui.filter_model_key = Some(pk.clone());
                self.chat_ui.draft_model_key = Some(pk.clone());
                self.chat_ui.last_auto_model_key = Some(pk.clone());
                let next_sid = self.chat_store.latest_session_id_for_model(&pk);
                if let Some(sess) = next_sid.as_deref().and_then(|id| self.chat_store.get(id)) {
                    self.chat_ui.system_prompt_draft = sess.system_prompt.clone();
                    self.chat_ui.thinking_effort = sess.thinking_effort.clone();
                } else {
                    self.chat_ui.system_prompt_draft.clear();
                    self.chat_ui.thinking_effort.clear();
                }
                self.chat_ui.active_session_id = next_sid.clone();
                self.chat_ui.synced_session_id = next_sid;
                self.chat_ui.synced_model_key = Some(pk);
            }
            if let Some(pr) = action_rebind_running {
                if let Some(ref sid) = self.chat_ui.active_session_id {
                    let now_ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    if let Some(s) = self.chat_store.get_mut(sid) {
                        s.model_key = pr.model_key.clone();
                        s.model_name = pr.model_name.clone();
                        s.engine = pr.engine.clone();
                        s.updated_at = now_ts;
                        let _ = self.chat_store.save();
                    }
                    self.chat_ui.user_browsed_model = false;
                    self.chat_ui.last_auto_model_key = Some(pr.model_key.clone());
                    self.chat_ui.filter_model_key = Some(pr.model_key.clone());
                    self.chat_ui.draft_model_key = Some(pr.model_key.clone());
                    self.chat_ui.synced_model_key = Some(pr.model_key);
                }
            }
            if let Some(sk) = action_start_key {
                self.start_chat_model_by_key(ctx, &sk, st);
            }
            if action_goto_lib {
                self.tab = Tab::Library;
            }
        }

        ui.add_space(6.0);

        // 3. 底部输入区（先声明 TopBottomPanel，保证贴底且不压消息流）
        let mut send_prompt: Option<(String, Option<PathBuf>)> = None;
        let mut stop_stream = false;
        let can_talk_target = matched_running.as_ref().filter(|t| t.running).cloned();

        egui::TopBottomPanel::bottom("chat_composer_panel")
            .frame(
                egui::Frame::none()
                    .fill(th.surface)
                    .stroke(egui::Stroke::new(1.0_f32, th.border))
                    .rounding(egui::Rounding::same(12.0))
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                    .outer_margin(egui::Margin {
                        top: 8.0,
                        ..Default::default()
                    }),
            )
            .show_inside(ui, |ui| {
                if let Some(ref img_p) = self.chat_ui.pending_image.clone() {
                    let fname = img_p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("image");
                    ui.horizontal_wrapped(|ui| {
                        theme::chip(
                            ui,
                            &crate::tf!("图片：{}", fname),
                            theme::readable_accent(theme::ACCENT, dark),
                        );
                        if theme::ghost_icon_button(ui, icons::X, i18n::t("移除图片")).clicked() {
                            self.chat_ui.pending_image = None;
                        }
                    });
                    ui.add_space(4.0);
                }

                let te_id = egui::Id::new("chat_composer_input");
                let has_ime_evt = ui.input(|i| {
                    let mut saw_ime = false;
                    for e in &i.events {
                        if let egui::Event::Ime(ie) = e {
                            saw_ime = true;
                            match ie {
                                egui::ImeEvent::Enabled => {}
                                egui::ImeEvent::Preedit(s) => {
                                    self.chat_ui.ime_composing = !s.is_empty();
                                }
                                egui::ImeEvent::Commit(_) | egui::ImeEvent::Disabled => {
                                    self.chat_ui.ime_composing = false;
                                }
                            }
                        }
                    }
                    saw_ime
                });
                let ime_active = self.chat_ui.ime_composing || has_ime_evt;
                let has_payload = !self.chat_ui.input.trim().is_empty()
                    || self.chat_ui.pending_image.is_some();
                let can_enter_send = ui.memory(|m| m.has_focus(te_id))
                    && !ime_active
                    && !is_streaming
                    && can_talk_target.is_some()
                    && has_payload;
                let enter_send = can_enter_send
                    && ui.input_mut(|i| {
                        (!i.modifiers.shift
                            && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
                            || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)
                    });

                let _te_resp = ui.add_sized(
                    [ui.available_width(), 64.0],
                    egui::TextEdit::multiline(&mut self.chat_ui.input)
                        .id(te_id)
                        .desired_rows(2)
                        .hint_text(if can_talk_target.is_some() {
                            i18n::t("输入消息开始对话（Enter 发送，Shift+Enter 换行）…")
                        } else {
                            i18n::t("请先启动当前模型或切换至运行中的模型…")
                        }),
                );

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let picking = self.picker_busy.load(Ordering::SeqCst);
                    if theme::small_icon_button_enabled(
                        ui,
                        !picking && !is_streaming,
                        icons::IMAGE,
                        i18n::t("附带图片"),
                        false,
                    )
                    .on_hover_text(i18n::t("选择图片或直接拖入窗口用于视觉对话"))
                    .clicked()
                    {
                        self.spawn_picker(ctx, || BgUiResult::PickedChatPanelImage(pick_image_file()));
                    }

                    // 思考程度开关：紧邻「附带图片」右侧，与当前引擎（Strata / llama.cpp）联动
                    let eff_is_strata = disp_engine.eq_ignore_ascii_case("strata");
                    let stopped_shape: String = if eff_is_strata && matched_running.is_none() {
                        viewed_model_key
                            .as_deref()
                            .and_then(|mk| {
                                if let Some(mname) = mk.strip_prefix("m:") {
                                    self.model_store
                                        .models
                                        .iter()
                                        .find(|m| m.name == mname)
                                        .and_then(script::identify_strata_model)
                                        .map(|si| si.shape)
                                } else if let Some(sp) = mk.strip_prefix("s:") {
                                    self.scripts
                                        .iter()
                                        .find(|s| s.path.to_string_lossy() == sp)
                                        .and_then(|s| s.strata_series.as_ref())
                                        .map(|si| si.shape.clone())
                                } else {
                                    None
                                }
                            })
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let cur_shape = matched_running
                        .as_ref()
                        .map(|t| t.strata_shape.as_str())
                        .unwrap_or(stopped_shape.as_str());
                    let def_r = matched_running
                        .as_ref()
                        .map(|t| t.default_reasoning.as_str())
                        .unwrap_or("");
                    let raw_def_e = matched_running
                        .as_ref()
                        .map(|t| t.default_effort.as_str())
                        .unwrap_or("");
                    let def_e = script::normalize_thinking_effort_for_engine_with_shape(
                        &disp_engine,
                        raw_def_e,
                        cur_shape,
                    );
                    let cur_effort_norm = script::normalize_thinking_effort_for_engine_with_shape(
                        &disp_engine,
                        &self.chat_ui.thinking_effort,
                        cur_shape,
                    );
                    let effort_btn_lbl = match cur_effort_norm {
                        "" => {
                            if !def_e.is_empty() && !matches!(def_e, "none" | "off") {
                                crate::tf!("思考：跟随 ({})", def_e)
                            } else if def_r == "off" || def_e == "off" || def_e == "none" {
                                i18n::t("思考：跟随 (关)").to_string()
                            } else if def_r == "on" {
                                i18n::t("思考：跟随 (开)").to_string()
                            } else {
                                i18n::t("思考：跟随引擎").to_string()
                            }
                        }
                        "off" | "none" => i18n::t("思考：关闭").to_string(),
                        "minimal" => i18n::t("思考：极简").to_string(),
                        "low" => i18n::t("思考：低").to_string(),
                        "medium" => i18n::t("思考：中").to_string(),
                        "high" => i18n::t("思考：高").to_string(),
                        "xhigh" => i18n::t("思考：极高").to_string(),
                        "max" => i18n::t("思考：最大").to_string(),
                        _ => i18n::t("思考：跟随引擎").to_string(),
                    };
                    let strata_dynamic_opts: Vec<(&str, &str)> =
                        model_store::strata_effort_choices(cur_shape)
                            .iter()
                            .map(|&(v, l)| {
                                let label = match v {
                                    "" => i18n::t("跟随引擎"),
                                    "off" => i18n::t("关闭 (off)"),
                                    "none" => i18n::t("关闭 (none)"),
                                    "low" => i18n::t("低 (low)"),
                                    "medium" => i18n::t("中 (medium)"),
                                    "high" => i18n::t("高 (high)"),
                                    "xhigh" => i18n::t("极高 (xhigh)"),
                                    "max" => i18n::t("最大 (max)"),
                                    _ => l,
                                };
                                (v, label)
                            })
                            .collect();
                    let llama_opts: [(&str, &str); 8] = [
                        ("", i18n::t("跟随引擎")),
                        ("off", i18n::t("关闭 (off)")),
                        ("minimal", i18n::t("极简 (minimal)")),
                        ("low", i18n::t("低 (low)")),
                        ("medium", i18n::t("中 (medium)")),
                        ("high", i18n::t("高 (high)")),
                        ("xhigh", i18n::t("极高 (xhigh)")),
                        ("max", i18n::t("最大 (max)")),
                    ];
                    let opts: &[(&str, &str)] = if eff_is_strata {
                        &strata_dynamic_opts
                    } else {
                        &llama_opts
                    };
                    let mut picked_effort: Option<String> = None;
                    let combo_w = (ui.available_width() - 210.0).clamp(96.0, 152.0);
                    let combo_resp = ui.add_enabled_ui(!is_streaming, |ui| {
                        egui::ComboBox::from_id_salt("chat_thinking_effort_combo")
                            .width(combo_w)
                            .selected_text(egui::RichText::new(&effort_btn_lbl).size(12.0))
                            .show_ui(ui, |ui| {
                                for &(val, lbl) in opts {
                                    if ui.selectable_label(cur_effort_norm == val, lbl).clicked() {
                                        picked_effort = Some(val.to_string());
                                    }
                                }
                            })
                    });
                    let effort_tip = if eff_is_strata {
                        i18n::t("思考开关与强度（与 Strata 引擎联动：发包时同步写入 reasoning_effort / enable_thinking）")
                    } else {
                        i18n::t("思考开关与强度（与 llama.cpp 引擎联动：关闭时传 reasoning_budget=0 / enable_thinking=false）")
                    };
                    combo_resp.response.on_hover_text(effort_tip);
                    if let Some(new_eff) = picked_effort {
                        self.chat_ui.thinking_effort = new_eff.clone();
                        if let Some(ref sid) = self.chat_ui.active_session_id {
                            if let Some(s) = self.chat_store.get_mut(sid) {
                                s.thinking_effort = new_eff;
                                let _ = self.chat_store.save();
                            }
                        }
                    }

                    if ui.available_width() >= 320.0 {
                        ui.label(
                            egui::RichText::new(i18n::t("Enter 发送 · Shift+Enter 换行"))
                                .size(11.0)
                                .color(th.text_muted),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if is_streaming {
                            if theme::danger_button_sized(
                                ui,
                                icons::STOP_CIRCLE,
                                i18n::t("停止生成"),
                                egui::vec2(104.0, 30.0),
                            )
                            .clicked()
                            {
                                stop_stream = true;
                            }
                        } else {
                            let can_send = can_talk_target.is_some()
                                && (!self.chat_ui.input.trim().is_empty()
                                    || self.chat_ui.pending_image.is_some());
                            let send_clicked = theme::icon_button_sized_enabled(
                                ui,
                                can_send,
                                icons::PAPER_PLANE_RIGHT,
                                i18n::t("发送"),
                                true,
                                egui::vec2(88.0, 30.0),
                            )
                            .on_disabled_hover_text(if can_talk_target.is_none() {
                                i18n::t("当前模型未运行，请先启动或切换至运行中模型")
                            } else {
                                i18n::t("请输入消息内容或附带图片")
                            })
                            .clicked();
                            if (send_clicked || enter_send) && can_send {
                                let raw_text = self.chat_ui.input.trim().to_string();
                                let img = self.chat_ui.pending_image.take();
                                let prompt_text = if raw_text.is_empty() && img.is_some() {
                                    i18n::t("请描述这张图片").to_string()
                                } else {
                                    raw_text
                                };
                                send_prompt = Some((prompt_text, img));
                            }
                        }
                    });
                });
            });

        // 4. 消息滚动画布
        let mut copy_text_req: Option<String> = None;
        let mut starter_prompt: Option<String> = None;
        let mut regen_req = false;

        egui::ScrollArea::vertical()
            .id_salt("chat_messages_scroll")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                let msgs = active_sess
                    .as_ref()
                    .map(|s| s.messages.as_slice())
                    .unwrap_or(&[]);

                if msgs.is_empty() && !stream_here {
                    ui.add_space(36.0);
                    ui.vertical_centered(|ui| {
                        let (badge_rect, _) =
                            ui.allocate_exact_size(egui::vec2(52.0, 52.0), egui::Sense::hover());
                        ui.painter().rect_filled(
                            badge_rect,
                            egui::Rounding::same(14.0),
                            theme::tint(theme::ACCENT, 0.12),
                        );
                        ui.painter().text(
                            badge_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            icons::CHAT_CIRCLE_TEXT,
                            egui::FontId::proportional(26.0),
                            theme::readable_accent(theme::ACCENT, dark),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new(if can_talk_target.is_some() {
                                crate::tf!("已连接「{}」，随时开始对话", disp_name)
                            } else {
                                i18n::t("选择左侧模型记录，或先启动一个模型开始新对话").to_string()
                            })
                            .size(15.0)
                            .strong(),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(i18n::t(
                                "对话会自动按模型归档保存，点击左侧模型即可回看不同模型的历史对话。",
                            ))
                            .size(12.0)
                            .color(th.text_weak),
                        );
                        if can_talk_target.is_some() {
                            ui.add_space(14.0);
                            ui.horizontal_wrapped(|ui| {
                                for starter in [
                                    i18n::t("请用三句话概括你擅长的能力与当前上下文支持。"),
                                    i18n::t("帮我写一段高质量 Rust 并发示例代码并说明要点。"),
                                    i18n::t("整理一份今日工作待办清单的清晰模板。"),
                                ] {
                                    if theme::small_soft_accent_button(
                                        ui,
                                        icons::SPARKLE,
                                        starter,
                                    )
                                    .clicked()
                                    {
                                        starter_prompt = Some(starter.to_string());
                                    }
                                }
                            });
                        }
                    });
                } else {
                    let msg_count = msgs.len();
                    for (idx, msg) in msgs.iter().enumerate() {
                        let is_last_assistant =
                            idx + 1 == msg_count && msg.role == ChatRole::Assistant;
                        match msg.role {
                            ChatRole::User => {
                                let avail_w = ui.available_width();
                                let bubble_w = (avail_w * 0.78).min(760.0).min(avail_w);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Min),
                                    |ui| {
                                        egui::Frame::none()
                                            .fill(if dark {
                                                egui::Color32::from_rgba_unmultiplied(99, 102, 241, 44)
                                            } else {
                                                th.accent_soft
                                            })
                                            .stroke(egui::Stroke::new(
                                                1.0_f32,
                                                theme::tint(theme::ACCENT, 0.35),
                                            ))
                                            .rounding(egui::Rounding::same(12.0))
                                            .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                            .show(ui, |ui| {
                                                ui.set_max_width(bubble_w);
                                                ui.with_layout(
                                                    egui::Layout::top_down(egui::Align::Min),
                                                    |ui| {
                                                        if !msg.image_path.trim().is_empty() {
                                                            let fname = std::path::Path::new(
                                                                msg.image_path.trim(),
                                                            )
                                                            .file_name()
                                                            .and_then(|n| n.to_str())
                                                            .unwrap_or(&msg.image_path);
                                                            theme::chip(
                                                                ui,
                                                                &crate::tf!("图片：{}", fname),
                                                                theme::readable_accent(
                                                                    theme::ACCENT,
                                                                    dark,
                                                                ),
                                                            )
                                                            .on_hover_text(&msg.image_path);
                                                            ui.add_space(4.0);
                                                        }
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(&msg.content)
                                                                    .size(13.0)
                                                                    .color(th.text),
                                                            )
                                                            .wrap()
                                                            .selectable(true),
                                                        );
                                                    },
                                                );
                                            });
                                    },
                                );
                            }
                            ChatRole::Assistant => {
                                let avail_w = ui.available_width();
                                let card_w = (avail_w * 0.90).min(880.0).min(avail_w);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(card_w, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        theme::card(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                theme::icon_label(
                                                    ui,
                                                    icons::CPU,
                                                    13.0,
                                                    theme::readable_accent(theme::ACCENT, dark),
                                                );
                                                ui.label(
                                                    egui::RichText::new(&disp_name)
                                                        .size(12.0)
                                                        .strong()
                                                        .color(th.text_weak),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    egui::RichText::new(icons::COPY)
                                                                        .font(theme::icon_font(13.0))
                                                                        .color(th.text_muted),
                                                                )
                                                                .frame(false),
                                                            )
                                                            .on_hover_text(i18n::t("复制回复"))
                                                            .clicked()
                                                        {
                                                            copy_text_req =
                                                                Some(msg.content.clone());
                                                        }
                                                        if is_last_assistant
                                                            && can_talk_target.is_some()
                                                            && !is_streaming
                                                            && ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        egui::RichText::new(
                                                                            icons::ARROW_CLOCKWISE,
                                                                        )
                                                                        .font(theme::icon_font(13.0))
                                                                        .color(th.text_muted),
                                                                    )
                                                                    .frame(false),
                                                                )
                                                                .on_hover_text(i18n::t("重新生成"))
                                                                .clicked()
                                                        {
                                                            regen_req = true;
                                                        }
                                                    },
                                                );
                                            });
                                            if !msg.reasoning.trim().is_empty() {
                                                ui.add_space(4.0);
                                                egui::CollapsingHeader::new(i18n::t("思考过程"))
                                                    .id_salt(format!(
                                                        "chat_reason_{}_{}",
                                                        active_sess
                                                            .as_ref()
                                                            .map(|s| s.id.as_str())
                                                            .unwrap_or(""),
                                                        idx
                                                    ))
                                                    .default_open(false)
                                                    .show(ui, |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(
                                                                    msg.reasoning.trim(),
                                                                )
                                                                .size(11.5)
                                                                .color(th.text_weak),
                                                            )
                                                            .wrap()
                                                            .selectable(true),
                                                        );
                                                    });
                                            }
                                            ui.add_space(4.0);
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&msg.content).size(13.0),
                                                )
                                                .wrap()
                                                .selectable(true),
                                            );
                                            if msg.elapsed_ms > 0 || msg.completion_tokens > 0 {
                                                ui.add_space(6.0);
                                                let meta = match (
                                                    msg.elapsed_ms,
                                                    msg.completion_tokens,
                                                    msg.tps.filter(|v| v.is_finite() && *v > 0.0),
                                                ) {
                                                    (ms, tok, Some(tps)) if tok > 0 => crate::tf!(
                                                        "耗时 {} ms · 输出 {} tokens · {} t/s",
                                                        ms,
                                                        tok,
                                                        format!("{:.1}", tps)
                                                    ),
                                                    (ms, tok, _) if tok > 0 => crate::tf!(
                                                        "耗时 {} ms · 输出 {} tokens",
                                                        ms,
                                                        tok
                                                    ),
                                                    (ms, _, _) => crate::tf!("耗时 {} ms", ms),
                                                };
                                                ui.label(
                                                    egui::RichText::new(meta)
                                                        .size(10.5)
                                                        .color(th.text_muted),
                                                );
                                            }
                                        });
                                    },
                                );
                            }
                        }
                    }

                    // 实时流式生成中的预览卡片
                    if stream_here {
                        let (live_c, live_r) = if let Some(ref act) = self.chat_ui.streaming {
                            let g = act.buf.lock().unwrap_or_else(|e| e.into_inner());
                            (g.content.clone(), g.reasoning.clone())
                        } else {
                            (String::new(), String::new())
                        };
                        let avail_w = ui.available_width();
                        let card_w = (avail_w * 0.90).min(880.0).min(avail_w);
                        ui.allocate_ui_with_layout(
                            egui::vec2(card_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                theme::card(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(crate::tf!("{} 正在生成…", disp_name))
                                                    .size(12.0)
                                                    .strong()
                                                    .color(theme::readable_accent(theme::ACCENT, dark)),
                                            )
                                            .truncate(),
                                        );
                                    });
                                    if !live_r.trim().is_empty() {
                                        ui.add_space(4.0);
                                        egui::CollapsingHeader::new(i18n::t("思考过程"))
                                            .id_salt("chat_live_reasoning")
                                            .default_open(true)
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(live_r.trim())
                                                            .size(11.5)
                                                            .color(th.text_weak),
                                                    )
                                                    .wrap(),
                                                );
                                            });
                                    }
                                    ui.add_space(4.0);
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(if live_c.is_empty() {
                                                "…"
                                            } else {
                                                live_c.as_str()
                                            })
                                            .size(13.0),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                            },
                        );
                    }
                }
            });

        if let Some(txt) = copy_text_req {
            ctx.copy_text(txt);
            self.set_msg(i18n::t("已复制回复内容"), false);
        }
        if stop_stream {
            if let Some(ref st_act) = self.chat_ui.streaming {
                st_act.cancel.store(true, Ordering::SeqCst);
            }
        }
        if let Some(starter) = starter_prompt {
            if can_talk_target.is_some() {
                send_prompt = Some((starter, None));
            }
        }
        if regen_req && self.chat_ui.streaming.is_none() {
            if let (Some(target), Some(ref sid)) = (can_talk_target.clone(), self.chat_ui.active_session_id.clone()) {
                let valid_port = !script::normalize_port_token(&target.port).is_empty();
                let can_regen = valid_port
                    && self.chat_store.get(sid).is_some_and(|s| {
                        s.messages.len() >= 2
                            && s.messages.last().is_some_and(|m| m.role == ChatRole::Assistant)
                    });
                if can_regen {
                    if let Some(s) = self.chat_store.get_mut(sid) {
                        s.messages.pop();
                    }
                    let _ = self.chat_store.save();
                    self.spawn_chat_stream_for_session(ctx, sid, &target);
                } else if !valid_port {
                    self.set_msg(i18n::t("当前目标未配置有效端口"), true);
                }
            }
        }
        if let Some((prompt_txt, img_opt)) = send_prompt {
            if let Some(target) = can_talk_target {
                let mut image_ok = true;
                if let Some(ref img_p) = img_opt {
                    match std::fs::metadata(img_p) {
                        Ok(m) if !m.is_file() || m.len() == 0 => {
                            self.chat_ui.pending_image = img_opt.clone();
                            self.set_msg(i18n::t("所选图片无效或为空文件"), true);
                            image_ok = false;
                        }
                        Ok(m) if m.len() > 8 * 1024 * 1024 => {
                            self.chat_ui.pending_image = img_opt.clone();
                            self.set_msg(i18n::t("图片不能超过 8 MB"), true);
                            image_ok = false;
                        }
                        Ok(_) => {}
                        Err(e) => {
                            self.chat_ui.pending_image = img_opt.clone();
                            self.set_msg(crate::tf!("读取图片失败：{}", e), true);
                            image_ok = false;
                        }
                    }
                }
                if image_ok {
                    let sid = if let Some(ref existing) = self.chat_ui.active_session_id {
                        if let Some(s) = self
                            .chat_store
                            .get_mut(existing)
                            .filter(|s| s.model_key == target.model_key)
                        {
                            s.system_prompt = self.chat_ui.system_prompt_draft.clone();
                            s.thinking_effort = self.chat_ui.thinking_effort.clone();
                            existing.clone()
                        } else {
                            let id = self.chat_store.create_session(
                                &target.model_key,
                                &target.model_name,
                                &target.engine,
                                &self.chat_ui.system_prompt_draft,
                            );
                            if let Some(s) = self.chat_store.get_mut(&id) {
                                s.thinking_effort = self.chat_ui.thinking_effort.clone();
                            }
                            self.chat_ui.active_session_id = Some(id.clone());
                            id
                        }
                    } else {
                        let id = self.chat_store.create_session(
                            &target.model_key,
                            &target.model_name,
                            &target.engine,
                            &self.chat_ui.system_prompt_draft,
                        );
                        if let Some(s) = self.chat_store.get_mut(&id) {
                            s.thinking_effort = self.chat_ui.thinking_effort.clone();
                        }
                        self.chat_ui.active_session_id = Some(id.clone());
                        id
                    };
                    self.chat_ui.filter_model_key = Some(target.model_key.clone());
                    self.chat_ui.draft_model_key = Some(target.model_key.clone());
                    self.chat_ui.synced_model_key = Some(target.model_key.clone());
                    self.chat_ui.synced_session_id = Some(sid.clone());
                    let now_ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    self.chat_store.append_message(
                        &sid,
                        ChatMessage {
                            role: ChatRole::User,
                            content: prompt_txt,
                            image_path: img_opt
                                .map(|p| p.display().to_string())
                                .unwrap_or_default(),
                            created_at: now_ts,
                            ..Default::default()
                        },
                    );
                    if let Err(e) = self.chat_store.save() {
                        self.set_msg(crate::tf!("保存对话记录失败：{}", e), true);
                    }
                    self.chat_ui.input.clear();
                    self.spawn_chat_stream_for_session(ctx, &sid, &target);
                }
            }
        }
    }
}

fn ui_dark_ctx(ctx: &egui::Context) -> bool {
    theme::Theme::from_ctx(ctx).dark
}

fn draw_model_menu_row(
    ui: &mut egui::Ui,
    th: theme::Theme,
    selected: bool,
    dot_col: egui::Color32,
    name: &str,
    eng_tag: &str,
    count: usize,
) -> egui::Response {
    let w = ui.available_width().max(120.0);
    let h = 28.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let dark = th.dark;
    let (fill, stroke_c, fg) = if selected {
        (
            if dark {
                egui::Color32::from_rgba_unmultiplied(99, 102, 241, 42)
            } else {
                th.accent_soft
            },
            egui::Color32::from_rgba_unmultiplied(99, 102, 241, if dark { 110 } else { 90 }),
            theme::readable_accent(theme::ACCENT, dark),
        )
    } else if resp.hovered() {
        (th.hover, th.border, th.text)
    } else {
        (egui::Color32::TRANSPARENT, egui::Color32::TRANSPARENT, th.text)
    };
    let painter = ui.painter();
    if fill != egui::Color32::TRANSPARENT {
        painter.rect_filled(rect, egui::Rounding::same(7.0), fill);
    }
    if stroke_c != egui::Color32::TRANSPARENT {
        painter.rect_stroke(rect, egui::Rounding::same(7.0), egui::Stroke::new(1.0_f32, stroke_c));
    }

    let dot_pos = egui::pos2(rect.left() + 10.0, rect.center().y);
    painter.circle_filled(dot_pos, 3.5, dot_col);

    let count_str = count.to_string();
    let count_font = egui::FontId::monospace(10.5);
    let count_galley = painter.layout_no_wrap(count_str, count_font, th.text_muted);
    let mut right_edge = rect.right() - 8.0 - count_galley.size().x;
    painter.galley(
        egui::pos2(right_edge, rect.center().y - count_galley.size().y * 0.5),
        count_galley,
        th.text_muted,
    );

    if !eng_tag.is_empty() {
        let eng_font = egui::FontId::proportional(10.0);
        let eng_galley = painter.layout_no_wrap(eng_tag.to_string(), eng_font, th.text_weak);
        right_edge -= 6.0 + eng_galley.size().x;
        painter.galley(
            egui::pos2(right_edge, rect.center().y - eng_galley.size().y * 0.5),
            eng_galley,
            th.text_weak,
        );
    }

    let name_x = rect.left() + 20.0;
    let max_name_w = (right_edge - 6.0 - name_x).max(24.0);
    let name_font = egui::FontId::proportional(12.0);
    let name_galley = painter.layout_no_wrap(name.to_string(), name_font, fg);
    let name_clipped = name_galley.size().x > max_name_w;
    let clipped = painter.with_clip_rect(egui::Rect::from_min_max(
        egui::pos2(name_x, rect.top()),
        egui::pos2(name_x + max_name_w, rect.bottom()),
    ));
    clipped.galley(
        egui::pos2(name_x, rect.center().y - name_galley.size().y * 0.5),
        name_galley,
        fg,
    );

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if name_clipped {
        resp.on_hover_text(name)
    } else {
        resp
    }
}
