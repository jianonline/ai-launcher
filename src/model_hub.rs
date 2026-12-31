//! HuggingFace / ModelScope 模型仓库解析与断点续传下载器（零新增 crate 依赖，基于系统 curl）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HubSource {
    HuggingFace,
    HfMirror,
    ModelScope,
}

impl HubSource {
    pub(crate) fn host(self) -> &'static str {
        match self {
            HubSource::HuggingFace => "huggingface.co",
            HubSource::HfMirror => "hf-mirror.com",
            HubSource::ModelScope => "www.modelscope.cn",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            HubSource::HuggingFace => "HuggingFace",
            HubSource::HfMirror => "HF-Mirror",
            HubSource::ModelScope => "ModelScope",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HubTarget {
    Repo {
        source: HubSource,
        repo_id: String,
        revision: Option<String>,
        preselect_file: Option<String>,
    },
    DirectFile {
        url: String,
        filename: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HubFileEntry {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) url: String,
    pub(crate) is_vision: bool,
    pub(crate) shard_group: Option<(String, u32, u32)>,
    pub(crate) sha256: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HubDownloadProgress {
    pub(crate) active: bool,
    pub(crate) file_idx: usize,
    pub(crate) total_files: usize,
    pub(crate) current_name: String,
    pub(crate) current_done: u64,
    pub(crate) current_total: u64,
    pub(crate) total_done: u64,
    pub(crate) total_all: u64,
    pub(crate) speed_bps: u64,
    pub(crate) eta_secs: Option<u64>,
}

/// 校验文件扩展名是否为可入库的 `.gguf` 或 `.strata`。
fn is_model_ext(path: &str) -> bool {
    let low = path.trim().to_ascii_lowercase();
    low.ends_with(".gguf") || low.ends_with(".strata")
}

/// 解析用户输入（`owner/repo`、`hf:owner/repo`、`ms:owner/repo`、HF/ModelScope 链接或直链）。
pub(crate) fn parse_hub_input(
    raw: &str,
    prefer_hf_mirror: bool,
    default_source: HubSource,
) -> Result<HubTarget, String> {
    let raw_trimmed = raw.trim();
    let trimmed = raw_trimmed.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(crate::i18n::t("请输入仓库 ID（如 Qwen/Qwen2.5-7B-Instruct-GGUF）或模型下载链接").to_string());
    }

    let hf_src = if prefer_hf_mirror {
        HubSource::HfMirror
    } else {
        HubSource::HuggingFace
    };

    let trimmed_low = raw_trimmed.to_ascii_lowercase();
    if let Some(prefix_len) = if trimmed_low.starts_with("hf:") {
        Some("hf:".len())
    } else if trimmed_low.starts_with("huggingface:") {
        Some("huggingface:".len())
    } else {
        None
    } {
        return parse_repo_slug(&trimmed[prefix_len..], hf_src);
    }
    if let Some(prefix_len) = if trimmed_low.starts_with("ms:") {
        Some("ms:".len())
    } else if trimmed_low.starts_with("modelscope:") {
        Some("modelscope:".len())
    } else {
        None
    } {
        return parse_repo_slug(&trimmed[prefix_len..], HubSource::ModelScope);
    }
    if trimmed_low.starts_with("http://") {
        return Err(crate::i18n::t("仅支持 HTTPS 下载链接").to_string());
    }

    if trimmed_low.starts_with("https://") {
        let after_scheme = &raw_trimmed["https://".len()..];
        let normalized_https = format!("https://{}", after_scheme);
        let no_query = after_scheme
            .split(['?', '#'])
            .next()
            .unwrap_or(after_scheme)
            .trim_end_matches('/');
        let (host, rest_path) = no_query.split_once('/').unwrap_or((no_query, ""));
        let host_low = host
            .rsplit_once('@')
            .map(|(_, h)| h)
            .unwrap_or(host)
            .split(':')
            .next()
            .unwrap_or(host)
            .to_ascii_lowercase();
        let segs: Vec<&str> = rest_path.split('/').filter(|s| !s.is_empty()).collect();

        if matches!(
            host_low.as_str(),
            "huggingface.co" | "www.huggingface.co" | "hf-mirror.com" | "www.hf-mirror.com" | "hf.co"
        ) {
            let hf_segs: &[&str] = if segs.len() >= 3 && segs[0] == "models" {
                &segs[1..]
            } else {
                &segs[..]
            };
            if hf_segs.len() < 2 || !is_valid_repo_seg(hf_segs[0]) || !is_valid_repo_seg(hf_segs[1]) {
                return Err(crate::i18n::t("无效的 HuggingFace 仓库链接").to_string());
            }
            let repo_id = format!("{}/{}", hf_segs[0], hf_segs[1]);
            let src = if matches!(host_low.as_str(), "hf-mirror.com" | "www.hf-mirror.com") || prefer_hf_mirror {
                HubSource::HfMirror
            } else {
                HubSource::HuggingFace
            };
            let revision = if hf_segs.len() >= 4
                && matches!(hf_segs[2], "tree" | "blob" | "resolve")
                && is_valid_repo_seg(hf_segs[3])
            {
                Some(hf_segs[3].to_string())
            } else {
                None
            };
            let preselect_file = if hf_segs.len() >= 5 && (hf_segs[2] == "blob" || hf_segs[2] == "resolve") {
                let fp = percent_decode(&hf_segs[4..].join("/"));
                if is_model_ext(&fp) {
                    Some(fp)
                } else {
                    None
                }
            } else {
                None
            };
            return Ok(HubTarget::Repo {
                source: src,
                repo_id,
                revision,
                preselect_file,
            });
        }

        if host_low == "modelscope.cn" || host_low == "www.modelscope.cn" {
            if segs.len() >= 3
                && segs[0] == "models"
                && is_valid_repo_seg(segs[1])
                && is_valid_repo_seg(segs[2])
            {
                let repo_id = format!("{}/{}", segs[1], segs[2]);
                let (revision, preselect_file) = if segs.len() >= 6
                    && segs[3] == "file"
                    && segs[4] == "view"
                    && is_valid_repo_seg(segs[5])
                {
                    let rev = Some(segs[5].to_string());
                    let pre = if segs.len() >= 7 {
                        let fp = percent_decode(&segs[6..].join("/"));
                        if is_model_ext(&fp) { Some(fp) } else { None }
                    } else {
                        None
                    };
                    (rev, pre)
                } else if segs.len() >= 5
                    && matches!(segs[3], "resolve" | "files")
                    && is_valid_repo_seg(segs[4])
                {
                    let rev = Some(segs[4].to_string());
                    let pre = if segs.len() >= 6 {
                        let fp = percent_decode(&segs[5..].join("/"));
                        if is_model_ext(&fp) { Some(fp) } else { None }
                    } else {
                        None
                    };
                    (rev, pre)
                } else {
                    (None, None)
                };
                return Ok(HubTarget::Repo {
                    source: HubSource::ModelScope,
                    repo_id,
                    revision,
                    preselect_file,
                });
            }
            return Err(crate::i18n::t("无效的 ModelScope 仓库链接（格式应为 modelscope.cn/models/owner/repo）").to_string());
        }

        if !host_low.is_empty()
            && !trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
            && !segs.is_empty()
            && is_model_ext(no_query)
        {
            let fname = percent_decode(segs.last().copied().unwrap_or("model.gguf"));
            if !safe_hub_file_name(&fname) {
                return Err(crate::i18n::t("下载链接包含非法文件名").to_string());
            }
            return Ok(HubTarget::DirectFile {
                url: normalized_https,
                filename: fname,
            });
        }
        return Err(crate::i18n::t("无法识别的链接：请填入 HuggingFace / ModelScope 仓库链接，或直接以 .gguf / .strata 结尾的下载地址").to_string());
    }

    let eff_src = match default_source {
        HubSource::HuggingFace if prefer_hf_mirror => HubSource::HfMirror,
        other => other,
    };
    parse_repo_slug(trimmed, eff_src)
}

fn is_valid_repo_seg(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '?' | '#' | '\\' | '%' | '"' | '\'' | ':' | '<' | '>' | '|' | '*')
        })
}

fn parse_repo_slug(raw: &str, source: HubSource) -> Result<HubTarget, String> {
    let segs: Vec<&str> = raw
        .trim()
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if segs.len() != 2 || !is_valid_repo_seg(segs[0]) || !is_valid_repo_seg(segs[1]) {
        return Err(crate::i18n::t("仓库格式应为 owner/repo（如 Qwen/Qwen2.5-7B-Instruct-GGUF）").to_string());
    }
    Ok(HubTarget::Repo {
        source,
        repo_id: format!("{}/{}", segs[0], segs[1]),
        revision: None,
        preselect_file: None,
    })
}

/// 百分号编码 URL 路径段（保留 `/`）。
fn encode_url_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.as_bytes() {
        let ch = *b as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '/' | '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// 轻量百分号解码（零新增依赖），用于把 HF / ModelScope URL 中 `%20`、`%2B` 等还原为原始文件名。
pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

/// 将 `owner/repo` 转换为安全的本地子目录名，保留 `owner` 段以彻底隔离不同发布者的同名仓库（如 `orgA/X-GGUF` vs `orgB/X-GGUF`）。
pub(crate) fn safe_repo_subdir(repo_id: &str) -> String {
    let segs: Vec<String> = repo_id
        .trim()
        .split(['/', '\\'])
        .filter_map(|seg| {
            let clean: String = seg
                .chars()
                .map(|c| {
                    if c.is_control()
                        || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                    {
                        '-'
                    } else {
                        c
                    }
                })
                .collect();
            let trimmed = clean.trim_matches(|c: char| c == '.' || c == '-' || c.is_whitespace());
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .collect();
    if segs.is_empty() {
        "hub-model".to_string()
    } else {
        let joined = segs.join("--");
        if !safe_hub_file_name(&joined) {
            format!("repo-{}", joined)
        } else {
            joined
        }
    }
}

/// 校验仓库文件名是否可作为安全的本地落盘文件名（防路径穿越：`..`、含分隔符、Windows 保留名等）。
pub(crate) fn safe_hub_file_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    if name.chars().any(|c| {
        c.is_control()
            || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or("").trim_end();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        return false;
    }
    !name.ends_with(' ') && !name.ends_with('.')
}

/// 解析 HuggingFace `/api/models/{repo}/tree/{rev}?recursive=true` JSON 响应。
pub(crate) fn parse_hf_tree_json(
    raw_json: &str,
    host: &str,
    repo_id: &str,
    revision: &str,
) -> Result<Vec<HubFileEntry>, String> {
    let val: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| crate::tf!("解析仓库文件列表失败：{}", e))?;
    let Some(arr) = val.as_array() else {
        if let Some(msg) = val.get("error").and_then(|v| v.as_str()) {
            return Err(crate::tf!("仓库查询失败：{}", msg));
        }
        return Err(crate::i18n::t("仓库响应格式异常").to_string());
    };
    let rev = if revision.trim().is_empty() { "main" } else { revision.trim() };
    let rev_enc = encode_url_path(rev);
    let mut out = Vec::new();
    for item in arr {
        if item.get("type").and_then(|t| t.as_str()) != Some("file") {
            continue;
        }
        let Some(raw_path) = item.get("path").and_then(|p| p.as_str()) else {
            continue;
        };
        let path = raw_path.trim_start_matches('/');
        if !is_model_ext(path) {
            continue;
        }
        let size = item
            .get("lfs")
            .and_then(|l| l.get("size"))
            .and_then(|s| s.as_u64())
            .or_else(|| item.get("size").and_then(|s| s.as_u64()))
            .unwrap_or(0);
        let sha256 = item
            .get("lfs")
            .and_then(|l| l.get("oid"))
            .and_then(|o| o.as_str())
            .map(|s| {
                let low = s.trim().to_ascii_lowercase();
                low.strip_prefix("sha256:").unwrap_or(&low).to_string()
            })
            .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()));
        let name = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path)
            .to_string();
        if !safe_hub_file_name(&name)
            || path.contains('\\')
            || path.split('/').any(|s| !safe_hub_file_name(s))
        {
            continue;
        }
        let is_vision = crate::script::is_vision_projector_file(Path::new(&name));
        let shard_group = crate::ui::parse_gguf_shard_parts(&name).map(|(p, i, t, _, _)| (p, i, t));
        let url = format!("https://{}/{}/resolve/{}/{}", host, repo_id, rev_enc, encode_url_path(path));
        out.push(HubFileEntry {
            path: path.to_string(),
            name,
            size,
            url,
            is_vision,
            shard_group,
            sha256,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// 解析 ModelScope `/api/v1/models/{repo}/repo/files?Revision={rev}&Recursive=True` JSON 响应。
pub(crate) fn parse_ms_files_json(
    raw_json: &str,
    repo_id: &str,
    revision: &str,
) -> Result<Vec<HubFileEntry>, String> {
    let val: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| crate::tf!("解析仓库文件列表失败：{}", e))?;
    let files = val
        .get("Data")
        .and_then(|d| d.get("Files"))
        .and_then(|f| f.as_array())
        .ok_or_else(|| {
            val.get("Message")
                .and_then(|m| m.as_str())
                .map(|m| crate::tf!("仓库查询失败：{}", m))
                .unwrap_or_else(|| crate::i18n::t("仓库响应格式异常").to_string())
        })?;
    let rev = if revision.trim().is_empty() { "master" } else { revision.trim() };
    let rev_enc = encode_url_path(rev);
    let mut out = Vec::new();
    for item in files {
        let typ = item.get("Type").and_then(|t| t.as_str()).unwrap_or("");
        if typ.eq_ignore_ascii_case("tree")
            || typ.eq_ignore_ascii_case("dir")
            || typ.eq_ignore_ascii_case("directory")
        {
            continue;
        }
        let Some(raw_path) = item.get("Path").and_then(|p| p.as_str()) else {
            continue;
        };
        let path = raw_path.trim_start_matches('/');
        if !is_model_ext(path) {
            continue;
        }
        let size = item.get("Size").and_then(|s| s.as_u64()).unwrap_or(0);
        let name = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path)
            .to_string();
        if !safe_hub_file_name(&name)
            || path.contains('\\')
            || path.split('/').any(|s| !safe_hub_file_name(s))
        {
            continue;
        }
        let is_vision = crate::script::is_vision_projector_file(Path::new(&name));
        let shard_group = crate::ui::parse_gguf_shard_parts(&name).map(|(p, i, t, _, _)| (p, i, t));
        let sha256 = item
            .get("Sha256")
            .and_then(|o| o.as_str())
            .map(|s| {
                let low = s.trim().to_ascii_lowercase();
                low.strip_prefix("sha256:").unwrap_or(&low).to_string()
            })
            .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()));
        let url = format!(
            "https://www.modelscope.cn/models/{}/resolve/{}/{}",
            repo_id,
            rev_enc,
            encode_url_path(path)
        );
        out.push(HubFileEntry {
            path: path.to_string(),
            name,
            size,
            url,
            is_vision,
            shard_group,
            sha256,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// 判断目标 URL 是否属于 HuggingFace / HF-Mirror（避免把 HF Token 发送到 ModelScope 或其它直链站点）。
pub(crate) fn should_send_hf_token(url: &str) -> bool {
    let Some(scheme) = url.get(..8) else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https://") {
        return false;
    }
    let rest = &url[8..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let (raw_host, port_opt) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if port_opt.is_some_and(|p| p != "443") {
        return false;
    }
    let host = raw_host.to_ascii_lowercase();
    if host.is_empty() || host.starts_with('.') {
        return false;
    }
    host == "huggingface.co"
        || host.ends_with(".huggingface.co")
        || host == "hf-mirror.com"
        || host.ends_with(".hf-mirror.com")
        || host == "hf.co"
        || host.ends_with(".hf.co")
}

/// 清理代理字符串中的控制字符（如 `\0` / `\r` / `\n`），避免 `Command::env` 在 Unix/Windows 下失败。
fn sanitize_proxy_env(proxy: &str) -> Option<String> {
    let clean: String = proxy.chars().filter(|c| !c.is_control()).collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 构造传给 `curl --config -` 的 Authorization 头配置（过滤控制字符与引号，防止注入与命令行泄露）。
pub(crate) fn build_curl_auth_config(token: &str) -> Option<String> {
    let clean: String = token
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    if clean.is_empty() {
        None
    } else {
        Some(format!("header = \"Authorization: Bearer {}\"\n", clean))
    }
}

/// 查询远程仓库的 `.gguf` / `.strata` 文件列表（或构造直链单文件条目）。
pub(crate) fn fetch_repo_files(
    target: &HubTarget,
    proxy: &str,
    hf_token: &str,
) -> Result<Vec<HubFileEntry>, String> {
    match target {
        HubTarget::DirectFile { url, filename } => {
            let is_vision = crate::script::is_vision_projector_file(Path::new(filename));
            let shard_group = crate::ui::parse_gguf_shard_parts(filename).map(|(p, i, t, _, _)| (p, i, t));
            Ok(vec![HubFileEntry {
                path: filename.clone(),
                name: filename.clone(),
                size: 0,
                url: url.clone(),
                is_vision,
                shard_group,
                sha256: None,
            }])
        }
        HubTarget::Repo {
            source,
            repo_id,
            revision,
            ..
        } => {
            let hf_rev = revision.as_deref().unwrap_or("main");
            let ms_rev = revision.as_deref().unwrap_or("master");
            let api_url = match source {
                HubSource::HuggingFace | HubSource::HfMirror => format!(
                    "https://{}/api/models/{}/tree/{}?recursive=true",
                    source.host(),
                    repo_id,
                    encode_url_path(hf_rev)
                ),
                HubSource::ModelScope => format!(
                    "https://www.modelscope.cn/api/v1/models/{}/repo/files?Revision={}&Recursive=True",
                    repo_id,
                    encode_url_path(ms_rev)
                ),
            };
            let mut cmd = crate::proc::hidden(crate::proc::sys_tool("curl"));
            cmd.args([
                "-fsSL",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "15",
                "--max-time",
                "30",
            ]);
            if let Some(p) = sanitize_proxy_env(proxy) {
                cmd.env_remove("ALL_PROXY")
                    .env_remove("all_proxy")
                    .env_remove("NO_PROXY")
                    .env_remove("no_proxy")
                    .env("HTTPS_PROXY", &p)
                    .env("https_proxy", &p)
                    .env("HTTP_PROXY", &p)
                    .env("http_proxy", &p);
            } else {
                cmd.env_remove("ALL_PROXY")
                    .env_remove("all_proxy")
                    .env_remove("NO_PROXY")
                    .env_remove("no_proxy")
                    .env_remove("HTTPS_PROXY")
                    .env_remove("https_proxy")
                    .env_remove("HTTP_PROXY")
                    .env_remove("http_proxy");
            }
            let auth_cfg = if should_send_hf_token(&api_url) {
                build_curl_auth_config(hf_token)
            } else {
                None
            };
            if auth_cfg.is_some() {
                cmd.args(["--config", "-"]);
            }
            cmd.args(["--", &api_url]);
            let (ok, out) = crate::system::run_cmd_timeout_stdin(
                cmd,
                std::time::Duration::from_secs(35),
                true,
                auth_cfg.as_deref().map(str::as_bytes),
            );
            if !ok {
                let detail = out.trim();
                return Err(if detail.is_empty() {
                    crate::i18n::t("获取仓库文件列表超时或失败，请检查仓库名与网络/代理设置").to_string()
                } else {
                    crate::tf!("获取仓库文件列表失败：{}", detail)
                });
            }
            let list = match source {
                HubSource::HuggingFace | HubSource::HfMirror => {
                    parse_hf_tree_json(&out, source.host(), repo_id, hf_rev)?
                }
                HubSource::ModelScope => parse_ms_files_json(&out, repo_id, ms_rev)?,
            };
            if list.is_empty() {
                return Err(crate::i18n::t("该仓库下未找到 .gguf 或 .strata 模型文件").to_string());
            }
            Ok(list)
        }
    }
}

/// 判断文件列表中适合作为「主模型入口」的文件（过滤分片 GGUF 的后续分片与视觉文件）。
pub(crate) fn visible_model_files(files: &[HubFileEntry]) -> Vec<&HubFileEntry> {
    files
        .iter()
        .filter(|f| {
            !f.is_vision && !f.shard_group.as_ref().is_some_and(|(_, idx, _)| *idx > 1)
        })
        .collect()
}

/// 判断文件列表中适合作为「视觉投影文件」的文件。
pub(crate) fn visible_vision_files(files: &[HubFileEntry]) -> Vec<&HubFileEntry> {
    files.iter().filter(|f| f.is_vision).collect()
}

/// 根据可选的预选文件路径解析初始选中的 `(主模型路径, 视觉文件路径)`：
/// - 若预选文件是视觉投影文件，填入视觉槽位，主模型槽位仍取首个可见主模型；
/// - 若预选文件是分片 GGUF 的后续分片（idx > 1），归一化到同目录同前缀的首个可见分片（idx == 1）。
pub(crate) fn resolve_hub_preselect(
    files: &[HubFileEntry],
    preselect_file: Option<&str>,
) -> (String, String) {
    let default_model = visible_model_files(files)
        .first()
        .map(|f| f.path.clone())
        .unwrap_or_default();
    let default_vision = visible_vision_files(files)
        .first()
        .map(|f| f.path.clone())
        .unwrap_or_default();
    let Some(entry) = preselect_file.and_then(|pf| {
        files
            .iter()
            .find(|f| f.path == pf)
            .or_else(|| files.iter().find(|f| f.path.eq_ignore_ascii_case(pf)))
    }) else {
        return (default_model, default_vision);
    };
    if entry.is_vision {
        return (default_model, entry.path.clone());
    }
    if let Some((ref prefix, idx, total)) = entry.shard_group {
        if idx > 1 {
            let entry_dir = Path::new(&entry.path).parent();
            if let Some(first_shard) = visible_model_files(files).into_iter().find(|f| {
                Path::new(&f.path).parent() == entry_dir
                    && f.shard_group.as_ref().is_some_and(|(p, i, t)| {
                        p.eq_ignore_ascii_case(prefix) && *i == 1 && *t == total
                    })
            }) {
                return (first_shard.path.clone(), default_vision);
            }
        }
    }
    (entry.path.clone(), default_vision)
}

/// 计算某个主模型条目关联的整组大小（若为分片 GGUF，则累加同前缀全部分片大小）。
pub(crate) fn grouped_model_size(files: &[HubFileEntry], entry: &HubFileEntry) -> u64 {
    if let Some((ref prefix, _, total)) = entry.shard_group {
        let entry_dir = std::path::Path::new(&entry.path).parent();
        let sum: u64 = files
            .iter()
            .filter(|f| {
                std::path::Path::new(&f.path).parent() == entry_dir
                    && f.shard_group
                        .as_ref()
                        .is_some_and(|(p, _, t)| p.eq_ignore_ascii_case(prefix) && *t == total)
            })
            .fold(0u64, |acc, f| acc.saturating_add(f.size));
        if sum > 0 {
            return sum;
        }
    }
    entry.size
}

/// 根据所选主模型（自动展开分片 GGUF 的全部 `00001..=N` 分片）与可选视觉文件生成下载队列。
pub(crate) fn expand_download_queue(
    files: &[HubFileEntry],
    selected_model_path: &str,
    selected_vision_path: Option<&str>,
) -> Vec<HubFileEntry> {
    let mut queue: Vec<HubFileEntry> = Vec::new();
    if let Some(primary) = files.iter().find(|f| f.path == selected_model_path) {
        if let Some((ref prefix, _, total)) = primary.shard_group {
            let primary_dir = std::path::Path::new(&primary.path).parent();
            let mut shards: Vec<HubFileEntry> = files
                .iter()
                .filter(|f| {
                    std::path::Path::new(&f.path).parent() == primary_dir
                        && f.shard_group
                            .as_ref()
                            .is_some_and(|(p, _, t)| p.eq_ignore_ascii_case(prefix) && *t == total)
                })
                .cloned()
                .collect();
            shards.sort_by_key(|f| f.shard_group.as_ref().map(|x| x.1).unwrap_or(0));
            queue.extend(shards);
        } else {
            queue.push(primary.clone());
        }
    }
    if let Some(vp) = selected_vision_path {
        if let Some(vis) = files.iter().find(|f| f.path == vp) {
            if !queue.iter().any(|x| x.path == vis.path) {
                queue.push(vis.clone());
            }
        }
    }
    queue
}

/// 判断文件名是否为下载器或 Strata 准备阶段残留的未完成临时文件。
fn is_temp_download_file(low: &str) -> bool {
    low.ends_with(".gguf.part")
        || low.ends_with(".strata.part")
        || low.ends_with(".gguf.download")
        || low.ends_with(".strata.download")
        || low.ends_with(".bin.download")
}

/// 扫描指定目录下残留的 `.part` 与 Strata `.download` 断点临时文件（最多 4 层，按路径去重）。
pub(crate) fn scan_part_files(dirs: &[PathBuf]) -> Vec<(PathBuf, u64)> {
    fn walk(dir: &Path, depth: usize, seen: &mut std::collections::HashSet<PathBuf>, out: &mut Vec<(PathBuf, u64)>) {
        if depth > 4 || !dir.is_dir() {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !name.starts_with('.')
                    && !name.eq_ignore_ascii_case("node_modules")
                    && !name.eq_ignore_ascii_case("__pycache__")
                    && !name.eq_ignore_ascii_case("target")
                {
                    walk(&p, depth + 1, seen, out);
                }
            } else if ft.is_file() {
                let low = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if is_temp_download_file(&low) && seen.insert(p.clone()) {
                    let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    out.push((p, sz));
                }
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for d in dirs {
        let canon = std::fs::canonicalize(d).unwrap_or_else(|_| d.clone());
        walk(&canon, 0, &mut seen, &mut out);
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// 删除指定的 `.part` 断点文件，返回 `(成功删除数, 释放字节数)`。
pub(crate) fn remove_part_files(paths: &[PathBuf]) -> (usize, u64) {
    let mut count = 0usize;
    let mut freed = 0u64;
    for p in paths {
        let Ok(meta) = std::fs::symlink_metadata(p) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let sz = meta.len();
        if std::fs::remove_file(p).is_ok() {
            count += 1;
            freed = freed.saturating_add(sz);
        }
    }
    (count, freed)
}

fn has_gguf_magic(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"GGUF"
}

/// 判断文件头部是否明显是代理/认证网关返回的 HTML/XML 错误页（用于拦截 `.strata` 误下错误页）。
fn looks_like_html_error_page(path: &Path) -> bool {
    use std::io::Read;
    let mut buf = [0u8; 64];
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    let s = String::from_utf8_lossy(&buf[..n]);
    let trimmed = s.trim_start_matches('\u{FEFF}').trim_start().to_ascii_lowercase();
    trimmed.starts_with("<!doctype html")
        || trimmed.starts_with("<html")
        || trimmed.starts_with("<head")
        || trimmed.starts_with("<body")
        || trimmed.starts_with("<?xml")
}

fn has_valid_model_magic(path: &Path, is_gguf: bool, is_strata: bool) -> bool {
    if is_gguf {
        has_gguf_magic(path)
    } else if is_strata {
        !looks_like_html_error_page(path)
    } else {
        true
    }
}

/// 续传 GGUF / Strata `.part` 前快速检查前 4 字节魔数：若已写入 ≥4 字节却不是有效魔数（例如代理/认证返回的 HTML 错误页），立即清理避免续传整包后才报错。
fn discard_corrupt_model_part(part: &Path, is_gguf: bool, is_strata: bool) -> bool {
    if !is_gguf && !is_strata {
        return false;
    }
    let Ok(meta) = std::fs::metadata(part) else {
        return false;
    };
    if meta.is_file() && meta.len() >= 4 && !has_valid_model_magic(part, is_gguf, is_strata) {
        let _ = std::fs::remove_file(part);
        return true;
    }
    false
}

#[cfg(test)]
fn discard_corrupt_gguf_part(part: &Path) -> bool {
    discard_corrupt_model_part(part, true, false)
}

/// 判断首次 `curl -C -` 失败是否属于服务端/代理不支持 Range（HTTP 416 / curl 退出码 33），
/// 满足时应清理可能残留的 `.part` 并关闭 `-C -` 重试（即使 curl 在创建 `.part` 前就因 416/33 退出）。
pub(crate) fn is_curl_range_retryable(attempt: u8, exit_code: Option<i32>, stderr: &str) -> bool {
    if attempt != 0 {
        return false;
    }
    let low = stderr.to_ascii_lowercase();
    exit_code == Some(33)
        || low.contains("returned error: 416")
        || low.contains("http/1.1 416")
        || low.contains("http/2 416")
        || low.contains("http/3 416")
        || low.contains("status 416")
        || low.contains("range not satisfiable")
        || low.contains("(33)")
        || low.contains("byte range")
}

fn reject_symlink(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            Err(crate::tf!("拒绝操作符号链接路径：{}", path.display()))
        }
        _ => Ok(()),
    }
}

/// 使用系统 `curl -C -` 断点续传下载单个文件到 `dest`（临时写入 `.part`，完成后校验大小/魔数/SHA-256 再原子改名）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn download_file_resumable(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: Option<&str>,
    completed_before: u64,
    proxy: &str,
    hf_token: &str,
    cancel: &AtomicBool,
    progress: &Arc<Mutex<HubDownloadProgress>>,
    ctx: Option<&eframe::egui::Context>,
) -> Result<PathBuf, String> {
    if cancel.load(Ordering::SeqCst) {
        return Err(crate::i18n::t("已取消下载（已保留 .part 断点文件）").to_string());
    }
    let url = url.trim();
    let url_authority = url
        .get(8..)
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .unwrap_or("");
    let url_host = url_authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(url_authority);
    if !url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
        || url_host.is_empty()
        || url_host.starts_with(':')
    {
        return Err(crate::i18n::t("仅支持 HTTPS 下载链接").to_string());
    }
    let mut part_os = dest.as_os_str().to_os_string();
    part_os.push(".part");
    let part = PathBuf::from(part_os);
    reject_symlink(dest)?;
    reject_symlink(&part)?;
    let is_gguf = dest
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gguf"));
    let is_strata = dest
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("strata"));
    if dest.is_file() {
        let cur_sz = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        let has_digest = expected_sha256.is_some_and(|s| !s.trim().is_empty());
        // 拒绝复用 0 字节文件；未知预期大小（如 DirectFile）且无 SHA-256 时不盲目复用旧文件
        let can_reuse = cur_sz > 0
            && ((expected_size > 0 && cur_sz == expected_size)
                || (expected_size == 0 && has_digest));
        if can_reuse {
            // 校验已有文件的模型魔数（GGUF / STRA）与上游 SHA256，不匹配则删除坏文件继续重下，避免放过同大小损坏文件
            let mut reuse_ok = has_valid_model_magic(dest, is_gguf, is_strata);
            if reuse_ok {
                if let Some(digest) = expected_sha256.filter(|s| !s.trim().is_empty()) {
                    match crate::update::verify_file_sha256(dest, digest) {
                        Ok(true) => {}
                        Ok(false) => {
                            // 未知预期大小且系统无法完成 SHA-256 校验时不得盲目复用旧文件
                            if expected_size == 0 {
                                reuse_ok = false;
                            }
                        }
                        Err(_) => reuse_ok = false,
                    }
                }
            }
            if !reuse_ok {
                let _ = std::fs::remove_file(dest);
            } else {
                let _ = std::fs::remove_file(&part);
                {
                    let mut g = progress.lock().unwrap_or_else(|e| e.into_inner());
                    g.current_done = cur_sz;
                    g.total_done = completed_before.saturating_add(cur_sz);
                }
                return Ok(dest.to_path_buf());
            }
        }
    }
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| crate::tf!("创建模型下载目录失败：{}", e))?;
    }
    // 若旧断点文件不小于预期大小：等于 → 上次下载字节已写满但未来得及改名（进程被杀/断电），
    // 校验魔数与 SHA256 通过后清理旧 dest 并补改名（防止 Windows rename 报 AlreadyExists 后落入 curl 416）；
    // 校验失败或大于预期大小 → 清理损坏的 .part 重下。
    if expected_size > 0 && part.is_file() {
        let part_sz = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if part_sz == expected_size {
            let mut part_ok = has_valid_model_magic(&part, is_gguf, is_strata);
            if part_ok {
                if let Some(digest) = expected_sha256.filter(|s| !s.trim().is_empty()) {
                    if crate::update::verify_file_sha256(&part, digest).is_err() {
                        part_ok = false;
                    }
                }
            }
            if part_ok {
                if dest.exists() {
                    let _ = std::fs::remove_file(dest);
                }
                std::fs::rename(&part, dest)
                    .map_err(|e| crate::tf!("保存下载文件失败：{}", e))?;
                {
                    let mut g = progress.lock().unwrap_or_else(|e| e.into_inner());
                    g.current_done = part_sz;
                    g.total_done = completed_before.saturating_add(part_sz);
                }
                return Ok(dest.to_path_buf());
            } else {
                let _ = std::fs::remove_file(&part);
            }
        } else if part_sz > expected_size {
            let _ = std::fs::remove_file(&part);
        }
    } else if expected_size == 0 && part.is_file() {
        if let Some(digest) = expected_sha256.filter(|s| !s.trim().is_empty()) {
            let part_sz = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            if part_sz > 0
                && has_valid_model_magic(&part, is_gguf, is_strata)
                && matches!(crate::update::verify_file_sha256(&part, digest), Ok(true))
            {
                if dest.exists() {
                    let _ = std::fs::remove_file(dest);
                }
                std::fs::rename(&part, dest)
                    .map_err(|e| crate::tf!("保存下载文件失败：{}", e))?;
                {
                    let mut g = progress.lock().unwrap_or_else(|e| e.into_inner());
                    g.current_done = part_sz;
                    g.total_done = completed_before.saturating_add(part_sz);
                }
                return Ok(dest.to_path_buf());
            }
        }
    }
    discard_corrupt_model_part(&part, is_gguf, is_strata);
    let auth_cfg = if should_send_hf_token(url) {
        build_curl_auth_config(hf_token)
    } else {
        None
    };

    for attempt in 0..2u8 {
        if cancel.load(Ordering::SeqCst) {
            return Err(crate::i18n::t("已取消下载（已保留 .part 断点文件）").to_string());
        }
        let mut cmd = crate::proc::hidden(crate::proc::sys_tool("curl"));
        if attempt == 0 {
            cmd.args([
                "-fsSL",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "-C",
                "-",
                "--connect-timeout",
                "15",
                "--speed-limit",
                "1024",
                "--speed-time",
                "60",
                "--retry",
                "3",
                "--retry-delay",
                "2",
            ]);
        } else {
            cmd.args([
                "-fsSL",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "15",
                "--speed-limit",
                "1024",
                "--speed-time",
                "60",
                "--retry",
                "3",
                "--retry-delay",
                "2",
            ]);
        }
        if auth_cfg.is_some() {
            cmd.args(["--config", "-"]);
        }
        cmd.arg("-o").arg(&part).args(["--", url]);
        if let Some(p) = sanitize_proxy_env(proxy) {
            cmd.env_remove("ALL_PROXY")
                .env_remove("all_proxy")
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .env("HTTPS_PROXY", &p)
                .env("https_proxy", &p)
                .env("HTTP_PROXY", &p)
                .env("http_proxy", &p);
        } else {
            cmd.env_remove("ALL_PROXY")
                .env_remove("all_proxy")
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .env_remove("HTTPS_PROXY")
                .env_remove("https_proxy")
                .env_remove("HTTP_PROXY")
                .env_remove("http_proxy");
        }
        if auth_cfg.is_some() {
            cmd.stdin(std::process::Stdio::piped());
        } else {
            cmd.stdin(std::process::Stdio::null());
        }
        cmd.stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| crate::tf!("启动 curl 下载失败：{}", e))?;
        if let Some(ref cfg_txt) = auth_cfg {
            if let Some(mut sin) = child.stdin.take() {
                use std::io::Write;
                let _ = sin.write_all(cfg_txt.as_bytes());
            }
        }
        // 独立线程持续排空 stderr（截断至 16 KB），防止代理/TLS 重试日志写满系统管道缓冲导致 curl 死锁
        let stderr_handle = child.stderr.take().map(|mut se| {
            std::thread::spawn(move || {
                use std::io::Read;
                let mut acc: Vec<u8> = Vec::new();
                let mut buf = [0u8; 2048];
                loop {
                    match se.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if acc.len() < 16_384 {
                                let take = (16_384 - acc.len()).min(n);
                                acc.extend_from_slice(&buf[..take]);
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                String::from_utf8_lossy(&acc).into_owned()
            })
        });

        let mut last_sample_at = std::time::Instant::now();
        let mut last_sample_bytes = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let mut ema_bps: f64 = 0.0;
        let mut retry_from_zero = false;

        loop {
            if cancel.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(crate::i18n::t("已取消下载（已保留 .part 断点文件）").to_string());
            }
            let done_bytes = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            let now = std::time::Instant::now();
            let dt = now.duration_since(last_sample_at).as_secs_f64();
            if dt >= 0.5 {
                let delta = done_bytes.saturating_sub(last_sample_bytes) as f64;
                let inst = delta / dt;
                ema_bps = if ema_bps <= 0.0 { inst } else { ema_bps * 0.65 + inst * 0.35 };
                last_sample_at = now;
                last_sample_bytes = done_bytes;
            }
            let speed_bps = ema_bps.max(0.0) as u64;
            {
                let mut g = progress.lock().unwrap_or_else(|e| e.into_inner());
                g.current_done = done_bytes;
                g.total_done = completed_before.saturating_add(done_bytes);
                g.speed_bps = speed_bps;
                let rem = if g.total_all > 0 {
                    g.total_all.saturating_sub(g.total_done)
                } else {
                    expected_size.saturating_sub(done_bytes)
                };
                g.eta_secs = if speed_bps >= 1024 && rem > 0 {
                    Some(rem / speed_bps)
                } else {
                    None
                };
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    let err_buf = stderr_handle
                        .and_then(|h| h.join().ok())
                        .unwrap_or_default();
                    if !status.success() {
                        let detail = err_buf.trim();
                        if is_curl_range_retryable(attempt, status.code(), detail) {
                            let _ = std::fs::remove_file(&part);
                            {
                                let mut g = progress.lock().unwrap_or_else(|e| e.into_inner());
                                g.current_done = 0;
                                g.total_done = completed_before;
                                g.speed_bps = 0;
                                g.eta_secs = None;
                            }
                            retry_from_zero = true;
                            break;
                        }
                        let code_s = status
                            .code()
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "?".to_string());
                        return Err(if detail.is_empty() {
                            crate::tf!("下载失败（curl 退出码 {}）", code_s)
                        } else {
                            crate::tf!("下载失败：{}", detail)
                        });
                    }
                    break;
                }
                Ok(None) => {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err(crate::tf!("等待下载进程失败：{}", e));
                }
            }
        }
        if !retry_from_zero {
            break;
        }
    }

    let got_sz = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if got_sz == 0 {
        let _ = std::fs::remove_file(&part);
        return Err(crate::i18n::t("下载的文件为空").to_string());
    }
    if expected_size > 0 && got_sz < expected_size {
        return Err(crate::tf!(
            "下载未完成（已下载 {} / {} B，可再次点击下载断点续传）",
            got_sz,
            expected_size
        ));
    }
    if expected_size > 0 && got_sz > expected_size {
        let _ = std::fs::remove_file(&part);
        return Err(crate::tf!(
            "下载文件大小异常（预期 {} B，实际 {} B，已清理损坏的断点文件，请重新下载）",
            expected_size,
            got_sz
        ));
    }
    // 对 .gguf / .strata 快速校验前 4 字节魔数，拦截代理/网关返回的 HTML 错误页
    if !has_valid_model_magic(&part, is_gguf, is_strata) {
        let _ = std::fs::remove_file(&part);
        let msg = if is_strata {
            crate::i18n::t("下载的文件不是有效的 Strata 格式（可能被代理或认证页拦截）")
        } else {
            crate::i18n::t("下载的文件不是有效的 GGUF 格式（可能被代理或认证页拦截）")
        };
        return Err(msg.to_string());
    }
    if let Some(digest) = expected_sha256.filter(|s| !s.trim().is_empty()) {
        // Ok(false)=系统缺哈希工具已跳过校验：模型下载已有大小+GGUF 魔数兜底，维持放行
        if let Err(e) = crate::update::verify_file_sha256(&part, digest) {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    }
    reject_symlink(&part)?;
    reject_symlink(dest)?;
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&part, dest)
        .map_err(|e| crate::tf!("保存下载文件失败：{}", e))?;
    {
        let mut g = progress.lock().unwrap_or_else(|e| e.into_inner());
        g.current_done = got_sz;
        g.total_done = completed_before.saturating_add(got_sz);
    }
    Ok(dest.to_path_buf())
}

#[cfg(test)]
mod hub_tests {
    use super::*;

    #[test]
    fn test_parse_hub_input_variants() {
        assert_eq!(
            parse_hub_input("Qwen/Qwen2.5-7B-Instruct-GGUF", false, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::HuggingFace,
                repo_id: "Qwen/Qwen2.5-7B-Instruct-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );
        assert_eq!(
            parse_hub_input("Qwen/Qwen2.5-7B-Instruct-GGUF", true, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::HfMirror,
                repo_id: "Qwen/Qwen2.5-7B-Instruct-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );
        assert_eq!(
            parse_hub_input("MS:Qwen/Qwen2.5-7B-Instruct-GGUF", true, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::ModelScope,
                repo_id: "Qwen/Qwen2.5-7B-Instruct-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );
        assert_eq!(
            parse_hub_input("HF:unsloth/Qwen3-8B-GGUF", false, HubSource::ModelScope).unwrap(),
            HubTarget::Repo {
                source: HubSource::HuggingFace,
                repo_id: "unsloth/Qwen3-8B-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );
        assert_eq!(
            parse_hub_input(
                "https://huggingface.co/unsloth/Qwen3-8B-GGUF/blob/main/Qwen3-8B-Q4_K_M.gguf",
                false,
                HubSource::HuggingFace,
            )
            .unwrap(),
            HubTarget::Repo {
                source: HubSource::HuggingFace,
                repo_id: "unsloth/Qwen3-8B-GGUF".into(),
                revision: Some("main".into()),
                preselect_file: Some("Qwen3-8B-Q4_K_M.gguf".into()),
            }
        );
        assert_eq!(
            parse_hub_input(
                "https://www.modelscope.cn/models/Qwen/Qwen2.5-VL-7B-Instruct-GGUF/files",
                false,
                HubSource::HuggingFace,
            )
            .unwrap(),
            HubTarget::Repo {
                source: HubSource::ModelScope,
                repo_id: "Qwen/Qwen2.5-VL-7B-Instruct-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );
        assert_eq!(
            parse_hub_input("https://hf.co/unsloth/Qwen3-8B-GGUF", false, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::HuggingFace,
                repo_id: "unsloth/Qwen3-8B-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );
        assert!(parse_hub_input("http://huggingface.co/a/b", false, HubSource::HuggingFace).is_err());
        assert!(parse_hub_input("https://evil.gguf", false, HubSource::HuggingFace).is_err());
        assert!(parse_hub_input("https:///model.gguf", false, HubSource::HuggingFace).is_err());
        assert!(parse_hub_input("https://cdn.invalid/a b.gguf", false, HubSource::HuggingFace).is_err());
    }

    #[test]
    fn test_parse_hf_and_ms_json_and_shard_expand() {
        let hf_json = r#"[
            {"type":"file","path":"README.md","size":100},
            {"type":"file","path":"Big-00001-of-00002.gguf","lfs":{"size":1000}},
            {"type":"file","path":"Big-00002-of-00002.gguf","lfs":{"size":2000}},
            {"type":"file","path":"mmproj-F16.gguf","lfs":{"size":500}}
        ]"#;
        let files = parse_hf_tree_json(hf_json, "huggingface.co", "org/big", "dev").unwrap();
        assert_eq!(files.len(), 3);
        assert!(files[0].url.contains("/resolve/dev/"));
        let vis = visible_vision_files(&files);
        assert_eq!(vis.len(), 1);
        assert_eq!(vis[0].name, "mmproj-F16.gguf");
        let models = visible_model_files(&files);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "Big-00001-of-00002.gguf");
        assert_eq!(grouped_model_size(&files, models[0]), 3000);

        let q = expand_download_queue(&files, "Big-00001-of-00002.gguf", Some("mmproj-F16.gguf"));
        assert_eq!(q.len(), 3);
        assert_eq!(q[0].name, "Big-00001-of-00002.gguf");
        assert_eq!(q[1].name, "Big-00002-of-00002.gguf");
        assert_eq!(q[2].name, "mmproj-F16.gguf");

        let ms_json = r#"{"Data":{"Files":[
            {"Type":"blob","Path":"/Inkling-2.strata","Size":4096},
            {"Type":"blob","Path":"Inkling-2-vision.strata","Size":512}
        ]}}"#;
        let ms_files = parse_ms_files_json(ms_json, "org/inkling", "v1.2").unwrap();
        assert_eq!(ms_files.len(), 2);
        assert_eq!(ms_files[0].path, "Inkling-2-vision.strata");
        assert_eq!(ms_files[1].path, "Inkling-2.strata");
        assert!(ms_files[1].url.ends_with("/resolve/v1.2/Inkling-2.strata"));
        assert!(!ms_files[1].url.contains("/resolve/v1.2//"));
        assert_eq!(visible_model_files(&ms_files).len(), 1);
        assert_eq!(visible_vision_files(&ms_files).len(), 1);

        let hf_slash = r#"[{"type":"file","path":"/sub/model.gguf","lfs":{"size":100}},{"type":"file","path":"..\\evil.gguf","lfs":{"size":100}},{"type":"file","path":"bad:dir/model.gguf","lfs":{"size":100}},{"type":"file","path":"CON/model.gguf","lfs":{"size":100}}]"#;
        let hf_slash_files = parse_hf_tree_json(hf_slash, "huggingface.co", "org/m", "main").unwrap();
        assert_eq!(hf_slash_files.len(), 1);
        assert_eq!(hf_slash_files[0].path, "sub/model.gguf");
        assert!(hf_slash_files[0].url.ends_with("/resolve/main/sub/model.gguf"));
    }

    #[test]
    fn test_part_files_scan_and_remove() {
        let base = std::env::temp_dir().join(format!("ai-launcher-part-test-{}", std::process::id()));
        let sub = base.join("sub");
        let strata_prep = base.join("qwen4").join("prepared").join("GSQ-RCO-IQ3_XXS");
        if std::fs::create_dir_all(&sub).is_err() || std::fs::create_dir_all(&strata_prep).is_err() {
            return;
        }
        let p1 = base.join("a.gguf.part");
        let p2 = sub.join("b.strata.part");
        let p3 = strata_prep.join("trunk40.gguf.download");
        let p4 = strata_prep.join("experts.bin.download");
        let keep = base.join("c.gguf");
        let _ = std::fs::write(&p1, vec![0u8; 1024]);
        let _ = std::fs::write(&p2, vec![0u8; 2048]);
        let _ = std::fs::write(&p3, vec![0u8; 4096]);
        let _ = std::fs::write(&p4, vec![0u8; 512]);
        let _ = std::fs::write(&keep, b"GGUF");

        let found = scan_part_files(&[base.clone(), sub.clone()]);
        assert_eq!(found.len(), 4);
        let paths: Vec<PathBuf> = found.into_iter().map(|(p, _)| p).collect();
        let (cnt, freed) = remove_part_files(&paths);
        assert_eq!(cnt, 4);
        assert_eq!(freed, 7680);
        assert!(!p1.exists());
        assert!(!p2.exists());
        assert!(!p3.exists());
        assert!(!p4.exists());
        assert!(keep.exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_percent_decode_safe_subdir_and_sha256_parse() {
        assert_eq!(percent_decode("Qwen%203.5%2BInstruct.gguf"), "Qwen 3.5+Instruct.gguf");
        assert_eq!(percent_decode("plain-model_Q4_K_M.gguf"), "plain-model_Q4_K_M.gguf");
        assert_eq!(percent_decode("bad%ZZescape"), "bad%ZZescape");

        assert_eq!(safe_repo_subdir("unsloth/Qwen3.5-35B-A3B-GGUF"), "unsloth--Qwen3.5-35B-A3B-GGUF");
        assert_ne!(safe_repo_subdir("orgA/X-GGUF"), safe_repo_subdir("orgB/X-GGUF"));
        assert_eq!(safe_repo_subdir("org/bad:name*repo?"), "org--bad-name-repo");
        assert_eq!(safe_repo_subdir("///..."), "hub-model");
        assert_eq!(safe_repo_subdir("CON"), "repo-CON");

        let digest = "a".repeat(64);
        let hf_json = format!(
            r#"[{{"type":"file","path":"m.gguf","lfs":{{"size":123,"oid":"{}"}}}}]"#,
            digest
        );
        let hf_files = parse_hf_tree_json(&hf_json, "huggingface.co", "org/m", "main").unwrap();
        assert_eq!(hf_files[0].sha256.as_deref(), Some(digest.as_str()));

        let ms_json = format!(
            r#"{{"Data":{{"Files":[{{"Type":"blob","Path":"m.strata","Size":456,"Sha256":"{}"}}]}}}}"#,
            digest.to_uppercase()
        );
        let ms_files = parse_ms_files_json(&ms_json, "org/m", "master").unwrap();
        assert_eq!(ms_files[0].sha256.as_deref(), Some(digest.as_str()));
    }

    #[test]
    fn test_download_file_resumable_honors_pre_cancelled_flag() {
        let cancel = AtomicBool::new(true);
        let prog = Arc::new(Mutex::new(HubDownloadProgress::default()));
        let dest = std::env::temp_dir().join("ai-launcher-pre-cancel.gguf");
        let err = download_file_resumable(
            "https://example.invalid/m.gguf",
            &dest,
            100,
            None,
            0,
            "",
            "",
            &cancel,
            &prog,
            None,
        )
        .unwrap_err();
        assert!(err.contains("取消"));
    }

    #[test]
    fn test_download_file_resumable_reuse_cleans_stale_part() {
        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dest = std::env::temp_dir().join(format!(
            "ai-launcher-reuse-clean-{}-{}.gguf",
            std::process::id(),
            tag
        ));
        let mut part_os = dest.as_os_str().to_os_string();
    part_os.push(".part");
    let part = PathBuf::from(part_os);
        let bytes = b"GGUF\x03\x00\x00\x00payload";
        std::fs::write(&dest, bytes).unwrap();
        std::fs::write(&part, b"stale-part").unwrap();

        let cancel = AtomicBool::new(false);
        let prog = Arc::new(Mutex::new(HubDownloadProgress::default()));
        let out = download_file_resumable(
            "https://example.invalid/m.gguf",
            &dest,
            bytes.len() as u64,
            None,
            0,
            "",
            "",
            &cancel,
            &prog,
            None,
        )
        .expect("valid cached gguf should be reused");
        assert_eq!(out, dest);
        assert!(!part.exists(), "stale .part should be removed when reusing dest");

        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn test_parse_hub_input_preserves_query_trailing_slash() {
        let url = "https://cdn.invalid/files/model.gguf?sig=abc/";
        assert_eq!(
            parse_hub_input(url, false, HubSource::HuggingFace).unwrap(),
            HubTarget::DirectFile {
                url: url.into(),
                filename: "model.gguf".into(),
            }
        );
    }

    #[test]
    fn test_resolve_hub_preselect_handles_vision_and_secondary_shard() {
        let hf_json = r#"[
            {"type":"file","path":"Big-00001-of-00002.gguf","lfs":{"size":1000}},
            {"type":"file","path":"Big-00002-of-00002.gguf","lfs":{"size":2000}},
            {"type":"file","path":"mmproj-F16.gguf","lfs":{"size":500}},
            {"type":"file","path":"mmproj-BF16.gguf","lfs":{"size":600}}
        ]"#;
        let files = parse_hf_tree_json(hf_json, "huggingface.co", "org/big", "main").unwrap();

        // 预选视觉文件时应落到视觉槽位，而非主模型槽位
        let (m, v) = resolve_hub_preselect(&files, Some("mmproj-F16.gguf"));
        assert_eq!(m, "Big-00001-of-00002.gguf");
        assert_eq!(v, "mmproj-F16.gguf");

        // 预选后续分片时应归一化到可见的首个分片（00001）
        let (m2, v2) = resolve_hub_preselect(&files, Some("Big-00002-of-00002.gguf"));
        assert_eq!(m2, "Big-00001-of-00002.gguf");
        assert_eq!(v2, "mmproj-BF16.gguf");

        // 仅含视觉文件（如直链下载 mmproj）时主模型槽位为空，视觉槽位选中该文件
        let only_vis = vec![files.iter().find(|f| f.path == "mmproj-F16.gguf").unwrap().clone()];
        let (m3, v3) = resolve_hub_preselect(&only_vis, Some("mmproj-F16.gguf"));
        assert!(m3.is_empty());
        assert_eq!(v3, "mmproj-F16.gguf");
    }

    #[test]
    fn test_modelscope_file_view_url_and_case_insensitive_shards() {
        let ms_url = format!(
            "https://{}/models/Qwen/Qwen3-8B-GGUF/file/view/master/sub/Qwen3%20Q4.gguf",
            HubSource::ModelScope.host()
        );
        assert_eq!(
            parse_hub_input(&ms_url, false, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::ModelScope,
                repo_id: "Qwen/Qwen3-8B-GGUF".into(),
                revision: Some("master".into()),
                preselect_file: Some("sub/Qwen3 Q4.gguf".into()),
            }
        );

        let ms_json = r#"{"Data":{"Files":[
            {"Type":"Tree","Path":"folder.gguf","Size":0},
            {"Type":"blob","Path":"Big-00001-of-00002.gguf","Size":1000},
            {"Type":"blob","Path":"big-00002-of-00002.gguf","Size":2000}
        ]}}"#;
        let files = parse_ms_files_json(ms_json, "org/big", "master").unwrap();
        assert_eq!(files.len(), 2, "大写 Tree 目录项应被过滤");
        let models = visible_model_files(&files);
        assert_eq!(models.len(), 1);
        assert_eq!(grouped_model_size(&files, models[0]), 3000);
        let q = expand_download_queue(&files, "Big-00001-of-00002.gguf", None);
        assert_eq!(q.len(), 2);
        let (pre_m, _) = resolve_hub_preselect(&files, Some("big-00002-of-00002.gguf"));
        assert_eq!(pre_m, "Big-00001-of-00002.gguf");
    }

    #[test]
    fn test_curl_range_retryable_triggers_without_part_file() {
        assert!(is_curl_range_retryable(0, Some(33), ""));
        assert!(is_curl_range_retryable(
            0,
            Some(22),
            "curl: (22) The requested URL returned error: 416"
        ));
        assert!(is_curl_range_retryable(
            0,
            Some(1),
            "HTTP server doesn't seem to support byte ranges"
        ));
        assert!(!is_curl_range_retryable(1, Some(33), "416"));
        assert!(!is_curl_range_retryable(0, Some(22), "404 Not Found"));
    }

    #[test]
    fn test_discard_corrupt_gguf_part_removes_html_and_keeps_valid() {
        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir().join(format!("ai-launcher-hub-part-{}-{}", std::process::id(), tag));
        let _ = std::fs::create_dir_all(&base);
        let html_part = base.join("bad.gguf.part");
        let good_part = base.join("good.gguf.part");
        let tiny_part = base.join("tiny.gguf.part");
        std::fs::write(&html_part, b"<html>403</html>").unwrap();
        std::fs::write(&good_part, b"GGUF\x03\x00\x00\x00").unwrap();
        std::fs::write(&tiny_part, b"GG").unwrap();

        assert!(discard_corrupt_gguf_part(&html_part));
        assert!(!html_part.exists());
        assert!(!discard_corrupt_gguf_part(&good_part));
        assert!(good_part.exists());
        assert!(!discard_corrupt_gguf_part(&tiny_part));
        assert!(tiny_part.exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_www_hf_hosts_and_prefixed_sha256_digests() {
        let hf_url = format!("https://www.{}/unsloth/Qwen3-8B-GGUF", HubSource::HuggingFace.host());
        assert_eq!(
            parse_hub_input(&hf_url, false, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::HuggingFace,
                repo_id: "unsloth/Qwen3-8B-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );
        let mirror_url = format!("https://www.{}/unsloth/Qwen3-8B-GGUF", HubSource::HfMirror.host());
        assert_eq!(
            parse_hub_input(&mirror_url, false, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::HfMirror,
                repo_id: "unsloth/Qwen3-8B-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );
        let hex = "b".repeat(64);
        let hf_json = format!(
            r#"[{{"type":"file","path":"m.gguf","lfs":{{"size":123,"oid":"SHA256:{}"}}}}]"#,
            hex.to_uppercase()
        );
        let hf_files = parse_hf_tree_json(&hf_json, HubSource::HuggingFace.host(), "org/m", "main").unwrap();
        assert_eq!(hf_files[0].sha256.as_deref(), Some(hex.as_str()));

        let ms_json = format!(
            r#"{{"Data":{{"Files":[{{"Type":"blob","Path":"m.strata","Size":456,"Sha256":"sha256:{}"}}]}}}}"#,
            hex
        );
        let ms_files = parse_ms_files_json(&ms_json, "org/m", "master").unwrap();
        assert_eq!(ms_files[0].sha256.as_deref(), Some(hex.as_str()));

        let mk = |auth: &str| format!("https{}:/{}", "", auth);
        assert!(should_send_hf_token(&mk("/huggingface.co/a/b")));
        assert!(should_send_hf_token(&mk("/cdn-lfs.huggingface.co:443/a/b")));
        assert!(!should_send_hf_token(&mk("/.huggingface.co/a/b")));
        assert!(!should_send_hf_token(&mk("/huggingface.co:8443/a/b")));
        assert!(!should_send_hf_token(&mk("/example.invalid/huggingface.co")));
        assert!(!should_send_hf_token(&mk("/huggingface.co@example.invalid/a")));
    }

    #[test]
    fn test_sanitize_proxy_env_and_promote_zero_size_part_with_sha256() {
        assert_eq!(sanitize_proxy_env("  \r\n\0  "), None);
        assert_eq!(
            sanitize_proxy_env(" http://127.0.0.1:7890\r\n\0 "),
            Some("http://127.0.0.1:7890".to_string())
        );

        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dest = std::env::temp_dir().join(format!(
            "ai-launcher-zero-sz-part-{}-{}.strata",
            std::process::id(),
            tag
        ));
        let mut part_os = dest.as_os_str().to_os_string();
    part_os.push(".part");
    let part = PathBuf::from(part_os);
        std::fs::write(&part, b"abc").unwrap();
        // SHA-256("abc")
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let cancel = AtomicBool::new(false);
        let prog = Arc::new(Mutex::new(HubDownloadProgress::default()));
        let out = download_file_resumable(
            "https://example.invalid/m.strata",
            &dest,
            0,
            Some(digest),
            10,
            "",
            "",
            &cancel,
            &prog,
            None,
        )
        .expect("expected_size==0 且 .part 满足 SHA-256 时应直接提升为目标文件");
        assert_eq!(out, dest);
        assert!(!part.exists());
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
        let g = prog.lock().unwrap();
        assert_eq!(g.current_done, 3);
        assert_eq!(g.total_done, 13);
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn test_parse_hub_input_models_prefix_and_reject_empty_host_url() {
        let hf_url = format!("{}://{}/models/unsloth/Qwen4-GGUF", "https", "huggingface.co");
        let parsed = parse_hub_input(&hf_url, false, HubSource::HuggingFace).unwrap();
        assert_eq!(
            parsed,
            HubTarget::Repo {
                source: HubSource::HuggingFace,
                repo_id: "unsloth/Qwen4-GGUF".into(),
                revision: None,
                preselect_file: None,
            }
        );

        let cancel = AtomicBool::new(false);
        let prog = Arc::new(Mutex::new(HubDownloadProgress::default()));
        let dest = std::env::temp_dir().join(format!("ai_launcher_bad_host_{}.gguf", std::process::id()));
        for bad_url in [
            format!("{}://:443/foo.gguf", "https"),
            format!("{}://user@:443/foo.gguf", "https"),
            format!("{}://user@/foo.gguf", "https"),
        ] {
            let err = download_file_resumable(
                &bad_url,
                &dest,
                0,
                None,
                0,
                "",
                "",
                &cancel,
                &prog,
                None,
            )
            .unwrap_err();
            assert!(!err.is_empty(), "应拒绝非法 URL: {bad_url}");
        }

        // Round 2 回归：拒绝非 https 协议与多余路径段，拒绝带尾随空格的 Windows 保留设备名
        assert!(parse_hub_input("ftp://owner/repo", false, HubSource::HuggingFace).is_err());
        assert!(parse_hub_input("owner/repo/extra", false, HubSource::HuggingFace).is_err());
        assert!(!safe_hub_file_name("CON .gguf"));
        assert!(!safe_hub_file_name("NUL  .strata"));
    }

    #[test]
    fn test_is_curl_range_retryable_ignores_non_http_416_substrings() {
        assert!(!is_curl_range_retryable(0, Some(22), "curl: (22) The requested URL returned error: 404 model-416.gguf"));
        assert!(!is_curl_range_retryable(0, Some(7), "curl: (7) Failed to connect port 4160"));
        assert!(is_curl_range_retryable(0, Some(22), "curl: (22) The requested URL returned error: 416"));
        assert!(is_curl_range_retryable(0, Some(22), "HTTP/1.1 416 Requested Range Not Satisfiable"));
        assert!(is_curl_range_retryable(0, Some(22), "HTTP/2 416"));
        assert!(is_curl_range_retryable(0, Some(22), "HTTP/3 416"));
        assert!(is_curl_range_retryable(0, Some(22), "upstream status 416"));
        assert!(is_curl_range_retryable(0, Some(22), "Range Not Satisfiable"));
        assert!(is_curl_range_retryable(0, Some(33), ""));
        assert!(is_curl_range_retryable(0, None, "curl: (33) HTTP server doesn't seem to support byte ranges"));
        assert!(!is_curl_range_retryable(1, Some(33), "HTTP/1.1 416 Range Not Satisfiable"));
    }
}
