//! library 模块单元测试。

use super::*;

#[cfg(test)]
mod library_tests {
    use super::*;

    #[test]
    fn test_classify_model_auto_tags() {
        let mut m = LlamaModel {
            name: "Inkling-2-Mini-SQ-20".into(),
            path: "/models/Inkling-2-Mini-SQ-20.strata".into(),
            mmproj: "/models/Inkling-2-Mini-Vision-v2.strata".into(),
            ..Default::default()
        };
        let t = classify_model(&m);
        assert_eq!(t.engine, "Strata");
        assert_eq!(t.category, ModelCategory::Vision);
        assert_eq!(t.family, "Inkling");
        assert_eq!(t.quant, "SQ-20");
        assert_eq!(t.sidebar_badge().0, "SQ-20");
        assert_eq!(t.sidebar_badge().1, ModelCategory::Vision.color());

        // 关联了 mmproj 的 Q4_K_XL 模型：侧边栏必须优先显示量化参数而非被 VL 覆盖
        let m_q4xl = LlamaModel {
            name: "Qwen4-35B-A3B-UD-Q4_K_XL".into(),
            path: "/models/Qwen4-35B-A3B-UD-Q4_K_XL.gguf".into(),
            mmproj: "/models/mmproj-Qwen4-35B-A3B-BF16.gguf".into(),
            ..Default::default()
        };
        let t_q4xl = classify_model(&m_q4xl);
        assert_eq!(t_q4xl.category, ModelCategory::Vision);
        assert_eq!(t_q4xl.quant, "UD-Q4_K_XL");
        assert_eq!(t_q4xl.sidebar_badge().0, "UD-Q4_K_XL");

        m = LlamaModel {
            name: "Qwen2.5-Coder-32B-Instruct-Q4_K_M".into(),
            path: "/models/Qwen2.5-Coder-32B-Instruct-Q4_K_M.gguf".into(),
            arch: "qwen2".into(),
            ..Default::default()
        };
        let t2 = classify_model(&m);
        assert_eq!(t2.engine, "llama.cpp");
        assert_eq!(t2.category, ModelCategory::Code);
        assert_eq!(t2.family, "Qwen");
        assert_eq!(t2.size_tag, "32B");
        assert_eq!(t2.quant, "Q4_K_M");
        assert_eq!(t2.sidebar_badge().0, "Q4_K_M");
        assert_eq!(t2.sidebar_badge().1, ModelCategory::Code.color());

        m = LlamaModel {
            name: "DeepSeek-R1-Distill-Qwen-14B-IQ3_XXS".into(),
            path: "/models/DeepSeek-R1-Distill-Qwen-14B-IQ3_XXS.gguf".into(),
            ..Default::default()
        };
        let t3 = classify_model(&m);
        assert_eq!(t3.category, ModelCategory::Reasoning);
        assert_eq!(t3.size_tag, "14B");
        assert_eq!(t3.quant, "IQ3_XXS");
        assert_eq!(t3.sidebar_badge().0, "IQ3_XXS");
        assert_eq!(t3.sidebar_badge().1, ModelCategory::Reasoning.color());

        m = LlamaModel {
            name: "Qwen3-8B-Q4_K_M".into(),
            path: "/models/Qwen3-8B-Q4_K_M.gguf".into(),
            ..Default::default()
        };
        let t4 = classify_model(&m);
        assert_eq!(t4.category, ModelCategory::Chat);
        assert_eq!(t4.sidebar_badge().0, "Q4_K_M");

        // 文件名不含量化标签时：视觉模型回退显示 VL，或通过 GGUF 回退显示量化
        let m_no_quant = LlamaModel {
            name: "LLaVA-1.6".into(),
            path: "/models/llava.gguf".into(),
            mmproj: "/models/mmproj.gguf".into(),
            ..Default::default()
        };
        let t5 = classify_model(&m_no_quant);
        assert_eq!(t5.sidebar_badge().0, "VL");
        assert_eq!(t5.sidebar_badge_with_fallback(Some("Q4_K_XL")).0, "Q4_K_XL");

        // Windows 反斜杠路径在 Unix 上不应将父目录名（vision / code / qwen）泄漏进模型分类
        let m_win = LlamaModel {
            name: "Llama-3-8B".into(),
            path: r"E:\vision\coder\qwen\Llama-3-8B-Q4_K_M.gguf".into(),
            ..Default::default()
        };
        let t_win = classify_model(&m_win);
        assert_eq!(t_win.family, "Llama");
        assert_eq!(t_win.category, ModelCategory::Chat);
        assert!(!t_win.is_vision);
        assert!(!t_win.is_code);
        assert_eq!(t_win.quant, "Q4_K_M");
    }

    #[test]
    fn test_vram_fit_and_custom_tags_parser() {
        assert_eq!(parse_total_vram_gb("12.3/24.0G"), Some(24.0));
        assert_eq!(parse_total_vram_gb("18.2/64.0G (Metal 4.2G)"), Some(64.0));
        assert_eq!(parse_total_vram_gb("4.1/16G (2x)"), Some(16.0));
        assert_eq!(parse_total_vram_gb("-"), None);

        let gb = 1024u64 * 1024 * 1024;
        assert_eq!(estimate_model_fit(5 * gb, 24.0, false).map(|x| x.0), Some(VramFit::FullGpu));
        assert_eq!(estimate_model_fit(20 * gb, 24.0, false).map(|x| x.0), Some(VramFit::PartialOffload));
        assert_eq!(estimate_model_fit(32 * gb, 24.0, false).map(|x| x.0), Some(VramFit::TightOom));

        assert_eq!(
            parse_tags_input("主力, #翻译，工作 主力"),
            vec!["主力".to_string(), "翻译".to_string(), "工作".to_string()]
        );
    }

    #[test]
    fn test_fmt_bytes_and_collect_dropped_model_paths() {
        assert_eq!(fmt_bytes(0), "");
        assert_eq!(fmt_bytes(512), "512 B");
        assert_eq!(fmt_bytes(2048), "2 KB");
        assert_eq!(fmt_bytes(640 * 1024 * 1024), "640 MB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024 * 1024), "5.0 GB");

        let base = std::env::temp_dir().join(format!(
            "ai-launcher-lib-test-{}",
            std::process::id()
        ));
        let sub = base.join("inkling");
        let hidden = base.join(".git");
        if std::fs::create_dir_all(&sub).is_err() || std::fs::create_dir_all(&hidden).is_err() {
            return;
        }
        let main_strata = sub.join("Inkling-2-Mini-SQ-20.strata");
        let vis_strata = sub.join("Inkling-2-Mini-Vision-v2.strata");
        let shard1 = base.join("Big-00001-of-00002.gguf");
        let shard2 = base.join("Big-00002-of-00002.gguf");
        let mm_gguf = base.join("mmproj-F16.gguf");
        let hidden_m = hidden.join("skip.gguf");
        let _ = std::fs::write(&main_strata, b"x");
        let _ = std::fs::write(&vis_strata, b"x");
        let _ = std::fs::write(&shard1, b"x");
        let _ = std::fs::write(&shard2, b"x");
        let _ = std::fs::write(&mm_gguf, b"x");
        let _ = std::fs::write(&hidden_m, b"x");

        let got = collect_dropped_model_paths(vec![base.clone()]);
        let names: Vec<String> = got
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
            .collect();
        assert!(names.contains(&"Inkling-2-Mini-SQ-20.strata".to_string()));
        assert!(names.contains(&"Big-00001-of-00002.gguf".to_string()));
        assert!(!names.contains(&"Inkling-2-Mini-Vision-v2.strata".to_string()));
        assert!(!names.contains(&"Big-00002-of-00002.gguf".to_string()));
        assert!(!names.contains(&"mmproj-F16.gguf".to_string()));
        assert!(!names.contains(&"skip.gguf".to_string()));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_collect_ollama_models_in() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-ollama-test-{}",
            std::process::id()
        ));
        let manifest_dir = base
            .join("manifests")
            .join("registry.ollama.ai")
            .join("library")
            .join("qwen2.5");
        let blobs_dir = base.join("blobs");
        if std::fs::create_dir_all(&manifest_dir).is_err()
            || std::fs::create_dir_all(&blobs_dir).is_err()
        {
            return;
        }
        let blob = blobs_dir.join("sha256-deadbeef");
        let _ = std::fs::write(&blob, b"GGUF\x03\x00\x00\x00");
        let manifest = manifest_dir.join("7b");
        let _ = std::fs::write(
            &manifest,
            r#"{"layers":[{"mediaType":"application/vnd.ollama.image.model","digest":"sha256:deadbeef"}]}"#,
        );
        // 5 段路径（如 hf.co/<owner>/<repo>/<quant>）必须保留末尾量化标签，避免同名冲突
        let hf_dir = base
            .join("manifests")
            .join("registry.ollama.ai")
            .join("hf.co")
            .join("bartowski")
            .join("Qwen2.5-7B-GGUF");
        let _ = std::fs::create_dir_all(&hf_dir);
        let blob2 = blobs_dir.join("sha256-cafebabe");
        let _ = std::fs::write(&blob2, b"GGUF\x03\x00\x00\x00");
        let _ = std::fs::write(
            hf_dir.join("Q4_K_M"),
            r#"{"layers":[{"mediaType":"application/vnd.ollama.image.model","digest":"sha256:cafebabe"}]}"#,
        );
        let got = collect_ollama_models_in(&base);
        assert_eq!(got.len(), 2);
        assert!(got.iter().any(|(n, p)| n == "ollama/qwen2.5-7b" && p == &blob));
        assert!(
            got.iter()
                .any(|(n, p)| n == "ollama/hf.co-bartowski-Qwen2.5-7B-GGUF-Q4_K_M" && p == &blob2),
            "5 段路径应保留量化标签: {:?}",
            got
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_detect_duplicate_companions() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-dup-comp-{}",
            std::process::id()
        ));
        let d1 = base.join("a");
        let d2 = base.join("b");
        if std::fs::create_dir_all(&d1).is_err() || std::fs::create_dir_all(&d2).is_err() {
            return;
        }
        let f1 = d1.join("mmproj-BF16.gguf");
        let f2 = d2.join("mmproj-Qwen4-BF16.gguf");
        let f3 = d2.join("mmproj-diff.gguf");
        let _ = std::fs::write(&f1, b"GGUF_IDENTICAL_PAYLOAD_12345");
        let _ = std::fs::write(&f2, b"GGUF_IDENTICAL_PAYLOAD_12345");
        let _ = std::fs::write(&f3, b"GGUF_DIFFERENT_PAYLOAD_99999");

        let groups = detect_duplicate_companions(vec![
            ("视觉", f1.display().to_string(), "ModelA".into()),
            ("视觉", f2.display().to_string(), "ModelB".into()),
            ("视觉", f3.display().to_string(), "ModelC".into()),
        ]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].paths.len(), 2);
        assert_eq!(groups[0].models.len(), 2);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_audit_models_and_auto_fix() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-health-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let g1 = base.join("Qwen3-8B.gguf");
        let s1 = base.join("Inkling.strata");
        std::fs::write(&g1, b"GGUF_FAKE").unwrap();
        std::fs::write(&s1, b"STRATA_FAKE").unwrap();

        let mut models = vec![
            LlamaModel {
                name: "Qwen3-EmptyNgl".into(),
                path: g1.display().to_string(),
                engine: "llama".into(),
                port: "8090".into(),
                mmproj: base.join("missing-mmproj.gguf").display().to_string(),
                params: crate::model_store::ModelParams {
                    ctx: "65536".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
            LlamaModel {
                name: "Inkling-Mismatch".into(),
                path: s1.display().to_string(),
                engine: "llama".into(),
                port: "8090".into(),
                ..Default::default()
            },
        ];

        let issues = audit_models(&models, &[], Some(20.0), &[], "");
        assert!(issues.iter().any(|i| i.model_name == "Qwen3-EmptyNgl" && i.kind == ModelHealthKind::EmptyNgl));
        assert!(issues.iter().any(|i| i.model_name == "Qwen3-EmptyNgl" && i.kind == ModelHealthKind::MissingCompanion));
        assert!(issues.iter().any(|i| i.model_name == "Inkling-Mismatch" && i.kind == ModelHealthKind::StrataEngineMismatch));
        assert!(issues.iter().any(|i| i.kind == ModelHealthKind::PortConflict));

        let active = std::collections::HashSet::new();
        let mut used = collect_used_ports(&models, &[], &[]);
        for iss in &issues {
            if iss.auto_fixable {
                let _ = auto_fix_model_issue(&mut models, &active, &mut used, iss, "");
            }
        }
        let after = audit_models(&models, &[], Some(20.0), &[], "");
        assert!(after.is_empty(), "全部可自动项修复后不应留存异常：{:?}", after);
        assert_eq!(models[0].params.ngl, "99");
        assert!(models[0].mmproj.is_empty());
        assert_eq!(models[1].engine, "strata");
        assert_ne!(models[0].port, models[1].port);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_strata_config_drift_detect_and_autofix() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-drift-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let g = base.join("Qwen4-35B-A3B-IQ3_XXS-00001-of-00002.gguf");
        let cfg = base.join("strata-qwen4-35b-a3b.json");
        std::fs::write(&g, b"GGUF_FAKE").unwrap();
        let initial_json = serde_json::json!({
            "args": [
                "--native", g.display().to_string(),
                "--max-context", "131072",
                "--kv-cache-type", "int8"
            ],
            "args_written": [
                "--native", g.display().to_string(),
                "--max-context", "131072",
                "--kv-cache-type", "int8"
            ],
            "port": 8190
        });
        std::fs::write(&cfg, serde_json::to_string_pretty(&initial_json).unwrap()).unwrap();

        let models = [LlamaModel {
            name: "Qwen4-Drift".into(),
            path: g.display().to_string(),
            engine: "strata".into(),
            port: "8190".into(),
            params: crate::model_store::ModelParams {
                ctx: "256k".into(),
                kv: "q4_0".into(),
                ..Default::default()
            },
            ..Default::default()
        }];
        let drift = detect_strata_config_drift(&models[0], &cfg).expect("应检出 StrataConfigDrift");
        assert_eq!(drift.kind, ModelHealthKind::StrataConfigDrift);
        assert!(drift.auto_fixable);

        let sp = crate::script::model_params_to_strata_params(&models[0].params);
        crate::script::save_strata_params_to_config(&cfg, &sp).unwrap();

        let after = detect_strata_config_drift(&models[0], &cfg);
        assert!(
            after.is_none(),
            "写回关联 JSON 后不应再有配置漂移：{:?}",
            after
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_audit_vram_overflow_respects_zero_ngl() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-vram-ngl-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let g = base.join("BigModel.gguf");
        std::fs::write(&g, vec![0u8; 4096]).unwrap();
        let models = vec![
            LlamaModel {
                name: "Big-FullGpu".into(),
                path: g.display().to_string(),
                engine: "llama".into(),
                port: "8091".into(),
                params: crate::model_store::ModelParams {
                    ngl: "99".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
            LlamaModel {
                name: "Big-CpuOnly".into(),
                path: g.display().to_string(),
                engine: "llama".into(),
                port: "8092".into(),
                params: crate::model_store::ModelParams {
                    ngl: "0".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
        ];
        // 4096 bytes * 1.15 ≈ 4.39e-6 GB；传入 2e-6 GB 显存上限以触发全 GPU 溢出而 ngl=0 不溢出
        let issues = audit_models(&models, &[], Some(2e-6), &[], "");
        assert!(issues
            .iter()
            .any(|i| i.model_name == "Big-FullGpu" && i.kind == ModelHealthKind::VramOverflow));
        assert!(!issues
            .iter()
            .any(|i| i.model_name == "Big-CpuOnly" && i.kind == ModelHealthKind::VramOverflow));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_audit_detects_missing_gguf_shard_and_secondary_shard_bounds() {
        assert!(is_secondary_gguf_shard(std::path::Path::new("m-00002-of-00003.gguf")));
        assert!(!is_secondary_gguf_shard(std::path::Path::new("m-00001-of-00003.gguf")));
        assert!(!is_secondary_gguf_shard(std::path::Path::new("m-00005-of-00003.gguf")));
        assert!(!is_secondary_gguf_shard(std::path::Path::new("m-00002-of-00000.gguf")));

        let base = std::env::temp_dir().join(format!(
            "ai-launcher-shard-audit-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let s1 = base.join("Demo-00001-of-00002.gguf");
        std::fs::write(&s1, b"GGUF_FAKE").unwrap();
        let models = vec![LlamaModel {
            name: "Demo-ShardMissing".into(),
            path: s1.display().to_string(),
            engine: "llama".into(),
            port: "8095".into(),
            params: crate::model_store::ModelParams {
                ngl: "99".into(),
                ..Default::default()
            },
            ..Default::default()
        }];
        let issues = audit_models(&models, &[], Some(24.0), &[], "");
        assert!(issues
            .iter()
            .any(|i| i.model_name == "Demo-ShardMissing" && i.kind == ModelHealthKind::MissingModelFile));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_parse_total_vram_gb_kb_unit_and_estimate_fit_non_finite() {
        let kb = parse_total_vram_gb("512K/1048576K").expect("parse KB total vram");
        assert!((kb - 1.0).abs() < 1e-6, "1048576 KB should equal 1.0 GB, got {}", kb);
        let kb2 = parse_total_vram_gb("100 / 512 KB").expect("parse spaced KB");
        assert!((kb2 - (512.0 / (1024.0 * 1024.0))).abs() < 1e-9);
        assert_eq!(estimate_model_fit(1024 * 1024 * 1024, f64::NAN, false), None);
        assert_eq!(estimate_model_fit(1024 * 1024 * 1024, f64::INFINITY, true), None);
        assert_eq!(estimate_model_fit(1024 * 1024 * 1024, -1.0, false), None);
    }

    #[test]
    fn test_same_model_path_trims_before_canonicalize_and_autofix_preserves_port() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-r4-reg-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        if std::fs::create_dir_all(&base).is_err() {
            return;
        }
        let s1 = base.join("Inkling.strata");
        std::fs::write(&s1, b"STRATA_FAKE").unwrap();
        let raw_s1 = s1.display().to_string();
        assert!(same_model_path(&format!("  {}  ", raw_s1), &raw_s1));

        // StrataEngineMismatch 自动修复时，strata_profile.port 为空不应清空现有端口
        let mut models = vec![LlamaModel {
            name: "Inkling-KeepPort".into(),
            path: raw_s1,
            engine: "llama".into(),
            port: "8195".into(),
            strata_profile: Some(crate::model_store::EngineProfile {
                port: String::new(),
                params: crate::model_store::ModelParams {
                    ctx: "64k".into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        }];
        let issues = audit_models(&models, &[], Some(0.0), &[], "");
        let mismatch = issues
            .iter()
            .find(|i| i.kind == ModelHealthKind::StrataEngineMismatch)
            .expect("should detect StrataEngineMismatch");
        let active = std::collections::HashSet::new();
        let mut used = collect_used_ports(&models, &[], &[]);
        assert!(auto_fix_model_issue(&mut models, &active, &mut used, mismatch, ""));
        assert_eq!(models[0].engine, "strata");
        assert_eq!(models[0].port, "8195");
        assert_eq!(models[0].params.ctx, "64k");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_scan_dir_nested_gguf_and_strata_skips_companions() {
        let base = std::env::temp_dir().join(format!(
            "ai-launcher-scan-nested-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let sub_a = base.join("sub_a");
        let sub_b = base.join("sub_b");
        let sub_c = base.join("sub_c");
        if std::fs::create_dir_all(&sub_a).is_err()
            || std::fs::create_dir_all(&sub_b).is_err()
            || std::fs::create_dir_all(&sub_c).is_err()
        {
            return;
        }
        std::fs::write(sub_a.join("ModelA-Q4_K_M.gguf"), b"GGUF").unwrap();
        std::fs::write(sub_a.join("mmproj-ModelA-BF16.gguf"), b"GGUF").unwrap();
        std::fs::write(sub_b.join("ModelB-00001-of-00002.gguf"), b"GGUF").unwrap();
        std::fs::write(sub_b.join("ModelB-00002-of-00002.gguf"), b"GGUF").unwrap();
        std::fs::write(sub_b.join("ModelB-PLE.gguf"), b"GGUF").unwrap();
        std::fs::write(sub_b.join("ModelB-MTP.gguf"), b"GGUF").unwrap();
        std::fs::write(sub_b.join("trunk40-helper.gguf"), b"GGUF").unwrap();
        std::fs::write(sub_c.join("ModelC-SQ-20.strata"), b"STRATA").unwrap();
        std::fs::write(sub_c.join("ModelC-Vision.strata"), b"STRATA").unwrap();
        std::fs::write(sub_c.join("ModelC.strata.done"), b"DONE").unwrap();

        let got = collect_dropped_model_paths(vec![base.clone()]);
        let names: Vec<String> = got
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()))
            .collect();
        assert_eq!(
            names,
            vec![
                "ModelA-Q4_K_M.gguf".to_string(),
                "ModelB-00001-of-00002.gguf".to_string(),
                "ModelC-SQ-20.strata".to_string(),
            ]
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
