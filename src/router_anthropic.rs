//! Anthropic `/v1/messages` ↔ OpenAI `/v1/chat/completions` 轻量协议转译器（支持流式 SSE、思考块、图片与工具调用）。
//! 让 Claude Code 等原生 Anthropic 协议客户端零代理直接接入本地 llama.cpp / Strata 模型。

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

static ANTH_MSG_SEQ: AtomicU64 = AtomicU64::new(1);
const MAX_ANTH_NON_STREAM_BYTES: usize = 32 * 1024 * 1024;
const MAX_ANTH_HEADER_LINE_BYTES: usize = 64 * 1024;
const MAX_ANTH_SSE_LINE_BYTES: usize = 4 * 1024 * 1024;
const ANTH_STREAM_READ_POLL: Duration = Duration::from_secs(2);
const ANTH_STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(600);

struct StoppableRead<'a, R> {
    inner: R,
    stop: &'a AtomicBool,
    idle_timeout: Duration,
    last_progress: Instant,
}

impl<'a, R> StoppableRead<'a, R> {
    fn new(inner: R, stop: &'a AtomicBool, idle_timeout: Duration) -> Self {
        Self {
            inner,
            stop,
            idle_timeout,
            last_progress: Instant::now(),
        }
    }
}

impl<R: Read> Read for StoppableRead<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionAborted,
                    "router stopped while reading upstream stream",
                ));
            }
            match self.inner.read(buf) {
                Ok(n) => {
                    self.last_progress = Instant::now();
                    return Ok(n);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    if self.last_progress.elapsed() >= self.idle_timeout {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "upstream stream idle timeout",
                        ));
                    }
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// 将 Anthropic `/v1/messages` 请求 JSON 转译为 OpenAI `/v1/chat/completions` 请求 JSON。
/// 返回 `(openai_json_bytes, is_stream, requested_model)`。
pub(crate) fn anthropic_to_openai_request(body: &[u8]) -> Result<(Vec<u8>, bool, String), String> {
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("Invalid JSON: {}", e))?;
    let model = v
        .get("model")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("auto")
        .to_string();
    let stream = v.get("stream").and_then(|x| x.as_bool()).unwrap_or(false);

    let mut messages: Vec<serde_json::Value> = Vec::new();

    // 1. 顶层 system -> OpenAI system message
    if let Some(sys) = v.get("system") {
        let sys_text = if let Some(s) = sys.as_str() {
            s.to_string()
        } else if let Some(arr) = sys.as_array() {
            arr.iter()
                .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            String::new()
        };
        if !sys_text.trim().is_empty() {
            messages.push(serde_json::json!({
                "role": "system",
                "content": sys_text,
            }));
        }
    }

    // 2. messages 转换（支持 text / image base64 / tool_use / tool_result）
    // 预收集显式 id，避免合成 call_N 与显式 id 冲突；
    // 省略 tool_use_id 的 tool_result 与未配对 tool_use 按 FIFO 配对，
    // 避免显式乱序 tool_result 推动游标导致后续省略 id 的结果错位。
    let mut next_synthetic_call: usize = 1;
    let mut used_call_ids: HashSet<String> = HashSet::new();
    if let Some(arr) = v.get("messages").and_then(|x| x.as_array()) {
        for msg in arr {
            if let Some(blocks) = msg.get("content").and_then(|x| x.as_array()) {
                for b in blocks {
                    let id_opt = match b.get("type").and_then(|x| x.as_str()) {
                        Some("tool_use") => b.get("id").and_then(|x| x.as_str()),
                        Some("tool_result") => b.get("tool_use_id").and_then(|x| x.as_str()),
                        _ => None,
                    };
                    if let Some(id) = id_opt.filter(|s| !s.is_empty()) {
                        used_call_ids.insert(id.to_string());
                    }
                }
            }
        }
    }
    let mut alloc_synthetic_id = |used: &mut HashSet<String>| -> String {
        loop {
            let id = format!("call_{}", next_synthetic_call);
            next_synthetic_call += 1;
            if used.insert(id.clone()) {
                return id;
            }
        }
    };
    let mut unpaired_tool_call_ids: VecDeque<String> = VecDeque::new();
    if let Some(arr) = v.get("messages").and_then(|x| x.as_array()) {
        for msg in arr {
            let role = msg.get("role").and_then(|x| x.as_str()).unwrap_or("user");
            let Some(content) = msg.get("content") else {
                continue;
            };
            if let Some(s) = content.as_str() {
                messages.push(serde_json::json!({"role": role, "content": s}));
                continue;
            }
            let Some(blocks) = content.as_array() else {
                continue;
            };

            let mut text_parts: Vec<serde_json::Value> = Vec::new();
            let mut has_image = false;
            let mut tool_calls: Vec<serde_json::Value> = Vec::new();
            let mut tool_results: Vec<serde_json::Value> = Vec::new();

            for b in blocks {
                let btype = b.get("type").and_then(|x| x.as_str()).unwrap_or("");
                match btype {
                    "text" => {
                        if let Some(t) = b.get("text").and_then(|x| x.as_str()) {
                            text_parts.push(serde_json::json!({"type": "text", "text": t}));
                        }
                    }
                    "image" => {
                        if let Some(src) = b.get("source") {
                            let src_type = src.get("type").and_then(|x| x.as_str()).unwrap_or("base64");
                            if src_type == "url" {
                                if let Some(url) = src.get("url").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                                    has_image = true;
                                    text_parts.push(serde_json::json!({
                                        "type": "image_url",
                                        "image_url": {"url": url}
                                    }));
                                }
                            } else if let Some(data) = src
                                .get("data")
                                .and_then(|x| x.as_str())
                                .filter(|s| !s.is_empty())
                            {
                                let media = src
                                    .get("media_type")
                                    .and_then(|x| x.as_str())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("image/png");
                                has_image = true;
                                text_parts.push(serde_json::json!({
                                    "type": "image_url",
                                    "image_url": {"url": format!("data:{};base64,{}", media, data)}
                                }));
                            }
                        }
                    }
                    "tool_use" => {
                        let name = b
                            .get("name")
                            .and_then(|x| x.as_str())
                            .map(str::trim)
                            .unwrap_or("");
                        if name.is_empty() {
                            continue;
                        }
                        let id = b
                            .get("id")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| alloc_synthetic_id(&mut used_call_ids));
                        unpaired_tool_call_ids.push_back(id.clone());
                        let args_str = match b.get("input") {
                            Some(v) if v.is_object() => v.to_string(),
                            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.clone(),
                            _ => "{}".to_string(),
                        };
                        tool_calls.push(serde_json::json!({
                            "id": id,
                            "type": "function",
                            "function": {"name": name, "arguments": args_str}
                        }));
                    }
                    "tool_result" => {
                        let call_id = match b
                            .get("tool_use_id")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            Some(s) => {
                                if let Some(pos) =
                                    unpaired_tool_call_ids.iter().position(|x| x == s)
                                {
                                    unpaired_tool_call_ids.remove(pos);
                                }
                                s.to_string()
                            }
                            None => unpaired_tool_call_ids
                                .pop_front()
                                .unwrap_or_else(|| alloc_synthetic_id(&mut used_call_ids)),
                        };
                        let mut res_text = match b.get("content") {
                            Some(serde_json::Value::String(s)) => s.clone(),
                            Some(serde_json::Value::Array(items)) => items
                                .iter()
                                .filter_map(|i| {
                                    if i.get("type").and_then(|t| t.as_str()) == Some("image") {
                                        let media = i
                                            .pointer("/source/media_type")
                                            .and_then(|m| m.as_str())
                                            .filter(|s| !s.is_empty());
                                        return Some(match media {
                                            Some(m) => format!("[image: {}]", m),
                                            None => "[image]".to_string(),
                                        });
                                    }
                                    i.get("text")
                                        .and_then(|t| t.as_str())
                                        .map(|s| s.to_string())
                                        .or_else(|| Some(i.to_string()))
                                })
                                .collect::<Vec<_>>()
                                .join("\n"),
                            Some(serde_json::Value::Null) | None => String::new(),
                            Some(other) => other.to_string(),
                        };
                        if b.get("is_error").and_then(|x| x.as_bool()) == Some(true) {
                            res_text = if res_text.is_empty() {
                                "[Error]".to_string()
                            } else {
                                format!("[Error] {}", res_text)
                            };
                        }
                        tool_results.push(serde_json::json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": res_text,
                        }));
                    }
                    _ => {}
                }
            }

            // OpenAI 要求：
            // - assistant(tool_calls) 先于对应 tool 结果消息出现（兼容混排的 Anthropic assistant 消息）；
            // - user 消息若混排 tool_result 与 text/image，则 tool 消息必须先于该 user 消息。
            let msg_obj = if !text_parts.is_empty() || !tool_calls.is_empty() {
                let mut m = serde_json::Map::new();
                m.insert("role".into(), serde_json::Value::String(role.to_string()));
                if has_image {
                    m.insert("content".into(), serde_json::Value::Array(text_parts));
                } else {
                    let joined = text_parts
                        .iter()
                        .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                        .collect::<Vec<_>>()
                        .join("\n");
                    m.insert("content".into(), serde_json::Value::String(joined));
                }
                if !tool_calls.is_empty() {
                    m.insert("tool_calls".into(), serde_json::Value::Array(tool_calls));
                }
                Some(serde_json::Value::Object(m))
            } else {
                None
            };
            if role == "assistant" {
                if let Some(m) = msg_obj {
                    messages.push(m);
                }
                if !tool_results.is_empty() {
                    messages.extend(tool_results);
                }
            } else {
                if !tool_results.is_empty() {
                    messages.extend(tool_results);
                }
                if let Some(m) = msg_obj {
                    messages.push(m);
                }
            }
        }
    }

    let mut out = serde_json::Map::new();
    out.insert("model".into(), serde_json::Value::String(model.clone()));
    out.insert("messages".into(), serde_json::Value::Array(messages));
    out.insert("stream".into(), serde_json::Value::Bool(stream));
    if stream {
        out.insert(
            "stream_options".into(),
            serde_json::json!({"include_usage": true}),
        );
    }
    if let Some(mt) = v.get("max_tokens").and_then(|x| x.as_u64()) {
        if mt > 0 {
            out.insert("max_tokens".into(), serde_json::json!(mt));
        }
    }
    if let Some(temp) = v.get("temperature").and_then(|x| x.as_f64()) {
        out.insert("temperature".into(), serde_json::json!(temp));
    }
    if let Some(tp) = v.get("top_p").and_then(|x| x.as_f64()) {
        out.insert("top_p".into(), serde_json::json!(tp));
    }
    if let Some(stops) = v.get("stop_sequences").and_then(|x| x.as_array()) {
        let valid_stops: Vec<serde_json::Value> = stops
            .iter()
            .filter_map(|x| {
                x.as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| serde_json::Value::String(s.to_string()))
            })
            .collect();
        if !valid_stops.is_empty() {
            out.insert("stop".into(), serde_json::Value::Array(valid_stops));
        }
    }
    if let Some(tools) = v.get("tools").and_then(|x| x.as_array()) {
        let oa_tools: Vec<serde_json::Value> = tools
            .iter()
            .filter_map(|t| {
                let name = t.get("name")?.as_str()?.trim();
                if name.is_empty() {
                    return None;
                }
                let desc = t.get("description").and_then(|x| x.as_str()).unwrap_or("");
                let params = t
                    .get("input_schema")
                    .filter(|x| x.is_object())
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({"type": "object", "properties": {}}));
                Some(serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": desc,
                        "parameters": params,
                    }
                }))
            })
            .collect();
        if !oa_tools.is_empty() {
            out.insert("tools".into(), serde_json::Value::Array(oa_tools));
        }
    }
    if let Some(tk) = v.get("top_k").and_then(|x| x.as_u64()) {
        if tk > 0 {
            out.insert("top_k".into(), serde_json::json!(tk));
        }
    }
    if let Some(tc) = v.get("tool_choice") {
        let mapped = match tc.get("type").and_then(|x| x.as_str()) {
            Some("auto") => Some(serde_json::json!("auto")),
            Some("none") => Some(serde_json::json!("none")),
            Some("any") => Some(serde_json::json!("required")),
            Some("tool") => tc
                .get("name")
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|name| {
                    serde_json::json!({
                        "type": "function",
                        "function": {"name": name}
                    })
                }),
            _ => match tc.as_str() {
                Some("auto") => Some(serde_json::json!("auto")),
                Some("none") => Some(serde_json::json!("none")),
                Some("required") => Some(serde_json::json!("required")),
                _ => None,
            },
        };
        if let Some(val) = mapped {
            out.insert("tool_choice".into(), val);
        }
        if tc
            .get("disable_parallel_tool_use")
            .and_then(|x| x.as_bool())
            == Some(true)
        {
            out.insert("parallel_tool_calls".into(), serde_json::json!(false));
        }
    }
    let mut thinking_disabled = false;
    if let Some(thinking) = v.get("thinking").and_then(|x| x.as_object()) {
        match thinking.get("type").and_then(|x| x.as_str()) {
            Some("disabled") => {
                thinking_disabled = true;
                out.insert("enable_thinking".into(), serde_json::json!(false));
                out.insert("reasoning_budget".into(), serde_json::json!(0));
                out.insert("reasoning_effort".into(), serde_json::json!("none"));
            }
            Some("enabled") | Some("adaptive") => {
                out.insert("enable_thinking".into(), serde_json::json!(true));
                if let Some(bt) = thinking.get("budget_tokens").and_then(|x| x.as_u64()) {
                    if bt > 0 {
                        out.insert("reasoning_budget".into(), serde_json::json!(bt));
                    }
                }
            }
            _ => {}
        }
    }
    if !thinking_disabled {
        if let Some(eff) = v
            .get("output_config")
            .and_then(|x| x.as_object())
            .and_then(|o| o.get("effort"))
            .and_then(|x| x.as_str())
        {
            let norm = eff.trim().to_ascii_lowercase();
            match norm.as_str() {
                "none" | "off" => {
                    out.insert("enable_thinking".into(), serde_json::json!(false));
                    out.insert("reasoning_budget".into(), serde_json::json!(0));
                    out.insert("reasoning_effort".into(), serde_json::json!("none"));
                }
                "minimal" | "low" | "medium" | "high" | "xhigh" | "max" => {
                    out.insert("reasoning_effort".into(), serde_json::json!(norm));
                }
                _ => {}
            }
        }
    }

    let bytes = serde_json::to_vec(&serde_json::Value::Object(out))
        .map_err(|e| format!("Serialize OpenAI request failed: {}", e))?;
    Ok((bytes, stream, model))
}

fn anthropic_error_type(status_code: u16) -> &'static str {
    match status_code {
        400 => "invalid_request_error",
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        503 | 529 => "overloaded_error",
        _ => "api_error",
    }
}

fn map_finish_reason(reason: Option<&str>) -> &'static str {
    match reason {
        Some("length") => "max_tokens",
        Some("tool_calls") | Some("function_call") => "tool_use",
        Some("stop_sequence") => "stop_sequence",
        _ => "end_turn",
    }
}

fn extract_non_empty_reasoning(obj: &serde_json::Value) -> Option<&str> {
    obj.get("reasoning_content")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("reasoning")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
        })
}

/// 将非流式 OpenAI 响应 JSON 转译为 Anthropic `/v1/messages` 响应 JSON。
pub(crate) fn openai_to_anthropic_response(
    openai_json: &[u8],
    req_model: &str,
) -> Result<Vec<u8>, String> {
    let v: serde_json::Value =
        serde_json::from_slice(openai_json).map_err(|e| format!("Invalid backend JSON: {}", e))?;
    if let Some(err_val) = v.get("error").filter(|e| !e.is_null()) {
        let msg = err_val
            .get("message")
            .and_then(|x| x.as_str())
            .or_else(|| err_val.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| err_val.to_string());
        let err_type = err_val
            .get("type")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        return match err_type {
            Some(t) => Err(format!("Upstream error ({}): {}", t, msg)),
            None => Err(format!("Upstream error: {}", msg)),
        };
    }
    let id = v
        .get("id")
        .and_then(|x| x.as_str())
        .map(|s| {
            let t = s.trim();
            t.strip_prefix("chatcmpl-").unwrap_or(t)
        })
        .filter(|s| !s.is_empty())
        .map(|s| format!("msg_{}", s))
        .unwrap_or_else(|| "msg_local".to_string());
    let choice = v.pointer("/choices/0");
    let msg = choice.and_then(|c| c.get("message"));
    let finish = choice
        .and_then(|c| c.get("finish_reason"))
        .and_then(|x| x.as_str());

    let mut content: Vec<serde_json::Value> = Vec::new();
    let mut has_tool_use = false;
    if let Some(reason) = msg.and_then(extract_non_empty_reasoning) {
        content.push(serde_json::json!({"type": "thinking", "thinking": reason}));
    }
    if let Some(cval) = msg.and_then(|m| m.get("content")) {
        if let Some(txt) = cval.as_str().filter(|s| !s.is_empty()) {
            content.push(serde_json::json!({"type": "text", "text": txt}));
        } else if let Some(parts) = cval.as_array() {
            let joined = parts
                .iter()
                .filter_map(|p| {
                    p.as_str()
                        .or_else(|| p.get("text").and_then(|t| t.as_str()))
                })
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if !joined.is_empty() {
                content.push(serde_json::json!({"type": "text", "text": joined}));
            }
        }
    }
    if let Some(tcs) = msg
        .and_then(|m| m.get("tool_calls"))
        .and_then(|x| x.as_array())
    {
        for (i, tc) in tcs.iter().enumerate() {
            let name = tc
                .pointer("/function/name")
                .and_then(|x| x.as_str())
                .map(str::trim)
                .unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let cid = tc
                .get("id")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("toolu_{}", i));
            let input: serde_json::Value = match tc.pointer("/function/arguments") {
                Some(serde_json::Value::Object(obj)) => serde_json::Value::Object(obj.clone()),
                Some(serde_json::Value::String(s)) => {
                    match serde_json::from_str::<serde_json::Value>(s) {
                        Ok(v) if v.is_object() => v,
                        _ => serde_json::json!({}),
                    }
                }
                _ => serde_json::json!({}),
            };
            has_tool_use = true;
            content.push(serde_json::json!({
                "type": "tool_use",
                "id": cid,
                "name": name,
                "input": input,
            }));
        }
    }
    if content.is_empty() {
        content.push(serde_json::json!({"type": "text", "text": ""}));
    }

    let in_toks = v
        .pointer("/usage/prompt_tokens")
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    let out_toks = v
        .pointer("/usage/completion_tokens")
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    let cache_read = v
        .pointer("/usage/prompt_tokens_details/cached_tokens")
        .or_else(|| v.pointer("/usage/cache_read_input_tokens"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    let mut usage_obj = serde_json::Map::new();
    usage_obj.insert("input_tokens".into(), serde_json::json!(in_toks));
    usage_obj.insert("output_tokens".into(), serde_json::json!(out_toks));
    if cache_read > 0 {
        usage_obj.insert("cache_read_input_tokens".into(), serde_json::json!(cache_read));
    }
    let mut stop_reason = map_finish_reason(finish);
    if has_tool_use && stop_reason == "end_turn" {
        stop_reason = "tool_use";
    }

    let resp = serde_json::json!({
        "id": id,
        "type": "message",
        "role": "assistant",
        "model": req_model,
        "content": content,
        "stop_reason": stop_reason,
        "stop_sequence": null,
        "usage": serde_json::Value::Object(usage_obj)
    });
    serde_json::to_vec(&resp).map_err(|e| format!("Serialize Anthropic response failed: {}", e))
}

fn connect_and_post_openai(
    backend_port: &str,
    openai_body: &[u8],
    bearer: Option<&str>,
) -> Result<TcpStream, String> {
    let addr = format!("127.0.0.1:{}", backend_port.trim());
    let sock_addr: std::net::SocketAddr = addr
        .parse()
        .map_err(|e| format!("invalid backend addr {}: {}", addr, e))?;
    let mut upstream = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(5))
        .map_err(|e| format!("connect {} failed: {}", addr, e))?;
    let _ = upstream.set_nodelay(true);
    let _ = upstream.set_read_timeout(Some(Duration::from_secs(600)));
    let _ = upstream.set_write_timeout(Some(Duration::from_secs(30)));

    let mut req = String::with_capacity(256);
    req.push_str("POST /v1/chat/completions HTTP/1.1\r\n");
    req.push_str(&format!("Host: 127.0.0.1:{}\r\n", backend_port.trim()));
    req.push_str("Content-Type: application/json\r\n");
    req.push_str("Connection: close\r\n");
    if let Some(tok) = bearer
        .map(|t| t.trim().replace(['\r', '\n'], ""))
        .filter(|t| !t.is_empty())
    {
        req.push_str(&format!("Authorization: Bearer {}\r\n", tok));
    }
    req.push_str(&format!("Content-Length: {}\r\n\r\n", openai_body.len()));

    const COMBINED_WRITE_THRESHOLD: usize = 64 * 1024;
    if openai_body.is_empty() {
        upstream.write_all(req.as_bytes())
    } else if req.len() + openai_body.len() <= COMBINED_WRITE_THRESHOLD {
        let mut full = Vec::with_capacity(req.len() + openai_body.len());
        full.extend_from_slice(req.as_bytes());
        full.extend_from_slice(openai_body);
        upstream.write_all(&full)
    } else {
        upstream
            .write_all(req.as_bytes())
            .and_then(|_| upstream.write_all(openai_body))
    }
    .and_then(|_| upstream.flush())
    .map_err(|e| format!("write upstream failed: {}", e))?;
    Ok(upstream)
}

/// 按 HTTP/1.1 `Transfer-Encoding: chunked` / `Content-Length` 精确读取响应体（Keep-Alive 友好，避免读到 EOF 挂死 600s）。
/// 兼容调用方传入「含状态行」或「仅响应头」两种格式：仅当首行以 HTTP/ 开头时跳过。
fn parse_content_length(hdr_str: &str) -> Option<usize> {
    hdr_str
        .lines()
        .skip_while(|line| line.starts_with("HTTP/"))
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
}

fn read_http_body_framed<R: Read>(
    mut reader: R,
    mut left_over: Vec<u8>,
    hdr_str: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let is_chunked = crate::router::headers_have_chunked(hdr_str);
    let content_length = parse_content_length(hdr_str);
    let mut body_buf: Vec<u8> = Vec::new();
    if is_chunked {
        let chained = std::io::Cursor::new(left_over).chain(&mut reader);
        let mut chunk_reader = crate::router::ChunkedReader::new(chained);
        let mut chunk = [0u8; 4096];
        loop {
            let n = chunk_reader
                .read(&mut chunk)
                .map_err(|e| format!("read upstream chunked failed: {}", e))?;
            if n == 0 {
                break;
            }
            if body_buf.len() + n > max_bytes {
                return Err("Upstream response too large".into());
            }
            body_buf.extend_from_slice(&chunk[..n]);
            if chunk_reader.is_complete() {
                break;
            }
        }
        if !chunk_reader.is_complete() {
            return Err("Upstream returned invalid chunked HTTP body".into());
        }
        Ok(body_buf)
    } else if let Some(cl) = content_length {
        if cl > max_bytes {
            return Err("Upstream response too large".into());
        }
        if left_over.len() >= cl {
            left_over.truncate(cl);
            Ok(left_over)
        } else {
            let need = cl - left_over.len();
            body_buf = left_over;
            body_buf.reserve(need);
            let got = reader
                .take(need as u64)
                .read_to_end(&mut body_buf)
                .map_err(|e| format!("read upstream failed: {}", e))?;
            if got < need {
                return Err("Upstream closed connection before Content-Length completed".into());
            }
            Ok(body_buf)
        }
    } else {
        if left_over.len() > max_bytes {
            return Err("Upstream response too large".into());
        }
        body_buf = left_over;
        let remain = (max_bytes - body_buf.len()) as u64 + 1;
        reader
            .take(remain)
            .read_to_end(&mut body_buf)
            .map_err(|e| format!("read upstream failed: {}", e))?;
        if body_buf.len() > max_bytes {
            return Err("Upstream response too large".into());
        }
        Ok(body_buf)
    }
}

/// 非流式 Anthropic `/v1/messages` 代理转发。
pub(crate) fn proxy_anthropic_non_stream(
    client: &mut TcpStream,
    openai_body: &[u8],
    backend_port: &str,
    bearer: Option<&str>,
    req_model: &str,
    allow_origin: Option<&str>,
) -> Result<u16, String> {
    let mut upstream = connect_and_post_openai(backend_port, openai_body, bearer)?;
    let mut raw_hdr = Vec::with_capacity(512);
    let mut left_over: Vec<u8> = Vec::new();
    let (hdr_str, status_code) = {
        let mut tmp = [0u8; 4096];
        let mut off = 0usize;
        loop {
            if let Some(pos) = raw_hdr[off..].windows(4).position(|w| w == b"\r\n\r\n") {
                let hdr_end = off + pos;
                let hdr_cow = String::from_utf8_lossy(&raw_hdr[..hdr_end]);
                let code = hdr_cow
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(502);
                let after_start = hdr_end + 4;
                if (100..200).contains(&code) {
                    let rem = raw_hdr.split_off(after_start);
                    raw_hdr = rem;
                    off = 0;
                    continue;
                }
                left_over.extend_from_slice(&raw_hdr[after_start..]);
                break (hdr_cow.into_owned(), code);
            }
            if raw_hdr.len() >= MAX_ANTH_HEADER_LINE_BYTES {
                return Err("Upstream response headers too large".into());
            }
            let n = upstream
                .read(&mut tmp)
                .map_err(|e| format!("read upstream failed: {}", e))?;
            if n == 0 {
                return Err("Upstream returned invalid HTTP response".into());
            }
            off = raw_hdr.len().saturating_sub(3);
            raw_hdr.extend_from_slice(&tmp[..n]);
        }
    };
    let body_buf = read_http_body_framed(
        &mut upstream,
        left_over,
        &hdr_str,
        MAX_ANTH_NON_STREAM_BYTES,
    )?;
    let body_bytes = body_buf.as_slice();

    if !(200..300).contains(&status_code) {
        let err_json = serde_json::json!({
            "type": "error",
            "error": {
                "type": anthropic_error_type(status_code),
                "message": String::from_utf8_lossy(body_bytes).trim()
            }
        })
        .to_string();
        let resp = format!(
            "HTTP/1.1 {} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
            status_code,
            err_json.len(),
            crate::router::cors_headers(allow_origin),
            err_json
        );
        let _ = client.write_all(resp.as_bytes());
        let _ = client.flush();
        return Ok(status_code);
    }

    let anth_bytes = match openai_to_anthropic_response(body_bytes, req_model) {
        Ok(b) => b,
        Err(msg) => {
            let err_json = serde_json::json!({
                "type": "error",
                "error": {
                    "type": "api_error",
                    "message": msg
                }
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 502 Bad Gateway\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
                err_json.len(),
                crate::router::cors_headers(allow_origin),
                err_json
            );
            let _ = client.write_all(resp.as_bytes());
            let _ = client.flush();
            return Ok(502);
        }
    };
    let hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
        anth_bytes.len(),
        crate::router::cors_headers(allow_origin)
    );
    let _ = client.write_all(hdr.as_bytes());
    let _ = client.write_all(&anth_bytes);
    let _ = client.flush();
    Ok(200)
}

fn read_line_capped<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<usize> {
    buf.clear();
    let mut total = 0usize;
    loop {
        let avail = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if avail.is_empty() {
            return Ok(total);
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if total.saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "upstream line exceeds maximum allowed length",
                ));
            }
            buf.extend_from_slice(&avail[..take]);
            reader.consume(take);
            return Ok(total + take);
        }
        let len = avail.len();
        if total.saturating_add(len) > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "upstream line exceeds maximum allowed length",
            ));
        }
        buf.extend_from_slice(avail);
        reader.consume(len);
        total += len;
    }
}

fn write_sse_event<W: Write>(client: &mut W, event: &str, data: &serde_json::Value) -> bool {
    let payload = format!("event: {}\ndata: {}\n\n", event, data);
    client.write_all(payload.as_bytes()).is_ok() && client.flush().is_ok()
}

/// 将已解包 HTTP 响应体（OpenAI SSE 字节流）实时翻译为 Anthropic SSE 事件流并写入 `client`。
fn translate_openai_sse_stream<R: BufRead, W: Write>(
    body_reader: &mut R,
    client: &mut W,
    req_model: &str,
) {
    let msg_id = format!(
        "msg_{}_{}",
        std::process::id(),
        ANTH_MSG_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    if !write_sse_event(
        client,
        "message_start",
        &serde_json::json!({
            "type": "message_start",
            "message": {
                "id": msg_id,
                "type": "message",
                "role": "assistant",
                "model": req_model,
                "content": [],
                "stop_reason": null,
                "stop_sequence": null,
                "usage": {"input_tokens": 0, "output_tokens": 0}
            }
        }),
    ) {
        return;
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ActiveBlock {
        None,
        Thinking(usize),
        Text(usize),
    }

    const MAX_PENDING_TOOL_ARG_BYTES: usize = 1024 * 1024;
    let mut next_idx: usize = 0;
    let mut active = ActiveBlock::None;
    // OpenAI tool_calls[].index -> Anthropic content block index（支持并发多工具与交错分片）
    let mut tool_blocks: BTreeMap<usize, usize> = BTreeMap::new();
    // 无 index 后端在同一工具调用的后续分片重复携带相同 id 时，通过 id 映射复用同一 oa_idx
    let mut tool_id_to_oa_idx: BTreeMap<String, usize> = BTreeMap::new();
    // 兼容先下发 id / arguments、后续 chunk 才补 function.name 的流式后端，避免丢失上游 call_id 或参数分片
    let mut pending_tool_ids: BTreeMap<usize, String> = BTreeMap::new();
    let mut pending_tool_args: BTreeMap<usize, (Vec<String>, usize)> = BTreeMap::new();
    let mut emitted_tool_use = false;
    let mut stop_reason: &'static str = "end_turn";
    let mut in_tokens: Option<u64> = None;
    let mut out_tokens: u64 = 0;
    let mut cache_read_tokens: u64 = 0;

    let close_tool_blocks = |client: &mut W,
                             tool_blocks: &mut BTreeMap<usize, usize>,
                             tool_id_to_oa_idx: &mut BTreeMap<String, usize>|
     -> bool {
        let mut idxs: Vec<usize> = tool_blocks.values().copied().collect();
        idxs.sort_unstable();
        let mut ok = true;
        for i in idxs {
            if !write_sse_event(
                client,
                "content_block_stop",
                &serde_json::json!({"type":"content_block_stop","index":i}),
            ) {
                ok = false;
                break;
            }
        }
        tool_id_to_oa_idx.retain(|_, oa_idx| !tool_blocks.contains_key(oa_idx));
        tool_blocks.clear();
        ok
    };

    let mut client_alive = true;
    let mut upstream_err: Option<String> = None;
    let mut raw_line: Vec<u8> = Vec::new();
    'stream: loop {
        match read_line_capped(body_reader, &mut raw_line, MAX_ANTH_SSE_LINE_BYTES) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                upstream_err = Some(e.to_string());
                break;
            }
        }
        let line = String::from_utf8_lossy(&raw_line).into_owned();
        let trimmed = line.trim();
        if let Some(data_str) = trimmed.strip_prefix("data:").map(str::trim) {
            if data_str == "[DONE]" {
                break;
            }
            if let Ok(chunk) = serde_json::from_str::<serde_json::Value>(data_str) {
                if let Some(err_val) = chunk.get("error").filter(|v| !v.is_null()) {
                    let msg = err_val
                        .get("message")
                        .and_then(|x| x.as_str())
                        .or_else(|| err_val.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .unwrap_or_else(|| err_val.to_string());
                    upstream_err = Some(msg);
                    break 'stream;
                }
                if let Some(u) = chunk.pointer("/usage/prompt_tokens").and_then(|x| x.as_u64()) {
                    in_tokens = Some(u);
                }
                if let Some(u) = chunk.pointer("/usage/completion_tokens").and_then(|x| x.as_u64()) {
                    out_tokens = u;
                }
                if let Some(u) = chunk
                    .pointer("/usage/prompt_tokens_details/cached_tokens")
                    .or_else(|| chunk.pointer("/usage/cache_read_input_tokens"))
                    .and_then(|x| x.as_u64())
                {
                    cache_read_tokens = u;
                }
                if let Some(fr) = chunk
                    .pointer("/choices/0/finish_reason")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                {
                    stop_reason = map_finish_reason(Some(fr));
                }
                if let Some(delta) = chunk.pointer("/choices/0/delta") {
                    if let Some(rc) = extract_non_empty_reasoning(delta) {
                        if !tool_blocks.is_empty()
                            && !close_tool_blocks(client, &mut tool_blocks, &mut tool_id_to_oa_idx)
                        {
                            client_alive = false;
                            break 'stream;
                        }
                        let idx = match active {
                            ActiveBlock::Thinking(i) => i,
                            other => {
                                if let ActiveBlock::Text(i) = other {
                                    if !write_sse_event(
                                        client,
                                        "content_block_stop",
                                        &serde_json::json!({"type":"content_block_stop","index":i}),
                                    ) {
                                        client_alive = false;
                                        break 'stream;
                                    }
                                }
                                let i = next_idx;
                                next_idx += 1;
                                active = ActiveBlock::Thinking(i);
                                if !write_sse_event(
                                    client,
                                    "content_block_start",
                                    &serde_json::json!({
                                        "type": "content_block_start",
                                        "index": i,
                                        "content_block": {"type": "thinking", "thinking": ""}
                                    }),
                                ) {
                                    client_alive = false;
                                    break 'stream;
                                }
                                i
                            }
                        };
                        if !write_sse_event(
                            client,
                            "content_block_delta",
                            &serde_json::json!({
                                "type": "content_block_delta",
                                "index": idx,
                                "delta": {"type": "thinking_delta", "thinking": rc}
                            }),
                        ) {
                            client_alive = false;
                            break 'stream;
                        }
                    }
                    if let Some(txt) = delta
                        .get("content")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        if !tool_blocks.is_empty()
                            && !close_tool_blocks(client, &mut tool_blocks, &mut tool_id_to_oa_idx)
                        {
                            client_alive = false;
                            break 'stream;
                        }
                        let idx = match active {
                            ActiveBlock::Text(i) => i,
                            other => {
                                if let ActiveBlock::Thinking(i) = other {
                                    if !write_sse_event(
                                        client,
                                        "content_block_stop",
                                        &serde_json::json!({"type":"content_block_stop","index":i}),
                                    ) {
                                        client_alive = false;
                                        break 'stream;
                                    }
                                }
                                let i = next_idx;
                                next_idx += 1;
                                active = ActiveBlock::Text(i);
                                if !write_sse_event(
                                    client,
                                    "content_block_start",
                                    &serde_json::json!({
                                        "type": "content_block_start",
                                        "index": i,
                                        "content_block": {"type": "text", "text": ""}
                                    }),
                                ) {
                                    client_alive = false;
                                    break 'stream;
                                }
                                i
                            }
                        };
                        if !write_sse_event(
                            client,
                            "content_block_delta",
                            &serde_json::json!({
                                "type": "content_block_delta",
                                "index": idx,
                                "delta": {"type": "text_delta", "text": txt}
                            }),
                        ) {
                            client_alive = false;
                            break 'stream;
                        }
                    }
                    if let Some(tcs) = delta
                        .get("tool_calls")
                        .and_then(|x| x.as_array())
                        .filter(|a| !a.is_empty())
                    {
                        if let ActiveBlock::Thinking(i) | ActiveBlock::Text(i) = active {
                            if !write_sse_event(
                                client,
                                "content_block_stop",
                                &serde_json::json!({"type":"content_block_stop","index":i}),
                            ) {
                                client_alive = false;
                                break 'stream;
                            }
                            active = ActiveBlock::None;
                        }
                        for tc in tcs {
                            let has_name = tc
                                .pointer("/function/name")
                                .and_then(|x| x.as_str())
                                .map(str::trim)
                                .is_some_and(|s| !s.is_empty());
                            let id_opt = tc
                                .get("id")
                                .and_then(|x| x.as_str())
                                .filter(|s| !s.is_empty());
                            let oa_idx = match tc.get("index").and_then(|x| x.as_u64()) {
                                Some(idx) => idx as usize,
                                None => {
                                    if let Some(existing) =
                                        id_opt.and_then(|id| tool_id_to_oa_idx.get(id).copied())
                                    {
                                        existing
                                    } else {
                                        let last_any = [
                                            tool_blocks.keys().next_back().copied(),
                                            pending_tool_ids.keys().next_back().copied(),
                                            pending_tool_args.keys().next_back().copied(),
                                        ]
                                        .into_iter()
                                        .flatten()
                                        .max();
                                        let starts_new = id_opt.is_some()
                                            || (has_name
                                                && pending_tool_ids.is_empty()
                                                && pending_tool_args.is_empty());
                                        if starts_new {
                                            last_any.map(|k| k.saturating_add(1)).unwrap_or(0)
                                        } else {
                                            last_any.unwrap_or(0)
                                        }
                                    }
                                }
                            };
                            const MAX_SSE_TOOL_CALLS: usize = 128;
                            let is_known_idx = tool_blocks.contains_key(&oa_idx)
                                || pending_tool_ids.contains_key(&oa_idx)
                                || pending_tool_args.contains_key(&oa_idx);
                            let distinct_tool_count = tool_blocks
                                .keys()
                                .chain(pending_tool_ids.keys())
                                .chain(pending_tool_args.keys())
                                .collect::<std::collections::BTreeSet<_>>()
                                .len();
                            if !is_known_idx && distinct_tool_count >= MAX_SSE_TOOL_CALLS {
                                continue;
                            }
                            if let Some(id_str) = id_opt {
                                if !tool_blocks.contains_key(&oa_idx)
                                    && tool_id_to_oa_idx.len() < MAX_SSE_TOOL_CALLS
                                {
                                    tool_id_to_oa_idx.insert(id_str.to_string(), oa_idx);
                                    pending_tool_ids.insert(oa_idx, id_str.to_string());
                                }
                            }
                            if let std::collections::btree_map::Entry::Vacant(e) =
                                tool_blocks.entry(oa_idx)
                            {
                                if let Some(name) = tc
                                    .pointer("/function/name")
                                    .and_then(|x| x.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                {
                                    let i = next_idx;
                                    next_idx += 1;
                                    e.insert(i);
                                    emitted_tool_use = true;
                                    let cid = pending_tool_ids
                                        .remove(&oa_idx)
                                        .unwrap_or_else(|| format!("toolu_{}", i));
                                    if !write_sse_event(
                                        client,
                                        "content_block_start",
                                        &serde_json::json!({
                                            "type": "content_block_start",
                                            "index": i,
                                            "content_block": {
                                                "type": "tool_use",
                                                "id": cid,
                                                "name": name,
                                                "input": {}
                                            }
                                        }),
                                    ) {
                                        client_alive = false;
                                        break 'stream;
                                    }
                                    if let Some((buffered, _)) = pending_tool_args.remove(&oa_idx) {
                                        for prev_args in buffered {
                                            if !write_sse_event(
                                                client,
                                                "content_block_delta",
                                                &serde_json::json!({
                                                    "type": "content_block_delta",
                                                    "index": i,
                                                    "delta": {"type": "input_json_delta", "partial_json": prev_args}
                                                }),
                                            ) {
                                                client_alive = false;
                                                break 'stream;
                                            }
                                        }
                                    }
                                }
                            }
                            let args_owned: Option<String> = match tc.pointer("/function/arguments") {
                                Some(serde_json::Value::String(s)) if !s.is_empty() => {
                                    Some(s.clone())
                                }
                                Some(v @ serde_json::Value::Object(_)) => Some(v.to_string()),
                                _ => None,
                            };
                            if let Some(args) = args_owned {
                                if let Some(&idx) = tool_blocks.get(&oa_idx) {
                                    if !write_sse_event(
                                        client,
                                        "content_block_delta",
                                        &serde_json::json!({
                                            "type": "content_block_delta",
                                            "index": idx,
                                            "delta": {"type": "input_json_delta", "partial_json": args}
                                        }),
                                    ) {
                                        client_alive = false;
                                        break 'stream;
                                    }
                                } else {
                                    let entry = pending_tool_args.entry(oa_idx).or_default();
                                    if entry.1.saturating_add(args.len()) <= MAX_PENDING_TOOL_ARG_BYTES {
                                        entry.1 += args.len();
                                        entry.0.push(args);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(err_msg) = upstream_err {
        if client_alive {
            let _ = write_sse_event(
                client,
                "error",
                &serde_json::json!({
                    "type": "error",
                    "error": {
                        "type": "api_error",
                        "message": format!("Upstream stream read error: {}", err_msg)
                    }
                }),
            );
        }
        return;
    }

    if client_alive {
        if let ActiveBlock::Thinking(i) | ActiveBlock::Text(i) = active {
            client_alive = write_sse_event(
                client,
                "content_block_stop",
                &serde_json::json!({"type":"content_block_stop","index":i}),
            );
        }
    }
    if client_alive && !tool_blocks.is_empty() {
        client_alive = close_tool_blocks(client, &mut tool_blocks, &mut tool_id_to_oa_idx);
    }
    if emitted_tool_use && stop_reason == "end_turn" {
        stop_reason = "tool_use";
    }
    let mut usage_map = serde_json::Map::new();
    if let Some(it) = in_tokens {
        usage_map.insert("input_tokens".into(), serde_json::json!(it));
    }
    usage_map.insert("output_tokens".into(), serde_json::json!(out_tokens));
    if cache_read_tokens > 0 {
        usage_map.insert("cache_read_input_tokens".into(), serde_json::json!(cache_read_tokens));
    }
    let usage_json = serde_json::Value::Object(usage_map);
    if client_alive
        && write_sse_event(
            client,
            "message_delta",
            &serde_json::json!({
                "type": "message_delta",
                "delta": {"stop_reason": stop_reason, "stop_sequence": null},
                "usage": usage_json
            }),
        )
    {
        let _ = write_sse_event(
            client,
            "message_stop",
            &serde_json::json!({"type": "message_stop"}),
        );
    }
}

/// 流式 Anthropic `/v1/messages` SSE 代理转发：将后端 OpenAI SSE 实时翻译为 Anthropic SSE 事件流。
/// 采用短读超时轮询 `stop` 标志，并追踪总空闲超时。
pub(crate) fn proxy_anthropic_stream(
    client: &mut TcpStream,
    openai_body: &[u8],
    backend_port: &str,
    bearer: Option<&str>,
    req_model: &str,
    allow_origin: Option<&str>,
    stop: &AtomicBool,
) -> Result<u16, String> {
    let upstream = connect_and_post_openai(backend_port, openai_body, bearer)?;
    let _ = upstream.set_read_timeout(Some(ANTH_STREAM_READ_POLL));
    let mut reader = BufReader::new(StoppableRead::new(upstream, stop, ANTH_STREAM_IDLE_TIMEOUT));
    let mut line_bytes = Vec::with_capacity(256);
    let (status_code, resp_headers) = loop {
        let n_status = read_line_capped(&mut reader, &mut line_bytes, MAX_ANTH_HEADER_LINE_BYTES)
            .map_err(|e| format!("read upstream status failed: {}", e))?;
        let status_line = String::from_utf8_lossy(&line_bytes).into_owned();
        if n_status == 0 || status_line.trim().is_empty() {
            return Err("Upstream closed connection without sending HTTP response".into());
        }
        let code = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(502);
        // 读取响应头并检测 Transfer-Encoding: chunked
        let mut hdrs = String::new();
        loop {
            match read_line_capped(&mut reader, &mut line_bytes, MAX_ANTH_HEADER_LINE_BYTES) {
                Ok(0) => break,
                Ok(_) => {
                    let h = String::from_utf8_lossy(&line_bytes);
                    if h.trim().is_empty() {
                        break;
                    }
                    hdrs.push_str(&h);
                    if hdrs.len() > MAX_ANTH_HEADER_LINE_BYTES {
                        return Err("Upstream response headers too large".into());
                    }
                }
                Err(e) => return Err(format!("read upstream headers failed: {}", e)),
            }
        }
        if (100..200).contains(&code) {
            continue;
        }
        break (code, hdrs);
    };
    if !(200..300).contains(&status_code) {
        // 尽量精确读取错误体；若超过 64 KiB 上限，仅保留提示而不静默吞成空消息
        let err_bytes = match read_http_body_framed(reader, Vec::new(), &resp_headers, 64 * 1024) {
            Ok(b) => b,
            Err(e) => format!("HTTP {} ({})", status_code, e).into_bytes(),
        };
        let err_body = String::from_utf8_lossy(&err_bytes);
        let err_json = serde_json::json!({
            "type": "error",
            "error": {"type": anthropic_error_type(status_code), "message": err_body.trim()}
        })
        .to_string();
        let resp = format!(
            "HTTP/1.1 {} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
            status_code,
            err_json.len(),
            crate::router::cors_headers(allow_origin),
            err_json
        );
        let _ = client.write_all(resp.as_bytes());
        let _ = client.flush();
        return Ok(status_code);
    }
    let is_chunked = crate::router::headers_have_chunked(&resp_headers);
    let mut body_reader: Box<dyn BufRead> = if is_chunked {
        Box::new(BufReader::new(crate::router::ChunkedReader::new(reader)))
    } else if let Some(cl) = parse_content_length(&resp_headers) {
        Box::new(BufReader::new(reader.take(cl as u64)))
    } else {
        Box::new(reader)
    };

    let sse_hdr = format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: text/event-stream; charset=utf-8\r\n\
         Cache-Control: no-cache\r\n\
         {}\
         Connection: close\r\n\r\n",
        crate::router::cors_headers(allow_origin)
    );
    if client.write_all(sse_hdr.as_bytes()).is_err() || client.flush().is_err() {
        return Ok(200);
    }

    translate_openai_sse_stream(&mut body_reader, client, req_model);
    Ok(200)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn test_anthropic_to_openai_request_and_response_roundtrip() {
        let req = serde_json::json!({
            "model": "Qwen4-35B@fast",
            "max_tokens": 256,
            "system": [{"type": "text", "text": "You are helpful."}],
            "messages": [
                {"role": "user", "content": [
                    {"type": "text", "text": "What is this?"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}}
                ]}
            ],
            "tools": [{
                "name": "get_weather",
                "description": "Get weather",
                "input_schema": {"type": "object", "properties": {"city": {"type": "string"}}}
            }],
            "tool_choice": {"type": "tool", "name": "get_weather"},
            "stream": false
        });
        let (oa_bytes, is_stream, model) =
            anthropic_to_openai_request(&serde_json::to_vec(&req).unwrap()).unwrap();
        assert!(!is_stream);
        assert_eq!(model, "Qwen4-35B@fast");
        let oa: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        assert_eq!(oa["messages"][0]["role"], "system");
        assert_eq!(oa["messages"][1]["content"][1]["image_url"]["url"], "data:image/png;base64,AAAA");
        assert_eq!(oa["tools"][0]["function"]["name"], "get_weather");
        assert_eq!(oa["tool_choice"]["type"], "function");
        assert_eq!(oa["tool_choice"]["function"]["name"], "get_weather");

        // 验证 tool_choice: any -> required / none -> none / auto -> auto
        for (anth_tc, want) in [
            (serde_json::json!({"type": "any"}), "required"),
            (serde_json::json!({"type": "none"}), "none"),
            (serde_json::json!({"type": "auto"}), "auto"),
        ] {
            let r = serde_json::json!({"model": "M1", "messages": [], "tool_choice": anth_tc});
            let (b, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&r).unwrap()).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
            assert_eq!(v["tool_choice"], want);
        }

        let oa_resp = serde_json::json!({
            "id": "chatcmpl-99",
            "choices": [{
                "message": {
                    "role": "assistant",
                    "reasoning_content": "Let me think",
                    "content": "Sunny!",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {"name": "get_weather", "arguments": "{\"city\":\"Tokyo\"}"}
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {"prompt_tokens": 12, "completion_tokens": 7}
        });
        let anth_bytes =
            openai_to_anthropic_response(&serde_json::to_vec(&oa_resp).unwrap(), "Qwen4-35B@fast")
                .unwrap();
        let anth: serde_json::Value = serde_json::from_slice(&anth_bytes).unwrap();
        assert_eq!(anth["type"], "message");
        assert_eq!(anth["stop_reason"], "tool_use");
        assert_eq!(anth["content"][0]["type"], "thinking");
        assert_eq!(anth["content"][1]["type"], "text");
        assert_eq!(anth["content"][2]["type"], "tool_use");
        assert_eq!(anth["content"][2]["input"]["city"], "Tokyo");
        assert_eq!(anth["usage"]["input_tokens"], 12);
        assert_eq!(anth["usage"]["output_tokens"], 7);
    }

    #[test]
    fn test_proxy_anthropic_stream_sse_translation() {
        let backend = TcpListener::bind("127.0.0.1:0").unwrap();
        let bp = backend.local_addr().unwrap().port().to_string();
        let srv = std::thread::spawn(move || {
            let (mut s, _) = backend.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let sse = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hmm\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"\"}}]}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"\",\"arguments\":\"{\\\"path\\\":\\\"a.rs\\\"}\"}}]}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"completion_tokens\":5}}\n\n",
                "data: [DONE]\n\n"
            );
            let _ = s.write_all(sse.as_bytes());
            let _ = s.flush();
        });

        let front = TcpListener::bind("127.0.0.1:0").unwrap();
        let front_addr = front.local_addr().unwrap();
        let bp2 = bp.clone();
        let proxy_t = std::thread::spawn(move || {
            let (mut c, _) = front.accept().unwrap();
            let stop = AtomicBool::new(false);
            let code = proxy_anthropic_stream(
                &mut c,
                br#"{"model":"M1","stream":true}"#,
                &bp2,
                None,
                "M1",
                None,
                &stop,
            )
            .unwrap();
            assert_eq!(code, 200);
        });

        let mut client = TcpStream::connect(front_addr).unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).unwrap();
        assert!(resp.contains("event: message_start"));
        assert!(resp.contains("thinking_delta"));
        assert!(resp.contains("text_delta"));
        assert!(resp.contains("\"text\":\"Hello\""));
        // 后续 chunk 带 "name":"" 不得额外开第二个 tool_use 块
        assert_eq!(resp.matches("\"type\":\"tool_use\"").count(), 1);
        assert!(resp.contains("input_json_delta"));
        assert!(resp.contains("\"stop_reason\":\"tool_use\""));
        assert!(resp.contains("event: message_delta"));
        assert!(resp.contains("event: message_stop"));

        proxy_t.join().unwrap();
        srv.join().unwrap();
    }

    #[test]
    fn test_read_line_capped_and_id_strip_prefix() {
        let mut r = BufReader::new(&b"hello\nworld"[..]);
        let mut buf = Vec::new();
        assert_eq!(read_line_capped(&mut r, &mut buf, 16).unwrap(), 6);
        assert_eq!(buf, b"hello\n");
        assert_eq!(read_line_capped(&mut r, &mut buf, 16).unwrap(), 5);
        assert_eq!(buf, b"world");
        assert_eq!(read_line_capped(&mut r, &mut buf, 16).unwrap(), 0);

        let mut r_long = BufReader::new(&b"0123456789\n"[..]);
        let err = read_line_capped(&mut r_long, &mut buf, 5).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);

        let oa = serde_json::json!({"id": "chatcmpl-abc", "choices": [{"message": {"content": "ok"}}]});
        let out = openai_to_anthropic_response(&serde_json::to_vec(&oa).unwrap(), "M1").unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["id"], "msg_abc");

        // reasoning_content 为 null 或空串时不应遮蔽 reasoning 字段
        let oa_null_rc = serde_json::json!({
            "id": "chatcmpl-r1",
            "choices": [{"message": {"reasoning_content": null, "reasoning": "fallback thought", "content": "hi"}}]
        });
        let out_r1 = openai_to_anthropic_response(&serde_json::to_vec(&oa_null_rc).unwrap(), "M1").unwrap();
        let vr1: serde_json::Value = serde_json::from_slice(&out_r1).unwrap();
        assert_eq!(vr1["content"][0]["type"], "thinking");
        assert_eq!(vr1["content"][0]["thinking"], "fallback thought");

        let oa_empty_rc = serde_json::json!({
            "id": "chatcmpl-r2",
            "choices": [{"message": {"reasoning_content": "", "reasoning": "second thought", "content": "hi"}}]
        });
        let out_r2 = openai_to_anthropic_response(&serde_json::to_vec(&oa_empty_rc).unwrap(), "M1").unwrap();
        let vr2: serde_json::Value = serde_json::from_slice(&out_r2).unwrap();
        assert_eq!(vr2["content"][0]["type"], "thinking");
        assert_eq!(vr2["content"][0]["thinking"], "second thought");

        // 空 id / 空 tool_call id 应回退到有效非空唯一 ID
        let oa_empty_ids = serde_json::json!({
            "id": "chatcmpl-",
            "choices": [{"message": {"tool_calls": [
                {"id": "", "function": {"name": "f1", "arguments": "{}"}},
                {"function": {"name": "f2", "arguments": "{}"}}
            ]}}]
        });
        let out_ids = openai_to_anthropic_response(&serde_json::to_vec(&oa_empty_ids).unwrap(), "M1").unwrap();
        let vids: serde_json::Value = serde_json::from_slice(&out_ids).unwrap();
        assert_eq!(vids["id"], "msg_local");
        assert_eq!(vids["content"][0]["id"], "toolu_0");
        assert_eq!(vids["content"][1]["id"], "toolu_1");

        let req_multi_empty = serde_json::json!({
            "model": "M1",
            "messages": [
                {"role": "assistant", "content": [
                    {"type": "tool_use", "id": "", "name": "f1", "input": {}},
                    {"type": "tool_use", "name": "f2", "input": {}}
                ]},
                {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "", "content": "r1"},
                    {"type": "tool_result", "content": "r2"}
                ]}
            ]
        });
        let (oa_req, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req_multi_empty).unwrap()).unwrap();
        let vreq: serde_json::Value = serde_json::from_slice(&oa_req).unwrap();
        assert_eq!(vreq["messages"][0]["tool_calls"][0]["id"], "call_1");
        assert_eq!(vreq["messages"][0]["tool_calls"][1]["id"], "call_2");
        assert_eq!(vreq["messages"][1]["tool_call_id"], "call_1");
        assert_eq!(vreq["messages"][2]["tool_call_id"], "call_2");

        // null input / null tool_result content / null input_schema 不得被序列化为 "null" 或透传 null
        let req_nulls = serde_json::json!({
            "model": "M1",
            "messages": [
                {"role": "assistant", "content": [
                    {"type": "tool_use", "id": "c1", "name": "f1", "input": null}
                ]},
                {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "c1", "content": null}
                ]}
            ],
            "tools": [{"name": "f1", "input_schema": null}]
        });
        let (oa_nulls, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req_nulls).unwrap()).unwrap();
        let vn: serde_json::Value = serde_json::from_slice(&oa_nulls).unwrap();
        assert_eq!(vn["messages"][0]["tool_calls"][0]["function"]["arguments"], "{}");
        assert_eq!(vn["messages"][1]["content"], "");
        assert_eq!(vn["tools"][0]["function"]["parameters"]["type"], "object");

        // 空 base64 图片数据与空工具名应被跳过；后端数组形式 content 应正常合并
        let req_edge = serde_json::json!({
            "model": "M1",
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "text", "text": "hi"},
                    {"type": "image", "source": {"type": "base64", "media_type": "", "data": ""}}
                ]
            }],
            "tools": [{"name": "  "}, {"name": "valid_tool"}]
        });
        let (oa_edge, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req_edge).unwrap()).unwrap();
        let ve: serde_json::Value = serde_json::from_slice(&oa_edge).unwrap();
        assert_eq!(ve["messages"][0]["content"], "hi");
        assert_eq!(ve["tools"].as_array().unwrap().len(), 1);
        assert_eq!(ve["tools"][0]["function"]["name"], "valid_tool");

        let oa_arr_resp = serde_json::json!({
            "id": "chatcmpl-arr",
            "choices": [{"message": {"content": [{"type": "text", "text": "line1"}, {"type": "text", "text": "line2"}]}}]
        });
        let anth_arr = openai_to_anthropic_response(&serde_json::to_vec(&oa_arr_resp).unwrap(), "M1").unwrap();
        let va: serde_json::Value = serde_json::from_slice(&anth_arr).unwrap();
        assert_eq!(va["content"][0]["text"], "line1\nline2");
    }

    #[test]
    fn test_proxy_anthropic_stream_object_args_and_empty_finish_reason() {
        let backend = TcpListener::bind("127.0.0.1:0").unwrap();
        let bp = backend.local_addr().unwrap().port().to_string();
        let srv = std::thread::spawn(move || {
            let (mut s, _) = backend.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let sse = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_obj\",\"function\":{\"name\":\"search\",\"arguments\":{\"q\":\"rust\"}}}]}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            let _ = s.write_all(sse.as_bytes());
            let _ = s.flush();
        });

        let front = TcpListener::bind("127.0.0.1:0").unwrap();
        let front_addr = front.local_addr().unwrap();
        let bp2 = bp.clone();
        let proxy_t = std::thread::spawn(move || {
            let (mut c, _) = front.accept().unwrap();
            let stop = AtomicBool::new(false);
            let code = proxy_anthropic_stream(
                &mut c,
                br#"{"model":"M1","stream":true}"#,
                &bp2,
                None,
                "M1",
                None,
                &stop,
            )
            .unwrap();
            assert_eq!(code, 200);
        });

        let mut client = TcpStream::connect(front_addr).unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).unwrap();
        assert!(resp.contains("input_json_delta"));
        assert!(resp.contains("\\\"q\\\":\\\"rust\\\""));
        assert!(resp.contains("\"stop_reason\":\"max_tokens\""));

        proxy_t.join().unwrap();
        srv.join().unwrap();
    }

    #[test]
    fn test_anthropic_tool_result_image_compacted_and_stop_sequences_filtered() {
        let req = serde_json::json!({
            "model": "M1",
            "stop_sequences": ["", null, 123, "</done>"],
            "messages": [{
                "role": "user",
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "c1",
                    "content": [
                        {"type": "text", "text": "screenshot:"},
                        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA_HUGE_BASE64_PAYLOAD"}}
                    ]
                }]
            }]
        });
        let (oa_bytes, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req).unwrap()).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        assert_eq!(v["messages"][0]["content"], "screenshot:\n[image: image/png]");
        assert!(!v["messages"][0]["content"].as_str().unwrap().contains("AAAA_HUGE_BASE64_PAYLOAD"));
        assert_eq!(v["stop"], serde_json::json!(["</done>"]));
    }

    #[test]
    fn test_empty_tool_name_skipped_in_request_and_response() {
        let req = serde_json::json!({
            "model": "M1",
            "tool_choice": {"type": "tool", "name": "   "},
            "messages": [{
                "role": "assistant",
                "content": [
                    {"type": "tool_use", "id": "bad1", "name": "   ", "input": {}},
                    {"type": "tool_use", "id": "ok1", "name": "read_file", "input": {"path": "a.rs"}}
                ]
            }]
        });
        let (oa_bytes, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req).unwrap()).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        assert!(v.get("tool_choice").is_none());
        let tcs = v["messages"][0]["tool_calls"].as_array().unwrap();
        assert_eq!(tcs.len(), 1);
        assert_eq!(tcs[0]["id"], "ok1");
        assert_eq!(tcs[0]["function"]["name"], "read_file");

        let req_trim = serde_json::json!({
            "model": "M1",
            "tool_choice": {"type": "tool", "name": "  read_file  "},
            "messages": []
        });
        let (oa_trim, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req_trim).unwrap()).unwrap();
        let vt: serde_json::Value = serde_json::from_slice(&oa_trim).unwrap();
        assert_eq!(vt["tool_choice"]["function"]["name"], "read_file");

        let oa_resp = serde_json::json!({
            "id": "chatcmpl-empty-tc",
            "choices": [{
                "message": {
                    "content": "done",
                    "tool_calls": [
                        {"id": "call_empty", "function": {"name": " ", "arguments": "{}"}}
                    ]
                },
                "finish_reason": "stop"
            }]
        });
        let anth_bytes = openai_to_anthropic_response(&serde_json::to_vec(&oa_resp).unwrap(), "M1").unwrap();
        let anth: serde_json::Value = serde_json::from_slice(&anth_bytes).unwrap();
        assert_eq!(anth["stop_reason"], "end_turn");
        assert_eq!(anth["content"].as_array().unwrap().len(), 1);
        assert_eq!(anth["content"][0]["type"], "text");
    }

    #[test]
    fn test_translate_openai_sse_buffers_early_tool_args_and_ids() {
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_early_1\",\"function\":{\"arguments\":\"{\\\"path\\\":\\\"\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"src/main.rs\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"read_file\",\"arguments\":\"\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":6}}\n\n",
            "data: [DONE]\n\n"
        );
        let mut reader = BufReader::new(sse.as_bytes());
        let mut out = Vec::new();
        translate_openai_sse_stream(&mut reader, &mut out, "M1");
        let resp = String::from_utf8(out).unwrap();

        let start_pos = resp.find("\"type\":\"tool_use\"").expect("tool_use start");
        assert!(resp.contains("\"id\":\"call_early_1\""));
        assert!(resp.contains("\"name\":\"read_file\""));
        let part1_pos = resp.find("\\\"path\\\":\\\"").expect("first buffered arg chunk");
        let part2_pos = resp.find("src/main.rs\\\"}").expect("second buffered arg chunk");
        assert!(start_pos < part1_pos && part1_pos < part2_pos);
        assert!(resp.contains("\"stop_reason\":\"tool_use\""));
        assert!(resp.contains("event: message_stop"));
    }

    #[test]
    fn test_translate_openai_sse_indexless_multi_tool_with_early_id() {
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"call_a\",\"function\":{\"name\":\"tool_a\",\"arguments\":\"{\\\"k\\\":1}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"call_b\",\"function\":{\"arguments\":\"{\\\"x\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"function\":{\"name\":\"tool_b\",\"arguments\":\"2}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let mut reader = BufReader::new(sse.as_bytes());
        let mut out = Vec::new();
        translate_openai_sse_stream(&mut reader, &mut out, "M1");
        let resp = String::from_utf8(out).unwrap();
        assert_eq!(resp.matches("\"type\":\"tool_use\"").count(), 2);
        assert!(resp.contains("\"id\":\"call_a\""));
        assert!(resp.contains("\"id\":\"call_b\""));
        assert!(resp.contains("\"name\":\"tool_b\""));
        let b_start = resp.find("\"name\":\"tool_b\"").expect("tool_b start");
        let b_arg = resp.find("\\\"x\\\":").expect("tool_b buffered arg");
        assert!(b_start < b_arg, "tool_b 的先发参数不应错拼到 tool_a");
    }

    #[test]
    fn test_anthropic_forwards_cache_read_tokens_non_stream_and_stream() {
        let oa_resp = serde_json::json!({
            "id": "chatcmpl-cache",
            "choices": [{"message": {"content": "ok"}, "finish_reason": "stop"}],
            "usage": {
                "prompt_tokens": 1200,
                "completion_tokens": 30,
                "prompt_tokens_details": {"cached_tokens": 900}
            }
        });
        let anth_bytes = openai_to_anthropic_response(oa_resp.to_string().as_bytes(), "qwen4").unwrap();
        let anth: serde_json::Value = serde_json::from_slice(&anth_bytes).unwrap();
        assert_eq!(anth.pointer("/usage/cache_read_input_tokens").and_then(|v| v.as_u64()), Some(900));

        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":500,\"completion_tokens\":12,\"prompt_tokens_details\":{\"cached_tokens\":420}}}\n\n",
            "data: [DONE]\n\n"
        );
        let mut reader = BufReader::new(sse.as_bytes());
        let mut out = Vec::new();
        translate_openai_sse_stream(&mut reader, &mut out, "qwen4");
        let resp = String::from_utf8(out).unwrap();
        assert!(resp.contains("\"cache_read_input_tokens\":420"));
    }

    #[test]
    fn test_translate_openai_sse_repeated_id_without_index_and_midstream_error() {
        // 无 index 后端在后续分片重复发送相同 call_id 时，应续接到原 tool_use 块而不是丢弃参数
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"call_dup\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"call_dup\",\"function\":{\"arguments\":\"\\\"a.rs\\\"}\"}}]}}]}",
            "\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let mut reader = BufReader::new(sse.as_bytes());
        let mut out = Vec::new();
        translate_openai_sse_stream(&mut reader, &mut out, "M1");
        let resp = String::from_utf8(out).unwrap();
        assert_eq!(resp.matches("\"type\":\"tool_use\"").count(), 1);
        assert!(resp.contains("a.rs"));

        // HTTP 200 SSE 流中途出现 OpenAI error 对象时，应转译为 Anthropic error 事件而非静默 end_turn
        let err_sse = "data: {\"error\":{\"message\":\"context length exceeded\"}}\n\n";
        let mut er = BufReader::new(err_sse.as_bytes());
        let mut eout = Vec::new();
        translate_openai_sse_stream(&mut er, &mut eout, "M1");
        let eresp = String::from_utf8(eout).unwrap();
        assert!(eresp.contains("event: error"));
        assert!(eresp.contains("context length exceeded"));
        assert!(!eresp.contains("event: message_stop"));
    }

    #[test]
    fn test_anthropic_request_translates_thinking_toggle_and_budget() {
        let req_off = br#"{"model":"M1","max_tokens":128,"thinking":{"type":"disabled"},"messages":[{"role":"user","content":"hi"}]}"#;
        let (out_off, _, _) = anthropic_to_openai_request(req_off).unwrap();
        let v_off: serde_json::Value = serde_json::from_slice(&out_off).unwrap();
        assert_eq!(v_off["enable_thinking"], false);
        assert_eq!(v_off["reasoning_budget"], 0);
        assert_eq!(v_off["reasoning_effort"], "none");

        let req_on = br#"{"model":"M1","max_tokens":128,"top_k":40,"thinking":{"type":"enabled","budget_tokens":2048},"messages":[{"role":"user","content":"hi"}]}"#;
        let (out_on, _, _) = anthropic_to_openai_request(req_on).unwrap();
        let v_on: serde_json::Value = serde_json::from_slice(&out_on).unwrap();
        assert_eq!(v_on["enable_thinking"], true);
        assert_eq!(v_on["reasoning_budget"], 2048);
        assert_eq!(v_on["top_k"], 40);

        let req_eff = br#"{"model":"M1","max_tokens":128,"thinking":{"type":"adaptive"},"output_config":{"effort":"high"},"messages":[{"role":"user","content":"hi"}]}"#;
        let (out_eff, _, _) = anthropic_to_openai_request(req_eff).unwrap();
        let v_eff: serde_json::Value = serde_json::from_slice(&out_eff).unwrap();
        assert_eq!(v_eff["enable_thinking"], true);
        assert_eq!(v_eff["reasoning_effort"], "high");

        let req_dis_eff = br#"{"model":"M1","max_tokens":128,"thinking":{"type":"disabled"},"output_config":{"effort":"max"},"messages":[{"role":"user","content":"hi"}]}"#;
        let (out_dis_eff, _, _) = anthropic_to_openai_request(req_dis_eff).unwrap();
        let v_dis_eff: serde_json::Value = serde_json::from_slice(&out_dis_eff).unwrap();
        assert_eq!(v_dis_eff["reasoning_effort"], "none");

        assert_eq!(anthropic_error_type(400), "invalid_request_error");
        assert_eq!(anthropic_error_type(401), "authentication_error");
        assert_eq!(anthropic_error_type(403), "permission_error");
        assert_eq!(anthropic_error_type(404), "not_found_error");
        assert_eq!(anthropic_error_type(429), "rate_limit_error");
        assert_eq!(anthropic_error_type(503), "overloaded_error");
        assert_eq!(anthropic_error_type(529), "overloaded_error");
        assert_eq!(anthropic_error_type(500), "api_error");
    }

    #[test]
    fn test_sse_ignores_null_error_and_request_maps_disable_parallel_tool_use() {
        let sse = "data: {\"id\":\"1\",\"error\":null,\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}]}\n\n\
                   data: {\"id\":\"1\",\"error\":null,\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n\
                   data: [DONE]\n\n";
        let mut r = BufReader::new(sse.as_bytes());
        let mut out = Vec::new();
        translate_openai_sse_stream(&mut r, &mut out, "M1");
        let resp = String::from_utf8(out).unwrap();
        assert!(!resp.contains("event: error"), "error:null 不应中止流：{resp}");
        assert!(resp.contains("event: message_stop"));

        let req = br#"{"model":"M1","max_tokens":64,"tool_choice":{"type":"auto","disable_parallel_tool_use":true},"messages":[{"role":"user","content":"hi"}]}"#;
        let (body, _, _) = anthropic_to_openai_request(req).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["parallel_tool_calls"], false);
    }

    #[test]
    fn test_read_http_body_framed_content_length_and_chunked_without_eof() {
        // 用永不 EOF 的流（模拟 Keep-Alive 后端），确认精确按 Content-Length 和 chunked 停止读取
        struct HangAfter<'a>(&'a [u8]);
        impl Read for HangAfter<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if !self.0.is_empty() {
                    let n = buf.len().min(self.0.len());
                    buf[..n].copy_from_slice(&self.0[..n]);
                    self.0 = &self.0[n..];
                    Ok(n)
                } else {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "must not read past framed body",
                    ))
                }
            }
        }

        let hdr_cl = "HTTP/1.1 400 Bad Request\r\nContent-Length: 11\r\n";
        let got_cl = read_http_body_framed(HangAfter(b"rld"), b"hello wo".to_vec(), hdr_cl, 1024)
            .unwrap();
        assert_eq!(got_cl, b"hello world");

        let hdr_ck = "HTTP/1.1 500 Internal Server Error\r\nTransfer-Encoding: chunked\r\n";
        let got_ck = read_http_body_framed(
            HangAfter(b"world\r\n0\r\n\r\n"),
            b"6\r\nhello \r\n5\r\n".to_vec(),
            hdr_ck,
            1024,
        )
        .unwrap();
        assert_eq!(got_ck, b"hello world");

        // 无状态行（proxy_anthropic_stream 传入的纯响应头，首行直接是 Content-Length）也不得跳过首行
        let hdr_only_cl = "Content-Length: 5\r\nContent-Type: application/json\r\n";
        let got_only = read_http_body_framed(HangAfter(b"error"), Vec::new(), hdr_only_cl, 1024)
            .unwrap();
        assert_eq!(got_only, b"error");

        // Content-Length 未收满提前 EOF 必须报错，不能返回截断体
        let trunc_res = read_http_body_framed(std::io::Cursor::new(b"hi"), Vec::new(), hdr_only_cl, 1024);
        assert!(trunc_res.is_err());
    }

    #[test]
    fn test_anthropic_413_error_type_and_zero_max_tokens_omitted() {
        assert_eq!(anthropic_error_type(413), "request_too_large");
        let req = serde_json::json!({
            "model": "qwen",
            "max_tokens": 0,
            "messages": [{"role": "user", "content": "hi"}]
        });
        let (oa_bytes, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req).unwrap()).unwrap();
        let oa: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        assert!(oa.get("max_tokens").is_none());
    }

    #[test]
    fn test_anthropic_output_config_effort_extended_values() {
        let req_off = serde_json::json!({
            "model": "qwen",
            "messages": [{"role": "user", "content": "hi"}],
            "output_config": {"effort": "OFF"}
        });
        let (oa_bytes, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req_off).unwrap()).unwrap();
        let oa: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        assert_eq!(oa["enable_thinking"], false);
        assert_eq!(oa["reasoning_budget"], 0);
        assert_eq!(oa["reasoning_effort"], "none");

        for eff in ["minimal", "xhigh"] {
            let req = serde_json::json!({
                "model": "qwen",
                "messages": [{"role": "user", "content": "hi"}],
                "output_config": {"effort": eff}
            });
            let (oa_bytes, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req).unwrap()).unwrap();
            let oa: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
            assert_eq!(oa["reasoning_effort"], eff);
        }
    }

    #[test]
    fn test_anthropic_mixed_tool_result_and_tool_use_order_and_id_pairing() {
        // 同一条消息里 tool_use 与省略 id 的 tool_result 混排：assistant 必须排在 tool 结果之前
        let req = serde_json::json!({
            "model": "qwen",
            "messages": [{
                "role": "assistant",
                "content": [
                    {"type": "tool_use", "name": "read_file", "input": {"path": "a.txt"}},
                    {"type": "tool_result", "content": "first result"},
                    {"type": "tool_use", "name": "write_file", "input": {"path": "b.txt"}},
                    {"type": "tool_result", "content": "second result"}
                ]
            }]
        });
        let (oa_bytes, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req).unwrap()).unwrap();
        let oa: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        let msgs = oa["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3, "实际消息: {}", oa["messages"]);
        assert_eq!(msgs[0]["role"], "assistant");
        assert_eq!(msgs[0]["tool_calls"][0]["id"], "call_1");
        assert_eq!(msgs[0]["tool_calls"][1]["id"], "call_2");
        assert_eq!(msgs[1]["role"], "tool");
        assert_eq!(msgs[1]["tool_call_id"], "call_1");
        assert_eq!(msgs[2]["role"], "tool");
        assert_eq!(msgs[2]["tool_call_id"], "call_2");

        // 即使 tool_result 文本上先于 tool_use，输出顺序仍须 assistant 在前
        let reversed = serde_json::json!({
            "model": "qwen",
            "messages": [{
                "role": "assistant",
                "content": [
                    {"type": "tool_result", "content": "first result"},
                    {"type": "tool_use", "name": "read_file", "input": {"path": "a.txt"}}
                ]
            }]
        });
        let (oa_bytes, _, _) =
            anthropic_to_openai_request(&serde_json::to_vec(&reversed).unwrap()).unwrap();
        let oa: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        let msgs = oa["messages"].as_array().unwrap();
        assert_eq!(msgs[0]["role"], "assistant");
        assert_eq!(msgs[1]["role"], "tool");
    }

    #[test]
    fn test_anthropic_user_mixed_tool_result_and_text_order() {
        let req = serde_json::json!({
            "model": "qwen",
            "messages": [
                {
                    "role": "assistant",
                    "content": [{"type": "tool_use", "id": "call_a", "name": "ping", "input": {}}]
                },
                {
                    "role": "user",
                    "content": [
                        {"type": "text", "text": "follow up"},
                        {"type": "tool_result", "tool_use_id": "call_a", "content": "pong"}
                    ]
                }
            ]
        });
        let (oa_bytes, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req).unwrap()).unwrap();
        let oa: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        let msgs = oa["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3, "实际消息: {}", oa["messages"]);
        assert_eq!(msgs[0]["role"], "assistant");
        assert_eq!(msgs[1]["role"], "tool");
        assert_eq!(msgs[1]["tool_call_id"], "call_a");
        assert_eq!(msgs[2]["role"], "user");
        assert_eq!(msgs[2]["content"], "follow up");
    }

    #[test]
    fn test_anthropic_synthetic_id_no_collision_and_out_of_order_pairing() {
        let req = serde_json::json!({
            "model": "qwen",
            "messages": [
                {
                    "role": "assistant",
                    "content": [
                        {"type": "tool_use", "name": "first", "input": {}},
                        {"type": "tool_use", "id": "call_1", "name": "second", "input": {}}
                    ]
                },
                {
                    "role": "user",
                    "content": [
                        {"type": "tool_result", "tool_use_id": "call_1", "content": "res_second"},
                        {"type": "tool_result", "content": "res_first"}
                    ]
                }
            ]
        });
        let (oa_bytes, _, _) = anthropic_to_openai_request(&serde_json::to_vec(&req).unwrap()).unwrap();
        let oa: serde_json::Value = serde_json::from_slice(&oa_bytes).unwrap();
        let msgs = oa["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3, "实际消息: {}", oa["messages"]);
        assert_eq!(msgs[0]["tool_calls"][0]["id"], "call_2");
        assert_eq!(msgs[0]["tool_calls"][1]["id"], "call_1");
        assert_eq!(msgs[1]["role"], "tool");
        assert_eq!(msgs[1]["tool_call_id"], "call_1");
        assert_eq!(msgs[1]["content"], "res_second");
        assert_eq!(msgs[2]["role"], "tool");
        assert_eq!(msgs[2]["tool_call_id"], "call_2");
        assert_eq!(msgs[2]["content"], "res_first");
    }

    #[test]
    fn test_openai_to_anthropic_response_rejects_http_200_error_body() {
        let body = br#"{"error":{"message":"context length exceeded"}}"#;
        let err = openai_to_anthropic_response(body, "qwen").unwrap_err();
        assert!(err.contains("context length exceeded"), "err={err}");

        let typed = br#"{"error":{"type":"invalid_request_error","message":"bad prompt"}}"#;
        let err2 = openai_to_anthropic_response(typed, "qwen").unwrap_err();
        assert!(err2.contains("invalid_request_error"), "err2={err2}");
        assert!(err2.contains("bad prompt"), "err2={err2}");

        // error: null 不应误报为错误
        let ok_null = br#"{"id":"chatcmpl-1","error":null,"choices":[{"message":{"content":"ok"},"finish_reason":"stop"}]}"#;
        let out = openai_to_anthropic_response(ok_null, "qwen").unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["content"][0]["text"], "ok");
    }
}
