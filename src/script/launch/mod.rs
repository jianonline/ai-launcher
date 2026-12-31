//! 脚本启停、模型库直启（llama.cpp / Strata）与组合启动。

use super::*;

mod direct;
mod export;
mod script_run;
mod stop;

pub use direct::{
    can_fallback_strata_to_llama, find_installed_strata_config_for_model,
    format_model_launch_command, invalidate_strata_config_match_cache, norm_path_cmp,
    read_strata_config_api_key, start_llama_direct, start_llama_direct_keeping,
    start_llama_direct_resident, start_strata_direct, start_strata_direct_resident,
    start_strata_direct_with_override, strata_config_matches_model_path, strata_model_preset,
};
pub use export::export_model_to_script;
#[cfg(test)]
pub(crate) use export::export_model_to_script_with_strata_entry;
pub use script_run::{
    cleanup_stale_lan_copies, format_script_launch_command, start_script, start_script_keeping,
};
pub(crate) use direct::resolve_installed_strata_config_for_model;
pub(crate) use stop::{cmd_has_stem_boundary, find_cmdline_for_pid, is_killable_engine_proc};
pub use stop::{
    clear_model_log, model_log_path_display, read_model_log_tail, stop_llama_direct, stop_script,
};

#[cfg(test)]
pub(super) use direct::{
    build_llama_direct_args, build_strata_config_server_args, build_strata_direct_args,
    build_strata_direct_args_with_key, find_installed_strata_config_in_dirs,
    infer_strata_family_model, stage_external_shards_into_model_dir,
    stage_strata_ple_into_model_dir,
};
#[cfg(test)]
pub(super) use script_run::{
    cleanup_stale_lan_copies_in, lan_copy_filename, make_port_override_script_in,
    rewrite_port_text, strip_api_key_flags, strip_open_flag,
};

/// 启动时用到的可覆盖路径（来自设置页配置）。
#[derive(Clone, Default)]
pub struct LaunchPaths {
    pub llama: String,  // llama.cpp bin 目录
    pub sd: String,     // sd.cpp 目录
    pub comfy: String,  // ComfyUI 工作目录
    pub strata: String, // Strata 安装目录（含 control\bin）
    /// ComfyUI 纯净模式：用白名单把 FreeVideo 这类接管网页的插件排除在外
    pub comfy_pure: bool,
    /// 启动后自动打开浏览器（默认关，开关在设置页）
    pub open_browser: bool,
}

/// 脚本显示编号：带引擎前缀（llama 无前缀，Strata 为 `S02`，ComfyUI 为 `D01`）。
fn script_display_no(s: &ModelScript) -> String {
    format!("{}{}", no_prefix(s.kind), s.num)
}


static LAUNCH_SERIAL_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();

fn launch_serial_lock() -> &'static std::sync::Mutex<()> {
    LAUNCH_SERIAL_LOCK.get_or_init(|| std::sync::Mutex::new(()))
}


/// 把「额外参数」这一串拆成 argv：支持用双引号包住带空格的值，
/// 例如 `--chat-template "chatml" --temp 0.7`。引号本身不进结果。
pub fn parse_extra_args(extra: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    for ch in extra.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                has = true;
            }
            Some(_) => {
                cur.push(ch);
                has = true;
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                has = true;
            }
            None if ch.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            None => {
                cur.push(ch);
                has = true;
            }
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}


/// 将单个命令行参数按当前平台 shell 规则安全加引号（Unix 用单引号防 `$`/反引号展开，Windows 用 cmd 双引号）。
fn shell_quote_arg(arg: &str) -> String {
    if is_windows() {
        bat_quote_arg(arg)
    } else {
        sh_quote_arg(arg)
    }
}

/// POSIX sh 单引号安全转义（防止 `$` / `` ` `` / `\` 在双引号内被展开执行）。
pub(super) fn sh_quote_arg(arg: &str) -> String {
    if arg.is_empty()
        || arg.chars().any(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '\\' | '$' | '`' | '!' | '&' | '|' | ';' | '<' | '>' | '(' | ')' | '*' | '?' | '[' | ']' | '#' | '~' | '{' | '}'
                )
        })
    {
        format!("'{}'", arg.replace('\'', "'\\''"))
    } else {
        arg.to_string()
    }
}

/// POSIX sh 双引号参数内转义（用于 `${VAR:-default}` 等需保留变量展开的场景）。
pub(super) fn sh_dquote_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\r' || c == '\n' {
            continue;
        }
        if matches!(c, '\\' | '"' | '$' | '`' | '}') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Windows `.bat` 安全参数加引号：保留 `%PORT%` 等纯变量引用，含空白或 cmd 元字符时用 `"..."` 包裹（不输出 cmd 不认的 `\"`）。
/// 调用方负责先把用户数据中的字面 `%` 转义为 `%%`（见 `export.rs` 与 `script_run.rs`），
/// 因为 `cmd.exe` 在双引号内仍会展开 `%VAR%`。
pub(super) fn bat_quote_arg(arg: &str) -> String {
    if arg.is_empty()
        || arg.chars().any(|c| {
            c.is_whitespace()
                || matches!(c, '&' | '|' | '<' | '>' | '^' | '(' | ')' | '"' | ';' | ',' | '=' | '!')
        })
    {
        // cmd.exe 不会把 \" 当转义；末尾反斜杠成对转义以防吃掉闭合引号
        let mut body = arg.replace('"', "\"\"");
        let trailing_bs = body.bytes().rev().take_while(|&b| b == b'\\').count();
        if trailing_bs > 0 {
            body.extend(std::iter::repeat_n('\\', trailing_bs));
        }
        format!("\"{}\"", body)
    } else {
        arg.to_string()
    }
}


/// Unix 脱离终端启动命令：Linux 用 `setsid` 脱离进程组；macOS 默认无 `setsid`，用 `process_group(0)` 脱离主进程组。
#[cfg(not(target_os = "windows"))]
fn detached_cmd<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = crate::proc::hidden(program);
        cmd.process_group(0);
        cmd
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = crate::proc::hidden("setsid");
        cmd.arg(program);
        cmd
    }
}

/// 后台回收长期运行子进程的退出状态，防止 Linux 下直接 `drop(child)` 产生僵尸进程。
fn reap_in_background(#[allow(unused_mut)] mut child: std::process::Child) {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::thread::Builder::new()
            .name("reap-launch".to_string())
            .spawn(move || {
                let _ = child.wait();
            });
    }
    #[cfg(target_os = "windows")]
    {
        drop(child);
    }
}

