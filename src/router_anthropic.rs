//! Anthropic `/v1/messages` ↔ OpenAI `/v1/chat/completions` 轻量协议转译器（支持流式 SSE、思考块、图片与工具调用）。
//! 让 Claude Code 等原生 Anthropic 协议客户端零代理直接接入本地 llama.cpp / Strata 模型。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// 将 Anthropic `/v1/messages` 请求 JSON 转译为 OpenAI `/v1/chat/completions` 请求 JSON。
/// 返回 `(openai_json_bytes, is_stream, requested_model)`。
pub(crate) fn anthropic_to_openai_request(body: &[u8]) -> Result<(Vec<u8>, bool, String), String> {
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("Invalid JSON: {}", e))?;
    let model = v
        .get("model")
        .and_then(|x| x.as_str())
        .unwrap_or("auto")
        .trim()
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
                            let media = src
                                .get("media_type")
                                .and_then(|x| x.as_str())
                                .unwrap_or("image/png");
                            if let Some(data) = src.get("data").and_then(|x| x.as_str()) {
                                has_image = true;
                                text_parts.push(serde_json::json!({
                                    "type": "image_url",
                                    "image_url": {"url": format!("data:{};base64,{}", media, data)}
                                }));
                            }
                        }
                    }
                    "tool_use" => {
                        let id = b.get("id").and_then(|x| x.as_str()).unwrap_or("call_1");
                        let name = b.get("name").and_then(|x| x.as_str()).unwrap_or("");
                        let args_str = b
                            .get("input")
                            .map(|x| x.to_string())
                            .unwrap_or_else(|| "{}".to_string());
                        tool_calls.push(serde_json::json!({
                            "id": id,
                            "type": "function",
                            "function": {"name": name, "arguments": args_str}
                        }));
                    }
                    "tool_result" => {
                        let call_id = b
                            .get("tool_use_id")
                            .and_then(|x| x.as_str())
                            .unwrap_or("call_1");
                        let res_text = match b.get("content") {
                            Some(serde_json::Value::String(s)) => s.clone(),
                            Some(serde_json::Value::Array(items)) => items
                                .iter()
                                .filter_map(|i| i.get("text").and_then(|t| t.as_str()))
                                .collect::<Vec<_>>()
                                .join("\n"),
                            Some(other) => other.to_string(),
                            None => String::new(),
                        };
                        tool_results.push(serde_json::json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": res_text,
                        }));
                    }
                    _ => {}
                }
            }

            if !tool_results.is_empty() {
                messages.extend(tool_results);
            }
            if !text_parts.is_empty() || !tool_calls.is_empty() {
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
                messages.push(serde_json::Value::Object(m));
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
        out.insert("max_tokens".into(), serde_json::json!(mt));
    }
    if let Some(temp) = v.get("temperature").and_then(|x| x.as_f64()) {
        out.insert("temperature".into(), serde_json::json!(temp));
    }
    if let Some(tp) = v.get("top_p").and_then(|x| x.as_f64()) {
        out.insert("top_p".into(), serde_json::json!(tp));
    }
    if let Some(stops) = v.get("stop_sequences").and_then(|x| x.as_array()) {
        if !stops.is_empty() {
            out.insert("stop".into(), serde_json::Value::Array(stops.clone()));
        }
    }
    if let Some(tools) = v.get("tools").and_then(|x| x.as_array()) {
        let oa_tools: Vec<serde_json::Value> = tools
            .iter()
            .filter_map(|t| {
                let name = t.get("name")?.as_str()?;
                let desc = t.get("description").and_then(|x| x.as_str()).unwrap_or("");
                let params = t
                    .get("input_schema")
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

    let bytes = serde_json::to_vec(&serde_json::Value::Object(out))
        .map_err(|e| format!("Serialize OpenAI request failed: {}", e))?;
    Ok((bytes, stream, model))
}

fn map_finish_reason(reason: Option<&str>) -> &'static str {
    match reason {
        Some("length") => "max_tokens",
        Some("tool_calls") | Some("function_call") => "tool_use",
        _ => "end_turn",
    }
}

/// 将非流式 OpenAI 响应 JSON 转译为 Anthropic `/v1/messages` 响应 JSON。
pub(crate) fn openai_to_anthropic_response(
    openai_json: &[u8],
    req_model: &str,
) -> Result<Vec<u8>, String> {
    let v: serde_json::Value =
        serde_json::from_slice(openai_json).map_err(|e| format!("Invalid backend JSON: {}", e))?;
    let id = v
        .get("id")
        .and_then(|x| x.as_str())
        .map(|s| format!("msg_{}", s.trim_start_matches("chatcmpl-")))
        .unwrap_or_else(|| "msg_local".to_string());
    let choice = v.pointer("/choices/0");
    let msg = choice.and_then(|c| c.get("message"));
    let finish = choice
        .and_then(|c| c.get("finish_reason"))
        .and_then(|x| x.as_str());

    let mut content: Vec<serde_json::Value> = Vec::new();
    if let Some(reason) = msg
        .and_then(|m| m.get("reasoning_content"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
    {
        content.push(serde_json::json!({"type": "thinking", "thinking": reason}));
    }
    if let Some(txt) = msg
        .and_then(|m| m.get("content"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
    {
        content.push(serde_json::json!({"type": "text", "text": txt}));
    }
    if let Some(tcs) = msg
        .and_then(|m| m.get("tool_calls"))
        .and_then(|x| x.as_array())
    {
        for (i, tc) in tcs.iter().enumerate() {
            let cid = tc
                .get("id")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("toolu_{}", i));
            let name = tc
                .pointer("/function/name")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let args_raw = tc
                .pointer("/function/arguments")
                .and_then(|x| x.as_str())
                .unwrap_or("{}");
            let input: serde_json::Value =
                serde_json::from_str(args_raw).unwrap_or_else(|_| serde_json::json!({}));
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

    let resp = serde_json::json!({
        "id": id,
        "type": "message",
        "role": "assistant",
        "model": req_model,
        "content": content,
        "stop_reason": map_finish_reason(finish),
        "stop_sequence": null,
        "usage": {
            "input_tokens": in_toks,
            "output_tokens": out_toks,
        }
    });
    serde_json::to_vec(&resp).map_err(|e| format!("Serialize Anthropic response failed: {}", e))
}

fn connect_and_post_openai(
    backend_port: &str,
    openai_body: &[u8],
    bearer: Option<&str>,
) -> Result<TcpStream, String> {
    let addr = format!("127.0.0.1:{}", backend_port);
    let mut upstream =
        TcpStream::connect(&addr).map_err(|e| format!("connect {} failed: {}", addr, e))?;
    let _ = upstream.set_nodelay(true);
    let _ = upstream.set_read_timeout(Some(Duration::from_secs(600)));

    let mut req = String::with_capacity(256);
    req.push_str("POST /v1/chat/completions HTTP/1.1\r\n");
    req.push_str(&format!("Host: 127.0.0.1:{}\r\n", backend_port));
    req.push_str("Content-Type: application/json\r\n");
    req.push_str("Connection: close\r\n");
    if let Some(tok) = bearer.filter(|t| !t.trim().is_empty()) {
        req.push_str(&format!("Authorization: Bearer {}\r\n", tok.trim()));
    }
    req.push_str(&format!("Content-Length: {}\r\n\r\n", openai_body.len()));

    let mut full = Vec::with_capacity(req.len() + openai_body.len());
    full.extend_from_slice(req.as_bytes());
    full.extend_from_slice(openai_body);
    upstream
        .write_all(&full)
        .and_then(|_| upstream.flush())
        .map_err(|e| format!("write upstream failed: {}", e))?;
    Ok(upstream)
}

/// 非流式 Anthropic `/v1/messages` 代理转发。
pub(crate) fn proxy_anthropic_non_stream(
    client: &mut TcpStream,
    openai_body: &[u8],
    backend_port: &str,
    bearer: Option<&str>,
    req_model: &str,
) -> Result<u16, String> {
    let mut upstream = connect_and_post_openai(backend_port, openai_body, bearer)?;
    let mut raw = Vec::new();
    upstream
        .read_to_end(&mut raw)
        .map_err(|e| format!("read upstream failed: {}", e))?;
    let Some(hdr_end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err("Upstream returned invalid HTTP response".into());
    };
    let hdr_str = String::from_utf8_lossy(&raw[..hdr_end]);
    let status_code = hdr_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(502);
    let is_chunked = hdr_str
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    let body_slice = &raw[hdr_end + 4..];
    let decoded_body;
    let body_bytes = if is_chunked {
        decoded_body = crate::router::try_decode_chunked_bytes(body_slice)
            .unwrap_or_else(|| body_slice.to_vec());
        decoded_body.as_slice()
    } else {
        body_slice
    };

    if !(200..300).contains(&status_code) {
        let err_json = serde_json::json!({
            "type": "error",
            "error": {
                "type": "api_error",
                "message": String::from_utf8_lossy(body_bytes).trim()
            }
        })
        .to_string();
        let resp = format!(
            "HTTP/1.1 {} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n{}",
            status_code,
            err_json.len(),
            err_json
        );
        let _ = client.write_all(resp.as_bytes());
        let _ = client.flush();
        return Ok(status_code);
    }

    let anth_bytes = openai_to_anthropic_response(body_bytes, req_model)?;
    let hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        anth_bytes.len()
    );
    let _ = client.write_all(hdr.as_bytes());
    let _ = client.write_all(&anth_bytes);
    let _ = client.flush();
    Ok(200)
}

fn write_sse_event(client: &mut TcpStream, event: &str, data: &serde_json::Value) -> bool {
    let payload = format!("event: {}\ndata: {}\n\n", event, data);
    client.write_all(payload.as_bytes()).is_ok() && client.flush().is_ok()
}

/// 流式 Anthropic `/v1/messages` SSE 代理转发：将后端 OpenAI SSE 实时翻译为 Anthropic SSE 事件流。
pub(crate) fn proxy_anthropic_stream(
    client: &mut TcpStream,
    openai_body: &[u8],
    backend_port: &str,
    bearer: Option<&str>,
    req_model: &str,
) -> Result<u16, String> {
    let upstream = connect_and_post_openai(backend_port, openai_body, bearer)?;
    let mut reader = BufReader::new(upstream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .map_err(|e| format!("read upstream status failed: {}", e))?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(502);
    // 跳过响应头
    loop {
        let mut h = String::new();
        match reader.read_line(&mut h) {
            Ok(0) => break,
            Ok(_) if h.trim().is_empty() => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    if !(200..300).contains(&status_code) {
        let mut err_body = String::new();
        let _ = reader.read_to_string(&mut err_body);
        let err_json = serde_json::json!({
            "type": "error",
            "error": {"type": "api_error", "message": err_body.trim()}
        })
        .to_string();
        let resp = format!(
            "HTTP/1.1 {} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n{}",
            status_code,
            err_json.len(),
            err_json
        );
        let _ = client.write_all(resp.as_bytes());
        let _ = client.flush();
        return Ok(status_code);
    }

    let sse_hdr = "HTTP/1.1 200 OK\r\n\
                   Content-Type: text/event-stream; charset=utf-8\r\n\
                   Cache-Control: no-cache\r\n\
                   Access-Control-Allow-Origin: *\r\n\
                   Connection: close\r\n\r\n";
    if client.write_all(sse_hdr.as_bytes()).is_err() || client.flush().is_err() {
        return Ok(200);
    }

    let msg_id = format!("msg_{}", std::process::id());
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
        return Ok(200);
    }

    #[derive(PartialEq, Eq)]
    enum ActiveBlock {
        None,
        Thinking(usize),
        Text(usize),
        Tool(usize),
    }

    let mut next_idx: usize = 0;
    let mut active = ActiveBlock::None;
    let mut stop_reason: &'static str = "end_turn";
    let mut out_tokens: u64 = 0;

    let mut line = String::new();
    while let Ok(n) = reader.read_line(&mut line) {
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if let Some(data_str) = trimmed.strip_prefix("data:").map(str::trim) {
            if data_str == "[DONE]" {
                break;
            }
            if let Ok(chunk) = serde_json::from_str::<serde_json::Value>(data_str) {
                if let Some(u) = chunk.pointer("/usage/completion_tokens").and_then(|x| x.as_u64()) {
                    out_tokens = u;
                }
                if let Some(fr) = chunk
                    .pointer("/choices/0/finish_reason")
                    .and_then(|x| x.as_str())
                {
                    stop_reason = map_finish_reason(Some(fr));
                }
                if let Some(delta) = chunk.pointer("/choices/0/delta") {
                    if let Some(rc) = delta
                        .get("reasoning_content")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        let idx = match active {
                            ActiveBlock::Thinking(i) => i,
                            other => {
                                if let ActiveBlock::Text(i) | ActiveBlock::Tool(i) = other {
                                    let _ = write_sse_event(
                                        client,
                                        "content_block_stop",
                                        &serde_json::json!({"type":"content_block_stop","index":i}),
                                    );
                                }
                                let i = next_idx;
                                next_idx += 1;
                                active = ActiveBlock::Thinking(i);
                                let _ = write_sse_event(
                                    client,
                                    "content_block_start",
                                    &serde_json::json!({
                                        "type": "content_block_start",
                                        "index": i,
                                        "content_block": {"type": "thinking", "thinking": ""}
                                    }),
                                );
                                i
                            }
                        };
                        let _ = write_sse_event(
                            client,
                            "content_block_delta",
                            &serde_json::json!({
                                "type": "content_block_delta",
                                "index": idx,
                                "delta": {"type": "thinking_delta", "thinking": rc}
                            }),
                        );
                    }
                    if let Some(txt) = delta
                        .get("content")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        let idx = match active {
                            ActiveBlock::Text(i) => i,
                            other => {
                                if let ActiveBlock::Thinking(i) | ActiveBlock::Tool(i) = other {
                                    let _ = write_sse_event(
                                        client,
                                        "content_block_stop",
                                        &serde_json::json!({"type":"content_block_stop","index":i}),
                                    );
                                }
                                let i = next_idx;
                                next_idx += 1;
                                active = ActiveBlock::Text(i);
                                let _ = write_sse_event(
                                    client,
                                    "content_block_start",
                                    &serde_json::json!({
                                        "type": "content_block_start",
                                        "index": i,
                                        "content_block": {"type": "text", "text": ""}
                                    }),
                                );
                                i
                            }
                        };
                        let _ = write_sse_event(
                            client,
                            "content_block_delta",
                            &serde_json::json!({
                                "type": "content_block_delta",
                                "index": idx,
                                "delta": {"type": "text_delta", "text": txt}
                            }),
                        );
                    }
                    if let Some(tcs) = delta.get("tool_calls").and_then(|x| x.as_array()) {
                        for tc in tcs {
                            if let Some(name) = tc
                                .pointer("/function/name")
                                .and_then(|x| x.as_str())
                                .filter(|s| !s.is_empty())
                            {
                                if let ActiveBlock::Thinking(i)
                                | ActiveBlock::Text(i)
                                | ActiveBlock::Tool(i) = active
                                {
                                    let _ = write_sse_event(
                                        client,
                                        "content_block_stop",
                                        &serde_json::json!({"type":"content_block_stop","index":i}),
                                    );
                                }
                                let i = next_idx;
                                next_idx += 1;
                                active = ActiveBlock::Tool(i);
                                let cid = tc
                                    .get("id")
                                    .and_then(|x| x.as_str())
                                    .filter(|s| !s.is_empty())
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("toolu_{}", i));
                                let _ = write_sse_event(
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
                                );
                            }
                            if let Some(args) = tc
                                .pointer("/function/arguments")
                                .and_then(|x| x.as_str())
                                .filter(|s| !s.is_empty())
                            {
                                if let ActiveBlock::Tool(idx) = active {
                                    let _ = write_sse_event(
                                        client,
                                        "content_block_delta",
                                        &serde_json::json!({
                                            "type": "content_block_delta",
                                            "index": idx,
                                            "delta": {"type": "input_json_delta", "partial_json": args}
                                        }),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        line.clear();
    }

    if let ActiveBlock::Thinking(i) | ActiveBlock::Text(i) | ActiveBlock::Tool(i) = active {
        let _ = write_sse_event(
            client,
            "content_block_stop",
            &serde_json::json!({"type":"content_block_stop","index":i}),
        );
    }
    let _ = write_sse_event(
        client,
        "message_delta",
        &serde_json::json!({
            "type": "message_delta",
            "delta": {"stop_reason": stop_reason, "stop_sequence": null},
            "usage": {"output_tokens": out_tokens}
        }),
    );
    let _ = write_sse_event(
        client,
        "message_stop",
        &serde_json::json!({"type": "message_stop"}),
    );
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
            let code = proxy_anthropic_stream(&mut c, br#"{"model":"M1","stream":true}"#, &bp2, None, "M1").unwrap();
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
}
