//! Strata 配置解析、Qwen4 加载项、多引擎系列识别与 API Key 隔离单元测试。

#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::{launch, metrics, process, tune};
use super::test_tmp_dir;


// ============ 导入的 Strata 脚本（server.py + --config 运行配置）============

/// Strata 生成的 run-*.bat 把每个参数单独加引号：`"--port" "8080"`。
/// 以前只认裸 token，解析不出端口 → 详情页显示默认 8192，状态永远不变绿。
#[test]
fn test_parse_port_quoted_strata_bat() {
    let bat = concat!(
        "@echo off\r\n",
        "title Strata x\r\n",
        "\"C:\\py\\python.exe\" \"C:\\app\\serve\\server.py\" \"--engine\" \"strata\" ",
        "\"--config\" \"x.json\" \"--port\" \"8080\" \"--open\"\r\n",
    );
    assert_eq!(parse_port(bat).as_deref(), Some("8080"));
    assert_eq!(parse_port("foo --port=8292"), Some("8292".to_string()));
    assert_eq!(parse_port("foo --port 8192"), Some("8192".to_string()));
    // @port 元数据优先于命令行
    assert_eq!(parse_port("rem @port 9999\nfoo.exe --port 8080"), Some("9999".to_string()));
}

#[test]
fn test_update_port_quoted_strata_bat() {
    let bat = concat!(
        "@echo off\r\n",
        "\"py.exe\" \"serve\\server.py\" \"--engine\" \"strata\" \"--port\" \"8080\" \"--open\"\r\n",
    );
    let out = update_port(bat, "9000");
    assert!(out.contains("\"--port\" \"9000\""), "端口没改到：{out}");
    assert!(out.contains("\"--open\""), "其余参数不能丢：{out}");
    assert!(out.contains("\r\n"), "CRLF 不能被打断");
    // 原写法 `--port 8080` 也照旧支持
    assert!(update_port("foo --port 8080", "9000").contains("--port 9000"));
}

#[test]
fn test_rewrite_port_text_quoted_strata_bat() {
    let bat = concat!(
        "@echo off\r\n",
        "\"py.exe\" \"serve\\server.py\" \"--port\" \"8080\" \"--open\"\r\n",
    );
    let out = launch::rewrite_port_text(bat, "8080", "8091");
    assert!(out.contains("\"--port\" \"8091\""), "端口没改到：{out}");
    assert!(!out.contains("8080"), "旧端口不能残留：{out}");
}

#[test]
fn test_inject_extra_args_server_py() {
    let bat = concat!(
        "@echo off\r\n",
        "\"py.exe\" \"C:\\x\\serve\\server.py\" \"--engine\" \"strata\" \"--port\" \"8080\" \"--open\"\r\n",
        "if errorlevel 1 pause\r\n",
    );
    let out = super::comfy::inject_extra_args(bat, "--api-key abc");
    assert!(
        out.contains("\"--open\" --api-key abc"),
        "额外参数应追加在启动行末尾：{out}"
    );
    // 注释行不能动
    assert!(out.contains("@echo off"));
}

#[test]
fn test_strata_run_config_params_roundtrip() {
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let td = std::env::temp_dir().join(format!(
        "ai-launcher-strata-cfg-{}-{}",
        std::process::id(),
        tag
    ));
    let _ = std::fs::remove_dir_all(&td);
    if std::fs::create_dir_all(&td).is_err() {
        return;
    }
    let cfg = td.join("run-x.json");
    let cfg_json = r#"{
  "args": ["--native", "m.gguf", "--max-context", "32768", "--draft", "off"],
  "args_written": ["--native", "m.gguf", "--max-context", "32768", "--draft", "off"],
  "port": 8080,
  "parallel": 1
}"#;
    std::fs::write(&cfg, cfg_json).unwrap();
    let bat = td.join("run-x.bat");
    let bat_text = format!(
        "@echo off\r\n\"py.exe\" \"serve\\server.py\" \"--engine\" \"strata\" \"--config\" \"{}\" \"--port\" \"8080\"\r\n",
        cfg.display()
    );
    std::fs::write(&bat, &bat_text).unwrap();

    // --config 路径解析（绝对路径原样返回）
    let content = std::fs::read_to_string(&bat).unwrap();
    assert_eq!(
        strata_run_config_path(&content, &td),
        Some(cfg.clone()),
        "应从导入脚本里找到运行配置"
    );

    // 读：UI 字段来自配置的实际引擎参数
    let loaded = load_strata_params_from_config(&cfg).expect("应能读运行配置");
    assert_eq!(loaded.context, "32k");
    assert_eq!(loaded.draft, "off");

    // 写：上下文 / 并行写进 user_args，KV 没有对应 flag → 明确报告不支持
    let mut set = loaded.clone();
    set.context = "128k".to_string();
    set.parallel = "8".to_string();
    set.kv = "int8".to_string();
    let ignored = save_strata_params_to_config(&cfg, &set).expect("应能写运行配置");
    assert!(
        ignored.iter().any(|s| s.contains("KV")),
        "配置里没有 --kv/--kv-dtype 时不能瞎猜：{ignored:?}"
    );

    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v["args"][2], "--max-context", "引擎原始参数不能被改坏");
    assert_eq!(v["args"][3], "32768");
    let user = v["user_args"].as_array().expect("user_args 必须是数组");
    let flat: Vec<&str> = user.iter().filter_map(|x| x.as_str()).collect();
    assert!(flat.contains(&"--max-context"), "user_args：{flat:?}");
    assert!(flat.contains(&"131072"), "32k→128k 要换成 token 数：{flat:?}");
    assert!(flat.contains(&"--parallel"), "user_args：{flat:?}");

    // 再读：新值生效
    let loaded2 = load_strata_params_from_config(&cfg).unwrap();
    assert_eq!(loaded2.context, "128k");
    assert_eq!(loaded2.parallel, "8");

    // 清空上下文 → 撤掉覆盖，回落到配置里的引擎参数
    let mut clear = loaded2.clone();
    clear.context = String::new();
    clear.draft = String::new();
    let _ = save_strata_params_to_config(&cfg, &clear).unwrap();
    let loaded3 = load_strata_params_from_config(&cfg).unwrap();
    assert_eq!(loaded3.context, "32k", "清空应回落到 args 里的值");

    // 端口同步
    set_strata_config_port(&cfg, "9000").unwrap();
    let v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v2["port"], serde_json::Value::from(9000u64));

    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_strata_run_config_path_with_spaces() {
    // 安装路径带空格（C:\Program Files\Strata）时，引号内的空格不能被拆开
    let content = concat!(
        "@echo off\r\n",
        "\"C:\\Program Files\\Strata\\python.exe\" \"C:\\Program Files\\Strata\\serve\\server.py\" ",
        "\"--engine\" \"strata\" \"--config\" \"C:\\Program Files\\Strata\\install\\run x.json\" \"--port\" \"8080\"\r\n",
    );
    // Windows 上它是绝对路径，Linux 上会按脚本目录拼接；两边都必须保住引号里的空格
    let p = strata_run_config_path(content, Path::new("/unused")).expect("应识别 --config");
    let flat = p.to_string_lossy().replace('\\', "/");
    assert!(
        flat.ends_with("Program Files/Strata/install/run x.json"),
        "带空格的路径不能被拆断：{flat}"
    );
    // 普通写法也认
    let content2 = "\"--config=run.json\"\r\n";
    assert_eq!(
        strata_run_config_path(content2, Path::new("/tmp/x")),
        Some(PathBuf::from("/tmp/x/run.json"))
    );
}

#[test]
fn test_detect_kind_engine_equals_form() {
    assert_eq!(
        detect_kind_from_content("python serve/server.py --engine=\"strata\" --config x.json"),
        Some(ScriptKind::Strata)
    );
}

#[test]
fn test_strip_open_flag() {
    let bat = concat!(
        "@echo off\r\n",
        "rem --open 注释里不要动\r\n",
        "\"py.exe\" \"serve\\server.py\" \"--engine\" \"strata\" \"--port\" \"8080\" \"--open\"\r\n",
    );
    let out = launch::strip_open_flag(bat);
    assert!(out.contains("rem --open 注释里不要动"), "注释不能动：{out}");
    assert!(!out.contains("--port\" \"8080\" \"--open\""), "{out}");
    assert!(out.contains("\"--port\" \"8080\""), "其它参数要保留：{out}");
    assert!(out.contains("\r\n"), "CRLF 不能被打断");
    // 不写引号的 --open 也要去掉
    let out2 = launch::strip_open_flag("python server.py --port 8080 --open --x 1\n");
    assert!(!out2.contains("--open"), "{out2}");
    assert!(out2.contains("--x 1"));
}

#[test]
fn test_strata_config_ctx_flag_follows_arch() {
    // Qwen4 的 .strata 构建只认 --max-ctx，GGUF 构建认 --max-context：
    // 配置里本来没有上下文 flag 时不能一律写 --max-context（引擎会拒绝并起不来）。
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let td = std::env::temp_dir().join(format!("ai-launcher-ctxflag-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&td);
    if std::fs::create_dir_all(&td).is_err() {
        return;
    }
    for (model, want) in [
        ("m.strata", "--max-ctx"),
        ("m.gguf", "--max-context"),
    ] {
        let cfg = td.join(format!("{model}.json"));
        std::fs::write(
            &cfg,
            format!(
                r#"{{"arch":"qwen4exp_q4_lite","model_name":"qwen4-35b-a3b","args":["--native","{model}"],"port":8080}}"#
            ),
        )
        .unwrap();
        let p = StrataTuneParams {
            context: "64k".to_string(),
            ..Default::default()
        };
        save_strata_params_to_config(&cfg, &p).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        let user: Vec<&str> = v["user_args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x.as_str())
            .collect();
        assert_eq!(user, vec![want, "65536"], "{model} 的上下文 flag 写错了");
        assert_eq!(
            load_strata_params_from_config(&cfg).unwrap().context,
            "64k",
            "{model} 读回上下文失败"
        );
    }
    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_strata_config_rejects_non_run_config() {
    // --config 指向的 JSON 不一定是 Strata 运行配置：没有 args 数组就不许改
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let td = std::env::temp_dir().join(format!("ai-launcher-notcfg-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&td);
    if std::fs::create_dir_all(&td).is_err() {
        return;
    }
    let f = td.join("other.json");
    std::fs::write(&f, r#"{"hello":"world"}"#).unwrap();
    let p = StrataTuneParams {
        context: "32k".to_string(),
        ..Default::default()
    };
    assert!(save_strata_params_to_config(&f, &p).is_err(), "不该改非运行配置");
    assert!(set_strata_config_port(&f, "9000").is_err());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), r#"{"hello":"world"}"#);
    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_strata_modern_params_launch_and_config() {
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4".to_string(),
        path: "/models/qwen4.gguf".to_string(),
        ..Default::default()
    };
    m.params.gpu = "0,1".to_string();
    m.params.idle_unload = "60".to_string();
    m.params.kv_resident = "32768".to_string();
    m.params.lazy_load = true;
    m.params.api_key = "sk-custom-123".to_string();

    let args = launch::build_strata_direct_args(&m, "8192", false);
    let joined = args.join(" ");
    assert!(joined.contains("--gpu 0,1"), "{joined}");
    assert!(joined.contains("--api-key sk-custom-123"), "{joined}");
    assert!(!joined.contains("--no-api-key"), "{joined}");
    assert!(!joined.contains("--set lazy-load=1"), "{joined}");
    // UI 填 60 分钟 -> Strata 0.2.44 CLI 单位为秒（3600）
    assert!(joined.contains("--set idle-unload=3600"), "{joined}");
    assert!(joined.contains("--set kv-resident=32768"), "{joined}");

    // no_api_key 优先于 api_key
    m.params.no_api_key = true;
    let args2 = launch::build_strata_direct_args(&m, "8192", false);
    let joined2 = args2.join(" ");
    assert!(joined2.contains("--no-api-key"), "{joined2}");
    assert!(!joined2.contains("--api-key sk-custom-123"), "{joined2}");

    // 脚本回写往返
    let script = "@echo off\r\n\"%STRATA%\" launch --model qwen4 --context 128k\r\n";
    // Strata 0.2.44 CLI 已无 --set lazy-load=1，apply_strata_tune 不会再写出该参数
    let sp = StrataTuneParams {
        context: "128k".to_string(),
        gpu: "0,1".to_string(),
        idle_unload: "45".to_string(),
        kv_resident: "32768".to_string(),
        no_api_key: true,
        lazy_load: true,
        ..Default::default()
    };
    let written = apply_strata_tune(script, &sp);
    assert!(!written.contains("--set lazy-load=1"), "{written}");
    let reparsed = StrataTuneParams::from_content(&written);
    let expected = StrataTuneParams {
        lazy_load: false,
        ..sp
    };
    assert_eq!(reparsed, expected);
}

#[test]
fn test_strata_json_config_vision_and_gpu_roundtrip() {
    let Some(td) = test_tmp_dir("strata_json_cfg") else {
        eprintln!("skip: 临时目录不可用");
        return;
    };
    let cfg = td.join("strata-iq3_xxs.json");
    let raw = r#"{
  "exe": "component:strata-engine",
  "args": [
    "--pack", "E:\\Moden\\packs\\iq3_xxs",
    "--max-context", "131072",
    "--kv", "int8",
    "--kv-resident", "32768",
    "--vision"
  ],
  "cwd": "C:\\Users\\HERMIT\\AppData\\Local\\Strata\\components\\control\\0.1.75.2",
  "model_name": "qwen3.8-flash-next-iq3_xxs",
  "port": 8080,
  "gpu": 0,
  "vision": {
    "exe": "strata-vision.exe",
    "mmproj": "E:\\Moden\\models\\mmproj-Qwen3.8-Flash-Next-BF16.gguf",
    "model": "E:\\Moden\\models\\model.gguf",
    "gpu": false,
    "max_tokens": 300,
    "threads": 12
  },
  "ui_vision_enabled": true
}"#;
    std::fs::write(&cfg, raw).unwrap();
    assert!(is_strata_json_config(&cfg), "应识别为 Strata 运行配置 JSON");

    // 读取参数与视觉配置
    let params = load_strata_params_from_config(&cfg).expect("应能读取 Strata 参数");
    assert_eq!(params.context, "128k");
    assert_eq!(params.kv, "int8");
    assert_eq!(params.kv_resident, "32768");
    assert_eq!(params.gpu, "0");

    let vis = load_strata_vision_from_config(&cfg).expect("应能读取视觉配置");
    assert!(vis.enabled);
    assert!(!vis.gpu);
    assert_eq!(vis.mmproj, r"E:\Moden\models\mmproj-Qwen3.8-Flash-Next-BF16.gguf");
    assert_eq!(vis.max_tokens, "300");
    assert_eq!(vis.threads, "12");

    // 更换任意目录的 mmproj 并切到 GPU，确认不丢 exe 等原有字段且正确保存 max_tokens/threads
    let updated = StrataVisionConfig {
        enabled: true,
        mmproj: r"D:\Vision\custom-mmproj.gguf".to_string(),
        gpu: true,
        max_tokens: "512".to_string(),
        threads: "8".to_string(),
    };
    save_strata_vision_to_config(&cfg, &updated).unwrap();
    let vis2 = load_strata_vision_from_config(&cfg).unwrap();
    assert_eq!(vis2, updated);
    let saved_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(saved_json["vision"]["exe"], "strata-vision.exe");
    assert_eq!(saved_json["vision"]["max_tokens"], 512);
    assert_eq!(saved_json["vision"]["threads"], 8);

    // 高级资源与投机配置往返读写
    let extra_in = StrataConfigExtra {
        vram_reserve_mib: "2048".to_string(),
        resource_profile: "performance".to_string(),
        spec: "4".to_string(),
        spec_min_p: "0.5".to_string(),
        expert_cache: "auto".to_string(),
        prefill: "auto".to_string(),
        pack: r"E:\Moden\packs\iq3_xxs".to_string(),
        ..Default::default()
    };
    save_strata_extra_to_config(&cfg, &extra_in).unwrap();
    let extra_out = load_strata_extra_from_config(&cfg).unwrap();
    assert_eq!(extra_out, extra_in);

    // 清空显存预留与资源档位后写回，应真正从 JSON 中移除对应字段
    let mut extra_cleared = extra_in.clone();
    extra_cleared.vram_reserve_mib.clear();
    extra_cleared.resource_profile.clear();
    save_strata_extra_to_config(&cfg, &extra_cleared).unwrap();
    let extra_after_clear = load_strata_extra_from_config(&cfg).unwrap();
    assert!(extra_after_clear.vram_reserve_mib.is_empty());
    assert!(extra_after_clear.resource_profile.is_empty());

    // 关闭视觉应移除 --vision 标志
    let disabled = StrataVisionConfig {
        enabled: false,
        mmproj: updated.mmproj.clone(),
        gpu: false,
        max_tokens: updated.max_tokens.clone(),
        threads: updated.threads.clone(),
    };
    save_strata_vision_to_config(&cfg, &disabled).unwrap();
    let vis3 = load_strata_vision_from_config(&cfg).unwrap();
    assert!(!vis3.enabled);
    let saved_json2: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    let has_v = saved_json2["args"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x.as_str() == Some("--vision"));
    assert!(!has_v, "关闭视觉后应移除 args 中的 --vision");

    // 替换脚本中 --config 指向的 JSON 路径（含 Strata run-*.bat 的逐参数引号写法）
    let bat = "python serve\\server.py --engine strata --config \"C:\\old\\a.json\" --port 8080\r\n";
    let bat2 = update_strata_run_config_path(bat, r"D:\New Dir\strata-new.json");
    assert!(bat2.contains(r#"--config "D:\New Dir\strata-new.json""#));
    assert!(bat2.contains("--port 8080"));
    let qbat = "\"py.exe\" \"serve\\server.py\" \"--engine\" \"strata\" \"--config\" \"C:\\old\\a.json\" \"--port\" \"8080\"\r\n";
    let qbat2 = update_strata_run_config_path(qbat, r"D:\New Dir\strata-new.json");
    assert!(qbat2.contains(r#""--config" "D:\New Dir\strata-new.json""#), "{qbat2}");
    assert!(qbat2.contains(r#""--port" "8080""#), "{qbat2}");

    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_qwen4_strata_config_vision_drafting_and_extra_roundtrip() {
    let Some(td) = test_tmp_dir("qwen4_strata_cfg") else {
        eprintln!("skip: 临时目录不可用");
        return;
    };
    let cfg = td.join("strata-qwen4-35b-a3b-balanced.json");
    let raw = r#"{
  "exe": "component:strata-q4-lite/strata-q4-lite",
  "args": [
    "--model", "E:\\Moden\\models\\qwen4-35b-a3b\\Qwen4-35B-A3B-Balanced.strata",
    "--ple-gguf", "E:\\Moden\\models\\qwen4-35b-a3b\\Qwen4-35B-A3B-PLE-Q8_0.gguf",
    "--max-ctx", "65536",
    "--kv", "int8",
    "--vision", "E:\\Moden\\models\\qwen4-35b-a3b\\Qwen4-35B-A3B-Vision.strata"
  ],
  "cwd": "C:\\Users\\HERMIT\\AppData\\Local\\Strata\\components\\control\\0.1.75.2",
  "tokenizer": "E:\\Moden\\packs\\qwen4-35b-a3b-balanced\\tokenizer",
  "model_name": "qwen4-35b-a3b-balanced",
  "arch": "qwen4exp_q4_lite",
  "port": 8080,
  "drafting": "off",
  "effort": "high",
  "thinking": "on",
  "ui_thinking_written": "on",
  "qwen4_mtp": "E:\\Moden\\models\\qwen4-35b-a3b\\Qwen4-35B-A3B-MTP.strata",
  "qwen4_mtp_mode": "auto",
  "gpu": 0,
  "ui_resource_profile": "performance",
  "ui_vision_enabled": true,
  "ui_vision_device": "yes",
  "args_written": [
    "--model", "E:\\Moden\\models\\qwen4-35b-a3b\\Qwen4-35B-A3B-Balanced.strata",
    "--ple-gguf", "E:\\Moden\\models\\qwen4-35b-a3b\\Qwen4-35B-A3B-PLE-Q8_0.gguf",
    "--max-ctx", "65536",
    "--kv", "int8",
    "--vision", "E:\\Moden\\models\\qwen4-35b-a3b\\Qwen4-35B-A3B-Vision.strata"
  ]
}"#;
    std::fs::write(&cfg, raw).unwrap();

    // 1. 读取启动参数（含顶层 drafting）
    let mut params = load_strata_params_from_config(&cfg).expect("应能读取 Qwen4 配置");
    assert_eq!(params.context, "64k");
    assert_eq!(params.kv, "int8");
    assert_eq!(params.drafting, "off");
    assert_eq!(params.gpu, "0");

    // 修改 drafting 为 auto，确认不报 ignored 且写回顶层
    params.drafting = "auto".to_string();
    let ignored = save_strata_params_to_config(&cfg, &params).unwrap();
    assert!(!ignored.iter().any(|x| x.contains("drafting")), "{ignored:?}");
    let v1: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v1["drafting"], "auto");

    // 2. 读取与保存 Qwen4 视觉（--vision <path> + ui_vision_device）
    let vis = load_strata_vision_from_config(&cfg).expect("应能读取 Qwen4 视觉");
    assert!(vis.enabled);
    assert!(vis.gpu);
    assert_eq!(vis.mmproj, r"E:\Moden\models\qwen4-35b-a3b\Qwen4-35B-A3B-Vision.strata");

    // 关闭视觉：必须同时移除 args 与 args_written 中的 --vision 与路径，不能留下孤立路径
    let vis_off = StrataVisionConfig {
        enabled: false,
        mmproj: vis.mmproj.clone(),
        gpu: false,
        ..Default::default()
    };
    save_strata_vision_to_config(&cfg, &vis_off).unwrap();
    let v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v2["ui_vision_enabled"], false);
    assert_eq!(v2["ui_vision_device"], "no");
    assert!(v2.get("vision").is_none(), "Qwen4 不应凭空新建 vision 对象");
    let args2: Vec<&str> = v2["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(!args2.contains(&"--vision"), "{args2:?}");
    assert!(
        !args2.iter().any(|a| a.contains("Vision.strata")),
        "关闭视觉后不得残留孤立 Vision.strata 路径: {args2:?}"
    );

    // 重新开启并切 CPU
    let vis_cpu = StrataVisionConfig {
        enabled: true,
        mmproj: r"D:\New\Vision.strata".to_string(),
        gpu: false,
        ..Default::default()
    };
    save_strata_vision_to_config(&cfg, &vis_cpu).unwrap();
    let vis_re = load_strata_vision_from_config(&cfg).unwrap();
    assert!(vis_re.enabled);
    assert!(!vis_re.gpu);
    assert_eq!(vis_re.mmproj, r"D:\New\Vision.strata");

    // 3. Qwen4 专属高级字段读写往返
    let mut extra = load_strata_extra_from_config(&cfg).expect("应能读取 Qwen4 高级配置");
    assert_eq!(extra.ple_gguf, r"E:\Moden\models\qwen4-35b-a3b\Qwen4-35B-A3B-PLE-Q8_0.gguf");
    assert_eq!(extra.qwen4_mtp, r"E:\Moden\models\qwen4-35b-a3b\Qwen4-35B-A3B-MTP.strata");
    assert_eq!(extra.qwen4_mtp_mode, "auto");
    assert_eq!(extra.thinking, "on");
    assert_eq!(extra.effort, "high");
    assert_eq!(extra.tokenizer, r"E:\Moden\packs\qwen4-35b-a3b-balanced\tokenizer");

    extra.thinking = "off".to_string();
    extra.effort = "medium".to_string();
    extra.qwen4_mtp_mode = "on".to_string();
    save_strata_extra_to_config(&cfg, &extra).unwrap();
    let v3: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v3["thinking"], "off");
    assert_eq!(v3["ui_thinking_written"], "off");
    assert_eq!(v3["effort"], "high", "Strata 0.2.37 起 medium 归一为 high");
    assert_eq!(v3["qwen4_mtp_mode"], "on");

    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_strata_0229_gsq_rco_config_and_mtp_rt_dir() {
    assert!(is_auxiliary_model_file(Path::new("trunk40-GSQ-RCO-IQ3_XXS.gguf")));
    assert!(!is_auxiliary_model_file(Path::new("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf")));

    let Some(td) = test_tmp_dir("strata_0229_gsq") else {
        return;
    };
    let mtp_dir = td.join("mtp-rt-blk40");
    std::fs::create_dir_all(&mtp_dir).unwrap();
    std::fs::write(mtp_dir.join("experts.bin"), b"x").unwrap();
    let trunk = td.join("trunk40-GSQ-RCO-IQ3_XXS.gguf");
    std::fs::write(&trunk, b"x").unwrap();

    let comps = find_model_companions(&trunk.display().to_string());
    assert_eq!(comps.mtp.as_deref(), Some(mtp_dir.to_string_lossy().as_ref()));

    let cfg = td.join("strata-qwen4-gsq.json");
    let raw = serde_json::json!({
        "exe": "component:strata-q4-lite",
        "arch": "qwen4exp_q4_lite",
        "model_name": "qwen4-35b-a3b-gsq-rco-iq3_xxs",
        "args": [
            "--pack",
            "--native", trunk.display().to_string(),
            "--kv", "int8",
            "--vision",
            "--vram-reserve-mib", "512"
        ],
        "user_args": ["--vram-reserve-mib", "512"],
        "own_gguf_files": {
            "shard1": trunk.display().to_string(),
            "mmproj": "E:\\Moden\\models\\Qwen4\\mmproj-BF16.gguf"
        },
        "vision": {
            "exe": "strata-vision.exe",
            "mmproj": "E:\\Moden\\models\\Qwen4\\mmproj-BF16.gguf",
            "gpu": false
        },
        "qwen4_mtp": mtp_dir.display().to_string(),
        "qwen4_mtp_mode": "auto",
        "qwen4_mtp_spec": 3
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

    let extra = load_strata_extra_from_config(&cfg).unwrap();
    assert_eq!(extra.vram_reserve_mib, "512");
    assert_eq!(extra.qwen4_mtp_spec, "3");
    assert_eq!(extra.qwen4_mtp, mtp_dir.display().to_string());

    let mut extra2 = extra.clone();
    extra2.vram_reserve_mib = "1024".to_string();
    extra2.qwen4_mtp_spec = "4".to_string();
    save_strata_extra_to_config(&cfg, &extra2).unwrap();
    let v1: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v1["qwen4_mtp_spec"], 4);
    assert!(v1["user_args"].as_array().unwrap().iter().any(|x| x.as_str() == Some("1024")));

    let vis = StrataVisionConfig {
        enabled: true,
        mmproj: r"E:\Moden\models\Qwen4\mmproj-Qwen4-35B-A3B-BF16.gguf".to_string(),
        gpu: false,
        max_tokens: "300".to_string(),
        threads: "12".to_string(),
    };
    save_strata_vision_to_config(&cfg, &vis).unwrap();
    let v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v2["vision"]["mmproj"], r"E:\Moden\models\Qwen4\mmproj-Qwen4-35B-A3B-BF16.gguf");
    assert_eq!(v2["own_gguf_files"]["mmproj"], r"E:\Moden\models\Qwen4\mmproj-Qwen4-35B-A3B-BF16.gguf");

    let clist = load_strata_config_companions(&cfg);
    assert!(clist.iter().any(|(l, _, ok)| l == "模型" && *ok));
    assert!(clist.iter().any(|(l, _, ok)| l == "MTP" && *ok));

    // 验证 repoint_strata_config_companion 能跨字段统一视觉路径并同步 own_gguf_files.mmproj
    let unified = r"E:\Moden\shared\mmproj-Qwen4-Unified-BF16.gguf";
    let changed = repoint_strata_config_companion(
        &cfg,
        &[r"E:\Moden\models\Qwen4\mmproj-Qwen4-35B-A3B-BF16.gguf".to_string()],
        unified,
        |a, b| a.eq_ignore_ascii_case(b),
    )
    .unwrap();
    assert!(changed);
    let v3: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v3["vision"]["mmproj"], unified);
    assert_eq!(v3["own_gguf_files"]["mmproj"], unified);

    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_v1337_llama_proc_kind_strata_entry_and_primary_model() {
    // 1. match_model_in_procs：llama 模型遇到同端口运行的 Strata 进程时不得误判为 llamacpp 运行中
    let llama_m = crate::model_store::LlamaModel {
        name: "Qwen4-GSQ".to_string(),
        path: r"E:\Moden\models\Qwen4\Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS.gguf".to_string(),
        engine: "llama".to_string(),
        ..Default::default()
    };
    let strata_proc = "500|python.exe|python.exe serve/server.py --engine strata --config strata-Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS.gguf.json --port 8080\n";
    assert!(
        !process::match_model_in_procs(&llama_m, 500, strata_proc, false),
        "非 llama-server 进程即使命令行包含同名 gguf 也不得把 llama 模型标为运行中"
    );

    // 2. strata_primary_model_file_from_config：优先选取 own_gguf_files.shard1 而非 --pack 目录
    let Some(td) = test_tmp_dir("v1337_strata_primary") else {
        return;
    };
    let pack_dir = td.join("packs").join("qwen4");
    std::fs::create_dir_all(&pack_dir).unwrap();
    let shard1 = td.join("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf");
    std::fs::write(&shard1, b"GGUF").unwrap();
    let cfg = td.join("strata-gsq.json");
    let raw = serde_json::json!({
        "args": ["--pack", pack_dir.display().to_string(), "--kv", "int8"],
        "own_gguf_files": {
            "shard1": shard1.display().to_string()
        }
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw).unwrap()).unwrap();
    let primary = strata_primary_model_file_from_config(&cfg).expect("应提取到真实模型文件");
    assert_eq!(primary, shard1.display().to_string());

    // 3. resolve_strata_server_entry：支持从 control/serve/server.py 与 .venv 查找入口
    let strata_root = td.join("Strata");
    let ctrl_serve = strata_root.join("control").join("serve");
    std::fs::create_dir_all(&ctrl_serve).unwrap();
    let server_py = ctrl_serve.join("server.py");
    std::fs::write(&server_py, b"# server").unwrap();
    let venv_py = if cfg!(windows) {
        strata_root.join(".venv").join("Scripts").join("python.exe")
    } else {
        strata_root.join(".venv").join("bin").join("python3")
    };
    std::fs::create_dir_all(venv_py.parent().unwrap()).unwrap();
    std::fs::write(&venv_py, b"py").unwrap();

    let (wd, py, srv) = tune::resolve_strata_server_entry(
        &strata_root.display().to_string(),
        "",
    );
    assert_eq!(wd, strata_root.join("control").display().to_string());
    assert_eq!(srv, server_py.display().to_string());
    assert_eq!(py, venv_py.display().to_string());

    let _ = std::fs::remove_dir_all(td);
}

#[test]
fn test_infer_strata_family_model_qwen4_gguf() {
    let mk = |path: &str, name: &str, arch: &str| crate::model_store::LlamaModel {
        name: name.to_string(),
        path: path.to_string(),
        arch: arch.to_string(),
        ..Default::default()
    };
    assert_eq!(
        launch::infer_strata_family_model(&mk(
            r"E:\Moden\models\Qwen4-35B-A3B-GSQ-RCO\Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf",
            "Qwen4-35B-A3B-GSQ-RCO",
            "qwen4exp"
        )),
        Some(("qwen4-35b-a3b", "GSQ-RCO-IQ3_XXS"))
    );
    assert_eq!(
        launch::infer_strata_family_model(&mk(
            "/models/Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf",
            "Qwen4 UD-Q4_K_XL",
            "qwen4exp"
        )),
        Some(("qwen4-35b-a3b", "UD-Q4_K_XL"))
    );
    // .strata 容器与非 Qwen4 GGUF 不注入
    assert_eq!(
        launch::infer_strata_family_model(&mk(
            "/models/Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS.strata",
            "Qwen4-35B-A3B-GSQ-RCO",
            ""
        )),
        None
    );
    assert_eq!(
        launch::infer_strata_family_model(&mk(
            "/models/Qwen3-8B-Q4_K_M.gguf",
            "Qwen3-8B",
            "qwen3"
        )),
        None
    );
}

#[test]
fn test_find_installed_strata_config_and_server_args() {
    let Some(td) = test_tmp_dir("installed_strata_cfg") else {
        return;
    };
    let install_dir = td.join("install");
    let model_dir = td.join("models").join("Qwen4-35B-A3B-GSQ-RCO");
    std::fs::create_dir_all(&install_dir).unwrap();
    std::fs::create_dir_all(&model_dir).unwrap();
    let shard1 = model_dir.join("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf");
    let other_quant = model_dir.join("Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00001-of-00002.gguf");
    std::fs::write(&shard1, b"GGUF").unwrap();
    std::fs::write(&other_quant, b"GGUF").unwrap();

    let cfg = install_dir.join("strata-qwen4-35b-a3b-gsq-rco-iq3_xxs.json");
    let json = serde_json::json!({
        "args": ["--pack", "E:/packs/iq3", "--batch", "1"],
        "own_gguf_dir": model_dir.display().to_string(),
        "own_gguf_files": {
            "shard1": shard1.display().to_string()
        }
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&json).unwrap()).unwrap();

    // 精确命中 shard1
    let found = launch::find_installed_strata_config_in_dirs(
        &shard1.display().to_string(),
        std::slice::from_ref(&install_dir),
    );
    assert_eq!(found.as_deref(), Some(cfg.as_path()));

    // 同目录不同量化文件名不得误匹配
    let not_found = launch::find_installed_strata_config_in_dirs(
        &other_quant.display().to_string(),
        std::slice::from_ref(&install_dir),
    );
    assert!(not_found.is_none());

    // 全局固定 Key 覆盖 --no-api-key 与模型单条 key，且不传 --parallel
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4".into(),
        path: shard1.display().to_string(),
        ..Default::default()
    };
    m.params.no_api_key = true;
    m.params.api_key = "per-model-key".into();
    m.params.parallel = "4".into();
    let args_global = launch::build_strata_config_server_args(
        "serve/server.py",
        &cfg,
        "8192",
        "127.0.0.1",
        &m,
        "fixed-global-key",
    );
    assert!(args_global.windows(2).any(|w| w == ["--api-key", "fixed-global-key"]));
    assert!(!args_global.iter().any(|a| a == "--no-api-key" || a == "--parallel"));

    // 未设全局 Key 时尊重 --no-api-key
    let args_no_key = launch::build_strata_config_server_args(
        "serve/server.py",
        &cfg,
        "8192",
        "127.0.0.1",
        &m,
        "",
    );
    assert!(args_no_key.iter().any(|a| a == "--no-api-key"));
    assert!(!args_no_key.iter().any(|a| a == "--api-key"));

    let _ = std::fs::remove_dir_all(td);
}

#[test]
fn test_global_strata_api_key_direct_args_and_strip_flags() {
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4-35B-A3B-GSQ-RCO".into(),
        path: r"E:\Moden\models\Qwen4-35B-A3B-GSQ-RCO\Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf".into(),
        arch: "qwen4exp".into(),
        ..Default::default()
    };
    m.params.no_api_key = true;
    m.params.api_key = "model-key".into();
    m.params.extra = "--no-api-key --api-key=extra-key --api-key extra2 --set foo=1".into();

    let args = launch::build_strata_direct_args_with_key(&m, "8192", false, "global-key-123");
    assert!(args.windows(2).any(|w| w == ["--family", "qwen4-35b-a3b"]));
    assert!(args.windows(2).any(|w| w == ["--model", "GSQ-RCO-IQ3_XXS"]));
    assert!(args.windows(2).any(|w| w == ["--api-key", "global-key-123"]));
    assert!(!args.iter().any(|a| a == "--no-api-key" || a == "extra-key" || a == "extra2" || a == "model-key"));
    assert!(args.windows(2).any(|w| w == ["--set", "foo=1"]));

    // strip_api_key_flags 保留注释与 CRLF，清理各种形式的旧 key 参数
    let bat = concat!(
        "@echo off\r\n",
        "rem @api_key keep-meta\r\n",
        "python serve\\server.py \"--engine\" \"strata\" \"--api-key\" \"old\" --no-api-key --api-key=bar --port 8080\r\n",
    );
    let stripped = launch::strip_api_key_flags(bat);
    assert!(stripped.contains("\r\n"));
    assert!(stripped.contains("rem @api_key keep-meta\r\n"));
    assert!(!stripped.contains("--no-api-key"));
    assert!(!stripped.contains("old"));
    assert!(!stripped.contains("--api-key=bar"));
    assert!(stripped.ends_with("--port 8080\r\n"));
}

#[test]
fn test_parse_strata_telemetry_json_direct_and_wrapped() {
    // 1. 直接来自 GET /v1/telemetry 的顶层 JSON
    let direct = r#"{
        "schema_version": 1,
        "source": "server-v1",
        "model": { "context": 131072 },
        "rates": { "prefill_tok_s": 1420.5, "answer_tok_s": 187.25 },
        "work": {
            "active": 1,
            "slots_effective": 2,
            "slots": [
                { "slot": 0, "held_tokens": 1396 },
                { "slot": 1, "held_tokens": 512 }
            ]
        }
    }"#;
    let s1 = parse_strata_telemetry_json(direct).expect("应能解析直出 /v1/telemetry");
    assert_eq!(s1.prefill_tok_s, Some(1420.5));
    assert_eq!(s1.answer_tok_s, Some(187.25));
    assert_eq!(s1.context, Some(131072));
    assert_eq!(s1.active, Some(1));
    assert_eq!(s1.slots, Some(2));
    assert_eq!(s1.held_tokens, Some(1908));

    // 2. 兼容 {"snapshot": {...}} 包装格式
    let wrapped = format!(r#"{{"ok": true, "snapshot": {}}}"#, direct);
    let s2 = parse_strata_telemetry_json(&wrapped).expect("应兼容 snapshot 包装");
    assert_eq!(s2.context, Some(131072));
    assert_eq!(s2.held_tokens, Some(1908));

    // 3. 非 telemetry JSON（如错误页 / 鉴权失败）应返回 None
    assert!(parse_strata_telemetry_json(r#"{"error":{"message":"unauthorized"}}"#).is_none());
    assert!(parse_strata_telemetry_json("not json").is_none());
}

#[test]
fn test_strata_run_bat_lan_host_injection() {
    let raw = "@echo off\r\n\"C:\\Strata\\python.exe\" \"C:\\Strata\\serve\\server.py\" \"--engine\" \"strata\" \"--config\" \"C:\\Strata\\strata.json\" \"--port\" \"8080\" \"--open\"\r\nif errorlevel 1 pause\r\n";
    let no_open = launch::strip_open_flag(raw);
    let port_sw = launch::rewrite_port_text(&no_open, "8080", "8190");
    let out = inject_extra_args(&port_sw, "--host 0.0.0.0 --api-key sk-test");
    assert!(out.contains("\"--port\" \"8190\""), "端口应改成 8190：{out}");
    assert!(out.contains("--host 0.0.0.0"), "应追加 --host 0.0.0.0：{out}");
    assert!(out.contains("--api-key sk-test"), "应追加 --api-key：{out}");
    assert!(!out.contains("--open"), "应剥离 --open：{out}");
    assert!(out.contains("if errorlevel 1 pause\r\n"), "不应误改后续批处理行：{out}");
}

#[test]
fn test_identify_strata_series_all_engines() {
    use tune::{identify_strata_config, identify_strata_series_from_fields};

    let q4_gguf = identify_strata_series_from_fields(
        "qwen4exp",
        "",
        "Qwen4-35B-A3B-GSQ-RCO",
        r"E:\models\Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf",
    )
    .unwrap();
    assert_eq!(q4_gguf.series, "Qwen4-35B-A3B");
    assert_eq!(q4_gguf.component, "strata-q4-lite");
    assert_eq!(q4_gguf.shape, "q4_lite");
    assert_eq!(q4_gguf.cli_family, Some("qwen4-35b-a3b"));
    assert_eq!(q4_gguf.cli_build, Some("GSQ-RCO-IQ3_XXS"));

    let ink = identify_strata_series_from_fields(
        "inkling2_loop",
        "component:strata-inkling",
        "Inkling-2-Mini",
        r"D:\models\Inkling-2-Mini-SQv2-20.strata",
    )
    .unwrap();
    assert_eq!(ink.series, "Inkling-2-Mini");
    assert_eq!(ink.component, "strata-inkling");
    assert_eq!(ink.shape, "inkling2");
    assert_eq!(ink.cli_build, Some("SQ-20"));

    let hy4 = identify_strata_series_from_fields(
        "hy4flash",
        "component:strata-hy4",
        "Hy4-Flash-SQ-64",
        r"D:\models\Hy4-Flash-SQ-64.strata",
    )
    .unwrap();
    assert_eq!(hy4.series, "Hy4-Flash");
    assert_eq!(hy4.component, "strata-hy4");
    assert_eq!(hy4.cli_build, Some("SQ-64"));

    let ling = identify_strata_series_from_fields(
        "ling32",
        "component:strata-ling32",
        "Ling-3.2-Air",
        r"D:\models\Ling-3.2-Air-SQ-96.strata",
    )
    .unwrap();
    assert_eq!(ling.series, "Ling-3.2-Air");
    assert_eq!(ling.component, "strata-ling32");
    assert_eq!(ling.cli_build, Some("SQ-96"));

    let ds = identify_strata_series_from_fields("dsv41", "component:strata-dsv41", "DeepSeek-V4.1", "").unwrap();
    assert_eq!(ds.series, "DeepSeek-V4.1");
    assert_eq!(ds.component, "strata-dsv41");

    let nc = identify_strata_series_from_fields(
        "nemochonk",
        "component:strata-nemochonk",
        "NemoChonk-Nano-95B-A7B-Ultra",
        r"D:\models\NemoChonk-Nano-95B-A7B-Ultra.strata",
    )
    .unwrap();
    assert_eq!(nc.series, "NemoChonk-Nano-95B-A7B");
    assert_eq!(nc.component, "strata-nemochonk");
    assert_eq!(nc.shape, "nemochonk");
    assert_eq!(nc.engine_tag, "nemochonk 专用");
    assert_eq!(nc.cli_family, Some("nemochonk"));
    assert_eq!(nc.cli_build, Some("Ultra"));

    let q36 = identify_strata_series_from_fields("qwen35moe", "", "Qwen3.6-35B-A3B", "").unwrap();
    assert_eq!(q36.series, "Qwen3.6-35B-A3B");
    assert_eq!(q36.component, "strata-engine");

    let sw = identify_strata_series_from_fields("qwen4exp", "", "Swift-1.5-Qwen3.8-Flash-Next", "").unwrap();
    assert_eq!(sw.series, "Swift 1.5");
    assert_eq!(sw.component, "strata-engine");

    // 验证通过 strata-*.json 运行配置识别
    let td = std::env::temp_dir().join(format!("ai_launcher_series_cfg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&td);
    std::fs::create_dir_all(&td).unwrap();
    let cfg = td.join("strata-qwen4-35b-a3b-compact.json");
    std::fs::write(
        &cfg,
        r#"{"arch":"qwen4exp_q4_lite","exe":"component:strata-q4-lite","family":"qwen4-35b-a3b","model":"Compact"}"#,
    )
    .unwrap();
    let from_cfg = identify_strata_config(&cfg).expect("应能从 JSON 识别 q4_lite 系列");
    assert_eq!(from_cfg.series, "Qwen4-35B-A3B");
    assert_eq!(from_cfg.component, "strata-q4-lite");
    assert_eq!(from_cfg.cli_build, Some("Compact"));

    let nc_cfg = td.join("strata-nemochonk-compact.json");
    std::fs::write(
        &nc_cfg,
        r#"{"exe":"component:strata-nemochonk","model_name":"nemochonk-compact","nemochonk_dmtp5":"DMTP5.strata"}"#,
    )
    .unwrap();
    let nc_from_cfg = identify_strata_config(&nc_cfg).expect("应能从 JSON 识别 nemochonk 系列");
    assert_eq!(nc_from_cfg.series, "NemoChonk-Nano-95B-A7B");
    assert_eq!(nc_from_cfg.component, "strata-nemochonk");
    assert_eq!(nc_from_cfg.cli_build, Some("Compact"));
    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_nemochonk_auxiliary_companions_and_config_roundtrip() {
    let Some(td) = test_tmp_dir("nemochonk_0236") else {
        return;
    };
    let _ = std::fs::remove_dir_all(&td);
    std::fs::create_dir_all(&td).unwrap();

    let ultra = td.join("NemoChonk-Nano-95B-A7B-Ultra.strata");
    let compact = td.join("NemoChonk-Nano-95B-A7B-Compact.strata");
    let dmtp5 = td.join("NemoChonk-Nano-95B-A7B-DMTP5.strata");
    let vision = td.join("NemoChonk-Nano-95B-A7B-Vision.strata");
    let tok_serve = td.join("tokenizer-serve");
    std::fs::create_dir_all(&tok_serve).unwrap();
    std::fs::write(tok_serve.join("tokenizer.json"), b"{}").unwrap();
    for f in [&ultra, &compact, &dmtp5, &vision] {
        std::fs::write(f, b"x").unwrap();
    }

    // 扫描辅助文件识别：DMTP5 与 Vision 不能被误当成独立主模型
    assert!(!is_auxiliary_model_file(&ultra));
    assert!(!is_auxiliary_model_file(&compact));
    assert!(is_auxiliary_model_file(&dmtp5));
    assert!(is_auxiliary_model_file(&vision));

    // 自动关联伴随权重（含 tokenizer-serve 目录）
    let comps = find_model_companions(&ultra.display().to_string());
    assert_eq!(comps.mtp.as_deref(), Some(dmtp5.to_string_lossy().as_ref()));
    assert_eq!(comps.tokenizer.as_deref(), Some(tok_serve.to_string_lossy().as_ref()));

    // user_args 中的 --ctx 应优先于 args 中的旧别名 --max-context
    let alias_cfg = td.join("strata-alias-shadow.json");
    std::fs::write(
        &alias_cfg,
        r#"{"args":["--model","m.strata","--max-context","32768","--kv-dtype","fp16"],"user_args":["--ctx","65536","--kv","q8_0"]}"#,
    )
    .unwrap();
    let alias_p = load_strata_params_from_config(&alias_cfg).unwrap();
    assert_eq!(alias_p.context, "64k");
    assert_eq!(alias_p.kv, "q8_0");

    // 运行配置参数：使用 --ctx / --kv，剥离不兼容的 Inkling/Qwen4 flag，且不改成 --batch
    let cfg = td.join("strata-nemochonk-ultra.json");
    std::fs::write(
        &cfg,
        serde_json::json!({
            "arch": "nemochonk",
            "exe": "component:strata-nemochonk",
            "args": ["--model", ultra.display().to_string()],
            "user_args": [],
            "nemochonk_dmtp5": dmtp5.display().to_string(),
            "nemochonk_vision": vision.display().to_string(),
            "nemochonk_vision_device": "cpu",
            "ui_vision_device": "yes",
            "args_written": ["--model", ultra.display().to_string(), "--vision", vision.display().to_string(), "--vision-mode", "cpu", "--dmtp5", dmtp5.display().to_string()]
        })
        .to_string(),
    )
    .unwrap();

    let mut p = load_strata_params_from_config(&cfg).unwrap();
    p.context = "128k".to_string();
    p.kv = "q8_0".to_string();
    p.turbo = "turbo".to_string();
    p.kv_offload = "auto".to_string();
    p.kv_resident = "8k".to_string();
    let ignored = save_strata_params_to_config(&cfg, &p).unwrap();
    assert!(!ignored.is_empty(), "不兼容的 Inkling/Qwen4 flag 应被明确忽略");

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    let uargs: Vec<&str> = saved["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(uargs.windows(2).any(|w| w == ["--ctx", "131072"]), "{uargs:?}");
    assert!(uargs.windows(2).any(|w| w == ["--kv", "q8_0"]), "{uargs:?}");
    assert!(!uargs.contains(&"--turbo"), "{uargs:?}");
    assert!(!uargs.contains(&"--kv-offload"), "{uargs:?}");
    // Strata 0.2.45+：NemoChonk 全 4 后端正式支持 --kv-resident
    assert!(uargs.windows(2).any(|w| w == ["--kv-resident", "8192"]), "{uargs:?}");
    assert!(!uargs.contains(&"--batch"), "{uargs:?}");

    // 视觉读写（nemochonk_vision / nemochonk_vision_device）
    let vis = load_strata_vision_from_config(&cfg).unwrap();
    assert!(vis.enabled);
    assert!(!vis.gpu);
    assert_eq!(vis.mmproj, vision.display().to_string());
    let mut vis_gpu = vis.clone();
    vis_gpu.gpu = true;
    save_strata_vision_to_config(&cfg, &vis_gpu).unwrap();
    let saved_vis: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(saved_vis["nemochonk_vision_device"].as_str(), Some("gpu"));
    assert!(saved_vis.get("vision").is_none(), "不应写入旧版 vision 对象");
    let vis_args: Vec<&str> = saved_vis["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(
        vis_args.windows(2).any(|w| w == ["--vision-mode", "gpu"]),
        "args 必须同步 --vision-mode gpu: {vis_args:?}"
    );
    let vis_args_written: Vec<&str> = saved_vis["args_written"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(
        vis_args_written.windows(2).any(|w| w == ["--vision-mode", "gpu"]),
        "args_written 必须同步 --vision-mode gpu: {vis_args_written:?}"
    );
    assert_eq!(saved_vis["ui_vision_device"].as_str(), Some("yes"));

    // 切回 CPU 与关闭视觉时，ui_vision_device 必须同步更新，不能残留 "yes"
    let mut vis_cpu = vis_gpu.clone();
    vis_cpu.gpu = false;
    save_strata_vision_to_config(&cfg, &vis_cpu).unwrap();
    let saved_cpu: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(saved_cpu["nemochonk_vision_device"].as_str(), Some("cpu"));
    assert_eq!(saved_cpu["ui_vision_device"].as_str(), Some("cpu"));

    let mut vis_off = vis_cpu.clone();
    vis_off.enabled = false;
    save_strata_vision_to_config(&cfg, &vis_off).unwrap();
    let saved_off: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert!(saved_off.get("nemochonk_vision").is_none());
    assert_eq!(saved_off["ui_vision_device"].as_str(), Some("no"));

    // 恢复视觉以便下面检查 companion
    save_strata_vision_to_config(&cfg, &vis_cpu).unwrap();

    // 伴随项与 extra（nemochonk_dmtp5 不污染 qwen4_mtp，且清理 user_args 中残留旧 --dmtp5）
    let mut raw_v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    raw_v["user_args"] = serde_json::json!(["--dmtp5", "stale_old_dmtp5.strata"]);
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw_v).unwrap()).unwrap();

    let mut extra = load_strata_extra_from_config(&cfg).unwrap();
    extra.qwen4_mtp = dmtp5.display().to_string();
    save_strata_extra_to_config(&cfg, &extra).unwrap();
    let saved_extra: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(
        saved_extra["nemochonk_dmtp5"].as_str(),
        Some(dmtp5.display().to_string().as_str())
    );
    assert!(saved_extra.get("qwen4_mtp").is_none(), "不应写入 qwen4_mtp");
    let extra_uargs: Vec<&str> = saved_extra["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(
        !extra_uargs.contains(&"--dmtp5"),
        "user_args 残留的旧 --dmtp5 应被清理: {extra_uargs:?}"
    );

    let cfg_comps = load_strata_config_companions(&cfg);
    assert!(cfg_comps.iter().any(|(l, _, ok)| l == "DMTP5" && *ok));
    assert!(cfg_comps.iter().any(|(l, _, ok)| l == "视觉" && *ok));

    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_lan_copy_filename_isolates_categories() {
    let td = std::env::temp_dir().join(format!("ai_launcher_lan_iso_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&td);
    let llama_dir = td.join("scripts").join("llama");
    let strata_dir = td.join("scripts").join("strata");
    let lan_dir = td.join("scripts").join(".lan");
    std::fs::create_dir_all(&llama_dir).unwrap();
    std::fs::create_dir_all(&strata_dir).unwrap();
    std::fs::create_dir_all(&lan_dir).unwrap();

    let p_llama = llama_dir.join("01-same.bat");
    let p_strata = strata_dir.join("01-same.bat");
    std::fs::write(&p_llama, "@echo off\r\nset \"PORT=8092\"\r\n\"%LLAMA_DIR%\\llama-server.exe\" --port %PORT%\r\n").unwrap();
    std::fs::write(&p_strata, "@echo off\r\npython serve\\server.py --engine strata --port 8080\r\n").unwrap();

    let s_llama = ModelScript {
        num: "01".into(),
        name: "same".into(),
        kind: ScriptKind::Llama,
        port: "8092".into(),
        path: p_llama.clone(),
        running: false,
        loading: false,
        model_files: Vec::new(),
        primary_model_path: None,
        strata_config: None,
        strata_model: None,
        strata_series: None,
    };
    let s_strata = ModelScript {
        num: "01".into(),
        name: "same".into(),
        kind: ScriptKind::Strata,
        port: "8080".into(),
        path: p_strata.clone(),
        running: false,
        loading: false,
        model_files: Vec::new(),
        primary_model_path: None,
        strata_config: None,
        strata_model: None,
        strata_series: None,
    };

    assert_eq!(launch::lan_copy_filename(&s_llama), "llama__01-same.bat");
    assert_eq!(launch::lan_copy_filename(&s_strata), "strata__01-same.bat");

    let c1 = launch::make_port_override_script_in(&lan_dir, &s_llama, "8090", "", false).unwrap();
    let c2 = launch::make_port_override_script_in(&lan_dir, &s_strata, "8190", "--host 0.0.0.0", false).unwrap();
    assert_ne!(c1, c2);
    assert!(c1.is_file() && c2.is_file());
    assert!(std::fs::read_to_string(&c1).unwrap().contains("8090"));
    assert!(std::fs::read_to_string(&c2).unwrap().contains("8190"));

    // 遗留无前缀孤儿文件应被清掉，两条带前缀的活跃副本应保留
    let orphan = lan_dir.join("01-same.bat");
    std::fs::write(&orphan, "stale").unwrap();
    let removed = launch::cleanup_stale_lan_copies_in(&lan_dir, &[s_llama, s_strata]);
    assert_eq!(removed, 1);
    assert!(!orphan.exists());
    assert!(c1.is_file() && c2.is_file());

    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_strata_config_bom_and_equals_flag_and_clear_base_args() {
    let Some(td) = test_tmp_dir("strata_bom_eq") else {
        return;
    };
    let cfg = td.join("strata-inkling.json");
    let json_body = r#"{
  "exe": "component:strata-inkling",
  "arch": "inkling2",
  "model_name": "inkling-2-mini",
  "args": [
    "--model", "E:\\Moden\\Inkling-2-Mini.strata",
    "--max-context=131072",
    "--turbo",
    "--kv-offload=auto",
    "--vision", "gpu"
  ],
  "idle_unload_minutes": 30,
  "port": 8080
}"#;
    std::fs::write(&cfg, format!("\u{FEFF}{}", json_body)).unwrap();

    let p = load_strata_params_from_config(&cfg).expect("BOM JSON 应能读取");
    assert_eq!(p.context, "128k");
    assert_eq!(p.turbo, "turbo");
    assert_eq!(p.kv_offload, "auto");
    assert_eq!(p.idle_unload, "30");

    let vis = load_strata_vision_from_config(&cfg).expect("视觉应能读取");
    assert!(vis.mmproj.is_empty(), "--vision gpu 关键字不能当成文件路径");

    let mut upd = p.clone();
    upd.kv = "fp8".to_string();
    upd.idle_unload = "45".to_string();
    upd.turbo.clear();
    upd.kv_offload.clear();
    let ignored = save_strata_params_to_config(&cfg, &upd).unwrap();
    assert!(ignored.is_empty(), "已知 inkling2 架构与 idle_unload 不应报不支持：{ignored:?}");

    let reloaded = load_strata_params_from_config(&cfg).unwrap();
    assert_eq!(reloaded.kv, "fp8");
    assert_eq!(reloaded.idle_unload, "45");
    assert!(reloaded.turbo.is_empty(), "清空 turbo 后重读应为空");
    assert!(reloaded.kv_offload.is_empty(), "清空 kv_offload 后重读应为空");

    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(raw["idle_unload_s"], 2700);
    assert!(raw.get("idle_unload_minutes").is_none());
    let user: Vec<&str> = raw["user_args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(user.contains(&"--kv-dtype") && user.contains(&"fp8"), "{user:?}");

    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_qwen4_gsq_rco_full_loading_items_and_companions() {
    let Some(td) = test_tmp_dir("qwen4_gsq_full") else {
        return;
    };
    let pack = td.join("pack");
    let tok = pack.join("tokenizer");
    let mdir = td.join("models");
    let mtp_dir = mdir.join("mtp-rt-blk40");
    std::fs::create_dir_all(&tok).unwrap();
    std::fs::create_dir_all(&mtp_dir).unwrap();
    std::fs::write(tok.join("tokenizer.json"), b"{}").unwrap();
    std::fs::write(mtp_dir.join("experts.bin"), b"e").unwrap();

    let shard1 = mdir.join("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf");
    let shard2 = mdir.join("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00002-of-00002.gguf");
    let trunk = mdir.join("trunk40-GSQ-RCO-IQ3_XXS.gguf");
    let expert_prof = mdir.join("expert-profile-40x256.bin");
    let mmproj = mdir.join("mmproj-BF16.gguf");
    for f in [&shard1, &shard2, &trunk, &expert_prof, &mmproj] {
        std::fs::write(f, b"data").unwrap();
    }

    let cfg = td.join("strata-qwen4-gsq.json");
    let raw = serde_json::json!({
        "exe": "component:strata-q4-lite",
        "arch": "qwen4exp_q4_lite",
        "model_name": "qwen4-35b-a3b-gsq-rco-iq3_xxs",
        "shape_title": "Qwen Qwen4-35B-A3B",
        "args": [
            "--pack", pack.display().to_string(),
            "--native", trunk.display().to_string(),
            "--native-dense-gguf", trunk.display().to_string(),
            "--ple-gguf", shard2.display().to_string(),
            "--expert-profile", expert_prof.display().to_string(),
            "--max-context", "131072",
            "--kv", "int8",
            "--vision",
            "--vram-reserve-mib", "512"
        ],
        "tokenizer": tok.display().to_string(),
        "own_gguf_dir": mdir.display().to_string(),
        "own_gguf_files": {
            "shard1": shard1.display().to_string(),
            "shard2": shard2.display().to_string(),
            "mmproj": mmproj.display().to_string()
        },
        "vision": {
            "exe": "strata-vision.exe",
            "mmproj": mmproj.display().to_string(),
            "gpu": false
        },
        "ui_vision_enabled": true,
        "ui_vision_device": "cpu",
        "qwen4_mtp": mtp_dir.display().to_string(),
        "qwen4_mtp_mode": "auto",
        "qwen4_mtp_spec": 3,
        "env": {
            "STRATA_ROUTE_TAIL_SKIP": "0"
        },
        "user_args": ["--vram-reserve-mib", "512"]
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

    let extra = load_strata_extra_from_config(&cfg).expect("应读取全部 Qwen4 加载项");
    assert_eq!(extra.pack, pack.display().to_string());
    assert_eq!(extra.native_gguf, trunk.display().to_string());
    assert_eq!(extra.native_dense_gguf, trunk.display().to_string());
    assert_eq!(extra.expert_profile, expert_prof.display().to_string());
    assert_eq!(extra.ple_gguf, shard2.display().to_string());
    assert_eq!(extra.qwen4_mtp, mtp_dir.display().to_string());
    assert!(!extra.mtp_uses_cli_flag);
    assert_eq!(extra.env_vars, "STRATA_ROUTE_TAIL_SKIP=0");

    // 无变化写回不应把 args 中的结构参数重复塞入 user_args
    save_strata_extra_to_config(&cfg, &extra).unwrap();
    let v1: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    let ua1: Vec<&str> = v1["user_args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(!ua1.contains(&"--pack") && !ua1.contains(&"--native") && !ua1.contains(&"--expert-profile"), "{ua1:?}");

    // 确认 companions 的「模型」优先 shard1 且列出 Pack/Native/PLE/Expert/MTP/视觉/Tokenizer
    let comps = load_strata_config_companions(&cfg);
    let model_comp = comps.iter().find(|(l, _, _)| l == "模型").unwrap();
    assert_eq!(model_comp.1, shard1.display().to_string());
    for expected_lbl in ["模型", "Pack", "Native", "PLE", "Expert", "MTP", "视觉", "Tokenizer"] {
        assert!(comps.iter().any(|(l, _, ok)| l == expected_lbl && *ok), "缺少 {expected_lbl}：{comps:?}");
    }

    // 修改 env 并清空 expert_profile
    let mut extra2 = extra.clone();
    extra2.expert_profile.clear();
    extra2.env_vars = "STRATA_HC_Q8=0\nSTRATA_ROUTE_TAIL_SKIP=1".to_string();
    save_strata_extra_to_config(&cfg, &extra2).unwrap();
    let extra_re = load_strata_extra_from_config(&cfg).unwrap();
    assert!(extra_re.expert_profile.is_empty());
    assert_eq!(extra_re.env_vars, "STRATA_HC_Q8=0\nSTRATA_ROUTE_TAIL_SKIP=1");

    // 识别真实 Qwen4 JSON 系列（model_name + shape_title + --native）
    let si = tune::identify_strata_config(&cfg).expect("应能识别 Qwen4 系列");
    assert_eq!(si.series, "Qwen4-35B-A3B");
    assert_eq!(si.component, "strata-q4-lite");
    assert_eq!(si.cli_build, Some("GSQ-RCO-IQ3_XXS"));

    // 另一份 strata-engine + CLI `--mtp` 配置：确认 mtp_uses_cli_flag 生效且写回 --mtp
    let cfg2 = td.join("strata-iq3_s.json");
    let raw2 = serde_json::json!({
        "exe": "component:strata-engine",
        "model_name": "qwen3.8-flash-next-iq3_s",
        "args": [
            "--pack", pack.display().to_string(),
            "--native", mdir.join("Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00001-of-00002.gguf").display().to_string(),
            "--mtp", mtp_dir.display().to_string(),
            "--max-context", "262144",
            "--kv", "int8"
        ]
    });
    std::fs::write(&cfg2, serde_json::to_string_pretty(&raw2).unwrap()).unwrap();
    let mut ex2 = load_strata_extra_from_config(&cfg2).unwrap();
    assert!(ex2.mtp_uses_cli_flag);
    assert_eq!(ex2.qwen4_mtp, mtp_dir.display().to_string());
    ex2.qwen4_mtp = "E:\\Moden\\mtp\\rt2".to_string();
    save_strata_extra_to_config(&cfg2, &ex2).unwrap();
    let v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg2).unwrap()).unwrap();
    assert!(v2.get("qwen4_mtp").is_none(), "strata-engine 配置应写 --mtp 而非 qwen4_mtp");
    let ua2: Vec<&str> = v2["user_args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(ua2.contains(&"--mtp") && ua2.contains(&"E:\\Moden\\mtp\\rt2"), "{ua2:?}");
    let si2 = tune::identify_strata_config(&cfg2).expect("应识别 Qwen3.8-Flash-Next");
    assert_eq!(si2.series, "Qwen3.8-Flash-Next");
    assert_eq!(si2.component, "strata-engine");

    let _ = std::fs::remove_dir_all(&td);
}


#[test]
fn test_find_companions_expert_profile_and_parent_mmproj() {
    let Some(td) = test_tmp_dir("comp_expert_parent_mm") else {
        return;
    };
    let sub = td.join("qwen38-flash-next-orca");
    std::fs::create_dir_all(&sub).unwrap();
    let main_gguf = sub.join("Qwen3.8-Flash-Next-Uncensored-IQ3_XXS-00001-of-00002.gguf");
    let expert_bin = sub.join("expert-profile-40x256.bin");
    let parent_match_mm = td.join("mmproj-Qwen3.8-Flash-Next-BF16.gguf");
    let parent_other_mm = td.join("mmproj-Unrelated-Model-F16.gguf");
    for p in [&main_gguf, &expert_bin, &parent_match_mm, &parent_other_mm] {
        std::fs::write(p, b"x").unwrap();
    }

    let comps = find_model_companions(&main_gguf.display().to_string());
    assert_eq!(
        comps.expert_profile.as_deref(),
        Some(expert_bin.to_string_lossy().as_ref()),
        "应自动发现 expert-profile-*.bin"
    );

    let all_mm = find_all_mmproj(&main_gguf.display().to_string());
    assert_eq!(
        all_mm,
        vec![parent_match_mm.display().to_string()],
        "父目录共享 mmproj 仅高词元重合时应匹配，无关 mmproj 不应误匹配"
    );

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_script_matches_model_by_path_shard_and_strata_json() {
    let Some(td) = test_tmp_dir("same_model_match") else {
        return;
    };
    let mdir = td.join("Qwen4-35B-A3B-GSQ-RCO");
    let strata_dir = td.join("Strata");
    std::fs::create_dir_all(&mdir).unwrap();
    std::fs::create_dir_all(&strata_dir).unwrap();

    let shard1 = mdir.join("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf");
    let shard2 = mdir.join("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00002-of-00002.gguf");
    let trunk = mdir.join("trunk40-GSQ-RCO-IQ3_XXS.gguf");
    std::fs::write(&shard1, b"x").unwrap();
    std::fs::write(&shard2, b"x").unwrap();
    std::fs::write(&trunk, b"x").unwrap();

    let cfg = strata_dir.join("strata-qwen4-35b-a3b-gsq-rco-iq3_xxs.json");
    let raw_cfg = serde_json::json!({
        "exe": "component:strata-q4-lite",
        "model_name": "qwen4-35b-a3b-gsq-rco-iq3_xxs",
        "own_gguf_dir": mdir.display().to_string(),
        "own_gguf_files": {
            "shard1": shard1.display().to_string(),
            "shard2": shard2.display().to_string()
        },
        "args": ["--native", trunk.display().to_string(), "--port", "8080"]
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw_cfg).unwrap()).unwrap();

    // 1. 直接路径 & 多分片归一化匹配
    assert!(paths_same_model(
        &shard1.to_string_lossy().replace('\\', "/"),
        &shard2.display().to_string(),
    ));

    // 2. 模型库条目使用 shard1，Strata 脚本通过 --config 关联同一个 strata-qwen4-*.json（哪怕其 --native 指向 trunk40）
    let model = crate::model_store::LlamaModel {
        name: "Qwen4-GSQ".into(),
        path: shard1.display().to_string(),
        engine: "strata".into(),
        ..Default::default()
    };
    let s_json = ModelScript {
        num: "02".into(),
        name: "qwen4".into(),
        kind: ScriptKind::Strata,
        port: "8080".into(),
        path: td.join("02-qwen4.bat"),
        running: false,
        loading: false,
        model_files: Vec::new(),
        primary_model_path: Some(trunk.display().to_string()),
        strata_config: Some(cfg.display().to_string()),
        strata_model: None,
        strata_series: None,
    };
    assert!(script_matches_model(&s_json, &model, Some(&cfg)));
    assert!(script_matches_model(&s_json, &model, None));

    // 3. Llama 脚本使用 shard2，模型库使用 shard1 -> 也应判定为同一模型
    let s_llama = ModelScript {
        num: "01".into(),
        name: "llama-qwen4".into(),
        kind: ScriptKind::Llama,
        port: "8092".into(),
        path: td.join("01-qwen4.bat"),
        running: false,
        loading: false,
        model_files: Vec::new(),
        primary_model_path: Some(shard2.display().to_string()),
        strata_config: None,
        strata_model: None,
        strata_series: None,
    };
    assert!(script_matches_model(&s_llama, &model, None));

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_scan_scripts_populates_strata_json_model_file_and_invalidates_on_json_edit() {
    let Some(td) = test_tmp_dir("scan_strata_cache") else {
        return;
    };
    let strata_sub = td.join("strata");
    let mdir = td.join("models");
    std::fs::create_dir_all(&strata_sub).unwrap();
    std::fs::create_dir_all(&mdir).unwrap();

    let trunk_a = mdir.join("trunk40-A.gguf");
    let trunk_b = mdir.join("trunk40-B-updated.gguf");
    std::fs::write(&trunk_a, b"a").unwrap();
    std::fs::write(&trunk_b, b"b").unwrap();

    let cfg = strata_sub.join("strata-test.json");
    let bat_ext = if cfg!(windows) { "bat" } else { "sh" };
    let bat = strata_sub.join(format!("01-test.{}", bat_ext));

    std::fs::write(
        &cfg,
        serde_json::to_string_pretty(&serde_json::json!({
            "exe": "strata",
            "model_name": "qwen4-test",
            "port": 8199,
            "args": ["--native", trunk_a.display().to_string()]
        }))
        .unwrap(),
    )
    .unwrap();

    // intentionally omit --port / @port from script to verify Strata JSON port fallback
    let script_body = if cfg!(windows) {
        format!(
            "@echo off\r\nrem @kind strata\r\n\"py.exe\" \"serve\\server.py\" --engine strata --config \"{}\"\r\n",
            cfg.display()
        )
    } else {
        format!(
            "#!/usr/bin/env bash\n# @kind strata\npython3 serve/server.py --engine strata --config \"{}\"\n",
            cfg.display()
        )
    };
    std::fs::write(&bat, &script_body).unwrap();

    let first = scan_scripts_in(&td);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].port, "8199");
    assert_eq!(
        first[0].primary_model_path.as_deref(),
        Some(trunk_a.to_string_lossy().as_ref())
    );
    assert!(first[0]
        .model_files
        .iter()
        .any(|f| f == "trunk40-A.gguf"));

    // Modify JSON file (different size/content) WITHOUT touching the script file
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(
        &cfg,
        serde_json::to_string_pretty(&serde_json::json!({
            "exe": "strata",
            "model_name": "qwen4-test",
            "port": 8288,
            "args": ["--native", trunk_b.display().to_string(), "--max-context", "65536"]
        }))
        .unwrap(),
    )
    .unwrap();

    let second = scan_scripts_in(&td);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].port, "8288", "修改关联 JSON 后应自动失效缓存并读到新端口");
    assert_eq!(
        second[0].primary_model_path.as_deref(),
        Some(trunk_b.to_string_lossy().as_ref()),
        "修改关联 JSON 后应自动更新 primary_model_path"
    );

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_find_existing_script_for_strata_json_prevents_duplicates() {
    let Some(td) = test_tmp_dir("dedup_strata_json") else {
        return;
    };
    let cfg = td.join("strata-dup.json");
    std::fs::write(&cfg, r#"{"args": []}"#).unwrap();

    let scripts = vec![ModelScript {
        num: "03".into(),
        name: "dup-model".into(),
        kind: ScriptKind::Strata,
        port: "8190".into(),
        path: td.join("03-dup.bat"),
        running: false,
        loading: false,
        model_files: Vec::new(),
        primary_model_path: None,
        strata_config: Some(cfg.display().to_string()),
        strata_model: None,
        strata_series: None,
    }];

    let via_relative_dot = td.join(".").join("strata-dup.json");
    let found = find_existing_script_for_strata_json(&scripts, &via_relative_dot)
        .expect("同一 canonical JSON 应命中已导入脚本");
    assert_eq!(found.num, "03");

    let other_cfg = td.join("strata-other.json");
    std::fs::write(&other_cfg, r#"{"args": []}"#).unwrap();
    assert!(find_existing_script_for_strata_json(&scripts, &other_cfg).is_none());

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_match_model_in_procs_strata_json_after_restart() {
    let Some(td) = test_tmp_dir("strata_proc_restart") else {
        return;
    };
    let cfg = td.join("strata-qwen4-gsq.json");
    let trunk = td.join("trunk40-GSQ-RCO-IQ3_XXS.gguf");
    std::fs::write(&trunk, b"x").unwrap();
    std::fs::write(
        &cfg,
        serde_json::to_string_pretty(&serde_json::json!({
            "exe": "component:strata-q4-lite",
            "args": ["--native", trunk.display().to_string()]
        }))
        .unwrap(),
    )
    .unwrap();

    let model = crate::model_store::LlamaModel {
        name: "Qwen4-35B-A3B".into(),
        path: td
            .join("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf")
            .display()
            .to_string(),
        engine: "strata".into(),
        ..Default::default()
    };

    let procs = format!(
        "777|python.exe|\"py.exe\" \"serve\\server.py\" --engine strata --config \"{}\" --port 8190\n",
        cfg.display()
    );
    assert!(
        process::match_model_in_procs_with_cfg(&model, 777, &procs, false, Some(&cfg)),
        "重启后即使 owned_by_launcher=false 且 CLI 仅含 strata-*.json，也应识别模型库条目在运行"
    );

    let other_procs = "778|python.exe|\"py.exe\" \"serve\\server.py\" --engine strata --config \"D:\\other\\strata-other.json\" --port 8190\n";
    assert!(
        !process::match_model_in_procs_with_cfg(&model, 778, other_procs, false, Some(&cfg)),
        "不同的 strata JSON 不得误点亮当前模型"
    );

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_strata_direct_args_thinking_and_effort() {
    let m = crate::model_store::LlamaModel {
        name: "Qwen4-Direct".into(),
        path: r"E:\Moden\Qwen4\Qwen4-35B-A3B-IQ4_XS.gguf".into(),
        port: "8192".into(),
        engine: "strata".into(),
        params: crate::model_store::ModelParams {
            reasoning: "off".into(),
            reasoning_effort: "high".into(),
            ple_gguf: r"E:\Moden\Qwen4\ple.gguf".into(),
            ngram: r"E:\Moden\Qwen4\ngram.bin".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let args = launch::build_strata_direct_args_with_key(&m, "8192", false, "secret");
    assert!(args.windows(2).any(|w| w == ["--thinking", "off"]), "{args:?}");
    assert!(args.windows(2).any(|w| w == ["--effort", "high"]), "{args:?}");
    assert!(!args.iter().any(|a| a == "--ple-gguf" || a == "--ngram" || a == "--expert-profile"));
}

#[test]
fn test_strata_config_prefers_live_cwd_and_repairs_stale_cwd() {
    let Some(td) = test_tmp_dir("strata_cwd_heal") else {
        return;
    };
    let install_dir = td.join("install");
    let model_dir = td.join("models");
    let live_ctrl = td.join("control_0_1_75_2");
    let stale_ctrl = td.join("control_0_1_74_4_deleted");
    std::fs::create_dir_all(&install_dir).unwrap();
    std::fs::create_dir_all(&model_dir).unwrap();
    std::fs::create_dir_all(&live_ctrl).unwrap();

    let model_file = model_dir.join("Inkling-2-Mini-UD-Q4_K_XL.gguf");
    std::fs::write(&model_file, b"GGUF").unwrap();

    // 字母序更靠前但 cwd 已被删掉的 custom JSON
    let stale_cfg = install_dir.join("strata-inkling-2-mini-custom-ud-q4-k-xl.json");
    let stale_json = serde_json::json!({
        "args": ["--native", model_file.display().to_string()],
        "cwd": stale_ctrl.display().to_string(),
        "model_name": "inkling-custom"
    });
    std::fs::write(&stale_cfg, serde_json::to_string_pretty(&stale_json).unwrap()).unwrap();

    // 字母序较后但 cwd 目录实际存在的 JSON
    let live_cfg = install_dir.join("strata-inkling-2-mini-ud-q4_k_xl.json");
    let live_json = serde_json::json!({
        "args": ["--native", model_file.display().to_string()],
        "cwd": live_ctrl.display().to_string(),
        "model_name": "inkling-std"
    });
    std::fs::write(&live_cfg, serde_json::to_string_pretty(&live_json).unwrap()).unwrap();

    let picked = launch::find_installed_strata_config_in_dirs(
        &model_file.display().to_string(),
        std::slice::from_ref(&install_dir),
    );
    assert_eq!(
        picked.as_deref(),
        Some(live_cfg.as_path()),
        "同模型存在多份 strata JSON 时，应优先选择 cwd 目录存活的那一份"
    );

    // 删掉 live_cfg 后应能回退选到 stale_cfg 并通过自愈 helper 修复 cwd
    std::fs::remove_file(&live_cfg).unwrap();
    let fallback = launch::find_installed_strata_config_in_dirs(
        &model_file.display().to_string(),
        std::slice::from_ref(&install_dir),
    );
    assert_eq!(fallback.as_deref(), Some(stale_cfg.as_path()));

    assert!(
        tune::repair_stale_strata_config_cwd(&stale_cfg, &live_ctrl.display().to_string()),
        "stale cwd 应被修复写回有效目录"
    );
    let repaired: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&stale_cfg).unwrap()).unwrap();
    assert_eq!(
        repaired.get("cwd").and_then(|v| v.as_str()),
        Some(live_ctrl.display().to_string().as_str())
    );

    // 已是有效目录时幂等返回 false
    assert!(
        !tune::repair_stale_strata_config_cwd(&stale_cfg, &live_ctrl.display().to_string()),
        "cwd 目录已存在时不应重复重写"
    );

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_find_shared_ple_file_and_stage_hardlink() {
    let Some(td) = test_tmp_dir("shared_ple_stage") else {
        return;
    };
    let shared_dir = td.join("qwen4-shared");
    let ablit_dir = td.join("qwen4-abliterated");
    std::fs::create_dir_all(&shared_dir).unwrap();
    std::fs::create_dir_all(&ablit_dir).unwrap();

    let model_file = ablit_dir.join("Qwen4-35B-A3B-Balanced-abliterated.strata");
    std::fs::write(&model_file, b"STRA").unwrap();

    let ple_src = shared_dir.join("Qwen4-35B-A3B-PLE-Q8_0.gguf");
    let ple_done = shared_dir.join("Qwen4-35B-A3B-PLE-Q8_0.gguf.done");
    std::fs::write(&ple_src, b"PLE_DATA_12345").unwrap();
    std::fs::write(&ple_done, b"sha256 deadbeef\n").unwrap();

    // 应能从兄弟目录发现 Qwen4-35B-A3B-PLE-Q8_0.gguf（且忽略 .done）
    let found = find_shared_ple_file(&model_file.display().to_string(), &[]);
    assert_eq!(found.as_deref(), Some(ple_src.to_string_lossy().as_ref()));

    // 无关模型家族（零词元重合）不应错挂 Qwen4 的共享 PLE
    let other_dir = td.join("gemma-other");
    std::fs::create_dir_all(&other_dir).unwrap();
    let other_model = other_dir.join("Gemma4-E4B-Q4_K_M.gguf");
    std::fs::write(&other_model, b"GGUF").unwrap();
    assert_eq!(
        find_shared_ple_file(&other_model.display().to_string(), &[]),
        None
    );

    // 首次链接应创建同目录硬链接与 .done 校验标记
    let staged = launch::stage_strata_ple_into_model_dir(
        &model_file.display().to_string(),
        &ple_src.display().to_string(),
    )
    .unwrap();
    let expected_dst = ablit_dir.join("Qwen4-35B-A3B-PLE-Q8_0.gguf");
    assert_eq!(staged.as_deref(), Some(expected_dst.as_path()));
    assert_eq!(std::fs::read(&expected_dst).unwrap(), b"PLE_DATA_12345");
    assert!(ablit_dir.join("Qwen4-35B-A3B-PLE-Q8_0.gguf.done").is_file());

    // 二次调用幂等
    let staged2 = launch::stage_strata_ple_into_model_dir(
        &model_file.display().to_string(),
        &ple_src.display().to_string(),
    )
    .unwrap();
    assert_eq!(staged2.as_deref(), Some(expected_dst.as_path()));

    // 源文件路径不存在时报错拒绝
    let missing = td.join("missing-PLE-Q8_0.gguf");
    let err = launch::stage_strata_ple_into_model_dir(
        &model_file.display().to_string(),
        &missing.display().to_string(),
    );
    assert!(err.is_err());

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_strata_direct_args_infers_ple_quant_without_passing_ple_gguf() {
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4-35B-A3B-Balanced-abliterated".into(),
        path: r"E:\Moden\models\Qwen4-35B-A3B-abliterated-Strata\Qwen4-35B-A3B-Balanced-abliterated.strata".into(),
        engine: "strata".into(),
        ..Default::default()
    };
    m.params.ple_gguf = r"E:\Moden\models\qwen4-35b-a3b\Qwen4-35B-A3B-PLE-Q8_0.gguf".into();
    let args_q8 = launch::build_strata_direct_args_with_key(&m, "8194", false, "");
    assert!(args_q8.windows(2).any(|w| w == ["--ple", "q8"]), "{args_q8:?}");
    assert!(!args_q8.iter().any(|a| a == "--ple-gguf"), "{args_q8:?}");

    m.params.ple_gguf = r"E:\Moden\models\qwen4-35b-a3b\Qwen4-35B-A3B-PLE-Q4_K_M.gguf".into();
    let args_q4 = launch::build_strata_direct_args_with_key(&m, "8194", false, "");
    assert!(args_q4.windows(2).any(|w| w == ["--ple", "q4"]), "{args_q4:?}");
    assert!(!args_q4.iter().any(|a| a == "--ple-gguf"), "{args_q4:?}");

    // 用户 extra 显式指定 --ple 时不重复追加
    m.params.extra = "--ple q4".into();
    m.params.ple_gguf = r"E:\Moden\models\qwen4-35b-a3b\Qwen4-35B-A3B-PLE-Q8_0.gguf".into();
    let args_override = launch::build_strata_direct_args_with_key(&m, "8194", false, "");
    assert_eq!(args_override.iter().filter(|a| a.as_str() == "--ple").count(), 1, "{args_override:?}");
}

#[test]
fn test_repair_missing_strata_config_tokenizer_from_sibling_pack_and_peer_json() {
    let Some(td) = test_tmp_dir("strata_tok_repair") else {
        return;
    };
    let packs = td.join("packs");
    let balanced_tok = packs.join("qwen4-35b-a3b-balanced").join("tokenizer");
    let custom_tok_missing = packs
        .join("qwen4-35b-a3b-custom-qwen4-35b-a3b-balanced")
        .join("tokenizer");
    let install_dir = td.join("install");
    std::fs::create_dir_all(&balanced_tok).unwrap();
    std::fs::create_dir_all(&install_dir).unwrap();
    std::fs::write(balanced_tok.join("vocab.json"), b"{}").unwrap();

    // Case 1: 同家族 pack 命中并自动修复，二次调用幂等返回 false
    let custom_cfg = install_dir.join("strata-qwen4-35b-a3b-custom-qwen4-35b-a3b-balanced.json");
    let custom_json = serde_json::json!({
        "arch": "qwen4exp_q4_lite",
        "args": ["--model", "E:/m/q4.strata"],
        "base_family": "qwen4-35b-a3b",
        "base_model": "Balanced",
        "model_name": "qwen4-35b-a3b-custom-qwen4-35b-a3b-balanced",
        "tokenizer": custom_tok_missing.display().to_string(),
    });
    std::fs::write(&custom_cfg, serde_json::to_string_pretty(&custom_json).unwrap()).unwrap();
    assert!(!tune::strata_config_tokenizer_is_valid(&custom_cfg));
    assert!(tune::repair_missing_strata_config_tokenizer(&custom_cfg));
    assert!(tune::strata_config_tokenizer_is_valid(&custom_cfg));
    let repaired: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&custom_cfg).unwrap()).unwrap();
    assert_eq!(
        repaired.get("tokenizer").and_then(|s| s.as_str()),
        Some(balanced_tok.display().to_string().as_str())
    );
    assert!(
        !tune::repair_missing_strata_config_tokenizer(&custom_cfg),
        "已修复后再次调用应幂等返回 false"
    );

    // Case 2: 不相关家族 (inkling-2-mini) 不应错用 qwen4-35b-a3b 的词表
    let ink_cfg = install_dir.join("strata-inkling-2-mini-custom.json");
    let ink_json = serde_json::json!({
        "arch": "inkling2_loop",
        "args": ["--native", "E:/m/ink.gguf"],
        "base_family": "inkling-2-mini",
        "model_name": "inkling-2-mini-custom",
        "tokenizer": packs.join("inkling-2-mini-custom").join("tokenizer").display().to_string(),
    });
    std::fs::write(&ink_cfg, serde_json::to_string_pretty(&ink_json).unwrap()).unwrap();
    assert!(!tune::repair_missing_strata_config_tokenizer(&ink_cfg));

    // Case 3: packs 下无匹配时，回退从同安装目录下同 arch 的 peer strata-*.json 补齐
    let install_peer = td.join("install_peer");
    std::fs::create_dir_all(&install_peer).unwrap();
    let other_tok = td.join("alt_qwen_tok");
    std::fs::create_dir_all(&other_tok).unwrap();
    std::fs::write(other_tok.join("vocab.json"), b"{}").unwrap();
    let peer_cfg = install_peer.join("strata-qwen4-35b-a3b-peer.json");
    let peer_json = serde_json::json!({
        "arch": "qwen4exp_q4_lite",
        "args": ["--model", "E:/m/peer.strata"],
        "model_name": "qwen4-peer",
        "tokenizer": other_tok.display().to_string(),
    });
    std::fs::write(&peer_cfg, serde_json::to_string_pretty(&peer_json).unwrap()).unwrap();

    let orphan_cfg = install_peer.join("strata-qwen4-35b-a3b-orphan.json");
    let orphan_json = serde_json::json!({
        "arch": "qwen4exp_q4_lite",
        "args": ["--model", "E:/m/orphan.strata"],
        "model_name": "qwen4-orphan",
        "tokenizer": td.join("nonexistent_packs").join("orphan").join("tokenizer").display().to_string(),
    });
    std::fs::write(&orphan_cfg, serde_json::to_string_pretty(&orphan_json).unwrap()).unwrap();
    assert!(tune::repair_missing_strata_config_tokenizer(&orphan_cfg));
    let repaired_orphan: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&orphan_cfg).unwrap()).unwrap();
    assert_eq!(
        repaired_orphan.get("tokenizer").and_then(|s| s.as_str()),
        Some(other_tok.display().to_string().as_str())
    );

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_q4_lite_strips_incompatible_kv_offload_and_resident_flags() {
    let Some(td) = test_tmp_dir("q4_lite_flags") else {
        return;
    };
    let q4_cfg = td.join("strata-qwen4-35b-a3b-custom-balanced.json");
    let q4_json = serde_json::json!({
        "exe": "component:strata-q4-lite/strata-q4-lite",
        "arch": "qwen4exp_q4_lite",
        "args": ["--model", "E:/m/q4.strata", "--ple-gguf", "E:/m/ple.gguf", "--max-ctx", "131072", "--kv", "int8"],
        "user_args": ["--max-ctx", "131072", "--parallel", "1", "--kv", "int8", "--kv-offload", "auto", "--kv-resident", "8192", "--turbo"],
        "port": 8080
    });
    std::fs::write(&q4_cfg, serde_json::to_string_pretty(&q4_json).unwrap()).unwrap();

    assert!(!tune::strata_config_args_are_compatible(&q4_cfg));
    assert!(tune::repair_incompatible_strata_config_args(&q4_cfg));
    assert!(tune::strata_config_args_are_compatible(&q4_cfg));

    let reloaded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&q4_cfg).unwrap()).unwrap();
    let uargs: Vec<String> = reloaded["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    // Strata 0.2.34–0.2.37：旧独立程序引用迁移为保留 q4_lite 形状组件的 `component:strata-q4-lite`
    // （避免在 0.2.37 下把 Qwen4 0.1.89 误降级到旧版 components/engine 0.1.84）；并发槽改写成 --batch；主引擎支持 --kv-resident，予以保留
    assert_eq!(
        reloaded["exe"].as_str(),
        Some("component:strata-q4-lite"),
        "旧 strata-q4-lite 独立程序引用应迁为 component:strata-q4-lite"
    );
    assert_eq!(
        uargs,
        vec!["--max-ctx", "131072", "--batch", "1", "--kv", "int8", "--kv-resident", "8192"]
    );
    assert_eq!(reloaded["env"].get("STRATA_QWEN4_ON_MAIN"), None);
    assert!(
        !tune::repair_incompatible_strata_config_args(&q4_cfg),
        "清理完成后二次调用应幂等返回 false"
    );

    // Strata 0.2.37：已使用 `component:strata-q4-lite`（q4_lite 0.1.89 形状包）的配置绝不能被改写为 `component:strata`
    let q4_0237_cfg = td.join("strata-qwen4-35b-a3b-gsq-rco-q4_k_s.json");
    let q4_0237_json = serde_json::json!({
        "exe": "component:strata-q4-lite",
        "arch": "qwen4exp_q4_lite",
        "args": ["--pack", "E:/p", "--native", "E:/m/t.gguf", "--kv", "int8", "--max-context", "262144"],
        "user_args": ["--vram-reserve-mib", "512"],
        "port": 8080,
        "state_epoch": 2
    });
    std::fs::write(&q4_0237_cfg, serde_json::to_string_pretty(&q4_0237_json).unwrap()).unwrap();
    assert!(!tune::strata_cfg_uses_legacy_q4_lite(&q4_0237_cfg));
    assert!(!tune::repair_incompatible_strata_config_args(&q4_0237_cfg));
    let q4_0237_after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&q4_0237_cfg).unwrap()).unwrap();
    assert_eq!(
        q4_0237_after["exe"].as_str(),
        Some("component:strata-q4-lite"),
        "component:strata-q4-lite 必须保留以指向 0.2.37 q4_lite 0.1.89"
    );

    // 后续调用 save_strata_params_to_config 即使带 Inkling 参数也绝不能写回 q4-lite user_args
    let mut sp = load_strata_params_from_config(&q4_cfg).unwrap();
    sp.kv_offload = "auto".into();
    sp.kv_resident = "8k".into();
    sp.turbo = "turbo".into();
    sp.fast_kernels = true;
    sp.kv_prealloc = true;
    let ignored = save_strata_params_to_config(&q4_cfg, &sp).unwrap();
    assert!(!ignored.is_empty());
    assert!(tune::strata_config_args_are_compatible(&q4_cfg));
    let after_save: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&q4_cfg).unwrap()).unwrap();
    let uargs2: Vec<String> = after_save["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    assert!(
        !uargs2.iter().any(|a| matches!(a.as_str(), "--kv-offload" | "--turbo" | "--turbo-max" | "--fast-kernels" | "--kv-prealloc")),
        "主引擎上的 Qwen4 仍不接受 --kv-offload/--turbo/--fast-kernels/--kv-prealloc: {uargs2:?}"
    );
    assert!(!uargs2.iter().any(|a| a == "--parallel"), "应为 --batch: {uargs2:?}");

    // 对照：Inkling 引擎应正常保留 --kv-offload auto 和 --turbo
    let ink_cfg = td.join("strata-inkling.json");
    let ink_json = serde_json::json!({
        "exe": "component:strata-inkling",
        "arch": "inkling2_loop",
        "args": ["--native", "E:/m/ink.gguf"],
        "port": 8080
    });
    std::fs::write(&ink_cfg, serde_json::to_string_pretty(&ink_json).unwrap()).unwrap();
    let ink_sp = StrataTuneParams {
        kv_offload: "auto".into(),
        turbo: "turbo".into(),
        ..Default::default()
    };
    let ink_ignored = save_strata_params_to_config(&ink_cfg, &ink_sp).unwrap();
    assert!(ink_ignored.is_empty(), "{ink_ignored:?}");
    let ink_saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ink_cfg).unwrap()).unwrap();
    let ink_uargs: Vec<String> = ink_saved["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    assert!(ink_uargs.windows(2).any(|w| w == ["--kv-offload", "auto"]));
    assert!(ink_uargs.iter().any(|a| a == "--turbo"));

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_canonical_q4_lite_model_name_for_custom_cfg() {
    let Some(td) = test_tmp_dir("q4_canon_name") else {
        return;
    };

    // 1. 自定义 Qwen4 .strata（custom model_name + base_model=Balanced）-> 应映射为 qwen4-35b-a3b-balanced
    let custom_cfg = td.join("strata-q4-custom.json");
    let custom_json = serde_json::json!({
        "exe": "component:strata-q4-lite/strata-q4-lite",
        "arch": "qwen4exp_q4_lite",
        "base_model": "Balanced",
        "model_name": "qwen4-35b-a3b-custom-qwen4-35b-a3b-balanced",
        "args": ["--model", "E:/Moden/Qwen4-35B-A3B-Balanced-abliterated.strata", "--vision", "E:/Moden/Qwen4-35B-A3B-Vision.strata"]
    });
    std::fs::write(&custom_cfg, serde_json::to_string_pretty(&custom_json).unwrap()).unwrap();
    assert_eq!(
        tune::canonical_q4_lite_model_name_for_custom_cfg(&custom_cfg).as_deref(),
        Some("qwen4-35b-a3b-balanced")
    );

    // 2. rewrite_strata_config_model_name 写回后再次检测应返回 None（已规范）
    assert!(tune::rewrite_strata_config_model_name(&custom_cfg, "qwen4-35b-a3b-balanced"));
    assert_eq!(tune::canonical_q4_lite_model_name_for_custom_cfg(&custom_cfg), None);

    // 3. 无 base_model 时从文件名推断 compact
    let compact_cfg = td.join("strata-q4-compact.json");
    let compact_json = serde_json::json!({
        "exe": "component:strata-q4-lite/strata-q4-lite",
        "arch": "qwen4exp_q4_lite",
        "model_name": "my-qwen4-finetune",
        "args": ["--model", "E:/Moden/Qwen4-35B-A3B-Compact-abliterated.strata"]
    });
    std::fs::write(&compact_cfg, serde_json::to_string_pretty(&compact_json).unwrap()).unwrap();
    assert_eq!(
        tune::canonical_q4_lite_model_name_for_custom_cfg(&compact_cfg).as_deref(),
        Some("qwen4-35b-a3b-compact")
    );

    // 4. 官方规范文件名即使 model_name 不同也返回 None
    let official_cfg = td.join("strata-q4-ultra.json");
    let official_json = serde_json::json!({
        "exe": "component:strata-q4-lite/strata-q4-lite",
        "model_name": "custom-bench",
        "args": ["--model", "E:/Moden/Qwen4-35B-A3B-Ultra.strata"]
    });
    std::fs::write(&official_cfg, serde_json::to_string_pretty(&official_json).unwrap()).unwrap();
    assert_eq!(tune::canonical_q4_lite_model_name_for_custom_cfg(&official_cfg), None);

    // 5. GGUF 与 Inkling 均不受影响
    let gguf_cfg = td.join("strata-q4-gguf.json");
    let gguf_json = serde_json::json!({
        "exe": "component:strata-q4-lite",
        "model_name": "qwen4-custom-gguf",
        "args": ["--native", "E:/Moden/Qwen4-35B-A3B-IQ4_XS.gguf"]
    });
    std::fs::write(&gguf_cfg, serde_json::to_string_pretty(&gguf_json).unwrap()).unwrap();
    assert_eq!(tune::canonical_q4_lite_model_name_for_custom_cfg(&gguf_cfg), None);

    let ink_cfg = td.join("strata-ink.json");
    let ink_json = serde_json::json!({
        "exe": "component:strata-inkling",
        "model_name": "inkling-custom",
        "args": ["--native", "E:/Moden/Inkling-2-Mini.gguf"]
    });
    std::fs::write(&ink_cfg, serde_json::to_string_pretty(&ink_json).unwrap()).unwrap();
    assert_eq!(tune::canonical_q4_lite_model_name_for_custom_cfg(&ink_cfg), None);

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_strata_0237_qwen4_catalog_builds_detection() {
    use tune::identify_strata_series_from_fields;

    let abl_q4 = identify_strata_series_from_fields(
        "qwen4exp_q4_lite",
        "component:strata-q4-lite",
        "Qwen4-35B-A3B-GSQ-RCO-Q4_K_S-abliterated",
        "E:/models/Qwen4-35B-A3B-GSQ-RCO-Q4_K_S-abliterated-00001-of-00002.gguf",
    )
    .expect("应识别 GSQ-RCO-Q4_K_S-abliterated");
    assert_eq!(abl_q4.cli_build, Some("GSQ-RCO-Q4_K_S-abliterated"));

    for build in [
        "AD-Uncensored-IQ2_XXS",
        "AD-Uncensored-IQ2_XS",
        "AD-Uncensored-IQ3_S",
        "AD-Uncensored-IQ4_XS",
        "AD-Uncensored-Q4_K_M",
        "AD-Uncensored-Q5_K_M",
        "AD-Uncensored-Q6_K",
        "AD-Uncensored-Q8_0",
    ] {
        let si = identify_strata_series_from_fields(
            "qwen4exp_q4_lite",
            "component:strata-q4-lite",
            &format!("Qwen4-35B-A3B-{build}"),
            "",
        )
        .expect("应识别 AtomicChat Uncensored v6 构建");
        assert_eq!(si.cli_build, Some(build), "构建档位识别不匹配: {build}");
    }
}

#[test]
fn test_audit_strata_fixes_canonical_ctx_vision_null_and_nemochonk_sync() {
    let Some(td) = test_tmp_dir("audit_strata_fixes") else {
        return;
    };

    // 1. canonical_q4_lite_model_name_for_custom_cfg 在迁移后的 component:strata-q4-lite 上仍须生效，且不误伤 GGUF
    let custom_strata = td.join("custom-q4.json");
    std::fs::write(
        &custom_strata,
        serde_json::to_string_pretty(&serde_json::json!({
            "exe": "component:strata-q4-lite",
            "arch": "qwen4exp_q4_lite",
            "model_name": "qwen4-35b-a3b-custom-balanced",
            "args": ["--model", "E:/m/custom-abliterated.strata", "--ple-gguf", "E:/m/ple.gguf"]
        }))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        tune::canonical_q4_lite_model_name_for_custom_cfg(&custom_strata).as_deref(),
        Some("qwen4-35b-a3b-balanced")
    );

    // 2. default_ctx_flag 对带 --ple-gguf 的 .strata 配置应选择 --max-ctx 而非 --max-context
    let mut sp = load_strata_params_from_config(&custom_strata).unwrap();
    sp.context = "64k".into();
    save_strata_params_to_config(&custom_strata, &sp).unwrap();
    let saved_v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&custom_strata).unwrap()).unwrap();
    let uargs: Vec<&str> = saved_v["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(
        uargs.windows(2).any(|w| w[0] == "--max-ctx" && w[1] == "65536"),
        "带 --ple-gguf 的 .strata 配置应写 --max-ctx: {uargs:?}"
    );

    // 3. save_strata_vision_to_config 遇到 "vision": null 不应误落旧版 vision 对象分支
    let vis_null = td.join("q4-vis-null.json");
    std::fs::write(
        &vis_null,
        serde_json::to_string_pretty(&serde_json::json!({
            "exe": "component:strata-q4-lite",
            "vision": null,
            "args": ["--model", "E:/m/balanced.strata"]
        }))
        .unwrap(),
    )
    .unwrap();
    save_strata_vision_to_config(
        &vis_null,
        &StrataVisionConfig {
            enabled: true,
            mmproj: "E:/m/vis.strata".into(),
            gpu: false,
            ..Default::default()
        },
    )
    .unwrap();
    let vis_v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&vis_null).unwrap()).unwrap();
    assert!(!vis_v["vision"].is_object(), "不应将 vision: null 改写为旧版 vision 对象");
    assert_eq!(vis_v["ui_vision_device"].as_str(), Some("cpu"));

    // 4. NemoChonk save_strata_extra_to_config 同步 --spec-pack
    let nemo = td.join("nemo-spec-pack.json");
    std::fs::write(
        &nemo,
        serde_json::to_string_pretty(&serde_json::json!({
            "exe": "component:strata-nemochonk",
            "arch": "nemochonk",
            "args": ["--model", "E:/m/nemo.strata", "--spec-pack", "E:/m/old-dmtp5.strata"],
            "args_written": ["--model", "E:/m/nemo.strata", "--spec-pack", "E:/m/old-dmtp5.strata"]
        }))
        .unwrap(),
    )
    .unwrap();
    let mut ex = load_strata_extra_from_config(&nemo).unwrap();
    assert_eq!(ex.qwen4_mtp, "E:/m/old-dmtp5.strata");
    ex.qwen4_mtp = "E:/m/new-dmtp5.strata".into();
    save_strata_extra_to_config(&nemo, &ex).unwrap();
    let nemo_v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&nemo).unwrap()).unwrap();
    assert_eq!(nemo_v["nemochonk_dmtp5"].as_str(), Some("E:/m/new-dmtp5.strata"));
    let nargs: Vec<&str> = nemo_v["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(
        nargs.windows(2).any(|w| w[0] == "--spec-pack" && w[1] == "E:/m/new-dmtp5.strata"),
        "args 中 --spec-pack 应同步更新: {nargs:?}"
    );
    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_strata_0232_qwen4_kquant_builds_and_main_engine_config_roundtrip() {
    use tune::{identify_strata_config, identify_strata_series_from_fields};

    // 1. Strata 0.2.31/0.2.32 新增 Qwen4 构建档位识别（K-quant / Q2_K_XL / UD-Q4_K_M / abliterated / UkisAI Swift）
    for (fname, expected_build) in [
        ("Qwen4-35B-A3B-GSQ-RCO-Q3_K_XXS-00001-of-00002.gguf", "GSQ-RCO-Q3_K_XXS"),
        ("Qwen4-35B-A3B-GSQ-RCO-Q3_K-00001-of-00002.gguf", "GSQ-RCO-Q3_K"),
        ("Qwen4-35B-A3B-GSQ-RCO-Q3_K_XL-00001-of-00002.gguf", "GSQ-RCO-Q3_K_XL"),
        ("Qwen4-35B-A3B-GSQ-RCO-Q4_K_S-00001-of-00002.gguf", "GSQ-RCO-Q4_K_S"),
        ("Qwen4-35B-A3B-GSQ-RCO-Q2_K_XL-00001-of-00002.gguf", "GSQ-RCO-Q2_K_XL"),
        ("Qwen4-35B-A3B-UD-Q4_K_M-00001-of-00002.gguf", "UD-Q4_K_M"),
        ("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-abliterated-00001-of-00002.gguf", "GSQ-RCO-IQ3_XXS-abliterated"),
        ("Swift-Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00001-of-00002.gguf", "UkisAI-GSQ-RCO-IQ3_S"),
        ("Swift-Qwen4-35B-A3B-GSQ-RCO-Q2_K_XL-00001-of-00002.gguf", "UkisAI-GSQ-RCO-Q2_K_XL"),
    ] {
        let si = identify_strata_series_from_fields("qwen4exp", "", fname, fname)
            .unwrap_or_else(|| panic!("应识别 Qwen4 构建: {fname}"));
        assert_eq!(si.series, "Qwen4-35B-A3B");
        assert_eq!(si.cli_build, Some(expected_build), "fname={fname}");
        assert_eq!(si.engine_tag, "主引擎");
    }

    // 仅显式指向 strata-q4-lite 独立程序时才标记为 "q4-lite 独立"
    let standalone_si = identify_strata_series_from_fields(
        "qwen4exp_q4_lite",
        "component:strata-q4-lite/strata-q4-lite",
        "Qwen4-35B-A3B-Compact",
        "Qwen4-35B-A3B-Compact.strata",
    )
    .unwrap();
    assert_eq!(standalone_si.engine_tag, "q4-lite 独立");

    let Some(td) = test_tmp_dir("strata_0232_main_cfg") else {
        return;
    };
    // 2. exe=component:strata + qwen4_* 键应识别为 Qwen4 并使用 --max-context、支持 --kv-resident 与 vision 对象
    let cfg = td.join("strata-qwen4-main.json");
    let raw = serde_json::json!({
        "exe": "component:strata",
        "arch": "qwen4exp_q4_lite",
        "model_name": "qwen4-35b-a3b-gsq-rco-q3_k_xl",
        "args": [
            "--pack", "E:/packs/q3_k_xl",
            "--native", "E:/models/trunk40-Q3_K_XL.gguf",
            "--ple-gguf", "E:/models/Qwen4-35B-A3B-ngram-BF16.gguf",
            "--kv", "int8",
            "--vision"
        ],
        "drafting": "off",
        "qwen4_mtp_mode": "off",
        "qwen4_ple": "bf16",
        "vision": {
            "exe": "strata-vision.exe",
            "mmproj": "E:/models/mmproj-BF16.gguf",
            "gpu": true
        },
        "ui_vision_enabled": true
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

    let si = identify_strata_config(&cfg).expect("应从 component:strata 配置识别 Qwen4");
    assert_eq!(si.series, "Qwen4-35B-A3B");
    assert_eq!(si.cli_build, Some("GSQ-RCO-Q3_K_XL"));
    assert_eq!(si.engine_tag, "主引擎");
    assert!(!tune::strata_cfg_uses_legacy_q4_lite(&cfg));

    // 3. save_strata_params_to_config: 上下文写 --max-context、支持 --kv-resident、drafting=dflash2 联动清掉 qwen4_mtp_mode=off
    let mut sp = load_strata_params_from_config(&cfg).unwrap();
    sp.context = "128k".into();
    sp.kv_resident = "32k".into();
    sp.drafting = "dflash2".into();
    let ignored = save_strata_params_to_config(&cfg, &sp).unwrap();
    assert!(ignored.is_empty(), "{ignored:?}");
    let v1: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v1["drafting"], "dflash2");
    assert_eq!(v1["qwen4_mtp_mode"], "auto", "dflash2 不得被 qwen4_mtp_mode=off 禁用");
    let ua1: Vec<&str> = v1["user_args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(ua1.windows(2).any(|w| w == ["--max-context", "131072"]), "{ua1:?}");
    assert!(ua1.windows(2).any(|w| w == ["--kv-resident", "32768"]), "{ua1:?}");

    // 4. Strata 0.2.32 新增字段 qwen4_ple / --pcie-frac / --batch / --ple-io / --kv-grow 往返 + qwen4_mtp_mode 反向同步 drafting
    let mut ex = load_strata_extra_from_config(&cfg).unwrap();
    assert_eq!(ex.qwen4_ple, "bf16");
    ex.qwen4_ple = "default".into();
    ex.ple_io = "direct".into();
    ex.pcie_frac = "0.5".into();
    ex.batch = "4".into();
    ex.kv_grow = true;
    ex.qwen4_mtp_mode = "on".into();
    save_strata_extra_to_config(&cfg, &ex).unwrap();

    let ex_re = load_strata_extra_from_config(&cfg).unwrap();
    assert_eq!(ex_re.qwen4_ple, "default");
    assert_eq!(ex_re.ple_io, "direct");
    assert_eq!(ex_re.pcie_frac, "0.5");
    assert_eq!(ex_re.batch, "4");
    assert!(ex_re.kv_grow);
    let v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v2["drafting"], "mtp", "修改 qwen4_mtp_mode=on 应反向同步 drafting=mtp");

    // 关闭 --kv-grow 并切 vision 到 cpu 确认不破坏 vision 对象
    let mut ex_off = ex_re;
    ex_off.kv_grow = false;
    save_strata_extra_to_config(&cfg, &ex_off).unwrap();
    assert!(!load_strata_extra_from_config(&cfg).unwrap().kv_grow);

    let mut vis = load_strata_vision_from_config(&cfg).unwrap();
    vis.gpu = false;
    save_strata_vision_to_config(&cfg, &vis).unwrap();
    let vis_re = load_strata_vision_from_config(&cfg).unwrap();
    assert!(vis_re.enabled && !vis_re.gpu);

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_repair_missing_strata_config_tokenizer_from_sibling_subfolder() {
    let Some(td) = test_tmp_dir("repair_tok_sibling") else {
        return;
    };
    let quant_dir = td.join("Qwen4-35B-A3B-Q3_K_XL");
    let base_tok = td.join("Qwen4-35B-A3B-Base").join("tokenizer");
    let inst_dir = td.join("install");
    std::fs::create_dir_all(&quant_dir).unwrap();
    std::fs::create_dir_all(&base_tok).unwrap();
    std::fs::create_dir_all(&inst_dir).unwrap();

    let model_gguf = quant_dir.join("Qwen4-35B-A3B-Q3_K_XL.gguf");
    std::fs::write(&model_gguf, b"GGUF").unwrap();
    std::fs::write(base_tok.join("tokenizer.json"), b"{}").unwrap();

    let cfg = inst_dir.join("strata-qwen4-q3.json");
    let raw = serde_json::json!({
        "exe": "strata.exe",
        "arch": "qwen4_moe",
        "model_name": "qwen4-35b-a3b-q3",
        "args": ["--native", model_gguf.display().to_string()],
        "own_gguf_files": {
            "shard1": model_gguf.display().to_string()
        },
        "tokenizer": td.join("missing-tok").display().to_string()
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

    assert!(tune::repair_missing_strata_config_tokenizer(&cfg));
    let repaired: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(
        repaired["tokenizer"].as_str(),
        Some(base_tok.to_string_lossy().as_ref())
    );

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_qwen4_q4_lite_full_path_main_exe_uses_max_context_flag() {
    let Some(td) = test_tmp_dir("qwen4_full_path_exe_ctx") else {
        return;
    };
    let cfg = td.join("strata-qwen4-main.json");
    let raw = serde_json::json!({
        "exe": r"D:\Strata\bin\strata.exe",
        "arch": "qwen4exp_q4_lite",
        "model_name": "qwen4-35b-a3b",
        "args": ["--pack", td.display().to_string()],
        "user_args": []
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

    let mut sp = load_strata_params_from_config(&cfg).unwrap();
    sp.context = "65536".to_string();
    save_strata_params_to_config(&cfg, &sp).unwrap();

    let updated: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    let uargs: Vec<&str> = updated["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(uargs.contains(&"--max-context"), "expected --max-context, got {uargs:?}");
    assert!(!uargs.contains(&"--max-ctx"), "unexpected --max-ctx in {uargs:?}");

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_strata_0244_new_families_kv_ctx_and_prompt_cache_spread() {
    let gl = identify_strata_series_from_fields(
        "muse-glimmer",
        "component:strata-glimmer",
        "Muse-Glimmer-1.5-30B-GSQ-RCO-IQ3_S",
        r"E:\models\Muse-Glimmer-1.5-30B-GSQ-RCO-IQ3_S.gguf",
    )
    .expect("should identify glimmer");
    assert_eq!(gl.component, "strata-glimmer");
    assert_eq!(gl.shape, "glimmer");
    assert_eq!(gl.cli_family, Some("glimmer"));
    assert_eq!(gl.cli_build, Some("GSQ-RCO-IQ3_S"));

    let ds = identify_strata_series_from_fields(
        "deepseek41",
        "component:strata-dsv41",
        "DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S",
        r"E:\models\DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00001-of-00005.gguf",
    )
    .expect("should identify dsv41");
    assert_eq!(ds.component, "strata-dsv41");
    assert_eq!(ds.cli_family, Some("deepseek41"));
    assert_eq!(ds.cli_build, Some("GSQ-RCO-IQ1_S"));

    let hy = identify_strata_series_from_fields(
        "hy4flash",
        "component:strata-hy4",
        "Hy4.1-flash-IQ2_CH",
        r"E:\models\Hy4.1-flash-IQ2_CH-00001-of-00002.gguf",
    )
    .expect("should identify hy4.1");
    assert_eq!(hy.series, "Hy4.1-Flash");
    assert_eq!(hy.component, "strata-hy4");
    assert_eq!(hy.cli_family, Some("hy4-flash"));
    assert_eq!(hy.cli_build, Some("IQ2_CH"));

    let nc = identify_strata_series_from_fields(
        "nemochonk",
        "component:strata-nemochonk",
        "NemoChonk-Nano-95B-A7B-GSQ-RCO-IQ3_S",
        r"E:\models\NemoChonk-Nano-95B-A7B-GSQ-RCO-IQ3_S.gguf",
    )
    .expect("should identify nemochonk gsq-rco");
    assert_eq!(nc.cli_build, Some("GSQ-RCO-IQ3_S"));

    assert!(crate::system::is_known_strata_arch("muse-glimmer"));
    assert!(crate::system::is_known_strata_arch("deepseek41"));
    assert_eq!(
        crate::system::strata_shape_display_name("glimmer"),
        "Muse-Glimmer 1.5 30B (glimmer)"
    );

    // 伴生文件识别：不得把 Engram / DSpark-3 / DFly2.1 当主模型
    assert!(is_auxiliary_model_file(Path::new(
        "DeepSeek-V4.1-Flash-1214-Engram-IQ4_NL.gguf"
    )));
    assert!(is_auxiliary_model_file(Path::new(
        "dspark-DeepSeek-V4.1-Flash-1214-MXFP4.gguf"
    )));
    assert!(is_auxiliary_model_file(Path::new(
        "Hy4.1-flash-DFly2.1-Q8_0.gguf"
    )));

    // 验证 Glimmer 配置保存：写入 --max-context 与 --kv nvfp4，剥离 --prompt-cache-spread 与 Inkling flag
    let Some(td) = test_tmp_dir("strata_0244_glimmer_cfg") else {
        return;
    };
    let cfg = td.join("strata-glimmer.json");
    let raw = serde_json::json!({
        "exe": "component:strata-glimmer",
        "arch": "muse-glimmer",
        "model_name": "glimmer-iq3_s",
        "args": ["--model", td.join("glimmer.gguf").display().to_string(), "--prompt-cache-spread"],
        "user_args": ["--prompt-cache-spread", "--turbo"]
    });
    std::fs::write(&cfg, serde_json::to_string_pretty(&raw).unwrap()).unwrap();
    let mut sp = load_strata_params_from_config(&cfg).unwrap();
    sp.context = "65536".to_string();
    sp.kv = "nvfp4".to_string();
    sp.turbo = "turbo".to_string();
    let ignored = save_strata_params_to_config(&cfg, &sp).unwrap();
    assert!(!ignored.is_empty(), "glimmer 不应接受 Inkling --turbo");
    let updated: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    let uargs: Vec<&str> = updated["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(uargs.contains(&"--ctx"), "{uargs:?}");
    assert!(uargs.contains(&"--kv") && uargs.contains(&"nvfp4"), "{uargs:?}");
    assert!(!uargs.contains(&"--prompt-cache-spread"), "{uargs:?}");
    assert!(!uargs.contains(&"--turbo"), "{uargs:?}");

    // 验证 Hy4.1 GGUF 使用 --max-context 与 --kv int8
    let hy_cfg = td.join("strata-hy41.json");
    let hy_raw = serde_json::json!({
        "exe": "component:strata-hy4",
        "arch": "hy4flash",
        "model_name": "hy4.1-flash-iq2_ch",
        "args": ["--model", td.join("hy4.1.gguf").display().to_string()],
        "user_args": []
    });
    std::fs::write(&hy_cfg, serde_json::to_string_pretty(&hy_raw).unwrap()).unwrap();
    let mut hp = load_strata_params_from_config(&hy_cfg).unwrap();
    hp.context = "131072".to_string();
    hp.kv = "int8".to_string();
    save_strata_params_to_config(&hy_cfg, &hp).unwrap();
    let hy_upd: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hy_cfg).unwrap()).unwrap();
    let hu: Vec<&str> = hy_upd["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(hu.contains(&"--max-context"), "{hu:?}");
    assert!(hu.contains(&"--kv") && hu.contains(&"int8"), "{hu:?}");

    // 导入路径绝对化支持 --engram / --dspark-gguf / --dfly-model
    let eg = td.join("engram.gguf");
    let dsp = td.join("dspark.gguf");
    let dfly = td.join("dfly.gguf");
    std::fs::write(&eg, b"x").unwrap();
    std::fs::write(&dsp, b"x").unwrap();
    std::fs::write(&dfly, b"x").unwrap();
    let bat = "@echo off\r\nset \"DIR=%~dp0\"\r\nstrata.exe --engram \"%DIR%engram.gguf\" --dspark-gguf \"%DIR%dspark.gguf\" --dfly-model \"%DIR%dfly.gguf\"\r\n";
    let abs = absolutize_imported_script_paths(bat, &td);
    assert!(!abs.contains("%DIR%"), "{abs}");
    assert!(!abs.contains("%~dp0"), "{abs}");

    // 验证 NemoChonk bf16/q8_0/max 与 Glimmer medium 不会被全局归一化压扁或误删
    let mut nc_m = crate::model_store::LlamaModel {
        name: "NemoChonk-GSQ-RCO-IQ3_S".to_string(),
        path: r"E:\models\NemoChonk-GSQ-RCO-IQ3_S.gguf".to_string(),
        arch: "nemochonk".to_string(),
        engine: "strata".to_string(),
        ..Default::default()
    };
    nc_m.params.kv = "bf16".to_string();
    nc_m.params.reasoning_effort = "max".to_string();
    nc_m.params.mtp = "auto".to_string();
    nc_m.params.extra = "--prompt-cache-spread".to_string();
    let nc_args = launch::build_strata_direct_args(&nc_m, "8192", false).join(" ");
    assert!(nc_args.contains("--kv bf16"), "{nc_args}");
    assert!(nc_args.contains("--effort max"), "{nc_args}");
    assert!(nc_args.contains("--mtp auto"), "{nc_args}");
    assert!(!nc_args.contains("--prompt-cache-spread"), "{nc_args}");

    nc_m.params.kv = "int8".to_string();
    let nc_args2 = launch::build_strata_direct_args(&nc_m, "8192", false).join(" ");
    assert!(nc_args2.contains("--kv q8_0"), "{nc_args2}");

    let mut gl_m = crate::model_store::LlamaModel {
        name: "Muse-Glimmer-1.5-30B-INT4-Q4_K".to_string(),
        path: r"E:\models\glimmer.gguf".to_string(),
        arch: "muse-glimmer".to_string(),
        engine: "strata".to_string(),
        ..Default::default()
    };
    gl_m.params.reasoning_effort = "medium".to_string();
    let gl_args = launch::build_strata_direct_args(&gl_m, "8192", false).join(" ");
    assert!(gl_args.contains("--effort medium"), "{gl_args}");

    // 主引擎 Qwen3.8 仍保留手动传入的 --prompt-cache-spread
    let mut main_m = crate::model_store::LlamaModel {
        name: "Qwen3.8-Flash-Next".to_string(),
        path: r"E:\models\qwen38.strata".to_string(),
        arch: "qwen4exp".to_string(),
        engine: "strata".to_string(),
        ..Default::default()
    };
    main_m.params.extra = "--prompt-cache-spread".to_string();
    let main_args = launch::build_strata_direct_args(&main_m, "8192", false).join(" ");
    assert!(main_args.contains("--prompt-cache-spread"), "{main_args}");

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_strata_glimmer_dsv41_vision_and_companions() {
    let td = std::env::temp_dir().join(format!(
        "ai_launcher_glimmer_dsv41_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&td);
    std::fs::create_dir_all(&td).unwrap();

    // 1. Glimmer 真实配置 schema：glimmer_mmproj / glimmer_vision_device / --mmproj / --vision-mode，绝不写 vision 对象
    let gl_cfg = td.join("strata-glimmer-int4-q4_k.json");
    let gl_mm = td.join("mmproj-glimmer.gguf");
    let gl_draft = td.join("dflash-glimmer.gguf");
    std::fs::write(&gl_mm, b"mm").unwrap();
    std::fs::write(&gl_draft, b"dr").unwrap();
    std::fs::write(
        &gl_cfg,
        serde_json::json!({
            "exe": "component:strata-glimmer",
            "arch": "muse-glimmer",
            "family": "glimmer",
            "glimmer_mmproj": gl_mm.display().to_string(),
            "glimmer_vision_device": "cpu",
            "glimmer_draft": gl_draft.display().to_string(),
            "args": [
                "--model", "E:\\models\\glimmer.gguf",
                "--ctx", "131072",
                "--mmproj", gl_mm.display().to_string(),
                "--vision-mode", "cpu"
            ],
            "args_written": [
                "--model", "E:\\models\\glimmer.gguf",
                "--ctx", "131072",
                "--mmproj", gl_mm.display().to_string(),
                "--vision-mode", "cpu"
            ]
        })
        .to_string(),
    )
    .unwrap();

    let vis = load_strata_vision_from_config(&gl_cfg).unwrap();
    assert!(vis.enabled);
    assert_eq!(vis.mmproj, gl_mm.display().to_string());
    assert!(!vis.gpu);

    let comps = load_strata_config_companions(&gl_cfg);
    assert!(
        comps.iter().any(|(lbl, p, ok)| lbl == "Glimmer Draft" && p == &gl_draft.display().to_string() && *ok),
        "{comps:?}"
    );
    assert!(
        comps.iter().any(|(lbl, p, ok)| lbl == "视觉" && p == &gl_mm.display().to_string() && *ok),
        "{comps:?}"
    );

    let gl_mm_new = td.join("mmproj-glimmer-q8.gguf");
    save_strata_vision_to_config(
        &gl_cfg,
        &StrataVisionConfig {
            enabled: true,
            mmproj: gl_mm_new.display().to_string(),
            gpu: true,
            ..Default::default()
        },
    )
    .unwrap();
    let gl_v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&gl_cfg).unwrap()).unwrap();
    assert!(gl_v.get("vision").is_none(), "Glimmer 不应写入旧版 vision 对象: {gl_v}");
    assert_eq!(gl_v["glimmer_mmproj"].as_str(), Some(gl_mm_new.display().to_string().as_str()));
    assert_eq!(gl_v["glimmer_vision_device"].as_str(), Some("gpu"));
    let ga: Vec<&str> = gl_v["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(ga.contains(&"--mmproj") && ga.contains(&"--vision-mode") && ga.contains(&"gpu"), "{ga:?}");
    assert!(!ga.contains(&"--vision"), "{ga:?}");
    assert_eq!(gl_v["args"], gl_v["args_written"]);

    save_strata_vision_to_config(
        &gl_cfg,
        &StrataVisionConfig {
            enabled: false,
            mmproj: gl_mm_new.display().to_string(),
            gpu: false,
            ..Default::default()
        },
    )
    .unwrap();
    let gl_off: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&gl_cfg).unwrap()).unwrap();
    assert!(gl_off.get("glimmer_mmproj").is_none());
    assert!(gl_off.get("glimmer_vision_device").is_none());
    assert!(gl_off.get("vision").is_none());
    let ga_off: Vec<&str> = gl_off["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(!ga_off.contains(&"--mmproj") && !ga_off.contains(&"--vision-mode"), "{ga_off:?}");

    // 2. DSV41 视觉与伴随组件（Engram / DSpark-3）及 Hy4 DFly2.1
    let ds_cfg = td.join("strata-dsv41.json");
    let ds_mm = td.join("mmproj-dsv41.gguf");
    let ds_eg = td.join("engram.gguf");
    let ds_sp = td.join("dspark.gguf");
    std::fs::write(&ds_mm, b"mm").unwrap();
    std::fs::write(&ds_eg, b"eg").unwrap();
    std::fs::write(&ds_sp, b"sp").unwrap();
    std::fs::write(
        &ds_cfg,
        serde_json::json!({
            "exe": "component:strata-dsv41",
            "arch": "deepseek41",
            "family": "dsv41",
            "dsv41_engram": ds_eg.display().to_string(),
            "dsv41_dspark": ds_sp.display().to_string(),
            "dsv41_mmproj": ds_mm.display().to_string(),
            "dsv41_vision_device": "gpu",
            "args": [
                "--model", "E:\\models\\dsv41.gguf",
                "--mmproj", ds_mm.display().to_string(),
                "--vision-mode", "gpu",
                "--vision-resident"
            ]
        })
        .to_string(),
    )
    .unwrap();
    let ds_vis = load_strata_vision_from_config(&ds_cfg).unwrap();
    assert!(ds_vis.enabled && ds_vis.gpu);
    assert_eq!(ds_vis.mmproj, ds_mm.display().to_string());
    let ds_comps = load_strata_config_companions(&ds_cfg);
    assert!(ds_comps.iter().any(|(l, _, ok)| l == "Engram" && *ok), "{ds_comps:?}");
    assert!(ds_comps.iter().any(|(l, _, ok)| l == "DSpark-3" && *ok), "{ds_comps:?}");

    save_strata_vision_to_config(
        &ds_cfg,
        &StrataVisionConfig {
            enabled: false,
            mmproj: ds_mm.display().to_string(),
            gpu: false,
            ..Default::default()
        },
    )
    .unwrap();
    let ds_off: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ds_cfg).unwrap()).unwrap();
    assert!(ds_off.get("dsv41_mmproj").is_none());
    assert!(ds_off.get("dsv41_vision_device").is_none());
    assert!(ds_off.get("vision").is_none());
    let da_off: Vec<&str> = ds_off["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(!da_off.contains(&"--vision-resident") && !da_off.contains(&"--mmproj"), "{da_off:?}");

    let hy_cfg = td.join("strata-hy4.json");
    let dfly = td.join("dfly21.gguf");
    std::fs::write(&dfly, b"df").unwrap();
    std::fs::write(
        &hy_cfg,
        serde_json::json!({
            "exe": "component:strata-hy4",
            "arch": "hy4flash",
            "args": ["--model", "E:\\models\\hy4.gguf", "--dfly-model", dfly.display().to_string()]
        })
        .to_string(),
    )
    .unwrap();
    let hy_comps = load_strata_config_companions(&hy_cfg);
    assert!(hy_comps.iter().any(|(l, p, ok)| l == "DFly2.1" && p == &dfly.display().to_string() && *ok), "{hy_comps:?}");

    // DSV41 --dspark off / --draft off 不应被误列为缺失伴随文件
    let off_cfg = td.join("strata-dsv41-off.json");
    std::fs::write(
        &off_cfg,
        serde_json::json!({
            "exe": "component:strata-dsv41",
            "arch": "deepseek41",
            "dsv41_dspark": "off",
            "args": ["--model", "E:\\models\\dsv41.gguf", "--dspark", "off"]
        })
        .to_string(),
    )
    .unwrap();
    let off_comps = load_strata_config_companions(&off_cfg);
    assert!(!off_comps.iter().any(|(l, _, _)| l == "DSpark-3"), "{off_comps:?}");

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_strata_0246_kv_resident_hy4_qwen4_and_companions() {
    let td = std::env::temp_dir().join(format!(
        "ai_launcher_strata_0246_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&td);
    std::fs::create_dir_all(&td).unwrap();

    // 1. Hy4.1-Flash GSQ-RCO 与别名识别
    for (fname, expected_build) in [
        ("Hy4.1-flash-GSQ-RCO-IQ2_XXS.gguf", "GSQ-RCO-IQ2_XXS"),
        ("Hy4.1-flash-GSQ-RCO-IQ2_S.gguf", "GSQ-RCO-IQ2_S"),
        ("Hy4.1-flash-GSQ-RCO-Q2_K_XL.gguf", "GSQ-RCO-Q2_K_XL"),
        ("Hy4.1-flash-GSQ-RCO-Q3_K_S.gguf", "GSQ-RCO-Q3_K_S"),
        ("Hy4.1-flash-GSQ-RCO-3.5.gguf", "GSQ-RCO-3.5"),
    ] {
        let si = identify_strata_series_from_fields(
            "hy4flash",
            "component:strata-hy4",
            fname,
            &format!("E:\\models\\{fname}"),
        )
        .expect("should identify hy4.1 GSQ-RCO");
        assert_eq!(si.series, "Hy4.1-Flash", "{fname}");
        assert_eq!(si.cli_family, Some("hy4-flash"), "{fname}");
        assert_eq!(si.cli_build, Some(expected_build), "{fname}");
    }

    // 2. Qwen4 额外 Unsloth 构建识别
    for (fname, expected_build) in [
        ("Qwen4-35B-A3B-UD-IQ1_S-00001-of-00002.gguf", "UD-IQ1_S"),
        ("Qwen4-35B-A3B-UD-IQ2_XS-00001-of-00002.gguf", "UD-IQ2_XS"),
        ("Qwen4-35B-A3B-UD-Q2_K_XL-00001-of-00002.gguf", "UD-Q2_K_XL"),
        ("Qwen4-35B-A3B-UD-IQ4_NL-00001-of-00002.gguf", "UD-IQ4_NL"),
        ("Qwen4-35B-A3B-UD-Q4_K_S-00001-of-00002.gguf", "UD-Q4_K_S"),
        ("Qwen4-35B-A3B-UD-Q6_K-00001-of-00002.gguf", "UD-Q6_K"),
        ("Qwen4-35B-A3B-Q8_0-00001-of-00002.gguf", "Q8_0"),
        ("Qwen4-35B-A3B-AD-Uncensored-Q8_0-00001-of-00002.gguf", "AD-Uncensored-Q8_0"),
    ] {
        let si = identify_strata_series_from_fields(
            "qwen4exp",
            "component:strata-q4-lite",
            fname,
            &format!("E:\\models\\{fname}"),
        )
        .expect("should identify qwen4 build");
        assert_eq!(si.cli_family, Some("qwen4-35b-a3b"), "{fname}");
        assert_eq!(si.cli_build, Some(expected_build), "{fname}");
    }

    // 3. Hy4.1-Flash 顶层 kv_resident / kv_grow / hy4_engram / hy4_dfly / hy4_vision / vision_mode 读写与伴生识别
    let eng = td.join("Hy4.1-flash-Engram-BF16.gguf");
    let dfly = td.join("dfly-Hy4.1-flash-Q8_0.gguf");
    let vis = td.join("mmproj-Hy4.1-flash-Q8_0.gguf");
    std::fs::write(&eng, b"e").unwrap();
    std::fs::write(&dfly, b"d").unwrap();
    std::fs::write(&vis, b"v").unwrap();
    let hy_cfg = td.join("strata-hy41.json");
    std::fs::write(
        &hy_cfg,
        serde_json::json!({
            "exe": "component:strata-hy4",
            "arch": "hy4-flash",
            "kv_resident": 0,
            "kv_grow": true,
            "hy4_engram": eng.display().to_string(),
            "hy4_dfly": dfly.display().to_string(),
            "hy4_vision": vis.display().to_string(),
            "vision_mode": "gpu",
            "args": ["--model", "E:\\models\\Hy4.1-flash-GSQ-RCO-IQ2_XXS.gguf"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let p0 = load_strata_params_from_config(&hy_cfg).unwrap();
    assert_eq!(p0.kv_resident, "0");
    let v0 = load_strata_vision_from_config(&hy_cfg).unwrap();
    assert!(v0.enabled && v0.gpu);
    assert_eq!(v0.mmproj, vis.display().to_string());
    let ex0 = load_strata_extra_from_config(&hy_cfg).unwrap();
    assert!(ex0.kv_grow);
    let comps = load_strata_config_companions(&hy_cfg);
    assert!(comps.iter().any(|(l, _, ok)| l == "Engram" && *ok), "{comps:?}");
    assert!(comps.iter().any(|(l, _, ok)| l == "DFly2.1" && *ok), "{comps:?}");
    assert!(comps.iter().any(|(l, _, ok)| l == "视觉" && *ok), "{comps:?}");

    // 保存 kv_resident=16k 到 Hy4.1-Flash：保留并同步顶层 kv_resident=16384
    let mut p1 = p0;
    p1.kv_resident = "16k".to_string();
    p1.turbo = "turbo".to_string();
    let ignored = save_strata_params_to_config(&hy_cfg, &p1).unwrap();
    assert!(ignored.iter().any(|s| s.contains("turbo")), "{ignored:?}");
    assert!(!ignored.iter().any(|s| s.contains("kv-resident")), "{ignored:?}");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hy_cfg).unwrap()).unwrap();
    assert_eq!(saved["kv_resident"].as_u64(), Some(16384));
    let ua: Vec<&str> = saved["user_args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(ua.windows(2).any(|w| w == ["--kv-resident", "16384"]), "{ua:?}");

    // 关闭 kv_grow 同步顶层 kv_grow=false
    let mut ex1 = ex0;
    ex1.kv_grow = false;
    save_strata_extra_to_config(&hy_cfg, &ex1).unwrap();
    let saved_ex: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hy_cfg).unwrap()).unwrap();
    assert_eq!(saved_ex["kv_grow"].as_bool(), Some(false));
    assert!(!load_strata_extra_from_config(&hy_cfg).unwrap().kv_grow);

    // 4. --no-kv-grow CLI 优先级高于顶层 kv_grow=true
    let nkg_cfg = td.join("strata-no-kv-grow.json");
    std::fs::write(
        &nkg_cfg,
        serde_json::json!({
            "exe": "component:strata-nemochonk",
            "arch": "nemochonk",
            "kv_grow": true,
            "args": ["--model", "nc.gguf", "--no-kv-grow"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    assert!(!load_strata_extra_from_config(&nkg_cfg).unwrap().kv_grow);

    // 5. Glimmer 仍剥离 --kv-resident
    let gl_cfg = td.join("strata-glimmer-kvr.json");
    std::fs::write(
        &gl_cfg,
        serde_json::json!({
            "exe": "component:strata-glimmer",
            "arch": "muse-glimmer",
            "args": ["--model", "gl.gguf"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let mut glp = load_strata_params_from_config(&gl_cfg).unwrap();
    glp.kv_resident = "8k".to_string();
    let gl_ignored = save_strata_params_to_config(&gl_cfg, &glp).unwrap();
    assert!(gl_ignored.iter().any(|s| s.contains("kv-resident")), "{gl_ignored:?}");

    // 6. companions.rs：*Engram*.gguf 归入 engram，不污染或抢占真实 ngram
    let hy_model = td.join("Hy4.1-flash-GSQ-RCO-IQ2_XXS.gguf");
    let true_ng = td.join("Hy4.1-flash-ngram.gguf");
    std::fs::write(&hy_model, b"m").unwrap();
    std::fs::write(&true_ng, b"n").unwrap();
    let found = crate::script::companions::find_model_companions(&hy_model.display().to_string());
    assert!(
        found.engram.as_deref().is_some_and(|p| p.contains("Engram")),
        "{found:?}"
    );
    assert!(
        found.ngram.as_deref().is_some_and(|p| p.contains("ngram") && !p.contains("Engram")),
        "{found:?}"
    );

    // 7. Hy4.1-Flash 视觉保存走 --vision-shard / --vision-mode + 顶层 vision_mode / hy4_vision，关闭再重开不丢键，且同步 own_gguf_files.mmproj
    let vis_new = td.join("mmproj-Hy4.1-flash-bf16.gguf");
    std::fs::write(&vis_new, b"v2").unwrap();
    save_strata_vision_to_config(
        &hy_cfg,
        &StrataVisionConfig {
            enabled: true,
            mmproj: vis_new.display().to_string(),
            gpu: false,
            ..Default::default()
        },
    )
    .unwrap();
    let hv_on: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hy_cfg).unwrap()).unwrap();
    assert!(hv_on.get("vision").is_none(), "Hy4.1 不应写入旧 vision 对象");
    assert_eq!(hv_on["vision_mode"].as_str(), Some("cpu"));
    assert_eq!(hv_on["hy4_vision"].as_str(), Some(vis_new.display().to_string().as_str()));
    let hv_args: Vec<&str> = hv_on["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(hv_args.windows(2).any(|w| w == ["--vision-shard", vis_new.to_str().unwrap()]), "{hv_args:?}");
    assert!(hv_args.windows(2).any(|w| w == ["--vision-mode", "cpu"]), "{hv_args:?}");

    save_strata_vision_to_config(
        &hy_cfg,
        &StrataVisionConfig {
            enabled: false,
            mmproj: vis_new.display().to_string(),
            gpu: false,
            ..Default::default()
        },
    )
    .unwrap();
    let hv_off: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hy_cfg).unwrap()).unwrap();
    assert!(hv_off.get("vision_mode").is_none());
    assert!(hv_off.get("hy4_vision").is_none());
    let hv_off_args: Vec<&str> = hv_off["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(!hv_off_args.contains(&"--vision-shard") && !hv_off_args.contains(&"--vision-mode"), "{hv_off_args:?}");

    // 关闭后再重开视觉须恢复 hy4_vision 并同步 own_gguf_files.mmproj
    let mut hv_with_own = hv_off;
    hv_with_own["own_gguf_files"] = serde_json::json!({"mmproj": "old.gguf"});
    std::fs::write(&hy_cfg, hv_with_own.to_string()).unwrap();
    save_strata_vision_to_config(
        &hy_cfg,
        &StrataVisionConfig {
            enabled: true,
            mmproj: vis_new.display().to_string(),
            gpu: true,
            ..Default::default()
        },
    )
    .unwrap();
    let hv_reopen: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hy_cfg).unwrap()).unwrap();
    assert_eq!(hv_reopen["hy4_vision"].as_str(), Some(vis_new.to_str().unwrap()));
    assert_eq!(hv_reopen["own_gguf_files"]["mmproj"].as_str(), Some(vis_new.to_str().unwrap()));
    assert_eq!(hv_reopen["vision_mode"].as_str(), Some("gpu"));

    // 8. absolutize_imported_script_paths 绝对化 --vision-shard，不误改 --session-cache-dir off
    let bat_hy = "@echo off\r\nstrata.exe --vision-shard \"mmproj-Hy4.1-flash-Q8_0.gguf\" --session-cache-dir off\r\n";
    let abs_hy = absolutize_imported_script_paths(bat_hy, &td);
    assert!(abs_hy.contains(&vis.display().to_string()) || abs_hy.contains("mmproj-Hy4.1-flash-Q8_0.gguf"), "{abs_hy}");
    assert!(abs_hy.contains("--session-cache-dir off"), "{abs_hy}");
    let vis_token = abs_hy
        .split("--vision-shard ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .unwrap_or("")
        .trim_matches('"');
    assert!(std::path::Path::new(vis_token).is_absolute(), "{abs_hy}");

    // 9. hy4 effort 映射 + vision_mode=off 显式关闭 + --vision-shard 伴生读取
    assert_eq!(crate::model_store::normalize_effort_for_strata_shape("xhigh", "hy4").as_deref(), Some("max"));
    assert_eq!(crate::model_store::normalize_effort_for_strata_shape("off", "hy4").as_deref(), Some("none"));
    assert_eq!(crate::script::normalize_thinking_effort_for_engine_with_shape("strata", "max", "hy4"), "max");
    let hy_pay = crate::script::build_chat_completion_payload_with_shape("strata", "hy4", vec![], 0.7, 256, "off");
    assert_eq!(hy_pay["reasoning_effort"].as_str(), Some("none"));

    let vis_off_cfg = td.join("strata-hy4-voff.json");
    std::fs::write(
        &vis_off_cfg,
        serde_json::json!({
            "exe": "component:strata",
            "family": "hy4.1-flash",
            "model_name": "qwen4-renamed-hy41",
            "vision_mode": "off",
            "args": ["--model", "m.gguf", "--vision-shard", vis.display().to_string(), "--parallel", "1", "--prompt-cache-spread"],
            "args_written": ["--model", "m.gguf", "--parallel", "1", "--prompt-cache-spread"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let voff = load_strata_vision_from_config(&vis_off_cfg).unwrap();
    assert!(!voff.enabled, "vision_mode=off 应判定为关闭视觉: {voff:?}");
    assert!(
        load_strata_config_companions(&vis_off_cfg)
            .iter()
            .any(|(l, _, ok)| l == "视觉" && *ok),
        "load_strata_config_companions 应读取 --vision-shard"
    );
    // 10. repair_incompatible_strata_config_args 同步清理 base args/args_written 且 Hy4 不被误判为 Qwen4
    assert!(repair_incompatible_strata_config_args(&vis_off_cfg));
    let repaired: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&vis_off_cfg).unwrap()).unwrap();
    let rargs: Vec<&str> = repaired["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(!rargs.contains(&"--prompt-cache-spread"), "{rargs:?}");
    assert!(rargs.contains(&"--parallel"), "Hy4 不应被误判为 Qwen4 而改成 --batch: {rargs:?}");
    assert!(!rargs.contains(&"--batch"), "{rargs:?}");

    // 11. apply_strata_tune 对非 Inkling shape 门控 Inkling flag 与 --kv-resident
    let base_gl = "@echo off\r\nstrata launch --family glimmer --model GSQ-RCO-IQ3_S --no-tui\r\n";
    let mut gl_tp = StrataTuneParams {
        turbo: "turbo".into(),
        fast_kernels: true,
        kv_prealloc: true,
        kv_offload: "auto".into(),
        kv_resident: "16k".into(),
        effort: "medium".into(),
        ..Default::default()
    };
    let tuned_gl = apply_strata_tune(base_gl, &gl_tp);
    assert!(!tuned_gl.contains("--turbo"), "{tuned_gl}");
    assert!(!tuned_gl.contains("--fast-kernels"), "{tuned_gl}");
    assert!(!tuned_gl.contains("STRATA_INK_KV_PREALLOC"), "{tuned_gl}");
    assert!(!tuned_gl.contains("kv-offload="), "{tuned_gl}");
    assert!(!tuned_gl.contains("kv-resident="), "{tuned_gl}");
    assert!(tuned_gl.contains("--effort medium"), "{tuned_gl}");

    gl_tp.effort = "xhigh".into();
    let base_hy = "@echo off\r\nstrata launch --family hy4-flash --model GSQ-RCO-IQ2_XXS --no-tui\r\n";
    let tuned_hy = apply_strata_tune(base_hy, &gl_tp);
    assert!(!tuned_hy.contains("--turbo"), "{tuned_hy}");
    assert!(tuned_hy.contains("kv-resident=16k"), "{tuned_hy}");
    assert!(tuned_hy.contains("--effort max"), "{tuned_hy}");

    // 12. strata_config_args_are_compatible 同步检查 args / args_written
    let ro_cfg = td.join("strata-ro-incompat.json");
    std::fs::write(
        &ro_cfg,
        serde_json::json!({
            "exe": "component:strata-glimmer",
            "arch": "muse-glimmer",
            "args": ["--model", "gl.gguf", "--prompt-cache-spread"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    assert!(!strata_config_args_are_compatible(&ro_cfg));

    // 13. 非 Hy4 配置 exe 父目录含 "hy4" 子串不得误判为 Hy4
    let dir_hy4_cfg = td.join("strata-qwen4-in-hy4-dir.json");
    std::fs::write(
        &dir_hy4_cfg,
        serde_json::json!({
            "exe": "C:\\Users\\hy4\\strata\\strata.exe",
            "arch": "qwen4exp",
            "model_name": "qwen4-35b-a3b-ud-q4_k_xl",
            "args": ["--model", "q4.gguf", "--batch", "2"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    assert!(strata_config_args_are_compatible(&dir_hy4_cfg));
    let dir_p = load_strata_params_from_config(&dir_hy4_cfg).unwrap();
    assert_eq!(dir_p.parallel, "2", "父目录含 hy4 不得误判而改读 --parallel");

    // 14. Hy4 关闭视觉同步清理与 hy4_vision 一致的 own_gguf_files.mmproj
    let hv_clean_cfg = td.join("strata-hy4-clean-own.json");
    std::fs::write(
        &hv_clean_cfg,
        serde_json::json!({
            "exe": "component:strata-hy4",
            "arch": "hy4-flash",
            "hy4_vision": vis.display().to_string(),
            "vision_mode": "gpu",
            "own_gguf_files": {"mmproj": vis.display().to_string()},
            "args": ["--model", "hy4.gguf", "--vision-shard", vis.display().to_string(), "--vision-mode", "gpu"]
        })
        .to_string(),
    )
    .unwrap();
    save_strata_vision_to_config(
        &hv_clean_cfg,
        &StrataVisionConfig {
            enabled: false,
            mmproj: vis.display().to_string(),
            gpu: false,
            ..Default::default()
        },
    )
    .unwrap();
    let hv_cleaned: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hv_clean_cfg).unwrap()).unwrap();
    assert!(hv_cleaned["own_gguf_files"].get("mmproj").is_none(), "{hv_cleaned:?}");

    // 15. Windows 导出文件名清理 & ^ % !
    let mut bad_m = crate::model_store::LlamaModel {
        name: "Qwen & 100% Fast! v2^".into(),
        path: hy_model.display().to_string(),
        engine: "strata".into(),
        ..Default::default()
    };
    bad_m.port = "8192".into();
    let exp_dir = td.join("exported");
    std::fs::create_dir_all(&exp_dir).unwrap();
    let exp_path = crate::script::launch::export_model_to_script_with_strata_entry(
        &exp_dir,
        true,
        "",
        "",
        &bad_m,
        None,
    )
    .unwrap();
    let exp_name = exp_path.file_name().unwrap().to_string_lossy();
    for ch in ['&', '^', '%', '!'] {
        assert!(!exp_name.contains(ch), "导出文件名不应含 {ch}: {exp_name}");
    }

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_strata_0247_adaptation() {
    let td = std::env::temp_dir().join(format!(
        "ai_launcher_strata0247_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&td);
    std::fs::create_dir_all(&td).unwrap();

    // 1. Hy4.1-Flash 双二进制 strata-hy4-gguf 识别 + hy4_engram_quant / arch=hy4.1-flash 默认 --kv
    let hy_gguf_info = identify_strata_series_from_fields(
        "hy4.1-flash",
        "components/shapes/hy4/engine/0.1.99/strata-hy4-gguf.exe",
        "Hy4.1-flash-GSQ-RCO-IQ2_XXS",
        &td.join("Hy4.1-flash-GSQ-RCO-IQ2_XXS.gguf").display().to_string(),
    )
    .expect("should identify strata-hy4-gguf");
    assert_eq!(hy_gguf_info.shape, "hy4");
    assert_eq!(hy_gguf_info.component, "strata-hy4");
    assert_eq!(hy_gguf_info.cli_build, Some("GSQ-RCO-IQ2_XXS"));

    let hy_cfg = td.join("strata-hy4-iq4.json");
    std::fs::write(
        &hy_cfg,
        serde_json::json!({
            "exe": "strata-hy4-gguf.exe",
            "arch": "hy4.1-flash",
            "hy4_engram_quant": "iq4_nl",
            "args": ["--model", "Hy4.1-flash-GSQ-RCO-IQ2_XXS.gguf"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let hp = StrataTuneParams {
        kv: "int8".into(),
        ..Default::default()
    };
    let ignored = save_strata_params_to_config(&hy_cfg, &hp).unwrap();
    assert!(ignored.is_empty(), "hy4.1-flash 应默认识别 --kv: {ignored:?}");
    let hy_saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hy_cfg).unwrap()).unwrap();
    assert_eq!(hy_saved["hy4_engram_quant"].as_str(), Some("iq4_nl"));
    let hy_user: Vec<&str> = hy_saved["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(hy_user.windows(2).any(|w| w == ["--kv", "int8"]), "{hy_user:?}");

    // 2. Hy4.1-Flash 可选 33.2 GiB IQ4_NL Engram 伴生发现与 RAM 查表判定
    let hy_model = td.join("Hy4.1-flash-GSQ-RCO-IQ2_XXS.gguf");
    let hy_engram_iq4 = td.join("Hy4.1-flash-Engram-IQ4_NL.gguf");
    std::fs::write(&hy_model, b"m").unwrap();
    std::fs::write(&hy_engram_iq4, b"e").unwrap();
    assert!(crate::script::is_ram_table_companion_path(&hy_engram_iq4.display().to_string()));
    let comps = crate::script::companions::find_model_companions_in_dirs(&hy_model.display().to_string(), &[]);
    assert!(
        comps
            .engram
            .as_deref()
            .is_some_and(|p| p.ends_with("Hy4.1-flash-Engram-IQ4_NL.gguf")),
        "应发现 IQ4_NL Engram 伴生文件: {comps:?}"
    );

    // 3. NemoChonk 0.2.47+ KV 透传与归一化（bf16 / q8_0 / q4_0 / fp8）
    let mut nm = crate::model_store::LlamaModel {
        name: "NemoChonk-Nano-95B-A7B-Compact".into(),
        path: td.join("NemoChonk-Compact.strata").display().to_string(),
        arch: "nemochonk".into(),
        engine: "strata".into(),
        ..Default::default()
    };
    for (raw, expected) in [
        ("bf16", "bf16"),
        ("q8_0", "q8_0"),
        ("q4_0", "q4_0"),
        ("fp8", "fp8"),
        ("int8", "q8_0"),
        ("q8", "q8_0"),
        ("int4", "q4_0"),
        ("q4", "q4_0"),
        ("e4m3", "fp8"),
        ("f8_e4m3", "fp8"),
    ] {
        nm.params.kv = raw.into();
        let args = crate::script::launch::build_strata_direct_args_with_key(&nm, "8192", false, "");
        assert!(
            args.windows(2).any(|w| w == ["--kv", expected]),
            "NemoChonk raw={raw} 应归一化为 {expected}: {args:?}"
        );
    }

    // 4. NemoChonk Metal 0.2.47+ --no-vision 读取与重开视觉清理
    let nm_vis = td.join("Vision.strata");
    std::fs::write(&nm_vis, b"v").unwrap();
    let nm_cfg = td.join("strata-nemochonk-metal.json");
    std::fs::write(
        &nm_cfg,
        serde_json::json!({
            "exe": "component:strata-nemochonk",
            "arch": "nemochonk",
            "backend": "metal",
            "args": ["--model", "NemoChonk-Compact.strata", "--no-vision"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let nm_v_off = load_strata_vision_from_config(&nm_cfg).unwrap();
    assert!(!nm_v_off.enabled, "--no-vision 应识别为关闭视觉: {nm_v_off:?}");
    save_strata_vision_to_config(
        &nm_cfg,
        &StrataVisionConfig {
            enabled: true,
            mmproj: nm_vis.display().to_string(),
            gpu: false,
            ..Default::default()
        },
    )
    .unwrap();
    let nm_v_on: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&nm_cfg).unwrap()).unwrap();
    let nm_args: Vec<&str> = nm_v_on["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(!nm_args.contains(&"--no-vision"), "重开视觉应清除 --no-vision: {nm_args:?}");
    assert_eq!(nm_v_on["nemochonk_vision_device"].as_str(), Some("cpu"));
    assert_eq!(nm_v_on["nemochonk_vision"].as_str(), Some(nm_vis.to_str().unwrap()));

    // 5. absolutize_imported_script_paths 绝对化 --conversation-spill-dir（存在才转，off 不动）
    let spill_dir = td.join("spill");
    std::fs::create_dir_all(&spill_dir).unwrap();
    let bat_spill = "@echo off\r\nstrata.exe --conversation-spill-dir \"spill\"\r\n";
    let abs_spill = absolutize_imported_script_paths(bat_spill, &td);
    let spill_tok = abs_spill
        .split("--conversation-spill-dir ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .unwrap_or("")
        .trim_matches('"');
    assert!(std::path::Path::new(spill_tok).is_absolute(), "{abs_spill}");
    let bat_spill_off = "@echo off\r\nstrata.exe --conversation-spill-dir off\r\n";
    assert!(absolutize_imported_script_paths(bat_spill_off, &td).contains("--conversation-spill-dir off"));

    // 6. Round 2 回归：is_known_strata_arch / engine_for_arch 支持 hy4.1-flash 等别名
    for arch in ["hy4-flash", "hy4_flash", "hy4.1-flash", "hy4.1_flash", "hy4.1"] {
        assert!(crate::system::is_known_strata_arch(arch), "is_known_strata_arch({arch}) 应为 true");
        assert_eq!(crate::script::engine_for_arch(arch), "strata");
    }

    // 7. Round 2 回归：NemoChonk v3.1 `architecture` 键 & 路径子串不误判引擎家族
    let nm_v31 = td.join("strata-v31.json");
    std::fs::write(
        &nm_v31,
        serde_json::json!({
            "exe": "D:/nemochonk-test/strata.exe",
            "architecture": "nemochonk_mistral5_nano_95b_a7b",
            "args": ["--model", "NemoChonk-Compact.strata"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let nm_v31_si = identify_strata_config(&nm_v31).expect("should detect architecture=nemochonk_*");
    assert_eq!(nm_v31_si.shape, "nemochonk");

    let q4_in_nemo_dir = identify_strata_series_from_fields(
        "qwen4exp",
        r"D:\nemochonk-test\glimmer\strata.exe",
        "Qwen4-35B-A3B",
        r"D:\models\qwen4.gguf",
    )
    .expect("should ignore parent dir substrings");
    assert_eq!(q4_in_nemo_dir.shape, "q4_lite");

    let hy_hint_cfg = td.join("strata-custom-eng.json");
    std::fs::write(
        &hy_hint_cfg,
        serde_json::json!({
            "exe": "component:strata",
            "hy4_engram_quant": "iq4_nl",
            "args": ["--model", "custom.gguf"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let hy_hint_si = identify_strata_config(&hy_hint_cfg).expect("should detect hy4_engram_quant hint");
    assert_eq!(hy_hint_si.shape, "hy4");

    // 8. Round 2 回归：NemoChonk #12332 占位 "drafting": "off" + DMTP-5 & KV 别名归一化/拒绝
    let nm_ph_cfg = td.join("strata-nemo-ph.json");
    std::fs::write(
        &nm_ph_cfg,
        serde_json::json!({
            "exe": "component:strata-nemochonk",
            "arch": "nemochonk",
            "drafting": "off",
            "nemochonk_dmtp5": "DMTP5.strata",
            "args": ["--model", "NemoChonk-Compact.strata"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let nm_ph_p = load_strata_params_from_config(&nm_ph_cfg).unwrap();
    assert_eq!(nm_ph_p.drafting, "", "DMTP-5 已启用时不应把占位 drafting=off 当作显式关闭");

    let nm_kv_save = save_strata_params_to_config(
        &nm_ph_cfg,
        &StrataTuneParams {
            kv: "f8_e4m3".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(nm_kv_save.is_empty(), "{nm_kv_save:?}");
    let nm_kv_v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&nm_ph_cfg).unwrap()).unwrap();
    let nm_kv_user: Vec<&str> = nm_kv_v["user_args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(nm_kv_user.windows(2).any(|w| w == ["--kv", "fp8"]), "{nm_kv_user:?}");

    let nm_kv_bad = save_strata_params_to_config(
        &nm_ph_cfg,
        &StrataTuneParams {
            kv: "k8v4".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(nm_kv_bad.iter().any(|s| s.contains("KV")), "不支持的 k8v4 应报忽略: {nm_kv_bad:?}");

    // 9. Round 2 回归：NemoChonk Metal 关闭视觉写入 --no-vision
    save_strata_vision_to_config(
        &nm_cfg,
        &StrataVisionConfig {
            enabled: false,
            mmproj: nm_vis.display().to_string(),
            gpu: false,
            ..Default::default()
        },
    )
    .unwrap();
    let nm_v_off2: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&nm_cfg).unwrap()).unwrap();
    let nm_args2: Vec<&str> = nm_v_off2["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(nm_args2.contains(&"--no-vision"), "Metal 关闭视觉应写入 --no-vision: {nm_args2:?}");

    // 10. 3-pass audit regressions
    // H1: Unix zip_safe() chains path-traversal check with &&
    let sh_upd = crate::update::build_unix_update_script(1234, "/tmp/app.zip", "/tmp/ai-launcher");
    assert!(sh_upd.contains("grep -qE '^(/|\\\\|[A-Za-z]:)|(^|[/\\\\])\\.\\.([/\\\\]|$)' &&"), "{sh_upd}");

    // H3: parent dir containing q4_lite must not hijack NemoChonk
    let nemo_in_q4 = identify_strata_series_from_fields(
        "nemochonk",
        "strata-nemochonk.exe",
        "NemoChonk-Compact",
        r"D:\models\q4_lite\NemoChonk-Compact.strata",
    )
    .expect("should identify nemochonk");
    assert_eq!(nemo_in_q4.shape, "nemochonk");

    // H4/H5: hint-only Glimmer strips incompatible flags; NemoChonk v3.1 gets --ctx & --kv; hy4_engram_quant gets --kv
    let gl_hint = td.join("strata-gl-hint.json");
    std::fs::write(
        &gl_hint,
        serde_json::json!({
            "exe": "component:strata",
            "glimmer_mmproj": "mm.gguf",
            "args": ["--model", "m.gguf", "--kv-resident", "8192", "--prompt-cache-spread"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    assert!(!strata_config_args_are_compatible(&gl_hint));
    assert!(repair_incompatible_strata_config_args(&gl_hint));
    let gl_rep: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&gl_hint).unwrap()).unwrap();
    let gl_args: Vec<&str> = gl_rep["args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(!gl_args.contains(&"--kv-resident") && !gl_args.contains(&"--prompt-cache-spread"), "{gl_args:?}");

    let nm_v31_ignored = save_strata_params_to_config(
        &nm_v31,
        &StrataTuneParams {
            context: "64k".into(),
            kv: "int4".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(nm_v31_ignored.is_empty(), "{nm_v31_ignored:?}");
    let nm_v31_saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&nm_v31).unwrap()).unwrap();
    let nm_v31_user: Vec<&str> = nm_v31_saved["user_args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(nm_v31_user.windows(2).any(|w| w == ["--ctx", "65536"]), "{nm_v31_user:?}");
    assert!(nm_v31_user.windows(2).any(|w| w == ["--kv", "q4_0"]), "{nm_v31_user:?}");

    // H6: paired user_args overrides win (--no-kv-grow over --kv-grow; --vision over --no-vision)
    let pair_cfg = td.join("strata-pairs.json");
    std::fs::write(
        &pair_cfg,
        serde_json::json!({
            "exe": "component:strata",
            "arch": "qwen4exp",
            "args": ["--model", "m.gguf", "--kv-grow", "--no-vision"],
            "user_args": ["--no-kv-grow", "--vision", nm_vis.display().to_string()]
        })
        .to_string(),
    )
    .unwrap();
    assert!(!load_strata_extra_from_config(&pair_cfg).unwrap().kv_grow);
    assert!(load_strata_vision_from_config(&pair_cfg).unwrap().enabled);

    // M1 & L3: explicit NemoChonk drafting=off persists across reload; idle_unload_s=90 stays 90
    let nm_exp_cfg = td.join("strata-nm-exp.json");
    std::fs::write(
        &nm_exp_cfg,
        serde_json::json!({
            "exe": "component:strata-nemochonk",
            "arch": "nemochonk",
            "nemochonk_dmtp5": "DMTP5.strata",
            "idle_unload_s": 90,
            "args": ["--model", "NemoChonk-Compact.strata"],
            "user_args": []
        })
        .to_string(),
    )
    .unwrap();
    let nm_l = load_strata_params_from_config(&nm_exp_cfg).unwrap();
    assert_eq!(nm_l.idle_unload, "2");
    let _ = save_strata_params_to_config(
        &nm_exp_cfg,
        &StrataTuneParams {
            drafting: "off".into(),
            idle_unload: "2".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let nm_r = load_strata_params_from_config(&nm_exp_cfg).unwrap();
    assert_eq!(nm_r.drafting, "off");
    let nm_exp_v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&nm_exp_cfg).unwrap()).unwrap();
    assert_eq!(nm_exp_v["idle_unload_s"].as_u64(), Some(90));

    // M5: invalid kv/thinking preserves existing config instead of clearing
    let keep_cfg = td.join("strata-keep-invalid.json");
    std::fs::write(
        &keep_cfg,
        serde_json::json!({
            "exe": "component:strata-nemochonk",
            "arch": "nemochonk",
            "thinking": "on",
            "args": ["--model", "NemoChonk-Compact.strata"],
            "user_args": ["--kv", "q8_0"]
        })
        .to_string(),
    )
    .unwrap();
    let keep_ign = save_strata_params_to_config(
        &keep_cfg,
        &StrataTuneParams {
            kv: "k8v4".into(),
            thinking: "bogus".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(keep_ign.len() >= 2, "{keep_ign:?}");
    let keep_v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&keep_cfg).unwrap()).unwrap();
    assert_eq!(keep_v["thinking"].as_str(), Some("on"));
    let keep_user: Vec<&str> = keep_v["user_args"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(keep_user.windows(2).any(|w| w == ["--kv", "q8_0"]), "{keep_user:?}");

    // M10: StrataShapeUpdate::outdated() respects non-installable status
    let withdrawn = crate::system::StrataShapeUpdate {
        shape: "hy4".into(),
        installed: "0.1.95".into(),
        offered: "0.1.98".into(),
        status: "none-for-this-pc".into(),
        ..Default::default()
    };
    assert!(!withdrawn.outdated());

    // M12/M13: centralized NemoChonk default KV & KV offload helpers
    let nemo_m = crate::model_store::LlamaModel {
        name: "NemoChonk-Compact".into(),
        path: "NemoChonk-Compact.gguf".into(),
        arch: "nemo-chonk".into(),
        engine: "strata".into(),
        ..Default::default()
    };
    assert_eq!(crate::model_store::strata_default_kv_tag(&nemo_m), "bf16");
    assert!(!crate::model_store::strata_supports_kv_offload(&nemo_m));

    // L1: Windows reserved export filename
    let con_m = crate::model_store::LlamaModel {
        name: "CON".into(),
        path: hy_model.display().to_string(),
        engine: "strata".into(),
        ..Default::default()
    };
    let con_exp = crate::script::launch::export_model_to_script_with_strata_entry(
        &td.join("exp_con"),
        true,
        "",
        "",
        &con_m,
        None,
    )
    .unwrap();
    let con_fname = con_exp.file_name().unwrap().to_string_lossy();
    assert!(con_fname.contains("-m_CON.bat"), "{con_fname}");

    let _ = std::fs::remove_dir_all(&td);
}
