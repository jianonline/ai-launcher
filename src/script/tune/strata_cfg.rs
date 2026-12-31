//! Strata 运行配置 JSON（`strata-*.json`）的参数读写、视觉/伴随组件与脚本转换。

use super::*;
use std::path::{Path, PathBuf};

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
            if expanded.is_empty()
                || expanded.contains('%')
                || expanded.contains('$')
                || !expanded.to_ascii_lowercase().ends_with(".json")
            {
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

fn parse_json_str(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::from_str(raw.trim_start_matches('\u{FEFF}'))
}

fn is_vision_mode_keyword(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "on" | "off" | "auto" | "cpu" | "gpu" | "yes" | "no"
    )
}

/// 按「一个 flag + 它后面的值」分组（与 Strata 自身 user_args 的语义一致），兼容 `--flag=val`。
fn arg_groups(args: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for a in args {
        let is_flag = a.starts_with("--")
            || (a.starts_with('-')
                && a.len() >= 2
                && !a[1..].starts_with(|c: char| c.is_ascii_digit()));
        if is_flag {
            if a.starts_with("--") {
                if let Some((flag, val)) = a.split_once('=') {
                    if !flag.is_empty() && !val.is_empty() {
                        out.push(vec![flag.to_string(), val.to_string()]);
                        continue;
                    }
                }
            }
            out.push(vec![a.clone()]);
        } else if out.is_empty() {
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

fn flag_value_last(args: &[String], flag: &str) -> Option<String> {
    arg_groups(args)
        .iter()
        .rev()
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
    num.trim()
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(mult))
        .map(|v| v.to_string())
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
    let arch = cfg_arch_lower(cfg);
    let exe_name = exe_basename_lower(cfg);
    let hy4_ctx = |args: &[String], exe_name: &str| -> &'static str {
        let model_arg = flag_value(args, "--model")
            .or_else(|| flag_value(args, "--native"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if model_arg.ends_with(".gguf") || exe_name.contains("hy4-gguf") {
            "--max-context"
        } else {
            "--context"
        }
    };
    match arch.as_str() {
        "qwen4exp_q4_lite" => {
            let model_arg = flag_value(args, "--model")
                .or_else(|| flag_value(args, "--native"))
                .unwrap_or_default()
                .to_ascii_lowercase();
            let gguf = model_arg.ends_with(".gguf");
            let exe = cfg
                .get("exe")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .trim()
                .replace('\\', "/")
                .to_ascii_lowercase();
            let is_explicit_main = !strata_cfg_is_q4_lite_standalone(cfg)
                && (exe == "component:strata"
                    || exe == "component:strata-engine"
                    || exe.starts_with("component:strata-engine/")
                    || exe == "strata"
                    || exe == "strata.exe"
                    || exe.ends_with("/strata")
                    || exe.ends_with("/strata.exe"));
            if gguf || is_explicit_main {
                "--max-context"
            } else {
                "--max-ctx"
            }
        }
        "ling32" | "nemochonk" | "muse-glimmer" | "muse_glimmer" | "glimmer" => "--ctx",
        a if a.starts_with("nemochonk_") => "--ctx",
        "hy4flash" | "hy_v4_flash" | "hy4-flash" | "hy4_flash" | "hy4.1-flash"
        | "hy4.1_flash" | "hy4.1" | "hy4" => hy4_ctx(args, &exe_name),
        "deepseek41" | "dsv41" => "--max-context",
        _ => {
            if strata_cfg_is_hy4_engine(cfg) {
                hy4_ctx(args, &exe_name)
            } else if strata_cfg_is_nemochonk_engine(cfg)
                || strata_cfg_is_glimmer_engine(cfg)
                || exe_name.contains("ling32")
            {
                "--ctx"
            } else if strata_cfg_is_qwen4_engine(cfg) {
                let model_arg = flag_value(args, "--model")
                    .or_else(|| flag_value(args, "--native"))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let is_explicit_main = exe_name == "strata" || exe_name == "strata.exe";
                if model_arg.ends_with(".gguf") || is_explicit_main {
                    "--max-context"
                } else {
                    "--max-ctx"
                }
            } else {
                "--max-context"
            }
        }
    }
}

/// 提取 `exe` 字段的文件名（小写，兼容 Windows 反斜杠），避免父目录名子串误判引擎家族。
fn exe_basename_lower(obj: &serde_json::Map<String, serde_json::Value>) -> String {
    let raw = obj
        .get("exe")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .replace('\\', "/")
        .to_ascii_lowercase();
    raw.rsplit('/').next().unwrap_or("").to_string()
}

/// 已知架构在 `user_args` 未预设 `--kv`/`--kv-dtype` 时，返回对应的默认 KV flag 名；`arch` 缺失时兜底检查 `architecture` 与家族判定。
fn default_kv_flag(cfg: &serde_json::Map<String, serde_json::Value>) -> Option<&'static str> {
    let arch = cfg_arch_lower(cfg);
    let exe_name = exe_basename_lower(cfg);
    match arch.as_str() {
        "inkling2" | "inkling2_loop" => Some("--kv-dtype"),
        "qwen4exp_q4_lite" | "qwen4_moe" | "qwen4exp" | "qwen35moe" | "muse-glimmer"
        | "muse_glimmer" | "glimmer" | "hy4flash" | "hy_v4_flash" | "hy4-flash" | "hy4_flash"
        | "hy4.1-flash" | "hy4.1_flash" | "hy4.1" | "hy4" | "ling32" | "dsv41" | "deepseek41"
        | "nemochonk" => Some("--kv"),
        a if a.starts_with("nemochonk_") => Some("--kv"),
        _ => {
            if strata_cfg_is_inkling_engine(cfg) || exe_name.contains("inkling") {
                Some("--kv-dtype")
            } else if strata_cfg_is_hy4_engine(cfg)
                || strata_cfg_is_nemochonk_engine(cfg)
                || strata_cfg_is_glimmer_engine(cfg)
                || strata_cfg_is_dsv41_engine(cfg)
                || strata_cfg_is_qwen4_engine(cfg)
                || exe_name.contains("ling32")
            {
                Some("--kv")
            } else {
                None
            }
        }
    }
}

fn gpu_value_to_string(v: &serde_json::Value) -> Option<String> {
    if let Some(n) = v.as_u64() {
        return Some(n.to_string());
    }
    if let Some(s) = v.as_str() {
        let t = s.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(arr) = v.as_array() {
        let parts: Vec<String> = arr
            .iter()
            .filter_map(|x| x.as_u64().map(|n| n.to_string()))
            .collect();
        if !parts.is_empty() {
            return Some(parts.join(","));
        }
    }
    None
}

/// 读运行配置里的实际引擎参数（args + user_args + 顶层字段），映射回启动器 UI 的字段。
pub fn load_strata_params_from_config(path: &Path) -> Option<StrataTuneParams> {
    let raw = std::fs::read_to_string(path).ok()?;
    let mut v = parse_json_str(&raw).ok()?;
    // 读入时先做内存级迁移（不落盘）：旧 --parallel / 顶层 parallel 归一到 --batch，旧 exe/env 按 0.2.34 语义看待
    migrate_legacy_qwen4_config_value(&mut v);
    let args = json_arg_list(v.get("args"));
    let user = json_arg_list(v.get("user_args"));
    let eff = effective_args(&args, &user);

    let mut p = StrataTuneParams::default();
    if let Some(v) = STRATA_CTX_FLAGS
        .iter()
        .find_map(|flag| flag_value(&user, flag))
        .or_else(|| STRATA_CTX_FLAGS.iter().find_map(|flag| flag_value(&args, flag)))
    {
        p.context = ctx_tokens_label(&v);
    }
    // Strata 0.2.34：Qwen4 固定走主引擎，并发槽存在主引擎 --batch N 里；兼容读旧 --parallel 与顶层 parallel
    let is_qwen4_main = v.as_object().is_some_and(|o| {
        strata_cfg_is_qwen4_engine(o) && !strata_cfg_is_inkling_engine(o)
    });
    p.parallel = if is_qwen4_main {
        flag_value(&eff, "--batch").unwrap_or_default()
    } else {
        flag_value(&eff, "--parallel").unwrap_or_default()
    };
    if let Some(v) = STRATA_KV_FLAGS
        .iter()
        .find_map(|flag| flag_value(&user, flag))
        .or_else(|| STRATA_KV_FLAGS.iter().find_map(|flag| flag_value(&args, flag)))
    {
        p.kv = v;
    }
    let cli_drafting = flag_value(&eff, "--drafting");
    let raw_drafting = cli_drafting
        .clone()
        .or_else(|| v.get("drafting").and_then(|s| s.as_str()).map(str::to_string))
        .unwrap_or_default();
    // Strata 0.2.47 (#12332)：旧 setup.py 曾在已启用 DMTP-5 的 NemoChonk 配置里误写占位 "drafting": "off"
    let is_nemochonk_cfg = v.as_object().is_some_and(strata_cfg_is_nemochonk_engine);
    let user_explicit_off = v
        .get("ui_drafting_off")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let has_nemochonk_dmtp5 = v
        .get("nemochonk_dmtp5")
        .and_then(|s| s.as_str())
        .is_some_and(|s| !s.trim().is_empty())
        || flag_value(&eff, "--dmtp5").is_some_and(|s| !s.trim().is_empty())
        || flag_value(&eff, "--spec-pack").is_some_and(|s| !s.trim().is_empty())
        || flag_value(&eff, "--mtp-dir").is_some_and(|s| !s.trim().is_empty())
        || flag_value(&eff, "--mtp-gguf").is_some_and(|s| !s.trim().is_empty());
    p.drafting = if is_nemochonk_cfg
        && cli_drafting.is_none()
        && !user_explicit_off
        && raw_drafting.trim().eq_ignore_ascii_case("off")
        && has_nemochonk_dmtp5
    {
        String::new()
    } else {
        raw_drafting
    };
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
    p.kv_resident = flag_value(&eff, "--kv-resident")
        .or_else(|| {
            v.get("kv_resident").and_then(|val| match val {
                serde_json::Value::Number(n) => Some(n.to_string()),
                serde_json::Value::String(s) => {
                    let t = s.trim();
                    (!t.is_empty()).then(|| t.to_string())
                }
                _ => None,
            })
        })
        .unwrap_or_default();
    p.gpu = flag_value(&eff, "--gpu")
        .or_else(|| v.get("gpu").and_then(gpu_value_to_string))
        .unwrap_or_default();
    p.idle_unload = flag_value(&eff, "--idle-unload")
        .and_then(|s| s.parse::<u64>().ok())
        .map(|secs| secs.div_ceil(60).to_string())
        .or_else(|| {
            v.get("idle_unload_s")
                .and_then(|x| x.as_u64())
                .map(|secs| secs.div_ceil(60).to_string())
        })
        .or_else(|| {
            v.get("idle_unload_minutes")
                .and_then(|x| x.as_u64())
                .map(|n| n.to_string())
        })
        .unwrap_or_default();
    p.lazy_load = v.get("lazy_load").and_then(|x| x.as_bool()).unwrap_or(false);
    if let Some(env_obj) = v.get("env").and_then(|x| x.as_object()) {
        // STRATA_QWEN4_ON_MAIN 自 Strata 0.2.34 起彻底退役：不再读回 qwen4_route，p.qwen4_route 恒为空
        if let Some(val) = env_obj.get("STRATA_RAM_KEEP_GIB") {
            let s = match val {
                serde_json::Value::String(s) => s.trim().to_string(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            if !s.is_empty() {
                p.ram_keep_gib = s;
            }
        }
    }
    p.thinking = v
        .get("thinking")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .or_else(|| flag_value(&eff, "--thinking").map(|s| s.to_ascii_lowercase()))
        .unwrap_or_default();
    let eff_shape = v.as_object().map(strata_cfg_effort_shape).unwrap_or("");
    p.effort = v
        .get("effort")
        .and_then(|s| s.as_str())
        .and_then(|s| crate::model_store::normalize_effort_for_strata_shape(s, eff_shape))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            flag_value(&eff, "--effort").and_then(|s| {
                crate::model_store::normalize_effort_for_strata_shape(&s, eff_shape)
            })
        })
        .unwrap_or_default();
    Some(p)
}

/// 把启动参数写进运行配置的 `user_args`（Strata 官方给手工修改留的覆盖层），
/// 引擎下次启动按 user_args 覆盖 args 生效；若用户明确清空了原本写在 `args` 里的可调开关，也一并从 `args` 移除。
/// 返回“这份脚本形态没有对应引擎开关、没能写入”的参数名。
fn strata_cfg_is_q4_lite_standalone(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    let exe = obj
        .get("exe")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .replace('\\', "/")
        .to_ascii_lowercase();
    exe == "strata-q4-lite"
        || exe == "strata-q4-lite.exe"
        || exe.contains("strata-q4-lite/strata-q4-lite")
        || exe.ends_with("/strata-q4-lite")
        || exe.ends_with("/strata-q4-lite.exe")
}

fn cfg_arch_lower(obj: &serde_json::Map<String, serde_json::Value>) -> String {
    obj.get("arch")
        .and_then(|a| a.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("architecture")
                .and_then(|a| a.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn strata_cfg_is_qwen4_engine(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    if strata_cfg_is_hy4_engine(obj)
        || strata_cfg_is_glimmer_engine(obj)
        || strata_cfg_is_dsv41_engine(obj)
        || strata_cfg_is_nemochonk_engine(obj)
        || strata_cfg_is_non_inkling_shape(obj)
    {
        return false;
    }
    let arch = cfg_arch_lower(obj);
    let exe_name = exe_basename_lower(obj);
    if matches!(arch.as_str(), "qwen4exp_q4_lite" | "qwen4_moe")
        || exe_name.contains("strata-q4-lite")
    {
        return true;
    }
    if [
        "qwen4_mtp",
        "qwen4_mtp_mode",
        "qwen4_mtp_spec",
        "qwen4_ple",
        "qwen4_loop",
        "qwen4_ngram",
    ]
    .iter()
    .any(|k| obj.contains_key(*k))
    {
        return true;
    }
    for k in ["family", "model_name"] {
        if obj
            .get(k)
            .and_then(|s| s.as_str())
            .is_some_and(|s| s.to_ascii_lowercase().contains("qwen4"))
        {
            return true;
        }
    }
    let args = json_arg_list(obj.get("args"));
    let user = json_arg_list(obj.get("user_args"));
    let eff = effective_args(&args, &user);
    flag_value(&eff, "--ple-gguf").is_some_and(|p| p.to_ascii_lowercase().contains("qwen4"))
}

/// 判断运行配置 JSON 是否仍指向独立的 `strata-q4-lite` 二进制（而非 Strata 0.2.32+ 主引擎 `strata`）。
pub fn strata_cfg_uses_legacy_q4_lite(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(v) = parse_json_str(&raw) else {
        return false;
    };
    v.as_object()
        .is_some_and(strata_cfg_is_q4_lite_standalone)
}

fn strata_cfg_is_nemochonk_engine(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    let arch = cfg_arch_lower(obj);
    let exe_name = exe_basename_lower(obj);
    if arch == "nemochonk" || arch.starts_with("nemochonk_") || exe_name.contains("nemochonk") {
        return true;
    }
    [
        "nemochonk_dmtp5",
        "nemochonk_vision",
        "nemochonk_vision_device",
        "nemochonk_tier",
    ]
    .iter()
    .any(|k| obj.contains_key(*k))
}

fn strata_cfg_is_glimmer_engine(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    let arch = cfg_arch_lower(obj);
    let exe_name = exe_basename_lower(obj);
    let family = obj
        .get("family")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if arch.contains("glimmer") || exe_name.contains("glimmer") || family == "glimmer" {
        return true;
    }
    ["glimmer_mmproj", "glimmer_vision_device", "glimmer_draft"]
        .iter()
        .any(|k| obj.contains_key(*k))
}

fn strata_cfg_is_dsv41_engine(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    let arch = cfg_arch_lower(obj);
    let exe_name = exe_basename_lower(obj);
    let family = obj
        .get("family")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if matches!(arch.as_str(), "deepseek41" | "dsv41")
        || matches!(family.as_str(), "dsv41" | "deepseek41")
        || exe_name.contains("dsv41")
        || exe_name.contains("deepseek41")
    {
        return true;
    }
    [
        "dsv41_engram",
        "dsv41_dspark",
        "dsv41_mmproj",
        "dsv41_vision_device",
    ]
    .iter()
    .any(|k| obj.contains_key(*k))
}

fn strata_cfg_is_hy4_engine(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    let arch = cfg_arch_lower(obj);
    let exe_raw = obj
        .get("exe")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let exe_name = exe_raw.rsplit('/').next().unwrap_or("");
    let family = obj
        .get("family")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mname = obj
        .get("model_name")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if matches!(
        arch.as_str(),
        "hy4flash" | "hy_v4_flash" | "hy4-flash" | "hy4_flash" | "hy4.1-flash" | "hy4.1_flash" | "hy4.1" | "hy4"
    ) || matches!(
        family.as_str(),
        "hy4-flash" | "hy4_flash" | "hy4flash" | "hy4.1-flash" | "hy4.1_flash" | "hy4.1" | "hy4"
    ) || exe_name.contains("hy4")
        || mname.contains("hy4.1-flash")
        || mname.contains("hy4.1_flash")
        || mname.contains("hy4-flash")
        || mname.contains("hy4_flash")
        || mname.contains("hy4flash")
    {
        return true;
    }
    ["hy4_engram", "hy4_engram_quant", "hy4_dfly", "hy4_vision", "hy4_gguf_build"]
        .iter()
        .any(|k| obj.contains_key(*k))
}

fn strata_cfg_is_inkling_engine(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    let arch = cfg_arch_lower(obj);
    let exe_name = exe_basename_lower(obj);
    arch.contains("inkling") || exe_name.contains("inkling")
}

fn strata_cfg_is_non_inkling_shape(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    let arch = cfg_arch_lower(obj);
    let exe_name = exe_basename_lower(obj);
    strata_cfg_is_glimmer_engine(obj)
        || strata_cfg_is_dsv41_engine(obj)
        || strata_cfg_is_hy4_engine(obj)
        || strata_cfg_is_nemochonk_engine(obj)
        || arch == "ling32"
        || exe_name.contains("ling32")
}

fn strata_cfg_effort_shape(obj: &serde_json::Map<String, serde_json::Value>) -> &'static str {
    if strata_cfg_is_glimmer_engine(obj) {
        "glimmer"
    } else if strata_cfg_is_dsv41_engine(obj) {
        "dsv41"
    } else if strata_cfg_is_hy4_engine(obj) {
        "hy4"
    } else if strata_cfg_is_nemochonk_engine(obj) {
        "nemochonk"
    } else {
        ""
    }
}

fn incompatible_user_flags_for(
    obj: &serde_json::Map<String, serde_json::Value>,
) -> &'static [&'static str] {
    // `--vram-reserve` 是旧 strata-q4-lite 专属 flag，主引擎不认识；
    // Strata 0.2.38–0.2.46 在 shape 引擎（glimmer/dsv41/hy4/nemochonk/ling32）上拒绝 `--prompt-cache-spread`；
    // Strata 0.2.45+ 中 nemochonk 与 hy4-flash 已支持 `--kv-resident`，不再剥离。
    if strata_cfg_is_nemochonk_engine(obj) || strata_cfg_is_hy4_engine(obj) {
        &[
            "--kv-offload",
            "--turbo",
            "--turbo-max",
            "--fast-kernels",
            "--kv-prealloc",
            "--prompt-cache-spread",
            "--vram-reserve",
        ]
    } else if strata_cfg_is_q4_lite_standalone(obj) || strata_cfg_is_non_inkling_shape(obj) {
        &[
            "--kv-offload",
            "--kv-resident",
            "--turbo",
            "--turbo-max",
            "--fast-kernels",
            "--kv-prealloc",
            "--prompt-cache-spread",
            "--vram-reserve",
        ]
    } else if strata_cfg_is_qwen4_engine(obj) && !strata_cfg_is_inkling_engine(obj) {
        &[
            "--kv-offload",
            "--turbo",
            "--turbo-max",
            "--fast-kernels",
            "--kv-prealloc",
            "--vram-reserve",
        ]
    } else if strata_cfg_is_inkling_engine(obj) {
        &["--prompt-cache-spread"]
    } else {
        &[]
    }
}

/// 归一化 exe 字段后判断是否指向已退役的独立 `strata-q4-lite` 二进制文件。
/// 注意：Strata 0.2.34–0.2.37 退役的是独立二进制 `strata-q4-lite(.exe)`（含
/// `component:strata-q4-lite/strata-q4-lite` 显式程序引用），而 **不是** 组件引用
/// `component:strata-q4-lite` 本身——后者在 0.2.37 中仍指向 `components/shapes/q4_lite/engine/0.1.89/strata.exe`
/// （主 `components/engine/` 在 Windows/Linux 仍停留在 `0.1.84`，若误改成 `component:strata` 会悄悄降级）。
fn exe_is_legacy_q4_lite(exe: &str) -> bool {
    let norm = exe.trim().replace('\\', "/").to_ascii_lowercase();
    if norm == "component:strata-q4-lite" {
        return false;
    }
    let base = norm.rsplit('/').next().unwrap_or("");
    base == "strata-q4-lite" || base == "strata-q4-lite.exe"
}

/// 旧独立 `strata-q4-lite` 二进制 → 新版对应的 `strata` 入口：
/// - `component:strata-q4-lite/strata-q4-lite(.exe)` → `component:strata-q4-lite`
///   （保留 `q4_lite` 形状组件引用，避免在 0.2.37 下把 Qwen4 `0.1.89` 误降级到主目录 `0.1.84`）；
/// - 裸文件名或绝对路径 `.../strata-q4-lite(.exe)` → `.../strata(.exe)`。
fn migrated_strata_exe(exe: &str) -> String {
    let trimmed = exe.trim();
    let norm = trimmed.replace('\\', "/").to_ascii_lowercase();
    if norm.starts_with("component:strata-q4-lite/") {
        return "component:strata-q4-lite".to_string();
    }
    let base = norm.rsplit('/').next().unwrap_or("");
    if base == "strata-q4-lite" || base == "strata-q4-lite.exe" {
        let suffix = if base.ends_with(".exe") { "strata.exe" } else { "strata" };
        if let Some(idx) = trimmed.rfind(['/', '\\']) {
            return format!("{}{}", &trimmed[..=idx], suffix);
        }
        return suffix.to_string();
    }
    "component:strata-q4-lite".to_string()
}

/// Strata 0.2.34+ 旧配置值的原地迁移（不碰磁盘，供读路径与写路径共用）：
/// - `exe: "component:strata-q4-lite/strata-q4-lite(.exe)"` → `"component:strata-q4-lite"`（保留 0.2.37 的 q4_lite 组件版本，避免降级到旧 `0.1.84`）；
/// - `exe: ".../strata-q4-lite(.exe)"` → `".../strata(.exe)"`；
/// - `env.STRATA_QWEN4_ON_MAIN` 直接删键（env 删空后连 `env` 一起移除）；
/// - Qwen4 主引擎：旧 `--parallel N` → `--batch N`，顶层 `"parallel": N` → 主引擎 `--batch N`（显式已有 --batch 时不重复写）；
/// - Qwen4 主引擎：剥离旧 `--vram-reserve`（保留 `--vram-reserve-mib`）；
/// - `drafting` 与 `qwen4_mtp_mode` 不一致时以 `drafting` 为准同步（与保存语义一致）；
/// - 仅对含 `args` 数组的 Strata 运行配置生效，其他 JSON 原样不动。返回是否发生改动。
pub(crate) fn migrate_legacy_qwen4_config_value(v: &mut serde_json::Value) -> bool {
    let Some(obj) = v.as_object_mut() else {
        return false;
    };
    if !obj.get("args").is_some_and(|a| a.is_array()) {
        return false;
    }
    let mut changed = false;
    let was_legacy_exe = obj
        .get("exe")
        .and_then(|s| s.as_str())
        .is_some_and(exe_is_legacy_q4_lite);
    if was_legacy_exe {
        let new_exe = obj
            .get("exe")
            .and_then(|s| s.as_str())
            .map(migrated_strata_exe)
            .unwrap_or_else(|| "component:strata-q4-lite".to_string());
        obj.insert("exe".to_string(), serde_json::Value::String(new_exe));
        // 旧 strata-q4-lite 只服务 Qwen4；若旧配置只靠 exe 标识型号（arch 为空），迁移后补回 arch，
        // 否则后续按主引擎规则保存/修复时会把 Qwen4 误判成其他兼容引擎，放回不支持的 --kv-offload/--turbo。
        let arch_missing = obj
            .get("arch")
            .and_then(|a| a.as_str())
            .is_none_or(|a| a.trim().is_empty());
        if arch_missing {
            obj.insert(
                "arch".to_string(),
                serde_json::Value::String("qwen4exp_q4_lite".to_string()),
            );
        }
        changed = true;
    }
    let is_q4_main = was_legacy_exe
        || (strata_cfg_is_qwen4_engine(obj) && !strata_cfg_is_inkling_engine(obj));

    // 1) 退役环境变量：STRATA_QWEN4_ON_MAIN（其余 env 键原样保留）
    let mut env_touched = false;
    if let Some(env_map) = obj.get_mut("env").and_then(|x| x.as_object_mut()) {
        if env_map.remove("STRATA_QWEN4_ON_MAIN").is_some() {
            changed = true;
            env_touched = true;
        }
    }
    if env_touched
        && obj
            .get("env")
            .and_then(|x| x.as_object())
            .is_some_and(|m| m.is_empty())
    {
        obj.remove("env");
    }

    let args = json_arg_list(obj.get("args"));
    let user = json_arg_list(obj.get("user_args"));
    let mut base_groups = arg_groups(&args);
    let mut user_groups = arg_groups(&user);
    let mut base_changed = false;
    let mut user_changed = false;

    if is_q4_main {
        // 2) 旧并发 flag --parallel → 主引擎 --batch（同层已有 --batch 时直接丢弃旧 --parallel）
        let rename_parallel = |groups: &mut Vec<Vec<String>>, present: bool, batch: bool| -> bool {
            if !present {
                return false;
            }
            if batch {
                groups.retain(|g| group_flag(g) != Some("--parallel"));
            } else {
                for g in groups.iter_mut() {
                    if group_flag(g) == Some("--parallel") {
                        g[0] = "--batch".to_string();
                    }
                }
            }
            true
        };
        if rename_parallel(&mut base_groups, flag_present(&args, "--parallel"), flag_present(&args, "--batch")) {
            base_changed = true;
        }
        if rename_parallel(&mut user_groups, flag_present(&user, "--parallel"), flag_present(&user, "--batch")) {
            user_changed = true;
        }

        // 3) 顶层 "parallel": N → --batch N（仅当生效参数里还没有 --batch 时补写进基础 args）
        let top_parallel = obj.get("parallel").and_then(|x| match x {
            serde_json::Value::Number(n) => Some(n.to_string()),
            serde_json::Value::String(s) => {
                let t = s.trim();
                (!t.is_empty()).then(|| t.to_string())
            }
            _ => None,
        });
        if let Some(raw_par) = top_parallel {
            obj.remove("parallel");
            changed = true;
            if let Ok(n) = raw_par.parse::<u32>() {
                if n >= 1 {
                    let has_batch = base_groups.iter().any(|g| group_flag(g) == Some("--batch"))
                        || user_groups.iter().any(|g| group_flag(g) == Some("--batch"));
                    if !has_batch {
                        base_groups.push(vec!["--batch".to_string(), n.to_string()]);
                        base_changed = true;
                    }
                }
            }
        }

        // 4) 旧 strata-q4-lite 专属 --vram-reserve（GiB）主引擎不认：若该层没有 --vram-reserve-mib，
        //    把数值原样转成 --vram-reserve-mib 保留用户设定，否则直接剥离（--vram-reserve-mib 不动）。
        let convert_vram_reserve =
            |groups: &mut Vec<Vec<String>>, layer_changed: &mut bool| {
                let has_mib = groups
                    .iter()
                    .any(|g| group_flag(g) == Some("--vram-reserve-mib"));
                let mut replaced = false;
                if !has_mib {
                    for g in groups.iter_mut() {
                        if group_flag(g) == Some("--vram-reserve")
                            && g.len() >= 2
                            && !g[1].trim().is_empty()
                            && g[1].trim().chars().all(|c| c.is_ascii_digit())
                        {
                            g[0] = "--vram-reserve-mib".to_string();
                            replaced = true;
                        }
                    }
                }
                let before = groups.len();
                groups.retain(|g| group_flag(g) != Some("--vram-reserve"));
                *layer_changed |= replaced || groups.len() != before;
            };
        convert_vram_reserve(&mut base_groups, &mut base_changed);
        convert_vram_reserve(&mut user_groups, &mut user_changed);
    }

    let to_values = |gs: &[Vec<String>]| -> Vec<serde_json::Value> {
        gs.iter()
            .flatten()
            .map(|s| serde_json::Value::String(s.clone()))
            .collect()
    };
    if base_changed {
        let flat = to_values(&base_groups);
        obj.insert("args".to_string(), serde_json::Value::Array(flat.clone()));
        if obj.contains_key("args_written") {
            obj.insert("args_written".to_string(), serde_json::Value::Array(flat));
        }
        changed = true;
    }
    if user_changed {
        let flat = to_values(&user_groups);
        obj.insert("user_args".to_string(), serde_json::Value::Array(flat));
        changed = true;
    }

    // 5) drafting ↔ qwen4_mtp_mode 同步（off→off / mtp→on / auto|dflash2→auto）
    if let (Some(dr), Some(mode)) = (
        obj.get("drafting")
            .and_then(|s| s.as_str())
            .map(|s| s.trim().to_ascii_lowercase()),
        obj.get("qwen4_mtp_mode")
            .and_then(|s| s.as_str())
            .map(|s| s.trim().to_ascii_lowercase()),
    ) {
        let want = match dr.as_str() {
            "off" => Some("off"),
            "mtp" => Some("on"),
            "auto" | "dflash2" => Some("auto"),
            _ => None,
        };
        if let Some(want) = want {
            if want != mode {
                obj.insert(
                    "qwen4_mtp_mode".to_string(),
                    serde_json::Value::String(want.to_string()),
                );
                changed = true;
            }
        }
    }

    // 6) Strata 0.2.37+ effort 按家族规范化（主引擎/Qwen4 仅 off/low/high/xhigh；保留 Glimmer medium、DSV41 none/medium/max、NemoChonk max）
    if let Some(ef) = obj.get("effort").and_then(|s| s.as_str()) {
        let norm = crate::model_store::normalize_effort_for_strata_shape(
            ef,
            strata_cfg_effort_shape(obj),
        )
        .unwrap_or_default();
        if !norm.is_empty() && norm != ef.trim() {
            obj.insert("effort".to_string(), serde_json::Value::String(norm));
            changed = true;
        }
    }

    changed
}

/// 把旧 Strata 0.2.33 及更早的运行配置就地迁移到 0.2.34 语义：先在同目录留一份 `*.bak`（已有 .bak 不覆盖，
/// 保住最初旧配置），再用原子写（临时文件 + rename）更新 JSON。返回是否落盘成功。
pub(crate) fn migrate_legacy_qwen4_config(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(mut v) = parse_json_str(&raw) else {
        return false;
    };
    if !migrate_legacy_qwen4_config_value(&mut v) {
        return false;
    }
    let mut bak_os = path.as_os_str().to_os_string();
    bak_os.push(".bak");
    let bak = std::path::PathBuf::from(bak_os);
    if !bak.exists() && std::fs::copy(path, &bak).is_err() {
        return false;
    }
    let Ok(out) = serde_json::to_string_pretty(&v) else {
        return false;
    };
    crate::config::atomic_write(path, format!("{}\n", out).as_bytes()).is_ok()
}

/// 将用户修改后的通用参数写入 `strata-*.json`（`user_args` 与顶层字段）。
pub fn save_strata_params_to_config(
    path: &Path,
    p: &StrataTuneParams,
) -> std::io::Result<Vec<String>> {
    let raw = std::fs::read_to_string(path)?;
    let mut v = parse_json_str(&raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    // 只改真正的 Strata 运行配置：脚本里的 --config 可能指向任意 JSON，
    // 没有 args 数组就不当配置文件改（避免误伤别人的 JSON）。
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是 Strata 运行配置（缺少 args 数组）",
        ));
    }
    // Strata 0.2.34：先把旧配置值迁到新语义（exe / env / --parallel→--batch / 顶层 parallel / --vram-reserve），再按表单写回
    migrate_legacy_qwen4_config_value(&mut v);
    let obj = v.as_object_mut().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "运行配置不是 JSON 对象")
    })?;
    let args = json_arg_list(obj.get("args"));
    let user = json_arg_list(obj.get("user_args"));
    let eff = effective_args(&args, &user);
    let mut base_groups = arg_groups(&args);
    let mut base_changed = false;
    let mut groups = arg_groups(&user);
    let mut ignored: Vec<String> = Vec::new();
    let clear_base = |base: &mut Vec<Vec<String>>, changed: &mut bool, flag: &str| {
        let before = base.len();
        base.retain(|g| group_flag(g) != Some(flag));
        if base.len() != before {
            *changed = true;
        }
    };
    // Strata 0.2.34 起 Qwen4 全系（含 AMD）固定走主引擎 strata：并发槽写主引擎的 --batch N；其他引擎仍写 --parallel
    let is_qwen4_main_concurrency = strata_cfg_is_qwen4_engine(obj) && !strata_cfg_is_inkling_engine(obj);

    // 上下文：先校验再修改，非法值保留原配置不动
    let ctx_trim = p.context.trim();
    if ctx_trim.is_empty() {
        for flag in STRATA_CTX_FLAGS {
            set_group(&mut groups, flag, None);
        }
    } else if let Some(num) = ctx_label_tokens(ctx_trim).filter(|n| n != "0") {
        for flag in STRATA_CTX_FLAGS {
            set_group(&mut groups, flag, None);
        }
        let flag = STRATA_CTX_FLAGS
            .iter()
            .find(|f| flag_present(&eff, f))
            .copied()
            .unwrap_or_else(|| default_ctx_flag(obj, &eff));
        set_group(&mut groups, flag, Some(num));
    } else {
        ignored.push("上下文".to_string());
    }

    // 并行槽：Qwen4 主引擎写 --batch N（并清掉旧 --parallel）；Inkling 等仍用 --parallel
    let par = p.parallel.trim();
    if is_qwen4_main_concurrency {
        set_group(&mut groups, "--parallel", None);
        clear_base(&mut base_groups, &mut base_changed, "--parallel");
        set_group(&mut groups, "--batch", None);
        if !par.is_empty() {
            if par.parse::<u32>().is_ok_and(|n| n >= 1) {
                set_group(&mut groups, "--batch", Some(par.to_string()));
            } else {
                ignored.push("并行槽".to_string());
            }
        } else {
            clear_base(&mut base_groups, &mut base_changed, "--batch");
        }
    } else {
        set_group(&mut groups, "--parallel", None);
        if !par.is_empty() {
            if par.parse::<u32>().is_ok_and(|n| n >= 1) {
                set_group(&mut groups, "--parallel", Some(par.to_string()));
            } else {
                ignored.push("并行槽".to_string());
            }
        } else {
            clear_base(&mut base_groups, &mut base_changed, "--parallel");
        }
    }

    // KV 格式：先校验/归一化再改写，非法或不支持档位保留原有配置不动；
    // NemoChonk 0.2.47+ 归一化别名（int8/q8→q8_0, int4/q4→q4_0, e4m3/f8_e4m3→fp8）并拒绝不支持档位。
    let kv = p.kv.trim();
    if kv.is_empty() {
        for flag in STRATA_KV_FLAGS {
            set_group(&mut groups, flag, None);
            clear_base(&mut base_groups, &mut base_changed, flag);
        }
    } else {
        let is_nemochonk_kv = strata_cfg_is_nemochonk_engine(obj);
        let norm_kv: Option<String> = if is_nemochonk_kv {
            match kv.to_ascii_lowercase().as_str() {
                "bf16" | "q8_0" | "q4_0" | "fp8" => Some(kv.to_ascii_lowercase()),
                "int8" | "q8" => Some("q8_0".to_string()),
                "int4" | "q4" => Some("q4_0".to_string()),
                "e4m3" | "f8_e4m3" => Some("fp8".to_string()),
                _ => None,
            }
        } else {
            Some(kv.to_string())
        };
        let target_kv = STRATA_KV_FLAGS
            .iter()
            .copied()
            .find(|f| flag_present(&eff, f))
            .or_else(|| default_kv_flag(obj));
        match (target_kv, norm_kv) {
            (Some(flag), Some(val)) => {
                for f in STRATA_KV_FLAGS {
                    set_group(&mut groups, f, None);
                }
                set_group(&mut groups, flag, Some(val));
            }
            _ => ignored.push("KV 缓存".to_string()),
        }
    }

    // 草稿开关（引擎只认 --draft off；“强制开启”交给引擎默认/配置，不能硬写 on）
    match p.draft.trim() {
        "off" => set_group(&mut groups, "--draft", Some("off".to_string())),
        "on" => ignored.push("Inkling 草稿（强制开启）".to_string()),
        _ => {
            set_group(&mut groups, "--draft", None);
            clear_base(&mut base_groups, &mut base_changed, "--draft");
        }
    }

    let is_q4_standalone = strata_cfg_is_q4_lite_standalone(obj);
    let is_qwen4 = strata_cfg_is_qwen4_engine(obj);
    let is_nemochonk = strata_cfg_is_nemochonk_engine(obj);
    let is_hy4 = strata_cfg_is_hy4_engine(obj);
    let is_other_shape = strata_cfg_is_non_inkling_shape(obj);
    let allow_inkling_flags = strata_cfg_is_inkling_engine(obj)
        || (!is_q4_standalone && !is_qwen4 && !is_nemochonk && !is_hy4 && !is_other_shape);
    // Strata 0.2.45+：Qwen4 主引擎、NemoChonk（全 4 后端）与 Hy4.1-Flash 均支持 `--kv-resident`（含 `0` = 显式禁用自动常驻）
    let allow_kv_resident = !is_q4_standalone && (is_nemochonk || is_hy4 || !is_other_shape);
    // Strata 0.2.38–0.2.47 在全部 shape 引擎（glimmer/dsv41/hy4/nemochonk/ling32/inkling2）上均拒绝 --prompt-cache-spread
    if is_other_shape || is_nemochonk || is_hy4 || strata_cfg_is_inkling_engine(obj) {
        set_group(&mut groups, "--prompt-cache-spread", None);
        clear_base(&mut base_groups, &mut base_changed, "--prompt-cache-spread");
    }

    // 加速模式：--turbo / --turbo-max 互斥（仅 Inkling / 兼容引擎支持，q4-lite 会报 unknown option）
    set_group(&mut groups, "--turbo", None);
    set_group(&mut groups, "--turbo-max", None);
    clear_base(&mut base_groups, &mut base_changed, "--turbo");
    clear_base(&mut base_groups, &mut base_changed, "--turbo-max");
    if allow_inkling_flags {
        match p.turbo.trim() {
            "turbo" => groups.push(vec!["--turbo".to_string()]),
            "turbo-max" => groups.push(vec!["--turbo-max".to_string()]),
            _ => {}
        }
    } else if !p.turbo.trim().is_empty() {
        ignored.push("专家剪枝加速 (--turbo)".to_string());
    }

    // 独立布尔开关（仅 Inkling 等支持的引擎保留）
    for (flag, on) in [
        ("--fast-kernels", p.fast_kernels),
        ("--kv-prealloc", p.kv_prealloc),
    ] {
        set_group(&mut groups, flag, None);
        clear_base(&mut base_groups, &mut base_changed, flag);
        if allow_inkling_flags {
            if on {
                groups.push(vec![flag.to_string()]);
            }
        } else if on {
            ignored.push(flag.to_string());
        }
    }

    // KV 卸载策略 & 流式 KV 常驻显存
    set_group(&mut groups, "--kv-offload", None);
    clear_base(&mut base_groups, &mut base_changed, "--kv-offload");
    let kvo = p.kv_offload.trim();
    if allow_inkling_flags {
        if !kvo.is_empty() {
            set_group(&mut groups, "--kv-offload", Some(kvo.to_string()));
        }
    } else if !kvo.is_empty() {
        ignored.push("KV 卸载 (--kv-offload)".to_string());
    }
    let kvr = p.kv_resident.trim();
    if allow_kv_resident {
        if kvr.is_empty() {
            set_group(&mut groups, "--kv-resident", None);
            clear_base(&mut base_groups, &mut base_changed, "--kv-resident");
            obj.remove("kv_resident");
        } else if let Some(tokens) = ctx_label_tokens(kvr) {
            set_group(&mut groups, "--kv-resident", Some(tokens.clone()));
            clear_base(&mut base_groups, &mut base_changed, "--kv-resident");
            if obj.contains_key("kv_resident") {
                if let Ok(n) = tokens.parse::<u64>() {
                    obj.insert("kv_resident".to_string(), serde_json::Value::from(n));
                }
            }
        } else {
            ignored.push("流式 KV 常驻 (--kv-resident)".to_string());
        }
    } else {
        set_group(&mut groups, "--kv-resident", None);
        clear_base(&mut base_groups, &mut base_changed, "--kv-resident");
        obj.remove("kv_resident");
        if !kvr.is_empty() {
            ignored.push("流式 KV 常驻 (--kv-resident)".to_string());
        }
    }

    // 按需延迟加载（server.py 顶层 lazy_load 布尔字段）
    if p.lazy_load {
        obj.insert("lazy_load".to_string(), serde_json::Value::Bool(true));
    } else if obj.contains_key("lazy_load") {
        obj.insert("lazy_load".to_string(), serde_json::Value::Bool(false));
    }

    // 顶层 gpu 字段（支持单卡整数 0 或多卡逗号分隔如 "0,1"）
    let gpu_s = p.gpu.trim();
    if !gpu_s.is_empty() {
        if let Ok(n) = gpu_s.parse::<u64>() {
            obj.insert("gpu".to_string(), serde_json::Value::from(n));
            set_group(&mut groups, "--gpu", None);
            clear_base(&mut base_groups, &mut base_changed, "--gpu");
        } else if gpu_s
            .split(',')
            .all(|part| !part.trim().is_empty() && part.trim().parse::<u64>().is_ok())
        {
            let norm_gpu: String = gpu_s
                .split(',')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join(",");
            obj.insert("gpu".to_string(), serde_json::Value::String(norm_gpu.clone()));
            set_group(&mut groups, "--gpu", Some(norm_gpu));
        } else {
            ignored.push("GPU 设备 (--gpu)".to_string());
        }
    } else {
        obj.remove("gpu");
        set_group(&mut groups, "--gpu", None);
        clear_base(&mut base_groups, &mut base_changed, "--gpu");
    }

    // 空闲自动卸载：Strata 0.2.44+ `serve/server.py` 仅认顶层 `idle_unload_s`（秒），同步移除旧键 `idle_unload_minutes`；
    // 非 60 整数倍原样保存时（mins == orig.div_ceil(60)）保留原秒数；非法值不抹掉原有配置。
    let idle_s = p.idle_unload.trim();
    if idle_s.is_empty() {
        set_group(&mut groups, "--idle-unload", None);
        clear_base(&mut base_groups, &mut base_changed, "--idle-unload");
        obj.remove("idle_unload_s");
        obj.remove("idle_unload_minutes");
    } else if let Ok(mins) = idle_s.parse::<u64>() {
        set_group(&mut groups, "--idle-unload", None);
        clear_base(&mut base_groups, &mut base_changed, "--idle-unload");
        let prev_secs = flag_value(&eff, "--idle-unload")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .or_else(|| obj.get("idle_unload_s").and_then(|x| x.as_u64()));
        obj.remove("idle_unload_minutes");
        let new_secs = if prev_secs.is_some_and(|s| s.div_ceil(60) == mins) {
            prev_secs.unwrap()
        } else {
            mins.saturating_mul(60)
        };
        obj.insert(
            "idle_unload_s".to_string(),
            serde_json::Value::from(new_secs),
        );
    } else {
        ignored.push("空闲卸载 (idle_unload_s)".to_string());
    }

    // 顶层 drafting 字段（Strata 0.2.29+ Qwen4 等运行配置原生支持 mtp / dflash2 / auto / off）
    let dr_low = p.drafting.trim().to_ascii_lowercase();
    let supports_top_drafting = is_qwen4
        || obj.contains_key("drafting")
        || flag_present(&eff, "--drafting")
        || matches!(dr_low.as_str(), "dflash2" | "mtp" | "auto" | "off");
    if supports_top_drafting {
        // 同步清除 user_args / args 中的旧 CLI `--drafting`，防止 load 时优先读到旧 CLI 值
        set_group(&mut groups, "--drafting", None);
        clear_base(&mut base_groups, &mut base_changed, "--drafting");
        let dr = p.drafting.trim();
        let prev_dr_off = obj
            .get("drafting")
            .and_then(|s| s.as_str())
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("off"))
            || flag_value(&eff, "--drafting")
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("off"));
        if dr.is_empty() {
            obj.remove("drafting");
            obj.remove("ui_drafting_off");
        } else {
            obj.insert("drafting".to_string(), serde_json::Value::String(dr.to_string()));
            if is_nemochonk && dr.eq_ignore_ascii_case("off") {
                obj.insert("ui_drafting_off".to_string(), serde_json::Value::Bool(true));
            } else {
                obj.remove("ui_drafting_off");
            }
        }
        // Strata 0.2.32+ 桌面端与 Control 会同时维护 drafting 与 qwen4_mtp_mode，避免重开/准备时被旧值覆盖
        if is_qwen4 || obj.contains_key("qwen4_mtp_mode") {
            let sync_mode = match dr.to_ascii_lowercase().as_str() {
                "off" => Some("off"),
                "mtp" => Some("on"),
                "auto" | "dflash2" => Some("auto"),
                _ => None,
            };
            if let Some(m) = sync_mode {
                obj.insert(
                    "qwen4_mtp_mode".to_string(),
                    serde_json::Value::String(m.to_string()),
                );
            } else if dr.is_empty()
                && prev_dr_off
                && obj
                    .get("qwen4_mtp_mode")
                    .and_then(|s| s.as_str())
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("off"))
            {
                obj.remove("qwen4_mtp_mode");
            }
        }
    } else if !p.drafting.trim().is_empty() {
        ignored.push("预测草稿 (--drafting)".to_string());
    }

    // 系统内存预留（顶层 env 对象，保留其他 env 键）。
    // Strata 0.2.34 起 STRATA_QWEN4_ON_MAIN 已彻底退役：直接删键、不再写 1/0，也忽略模型库里残留的旧 qwen4_route 字段。
    let mut env_map = obj
        .get("env")
        .and_then(|x| x.as_object())
        .cloned()
        .unwrap_or_default();
    let had_env = obj.contains_key("env");
    env_map.remove("STRATA_QWEN4_ON_MAIN");
    let ram_keep = p.ram_keep_gib.trim();
    if ram_keep.is_empty() {
        env_map.remove("STRATA_RAM_KEEP_GIB");
    } else if ram_keep.parse::<f32>().is_ok_and(|v| v.is_finite() && v > 0.0) {
        env_map.insert(
            "STRATA_RAM_KEEP_GIB".to_string(),
            serde_json::Value::String(ram_keep.to_string()),
        );
    } else {
        ignored.push("内存预留 GiB (STRATA_RAM_KEEP_GIB)".to_string());
    }
    if env_map.is_empty() {
        if had_env {
            obj.remove("env");
        }
    } else {
        obj.insert("env".to_string(), serde_json::Value::Object(env_map));
    }

    // 思考开关 & 推理强度（顶层 thinking / effort 字段，非法值保留原值并提示 ignored）
    let th = p.thinking.trim().to_ascii_lowercase();
    if th.is_empty() {
        set_group(&mut groups, "--thinking", None);
        clear_base(&mut base_groups, &mut base_changed, "--thinking");
        obj.remove("thinking");
        obj.remove("ui_thinking_written");
    } else if matches!(th.as_str(), "on" | "off") {
        set_group(&mut groups, "--thinking", None);
        clear_base(&mut base_groups, &mut base_changed, "--thinking");
        obj.insert("thinking".to_string(), serde_json::Value::String(th.clone()));
        if obj.contains_key("ui_thinking_written") {
            obj.insert("ui_thinking_written".to_string(), serde_json::Value::String(th));
        }
    } else {
        ignored.push("思考开关 (--thinking)".to_string());
    }
    set_group(&mut groups, "--effort", None);
    clear_base(&mut base_groups, &mut base_changed, "--effort");
    let ef = crate::model_store::normalize_effort_for_strata_shape(
        &p.effort,
        strata_cfg_effort_shape(obj),
    )
    .unwrap_or_default();
    if ef.is_empty() {
        obj.remove("effort");
    } else {
        obj.insert("effort".to_string(), serde_json::Value::String(ef));
    }

    // 这些只有 `strata launch` 有，server.py + 运行配置的形态没有对应开关
    for (v, label) in [
        (&p.draft_vocab, "草稿词表 (--draft-vocab)"),
        (&p.mtp, "MTP 层 (--mtp)"),
        (&p.split_engine, "多卡切分 (--split-engine)"),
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

    if base_changed {
        let flat_base: Vec<serde_json::Value> = base_groups
            .iter()
            .flatten()
            .map(|s| serde_json::Value::String(s.clone()))
            .collect();
        obj.insert("args".to_string(), serde_json::Value::Array(flat_base.clone()));
        if obj.contains_key("args_written") {
            obj.insert("args_written".to_string(), serde_json::Value::Array(flat_base));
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
    crate::config::atomic_write(path, format!("{}\n", out).as_bytes())?;
    Ok(ignored)
}

/// 从 Strata 运行配置 JSON 中读取端口（依次检查 `args` / `user_args` 里的 `--port`，再回退顶层 `port` 字段）。
pub fn load_strata_port_from_config(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let v = parse_json_str(&raw).ok()?;
    let scan_args = |key: &str| -> Option<String> {
        let arr = v.get(key)?.as_array()?;
        let strs: Vec<&str> = arr.iter().filter_map(|x| x.as_str()).collect();
        let mut found: Option<String> = None;
        for (i, tok) in strs.iter().enumerate() {
            let t = tok.trim();
            if t == "--port" {
                if let Some(next) = strs.get(i + 1) {
                    if let Some(norm) = super::parse_valid_port(next) {
                        found = Some(norm);
                    }
                }
            } else if let Some(val) = t.strip_prefix("--port=") {
                if let Some(norm) = super::parse_valid_port(val) {
                    found = Some(norm);
                }
            }
        }
        found
    };
    if let Some(p) = scan_args("user_args").or_else(|| scan_args("args")) {
        return Some(p);
    }
    match v.get("port") {
        Some(serde_json::Value::Number(n)) => super::parse_valid_port(&n.to_string()),
        Some(serde_json::Value::String(s)) => super::parse_valid_port(s),
        _ => None,
    }
}

/// 端口改动同步到运行配置的 `port` 字段（Strata 的实例记录/监控读它）。
pub fn set_strata_config_port(path: &Path, port: &str) -> std::io::Result<()> {
    let raw = std::fs::read_to_string(path)?;
    let mut v = parse_json_str(&raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是 Strata 运行配置（缺少 args 数组）",
        ));
    }
    let n = port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "端口必须在 1-65535 之间"))?;
    v["port"] = serde_json::Value::from(n);
    // 若 args / args_written / user_args 里显式带有旧 `--port <old>`，一并同步改写，避免读取时 CLI 优先返回旧端口
    if let Some(obj) = v.as_object_mut() {
        let port_str = n.to_string();
        for key in ["args", "args_written", "user_args"] {
            if let Some(arr) = obj.get_mut(key).and_then(|x| x.as_array_mut()) {
                let mut i = 0usize;
                while i < arr.len() {
                    if let Some(s) = arr[i].as_str().map(str::trim) {
                        if s == "--port" && i + 1 < arr.len() {
                            arr[i + 1] = serde_json::Value::String(port_str.clone());
                            i += 2;
                            continue;
                        } else if s.starts_with("--port=") {
                            arr[i] = serde_json::Value::String(format!("--port={}", port_str));
                        }
                    }
                    i += 1;
                }
            }
        }
    }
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
    let v = parse_json_str(&raw).ok()?;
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
        .or_else(|| {
            v.get("nemochonk_vision")
                .or_else(|| v.get("glimmer_mmproj"))
                .or_else(|| v.get("dsv41_mmproj"))
                .or_else(|| v.get("hy4_vision"))
                .and_then(|s| s.as_str())
                .map(str::to_string)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| flag_value_last(&eff, "--vision").filter(|s| !is_vision_mode_keyword(s)))
        .or_else(|| flag_value_last(&eff, "--vision-shard").filter(|s| !is_vision_mode_keyword(s)))
        .or_else(|| flag_value_last(&eff, "--mmproj"))
        .unwrap_or_default();
    let gpu = vis
        .and_then(|o| o.get("gpu"))
        .and_then(|b| b.as_bool())
        .unwrap_or_else(|| {
            let dev = v
                .get("nemochonk_vision_device")
                .or_else(|| v.get("glimmer_vision_device"))
                .or_else(|| v.get("dsv41_vision_device"))
                .or_else(|| v.get("vision_device"))
                .or_else(|| v.get("vision_mode"))
                .and_then(|s| s.as_str())
                .map(str::to_string)
                .or_else(|| flag_value_last(&eff, "--vision-mode"))
                .or_else(|| {
                    v.get("ui_vision_device")
                        .and_then(|s| s.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_default();
            dev.eq_ignore_ascii_case("gpu")
                || dev.eq_ignore_ascii_case("yes")
                || dev.eq_ignore_ascii_case("true")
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
    // 配对开关优先按 user_args 覆盖层判定；兼容裸 --vision / --vision-mode，且同层并存时以最后出现者为准
    let mut user_last_off: Option<usize> = None;
    let mut user_last_on: Option<usize> = None;
    for (i, grp) in arg_groups(&user).into_iter().enumerate() {
        let Some(flag) = grp.first().map(|s| s.as_str()) else {
            continue;
        };
        let val = grp.get(1).map(|s| s.trim());
        match flag {
            "--no-vision" => user_last_off = Some(i),
            "--vision" => {
                if val.is_some_and(|s| s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("no")) {
                    user_last_off = Some(i);
                } else {
                    user_last_on = Some(i);
                }
            }
            "--vision-mode" => {
                if val.is_some_and(|s| s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("no")) {
                    user_last_off = Some(i);
                } else if val.is_some_and(|s| !s.is_empty()) {
                    user_last_on = Some(i);
                }
            }
            "--vision-shard" => {
                if val.is_some_and(|s| s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("no")) {
                    user_last_off = Some(i);
                } else if val.is_some_and(|s| !s.is_empty()) {
                    user_last_on = Some(i);
                }
            }
            "--mmproj" if val.is_some_and(|s| !s.is_empty()) => {
                user_last_on = Some(i);
            }
            _ => {}
        }
    }
    let vis_flag_explicit_off = match (user_last_off, user_last_on) {
        (Some(off_i), Some(on_i)) => off_i > on_i,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => {
            flag_present(&args, "--no-vision")
                || flag_value_last(&eff, "--vision")
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("no"))
                || flag_value_last(&eff, "--vision-shard")
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("no"))
                || flag_value_last(&eff, "--vision-mode")
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("no"))
                || v.get("vision_mode")
                    .and_then(|s| s.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("no"))
        }
    };
    let enabled = v
        .get("ui_vision_enabled")
        .and_then(|b| b.as_bool())
        .unwrap_or_else(|| !vis_flag_explicit_off && (flag_present(&eff, "--vision") || !mmproj.is_empty()));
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
    let mut v = parse_json_str(&raw)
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
    let mm = cfg.mmproj.trim().to_string();
    let has_vision_obj = obj.get("vision").is_some_and(|v| v.is_object());
    let eff_enabled = cfg.enabled && (has_vision_obj || !mm.is_empty());
    obj.insert(
        "ui_vision_enabled".to_string(),
        serde_json::Value::Bool(eff_enabled),
    );
    let args = json_arg_list(obj.get("args"));
    let user = json_arg_list(obj.get("user_args"));
    let eff = effective_args(&args, &user);
    let is_nemochonk_vision = !has_vision_obj && strata_cfg_is_nemochonk_engine(obj);
    let is_glimmer_vision =
        !has_vision_obj && !is_nemochonk_vision && strata_cfg_is_glimmer_engine(obj);
    let is_dsv41_vision = !has_vision_obj
        && !is_nemochonk_vision
        && !is_glimmer_vision
        && strata_cfg_is_dsv41_engine(obj);
    let is_hy4_vision = !has_vision_obj
        && !is_nemochonk_vision
        && !is_glimmer_vision
        && !is_dsv41_vision
        && strata_cfg_is_hy4_engine(obj);
    let is_qwen4_vision = !has_vision_obj
        && !is_nemochonk_vision
        && !is_glimmer_vision
        && !is_dsv41_vision
        && !is_hy4_vision
        && (strata_cfg_is_qwen4_engine(obj)
            || obj.contains_key("ui_vision_device")
            || flag_value_last(&eff, "--vision")
                .is_some_and(|s| !is_vision_mode_keyword(&s)));

    if is_glimmer_vision || is_dsv41_vision {
        // Strata 0.2.38–0.2.44 Glimmer / DeepSeek-V4.1-Flash：顶层键 *_mmproj / *_vision_device
        // 与 args / args_written 中的 --mmproj / --vision-mode 同步；绝不写入旧版 vision 对象或 --vision <path>。
        let (mm_key, dev_key) = if is_glimmer_vision {
            ("glimmer_mmproj", "glimmer_vision_device")
        } else {
            ("dsv41_mmproj", "dsv41_vision_device")
        };
        let mut args_groups = arg_groups(&args);
        let mut user_groups = arg_groups(&user);
        set_group(&mut user_groups, "--mmproj", None);
        set_group(&mut user_groups, "--vision-mode", None);
        set_group(&mut user_groups, "--vision", None);
        set_group(&mut args_groups, "--vision", None);
        if cfg.enabled && !mm.is_empty() {
            let dev = if cfg.gpu { "gpu" } else { "cpu" };
            user_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
            args_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
            obj.insert(mm_key.to_string(), serde_json::Value::String(mm.clone()));
            obj.insert(dev_key.to_string(), serde_json::Value::String(dev.to_string()));
            set_group(&mut args_groups, "--mmproj", Some(mm.clone()));
            set_group(&mut args_groups, "--vision-mode", Some(dev.to_string()));
            if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                own_obj.insert("mmproj".to_string(), serde_json::Value::String(mm));
            }
        } else {
            let prev_vis = obj
                .remove(mm_key)
                .and_then(|v| v.as_str().map(str::to_string))
                .or_else(|| flag_value(&args, "--mmproj"));
            obj.remove(dev_key);
            set_group(&mut args_groups, "--mmproj", None);
            set_group(&mut args_groups, "--vision-mode", None);
            if let Some(prev) = prev_vis {
                let rm = obj
                    .get("own_gguf_files")
                    .and_then(|x| x.as_object())
                    .and_then(|m| m.get("mmproj"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|cur| cur == prev);
                if rm {
                    if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                        own_obj.remove("mmproj");
                    }
                }
            }
            if is_dsv41_vision {
                args_groups.retain(|g| {
                    !matches!(
                        g.first().map(String::as_str),
                        Some("--vision-resident" | "--vision-lazy")
                    )
                });
                user_groups.retain(|g| {
                    !matches!(
                        g.first().map(String::as_str),
                        Some("--vision-resident" | "--vision-lazy")
                    )
                });
            }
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
    } else if is_nemochonk_vision {
        // Strata 0.2.35+ NemoChonk .strata pack（含 0.2.47 Metal CPU Pixtral 视觉）: 同步顶层键
        // nemochonk_vision / nemochonk_vision_device 与 args / args_written 中的 --vision / --vision-mode，启用时清掉 --no-vision。
        let mut args_groups = arg_groups(&args);
        let mut user_groups = arg_groups(&user);
        set_group(&mut user_groups, "--vision", None);
        set_group(&mut user_groups, "--vision-mode", None);
        if cfg.enabled && !mm.is_empty() {
            let dev = if cfg.gpu { "gpu" } else { "cpu" };
            user_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
            args_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
            obj.insert(
                "nemochonk_vision".to_string(),
                serde_json::Value::String(mm.clone()),
            );
            obj.insert(
                "nemochonk_vision_device".to_string(),
                serde_json::Value::String(dev.to_string()),
            );
            set_group(&mut args_groups, "--vision", Some(mm.clone()));
            set_group(&mut args_groups, "--vision-mode", Some(dev.to_string()));
            if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                own_obj.insert("mmproj".to_string(), serde_json::Value::String(mm.clone()));
            }
        } else {
            let prev_vis = obj
                .remove("nemochonk_vision")
                .and_then(|v| v.as_str().map(str::to_string))
                .or_else(|| flag_value(&args, "--vision"));
            obj.remove("nemochonk_vision_device");
            set_group(&mut args_groups, "--vision", None);
            set_group(&mut args_groups, "--vision-mode", None);
            if let Some(prev) = prev_vis {
                let rm = obj
                    .get("own_gguf_files")
                    .and_then(|x| x.as_object())
                    .and_then(|m| m.get("mmproj"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|cur| cur == prev);
                if rm {
                    if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                        own_obj.remove("mmproj");
                    }
                }
            }
            let is_metal = obj
                .get("backend")
                .and_then(|b| b.as_str())
                .is_some_and(|b| b.trim().eq_ignore_ascii_case("metal"));
            if is_metal {
                user_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
                if !args_groups
                    .iter()
                    .any(|g| g.first().map(String::as_str) == Some("--no-vision"))
                {
                    args_groups.push(vec!["--no-vision".to_string()]);
                }
            }
        }
        if obj.contains_key("ui_vision_device") {
            let ui_dev = if !cfg.enabled || mm.is_empty() {
                "no"
            } else if cfg.gpu {
                "yes"
            } else {
                "cpu"
            };
            obj.insert(
                "ui_vision_device".to_string(),
                serde_json::Value::String(ui_dev.to_string()),
            );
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
    } else if is_hy4_vision {
        // Strata 0.2.45+ Hy4.1-Flash：使用 --vision-shard / --vision-mode + 顶层 vision_mode（可选同步 hy4_vision），
        // 绝不写入旧版 vision 对象。
        let mut args_groups = arg_groups(&args);
        let mut user_groups = arg_groups(&user);
        set_group(&mut user_groups, "--vision-shard", None);
        set_group(&mut user_groups, "--vision-mode", None);
        set_group(&mut user_groups, "--vision", None);
        set_group(&mut args_groups, "--vision", None);
        if cfg.enabled && !mm.is_empty() {
            let dev = if cfg.gpu { "gpu" } else { "cpu" };
            user_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
            args_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
            obj.insert(
                "vision_mode".to_string(),
                serde_json::Value::String(dev.to_string()),
            );
            obj.insert(
                "hy4_vision".to_string(),
                serde_json::Value::String(mm.clone()),
            );
            set_group(&mut args_groups, "--vision-shard", Some(mm.clone()));
            set_group(&mut args_groups, "--vision-mode", Some(dev.to_string()));
            if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                own_obj.insert("mmproj".to_string(), serde_json::Value::String(mm));
            }
        } else {
            let prev_vis = obj
                .remove("hy4_vision")
                .and_then(|v| v.as_str().map(str::to_string))
                .or_else(|| flag_value(&args, "--vision-shard"));
            obj.remove("vision_mode");
            set_group(&mut args_groups, "--vision-shard", None);
            set_group(&mut args_groups, "--vision-mode", None);
            if let Some(prev) = prev_vis {
                let rm = obj
                    .get("own_gguf_files")
                    .and_then(|x| x.as_object())
                    .and_then(|m| m.get("mmproj"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|cur| cur == prev);
                if rm {
                    if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                        own_obj.remove("mmproj");
                    }
                }
            }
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
    } else if is_qwen4_vision {
        let dev = if !eff_enabled {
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
        if eff_enabled && !mm.is_empty() {
            user_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
            args_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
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
        // Qwen4 运行配置若同时在 own_gguf_files.mmproj 记录视觉路径，仅在启用时同步写入
        if cfg.enabled && !mm.is_empty() {
            if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                own_obj.insert("mmproj".to_string(), serde_json::Value::String(mm));
            }
        }
    } else if eff_enabled || has_vision_obj {
        let vis_val = obj
            .entry("vision".to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        if !vis_val.is_object() {
            *vis_val = serde_json::Value::Object(serde_json::Map::new());
        }
        if let Some(vis_obj) = vis_val.as_object_mut() {
            vis_obj.insert("mmproj".to_string(), serde_json::Value::String(mm.clone()));
            vis_obj.insert("gpu".to_string(), serde_json::Value::Bool(cfg.gpu));
            if cfg.max_tokens.trim().is_empty() {
                vis_obj.remove("max_tokens");
            } else if let Ok(n) = cfg.max_tokens.trim().parse::<u64>() {
                if n > 0 {
                    vis_obj.insert("max_tokens".to_string(), serde_json::Value::from(n));
                } else {
                    vis_obj.remove("max_tokens");
                }
            }
            if cfg.threads.trim().is_empty() {
                vis_obj.remove("threads");
            } else if let Ok(n) = cfg.threads.trim().parse::<u64>() {
                if n > 0 {
                    vis_obj.insert("threads".to_string(), serde_json::Value::from(n));
                } else {
                    vis_obj.remove("threads");
                }
            }
        }
        // Strata 0.2.29 GSQ-RCO 等配置同时在 own_gguf_files.mmproj 记录视觉路径：仅在启用时同步更新
        if eff_enabled && !mm.is_empty() {
            if let Some(own_obj) = obj.get_mut("own_gguf_files").and_then(|x| x.as_object_mut()) {
                own_obj.insert("mmproj".to_string(), serde_json::Value::String(mm));
            }
        }
        if obj.contains_key("ui_vision_device") {
            let dev = if !eff_enabled {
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
        }
        // 同步 --vision 标志：开启时确保 args/user_args 中存在并清掉 --no-vision，关闭时整组移除以免残留值 token
        let mut args_groups = arg_groups(&args);
        let mut user_groups = arg_groups(&user);
        if eff_enabled {
            let had_no_vis_args = args_groups.iter().any(|g| g.first().map(String::as_str) == Some("--no-vision"));
            let had_no_vis_user = user_groups.iter().any(|g| g.first().map(String::as_str) == Some("--no-vision"));
            if had_no_vis_args {
                args_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
                let flat: Vec<serde_json::Value> = args_groups
                    .iter()
                    .flatten()
                    .map(|s| serde_json::Value::String(s.clone()))
                    .collect();
                obj.insert("args".to_string(), serde_json::Value::Array(flat.clone()));
                if obj.contains_key("args_written") {
                    obj.insert("args_written".to_string(), serde_json::Value::Array(flat));
                }
            }
            if had_no_vis_user {
                user_groups.retain(|g| g.first().map(String::as_str) != Some("--no-vision"));
                let flat: Vec<serde_json::Value> = user_groups
                    .iter()
                    .flatten()
                    .map(|s| serde_json::Value::String(s.clone()))
                    .collect();
                obj.insert("user_args".to_string(), serde_json::Value::Array(flat));
            }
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
                obj.insert("args".to_string(), serde_json::Value::Array(flat.clone()));
                if obj.contains_key("args_written") {
                    obj.insert("args_written".to_string(), serde_json::Value::Array(flat));
                }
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

/// Strata 运行配置（strata-*.json）的原生资源、Qwen4/多引擎加载项与投机高级字段。
#[derive(Clone, Default, Debug, PartialEq)]
pub struct StrataConfigExtra {
    pub vram_reserve_mib: String,  // vram_reserve_mib / --vram-reserve-mib（显存预留 MiB）
    pub resource_profile: String,  // ui_resource_profile（"" / performance / balanced / memory）
    pub spec: String,              // --spec（投机步数，如 4 / 6）
    pub spec_min_p: String,        // --spec-min-p（MTP 投机最小概率阈值，如 0.5）
    pub dflash: String,            // --dflash（Strata 0.2.29+ DFlash2 草稿模型路径）
    pub draft_conf: String,        // --draft-conf（DFlash2 草稿置信阈值，如 0.35）
    pub draft_cap: String,         // --draft-cap（DFlash2 窗口上限，默认 6）
    pub expert_cache: String,      // --expert-cache（auto / on / off / 数值）
    pub prefill: String,           // --prefill（auto / 4096 等）
    pub pack: String,              // --pack（Strata 模型 pack 目录路径）
    pub native_gguf: String,       // --native（Strata 原生主干/GGUF 权重路径）
    pub native_dense_gguf: String, // --native-dense-gguf（Qwen4 稠密层 GGUF 路径）
    pub expert_profile: String,    // --expert-profile（MoE 专家路由表 .bin 路径）
    pub ple_gguf: String,          // --ple-gguf（Qwen4 PLE 权重路径）
    pub qwen4_ple: String,         // qwen4_ple（"" / default / bf16，Strata 0.2.32 词表精度选择）
    pub ple_io: String,            // --ple-io（"" / direct / mmap / ram）
    pub pcie_frac: String,         // --pcie-frac（PCIe 专家搬运占比，如 0.5 / 1）
    pub batch: String,             // --batch（并发批处理槽位数，如 2..8）
    pub kv_grow: bool,             // --kv-grow（按需动态增长 KV 显存）
    pub qwen4_mtp: String,         // qwen4_mtp 或 --mtp（Qwen4 MTP 文件 / mtp-rt-* 目录）
    pub qwen4_mtp_mode: String,    // qwen4_mtp_mode（"" / auto / on / off）
    pub qwen4_mtp_spec: String,    // qwen4_mtp_spec（Qwen4 MTP 投机步数，如 3）
    pub mtp_uses_cli_flag: bool,   // true = 配置里使用 CLI `--mtp`（如 strata-engine），而非顶层 qwen4_mtp
    pub ngram: String,             // --ngram / ngram / qwen4_ngram（Qwen4 N-gram 预测表路径）
    pub thinking: String,          // thinking / ui_thinking_written（"" / on / off）
    pub effort: String,            // effort（"" / off / low / high / xhigh）
    pub tokenizer: String,         // tokenizer 目录路径
    pub env_vars: String,          // 顶层 env 对象（每行 KEY=VALUE，如 STRATA_ROUTE_TAIL_SKIP=0）
}

fn format_env_map(v: Option<&serde_json::Value>) -> String {
    let Some(obj) = v.and_then(|x| x.as_object()) else {
        return String::new();
    };
    let mut pairs: Vec<(String, String)> = obj
        .iter()
        .filter_map(|(k, val)| {
            let ks = k.trim();
            if ks.is_empty() {
                return None;
            }
            let vs = match val {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::Bool(b) => b.to_string(),
                _ => return None,
            };
            Some((ks.to_string(), vs))
        })
        .collect();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    pairs
        .into_iter()
        .map(|(k, val)| format!("{}={}", k, val))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 从 Strata 0.2.33+ 配置 JSON 的顶层 `dflash2` 字段提取权重包路径（支持 `{"pack": "..."}` 对象或字符串）。
fn extract_dflash2_pack_from_json(v: &serde_json::Value) -> Option<String> {
    let d = v.get("dflash2")?;
    if let Some(s) = d.as_str() {
        let t = s.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    d.get("pack")
        .and_then(|p| p.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 读取 Strata 运行配置中的资源档位、显存预留、Qwen4 加载项与投机/专家缓存参数。
pub fn load_strata_extra_from_config(path: &Path) -> Option<StrataConfigExtra> {
    let raw = std::fs::read_to_string(path).ok()?;
    let mut v = parse_json_str(&raw).ok()?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return None;
    }
    // 内存级迁移（不落盘）：旧 --parallel / 顶层 parallel 先归一到 --batch，旧 --vram-reserve 剥离，读到的才是 0.2.34 生效值
    migrate_legacy_qwen4_config_value(&mut v);
    let args = json_arg_list(v.get("args"));
    let user = json_arg_list(v.get("user_args"));
    let eff = effective_args(&args, &user);
    let is_nemochonk = v.as_object().is_some_and(strata_cfg_is_nemochonk_engine);
    let top_mtp = if is_nemochonk {
        v.get("nemochonk_dmtp5")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                flag_value(&eff, "--dmtp5")
                    .or_else(|| flag_value(&eff, "--spec-pack"))
                    .or_else(|| flag_value(&eff, "--mtp-dir"))
                    .or_else(|| flag_value(&eff, "--mtp-gguf"))
            })
    } else {
        v.get("qwen4_mtp")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let cli_mtp = if is_nemochonk {
        None
    } else {
        flag_value(&eff, "--mtp")
    };
    let (qwen4_mtp, mtp_uses_cli_flag) = match (top_mtp, cli_mtp) {
        (Some(t), _) => (t, false),
        (None, Some(c)) => (c, true),
        (None, None) => (String::new(), false),
    };
    Some(StrataConfigExtra {
        vram_reserve_mib: flag_value(&user, "--vram-reserve-mib")
            .or_else(|| {
                v.get("vram_reserve_mib")
                    .and_then(|x| x.as_u64())
                    .map(|n| n.to_string())
            })
            .or_else(|| flag_value(&args, "--vram-reserve-mib"))
            .unwrap_or_default(),
        resource_profile: v
            .get("ui_resource_profile")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
        spec: flag_value(&eff, "--spec").unwrap_or_default(),
        spec_min_p: flag_value(&eff, "--spec-min-p").unwrap_or_default(),
        dflash: flag_value(&eff, "--dflash")
            .or_else(|| extract_dflash2_pack_from_json(&v))
            .unwrap_or_default(),
        draft_conf: flag_value(&eff, "--draft-conf").unwrap_or_default(),
        draft_cap: flag_value(&eff, "--draft-cap").unwrap_or_default(),
        expert_cache: flag_value(&eff, "--expert-cache").unwrap_or_default(),
        prefill: flag_value(&eff, "--prefill").unwrap_or_default(),
        pack: flag_value(&eff, "--pack").unwrap_or_default(),
        native_gguf: flag_value(&eff, "--native").unwrap_or_default(),
        native_dense_gguf: flag_value(&eff, "--native-dense-gguf").unwrap_or_default(),
        expert_profile: flag_value(&eff, "--expert-profile").unwrap_or_default(),
        ple_gguf: flag_value(&eff, "--ple-gguf").unwrap_or_default(),
        qwen4_ple: v
            .get("qwen4_ple")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
        ple_io: flag_value(&eff, "--ple-io").unwrap_or_default(),
        pcie_frac: flag_value(&eff, "--pcie-frac").unwrap_or_default(),
        batch: flag_value(&eff, "--batch").unwrap_or_default(),
        kv_grow: if flag_present(&user, "--kv-grow") {
            true
        } else if flag_present(&user, "--no-kv-grow") {
            false
        } else if flag_present(&args, "--kv-grow") {
            true
        } else if flag_present(&args, "--no-kv-grow") {
            false
        } else {
            v.get("kv_grow").and_then(|b| b.as_bool()).unwrap_or(false)
        },
        qwen4_mtp,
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
        mtp_uses_cli_flag,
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
        env_vars: format_env_map(v.get("env")),
    })
}

/// 提取 Strata 运行配置中关联的全部模型与伴随组件（`(标签, 路径, 文件是否存在)`），供脚本详情页与模型库关联卡展示。
pub fn load_strata_config_companions(path: &Path) -> Vec<(String, String, bool)> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(v) = parse_json_str(&raw) else {
        return Vec::new();
    };
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Vec::new();
    }
    let args = json_arg_list(v.get("args"));
    let user = json_arg_list(v.get("user_args"));
    let eff = effective_args(&args, &user);
    let mut out: Vec<(String, String, bool)> = Vec::new();
    let norm_cmp = |s: &str| -> String {
        let mut t = s.trim();
        if let Some(r) = t.strip_prefix(r"\\?\") {
            t = r;
        }
        if cfg!(any(target_os = "windows", target_os = "macos")) {
            t.replace('/', "\\").to_ascii_lowercase()
        } else {
            t.to_string()
        }
    };
    let mut push = |label: &str, p: Option<String>| {
        if let Some(s) = p {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                let exists = Path::new(trimmed).exists();
                out.push((label.to_string(), trimmed.to_string(), exists));
            }
        }
    };
    let primary = strata_primary_model_file_from_config(path).or_else(|| {
        flag_value(&eff, "--model")
            .or_else(|| flag_value(&eff, "--pack"))
            .or_else(|| flag_value(&eff, "--native"))
    });
    let primary_norm = primary.as_deref().map(norm_cmp).unwrap_or_default();
    push("模型", primary.clone());

    let ple = flag_value(&eff, "--ple-gguf");
    let ple_norm = ple.as_deref().map(norm_cmp).unwrap_or_default();
    if let Some(sh2) = v
        .get("own_gguf_files")
        .and_then(|o| o.get("shard2"))
        .and_then(|s| s.as_str())
        .map(str::to_string)
    {
        let n = norm_cmp(&sh2);
        if n != primary_norm && n != ple_norm {
            push("分片2", Some(sh2));
        }
    }
    if let Some(pack) = flag_value(&eff, "--pack") {
        if norm_cmp(&pack) != primary_norm {
            push("Pack", Some(pack));
        }
    }
    let native = flag_value(&eff, "--native");
    let native_norm = native.as_deref().map(norm_cmp).unwrap_or_default();
    if let Some(ref nat) = native {
        if native_norm != primary_norm {
            push("Native", Some(nat.clone()));
        }
    }
    if let Some(dense) = flag_value(&eff, "--native-dense-gguf") {
        let dn = norm_cmp(&dense);
        if dn != primary_norm && dn != native_norm {
            push("Dense", Some(dense));
        }
    }
    push("PLE", ple);
    push("Expert", flag_value(&eff, "--expert-profile"));
    push(
        "MTP",
        v.get("qwen4_mtp")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| flag_value(&eff, "--mtp")),
    );
    push(
        "DMTP5",
        v.get("nemochonk_dmtp5")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| flag_value(&eff, "--dmtp5"))
            .or_else(|| flag_value(&eff, "--spec-pack"))
            .or_else(|| flag_value(&eff, "--mtp-dir"))
            .or_else(|| flag_value(&eff, "--mtp-gguf")),
    );
    push(
        "DFlash2",
        flag_value(&eff, "--dflash").or_else(|| extract_dflash2_pack_from_json(&v)),
    );
    push(
        "N-gram",
        flag_value(&eff, "--ngram")
            .or_else(|| v.get("ngram").and_then(|s| s.as_str()).map(str::to_string))
            .or_else(|| v.get("qwen4_ngram").and_then(|s| s.as_str()).map(str::to_string)),
    );
    let non_toggle = |s: String| {
        let low = s.trim().to_ascii_lowercase();
        if low.is_empty() || matches!(low.as_str(), "on" | "off" | "auto" | "none") {
            None
        } else {
            Some(s)
        }
    };
    push(
        "Glimmer Draft",
        v.get("glimmer_draft")
            .and_then(|s| s.as_str())
            .map(str::to_string)
            .and_then(non_toggle)
            .or_else(|| flag_value(&eff, "--draft").and_then(non_toggle)),
    );
    push(
        "Engram",
        v.get("dsv41_engram")
            .or_else(|| v.get("hy4_engram"))
            .and_then(|s| s.as_str())
            .map(str::to_string)
            .and_then(non_toggle)
            .or_else(|| flag_value(&eff, "--engram").and_then(non_toggle)),
    );
    push(
        "DSpark-3",
        v.get("dsv41_dspark")
            .and_then(|s| s.as_str())
            .map(str::to_string)
            .and_then(non_toggle)
            .or_else(|| flag_value(&eff, "--dspark-gguf").and_then(non_toggle)),
    );
    push(
        "DFly2.1",
        v.get("hy4_dfly")
            .and_then(|s| s.as_str())
            .map(str::to_string)
            .and_then(non_toggle)
            .or_else(|| flag_value(&eff, "--dfly-model").and_then(non_toggle)),
    );
    let vis_path = v
        .get("vision")
        .and_then(|o| o.get("mmproj"))
        .and_then(|s| s.as_str())
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            v.get("nemochonk_vision")
                .or_else(|| v.get("glimmer_mmproj"))
                .or_else(|| v.get("dsv41_mmproj"))
                .or_else(|| v.get("hy4_vision"))
                .and_then(|s| s.as_str())
                .map(str::to_string)
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| flag_value(&eff, "--vision").filter(|s| !is_vision_mode_keyword(s)))
        .or_else(|| flag_value(&eff, "--vision-shard").filter(|s| !is_vision_mode_keyword(s)))
        .or_else(|| flag_value(&eff, "--mmproj"));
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

/// 将 Strata 运行配置中的资源、Qwen4/多引擎加载项与投机高级字段写回 JSON（CLI 项写入 user_args 覆盖层；清空原 args 中可选项时同步清除）。
pub fn save_strata_extra_to_config(path: &Path, extra: &StrataConfigExtra) -> std::io::Result<()> {
    let raw = std::fs::read_to_string(path)?;
    let mut v = parse_json_str(&raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if !v.get("args").is_some_and(|a| a.is_array()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是 Strata 运行配置（缺少 args 数组）",
        ));
    }
    migrate_legacy_qwen4_config_value(&mut v);
    let obj = v.as_object_mut().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "运行配置不是 JSON 对象")
    })?;
    let args_list = json_arg_list(obj.get("args"));
    let mut base_groups = arg_groups(&args_list);
    let mut base_changed = false;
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

    let prev_mtp_mode = obj
        .get("qwen4_mtp_mode")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let norm_effort = crate::model_store::normalize_effort_for_strata_shape(
        &extra.effort,
        strata_cfg_effort_shape(obj),
    )
    .unwrap_or_default();
    for (key, val) in [
        ("qwen4_mtp_mode", extra.qwen4_mtp_mode.as_str()),
        ("qwen4_ple", extra.qwen4_ple.as_str()),
        ("thinking", extra.thinking.as_str()),
        ("effort", norm_effort.as_str()),
        ("tokenizer", extra.tokenizer.as_str()),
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
    let new_mtp_mode = extra.qwen4_mtp_mode.trim().to_ascii_lowercase();
    if new_mtp_mode != prev_mtp_mode
        && (strata_cfg_is_qwen4_engine(obj) || obj.contains_key("drafting"))
    {
        match new_mtp_mode.as_str() {
            "off" => {
                obj.insert(
                    "drafting".to_string(),
                    serde_json::Value::String("off".to_string()),
                );
            }
            "on" => {
                obj.insert(
                    "drafting".to_string(),
                    serde_json::Value::String("mtp".to_string()),
                );
            }
            "auto" => {
                let cur_dr = obj
                    .get("drafting")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if cur_dr.is_empty() || cur_dr == "off" || cur_dr == "mtp" {
                    obj.insert(
                        "drafting".to_string(),
                        serde_json::Value::String("auto".to_string()),
                    );
                }
            }
            "" if prev_mtp_mode == "off" => {
                let cur_dr = obj
                    .get("drafting")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if cur_dr == "off" {
                    obj.remove("drafting");
                }
            }
            _ => {}
        }
    }
    let mtp_spec_trim = extra.qwen4_mtp_spec.trim();
    if mtp_spec_trim.is_empty() {
        obj.remove("qwen4_mtp_spec");
    } else {
        let n = mtp_spec_trim
            .parse::<u64>()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "qwen4_mtp_spec must be positive",
            ));
        }
        obj.insert("qwen4_mtp_spec".to_string(), serde_json::Value::from(n));
    }
    let spec_trim = extra.spec.trim();
    if !spec_trim.is_empty() && !spec_trim.parse::<u64>().is_ok_and(|n| n > 0) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "--spec must be a positive integer",
        ));
    }
    let spec_min_p_trim = extra.spec_min_p.trim();
    if !spec_min_p_trim.is_empty()
        && !spec_min_p_trim
            .parse::<f64>()
            .is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "--spec-min-p must be a finite number in 0..=1",
        ));
    }
    let batch_trim = extra.batch.trim();
    if !batch_trim.is_empty() && !batch_trim.parse::<u32>().is_ok_and(|n| n >= 1) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "--batch must be a positive integer",
        ));
    }
    let draft_cap_trim = extra.draft_cap.trim();
    if !draft_cap_trim.is_empty() && !draft_cap_trim.parse::<u32>().is_ok_and(|n| n >= 1) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "--draft-cap must be a positive integer",
        ));
    }
    let pcie_frac_trim = extra.pcie_frac.trim();
    if !pcie_frac_trim.is_empty()
        && !pcie_frac_trim
            .parse::<f64>()
            .is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "--pcie-frac must be a finite number in 0..=1",
        ));
    }
    let draft_conf_trim = extra.draft_conf.trim();
    if !draft_conf_trim.is_empty()
        && !draft_conf_trim
            .parse::<f64>()
            .is_ok_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "--draft-conf must be a finite number in 0..=1",
        ));
    }
    let had_top_ngram = obj.contains_key("ngram") || obj.contains_key("qwen4_ngram");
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
    let ngram_top_only = had_top_ngram
        && !flag_present(&args_list, "--ngram")
        && !flag_present(&user, "--ngram");
    let mtp_cli_mode = extra.mtp_uses_cli_flag
        || (!obj.contains_key("qwen4_mtp")
            && !strata_cfg_is_qwen4_engine(obj)
            && (flag_present(&args_list, "--mtp")
                || obj
                    .get("exe")
                    .and_then(|s| s.as_str())
                    .is_some_and(|s| s.to_ascii_lowercase().contains("strata-engine"))));
    let is_nemochonk = strata_cfg_is_nemochonk_engine(obj);
    let mtp_trim = extra.qwen4_mtp.trim();
    if is_nemochonk {
        obj.remove("qwen4_mtp");
        const NEMO_DRAFT_FLAGS: &[&str] = &["--dmtp5", "--spec-pack", "--mtp-dir", "--mtp-gguf"];
        if mtp_trim.is_empty() {
            obj.remove("nemochonk_dmtp5");
            for f in NEMO_DRAFT_FLAGS {
                set_group(&mut groups, f, None);
                if flag_present(&args_list, f) {
                    set_group(&mut base_groups, f, None);
                    base_changed = true;
                }
            }
        } else {
            obj.insert(
                "nemochonk_dmtp5".to_string(),
                serde_json::Value::String(mtp_trim.to_string()),
            );
            for f in NEMO_DRAFT_FLAGS {
                set_group(&mut groups, f, None);
                if flag_present(&args_list, f)
                    && flag_value(&args_list, f).as_deref() != Some(mtp_trim)
                {
                    set_group(&mut base_groups, f, Some(mtp_trim.to_string()));
                    base_changed = true;
                }
            }
        }
    } else if mtp_cli_mode || mtp_trim.is_empty() {
        obj.remove("qwen4_mtp");
    } else {
        obj.insert(
            "qwen4_mtp".to_string(),
            serde_json::Value::String(mtp_trim.to_string()),
        );
    }

    let env_trimmed = extra.env_vars.trim();
    let prev_env = obj
        .get("env")
        .and_then(|x| x.as_object())
        .cloned()
        .unwrap_or_default();
    let mut env_map = serde_json::Map::new();
    // 保留原 env 中 format_env_map 未展平的非标量键值（避免表单保存时静默丢失）
    for (k, val) in &prev_env {
        if !k.eq_ignore_ascii_case("STRATA_QWEN4_ON_MAIN")
            && !matches!(
                val,
                serde_json::Value::String(_)
                    | serde_json::Value::Number(_)
                    | serde_json::Value::Bool(_)
            )
        {
            env_map.insert(k.clone(), val.clone());
        }
    }
    if !env_trimmed.is_empty() {
        for line in env_trimmed.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, val)) = line.split_once('=') {
                let kt = k.trim();
                let vt = val.trim();
                // 已退役变量：旧表单里残留的行不再写回配置
                if kt.eq_ignore_ascii_case("STRATA_QWEN4_ON_MAIN") || kt.is_empty() {
                    continue;
                }
                // 若原有值为 Number/Bool 且文本表示未变，则保留原 JSON 类型
                let preserved = prev_env.get(kt).and_then(|old| match old {
                    serde_json::Value::Number(n) if n.to_string() == vt => Some(old.clone()),
                    serde_json::Value::Bool(b) if b.to_string() == vt => Some(old.clone()),
                    _ => None,
                });
                env_map.insert(
                    kt.to_string(),
                    preserved.unwrap_or_else(|| serde_json::Value::String(vt.to_string())),
                );
            }
        }
    }
    if env_map.is_empty() {
        obj.remove("env");
    } else {
        obj.insert("env".to_string(), serde_json::Value::Object(env_map));
    }

    let clear_base = |base: &mut Vec<Vec<String>>, changed: &mut bool, flag: &str| {
        let before = base.len();
        base.retain(|g| group_flag(g) != Some(flag));
        if base.len() != before {
            *changed = true;
        }
    };
    // 旧 strata-q4-lite 专属的 `--vram-reserve` 主引擎一律不认（会报 unknown argument），编辑高级项时顺手清掉
    set_group(&mut groups, "--vram-reserve", None);
    clear_base(&mut base_groups, &mut base_changed, "--vram-reserve");

    // 若原配置使用 CLI `--vram-reserve-mib`（如 Strata 0.2.29 GSQ-RCO），同步写入或清除
    if !vr.is_empty()
        && (flag_present(&args_list, "--vram-reserve-mib") || flag_present(&user, "--vram-reserve-mib"))
    {
        set_group(&mut groups, "--vram-reserve-mib", Some(vr.to_string()));
    } else if vr.is_empty() {
        set_group(&mut groups, "--vram-reserve-mib", None);
        clear_base(&mut base_groups, &mut base_changed, "--vram-reserve-mib");
    }

    let dflash_trim = extra.dflash.trim();
    let use_dflash2_obj = obj.contains_key("dflash2")
        || (strata_cfg_is_qwen4_engine(obj)
            && dflash_trim.to_ascii_lowercase().ends_with(".df2p"));
    if use_dflash2_obj {
        if dflash_trim.is_empty() {
            obj.remove("dflash2");
        } else {
            match obj.get_mut("dflash2") {
                Some(serde_json::Value::Object(m)) => {
                    m.insert("pack".into(), serde_json::Value::String(dflash_trim.to_string()));
                }
                _ => {
                    let mut m = serde_json::Map::new();
                    m.insert("pack".into(), serde_json::Value::String(dflash_trim.to_string()));
                    if strata_cfg_is_qwen4_engine(obj) {
                        m.insert("family".into(), serde_json::Value::String("qwen4".into()));
                        m.insert("tap".into(), serde_json::Value::String("block-input".into()));
                    }
                    obj.insert("dflash2".into(), serde_json::Value::Object(m));
                }
            }
        }
        set_group(&mut groups, "--dflash", None);
        clear_base(&mut base_groups, &mut base_changed, "--dflash");
    }

    let mut cli_items: Vec<(&str, &str, bool)> = vec![
        ("--spec", extra.spec.as_str(), true),
        ("--spec-min-p", extra.spec_min_p.as_str(), true),
        ("--draft-conf", extra.draft_conf.as_str(), true),
        ("--draft-cap", extra.draft_cap.as_str(), true),
        ("--expert-cache", extra.expert_cache.as_str(), true),
        ("--prefill", extra.prefill.as_str(), true),
        ("--ple-gguf", extra.ple_gguf.as_str(), true),
        ("--ple-io", extra.ple_io.as_str(), true),
        ("--pcie-frac", extra.pcie_frac.as_str(), true),
        ("--batch", extra.batch.as_str(), true),
        ("--expert-profile", extra.expert_profile.as_str(), true),
        ("--pack", extra.pack.as_str(), false),
        ("--native", extra.native_gguf.as_str(), false),
        ("--native-dense-gguf", extra.native_dense_gguf.as_str(), false),
    ];
    if !use_dflash2_obj {
        cli_items.push(("--dflash", extra.dflash.as_str(), true));
    }
    if !ngram_top_only {
        cli_items.push(("--ngram", extra.ngram.as_str(), true));
    } else {
        set_group(&mut groups, "--ngram", None);
        clear_base(&mut base_groups, &mut base_changed, "--ngram");
    }
    if !is_nemochonk {
        if mtp_cli_mode {
            cli_items.push(("--mtp", extra.qwen4_mtp.as_str(), true));
        } else {
            set_group(&mut groups, "--mtp", None);
            clear_base(&mut base_groups, &mut base_changed, "--mtp");
        }
    }
    for (flag, val, clear_from_base) in cli_items {
        let trimmed = val.trim();
        let base_val = flag_value(&args_list, flag);
        if trimmed.is_empty() {
            set_group(&mut groups, flag, None);
            if clear_from_base {
                clear_base(&mut base_groups, &mut base_changed, flag);
            }
        } else if base_val.as_deref() == Some(trimmed) {
            // 与基础 args 完全一致时无需在 user_args 中重复写一份
            set_group(&mut groups, flag, None);
        } else {
            set_group(&mut groups, flag, Some(trimmed.to_string()));
        }
    }

    if extra.kv_grow {
        set_group(&mut groups, "--no-kv-grow", None);
        clear_base(&mut base_groups, &mut base_changed, "--no-kv-grow");
        set_group(&mut groups, "--kv-grow", None);
        if !flag_present(&args_list, "--kv-grow") {
            groups.push(vec!["--kv-grow".to_string()]);
        }
        if obj.contains_key("kv_grow") {
            obj.insert("kv_grow".to_string(), serde_json::Value::Bool(true));
        }
    } else {
        set_group(&mut groups, "--kv-grow", None);
        clear_base(&mut base_groups, &mut base_changed, "--kv-grow");
        if obj.contains_key("kv_grow") {
            obj.insert("kv_grow".to_string(), serde_json::Value::Bool(false));
        }
    }

    if base_changed {
        let flat_base: Vec<serde_json::Value> = base_groups
            .iter()
            .flatten()
            .map(|s| serde_json::Value::String(s.clone()))
            .collect();
        obj.insert("args".to_string(), serde_json::Value::Array(flat_base.clone()));
        if obj.contains_key("args_written") {
            obj.insert("args_written".to_string(), serde_json::Value::Array(flat_base));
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

/// 将 Strata 运行配置 JSON 中匹配 `old_paths` 的伴随组件路径（视觉 / PLE / MTP / N-gram / DFlash2 / Expert）统一改指 `new_path`。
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
            &mut extra.expert_profile,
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

fn sanitize_meta_line(s: &str) -> String {
    s.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

fn escape_bat_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\r' | '\n' | '"' => {}
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out
}

fn escape_sh_single(s: &str) -> String {
    let clean: String = s.chars().filter(|c| *c != '\r' && *c != '\n').collect();
    format!("'{}'", clean.replace('\'', "'\\''"))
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
    let configured_port = sc
        .port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|value| *value > 0)
        .map(|value| value.to_string())
        .unwrap_or_else(|| "8080".to_string());
    let port = load_strata_port_from_config(cfg_json)
        .filter(|value| value.parse::<u16>().is_ok_and(|port| port > 0))
        .unwrap_or(configured_port);
    let cwd = v.get("cwd").and_then(|s| s.as_str()).unwrap_or("");
    let (work_dir, python, server_py) = resolve_strata_server_entry(cwd, strata_hint);
    let _ = repair_stale_strata_config_cwd(cfg_json, &work_dir);
    let _ = repair_missing_strata_config_tokenizer(cfg_json);
    let _ = repair_incompatible_strata_config_args(cfg_json);
    let abs_json = std::fs::canonicalize(cfg_json)
        .unwrap_or_else(|_| cfg_json.to_path_buf())
        .display()
        .to_string();
    let abs_json = crate::script::strip_win_extended_prefix(&abs_json);
    let existing_note = read_meta(&sc.path, "@note").unwrap_or_else(|| {
        let fname = cfg_json
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("strata.json");
        format!("关联 Strata 配置：{}", fname)
    });
    let num = sanitize_meta_line(&sc.num);
    let name = sanitize_meta_line(&sc.name);
    let existing_note = sanitize_meta_line(&existing_note);
    let is_bat = sc
        .path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"));
    let bat_num = crate::script::sanitize_bat_metadata_value(&num);
    let bat_name = crate::script::sanitize_bat_metadata_value(&name);
    let bat_note = crate::script::sanitize_bat_metadata_value(&existing_note);
    let content = if is_bat {
        let cd_line = if work_dir.is_empty() {
            String::new()
        } else {
            format!("cd /d \"{}\"\r\n", escape_bat_quoted(&work_dir))
        };
        let py_q = escape_bat_quoted(&python);
        let srv_q = escape_bat_quoted(&server_py);
        let json_q = escape_bat_quoted(&abs_json);
        format!(
            "@echo off\r\nsetlocal DisableDelayedExpansion\r\nchcp 65001 >nul\r\nrem @num {bat_num}\r\nrem @name {bat_name}\r\nrem @kind strata\r\nrem @port {port}\r\nrem @note {bat_note}\r\n\r\nset \"PORT={port}\"\r\nif \"%LAN_HOST%\"==\"\" set \"LAN_HOST=127.0.0.1\"\r\n{cd_line}\"{py_q}\" \"{srv_q}\" --engine strata --config \"{json_q}\" --host %LAN_HOST% --port %PORT%\r\n"
        )
    } else {
        let cd_line = if work_dir.is_empty() {
            String::new()
        } else {
            format!("cd {} || exit 1\n", escape_sh_single(&work_dir))
        };
        let py_q = escape_sh_single(&python);
        let srv_q = escape_sh_single(&server_py);
        let json_q = escape_sh_single(&abs_json);
        format!(
            "#!/usr/bin/env bash\n# @num {num}\n# @name {name}\n# @kind strata\n# @port {port}\n# @note {existing_note}\n\nif [ \"${{1:-}}\" = \"--stop\" ]; then exit 0; fi\nPORT={port}\n{cd_line}{py_q} {srv_q} --engine strata --config {json_q} --host \"${{LAN_HOST:-127.0.0.1}}\" --port \"$PORT\"\n"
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
        crate::script::strip_win_extended_prefix(&s)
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

    // 1. 命令行开关：--config（.json 允许相对路径直接转绝对）、-m / --model / --model-path / --mmproj / --model-draft 等（仅目标存在时转绝对）
    let mut flag_targets: Vec<(&[&str], bool)> = vec![
        (&["--config"], false),
        (&["--model-path", "--model", "-m"], true),
        (&["--mmproj"], true),
        (&["--vision", "--vision-shard"], true),
        (&["--model-draft", "-md", "--draft-model"], true),
        (&["--shard"], true),
        (&["--ple-gguf"], true),
        (&["--engram"], true),
        (&["--dspark-gguf"], true),
        (&["--dfly-model"], true),
        (&["--session-cache-dir"], true),
        (&["--conversation-spill-dir"], true),
        (&["--ngram"], true),
        (&["--dflash"], true),
        (&["--mtp", "--mtp-gguf", "--mtp-dir"], true),
        (&["--dmtp5"], true),
        (&["--spec-pack"], true),
        (&["--lora", "--lora-scaled"], true),
        (&["--control-vector", "--control-vector-scaled"], true),
        (&["--chat-template-file"], true),
        (&["--grammar-file"], true),
        (&["--slot-save-path"], true),
        (&["--cache-disk", "-cdisk"], true),
        (&["--tokenizer"], true),
        (&["--vocoder"], true),
        (&["--ssl-key-file", "--ssl-cert-file"], true),
        (&["--api-key-file"], true),
        (&["--log-file"], true),
        (&["--models-dir", "--models-preset"], true),
        (&["--media-path"], true),
        (&["--path"], true),
        (&["--expert-profile"], true),
        (&["--pack"], true),
        (&["--native"], true),
        (&["--native-dense-gguf"], true),
    ];
    let first_non_empty = content
        .trim_start_matches('\u{FEFF}')
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let content_low = content.to_ascii_lowercase();
    let is_bat_set_assign = |ll: &str| -> bool {
        let Some(rest) = ll.strip_prefix("set ").or_else(|| ll.strip_prefix("set\t")) else {
            return false;
        };
        let rest = rest.trim_start().trim_start_matches('"');
        let Some((lhs, _)) = rest.split_once('=') else {
            return false;
        };
        let lhs = lhs.trim();
        !lhs.is_empty()
            && !lhs.starts_with('-')
            && lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let has_bat_markers = content_low.contains("@echo")
        || content_low.contains("%~dp0")
        || content.lines().any(|l| {
            let ll = l.trim_start().to_ascii_lowercase();
            is_bat_set_assign(&ll)
                || ll.starts_with("cd /d ")
                || ll.starts_with("rem ")
                || ll == "rem"
                || ll.starts_with("::")
                || ll.starts_with("setlocal")
                || ll == "pause"
                || ll.starts_with("pause ")
                || ll.starts_with("chcp ")
                || ll.starts_with("call ")
                || ll.contains(".exe")
        });
    let is_posix_sh = first_non_empty.starts_with("#!")
        || content_low.contains("$(dirname ")
        || (!has_bat_markers
            && content.lines().any(|l| {
                if is_script_comment(l) {
                    return false;
                }
                let t = l.trim_start();
                t.starts_with("export ")
                    || t.starts_with("export\t")
                    || t.starts_with("./")
                    || t.starts_with("../")
                    || t.contains(" ./")
                    || t.contains(" ../")
            }));
    let esc_bat_pct = |s: &str| -> String { s.replace('%', "%%") };
    let bat_needs_quote = |s: &str| -> bool {
        s.contains(char::is_whitespace)
            || s.chars()
                .any(|c| matches!(c, '&' | '|' | '^' | '%' | '!' | '(' | ')' | ',' | ';' | '='))
    };
    let format_abs_cli = |abs: &str, force_quote: bool| -> String {
        if is_posix_sh {
            let needs_quote = force_quote
                || abs.contains(char::is_whitespace)
                || abs.chars().any(|c| {
                    matches!(
                        c,
                        '$' | '`' | '"' | '\'' | '\\' | '&' | '|' | ';' | '(' | ')' | '<' | '>' | '*' | '?' | '[' | ']' | '!' | '#' | '='
                    )
                });
            if needs_quote {
                escape_sh_single(abs)
            } else {
                abs.to_string()
            }
        } else {
            let safe = esc_bat_pct(abs);
            let needs_quote = force_quote || bat_needs_quote(&safe);
            if !needs_quote {
                return safe;
            }
            // Windows 命令行中末尾 `\` 紧接 `"` 会转义闭合引号，需成对加倍
            let trail_bs = safe.chars().rev().take_while(|&c| c == '\\').count();
            let mut out_q = String::with_capacity(safe.len() + trail_bs + 4);
            out_q.push('"');
            out_q.push_str(&safe);
            for _ in 0..trail_bs {
                out_q.push('\\');
            }
            out_q.push('"');
            out_q
        }
    };
    let is_non_exec_line = |line: &str| -> bool {
        let low = line.trim_start().to_ascii_lowercase();
        is_script_comment(line)
            || is_var_assign_line(line)
            || low.starts_with("echo ")
            || low.starts_with("echo\t")
            || low.starts_with("echo.")
            || low.starts_with("title ")
            || low.starts_with("printf ")
    };
    for (aliases, require_exists) in flag_targets.drain(..) {
        let mut seen_raw: Vec<String> = Vec::new();
        for line in out.lines() {
            if is_non_exec_line(line) {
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
                    if cand.is_empty() || cand.starts_with('-') {
                        continue;
                    }
                    if aliases[0] == "--vision" && is_vision_mode_keyword(cand) {
                        continue;
                    }
                    if aliases[0] == "--config" && !cand.to_ascii_lowercase().ends_with(".json") {
                        continue;
                    }
                    if !seen_raw.iter().any(|x| x == cand) {
                        seen_raw.push(cand.to_string());
                    }
                }
            }
        }
        for raw_val in seen_raw {
            if let Some(abs) = resolve_if_relative(&raw_val, require_exists) {
                let formatted = format_abs_cli(&abs, aliases[0] == "--config");
                // 逐行精准替换「该 alias 后紧跟该 raw_val」的匹配，避免多个 --lora/--control-vector 串位覆盖
                let raw_esc = regex::escape(&raw_val);
                let alias_res: Vec<regex::Regex> = aliases
                    .iter()
                    .filter_map(|f| {
                        let f_esc = regex::escape(f);
                        regex::Regex::new(&format!(
                            r#"(?P<lead>^|\s)(?:"(?P<qf>{})(?P<qsep>\s*=\s*){}"|(?P<uf>{})(?P<usep>\s*=\s*|\s+)(?:"{}"|'{}'|{}))(?P<trail>\s|$)"#,
                            f_esc, raw_esc, f_esc, raw_esc, raw_esc, raw_esc
                        ))
                        .ok()
                    })
                    .collect();
                let crlf_f = out.contains("\r\n");
                let nl_f = if crlf_f { "\r\n" } else { "\n" };
                let trail_f = out.ends_with('\n');
                let mut changed_f = false;
                let mut lines_f: Vec<String> = Vec::new();
                for raw_line in out.lines() {
                    let line = raw_line.trim_end_matches('\r');
                    if !is_non_exec_line(line) && line.contains(&raw_val) {
                        let mut cur = line.to_string();
                        let mut line_hit = false;
                        for re in &alias_res {
                            let next = re
                                .replace_all(&cur, |caps: &regex::Captures| {
                                    let lead = caps.name("lead").map(|m| m.as_str()).unwrap_or("");
                                    let flag = caps
                                        .name("qf")
                                        .or_else(|| caps.name("uf"))
                                        .map(|m| m.as_str())
                                        .unwrap_or(aliases[0]);
                                    let sep = caps
                                        .name("qsep")
                                        .or_else(|| caps.name("usep"))
                                        .map(|m| m.as_str())
                                        .unwrap_or(" ");
                                    let trail =
                                        caps.name("trail").map(|m| m.as_str()).unwrap_or("");
                                    let out_sep = if sep.contains('=') { "=" } else { " " };
                                    format!("{}{}{}{}{}", lead, flag, out_sep, formatted, trail)
                                })
                                .into_owned();
                            if next != cur {
                                cur = next;
                                line_hit = true;
                            }
                        }
                        if line_hit {
                            lines_f.push(cur);
                            changed_f = true;
                            continue;
                        }
                    }
                    lines_f.push(line.to_string());
                }
                if changed_f {
                    out = lines_f.join(nl_f);
                    if trail_f {
                        out.push_str(nl_f);
                    }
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
                replaced_line = Some(format!("cd /d \"{}\"", esc_bat_pct(&abs_src_dir)));
            } else if low == "cd \"%~dp0\"" || low == "cd %~dp0" || low == "cd \"%~dp0\\\"" {
                replaced_line = Some(format!("cd \"{}\"", esc_bat_pct(&abs_src_dir)));
            } else if low == "cd \"$(dirname \"$0\")\""
                || low == "cd \"$(dirname -- \"$0\")\""
                || low == "cd $(dirname \"$0\")"
            {
                replaced_line = Some(format!("cd {}", escape_sh_single(&abs_src_dir)));
            }
            // 2b. 变量赋值行：
            // (i) 任意纯脚本目录变量赋值（如 set "DIR=%~dp0" / DIR="$(dirname "$0")"），避免未列举的新参数引用 %DIR% 时跑偏；
            // (ii) 常见路径变量 MODEL / MMPROJ / DRAFT / DFLASH / MTP / LORA / BIN / SERVER / LLAMA_DIR 等（兼容大小写与 export）。
            if replaced_line.is_none() {
                let abs_src_dp0 = format!("{}\\", abs_src_dir.trim_end_matches(['\\', '/']));
                let is_dp0_rhs = |raw: &str| -> bool {
                    let v = raw.trim().trim_matches('"').trim_matches('\'').to_ascii_lowercase();
                    matches!(v.as_str(), "%~dp0" | "%~dp0\\" | "%~dp0/")
                };
                let is_dirname_rhs = |raw: &str| -> bool {
                    let v = raw.trim().trim_matches('"').trim_matches('\'');
                    matches!(
                        v,
                        "$(dirname \"$0\")" | "$(dirname -- \"$0\")" | "$(dirname '$0')" | "$(dirname $0)"
                    )
                };
                let is_valid_shell_ident = |s: &str| -> bool {
                    let mut chars = s.chars();
                    let Some(first) = chars.next() else {
                        return false;
                    };
                    (first.is_ascii_alphabetic() || first == '_')
                        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
                };
                if low.starts_with("set ") || low.starts_with("set\t") {
                    let rest = trimmed[3..].trim();
                    let quoted = rest.starts_with('"') && rest.ends_with('"');
                    let inner = rest.trim_matches('"');
                    if let Some((lhs, val)) = inner.split_once('=') {
                        let key_lhs = lhs.trim();
                        if is_valid_shell_ident(key_lhs) && is_dp0_rhs(val) {
                            let safe_dp0 = esc_bat_pct(&abs_src_dp0);
                            replaced_line = Some(if quoted || bat_needs_quote(&safe_dp0) {
                                format!("set \"{}={}\"", key_lhs, safe_dp0)
                            } else {
                                format!("set {}={}", key_lhs, safe_dp0)
                            });
                        }
                    }
                } else {
                    let (export_pfx, assign_part) = if low.starts_with("export ") || low.starts_with("export\t") {
                        ("export ", trimmed[6..].trim())
                    } else {
                        ("", trimmed)
                    };
                    if let Some((lhs, val)) = assign_part.split_once('=') {
                        let key_lhs = lhs.trim();
                        if is_valid_shell_ident(key_lhs) && is_dirname_rhs(val) {
                            replaced_line = Some(format!("{}{}={}", export_pfx, key_lhs, escape_sh_single(&abs_src_dir)));
                        }
                    }
                }
            }
            if replaced_line.is_none() {
                for key in [
                    "MODEL",
                    "MMPROJ",
                    "DRAFT",
                    "DRAFT_MODEL",
                    "DFLASH",
                    "MTP",
                    "LORA",
                    "TOKENIZER",
                    "SPEC_PACK",
                    "VOCODER",
                    "CHAT_TEMPLATE",
                    "CFG",
                    "CONFIG",
                    "NGRAM",
                    "SHARD",
                    "PLE",
                    "BIN",
                    "SERVER",
                    "LLAMA_DIR",
                ] {
                    if low.starts_with("set ") || low.starts_with("set\t") {
                        let rest = trimmed[3..].trim();
                        let quoted = rest.starts_with('"') && rest.ends_with('"');
                        let inner = rest.trim_matches('"');
                        if let Some((lhs, val)) = inner.split_once('=') {
                            if lhs.trim().eq_ignore_ascii_case(key) {
                                if let Some(abs) = resolve_if_relative(val, true) {
                                    let safe_abs = esc_bat_pct(&abs);
                                    replaced_line = Some(if quoted || bat_needs_quote(&safe_abs) {
                                        format!("set \"{}={}\"", lhs.trim(), safe_abs)
                                    } else {
                                        format!("set {}={}", lhs.trim(), safe_abs)
                                    });
                                    break;
                                }
                            }
                        }
                    } else {
                        let (export_pfx, assign_part) = if low.starts_with("export ") || low.starts_with("export\t") {
                            ("export ", trimmed[6..].trim())
                        } else {
                            ("", trimmed)
                        };
                        if let Some((lhs, val)) = assign_part.split_once('=') {
                            if lhs.trim().eq_ignore_ascii_case(key) {
                                if let Some(abs) = resolve_if_relative(val, true) {
                                    replaced_line = Some(format!("{}{}={}", export_pfx, lhs.trim(), escape_sh_single(&abs)));
                                    break;
                                }
                            }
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
                            let formatted = format_abs_cli(&abs, first_span.starts_with('"'));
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
pub(in crate::script) fn resolve_strata_server_entry(cwd: &str, strata_hint: &str) -> (String, String, String) {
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

/// 若 Strata 运行配置 JSON 里的 `cwd` 指向已被 Strata 升级删掉的旧目录，
/// 且当前已解析到有效的 `valid_work_dir`，自动写回新目录避免 `server.py` 报 WinError 267 (`NotADirectoryError`)。
pub(in crate::script) fn repair_stale_strata_config_cwd(
    cfg_path: &Path,
    valid_work_dir: &str,
) -> bool {
    let wd_trim = valid_work_dir.trim();
    if wd_trim.is_empty() || !Path::new(wd_trim).is_dir() {
        return false;
    }
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(mut v) = parse_json_str(&raw) else {
        return false;
    };
    let Some(old_cwd) = v.get("cwd").and_then(|s| s.as_str()).map(str::trim) else {
        return false;
    };
    if old_cwd.is_empty() || Path::new(old_cwd).is_dir() {
        return false;
    }
    let Some(obj) = v.as_object_mut() else {
        return false;
    };
    obj.insert(
        "cwd".to_string(),
        serde_json::Value::String(wd_trim.to_string()),
    );
    let Ok(out) = serde_json::to_string_pretty(&v) else {
        return false;
    };
    crate::config::atomic_write(cfg_path, format!("{}\n", out).as_bytes()).is_ok()
}

fn dir_has_tokenizer_file(dir: &Path) -> bool {
    dir.join("vocab.json").is_file()
        || dir.join("tokenizer.json").is_file()
        || dir.join("tokenizer.model").is_file()
}

/// 检查 Strata 运行配置 JSON 的 `tokenizer` 目录是否有效（缺少或为空视为不指定，非空且含词表文件为有效）。
pub(in crate::script) fn strata_config_tokenizer_is_valid(cfg_path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(v) = parse_json_str(&raw) else {
        return false;
    };
    match v.get("tokenizer").and_then(|s| s.as_str()).map(str::trim) {
        Some(tok) if !tok.is_empty() => dir_has_tokenizer_file(Path::new(tok)),
        _ => true,
    }
}

/// 若 Strata 运行配置 JSON 的 `tokenizer` 目录缺失词表文件（常见于自定义微调 `.strata` 由 setup 生成的
/// `*-custom-*` 配置未写入词表），自动从同家族已安装的 packs 目录、同架构 `strata-*.json` 或模型同目录补齐有效词表目录。
pub(in crate::script) fn repair_missing_strata_config_tokenizer(cfg_path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(mut v) = parse_json_str(&raw) else {
        return false;
    };
    let tok_raw = v
        .get("tokenizer")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .unwrap_or("");
    if tok_raw.is_empty() {
        return false;
    }
    let has_vocab = dir_has_tokenizer_file;
    if has_vocab(Path::new(tok_raw)) {
        return false;
    }

    let base_family = v
        .get("base_family")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let base_model = v
        .get("base_model")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let model_name = v
        .get("model_name")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let arch = v
        .get("arch")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let family_prefix = if !base_family.is_empty() {
        base_family.clone()
    } else if let Some((pfx, _)) = model_name.split_once("-custom-") {
        pfx.to_string()
    } else {
        String::new()
    };

    let mut replacement: Option<PathBuf> = None;

    // 1. 优先查 packs_root（如 E:\Moden\packs）下同家族词表目录
    if let Some(packs_root) = Path::new(tok_raw).parent().and_then(|p| p.parent()) {
        if packs_root.is_dir() {
            if !base_family.is_empty() && !base_model.is_empty() {
                let exact = packs_root
                    .join(format!("{}-{}", base_family, base_model))
                    .join("tokenizer");
                if has_vocab(&exact) {
                    replacement = Some(exact);
                }
            }
            if replacement.is_none() && !family_prefix.is_empty() {
                if let Ok(rd) = std::fs::read_dir(packs_root) {
                    let mut dirs: Vec<PathBuf> =
                        rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                    dirs.sort();
                    for sub in dirs {
                        let fname = sub
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if fname.starts_with(&family_prefix) {
                            let cand = sub.join("tokenizer");
                            if has_vocab(&cand) {
                                replacement = Some(cand);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. 回退同安装目录下同架构 / 同家族的 peer strata-*.json
    if replacement.is_none() {
        if let Some(install_dir) = cfg_path.parent().filter(|p| p.is_dir()) {
            if let Ok(rd) = std::fs::read_dir(install_dir) {
                let mut peers: Vec<PathBuf> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_file()
                            && *p != cfg_path
                            && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                                let low = n.to_ascii_lowercase();
                                low.starts_with("strata-") && low.ends_with(".json")
                            })
                    })
                    .collect();
                peers.sort();
                for peer in peers {
                    let Ok(praw) = std::fs::read_to_string(&peer) else {
                        continue;
                    };
                    let Ok(pv) = parse_json_str(&praw) else {
                        continue;
                    };
                    let p_arch = pv
                        .get("arch")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let p_fam = pv
                        .get("base_family")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let p_mname = pv
                        .get("model_name")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let matched = (!arch.is_empty() && p_arch == arch)
                        || (!family_prefix.is_empty()
                            && (p_fam == family_prefix || p_mname.starts_with(&family_prefix)));
                    if !matched {
                        continue;
                    }
                    if let Some(ptok) = pv
                        .get("tokenizer")
                        .and_then(|s| s.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let pdir = PathBuf::from(ptok);
                        if has_vocab(&pdir) {
                            replacement = Some(pdir);
                            break;
                        }
                    }
                }
            }
        }
    }

    // 3. 回退主模型文件所在目录、同级 tokenizer 子目录，以及跨其它模型子文件夹发现的可复用 Tokenizer
    if replacement.is_none() {
        if let Some(mfile) = strata_primary_model_file_from_config(cfg_path) {
            if let Some(mdir) = Path::new(&mfile).parent() {
                let sub = mdir.join("tokenizer");
                if has_vocab(&sub) {
                    replacement = Some(sub);
                } else if has_vocab(mdir) {
                    replacement = Some(mdir.to_path_buf());
                }
            }
            if replacement.is_none() {
                let comps = crate::script::find_model_companions_in_dirs(
                    &mfile,
                    &crate::script::global_model_dirs(),
                );
                if let Some(tok_dir) = comps.tokenizer {
                    let cand = PathBuf::from(tok_dir);
                    if has_vocab(&cand) {
                        replacement = Some(cand);
                    }
                }
            }
        }
    }

    let Some(found_dir) = replacement else {
        return false;
    };
    let Some(obj) = v.as_object_mut() else {
        return false;
    };
    obj.insert(
        "tokenizer".to_string(),
        serde_json::Value::String(found_dir.display().to_string()),
    );
    let Ok(out) = serde_json::to_string_pretty(&v) else {
        return false;
    };
    crate::config::atomic_write(cfg_path, format!("{}\n", out).as_bytes()).is_ok()
}

/// 检查 `strata-*.json` 的 `user_args` 是否包含当前引擎二进制不识别的 flag（如给 `strata-q4-lite` 写了 `--kv-offload`）。
pub(in crate::script) fn strata_config_args_are_compatible(cfg_path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(v) = parse_json_str(&raw) else {
        return false;
    };
    let Some(obj) = v.as_object() else {
        return false;
    };
    let bad_flags = incompatible_user_flags_for(obj);
    if bad_flags.is_empty() {
        return true;
    }
    for key in ["user_args", "args", "args_written"] {
        let list = json_arg_list(obj.get(key));
        if arg_groups(&list)
            .iter()
            .any(|g| group_flag(g).is_some_and(|f| bad_flags.contains(&f)))
        {
            return false;
        }
    }
    true
}

/// 从 `strata-*.json` 的 `user_args` 中自动剥离目标引擎不认识的命令行参数（如向 `strata-q4-lite` 误写入的
/// `--kv-offload` / `--kv-resident` / `--turbo` / `--fast-kernels` / `--kv-prealloc`），防止启动报 unknown option。
pub(in crate::script) fn repair_incompatible_strata_config_args(cfg_path: &Path) -> bool {
    // 第一步：Strata 0.2.34 旧配置迁移（exe 指向旧 strata-q4-lite、退役 env、--parallel→--batch、顶层 parallel、--vram-reserve 等），
    // 内部先留 *.bak 再原子写。返回 true 表示文件已按需更新（启动/导入路径据此刷新缓存）。
    let migrated = migrate_legacy_qwen4_config(cfg_path);
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return migrated;
    };
    let Ok(mut v) = parse_json_str(&raw) else {
        return migrated;
    };
    let Some(obj) = v.as_object_mut() else {
        return migrated;
    };
    let bad_flags = incompatible_user_flags_for(obj);
    if bad_flags.is_empty() {
        return migrated;
    }
    let mut changed = false;
    for key in ["user_args", "args", "args_written"] {
        if !obj.contains_key(key) {
            continue;
        }
        let raw_list = json_arg_list(obj.get(key));
        let mut groups = arg_groups(&raw_list);
        let before = groups.len();
        groups.retain(|g| group_flag(g).is_none_or(|f| !bad_flags.contains(&f)));
        if groups.len() != before {
            let flat: Vec<serde_json::Value> = groups
                .iter()
                .flatten()
                .map(|s| serde_json::Value::String(s.clone()))
                .collect();
            obj.insert(key.to_string(), serde_json::Value::Array(flat));
            changed = true;
        }
    }
    if !changed {
        return migrated;
    }
    let Ok(out) = serde_json::to_string_pretty(&v) else {
        return migrated;
    };
    let written = crate::config::atomic_write(cfg_path, format!("{}\n", out).as_bytes()).is_ok();
    migrated || written
}

/// 检测自定义 Qwen4 `.strata` 配置（`strata-q4-lite` 独立引擎，但 `model_name` 与 `--model` 文件名
/// 均非官方 `Compact`/`Balanced`/`Ultra` 规范名）：Strata 的 `qwen4_kind.is_strata_build` 只认规范名，
/// 否则会误走 GGUF 分支并强制剥离 `--vision`。返回对应的规范 `model_name`（如 `"qwen4-35b-a3b-balanced"`）
/// 供临时启动副本覆写，不改写原安装 JSON 中的 `model_name`。
pub(in crate::script) fn canonical_q4_lite_model_name_for_custom_cfg(
    cfg_path: &Path,
) -> Option<String> {
    let raw = std::fs::read_to_string(cfg_path).ok()?;
    let v = parse_json_str(&raw).ok()?;
    let obj = v.as_object()?;
    if !strata_cfg_is_qwen4_engine(obj) || strata_cfg_is_inkling_engine(obj) {
        return None;
    }
    let mname = obj
        .get("model_name")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if matches!(
        mname.as_str(),
        "qwen4-35b-a3b"
            | "qwen4-35b-a3b-compact"
            | "qwen4-35b-a3b-balanced"
            | "qwen4-35b-a3b-ultra"
    ) {
        return None;
    }
    let args = json_arg_list(obj.get("args"));
    let user = json_arg_list(obj.get("user_args"));
    let eff = effective_args(&args, &user);
    let model_fname = flag_value(&eff, "--model")
        .and_then(|p| {
            Path::new(&p)
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase())
        })
        .unwrap_or_default();
    if !model_fname.ends_with(".strata") {
        return None;
    }
    if matches!(
        model_fname.as_str(),
        "qwen4-35b-a3b-compact.strata"
            | "qwen4-35b-a3b-balanced.strata"
            | "qwen4-35b-a3b-ultra.strata"
            | "qwen4-35b-a3b-compact-v3.strata"
            | "qwen4-35b-a3b-balanced-v3.strata"
            | "qwen4-35b-a3b-ultra-v3.strata"
    ) {
        return None;
    }

    let base_model = obj
        .get("base_model")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let tier = if matches!(base_model.as_str(), "compact" | "balanced" | "ultra") {
        base_model.as_str()
    } else if mname.contains("compact") || model_fname.contains("compact") {
        "compact"
    } else if mname.contains("ultra") || model_fname.contains("ultra") {
        "ultra"
    } else {
        "balanced"
    };
    Some(format!("qwen4-35b-a3b-{}", tier))
}

/// 仅用于临时启动副本：覆写 `model_name` 以让 Strata `qwen4_kind.is_strata_build` 识别为 `.strata` 独立引擎。
pub(in crate::script) fn rewrite_strata_config_model_name(
    cfg_path: &Path,
    new_model_name: &str,
) -> bool {
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(mut v) = parse_json_str(&raw) else {
        return false;
    };
    let Some(obj) = v.as_object_mut() else {
        return false;
    };
    obj.insert(
        "model_name".to_string(),
        serde_json::Value::String(new_model_name.to_string()),
    );
    let Ok(out) = serde_json::to_string_pretty(&v) else {
        return false;
    };
    crate::config::atomic_write(cfg_path, format!("{}\n", out).as_bytes()).is_ok()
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
    let port = load_strata_port_from_config(src).unwrap_or_else(|| "8080".to_string());
    let cwd = v.get("cwd").and_then(|s| s.as_str()).unwrap_or("");
    let (work_dir, python, server_py) = resolve_strata_server_entry(cwd, strata_hint);
    let _ = repair_stale_strata_config_cwd(src, &work_dir);
    let _ = repair_missing_strata_config_tokenizer(src);
    let _ = repair_incompatible_strata_config_args(src);

    // 获取规范化的绝对路径（Windows 下去掉 \\?\ 前缀，避免 cmd/python 不认）
    let abs_json = std::fs::canonicalize(src)
        .unwrap_or_else(|_| src.to_path_buf())
        .display()
        .to_string();
    let abs_json = crate::script::strip_win_extended_prefix(&abs_json);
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
    let safe_raw: String = model_name
        .chars()
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let safe_trimmed = safe_raw.trim().trim_matches('.').trim();
    let safe_name = if safe_trimmed.is_empty() {
        "strata".to_string()
    } else {
        let up = safe_trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
        let reserved = matches!(
            up.as_str(),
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
        if reserved {
            format!("strata_{}", safe_trimmed)
        } else {
            safe_trimmed.to_string()
        }
    };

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
        if dst.exists() {
            return Err(crate::i18n::t("目标脚本文件名冲突过多，请手动清理后重试").to_string());
        }
    }

    let safe_meta_name = sanitize_meta_line(&model_name);
    let note = sanitize_meta_line(&format!("从 Strata 配置导入：{}", json_fname));
    let (bat_meta_name, bat_note) = (
        crate::script::sanitize_bat_metadata_value(&safe_meta_name),
        crate::script::sanitize_bat_metadata_value(&note),
    );
    let content = if cfg!(windows) {
        let cd_line = if work_dir.is_empty() {
            String::new()
        } else {
            format!("cd /d \"{}\"\r\n", escape_bat_quoted(&work_dir))
        };
        let py_q = escape_bat_quoted(&python);
        let srv_q = escape_bat_quoted(&server_py);
        let json_q = escape_bat_quoted(&abs_json);
        format!(
            "@echo off\r\nsetlocal DisableDelayedExpansion\r\nchcp 65001 >nul\r\nrem @num {num}\r\nrem @name {bat_meta_name}\r\nrem @kind strata\r\nrem @port {port}\r\nrem @note {bat_note}\r\n\r\nset \"PORT={port}\"\r\nif \"%LAN_HOST%\"==\"\" set \"LAN_HOST=127.0.0.1\"\r\n{cd_line}\"{py_q}\" \"{srv_q}\" --engine strata --config \"{json_q}\" --host %LAN_HOST% --port %PORT%\r\n"
        )
    } else {
        let cd_line = if work_dir.is_empty() {
            String::new()
        } else {
            format!("cd {} || exit 1\n", escape_sh_single(&work_dir))
        };
        let py_q = escape_sh_single(&python);
        let srv_q = escape_sh_single(&server_py);
        let json_q = escape_sh_single(&abs_json);
        format!(
            "#!/usr/bin/env bash\n# @num {num}\n# @name {safe_meta_name}\n# @kind strata\n# @port {port}\n# @note {note}\n\nif [ \"${{1:-}}\" = \"--stop\" ]; then exit 0; fi\nPORT={port}\n{cd_line}{py_q} {srv_q} --engine strata --config {json_q} --host \"${{LAN_HOST:-127.0.0.1}}\" --port \"$PORT\"\n"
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

/// 将 `ModelParams` 转为 `StrataTuneParams`（用于模型库 Strata 页一键回写关联 `strata-*.json`）。
pub fn model_params_to_strata_params(p: &crate::model_store::ModelParams) -> StrataTuneParams {
    StrataTuneParams {
        context: p.ctx.trim().to_string(),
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
        // 路由自 Strata 0.2.34 起退役：即使模型库 JSON 里残留旧值也不带进脚本参数
        qwen4_route: String::new(),
        ram_keep_gib: p.ram_keep_gib.trim().to_string(),
        thinking: p.reasoning.trim().to_ascii_lowercase(),
        effort: super::normalize_strata_effort_union(&p.reasoning_effort),
    }
}

/// 从 `strata-*.json` 运行配置同步 Strata 启动参数、视觉模式/mmproj、PLE/N-gram 与 API Key 到 `ModelParams` 与 `mmproj`。
pub fn apply_strata_config_to_model(
    cfg_path: &Path,
    params: &mut crate::model_store::ModelParams,
    mmproj: &mut String,
) -> bool {
    let Some(sp) = load_strata_params_from_config(cfg_path) else {
        return false;
    };
    let eff_shape = std::fs::read_to_string(cfg_path)
        .ok()
        .and_then(|raw| parse_json_str(&raw).ok())
        .and_then(|v| v.as_object().map(strata_cfg_effort_shape))
        .unwrap_or("");
    params.ctx = sp.context;
    params.parallel = sp.parallel;
    params.kv = sp.kv;
    params.drafting = sp.drafting;
    params.draft = sp.draft;
    params.draft_vocab = sp.draft_vocab;
    let mtp_v = sp.mtp.trim().to_ascii_lowercase();
    params.mtp = if matches!(mtp_v.as_str(), "on" | "off" | "auto") {
        mtp_v
    } else {
        String::new()
    };
    params.split_engine = sp.split_engine;
    params.no_api_key = sp.no_api_key;
    params.turbo = sp.turbo;
    params.fast_kernels = sp.fast_kernels;
    params.deterministic = sp.deterministic;
    params.kv_prealloc = sp.kv_prealloc;
    params.kv_offload = sp.kv_offload;
    params.kv_resident = sp.kv_resident;
    params.tune_allow_small = sp.tune_allow_small;
    params.gpu = sp.gpu;
    params.idle_unload = sp.idle_unload;
    params.lazy_load = sp.lazy_load;
    params.qwen4_route.clear();
    params.ram_keep_gib = sp.ram_keep_gib;
    params.reasoning = sp.thinking.trim().to_ascii_lowercase();
    params.reasoning_effort =
        crate::model_store::normalize_effort_for_strata_shape(&sp.effort, eff_shape)
            .unwrap_or_default();
    if let Some(ex) = load_strata_extra_from_config(cfg_path) {
        if !ex.ple_gguf.trim().is_empty() {
            params.ple_gguf = ex.ple_gguf.trim().to_string();
        }
        if !ex.ngram.trim().is_empty() {
            params.ngram = ex.ngram.trim().to_string();
        }
        if params.mtp.trim().is_empty() {
            let mmode = ex.qwen4_mtp_mode.trim().to_ascii_lowercase();
            if matches!(mmode.as_str(), "off" | "on" | "auto") {
                params.mtp = mmode;
            }
        }
        let th = ex.thinking.trim().to_ascii_lowercase();
        if matches!(th.as_str(), "on" | "off") {
            params.reasoning = th;
        }
        let ef = crate::model_store::normalize_effort_for_strata_shape(&ex.effort, eff_shape)
            .unwrap_or_default();
        if !ef.is_empty() {
            params.reasoning_effort = ef;
        }
    }
    if let Some(vc) = load_strata_vision_from_config(cfg_path) {
        params.vision = if !vc.enabled {
            "off".to_string()
        } else if vc.gpu {
            "gpu".to_string()
        } else {
            "cpu".to_string()
        };
        if mmproj.trim().is_empty() && !vc.mmproj.trim().is_empty() {
            *mmproj = vc.mmproj.trim().to_string();
        }
    }
    if !params.no_api_key && params.api_key.trim().is_empty() {
        if let Some(k) = read_strata_config_api_key(cfg_path) {
            params.api_key = k;
        }
    }
    true
}

#[cfg(test)]
mod strata_cfg_gpu_tests {
    use super::*;

    #[test]
    fn test_save_single_gpu_clears_stale_base_args_gpu_flag() {
        let tmp = std::env::temp_dir().join(format!(
            "ai-launcher-strata-gpu-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
        let init = r#"{
  "model_name": "test-model",
  "gpu": "0,1",
  "args": ["--model", "m.strata", "--gpu", "0,1", "--max-context", "65536"],
  "user_args": ["--gpu", "0,1"]
}
"#;
        if std::fs::write(&tmp, init).is_err() {
            return;
        }
        let mut p = load_strata_params_from_config(&tmp).expect("load initial config");
        assert_eq!(p.gpu, "0,1");

        // 切回单卡 "0" 并保存
        p.gpu = "0".to_string();
        save_strata_params_to_config(&tmp, &p).expect("save single gpu");

        let reloaded = load_strata_params_from_config(&tmp).expect("reload config");
        assert_eq!(reloaded.gpu, "0", "重载后应读到单卡 0 而非旧的 0,1");

        let raw = std::fs::read_to_string(&tmp).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["gpu"], serde_json::Value::from(0u64));
        let args = json_arg_list(v.get("args"));
        assert!(!flag_present(&args, "--gpu"), "args 中残留的 --gpu 应被清除");
        let user_args = json_arg_list(v.get("user_args"));
        assert!(!flag_present(&user_args, "--gpu"), "user_args 中的 --gpu 应被清除");

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_save_context_uses_hy4_flash_context_flag() {
        for arch in ["hy4flash", "hy_v4_flash", " hy4-flash "] {
            let tmp = std::env::temp_dir().join(format!(
                "ai-launcher-strata-hy4-{}-{}.json",
                arch.trim(),
                std::process::id()
            ));
            let init = format!(
                "{{\n  \"model_name\": \"hy4-test\",\n  \"arch\": \"{}\",\n  \"args\": [\"--model\", \"m.strata\"],\n  \"user_args\": []\n}}\n",
                arch
            );
            std::fs::write(&tmp, init).unwrap();
            let mut p = load_strata_params_from_config(&tmp).expect("load hy4 config");
            p.context = "32k".to_string();
            save_strata_params_to_config(&tmp, &p).expect("save hy4 ctx");
            let raw = std::fs::read_to_string(&tmp).unwrap();
            let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let user_args = json_arg_list(v.get("user_args"));
            assert_eq!(
                flag_value(&user_args, "--context").as_deref(),
                Some("32768"),
                "arch={arch} 应写入 --context 而非 --max-context: {user_args:?}"
            );
            assert!(!flag_present(&user_args, "--max-context"));
            let _ = std::fs::remove_file(&tmp);
        }
    }

    #[test]
    fn test_save_multi_gpu_trims_spaces_around_commas() {
        let tmp = std::env::temp_dir().join(format!(
            "ai-launcher-strata-gpu-trim-{}.json",
            std::process::id()
        ));
        let init = "{\n  \"model_name\": \"gpu-trim-test\",\n  \"args\": [\"--model\", \"m.strata\"],\n  \"user_args\": []\n}\n";
        std::fs::write(&tmp, init).unwrap();
        let mut p = load_strata_params_from_config(&tmp).expect("load config");
        p.gpu = " 0 , 1 ".to_string();
        save_strata_params_to_config(&tmp, &p).expect("save trimmed multi-gpu");
        let raw = std::fs::read_to_string(&tmp).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v.get("gpu").and_then(|x| x.as_str()), Some("0,1"));
        let user_args = json_arg_list(v.get("user_args"));
        assert_eq!(flag_value(&user_args, "--gpu").as_deref(), Some("0,1"));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_set_strata_config_port_syncs_args_written_and_bare_q4_lite_exe() {
        let tmp = std::env::temp_dir().join(format!(
            "ai-launcher-strata-port-sync-{}.json",
            std::process::id()
        ));
        let init = r#"{
  "model_name": "q4-test",
  "exe": "strata-q4-lite.exe",
  "port": 8080,
  "args": ["--model", "m.strata", "--port", "8080"],
  "args_written": ["--model", "m.strata", "--port=8080"],
  "user_args": ["--kv-offload", "cpu"]
}
"#;
        std::fs::write(&tmp, init).unwrap();
        set_strata_config_port(&tmp, "18080").expect("set port");
        assert!(repair_incompatible_strata_config_args(&tmp));
        let raw = std::fs::read_to_string(&tmp).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["port"], serde_json::Value::from(18080u64));
        let args_written = json_arg_list(v.get("args_written"));
        assert_eq!(flag_value(&args_written, "--port").as_deref(), Some("18080"));
        let user_args = json_arg_list(v.get("user_args"));
        assert!(!flag_present(&user_args, "--kv-offload"));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_save_qwen4_vision_syncs_own_gguf_files_mmproj() {
        let tmp = std::env::temp_dir().join(format!(
            "ai-launcher-strata-q4-vis-{}.json",
            std::process::id()
        ));
        let init = r#"{
  "model_name": "qwen4-35b-a3b-balanced",
  "arch": "qwen4exp_q4_lite",
  "own_gguf_files": {
    "shard1": "/models/qwen4.gguf",
    "mmproj": "/old/mmproj.gguf"
  },
  "args": ["--model", "/models/qwen4.gguf", "--vision", "/old/mmproj.gguf"],
  "user_args": []
}
"#;
        std::fs::write(&tmp, init).unwrap();
        let cfg = StrataVisionConfig {
            enabled: true,
            mmproj: "/shared/mmproj.gguf".to_string(),
            gpu: true,
            ..Default::default()
        };
        save_strata_vision_to_config(&tmp, &cfg).expect("save qwen4 vision");
        let raw = std::fs::read_to_string(&tmp).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            v["own_gguf_files"]["mmproj"].as_str(),
            Some("/shared/mmproj.gguf"),
            "Qwen4 视觉保存应同步更新 own_gguf_files.mmproj"
        );
        let args = json_arg_list(v.get("args"));
        assert_eq!(flag_value(&args, "--vision").as_deref(), Some("/shared/mmproj.gguf"));
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Strata 0.2.34 迁移回归：旧 strata-q4-lite / STRATA_QWEN4_ON_MAIN / --parallel / --vram-reserve 的一次性升级行为。
#[cfg(test)]
mod strata_034_migration_tests {
    use super::*;

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai-launcher-034-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_migrate_value_legacy_qwen4_config() {
        let mut v: serde_json::Value = serde_json::from_str(
            r#"{
              "exe": "component:strata-q4-lite/strata-q4-lite",
              "model_name": "qwen4-35b-a3b-balanced",
              "env": {"STRATA_QWEN4_ON_MAIN": "0", "SAYA_KEEP": "yes"},
              "parallel": 3,
              "vram_reserve_mib": 2048,
              "args": ["--native", "m.strata", "--parallel", "2", "--vram-reserve", "512"],
              "user_args": ["--vram-reserve", "1024", "--vram-reserve-mib", "888", "--turbo"]
            }"#,
        )
        .unwrap();
        assert!(migrate_legacy_qwen4_config_value(&mut v));
        assert_eq!(v["exe"].as_str(), Some("component:strata-q4-lite"));
        assert_eq!(v["arch"].as_str(), Some("qwen4exp_q4_lite"), "只靠旧 exe 识别的 Qwen4 需补回 arch");
        let env = v["env"].as_object().unwrap();
        assert!(!env.contains_key("STRATA_QWEN4_ON_MAIN"));
        assert_eq!(env.get("SAYA_KEEP").and_then(|x| x.as_str()), Some("yes"));
        assert!(v.get("parallel").is_none(), "顶层 parallel 应迁成 --batch 后删除");
        assert_eq!(v["vram_reserve_mib"].as_u64(), Some(2048), "顶层显存预留保留");

        let args = json_arg_list(v.get("args"));
        assert!(!flag_present(&args, "--parallel"), "{args:?}");
        // base 层已有 --parallel 2 时先转成 --batch 2，顶层 parallel 3 随之丢弃（不重复写）
        assert_eq!(flag_value(&args, "--batch").as_deref(), Some("2"), "{args:?}");
        // base 层 --vram-reserve 512 应转写成 --vram-reserve-mib 512 保留用户设定
        assert!(!flag_present(&args, "--vram-reserve"), "{args:?}");
        assert_eq!(flag_value(&args, "--vram-reserve-mib").as_deref(), Some("512"));
        let user = json_arg_list(v.get("user_args"));
        // user 层已有 --vram-reserve-mib 888，旧的 --vram-reserve 直接剥离、不改写现有预留值
        assert!(!flag_present(&user, "--vram-reserve"), "{user:?}");
        assert_eq!(flag_value(&user, "--vram-reserve-mib").as_deref(), Some("888"));
        assert!(flag_present(&user, "--turbo"));

        // 幂等：再迁移一次不应再有变更
        assert!(!migrate_legacy_qwen4_config_value(&mut v));
    }

    #[test]
    fn test_migrate_file_creates_backup_and_env_only_key_is_removed() {
        let td = tmp_dir("file");
        let cfg = td.join("strata-legacy.json");
        let original = r#"{
  "exe": "component:strata-q4-lite",
  "model_name": "qwen4-35b-a3b-balanced-v3",
  "env": {"STRATA_QWEN4_ON_MAIN": "1"},
  "args": ["--native", "m.strata"],
  "user_args": ["--parallel", "1"]
}"#;
        std::fs::write(&cfg, original).unwrap();

        assert!(migrate_legacy_qwen4_config(&cfg));
        let bak = cfg.with_file_name(format!(
            "{}.bak",
            cfg.file_name().unwrap().to_string_lossy()
        ));
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), original, "备份应为迁移前原文");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(v["exe"].as_str(), Some("component:strata-q4-lite"));
        assert!(v.get("env").is_none(), "env 删空后连 env 一起移除");
        let user = json_arg_list(v.get("user_args"));
        assert_eq!(flag_value(&user, "--batch").as_deref(), Some("1"));
        assert!(!flag_present(&user, "--parallel"));
        // 二次调用幂等，且不覆盖已有备份
        assert!(!migrate_legacy_qwen4_config(&cfg));
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), original);
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_non_strata_json_untouched() {
        let mut v = serde_json::json!({"name": "model.x", "n_ctx": 4096, "parallel": 2});
        assert!(!migrate_legacy_qwen4_config_value(&mut v));
        assert_eq!(v["parallel"].as_u64(), Some(2));
        assert!(v.get("exe").is_none());
    }

    #[test]
    fn test_load_and_save_legacy_qwen4_config_uses_main_engine_batch() {
        let td = tmp_dir("loadsave");
        let cfg = td.join("strata-qwen4.json");
        let init = r#"{
  "exe": "strata-q4-lite.exe",
  "model_name": "qwen4-35b-a3b-balanced",
  "args": ["--model", "m.strata", "--max-ctx", "131072", "--parallel", "2"],
  "user_args": ["--vram-reserve", "1024", "--turbo"]
}"#;
        std::fs::write(&cfg, init).unwrap();
        // 纯读取不落盘迁移，只在内存里按新规则解释
        let p = load_strata_params_from_config(&cfg).unwrap();
        assert_eq!(p.parallel, "2", "旧 --parallel 应读成主引擎并发槽");
        assert_eq!(p.qwen4_route, "");
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), init, "读取路径不应改文件");

        let mut sp = p.clone();
        sp.ram_keep_gib = "6".to_string();
        sp.kv_offload = "auto".to_string();
        sp.kv_resident = "8k".to_string();
        sp.turbo = "turbo".to_string();
        let ignored = save_strata_params_to_config(&cfg, &sp).unwrap();
        assert!(ignored.iter().any(|x| x.contains("kv_offload") || x.contains("turbo")), "{ignored:?}");
        let raw = std::fs::read_to_string(&cfg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["exe"].as_str(), Some("strata.exe"), "裸 exe 名同风格迁移到主引擎");
        assert_eq!(v["arch"].as_str(), Some("qwen4exp_q4_lite"));
        assert!(v.get("env").and_then(|e| e.get("STRATA_QWEN4_ON_MAIN")).is_none());
        let args = json_arg_list(v.get("args"));
        let user = json_arg_list(v.get("user_args"));
        let all = [args.clone(), user.clone()].concat();
        assert!(!flag_present(&all, "--parallel"), "{all:?}");
        assert!(flag_present(&args, "--batch") || flag_present(&user, "--batch"), "{all:?}");
        assert!(!flag_present(&all, "--kv-offload"), "Qwen4 主引擎不接受 --kv-offload: {all:?}");
        assert!(!flag_present(&all, "--turbo"), "Qwen4 主引擎不接受 --turbo: {all:?}");
        assert_eq!(flag_value(&all, "--kv-resident").as_deref(), Some("8192"), "{all:?}");
        assert_eq!(flag_value(&all, "--vram-reserve-mib").as_deref(), Some("1024"), "旧 --vram-reserve 转为 --vram-reserve-mib: {all:?}");
        assert!(!flag_present(&all, "--vram-reserve"));
        let reloaded = load_strata_params_from_config(&cfg).unwrap();
        assert_eq!(reloaded.parallel, "2");
        assert_eq!(reloaded.ram_keep_gib, "6");
        assert!(reloaded.kv_offload.is_empty());
        // 显存预留走 extra（--vram-reserve-mib），顺带验证读回
        let extra = load_strata_extra_from_config(&cfg).unwrap();
        assert_eq!(extra.vram_reserve_mib, "1024");
        assert_eq!(extra.batch, "2");
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_save_extra_drops_retired_env_and_vram_reserve() {
        let td = tmp_dir("extra");
        let cfg = td.join("strata-qwen4-extra.json");
        let init = r#"{
  "exe": "component:strata-q4-lite",
  "model_name": "qwen4-35b-a3b-balanced",
  "env": {"STRATA_QWEN4_ON_MAIN": "1", "SAYA_KEEP": "yes"},
  "args": ["--native", "m.strata", "--vram-reserve", "512"]
}"#;
        std::fs::write(&cfg, init).unwrap();
        let mut extra = load_strata_extra_from_config(&cfg).unwrap();
        let mut lines: Vec<String> = extra.env_vars.lines().map(|s| s.to_string()).collect();
        lines.push("SAYA_NEW=1".to_string());
        lines.push("STRATA_QWEN4_ON_MAIN=0".to_string());
        extra.env_vars = lines.join("\n");
        extra.vram_reserve_mib = "1024".to_string();
        save_strata_extra_to_config(&cfg, &extra).unwrap();
        let raw = std::fs::read_to_string(&cfg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["exe"].as_str(), Some("component:strata-q4-lite"));
        let env = v["env"].as_object().unwrap();
        assert!(!env.contains_key("STRATA_QWEN4_ON_MAIN"), "退役 env 行应被跳过: {raw}");
        assert_eq!(env.get("SAYA_KEEP").and_then(|x| x.as_str()), Some("yes"));
        assert_eq!(env.get("SAYA_NEW").and_then(|x| x.as_str()), Some("1"));
        let args = json_arg_list(v.get("args"));
        assert!(!flag_present(&args, "--vram-reserve"), "旧 --vram-reserve 应清掉: {args:?}");
        // base 里旧 --vram-reserve 512 被迁移成 --vram-reserve-mib 512；本次保存的 1024 写入 user 覆盖层 + 顶层
        assert_eq!(flag_value(&args, "--vram-reserve-mib").as_deref(), Some("512"));
        assert_eq!(v["vram_reserve_mib"].as_u64(), Some(1024));
        let user = json_arg_list(v.get("user_args"));
        assert_eq!(flag_value(&user, "--vram-reserve-mib").as_deref(), Some("1024"));
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_non_qwen4_engine_keeps_parallel_flag() {
        let td = tmp_dir("hy4");
        let cfg = td.join("strata-hy4.json");
        std::fs::write(
            &cfg,
            r#"{"exe":"component:strata","arch":"hy4flash","args":["--model","m.strata"],"user_args":[]}"#,
        )
        .unwrap();
        let mut sp = load_strata_params_from_config(&cfg).unwrap();
        sp.parallel = "3".to_string();
        save_strata_params_to_config(&cfg, &sp).unwrap();
        let raw = std::fs::read_to_string(&cfg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let user = json_arg_list(v.get("user_args"));
        assert_eq!(flag_value(&user, "--parallel").as_deref(), Some("3"), "{user:?}");
        assert!(!flag_present(&user, "--batch"), "非 Qwen4 仍写 --parallel: {user:?}");
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_load_strata_vision_treats_explicit_off_flag_as_disabled() {
        let td = tmp_dir("visoff");
        let cfg = td.join("strata-visoff.json");
        std::fs::write(
            &cfg,
            r#"{"args":["--model","m.strata","--vision","off"],"user_args":[]}"#,
        )
        .unwrap();
        let vis = load_strata_vision_from_config(&cfg).expect("load vision");
        assert!(!vis.enabled, "显式 --vision off 不应判定为开启视觉");
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_apply_strata_config_to_model_clears_removed_thinking_and_effort() {
        let td = tmp_dir("clrthink");
        let cfg = td.join("strata-clrthink.json");
        std::fs::write(
            &cfg,
            "{\"model_name\":\"t\",\"args\":[\"--model\",\"m.strata\"],\"user_args\":[]}",
        )
        .unwrap();
        let mut params = crate::model_store::ModelParams {
            reasoning: "on".into(),
            reasoning_effort: "high".into(),
            qwen4_route: "0".into(),
            ..Default::default()
        };
        let mut mmproj = String::new();
        assert!(apply_strata_config_to_model(&cfg, &mut params, &mut mmproj));
        assert!(params.reasoning.is_empty(), "清空 thinking 后应同步清掉模型库旧值");
        assert!(params.reasoning_effort.is_empty(), "清空 effort 后应同步清掉模型库旧值");
        assert!(params.qwen4_route.is_empty());
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_save_strata_extra_rejects_invalid_spec_and_mtp_spec() {
        let td = tmp_dir("strata_extra_val");
        let cfg = td.join("strata-val.json");
        let orig = r#"{"args":["--model","m.strata"],"user_args":[]}"#;
        std::fs::write(&cfg, orig).unwrap();

        for (spec, spec_min_p, mtp_spec) in [
            ("0", "", ""),
            ("abc", "", ""),
            ("", "1.5", ""),
            ("", "NaN", ""),
            ("", "-0.1", ""),
            ("", "", "0"),
            ("", "", "bad"),
        ] {
            let extra = StrataConfigExtra {
                spec: spec.into(),
                spec_min_p: spec_min_p.into(),
                qwen4_mtp_spec: mtp_spec.into(),
                ..Default::default()
            };
            let err = save_strata_extra_to_config(&cfg, &extra).expect_err("应拒绝非法值");
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
        // 合法值与 effort 归一化应正常写入
        let ok_extra = StrataConfigExtra {
            spec: "4".into(),
            spec_min_p: "0.05".into(),
            qwen4_mtp_spec: "3".into(),
            effort: "none".into(),
            ..Default::default()
        };
        save_strata_extra_to_config(&cfg, &ok_extra).expect("合法值应写入成功");
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(saved.get("qwen4_mtp_spec").and_then(|v| v.as_u64()), Some(3));
        assert_eq!(saved.get("effort").and_then(|v| v.as_str()), Some("off"));
        let user = json_arg_list(saved.get("user_args"));
        assert_eq!(flag_value(&user, "--spec").as_deref(), Some("4"));
        assert_eq!(flag_value(&user, "--spec-min-p").as_deref(), Some("0.05"));
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_save_strata_extra_rejects_invalid_batch_draft_and_pcie() {
        let td = tmp_dir("strata_extra_val2");
        let cfg = td.join("strata-val2.json");
        let orig = r#"{"args":["--model","m.strata"],"user_args":[]}"#;
        std::fs::write(&cfg, orig).unwrap();

        for (batch, draft_cap, pcie_frac, draft_conf) in [
            ("0", "", "", ""),
            ("-1", "", "", ""),
            ("abc", "", "", ""),
            ("", "0", "", ""),
            ("", "xyz", "", ""),
            ("", "", "-0.1", ""),
            ("", "", "1.2", ""),
            ("", "", "NaN", ""),
            ("", "", "inf", ""),
            ("", "", "", "-0.01"),
            ("", "", "", "1.5"),
            ("", "", "", "bad"),
        ] {
            let extra = StrataConfigExtra {
                batch: batch.into(),
                draft_cap: draft_cap.into(),
                pcie_frac: pcie_frac.into(),
                draft_conf: draft_conf.into(),
                ..Default::default()
            };
            let err = save_strata_extra_to_config(&cfg, &extra).expect_err("应拒绝非法值");
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
        let ok_extra = StrataConfigExtra {
            batch: "4".into(),
            draft_cap: "8".into(),
            pcie_frac: "0.5".into(),
            draft_conf: "0.45".into(),
            ..Default::default()
        };
        save_strata_extra_to_config(&cfg, &ok_extra).expect("合法值应写入成功");
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        let user = json_arg_list(saved.get("user_args"));
        assert_eq!(flag_value(&user, "--batch").as_deref(), Some("4"));
        assert_eq!(flag_value(&user, "--draft-cap").as_deref(), Some("8"));
        assert_eq!(flag_value(&user, "--pcie-frac").as_deref(), Some("0.5"));
        assert_eq!(flag_value(&user, "--draft-conf").as_deref(), Some("0.45"));
        let _ = std::fs::remove_dir_all(&td);
    }
}


