//! 日志管理、用量统计（/metrics）与运行速度/Strata 状态采集。

use super::*;

/// 日志目录（脚本日志默认落在这里）。
pub fn log_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let home = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    #[cfg(not(target_os = "windows"))]
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());
    PathBuf::from(format!("{}{}ai-launcher", home, std::path::MAIN_SEPARATOR))
}

/// 清理 log_dir 下修改时间早于 days 天的 .log，返回删除个数。days=0 不清理。
pub fn prune_logs(days: u32) -> usize {
    if days == 0 {
        return 0;
    }
    let dir = log_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(days as u64 * 86400))
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    let mut n = 0usize;
    for en in entries.flatten() {
        let p = en.path();
        if p.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if let Ok(md) = en.metadata() {
            if md.is_file()
                && md.modified().map(|m| m < cutoff).unwrap_or(false)
                && std::fs::remove_file(&p).is_ok()
            {
                n += 1;
            }
        }
    }
    n
}

/// 手动清空：删掉 log_dir 下全部 .log，返回删除个数。
pub fn clear_logs() -> usize {
    let dir = log_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut n = 0usize;
    for en in entries.flatten() {
        let p = en.path();
        if p.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if en.metadata().map(|m| m.is_file()).unwrap_or(false) && std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    n
}

/// 用量累计的落盘文件：`<日志目录>/usage.json`。
/// 启动器重启后接着累计，只有手动「清空用量」才归零。
fn usage_store_path() -> PathBuf {
    log_dir().join("usage.json")
}

#[derive(Clone, Default)]
pub struct ModelUsageRecord {
    pub name: String,
    pub engine: String,
    pub port: String,
    pub usage: TokenUsage,
    pub updated_at: u64,
}

#[derive(Clone, Default)]
pub(super) struct UsageState {
    /// 每个端口上一次读到的原始 /metrics 值（持久化，防外部模型常驻时重启启动器重复累计）
    pub(super) last: std::collections::HashMap<String, TokenUsage>,
    /// 累计总量（持久化）
    pub(super) totals: TokenUsage,
    /// 按模型/脚本名归档的累计用量（仅记录确实产生过用量的模型）
    pub(super) models: std::collections::HashMap<String, ModelUsageRecord>,
}

static USAGE_STATE: std::sync::OnceLock<std::sync::Mutex<UsageState>> = std::sync::OnceLock::new();

fn usage_state() -> &'static std::sync::Mutex<UsageState> {
    USAGE_STATE.get_or_init(|| std::sync::Mutex::new(load_usage_state()))
}

fn parse_token_usage(v: &serde_json::Value) -> TokenUsage {
    let get = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    TokenUsage {
        prompt: get("prompt"),
        cached: get("cached"),
        output: get("output"),
        draft: get("draft"),
        accepted: get("accepted"),
    }
}

fn token_usage_json(t: &TokenUsage) -> serde_json::Value {
    serde_json::json!({
        "prompt": t.prompt,
        "cached": t.cached,
        "output": t.output,
        "draft": t.draft,
        "accepted": t.accepted,
    })
}

pub(super) fn parse_usage_state_json(text: &str) -> UsageState {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return UsageState::default();
    };
    let totals = parse_token_usage(&v);
    let mut last = std::collections::HashMap::new();
    if let Some(obj) = v.get("last").and_then(|x| x.as_object()) {
        for (port, item) in obj {
            last.insert(port.clone(), parse_token_usage(item));
        }
    }
    let mut models = std::collections::HashMap::new();
    if let Some(obj) = v.get("models").and_then(|x| x.as_object()) {
        for (name, item) in obj {
            let usage = parse_token_usage(item);
            if !usage.has_any() {
                continue;
            }
            let engine = item
                .get("engine")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let port = item
                .get("port")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let updated_at = item.get("updated_at").and_then(|x| x.as_u64()).unwrap_or(0);
            models.insert(
                name.clone(),
                ModelUsageRecord {
                    name: name.clone(),
                    engine,
                    port,
                    usage,
                    updated_at,
                },
            );
        }
    }
    UsageState {
        last,
        totals,
        models,
    }
}

pub(super) fn serialize_usage_state(st: &UsageState) -> String {
    let mut last_map = serde_json::Map::new();
    for (port, u) in &st.last {
        last_map.insert(port.clone(), token_usage_json(u));
    }
    let mut models_map = serde_json::Map::new();
    for (name, rec) in &st.models {
        if !rec.usage.has_any() {
            continue;
        }
        models_map.insert(
            name.clone(),
            serde_json::json!({
                "engine": rec.engine,
                "port": rec.port,
                "updated_at": rec.updated_at,
                "prompt": rec.usage.prompt,
                "cached": rec.usage.cached,
                "output": rec.usage.output,
                "draft": rec.usage.draft,
                "accepted": rec.usage.accepted,
            }),
        );
    }
    let json = serde_json::json!({
        "prompt": st.totals.prompt,
        "cached": st.totals.cached,
        "output": st.totals.output,
        "draft": st.totals.draft,
        "accepted": st.totals.accepted,
        "last": last_map,
        "models": models_map,
    });
    serde_json::to_string_pretty(&json).unwrap_or_default()
}

fn load_usage_state() -> UsageState {
    let Ok(text) = std::fs::read_to_string(usage_store_path()) else {
        return UsageState::default();
    };
    parse_usage_state_json(&text)
}

fn save_usage_state(st: &UsageState) {
    let path = usage_store_path();
    let s = serialize_usage_state(st);
    if !s.is_empty() {
        let _ = crate::config::atomic_write(&path, s.as_bytes());
    }
}

pub(super) fn apply_usage_sample_for_model(
    st: &mut UsageState,
    port: &str,
    model_name: &str,
    engine: &str,
    u: TokenUsage,
) -> bool {
    let (dp, dc, dout, dd, da) = match st.last.get(port) {
        // 模型进程重启：任一单调累计计数器回落，这一段整个算新增
        Some(p)
            if u.prompt < p.prompt
                || u.cached < p.cached
                || u.output < p.output
                || u.draft < p.draft
                || u.accepted < p.accepted =>
        {
            (u.prompt, u.cached, u.output, u.draft, u.accepted)
        }
        Some(p) => (
            u.prompt.saturating_sub(p.prompt),
            u.cached.saturating_sub(p.cached),
            u.output.saturating_sub(p.output),
            u.draft.saturating_sub(p.draft),
            u.accepted.saturating_sub(p.accepted),
        ),
        // 第一次看到这个端口：从 0 开始记，这段也全算
        None => (u.prompt, u.cached, u.output, u.draft, u.accepted),
    };
    let delta_any = dp > 0 || dc > 0 || dout > 0 || dd > 0 || da > 0;
    let changed = delta_any || !st.last.contains_key(port);
    st.totals.prompt = st.totals.prompt.saturating_add(dp);
    st.totals.cached = st.totals.cached.saturating_add(dc);
    st.totals.output = st.totals.output.saturating_add(dout);
    st.totals.draft = st.totals.draft.saturating_add(dd);
    st.totals.accepted = st.totals.accepted.saturating_add(da);
    st.last.insert(port.to_string(), u);

    let mname = model_name.trim();
    if !mname.is_empty() && delta_any {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let rec = st.models.entry(mname.to_string()).or_insert_with(|| ModelUsageRecord {
            name: mname.to_string(),
            engine: engine.trim().to_string(),
            port: port.to_string(),
            usage: TokenUsage::default(),
            updated_at: now_secs,
        });
        if !engine.trim().is_empty() {
            rec.engine = engine.trim().to_string();
        }
        if !port.trim().is_empty() {
            rec.port = port.to_string();
        }
        rec.usage.prompt = rec.usage.prompt.saturating_add(dp);
        rec.usage.cached = rec.usage.cached.saturating_add(dc);
        rec.usage.output = rec.usage.output.saturating_add(dout);
        rec.usage.draft = rec.usage.draft.saturating_add(dd);
        rec.usage.accepted = rec.usage.accepted.saturating_add(da);
        rec.updated_at = now_secs;
    }
    changed
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn apply_usage_sample(st: &mut UsageState, port: &str, u: TokenUsage) -> bool {
    apply_usage_sample_for_model(st, port, "", "", u)
}

/// 把某端口本次读到的用量快照相对上次的增量累加进持久总量与指定模型记录，返回累计总量。
fn accumulate_usage_for_model(
    port: &str,
    model_name: &str,
    engine: &str,
    u: TokenUsage,
) -> Option<TokenUsage> {
    let mut st = usage_state().lock().unwrap_or_else(|e| e.into_inner());
    if apply_usage_sample_for_model(&mut st, port, model_name, engine, u) {
        save_usage_state(&st);
    }
    Some(st.totals.clone())
}

/// 读某端口的 /metrics，把「相对上次的增量」累加进持久总量与对应模型记录。
pub fn usage_tick_for_model(port: &str, model_name: &str, engine: &str) -> Option<TokenUsage> {
    let u = fetch_usage(port)?;
    accumulate_usage_for_model(port, model_name, engine, u)
}

/// 读某端口的 /metrics，把「相对上次的增量」累加进持久总量，返回累计总量。
/// 端口没开返回 None（不做任何累加）。调用方应按秒级节流，不要每帧无节制调用。
#[allow(dead_code)]
pub fn usage_tick(port: &str) -> Option<TokenUsage> {
    usage_tick_for_model(port, "", "")
}

/// 读 Strata 服务端口的 `/metrics/prometheus`（自动携带 Bearer API Key）并累加进持久总量与对应模型记录。
pub fn usage_tick_strata_for_model(
    port: &str,
    s: &ModelScript,
    model_name: &str,
) -> Option<TokenUsage> {
    let u = fetch_usage_strata(port, s)?;
    accumulate_usage_for_model(port, model_name, "strata", u)
}

/// 读 Strata 服务端口的 `/metrics/prometheus`（自动携带 Bearer API Key）并累加进持久总量。
#[allow(dead_code)]
pub fn usage_tick_strata(port: &str, s: &ModelScript) -> Option<TokenUsage> {
    usage_tick_strata_for_model(port, s, "")
}

/// 读模型库直启 Strata 服务的 `/metrics/prometheus`（按全局/端口/模型/preset 优先级自动携带 Bearer API Key）并累加进持久总量与对应模型记录。
pub fn usage_tick_strata_preset_for_model(
    port: &str,
    cache_id: &str,
    preset: &str,
    model_api_key: &str,
    no_api_key: bool,
    model_name: &str,
) -> Option<TokenUsage> {
    let u = fetch_usage_strata_preset(port, cache_id, preset, model_api_key, no_api_key)?;
    accumulate_usage_for_model(port, model_name, "strata", u)
}

/// 读模型库直启 Strata 服务的 `/metrics/prometheus`（按 preset 自动携带 Bearer API Key）并累加进持久总量。
#[allow(dead_code)]
pub fn usage_tick_strata_preset(
    port: &str,
    cache_id: &str,
    preset: &str,
    no_api_key: bool,
) -> Option<TokenUsage> {
    usage_tick_strata_preset_for_model(port, cache_id, preset, "", no_api_key, "")
}

/// 读取当前全局累计用量与所有有用量记录的模型列表（按最近更新时间降序、总 token 降序）。
pub fn all_model_usage() -> (TokenUsage, Vec<ModelUsageRecord>) {
    let st = usage_state().lock().unwrap_or_else(|e| e.into_inner());
    let mut list: Vec<ModelUsageRecord> = st
        .models
        .values()
        .filter(|r| r.usage.has_any())
        .cloned()
        .collect();
    list.sort_by(|a, b| {
        b.updated_at.cmp(&a.updated_at).then_with(|| {
            let ta = a.usage.prompt.saturating_add(a.usage.output);
            let tb = b.usage.prompt.saturating_add(b.usage.output);
            tb.cmp(&ta).then_with(|| a.name.cmp(&b.name))
        })
    });
    (st.totals.clone(), list)
}

/// 移除单个模型的用量记录，并从累计总量中扣减对应计数。
pub fn clear_model_usage(model_name: &str) {
    let mut st = usage_state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(removed) = st.models.remove(model_name) {
        st.totals.prompt = st.totals.prompt.saturating_sub(removed.usage.prompt);
        st.totals.cached = st.totals.cached.saturating_sub(removed.usage.cached);
        st.totals.output = st.totals.output.saturating_sub(removed.usage.output);
        st.totals.draft = st.totals.draft.saturating_sub(removed.usage.draft);
        st.totals.accepted = st.totals.accepted.saturating_sub(removed.usage.accepted);
        save_usage_state(&st);
    }
}

/// 把内存里的累计用量与各端口基线写盘（停止模型 / 退出启动器时调用）。
pub fn flush_usage() {
    let st = usage_state().lock().unwrap_or_else(|e| e.into_inner());
    save_usage_state(&st);
}

/// 清空累计用量及所有模型记录（保留每端口基线，之后只累加新增部分）。
pub fn clear_usage() {
    let mut st = usage_state().lock().unwrap_or_else(|e| e.into_inner());
    st.totals = TokenUsage::default();
    st.models.clear();
    save_usage_state(&st);
}

/// 从 llama-server 的 /metrics 读到的一次用量快照（该进程本次启动以来的累计）。
#[derive(Clone, Default)]
pub struct TokenUsage {
    pub prompt: u64,
    pub cached: u64,
    pub output: u64,
    pub draft: u64,
    pub accepted: u64,
}

impl TokenUsage {
    pub fn has_any(&self) -> bool {
        self.prompt > 0
            || self.cached > 0
            || self.output > 0
            || self.draft > 0
            || self.accepted > 0
    }
}

/// 解析 Prometheus 文本里的累计 token 用量（兼容 llama.cpp、Strata `/metrics/prometheus` 与 Strata `vllm:*`）。
pub(super) fn parse_usage_prometheus(body: &str) -> Option<TokenUsage> {
    let mut u_llama = TokenUsage::default();
    let mut u_vllm = TokenUsage::default();
    let mut strata_draft = 0u64;
    let mut strata_accepted = 0u64;
    // 至少认出一条指标才算解析成功：空响应/HTML 错误页之类一律当失败
    let mut hit_llama = false;
    let mut hit_vllm = false;
    let mut hit_strata_spec = false;
    for line in body.lines() {
        let line = line.trim();
        // 注释行（# HELP / # TYPE）和空行跳过
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((metric, raw)) = split_prometheus_metric_line(line) else { continue };
        // 值可能带小数点（0、123.0），一律 f64 解析后取整；解析不了说明不是指标行
        let Ok(v) = raw.parse::<f64>() else { continue };
        if !v.is_finite() || v < 0.0 {
            continue;
        }
        let v = v as u64;
        match metric {
            "llamacpp:prompt_tokens_total" => {
                u_llama.prompt = u_llama.prompt.saturating_add(v);
                hit_llama = true;
            }
            "llamacpp:prompt_tokens_cached_total" => {
                u_llama.cached = u_llama.cached.saturating_add(v);
                hit_llama = true;
            }
            "llamacpp:tokens_predicted_total" => {
                u_llama.output = u_llama.output.saturating_add(v);
                hit_llama = true;
            }
            "llamacpp:spec_decode_num_draft_tokens_total" => {
                u_llama.draft = u_llama.draft.saturating_add(v);
                hit_llama = true;
            }
            "llamacpp:spec_decode_num_accepted_tokens_total" => {
                u_llama.accepted = u_llama.accepted.saturating_add(v);
                hit_llama = true;
            }
            "strata:drafts_offered_total" => {
                strata_draft = strata_draft.saturating_add(v);
                hit_strata_spec = true;
            }
            "strata:drafts_accepted_total" => {
                strata_accepted = strata_accepted.saturating_add(v);
                hit_strata_spec = true;
            }
            "vllm:prompt_tokens_total" => {
                u_vllm.prompt = u_vllm.prompt.saturating_add(v);
                hit_vllm = true;
            }
            "vllm:prefix_cache_hits_total" => {
                u_vllm.cached = u_vllm.cached.saturating_add(v);
                hit_vllm = true;
            }
            "vllm:generation_tokens_total" => {
                u_vllm.output = u_vllm.output.saturating_add(v);
                hit_vllm = true;
            }
            "vllm:spec_decode_num_draft_tokens_total" => {
                u_vllm.draft = u_vllm.draft.saturating_add(v);
                hit_vllm = true;
            }
            "vllm:spec_decode_num_accepted_tokens_total" => {
                u_vllm.accepted = u_vllm.accepted.saturating_add(v);
                hit_vllm = true;
            }
            _ => {}
        }
    }
    if hit_llama {
        if hit_strata_spec && u_llama.draft == 0 && u_llama.accepted == 0 {
            u_llama.draft = strata_draft;
            u_llama.accepted = strata_accepted;
        }
        Some(u_llama)
    } else if hit_vllm {
        if hit_strata_spec && u_vllm.draft == 0 && u_vllm.accepted == 0 {
            u_vllm.draft = strata_draft;
            u_vllm.accepted = strata_accepted;
        }
        Some(u_vllm)
    } else if hit_strata_spec {
        Some(TokenUsage {
            draft: strata_draft,
            accepted: strata_accepted,
            ..Default::default()
        })
    } else {
        None
    }
}

/// 从 Strata 0.2.32+ `GET /metrics?format=prometheus` / `/metrics/prometheus` 提取实时解码速率、预填充均值速率及最近请求专家命中率。
pub(super) fn parse_strata_prometheus_live(
    body: &str,
) -> Option<(Option<f64>, Option<f64>, Option<f64>)> {
    let mut live_tok_s: Option<f64> = None;
    let mut live_prefill_tok_s_mean: Option<f64> = None;
    let mut last_hit_rate: Option<f64> = None;
    let mut hit = false;
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((metric, raw)) = split_prometheus_metric_line(line) else {
            continue;
        };
        let Ok(v) = raw.parse::<f64>() else {
            continue;
        };
        if !v.is_finite() || v < 0.0 {
            continue;
        }
        match metric {
            "strata:live_tok_s" => {
                live_tok_s = Some(v);
                hit = true;
            }
            "strata:live_prefill_tok_s_mean" => {
                live_prefill_tok_s_mean = Some(v);
                hit = true;
            }
            "strata:last_hit_rate" => {
                last_hit_rate = Some(v);
                hit = true;
            }
            _ => {}
        }
    }
    hit.then_some((live_tok_s, live_prefill_tok_s_mean, last_hit_rate))
}

/// 读一个端口的 /metrics（Prometheus 文本），解析累计 token。
/// 端口没开 / 未实现 metrics（HTTP 501）/ 解析失败时返回 None。
pub fn fetch_usage(port: &str) -> Option<TokenUsage> {
    if let Some(body) = http_get(port, "/metrics") {
        if let Some(u) = parse_usage_prometheus(&body) {
            return Some(u);
        }
    }
    // 兜底：无鉴权 Strata（如模型库直启）暴露在 /metrics/prometheus
    let body = http_get(port, "/metrics/prometheus")?;
    parse_usage_prometheus(&body)
}

/// 读取 Strata 运行配置 JSON 里的有效 `api_key`（排除 `"none"` 和空串）。
fn strata_config_api_key(s: &ModelScript) -> Option<String> {
    let content = s.read_content();
    let script_dir = s.path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let cfg_path = super::strata_run_config_path(&content, script_dir)?;
    let raw = std::fs::read_to_string(&cfg_path).ok()?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    match v.get("api_key") {
        Some(serde_json::Value::String(k)) => {
            let t = k.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(t.to_string())
            }
        }
        Some(serde_json::Value::Array(arr)) => arr.iter().find_map(|x| {
            let t = x.as_str()?.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(t.to_string())
            }
        }),
        _ => None,
    }
}

type StrataKeyCacheMap = std::collections::HashMap<String, (Option<String>, std::time::Instant)>;
type StrataPresetKeyCacheMap =
    std::collections::HashMap<(String, String), (Option<String>, std::time::Instant)>;

fn strata_script_key_cache() -> &'static std::sync::Mutex<StrataKeyCacheMap> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<StrataKeyCacheMap>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn strata_preset_key_cache() -> &'static std::sync::Mutex<StrataPresetKeyCacheMap> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<StrataPresetKeyCacheMap>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 提取脚本非注释命令行中内联的 `--api-key <val>` / `--api-key=<val>`（支持变量展开与引号）。
pub fn extract_inline_api_key(content: &str) -> Option<String> {
    for raw in content.lines() {
        if super::tune::is_script_comment(raw) {
            continue;
        }
        let toks = super::tune::split_cmd_tokens(raw);
        for (i, tok) in toks.iter().enumerate() {
            let low = tok.to_ascii_lowercase();
            let raw_val = if let Some(rest) = low.strip_prefix("--api-key=") {
                &tok[tok.len() - rest.len()..]
            } else if low == "--api-key" {
                match toks.get(i + 1) {
                    Some(v) if !v.starts_with('-') && v != "^" && v != "\\" => v.as_str(),
                    _ => continue,
                }
            } else {
                continue;
            };
            let expanded = super::tune::expand_script_vars(raw_val, content, None);
            let k = expanded.trim();
            if !k.is_empty() && super::valid_api_key(k) {
                return Some(k.to_string());
            }
        }
    }
    None
}

/// 检测脚本非注释命令行是否显式指定了 `--no-api-key`。
pub fn script_has_no_api_key(content: &str) -> bool {
    for raw in content.lines() {
        if super::tune::is_script_comment(raw) {
            continue;
        }
        let toks = super::tune::split_cmd_tokens(raw);
        if toks.iter().any(|t| t.eq_ignore_ascii_case("--no-api-key")) {
            return true;
        }
    }
    false
}

/// 零子进程快速读取脚本已知的 Strata API Key（设置页全局 Key → @api_key → 命令行内联 --api-key → --no-api-key 短路 → 运行配置 JSON → 端口登记 → 正缓存）。
fn strata_fast_api_key(s: &ModelScript, port: &str) -> Option<String> {
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    if let Some(fixed) = super::read_meta(&s.path, "@api_key") {
        let t = fixed.trim();
        if !t.is_empty() && super::valid_api_key(t) {
            return Some(t.to_string());
        }
    }
    let content = s.read_content();
    if let Some(inline_key) = extract_inline_api_key(&content) {
        return Some(inline_key);
    }
    if script_has_no_api_key(&content) {
        return None;
    }
    if let Some(cfg_key) = strata_config_api_key(s) {
        if super::valid_api_key(&cfg_key) {
            return Some(cfg_key);
        }
    }
    if let Some(pk) = port_api_key(port) {
        return Some(pk);
    }
    let key_id = super::script_key(s);
    let g = strata_script_key_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some((Some(k), _)) = g.get(&key_id) {
        return Some(k.clone());
    }
    None
}

/// 零子进程快速读取模型库直启 Strata 已知 API Key（全局 Key → `--no-api-key` 短路 → 端口登记 → 模型 api_key → 正缓存）。
fn strata_fast_api_key_preset_with_key(
    cache_id: &str,
    preset: &str,
    port: &str,
    model_api_key: &str,
    no_api_key: bool,
) -> Option<String> {
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    if no_api_key {
        return None;
    }
    if let Some(pk) = port_api_key(port) {
        return Some(pk);
    }
    let mk = model_api_key.trim();
    if !mk.is_empty() && super::valid_api_key(mk) {
        return Some(mk.to_string());
    }
    let g = strata_preset_key_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some((Some(k), _)) = g.get(&(cache_id.to_string(), preset.to_string())) {
        return Some(k.clone());
    }
    None
}

#[cfg(test)]
fn strata_fast_api_key_preset(
    cache_id: &str,
    preset: &str,
    port: &str,
    no_api_key: bool,
) -> Option<String> {
    strata_fast_api_key_preset_with_key(cache_id, preset, port, "", no_api_key)
}

/// 缓存每个 Strata 脚本对应的 API Key（含负缓存 30s），避免无 preset 或免鉴权服务反复 spawn `strata.cmd`。
fn strata_api_key_cached(s: &ModelScript, force_refresh: bool) -> Option<String> {
    // 最优先：设置页全局固定的 Strata API Key
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    // 其次：脚本头里手写的固定 @api_key（读文件微秒级）
    if let Some(fixed) = super::read_meta(&s.path, "@api_key") {
        let t = fixed.trim();
        if !t.is_empty() && super::valid_api_key(t) {
            return Some(t.to_string());
        }
    }
    // 再次：脚本命令行内联 --api-key，以及运行配置 JSON 里的 api_key
    let content = s.read_content();
    if let Some(inline_key) = extract_inline_api_key(&content) {
        return Some(inline_key);
    }
    if script_has_no_api_key(&content) {
        return None;
    }
    if let Some(cfg_key) = strata_config_api_key(s) {
        if super::valid_api_key(&cfg_key) {
            return Some(cfg_key);
        }
    }
    let map = strata_script_key_cache();
    let key_id = super::script_key(s);
    let ttl = std::time::Duration::from_secs(30);
    {
        let g = map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached, at)) = g.get(&key_id) {
            match cached {
                Some(k) if !force_refresh => return Some(k.clone()),
                None if at.elapsed() < ttl => return None,
                _ => {}
            }
        }
    }
    let fresh = strata_api_key(s);
    map.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key_id, (fresh.clone(), std::time::Instant::now()));
    fresh
}

/// 缓存按 preset 名读取的 Strata API Key（含负缓存 30s，供模型库直启 Strata 使用）。
/// 缓存键必须同时包含 `cache_id` 与 `preset`，避免同一模型切换 preset 时复用旧 Key 或被负缓存屏蔽。
fn strata_api_key_by_preset_cached(cache_id: &str, preset: &str, force_refresh: bool) -> Option<String> {
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    let map = strata_preset_key_cache();
    let key = (cache_id.to_string(), preset.to_string());
    let ttl = std::time::Duration::from_secs(30);
    {
        let g = map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached, at)) = g.get(&key) {
            match cached {
                Some(k) if !force_refresh => return Some(k.clone()),
                None if at.elapsed() < ttl => return None,
                _ => {}
            }
        }
    }
    let fresh = strata_api_key_for_preset(preset);
    map.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, (fresh.clone(), std::time::Instant::now()));
    fresh
}

/// 读 Strata 服务的 `/metrics/prometheus`（404 时兼容 `/metrics?format=prometheus`），自动鉴权并仅在 401/403 时刷新 Key。
pub fn fetch_usage_strata(port: &str, s: &ModelScript) -> Option<TokenUsage> {
    let fetch_with = |tok: Option<&str>| -> Result<Option<TokenUsage>, u16> {
        match http_get_auth_status(port, "/metrics/prometheus", tok) {
            Ok(body) => Ok(parse_usage_prometheus(&body)),
            Err(404) => match http_get_auth_status(port, "/metrics?format=prometheus", tok) {
                Ok(body) => Ok(parse_usage_prometheus(&body)),
                Err(code) => Err(code),
            },
            Err(code) => Err(code),
        }
    };
    let key = strata_fast_api_key(s, port);
    match fetch_with(key.as_deref()) {
        Ok(u) => u,
        Err(401 | 403) if strata_preset_from_script(s).is_some() => {
            let fresh = strata_api_key_cached(s, key.is_some());
            if fresh != key {
                fetch_with(fresh.as_deref()).ok().flatten()
            } else {
                None
            }
        }
        Err(_) => None,
    }
}

/// 读模型库直启 Strata 服务的 `/metrics/prometheus`（404 时兼容 `/metrics?format=prometheus`），仅在 401/403 且未显式 `--no-api-key` 时刷新 Key。
pub fn fetch_usage_strata_preset(
    port: &str,
    cache_id: &str,
    preset: &str,
    model_api_key: &str,
    no_api_key: bool,
) -> Option<TokenUsage> {
    let fetch_with = |tok: Option<&str>| -> Result<Option<TokenUsage>, u16> {
        match http_get_auth_status(port, "/metrics/prometheus", tok) {
            Ok(body) => Ok(parse_usage_prometheus(&body)),
            Err(404) => match http_get_auth_status(port, "/metrics?format=prometheus", tok) {
                Ok(body) => Ok(parse_usage_prometheus(&body)),
                Err(code) => Err(code),
            },
            Err(code) => Err(code),
        }
    };
    let key = strata_fast_api_key_preset_with_key(cache_id, preset, port, model_api_key, no_api_key);
    match fetch_with(key.as_deref()) {
        Ok(u) => u,
        Err(401 | 403) if !no_api_key => {
            let fresh = strata_api_key_by_preset_cached(cache_id, preset, key.is_some());
            if fresh != key {
                fetch_with(fresh.as_deref()).ok().flatten()
            } else {
                None
            }
        }
        Err(_) => None,
    }
}

/// 从 /metrics 原始文本解析出的 llama-server 浮点计数与速率。
#[derive(Clone, Default, Debug)]
pub(super) struct LlamaMetricsRaw {
    pub prompt_tokens: f64,
    pub prompt_seconds: f64,
    pub prompt_tps: f64,
    pub predicted_tokens: f64,
    pub predicted_seconds: f64,
    pub predicted_tps: f64,
    pub draft_tokens: f64,
    pub accepted_tokens: f64,
    pub requests_processing: Option<u64>,
    pub requests_deferred: Option<u64>,
    pub kv_cache_usage_ratio: Option<f64>,
    pub kv_cache_tokens: Option<u64>,
}

/// 解析 llama-server `/metrics` 的 Prometheus 文本（纯函数，便于单测）。
pub(super) fn parse_llama_metrics_text(body: &str) -> Option<LlamaMetricsRaw> {
    let mut r = LlamaMetricsRaw::default();
    let mut hit = false;
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((metric, raw)) = split_prometheus_metric_line(line) else { continue };
        let Ok(v) = raw.parse::<f64>() else { continue };
        if !v.is_finite() || v < 0.0 {
            continue;
        }
        match metric {
            "llamacpp:prompt_tokens_total" => r.prompt_tokens += v,
            "llamacpp:prompt_seconds_total" => r.prompt_seconds += v,
            "llamacpp:prompt_tokens_seconds" => r.prompt_tps = v,
            "llamacpp:tokens_predicted_total" => r.predicted_tokens += v,
            "llamacpp:tokens_predicted_seconds_total" => r.predicted_seconds += v,
            "llamacpp:predicted_tokens_seconds" => r.predicted_tps = v,
            "llamacpp:spec_decode_num_draft_tokens_total" => r.draft_tokens += v,
            "llamacpp:spec_decode_num_accepted_tokens_total" => r.accepted_tokens += v,
            "llamacpp:requests_processing" => {
                r.requests_processing = Some(v.round().max(0.0) as u64);
            }
            "llamacpp:requests_deferred" => {
                r.requests_deferred = Some(v.round().max(0.0) as u64);
            }
            "llamacpp:kv_cache_usage_ratio" => {
                r.kv_cache_usage_ratio = Some(v.clamp(0.0, 1.0));
            }
            "llamacpp:kv_cache_tokens" => {
                r.kv_cache_tokens = Some(v.round().max(0.0) as u64);
            }
            _ => continue,
        }
        hit = true;
    }
    if hit {
        Some(r)
    } else {
        None
    }
}

#[derive(Clone, Default)]
struct LlamaSpeedPrev {
    prompt_tokens: f64,
    prompt_seconds: f64,
    predicted_tokens: f64,
    predicted_seconds: f64,
    last_prompt_tps: f64,
    last_eval_tps: f64,
}

static LLAMA_SPEED_PREV: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, LlamaSpeedPrev>>,
> = std::sync::OnceLock::new();

fn llama_speed_prev() -> &'static std::sync::Mutex<std::collections::HashMap<String, LlamaSpeedPrev>> {
    LLAMA_SPEED_PREV.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 将原始 `/metrics` 数据结合上一轮计数差值转为 `RuntimeStats`。
/// 优先取最近一次请求的增量速度，其次退回进程累计平均速度（`tokens_total / seconds_total`），
/// 最后再退回 `*_tokens_seconds`（规避部分 llama.cpp 版本空闲时该 gauge 归零的问题）。
pub(super) fn runtime_stats_from_metrics(port: &str, raw: &LlamaMetricsRaw) -> RuntimeStats {
    let (mut p_tps, mut e_tps) = {
        let mut map = llama_speed_prev().lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(port.to_string()).or_default();
        // 计数或累计耗时回落说明模型重启了，清掉旧缓存
        if raw.prompt_tokens < entry.prompt_tokens
            || raw.predicted_tokens < entry.predicted_tokens
            || raw.prompt_seconds < entry.prompt_seconds
            || raw.predicted_seconds < entry.predicted_seconds
        {
            *entry = LlamaSpeedPrev::default();
        }
        let dp = raw.prompt_tokens - entry.prompt_tokens;
        let dps = raw.prompt_seconds - entry.prompt_seconds;
        if dp > 0.0 && dps > 0.0 {
            let r = dp / dps;
            if r.is_finite() {
                entry.last_prompt_tps = r;
            }
        }
        let de = raw.predicted_tokens - entry.predicted_tokens;
        let des = raw.predicted_seconds - entry.predicted_seconds;
        if de > 0.0 && des > 0.0 {
            let r = de / des;
            if r.is_finite() {
                entry.last_eval_tps = r;
            }
        }
        entry.prompt_tokens = raw.prompt_tokens;
        entry.prompt_seconds = raw.prompt_seconds;
        entry.predicted_tokens = raw.predicted_tokens;
        entry.predicted_seconds = raw.predicted_seconds;
        (entry.last_prompt_tps, entry.last_eval_tps)
    };

    if !p_tps.is_finite() || p_tps <= 0.0 {
        if raw.prompt_tokens > 0.0 && raw.prompt_seconds > 0.0 {
            let r = raw.prompt_tokens / raw.prompt_seconds;
            if r.is_finite() {
                p_tps = r;
            }
        } else if raw.prompt_tps.is_finite() && raw.prompt_tps > 0.0 {
            p_tps = raw.prompt_tps;
        }
    }
    if !e_tps.is_finite() || e_tps <= 0.0 {
        if raw.predicted_tokens > 0.0 && raw.predicted_seconds > 0.0 {
            let r = raw.predicted_tokens / raw.predicted_seconds;
            if r.is_finite() {
                e_tps = r;
            }
        } else if raw.predicted_tps.is_finite() && raw.predicted_tps > 0.0 {
            e_tps = raw.predicted_tps;
        }
    }

    let prompt_tps_opt = (p_tps.is_finite() && p_tps > 0.0).then_some(p_tps);
    let eval_tps_opt = (e_tps.is_finite() && e_tps > 0.0).then_some(e_tps);
    let prompt_speed = prompt_tps_opt
        .map(|v| format!("{:.1} t/s", v))
        .unwrap_or_default();
    let eval_speed = eval_tps_opt
        .map(|v| format!("{:.1} t/s", v))
        .unwrap_or_default();
    let draft_accept = if raw.draft_tokens > 0.0 {
        let ratio = raw.accepted_tokens / raw.draft_tokens;
        if ratio.is_finite() && ratio >= 0.0 {
            format!("{:.1}%", ratio.clamp(0.0, 1.0) * 100.0)
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    RuntimeStats {
        prompt_speed,
        eval_speed,
        draft_accept,
        kv_ctx: String::new(),
        prompt_tps: prompt_tps_opt,
        eval_tps: eval_tps_opt,
        prompt_tokens_total: (raw.prompt_tokens > 0.0).then_some(raw.prompt_tokens.round() as u64),
        predicted_tokens_total: (raw.predicted_tokens > 0.0)
            .then_some(raw.predicted_tokens.round() as u64),
        draft_offered: (raw.draft_tokens > 0.0).then_some(raw.draft_tokens.round() as u64),
        draft_accepted: (raw.draft_tokens > 0.0).then_some(
            (raw.accepted_tokens.round() as u64).min(raw.draft_tokens.round() as u64),
        ),
        requests_processing: raw.requests_processing,
        requests_deferred: raw.requests_deferred,
        kv_cache_usage_ratio: raw.kv_cache_usage_ratio,
        kv_cache_tokens: raw.kv_cache_tokens,
        ..Default::default()
    }
}

/// 解析 llama-server `/props` JSON，提取 `(n_ctx, total_slots, model_alias)`。
pub(super) fn parse_llama_props_json(body: &str) -> (Option<u64>, Option<u64>, String) {
    // 兼容 chunked 传输：截取最外层 JSON 对象
    let slice = match (body.find('{'), body.rfind('}')) {
        (Some(a), Some(b)) if a < b => &body[a..=b],
        _ => body,
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(slice) else {
        return (None, None, String::new());
    };
    let n_ctx = v
        .get("default_generation_settings")
        .and_then(|g| g.get("n_ctx"))
        .and_then(|x| x.as_u64())
        .or_else(|| v.get("n_ctx").and_then(|x| x.as_u64()))
        .filter(|&n| n > 0);
    let total_slots = v
        .get("total_slots")
        .and_then(|x| x.as_u64())
        .filter(|&n| n > 0);
    let alias_raw = v
        .get("model_alias")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let model_alias = match alias_raw {
        Some(a) => a.to_string(),
        None => v
            .get("model_path")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_default(),
    };
    (n_ctx, total_slots, model_alias)
}

/// 通过 HTTP `/metrics`（以及 `/props`）实时抓取运行中 llama-server 的速度/草稿接受率/KV 上下文/槽位/请求计数。
/// 应在后台线程调用，不要在 UI 主线程同步调用。
pub fn fetch_llama_runtime_stats(port: &str) -> Option<RuntimeStats> {
    let mut stats = http_get(port, "/metrics")
        .and_then(|body| parse_llama_metrics_text(&body))
        .map(|raw| runtime_stats_from_metrics(port, &raw))
        .unwrap_or_default();
    if let Some(props_body) = http_get(port, "/props") {
        let (n_ctx, total_slots, model_alias) = parse_llama_props_json(&props_body);
        if let Some(n) = n_ctx {
            stats.n_ctx = Some(n);
            stats.kv_ctx = format_ctx_tokens(n);
        }
        if total_slots.is_some() {
            stats.total_slots = total_slots;
        }
        if !model_alias.is_empty() {
            stats.model_alias = model_alias;
        }
    }
    if stats.prompt_speed.is_empty()
        && stats.eval_speed.is_empty()
        && stats.draft_accept.is_empty()
        && stats.kv_ctx.is_empty()
        && stats.n_ctx.is_none()
        && stats.total_slots.is_none()
        && stats.requests_processing.is_none()
        && stats.kv_cache_usage_ratio.is_none()
        && stats.model_alias.is_empty()
    {
        None
    } else {
        Some(stats)
    }
}

/// 按端口登记 llama.cpp 的 Bearer API Key（启用 `--api-key` 时供 `/metrics` 与 `/props` 自动鉴权）。
static PORT_API_KEYS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, String>>,
> = std::sync::OnceLock::new();

pub(super) fn set_port_api_key(port: &str, key: &str) {
    let p = super::normalize_port_token(port);
    if p.is_empty() {
        return;
    }
    let map = PORT_API_KEYS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
    let k = key.trim();
    if k.is_empty() {
        g.remove(&p);
    } else {
        g.insert(p, k.to_string());
    }
}

fn port_api_key(port: &str) -> Option<String> {
    let p = super::normalize_port_token(port);
    if p.is_empty() {
        return None;
    }
    PORT_API_KEYS
        .get()?
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&p)
        .cloned()
}

/// 读取当前端口登记的 Bearer API Key（供 UI「复制 Token」与快捷对话复用）。
pub fn port_api_key_for(port: &str) -> Option<String> {
    port_api_key(port)
}

/// 清除指定端口缓存的 Bearer API Key（服务停止或外部退出时调用）。
pub fn clear_port_api_key(port: &str) {
    set_port_api_key(port, "");
}

/// 对本机端口发一个极简 HTTP GET，只返回 200 响应体；连不上/非 200 一律 None。
/// 若该端口登记了 API Key，自动附带 `Authorization: Bearer <key>`。
fn http_get(port: &str, path: &str) -> Option<String> {
    let key = port_api_key(port);
    http_get_auth(port, path, key.as_deref())
}

/// 带可选 `Authorization: Bearer <token>` 头的极简 HTTP GET（只返回 200 响应体）。
fn http_get_auth(port: &str, path: &str, bearer: Option<&str>) -> Option<String> {
    http_get_auth_status(port, path, bearer).ok()
}

/// 从原始 HTTP 响应字节缓冲区中跳过所有 `1xx` 临时响应头，定位最终响应头的起始/正文起始位置、状态码、是否 chunked 以及可选总字节数。
pub(super) fn find_final_http_header_block(
    buf: &[u8],
) -> Option<(usize, usize, u16, bool, Option<usize>)> {
    let mut off = 0usize;
    for _ in 0..8 {
        let rel = buf.get(off..)?.windows(4).position(|w| w == b"\r\n\r\n")?;
        let hdr_end = off + rel;
        let body_start = hdr_end + 4;
        let header = String::from_utf8_lossy(&buf[off..hdr_end]);
        let status = header
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .unwrap_or(0);
        if (100..200).contains(&status) {
            off = body_start;
            continue;
        }
        let is_chunked = crate::router::headers_have_chunked(&header);
        let mut expected_total = None;
        if !is_chunked {
            for line in header.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        if let Ok(len) = v.trim().parse::<usize>() {
                            expected_total = Some(body_start.saturating_add(len));
                        }
                    }
                }
            }
        }
        return Some((off, body_start, status, is_chunked, expected_total));
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum HttpHeaderReadErr {
    Cancelled,
    TooLarge,
    Eof,
    Io(String),
}

/// 有界读取 HTTP 响应状态行与响应头（单行与总计均不超过 64 KiB），自动跳过最多 8 段 `1xx` 临时响应。
/// 当 `stop` 为 `Some` 时会在 `WouldBlock`/`TimedOut` 上轮询取消标志。
pub(super) fn read_http_status_and_headers_capped<R: std::io::BufRead>(
    reader: &mut R,
    stop: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(u16, String, String), HttpHeaderReadErr> {
    use std::io::{BufRead, Read};
    use std::sync::atomic::Ordering;

    const MAX_HEADER_BYTES: usize = 64 * 1024;

    let read_bounded_line = |r: &mut R,
                             buf: &mut Vec<u8>,
                             max_len: usize,
                             stop: Option<&std::sync::atomic::AtomicBool>|
     -> Result<usize, HttpHeaderReadErr> {
        buf.clear();
        loop {
            if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                return Err(HttpHeaderReadErr::Cancelled);
            }
            let remain = (max_len + 1).saturating_sub(buf.len()) as u64;
            match r.take(remain).read_until(b'\n', buf) {
                Ok(0) => return Ok(buf.len()),
                Ok(_) => {
                    if buf.len() > max_len {
                        return Err(HttpHeaderReadErr::TooLarge);
                    }
                    return Ok(buf.len());
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e)
                    if stop.is_some()
                        && matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                {
                    if buf.len() > max_len {
                        return Err(HttpHeaderReadErr::TooLarge);
                    }
                    continue;
                }
                Err(e) => return Err(HttpHeaderReadErr::Io(e.to_string())),
            }
        }
    };

    let mut line_buf = Vec::with_capacity(256);
    for _ in 0..8 {
        let n = read_bounded_line(reader, &mut line_buf, MAX_HEADER_BYTES, stop)?;
        if n == 0 {
            return Err(HttpHeaderReadErr::Eof);
        }
        let status_line = String::from_utf8_lossy(&line_buf).into_owned();
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        let mut resp_headers = String::new();
        loop {
            let hn = read_bounded_line(reader, &mut line_buf, MAX_HEADER_BYTES, stop)?;
            if hn == 0 {
                break;
            }
            let h = String::from_utf8_lossy(&line_buf);
            if h.trim().is_empty() {
                break;
            }
            resp_headers.push_str(&h);
            if resp_headers.len() > MAX_HEADER_BYTES {
                return Err(HttpHeaderReadErr::TooLarge);
            }
        }
        if (100..200).contains(&status) {
            continue;
        }
        return Ok((status, status_line, resp_headers));
    }
    Err(HttpHeaderReadErr::TooLarge)
}

/// 带可选 `Authorization: Bearer <token>` 头的极简 HTTP GET：200 返回 `Ok(body)`，非 200 返回 HTTP 状态码 `Err(code)`（连接/读取失败返回 `Err(0)`）。
fn http_get_auth_status(port: &str, path: &str, bearer: Option<&str>) -> Result<String, u16> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::{Duration, Instant};

    let port = normalize_port_token(port);
    if port.is_empty() || port.parse::<u16>().ok().is_none_or(|p| p == 0) {
        return Err(0u16);
    }
    let addr = format!("127.0.0.1:{}", port);
    let sock: SocketAddr = addr.parse().map_err(|_| 0u16)?;
    // 端口没开时本机可能丢包而不是回 RST，所以必须带超时，不能裸 connect
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_millis(500)).map_err(|_| 0u16)?;
    stream
        .set_read_timeout(Some(Duration::from_millis(800)))
        .map_err(|_| 0u16)?;
    // 写也设个上限，避免对端不读时卡住调用线程
    stream
        .set_write_timeout(Some(Duration::from_millis(800)))
        .map_err(|_| 0u16)?;

    let auth_hdr = match bearer
        .map(|k| k.trim().replace(['\r', '\n'], ""))
        .filter(|k| !k.is_empty())
    {
        Some(k) => format!("Authorization: Bearer {}\r\n", k),
        None => String::new(),
    };
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{}Connection: close\r\n\r\n",
        path, port, auth_hdr
    );
    stream.write_all(req.as_bytes()).map_err(|_| 0u16)?;

    // 对端不一定按 Connection: close 收尾，读超时后 read_to_end 会返回 Err；
    // 如果响应头带 Content-Length 或 Transfer-Encoding: chunked，读完后立刻返回，避免傻等 800ms 读超时。
    // 仅在响应体确认完整时才返回 Ok(body)，超时/读错/截断一律返回 Err(0)，防止 Prometheus 计数器变小引发误重启或重复累计。
    const MAX_RESP_BYTES: usize = 4 * 1024 * 1024;
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut parsed_hdr: Option<(usize, usize, u16, bool, Option<usize>)> = None;
    loop {
        let Some(remaining_time) = deadline.checked_duration_since(Instant::now()) else {
            return Err(0);
        };
        if remaining_time.is_zero() {
            return Err(0);
        }
        let _ = stream.set_read_timeout(Some(remaining_time.min(Duration::from_millis(800))));
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                let remain = MAX_RESP_BYTES.saturating_sub(buf.len());
                if remain == 0 || n > remain {
                    return Err(0);
                }
                buf.extend_from_slice(&tmp[..n]);
                if parsed_hdr.is_none() {
                    parsed_hdr = find_final_http_header_block(&buf);
                }
                if let Some((_, hend, _, is_chunked, expected_total)) = parsed_hdr {
                    if expected_total.is_some_and(|total| buf.len() >= total) {
                        break;
                    }
                    if is_chunked && chunked_body_complete(&buf[hend..]) {
                        break;
                    }
                }
                if buf.len() >= MAX_RESP_BYTES {
                    return Err(0);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(0),
        }
    }
    let Some((_, hend, status, is_chunked, expected_total)) =
        parsed_hdr.or_else(|| find_final_http_header_block(&buf))
    else {
        return Err(0);
    };
    if status != 200 {
        return Err(status);
    }
    if let Some(total) = expected_total {
        if buf.len() < total {
            return Err(0);
        }
    } else if is_chunked && !chunked_body_complete(&buf[hend..]) {
        return Err(0);
    }
    let body_end = expected_total.map_or(buf.len(), |t| t.min(buf.len()).max(hend));
    let raw_body = &buf[hend..body_end];
    if is_chunked {
        Ok(decode_chunked_body_bytes(raw_body))
    } else {
        Ok(String::from_utf8_lossy(raw_body).into_owned())
    }
}

/// 判断 HTTP/1.1 chunked 响应体是否已完整收到（兼容 chunk 扩展与 HTTP Trailer）。
pub(super) fn chunked_body_complete(body: &[u8]) -> bool {
    matches!(
        crate::router::decode_chunked_bytes(body, 4 * 1024 * 1024),
        crate::router::ChunkDecode::Complete(_)
    )
}

/// 解析一行 Prometheus 指标，支持 `{label="带空格或}"}` 引号转义标签。
fn split_prometheus_metric_line(line: &str) -> Option<(&str, &str)> {
    if let Some(brace) = line.find('{') {
        let metric = line[..brace].trim();
        let mut in_quotes = false;
        let mut escaped = false;
        let mut close_rel = None;
        for (i, b) in line[brace + 1..].bytes().enumerate() {
            if escaped {
                escaped = false;
                continue;
            }
            if in_quotes {
                if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_quotes = false;
                }
            } else if b == b'"' {
                in_quotes = true;
            } else if b == b'}' {
                close_rel = Some(i);
                break;
            }
        }
        let close = close_rel?;
        let rest = line[brace + 1 + close + 1..].trim_start();
        let val = rest.split_whitespace().next()?;
        if metric.is_empty() {
            None
        } else {
            Some((metric, val))
        }
    } else {
        let mut it = line.split_whitespace();
        let metric = it.next()?;
        let val = it.next()?;
        Some((metric, val))
    }
}

/// 供快速对话测试使用的 Strata API Key 解析包装。
pub fn resolve_strata_api_key(s: &ModelScript) -> Option<String> {
    let port = port_override_for(&script_key(s)).unwrap_or_else(|| s.port.clone());
    strata_fast_api_key(s, &port).or_else(|| strata_api_key_cached(s, false))
}

/// 供模型库直启 Strata 快速对话测试使用的 preset API Key 解析包装。
pub fn resolve_strata_preset_key(cache_id: &str, preset: &str) -> Option<String> {
    strata_api_key_by_preset_cached(cache_id, preset, false)
}

/// 轻量对话测试（烟雾测试）的返回结果。
#[derive(Clone, Default, Debug, PartialEq)]
pub struct QuickChatReply {
    pub content: String,
    pub reasoning: String,
    pub elapsed_ms: u64,
    pub completion_tokens: u64,
    pub tps: Option<f64>,
    pub prompt_tps: Option<f64>,
}

/// 解析 OpenAI `/v1/chat/completions` JSON 响应体（纯函数，便于单测）。
pub fn parse_quick_chat_json(body: &str, elapsed_ms: u64) -> Result<QuickChatReply, String> {
    let slice = match (body.find('{'), body.rfind('}')) {
        (Some(a), Some(b)) if a < b => &body[a..=b],
        _ => body.trim(),
    };
    let v: serde_json::Value = serde_json::from_str(slice)
        .map_err(|e| crate::tf!("响应 JSON 解析失败：{}", e))?;
    if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
        let msg = err
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                err.get("message")
                    .and_then(|m| m.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| err.to_string());
        return Err(msg);
    }
    let msg = v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"));
    let content = msg
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let reasoning = msg
        .and_then(|m| {
            m.get("reasoning_content")
                .and_then(|s| s.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    m.get("reasoning")
                        .and_then(|s| s.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
        })
        .unwrap_or("")
        .to_string();
    let completion_tokens = v
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(|n| n.as_u64())
        .or_else(|| v.get("timings").and_then(|t| t.get("predicted_n")).and_then(|n| n.as_u64()))
        .unwrap_or(0);
    let tps = v
        .get("timings")
        .and_then(|t| t.get("predicted_per_second"))
        .and_then(|n| n.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0)
        .or(if completion_tokens > 0 && elapsed_ms > 0 {
            Some(completion_tokens as f64 / (elapsed_ms as f64 / 1000.0))
        } else {
            None
        });
    let prompt_tps = v
        .get("timings")
        .and_then(|t| t.get("prompt_per_second"))
        .and_then(|n| n.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    if content.is_empty() && reasoning.is_empty() {
        return Err(crate::i18n::t("模型返回了空内容").to_string());
    }
    Ok(QuickChatReply {
        content,
        reasoning,
        elapsed_ms,
        completion_tokens,
        tps,
        prompt_tps,
    })
}

/// 零依赖标准 Base64 编码（用于多模态视觉图片 `data:image/...;base64,...` 测试）。
pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// 向本机运行中的 OpenAI 兼容服务发一次轻量 `/v1/chat/completions` 烟雾测试（非流式，30 秒读超时）。
pub fn quick_chat_test(
    port: &str,
    prompt: &str,
    bearer: Option<&str>,
    max_tokens: u32,
) -> Result<QuickChatReply, String> {
    quick_chat_messages_test(port, &[], prompt, None, bearer, max_tokens)
}

/// 多轮对话 + 可选视觉图片（OpenAI `image_url` base64）测试请求。
pub fn quick_chat_messages_test(
    port: &str,
    history: &[(String, String)],
    prompt: &str,
    image_path: Option<&std::path::Path>,
    bearer: Option<&str>,
    max_tokens: u32,
) -> Result<QuickChatReply, String> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::{Duration, Instant};

    let p = port.trim();
    let sock: SocketAddr = format!("127.0.0.1:{}", p)
        .parse()
        .map_err(|_| crate::tf!("无效端口：{}", p))?;

    let mut messages: Vec<serde_json::Value> = Vec::with_capacity(history.len() * 2 + 1);
    for (u, a) in history {
        messages.push(serde_json::json!({"role": "user", "content": u}));
        messages.push(serde_json::json!({"role": "assistant", "content": a}));
    }
    if let Some(img_p) = image_path {
        let meta = std::fs::metadata(img_p)
            .map_err(|e| crate::tf!("读取测试图片失败：{}", e))?;
        if meta.len() > 8 * 1024 * 1024 {
            return Err(crate::i18n::t("测试图片不能超过 8 MB").to_string());
        }
        let bytes = std::fs::read(img_p)
            .map_err(|e| crate::tf!("读取测试图片失败：{}", e))?;
        let ext = img_p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => "image/jpeg",
        };
        let data_url = format!("data:{};base64,{}", mime, base64_encode(&bytes));
        messages.push(serde_json::json!({
            "role": "user",
            "content": [
                {"type": "text", "text": prompt},
                {"type": "image_url", "image_url": {"url": data_url}}
            ]
        }));
    } else {
        messages.push(serde_json::json!({"role": "user", "content": prompt}));
    }

    let t0 = Instant::now();
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_secs(2))
        .map_err(|e| crate::tf!("连接 127.0.0.1:{} 失败：{}", p, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let max_tok = max_tokens.clamp(16, 4096);
    let payload = serde_json::json!({
        "model": "local",
        "messages": messages,
        "max_tokens": max_tok,
        "temperature": 0.2,
        "stream": false
    })
    .to_string();
    let eff_bearer = bearer.map(str::trim).filter(|k| !k.is_empty());
    let auth_hdr = match eff_bearer
        .map(|k| k.trim().replace(['\r', '\n'], ""))
        .filter(|k| !k.is_empty())
    {
        Some(k) => format!("Authorization: Bearer {}\r\n", k),
        None => String::new(),
    };
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
        p,
        payload.len(),
        auth_hdr,
        payload
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| crate::tf!("发送请求失败：{}", e))?;

    const MAX_RESP_BYTES: usize = 2 * 1024 * 1024;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut parsed_hdr: Option<(usize, usize, u16, bool, Option<usize>)> = None;
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                let remain = MAX_RESP_BYTES.saturating_sub(buf.len());
                if remain == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n.min(remain)]);
                if parsed_hdr.is_none() {
                    parsed_hdr = find_final_http_header_block(&buf);
                }
                if buf.len() >= MAX_RESP_BYTES {
                    break;
                }
                if let Some((_, hend, _, is_chunked, expected_total)) = parsed_hdr {
                    if expected_total.is_some_and(|total| buf.len() >= total) {
                        break;
                    }
                    if is_chunked && chunked_body_complete(&buf[hend..]) {
                        break;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let Some((hstart, hend, status, is_chunked, expected_total)) =
        parsed_hdr.or_else(|| find_final_http_header_block(&buf))
    else {
        return Err(crate::i18n::t("服务端未返回有效 HTTP 响应（可能仍在加载或已超时）").to_string());
    };
    let hdr = String::from_utf8_lossy(&buf[hstart..hend - 4]);
    let status_line = hdr.lines().next().unwrap_or("");
    let body_end = expected_total.map_or(buf.len(), |t| t.min(buf.len()).max(hend));
    let raw_body = &buf[hend..body_end];
    let body = if is_chunked {
        decode_chunked_body_bytes(raw_body)
    } else {
        String::from_utf8_lossy(raw_body).into_owned()
    };
    if status != 200 {
        if let Err(e) = parse_quick_chat_json(&body, elapsed_ms) {
            return Err(format!("{} — {}", status_line.trim(), e));
        }
        return Err(crate::tf!("请求失败：{}", status_line.trim()));
    }
    parse_quick_chat_json(&body, elapsed_ms)
}

/// 流式测速结果（用于自动双引擎 A/B 对比，精确记录 TTFT / 预填 / 解码速度）。
#[derive(Clone, Debug, Default)]
pub struct StreamBenchResult {
    pub ttft_ms: u64,
    pub pp_tps: f64,
    pub tg_tps: f64,
}

/// 解析单条 SSE `data: {...}` 行，返回 `(是否产生新输出 token, 可选 pp_tps, 可选 tg_tps, 可选 completion_tokens)`。
pub(crate) fn parse_sse_bench_line(line: &str) -> (bool, Option<f64>, Option<f64>, Option<u32>) {
    let trimmed = line.trim();
    let Some(json_str) = trimmed.strip_prefix("data:").map(str::trim) else {
        return (false, None, None, None);
    };
    if json_str.is_empty() || json_str == "[DONE]" {
        return (false, None, None, None);
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return (false, None, None, None);
    };
    let has_delta = v
        .pointer("/choices/0/delta/content")
        .and_then(|x| x.as_str())
        .is_some_and(|s| !s.is_empty())
        || v.pointer("/choices/0/delta/reasoning_content")
            .and_then(|x| x.as_str())
            .is_some_and(|s| !s.is_empty())
        || v.pointer("/choices/0/delta/reasoning")
            .and_then(|x| x.as_str())
            .is_some_and(|s| !s.is_empty());
    let pp = v
        .pointer("/timings/prompt_per_second")
        .and_then(|x| x.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    let tg = v
        .pointer("/timings/predicted_per_second")
        .and_then(|x| x.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    let comp = v
        .pointer("/usage/completion_tokens")
        .and_then(|x| x.as_u64())
        .map(|n| n.min(u32::MAX as u64) as u32);
    (has_delta, pp, tg, comp)
}

/// 以 SSE 流式方式发起标准测速请求，精确记录首字延迟（TTFT）、预填速度与解码速度。
pub fn quick_chat_bench_stream(
    port: &str,
    prompt: &str,
    bearer: Option<&str>,
    max_tokens: u32,
) -> Result<StreamBenchResult, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::{Duration, Instant};

    let p = port.trim();
    let sock: SocketAddr = format!("127.0.0.1:{}", p)
        .parse()
        .map_err(|_| crate::tf!("无效端口：{}", p))?;
    let t0 = Instant::now();
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_secs(3))
        .map_err(|e| crate::tf!("连接 127.0.0.1:{} 失败：{}", p, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let max_tok = max_tokens.clamp(16, 512);
    let payload = serde_json::json!({
        "model": "local",
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": max_tok,
        "temperature": 0.1,
        "stream": true,
        "stream_options": {"include_usage": true}
    })
    .to_string();
    let eff_bearer = bearer.map(str::trim).filter(|k| !k.is_empty());
    let auth_hdr = match eff_bearer
        .map(|k| k.trim().replace(['\r', '\n'], ""))
        .filter(|k| !k.is_empty())
    {
        Some(k) => format!("Authorization: Bearer {}\r\n", k),
        None => String::new(),
    };
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
        p,
        payload.len(),
        auth_hdr,
        payload
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| crate::tf!("发送请求失败：{}", e))?;

    let mut reader = BufReader::new(stream);
    let (status, status_line, resp_headers) =
        read_http_status_and_headers_capped(&mut reader, None).map_err(|e| match e {
            HttpHeaderReadErr::TooLarge => crate::i18n::t("响应头过大").to_string(),
            HttpHeaderReadErr::Eof | HttpHeaderReadErr::Cancelled => {
                crate::tf!("请求失败：{}", "")
            }
            HttpHeaderReadErr::Io(msg) => crate::tf!("读取响应失败：{}", msg),
        })?;
    if status != 200 {
        return Err(crate::tf!("请求失败：{}", status_line.trim()));
    }
    let mut body_reader: Box<dyn BufRead> = if crate::router::headers_have_chunked(&resp_headers) {
        Box::new(BufReader::new(crate::router::ChunkedReader::new(reader)))
    } else {
        Box::new(reader)
    };

    let mut ttft_ms: Option<u64> = None;
    let mut first_tok_at: Option<Instant> = None;
    let mut delta_chunks: u32 = 0;
    let mut pp_tps: f64 = 0.0;
    let mut tg_tps: f64 = 0.0;
    let mut comp_tokens: u32 = 0;

    const MAX_SSE_LINE_BYTES: usize = 2 * 1024 * 1024;
    let mut raw_line: Vec<u8> = Vec::new();
    loop {
        raw_line.clear();
        match std::io::Read::take(&mut body_reader, (MAX_SSE_LINE_BYTES + 1) as u64)
            .read_until(b'\n', &mut raw_line)
        {
            Ok(0) => break,
            Ok(_) if raw_line.len() > MAX_SSE_LINE_BYTES => {
                return Err(crate::i18n::t("服务端返回异常超长流式行").to_string());
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(crate::tf!("读取响应失败：{}", e)),
        }
        let line = String::from_utf8_lossy(&raw_line);
        let (has_delta, pp, tg, comp) = parse_sse_bench_line(&line);
        if has_delta {
            if ttft_ms.is_none() {
                let now = Instant::now();
                ttft_ms = Some(now.duration_since(t0).as_millis() as u64);
                first_tok_at = Some(now);
            }
            delta_chunks = delta_chunks.saturating_add(1);
        }
        if let Some(v) = pp {
            pp_tps = v;
        }
        if let Some(v) = tg {
            tg_tps = v;
        }
        if let Some(c) = comp {
            comp_tokens = c;
        }
        if is_sse_done_line(&line) {
            break;
        }
    }

    let tokens = if comp_tokens > 0 { comp_tokens } else { delta_chunks };
    if tg_tps <= 0.0 && tokens > 1 {
        let (decode_tokens, gen_secs) = match first_tok_at {
            Some(t) => ((tokens - 1) as f64, t.elapsed().as_secs_f64()),
            None => (tokens as f64, t0.elapsed().as_secs_f64()),
        };
        if gen_secs > 0.005 {
            tg_tps = decode_tokens / gen_secs;
        }
    }
    if tg_tps <= 0.0 {
        return Err(crate::i18n::t("服务端未返回有效流式输出").to_string());
    }
    Ok(StreamBenchResult {
        ttft_ms: ttft_ms.unwrap_or(0),
        pp_tps,
        tg_tps,
    })
}

/// 完整对话页使用的单条消息负载。
#[derive(Clone, Debug)]
pub struct ChatCompletionMsg {
    pub role: String,
    pub content: String,
    pub image_path: Option<std::path::PathBuf>,
}

/// SSE 流式响应中解析出的单行增量块。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SseChatChunk {
    pub content: String,
    pub reasoning: String,
    pub completion_tokens: Option<u64>,
    pub tg_tps: Option<f64>,
    pub pp_tps: Option<f64>,
    pub error: Option<String>,
    pub done: bool,
}

/// 解析 `/v1/chat/completions` 流式 SSE 单行，提取文本/思考增量、完成 token 数与速度指标。
pub fn parse_sse_chat_chunk(line: &str) -> SseChatChunk {
    let trimmed = line.trim();
    let Some(json_str) = trimmed.strip_prefix("data:").map(str::trim) else {
        return SseChatChunk::default();
    };
    if json_str.is_empty() {
        return SseChatChunk::default();
    }
    if json_str == "[DONE]" {
        return SseChatChunk {
            done: true,
            ..Default::default()
        };
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return SseChatChunk::default();
    };
    if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
        let err_msg = err
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                err.get("message")
                    .and_then(|m| m.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| err.to_string());
        return SseChatChunk {
            error: Some(err_msg),
            ..Default::default()
        };
    }
    let delta = v.pointer("/choices/0/delta");
    let content = delta
        .and_then(|d| d.get("content"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let reasoning = delta
        .and_then(|d| {
            d.get("reasoning_content")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    d.get("reasoning")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                })
        })
        .unwrap_or("")
        .to_string();
    let completion_tokens = v
        .pointer("/usage/completion_tokens")
        .and_then(|x| x.as_u64())
        .filter(|&n| n > 0);
    let pp_tps = v
        .pointer("/timings/prompt_per_second")
        .and_then(|x| x.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    let tg_tps = v
        .pointer("/timings/predicted_per_second")
        .and_then(|x| x.as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    SseChatChunk {
        content,
        reasoning,
        completion_tokens,
        tg_tps,
        pp_tps,
        error: None,
        done: false,
    }
}

/// 状态机：将部分模型混写在 `delta.content` 里的 `<think>...</think>` 块实时拆分为 `(content, reasoning)`。
#[derive(Clone, Debug, Default)]
pub struct ThinkTagSplitter {
    in_think: bool,
    pending: String,
}

impl ThinkTagSplitter {
    pub fn push(&mut self, text: &str) -> (String, String) {
        self.pending.push_str(text);
        self.drain(false)
    }

    pub fn flush(&mut self) -> (String, String) {
        self.drain(true)
    }

    fn drain(&mut self, eof: bool) -> (String, String) {
        const OPEN: &str = "<think>";
        const CLOSE: &str = "</think>";
        let mut out_c = String::new();
        let mut out_r = String::new();

        loop {
            let tag = if self.in_think { CLOSE } else { OPEN };
            if let Some(idx) = self.pending.find(tag) {
                let prefix = &self.pending[..idx];
                if self.in_think {
                    out_r.push_str(prefix);
                } else {
                    out_c.push_str(prefix);
                }
                let rest = self.pending[idx + tag.len()..].to_string();
                self.pending = rest;
                self.in_think = !self.in_think;
                continue;
            }
            if eof {
                let tail = std::mem::take(&mut self.pending);
                if self.in_think {
                    out_r.push_str(&tail);
                } else {
                    out_c.push_str(&tail);
                }
                break;
            }
            // 保留可能成为不完整 `<think>` / `</think>` 前缀的尾部字符
            let mut keep_bytes = 0usize;
            for max_len in (1..tag.len()).rev() {
                if self.pending.len() >= max_len && self.pending.is_char_boundary(self.pending.len() - max_len) {
                    let suffix = &self.pending[self.pending.len() - max_len..];
                    if tag.starts_with(suffix) {
                        keep_bytes = max_len;
                        break;
                    }
                }
            }
            let emit_len = self.pending.len() - keep_bytes;
            if emit_len > 0 {
                let head = &self.pending[..emit_len];
                if self.in_think {
                    out_r.push_str(head);
                } else {
                    out_c.push_str(head);
                }
                self.pending = self.pending[emit_len..].to_string();
            }
            break;
        }
        (out_c, out_r)
    }
}

/// 按目标引擎归一化对话页选择的思考强度：
/// - `""`：留空（不覆盖，完全沿用引擎启动默认配置）；
/// - `"off" | "none"` -> `"off"`；
/// - `engine == "strata"` 支持 `"low" | "high" | "xhigh"`（`minimal -> low`，`medium -> high`，`max -> xhigh`）；
/// - `llama.cpp` 支持 `"minimal" | "low" | "medium" | "high" | "xhigh" | "max"`。
#[cfg(test)]
pub fn normalize_thinking_effort_for_engine(engine: &str, effort: &str) -> &'static str {
    normalize_thinking_effort_for_engine_with_shape(engine, effort, "")
}

/// 按目标引擎与 Strata shape 家族归一化对话页选择的思考强度：
/// - `glimmer` 保留 `"medium"`；`dsv41` 保留 `"none" | "medium" | "max"`；
/// - `nemochonk` 不支持关闭思考（`off`/`none` 返回 `""`），保留 `"low" | "high" | "max"`；
/// - Strata 默认/未知 shape 归一化为 `"off" | "low" | "high" | "xhigh"`；
/// - `llama.cpp` 保留 `"off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"`。
pub fn normalize_thinking_effort_for_engine_with_shape(
    engine: &str,
    effort: &str,
    shape: &str,
) -> &'static str {
    let e = effort.trim().to_ascii_lowercase();
    if e.is_empty() {
        return "";
    }
    if engine.trim().eq_ignore_ascii_case("strata") {
        let s = shape.trim().to_ascii_lowercase();
        match s.as_str() {
            "glimmer" => match e.as_str() {
                "off" | "none" | "false" | "0" => "off",
                "minimal" | "low" => "low",
                "medium" => "medium",
                "high" => "high",
                "xhigh" | "max" => "xhigh",
                _ => "",
            },
            "dsv41" => match e.as_str() {
                "off" | "none" | "false" | "0" => "none",
                "minimal" | "low" => "low",
                "medium" => "medium",
                "high" => "high",
                "xhigh" | "max" => "max",
                _ => "",
            },
            "hy4" => match e.as_str() {
                "off" | "none" | "no_think" | "no-think" | "nothink" | "false" | "0" => "none",
                "minimal" | "low" => "low",
                "medium" | "high" => "high",
                "xhigh" | "max" => "max",
                _ => "",
            },
            "nemochonk" => match e.as_str() {
                "off" | "none" | "false" | "0" => "",
                "minimal" | "low" => "low",
                "medium" | "high" => "high",
                "xhigh" | "max" => "max",
                _ => "",
            },
            _ => match e.as_str() {
                "off" | "none" | "false" | "0" => "off",
                "minimal" | "low" => "low",
                "medium" | "high" => "high",
                "xhigh" | "max" => "xhigh",
                _ => "",
            },
        }
    } else {
        match e.as_str() {
            "off" | "none" | "false" | "0" => "off",
            "minimal" => "minimal",
            "low" => "low",
            "medium" => "medium",
            "high" => "high",
            "xhigh" => "xhigh",
            "max" => "max",
            _ => "",
        }
    }
}

/// 构造 OpenAI `/v1/chat/completions` 请求 JSON，根据引擎类型附带思考开关/强度参数。
#[cfg(test)]
pub fn build_chat_completion_payload(
    engine: &str,
    json_msgs: Vec<serde_json::Value>,
    temperature: f32,
    max_tokens: u32,
    thinking_effort: &str,
) -> serde_json::Value {
    build_chat_completion_payload_with_shape(
        engine,
        "",
        json_msgs,
        temperature,
        max_tokens,
        thinking_effort,
    )
}

pub fn build_chat_completion_payload_with_shape(
    engine: &str,
    shape: &str,
    json_msgs: Vec<serde_json::Value>,
    temperature: f32,
    max_tokens: u32,
    thinking_effort: &str,
) -> serde_json::Value {
    let max_tok = max_tokens.clamp(16, 16384);
    let temp = if temperature.is_finite() {
        temperature.clamp(0.0, 2.0)
    } else {
        0.7
    };
    let mut obj = serde_json::Map::new();
    obj.insert("model".into(), serde_json::json!("local"));
    obj.insert("messages".into(), serde_json::Value::Array(json_msgs));
    obj.insert("max_tokens".into(), serde_json::json!(max_tok));
    obj.insert("temperature".into(), serde_json::json!(temp));
    obj.insert("stream".into(), serde_json::json!(true));
    obj.insert(
        "stream_options".into(),
        serde_json::json!({"include_usage": true}),
    );

    let is_strata = engine.trim().eq_ignore_ascii_case("strata");
    let shape_low = shape.trim().to_ascii_lowercase();
    let eff_norm = normalize_thinking_effort_for_engine_with_shape(engine, thinking_effort, &shape_low);
    match eff_norm {
        "" => {}
        "off" | "none" => {
            obj.insert(
                "reasoning_effort".into(),
                serde_json::json!(if is_strata && !matches!(shape_low.as_str(), "dsv41" | "hy4") {
                    "off"
                } else {
                    "none"
                }),
            );
            obj.insert(
                "chat_template_kwargs".into(),
                serde_json::json!({"enable_thinking": false}),
            );
            if is_strata {
                obj.insert("enable_thinking".into(), serde_json::json!(false));
            } else {
                obj.insert("reasoning_budget".into(), serde_json::json!(0));
            }
        }
        eff => {
            obj.insert("reasoning_effort".into(), serde_json::json!(eff));
            obj.insert(
                "chat_template_kwargs".into(),
                serde_json::json!({"enable_thinking": true}),
            );
            if is_strata {
                obj.insert("enable_thinking".into(), serde_json::json!(true));
            }
        }
    }
    serde_json::Value::Object(obj)
}

/// 流式发起 OpenAI `/v1/chat/completions` 对话请求（按 Strata shape 规范化 `reasoning_effort`）。
#[allow(clippy::too_many_arguments)]
pub fn stream_chat_completion_with_shape(
    engine: &str,
    shape: &str,
    port: &str,
    system_prompt: &str,
    messages: &[ChatCompletionMsg],
    bearer: Option<&str>,
    temperature: f32,
    max_tokens: u32,
    thinking_effort: &str,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_chunk: impl FnMut(&str, &str),
) -> Result<QuickChatReply, String> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    let p = port.trim();
    let sock: SocketAddr = format!("127.0.0.1:{}", p)
        .parse()
        .map_err(|_| crate::tf!("无效端口：{}", p))?;

    let mut json_msgs: Vec<serde_json::Value> = Vec::with_capacity(messages.len() + 1);
    let sys_trim = system_prompt.trim();
    if !sys_trim.is_empty() {
        json_msgs.push(serde_json::json!({
            "role": "system",
            "content": sys_trim,
        }));
    }
    for (idx, m) in messages.iter().enumerate() {
        let is_latest = idx + 1 == messages.len();
        if let Some(img_p) = m.image_path.as_deref() {
            let meta_res = std::fs::metadata(img_p);
            let loaded_img = match meta_res {
                Ok(meta) if meta.len() > 8 * 1024 * 1024 => {
                    if is_latest {
                        return Err(crate::i18n::t("图片不能超过 8 MB").to_string());
                    }
                    None
                }
                Ok(_) => match std::fs::read(img_p) {
                    Ok(b) => Some(b),
                    Err(e) => {
                        if is_latest {
                            return Err(crate::tf!("读取图片失败：{}", e));
                        }
                        None
                    }
                },
                Err(e) => {
                    if is_latest {
                        return Err(crate::tf!("读取图片失败：{}", e));
                    }
                    None
                }
            };
            if let Some(bytes) = loaded_img {
                let ext = img_p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let mime = match ext.as_str() {
                    "png" => "image/png",
                    "webp" => "image/webp",
                    "gif" => "image/gif",
                    _ => "image/jpeg",
                };
                let data_url = format!("data:{};base64,{}", mime, base64_encode(&bytes));
                json_msgs.push(serde_json::json!({
                    "role": m.role,
                    "content": [
                        {"type": "text", "text": m.content},
                        {"type": "image_url", "image_url": {"url": data_url}}
                    ]
                }));
            } else {
                let fallback_txt = if m.content.trim().is_empty() {
                    crate::i18n::t("[历史图片已不可访问]").to_string()
                } else {
                    m.content.clone()
                };
                json_msgs.push(serde_json::json!({
                    "role": m.role,
                    "content": fallback_txt,
                }));
            }
        } else {
            json_msgs.push(serde_json::json!({
                "role": m.role,
                "content": m.content,
            }));
        }
    }

    let t0 = Instant::now();
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_secs(3))
        .map_err(|e| crate::tf!("连接 127.0.0.1:{} 失败：{}", p, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let payload = build_chat_completion_payload_with_shape(
        engine,
        shape,
        json_msgs,
        temperature,
        max_tokens,
        thinking_effort,
    )
    .to_string();

    let eff_bearer = bearer.map(str::trim).filter(|k| !k.is_empty());
    let auth_hdr = match eff_bearer
        .map(|k| k.trim().replace(['\r', '\n'], ""))
        .filter(|k| !k.is_empty())
    {
        Some(k) => format!("Authorization: Bearer {}\r\n", k),
        None => String::new(),
    };
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
        p,
        payload.len(),
        auth_hdr,
        payload
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| crate::tf!("发送请求失败：{}", e))?;

    let mut reader = BufReader::new(stream);
    let (status, status_line, resp_headers) =
        read_http_status_and_headers_capped(&mut reader, Some(cancel)).map_err(|e| match e {
            HttpHeaderReadErr::TooLarge => crate::i18n::t("响应头过大").to_string(),
            HttpHeaderReadErr::Eof => {
                crate::i18n::t("服务端未返回有效 HTTP 响应（可能仍在加载或已超时）").to_string()
            }
            HttpHeaderReadErr::Cancelled => crate::i18n::t("已取消生成").to_string(),
            HttpHeaderReadErr::Io(msg) => crate::tf!("读取响应失败：{}", msg),
        })?;
    let is_chunked = crate::router::headers_have_chunked(&resp_headers);
    let content_len: Option<usize> = if is_chunked {
        None
    } else {
        resp_headers.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
    };
    let mut body_reader: Box<dyn BufRead> = if is_chunked {
        Box::new(BufReader::new(crate::router::ChunkedReader::new(reader)))
    } else {
        Box::new(reader)
    };

    if status != 200 {
        let max_err = content_len.map(|n| n.min(64 * 1024)).unwrap_or(64 * 1024);
        let mut err_buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(5);
        while err_buf.len() < max_err && Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
            let need = (max_err - err_buf.len()).min(tmp.len());
            match body_reader.read(&mut tmp[..need]) {
                Ok(0) => break,
                Ok(n) => err_buf.extend_from_slice(&tmp[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::Interrupted
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(_) => break,
            }
        }
        let err_body = String::from_utf8_lossy(&err_buf);
        let trimmed = err_body.trim();
        if trimmed.contains('{') {
            if let Err(msg) = parse_quick_chat_json(trimmed, t0.elapsed().as_millis() as u64) {
                return Err(format!("{} — {}", status_line.trim(), msg));
            }
        }
        if !trimmed.is_empty() {
            let snippet: String = trimmed.chars().take(240).collect();
            return Err(format!("{} — {}", status_line.trim(), snippet));
        }
        return Err(crate::tf!("请求失败：{}", status_line.trim()));
    }

    let is_json_ct = resp_headers.lines().any(|l| {
        let low = l.trim_start().to_ascii_lowercase();
        low.starts_with("content-type:") && low.contains("application/json")
    });
    if is_json_ct {
        let max_json = content_len
            .map(|n| n.min(2 * 1024 * 1024))
            .unwrap_or(2 * 1024 * 1024);
        let mut full_buf = Vec::new();
        let mut tmp = [0u8; 4096];
        while full_buf.len() < max_json && !cancel.load(Ordering::Relaxed) {
            if t0.elapsed() > Duration::from_secs(180) {
                break;
            }
            let need = (max_json - full_buf.len()).min(tmp.len());
            match body_reader.read(&mut tmp[..need]) {
                Ok(0) => break,
                Ok(n) => full_buf.extend_from_slice(&tmp[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::Interrupted
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(_) => break,
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("已停止生成").to_string());
        }
        let body = String::from_utf8_lossy(&full_buf);
        let rep = parse_quick_chat_json(&body, t0.elapsed().as_millis() as u64)?;
        if !rep.content.is_empty() || !rep.reasoning.is_empty() {
            on_chunk(&rep.content, &rep.reasoning);
        }
        return Ok(rep);
    }

    const MAX_SSE_LINE_BYTES: usize = 2 * 1024 * 1024;
    let mut raw_line: Vec<u8> = Vec::new();
    let mut splitter = ThinkTagSplitter::default();
    let mut content_acc = String::new();
    let mut reasoning_acc = String::new();
    let mut non_sse_buf = String::new();
    let mut saw_sse_line = false;
    let mut comp_tokens: u64 = 0;
    let mut chunk_count: u64 = 0;
    let mut tg_tps: Option<f64> = None;
    let mut pp_tps: Option<f64> = None;
    let mut first_tok_at: Option<Instant> = None;
    let mut stream_io_err: Option<String> = None;
    let mut timed_out = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if t0.elapsed() > Duration::from_secs(300) {
            timed_out = true;
            break;
        }
        let take_cap = (MAX_SSE_LINE_BYTES + 1).saturating_sub(raw_line.len()) as u64;
        if take_cap == 0 {
            return Err(crate::i18n::t("服务端返回异常超长流式行").to_string());
        }
        let reached_eof = match body_reader
            .by_ref()
            .take(take_cap)
            .read_until(b'\n', &mut raw_line)
        {
            Ok(0) => {
                if raw_line.is_empty() {
                    break;
                }
                true
            }
            Ok(_) if raw_line.len() > MAX_SSE_LINE_BYTES => {
                return Err(crate::i18n::t("服务端返回异常超长流式行").to_string());
            }
            Ok(_) => false,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => {
                stream_io_err = Some(e.to_string());
                if raw_line.is_empty() {
                    break;
                }
                true
            }
        };

        let line = String::from_utf8_lossy(&raw_line).into_owned();
        raw_line.clear();

        let trimmed = line.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("data:")
            && !trimmed.starts_with("event:")
            && !trimmed.starts_with("id:")
            && !trimmed.starts_with("retry:")
            && !trimmed.starts_with(':')
        {
            if !saw_sse_line && non_sse_buf.len() < MAX_SSE_LINE_BYTES {
                non_sse_buf.push_str(&line);
            }
            if reached_eof {
                break;
            }
            continue;
        }
        if !trimmed.is_empty() {
            saw_sse_line = true;
        }

        let chunk = parse_sse_chat_chunk(&line);
        if let Some(err_msg) = chunk.error {
            return Err(err_msg);
        }
        if chunk.done {
            break;
        }
        if let Some(c) = chunk.completion_tokens {
            comp_tokens = c;
        }
        if let Some(v) = chunk.tg_tps {
            tg_tps = Some(v);
        }
        if let Some(v) = chunk.pp_tps {
            pp_tps = Some(v);
        }

        let mut delta_c = String::new();
        let mut delta_r = String::new();
        if !chunk.reasoning.is_empty() {
            delta_r.push_str(&chunk.reasoning);
        }
        if !chunk.content.is_empty() {
            let (sc, sr) = splitter.push(&chunk.content);
            delta_c.push_str(&sc);
            delta_r.push_str(&sr);
        }
        if !delta_c.is_empty() || !delta_r.is_empty() {
            if first_tok_at.is_none() {
                first_tok_at = Some(Instant::now());
            }
            chunk_count = chunk_count.saturating_add(1);
            content_acc.push_str(&delta_c);
            reasoning_acc.push_str(&delta_r);
            on_chunk(&delta_c, &delta_r);
        }
        if reached_eof {
            break;
        }
    }

    let (fc, fr) = splitter.flush();
    if !fc.is_empty() || !fr.is_empty() {
        content_acc.push_str(&fc);
        reasoning_acc.push_str(&fr);
        on_chunk(&fc, &fr);
    }

    let elapsed_ms = t0.elapsed().as_millis() as u64;
    if !saw_sse_line && !non_sse_buf.trim().is_empty() {
        let rep = parse_quick_chat_json(&non_sse_buf, elapsed_ms)?;
        if !rep.content.is_empty() || !rep.reasoning.is_empty() {
            on_chunk(&rep.content, &rep.reasoning);
        }
        return Ok(rep);
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(crate::i18n::t("已停止生成").to_string());
    }
    if timed_out {
        return Err(crate::i18n::t("流式生成超时（超过 300 秒）").to_string());
    }
    if let Some(err) = stream_io_err {
        return Err(crate::tf!("流式连接中断：{}", err));
    }
    if content_acc.is_empty() && reasoning_acc.is_empty() {
        return Err(crate::i18n::t("模型返回了空内容").to_string());
    }

    let eff_tokens = if comp_tokens > 0 { comp_tokens } else { chunk_count };
    let eff_tps = tg_tps.or_else(|| {
        if eff_tokens > 1 {
            let secs = first_tok_at
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or_else(|| t0.elapsed().as_secs_f64());
            (secs > 0.05).then(|| (eff_tokens - 1) as f64 / secs)
        } else {
            None
        }
    });

    Ok(QuickChatReply {
        content: content_acc,
        reasoning: reasoning_acc,
        elapsed_ms,
        completion_tokens: eff_tokens,
        tps: eff_tps,
        prompt_tps: pp_tps,
    })
}

/// 在原始字节流上解码 HTTP/1.1 `Transfer-Encoding: chunked` 响应体，避免跨块多字节 UTF-8 被提前有损解码破坏。
fn decode_chunked_body_bytes(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    let mut pos = 0usize;
    let mut saw_chunk = false;
    while pos < bytes.len() {
        let rest = &bytes[pos..];
        let Some((rel_eol, eol_len)) = rest.iter().position(|&b| b == b'\n').map(|lf| {
            if lf > 0 && rest[lf - 1] == b'\r' {
                (lf - 1, 2usize)
            } else {
                (lf, 1usize)
            }
        }) else {
            if !saw_chunk {
                return String::from_utf8_lossy(bytes).into_owned();
            }
            break;
        };
        let size_line = std::str::from_utf8(&bytes[pos..pos + rel_eol])
            .unwrap_or("")
            .trim();
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        if hex_part.is_empty()
            || hex_part.len() > 16
            || !hex_part.bytes().all(|b| b.is_ascii_hexdigit())
        {
            if !saw_chunk {
                return String::from_utf8_lossy(bytes).into_owned();
            }
            break;
        }
        let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
            if !saw_chunk {
                return String::from_utf8_lossy(bytes).into_owned();
            }
            break;
        };
        saw_chunk = true;
        let Some(data_start) = pos.checked_add(rel_eol).and_then(|p| p.checked_add(eol_len))
        else {
            break;
        };
        pos = data_start;
        if chunk_len == 0 {
            break;
        }
        let end = pos.saturating_add(chunk_len).min(bytes.len());
        out.extend_from_slice(&bytes[pos..end]);
        pos = end;
        if pos.checked_add(2).and_then(|e| bytes.get(pos..e)) == Some(b"\r\n") {
            pos += 2;
        } else if bytes.get(pos) == Some(&b'\n') {
            pos += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 操作记录文件（启动/停止/失败等消息的落盘版，按保留天数管理）。
pub fn ops_log_path() -> PathBuf {
    log_dir().join("ops.log")
}

/// 本地「YYYY-MM-DD HH:MM:SS」时间戳。
pub fn now_stamp() -> String {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        let (y, m, d, hh, mm, ss) = unix_local_ymd_hms(0);
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, m, d, hh, mm, ss)
    }
}

#[cfg(not(target_os = "windows"))]
fn unix_local_ymd_hms(offset_days: i64) -> (i64, u32, u32, i32, i32, i32) {
    #[repr(C)]
    struct Tm {
        tm_sec: std::ffi::c_int,
        tm_min: std::ffi::c_int,
        tm_hour: std::ffi::c_int,
        tm_mday: std::ffi::c_int,
        tm_mon: std::ffi::c_int,
        tm_year: std::ffi::c_int,
        tm_wday: std::ffi::c_int,
        tm_yday: std::ffi::c_int,
        tm_isdst: std::ffi::c_int,
        tm_gmtoff: std::ffi::c_long,
        tm_zone: *const std::ffi::c_char,
    }
    extern "C" {
        fn localtime_r(timep: *const std::ffi::c_long, result: *mut Tm) -> *mut Tm;
    }
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let target_secs = now_secs.saturating_sub(offset_days.saturating_mul(86_400));
    let t = target_secs as std::ffi::c_long;
    let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
    let ptr = unsafe { localtime_r(&t, tm.as_mut_ptr()) };
    if !ptr.is_null() {
        let tm = unsafe { tm.assume_init() };
        return (
            i64::from(tm.tm_year) + 1900,
            (tm.tm_mon + 1).max(1) as u32,
            tm.tm_mday.max(1) as u32,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
        );
    }
    let days = target_secs.div_euclid(86_400);
    let rem = target_secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    (
        y,
        m,
        d,
        (rem / 3600) as i32,
        ((rem % 3600) / 60) as i32,
        (rem % 60) as i32,
    )
}

#[cfg(not(target_os = "windows"))]
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

#[cfg(target_os = "windows")]
fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// days 天前的日期（YYYY-MM-DD），用于按行过滤旧操作记录。
pub(super) fn cutoff_day(days: u32) -> String {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        let (mut y, mut m, mut d) = (st.wYear as i64, st.wMonth as u32, st.wDay as u32);
        for _ in 0..days {
            if d > 1 {
                d -= 1;
            } else if m > 1 {
                m -= 1;
                d = days_in_month(y, m);
            } else {
                y -= 1;
                m = 12;
                d = 31;
            }
        }
        format!("{:04}-{:02}-{:02}", y, m, d)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let (y, m, d, _, _, _) = unix_local_ymd_hms(days as i64);
        format!("{:04}-{:02}-{:02}", y, m, d)
    }
}

/// 追加一条操作记录（单行，带时间戳）。
pub fn append_ops_log(msg: &str) {
    let line = format!(
        "{} | {}\n",
        now_stamp(),
        msg.replace(['\r', '\n'], " ")
    );
    let _ = std::fs::create_dir_all(log_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ops_log_path())
    {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
}

/// 读取操作记录，剔除早于 days 天的行（days=0 不剔除）并回写文件。
pub fn load_ops_log(days: u32) -> Vec<String> {
    let path = ops_log_path();
    let Ok(s) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let cutoff = if days == 0 { String::new() } else { cutoff_day(days) };
    let mut out = Vec::new();
    let mut dropped = false;
    for line in s.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let has_date_prefix = line.as_bytes().get(..10).is_some_and(|b| {
            b[4] == b'-'
                && b[7] == b'-'
                && b[..4].iter().all(u8::is_ascii_digit)
                && b[5..7].iter().all(u8::is_ascii_digit)
                && b[8..10].iter().all(u8::is_ascii_digit)
        });
        if !cutoff.is_empty() && has_date_prefix && &line[..10] < cutoff.as_str() {
            dropped = true;
            continue;
        }
        out.push(line.to_string());
    }
    if dropped {
        let content: String = out.iter().map(|l| format!("{}\n", l)).collect();
        let _ = crate::config::atomic_write(&path, content.as_bytes());
    }
    out
}

/// 读日志尾部，挑一行能解释「为什么退出了」的证据。
///
/// ComfyUI 启动失败（端口被占、缺节点、显存不够）往往要几十秒后才退出，
/// 350ms 的早退检查抓不到；等状态从「运行中」掉回「已停止」时用它把原因带出来。
/// 判断 SSE 单行是否为 `[DONE]` 终止标记（兼容 `data: [DONE]` 与无空格 `data:[DONE]`）。
pub(super) fn is_sse_done_line(line: &str) -> bool {
    line.trim()
        .strip_prefix("data:")
        .map(str::trim)
        == Some("[DONE]")
}

/// 从日志尾部原始字节中提取最后一条非空崩溃原因（跳过截断 UTF-8 续字节并完整清洗 CSI/OSC ANSI 转义序列）。
pub(super) fn extract_log_tail_reason(bytes: &[u8], truncated: bool) -> Option<String> {
    let utf8_start = if truncated {
        bytes
            .iter()
            .position(|&b| (b & 0xC0) != 0x80)
            .unwrap_or(bytes.len())
    } else {
        0
    };
    let raw = String::from_utf8_lossy(&bytes[utf8_start..]);
    let clean = crate::wrap::strip_ansi_escapes(&raw);
    // 只看「最后一个非空行」：正常退出时那里是 To see the GUI…，
    // 崩溃时才是 OSError/ImportError/Traceback 这类行。比在末尾几行里
    // 找关键词更准——ComfyUI 日志里常有被忽略的旧 ImportError，不能拿来定罪。
    let last = clean.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    let hit = [
        "already in use",
        "Traceback",
        "Exception",
        "Error",
        "error",
        "Failed",
        "failed",
        "失败",
    ]
    .iter()
    .any(|k| last.contains(k));
    if !hit {
        return None;
    }
    Some(last.chars().take(160).collect())
}

pub fn log_tail_reason(s: &ModelScript) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let path = s.log_actual_path();
    let mut f = std::fs::File::open(&path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(8 * 1024);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    f.take(16 * 1024).read_to_end(&mut bytes).ok()?;
    extract_log_tail_reason(&bytes, start > 0)
}

/// 调试追踪：启动流程的每个决策点落到 %TEMP%\ai-launcher-launch.log，
/// 用来回答「点了启动、提示已启动、一会儿又变已停止」到底死在哪一步。
pub fn trace(msg: &str) {
    // 默认不落盘：设 AI_LAUNCHER_TRACE=1 才写，排查「点了没起」时临时打开。
    if std::env::var_os("AI_LAUNCHER_TRACE").is_none() {
        return;
    }
    let path = std::env::temp_dir().join("ai-launcher-launch.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
}

/// 启动时日志降级的提示（主日志打不开 → 写了备用名），由 start_script 设置、
/// 调用方取走拼进成功消息。放在库里是因为 start_script 里那块 Windows 分支是
/// 独立作用域，局部变量带不出来。
fn log_note_slot() -> &'static std::sync::Mutex<Option<String>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn script_log_note(msg: String) {
    *log_note_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
}

pub fn take_script_log_note() -> Option<String> {
    log_note_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
}

/// 读取日志尾部（供右下角速度/日志显示）。
/// 只读文件尾部（最多 64 KiB）再取最后 N 行。
/// 原来 `read_to_string` 把整个日志读进内存：llama-server 跑久了日志能到
/// 几十上百 MB，而 refresh 每 3 秒在主线程调一次，界面就会一顿一顿的。
pub fn read_tail_lines(path: &std::path::Path, lines: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return String::new(),
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let cap = 64 * 1024u64;
    let start = len.saturating_sub(cap);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if f.take(cap).read_to_end(&mut buf).is_err() {
        return String::new();
    }
    // 从中间截断时跳过开头残缺的 UTF-8 续字节，避免单长行开头出现替换符
    let utf8_start = if start > 0 {
        buf.iter().position(|&b| (b & 0xC0) != 0x80).unwrap_or(buf.len())
    } else {
        0
    };
    let text = String::from_utf8_lossy(&buf[utf8_start..]);
    let all: Vec<&str> = text.lines().collect();
    // 从中间截断时第一行可能是半行，丢掉
    let skip = if start > 0 && all.len() > 1 { 1 } else { 0 };
    let tail = &all[skip..];
    let from = tail.len().saturating_sub(lines);
    tail[from..].join("\n")
}

/// Strata `/v1/telemetry` 探活状态（用于右侧监控面板区分正常、鉴权失败与旧版降级）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StrataProbeStatus {
    #[default]
    Ok,
    AuthRequired,
    LegacyStatus,
}

/// Strata 单个槽位的实时状态（来自 `work.slots[]`）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrataSlotInfo {
    pub index: usize,
    pub group: String,
    pub state: String,
    pub held_tokens: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub read_tokens: Option<u64>,
    pub generated_tokens: Option<u64>,
    pub tok_s: Option<f64>,
    pub request_id: String,
}

/// Strata 活跃或近期请求的脱敏摘要（来自 `work.requests[]` / `recent[]`）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrataRequestInfo {
    pub id: String,
    pub state: String,
    pub slot: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub reused_tokens: Option<u64>,
    pub generated_tokens: Option<u64>,
    pub queue_s: Option<f64>,
    pub first_engine_token_s: Option<f64>,
    pub duration_s: Option<f64>,
    pub outcome: String,
}

/// Strata 脱敏活动事件流条目（来自 `activity.events[]`）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrataActivityEvent {
    pub seq: u64,
    pub ts: String,
    pub request_id: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Default, Debug)]
pub struct StrataSnapshot {
    pub prefill_tok_s: Option<f64>,
    pub answer_tok_s: Option<f64>,
    pub context: Option<u64>,
    pub held_tokens: Option<u64>,
    pub active: Option<u64>,
    pub slots: Option<u64>,
    // Phase 1 原生监控扩展字段（/v1/telemetry Schema v1）
    pub probe_status: StrataProbeStatus,
    pub instance_id: String,
    pub instance_state: String,
    pub model_id: String,
    pub model_loaded: Option<bool>,
    pub slots_requested: Option<u64>,
    #[allow(dead_code)]
    pub occupied_slots: Option<u64>,
    pub waiting: Option<u64>,
    pub queued: Option<u64>,
    pub oldest_queue_s: Option<f64>,
    pub admission_reserved: Option<u64>,
    pub admission_limit: Option<u64>,
    pub admission_rejected: Option<u64>,
    pub queue_timeouts: Option<u64>,
    pub client_disconnect_cancels: Option<u64>,
    pub output_tokens_server_counter: Option<u64>,
    pub totals_requests: Option<u64>,
    pub totals_prompt_tokens: Option<u64>,
    pub totals_output_tokens: Option<u64>,
    pub max_slot_held_tokens: Option<u64>,
    pub slot_rows: Vec<StrataSlotInfo>,
    pub active_requests: Vec<StrataRequestInfo>,
    pub recent_requests: Vec<StrataRequestInfo>,
    pub activity_events: Vec<StrataActivityEvent>,
    // Strata 0.2.32 主引擎四级内存层级与投机采样遥测（来自 GET /metrics JSON）
    pub last_hit_rate: Option<f64>,
    pub last_pcie_share: Option<f64>,
    pub last_ram_blobs: Option<u64>,
    pub last_file_blobs: Option<u64>,
    pub last_file_mb: Option<f64>,
    pub last_drafts_offered: Option<u64>,
    pub last_drafts_accepted: Option<u64>,
    pub totals_drafts_offered: Option<u64>,
    pub totals_drafts_accepted: Option<u64>,
}

/// Strata `GET /metrics` JSON 返回的四级内存专家调度与投机采样遥测摘要。
#[derive(Clone, Default, Debug, PartialEq)]
pub struct StrataTierTelemetry {
    pub last_hit_rate: Option<f64>,
    pub last_pcie_share: Option<f64>,
    pub last_ram_blobs: Option<u64>,
    pub last_file_blobs: Option<u64>,
    pub last_file_mb: Option<f64>,
    pub last_drafts_offered: Option<u64>,
    pub last_drafts_accepted: Option<u64>,
    pub totals_drafts_offered: Option<u64>,
    pub totals_drafts_accepted: Option<u64>,
    pub live_tok_s: Option<f64>,
    pub live_prefill_tok_s_mean: Option<f64>,
}

impl StrataTierTelemetry {
    /// 将四级专家调度与投机采样指标合并到 `StrataSnapshot`（当快照速率缺失或为 0 时回填非零实时速率）。
    pub fn apply_to(&self, snap: &mut StrataSnapshot) {
        if self.last_hit_rate.is_some() {
            snap.last_hit_rate = self.last_hit_rate;
        }
        if self.last_pcie_share.is_some() {
            snap.last_pcie_share = self.last_pcie_share;
        }
        if self.last_ram_blobs.is_some() {
            snap.last_ram_blobs = self.last_ram_blobs;
        }
        if self.last_file_blobs.is_some() {
            snap.last_file_blobs = self.last_file_blobs;
        }
        if self.last_file_mb.is_some() {
            snap.last_file_mb = self.last_file_mb;
        }
        if self.last_drafts_offered.is_some() {
            snap.last_drafts_offered = self.last_drafts_offered;
        }
        if self.last_drafts_accepted.is_some() {
            snap.last_drafts_accepted = self.last_drafts_accepted;
        }
        if self.totals_drafts_offered.is_some() {
            snap.totals_drafts_offered = self.totals_drafts_offered;
        }
        if self.totals_drafts_accepted.is_some() {
            snap.totals_drafts_accepted = self.totals_drafts_accepted;
        }
        if snap.answer_tok_s.is_none()
            || (snap.answer_tok_s.is_some_and(|v| v <= 0.0)
                && self.live_tok_s.is_some_and(|v| v.is_finite() && v > 0.0))
        {
            snap.answer_tok_s = self.live_tok_s;
        }
        if snap.prefill_tok_s.is_none()
            || (snap.prefill_tok_s.is_some_and(|v| v <= 0.0)
                && self
                    .live_prefill_tok_s_mean
                    .is_some_and(|v| v.is_finite() && v > 0.0))
        {
            snap.prefill_tok_s = self.live_prefill_tok_s_mean;
        }
    }
}

/// 解析 Strata CLI 可执行路径：先读 scripts/strata-path.bat，再回落到本机 probe。
fn strata_cmd_from_env() -> Option<std::path::PathBuf> {
    let bat = scripts_dir().join("strata-path.bat");
    if let Ok(text) = std::fs::read_to_string(bat) {
        for line in text.lines() {
            let t = line.trim();
            if let Some(v) = t.strip_prefix("set \"STRATA=") {
                let p = v.trim_end_matches('"').trim();
                if !p.is_empty() {
                    return Some(std::path::PathBuf::from(p));
                }
            }
        }
    }
    let hint = crate::system::current_strata_hint();
    let bin = crate::system::StrataInfo::probe_with_hint(hint.as_deref()).bin;
    if !bin.is_empty() {
        return Some(std::path::PathBuf::from(bin));
    }
    None
}

/// 构造跨平台的 Strata CLI 调用命令：Windows `.cmd`/`.bat` 走 `win_cmd_batch` 防 `cmd /c` 剥引号，其余直接执行。
/// 含 cmd 元字符时返回 `None`，避免 `%VAR%` / `!VAR!` 展开或命令注入。
fn strata_cli_command(cmd: &std::path::Path, args: &[&str]) -> Option<std::process::Command> {
    #[cfg(target_os = "windows")]
    {
        let is_batch = cmd
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
            .unwrap_or(false);
        if is_batch {
            let cmd_str = cmd.to_string_lossy();
            if crate::proc::has_win_cmd_meta(&cmd_str)
                || args.iter().any(|a| crate::proc::has_win_cmd_meta(a))
            {
                return None;
            }
            return Some(crate::proc::win_cmd_batch(&cmd_str, args));
        }
    }
    let mut c = crate::proc::hidden(cmd);
    c.args(args);
    Some(c)
}

pub(super) fn extract_strata_preset_from_text(text: &str) -> Option<String> {
    for raw in text.lines() {
        if super::tune::is_script_comment(raw) {
            continue;
        }
        let toks = super::tune::split_cmd_tokens(raw);
        for (i, tok) in toks.iter().enumerate() {
            let low = tok.to_ascii_lowercase();
            let raw_val = if let Some(rest) = low
                .strip_prefix("--save-preset=")
                .or_else(|| low.strip_prefix("--preset="))
            {
                &tok[tok.len() - rest.len()..]
            } else if low == "--save-preset" || low == "--preset" {
                match toks.get(i + 1) {
                    Some(v) if !v.starts_with('-') && v != "^" && v != "\\" => v.as_str(),
                    _ => continue,
                }
            } else {
                continue;
            };
            let expanded = super::tune::expand_script_vars(raw_val, text, None);
            let val = expanded.trim();
            if !val.is_empty()
                && val
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
            {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn strata_preset_from_script(s: &ModelScript) -> Option<String> {
    let text = super::read_script_text(&s.path)?;
    extract_strata_preset_from_text(&text)
}

/// 按 preset 名读取 strata 真实 API key（`strata launch --show-key --preset <preset>`）。
pub fn strata_api_key_for_preset(preset: &str) -> Option<String> {
    let preset = preset.trim();
    if preset.is_empty() {
        return None;
    }
    let cmd = strata_cmd_from_env()?;
    let c = strata_cli_command(&cmd, &["launch", "--show-key", "--preset", preset])?;
    let (ok, stdout) = crate::system::run_cmd_timeout(
        c,
        std::time::Duration::from_secs(10),
        false,
    );
    if !ok {
        return None;
    }
    let key = stdout.trim().to_string();
    if key.is_empty() || key.contains('\n') || !super::valid_api_key(&key) {
        None
    } else {
        Some(key)
    }
}

/// 取 strata 脚本的真实 API key（日志里是星号，用 `strata launch --show-key` 拿）。
pub fn strata_api_key(s: &ModelScript) -> Option<String> {
    let preset = strata_preset_from_script(s)?;
    strata_api_key_for_preset(&preset)
}

fn json_opt_f64(v: Option<&serde_json::Value>) -> Option<f64> {
    v.and_then(|x| x.as_f64()).filter(|n| n.is_finite())
}

fn json_opt_u64(v: Option<&serde_json::Value>) -> Option<u64> {
    v.and_then(|x| x.as_u64())
}

fn json_str(v: Option<&serde_json::Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

fn parse_strata_request_item(item: &serde_json::Value) -> StrataRequestInfo {
    let id = json_str(item.get("id").or_else(|| item.get("request_id")));
    let state = json_str(item.get("state").or_else(|| item.get("phase")));
    let slot = json_opt_u64(item.get("slot"));
    let prompt_tokens = json_opt_u64(
        item.get("prompt_tokens")
            .or_else(|| item.get("prompt"))
            .or_else(|| item.get("prompt_read")),
    );
    let reused_tokens = json_opt_u64(
        item.get("reused_tokens")
            .or_else(|| item.get("cached_tokens"))
            .or_else(|| item.get("prompt_cache_hit_tokens")),
    );
    let generated_tokens = json_opt_u64(
        item.get("generated_tokens")
            .or_else(|| item.get("generated"))
            .or_else(|| item.get("output_tokens")),
    );
    let queue_s = json_opt_f64(
        item.get("queue_s")
            .or_else(|| item.get("queue_wait_s"))
            .or_else(|| item.get("admit_wait_s")),
    );
    let first_engine_token_s = json_opt_f64(item.get("first_engine_token_s"));
    let duration_s = json_opt_f64(
        item.get("duration_s")
            .or_else(|| item.get("total_s"))
            .or_else(|| item.get("elapsed_s")),
    );
    let outcome = json_str(item.get("outcome").or_else(|| item.get("status")));
    StrataRequestInfo {
        id,
        state,
        slot,
        prompt_tokens,
        reused_tokens,
        generated_tokens,
        queue_s,
        first_engine_token_s,
        duration_s,
        outcome,
    }
}

/// 解析 Strata `/v1/telemetry`（直接 JSON）或 `{"snapshot": ...}` 包装 JSON 为 `StrataSnapshot`。
pub(super) fn parse_strata_telemetry_json(body: &str) -> Option<StrataSnapshot> {
    let start = body.find('{')?;
    let end = body.rfind('}')?;
    if end < start {
        return None;
    }
    let v = serde_json::from_str::<serde_json::Value>(&body[start..=end]).ok()?;
    let snap = match v.get("snapshot") {
        Some(s) if s.is_object() => s,
        _ => &v,
    };
    if snap.get("rates").is_none()
        && snap.get("model").is_none()
        && snap.get("work").is_none()
        && snap.get("instance").is_none()
    {
        return None;
    }

    let inst = snap.get("instance");
    let model = snap.get("model");
    let work = snap.get("work");
    let rates = snap.get("rates");
    let totals = snap.get("totals");
    let activity = snap.get("activity");

    let mut slot_rows = Vec::new();
    let mut sum_held: u64 = 0;
    let mut any_held = false;
    let mut max_slot_held: Option<u64> = None;
    if let Some(arr) = work.and_then(|w| w.get("slots")).and_then(|s| s.as_array()) {
        any_held = true;
        for (idx, item) in arr.iter().take(64).enumerate() {
            let slot_idx = item
                .get("slot")
                .or_else(|| item.get("id"))
                .and_then(|x| x.as_u64())
                .map(|n| n as usize)
                .unwrap_or(idx);
            let held = json_opt_u64(item.get("held_tokens"));
            if let Some(h) = held {
                sum_held = sum_held.saturating_add(h);
                max_slot_held = Some(max_slot_held.map_or(h, |cur| cur.max(h)));
            }
            let group = json_str(item.get("group").or_else(|| item.get("replica")));
            let state = json_str(item.get("state").or_else(|| item.get("phase")));
            let prompt_tokens = json_opt_u64(
                item.get("prompt_tokens").or_else(|| item.get("prompt")),
            );
            let read_tokens = json_opt_u64(
                item.get("read_tokens").or_else(|| item.get("read")),
            );
            let generated_tokens = json_opt_u64(
                item.get("generated_tokens").or_else(|| item.get("generated")),
            );
            let tok_s = json_opt_f64(
                item.get("tok_s")
                    .or_else(|| item.get("tokens_per_s"))
                    .or_else(|| item.get("decode_tok_s"))
                    .or_else(|| item.get("rate_tok_s")),
            );
            let request_id = json_str(item.get("request_id").or_else(|| item.get("req_id")));
            slot_rows.push(StrataSlotInfo {
                index: slot_idx,
                group,
                state,
                held_tokens: held,
                prompt_tokens,
                read_tokens,
                generated_tokens,
                tok_s,
                request_id,
            });
        }
    }

    let active_requests: Vec<StrataRequestInfo> = work
        .and_then(|w| w.get("requests"))
        .and_then(|r| r.as_array())
        .map(|arr| arr.iter().take(20).map(parse_strata_request_item).collect())
        .unwrap_or_default();

    let recent_requests: Vec<StrataRequestInfo> = snap
        .get("recent")
        .or_else(|| work.and_then(|w| w.get("recent")))
        .and_then(|r| r.as_array())
        .map(|arr| arr.iter().take(20).map(parse_strata_request_item).collect())
        .unwrap_or_default();

    let activity_events: Vec<StrataActivityEvent> = activity
        .and_then(|a| a.get("events"))
        .and_then(|e| e.as_array())
        .map(|arr| {
            arr.iter()
                .take(32)
                .map(|ev| {
                    let seq = json_opt_u64(ev.get("seq")).unwrap_or(0);
                    let ts = json_str(
                        ev.get("ts")
                            .or_else(|| ev.get("timestamp"))
                            .or_else(|| ev.get("at")),
                    );
                    let request_id =
                        json_str(ev.get("request_id").or_else(|| ev.get("req_id")));
                    let kind = json_str(
                        ev.get("kind")
                            .or_else(|| ev.get("event"))
                            .or_else(|| ev.get("type"))
                            .or_else(|| ev.get("phase")),
                    );
                    let detail = json_str(
                        ev.get("detail")
                            .or_else(|| ev.get("message"))
                            .or_else(|| ev.get("outcome")),
                    );
                    StrataActivityEvent {
                        seq,
                        ts,
                        request_id,
                        kind,
                        detail,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let prefill_tok_s = json_opt_f64(rates.and_then(|r| {
        r.get("prefill_tok_s")
            .or_else(|| r.get("prefill_tok_s_mean"))
            .or_else(|| r.get("live_prefill_tok_s_mean"))
    }));
    let mut answer_tok_s = json_opt_f64(rates.and_then(|r| {
        r.get("answer_tok_s")
            .or_else(|| r.get("decode_tok_s"))
            .or_else(|| r.get("tok_s"))
            .or_else(|| r.get("live_tok_s"))
    }));
    if answer_tok_s.is_none_or(|v| v <= 0.0) {
        let slot_sum: f64 = slot_rows
            .iter()
            .filter_map(|s| s.tok_s)
            .filter(|v| v.is_finite() && *v > 0.0)
            .sum();
        if slot_sum > 0.0 {
            answer_tok_s = Some(slot_sum);
        } else if let Some(recent_tps) = recent_requests.first().and_then(|r| {
            match (r.generated_tokens, r.duration_s) {
                (Some(g), Some(d)) if g > 0 && d.is_finite() && d > 0.05 => Some(g as f64 / d),
                _ => None,
            }
        }) {
            answer_tok_s = Some(recent_tps);
        }
    }

    Some(StrataSnapshot {
        prefill_tok_s,
        answer_tok_s,
        context: json_opt_u64(model.and_then(|m| m.get("context"))),
        active: json_opt_u64(work.and_then(|w| w.get("active"))),
        slots: json_opt_u64(work.and_then(|w| w.get("slots_effective"))),
        held_tokens: if any_held { Some(sum_held) } else { None },
        probe_status: StrataProbeStatus::Ok,
        instance_id: json_str(inst.and_then(|i| i.get("id"))),
        instance_state: json_str(inst.and_then(|i| i.get("state"))),
        model_id: json_str(model.and_then(|m| m.get("id"))),
        model_loaded: model.and_then(|m| m.get("loaded")).and_then(|x| x.as_bool()),
        slots_requested: json_opt_u64(work.and_then(|w| w.get("slots_requested"))),
        occupied_slots: json_opt_u64(work.and_then(|w| w.get("occupied_slots"))),
        waiting: json_opt_u64(work.and_then(|w| w.get("waiting"))),
        queued: json_opt_u64(work.and_then(|w| w.get("queued"))),
        oldest_queue_s: json_opt_f64(work.and_then(|w| w.get("oldest_queue_s"))),
        admission_reserved: json_opt_u64(work.and_then(|w| w.get("admission_reserved"))),
        admission_limit: json_opt_u64(work.and_then(|w| w.get("admission_limit"))),
        admission_rejected: json_opt_u64(work.and_then(|w| w.get("admission_rejected"))),
        queue_timeouts: json_opt_u64(work.and_then(|w| w.get("queue_timeouts"))),
        client_disconnect_cancels: json_opt_u64(
            work.and_then(|w| w.get("client_disconnect_cancels")),
        ),
        output_tokens_server_counter: json_opt_u64(
            rates.and_then(|r| r.get("output_tokens_server_counter")),
        ),
        totals_requests: json_opt_u64(
            totals.and_then(|t| t.get("requests").or_else(|| t.get("requests_total"))),
        ),
        totals_prompt_tokens: json_opt_u64(
            totals.and_then(|t| t.get("prompt_tokens").or_else(|| t.get("prompt_tokens_total"))),
        ),
        totals_output_tokens: json_opt_u64(
            totals.and_then(|t| {
                t.get("output_tokens")
                    .or_else(|| t.get("output_tokens_total"))
                    .or_else(|| t.get("generated_tokens"))
            }),
        ),
        max_slot_held_tokens: max_slot_held,
        slot_rows,
        active_requests,
        recent_requests,
        activity_events,
        ..Default::default()
    })
}

/// 老版本 Strata `/v1/telemetry` 返回 404 时，降级解析 `/v1/status`。
pub(super) fn parse_strata_status_fallback_json(body: &str) -> Option<StrataSnapshot> {
    let start = body.find('{')?;
    let end = body.rfind('}')?;
    if end < start {
        return None;
    }
    let v = serde_json::from_str::<serde_json::Value>(&body[start..=end]).ok()?;
    let state = json_str(v.get("state").or_else(|| v.get("status")));
    let model_id = json_str(v.get("model").or_else(|| v.get("model_id")));
    let context = json_opt_u64(v.get("context").or_else(|| v.get("ctx")));
    let active = json_opt_u64(v.get("active"));
    let slots = json_opt_u64(v.get("slots").or_else(|| v.get("slots_effective")));
    if state.is_empty() && model_id.is_empty() && context.is_none() && active.is_none() {
        return None;
    }
    Some(StrataSnapshot {
        probe_status: StrataProbeStatus::LegacyStatus,
        instance_state: if state.is_empty() {
            "ready".to_string()
        } else {
            state
        },
        model_id,
        model_loaded: v.get("loaded").and_then(|x| x.as_bool()),
        context,
        active,
        slots,
        ..Default::default()
    })
}

fn strata_telemetry_env_key() -> Option<String> {
    let k = std::env::var("STRATA_TELEMETRY_KEY").ok()?;
    let t = k.trim();
    if !t.is_empty() && super::valid_api_key(t) {
        Some(t.to_string())
    } else {
        None
    }
}

/// 解析 Strata `GET /metrics` JSON 中的四级专家调度与投机采样遥测字段。
pub(super) fn parse_strata_metrics_json(body: &str) -> Option<StrataTierTelemetry> {
    let start = body.find('{')?;
    let end = body.rfind('}')?;
    if end < start {
        return None;
    }
    let v = serde_json::from_str::<serde_json::Value>(&body[start..=end]).ok()?;
    if v.get("engine").is_none()
        && v.get("live").is_none()
        && v.get("totals").is_none()
        && v.get("requests").is_none()
    {
        return None;
    }
    let last_req = v
        .get("requests")
        .and_then(|r| r.as_array())
        .and_then(|arr| arr.first());
    let totals = v.get("totals");
    let live = v.get("live");
    Some(StrataTierTelemetry {
        last_hit_rate: json_opt_f64(last_req.and_then(|r| r.get("hit_rate"))),
        last_pcie_share: json_opt_f64(last_req.and_then(|r| r.get("pcie_share"))),
        last_ram_blobs: json_opt_u64(last_req.and_then(|r| r.get("ram_blobs"))),
        last_file_blobs: json_opt_u64(last_req.and_then(|r| r.get("file_blobs"))),
        last_file_mb: json_opt_f64(last_req.and_then(|r| r.get("file_mb"))),
        last_drafts_offered: json_opt_u64(last_req.and_then(|r| r.get("drafts_offered"))),
        last_drafts_accepted: json_opt_u64(last_req.and_then(|r| r.get("drafts_accepted"))),
        totals_drafts_offered: json_opt_u64(totals.and_then(|t| t.get("drafts_offered"))),
        totals_drafts_accepted: json_opt_u64(totals.and_then(|t| t.get("drafts_accepted"))),
        live_tok_s: json_opt_f64(live.and_then(|l| l.get("tok_s"))),
        live_prefill_tok_s_mean: json_opt_f64(live.and_then(|l| l.get("prefill_tok_s_mean"))),
    })
}

/// 通过 `GET /metrics`（及 Prometheus 文本端点兜底）拉取 Strata 四级专家调度与投机采样遥测（失败静默返回 `None`）。
pub fn fetch_strata_tier_telemetry(port: &str, key: Option<&str>) -> Option<StrataTierTelemetry> {
    let mut out = if let Ok(body) = http_get_auth_status(port, "/metrics", key) {
        parse_strata_metrics_json(&body).or_else(|| {
            let (live_tok, live_prefill, hit_rate) = parse_strata_prometheus_live(&body)?;
            Some(StrataTierTelemetry {
                last_hit_rate: hit_rate,
                live_tok_s: live_tok,
                live_prefill_tok_s_mean: live_prefill,
                ..Default::default()
            })
        })
    } else {
        None
    };
    let need_live_fallback = out.as_ref().is_none_or(|t| {
        t.live_tok_s.is_none_or(|v| v <= 0.0)
            && t.live_prefill_tok_s_mean.is_none_or(|v| v <= 0.0)
    });
    if need_live_fallback {
        for path in ["/metrics?format=prometheus", "/metrics/prometheus"] {
            if let Ok(prom_body) = http_get_auth_status(port, path, key) {
                if let Some((live_tok, live_prefill, hit_rate)) =
                    parse_strata_prometheus_live(&prom_body)
                {
                    let target = out.get_or_insert_with(StrataTierTelemetry::default);
                    if target.live_tok_s.is_none_or(|v| v <= 0.0) && live_tok.is_some() {
                        target.live_tok_s = live_tok;
                    }
                    if target.live_prefill_tok_s_mean.is_none_or(|v| v <= 0.0)
                        && live_prefill.is_some()
                    {
                        target.live_prefill_tok_s_mean = live_prefill;
                    }
                    if target.last_hit_rate.is_none() && hit_rate.is_some() {
                        target.last_hit_rate = hit_rate;
                    }
                    break;
                }
            }
        }
    }
    out
}

fn strata_telemetry_with_fallback(
    port: &str,
    primary_key: Option<&str>,
) -> Result<Option<StrataSnapshot>, u16> {
    let mut snap_res = match http_get_auth_status(port, "/v1/telemetry", primary_key) {
        Ok(body) => parse_strata_telemetry_json(&body),
        Err(404) => match http_get_auth_status(port, "/v1/status", primary_key) {
            Ok(status_body) => parse_strata_status_fallback_json(&status_body),
            Err(code @ (401 | 403)) => return Err(code),
            Err(_) => return Err(404),
        },
        Err(code) => return Err(code),
    };
    if let Some(ref mut snap) = snap_res {
        if let Some(tier) = fetch_strata_tier_telemetry(port, primary_key) {
            tier.apply_to(snap);
        }
    }
    Ok(snap_res)
}

/// 通过本机 HTTP `GET /v1/telemetry` 零子进程拉取 Strata 实时快照。
/// 先用已知 Key / 无鉴权直接请求；401/403 时依次尝试 `STRATA_TELEMETRY_KEY` 与 preset key 重试，404 时降级 `/v1/status`。
pub fn strata_snapshot(s: &ModelScript) -> Option<StrataSnapshot> {
    let port = port_override_for(&script_key(s)).unwrap_or_else(|| s.port.clone());
    let key0 = strata_fast_api_key(s, &port).or_else(strata_telemetry_env_key);
    match strata_telemetry_with_fallback(&port, key0.as_deref()) {
        Ok(snap) => snap,
        Err(401 | 403) => {
            if let Some(tk) = strata_telemetry_env_key() {
                if key0.as_deref() != Some(tk.as_str()) {
                    if let Ok(Some(snap)) = strata_telemetry_with_fallback(&port, Some(&tk)) {
                        return Some(snap);
                    }
                }
            }
            if strata_preset_from_script(s).is_some() {
                let key1 = strata_api_key_cached(s, key0.is_some());
                if key1 != key0 {
                    if let Ok(Some(snap)) = strata_telemetry_with_fallback(&port, key1.as_deref()) {
                        return Some(snap);
                    }
                }
            }
            Some(StrataSnapshot {
                probe_status: StrataProbeStatus::AuthRequired,
                ..Default::default()
            })
        }
        Err(_) => None,
    }
}

/// 通过本机 HTTP `GET /v1/telemetry` 零子进程拉取模型库直启 Strata 实时快照（支持全局 Key > `--no-api-key` > 端口 Key > 模型 `api_key` > 环境变量/preset key）。
pub fn strata_snapshot_by_preset(
    port: &str,
    cache_id: &str,
    preset: &str,
    model_api_key: &str,
    no_api_key: bool,
) -> Option<StrataSnapshot> {
    let key0 = strata_fast_api_key_preset_with_key(cache_id, preset, port, model_api_key, no_api_key)
        .or_else(|| if no_api_key { None } else { strata_telemetry_env_key() });
    match strata_telemetry_with_fallback(port, key0.as_deref()) {
        Ok(snap) => snap,
        Err(401 | 403) => {
            if let Some(tk) = strata_telemetry_env_key() {
                if key0.as_deref() != Some(tk.as_str()) {
                    if let Ok(Some(snap)) = strata_telemetry_with_fallback(port, Some(&tk)) {
                        return Some(snap);
                    }
                }
            }
            if !no_api_key {
                let key1 = strata_api_key_by_preset_cached(cache_id, preset, key0.is_some());
                if key1 != key0 {
                    if let Ok(Some(snap)) = strata_telemetry_with_fallback(port, key1.as_deref()) {
                        return Some(snap);
                    }
                }
            }
            Some(StrataSnapshot {
                probe_status: StrataProbeStatus::AuthRequired,
                ..Default::default()
            })
        }
        Err(_) => None,
    }
}

/// 后台线程解析 Strata 遥测 SSE 鉴权 Key（脚本版：快路径 → STRATA_TELEMETRY_KEY → preset key；`force_refresh` 为真时强制刷新 preset 缓存）。
pub fn resolve_strata_telemetry_key_for_script(
    s: &ModelScript,
    force_refresh: bool,
) -> Option<String> {
    if force_refresh {
        return strata_api_key_cached(s, true).or_else(strata_telemetry_env_key);
    }
    let port = port_override_for(&script_key(s)).unwrap_or_else(|| s.port.clone());
    strata_fast_api_key(s, &port)
        .or_else(strata_telemetry_env_key)
        .or_else(|| strata_api_key_cached(s, false))
}

/// 后台线程解析 Strata 遥测 SSE 鉴权 Key（模型库直启版：全局 Key > `--no-api-key` > 端口 Key > 模型 `api_key` > STRATA_TELEMETRY_KEY / preset key）。
pub fn resolve_strata_telemetry_key_for_preset(
    port: &str,
    cache_id: &str,
    preset: &str,
    model_api_key: &str,
    no_api_key: bool,
    force_refresh: bool,
) -> Option<String> {
    let gk = super::global_strata_api_key();
    let gk_trim = gk.trim();
    if !gk_trim.is_empty() && super::valid_api_key(gk_trim) {
        return Some(gk_trim.to_string());
    }
    if no_api_key {
        return None;
    }
    if force_refresh {
        return strata_api_key_by_preset_cached(cache_id, preset, true)
            .or_else(strata_telemetry_env_key);
    }
    strata_fast_api_key_preset_with_key(cache_id, preset, port, model_api_key, false)
        .or_else(strata_telemetry_env_key)
        .or_else(|| strata_api_key_by_preset_cached(cache_id, preset, false))
}

/// 解析 Strata `/v1/telemetry/stream` 的单条 SSE 行（支持 `data: {...}`）。
pub fn parse_strata_telemetry_sse_line(line: &str) -> Option<StrataSnapshot> {
    let trimmed = line.trim();
    let data = trimmed.strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    parse_strata_telemetry_json(data)
}

/// Strata `/v1/telemetry/stream` SSE 流退出原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrataStreamStop {
    Cancelled,
    Unsupported,
    AuthRequired,
    Disconnected,
}

/// 连接本机 Strata `GET /v1/telemetry/stream` SSE 实时流，每收到有效快照即回调 `on_snapshot`。
/// 零外部依赖，通过 1.5s 读超时轮询 `stop` 标志确保折叠/暂停/退出时迅速退出。
pub fn stream_strata_telemetry(
    port: &str,
    bearer: Option<&str>,
    stop: &std::sync::atomic::AtomicBool,
    mut on_snapshot: impl FnMut(StrataSnapshot),
) -> StrataStreamStop {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    const MAX_SSE_LINE_BYTES: usize = 2 * 1024 * 1024;

    if stop.load(Ordering::Relaxed) {
        return StrataStreamStop::Cancelled;
    }
    let p = port.trim();
    let Ok(sock) = format!("127.0.0.1:{}", p).parse::<SocketAddr>() else {
        return StrataStreamStop::Disconnected;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&sock, Duration::from_millis(1200)) else {
        return StrataStreamStop::Disconnected;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    let auth_hdr = match bearer
        .map(|k| k.trim().replace(['\r', '\n'], ""))
        .filter(|k| !k.is_empty())
    {
        Some(k) => format!("Authorization: Bearer {}\r\n", k),
        None => String::new(),
    };
    let req = format!(
        "GET /v1/telemetry/stream HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: text/event-stream\r\nCache-Control: no-cache\r\n{}Connection: close\r\n\r\n",
        p, auth_hdr
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return StrataStreamStop::Disconnected;
    }

    let mut reader = BufReader::new(stream);
    let (status, _, resp_headers) = match read_http_status_and_headers_capped(&mut reader, Some(stop)) {
        Ok(v) => v,
        Err(HttpHeaderReadErr::Cancelled) => return StrataStreamStop::Cancelled,
        Err(_) => return StrataStreamStop::Disconnected,
    };
    match status {
        200 => {}
        401 | 403 => return StrataStreamStop::AuthRequired,
        404 | 405 | 501 => return StrataStreamStop::Unsupported,
        _ => return StrataStreamStop::Disconnected,
    }

    let mut body_reader: Box<dyn BufRead> = if crate::router::headers_have_chunked(&resp_headers) {
        Box::new(BufReader::new(crate::router::ChunkedReader::new(reader)))
    } else {
        Box::new(reader)
    };

    let mut raw_line: Vec<u8> = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            return StrataStreamStop::Cancelled;
        }
        let limit = (MAX_SSE_LINE_BYTES + 1).saturating_sub(raw_line.len()) as u64;
        match std::io::Read::take(&mut body_reader, limit).read_until(b'\n', &mut raw_line) {
            Ok(0) => return StrataStreamStop::Disconnected,
            Ok(_) => {
                if stop.load(Ordering::Relaxed) {
                    return StrataStreamStop::Cancelled;
                }
                if raw_line.len() > MAX_SSE_LINE_BYTES {
                    return StrataStreamStop::Disconnected;
                }
                let line = String::from_utf8_lossy(&raw_line);
                if let Some(snap) = parse_strata_telemetry_sse_line(&line) {
                    on_snapshot(snap);
                }
                raw_line.clear();
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                if raw_line.len() > MAX_SSE_LINE_BYTES {
                    return StrataStreamStop::Disconnected;
                }
                continue;
            }
            Err(_) => return StrataStreamStop::Disconnected,
        }
    }
}

pub fn read_log_tail(s: &ModelScript, lines: usize) -> String {
    read_tail_lines(&s.log_actual_path(), lines)
}

/// 清空某个脚本的日志文件（详情页「清空日志」按钮）。
/// 优先清空当前实际显示的日志（含备用 `<stem>.<pid>.log`），文件被运行中的进程占着时返回 false。
pub fn clear_log(s: &ModelScript) -> bool {
    let actual = s.log_actual_path();
    let ok = std::fs::File::create(&actual).is_ok();
    let main = s.log_path();
    if actual != main {
        let _ = std::fs::File::create(&main);
    }
    ok
}

/// 从一段文本里找速度单位（`tokens per second` / `tok/s` / `t/s`）前的数字，返回 `"NNN t/s"`。
fn extract_speed_num(text: &str) -> Option<String> {
    for unit in ["tokens per second", "tok/s", "t/s"] {
        if let Some(idx) = text.find(unit) {
            let prefix = &text[..idx];
            let mut num = String::new();
            for ch in prefix.chars().rev() {
                if ch.is_ascii_digit() || ch == '.' {
                    num.push(ch);
                } else if !num.is_empty() {
                    break;
                }
            }
            let num: String = num.chars().rev().collect();
            if !num.is_empty() && num.parse::<f64>().is_ok_and(|v| v.is_finite() && v > 0.0) {
                return Some(format!("{} t/s", num));
            }
        }
    }
    None
}

/// 把上下文 token 数格式化为易读字符串（整千字节显示如 `256K`）。
fn format_ctx_tokens(v: u64) -> String {
    if v.is_multiple_of(1024) {
        format!("{}K", v / 1024)
    } else {
        format!("{}", v)
    }
}

/// 从日志里提取速度信息（预填/解码速度），取日志中**最新**的一次推理结果。
/// 兼容原始 llama.cpp 日志（`prompt eval time ... tokens per second` / `eval time ...` / `tg = ... t/s`）
/// 以及 `--wrap` 中文日志（`预填速度 ... tok/s` / `输出完成 ... 速度 ... tok/s` / `已生成 ... 速度 ... tok/s`）。
/// 返回 (预填速度, 解码速度)，未推理过则为空字符串。
pub fn extract_speed(log: &str) -> (String, String) {
    let mut prompt = String::new(); // 预填速度
    let mut eval = String::new();   // 解码速度

    for line in log.lines() {
        // 先判类别：原始 llama.cpp + `--wrap` 中文格式
        let is_prompt = line.contains("prompt eval")
            || line.contains("预填速度")
            || (line.contains("预填") && (line.contains("tok/s") || line.contains("t/s")));
        let is_eval = (line.contains("eval time") && !line.contains("prompt eval"))
            || line.contains("tg =")
            || line.contains("tg=")
            || line.contains("输出完成")
            || line.contains("已生成")
            || (line.contains("解码") && (line.contains("tok/s") || line.contains("t/s")));

        // 若一行里同时含「预填」与「解码」两个速度字段，分别切片提取，避免漏掉解码速度
        if is_prompt && is_eval {
            if let Some(i) = line.find("预填速度").or_else(|| line.find("预填")) {
                if let Some(sp) = extract_speed_num(&line[i..]) {
                    prompt = sp;
                }
            }
            if let Some(i) = line
                .find("解码")
                .or_else(|| line.find("tg ="))
                .or_else(|| line.find("tg="))
            {
                if let Some(sp) = extract_speed_num(&line[i..]) {
                    eval = sp;
                }
            }
            continue;
        }
        // 若一行里同时含前缀数字（如 token 数）和速度，尽量从关键字后切分再提取
        let slice = if let Some(i) = line.find("预填速度") {
            &line[i..]
        } else if let Some(i) = line.find("预填") {
            &line[i..]
        } else if let Some(i) = line.find("解码") {
            &line[i..]
        } else {
            line
        };

        if let Some(sp) = extract_speed_num(slice) {
            if is_prompt {
                prompt = sp;
            } else if is_eval {
                eval = sp;
            } else if prompt.is_empty() {
                prompt = sp;
            } else {
                eval = sp;
            }
        }
    }

    (prompt, eval)
}

/// 运行时统计（预填/解码速度、草稿接受率、KV 上下文、槽位与请求计数）。
#[derive(Clone, Default, Debug)]
pub struct RuntimeStats {
    pub prompt_speed: String,
    pub eval_speed: String,
    pub draft_accept: String,
    pub kv_ctx: String,
    pub prompt_tps: Option<f64>,
    pub eval_tps: Option<f64>,
    pub prompt_tokens_total: Option<u64>,
    pub predicted_tokens_total: Option<u64>,
    pub draft_offered: Option<u64>,
    pub draft_accepted: Option<u64>,
    pub requests_processing: Option<u64>,
    pub requests_deferred: Option<u64>,
    pub kv_cache_usage_ratio: Option<f64>,
    pub kv_cache_tokens: Option<u64>,
    pub n_ctx: Option<u64>,
    pub total_slots: Option<u64>,
    pub model_alias: String,
}

impl RuntimeStats {
    /// 用备用来源（如 `/metrics` 与 `/props`）补齐当前为空的字段。
    pub fn merge_fallback(&mut self, other: &RuntimeStats) {
        if self.prompt_speed.is_empty() && !other.prompt_speed.is_empty() {
            self.prompt_speed = other.prompt_speed.clone();
        }
        if self.eval_speed.is_empty() && !other.eval_speed.is_empty() {
            self.eval_speed = other.eval_speed.clone();
        }
        if self.draft_accept.is_empty() && !other.draft_accept.is_empty() {
            self.draft_accept = other.draft_accept.clone();
        }
        if self.kv_ctx.is_empty() && !other.kv_ctx.is_empty() {
            self.kv_ctx = other.kv_ctx.clone();
        }
        if self.prompt_tps.is_none() {
            self.prompt_tps = other.prompt_tps;
        }
        if self.eval_tps.is_none() {
            self.eval_tps = other.eval_tps;
        }
        if self.prompt_tokens_total.is_none() {
            self.prompt_tokens_total = other.prompt_tokens_total;
        }
        if self.predicted_tokens_total.is_none() {
            self.predicted_tokens_total = other.predicted_tokens_total;
        }
        if self.draft_offered.is_none() {
            self.draft_offered = other.draft_offered;
        }
        if self.draft_accepted.is_none() {
            self.draft_accepted = other.draft_accepted;
        }
        if self.requests_processing.is_none() {
            self.requests_processing = other.requests_processing;
        }
        if self.requests_deferred.is_none() {
            self.requests_deferred = other.requests_deferred;
        }
        if self.kv_cache_usage_ratio.is_none() {
            self.kv_cache_usage_ratio = other.kv_cache_usage_ratio;
        }
        if self.kv_cache_tokens.is_none() {
            self.kv_cache_tokens = other.kv_cache_tokens;
        }
        if self.n_ctx.is_none() {
            self.n_ctx = other.n_ctx;
        }
        if self.total_slots.is_none() {
            self.total_slots = other.total_slots;
        }
        if self.model_alias.is_empty() && !other.model_alias.is_empty() {
            self.model_alias = other.model_alias.clone();
        }
    }
}

/// 从 `--wrap` 的中文行里解析草稿接受率，如 `🎲 MTP 草稿接受率 76%（41/54）`。
fn extract_wrap_draft_accept(line: &str) -> Option<String> {
    let idx = line.find("草稿接受率")?;
    let rest = &line[idx + "草稿接受率".len()..];
    // 优先用括号内的精确分子/分母（例如 `（41/54）` 或 `(41/54)`）保留一位小数
    let inner = rest
        .split_once('（')
        .and_then(|(_, r)| r.split_once('）').map(|(a, _)| a))
        .or_else(|| {
            rest.split_once('(')
                .and_then(|(_, r)| r.split_once(')').map(|(a, _)| a))
        });
    if let Some(frac) = inner {
        if let Some((a, b)) = frac.split_once('/') {
            if let (Ok(acc), Ok(gen)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                if acc.is_finite() && gen.is_finite() && acc >= 0.0 && gen > 0.0 {
                    let pct = (acc / gen).clamp(0.0, 1.0) * 100.0;
                    if pct.is_finite() {
                        return Some(format!("{:.1}%", pct));
                    }
                }
            }
        }
    }
    // 退而求其次：直接取 `%` 前的数字
    if let Some(pct) = rest.find('%') {
        let mut num = String::new();
        for ch in rest[..pct].chars().rev() {
            if ch.is_ascii_digit() || ch == '.' {
                num.push(ch);
            } else if !num.is_empty() {
                break;
            }
        }
        let num: String = num.chars().rev().collect();
        if let Ok(v) = num.parse::<f64>() {
            if v.is_finite() && v >= 0.0 {
                return Some(format!("{:.1}%", v.clamp(0.0, 100.0)));
            }
        }
    }
    None
}

/// 从日志提取运行时统计（取日志中**最新**一条匹配）。各项无数据则为空字符串。
pub fn extract_stats(log: &str) -> RuntimeStats {
    let (prompt_speed, eval_speed) = extract_speed(log);

    // 草稿接受率：
    // 1. 原始 llama.cpp：`draft acceptance = 0.75926 ( 41 accepted / 54 generated)`
    // 2. `--wrap` 中文：`🎲 MTP 草稿接受率 76%（41/54）`
    let mut draft_accept = String::new();
    for line in log.lines() {
        if let Some(idx) = line.find("draft acceptance") {
            let rest = &line[idx + "draft acceptance".len()..];
            if let Some(eq) = rest.find('=') {
                let num = rest[eq + 1..].split_whitespace().next().unwrap_or("");
                if let Ok(v) = num.parse::<f64>() {
                    if v.is_finite() && v >= 0.0 {
                        draft_accept = format!("{:.1}%", v.clamp(0.0, 1.0) * 100.0);
                    }
                }
            }
        } else if let Some(da) = extract_wrap_draft_accept(line) {
            draft_accept = da;
        }
    }

    // KV 上下文：
    // 1. 原始 llama.cpp：`n_ctx_slot = 262144` 或 `n_ctx = 262144`
    // 2. `--wrap` 中文：`上下文 262144 tokens`
    let mut kv_ctx = String::new();
    let mut n_ctx_num: Option<u64> = None;
    for line in log.lines() {
        if let Some(idx) = line.find("n_ctx_slot") {
            let rest = &line[idx + "n_ctx_slot".len()..];
            if let Some(eq) = rest.find('=') {
                let raw = rest[eq + 1..].split_whitespace().next().unwrap_or("");
                let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
                if let Ok(v) = digits.parse::<u64>() {
                    if v > 0 {
                        n_ctx_num = Some(v);
                        kv_ctx = format_ctx_tokens(v);
                    }
                }
            }
        } else if let Some(idx) = line.find("n_ctx =") {
            let rest = &line[idx + "n_ctx =".len()..];
            let raw = rest.split_whitespace().next().unwrap_or("");
            let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u64>() {
                if v > 0 {
                    n_ctx_num = Some(v);
                    kv_ctx = format_ctx_tokens(v);
                }
            }
        } else if let Some(idx) = line.find("上下文 ") {
            let rest = &line[idx + "上下文 ".len()..];
            let raw = rest.split_whitespace().next().unwrap_or("");
            let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u64>() {
                if v >= 512 {
                    n_ctx_num = Some(v);
                    kv_ctx = format_ctx_tokens(v);
                }
            }
        }
    }

    let parse_tps = |s: &str| {
        s.split_whitespace()
            .next()
            .and_then(|x| x.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    let prompt_tps = parse_tps(&prompt_speed);
    let eval_tps = parse_tps(&eval_speed);

    RuntimeStats {
        prompt_speed,
        eval_speed,
        draft_accept,
        kv_ctx,
        prompt_tps,
        eval_tps,
        n_ctx: n_ctx_num,
        ..Default::default()
    }
}

#[cfg(test)]
mod sse_bench_tests {
    use super::parse_sse_bench_line;

    #[test]
    fn test_parse_sse_bench_line_variants() {
        let (has, pp, tg, comp) = parse_sse_bench_line(
            r#"data: {"choices":[{"delta":{"content":"你好"}}]}"#,
        );
        assert!(has);
        assert_eq!(pp, None);
        assert_eq!(tg, None);
        assert_eq!(comp, None);

        let (has2, pp2, tg2, comp2) = parse_sse_bench_line(
            r#"data: {"choices":[{"delta":{"reasoning_content":"思考"}}],"timings":{"prompt_per_second":1234.5,"predicted_per_second":210.4},"usage":{"completion_tokens":88}}"#,
        );
        assert!(has2);
        assert_eq!(pp2, Some(1234.5));
        assert_eq!(tg2, Some(210.4));
        assert_eq!(comp2, Some(88));

        let (has_r, _, _, _) = parse_sse_bench_line(
            r#"data: {"choices":[{"delta":{"reasoning_content":null,"reasoning":"step"}}]}"#,
        );
        assert!(has_r);

        let (has3, _, _, _) = parse_sse_bench_line("data: [DONE]");
        assert!(!has3);

        let q = super::parse_quick_chat_json(
            r#"{"choices":[{"message":{"content":"","reasoning_content":null,"reasoning":"先思考"}}]}"#,
            100,
        )
        .unwrap();
        assert_eq!(q.reasoning, "先思考");
    }

    #[test]
    fn test_base64_encode() {
        assert_eq!(super::base64_encode(b""), "");
        assert_eq!(super::base64_encode(b"f"), "Zg==");
        assert_eq!(super::base64_encode(b"fo"), "Zm8=");
        assert_eq!(super::base64_encode(b"foo"), "Zm9v");
        assert_eq!(super::base64_encode(b"hello!"), "aGVsbG8h");
    }

    #[test]
    fn test_parse_strata_telemetry_non_object_fields_no_panic() {
        let bad = r#"{"rates":null,"model":"oops","work":123}"#;
        let snap = super::parse_strata_telemetry_json(bad).unwrap();
        assert_eq!(snap.prefill_tok_s, None);
        assert_eq!(snap.context, None);
        assert_eq!(snap.active, None);
    }

    #[test]
    fn test_extract_inline_api_key() {
        assert_eq!(
            super::extract_inline_api_key("rem --api-key ignored\nstrata launch --port 8080 --api-key sk-live-1\n"),
            Some("sk-live-1".to_string())
        );
        assert_eq!(
            super::extract_inline_api_key("strata launch --api-key=\"sk-eq-2\" --port 8080\n"),
            Some("sk-eq-2".to_string())
        );
        assert_eq!(
            super::extract_inline_api_key("set \"KEY=sk-var-3\"\nstrata launch --api-key %KEY%\n"),
            Some("sk-var-3".to_string())
        );
        assert_eq!(
            super::extract_inline_api_key("# --api-key commented\nstrata launch --no-api-key\n"),
            None
        );
    }

    #[test]
    fn test_parse_strata_telemetry_schema_v1_extended() {
        let body = r#"{
            "snapshot": {
                "instance": { "id": "inst-42", "state": "ready" },
                "model": { "id": "qwen3-32b", "loaded": true, "context": 65536 },
                "work": {
                    "active": 2,
                    "slots_effective": 4,
                    "slots_requested": 4,
                    "occupied_slots": 2,
                    "waiting": 1,
                    "queued": 1,
                    "oldest_queue_s": 0.42,
                    "admission_reserved": 3,
                    "admission_limit": 8,
                    "admission_rejected": 0,
                    "queue_timeouts": 1,
                    "client_disconnect_cancels": 2,
                    "slots": [
                        { "slot": 0, "group": "g0", "state": "decode", "held_tokens": 1200, "prompt_tokens": 1000, "read_tokens": 1000, "generated_tokens": 200, "tok_s": 48.5, "request_id": "req-1" },
                        { "slot": 1, "group": "g0", "state": "prefill", "held_tokens": 800, "prompt_tokens": 2048, "read_tokens": 800, "generated_tokens": 0, "request_id": "req-2" }
                    ],
                    "requests": [
                        { "id": "req-1", "state": "decode", "slot": 0, "prompt_tokens": 1000, "generated_tokens": 200, "queue_s": 0.05, "first_engine_token_s": 0.18 }
                    ]
                },
                "recent": [
                    { "id": "req-0", "outcome": "ok", "prompt_tokens": 512, "generated_tokens": 128, "duration_s": 2.4 }
                ],
                "rates": {
                    "prefill_tok_s": 1820.0,
                    "answer_tok_s": 48.5,
                    "output_tokens_server_counter": 12345
                },
                "totals": {
                    "requests": 19,
                    "prompt_tokens": 40000,
                    "output_tokens": 12345
                },
                "activity": {
                    "events": [
                        { "seq": 7, "ts": "2026-12-11T12:00:01Z", "request_id": "req-1", "kind": "first_token", "detail": "slot=0" }
                    ]
                }
            }
        }"#;
        let snap = super::parse_strata_telemetry_json(body).expect("parse schema v1");
        assert_eq!(snap.probe_status, super::StrataProbeStatus::Ok);
        assert_eq!(snap.instance_id, "inst-42");
        assert_eq!(snap.instance_state, "ready");
        assert_eq!(snap.model_id, "qwen3-32b");
        assert_eq!(snap.model_loaded, Some(true));
        assert_eq!(snap.context, Some(65536));
        assert_eq!(snap.active, Some(2));
        assert_eq!(snap.slots, Some(4));
        assert_eq!(snap.occupied_slots, Some(2));
        assert_eq!(snap.waiting, Some(1));
        assert_eq!(snap.queued, Some(1));
        assert_eq!(snap.oldest_queue_s, Some(0.42));
        assert_eq!(snap.admission_reserved, Some(3));
        assert_eq!(snap.admission_limit, Some(8));
        assert_eq!(snap.queue_timeouts, Some(1));
        assert_eq!(snap.client_disconnect_cancels, Some(2));
        assert_eq!(snap.held_tokens, Some(2000));
        assert_eq!(snap.max_slot_held_tokens, Some(1200));
        assert_eq!(snap.output_tokens_server_counter, Some(12345));
        assert_eq!(snap.totals_requests, Some(19));
        assert_eq!(snap.totals_prompt_tokens, Some(40000));
        assert_eq!(snap.totals_output_tokens, Some(12345));
        assert_eq!(snap.slot_rows.len(), 2);
        assert_eq!(snap.slot_rows[0].tok_s, Some(48.5));
        assert_eq!(snap.slot_rows[1].read_tokens, Some(800));
        assert_eq!(snap.active_requests.len(), 1);
        assert_eq!(snap.active_requests[0].first_engine_token_s, Some(0.18));
        assert_eq!(snap.recent_requests.len(), 1);
        assert_eq!(snap.recent_requests[0].outcome, "ok");
        assert_eq!(snap.activity_events.len(), 1);
        assert_eq!(snap.activity_events[0].seq, 7);
    }

    #[test]
    fn test_parse_strata_status_fallback_json() {
        let body = r#"{"status":"ready","model":"gemma3","loaded":true,"context":32768,"active":1,"slots":2}"#;
        let snap = super::parse_strata_status_fallback_json(body).expect("parse status fallback");
        assert_eq!(snap.probe_status, super::StrataProbeStatus::LegacyStatus);
        assert_eq!(snap.instance_state, "ready");
        assert_eq!(snap.model_id, "gemma3");
        assert_eq!(snap.model_loaded, Some(true));
        assert_eq!(snap.context, Some(32768));
        assert_eq!(snap.active, Some(1));
        assert_eq!(snap.slots, Some(2));
    }

    #[test]
    fn test_parse_strata_telemetry_sse_line() {
        assert!(super::parse_strata_telemetry_sse_line(": keepalive").is_none());
        assert!(super::parse_strata_telemetry_sse_line("event: snapshot").is_none());
        assert!(super::parse_strata_telemetry_sse_line("data: [DONE]").is_none());
        let line = r#"data: {"snapshot":{"instance":{"id":"sse-1","state":"ready"},"rates":{"prefill_tok_s":950.0,"answer_tok_s":62.5},"work":{"active":1,"slots_effective":4}}}"#;
        let snap = super::parse_strata_telemetry_sse_line(line).expect("parse sse snapshot");
        assert_eq!(snap.instance_id, "sse-1");
        assert_eq!(snap.prefill_tok_s, Some(950.0));
        assert_eq!(snap.answer_tok_s, Some(62.5));
        assert_eq!(snap.active, Some(1));
        assert_eq!(snap.slots, Some(4));
    }

    #[test]
    fn test_chunked_body_complete_variants() {
        assert!(super::chunked_body_complete(b"0\r\n\r\n"));
        assert!(super::chunked_body_complete(b"5\r\nhello\r\n0\r\n\r\n"));
        assert!(super::chunked_body_complete(b"5\r\nhello\r\n0;ext=1\r\n\r\n"));
        assert!(super::chunked_body_complete(b"5\r\nhello\r\n0\r\nX-Trail: ok\r\n\r\n"));
        assert!(!super::chunked_body_complete(b"5\r\nhello\r\n0\r\nX-Trail: ok\r\n"));
        assert!(!super::chunked_body_complete(b"5\r\nhel"));
    }

    #[test]
    fn test_strata_fast_api_key_preset_respects_no_api_key() {
        let port = "59876";
        let cache_id = "m:test_no_api_key_shortcircuit";
        let preset = "test-preset";
        super::set_port_api_key(port, "sk-port-secret");
        assert_eq!(
            super::strata_fast_api_key_preset(cache_id, preset, port, false),
            Some("sk-port-secret".to_string())
        );
        assert_eq!(
            super::strata_fast_api_key_preset(cache_id, preset, port, true),
            None
        );
        super::clear_port_api_key(port);
    }

    #[test]
    fn test_strata_preset_key_cache_is_keyed_by_preset() {
        let cache_id = "m:test_preset_cache_key_isolation";
        let port = "59877";
        super::clear_port_api_key(port);
        let map = super::strata_preset_key_cache();
        let now = std::time::Instant::now();
        {
            let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
            g.insert(
                (cache_id.to_string(), "preset-a".to_string()),
                (Some("sk-key-a".to_string()), now),
            );
            g.insert((cache_id.to_string(), "preset-b".to_string()), (None, now));
        }
        assert_eq!(
            super::strata_fast_api_key_preset(cache_id, "preset-a", port, false),
            Some("sk-key-a".to_string())
        );
        assert_eq!(
            super::strata_fast_api_key_preset(cache_id, "preset-b", port, false),
            None
        );
        {
            let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
            g.remove(&(cache_id.to_string(), "preset-a".to_string()));
            g.remove(&(cache_id.to_string(), "preset-b".to_string()));
        }
    }

    #[test]
    fn test_parse_llama_metrics_text_accumulates_and_skips_negative() {
        let body = "# TYPE llamacpp:prompt_tokens_total counter\n\
llamacpp:prompt_tokens_total{slot=\"0\"} 100\n\
llamacpp:prompt_tokens_total{slot=\"1\"} 250\n\
llamacpp:prompt_tokens_total{slot=\"bad\"} -50\n\
llamacpp:tokens_predicted_total 42.0\n\
llamacpp:tokens_predicted_total -5.0\n";
        let raw = super::parse_llama_metrics_text(body).expect("should parse valid lines");
        assert_eq!(raw.prompt_tokens, 350.0);
        assert_eq!(raw.predicted_tokens, 42.0);
    }

    #[test]
    fn test_decode_chunked_body_bytes_rejects_plus_sign() {
        let raw = b"+5\r\nhello\r\n0\r\n\r\n";
        assert_eq!(super::decode_chunked_body_bytes(raw), "+5\r\nhello\r\n0\r\n\r\n");
        assert_eq!(super::decode_chunked_body_bytes(b"5\r\nhello\r\n0\r\n\r\n"), "hello");
    }

    #[test]
    fn test_apply_usage_sample_restart_on_any_counter_drop() {
        let mut st = super::UsageState::default();
        assert!(super::apply_usage_sample(
            &mut st,
            "8092",
            super::TokenUsage {
                prompt: 100,
                cached: 50,
                output: 20,
                draft: 10,
                accepted: 8,
            },
        ));
        assert_eq!(st.totals.prompt, 100);
        assert_eq!(st.totals.cached, 50);

        // 重启后新实例迅速处理了更大 prompt/output，但 cached/draft 回落为 0：应识别为重启并全额累加新进程计数
        assert!(super::apply_usage_sample(
            &mut st,
            "8092",
            super::TokenUsage {
                prompt: 120,
                cached: 0,
                output: 25,
                draft: 0,
                accepted: 0,
            },
        ));
        assert_eq!(st.totals.prompt, 220);
        assert_eq!(st.totals.cached, 50);
        assert_eq!(st.totals.output, 45);
        assert_eq!(st.totals.draft, 10);
        assert_eq!(st.totals.accepted, 8);
    }

    #[test]
    fn test_extract_strata_preset_from_text_comments_and_quotes() {
        let script = concat!(
            "rem --save-preset old_commented\n",
            "# --preset also_commented\n",
            "\"strata.cmd\" launch \"--save-preset\" \"Qwen4-35B.v1\" --port 8090\n"
        );
        assert_eq!(
            super::extract_strata_preset_from_text(script),
            Some("Qwen4-35B.v1".to_string())
        );
        assert_eq!(
            super::extract_strata_preset_from_text("strata launch --preset=my-preset --port 8090\n"),
            Some("my-preset".to_string())
        );
    }

    #[test]
    fn test_runtime_stats_from_metrics_resets_when_seconds_drop() {
        let port = "59877";
        let first = super::LlamaMetricsRaw {
            prompt_tokens: 100.0,
            prompt_seconds: 10.0,
            predicted_tokens: 50.0,
            predicted_seconds: 5.0,
            ..Default::default()
        };
        let s1 = super::runtime_stats_from_metrics(port, &first);
        assert_eq!(s1.prompt_speed, "10.0 t/s");
        assert_eq!(s1.eval_speed, "10.0 t/s");

        let after_restart = super::LlamaMetricsRaw {
            prompt_tokens: 200.0,
            prompt_seconds: 2.0,
            predicted_tokens: 100.0,
            predicted_seconds: 1.0,
            ..Default::default()
        };
        let s2 = super::runtime_stats_from_metrics(port, &after_restart);
        assert_eq!(s2.prompt_speed, "100.0 t/s");
        assert_eq!(s2.eval_speed, "100.0 t/s");
    }

    #[test]
    fn test_script_has_no_api_key_comments_and_quotes() {
        assert!(!super::script_has_no_api_key(
            "rem strata launch --no-api-key\n# --no-api-key\nstrata launch --config cfg.json\n"
        ));
        assert!(super::script_has_no_api_key(
            "\"strata.cmd\" launch --config \"cfg.json\" \"--no-api-key\"\n"
        ));
        assert!(super::script_has_no_api_key(
            "strata launch --NO-API-KEY --port 8192\n"
        ));
    }

    #[test]
    fn test_per_model_usage_accumulation_and_roundtrip() {
        let mut st = super::parse_usage_state_json("{}");
        // 全 0 样本不应把空模型塞进 models 列表
        super::apply_usage_sample_for_model(
            &mut st,
            "8092",
            "IdleModel",
            "llama",
            super::TokenUsage::default(),
        );
        assert!(!st.models.contains_key("IdleModel"));

        // 有实际用量时自动记录到 models
        super::apply_usage_sample_for_model(
            &mut st,
            "8092",
            "Qwen4-35B",
            "strata",
            super::TokenUsage {
                prompt: 1200,
                cached: 400,
                output: 300,
                draft: 100,
                accepted: 80,
            },
        );
        super::apply_usage_sample_for_model(
            &mut st,
            "8093",
            "Translate-9B",
            "llama",
            super::TokenUsage {
                prompt: 500,
                cached: 0,
                output: 120,
                draft: 0,
                accepted: 0,
            },
        );
        assert_eq!(st.models.len(), 2);
        assert_eq!(st.totals.prompt, 1700);
        assert_eq!(st.totals.output, 420);

        let saved = super::serialize_usage_state(&st);
        let reloaded = super::parse_usage_state_json(&saved);
        assert_eq!(reloaded.models.len(), 2);
        let q = &reloaded.models["Qwen4-35B"];
        assert_eq!(q.engine, "strata");
        assert_eq!(q.port, "8092");
        assert_eq!(q.usage.prompt, 1200);
        assert_eq!(q.usage.accepted, 80);
    }

    #[test]
    fn test_find_final_http_header_block_skips_1xx_interim() {
        let raw = concat!(
            "HTTP/1.1 100 Continue\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n",
            "hello"
        )
        .as_bytes();
        let (hstart, hend, status, is_chunked, total) =
            super::find_final_http_header_block(raw).expect("final header");
        assert_eq!(status, 200);
        assert!(!is_chunked);
        assert_eq!(total, Some(hend + 5));
        assert!(std::str::from_utf8(&raw[hstart..hend - 4]).unwrap().starts_with("HTTP/1.1 200 OK"));
        assert_eq!(&raw[hend..], b"hello");

        let chunked = concat!(
            "HTTP/1.1 100 Continue\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
            "5\r\nhello\r\n0\r\n\r\n"
        )
        .as_bytes();
        let (_, hend2, status2, is_chunked2, total2) =
            super::find_final_http_header_block(chunked).expect("chunked final header");
        assert_eq!(status2, 200);
        assert!(is_chunked2);
        assert_eq!(total2, None);
        assert_eq!(super::decode_chunked_body_bytes(&chunked[hend2..]), "hello");
    }

    #[test]
    fn test_read_http_status_and_headers_capped_skips_1xx_and_rejects_oversize() {
        let raw = concat!(
            "HTTP/1.1 100 Continue\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
            "body"
        )
        .as_bytes();
        let mut r = std::io::BufReader::new(raw);
        let (status, status_line, hdrs) =
            super::read_http_status_and_headers_capped(&mut r, None).expect("read final headers");
        assert_eq!(status, 200);
        assert!(status_line.starts_with("HTTP/1.1 200 OK"));
        assert!(crate::router::headers_have_chunked(&hdrs));

        let mut overlong = vec![b'A'; 70 * 1024];
        overlong.push(b'\n');
        let mut r2 = std::io::BufReader::new(overlong.as_slice());
        assert_eq!(
            super::read_http_status_and_headers_capped(&mut r2, None),
            Err(super::HttpHeaderReadErr::TooLarge)
        );
    }

    #[test]
    fn test_extract_stats_ignores_nan_draft_acceptance_and_subnormal_tps() {
        let log = concat!(
            "draft acceptance = 0.75000 ( 30 accepted / 40 generated)\n",
            "draft acceptance = -nan ( 0 accepted / 0 generated)\n"
        );
        let st = super::extract_stats(log);
        assert_eq!(st.draft_accept, "75.0%");

        let st_nan_only = super::extract_stats("draft acceptance = -nan ( 0 accepted / 0 generated)\n");
        assert_eq!(st_nan_only.draft_accept, "");

        let subnormal = super::LlamaMetricsRaw {
            prompt_tokens: 1e308,
            prompt_seconds: f64::MIN_POSITIVE,
            predicted_tokens: 1e308,
            predicted_seconds: f64::MIN_POSITIVE,
            draft_tokens: f64::MIN_POSITIVE,
            accepted_tokens: 1e308,
            ..Default::default()
        };
        let rs = super::runtime_stats_from_metrics("59879", &subnormal);
        assert_eq!(rs.prompt_speed, "");
        assert_eq!(rs.eval_speed, "");
        assert_eq!(rs.draft_accept, "");
    }

    #[test]
    fn test_parse_sse_chat_chunk_null_reasoning_fallback_and_error() {
        let null_rc = r#"data: {"choices":[{"delta":{"reasoning_content":null,"reasoning":"step-1","content":""}}]}"#;
        let c1 = super::parse_sse_chat_chunk(null_rc);
        assert_eq!(c1.reasoning, "step-1");
        assert!(c1.error.is_none());

        let err_line = r#"data: {"error":{"message":"context window exceeded"}}"#;
        let c2 = super::parse_sse_chat_chunk(err_line);
        assert_eq!(c2.error.as_deref(), Some("context window exceeded"));
    }

    #[test]
    fn test_strata_telemetry_rate_fallbacks_and_tier_zero_overwrite() {
        let body = r#"{
            "rates": {"prefill_tok_s_mean": 820.5, "answer_tok_s": 0.0},
            "work": {"slots": [{"slot": 0, "tok_s": 42.5}]}
        }"#;
        let mut snap = super::parse_strata_telemetry_json(body).expect("telemetry snapshot");
        assert_eq!(snap.prefill_tok_s, Some(820.5));
        assert_eq!(snap.answer_tok_s, Some(42.5));

        snap.answer_tok_s = Some(0.0);
        let tier = super::StrataTierTelemetry {
            live_tok_s: Some(150.2),
            live_prefill_tok_s_mean: Some(900.0),
            last_hit_rate: Some(0.92),
            ..Default::default()
        };
        tier.apply_to(&mut snap);
        assert_eq!(snap.answer_tok_s, Some(150.2));
        assert_eq!(snap.prefill_tok_s, Some(820.5));
        assert_eq!(snap.last_hit_rate, Some(0.92));
    }

    #[test]
    fn test_parse_usage_prometheus_merges_vllm_tokens_with_strata_drafts() {
        let body = "\
vllm:prompt_tokens_total 1200\n\
vllm:prefix_cache_hits_total 300\n\
vllm:generation_tokens_total 450\n\
strata:drafts_offered_total 100\n\
strata:drafts_accepted_total 75\n";
        let u = super::parse_usage_prometheus(body).expect("usage snapshot");
        assert_eq!(u.prompt, 1200);
        assert_eq!(u.cached, 300);
        assert_eq!(u.output, 450);
        assert_eq!(u.draft, 100);
        assert_eq!(u.accepted, 75);
    }

    #[test]
    fn test_quick_chat_and_sse_ignore_null_error_and_unwrap_string_error() {
        let ok_json = r#"{"error":null,"choices":[{"message":{"content":"hello"}}]}"#;
        let rep = super::parse_quick_chat_json(ok_json, 50).expect("error:null 应正常解析");
        assert_eq!(rep.content, "hello");

        let str_err = r#"{"error":"model overloaded"}"#;
        let err = super::parse_quick_chat_json(str_err, 50).unwrap_err();
        assert_eq!(err, "model overloaded");

        let sse_ok = r#"data: {"error":null,"choices":[{"delta":{"content":"hi"}}]}"#;
        let chunk = super::parse_sse_chat_chunk(sse_ok);
        assert!(chunk.error.is_none(), "SSE error:null 不应报错: {:?}", chunk.error);
        assert_eq!(chunk.content, "hi");
    }

    #[test]
    fn test_prometheus_quoted_brace_chunked_fallback_and_utf8_tail() {
        let body = "llamacpp:prompt_tokens_total{model=\"qwen{v4}\",tag=\"a\\\"b\"} 321\n";
        let u = super::parse_usage_prometheus(body).expect("带花括号引号标签应正确解析");
        assert_eq!(u.prompt, 321);

        assert_eq!(super::decode_chunked_body_bytes(b"{\"ok\":true}"), "{\"ok\":true}");
        assert_eq!(
            super::decode_chunked_body_bytes(b"5\r\nhello\n0\r\n\r\n"),
            "hello"
        );
        assert_eq!(
            super::decode_chunked_body_bytes(b"5\r\nhello\r\nXYZ\r\n"),
            "hello"
        );
        assert_eq!(
            super::decode_chunked_body_bytes(b"5\r\nhel"),
            "hel"
        );

        let p = std::env::temp_dir().join(format!("ai-launcher-utf8-tail-{}.log", std::process::id()));
        let mut raw = vec![b'x'; 70 * 1024];
        raw.extend_from_slice("你好世界".repeat(2000).as_bytes());
        std::fs::write(&p, &raw).unwrap();
        let tail = super::read_tail_lines(&p, 5);
        assert!(!tail.starts_with('\u{FFFD}'));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn test_is_sse_done_line_and_log_tail_reason_osc_utf8() {
        assert!(super::is_sse_done_line("data: [DONE]\n"));
        assert!(super::is_sse_done_line("data:[DONE]\r\n"));
        assert!(super::is_sse_done_line("  data:   [DONE]  "));
        assert!(!super::is_sse_done_line("data: {\"done\":true}"));

        // 开头含半截 UTF-8 续字节 + OSC 标题转义 + CSI 颜色码
        let mut raw = vec![0x80u8, 0xBF];
        raw.extend_from_slice(b"\x1b]0;ComfyUI\x07\x1b[31mRuntimeError: CUDA out of memory\x1b[0m\n");
        let reason = super::extract_log_tail_reason(&raw, true).expect("should extract error");
        assert_eq!(reason, "RuntimeError: CUDA out of memory");
        assert!(!reason.contains('\u{FFFD}'));
    }
}

