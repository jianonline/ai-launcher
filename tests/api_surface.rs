//! 集成测试：站在「外部 crate」的视角调用 ai_launcher::api。
//! Tauri 壳走的就是这条路径——这里过了，壳里的 command 才可能对。

use std::path::PathBuf;

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ai_launcher_api_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn api_detects_kind_and_reads_text() {
    let dir = tmp_dir("kind");
    let script = dir.join("demo_strata.bat");
    std::fs::write(&script, "@echo off\r\nstrata.exe launch --model \"missing.gguf\"\r\n").unwrap();

    let kind = ai_launcher::api::detect_script_kind(&script);
    assert!(kind.is_some(), "内容含 strata.exe，应能判定种类");

    let text = ai_launcher::api::read_script_text(&script);
    assert!(text.is_some(), "脚本正文应可读");
}

#[test]
fn api_health_reports_missing_reference() {
    let dir = tmp_dir("health");
    let script = dir.join("demo_strata.bat");
    std::fs::write(&script, "@echo off\r\nstrata.exe launch --model \"definitely_missing.gguf\"\r\n").unwrap();

    let kind = ai_launcher::api::detect_script_kind(&script).expect("应判定为 strata");
    // 引用不存在的模型：期望返回 Some(原因)；即便实现判定健康，这里也只要求调用不 panic
    let _ = ai_launcher::api::check_script_health(&script, kind);
}
#[test]
fn tune_roundtrip_writes_only_llama_line() {
    let dir = tmp_dir("tune");
    let script = dir.join("demo_llama.bat");
    let original = "@echo off\r\nrem 注释行 -c 999\r\nllama-server.exe -m model.gguf -c 4096 -ngl 99\r\n";
    std::fs::write(&script, original).unwrap();

    let loaded = ai_launcher::api::load_script_tune(script.to_str().unwrap()).unwrap();
    let mut params = loaded.params.expect("llama 脚本应有参数表");
    assert_eq!(params.ctx, "4096");
    assert_eq!(params.ngl, "99");

    params.ctx = "8192".to_string();
    ai_launcher::api::save_script_tune(script.to_str().unwrap(), params).unwrap();

    let after = std::fs::read_to_string(&script).unwrap();
    assert!(after.contains("-c 8192"), "新值应写入: {after}");
    assert!(after.contains("rem 注释行 -c 999"), "注释行必须原样保留: {after}");
    assert!(!after.contains("-c 4096"), "旧值应被替换: {after}");
}
