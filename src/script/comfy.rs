//! ComfyUI / SD 参数解析、纯净模式与工作流启动项管理。

use super::*;

/// ComfyUI 的启动入口：返回 (python 可执行文件, main.py 完整路径)
///
/// 便携版是 `<root>\python_embeded\python.exe` + `<root>\ComfyUI\main.py`；
/// 也有人直接选 ComfyUI 本体目录，那时 main.py 就在 root 下。
pub fn comfy_entry(root: &str) -> (String, String) {
    let r = root.trim().trim_end_matches(['/', '\\']).to_string();
    let sep = std::path::MAIN_SEPARATOR;
    let main_in_sub = format!("{}{}ComfyUI{}main.py", r, sep, sep);
    let main_in_root = format!("{}{}main.py", r, sep);
    let main = if std::path::Path::new(&main_in_sub).is_file() {
        main_in_sub
    } else if std::path::Path::new(&main_in_root).is_file() {
        main_in_root
    } else {
        main_in_sub
    };
    let py_embedded = format!("{}{}python_embeded{}python.exe", r, sep, sep);
    let py = if std::path::Path::new(&py_embedded).is_file() {
        py_embedded
    } else if cfg!(windows) {
        "python".to_string()
    } else {
        "python3".to_string()
    };
    (py, main)
}

/// 生成 ComfyUI 启动脚本正文（纯函数，方便单测）
pub fn render_comfy_script(root: &str, num: &str) -> String {
    let root_sanitized = root.replace(['\r', '\n', '"'], "");
    let root_clean = {
        let trimmed = root_sanitized.trim();
        let stripped = trimmed.trim_end_matches(['/', '\\']);
        if stripped.is_empty() {
            trimmed
        } else {
            stripped
        }
    };
    let (py, main) = comfy_entry(root_clean);
    let name = "出图-ComfyUI";
    if cfg!(windows) {
        // .bat 里字面 % 会被 cmd 当变量展开；路径/可执行路径含 % 时转义成 %%（模板里的
        // %LAN_HOST%/%PORT%/%WORK_DIR% 是真变量，替换发生在转义之前，天然不受影响）
        let root = root_clean.replace('%', "%%");
        let py = py.replace(['\r', '\n', '"'], "").replace('%', "%%");
        let main = main.replace(['\r', '\n', '"'], "").replace('%', "%%");
        format!(
"@echo off\r\nchcp 65001 >nul\r\nrem @num {num}\r\nrem @name {name}\r\nrem @kind comfyui\r\nrem @port 8292\r\nrem @note 由「设置 - ComfyUI 路径」自动生成，端口和参数在详情页改\r\n\r\nset \"WORK_DIR={root}\"\r\nset \"PORT=8292\"\r\nif \"%LAN_HOST%\"==\"\" set \"LAN_HOST=127.0.0.1\"\r\ncd /d \"%WORK_DIR%\"\r\n\"{py}\" -s \"{main}\" --listen %LAN_HOST% --port %PORT%\r\n"
        )
    } else {
        let sh_esc = |s: &str| {
            s.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('$', "\\$")
                .replace('`', "\\`")
        };
        let root = sh_esc(root_clean);
        let py = sh_esc(&py);
        let main = sh_esc(&main);
        format!(
"#!/usr/bin/env bash\n# @num {num}\n# @name {name}\n# @kind comfyui\n# @port 8292\n# @note 由「设置 - ComfyUI 路径」自动生成\n\nif [ \"${{1:-}}\" = \"--stop\" ]; then exit 0; fi\nWORK_DIR=\"{root}\"\nPORT=8292\ncd \"$WORK_DIR\" || exit 1\n\"{py}\" -s \"{main}\" --listen \"${{LAN_HOST:-127.0.0.1}}\" --port \"$PORT\"\n"
        )
    }
}

/// 指定了 ComfyUI 目录后，如果列表里还没有出图类脚本，就自动生成一个
///
/// 已经有 `kind == Sd` 的条目就不动（避免重复生成，也避免覆盖用户改过的端口）。
pub fn ensure_comfy_script(
    root: &str,
    all: &[ModelScript],
) -> std::io::Result<Option<std::path::PathBuf>> {
    if root.trim().is_empty() {
        return Ok(None);
    }
    if all.iter().any(|s| s.kind == ScriptKind::Sd) {
        return Ok(None);
    }
    let dir = scripts_dir().join(kind_dir(ScriptKind::Sd));
    std::fs::create_dir_all(&dir)?;
    // 编号优先用 20（出图类惯例），被占或磁盘已有同名文件就往后找；20..=99 全占满时不覆盖已有脚本
    let used: Vec<String> = all.iter().map(|s| s.num.clone()).collect();
    let ext = if cfg!(windows) { "bat" } else { "sh" };
    let Some((num, path)) = (20..=99).find_map(|n| {
        let cand = format!("{:02}", n);
        if used.iter().any(|u| u == &cand) {
            return None;
        }
        let p = dir.join(format!("{}-出图-ComfyUI.{}", cand, ext));
        (!p.exists()).then_some((cand, p))
    }) else {
        return Ok(None);
    };
    crate::config::atomic_write(&path, render_comfy_script(root, &num).as_bytes())?;
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    Ok(Some(path))
}

/// ComfyUI 的启动优化参数。这些是 main.py 自己的参数（--help 实测于 0.45.2），
/// 和 llama-server 那套完全无关，所以单独一套结构、单独一页 UI。
#[derive(Clone, Default)]
pub struct ComfyParams {
    /// "" | normalvram | highvram | lowvram | novram | gpu-only | cpu
    pub vram: String,
    /// 预留显存（GB），空 = 默认
    pub reserve: String,
    /// "" | split | quad | pytorch | sage | flash | ck
    pub attention: String,
    /// "" | ram | none | classic
    pub cache: String,
    /// LRU 缓存节点数 (--cache-lru <N>)，空 = 默认
    pub cache_lru: String,
    /// "" | fp16 | bf16 | fp8_e4m3fn | fp8_e5m2
    pub unet: String,
    /// "" | fp16 | fp32 | bf16 | cpu
    pub vae: String,
    /// "" | fp8_e4m3fn | fp8_e5m2 | fp16 | bf16 | fp32
    pub text_enc: String,
    /// "" | none | auto | latent2rgb | taesd
    pub preview: String,
    /// "" | on | off
    pub cuda_malloc: String,
    pub fast: bool,
    pub no_smart_memory: bool,
    pub no_auto_launch: bool,
    pub async_offload: bool,
    pub disable_metadata: bool,
    pub supports_fp8_compute: bool,
    pub mmap_torch_files: bool,
    /// 原样追加的其他参数
    pub extra: String,
}

impl ComfyParams {
    pub fn to_args(&self) -> String {
        let extra = self.extra.trim();
        let extra_has = |flag: &str| -> bool {
            let eq = format!("{}=", flag);
            extra.split_whitespace().any(|t| {
                t.eq_ignore_ascii_case(flag) || t.to_ascii_lowercase().starts_with(&eq)
            })
        };
        let mut v: Vec<String> = Vec::new();
        match self.vram.as_str() {
            "normalvram" => v.push("--normalvram".into()),
            "highvram" => v.push("--highvram".into()),
            "lowvram" => v.push("--lowvram".into()),
            "novram" => v.push("--novram".into()),
            "gpu-only" => v.push("--gpu-only".into()),
            "cpu" => v.push("--cpu".into()),
            _ => {}
        }
        if !self.reserve.trim().is_empty() {
            v.push(format!("--reserve-vram {}", self.reserve.trim()));
        }
        match self.attention.as_str() {
            "pytorch" | "split" | "quad" => {
                v.push(format!("--use-{}-cross-attention", self.attention));
            }
            a if !a.is_empty() => {
                v.push(format!("--use-{}-attention", a));
            }
            _ => {}
        }
        match self.cache.as_str() {
            "ram" if !extra_has("--cache-ram") => v.push("--cache-ram".into()),
            "none" => v.push("--cache-none".into()),
            "classic" => v.push("--cache-classic".into()),
            _ => {}
        }
        if !self.cache_lru.trim().is_empty() && !extra_has("--cache-lru") {
            v.push(format!("--cache-lru {}", self.cache_lru.trim()));
        }
        match self.unet.as_str() {
            "fp16" => v.push("--fp16-unet".into()),
            "bf16" => v.push("--bf16-unet".into()),
            "fp8_e4m3fn" => v.push("--fp8_e4m3fn-unet".into()),
            "fp8_e5m2" => v.push("--fp8_e5m2-unet".into()),
            _ => {}
        }
        match self.vae.as_str() {
            "fp16" => v.push("--fp16-vae".into()),
            "fp32" => v.push("--fp32-vae".into()),
            "bf16" => v.push("--bf16-vae".into()),
            "cpu" => v.push("--cpu-vae".into()),
            _ => {}
        }
        match self.text_enc.as_str() {
            "fp8_e4m3fn" => v.push("--fp8_e4m3fn-text-enc".into()),
            "fp8_e5m2" => v.push("--fp8_e5m2-text-enc".into()),
            "fp16" => v.push("--fp16-text-enc".into()),
            "bf16" => v.push("--bf16-text-enc".into()),
            "fp32" => v.push("--fp32-text-enc".into()),
            _ => {}
        }
        if !self.preview.is_empty() {
            v.push(format!("--preview-method {}", self.preview));
        }
        match self.cuda_malloc.as_str() {
            "on" => v.push("--cuda-malloc".into()),
            "off" => v.push("--disable-cuda-malloc".into()),
            _ => {}
        }
        if self.fast && !extra_has("--fast") {
            v.push("--fast".into());
        }
        if self.no_smart_memory {
            v.push("--disable-smart-memory".into());
        }
        if self.no_auto_launch {
            v.push("--disable-auto-launch".into());
        }
        if self.async_offload && !extra_has("--async-offload") {
            v.push("--async-offload".into());
        }
        if self.disable_metadata && !extra_has("--disable-metadata") {
            v.push("--disable-metadata".into());
        }
        if self.supports_fp8_compute && !extra_has("--supports-fp8-compute") {
            v.push("--supports-fp8-compute".into());
        }
        if self.mmap_torch_files && !extra_has("--mmap-torch-files") {
            v.push("--mmap-torch-files".into());
        }
        if !extra.is_empty() {
            v.push(extra.to_string());
        }
        v.join(" ")
    }

    /// 从已有参数串反推（打开调参页时用）。
    pub fn from_args(args: &str) -> Self {
        let mut p = ComfyParams::default();
        // 按空白拆分但保留双引号/单引号包裹的值（如 `--opt "a b"`）
        let mut toks: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut quote: Option<char> = None;
        for ch in args.chars() {
            match quote {
                Some(q) => {
                    cur.push(ch);
                    if ch == q {
                        quote = None;
                    }
                }
                None if ch == '"' || ch == '\'' => {
                    quote = Some(ch);
                    cur.push(ch);
                }
                None if ch.is_whitespace() => {
                    if !cur.is_empty() {
                        toks.push(std::mem::take(&mut cur));
                    }
                }
                None => cur.push(ch),
            }
        }
        if !cur.is_empty() {
            toks.push(cur);
        }

        // 判断 token 是否是新 flag（`-0.5` / `-1` 这类负数数值不算新 flag）
        let is_flag = |s: &str| -> bool {
            if !s.starts_with('-') || s == "-" {
                return false;
            }
            if s.starts_with("--") {
                return true;
            }
            let rest = &s[1..];
            !rest.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        };

        let mut i = 0;
        while i < toks.len() {
            let t = toks[i].as_str();
            match t {
                "--normalvram" => p.vram = "normalvram".into(),
                "--highvram" => p.vram = "highvram".into(),
                "--lowvram" => p.vram = "lowvram".into(),
                "--novram" => p.vram = "novram".into(),
                "--gpu-only" => p.vram = "gpu-only".into(),
                "--cpu" => p.vram = "cpu".into(),
                "--reserve-vram" => {
                    if let Some(v) = toks.get(i + 1) {
                        if !is_flag(v) {
                            p.reserve = v.trim_matches('"').trim_matches('\'').to_string();
                            i += 1;
                        }
                    }
                }
                "--cache-ram" => {
                    // ComfyUI 支持可选数值 `--cache-ram 16`；带值时原样保进 extra，避免丢弃参数值
                    if toks.get(i + 1).is_some_and(|next| !is_flag(next)) {
                        p.extra.push_str(t);
                        p.extra.push(' ');
                        p.extra.push_str(&toks[i + 1]);
                        p.extra.push(' ');
                        i += 1;
                    } else {
                        p.cache = "ram".into();
                    }
                }
                "--cache-none" => p.cache = "none".into(),
                // ComfyUI 并无 --high-ram 开关，旧配置残留直接静默清理，避免启动 argparse 报错
                "--high-ram" => {}
                "--cache-classic" => p.cache = "classic".into(),
                "--cache-lru" => {
                    if let Some(v) = toks.get(i + 1) {
                        if !is_flag(v) {
                            p.cache_lru = v.trim_matches('"').trim_matches('\'').to_string();
                            i += 1;
                        }
                    }
                }
                "--fp16-unet" => p.unet = "fp16".into(),
                "--bf16-unet" => p.unet = "bf16".into(),
                "--fp8_e4m3fn-unet" => p.unet = "fp8_e4m3fn".into(),
                "--fp8_e5m2-unet" => p.unet = "fp8_e5m2".into(),
                "--fp16-vae" => p.vae = "fp16".into(),
                "--fp32-vae" => p.vae = "fp32".into(),
                "--bf16-vae" => p.vae = "bf16".into(),
                "--cpu-vae" => p.vae = "cpu".into(),
                "--fp8_e4m3fn-text-enc" => p.text_enc = "fp8_e4m3fn".into(),
                "--fp8_e5m2-text-enc" => p.text_enc = "fp8_e5m2".into(),
                "--fp16-text-enc" => p.text_enc = "fp16".into(),
                "--bf16-text-enc" => p.text_enc = "bf16".into(),
                "--fp32-text-enc" => p.text_enc = "fp32".into(),
                "--preview-method" => {
                    if let Some(v) = toks.get(i + 1) {
                        if !is_flag(v) {
                            p.preview = v.trim_matches('"').trim_matches('\'').to_string();
                            i += 1;
                        }
                    }
                }
                "--cuda-malloc" => p.cuda_malloc = "on".into(),
                "--disable-cuda-malloc" => p.cuda_malloc = "off".into(),
                "--fast" => {
                    // ComfyUI 新版支持 `--fast fp16_accumulation cublas_ops`；带子模式时原样保进 extra
                    if toks.get(i + 1).is_some_and(|next| !is_flag(next)) {
                        p.extra.push_str(t);
                        p.extra.push(' ');
                        while let Some(next) = toks.get(i + 1) {
                            if is_flag(next) {
                                break;
                            }
                            p.extra.push_str(next);
                            p.extra.push(' ');
                            i += 1;
                        }
                    } else {
                        p.fast = true;
                    }
                }
                "--disable-smart-memory" => p.no_smart_memory = true,
                "--disable-auto-launch" => p.no_auto_launch = true,
                "--async-offload" => {
                    // ComfyUI 支持可选流数量 `--async-offload 2`；带值时原样保进 extra
                    if toks.get(i + 1).is_some_and(|next| !is_flag(next)) {
                        p.extra.push_str(t);
                        p.extra.push(' ');
                        p.extra.push_str(&toks[i + 1]);
                        p.extra.push(' ');
                        i += 1;
                    } else {
                        p.async_offload = true;
                    }
                }
                "--disable-metadata" => p.disable_metadata = true,
                "--supports-fp8-compute" => p.supports_fp8_compute = true,
                "--mmap-torch-files" => p.mmap_torch_files = true,
                "--port" | "--listen" => {
                    // 端口和监听地址由启动器单独管理，连同其取值 token 一并跳过
                    if let Some(next) = toks.get(i + 1) {
                        if !is_flag(next) {
                            i += 1;
                        }
                    }
                }
                other => {
                    if other.starts_with("--port=") || other.starts_with("--listen=") {
                        // 端口和监听地址由启动器单独管理，等号形式一并跳过
                    } else if let Some(v) = other.strip_prefix("--reserve-vram=") {
                        p.reserve = v.trim_matches('"').trim_matches('\'').to_string();
                    } else if let Some(v) = other.strip_prefix("--cache-lru=") {
                        p.cache_lru = v.trim_matches('"').trim_matches('\'').to_string();
                    } else if let Some(v) = other.strip_prefix("--preview-method=") {
                        p.preview = v.trim_matches('"').trim_matches('\'').to_string();
                    } else if let Some(a) = other
                        .strip_prefix("--use-")
                        .and_then(|rest| rest.strip_suffix("-attention"))
                    {
                        let norm = match a {
                            "pytorch-cross" => "pytorch",
                            "split-cross" => "split",
                            "quad-cross" => "quad",
                            _ => a,
                        };
                        p.attention = norm.to_string();
                    } else if is_flag(other) {
                        p.extra.push_str(other);
                        p.extra.push(' ');
                        // 未知 flag 紧跟的取值 token（含负数如 `--temp -0.5` 与引号值）一并保留
                        while let Some(next) = toks.get(i + 1) {
                            if is_flag(next) {
                                break;
                            }
                            p.extra.push_str(next);
                            p.extra.push(' ');
                            i += 1;
                        }
                    }
                }
            }
            i += 1;
        }
        p.extra = p.extra.trim().to_string();
        p
    }
}

/// 把额外参数塞进启动行（含 main.py 或 strata launch 的那一行），其余行不动。
pub(super) fn inject_extra_args(content: &str, extra: &str) -> String {
    let extra = extra.trim();
    if extra.is_empty() {
        return content.to_string();
    }
    let eol = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_nl = content.ends_with('\n');
    let mut out = String::with_capacity(content.len() + extra.len() + 4);
    for (i, line) in content.lines().enumerate() {
        if i > 0 {
            out.push_str(eol);
        }
        let t = line.trim_start();
        let tl = t.to_ascii_lowercase();
        let is_comment = t.starts_with('#')
            || t.starts_with("::")
            || tl == "rem"
            || tl.starts_with("rem ")
            || tl.starts_with("rem\t");
        let is_strata = (line.contains("%STRATA%")
            || line.contains("$STRATA")
            || line.contains("${STRATA}")
            || tl.contains("strata ")
            || tl.contains("strata\"")
            || tl.contains("strata'")
            || tl.contains("strata.exe")
            || tl.contains("strata.cmd"))
            && tl.contains("launch");
        // 导入的 Strata 脚本是 `serve\server.py --engine strata ...` 包装器，
        // 启动器追加的额外参数（--api-key）应该落在这一行上。
        // 只认带 serve 路径/strata 特征的 server.py，别误改别的项目里同名文件。
        let is_bare_shell_assign = t.find('=').is_some_and(|eq| {
            eq > 0 && {
                let lhs = &t[..eq];
                let mut chars = lhs.chars();
                chars
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
            }
        });
        let is_assign = tl.starts_with("set ")
            || tl.starts_with("set\t")
            || tl.starts_with("export ")
            || tl.starts_with("export\t")
            || is_bare_shell_assign;
        let is_server_py = !is_comment
            && !is_assign
            && tl.contains("server.py")
            && (tl.contains("strata")
                || tl.contains("serve\\")
                || tl.contains("serve/")
                || tl.contains("-m serve"));
        let is_echo = {
            let first = tl.trim_start_matches('@').split_whitespace().next().unwrap_or("");
            matches!(first, "echo" | "title" | "printf") || tl.trim_start_matches('@').starts_with("echo.")
        };
        let is_call = !is_comment && !is_assign && !is_echo && (tl.contains("main.py") || is_strata || is_server_py);
        if is_call {
            let trimmed = line.trim_end();
            // 保留行尾续行符（^ 或 \）和重定向/后台符（>> / > / 2>&1 / &），把参数插在它们前面
            let (body, suffix) = split_cmd_trailing_suffix(trimmed, looks_like_bat_script(content));
            out.push_str(body.trim_end());
            out.push(' ');
            out.push_str(extra);
            if !suffix.is_empty() {
                out.push(' ');
                out.push_str(suffix);
            }
        } else {
            out.push_str(line);
        }
    }
    if trailing_nl {
        out.push_str(eol);
    }
    out
}

/// 启发式判断脚本文本是否为 Windows 批处理（`.bat`/`.cmd`）。
pub(super) fn looks_like_bat_script(content: &str) -> bool {
    if content.trim_start().starts_with("#!") {
        return false;
    }
    content.lines().any(|raw| {
        let l = raw.trim_start();
        let low = l.to_ascii_lowercase();
        low.starts_with("@echo")
            || low.starts_with("rem ")
            || low.starts_with("rem\t")
            || low == "rem"
            || l.starts_with("::")
            || low.starts_with("set ")
            || low.starts_with("set\t")
            || low.starts_with("call ")
            || low.starts_with("if errorlevel")
            || low.starts_with("pause")
            || low.starts_with("chcp ")
    }) || (cfg!(target_os = "windows") && !content.lines().any(|l| l.trim_start().starts_with('#')))
}

/// 拆分命令行尾部可能存在的重定向（`>>` / `>` / `2>&1`）、后台符（`&`）或续行符（`^` / `\`）。
/// `is_bat` 为 `true` 时按 Windows cmd 语义处理：`\` 不是引号转义符。
pub(super) fn split_cmd_trailing_suffix(line: &str, is_bat: bool) -> (&str, &str) {
    let mut in_single = false;
    let mut in_double = false;
    let bytes = line.as_bytes();
    let mut redir_pos: Option<usize> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' && !in_single {
            if is_bat {
                in_double = !in_double;
            } else {
                let mut bs = 0usize;
                let mut j = i;
                while j > 0 && bytes[j - 1] == b'\\' {
                    bs += 1;
                    j -= 1;
                }
                if bs.is_multiple_of(2) {
                    in_double = !in_double;
                }
            }
        } else if b == b'\'' && !in_double && !is_bat {
            in_single = !in_single;
        } else if !in_single && !in_double {
            // 识别 2>&1 / 1>&2 / &> / >> / > / && / || / | / &（即使前面没有空白）
            if b == b'>' || b == b'|' || b == b'&' {
                let fd_redir = b == b'>'
                    && i >= 1
                    && (bytes[i - 1] == b'1' || bytes[i - 1] == b'2')
                    && (i == 1 || bytes[i - 2].is_ascii_whitespace());
                redir_pos = Some(if fd_redir { i - 1 } else { i });
                break;
            }
        }
        i += 1;
    }
    if let Some(pos) = redir_pos {
        return (&line[..pos], line[pos..].trim_start());
    }
    // 末尾单独的续行符 ^ 或 \（前面是空白）
    if let Some(last) = bytes.last().copied() {
        if (last == b'^' || last == b'\\')
            && bytes.len() >= 2
            && bytes[bytes.len() - 2].is_ascii_whitespace()
        {
            return (&line[..bytes.len() - 1], &line[bytes.len() - 1..]);
        }
    }
    (line, "")
}

/// 生成「纯净 ComfyUI」的启动参数：只禁 FreeVideo，其他自定义节点照常加载。
///
/// FreeVideo 不是节点问题，是它往 `/` 塞了 middleware + 前端扩展，一加载就把首页换成聊天窗口，
/// 纯 ComfyUI 启动也跟着变。ComfyUI 的 `--disable-all-custom-nodes` 会把节点全砍掉，
/// 所以配 `--whitelist-custom-nodes` 把除 FreeVideo 以外的目录列进去。
pub fn comfy_pure_args(root: &str) -> String {
    let root = root.trim();
    if root.is_empty() {
        return String::new();
    }
    let base = PathBuf::from(root);
    let dir = if base.join("custom_nodes").is_dir() {
        base.join("custom_nodes")
    } else if base.join("ComfyUI").join("custom_nodes").is_dir() {
        base.join("ComfyUI").join("custom_nodes")
    } else {
        return String::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return String::new();
    };
    let mut names: Vec<String> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with('.') || n == "__pycache__" {
            continue;
        }
        if n.to_ascii_lowercase().contains("freevideo") {
            continue;
        }
        // 过滤换行/控制字符；按平台安全转义，避免破坏 .bat 或 bash 命令行
        if n.chars().any(|c| c.is_control()) {
            continue;
        }
        if cfg!(windows) {
            let cleaned = n.replace('"', "").replace('%', "%%");
            let needs_quote = cleaned.chars().any(|c| {
                c.is_whitespace() || matches!(c, '&' | '|' | ';' | ',' | '=' | '(' | ')' | '<' | '>' | '^' | '!')
            });
            if needs_quote {
                names.push(format!("\"{}\"", cleaned));
            } else {
                names.push(cleaned);
            }
        } else {
            let needs_quote = n.chars().any(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '&' | '|'
                            | ';'
                            | '('
                            | ')'
                            | '<'
                            | '>'
                            | '^'
                            | '$'
                            | '`'
                            | '"'
                            | '\''
                            | '\\'
                            | '*'
                            | '?'
                            | '['
                            | ']'
                            | '#'
                            | '~'
                            | '!'
                    )
            });
            if needs_quote {
                let esc = n
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('$', "\\$")
                    .replace('`', "\\`");
                names.push(format!("\"{}\"", esc));
            } else {
                names.push(n);
            }
        }
    }
    if names.is_empty() {
        return "--disable-all-custom-nodes".to_string();
    }
    names.sort();
    // 命令行有长度上限，节点特别多时宁可不启用纯净模式也不要拼出跑不起来的命令
    if names.iter().map(|n| n.len() + 1).sum::<usize>() > 6000 {
        return String::new();
    }
    format!(
        "--disable-all-custom-nodes --whitelist-custom-nodes {}",
        names.join(" ")
    )
}

/// ComfyUI 的一个工作流（user/default/workflows 下的 .json）。
#[derive(Clone, Debug)]
pub struct ComfyWorkflow {
    pub file: String,
    pub name: String,
}

/// 列出 ComfyUI 的工作流。root 可以是便携版根目录，也可以是 ComfyUI/ 本身。
pub fn list_comfy_workflows(root: &str) -> Vec<ComfyWorkflow> {
    let root = root.trim().trim_end_matches(['/', '\\']);
    if root.is_empty() {
        return Vec::new();
    }
    let mut dirs = vec![
        std::path::PathBuf::from(format!("{}/user/default/workflows", root)),
        std::path::PathBuf::from(format!("{}/ComfyUI/user/default/workflows", root)),
    ];
    dirs.dedup();
    let mut out: Vec<ComfyWorkflow> = Vec::new();
    for d in dirs {
        let rd = match std::fs::read_dir(&d) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for e in rd.flatten() {
            let path = e.path();
            let is_json = path
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.eq_ignore_ascii_case("json"))
                .unwrap_or(false);
            if !is_json || !path.is_file() {
                continue;
            }
            let file = match path.file_name().and_then(|x| x.to_str()) {
                Some(f) => f.to_string(),
                None => continue,
            };
            if out.iter().any(|w| w.file == file) {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|x| x.to_str())
                .unwrap_or(&file)
                .to_string();
            out.push(ComfyWorkflow { file, name });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 以某个 ComfyUI 启动脚本为模板，生成「启动后直接进入这个工作流」的独立条目。
/// 内容原样复制（端口、--listen、纯正模式都继承），只改元数据头部；.bat 保持 CRLF。
/// 工作流显示名：去掉开头的编号（"01_文生图…" → "文生图…"），避免生成出 "01-01_…"
pub fn wf_display_name(display: &str) -> String {
    let disp = display.trim();
    let lead: usize = disp.chars().take_while(|c| c.is_ascii_digit()).count();
    if lead > 0 && lead < disp.len() {
        let rest = &disp[lead..];
        if let Some(first) = rest.chars().next() {
            if first == '_' || first == '-' || first == '.' || first == ' ' {
                let t = rest[first.len_utf8()..].trim_start();
                if !t.is_empty() {
                    return t.to_string();
                }
            }
        }
    }
    disp.to_string()
}

/// 百分号编码（工作流名里有中文）
pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// ComfyUI 的访问地址：指定了工作流就带 ?workflow= 参数，让前端直接打开它
pub fn comfy_url_with_workflow_at(port: &str, workflow: Option<&str>) -> String {
    match workflow.map(|w| w.trim()).filter(|w| !w.is_empty()) {
        Some(w) => format!("http://127.0.0.1:{}/?workflow={}", port, url_encode(w)),
        None => format!("http://127.0.0.1:{}/", port),
    }
}

/// 出图目录：用户没指定就用 ComfyUI 自带的 output 文件夹（两种常见布局都试）
pub fn resolve_output_dir(comfy_path: &str, configured: &str) -> String {
    let cfg = configured.trim();
    if !cfg.is_empty() {
        return cfg.to_string();
    }
    let root = comfy_path.trim().trim_end_matches(['/', '\\']);
    if root.is_empty() {
        return String::new();
    }
    let base = std::path::Path::new(root);
    let direct = base.join("output");
    if direct.is_dir() {
        return direct.to_string_lossy().to_string();
    }
    let nested = base.join("ComfyUI").join("output");
    if nested.is_dir() {
        return nested.to_string_lossy().to_string();
    }
    direct.to_string_lossy().to_string()
}

/// 在文件管理器里打开一个目录（拿不到就退回打开它的父目录）
pub fn open_folder(path: &str) -> Result<String, String> {
    let p = path.trim();
    if p.is_empty() {
        return Err(crate::i18n::t("还没设置出图目录").to_string());
    }
    let path_obj = std::path::Path::new(p);
    let target = if path_obj.is_dir() {
        path_obj.to_path_buf()
    } else if let Some(parent) = path_obj.parent() {
        if parent.is_dir() {
            parent.to_path_buf()
        } else {
            return Err(crate::tf!("目录不存在：{}", p));
        }
    } else {
        return Err(crate::tf!("目录不存在：{}", p));
    };
    let t = target.to_string_lossy().to_string();
    #[cfg(target_os = "windows")]
    {
        let mut cmd = crate::proc::hidden("explorer");
        cmd.arg(&t);
        crate::proc::spawn_and_reap(&mut cmd)
            .map_err(|e| crate::tf!("打开失败：{}", e))?;
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = crate::proc::hidden("open");
        cmd.arg(&t);
        crate::proc::spawn_and_reap(&mut cmd)
            .map_err(|e| crate::tf!("打开失败：{}", e))?;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let mut cmd = crate::proc::hidden("xdg-open");
        cmd.arg(&t);
        crate::proc::spawn_and_reap(&mut cmd)
            .map_err(|e| crate::tf!("打开失败：{}", e))?;
    }
    Ok(crate::tf!("已打开 {}", t))
}

/// 在系统文件管理器中定位并高亮文件（Windows: `explorer /select,`；macOS: `open -R`；Linux 回退打开所在目录）。
pub fn reveal_file(path: &std::path::Path) -> Result<String, String> {
    if path.as_os_str().is_empty() {
        return Err(crate::i18n::t("文件路径为空").to_string());
    }
    if path.is_file() {
        let p = path.to_string_lossy().to_string();
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let mut cmd = crate::proc::hidden("explorer.exe");
            cmd.raw_arg(format!("/select,\"{}\"", p.replace('"', "")));
            crate::proc::spawn_and_reap(&mut cmd)
                .map_err(|e| crate::tf!("打开失败：{}", e))?;
            return Ok(crate::tf!("已打开 {}", p));
        }
        #[cfg(target_os = "macos")]
        {
            let mut cmd = crate::proc::hidden("open");
            cmd.args(["-R", &p]);
            crate::proc::spawn_and_reap(&mut cmd)
                .map_err(|e| crate::tf!("打开失败：{}", e))?;
            return Ok(crate::tf!("已打开 {}", p));
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            if let Some(parent) = path.parent() {
                return open_folder(&parent.to_string_lossy());
            }
            return Err(crate::tf!("目录不存在：{}", p));
        }
    }
    open_folder(&path.to_string_lossy())
}

/// 用系统默认文本编辑器打开脚本文件（避免直接执行 .bat/.sh）。
pub fn open_with_default_app(path: &std::path::Path) -> Result<String, String> {
    if !path.is_file() {
        return Err(crate::tf!("文件不存在：{}", path.display()));
    }
    let p = path.to_string_lossy().to_string();
    #[cfg(target_os = "windows")]
    {
        let mut cmd = crate::proc::hidden(crate::proc::sys_tool("notepad"));
        cmd.arg(&p);
        crate::proc::spawn_and_reap(&mut cmd)
            .map_err(|e| crate::tf!("打开失败：{}", e))?;
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = crate::proc::hidden("open");
        cmd.args(["-t", &p]);
        crate::proc::spawn_and_reap(&mut cmd)
            .map_err(|e| crate::tf!("打开失败：{}", e))?;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let mut cmd = crate::proc::hidden("xdg-open");
        cmd.arg(&p);
        crate::proc::spawn_and_reap(&mut cmd)
            .map_err(|e| crate::tf!("打开失败：{}", e))?;
    }
    Ok(crate::tf!("已打开 {}", p))
}

pub fn make_workflow_script(
    base: &ModelScript,
    file: &str,
    display: &str,
    all: &[ModelScript],
) -> std::io::Result<std::path::PathBuf> {
    // ComfyUI 工作流脚本统一落在 scripts/comfyui/ 下
    let dir = scripts_dir().join(kind_dir(ScriptKind::Sd));
    let _ = std::fs::create_dir_all(&dir);
    let disp = wf_display_name(display);
    let safe_raw: String = disp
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
    let safe = if safe_trimmed.is_empty() {
        "workflow".to_string()
    } else {
        let up = safe_trimmed.to_ascii_uppercase();
        let base_stem = up.split('.').next().unwrap_or("");
        let reserved = matches!(
            base_stem,
            "CON" | "PRN" | "AUX" | "NUL"
                | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
                | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
        );
        if reserved {
            format!("wf_{}", safe_trimmed)
        } else {
            safe_trimmed.to_string()
        }
    };
    let ext = base
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or(if is_windows() { "bat" } else { "sh" });
    // 找一个还没被占用且磁盘无同名冲突的两位数编号（只看 comfyui/SD 组：不同引擎的编号空间是独立的）
    let used: std::collections::HashSet<String> = all
        .iter()
        .filter(|s| s.kind == ScriptKind::Sd)
        .map(|s| s.num.clone())
        .collect();
    let Some((num, path)) = (1..=99).find_map(|n| {
        let cand = format!("{:02}", n);
        if used.contains(&cand) {
            return None;
        }
        let p = dir.join(format!("{}-{}.{}", cand, safe, ext));
        (!p.exists()).then_some((cand, p))
    }) else {
        return Err(std::io::Error::other(
            crate::i18n::t("编号 01-99 都占满了"),
        ));
    };

    let is_bat = ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd");
    let eol = if is_bat { "\r\n" } else { "\n" };
    ensure_utf8_script(&base.path)?;
    let content = read_script_text(&base.path)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "模板脚本读不到"))?;
    let mut out = String::new();
    for line in content.lines() {
        out.push_str(line);
        out.push_str(eol);
    }
    crate::config::atomic_write(&path, out.as_bytes())?;
    #[cfg(unix)]
    if !is_bat {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    if let Err(e) = set_meta(&path, "@num", &num)
        .and_then(|()| set_meta(&path, "@name", &safe))
        .and_then(|()| set_meta(&path, "@workflow", file))
    {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

#[cfg(test)]
mod comfy_round8_tests {
    use super::ComfyParams;

    #[test]
    fn test_comfy_normalvram_cache_lru_and_extra_dedup() {
        let p = ComfyParams::from_args("--normalvram --cache-lru 12 --fast fp16_accumulation --cache-ram 16");
        assert_eq!(p.vram, "normalvram");
        assert_eq!(p.cache_lru, "12");
        assert!(!p.fast);
        assert!(p.extra.contains("--fast fp16_accumulation"));
        assert!(p.extra.contains("--cache-ram 16"));

        let mut p2 = p.clone();
        p2.fast = true;
        p2.cache = "ram".into();
        p2.async_offload = true;
        p2.extra = "--fast fp16_accumulation --cache-ram 16 --async-offload 2 --cache-lru=20".into();
        let out = p2.to_args();
        assert!(out.contains("--normalvram"), "{out}");
        assert_eq!(out.matches("--fast").count(), 1, "不应重复输出裸 --fast: {out}");
        assert_eq!(out.matches("--cache-ram").count(), 1, "不应重复输出裸 --cache-ram: {out}");
        assert_eq!(out.matches("--async-offload").count(), 1, "不应重复输出裸 --async-offload: {out}");
        assert_eq!(out.matches("--cache-lru").count(), 1, "不应重复输出 --cache-lru: {out}");

        let p3 = ComfyParams::from_args("--cache-lru=8");
        assert_eq!(p3.cache_lru, "8");
        assert_eq!(p3.to_args(), "--cache-lru 8");
    }

    #[test]
    fn test_comfy_text_enc_and_disable_metadata_roundtrip() {
        let p = ComfyParams::from_args(
            "--fp8_e4m3fn-text-enc --disable-metadata --supports-fp8-compute --mmap-torch-files",
        );
        assert_eq!(p.text_enc, "fp8_e4m3fn");
        assert!(p.disable_metadata);
        assert!(p.supports_fp8_compute);
        assert!(p.mmap_torch_files);
        assert!(p.extra.is_empty());
        let out = p.to_args();
        assert!(out.contains("--fp8_e4m3fn-text-enc"), "{out}");
        assert!(out.contains("--disable-metadata"), "{out}");
        assert!(out.contains("--supports-fp8-compute"), "{out}");
        assert!(out.contains("--mmap-torch-files"), "{out}");

        let mut p_dedup = p.clone();
        p_dedup.extra = "--disable-metadata --supports-fp8-compute --mmap-torch-files".into();
        let out_dedup = p_dedup.to_args();
        assert_eq!(out_dedup.matches("--disable-metadata").count(), 1, "{out_dedup}");
        assert_eq!(out_dedup.matches("--supports-fp8-compute").count(), 1, "{out_dedup}");
        assert_eq!(out_dedup.matches("--mmap-torch-files").count(), 1, "{out_dedup}");
    }

    #[test]
    fn test_split_cmd_trailing_suffix_no_ws_and_escaped_quotes() {
        assert_eq!(
            super::split_cmd_trailing_suffix("python main.py>out.log", false),
            ("python main.py", ">out.log")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix("python main.py --port 8188>out.log", false),
            ("python main.py --port 8188", ">out.log")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix("python main.py 2>&1", false),
            ("python main.py ", "2>&1")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix("python main.py 1>out.log", false),
            ("python main.py ", "1>out.log")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix("python main.py|tee out.log", false),
            ("python main.py", "|tee out.log")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix("python main.py||echo fail", false),
            ("python main.py", "||echo fail")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix("python main.py&&echo ok", false),
            ("python main.py", "&&echo ok")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix("python main.py&echo bg", false),
            ("python main.py", "&echo bg")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix(r#"python main.py --title "a\"b > c" >out.log"#, false),
            (r#"python main.py --title "a\"b > c" "#, ">out.log")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix(r#"python main.py --path "a\\">out.log"#, false),
            (r#"python main.py --path "a\\""#, ">out.log")
        );
        assert_eq!(
            super::split_cmd_trailing_suffix(
                r#"python main.py --output-directory "D:\ComfyUI\output\">out.log 2>&1"#,
                true
            ),
            (
                r#"python main.py --output-directory "D:\ComfyUI\output\""#,
                ">out.log 2>&1"
            )
        );
    }
}

