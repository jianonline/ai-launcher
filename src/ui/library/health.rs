//! 模型库一键体检与自动修复：检测空 -ngl、显存超限、.strata 引擎错配、失效伴随文件、模型缺失与端口冲突。

use super::*;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelHealthKind {
    MissingModelFile,
    StrataEngineMismatch,
    EmptyNgl,
    MissingCompanion,
    PortConflict,
    VramOverflow,
    StrataConfigDrift,
}

impl ModelHealthKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::MissingModelFile => i18n::t("模型缺失"),
            Self::StrataEngineMismatch => i18n::t("引擎异常"),
            Self::EmptyNgl => i18n::t("GPU 层数未设"),
            Self::MissingCompanion => i18n::t("伴随失效"),
            Self::PortConflict => i18n::t("端口冲突"),
            Self::VramOverflow => i18n::t("显存超限"),
            Self::StrataConfigDrift => i18n::t("配置漂移"),
        }
    }

    pub fn color(self) -> egui::Color32 {
        match self {
            Self::MissingModelFile | Self::StrataEngineMismatch => theme::ERR,
            Self::VramOverflow
            | Self::EmptyNgl
            | Self::MissingCompanion
            | Self::PortConflict
            | Self::StrataConfigDrift => theme::WARN,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelHealthIssue {
    pub model_name: String,
    pub kind: ModelHealthKind,
    pub summary: String,
    pub auto_fixable: bool,
}

fn effective_model_port_num(m: &LlamaModel) -> Option<u16> {
    let norm = script::normalize_port_token(&m.port);
    let raw = if norm.is_empty() {
        script::model_default_port(m)
    } else {
        norm.as_str()
    };
    raw.parse::<u16>().ok().filter(|&p| p > 0)
}

fn strata_supports_kv_offload(m: &LlamaModel) -> bool {
    model_store::strata_supports_kv_offload(m)
}

pub(crate) fn strata_vram_already_mitigated(m: &LlamaModel) -> bool {
    let vis_ok = m.mmproj.trim().is_empty()
        || m.params.vision.trim().eq_ignore_ascii_case("cpu")
        || m.params.vision.trim().eq_ignore_ascii_case("off");
    let kv_low = m.params.kv.trim().to_ascii_lowercase();
    let kv_ok = matches!(kv_low.as_str(), "q4_0" | "q4_1" | "int4" | "k4v4");
    let offload_ok = !strata_supports_kv_offload(m)
        || (!m.params.kv_offload.trim().is_empty()
            && !m.params.kv_offload.trim().eq_ignore_ascii_case("off"));
    // Strata 留空或 0/auto 的 ctx 默认按模型上限（128k/256k）启动，因此只有显式设置且 0 < toks <= 65536 才算已缓解上下文显存占用
    let ctx_ok = script::ctx_label_tokens(&m.params.ctx)
        .and_then(|s| s.parse::<u64>().ok())
        .is_some_and(|toks| toks > 0 && toks <= 65536);
    vis_ok && kv_ok && offload_ok && ctx_ok
}

fn estimate_vram_for_audit(m: &LlamaModel) -> Option<f64> {
    let is_strata = script::resolve_engine(m) == "strata";
    let fsz = {
        // estimate_gpu_weight_bytes 会基于同目录基础体积再叠加 Manual/AutoReused 外部分片，
        // 若此处用 total_model_file_size_with_shards 会把外部分片重复计算两次。
        let live = total_model_file_size(Path::new(&m.path));
        if live > 0 {
            live
        } else {
            m.file_size
        }
    };
    if fsz == 0 {
        return None;
    }
    let vis_gpu = !m.params.vision.trim().eq_ignore_ascii_case("off")
        && !m.params.vision.trim().eq_ignore_ascii_case("cpu");
    let mm_sz = if vis_gpu {
        file_size_on_disk(&m.mmproj)
    } else {
        0
    };
    let mtp_sz = if !is_strata && m.params.spec_type.trim().eq_ignore_ascii_case("draft-mtp") {
        520 * 1024 * 1024
    } else {
        0
    };
    let (gpu_w, _ram) = estimate_gpu_weight_bytes(m, &m.params, fsz, file_size_on_disk);
    let cpu_only = !is_strata && m.params.ngl.trim() == "0";
    let meta = if script::is_strata_file(&m.path) {
        None
    } else {
        script::read_gguf_meta(&m.path)
    };
    if let Some(meta) = meta {
        let gpu_w = if is_strata {
            gpu_w
        } else {
            let after_ngl = apply_ngl_gpu_weight(gpu_w, &m.params.ngl, meta.block_count);
            apply_moe_cpu_offload_weight(after_ngl, &m.params.n_cpu_moe, meta.block_count)
        };
        let kv_per_tok = meta.kv_bytes_per_token();
        if kv_per_tok > 0 {
            let default_ctx = if is_strata {
                if meta.context_length > 0 {
                    meta.context_length
                } else {
                    65536
                }
            } else if meta.context_length > 0 {
                meta.context_length
            } else {
                8192
            };
            let ctx_tokens = script::ctx_label_tokens(&m.params.ctx)
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&v| v > 0)
                .unwrap_or(default_ctx);
            let parallel = m.params.parallel.trim().parse::<u64>().unwrap_or(1).max(1);
            let kv_unified = !is_strata && m.params.kv_unified.trim().eq_ignore_ascii_case("on");
            let kv_tag = if is_strata && m.params.kv.trim().is_empty() {
                model_store::strata_default_kv_tag(m)
            } else {
                m.params.kv.trim()
            };
            let kv_tokens = effective_kv_vram_tokens(is_strata, ctx_tokens, &m.params.kv_resident);
            let comp_sz = if cpu_only {
                mm_sz
            } else {
                mm_sz.saturating_add(mtp_sz)
            };
            let (_, _, tot_b) = script::estimate_vram_usage(
                gpu_w.saturating_add(comp_sz),
                if cpu_only || (!is_strata && m.params.no_kv_offload) {
                    0
                } else {
                    kv_per_tok
                },
                kv_tokens,
                kv_tag,
                parallel,
                kv_unified,
            );
            return Some(tot_b as f64 / (1024.0 * 1024.0 * 1024.0));
        }
    }
    let gpu_w = if !is_strata && m.params.ngl.trim() == "0" {
        0
    } else {
        gpu_w
    };
    let approx = gpu_w.saturating_add(mm_sz) as f64 * 1.15
        / (1024.0 * 1024.0 * 1024.0);
    Some(approx)
}

fn file_size_on_disk(raw: &str) -> u64 {
    let t = raw.trim();
    if t.is_empty() {
        return 0;
    }
    std::fs::metadata(t)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .unwrap_or(0)
}

fn strata_drift_known_shape(m: &LlamaModel, cfg_path: &Path) -> Option<String> {
    script::identify_strata_config(cfg_path)
        .filter(|si| si.cli_family.is_some())
        .map(|si| si.shape)
        .or_else(|| model_store::known_strata_shape(m))
}

/// 对比模型库参数与关联 `strata-*.json` 是否发生漂移（ctx / kv / kv-resident / drafting / parallel）。
pub(super) fn detect_strata_config_drift(
    m: &LlamaModel,
    cfg_path: &Path,
) -> Option<ModelHealthIssue> {
    let sp = script::load_strata_params_from_config(cfg_path)?;
    let mut diffs: Vec<&str> = Vec::new();
    let norm_ctx = |s: &str| {
        script::ctx_label_tokens(s).unwrap_or_else(|| s.trim().to_ascii_lowercase())
    };
    let ctx_trim = m.params.ctx.trim();
    let ctx_is_default = ctx_trim.is_empty()
        || ctx_trim == "0"
        || ctx_trim.eq_ignore_ascii_case("auto");
    if !ctx_is_default
        && !sp.context.trim().is_empty()
        && norm_ctx(ctx_trim) != norm_ctx(&sp.context)
    {
        diffs.push("ctx");
    }
    let norm_strata_kv = |s: &str| match s.trim().to_ascii_lowercase().as_str() {
        "f16" => "fp16".to_string(),
        "f8_e4m3" | "e4m3" => "fp8".to_string(),
        "q8_0" | "k8v8" | "q8" => "int8".to_string(),
        "k4v4" | "int4" | "q4" => "q4_0".to_string(),
        other => other.to_string(),
    };
    if !m.params.kv.trim().is_empty()
        && !sp.kv.trim().is_empty()
        && norm_strata_kv(&m.params.kv) != norm_strata_kv(&sp.kv)
    {
        diffs.push("kv");
    }
    if !m.params.kv_resident.trim().is_empty()
        && !sp.kv_resident.trim().is_empty()
        && norm_ctx(&m.params.kv_resident) != norm_ctx(&sp.kv_resident)
    {
        diffs.push("kv-resident");
    }
    if !m.params.drafting.trim().is_empty()
        && !sp.drafting.trim().is_empty()
        && !m.params.drafting.trim().eq_ignore_ascii_case(sp.drafting.trim())
    {
        diffs.push("drafting");
    }
    if !m.params.parallel.trim().is_empty()
        && !sp.parallel.trim().is_empty()
        && m.params.parallel.trim() != sp.parallel.trim()
    {
        diffs.push("parallel");
    }
    if !m.params.reasoning.trim().is_empty()
        && !sp.thinking.trim().is_empty()
        && !m.params.reasoning.trim().eq_ignore_ascii_case(sp.thinking.trim())
    {
        diffs.push("thinking");
    }
    let known_shape = strata_drift_known_shape(m, cfg_path);
    let (norm_m_eff, norm_sp_eff) = match known_shape.as_deref() {
        Some(shape) => (
            model_store::normalize_effort_for_strata_shape(&m.params.reasoning_effort, shape)
                .unwrap_or_default(),
            model_store::normalize_effort_for_strata_shape(&sp.effort, shape)
                .unwrap_or_default(),
        ),
        None => (
            script::normalize_strata_effort_union(&m.params.reasoning_effort),
            script::normalize_strata_effort_union(&sp.effort),
        ),
    };
    if !norm_m_eff.is_empty() && !norm_sp_eff.is_empty() && norm_m_eff != norm_sp_eff {
        diffs.push("effort");
    }
    if diffs.is_empty() {
        return None;
    }
    let fname = cfg_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("strata.json");
    Some(ModelHealthIssue {
        model_name: m.name.clone(),
        kind: ModelHealthKind::StrataConfigDrift,
        summary: crate::tf!(
            "与关联配置 {} 参数不一致（{}），修复将以模型库参数写回 JSON",
            fname,
            diffs.join(" / ")
        ),
        auto_fixable: true,
    })
}

/// 扫描模型库所有条目的常见配置/文件/显存/端口异常，返回问题清单。
pub fn audit_models(
    models: &[LlamaModel],
    scripts: &[ModelScript],
    total_vram_gb: Option<f64>,
    reserved_ports: &[String],
    strata_bin: &str,
) -> Vec<ModelHealthIssue> {
    let mut issues = Vec::new();
    let mut port_owners: BTreeMap<u16, Vec<String>> = BTreeMap::new();
    let mut reserved_set: HashSet<u16> = HashSet::new();
    let parse_norm_port = |raw: &str| -> Option<u16> {
        script::normalize_port_token(raw)
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
    };
    for s in scripts {
        if let Some(p) = parse_norm_port(&s.port) {
            reserved_set.insert(p);
        }
        if let Some(p) = parse_norm_port(&script::configured_port(s)) {
            reserved_set.insert(p);
        }
        if let Some(ov) = script::port_override_for(&script::script_key(s)) {
            if let Some(p) = parse_norm_port(&ov) {
                reserved_set.insert(p);
            }
        }
    }
    for rp in reserved_ports {
        if let Some(p) = parse_norm_port(rp) {
            reserved_set.insert(p);
        }
    }

    for m in models {
        let mpath = Path::new(m.path.trim());
        let model_exists = !m.path.trim().is_empty() && mpath.is_file();
        if !model_exists {
            issues.push(ModelHealthIssue {
                model_name: m.name.clone(),
                kind: ModelHealthKind::MissingModelFile,
                summary: i18n::t("主模型文件不存在或路径失效，需在详情页重新定位").to_string(),
                auto_fixable: false,
            });
        } else if let Some(st) = script::resolve_model_shards(
            &m.path,
            &m.shard_overrides,
            if script::resolve_engine(m) == "strata" {
                ""
            } else {
                &m.params.shard
            },
            &script::global_model_dirs(),
        ) {
            let shard_covered = st.missing.len() == 1 && model_has_external_shard(m);
            if !st.missing.is_empty() && !shard_covered {
                issues.push(ModelHealthIssue {
                    model_name: m.name.clone(),
                    kind: ModelHealthKind::MissingModelFile,
                    summary: crate::tf!(
                        "分片模型不完整（{}/{}），缺少：{}",
                        st.present,
                        st.total,
                        format_missing_shards(&st.missing)
                    ),
                    auto_fixable: !st.broken_manual.is_empty(),
                });
            }
        }
        if script::is_strata_file(&m.path) && m.engine.trim().eq_ignore_ascii_case("llama") {
            issues.push(ModelHealthIssue {
                model_name: m.name.clone(),
                kind: ModelHealthKind::StrataEngineMismatch,
                summary: i18n::t(".strata 专有模型被误设为 llama 引擎，需改回 Strata").to_string(),
                auto_fixable: true,
            });
        }
        let eng = script::resolve_engine(m);
        let extra_sets_ngl = m.params.extra.split_whitespace().any(|t| {
            let low = t.to_ascii_lowercase();
            low == "-ngl"
                || low == "--gpu-layers"
                || low.starts_with("-ngl=")
                || low.starts_with("--gpu-layers=")
        });
        if eng == "llama"
            && total_vram_gb.is_some_and(|v| v.is_finite() && v > 0.0)
            && (m.params.ngl.trim().is_empty() || m.params.ngl.trim() == "0")
            && !extra_sets_ngl
        {
            issues.push(ModelHealthIssue {
                model_name: m.name.clone(),
                kind: ModelHealthKind::EmptyNgl,
                summary: i18n::t("llama.cpp 未设 -ngl，启动时可能退回纯 CPU 导致极慢").to_string(),
                auto_fixable: true,
            });
        }

        let mut broken_comps: Vec<&str> = Vec::new();
        if !m.mmproj.trim().is_empty()
            && !m.params.vision.trim().eq_ignore_ascii_case("off")
            && !Path::new(m.mmproj.trim()).is_file()
        {
            broken_comps.push("mmproj");
        }
        if eng != "strata" && !m.params.shard.trim().is_empty() && !Path::new(m.params.shard.trim()).is_file() {
            broken_comps.push("--shard");
        }
        if eng != "strata"
            && !m.params.cache_disk.trim().is_empty()
            && !Path::new(m.params.cache_disk.trim()).is_dir()
        {
            broken_comps.push("--cache-disk");
        }
        if eng == "strata" && !m.params.ple_gguf.trim().is_empty() && !Path::new(m.params.ple_gguf.trim()).is_file() {
            broken_comps.push("PLE");
        }
        if eng == "strata" && !m.params.ngram.trim().is_empty() && !Path::new(m.params.ngram.trim()).is_file() {
            broken_comps.push("N-gram");
        }
        if eng == "strata" {
            let mtp_cur = m.params.mtp.trim();
            if !mtp_cur.is_empty()
                && !matches!(mtp_cur.to_ascii_lowercase().as_str(), "on" | "off" | "auto")
            {
                broken_comps.push("MTP");
            }
        }
        if !broken_comps.is_empty() {
            issues.push(ModelHealthIssue {
                model_name: m.name.clone(),
                kind: ModelHealthKind::MissingCompanion,
                summary: crate::tf!("伴随文件缺失或路径失效（{}）", broken_comps.join(" / ")),
                auto_fixable: true,
            });
        }

        if model_exists {
            if let (Some(tot_gb), Some(est_gb)) = (total_vram_gb, estimate_vram_for_audit(m)) {
                if tot_gb.is_finite() && tot_gb > 0.0 && est_gb.is_finite() && est_gb > tot_gb * 0.95 {
                    let already_mitigated = if eng == "llama" {
                        m.params.fit.trim().eq_ignore_ascii_case("on")
                    } else {
                        strata_vram_already_mitigated(m)
                    };
                    if !already_mitigated {
                        issues.push(ModelHealthIssue {
                            model_name: m.name.clone(),
                            kind: ModelHealthKind::VramOverflow,
                            summary: crate::tf!(
                                "预计显存 {} GB 超出本机 {} GB，建议省显存/降上下文/开自适应",
                                format!("{:.1}", est_gb),
                                format!("{:.1}", tot_gb)
                            ),
                            auto_fixable: true,
                        });
                    }
                }
            }
        }

        if eng == "strata" && model_exists {
            if let Some(cfg_path) = script::find_installed_strata_config_for_model(&m.path, strata_bin) {
                if let Some(iss) = detect_strata_config_drift(m, &cfg_path) {
                    issues.push(iss);
                }
            }
        }

        if let Some(p) = effective_model_port_num(m) {
            port_owners.entry(p).or_default().push(m.name.clone());
        }
    }

    for (port, owners) in port_owners {
        let conflict_script = reserved_set.contains(&port);
        if owners.len() > 1 || conflict_script {
            let start_idx = if conflict_script { 0 } else { 1 };
            for name in owners.into_iter().skip(start_idx) {
                let reason = if conflict_script {
                    crate::tf!("端口 :{} 与已导入脚本或局域网端口冲突", port)
                } else {
                    crate::tf!("端口 :{} 与模型库内其它模型重复", port)
                };
                issues.push(ModelHealthIssue {
                    model_name: name,
                    kind: ModelHealthKind::PortConflict,
                    summary: reason,
                    auto_fixable: true,
                });
            }
        }
    }

    issues
}

/// 收集当前全部已被占用的端口集合（用于给冲突条目分配不撞车的新端口）。
pub fn collect_used_ports(
    models: &[LlamaModel],
    scripts: &[ModelScript],
    reserved_ports: &[String],
) -> HashSet<String> {
    let mut used = HashSet::new();
    let mut insert_port = |raw: &str| {
        let norm = script::normalize_port_token(raw);
        if let Ok(p) = norm.parse::<u16>() {
            if p > 0 {
                used.insert(p.to_string());
                return;
            }
        }
        let t = raw.trim();
        if !t.is_empty() {
            used.insert(t.to_string());
        }
    };
    for s in scripts {
        insert_port(&s.port);
        insert_port(&script::configured_port(s));
        if let Some(ov) = script::port_override_for(&script::script_key(s)) {
            insert_port(&ov);
        }
    }
    for rp in reserved_ports {
        insert_port(rp);
    }
    for m in models {
        if let Some(p) = effective_model_port_num(m) {
            insert_port(&p.to_string());
        }
        if let Some(ov) = script::port_override_for(&format!("m:{}", m.name)) {
            insert_port(&ov);
        }
    }
    used
}

/// 对单条可自动修复的问题执行原地修复；返回是否实际改动了模型数据。
pub fn auto_fix_model_issue(
    models: &mut [LlamaModel],
    active_names: &HashSet<String>,
    used_ports: &mut HashSet<String>,
    issue: &ModelHealthIssue,
    strata_bin: &str,
) -> bool {
    let Some(m) = models.iter_mut().find(|x| x.name == issue.model_name) else {
        return false;
    };
    let mut changed = false;
    match issue.kind {
        ModelHealthKind::MissingModelFile => {
            if !issue.auto_fixable || m.shard_overrides.is_empty() {
                return false;
            }
            let prev_len = m.shard_overrides.len();
            m.shard_overrides.retain(|idx, path| {
                let p = path.trim();
                let ok = *idx >= 2 && !p.is_empty() && Path::new(p).is_file();
                if !ok && !p.is_empty() {
                    invalidate_file_exists_cache(p);
                }
                ok
            });
            if m.shard_overrides.len() < prev_len {
                invalidate_model_file_status_cache(&m.path);
                invalidate_resolved_shards_cache(&m.path);
                changed = true;
            }
        }
        ModelHealthKind::StrataEngineMismatch => {
            if !active_names.contains(&m.name)
                && script::is_strata_file(&m.path)
                && m.engine.trim().eq_ignore_ascii_case("llama")
            {
                m.engine = "strata".to_string();
                if let Some(saved) = m.strata_profile.clone() {
                    if !saved.port.trim().is_empty() {
                        let norm_p = script::normalize_port_token(&saved.port);
                        if !norm_p.is_empty() {
                            used_ports.insert(norm_p);
                        }
                        m.port = saved.port;
                    }
                    if saved.params != model_store::ModelParams::default() {
                        m.params = saved.params;
                    }
                } else if !m.params.shard.is_empty() {
                    m.params.shard.clear();
                }
                changed = true;
            }
        }
        ModelHealthKind::EmptyNgl => {
            if script::resolve_engine(m) == "llama"
                && (m.params.ngl.trim().is_empty() || m.params.ngl.trim() == "0")
            {
                m.params.ngl = "99".to_string();
                changed = true;
            }
        }
        ModelHealthKind::MissingCompanion => {
            let (l, c, cl) = rescan_model_companions(m);
            if l > 0 || c > 0 || cl > 0 {
                changed = true;
            }
            if script::resolve_engine(m) == "strata" {
                let mtp_cur = m.params.mtp.trim();
                if !mtp_cur.is_empty()
                    && !matches!(mtp_cur.to_ascii_lowercase().as_str(), "on" | "off" | "auto")
                {
                    m.params.mtp.clear();
                    changed = true;
                }
            } else if !m.params.cache_disk.trim().is_empty()
                && !Path::new(m.params.cache_disk.trim()).is_dir()
            {
                invalidate_file_exists_cache(&m.params.cache_disk);
                m.params.cache_disk.clear();
                changed = true;
            }
        }
        ModelHealthKind::PortConflict => {
            if !active_names.contains(&m.name) {
                let is_s = script::resolve_engine(m) == "strata";
                let mut p = if is_s { 8192u16 } else { 8092u16 };
                while p < u16::MAX && used_ports.contains(&p.to_string()) {
                    p += 1;
                }
                let ps = p.to_string();
                if !used_ports.contains(&ps) {
                    used_ports.insert(ps.clone());
                    if m.port != ps {
                        m.port = ps;
                        changed = true;
                    }
                }
            }
        }
        ModelHealthKind::VramOverflow => {
            let is_s = script::resolve_engine(m) == "strata";
            if !m.mmproj.trim().is_empty()
                && !m.params.vision.trim().eq_ignore_ascii_case("cpu")
                && !m.params.vision.trim().eq_ignore_ascii_case("off")
            {
                m.params.vision = "cpu".to_string();
                changed = true;
            }
            if is_s {
                let kv_low = m.params.kv.trim().to_ascii_lowercase();
                if !matches!(kv_low.as_str(), "q4_0" | "q4_1" | "int4" | "k4v4") {
                    m.params.kv = "q4_0".to_string();
                    changed = true;
                }
                if strata_supports_kv_offload(m)
                    && (m.params.kv_offload.trim().is_empty()
                        || m.params.kv_offload.trim().eq_ignore_ascii_case("off"))
                {
                    m.params.kv_offload = "auto".to_string();
                    changed = true;
                }
            } else {
                if !m.params.fit.trim().eq_ignore_ascii_case("on") {
                    m.params.fit = "on".to_string();
                    changed = true;
                }
                if !m.params.kv.trim().eq_ignore_ascii_case("q4_0") {
                    m.params.kv = "q4_0".to_string();
                    changed = true;
                }
                let fa_low = m.params.fa.trim().to_ascii_lowercase();
                if matches!(fa_low.as_str(), "" | "off" | "0" | "false") {
                    m.params.fa = "on".to_string();
                    changed = true;
                }
            }
            let parsed_ctx = script::ctx_label_tokens(&m.params.ctx)
                .and_then(|s| s.parse::<u64>().ok());
            if parsed_ctx.is_some_and(|toks| toks > 65536)
                || (is_s && !parsed_ctx.is_some_and(|toks| toks > 0 && toks <= 65536))
            {
                m.params.ctx = if is_s {
                    "64k".to_string()
                } else {
                    "65536".to_string()
                };
                changed = true;
            }
        }
        ModelHealthKind::StrataConfigDrift => {
            if !active_names.contains(&m.name) {
                if let Some(cfg_path) =
                    script::find_installed_strata_config_for_model(&m.path, strata_bin)
                {
                    let mut sp = script::load_strata_params_from_config(&cfg_path)
                        .unwrap_or_else(|| script::model_params_to_strata_params(&m.params));
                    let ctx_trim = m.params.ctx.trim();
                    if !ctx_trim.is_empty()
                        && ctx_trim != "0"
                        && !ctx_trim.eq_ignore_ascii_case("auto")
                    {
                        sp.context = ctx_trim.to_string();
                    }
                    if !m.params.kv.trim().is_empty() {
                        sp.kv = m.params.kv.trim().to_string();
                    }
                    if !m.params.kv_resident.trim().is_empty() {
                        sp.kv_resident = m.params.kv_resident.trim().to_string();
                    }
                    if !m.params.drafting.trim().is_empty() {
                        sp.drafting = m.params.drafting.trim().to_string();
                    }
                    if !m.params.parallel.trim().is_empty() {
                        sp.parallel = m.params.parallel.trim().to_string();
                    }
                    if !m.params.reasoning.trim().is_empty() {
                        sp.thinking = m.params.reasoning.trim().to_string();
                    }
                    let known_shape = strata_drift_known_shape(m, &cfg_path);
                    let eff = match known_shape.as_deref() {
                        Some(shape) => model_store::normalize_effort_for_strata_shape(
                            &m.params.reasoning_effort,
                            shape,
                        )
                        .unwrap_or_default(),
                        None => script::normalize_strata_effort_union(&m.params.reasoning_effort),
                    };
                    if !eff.is_empty() {
                        sp.effort = eff;
                    }
                    if script::save_strata_params_to_config(&cfg_path, &sp).is_ok() {
                        invalidate_strata_cfg_companions_cache(&cfg_path);
                        invalidate_matched_strata_cfg_cache();
                        changed = true;
                    }
                }
            }
        }
    }
    if changed && (m.llama_profile.is_some() || m.strata_profile.is_some()) {
        m.sync_active_profile();
    }
    changed
}

#[cfg(test)]
mod health_tests {
    use super::*;

    #[test]
    fn test_strata_vram_already_mitigated_and_cpu_only_audit_vram() {
        let mut q4 = LlamaModel {
            name: "Qwen4-35B".into(),
            path: "/tmp/nonexistent-qwen4.gguf".into(),
            engine: "strata".into(),
            arch: "qwen4".into(),
            ..Default::default()
        };
        assert!(!strata_vram_already_mitigated(&q4));
        q4.params.kv = "q4_0".into();
        // ctx = "0" / "auto" 在 Strata 中代表模型默认上下文（128k/256k），不算已缓解
        q4.params.ctx = "0".into();
        assert!(!strata_vram_already_mitigated(&q4));
        q4.params.ctx = "auto".into();
        assert!(!strata_vram_already_mitigated(&q4));

        // 自动修复应将 auto/0 的 ctx 降到 64k，使再次体检时不再反复报 VramOverflow
        let mut models = vec![q4.clone()];
        let issue = ModelHealthIssue {
            model_name: q4.name.clone(),
            kind: ModelHealthKind::VramOverflow,
            summary: String::new(),
            auto_fixable: true,
        };
        let mut used_ports = HashSet::new();
        assert!(auto_fix_model_issue(
            &mut models,
            &HashSet::new(),
            &mut used_ports,
            &issue,
            "",
        ));
        assert_eq!(models[0].params.ctx, "64k");
        assert!(strata_vram_already_mitigated(&models[0]));

        q4.params.ctx = "64k".into();
        assert!(strata_vram_already_mitigated(&q4));

        let cpu_llama = LlamaModel {
            name: "CPU-Only".into(),
            path: "/tmp/nonexistent-cpu.gguf".into(),
            engine: "llama".into(),
            file_size: 20 * 1024 * 1024 * 1024,
            params: model_store::ModelParams {
                ngl: "0".into(),
                spec_type: "draft-mtp".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(estimate_vram_for_audit(&cpu_llama), Some(0.0));
    }

    #[test]
    fn test_audit_and_collect_used_ports_normalize_zero_padded_ports() {
        let model = LlamaModel {
            name: "M1".into(),
            path: "/tmp/nonexistent-m1.gguf".into(),
            port: " 08092 ".into(),
            ..Default::default()
        };
        let reserved = vec!["08092".to_string()];
        let issues = audit_models(std::slice::from_ref(&model), &[], None, &reserved, "");
        assert!(issues
            .iter()
            .any(|i| i.model_name == "M1" && i.kind == ModelHealthKind::PortConflict));

        let used = collect_used_ports(&[model], &[], &[" 08093 ".to_string()]);
        assert!(used.contains("8092"));
        assert!(used.contains("8093"));
    }

    #[test]
    fn test_detect_strata_config_drift_kv_aliases() {
        let tmp = std::env::temp_dir().join(format!(
            "ai-launcher-health-drift-{}.json",
            std::process::id()
        ));
        let cfg = r#"{
  "model_name": "drift-test",
  "args": ["--model", "m.strata", "--kv", "int8", "--max-context", "65536"],
  "user_args": []
}
"#;
        std::fs::write(&tmp, cfg).unwrap();

        let mut m = LlamaModel {
            name: "DriftModel".into(),
            path: "/tmp/m.strata".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        m.params.ctx = "64k".into();
        m.params.kv = "k8v8".into();
        assert!(
            detect_strata_config_drift(&m, &tmp).is_none(),
            "k8v8 与 int8 语义等价，不应误报配置漂移"
        );

        m.params.ctx = "auto".into();
        assert!(
            detect_strata_config_drift(&m, &tmp).is_none(),
            "ctx=auto/0 表示跟随配置默认，不应误报 ctx 漂移"
        );
        m.params.ctx = "0".into();
        assert!(detect_strata_config_drift(&m, &tmp).is_none());

        m.params.ctx = "64k".into();
        m.params.kv = "q4_0".into();
        let iss = detect_strata_config_drift(&m, &tmp).expect("q4_0 与 int8 应检出配置漂移");
        assert_eq!(iss.kind, ModelHealthKind::StrataConfigDrift);
        assert!(iss.summary.contains("kv"));

        // StrataConfigDrift 自动修复不得清空模型库留空的已调优 JSON 字段
        let drift_cfg = std::env::temp_dir().join(format!(
            "ai-launcher-health-drift-preserve-{}.json",
            std::process::id()
        ));
        std::fs::write(
            &drift_cfg,
            r#"{
  "model_name": "preserve-test",
  "lazy_load": true,
  "idle_unload_s": 600,
  "gpu": 0,
  "args": ["--model", "m.strata", "--kv", "int8", "--max-context", "65536", "--kv-resident", "16384"],
  "user_args": []
}"#,
        )
        .unwrap();
        let mut sp = script::load_strata_params_from_config(&drift_cfg).unwrap();
        sp.context = "128k".into();
        script::save_strata_params_to_config(&drift_cfg, &sp).unwrap();
        let after = script::load_strata_params_from_config(&drift_cfg).unwrap();
        assert!(after.lazy_load);
        assert_eq!(after.idle_unload, "10");
        assert_eq!(after.kv_resident, "16384");
        assert_eq!(after.gpu, "0");
        let _ = std::fs::remove_file(&drift_cfg);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_auto_fix_missing_model_file_clears_broken_manual_shard_overrides() {
        let mut m = LlamaModel {
            name: "ShardedModel".into(),
            path: "/tmp/nonexistent-00001-of-00002.gguf".into(),
            engine: "llama".into(),
            ..Default::default()
        };
        m.shard_overrides
            .insert(2, "/tmp/definitely-missing-shard-00002-of-00002.gguf".into());
        let mut models = vec![m];
        let active = HashSet::new();
        let mut used = HashSet::new();
        let issue = ModelHealthIssue {
            model_name: "ShardedModel".into(),
            kind: ModelHealthKind::MissingModelFile,
            summary: "broken shard".into(),
            auto_fixable: true,
        };
        assert!(auto_fix_model_issue(&mut models, &active, &mut used, &issue, ""));
        assert!(models[0].shard_overrides.is_empty());

        // int4 / k4v4 应被视为已缓解的 4-bit KV，且与配置 JSON 中的 q4_0 语义等价不误报漂移
        let mut s_int4 = LlamaModel {
            name: "StrataInt4".into(),
            path: "/tmp/nonexistent-qwen4.gguf".into(),
            engine: "strata".into(),
            arch: "qwen4".into(),
            ..Default::default()
        };
        s_int4.params.kv = "int4".into();
        s_int4.params.ctx = "64k".into();
        assert!(strata_vram_already_mitigated(&s_int4));
        s_int4.params.kv = "k4v4".into();
        assert!(strata_vram_already_mitigated(&s_int4));

        // 回归：Strata --mtp 仅接受 on/off，路径或无效关键词均应检出并可一键修复，on/off 不误报
        let mut s_mtp = LlamaModel {
            name: "StrataMtp".into(),
            path: "/tmp/nonexistent-qwen4.gguf".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        s_mtp.params.mtp = "/tmp/definitely-missing-mtp-rt-blk40".into();
        let issues_bad = audit_models(std::slice::from_ref(&s_mtp), &[], None, &[], "");
        let mtp_iss = issues_bad
            .iter()
            .find(|i| i.kind == ModelHealthKind::MissingCompanion && i.summary.contains("MTP"))
            .expect("非法 MTP 值应报伴随异常")
            .clone();
        let mut mtp_models = vec![s_mtp.clone()];
        assert!(auto_fix_model_issue(&mut mtp_models, &active, &mut used, &mtp_iss, ""));
        assert!(mtp_models[0].params.mtp.is_empty(), "一键修复应清空非法 MTP 值");
        s_mtp.params.mtp = "on".into();
        let issues_ok = audit_models(std::slice::from_ref(&s_mtp), &[], None, &[], "");
        assert!(!issues_ok
            .iter()
            .any(|i| i.kind == ModelHealthKind::MissingCompanion));

        // 回归：Strata --mtp=auto 同样合法，审计不误报且一键修复不会误清空
        let mut s_mtp_auto = LlamaModel {
            name: "StrataMtpAuto".into(),
            path: "/tmp/nonexistent-qwen4.gguf".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        s_mtp_auto.params.mtp = "auto".into();
        s_mtp_auto.params.ple_gguf = "/tmp/definitely-missing-ple.gguf".into();
        let issues_auto = audit_models(std::slice::from_ref(&s_mtp_auto), &[], None, &[], "");
        let auto_iss = issues_auto
            .iter()
            .find(|i| i.kind == ModelHealthKind::MissingCompanion)
            .expect("缺少 ple_gguf 应报伴随缺失")
            .clone();
        assert!(
            !auto_iss.summary.contains("MTP"),
            "mtp=auto 不应被误报为非法 MTP: {}",
            auto_iss.summary
        );
        let mut auto_models = vec![s_mtp_auto];
        assert!(auto_fix_model_issue(&mut auto_models, &active, &mut used, &auto_iss, ""));
        assert_eq!(auto_models[0].params.mtp, "auto", "一键修复必须保留合法的 mtp=auto");

        // Round 6 回归：llama --cache-disk 指向不存在目录时检出 MissingCompanion 且自动修复会清空
        let mut l_cd = LlamaModel {
            name: "LlamaCacheDisk".into(),
            path: "/tmp/nonexistent-llama.gguf".into(),
            engine: "llama".into(),
            ..Default::default()
        };
        l_cd.params.cache_disk = "/tmp/definitely-missing-cache-disk-dir".into();
        let cd_issues = audit_models(std::slice::from_ref(&l_cd), &[], None, &[], "");
        let cd_iss = cd_issues
            .iter()
            .find(|i| i.kind == ModelHealthKind::MissingCompanion && i.summary.contains("--cache-disk"))
            .expect("失效 --cache-disk 目录应报伴随失效")
            .clone();
        let mut cd_models = vec![l_cd];
        assert!(auto_fix_model_issue(&mut cd_models, &active, &mut used, &cd_iss, ""));
        assert!(cd_models[0].params.cache_disk.is_empty());

        // Strata thinking/effort 配置漂移检测
        let tmp_te = std::env::temp_dir().join(format!(
            "ai-launcher-health-drift-te-{}.json",
            std::process::id()
        ));
        std::fs::write(
            &tmp_te,
            r#"{"model_name":"te","thinking":"on","effort":"high","args":["--model","m.strata"]}"#, 
        )
        .unwrap();
        let mut te_m = LlamaModel {
            name: "DriftTE".into(),
            path: "/tmp/m.strata".into(),
            engine: "strata".into(),
            ..Default::default()
        };
        te_m.params.reasoning = "on".into();
        // 未知 shape 时保留 effort 并集：high 与 medium 不可混同（避免 Glimmer/DSV41 误判）
        te_m.params.reasoning_effort = "medium".into();
        let unk_iss = detect_strata_config_drift(&te_m, &tmp_te)
            .expect("未知 shape 下 medium/high 应视为 effort 漂移");
        assert!(unk_iss.summary.contains("effort"));
        // 已知不设 medium 档位的 shape（如 hy4）下，medium 规范化为 high，不应误报漂移
        te_m.arch = "hy4".into();
        assert!(detect_strata_config_drift(&te_m, &tmp_te).is_none());
        te_m.arch.clear();
        te_m.params.reasoning = "off".into();
        te_m.params.reasoning_effort = "low".into();
        let te_iss = detect_strata_config_drift(&te_m, &tmp_te).expect("应检出 thinking/effort 漂移");
        assert!(te_iss.summary.contains("thinking") && te_iss.summary.contains("effort"));
        let _ = std::fs::remove_file(&tmp_te);

        // extra 中已显式设置 -ngl / --gpu-layers 时不应误报 EmptyNgl
        let mut ngl_extra_m = LlamaModel {
            name: "ExtraNgl".into(),
            path: "/tmp/m.gguf".into(),
            engine: "llama".into(),
            ..Default::default()
        };
        ngl_extra_m.params.extra = "--gpu-layers 99".into();
        let ngl_issues = audit_models(&[ngl_extra_m], &[], Some(24.0), &[], "");
        assert!(
            !ngl_issues.iter().any(|i| i.kind == ModelHealthKind::EmptyNgl),
            "extra 已传 --gpu-layers 时不应误报 EmptyNgl: {ngl_issues:?}"
        );
    }
}
