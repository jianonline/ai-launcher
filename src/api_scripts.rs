//! Tauri v2 前端用的脚本管理接口：导入、单删/批删、改名、详情、端口/分类/备注、
//! Strata JSON 关联、复制文本所需的命令拼装、系统默认编辑器打开、脚本转模型库。
//! 全部解析/写回复用 `script` 模块既有后端函数；本模块只做编排、校验与运行态保护。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::script::{self, ModelScript, ScriptKind};

// ---------------------------------------------------------------- 通用辅助

struct ScriptState {
    s: ModelScript,
    running: bool,
    loading: bool,
}

/// 扫描脚本并标注运行态（v2 无 launching 集合，置空即可）。
fn scan_all() -> Vec<ScriptState> {
    let scripts = script::scan_scripts();
    let procs: std::sync::Arc<str> = crate::system::all_processes().into();
    let launching: HashSet<String> = HashSet::new();
    scripts
        .into_iter()
        .map(|s| {
            let (running, loading) = script::run_state(&s, &procs, &launching);
            ScriptState { s, running, loading }
        })
        .collect()
}

fn find_script(path: &str) -> Result<ScriptState, String> {
    scan_all()
        .into_iter()
        .find(|x| x.s.path.to_string_lossy() == path)
        .ok_or_else(|| format!("脚本不在扫描结果中：{path}"))
}

fn assert_not_active(st: &ScriptState, action: &str) -> Result<(), String> {
    if st.running || st.loading {
        return Err(format!("模型在运行，先停止再{action}"));
    }
    Ok(())
}

fn validate_port(port: &str) -> Result<u16, String> {
    port.trim()
        .parse::<u16>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| "端口号必须是 1~65535 的整数".to_string())
}

fn validate_import_source(src: &Path) -> Result<(), String> {
    if !src.is_file() {
        return Err(format!("文件不存在：{}", src.display()));
    }
    let ext_ok = src
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["bat", "cmd", "sh", "json"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    if !ext_ok {
        return Err("仅支持导入 .bat / .cmd / .sh 启动脚本或 .json Strata 配置".to_string());
    }
    Ok(())
}

/// 删除脚本后，仅当该端口不被任何仍在运行/加载中的脚本占用时才清掉运行时 API Key。
/// （旧版还检查模型库运行态；v2 独立后端拿不到模型运行态，这里保守起见只查脚本，
///  最坏情况是少清一个缓存键，不会误删活跃密钥。）
fn clear_port_api_key_if_unused(port: &str) {
    let p = script::normalize_port_token(port);
    if p.is_empty() {
        return;
    }
    let used = scan_all().iter().any(|x| {
        if !(x.running || x.loading) {
            return false;
        }
        let key = script::script_key(&x.s);
        let eff = script::port_override_for(&key).unwrap_or_else(|| x.s.port.clone());
        script::normalize_port_token(&x.s.port) == p || script::normalize_port_token(&eff) == p
    });
    if !used {
        script::clear_port_api_key(&p);
    }
}

// ---------------------------------------------------------------- 序列化结构

/// 导入/改分类等会改变脚本路径的操作结果。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptMutationResult {
    pub path: String,
    pub message: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDeleteResult {
    pub message: String,
    pub deleted: usize,
    pub skipped: usize,
    pub failed: usize,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDetail {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub port: String,
    pub running: bool,
    pub loading: bool,
    pub strata_tag: String,
    pub note: String,
    pub launch_command: String,
    pub api_url: String,
    pub strata_config: Option<String>,
    pub model_files: Vec<String>,
}

// ---------------------------------------------------------------- 1) 导入脚本

/// 弹出系统文件选择框并导入（复制）到 `scripts/<分类>/`。
pub fn import_script() -> Result<ScriptMutationResult, String> {
    let Some(src) = crate::ui::helpers::pick_sh_file() else {
        return Err("没有选择文件（或读取到的路径无效）".to_string());
    };
    import_script_from(&src)
}

/// 按给定路径导入（前端带路径调用时用）。
pub fn import_script_from(src: &Path) -> Result<ScriptMutationResult, String> {
    validate_import_source(src)?;
    let (dst, msg) = import_script_core(src)?;
    Ok(ScriptMutationResult {
        path: dst.to_string_lossy().into_owned(),
        message: msg,
    })
}

/// 复用旧版 `bg_results::import_script_file` 的完整算法（编号分配 / 重名避让 /
/// 原子写 / 路径绝对化），仅把 `self.scripts` 换成一次重新扫描。
fn import_script_core(src: &Path) -> Result<(PathBuf, String), String> {
    let Some(orig_name) = src.file_name().and_then(|n| n.to_str()) else {
        return Err("没有选择文件（或读取到的路径无效）".to_string());
    };
    let kind = script::read_meta(src, "@kind")
        .as_deref()
        .map(ScriptKind::from_str)
        .or_else(|| {
            script::read_script_text(src).and_then(|c| script::detect_kind_from_content(&c))
        })
        .or_else(|| script::detect_kind_from_path(src))
        .unwrap_or(ScriptKind::Llama);
    let root = script::scripts_dir();
    let dir = root.join(script::kind_dir(kind));
    let has_num_prefix = orig_name.len() >= 3
        && orig_name.as_bytes()[0].is_ascii_digit()
        && orig_name.as_bytes()[1].is_ascii_digit()
        && orig_name.as_bytes()[2] == b'-';
    let mut target_name = if has_num_prefix {
        orig_name.to_string()
    } else {
        let used: HashSet<u32> = script::scan_scripts()
            .iter()
            .filter(|s| s.kind == kind)
            .filter_map(|s| s.num.parse::<u32>().ok())
            .collect();
        let next = (1u32..=99).find(|n| !used.contains(n)).unwrap_or(99);
        format!("{:02}-{}", next, orig_name)
    };
    let mut dst = dir.join(&target_name);
    let same_file = match (std::fs::canonicalize(src), std::fs::canonicalize(&dst)) {
        (Ok(a), Ok(b)) => a == b,
        _ => src == dst,
    };
    if same_file {
        return Ok((
            dst,
            "该脚本已在脚本目录中，无需重复导入".to_string(),
        ));
    }
    if dst.exists() {
        let stem = Path::new(&target_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("script");
        let ext = Path::new(&target_name)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        for n in 2usize..=999 {
            let cand = if ext.is_empty() {
                format!("{}-{}", stem, n)
            } else {
                format!("{}-{}.{}", stem, n, ext)
            };
            let p = dir.join(&cand);
            if !p.exists() {
                target_name = cand;
                dst = p;
                break;
            }
        }
        if dst.exists() {
            return Err(format!(
                "导入失败：目标目录 {} 中同名脚本过多（已达 999 份上限）",
                dir.display()
            ));
        }
    }
    let copied = std::fs::create_dir_all(&dir).and_then(|_| {
        let raw_bytes = std::fs::read(src)?;
        if let (Ok(text), Some(src_dir)) = (std::str::from_utf8(&raw_bytes), src.parent()) {
            // 原子写；写失败时目标文件保持原样（不存在则无残留）
            let fixed = script::absolutize_imported_script_paths(text, src_dir);
            crate::config::atomic_write(&dst, fixed.as_bytes()).map(|_| fixed.len() as u64)
        } else {
            std::fs::copy(src, &dst)
        }
    });
    if let Err(e) = copied {
        return Err(format!("导入失败（目标目录 {}）：{}", dir.display(), e));
    }
    #[cfg(not(target_os = "windows"))]
    let _ = std::fs::set_permissions(
        &dst,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    );
    Ok((
        dst,
        format!("已导入 {}（{}）", target_name, dir.display()),
    ))
}

/// 按给定路径导入 Strata 运行配置 JSON：复用旧版 import_strata_json_config，
/// 生成 scripts/strata/ 下的包装启动脚本并保留全部参数（--pack / --ple-gguf / --mtp / vision 等）。
/// 已导入同一 JSON 时直接返回现有脚本，避免产生 02-/03- 重复副本。
pub fn import_strata_json(src: &Path) -> Result<ScriptMutationResult, String> {
    if !src.is_file() {
        return Err(format!("文件不存在：{}", src.display()));
    }
    if !script::is_strata_json_config(src) {
        return Err("不是有效的 Strata 配置文件（缺少 args 参数数组）".to_string());
    }
    let scripts = script::scan_scripts();
    if let Some(existing) = script::find_existing_script_for_strata_json(&scripts, src) {
        return Ok(ScriptMutationResult {
            path: existing.path.to_string_lossy().into_owned(),
            message: format!("该 Strata 配置已导入为脚本 {}{} · {}，无需重复导入",
                script::no_prefix(existing.kind), existing.num, existing.name),
        });
    }
    let strata_hint = crate::config::Config::load().strata_path;
    let dst = script::import_strata_json_config(src, &scripts, &strata_hint)?;
    let fname = dst.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    Ok(ScriptMutationResult {
        path: dst.to_string_lossy().into_owned(),
        message: format!("已导入 Strata 配置：{fname}"),
    })
}

// ---------------------------------------------------------------- 2) 删除 / 批删

enum DeleteFail {
    Skip(String),
    Fail(String),
}

fn delete_script_one(path: &str) -> Result<(), DeleteFail> {
    let st = find_script(path).map_err(DeleteFail::Fail)?;
    // 运行保护：运行/加载中一律跳过（批删时不算失败，单独计数）
    if st.running || st.loading {
        return Err(DeleteFail::Skip("运行/加载中".to_string()));
    }
    let skey = script::script_key(&st.s);
    if let Err(e) = std::fs::remove_file(&st.s.path) {
        return Err(DeleteFail::Fail(format!("删除失败：{e}")));
    }
    // 文件已删：清理按路径 key 记录的运行态与端口覆盖 / 运行时 API Key
    let eff_port = script::port_override_for(&skey).unwrap_or_else(|| st.s.port.clone());
    script::clear_launch_pid(&skey);
    script::clear_launch_mark(&skey);
    script::clear_port_override(&skey);
    clear_port_api_key_if_unused(&st.s.port);
    if script::normalize_port_token(&eff_port) != script::normalize_port_token(&st.s.port) {
        clear_port_api_key_if_unused(&eff_port);
    }
    Ok(())
}

/// 单删 = 传一个路径；批删 = 传多个。运行/加载中的跳过并计数。
pub fn delete_scripts(paths: Vec<String>) -> Result<BatchDeleteResult, String> {
    if paths.is_empty() {
        return Err("没有选择要删除的脚本".to_string());
    }
    let mut deleted = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    let mut detail: Vec<String> = Vec::new();
    for p in &paths {
        match delete_script_one(p) {
            Ok(()) => deleted += 1,
            Err(DeleteFail::Skip(reason)) => {
                skipped += 1;
                detail.push(format!("{p}：{reason}，已跳过"));
            }
            Err(DeleteFail::Fail(reason)) => {
                failed += 1;
                detail.push(format!("{p}：{reason}"));
            }
        }
    }
    let mut message = format!("已删除 {deleted} 项，跳过 {skipped} 项运行/加载中，{failed} 项失败");
    if !detail.is_empty() {
        message.push_str("；");
        message.push_str(&detail.join("；"));
    }
    Ok(BatchDeleteResult { message, deleted, skipped, failed })
}

// ---------------------------------------------------------------- 3) 改名 / 端口 / 分类 / 备注

/// 改名 = 写 `@name` 元数据（文件路径不变，运行中的脚本拒绝改名）。
pub fn rename_script(path: &str, new_name: &str) -> Result<String, String> {
    let name = new_name.trim();
    if name.is_empty() {
        return Err("脚本名不能为空".to_string());
    }
    if name.chars().count() > 60 {
        return Err("脚本名过长（最多 60 个字符）".to_string());
    }
    let st = find_script(path)?;
    assert_not_active(&st, "改名")?;
    script::set_meta(&st.s.path, "@name", name).map_err(|e| format!("改名失败：{e}"))?;
    Ok(format!("已改名为「{name}」"))
}

/// 保存端口：改写 PORT= / @port / --port，Strata 脚本同步运行配置里的端口。
pub fn set_script_port(path: &str, port: &str) -> Result<String, String> {
    let st = find_script(path)?;
    let p = validate_port(port)?.to_string();
    let content = st.s.read_content();
    let new_content = script::update_port(&content, &p);
    st.s.write_content(&new_content).map_err(|e| format!("保存失败：{e}"))?;
    if st.s.kind == ScriptKind::Strata {
        if let Some(dir) = st.s.path.parent() {
            if let Some(cfg) = script::strata_run_config_path(&content, dir) {
                if let Err(e) = script::set_strata_config_port(&cfg, &p) {
                    return Ok(format!("端口已改为 {p}，运行配置端口同步失败：{e}"));
                }
            }
        }
    }
    Ok(format!("端口已改为 {p}，下次启动生效"))
}

/// 改分类：写 `@kind` 并把脚本挪进对应子目录；失败时回滚 `@kind` 标记。
pub fn set_script_kind(path: &str, kind: &str) -> Result<ScriptMutationResult, String> {
    let st = find_script(path)?;
    assert_not_active(&st, "改分类")?;
    let k = ScriptKind::from_str(kind);
    let old_key = script::script_key(&st.s);
    let orig_token = st.s.kind.meta_token();
    if k == st.s.kind {
        return Ok(ScriptMutationResult {
            path: old_key,
            message: "分类未变化".to_string(),
        });
    }
    match script::move_script_kind(&st.s.path, k) {
        Ok(new_path) => {
            // pid 与端口覆盖都按路径 key 索引，换目录后要跟着搬
            let new_key = new_path.to_string_lossy().into_owned();
            script::transfer_script_key(&old_key, &new_key);
            Ok(ScriptMutationResult {
                path: new_key,
                message: format!("已归到 {} 分类", k.label()),
            })
        }
        Err(e) => {
            // 失败回滚：@kind 可能已写盘，恢复原分类标记（尽力而为）
            let _ = script::set_meta(&st.s.path, "@kind", orig_token);
            Err(format!("改分类失败：{e}"))
        }
    }
}

/// 保存备注（写回 `# @note` / `rem @note`）。
pub fn set_script_note(path: &str, note: &str) -> Result<String, String> {
    let st = find_script(path)?;
    script::set_meta(&st.s.path, "@note", note.trim()).map_err(|e| format!("保存失败：{e}"))?;
    Ok("备注已保存".to_string())
}

// ---------------------------------------------------------------- 4) 详情 / 复制 / 打开

pub fn script_detail(path: &str) -> Result<ScriptDetail, String> {
    let st = find_script(path)?;
    let s = &st.s;
    let api_suffix = if matches!(s.kind, ScriptKind::Sd | ScriptKind::Diffusers) {
        "/"
    } else {
        "/v1"
    };
    let content = s.read_content();
    let strata_config = if s.kind == ScriptKind::Strata {
        s.path
            .parent()
            .and_then(|d| script::strata_run_config_path(&content, d))
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    } else {
        None
    };
    Ok(ScriptDetail {
        path: s.path.to_string_lossy().into_owned(),
        name: s.name.clone(),
        kind: s.kind.label().to_string(),
        port: script::configured_port(s),
        running: st.running,
        loading: st.loading,
        strata_tag: script::ScriptView::of(s).strata_tag,
        note: script::read_meta(&s.path, "@note").unwrap_or_default(),
        launch_command: script::format_script_launch_command(s),
        api_url: format!("http://127.0.0.1:{}{}", s.port, api_suffix),
        strata_config,
        model_files: s.model_files.clone(),
    })
}

/// 打开服务自带网页：ComfyUI 带 @workflow 直进工作流，其余开内置页根地址。
/// 只允许 http/https 且拒绝控制字符/空白（复用旧 `is_safe_browser_url`）。
pub fn open_script_page(path: &str) -> Result<String, String> {
    let st = find_script(path)?;
    let url = if st.s.kind == ScriptKind::Sd {
        let wf = script::read_meta(&st.s.path, "@workflow");
        script::comfy_url_with_workflow_at(&st.s.port, wf.as_deref())
    } else {
        format!("http://127.0.0.1:{}", st.s.port)
    };
    if !crate::ui::helpers::is_safe_browser_url(&url) {
        return Err(format!("链接不安全，已拒绝打开：{url}"));
    }
    crate::ui::open_in_browser(&url);
    Ok(url)
}

/// 用系统默认编辑器打开脚本文件。
pub fn open_script_in_editor(path: &str) -> Result<String, String> {
    let st = find_script(path)?;
    script::open_with_default_app(&st.s.path)
}

// ---------------------------------------------------------------- 5) Strata JSON 关联

/// 弹出系统 JSON 选择框（前端「重新指定 Strata 配置」用）。
pub fn pick_strata_json_file() -> Option<String> {
    crate::ui::helpers::pick_json_file().map(|p| p.to_string_lossy().into_owned())
}

/// 关联/重新指定 Strata 配置：已有 --config 时改写配置路径，否则把脚本转成 Strata 配置脚本。
pub fn attach_script_strata_json(path: &str, json_path: &str) -> Result<String, String> {
    let st = find_script(path)?;
    if st.s.kind != ScriptKind::Strata {
        return Err("仅 Strata 脚本支持关联 JSON 配置".to_string());
    }
    let jp = Path::new(json_path);
    if !jp.is_file() {
        return Err(format!("文件不存在：{json_path}"));
    }
    if !script::is_strata_json_config(jp) {
        return Err("不是有效的 Strata 配置文件（缺少 args 参数数组）".to_string());
    }
    let content = st.s.read_content();
    let has_cfg = st.s
        .path
        .parent()
        .and_then(|d| script::strata_run_config_path(&content, d))
        .is_some();
    if has_cfg {
        let abs = std::fs::canonicalize(jp)
            .unwrap_or_else(|_| jp.to_path_buf())
            .display()
            .to_string();
        let clean = abs.strip_prefix(r"\\?\").unwrap_or(&abs).to_string();
        let updated = script::update_strata_run_config_path(&content, &clean);
        st.s.write_content(&updated).map_err(|e| format!("保存失败：{e}"))?;
        Ok(format!("已重新指定 Strata 配置文件：{clean}"))
    } else {
        let cfg = crate::config::Config::load();
        script::convert_script_to_strata_config(&st.s, jp, &cfg.strata_path)
            .map(|abs| format!("已重新指定 Strata 配置文件：{abs}"))
    }
}

// ---------------------------------------------------------------- 6) 脚本转模型库

/// 复用旧版 `actions::import_script_to_model_store` 的提取算法：主模型 + 伴随 +
/// 参数（llama.cpp 或 Strata 配置），同模型去重，重名加后缀；models.json 保存失败即报错，
/// 本地内存副本随之丢弃，不会写半份数据（models.json 本身是原子写）。
pub fn script_to_model_library(path: &str) -> Result<String, String> {
    let st = find_script(path)?;
    if !matches!(st.s.kind, ScriptKind::Llama | ScriptKind::Strata) {
        return Err("仅 llama / Strata 脚本支持转入模型库".to_string());
    }
    let s = &st.s;
    let content = s.read_content();
    let cfg_path = s
        .path
        .parent()
        .and_then(|d| script::strata_run_config_path(&content, d));
    let model_path = script::extract_model_path_in(&content, s.path.parent()).or_else(|| {
        cfg_path.as_deref().and_then(|cp| {
            script::strata_primary_model_file_from_config(cp).or_else(|| {
                script::load_strata_config_companions(cp)
                    .into_iter()
                    .find(|(lbl, _, _)| lbl == "模型" || lbl == "主模型")
                    .map(|(_, p, _)| p)
            })
        })
    });
    let Some(mpath) = model_path.filter(|p| !p.trim().is_empty()) else {
        return Err("脚本中未找到主模型文件路径，无法转入模型库".to_string());
    };
    let mut store = crate::model_store::ModelStore::load();
    if let Some(existing_name) = store
        .models
        .iter()
        .find(|x| {
            script::paths_same_model(&x.path, &mpath)
                || script::script_matches_model(s, x, cfg_path.as_deref())
        })
        .map(|x| x.name.clone())
    {
        return Ok(format!("模型库中已存在同一模型「{existing_name}」，未重复创建"));
    }
    let is_strata = s.kind == ScriptKind::Strata || script::is_strata_file(&mpath);
    let mut mmproj = String::new();
    let params = if is_strata {
        let mut p = crate::model_store::ModelParams::default();
        if let Some(cp) = cfg_path.as_deref() {
            script::apply_strata_config_to_model(cp, &mut p, &mut mmproj);
        } else {
            let sp = script::StrataTuneParams::from_content(&content);
            p = script::strata_params_to_model_params(&sp);
        }
        if let Some(meta_key) = script::read_meta(&s.path, "@api_key")
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
        {
            p.api_key = meta_key;
            p.no_api_key = false;
        } else if !p.no_api_key && p.api_key.trim().is_empty() {
            if let Some(inline_key) = script::extract_inline_api_key(&content) {
                p.api_key = inline_key;
            } else if script::script_has_no_api_key(&content) {
                p.no_api_key = true;
            }
        }
        if !script::is_strata_file(&mpath) && p.shard.trim().is_empty() && !p.ngram.trim().is_empty() {
            p.shard = p.ngram.clone();
        }
        p
    } else {
        let tp = crate::script::TuneParams::from_content_in(&content, s.path.parent());
        mmproj = tp.mmproj;
        crate::model_store::ModelParams {
            ctx: tp.ctx,
            kv: tp.kv,
            fa: tp.fa,
            ngl: tp.ngl,
            threads: tp.threads,
            batch: tp.batch,
            ubatch: tp.ubatch,
            parallel: tp.parallel,
            n_cpu_moe: tp.n_cpu_moe,
            fit: tp.fit,
            fit_target: tp.fit_target,
            fit_ctx: tp.fit_ctx,
            cache_ram: tp.cache_ram,
            cache_reuse: tp.cache_reuse,
            kv_unified: tp.kv_unified,
            context_shift: tp.context_shift,
            split_mode: tp.split_mode,
            main_gpu: tp.main_gpu,
            api_key: tp.api_key,
            reasoning: tp.think,
            reasoning_format: tp.reasoning_format,
            reasoning_budget: tp.reasoning_budget,
            reasoning_effort: tp.reasoning_effort,
            shard: tp.shard,
            spec_type: tp.spec_type,
            spec_draft_n_max: tp.spec_draft_n_max,
            jinja: tp.jinja,
            vision: tp.vision,
            no_mmap: tp.no_mmap,
            mlock: tp.mlock,
            no_warmup: tp.no_warmup,
            ..Default::default()
        }
    };
    let base_name = if s.name.trim().is_empty() {
        Path::new(&mpath)
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("Model")
            .to_string()
    } else {
        s.name.trim().to_string()
    };
    let mut name = base_name.clone();
    let mut suffix = 2u32;
    while store.models.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) {
        name = format!("{} ({})", base_name, suffix);
        suffix += 1;
    }
    let file_size = crate::ui::helpers::total_model_file_size(Path::new(&mpath));
    let arch = if script::is_strata_file(&mpath) {
        String::new()
    } else {
        script::read_gguf_meta(&mpath)
            .map(|g| g.arch)
            .unwrap_or_default()
    };
    let note = script::read_meta(&s.path, "@note").unwrap_or_default();
    let model = crate::model_store::LlamaModel {
        name: name.clone(),
        path: mpath,
        mmproj,
        port: script::configured_port(s),
        params,
        tuned: Default::default(),
        note,
        engine: if is_strata { "strata".into() } else { "llama".into() },
        arch,
        pinned: false,
        last_used: 0,
        file_size,
        tags: Vec::new(),
        ..Default::default()
    };
    store.upsert(model);
    store.save().map_err(|e| format!("保存模型库失败：{e}"))?;
    Ok(format!("已将「{name}」转入模型库"))
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_validation_rejects_bad_input() {
        assert!(validate_port("0").is_err());
        assert!(validate_port("65536").is_err());
        assert!(validate_port("abc").is_err());
        assert!(validate_port("").is_err());
        assert_eq!(validate_port("8092").unwrap(), 8092);
        assert_eq!(validate_port(" 8192 ").unwrap(), 8192);
    }

    #[test]
    fn import_source_validation_rejects_missing_and_bad_ext() {
        assert!(validate_import_source(Path::new("Z:/不存在的目录/nope.bat")).is_err());
        let dir = std::env::temp_dir();
        let txt = dir.join("api_scripts_test_bad.txt");
        std::fs::write(&txt, "x").unwrap();
        assert!(validate_import_source(&txt).is_err());
        let bat = dir.join("api_scripts_test_ok.bat");
        std::fs::write(&bat, "@echo off\r\n").unwrap();
        assert!(validate_import_source(&bat).is_ok());
        let _ = std::fs::remove_file(&txt);
        let _ = std::fs::remove_file(&bat);
    }
}
