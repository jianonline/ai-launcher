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

/// 用 curl / PowerShell 下载资产到 dest；返回写入字节数。
pub fn download_asset(
    url: &str,
    dest: &Path,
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

    let mut cmd = {
        #[cfg(target_os = "windows")]
        {
            let mut c = hidden(sys_tool("powershell"));
            let ps = format!(
                "$ProgressPreference = 'SilentlyContinue';                  Invoke-WebRequest -Uri '{url}' -OutFile '{dest}'",
                url = url.replace('\'', "''"),
                dest = dest.to_string_lossy().replace('\'', "''"),
            );
            c.args(["-NoProfile", "-NonInteractive", "-Command", &ps]);
            c
        }
        #[cfg(not(target_os = "windows"))]
        {
            let mut c = hidden(sys_tool("curl"));
            c.args([
                "-sL", "--fail", "--retry", "2", "--retry-delay", "2",
                "--max-time", "290", "-o",
                &dest.to_string_lossy(), url,
            ]);
            c
        }
    };
    if let Some(p) = proxy.filter(|s| !s.is_empty()) {
        cmd.env("HTTPS_PROXY", p).env("https_proxy", p);
    }
    if let Some(t) = token.filter(|s| !s.is_empty()) {
        cmd.env("GH_TOKEN", t).env("GITHUB_TOKEN", t);
    }
    let (ok, out) = crate::system::run_cmd_timeout(cmd, Duration::from_secs(DOWNLOAD_TIMEOUT_SECS), false);
    if !ok {
        let detail = out.trim();
        if detail.is_empty() {
            return Err("下载失败（进程无输出或超时）".to_string());
        }
        return Err(format!("下载失败: {}", detail));
    }

    let meta = dest.metadata().map_err(|e| e.to_string())?;
    if meta.len() == 0 {
        return Err("下载的文件为空".to_string());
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
        let ps = format!(
            "$pid = {pid}; \
             while (Get-Process -Id $pid -ErrorAction SilentlyContinue) {{ Start-Sleep -Milliseconds 400 }}; \
             Copy-Item -Force -LiteralPath '{tmp}' -Destination '{exe}'; \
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
             cp -f '{tmp}' '{exe}' && chmod +x '{exe}'; \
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

/// Spawn helper，然后退出当前进程。调用后不会返回。
pub fn install_and_restart(tmp_exe: &Path, current_exe: &Path) -> ! {
    if let Err(e) = spawn_helper(tmp_exe, current_exe) {
        eprintln!("无法启动更新辅助进程: {e}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

/// 下载最长时间（秒）。
pub const DOWNLOAD_TIMEOUT_SECS: u64 = 300;
