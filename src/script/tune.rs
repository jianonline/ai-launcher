//! llama.cpp / Strata 调参、基准测试与 GGUF 头解析自动调优。

use super::*;
use std::path::{Path, PathBuf};

/// 调参参数（对齐最新 llama-server 常用参数与加速开关）。只针对 llama.cpp 组。
#[derive(Clone, Default)]
pub struct TuneParams {
    pub ctx: String,              // -c / --ctx-size
    pub kv: String,               // -ctk/-ctv
    pub fa: String,               // -fa auto/on/off
    pub ngl: String,              // -ngl
    pub threads: String,          // -t
    pub batch: String,            // -b
    pub ubatch: String,           // -ub / --ubatch-size
    pub parallel: String,         // -np
    pub n_cpu_moe: String,        // --n-cpu-moe
    pub fit: String,              // -fit / --fit on/off
    pub fit_target: String,       // -fitt / --fit-target
    pub fit_ctx: String,          // -fitc / --fit-ctx
    pub cache_ram: String,        // -cram / --cache-ram
    pub cache_reuse: String,      // --cache-reuse
    pub kv_unified: String,       // "" | "on" (--kv-unified) | "off" (--no-kv-unified)
    pub context_shift: String,    // "" | "on" (--context-shift) | "off" (--no-context-shift)
    pub split_mode: String,       // -sm / --split-mode
    pub main_gpu: String,         // -mg / --main-gpu
    pub api_key: String,          // --api-key
    pub think: String,            // --reasoning on/off/auto 或 -rea
    pub reasoning_format: String, // --reasoning-format auto/deepseek/deepseek-legacy/none
    pub reasoning_budget: String, // --reasoning-budget -1/0/N
    pub reasoning_effort: String, // --reasoning-effort minimal/low/medium/high/xhigh/max
    pub vision: String,           // --mmproj 有无
    pub mmproj: String,           // --mmproj 视觉文件路径
    pub shard: String,            // --shard 伴随分片 / Qwen4 N-gram 权重路径
    pub spec_type: String,        // --spec-type (draft-mtp / ngram-simple / ...)
    pub spec_draft_n_max: String, // --spec-draft-n-max
    pub jinja: bool,              // --jinja
    pub no_mmap: bool,            // --no-mmap
    pub mlock: bool,              // --mlock
    pub no_warmup: bool,          // --no-warmup
}

impl TuneParams {
    /// 从脚本内容解析当前参数值（跳过注释行，同时兼容单行命令与多行续行脚本，并展开 %VAR% / $VAR 变量）。
    pub fn from_content(content: &str) -> Self {
        Self::from_content_in(content, None)
    }

    /// 从脚本内容解析当前参数值（带脚本所在目录，用于展开 `%~dp0` 等相对变量）。
    pub fn from_content_in(content: &str, script_dir: Option<&Path>) -> Self {
        let non_comment_lines: Vec<Vec<String>> = content
            .lines()
            .filter(|l| !is_script_comment(l))
            .map(split_cmd_tokens)
            .collect();
        let get_flag = |flags: &[&str]| -> String {
            for toks in &non_comment_lines {
                for (i, tok) in toks.iter().enumerate() {
                    for f in flags {
                        if tok == f {
                            let next = toks.get(i + 1).map(|s| s.as_str()).unwrap_or("");
                            // 负数值（如 `--cache-ram -1`、`--reasoning-budget -1`）是有效取值，不是下一个开关
                            let is_neg_num = next
                                .strip_prefix('-')
                                .and_then(|r| r.chars().next())
                                .is_some_and(|c| c.is_ascii_digit());
                            if next.is_empty()
                                || next == "^"
                                || next == "\\"
                                || (next.starts_with('-') && !is_neg_num)
                            {
                                return "on".to_string();
                            }
                            return next.to_string();
                        }
                        if let Some(rest) = tok.strip_prefix(&format!("{}=", f)) {
                            let v = rest.trim_matches('"').trim_matches('\'');
                            if !v.is_empty() {
                                return v.to_string();
                            }
                        }
                    }
                }
            }
            String::new()
        };
        let get_num = |flags: &[&str]| -> String {
            get_flag(flags).trim_matches(|c: char| !c.is_ascii_digit() && c != '-').to_string()
        };
        let has_bool = |flags: &[&str]| -> bool {
            non_comment_lines
                .iter()
                .any(|toks| toks.iter().any(|t| flags.iter().any(|f| t == f)))
        };

        let ctx = get_num(&["--ctx-size", "-c"]);
        let kv = get_flag(&["-ctk", "-ctv", "--cache-type-k"]);
        let fa = get_flag(&["-fa", "--flash-attn"]);
        let ngl = get_num(&["-ngl", "--gpu-layers"]);
        let threads = get_num(&["-t", "--threads"]);
        let batch = get_num(&["-b", "--batch-size"]);
        let ubatch = get_num(&["-ub", "--ubatch-size"]);
        let parallel = get_num(&["-np", "--parallel"]);
        let n_cpu_moe = get_num(&["--n-cpu-moe"]);
        let fit = get_flag(&["--fit", "-fit"]);
        let fit_target = get_flag(&["--fit-target", "-fitt"]);
        let fit_ctx = get_num(&["--fit-ctx", "-fitc"]);
        let cache_ram = get_num(&["--cache-ram", "-cram"]);
        let cache_reuse = get_num(&["--cache-reuse"]);
        let kv_unified = if has_bool(&["--no-kv-unified", "-no-kvu"]) {
            "off".to_string()
        } else if has_bool(&["--kv-unified", "-kvu"]) {
            "on".to_string()
        } else {
            String::new()
        };
        let context_shift = if has_bool(&["--no-context-shift"]) {
            "off".to_string()
        } else if has_bool(&["--context-shift"]) {
            "on".to_string()
        } else {
            String::new()
        };
        let split_mode = get_flag(&["--split-mode", "-sm"]);
        let main_gpu = get_num(&["--main-gpu", "-mg"]);
        let api_key = get_flag(&["--api-key"]);
        let think = get_flag(&["--reasoning", "-rea"]);
        let reasoning_format = get_flag(&["--reasoning-format"]);
        let reasoning_budget = get_num(&["--reasoning-budget"]);
        let reasoning_effort = get_flag(&["--reasoning-effort"]);
        let has_mmproj = non_comment_lines
            .iter()
            .any(|toks| toks.iter().any(|t| t == "--mmproj" || t.starts_with("--mmproj=")));
        let mut mmproj = get_flag(&["--mmproj"]);
        if mmproj == "on" {
            mmproj.clear();
        }
        // 即使被注释掉了，也把原 --mmproj 路径读出来，方便用户在界面上查看/重新启用
        if mmproj.is_empty() {
            for line in content.lines() {
                if !is_script_comment(line) {
                    continue;
                }
                let toks = split_cmd_tokens(line);
                for (i, tok) in toks.iter().enumerate() {
                    if tok == "--mmproj" {
                        if let Some(v) = toks.get(i + 1) {
                            if !v.is_empty() && !v.starts_with('-') && v != "^" && v != "\\" {
                                mmproj = v.clone();
                                break;
                            }
                        }
                    } else if let Some(rest) = tok.strip_prefix("--mmproj=") {
                        let v = rest.trim_matches('"').trim_matches('\'');
                        if !v.is_empty() {
                            mmproj = v.to_string();
                            break;
                        }
                    }
                }
                if !mmproj.is_empty() {
                    break;
                }
            }
        }
        if !mmproj.is_empty() {
            mmproj = expand_script_vars(&mmproj, content, script_dir);
        }
        let mut shard = get_flag(&["--shard"]);
        if shard == "on" {
            shard.clear();
        }
        if !shard.is_empty() {
            shard = expand_script_vars(&shard, content, script_dir);
        }
        let spec_type = get_flag(&["--spec-type"]);
        let spec_draft_n_max = get_num(&["--spec-draft-n-max", "--draft-max"]);
        let vision = if has_mmproj { "on".to_string() } else { "off".to_string() };
        let jinja = has_bool(&["--jinja"]);
        let no_mmap = has_bool(&["--no-mmap"]);
        let mlock = has_bool(&["--mlock"]);
        let no_warmup = has_bool(&["--no-warmup"]);

        TuneParams {
            ctx,
            kv,
            fa,
            ngl,
            threads,
            batch,
            ubatch,
            parallel,
            n_cpu_moe,
            fit,
            fit_target,
            fit_ctx,
            cache_ram,
            cache_reuse,
            kv_unified,
            context_shift,
            split_mode,
            main_gpu,
            api_key,
            think,
            reasoning_format,
            reasoning_budget,
            reasoning_effort,
            vision,
            mmproj,
            shard,
            spec_type,
            spec_draft_n_max,
            jinja,
            no_mmap,
            mlock,
            no_warmup,
        }
    }
}

/// 若 token 是纯粹的脚本变量引用（如 `%MMPROJ%`、`$MMPROJ`、`${MMPROJ}`），提取其变量名。
fn extract_pure_var_ref(raw: &str) -> Option<String> {
    let s = raw.trim().trim_matches('"').trim_matches('\'');
    if s.starts_with('%') && s.ends_with('%') && s.len() > 2 {
        let k = &s[1..s.len() - 1];
        if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some(k.to_string());
        }
    }
    if s.starts_with("${") && s.ends_with('}') && s.len() > 3 {
        let k = &s[2..s.len() - 1];
        if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some(k.to_string());
        }
    }
    if let Some(k) = s.strip_prefix('$') {
        if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some(k.to_string());
        }
    }
    None
}

/// 读取非注释行中某个命令行标志的原始未展开取值（如 `--mmproj "%MMPROJ%"` 返回 `%MMPROJ%`）。
fn raw_flag_value_non_comment(content: &str, flag: &str) -> Option<String> {
    for line in content.lines() {
        if is_script_comment(line) {
            continue;
        }
        let toks = split_cmd_tokens(line);
        for (i, tok) in toks.iter().enumerate() {
            if tok == flag {
                if let Some(v) = toks.get(i + 1) {
                    if !v.is_empty() && !v.starts_with('-') && v != "^" && v != "\\" {
                        return Some(v.clone());
                    }
                }
            } else if let Some(rest) = tok.strip_prefix(&format!("{}=", flag)) {
                let v = rest.trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// 更新脚本中非注释行的变量赋值（`set "VAR=..."` / `set VAR=...` / `export VAR=...` / `VAR=...`）。
fn update_script_var_def(content: &str, var_name: &str, new_val: &str) -> (String, bool) {
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let target_low = var_name.to_ascii_lowercase();
    let mut replaced = false;
    let mut out_lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if replaced || is_script_comment(line) {
            out_lines.push(line.to_string());
            continue;
        }
        let lead_len = line.len() - line.trim_start().len();
        let lead = &line[..lead_len];
        let trimmed = &line[lead_len..];
        let low = trimmed.to_ascii_lowercase();
        let updated = if low.starts_with("set ") || low.starts_with("set\t") {
            let rest = trimmed[3..].trim_start();
            if rest.starts_with('/') {
                None
            } else {
                let quoted = rest.starts_with('"');
                let inner = rest.trim_start_matches('"');
                inner.split_once('=').and_then(|(k, _)| {
                    if k.trim().to_ascii_lowercase() == target_low {
                        let kw = &trimmed[..3];
                        if quoted || new_val.contains(char::is_whitespace) {
                            Some(format!("{}{} \"{}={}\"", lead, kw, k.trim(), new_val))
                        } else {
                            Some(format!("{}{} {}={}", lead, kw, k.trim(), new_val))
                        }
                    } else {
                        None
                    }
                })
            }
        } else if low.starts_with("export ") || low.starts_with("export\t") {
            let rest = trimmed[6..].trim_start();
            rest.split_once('=').and_then(|(k, _)| {
                if k.trim().to_ascii_lowercase() == target_low {
                    Some(format!("{}export {}=\"{}\"", lead, k.trim(), new_val))
                } else {
                    None
                }
            })
        } else {
            trimmed.split_once('=').and_then(|(k, _)| {
                let kt = k.trim();
                if !kt.is_empty()
                    && kt.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && kt.to_ascii_lowercase() == target_low
                {
                    Some(format!("{}{}=\"{}\"", lead, kt, new_val))
                } else {
                    None
                }
            })
        };
        if let Some(new_line) = updated {
            out_lines.push(new_line);
            replaced = true;
        } else {
            out_lines.push(line.to_string());
        }
    }
    let mut out = out_lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    (out, replaced)
}

pub(crate) fn is_script_comment(line: &str) -> bool {
    let t = line.trim_start();
    let low = t.to_ascii_lowercase();
    t.starts_with('#')
        || t.starts_with("::")
        || low == "rem"
        || low.starts_with("rem ")
        || low.starts_with("rem\t")
}

/// 在非注释行上替换指定参数及其取值（兼容别名、前导边界与 `$` 字面量 `NoExpand`）。
/// 正则预先在循环外编译一次，避免对每行 × 每个别名重复编译。
fn replace_flag_non_comment(content: &str, aliases: &[&str], val: &str) -> (String, bool) {
    use regex::Regex;
    let v = val.trim();
    if v.is_empty() {
        return (content.to_string(), false);
    }
    let compiled: Vec<Regex> = aliases
        .iter()
        .filter_map(|flag| {
            // 同时兼容未加引号（--config old.json）与 Strata run-*.bat 的逐参数引号写法（"--config" "old.json"）
            let pat = format!(
                r#"(^|[\s(])(["']?{}["']?)(\s+|=)("[^"]*"|'[^']*'|\S+)?"#,
                regex::escape(flag)
            );
            Regex::new(&pat).ok()
        })
        .collect();
    if compiled.is_empty() {
        return (content.to_string(), false);
    }
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let mut replaced = false;
    let mut out_lines: Vec<String> = Vec::new();
    for line in content.lines() {
        if replaced || is_script_comment(line) {
            out_lines.push(line.to_string());
            continue;
        }
        let mut cur = line.to_string();
        for re in &compiled {
            if let Some(m) = re.captures(&cur) {
                if let (Some(full), Some(flag_m)) = (m.get(0), m.get(2)) {
                    let lead = m.get(1).map(|x| x.as_str()).unwrap_or("");
                    let matched_flag = flag_m.as_str();
                    let sep = m.get(3).map(|x| x.as_str()).unwrap_or("");
                    let next_val = m.get(4).map(|x| x.as_str()).unwrap_or("");
                    let is_next_flag = !sep.contains('=')
                        && next_val.starts_with('-')
                        && !next_val
                            .trim_start_matches('-')
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_digit());
                    let end = if is_next_flag { flag_m.end() } else { full.end() };
                    let rep = format!("{}{} {}", lead, matched_flag, v);
                    cur.replace_range(full.start()..end, &rep);
                    replaced = true;
                    break;
                }
            }
        }
        out_lines.push(cur);
    }
    let mut out = out_lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    (out, replaced)
}

/// 校验 API Key 是否安全（禁止空格、引号与 shell 元字符，防止破坏脚本命令行）。
pub fn valid_api_key(s: &str) -> bool {
    !s.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '&' | '|' | ';' | '<' | '>' | '^' | '$' | '`' | '%'
            )
    })
}

/// 判断一行是否是批处理/Shell 的变量赋值行（如 `set "BIN=...llama-server.exe"` 或 `BIN=/.../llama-server`）。
fn is_var_assign_line(line: &str) -> bool {
    let t = line.trim_start();
    let low = t.to_ascii_lowercase();
    if low.starts_with("set ") || low.starts_with("set\t") || low.starts_with("export ") || low.starts_with("export\t") {
        return true;
    }
    if let Some(first_tok) = t.split_whitespace().next() {
        if let Some((lhs, _)) = first_tok.split_once('=') {
            if !lhs.is_empty() && lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return true;
            }
        }
    }
    false
}

/// 把参数片段追加到命令行末尾（保留行尾续行符 `^` / `\` 与输出重定向）。
fn append_snippet_to_cmd_line(line: &str, snippet: &str) -> String {
    let trimmed = line.trim_end();
    if let Some(body) = trimmed.strip_suffix('^') {
        format!("{} {} ^", body.trim_end(), snippet)
    } else if let Some(body) = trimmed.strip_suffix('\\') {
        format!("{} {} \\", body.trim_end(), snippet)
    } else if let Some(pos) = trimmed
        .find(" >")
        .or_else(|| trimmed.find(" 1>"))
        .or_else(|| trimmed.find(" 2>"))
    {
        format!(
            "{} {} {}",
            trimmed[..pos].trim_end(),
            snippet,
            trimmed[pos..].trim_start()
        )
    } else {
        format!("{} {}", trimmed, snippet)
    }
}

/// 把参数片段追加到第一个非注释、非变量赋值的 `llama-server` 命令行（保留行尾续行符 `^` / `\` 与输出重定向）。
/// 若外部导入脚本通过 `%BIN%` 等变量调用可执行文件，回退到首个包含 `-m` / `--model` / `--port` 的命令行。
fn insert_llama_flag(content: &str, snippet: &str) -> String {
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let raw_lines: Vec<String> = content
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();
    let target_idx = raw_lines
        .iter()
        .position(|line| {
            !is_script_comment(line)
                && !is_var_assign_line(line)
                && line.to_ascii_lowercase().contains("llama-server")
        })
        .or_else(|| {
            raw_lines.iter().position(|line| {
                if is_script_comment(line) || is_var_assign_line(line) {
                    return false;
                }
                let toks = split_cmd_tokens(line);
                toks.iter().any(|t| {
                    t == "-m"
                        || t == "--model"
                        || t == "--port"
                        || t.starts_with("--model=")
                        || t.starts_with("--port=")
                })
            })
        });
    let mut lines = raw_lines;
    if let Some(idx) = target_idx {
        lines[idx] = append_snippet_to_cmd_line(&lines[idx], snippet);
    }
    let mut out = lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    out
}

/// 把调参结果写回脚本（只改 llama.cpp 组，跳过注释行、支持短/长别名，脚本里不存在的参数自动追加到 llama-server 行）。
/// 返回新的脚本内容。
pub fn apply_tune(content: &str, p: &TuneParams) -> String {
    let mut out = content.to_string();

    // 带「引擎默认」选项的开关：留空时主动移除脚本里已有旧参数；文本框字段留空则保留脚本原值。
    let specs: &[(&[&str], &str, bool)] = &[
        (&["--ctx-size", "-c"], &p.ctx, false),
        (&["-ctk", "--cache-type-k"], &p.kv, false),
        (&["-ctv", "--cache-type-v"], &p.kv, false),
        (&["-fa", "--flash-attn"], &p.fa, true),
        (&["-ngl", "--gpu-layers"], &p.ngl, false),
        (&["-t", "--threads"], &p.threads, false),
        (&["-b", "--batch-size"], &p.batch, false),
        (&["-ub", "--ubatch-size"], &p.ubatch, false),
        (&["-np", "--parallel"], &p.parallel, false),
        (&["--n-cpu-moe"], &p.n_cpu_moe, false),
        (&["--fit", "-fit"], &p.fit, true),
        (&["--fit-target", "-fitt"], &p.fit_target, false),
        (&["--fit-ctx", "-fitc"], &p.fit_ctx, false),
        (&["--cache-ram", "-cram"], &p.cache_ram, false),
        (&["--cache-reuse"], &p.cache_reuse, false),
        (&["--split-mode", "-sm"], &p.split_mode, false),
        (&["--main-gpu", "-mg"], &p.main_gpu, false),
        (&["--api-key"], &p.api_key, false),
        (&["--reasoning", "-rea"], &p.think, true),
        (&["--reasoning-format"], &p.reasoning_format, true),
        (&["--reasoning-budget"], &p.reasoning_budget, false),
        (&["--reasoning-effort"], &p.reasoning_effort, true),
        (&["--spec-type"], &p.spec_type, true),
        (&["--spec-draft-n-max", "--draft-max"], &p.spec_draft_n_max, false),
    ];

    for (aliases, val, remove_when_empty) in specs {
        let v = val.trim();
        if v.is_empty() {
            if *remove_when_empty {
                for flag in *aliases {
                    out = remove_kv_flag_non_comment(&out, flag);
                }
            }
            continue;
        }
        let (next, hit) = replace_flag_non_comment(&out, aliases, v);
        if hit {
            out = next;
        } else {
            out = insert_llama_flag(&out, &format!("{} {}", aliases[0], v));
        }
    }

    // 三态正/反布尔开关：留空清理旧开关，on/off 写入对应正反 flag
    for (on_flags, off_flags, val) in [
        (
            &["--kv-unified", "-kvu"][..],
            &["--no-kv-unified", "-no-kvu"][..],
            p.kv_unified.trim(),
        ),
        (
            &["--context-shift"][..],
            &["--no-context-shift"][..],
            p.context_shift.trim(),
        ),
    ] {
        for f in on_flags.iter().chain(off_flags.iter()) {
            out = remove_bool_flag_non_comment(&out, f);
        }
        match val {
            "on" => out = insert_llama_flag(&out, on_flags[0]),
            "off" => out = insert_llama_flag(&out, off_flags[0]),
            _ => {}
        }
    }

    // 独立布尔开关：先清旧再按需追加，避免重复堆积
    for (flag, enabled) in [
        ("--jinja", p.jinja),
        ("--no-mmap", p.no_mmap),
        ("--mlock", p.mlock),
        ("--no-warmup", p.no_warmup),
    ] {
        out = remove_bool_flag_non_comment(&out, flag);
        if enabled {
            out = insert_llama_flag(&out, flag);
        }
    }

    // vision 开关与自定义 --mmproj 路径：off 时注释/移除 --mmproj；on 时取消注释并写入指定路径
    let is_bat = out.contains("\r\n") || out.to_ascii_lowercase().contains("@echo off");
    let nl = if out.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_nl = out.ends_with('\n');
    let mm_trimmed = p.mmproj.trim();
    let mm_formatted = if mm_trimmed.is_empty() {
        String::new()
    } else if mm_trimmed.contains(char::is_whitespace) && !mm_trimmed.starts_with('"') {
        format!("\"{}\"", mm_trimmed)
    } else {
        mm_trimmed.to_string()
    };
    if p.vision == "off" {
        let prefix = if is_bat { "rem " } else { "# " };
        let lines: Vec<String> = out
            .lines()
            .map(|raw| {
                let line = raw.trim_end_matches('\r');
                let t = line.trim_start();
                if !is_script_comment(line) && (t.starts_with("--mmproj ") || t.starts_with("--mmproj=")) {
                    format!("{}{}", prefix, line)
                } else {
                    line.to_string()
                }
            })
            .collect();
        out = lines.join(nl);
        if trailing_nl {
            out.push_str(nl);
        }
        // 若 --mmproj 内联在 llama-server 行上，一并移除
        out = remove_kv_flag_non_comment(&out, "--mmproj");
    } else if p.vision == "on" || !mm_formatted.is_empty() {
        let lines: Vec<String> = out
            .lines()
            .map(|raw| {
                let line = raw.trim_end_matches('\r');
                let t = line.trim_start();
                let uncommented = t
                    .strip_prefix("rem ")
                    .or_else(|| t.strip_prefix("REM "))
                    .or_else(|| t.strip_prefix("Rem "))
                    .or_else(|| t.strip_prefix("# "))
                    .or_else(|| t.strip_prefix('#'));
                if let Some(rest) = uncommented {
                    let rt = rest.trim_start();
                    if rt.starts_with("--mmproj ") || rt.starts_with("--mmproj=") {
                        return rest.to_string();
                    }
                }
                line.to_string()
            })
            .collect();
        out = lines.join(nl);
        if trailing_nl {
            out.push_str(nl);
        }
        if !mm_formatted.is_empty() {
            let mut handled = false;
            if let Some(raw_mm) = raw_flag_value_non_comment(&out, "--mmproj") {
                if let Some(vname) = extract_pure_var_ref(&raw_mm) {
                    if expand_script_vars(&raw_mm, &out, None) == mm_trimmed {
                        handled = true;
                    } else {
                        let (next, ok) = update_script_var_def(&out, &vname, mm_trimmed);
                        if ok {
                            out = next;
                            handled = true;
                        }
                    }
                }
            }
            if !handled {
                let (next, hit) = replace_flag_non_comment(&out, &["--mmproj"], &mm_formatted);
                if hit {
                    out = next;
                } else {
                    out = insert_llama_flag(&out, &format!("--mmproj {}", mm_formatted));
                }
            }
        }
    }

    // --shard 伴随分片 / Qwen4 N-gram 权重路径
    let sh_trimmed = p.shard.trim();
    if sh_trimmed.is_empty() {
        out = remove_kv_flag_non_comment(&out, "--shard");
    } else {
        let sh_formatted = if sh_trimmed.contains(char::is_whitespace) && !sh_trimmed.starts_with('"') {
            format!("\"{}\"", sh_trimmed)
        } else {
            sh_trimmed.to_string()
        };
        let mut handled = false;
        if let Some(raw_sh) = raw_flag_value_non_comment(&out, "--shard") {
            if let Some(vname) = extract_pure_var_ref(&raw_sh) {
                if expand_script_vars(&raw_sh, &out, None) == sh_trimmed {
                    handled = true;
                } else {
                    let (next, ok) = update_script_var_def(&out, &vname, sh_trimmed);
                    if ok {
                        out = next;
                        handled = true;
                    }
                }
            }
        }
        if !handled {
            let (next, hit) = replace_flag_non_comment(&out, &["--shard"], &sh_formatted);
            if hit {
                out = next;
            } else {
                out = insert_llama_flag(&out, &format!("--shard {}", sh_formatted));
            }
        }
    }

    out
}

/// Strata 引擎启动前可改的参数（对齐新版 Strata `strata launch` 与运行配置的全部常用参数与开关）。
#[derive(Clone, Default, Debug, PartialEq)]
pub struct StrataTuneParams {
    pub context: String,        // --context 8k..512k（空=引擎默认）
    pub parallel: String,       // --parallel 1..64（空=引擎按显卡决定）
    pub kv: String,             // --kv int8/q4_0/k8v4/fp8/k8v8/fp16（空=引擎默认）
    pub drafting: String,       // --drafting auto/mtp/dflash2/dfly/off（空=引擎默认）
    pub draft: String,          // --draft on/off（Inkling-2-Mini DFlash 2 强制开关）
    pub draft_vocab: String,    // --draft-vocab cjk/en/cyrillic/fr/latin/arabic
    pub mtp: String,            // --mtp on/off
    pub split_engine: String,   // --split-engine auto/on/off
    pub gpu: String,            // --gpu 0 / 0,1（指定 GPU 设备）
    pub idle_unload: String,    // --set idle-unload=<分钟>（空闲自动卸载）
    pub kv_resident: String,    // --set kv-resident=<tokens>（流式 KV 常驻显存）
    pub no_api_key: bool,       // --no-api-key（显式无鉴权启动）
    pub lazy_load: bool,        // --set lazy-load=1 / lazy_load（按需延迟加载）
    pub turbo: String,          // "" | "turbo" (--turbo) | "turbo-max" (--turbo-max)
    pub fast_kernels: bool,     // --fast-kernels（Inkling R9700 快速核）
    pub deterministic: bool,    // --deterministic（Qwen 确定性输出）
    pub kv_prealloc: bool,      // --set STRATA_INK_KV_PREALLOC=1（启动时预分配全部 KV）
    pub kv_offload: String,     // --set kv-offload=auto|on|off（空=默认）
    pub tune_allow_small: bool, // --tune-allow-small（调参允许轻微改措辞项）
}

impl StrataTuneParams {
    pub fn from_content(content: &str) -> Self {
        let tokens_of = |line: &str| -> Vec<String> { split_cmd_tokens(line) };
        let get_val = |flag: &str| -> String {
            let eq_prefix = format!("{}=", flag);
            for line in content.lines() {
                if is_script_comment(line) {
                    continue;
                }
                let toks = tokens_of(line);
                for (i, tok) in toks.iter().enumerate() {
                    let cand = if let Some(v) = tok.strip_prefix(&eq_prefix) {
                        v.trim_matches('"').trim_matches('\'')
                    } else if tok == flag {
                        toks.get(i + 1).map(|s| s.as_str()).unwrap_or("")
                    } else {
                        continue;
                    };
                    if !cand.is_empty() && !cand.starts_with('%') && !cand.starts_with('^') && !cand.starts_with('-') {
                        return cand.to_string();
                    }
                }
            }
            String::new()
        };
        let has_flag = |flag: &str| -> bool {
            for line in content.lines() {
                if is_script_comment(line) {
                    continue;
                }
                if tokens_of(line).iter().any(|t| t == flag) {
                    return true;
                }
            }
            false
        };
        let get_set = |key: &str| -> String {
            let k_eq = format!("{}=", key);
            for line in content.lines() {
                if is_script_comment(line) {
                    continue;
                }
                let toks = tokens_of(line);
                for (i, tok) in toks.iter().enumerate() {
                    let pair = if let Some(rest) = tok.strip_prefix("--set=") {
                        rest
                    } else if tok == "--set" {
                        toks.get(i + 1).map(|s| s.as_str()).unwrap_or("")
                    } else {
                        continue;
                    };
                    if let Some(v) = pair.strip_prefix(&k_eq) {
                        return v.trim_matches('"').trim_matches('\'').to_string();
                    }
                }
            }
            String::new()
        };

        let turbo = if has_flag("--turbo-max") {
            "turbo-max".to_string()
        } else if has_flag("--turbo") {
            "turbo".to_string()
        } else {
            String::new()
        };
        let kv_prealloc = has_flag("--kv-prealloc")
            || get_set("STRATA_INK_KV_PREALLOC") == "1"
            || get_set("kv-prealloc") == "1";
        let kv_offload = {
            let v = get_set("kv-offload");
            if !v.is_empty() { v } else { get_val("--kv-offload") }
        };
        let idle_unload = {
            let v = get_set("idle-unload");
            if !v.is_empty() { v } else { get_val("--idle-unload") }
        };
        let kv_resident = {
            let v = get_set("kv-resident");
            if !v.is_empty() { v } else { get_val("--kv-resident") }
        };
        let lazy_load = has_flag("--lazy")
            || get_set("lazy-load") == "1"
            || get_set("lazy-load").eq_ignore_ascii_case("true");

        StrataTuneParams {
            context: get_val("--context"),
            parallel: get_val("--parallel"),
            kv: get_val("--kv"),
            drafting: get_val("--drafting"),
            draft: get_val("--draft"),
            draft_vocab: get_val("--draft-vocab"),
            mtp: get_val("--mtp"),
            split_engine: get_val("--split-engine"),
            gpu: get_val("--gpu"),
            idle_unload,
            kv_resident,
            no_api_key: has_flag("--no-api-key"),
            lazy_load,
            turbo,
            fast_kernels: has_flag("--fast-kernels"),
            deterministic: has_flag("--deterministic"),
            kv_prealloc,
            kv_offload,
            tune_allow_small: has_flag("--tune-allow-small"),
        }
    }
}

/// 从非注释行里删掉带值的 `--flag value` / `--flag=value`（支持含空格的引号值与负数，
/// 不吞行尾续行符 `^`/`\` 或紧邻的下一开关；若存在无值裸开关也一并移除）。
pub(super) fn remove_kv_flag_non_comment(content: &str, flag: &str) -> String {
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let pat = format!(
        r#"(?i)(?:^|\s){}(?:=(?:"[^"]*"|'[^']*'|\S+)|\s+(?:"[^"]*"|'[^']*'|-\d\S*|[^\s^\\-]\S*))"#,
        regex::escape(flag)
    );
    let Ok(re) = regex::Regex::new(&pat) else {
        return content.to_string();
    };
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if is_script_comment(line) {
            lines.push(line.to_string());
        } else {
            lines.push(re.replace_all(line, "").to_string());
        }
    }
    let mut out = lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    remove_bool_flag_non_comment(&out, flag)
}

/// 从非注释行里删掉独立布尔参数 `--flag`（严格词边界，避免 `--turbo` 误删 `--turbo-max`）。
fn remove_bool_flag_non_comment(content: &str, flag: &str) -> String {
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let pat = format!(r#"(?i)(^|\s){}(\s|$)"#, regex::escape(flag));
    let Ok(re) = regex::Regex::new(&pat) else {
        return content.to_string();
    };
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if is_script_comment(line) {
            lines.push(line.to_string());
        } else {
            let mut cur = line.to_string();
            loop {
                let next = re
                    .replace_all(&cur, |caps: &regex::Captures| {
                        let lead = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                        let trail = caps.get(2).map(|m| m.as_str()).unwrap_or("");
                        if !lead.is_empty() && !trail.is_empty() {
                            trail.to_string()
                        } else {
                            String::new()
                        }
                    })
                    .into_owned();
                if next == cur {
                    break;
                }
                cur = next;
            }
            lines.push(cur);
        }
    }
    let mut out = lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    out
}

/// 从非注释行里删掉 `--set KEY=...` 或 `--set=KEY=...`。
fn remove_set_key_non_comment(content: &str, key: &str) -> String {
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let pat = format!(
        r#"(?i)(?:^|\s)--set(?:=|\s+){}=\S+"#,
        regex::escape(key)
    );
    let Ok(re) = regex::Regex::new(&pat) else {
        return content.to_string();
    };
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if is_script_comment(line) {
            lines.push(line.to_string());
        } else {
            lines.push(re.replace_all(line, "").to_string());
        }
    }
    let mut out = lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    out
}

/// 把片段 `snippet` 插到第一个非注释 `launch` 关键字后面（兼容行尾与 Tab 分隔）。
fn insert_after_launch(content: &str, snippet: &str) -> String {
    static LAUNCH_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = LAUNCH_RE.get_or_init(|| regex::Regex::new(r"(^|\s)launch(\s|$)").expect("valid launch regex"));
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let mut inserted = false;
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if !inserted && !is_script_comment(line) {
            if let Some(m) = re.captures(line) {
                if let Some(full) = m.get(0) {
                    let pre = m.get(1).map(|x| x.as_str()).unwrap_or("");
                    let post = m.get(2).map(|x| x.as_str()).unwrap_or("");
                    let mut l = line.to_string();
                    let ins = format!("{}launch {}{}", pre, snippet, post);
                    l.replace_range(full.start()..full.end(), &ins);
                    lines.push(l);
                    inserted = true;
                    continue;
                }
            }
        }
        lines.push(line.to_string());
    }
    let mut out = lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    out
}

/// 脚本里有没有 `strata launch` 启动行（`apply_strata_tune` 的插入锚点）。
/// 导入的 `server.py` 包装器没有这一行，参数只能写运行配置。
pub fn has_launch_line(content: &str) -> bool {
    use regex::Regex;
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(^|\s)launch(\s|$)").expect("valid launch regex"));
    content
        .lines()
        .any(|l| !is_script_comment(l) && re.is_match(l))
}

/// 把 Strata 调参写回脚本：跳过注释行，已有参数就替换值，清空则移除旧参数，新增插在 `launch` 后。
pub fn apply_strata_tune(content: &str, p: &StrataTuneParams) -> String {
    let mut out = content.to_string();
    for (flag, val) in [
        ("--context", &p.context),
        ("--parallel", &p.parallel),
        ("--kv", &p.kv),
        ("--drafting", &p.drafting),
        ("--draft", &p.draft),
        ("--draft-vocab", &p.draft_vocab),
        ("--mtp", &p.mtp),
        ("--split-engine", &p.split_engine),
        ("--gpu", &p.gpu),
    ] {
        let v = val.trim();
        if v.is_empty() {
            out = remove_kv_flag_non_comment(&out, flag);
            continue;
        }
        let (next, hit) = replace_flag_non_comment(&out, &[flag], v);
        if hit {
            out = next;
        } else {
            out = insert_after_launch(&out, &format!("{} {}", flag, v));
        }
    }

    // 加速模式：--turbo 与 --turbo-max 互斥，先清旧再按需写回
    out = remove_bool_flag_non_comment(&out, "--turbo-max");
    out = remove_bool_flag_non_comment(&out, "--turbo");
    match p.turbo.trim() {
        "turbo" => out = insert_after_launch(&out, "--turbo"),
        "turbo-max" => out = insert_after_launch(&out, "--turbo-max"),
        _ => {}
    }

    // 独立布尔开关
    for (flag, enabled) in [
        ("--fast-kernels", p.fast_kernels),
        ("--deterministic", p.deterministic),
        ("--tune-allow-small", p.tune_allow_small),
        ("--no-api-key", p.no_api_key),
    ] {
        out = remove_bool_flag_non_comment(&out, flag);
        if enabled {
            out = insert_after_launch(&out, flag);
        }
    }

    // KV 预分配（v0.2.24+）：统一写为 --set STRATA_INK_KV_PREALLOC=1，先清旧格式
    out = remove_bool_flag_non_comment(&out, "--kv-prealloc");
    out = remove_set_key_non_comment(&out, "STRATA_INK_KV_PREALLOC");
    out = remove_set_key_non_comment(&out, "kv-prealloc");
    if p.kv_prealloc {
        out = insert_after_launch(&out, "--set STRATA_INK_KV_PREALLOC=1");
    }

    // 按需延迟加载：统一写为 --set lazy-load=1，先清旧格式
    out = remove_bool_flag_non_comment(&out, "--lazy");
    out = remove_set_key_non_comment(&out, "lazy-load");
    if p.lazy_load {
        out = insert_after_launch(&out, "--set lazy-load=1");
    }

    // KV 卸载 / 空闲卸载 / 流式 KV 常驻：统一写为 --set <key>=<val>
    for (cli_flag, set_key, raw) in [
        ("--kv-offload", "kv-offload", &p.kv_offload),
        ("--idle-unload", "idle-unload", &p.idle_unload),
        ("--kv-resident", "kv-resident", &p.kv_resident),
    ] {
        out = remove_kv_flag_non_comment(&out, cli_flag);
        out = remove_set_key_non_comment(&out, set_key);
        let v = raw.trim();
        if !v.is_empty() {
            out = insert_after_launch(&out, &format!("--set {}={}", set_key, v));
        }
    }

    out
}

// ============ 导入的 Strata 脚本：参数在运行配置 JSON 里 ============

/// 按 shell/cmd 习惯拆一行参数：引号内的空格属于同一个 token，引号本身去掉。
///
/// Strata 生成的 `run-*.bat` 会把每个参数单独加引号，安装路径里也可能带空格
/// （`C:\Program Files\Strata\...`）；`split_whitespace` 会把这种路径撕成两半。
pub(crate) fn split_cmd_tokens(line: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in line.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 判断路径字符串是否为 Windows 绝对路径（盘符 `C:\` / `C:/` 或 UNC `\\server\...`）。
pub(crate) fn is_windows_abs_path(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || s.starts_with(r"\\")
}

/// 收集脚本中的变量定义（`set "K=V"` / `set K=V` / `export K=V` / `K=V`），
/// 并展开 `%VAR%`、`$VAR`、`${VAR}`、`%~dp0` 及常见用户目录环境变量（最多 3 轮处理链式引用）。
pub(crate) fn expand_script_vars(raw: &str, content: &str, script_dir: Option<&Path>) -> String {
    let mut vars: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || is_script_comment(line) {
            continue;
        }
        let low = line.to_ascii_lowercase();
        let assign = if low.starts_with("set ") || low.starts_with("set\t") {
            let r = line[3..].trim();
            // 跳过 `set /p` / `set /a` 交互/算术语句
            if r.starts_with('/') {
                continue;
            }
            r.trim_start_matches('"')
        } else if low.starts_with("export ") || low.starts_with("export\t") {
            line[6..].trim()
        } else {
            line
        };
        if let Some((k, v)) = assign.split_once('=') {
            let k = k.trim();
            if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                let v = v.trim().trim_matches('"').trim_matches('\'').to_string();
                vars.insert(k.to_ascii_lowercase(), v);
            }
        }
    }

    let dir_prefix = script_dir.map(|d| {
        let mut s = d.display().to_string();
        if !s.ends_with('\\') && !s.ends_with('/') {
            s.push(if s.contains('\\') || cfg!(windows) { '\\' } else { '/' });
        }
        s
    });
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let appdata = std::env::var("APPDATA").unwrap_or_default();

    let replace_ci = |input: &str, needle_lower: &str, val: &str| -> String {
        if needle_lower.is_empty() {
            return input.to_string();
        }
        let low = input.to_ascii_lowercase();
        let mut out = String::with_capacity(input.len());
        let mut cursor = 0usize;
        while let Some(rel) = low[cursor..].find(needle_lower) {
            let pos = cursor + rel;
            out.push_str(&input[cursor..pos]);
            out.push_str(val);
            cursor = pos + needle_lower.len();
        }
        out.push_str(&input[cursor..]);
        out
    };

    let mut out = raw.trim().trim_matches('"').trim_matches('\'').to_string();
    for _ in 0..3 {
        let before = out.clone();
        if let Some(ref dp) = dir_prefix {
            out = replace_ci(&out, "%~dp0", dp);
        }
        if !home.is_empty() {
            out = out.replace("${HOME}", &home).replace("$HOME", &home);
            out = replace_ci(&out, "%userprofile%", &home);
        }
        if !local_app.is_empty() {
            out = replace_ci(&out, "%localappdata%", &local_app);
        }
        if !appdata.is_empty() {
            out = replace_ci(&out, "%appdata%", &appdata);
        }
        for (k, v) in &vars {
            let pct = format!("%{}%", k);
            out = replace_ci(&out, &pct, v);
            let brace = format!("${{{}}}", k);
            out = replace_ci(&out, &brace, v);
        }
        if out == before {
            break;
        }
    }
    out
}

/// 从 Strata 运行配置 JSON 中读取 `model_name`（供无 `--model` 的导入脚本作为调参目标）。
pub fn strata_model_from_config(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    v.get("model_name")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// Strata 自己生成的 `run-*.bat` 不是 `strata launch`，而是
/// `python …\serve\server.py --engine strata --config <run.json> --port …`：
/// 引擎参数（上下文/KV/草稿…）在运行配置里，脚本行本身没有可写的开关。
/// 返回 `--config` 指向的 JSON 路径（支持展开 `%VAR%` / `%~dp0` / `%LOCALAPPDATA%`）；没有就返回 None。
pub fn strata_run_config_path(content: &str, script_dir: &Path) -> Option<PathBuf> {
    for line in content.lines() {
        if is_script_comment(line) {
            continue;
        }
        let toks: Vec<String> = split_cmd_tokens(line);
        for (i, tok) in toks.iter().enumerate() {
            let raw = if let Some(v) = tok.strip_prefix("--config=") {
                v
            } else if tok == "--config" {
                toks.get(i + 1).map(|s| s.as_str()).unwrap_or("")
            } else {
                continue;
            };
            if raw.is_empty() || raw.starts_with('-') {
                continue;
            }
            let expanded = expand_script_vars(raw, content, Some(script_dir));
            if expanded.is_empty() || !expanded.to_ascii_lowercase().ends_with(".json") {
                continue;
            }
            let p = Path::new(&expanded);
            return Some(if p.is_absolute() || is_windows_abs_path(&expanded) {
                p.to_path_buf()
            } else {
                script_dir.join(p)
            });
        }
    }
    None
}

/// 运行配置里能决定“上下文”的引擎 flag：按已有写法沿用，避免给同一引擎塞错别字。
const STRATA_CTX_FLAGS: [&str; 4] = ["--max-context", "--max-ctx", "--context", "--ctx"];
/// KV 格式的引擎 flag：Inkling 是 --kv-dtype，Qwen 类是 --kv。
const STRATA_KV_FLAGS: [&str; 2] = ["--kv-dtype", "--kv"];

fn json_arg_list(v: Option<&serde_json::Value>) -> Vec<String> {
    v.and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|t| t.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// 按「一个 flag + 它后面的值」分组（与 Strata 自身 user_args 的语义一致）。
fn arg_groups(args: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for a in args {
        if a.starts_with("--") || out.is_empty() {
            out.push(vec![a.clone()]);
        } else if let Some(last) = out.last_mut() {
            last.push(a.clone());
        }
    }
    out
}

fn group_flag(g: &[String]) -> Option<&str> {
    g.first()
        .map(|s| s.as_str())
        .filter(|s| s.starts_with("--"))
}

fn flag_present(args: &[String], flag: &str) -> bool {
    arg_groups(args).iter().any(|g| group_flag(g) == Some(flag))
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    arg_groups(args)
        .iter()
        .find(|g| group_flag(g) == Some(flag))
        .and_then(|g| g.get(1).cloned())
}

/// user_args 覆盖 args（同 flag 整组替换）。
fn effective_args(args: &[String], user: &[String]) -> Vec<String> {
    let ug = arg_groups(user);
    let mine: Vec<&str> = ug.iter().filter_map(|g| group_flag(g)).collect();
    let mut out: Vec<String> = Vec::new();
    for g in arg_groups(args) {
        if let Some(f) = group_flag(&g) {
            if mine.contains(&f) {
                continue;
            }
        }
        out.extend(g);
    }
    out.extend(user.iter().cloned());
    out
}

fn set_group(groups: &mut Vec<Vec<String>>, flag: &str, value: Option<String>) {
    groups.retain(|g| group_flag(g) != Some(flag));
    if let Some(v) = value {
        groups.push(vec![flag.to_string(), v]);
    }
}

/// UI 下拉框的 8k/16k… → 引擎要的 token 数。
pub fn ctx_label_tokens(v: &str) -> Option<String> {
    let s = v.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let (num, mult) = if let Some(n) = s.strip_suffix('k') {
        (n, 1024u64)
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 1024 * 1024)
    } else {
        (s.as_str(), 1)
    };
    num.trim().parse::<u64>().ok().map(|n| (n * mult).to_string())
}

fn ctx_tokens_label(v: &str) -> String {
    match v.trim().parse::<u64>() {
        Ok(n) if n >= 1024 && n % 1024 == 0 => format!("{}k", n / 1024),
        _ => v.trim().to_string(),
    }
}

/// 配置里没有任何上下文 flag 时，按架构选引擎认的那个名字。
/// 猜错会让引擎启动即退（Qwen4 的 .strata 构建只认 `--max-ctx`），所以按
/// Strata 自己 `strata_cli/launch/runner.py` 的规则来。
fn default_ctx_flag(cfg: &serde_json::Map<String, serde_json::Value>, args: &[String]) -> &'static str {
    let arch = cfg
        .get("arch")
        .and_then(|a| a.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match arch.as_str() {
        "qwen4exp_q4_lite" => {
            let gguf = args.iter().any(|a| a.to_ascii_lowercase().ends_with(".gguf"));
            if gguf { "--max-context" } else { "--max-ctx" }
        }
        "ling32" => "--ctx",
        "hy4-flash" => "--context",
        _ => "--max-context",
    }
}

/// 读运行配置里的实际引擎参数（args + user_args + 顶层字段），映射回启动器 UI 的字段。
pub fn load_strata_params_from_config(path: &Path) -> Option<StrataTuneParams> {
    let raw = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let args = json_arg_list(v.get("args"));
    let user = json_arg_list(v.get("user_args"));
    let eff = effective_args(&args, &user);

    let mut p = StrataTuneParams::default();
    for flag in STRATA_CTX_FLAGS {
        if let Some(v) = flag_value(&eff, flag) {
            p.context = ctx_tokens_label(&v);
            break;
        }
    }
    p.parallel = flag_value(&eff, "--parallel").unwrap_or_default();
    for flag in STRATA_KV_FLAGS {
        if let Some(v) = flag_value(&eff, flag) {
            p.kv = v;
            break;
        }
    }
    p.drafting = flag_value(&eff, "--drafting")
        .or_else(|| v.get("drafting").and_then(|s| s.as_str()).map(str::to_string))
        .unwrap_or_default();
    if let Some(v) = flag_value(&eff, "--draft") {
        p.draft = if v.eq_ignore_ascii_case("off") {
            "off".to_string()
        } else {
            String::new()
        };
    }
    if flag_present(&eff, "--turbo-max") {
        p.turbo = "turbo-max".to_string();
    } else if flag_present(&eff, "--turbo") {
        p.turbo = "turbo".to_string();
    }
    p.fast_kernels = flag_present(&eff, "--fast-kernels");
    p.kv_prealloc = flag_present(&eff, "--kv-prealloc");
    p.kv_offload = flag_value(&eff, "--kv-offload").unwrap_or_default();
    p.kv_resident = flag_value(&eff, "--kv-resident").unwrap_or_default();
    p.gpu = flag_value(&eff, "--gpu")
        .or_else(|| v.get("gpu").and_then(|x| x.as_u64()).map(|n| n.to_string()))
        .unwrap_or_default();
    p.idle_unload = flag_value(&eff, "--idle-unload")
        .or_else(|| {
            v.get("idle_unload_minutes")
                .and_then(|x| x.as_u64())
                .map(|n| n.to_string())
        })
        .unwrap_or_default();
    p.lazy_load = v.get("lazy_load").and_then(|x| x.as_bool()).unwrap_or(false);
    Some(p)
}

/// 把启动参数写进运行配置的 `user_args`（Strata 官方给手工修改留的覆盖层），
/// 引擎下次启动按 user_args 覆盖 args 生效。
/// 返回“这份脚本形态没有对应引擎开关、没能写入”的参数名。
pub fn save_strata_params_to_config(
    path: &Path,
    p: &StrataTuneParams,
) -> std::io::Result<Vec<String>> {
    let raw = std::fs::read_to_string(path)?;
    let mut v: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    // 只改真正的 Strata 运行配置：脚本里的 --config 可能指向任意 JSON，
    // 没有 args 数组就不当配置文件改（避免误伤别人的 JSON）。
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是 Strata 运行配置（缺少 args 数组）",
        ));
    }
    let obj = v.as_object_mut().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "运行配置不是 JSON 对象")
    })?;
    let args = json_arg_list(obj.get("args"));
    let user = json_arg_list(obj.get("user_args"));
    let eff = effective_args(&args, &user);
    let mut groups = arg_groups(&user);
    let mut ignored: Vec<String> = Vec::new();

    // 上下文：沿用配置里已有的 flag 名（各引擎/注入器写法不同）
    for flag in STRATA_CTX_FLAGS {
        set_group(&mut groups, flag, None);
    }
    match ctx_label_tokens(&p.context) {
        Some(num) => {
            let flag = STRATA_CTX_FLAGS
                .iter()
                .find(|f| flag_present(&eff, f))
                .copied()
                .unwrap_or_else(|| default_ctx_flag(obj, &eff));
            set_group(&mut groups, flag, Some(num));
        }
        None if !p.context.trim().is_empty() => {
            ignored.push("上下文".to_string());
        }
        None => {}
    }

    // 并行槽
    set_group(&mut groups, "--parallel", None);
    let par = p.parallel.trim();
    if !par.is_empty() {
        if par.parse::<u32>().is_ok_and(|n| n >= 1) {
            set_group(&mut groups, "--parallel", Some(par.to_string()));
        } else {
            ignored.push("并行槽".to_string());
        }
    }

    // KV 格式：配置里已有哪种写法就写哪种，都没有就不猜
    for flag in STRATA_KV_FLAGS {
        set_group(&mut groups, flag, None);
    }
    let kv = p.kv.trim();
    if !kv.is_empty() {
        match STRATA_KV_FLAGS.iter().find(|f| flag_present(&eff, f)) {
            Some(flag) => set_group(&mut groups, flag, Some(kv.to_string())),
            None => ignored.push("KV 缓存".to_string()),
        }
    }

    // 草稿开关（引擎只认 --draft off；“强制开启”交给引擎默认/配置，不能硬写 on）
    match p.draft.trim() {
        "off" => set_group(&mut groups, "--draft", Some("off".to_string())),
        "on" => ignored.push("Inkling 草稿（强制开启）".to_string()),
        _ => set_group(&mut groups, "--draft", None),
    }

    // 加速模式：--turbo / --turbo-max 互斥
    set_group(&mut groups, "--turbo", None);
    set_group(&mut groups, "--turbo-max", None);
    match p.turbo.trim() {
        "turbo" => groups.push(vec!["--turbo".to_string()]),
        "turbo-max" => groups.push(vec!["--turbo-max".to_string()]),
        _ => {}
    }

    // 独立布尔开关
    for (flag, on) in [
        ("--fast-kernels", p.fast_kernels),
        ("--kv-prealloc", p.kv_prealloc),
    ] {
        set_group(&mut groups, flag, None);
        if on {
            groups.push(vec![flag.to_string()]);
        }
    }

    // KV 卸载策略 & 流式 KV 常驻显存
    set_group(&mut groups, "--kv-offload", None);
    let kvo = p.kv_offload.trim();
    if !kvo.is_empty() {
        set_group(&mut groups, "--kv-offload", Some(kvo.to_string()));
    }
    set_group(&mut groups, "--kv-resident", None);
    let kvr = p.kv_resident.trim();
    if !kvr.is_empty() {
        if let Some(tokens) = ctx_label_tokens(kvr) {
            set_group(&mut groups, "--kv-resident", Some(tokens));
        } else {
            ignored.push("流式 KV 常驻 (--kv-resident)".to_string());
        }
    }

    // 按需延迟加载（server.py 顶层 lazy_load 布尔字段）
    if p.lazy_load {
        obj.insert("lazy_load".to_string(), serde_json::Value::Bool(true));
    } else if obj.contains_key("lazy_load") {
        obj.insert("lazy_load".to_string(), serde_json::Value::Bool(false));
    }

    // 顶层 gpu 字段（单卡整数，如 0）
    let gpu_s = p.gpu.trim();
    if !gpu_s.is_empty() {
        if let Ok(n) = gpu_s.parse::<u64>() {
            obj.insert("gpu".to_string(), serde_json::Value::from(n));
        } else {
            ignored.push("GPU 设备 (--gpu)".to_string());
        }
    }

    // 顶层 drafting 字段（Strata 0.2.29+ Qwen4 等运行配置原生支持 mtp / dflash2 / auto / off）
    let is_qwen4 = obj
        .get("arch")
        .and_then(|a| a.as_str())
        .is_some_and(|a| a.eq_ignore_ascii_case("qwen4exp_q4_lite"));
    let supports_top_drafting = is_qwen4
        || obj.contains_key("drafting")
        || matches!(p.drafting.trim(), "dflash2" | "mtp" | "auto" | "off");
    if supports_top_drafting {
        let dr = p.drafting.trim();
        if dr.is_empty() {
            obj.remove("drafting");
        } else {
            obj.insert("drafting".to_string(), serde_json::Value::String(dr.to_string()));
        }
    } else if !p.drafting.trim().is_empty() {
        ignored.push("预测草稿 (--drafting)".to_string());
    }

    // 这些只有 `strata launch` 有，server.py + 运行配置的形态没有对应开关
    for (v, label) in [
        (&p.draft_vocab, "草稿词表 (--draft-vocab)"),
        (&p.mtp, "MTP 层 (--mtp)"),
        (&p.split_engine, "多卡切分 (--split-engine)"),
        (&p.idle_unload, "空闲卸载 (idle-unload)"),
    ] {
        if !v.trim().is_empty() {
            ignored.push(label.to_string());
        }
    }
    if p.deterministic {
        ignored.push("--deterministic".to_string());
    }
    if p.tune_allow_small {
        ignored.push("--tune-allow-small".to_string());
    }
    if p.no_api_key {
        ignored.push("--no-api-key".to_string());
    }

    let flat: Vec<serde_json::Value> = groups
        .iter()
        .flatten()
        .map(|s| serde_json::Value::String(s.clone()))
        .collect();
    obj.insert("user_args".to_string(), serde_json::Value::Array(flat));

    let out = serde_json::to_string_pretty(&v)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::config::atomic_write(path, format!("{}\n", out).as_bytes())?;
    Ok(ignored)
}

/// 端口改动同步到运行配置的 `port` 字段（Strata 的实例记录/监控读它）。
pub fn set_strata_config_port(path: &Path, port: &str) -> std::io::Result<()> {
    let raw = std::fs::read_to_string(path)?;
    let mut v: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是 Strata 运行配置（缺少 args 数组）",
        ));
    }
    let n = port
        .trim()
        .parse::<u64>()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    v["port"] = serde_json::Value::from(n);
    let out = serde_json::to_string_pretty(&v)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::config::atomic_write(path, format!("{}\n", out).as_bytes())
}

/// Strata 运行配置（strata-*.json）里的视觉配置。
#[derive(Clone, Default, Debug, PartialEq)]
pub struct StrataVisionConfig {
    pub enabled: bool,
    pub mmproj: String,
    pub gpu: bool,
    pub max_tokens: String,
    pub threads: String,
}

/// 读取 Strata 运行配置中的视觉开关、mmproj 路径、设备（GPU/CPU）及 max_tokens/threads。
pub fn load_strata_vision_from_config(path: &Path) -> Option<StrataVisionConfig> {
    let raw = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return None;
    }
    let args = json_arg_list(v.get("args"));
    let user = json_arg_list(v.get("user_args"));
    let eff = effective_args(&args, &user);
    let vis = v.get("vision");
    let mmproj = vis
        .and_then(|o| o.get("mmproj"))
        .and_then(|s| s.as_str())
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .or_else(|| flag_value(&eff, "--vision"))
        .unwrap_or_default();
    let gpu = vis
        .and_then(|o| o.get("gpu"))
        .and_then(|b| b.as_bool())
        .unwrap_or_else(|| {
            v.get("ui_vision_device")
                .and_then(|s| s.as_str())
                .is_some_and(|s| {
                    s.eq_ignore_ascii_case("yes")
                        || s.eq_ignore_ascii_case("gpu")
                        || s.eq_ignore_ascii_case("true")
                })
        });
    let max_tokens = vis
        .and_then(|o| o.get("max_tokens"))
        .and_then(|x| x.as_u64())
        .map(|n| n.to_string())
        .unwrap_or_default();
    let threads = vis
        .and_then(|o| o.get("threads"))
        .and_then(|x| x.as_u64())
        .map(|n| n.to_string())
        .unwrap_or_default();
    let enabled = v
        .get("ui_vision_enabled")
        .and_then(|b| b.as_bool())
        .unwrap_or_else(|| flag_present(&eff, "--vision") || !mmproj.is_empty());
    Some(StrataVisionConfig {
        enabled,
        mmproj,
        gpu,
        max_tokens,
        threads,
    })
}

/// 将视觉开关、mmproj 路径、设备及 max_tokens/threads 写回 Strata 运行配置 JSON（兼容旧版 `vision` 对象与 Qwen4 `--vision <path>` 写法）。
pub fn save_strata_vision_to_config(path: &Path, cfg: &StrataVisionConfig) -> std::io::Result<()> {
    let raw = std::fs::read_to_string(path)?;
    let mut v: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是 Strata 运行配置（缺少 args 数组）",
        ));
    }
    let obj = v.as_object_mut().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "运行配置不是 JSON 对象")
    })?;
    obj.insert("ui_vision_enabled".to_string(), serde_json::Value::Bool(cfg.enabled));
    let mm = cfg.mmproj.trim().to_string();
    let args = json_arg_list(obj.get("args"));
    let user = json_arg_list(obj.get("user_args"));
    let eff = effective_args(&args, &user);
    let is_qwen4_vision = !obj.contains_key("vision")
        && (obj
            .get("arch")
            .and_then(|a| a.as_str())
            .is_some_and(|a| a.eq_ignore_ascii_case("qwen4exp_q4_lite"))
            || obj.contains_key("ui_vision_device")
            || flag_value(&eff, "--vision").is_some());

    if is_qwen4_vision {
        let dev = if !cfg.enabled {
            "no"
        } else if cfg.gpu {
            "yes"
        } else {
            "cpu"
        };
        obj.insert(
            "ui_vision_device".to_string(),
            serde_json::Value::String(dev.to_string()),
        );
        let mut args_groups = arg_groups(&args);
        let mut user_groups = arg_groups(&user);
        set_group(&mut user_groups, "--vision", None);
        if cfg.enabled && !mm.is_empty() {
            set_group(&mut args_groups, "--vision", Some(mm.clone()));
        } else {
            set_group(&mut args_groups, "--vision", None);
        }
        let flat_args: Vec<serde_json::Value> = args_groups
            .iter()
            .flatten()
            .map(|s| serde_json::Value::String(s.clone()))
            .collect();
        obj.insert("args".to_string(), serde_json::Value::Array(flat_args.clone()));
        if obj.contains_key("args_written") {
            obj.insert("args_written".to_string(), serde_json::Value::Array(flat_args));
        }
        let flat_user: Vec<serde_json::Value> = user_groups
            .iter()
            .flatten()
            .map(|s| serde_json::Value::String(s.clone()))
            .collect();
        if !flat_user.is_empty() || obj.contains_key("user_args") {
            obj.insert("user_args".to_string(), serde_json::Value::Array(flat_user));
        }
    } else {
        let vis_val = obj
            .entry("vision".to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        if !vis_val.is_object() {
            *vis_val = serde_json::Value::Object(serde_json::Map::new());
        }
        if let Some(vis_obj) = vis_val.as_object_mut() {
            vis_obj.insert("mmproj".to_string(), serde_json::Value::String(mm.clone()));
            vis_obj.insert("gpu".to_string(), serde_json::Value::Bool(cfg.gpu));
            if let Ok(n) = cfg.max_tokens.trim().parse::<u64>() {
                if n > 0 {
                    vis_obj.insert("max_tokens".to_string(), serde_json::Value::from(n));
                }
            }
            if let Ok(n) = cfg.threads.trim().parse::<u64>() {
                if n > 0 {
                    vis_obj.insert("threads".to_string(), serde_json::Value::from(n));
                }
            }
        }
        // Strata 0.2.29 GSQ-RCO 等配置同时在 own_gguf_files.mmproj 记录视觉路径：同步更新以免 Strata 重复下载 mmproj-BF16.gguf
        if !mm.is_empty() {
            if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                own_obj.insert("mmproj".to_string(), serde_json::Value::String(mm));
            }
        }
        // 同步 --vision 标志：开启时确保 args/user_args 中存在，关闭时整组移除以免残留值 token
        let mut args_groups = arg_groups(&args);
        let mut user_groups = arg_groups(&user);
        if cfg.enabled {
            if !flag_present(&args, "--vision") && !flag_present(&user, "--vision") {
                user_groups.push(vec!["--vision".to_string()]);
                let flat: Vec<serde_json::Value> = user_groups
                    .iter()
                    .flatten()
                    .map(|s| serde_json::Value::String(s.clone()))
                    .collect();
                obj.insert("user_args".to_string(), serde_json::Value::Array(flat));
            }
        } else {
            let had_in_args = flag_present(&args, "--vision");
            let had_in_user = flag_present(&user, "--vision");
            if had_in_args {
                set_group(&mut args_groups, "--vision", None);
                let flat: Vec<serde_json::Value> = args_groups
                    .iter()
                    .flatten()
                    .map(|s| serde_json::Value::String(s.clone()))
                    .collect();
                obj.insert("args".to_string(), serde_json::Value::Array(flat));
            }
            if had_in_user {
                set_group(&mut user_groups, "--vision", None);
                let flat: Vec<serde_json::Value> = user_groups
                    .iter()
                    .flatten()
                    .map(|s| serde_json::Value::String(s.clone()))
                    .collect();
                obj.insert("user_args".to_string(), serde_json::Value::Array(flat));
            }
        }
    }
    let out = serde_json::to_string_pretty(&v)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::config::atomic_write(path, format!("{}\n", out).as_bytes())
}

/// Strata 运行配置（strata-*.json）的原生资源、Qwen4 加载项与投机高级字段。
#[derive(Clone, Default, Debug, PartialEq)]
pub struct StrataConfigExtra {
    pub vram_reserve_mib: String, // vram_reserve_mib / --vram-reserve-mib（显存预留 MiB）
    pub resource_profile: String, // ui_resource_profile（"" / performance / balanced / memory）
    pub spec: String,             // --spec（投机步数，如 4 / 6）
    pub spec_min_p: String,       // --spec-min-p（MTP 投机最小概率阈值，如 0.5）
    pub dflash: String,           // --dflash（Strata 0.2.29+ DFlash2 草稿模型路径）
    pub draft_conf: String,       // --draft-conf（DFlash2 草稿置信阈值，如 0.35）
    pub draft_cap: String,        // --draft-cap（DFlash2 窗口上限，默认 6）
    pub expert_cache: String,     // --expert-cache（auto / on / off / 数值）
    pub prefill: String,          // --prefill（auto / 4096 等）
    pub ple_gguf: String,         // --ple-gguf（Qwen4 PLE 权重路径）
    pub qwen4_mtp: String,        // qwen4_mtp（Qwen4 官方新版 MTP .strata 文件或 mtp-rt-* 目录）
    pub qwen4_mtp_mode: String,   // qwen4_mtp_mode（"" / auto / on / off）
    pub qwen4_mtp_spec: String,   // qwen4_mtp_spec（Qwen4 MTP 投机步数，如 3）
    pub ngram: String,            // --ngram / ngram / qwen4_ngram（Qwen4 N-gram 预测表路径）
    pub thinking: String,         // thinking / ui_thinking_written（"" / on / off）
    pub effort: String,           // effort（"" / low / medium / high）
    pub tokenizer: String,        // tokenizer 目录路径
}

/// 读取 Strata 运行配置中的资源档位、显存预留、Qwen4 加载项与投机/专家缓存参数。
pub fn load_strata_extra_from_config(path: &Path) -> Option<StrataConfigExtra> {
    let raw = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return None;
    }
    let args = json_arg_list(v.get("args"));
    let user = json_arg_list(v.get("user_args"));
    let eff = effective_args(&args, &user);
    Some(StrataConfigExtra {
        vram_reserve_mib: v
            .get("vram_reserve_mib")
            .and_then(|x| x.as_u64())
            .map(|n| n.to_string())
            .or_else(|| flag_value(&eff, "--vram-reserve-mib"))
            .unwrap_or_default(),
        resource_profile: v
            .get("ui_resource_profile")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
        spec: flag_value(&eff, "--spec").unwrap_or_default(),
        spec_min_p: flag_value(&eff, "--spec-min-p").unwrap_or_default(),
        dflash: flag_value(&eff, "--dflash").unwrap_or_default(),
        draft_conf: flag_value(&eff, "--draft-conf").unwrap_or_default(),
        draft_cap: flag_value(&eff, "--draft-cap").unwrap_or_default(),
        expert_cache: flag_value(&eff, "--expert-cache").unwrap_or_default(),
        prefill: flag_value(&eff, "--prefill").unwrap_or_default(),
        ple_gguf: flag_value(&eff, "--ple-gguf").unwrap_or_default(),
        qwen4_mtp: v
            .get("qwen4_mtp")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
        qwen4_mtp_mode: v
            .get("qwen4_mtp_mode")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
        qwen4_mtp_spec: v
            .get("qwen4_mtp_spec")
            .and_then(|x| x.as_u64())
            .map(|n| n.to_string())
            .unwrap_or_default(),
        ngram: flag_value(&eff, "--ngram")
            .or_else(|| v.get("ngram").and_then(|s| s.as_str()).map(str::to_string))
            .or_else(|| v.get("qwen4_ngram").and_then(|s| s.as_str()).map(str::to_string))
            .unwrap_or_default(),
        thinking: v
            .get("thinking")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
        effort: v
            .get("effort")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
        tokenizer: v
            .get("tokenizer")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

/// 提取 Strata 运行配置中关联的全部模型与伴随组件（`(标签, 路径, 文件是否存在)`），供脚本详情页展示。
pub fn load_strata_config_companions(path: &Path) -> Vec<(String, String, bool)> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{FEFF}')) else {
        return Vec::new();
    };
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Vec::new();
    }
    let args = json_arg_list(v.get("args"));
    let user = json_arg_list(v.get("user_args"));
    let eff = effective_args(&args, &user);
    let mut out: Vec<(String, String, bool)> = Vec::new();
    let mut push = |label: &str, p: Option<String>| {
        if let Some(s) = p {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                let exists = Path::new(trimmed).exists();
                out.push((label.to_string(), trimmed.to_string(), exists));
            }
        }
    };
    push(
        "模型",
        flag_value(&eff, "--model")
            .or_else(|| flag_value(&eff, "--pack"))
            .or_else(|| flag_value(&eff, "--native"))
            .or_else(|| {
                v.get("own_gguf_files")
                    .and_then(|o| o.get("shard1"))
                    .and_then(|s| s.as_str())
                    .map(str::to_string)
            }),
    );
    push("PLE", flag_value(&eff, "--ple-gguf"));
    push(
        "MTP",
        v.get("qwen4_mtp")
            .and_then(|s| s.as_str())
            .map(str::to_string),
    );
    push("DFlash2", flag_value(&eff, "--dflash"));
    push(
        "N-gram",
        flag_value(&eff, "--ngram")
            .or_else(|| v.get("ngram").and_then(|s| s.as_str()).map(str::to_string))
            .or_else(|| v.get("qwen4_ngram").and_then(|s| s.as_str()).map(str::to_string)),
    );
    let vis_path = v
        .get("vision")
        .and_then(|o| o.get("mmproj"))
        .and_then(|s| s.as_str())
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            flag_value(&eff, "--vision")
                .filter(|s| !s.eq_ignore_ascii_case("on") && !s.eq_ignore_ascii_case("off"))
        });
    push("视觉", vis_path);
    push(
        "Tokenizer",
        v.get("tokenizer")
            .and_then(|s| s.as_str())
            .map(str::to_string),
    );
    out
}

/// 从 Strata 运行配置中提取最适合「转入模型库」的主模型文件路径（优先真实 `.gguf`/`.strata` 文件，避免误取 `--pack` 目录）。
pub fn strata_primary_model_file_from_config(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return None;
    }
    let args = json_arg_list(v.get("args"));
    let user = json_arg_list(v.get("user_args"));
    let eff = effective_args(&args, &user);
    let own_shard1 = v
        .get("own_gguf_files")
        .and_then(|o| o.get("shard1"))
        .and_then(|s| s.as_str())
        .map(str::to_string);
    let candidates = [
        own_shard1,
        flag_value(&eff, "--model"),
        flag_value(&eff, "--native"),
        flag_value(&eff, "--pack"),
    ];
    let looks_model_file = |s: &str| {
        let low = s.to_ascii_lowercase();
        low.ends_with(".gguf") || low.ends_with(".strata") || Path::new(s).is_file()
    };
    for cand in candidates.iter().flatten() {
        let t = cand.trim();
        if !t.is_empty() && looks_model_file(t) {
            return Some(t.to_string());
        }
    }
    candidates
        .into_iter()
        .flatten()
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
}

/// 将 Strata 运行配置中的资源、Qwen4 加载项与投机高级字段写回 JSON（CLI 项写入 user_args 覆盖层）。
pub fn save_strata_extra_to_config(path: &Path, extra: &StrataConfigExtra) -> std::io::Result<()> {
    let raw = std::fs::read_to_string(path)?;
    let mut v: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是 Strata 运行配置（缺少 args 数组）",
        ));
    }
    let obj = v.as_object_mut().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "运行配置不是 JSON 对象")
    })?;
    let args_list = json_arg_list(obj.get("args"));
    let vr = extra.vram_reserve_mib.trim();
    if vr.is_empty() {
        obj.remove("vram_reserve_mib");
        obj.remove("ui_reserve_applied");
    } else {
        let n = vr
            .parse::<u64>()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        obj.insert("vram_reserve_mib".to_string(), serde_json::Value::from(n));
        if obj.contains_key("ui_reserve_applied") {
            obj.insert("ui_reserve_applied".to_string(), serde_json::Value::from(n));
        }
    }
    let rp = extra.resource_profile.trim();
    if rp.is_empty() {
        obj.remove("ui_resource_profile");
    } else {
        obj.insert(
            "ui_resource_profile".to_string(),
            serde_json::Value::String(rp.to_string()),
        );
    }

    for (key, val) in [
        ("qwen4_mtp", &extra.qwen4_mtp),
        ("qwen4_mtp_mode", &extra.qwen4_mtp_mode),
        ("thinking", &extra.thinking),
        ("effort", &extra.effort),
        ("tokenizer", &extra.tokenizer),
    ] {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            obj.remove(key);
        } else {
            obj.insert(
                key.to_string(),
                serde_json::Value::String(trimmed.to_string()),
            );
        }
    }
    let mtp_spec_trim = extra.qwen4_mtp_spec.trim();
    if mtp_spec_trim.is_empty() {
        obj.remove("qwen4_mtp_spec");
    } else {
        let n = mtp_spec_trim
            .parse::<u64>()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        obj.insert("qwen4_mtp_spec".to_string(), serde_json::Value::from(n));
    }
    let ng_trim = extra.ngram.trim();
    for ng_key in ["ngram", "qwen4_ngram"] {
        if ng_trim.is_empty() {
            obj.remove(ng_key);
        } else if obj.contains_key(ng_key) {
            obj.insert(
                ng_key.to_string(),
                serde_json::Value::String(ng_trim.to_string()),
            );
        }
    }
    let th_trim = extra.thinking.trim();
    if th_trim.is_empty() {
        obj.remove("ui_thinking_written");
    } else if obj.contains_key("ui_thinking_written") {
        obj.insert(
            "ui_thinking_written".to_string(),
            serde_json::Value::String(th_trim.to_string()),
        );
    }

    let user = json_arg_list(obj.get("user_args"));
    let mut groups = arg_groups(&user);
    // 若原配置使用 CLI `--vram-reserve-mib`（如 Strata 0.2.29 GSQ-RCO），同步写入 user_args 覆盖层
    if !vr.is_empty()
        && (flag_present(&args_list, "--vram-reserve-mib") || flag_present(&user, "--vram-reserve-mib"))
    {
        set_group(&mut groups, "--vram-reserve-mib", Some(vr.to_string()));
    } else if vr.is_empty() {
        set_group(&mut groups, "--vram-reserve-mib", None);
    }
    for (flag, val) in [
        ("--spec", &extra.spec),
        ("--spec-min-p", &extra.spec_min_p),
        ("--dflash", &extra.dflash),
        ("--draft-conf", &extra.draft_conf),
        ("--draft-cap", &extra.draft_cap),
        ("--expert-cache", &extra.expert_cache),
        ("--prefill", &extra.prefill),
        ("--ple-gguf", &extra.ple_gguf),
        ("--ngram", &extra.ngram),
    ] {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            set_group(&mut groups, flag, None);
        } else {
            set_group(&mut groups, flag, Some(trimmed.to_string()));
        }
    }
    let flat: Vec<serde_json::Value> = groups
        .iter()
        .flatten()
        .map(|s| serde_json::Value::String(s.clone()))
        .collect();
    obj.insert("user_args".to_string(), serde_json::Value::Array(flat));

    let out = serde_json::to_string_pretty(&v)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::config::atomic_write(path, format!("{}\n", out).as_bytes())
}

/// 将 Strata 运行配置 JSON 中匹配 `old_paths` 的伴随组件路径（视觉 / PLE / MTP / N-gram / DFlash2）统一改指 `new_path`。
/// 返回 `Ok(true)` 表示至少更新了一处路径并成功写盘。
pub fn repoint_strata_config_companion<F>(
    path: &Path,
    old_paths: &[String],
    new_path: &str,
    same_path: F,
) -> std::io::Result<bool>
where
    F: Fn(&str, &str) -> bool,
{
    let mut changed = false;
    if let Some(mut vcfg) = load_strata_vision_from_config(path) {
        if !vcfg.mmproj.trim().is_empty() && old_paths.iter().any(|op| same_path(&vcfg.mmproj, op)) {
            vcfg.mmproj = new_path.to_string();
            save_strata_vision_to_config(path, &vcfg)?;
            changed = true;
        }
    }
    if let Some(mut extra) = load_strata_extra_from_config(path) {
        let mut extra_changed = false;
        for field in [
            &mut extra.ple_gguf,
            &mut extra.qwen4_mtp,
            &mut extra.ngram,
            &mut extra.dflash,
        ] {
            if !field.trim().is_empty() && old_paths.iter().any(|op| same_path(field, op)) {
                *field = new_path.to_string();
                extra_changed = true;
            }
        }
        if extra_changed {
            save_strata_extra_to_config(path, &extra)?;
            changed = true;
        }
    }
    Ok(changed)
}

/// 替换脚本中 `--config <旧.json>` 的路径为新 JSON 路径（用于原配置移动/删除后重新指定）。
pub fn update_strata_run_config_path(content: &str, new_json: &str) -> String {
    let clean = new_json.trim();
    if clean.is_empty() {
        return content.to_string();
    }
    let quoted = format!("\"{}\"", clean.trim_matches('"'));
    let (out, hit) = replace_flag_non_comment(content, &["--config"], &quoted);
    if hit {
        out
    } else {
        content.to_string()
    }
}

/// 将无 `--config` 的 Strata 脚本原地转换为 Strata 运行配置包装脚本（保留原编号、名称、端口与备注）。
pub fn convert_script_to_strata_config(
    sc: &ModelScript,
    cfg_json: &Path,
    strata_hint: &str,
) -> Result<String, String> {
    let raw = std::fs::read_to_string(cfg_json).map_err(|e| crate::tf!("读取配置失败：{}", e))?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}'))
        .map_err(|e| crate::tf!("JSON 解析失败：{}", e))?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(crate::i18n::t("不是有效的 Strata 配置文件（缺少 args 参数数组）").to_string());
    }
    let port = v
        .get("port")
        .and_then(|p| p.as_u64())
        .filter(|&p| p > 0 && p <= 65535)
        .map(|p| p.to_string())
        .unwrap_or_else(|| {
            if sc.port.trim().is_empty() {
                "8080".to_string()
            } else {
                sc.port.trim().to_string()
            }
        });
    let cwd = v.get("cwd").and_then(|s| s.as_str()).unwrap_or("");
    let (work_dir, python, server_py) = resolve_strata_server_entry(cwd, strata_hint);
    let abs_json = std::fs::canonicalize(cfg_json)
        .unwrap_or_else(|_| cfg_json.to_path_buf())
        .display()
        .to_string();
    let abs_json = abs_json
        .strip_prefix(r"\\?\")
        .unwrap_or(&abs_json)
        .to_string();
    let existing_note = read_meta(&sc.path, "@note").unwrap_or_else(|| {
        let fname = cfg_json
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("strata.json");
        format!("关联 Strata 配置：{}", fname)
    });
    let num = &sc.num;
    let name = &sc.name;
    let is_bat = sc
        .path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("bat"));
    let content = if is_bat {
        let cd_line = if work_dir.is_empty() {
            String::new()
        } else {
            format!("cd /d \"{}\"\r\n", work_dir)
        };
        format!(
            "@echo off\r\nchcp 65001 >nul\r\nrem @num {num}\r\nrem @name {name}\r\nrem @kind strata\r\nrem @port {port}\r\nrem @note {existing_note}\r\n\r\nset \"PORT={port}\"\r\nif \"%LAN_HOST%\"==\"\" set \"LAN_HOST=127.0.0.1\"\r\n{cd_line}\"{python}\" \"{server_py}\" --engine strata --config \"{abs_json}\" --host %LAN_HOST% --port %PORT%\r\n"
        )
    } else {
        let cd_line = if work_dir.is_empty() {
            String::new()
        } else {
            format!("cd \"{}\" || exit 1\n", work_dir)
        };
        format!(
            "#!/usr/bin/env bash\n# @num {num}\n# @name {name}\n# @kind strata\n# @port {port}\n# @note {existing_note}\n\nif [ \"${{1:-}}\" = \"--stop\" ]; then exit 0; fi\nPORT={port}\n{cd_line}\"{python}\" \"{server_py}\" --engine strata --config \"{abs_json}\" --host \"${{LAN_HOST:-127.0.0.1}}\" --port \"$PORT\"\n"
        )
    };
    sc.write_content(&content)
        .map_err(|e| crate::tf!("保存失败：{}", e))?;
    Ok(abs_json)
}

/// 导入外部 `.bat`/`.sh` 脚本复制到 `scripts/<kind>/` 前，将相对路径或 `%~dp0` 引用的
/// `--config`、`-m`/`--model`/`--model-path`、`--mmproj` 及 `MODEL=`/`MMPROJ=` 改写为基于原目录的规范绝对路径，
/// 防止脚本挪进 `scripts/` 目录后找不到同目录下的 JSON 配置或模型文件。
pub fn absolutize_imported_script_paths(content: &str, src_dir: &Path) -> String {
    let mut out = content.to_string();
    let canonical_str = |p: &Path| -> String {
        let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let s = abs.display().to_string();
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
    };
    let resolve_if_relative = |raw: &str, require_exists: bool| -> Option<String> {
        let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
        if trimmed.is_empty() {
            return None;
        }
        let has_dp0 = trimmed.to_ascii_lowercase().contains("%~dp0");
        let p_raw = Path::new(trimmed);
        // 已经是绝对路径且不含 %~dp0 则不动
        if !has_dp0 && (p_raw.is_absolute() || is_windows_abs_path(trimmed)) {
            return None;
        }
        // 含未展开环境变量（非 %~dp0）且不在脚本内定义时保守不动
        let expanded = expand_script_vars(trimmed, content, Some(src_dir));
        if expanded.is_empty() || expanded.contains('%') || expanded.contains('$') {
            return None;
        }
        let p_exp = Path::new(&expanded);
        #[allow(unused_mut)]
        let mut cand = if p_exp.is_absolute() || is_windows_abs_path(&expanded) {
            p_exp.to_path_buf()
        } else {
            src_dir.join(p_exp)
        };
        #[cfg(not(target_os = "windows"))]
        if !cand.exists() && expanded.contains('\\') {
            let slash_exp = expanded.replace('\\', "/");
            let alt = src_dir.join(slash_exp);
            if alt.exists() || !require_exists {
                cand = alt;
            }
        }
        if require_exists && !cand.exists() {
            return None;
        }
        Some(canonical_str(&cand))
    };

    // 1. 命令行开关：--config（.json 允许相对路径直接转绝对）、-m / --model / --model-path / --mmproj（仅目标存在时转绝对）
    let mut flag_targets: Vec<(&[&str], bool)> = vec![
        (&["--config"], false),
        (&["--model-path", "--model", "-m"], true),
        (&["--mmproj"], true),
        (&["--shard"], true),
    ];
    for (aliases, require_exists) in flag_targets.drain(..) {
        let mut found_raw: Option<String> = None;
        'scan: for line in out.lines() {
            if is_script_comment(line) || is_var_assign_line(line) {
                continue;
            }
            let toks = split_cmd_tokens(line);
            for (i, tok) in toks.iter().enumerate() {
                for f in aliases {
                    let cand = if let Some(v) = tok.strip_prefix(&format!("{}=", f)) {
                        v
                    } else if tok == f {
                        toks.get(i + 1).map(|s| s.as_str()).unwrap_or("")
                    } else {
                        continue;
                    };
                    if !cand.is_empty() && !cand.starts_with('-') {
                        found_raw = Some(cand.to_string());
                        break 'scan;
                    }
                }
            }
        }
        if let Some(raw_val) = found_raw {
            if aliases[0] == "--config" && !raw_val.to_ascii_lowercase().ends_with(".json") {
                continue;
            }
            if let Some(abs) = resolve_if_relative(&raw_val, require_exists) {
                let formatted = if abs.contains(char::is_whitespace) || aliases[0] == "--config" {
                    format!("\"{}\"", abs)
                } else {
                    abs
                };
                let (next, hit) = replace_flag_non_comment(&out, aliases, &formatted);
                if hit {
                    out = next;
                }
            }
        }
    }

    // 2. 变量赋值行、工作目录切换（cd /d "%~dp0"、cd "$(dirname "$0")"）与行首相对可执行文件路径
    let crlf = out.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = out.ends_with('\n');
    let abs_src_dir = canonical_str(src_dir);
    let mut changed_lines = false;
    let mut new_lines: Vec<String> = Vec::new();
    for raw_line in out.lines() {
        let line = raw_line.trim_end_matches('\r');
        let mut replaced_line: Option<String> = None;
        if !is_script_comment(line) {
            let trimmed = line.trim();
            let low = trimmed.to_ascii_lowercase();
            // 2a. 工作目录切换：cd /d "%~dp0" / cd "%~dp0" / cd "$(dirname "$0")"
            if low == "cd /d \"%~dp0\"" || low == "cd /d %~dp0" || low == "cd /d \"%~dp0\\\"" {
                replaced_line = Some(format!("cd /d \"{}\"", abs_src_dir));
            } else if low == "cd \"%~dp0\""
                || low == "cd %~dp0"
                || low == "cd \"%~dp0\\\""
                || low == "cd \"$(dirname \"$0\")\""
                || low == "cd \"$(dirname -- \"$0\")\""
                || low == "cd $(dirname \"$0\")"
            {
                replaced_line = Some(format!("cd \"{}\"", abs_src_dir));
            }
            // 2b. 变量赋值行：MODEL / MMPROJ / BIN / SERVER / LLAMA_DIR
            if replaced_line.is_none() {
                for key in ["MODEL", "MMPROJ", "NGRAM", "SHARD", "PLE", "BIN", "SERVER", "LLAMA_DIR"] {
                    let key_eq = format!("{}=", key);
                    if low.starts_with("set ") || low.starts_with("set\t") {
                        let rest = trimmed[3..].trim();
                        let quoted = rest.starts_with('"') && rest.ends_with('"');
                        let inner = rest.trim_matches('"');
                        if let Some(val) = inner.strip_prefix(&key_eq) {
                            if let Some(abs) = resolve_if_relative(val, true) {
                                replaced_line = Some(if quoted || abs.contains(char::is_whitespace) {
                                    format!("set \"{}={}\"", key, abs)
                                } else {
                                    format!("set {}={}", key, abs)
                                });
                                break;
                            }
                        }
                    } else if let Some(val) = trimmed.strip_prefix(&key_eq) {
                        if let Some(abs) = resolve_if_relative(val, true) {
                            replaced_line = Some(format!("{}=\"{}\"", key, abs));
                            break;
                        }
                    }
                }
            }
            // 2c. 行首相对可执行文件路径（如 .\llama-server.exe / ./llama-server / "%~dp0strata.exe"）
            if replaced_line.is_none() && !is_var_assign_line(line) {
                let lead_ws_len = line.len() - line.trim_start().len();
                let lead_ws = &line[..lead_ws_len];
                let rest = &line[lead_ws_len..];
                let (first_span, first_unquoted) = if let Some(r) = rest.strip_prefix('"') {
                    if let Some(end) = r.find('"') {
                        (&rest[..end + 2], &r[..end])
                    } else {
                        (rest, r)
                    }
                } else {
                    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    (&rest[..end], &rest[..end])
                };
                let looks_rel_exe = first_unquoted.starts_with("./")
                    || first_unquoted.starts_with(".\\")
                    || first_unquoted.starts_with("../")
                    || first_unquoted.starts_with("..\\")
                    || first_unquoted.to_ascii_lowercase().contains("%~dp0")
                    || first_unquoted.contains('/')
                    || first_unquoted.contains('\\');
                if looks_rel_exe {
                    if let Some(abs) = resolve_if_relative(first_unquoted, true) {
                        if Path::new(&abs).is_file() {
                            let formatted = if abs.contains(char::is_whitespace) || first_span.starts_with('"') {
                                format!("\"{}\"", abs)
                            } else {
                                abs
                            };
                            replaced_line = Some(format!(
                                "{}{}{}",
                                lead_ws,
                                formatted,
                                &rest[first_span.len()..]
                            ));
                        }
                    }
                }
            }
        }
        if let Some(rl) = replaced_line {
            new_lines.push(rl);
            changed_lines = true;
        } else {
            new_lines.push(line.to_string());
        }
    }
    if changed_lines {
        out = new_lines.join(nl);
        if trailing_nl {
            out.push_str(nl);
        }
    }
    out
}

/// 判断文件是否为 Strata 生成的运行配置 JSON（如 `strata-iq3_xxs.json`）。
pub fn is_strata_json_config(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let is_json = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false);
    if !is_json {
        return false;
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{FEFF}')) else {
        return false;
    };
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return false;
    }
    let exe_strata = v
        .get("exe")
        .and_then(|s| s.as_str())
        .is_some_and(|s| s.to_ascii_lowercase().contains("strata"));
    exe_strata
        || v.get("model_name").and_then(|s| s.as_str()).is_some()
        || v.get("vision").and_then(|o| o.get("mmproj")).is_some()
        || v.get("tokenizer").and_then(|s| s.as_str()).is_some()
}

/// 根据 Strata 运行配置的 `cwd` 与设置页路径，解析出 `(work_dir, python, server_py)`。
pub(super) fn resolve_strata_server_entry(cwd: &str, strata_hint: &str) -> (String, String, String) {
    let cwd_trim = cwd.trim();
    let hint_trim = strata_hint.trim();
    let mut work_dir = if !cwd_trim.is_empty() {
        cwd_trim.to_string()
    } else {
        hint_trim.to_string()
    };
    let sep = std::path::MAIN_SEPARATOR;
    let mut server_py = if !work_dir.is_empty() {
        let cand = Path::new(&work_dir).join("serve").join("server.py");
        if cand.is_file() {
            cand.display().to_string()
        } else {
            format!("{}{}serve{}server.py", work_dir.trim_end_matches(['/', '\\']), sep, sep)
        }
    } else {
        format!("serve{}server.py", sep)
    };
    // 若 cwd 下找不到 serve/server.py，依次探测 cwd/control、cwd/terminal、strata_hint 及其 components/control
    if !Path::new(&server_py).is_file() {
        let mut dir_cands: Vec<PathBuf> = Vec::new();
        if !cwd_trim.is_empty() {
            let cwd_p = Path::new(cwd_trim);
            dir_cands.push(cwd_p.join("control"));
            dir_cands.push(cwd_p.join("terminal"));
        }
        if !hint_trim.is_empty() {
            let hp = Path::new(hint_trim);
            dir_cands.push(hp.to_path_buf());
            dir_cands.push(hp.join("control"));
            dir_cands.push(hp.join("terminal"));
        }
        let mut found = false;
        for base in dir_cands {
            let cand = base.join("serve").join("server.py");
            if cand.is_file() {
                work_dir = base.display().to_string();
                server_py = cand.display().to_string();
                found = true;
                break;
            }
        }
        if !found {
            let mut ctrl_roots: Vec<PathBuf> = Vec::new();
            if !hint_trim.is_empty() {
                ctrl_roots.push(Path::new(hint_trim).join("components").join("control"));
            }
            if let Some(comp_dir) = crate::system::strata_components_dir_with_hint(
                if hint_trim.is_empty() { None } else { Some(hint_trim) },
            ) {
                let c = comp_dir.join("control");
                if !ctrl_roots.contains(&c) {
                    ctrl_roots.push(c);
                }
            }
            for ctrl in ctrl_roots {
                if let Ok(rd) = std::fs::read_dir(ctrl) {
                    let mut vers: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                    vers.sort_by(|a, b| {
                        let key = |p: &Path| -> Vec<u32> {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("")
                                .split('.')
                                .map(|s| s.parse::<u32>().unwrap_or(0))
                                .collect()
                        };
                        key(b).cmp(&key(a))
                    });
                    for ver_dir in vers {
                        let cand = ver_dir.join("serve").join("server.py");
                        if cand.is_file() {
                            work_dir = ver_dir.display().to_string();
                            server_py = cand.display().to_string();
                            found = true;
                            break;
                        }
                    }
                }
                if found {
                    break;
                }
            }
        }
    }
    // 查找 Strata 自带嵌入式 Python / .venv，找不到则回退系统 python/python3
    let py_rels: &[&str] = if cfg!(windows) {
        &["python\\python.exe", ".venv\\Scripts\\python.exe", "venv\\Scripts\\python.exe"]
    } else {
        &["python/bin/python3", "python/bin/python", ".venv/bin/python3", ".venv/bin/python", "venv/bin/python3"]
    };
    let mut python = if cfg!(windows) { "python".to_string() } else { "python3".to_string() };
    let mut probe_bases: Vec<PathBuf> = Vec::new();
    if !work_dir.is_empty() {
        let wd = PathBuf::from(&work_dir);
        probe_bases.push(wd.clone());
        if let Some(p) = wd.parent() {
            probe_bases.push(p.to_path_buf());
            if let Some(p2) = p.parent() {
                probe_bases.push(p2.to_path_buf());
                if let Some(p3) = p2.parent() {
                    probe_bases.push(p3.to_path_buf());
                }
            }
        }
    }
    if !hint_trim.is_empty() {
        let hp = PathBuf::from(hint_trim);
        probe_bases.push(hp.clone());
        probe_bases.push(hp.join("control"));
    }
    'find_py: for base in probe_bases {
        for rel in py_rels {
            let cand = base.join(rel);
            if cand.is_file() {
                python = cand.display().to_string();
                break 'find_py;
            }
        }
    }
    (work_dir, python, server_py)
}

/// 将 Strata 运行配置 JSON（如 `strata-iq3_xxs.json`）导入为 `scripts/strata/` 下的启动包装脚本。
/// 保留原 JSON 的全部参数（--pack / --ple-gguf / --mtp / vision 等），并无缝接入启动器的端口、参数与视觉编辑。
pub fn import_strata_json_config(
    src: &Path,
    existing: &[ModelScript],
    strata_hint: &str,
) -> Result<PathBuf, String> {
    let raw = std::fs::read_to_string(src).map_err(|e| crate::tf!("读取配置失败：{}", e))?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}'))
        .map_err(|e| crate::tf!("JSON 解析失败：{}", e))?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(crate::i18n::t("不是有效的 Strata 配置文件（缺少 args 参数数组）").to_string());
    }
    let model_name = v
        .get("model_name")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            src.file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "strata-model".to_string());
    let port = v
        .get("port")
        .and_then(|p| p.as_u64())
        .filter(|&p| p > 0 && p <= 65535)
        .map(|p| p.to_string())
        .unwrap_or_else(|| "8080".to_string());
    let cwd = v.get("cwd").and_then(|s| s.as_str()).unwrap_or("");
    let (work_dir, python, server_py) = resolve_strata_server_entry(cwd, strata_hint);

    // 获取规范化的绝对路径（Windows 下去掉 \\?\ 前缀，避免 cmd/python 不认）
    let abs_json = std::fs::canonicalize(src)
        .unwrap_or_else(|_| src.to_path_buf())
        .display()
        .to_string();
    let abs_json = abs_json
        .strip_prefix(r"\\?\")
        .unwrap_or(&abs_json)
        .to_string();
    let json_fname = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("strata.json");

    let used: std::collections::HashSet<u32> = existing
        .iter()
        .filter(|s| s.kind == ScriptKind::Strata)
        .filter_map(|s| s.num.parse::<u32>().ok())
        .collect();
    let next_num = (1u32..=99).find(|n| !used.contains(n)).unwrap_or(99);
    let num = format!("{:02}", next_num);
    let safe_name: String = model_name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let safe_name = safe_name.trim().to_string();
    let safe_name = if safe_name.is_empty() { "strata".to_string() } else { safe_name };

    let dir = scripts_dir().join(kind_dir(ScriptKind::Strata));
    std::fs::create_dir_all(&dir).map_err(|e| crate::tf!("创建脚本目录失败：{}", e))?;
    let ext = if cfg!(windows) { "bat" } else { "sh" };
    let mut dst = dir.join(format!("{}-{}.{}", num, safe_name, ext));
    if dst.exists() {
        for n in 2usize..=999 {
            let cand = dir.join(format!("{}-{}-{}.{}", num, safe_name, n, ext));
            if !cand.exists() {
                dst = cand;
                break;
            }
        }
    }

    let note = format!("从 Strata 配置导入：{}", json_fname);
    let content = if cfg!(windows) {
        let cd_line = if work_dir.is_empty() {
            String::new()
        } else {
            format!("cd /d \"{}\"\r\n", work_dir)
        };
        format!(
            "@echo off\r\nchcp 65001 >nul\r\nrem @num {num}\r\nrem @name {model_name}\r\nrem @kind strata\r\nrem @port {port}\r\nrem @note {note}\r\n\r\nset \"PORT={port}\"\r\nif \"%LAN_HOST%\"==\"\" set \"LAN_HOST=127.0.0.1\"\r\n{cd_line}\"{python}\" \"{server_py}\" --engine strata --config \"{abs_json}\" --host %LAN_HOST% --port %PORT%\r\n"
        )
    } else {
        let cd_line = if work_dir.is_empty() {
            String::new()
        } else {
            format!("cd \"{}\" || exit 1\n", work_dir)
        };
        format!(
            "#!/usr/bin/env bash\n# @num {num}\n# @name {model_name}\n# @kind strata\n# @port {port}\n# @note {note}\n\nif [ \"${{1:-}}\" = \"--stop\" ]; then exit 0; fi\nPORT={port}\n{cd_line}\"{python}\" \"{server_py}\" --engine strata --config \"{abs_json}\" --host \"${{LAN_HOST:-127.0.0.1}}\" --port \"$PORT\"\n"
        )
    };

    crate::config::atomic_write(&dst, content.as_bytes())
        .map_err(|e| crate::tf!("写入启动脚本失败：{}", e))?;
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755));
    }
    Ok(dst)
}

/// 基准测试单组结果。
#[derive(Clone, Debug)]
pub struct BenchPoint {
    pub label: String,
    pub ngl: i32,
    pub fa: String,
    pub tps: f64, // tokens per second（tg 生成速度）
}

/// 从脚本中推断 llama-server 所在目录（用于外部导入的 .bat 未设 LLAMA_DIR 时定位同目录的 llama-bench）。
fn infer_llama_dir_from_content(content: &str, script_dir: Option<&Path>) -> Option<PathBuf> {
    for line in content.lines() {
        if is_script_comment(line) {
            continue;
        }
        for tok in split_cmd_tokens(line) {
            let expanded = expand_script_vars(&tok, content, script_dir);
            let low = expanded.to_ascii_lowercase();
            if low.ends_with("llama-server.exe") || low.ends_with("llama-server") {
                if let Some(parent) = Path::new(&expanded).parent() {
                    if !parent.as_os_str().is_empty() {
                        return Some(parent.to_path_buf());
                    }
                }
            }
        }
    }
    None
}

/// 实测基准优化：跑 llama-bench 测多组参数，返回结果列表（按 tps 降序）。
/// 返回 None 表示无法获取模型路径或找不到 llama-bench。
pub fn bench_optimize(s: &ModelScript, configured_llama_dir: &str) -> Option<Vec<BenchPoint>> {
    let content = s.read_content();
    let model = extract_model_path_in(&content, s.path.parent())?;
    let exe = if is_windows() { "llama-bench.exe" } else { "llama-bench" };

    // llama-bench 路径：优先用设置页 / current.txt 解析出的目录，其次脚本内的 LLAMA_DIR，
    // 再次从命令行中的 llama-server 路径推断同目录，最后回落 PATH
    let llama_bin = {
        let cfg_dir = configured_llama_dir.trim();
        if !cfg_dir.is_empty() {
            std::path::Path::new(cfg_dir).join(exe).display().to_string()
        } else if let Some(dir) = extract_var(&content, "LLAMA_DIR").filter(|d| !d.trim().is_empty()) {
            let expanded = expand_script_vars(&dir, &content, s.path.parent());
            std::path::Path::new(expanded.trim()).join(exe).display().to_string()
        } else if let Some(dir) = infer_llama_dir_from_content(&content, s.path.parent()) {
            dir.join(exe).display().to_string()
        } else {
            exe.to_string()
        }
    };

    // 测试矩阵：ngl 99（全 GPU）配 fa on/off，ngl 0（纯 CPU）对照
    let combos: Vec<(i32, &str)> = vec![
        (99, "on"),
        (99, "off"),
        (0, "on"),
    ];

    let mut results = Vec::new();
    for (ngl, fa) in combos {
        let label = if ngl == 99 {
            format!("GPU(ngl99) fa={}", fa)
        } else {
            format!("CPU(ngl0) fa={}", fa)
        };
        let mut cmd = crate::proc::hidden(&llama_bin);
        cmd.arg("-m").arg(&model)
            .arg("-ngl").arg(ngl.to_string())
            .arg("-fa").arg(fa)
            .arg("-n").arg("128")
            .arg("-p").arg("256")
            .arg("-r").arg("1")
            .arg("--no-warmup");
        let (ok, stdout) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(90),
            false,
        );
        if !ok && stdout.is_empty() {
            return None;
        }
        let tps = parse_bench_tg(&stdout);
        results.push(BenchPoint {
            label,
            ngl,
            fa: fa.to_string(),
            tps,
        });
    }

    // 按 tps 降序
    results.sort_by(|a, b| b.tps.partial_cmp(&a.tps).unwrap_or(std::cmp::Ordering::Equal));
    Some(results)
}

// ============ GGUF 头解析：算 KV cache 好定 ctx ============

/// GGUF `general.file_type` 枚举值 → 人类可读量化名称（对齐 llama.cpp `LLAMA_FTYPE_*`）。
pub fn gguf_file_type_name(ft: u32) -> Option<&'static str> {
    Some(match ft {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4_MOE",
        _ => return None,
    })
}

/// GGUF 头里挑出来的模型规格与 KV cache 估算参数。
#[derive(Clone, Default)]
pub struct GgufMeta {
    /// general.architecture，比如 qwen4exp / qwen35 / qwen35moe / gemma4 / hy_v3
    pub arch: String,
    /// general.name（模型官方名，导入 Ollama blob 或重命名后也能识别原名）
    pub name: String,
    /// general.size_label（参数规模标签，如 35B-A3B / 8B / 72B）
    pub size_label: String,
    /// general.file_type（GGUF 量化类型编号）
    pub file_type: Option<u32>,
    /// general.organization 或 general.author
    pub organization: String,
    /// general.license
    pub license: String,
    pub block_count: u64,
    pub head_count: u64,
    pub head_count_kv: u64,
    pub embedding_length: u64,
    pub feed_forward_length: u64,
    pub context_length: u64,
    /// 显式给的 key/value 维度（Qwen 这类会给，比 embedding/heads 更准）
    pub key_length: u64,
    pub value_length: u64,
    /// 混合注意力模型（Qwen3.5 这类）：每隔 N 层才有一层全注意力，只有这些层占 KV
    pub full_attention_interval: u64,
    /// 滑动窗口注意力大小（如 Mistral / Gemma 的 sliding_window）
    pub sliding_window: u64,
    /// RoPE 旋转位置编码基频（`<arch>.rope.freq_base`）
    pub rope_freq_base: f32,
    /// 词表大小（优先取 `<arch>.vocab_size` 或 `tokenizer.ggml.tokens` 数组长度）
    pub vocab_size: u64,
    /// MoE 模型总专家数与每 token 激活专家数（如 Qwen4 128 专家 / 8 激活）
    pub expert_count: u64,
    pub expert_used_count: u64,
    /// GGUF 张量总数、是否内置聊天模板及模板正文（上限 64 KiB）
    pub tensor_count: u64,
    pub has_chat_template: bool,
    pub chat_template: String,
}

impl GgufMeta {
    /// 解析后的量化名称（来自 `general.file_type`）。
    pub fn quant_name(&self) -> Option<&'static str> {
        self.file_type.and_then(gguf_file_type_name)
    }

    /// 每 token 的 KV cache 字节数（f16 存 K 和 V，各一份）。
    pub fn kv_bytes_per_token(&self) -> u64 {
        if self.block_count == 0
            || self.head_count_kv == 0
            || self.head_count == 0
            || self.embedding_length == 0
        {
            return 0;
        }
        let head_dim = self.embedding_length / self.head_count;
        let k = if self.key_length > 0 { self.key_length } else { head_dim };
        let v = if self.value_length > 0 { self.value_length } else { head_dim };
        // 混合注意力：只有 1/full_attention_interval 的层真正存 KV（SSM 层没有）
        let layers = self
            .block_count
            .checked_div(self.full_attention_interval)
            .unwrap_or(self.block_count);
        if layers == 0 {
            return 0;
        }
        // k + v 两份，每份 f16 两个字节（防损坏 GGUF 头部超大数值触发溢出）
        k.checked_add(v)
            .and_then(|kv| layers.checked_mul(self.head_count_kv)?.checked_mul(kv)?.checked_mul(2))
            .unwrap_or(0)
    }
}

struct GgufReader<R: std::io::Read + std::io::Seek> {
    r: R,
}

impl<R: std::io::Read + std::io::Seek> GgufReader<R> {
    fn take_exact(&mut self, buf: &mut [u8]) -> Option<()> {
        self.r.read_exact(buf).ok()
    }
    fn skip_bytes(&mut self, n: u64) -> Option<()> {
        let off = i64::try_from(n).ok()?;
        self.r.seek_relative(off).ok()
    }
    fn u16(&mut self) -> Option<u16> {
        let mut b = [0u8; 2];
        self.take_exact(&mut b)?;
        Some(u16::from_le_bytes(b))
    }
    fn u32(&mut self) -> Option<u32> {
        let mut b = [0u8; 4];
        self.take_exact(&mut b)?;
        Some(u32::from_le_bytes(b))
    }
    fn i32(&mut self) -> Option<i32> {
        let mut b = [0u8; 4];
        self.take_exact(&mut b)?;
        Some(i32::from_le_bytes(b))
    }
    fn f32(&mut self) -> Option<f32> {
        let mut b = [0u8; 4];
        self.take_exact(&mut b)?;
        Some(f32::from_le_bytes(b))
    }
    fn u64(&mut self) -> Option<u64> {
        let mut b = [0u8; 8];
        self.take_exact(&mut b)?;
        Some(u64::from_le_bytes(b))
    }
    fn i64(&mut self) -> Option<i64> {
        let mut b = [0u8; 8];
        self.take_exact(&mut b)?;
        Some(i64::from_le_bytes(b))
    }
    fn f64(&mut self) -> Option<f64> {
        let mut b = [0u8; 8];
        self.take_exact(&mut b)?;
        Some(f64::from_le_bytes(b))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u64()?;
        // 单个字符串上限 16 MiB，避免损坏文件触发巨额分配
        if n > 16 * 1024 * 1024 {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        self.take_exact(&mut b)?;
        Some(String::from_utf8_lossy(&b).to_string())
    }
    fn scalar_size(ty: u32) -> Option<u64> {
        match ty {
            0 | 1 | 7 => Some(1),
            2 | 3 => Some(2),
            4..=6 => Some(4),
            10..=12 => Some(8),
            _ => None,
        }
    }
    /// 按 GGUF 的类型编号跳过一段值（标量数组直接 O(1) seek，嵌套数组限制深度防栈溢出）。
    fn skip(&mut self, ty: u32, depth: u8) -> Option<()> {
        if depth > 8 {
            return None;
        }
        if let Some(sz) = Self::scalar_size(ty) {
            return self.skip_bytes(sz);
        }
        match ty {
            8 => {
                let n = self.u64()?;
                if n > 64 * 1024 * 1024 {
                    return None;
                }
                self.skip_bytes(n)?;
            }
            9 => {
                let et = self.u32()?;
                let n = self.u64()?;
                if let Some(sz) = Self::scalar_size(et) {
                    let bytes = n.checked_mul(sz)?;
                    self.skip_bytes(bytes)?;
                } else {
                    if n > 2_000_000 {
                        return None;
                    }
                    for _ in 0..n {
                        self.skip(et, depth + 1)?;
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// 只流式读取 gguf 头部的 metadata（不加载权重，也不再预分配 64MB 缓冲）。失败返回 None。
///
/// 注意 key 的前缀跟着 `general.architecture` 走：先收集数值/浮点 KV 再按 `<arch>.<字段>` 匹配，
/// 即使 `general.architecture` 出现在后方也能正确读取。
pub fn read_gguf_meta(path: &str) -> Option<GgufMeta> {
    let f = std::fs::File::open(path).ok()?;
    let mut c = GgufReader {
        r: std::io::BufReader::with_capacity(64 * 1024, f),
    };
    let mut magic = [0u8; 4];
    c.take_exact(&mut magic)?;
    if &magic != b"GGUF" {
        return None;
    }
    let _version = c.u32()?;
    let tensor_count = c.u64()?;
    let kv_count = c.u64()?;
    if kv_count > 65_536 {
        return None;
    }

    let mut arch = String::new();
    let mut general_name = String::new();
    let mut size_label = String::new();
    let mut organization = String::new();
    let mut license = String::new();
    let mut file_type: Option<u32> = None;
    let mut tokens_vocab: u64 = 0;
    let mut has_chat_template = false;
    let mut chat_template = String::new();
    let mut nums: Vec<(String, u64)> = Vec::new();
    let mut floats: Vec<(String, f32)> = Vec::new();
    for _ in 0..kv_count {
        let key = c.string()?;
        let ty = c.u32()?;
        let mut num: Option<u64> = None;
        let mut flt: Option<f32> = None;
        let mut arr_max: Option<u64> = None;
        match ty {
            2 => num = c.u16().map(|v| v as u64),
            4 => num = c.u32().map(|v| v as u64),
            5 => num = c.i32().and_then(|v| u64::try_from(v).ok()),
            6 => flt = c.f32().filter(|v| v.is_finite() && *v > 0.0),
            10 => num = c.u64(),
            11 => num = c.i64().and_then(|v| u64::try_from(v).ok()),
            12 => flt = c.f64().map(|v| v as f32).filter(|v| v.is_finite() && *v > 0.0),
            8 => {
                match key.as_str() {
                    "general.architecture" => arch = c.string()?,
                    "general.name" => general_name = c.string()?,
                    "general.size_label" => size_label = c.string()?,
                    "general.organization" => organization = c.string()?,
                    "general.author" => {
                        let a = c.string()?;
                        if organization.is_empty() {
                            organization = a;
                        }
                    }
                    "general.license" => license = c.string()?,
                    "tokenizer.chat_template" => {
                        has_chat_template = true;
                        let n = c.u64()?;
                        if n <= 65_536 {
                            let mut b = vec![0u8; n as usize];
                            c.take_exact(&mut b)?;
                            chat_template = String::from_utf8_lossy(&b).to_string();
                        } else if n <= 64 * 1024 * 1024 {
                            c.skip_bytes(n)?;
                        } else {
                            return None;
                        }
                    }
                    _ => {
                        c.skip(8, 0)?;
                    }
                }
                continue;
            }
            9 => {
                // head_count_kv / full_attention_interval 这类有时是每层一个值的数组，取最大值；
                // tokenizer.ggml.tokens 顺便记录数组长度作为词表大小，避免额外分配字符串内存。
                let et = c.u32()?;
                let n = c.u64()?;
                if key == "tokenizer.ggml.tokens" && n > 0 {
                    tokens_vocab = n;
                }
                if et == 4 && n <= 4096 {
                    for _ in 0..n {
                        let v = c.u32()? as u64;
                        arr_max = Some(arr_max.map_or(v, |m: u64| m.max(v)));
                    }
                } else if let Some(sz) = GgufReader::<std::io::BufReader<std::fs::File>>::scalar_size(et) {
                    let bytes = n.checked_mul(sz)?;
                    c.skip_bytes(bytes)?;
                } else {
                    if n > 2_000_000 {
                        return None;
                    }
                    for _ in 0..n {
                        c.skip(et, 1)?;
                    }
                }
            }
            _ => {
                c.skip(ty, 0)?;
            }
        }
        if key == "general.file_type" {
            if let Some(v) = num.and_then(|n| u32::try_from(n).ok()) {
                file_type = Some(v);
            }
            continue;
        }
        if let Some(v) = num.or(arr_max) {
            nums.push((key, v));
        } else if let Some(v) = flt {
            floats.push((key, v));
        }
    }

    let mut meta = GgufMeta::default();
    let prefix = if arch.is_empty() {
        String::new()
    } else {
        format!("{}.", arch)
    };
    for (key, n) in nums {
        let suffix = if prefix.is_empty() {
            key.as_str()
        } else if let Some(rest) = key.strip_prefix(&prefix) {
            rest
        } else {
            continue;
        };
        match suffix {
            "block_count" => meta.block_count = n,
            "attention.head_count" => meta.head_count = n,
            "attention.head_count_kv" => meta.head_count_kv = n,
            "embedding_length" => meta.embedding_length = n,
            "feed_forward_length" => meta.feed_forward_length = n,
            "context_length" => meta.context_length = n,
            "attention.key_length" => meta.key_length = n,
            "attention.value_length" => meta.value_length = n,
            "full_attention_interval" => meta.full_attention_interval = n,
            "attention.sliding_window" => meta.sliding_window = n,
            "vocab_size" => meta.vocab_size = n,
            "expert_count" => meta.expert_count = n,
            "expert_used_count" => meta.expert_used_count = n,
            _ => {}
        }
    }
    for (key, f) in floats {
        let suffix = if prefix.is_empty() {
            key.as_str()
        } else if let Some(rest) = key.strip_prefix(&prefix) {
            rest
        } else {
            continue;
        };
        if suffix == "rope.freq_base" {
            meta.rope_freq_base = f;
        }
    }
    meta.arch = arch;
    meta.name = general_name;
    meta.size_label = size_label;
    meta.file_type = file_type;
    meta.organization = organization;
    meta.license = license;
    if meta.vocab_size == 0 {
        meta.vocab_size = tokens_vocab;
    }
    meta.tensor_count = tensor_count;
    meta.has_chat_template = has_chat_template;
    meta.chat_template = chat_template;
    if meta.arch.is_empty()
        && meta.name.is_empty()
        && meta.block_count == 0
        && meta.head_count == 0
    {
        return None;
    }
    // 老模型可能缺 head_count_kv，退化成 MHA
    if meta.head_count_kv == 0 {
        meta.head_count_kv = meta.head_count;
    }
    Some(meta)
}

/// gguf 架构 → 该用哪个引擎跑。
///
/// Strata 只认它自己实现过的模型类，支持的架构名由
/// `system::strata_supported_archs()` 在运行时探测（分架构引擎目录 + 主引擎内置），
/// 其它架构（qwen35 / qwen2 / gemma4 / hy_v3 / hunyuan-dense …）扔给 Strata 会直接报
/// 「this model type is not supported by the Strata engine」，所以这些只能走 llama.cpp。
pub fn engine_for_arch(arch: &str) -> &'static str {
    let a = arch.trim().to_ascii_lowercase();
    if a.is_empty() {
        return "llama";
    }
    let supported = crate::system::strata_supported_archs();
    if supported.iter().any(|s| s == &a) {
        "strata"
    } else {
        "llama"
    }
}

/// 判断路径是否为 Strata 专属模型格式（`.strata`）。
pub fn is_strata_file(path: &str) -> bool {
    std::path::Path::new(path.trim())
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("strata"))
        .unwrap_or(false)
}

/// 这个模型最终该用哪个引擎：用户手选优先，`.strata` 文件默认走 Strata，
/// 否则按缓存的 GGUF arch 判断（读不到就 llama.cpp，覆盖面更广、失败率更低）。
pub fn resolve_engine(m: &crate::model_store::LlamaModel) -> &'static str {
    match m.engine.trim().to_ascii_lowercase().as_str() {
        "llama" => "llama",
        "strata" => "strata",
        _ => {
            if is_strata_file(&m.path) {
                "strata"
            } else if m.arch.is_empty() {
                "llama"
            } else {
                engine_for_arch(&m.arch)
            }
        }
    }
}

/// 模型库条目没写端口时的默认值：按解析出的引擎给（llama 8092 / strata 8192）。
pub fn model_default_port(m: &crate::model_store::LlamaModel) -> &'static str {
    if resolve_engine(m) == "strata" {
        "8192"
    } else {
        "8092"
    }
}

/// 显存（MB）：返回 (已用, 总共)。
pub(super) fn vram_mb() -> Option<(u64, u64)> {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = crate::proc::hidden("nvidia-smi");
        cmd.args([
            "--query-gpu=memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ]);
        let (ok, text) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(5),
            false,
        );
        if !ok && text.is_empty() {
            return None;
        }
        let line = text.lines().next()?;
        let mut it = line.split(',');
        let used = it.next()?.trim().parse::<u64>().ok()?;
        let total = it.next()?.trim().parse::<u64>().ok()?;
        Some((used, total))
    }
    #[cfg(target_os = "macos")]
    {
        // Apple Silicon / macOS 统一内存：按物理内存的 75% 作为 Metal 推荐工作集上限估算
        let (used_mb, total_mb) = crate::system::macos_memory_mb()?;
        let gpu_budget = (total_mb * 3 / 4).max(1);
        Some((used_mb.min(gpu_budget), gpu_budget))
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        for card in 0..8 {
            let u = format!("/sys/class/drm/card{}/device/mem_info_vram_used", card);
            let t = format!("/sys/class/drm/card{}/device/mem_info_vram_total", card);
            if let (Ok(u), Ok(t)) = (std::fs::read_to_string(&u), std::fs::read_to_string(&t)) {
                if let (Ok(u), Ok(t)) = (u.trim().parse::<u64>(), t.trim().parse::<u64>()) {
                    return Some((u / 1048576, t / 1048576));
                }
            }
        }
        None
    }
}

/// CPU 物理核数（不是超线程数，llama.cpp 用物理核最快；进程内 OnceLock 缓存避免反复起 PowerShell）。
pub fn physical_cores() -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            let mut cmd = crate::proc::hidden(sys_tool("powershell"));
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-CimInstance Win32_Processor | Measure-Object -Property NumberOfCores -Sum).Sum",
            ]);
            let (_, out) = crate::system::run_cmd_timeout(
                cmd,
                std::time::Duration::from_secs(5),
                false,
            );
            if let Ok(n) = out.trim().parse::<usize>() {
                if n > 0 {
                    return n;
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            let mut cmd = crate::proc::hidden("sysctl");
            cmd.args(["-n", "hw.physicalcpu"]);
            let (_, out) = crate::system::run_cmd_timeout(
                cmd,
                std::time::Duration::from_secs(3),
                false,
            );
            if let Ok(n) = out.trim().parse::<usize>() {
                if n > 0 {
                    return n;
                }
            }
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            if let Ok(t) = std::fs::read_to_string("/proc/cpuinfo") {
                let n = t
                    .lines()
                    .filter(|l| l.starts_with("cpu cores"))
                    .filter_map(|l| l.split(':').nth(1))
                    .filter_map(|v| v.trim().parse::<usize>().ok())
                    .max()
                    .unwrap_or(0);
                if n > 0 {
                    return n;
                }
            }
        }
        std::thread::available_parallelism()
            .map(|n| (n.get() / 2).max(1))
            .unwrap_or(4)
    })
}

/// 按显存余量估一个能塞下的 ctx（取 2 的幂，且不超过模型训练长度；分片模型自动累计全部分片体积）。
pub(super) fn estimate_ctx(model_path: &str, meta: &GgufMeta) -> String {
    let kv = meta.kv_bytes_per_token();
    let file_size = crate::ui::total_model_file_size(Path::new(model_path));
    let Some((used, total)) = vram_mb() else {
        return String::new();
    };
    if kv == 0 {
        return String::new();
    }
    // 当前占用里含桌面/浏览器，按调优时的实测占用留出来
    let free = total.saturating_sub(used) * 1024 * 1024;
    // 权重按 1.1 倍（激活/量化开销）；再留 3GB 给 CUDA context / compute buffer
    // （实测 9B Q4 + 262144 ctx 会把 20GB 卡吃到 19.5GB，必须留足余量）
    let usable = free
        .saturating_sub(file_size + file_size / 10)
        .saturating_sub(3 * 1024 * 1024 * 1024);
    // 再打 85 折，避免刚好卡在边界上导致启动即 OOM
    let usable = usable * 85 / 100;
    let mut ctx = usable / kv;
    if meta.context_length > 0 {
        ctx = ctx.min(meta.context_length);
    }
    // 取不超过它的最大 2 的幂，夹在 2048..262144
    let mut pow = 2048u64;
    while pow * 2 <= ctx && pow * 2 <= 262144 {
        pow *= 2;
    }
    ctx = pow.clamp(2048, 262144);
    ctx.to_string()
}

/// 实时估算模型推理显存占用（返回 `(权重含开销字节, KV缓存字节, 合计含运行缓冲字节)`）。
///
/// - `kv_quant`: `f16` / `bf16` (1.0×), `q8_0` / `int8` / `fp8` / `k8v8` (0.5×), `k8v4` (0.375×),
///   `q5_0` / `q5_1` (0.34375×), `q4_0` / `q4_1` / `iq4_nl` (0.25×)；其余默认按 `f16` (1.0×)。
/// - `kv_unified`: 开启统一 KV 池时按 1 份计算，关闭时乘以并发槽数 `parallel`。
pub fn estimate_vram_usage(
    weight_bytes: u64,
    kv_bytes_per_token_f16: u64,
    ctx_tokens: u64,
    kv_quant: &str,
    parallel: u64,
    kv_unified: bool,
) -> (u64, u64, u64) {
    let weight_overhead = weight_bytes.saturating_add(weight_bytes / 10);
    let (num, den): (u64, u64) = match kv_quant.trim().to_ascii_lowercase().as_str() {
        "q8_0" | "int8" | "fp8" | "k8v8" => (1, 2),
        "k8v4" => (3, 8),
        "q5_0" | "q5_1" => (11, 32),
        "q4_0" | "q4_1" | "iq4_nl" => (1, 4),
        _ => (1, 1),
    };
    let slots = if kv_unified { 1 } else { parallel.max(1) };
    let kv_raw = kv_bytes_per_token_f16
        .saturating_mul(ctx_tokens)
        .saturating_mul(slots);
    let kv_bytes = kv_raw.saturating_mul(num) / den;
    let compute_buf: u64 = if weight_bytes > 0 { 1024 * 1024 * 1024 } else { 0 };
    let total = weight_overhead
        .saturating_add(kv_bytes)
        .saturating_add(compute_buf);
    (weight_overhead, kv_bytes, total)
}

/// 对任意 .gguf 模型自动调优：跑 llama-bench 测 ngl/fa 组合，返回最优参数集。
/// `llama_bin_dir` 为含 llama-bench 的目录，`model_path` 为 .gguf 路径。
/// 返回 None 表示 bench 失败（如找不到 llama-bench）。
pub fn auto_tune_model(llama_bin_dir: &str, model_path: &str) -> Option<crate::model_store::ModelParams> {
    if is_strata_file(model_path) {
        return None;
    }
    let exe = if is_windows() { "llama-bench.exe" } else { "llama-bench" };
    let bench = std::path::Path::new(llama_bin_dir).join(exe);
    if !bench.exists() {
        return None;
    }

    // 测试矩阵
    let combos: Vec<(i32, &str)> = vec![
        (99, "on"),
        (99, "off"),
        (0, "on"),
    ];

    let mut best_ngl = 99;
    let mut best_fa = "on".to_string();
    let mut best_tps = 0.0;

    for (ngl, fa) in combos {
        let mut cmd = crate::proc::hidden(&bench);
        cmd.arg("-m").arg(model_path)
            .arg("-ngl").arg(ngl.to_string())
            .arg("-fa").arg(fa)
            .arg("-n").arg("128")
            .arg("-p").arg("256")
            .arg("-r").arg("1")
            .arg("--no-warmup");
        let (_, stdout) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(90),
            false,
        );
        if !stdout.is_empty() {
            let tps = parse_bench_tg(&stdout);
            if tps > best_tps {
                best_tps = tps;
                best_ngl = ngl;
                best_fa = fa.to_string();
            }
        }
    }

    if best_tps <= 0.0 {
        return None;
    }

    // ctx 按 gguf 头 + 当前显存余量估；读不出头就留空（= 用 llama.cpp 默认）
    // 若内置 chat_template 或为 Qwen4 / Qwen3.5 架构，自动开启 --jinja
    let meta = read_gguf_meta(model_path);
    let ctx = match meta.as_ref() {
        Some(m) => estimate_ctx(model_path, m),
        None => String::new(),
    };
    let jinja = meta.as_ref().is_some_and(|m| {
        let arch = m.arch.to_ascii_lowercase();
        m.has_chat_template || arch.contains("qwen4") || arch.contains("qwen35")
    });
    Some(crate::model_store::ModelParams {
        ctx,
        ngl: best_ngl.to_string(),
        fa: best_fa,
        // 物理核数：超线程对 llama.cpp 反而慢
        threads: physical_cores().to_string(),
        // 显存宽松给 2048，紧就退到 512
        batch: "2048".to_string(),
        parallel: "1".to_string(),
        jinja,
        extra: String::new(),
        // llama.cpp 的自动调优不碰 Strata 专用项，留空即用默认
        ..Default::default()
    })
}

/// 从 llama-bench 的 md 输出解析生成速度（tg 行的 t/s）。
pub(super) fn parse_bench_tg(md: &str) -> f64 {
    for line in md.lines() {
        let cells: Vec<&str> = line
            .split('|')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .collect();
        let has_tg_cell = cells.iter().any(|c| {
            c.strip_prefix("tg")
                .is_some_and(|r| !r.is_empty() && r.chars().all(|ch| ch.is_ascii_digit()))
        });
        if !has_tg_cell {
            continue;
        }
        // 取最后一个非空单元格的数值（排除带 ± 的误差部分）
        if let Some(last) = cells.last() {
            let num: String = last
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if let Ok(v) = num.parse::<f64>() {
                return v;
            }
        }
    }
    0.0
}

// ============ 场景预设与脚本/模型库参数互转（从 UI 层下沉） ============

/// Strata 常用场景一键预设（模型库调参页与脚本调参页共享同一份定义）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrataScenePreset {
    /// 256k 上下文 + q4_0 KV + KV 自动卸载 + 单并发
    LongCtx,
    /// 128k 上下文 + int8 KV + 自动预测草稿 + --turbo + 单并发
    CodeSpeed,
    /// 64k 上下文 + int8 KV + 阿里官方新版 MTP 草稿 + 单并发
    Qwen4Mtp,
    /// Strata 0.2.29+ DFlash2 投机采样器：64k + int8 KV + dflash2 + 单并发
    Qwen4DFlash2,
    /// 64k 上下文 + int8 KV + 4 并行槽 + KV 自动卸载
    MultiSlot,
}

impl StrataScenePreset {
    pub fn apply_to_model_params(self, p: &mut crate::model_store::ModelParams) {
        match self {
            Self::LongCtx => {
                p.ctx = "256k".to_string();
                p.kv = "q4_0".to_string();
                p.kv_offload = "auto".to_string();
                p.parallel = "1".to_string();
            }
            Self::CodeSpeed => {
                p.ctx = "128k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "auto".to_string();
                p.turbo = "turbo".to_string();
                p.parallel = "1".to_string();
            }
            Self::Qwen4Mtp => {
                p.ctx = "64k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "mtp".to_string();
                p.parallel = "1".to_string();
            }
            Self::Qwen4DFlash2 => {
                p.ctx = "64k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "dflash2".to_string();
                p.parallel = "1".to_string();
            }
            Self::MultiSlot => {
                p.ctx = "64k".to_string();
                p.kv = "int8".to_string();
                p.parallel = "4".to_string();
                p.kv_offload = "auto".to_string();
            }
        }
    }

    pub fn apply_to_strata_params(self, p: &mut StrataTuneParams) {
        match self {
            Self::LongCtx => {
                p.context = "256k".to_string();
                p.kv = "q4_0".to_string();
                p.kv_offload = "auto".to_string();
                p.parallel = "1".to_string();
            }
            Self::CodeSpeed => {
                p.context = "128k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "auto".to_string();
                p.turbo = "turbo".to_string();
                p.parallel = "1".to_string();
            }
            Self::Qwen4Mtp => {
                p.context = "64k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "mtp".to_string();
                p.parallel = "1".to_string();
            }
            Self::Qwen4DFlash2 => {
                p.context = "64k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "dflash2".to_string();
                p.parallel = "1".to_string();
            }
            Self::MultiSlot => {
                p.context = "64k".to_string();
                p.kv = "int8".to_string();
                p.parallel = "4".to_string();
                p.kv_offload = "auto".to_string();
            }
        }
    }
}

/// llama.cpp 常用场景一键预设（模型库调参页与脚本调参页共享同一份定义）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LlamaScenePreset {
    /// q4_0 KV + FlashAttn + 显存自适应 + 上下文滚动 + 单并发
    LongCtx,
    /// q8_0 KV + FlashAttn + 开启思考(deepseek) + Jinja + 缓存复用 256 + 单并发
    CodeThink,
    /// 64k 上下文（若未填）+ q8_0 KV + FlashAttn + Jinja + deepseek 思考格式 + 缓存复用 256 + 单并发
    Qwen4Rec,
    /// q8_0 KV + FlashAttn + 统一共享 KV + 4 并发 + 8G Prompt 缓存
    MultiSlot,
}

impl LlamaScenePreset {
    pub fn apply_to_model_params(self, p: &mut crate::model_store::ModelParams) {
        match self {
            Self::LongCtx => {
                p.kv = "q4_0".to_string();
                p.fa = "on".to_string();
                p.fit = "on".to_string();
                p.context_shift = "on".to_string();
                p.parallel = "1".to_string();
            }
            Self::CodeThink => {
                p.kv = "q8_0".to_string();
                p.fa = "on".to_string();
                p.reasoning = "on".to_string();
                p.reasoning_format = "deepseek".to_string();
                p.jinja = true;
                p.cache_reuse = "256".to_string();
                p.parallel = "1".to_string();
            }
            Self::Qwen4Rec => {
                if p.ctx.trim().is_empty() {
                    p.ctx = "65536".to_string();
                }
                p.kv = "q8_0".to_string();
                p.fa = "on".to_string();
                p.reasoning = "on".to_string();
                p.reasoning_format = "deepseek".to_string();
                p.jinja = true;
                p.cache_reuse = "256".to_string();
                p.parallel = "1".to_string();
            }
            Self::MultiSlot => {
                p.kv = "q8_0".to_string();
                p.fa = "on".to_string();
                p.kv_unified = "on".to_string();
                p.parallel = "4".to_string();
                p.cache_ram = "8192".to_string();
            }
        }
    }

    pub fn apply_to_tune_params(self, p: &mut TuneParams) {
        match self {
            Self::LongCtx => {
                p.kv = "q4_0".to_string();
                p.fa = "on".to_string();
                p.fit = "on".to_string();
                p.context_shift = "on".to_string();
                p.parallel = "1".to_string();
            }
            Self::CodeThink => {
                p.kv = "q8_0".to_string();
                p.fa = "on".to_string();
                p.think = "on".to_string();
                p.reasoning_format = "deepseek".to_string();
                p.jinja = true;
                p.cache_reuse = "256".to_string();
                p.parallel = "1".to_string();
            }
            Self::Qwen4Rec => {
                if p.ctx.trim().is_empty() {
                    p.ctx = "65536".to_string();
                }
                p.kv = "q8_0".to_string();
                p.fa = "on".to_string();
                p.think = "on".to_string();
                p.reasoning_format = "deepseek".to_string();
                p.jinja = true;
                p.cache_reuse = "256".to_string();
                p.parallel = "1".to_string();
            }
            Self::MultiSlot => {
                p.kv = "q8_0".to_string();
                p.fa = "on".to_string();
                p.kv_unified = "on".to_string();
                p.parallel = "4".to_string();
                p.cache_ram = "8192".to_string();
            }
        }
    }
}

/// 将模型库自定义 llama 预设套用到脚本调参表单（仅覆盖非空文本项与布尔开关，保留脚本原有视觉/分片路径）。
pub fn apply_model_preset_to_tune(params: &mut TuneParams, p: &crate::model_store::ModelParams) {
    if !p.ctx.trim().is_empty() {
        params.ctx = ctx_label_tokens(&p.ctx).unwrap_or_else(|| p.ctx.trim().to_string());
    }
    for (dst, src) in [
        (&mut params.kv, &p.kv),
        (&mut params.fa, &p.fa),
        (&mut params.ngl, &p.ngl),
        (&mut params.threads, &p.threads),
        (&mut params.batch, &p.batch),
        (&mut params.ubatch, &p.ubatch),
        (&mut params.parallel, &p.parallel),
        (&mut params.n_cpu_moe, &p.n_cpu_moe),
        (&mut params.fit, &p.fit),
        (&mut params.fit_target, &p.fit_target),
        (&mut params.fit_ctx, &p.fit_ctx),
        (&mut params.cache_ram, &p.cache_ram),
        (&mut params.cache_reuse, &p.cache_reuse),
        (&mut params.kv_unified, &p.kv_unified),
        (&mut params.context_shift, &p.context_shift),
        (&mut params.split_mode, &p.split_mode),
        (&mut params.main_gpu, &p.main_gpu),
        (&mut params.api_key, &p.api_key),
        (&mut params.think, &p.reasoning),
        (&mut params.reasoning_format, &p.reasoning_format),
        (&mut params.reasoning_budget, &p.reasoning_budget),
        (&mut params.reasoning_effort, &p.reasoning_effort),
        (&mut params.spec_type, &p.spec_type),
        (&mut params.spec_draft_n_max, &p.spec_draft_n_max),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    params.jinja = p.jinja;
    params.no_mmap = p.no_mmap;
    params.mlock = p.mlock;
    params.no_warmup = p.no_warmup;
}

/// 将模型库自定义 Strata 预设套用到脚本启动参数表单（仅覆盖非空文本项与布尔开关）。
pub fn apply_model_preset_to_strata(
    params: &mut StrataTuneParams,
    p: &crate::model_store::ModelParams,
) {
    for (dst, src) in [
        (&mut params.context, &p.ctx),
        (&mut params.parallel, &p.parallel),
        (&mut params.kv, &p.kv),
        (&mut params.drafting, &p.drafting),
        (&mut params.draft, &p.draft),
        (&mut params.draft_vocab, &p.draft_vocab),
        (&mut params.mtp, &p.mtp),
        (&mut params.split_engine, &p.split_engine),
        (&mut params.gpu, &p.gpu),
        (&mut params.idle_unload, &p.idle_unload),
        (&mut params.kv_resident, &p.kv_resident),
        (&mut params.turbo, &p.turbo),
        (&mut params.kv_offload, &p.kv_offload),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    params.no_api_key = p.no_api_key;
    params.lazy_load = p.lazy_load;
    params.fast_kernels = p.fast_kernels;
    params.deterministic = p.deterministic;
    params.kv_prealloc = p.kv_prealloc;
    params.tune_allow_small = p.tune_allow_small;
}

/// 将 llama.cpp 脚本调参表单转为可跨模型复用的自定义预设（剥离视觉与伴随分片路径）。
pub fn tune_params_to_model_params(p: &TuneParams) -> crate::model_store::ModelParams {
    crate::model_store::ModelParams {
        ctx: p.ctx.trim().to_string(),
        kv: p.kv.trim().to_string(),
        fa: p.fa.trim().to_string(),
        ngl: p.ngl.trim().to_string(),
        threads: p.threads.trim().to_string(),
        batch: p.batch.trim().to_string(),
        ubatch: p.ubatch.trim().to_string(),
        parallel: p.parallel.trim().to_string(),
        n_cpu_moe: p.n_cpu_moe.trim().to_string(),
        fit: p.fit.trim().to_string(),
        fit_target: p.fit_target.trim().to_string(),
        fit_ctx: p.fit_ctx.trim().to_string(),
        cache_ram: p.cache_ram.trim().to_string(),
        cache_reuse: p.cache_reuse.trim().to_string(),
        kv_unified: p.kv_unified.trim().to_string(),
        context_shift: p.context_shift.trim().to_string(),
        split_mode: p.split_mode.trim().to_string(),
        main_gpu: p.main_gpu.trim().to_string(),
        api_key: p.api_key.trim().to_string(),
        reasoning: p.think.trim().to_string(),
        reasoning_format: p.reasoning_format.trim().to_string(),
        reasoning_budget: p.reasoning_budget.trim().to_string(),
        reasoning_effort: p.reasoning_effort.trim().to_string(),
        spec_type: p.spec_type.trim().to_string(),
        spec_draft_n_max: p.spec_draft_n_max.trim().to_string(),
        jinja: p.jinja,
        no_mmap: p.no_mmap,
        mlock: p.mlock,
        no_warmup: p.no_warmup,
        ..Default::default()
    }
}

/// 将 Strata 脚本启动参数表单转为可跨模型复用的自定义预设。
pub fn strata_params_to_model_params(p: &StrataTuneParams) -> crate::model_store::ModelParams {
    crate::model_store::ModelParams {
        ctx: p.context.trim().to_string(),
        parallel: p.parallel.trim().to_string(),
        kv: p.kv.trim().to_string(),
        drafting: p.drafting.trim().to_string(),
        draft: p.draft.trim().to_string(),
        draft_vocab: p.draft_vocab.trim().to_string(),
        mtp: p.mtp.trim().to_string(),
        split_engine: p.split_engine.trim().to_string(),
        gpu: p.gpu.trim().to_string(),
        idle_unload: p.idle_unload.trim().to_string(),
        kv_resident: p.kv_resident.trim().to_string(),
        no_api_key: p.no_api_key,
        lazy_load: p.lazy_load,
        turbo: p.turbo.trim().to_string(),
        fast_kernels: p.fast_kernels,
        deterministic: p.deterministic,
        kv_prealloc: p.kv_prealloc,
        kv_offload: p.kv_offload.trim().to_string(),
        tune_allow_small: p.tune_allow_small,
        ..Default::default()
    }
}

/// 将 llama.cpp 脚本调参表单回写到模型库中的同名/同路径模型条目。
pub fn sync_tune_params_to_model(entry: &mut crate::model_store::LlamaModel, tp: &TuneParams) {
    for (dst, src) in [
        (&mut entry.params.ctx, &tp.ctx),
        (&mut entry.params.kv, &tp.kv),
        (&mut entry.params.fa, &tp.fa),
        (&mut entry.params.ngl, &tp.ngl),
        (&mut entry.params.threads, &tp.threads),
        (&mut entry.params.batch, &tp.batch),
        (&mut entry.params.ubatch, &tp.ubatch),
        (&mut entry.params.parallel, &tp.parallel),
        (&mut entry.params.n_cpu_moe, &tp.n_cpu_moe),
        (&mut entry.params.fit, &tp.fit),
        (&mut entry.params.fit_target, &tp.fit_target),
        (&mut entry.params.fit_ctx, &tp.fit_ctx),
        (&mut entry.params.cache_ram, &tp.cache_ram),
        (&mut entry.params.cache_reuse, &tp.cache_reuse),
        (&mut entry.params.kv_unified, &tp.kv_unified),
        (&mut entry.params.context_shift, &tp.context_shift),
        (&mut entry.params.split_mode, &tp.split_mode),
        (&mut entry.params.main_gpu, &tp.main_gpu),
        (&mut entry.params.api_key, &tp.api_key),
        (&mut entry.params.reasoning, &tp.think),
        (&mut entry.params.reasoning_format, &tp.reasoning_format),
        (&mut entry.params.reasoning_budget, &tp.reasoning_budget),
        (&mut entry.params.reasoning_effort, &tp.reasoning_effort),
        (&mut entry.params.spec_type, &tp.spec_type),
        (&mut entry.params.spec_draft_n_max, &tp.spec_draft_n_max),
        (&mut entry.params.shard, &tp.shard),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    entry.params.jinja = tp.jinja;
    entry.params.no_mmap = tp.no_mmap;
    entry.params.mlock = tp.mlock;
    entry.params.no_warmup = tp.no_warmup;
    if tp.vision != "off" && !tp.mmproj.trim().is_empty() {
        entry.mmproj = tp.mmproj.trim().to_string();
    }
}

/// 将 Strata 脚本启动参数表单回写到模型库中的匹配模型条目。
pub fn sync_strata_params_to_model(
    entry: &mut crate::model_store::LlamaModel,
    sp: &StrataTuneParams,
) {
    for (dst, src) in [
        (&mut entry.params.ctx, &sp.context),
        (&mut entry.params.parallel, &sp.parallel),
        (&mut entry.params.kv, &sp.kv),
        (&mut entry.params.drafting, &sp.drafting),
        (&mut entry.params.draft, &sp.draft),
        (&mut entry.params.draft_vocab, &sp.draft_vocab),
        (&mut entry.params.mtp, &sp.mtp),
        (&mut entry.params.split_engine, &sp.split_engine),
        (&mut entry.params.gpu, &sp.gpu),
        (&mut entry.params.idle_unload, &sp.idle_unload),
        (&mut entry.params.kv_resident, &sp.kv_resident),
        (&mut entry.params.turbo, &sp.turbo),
        (&mut entry.params.kv_offload, &sp.kv_offload),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    entry.params.no_api_key = sp.no_api_key;
    entry.params.lazy_load = sp.lazy_load;
    entry.params.fast_kernels = sp.fast_kernels;
    entry.params.deterministic = sp.deterministic;
    entry.params.kv_prealloc = sp.kv_prealloc;
    entry.params.tune_allow_small = sp.tune_allow_small;
}

