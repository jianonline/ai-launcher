//! GGUF 元数据、llama.cpp 启动参数、伴随权重发现与场景预设单元测试。

#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::{launch, process, tune};
use super::test_tmp_dir;


#[test]
fn test_match_model_in_procs_empty_and_strata() {
    let llama_m = crate::model_store::LlamaModel {
        name: "Qwen".to_string(),
        path: "/models/qwen-q4.gguf".to_string(),
        engine: "llama".to_string(),
        ..Default::default()
    };
    // 冷启动进程快照为空时不得误判为运行中
    assert!(!process::match_model_in_procs(&llama_m, 100, "", true));
    assert!(process::match_model_in_procs(
        &llama_m,
        100,
        "100|llama-server|llama-server -m /models/qwen-q4.gguf --port 8092\n",
        false
    ));
    assert!(!process::match_model_in_procs(
        &llama_m,
        100,
        "100|llama-server|llama-server -m /models/other.gguf --port 8092\n",
        false
    ));

    // Strata 直启：监听进程为 python serve.server，命令行不含模型文件名
    let strata_m = crate::model_store::LlamaModel {
        name: "Inkling".to_string(),
        path: "/models/inkling.strata".to_string(),
        engine: "strata".to_string(),
        ..Default::default()
    };
    let strata_procs = "200|python.exe|python.exe -m serve.server --engine strata --port 8192\n";
    assert!(process::match_model_in_procs(
        &strata_m,
        200,
        strata_procs,
        true
    ));
    assert!(!process::match_model_in_procs(
        &strata_m,
        200,
        strata_procs,
        false
    ));
    // 端口被无关进程占用时返回 false
    assert!(!process::match_model_in_procs(
        &strata_m,
        300,
        "300|node.exe|node.exe server.js\n",
        true
    ));
}

#[test]
fn test_llama_modern_params_and_negative_values() {
    let script = concat!(
        "#!/bin/bash\n",
        "llama-server -m model.gguf --cache-ram -1 --reasoning-budget -1 ",
        "--reasoning-format deepseek --reasoning-effort high ",
        "--fit on --fit-target 2048 --fit-ctx 16384 ",
        "--cache-reuse 256 --no-kv-unified --context-shift\n",
    );
    let parsed = TuneParams::from_content(script);
    assert_eq!(parsed.cache_ram, "-1");
    assert_eq!(parsed.reasoning_budget, "-1");
    assert_eq!(parsed.reasoning_format, "deepseek");
    assert_eq!(parsed.reasoning_effort, "high");
    assert_eq!(parsed.fit, "on");
    assert_eq!(parsed.fit_target, "2048");
    assert_eq!(parsed.fit_ctx, "16384");
    assert_eq!(parsed.cache_reuse, "256");
    assert_eq!(parsed.kv_unified, "off");
    assert_eq!(parsed.context_shift, "on");

    // 翻转三态开关并修改思考预算为 1024
    let mut next = parsed.clone();
    next.reasoning_budget = "1024".to_string();
    next.reasoning_format = "auto".to_string();
    next.reasoning_effort = "medium".to_string();
    next.kv_unified = "on".to_string();
    next.context_shift = "off".to_string();
    let updated = apply_tune(script, &next);
    assert!(updated.contains("--reasoning-budget 1024"), "{updated}");
    assert!(updated.contains("--reasoning-format auto"), "{updated}");
    assert!(updated.contains("--reasoning-effort medium"), "{updated}");
    assert!(updated.contains("--kv-unified") && !updated.contains("--no-kv-unified"), "{updated}");
    assert!(updated.contains("--no-context-shift"), "{updated}");
    let reparsed = TuneParams::from_content(&updated);
    assert_eq!(reparsed.reasoning_budget, "1024");
    assert_eq!(reparsed.kv_unified, "on");
    assert_eq!(reparsed.context_shift, "off");
}

#[test]
fn test_format_model_launch_command() {
    let mut m = crate::model_store::LlamaModel {
        name: "qwen-test".into(),
        path: r"D:\My Models\qwen.gguf".into(),
        mmproj: r"D:\Vision\mmproj.gguf".into(),
        port: "8092".into(),
        engine: "llama".into(),
        ..Default::default()
    };
    m.params.ctx = "16384".into();
    m.params.ngl = "99".into();
    let cmd = format_model_launch_command(r"D:\llama", "", &m, None);
    assert!(cmd.contains("llama-server"));
    let expected_quoted = if cfg!(windows) {
        r#""D:\My Models\qwen.gguf""#
    } else {
        r#"'D:\My Models\qwen.gguf'"#
    };
    assert!(cmd.contains(expected_quoted), "cmd={cmd}");
    assert!(cmd.contains("--mmproj"));
    assert!(cmd.contains("--ctx-size 16384"));
}

#[test]
fn test_tune_params_custom_mmproj_roundtrip() {
    let base = "@echo off\r\nllama-server.exe -m model.gguf --ctx-size 8192\r\n";
    let mut p = TuneParams::from_content(base);
    assert_eq!(p.vision, "off");
    assert!(p.mmproj.is_empty());

    p.vision = "on".to_string();
    p.mmproj = r"D:\My Vision\mmproj-q8.gguf".to_string();
    let out = apply_tune(base, &p);
    assert!(out.contains(r#"--mmproj "D:\My Vision\mmproj-q8.gguf""#));

    let p2 = TuneParams::from_content(&out);
    assert_eq!(p2.vision, "on");
    assert_eq!(p2.mmproj, r"D:\My Vision\mmproj-q8.gguf");

    let mut p3 = p2;
    p3.vision = "off".to_string();
    let out_off = apply_tune(&out, &p3);
    let p4 = TuneParams::from_content(&out_off);
    assert_eq!(p4.vision, "off");
}

#[test]
fn test_port_matches_script_prevents_external_strata_false_positive() {
    let mk_strata = |num: &str, cfg: Option<&str>, model: Option<&str>| ModelScript {
        num: num.into(),
        name: format!("strata-{num}"),
        kind: ScriptKind::Strata,
        port: "8080".into(),
        path: PathBuf::from(format!("/scripts/strata/{num}-test.bat")),
        running: false,
        loading: false,
        model_files: Vec::new(),
        primary_model_path: None,
        strata_config: cfg.map(str::to_string),
        strata_model: model.map(str::to_string),
        strata_series: None,
    };

    let s1 = mk_strata("01", Some(r"D:\Strata\strata-qwen.json"), None);
    let s2 = mk_strata("02", Some(r"D:\Strata\strata-inkling.json"), None);
    let s3 = mk_strata("03", None, Some("qwen3.5-35b"));
    let s4 = mk_strata("04", None, None);

    // 场景 1：外部未导入脚本使用 strata-external.json 在同端口 8080 启动
    let ext_procs = "500|python.exe|\"C:\\py\\python.exe\" \"serve\\server.py\" --engine strata --config \"E:\\Other\\strata-external.json\" --port 8080\n";
    assert!(!process::port_matches_script(&s1, 500, ext_procs, false));
    assert!(!process::port_matches_script(&s2, 500, ext_procs, false));
    assert!(!process::port_matches_script(&s3, 500, ext_procs, false));
    assert!(!process::port_matches_script(&s4, 500, ext_procs, false));
    // 即便 s1 曾残留过旧的 owned 标记，--config 明确不同也不能串台
    assert!(!process::port_matches_script(&s1, 500, ext_procs, true));

    // 场景 2：真正运行 s2 的 strata-inkling.json -> 只命中 s2，不误点亮 s1/s3/s4
    let s2_procs = "501|python.exe|\"C:\\py\\python.exe\" \"serve\\server.py\" --engine strata --config \"D:\\Strata\\strata-inkling.json\" --port 8080\n";
    assert!(!process::port_matches_script(&s1, 501, s2_procs, false));
    assert!(process::port_matches_script(&s2, 501, s2_procs, false));
    assert!(!process::port_matches_script(&s3, 501, s2_procs, false));
    assert!(!process::port_matches_script(&s4, 501, s2_procs, false));

    // 场景 3：无 --config 的 s3（--model qwen3.5-35b），进程树中有对应模型 -> 命中 s3
    let s3_procs = concat!(
        "600|python.exe|python.exe -m serve.server --engine strata --port 8080\n",
        "601|strata.exe|strata.exe --native E:\\models\\qwen3.5-35b.gguf\n",
    );
    assert!(!process::port_matches_script(&s1, 600, s3_procs, false));
    assert!(process::port_matches_script(&s3, 600, s3_procs, false));
    assert!(!process::port_matches_script(&s4, 600, s3_procs, false));

    // 场景 4：Llama 外部脚本跑了另一个 gguf 在同端口 8092 -> 不误点亮已导入脚本
    let llama_s = ModelScript {
        num: "01".into(),
        name: "qwen".into(),
        kind: ScriptKind::Llama,
        port: "8092".into(),
        path: PathBuf::from("/scripts/llama/01-qwen.bat"),
        running: false,
        loading: false,
        model_files: vec!["qwen-32b.gguf".into()],
        primary_model_path: None,
        strata_config: None,
        strata_model: None,
        strata_series: None,
    };
    assert!(!process::port_matches_script(
        &llama_s,
        700,
        "700|llama-server.exe|llama-server.exe -m D:\\other-model.gguf --port 8092\n",
        false
    ));
    assert!(process::port_matches_script(
        &llama_s,
        701,
        "701|llama-server.exe|llama-server.exe -m D:\\qwen-32b.gguf --port 8092\n",
        false
    ));
}

#[test]
fn test_external_port_info_and_strict_model_matching() {
    let ext_procs = concat!(
        "801|python.exe|\"C:\\py\\python.exe\" \"serve\\server.py\" --engine strata --config \"E:\\Strata\\strata-iq3_xxs.json\" --port 8080\n",
        "802|nginx.exe|nginx.exe -c conf/nginx.conf\n",
    );
    let occ = process::external_port_info_from_pid(801, ext_procs).unwrap();
    assert_eq!(occ.pid, 801);
    assert_eq!(occ.name, "python.exe");
    assert_eq!(
        occ.strata_config,
        Some(PathBuf::from(r"E:\Strata\strata-iq3_xxs.json"))
    );

    let occ2 = process::external_port_info_from_pid(802, ext_procs).unwrap();
    assert_eq!(occ2.name, "nginx.exe");
    assert_eq!(occ2.strata_config, None);

    // 进程快照尚未包含该 PID 时仍返回 PID（name 为空）
    let occ3 = process::external_port_info_from_pid(999, ext_procs).unwrap();
    assert_eq!(occ3.pid, 999);
    assert!(occ3.name.is_empty());
    assert_eq!(occ3.strata_config, None);

    // Strata 模型库条目：当 PID 不在快照里且未由启动器拉起时，不得误判为运行中
    let strata_m = crate::model_store::LlamaModel {
        name: "Inkling".to_string(),
        path: "/models/inkling.strata".to_string(),
        engine: "strata".to_string(),
        ..Default::default()
    };
    assert!(!process::match_model_in_procs(
        &strata_m,
        999,
        ext_procs,
        false
    ));
    assert!(process::match_model_in_procs(
        &strata_m,
        999,
        ext_procs,
        true
    ));
    // 非 Strata 进程行即使含模型文件名也不得误判为 Strata 运行中
    let unrelated = "803|notepad.exe|notepad.exe inkling.strata\n801|python.exe|python.exe -m serve.server --engine strata --port 8080\n";
    assert!(!process::match_model_in_procs(
        &strata_m,
        801,
        unrelated,
        false
    ));
}

#[test]
fn test_strata_vision_projector_detection_and_find_mmproj() {
    // 1. 识别 .strata 与 .gguf 视觉文件，且不误伤主模型
    assert!(is_vision_projector_file(Path::new("mmproj-F16.gguf")));
    assert!(is_vision_projector_file(Path::new("mmproj-Qwen3.8-BF16.strata")));
    assert!(is_vision_projector_file(Path::new("Inkling-2-Mini-Vision-v2.strata")));
    assert!(is_vision_projector_file(Path::new("Inkling-2-Mini-Vision.strata")));
    assert!(is_vision_projector_file(Path::new("qwen-vl-proj.strata")));
    assert!(!is_vision_projector_file(Path::new("Inkling-2-Mini-SQ-20.strata")));
    assert!(!is_vision_projector_file(Path::new("Llama-3.2-11B-Vision-Instruct-SQ20.strata")));
    assert!(!is_vision_projector_file(Path::new("Qwen2.5-VL-7B-Q4_K_M.gguf")));

    // 2. 同目录自动匹配：.strata 模型优先匹配 .strata 视觉分片，.gguf 模型只匹配 .gguf mmproj
    let Some(td) = test_tmp_dir("strata_vision_auto") else {
        eprintln!("skip: 临时目录不可用");
        return;
    };
    let s_model = td.join("Inkling-2-Mini-SQ-20.strata");
    let s_vis = td.join("Inkling-2-Mini-Vision-v2.strata");
    let g_model = td.join("Qwen2.5-VL-7B.gguf");
    let g_vis = td.join("mmproj-Qwen2.5-VL-F16.gguf");
    std::fs::write(&s_model, b"x").unwrap();
    std::fs::write(&s_vis, b"x").unwrap();
    std::fs::write(&g_model, b"x").unwrap();
    std::fs::write(&g_vis, b"x").unwrap();

    let found_s = find_mmproj(&s_model.display().to_string()).expect("应匹配到 .strata 视觉文件");
    assert!(found_s.ends_with("Inkling-2-Mini-Vision-v2.strata"), "{found_s}");

    let found_g = find_mmproj(&g_model.display().to_string()).expect("应匹配到 .gguf 视觉文件");
    assert!(found_g.ends_with("mmproj-Qwen2.5-VL-F16.gguf"), "{found_g}");

    // 只有 .strata 视觉文件时，.gguf 模型不得误匹配不兼容的 .strata 视觉文件
    let _ = std::fs::remove_file(&g_vis);
    assert!(
        find_mmproj(&g_model.display().to_string()).is_none(),
        "gguf 模型不应自动关联 .strata 视觉文件"
    );

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_find_all_mmproj_returns_all_sorted_candidates() {
    let td = std::env::temp_dir().join(format!("ai_launcher_all_mm_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&td);
    std::fs::create_dir_all(&td).unwrap();

    let model = td.join("Qwen2.5-VL-7B.gguf");
    let mm1 = td.join("mmproj-Qwen2.5-VL-7B-f16.gguf");
    let mm2 = td.join("mmproj-other-q8_0.gguf");
    let vis_strata = td.join("Qwen2.5-VL-vision.strata");
    std::fs::write(&model, b"x").unwrap();
    std::fs::write(&mm1, b"x").unwrap();
    std::fs::write(&mm2, b"x").unwrap();
    std::fs::write(&vis_strata, b"x").unwrap();

    let all = find_all_mmproj(&model.display().to_string());
    assert_eq!(all.len(), 2, "gguf 模型应只返回同目录 2 个 .gguf 视觉候选: {:?}", all);
    assert!(all[0].ends_with("mmproj-Qwen2.5-VL-7B-f16.gguf"), "高重合度应排第一: {:?}", all);
    assert!(all[1].ends_with("mmproj-other-q8_0.gguf"));

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_build_llama_direct_args_ctx_and_kv_sanitization() {
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4-35B-A3B".to_string(),
        path: "/models/Qwen4-35B-A3B-Q4_K_M.gguf".to_string(),
        engine: "llama".to_string(),
        ..Default::default()
    };
    m.params.ctx = "64k".to_string();
    m.params.kv = "int8".to_string();
    m.params.jinja = true;
    m.params.reasoning = "on".to_string();
    m.params.reasoning_format = "deepseek".to_string();

    let args = launch::build_llama_direct_args(&m, "8092");
    let joined = args.join(" ");
    assert!(joined.contains("--ctx-size 65536"), "64k 应转为 65536: {joined}");
    assert!(joined.contains("-ctk q8_0 -ctv q8_0"), "int8 应映射为 q8_0: {joined}");
    assert!(joined.contains("--jinja"), "{joined}");
    assert!(joined.contains("--reasoning on"), "{joined}");
    assert!(joined.contains("--reasoning-format deepseek"), "{joined}");

    m.params.kv = "k8v4".to_string();
    let args2 = launch::build_llama_direct_args(&m, "8092");
    let joined2 = args2.join(" ");
    assert!(!joined2.contains("-ctk"), "不兼容的 k8v4 不应传给 llama-server: {joined2}");

    // Strata 侧也应清理不兼容的 llama kv
    let mut ms = crate::model_store::LlamaModel {
        name: "Strata-Qwen4".to_string(),
        path: "/models/qwen4.strata".to_string(),
        engine: "strata".to_string(),
        ..Default::default()
    };
    ms.params.kv = "q8_0".to_string();
    let s_args = launch::build_strata_direct_args(&ms, "8192", false);
    assert!(s_args.join(" ").contains("--kv int8"), "{s_args:?}");
    ms.params.kv = "bf16".to_string();
    let s_args2 = launch::build_strata_direct_args(&ms, "8192", false);
    assert!(!s_args2.iter().any(|a| a == "--kv"), "{s_args2:?}");
}

#[test]
fn test_read_gguf_meta_moe_and_chat_template() {
    let Some(td) = test_tmp_dir("gguf_moe") else {
        eprintln!("skip: 临时目录不可用");
        return;
    };
    let p = td.join("qwen4-moe.gguf");
    let mut buf = Vec::new();
    let push_str = |b: &mut Vec<u8>, s: &str| {
        b.extend_from_slice(&(s.len() as u64).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    };
    buf.extend_from_slice(b"GGUF");
    buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
    buf.extend_from_slice(&0u64.to_le_bytes()); // n_tensors = 0
    buf.extend_from_slice(&6u64.to_le_bytes()); // n_kv = 6

    // 1. general.architecture = "qwen4moe"
    push_str(&mut buf, "general.architecture");
    buf.extend_from_slice(&8u32.to_le_bytes()); // GGUF_TYPE_STRING
    push_str(&mut buf, "qwen4moe");

    // 2. qwen4moe.block_count = 48
    push_str(&mut buf, "qwen4moe.block_count");
    buf.extend_from_slice(&4u32.to_le_bytes()); // GGUF_TYPE_UINT32
    buf.extend_from_slice(&48u32.to_le_bytes());

    // 3. qwen4moe.attention.head_count = 32
    push_str(&mut buf, "qwen4moe.attention.head_count");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&32u32.to_le_bytes());

    // 4. qwen4moe.expert_count = 128
    push_str(&mut buf, "qwen4moe.expert_count");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&128u32.to_le_bytes());

    // 5. qwen4moe.expert_used_count = 8
    push_str(&mut buf, "qwen4moe.expert_used_count");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&8u32.to_le_bytes());

    // 6. tokenizer.chat_template
    push_str(&mut buf, "tokenizer.chat_template");
    buf.extend_from_slice(&8u32.to_le_bytes());
    push_str(&mut buf, "{% for m in messages %}{% endfor %}");

    std::fs::write(&p, &buf).unwrap();
    let meta = read_gguf_meta(&p.display().to_string()).expect("应解析出 GGUF MoE 元数据");
    assert_eq!(meta.arch, "qwen4moe");
    assert_eq!(meta.block_count, 48);
    assert_eq!(meta.head_count, 32);
    assert_eq!(meta.expert_count, 128);
    assert_eq!(meta.expert_used_count, 8);
    assert!(meta.has_chat_template);

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_read_gguf_meta_extended_attributes_and_file_type() {
    assert_eq!(gguf_file_type_name(15), Some("Q4_K_M"));
    assert_eq!(gguf_file_type_name(30), Some("IQ4_XS"));
    assert_eq!(gguf_file_type_name(32), Some("BF16"));
    assert_eq!(gguf_file_type_name(38), Some("MXFP4_MOE"));
    assert_eq!(gguf_file_type_name(9999), None);

    let Some(td) = test_tmp_dir("gguf_ext") else {
        eprintln!("skip: 临时目录不可用");
        return;
    };
    let p = td.join("qwen3-ext.gguf");
    let mut buf = Vec::new();
    let push_str = |b: &mut Vec<u8>, s: &str| {
        b.extend_from_slice(&(s.len() as u64).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    };
    buf.extend_from_slice(b"GGUF");
    buf.extend_from_slice(&3u32.to_le_bytes());
    buf.extend_from_slice(&291u64.to_le_bytes()); // n_tensors
    buf.extend_from_slice(&13u64.to_le_bytes()); // n_kv

    // 1. general.name
    push_str(&mut buf, "general.name");
    buf.extend_from_slice(&8u32.to_le_bytes());
    push_str(&mut buf, "Qwen3-8B-Instruct");

    // 2. general.architecture
    push_str(&mut buf, "general.architecture");
    buf.extend_from_slice(&8u32.to_le_bytes());
    push_str(&mut buf, "qwen3");

    // 3. general.size_label
    push_str(&mut buf, "general.size_label");
    buf.extend_from_slice(&8u32.to_le_bytes());
    push_str(&mut buf, "8B");

    // 4. general.file_type = 15 (Q4_K_M)
    push_str(&mut buf, "general.file_type");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&15u32.to_le_bytes());

    // 5. general.organization
    push_str(&mut buf, "general.organization");
    buf.extend_from_slice(&8u32.to_le_bytes());
    push_str(&mut buf, "Qwen");

    // 6. general.license
    push_str(&mut buf, "general.license");
    buf.extend_from_slice(&8u32.to_le_bytes());
    push_str(&mut buf, "apache-2.0");

    // 7. qwen3.block_count = 36 (i32)
    push_str(&mut buf, "qwen3.block_count");
    buf.extend_from_slice(&5u32.to_le_bytes());
    buf.extend_from_slice(&36i32.to_le_bytes());

    // 8. qwen3.attention.head_count = 32
    push_str(&mut buf, "qwen3.attention.head_count");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&32u32.to_le_bytes());

    // 9. qwen3.embedding_length = 4096
    push_str(&mut buf, "qwen3.embedding_length");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&4096u32.to_le_bytes());

    // 10. qwen3.feed_forward_length = 12288
    push_str(&mut buf, "qwen3.feed_forward_length");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&12288u32.to_le_bytes());

    // 11. qwen3.rope.freq_base = 1_000_000.0 (f32)
    push_str(&mut buf, "qwen3.rope.freq_base");
    buf.extend_from_slice(&6u32.to_le_bytes());
    buf.extend_from_slice(&1_000_000.0f32.to_le_bytes());

    // 12. qwen3.attention.sliding_window = 4096
    push_str(&mut buf, "qwen3.attention.sliding_window");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&4096u32.to_le_bytes());

    // 13. tokenizer.ggml.tokens = ["a", "b", "c"] (array of 3 strings)
    push_str(&mut buf, "tokenizer.ggml.tokens");
    buf.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
    buf.extend_from_slice(&8u32.to_le_bytes()); // STRING
    buf.extend_from_slice(&3u64.to_le_bytes()); // len = 3
    push_str(&mut buf, "a");
    push_str(&mut buf, "b");
    push_str(&mut buf, "c");

    std::fs::write(&p, &buf).unwrap();
    let meta = read_gguf_meta(&p.display().to_string()).expect("应解析出完整 GGUF 扩展属性");
    assert_eq!(meta.name, "Qwen3-8B-Instruct");
    assert_eq!(meta.arch, "qwen3");
    assert_eq!(meta.size_label, "8B");
    assert_eq!(meta.quant_name(), Some("Q4_K_M"));
    assert_eq!(meta.organization, "Qwen");
    assert_eq!(meta.license, "apache-2.0");
    assert_eq!(meta.block_count, 36);
    assert_eq!(meta.head_count, 32);
    assert_eq!(meta.embedding_length, 4096);
    assert_eq!(meta.feed_forward_length, 12288);
    assert!((meta.rope_freq_base - 1_000_000.0).abs() < 1.0);
    assert_eq!(meta.sliding_window, 4096);
    assert_eq!(meta.vocab_size, 3);
    assert_eq!(meta.tensor_count, 291);

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_qwen4_companions_auxiliary_filter_and_vram_estimate() {
    assert!(is_auxiliary_model_file(Path::new("Qwen4-35B-A3B-PLE-Q8_0.gguf")));
    assert!(is_auxiliary_model_file(Path::new("Qwen4-35B-A3B-MTP.strata")));
    assert!(is_auxiliary_model_file(Path::new("Qwen4-35B-A3B-ngram-q8.gguf")));
    assert!(is_auxiliary_model_file(Path::new("Qwen4-35B-A3B-ngrm.bin")));
    assert!(!is_auxiliary_model_file(Path::new("Qwen4-35B-A3B-Balanced.strata")));
    assert!(!is_auxiliary_model_file(Path::new("Qwen4-35B-A3B-Q4_K_M.gguf")));

    let Some(td) = test_tmp_dir("qwen4_comp") else {
        eprintln!("skip: 临时目录不可用");
        return;
    };
    let main_m = td.join("Qwen4-35B-A3B-Balanced.strata");
    let ple = td.join("Qwen4-35B-A3B-PLE-Q8_0.gguf");
    let mtp = td.join("Qwen4-35B-A3B-MTP.strata");
    let ngram = td.join("Qwen4-35B-A3B-ngrm-Q8.gguf");
    let tok_dir = td.join("tokenizer");
    std::fs::write(&main_m, b"x").unwrap();
    std::fs::write(&ple, b"x").unwrap();
    std::fs::write(&mtp, b"x").unwrap();
    std::fs::write(&ngram, b"x").unwrap();
    std::fs::create_dir_all(&tok_dir).unwrap();
    std::fs::write(tok_dir.join("tokenizer.json"), b"{}").unwrap();

    let comps = find_model_companions(&main_m.display().to_string());
    assert!(!comps.is_empty());
    assert_eq!(comps.ple_gguf.as_deref(), Some(ple.to_string_lossy().as_ref()));
    assert_eq!(comps.mtp.as_deref(), Some(mtp.to_string_lossy().as_ref()));
    assert_eq!(comps.ngram.as_deref(), Some(ngram.to_string_lossy().as_ref()));
    assert_eq!(comps.tokenizer.as_deref(), Some(tok_dir.to_string_lossy().as_ref()));

    // Strata JSON 配置中的 --ngram 往返与组件存在性检查
    let cfg = td.join("strata-qwen4.json");
    let missing_vis = td.join("missing-vision.strata");
    let raw = serde_json::json!({
        "args": [
            "--model", main_m.display().to_string(),
            "--ple-gguf", ple.display().to_string(),
            "--ngram", ngram.display().to_string(),
            "--vision", missing_vis.display().to_string()
        ],
        "qwen4_mtp": mtp.display().to_string(),
        "tokenizer": tok_dir.display().to_string(),
        "ui_vision_enabled": true
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw).unwrap()).unwrap();
    let extra = load_strata_extra_from_config(&cfg).expect("应读取到 ngram");
    assert_eq!(extra.ngram, ngram.display().to_string());
    let mut extra2 = extra.clone();
    extra2.ngram = ple.display().to_string();
    save_strata_extra_to_config(&cfg, &extra2).unwrap();
    assert_eq!(
        load_strata_extra_from_config(&cfg).unwrap().ngram,
        ple.display().to_string()
    );

    let list = load_strata_config_companions(&cfg);
    assert!(list.iter().any(|(l, _, ok)| l == "模型" && *ok));
    assert!(list.iter().any(|(l, _, ok)| l == "PLE" && *ok));
    assert!(list.iter().any(|(l, _, ok)| l == "MTP" && *ok));
    assert!(list.iter().any(|(l, _, ok)| l == "N-gram" && *ok));
    assert!(list.iter().any(|(l, _, ok)| l == "视觉" && !*ok));
    assert!(list.iter().any(|(l, _, ok)| l == "Tokenizer" && *ok));

    // 实时显存预估：q8_0 KV 约 f16 一半，q4_0 约 1/4，kv_unified 共享槽位不倍增
    let (w, kv_f16, tot_f16) = estimate_vram_usage(8_000_000_000, 131_072, 8192, "f16", 1, false);
    let (_, kv_q8, _) = estimate_vram_usage(8_000_000_000, 131_072, 8192, "q8_0", 1, false);
    let (_, kv_q4, _) = estimate_vram_usage(8_000_000_000, 131_072, 8192, "q4_0", 1, false);
    let (_, kv_p4, _) = estimate_vram_usage(8_000_000_000, 131_072, 8192, "f16", 4, false);
    let (_, kv_p4_uni, _) = estimate_vram_usage(8_000_000_000, 131_072, 8192, "f16", 4, true);
    assert_eq!(w, 8_800_000_000);
    assert!(tot_f16 > w + kv_f16);
    assert!(kv_q8 < kv_f16 && kv_q4 < kv_q8);
    assert_eq!(kv_p4, kv_f16 * 4);
    assert_eq!(kv_p4_uni, kv_f16);

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_qwen4_llama_bat_var_expansion_shard_and_mtp() {
    let bat = "@echo off\r\n\
set \"LLAMA=D:\\llama-b12977\"\r\n\
set \"MODEL=E:\\Moden\\models\\Qwen4-35B-A3B-GSQ-RCO\\Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf\"\r\n\
set \"NGRAM=E:\\Moden\\models\\Qwen4-35B-A3B-GSQ-RCO\\ngram\\Qwen4-35B-A3B-ngram-Q8_0.gguf\"\r\n\
set \"MMPROJ=E:\\Moden\\models\\Qwen4-35B-A3B-GSQ-RCO\\mmproj-Qwen4-35B-A3B-BF16.gguf\"\r\n\
\"%LLAMA%\\llama-server.exe\" ^\r\n\
  -m \"%MODEL%\" --shard \"%NGRAM%\" --mmproj \"%MMPROJ%\" ^\r\n\
  -c 131072 -ngl 99 -ctk q8_0 -ctv q8_0 -b 2048 -ub 256 ^\r\n\
  --spec-type draft-mtp --spec-draft-n-max 3 ^\r\n\
  --host 127.0.0.1 --port 8080\r\n";

    let tp = TuneParams::from_content(bat);
    assert_eq!(tp.vision, "on");
    assert_eq!(
        tp.mmproj,
        r"E:\Moden\models\Qwen4-35B-A3B-GSQ-RCO\mmproj-Qwen4-35B-A3B-BF16.gguf"
    );
    assert_eq!(
        tp.shard,
        r"E:\Moden\models\Qwen4-35B-A3B-GSQ-RCO\ngram\Qwen4-35B-A3B-ngram-Q8_0.gguf"
    );
    assert_eq!(tp.spec_type, "draft-mtp");
    assert_eq!(tp.spec_draft_n_max, "3");
    assert_eq!(tp.ctx, "131072");

    // 未改 mmproj/shard 时保留 %MMPROJ% / %NGRAM% 变量引用不被硬编码覆盖
    let unchanged = apply_tune(bat, &tp);
    assert!(unchanged.contains("--mmproj \"%MMPROJ%\""));
    assert!(unchanged.contains("--shard \"%NGRAM%\""));

    // 修改 mmproj 路径、投机步数，并新增原本不存在的 --jinja / --cache-reuse 256（验证多行 ^ 续行插入不破坏 cmd 续行）
    let mut tp2 = tp.clone();
    tp2.mmproj = r"E:\Other\mmproj-v2.gguf".into();
    tp2.spec_draft_n_max = "4".into();
    tp2.jinja = true;
    tp2.cache_reuse = "256".into();
    let updated = apply_tune(bat, &tp2);
    assert!(updated.contains("set \"MMPROJ=E:\\Other\\mmproj-v2.gguf\""));
    assert!(updated.contains("--mmproj \"%MMPROJ%\""));
    assert!(updated.contains("--spec-draft-n-max 4"));
    assert!(updated.contains("--jinja"));
    assert!(updated.contains("--cache-reuse 256"));
    // 确认续行符 ^ 仍在行尾而非被参数挤到中间
    for line in updated.lines() {
        let t = line.trim_end();
        if t.contains('^') {
            assert!(t.ends_with('^'), "续行符 ^ 必须保持在行尾: {}", t);
        }
    }
    assert_eq!(TuneParams::from_content(&updated).mmproj, r"E:\Other\mmproj-v2.gguf");
}

#[test]
fn test_direct_args_shard_mtp_and_strata_companions() {
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4".into(),
        path: "E:/models/Qwen4-00001-of-00002.gguf".into(),
        ..Default::default()
    };
    m.params.shard = "E:/models/ngram/Qwen4-ngram-Q8_0.gguf".into();
    m.params.spec_type = "draft-mtp".into();
    m.params.spec_draft_n_max = "3".into();
    let args = launch::build_llama_direct_args(&m, "8080");
    assert!(args.windows(2).any(|w| w == ["--shard", "E:/models/ngram/Qwen4-ngram-Q8_0.gguf"]));
    assert!(args.windows(2).any(|w| w == ["--spec-type", "draft-mtp"]));
    assert!(args.windows(2).any(|w| w == ["--spec-draft-n-max", "3"]));

    let mut ms = crate::model_store::LlamaModel {
        name: "Qwen4-Strata".into(),
        path: "E:/models/Qwen4.strata".into(),
        ..Default::default()
    };
    // strata launch CLI 不接受 --ple-gguf / --ngram，即使旧 models.json 里存了路径也不能透传
    ms.params.ple_gguf = "E:/models/Qwen4-PLE-Q8_0.gguf".into();
    ms.params.ngram = "E:/models/ngram/Qwen4-ngram-Q8_0.gguf".into();
    let sargs = launch::build_strata_direct_args(&ms, "8081", false);
    assert!(!sargs.iter().any(|a| a == "--ple-gguf" || a == "--ngram"), "{sargs:?}");
}

#[test]
fn test_llama_b13559_load_mode_fp8_and_removed_draft_max() {
    // 1) build_llama_direct_args: --load-mode 替代已移除的 --no-mmap / --mlock，fp8 映射为原生 f8_e4m3
    let mut m = crate::model_store::LlamaModel {
        name: "B13559".into(),
        path: "E:/models/test.gguf".into(),
        ..Default::default()
    };
    m.params.kv = "fp8".into();
    m.params.no_mmap = true;
    m.params.mlock = false;
    let a1 = launch::build_llama_direct_args(&m, "8092");
    assert!(a1.windows(2).any(|w| w == ["-ctk", "f8_e4m3"]), "{a1:?}");
    assert!(a1.windows(2).any(|w| w == ["-ctv", "f8_e4m3"]), "{a1:?}");
    assert!(a1.windows(2).any(|w| w == ["-fa", "on"]), "{a1:?}");
    assert!(a1.windows(2).any(|w| w == ["--load-mode", "none"]), "{a1:?}");
    assert!(!a1.iter().any(|x| x == "--no-mmap" || x == "--mlock"), "{a1:?}");

    m.params.no_mmap = false;
    m.params.mlock = true;
    let a2 = launch::build_llama_direct_args(&m, "8092");
    assert!(a2.windows(2).any(|w| w == ["--load-mode", "mmap+mlock"]), "{a2:?}");

    m.params.no_mmap = true;
    m.params.mlock = true;
    let a3 = launch::build_llama_direct_args(&m, "8092");
    assert!(a3.windows(2).any(|w| w == ["--load-mode", "mlock"]), "{a3:?}");

    // 2) apply_tune: 自动将旧脚本 --no-mmap / --mlock / --draft-max 迁移到 --load-mode / --spec-draft-n-max
    let legacy = "llama-server -m m.gguf --no-mmap --mlock --draft-max 4 --port 8092\n";
    let parsed = TuneParams::from_content(legacy);
    assert!(parsed.no_mmap && parsed.mlock);
    assert_eq!(parsed.spec_draft_n_max, "4");
    let migrated = apply_tune(legacy, &parsed);
    assert!(migrated.contains("--load-mode mlock"), "{migrated}");
    assert!(!migrated.contains("--no-mmap"), "{migrated}");
    assert!(!migrated.contains("--mlock "), "{migrated}");
    assert!(migrated.contains("--spec-draft-n-max 4"), "{migrated}");
    assert!(!migrated.contains("--draft-max"), "{migrated}");

    // 3) 解析 -lm / --load-mode 并保留显式 dio
    let dio_cmd = "llama-server -m m.gguf -lm dio --port 8092\n";
    let dio_tp = TuneParams::from_content(dio_cmd);
    assert!(!dio_tp.no_mmap && !dio_tp.mlock);
    let dio_out = apply_tune(dio_cmd, &dio_tp);
    assert!(dio_out.contains("-lm dio"), "未改动时应保留显式 -lm dio: {dio_out}");

    // 4) 显存估算：f8_e4m3 按 1 byte/elem (f16 的 1/2)
    let (_, kv_f16, _) = estimate_vram_usage(0, 1024, 1000, "f16", 1, false);
    let (_, kv_fp8, _) = estimate_vram_usage(0, 1024, 1000, "f8_e4m3", 1, false);
    assert_eq!(kv_fp8 * 2, kv_f16);

    // 5) 新增 b13559 开关：moe_cache_fit / cache_disk / kv_unified_preempt / cache_idle_slots / no_chat_input_special
    m.params.moe_cache_fit = true;
    m.params.cache_disk = "D:/cache".into();
    m.params.cache_disk_max_size = "8192".into();
    m.params.cache_disk_min_tokens = "256".into();
    m.params.kv_unified_preempt = "on".into();
    m.params.cache_idle_slots = "off".into();
    m.params.no_chat_input_special = true;
    let a4 = launch::build_llama_direct_args(&m, "8092");
    assert!(a4.iter().any(|x| x == "--moe-cache-fit"), "{a4:?}");
    assert!(a4.windows(2).any(|w| w == ["--cache-disk", "D:/cache"]), "{a4:?}");
    assert!(a4.windows(2).any(|w| w == ["--cache-disk-max-size", "8192"]), "{a4:?}");
    assert!(a4.windows(2).any(|w| w == ["--cache-disk-min-tokens", "256"]), "{a4:?}");
    assert!(a4.iter().any(|x| x == "--kv-unified-preempt"), "{a4:?}");
    assert!(a4.iter().any(|x| x == "--no-cache-idle-slots"), "{a4:?}");
    assert!(a4.iter().any(|x| x == "--no-chat-input-special"), "{a4:?}");

    let cmd4 = "llama-server -m m.gguf --moe-cache-fit -cdisk D:/c --cache-disk-max-size 4096 --cache-disk-min-tokens 128 --kv-unified-preempt --no-cache-idle-slots --no-chat-input-special\n";
    let tp4 = TuneParams::from_content(cmd4);
    assert!(tp4.moe_cache_fit);
    assert_eq!(tp4.cache_disk, "D:/c");
    assert_eq!(tp4.cache_disk_max_size, "4096");
    assert_eq!(tp4.cache_disk_min_tokens, "128");
    assert_eq!(tp4.kv_unified_preempt, "on");
    assert_eq!(tp4.cache_idle_slots, "off");
    assert!(tp4.no_chat_input_special);
    let out4 = apply_tune(cmd4, &tp4);
    assert!(out4.contains("--moe-cache-fit"), "{out4}");
    assert!(out4.contains("--cache-disk-max-size 4096"), "{out4}");
    assert!(out4.contains("--cache-disk-min-tokens 128"), "{out4}");
    assert!(out4.contains("--kv-unified-preempt"), "{out4}");
    assert!(out4.contains("--no-cache-idle-slots"), "{out4}");
    assert!(out4.contains("--no-chat-input-special"), "{out4}");

    // 6) --cache-disk 含空格路径与尾部反斜杠安全加引号（防止 Windows CRT 转义引号或拆断路径）
    let mut sp_tp = tp4.clone();
    sp_tp.cache_disk = r"D:\AI Cache\disk\".into();
    let sp_out = apply_tune("llama-server -m m.gguf --port 8092\n", &sp_tp);
    assert!(sp_out.contains("--cache-disk \"D:\\AI Cache\\disk\""), "{sp_out}");
    assert_eq!(TuneParams::from_content(&sp_out).cache_disk, r"D:\AI Cache\disk");

    // 7) 旧 --draft / --draft-n 也能被识别并迁移到 --spec-draft-n-max
    for old_cmd in [
        "llama-server -m m.gguf --draft 6 --port 8092\n",
        "llama-server -m m.gguf --draft-n 6 --port 8092\n",
    ] {
        let p_old = TuneParams::from_content(old_cmd);
        assert_eq!(p_old.spec_draft_n_max, "6", "{old_cmd}");
        let mig_old = apply_tune(old_cmd, &p_old);
        assert!(mig_old.contains("--spec-draft-n-max 6"), "{mig_old}");
        assert!(!mig_old.contains("--draft "), "{mig_old}");
        assert!(!mig_old.contains("--draft-n "), "{mig_old}");
    }

    // 8) 跨引擎 KV 映射：k4v4/int4 → q4_0（llama），f8_e4m3 → fp8（strata）
    let mut kv_m = m.clone();
    kv_m.params.kv = "k4v4".into();
    let kv_a = launch::build_llama_direct_args(&kv_m, "8092");
    assert!(kv_a.windows(2).any(|w| w == ["-ctk", "q4_0"]), "{kv_a:?}");
    let mut st_m = m.clone();
    st_m.engine = "strata".into();
    st_m.params.kv = "f8_e4m3".into();
    let st_a = launch::build_strata_direct_args_with_key(&st_m, "8192", false, "");
    assert!(st_a.windows(2).any(|w| w == ["--kv", "fp8"]), "{st_a:?}");

    // 9) 启动前校验 --cache-disk*（拦截不存在目录、max_size=0、min_tokens=-1）
    let td = std::env::temp_dir().join(format!(
        "ai_launcher_cd_val_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&td).unwrap();
    let exe_name = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
    std::fs::write(td.join(exe_name), b"stub").unwrap();
    let gguf = td.join("m.gguf");
    std::fs::write(&gguf, b"stub").unwrap();
    let mut vm = m.clone();
    vm.path = gguf.display().to_string();
    vm.params.cache_disk = td.join("does_not_exist").display().to_string();
    let err_dir = launch::start_llama_direct(&td.display().to_string(), &vm, Some("8092")).unwrap_err();
    assert!(err_dir.contains("磁盘缓存目录"), "{err_dir}");
    vm.params.cache_disk = td.display().to_string();
    vm.params.cache_disk_max_size = "0".into();
    let err_max = launch::start_llama_direct(&td.display().to_string(), &vm, Some("8092")).unwrap_err();
    assert!(err_max.contains("磁盘缓存上限无效"), "{err_max}");
    vm.params.cache_disk_max_size = "-1".into();
    vm.params.cache_disk_min_tokens = "-5".into();
    let err_min = launch::start_llama_direct(&td.display().to_string(), &vm, Some("8092")).unwrap_err();
    assert!(err_min.contains("磁盘缓存最小 token 数无效"), "{err_min}");
    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_find_companions_in_ngram_subdir() {
    let td = std::env::temp_dir().join(format!(
        "ai_launcher_ngram_sub_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let ngram_dir = td.join("ngram");
    let quant_dir = td.join("IQ3_XXS");
    std::fs::create_dir_all(&ngram_dir).unwrap();
    std::fs::create_dir_all(&quant_dir).unwrap();
    let main_gguf = td.join("Qwen4-35B-A3B-IQ3_XXS-00001-of-00002.gguf");
    let sub_gguf = quant_dir.join("Qwen4-35B-A3B-IQ3_XXS-00001-of-00002.gguf");
    let ngram_gguf = ngram_dir.join("Qwen4-35B-A3B-ngram-Q8_0.gguf");
    std::fs::write(&main_gguf, b"main").unwrap();
    std::fs::write(&sub_gguf, b"main").unwrap();
    std::fs::write(&ngram_gguf, b"ngram").unwrap();
    let expected = ngram_gguf.display().to_string();
    let comps = find_model_companions(&main_gguf.display().to_string());
    assert_eq!(comps.ngram.as_deref(), Some(expected.as_str()));
    // 量化权重在子目录、ngram/ 在父目录的 HuggingFace 仓库布局同样应自动发现
    let comps_parent = find_model_companions(&sub_gguf.display().to_string());
    assert_eq!(comps_parent.ngram.as_deref(), Some(expected.as_str()));
    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_scene_presets_and_param_sync_roundtrip() {
    let mut mp = crate::model_store::ModelParams::default();
    StrataScenePreset::Qwen4DFlash2.apply_to_model_params(&mut mp);
    assert_eq!(mp.ctx, "64k");
    assert_eq!(mp.kv, "int8");
    assert_eq!(mp.drafting, "dflash2");
    assert_eq!(mp.parallel, "1");

    let mut sp = StrataTuneParams::default();
    apply_model_preset_to_strata(&mut sp, &mp);
    assert_eq!(sp.context, "64k");
    assert_eq!(sp.drafting, "dflash2");
    let mp_back = strata_params_to_model_params(&sp);
    assert_eq!(mp_back.ctx, "64k");
    assert_eq!(mp_back.drafting, "dflash2");

    let mut tp = TuneParams::default();
    LlamaScenePreset::Qwen4Rec.apply_to_tune_params(&mut tp);
    assert_eq!(tp.ctx, "65536");
    assert_eq!(tp.kv, "q8_0");
    assert_eq!(tp.think, "on");
    assert_eq!(tp.reasoning_format, "deepseek");
    assert!(tp.jinja);
    let mut model = crate::model_store::LlamaModel::default();
    sync_tune_params_to_model(&mut model, &tp);
    assert_eq!(model.params.ctx, "65536");
    assert_eq!(model.params.reasoning, "on");
    assert!(model.params.jinja);
}

#[test]
fn test_llama_direct_args_vision_modes() {
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4-VL".into(),
        path: "D:/models/qwen4.gguf".into(),
        mmproj: "D:/models/mmproj.gguf".into(),
        ..Default::default()
    };

    // 默认 GPU 模式：带 --mmproj 且不加 --no-mmproj-offload
    let a_gpu = super::build_llama_direct_args(&m, "8090");
    assert!(a_gpu.windows(2).any(|w| w == ["--mmproj", "D:/models/mmproj.gguf"]));
    assert!(!a_gpu.iter().any(|x| x == "--no-mmproj-offload"));

    // CPU 模式：带 --mmproj 与 --no-mmproj-offload
    m.params.vision = "cpu".into();
    let a_cpu = super::build_llama_direct_args(&m, "8090");
    assert!(a_cpu.windows(2).any(|w| w == ["--mmproj", "D:/models/mmproj.gguf"]));
    assert!(a_cpu.iter().any(|x| x == "--no-mmproj-offload"));

    // 关闭模式：完全不传 --mmproj
    m.params.vision = "off".into();
    let a_off = super::build_llama_direct_args(&m, "8090");
    assert!(!a_off.iter().any(|x| x == "--mmproj"));
    assert!(!a_off.iter().any(|x| x == "--no-mmproj-offload"));
}

#[test]
fn test_qwen4_rec_preset_sets_ngl_and_mtp() {
    let mut p = crate::model_store::ModelParams::default();
    LlamaScenePreset::Qwen4Rec.apply_to_model_params(&mut p);
    assert_eq!(p.ctx, "65536");
    assert_eq!(p.ngl, "99");
    assert_eq!(p.batch, "2048");
    assert_eq!(p.ubatch, "256");
    assert_eq!(p.spec_type, "draft-mtp");
    assert_eq!(p.spec_draft_n_max, "3");
    assert_eq!(p.kv, "q8_0");
    assert_eq!(p.fa, "on");
    assert_eq!(p.reasoning, "on");
    assert_eq!(p.reasoning_format, "deepseek");
    assert!(p.jinja);
    assert_eq!(p.cache_reuse, "256");
    assert_eq!(p.parallel, "1");
}

#[test]
fn test_llama_direct_args_skips_strata_vision_file() {
    let mut m = crate::model_store::LlamaModel {
        name: "Inkling-2-Mini-UD-Q4_K_XL".into(),
        path: "E:/Moden/models/inkling/Inkling-2-Mini-UD-Q4_K_XL.gguf".into(),
        mmproj: "E:/Moden/models/inkling/Inkling-2-Mini-Vision-v2.strata".into(),
        ..Default::default()
    };
    m.params.vision = "cpu".into();
    let args_strata_mm = super::build_llama_direct_args(&m, "8093");
    assert!(
        !args_strata_mm.iter().any(|a| a == "--mmproj" || a == "--no-mmproj-offload"),
        ".strata 视觉文件不得传给 llama-server：{args_strata_mm:?}"
    );

    m.mmproj = "E:/Moden/models/inkling/mmproj-F16.gguf".into();
    let args_gguf_mm = super::build_llama_direct_args(&m, "8093");
    assert!(
        args_gguf_mm
            .windows(2)
            .any(|w| w == ["--mmproj", "E:/Moden/models/inkling/mmproj-F16.gguf"]),
        ".gguf 视觉文件仍应传入 llama-server：{args_gguf_mm:?}"
    );
    assert!(args_gguf_mm.iter().any(|a| a == "--no-mmproj-offload"));
}

#[test]
fn test_llama_quantized_kv_forces_flash_attn_on() {
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4-35B-A3B-GSQ-RCO".into(),
        path: "E:/Moden/models/Qwen4-35B-A3B-GSQ-RCO/Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf".into(),
        engine: "llama".into(),
        ..Default::default()
    };

    // 1. q8_0 + fa=off -> 必须强制传 -fa on
    m.params.kv = "q8_0".into();
    m.params.fa = "off".into();
    let a1 = super::build_llama_direct_args(&m, "8090");
    assert!(a1.windows(2).any(|w| w == ["-fa", "on"]), "{a1:?}");
    assert!(!a1.windows(2).any(|w| w == ["-fa", "off"]), "{a1:?}");
    assert!(a1.windows(2).any(|w| w == ["-ctk", "q8_0"]), "{a1:?}");
    assert!(a1.windows(2).any(|w| w == ["-ctv", "q8_0"]), "{a1:?}");

    // 2. q4_0 + fa="" -> 也必须补上 -fa on
    m.params.kv = "q4_0".into();
    m.params.fa.clear();
    let a2 = super::build_llama_direct_args(&m, "8090");
    assert!(a2.windows(2).any(|w| w == ["-fa", "on"]), "{a2:?}");

    // 3. 非量化 f16 + fa=off -> 保留用户自己的 -fa off
    m.params.kv = "f16".into();
    m.params.fa = "off".into();
    let a3 = super::build_llama_direct_args(&m, "8090");
    assert!(a3.windows(2).any(|w| w == ["-fa", "off"]), "{a3:?}");

    // 4. Strata 切成量化 KV int8 后同步给 fa=off 的 llama 舱时自动升级 fa=on
    let mut sync_m = crate::model_store::LlamaModel {
        name: "SyncCheck".into(),
        path: "E:/models/qwen4.gguf".into(),
        arch: "qwen4exp".into(),
        engine: "llama".into(),
        ..Default::default()
    };
    sync_m.params.kv = "f16".into();
    sync_m.params.fa = "off".into();
    sync_m.sync_active_profile();
    assert_eq!(sync_m.switch_engine("strata"), crate::model_store::EngineSwitchResult::Seeded("strata"));
    sync_m.params.kv = "int8".into();
    sync_m.sync_active_profile();
    assert_eq!(sync_m.switch_engine("llama"), crate::model_store::EngineSwitchResult::Restored("llama"));
    assert_eq!(sync_m.params.kv, "q8_0");
    assert_eq!(sync_m.params.fa, "on");
}

#[test]
fn test_llama_script_tune_roundtrip_vision_cpu_no_mmproj_offload() {
    let sh = "#!/usr/bin/env bash\nllama-server -m /models/q4.gguf --mmproj /models/mmproj.gguf --no-mmproj-offload --port 8080\n";
    let parsed = TuneParams::from_content_in(sh, None);
    assert_eq!(parsed.vision, "cpu");
    assert_eq!(parsed.mmproj, "/models/mmproj.gguf");

    // 切回 GPU (on)：保留 --mmproj 但移除 --no-mmproj-offload
    let mut to_gpu = parsed.clone();
    to_gpu.vision = "on".into();
    let gpu_sh = apply_tune(sh, &to_gpu);
    assert!(gpu_sh.contains("--mmproj /models/mmproj.gguf"), "{gpu_sh}");
    assert!(!gpu_sh.contains("--no-mmproj-offload"), "{gpu_sh}");
    assert_eq!(TuneParams::from_content_in(&gpu_sh, None).vision, "on");

    // 再切回 CPU (cpu)：重新写入 --no-mmproj-offload
    let mut to_cpu = to_gpu.clone();
    to_cpu.vision = "cpu".into();
    let cpu_sh = apply_tune(&gpu_sh, &to_cpu);
    assert!(cpu_sh.contains("--mmproj /models/mmproj.gguf"), "{cpu_sh}");
    assert!(cpu_sh.contains("--no-mmproj-offload"), "{cpu_sh}");
    assert_eq!(TuneParams::from_content_in(&cpu_sh, None).vision, "cpu");

    // 关闭视觉 (off)：同时移除 --mmproj 与 --no-mmproj-offload
    let mut to_off = to_cpu.clone();
    to_off.vision = "off".into();
    let off_sh = apply_tune(&cpu_sh, &to_off);
    assert!(!off_sh.contains("--mmproj"), "{off_sh}");
    assert!(!off_sh.contains("--no-mmproj-offload"), "{off_sh}");
    assert_eq!(TuneParams::from_content_in(&off_sh, None).vision, "off");
}

#[test]
fn test_read_gguf_meta_parses_non_u32_array_head_count_kv() {
    let tmp = std::env::temp_dir().join(format!(
        "ai-launcher-gguf-arr-{}.gguf",
        std::process::id()
    ));
    let mut buf = Vec::new();
    let push_str = |b: &mut Vec<u8>, s: &str| {
        b.extend_from_slice(&(s.len() as u64).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    };
    buf.extend_from_slice(b"GGUF");
    buf.extend_from_slice(&3u32.to_le_bytes()); // version
    buf.extend_from_slice(&1u64.to_le_bytes()); // tensor_count
    buf.extend_from_slice(&4u64.to_le_bytes()); // kv_count

    // 1. general.architecture = "qwen3"
    push_str(&mut buf, "general.architecture");
    buf.extend_from_slice(&8u32.to_le_bytes());
    push_str(&mut buf, "qwen3");

    // 2. qwen3.block_count = 32 (u32)
    push_str(&mut buf, "qwen3.block_count");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&32u32.to_le_bytes());

    // 3. qwen3.attention.head_count = 32 (u32)
    push_str(&mut buf, "qwen3.attention.head_count");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&32u32.to_le_bytes());

    // 4. qwen3.attention.head_count_kv = [4, 8, -1] (INT32 array, et=5)
    push_str(&mut buf, "qwen3.attention.head_count_kv");
    buf.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
    buf.extend_from_slice(&5u32.to_le_bytes()); // INT32
    buf.extend_from_slice(&3u64.to_le_bytes()); // len
    buf.extend_from_slice(&4i32.to_le_bytes());
    buf.extend_from_slice(&8i32.to_le_bytes());
    buf.extend_from_slice(&(-1i32).to_le_bytes());

    std::fs::write(&tmp, &buf).unwrap();
    let meta = read_gguf_meta(&tmp.to_string_lossy()).expect("应解析非 u32 数组 head_count_kv");
    let _ = std::fs::remove_file(&tmp);
    assert_eq!(meta.head_count, 32);
    assert_eq!(meta.head_count_kv, 8);
}

#[test]
fn test_cross_subfolder_companion_and_shard_reuse_priority_and_isolation() {
    let root = std::env::temp_dir().join(format!(
        "ai_launcher_cross_reuse_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&root);

    // 布局：同一根目录下有多个子目录
    let dir_q4_km = root.join("Qwen4-35B-A3B-Q4_K_M");
    let dir_base = root.join("Qwen4-35B-A3B-Base");
    let dir_iq3 = root.join("Qwen4-35B-A3B-IQ3_XXS");
    let dir_gemma = root.join("Gemma4-26B-A4B");
    let dir_manual = root.join("manual-overrides");
    std::fs::create_dir_all(dir_base.join("tokenizer")).unwrap();
    std::fs::create_dir_all(&dir_q4_km).unwrap();
    std::fs::create_dir_all(&dir_iq3).unwrap();
    std::fs::create_dir_all(&dir_gemma).unwrap();
    std::fs::create_dir_all(&dir_manual).unwrap();

    // 1) Base 子目录持有可复用的 generic mmproj-BF16.gguf + tokenizer/ + Qwen4-35B-A3B-PLE-Q8_0.gguf + Q4_K_M 分片 2/3
    let base_mmproj = dir_base.join("mmproj-BF16.gguf");
    let base_tok_dir = dir_base.join("tokenizer");
    let base_ple = dir_base.join("Qwen4-35B-A3B-PLE-Q8_0.gguf");
    let base_s2_q4km = dir_base.join("Qwen4-35B-A3B-Q4_K_M-00002-of-00003.gguf");
    let base_s3_q4km = dir_base.join("Qwen4-35B-A3B-Q4_K_M-00003-of-00003.gguf");
    std::fs::write(&base_mmproj, b"MMPROJ").unwrap();
    std::fs::write(base_tok_dir.join("tokenizer.json"), b"{}").unwrap();
    std::fs::write(&base_ple, b"PLE8").unwrap();
    std::fs::write(&base_s2_q4km, b"SHARD2_Q4").unwrap();
    std::fs::write(&base_s3_q4km, b"SHARD3_Q4").unwrap();

    // 2) Q4_K_M 3-分片模型仅有本地分片 1 和本地分片 3，缺少分片 2；也没有本地 mmproj/tokenizer/PLE
    let q4km_s1 = dir_q4_km.join("Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf");
    let q4km_s3_local = dir_q4_km.join("Qwen4-35B-A3B-Q4_K_M-00003-of-00003.gguf");
    std::fs::write(&q4km_s1, b"SHARD1").unwrap();
    std::fs::write(&q4km_s3_local, b"SHARD3_LOCAL").unwrap();

    // 3) IQ3_XXS 2-分片 Qwen4 仅有分片 1，且 Base 目录里的 Q8_0 第 2 分片或 PLE 可作为其第 2 分片复用
    let iq3_s1 = dir_iq3.join("Qwen4-35B-A3B-IQ3_XXS-00001-of-00002.gguf");
    std::fs::write(&iq3_s1, b"IQ3_S1").unwrap();

    // 4) 不同家族模型 Gemma4-26B-A4B 绝不能误复用 Qwen4-35B-A3B 的 mmproj / PLE / tokenizer / 分片
    let gemma_s1 = dir_gemma.join("Gemma4-26B-A4B-Q4_K_M-00001-of-00003.gguf");
    std::fs::write(&gemma_s1, b"GEMMA").unwrap();

    let dirs = vec![root.display().to_string()];

    // 验证 mmproj / PLE / tokenizer 跨子目录复用
    assert_eq!(
        find_mmproj_in_dirs(&q4km_s1.display().to_string(), &dirs).as_deref(),
        Some(base_mmproj.to_string_lossy().as_ref())
    );
    let comps = find_model_companions_in_dirs(&q4km_s1.display().to_string(), &dirs);
    assert_eq!(comps.ple_gguf.as_deref(), Some(base_ple.to_string_lossy().as_ref()));
    assert_eq!(comps.tokenizer.as_deref(), Some(base_tok_dir.to_string_lossy().as_ref()));

    // 家族隔离：Gemma4 不应错绑 Qwen4 伴随文件
    assert_eq!(find_mmproj_in_dirs(&gemma_s1.display().to_string(), &dirs), None);
    let gemma_comps = find_model_companions_in_dirs(&gemma_s1.display().to_string(), &dirs);
    assert_eq!(gemma_comps.ple_gguf, None);
    assert_eq!(gemma_comps.tokenizer, None);

    // 验证 3-分片优先级：本地(3) > 跨目录自动复用(2) > 缺失
    let overrides = std::collections::BTreeMap::new();
    let sum = resolve_model_shards(&q4km_s1.display().to_string(), &overrides, "", &dirs).unwrap();
    assert_eq!(sum.total, 3);
    assert_eq!(sum.present, 3);
    assert_eq!(sum.reused, 1);
    assert_eq!(sum.manual, 0);
    assert!(sum.missing.is_empty());
    assert_eq!(sum.shards[1].source, ShardSource::AutoReused);
    assert_eq!(sum.shards[1].path.as_deref(), Some(base_s2_q4km.to_string_lossy().as_ref()));
    assert_eq!(sum.shards[2].source, ShardSource::Local);
    assert_eq!(sum.shards[2].path.as_deref(), Some(q4km_s3_local.to_string_lossy().as_ref()));

    // 验证手动指定优先于本地分片和自动识别
    let manual_s2 = dir_manual.join("custom-s2.gguf");
    let manual_s3 = dir_manual.join("custom-s3.gguf");
    std::fs::write(&manual_s2, b"MANUAL2").unwrap();
    std::fs::write(&manual_s3, b"MANUAL3").unwrap();
    let mut ov = std::collections::BTreeMap::new();
    ov.insert(2, manual_s2.display().to_string());
    ov.insert(3, manual_s3.display().to_string());
    let sum_ov = resolve_model_shards(&q4km_s1.display().to_string(), &ov, "", &dirs).unwrap();
    assert_eq!(sum_ov.manual, 2);
    assert_eq!(sum_ov.shards[1].source, ShardSource::Manual);
    assert_eq!(sum_ov.shards[1].path.as_deref(), Some(manual_s2.to_string_lossy().as_ref()));
    assert_eq!(sum_ov.shards[2].source, ShardSource::Manual);
    assert_eq!(sum_ov.shards[2].path.as_deref(), Some(manual_s3.to_string_lossy().as_ref()));

    // 取消手动指定后恢复自动识别/本地分片
    ov.remove(&2);
    let sum_partial = resolve_model_shards(&q4km_s1.display().to_string(), &ov, "", &dirs).unwrap();
    assert_eq!(sum_partial.shards[1].source, ShardSource::AutoReused);
    assert_eq!(sum_partial.shards[2].source, ShardSource::Manual);

    // 验证 Qwen4 2-分片模型允许跨量化目录自动复用 PLE 作为第 2 分片
    let iq3_sum = resolve_model_shards(&iq3_s1.display().to_string(), &Default::default(), "", &dirs).unwrap();
    assert!(iq3_sum.missing.is_empty());
    assert_eq!(iq3_sum.shards[1].source, ShardSource::AutoReused);
    assert_eq!(iq3_sum.shards[1].path.as_deref(), Some(base_ple.to_string_lossy().as_ref()));

    // Gemma4 3-分片同量化缺失，不应混用 Qwen4 的 00002/00003 分片
    let gemma_sum = resolve_model_shards(&gemma_s1.display().to_string(), &Default::default(), "", &dirs).unwrap();
    assert_eq!(gemma_sum.missing, vec![2, 3]);

    // 验证启动前 0 字节硬链接挂载：先把自动复用 shard 2 挂载到 q4km 目录，再切换为手动覆盖文件重新链接
    let mut lm = crate::model_store::LlamaModel {
        name: "Qwen4-Q4KM".into(),
        path: q4km_s1.display().to_string(),
        ..Default::default()
    };
    let fb = launch::stage_external_shards_into_model_dir(&lm, &dirs, false).unwrap();
    assert_eq!(fb, None);
    let staged_s2 = dir_q4_km.join("Qwen4-35B-A3B-Q4_K_M-00002-of-00003.gguf");
    assert_eq!(std::fs::read(&staged_s2).unwrap(), b"SHARD2_Q4");

    // 切换成手动分片 manual_s2（因为 staged_s2 只是硬链接 nlink>=2，应能安全替换且不改动原 base_s2_q4km）
    lm.shard_overrides.insert(2, manual_s2.display().to_string());
    launch::stage_external_shards_into_model_dir(&lm, &dirs, false).unwrap();
    assert_eq!(std::fs::read(&staged_s2).unwrap(), b"MANUAL2");
    assert_eq!(std::fs::read(&base_s2_q4km).unwrap(), b"SHARD2_Q4");

    // 但对于独立的本地文件 q4km_s3_local (nlink == 1)，若强制手动覆盖目标位置同名文件，必须安全报错不覆盖用户数据
    lm.shard_overrides.insert(3, manual_s3.display().to_string());
    let err = launch::stage_external_shards_into_model_dir(&lm, &dirs, false).unwrap_err();
    assert!(err.contains("独立本地文件"), "{err}");
    assert_eq!(std::fs::read(&q4km_s3_local).unwrap(), b"SHARD3_LOCAL");

    let _ = std::fs::remove_dir_all(&root);
}
