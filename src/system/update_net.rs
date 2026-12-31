//! 下载代理检测、GitHub/Feed 版本更新检查、局域网 IP 与防火墙规则。

use super::*;

/// 测一下下载代理通不通：走代理（或直连）HEAD 一下 GitHub API。
/// 应在后台线程调用；返回 `(是否成功, 展示文案)`。
pub fn test_proxy(proxy: &str) -> (bool, String) {
    let p = proxy.trim();
    #[cfg(target_os = "windows")]
    let p_low = p.to_ascii_lowercase();
    if !p.is_empty() && !crate::config::is_valid_proxy_url(p) {
        return (
            false,
            crate::i18n::t("代理地址格式无效（示例：http://127.0.0.1:7890）").to_string(),
        );
    }

    #[cfg(target_os = "windows")]
    {
        if p_low.starts_with("socks5://") || p_low.starts_with("socks5h://") {
            return (
                false,
                crate::i18n::t("Windows 暂不支持 SOCKS5 下载代理，请改用 http:// 或 https://").to_string(),
            );
        }
        // 通过环境变量传递代理地址，彻底消除引号/Unicode 弯引号注入；强制 UTF-8 输出避免中文乱码
        let ps = "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
try { \
  $ht = @{ Uri='https://api.github.com'; Method='Head'; TimeoutSec=8; UseBasicParsing=$true }; \
  if ($env:AI_LAUNCHER_TEST_PROXY) { \
    $u = [Uri]$env:AI_LAUNCHER_TEST_PROXY; \
    $ub = New-Object System.UriBuilder($u); $ub.UserName=''; $ub.Password=''; \
    $ht['Proxy'] = $ub.Uri; \
    if (-not [string]::IsNullOrEmpty($u.UserInfo)) { \
      $idx = $u.UserInfo.IndexOf(':'); \
      if ($idx -ge 0) { $usr=[Uri]::UnescapeDataString($u.UserInfo.Substring(0,$idx)); $pw=[Uri]::UnescapeDataString($u.UserInfo.Substring($idx+1)) } \
      else { $usr=[Uri]::UnescapeDataString($u.UserInfo); $pw='' }; \
      $sec = if ($pw.Length -gt 0) { ConvertTo-SecureString -String $pw -AsPlainText -Force } else { New-Object System.Security.SecureString }; \
      $ht['ProxyCredential'] = New-Object System.Management.Automation.PSCredential($usr, $sec) \
    } \
  } else { \
    [System.Net.WebRequest]::DefaultWebProxy = $null \
  }; \
  $r = Invoke-WebRequest @ht; \
  Write-Output ('OK:' + [int]$r.StatusCode) \
} catch { \
  $code = 0; \
  if ($_.Exception.Response) { try { $code = [int]$_.Exception.Response.StatusCode } catch {} }; \
  if ($code -ge 100 -and $code -lt 500 -and $code -ne 407) { Write-Output ('OK:' + $code) } \
  else { Write-Output ('ERR:' + $_.Exception.Message) } \
}";
        let mut cmd = crate::proc::hidden(crate::proc::sys_tool("powershell"));
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            ps,
        ]);
        cmd.env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .env_remove("HTTPS_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("http_proxy")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy");
        if p.is_empty() {
            cmd.env_remove("AI_LAUNCHER_TEST_PROXY");
        } else {
            cmd.env("AI_LAUNCHER_TEST_PROXY", p);
        }
        let (_, out) = run_cmd_timeout(cmd, std::time::Duration::from_secs(12), true);
        let t = out.trim();
        if let Some(code) = t.lines().find_map(|l| l.trim().strip_prefix("OK:")) {
            let msg = if p.is_empty() {
                crate::tf!("直连可用（HTTP {}）", code.trim())
            } else {
                crate::tf!("代理可用（HTTP {}）", code.trim())
            };
            return (true, msg);
        }
        let err = t.strip_prefix("ERR:").unwrap_or(t).trim();
        let msg = if err.is_empty() {
            crate::i18n::t("代理测试超时或无输出").to_string()
        } else if p.is_empty() {
            crate::tf!("直连失败：{}", err)
        } else {
            crate::tf!("代理失败：{}", err)
        };
        (false, msg)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut cmd = crate::proc::hidden("curl");
        cmd.args([
            "-sS",
            "-I",
            "-o",
            "/dev/null",
            "-w",
            "OK:%{http_code}",
            "--max-time",
            "8",
        ]);
        cmd.env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .env_remove("HTTPS_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("http_proxy");
        if !p.is_empty() {
            cmd.args(["-x", p]);
        }
        cmd.arg("https://api.github.com");
        let (ok, out) = run_cmd_timeout(cmd, std::time::Duration::from_secs(12), true);
        let t = out.trim();
        if ok {
            if let Some(code) = t.lines().find_map(|l| l.trim().strip_prefix("OK:")) {
                let c = code.trim();
                if let Ok(status) = c.parse::<u16>() {
                    if (100..500).contains(&status) && status != 407 {
                        let msg = if p.is_empty() {
                            crate::tf!("直连可用（HTTP {}）", status)
                        } else {
                            crate::tf!("代理可用（HTTP {}）", status)
                        };
                        return (true, msg);
                    }
                    let msg = if p.is_empty() {
                        crate::tf!("直连失败（HTTP {}）", status)
                    } else {
                        crate::tf!("代理失败（HTTP {}）", status)
                    };
                    return (false, msg);
                }
            }
        }
        let err_lines: Vec<&str> = t
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && *l != "OK:000")
            .map(|l| l.strip_suffix("OK:000").unwrap_or(l).trim())
            .filter(|l| !l.is_empty())
            .collect();
        let err = err_lines.join(" ");
        let msg = if err.is_empty() {
            crate::i18n::t("代理测试超时或无输出").to_string()
        } else if p.is_empty() {
            crate::tf!("直连失败：{}", err)
        } else {
            crate::tf!("代理失败：{}", err)
        };
        (false, msg)
    }
}

/// 检测 Strata 最新版本。
///
/// 主路径是问 strata 自己的签名 feed（`strata update --check --output json`）：
/// 免 API key、不受匿名调用限流影响，而且报的正是「这台机器该装什么」。
/// 只有 strata 不在时才退回 GitHub API（可传 token 提高限额）。
pub fn check_strata_latest(token: Option<&str>, hint: Option<&str>) -> Option<StrataLatest> {
    check_strata_latest_feed(hint).or_else(|| check_strata_latest_github(token))
}

/// 解析 `strata update --check --output json` 的输出（含 `shape_engines[]`）。
pub(super) fn parse_strata_feed_check(out: &str) -> Option<StrataLatest> {
    if !out.contains("\"schema_version\"")
        || (!out.contains("\"offered\"") && !out.contains("\"shape_engines\""))
    {
        return None;
    }
    let val = parse_json_value_matching(out.trim_start_matches('\u{FEFF}'), |v| {
        let non_empty_str = |x: Option<&serde_json::Value>| {
            x.and_then(|s| s.as_str()).is_some_and(|s| !s.trim().is_empty())
        };
        let eng_ok = non_empty_str(v.pointer("/engine/offered"))
            || non_empty_str(v.pointer("/engine/offered/version"));
        let app_ok = non_empty_str(v.pointer("/app/offered"))
            || non_empty_str(v.pointer("/app/offered/version"));
        let shapes_ok = v
            .get("shape_engines")
            .and_then(|x| x.as_array())
            .is_some_and(|arr| !arr.is_empty());
        v.get("schema_version").is_some() && (eng_ok || app_ok || shapes_ok)
    });
    let (engine_installed, engine_offered, control_installed, control_offered, app_offered, feed_sequence, shape_engines) =
        {
            let v = val?;
            let s_opt = |x: Option<&serde_json::Value>| -> String {
                x.and_then(|v| {
                    v.as_str()
                        .or_else(|| v.get("version").and_then(|w| w.as_str()))
                })
                .unwrap_or("")
                .trim()
                .to_string()
            };
            let eng_ins = s_opt(v.pointer("/engine/installed"));
            let eng_off = s_opt(v.pointer("/engine/offered"));
            let ctl_ins = s_opt(v.pointer("/control/installed"));
            let ctl_off = s_opt(v.pointer("/control/offered"));
            let app_off = s_opt(v.pointer("/app/offered"));
            let seq = v
                .pointer("/feed/sequence")
                .or_else(|| v.get("sequence"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let shapes = v
                .get("shape_engines")
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let shape = s_opt(item.get("shape"));
                            let component = s_opt(item.get("component"));
                            let offered = s_opt(item.get("offered"));
                            let status = s_opt(item.get("status"));
                            let note_raw = s_opt(item.get("note"));
                            let note = if !note_raw.is_empty() {
                                note_raw
                            } else {
                                item.get("reasons")
                                    .and_then(|r| r.as_array())
                                    .and_then(|arr| {
                                        arr.iter()
                                            .filter_map(|x| x.as_str())
                                            .map(str::trim)
                                            .find(|s| !s.is_empty())
                                    })
                                    .unwrap_or("")
                                    .to_string()
                            };
                            if (shape.is_empty() && component.is_empty())
                                || (offered.is_empty() && status.is_empty() && note.is_empty())
                            {
                                return None;
                            }
                            let title = s_opt(item.get("title"));
                            let installed = s_opt(item.get("installed"));
                            Some(StrataShapeUpdate {
                                shape,
                                title,
                                component,
                                installed,
                                offered,
                                status,
                                note,
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            (eng_ins, eng_off, ctl_ins, ctl_off, app_off, seq, shapes)
        };

    if engine_offered.is_empty() && app_offered.is_empty() && shape_engines.is_empty() {
        return None;
    }

    Some(StrataLatest {
        engine_installed,
        engine_offered,
        shape_engines,
        control_installed,
        control_offered,
        app_offered,
        feed_sequence,
        via: "strata feed".to_string(),
    })
}

/// 走 strata 自带的签名 feed。返回 None 表示 strata 不可用或输出不是预期 JSON。
fn check_strata_latest_feed(hint: Option<&str>) -> Option<StrataLatest> {
    let info = StrataInfo::probe_with_hint(hint);
    if info.bin.is_empty() {
        return None;
    }
    let out = run_strata_cmd(&info.bin, &["update", "--check", "--output", "json"]);
    parse_strata_feed_check(&out)
}

/// 通用 GitHub JSON GET 请求（自动带上可选 Token 与下载代理）。
fn fetch_github_json(url: &str, token: Option<&str>) -> Option<String> {
    let tok = token
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect::<String>();
    let proxy = crate::engine::current_proxy();

    #[cfg(target_os = "windows")]
    let body = {
        let p_low = proxy.trim().to_ascii_lowercase();
        if p_low.starts_with("socks5://") || p_low.starts_with("socks5h://") {
            return None;
        }
        let ps = format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
             $h = @{{'User-Agent'='ai-launcher'}}; \
             if ($env:AI_LAUNCHER_GH_TOKEN) {{ $h['Authorization'] = 'Bearer ' + $env:AI_LAUNCHER_GH_TOKEN }}; \
             $ht = @{{ Uri='{}'; Headers=$h; TimeoutSec=12 }}; \
             if ($env:AI_LAUNCHER_PROXY) {{ \
               $u = [Uri]$env:AI_LAUNCHER_PROXY; \
               $ub = New-Object System.UriBuilder($u); $ub.UserName=''; $ub.Password=''; \
               $ht['Proxy'] = $ub.Uri; \
               if (-not [string]::IsNullOrEmpty($u.UserInfo)) {{ \
                 $idx = $u.UserInfo.IndexOf(':'); \
                 if ($idx -ge 0) {{ $usr=[Uri]::UnescapeDataString($u.UserInfo.Substring(0,$idx)); $pw=[Uri]::UnescapeDataString($u.UserInfo.Substring($idx+1)) }} \
                 else {{ $usr=[Uri]::UnescapeDataString($u.UserInfo); $pw='' }}; \
                 $sec = if ($pw.Length -gt 0) {{ ConvertTo-SecureString -String $pw -AsPlainText -Force }} else {{ New-Object System.Security.SecureString }}; \
                 $ht['ProxyCredential'] = New-Object System.Management.Automation.PSCredential($usr, $sec) \
               }} \
             }} else {{ \
               [System.Net.WebRequest]::DefaultWebProxy = $null \
             }}; \
             try {{ (Invoke-RestMethod @ht) | ConvertTo-Json -Compress -Depth 10 }} catch {{ exit 1 }}",
            url.replace('\'', "''")
        );
        let mut cmd = crate::proc::hidden(crate::proc::sys_tool("powershell"));
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps]);
        cmd.env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .env_remove("HTTPS_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("http_proxy")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy");
        if tok.is_empty() {
            cmd.env_remove("AI_LAUNCHER_GH_TOKEN");
        } else {
            cmd.env("AI_LAUNCHER_GH_TOKEN", &tok);
        }
        if proxy.is_empty() {
            cmd.env_remove("AI_LAUNCHER_PROXY");
        } else {
            cmd.env("AI_LAUNCHER_PROXY", &proxy);
        }
        let (ok, out) = run_cmd_timeout(cmd, std::time::Duration::from_secs(15), false);
        if !ok {
            return None;
        }
        out
    };

    #[cfg(not(target_os = "windows"))]
    let body = {
        let mut c = crate::proc::hidden("curl");
        c.args(["-fsSL", "--max-time", "12", "-H", "User-Agent: ai-launcher"]);
        c.env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .env_remove("HTTPS_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("http_proxy");
        if !proxy.is_empty() {
            c.args(["-x", &proxy]);
        }
        if !tok.is_empty() {
            // 经 stdin (--config -) 传递 Authorization，避免 token 暴露在 /proc/<pid>/cmdline
            c.args(["--config", "-"]);
            c.arg(url);
            let cfg_line = format!("header = \"Authorization: Bearer {}\"\n", tok);
            let (ok, out) = run_cmd_timeout_stdin(
                c,
                std::time::Duration::from_secs(15),
                false,
                Some(cfg_line.as_bytes()),
            );
            if !ok {
                return None;
            }
            out
        } else {
            c.arg(url);
            let (ok, out) = run_cmd_timeout(c, std::time::Duration::from_secs(15), false);
            if !ok {
                return None;
            }
            out
        }
    };

    Some(body)
}

/// 备用：GitHub releases/latest API。匿名调用有 60 次/小时的限流，
/// 撞上了就什么都拿不到——这正是之前「检测最新版一直没动静」的原因。
fn check_strata_latest_github(token: Option<&str>) -> Option<StrataLatest> {
    let body = fetch_github_json(
        "https://api.github.com/repos/Niko1221/Strata/releases/latest",
        token,
    )?;
    let tag = extract_json_string(&body, "tag_name")?;
    let version = tag.trim().trim_start_matches(['v', 'V']).to_string();
    if version.is_empty() {
        return None;
    }
    Some(StrataLatest {
        app_offered: version,
        via: "github api".to_string(),
        ..Default::default()
    })
}

/// 本程序（ai-launcher）最新版本信息。
#[derive(Clone, Debug)]
pub struct AppUpdateInfo {
    pub latest: String,
    pub url: String,
    /// 对应平台的下载资产（Windows: ai-launcher.exe；Linux: ai-launcher），无匹配或未发布平台为 None。
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub asset_digest: Option<String>,
}

/// 语义版本号比较：`latest` 严格大于 `current` 时返回 `true`。
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let a = version_sort_key(latest);
    let b = version_sort_key(current);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let n = a.len().max(b.len());
    for i in 0..n {
        let va = *a.get(i).unwrap_or(&0);
        let vb = *b.get(i).unwrap_or(&0);
        if va != vb {
            return va > vb;
        }
    }
    false
}

const APP_REPO: &str = "jianonline/ai-launcher";

/// 当前平台的发布资产名（仅 CI 实际发布自更新二进制的平台返回 Some，其余平台返回 None 走浏览器兜底）。
pub fn platform_asset_name() -> Option<&'static str> {
    if cfg!(target_os = "windows") {
        Some("ai-launcher.exe")
    } else if cfg!(target_os = "linux") {
        Some("ai-launcher")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("ai-launcher-macos-arm64.zip")
    } else {
        None
    }
}

fn is_allowed_github_asset_url(u: &str) -> bool {
    if !u.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        || u.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let auth = u[8..].split(['/', '?', '#']).next().unwrap_or("");
    if auth.is_empty() || auth.contains('@') {
        return false;
    }
    let host = match auth.split_once(':') {
        Some((h, "443")) => h,
        Some(_) => return false,
        None => auth,
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "github.com" | "objects.githubusercontent.com" | "release-assets.githubusercontent.com"
    )
}

/// 从 release JSON 里挑选当前平台的资产（不匹配或非 GitHub HTTPS 域名时回落 None，让上层用浏览器兜底）。
pub(super) fn pick_platform_asset(body: &serde_json::Value) -> (Option<String>, Option<String>, Option<u64>, Option<String>) {
    let Some(want) = platform_asset_name() else {
        return (None, None, None, None);
    };
    let assets = match body.get("assets").and_then(|a| a.as_array()) {
        Some(a) => a,
        None => return (None, None, None, None),
    };
    for asset in assets {
        let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
        if name != want {
            continue;
        }
        let url = asset
            .get("browser_download_url")
            .and_then(|u| u.as_str())
            .map(str::trim)
            .filter(|u| is_allowed_github_asset_url(u))
            .map(str::to_string);
        let size = asset.get("size").and_then(|s| s.as_u64());
        let digest = asset
            .get("digest")
            .and_then(|d| d.as_str())
            .map(str::to_string);
        if url.is_some() {
            return (Some(name.to_string()), url, size, digest);
        }
    }
    (None, None, None, None)
}

/// 检测 ai-launcher 本身在 GitHub Releases 上的最新版本（后台线程调用）。
pub fn check_app_latest(token: Option<&str>) -> Option<AppUpdateInfo> {
    let api_url = format!("https://api.github.com/repos/{}/releases/latest", APP_REPO);
    let body = fetch_github_json(&api_url, token)?;
    let root = parse_json_value(&body)?;
    let tag = root.get("tag_name").and_then(|t| t.as_str())?;
    let latest = tag.trim().trim_start_matches(['v', 'V']).to_string();
    if latest.is_empty() {
        return None;
    }
    let fallback_url = format!("https://github.com/{}/releases/latest", APP_REPO);
    let url = root
        .get("html_url")
        .and_then(|u| u.as_str())
        .filter(|s| s.starts_with("https://github.com/"))
        .map(str::to_string)
        .unwrap_or(fallback_url);
    let (asset_name, asset_url, asset_size, asset_digest) = pick_platform_asset(&root);
    Some(AppUpdateInfo {
        latest,
        url,
        asset_name,
        asset_url,
        asset_size,
        asset_digest,
    })
}

/// 从可能带杂项前后缀的文本中解析满足 `pred` 的 JSON 对象（流式读取，容忍前导 `{...}` 与尾部 `}` 日志）。
pub(super) fn parse_json_value_matching(
    json: &str,
    pred: impl Fn(&serde_json::Value) -> bool,
) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(json) {
        if pred(&v) {
            return Some(v);
        }
    }
    let mut start = 0usize;
    let mut attempts = 0usize;
    while attempts < 64 {
        let Some(rel) = json[start..].find('{') else {
            break;
        };
        let a = start + rel;
        attempts += 1;
        let mut de = serde_json::Deserializer::from_str(&json[a..]).into_iter::<serde_json::Value>();
        match de.next() {
            Some(Ok(v)) => {
                if pred(&v) {
                    return Some(v);
                }
                start = a + de.byte_offset().max(1);
            }
            _ => start = a + 1,
        }
    }
    None
}

/// 从可能带杂项前后缀的文本中解析 JSON 对象（优先整段解析，失败时从 `{` 起流式读取首个完整 JSON 对象，容忍尾部日志含 `}`）。
pub(super) fn parse_json_value(json: &str) -> Option<serde_json::Value> {
    parse_json_value_matching(json, |_| true)
}

pub(super) fn find_json_key<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match v {
        serde_json::Value::Object(map) => {
            if let Some(hit) = map.get(key) {
                return Some(hit);
            }
            for child in map.values() {
                if let Some(hit) = find_json_key(child, key) {
                    return Some(hit);
                }
            }
            None
        }
        serde_json::Value::Array(arr) => {
            for child in arr {
                if let Some(hit) = find_json_key(child, key) {
                    return Some(hit);
                }
            }
            None
        }
        _ => None,
    }
}

/// 按 anchors 路径在 JSON 中逐层取值（兼容带引号的旧调用形式，如 `"\"engine\""`），返回字符串值。
#[cfg(test)]
pub(super) fn json_path_str(json: &str, anchors: &[&str]) -> Option<String> {
    let root = parse_json_value(json)?;
    let mut cur = &root;
    for needle in anchors {
        let key = needle.trim().trim_matches('"');
        cur = cur.get(key)?;
    }
    cur.as_str().map(str::to_string)
}

/// 在 JSON 中递归查找指定 key（兼容带引号形式）并返回 u64（feed 序号用）。
#[cfg(test)]
pub(super) fn json_path_num(json: &str, needle: &str) -> Option<u64> {
    let root = parse_json_value(json)?;
    let key = needle.trim().trim_matches('"');
    find_json_key(&root, key)?.as_u64()
}

/// 从 JSON 文本里提取某个字符串字段的值（使用 serde_json，正确处理转义引号等字符）。
pub(super) fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let root = parse_json_value(json)?;
    find_json_key(&root, key)?.as_str().map(str::to_string)
}


/// 解析 macOS `ifconfig` 输出中的非回环、非 169.254 IPv4 地址。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn parse_ifconfig_ipv4(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix("inet ") else {
            continue;
        };
        let Some(tok) = rest.split_whitespace().next() else {
            continue;
        };
        if let Ok(ip) = tok.parse::<std::net::Ipv4Addr>() {
            if ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
            {
                continue;
            }
            let ip_s = ip.to_string();
            if !out.contains(&ip_s) {
                out.push(ip_s);
            }
        }
    }
    out
}

#[cfg(any(all(not(target_os = "windows"), not(target_os = "macos")), test))]
fn parse_linux_ip_addr_ipv4(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut iter = line.split_whitespace();
        if iter.position(|t| t == "inet").is_none() {
            continue;
        }
        let Some(cidr) = iter.next() else {
            continue;
        };
        let ip_part = cidr.split('/').next().unwrap_or(cidr);
        if let Ok(ip) = ip_part.parse::<std::net::Ipv4Addr>() {
            if ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
            {
                continue;
            }
            let ip_s = ip.to_string();
            if !out.contains(&ip_s) {
                out.push(ip_s);
            }
        }
    }
    out
}

/// 本机局域网 IPv4 地址（去掉回环、169.254 链路本地与 0.0.0.0/广播/组播地址）。
pub fn lan_ips() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        let raw = run_stdout("ifconfig", &[]);
        parse_ifconfig_ipv4(&raw)
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(target_os = "windows")]
        let raw = run_stdout(
            &crate::proc::sys_tool("powershell"),
            &[
                "-NoProfile",
                "-Command",
                "Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' } | ForEach-Object { $_.IPAddress }",
            ],
        );
        #[cfg(not(target_os = "windows"))]
        let raw = run_stdout("hostname", &["-I"]);
        let mut out: Vec<String> = Vec::new();
        for s in raw.split_whitespace() {
            if let Ok(ip) = s.parse::<std::net::Ipv4Addr>() {
                if ip.is_loopback()
                    || ip.is_link_local()
                    || ip.is_unspecified()
                    || ip.is_broadcast()
                    || ip.is_multicast()
                {
                    continue;
                }
                let ip_s = ip.to_string();
                if !out.contains(&ip_s) {
                    out.push(ip_s);
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        if out.is_empty() {
            let ip_raw = run_stdout("ip", &["-4", "-o", "addr", "show", "scope", "global"]);
            out = parse_linux_ip_addr_ipv4(&ip_raw);
        }
        out
    }
}

/// 校验 Windows 防火墙端口范围表达式（如 `"8080"`、`"8000-8099"`、`"8080,8090-8099"`）：
/// 每一段必须为 `1..=65535` 的单个端口或 `start-end`（`1 <= start <= end <= 65535`）。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn is_valid_firewall_port_range(port_range: &str) -> bool {
    let s = port_range.trim();
    if s.is_empty() {
        return false;
    }
    let parse_port = |tok: &str| -> Option<u16> {
        if tok.is_empty() || !tok.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let p = tok.parse::<u16>().ok()?;
        (p >= 1).then_some(p)
    };
    for part in s.split(',') {
        if let Some((a, b)) = part.split_once('-') {
            let (Some(start), Some(end)) = (parse_port(a), parse_port(b)) else {
                return false;
            };
            if start > end {
                return false;
            }
        } else if parse_port(part).is_none() {
            return false;
        }
    }
    true
}

/// 让 Windows 防火墙放行一段端口（局域网共享用）。返回 `(是否成功, 提示文案)`。
pub fn open_firewall(port_range: &str) -> (bool, String) {
    #[cfg(target_os = "windows")]
    {
        let port_range = port_range.trim();
        if !is_valid_firewall_port_range(port_range) {
            return (false, crate::tf!("端口范围格式无效：{}", port_range));
        }
        // 先尝试原地更新现有规则（不先删后加，避免非管理员失败时把旧规则白删掉）
        let netsh = crate::proc::sys_tool("netsh");
        let port = format!("localport={}", port_range);
        let mut set_cmd = crate::proc::hidden(&netsh);
        set_cmd.args([
            "advfirewall", "firewall", "set", "rule",
            "name=ai-launcher-lan", "dir=in", "new",
            "action=allow", "protocol=TCP", &port, "profile=private,domain",
        ]);
        let (set_ok, _) = run_cmd_timeout(set_cmd, std::time::Duration::from_secs(10), true);
        if set_ok {
            return (true, crate::tf!("已放行 TCP {}（规则名 ai-launcher-lan）", port_range));
        }

        let mut cmd = crate::proc::hidden(&netsh);
        cmd.args([
            "advfirewall", "firewall", "add", "rule",
            "name=ai-launcher-lan", "dir=in", "action=allow",
            "protocol=TCP", &port, "profile=private,domain",
        ]);
        // 直接以退出码判定成败，避免中文 Windows GBK 编码「确定」按 UTF-8 解码成乱码导致恒报失败
        let (ok, out) = run_cmd_timeout(cmd, std::time::Duration::from_secs(15), true);
        if ok {
            (true, crate::tf!("已放行 TCP {}（规则名 ai-launcher-lan）", port_range))
        } else {
            (false, crate::tf!("放行防火墙失败（可能需要在管理员权限下运行）：{}", out.trim()))
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = port_range;
        (true, crate::i18n::t("macOS 请在「系统设置 → 网络 → 防火墙」中放行应用").to_string())
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = port_range;
        (true, crate::i18n::t("非 Windows 平台无需此操作，请自行检查 ufw/firewalld 规则").to_string())
    }
}

#[cfg(test)]
mod update_net_tests {
    use super::*;

    #[test]
    fn pick_platform_asset_enforces_github_https_host_allowlist() {
        let Some(want) = platform_asset_name() else {
            return;
        };
        for ok_url in [
            format!("https://github.com/org/repo/releases/download/v1/{want}"),
            format!("https://objects.githubusercontent.com/bucket/{want}"),
            format!("https://release-assets.githubusercontent.com/bucket/{want}"),
            format!("https://GITHUB.COM:443/org/repo/releases/download/v1/{want}"),
        ] {
            let v = serde_json::json!({
                "assets": [{ "name": want, "browser_download_url": ok_url, "size": 123 }]
            });
            let (name, url, _, _) = pick_platform_asset(&v);
            assert_eq!(name.as_deref(), Some(want), "should accept {ok_url}");
            assert_eq!(url.as_deref(), Some(ok_url.as_str()));
        }

        for bad_url in [
            format!("http://github.com/org/repo/releases/download/v1/{want}"),
            format!("https://evil.example/{want}"),
            format!("https://github.com@evil.example/{want}"),
            format!("https://github.com:8443/org/repo/{want}"),
            format!("https://x/{want}"),
        ] {
            let v = serde_json::json!({
                "assets": [{ "name": want, "browser_download_url": bad_url, "size": 123 }]
            });
            let (name, url, _, _) = pick_platform_asset(&v);
            assert_eq!(name, None, "should reject {bad_url}");
            assert_eq!(url, None, "should reject {bad_url}");
        }
    }

    #[test]
    fn parse_linux_ip_addr_ipv4_extracts_global_addresses() {
        let sample = "\
1: lo    inet 127.0.0.1/8 scope host lo\n\
2: eth0    inet 192.168.10.25/24 brd 192.168.10.255 scope global eth0\n\
3: docker0    inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\n\
4: link    inet 169.254.1.2/16 scope link link\n";
        assert_eq!(
            parse_linux_ip_addr_ipv4(sample),
            vec!["192.168.10.25".to_string(), "172.17.0.1".to_string()]
        );
    }
}

