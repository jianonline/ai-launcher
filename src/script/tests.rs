//! script 模块单元测试。

use super::*;

    #[test]
    fn test_render_comfy_script() {
        let body = render_comfy_script("D:\\ComfyUI_windows_portable", "20");
        assert!(body.contains("@num 20"), "缺少编号头");
        assert!(body.contains("@kind comfyui"), "缺少 kind 头");
        assert!(body.contains("--port"), "缺少端口参数");
        assert!(body.contains("ComfyUI"), "缺少 main.py 路径");
        if cfg!(windows) {
            assert!(body.contains("\r\n"), "bat 必须 CRLF");
            assert!(!body.replace("\r\n", "").contains('\n'), "不能混入裸 LF");
        }
    }

#[cfg(test)]
mod engine_tests {
    use super::*;

    #[test]
    fn test_engine_for_arch() {
        // Strata 引擎实现过的三类
        assert_eq!(engine_for_arch("qwen4exp"), "strata");
        // inkling2 仅在本机安装了 components/shapes/inkling2 时动态加入支持列表；
        // CI 不应假设 runner 上装有 Strata 组件。
        assert_eq!(engine_for_arch("qwen35moe"), "strata");
        assert_eq!(engine_for_arch("Qwen35MoE"), "strata", "大小写不敏感");
        // 只有 llama.cpp 认识的
        assert_eq!(engine_for_arch("qwen35"), "llama");
        assert_eq!(engine_for_arch("qwen2"), "llama");
        assert_eq!(engine_for_arch("gemma4"), "llama");
        assert_eq!(engine_for_arch("hy_v3"), "llama");
        assert_eq!(engine_for_arch("hunyuan-dense"), "llama");
        assert_eq!(engine_for_arch(""), "llama", "架构读不到要保守退回 llama.cpp");
    }

    #[test]
    fn test_resolve_engine() {
        let mk = |engine: &str, arch: &str| crate::model_store::LlamaModel {
            engine: engine.to_string(),
            arch: arch.to_string(),
            ..Default::default()
        };
        // auto：按架构
        assert_eq!(resolve_engine(&mk("", "qwen4exp")), "strata");
        assert_eq!(resolve_engine(&mk("", "qwen2")), "llama");
        assert_eq!(resolve_engine(&mk("", "")), "llama");
        // 手选优先，架构再支持也听人的
        assert_eq!(resolve_engine(&mk("llama", "qwen4exp")), "llama");
        // 手选 strata 就算架构不支持也照办（用户知道自己在干嘛）
        assert_eq!(resolve_engine(&mk("strata", "qwen2")), "strata");
        // 认不出的值当自动
        assert_eq!(resolve_engine(&mk("whatever", "qwen35moe")), "strata");
    }
}

// 本文件根模块已叫 `tests`（tests.rs），这里改名避免 module_inception
#[cfg(test)]
mod unit_tests {
    /// 创建一个唯一的临时目录用于文件系统相关测试。
    /// 沙盒/权限受限环境下创建或写入探测可能失败——返回 None，测试跳过而不是 panic。
    pub(super) fn test_tmp_dir(tag: &str) -> Option<std::path::PathBuf> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ai-launcher-test-{}-{}-{}",
            tag,
            std::process::id(),
            seq
        ));
        if std::fs::create_dir_all(&dir).is_err() {
            return None;
        }
        let probe = dir.join(".write_probe");
        match std::fs::write(&probe, b"x") {
            Ok(()) => {
                let _ = std::fs::remove_file(&probe);
                Some(dir)
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&dir);
                None
            }
        }
    }

    #[test]
    fn test_read_gguf_meta_real() {
        // 本机有模型文件时才跑（CI / 别的机器上跳过）
        let candidates = [
            r"E:\Moden\models\qwen35-9b-defiant-fable\Qwen3.5-9B-The-Defiant-Fable-Uncnr-Heretic-NEO-MAX-Q4_K_M.gguf",
            r"E:\Moden\models\index-mt9b\Index-Translate-9B-Q4_K_M.gguf",
        ];
        let Some(path) = candidates.iter().find(|p| std::path::Path::new(p).exists()) else {
            eprintln!("skip: 本机没有测试用的 gguf");
            return;
        };
        let meta = super::read_gguf_meta(path).expect("应该能读出 gguf 头");
        eprintln!(
            "blocks={} heads={} heads_kv={} embd={} k={} v={} moe_interval={} n_ctx_train={} kv_per_token={}B",
            meta.block_count,
            meta.head_count,
            meta.head_count_kv,
            meta.embedding_length,
            meta.key_length,
            meta.value_length,
            meta.full_attention_interval,
            meta.context_length,
            meta.kv_bytes_per_token()
        );
        assert!(meta.block_count > 0);
        assert!(meta.head_count > 0);
        assert!(meta.head_count_kv > 0 && meta.head_count_kv <= meta.head_count);
        assert!(meta.embedding_length > 0);
        assert!(meta.kv_bytes_per_token() > 0);
        eprintln!("估算 ctx = {}", super::estimate_ctx(path, &meta));
    }

    #[test]
    fn test_comfy_pure_args() {
        let Some(base) = test_tmp_dir("pure_args") else {
            eprintln!("skip: 临时目录不可用，跳过 comfy_pure_args 测试");
            return;
        };
        let nodes = base.join("custom_nodes");
        std::fs::create_dir_all(nodes.join("FreeVideo")).unwrap();
        std::fs::create_dir_all(nodes.join("comfyui-kjnodes")).unwrap();
        std::fs::create_dir_all(nodes.join("ComfyUI-Manager")).unwrap();
        std::fs::create_dir_all(nodes.join("__pycache__")).unwrap();

        let args = super::comfy_pure_args(&base.to_string_lossy());
        assert!(args.contains("--disable-all-custom-nodes"), "{}", args);
        assert!(args.contains("--whitelist-custom-nodes"), "{}", args);
        assert!(args.contains("comfyui-kjnodes"), "{}", args);
        assert!(args.contains("ComfyUI-Manager"), "{}", args);
        // FreeVideo 必须被排除在外，__pycache__ 也不该进白名单
        assert!(!args.contains("FreeVideo"), "{}", args);
        assert!(!args.contains("__pycache__"), "{}", args);

        // 目录不存在时安静返回空串，不能 panic
        assert_eq!(super::comfy_pure_args("C:/__no_such_dir__"), "");
        assert_eq!(super::comfy_pure_args(""), "");
        let _ = std::fs::remove_dir_all(&base);
    }

    use super::*;

    #[test]
    fn test_parse_strata_usage_prometheus() {
        let sample = "\
# HELP llamacpp:prompt_tokens_total Prompt tokens read
# TYPE llamacpp:prompt_tokens_total counter
llamacpp:prompt_tokens_total 1200
llamacpp:prompt_tokens_cached_total 350
llamacpp:tokens_predicted_total 480
strata:requests_total 5
strata:drafts_offered_total 200
strata:drafts_accepted_total 150
";
        let u = super::parse_usage_prometheus(sample).expect("应能解析 Strata /metrics/prometheus");
        assert_eq!(u.prompt, 1200);
        assert_eq!(u.cached, 350);
        assert_eq!(u.output, 480);
        assert_eq!(u.draft, 200);
        assert_eq!(u.accepted, 150);
    }

    #[test]
    fn test_find_exec_dir() {
        // 用临时目录模拟：root/build-v100/bin/llama-server
        let Some(tmp) = test_tmp_dir("find") else {
            eprintln!("skip: 临时目录不可用，跳过 find_exec_dir 测试");
            return;
        };
        std::fs::create_dir_all(tmp.join("build-v100/bin")).unwrap();
        std::fs::create_dir_all(tmp.join("build/bin")).unwrap();
        std::fs::write(tmp.join("build-v100/bin/llama-server"), "x").unwrap();
        std::fs::write(tmp.join("build/bin/llama-server"), "x").unwrap();

        let root = tmp.display().to_string();
        let found = find_exec_dir(&root, "llama-server");
        // 应找到某个 bin 目录（含 llama-server）
        assert!(found.contains("bin"), "应找到 bin 子目录，实际: {}", found);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_find_mmproj() {
        let Some(tmp) = test_tmp_dir("mmproj") else {
            eprintln!("skip: 临时目录不可用，跳过 find_mmproj 测试");
            return;
        };
        std::fs::write(tmp.join("model.gguf"), "x").unwrap();
        std::fs::write(tmp.join("model.mmproj-Q8_0.gguf"), "x").unwrap();

        let found = find_mmproj(&tmp.join("model.gguf").display().to_string());
        assert!(found.is_some(), "应找到 mmproj 文件");
        assert!(found.unwrap().contains("mmproj"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_scripts_dir_is_usable() {
        // 目录必须存在且可写：否则导入脚本时 std::fs::copy 会报 os error 3
        let d = scripts_dir();
        assert!(d.is_dir(), "scripts_dir 不存在: {}", d.display());
        let probe = d.join(".write_probe");
        std::fs::write(&probe, b"x").expect("scripts_dir 不可写");
        let _ = std::fs::remove_file(&probe);
    }

    #[test]
    fn test_check_and_fix_script_paths() {
        let Some(dir) = test_tmp_dir("pathfix") else {
            eprintln!("skip: 临时目录不可用，跳过 check_and_fix_script_paths 测试");
            return;
        };
        let fp = dir.join("98-test.bat");
        std::fs::write(
            &fp,
            "@echo off\r\nset \"LLAMA=D:\\llama\\llama-OLD-1\"\r\n\"%LLAMA%\\llama-server.exe\"\r\n",
        )
        .unwrap();
        let s = ModelScript {
            num: "98".into(),
            name: "98-test".into(),
            kind: ScriptKind::Llama,
            port: "8099".into(),
            path: fp.clone(),
            running: false,
            loading: false,
            model_files: Vec::new(),
            strata_config: None,
            strata_model: None,
        };
        let issues = check_script_paths(std::slice::from_ref(&s), "D:\\llama\\llama-NEW-2", "", "", "");
        assert_eq!(issues.len(), 1, "{:?}", issues);
        assert!(issues[0].path.contains("llama-OLD-1"), "{:?}", issues[0]);
        let n = fix_script_paths(&s, &issues).unwrap();
        assert_eq!(n, 1);
        let after = std::fs::read_to_string(&fp).unwrap();
        assert!(after.contains("llama-NEW-2"), "{}", after);
        assert!(after.contains("\r\n"), "必须保留 CRLF");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_debug_listening_ports() {
        let set = listening_ports();
        let mut v: Vec<&String> = set.iter().collect();
        v.sort();
        println!("COUNT={} PORTS={:?}", set.len(), v);
    }

    #[test]
    fn test_meta_roundtrip() {
        let Some(tmp) = test_tmp_dir("meta_roundtrip") else {
            eprintln!("skip: 临时目录不可用，跳过 meta_roundtrip 测试");
            return;
        };

        // .bat：已有 @name 行，改值后读回
        let bat = tmp.join("30-x.bat");
        std::fs::write(&bat, "@echo off\r\nrem @name 旧名字\r\nrem @port 8080\r\n").unwrap();
        set_meta(&bat, "@name", "新名字").unwrap();
        assert_eq!(read_meta(&bat, "@name").as_deref(), Some("新名字"));
        let txt = std::fs::read_to_string(&bat).unwrap();
        assert!(txt.contains("rem @name 新名字"));
        assert!(!txt.contains("旧名字"));

        // .sh：没有该行时插在 shebang 之后
        let sh = tmp.join("31-y.sh");
        std::fs::write(&sh, "#!/bin/bash\nPORT=8080\n").unwrap();
        set_meta(&sh, "@note", "备注内容").unwrap();
        assert_eq!(read_meta(&sh, "@note").as_deref(), Some("备注内容"));
        let txt2 = std::fs::read_to_string(&sh).unwrap();
        assert!(txt2.contains("# @note 备注内容"));
        assert_eq!(txt2.lines().next(), Some("#!/bin/bash"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_resolve_output_dir() {
        // 用户指定了就原样用（前后空白会被去掉）
        assert_eq!(resolve_output_dir("C:\\X", "  D:\\pics  "), "D:\\pics");
        // 没指定 + 目录不存在：仍然给出 <root>\output 这个约定路径
        let auto = resolve_output_dir("C:\\definitely-not-here-9x8", "");
        assert!(auto.ends_with("output"), "got {auto}");
        // 连 ComfyUI 目录都没设 → 空
        assert_eq!(resolve_output_dir("", ""), "");
    }

    #[test]
    fn test_workflow_name_strip() {
        // 工作流文件名带编号时，生成的条目名不该重复编号
        assert_eq!(wf_display_name("01_文生图_Z-Image-Turbo-INT8"), "文生图_Z-Image-Turbo-INT8");
        assert_eq!(wf_display_name("10-只做立绘_狐耳少女生图"), "只做立绘_狐耳少女生图");
        assert_eq!(wf_display_name("无编号工作流"), "无编号工作流");
        assert_eq!(wf_display_name("01"), "01");
    }

    #[test]
    fn test_comfy_url_with_workflow_encodes() {
        let u = comfy_url_with_workflow_at("8081", Some("02_文生图_Qwen-Image-2.1-无审查.json"));
        assert!(u.starts_with("http://127.0.0.1:8081/?workflow="), "{}", u);
        assert!(u.contains("%E6%96%87"), "中文应被百分号编码: {}", u);
        assert!(!u.contains(' '), "不该有裸空格: {}", u);
        let plain = comfy_url_with_workflow_at("8090", None);
        assert_eq!(plain, "http://127.0.0.1:8090/");
    }

    #[test]
    fn test_model_rename() {
        let mut store = crate::model_store::ModelStore::default();
        for name in ["a", "b"] {
            store.models.push(crate::model_store::LlamaModel {
                name: name.to_string(),
                ..Default::default()
            });
        }
        assert!(store.rename("a", "c"));
        assert!(store.models.iter().any(|x| x.name == "c"));
        assert!(!store.rename("c", "b"), "重名应失败");
        assert!(!store.rename("nope", "z"), "不存在的名字应失败");
    }

    #[test]
    fn test_update_port() {
        let content = "# @num 01\n# @port 8080\n\n#!/bin/bash\nPORT=8080\n";
        let updated = update_port(content, "8088");
        assert!(updated.contains("# @port 8088"), "元数据 @port 应改为 8088");
        assert!(updated.contains("PORT=8088"), "PORT 变量应改为 8088");
        assert!(!updated.contains("8080"), "不应残留 8080");

        let bat = "rem @port 8292\r\nset \"PORT=8292\"\r\nset PORT=8292\r\n:: @port 8292\r\necho %PORT%\r\n";
        let got_bat = update_port(bat, "8399");
        assert_eq!(
            got_bat,
            "rem @port 8399\r\nset \"PORT=8399\"\r\nset PORT=8399\r\n:: @port 8399\r\necho %PORT%\r\n"
        );
    }

    #[test]
    fn test_comfy_from_args_preserves_unknown_values() {
        let p = ComfyParams::from_args(
            "--lowvram --port 8292 --listen 0.0.0.0 --custom foo --bar baz qux --fp8_e4m3fn-unet",
        );
        assert_eq!(p.vram, "lowvram");
        assert_eq!(p.extra, "--custom foo --bar baz qux --fp8_e4m3fn-unet");
        let args = p.to_args();
        assert!(args.contains("--lowvram"));
        assert!(args.contains("--custom foo"));
        assert!(args.contains("--bar baz qux"));
        assert!(!args.contains("8292"));
        assert!(!args.contains("0.0.0.0"));
    }

    #[test]
    fn test_usage_state_persists_last_baseline() {
        let mut st = super::parse_usage_state_json("{}");
        let first = TokenUsage {
            prompt: 1000,
            cached: 200,
            output: 300,
            draft: 50,
            accepted: 40,
        };
        assert!(super::apply_usage_sample(&mut st, "8092", first.clone()));
        assert_eq!(st.totals.prompt, 1000);
        assert_eq!(st.totals.output, 300);

        // 模拟重启启动器：序列化再反序列化，外部模型仍在跑且计数没变 -> 不得重复累加
        let saved = super::serialize_usage_state(&st);
        let mut reloaded = super::parse_usage_state_json(&saved);
        assert!(!super::apply_usage_sample(&mut reloaded, "8092", first));
        assert_eq!(reloaded.totals.prompt, 1000);
        assert_eq!(reloaded.totals.output, 300);

        // 新增 100 prompt / 50 output -> 只加增量
        let second = TokenUsage {
            prompt: 1100,
            cached: 250,
            output: 350,
            draft: 60,
            accepted: 48,
        };
        assert!(super::apply_usage_sample(&mut reloaded, "8092", second));
        assert_eq!(reloaded.totals.prompt, 1100);
        assert_eq!(reloaded.totals.output, 350);
    }

    #[test]
    fn test_atomic_write_overwrites_safely() {
        let Some(tmp) = test_tmp_dir("atomic") else {
            eprintln!("skip: 临时目录不可用，跳过 atomic_write 测试");
            return;
        };
        let p = tmp.join("atomic.json");
        crate::config::atomic_write(&p, b"{\"v\":1}").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"v\":1}");
        crate::config::atomic_write(&p, b"{\"v\":2}").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"v\":2}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_parse_llama_version() {
        let out = "version: 1.0.0-dev (build 1, commit b1b770d)\nbuilt with Clang 22.0.0 for Linux x86_64\n";
        assert_eq!(parse_llama_version(out), "1.0.0-dev (build 1, commit b1b770d)");
    }

    #[test]
    fn test_scan() {
        let scripts = scan_scripts();
        println!("扫描到 {} 个脚本", scripts.len());
        for s in &scripts {
            println!("  {} [{}] :{}  {}", s.num, s.kind.label(), s.port, s.name);
            assert_eq!(s.num.len(), 2, "编号应为两位数字");
            assert!(!s.name.is_empty(), "名字不应为空");
        }
    }


    #[test]
    fn test_extract_speed() {
        let log = r#"0.06.528.701 I slot print_timing: id 0 | task 0 | prompt eval time = 82.02 ms / 14 tokens ( 5.86 ms per token, 170.69 tokens per second)
0.06.528.705 I slot print_timing: id 0 | task 0 | eval time = 515.51 ms / 30 tokens ( 17.78 ms per token, 56.25 tokens per second)
"#;
        let (prompt, eval) = extract_speed(log);
        assert_eq!(prompt, "170.69 t/s", "预填速度应为 170.69 t/s，实际: {}", prompt);
        assert_eq!(eval, "56.25 t/s", "解码速度应为 56.25 t/s，实际: {}", eval);
    }

    #[test]
    fn test_extract_stats() {
        let log = r#"0.02.816.647 I srv load_model: initializing, n_slots = 1, n_ctx_slot = 262144, kv_unified = 'false'
0.07.404.431 I slot print_timing: prompt eval time = 77.88 ms / 18 tokens ( 231.14 tokens per second)
0.07.404.435 I slot print_timing: eval time = 1397.93 ms / 80 tokens ( 56.51 tokens per second)
0.12.660.130 I slot print_timing: draft acceptance = 0.75926 ( 41 accepted / 54 generated), mean len = 3.28
"#;
        let stats = extract_stats(log);
        assert_eq!(stats.prompt_speed, "231.14 t/s");
        assert_eq!(stats.eval_speed, "56.51 t/s");
        assert_eq!(stats.draft_accept, "75.9%");
        assert_eq!(stats.kv_ctx, "256K");
    }

    #[test]
    fn test_extract_stats_wrap_chinese_and_latest() {
        let log = r#"12:00:01    📊 本次输入 128 token，预填速度 180.5 tok/s
12:00:03    📤 已生成 32 token，速度 45.2 tok/s
12:00:05    📤 输出完成：64 token，速度 48.9 tok/s
12:00:05    🎲 MTP 草稿接受率 60%（30/50）
12:01:10    📊 本次输入 256 token，预填速度 312.4 tok/s
12:01:14    📤 输出完成：120 token，速度 61.7 tok/s
12:01:14    🎲 MTP 草稿接受率 76%（41/54）
"#;
        let stats = extract_stats(log);
        assert_eq!(stats.prompt_speed, "312.4 t/s");
        assert_eq!(stats.eval_speed, "61.7 t/s");
        assert_eq!(stats.draft_accept, "75.9%");
    }

    #[test]
    fn test_parse_llama_metrics_and_runtime_stats() {
        let body = r#"# HELP llamacpp:prompt_tokens_total Number of prompt tokens processed.
# TYPE llamacpp:prompt_tokens_total counter
llamacpp:prompt_tokens_total{model="qwen"} 1000
llamacpp:prompt_seconds_total{model="qwen"} 2.5
llamacpp:prompt_tokens_seconds 0
llamacpp:tokens_predicted_total 300
llamacpp:tokens_predicted_seconds_total 5.0
llamacpp:predicted_tokens_seconds 0
llamacpp:spec_decode_num_draft_tokens_total 80
llamacpp:spec_decode_num_accepted_tokens_total 62
"#;
        let raw = super::parse_llama_metrics_text(body).expect("应解析出 metrics");
        let st1 = super::runtime_stats_from_metrics("test-port-1", &raw);
        assert_eq!(st1.prompt_speed, "400.0 t/s");
        assert_eq!(st1.eval_speed, "60.0 t/s");
        assert_eq!(st1.draft_accept, "77.5%");

        // 第二次请求到来：增量计算应反映新请求速度而非旧均值
        let body2 = r#"llamacpp:prompt_tokens_total 1500
llamacpp:prompt_seconds_total 3.5
llamacpp:tokens_predicted_total 500
llamacpp:tokens_predicted_seconds_total 7.5
llamacpp:spec_decode_num_draft_tokens_total 100
llamacpp:spec_decode_num_accepted_tokens_total 80
"#;
        let raw2 = super::parse_llama_metrics_text(body2).expect("应解析出 metrics");
        let st2 = super::runtime_stats_from_metrics("test-port-1", &raw2);
        assert_eq!(st2.prompt_speed, "500.0 t/s");
        assert_eq!(st2.eval_speed, "80.0 t/s");
        assert_eq!(st2.draft_accept, "80.0%");

        // 日志缺失字段由 /metrics 补齐，日志已有字段保留不覆盖
        let mut combined = RuntimeStats {
            prompt_speed: "222.2 t/s".to_string(),
            ..Default::default()
        };
        combined.merge_fallback(&st2);
        assert_eq!(combined.prompt_speed, "222.2 t/s");
        assert_eq!(combined.eval_speed, "80.0 t/s");
        assert_eq!(combined.draft_accept, "80.0%");
    }

    #[test]
    fn test_parse_bench_tg() {
        let md = r#"| model                          |       size |     params | backend    | ngl |  fa |            test |                  t/s |
| ------------------------------ | ---------: | ---------: | ---------- | --: | --: | --------------: | -------------------: |
| qwen35 9B Q6_K                 |   7.03 GiB |     9.20 B | ROCm       |  99 |   1 |           pp256 |        893.16 ± 0.00 |
| qwen35 9B Q6_K                 |   7.03 GiB |     9.20 B | ROCm       |  99 |   1 |           tg128 |         57.85 ± 0.00 |
"#;
        let tps = parse_bench_tg(md);
        assert_eq!(tps, 57.85, "应解析出 tg128 的 57.85，实际: {}", tps);
    }

    #[test]
    fn test_tune_parse_and_apply() {
        let content = r#"ARGS=(
  --ctx-size 8192
  -ngl 99
  -fa on
  -t 6
)
"#;
        let p = TuneParams::from_content(content);
        assert_eq!(p.ctx, "8192");
        assert_eq!(p.ngl, "99");
        assert_eq!(p.fa, "on");
        assert_eq!(p.threads, "6");

        // 修改 ctx 和 threads
        let mut p2 = p.clone();
        p2.ctx = "16384".to_string();
        p2.threads = "8".to_string();
        let out = apply_tune(content, &p2);
        assert!(out.contains("--ctx-size 16384"), "ctx 应替换为 16384，实际: {}", out);
        assert!(out.contains("-t 8"), "threads 应替换为 8，实际: {}", out);
        assert!(out.contains("-ngl 99"), "未改的 ngl 应保留");
    }
    /// 真实起停测试：只在 Linux 上手动跑（会真的拉起 llama-server 读 7GB 模型）。
    /// 用法：AI_LAUNCHER_LIVE_TEST=1 cargo test --release --target-dir ... test_live_start_stop -- --ignored --nocapture
    #[test]
    #[ignore = "会真的启动引擎，需要 AI_LAUNCHER_LIVE_TEST=1"]
    #[cfg(not(target_os = "windows"))]
    fn test_live_start_stop_linux() {
        if std::env::var("AI_LAUNCHER_LIVE_TEST").is_err() {
            println!("未设置 AI_LAUNCHER_LIVE_TEST=1，跳过");
            return;
        }
        let all = super::scan_scripts();
        let s = match all.iter().find(|x| x.num == "01") {
            Some(v) => v.clone(),
            None => {
                println!("没有 01 号脚本，跳过");
                return;
            }
        };
        println!("[目标] {} {} :{}", s.num, s.name, s.port);
        let paths = super::LaunchPaths {
            llama: String::new(),
            sd: String::new(),
            comfy: String::new(),
            strata: String::new(),
            comfy_pure: true,
            open_browser: false,
        };
        let msg = super::start_script(&s, &all, &paths, None).unwrap_or_else(|e| e);
        println!("[start] {}", msg);

        let mut up = false;
        for i in 1..=40 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let procs = crate::system::all_processes();
            let (running, loading) = super::run_state(&s, &procs, &std::collections::HashSet::new());
            let listening = super::port_listening(&s.port);
            println!("[{:2}s] running={} loading={} listening={}", i, running, loading, listening);
            if running {
                up = true;
                break;
            }
        }
        let log = s.log_path();
        let tail = super::read_tail_lines(&log, 5);
        if !tail.trim().is_empty() {
            println!("[日志尾部]\n{}", tail);
        }
        assert!(up, "40 秒内没有起来");

        let msg2 = super::stop_script(&s);
        println!("[stop] {}", msg2);
        std::thread::sleep(std::time::Duration::from_secs(5));
        assert!(!super::port_listening(&s.port), "停止后端口仍被占用");
        println!("[OK] 起停闭环通过");
    }
    /// 真实端口冲突测试：占住 8080 后启动应被拒绝。
    #[test]
    #[ignore = "需要 AI_LAUNCHER_LIVE_TEST=1"]
    #[cfg(not(target_os = "windows"))]
    fn test_live_port_conflict_linux() {
        if std::env::var("AI_LAUNCHER_LIVE_TEST").is_err() {
            println!("未设置 AI_LAUNCHER_LIVE_TEST=1，跳过");
            return;
        }
        let mut hog = match std::process::Command::new("python3")
            .args([
                "-c",
                "import socket,time;s=socket.socket();s.bind(('0.0.0.0',8080));s.listen(1);time.sleep(120)",
            ])
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                println!("python3 起不来，跳过: {}", e);
                return;
            }
        };
        std::thread::sleep(std::time::Duration::from_secs(2));
        // 端口缓存 TTL 1200ms，等它过期再看
        std::thread::sleep(std::time::Duration::from_millis(1400));
        println!("[占用检查] 8080 listening = {}", super::port_listening("8080"));
        let all = super::scan_scripts();
        let s = all.iter().find(|x| x.num == "01").unwrap().clone();
        let paths = super::LaunchPaths {
            llama: String::new(),
            sd: String::new(),
            comfy: String::new(),
            strata: String::new(),
            comfy_pure: true,
            open_browser: false,
        };
        let msg = super::start_script(&s, &all, &paths, None).unwrap_or_else(|e| e);
        println!("[冲突提示] {}", msg);
        let _ = hog.kill();
        let _ = hog.wait();
        assert!(msg.contains("已被占用"), "应提示端口冲突，实际: {}", msg);
    }

    /// 调优相关探测：物理核心、显存、GGUF 头。
    #[test]
    #[ignore = "需要 AI_LAUNCHER_LIVE_TEST=1"]
    #[cfg(not(target_os = "windows"))]
    fn test_live_tune_probe_linux() {
        if std::env::var("AI_LAUNCHER_LIVE_TEST").is_err() {
            println!("未设置 AI_LAUNCHER_LIVE_TEST=1，跳过");
            return;
        }
        let cores = super::physical_cores();
        let vram = super::vram_mb();
        println!("[核心] {}", cores);
        println!("[显存] {:?}", vram);
        assert!(cores > 0, "物理核心数应大于 0");

        let model = "/home/hermit/Documents/Strata/Models/index-mt9b/Index-Translate-9B.Q6_K.gguf";
        if !std::path::Path::new(model).exists() {
            println!("[gguf] {} 不存在，跳过", model);
            return;
        }
        let meta = super::read_gguf_meta(model).expect("应能读出 gguf 头");
        println!(
            "[gguf] blocks={} heads={} heads_kv={} k={} v={} interval={} n_ctx_train={}",
            meta.block_count,
            meta.head_count,
            meta.head_count_kv,
            meta.key_length,
            meta.value_length,
            meta.full_attention_interval,
            meta.context_length
        );
        println!("[kv] 每 token {} 字节", meta.kv_bytes_per_token());
        assert!(meta.block_count > 0 && meta.context_length > 0);
        let ctx = super::estimate_ctx(model, &meta);
        println!("[估算 ctx] {:?}", ctx);
    }

    /// 局域网共享时走独立端口：应真的监听到 8090 而不是脚本里的 8080。
    #[test]
    #[ignore = "需要 AI_LAUNCHER_LIVE_TEST=1，会真的启动引擎"]
    #[cfg(not(target_os = "windows"))]
    fn test_live_lan_override_linux() {
        if std::env::var("AI_LAUNCHER_LIVE_TEST").is_err() {
            println!("未设置 AI_LAUNCHER_LIVE_TEST=1，跳过");
            return;
        }
        let all = super::scan_scripts();
        let s = all.iter().find(|x| x.num == "01").unwrap().clone();
        let paths = super::LaunchPaths {
            llama: String::new(),
            sd: String::new(),
            comfy: String::new(),
            strata: String::new(),
            comfy_pure: true,
            open_browser: false,
        };
        super::set_lan_share(true);
        let msg = super::start_script(&s, &all, &paths, Some("8090")).unwrap_or_else(|e| e);
        println!("[start] {}", msg);
        let mut ok = false;
        for i in 1..=40 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let listening = super::port_listening("8090");
            println!("[{:2}s] 8090 listening={}", i, listening);
            if listening {
                ok = true;
                break;
            }
        }
        let stop_msg = super::stop_script(&s);
        println!("[stop] {}", stop_msg);
        super::set_lan_share(false);
        assert!(ok, "局域网端口 8090 没监听");
        std::thread::sleep(std::time::Duration::from_secs(4));
        assert!(!super::port_listening("8090"), "停止后 8090 仍占用");
    }

    #[test]
    fn test_comfy_from_args_quotes_and_negative_values() {
        let p = ComfyParams::from_args(
            r#"--lowvram --temp -0.5 --bias -1 --title "hello world" --single 'foo bar' --flag"#,
        );
        assert_eq!(p.vram, "lowvram");
        assert!(p.extra.contains("--temp -0.5"), "负数参数不应被截断: {}", p.extra);
        assert!(p.extra.contains("--bias -1"), "负整数参数不应被截断: {}", p.extra);
        assert!(
            p.extra.contains(r#"--title "hello world""#),
            "双引号参数应完整保留: {}",
            p.extra
        );
        assert!(
            p.extra.contains("--single 'foo bar'"),
            "单引号参数应完整保留: {}",
            p.extra
        );
        assert!(p.extra.contains("--flag"), "布尔 flag 应保留: {}", p.extra);
    }

    #[test]
    fn test_log_actual_path_no_panic_on_dot_log_stem() {
        let tmp = std::env::temp_dir().join(format!(
            "ai-launcher-log-stem-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::create_dir_all(&tmp);
        // 构造 stem = "01-qwen.l" 与日志目录中同前缀短文件名 "01-qwen.log"，此前 &name[9..7] 会 panic
        let s = ModelScript {
            num: "01".to_string(),
            name: "qwen".to_string(),
            kind: ScriptKind::Llama,
            port: "8092".to_string(),
            path: tmp.join("01-qwen.l.sh"),
            running: false,
            loading: false,
            model_files: Vec::new(),
            strata_config: None,
            strata_model: None,
        };
        let main_log = s.log_path();
        if let Some(parent) = main_log.parent() {
            let _ = std::fs::create_dir_all(parent);
            let trap = parent.join("01-qwen.log");
            let _ = std::fs::write(&trap, "trap");
            let _ = s.log_actual_path();
            let _ = std::fs::remove_file(&trap);
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_parse_port_rejects_empty_and_zero() {
        // 空 @port 不应截断，应继续回退解析命令行 --port
        let s1 = "# @port \nllama-server --port 8199\n";
        assert_eq!(parse_port(s1).as_deref(), Some("8199"));
        // 端口 0 无效，也应跳过
        let s2 = "rem @port 0\nset \"PORT=8201\"\n";
        assert_eq!(parse_port(s2).as_deref(), Some("8201"));
    }

    #[test]
    fn test_meta_key_boundary_no_clobber() {
        let Some(tmp) = test_tmp_dir("meta_boundary") else {
            eprintln!("skip: 临时目录不可用，跳过 meta_key_boundary 测试");
            return;
        };
        let dir = tmp;
        let tmp = dir.join("test.sh");
        std::fs::write(&tmp, "#!/bin/bash\n# @name_en EnglishName\n# @name: 中文名\n").unwrap();
        assert_eq!(read_meta(&tmp, "@name").as_deref(), Some("中文名"));
        assert_eq!(read_meta(&tmp, "@name_en").as_deref(), Some("EnglishName"));
        set_meta(&tmp, "@name", "新中文名").unwrap();
        assert_eq!(read_meta(&tmp, "@name").as_deref(), Some("新中文名"));
        assert_eq!(read_meta(&tmp, "@name_en").as_deref(), Some("EnglishName"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_strata_model_of_boundary_and_quotes() {
        // 不应把 --model-path 误识别成 -path
        let s1 = "# comment --model ignored\nstrata launch --model-path /tmp/a --model \"Qwen 3.5\"\n";
        assert_eq!(strata_model_of(s1), "Qwen 3.5");
        let s2 = "strata launch --model='org/model-a'\n";
        assert_eq!(strata_model_of(s2), "org/model-a");
        let s3 = "REM strata launch --model nope\nstrata launch --model-dir /x\n";
        assert_eq!(strata_model_of(s3), "");
    }

    #[test]
    fn test_inject_extra_args_continuations_and_comments() {
        let bat = "@echo off\nREM python main.py\npython main.py --port 8188 ^\n  --listen\n";
        let out = inject_extra_args(bat, "--lowvram");
        assert!(out.contains("REM python main.py\n"), "REM 注释行不应被修改: {}", out);
        assert!(
            out.contains("python main.py --port 8188 --lowvram ^\n"),
            "参数应插在续行符 ^ 之前: {}",
            out
        );

        let sh = "#!/bin/bash\n# python main.py\n$STRATA launch --port 8092 >> out.log 2>&1 &\n";
        let out2 = inject_extra_args(sh, "--extra 1");
        assert!(out2.contains("# python main.py\n"));
        assert!(
            out2.contains("$STRATA launch --port 8092 --extra 1 >> out.log 2>&1 &"),
            "参数应插在重定向之前: {}",
            out2
        );
    }

    #[test]
    fn test_comfy_pure_args_quotes_spaces() {
        let Some(tmp) = test_tmp_dir("comfy_nodes") else {
            eprintln!("skip: 临时目录不可用，跳过 comfy_pure_args_quotes_spaces 测试");
            return;
        };
        let nodes = tmp.join("custom_nodes");
        std::fs::create_dir_all(nodes.join("My Custom Node")).unwrap();
        std::fs::create_dir_all(nodes.join("ComfyUI-Manager")).unwrap();
        std::fs::create_dir_all(nodes.join("FreeVideo")).unwrap();

        let args = comfy_pure_args(tmp.to_str().unwrap());
        assert!(args.contains("ComfyUI-Manager"));
        assert!(args.contains("\"My Custom Node\""), "含空格节点目录应加引号: {}", args);
        assert!(!args.to_ascii_lowercase().contains("freevideo"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_apply_tune_skips_comments_and_handles_aliases() {
        let script = "# --ctx-size 4096\nREM -ngl 10\nllama-server -c 8192 -ngl 32 -fa off -t 4\n";
        let p = TuneParams {
            ctx: "32768".to_string(),
            ngl: "99".to_string(),
            fa: "on".to_string(),
            threads: "8".to_string(),
            ..Default::default()
        };
        let out = apply_tune(script, &p);
        assert!(out.contains("# --ctx-size 4096\n"), "# 注释不应被改动: {}", out);
        assert!(out.contains("REM -ngl 10\n"), "REM 注释不应被改动: {}", out);
        assert!(out.contains("-c 32768"), "应替换短参数 -c: {}", out);
        assert!(out.contains("-ngl 99"), "应替换短参数 -ngl: {}", out);
        assert!(out.contains("-fa on"), "应替换短参数 -fa: {}", out);
        assert!(out.contains("-t 8"), "应替换短参数 -t: {}", out);
    }

    #[test]
    fn test_fix_script_paths_preserves_exe_suffix() {
        let Some(tmp) = test_tmp_dir("fixpath") else {
            eprintln!("skip: 临时目录不可用，跳过 fix_script_paths_preserves_exe_suffix 测试");
            return;
        };
        let sp = tmp.join("01-test.bat");
        let old_exe = r"D:\old\llama\llama-server.exe";
        std::fs::write(&sp, format!("@echo off\n\"{}\" --port 8092\n", old_exe)).unwrap();
        let s = ModelScript {
            num: "01".to_string(),
            name: "test".to_string(),
            kind: ScriptKind::Llama,
            port: "8092".to_string(),
            path: sp.clone(),
            running: false,
            loading: false,
            model_files: Vec::new(),
            strata_config: None,
            strata_model: None,
        };
        let issue = PathIssue {
            file: "01-test.bat".to_string(),
            script_path: sp.clone(),
            path: old_exe.to_string(),
            engine: "llama.cpp".to_string(),
            fix_to: r"E:\new\llama".to_string(),
        };
        let fixed = fix_script_paths(&s, &[issue]).unwrap();
        assert_eq!(fixed, 1);
        let content = std::fs::read_to_string(&sp).unwrap();
        assert!(
            content.contains(r"E:\new\llama\llama-server.exe"),
            "替换路径应保留 llama-server.exe 后缀: {}",
            content
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_now_stamp_and_cutoff_day_valid_ymd() {
        let stamp = metrics::now_stamp();
        assert!(stamp.len() >= 19, "时间戳格式应为 YYYY-MM-DD HH:MM:SS: {}", stamp);
        assert_eq!(&stamp[4..5], "-");
        assert_eq!(&stamp[7..8], "-");
        let cutoff = metrics::cutoff_day(7);
        assert_eq!(cutoff.len(), 10, "cutoff_day 应为 YYYY-MM-DD: {}", cutoff);
        assert_eq!(&cutoff[4..5], "-");
        assert_eq!(&cutoff[7..8], "-");
        assert!(cutoff[..] <= stamp[..10]);
    }

    #[test]
    fn test_strata_v0224_params_roundtrip_and_toggle_off() {
        let script = "@echo off\r\nREM %STRATA% launch --turbo --fast-kernels\r\n\"%STRATA%\" launch --model inkling-sq20 --context 64k --kv fp8 --parallel 32 --draft on --draft-vocab cjk --mtp on --split-engine auto --turbo-max --fast-kernels --deterministic --set STRATA_INK_KV_PREALLOC=1 --set kv-offload=off --tune-allow-small\r\n";
        let parsed = StrataTuneParams::from_content(script);
        assert_eq!(parsed.context, "64k");
        assert_eq!(parsed.kv, "fp8");
        assert_eq!(parsed.parallel, "32");
        assert_eq!(parsed.draft, "on");
        assert_eq!(parsed.draft_vocab, "cjk");
        assert_eq!(parsed.mtp, "on");
        assert_eq!(parsed.split_engine, "auto");
        assert_eq!(parsed.turbo, "turbo-max");
        assert!(parsed.fast_kernels);
        assert!(parsed.deterministic);
        assert!(parsed.kv_prealloc);
        assert_eq!(parsed.kv_offload, "off");
        assert!(parsed.tune_allow_small);

        // 切换为 --turbo、关闭多个开关并清空 --parallel / --kv-offload
        let mut next = parsed.clone();
        next.kv = "k8v8".to_string();
        next.parallel.clear();
        next.drafting = "dfly".to_string();
        next.turbo = "turbo".to_string();
        next.fast_kernels = false;
        next.deterministic = false;
        next.kv_prealloc = false;
        next.kv_offload.clear();
        next.tune_allow_small = false;

        let updated = apply_strata_tune(script, &next);
        // 注释行原样不动
        assert!(updated.contains("REM %STRATA% launch --turbo --fast-kernels\r\n"));
        let reparsed = StrataTuneParams::from_content(&updated);
        assert_eq!(reparsed, next);
        assert!(!updated.lines().nth(2).unwrap().contains("--turbo-max"));
        assert!(!updated.lines().nth(2).unwrap().contains("--fast-kernels"));
        assert!(!updated.lines().nth(2).unwrap().contains("--parallel"));
        assert!(!updated.lines().nth(2).unwrap().contains("STRATA_INK_KV_PREALLOC"));
        assert!(!updated.lines().nth(2).unwrap().contains("kv-offload"));
    }

    #[test]
    fn test_build_strata_direct_args_v0224() {
        let mut m = crate::model_store::LlamaModel {
            name: "Inkling Mini".to_string(),
            path: "/models/inkling.gguf".to_string(),
            ..Default::default()
        };
        m.params.ctx = "128k".to_string();
        m.params.kv = "fp8".to_string();
        m.params.parallel = "32".to_string();
        m.params.vision = "gpu".to_string();
        m.params.drafting = "dflash2".to_string();
        m.params.draft = "on".to_string();
        m.params.draft_vocab = "cjk".to_string();
        m.params.mtp = "off".to_string();
        m.params.split_engine = "on".to_string();
        m.params.turbo = "turbo".to_string();
        m.params.fast_kernels = true;
        m.params.deterministic = true;
        m.params.kv_prealloc = true;
        m.params.kv_offload = "auto".to_string();
        m.params.tune_allow_small = true;
        m.params.extra = "--set prefill=65536".to_string();

        let args = launch::build_strata_direct_args(&m, "8095", true);
        let joined = args.join(" ");
        assert!(joined.contains("--model-path /models/inkling.gguf"));
        assert!(joined.contains("--kv fp8"));
        assert!(joined.contains("--parallel 32"));
        assert!(joined.contains("--vision gpu"));
        assert!(joined.contains("--drafting dflash2"));
        assert!(joined.contains("--draft on"));
        assert!(joined.contains("--draft-vocab cjk"));
        assert!(joined.contains("--mtp off"));
        assert!(joined.contains("--split-engine on"));
        assert!(joined.contains("--turbo"));
        assert!(!joined.contains("--turbo-max"));
        assert!(joined.contains("--fast-kernels"));
        assert!(joined.contains("--deterministic"));
        assert!(joined.contains("--set STRATA_INK_KV_PREALLOC=1"));
        assert!(joined.contains("--set kv-offload=auto"));
        assert!(joined.contains("--tune-allow-small"));
        assert!(joined.contains("--set prefill=65536"));
        assert!(joined.contains("--access lan"));

        // 默认留空的 kv 与 parallel 不强行写死，交由引擎自动选择
        let m_def = crate::model_store::LlamaModel {
            name: "Default".to_string(),
            path: "/models/a.gguf".to_string(),
            ..Default::default()
        };
        let def_args = launch::build_strata_direct_args(&m_def, "8096", false);
        assert!(!def_args.iter().any(|a| a == "--kv"));
        assert!(!def_args.iter().any(|a| a == "--parallel"));
    }

}

// ============ 脚本类别识别（无 @kind 时的启发式兜底）============

#[test]
fn test_detect_kind_from_content() {
    // Strata 官方 run bat 的真实形态：参数逐个加引号
    let strata_bat = concat!(
        "@echo off\r\n",
        "title Strata inkling-2-mini\r\n",
        "cd /d \"C:\\Users\\HERMIT\\AppData\\Local\\Strata\\components\\control\\0.1.74.4\"\r\n",
        "\"C:\\py\\python.exe\" \"C:\\app\\serve\\server.py\" \"--engine\" \"strata\" \"--config\" \"inkling.json\" \"--port\" \"8080\" \"--open\"\r\n",
    );
    assert_eq!(
        detect_kind_from_content(strata_bat),
        Some(ScriptKind::Strata),
        "带引号分开写的 --engine strata 也要认出来"
    );
    // 环境变量特征
    assert_eq!(
        detect_kind_from_content("set STRATA_INK_KV_PREALLOC=1\r\nfoo.exe"),
        Some(ScriptKind::Strata)
    );
    // llama.cpp
    assert_eq!(
        detect_kind_from_content("llama-server.exe -m model.gguf -c 8192"),
        Some(ScriptKind::Llama)
    );
    // ComfyUI
    assert_eq!(
        detect_kind_from_content("python main.py --port 8292 rem ComfyUI"),
        Some(ScriptKind::Sd)
    );
    // diffusers
    assert_eq!(
        detect_kind_from_content("python -m diffusers.scripts"),
        Some(ScriptKind::Diffusers)
    );
    // 无特征：返回 None，让调用方按目录/默认值兜底
    assert_eq!(detect_kind_from_content("@echo off\r\necho hello"), None);
    assert_eq!(detect_kind_from_content(""), None);
}

#[test]
fn test_detect_kind_from_path() {
    use std::path::Path;
    assert_eq!(
        detect_kind_from_path(Path::new(
            r"C:\Users\HERMIT\AppData\Local\Strata\install\run-inkling.bat"
        )),
        Some(ScriptKind::Strata)
    );
    assert_eq!(
        detect_kind_from_path(Path::new(r"D:\ComfyUI_windows_portable\x.bat")),
        Some(ScriptKind::Sd)
    );
    assert_eq!(
        detect_kind_from_path(Path::new(r"D:\models\x.bat")),
        None,
        "无特征的路径不能乱猜"
    );
}

#[test]
fn test_detect_kind_from_dir() {
    use std::path::Path;
    let root = Path::new("/data/scripts");
    assert_eq!(
        detect_kind_from_dir(root, Path::new("/data/scripts/strata/01-a.bat")),
        Some(ScriptKind::Strata)
    );
    assert_eq!(
        detect_kind_from_dir(root, Path::new("/data/scripts/llama/02-b.bat")),
        Some(ScriptKind::Llama)
    );
    assert_eq!(
        detect_kind_from_dir(root, Path::new("/data/scripts/comfyui/03-c.bat")),
        Some(ScriptKind::Sd)
    );
    // kind_dir(Diffusers) = "sd"，所以 sd/ 子目录归 Diffusers（comfyui/ 才是 Sd）
    assert_eq!(
        detect_kind_from_dir(root, Path::new("/data/scripts/sd/04-d.bat")),
        Some(ScriptKind::Diffusers)
    );
    // 根目录平铺：无目录信号
    assert_eq!(
        detect_kind_from_dir(root, Path::new("/data/scripts/05-e.bat")),
        None
    );
}

#[test]
fn test_move_script_kind_in() {
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let td = std::env::temp_dir().join(format!(
        "ai-launcher-move-kind-{}-{}",
        std::process::id(),
        tag
    ));
    let _ = std::fs::remove_dir_all(&td);
    let llama_dir = td.join("llama");
    std::fs::create_dir_all(&llama_dir).unwrap();
    let src = llama_dir.join("05-run-x.bat");
    std::fs::write(&src, "@echo off\r\nrem @kind llama\r\nfoo.exe\r\n").unwrap();

    // 挪进 strata 并写 @kind
    let dst = move_script_kind_in(&td, &src, ScriptKind::Strata).unwrap();
    assert_eq!(dst.parent(), Some(td.join("strata").as_path()));
    assert!(!src.exists(), "原文件应已移动");
    let content = std::fs::read_to_string(&dst).unwrap();
    assert!(
        content.contains("rem @kind strata"),
        "@kind 应写进脚本：{}",
        content
    );
    assert!(content.contains("@echo off"), "原有内容不能动：{}", content);

    // 同名冲突：自动改名避让（再造一个同名的 05-run-x.bat）
    let src2 = llama_dir.join("05-run-x.bat");
    std::fs::write(&src2, "@echo off\r\n").unwrap();
    let dst2 = move_script_kind_in(&td, &src2, ScriptKind::Strata).unwrap();
    assert!(dst2.exists());
    assert_ne!(
        dst2,
        td.join("strata").join("05-run-x.bat"),
        "同名目标要避让"
    );

    // scripts/ 树外的路径：只写元数据，不动文件
    let outside_dir = std::env::temp_dir().join(format!("ai-launcher-outside-{}", tag));
    let _ = std::fs::remove_dir_all(&outside_dir);
    std::fs::create_dir_all(&outside_dir).unwrap();
    let outside = outside_dir.join("external.bat");
    std::fs::write(&outside, "@echo off\r\n").unwrap();
    let dst3 = move_script_kind_in(&td, &outside, ScriptKind::Llama).unwrap();
    assert_eq!(dst3, outside, "树外脚本不该被移动");
    assert!(outside.exists());
    assert!(std::fs::read_to_string(&outside)
        .unwrap()
        .contains("@kind llama"));

    let _ = std::fs::remove_dir_all(&td);
    let _ = std::fs::remove_dir_all(&outside_dir);
}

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
    let out = super::launch::rewrite_port_text(bat, "8080", "8091");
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



// ============ 分类元数据 / 导入脚本的边界情况 ============

#[test]
fn test_kind_meta_token_roundtrip() {
    for k in [
        ScriptKind::Llama,
        ScriptKind::Strata,
        ScriptKind::Sd,
        ScriptKind::Diffusers,
    ] {
        assert_eq!(
            ScriptKind::from_str(k.meta_token()),
            k,
            "meta_token({:?}) 必须能被 from_str 读回来",
            k
        );
    }
    // Diffusers 的目录叫 sd，但 `@kind sd` 历来指 ComfyUI —— 元数据不能用目录名
    assert_eq!(ScriptKind::Diffusers.meta_token(), "diffusers");
    assert_eq!(ScriptKind::Sd.meta_token(), "sd");
    assert_eq!(ScriptKind::from_str("sd"), ScriptKind::Sd, "历史语义不能变");
}

#[test]
fn test_move_script_kind_diffusers_stays_diffusers() {
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let td = std::env::temp_dir().join(format!("ai-launcher-kind-rt-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&td);
    let llama = td.join("llama");
    std::fs::create_dir_all(&llama).unwrap();
    let src = llama.join("07-a.bat");
    std::fs::write(&src, "@echo off\r\necho hi\r\n").unwrap();

    let dst = move_script_kind_in(&td, &src, ScriptKind::Diffusers).unwrap();
    assert_eq!(dst.parent(), Some(td.join("sd").as_path()));
    let content = std::fs::read_to_string(&dst).unwrap();
    assert!(content.contains("rem @kind diffusers"), "{content}");
    // 回读：@kind diffusers → Diffusers（不会被 sd 目录名带偏，也不会变回 ComfyUI）
    assert_eq!(
        parse_meta(&content, "@kind").as_deref().map(ScriptKind::from_str),
        Some(ScriptKind::Diffusers)
    );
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
    let out = super::launch::strip_open_flag(bat);
    assert!(out.contains("rem --open 注释里不要动"), "注释不能动：{out}");
    assert!(!out.contains("--port\" \"8080\" \"--open\""), "{out}");
    assert!(out.contains("\"--port\" \"8080\""), "其它参数要保留：{out}");
    assert!(out.contains("\r\n"), "CRLF 不能被打断");
    // 不写引号的 --open 也要去掉
    let out2 = super::launch::strip_open_flag("python server.py --port 8080 --open --x 1\n");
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
fn test_non_utf8_script_readable_but_not_rewritable() {
    // 老 ANSI/GBK 脚本：能扫描/启动（有损读），但不能被静默改写成 UTF-8（会把中文变 �）
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let td = std::env::temp_dir().join(format!("ai-launcher-gbk-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&td);
    if std::fs::create_dir_all(&td).is_err() {
        return;
    }
    let f = td.join("01-gbk.bat");
    // 合法 ASCII 命令 + 非 UTF-8 字节（0xD6 0xD0 是 GBK「中」的前半）
    std::fs::write(
        &f,
        b"@echo off\r\nrem \xd6\xd0\xce\xc4\r\npython server.py --port 8080\r\n",
    )
    .unwrap();

    let s = ModelScript {
        num: "01".to_string(),
        name: "gbk".to_string(),
        kind: ScriptKind::Strata,
        port: "8080".to_string(),
        path: f.clone(),
        running: false,
        loading: false,
        model_files: Vec::new(),
        strata_config: None,
        strata_model: None,
    };
    assert!(!s.read_content().is_empty(), "有损读不能丢正文");
    assert!(s.read_content().contains("server.py"));
    assert!(read_meta(&f, "@kind").is_none());
    assert!(s.write_content("@echo off\r\n").is_err(), "非 UTF-8 不能改写");
    assert!(set_meta(&f, "@kind", "strata").is_err());
    // 文件内容不能被我们改掉
    let after = std::fs::read(&f).unwrap();
    assert_eq!(after, b"@echo off\r\nrem \xd6\xd0\xce\xc4\r\npython server.py --port 8080\r\n");
    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_non_utf8_script_port_override_copy() {
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let td = std::env::temp_dir().join(format!("ai-launcher-gbk-lan-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&td);
    if std::fs::create_dir_all(&td).is_err() {
        return;
    }
    let src = td.join("02-gbk-lan.bat");
    // 含 GBK 中文注释与 GBK 中文模型路径（\xc4\xa3\xd0\xcd = GBK "模型"）
    let gbk_path = b"D:\\\xc4\xa3\xd0\xcd\\qwen.gguf";
    let raw_bytes = b"@echo off\r\nrem \xd6\xd0\xce\xc4\xd7\xa2\xca\xcd\r\nset \"MODEL=D:\\\xc4\xa3\xd0\xcd\\qwen.gguf\"\r\n\"py.exe\" \"serve\\server.py\" \"--engine\" \"strata\" \"--port\" \"8080\" \"--open\"\r\n";
    std::fs::write(&src, raw_bytes).unwrap();

    let s = ModelScript {
        num: "02".to_string(),
        name: "gbk-lan".to_string(),
        kind: ScriptKind::Strata,
        port: "8080".to_string(),
        path: src.clone(),
        running: false,
        loading: false,
        model_files: Vec::new(),
        strata_config: None,
        strata_model: None,
    };

    let copy_path = super::launch::make_port_override_script_in(&td.join(".lan"), &s, "9090", "--api-key secret", true)
        .expect("非 UTF-8 脚本生成 .lan 启动副本不应失败");
    let copy_bytes = std::fs::read(&copy_path).unwrap();
    assert!(
        copy_bytes.windows(gbk_path.len()).any(|w| w == gbk_path),
        "GBK 中文模型路径字节必须原样保留，不得被替换为 U+FFFD"
    );
    let copy_text = String::from_utf8_lossy(&copy_bytes);
    assert!(copy_text.contains("9090"));
    assert!(!copy_text.contains("\"--open\""));
    assert!(copy_text.contains("--api-key secret"));
    assert_eq!(std::fs::read(&src).unwrap(), raw_bytes);

    let _ = std::fs::remove_file(&copy_path);
    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_remove_kv_flag_preserves_continuation_and_handles_quotes() {
    // 无值开关后紧跟续行符 ^ / \ 或下一个参数时，不能吞掉续行符或下一个参数
    let bat = "@echo off\r\nREM -fa on\r\nllama-server.exe -fa ^\r\n  -ngl 99\r\n";
    let out = super::tune::remove_kv_flag_non_comment(bat, "-fa");
    assert!(out.contains("REM -fa on\r\n"), "注释行不能被改动: {out}");
    assert!(
        out.contains("llama-server.exe ^\r\n"),
        "续行符 ^ 不能被吞掉: {out}"
    );
    assert!(out.contains("-ngl 99"), "后续参数不能丢失: {out}");

    let sh = "llama-server -fa --ngl 99 --cache-ram -1 \\\n  --api-key \"hello world\" --x='a b'\n";
    let out1 = super::tune::remove_kv_flag_non_comment(sh, "-fa");
    assert!(!out1.contains("-fa"), "应移除裸 -fa: {out1}");
    assert!(out1.contains("--ngl 99"), "不能吞掉紧邻的 --ngl: {out1}");

    let out2 = super::tune::remove_kv_flag_non_comment(&out1, "--cache-ram");
    assert!(!out2.contains("--cache-ram"), "应移除 --cache-ram: {out2}");
    assert!(!out2.contains("-1"), "应一并移除负数值 -1: {out2}");
    assert!(out2.contains("\\\n"), "行尾反斜杠续行符不能被吞掉: {out2}");

    let out3 = super::tune::remove_kv_flag_non_comment(&out2, "--api-key");
    assert!(
        !out3.contains("hello") && !out3.contains("world"),
        "带空格的双引号值应完整移除: {out3}"
    );
    let out4 = super::tune::remove_kv_flag_non_comment(&out3, "--x");
    assert!(
        !out4.contains("--x") && !out4.contains("a b"),
        "带空格的单引号值应完整移除: {out4}"
    );
}

#[test]
fn test_chunked_body_complete() {
    assert!(super::metrics::chunked_body_complete(b"0\r\n\r\n"));
    assert!(super::metrics::chunked_body_complete(
        b"5\r\nhello\r\n0\r\n\r\n"
    ));
    assert!(!super::metrics::chunked_body_complete(b"5\r\nhello\r\n"));
    assert!(!super::metrics::chunked_body_complete(b""));
}

#[test]
fn test_match_model_in_procs_empty_and_strata() {
    let llama_m = crate::model_store::LlamaModel {
        name: "Qwen".to_string(),
        path: "/models/qwen-q4.gguf".to_string(),
        engine: "llama".to_string(),
        ..Default::default()
    };
    // 冷启动进程快照为空时不得误判为运行中
    assert!(!super::process::match_model_in_procs(&llama_m, 100, "", true));
    assert!(super::process::match_model_in_procs(
        &llama_m,
        100,
        "100|llama-server|llama-server -m /models/qwen-q4.gguf --port 8092\n",
        false
    ));
    assert!(!super::process::match_model_in_procs(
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
    assert!(super::process::match_model_in_procs(
        &strata_m,
        200,
        strata_procs,
        true
    ));
    assert!(!super::process::match_model_in_procs(
        &strata_m,
        200,
        strata_procs,
        false
    ));
    // 端口被无关进程占用时返回 false
    assert!(!super::process::match_model_in_procs(
        &strata_m,
        300,
        "300|node.exe|node.exe server.js\n",
        true
    ));
}

#[test]
fn test_inject_extra_args_preserves_crlf_and_trailing_newline() {
    let bat = "@echo off\r\npython main.py --port 8292\r\n";
    let out = super::comfy::inject_extra_args(bat, "--lowvram");
    assert_eq!(out, "@echo off\r\npython main.py --port 8292 --lowvram\r\n");

    let sh = "#!/bin/bash\npython main.py --port 8292\n";
    let out_sh = super::comfy::inject_extra_args(sh, "--lowvram");
    assert_eq!(out_sh, "#!/bin/bash\npython main.py --port 8292 --lowvram\n");
}

#[test]
fn test_parse_lsof_pcn() {
    let sample = "\
p1234
cllama-server
n127.0.0.1:8092
n[::1]:8092
p5678
cPython
n*:8188
";
    let entries = super::process::parse_lsof_pcn(sample);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0], ("8092".to_string(), 1234, "llama-server".to_string()));
    assert_eq!(entries[1], ("8092".to_string(), 1234, "llama-server".to_string()));
    assert_eq!(entries[2], ("8188".to_string(), 5678, "Python".to_string()));
}

#[test]
fn test_parse_extra_args_single_and_double_quotes() {
    let args = parse_extra_args(
        r#"--chat-template-kwargs '{"enable_thinking": false}' --reasoning-budget-message "Stop and answer now" --temp 0.6"#,
    );
    assert_eq!(
        args,
        vec![
            "--chat-template-kwargs",
            r#"{"enable_thinking": false}"#,
            "--reasoning-budget-message",
            "Stop and answer now",
            "--temp",
            "0.6",
        ]
    );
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
    assert!(joined.contains("--set lazy-load=1"), "{joined}");
    assert!(joined.contains("--set idle-unload=60"), "{joined}");
    assert!(joined.contains("--set kv-resident=32768"), "{joined}");

    // no_api_key 优先于 api_key
    m.params.no_api_key = true;
    let args2 = launch::build_strata_direct_args(&m, "8192", false);
    let joined2 = args2.join(" ");
    assert!(joined2.contains("--no-api-key"), "{joined2}");
    assert!(!joined2.contains("--api-key sk-custom-123"), "{joined2}");

    // 脚本回写往返
    let script = "@echo off\r\n\"%STRATA%\" launch --model qwen4 --context 128k\r\n";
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
    let reparsed = StrataTuneParams::from_content(&written);
    assert_eq!(reparsed, sp);
}

#[test]
fn test_collect_descendant_pids_and_unix_ps_stat() {
    let ps = "\
  100   1
  200 100
  300 200
  400 100
  500   1
  600 500
";
    let mut kids = super::process::collect_descendant_pids(100, ps);
    kids.sort();
    assert_eq!(kids, vec![200, 300, 400]);
    assert!(super::process::collect_descendant_pids(999, ps).is_empty());

    assert!(super::process::parse_unix_ps_stat_alive("S+"));
    assert!(super::process::parse_unix_ps_stat_alive("  R  "));
    assert!(!super::process::parse_unix_ps_stat_alive("Z+"));
    assert!(!super::process::parse_unix_ps_stat_alive("X"));
    assert!(!super::process::parse_unix_ps_stat_alive(""));
}

#[test]
fn test_strata_json_config_vision_and_gpu_roundtrip() {
    let Some(td) = unit_tests::test_tmp_dir("strata_json_cfg") else {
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
    assert!(cmd.contains(r#""D:\My Models\qwen.gguf""#));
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
fn test_win11_imported_bat_var_expansion_and_model_fallback() {
    let Some(td) = unit_tests::test_tmp_dir("win11_bat") else {
        eprintln!("skip: 临时目录不可用");
        return;
    };
    let cfg = td.join("strata-iq3_xxs.json");
    std::fs::write(
        &cfg,
        r#"{
  "args": ["--max-context", "131072"],
  "model_name": "qwen3.8-flash-next-iq3_xxs",
  "port": 8080
}"#,
    )
    .unwrap();

    // 1. Strata run-*.bat 通过 set 变量 + %~dp0 指定 --config，且无 --model
    let strata_bat = concat!(
        "@echo off\r\n",
        "set \"CFG=%~dp0strata-iq3_xxs.json\"\r\n",
        "\"C:\\py\\python.exe\" \"serve\\server.py\" --engine strata --config \"%CFG%\" --port 8080\r\n",
    );
    let resolved_cfg = strata_run_config_path(strata_bat, &td).expect("应展开 %CFG% 与 %~dp0 找到 JSON");
    assert_eq!(resolved_cfg, cfg);
    assert_eq!(
        strata_model_from_config(&resolved_cfg).as_deref(),
        Some("qwen3.8-flash-next-iq3_xxs")
    );

    // 2. 自引用变量（如 set PATH=%PATH%;...）不得触发死循环
    let self_ref = "set \"CFG=%CFG%\\sub\"\r\npython server.py --config \"%CFG%\"\r\n";
    assert!(strata_run_config_path(self_ref, &td).is_none());

    // 3. 外部导入的 llama.cpp .bat 无 set MODEL=，直接用 -m 传路径且通过 %BIN% 启动
    let llama_bat = concat!(
        "@echo off\r\n",
        "set \"BIN=D:\\llama\\llama-server.exe\"\r\n",
        "set \"MDIR=%~dp0models\"\r\n",
        "\"%BIN%\" -m \"%MDIR%\\qwen.gguf\" --port 8092\r\n",
    );
    let model_path = extract_model_path_in(llama_bat, Some(&td)).expect("应从 -m 提取模型路径");
    assert!(
        model_path.ends_with("models\\qwen.gguf") || model_path.ends_with("models/qwen.gguf"),
        "应展开 %MDIR% 与 %~dp0：{model_path}"
    );
    // 通过 %BIN% 调用时，apply_tune 也应正确追加 --mmproj 与参数
    let mut tp = TuneParams::from_content(llama_bat);
    tp.vision = "on".to_string();
    tp.mmproj = r"D:\Vision\mmproj.gguf".to_string();
    let updated = apply_tune(llama_bat, &tp);
    assert!(updated.contains(r"--mmproj D:\Vision\mmproj.gguf"), "{updated}");

    // 4. `strata launch` 脚本识别为 ScriptKind::Strata
    assert_eq!(
        detect_kind_from_content("@echo off\r\nstrata launch --model-path D:\\m.gguf\r\n"),
        Some(ScriptKind::Strata)
    );

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_absolutize_imported_script_paths_and_convert_strata() {
    let Some(td) = unit_tests::test_tmp_dir("abs_import") else {
        eprintln!("skip: 临时目录不可用");
        return;
    };
    let cfg = td.join("strata-iq3.json");
    std::fs::write(
        &cfg,
        r#"{"args":["--max-context","65536"],"model_name":"qwen-iq3","port":8088}"#,
    )
    .unwrap();
    let gguf = td.join("model.gguf");
    std::fs::write(&gguf, b"GGUF").unwrap();
    let mmproj = td.join("mmproj.gguf");
    std::fs::write(&mmproj, b"GGUF").unwrap();

    // 1. 相对路径 --config / -m / --mmproj 在导入时转为绝对路径
    let bat = "@echo off\r\npython serve\\server.py --engine strata --config \"strata-iq3.json\" --port 8088\r\n";
    let abs_bat = absolutize_imported_script_paths(bat, &td);
    assert!(
        abs_bat.contains(&td.file_name().unwrap().to_string_lossy().to_string()),
        "相对 --config 应展开为绝对路径：{abs_bat}"
    );
    let llama_bat = "@echo off\r\nset \"MODEL=%~dp0model.gguf\"\r\nllama-server.exe -m \"%~dp0model.gguf\" --mmproj \"mmproj.gguf\"\r\n";
    let abs_llama = absolutize_imported_script_paths(llama_bat, &td);
    assert!(!abs_llama.contains("%~dp0"), "导入后应消除 %~dp0：{abs_llama}");
    assert!(abs_llama.contains("model.gguf") && abs_llama.contains("mmproj.gguf"));

    // 2. 无 --config 的 Strata 脚本原地转换为运行配置包装脚本并保留 @num / @name / @note
    let sp = td.join("05-old-strata.bat");
    std::fs::write(
        &sp,
        "@echo off\r\nrem @num 05\r\nrem @name 我的Strata\r\nrem @note 保留备注\r\nstrata launch --model foo\r\n",
    )
    .unwrap();
    let sc = ModelScript {
        num: "05".into(),
        name: "我的Strata".into(),
        kind: ScriptKind::Strata,
        port: "8192".into(),
        path: sp.clone(),
        running: false,
        loading: false,
        model_files: Vec::new(),
        strata_config: None,
        strata_model: None,
    };
    let linked = convert_script_to_strata_config(&sc, &cfg, "").expect("原地关联应成功");
    assert!(linked.ends_with("strata-iq3.json"));
    let new_body = std::fs::read_to_string(&sp).unwrap();
    assert!(new_body.contains("rem @num 05"));
    assert!(new_body.contains("rem @name 我的Strata"));
    assert!(new_body.contains("rem @note 保留备注"));
    assert!(new_body.contains("--config"));
    assert!(strata_run_config_path(&new_body, &td).is_some());

    // 3. cd /d "%~dp0"、cd "$(dirname "$0")" 与行首相对二进制路径自动绝对化
    let bin_exe = td.join("llama-server.exe");
    std::fs::write(&bin_exe, b"MZ").unwrap();
    let cd_bat = "@echo off\r\ncd /d \"%~dp0\"\r\n.\\llama-server.exe -m model.gguf --port 8092\r\n";
    let abs_cd = absolutize_imported_script_paths(cd_bat, &td);
    assert!(!abs_cd.contains("%~dp0"), "cd /d %~dp0 应展开：{abs_cd}");
    assert!(!abs_cd.contains(".\\llama-server.exe"), "相对二进制应绝对化：{abs_cd}");
    assert!(abs_cd.contains("llama-server.exe"));
    let cd_sh = "#!/bin/bash\ncd \"$(dirname \"$0\")\"\n./llama-server.exe -m model.gguf\n";
    let abs_sh = absolutize_imported_script_paths(cd_sh, &td);
    assert!(!abs_sh.contains("dirname"), "dirname $0 应展开：{abs_sh}");
    assert!(!abs_sh.contains("./llama-server.exe"), "相对二进制应绝对化：{abs_sh}");

    let _ = std::fs::remove_dir_all(&td);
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
        strata_config: cfg.map(str::to_string),
        strata_model: model.map(str::to_string),
    };

    let s1 = mk_strata("01", Some(r"D:\Strata\strata-qwen.json"), None);
    let s2 = mk_strata("02", Some(r"D:\Strata\strata-inkling.json"), None);
    let s3 = mk_strata("03", None, Some("qwen3.5-35b"));
    let s4 = mk_strata("04", None, None);

    // 场景 1：外部未导入脚本使用 strata-external.json 在同端口 8080 启动
    let ext_procs = "500|python.exe|\"C:\\py\\python.exe\" \"serve\\server.py\" --engine strata --config \"E:\\Other\\strata-external.json\" --port 8080\n";
    assert!(!super::process::port_matches_script(&s1, 500, ext_procs, false));
    assert!(!super::process::port_matches_script(&s2, 500, ext_procs, false));
    assert!(!super::process::port_matches_script(&s3, 500, ext_procs, false));
    assert!(!super::process::port_matches_script(&s4, 500, ext_procs, false));
    // 即便 s1 曾残留过旧的 owned 标记，--config 明确不同也不能串台
    assert!(!super::process::port_matches_script(&s1, 500, ext_procs, true));

    // 场景 2：真正运行 s2 的 strata-inkling.json -> 只命中 s2，不误点亮 s1/s3/s4
    let s2_procs = "501|python.exe|\"C:\\py\\python.exe\" \"serve\\server.py\" --engine strata --config \"D:\\Strata\\strata-inkling.json\" --port 8080\n";
    assert!(!super::process::port_matches_script(&s1, 501, s2_procs, false));
    assert!(super::process::port_matches_script(&s2, 501, s2_procs, false));
    assert!(!super::process::port_matches_script(&s3, 501, s2_procs, false));
    assert!(!super::process::port_matches_script(&s4, 501, s2_procs, false));

    // 场景 3：无 --config 的 s3（--model qwen3.5-35b），进程树中有对应模型 -> 命中 s3
    let s3_procs = concat!(
        "600|python.exe|python.exe -m serve.server --engine strata --port 8080\n",
        "601|strata.exe|strata.exe --native E:\\models\\qwen3.5-35b.gguf\n",
    );
    assert!(!super::process::port_matches_script(&s1, 600, s3_procs, false));
    assert!(super::process::port_matches_script(&s3, 600, s3_procs, false));
    assert!(!super::process::port_matches_script(&s4, 600, s3_procs, false));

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
        strata_config: None,
        strata_model: None,
    };
    assert!(!super::process::port_matches_script(
        &llama_s,
        700,
        "700|llama-server.exe|llama-server.exe -m D:\\other-model.gguf --port 8092\n",
        false
    ));
    assert!(super::process::port_matches_script(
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
    let occ = super::process::external_port_info_from_pid(801, ext_procs).unwrap();
    assert_eq!(occ.pid, 801);
    assert_eq!(occ.name, "python.exe");
    assert_eq!(
        occ.strata_config,
        Some(PathBuf::from(r"E:\Strata\strata-iq3_xxs.json"))
    );

    let occ2 = super::process::external_port_info_from_pid(802, ext_procs).unwrap();
    assert_eq!(occ2.name, "nginx.exe");
    assert_eq!(occ2.strata_config, None);

    // 进程快照尚未包含该 PID 时仍返回 PID（name 为空）
    let occ3 = super::process::external_port_info_from_pid(999, ext_procs).unwrap();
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
    assert!(!super::process::match_model_in_procs(
        &strata_m,
        999,
        ext_procs,
        false
    ));
    assert!(super::process::match_model_in_procs(
        &strata_m,
        999,
        ext_procs,
        true
    ));
    // 非 Strata 进程行即使含模型文件名也不得误判为 Strata 运行中
    let unrelated = "803|notepad.exe|notepad.exe inkling.strata\n801|python.exe|python.exe -m serve.server --engine strata --port 8080\n";
    assert!(!super::process::match_model_in_procs(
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
    let Some(td) = unit_tests::test_tmp_dir("strata_vision_auto") else {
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
fn test_qwen4_strata_config_vision_drafting_and_extra_roundtrip() {
    let Some(td) = unit_tests::test_tmp_dir("qwen4_strata_cfg") else {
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
    assert_eq!(v3["effort"], "medium");
    assert_eq!(v3["qwen4_mtp_mode"], "on");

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
    let Some(td) = unit_tests::test_tmp_dir("gguf_moe") else {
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

    let Some(td) = unit_tests::test_tmp_dir("gguf_ext") else {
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

    let Some(td) = unit_tests::test_tmp_dir("qwen4_comp") else {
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
fn test_parse_quick_chat_json_ok_and_error() {
    let ok_body = r#"{"choices":[{"message":{"content":"你好！","reasoning_content":"先打招呼"}}],"usage":{"completion_tokens":12},"timings":{"predicted_per_second":84.5}}"#;
    let rep = parse_quick_chat_json(ok_body, 320).unwrap();
    assert_eq!(rep.content, "你好！");
    assert_eq!(rep.reasoning, "先打招呼");
    assert_eq!(rep.elapsed_ms, 320);
    assert_eq!(rep.completion_tokens, 12);
    assert_eq!(rep.tps, Some(84.5));

    let err_body = r#"{"error":{"message":"model is still loading"}}"#;
    let err = parse_quick_chat_json(err_body, 50).unwrap_err();
    assert!(err.contains("model is still loading"));
}

#[test]
fn test_strata_0229_gsq_rco_config_and_mtp_rt_dir() {
    assert!(is_auxiliary_model_file(Path::new("trunk40-GSQ-RCO-IQ3_XXS.gguf")));
    assert!(!is_auxiliary_model_file(Path::new("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf")));

    let Some(td) = unit_tests::test_tmp_dir("strata_0229_gsq") else {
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
        !super::process::match_model_in_procs(&llama_m, 500, strata_proc, false),
        "非 llama-server 进程即使命令行包含同名 gguf 也不得把 llama 模型标为运行中"
    );

    // 2. strata_primary_model_file_from_config：优先选取 own_gguf_files.shard1 而非 --pack 目录
    let Some(td) = unit_tests::test_tmp_dir("v1337_strata_primary") else {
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

    let (wd, py, srv) = super::tune::resolve_strata_server_entry(
        &strata_root.display().to_string(),
        "",
    );
    assert_eq!(wd, strata_root.join("control").display().to_string());
    assert_eq!(srv, server_py.display().to_string());
    assert_eq!(py, venv_py.display().to_string());

    let _ = std::fs::remove_dir_all(td);
}
