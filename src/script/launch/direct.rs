//! 模型库直启（llama.cpp / Strata）参数拼装、已安装配置匹配与命令生成。

use super::*;
use super::stop::model_log_path;
use std::path::{Path, PathBuf};

/// 跨引擎切换时把 KV cache 类型规范化为 llama-server 认识的值（不兼容项直接跳过）。
fn sanitize_llama_kv(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    match s.as_str() {
        "f32" | "f16" | "bf16" | "f8_e4m3" | "q8_0" | "q4_0" | "q4_1" | "iq4_nl" | "q5_0" | "q5_1" => Some(s),
        "fp16" => Some("f16".to_string()),
        "fp8" => Some("f8_e4m3".to_string()),
        "int8" | "k8v8" => Some("q8_0".to_string()),
        "k4v4" | "int4" => Some("q4_0".to_string()),
        "k8v4" => None,
        _ => Some(s),
    }
}

fn llama_kv_is_quantized(kv: &str) -> bool {
    let s = kv.trim().to_ascii_lowercase();
    !s.is_empty() && !matches!(s.as_str(), "f32" | "f16" | "bf16")
}

/// 跨引擎切换时把 KV cache 类型规范化为 Strata 认识的值（保留 NemoChonk 0.2.47+ 原生 bf16/q8_0/q4_0/fp8 与 Glimmer 原生 auto/q5_0/q4_1/nvfp4）。
fn sanitize_strata_kv_for_model(raw: &str, is_nemochonk: bool) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if is_nemochonk {
        return match s.as_str() {
            "bf16" | "q8_0" | "q4_0" | "fp8" => Some(s),
            "int8" | "q8" => Some("q8_0".to_string()),
            "int4" | "q4" => Some("q4_0".to_string()),
            "e4m3" | "f8_e4m3" => Some("fp8".to_string()),
            _ => None,
        };
    }
    sanitize_strata_kv(&s)
}

fn sanitize_strata_kv(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    match s.as_str() {
        "int8" | "q4_0" | "k8v4" | "fp8" | "k8v8" | "fp16" | "auto" | "q5_0" | "q4_1" | "nvfp4" => {
            Some(s)
        }
        "f16" => Some("fp16".to_string()),
        "f8_e4m3" => Some("fp8".to_string()),
        "q8_0" => Some("int8".to_string()),
        "k4v4" | "int4" => Some("q4_0".to_string()),
        "bf16" | "q5_1" | "iq4_nl" | "f32" => None,
        _ => Some(s),
    }
}

fn strip_cli_api_key_flags(tokens: Vec<String>) -> Vec<String> {
    let mut filtered: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    while i < tokens.len() {
        let low = tokens[i].to_ascii_lowercase();
        if low == "--no-api-key" || low.starts_with("--api-key=") || low.starts_with("--api-key-file=") {
            i += 1;
            continue;
        }
        if low == "--api-key" || low == "--api-key-file" {
            if i + 1 < tokens.len() && !tokens[i + 1].starts_with('-') {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        filtered.push(tokens[i].clone());
        i += 1;
    }
    filtered
}

/// 迁移用户 extra 参数中已在 llama.cpp b13559+ 移除的旧 flag：
/// - `--no-mmap` / `--mlock` 合并为 `--load-mode none|mlock|mmap+mlock`（若 extra 已显式传 `--load-mode`/`-lm` 则仅剥离旧 flag）；
/// - `--draft` / `--draft-n` / `--draft-max`（含 `=...`）重写为 `--spec-draft-n-max`。
fn migrate_deprecated_llama_extra_flags(
    tokens: Vec<String>,
    struct_no_mmap: bool,
    struct_mlock: bool,
) -> Vec<String> {
    let has_explicit_load_mode = tokens.iter().any(|t| {
        let low = t.to_ascii_lowercase();
        low == "--load-mode"
            || low == "-lm"
            || low.starts_with("--load-mode=")
            || low.starts_with("-lm=")
    });
    let mut out: Vec<String> = Vec::with_capacity(tokens.len() + 2);
    let mut saw_no_mmap = struct_no_mmap;
    let mut saw_mlock = struct_mlock;
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        let low = tok.to_ascii_lowercase();
        if low == "--no-mmap" {
            saw_no_mmap = true;
            i += 1;
            continue;
        }
        if low == "--mlock" {
            saw_mlock = true;
            i += 1;
            continue;
        }
        if low == "--no-flash-attn" {
            out.push("-fa".to_string());
            out.push("off".to_string());
            i += 1;
            continue;
        }
        if (low == "-fa" || low == "--flash-attn")
            && tokens.get(i + 1).is_none_or(|n| n.starts_with('-'))
        {
            out.push("-fa".to_string());
            out.push("on".to_string());
            i += 1;
            continue;
        }
        if matches!(low.as_str(), "--draft" | "--draft-n" | "--draft-max") {
            out.push("--spec-draft-n-max".to_string());
            i += 1;
            continue;
        }
        if let Some(rest) = tok
            .get(.."--draft-max=".len())
            .filter(|p| p.eq_ignore_ascii_case("--draft-max="))
            .map(|_| &tok["--draft-max=".len()..])
            .or_else(|| {
                tok.get(.."--draft-n=".len())
                    .filter(|p| p.eq_ignore_ascii_case("--draft-n="))
                    .map(|_| &tok["--draft-n=".len()..])
            })
            .or_else(|| {
                tok.get(.."--draft=".len())
                    .filter(|p| p.eq_ignore_ascii_case("--draft="))
                    .map(|_| &tok["--draft=".len()..])
            })
        {
            out.push(format!("--spec-draft-n-max={}", rest));
            i += 1;
            continue;
        }
        out.push(tok.clone());
        i += 1;
    }
    if !has_explicit_load_mode {
        match (saw_no_mmap, saw_mlock) {
            (true, true) => {
                out.push("--load-mode".to_string());
                out.push("mlock".to_string());
            }
            (true, false) => {
                out.push("--load-mode".to_string());
                out.push("none".to_string());
            }
            (false, true) => {
                out.push("--load-mode".to_string());
                out.push("mmap+mlock".to_string());
            }
            (false, false) => {}
        }
    }
    out
}

/// 清理用户 extra 参数中 Strata 已退役或失效的标志：
/// - `--set STRATA_QWEN4_ON_MAIN=...`（0.2.34 退役）
/// - `--effort` 按目标模型 shape 家族规范化（保留 Glimmer `medium`、DSV41 `none/medium/max`、NemoChonk `max`；主引擎/Qwen4 将 `medium` 归一为 `high`）
/// - `--vram-reserve <N>`（已由 `--vram-reserve-mib` 取代）
fn strip_retired_strata_extra_flags(tokens: Vec<String>, shape: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    while i < tokens.len() {
        let low = tokens[i].to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("--set=") {
            if rest.starts_with("strata_qwen4_on_main=") || rest == "strata_qwen4_on_main" {
                i += 1;
                continue;
            }
        }
        if low == "--set" {
            if let Some(next) = tokens.get(i + 1) {
                let nlow = next.to_ascii_lowercase();
                if nlow.starts_with("strata_qwen4_on_main=") || nlow == "strata_qwen4_on_main" {
                    i += 2;
                    continue;
                }
            }
        }
        if let Some(rest) = low.strip_prefix("--effort=") {
            if let Some(ev) = crate::model_store::normalize_effort_for_strata_shape(rest, shape) {
                if ev.is_empty() {
                    i += 1;
                    continue;
                }
                if ev != rest.trim() {
                    out.push(format!("--effort={}", ev));
                    i += 1;
                    continue;
                }
            }
        }
        if low == "--effort" {
            if let Some(next) = tokens.get(i + 1) {
                let nlow = next.trim().to_ascii_lowercase();
                if let Some(ev) = crate::model_store::normalize_effort_for_strata_shape(&nlow, shape) {
                    if ev.is_empty() {
                        i += 2;
                        continue;
                    }
                    if ev != nlow {
                        out.push("--effort".to_string());
                        out.push(ev);
                        i += 2;
                        continue;
                    }
                }
            }
        }
        if low.starts_with("--vram-reserve=")
            || low.starts_with("--ple-gguf=")
            || low.starts_with("--expert-profile=")
            || low.starts_with("--ngram=")
        {
            i += 1;
            continue;
        }
        if matches!(low.as_str(), "--vram-reserve" | "--ple-gguf" | "--expert-profile" | "--ngram") {
            if tokens.get(i + 1).is_some_and(|n| !n.starts_with('-')) {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        out.push(tokens[i].clone());
        i += 1;
    }
    out
}

/// 组装模型库 llama.cpp 直启参数（供启动与「复制完整启动命令」共用）。
pub(in crate::script) fn build_llama_direct_args(
    model: &crate::model_store::LlamaModel,
    port: &str,
) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    args.push("-m".into());
    args.push(model.path.trim().to_string());
    if !model.params.shard.trim().is_empty() {
        args.push("--shard".into());
        args.push(model.params.shard.trim().to_string());
    }
    let mm = model.mmproj.trim();
    let vis_mode = model.params.vision.trim().to_ascii_lowercase();
    // `.strata` 视觉文件仅 Strata 引擎可读取，传给 llama-server 会报 invalid magic ('STRA') 导致启动即退
    if !mm.is_empty() && vis_mode != "off" && !is_strata_file(mm) {
        args.push("--mmproj".into());
        args.push(mm.to_string());
        if vis_mode == "cpu" {
            args.push("--no-mmproj-offload".into());
        }
    }
    args.push("--port".into());
    args.push(port.to_string());
    args.push("--host".into());
    args.push(lan_host().to_string());
    args.push("--metrics".into());

    let p = &model.params;
    if let Some(ctx_toks) = super::tune::ctx_label_tokens(&p.ctx) {
        args.push("--ctx-size".into());
        args.push(ctx_toks);
    } else if !p.ctx.trim().is_empty() {
        args.push("--ctx-size".into());
        args.push(p.ctx.trim().to_string());
    }
    if !p.ngl.trim().is_empty() {
        args.push("-ngl".into());
        args.push(p.ngl.trim().to_string());
    }
    let eff_kv = sanitize_llama_kv(&p.kv);
    let kv_quantized = eff_kv.as_deref().is_some_and(llama_kv_is_quantized);
    let fa_low = p.fa.trim().to_ascii_lowercase();
    // llama.cpp 硬性要求：启用量化 V Cache（如 q8_0 / q4_0）时必须开启 FlashAttention，否则拒绝创建上下文
    if kv_quantized && matches!(fa_low.as_str(), "" | "off" | "0" | "false") {
        args.push("-fa".into());
        args.push("on".into());
    } else if !p.fa.trim().is_empty() {
        args.push("-fa".into());
        args.push(p.fa.trim().to_string());
    }
    if let Some(kv) = eff_kv {
        args.push("-ctk".into());
        args.push(kv.clone());
        args.push("-ctv".into());
        args.push(kv);
    }
    if !p.threads.trim().is_empty() {
        args.push("-t".into());
        args.push(p.threads.trim().to_string());
    }
    if !p.batch.trim().is_empty() {
        args.push("-b".into());
        args.push(p.batch.trim().to_string());
    }
    if !p.ubatch.trim().is_empty() {
        args.push("-ub".into());
        args.push(p.ubatch.trim().to_string());
    }
    if !p.parallel.trim().is_empty() {
        args.push("-np".into());
        args.push(p.parallel.trim().to_string());
    }
    if !p.n_cpu_moe.trim().is_empty() {
        args.push("--n-cpu-moe".into());
        args.push(p.n_cpu_moe.trim().to_string());
    }
    if !p.fit.trim().is_empty() {
        args.push("--fit".into());
        args.push(p.fit.trim().to_string());
    }
    if !p.fit_target.trim().is_empty() {
        args.push("--fit-target".into());
        args.push(p.fit_target.trim().to_string());
    }
    if !p.fit_ctx.trim().is_empty() {
        args.push("--fit-ctx".into());
        args.push(p.fit_ctx.trim().to_string());
    }
    if !p.reasoning.trim().is_empty() {
        args.push("--reasoning".into());
        args.push(p.reasoning.trim().to_string());
    }
    if !p.reasoning_format.trim().is_empty() {
        args.push("--reasoning-format".into());
        args.push(p.reasoning_format.trim().to_string());
    }
    if !p.reasoning_budget.trim().is_empty() {
        args.push("--reasoning-budget".into());
        args.push(p.reasoning_budget.trim().to_string());
    }
    if !p.reasoning_effort.trim().is_empty() {
        args.push("--reasoning-effort".into());
        args.push(p.reasoning_effort.trim().to_string());
    }
    if !p.cache_ram.trim().is_empty() {
        args.push("--cache-ram".into());
        args.push(p.cache_ram.trim().to_string());
    }
    if !p.cache_reuse.trim().is_empty() {
        args.push("--cache-reuse".into());
        args.push(p.cache_reuse.trim().to_string());
    }
    if !p.cache_disk.trim().is_empty() {
        args.push("--cache-disk".into());
        args.push(p.cache_disk.trim().to_string());
    }
    if !p.cache_disk_max_size.trim().is_empty() {
        args.push("--cache-disk-max-size".into());
        args.push(p.cache_disk_max_size.trim().to_string());
    }
    if !p.cache_disk_min_tokens.trim().is_empty() {
        args.push("--cache-disk-min-tokens".into());
        args.push(p.cache_disk_min_tokens.trim().to_string());
    }
    match p.kv_unified_preempt.trim().to_ascii_lowercase().as_str() {
        "on" => args.push("--kv-unified-preempt".into()),
        "off" => args.push("--no-kv-unified-preempt".into()),
        _ => {}
    }
    match p.cache_idle_slots.trim().to_ascii_lowercase().as_str() {
        "on" => args.push("--cache-idle-slots".into()),
        "off" => args.push("--no-cache-idle-slots".into()),
        _ => {}
    }
    if p.moe_cache_fit {
        args.push("--moe-cache-fit".into());
    }
    if p.no_chat_input_special {
        args.push("--no-chat-input-special".into());
    }
    if p.no_kv_offload {
        args.push("--no-kv-offload".into());
    }
    if p.direct_io
        && !parse_extra_args(&p.extra)
            .iter()
            .any(|t| t.eq_ignore_ascii_case("--no-direct-io") || t.eq_ignore_ascii_case("--direct-io"))
    {
        args.push("--direct-io".into());
    }
    if !p.spec_type.trim().is_empty() {
        args.push("--spec-type".into());
        args.push(p.spec_type.trim().to_string());
    }
    if !p.spec_draft_n_max.trim().is_empty() {
        args.push("--spec-draft-n-max".into());
        args.push(p.spec_draft_n_max.trim().to_string());
    }
    match p.kv_unified.trim().to_ascii_lowercase().as_str() {
        "on" => args.push("--kv-unified".into()),
        "off" => args.push("--no-kv-unified".into()),
        _ => {}
    }
    match p.context_shift.trim().to_ascii_lowercase().as_str() {
        "on" => args.push("--context-shift".into()),
        "off" => args.push("--no-context-shift".into()),
        _ => {}
    }
    if !p.split_mode.trim().is_empty() {
        args.push("--split-mode".into());
        args.push(p.split_mode.trim().to_string());
    }
    if !p.main_gpu.trim().is_empty() {
        args.push("--main-gpu".into());
        args.push(p.main_gpu.trim().to_string());
    }
    let mut strip_extra_key = false;
    if p.no_api_key {
        strip_extra_key = true;
    } else {
        let key = p.api_key.trim();
        if !key.is_empty() && valid_api_key(key) {
            args.push("--api-key".into());
            args.push(key.to_string());
            strip_extra_key = true;
        }
    }
    if p.jinja {
        args.push("--jinja".into());
    }
    if p.no_warmup {
        args.push("--no-warmup".into());
    }
    // 用户自己加的额外参数，放最后（后面的覆盖前面的，方便临时改行为）；
    // llama.cpp b13559+ 已移除独立 --no-mmap / --mlock，统一与表单开关合并为单个 --load-mode，
    // 若用户在 extra 中显式指定了 --load-mode/-lm 则优先以 extra 为准避免重复传入；
    // 若表单明确勾选了无鉴权或填写了 API Key，则剥离 extra 中旧的 --api-key 防止与端口鉴权表失配
    let mut extra_tokens = migrate_deprecated_llama_extra_flags(
        parse_extra_args(&p.extra),
        p.no_mmap,
        p.mlock,
    );
    if strip_extra_key {
        extra_tokens = strip_cli_api_key_flags(extra_tokens);
    }
    args.extend(extra_tokens);
    args
}


/// 生成模型库条目的完整终端启动命令（方便复制到终端调试复现）。
pub fn format_model_launch_command(
    llama_bin_dir: &str,
    strata_bin: &str,
    model: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> String {
    let fallback_to_llama = resolve_engine(model) == "strata"
        && can_fallback_strata_to_llama(model, strata_bin, llama_bin_dir);
    let eff_owned = fallback_to_llama.then(|| model.prepare_llama_fallback_clone());
    let eff_model = eff_owned.as_ref().unwrap_or(model);
    let raw_port = port_override
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| eff_model.port.trim());
    let port = match normalize_port_token(raw_port).parse::<u16>() {
        Ok(n) if n > 0 => n.to_string(),
        _ => model_default_port(eff_model).to_string(),
    };
    let (exe, args) = if resolve_engine(eff_model) == "strata" {
        let gk = global_strata_api_key();
        if let Some(cfg_path) = find_installed_strata_config_for_model(&eff_model.path, strata_bin) {
            if let Some((_, python, server_py, _)) = resolve_installed_strata_entry(&cfg_path) {
                let sargs = build_strata_config_server_args(
                    &server_py,
                    &cfg_path,
                    &port,
                    lan_host(),
                    eff_model,
                    &gk,
                );
                // Strata 0.2.34 起不再注入 STRATA_QWEN4_ON_MAIN（该变量已退役，全系固定走主引擎 strata）
                let mut parts = Vec::with_capacity(sargs.len() + 3);
                let rk = eff_model.params.ram_keep_gib.trim();
                if !rk.is_empty() && rk.parse::<f32>().is_ok_and(|v| v.is_finite() && v > 0.0) {
                    parts.push(if is_windows() {
                        format!("set STRATA_RAM_KEEP_GIB={} &&", rk)
                    } else {
                        format!("STRATA_RAM_KEEP_GIB={}", rk)
                    });
                }
                parts.push(shell_quote_arg(&python));
                for a in &sargs {
                    parts.push(shell_quote_arg(a));
                }
                return parts.join(" ");
            }
        }
        let bin = if strata_bin.trim().is_empty() {
            "strata".to_string()
        } else {
            strata_bin.trim().to_string()
        };
        (bin, build_strata_direct_args_with_key(eff_model, &port, lan_share(), &gk))
    } else {
        let name = if is_windows() { "llama-server.exe" } else { "llama-server" };
        let bin = if llama_bin_dir.trim().is_empty() {
            name.to_string()
        } else {
            std::path::Path::new(llama_bin_dir.trim())
                .join(name)
                .display()
                .to_string()
        };
        (bin, build_llama_direct_args(eff_model, &port))
    };
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(shell_quote_arg(&exe));
    for a in &args {
        parts.push(shell_quote_arg(a));
    }
    parts.join(" ")
}


pub fn start_llama_direct(
    llama_bin_dir: &str,
    model: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> Result<String, String> {
    start_llama_direct_inner(llama_bin_dir, model, port_override, true, &[])
}

/// 启动 llama.cpp 主大模型，但保留指定常驻小模型进程不杀。
pub fn start_llama_direct_keeping(
    llama_bin_dir: &str,
    model: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
    keep_residents: &[String],
) -> Result<String, String> {
    start_llama_direct_inner(llama_bin_dir, model, port_override, true, keep_residents)
}

/// 常驻小模型直启：不清理当前已运行的主大模型进程，让小模型（如 Embedding / Rerank）在独立端口并存。
pub fn start_llama_direct_resident(
    llama_bin_dir: &str,
    model: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> Result<String, String> {
    start_llama_direct_inner(llama_bin_dir, model, port_override, false, &[])
}

fn start_llama_direct_inner(
    llama_bin_dir: &str,
    model: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
    kill_others: bool,
    keep_residents: &[String],
) -> Result<String, String> {
    let _launch_guard = launch_serial_lock().lock().unwrap_or_else(|e| e.into_inner());
    let llama_bin_dir = llama_bin_dir.trim();
    let exe = if is_windows() { "llama-server.exe" } else { "llama-server" };
    let server = std::path::Path::new(llama_bin_dir).join(exe);

    if !server.is_file() {
        return Err(crate::tf!("找不到 {}，请先在设置里指定正确的 llama.cpp 路径", server.display()));
    }
    if !std::path::Path::new(model.path.trim()).is_file() {
        return Err(crate::tf!("模型文件不存在：{}", model.path.trim()));
    }
    let shard = model.params.shard.trim();
    if !shard.is_empty() && !std::path::Path::new(shard).is_file() {
        return Err(crate::tf!("伴随分片文件不存在：{}（请在详情页清除或重新选择）", shard));
    }
    let mm = model.mmproj.trim();
    if !mm.is_empty()
        && !model.params.vision.trim().eq_ignore_ascii_case("off")
        && !is_strata_file(mm)
        && !std::path::Path::new(mm).is_file()
    {
        return Err(crate::tf!("视觉文件不存在：{}（请在详情页清除或重新选择）", mm));
    }
    let cd = model.params.cache_disk.trim();
    if !cd.is_empty() && !std::path::Path::new(cd).is_dir() {
        return Err(crate::tf!("磁盘缓存目录不存在或不是目录：{}（llama.cpp b13559+ 启动会直接报错）", cd));
    }
    let cd_max = model.params.cache_disk_max_size.trim();
    if !cd_max.is_empty() {
        match cd_max.parse::<i64>() {
            Ok(n) if n > 0 || n == -1 => {}
            _ => {
                return Err(crate::tf!(
                    "磁盘缓存上限无效：{}（请输入正整数 MiB 或 -1 表示不限）",
                    cd_max
                ));
            }
        }
    }
    let cd_min = model.params.cache_disk_min_tokens.trim();
    if !cd_min.is_empty() {
        match cd_min.parse::<i64>() {
            Ok(n) if n >= 0 => {}
            _ => {
                return Err(crate::tf!(
                    "磁盘缓存最小 token 数无效：{}（请输入非负整数）",
                    cd_min
                ));
            }
        }
    }
    let rb = model.params.reasoning_budget.trim();
    if !rb.is_empty() && !rb.parse::<i64>().is_ok_and(|n| n >= -1) {
        return Err(crate::tf!(
            "思考预算无效：{}（请输入 -1、0 或正整数）",
            rb
        ));
    }
    let spec_n = model.params.spec_draft_n_max.trim();
    if !spec_n.is_empty() && !spec_n.parse::<u32>().is_ok_and(|n| n > 0) {
        return Err(crate::tf!(
            "投机最大步数无效：{}（请输入正整数）",
            spec_n
        ));
    }

    // 局域网共享时跑在独立端口上，避免和本机 8080/8081 上的东西撞
    let raw_port = match port_override.map(|p| p.trim()).filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None if model.port.trim().is_empty() => model_default_port(model).to_string(),
        None => model.port.trim().to_string(),
    };
    let port = match normalize_port_token(&raw_port).parse::<u16>() {
        Ok(n) if n > 0 => n.to_string(),
        _ => return Err(crate::tf!("端口号无效：{}（请输入 1~65535）", raw_port)),
    };
    let p = &model.params;

    // 日志：写文件，UI 的「日志/速度」和运行指标（预填/解码）都靠它
    let log = model_log_path(model);
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // 防重入：同一模型仍在启动或运行中时不自杀重启
    let mkey = format!("m:{}", model.name);
    if launch_pid_alive(&mkey) || launch_in_flight(&mkey) {
        return Ok(crate::tf!("{} 正在启动或运行中，要重来请先点「停止」", model.name));
    }
    // 对话类同时只留本启动器拉起的一个模型，不按镜像名误杀外部同名进程；常驻小模型模式不杀主模型
    if kill_others {
        kill_owned_model_pids_except(keep_residents);
        invalidate_port_cache();
    }
    // 跨平台统一实时检查端口冲突（杀掉旧进程后短暂等待端口释放，避免切换模型误报占用）
    for _ in 0..5 {
        if !port_listening_fresh(&port) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if port_listening_fresh(&port) {
        return Err(crate::tf!(
            "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情里换个端口",
            port,
            port_owner(&port)
        ));
    }

    let extra_has_shard = parse_extra_args(&p.extra)
        .iter()
        .any(|t| t == "--shard" || t.starts_with("--shard="));
    let fallback_shard = stage_external_shards_into_model_dir(model, &global_model_dirs(), false)?;
    let mut args = build_llama_direct_args(model, &port);
    if !extra_has_shard {
        if let Some(sh_fb) = fallback_shard {
            if model.params.shard.trim().is_empty() {
                args.push("--shard".into());
                args.push(sh_fb);
            }
        }
    }

    // 每次启动截断旧日志，文件被占用时再回退追加，避免丢失启动失败日志与运行指标
    let log_file = std::fs::File::create(&log)
        .or_else(|_| std::fs::OpenOptions::new().create(true).append(true).open(&log))
        .ok();
    let out = {
        #[cfg(target_os = "windows")]
        let mut cmd = crate::proc::hidden(&server);
        #[cfg(not(target_os = "windows"))]
        let mut cmd = detached_cmd(&server);
        cmd.args(&args).stdin(std::process::Stdio::null());
        if let Some(f) = log_file {
            if let Ok(f2) = f.try_clone() {
                cmd.stdout(std::process::Stdio::from(f2));
            } else {
                cmd.stdout(std::process::Stdio::null());
            }
            cmd.stderr(std::process::Stdio::from(f));
        } else {
            cmd.stdout(std::process::Stdio::null());
            cmd.stderr(std::process::Stdio::null());
        }
        cmd.spawn()
    };
    match out {
        Ok(mut child) => {
            let pid = child.id();
            let mkey = format!("m:{}", model.name);
            // spawn 成功后立即登记 PID/mark，避免启动轮询窗口内点击「停止」漏杀子进程
            record_launch_pid(&mkey, pid);
            mark_launch(&mkey);
            // 参数写错（比如填了这版不认识的 flag）时 llama-server 会立刻退出，
            // 这里等一下看它是不是还活着，别让界面傻乎乎显示「加载中」
            std::thread::sleep(std::time::Duration::from_millis(400));
            if let Ok(Some(st)) = child.try_wait() {
                clear_launch_pid(&mkey);
                clear_launch_mark(&mkey);
                let tail = read_tail_lines(&log, 3);
                let last = tail
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("没有任何输出")
                    .trim()
                    .to_string();
                let code = match st.code() {
                    Some(c) => crate::tf!("退出码 {}", c),
                    None => "被中断".to_string(),
                };
                return Err(crate::tf!("启动失败（{}）：{}", code, last));
            }
            reap_in_background(child);
            set_port_override(&mkey, &port);
            // 仅在进程真正存活后再登记端口 API Key，避免冲突/早退覆盖仍在运行的旧服务鉴权信息
            let eff_llama_key = resolve_llama_port_api_key(p);
            metrics::set_port_api_key(&port, &eff_llama_key);
            Ok(crate::tf!("已启动模型 {}（端口 {}，加载中）", model.name, port))
        }
        Err(e) => Err(crate::tf!("启动失败：{}", e)),
    }
}


/// 路径比较规范化：优先将 `\\?\UNC\` 改写为 `\\`，再去掉 `\\?\` 前缀与末尾分隔符，Windows 下统一反斜杠并转小写。
pub fn norm_path_cmp(p: &str) -> String {
    let mut s = p.trim();
    let owned_unc;
    if s.get(..8).is_some_and(|pfx| pfx.eq_ignore_ascii_case(r"\\?\unc\")) {
        owned_unc = format!(r"\\{}", &s[8..]);
        s = owned_unc.as_str();
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest;
    }
    let mut out = if cfg!(windows) {
        s.replace('/', "\\").to_ascii_lowercase()
    } else {
        s.to_string()
    };
    let min_len = if cfg!(windows) { 3 } else { 1 };
    while out.len() > min_len && (out.ends_with('\\') || out.ends_with('/')) {
        out.pop();
    }
    out
}

/// 从 Strata 运行配置 JSON 中读取有效的 `api_key`（排除 `"none"` 和空串）。
pub fn read_strata_config_api_key(cfg_path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(cfg_path).ok()?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    match v.get("api_key") {
        Some(serde_json::Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(t.to_string())
            }
        }
        Some(serde_json::Value::Array(arr)) => arr.iter().find_map(|x| {
            let t = x.as_str()?.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(t.to_string())
            }
        }),
        _ => None,
    }
}

/// 枚举本机 Strata 安装配置目录（包含 `%LOCALAPPDATA%\Strata\install` 及用户指定 Strata 路径下的 `install`）。
pub(in crate::script) fn strata_install_config_dirs(strata_bin: &str) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !p.as_os_str().is_empty() && !dirs.contains(&p) {
            dirs.push(p);
        }
    };
    #[cfg(target_os = "windows")]
    {
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            let t = la.trim();
            if !t.is_empty() {
                push_unique(PathBuf::from(t).join("Strata").join("install"));
            }
        }
        if let Ok(ad) = std::env::var("APPDATA") {
            let t = ad.trim();
            if !t.is_empty() {
                push_unique(PathBuf::from(t).join("Strata").join("install"));
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xd) = std::env::var("XDG_DATA_HOME") {
            let t = xd.trim();
            if !t.is_empty() {
                push_unique(PathBuf::from(t).join("strata").join("install"));
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let t = home.trim();
            if !t.is_empty() {
                push_unique(PathBuf::from(t).join(".local").join("share").join("strata").join("install"));
                push_unique(
                    PathBuf::from(t)
                        .join("Library")
                        .join("Application Support")
                        .join("strata")
                        .join("install"),
                );
            }
        }
    }
    if let Some(hint) = crate::system::current_strata_hint() {
        let hp = PathBuf::from(hint.trim());
        push_unique(hp.join("install"));
    }
    let b = strata_bin.trim();
    if !b.is_empty() {
        let mut cur = Path::new(b).parent();
        for _ in 0..3 {
            if let Some(dir) = cur {
                push_unique(dir.join("install"));
                cur = dir.parent();
            } else {
                break;
            }
        }
    }
    dirs
}

type CfgSig = Option<(Option<std::time::SystemTime>, u64)>;
type MatchCacheMap =
    std::collections::HashMap<(String, String), (std::time::Instant, CfgSig, bool)>;

fn strata_match_cache_cell() -> &'static std::sync::Mutex<MatchCacheMap> {
    static MATCH_CACHE: std::sync::OnceLock<std::sync::Mutex<MatchCacheMap>> =
        std::sync::OnceLock::new();
    MATCH_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

static STRATA_MATCH_CACHE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 清空 Strata 运行配置与模型路径匹配缓存。
pub fn invalidate_strata_config_match_cache() {
    STRATA_MATCH_CACHE_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    strata_match_cache_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// 判断单个 Strata 运行配置 JSON（如 `strata-*.json`）是否指向与 `model_path` 相同的模型（5 秒内存 TTL + mtime/size 校验，消除每帧磁盘 stat）。
pub fn strata_config_matches_model_path(cfg_path: &Path, model_path: &str) -> bool {
    let mp_trim = model_path.trim();
    if mp_trim.is_empty() {
        return false;
    }
    let cache_key = (
        norm_path_cmp(&cfg_path.to_string_lossy()),
        norm_path_cmp(mp_trim),
    );
    let now = std::time::Instant::now();
    let gen = STRATA_MATCH_CACHE_GEN.load(std::sync::atomic::Ordering::SeqCst);
    let mut stale_sig: Option<(CfgSig, bool)> = None;
    {
        let g = strata_match_cache_cell()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((at, csig, ans)) = g.get(&cache_key) {
            if now.duration_since(*at) < std::time::Duration::from_secs(5) {
                return *ans;
            }
            stale_sig = Some((*csig, *ans));
        }
    }
    let sig = std::fs::metadata(cfg_path)
        .ok()
        .map(|m| (m.modified().ok(), m.len()));
    if let Some((csig, ans)) = stale_sig {
        if csig == sig {
            if STRATA_MATCH_CACHE_GEN.load(std::sync::atomic::Ordering::SeqCst) == gen {
                strata_match_cache_cell()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(cache_key, (now, sig, ans));
            }
            return ans;
        }
    }
    let ans = strata_config_matches_model_path_uncached(cfg_path, mp_trim);
    if STRATA_MATCH_CACHE_GEN.load(std::sync::atomic::Ordering::SeqCst) == gen {
        let mut g = strata_match_cache_cell()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if g.len() > 1024 {
            g.clear();
        }
        g.insert(cache_key, (now, sig, ans));
    }
    ans
}

fn strata_config_matches_model_path_uncached(cfg_path: &Path, mp_trim: &str) -> bool {
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{FEFF}'))
    else {
        return false;
    };
    let args = v.get("args").and_then(|a| a.as_array());
    let target_norm = norm_path_cmp(mp_trim);
    let target_path = Path::new(mp_trim);
    let target_dir = target_path
        .parent()
        .map(|p| norm_path_cmp(&p.to_string_lossy()))
        .unwrap_or_default();
    let target_fname = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let cwd = v.get("cwd").and_then(|s| s.as_str()).unwrap_or("").trim();

    // 1. 精确匹配 own_gguf_files.shard1 或其中任一分片文件路径
    let mut own_shard1: Option<&str> = None;
    if let Some(obj) = v.get("own_gguf_files").and_then(|o| o.as_object()) {
        own_shard1 = obj.get("shard1").and_then(|s| s.as_str());
        if obj
            .values()
            .filter_map(|x| x.as_str())
            .any(|p| norm_path_cmp(p) == target_norm)
        {
            return true;
        }
    }

    // 2. 精确匹配 args 与 user_args 里的 --native / --model / --model-path 参数（兼容 = 写法）
    let mut has_explicit_model_arg = false;
    let mut check_model_arg = |raw_p: &str| -> bool {
        let raw_p = raw_p.trim();
        if raw_p.is_empty() {
            return false;
        }
        has_explicit_model_arg = true;
        let resolved = if !cwd.is_empty() && !Path::new(raw_p).is_absolute() {
            Path::new(cwd).join(raw_p).to_string_lossy().to_string()
        } else {
            raw_p.to_string()
        };
        norm_path_cmp(&resolved) == target_norm
    };
    for arr_opt in [args, v.get("user_args").and_then(|a| a.as_array())] {
        let Some(arr) = arr_opt else { continue };
        let strs: Vec<&str> = arr.iter().filter_map(|x| x.as_str()).collect();
        let mut idx = 0usize;
        while idx < strs.len() {
            let cur = strs[idx];
            if let Some(val) = cur
                .strip_prefix("--native=")
                .or_else(|| cur.strip_prefix("--model="))
                .or_else(|| cur.strip_prefix("--model-path="))
            {
                if check_model_arg(val) {
                    return true;
                }
                idx += 1;
            } else if matches!(cur, "--native" | "--model" | "--model-path") {
                if idx + 1 < strs.len() {
                    if check_model_arg(strs[idx + 1]) {
                        return true;
                    }
                    idx += 2;
                } else {
                    idx += 1;
                }
            } else {
                idx += 1;
            }
        }
    }

    // 3. 匹配 own_gguf_dir：若配置记录了 shard1，需与目标文件名一致（防止同目录不同量化误匹配）
    if let Some(ogg_dir) = v.get("own_gguf_dir").and_then(|s| s.as_str()) {
        if !target_dir.is_empty() && norm_path_cmp(ogg_dir) == target_dir {
            let shard_ok = match own_shard1 {
                Some(s1) if !s1.trim().is_empty() => Path::new(s1.trim())
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(target_fname)),
                _ => !has_explicit_model_arg,
            };
            if shard_ok {
                return true;
            }
        }
    }
    false
}

/// 检查 Strata 运行配置 JSON 的 `cwd` 是否有效（缺少或为空视为无需指定，非空且目录存在为有效，指向已删除旧版本目录为无效）。
fn strata_config_cwd_is_valid(cfg_path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{FEFF}'))
    else {
        return false;
    };
    match v.get("cwd").and_then(|s| s.as_str()).map(str::trim) {
        Some(cwd) if !cwd.is_empty() => Path::new(cwd).is_dir(),
        _ => true,
    }
}

/// 在给定目录清单里查找与 `model_path` 匹配的已安装 `strata-*.json` 运行配置。
/// 若同一模型命中多份配置，优先返回 `cwd` 目录仍存在的一份；若均已过期再回退第一份匹配供后续自愈。
pub(in crate::script) fn find_installed_strata_config_in_dirs(
    model_path: &str,
    dirs: &[PathBuf],
) -> Option<PathBuf> {
    if model_path.trim().is_empty() {
        return None;
    }

    let mut fallback: Option<PathBuf> = None;
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut candidates: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| {
                            let low = n.to_ascii_lowercase();
                            low.starts_with("strata-") && low.ends_with(".json")
                        })
            })
            .collect();
        candidates.sort();

        for cfg in candidates {
            if strata_config_matches_model_path(&cfg, model_path) {
                if strata_config_cwd_is_valid(&cfg) {
                    return Some(cfg);
                }
                if fallback.is_none() {
                    fallback = Some(cfg);
                }
            }
        }
    }
    fallback
}

pub fn find_installed_strata_config_for_model(
    model_path: &str,
    strata_bin: &str,
) -> Option<PathBuf> {
    find_installed_strata_config_in_dirs(model_path, &strata_install_config_dirs(strata_bin))
}

pub(crate) type ResolvedInstalledStrataConfig =
    (PathBuf, (String, String, String, Option<String>));

/// 仅返回真正可启动的已安装 Strata 配置；模型预检与实际启动共用该判定。
pub(crate) fn resolve_installed_strata_config_for_model(
    model_path: &str,
    strata_bin: &str,
) -> Option<ResolvedInstalledStrataConfig> {
    find_installed_strata_config_for_model(model_path, strata_bin).and_then(|cfg_path| {
        resolve_installed_strata_entry(&cfg_path).map(|entry| (cfg_path, entry))
    })
}

/// 解析已匹配 `strata-*.json` 的 `(work_dir, python, server_py, json_api_key)`，确认 `server.py` 存在。
pub(in crate::script) fn resolve_installed_strata_entry(
    cfg_path: &Path,
) -> Option<(String, String, String, Option<String>)> {
    let raw = std::fs::read_to_string(cfg_path).ok()?;
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    let cwd = v.get("cwd").and_then(|s| s.as_str()).unwrap_or("");
    let hint = crate::system::current_strata_hint().unwrap_or_default();
    let (work_dir, python, server_py) = super::tune::resolve_strata_server_entry(cwd, &hint);
    if !Path::new(&server_py).is_file() {
        return None;
    }
    let json_key = read_strata_config_api_key(cfg_path);
    Some((work_dir, python, server_py, json_key))
}

/// 为已安装的 `strata-*.json` 运行配置组装 `serve\server.py` 启动参数。
/// 不注入 `strata launch` 专属参数（例如 `--parallel` 会与 JSON 里的 `--batch`/`--slots` 冲突）。
pub(in crate::script) fn build_strata_config_server_args(
    server_py: &str,
    cfg_path: &Path,
    port: &str,
    host: &str,
    m: &crate::model_store::LlamaModel,
    global_key: &str,
) -> Vec<String> {
    let cfg_raw = cfg_path.display().to_string();
    let cfg_clean = crate::script::strip_win_extended_prefix(&cfg_raw);
    let mut args = vec![
        server_py.to_string(),
        "--engine".to_string(),
        "strata".to_string(),
        "--config".to_string(),
        cfg_clean,
        "--host".to_string(),
        host.to_string(),
        "--port".to_string(),
        port.to_string(),
    ];
    let gk = global_key.trim();
    if !gk.is_empty() && valid_api_key(gk) {
        args.push("--api-key".to_string());
        args.push(gk.to_string());
    } else if m.params.no_api_key {
        args.push("--no-api-key".to_string());
    } else {
        let mk = m.params.api_key.trim();
        if !mk.is_empty() && valid_api_key(mk) {
            args.push("--api-key".to_string());
            args.push(mk.to_string());
        }
    }
    args
}

/// 识别需要显式传 `--family` / `--model` 的版本（如 Qwen4-35B-A3B / Inkling GGUF，或启用 DFlash2 的 Qwen4 `.strata`）：
/// Strata `gguf_fingerprints.json` 未收录或显式启用 `--drafting dflash2` 时，传递 `--family <fam> --model <build>` 走正确家族分支。
pub(in crate::script) fn infer_strata_family_model(
    m: &crate::model_store::LlamaModel,
) -> Option<(&'static str, &'static str)> {
    let mp = Path::new(m.path.trim());
    let ext = mp
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    let is_gguf = ext.eq_ignore_ascii_case("gguf");
    let is_strata_dflash2 = ext.eq_ignore_ascii_case("strata")
        && m.params.drafting.trim().eq_ignore_ascii_case("dflash2");
    if !is_gguf && !is_strata_dflash2 {
        return None;
    }
    let si = super::tune::identify_strata_series_from_fields(&m.arch, "", &m.name, &m.path)?;
    match (si.cli_family, si.cli_build) {
        (Some("qwen4-35b-a3b"), Some(build)) => Some(("qwen4-35b-a3b", build)),
        (Some("inkling-2-mini"), Some(build)) if is_gguf => Some(("inkling-2-mini", build)),
        (Some("glimmer"), Some(build)) if is_gguf => Some(("glimmer", build)),
        (Some("deepseek41"), Some(build)) if is_gguf => Some(("deepseek41", build)),
        (Some("hy4-flash"), Some(build)) if is_gguf => Some(("hy4-flash", build)),
        (Some("nemochonk"), Some(build)) if is_gguf => Some(("nemochonk", build)),
        (Some("ling-3.2-air"), Some(build)) if is_gguf => Some(("ling-3.2-air", build)),
        _ => None,
    }
}

/// 模型库直启 Strata 时使用的 preset 名（启动、读取 API Token 与实时监控共用）。
/// 清洗路径分隔符与 Windows/POSIX 非法文件名字符（如 `:`、`/`、`\`），避免 `strata launch --save-preset` 落盘失败。
pub fn strata_model_preset(m: &crate::model_store::LlamaModel) -> String {
    let sanitize = |raw: &str, fallback: &str| -> String {
        let s: String = raw
            .trim()
            .chars()
            .map(|c| {
                if c.is_whitespace()
                    || c.is_control()
                    || matches!(
                        c,
                        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '&' | '^' | '%' | '!'
                    )
                {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        let trimmed = s.trim_matches(|c| c == '.' || c == '-');
        if trimmed.is_empty() {
            fallback.to_string()
        } else {
            trimmed.to_string()
        }
    };
    let name = sanitize(&m.name, "model");
    let ctx = sanitize(&m.params.ctx, "128k");
    format!("{}-{}", name, ctx)
}

/// 组装模型库 Strata 直启参数（对齐 Strata v0.2.25 `strata launch` CLI）。
/// 留空的 `--kv` / `--parallel` 不强行传死值，交由引擎按模型（Qwen / Inkling）与显卡自动选优。
pub(in crate::script) fn build_strata_direct_args(
    m: &crate::model_store::LlamaModel,
    port: &str,
    lan: bool,
) -> Vec<String> {
    let gk = global_strata_api_key();
    build_strata_direct_args_with_key(m, port, lan, &gk)
}

pub(in crate::script) fn build_strata_direct_args_with_key(
    m: &crate::model_store::LlamaModel,
    port: &str,
    lan: bool,
    global_key: &str,
) -> Vec<String> {
    let ctx = {
        let v = m.params.ctx.trim();
        if v.is_empty() { "128k".to_string() } else { v.to_string() }
    };
    let tune = {
        let v = m.params.tune.trim();
        if v.is_empty() { "skip".to_string() } else { v.to_string() }
    };
    let access = if lan { "lan" } else { "local" };
    let preset = strata_model_preset(m);

    let mut args: Vec<String> = vec![
        "launch".into(),
        "--model-path".into(),
        m.path.trim().to_string(),
        "--context".into(),
        ctx,
        "--access".into(),
        access.into(),
        "--port".into(),
        port.to_string(),
        "--tune".into(),
        tune,
        "--save-preset".into(),
        preset,
        "--no-tui".into(),
        "--yes".into(),
    ];

    let si_now = super::tune::identify_strata_series_from_fields(&m.arch, "", &m.name, &m.path);
    let shape_now = si_now.as_ref().map(|s| s.shape.as_str()).unwrap_or("");
    let extra_clean = m.params.extra.replace(['\r', '\n'], " ");
    let mut extra_tokens = strip_retired_strata_extra_flags(parse_extra_args(&extra_clean), shape_now);
    let has_user_family = extra_tokens
        .iter()
        .any(|t| t == "--family" || t.starts_with("--family="));
    let has_user_model = extra_tokens
        .iter()
        .any(|t| t == "--model" || t.starts_with("--model="));
    if !has_user_family && !has_user_model {
        if let Some((fam, build)) = infer_strata_family_model(m) {
            args.push("--family".into());
            args.push(fam.into());
            args.push("--model".into());
            args.push(build.into());
        }
    }

    let push_opt = |args: &mut Vec<String>, flag: &str, raw: &str| {
        let v = raw.trim();
        if !v.is_empty() {
            args.push(flag.into());
            args.push(v.to_string());
        }
    };
    let is_nemochonk = shape_now == "nemochonk";
    let is_qwen4 = shape_now == "q4_lite"
        || si_now.as_ref().and_then(|s| s.cli_family) == Some("qwen4-35b-a3b")
        || m.arch.eq_ignore_ascii_case("qwen4exp_q4_lite");
    let is_non_inkling_shape = matches!(
        shape_now,
        "glimmer" | "dsv41" | "hy4" | "nemochonk" | "ling32"
    );
    let allow_inkling_flags = !is_qwen4 && !is_non_inkling_shape;
    // Strata 0.2.45+：Qwen4 主引擎、NemoChonk（全 4 后端）与 Hy4.1-Flash 均支持 `--kv-resident`
    let allow_kv_resident = !matches!(shape_now, "glimmer" | "dsv41" | "ling32");
    if is_non_inkling_shape || shape_now == "inkling2" {
        extra_tokens.retain(|t| {
            let low = t.to_ascii_lowercase();
            low != "--prompt-cache-spread" && !low.starts_with("--prompt-cache-spread=")
        });
    }
    if !allow_inkling_flags || !allow_kv_resident {
        let should_drop_set_kv = |kv: &str| -> bool {
            let d_ink = !allow_inkling_flags
                && (kv.starts_with("kv-offload=")
                    || kv == "kv-offload"
                    || kv.starts_with("strata_ink_kv_prealloc=")
                    || kv == "strata_ink_kv_prealloc");
            let d_kvr =
                !allow_kv_resident && (kv.starts_with("kv-resident=") || kv == "kv-resident");
            d_ink || d_kvr
        };
        let mut kept: Vec<String> = Vec::with_capacity(extra_tokens.len());
        let mut i = 0usize;
        while i < extra_tokens.len() {
            let low = extra_tokens[i].to_ascii_lowercase();
            if !allow_inkling_flags
                && matches!(
                    low.as_str(),
                    "--turbo" | "--turbo-max" | "--fast-kernels" | "--kv-prealloc"
                )
            {
                i += 1;
                continue;
            }
            if (!allow_inkling_flags && low.starts_with("--kv-offload="))
                || (!allow_kv_resident && low.starts_with("--kv-resident="))
            {
                i += 1;
                continue;
            }
            if (!allow_inkling_flags && low == "--kv-offload")
                || (!allow_kv_resident && low == "--kv-resident")
            {
                if extra_tokens.get(i + 1).is_some_and(|n| !n.starts_with('-')) {
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(rest) = low.strip_prefix("--set=") {
                if should_drop_set_kv(rest) {
                    i += 1;
                    continue;
                }
            }
            if low == "--set" {
                if let Some(next) = extra_tokens.get(i + 1) {
                    if should_drop_set_kv(&next.to_ascii_lowercase()) {
                        i += 2;
                        continue;
                    }
                }
            }
            kept.push(extra_tokens[i].clone());
            i += 1;
        }
        extra_tokens = kept;
    }
    if let Some(kv) = sanitize_strata_kv_for_model(&m.params.kv, is_nemochonk) {
        args.push("--kv".into());
        args.push(kv);
    }
    push_opt(&mut args, "--parallel", &m.params.parallel);
    let vis = m.params.vision.trim().to_ascii_lowercase();
    if !vis.is_empty() && vis != "auto" {
        args.push("--vision".into());
        args.push(vis);
    }
    push_opt(&mut args, "--drafting", &m.params.drafting);
    push_opt(&mut args, "--draft", &m.params.draft);
    push_opt(&mut args, "--draft-vocab", &m.params.draft_vocab);
    let mtp_v = m.params.mtp.trim().to_ascii_lowercase();
    if matches!(mtp_v.as_str(), "on" | "off" | "auto") {
        args.push("--mtp".into());
        args.push(mtp_v);
    }
    // `strata launch` 原生支持 `--thinking on|off` 与按家族区分的 `--effort`。
    let thinking = m.params.reasoning.trim().to_ascii_lowercase();
    if matches!(thinking.as_str(), "on" | "off") {
        args.push("--thinking".into());
        args.push(thinking);
    }
    let effort_arg = crate::model_store::normalize_effort_for_strata_shape(
        &m.params.reasoning_effort,
        shape_now,
    )
    .unwrap_or_default();
    if !effort_arg.is_empty() {
        args.push("--effort".into());
        args.push(effort_arg);
    }
    // 注意：`strata launch` CLI 不支持 --ple-gguf / --expert-profile / --ngram（它们是底层引擎 strata-*.json 参数），
    // 传给 strata launch 会直接报错退出；当用户绑定了外部 PLE 权重文件且 extra 未显式指定 --ple 时，
    // 按文件名自动推断 `--ple q4|q8` 并由启动器在模型目录创建 0 字节硬链接供 strata launch 发现。
    let has_user_ple = extra_tokens
        .iter()
        .any(|t| t == "--ple" || t.starts_with("--ple="));
    if !has_user_ple && !m.params.ple_gguf.trim().is_empty() {
        let ple_fname = Path::new(m.params.ple_gguf.trim())
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ple_fname.contains("bf16") {
            args.push("--ple".into());
            args.push("bf16".into());
        } else if ple_fname.contains("ple-q4") || ple_fname.contains("ple_q4") {
            args.push("--ple".into());
            args.push("q4".into());
        } else if ple_fname.contains("ple-q8") || ple_fname.contains("ple_q8") {
            args.push("--ple".into());
            args.push("q8".into());
        }
    }
    push_opt(&mut args, "--split-engine", &m.params.split_engine);
    push_opt(&mut args, "--gpu", &m.params.gpu);

    let gk = global_key.trim();
    if !gk.is_empty() && valid_api_key(gk) {
        args.push("--api-key".into());
        args.push(gk.to_string());
        extra_tokens = strip_cli_api_key_flags(extra_tokens);
    } else if m.params.no_api_key {
        args.push("--no-api-key".into());
        extra_tokens = strip_cli_api_key_flags(extra_tokens);
    } else {
        let key = m.params.api_key.trim();
        if !key.is_empty() && valid_api_key(key) {
            args.push("--api-key".into());
            args.push(key.to_string());
            extra_tokens = strip_cli_api_key_flags(extra_tokens);
        }
    }

    if allow_inkling_flags {
        match m.params.turbo.trim().to_ascii_lowercase().as_str() {
            "turbo" => args.push("--turbo".into()),
            "turbo-max" => args.push("--turbo-max".into()),
            _ => {}
        }
        if m.params.fast_kernels {
            args.push("--fast-kernels".into());
        }
    }
    if m.params.deterministic {
        args.push("--deterministic".into());
    }
    if allow_inkling_flags && m.params.kv_prealloc {
        args.push("--set".into());
        args.push("STRATA_INK_KV_PREALLOC=1".into());
    }
    // Strata 0.2.44 `runner.py` / `cli.py` 已无 `--set lazy-load=1`（仅支持运行配置 JSON 顶层 `"lazy_load": true` 或 `server.py --lazy`）
    if allow_inkling_flags {
        let kvo = m.params.kv_offload.trim();
        if !kvo.is_empty() {
            args.push("--set".into());
            args.push(format!("kv-offload={}", kvo));
        }
    }
    let idle = m.params.idle_unload.trim();
    if !idle.is_empty() {
        // Strata 0.2.44 `runner.py` 映射 `--idle-unload` -> `idle_unload_s`（单位：秒）
        if let Ok(mins) = idle.parse::<u64>() {
            args.push("--set".into());
            args.push(format!("idle-unload={}", mins.saturating_mul(60)));
        }
    }
    if allow_kv_resident {
        let kvr = m.params.kv_resident.trim();
        if !kvr.is_empty() {
            args.push("--set".into());
            args.push(format!("kv-resident={}", kvr));
        }
    }
    // Strata 0.2.34 起不再注入 --set STRATA_QWEN4_ON_MAIN（已退役，仅保留 RAM 预留注入）
    let rk = m.params.ram_keep_gib.trim();
    if !rk.is_empty() && rk.parse::<f32>().is_ok_and(|v| v.is_finite() && v > 0.0) {
        args.push("--set".into());
        args.push(format!("STRATA_RAM_KEEP_GIB={}", rk));
    }
    if m.params.tune_allow_small {
        args.push("--tune-allow-small".into());
    }
    args.extend(extra_tokens);
    args
}

/// 用 Strata 引擎直启模型库里的模型。
///
fn file_identity_and_links(p: &Path) -> Option<(u64, u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(p).ok()?;
        Some((m.dev(), m.ino(), m.nlink()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let f = std::fs::File::open(p).ok()?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } != 0 {
            let idx = ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64);
            Some((
                info.dwVolumeSerialNumber as u64,
                idx,
                info.nNumberOfLinks as u64,
            ))
        } else {
            None
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        None
    }
}

enum LinkStageErr {
    CreateFailed,
    ReplaceFailed(std::io::Error),
}

/// 在目标目录内先创建临时硬链接（失败回退符号链接），再原子替换 `dst`（非 Unix 带 `.bak` 回滚），
/// 避免替换失败时把原有链接删丢。
fn replace_file_with_staged_link(
    src: &Path,
    dst: &Path,
    model_dir: &Path,
    has_existing_dst: bool,
) -> Result<(), LinkStageErr> {
    let fname = dst
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_else(|| std::borrow::Cow::Borrowed("link"));
    let tmp_name = format!(
        ".{}.tmp.{}.{}",
        fname,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let tmp_link = model_dir.join(&tmp_name);
    let _ = std::fs::remove_file(&tmp_link);
    let create_res = if std::fs::hard_link(src, &tmp_link).is_ok() {
        Ok(())
    } else {
        #[cfg(target_os = "windows")]
        let sym_res = std::os::windows::fs::symlink_file(src, &tmp_link);
        #[cfg(not(target_os = "windows"))]
        let sym_res = std::os::unix::fs::symlink(src, &tmp_link);
        sym_res
    };
    if create_res.is_err() {
        let _ = std::fs::remove_file(&tmp_link);
        return Err(LinkStageErr::CreateFailed);
    }
    let replace_res = if has_existing_dst {
        #[cfg(unix)]
        {
            std::fs::rename(&tmp_link, dst)
        }
        #[cfg(not(unix))]
        {
            let bak_link = model_dir.join(format!("{tmp_name}.bak"));
            let _ = std::fs::remove_file(&bak_link);
            std::fs::rename(dst, &bak_link).and_then(|()| {
                match std::fs::rename(&tmp_link, dst) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(&bak_link);
                        Ok(())
                    }
                    Err(e) => {
                        let _ = std::fs::rename(&bak_link, dst);
                        Err(e)
                    }
                }
            })
        }
    } else {
        std::fs::rename(&tmp_link, dst)
    };
    if let Err(e) = replace_res {
        let _ = std::fs::remove_file(&tmp_link);
        return Err(LinkStageErr::ReplaceFailed(e));
    }
    Ok(())
}

/// 当分片模型（`*-00001-of-0000N.gguf`）通过自动跨目录复用或用户手动指定挂载了其它目录下的分片时，
/// 在启动前将第 `2..=N` 个外部/复用分片以 0 字节硬链接（失败再回退符号链接）并同步 `.done` 挂载到主模型同目录，
/// 让 llama.cpp 与 Strata 原生按分片编号加载而不额外占用磁盘空间。
/// 若 2-分片第 2 分片跨盘且无法创建符号链接，在 `llama.cpp` 模式下返回 `Ok(Some(src_path))` 回退为 `--shard`。
pub(in crate::script) fn stage_external_shards_into_model_dir(
    model: &crate::model_store::LlamaModel,
    extra_dirs: &[String],
    is_strata: bool,
) -> Result<Option<String>, String> {
    let legacy_shard = if is_strata { "" } else { &model.params.shard };
    let summary = match resolve_model_shards(
        &model.path,
        &model.shard_overrides,
        legacy_shard,
        extra_dirs,
    ) {
        Some(s) => s,
        None => return Ok(None),
    };
    if let Some(idx) = summary.broken_manual.first().copied() {
        let bad_path = model
            .shard_overrides
            .get(&idx)
            .map(String::as_str)
            .unwrap_or("");
        return Err(crate::tf!(
            "手动指定的第 {} 分片文件不存在：{}（请在详情页清除或重新选择）",
            format!("{:05}", idx),
            bad_path
        ));
    }
    let extra_has_shard = parse_extra_args(&model.params.extra)
        .iter()
        .any(|t| t == "--shard" || t.starts_with("--shard="));
    if !summary.missing.is_empty() && !(summary.missing.len() == 1 && extra_has_shard) {
        let mut parts: Vec<String> = summary
            .missing
            .iter()
            .take(4)
            .map(|n| format!("{:05}", n))
            .collect();
        if summary.missing.len() > 4 {
            parts.push(format!("+{}…", summary.missing.len() - 4));
        }
        return Err(crate::tf!(
            "分片模型不完整（{}/{}），缺少分片：{}",
            summary.present.to_string(),
            summary.total.to_string(),
            parts.join(", ")
        ));
    }
    let Some(model_dir) = Path::new(model.path.trim()).parent() else {
        return Ok(None);
    };
    let mut fallback_shard: Option<String> = None;
    let legacy_sh = model.params.shard.trim();
    for s in summary.shards {
        if s.index <= 1 || !matches!(s.source, ShardSource::Manual | ShardSource::AutoReused) {
            continue;
        }
        let Some(src_str) = s.path.as_deref() else {
            continue;
        };
        let src = Path::new(src_str);
        if !src.is_file() {
            return Err(crate::tf!(
                "分片文件不存在：{}（请在详情页清除或重新选择）",
                src_str
            ));
        }
        // llama.cpp 双分片模式下，显式写入 `params.shard` 的单分片走 `--shard` 参数直传即可，避免多余链接
        if !is_strata
            && summary.total == 2
            && s.index == 2
            && !legacy_sh.is_empty()
            && norm_path_cmp(src_str) == norm_path_cmp(legacy_sh)
        {
            continue;
        }
        let dst = model_dir.join(&s.expected_filename);
        if norm_path_cmp(src_str) == norm_path_cmp(&dst.to_string_lossy()) {
            continue;
        }
        if let (Some((sv, si, _)), Some((dv, di, _))) =
            (file_identity_and_links(src), file_identity_and_links(&dst))
        {
            if si != 0 && sv == dv && si == di {
                continue;
            }
        }
        let mut has_existing_dst = false;
        if let Ok(meta) = dst.symlink_metadata() {
            let is_link = meta.file_type().is_symlink();
            let multi_linked = file_identity_and_links(&dst)
                .map(|(_, si, nlinks)| si != 0 && nlinks >= 2)
                .unwrap_or(false);
            if is_link || multi_linked {
                has_existing_dst = true;
            } else {
                return Err(crate::tf!(
                    "目标分片位置已存在独立本地文件 {}，未覆写以保护数据；如需使用手动指定分片请先移走该文件或清除手动覆盖",
                    dst.display()
                ));
            }
        }
        match replace_file_with_staged_link(src, &dst, model_dir, has_existing_dst) {
            Ok(()) => {}
            Err(LinkStageErr::CreateFailed) => {
                if !is_strata && summary.total == 2 && s.index == 2 && legacy_sh.is_empty() {
                    fallback_shard = Some(src.display().to_string());
                    continue;
                }
                return Err(crate::tf!(
                    "无法将第 {} 分片链接到模型目录（可能跨盘或缺少符号链接权限）：请将 {} 放到同盘或手动复制到 {}",
                    format!("{:05}", s.index),
                    src.display(),
                    dst.display()
                ));
            }
            Err(LinkStageErr::ReplaceFailed(e)) => {
                return Err(crate::tf!(
                    "无法将第 {} 分片链接到模型目录 {}：{}",
                    format!("{:05}", s.index),
                    dst.display(),
                    e
                ));
            }
        }
        let done_src = PathBuf::from(format!("{}.done", src.display()));
        let done_dst = PathBuf::from(format!("{}.done", dst.display()));
        if done_src.is_file() && !done_dst.exists() {
            let _ = std::fs::copy(&done_src, &done_dst);
        }
        crate::script::invalidate_companion_dir_snapshot();
    }
    Ok(fallback_shard)
}

/// 当用户在模型库为 `strata launch` 指定了其他目录下的共享 PLE 文件时，
/// 在模型同目录创建 0 字节占用硬链接（失败再回退符号链接）并同步 `.done` 校验标记，
/// 避免 `strata launch` 因只在模型文件夹内查找而报错且不重复校验 21GB 文件。
pub(in crate::script) fn stage_strata_ple_into_model_dir(
    model_path: &str,
    ple_path: &str,
) -> Result<Option<PathBuf>, String> {
    let ple_trim = ple_path.trim();
    if ple_trim.is_empty() {
        return Ok(None);
    }
    let ple_src = Path::new(ple_trim);
    if !ple_src.is_file() {
        return Err(crate::tf!(
            "PLE 权重文件不存在：{}（请在详情页清除或重新选择）",
            ple_trim
        ));
    }
    let Some(model_dir) = Path::new(model_path.trim()).parent() else {
        return Ok(None);
    };
    let Some(ple_fname) = ple_src.file_name() else {
        return Ok(None);
    };
    let dst = model_dir.join(ple_fname);
    if norm_path_cmp(&ple_src.to_string_lossy()) == norm_path_cmp(&dst.to_string_lossy()) {
        return Ok(Some(dst));
    }
    if let (Some((sv, si, _)), Some((dv, di, _))) =
        (file_identity_and_links(ple_src), file_identity_and_links(&dst))
    {
        if si != 0 && sv == dv && si == di {
            return Ok(Some(dst));
        }
    }
    let mut has_existing_dst = false;
    if let Ok(meta) = dst.symlink_metadata() {
        let is_link = meta.file_type().is_symlink();
        let multi_linked = file_identity_and_links(&dst)
            .map(|(_, si, nlinks)| si != 0 && nlinks >= 2)
            .unwrap_or(false);
        if is_link || multi_linked {
            has_existing_dst = true;
        } else {
            return Err(crate::tf!(
                "目标 PLE 位置已存在独立本地文件 {}，未覆写以保护数据；如需使用指定的 PLE 文件请先移走该文件或清除手动选择",
                dst.display()
            ));
        }
    }
    match replace_file_with_staged_link(ple_src, &dst, model_dir, has_existing_dst) {
        Ok(()) => {}
        Err(LinkStageErr::CreateFailed) => {
            return Err(crate::tf!(
                "无法将 PLE 文件链接到模型目录（可能跨盘或缺少符号链接权限）：请将 {} 放到同盘或手动复制到 {}",
                ple_src.display(),
                dst.display()
            ));
        }
        Err(LinkStageErr::ReplaceFailed(e)) => {
            return Err(crate::tf!(
                "无法将 PLE 文件链接到模型目录 {}：{}",
                dst.display(),
                e
            ));
        }
    }
    let done_src = PathBuf::from(format!("{}.done", ple_src.display()));
    let done_dst = PathBuf::from(format!("{}.done", dst.display()));
    if done_src.is_file() && !done_dst.exists() {
        let _ = std::fs::copy(&done_src, &done_dst);
    }
    crate::script::invalidate_companion_dir_snapshot();
    Ok(Some(dst))
}

/// 判断自动路由为 Strata 的非 `.strata` 模型（如 Qwen4 GGUF）在 Strata 不可用时能否自动回落到 llama.cpp：
/// 仅当模型未显式强制锁定 `"strata"`、非 `.strata` 专有格式、本机无已安装 Strata 配置且无可用 Strata 可执行文件、
/// 且 `llama-server` 存在时返回 `true`。
pub fn can_fallback_strata_to_llama(
    m: &crate::model_store::LlamaModel,
    strata_bin: &str,
    llama_dir: &str,
) -> bool {
    if is_strata_file(&m.path) || !m.engine.trim().is_empty() {
        return false;
    }
    let sb = strata_bin.trim();
    if resolve_installed_strata_config_for_model(&m.path, sb).is_some() {
        return false;
    }
    if !sb.is_empty() && Path::new(sb).exists() {
        return false;
    }
    let ld = llama_dir.trim();
    if ld.is_empty() {
        return false;
    }
    let exe = if is_windows() { "llama-server.exe" } else { "llama-server" };
    Path::new(ld).join(exe).is_file()
}

/// 优先复用本机 Strata 已安装的 `strata-*.json` 运行配置（与 `run-*.bat` 一致直跑 `serve/server.py`），
/// 未匹配时走 `strata launch`（Qwen4-35B-A3B GGUF 自动补全 `--family qwen4-35b-a3b --model <build>`）。
pub fn start_strata_direct(
    strata_bin: &str,
    m: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
) -> Result<String, String> {
    start_strata_direct_with_override(strata_bin, m, port_override, &[], false)
}

/// 启动 Strata 主大模型，但保留指定常驻小模型进程不杀；
/// 当 `override_cfg_params == true`（如统一路由 `@longctx`/`@fast` 切档位）且命中本机 `strata-*.json` 时，
/// 复制为临时 JSON 并写入 `m.params` 覆盖值后启动，不改动原安装目录配置文件。
pub fn start_strata_direct_with_override(
    strata_bin: &str,
    m: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
    keep_residents: &[String],
    override_cfg_params: bool,
) -> Result<String, String> {
    start_strata_direct_inner(
        strata_bin,
        m,
        port_override,
        true,
        keep_residents,
        override_cfg_params,
    )
}

/// 常驻 Strata 小模型直启：不清理当前已运行的主大模型进程，让常驻模型在独立端口并存。
pub fn start_strata_direct_resident(
    strata_bin: &str,
    m: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
    override_cfg_params: bool,
) -> Result<String, String> {
    start_strata_direct_inner(
        strata_bin,
        m,
        port_override,
        false,
        &[],
        override_cfg_params,
    )
}

fn strata_private_tmp_dir() -> std::io::Result<PathBuf> {
    let base = crate::engine::appdata_dir();
    let dir = if base.as_os_str().is_empty()
        || base == Path::new("ai-launcher")
        || base == Path::new("./ai-launcher")
    {
        std::env::temp_dir().join("ai-launcher-tmp")
    } else {
        base.join("tmp")
    };
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

fn prune_stale_strata_tmp_cfgs(dir: &Path) {
    let max_age = std::time::Duration::from_secs(24 * 60 * 60);
    let now = std::time::SystemTime::now();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let name = ent.file_name();
        let Some(name_s) = name.to_str() else {
            continue;
        };
        if !name_s.starts_with("ai-launcher-strata-") || !name_s.ends_with(".json") {
            continue;
        }
        let Ok(meta) = ent.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let is_old = meta
            .modified()
            .ok()
            .and_then(|mtime| now.duration_since(mtime).ok())
            .is_some_and(|age| age > max_age);
        if is_old {
            let _ = std::fs::remove_file(ent.path());
        }
    }
}

fn create_strata_tmp_cfg(src: &Path, tag: &str, model_name: &str) -> std::io::Result<PathBuf> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = strata_private_tmp_dir()?;
    prune_stale_strata_tmp_cfgs(&dir);
    let safe_name: String = model_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    // 附加 FNV-1a 哈希，防止纯中文模型名全被清洗成 `___` 导致临时文件碰撞
    let mut h: u64 = 0xcbf29ce484222325;
    for b in model_name.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    let pid = std::process::id();
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_cfg = dir.join(format!(
        "ai-launcher-strata-{}-{}-{:08x}-{}-{}-{}.json",
        tag, safe_name, h as u32, pid, seq, nanos
    ));
    let data = std::fs::read(src)?;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp_cfg)?;
    if let Err(e) = std::io::Write::write_all(&mut f, &data) {
        drop(f);
        let _ = std::fs::remove_file(&tmp_cfg);
        return Err(e);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp_cfg, std::fs::Permissions::from_mode(0o600));
    }
    Ok(tmp_cfg)
}

fn start_strata_direct_inner(
    strata_bin: &str,
    m: &crate::model_store::LlamaModel,
    port_override: Option<&str>,
    kill_others: bool,
    keep_residents: &[String],
    override_cfg_params: bool,
) -> Result<String, String> {
    let _launch_guard = launch_serial_lock().lock().unwrap_or_else(|e| e.into_inner());
    let strata_bin = strata_bin.trim();
    let matched_cfg = resolve_installed_strata_config_for_model(&m.path, strata_bin);
    if matched_cfg.is_none() {
        if strata_bin.is_empty() {
            return Err(crate::i18n::t("Strata 引擎路径未知，请到设置页点「检测最新版」").to_string());
        }
        if !std::path::Path::new(strata_bin).exists() {
            return Err(crate::tf!("找不到 Strata 可执行文件：{}", strata_bin));
        }
    }
    if !std::path::Path::new(m.path.trim()).is_file() {
        return Err(crate::tf!("模型文件不存在：{}", m.path.trim()));
    }
    let mm = m.mmproj.trim();
    if !mm.is_empty()
        && !m.params.vision.trim().eq_ignore_ascii_case("off")
        && !std::path::Path::new(mm).is_file()
    {
        return Err(crate::tf!("视觉文件不存在：{}（请在详情页清除或重新选择）", mm));
    }
    if matched_cfg.is_none() {
        let ple = m.params.ple_gguf.trim();
        if !ple.is_empty() && !std::path::Path::new(ple).is_file() {
            return Err(crate::tf!(
                "PLE 权重文件不存在：{}（请在详情页清除或重新选择）",
                ple
            ));
        }
    }
    let idle_s = m.params.idle_unload.trim();
    if !idle_s.is_empty() && idle_s.parse::<u64>().is_err() {
        return Err(crate::tf!(
            "空闲自动卸载分钟数无效：{}（请输入非负整数）",
            idle_s
        ));
    }
    let rk_s = m.params.ram_keep_gib.trim();
    if !rk_s.is_empty() && !rk_s.parse::<f64>().is_ok_and(|n| n.is_finite() && n > 0.0) {
        return Err(crate::tf!(
            "内存预留 GiB 无效：{}（请输入正数）",
            rk_s
        ));
    }

    let raw_port = port_override
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| p.to_string())
        .unwrap_or_else(|| {
            if m.port.trim().is_empty() {
                model_default_port(m).to_string()
            } else {
                m.port.trim().to_string()
            }
        });

    let port = match normalize_port_token(&raw_port).parse::<u16>() {
        Ok(n) if n > 0 => n.to_string(),
        _ => return Err(crate::tf!("端口号无效：{}（请输入 1~65535）", raw_port)),
    };
    // 防重入：同一模型仍在启动或运行中时不自杀重启
    let mkey = format!("m:{}", m.name);
    if launch_pid_alive(&mkey) || launch_in_flight(&mkey) {
        return Ok(crate::tf!("{} 正在启动或运行中，要重来请先点「停止」", m.name));
    }
    // 同组互斥：先清理本启动器拉起的非常驻模型库进程，再轮询等待端口释放后做冲突检查；常驻模式不杀主模型
    if kill_others {
        kill_owned_model_pids_except(keep_residents);
        invalidate_port_cache();
    }
    for _ in 0..6 {
        if !port_listening_fresh(&port) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if port_listening_fresh(&port) {
        return Err(crate::tf!(
            "端口 {} 已被占用{}，请先停掉占用它的程序，或在详情里换个端口",
            port,
            port_owner(&port)
        ));
    }

    let _ = stage_external_shards_into_model_dir(m, &global_model_dirs(), true)?;

    let log = model_log_path(m);
    if let Some(parent) = std::path::Path::new(&log).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // 每次启动截断旧日志，文件被占用时再回退追加
    let out = std::fs::File::create(&log)
        .or_else(|_| std::fs::OpenOptions::new().create(true).append(true).open(&log))
        .ok();

    let global_key = global_strata_api_key();
    // Strata 0.2.34：Qwen4 全系固定走主引擎 strata，不再解析/注入 STRATA_QWEN4_ON_MAIN。
    let used_installed_cfg = matched_cfg.is_some();
    let json_api_key: Option<String>;
    let mut created_tmp_cfg: Option<PathBuf> = None;
    let mut cmd = if let Some((cfg_path, (work_dir, python, server_py, jkey))) = matched_cfg {
        json_api_key = jkey;
        let mut eff_cfg_path = if override_cfg_params {
            let tmp_cfg = create_strata_tmp_cfg(&cfg_path, "preset", &m.name)
                .map_err(|e| crate::tf!("创建 Strata 临时配置失败：{}", e))?;
            let sp = super::tune::model_params_to_strata_params(&m.params);
            if let Err(e) = super::tune::save_strata_params_to_config(&tmp_cfg, &sp) {
                let _ = std::fs::remove_file(&tmp_cfg);
                return Err(crate::tf!("写入 Strata 临时覆盖参数失败：{}", e));
            }
            created_tmp_cfg = Some(tmp_cfg.clone());
            tmp_cfg
        } else {
            cfg_path.clone()
        };
        let repaired_cwd = super::tune::repair_stale_strata_config_cwd(&eff_cfg_path, &work_dir);
        let repaired_tok = super::tune::repair_missing_strata_config_tokenizer(&eff_cfg_path);
        let repaired_args = super::tune::repair_incompatible_strata_config_args(&eff_cfg_path);
        if (repaired_cwd || repaired_tok || repaired_args) && eff_cfg_path == cfg_path {
            invalidate_strata_config_match_cache();
        }
        // 原配置若因只读或权限未能写回导致 cwd、tokenizer 或 CLI 参数依然不兼容，复制到临时 JSON 再修复后启动
        if !override_cfg_params
            && eff_cfg_path == cfg_path
            && (!strata_config_cwd_is_valid(&eff_cfg_path)
                || !super::tune::strata_config_tokenizer_is_valid(&eff_cfg_path)
                || !super::tune::strata_config_args_are_compatible(&eff_cfg_path))
        {
            if let Ok(tmp_cfg) = create_strata_tmp_cfg(&cfg_path, "cwd", &m.name) {
                let _ = super::tune::repair_stale_strata_config_cwd(&tmp_cfg, &work_dir);
                let _ = super::tune::repair_missing_strata_config_tokenizer(&tmp_cfg);
                let _ = super::tune::repair_incompatible_strata_config_args(&tmp_cfg);
                created_tmp_cfg = Some(tmp_cfg.clone());
                eff_cfg_path = tmp_cfg;
            }
        }
        // 自定义 Qwen4 .strata 若使用非官方 model_name/文件名，在临时启动副本里归一化 model_name，
        // 让 server.py 的 qwen4_kind.is_strata_build 放行 --vision 而不改写原安装 JSON
        if let Some(canon_name) =
            super::tune::canonical_q4_lite_model_name_for_custom_cfg(&eff_cfg_path)
        {
            if eff_cfg_path == cfg_path {
                if let Ok(tmp_cfg) = create_strata_tmp_cfg(&cfg_path, "launch", &m.name) {
                    created_tmp_cfg = Some(tmp_cfg.clone());
                    eff_cfg_path = tmp_cfg;
                }
            }
            if eff_cfg_path != cfg_path {
                let _ = super::tune::rewrite_strata_config_model_name(&eff_cfg_path, &canon_name);
            }
        }
        let server_args = build_strata_config_server_args(
            &server_py,
            &eff_cfg_path,
            &port,
            lan_host(),
            m,
            &global_key,
        );
        #[cfg(target_os = "windows")]
        let mut c = crate::proc::hidden(&python);
        #[cfg(not(target_os = "windows"))]
        let mut c = detached_cmd(&python);
        let wd = Path::new(&work_dir);
        if !work_dir.trim().is_empty() && wd.is_dir() {
            c.current_dir(wd);
        } else if let Some(parent) = cfg_path.parent().filter(|p| p.is_dir()) {
            c.current_dir(parent);
        }
        c.args(&server_args).stdin(std::process::Stdio::null());
        c
    } else {
        json_api_key = None;
        let _ = stage_strata_ple_into_model_dir(&m.path, &m.params.ple_gguf)?;
        let launch_args = build_strata_direct_args_with_key(m, &port, lan_share(), &global_key);
        #[cfg(target_os = "windows")]
        let c = {
            let low = strata_bin.to_ascii_lowercase();
            let mut c = if low.ends_with(".cmd") || low.ends_with(".bat") {
                if crate::proc::has_win_cmd_meta(strata_bin)
                    || launch_args.iter().any(|a| crate::proc::has_win_cmd_meta(a))
                {
                    return Err(crate::i18n::t(
                        "Strata 路径或启动参数包含 cmd 特殊字符，已拒绝通过 .cmd/.bat 启动",
                    )
                    .to_string());
                }
                crate::proc::win_cmd_batch(strata_bin, &launch_args)
            } else {
                let mut c = crate::proc::hidden(strata_bin);
                c.args(&launch_args);
                c
            };
            c.stdin(std::process::Stdio::null());
            c
        };
        #[cfg(not(target_os = "windows"))]
        let c = {
            let mut c = detached_cmd(strata_bin);
            c.args(&launch_args).stdin(std::process::Stdio::null());
            c
        };
        c
    };

    let rk = m.params.ram_keep_gib.trim();
    if !rk.is_empty() && rk.parse::<f32>().is_ok_and(|v| v.is_finite() && v > 0.0) {
        cmd.env("STRATA_RAM_KEEP_GIB", rk);
    }

    if let Some(f) = out {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(f2);
            cmd.stderr(f);
        } else {
            cmd.stdout(std::process::Stdio::null());
            cmd.stderr(f);
        }
    } else {
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());
    }

    match cmd.spawn() {
        Ok(mut child) => {
            let pid = child.id();
            let mkey = format!("m:{}", m.name);
            // spawn 成功后立即登记 PID/mark，避免 1.8s 轮询窗口内点击「停止」漏杀子进程
            record_launch_pid(&mkey, pid);
            mark_launch(&mkey);
            // strata.cmd / python CLI 冷启动校验与报错需要 ~0.6~1.5s，轮询 1.8s 捕获早退，避免假阳性成功提示
            let started = std::time::Instant::now();
            let max_wait = std::time::Duration::from_millis(1800);
            let sock: Option<std::net::SocketAddr> = format!("127.0.0.1:{}", port).parse().ok();
            loop {
                if let Ok(Some(st)) = child.try_wait() {
                    clear_launch_pid(&mkey);
                    clear_launch_mark(&mkey);
                    if let Some(tmp) = created_tmp_cfg.take() {
                        let _ = std::fs::remove_file(tmp);
                    }
                    let tail = read_tail_lines(&log, 6);
                    let last = tail
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("没有任何输出")
                        .trim()
                        .to_string();
                    let code = match st.code() {
                        Some(c) => crate::tf!("退出码 {}", c),
                        None => "被中断".to_string(),
                    };
                    return Err(format_strata_early_exit_err(&code, &last, &tail));
                }
                if started.elapsed() >= std::time::Duration::from_millis(600) {
                    if let Some(addr) = sock {
                        if std::net::TcpStream::connect_timeout(
                            &addr,
                            std::time::Duration::from_millis(30),
                        )
                        .is_ok()
                        {
                            break;
                        }
                    }
                }
                if started.elapsed() >= max_wait {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            reap_in_background(child);
            set_port_override(&mkey, &port);
            let eff_key = resolve_strata_port_api_key(
                m,
                &global_key,
                used_installed_cfg,
                json_api_key.as_deref(),
            );
            metrics::set_port_api_key(&port, &eff_key);
            let url = format!("http://127.0.0.1:{}/v1", port);
            let lan_note = if lan_share() {
                crate::i18n::t("，局域网可访问")
            } else {
                ""
            };
            let msg = crate::tf!(
                "已用 Strata 启动 {}（端口 {}{}，PID {}），接口 {}；Strata 加载要两三分钟",
                m.name,
                port,
                lan_note,
                pid,
                url
            );
            Ok(msg)
        }
        Err(e) => {
            if let Some(tmp) = created_tmp_cfg.take() {
                let _ = std::fs::remove_file(tmp);
            }
            Err(crate::tf!("启动失败：{}", e))
        }
    }
}

/// 格式化 Strata 早退错误，并在检测到旧版 Strata 拒绝 Qwen4 DFlash2 时附加明确升级/切换提示。
fn format_strata_early_exit_err(code: &str, last: &str, tail: &str) -> String {
    let base = crate::tf!("启动失败（{}）：{}", code, last);
    let low = tail.to_ascii_lowercase();
    if low.contains("dflash")
        && (low.contains("3.8") || low.contains("qwen3.8") || low.contains("only"))
    {
        crate::tf!(
            "{}（提示：Qwen4 的 DFlash2 需要 Strata v0.2.33 / Control 0.1.82 及以上版本；0.2.37+ 已默认支持 CUDA / HIP / SYCL / Metal 4；请升级 Strata，或在「预测草稿」切回 MTP / 自动）",
            base
        )
    } else {
        base
    }
}

/// 计算 Strata 直启后应登记到端口鉴权表的有效 API Key，
/// 与 `build_strata_config_server_args` / `build_strata_direct_args_with_key` 保持一致。
fn resolve_strata_port_api_key(
    m: &crate::model_store::LlamaModel,
    global_key: &str,
    used_installed_cfg: bool,
    json_api_key: Option<&str>,
) -> String {
    let gk = global_key.trim();
    if !gk.is_empty() && valid_api_key(gk) {
        return gk.to_string();
    }
    if m.params.no_api_key {
        return String::new();
    }
    let mk = m.params.api_key.trim();
    if !mk.is_empty() && valid_api_key(mk) {
        return mk.to_string();
    }
    if !used_installed_cfg {
        let extra_tokens = parse_extra_args(&m.params.extra.replace(['\r', '\n'], " "));
        if extra_tokens.iter().any(|t| t.eq_ignore_ascii_case("--no-api-key")) {
            return String::new();
        }
        if let Some(ek) = metrics::extract_inline_api_key(&m.params.extra)
            .filter(|k| valid_api_key(k.trim()))
        {
            return ek.trim().to_string();
        }
    }
    json_api_key.unwrap_or_default().to_string()
}

/// 计算 llama.cpp 直启后应登记到端口鉴权表的有效 API Key（避免空 api_key 遮蔽 extra 中的 --api-key）。
fn resolve_llama_port_api_key(p: &crate::model_store::ModelParams) -> String {
    if p.no_api_key {
        return String::new();
    }
    let mk = p.api_key.trim();
    if !mk.is_empty() && valid_api_key(mk) {
        return mk.to_string();
    }
    if let Some(ek) = metrics::extract_inline_api_key(&p.extra).filter(|k| valid_api_key(k.trim())) {
        return ek.trim().to_string();
    }
    String::new()
}

#[cfg(test)]
mod launch_direct_tests {
    use super::{
        build_strata_direct_args_with_key, resolve_llama_port_api_key, resolve_strata_port_api_key,
    };
    use crate::model_store::{LlamaModel, ModelParams};

    #[test]
    fn test_resolve_llama_port_api_key_falls_back_to_extra_when_api_key_empty() {
        let p_extra = ModelParams {
            extra: "--ctx-size 8192 --api-key extra-secret-99".into(),
            ..Default::default()
        };
        assert_eq!(resolve_llama_port_api_key(&p_extra), "extra-secret-99");

        let p_explicit = ModelParams {
            api_key: "form-secret".into(),
            extra: "--api-key extra-secret-99".into(),
            ..Default::default()
        };
        assert_eq!(resolve_llama_port_api_key(&p_explicit), "form-secret");

        let p_disabled = ModelParams {
            no_api_key: true,
            api_key: "form-secret".into(),
            extra: "--api-key extra-secret-99".into(),
            ..Default::default()
        };
        assert_eq!(resolve_llama_port_api_key(&p_disabled), "");
    }

    #[test]
    fn test_strata_direct_args_accepts_q4_lite_hyphen_alias() {
        let m = LlamaModel {
            name: "Qwen4-35B".into(),
            path: "/models/Qwen4-35B.gguf".into(),
            params: ModelParams {
                qwen4_route: "q4-lite".into(),
                reasoning_effort: "medium".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let args = build_strata_direct_args_with_key(&m, "8190", false, "");
        // Strata 0.2.34：路由与 STRATA_QWEN4_ON_MAIN 已退役，旧 q4-lite 别名残留不得再被翻译成 --set
        assert!(
            !args.iter().any(|a| a.contains("STRATA_QWEN4_ON_MAIN")),
            "不得再输出已退役的 STRATA_QWEN4_ON_MAIN: {args:?}"
        );
        assert!(
            args.windows(2).any(|w| w[0] == "--effort" && w[1] == "high"),
            "旧版 medium 推理强度应归一为 --effort high（Strata 0.2.37 不接受 medium）: {args:?}"
        );
    }

    #[test]
    fn test_resolve_strata_port_api_key_extracts_extra_inline_key_for_cli_launch() {
        let m = LlamaModel {
            name: "StrataInlineKey".into(),
            path: "/models/m.strata".into(),
            params: ModelParams {
                extra: "--api-key inline-secret-123".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            resolve_strata_port_api_key(&m, "", false, None),
            "inline-secret-123"
        );
        assert_eq!(
            resolve_strata_port_api_key(&m, "", true, Some("cfg-secret")),
            "cfg-secret"
        );
        assert_eq!(
            resolve_strata_port_api_key(&m, "global-secret", false, Some("cfg-secret")),
            "global-secret"
        );
    }

    #[test]
    fn test_qwen4_strata_dflash2_family_inference_and_error_hint() {
        let mut m = crate::model_store::LlamaModel {
            name: "Qwen4-35B-A3B-UD-Q3_K_XL".to_string(),
            path: "/models/Qwen4-35B-A3B-UD-Q3_K_XL.strata".to_string(),
            ..Default::default()
        };
        m.params.drafting = "dflash2".to_string();
        let fam = super::infer_strata_family_model(&m);
        assert!(matches!(fam, Some(("qwen4-35b-a3b", _))));

        let msg = super::format_strata_early_exit_err(
            "退出码 1",
            "dflash is only supported for Qwen3.8 Flash",
            "error: dflash is only supported for Qwen3.8 Flash",
        );
        assert!(msg.contains("v0.2.33"));
        assert!(msg.contains("CUDA / HIP / SYCL / Metal 4"));
    }

    #[test]
    fn test_llama_direct_args_case_insensitive_kv_unified_and_context_shift() {
        let mut m = crate::model_store::LlamaModel {
            name: "test-llama".to_string(),
            path: "/models/test.gguf".to_string(),
            engine: "llama".to_string(),
            ..Default::default()
        };
        m.params.kv_unified = "ON".to_string();
        m.params.context_shift = "OFF".to_string();
        let args = super::build_llama_direct_args(&m, "8092");
        assert!(args.iter().any(|a| a == "--kv-unified"));
        assert!(args.iter().any(|a| a == "--no-context-shift"));
    }

    #[test]
    fn test_deprecated_extra_flags_migrated_for_llama_and_stripped_for_strata() {
        let mut m = LlamaModel {
            name: "llama-legacy-extra".into(),
            path: "/models/test.gguf".into(),
            engine: "llama".into(),
            ..Default::default() }
        ;
        m.params.kv = "k8v8".into();
        m.params.extra = "--no-mmap --draft-max 12 --draft-n=8 --temp 0.6".into();
        let args = super::build_llama_direct_args(&m, "8092");
        assert!(args.windows(2).any(|w| w[0] == "-ctk" && w[1] == "q8_0"), "k8v8 应映射为 q8_0: {args:?}");
        assert!(!args.iter().any(|a| a == "--no-mmap" || a == "--draft-max" || a.starts_with("--draft-n")), "{args:?}");
        assert!(args.windows(2).any(|w| w[0] == "--load-mode" && w[1] == "none"), "{args:?}");
        assert!(args.windows(2).any(|w| w[0] == "--spec-draft-n-max" && w[1] == "12"), "{args:?}");
        assert!(args.iter().any(|a| a == "--spec-draft-n-max=8"), "{args:?}");
        assert!(args.windows(2).any(|w| w[0] == "--temp" && w[1] == "0.6"), "{args:?}");

        let sm = LlamaModel {
            name: "strata-legacy-extra".into(),
            path: "/models/m.strata".into(),
            engine: "strata".into(),
            params: ModelParams {
                extra: "--set STRATA_QWEN4_ON_MAIN=1 --set=STRATA_QWEN4_ON_MAIN=0 --set kv-offload=auto".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let sargs = build_strata_direct_args_with_key(&sm, "8190", false, "");
        assert!(!sargs.iter().any(|a| a.to_ascii_lowercase().contains("strata_qwen4_on_main")), "{sargs:?}");
        assert!(sargs.windows(2).any(|w| w[0] == "--set" && w[1] == "kv-offload=auto"), "{sargs:?}");
    }

    #[test]
    fn test_llama_load_mode_dedup_no_flash_attn_and_strata_extra_and_mtp_guards() {
        let mut m = LlamaModel {
            name: "llama-dedup".into(),
            path: "/models/test.gguf".into(),
            engine: "llama".into(),
            ..Default::default()
        };
        m.params.no_mmap = true;
        m.params.extra = "--load-mode mmap+mlock --no-flash-attn".into();
        let args = super::build_llama_direct_args(&m, "8093");
        let lm_count = args.iter().filter(|a| a.as_str() == "--load-mode").count();
        assert_eq!(lm_count, 1, "显式 --load-mode 应覆盖结构体开关避免重复: {args:?}");
        assert!(args.windows(2).any(|w| w[0] == "--load-mode" && w[1] == "mmap+mlock"), "{args:?}");
        assert!(!args.iter().any(|a| a == "--no-flash-attn"), "{args:?}");
        assert!(args.windows(2).any(|w| w[0] == "-fa" && w[1] == "off"), "{args:?}");

        // 结构体 no_mmap 与 extra --mlock 合并为 --load-mode mlock
        m.params.extra = "--mlock".into();
        let args2 = super::build_llama_direct_args(&m, "8093");
        assert_eq!(args2.iter().filter(|a| a.as_str() == "--load-mode").count(), 1, "{args2:?}");
        assert!(args2.windows(2).any(|w| w[0] == "--load-mode" && w[1] == "mlock"), "{args2:?}");

        let sm = LlamaModel {
            name: "strata-extra-clean".into(),
            path: "/models/m.strata".into(),
            engine: "strata".into(),
            params: ModelParams {
                mtp: "/bad/path/qwen4.mtp.gguf".into(),
                extra: "--effort medium --effort=MEDIUM --vram-reserve 1024 --vram-reserve=512 --vram-reserve-mib 2048".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let sargs = build_strata_direct_args_with_key(&sm, "8191", false, "");
        assert!(!sargs.iter().any(|a| a == "--mtp"), "非法路径不应作为 --mtp 传入: {sargs:?}");
        assert!(!sargs.iter().any(|a| a.eq_ignore_ascii_case("medium") || a.eq_ignore_ascii_case("--effort=medium")), "{sargs:?}");
        assert!(sargs.windows(2).any(|w| w[0] == "--effort" && w[1] == "high"), "{sargs:?}");
        assert!(sargs.iter().any(|a| a == "--effort=high"), "{sargs:?}");
        assert!(!sargs.iter().any(|a| a == "--vram-reserve" || a.starts_with("--vram-reserve=")), "{sargs:?}");
        assert!(sargs.windows(2).any(|w| w[0] == "--vram-reserve-mib" && w[1] == "2048"), "{sargs:?}");
    }

    #[test]
    fn test_llama_no_kv_offload_direct_io_and_bare_flash_attn_migration() {
        let mut m = LlamaModel {
            name: "llama-flags-r6".into(),
            path: "/models/m.gguf".into(),
            engine: "llama".into(),
            params: ModelParams {
                no_kv_offload: true,
                direct_io: true,
                extra: "-fa --ctx-size 8192".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let args = super::build_llama_direct_args(&m, "8094");
        assert!(args.iter().any(|a| a == "--no-kv-offload"), "{args:?}");
        assert!(args.iter().any(|a| a == "--direct-io"), "{args:?}");
        assert!(args.windows(2).any(|w| w[0] == "-fa" && w[1] == "on"), "裸 -fa 应迁移为 -fa on: {args:?}");

        // extra 中含 --no-direct-io 时不再重复输出 --direct-io，且尾部裸 --flash-attn 也应迁移为 -fa on
        m.params.extra = "--no-direct-io --flash-attn".into();
        let args2 = super::build_llama_direct_args(&m, "8094");
        assert!(!args2.iter().any(|a| a == "--direct-io"), "extra 有 --no-direct-io 时不应叠加 --direct-io: {args2:?}");
        assert!(args2.iter().any(|a| a == "--no-direct-io"), "{args2:?}");
        assert!(args2.windows(2).any(|w| w[0] == "-fa" && w[1] == "on"), "尾部裸 --flash-attn 应迁移为 -fa on: {args2:?}");
    }

    #[test]
    fn test_strata_direct_effort_aliases_and_engine_only_flag_stripping() {
        let sm = LlamaModel {
            name: "strata-r7".into(),
            path: "/models/m.strata".into(),
            engine: "strata".into(),
            params: ModelParams {
                reasoning_effort: "none".into(),
                extra: "--effort minimal --effort=max --ple-gguf /a/ple.gguf --expert-profile=fast --ngram /a/n.bin".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let sargs = build_strata_direct_args_with_key(&sm, "8192", false, "");
        assert!(sargs.windows(2).any(|w| w[0] == "--effort" && w[1] == "off"), "{sargs:?}");
        assert!(sargs.windows(2).any(|w| w[0] == "--effort" && w[1] == "low"), "{sargs:?}");
        assert!(sargs.iter().any(|a| a == "--effort=xhigh"), "{sargs:?}");
        assert!(!sargs.iter().any(|a| a.starts_with("--ple-gguf") || a.starts_with("--expert-profile") || a.starts_with("--ngram")), "{sargs:?}");
    }

    #[test]
    fn test_norm_path_cmp_unc_prefix() {
        let got = super::norm_path_cmp(r"\\?\UNC\Server\Share\a.gguf");
        if cfg!(windows) {
            assert_eq!(got, r"\\server\share\a.gguf");
        } else {
            assert_eq!(got, r"\\Server\Share\a.gguf");
        }
        let got_lower = super::norm_path_cmp(r"\\?\unc\Server\Share\a.gguf");
        if cfg!(windows) {
            assert_eq!(got_lower, r"\\server\share\a.gguf");
        } else {
            assert_eq!(got_lower, r"\\Server\Share\a.gguf");
        }
    }

    #[test]
    fn test_strata_direct_filters_inkling_only_flags_by_shape() {
        let base_params = || ModelParams {
            turbo: "turbo".into(),
            fast_kernels: true,
            kv_prealloc: true,
            kv_offload: "auto".into(),
            kv_resident: "32k".into(),
            extra: "--turbo-max --fast-kernels --kv-prealloc --kv-offload cpu --kv-resident 16k --set kv-offload=auto --set kv-resident=8k --set STRATA_INK_KV_PREALLOC=1 --temp 0.6".into(),
            ..Default::default()
        };

        // Qwen4: strip Inkling-only flags (structured + extra), keep --kv-resident
        let qwen4 = LlamaModel {
            name: "Qwen4-35B-A3B".into(),
            path: "/models/Qwen4-35B-A3B.strata".into(),
            engine: "strata".into(),
            params: base_params(),
            ..Default::default()
        };
        let qargs = build_strata_direct_args_with_key(&qwen4, "8195", false, "");
        for forbidden in [
            "--turbo",
            "--turbo-max",
            "--fast-kernels",
            "--kv-prealloc",
            "--kv-offload",
        ] {
            assert!(!qargs.iter().any(|a| a == forbidden), "Qwen4 must drop {forbidden}: {qargs:?}");
        }
        assert!(!qargs.iter().any(|a| a.starts_with("kv-offload=")), "{qargs:?}");
        assert!(!qargs.iter().any(|a| a.starts_with("STRATA_INK_KV_PREALLOC")), "{qargs:?}");
        assert!(qargs.iter().any(|a| a == "kv-resident=32k"), "Qwen4 keeps kv-resident: {qargs:?}");
        assert!(qargs.windows(2).any(|w| w[0] == "--temp" && w[1] == "0.6"), "{qargs:?}");

        // Non-Inkling shapes: Glimmer, DSV41 strip Inkling-only AND --kv-resident
        for (name, path) in [
            ("Muse-Glimmer", "/models/muse-glimmer.strata"),
            ("DeepSeek41", "/models/deepseek41.strata"),
        ] {
            let m = LlamaModel {
                name: name.into(),
                path: path.into(),
                engine: "strata".into(),
                params: base_params(),
                ..Default::default()
            };
            let args = build_strata_direct_args_with_key(&m, "8196", false, "");
            for forbidden in [
                "--turbo",
                "--turbo-max",
                "--fast-kernels",
                "--kv-prealloc",
                "--kv-offload",
                "--kv-resident",
            ] {
                assert!(!args.iter().any(|a| a == forbidden), "{name} must drop {forbidden}: {args:?}");
            }
            assert!(
                !args.iter().any(|a| a.starts_with("kv-offload=")
                    || a.starts_with("kv-resident=")
                    || a.starts_with("STRATA_INK_KV_PREALLOC")),
                "{name} must drop inkling --set entries: {args:?}"
            );
            assert!(args.windows(2).any(|w| w[0] == "--temp" && w[1] == "0.6"), "{args:?}");
        }

        // Strata 0.2.45+: NemoChonk and Hy4.1-Flash strip Inkling-only flags, keep --kv-resident
        for (name, path) in [
            ("NemoChonk", "/models/nemochonk.strata"),
            ("Hy4.1-Flash-GSQ-RCO-IQ2_XXS", "/models/hy41.gguf"),
        ] {
            let m = LlamaModel {
                name: name.into(),
                path: path.into(),
                engine: "strata".into(),
                params: base_params(),
                ..Default::default()
            };
            let args = build_strata_direct_args_with_key(&m, "8196", false, "");
            for forbidden in [
                "--turbo",
                "--turbo-max",
                "--fast-kernels",
                "--kv-prealloc",
                "--kv-offload",
            ] {
                assert!(!args.iter().any(|a| a == forbidden), "{name} must drop {forbidden}: {args:?}");
            }
            assert!(
                !args.iter().any(|a| a.starts_with("kv-offload=") || a.starts_with("STRATA_INK_KV_PREALLOC")),
                "{name} must drop inkling --set entries: {args:?}"
            );
            assert!(args.iter().any(|a| a == "kv-resident=32k"), "{name} keeps kv-resident: {args:?}");
            assert!(args.windows(2).any(|w| w[0] == "--temp" && w[1] == "0.6"), "{args:?}");
        }

        // Default Inkling/generic model keeps Inkling flags and kv-resident
        let inkling = LlamaModel {
            name: "GenericStrata".into(),
            path: "/models/generic.strata".into(),
            engine: "strata".into(),
            params: ModelParams {
                turbo: "turbo".into(),
                fast_kernels: true,
                kv_prealloc: true,
                kv_offload: "auto".into(),
                kv_resident: "32k".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let iargs = build_strata_direct_args_with_key(&inkling, "8197", false, "");
        assert!(iargs.iter().any(|a| a == "--turbo"), "{iargs:?}");
        assert!(iargs.iter().any(|a| a == "--fast-kernels"), "{iargs:?}");
        assert!(iargs.iter().any(|a| a == "STRATA_INK_KV_PREALLOC=1"), "{iargs:?}");
        assert!(iargs.iter().any(|a| a == "kv-offload=auto"), "{iargs:?}");
        assert!(iargs.iter().any(|a| a == "kv-resident=32k"), "{iargs:?}");
    }
}

