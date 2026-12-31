//! 自动更新：下载资产 → 辅助进程等当前进程退出 → 用新 exe 覆盖 → 重启。

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::proc::{hidden, sys_tool};

/// 当前 exe 的绝对路径（不存在则 None）。
pub fn current_exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// 判断路径是否处于 macOS Gatekeeper App Translocation 只读隔离挂载中。
/// 从下载目录直接双击未拖入「应用程序」的 `.app` 时，macOS 会在只读路径运行，无法原地替换。
pub fn is_macos_translocated(exe: &Path) -> bool {
    exe.to_string_lossy().contains("/AppTranslocation/")
}

fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    if let Ok(m) = std::fs::symlink_metadata(dir) {
        if m.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing to use symlink temp directory",
            ));
        }
    }
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn reject_symlink(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            Err(format!("拒绝操作符号链接路径: {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// 新 exe 的下载临时路径（位于私有用户目录，每个版本一个，重复下载覆盖；清理非法路径字符防遍历）。
pub fn temp_update_exe(version: &str) -> PathBuf {
    let safe_ver: String = version
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe_ver = if safe_ver.is_empty() || safe_ver.chars().all(|c| c == '.' || c == '_') {
        "latest".to_string()
    } else {
        safe_ver
    };
    let ext = if cfg!(target_os = "windows") {
        "exe"
    } else if cfg!(target_os = "macos") {
        "zip"
    } else {
        ""
    };
    let name = if ext.is_empty() {
        format!("ai-launcher-update-{safe_ver}")
    } else {
        format!("ai-launcher-update-{safe_ver}.{ext}")
    };
    let primary = crate::engine::appdata_dir().join("tmp");
    let dir = if ensure_private_dir(&primary).is_ok() {
        primary
    } else {
        let fallback = std::env::temp_dir().join("ai-launcher-tmp");
        let _ = ensure_private_dir(&fallback);
        fallback
    };
    dir.join(name)
}

/// 检查二进制头魔数，防止网络网关/代理返回 200 HTML 错误页覆盖程序。
pub(crate) fn has_valid_exe_magic(head: &[u8]) -> bool {
    #[cfg(target_os = "windows")]
    {
        head.starts_with(b"MZ")
    }
    #[cfg(target_os = "linux")]
    {
        head.starts_with(b"\x7fELF")
    }
    #[cfg(target_os = "macos")]
    {
        // 支持 macOS .app .zip 安装包（PK\x03\x04）及裸 Mach-O / Universal Fat 二进制魔数
        head.starts_with(b"PK\x03\x04")
            || head.starts_with(b"\xcf\xfa\xed\xfe")
            || head.starts_with(b"\xce\xfa\xed\xfe")
            || head.starts_with(b"\xbe\xba\xfe\xca")
            || head.starts_with(b"\xbf\xba\xfe\xca")
            || head.starts_with(b"\xfe\xed\xfa\xce")
            || head.starts_with(b"\xfe\xed\xfa\xcf")
            || head.starts_with(b"\xca\xfe\xba\xbe")
            || head.starts_with(b"\xca\xfe\xba\xbf")
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        !head.is_empty()
    }
}

/// 调用系统原生哈希工具计算文件 SHA-256（小写十六进制），避免引入额外 crate 依赖。
/// 支持格式：GitHub Release API 的 `"sha256:<hex>"` 或纯 64 位十六进制字符串。
/// 返回：`Ok(true)`=哈希一致；`Ok(false)`=无法校验（摘要格式异常，或系统缺少哈希工具），
/// 调用方必须用其它手段兜底（文件大小/魔数）并向用户提示；`Err`=校验失败或输出不可解析。
pub(crate) fn verify_file_sha256(path: &Path, expected_digest: &str) -> Result<bool, String> {
    let norm = expected_digest.trim().to_ascii_lowercase();
    let want = norm.strip_prefix("sha256:").unwrap_or(&norm);
    if want.len() != 64 || !want.chars().all(|c| c.is_ascii_hexdigit()) {
        // 摘要格式异常：无法校验，交由调用方兜底（不再静默当作通过）
        return Ok(false);
    }

    // 按文件大小动态缩放 SHA256 超时：小文件 30s，每增加 1GB 加 15s，最高 600s（防止慢盘校验 GB 级更新包/大模型误超时）
    let size_gb = std::fs::metadata(path)
        .map(|m| m.len() / 1_073_741_824)
        .unwrap_or(0);
    let timeout = Duration::from_secs((30u64.saturating_add(size_gb.saturating_mul(15))).clamp(30, 600));

    #[cfg(target_os = "windows")]
    let (ok, out) = {
        let mut cmd = hidden(sys_tool("certutil"));
        cmd.args(["-hashfile", &path.to_string_lossy(), "SHA256"]);
        crate::system::run_cmd_timeout(cmd, timeout, false)
    };
    #[cfg(target_os = "macos")]
    let (ok, out) = {
        let mut cmd = hidden(sys_tool("shasum"));
        cmd.args(["-a", "256", "--"]).arg(path);
        crate::system::run_cmd_timeout(cmd, timeout, false)
    };
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let (ok, out) = {
        let mut cmd = hidden(sys_tool("sha256sum"));
        cmd.arg("--").arg(path);
        crate::system::run_cmd_timeout(cmd, timeout, false)
    };

    let mut got = if ok {
        out.lines()
            .map(|l| l.trim().replace(' ', "").to_ascii_lowercase())
            .find(|l| l.len() == 64 && l.chars().all(|c| c.is_ascii_hexdigit()))
            .or_else(|| {
                out.split_whitespace()
                    .map(|w| w.trim().trim_start_matches('\\').to_ascii_lowercase())
                    .find(|w| w.len() == 64 && w.chars().all(|c| c.is_ascii_hexdigit()))
            })
    } else {
        None
    };
    if got.is_none() {
        // 系统哈希工具不可用、被拦截或输出格式异常时，回退至内置纯 Rust 流式 SHA-256 校验；
        // 若文件读取本身发生 I/O 错误，必须直接报错，不能伪装成“缺少哈希工具”降级放行。
        let mut f = std::fs::File::open(path)
            .map_err(|e| format!("读取待校验文件失败: {e}"))?;
        let mut hasher = crate::ui::panels::file_hash::Sha256Hasher::new();
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            match std::io::Read::read(&mut f, &mut buf) {
                Ok(0) => break,
                Ok(n) => hasher.update(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("读取待校验文件失败: {e}")),
            }
        }
        got = Some(hasher.finalize_hex());
    }

    match got {
        Some(actual) if actual == want => Ok(true),
        Some(actual) => Err(format!(
            "SHA-256 校验失败（预期 {}…，实际 {}…）",
            want.chars().take(12).collect::<String>(),
            actual.chars().take(12).collect::<String>()
        )),
        None => Err("无法解析系统 SHA-256 校验输出".to_string()),
    }
}

/// 组装 curl 下载参数：`resume == false` 时省略 `-C -`，避免不支持 Range 的代理反复返回 416/curl(33)。
pub(crate) fn build_curl_download_args(part: &Path, url: &str, resume: bool) -> Vec<String> {
    let mut args = vec![
        "-sSL".to_string(),
        "--proto".to_string(),
        "=https".to_string(),
        "--proto-redir".to_string(),
        "=https".to_string(),
        "--fail".to_string(),
        "--connect-timeout".to_string(),
        "15".to_string(),
        "--retry".to_string(),
        "2".to_string(),
        "--retry-delay".to_string(),
        "2".to_string(),
    ];
    if resume {
        args.push("-C".to_string());
        args.push("-".to_string());
    }
    args.push("-o".to_string());
    args.push(part.to_string_lossy().into_owned());
    args.push("--".to_string());
    args.push(url.to_string());
    args
}

/// 若已有断点续传 `.part` 文件的前 4 字节不符合可执行文件/压缩包魔数（例如前次中断写进了网关 HTML 错误页），
/// 直接删除该损坏分片并返回 `true`，避免 `curl -C -` 续传完整大文件后才在末尾校验失败。
pub(crate) fn discard_corrupt_part_magic(part: &Path) -> bool {
    if !part.is_file() {
        return false;
    }
    let mut head = [0u8; 4];
    let n = {
        use std::io::Read;
        std::fs::File::open(part)
            .and_then(|mut f| f.read(&mut head))
            .unwrap_or(0)
    };
    if n >= 4 && !has_valid_exe_magic(&head[..n]) {
        let _ = std::fs::remove_file(part);
        return true;
    }
    false
}

/// 用 curl 下载资产到 dest；校验大小、可执行文件魔数（仅读前 4 字节）与 SHA-256 后
/// 返回 `(写入字节数, 是否跳过了 SHA-256)`。
/// 第二项为 `true` 表示系统缺哈希工具跳过了完整性校验：此时放行以「大小 + 魔数」
/// 双校验都已通过为前提（大小缺失则直接拒绝），调用方应向用户提示未做完整性校验。
pub fn download_asset(
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    expected_digest: Option<&str>,
    proxy: Option<&str>,
) -> Result<(u64, bool), String> {
    let url = url.trim();
    let https_host_ok = url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && url[8..]
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|auth| {
                let host = auth.rsplit_once('@').map(|(_, h)| h).unwrap_or(auth);
                !host.is_empty() && !host.starts_with(':')
            });
    if !https_host_ok {
        return Err(format!("非法下载地址（仅允许 HTTPS）: {url}"));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // 断点续传：先写 .part，curl -C - 从断点继续；只有校验失败（数据损坏）才清理。
    // 网络中断/超时保留 .part，下一次重试或用户重试都从断点继续，不再从零开始。
    let mut part_os = dest.as_os_str().to_os_string();
    part_os.push(".part");
    let part = PathBuf::from(part_os);
    reject_symlink(dest)?;
    reject_symlink(&part)?;
    let trimmed_digest = expected_digest.map(str::trim).filter(|s| !s.is_empty());
    let has_digest = trimmed_digest.is_some();
    let is_valid_cached = |p: &Path, want_sz: Option<u64>| -> bool {
        let has_want_sz = want_sz.is_some_and(|n| n > 0);
        if !has_want_sz && !has_digest {
            return false;
        }
        p.metadata().ok().is_some_and(|m| {
            m.is_file()
                && m.len() > 0
                && want_sz.filter(|&n| n > 0).is_none_or(|want| m.len() == want)
        }) && {
            use std::io::Read;
            let mut head = [0u8; 4];
            std::fs::File::open(p)
                .and_then(|mut f| f.read(&mut head))
                .ok()
                .is_some_and(|n| has_valid_exe_magic(&head[..n]))
        } && match trimmed_digest {
            Some(digest) => match verify_file_sha256(p, digest) {
                Ok(true) => true,
                Ok(false) => has_want_sz,
                Err(_) => false,
            },
            None => true,
        }
    };
    // 若目标文件已存在但大小/魔数/哈希无效（如历史残缺或损坏缓存），先删掉以便下方复用 .part 或重新下载，
    // 而不是跳过下载后在末尾校验直接报错退出；若已存在且有效，顺带清理残留 .part。
    if dest.exists() {
        if is_valid_cached(dest, expected_size) {
            let _ = std::fs::remove_file(&part);
        } else {
            let _ = std::fs::remove_file(dest);
        }
    }
    // 上次下载字节已写满但未来得及改名（进程被杀/断电）：此时 dest 已确认不存在（或无效已删），
    // 先校验 .part 魔数与 SHA-256，有效才补改名进下方校验；若 .part 损坏则直接删除以触发重下，
    // 避免把同大小损坏分片提升为 dest 后跳过下载直接报错。
    if !dest.exists() {
        if let Some(want) = expected_size.filter(|&n| n > 0) {
            if part.is_file() {
                let part_sz = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                if part_sz == want {
                    if is_valid_cached(&part, Some(want)) {
                        let _ = std::fs::rename(&part, dest);
                    } else {
                        let _ = std::fs::remove_file(&part);
                    }
                } else if part_sz > want {
                    let _ = std::fs::remove_file(&part);
                }
            }
        } else if has_digest && part.is_file() && is_valid_cached(&part, None) {
            // 未提供预期文件大小但提供了 SHA-256 摘要：若 .part 已完整且通过魔数+哈希校验，直接提升为 dest，
            // 避免 curl -C - 对已完整分片请求 Range 触发 416 后删片从零重下。
            let _ = std::fs::rename(&part, dest);
        }
    }
    if !dest.exists() {
        let _ = discard_corrupt_part_magic(&part);
    }
    let mut verified_part_hash: Option<bool> = None;
    if !dest.exists() {
        // 两端都用 curl：Windows 10 1803+ 自带 System32\curl.exe，且 curl 会
        // 正确读取 HTTPS_PROXY 环境变量。公开 Release 资产下载不附加认证头，
        // 既避免凭据暴露在命令行，也防止重定向到对象存储时触发 400 拒绝。
        // 最多 3 次尝试，默认断点续传；若服务端/代理不支持 Range（416 / curl 33），删除分片并关闭 -C - 重下。
        let mut last_err = String::from("下载失败（未执行）");
        let mut downloaded = false;
        let mut disable_resume = false;
        let proxy_clean: Option<String> = proxy
            .map(|s| s.chars().filter(|c| !c.is_control()).collect::<String>())
            .map(|s| s.trim().to_string())
            .filter(|s| crate::config::is_valid_proxy_url(s));
        for _attempt in 0..3u32 {
            reject_symlink(dest)?;
            reject_symlink(&part)?;
            let _ = discard_corrupt_part_magic(&part);
            let mut cmd = hidden(sys_tool("curl"));
            cmd.args(build_curl_download_args(&part, url, !disable_resume));
            if let Some(ref p) = proxy_clean {
                cmd.env_remove("ALL_PROXY")
                    .env_remove("all_proxy")
                    .env_remove("NO_PROXY")
                    .env_remove("no_proxy")
                    .env("HTTPS_PROXY", p)
                    .env("https_proxy", p)
                    .env("HTTP_PROXY", p)
                    .env("http_proxy", p);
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
            let (ok, out) = crate::system::run_cmd_timeout(
                cmd,
                Duration::from_secs(DOWNLOAD_TIMEOUT_SECS),
                true,
            );
            if ok {
                let part_len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                let size_bad = part_len == 0
                    || expected_size
                        .filter(|&n| n > 0)
                        .is_some_and(|want| part_len != want);
                let magic_bad = if part_len > 0 {
                    use std::io::Read;
                    let mut h = [0u8; 4];
                    let nr = std::fs::File::open(&part)
                        .and_then(|mut f| f.read(&mut h))
                        .unwrap_or(0);
                    !has_valid_exe_magic(&h[..nr])
                } else {
                    true
                };
                if size_bad || magic_bad {
                    let _ = std::fs::remove_file(&part);
                    disable_resume = true;
                    last_err = if part_len == 0 {
                        "下载的文件为空".to_string()
                    } else if magic_bad {
                        "下载文件不是有效的可执行程序（可能被网络网关拦截）".to_string()
                    } else {
                        format!(
                            "文件大小不匹配（预期 {} B，实际 {} B）",
                            expected_size.unwrap_or(0),
                            part_len
                        )
                    };
                    continue;
                }
                if let Some(digest) = trimmed_digest {
                    match verify_file_sha256(&part, digest) {
                        Ok(checked) => verified_part_hash = Some(checked),
                        Err(e) => {
                            let _ = std::fs::remove_file(&part);
                            disable_resume = true;
                            verified_part_hash = None;
                            last_err = e;
                            continue;
                        }
                    }
                }
                reject_symlink(&part)?;
                reject_symlink(dest)?;
                if dest.exists() {
                    let _ = std::fs::remove_file(dest);
                }
                match std::fs::rename(&part, dest) {
                    Ok(_) => {
                        downloaded = true;
                        break;
                    }
                    Err(e) => last_err = format!("写入下载文件失败: {}", e),
                }
            } else {
                let detail = out.trim();
                let range_err = crate::model_hub::is_curl_range_retryable(
                    if !disable_resume { 0 } else { 1 },
                    None,
                    detail,
                );
                let oversized = expected_size
                    .filter(|&n| n > 0)
                    .is_some_and(|want| {
                        std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0) > want
                    });
                if range_err {
                    disable_resume = true;
                }
                if range_err || oversized {
                    let _ = std::fs::remove_file(&part);
                }
                last_err = if detail.is_empty() {
                    "下载失败（进程无输出或超时）".to_string()
                } else {
                    format!("下载失败: {}", detail)
                };
            }
        }
        if !downloaded {
            return Err(last_err);
        }
    }

    let meta = dest.metadata().map_err(|e| e.to_string())?;
    if meta.len() == 0 {
        let _ = std::fs::remove_file(dest);
        return Err("下载的文件为空".to_string());
    }
    if let Some(want) = expected_size.filter(|&n| n > 0) {
        if meta.len() != want {
            let _ = std::fs::remove_file(dest);
            return Err(format!("文件大小不匹配（预期 {want} B，实际 {} B）", meta.len()));
        }
    }
    // 仅读前 4 字节校验魔数，避免把完整可执行文件整包读入内存
    let mut head = [0u8; 4];
    let n_read = {
        use std::io::Read;
        let mut f = std::fs::File::open(dest).map_err(|e| e.to_string())?;
        f.read(&mut head).map_err(|e| e.to_string())?
    };
    if !has_valid_exe_magic(&head[..n_read]) {
        let _ = std::fs::remove_file(dest);
        return Err("下载文件不是有效的可执行程序（可能被网络网关拦截）".to_string());
    }
    let mut hash_skipped = false;
    if let Some(digest) = trimmed_digest {
        let hash_res = match verified_part_hash {
            Some(checked) => Ok(checked),
            None => verify_file_sha256(dest, digest),
        };
        match hash_res {
            Ok(true) => {}
            Ok(false) => {
                // 缺哈希工具/摘要异常：仅当大小校验确实执行过才兜底放行
                // （魔数校验在上方已强制通过，不通过早已返回 Err）
                if expected_size.filter(|&n| n > 0).is_none() {
                    let _ = std::fs::remove_file(dest);
                    return Err(crate::i18n::t(
                        "无法校验文件完整性：系统缺少哈希工具，且没有预期文件大小可供核对",
                    )
                    .to_string());
                }
                hash_skipped = true;
            }
            Err(e) => {
                let _ = std::fs::remove_file(dest);
                return Err(e);
            }
        }
    }
    Ok((meta.len(), hash_skipped))
}

/// 构造 Windows 更新辅助 PowerShell 脚本（纯函数，便于单测）。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn build_windows_update_script(pid: u32, tmp_s: &str, exe_s: &str) -> String {
    format!(
        "$targetPid = {pid}; \
         for ($w = 0; $w -lt 150; $w++) {{ \
           if (-not (Get-Process -Id $targetPid -ErrorAction SilentlyContinue)) {{ break }}; \
           Start-Sleep -Milliseconds 400 \
         }}; \
         $bak = '{exe}.old'; \
         Remove-Item -Force -LiteralPath $bak -ErrorAction SilentlyContinue; \
         $moved = $false; \
         for ($i = 0; $i -lt 15; $i++) {{ \
           try {{ Move-Item -Force -LiteralPath '{exe}' -Destination $bak -ErrorAction Stop; $moved = $true; break }} \
           catch {{ Start-Sleep -Milliseconds 300 }} \
         }}; \
         $replaced = $false; \
         if ($moved) {{ \
           try {{ \
             Copy-Item -Force -LiteralPath '{tmp}' -Destination '{exe}' -ErrorAction Stop; \
             $replaced = $true; \
             Remove-Item -Force -LiteralPath '{tmp}' -ErrorAction SilentlyContinue \
           }} catch {{ \
             Remove-Item -Force -LiteralPath '{exe}' -ErrorAction SilentlyContinue; \
             Remove-Item -Force -LiteralPath '{tmp}' -ErrorAction SilentlyContinue; \
             if (Test-Path -LiteralPath $bak) {{ Move-Item -Force -LiteralPath $bak -Destination '{exe}' -ErrorAction SilentlyContinue }} \
           }} \
         }} else {{ \
           Remove-Item -Force -LiteralPath '{tmp}' -ErrorAction SilentlyContinue \
         }}; \
         try {{ \
           Start-Process -FilePath '{exe}' -ErrorAction Stop; \
           if ($replaced) {{ Remove-Item -Force -LiteralPath $bak -ErrorAction SilentlyContinue }} \
         }} catch {{ \
           if ($replaced -and $moved -and (Test-Path -LiteralPath $bak)) {{ \
             Remove-Item -Force -LiteralPath '{exe}' -ErrorAction SilentlyContinue; \
             Move-Item -Force -LiteralPath $bak -Destination '{exe}' -ErrorAction SilentlyContinue \
           }}; \
           Start-Sleep -Milliseconds 500; \
           Start-Process -FilePath '{exe}' -ErrorAction SilentlyContinue \
         }}",
        pid = pid,
        tmp = tmp_s.replace('\'', "''"),
        exe = exe_s.replace('\'', "''"),
    )
}

/// 构造 Unix (Linux/macOS) 更新辅助 sh 脚本（纯函数，便于单测）。
/// - 当 `tmp_s` 为 `.zip` 且当前进程运行在 macOS `.app` 包内时，解压并用新 `.app` 整体替换旧 `.app` 后通过 `open -n` 重启（失败自动回滚）。
/// - 当 `tmp_s` 为 `.zip` 但当前是裸二进制时，从解压出的 `.app/Contents/MacOS/ai-launcher` 提取可执行文件替换。
/// - 其他情况（Linux 裸二进制）直接替换并后台启动，短等 0.5s 用 `kill -0` 验活，失败自动回滚。
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn build_unix_update_script(pid: u32, tmp_s: &str, exe_s: &str) -> String {
    let tmp_q = tmp_s.replace('\'', "'\\''");
    let exe_q = exe_s.replace('\'', "'\\''");

    if tmp_s.to_ascii_lowercase().ends_with(".zip") {
        let zip_check = "zip_safe() { \
            if ( [ \"$(uname)\" != \"Darwin\" ] || xcode-select -p >/dev/null 2>&1 ) && command -v python3 >/dev/null 2>&1 && python3 -c 'import zipfile' >/dev/null 2>&1; then \
              python3 -c 'import sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); bad=any((not i.filename) or i.filename.startswith((\"/\",\"\\\\\")) or (len(i.filename)>=2 and i.filename[1]==\":\" and i.filename[0].isalpha()) or (\"..\" in i.filename.replace(\"\\\\\",\"/\").split(\"/\")) or (((i.external_attr>>16)&0o170000)==0o120000) for i in z.infolist()); sys.exit(1 if bad else 0)' \"$1\" 2>/dev/null; \
            elif command -v unzip >/dev/null 2>&1; then \
              _zl=$(unzip -Z -1 \"$1\" 2>/dev/null) || return 1; \
              [ -n \"$_zl\" ] || return 1; \
              _zll=$(unzip -Z -l \"$1\" 2>/dev/null) || return 1; \
              ! printf '%s\\n' \"$_zl\" | grep -qE '^(/|\\\\|[A-Za-z]:)|(^|[/\\\\])\\.\\.([/\\\\]|$)' && \
              ! printf '%s\\n' \"$_zll\" | grep -qE '^l'; \
            else \
              return 1; \
            fi; \
          }; ";
        if let Some(app_bundle) = crate::engine::macos_app_bundle_root(Path::new(exe_s)) {
            let app_q = app_bundle.to_string_lossy().replace('\'', "'\\''");
            let log_q = crate::engine::appdata_dir()
                .join("update.log")
                .to_string_lossy()
                .replace('\'', "'\\''");
            return format!(
                "trap '' HUP; \
                 log='{log}'; mkdir -p \"$(dirname \"$log\")\" 2>/dev/null || true; \
                 exec >>\"$log\" 2>&1; \
                 printf -- '--- update start %s pid=%s app=%s ---\\n' \"$(date)\" '{pid}' '{app}'; \
                 w=0; while kill -0 {pid} 2>/dev/null && [ $w -lt 200 ]; do sleep 0.3; w=$((w+1)); done; \
                 sleep 0.4; \
                 {zip_check}\
                 stage=\"$(mktemp -d /tmp/ai-launcher-upd.XXXXXX)\"; \
                 if [ -n \"$stage\" ] && [ -d \"$stage\" ] && zip_safe '{tmp}' && (ditto -x -k '{tmp}' \"$stage\" || unzip -qo '{tmp}' -d \"$stage\"); then \
                   newapp=\"\"; \
                   for c in \"$stage\"/*.app \"$stage\"/*/*.app; do \
                     case \"$c\" in *\"__MACOSX\"*) continue ;; esac; \
                     if [ -d \"$c\" ] && [ -f \"$c/Contents/MacOS/ai-launcher\" ]; then newapp=\"$c\"; break; fi; \
                   done; \
                   if [ -n \"$newapp\" ]; then \
                     chmod 755 \"$newapp/Contents/MacOS/ai-launcher\" 2>/dev/null || true; \
                     xattr -dr com.apple.quarantine \"$newapp\" 2>/dev/null || true; \
                     bak='{app}.old'; \
                     bak_dir=\"\"; \
                     replaced=0; \
                     elevated=0; \
                     rm -rf \"$bak\" 2>/dev/null || true; \
                     if mv -f '{app}' \"$bak\" 2>/dev/null; then \
                       if mv -f \"$newapp\" '{app}' 2>/dev/null || ditto \"$newapp\" '{app}'; then \
                         replaced=1; \
                       else \
                         rm -rf '{app}' 2>/dev/null || true; \
                         mv -f \"$bak\" '{app}' 2>/dev/null || true; \
                       fi; \
                     else \
                       echo \"direct replace failed, requesting macOS administrator privileges\"; \
                       bak_dir=\"$(mktemp -d /tmp/ai-launcher-old.XXXXXX)\"; \
                       if [ -n \"$bak_dir\" ] && [ -d \"$bak_dir\" ]; then \
                         bak=\"$bak_dir/old.app\"; \
                         uid=\"$(id -u)\"; gid=\"$(id -g)\"; \
                         if osascript -e 'on run argv' -e 'set p_bak to quoted form of (item 1 of argv)' -e 'set p_app to quoted form of (item 2 of argv)' -e 'set p_new to quoted form of (item 3 of argv)' -e 'set p_own to quoted form of (item 4 of argv)' -e 'do shell script (\"rm -rf \" & p_bak & \" && mv -f \" & p_app & \" \" & p_bak & \" && if mv -f \" & p_new & \" \" & p_app & \" 2>/dev/null || ditto \" & p_new & \" \" & p_app & \"; then xattr -dr com.apple.quarantine \" & p_app & \" 2>/dev/null || true; chown -R \" & p_own & \" \" & p_bak & \" 2>/dev/null || true; else rm -rf \" & p_app & \" 2>/dev/null || true; (mv -f \" & p_bak & \" \" & p_app & \" 2>/dev/null || ditto \" & p_bak & \" \" & p_app & \" 2>/dev/null || true); exit 1; fi\") with administrator privileges' -e 'end run' \"$bak\" '{app}' \"$newapp\" \"$uid:$gid\"; then \
                           replaced=1; \
                           elevated=1; \
                         else \
                           rm -rf \"$bak_dir\" 2>/dev/null || true; \
                           bak_dir=\"\"; \
                         fi; \
                       else \
                         echo \"failed to create temp backup directory\"; \
                       fi; \
                     fi; \
                     if [ \"$replaced\" = \"1\" ]; then \
                       rm -f '{tmp}'; rm -rf \"$stage\"; \
                       touch '{app}' 2>/dev/null || true; \
                       /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f '{app}' 2>/dev/null || true; \
                       if open -n '{app}'; then \
                         if [ -n \"$bak_dir\" ]; then rm -rf \"$bak_dir\" 2>/dev/null || true; else rm -rf \"$bak\" 2>/dev/null || true; fi; \
                         echo \"update ok\"; \
                       else \
                         echo \"open new app failed, rolling back\"; \
                         if [ \"$elevated\" = \"1\" ]; then \
                           if osascript -e 'on run argv' -e 'set p_bak to quoted form of (item 1 of argv)' -e 'set p_app to quoted form of (item 2 of argv)' -e 'do shell script (\"rm -rf \" & p_app & \" && (mv -f \" & p_bak & \" \" & p_app & \" 2>/dev/null || ditto \" & p_bak & \" \" & p_app & \")\") with administrator privileges' -e 'end run' \"$bak\" '{app}'; then \
                             if [ -n \"$bak_dir\" ]; then rm -rf \"$bak_dir\" 2>/dev/null || true; fi; \
                           else \
                             echo \"rollback failed or canceled; backup preserved at $bak_dir\"; \
                           fi; \
                         else \
                           rm -rf '{app}' 2>/dev/null || true; \
                           if mv -f \"$bak\" '{app}' 2>/dev/null; then \
                             if [ -n \"$bak_dir\" ]; then rm -rf \"$bak_dir\" 2>/dev/null || true; fi; \
                           else \
                             echo \"rollback failed; backup preserved at $bak\"; \
                           fi; \
                         fi; \
                         open -n '{app}' || true; \
                       fi; \
                     else \
                       echo \"replace failed, reopening existing app\"; \
                       rm -f '{tmp}'; rm -rf \"$stage\"; \
                       if [ -n \"$bak_dir\" ]; then rm -rf \"$bak_dir\" 2>/dev/null || true; fi; \
                       open -n '{app}' || true; \
                     fi; \
                   else \
                     echo \"valid .app not found inside zip\"; \
                     rm -f '{tmp}'; rm -rf \"$stage\"; \
                     open -n '{app}' || true; \
                   fi; \
                 else \
                   echo \"failed to extract zip\"; \
                   rm -f '{tmp}'; rm -rf \"$stage\"; \
                   open -n '{app}' || true; \
                 fi",
                pid = pid,
                tmp = tmp_q,
                app = app_q,
                log = log_q,
            );
        }

        // 裸二进制从 macOS .zip 中提取内部可执行文件替换
        return format!(
            "trap '' HUP; w=0; while kill -0 {pid} 2>/dev/null && [ $w -lt 200 ]; do sleep 0.3; w=$((w+1)); done; \
             {zip_check}\
             stage=\"$(mktemp -d /tmp/ai-launcher-upd.XXXXXX)\"; \
             bak='{exe}.old'; rm -f \"$bak\"; \
             if [ -n \"$stage\" ] && [ -d \"$stage\" ] && zip_safe '{tmp}' && (ditto -x -k '{tmp}' \"$stage\" 2>/dev/null || unzip -qo '{tmp}' -d \"$stage\" 2>/dev/null); then \
               newbin=\"$(find \"$stage\" -maxdepth 5 -not -path '*/__MACOSX/*' -path '*/Contents/MacOS/ai-launcher' -type f | head -n 1)\"; \
               if [ -n \"$newbin\" ] && cp -f \"$newbin\" '{exe}.new' && chmod +x '{exe}.new'; then \
                 xattr -d com.apple.quarantine '{exe}.new' 2>/dev/null || true; \
                 if cp -f '{exe}' \"$bak\" 2>/dev/null && mv -f '{exe}.new' '{exe}'; then \
                   rm -f '{tmp}'; rm -rf \"$stage\"; \
                   nohup '{exe}' >/dev/null 2>&1 & newpid=$!; \
                   sleep 0.5; \
                   if kill -0 \"$newpid\" 2>/dev/null; then \
                     rm -f \"$bak\"; \
                   else \
                     mv -f \"$bak\" '{exe}' 2>/dev/null || true; \
                     nohup '{exe}' >/dev/null 2>&1 & \
                   fi; \
                 else \
                   rm -f '{exe}.new' '{tmp}' \"$bak\"; rm -rf \"$stage\"; \
                   nohup '{exe}' >/dev/null 2>&1 & \
                 fi; \
               else \
                 rm -f '{exe}.new' '{tmp}'; rm -rf \"$stage\"; \
                 nohup '{exe}' >/dev/null 2>&1 & \
               fi; \
             else \
               rm -f '{tmp}'; rm -rf \"$stage\"; \
               nohup '{exe}' >/dev/null 2>&1 & \
             fi",
            pid = pid,
            tmp = tmp_q,
            exe = exe_q,
        );
    }

    format!(
        "trap '' HUP; w=0; while kill -0 {pid} 2>/dev/null && [ $w -lt 200 ]; do sleep 0.3; w=$((w+1)); done; \
         bak='{exe}.old'; rm -f \"$bak\"; \
         if cp -f '{tmp}' '{exe}.new' && chmod +x '{exe}.new'; then \
           xattr -d com.apple.quarantine '{exe}.new' 2>/dev/null || true; \
           if cp -f '{exe}' \"$bak\" 2>/dev/null && mv -f '{exe}.new' '{exe}'; then \
             rm -f '{tmp}'; \
             nohup '{exe}' >/dev/null 2>&1 & newpid=$!; \
             sleep 0.5; \
             if kill -0 \"$newpid\" 2>/dev/null; then \
               rm -f \"$bak\"; \
             else \
               mv -f \"$bak\" '{exe}' 2>/dev/null || true; \
               nohup '{exe}' >/dev/null 2>&1 & \
             fi; \
           else \
             rm -f '{exe}.new' '{tmp}' \"$bak\"; \
             nohup '{exe}' >/dev/null 2>&1 & \
           fi; \
         else \
           rm -f '{exe}.new' '{tmp}'; \
           nohup '{exe}' >/dev/null 2>&1 & \
         fi",
        pid = pid,
        tmp = tmp_q,
        exe = exe_q,
    )
}

/// 为当前进程 spawn 一个辅助进程：等本进程退出 → 用新 exe 覆盖 → 启动新 exe。
pub fn spawn_helper(tmp_exe: &Path, current_exe: &Path) -> std::io::Result<()> {
    if cfg!(target_os = "macos") && is_macos_translocated(current_exe) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            crate::i18n::t("当前应用正运行在 macOS 隔离只读路径，请先将 AI Launcher.app 拖入「应用程序」文件夹后再更新"),
        ));
    }
    let pid = std::process::id();
    let tmp_s = tmp_exe.to_string_lossy().to_string();
    let exe_s = current_exe.to_string_lossy().to_string();

    #[cfg(target_os = "windows")]
    {
        let ps = build_windows_update_script(pid, &tmp_s, &exe_s);
        let mut cmd = hidden(sys_tool("powershell"));
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        crate::proc::spawn_and_reap(&mut cmd)?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::process::CommandExt;
        let sh = build_unix_update_script(pid, &tmp_s, &exe_s);
        let mut cmd = hidden(sys_tool("sh"));
        cmd.args(["-c", &sh])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0);
        crate::proc::spawn_and_reap(&mut cmd)?;
    }
    Ok(())
}

/// 下载最长时间（秒）。
pub const DOWNLOAD_TIMEOUT_SECS: u64 = 900;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_magic_validation() {
        assert!(!has_valid_exe_magic(b""));
        assert!(!has_valid_exe_magic(b"<!DOCTYPE html><html>502</html>"));
        #[cfg(target_os = "windows")]
        {
            assert!(has_valid_exe_magic(b"MZ\x90\x00"));
            assert!(!has_valid_exe_magic(b"\x7fELF\x02\x01"));
        }
        #[cfg(target_os = "linux")]
        {
            assert!(has_valid_exe_magic(b"\x7fELF\x02\x01"));
            assert!(!has_valid_exe_magic(b"MZ\x90\x00"));
        }
        #[cfg(target_os = "macos")]
        {
            assert!(has_valid_exe_magic(b"PK\x03\x04"));
            assert!(has_valid_exe_magic(b"\xcf\xfa\xed\xfe"));
            assert!(has_valid_exe_magic(b"\xce\xfa\xed\xfe"));
            assert!(has_valid_exe_magic(b"\xca\xfe\xba\xbe"));
            assert!(!has_valid_exe_magic(b"MZ\x90\x00"));
        }
    }

    #[test]
    fn temp_update_exe_sanitizes_version() {
        let dirty = ["a", "b", "1.2.6"].join("/");
        let p = temp_update_exe(&dirty);
        let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert!(!fname.contains('/'));
        assert!(!fname.contains('\\'));
        assert!(fname.starts_with("ai-launcher-update-"));
    }

    #[test]
    fn download_asset_requires_https() {
        let dest = temp_update_exe("http-reject-test");
        for bad_url in [
            format!("{}{}", "http://", "localhost/ai-launcher"),
            format!("{}{}", "https://", "user@:443/ai-launcher"),
            format!("{}{}", "https://", "user@/ai-launcher"),
        ] {
            let err = download_asset(&bad_url, &dest, None, None, None).unwrap_err();
            assert!(err.contains("HTTPS"), "应拒绝非法 URL: {bad_url}");
        }
    }

    #[test]
    fn download_asset_promotes_completed_part_over_corrupt_dest_and_accepts_uppercase_https() {
        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dest = std::env::temp_dir().join(format!("ai-launcher-upd-test-{}-{}.bin", std::process::id(), tag));
        let mut part_os = dest.as_os_str().to_os_string();
        part_os.push(".part");
        let part = PathBuf::from(part_os);
        #[cfg(target_os = "windows")]
        let valid_bytes: &[u8] = b"MZ\x90\x00valid";
        #[cfg(target_os = "linux")]
        let valid_bytes: &[u8] = b"\x7fELFvalid";
        #[cfg(target_os = "macos")]
        let valid_bytes: &[u8] = b"PK\x03\x04valid";
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        let valid_bytes: &[u8] = b"valid-bin";

        std::fs::write(&dest, b"<html>502</html>").unwrap();
        std::fs::write(&part, valid_bytes).unwrap();
        let (sz, skipped) = download_asset(
            "HTTPS://example.invalid/ai-launcher",
            &dest,
            Some(valid_bytes.len() as u64),
            None,
            None,
        )
        .expect("should promote valid .part over corrupt dest without hitting network");
        assert_eq!(sz, valid_bytes.len() as u64);
        assert!(!skipped);
        assert!(!part.exists());
        assert_eq!(std::fs::read(&dest).unwrap(), valid_bytes);
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn sha256_verification_roundtrip() {
        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let p = std::env::temp_dir().join(format!("ai-launcher-sha-{}-{}.bin", std::process::id(), tag));
        std::fs::write(&p, b"abc").unwrap();
        // SHA-256("abc") = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
        let valid = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(verify_file_sha256(&p, valid), Ok(true));
        let valid_upper = "SHA256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert_eq!(verify_file_sha256(&p, valid_upper), Ok(true));
        let bad = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
        assert!(verify_file_sha256(&p, bad).is_err());
        // 摘要格式异常 => 无法校验（Ok(false)），由调用方兜底，不再当作校验通过
        assert_eq!(verify_file_sha256(&p, "not-a-sha256"), Ok(false));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn update_helper_scripts_have_bounded_wait_and_liveness_check() {
        let sh = build_unix_update_script(42, "/tmp/new-bin", "/usr/local/bin/ai-launcher");
        assert!(sh.contains("trap '' HUP"), "Unix 更新脚本应忽略 SIGHUP: {sh}");
        assert!(sh.contains("newpid=$!"), "Unix 更新脚本应记录新进程 PID: {sh}");
        assert!(
            sh.contains("if kill -0 \"$newpid\" 2>/dev/null; then"),
            "Unix 更新脚本应验活而非使用 if cmd & then: {sh}"
        );
        assert!(sh.contains("[ $w -lt 200 ]"), "Unix 更新脚本应有等待上限: {sh}");

        let ps = build_windows_update_script(42, r"C:\Temp\new.exe", r"C:\App\ai-launcher.exe");
        assert!(
            ps.contains("for ($w = 0; $w -lt 150; $w++)"),
            "Windows 更新脚本应有等待上限: {ps}"
        );
        assert!(
            ps.contains("} else { Remove-Item -Force -LiteralPath 'C:\\Temp\\new.exe'"),
            "Windows 更新脚本在移动旧文件失败时也应清理临时文件: {ps}"
        );
    }

    #[test]
    fn macos_app_bundle_detection_and_zip_update_scripts() {
        let app_exe = Path::new("/Applications/AI Launcher.app/Contents/MacOS/ai-launcher");
        assert_eq!(
            crate::engine::macos_app_bundle_root(app_exe),
            Some(PathBuf::from("/Applications/AI Launcher.app"))
        );
        assert_eq!(
            crate::engine::macos_app_bundle_root(Path::new("/usr/local/bin/ai-launcher")),
            None
        );
        assert_eq!(
            crate::engine::macos_app_bundle_root(Path::new("/tmp/foo/Contents/MacOS/ai-launcher")),
            None
        );

        assert!(is_macos_translocated(Path::new(
            "/private/var/folders/xx/yy/T/AppTranslocation/ABC/d/AI Launcher.app/Contents/MacOS/ai-launcher"
        )));
        assert!(!is_macos_translocated(app_exe));

        let app_sh = build_unix_update_script(
            99,
            "/tmp/ai-launcher-update-1.3.4.zip",
            "/Applications/AI Launcher.app/Contents/MacOS/ai-launcher",
        );
        assert!(app_sh.contains("trap '' HUP"), "更新助手应忽略 SIGHUP: {app_sh}");
        assert!(app_sh.contains("ditto -x -k"), "应使用 ditto 解压 .app zip: {app_sh}");
        assert!(app_sh.contains("__MACOSX"), "应排除 __MACOSX 元数据目录: {app_sh}");
        assert!(app_sh.contains("xattr -dr com.apple.quarantine"), "应递归清除隔离属性: {app_sh}");
        assert!(app_sh.contains("osascript"), "无写权限时应支持提权替换: {app_sh}");
        assert!(
            app_sh.contains(r#"(mv -f " & p_bak & " " & p_app & " 2>/dev/null || ditto " & p_bak & " " & p_app & " 2>/dev/null || true); exit 1; fi"#),
            "提权替换中途失败应在管理员权限内支持跨卷 ditto 回滚: {app_sh}"
        );
        assert!(app_sh.contains("'/Applications/AI Launcher.app'"), "应替换整个 .app 包: {app_sh}");
        assert!(app_sh.contains("open -n '/Applications/AI Launcher.app'"), "应使用 open -n 重启 .app: {app_sh}");

        // 含 $ / " 的 .app 路径在日志头中也必须被单引号安全包裹，不能触发双引号内变量展开或语法错误
        let special_sh = build_unix_update_script(
            99,
            "/tmp/ai-launcher-update-1.3.4.zip",
            r#"/Applications/My "$App".app/Contents/MacOS/ai-launcher"#,
        );
        assert!(
            special_sh.contains(r#"printf -- '--- update start %s pid=%s app=%s ---\n' "$(date)" '99' '/Applications/My "$App".app'"#),
            "日志头应使用 printf 与单引号包裹 app 路径: {special_sh}"
        );

        let cli_sh = build_unix_update_script(
            99,
            "/tmp/ai-launcher-update-1.3.4.zip",
            "/usr/local/bin/ai-launcher",
        );
        assert!(cli_sh.contains("Contents/MacOS/ai-launcher"), "裸二进制应从 zip 中提取内部二进制: {cli_sh}");
        assert!(cli_sh.contains("__MACOSX"), "裸二进制提取也应排除 __MACOSX: {cli_sh}");
        assert!(cli_sh.contains("newpid=$!"), "裸二进制更新应验活回滚: {cli_sh}");
    }

    #[test]
    fn curl_download_args_toggle_resume() {
        let part = Path::new("/tmp/ai-launcher-update.part");
        let url = "https://cdn.invalid/ai-launcher.zip";
        let with_resume = build_curl_download_args(part, url, true);
        assert!(with_resume.windows(2).any(|w| w == ["--connect-timeout", "15"]));
        assert!(with_resume.windows(2).any(|w| w == ["-C", "-"]));
        assert_eq!(with_resume.last().map(String::as_str), Some(url));

        let no_resume = build_curl_download_args(part, url, false);
        assert!(no_resume.windows(2).any(|w| w == ["--connect-timeout", "15"]));
        assert!(!no_resume.iter().any(|a| a == "-C"));
        assert_eq!(no_resume.last().map(String::as_str), Some(url));
    }

    #[test]
    fn download_asset_ignores_whitespace_only_digest() {
        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dest = std::env::temp_dir().join(format!(
            "ai-launcher-ws-digest-{}-{}.bin",
            std::process::id(),
            tag
        ));
        #[cfg(target_os = "windows")]
        let valid_bytes: &[u8] = b"MZ\x90\x00ws";
        #[cfg(target_os = "linux")]
        let valid_bytes: &[u8] = b"\x7fELFws";
        #[cfg(target_os = "macos")]
        let valid_bytes: &[u8] = b"PK\x03\x04ws";
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        let valid_bytes: &[u8] = b"valid-ws";

        std::fs::write(&dest, valid_bytes).unwrap();
        let (sz, skipped) = download_asset(
            "https://example.invalid/ai-launcher",
            &dest,
            Some(valid_bytes.len() as u64),
            Some("   \t  "),
            None,
        )
        .expect("空白摘要不应触发哈希校验跳过或失败");
        assert_eq!(sz, valid_bytes.len() as u64);
        assert!(!skipped, "纯空白摘要应视为未提供摘要，而非 hash_skipped=true");
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn discard_corrupt_part_magic_removes_html_and_keeps_valid() {
        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let bad = std::env::temp_dir().join(format!("ai-launcher-bad-part-{}-{}.part", std::process::id(), tag));
        std::fs::write(&bad, b"<!DOCTYPE html>502").unwrap();
        assert!(discard_corrupt_part_magic(&bad));
        assert!(!bad.exists());

        let good = std::env::temp_dir().join(format!("ai-launcher-good-part-{}-{}.part", std::process::id(), tag));
        #[cfg(target_os = "windows")]
        let valid_prefix: &[u8] = b"MZ\x90\x00partial";
        #[cfg(target_os = "linux")]
        let valid_prefix: &[u8] = b"\x7fELFpartial";
        #[cfg(target_os = "macos")]
        let valid_prefix: &[u8] = b"PK\x03\x04partial";
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        let valid_prefix: &[u8] = b"valid";
        std::fs::write(&good, valid_prefix).unwrap();
        assert!(!discard_corrupt_part_magic(&good));
        assert!(good.exists());
        let _ = std::fs::remove_file(&good);
    }

    /// 真实下载 v1.2.3 的 Windows 资产（网络用例，默认跳过）。
    /// 运行: cargo test -- --ignored real_download
    #[test]
    #[ignore]
    fn real_download() {
        let url = "https://github.com/jianonline/ai-launcher/releases/download/v1.2.3/ai-launcher.exe";
        let dest = temp_update_exe("1.2.3");
        let (n, _skipped) = download_asset(url, &dest, None, None, None).expect("download failed");
        assert!(n > 1_000_000, "downloaded suspiciously small: {n}");
        let bytes = std::fs::read(&dest).unwrap();
        assert!(bytes.len() > 1_000_000);
        // MZ header sanity check for the Windows exe
        assert_eq!(bytes[0], b'M');
        assert_eq!(bytes[1], b'Z');
        let _ = std::fs::remove_file(&dest);
    }
}
