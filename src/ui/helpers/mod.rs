//! 通用 UI 控件、文件选择对话框、显存估算、异步缓存、字体初始化与帧耗时调试工具。

mod cache;
mod dialogs;
mod fonts;
mod vram;

pub(crate) use cache::*;
pub(crate) use dialogs::*;
pub(crate) use fonts::*;
pub(crate) use vram::*;

use crate::*;

/// 通用客户端一键接入卡片（CherryStudio / Cursor / Cline / curl）。
/// 返回 `Some((要复制的文本, 顶部提示消息))`。
pub(crate) fn draw_client_connect_card(
    ui: &mut egui::Ui,
    id_salt: &str,
    base_url: &str,
    model_id: &str,
    api_key: Option<&str>,
) -> Option<(String, String)> {
    let mut copied: Option<(String, String)> = None;
    let eff_key = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("not-needed");
    let th = theme::Theme::from_ctx(ui.ctx());
    egui::CollapsingHeader::new(theme::icon_rich_job(
        egui_phosphor::regular::LINK,
        13.0,
        i18n::t("客户端接入配置（CherryStudio / Cursor / Cline / curl）"),
        12.0,
        th.text,
    ))
    .id_salt(id_salt)
    .default_open(false)
    .show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Base URL:").weak().size(11.5));
            ui.monospace(base_url);
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Model:").weak().size(11.5));
            ui.monospace(model_id);
            ui.add_space(8.0);
            ui.label(egui::RichText::new("API Key:").weak().size(11.5));
            ui.monospace(eff_key);
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if theme::small_icon_button(
                ui,
                egui_phosphor::regular::COPY,
                i18n::t("复制 CherryStudio / Cursor 配置"),
                false,
            )
            .clicked()
            {
                let txt = format!(
                    "Base URL: {}\nAPI Key: {}\nModel ID: {}",
                    base_url, eff_key, model_id
                );
                copied = Some((txt, i18n::t("已复制 CherryStudio / Cursor 接入配置").to_string()));
            }
            if theme::small_icon_button(
                ui,
                egui_phosphor::regular::COPY,
                i18n::t("复制 Cline / Continue JSON"),
                false,
            )
            .clicked()
            {
                let json = serde_json::json!({
                    "title": model_id,
                    "provider": "openai",
                    "apiBase": base_url,
                    "apiKey": eff_key,
                    "model": model_id,
                });
                let txt = serde_json::to_string_pretty(&json).unwrap_or_default();
                copied = Some((txt, i18n::t("已复制 Cline / Continue JSON 片段").to_string()));
            }
            if theme::small_icon_button(
                ui,
                egui_phosphor::regular::COPY,
                i18n::t("复制 curl 命令"),
                false,
            )
            .clicked()
            {
                let payload = serde_json::json!({
                    "model": model_id,
                    "messages": [{"role": "user", "content": "Hello"}],
                })
                .to_string();
                let url_ep = format!("{}/chat/completions", base_url.trim().trim_end_matches('/'))
                    .replace(['\r', '\n'], "");
                let key_clean = eff_key.replace(['\r', '\n'], "");
                let cmd = if cfg!(target_os = "windows") {
                    let esc_win_dq = |s: &str| {
                        s.replace('\\', "\\\\")
                            .replace('"', "\\\"")
                            .replace('%', "%%")
                    };
                    format!(
                        "curl.exe \"{}\" -H \"Content-Type: application/json\" -H \"Authorization: Bearer {}\" -d \"{}\"",
                        esc_win_dq(&url_ep),
                        esc_win_dq(&key_clean),
                        esc_win_dq(&payload),
                    )
                } else {
                    let esc_sh_sq = |s: &str| s.replace('\'', "'\"'\"'");
                    format!(
                        "curl '{}' -H 'Content-Type: application/json' -H 'Authorization: Bearer {}' -d '{}'",
                        esc_sh_sq(&url_ep),
                        esc_sh_sq(&key_clean),
                        esc_sh_sq(&payload),
                    )
                };
                copied = Some((cmd, i18n::t("已复制 curl 测试命令").to_string()));
            }
        });
    });
    copied
}

/// 一行「标签 + 输入框」，用在模型参数表里。
pub(crate) fn param_row(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str, tuned: &str) {
    let t = tuned.trim();
    // 和调优值不一致 = 自己改过 → 整行变黄（标签 / 输入框文字 / 右侧原值）
    let changed = !t.is_empty() && value.trim() != t;
    let warn = ui.visuals().warn_fg_color;
    let weak = ui.visuals().weak_text_color();

    ui.label(egui::RichText::new(label).color(if changed { warn } else { weak }));

    let mut te = egui::TextEdit::singleline(value).hint_text(hint);
    if changed {
        te = te.text_color(warn);
    }
    // 在 Grid 里 desired_width 会被可用宽度压回去，用 add_sized 才能真的撑开（窄窗下按可用宽度钳制）
    let w = ui.available_width().clamp(140.0, 260.0);
    let h = ui.spacing().interact_size.y.max(24.0);
    ui.add_sized([w, h], te);

    // 调优后的数值直接显示出来，方便对照
    if t.is_empty() {
        ui.label("");
    } else if changed {
        ui.label(egui::RichText::new(t).color(warn).size(12.0));
    } else {
        ui.label(egui::RichText::new(t).weak().size(12.0));
    }
    ui.end_row();
}

pub(crate) fn filter_button(ui: &mut egui::Ui, label: &str, filter: Filter, current: &mut Filter) {
    let active = *current == filter;
    if theme::pill(ui, label, active).clicked() {
        *current = filter;
    }
}

/// 整数千分位：12345 → "12,345"，小于 1000 原样输出。
pub(crate) fn fmt_num(n: u64) -> String {
    let s = n.to_string();
    if n < 1000 {
        return s;
    }
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    let len = s.len();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[allow(dead_code)]
pub(crate) fn status_card(ui: &mut egui::Ui, label: &str, value: &str, color: egui::Color32) {
    let t = theme::Theme::from_ctx(ui.ctx());
    let (fill, stroke, label_color) = (t.control, t.border, t.text_weak);
    // 调用方常传 WHITE 或暗色系亮色，浅色主题下统一压深以保证白底对比度
    let value_color = if color == egui::Color32::WHITE {
        ui.visuals().strong_text_color()
    } else {
        theme::readable_accent(color, t.dark)
    };
    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0_f32, stroke))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_width(84.0);
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(label).size(11.0).color(label_color));
                ui.add_space(1.0);
                ui.label(
                    egui::RichText::new(value)
                        .size(15.0)
                        .color(value_color)
                        .strong(),
                );
            });
        });
}


/// 格式化文件大小：如 `4.7 GB`、`640 MB`、`12 KB`。
pub(crate) fn fmt_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}


/// 用系统默认浏览器打开 URL。
/// 百分号编码（工作流名字里常有中文）
/// ComfyUI 详情页的「打开网页」：脚本带了 @workflow 就直接进那个工作流
pub(crate) fn comfy_url_with_workflow(s: &ModelScript) -> String {
    let wf = if s.kind == script::ScriptKind::Sd {
        script::read_meta(&s.path, "@workflow")
    } else {
        None
    };
    script::comfy_url_with_workflow_at(&s.port, wf.as_deref())
}

/// 仅允许 `http://` 与 `https://` 网页链接，且禁止控制字符与空白字符，防止传入本地路径或非 HTTP 协议。
pub(crate) fn is_safe_browser_url(url: &str) -> bool {
    let u = url.trim();
    if u.is_empty() || u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let rest = if u.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) {
        &u[7..]
    } else if u.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) {
        &u[8..]
    } else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.starts_with(':') && !host.contains('\\')
}

pub fn open_in_browser(url: &str) {
    let url = url.trim();
    if !is_safe_browser_url(url) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        // 避免 `cmd /c start` 把 URL 中的 `&` / `|` / `^` 当作命令分隔符截断
        let mut cmd = crate::proc::hidden(crate::proc::sys_tool("rundll32"));
        cmd.args(["url.dll,FileProtocolHandler", url]);
        let _ = crate::proc::spawn_and_reap(&mut cmd);
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = crate::proc::hidden("open");
        cmd.arg(url);
        let _ = crate::proc::spawn_and_reap(&mut cmd);
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let mut cmd = crate::proc::hidden("xdg-open");
        cmd.arg(url);
        let _ = crate::proc::spawn_and_reap(&mut cmd);
    }
}


/// 慢帧日志开关：设了环境变量 AI_LAUNCHER_DEBUG=1 才记录（平时零开销）。
pub(crate) fn dbg_on() -> bool {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AI_LAUNCHER_DEBUG")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    })
}

/// 某段代码超过 8ms 就记一行到数据目录的 slow.log，用来定位「切一次卡一下」到底是哪一段。
/// 整帧耗时探针：作用域结束时交给 `dbg_slow`。
/// 只在 `AI_LAUNCHER_DEBUG=1` 时才会真正写日志（`dbg_slow` 第一行就返回），平时只是一次 `Instant::now()`。
pub(crate) struct FrameProbe(pub(crate) std::time::Instant, pub(crate) &'static str);
impl Drop for FrameProbe {
    fn drop(&mut self) {
        dbg_slow(self.1, self.0);
    }
}

pub(crate) fn dbg_slow(label: &str, t0: std::time::Instant) {
    if !dbg_on() {
        return;
    }
    let ms = t0.elapsed().as_secs_f32() * 1000.0;
    if ms < 8.0 {
        return;
    }
    let dir = script::scripts_dir();
    let path = dir
        .parent()
        .map(|p| p.join("slow.log"))
        .unwrap_or_else(|| std::path::PathBuf::from("slow.log"));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = std::io::Write::write_all(
            &mut f,
            format!("{} {:<16} {:>7.1} ms\n", secs, label, ms).as_bytes(),
        );
    }
}


#[cfg(test)]
mod helpers_tests {
    use super::{
        apply_moe_cpu_offload_weight, check_gguf_shards, check_script_health, effective_kv_vram_tokens,
        estimate_gpu_weight_bytes, format_missing_shards, is_ram_table_companion_path,
        total_model_file_size,
    };
    use crate::{model_store, script};
    use crate::script::ScriptKind;

    #[test]
    fn test_check_script_health_strata_json_companions() {
        let base = std::env::temp_dir().join(format!("ai-launcher-strata-health-{}", std::process::id()));
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let model = base.join("model.gguf");
        let _ = std::fs::write(&model, b"GGUF");
        let cfg = base.join("strata-test.json");
        let bat = base.join("01-strata.bat");
        let _ = std::fs::write(
            &bat,
            format!("python server.py --engine strata --config \"{}\" --port 8080\r\n", cfg.display()),
        );
        let m_json = serde_json::to_string(&model.display().to_string()).unwrap();
        let missing_mm = serde_json::to_string(&base.join("missing-mmproj.gguf").display().to_string()).unwrap();
        let missing_mtp = serde_json::to_string(&base.join("missing-mtp").display().to_string()).unwrap();

        // 视觉关闭 + MTP 关闭时，缺失的 mmproj 与 mtp 不应误报
        let json_ok = format!(
            r#"{{"args":["--native",{}],"ui_vision_enabled":false,"vision":{{"mmproj":{}}},"qwen4_mtp_mode":"off","qwen4_mtp":{}}}"#,
            m_json, missing_mm, missing_mtp
        );
        let _ = std::fs::write(&cfg, json_ok);
        assert!(check_script_health(&bat, ScriptKind::Strata).is_none());

        // 开启视觉后，缺失的 mmproj 必须报失效
        let json_bad_vis = format!(
            r#"{{"args":["--native",{}],"ui_vision_enabled":true,"vision":{{"mmproj":{}}},"qwen4_mtp_mode":"off","qwen4_mtp":{}}}"#,
            m_json, missing_mm, missing_mtp
        );
        let _ = std::fs::write(&cfg, json_bad_vis);
        let err_vis = check_script_health(&bat, ScriptKind::Strata);
        assert!(err_vis.is_some());

        // MTP 模式为 auto 且路径缺失时必须报失效
        let json_bad_mtp = format!(
            r#"{{"args":["--native",{}],"ui_vision_enabled":false,"qwen4_mtp_mode":"auto","qwen4_mtp":{}}}"#,
            m_json, missing_mtp
        );
        let _ = std::fs::write(&cfg, json_bad_mtp);
        let err_mtp = check_script_health(&bat, ScriptKind::Strata);
        assert!(err_mtp.is_some());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_check_script_health_llama_detects_missing_gguf_shard() {
        let base = std::env::temp_dir().join(format!("ai-launcher-llama-shard-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let s1 = base.join("Model-00001-of-00002.gguf");
        let s2 = base.join("Model-00002-of-00002.gguf");
        let _ = std::fs::write(&s1, b"GGUF");
        let sh = base.join("01-llama.sh");
        let _ = std::fs::write(&sh, format!("#!/bin/sh\nllama-server -m \"{}\" --port 8092\n", s1.display()));

        // 缺少第 2 分片时应报分片不完整
        let err = check_script_health(&sh, ScriptKind::Llama);
        assert!(err.as_deref().is_some_and(|e| e.contains("00002")), "got: {:?}", err);

        // 补齐第 2 分片后应健康
        let _ = std::fs::write(&s2, b"GGUF");
        assert!(check_script_health(&sh, ScriptKind::Llama).is_none());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_estimate_gpu_weight_qwen4_excludes_ram_ngram_and_ple() {
        const GB: u64 = 1024 * 1024 * 1024;
        let base = std::path::PathBuf::from(if cfg!(windows) { r"E:\m\q4" } else { "/m/q4" });
        let s1 = base.join("Q4-IQ3_XXS-00001-of-00002.gguf").to_string_lossy().to_string();
        let s2 = base.join("Q4-IQ3_XXS-00002-of-00002.gguf").to_string_lossy().to_string();
        let ng = base.join("ngram").join("Q4-ngram-Q8_0.gguf").to_string_lossy().to_string();
        let (s1c, s2c, ngc) = (s1.clone(), s2.clone(), ng.clone());
        let sizes = move |p: &str| -> u64 {
            if p == s1c { 14 * GB } else if p == s2c || p == ngc { 20 * GB } else { 0 }
        };
        let m = model_store::LlamaModel {
            name: "Qwen4-35B-A3B-GSQ-RCO".into(),
            path: s1.clone(),
            arch: "qwen4exp".into(),
            ..Default::default()
        };
        let params = model_store::ModelParams {
            ple_gguf: s2.clone(),
            ngram: ng.clone(),
            shard: ng.clone(),
            kv_resident: "32768".into(),
            ..Default::default()
        };
        let (gpu_w, ram) = estimate_gpu_weight_bytes(&m, &params, 34 * GB, &sizes);
        assert_eq!(gpu_w, 14 * GB, "RAM 表不应计入显存权重");
        // PLE 分片2（s2，20GB）与独立 ngram 表（ng，20GB）是两个不同路径的文件，
        // 必须各自计入 RAM（不能再按「字节数相等」判镜像导致 RAM 低估）。
        assert_eq!(ram, 40 * GB, "PLE 分片2 + 独立 ngram 表各 20GB 都应计入 RAM");
        // 128K ctx + int8 KV + kv-resident 32K：KV 只按常驻 token 计
        let kv_tok = effective_kv_vram_tokens(true, 131072, "32768");
        assert_eq!(kv_tok, 32768);
        let (_, _, tot) = script::estimate_vram_usage(gpu_w, 20 * 1024, kv_tok, "int8", 1, false);
        assert!(tot < 18 * GB + GB / 2, "估算应 <18.5GB，实际 {}", tot as f64 / GB as f64);
    }

    #[test]
    fn test_effective_kv_vram_tokens_and_moe_offload() {
        assert_eq!(effective_kv_vram_tokens(true, 131072, "32768"), 32768);
        assert_eq!(effective_kv_vram_tokens(true, 16384, "32768"), 16384);
        assert_eq!(effective_kv_vram_tokens(false, 131072, "32768"), 131072);
        assert_eq!(apply_moe_cpu_offload_weight(1000, "", 40), 1000);
        let w = apply_moe_cpu_offload_weight(1000, "40", 40);
        assert!(w < 300 && w > 200, "got {}", w);
        assert!(is_ram_table_companion_path("D:/x/Qwen4-ngram-Q8_0.gguf"));
        assert!(is_ram_table_companion_path("D:/x/foo-PLE-bf16.gguf"));
        assert!(!is_ram_table_companion_path("D:/x/sample-model.gguf"));
    }

    #[test]
    fn test_total_model_file_size_sharded_and_single() {
        let base = std::env::temp_dir().join(format!("ai-launcher-shard-sz-{}", std::process::id()));
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let single = base.join("single.gguf");
        let _ = std::fs::write(&single, b"123456");
        assert_eq!(total_model_file_size(&single), 6);
        assert_eq!(total_model_file_size(&base.join("missing.gguf")), 0);
        assert!(check_gguf_shards(&single).is_none());

        let s1 = base.join("Big-00001-of-00003.gguf");
        let s2 = base.join("Big-00002-of-00003.gguf");
        let s3 = base.join("Big-00003-of-00003.gguf");
        let _ = std::fs::write(&s1, vec![b'a'; 10]);
        let _ = std::fs::write(&s3, vec![b'c'; 30]);
        let st_missing = check_gguf_shards(&s1).unwrap();
        assert_eq!(st_missing.total, 3);
        assert_eq!(st_missing.present, 2);
        assert_eq!(st_missing.missing, vec![2]);
        assert_eq!(format_missing_shards(&st_missing.missing), "00002");

        let _ = std::fs::write(&s2, vec![b'b'; 20]);
        assert_eq!(total_model_file_size(&s1), 60);
        let st_ok = check_gguf_shards(&s1).unwrap();
        assert!(st_ok.missing.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_recommend_optimal_params_tiers() {
        let base = model_store::ModelParams {
            api_key: "sk-keep".into(),
            ..Default::default()
        };
        let meta = script::GgufMeta {
            expert_count: 128,
            block_count: 48,
            ..Default::default()
        };
        // 8GB 模型在 24GB 显存上（宽裕）
        let (p_llama, _) = super::recommend_optimal_params(
            &base,
            8 * 1024 * 1024 * 1024,
            false,
            Some(&meta),
            24.0,
            false,
        );
        assert_eq!(p_llama.api_key, "sk-keep");
        assert_eq!(p_llama.ctx, "131072");
        assert_eq!(p_llama.kv, "q8_0");
        assert_eq!(p_llama.ngl, "99");

        // 22GB MoE 模型在 20GB 显存上（紧张 -> 开启 --fit + n_cpu_moe + 视觉切 CPU）
        let (p_tight, _) = super::recommend_optimal_params(
            &base,
            22 * 1024 * 1024 * 1024,
            true,
            Some(&meta),
            20.0,
            false,
        );
        assert_eq!(p_tight.fit, "on");
        assert_eq!(p_tight.kv, "q4_0");
        assert_eq!(p_tight.vision, "cpu");
        assert!(!p_tight.n_cpu_moe.is_empty());

        // Strata 14GB 模型在 24GB 显存上
        let (p_strata, _) = super::recommend_optimal_params(
            &base,
            14 * 1024 * 1024 * 1024,
            false,
            Some(&meta),
            24.0,
            true,
        );
        assert_eq!(p_strata.ctx, "128k");
        assert_eq!(p_strata.kv, "int8");
        assert_eq!(p_strata.turbo, "turbo");
    }

    #[test]
    fn test_mixed_case_shard_and_sum_distinct_ram_tables() {
        let parsed = super::parse_gguf_shard_parts("Model-00001-Of-00002.gguf").unwrap();
        assert_eq!(parsed.0, "Model");
        assert_eq!(parsed.1, 1);
        assert_eq!(parsed.2, 2);

        let m = model_store::LlamaModel {
            name: "Qwen4".into(),
            path: "E:/models/qwen4.gguf".into(),
            ..Default::default()
        };
        let params = model_store::ModelParams {
            ple_gguf: "E:/models/ple.gguf".into(),
            ngram: "E:/models/ngram.gguf".into(),
            ..Default::default()
        };
        let (_, ram) = estimate_gpu_weight_bytes(&m, &params, 10_000, |p| {
            if p.contains("ple") { 3_000 } else if p.contains("ngram") { 4_000 } else { 0 }
        });
        assert_eq!(ram, 7_000, "两个不同内存常驻伴随表应累加而非取 max");

        // Bug 1 回归：畸形 GGUF (block_count = 1 或 2) + 显存不足不得在 f64::clamp panic
        let tiny_meta = script::GgufMeta {
            expert_count: 32,
            block_count: 2,
            ..Default::default()
        };
        let (p_safe, _) = super::recommend_optimal_params(
            &model_store::ModelParams::default(),
            30 * 1024 * 1024 * 1024,
            false,
            Some(&tiny_meta),
            8.0,
            false,
        );
        assert_eq!(p_safe.fit, "on");
        assert!(p_safe.n_cpu_moe.is_empty());

        // Bug 2 回归：ctx_label_tokens 遇极大输入不得溢出 panic / 回绕
        assert_eq!(script::ctx_label_tokens("99999999999999999999k"), None);
        assert_eq!(script::ctx_label_tokens("18014398509481984k"), None);
        assert_eq!(script::ctx_label_tokens("128k").as_deref(), Some("131072"));
    }

    #[test]
    fn test_is_safe_browser_url_rejects_malformed_hosts() {
        let ok_local = format!("{}://127.0.0.1:8080/v1", "http");
        let bad_port_only = format!("{}://:8080/test", "http");
        let bad_backslash = format!("{}://bad\\host/path", "http");
        let bad_scheme = format!("{}://127.0.0.1/file", "ftp");
        assert!(super::is_safe_browser_url(&ok_local));
        assert!(!super::is_safe_browser_url(&bad_port_only));
        assert!(!super::is_safe_browser_url(&bad_backslash));
        assert!(!super::is_safe_browser_url(&bad_scheme));
        assert!(!super::is_safe_browser_url("not-a-url"));
    }

    #[test]
    fn test_estimate_gpu_weight_bytes_with_resolved_shards() {
        let m = model_store::LlamaModel {
            name: "Synthetic".into(),
            path: "X:/nonexistent/Model-00001-of-00003.gguf".into(),
            ..Default::default()
        };
        let params = model_store::ModelParams::default();
        let resolved = script::ResolvedShardSummary {
            total: 3,
            present: 3,
            reused: 1,
            manual: 1,
            missing: Vec::new(),
            broken_manual: Vec::new(),
            shards: vec![
                script::ResolvedShard {
                    index: 1,
                    total: 3,
                    expected_filename: "Model-00001-of-00003.gguf".into(),
                    source: script::ShardSource::Local,
                    path: Some("X:/nonexistent/Model-00001-of-00003.gguf".into()),
                    candidates: Vec::new(),
                },
                script::ResolvedShard {
                    index: 2,
                    total: 3,
                    expected_filename: "Model-00002-of-00003.gguf".into(),
                    source: script::ShardSource::AutoReused,
                    path: Some("X:/shared/Model-00002-of-00003.gguf".into()),
                    candidates: Vec::new(),
                },
                script::ResolvedShard {
                    index: 3,
                    total: 3,
                    expected_filename: "Model-00003-of-00003.gguf".into(),
                    source: script::ShardSource::Manual,
                    path: Some("X:/shared/Model-PLE-table.gguf".into()),
                    candidates: Vec::new(),
                },
            ],
        };
        let (gpu_w, ram_tbl) = super::estimate_gpu_weight_bytes_with_resolved(
            &m,
            &params,
            5_000,
            Some(&resolved),
            |p| {
                if p.contains("00002-of-00003") {
                    2_500
                } else if p.contains("PLE") {
                    1_200
                } else {
                    0
                }
            },
        );
        assert_eq!(gpu_w, 7_500);
        assert_eq!(ram_tbl, 1_200);
    }
}
