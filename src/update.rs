//! 自动更新：下载资产 → 辅助进程等当前进程退出 → 用新 exe 覆盖 → 重启。

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::proc::{hidden, sys_tool};

/// 当前 exe 的绝对路径（不存在则 None）。
pub fn current_exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// 新 exe 的下载临时路径（每个版本一个，重复下载覆盖）。
pub fn temp_update_exe(version: &str) -> PathBuf {
    let ext = if cfg!(target_os = "windows") { "exe" } else { "" };
    let name = if ext.is_empty() {
        format!("ai-launcher-update-{version}")
    } else {
        format!("ai-launcher-update-{version}.{ext}")
    };
    std::env::temp_dir().join(name)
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
        head.starts_with(b"\xfe\xed\xfa\xce")
            || head.starts_with(b"\xfe\xed\xfa\xcf")
            || head.starts_with(b"\xca\xfe\xba\xbe")
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        !head.is_empty()
    }
}

/// 用 curl 下载资产到 dest；校验大小与可执行文件魔数后返回写入字节数。
pub fn download_asset(
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    token: Option<&str>,
    proxy: Option<&str>,
) -> Result<u64, String> {
    if !url.starts_with("http") {
        return Err(format!("非法下载地址: {url}"));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }

    // 两端都用 curl：Windows 10 1803+ 自带 System32\curl.exe，且 curl 会
    // 正确读取 HTTPS_PROXY 环境变量（PowerShell 的 Invoke-WebRequest 在
    // 部分系统上不认环境变量，会绕过代理）。
    let mut cmd = hidden(sys_tool("curl"));
    cmd.args([
        "-sL", "--fail", "--retry", "2", "--retry-delay", "2",
        "--max-time", "290",
    ]);
    if let Some(t) = token.filter(|s| !s.is_empty()) {
        cmd.args(["-H", &format!("Authorization: Bearer {t}")]);
    }
    cmd.args(["-o", &dest.to_string_lossy(), url]);
    if let Some(p) = proxy.filter(|s| !s.is_empty()) {
        cmd.env("HTTPS_PROXY", p).env("https_proxy", p);
    }
    let (ok, out) = crate::system::run_cmd_timeout(cmd, Duration::from_secs(DOWNLOAD_TIMEOUT_SECS), false);
    if !ok {
        let _ = std::fs::remove_file(dest);
        let detail = out.trim();
        if detail.is_empty() {
            return Err("下载失败（进程无输出或超时）".to_string());
        }
        return Err(format!("下载失败: {}", detail));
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
    let bytes = std::fs::read(dest).map_err(|e| e.to_string())?;
    if !has_valid_exe_magic(&bytes) {
        let _ = std::fs::remove_file(dest);
        return Err("下载文件不是有效的可执行程序（可能被网络网关拦截）".to_string());
    }
    Ok(meta.len())
}

/// 为当前进程 spawn 一个辅助进程：等本进程退出 → 用新 exe 覆盖 → 启动新 exe。
pub fn spawn_helper(tmp_exe: &Path, current_exe: &Path) -> std::io::Result<()> {
    let pid = std::process::id();
    let tmp_s = tmp_exe.to_string_lossy().to_string();
    let exe_s = current_exe.to_string_lossy().to_string();

    #[cfg(target_os = "windows")]
    {
        // 先循环重试把旧 exe 改名为 .old（避开 Defender/句柄释放短暂锁），
        // 移入新文件失败时自动还原 .old，并清理临时文件。
        let ps = format!(
            "$targetPid = {pid}; \
             while (Get-Process -Id $targetPid -ErrorAction SilentlyContinue) {{ Start-Sleep -Milliseconds 400 }}; \
             $bak = '{exe}.old'; \
             Remove-Item -Force -LiteralPath $bak -ErrorAction SilentlyContinue; \
             $moved = $false; \
             for ($i = 0; $i -lt 15; $i++) {{ \
               try {{ Move-Item -Force -LiteralPath '{exe}' -Destination $bak -ErrorAction Stop; $moved = $true; break }} \
               catch {{ Start-Sleep -Milliseconds 300 }} \
             }}; \
             try {{ Copy-Item -Force -LiteralPath '{tmp}' -Destination '{exe}' -ErrorAction Stop; Remove-Item -Force -LiteralPath '{tmp}', $bak -ErrorAction SilentlyContinue }} \
             catch {{ if ($moved -and (Test-Path -LiteralPath $bak)) {{ Move-Item -Force -LiteralPath $bak -Destination '{exe}' -ErrorAction SilentlyContinue }} }}; \
             Start-Process -FilePath '{exe}'",
            pid = pid,
            tmp = tmp_s.replace('\'', "''"),
            exe = exe_s.replace('\'', "''"),
        );
        let _ = hidden(sys_tool("powershell"))
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let sh = format!(
            "while kill -0 {pid} 2>/dev/null; do sleep 0.3; done; \
             cp -f '{tmp}' '{exe}.new' && chmod +x '{exe}.new' && mv -f '{exe}.new' '{exe}' && rm -f '{tmp}'; \
             nohup '{exe}' >/dev/null 2>&1 &",
            pid = pid,
            tmp = tmp_s.replace('\'', "'\\''"),
            exe = exe_s.replace('\'', "'\\''"),
        );
        let _ = hidden(sys_tool("sh"))
            .args(["-c", &sh])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
    }
    Ok(())
}

/// 下载最长时间（秒）。
pub const DOWNLOAD_TIMEOUT_SECS: u64 = 300;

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
    }

    /// 真实下载 v1.2.3 的 Windows 资产（网络用例，默认跳过）。
    /// 运行: cargo test -- --ignored real_download
    #[test]
    #[ignore]
    fn real_download() {
        let url = "https://github.com/jianonline/ai-launcher/releases/download/v1.2.3/ai-launcher.exe";
        let dest = temp_update_exe("1.2.3");
        let n = download_asset(url, &dest, None, None, None).expect("download failed");
        assert!(n > 1_000_000, "downloaded suspiciously small: {n}");
        let bytes = std::fs::read(&dest).unwrap();
        assert!(bytes.len() > 1_000_000);
        // MZ header sanity check for the Windows exe
        assert_eq!(bytes[0], b'M');
        assert_eq!(bytes[1], b'Z');
        let _ = std::fs::remove_file(&dest);
    }
}
