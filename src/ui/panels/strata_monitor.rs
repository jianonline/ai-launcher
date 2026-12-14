//! Strata 原生状态监控右侧可折叠面板（Phase 2：SSE 实时流 + 多实例切换 + 交互式悬浮检查）。
//!
//! 优先消费 `GET /v1/telemetry/stream`（SSE 实时推送），在 404/405/501 或断连冷却期间
//! 无缝回落到 1.5s HTTP `GET /v1/telemetry` 轮询与旧版 `/v1/status` 降级视图：
//! 1. 实例状态、多 Strata 实例切换、暂停/恢复与手动刷新
//! 2. 实时速率曲线（预填 / 解码 / 聚合输出吞吐，支持指针悬浮十字线查看精确采样值）
//! 3. 单槽位 KV 上下文占用与阶段进度条（悬浮查看 Prompt/Read/Generated 明细与 Request ID）
//! 4. 活跃/近期请求与按 `seq` 去重保留的脱敏活动事件流（支持点击复制 Request ID）

use crate::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_RATE_SAMPLES: usize = 60;
const MAX_ACTIVITY_EVENTS: usize = 32;
const AGG_MAX_INTERVAL_SECS: f64 = 30.0;
const SSE_UNSUPPORTED_COOLDOWN: Duration = Duration::from_secs(60);
const SSE_DISCONNECT_RETRY: Duration = Duration::from_secs(5);
const SSE_AUTH_RETRY: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StrataRateSample {
    pub(crate) prefill_tps: f32,
    pub(crate) answer_tps: f32,
    pub(crate) agg_tps: f32,
}

/// Strata 实时告警级别（Warn = 琥珀色警告，Crit = 红色严重告警）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StrataAlertSeverity {
    Warn,
    Crit,
}

/// 单条 Strata 告警条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StrataAlert {
    pub(crate) severity: StrataAlertSeverity,
    pub(crate) summary: String,
}

const SLOT_KV_WARN_PCT: f64 = 80.0;
const SLOT_KV_CRIT_PCT: f64 = 92.0;
const QUEUE_WAIT_WARN_S: f64 = 3.0;
const QUEUE_WAIT_CRIT_S: f64 = 10.0;

/// 提取单槽最高 KV 占用 token 数。
/// 优先用 `max_slot_held_tokens` 或 `slot_rows` 最大值；`held_tokens` 是全部槽位之和，
/// 仅在单槽（`slots <= 1`）且没有逐槽明细时作为回退，避免多槽求和误判为单槽超限。
pub(crate) fn single_slot_max_held_tokens(snap: &script::StrataSnapshot) -> Option<u64> {
    snap.max_slot_held_tokens
        .or_else(|| snap.slot_rows.iter().filter_map(|r| r.held_tokens).max())
        .or_else(|| {
            if snap.slots.unwrap_or(1) <= 1 {
                snap.held_tokens
            } else {
                None
            }
        })
}

/// 基于单次 `StrataSnapshot` 评估当前告警列表（按严重度降序：Crit 在前，Warn 在后）。
pub(crate) fn evaluate_strata_alerts(snap: &script::StrataSnapshot) -> Vec<StrataAlert> {
    let mut out = Vec::new();
    if snap.probe_status == script::StrataProbeStatus::AuthRequired {
        out.push(StrataAlert {
            severity: StrataAlertSeverity::Crit,
            summary: i18n::t("鉴权失败（401/403）").to_string(),
        });
        return out;
    }

    let state_low = snap.instance_state.trim().to_ascii_lowercase();
    let is_starting =
        state_low.contains("load") || state_low.contains("start") || state_low.contains("init");
    if snap.model_loaded == Some(false) && !is_starting {
        out.push(StrataAlert {
            severity: StrataAlertSeverity::Crit,
            summary: i18n::t("模型未加载").to_string(),
        });
    }

    let rej = snap.admission_rejected.unwrap_or(0);
    if rej > 0 {
        out.push(StrataAlert {
            severity: StrataAlertSeverity::Crit,
            summary: crate::tf!("准入拒绝 {} 次", rej),
        });
    }
    let tmo = snap.queue_timeouts.unwrap_or(0);
    if tmo > 0 {
        out.push(StrataAlert {
            severity: StrataAlertSeverity::Crit,
            summary: crate::tf!("排队超时 {} 次", tmo),
        });
    }

    let max_held = single_slot_max_held_tokens(snap);
    if let (Some(h), Some(c)) = (max_held, snap.context) {
        if c > 0 {
            let pct = (h as f64 / c as f64) * 100.0;
            if pct >= SLOT_KV_CRIT_PCT {
                out.push(StrataAlert {
                    severity: StrataAlertSeverity::Crit,
                    summary: crate::tf!("单槽 KV 临界 ({}%)", format!("{:.0}", pct)),
                });
            } else if pct >= SLOT_KV_WARN_PCT {
                out.push(StrataAlert {
                    severity: StrataAlertSeverity::Warn,
                    summary: crate::tf!("单槽 KV 偏高 ({}%)", format!("{:.0}", pct)),
                });
            }
        }
    }

    let oldest_q = snap.oldest_queue_s.filter(|x| x.is_finite() && *x > 0.0);
    let q_count = snap.queued.or(snap.waiting).unwrap_or(0);
    if let Some(old) = oldest_q {
        if old >= QUEUE_WAIT_CRIT_S {
            out.push(StrataAlert {
                severity: StrataAlertSeverity::Crit,
                summary: crate::tf!("排队积压严重 ({}s)", format!("{:.1}", old)),
            });
        } else if old >= QUEUE_WAIT_WARN_S {
            out.push(StrataAlert {
                severity: StrataAlertSeverity::Warn,
                summary: crate::tf!("排队等待较久 ({}s)", format!("{:.1}", old)),
            });
        } else if q_count > 0 {
            out.push(StrataAlert {
                severity: StrataAlertSeverity::Warn,
                summary: crate::tf!("{} 个请求排队中", q_count),
            });
        }
    } else if q_count > 0 {
        out.push(StrataAlert {
            severity: StrataAlertSeverity::Warn,
            summary: crate::tf!("{} 个请求排队中", q_count),
        });
    }

    if state_low == "draining" {
        out.push(StrataAlert {
            severity: StrataAlertSeverity::Warn,
            summary: i18n::t("实例排空中 (draining)").to_string(),
        });
    }

    if let (Some(eff), Some(req)) = (snap.slots, snap.slots_requested) {
        if req > 0 && eff < req {
            out.push(StrataAlert {
                severity: StrataAlertSeverity::Warn,
                summary: crate::tf!("槽位降级 ({}/{})", eff, req),
            });
        }
    }

    if let (Some(res), Some(lim)) = (snap.admission_reserved, snap.admission_limit) {
        if lim > 0 && res >= lim {
            out.push(StrataAlert {
                severity: StrataAlertSeverity::Warn,
                summary: crate::tf!("准入配额已满 ({}/{})", res, lim),
            });
        }
    }

    let dsc = snap.client_disconnect_cancels.unwrap_or(0);
    if dsc > 0 {
        out.push(StrataAlert {
            severity: StrataAlertSeverity::Warn,
            summary: crate::tf!("客户端断连取消 {} 次", dsc),
        });
    }

    out.sort_by_key(|a| std::cmp::Reverse(a.severity));
    out
}

pub(crate) fn highest_strata_alert(alerts: &[StrataAlert]) -> Option<StrataAlertSeverity> {
    alerts.iter().map(|a| a.severity).max()
}

/// 后台 `/v1/telemetry/stream` SSE 实时流生命周期句柄（零依赖，可随时取消与无缝回落轮询）。
pub(crate) struct StrataStreamHandle {
    active_key: Option<String>,
    active_port: String,
    stop_flag: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    seq: Arc<AtomicU64>,
    thread_done: Arc<AtomicBool>,
    stop_reason: Arc<Mutex<Option<script::StrataStreamStop>>>,
    unsupported_keys: HashMap<String, Instant>,
    retry_after: Option<(String, Instant)>,
}

impl Default for StrataStreamHandle {
    fn default() -> Self {
        Self {
            active_key: None,
            active_port: String::new(),
            stop_flag: Arc::new(AtomicBool::new(false)),
            connected: Arc::new(AtomicBool::new(false)),
            seq: Arc::new(AtomicU64::new(0)),
            thread_done: Arc::new(AtomicBool::new(true)),
            stop_reason: Arc::new(Mutex::new(None)),
            unsupported_keys: HashMap::new(),
            retry_after: None,
        }
    }
}

impl StrataStreamHandle {
    /// 立即通知当前后台 SSE 线程停止（线程在最多 1.5s 读超时内退出）。
    pub(crate) fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.connected.store(false, Ordering::Relaxed);
        self.active_key = None;
        self.active_port.clear();
    }

    pub(crate) fn is_connected_for(&self, key: &str) -> bool {
        self.active_key.as_deref() == Some(key)
            && !self.thread_done.load(Ordering::Acquire)
            && self.connected.load(Ordering::Relaxed)
    }

    pub(crate) fn seq(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    fn is_unsupported(&self, key: &str) -> bool {
        self.unsupported_keys
            .get(key)
            .is_some_and(|t| t.elapsed() < SSE_UNSUPPORTED_COOLDOWN)
    }

    /// 手动刷新时清除退避与不支持标记，立即重连 SSE。
    pub(crate) fn force_reconnect(&mut self, key: &str) {
        self.stop();
        self.unsupported_keys.remove(key);
        if self.retry_after.as_ref().is_some_and(|(k, _)| k == key) {
            self.retry_after = None;
        }
    }

    /// 确保目标 Strata 实例的 SSE 后台流处于运行状态；若不支持或处于退避窗口则直接返回，
    /// 由调用方无缝回落到 1.5s HTTP 轮询。
    pub(crate) fn ensure_running(
        &mut self,
        ctx: &egui::Context,
        target: &StrataMonitorTarget,
        cache: &Arc<Mutex<Option<(String, script::StrataSnapshot)>>>,
        fails: &Arc<AtomicU32>,
    ) {
        let key = target.cache_key();
        let port = script::normalize_port_token(target.port());
        if port.is_empty() {
            self.stop();
            return;
        }

        // 先回收已退出的旧线程状态
        if self.active_key.is_some() && self.thread_done.load(Ordering::Acquire) {
            let old_key = self.active_key.take().unwrap_or_default();
            self.active_port.clear();
            self.connected.store(false, Ordering::Relaxed);
            let reason_opt = self.stop_reason.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(reason) = reason_opt {
                match reason {
                    script::StrataStreamStop::Unsupported => {
                        if self.unsupported_keys.len() > 64 {
                            self.unsupported_keys
                                .retain(|_, t| t.elapsed() < SSE_UNSUPPORTED_COOLDOWN);
                        }
                        self.unsupported_keys.insert(old_key, Instant::now());
                    }
                    script::StrataStreamStop::AuthRequired => {
                        self.retry_after = Some((old_key.clone(), Instant::now() + SSE_AUTH_RETRY));
                        if old_key == key {
                            let mut cg = cache.lock().unwrap_or_else(|e| e.into_inner());
                            *cg = Some((
                                old_key,
                                script::StrataSnapshot {
                                    probe_status: script::StrataProbeStatus::AuthRequired,
                                    ..Default::default()
                                },
                            ));
                        }
                    }
                    script::StrataStreamStop::Disconnected => {
                        self.retry_after =
                            Some((old_key, Instant::now() + SSE_DISCONNECT_RETRY));
                    }
                    script::StrataStreamStop::Cancelled => {}
                }
            }
        }

        // 已经在拉取同一目标且线程存活
        if self.active_key.as_deref() == Some(key.as_str())
            && self.active_port == port
            && !self.thread_done.load(Ordering::Acquire)
        {
            return;
        }

        // 切换了目标或端口，先停掉旧流
        if self.active_key.is_some() {
            self.stop();
        }

        if self.is_unsupported(&key) {
            return;
        }
        if let Some((rk, until)) = &self.retry_after {
            if rk == &key && Instant::now() < *until {
                return;
            }
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let connected = Arc::new(AtomicBool::new(false));
        let thread_done = Arc::new(AtomicBool::new(false));
        let stop_reason = Arc::new(Mutex::new(None));
        // 为每条新流分配独立但单调递增起点的 seq，防止旧线程尾包污染新流的 seq
        let seq = Arc::new(AtomicU64::new(self.seq.load(Ordering::Acquire)));

        self.active_key = Some(key.clone());
        self.active_port = port.clone();
        self.stop_flag = stop_flag.clone();
        self.connected = connected.clone();
        self.seq = seq.clone();
        self.thread_done = thread_done.clone();
        self.stop_reason = stop_reason.clone();

        enum KeySource {
            Script(Box<ModelScript>),
            Preset {
                cache_id: String,
                preset: String,
                no_api_key: bool,
            },
        }
        let key_source = match target {
            StrataMonitorTarget::Script(s) => KeySource::Script(s.clone()),
            StrataMonitorTarget::Model { model, .. } => KeySource::Preset {
                cache_id: key.clone(),
                preset: script::strata_model_preset(model),
                no_api_key: model.params.no_api_key,
            },
        };
        let cache_clone = cache.clone();
        let fails_clone = fails.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let bearer = match key_source {
                KeySource::Script(ref s) => {
                    script::resolve_strata_telemetry_key_for_script(s, false)
                }
                KeySource::Preset {
                    ref cache_id,
                    ref preset,
                    no_api_key,
                } => {
                    if no_api_key && script::global_strata_api_key().trim().is_empty() {
                        None
                    } else {
                        script::resolve_strata_telemetry_key_for_preset(&port, cache_id, preset, false)
                    }
                }
            };
            let mut handle_snap = |snap: script::StrataSnapshot| {
                if stop_flag.load(Ordering::Relaxed) {
                    return;
                }
                connected.store(true, Ordering::Relaxed);
                fails_clone.store(0, Ordering::Relaxed);
                *cache_clone.lock().unwrap_or_else(|e| e.into_inner()) = Some((key.clone(), snap));
                seq.fetch_add(1, Ordering::Release);
                ctx_clone.request_repaint();
            };
            let mut reason = script::stream_strata_telemetry(
                &port,
                bearer.as_deref(),
                &stop_flag,
                &mut handle_snap,
            );
            if reason == script::StrataStreamStop::AuthRequired
                && !stop_flag.load(Ordering::Relaxed)
            {
                let fresh = match key_source {
                    KeySource::Script(ref s) => {
                        script::resolve_strata_telemetry_key_for_script(s, true)
                    }
                    KeySource::Preset {
                        ref cache_id,
                        ref preset,
                        no_api_key,
                    } => {
                        if no_api_key && script::global_strata_api_key().trim().is_empty() {
                            None
                        } else {
                            script::resolve_strata_telemetry_key_for_preset(
                                &port, cache_id, preset, true,
                            )
                        }
                    }
                };
                if fresh != bearer && !stop_flag.load(Ordering::Relaxed) {
                    reason = script::stream_strata_telemetry(
                        &port,
                        fresh.as_deref(),
                        &stop_flag,
                        &mut handle_snap,
                    );
                }
            }
            connected.store(false, Ordering::Relaxed);
            *stop_reason.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason);
            thread_done.store(true, Ordering::Release);
            ctx_clone.request_repaint();
        });
    }
}

/// Strata 右侧监控面板的本地时序缓冲、聚合吞吐计数器与 `seq` 去重事件环缓冲。
#[derive(Clone, Debug, Default)]
pub(crate) struct StrataMonitorHistory {
    target_key: String,
    instance_id: String,
    last_probe_at: Option<Instant>,
    last_stream_seq: u64,
    last_counter: Option<(u64, Instant)>,
    pub(crate) last_agg_tps: Option<f64>,
    samples: VecDeque<StrataRateSample>,
    last_event_seq: u64,
    pub(crate) merged_events: VecDeque<script::StrataActivityEvent>,
}

impl StrataMonitorHistory {
    pub(crate) fn clear(&mut self) {
        self.instance_id.clear();
        self.last_probe_at = None;
        self.last_stream_seq = 0;
        self.last_counter = None;
        self.last_agg_tps = None;
        self.samples.clear();
        self.last_event_seq = 0;
        self.merged_events.clear();
    }

    /// 按一次新的 `/v1/telemetry`（轮询或 SSE）采样推进历史缓冲。
    /// - 切换目标或 `instance.id` 变更（服务重启）时自动重置历史与单调计数器基线；
    /// - SSE 按 `stream_seq` 去重，轮询按 `probe_at` 去重，避免 60fps 帧循环重复压入相同样本；
    /// - 两次采样间隔 > 30s 或计数器回落时放弃计算聚合吞吐差值；
    /// - `activity_events` 按 `seq` 去重并保留最近 32 条，避免某一帧无新事件时画面闪烁。
    pub(crate) fn ingest(
        &mut self,
        target_key: &str,
        probe_at: Option<Instant>,
        stream_seq: Option<u64>,
        snap: &script::StrataSnapshot,
        now: Instant,
    ) {
        if self.target_key != target_key {
            self.target_key = target_key.to_string();
            self.clear();
        }
        if !snap.instance_id.is_empty()
            && !self.instance_id.is_empty()
            && self.instance_id != snap.instance_id
        {
            self.clear();
        }
        if !snap.instance_id.is_empty() {
            self.instance_id = snap.instance_id.clone();
        }

        if let Some(sseq) = stream_seq.filter(|&v| v > 0) {
            if self.last_stream_seq == sseq {
                return;
            }
            self.last_stream_seq = sseq;
        } else if let Some(pat) = probe_at {
            if self.last_probe_at == Some(pat) {
                return;
            }
            self.last_probe_at = Some(pat);
        } else if self
            .last_probe_at
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(900))
        {
            return;
        } else {
            self.last_probe_at = Some(now);
        }

        // 计算基于单调服务器计数器的聚合输出吞吐（output_tokens_server_counter）；
        // 若突发 SSE 帧间隔过短（<= 50ms）且计数器未回落，保留旧基线与上一次有效速率，避免持续归零
        let mut agg_tps: Option<f64> = None;
        if let Some(counter) = snap.output_tokens_server_counter {
            if let Some((prev_cnt, prev_at)) = self.last_counter {
                let dt = now.saturating_duration_since(prev_at).as_secs_f64();
                if counter < prev_cnt {
                    self.last_counter = Some((counter, now));
                } else if dt <= 0.05 {
                    agg_tps = self.last_agg_tps;
                } else if dt <= AGG_MAX_INTERVAL_SECS {
                    let delta = counter.saturating_sub(prev_cnt);
                    agg_tps = Some(delta as f64 / dt);
                    self.last_counter = Some((counter, now));
                } else {
                    self.last_counter = Some((counter, now));
                }
            } else {
                self.last_counter = Some((counter, now));
            }
        }
        self.last_agg_tps = agg_tps;

        let sample = StrataRateSample {
            prefill_tps: snap
                .prefill_tok_s
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v as f32)
                .unwrap_or(0.0),
            answer_tps: snap
                .answer_tok_s
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v as f32)
                .unwrap_or(0.0),
            agg_tps: agg_tps
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v as f32)
                .unwrap_or(0.0),
        };
        if self.samples.len() >= MAX_RATE_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);

        // 按 seq 合并脱敏活动事件流（先按 seq 升序排列，兼容服务端降序推送，保留最近 MAX_ACTIVITY_EVENTS 条）
        if !snap.activity_events.is_empty() {
            let has_seq = snap.activity_events.iter().any(|e| e.seq > 0);
            if has_seq {
                let mut newer: Vec<&script::StrataActivityEvent> = snap
                    .activity_events
                    .iter()
                    .filter(|ev| ev.seq > self.last_event_seq)
                    .collect();
                newer.sort_by_key(|ev| ev.seq);
                for ev in newer {
                    if ev.seq > self.last_event_seq {
                        self.last_event_seq = ev.seq;
                        if self.merged_events.len() >= MAX_ACTIVITY_EVENTS {
                            self.merged_events.pop_front();
                        }
                        self.merged_events.push_back(ev.clone());
                    }
                }
            } else {
                self.merged_events.clear();
                let skip = snap.activity_events.len().saturating_sub(MAX_ACTIVITY_EVENTS);
                for ev in snap.activity_events.iter().skip(skip) {
                    self.merged_events.push_back(ev.clone());
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.samples.len()
    }
}

pub(crate) enum StrataMonitorTarget {
    Script(Box<ModelScript>),
    Model {
        model: Box<LlamaModel>,
        running: bool,
        loading: bool,
        port: String,
    },
}

impl StrataMonitorTarget {
    pub(crate) fn cache_key(&self) -> String {
        match self {
            StrataMonitorTarget::Script(s) => script::script_key(s),
            StrataMonitorTarget::Model { model, .. } => format!("m:{}", model.name),
        }
    }

    pub(crate) fn title(&self) -> String {
        match self {
            StrataMonitorTarget::Script(s) => s.name.clone(),
            StrataMonitorTarget::Model { model, .. } => model.name.clone(),
        }
    }

    pub(crate) fn port(&self) -> &str {
        match self {
            StrataMonitorTarget::Script(s) => s.port.as_str(),
            StrataMonitorTarget::Model { port, .. } => port.as_str(),
        }
    }

    pub(crate) fn running(&self) -> bool {
        match self {
            StrataMonitorTarget::Script(s) => s.running,
            StrataMonitorTarget::Model { running, .. } => *running,
        }
    }

    pub(crate) fn loading(&self) -> bool {
        match self {
            StrataMonitorTarget::Script(s) => s.loading,
            StrataMonitorTarget::Model { loading, .. } => *loading,
        }
    }
}

fn fmt_ctx_compact(v: u64) -> String {
    if v >= 1024 && v.is_multiple_of(1024) {
        format!("{}K", v / 1024)
    } else if v >= 1000 {
        format!("{:.1}K", v as f64 / 1000.0)
    } else {
        v.to_string()
    }
}

fn fmt_opt_tps(v: Option<f64>) -> String {
    match v.filter(|x| x.is_finite() && *x >= 0.0) {
        Some(x) => format!("{:.1}", x),
        None => "--".to_string(),
    }
}

fn fmt_opt_u64(v: Option<u64>) -> String {
    match v {
        Some(x) => x.to_string(),
        None => "--".to_string(),
    }
}

fn short_ts(raw: &str) -> &str {
    let s = raw.trim();
    if let Some(t_pos) = s.find('T') {
        let rest = &s[t_pos + 1..];
        return rest.get(..8).unwrap_or(rest);
    }
    if let Some(sp) = s.find(' ') {
        let rest = &s[sp + 1..];
        return rest.get(..8).unwrap_or(rest);
    }
    s.get(..8).unwrap_or(s)
}

fn short_req_id(raw: &str) -> String {
    let s = raw.trim();
    if s.chars().count() <= 10 {
        s.to_string()
    } else {
        s.chars().take(10).collect()
    }
}

fn slot_state_style(state: &str) -> (&'static str, egui::Color32) {
    let low = state.trim().to_ascii_lowercase();
    if low.contains("decode") || low.contains("gen") || low.contains("answer") {
        ("decode", egui::Color32::from_rgb(52, 211, 153))
    } else if low.contains("read") || low.contains("prefill") || low.contains("prompt") {
        ("read", egui::Color32::from_rgb(96, 165, 250))
    } else if low.is_empty() || low.contains("idle") || low.contains("free") {
        ("idle", egui::Color32::from_rgb(148, 155, 168))
    } else {
        ("busy", theme::WARN)
    }
}

fn draw_rate_chart(ui: &mut egui::Ui, th: theme::Theme, hist: &StrataMonitorHistory) {
    let col_prefill = egui::Color32::from_rgb(96, 165, 250);
    let col_answer = egui::Color32::from_rgb(52, 211, 153);
    let col_agg = egui::Color32::from_rgb(192, 132, 252);

    let desired_w = ui.available_width().max(180.0);
    let desired_h = 68.0;
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(desired_w, desired_h), egui::Sense::hover());
    let painter = ui.painter_at(rect);

    let bg = if th.dark {
        egui::Color32::from_rgb(20, 22, 28)
    } else {
        egui::Color32::from_rgb(245, 247, 250)
    };
    let grid = if th.dark {
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18)
    } else {
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 18)
    };
    painter.rect_filled(rect, egui::Rounding::same(6.0), bg);
    for frac in [0.25f32, 0.5, 0.75] {
        let y = rect.top() + rect.height() * frac;
        painter.line_segment(
            [
                egui::pos2(rect.left() + 4.0, y),
                egui::pos2(rect.right() - 4.0, y),
            ],
            egui::Stroke::new(1.0_f32, grid),
        );
    }

    if hist.samples.len() < 2 {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            i18n::t("等待采样…"),
            egui::FontId::proportional(11.0),
            th.text_weak,
        );
        return;
    }

    let peak_answer = hist
        .samples
        .iter()
        .map(|s| s.answer_tps.max(s.agg_tps))
        .fold(0.0f32, f32::max);
    let peak_prefill = hist
        .samples
        .iter()
        .map(|s| s.prefill_tps)
        .fold(0.0f32, f32::max);

    let inner = rect.shrink2(egui::vec2(6.0, 6.0));
    let n = hist.samples.len();
    let step_x = inner.width() / (MAX_RATE_SAMPLES.saturating_sub(1).max(1) as f32);
    let x_offset = MAX_RATE_SAMPLES.saturating_sub(n) as f32;

    let to_points = |extractor: fn(&StrataRateSample) -> f32, max_v: f32| -> Vec<egui::Pos2> {
        hist.samples
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let x = inner.left() + (x_offset + i as f32) * step_x;
                let norm = (extractor(s) / max_v).clamp(0.0, 1.0);
                let y = inner.bottom() - norm * inner.height();
                egui::pos2(x, y)
            })
            .collect()
    };

    if peak_prefill > 0.0 {
        let pts = to_points(|s| s.prefill_tps, (peak_prefill * 1.15).max(10.0));
        painter.add(egui::Shape::line(pts, egui::Stroke::new(1.4_f32, col_prefill)));
    }
    if peak_answer > 0.0 {
        let scale = (peak_answer * 1.15).max(10.0);
        if hist.samples.iter().any(|s| s.agg_tps > 0.0) {
            let pts_agg = to_points(|s| s.agg_tps, scale);
            painter.add(egui::Shape::line(pts_agg, egui::Stroke::new(1.4_f32, col_agg)));
        }
        let pts_ans = to_points(|s| s.answer_tps, scale);
        painter.add(egui::Shape::line(pts_ans, egui::Stroke::new(1.8_f32, col_answer)));
    }

    // 指针悬浮十字线与精确采样值提示
    if let Some(pos) = resp.hover_pos() {
        let rel_slot = ((pos.x - inner.left()) / step_x).round() - x_offset;
        let idx = (rel_slot.clamp(0.0, (n - 1) as f32)) as usize;
        if let Some(sample) = hist.samples.get(idx) {
            let cx = inner.left() + (x_offset + idx as f32) * step_x;
            painter.line_segment(
                [egui::pos2(cx, inner.top()), egui::pos2(cx, inner.bottom())],
                egui::Stroke::new(
                    1.0_f32,
                    egui::Color32::from_rgba_unmultiplied(180, 190, 210, 120),
                ),
            );
            resp.on_hover_ui(|ui| {
                ui.label(
                    egui::RichText::new(crate::tf!("采样点 #{} / {}", idx + 1, n))
                        .size(10.5)
                        .color(th.text_weak),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {:.1} t/s",
                        i18n::t("预填"),
                        sample.prefill_tps
                    ))
                    .size(11.0)
                    .color(col_prefill),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {:.1} t/s",
                        i18n::t("解码"),
                        sample.answer_tps
                    ))
                    .size(11.0)
                    .color(col_answer),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {:.1} t/s",
                        i18n::t("聚合"),
                        sample.agg_tps
                    ))
                    .size(11.0)
                    .color(col_agg),
                );
            });
        }
    }
}

fn draw_kv_bar(
    ui: &mut egui::Ui,
    th: theme::Theme,
    frac: f32,
    color: egui::Color32,
) -> egui::Response {
    let w = ui.available_width().max(60.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 6.0), egui::Sense::hover());
    let bg = if th.dark {
        egui::Color32::from_rgb(42, 46, 56)
    } else {
        egui::Color32::from_rgb(230, 234, 242)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, egui::Rounding::same(3.0), bg);
    let fill_w = (rect.width() * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 2.0 } else { 0.0 });
    if fill_w > 0.0 {
        let fill_rect = egui::Rect::from_min_size(rect.min, egui::vec2(fill_w, rect.height()));
        painter.rect_filled(fill_rect, egui::Rounding::same(3.0), color);
    }
    resp
}

impl App {
    /// 收集当前全部可监控的 Strata 目标（当前选中的 Strata 项 + 全部运行/加载中的 Strata 实例），按 `cache_key` 去重。
    pub(crate) fn all_strata_monitor_targets(&self) -> Vec<StrataMonitorTarget> {
        let mut out: Vec<StrataMonitorTarget> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        let mut push_unique = |t: StrataMonitorTarget| {
            let k = t.cache_key();
            if seen.insert(k) {
                out.push(t);
            }
        };

        if let Some(s) = self.selected_script() {
            if s.kind == ScriptKind::Strata {
                push_unique(StrataMonitorTarget::Script(Box::new(s)));
            }
        }
        if let Some(m) = self.selected_model() {
            if script::resolve_engine(&m) == "strata" {
                let (running, loading, port) = self.model_state(&m);
                push_unique(StrataMonitorTarget::Model {
                    model: Box::new(m),
                    running,
                    loading,
                    port,
                });
            }
        }
        for s in &self.scripts {
            if s.kind == ScriptKind::Strata && (s.running || s.loading) {
                push_unique(StrataMonitorTarget::Script(Box::new(s.clone())));
            }
        }
        for m in &self.model_store.models {
            if script::resolve_engine(m) == "strata" {
                let (running, loading, port) = self.model_state(m);
                if running || loading {
                    push_unique(StrataMonitorTarget::Model {
                        model: Box::new(m.clone()),
                        running,
                        loading,
                        port,
                    });
                }
            }
        }
        out
    }

    /// 解析当前应由右侧 Strata 监控面板跟踪的目标：
    /// 若用户通过多实例下拉框固定了某实例且该实例仍在列表中则优先它，否则取首个默认目标。
    pub(crate) fn active_strata_monitor_target(&self) -> Option<StrataMonitorTarget> {
        let mut targets = self.all_strata_monitor_targets();
        if targets.is_empty() {
            return None;
        }
        if let Some(ref pinned) = self.strata_monitor_pinned_key {
            if let Some(pos) = targets.iter().position(|t| t.cache_key() == *pinned) {
                return Some(targets.swap_remove(pos));
            }
        }
        Some(targets.remove(0))
    }

    /// 查询指定 Strata 目标在缓存快照中的最高告警级别（供顶栏开关徽标与状态高亮复用）。
    pub(crate) fn strata_target_alert_severity(
        &self,
        target_key: &str,
    ) -> Option<StrataAlertSeverity> {
        let g = self.strata_cache.lock().unwrap_or_else(|e| e.into_inner());
        let snap = match g.as_ref() {
            Some((k, v)) if k == target_key => v.clone(),
            _ => return None,
        };
        drop(g);
        let alerts = evaluate_strata_alerts(&snap);
        highest_strata_alert(&alerts)
    }

    /// 右侧可折叠 Strata 原生状态监控面板（必须在 `CentralPanel` 之前调用）。
    pub(super) fn draw_strata_monitor_panel(&mut self, ctx: &egui::Context, th: theme::Theme) {
        let targets = self.all_strata_monitor_targets();
        if targets.is_empty() {
            self.strata_monitor_pinned_key = None;
            self.strata_stream.stop();
            return;
        }
        // 清理已消失目标的陈旧固定键，避免后续同名实例重启时意外抢焦点
        if self
            .strata_monitor_pinned_key
            .as_deref()
            .is_some_and(|pk| !targets.iter().any(|t| t.cache_key() == pk))
        {
            self.strata_monitor_pinned_key = None;
        }
        // 窄窗口自动隐藏，保留顶栏开关，避免挤压主操作区
        if !self.strata_monitor_open || ctx.screen_rect().width() < 920.0 {
            self.strata_stream.stop();
            return;
        }

        let target_idx = self
            .strata_monitor_pinned_key
            .as_deref()
            .and_then(|pk| targets.iter().position(|t| t.cache_key() == pk))
            .unwrap_or(0);
        let target = &targets[target_idx];

        let target_key = target.cache_key();
        let running = target.running();
        let loading = target.loading();

        if running && !self.strata_monitor_paused {
            self.strata_stream
                .ensure_running(ctx, target, &self.strata_cache, &self.strata_probe_fails);
            if !self.strata_stream.is_connected_for(&target_key) {
                match target {
                    StrataMonitorTarget::Script(s) => self.spawn_strata_probe(ctx, s),
                    StrataMonitorTarget::Model { model, port, .. } => {
                        self.spawn_strata_model_probe(ctx, model, port);
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(1500));
            }
        } else {
            self.strata_stream.stop();
        }

        let sse_live = !self.strata_monitor_paused && self.strata_stream.is_connected_for(&target_key);

        let snap_opt: Option<script::StrataSnapshot> = {
            let g = self.strata_cache.lock().unwrap_or_else(|e| e.into_inner());
            match g.as_ref() {
                Some((k, v)) if k == &target_key => Some(v.clone()),
                _ => None,
            }
        };

        if running && !self.strata_monitor_paused {
            if let Some(ref snap) = snap_opt {
                if snap.probe_status != script::StrataProbeStatus::AuthRequired {
                    let probe_at = self
                        .strata_probe_at
                        .as_ref()
                        .filter(|(k, _)| k == &target_key)
                        .map(|(_, t)| *t);
                    let stream_seq = if sse_live {
                        Some(self.strata_stream.seq())
                    } else {
                        None
                    };
                    self.strata_monitor_history.ingest(
                        &target_key,
                        probe_at,
                        stream_seq,
                        snap,
                        Instant::now(),
                    );
                }
            }
        }

        let mut close_clicked = false;
        let mut toggle_pause = false;
        let mut force_refresh = false;
        let mut new_pinned_key: Option<String> = None;
        let mut copied_req_id: Option<String> = None;

        egui::SidePanel::right("strata_monitor")
            .resizable(true)
            .default_width(304.0)
            .width_range(250.0..=440.0)
            .frame(
                egui::Frame::none()
                    .fill(th.bg)
                    .stroke(egui::Stroke::new(1.0_f32, th.border))
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0)),
            )
            .show(ctx, |ui| {
                // 顶头标题 + 控制按钮（折叠 / 手动刷新 / 暂停 / 状态标签）
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(i18n::t("Strata 原生监控"))
                            .size(13.5)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("▸")
                            .on_hover_text(i18n::t("折叠右侧监控面板"))
                            .clicked()
                        {
                            close_clicked = true;
                        }
                        if running {
                            if ui
                                .small_button("↻")
                                .on_hover_text(i18n::t("立即刷新 / 重连 SSE 实时流"))
                                .clicked()
                            {
                                force_refresh = true;
                            }
                            let pause_lbl = if self.strata_monitor_paused { "▶" } else { "⏸" };
                            let pause_tip = if self.strata_monitor_paused {
                                i18n::t("恢复实时采样")
                            } else {
                                i18n::t("暂停实时采样")
                            };
                            if ui.small_button(pause_lbl).on_hover_text(pause_tip).clicked() {
                                toggle_pause = true;
                            }
                        }
                        let (dot_col, st_txt) = if !running && !loading {
                            (theme::IDLE, i18n::t("已停止"))
                        } else if loading && !running {
                            (theme::WARN, i18n::t("加载中"))
                        } else if self.strata_monitor_paused {
                            (theme::IDLE, i18n::t("已暂停"))
                        } else if sse_live {
                            (theme::OK, i18n::t("SSE 实时"))
                        } else if let Some(ref snap) = snap_opt {
                            match snap.probe_status {
                                script::StrataProbeStatus::AuthRequired => {
                                    (theme::ERR, i18n::t("需鉴权"))
                                }
                                script::StrataProbeStatus::LegacyStatus => {
                                    (theme::WARN, i18n::t("旧版降级"))
                                }
                                script::StrataProbeStatus::Ok => {
                                    if snap.instance_state.eq_ignore_ascii_case("draining") {
                                        (theme::WARN, "draining")
                                    } else {
                                        (theme::OK, "ready")
                                    }
                                }
                            }
                        } else {
                            (theme::WARN, i18n::t("连接中"))
                        };
                        theme::chip(ui, st_txt, dot_col);
                    });
                });

                // 目标实例展示 / 多 Strata 实例切换下拉框
                if targets.len() > 1 {
                    ui.add_space(2.0);
                    let cur_label = format!("{} :{}", target.title(), target.port());
                    egui::ComboBox::from_id_salt("strata_mon_target_sel")
                        .width(ui.available_width())
                        .selected_text(egui::RichText::new(cur_label).size(11.5))
                        .show_ui(ui, |ui| {
                            for item in &targets {
                                let k = item.cache_key();
                                let dot = if item.running() {
                                    "●"
                                } else if item.loading() {
                                    "◐"
                                } else {
                                    "○"
                                };
                                let txt = format!("{} {} :{}", dot, item.title(), item.port());
                                if ui.selectable_label(k == target_key, txt).clicked() {
                                    new_pinned_key = Some(k);
                                }
                            }
                        });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(target.title())
                                .size(11.5)
                                .color(th.text),
                        );
                        ui.label(
                            egui::RichText::new(format!(":{}", target.port()))
                                .size(11.0)
                                .monospace()
                                .color(th.text_weak),
                        );
                    });
                }
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                egui::ScrollArea::vertical()
                    .id_salt("strata_monitor_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if !running && !loading {
                            ui.add_space(16.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new(i18n::t("Strata 服务未运行"))
                                        .size(12.5)
                                        .color(th.text_weak),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(i18n::t(
                                        "启动后自动通过 /v1/telemetry/stream 与 /v1/telemetry 采集实时槽位、速率与请求事件流",
                                    ))
                                    .size(11.0)
                                    .color(th.text_weak),
                                );
                            });
                            return;
                        }

                        let Some(snap) = snap_opt else {
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    egui::RichText::new(if loading {
                                        i18n::t("等待 Strata 加载完成并开放 /v1/telemetry…")
                                    } else {
                                        i18n::t("正在连接 /v1/telemetry…")
                                    })
                                    .size(11.5)
                                    .color(th.text_weak),
                                );
                            });
                            return;
                        };

                        if snap.probe_status == script::StrataProbeStatus::AuthRequired {
                            egui::Frame::none()
                                .fill(if th.dark {
                                    egui::Color32::from_rgb(56, 24, 24)
                                } else {
                                    egui::Color32::from_rgb(254, 226, 226)
                                })
                                .stroke(egui::Stroke::new(1.0_f32, theme::ERR))
                                .rounding(8.0)
                                .inner_margin(egui::Margin::same(10.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(i18n::t("⚠ /v1/telemetry 返回 401/403"))
                                            .size(12.0)
                                            .strong()
                                            .color(theme::ERR),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new(i18n::t(
                                            "请在「设置 → 引擎」填写全局 Strata API Key，或配置 STRATA_TELEMETRY_KEY 环境变量。",
                                        ))
                                        .size(11.0)
                                        .color(th.text),
                                    );
                                });
                            return;
                        }

                        if snap.probe_status == script::StrataProbeStatus::LegacyStatus {
                            ui.label(
                                egui::RichText::new(i18n::t(
                                    "当前 Strata 版本不支持 /v1/telemetry，已降级到 /v1/status 基础视图",
                                ))
                                .size(11.0)
                                .color(theme::WARN),
                            );
                            ui.add_space(4.0);
                        }

                        let alerts = evaluate_strata_alerts(&snap);
                        if let Some(top_sev) = highest_strata_alert(&alerts) {
                            let (banner_col, banner_bg, title_txt) = match top_sev {
                                StrataAlertSeverity::Crit => (
                                    theme::ERR,
                                    if th.dark {
                                        egui::Color32::from_rgb(56, 22, 24)
                                    } else {
                                        egui::Color32::from_rgb(254, 226, 226)
                                    },
                                    crate::tf!("⚠ 严重告警 ({})", alerts.len()),
                                ),
                                StrataAlertSeverity::Warn => (
                                    theme::WARN,
                                    if th.dark {
                                        egui::Color32::from_rgb(54, 40, 18)
                                    } else {
                                        egui::Color32::from_rgb(254, 243, 199)
                                    },
                                    crate::tf!("⚠ 运行告警 ({})", alerts.len()),
                                ),
                            };
                            egui::Frame::none()
                                .fill(banner_bg)
                                .stroke(egui::Stroke::new(1.0_f32, banner_col))
                                .rounding(8.0)
                                .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(title_txt)
                                            .size(11.5)
                                            .strong()
                                            .color(banner_col),
                                    );
                                    for al in &alerts {
                                        let col = match al.severity {
                                            StrataAlertSeverity::Crit => theme::ERR,
                                            StrataAlertSeverity::Warn => theme::WARN,
                                        };
                                        ui.label(
                                            egui::RichText::new(format!("• {}", al.summary))
                                                .size(10.5)
                                                .color(col),
                                        );
                                    }
                                });
                            ui.add_space(6.0);
                        }

                        // === 区块 1：实例与并发概览 ===
                        theme::section(ui, i18n::t("实例与并发"));
                        egui::Frame::none()
                            .fill(th.surface)
                            .stroke(egui::Stroke::new(1.0_f32, th.border))
                            .rounding(8.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                if !snap.model_id.is_empty() || snap.model_loaded == Some(false) {
                                    ui.horizontal_wrapped(|ui| {
                                        if !snap.model_id.is_empty() {
                                            ui.label(
                                                egui::RichText::new(&snap.model_id)
                                                    .size(11.0)
                                                    .monospace()
                                                    .color(th.text),
                                            );
                                        }
                                        if snap.model_loaded == Some(false) {
                                            ui.label(
                                                egui::RichText::new(i18n::t("(未加载)"))
                                                    .size(10.5)
                                                    .color(theme::ERR),
                                            );
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
                                egui::Grid::new("strata_mon_overview_grid")
                                    .num_columns(2)
                                    .spacing([12.0, 4.0])
                                    .show(ui, |ui| {
                                        let slot_txt = match (snap.active, snap.slots) {
                                            (Some(a), Some(s)) => format!("{} / {}", a, s),
                                            (Some(a), None) => format!("{} / --", a),
                                            (None, Some(s)) => format!("-- / {}", s),
                                            (None, None) => "--".to_string(),
                                        };
                                        let downgraded = match (snap.slots, snap.slots_requested) {
                                            (Some(eff), Some(req)) if req > 0 && eff < req => {
                                                Some(req)
                                            }
                                            _ => None,
                                        };
                                        ui.label(
                                            egui::RichText::new(i18n::t("活跃槽位"))
                                                .size(11.0)
                                                .color(th.text_weak),
                                        );
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(&slot_txt)
                                                    .size(11.5)
                                                    .strong()
                                                    .color(if snap.active.unwrap_or(0) > 0 {
                                                        theme::OK
                                                    } else {
                                                        th.text
                                                    }),
                                            );
                                            if let Some(req) = downgraded {
                                                ui.label(
                                                    egui::RichText::new(crate::tf!("(降级自 {})", req))
                                                        .size(10.5)
                                                        .color(theme::WARN),
                                                );
                                            }
                                        });
                                        ui.end_row();

                                        ui.label(
                                            egui::RichText::new(i18n::t("占用 / 排队"))
                                                .size(11.0)
                                                .color(th.text_weak),
                                        );
                                        let q_val = snap.queued.or(snap.waiting);
                                        let occ_q = format!(
                                            "{} / {}",
                                            fmt_opt_u64(snap.occupied_slots),
                                            fmt_opt_u64(q_val)
                                        );
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(&occ_q)
                                                    .size(11.5)
                                                    .color(if q_val.unwrap_or(0) > 0 {
                                                        theme::WARN
                                                    } else {
                                                        th.text
                                                    }),
                                            );
                                            if let Some(old) = snap.oldest_queue_s.filter(|x| *x > 0.05) {
                                                let old_col = if old >= QUEUE_WAIT_CRIT_S {
                                                    theme::ERR
                                                } else {
                                                    theme::WARN
                                                };
                                                ui.label(
                                                    egui::RichText::new(format!("{:.1}s", old))
                                                        .size(10.5)
                                                        .color(old_col),
                                                );
                                            }
                                        });
                                        ui.end_row();

                                        ui.label(
                                            egui::RichText::new(i18n::t("单槽上下文"))
                                                .size(11.0)
                                                .color(th.text_weak),
                                        );
                                        let ctx_txt = snap
                                            .context
                                            .map(fmt_ctx_compact)
                                            .unwrap_or_else(|| "--".to_string());
                                        let overview_max_held = single_slot_max_held_tokens(&snap);
                                        let (max_occ, max_occ_col) = match (overview_max_held, snap.context) {
                                            (Some(h), Some(c)) if c > 0 => {
                                                let pct = (h as f64 / c as f64) * 100.0;
                                                let col = if pct >= SLOT_KV_CRIT_PCT {
                                                    theme::ERR
                                                } else if pct >= SLOT_KV_WARN_PCT {
                                                    theme::WARN
                                                } else {
                                                    egui::Color32::from_rgb(120, 170, 255)
                                                };
                                                (format!("{} (峰值 {:.0}%)", ctx_txt, pct), col)
                                            }
                                            _ => (ctx_txt, egui::Color32::from_rgb(120, 170, 255)),
                                        };
                                        ui.label(
                                            egui::RichText::new(max_occ)
                                                .size(11.5)
                                                .color(max_occ_col),
                                        );
                                        ui.end_row();

                                        if snap.admission_limit.is_some()
                                            || snap.admission_reserved.is_some()
                                        {
                                            let quota_full = matches!(
                                                (snap.admission_reserved, snap.admission_limit),
                                                (Some(r), Some(l)) if l > 0 && r >= l
                                            );
                                            ui.label(
                                                egui::RichText::new(i18n::t("准入配额"))
                                                    .size(11.0)
                                                    .color(th.text_weak),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{} / {}",
                                                    fmt_opt_u64(snap.admission_reserved),
                                                    fmt_opt_u64(snap.admission_limit)
                                                ))
                                                .size(11.5)
                                                .color(if quota_full { theme::WARN } else { th.text }),
                                            );
                                            ui.end_row();
                                        }
                                    });

                                let rej = snap.admission_rejected.unwrap_or(0);
                                let tmo = snap.queue_timeouts.unwrap_or(0);
                                let dsc = snap.client_disconnect_cancels.unwrap_or(0);
                                if rej > 0 || tmo > 0 || dsc > 0 {
                                    ui.add_space(4.0);
                                    let bp_col = if rej > 0 || tmo > 0 {
                                        theme::ERR
                                    } else {
                                        theme::WARN
                                    };
                                    ui.label(
                                        egui::RichText::new(crate::tf!(
                                            "背压：拒绝 {} · 超时 {} · 断连取消 {}",
                                            rej,
                                            tmo,
                                            dsc
                                        ))
                                        .size(10.5)
                                        .color(bp_col),
                                    );
                                }
                                if snap.totals_requests.is_some()
                                    || snap.totals_prompt_tokens.is_some()
                                    || snap.totals_output_tokens.is_some()
                                {
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new(crate::tf!(
                                            "实例累计：{} 请求 · 输入 {} / 输出 {} tok",
                                            snap.totals_requests
                                                .map(fmt_num)
                                                .unwrap_or_else(|| "--".to_string()),
                                            snap.totals_prompt_tokens
                                                .map(fmt_num)
                                                .unwrap_or_else(|| "--".to_string()),
                                            snap.totals_output_tokens
                                                .map(fmt_num)
                                                .unwrap_or_else(|| "--".to_string())
                                        ))
                                        .size(10.5)
                                        .color(th.text_weak),
                                    );
                                }
                            });

                        // === 区块 2：实时速率曲线 ===
                        theme::section(ui, i18n::t("实时速率 (t/s)"));
                        egui::Frame::none()
                            .fill(th.surface)
                            .stroke(egui::Stroke::new(1.0_f32, th.border))
                            .rounding(8.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "● {} {}",
                                            i18n::t("预填"),
                                            fmt_opt_tps(snap.prefill_tok_s)
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(96, 165, 250)),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "● {} {}",
                                            i18n::t("解码"),
                                            fmt_opt_tps(snap.answer_tok_s)
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(52, 211, 153)),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "● {} {}",
                                            i18n::t("聚合"),
                                            fmt_opt_tps(self.strata_monitor_history.last_agg_tps)
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(192, 132, 252)),
                                    );
                                });
                                ui.add_space(4.0);
                                draw_rate_chart(ui, th, &self.strata_monitor_history);
                            });

                        // === 区块 3：槽位进度 ===
                        theme::section(ui, i18n::t("槽位进度"));
                        egui::Frame::none()
                            .fill(th.surface)
                            .stroke(egui::Stroke::new(1.0_f32, th.border))
                            .rounding(8.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                if snap.slot_rows.is_empty() {
                                    ui.label(
                                        egui::RichText::new(i18n::t("暂无槽位明细（空闲或旧版）"))
                                            .size(11.0)
                                            .color(th.text_weak),
                                    );
                                } else {
                                    let ctx_cap = snap.context.unwrap_or(0);
                                    for (i, slot) in snap.slot_rows.iter().take(16).enumerate() {
                                        if i > 0 {
                                            ui.add_space(5.0);
                                        }
                                        let (st_lbl, st_col) = slot_state_style(&slot.state);
                                        let slot_pct = match (slot.held_tokens, ctx_cap) {
                                            (Some(h), c) if c > 0 => {
                                                Some((h as f64 / c as f64) * 100.0)
                                            }
                                            _ => None,
                                        };
                                        let kv_alert_col = match slot_pct {
                                            Some(p) if p >= SLOT_KV_CRIT_PCT => Some(theme::ERR),
                                            Some(p) if p >= SLOT_KV_WARN_PCT => Some(theme::WARN),
                                            _ => None,
                                        };
                                        let bar_col = kv_alert_col.unwrap_or(st_col);
                                        ui.horizontal(|ui| {
                                            let title = if slot.group.is_empty() {
                                                format!("#{}", slot.index)
                                            } else {
                                                format!("#{} {}", slot.index, slot.group)
                                            };
                                            ui.label(
                                                egui::RichText::new(title)
                                                    .size(11.0)
                                                    .monospace()
                                                    .strong(),
                                            );
                                            ui.label(
                                                egui::RichText::new(st_lbl)
                                                    .size(10.5)
                                                    .color(st_col),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if let Some(tps) = slot
                                                        .tok_s
                                                        .filter(|x| x.is_finite() && *x > 0.0)
                                                    {
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{:.1} t/s",
                                                                tps
                                                            ))
                                                            .size(10.5)
                                                            .color(egui::Color32::from_rgb(
                                                                52, 211, 153,
                                                            )),
                                                        );
                                                    }
                                                    let held_txt = match (slot.held_tokens, slot_pct) {
                                                        (Some(h), Some(p)) if kv_alert_col.is_some() => {
                                                            format!(
                                                                "⚠ {} ({:.0}%)",
                                                                fmt_ctx_compact(h),
                                                                p
                                                            )
                                                        }
                                                        (Some(h), Some(p)) => format!(
                                                            "{} ({:.0}%)",
                                                            fmt_ctx_compact(h),
                                                            p
                                                        ),
                                                        (Some(h), None) => fmt_ctx_compact(h),
                                                        (None, _) => "--".to_string(),
                                                    };
                                                    ui.label(
                                                        egui::RichText::new(held_txt)
                                                            .size(10.5)
                                                            .color(kv_alert_col.unwrap_or(th.text_weak)),
                                                    );
                                                },
                                            );
                                        });
                                        let frac = match (slot.held_tokens, snap.context) {
                                            (Some(h), Some(c)) if c > 0 => h as f32 / c as f32,
                                            _ => 0.0,
                                        };
                                        let bar_resp = draw_kv_bar(ui, th, frac, bar_col);
                                        bar_resp.on_hover_ui(|ui| {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "Slot #{} ({})",
                                                    slot.index, st_lbl
                                                ))
                                                .size(11.0)
                                                .strong(),
                                            );
                                            if !slot.request_id.is_empty() {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "Req: {}",
                                                        slot.request_id
                                                    ))
                                                    .size(10.5)
                                                    .monospace(),
                                                );
                                            }
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "Prompt {} · Read {} · Gen {}",
                                                    fmt_opt_u64(slot.prompt_tokens),
                                                    fmt_opt_u64(slot.read_tokens),
                                                    fmt_opt_u64(slot.generated_tokens),
                                                ))
                                                .size(10.5)
                                                .color(th.text_weak),
                                            );
                                            if let Some(h) = slot.held_tokens {
                                                let cap_s = if ctx_cap > 0 {
                                                    format!(" / {}", ctx_cap)
                                                } else {
                                                    String::new()
                                                };
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "KV Held: {}{} tok",
                                                        h, cap_s
                                                    ))
                                                    .size(10.5)
                                                    .color(th.text_weak),
                                                );
                                            }
                                        });
                                    }
                                    if snap.slot_rows.len() > 16 {
                                        ui.add_space(4.0);
                                        ui.label(
                                            egui::RichText::new(crate::tf!(
                                                "… 另有 {} 个槽位",
                                                snap.slot_rows.len() - 16
                                            ))
                                            .size(10.5)
                                            .color(th.text_weak),
                                        );
                                    }
                                }
                            });

                        // === 区块 4：请求与脱敏事件流 ===
                        if !snap.active_requests.is_empty() || !snap.recent_requests.is_empty() {
                            theme::section(ui, i18n::t("请求摘要"));
                            egui::Frame::none()
                                .fill(th.surface)
                                .stroke(egui::Stroke::new(1.0_f32, th.border))
                                .rounding(8.0)
                                .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                .show(ui, |ui| {
                                    for req in snap.active_requests.iter().take(4) {
                                        ui.horizontal_wrapped(|ui| {
                                            if !req.id.is_empty() {
                                                let id_resp = ui
                                                    .add(
                                                        egui::Label::new(
                                                            egui::RichText::new(short_req_id(&req.id))
                                                                .size(10.5)
                                                                .monospace(),
                                                        )
                                                        .sense(egui::Sense::click()),
                                                    )
                                                    .on_hover_text(crate::tf!(
                                                        "点击复制完整 Request ID：{}",
                                                        req.id
                                                    ));
                                                if id_resp.clicked() {
                                                    copied_req_id = Some(req.id.clone());
                                                }
                                            }
                                            let (_, col) = slot_state_style(&req.state);
                                            ui.label(
                                                egui::RichText::new(if req.state.is_empty() {
                                                    "active"
                                                } else {
                                                    req.state.as_str()
                                                })
                                                .size(10.5)
                                                .color(col),
                                            );
                                            if let Some(ft) = req.first_engine_token_s {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "首字 {:.2}s",
                                                        ft
                                                    ))
                                                    .size(10.5)
                                                    .color(th.text_weak),
                                                );
                                            }
                                            if let Some(g) = req.generated_tokens {
                                                ui.label(
                                                    egui::RichText::new(format!("+{} tok", g))
                                                        .size(10.5)
                                                        .color(th.text_weak),
                                                );
                                            }
                                        });
                                    }
                                    for req in snap.recent_requests.iter().rev().take(4) {
                                        ui.horizontal_wrapped(|ui| {
                                            if !req.id.is_empty() {
                                                let id_resp = ui
                                                    .add(
                                                        egui::Label::new(
                                                            egui::RichText::new(short_req_id(&req.id))
                                                                .size(10.5)
                                                                .monospace()
                                                                .color(th.text_weak),
                                                        )
                                                        .sense(egui::Sense::click()),
                                                    )
                                                    .on_hover_text(crate::tf!(
                                                        "点击复制完整 Request ID：{}",
                                                        req.id
                                                    ));
                                                if id_resp.clicked() {
                                                    copied_req_id = Some(req.id.clone());
                                                }
                                            }
                                            let out_lbl = if !req.outcome.is_empty() {
                                                req.outcome.as_str()
                                            } else if !req.state.is_empty() {
                                                req.state.as_str()
                                            } else {
                                                "done"
                                            };
                                            let out_col = if out_lbl.eq_ignore_ascii_case("ok")
                                                || out_lbl.eq_ignore_ascii_case("done")
                                                || out_lbl.eq_ignore_ascii_case("completed")
                                            {
                                                theme::OK
                                            } else {
                                                theme::WARN
                                            };
                                            ui.label(
                                                egui::RichText::new(out_lbl)
                                                    .size(10.5)
                                                    .color(out_col),
                                            );
                                            if let Some(ft) = req.first_engine_token_s {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "首字 {:.2}s",
                                                        ft
                                                    ))
                                                    .size(10.5)
                                                    .color(th.text_weak),
                                                );
                                            }
                                            if let Some(d) = req.duration_s {
                                                ui.label(
                                                    egui::RichText::new(format!("{:.1}s", d))
                                                        .size(10.5)
                                                        .color(th.text_weak),
                                                );
                                            }
                                        });
                                    }
                                });
                        }

                        theme::section(ui, i18n::t("脱敏活动流"));
                        egui::Frame::none()
                            .fill(th.surface)
                            .stroke(egui::Stroke::new(1.0_f32, th.border))
                            .rounding(8.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                let events_slice: Vec<&script::StrataActivityEvent> =
                                    if !self.strata_monitor_history.merged_events.is_empty() {
                                        self.strata_monitor_history
                                            .merged_events
                                            .iter()
                                            .rev()
                                            .take(12)
                                            .collect()
                                    } else {
                                        snap.activity_events.iter().rev().take(12).collect()
                                    };
                                if events_slice.is_empty() {
                                    ui.label(
                                        egui::RichText::new(i18n::t("暂无近期事件"))
                                            .size(11.0)
                                            .color(th.text_weak),
                                    );
                                } else {
                                    for ev in events_slice {
                                        let mut parts: Vec<String> = Vec::new();
                                        let ts = short_ts(&ev.ts);
                                        if !ts.is_empty() {
                                            parts.push(ts.to_string());
                                        }
                                        if !ev.request_id.is_empty() {
                                            parts.push(short_req_id(&ev.request_id));
                                        }
                                        if !ev.kind.is_empty() {
                                            parts.push(ev.kind.clone());
                                        }
                                        if !ev.detail.is_empty() {
                                            parts.push(ev.detail.clone());
                                        }
                                        if !parts.is_empty() {
                                            let line = parts.join(" · ");
                                            if !ev.request_id.is_empty() {
                                                let resp = ui
                                                    .add(
                                                        egui::Label::new(
                                                            egui::RichText::new(line)
                                                                .size(10.5)
                                                                .monospace()
                                                                .color(th.text_weak),
                                                        )
                                                        .sense(egui::Sense::click()),
                                                    )
                                                    .on_hover_text(crate::tf!(
                                                        "点击复制 Request ID：{}",
                                                        ev.request_id
                                                    ));
                                                if resp.clicked() {
                                                    copied_req_id = Some(ev.request_id.clone());
                                                }
                                            } else {
                                                ui.label(
                                                    egui::RichText::new(line)
                                                        .size(10.5)
                                                        .monospace()
                                                        .color(th.text_weak),
                                                );
                                            }
                                        }
                                    }
                                }
                            });
                    });
            });

        if let Some(req_id) = copied_req_id {
            ctx.copy_text(req_id.clone());
            self.set_msg(crate::tf!("已复制 Request ID：{}", req_id), false);
        }
        if let Some(pk) = new_pinned_key {
            self.strata_monitor_pinned_key = Some(pk);
            self.reset_strata_probe_state(false);
        }
        if toggle_pause {
            self.strata_monitor_paused = !self.strata_monitor_paused;
            if self.strata_monitor_paused {
                self.strata_stream.stop();
            } else {
                self.strata_probe_gen.fetch_add(1, Ordering::SeqCst);
                self.strata_probe_at = None;
                self.strata_probe_fails.store(0, Ordering::Relaxed);
                self.strata_stream.force_reconnect(&target_key);
            }
        }
        if force_refresh {
            self.strata_monitor_paused = false;
            self.strata_probe_gen.fetch_add(1, Ordering::SeqCst);
            self.strata_probe_at = None;
            self.strata_probe_fails.store(0, Ordering::Relaxed);
            self.strata_stream.force_reconnect(&target_key);
        }
        if close_clicked {
            self.strata_monitor_open = false;
            let prev_open = self.config.strata_monitor_open;
            self.config.strata_monitor_open = false;
            if !self.save_config() {
                self.config.strata_monitor_open = prev_open;
            }
            self.strata_stream.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strata_monitor_history_instance_reset_and_agg_tps() {
        let mut h = StrataMonitorHistory::default();
        let t0 = Instant::now();
        let mut snap = script::StrataSnapshot {
            instance_id: "boot-1".to_string(),
            prefill_tok_s: Some(500.0),
            answer_tok_s: Some(42.0),
            output_tokens_server_counter: Some(100),
            active: Some(1),
            ..Default::default()
        };
        h.ingest("s:a", Some(t0), None, &snap, t0);
        assert_eq!(h.len(), 1);
        assert_eq!(h.last_agg_tps, None);

        // 2 秒后新增 100 token -> 聚合吞吐 50 t/s
        let t1 = t0 + Duration::from_secs(2);
        snap.output_tokens_server_counter = Some(200);
        h.ingest("s:a", Some(t1), None, &snap, t1);
        assert_eq!(h.len(), 2);
        let agg = h.last_agg_tps.expect("应计算出聚合吞吐");
        assert!((agg - 50.0).abs() < 0.1);

        // 同一 probe_at 重复调用应去重
        h.ingest("s:a", Some(t1), None, &snap, t1 + Duration::from_millis(50));
        assert_eq!(h.len(), 2);

        // 超过 30 秒间隔应放弃计算聚合差值
        let t2 = t1 + Duration::from_secs(35);
        snap.output_tokens_server_counter = Some(500);
        h.ingest("s:a", Some(t2), None, &snap, t2);
        assert_eq!(h.len(), 3);
        assert_eq!(h.last_agg_tps, None);

        // instance_id 变更（服务重启）应重置历史
        let t3 = t2 + Duration::from_secs(2);
        snap.instance_id = "boot-2".to_string();
        snap.output_tokens_server_counter = Some(10);
        h.ingest("s:a", Some(t3), None, &snap, t3);
        assert_eq!(h.len(), 1);
        assert_eq!(h.last_agg_tps, None);
    }

    #[test]
    fn test_strata_monitor_history_stream_seq_and_event_dedup() {
        let mut h = StrataMonitorHistory::default();
        let t0 = Instant::now();
        let mut snap = script::StrataSnapshot {
            instance_id: "sse-inst".to_string(),
            answer_tok_s: Some(55.0),
            activity_events: vec![
                script::StrataActivityEvent {
                    seq: 1,
                    ts: "2026-12-11T12:00:01Z".to_string(),
                    request_id: "req-1".to_string(),
                    kind: "admit".to_string(),
                    detail: String::new(),
                },
                script::StrataActivityEvent {
                    seq: 2,
                    ts: "2026-12-11T12:00:02Z".to_string(),
                    request_id: "req-1".to_string(),
                    kind: "first_token".to_string(),
                    detail: String::new(),
                },
            ],
            ..Default::default()
        };
        h.ingest("s:sse", None, Some(10), &snap, t0);
        assert_eq!(h.len(), 1);
        assert_eq!(h.merged_events.len(), 2);

        // 相同 stream_seq 应去重
        h.ingest("s:sse", None, Some(10), &snap, t0 + Duration::from_millis(20));
        assert_eq!(h.len(), 1);

        // 新 stream_seq 携带重叠 seq=2 与新增 seq=3，只应追加 seq=3
        snap.activity_events = vec![
            script::StrataActivityEvent {
                seq: 2,
                ts: "2026-12-11T12:00:02Z".to_string(),
                request_id: "req-1".to_string(),
                kind: "first_token".to_string(),
                detail: String::new(),
            },
            script::StrataActivityEvent {
                seq: 3,
                ts: "2026-12-11T12:00:03Z".to_string(),
                request_id: "req-1".to_string(),
                kind: "done".to_string(),
                detail: String::new(),
            },
        ];
        h.ingest("s:sse", None, Some(11), &snap, t0 + Duration::from_secs(1));
        assert_eq!(h.len(), 2);
        assert_eq!(h.merged_events.len(), 3);
        assert_eq!(h.merged_events.back().unwrap().seq, 3);

        // 后续帧不含事件时，已保留的事件不闪烁消失
        snap.activity_events.clear();
        h.ingest("s:sse", None, Some(12), &snap, t0 + Duration::from_secs(2));
        assert_eq!(h.len(), 3);
        assert_eq!(h.merged_events.len(), 3);

        // 倒序推送的新事件（[seq=6, seq=5, seq=4]）不得被丢弃，且应按升序保留
        snap.activity_events = vec![
            script::StrataActivityEvent { seq: 6, kind: "e6".to_string(), ..Default::default() },
            script::StrataActivityEvent { seq: 5, kind: "e5".to_string(), ..Default::default() },
            script::StrataActivityEvent { seq: 4, kind: "e4".to_string(), ..Default::default() },
        ];
        h.ingest("s:sse", None, Some(13), &snap, t0 + Duration::from_secs(3));
        assert_eq!(h.merged_events.len(), 6);
        let seqs: Vec<u64> = h.merged_events.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn test_evaluate_strata_alerts_thresholds() {
        // 健康快照无告警
        let healthy = script::StrataSnapshot {
            instance_state: "ready".to_string(),
            model_loaded: Some(true),
            context: Some(10000),
            max_slot_held_tokens: Some(4000),
            slots: Some(4),
            slots_requested: Some(4),
            admission_reserved: Some(1),
            admission_limit: Some(8),
            ..Default::default()
        };
        assert!(evaluate_strata_alerts(&healthy).is_empty());
        assert_eq!(highest_strata_alert(&evaluate_strata_alerts(&healthy)), None);

        // Warn 级：单槽 KV 85% + 槽位降级 + 配额满 + draining
        let warn_snap = script::StrataSnapshot {
            instance_state: "draining".to_string(),
            model_loaded: Some(true),
            context: Some(10000),
            max_slot_held_tokens: Some(8500),
            slots: Some(2),
            slots_requested: Some(4),
            admission_reserved: Some(4),
            admission_limit: Some(4),
            ..Default::default()
        };
        let warn_alerts = evaluate_strata_alerts(&warn_snap);
        assert_eq!(highest_strata_alert(&warn_alerts), Some(StrataAlertSeverity::Warn));
        assert_eq!(warn_alerts.len(), 4);

        // Crit 级：准入拒绝 + 排队超时 + 单槽 KV 95% + 排队积压 12s，且 Crit 排在 Warn 之前
        let crit_snap = script::StrataSnapshot {
            instance_state: "ready".to_string(),
            model_loaded: Some(true),
            context: Some(10000),
            max_slot_held_tokens: Some(9500),
            admission_rejected: Some(2),
            queue_timeouts: Some(1),
            oldest_queue_s: Some(12.5),
            client_disconnect_cancels: Some(3),
            ..Default::default()
        };
        let crit_alerts = evaluate_strata_alerts(&crit_snap);
        assert_eq!(highest_strata_alert(&crit_alerts), Some(StrataAlertSeverity::Crit));
        assert_eq!(crit_alerts.first().unwrap().severity, StrataAlertSeverity::Crit);
        assert_eq!(crit_alerts.last().unwrap().severity, StrataAlertSeverity::Warn);

        // AuthRequired 直接产出 Crit
        let auth_snap = script::StrataSnapshot {
            probe_status: script::StrataProbeStatus::AuthRequired,
            ..Default::default()
        };
        let auth_alerts = evaluate_strata_alerts(&auth_snap);
        assert_eq!(auth_alerts.len(), 1);
        assert_eq!(auth_alerts[0].severity, StrataAlertSeverity::Crit);

        // 仅提供 slot_rows.held_tokens 时也能触发单槽 KV 告警
        let slot_only_snap = script::StrataSnapshot {
            instance_state: "ready".to_string(),
            model_loaded: Some(true),
            context: Some(10000),
            slot_rows: vec![script::StrataSlotInfo {
                index: 0,
                held_tokens: Some(9500),
                ..Default::default()
            }],
            ..Default::default()
        };
        let slot_alerts = evaluate_strata_alerts(&slot_only_snap);
        assert_eq!(highest_strata_alert(&slot_alerts), Some(StrataAlertSeverity::Crit));

        // 多槽位时 held_tokens 为全槽总和：不得覆盖 slot_rows 最大值而误报单槽临界告警
        let multi_slot_snap = script::StrataSnapshot {
            instance_state: "ready".to_string(),
            model_loaded: Some(true),
            context: Some(10000),
            slots: Some(4),
            held_tokens: Some(15000),
            slot_rows: vec![
                script::StrataSlotInfo { index: 0, held_tokens: Some(5000), ..Default::default() },
                script::StrataSlotInfo { index: 1, held_tokens: Some(5000), ..Default::default() },
                script::StrataSlotInfo { index: 2, held_tokens: Some(5000), ..Default::default() },
            ],
            ..Default::default()
        };
        assert_eq!(single_slot_max_held_tokens(&multi_slot_snap), Some(5000));
        assert!(evaluate_strata_alerts(&multi_slot_snap).is_empty());

        // 多槽位且无逐槽明细时，不得把多槽总和 held_tokens 当成单槽占用
        let multi_sum_only = script::StrataSnapshot {
            instance_state: "ready".to_string(),
            model_loaded: Some(true),
            context: Some(10000),
            slots: Some(4),
            held_tokens: Some(15000),
            ..Default::default()
        };
        assert_eq!(single_slot_max_held_tokens(&multi_sum_only), None);
        assert!(evaluate_strata_alerts(&multi_sum_only).is_empty());
    }

    #[test]
    fn test_strata_monitor_history_bursty_sse_preserves_baseline() {
        let mut h = StrataMonitorHistory::default();
        let t0 = Instant::now();
        let mut snap = script::StrataSnapshot {
            instance_id: "burst-1".to_string(),
            output_tokens_server_counter: Some(100),
            ..Default::default()
        };
        h.ingest("s:b", None, Some(1), &snap, t0);
        assert_eq!(h.last_agg_tps, None);

        // 每 30ms 突发 10 帧（单帧 dt <= 0.05s），累计 300ms 新增 30 tokens -> 跨过 50ms 窗口后应正常算出 ~100 t/s
        for i in 1..=10u64 {
            snap.output_tokens_server_counter = Some(100 + i * 3);
            h.ingest(
                "s:b",
                None,
                Some(1 + i),
                &snap,
                t0 + Duration::from_millis(i * 30),
            );
        }
        let agg = h.last_agg_tps.expect("突发 SSE 帧应保留基线并算出聚合吞吐");
        assert!((agg - 100.0).abs() < 1.0, "expected ~100 t/s, got {agg}");
    }

    #[test]
    fn test_strata_monitor_history_no_seq_keeps_latest_events() {
        let mut h = StrataMonitorHistory::default();
        let t0 = Instant::now();
        let events: Vec<script::StrataActivityEvent> = (1..=40)
            .map(|i| script::StrataActivityEvent {
                seq: 0,
                kind: format!("ev-{i}"),
                ..Default::default()
            })
            .collect();
        let snap = script::StrataSnapshot {
            instance_id: "no-seq".to_string(),
            activity_events: events,
            ..Default::default()
        };
        h.ingest("s:noseq", Some(t0), None, &snap, t0);
        assert_eq!(h.merged_events.len(), MAX_ACTIVITY_EVENTS);
        assert_eq!(h.merged_events.front().unwrap().kind, "ev-9");
        assert_eq!(h.merged_events.back().unwrap().kind, "ev-40");
    }
}
