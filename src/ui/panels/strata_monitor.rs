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
    #[allow(dead_code)]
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

    let file_blobs = snap.last_file_blobs.unwrap_or(0);
    let file_mb = snap.last_file_mb.filter(|mb| mb.is_finite() && *mb > 0.5);
    if file_blobs > 0 || file_mb.is_some() {
        let summary = match file_mb {
            Some(mb) => crate::tf!("专家溢出至 SSD ({} MB)", format!("{:.1}", mb)),
            None => crate::tf!("专家溢出至 SSD ({} 块)", file_blobs),
        };
        out.push(StrataAlert {
            severity: StrataAlertSeverity::Warn,
            summary,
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
    retry_after: HashMap<String, Instant>,
    probe_gen: Option<Arc<AtomicU64>>,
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
            retry_after: HashMap::new(),
            probe_gen: None,
        }
    }
}

struct StreamDoneGuard {
    connected: Arc<AtomicBool>,
    thread_done: Arc<AtomicBool>,
    ctx: egui::Context,
}

impl Drop for StreamDoneGuard {
    fn drop(&mut self) {
        self.connected.store(false, Ordering::Relaxed);
        self.thread_done.store(true, Ordering::Release);
        self.ctx.request_repaint();
    }
}

impl StrataStreamHandle {
    /// 绑定 `App::strata_probe_gen`，用于丢弃旧代次 SSE 回调对新目标缓存的写入。
    pub(crate) fn set_probe_gen(&mut self, probe_gen: Arc<AtomicU64>) {
        self.probe_gen = Some(probe_gen);
    }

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

    fn endpoint_key(key: &str, port: &str) -> String {
        format!("{key}@{port}")
    }

    fn is_unsupported(&self, ep_key: &str) -> bool {
        self.unsupported_keys
            .get(ep_key)
            .is_some_and(|t| t.elapsed() < SSE_UNSUPPORTED_COOLDOWN)
    }

    fn set_retry_after(&mut self, ep_key: String, until: Instant) {
        if self.retry_after.len() >= 64 {
            let now = Instant::now();
            self.retry_after.retain(|_, t| now < *t);
            if self.retry_after.len() >= 64 {
                self.retry_after.clear();
            }
        }
        self.retry_after.insert(ep_key, until);
    }

    /// 手动刷新时清除退避与不支持标记，立即重连 SSE。
    pub(crate) fn force_reconnect(&mut self, key: &str) {
        self.stop();
        let prefix = format!("{key}@");
        self.unsupported_keys
            .retain(|k, _| k != key && !k.starts_with(&prefix));
        self.retry_after
            .retain(|k, _| k != key && !k.starts_with(&prefix));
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
        let port = script::normalize_port_token(&target.port());
        if port.is_empty() {
            self.stop();
            return;
        }

        let ep_key = Self::endpoint_key(&key, &port);

        // 先回收已退出的旧线程状态
        if self.active_key.is_some() && self.thread_done.load(Ordering::Acquire) {
            let old_key = self.active_key.take().unwrap_or_default();
            let old_port = std::mem::take(&mut self.active_port);
            let old_ep = Self::endpoint_key(&old_key, &old_port);
            self.connected.store(false, Ordering::Relaxed);
            let reason_opt = self.stop_reason.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(reason) = reason_opt {
                match reason {
                    script::StrataStreamStop::Unsupported => {
                        if self.unsupported_keys.len() > 64 {
                            self.unsupported_keys
                                .retain(|_, t| t.elapsed() < SSE_UNSUPPORTED_COOLDOWN);
                        }
                        self.unsupported_keys.insert(old_ep, Instant::now());
                    }
                    script::StrataStreamStop::AuthRequired => {
                        self.set_retry_after(old_ep, Instant::now() + SSE_AUTH_RETRY);
                        if old_key == key && old_port == port {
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
                        self.set_retry_after(old_ep, Instant::now() + SSE_DISCONNECT_RETRY);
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

        if self.is_unsupported(&ep_key) {
            return;
        }
        if self
            .retry_after
            .get(&ep_key)
            .is_some_and(|until| Instant::now() < *until)
        {
            return;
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
                api_key: String,
                no_api_key: bool,
            },
        }
        let key_source = match target {
            StrataMonitorTarget::Script(s) => KeySource::Script(s.clone()),
            StrataMonitorTarget::Model { model, .. } => KeySource::Preset {
                cache_id: key.clone(),
                preset: script::strata_model_preset(model),
                api_key: model.params.api_key.clone(),
                no_api_key: model.params.no_api_key,
            },
        };
        let cache_clone = cache.clone();
        let fails_clone = fails.clone();
        let ctx_clone = ctx.clone();
        let gen_ref = self.probe_gen.clone();
        let expected_gen = gen_ref.as_ref().map(|g| g.load(Ordering::Acquire));

        std::thread::spawn(move || {
            let _done_guard = StreamDoneGuard {
                connected: connected.clone(),
                thread_done: thread_done.clone(),
                ctx: ctx_clone.clone(),
            };
            let is_stale = || {
                stop_flag.load(Ordering::Relaxed)
                    || gen_ref
                        .as_ref()
                        .zip(expected_gen)
                        .is_some_and(|(g, exp)| g.load(Ordering::Acquire) != exp)
            };
            let bearer = match key_source {
                KeySource::Script(ref s) => {
                    script::resolve_strata_telemetry_key_for_script(s, false)
                }
                KeySource::Preset {
                    ref cache_id,
                    ref preset,
                    ref api_key,
                    no_api_key,
                } => script::resolve_strata_telemetry_key_for_preset(
                    &port, cache_id, preset, api_key, no_api_key, false,
                ),
            };
            let mut last_tier_fetch: Option<Instant> = None;
            let mut last_seen_reqs: Option<u64> = None;
            let mut cached_tier: Option<script::StrataTierTelemetry> = None;
            let run_stream = |tok: Option<&str>,
                              last_tier_fetch: &mut Option<Instant>,
                              last_seen_reqs: &mut Option<u64>,
                              cached_tier: &mut Option<script::StrataTierTelemetry>| {
                let mut handle_snap = |mut snap: script::StrataSnapshot| {
                    if is_stale() {
                        return;
                    }
                    let reqs_changed = snap.totals_requests != *last_seen_reqs;
                    let stale = last_tier_fetch
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(3));
                    let req_due = reqs_changed
                        && last_tier_fetch
                            .is_none_or(|t| t.elapsed() >= Duration::from_millis(500));
                    if stale || req_due {
                        if let Some(tier) = script::fetch_strata_tier_telemetry(&port, tok) {
                            *cached_tier = Some(tier);
                        }
                        *last_tier_fetch = Some(Instant::now());
                        *last_seen_reqs = snap.totals_requests;
                    }
                    if let Some(ref tier) = *cached_tier {
                        tier.apply_to(&mut snap);
                    }
                    let mut cg = cache_clone.lock().unwrap_or_else(|e| e.into_inner());
                    if is_stale() {
                        return;
                    }
                    connected.store(true, Ordering::Relaxed);
                    fails_clone.store(0, Ordering::Relaxed);
                    *cg = Some((key.clone(), snap));
                    drop(cg);
                    seq.fetch_add(1, Ordering::Release);
                    ctx_clone.request_repaint();
                };
                script::stream_strata_telemetry(&port, tok, &stop_flag, &mut handle_snap)
            };
            let mut reason = run_stream(
                bearer.as_deref(),
                &mut last_tier_fetch,
                &mut last_seen_reqs,
                &mut cached_tier,
            );
            if reason == script::StrataStreamStop::AuthRequired && !is_stale() {
                let fresh = match key_source {
                    KeySource::Script(ref s) => {
                        script::resolve_strata_telemetry_key_for_script(s, true)
                    }
                    KeySource::Preset {
                        ref cache_id,
                        ref preset,
                        ref api_key,
                        no_api_key,
                    } => script::resolve_strata_telemetry_key_for_preset(
                        &port, cache_id, preset, api_key, no_api_key, true,
                    ),
                };
                if fresh != bearer && !is_stale() {
                    reason = run_stream(
                        fresh.as_deref(),
                        &mut last_tier_fetch,
                        &mut last_seen_reqs,
                        &mut cached_tier,
                    );
                }
            }
            *stop_reason.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason);
        });
    }
}

/// Strata 右侧监控面板的本地时序缓冲、聚合吞吐计数器与 `seq` 去重事件环缓冲。
#[derive(Clone, Debug, Default)]
pub(crate) struct StrataMonitorHistory {
    target_key: String,
    instance_id: String,
    last_probe_at: Option<Instant>,
    last_probe_seq: u64,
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
        self.last_probe_seq = 0;
        self.last_stream_seq = 0;
        self.last_counter = None;
        self.last_agg_tps = None;
        self.samples.clear();
        self.last_event_seq = 0;
        self.merged_events.clear();
    }

    /// 按一次新的 `/v1/telemetry`（轮询或 SSE）采样推进历史缓冲。
    /// - 切换目标或 `instance.id` 变更（服务重启）时自动重置历史与单调计数器基线；
    /// - SSE 按 `stream_seq` 去重，HTTP 轮询优先按 `probe_seq` 去重（缺失时回落 `probe_at`），避免 60fps 帧循环重复压入相同样本；
    /// - 两次采样间隔 > 30s 或计数器回落时放弃计算聚合吞吐差值；
    /// - `activity_events` 按 `seq` 去重并保留最近 32 条，避免某一帧无新事件时画面闪烁。
    pub(crate) fn ingest(
        &mut self,
        target_key: &str,
        probe_at: Option<Instant>,
        probe_seq: Option<u64>,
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
        } else if let Some(pseq) = probe_seq.filter(|&v| v > 0) {
            if self.last_probe_seq == pseq {
                return;
            }
            self.last_probe_seq = pseq;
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
        if let Some(counter) = snap.output_tokens_server_counter.or(snap.totals_output_tokens) {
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
                // 无 instance_id 的旧版服务端重启时，事件 seq 会从 1 重新计数；
                // 若本帧最大 seq 小于已记录的 last_event_seq，判定为服务端重启并重置事件游标。
                let max_frame_seq = snap.activity_events.iter().map(|e| e.seq).max().unwrap_or(0);
                if snap.instance_id.is_empty() && max_frame_seq > 0 && max_frame_seq < self.last_event_seq {
                    self.last_event_seq = 0;
                    self.merged_events.clear();
                }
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

    pub(crate) fn samples(&self) -> &VecDeque<StrataRateSample> {
        &self.samples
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

    pub(crate) fn port(&self) -> String {
        match self {
            StrataMonitorTarget::Script(s) => script::port_override_for(&script::script_key(s))
                .unwrap_or_else(|| s.port.clone()),
            StrataMonitorTarget::Model { port, .. } => port.clone(),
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
        let strata_bin = self.strata_bin_cached();
        let llama_dir = script::llama_dir_resolved(&self.config.llama_path);
        if let Some(m) = self.selected_model() {
            if script::resolve_engine(&m) == "strata"
                && !script::can_fallback_strata_to_llama(&m, &strata_bin, &llama_dir)
            {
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
            if script::resolve_engine(m) == "strata"
                && !script::can_fallback_strata_to_llama(m, &strata_bin, &llama_dir)
            {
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
        h.ingest("s:a", Some(t0), None, None, &snap, t0);
        assert_eq!(h.len(), 1);
        assert_eq!(h.last_agg_tps, None);

        // 2 秒后新增 100 token -> 聚合吞吐 50 t/s
        let t1 = t0 + Duration::from_secs(2);
        snap.output_tokens_server_counter = Some(200);
        h.ingest("s:a", Some(t1), None, None, &snap, t1);
        assert_eq!(h.len(), 2);
        let agg = h.last_agg_tps.expect("应计算出聚合吞吐");
        assert!((agg - 50.0).abs() < 0.1);

        // 同一 probe_at 重复调用应去重
        h.ingest("s:a", Some(t1), None, None, &snap, t1 + Duration::from_millis(50));
        assert_eq!(h.len(), 2);

        // 超过 30 秒间隔应放弃计算聚合差值
        let t2 = t1 + Duration::from_secs(35);
        snap.output_tokens_server_counter = Some(500);
        h.ingest("s:a", Some(t2), None, None, &snap, t2);
        assert_eq!(h.len(), 3);
        assert_eq!(h.last_agg_tps, None);

        // instance_id 变更（服务重启）应重置历史
        let t3 = t2 + Duration::from_secs(2);
        snap.instance_id = "boot-2".to_string();
        snap.output_tokens_server_counter = Some(10);
        h.ingest("s:a", Some(t3), None, None, &snap, t3);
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
        h.ingest("s:sse", None, None, Some(10), &snap, t0);
        assert_eq!(h.len(), 1);
        assert_eq!(h.merged_events.len(), 2);

        // 相同 stream_seq 应去重
        h.ingest("s:sse", None, None, Some(10), &snap, t0 + Duration::from_millis(20));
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
        h.ingest("s:sse", None, None, Some(11), &snap, t0 + Duration::from_secs(1));
        assert_eq!(h.len(), 2);
        assert_eq!(h.merged_events.len(), 3);
        assert_eq!(h.merged_events.back().unwrap().seq, 3);

        // 后续帧不含事件时，已保留的事件不闪烁消失
        snap.activity_events.clear();
        h.ingest("s:sse", None, None, Some(12), &snap, t0 + Duration::from_secs(2));
        assert_eq!(h.len(), 3);
        assert_eq!(h.merged_events.len(), 3);

        // 倒序推送的新事件（[seq=6, seq=5, seq=4]）不得被丢弃，且应按升序保留
        snap.activity_events = vec![
            script::StrataActivityEvent { seq: 6, kind: "e6".to_string(), ..Default::default() },
            script::StrataActivityEvent { seq: 5, kind: "e5".to_string(), ..Default::default() },
            script::StrataActivityEvent { seq: 4, kind: "e4".to_string(), ..Default::default() },
        ];
        h.ingest("s:sse", None, None, Some(13), &snap, t0 + Duration::from_secs(3));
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
        h.ingest("s:b", None, None, Some(1), &snap, t0);
        assert_eq!(h.last_agg_tps, None);

        // 每 30ms 突发 10 帧（单帧 dt <= 0.05s），累计 300ms 新增 30 tokens -> 跨过 50ms 窗口后应正常算出 ~100 t/s
        for i in 1..=10u64 {
            snap.output_tokens_server_counter = Some(100 + i * 3);
            h.ingest(
                "s:b",
                None,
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
        h.ingest("s:noseq", Some(t0), None, None, &snap, t0);
        assert_eq!(h.merged_events.len(), MAX_ACTIVITY_EVENTS);
        assert_eq!(h.merged_events.front().unwrap().kind, "ev-9");
        assert_eq!(h.merged_events.back().unwrap().kind, "ev-40");
    }

    #[test]
    fn test_strata_monitor_history_resets_event_seq_on_restart_without_instance_id() {
        let mut h = StrataMonitorHistory::default();
        let t0 = Instant::now();
        let mut snap = script::StrataSnapshot {
            activity_events: vec![script::StrataActivityEvent {
                seq: 50,
                kind: "old".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        h.ingest("s:legacy", Some(t0), None, None, &snap, t0);
        assert_eq!(h.merged_events.len(), 1);
        assert_eq!(h.merged_events.back().unwrap().seq, 50);

        // 服务端重启后无 instance_id，事件 seq 回落到 1..2，应自动重置而非永久冻结
        snap.activity_events = vec![
            script::StrataActivityEvent { seq: 1, kind: "restarted-1".to_string(), ..Default::default() },
            script::StrataActivityEvent { seq: 2, kind: "restarted-2".to_string(), ..Default::default() },
        ];
        let t1 = t0 + Duration::from_secs(2);
        h.ingest("s:legacy", Some(t1), None, None, &snap, t1);
        let seqs: Vec<u64> = h.merged_events.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, vec![1, 2]);
    }

    #[test]
    fn test_evaluate_strata_alerts_ssd_overflow_warning() {
        let snap = script::StrataSnapshot {
            instance_state: "ready".to_string(),
            model_loaded: Some(true),
            last_file_blobs: Some(4),
            last_file_mb: Some(24.5),
            ..Default::default()
        };
        let alerts = evaluate_strata_alerts(&snap);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].severity, StrataAlertSeverity::Warn);
        assert!(alerts[0].summary.contains("24.5"), "{alerts:?}");
    }

    #[test]
    fn test_strata_monitor_history_dedups_http_by_probe_seq() {
        let mut h = StrataMonitorHistory::default();
        let t0 = Instant::now();
        let mut snap = script::StrataSnapshot {
            instance_id: "http-1".to_string(),
            answer_tok_s: Some(30.0),
            ..Default::default()
        };
        h.ingest("s:h", Some(t0), Some(1), None, &snap, t0);
        assert_eq!(h.len(), 1);
        // 相同 probe_seq 应去重
        h.ingest("s:h", Some(t0), Some(1), None, &snap, t0 + Duration::from_millis(50));
        assert_eq!(h.len(), 1);
        // 相同 probe_at 但新的 probe_seq（如在途探测完成后晚到）必须入队，不能被丢弃
        snap.answer_tok_s = Some(45.0);
        h.ingest("s:h", Some(t0), Some(2), None, &snap, t0 + Duration::from_millis(800));
        assert_eq!(h.len(), 2);
    }
}
