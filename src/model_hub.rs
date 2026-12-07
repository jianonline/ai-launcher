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
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HubDownloadProgress {
    pub(crate) active: bool,
    pub(crate) file_idx: usize,
    pub(crate) total_files: usize,
    pub(crate) current_name: String,
    pub(crate) current_done: u64,
    pub(crate) current_total: u64,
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
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(crate::i18n::t("请输入仓库 ID（如 Qwen/Qwen2.5-7B-Instruct-GGUF）或模型下载链接").to_string());
    }

    let hf_src = if prefer_hf_mirror {
        HubSource::HfMirror
    } else {
        HubSource::HuggingFace
    };

    if let Some(rest) = trimmed
        .strip_prefix("hf:")
        .or_else(|| trimmed.strip_prefix("huggingface:"))
    {
        return parse_repo_slug(rest, hf_src);
    }
    if let Some(rest) = trimmed
        .strip_prefix("ms:")
        .or_else(|| trimmed.strip_prefix("modelscope:"))
    {
        return parse_repo_slug(rest, HubSource::ModelScope);
    }

    if trimmed.starts_with("http://") {
        return Err(crate::i18n::t("仅支持 HTTPS 下载链接").to_string());
    }

    if let Some(after_scheme) = trimmed.strip_prefix("https://") {
        let no_query = after_scheme.split(['?', '#']).next().unwrap_or(after_scheme);
        let (host, rest_path) = no_query.split_once('/').unwrap_or((no_query, ""));
        let host_low = host.to_ascii_lowercase();
        let segs: Vec<&str> = rest_path.split('/').filter(|s| !s.is_empty()).collect();

        if host_low == "huggingface.co" || host_low == "hf-mirror.com" {
            if segs.len() < 2 {
                return Err(crate::i18n::t("无效的 HuggingFace 仓库链接").to_string());
            }
            let repo_id = format!("{}/{}", segs[0], segs[1]);
            let src = if host_low == "hf-mirror.com" || prefer_hf_mirror {
                HubSource::HfMirror
            } else {
                HubSource::HuggingFace
            };
            let preselect_file = if segs.len() >= 5 && (segs[2] == "blob" || segs[2] == "resolve") {
                let fp = segs[4..].join("/");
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
                preselect_file,
            });
        }

        if host_low == "modelscope.cn" || host_low == "www.modelscope.cn" {
            if segs.len() >= 3 && segs[0] == "models" {
                let repo_id = format!("{}/{}", segs[1], segs[2]);
                let preselect_file = if segs.len() >= 6 && (segs[3] == "resolve" || segs[3] == "files") {
                    let fp = segs[5..].join("/");
                    if is_model_ext(&fp) {
                        Some(fp)
                    } else {
                        None
                    }
                } else {
                    None
                };
                return Ok(HubTarget::Repo {
                    source: HubSource::ModelScope,
                    repo_id,
                    preselect_file,
                });
            }
            return Err(crate::i18n::t("无效的 ModelScope 仓库链接（格式应为 modelscope.cn/models/owner/repo）").to_string());
        }

        if is_model_ext(no_query) {
            let fname = segs.last().copied().unwrap_or("model.gguf").to_string();
            return Ok(HubTarget::DirectFile {
                url: trimmed.to_string(),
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

fn parse_repo_slug(raw: &str, source: HubSource) -> Result<HubTarget, String> {
    let segs: Vec<&str> = raw
        .trim()
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if segs.len() < 2 || segs.iter().take(2).any(|s| s.chars().any(char::is_whitespace)) {
        return Err(crate::i18n::t("仓库格式应为 owner/repo（如 Qwen/Qwen2.5-7B-Instruct-GGUF）").to_string());
    }
    Ok(HubTarget::Repo {
        source,
        repo_id: format!("{}/{}", segs[0], segs[1]),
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

/// 解析 HuggingFace `/api/models/{repo}/tree/main?recursive=true` JSON 响应。
pub(crate) fn parse_hf_tree_json(
    raw_json: &str,
    host: &str,
    repo_id: &str,
) -> Result<Vec<HubFileEntry>, String> {
    let val: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| crate::tf!("解析仓库文件列表失败：{}", e))?;
    let Some(arr) = val.as_array() else {
        if let Some(msg) = val.get("error").and_then(|v| v.as_str()) {
            return Err(crate::tf!("仓库查询失败：{}", msg));
        }
        return Err(crate::i18n::t("仓库响应格式异常").to_string());
    };
    let mut out = Vec::new();
    for item in arr {
        if item.get("type").and_then(|t| t.as_str()) != Some("file") {
            continue;
        }
        let Some(path) = item.get("path").and_then(|p| p.as_str()) else {
            continue;
        };
        if !is_model_ext(path) {
            continue;
        }
        let size = item
            .get("lfs")
            .and_then(|l| l.get("size"))
            .and_then(|s| s.as_u64())
            .or_else(|| item.get("size").and_then(|s| s.as_u64()))
            .unwrap_or(0);
        let name = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path)
            .to_string();
        let is_vision = crate::script::is_vision_projector_file(Path::new(&name));
        let shard_group = crate::ui::parse_gguf_shard_parts(&name).map(|(p, i, t, _, _)| (p, i, t));
        let url = format!("https://{}/{}/resolve/main/{}", host, repo_id, encode_url_path(path));
        out.push(HubFileEntry {
            path: path.to_string(),
            name,
            size,
            url,
            is_vision,
            shard_group,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// 解析 ModelScope `/api/v1/models/{repo}/repo/files?Revision=master&Recursive=True` JSON 响应。
pub(crate) fn parse_ms_files_json(raw_json: &str, repo_id: &str) -> Result<Vec<HubFileEntry>, String> {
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
    let mut out = Vec::new();
    for item in files {
        let typ = item.get("Type").and_then(|t| t.as_str()).unwrap_or("");
        if typ == "tree" {
            continue;
        }
        let Some(path) = item.get("Path").and_then(|p| p.as_str()) else {
            continue;
        };
        if !is_model_ext(path) {
            continue;
        }
        let size = item.get("Size").and_then(|s| s.as_u64()).unwrap_or(0);
        let name = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path)
            .to_string();
        let is_vision = crate::script::is_vision_projector_file(Path::new(&name));
        let shard_group = crate::ui::parse_gguf_shard_parts(&name).map(|(p, i, t, _, _)| (p, i, t));
        let url = format!(
            "https://www.modelscope.cn/models/{}/resolve/master/{}",
            repo_id,
            encode_url_path(path)
        );
        out.push(HubFileEntry {
            path: path.to_string(),
            name,
            size,
            url,
            is_vision,
            shard_group,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// 判断目标 URL 是否属于 HuggingFace / HF-Mirror（避免把 HF Token 发送到 ModelScope 或其它直链站点）。
pub(crate) fn should_send_hf_token(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == "huggingface.co"
        || host.ends_with(".huggingface.co")
        || host == "hf-mirror.com"
        || host.ends_with(".hf-mirror.com")
        || host == "hf.co"
        || host.ends_with(".hf.co")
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
            }])
        }
        HubTarget::Repo {
            source,
            repo_id,
            ..
        } => {
            let api_url = match source {
                HubSource::HuggingFace | HubSource::HfMirror => format!(
                    "https://{}/api/models/{}/tree/main?recursive=true",
                    source.host(),
                    repo_id
                ),
                HubSource::ModelScope => format!(
                    "https://www.modelscope.cn/api/v1/models/{}/repo/files?Revision=master&Recursive=True",
                    repo_id
                ),
            };
            let mut cmd = crate::proc::hidden(crate::proc::sys_tool("curl"));
            cmd.args(["-fsSL", "--connect-timeout", "15", "--max-time", "30"]);
            if !proxy.trim().is_empty() {
                cmd.env("HTTPS_PROXY", proxy.trim())
                    .env("https_proxy", proxy.trim());
            }
            let auth_cfg = if should_send_hf_token(&api_url) {
                build_curl_auth_config(hf_token)
            } else {
                None
            };
            if auth_cfg.is_some() {
                cmd.args(["--config", "-"]);
            }
            cmd.arg(&api_url);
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
                    parse_hf_tree_json(&out, source.host(), repo_id)?
                }
                HubSource::ModelScope => parse_ms_files_json(&out, repo_id)?,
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

/// 计算某个主模型条目关联的整组大小（若为分片 GGUF，则累加同前缀全部分片大小）。
pub(crate) fn grouped_model_size(files: &[HubFileEntry], entry: &HubFileEntry) -> u64 {
    if let Some((ref prefix, _, total)) = entry.shard_group {
        let sum: u64 = files
            .iter()
            .filter(|f| {
                f.shard_group
                    .as_ref()
                    .is_some_and(|(p, _, t)| p == prefix && *t == total)
            })
            .map(|f| f.size)
            .sum();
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
            let mut shards: Vec<HubFileEntry> = files
                .iter()
                .filter(|f| {
                    f.shard_group
                        .as_ref()
                        .is_some_and(|(p, _, t)| p == prefix && *t == total)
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

/// 扫描指定目录下残留的 `.gguf.part` / `.strata.part` 断点续传临时文件（最多 2 层，按路径去重）。
pub(crate) fn scan_part_files(dirs: &[PathBuf]) -> Vec<(PathBuf, u64)> {
    fn walk(dir: &Path, depth: usize, seen: &mut std::collections::HashSet<PathBuf>, out: &mut Vec<(PathBuf, u64)>) {
        if depth > 2 || !dir.is_dir() {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !name.starts_with('.') {
                    walk(&p, depth + 1, seen, out);
                }
            } else if p.is_file() {
                let low = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if (low.ends_with(".gguf.part") || low.ends_with(".strata.part")) && seen.insert(p.clone()) {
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
        if !p.is_file() {
            continue;
        }
        let sz = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        if std::fs::remove_file(p).is_ok() {
            count += 1;
            freed = freed.saturating_add(sz);
        }
    }
    (count, freed)
}

/// 使用系统 `curl -C -` 断点续传下载单个文件到 `dest`（临时写入 `.part`，完成后原子改名）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn download_file_resumable(
    url: &str,
    dest: &Path,
    expected_size: u64,
    proxy: &str,
    hf_token: &str,
    cancel: &AtomicBool,
    progress: &Arc<Mutex<HubDownloadProgress>>,
    ctx: Option<&eframe::egui::Context>,
) -> Result<PathBuf, String> {
    if !url.starts_with("https://") {
        return Err(crate::i18n::t("仅支持 HTTPS 下载链接").to_string());
    }
    if dest.is_file() {
        let cur_sz = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        if expected_size == 0 || cur_sz == expected_size {
            return Ok(dest.to_path_buf());
        }
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| crate::tf!("创建模型下载目录失败：{}", e))?;
    }
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let mut cmd = crate::proc::hidden(crate::proc::sys_tool("curl"));
    let auth_cfg = if should_send_hf_token(url) {
        build_curl_auth_config(hf_token)
    } else {
        None
    };
    cmd.args([
        "-fsSL",
        "-C",
        "-",
        "--connect-timeout",
        "15",
        "--retry",
        "3",
        "--retry-delay",
        "2",
    ]);
    if auth_cfg.is_some() {
        cmd.args(["--config", "-"]);
    }
    cmd.args(["-o", &part.to_string_lossy(), url]);
    if !proxy.trim().is_empty() {
        cmd.env("HTTPS_PROXY", proxy.trim())
            .env("https_proxy", proxy.trim());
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
    let mut stderr = child.stderr.take();

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(crate::i18n::t("已取消下载（已保留 .part 断点文件）").to_string());
        }
        let done_bytes = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if let Ok(mut g) = progress.lock() {
            g.current_done = done_bytes;
        }
        if let Some(c) = ctx {
            c.request_repaint();
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    let mut err_buf = String::new();
                    if let Some(ref mut se) = stderr {
                        use std::io::Read;
                        let _ = se.read_to_string(&mut err_buf);
                    }
                    let detail = err_buf.trim();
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
                return Err(crate::tf!("等待下载进程失败：{}", e));
            }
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
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&part, dest)
        .map_err(|e| crate::tf!("保存下载文件失败：{}", e))?;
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
                preselect_file: None,
            }
        );
        assert_eq!(
            parse_hub_input("Qwen/Qwen2.5-7B-Instruct-GGUF", true, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::HfMirror,
                repo_id: "Qwen/Qwen2.5-7B-Instruct-GGUF".into(),
                preselect_file: None,
            }
        );
        assert_eq!(
            parse_hub_input("ms:Qwen/Qwen2.5-7B-Instruct-GGUF", true, HubSource::HuggingFace).unwrap(),
            HubTarget::Repo {
                source: HubSource::ModelScope,
                repo_id: "Qwen/Qwen2.5-7B-Instruct-GGUF".into(),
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
                preselect_file: None,
            }
        );
        assert!(parse_hub_input("http://huggingface.co/a/b", false, HubSource::HuggingFace).is_err());
    }

    #[test]
    fn test_parse_hf_and_ms_json_and_shard_expand() {
        let hf_json = r#"[
            {"type":"file","path":"README.md","size":100},
            {"type":"file","path":"Big-00001-of-00002.gguf","lfs":{"size":1000}},
            {"type":"file","path":"Big-00002-of-00002.gguf","lfs":{"size":2000}},
            {"type":"file","path":"mmproj-F16.gguf","lfs":{"size":500}}
        ]"#;
        let files = parse_hf_tree_json(hf_json, "huggingface.co", "org/big").unwrap();
        assert_eq!(files.len(), 3);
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
            {"Type":"blob","Path":"Inkling-2.strata","Size":4096},
            {"Type":"blob","Path":"Inkling-2-vision.strata","Size":512}
        ]}}"#;
        let ms_files = parse_ms_files_json(ms_json, "org/inkling").unwrap();
        assert_eq!(ms_files.len(), 2);
        assert_eq!(visible_model_files(&ms_files).len(), 1);
        assert_eq!(visible_vision_files(&ms_files).len(), 1);
    }

    #[test]
    fn test_part_files_scan_and_remove() {
        let base = std::env::temp_dir().join(format!("ai-launcher-part-test-{}", std::process::id()));
        let sub = base.join("sub");
        if std::fs::create_dir_all(&sub).is_err() {
            return;
        }
        let p1 = base.join("a.gguf.part");
        let p2 = sub.join("b.strata.part");
        let keep = base.join("c.gguf");
        let _ = std::fs::write(&p1, vec![0u8; 1024]);
        let _ = std::fs::write(&p2, vec![0u8; 2048]);
        let _ = std::fs::write(&keep, b"GGUF");

        let found = scan_part_files(&[base.clone(), sub.clone()]);
        assert_eq!(found.len(), 2);
        let paths: Vec<PathBuf> = found.into_iter().map(|(p, _)| p).collect();
        let (cnt, freed) = remove_part_files(&paths);
        assert_eq!(cnt, 2);
        assert_eq!(freed, 3072);
        assert!(!p1.exists());
        assert!(!p2.exists());
        assert!(keep.exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
