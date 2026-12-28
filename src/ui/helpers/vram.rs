//! GGUF 分片检查、显存权重估算与模型总大小计算。

use crate::*;

/// 解析分片 GGUF 文件名：`*-<idx>-of-<total>.gguf`，保留原文件名中的 `-of-` 大小写，
/// 返回 `(prefix, idx, total, width, of_sep, ext)`。
fn parse_gguf_shard_parts_with_sep(name: &str) -> Option<(String, u32, u32, usize, String, String)> {
    script::parse_gguf_shard_parts_with_sep(name)
}

/// 解析分片 GGUF 文件名：`*-<idx>-of-<total>.gguf`，返回 `(prefix, idx, total, width, ext)`。
pub(crate) fn parse_gguf_shard_parts(name: &str) -> Option<(String, u32, u32, usize, String)> {
    script::parse_gguf_shard_parts(name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GgufShardStatus {
    pub(crate) total: u32,
    pub(crate) present: u32,
    pub(crate) missing: Vec<u32>,
}

/// 检查分片 GGUF（`*-00001-of-0000N.gguf`）同目录下 1..=N 全部分片是否完整。
pub(crate) fn check_gguf_shards(p: &std::path::Path) -> Option<GgufShardStatus> {
    let name = p.file_name().and_then(|n| n.to_str())?;
    let (prefix, _, total, width, of_sep, ext) = parse_gguf_shard_parts_with_sep(name)?;
    let dir = p.parent()?;
    let mut present = 0u32;
    let mut missing = Vec::new();
    for i in 1..=total {
        let shard_name = format!(
            "{}-{:0width$}{}{:0width$}{}",
            prefix, i, of_sep, total, ext,
            width = width
        );
        if dir.join(shard_name).is_file() {
            present += 1;
        } else {
            missing.push(i);
        }
    }
    Some(GgufShardStatus {
        total,
        present,
        missing,
    })
}

/// 判断模型是否已通过 `--shard`（结构化字段或额外参数）挂载外部伴随分片（如 Qwen4 的 ngram/PLE 表）。
/// Strata 引擎不使用 llama.cpp 的 `--shard` 参数，固定返回 `false`。
pub(crate) fn model_has_external_shard(m: &model_store::LlamaModel) -> bool {
    if script::resolve_engine(m) == "strata" {
        return false;
    }
    !m.params.shard.trim().is_empty()
        || m.params
            .extra
            .split_whitespace()
            .any(|t| t == "--shard" || t.starts_with("--shard="))
}

/// 文件名是否属于「常驻内存的查表类伴随文件」（N-gram 预测表 / PLE 逐层嵌入表），这类文件不占显存。
pub(crate) fn is_ram_table_companion_path(path: &str) -> bool {
    script::is_ram_table_companion_path(path)
}

/// 按已解析的分片结果估算占 GPU 显存的权重字节与常驻主机内存的查表字节：`(gpu_weight_bytes, host_ram_table_bytes)`。
/// 供 UI 帧循环复用 `resolved_model_shards_cached` 缓存，避免在主线程触发同步扫盘。
pub(crate) fn estimate_gpu_weight_bytes_with_resolved(
    m: &model_store::LlamaModel,
    params: &model_store::ModelParams,
    total_disk_bytes: u64,
    resolved: Option<&script::ResolvedShardSummary>,
    file_size_of: impl Fn(&str) -> u64,
) -> (u64, u64) {
    let is_strata = script::resolve_engine(m) == "strata";
    let sh = if is_strata { "" } else { params.shard.trim() };
    let mut gpu_w = total_disk_bytes;
    let mut ram_tbl = 0u64;
    let mut main_shards_norm: Vec<String> = Vec::new();
    let mut shard2_norm = String::new();
    if let Some(fname) = std::path::Path::new(&m.path).file_name().and_then(|n| n.to_str()) {
        if let Some((prefix, _, total, width, of_sep, ext)) = parse_gguf_shard_parts_with_sep(fname) {
            if let Some(dir) = std::path::Path::new(&m.path).parent() {
                let mk = |i: u32| {
                    dir.join(format!(
                        "{}-{:0width$}{}{:0width$}{}",
                        prefix, i, of_sep, total, ext,
                        width = width
                    ))
                    .to_string_lossy()
                    .to_string()
                };
                for i in 1..=total {
                    main_shards_norm.push(script::norm_path_cmp(&mk(i)));
                }
                if total == 2 {
                    let (p1, p2) = (mk(1), mk(2));
                    let (s1, s2) = (file_size_of(&p1), file_size_of(&p2));
                    shard2_norm = script::norm_path_cmp(&p2);
                    if s1 > 0 && s2 > 0 {
                        // 只有当用户把 shard2 文件路径显式填进 ple_gguf/ngram 字段时，才认定
                        // shard2 是常驻内存表并把它从 GPU 权重里拆出来。不再按「模型族 + 大小」
                        // 或「字节数相等」猜测——那会把正常的第二权重分片误判成 RAM 表，
                        // 导致显存低估（比高估更危险：用户以为跑得下、实际 OOM）。
                        let sh_is_ram_shard2 = !sh.is_empty()
                            && is_ram_table_companion_path(sh)
                            && script::norm_path_cmp(sh) == shard2_norm;
                        let named_ram = sh_is_ram_shard2
                            || [&params.ple_gguf, &params.ngram]
                                .iter()
                                .any(|p| !p.trim().is_empty() && script::norm_path_cmp(p) == shard2_norm);
                        if named_ram {
                            gpu_w = s1;
                            ram_tbl = s2;
                        }
                    }
                }
            }
        }
    }
    if main_shards_norm.is_empty() && !m.path.trim().is_empty() {
        main_shards_norm.push(script::norm_path_cmp(&m.path));
    }
    // 累加所有互不重复的常驻内存表伴随文件（如 ple_gguf + ngram 为不同文件时累加）；
    // 去重只按归一化路径：shard2 若已作为内存表计入，先 push 进 counted_ram，
    // 后续同路径的 ple/ngram/shard 自然被挡；绝不能按「字节数相同」判镜像——
    // 两个不同的 RAM 表文件若恰好同大小会被误跳过，导致 RAM 低估。
    let mut counted_ram: Vec<String> = Vec::new();
    if ram_tbl > 0 && !shard2_norm.is_empty() {
        counted_ram.push(shard2_norm.clone());
    }
    for p in [&params.ple_gguf, &params.ngram] {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            let np = script::norm_path_cmp(trimmed);
            let sz = file_size_of(trimmed);
            if !counted_ram.contains(&np) {
                if main_shards_norm.contains(&np) {
                    gpu_w = gpu_w.saturating_sub(sz);
                }
                counted_ram.push(np);
                ram_tbl = ram_tbl.saturating_add(sz);
            }
        }
    }
    if !sh.is_empty() {
        if is_ram_table_companion_path(sh) {
            let np = script::norm_path_cmp(sh);
            let sz = file_size_of(sh);
            if !counted_ram.contains(&np) {
                if main_shards_norm.contains(&np) {
                    gpu_w = gpu_w.saturating_sub(sz);
                }
                counted_ram.push(np);
                ram_tbl = ram_tbl.saturating_add(sz);
            }
        } else {
            let n = script::norm_path_cmp(sh);
            if !main_shards_norm.contains(&n) && !counted_ram.contains(&n) {
                gpu_w = gpu_w.saturating_add(file_size_of(sh));
            }
        }
    }
    if let Some(resolved) = resolved {
        let mut counted_gpu: std::collections::HashSet<String> =
            main_shards_norm.iter().cloned().collect();
        if !sh.is_empty() && !is_ram_table_companion_path(sh) {
            let nsh = script::norm_path_cmp(sh);
            if !counted_ram.contains(&nsh) {
                counted_gpu.insert(nsh);
            }
        }
        for s in &resolved.shards {
            if s.index <= 1 || !matches!(s.source, script::ShardSource::Manual | script::ShardSource::AutoReused) {
                continue;
            }
            let Some(sp) = s.path.as_deref() else {
                continue;
            };
            let nsp = script::norm_path_cmp(sp);
            let sz = file_size_of(sp);
            if sz == 0 {
                continue;
            }
            if s.source == script::ShardSource::Manual {
                if let Some(dir) = std::path::Path::new(&m.path).parent() {
                    let local_slot = dir.join(&s.expected_filename).to_string_lossy().to_string();
                    let nlocal = script::norm_path_cmp(&local_slot);
                    if nlocal != nsp
                        && !counted_ram.contains(&nlocal)
                        && counted_gpu.contains(&nlocal)
                    {
                        let local_sz = file_size_of(&local_slot);
                        if local_sz > 0 {
                            gpu_w = gpu_w.saturating_sub(local_sz);
                            counted_gpu.remove(&nlocal);
                        }
                    }
                }
            }
            if is_ram_table_companion_path(sp) {
                if !counted_ram.contains(&nsp) {
                    counted_ram.push(nsp);
                    ram_tbl = ram_tbl.saturating_add(sz);
                }
            } else {
                if counted_ram.contains(&nsp) {
                    continue;
                }
                if counted_gpu.insert(nsp) {
                    gpu_w = gpu_w.saturating_add(sz);
                }
            }
        }
    }
    (gpu_w, ram_tbl)
}

/// 估算真正占 GPU 显存的权重字节与常驻主机内存的查表字节：`(gpu_weight_bytes, host_ram_table_bytes)`。
/// 双分片 Qwen4 这类模型的第 2 分片（PLE / N-gram 表）与 `--ple-gguf` / `--ngram` / `--shard` 均只放内存，
/// 不再被重复累加为显存。`params` 传入当前生效（或编辑中）的参数。
pub(crate) fn estimate_gpu_weight_bytes(
    m: &model_store::LlamaModel,
    params: &model_store::ModelParams,
    total_disk_bytes: u64,
    file_size_of: impl Fn(&str) -> u64,
) -> (u64, u64) {
    let is_strata = script::resolve_engine(m) == "strata";
    let resolved = script::resolve_model_shards(
        &m.path,
        &m.shard_overrides,
        if is_strata { "" } else { &params.shard },
        &script::global_model_dirs(),
    );
    estimate_gpu_weight_bytes_with_resolved(m, params, total_disk_bytes, resolved.as_ref(), file_size_of)
}

/// `-ngl N`：按卸载到 GPU 的层数折算显存权重（`ngl=0` 为纯 CPU，显存权重归零；部分层按 `ngl / block_count` 折算）。
pub(crate) fn apply_ngl_gpu_weight(gpu_weight_bytes: u64, ngl: &str, block_count: u64) -> u64 {
    let Ok(n) = ngl.trim().parse::<u64>() else {
        return gpu_weight_bytes;
    };
    if n == 0 {
        return 0;
    }
    if block_count == 0 || n >= block_count {
        return gpu_weight_bytes;
    }
    let ratio = (n as f64 / block_count as f64).clamp(0.0, 1.0);
    ((gpu_weight_bytes as f64) * ratio).round() as u64
}

/// `--n-cpu-moe N`：前 N 层专家权重放内存，按 MoE 专家约占 78% 权重折算显存权重。
pub(crate) fn apply_moe_cpu_offload_weight(gpu_weight_bytes: u64, n_cpu_moe: &str, block_count: u64) -> u64 {
    let n = n_cpu_moe.trim().parse::<u64>().unwrap_or(0);
    if n == 0 || block_count == 0 {
        return gpu_weight_bytes;
    }
    let ratio = (n.min(block_count) as f64 / block_count as f64) * 0.78;
    (gpu_weight_bytes as f64 * (1.0 - ratio)).round() as u64
}

/// Strata `kv-resident`：只有常驻 token 的 KV 占显存，其余流式放内存。
pub(crate) fn effective_kv_vram_tokens(is_strata: bool, ctx_tokens: u64, kv_resident: &str) -> u64 {
    if !is_strata {
        return ctx_tokens;
    }
    let r = script::ctx_label_tokens(kv_resident)
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| kv_resident.trim().parse::<u64>().ok())
        .unwrap_or(0);
    if r > 0 && r < ctx_tokens {
        r
    } else {
        ctx_tokens
    }
}


/// 格式化缺失分片编号列表（如 `00002, 00004`），超过 4 个时折叠显示。
pub(crate) fn format_missing_shards(missing: &[u32]) -> String {
    let mut parts: Vec<String> = missing.iter().take(4).map(|n| format!("{:05}", n)).collect();
    if missing.len() > 4 {
        parts.push(format!("+{}…", missing.len() - 4));
    }
    parts.join(", ")
}


/// 计算模型文件的总字节数：对于分片 GGUF（如 `model-00001-of-00004.gguf`），自动累加同目录全部 `00001..=NNNNN` 分片大小。
pub(crate) fn total_model_file_size(p: &std::path::Path) -> u64 {
    let Ok(meta) = std::fs::metadata(p) else {
        return 0;
    };
    if !meta.is_file() {
        return 0;
    }
    let single = meta.len();
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return single;
    };
    let Some((prefix, _, total, width, of_sep, ext)) = parse_gguf_shard_parts_with_sep(name) else {
        return single;
    };
    let Some(dir) = p.parent() else {
        return single;
    };
    let mut sum = 0u64;
    for i in 1..=total {
        let shard_name = format!(
            "{}-{:0width$}{}{:0width$}{}",
            prefix, i, of_sep, total, ext,
            width = width
        );
        let shard_path = dir.join(shard_name);
        if let Ok(sm) = std::fs::metadata(&shard_path) {
            if sm.is_file() {
                sum = sum.saturating_add(sm.len());
            }
        }
    }
    if sum > 0 { sum } else { single }
}

/// 根据本机总显存、模型 GGUF 元数据与目标引擎（llama.cpp / Strata），一键推荐最优安全参数组合。
/// 保留用户已填写的非显存项（API Key / 思考 / 伴生路径 / extra），仅优化上下文、KV 精度、卸载与并发。
pub(crate) fn recommend_optimal_params(
    base: &model_store::ModelParams,
    model_size_bytes: u64,
    has_mmproj: bool,
    meta: Option<&script::GgufMeta>,
    total_vram_gb: f64,
    is_strata: bool,
) -> (model_store::ModelParams, String) {
    recommend_optimal_params_with_strata_caps(
        base,
        model_size_bytes,
        has_mmproj,
        meta,
        total_vram_gb,
        is_strata,
        true,
        true,
    )
}

/// 同 `recommend_optimal_params`，但显式区分 Strata 子引擎能力：
/// - `allow_strata_inkling_flags`：`strata-q4-lite` 等 Qwen4 引擎不支持 `--kv-offload` / `--turbo`；
/// - `allow_strata_kv_resident`：`.strata` 独立引擎不支持 `--kv-resident`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn recommend_optimal_params_with_strata_caps(
    base: &model_store::ModelParams,
    model_size_bytes: u64,
    has_mmproj: bool,
    meta: Option<&script::GgufMeta>,
    total_vram_gb: f64,
    is_strata: bool,
    allow_strata_inkling_flags: bool,
    allow_strata_kv_resident: bool,
) -> (model_store::ModelParams, String) {
    let mut p = base.clone();
    let total_gb = if total_vram_gb.is_finite() {
        total_vram_gb.max(4.0)
    } else {
        8.0
    };
    let usable_gb = (total_gb - 1.6).max(2.0);
    let weight_gb = (model_size_bytes as f64) / 1_073_741_824.0;
    let vis_gb = if has_mmproj
        && !p.vision.trim().eq_ignore_ascii_case("off")
        && !p.vision.trim().eq_ignore_ascii_case("cpu")
    {
        0.9
    } else {
        0.0
    };
    let is_moe = meta.is_some_and(|m| m.expert_count >= 16);
    let headroom_gb = usable_gb - weight_gb - vis_gb;

    let summary = if is_strata {
        p.parallel = "1".to_string();
        // Strata 0.2.34：Qwen4 全系固定走主引擎 strata，路由字段已退役，推荐配参顺手清掉旧残留
        p.qwen4_route.clear();
        if p.drafting.trim().is_empty() {
            p.drafting = "auto".to_string();
        }
        if allow_strata_inkling_flags {
            if is_moe && p.turbo.trim().is_empty() {
                p.turbo = "turbo".to_string();
            }
        } else {
            p.turbo.clear();
            p.kv_offload.clear();
            p.fast_kernels = false;
            p.kv_prealloc = false;
        }
        if headroom_gb >= 6.0 {
            p.ctx = "128k".to_string();
            p.kv = "int8".to_string();
            if allow_strata_inkling_flags {
                p.kv_offload = "auto".to_string();
            }
            p.kv_resident.clear();
            if allow_strata_inkling_flags {
                crate::tf!("128K + int8 KV + 自动卸载（适配 {}G 显存）", format!("{:.0}", total_gb))
            } else {
                crate::tf!("128K + int8 KV（适配 {}G 显存）", format!("{:.0}", total_gb))
            }
        } else if headroom_gb >= 2.5 {
            p.ctx = "64k".to_string();
            p.kv = "q4_0".to_string();
            if allow_strata_inkling_flags {
                p.kv_offload = "auto".to_string();
            }
            p.kv_resident.clear();
            if allow_strata_inkling_flags {
                crate::tf!("64K + q4_0 KV + 自动卸载（适配 {}G 显存）", format!("{:.0}", total_gb))
            } else {
                crate::tf!("64K + q4_0 KV（适配 {}G 显存）", format!("{:.0}", total_gb))
            }
        } else {
            p.ctx = "32k".to_string();
            p.kv = "q4_0".to_string();
            if allow_strata_inkling_flags {
                p.kv_offload = "auto".to_string();
            }
            if allow_strata_kv_resident {
                p.kv_resident = "8k".to_string();
            } else {
                p.kv_resident.clear();
            }
            if has_mmproj && !p.vision.trim().eq_ignore_ascii_case("off") {
                p.vision = "cpu".to_string();
            }
            // Qwen4（非 Inkling 兼容引擎）本就固定在主引擎 strata：显存吃紧时只需给系统内存预留一个下限，
            // 不再写已退役的 qwen4_route / STRATA_QWEN4_ON_MAIN
            let use_qwen4_main = !allow_strata_inkling_flags && headroom_gb < 0.0;
            if use_qwen4_main && p.ram_keep_gib.trim().is_empty() {
                p.ram_keep_gib = "4".to_string();
            }
            if use_qwen4_main {
                crate::tf!(
                    "32K + q4_0 KV + 主引擎 RAM 卸载（适配 {}G 显存）",
                    format!("{:.0}", total_gb)
                )
            } else if allow_strata_kv_resident {
                crate::tf!("32K + q4_0 KV + 8K 常驻显存（适配 {}G 显存）", format!("{:.0}", total_gb))
            } else {
                crate::tf!("32K + q4_0 KV（适配 {}G 显存）", format!("{:.0}", total_gb))
            }
        }
    } else {
        p.ngl = "99".to_string();
        p.fa = "on".to_string();
        p.parallel = "1".to_string();
        if !has_mmproj && p.cache_reuse.trim().is_empty() {
            p.cache_reuse = "256".to_string();
        }
        if headroom_gb >= 5.0 {
            p.ctx = "131072".to_string();
            p.kv = "q8_0".to_string();
            p.fit = "off".to_string();
            p.n_cpu_moe.clear();
            crate::tf!("128K + q8_0 KV + ngl=99（适配 {}G 显存）", format!("{:.0}", total_gb))
        } else if headroom_gb >= 1.8 {
            p.ctx = "65536".to_string();
            p.kv = "q4_0".to_string();
            p.fit = "on".to_string();
            p.n_cpu_moe.clear();
            crate::tf!("64K + q4_0 KV + --fit（适配 {}G 显存）", format!("{:.0}", total_gb))
        } else {
            p.ctx = "32768".to_string();
            p.kv = "q4_0".to_string();
            p.fit = "on".to_string();
            if has_mmproj && !p.vision.trim().eq_ignore_ascii_case("off") {
                p.vision = "cpu".to_string();
            }
            p.n_cpu_moe.clear();
            if is_moe {
                if let Some(m) = meta {
                    if m.block_count > 2 && weight_gb > usable_gb * 0.78 {
                        let excess = (weight_gb - usable_gb * 0.78) / weight_gb.max(0.1);
                        let max_offload = (m.block_count - 2).max(1) as f64;
                        let layers = ((m.block_count as f64) * (excess / 0.80))
                            .ceil()
                            .clamp(1.0, max_offload) as u64;
                        p.n_cpu_moe = layers.to_string();
                    }
                }
            }
            if !p.n_cpu_moe.is_empty() {
                crate::tf!(
                    "32K + q4_0 KV + --fit + n-cpu-moe={}（适配 {}G 显存）",
                    p.n_cpu_moe,
                    format!("{:.0}", total_gb)
                )
            } else {
                crate::tf!("32K + q4_0 KV + --fit（适配 {}G 显存）", format!("{:.0}", total_gb))
            }
        }
    };

    (p, summary)
}

#[cfg(test)]
mod vram_tests {
    use super::{apply_moe_cpu_offload_weight, apply_ngl_gpu_weight, recommend_optimal_params};
    use crate::model_store::ModelParams;

    #[test]
    fn test_apply_ngl_gpu_weight_handles_zero_partial_and_full() {
        let total = 20_000_000_000u64;
        assert_eq!(apply_ngl_gpu_weight(total, "0", 40), 0);
        assert_eq!(apply_ngl_gpu_weight(total, "20", 40), 10_000_000_000);
        assert_eq!(apply_ngl_gpu_weight(total, "99", 40), total);
        assert_eq!(apply_ngl_gpu_weight(total, "", 40), total);
    }

    #[test]
    fn test_apply_moe_cpu_offload_weight_rounds_and_clamps() {
        assert_eq!(apply_moe_cpu_offload_weight(1000, "0", 10), 1000);
        assert_eq!(apply_moe_cpu_offload_weight(1000, "5", 10), 610);
        assert_eq!(apply_moe_cpu_offload_weight(1000, "10", 10), 220);
        assert_eq!(apply_moe_cpu_offload_weight(1000, "99", 10), 220);
        assert_eq!(apply_moe_cpu_offload_weight(1000, "5", 0), 1000);
    }

    #[test]
    fn test_recommend_optimal_params_clears_stale_n_cpu_moe_on_non_moe() {
        let base = ModelParams {
            n_cpu_moe: "18".into(),
            ..Default::default()
        };
        let (rec, _) = recommend_optimal_params(&base, 14 * 1024 * 1024 * 1024, false, None, 16.0, false);
        assert!(rec.n_cpu_moe.is_empty(), "非 MoE 显存紧张分支应清除残留 n_cpu_moe");
    }

    #[test]
    fn test_estimate_gpu_weight_bytes_single_file_does_not_double_count_self_shard() {
        let path = if cfg!(windows) {
            r"E:\models\qwen3-32b.gguf"
        } else {
            "/models/qwen3-32b.gguf"
        };
        let m = crate::model_store::LlamaModel {
            name: "Qwen3-32B".into(),
            path: path.into(),
            ..Default::default()
        };
        let params = ModelParams {
            shard: path.into(),
            ..Default::default()
        };
        let (gpu_w, ram_tbl) = super::estimate_gpu_weight_bytes(&m, &params, 18_000, |_| 18_000);
        assert_eq!(gpu_w, 18_000, "单文件模型 shard 指向自身时不应重复累加显存权重");
        assert_eq!(ram_tbl, 0);
    }

    #[test]
    fn test_mixed_case_of_shard_check_and_total_size() {
        let base = std::env::temp_dir().join(format!("ai-launcher-mixed-of-{}", std::process::id()));
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let s1 = base.join("Mix-00001-Of-00002.gguf");
        let s2 = base.join("Mix-00002-Of-00002.gguf");
        let _ = std::fs::write(&s1, vec![b'a'; 12]);
        let _ = std::fs::write(&s2, vec![b'b'; 28]);
        let st = super::check_gguf_shards(&s1).unwrap();
        assert_eq!(st.total, 2);
        assert_eq!(st.present, 2);
        assert!(st.missing.is_empty());
        assert_eq!(super::total_model_file_size(&s1), 40);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_recommend_optimal_params_qwen4_main_offload_and_clear() {
        let base = ModelParams::default();
        // 16G 显存跑 18G Qwen4 模型（headroom < 0）-> 推荐主引擎 RAM 卸载 + 4G 预留
        let mut stale = base.clone();
        stale.qwen4_route = "main".to_string();
        let (tight, desc) = super::recommend_optimal_params_with_strata_caps(
            &stale,
            18 * 1024 * 1024 * 1024,
            false,
            None,
            16.0,
            true,
            false,
            false,
        );
        // Strata 0.2.34 起不再设已退役的路由字段，只保留 RAM 预留兜底；旧残留即使传进来也会被清掉
        assert!(tight.qwen4_route.is_empty(), "推荐配参不得再写旧 qwen4_route");
        assert_eq!(tight.ram_keep_gib, "4");
        assert!(desc.contains("主引擎") || desc.contains("main-engine"), "{desc}");

        // 显存紧平衡（16G 跑 13.5G 模型，headroom 处于 0..2.5 之间）-> 路由残留继续为空
        let (mid, _) = super::recommend_optimal_params_with_strata_caps(
            &tight,
            (13.5 * 1024.0 * 1024.0 * 1024.0) as u64,
            false,
            None,
            16.0,
            true,
            false,
            false,
        );
        assert!(mid.qwen4_route.is_empty(), "headroom >= 0 时应清除残留 qwen4_route");

        // 显存充足（32G 跑 15G 模型，headroom >= 2.5）-> 清除残留主引擎路由，交回自动判定
        let (ample, _) = super::recommend_optimal_params_with_strata_caps(
            &tight,
            15 * 1024 * 1024 * 1024,
            false,
            None,
            32.0,
            true,
            false,
            false,
        );
        assert!(ample.qwen4_route.is_empty(), "显存充足时应清除 qwen4_route");
    }

    #[test]
    fn test_is_ram_table_companion_path_variants_and_win_backslash() {
        assert!(super::is_ram_table_companion_path(r"D:\models\Qwen4-35B-n-gram.gguf"));
        assert!(super::is_ram_table_companion_path(r"D:\models\Qwen4_n_gram.gguf"));
        assert!(super::is_ram_table_companion_path(r"D:\models\Qwen4-ngrm.gguf"));
        assert!(super::is_ram_table_companion_path(r"D:\models\Qwen4-PLE.gguf"));
        assert!(
            !super::is_ram_table_companion_path(r"D:\ple\Qwen4-35B-Q4_K_M.gguf"),
            "父目录名包含 ple 时不应把常规模型分片误判为 RAM 查表"
        );
    }

    #[test]
    fn test_estimate_gpu_weight_bytes_three_shard_ple_not_double_counted() {
        let p1 = "/models/M-00001-of-00003.gguf";
        let p2 = "/models/M-00002-of-00003.gguf";
        let p3 = "/models/M-00003-of-00003.gguf";
        let m = crate::model_store::LlamaModel {
            name: "M".into(),
            path: p1.into(),
            ..Default::default()
        };
        let params = ModelParams {
            ple_gguf: p3.into(),
            ..Default::default()
        };
        let (gpu_w, ram_tbl) = super::estimate_gpu_weight_bytes(&m, &params, 30_000, |p| {
            if p == p1 || p == p2 || p == p3 {
                10_000
            } else {
                0
            }
        });
        assert_eq!(gpu_w, 20_000, "3 分片中显式指定为 PLE 的分片应从 GPU 权重扣除");
        assert_eq!(ram_tbl, 10_000);
    }

    #[test]
    fn test_estimate_gpu_weight_bytes_three_shard_ram_shard_deducts_gpu() {
        let p1 = "/models/M-ngram-00001-of-00003.gguf";
        let p2 = "/models/M-ngram-00002-of-00003.gguf";
        let p3 = "/models/M-ngram-00003-of-00003.gguf";
        let m = crate::model_store::LlamaModel {
            name: "M".into(),
            path: p1.into(),
            ..Default::default()
        };
        let params = ModelParams {
            shard: p3.into(),
            ..Default::default()
        };
        let (gpu_w, ram_tbl) = super::estimate_gpu_weight_bytes(&m, &params, 30_000, |p| {
            if p == p1 || p == p2 || p == p3 {
                10_000
            } else {
                0
            }
        });
        assert_eq!(gpu_w, 20_000, "3 分片中通过 --shard 指定的 RAM 查表分片应从 GPU 权重扣除");
        assert_eq!(ram_tbl, 10_000);
    }

    #[test]
    fn test_recommend_optimal_params_clears_inkling_bool_flags_on_non_inkling_strata() {
        let base = ModelParams {
            turbo: "turbo".to_string(),
            kv_offload: "auto".to_string(),
            fast_kernels: true,
            kv_prealloc: true,
            ..Default::default()
        };
        let (rec, _) = super::recommend_optimal_params_with_strata_caps(
            &base,
            12 * 1024 * 1024 * 1024,
            false,
            None,
            24.0,
            true,
            false,
            true,
        );
        assert!(rec.turbo.is_empty());
        assert!(rec.kv_offload.is_empty());
        assert!(!rec.fast_kernels);
        assert!(!rec.kv_prealloc);
    }

    #[test]
    fn test_estimate_gpu_weight_bytes_ignores_llama_shard_on_strata() {
        let m = crate::model_store::LlamaModel {
            name: "StrataWithStaleShard".into(),
            path: "/models/qwen4.strata".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        let params = ModelParams {
            shard: "/models/extra-llama-shard.gguf".into(),
            ..Default::default()
        };
        let (gpu_w, ram_tbl) = super::estimate_gpu_weight_bytes(&m, &params, 12_000, |_| 8_000);
        assert_eq!(gpu_w, 12_000, "Strata 引擎不应把残留 llama --shard 累加进显存权重");
        assert_eq!(ram_tbl, 0);
    }

    #[test]
    fn test_estimate_gpu_weight_bytes_no_double_count_non_ram_shard_matching_ple() {
        let p1 = "/models/Base-00001-of-00002.gguf";
        let extra = "/models/extra_companion.gguf";
        let m = crate::model_store::LlamaModel {
            name: "Base".into(),
            path: p1.into(),
            ..Default::default()
        };
        let params = ModelParams {
            ple_gguf: extra.into(),
            shard: extra.into(),
            ..Default::default()
        };
        let (gpu_w, ram_tbl) = super::estimate_gpu_weight_bytes_with_resolved(
            &m,
            &params,
            10_000,
            None,
            |p| if p == extra { 4_000 } else { 5_000 },
        );
        assert_eq!(ram_tbl, 4_000, "ple_gguf 应计入 RAM 表");
        assert_eq!(gpu_w, 10_000, "同路径的非 RAM 命名 --shard 不应重复累加进 GPU 权重");
    }

    #[test]
    fn test_estimate_gpu_weight_bytes_manual_ram_override_subtracts_local_shard() {
        let p1 = "/models/M-00001-of-00002.gguf";
        let local2 = "/models/M-00002-of-00002.gguf";
        let override_ram = "/alt/M-ngram-00002-of-00002.gguf";
        let m = crate::model_store::LlamaModel {
            name: "M".into(),
            path: p1.into(),
            ..Default::default()
        };
        let resolved = crate::script::ResolvedShardSummary {
            total: 2,
            present: 2,
            reused: 0,
            manual: 1,
            missing: Vec::new(),
            broken_manual: Vec::new(),
            shards: vec![
                crate::script::ResolvedShard {
                    index: 1,
                    total: 2,
                    expected_filename: "M-00001-of-00002.gguf".into(),
                    source: crate::script::ShardSource::Local,
                    path: Some(p1.into()),
                    candidates: Vec::new(),
                },
                crate::script::ResolvedShard {
                    index: 2,
                    total: 2,
                    expected_filename: "M-00002-of-00002.gguf".into(),
                    source: crate::script::ShardSource::Manual,
                    path: Some(override_ram.into()),
                    candidates: Vec::new(),
                },
            ],
        };
        let (gpu_w, ram_tbl) = super::estimate_gpu_weight_bytes_with_resolved(
            &m,
            &ModelParams::default(),
            20_000,
            Some(&resolved),
            |p| {
                let np = crate::script::norm_path_cmp(p);
                if np == crate::script::norm_path_cmp(p1) || np == crate::script::norm_path_cmp(local2) {
                    10_000
                } else if np == crate::script::norm_path_cmp(override_ram) {
                    7_000
                } else {
                    0
                }
            },
        );
        assert_eq!(gpu_w, 10_000, "用 RAM 表命名的手动覆盖替换本地分片 2 时应扣除本地分片 2");
        assert_eq!(ram_tbl, 7_000, "替换后的 RAM 表覆盖文件应计入主机内存表");
    }
}



