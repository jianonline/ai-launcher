//! 模型库条目一键导出为独立 `.bat` / `.sh` 启动脚本。

use super::*;
use super::direct::{
    build_llama_direct_args, build_strata_config_server_args, build_strata_direct_args,
    can_fallback_strata_to_llama, find_installed_strata_config_for_model,
    resolve_installed_strata_entry,
};

/// 将模型库条目一键导出为 `scripts/<llama|strata>/NN-xxx.<bat|sh>` 独立脚本，保留完整元数据与启动参数。
pub fn export_model_to_script(
    llama_bin_dir: &str,
    strata_bin: &str,
    model: &crate::model_store::LlamaModel,
) -> Result<PathBuf, String> {
    export_model_to_script_in(&scripts_dir(), is_windows(), llama_bin_dir, strata_bin, model)
}

/// 可测试版本：把模型库条目导出到指定 scripts 根目录，支持按平台格式生成 `.bat`（CRLF）或 `.sh`（LF + 0700）。
pub(crate) fn export_model_to_script_in(
    root: &Path,
    is_win: bool,
    llama_bin_dir: &str,
    strata_bin: &str,
    model: &crate::model_store::LlamaModel,
) -> Result<PathBuf, String> {
    let fallback_to_llama = resolve_engine(model) == "strata"
        && can_fallback_strata_to_llama(model, strata_bin, llama_bin_dir);
    let eff_owned = fallback_to_llama.then(|| model.prepare_llama_fallback_clone());
    let eff_model = eff_owned.as_ref().unwrap_or(model);
    let is_strata = resolve_engine(eff_model) == "strata";
    let matched_owned = if is_strata {
        find_installed_strata_config_for_model(&eff_model.path, strata_bin).and_then(|cfg| {
            let (work_dir, python, server_py, _) = resolve_installed_strata_entry(&cfg)?;
            Some((cfg, work_dir, python, server_py))
        })
    } else {
        None
    };
    let matched_ref = matched_owned
        .as_ref()
        .map(|(c, w, p, s)| (c.as_path(), w.as_str(), p.as_str(), s.as_str()));
    export_model_to_script_with_strata_entry(
        root,
        is_win,
        llama_bin_dir,
        strata_bin,
        eff_model,
        matched_ref,
    )
}

/// 可测试版本：显式传入已匹配 `strata-*.json` 入口 `(cfg_path, work_dir, python, server_py)` 导出脚本。
pub(crate) fn export_model_to_script_with_strata_entry(
    root: &Path,
    is_win: bool,
    llama_bin_dir: &str,
    strata_bin: &str,
    model: &crate::model_store::LlamaModel,
    matched_strata: Option<(&Path, &str, &str, &str)>,
) -> Result<PathBuf, String> {
    let is_strata = resolve_engine(model) == "strata";
    let kind = if is_strata {
        ScriptKind::Strata
    } else {
        ScriptKind::Llama
    };
    let dir = root.join(kind_dir(kind));
    std::fs::create_dir_all(&dir).map_err(|e| crate::tf!("创建脚本目录失败：{}", e))?;

    let mut used: std::collections::HashSet<u32> = std::collections::HashSet::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if let Some(fname) = e.file_name().to_str() {
                if let Some(b) = fname.as_bytes().get(..3) {
                    if b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[2] == b'-' {
                        let n = u32::from(b[0] - b'0') * 10 + u32::from(b[1] - b'0');
                        used.insert(n);
                    }
                }
            }
        }
    }
    let Some(next_num) = (1u32..=99).find(|n| !used.contains(n)) else {
        return Err(crate::i18n::t("脚本编号 01~99 已全部占满，请先清理不需要的旧脚本").to_string());
    };
    let safe_raw: String = model
        .name
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '&' | '^' | '%' | '!'
                )
                || c.is_whitespace()
            {
                '-'
            } else {
                c
            }
        })
        .collect();
    let safe_name = safe_raw.trim_matches(|c| c == '-' || c == '.');
    let safe_name = if safe_name.is_empty() { "model" } else { safe_name };
    let stem_win = safe_name
        .split('.')
        .next()
        .unwrap_or(safe_name)
        .trim_end()
        .to_ascii_uppercase();
    let is_win_reserved = matches!(
        stem_win.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    let safe_name_buf;
    let safe_name = if is_win_reserved {
        safe_name_buf = format!("m_{}", safe_name);
        safe_name_buf.as_str()
    } else {
        safe_name
    };
    let ext = if is_win { "bat" } else { "sh" };
    let mut dst = dir.join(format!("{:02}-{}.{}", next_num, safe_name, ext));
    if dst.exists() {
        for n in 2usize..=999 {
            let cand = dir.join(format!("{:02}-{}-{}.{}", next_num, safe_name, n, ext));
            if !cand.exists() {
                dst = cand;
                break;
            }
        }
    }

    let requested_port = normalize_port_token(&model.port);
    let port = match requested_port.parse::<u16>() {
        Ok(value) if value > 0 => value.to_string(),
        _ => model_default_port(model).to_string(),
    };
    let name_clean: String = model
        .name
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let name_clean = name_clean.trim().to_string();
    let note_clean: String = model
        .note
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let note_clean = note_clean.trim().to_string();

    let mut lines: Vec<String> = Vec::new();
    let bat_set_esc = |s: &str| s.replace(['\r', '\n', '"'], "").replace('%', "%%");
    if is_win {
        lines.push("@echo off".to_string());
        lines.push("setlocal DisableDelayedExpansion".to_string());
        lines.push(format!("rem @kind {}", kind.meta_token()));
        // REM 后仍会先解析 CMD 元字符，因此元数据注释剥离分隔符和变量标记。
        lines.push(format!("rem @name {}", crate::script::sanitize_bat_metadata_value(&name_clean).trim()));
        lines.push(format!("rem @port {}", crate::script::sanitize_bat_metadata_value(&port).trim()));
        if !note_clean.is_empty() {
            lines.push(format!("rem @note {}", crate::script::sanitize_bat_metadata_value(&note_clean).trim()));
        }
        lines.push(format!("set \"PORT={}\"", bat_set_esc(&port)));
        lines.push("if \"%LAN_HOST%\"==\"\" set \"LAN_HOST=127.0.0.1\"".to_string());
    } else {
        lines.push("#!/usr/bin/env bash".to_string());
        lines.push(format!("# @kind {}", kind.meta_token()));
        lines.push(format!("# @name {}", name_clean));
        lines.push(format!("# @port {}", port));
        if !note_clean.is_empty() {
            lines.push(format!("# @note {}", note_clean));
        }
        lines.push(format!("PORT=\"${{PORT:-{}}}\"", sh_dquote_escape(&port)));
        lines.push("LAN_HOST=\"${LAN_HOST:-127.0.0.1}\"".to_string());
    }

    if is_strata {
        // Strata 0.2.34 起不再导出 STRATA_QWEN4_ON_MAIN（已退役，全系固定走主引擎 strata）
        let rk_env = {
            let t = model.params.ram_keep_gib.trim();
            if t.parse::<f32>().is_ok_and(|v| v.is_finite() && v > 0.0) {
                Some(t)
            } else {
                None
            }
        };
        if let Some((cfg_path, work_dir, python, server_py)) = matched_strata {
            let cfg_raw = cfg_path.display().to_string();
            let cfg_clean = crate::script::strip_win_extended_prefix(&cfg_raw)
                .replace(['\r', '\n'], "");
            let cfg_out = if is_win {
                crate::script::sanitize_bat_metadata_value(&cfg_clean)
            } else {
                cfg_clean
            };
            let comment_prefix = if is_win { "rem" } else { "#" };
            lines.push(format!("{} @config {}", comment_prefix, cfg_out));
            let global_key = crate::script::global_strata_api_key();
            let mut args = build_strata_config_server_args(
                server_py,
                cfg_path,
                "__AI_PORT__",
                "__AI_HOST__",
                model,
                &global_key,
            );
            for a in &mut args {
                if a.contains(['\r', '\n']) {
                    *a = a.replace(['\r', '\n'], "");
                }
            }
            // Windows batch 里字面 % 必须写成 %%（先转义用户数据，再替换 %PORT% 等占位符，互不影响）
            if is_win {
                for a in &mut args {
                    *a = a.replace('%', "%%");
                }
            }
            for a in &mut args {
                if a == "__AI_PORT__" {
                    *a = if is_win { "%PORT%".into() } else { "${PORT}".into() };
                } else if a == "__AI_HOST__" {
                    *a = if is_win { "%LAN_HOST%".into() } else { "${LAN_HOST}".into() };
                }
            }
            let joined_args: String = args
                .iter()
                .map(|a| {
                    if is_win {
                        bat_quote_arg(a)
                    } else if a == "${PORT}" || a == "${LAN_HOST}" {
                        format!("\"{}\"", a)
                    } else {
                        sh_quote_arg(a)
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let clean_work_dir = work_dir.trim().replace(['\r', '\n'], "");
            let clean_python = python.trim().replace(['\r', '\n'], "");
            if is_win {
                if let Some(rk) = rk_env {
                    lines.push(format!("set \"STRATA_RAM_KEEP_GIB={}\"", bat_set_esc(rk)));
                }
                if !clean_work_dir.is_empty() {
                    lines.push(format!(
                        "cd /d \"{}\"",
                        clean_work_dir.replace('%', "%%").replace('"', "")
                    ));
                }
                lines.push(format!("{} {}", bat_quote_arg(&clean_python.replace('%', "%%")), joined_args));
            } else {
                if let Some(rk) = rk_env {
                    lines.push(format!("export STRATA_RAM_KEEP_GIB={}", sh_quote_arg(rk)));
                }
                if !clean_work_dir.is_empty() {
                    lines.push(format!("cd {}", sh_quote_arg(&clean_work_dir)));
                }
                lines.push(format!("exec {} {}", sh_quote_arg(&clean_python), joined_args));
            }
        } else {
            let mut args = build_strata_direct_args(model, "__AI_PORT__", false);
            for a in &mut args {
                if a.contains(['\r', '\n']) {
                    *a = a.replace(['\r', '\n'], "");
                }
            }
            // Windows batch：`call "%STRATA%" ...` 会做两轮 % 展开，字面 % 须四倍转义（占位符替换在后，不受影响）
            if is_win {
                for a in &mut args {
                    *a = a.replace('%', "%%%%");
                }
            }
            let mut replace_next_access = false;
            let mut replaced_access = false;
            for a in &mut args {
                if replace_next_access {
                    *a = if is_win {
                        "%STRATA_ACCESS%".into()
                    } else {
                        "${STRATA_ACCESS}".into()
                    };
                    replace_next_access = false;
                    replaced_access = true;
                } else if !replaced_access && a == "--access" {
                    replace_next_access = true;
                } else if a == "__AI_PORT__" {
                    *a = if is_win { "%PORT%".into() } else { "${PORT}".into() };
                }
            }
            let joined_args: String = args
                .iter()
                .map(|a| {
                    if is_win {
                        bat_quote_arg(a)
                    } else if a == "${PORT}" || a == "${STRATA_ACCESS}" {
                        format!("\"{}\"", a)
                    } else {
                        sh_quote_arg(a)
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let fallback_bin = if strata_bin.trim().is_empty() {
                "strata"
            } else {
                strata_bin.trim()
            };
            if is_win {
                if let Some(rk) = rk_env {
                    lines.push(format!("set \"STRATA_RAM_KEEP_GIB={}\"", bat_set_esc(rk)));
                }
                lines.push("set \"STRATA_ACCESS=local\"".to_string());
                lines.push("if \"%LAN_HOST%\"==\"0.0.0.0\" set \"STRATA_ACCESS=lan\"".to_string());
                lines.push("if \"%STRATA%\"==\"\" if exist \"%~dp0..\\strata-path.bat\" call \"%~dp0..\\strata-path.bat\"".to_string());
                lines.push(format!("if \"%STRATA%\"==\"\" set \"STRATA={}\"", bat_set_esc(fallback_bin)));
                // strata-path.bat 指向 control\bin\strata.cmd；在 cmd 中统一用 call 同时兼容 .cmd/.bat 与 .exe
                lines.push(format!("call \"%STRATA%\" {}", joined_args));
            } else {
                if let Some(rk) = rk_env {
                    lines.push(format!("export STRATA_RAM_KEEP_GIB={}", sh_quote_arg(rk)));
                }
                lines.push("STRATA_ACCESS=local".to_string());
                lines.push("if [ \"$LAN_HOST\" = \"0.0.0.0\" ]; then STRATA_ACCESS=lan; fi".to_string());
                lines.push(format!(
                    "STRATA_BIN=\"${{STRATA_BIN:-{}}}\"",
                    sh_dquote_escape(fallback_bin)
                ));
                lines.push(format!("exec \"$STRATA_BIN\" {}", joined_args));
            }
        }
    } else {
        let mut args = build_llama_direct_args(model, "__AI_PORT__");
        for a in &mut args {
            if a.contains(['\r', '\n']) {
                *a = a.replace(['\r', '\n'], "");
            }
        }
        // Windows batch：字面 % 转义（占位符替换在后，不受影响）
        if is_win {
            for a in &mut args {
                *a = a.replace('%', "%%");
            }
        }
        let mut replace_next_host = false;
        let mut replaced_host = false;
        for a in &mut args {
            if replace_next_host {
                *a = if is_win {
                    "%LAN_HOST%".into()
                } else {
                    "${LAN_HOST}".into()
                };
                replace_next_host = false;
                replaced_host = true;
            } else if !replaced_host && a == "--host" {
                replace_next_host = true;
            } else if a == "__AI_PORT__" {
                *a = if is_win { "%PORT%".into() } else { "${PORT}".into() };
            }
        }
        let joined_args: String = args
            .iter()
            .map(|a| {
                if is_win {
                    bat_quote_arg(a)
                } else if a == "${PORT}" || a == "${LAN_HOST}" {
                    format!("\"{}\"", a)
                } else {
                    sh_quote_arg(a)
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        if is_win {
            lines.push("if \"%LLAMA_DIR%\"==\"\" if exist \"%~dp0..\\llama-path.bat\" call \"%~dp0..\\llama-path.bat\"".to_string());
            let clean_llama_dir = llama_bin_dir.trim().trim_end_matches(['\\', '/']);
            if !clean_llama_dir.is_empty() {
                lines.push(format!(
                    "if \"%LLAMA_DIR%\"==\"\" set \"LLAMA_DIR={}\"",
                    bat_set_esc(clean_llama_dir)
                ));
            }
            // LLAMA_DIR 为空时回退 PATH 中的 llama-server.exe，避免拼出 "\llama-server.exe" 必败；
            // 不使用括号块 else (...)，避免路径含 ')'（如 Program Files (x86)）时提前截断批处理块
            lines.push("set \"LLAMA_EXE=llama-server.exe\"".to_string());
            lines.push("if not \"%LLAMA_DIR%\"==\"\" set \"LLAMA_EXE=%LLAMA_DIR%\\llama-server.exe\"".to_string());
            lines.push(format!("\"%LLAMA_EXE%\" {}", joined_args));
        } else {
            let fallback_dir = llama_bin_dir.trim().trim_end_matches('/');
            if fallback_dir.is_empty() {
                lines.push("LLAMA_BIN=\"${LLAMA:+${LLAMA}/}llama-server\"".to_string());
            } else {
                lines.push(format!(
                    "LLAMA_BIN=\"${{LLAMA:-{}}}/llama-server\"",
                    sh_dquote_escape(fallback_dir)
                ));
            }
            lines.push(format!("exec \"$LLAMA_BIN\" {}", joined_args));
        }
    }

    let sep = if is_win { "\r\n" } else { "\n" };
    let body = lines.join(sep) + sep;
    crate::config::atomic_write(&dst, body.as_bytes())
        .map_err(|e| crate::tf!("写入脚本失败：{}", e))?;
    #[cfg(unix)]
    if !is_win {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dst)
}


#[cfg(test)]
mod launch_export_tests {
    use super::export_model_to_script_in;
    use crate::model_store::{LlamaModel, ModelParams};

    #[test]
    fn test_export_model_to_script_in_llama_and_strata() {
        let base = std::env::temp_dir().join(format!("ai_launcher_export_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let llama_m = LlamaModel {
            name: "Qwen3-8B:Q4".into(),
            path: "/models/Qwen3-8B-Q4_K_M.gguf".into(),
            port: "8095".into(),
            note: "我的常用对话模型".into(),
            params: ModelParams {
                ctx: "8192".into(),
                ngl: "99".into(),
                ..Default::default()
            },
            ..Default::default()
        };

        let sh_path = export_model_to_script_in(&base, false, "/opt/llama", "", &llama_m).unwrap();
        assert!(sh_path.starts_with(base.join("llama")));
        assert_eq!(sh_path.extension().and_then(|e| e.to_str()), Some("sh"));
        let sh_text = std::fs::read_to_string(&sh_path).unwrap();
        assert!(sh_text.contains("#!/usr/bin/env bash"));
        assert!(sh_text.contains("# @kind llama"));
        assert!(sh_text.contains("# @name Qwen3-8B:Q4"));
        assert!(sh_text.contains("# @port 8095"));
        assert!(sh_text.contains("# @note 我的常用对话模型"));
        assert!(sh_text.contains("--ctx-size 8192"));

        let strata_m = LlamaModel {
            name: "Inkling-2".into(),
            path: "/models/Inkling-2.strata".into(),
            port: "8195".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        let bat_path = export_model_to_script_in(&base, true, "", "strata", &strata_m).unwrap();
        assert!(bat_path.starts_with(base.join("strata")));
        assert_eq!(bat_path.extension().and_then(|e| e.to_str()), Some("bat"));
        let bat_text = std::fs::read_to_string(&bat_path).unwrap();
        assert!(bat_text.contains("\r\n"));
        assert!(bat_text.contains("rem @kind strata"));
        assert!(bat_text.contains("rem @name Inkling-2"));
        assert!(bat_text.contains("rem @port 8195"));
        assert!(bat_text.contains("call \"%STRATA%\""));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn windows_export_sanitizes_untrusted_batch_metadata() {
        let base = std::env::temp_dir().join(format!("ai_launcher_export_cmd_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let model = LlamaModel {
            name: "Qwen & echo marker".into(),
            path: "/models/Qwen.gguf".into(),
            port: "8177 & echo marker".into(),
            note: "note | echo marker".into(),
            ..Default::default()
        };
        let path = export_model_to_script_in(&base, true, "", "", &model).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.contains("setlocal DisableDelayedExpansion"));
        for line in text.lines().filter(|line| line.trim_start().starts_with("rem @")) {
            assert!(
                !line.chars().any(|c| matches!(c, '%' | '!' | '&' | '|' | '<' | '>' | '^' | '(' | ')' | '"')),
                "unsafe CMD metacharacter in metadata comment: {line}"
            );
        }
        assert!(text.lines().any(|line| {
            line.starts_with("rem @name ")
                && line.split_whitespace().eq(["rem", "@name", "Qwen", "echo", "marker"])
        }));
        assert!(text.lines().any(|line| {
            line.starts_with("rem @note ")
                && line.split_whitespace().eq(["rem", "@note", "note", "echo", "marker"])
        }));
        let port_meta = text.lines().find(|line| line.starts_with("rem @port ")).unwrap();
        assert!(port_meta.split_whitespace().last().unwrap().parse::<u16>().is_ok());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_export_strata_with_matched_config_uses_server_py() {
        let base = std::env::temp_dir().join(format!(
            "ai_launcher_export_cfg_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let cfg = base.join("strata-qwen4.json");
        std::fs::write(&cfg, r#"{"args":[]}"#).unwrap();

        let strata_m = LlamaModel {
            name: "Qwen4-35B-GSQ".into(),
            path: "E:/models/Qwen4-35B.gguf".into(),
            port: "8195".into(),
            engine: "strata".into(),
            ..Default::default()
        };

        let bat_path = super::export_model_to_script_with_strata_entry(
            &base,
            true,
            "",
            "",
            &strata_m,
            Some((
                &cfg,
                "C:/Strata/runtime",
                "C:/Strata/python/python.exe",
                "C:/Strata/serve/server.py",
            )),
        )
        .unwrap();
        let bat = std::fs::read_to_string(&bat_path).unwrap();
        assert!(bat.contains("rem @config"));
        assert!(bat.contains("cd /d \"C:/Strata/runtime\""));
        assert!(bat.contains("--engine strata"));
        assert!(bat.contains("--config"));
        assert!(bat.contains("--port %PORT%"));

        let sh_path = super::export_model_to_script_with_strata_entry(
            &base,
            false,
            "",
            "",
            &strata_m,
            Some((&cfg, "/opt/strata", "/opt/strata/python", "/opt/strata/server.py")),
        )
        .unwrap();
        let sh = std::fs::read_to_string(&sh_path).unwrap();
        assert!(sh.contains("# @config"));
        assert!(sh.contains("exec /opt/strata/python"));
        assert!(sh.contains("--port \"${PORT}\""));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_strata_model_preset_sanitizes_illegal_filename_chars() {
        let m = LlamaModel {
            name: " Qwen3-8B:Q4/K_M\\test ".into(),
            params: ModelParams {
                ctx: "128k".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(super::direct::strata_model_preset(&m), "Qwen3-8B-Q4-K_M-test-128k");

        let empty_m = LlamaModel {
            name: ":::".into(),
            params: ModelParams {
                ctx: "  ".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(super::direct::strata_model_preset(&empty_m), "model-128k");
    }

    #[test]
    fn test_export_preserves_extra_host_and_llama_strips_extra_api_key_when_disabled() {
        let base = std::env::temp_dir().join(format!("ai_launcher_export_extra_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let m = LlamaModel {
            name: "ExtraHost".into(),
            path: "/models/m.gguf".into(),
            port: "8096".into(),
            params: ModelParams {
                no_api_key: true,
                extra: "--host 0.0.0.0 --api-key stale-secret".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let sh_path = export_model_to_script_in(&base, false, "/opt/llama", "", &m).unwrap();
        let sh = std::fs::read_to_string(&sh_path).unwrap();
        assert!(sh.contains("--host \"${LAN_HOST}\""));
        assert!(sh.contains("--host 0.0.0.0"));
        assert!(!sh.contains("stale-secret"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_export_model_falls_back_to_llama_script_when_strata_unavailable() {
        let base = std::env::temp_dir().join(format!("ai_launcher_export_fb_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let llama_dir = base.join("llama-bin");
        std::fs::create_dir_all(&llama_dir).unwrap();
        let srv = if crate::script::is_windows() { "llama-server.exe" } else { "llama-server" };
        std::fs::write(llama_dir.join(srv), b"bin").unwrap();
        let m = LlamaModel {
            name: "Qwen4-Export-Fallback".into(),
            path: base.join("Qwen4-35B-A3B.gguf").display().to_string(),
            arch: "qwen35moe".into(),
            engine: String::new(),
            params: ModelParams {
                kv: "int8".into(),
                qwen4_route: "main".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let dst = export_model_to_script_in(
            &base,
            false,
            &llama_dir.display().to_string(),
            "",
            &m,
        )
        .unwrap();
        assert!(
            dst.to_string_lossy().contains("llama"),
            "回落后应导出到 llama 目录: {}",
            dst.display()
        );
        let sh = std::fs::read_to_string(&dst).unwrap();
        assert!(sh.contains("# @kind llama"), "{sh}");
        assert!(sh.contains("llama-server"), "{sh}");
        assert!(!sh.contains("strata launch"), "{sh}");
        assert!(!sh.contains("int8"), "{sh}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_export_normalizes_leading_colon_port() {
        let base = std::env::temp_dir().join(format!("ai_launcher_export_colon_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let m = LlamaModel {
            name: "ColonPort".into(),
            path: "/models/m.gguf".into(),
            port: ":8095".into(),
            ..Default::default()
        };
        let sh_path = export_model_to_script_in(&base, false, "/opt/llama", "", &m).unwrap();
        let sh = std::fs::read_to_string(&sh_path).unwrap();
        assert!(sh.contains("# @port 8095"), "{sh}");
        assert!(sh.contains("PORT=\"${PORT:-8095}\""), "{sh}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_export_strata_direct_omits_retired_qwen4_route_env_and_keeps_ram_keep() {
        let base = std::env::temp_dir().join(format!("ai_launcher_export_q4env_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        for route in ["main", "q4_lite"] {
            let mut m = LlamaModel {
                name: "Qwen4Direct".into(),
                path: "/models/qwen4.strata".into(),
                engine: "strata".into(),
                port: "8295".into(),
                ..Default::default()
            };
            // 旧模型库记录里可能仍存着 qwen4_route（含 q4_lite 别名）；0.2.34 起导出脚本不得再写 STRATA_QWEN4_ON_MAIN
            m.params.qwen4_route = route.into();
            m.params.ram_keep_gib = "8".into();
            let sh_path = super::export_model_to_script_with_strata_entry(&base, false, "", "strata", &m, None).unwrap();
            let sh = std::fs::read_to_string(&sh_path).unwrap();
            assert!(!sh.contains("STRATA_QWEN4_ON_MAIN"), "{sh}");
            assert!(sh.contains("export STRATA_RAM_KEEP_GIB=8"), "{sh}");
            let bat_path = super::export_model_to_script_with_strata_entry(&base, true, "", "strata", &m, None).unwrap();
            let bat = std::fs::read_to_string(&bat_path).unwrap();
            assert!(!bat.contains("STRATA_QWEN4_ON_MAIN"), "{bat}");
            assert!(bat.contains("set \"STRATA_RAM_KEEP_GIB=8\""), "{bat}");
            let _ = std::fs::remove_file(&sh_path);
            let _ = std::fs::remove_file(&bat_path);
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}

