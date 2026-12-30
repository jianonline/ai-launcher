//! llama.cpp / Strata 调参、基准测试、配置读写与 GGUF 解析。

use super::*;
use std::path::Path;

mod gguf;
mod strata_cfg;
mod strata_series;

pub use gguf::*;
pub use strata_cfg::*;
pub use strata_series::*;

#[cfg(test)]
pub(super) use gguf::{estimate_ctx, parse_bench_tg};
pub(super) use strata_cfg::{
    canonical_q4_lite_model_name_for_custom_cfg, repair_incompatible_strata_config_args,
    repair_missing_strata_config_tokenizer, repair_stale_strata_config_cwd,
    resolve_strata_server_entry, rewrite_strata_config_model_name,
    strata_config_args_are_compatible, strata_config_tokenizer_is_valid,
};

/// 调参参数（对齐最新 llama-server 常用参数与加速开关）。只针对 llama.cpp 组。
#[derive(Clone, Default, PartialEq)]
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
    pub no_mmap: bool,            // --load-mode none / mlock（旧版 --no-mmap）
    pub mlock: bool,              // --load-mode mlock / mmap+mlock（旧版 --mlock）
    pub no_warmup: bool,          // --no-warmup
    pub moe_cache_fit: bool,      // --moe-cache-fit (b13559+)
    pub cache_disk: String,       // -cdisk / --cache-disk (b13559+)
    pub cache_disk_max_size: String,   // --cache-disk-max-size (b13559+)
    pub cache_disk_min_tokens: String, // --cache-disk-min-tokens (b13559+)
    pub kv_unified_preempt: String,    // "" | "on" | "off" (b13559+)
    pub cache_idle_slots: String,      // "" | "on" | "off" (b13559+)
    pub no_chat_input_special: bool,   // --no-chat-input-special (b13559+)
    pub no_kv_offload: bool,           // -nkvo / --no-kv-offload
    pub direct_io: bool,               // --direct-io
}

impl TuneParams {
    /// 从脚本内容解析当前参数值（跳过注释行，同时兼容单行命令与多行续行脚本，并展开 %VAR% / $VAR 变量）。
    pub fn from_content(content: &str) -> Self {
        Self::from_content_in(content, None)
    }

    /// 从脚本内容解析当前参数值（带脚本所在目录，用于展开 `%~dp0` 等相对变量）。
    pub fn from_content_in(content: &str, script_dir: Option<&Path>) -> Self {
        // 先合并行尾续行符（cmd `^` / bash `\`），避免 flag 在行尾而值在下一行被误读为 "on"
        let mut non_comment_lines: Vec<Vec<String>> = Vec::new();
        let mut cur_toks: Vec<String> = Vec::new();
        for raw_line in content.lines() {
            if is_script_comment(raw_line) {
                if !cur_toks.is_empty() {
                    non_comment_lines.push(std::mem::take(&mut cur_toks));
                }
                continue;
            }
            let mut toks = split_cmd_tokens(raw_line);
            let continues = toks
                .last()
                .is_some_and(|t| t == "^" || t == "\\");
            if continues {
                toks.pop();
            }
            cur_toks.extend(toks);
            if !continues && !cur_toks.is_empty() {
                non_comment_lines.push(std::mem::take(&mut cur_toks));
            }
        }
        if !cur_toks.is_empty() {
            non_comment_lines.push(cur_toks);
        }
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
            let raw = get_flag(flags);
            let s = raw.trim().trim_matches('"').trim_matches('\'');
            // 仅接受纯整数（含可选负号）；带非数字尾缀（如 "64k"）判无效返回空，绝不截尾成 "64"
            let digits = s.strip_prefix('-').unwrap_or(s);
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                s.to_string()
            } else {
                String::new()
            }
        };
        let has_bool = |flags: &[&str]| -> bool {
            non_comment_lines
                .iter()
                .any(|toks| toks.iter().any(|t| flags.iter().any(|f| t == f)))
        };

        let ctx = get_num(&["--ctx-size", "-c"]);
        let kv = get_flag(&["-ctk", "-ctv", "--cache-type-k", "--cache-type-v"]);
        let mut fa = get_flag(&["-fa", "--flash-attn"]);
        if fa.is_empty() {
            if has_bool(&["--no-flash-attn"]) {
                fa = "off".to_string();
            } else if has_bool(&["-fa", "--flash-attn"]) {
                fa = "on".to_string();
            }
        }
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
        let raw_cache_disk = get_flag(&["--cache-disk", "-cdisk"]);
        let cache_disk = if raw_cache_disk.is_empty() {
            String::new()
        } else {
            expand_script_vars(&raw_cache_disk, content, script_dir)
        };
        let cache_disk_max_size = get_num(&["--cache-disk-max-size"]);
        let cache_disk_min_tokens = get_num(&["--cache-disk-min-tokens"]);
        let kv_unified_preempt = if has_bool(&["--no-kv-unified-preempt"]) {
            "off".to_string()
        } else if has_bool(&["--kv-unified-preempt"]) {
            "on".to_string()
        } else {
            String::new()
        };
        let cache_idle_slots = if has_bool(&["--no-cache-idle-slots"]) {
            "off".to_string()
        } else if has_bool(&["--cache-idle-slots"]) {
            "on".to_string()
        } else {
            String::new()
        };
        let moe_cache_fit = has_bool(&["--moe-cache-fit"]);
        let no_chat_input_special = has_bool(&["--no-chat-input-special"]);
        let no_kv_offload = has_bool(&["--no-kv-offload", "-nkvo"]);
        let direct_io = has_bool(&["--direct-io"]) && !has_bool(&["--no-direct-io"]);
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
        let raw_api_key = get_flag(&["--api-key"]);
        let api_key = if raw_api_key.is_empty() {
            String::new()
        } else {
            expand_script_vars(&raw_api_key, content, script_dir)
        };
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
        let spec_draft_n_max = {
            let canonical = get_num(&["--spec-draft-n-max"]);
            if !canonical.is_empty() {
                canonical
            } else {
                get_num(&["--draft-max", "--draft-n", "--draft"])
            }
        };
        let no_mmproj_offload = has_bool(&["--no-mmproj-offload"]);
        let vision = if has_mmproj {
            if no_mmproj_offload {
                "cpu".to_string()
            } else {
                "on".to_string()
            }
        } else {
            "off".to_string()
        };
        let jinja = has_bool(&["--jinja"]);
        let load_mode = get_flag(&["--load-mode", "-lm"]).to_ascii_lowercase();
        let (no_mmap, mlock) = match load_mode.as_str() {
            "none" => (true, false),
            "mlock" => (true, true),
            "mmap+mlock" => (false, true),
            _ => (has_bool(&["--no-mmap"]), has_bool(&["--mlock"])),
        };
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
            moe_cache_fit,
            cache_disk,
            cache_disk_max_size,
            cache_disk_min_tokens,
            kv_unified_preempt,
            cache_idle_slots,
            no_chat_input_special,
            no_kv_offload,
            direct_io,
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

/// 判断未加引号的 flag 取值末尾是否紧贴续行符（`^` 或非 Windows 路径的 `\`）。
fn trailing_continuation_char(val: &str) -> Option<char> {
    let is_quoted = (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
        || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2);
    if is_quoted || val.len() < 2 {
        return None;
    }
    if val.ends_with('^') {
        return Some('^');
    }
    if let Some(stem) = val.strip_suffix('\\') {
        let is_win_root = stem.len() == 2
            && stem.as_bytes()[0].is_ascii_alphabetic()
            && stem.as_bytes()[1] == b':';
        if !is_win_root && !stem.contains('\\') {
            return Some('\\');
        }
    }
    None
}

/// 未知 Strata shape 时保留各家族合法 `effort` 档位并集（off/none/low/medium/high/xhigh/max）。
pub(crate) fn normalize_strata_effort_union(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" => "off",
        "none" => "none",
        "minimal" | "low" => "low",
        "medium" => "medium",
        "high" => "high",
        "xhigh" => "xhigh",
        "max" => "max",
        _ => "",
    }
    .to_string()
}

fn parse_strata_cmd_lines(content: &str) -> Vec<Vec<String>> {
    let mut non_comment_lines: Vec<Vec<String>> = Vec::new();
    let mut cur_toks: Vec<String> = Vec::new();
    for raw_line in content.lines() {
        if is_script_comment(raw_line) {
            if !cur_toks.is_empty() {
                non_comment_lines.push(std::mem::take(&mut cur_toks));
            }
            continue;
        }
        let mut toks = split_cmd_tokens(raw_line);
        let continues = toks.last().is_some_and(|t| t == "^" || t == "\\");
        if continues {
            toks.pop();
        }
        cur_toks.extend(toks);
        if !continues && !cur_toks.is_empty() {
            non_comment_lines.push(std::mem::take(&mut cur_toks));
        }
    }
    if !cur_toks.is_empty() {
        non_comment_lines.push(cur_toks);
    }
    non_comment_lines
}

fn extract_strata_script_shape_from_lines(lines: &[Vec<String>], content: &str) -> String {
    let get_val = |flag: &str| -> Option<String> {
        let eq_prefix = format!("{}=", flag);
        for toks in lines {
            for (i, tok) in toks.iter().enumerate() {
                let cand = if let Some(v) = tok.strip_prefix(&eq_prefix) {
                    v.trim_matches('"').trim_matches('\'')
                } else if tok == flag {
                    toks.get(i + 1).map(|s| s.as_str()).unwrap_or("")
                } else {
                    continue;
                };
                if !cand.is_empty()
                    && !cand.starts_with('%')
                    && !cand.starts_with('^')
                    && !cand.starts_with('-')
                {
                    return Some(cand.to_string());
                }
            }
        }
        None
    };
    let model_path = get_val("--model").or_else(|| get_val("--native"));
    let family = get_val("--family").unwrap_or_default();
    if let Some(mp) = model_path {
        if let Some(si) = identify_strata_series_from_fields(&family, "", "", &mp) {
            if !si.shape.is_empty() {
                return si.shape;
            }
        }
        if !family.is_empty() {
            if let Some(si) = identify_strata_series_from_fields(&family, "", "", "") {
                return si.shape;
            }
        }
        return String::new();
    }
    let fallback_name = content
        .lines()
        .filter(|l| !is_script_comment(l))
        .collect::<Vec<_>>()
        .join(" ");
    identify_strata_series_from_fields(&family, "", &fallback_name, "")
        .map(|si| si.shape)
        .unwrap_or_default()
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
            // 同时兼容未加引号（--config old.json）、整段引号（"--config=old.json"）、逐参数引号（"--config" "old.json"）与行尾裸开关
            let pat = format!(
                r#"(^|[\s(])(?:"({})(\s*=\s*)([^"]*)"|(["']?{}["']?)(?:(\s+|=)("[^"]*"|'[^']*'|\S+)?|$))"#,
                regex::escape(flag),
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
        if replaced || is_non_exec_launch_line(line) {
            out_lines.push(line.to_string());
            continue;
        }
        let mut cur = line.to_string();
        for re in &compiled {
            if let Some(m) = re.captures(&cur) {
                if let Some(full) = m.get(0) {
                    let lead = m.get(1).map(|x| x.as_str()).unwrap_or("");
                    if let Some(qflag) = m.get(2) {
                        // 整段引号写法："--config=old.json" -> --config <val>（保持引号平衡）
                        let rep = format!("{}{} {}", lead, qflag.as_str(), v);
                        cur.replace_range(full.start()..full.end(), &rep);
                        replaced = true;
                        break;
                    } else if let Some(flag_m) = m.get(5) {
                        let matched_flag = flag_m.as_str();
                        let sep = m.get(6).map(|x| x.as_str()).unwrap_or("");
                        let next_val = m.get(7).map(|x| x.as_str()).unwrap_or("");
                        let next_unquoted = next_val.trim_matches(|c| c == '"' || c == '\'');
                        let is_next_flag = !sep.contains('=')
                            && next_unquoted.starts_with('-')
                            && !next_unquoted
                                .strip_prefix('-')
                                .and_then(|r| r.chars().next())
                                .is_some_and(|c| c.is_ascii_digit());
                        let is_cont = !sep.contains('=') && (next_val == "^" || next_val == "\\");
                        let at_eol = cur[full.end()..].trim().is_empty();
                        let has_attached_cont = !is_next_flag
                            && !is_cont
                            && at_eol
                            && trailing_continuation_char(next_val).is_some();
                        let end = if sep.is_empty() || is_next_flag || is_cont {
                            flag_m.end()
                        } else if has_attached_cont {
                            full.end() - 1
                        } else {
                            full.end()
                        };
                        let rep = format!("{}{} {}", lead, matched_flag, v);
                        cur.replace_range(full.start()..end, &rep);
                        replaced = true;
                        break;
                    }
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

/// 校验 API Key 是否安全（仅允许可见 ASCII，禁止空格、控制字符、引号与 shell/cmd 元字符，防止破坏脚本命令行）。
pub fn valid_api_key(s: &str) -> bool {
    s.bytes().all(|b| {
        (0x21..=0x7e).contains(&b)
            && !matches!(
                b,
                b'"' | b'\'' | b'&' | b'|' | b';' | b'<' | b'>' | b'^' | b'$' | b'`' | b'%' | b'!'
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

/// 把参数片段追加到命令行末尾（引号感知地保留行尾续行符 `^` / `\`、后台符 `&` 与输出重定向）。
fn append_snippet_to_cmd_line(line: &str, snippet: &str, is_bat: bool) -> String {
    let trimmed = line.trim_end();
    let (body, suffix) = super::comfy::split_cmd_trailing_suffix(trimmed, is_bat);
    if suffix.is_empty() {
        format!("{} {}", body.trim_end(), snippet)
    } else {
        format!("{} {} {}", body.trim_end(), snippet, suffix)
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
            !is_non_exec_launch_line(line) && line.to_ascii_lowercase().contains("llama-server")
        })
        .or_else(|| {
            raw_lines.iter().position(|line| {
                if is_non_exec_launch_line(line) {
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
        let is_bat = super::comfy::looks_like_bat_script(content);
        lines[idx] = append_snippet_to_cmd_line(&lines[idx], snippet, is_bat);
    }
    let mut out = lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    out
}

/// 格式化写入脚本命令行的路径参数：去除非根目录尾部斜杠，含空格时安全加双引号，
/// 避免 Windows `CommandLineToArgvW` 将 `"D:\AI Cache\"` 的尾斜杠解析为转义引号。
fn quote_script_path(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        return t.to_string();
    }
    let is_win_root = t.len() == 3
        && t.as_bytes()[0].is_ascii_alphabetic()
        && t.as_bytes()[1] == b':'
        && matches!(t.as_bytes()[2], b'\\' | b'/');
    let clean = if is_win_root || t == "/" {
        t
    } else {
        t.trim_end_matches(['\\', '/'])
    };
    if clean.contains(char::is_whitespace) {
        format!("\"{}\"", clean)
    } else {
        clean.to_string()
    }
}

/// 把调参结果写回脚本（只改 llama.cpp 组，跳过注释行、支持短/长别名，脚本里不存在的参数自动追加到 llama-server 行）。
/// 返回新的脚本内容。
pub fn apply_tune(content: &str, p: &TuneParams) -> String {
    let mut out = content.to_string();
    // 清理 llama.cpp 旧版独立 --no-flash-attn，统一交由 -fa on|off|auto 表达
    out = remove_bool_flag_non_comment(&out, "--no-flash-attn");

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
        (&["--cache-disk-max-size"], &p.cache_disk_max_size, true),
        (&["--cache-disk-min-tokens"], &p.cache_disk_min_tokens, true),
        (&["--split-mode", "-sm"], &p.split_mode, false),
        (&["--main-gpu", "-mg"], &p.main_gpu, false),
        (&["--api-key"], &p.api_key, true),
        (&["--reasoning", "-rea"], &p.think, true),
        (&["--reasoning-format"], &p.reasoning_format, true),
        (&["--reasoning-budget"], &p.reasoning_budget, false),
        (&["--reasoning-effort"], &p.reasoning_effort, true),
        (&["--spec-type"], &p.spec_type, true),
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
        let eff_v = if aliases[0] == "--api-key"
            && v.bytes().any(|b| {
                matches!(
                    b,
                    b'(' | b')' | b'=' | b',' | b'#' | b'*' | b'?' | b'\\' | b'[' | b']' | b'~' | b'{' | b'}'
                )
            })
        {
            format!("\"{}\"", v)
        } else {
            v.to_string()
        };
        let (next, hit) = replace_flag_non_comment(&out, aliases, &eff_v);
        if hit {
            out = next;
        } else {
            out = insert_llama_flag(&out, &format!("{} {}", aliases[0], eff_v));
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
        (
            &["--kv-unified-preempt"][..],
            &["--no-kv-unified-preempt"][..],
            p.kv_unified_preempt.trim(),
        ),
        (
            &["--cache-idle-slots"][..],
            &["--no-cache-idle-slots"][..],
            p.cache_idle_slots.trim(),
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

    // 磁盘 Prompt 缓存目录（含空格时自动加双引号，避免 llama-server 将路径拆断报 not a directory）
    let cd_trimmed = p.cache_disk.trim();
    if cd_trimmed.is_empty() {
        out = remove_kv_flag_non_comment(&out, "--cache-disk");
        out = remove_kv_flag_non_comment(&out, "-cdisk");
    } else {
        let cd_formatted = quote_script_path(cd_trimmed);
        let (next, hit) = replace_flag_non_comment(&out, &["--cache-disk", "-cdisk"], &cd_formatted);
        if hit {
            out = next;
        } else {
            out = insert_llama_flag(&out, &format!("--cache-disk {}", cd_formatted));
        }
    }

    // 投机步数：llama.cpp b13559+ 已彻底移除 --draft / --draft-n / --draft-max，统一迁移为 --spec-draft-n-max；留空时一并清理旧参数
    let spec_n_max = p.spec_draft_n_max.trim();
    if spec_n_max.is_empty() {
        for old_flag in ["--spec-draft-n-max", "--draft-max", "--draft-n", "--draft"] {
            out = remove_kv_flag_non_comment(&out, old_flag);
        }
    } else {
        for old_flag in ["--draft-max", "--draft-n", "--draft"] {
            out = remove_kv_flag_non_comment(&out, old_flag);
        }
        let (next, hit) = replace_flag_non_comment(&out, &["--spec-draft-n-max"], spec_n_max);
        if hit {
            out = next;
        } else {
            out = insert_llama_flag(&out, &format!("--spec-draft-n-max {}", spec_n_max));
        }
    }

    // 独立布尔开关：先清旧再按需追加，避免重复堆积
    for (flag, enabled) in [
        ("--jinja", p.jinja),
        ("--no-warmup", p.no_warmup),
        ("--moe-cache-fit", p.moe_cache_fit),
        ("--no-chat-input-special", p.no_chat_input_special),
        ("--no-kv-offload", p.no_kv_offload),
        ("--direct-io", p.direct_io),
    ] {
        if flag == "--no-kv-offload" {
            out = remove_bool_flag_non_comment(&out, "-nkvo");
        } else if flag == "--direct-io" && enabled {
            out = remove_bool_flag_non_comment(&out, "--no-direct-io");
        }
        out = remove_bool_flag_non_comment(&out, flag);
        if enabled {
            out = insert_llama_flag(&out, flag);
        }
    }

    // 模型加载模式：llama.cpp b13559+ 移除独立 --no-mmap / --mlock，统一写入 --load-mode
    let stripped_no_mmap = remove_bool_flag_non_comment(&out, "--no-mmap");
    let stripped_mlock = remove_bool_flag_non_comment(&stripped_no_mmap, "--mlock");
    let had_legacy_mmap = stripped_mlock != out;
    out = stripped_mlock;
    let want_load_mode = match (p.no_mmap, p.mlock) {
        (true, true) => Some("mlock"),
        (true, false) => Some("none"),
        (false, true) => Some("mmap+mlock"),
        (false, false) => None,
    };
    if let Some(mode) = want_load_mode {
        let mut lm_out = remove_kv_flag_non_comment(&out, "-lm");
        let (next, hit) = replace_flag_non_comment(&lm_out, &["--load-mode"], mode);
        if hit {
            lm_out = next;
        } else {
            lm_out = insert_llama_flag(&lm_out, &format!("--load-mode {}", mode));
        }
        out = lm_out;
    } else if had_legacy_mmap {
        out = remove_kv_flag_non_comment(&out, "--load-mode");
        out = remove_kv_flag_non_comment(&out, "-lm");
    } else {
        // 保留用户显式写入的 --load-mode dio/mmap/auto，仅当其为 none/mlock/mmap+mlock 且用户已取消勾选时移除
        let cur_lm = TuneParams::from_content(&out);
        if cur_lm.no_mmap || cur_lm.mlock {
            out = remove_kv_flag_non_comment(&out, "--load-mode");
            out = remove_kv_flag_non_comment(&out, "-lm");
        }
    }

    // vision 开关与自定义 --mmproj 路径：off 时注释/移除 --mmproj；on 时取消注释并写入指定路径
    let is_bat = out.contains("\r\n") || out.to_ascii_lowercase().contains("@echo off");
    let nl = if out.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_nl = out.ends_with('\n');
    let mm_trimmed = p.mmproj.trim();
    let mm_formatted = if mm_trimmed.is_empty() {
        String::new()
    } else {
        quote_script_path(mm_trimmed)
    };
    out = remove_bool_flag_non_comment(&out, "--no-mmproj-offload");
    let vision_low = p.vision.trim().to_ascii_lowercase();
    if vision_low == "off" {
        let prefix = if is_bat { "rem " } else { "# " };
        let mut lines: Vec<String> = Vec::new();
        for raw in out.lines() {
            let line = raw.trim_end_matches('\r');
            let t = line.trim_start();
            let prev_idx = lines.iter().rposition(|l: &String| !l.trim().is_empty());
            let prev_cont = prev_idx.is_some_and(|i| {
                let pt = lines[i].trim_end();
                pt.ends_with('^') || pt.ends_with('\\')
            });
            if !is_script_comment(line) && (t.starts_with("--mmproj ") || t.starts_with("--mmproj=")) {
                if prev_cont {
                    let cur_cont = {
                        let ct = line.trim_end();
                        ct.ends_with('^') || ct.ends_with('\\')
                    };
                    if !cur_cont {
                        if let Some(pi) = prev_idx {
                            let stripped = lines[pi]
                                .trim_end()
                                .trim_end_matches(['^', '\\'])
                                .trim_end()
                                .to_string();
                            lines[pi] = stripped;
                        }
                    }
                    continue;
                }
                lines.push(format!("{}{}", prefix, line));
            } else {
                lines.push(line.to_string());
            }
        }
        out = lines.join(nl);
        if trailing_nl {
            out.push_str(nl);
        }
        // 若 --mmproj 内联在 llama-server 行上，一并移除
        out = remove_kv_flag_non_comment(&out, "--mmproj");
    } else if !mm_formatted.is_empty() {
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
        if vision_low == "cpu" {
            out = insert_llama_flag(&out, "--no-mmproj-offload");
        }
    }

    // --shard 伴随分片 / Qwen4 N-gram 权重路径
    let sh_trimmed = p.shard.trim();
    if sh_trimmed.is_empty() {
        out = remove_kv_flag_non_comment(&out, "--shard");
    } else {
        let sh_formatted = quote_script_path(sh_trimmed);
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
    pub parallel: String,       // --parallel 1..64（空=引擎按显卡决定）；Strata 0.2.34+ Qwen4 运行配置写主引擎 --batch N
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
    pub qwen4_route: String,    // 已退役（Strata 0.2.34 移除 STRATA_QWEN4_ON_MAIN 与 strata-q4-lite）；字段仅为旧脚本/旧 JSON 只读兼容保留，恒不写出
    pub ram_keep_gib: String,   // --set STRATA_RAM_KEEP_GIB=<N>（专家卸载时预留系统内存 GiB）
    pub thinking: String,       // --thinking on|off（空=引擎默认）
    pub effort: String,         // --effort off|low|high|xhigh（Strata 0.2.37，空=引擎默认）
}

impl StrataTuneParams {
    pub fn from_content(content: &str) -> Self {
        // 合并行尾续行符（cmd `^` / bash `\`），避免参数名与取值分行时漏读
        let non_comment_lines = parse_strata_cmd_lines(content);
        let get_val = |flag: &str| -> String {
            let eq_prefix = format!("{}=", flag);
            for toks in &non_comment_lines {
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
            non_comment_lines
                .iter()
                .any(|toks| toks.iter().any(|t| t == flag))
        };
        let get_set = |key: &str| -> String {
            for toks in &non_comment_lines {
                for (i, tok) in toks.iter().enumerate() {
                    let pair = if let Some(rest) = tok.strip_prefix("--set=") {
                        rest
                    } else if tok == "--set" {
                        toks.get(i + 1).map(|s| s.as_str()).unwrap_or("")
                    } else {
                        continue;
                    };
                    if let Some((k, v)) = pair.split_once('=') {
                        if k.trim().eq_ignore_ascii_case(key) {
                            return v.trim_matches('"').trim_matches('\'').to_string();
                        }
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
            let raw = if !v.is_empty() { v } else { get_val("--idle-unload") };
            match raw.trim().parse::<u64>() {
                Ok(secs) => secs.div_ceil(60).to_string(),
                Err(_) => raw,
            }
        };
        let kv_resident = {
            let v = get_set("kv-resident");
            if !v.is_empty() { v } else { get_val("--kv-resident") }
        };
        let lazy_load = has_flag("--lazy")
            || get_set("lazy-load") == "1"
            || get_set("lazy-load").eq_ignore_ascii_case("true");
        // Strata 0.2.34 起 STRATA_QWEN4_ON_MAIN 已退役：旧脚本里残留的 --set 不再被当成路由读回，
        // qwen4_route 恒为空；下一次 apply_strata_tune 会把旧键一并清掉。
        let qwen4_route = String::new();
        let ram_keep_gib = get_set("STRATA_RAM_KEEP_GIB");
        let thinking = get_val("--thinking").to_ascii_lowercase();
        let shape = extract_strata_script_shape_from_lines(&non_comment_lines, content);
        let effort = crate::model_store::normalize_effort_for_strata_shape(
            &get_val("--effort"),
            &shape,
        )
        .unwrap_or_default();

        StrataTuneParams {
            context: get_val("--context"),
            parallel: get_val("--parallel"),
            kv: get_val("--kv"),
            drafting: get_val("--drafting"),
            draft: get_val("--draft"),
            draft_vocab: get_val("--draft-vocab"),
            mtp: {
                let v = get_val("--mtp").trim().to_ascii_lowercase();
                if matches!(v.as_str(), "on" | "off" | "auto") {
                    v
                } else {
                    String::new()
                }
            },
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
            qwen4_route,
            ram_keep_gib,
            thinking,
            effort,
        }
    }
}

/// 从非注释行里删掉带值的 `--flag value` / `--flag=value`（支持含空格的引号值与负数，
/// 不吞行尾续行符 `^`/`\` 或紧邻的下一开关；若存在无值裸开关也一并移除）。
pub(in crate::script) fn remove_kv_flag_non_comment(content: &str, flag: &str) -> String {
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let pat = format!(
        r#"(?i)(?:^|\s)["']?{}["']?(?:=("[^"]*"|'[^']*'|\S+)|\s+("[^"]*"|'[^']*'|\\\S+|-\d\S*|[^\s^\\-]\S*))"#,
        regex::escape(flag)
    );
    let Ok(re) = regex::Regex::new(&pat) else {
        return content.to_string();
    };
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if is_non_exec_launch_line(line) {
            lines.push(line.to_string());
        } else {
            lines.push(
                re.replace_all(line, |caps: &regex::Captures| {
                    let Some(m) = caps.get(0) else {
                        return String::new();
                    };
                    if line[m.end()..].trim().is_empty() {
                        let val_part = caps
                            .get(1)
                            .or_else(|| caps.get(2))
                            .map(|v| v.as_str())
                            .unwrap_or("");
                        if let Some(cont) = trailing_continuation_char(val_part) {
                            let lead = if m.as_str().starts_with(char::is_whitespace) {
                                " "
                            } else {
                                ""
                            };
                            return format!("{lead}{cont}");
                        }
                    }
                    String::new()
                })
                .into_owned(),
            );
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
    let pat = format!(r#"(?i)(^|\s)["']?{}["']?(\s|$)"#, regex::escape(flag));
    let Ok(re) = regex::Regex::new(&pat) else {
        return content.to_string();
    };
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if is_non_exec_launch_line(line) {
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

/// 从非注释行里删掉 `--set KEY=...`、`--set "KEY=..."` 或 `--set=KEY=...`。
fn remove_set_key_non_comment(content: &str, key: &str) -> String {
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let k = regex::escape(key);
    let pat = format!(
        r#"(?i)(?:^|\s)["']?--set["']?(?:=|\s+)("{k}=[^"]*"|'{k}=[^']*'|{k}=(?:"[^"]*"|'[^']*'|\S+))"#,
        k = k
    );
    let Ok(re) = regex::Regex::new(&pat) else {
        return content.to_string();
    };
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if is_non_exec_launch_line(line) {
            lines.push(line.to_string());
        } else {
            lines.push(
                re.replace_all(line, |caps: &regex::Captures| {
                    let Some(m) = caps.get(0) else {
                        return String::new();
                    };
                    if line[m.end()..].trim().is_empty() {
                        let pair_part = caps.get(1).map(|v| v.as_str()).unwrap_or("");
                        if let Some((_, val_part)) = pair_part.split_once('=') {
                            if let Some(cont) = trailing_continuation_char(val_part) {
                                let lead = if m.as_str().starts_with(char::is_whitespace) {
                                    " "
                                } else {
                                    ""
                                };
                                return format!("{lead}{cont}");
                            }
                        }
                    }
                    String::new()
                })
                .into_owned(),
            );
        }
    }
    let mut out = lines.join(nl);
    if trailing_nl {
        out.push_str(nl);
    }
    out
}

/// 排除注释、变量赋值以及 `echo`/`title`/`printf` 等展示行，避免把参数插到提示文案里或把包装器误判为 `strata launch`。
fn is_non_exec_launch_line(line: &str) -> bool {
    if is_script_comment(line) || is_var_assign_line(line) {
        return true;
    }
    let first = line
        .trim_start()
        .trim_start_matches('@')
        .split_whitespace()
        .next()
        .unwrap_or("");
    first.eq_ignore_ascii_case("echo")
        || first.eq_ignore_ascii_case("title")
        || first.eq_ignore_ascii_case("printf")
}

/// 把片段 `snippet` 插到第一个可执行 `launch`（含引号包裹的 `"launch"`/`'launch'`）关键字后面（兼容行尾与 Tab 分隔）。
fn insert_after_launch(content: &str, snippet: &str) -> String {
    static LAUNCH_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = LAUNCH_RE.get_or_init(|| {
        regex::Regex::new(r#"(^|\s)(["']?launch["']?)(\s|$)"#).expect("valid launch regex")
    });
    let crlf = content.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let mut inserted = false;
    let mut lines: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim_end_matches('\r');
        if !inserted && !is_non_exec_launch_line(line) {
            if let Some(m) = re.captures(line) {
                if let Some(full) = m.get(0) {
                    let pre = m.get(1).map(|x| x.as_str()).unwrap_or("");
                    let tok = m.get(2).map(|x| x.as_str()).unwrap_or("launch");
                    let post = m.get(3).map(|x| x.as_str()).unwrap_or("");
                    let mut l = line.to_string();
                    let ins = format!("{}{} {}{}", pre, tok, snippet, post);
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
    let re = RE.get_or_init(|| {
        Regex::new(r#"(^|\s)(["']?launch["']?)(\s|$)"#).expect("valid launch regex")
    });
    content
        .lines()
        .any(|l| !is_non_exec_launch_line(l) && re.is_match(l))
}

/// 把 Strata 调参写回脚本：跳过注释行，已有参数就替换值，清空则移除旧参数，新增插在 `launch` 后。
pub fn apply_strata_tune(content: &str, p: &StrataTuneParams) -> String {
    let mut out = content.to_string();
    // 清理旧 strata-q4-lite 已失效的 --vram-reserve（不影响 --vram-reserve-mib）
    out = remove_kv_flag_non_comment(&out, "--vram-reserve");
    let cmd_lines = parse_strata_cmd_lines(&out);
    let shape = extract_strata_script_shape_from_lines(&cmd_lines, &out);
    let is_qwen4 = shape == "q4_lite";
    let is_non_inkling_shape = matches!(
        shape.as_str(),
        "glimmer" | "dsv41" | "hy4" | "nemochonk" | "ling32"
    );
    let allow_inkling_flags = !is_qwen4 && !is_non_inkling_shape;
    let allow_kv_resident = !matches!(shape.as_str(), "glimmer" | "dsv41" | "ling32");
    let norm_effort = crate::model_store::normalize_effort_for_strata_shape(&p.effort, &shape)
        .unwrap_or_default();
    let norm_mtp = {
        let v = p.mtp.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "on" | "off" | "auto") {
            v
        } else {
            String::new()
        }
    };
    for (flag, val) in [
        ("--context", &p.context),
        ("--parallel", &p.parallel),
        ("--kv", &p.kv),
        ("--drafting", &p.drafting),
        ("--draft", &p.draft),
        ("--draft-vocab", &p.draft_vocab),
        ("--mtp", &norm_mtp),
        ("--split-engine", &p.split_engine),
        ("--gpu", &p.gpu),
        ("--thinking", &p.thinking),
        ("--effort", &norm_effort),
    ] {
        let v = val.trim();
        if v.is_empty() {
            out = remove_kv_flag_non_comment(&out, flag);
            continue;
        }
        let v_fmt = if v.contains(char::is_whitespace)
            && !(v.starts_with('"') && v.ends_with('"') && v.len() >= 2)
            && !(v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2)
        {
            format!("\"{}\"", v.replace('"', ""))
        } else {
            v.to_string()
        };
        let (next, hit) = replace_flag_non_comment(&out, &[flag], &v_fmt);
        if hit {
            out = next;
        } else {
            out = insert_after_launch(&out, &format!("{} {}", flag, v_fmt));
        }
    }

    // 加速模式：--turbo 与 --turbo-max 互斥（仅 Inkling / 兼容引擎支持）
    out = remove_bool_flag_non_comment(&out, "--turbo-max");
    out = remove_bool_flag_non_comment(&out, "--turbo");
    if allow_inkling_flags {
        match p.turbo.trim() {
            "turbo" => out = insert_after_launch(&out, "--turbo"),
            "turbo-max" => out = insert_after_launch(&out, "--turbo-max"),
            _ => {}
        }
    }

    // 独立布尔开关（--fast-kernels 仅 Inkling / 兼容引擎支持）
    for (flag, enabled) in [
        ("--fast-kernels", p.fast_kernels && allow_inkling_flags),
        ("--deterministic", p.deterministic),
        ("--tune-allow-small", p.tune_allow_small),
        ("--no-api-key", p.no_api_key),
    ] {
        out = remove_bool_flag_non_comment(&out, flag);
        if enabled {
            out = insert_after_launch(&out, flag);
        }
    }

    // KV 预分配（v0.2.24+）：统一写为 --set STRATA_INK_KV_PREALLOC=1，仅 Inkling / 兼容引擎写入
    out = remove_bool_flag_non_comment(&out, "--kv-prealloc");
    out = remove_set_key_non_comment(&out, "STRATA_INK_KV_PREALLOC");
    out = remove_set_key_non_comment(&out, "kv-prealloc");
    if p.kv_prealloc && allow_inkling_flags {
        out = insert_after_launch(&out, "--set STRATA_INK_KV_PREALLOC=1");
    }

    // 按需延迟加载：Strata 0.2.34+ 已退役 --set lazy-load=1，仅清理旧脚本残留参数
    out = remove_bool_flag_non_comment(&out, "--lazy");
    out = remove_set_key_non_comment(&out, "lazy-load");

    // KV 卸载 / 空闲卸载 / 流式 KV 常驻：统一写为 --set <key>=<val>（按引擎 shape 门控）
    for (cli_flag, set_key, raw, allowed) in [
        ("--kv-offload", "kv-offload", &p.kv_offload, allow_inkling_flags),
        ("--idle-unload", "idle-unload", &p.idle_unload, true),
        ("--kv-resident", "kv-resident", &p.kv_resident, allow_kv_resident),
    ] {
        out = remove_kv_flag_non_comment(&out, cli_flag);
        out = remove_set_key_non_comment(&out, set_key);
        let v = raw.trim();
        if allowed && !v.is_empty() && !v.chars().any(|c| c.is_whitespace() || c.is_control()) {
            let out_val = if set_key == "idle-unload" {
                match v.parse::<u64>() {
                    Ok(mins) => mins.saturating_mul(60).to_string(),
                    Err(_) => v.to_string(),
                }
            } else {
                v.to_string()
            };
            out = insert_after_launch(&out, &format!("--set {}={}", set_key, out_val));
        }
    }

    // Strata 0.2.34 起 STRATA_QWEN4_ON_MAIN 已彻底退役：只清理旧脚本里残留的 --set，不再写入任何值；
    // 系统内存预留 STRATA_RAM_KEEP_GIB 仍然有效。
    out = remove_set_key_non_comment(&out, "STRATA_QWEN4_ON_MAIN");
    out = remove_set_key_non_comment(&out, "STRATA_RAM_KEEP_GIB");
    let rk = p.ram_keep_gib.trim();
    if !rk.is_empty() && rk.parse::<f64>().is_ok_and(|n| n.is_finite() && n > 0.0) {
        out = insert_after_launch(&out, &format!("--set STRATA_RAM_KEEP_GIB={}", rk));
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

    let replace_bare_var_ci = |input: &str, key_lower: &str, val: &str| -> String {
        if key_lower.is_empty() {
            return input.to_string();
        }
        let needle = format!("${}", key_lower);
        let low = input.to_ascii_lowercase();
        let mut out = String::with_capacity(input.len());
        let mut cursor = 0usize;
        while let Some(rel) = low[cursor..].find(&needle) {
            let pos = cursor + rel;
            let end = pos + needle.len();
            let boundary_ok = input[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            if boundary_ok {
                out.push_str(&input[cursor..pos]);
                out.push_str(val);
                cursor = end;
            } else {
                out.push_str(&input[cursor..end]);
                cursor = end;
            }
        }
        out.push_str(&input[cursor..]);
        out
    };

    let mut sorted_vars: Vec<(&String, &String)> = vars.iter().collect();
    sorted_vars.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(b.0)));

    let mut out = raw.trim().trim_matches('"').trim_matches('\'').to_string();
    for _ in 0..3 {
        let before = out.clone();
        if let Some(ref dp) = dir_prefix {
            out = replace_ci(&out, "%~dp0", dp);
        }
        if !home.is_empty() {
            out = out.replace("${HOME}", &home);
            out = replace_bare_var_ci(&out, "home", &home);
            out = replace_ci(&out, "%userprofile%", &home);
        }
        if !local_app.is_empty() {
            out = replace_ci(&out, "%localappdata%", &local_app);
        }
        if !appdata.is_empty() {
            out = replace_ci(&out, "%appdata%", &appdata);
        }
        for (k, v) in &sorted_vars {
            let pct = format!("%{}%", k);
            out = replace_ci(&out, &pct, v);
            let brace = format!("${{{}}}", k);
            out = replace_ci(&out, &brace, v);
            out = replace_bare_var_ci(&out, k, v);
        }
        if out == before {
            break;
        }
    }
    out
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
    /// Qwen4 主引擎 RAM 卸载：64k + q4_0 KV + mtp + 预留 4 GiB RAM（Strata 0.2.34 起全系固定走主引擎，不再写路由变量）
    Qwen4MainOffload,
    /// 64k 上下文 + int8 KV + 4 并行槽 + KV 自动卸载
    MultiSlot,
}

fn is_inkling_strata_shape(shape: &str) -> bool {
    let s = shape.trim().to_ascii_lowercase();
    matches!(s.as_str(), "inkling2" | "inkling2_loop") || s.contains("inkling")
}

impl StrataScenePreset {
    pub fn apply_to_model_params(self, p: &mut crate::model_store::ModelParams) {
        self.apply_to_model_params_for_shape(p, "");
    }

    pub fn apply_to_model_params_for_shape(
        self,
        p: &mut crate::model_store::ModelParams,
        shape: &str,
    ) {
        let allow_inkling = is_inkling_strata_shape(shape);
        match self {
            Self::LongCtx => {
                p.ctx = "256k".to_string();
                p.kv = "q4_0".to_string();
                if allow_inkling {
                    p.kv_offload = "auto".to_string();
                }
                p.parallel = "1".to_string();
            }
            Self::CodeSpeed => {
                p.ctx = "128k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "auto".to_string();
                if allow_inkling {
                    p.turbo = "turbo".to_string();
                }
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
            Self::Qwen4MainOffload => {
                p.ctx = "64k".to_string();
                p.kv = "q4_0".to_string();
                p.drafting = "mtp".to_string();
                p.parallel = "1".to_string();
                p.qwen4_route.clear();
                p.ram_keep_gib = "4".to_string();
            }
            Self::MultiSlot => {
                p.ctx = "64k".to_string();
                p.kv = "int8".to_string();
                p.parallel = "4".to_string();
                if allow_inkling {
                    p.kv_offload = "auto".to_string();
                }
            }
        }
    }

    pub fn apply_to_strata_params(self, p: &mut StrataTuneParams) {
        self.apply_to_strata_params_for_shape(p, "");
    }

    pub fn apply_to_strata_params_for_shape(self, p: &mut StrataTuneParams, shape: &str) {
        let allow_inkling = is_inkling_strata_shape(shape);
        match self {
            Self::LongCtx => {
                p.context = "256k".to_string();
                p.kv = "q4_0".to_string();
                if allow_inkling {
                    p.kv_offload = "auto".to_string();
                }
                p.parallel = "1".to_string();
            }
            Self::CodeSpeed => {
                p.context = "128k".to_string();
                p.kv = "int8".to_string();
                p.drafting = "auto".to_string();
                if allow_inkling {
                    p.turbo = "turbo".to_string();
                }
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
            Self::Qwen4MainOffload => {
                p.context = "64k".to_string();
                p.kv = "q4_0".to_string();
                p.drafting = "mtp".to_string();
                p.parallel = "1".to_string();
                p.qwen4_route.clear();
                p.ram_keep_gib = "4".to_string();
            }
            Self::MultiSlot => {
                p.context = "64k".to_string();
                p.kv = "int8".to_string();
                p.parallel = "4".to_string();
                if allow_inkling {
                    p.kv_offload = "auto".to_string();
                }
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
    /// -ngl 99 + draft-mtp(3) + 64k 上下文 + q8_0 KV + FlashAttn + Jinja + deepseek + 缓存复用 256 + 单并发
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
                if p.ngl.trim().is_empty() || p.ngl.trim() == "0" {
                    p.ngl = "99".to_string();
                }
                if p.batch.trim().is_empty() {
                    p.batch = "2048".to_string();
                }
                if p.ubatch.trim().is_empty() {
                    p.ubatch = "256".to_string();
                }
                if p.spec_type.trim().is_empty() {
                    p.spec_type = "draft-mtp".to_string();
                }
                if p.spec_draft_n_max.trim().is_empty() {
                    p.spec_draft_n_max = "3".to_string();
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
                if p.ngl.trim().is_empty() || p.ngl.trim() == "0" {
                    p.ngl = "99".to_string();
                }
                if p.batch.trim().is_empty() {
                    p.batch = "2048".to_string();
                }
                if p.ubatch.trim().is_empty() {
                    p.ubatch = "256".to_string();
                }
                if p.spec_type.trim().is_empty() {
                    p.spec_type = "draft-mtp".to_string();
                }
                if p.spec_draft_n_max.trim().is_empty() {
                    p.spec_draft_n_max = "3".to_string();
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
        (&mut params.cache_disk, &p.cache_disk),
        (&mut params.cache_disk_max_size, &p.cache_disk_max_size),
        (&mut params.cache_disk_min_tokens, &p.cache_disk_min_tokens),
        (&mut params.kv_unified, &p.kv_unified),
        (&mut params.context_shift, &p.context_shift),
        (&mut params.kv_unified_preempt, &p.kv_unified_preempt),
        (&mut params.cache_idle_slots, &p.cache_idle_slots),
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
    params.moe_cache_fit = p.moe_cache_fit;
    params.no_chat_input_special = p.no_chat_input_special;
    params.no_kv_offload = p.no_kv_offload;
    params.direct_io = p.direct_io;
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
        (&mut params.split_engine, &p.split_engine),
        (&mut params.gpu, &p.gpu),
        (&mut params.idle_unload, &p.idle_unload),
        (&mut params.kv_resident, &p.kv_resident),
        (&mut params.turbo, &p.turbo),
        (&mut params.kv_offload, &p.kv_offload),
        (&mut params.ram_keep_gib, &p.ram_keep_gib),
        (&mut params.thinking, &p.reasoning),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    let mtp_v = p.mtp.trim().to_ascii_lowercase();
    if matches!(mtp_v.as_str(), "on" | "off" | "auto") {
        params.mtp = mtp_v;
    }
    let eff = normalize_strata_effort_union(&p.reasoning_effort);
    if !eff.is_empty() {
        params.effort = eff;
    }
    // 0.2.34 起路由已退役：旧预设里残留的 qwen4_route 不再带入脚本参数
    params.qwen4_route.clear();
    params.no_api_key = p.no_api_key;
    params.lazy_load = p.lazy_load;
    params.fast_kernels = p.fast_kernels;
    params.deterministic = p.deterministic;
    params.kv_prealloc = p.kv_prealloc;
    params.tune_allow_small = p.tune_allow_small;
}

/// 将 llama.cpp 脚本调参表单转为可跨模型复用的自定义预设（剥离视觉、伴随分片路径与私有 API Key）。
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
        // 剥离本机磁盘缓存路径，防止跨模型/跨机器套用预设时报错或串盘
        cache_disk: String::new(),
        cache_disk_max_size: p.cache_disk_max_size.trim().to_string(),
        cache_disk_min_tokens: p.cache_disk_min_tokens.trim().to_string(),
        kv_unified: p.kv_unified.trim().to_string(),
        context_shift: p.context_shift.trim().to_string(),
        kv_unified_preempt: p.kv_unified_preempt.trim().to_string(),
        cache_idle_slots: p.cache_idle_slots.trim().to_string(),
        moe_cache_fit: p.moe_cache_fit,
        no_chat_input_special: p.no_chat_input_special,
        no_kv_offload: p.no_kv_offload,
        direct_io: p.direct_io,
        split_mode: p.split_mode.trim().to_string(),
        main_gpu: p.main_gpu.trim().to_string(),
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
        mtp: {
            let v = p.mtp.trim().to_ascii_lowercase();
            if matches!(v.as_str(), "on" | "off" | "auto") {
                v
            } else {
                String::new()
            }
        },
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
        // 路由已退役（Strata 0.2.34）：新预设不再保存 qwen4_route
        qwen4_route: String::new(),
        ram_keep_gib: p.ram_keep_gib.trim().to_string(),
        reasoning: p.thinking.trim().to_string(),
        reasoning_effort: normalize_strata_effort_union(&p.effort),
        ..Default::default()
    }
}

fn write_tune_params_into(dst_params: &mut crate::model_store::ModelParams, tp: &TuneParams) {
    // 核心数值/路径字段仅在非空时覆盖，避免空字段误抹模型库已配置值
    for (dst, src) in [
        (&mut dst_params.ctx, &tp.ctx),
        (&mut dst_params.kv, &tp.kv),
        (&mut dst_params.ngl, &tp.ngl),
        (&mut dst_params.threads, &tp.threads),
        (&mut dst_params.batch, &tp.batch),
        (&mut dst_params.ubatch, &tp.ubatch),
        (&mut dst_params.parallel, &tp.parallel),
        (&mut dst_params.n_cpu_moe, &tp.n_cpu_moe),
        (&mut dst_params.fit_target, &tp.fit_target),
        (&mut dst_params.fit_ctx, &tp.fit_ctx),
        (&mut dst_params.cache_ram, &tp.cache_ram),
        (&mut dst_params.cache_reuse, &tp.cache_reuse),
        (&mut dst_params.split_mode, &tp.split_mode),
        (&mut dst_params.main_gpu, &tp.main_gpu),
        (&mut dst_params.reasoning_budget, &tp.reasoning_budget),
        (&mut dst_params.shard, &tp.shard),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    // 具备「留空即默认/清除」语义的三态开关与可选参数，同步允许空值清空模型库旧值
    for (dst, src) in [
        (&mut dst_params.fa, &tp.fa),
        (&mut dst_params.fit, &tp.fit),
        (&mut dst_params.cache_disk, &tp.cache_disk),
        (&mut dst_params.cache_disk_max_size, &tp.cache_disk_max_size),
        (&mut dst_params.cache_disk_min_tokens, &tp.cache_disk_min_tokens),
        (&mut dst_params.kv_unified, &tp.kv_unified),
        (&mut dst_params.context_shift, &tp.context_shift),
        (&mut dst_params.kv_unified_preempt, &tp.kv_unified_preempt),
        (&mut dst_params.cache_idle_slots, &tp.cache_idle_slots),
        (&mut dst_params.api_key, &tp.api_key),
        (&mut dst_params.reasoning, &tp.think),
        (&mut dst_params.reasoning_format, &tp.reasoning_format),
        (&mut dst_params.reasoning_effort, &tp.reasoning_effort),
        (&mut dst_params.spec_type, &tp.spec_type),
        (&mut dst_params.spec_draft_n_max, &tp.spec_draft_n_max),
    ] {
        *dst = src.trim().to_string();
    }
    if !tp.api_key.trim().is_empty() {
        dst_params.no_api_key = false;
    }
    match tp.vision.trim().to_ascii_lowercase().as_str() {
        "cpu" => dst_params.vision = "cpu".to_string(),
        "off" => dst_params.vision = "off".to_string(),
        "on" => dst_params.vision.clear(),
        _ => {}
    }
    dst_params.jinja = tp.jinja;
    dst_params.no_mmap = tp.no_mmap;
    dst_params.mlock = tp.mlock;
    dst_params.no_warmup = tp.no_warmup;
    dst_params.moe_cache_fit = tp.moe_cache_fit;
    dst_params.no_chat_input_special = tp.no_chat_input_special;
    dst_params.no_kv_offload = tp.no_kv_offload;
    dst_params.direct_io = tp.direct_io;
}

/// 将 llama.cpp 脚本调参表单回写到模型库中的同名/同路径模型条目。
/// 若该模型当前激活引擎为 Strata，则写入独立 `llama_profile` 参数舱，避免覆盖正在使用的 Strata 参数。
pub fn sync_tune_params_to_model(entry: &mut crate::model_store::LlamaModel, tp: &TuneParams) {
    if tp.vision != "off" && !tp.mmproj.trim().is_empty() {
        entry.mmproj = tp.mmproj.trim().to_string();
    }
    if resolve_engine(entry) == "strata" {
        let prof = entry
            .llama_profile
            .get_or_insert_with(crate::model_store::EngineProfile::default);
        write_tune_params_into(&mut prof.params, tp);
        return;
    }
    write_tune_params_into(&mut entry.params, tp);
    if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
        entry.sync_active_profile();
    }
}

fn write_strata_params_into(
    dst_params: &mut crate::model_store::ModelParams,
    sp: &StrataTuneParams,
    shape: Option<&str>,
) {
    // 核心必填/常用字段留空时保留模型库原值，避免脚本未写时误清
    for (dst, src) in [
        (&mut dst_params.ctx, &sp.context),
        (&mut dst_params.parallel, &sp.parallel),
        (&mut dst_params.kv, &sp.kv),
    ] {
        let v = src.trim();
        if !v.is_empty() {
            *dst = v.to_string();
        }
    }
    // 可选/三态字段允许置空以恢复引擎默认（与 write_tune_params_into 语义保持一致）
    dst_params.drafting = sp.drafting.trim().to_string();
    dst_params.draft = sp.draft.trim().to_string();
    dst_params.draft_vocab = sp.draft_vocab.trim().to_string();
    dst_params.mtp = sp.mtp.trim().to_string();
    dst_params.split_engine = sp.split_engine.trim().to_string();
    dst_params.gpu = sp.gpu.trim().to_string();
    dst_params.idle_unload = sp.idle_unload.trim().to_string();
    dst_params.kv_resident = sp.kv_resident.trim().to_string();
    dst_params.turbo = sp.turbo.trim().to_string();
    dst_params.kv_offload = sp.kv_offload.trim().to_string();
    dst_params.ram_keep_gib = sp.ram_keep_gib.trim().to_string();
    dst_params.reasoning = sp.thinking.trim().to_string();
    dst_params.reasoning_effort = match shape {
        Some(s) => crate::model_store::normalize_effort_for_strata_shape(&sp.effort, s)
            .unwrap_or_default(),
        None => normalize_strata_effort_union(&sp.effort),
    };
    // 0.2.34 起路由已退役：同步脚本参数时顺带清掉模型库里残留的旧 qwen4_route
    dst_params.qwen4_route.clear();
    dst_params.no_api_key = sp.no_api_key;
    if sp.no_api_key {
        dst_params.api_key.clear();
    }
    dst_params.lazy_load = sp.lazy_load;
    dst_params.fast_kernels = sp.fast_kernels;
    dst_params.deterministic = sp.deterministic;
    dst_params.kv_prealloc = sp.kv_prealloc;
    dst_params.tune_allow_small = sp.tune_allow_small;
}

/// 将 Strata 脚本启动参数表单回写到模型库中的匹配模型条目。
/// 若该模型当前激活引擎为 llama.cpp，则写入独立 `strata_profile` 参数舱，避免覆盖正在使用的 llama 参数。
pub fn sync_strata_params_to_model(
    entry: &mut crate::model_store::LlamaModel,
    sp: &StrataTuneParams,
) {
    let shape = identify_strata_series_from_fields(&entry.arch, "", &entry.name, &entry.path)
        .map(|si| si.shape);
    if resolve_engine(entry) != "strata" {
        let prof = entry
            .strata_profile
            .get_or_insert_with(crate::model_store::EngineProfile::default);
        write_strata_params_into(&mut prof.params, sp, shape.as_deref());
        return;
    }
    write_strata_params_into(&mut entry.params, sp, shape.as_deref());
    if entry.llama_profile.is_some() || entry.strata_profile.is_some() {
        entry.sync_active_profile();
    }
}

#[cfg(test)]
mod round2_tests {
    use super::*;

    #[test]
    fn test_tune_params_to_model_params_strips_api_key() {
        let tp = TuneParams {
            ctx: "65536".into(),
            kv: "q8_0".into(),
            api_key: "sk-secret-do-not-leak".into(),
            shard: "/models/ngram.gguf".into(),
            mmproj: "/models/mmproj.gguf".into(),
            ..Default::default()
        };
        let mp = tune_params_to_model_params(&tp);
        assert_eq!(mp.ctx, "65536");
        assert_eq!(mp.kv, "q8_0");
        assert!(mp.api_key.is_empty(), "可复用自定义预设不应携带脚本私有 api_key");
        assert!(mp.shard.is_empty());
    }

    #[test]
    fn test_sync_tune_and_strata_respect_active_engine_compartment() {
        let mut entry = crate::model_store::LlamaModel {
            name: "Qwen4-35B".into(),
            path: "/models/Qwen4-35B.gguf".into(),
            arch: "qwen4exp".into(),
            engine: "strata".into(),
            params: crate::model_store::ModelParams {
                ctx: "128k".into(),
                kv: "int8".into(),
                turbo: "turbo".into(),
                ..Default::default()
            },
            ..Default::default()
        };

        // 当前激活引擎是 strata，同步 llama 脚本参数不应污染 entry.params
        let tp = TuneParams {
            ctx: "65536".into(),
            kv: "q8_0".into(),
            ngl: "99".into(),
            jinja: true,
            ..Default::default()
        };
        sync_tune_params_to_model(&mut entry, &tp);
        assert_eq!(entry.params.ctx, "128k");
        assert_eq!(entry.params.kv, "int8");
        assert_eq!(entry.params.turbo, "turbo");
        assert!(entry.params.ngl.is_empty());
        let lp = entry.llama_profile.as_ref().expect("应写入独立 llama_profile");
        assert_eq!(lp.params.ctx, "65536");
        assert_eq!(lp.params.ngl, "99");
        assert!(lp.params.jinja);

        // 反向：当前激活引擎是 llama，同步 strata 脚本参数不应污染 entry.params
        let mut llama_entry = crate::model_store::LlamaModel {
            name: "Qwen3-8B".into(),
            path: "/models/Qwen3-8B.gguf".into(),
            arch: "qwen3".into(),
            engine: "llama".into(),
            params: crate::model_store::ModelParams {
                ctx: "32768".into(),
                ngl: "99".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let sp = StrataTuneParams {
            context: "256k".into(),
            kv: "q4_0".into(),
            turbo: "turbo-max".into(),
            no_api_key: true,
            ..Default::default()
        };
        sync_strata_params_to_model(&mut llama_entry, &sp);
        assert_eq!(llama_entry.params.ctx, "32768");
        assert_eq!(llama_entry.params.ngl, "99");
        assert!(llama_entry.params.turbo.is_empty());
        let sp_prof = llama_entry
            .strata_profile
            .as_ref()
            .expect("应写入独立 strata_profile");
        assert_eq!(sp_prof.params.ctx, "256k");
        assert_eq!(sp_prof.params.turbo, "turbo-max");
        assert!(sp_prof.params.no_api_key);
    }

    #[test]
    fn test_apply_tune_mmproj_from_comment_injects_into_cmd_and_preserves_quoted_gt() {
        let script = "# --mmproj /models/mmproj.gguf\nllama-server -m /models/a.gguf --alias \"a > b\" --port 8080\n";
        let mut tp = TuneParams::from_content(script);
        assert_eq!(tp.vision, "off");
        assert_eq!(tp.mmproj, "/models/mmproj.gguf");
        tp.vision = "on".into();
        let out = apply_tune(script, &tp);
        assert!(out.starts_with("# --mmproj /models/mmproj.gguf\n"), "got: {out}");
        assert!(
            out.contains("llama-server -m /models/a.gguf --alias \"a > b\" --port 8080 --mmproj /models/mmproj.gguf"),
            "got: {out}"
        );
    }

    #[test]
    fn test_comfy_from_args_strips_quotes_on_reserve_and_preview() {
        let p = super::super::comfy::ComfyParams::from_args(
            "--reserve-vram \"2.5\" --preview-method='auto'",
        );
        assert_eq!(p.reserve, "2.5");
        assert_eq!(p.preview, "auto");
    }

    #[test]
    fn test_strata_quoted_launch_and_q4_lite_hyphen_and_main_offload_preset() {
        let script = "#!/usr/bin/env bash\n\"/usr/local/bin/strata\" \"launch\" \"--model\" \"qwen4.strata\"\n";
        assert!(has_launch_line(script));

        let p = StrataTuneParams {
            qwen4_route: "q4-lite".into(),
            ram_keep_gib: "4".into(),
            ..Default::default()
        };
        let out = apply_strata_tune(script, &p);
        assert!(out.contains("\"launch\" "), "应保留原有引号包裹的 launch: {out}");
        // Strata 0.2.34：旧路由值（含 q4-lite 别名）不再写出任何 STRATA_QWEN4_ON_MAIN，只保留 RAM 预留
        assert!(!out.contains("STRATA_QWEN4_ON_MAIN"), "got: {out}");
        assert!(out.contains("--set STRATA_RAM_KEEP_GIB=4"), "got: {out}");

        // 旧脚本里残留的 --set STRATA_QWEN4_ON_MAIN 再套一次调参会/被清掉，且不再从脚本读回路由
        let legacy = "#!/usr/bin/env bash\nstrata launch --model qwen4 --set STRATA_QWEN4_ON_MAIN=1 --set STRATA_QWEN4_ON_MAIN=0\n";
        let parsed_legacy = StrataTuneParams::from_content(legacy);
        assert!(parsed_legacy.qwen4_route.is_empty());
        let cleaned = apply_strata_tune(legacy, &StrataTuneParams::default());
        assert!(!cleaned.contains("STRATA_QWEN4_ON_MAIN"), "{cleaned}");

        let mut mp = crate::model_store::ModelParams {
            qwen4_route: "q4_lite".into(),
            ..Default::default()
        };
        StrataScenePreset::Qwen4MainOffload.apply_to_model_params(&mut mp);
        assert_eq!(mp.ctx, "64k");
        assert_eq!(mp.kv, "q4_0");
        assert!(mp.qwen4_route.is_empty(), "预设不得再写旧路由");
        assert_eq!(mp.ram_keep_gib, "4");

        let mut sp = StrataTuneParams {
            qwen4_route: "main".into(),
            ..Default::default()
        };
        StrataScenePreset::Qwen4MainOffload.apply_to_strata_params(&mut sp);
        assert_eq!(sp.context, "64k");
        assert_eq!(sp.kv, "q4_0");
        assert!(sp.qwen4_route.is_empty());
        assert_eq!(sp.ram_keep_gib, "4");
    }

    #[test]
    fn test_sync_tune_params_propagates_vision_mode_and_strata_set_case_insensitive() {
        let mut m = crate::model_store::LlamaModel {
            name: "Qwen4-VL".into(),
            path: "/models/qwen4.gguf".into(),
            mmproj: "/models/mmproj.gguf".into(),
            engine: "llama".into(),
            ..Default::default()
        };
        let tp_cpu = TuneParams {
            vision: "cpu".into(),
            mmproj: "/models/mmproj.gguf".into(),
            ..Default::default()
        };
        sync_tune_params_to_model(&mut m, &tp_cpu);
        assert_eq!(m.params.vision, "cpu");

        let tp_off = TuneParams {
            vision: "off".into(),
            ..Default::default()
        };
        sync_tune_params_to_model(&mut m, &tp_off);
        assert_eq!(m.params.vision, "off");

        let tp_on = TuneParams {
            vision: "on".into(),
            mmproj: "/models/mmproj.gguf".into(),
            ..Default::default()
        };
        sync_tune_params_to_model(&mut m, &tp_on);
        assert_eq!(m.params.vision, "");

        let parsed = StrataTuneParams::from_content(
            "strata launch --model qwen4 --set strata_qwen4_on_main=1 --set STRATA_RAM_KEEP_GIB=6 --set KV-OFFLOAD=auto",
        );
        assert!(parsed.qwen4_route.is_empty(), "0.2.34 起旧 --set STRATA_QWEN4_ON_MAIN 不再被读成路由");
        assert_eq!(parsed.ram_keep_gib, "6");
        assert_eq!(parsed.kv_offload, "auto");

        // replace_flag_non_comment 不应误吞带引号的后续参数
        let (rep, hit) = replace_flag_non_comment("llama-server -fa \"--ctx-size\" 8192", &["-fa"], "on");
        assert!(hit);
        assert!(rep.contains("-fa on \"--ctx-size\" 8192"), "{rep}");

        // apply_strata_tune 含空格路径应自动加引号
        let sp = StrataTuneParams {
            draft: "/My Models/draft.gguf".into(),
            ..Default::default()
        };
        let out = apply_strata_tune("strata launch --model m.strata\n", &sp);
        assert!(out.contains("--draft \"/My Models/draft.gguf\""), "{out}");
    }

    #[test]
    fn test_apply_tune_clears_obsolete_draft_flags_and_strata_thinking_effort() {
        let llama_script = "llama-server -m a.gguf --draft-max 8 --draft-n 4 --spec-draft-n-max 6\n";
        let mut tp = TuneParams::from_content(llama_script);
        assert_eq!(tp.spec_draft_n_max, "6");
        tp.spec_draft_n_max.clear();
        let cleaned = apply_tune(llama_script, &tp);
        assert!(!cleaned.contains("--draft-max"), "{cleaned}");
        assert!(!cleaned.contains("--draft-n"), "{cleaned}");
        assert!(!cleaned.contains("--spec-draft-n-max"), "{cleaned}");

        let strata_script = "strata launch --model qwen4\n";
        let sp = StrataTuneParams {
            thinking: "off".into(),
            effort: "medium".into(),
            ..Default::default()
        };
        let written = apply_strata_tune(strata_script, &sp);
        assert!(written.contains("--thinking off"), "{written}");
        assert!(written.contains("--effort high"), "Strata 0.2.37 应将 medium 归一为 high: {written}");
        let reparsed = StrataTuneParams::from_content(&written);
        assert_eq!(reparsed.thinking, "off");
        assert_eq!(reparsed.effort, "high");
    }

    #[test]
    fn test_no_flash_attn_migrated_and_strata_optional_fields_cleared() {
        let script = "llama-server -m a.gguf --no-flash-attn -c 8192\n";
        let tp = TuneParams::from_content(script);
        assert_eq!(tp.fa, "off");
        let out = apply_tune(script, &tp);
        assert!(!out.contains("--no-flash-attn"), "{out}");
        assert!(out.contains("-fa off"), "{out}");

        let mut dst = crate::model_store::ModelParams {
            ctx: "64k".into(),
            parallel: "2".into(),
            kv: "int8".into(),
            mtp: "on".into(),
            turbo: "on".into(),
            gpu: "0,1".into(),
            kv_offload: "cpu".into(),
            ram_keep_gib: "32".into(),
            ..Default::default()
        };
        let sp = StrataTuneParams::default();
        write_strata_params_into(&mut dst, &sp, Some(""));
        assert_eq!(dst.ctx, "64k");
        assert_eq!(dst.parallel, "2");
        assert_eq!(dst.kv, "int8");
        assert!(dst.mtp.is_empty());
        assert!(dst.turbo.is_empty());
        assert!(dst.gpu.is_empty());
        assert!(dst.kv_offload.is_empty());
        assert!(dst.ram_keep_gib.is_empty());
    }

    #[test]
    fn test_llama_nkvo_direct_io_and_strata_vram_reserve_mtp_guards() {
        let script = "llama-server -m a.gguf -nkvo --direct-io\n";
        let tp = TuneParams::from_content(script);
        assert!(tp.no_kv_offload);
        assert!(tp.direct_io);
        let out = apply_tune(script, &tp);
        assert!(out.contains("--no-kv-offload"), "{out}");
        assert!(!out.contains("-nkvo"), "{out}");
        assert!(out.contains("--direct-io"), "{out}");

        let strata_old = "strata launch --model q4 --vram-reserve 2 --vram-reserve-mib 1024 --mtp /bad/path.gguf\n";
        let sp = StrataTuneParams::from_content(strata_old);
        assert!(sp.mtp.is_empty(), "非法路径不应被读为 --mtp");
        let mut sp2 = sp.clone();
        sp2.mtp = "/still/bad.gguf".into();
        let cleaned = apply_strata_tune(strata_old, &sp2);
        assert!(!cleaned.contains("--vram-reserve 2"), "{cleaned}");
        assert!(cleaned.contains("--vram-reserve-mib 1024"), "{cleaned}");
        assert!(!cleaned.contains("--mtp"), "{cleaned}");
    }

    #[test]
    fn test_bare_flash_attn_parsed_and_upgraded_to_on() {
        let script = "llama-server -m a.gguf -fa --ctx-size 8192\n";
        let tp = TuneParams::from_content(script);
        assert_eq!(tp.fa, "on");
        let out = apply_tune(script, &tp);
        assert!(out.contains("-fa on"), "{out}");
        assert!(out.contains("--ctx-size 8192"), "{out}");

        let tail_script = "llama-server -m a.gguf --flash-attn\n";
        let tp2 = TuneParams::from_content(tail_script);
        assert_eq!(tp2.fa, "on");
    }

    #[test]
    fn test_apply_strata_tune_shape_with_trailing_log_path() {
        let glimmer_script =
            "strata launch --model D:\\models\\Muse-Glimmer-1.5-30B\\m.gguf --log-dir D:\\logs\\server.log\n";
        let sp = StrataTuneParams {
            effort: "medium".into(),
            ..Default::default()
        };
        let out = apply_strata_tune(glimmer_script, &sp);
        assert!(out.contains("--effort medium"), "Glimmer 应保留 medium: {out}");

        let dsv41_script =
            "strata launch --model D:\\models\\DeepSeek-V4.1-Flash\\m.gguf --log-dir D:\\logs\\server.log\n";
        let sp_none = StrataTuneParams {
            effort: "none".into(),
            ..Default::default()
        };
        let out_none = apply_strata_tune(dsv41_script, &sp_none);
        assert!(out_none.contains("--effort none"), "DSV41 应保留 none: {out_none}");

        let sp_max = StrataTuneParams {
            effort: "max".into(),
            ..Default::default()
        };
        let out_max = apply_strata_tune(dsv41_script, &sp_max);
        assert!(out_max.contains("--effort max"), "DSV41 应保留 max: {out_max}");
    }

    #[test]
    fn test_replace_and_remove_preserve_attached_continuation() {
        let script = "llama-server -m a.gguf -c 8192^\n  -ngl 99\n";
        let (replaced, hit) = replace_flag_non_comment(script, &["-c"], "16384");
        assert!(hit);
        assert!(
            replaced.contains("-c 16384^\n"),
            "替换时应保留紧贴值末尾的 ^: {replaced}"
        );
        let removed = remove_kv_flag_non_comment(script, "-c");
        assert!(
            removed.contains("^\n"),
            "移除时应保留紧贴值末尾的 ^: {removed}"
        );
        assert!(!removed.contains("8192"), "{removed}");
    }

    #[test]
    fn test_strata_idle_unload_minutes_seconds_roundtrip() {
        let base = "strata launch --model q4.gguf\n";
        let sp = StrataTuneParams {
            idle_unload: "60".into(),
            ..Default::default()
        };
        let written = apply_strata_tune(base, &sp);
        assert!(
            written.contains("--set idle-unload=3600"),
            "应把 60 分钟写为 3600 秒: {written}"
        );
        let parsed = StrataTuneParams::from_content(&written);
        assert_eq!(parsed.idle_unload, "60");

        let ceil_parsed =
            StrataTuneParams::from_content("strata launch --set idle-unload=61\n");
        assert_eq!(ceil_parsed.idle_unload, "2");
    }

    #[test]
    fn test_remove_set_key_preserves_attached_continuation() {
        let caret = "strata launch --set idle-unload=60^\n  --context 32k\n";
        let out_caret = remove_set_key_non_comment(caret, "idle-unload");
        assert!(
            out_caret.contains("^\n"),
            "移除 --set 时应保留紧贴值末尾的 ^: {out_caret}"
        );
        assert!(!out_caret.contains("idle-unload"), "{out_caret}");

        let slash = "strata launch --set kv-resident=32768\\\n  --context 32k\n";
        let out_slash = remove_set_key_non_comment(slash, "kv-resident");
        assert!(
            out_slash.contains("\\\n"),
            "移除 --set 时应保留紧贴值末尾的 \\: {out_slash}"
        );
        assert!(!out_slash.contains("kv-resident"), "{out_slash}");
    }
}

