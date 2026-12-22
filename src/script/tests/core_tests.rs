//! 脚本核心识别、端口改写、元信息与命令行工具单元测试。

use super::super::*;
#[allow(unused_imports)]
use super::super::{launch, metrics, process, tune};
use super::test_tmp_dir;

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
        // .strata 文件无论 engine 字段如何均强制走 strata（llama-server 无法加载）
        let dot_strata = crate::model_store::LlamaModel {
            path: r"E:\Moden\models\Qwen4.strata".to_string(),
            engine: "llama".to_string(),
            arch: "".to_string(),
            ..Default::default()
        };
        assert_eq!(resolve_engine(&dot_strata), "strata");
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
            primary_model_path: None,
            strata_config: None,
            strata_model: None,
            strata_series: None,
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
        let before_unsafe_meta = txt.clone();
        assert!(set_meta(&bat, "@note", "safe & echo marker").is_err());
        assert_eq!(std::fs::read_to_string(&bat).unwrap(), before_unsafe_meta);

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
    fn test_list_comfy_workflows_trims_surrounding_whitespace() {
        let base = std::env::temp_dir().join(format!("ai-launcher-comfy-wf-{}", std::process::id()));
        let wf_dir = base.join("user").join("default").join("workflows");
        let _ = std::fs::remove_dir_all(&base);
        if std::fs::create_dir_all(&wf_dir).is_err() {
            return;
        }
        std::fs::write(wf_dir.join("01_demo.json"), "{}").unwrap();
        let padded = format!("  {}/  ", base.display());
        let list = list_comfy_workflows(&padded);
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].file, "01_demo.json");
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
            "--lowvram --port 8292 --listen 0.0.0.0 --use-pytorch-cross-attention --high-ram --custom foo --bar baz qux --fp8_e4m3fn-unet --cache-ram 16 --fast fp16_accumulation cublas_ops --async-offload 2",
        );
        assert_eq!(p.vram, "lowvram");
        assert_eq!(p.attention, "pytorch");
        assert_eq!(p.unet, "fp8_e4m3fn");
        assert!(p.cache.is_empty(), "无效 --high-ram 应被清理，带值 --cache-ram 16 应保留在 extra");
        assert!(!p.fast, "带子模式的 --fast 应保留在 extra");
        assert!(!p.async_offload, "带流数的 --async-offload 应保留在 extra");
        assert_eq!(
            p.extra,
            "--custom foo --bar baz qux --cache-ram 16 --fast fp16_accumulation cublas_ops --async-offload 2"
        );
        let args = p.to_args();
        assert!(args.contains("--lowvram"));
        assert!(args.contains("--use-pytorch-cross-attention"), "got: {args}");
        assert!(args.contains("--fp8_e4m3fn-unet"), "got: {args}");
        assert!(args.contains("--cache-ram 16"), "got: {args}");
        assert!(args.contains("--fast fp16_accumulation cublas_ops"), "got: {args}");
        assert!(args.contains("--async-offload 2"), "got: {args}");
        assert!(!args.contains("--high-ram"), "无效 --high-ram 不得再写出: {args}");
        assert!(!args.contains("8292"));
        assert!(!args.contains("0.0.0.0"));

        let p_sage = ComfyParams::from_args("--use-sage-attention");
        assert_eq!(p_sage.attention, "sage");
        assert_eq!(p_sage.to_args(), "--use-sage-attention");

        let p_quad = ComfyParams::from_args("--use-quad-cross-attention");
        assert_eq!(p_quad.attention, "quad");
        assert_eq!(p_quad.to_args(), "--use-quad-cross-attention");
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
llamacpp:requests_processing 2
llamacpp:requests_deferred 1
llamacpp:kv_cache_usage_ratio 0.425
llamacpp:kv_cache_tokens 3481
"#;
        let raw2 = super::parse_llama_metrics_text(body2).expect("应解析出 metrics");
        let st2 = super::runtime_stats_from_metrics("test-port-1", &raw2);
        assert_eq!(st2.prompt_speed, "500.0 t/s");
        assert_eq!(st2.eval_speed, "80.0 t/s");
        assert_eq!(st2.draft_accept, "80.0%");
        assert_eq!(st2.prompt_tps, Some(500.0));
        assert_eq!(st2.eval_tps, Some(80.0));
        assert_eq!(st2.prompt_tokens_total, Some(1500));
        assert_eq!(st2.predicted_tokens_total, Some(500));
        assert_eq!(st2.draft_offered, Some(100));
        assert_eq!(st2.draft_accepted, Some(80));
        assert_eq!(st2.requests_processing, Some(2));
        assert_eq!(st2.requests_deferred, Some(1));
        assert_eq!(st2.kv_cache_usage_ratio, Some(0.425));
        assert_eq!(st2.kv_cache_tokens, Some(3481));

        // /props 解析 n_ctx、total_slots 与 model_alias / model_path 兜底
        let props1 = r#"{"total_slots":4,"model_alias":"Qwen3-32B","default_generation_settings":{"n_ctx":131072}}"#;
        assert_eq!(
            super::parse_llama_props_json(props1),
            (Some(131072), Some(4), "Qwen3-32B".to_string())
        );
        let props2 = r#"{"total_slots":2,"n_ctx":65536,"model_path":"E:/models/Demo-Q4_K_M.gguf"}"#;
        assert_eq!(
            super::parse_llama_props_json(props2),
            (Some(65536), Some(2), "Demo-Q4_K_M.gguf".to_string())
        );

        // 日志缺失字段由 /metrics 补齐，日志已有字段保留不覆盖
        let mut combined = RuntimeStats {
            prompt_speed: "222.2 t/s".to_string(),
            ..Default::default()
        };
        combined.merge_fallback(&st2);
        assert_eq!(combined.prompt_speed, "222.2 t/s");
        assert_eq!(combined.eval_speed, "80.0 t/s");
        assert_eq!(combined.draft_accept, "80.0%");
        assert_eq!(combined.requests_processing, Some(2));
        assert_eq!(combined.requests_deferred, Some(1));
        assert_eq!(combined.kv_cache_usage_ratio, Some(0.425));
        assert_eq!(combined.kv_cache_tokens, Some(3481));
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
    fn test_parse_sse_chat_chunk_and_think_tag_splitter() {
        let c1 = super::parse_sse_chat_chunk(
            r#"data: {"choices":[{"delta":{"content":"你好","reasoning_content":"先想"}}],"timings":{"predicted_per_second":64.2},"usage":{"completion_tokens":12}}"#,
        );
        assert!(!c1.done);
        assert_eq!(c1.content, "你好");
        assert_eq!(c1.reasoning, "先想");
        assert_eq!(c1.completion_tokens, Some(12));
        assert_eq!(c1.tg_tps, Some(64.2));

        let c_done = super::parse_sse_chat_chunk("data: [DONE]");
        assert!(c_done.done);

        // ThinkTagSplitter：跨分片切分的 `<think>` 与 `</think>`
        let mut sp = super::ThinkTagSplitter::default();
        let (a, ra) = sp.push("前缀<thi");
        assert_eq!(a, "前缀");
        assert_eq!(ra, "");
        let (b, rb) = sp.push("nk>思考中</thi");
        assert_eq!(b, "");
        assert_eq!(rb, "思考中");
        let (c, rc) = sp.push("nk>正文结尾");
        assert_eq!(c, "正文结尾");
        assert_eq!(rc, "");
        let (d, rd) = sp.flush();
        assert_eq!((d.as_str(), rd.as_str()), ("", ""));

        // 未闭合 `<think>` 在 flush 时归入 reasoning
        let mut sp2 = super::ThinkTagSplitter::default();
        let (u1, ur1) = sp2.push("<think>半截思考");
        let (u2, ur2) = sp2.flush();
        assert_eq!(u1, "");
        assert_eq!(u2, "");
        assert_eq!(format!("{}{}", ur1, ur2), "半截思考");
    }

    #[test]
    fn test_thinking_effort_normalization_and_chat_payload() {
        assert_eq!(super::normalize_thinking_effort_for_engine("strata", ""), "");
        assert_eq!(super::normalize_thinking_effort_for_engine("strata", "none"), "off");
        assert_eq!(super::normalize_thinking_effort_for_engine("strata", "minimal"), "low");
        assert_eq!(super::normalize_thinking_effort_for_engine("strata", "medium"), "high");
        assert_eq!(super::normalize_thinking_effort_for_engine("strata", "MAX"), "xhigh");
        assert_eq!(super::normalize_thinking_effort_for_engine("llama", "minimal"), "minimal");
        assert_eq!(super::normalize_thinking_effort_for_engine("llama", "max"), "max");

        let msg = vec![serde_json::json!({"role": "user", "content": "hi"})];

        // 1. "" 跟随引擎默认：不注入 reasoning_effort / chat_template_kwargs
        let p_def = super::build_chat_completion_payload("llama", msg.clone(), 0.7, 1024, "");
        assert!(p_def.get("reasoning_effort").is_none());
        assert!(p_def.get("chat_template_kwargs").is_none());
        assert!(p_def.get("reasoning_budget").is_none());

        // 2. "off" 对 llama.cpp：reasoning_effort="none", enable_thinking=false, reasoning_budget=0
        let p_llama_off =
            super::build_chat_completion_payload("llama", msg.clone(), 0.7, 1024, "off");
        assert_eq!(p_llama_off["reasoning_effort"], "none");
        assert_eq!(p_llama_off["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(p_llama_off["reasoning_budget"], 0);

        // 3. "off" 对 Strata：reasoning_effort="off"、enable_thinking=false，且不带 llama 专属 reasoning_budget
        let p_strata_off =
            super::build_chat_completion_payload("strata", msg.clone(), 0.7, 1024, "off");
        assert_eq!(p_strata_off["reasoning_effort"], "off");
        assert_eq!(p_strata_off["enable_thinking"], false);
        assert_eq!(p_strata_off["chat_template_kwargs"]["enable_thinking"], false);
        assert!(p_strata_off.get("reasoning_budget").is_none());

        // 4. "high" 对 Strata / llama：写入对应档位与 enable_thinking=true
        let p_high = super::build_chat_completion_payload("strata", msg, 0.7, 1024, "high");
        assert_eq!(p_high["reasoning_effort"], "high");
        assert_eq!(p_high["enable_thinking"], true);
        assert_eq!(p_high["chat_template_kwargs"]["enable_thinking"], true);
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
            primary_model_path: None,
            strata_config: None,
            strata_model: None,
            strata_series: None,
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
        // Strata 生成的逐参数加引号 .bat
        let s4 = "\"strata.cmd\" \"launch\" \"--model\" \"Qwen4-35B-A3B\" \"--port\" \"8080\"\r\n";
        assert_eq!(strata_model_of(s4), "Qwen4-35B-A3B");
        let s5 = "\"strata.cmd\" \"launch\" \"--model=Qwen4-Lite\"\r\n";
        assert_eq!(strata_model_of(s5), "Qwen4-Lite");
    }

    #[test]
    fn test_extract_var_bat_case_insensitive() {
        let bat = "@echo off\r\nset \"port=8199\"\r\nSET \"model=D:\\models\\Qwen4-35B.gguf\"\r\n";
        assert_eq!(parse_port(bat).as_deref(), Some("8199"));
        assert_eq!(
            extract_model_path_in(bat, None).as_deref(),
            Some(r"D:\models\Qwen4-35B.gguf")
        );
        let files = extract_model_files(bat);
        assert_eq!(files, vec!["Qwen4-35B.gguf".to_string()]);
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
            primary_model_path: None,
            strata_config: None,
            strata_model: None,
            strata_series: None,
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

        // 多行续行脚本（^ / \）与带引号 --set "kv-offload=auto" 的解析与清理
        let multi = "@echo off\r\nstrata launch ^\r\n  --context ^\r\n  128k ^\r\n  --set \"kv-offload=auto\" ^\r\n  --set \"STRATA_INK_KV_PREALLOC=1\"\r\n";
        let mp = StrataTuneParams::from_content(multi);
        assert_eq!(mp.context, "128k");
        assert_eq!(mp.kv_offload, "auto");
        assert!(mp.kv_prealloc);
        let mut cleared = mp.clone();
        cleared.kv_offload.clear();
        cleared.kv_prealloc = false;
        let cleaned = apply_strata_tune(multi, &cleared);
        assert!(!cleaned.contains("kv-offload"), "带引号 --set 应被清理: {cleaned}");
        assert!(!cleaned.contains("STRATA_INK_KV_PREALLOC"), "带引号 --set 应被清理: {cleaned}");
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

    #[test]
    fn test_strata_v0230_qwen4_route_ram_keep_cli_script_and_config_roundtrip() {
        // 1. CLI --set 注入 STRATA_QWEN4_ON_MAIN 与 STRATA_RAM_KEEP_GIB
        let mut m = crate::model_store::LlamaModel {
            name: "Qwen4-35B-A3B".to_string(),
            path: "/models/qwen4-35b-a3b-compact-v3.strata".to_string(),
            ..Default::default()
        };
        // Strata 0.2.34：STRATA_QWEN4_ON_MAIN 已退役（全系固定主引擎），旧 qwen4_route 一律不再注入，只保留 RAM 预留
        m.params.qwen4_route = "main".to_string();
        m.params.ram_keep_gib = "4".to_string();
        let args = launch::build_strata_direct_args(&m, "8192", false);
        let joined = args.join(" ");
        assert!(!joined.contains("STRATA_QWEN4_ON_MAIN"), "退役变量不得再注入: {joined}");
        assert!(joined.contains("--set STRATA_RAM_KEEP_GIB=4"), "{joined}");

        m.params.qwen4_route = "q4_lite".to_string();
        m.params.ram_keep_gib = "invalid".to_string();
        let args2 = launch::build_strata_direct_args(&m, "8192", false);
        let joined2 = args2.join(" ");
        assert!(!joined2.contains("STRATA_QWEN4_ON_MAIN"), "退役变量不得再注入: {joined2}");
        assert!(!joined2.contains("STRATA_RAM_KEEP_GIB"), "{joined2}");

        // 2. 启动脚本解析与写回往返：旧脚本里残留的 --set STRATA_QWEN4_ON_MAIN 不再读成路由，写回时顺手清掉
        let script = "@echo off\r\n\"%STRATA%\" launch --model qwen4 --context 64k --set STRATA_QWEN4_ON_MAIN=1 --set STRATA_RAM_KEEP_GIB=6\r\n";
        let parsed = StrataTuneParams::from_content(script);
        assert!(parsed.qwen4_route.is_empty(), "旧路由键不再读回");
        assert_eq!(parsed.ram_keep_gib, "6");

        let mut next = parsed.clone();
        next.qwen4_route = "q4_lite".to_string();
        next.ram_keep_gib.clear();
        let updated = apply_strata_tune(script, &next);
        let reparsed = StrataTuneParams::from_content(&updated);
        assert!(reparsed.qwen4_route.is_empty());
        assert!(!updated.contains("STRATA_QWEN4_ON_MAIN"), "{updated}");
        assert!(reparsed.ram_keep_gib.is_empty(), "{updated}");

        // 3. strata-*.json env 读写与 Qwen4 v3 .strata 白名单识别
        if let Some(tmp) = test_tmp_dir("strata_v0230_cfg") {
            let cfg_v3 = tmp.join("strata-qwen4-v3.json");
            std::fs::write(
                &cfg_v3,
                r#"{"model_name":"qwen4-35b-a3b-compact-v3.strata","args":["--native","/m/qwen4-35b-a3b-compact-v3.strata","--vision"]}"#,
            )
            .unwrap();
            assert!(
                tune::canonical_q4_lite_model_name_for_custom_cfg(&cfg_v3).is_none(),
                "官方 v3 .strata 档位名已在白名单，不应被改写"
            );

            let mut sp = tune::load_strata_params_from_config(&cfg_v3).unwrap();
            sp.qwen4_route = "main".to_string();
            sp.ram_keep_gib = "4".to_string();
            tune::save_strata_params_to_config(&cfg_v3, &sp).unwrap();
            let reloaded = tune::load_strata_params_from_config(&cfg_v3).unwrap();
            // Strata 0.2.34：路由已退役，保存/读取都不再保留 qwen4_route；RAM 预留照常往返
            assert!(reloaded.qwen4_route.is_empty());
            assert_eq!(reloaded.ram_keep_gib, "4");

            sp.qwen4_route.clear();
            sp.ram_keep_gib.clear();
            tune::save_strata_params_to_config(&cfg_v3, &sp).unwrap();
            let cleared = tune::load_strata_params_from_config(&cfg_v3).unwrap();
            assert!(cleared.qwen4_route.is_empty());
            assert!(cleared.ram_keep_gib.is_empty());

            let _ = std::fs::remove_dir_all(&tmp);
        }
    }

    #[test]
    fn test_strata_v0230_qwen4_route_fallback_and_llama_fallback() {
        let mk_eng = |id: &str, shape: &str, prog: &str| crate::system::StrataEngine {
            family: id.to_string(),
            shape: shape.to_string(),
            component_id: id.to_string(),
            backend: "cuda".to_string(),
            programs: vec![prog.to_string()],
            version: "0.1.81".to_string(),
            path: String::new(),
            variant: "0.1.81-cuda".to_string(),
        };
        let only_main = vec![mk_eng("strata-engine", "", "strata")];
        let only_q4 = vec![mk_eng("strata-q4-lite", "q4_lite", "strata-q4-lite")];
        let both = vec![
            mk_eng("strata-engine", "", "strata"),
            mk_eng("strata-q4-lite", "q4_lite", "strata-q4-lite"),
        ];
        // Strata 0.2.32 非 AMD 包：目录仍在 shapes/q4_lite，但仅含主引擎 strata.exe、无 strata-q4-lite
        let unified_0232 = vec![mk_eng("strata-q4-lite", "q4_lite", "strata.exe")];
        // Strata 0.2.34：strata-q4-lite 与 STRATA_QWEN4_ON_MAIN 已彻底移除，无论请求什么路由、装了什么引擎，
        // 一律固定走主引擎 strata-engine，永不输出环境变量；仅请求旧 q4_lite 路由时附自动改道提示
        for (req, engines) in [
            ("q4_lite", &unified_0232),
            ("main", &only_q4),
            ("q4_lite", &only_main),
            ("", &only_main),
            ("", &both),
            ("main", &only_main),
        ] {
            let r = tune::resolve_qwen4_strata_route(req, engines);
            assert_eq!(r.env_val, None, "0.2.34 不得再输出 STRATA_QWEN4_ON_MAIN (req={req:?})");
            assert_eq!(r.resolved_component, "strata-engine", "req={req:?}");
            let wants_retired_lite = matches!(req, "q4_lite" | "q4-lite");
            assert_eq!(r.fallback_note.is_some(), wants_retired_lite, "req={req:?}");
        }

        // Strata -> llama.cpp 自动回落判定
        if let Some(tmp) = test_tmp_dir("strata_llama_fb") {
            let llama_exe = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
            std::fs::write(tmp.join(llama_exe), b"fake").unwrap();
            let llama_dir = tmp.to_string_lossy().to_string();

            let gguf_auto = crate::model_store::LlamaModel {
                name: "Qwen4-35B-A3B".to_string(),
                path: "/nonexistent/qwen4-gguf.gguf".to_string(),
                engine: String::new(),
                arch: "qwen4exp".to_string(),
                ..Default::default()
            };
            assert!(
                launch::can_fallback_strata_to_llama(&gguf_auto, "", &llama_dir),
                "自动路由 Qwen4 GGUF 在无 Strata 且有 llama-server 时应允许回落"
            );

            // .strata 专属格式绝不回落 llama.cpp
            let mut dot_strata = gguf_auto.clone();
            dot_strata.path = "/nonexistent/qwen4-35b-a3b-compact-v3.strata".to_string();
            assert!(!launch::can_fallback_strata_to_llama(&dot_strata, "", &llama_dir));

            // 用户显式锁定 strata 不回落
            let mut forced_strata = gguf_auto.clone();
            forced_strata.engine = "strata".to_string();
            assert!(!launch::can_fallback_strata_to_llama(&forced_strata, "", &llama_dir));

            // prepare_llama_fallback_clone 应把克隆体切换为 llama 引擎
            let fb_clone = gguf_auto.prepare_llama_fallback_clone();
            assert_eq!(fb_clone.engine, "llama");

            let _ = std::fs::remove_dir_all(&tmp);
        }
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
    // llama-server 脚本若顺带从 ComfyUI 目录拷贝 CUDA 运行库，仍应归类为 Llama，不能被劫持进 ComfyUI
    let llama_copy_comfy_cuda = concat!(
        "@echo off\r\n",
        "set \"LLAMA=D:\\llamacpp\\llama-b13089\"\r\n",
        "set \"EXE=%LLAMA%\\llama-server.exe\"\r\n",
        "if exist \"D:\\Program Files\\ComfyUI_windows_portable\\python_embeded\\Lib\\site-packages\\torch\\lib\\cublas64_13.dll\" (\r\n",
        "  copy /Y \"D:\\Program Files\\ComfyUI_windows_portable\\python_embeded\\Lib\\site-packages\\torch\\lib\\cublas64_13.dll\" \"%LLAMA%\\\" >nul\r\n",
        ")\r\n",
        "\"%EXE%\" -m model.gguf -c 131072 -ngl 99\r\n",
    );
    assert_eq!(
        detect_kind_from_content(llama_copy_comfy_cuda),
        Some(ScriptKind::Llama),
        "启动 llama-server.exe 的脚本不能因 DLL 拷贝路径含 ComfyUI 而误判为 ComfyUI"
    );
    // ComfyUI（含提到 llamacpp 自定义节点目录但不启动 llama-server 的场景仍应归 ComfyUI）
    assert_eq!(
        detect_kind_from_content("python main.py --port 8292 rem ComfyUI"),
        Some(ScriptKind::Sd)
    );
    assert_eq!(
        detect_kind_from_content("python D:\\ComfyUI\\main.py rem ComfyUI\\custom_nodes\\llamacpp"),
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
        primary_model_path: None,
        strata_config: None,
        strata_model: None,
        strata_series: None,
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
        primary_model_path: None,
        strata_config: None,
        strata_model: None,
        strata_series: None,
    };

    let copy_path = launch::make_port_override_script_in(&td.join(".lan"), &s, "9090", "--api-key secret", true)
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
    let out = tune::remove_kv_flag_non_comment(bat, "-fa");
    assert!(out.contains("REM -fa on\r\n"), "注释行不能被改动: {out}");
    assert!(
        out.contains("llama-server.exe ^\r\n"),
        "续行符 ^ 不能被吞掉: {out}"
    );
    assert!(out.contains("-ngl 99"), "后续参数不能丢失: {out}");

    let sh = "llama-server -fa --ngl 99 --cache-ram -1 \\\n  --api-key \"hello world\" --x='a b'\n";
    let out1 = tune::remove_kv_flag_non_comment(sh, "-fa");
    assert!(!out1.contains("-fa"), "应移除裸 -fa: {out1}");
    assert!(out1.contains("--ngl 99"), "不能吞掉紧邻的 --ngl: {out1}");

    let out2 = tune::remove_kv_flag_non_comment(&out1, "--cache-ram");
    assert!(!out2.contains("--cache-ram"), "应移除 --cache-ram: {out2}");
    assert!(!out2.contains("-1"), "应一并移除负数值 -1: {out2}");
    assert!(out2.contains("\\\n"), "行尾反斜杠续行符不能被吞掉: {out2}");

    let out3 = tune::remove_kv_flag_non_comment(&out2, "--api-key");
    assert!(
        !out3.contains("hello") && !out3.contains("world"),
        "带空格的双引号值应完整移除: {out3}"
    );
    let out4 = tune::remove_kv_flag_non_comment(&out3, "--x");
    assert!(
        !out4.contains("--x") && !out4.contains("a b"),
        "带空格的单引号值应完整移除: {out4}"
    );
}

#[test]
fn test_chunked_body_complete() {
    assert!(metrics::chunked_body_complete(b"0\r\n\r\n"));
    assert!(metrics::chunked_body_complete(
        b"5\r\nhello\r\n0\r\n\r\n"
    ));
    assert!(!metrics::chunked_body_complete(b"5\r\nhello\r\n"));
    assert!(!metrics::chunked_body_complete(b""));
}

#[test]
fn test_inject_extra_args_preserves_crlf_and_trailing_newline() {
    let bat = "@echo off\r\npython main.py --port 8292\r\n";
    let out = super::comfy::inject_extra_args(bat, "--lowvram");
    assert_eq!(out, "@echo off\r\npython main.py --port 8292 --lowvram\r\n");

    let sh = "#!/bin/bash\npython main.py --port 8292\n";
    let out_sh = super::comfy::inject_extra_args(sh, "--lowvram");
    assert_eq!(out_sh, "#!/bin/bash\npython main.py --port 8292 --lowvram\n");

    // 裸 shell 赋值行不能被注入参数，且 main.py / launch 匹配应大小写不敏感
    let sh_assign = "#!/bin/bash\nMAIN_PY=\"/opt/ComfyUI/Main.py\"\npython3 \"$MAIN_PY\" --port 8292\npython3 Main.py --port 8292\nSTRATA_CMD=\"strata LAUNCH\"\nstrata.exe LAUNCH --model qwen4\n";
    let out_assign = super::comfy::inject_extra_args(sh_assign, "--extra 1");
    assert!(
        out_assign.contains("MAIN_PY=\"/opt/ComfyUI/Main.py\"\n"),
        "裸 shell 变量赋值不应被注入: {out_assign}"
    );
    assert!(
        out_assign.contains("STRATA_CMD=\"strata LAUNCH\"\n"),
        "裸 shell 变量赋值不应被注入: {out_assign}"
    );
    assert!(
        out_assign.contains("python3 Main.py --port 8292 --extra 1\n"),
        "大写 Main.py 应能注入: {out_assign}"
    );
    assert!(
        out_assign.contains("strata.exe LAUNCH --model qwen4 --extra 1\n"),
        "大写 LAUNCH 应能注入: {out_assign}"
    );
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
    let entries = process::parse_lsof_pcn(sample);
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
fn test_collect_descendant_pids_and_unix_ps_stat() {
    let ps = "\
  100   1
  200 100
  300 200
  400 100
  500   1
  600 500
";
    let mut kids = process::collect_descendant_pids(100, ps);
    kids.sort();
    assert_eq!(kids, vec![200, 300, 400]);
    assert!(process::collect_descendant_pids(999, ps).is_empty());

    assert!(process::parse_unix_ps_stat_alive("S+"));
    assert!(process::parse_unix_ps_stat_alive("  R  "));
    assert!(!process::parse_unix_ps_stat_alive("Z+"));
    assert!(!process::parse_unix_ps_stat_alive("X"));
    assert!(!process::parse_unix_ps_stat_alive(""));
}

#[test]
fn test_win11_imported_bat_var_expansion_and_model_fallback() {
    let Some(td) = test_tmp_dir("win11_bat") else {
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
    let Some(td) = test_tmp_dir("abs_import") else {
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
        primary_model_path: None,
        strata_config: None,
        strata_model: None,
        strata_series: None,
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

    // 4. set "DIR=%~dp0" 与 --model-draft / -md / --lora 均须绝对化，不留 %~dp0 给 .lan\ 误解析
    let dflash = td.join("dflash-draft.gguf");
    std::fs::write(&dflash, b"GGUF").unwrap();
    let lora = td.join("adapter.gguf");
    std::fs::write(&lora, b"GGUF").unwrap();
    let draft_bat = "@echo off\r\nset \"DIR=%~dp0\"\r\nllama-server.exe -m \"%DIR%model.gguf\" --mmproj \"%DIR%mmproj.gguf\" --model-draft \"%DIR%dflash-draft.gguf\" --lora \"%DIR%adapter.gguf\"\r\n";
    let abs_draft = absolutize_imported_script_paths(draft_bat, &td);
    assert!(!abs_draft.contains("%~dp0"), "DIR=%~dp0 应展开：{abs_draft}");
    assert!(!abs_draft.contains("%DIR%"), "--model-draft / --lora 引用 %DIR% 应展开：{abs_draft}");
    assert!(abs_draft.contains("dflash-draft.gguf") && abs_draft.contains("adapter.gguf"));

    // 5. 多个重复 --lora 均应绝对化，且 echo "dir=$(dirname "$0")" 不得被误判为变量赋值改坏
    let lora2 = td.join("adapter2.gguf");
    std::fs::write(&lora2, b"GGUF").unwrap();
    let multi_sh = "#!/bin/bash\necho \"dir=$(dirname \"$0\")\"\n./llama-server.exe -m model.gguf --lora adapter.gguf --lora adapter2.gguf\n";
    let abs_multi = absolutize_imported_script_paths(multi_sh, &td);
    assert!(
        abs_multi.contains("echo \"dir=$(dirname \"$0\")\""),
        "echo 行不得被当作赋值改坏：{abs_multi}"
    );
    assert!(!abs_multi.contains("--lora adapter.gguf"), "第 1 个 --lora 应绝对化：{abs_multi}");
    assert!(!abs_multi.contains("--lora adapter2.gguf"), "第 2 个 --lora 应绝对化：{abs_multi}");

    let _ = std::fs::remove_dir_all(&td);
}

#[test]
fn test_parse_quick_chat_json_ok_and_error() {
    let ok_body = r#"{"choices":[{"message":{"content":"你好！","reasoning_content":"先打招呼"}}],"usage":{"completion_tokens":12},"timings":{"prompt_per_second":512.0,"predicted_per_second":84.5}}"#;
    let rep = parse_quick_chat_json(ok_body, 320).unwrap();
    assert_eq!(rep.content, "你好！");
    assert_eq!(rep.reasoning, "先打招呼");
    assert_eq!(rep.elapsed_ms, 320);
    assert_eq!(rep.completion_tokens, 12);
    assert_eq!(rep.tps, Some(84.5));
    assert_eq!(rep.prompt_tps, Some(512.0));

    let err_body = r#"{"error":{"message":"model is still loading"}}"#;
    let err = parse_quick_chat_json(err_body, 50).unwrap_err();
    assert!(err.contains("model is still loading"));
}

#[test]
fn test_read_meta_update_port_find_exec_dir_and_abs_paths_edge_cases() {
    // 1. update_port 支持大小写不敏感的 SET "port=..."
    let bat = "SET \"port=8080\"\r\nSet Port=8080\r\n";
    let upd = update_port(bat, "8199");
    assert_eq!(upd, "SET \"port=8199\"\r\nSet Port=8199\r\n");

    // 2. abs_paths 拒绝非字母盘符（如 1:\foo）并保留合法盘符
    let paths = abs_paths(r#"echo 1:\not_a_drive "D:\llama\bin" C:\models\a.gguf"#);
    assert!(!paths.iter().any(|p| p.starts_with("1:")), "{:?}", paths);
    assert!(paths.iter().any(|p| p == r"D:\llama\bin"), "{:?}", paths);
    assert!(paths.iter().any(|p| p == r"C:\models\a.gguf"), "{:?}", paths);

    // 3. read_meta 忽略非注释行并支持大小写混合的 rem + 制表符
    let Some(tmp) = test_tmp_dir("round3_edges") else {
        return;
    };
    let f = tmp.join("01-edge.bat");
    std::fs::write(
        &f,
        "@echo off\r\necho @name 误匹配\r\nrEm\t@name 真实名称\r\n",
    )
    .unwrap();
    assert_eq!(read_meta(&f, "@name").as_deref(), Some("真实名称"));

    // 4. find_exec_dir 忽略与可执行文件同名的目录，只匹配真实文件
    let exec_root = tmp.join("exec_root");
    std::fs::create_dir_all(exec_root.join("llama-server")).unwrap();
    std::fs::create_dir_all(exec_root.join("bin")).unwrap();
    let real_bin = exec_root.join("bin").join("llama-server");
    std::fs::write(&real_bin, b"x").unwrap();
    let found = find_exec_dir(&exec_root.display().to_string(), "llama-server");
    assert_eq!(
        std::path::PathBuf::from(&found),
        exec_root.join("bin"),
        "应跳过同名目录并定位到真实文件所在目录"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_update_port_handles_shell_default_var_syntax() {
    let sh = "#!/usr/bin/env bash\n# @port 8081\nPORT=${SAYA_PORT:-8081}\nllama-server --port \"$PORT\"\n";
    let updated = update_port(sh, "8099");
    assert!(updated.contains("# @port 8099"), "{updated}");
    assert!(updated.contains("PORT=${SAYA_PORT:-8099}"), "{updated}");
    assert_eq!(parse_port(&updated).as_deref(), Some("8099"));

    let sh_quoted = "#!/usr/bin/env bash\nexport PORT=\"${PORT:-8080}\"\n";
    let updated_q = update_port(sh_quoted, "8123");
    assert!(updated_q.contains("export PORT=\"${PORT:-8123}\""), "{updated_q}");
    assert_eq!(parse_port(&updated_q).as_deref(), Some("8123"));
}

#[test]
fn test_apply_tune_replaces_eol_bare_flag_and_removes_quoted_bool() {
    // 1. 行尾裸开关 `-fa` 改为 `off` 时不应重复追加 `-fa -fa off`
    let bat = "@echo off\r\nllama-server.exe -m model.gguf -fa\r\n";
    let mut tp = TuneParams::from_content(bat);
    assert_eq!(tp.fa, "on");
    tp.fa = "off".to_string();
    let out = apply_tune(bat, &tp);
    assert_eq!(out.matches("-fa").count(), 1, "{out}");
    assert!(out.contains("-fa off"), "{out}");

    // 2. 带引号的布尔参数（如 `"--turbo"`）在关闭时应被正确移除
    let strata_bat = "@echo off\r\nstrata.cmd launch \"--model\" \"qwen4\" \"--turbo\" \"--fast-kernels\"\r\n";
    let mut sp = StrataTuneParams::from_content(strata_bat);
    assert_eq!(sp.turbo, "turbo");
    assert!(sp.fast_kernels);
    sp.turbo.clear();
    sp.fast_kernels = false;
    let out_s = apply_strata_tune(strata_bat, &sp);
    assert!(!out_s.contains("--turbo"), "{out_s}");
    assert!(!out_s.contains("--fast-kernels"), "{out_s}");
}

#[test]
fn test_absolutize_imported_script_paths_handles_case_and_export() {
    let Some(tmp) = test_tmp_dir("round3_abs_vars") else {
        return;
    };
    let model = tmp.join("demo.gguf");
    std::fs::write(&model, b"gguf").unwrap();

    let bat = "@echo off\r\nset \"model=demo.gguf\"\r\nllama-server.exe -m \"%model%\"\r\n";
    let out_bat = absolutize_imported_script_paths(bat, &tmp);
    assert!(
        out_bat.contains(model.file_name().unwrap().to_string_lossy().as_ref())
            && out_bat.contains(tmp.file_name().unwrap().to_string_lossy().as_ref()),
        "{out_bat}"
    );

    let sh = "#!/usr/bin/env bash\nexport MODEL=demo.gguf\nllama-server -m \"$MODEL\"\n";
    let out_sh = absolutize_imported_script_paths(sh, &tmp);
    assert!(out_sh.contains("export MODEL=\""), "{out_sh}");
    assert!(out_sh.contains(tmp.file_name().unwrap().to_string_lossy().as_ref()), "{out_sh}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_format_model_launch_command_falls_back_to_llama_when_strata_unavailable() {
    let Some(tmp) = test_tmp_dir("round3_fmt_fallback") else {
        return;
    };
    let llama_dir = tmp.join("llama-bin");
    std::fs::create_dir_all(&llama_dir).unwrap();
    let srv_name = if is_windows() { "llama-server.exe" } else { "llama-server" };
    std::fs::write(llama_dir.join(srv_name), b"bin").unwrap();

    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4-Fallback".into(),
        path: tmp.join("Qwen4-35B-A3B.gguf").display().to_string(),
        arch: "qwen35moe".into(),
        engine: String::new(),
        ..Default::default()
    };
    m.params.kv = "int8".into();
    m.params.ctx = "64k".into();
    m.params.qwen4_route = "main".into();

    let cmd = format_model_launch_command(
        &llama_dir.display().to_string(),
        "",
        &m,
        None,
    );
    assert!(cmd.contains(srv_name), "应回落为 llama-server 命令: {cmd}");
    assert!(!cmd.contains("strata"), "回落后不应包含 strata: {cmd}");
    assert!(!cmd.contains("int8"), "回落后不应携带 Strata 专属 kv=int8: {cmd}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_strata_0232_tier_telemetry_prometheus_and_ple_bf16_args() {
    // 1. GET /metrics JSON 四级专家调度与投机采样字段解析
    let metrics_json = r#"{
        "engine": {"model": "qwen4-35b-a3b", "max_context": 131072},
        "live": {"state": "generating", "tok_s": 144.2, "prefill_tok_s_mean": 3287.0},
        "requests": [{
            "id": "req-1",
            "hit_rate": 0.875,
            "pcie_share": 0.082,
            "ram_blobs": 42,
            "file_blobs": 3,
            "file_mb": 18.5,
            "drafts_offered": 120,
            "drafts_accepted": 96
        }],
        "totals": {"requests": 5, "drafts_offered": 500, "drafts_accepted": 400}
    }"#;
    let tier = metrics::parse_strata_metrics_json(metrics_json).expect("应解析 Strata /metrics JSON");
    assert_eq!(tier.last_hit_rate, Some(0.875));
    assert_eq!(tier.last_pcie_share, Some(0.082));
    assert_eq!(tier.last_ram_blobs, Some(42));
    assert_eq!(tier.last_file_blobs, Some(3));
    assert_eq!(tier.last_file_mb, Some(18.5));
    assert_eq!(tier.last_drafts_offered, Some(120));
    assert_eq!(tier.last_drafts_accepted, Some(96));
    assert_eq!(tier.totals_drafts_offered, Some(500));
    assert_eq!(tier.totals_drafts_accepted, Some(400));

    let mut snap = metrics::StrataSnapshot::default();
    tier.apply_to(&mut snap);
    assert_eq!(snap.answer_tok_s, Some(144.2));
    assert_eq!(snap.prefill_tok_s, Some(3287.0));
    assert_eq!(snap.last_hit_rate, Some(0.875));
    assert_eq!(snap.last_file_blobs, Some(3));

    // 2. GET /metrics?format=prometheus: vllm:* 计数 + strata:live_* 速率解析
    let prom_vllm = r#"
# HELP vllm:prompt_tokens_total Prompt tokens
# TYPE vllm:prompt_tokens_total counter
vllm:prompt_tokens_total{model_name="qwen4"} 1200
vllm:prefix_cache_hits_total{model_name="qwen4"} 400
vllm:generation_tokens_total{model_name="qwen4"} 350
vllm:spec_decode_num_draft_tokens_total{model_name="qwen4"} 200
vllm:spec_decode_num_accepted_tokens_total{model_name="qwen4"} 150
strata:live_tok_s{model_name="qwen4"} 148.6
strata:live_prefill_tok_s_mean{model_name="qwen4"} 2890.5
strata:last_hit_rate{model_name="qwen4"} 0.912
"#;
    let usage = metrics::parse_usage_prometheus(prom_vllm).expect("应兼容 vllm:* 指标");
    assert_eq!(usage.prompt, 1200);
    assert_eq!(usage.cached, 400);
    assert_eq!(usage.output, 350);
    assert_eq!(usage.draft, 200);
    assert_eq!(usage.accepted, 150);

    let (lt, lp, lh) = metrics::parse_strata_prometheus_live(prom_vllm).expect("应解析 strata:live_*");
    assert_eq!(lt, Some(148.6));
    assert_eq!(lp, Some(2890.5));
    assert_eq!(lh, Some(0.912));

    // 3. BF16 PLE 权重文件名自动推断 --ple bf16
    let mut m = crate::model_store::LlamaModel {
        name: "Qwen4-GSQ".into(),
        path: "E:/models/Qwen4-35B-A3B-GSQ-RCO-Q4_K_S-00001-of-00002.gguf".into(),
        ..Default::default()
    };
    m.params.ple_gguf = "E:/models/Qwen4-35B-A3B-ngram-BF16.gguf".into();
    let dargs = launch::build_strata_direct_args(&m, "8192", false);
    assert!(
        dargs.windows(2).any(|w| w == ["--ple", "bf16"]),
        "BF16 PLE 文件应自动注入 --ple bf16: {dargs:?}"
    );
}

