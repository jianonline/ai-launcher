//! system 模块单元测试。

use super::*;
use super::proc_gpu::{parse_macos_gpu_stats, parse_macos_ps, parse_macos_vm_stat, parse_windows_fallback_gpu, parse_windows_gpu_csv, resolve_linux_gpu_status, smooth_windows_gpu_util};
use super::strata::{infer_strata_root, parse_strata_version, version_from_dir};
use super::update_net::{extract_json_string, is_valid_firewall_port_range, json_path_num, json_path_str, parse_ifconfig_ipv4, parse_strata_feed_check, pick_platform_asset};

#[cfg(test)]
mod core_tests {
    use super::*;

    #[test]
    fn test_parse_strata_version() {
        // 应用版本在前，引擎 build 在括号里，两个都要报出来：
        // 引擎日志里写的是 0.1.69，设置页只显示 0.2.22 会让人以为对不上。
        let out = "strata 0.2.22 (build 0.1.69; python 3.12.15 at /home/x/.local/share/strata/components/control/0.1.69/python/bin/python3.12)";
        assert_eq!(parse_strata_version(out), "0.2.22 · 引擎 0.1.69");
        // 只有应用版本时照旧
        assert_eq!(parse_strata_version("strata 0.2.22"), "0.2.22");
        // 只有 build 时标出来
        assert_eq!(parse_strata_version("strata (build 0.1.69)"), "build 0.1.69");
        assert_eq!(parse_strata_version("nothing here"), "");
    }

    #[test]
    fn test_infer_strata_root() {
        // 模拟 ~/.local/share/strata/terminal/current/bin/strata
        let bin = "/home/x/.local/share/strata/terminal/current/bin/strata";
        let root = infer_strata_root(bin);
        assert_eq!(root, "/home/x/.local/share/strata");
    }

    #[test]
    fn test_json_path_and_version_from_dir() {
        // 目录名 -> 版本号
        assert_eq!(version_from_dir("0.1.70-windows-x86_64-cuda-cuda12"), "0.1.70");
        assert_eq!(version_from_dir("0.1.71-windows-x86_64-cuda-cuda13"), "0.1.71");

        // 模拟 `strata update --check --output json` 的关键片段
        let json = r#"{"schema_version":1,"ok":true,"feed":{"sequence":139,"channel":"stable"},"engine":{"installed":{"version":"0.1.70","platform":"windows-x86_64"},"offered":{"version":"0.1.70"},"reasons":[]},"control":{"installed":"0.1.70","offered":"0.1.70","status":"current"},"app":{"installed":null,"offered":"0.2.23","status":"unknown-installed"}}"#;
        assert_eq!(
            json_path_str(json, &["\"engine\"", "\"installed\"", "\"version\""]).as_deref(),
            Some("0.1.70")
        );
        assert_eq!(
            json_path_str(json, &["\"engine\"", "\"offered\"", "\"version\""]).as_deref(),
            Some("0.1.70")
        );
        assert_eq!(
            json_path_str(json, &["\"control\"", "\"installed\""]).as_deref(),
            Some("0.1.70")
        );
        assert_eq!(
            json_path_str(json, &["\"app\"", "\"offered\""]).as_deref(),
            Some("0.2.23")
        );
        assert_eq!(json_path_num(json, "\"sequence\""), Some(139));
    }

    #[test]
    fn test_parse_strata_feed_check_shape_engines() {
        let json = r#"{
            "schema_version": 1,
            "ok": true,
            "feed": {"sequence": 163, "channel": "stable"},
            "engine": {"installed": {"version": "0.1.84"}, "offered": {"version": "0.1.84"}},
            "shape_engines": [
                {"shape": "inkling2", "component": "strata-inkling", "title": "inkling2", "installed": "0.1.83", "offered": "0.1.83"},
                {"shape": "nemochonk", "component": "strata-nemochonk", "title": "NemoChonk-Nano-95B-A7B", "installed": "0.1.88", "offered": "0.1.88"},
                {"shape": "q4_lite", "component": "strata-q4-lite", "title": "Qwen4-35B-A3B", "installed": "0.1.84", "offered": "0.1.89"}
            ],
            "control": {"installed": "0.1.89", "offered": "0.1.89"},
            "app": {"installed": null, "offered": "0.2.37"}
        }"#;
        let parsed = parse_strata_feed_check(json).expect("应成功解析 shape_engines");
        assert_eq!(parsed.feed_sequence, 163);
        assert_eq!(parsed.engine_installed, "0.1.84");
        assert_eq!(parsed.engine_offered, "0.1.84");
        assert!(!parsed.engine_outdated());
        assert_eq!(parsed.shape_engines.len(), 3);
        let q4 = parsed
            .shape_engines
            .iter()
            .find(|s| s.shape == "q4_lite")
            .expect("应包含 q4_lite");
        assert_eq!(q4.title, "Qwen4-35B-A3B");
        assert_eq!(q4.installed, "0.1.84");
        assert_eq!(q4.offered, "0.1.89");
        assert!(q4.outdated());

        // 带前导告警文本 + 对象形式版本号时仍须完整解析 shape_engines
        let noisy = format!(
            "warning: feed mirror slow, retrying\n{}\n",
            json.replace("\"offered\": \"0.1.89\"", "\"offered\": {\"version\": \"0.1.90\"}")
        );
        let parsed2 = parse_strata_feed_check(&noisy).expect("应容忍前导非 JSON 行");
        assert_eq!(parsed2.shape_engines.len(), 3);
        let q4_2 = parsed2
            .shape_engines
            .iter()
            .find(|s| s.shape == "q4_lite")
            .unwrap();
        assert_eq!(q4_2.offered, "0.1.90");

        // Strata 0.2.46：withdrawn / 自动回滚无 offered 时仍须保留 status 与 note/reasons，且不误报 outdated
        let withdrawn_json = r#"{
            "schema_version": 1,
            "ok": true,
            "feed": {"sequence": 173, "channel": "stable"},
            "engine": {"installed": {"version": "0.1.97"}, "offered": {"version": "0.1.97"}},
            "shape_engines": [
                {"shape": "hy4", "component": "strata-hy4", "title": "Hy4.1-Flash", "installed": "0.1.95", "offered": null, "status": "none-for-this-pc", "reasons": ["Hy4.1-Flash 0.1.98 was withdrawn in the signed feed (crash)"]},
                {"shape": "glimmer", "component": "strata-glimmer", "title": "Muse-Glimmer", "installed": "0.1.94", "offered": "", "status": "current", "note": "previously failed unproven startup and was rolled back; waiting for a newer version."}
            ]
        }"#;
        let parsed3 = parse_strata_feed_check(withdrawn_json).expect("应保留 withdrawn/rollback 形状引擎条目");
        assert_eq!(parsed3.shape_engines.len(), 2);
        let hy4 = parsed3.shape_engines.iter().find(|s| s.shape == "hy4").unwrap();
        assert!(hy4.offered.is_empty());
        assert!(!hy4.outdated());
        assert!(hy4.note.contains("withdrawn"), "{}", hy4.note);
        let gl = parsed3.shape_engines.iter().find(|s| s.shape == "glimmer").unwrap();
        assert!(!gl.outdated());
        assert!(gl.note.contains("rolled back"), "{}", gl.note);

        // 前导非 JSON 日志含 `{...}`、无 `"offered"` 键、reasons[0] 为空串仍须完整解析
        let tricky = "warn: {\"hint\":\"ignore\"}\n{\"schema_version\":1,\"shape_engines\":[{\"shape\":\"hy4\",\"component\":\"strata-hy4\",\"installed\":\"0.1.95\",\"status\":\"none-for-this-pc\",\"reasons\":[\"\",\"withdrawn for crash\"]}]}";
        let parsed4 = parse_strata_feed_check(tricky).expect("应容忍前导含花括号日志且省略 offered 键");
        assert_eq!(parsed4.shape_engines.len(), 1);
        assert_eq!(parsed4.shape_engines[0].note, "withdrawn for crash");

        // 尾部非 JSON 日志含 `}` 仍须完整解析
        let trailing = "{\"schema_version\":1,\"shape_engines\":[{\"shape\":\"nemochonk\",\"component\":\"strata-nemochonk\",\"installed\":\"0.1.99\",\"offered\":\"0.1.99\",\"status\":\"current\"}]}\nwarn: {retry}";
        let parsed5 = parse_strata_feed_check(trailing).expect("应容忍尾部含右花括号日志");
        assert_eq!(parsed5.shape_engines.len(), 1);
        assert_eq!(parsed5.shape_engines[0].shape, "nemochonk");
    }

    #[test]
    fn test_extract_json_string() {
        let json = r#"{"url":"x","tag_name":"v0.2.22","name":"Strata 0.2.22"}"#;
        assert_eq!(extract_json_string(json, "tag_name"), Some("v0.2.22".to_string()));
        assert_eq!(extract_json_string(json, "name"), Some("Strata 0.2.22".to_string()));
        assert_eq!(extract_json_string(json, "nonexistent"), None);
    }

    #[test]
    fn test_version_sort_key_numeric() {
        assert!(version_sort_key("0.1.100-linux") > version_sort_key("0.1.99-linux"));
        assert!(version_sort_key("0.2.0") > version_sort_key("0.1.999"));
        assert!(version_sort_key("0.1.10") > version_sort_key("0.1.2"));
        assert!(is_newer_version("1.0.92", "1.0.91"));
        assert!(is_newer_version("v1.1.0", "1.0.99"));
        assert!(!is_newer_version("1.0.91", "1.0.91"));
        assert!(!is_newer_version("1.0.9", "1.0.10"));
    }

    #[test]
    fn test_pick_platform_asset() {
        let json = r#"{"tag_name":"v1.2.3","html_url":"https://github.com/jianonline/ai-launcher/releases/tag/v1.2.3","assets":[
            {"name":"ai-launcher","browser_download_url":"https://github.com/jianonline/ai-launcher/releases/download/v1.2.3/ai-launcher","size":13404760,"digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            {"name":"ai-launcher.exe","browser_download_url":"https://github.com/jianonline/ai-launcher/releases/download/v1.2.3/ai-launcher.exe","size":8020480,"digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
            {"name":"ai-launcher-macos-arm64.zip","browser_download_url":"https://github.com/jianonline/ai-launcher/releases/download/v1.2.3/ai-launcher-macos-arm64.zip","size":9123456,"digest":"sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}
        ]}"#;
        let root = serde_json::from_str(json).unwrap();
        let (name, url, size, digest) = pick_platform_asset(&root);
        if let Some(expected) = platform_asset_name() {
            assert_eq!(name.as_deref(), Some(expected));
            assert!(url.unwrap().contains(expected));
            assert!(size.unwrap() > 0);
            assert!(digest.unwrap().starts_with("sha256:"));
        } else {
            assert_eq!(name, None);
            assert_eq!(url, None);
        }
    }

    #[test]
    fn test_macos_parsers() {
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages active: 200000.\nPages wired down: 100000.\nPages occupied by compressor: 50000.\n";
        let (used, total) = parse_macos_vm_stat(vm, 16 * 1024 * 1024 * 1024).unwrap();
        assert_eq!(total, 16384);
        assert!(used > 5000 && used < 6000);

        let ps = "  123 llama-server /opt/homebrew/bin/llama-server --port 8092 -m /tmp/a b.gguf\n  456 python3 python3 -m serve.server\n  789 python3          python3 serve.py /Users/foo/model.gguf\n  790 python3 python3 /Users/foo/model.gguf\n  791 Google Chrome He /Applications/Google Chrome.app/Contents/MacOS/Google Chrome\n";
        let parsed = parse_macos_ps(ps);
        assert!(parsed.contains("123|llama-server|/opt/homebrew/bin/llama-server --port 8092 -m /tmp/a b.gguf\n"));
        assert!(parsed.contains("456|python3|python3 -m serve.server\n"));
        assert!(parsed.contains("789|python3|python3 serve.py /Users/foo/model.gguf\n"), "实际输出: {}", parsed);
        assert!(parsed.contains("790|python3|python3 /Users/foo/model.gguf\n"), "实际输出: {}", parsed);
        assert!(parsed.contains("791|Google Chrome He|/Applications/Google Chrome.app/Contents/MacOS/Google Chrome\n"), "实际输出: {}", parsed);

        let ifc = "lo0: flags=8049\n\tinet 127.0.0.1 netmask 0xff000000\nen0: flags=8863\n\tinet 192.168.1.68 netmask 0xffffff00\n\tinet 169.254.10.2 netmask 0xffff0000\n";
        assert_eq!(parse_ifconfig_ipv4(ifc), vec!["192.168.1.68".to_string()]);

        // Apple Silicon M4 ioreg IOAccelerator 真实输出解析（含 Metal In use system memory）
        let ioreg_m4 = r#"      "PerformanceStatistics" = {"In use system memory (driver)"=0,"Tiler Utilization %"=48,"Renderer Utilization %"=47,"Device Utilization %"=48,"In use system memory"=711294976}"#;
        assert_eq!(parse_macos_gpu_stats(ioreg_m4), (Some(48), None, Some(711294976)));
        let ioreg_dgpu = r#"      "PerformanceStatistics" = {"Renderer Utilization %"=62,"Temperature(C)"=58}"#;
        assert_eq!(parse_macos_gpu_stats(ioreg_dgpu), (Some(62), Some(58), None));
    }

    #[test]
    fn test_windows_gpu_csv_pstate_scaling_and_smoothing() {
        // Win11 空闲 P8（210 / 2520 MHz）时，36% 桌面/OpenGL 采样应折算为约 3%
        let p8 = "1024, 24576, 42, 36, P8, 210, 2520\n";
        let (vram, temp, util) = parse_windows_gpu_csv(p8).unwrap();
        assert_eq!(vram, "1.0 / 24.0 GB");
        assert_eq!(temp, Some(42.0));
        assert!((util.unwrap() - 3.0).abs() < 0.05);

        // 推理高负载 P2（2100 / 2520 MHz）时，98% 应保持原值不被折算压低
        let p2 = "18432, 24576, 71, 98, P2, 2100, 2520\n";
        let (_, _, util_p2) = parse_windows_gpu_csv(p2).unwrap();
        assert_eq!(util_p2, Some(98.0));

        // 多卡：0 号卡空闲 P8 36%（折算 3%），1 号卡推理 P0 92%，应取 92%
        let multi = "1024, 24576, 40, 36, P8, 210, 2520\n16384, 24576, 68, 92, P0, 2520, 2520\n";
        let (mv, mt, mu) = parse_windows_gpu_csv(multi).unwrap();
        assert_eq!(mv, "17.0 / 48.0 GB (2x)");
        assert_eq!(mt, Some(68.0));
        assert_eq!(mu, Some(92.0));

        // 4 列回退格式应兼容
        let fb = "2048, 8192, 55, 44\n";
        let (_, _, ufb) = parse_windows_gpu_csv(fb).unwrap();
        assert_eq!(ufb, Some(44.0));

        // 平滑：小幅波动做 EMA，大幅起停跳变立刻响应
        assert!((smooth_windows_gpu_util(Some(4.0), 14.0) - 10.0).abs() < 0.01);
        assert_eq!(smooth_windows_gpu_util(Some(4.0), 92.0), 92.0);
        assert_eq!(smooth_windows_gpu_util(None, 7.0), 7.0);
    }

    #[test]
    fn test_windows_fallback_gpu_parser() {
        let (vram, temp, util) = parse_windows_fallback_gpu("4096.0|16384.0|28.5\n").unwrap();
        assert_eq!(vram, "4.0 / 16.0 GB");
        assert_eq!(temp, None);
        assert_eq!(util, Some(28.5));

        let (vram2, _, util2) = parse_windows_fallback_gpu("-|8192|105.0").unwrap();
        assert_eq!(vram2, "- / 8.0 GB");
        assert_eq!(util2, Some(100.0));

        assert!(parse_windows_fallback_gpu("-|-|-").is_none());
        assert!(parse_windows_fallback_gpu("").is_none());
    }

    #[test]
    fn test_linux_gpu_sysfs_and_nvidia_fallback() {
        // AMD ROCm sysfs 有数据时优先采用 sysfs，不被 nvidia-smi 覆盖
        let amd = resolve_linux_gpu_status(
            ("12.0 / 24.0 GB".to_string(), "62°C".to_string(), "85%".to_string()),
            Some("1024, 24576, 40, 10, P8, 210, 2520\n"),
        );
        assert_eq!(amd.vram, "12.0 / 24.0 GB");
        assert_eq!(amd.temp, "62°C");
        assert_eq!(amd.util, "85%");

        // 无 AMD sysfs（"?", "-", "-"）时自动回退到 nvidia-smi CSV
        let nv = resolve_linux_gpu_status(
            ("?".to_string(), "-".to_string(), "-".to_string()),
            Some("18432, 24576, 71, 98, P2, 2100, 2520\n"),
        );
        assert_eq!(nv.vram, "18.0 / 24.0 GB");
        assert_eq!(nv.temp, "71°C");
        assert_eq!(nv.util, "98%");

        // 两者均不可用时返回默认占位符
        let none = resolve_linux_gpu_status(("?".to_string(), "-".to_string(), "-".to_string()), None);
        assert_eq!(none.vram, "-");
        assert_eq!(none.temp, "-");
        assert_eq!(none.util, "-");
    }

    #[test]
    fn test_pick_platform_asset_empty_only() {
        // 无匹配资产时返回 None，不 panic
        let empty = serde_json::from_str(r#"{"assets":[{"name":"other.bin"}]}"#).unwrap();
        let (name, url, size, digest) = pick_platform_asset(&empty);
        assert_eq!(name, None);
        assert_eq!(url, None);
        assert_eq!(size, None);
        assert_eq!(digest, None);
    }

    #[test]
    fn test_git_head_short_unicode_and_packed_refs() {
        // 唯一临时目录 + 失败时跳过（沙盒/权限受限环境）
        let tmp = std::env::temp_dir().join(format!(
            "ai-launcher-git-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
        if std::fs::create_dir_all(tmp.join(".git")).is_err() {
            eprintln!("skip: 临时目录不可用，跳过 git_head_short 测试");
            return;
        }
        // 探测写入：沙盒/权限受限环境下跳过而不是 panic
        let git_dir = tmp.join(".git");
        if std::fs::write(git_dir.join(".probe"), b"x").is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
            eprintln!("skip: 临时目录不可写，跳过 git_head_short 测试");
            return;
        }
        let _ = std::fs::remove_file(git_dir.join(".probe"));

        // 非 ASCII 损坏 HEAD 不得 panic，应返回 None
        std::fs::write(git_dir.join("HEAD"), "中文内容破坏字节边界").unwrap();
        assert_eq!(git_head_short(&tmp), None);

        // packed-refs 回退（无松散 refs/heads/main 文件）
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            git_dir.join("packed-refs"),
            "# pack-refs with: peeled fully-peeled\nabcdef1234567890abcdef1234567890abcdef12 refs/heads/main\n",
        )
        .unwrap();
        assert_eq!(git_head_short(&tmp).as_deref(), Some("abcdef1"));

        // comfyui_version 必须忽略 __version_info__ 并正确剥离行尾注释
        std::fs::write(
            tmp.join("comfyui_version.py"),
            "__version_info__ = (0, 3, 10)\n__version__ = \"0.3.10\"  # release\n",
        )
        .unwrap();
        assert_eq!(comfyui_version(&tmp.to_string_lossy()), "0.3.10");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}


#[cfg(test)]
mod strata_probe_tests {
    #[test]
    fn test_probe_strata() {
        let info = super::StrataInfo::probe_with_hint(None);
        println!("ROOT=[{}] VER=[{}] BIN=[{}]", info.root, info.version, info.bin);
    }

    #[test]
    fn test_json_escaped_quotes_and_noise() {
        let noisy = r#"prefix log line
{"tag_name": "v1.2.3-\"rc1\"", "nested": {"msg": "hello \"world\""}}"#;
        assert_eq!(
            super::extract_json_string(noisy, "tag_name").as_deref(),
            Some(r#"v1.2.3-"rc1""#)
        );
        assert_eq!(
            super::json_path_str(noisy, &["nested", "msg"]).as_deref(),
            Some(r#"hello "world""#)
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_run_stdout_timeout_kills_hung_command() {
        let t0 = std::time::Instant::now();
        let out = super::run_stdout_timeout(
            "sleep",
            &["5"],
            std::time::Duration::from_millis(120),
        );
        assert!(out.is_empty(), "超时命令应返回空字符串");
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(2),
            "应在超时后快速返回，实际 {:?}",
            t0.elapsed()
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_run_stdout_timeout_does_not_hang_on_grandchild() {
        let t0 = std::time::Instant::now();
        let out = super::run_stdout_timeout(
            "sh",
            &["-c", "sleep 5 & sleep 5"],
            std::time::Duration::from_millis(120),
        );
        assert!(out.is_empty(), "孙进程继承 stdout 时超时后也应立即返回空串");
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(2),
            "孙进程超时不应阻塞 reader.join()，实际 {:?}",
            t0.elapsed()
        );
    }

    #[test]
    fn test_proxy_rejects_injection_and_unicode_quotes() {
        let (ok1, _) = super::test_proxy("http://127.0.0.1:7890'; calc.exe");
        assert!(!ok1, "含空格和分号的恶意代理字符串必须被拒绝");
        let (ok2, _) = super::test_proxy("http://127.0.0.1:7890\u{2019}\nwhoami");
        assert!(!ok2, "含 Unicode 弯引号与换行的代理字符串必须被拒绝");
        let (ok3, _) = super::test_proxy("ftp://127.0.0.1:7890");
        assert!(!ok3, "非 http/https/socks5 协议必须被拒绝");
    }

    #[test]
    fn test_config_default_and_gpu_tf_format() {
        let cfg = crate::config::Config::default();
        assert!(cfg.comfy_pure);
        assert_eq!(cfg.lan_port_chat, "8090");
        assert_eq!(cfg.lan_port_strata, "8190");
        assert_eq!(cfg.lan_port_draw, "8091");
        assert_eq!(cfg.log_retention_days, 3);

        let v = crate::tf!("{} / {} GB 显存 / 驱动 {}", "RTX 4090", "24.0", "560.94");
        assert!(v.contains("RTX 4090"));
        assert!(v.contains("24.0 GB"));
        assert!(v.contains("560.94"));
        assert!(!v.contains("{:.1}"));
    }

    #[test]
    fn test_inspect_strata_engine_dir_and_display_names() {
        assert_eq!(super::strata_shape_display_name(""), "Qwen4 / Qwen3.8 / Qwen3.6 主引擎");
        assert_eq!(super::strata_shape_display_name("q4_lite"), "Qwen4-35B-A3B");
        assert_eq!(super::strata_shape_display_name("glimmer"), "Muse-Glimmer 1.5 30B (glimmer)");
        assert_eq!(super::strata_shape_display_name("inkling2"), "Inkling-2-Mini (inkling2)");
        assert_eq!(super::strata_shape_display_name("hy4"), "Hy4.1-Flash (hy4)");
        assert_eq!(super::strata_shape_display_name("ling32"), "Ling-3.2-Air (ling32)");
        assert_eq!(super::strata_shape_display_name("dsv41"), "DeepSeek-V4.1-Flash (dsv41)");
        assert_eq!(super::strata_shape_display_name("nemochonk"), "NemoChonk-Nano-95B-A7B (nemochonk)");
        assert!(super::is_known_strata_arch("nemochonk"));

        let td = std::env::temp_dir().join(format!("ai_launcher_steng_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        let pkg = td.join("0.1.77-windows-x86_64-cuda-cuda13");
        std::fs::create_dir_all(&pkg).unwrap();
        let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
        let vision_p = pkg.join(format!("strata-vision{}", exe_suffix));
        let main_p = pkg.join(format!("strata{}", exe_suffix));
        let q4_p = pkg.join(format!("strata-q4-lite{}", exe_suffix));
        std::fs::write(&vision_p, b"fake").unwrap();
        std::fs::write(&main_p, b"fake").unwrap();
        std::fs::write(&q4_p, b"fake").unwrap();
        #[cfg(not(target_os = "windows"))]
        {
            use std::os::unix::fs::PermissionsExt;
            for f in [&vision_p, &main_p, &q4_p] {
                let _ = std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755));
            }
        }
        std::fs::write(
            pkg.join("engine-component.json"),
            r#"{"id":"strata-q4-lite","version":"0.1.77","backend":"cuda","variant":"cuda13","shape":"q4_lite","entrypoint":"strata"}"#,
        )
        .unwrap();

        let eng = super::inspect_strata_engine_dir(&pkg, "").expect("应识别出 q4_lite 引擎");
        assert_eq!(eng.shape, "q4_lite");
        assert_eq!(eng.component_id, "strata-q4-lite");
        assert_eq!(eng.version, "0.1.77");
        assert_eq!(eng.backend, "cuda / cuda13");
        assert!(!eng.is_primary());
        assert_eq!(eng.programs.len(), 2, "必须排除 strata-vision，只保留推理引擎: {:?}", eng.programs);

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_find_latest_shape_engine_exe_prefers_manifest_version_and_shape_binary() {
        let td = std::env::temp_dir().join(format!(
            "ai-launcher-shape-latest-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&td);
        let shape_dir = td.join("shapes").join("q4_lite");
        let old_pkg = shape_dir.join("engine").join("0.1.77-cuda13");
        let new_pkg = shape_dir.join("engine").join("current-cuda12");
        std::fs::create_dir_all(&old_pkg).unwrap();
        std::fs::create_dir_all(&new_pkg).unwrap();

        let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
        let old_bin = old_pkg.join(format!("strata{}", exe_suffix));
        let new_bin = new_pkg.join(format!("strata-q4-lite{}", exe_suffix));
        std::fs::write(&old_bin, b"old").unwrap();
        std::fs::write(&new_bin, b"new").unwrap();
        #[cfg(not(target_os = "windows"))]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&old_bin, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::set_permissions(&new_bin, std::fs::Permissions::from_mode(0o755));
        }
        std::fs::write(
            old_pkg.join("engine-component.json"),
            r#"{"id":"strata-q4-lite","version":"0.1.77","shape":"q4_lite"}"#,
        )
        .unwrap();
        std::fs::write(
            new_pkg.join("engine-component.json"),
            r#"{"id":"strata-q4-lite","version":"0.1.79","shape":"q4_lite"}"#,
        )
        .unwrap();

        let picked = super::strata::find_latest_shape_engine_exe(&shape_dir, "q4_lite")
            .expect("应定位到 strata-q4-lite 分引擎");
        assert_eq!(picked, new_bin);

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_find_latest_main_engine_exe_prefers_manifest_version_and_entrypoint() {
        let td = std::env::temp_dir().join(format!(
            "ai-launcher-main-latest-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&td);
        let old_pkg = td.join("0.1.70-cuda12");
        let new_pkg = td.join("current");
        std::fs::create_dir_all(&old_pkg).unwrap();
        std::fs::create_dir_all(&new_pkg).unwrap();

        let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
        let old_bin = old_pkg.join(format!("strata{}", exe_suffix));
        let new_bin = new_pkg.join(format!("strata-main{}", exe_suffix));
        std::fs::write(&old_bin, b"old").unwrap();
        std::fs::write(&new_bin, b"new").unwrap();
        #[cfg(not(target_os = "windows"))]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&old_bin, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::set_permissions(&new_bin, std::fs::Permissions::from_mode(0o755));
        }
        std::fs::write(
            old_pkg.join("engine-component.json"),
            r#"{"id":"strata-engine","version":"0.1.70"}"#,
        )
        .unwrap();
        std::fs::write(
            new_pkg.join("engine-component.json"),
            format!(
                r#"{{"id":"strata-engine","version":"0.2.30","entrypoint":"strata-main{}"}}"#,
                exe_suffix
            ),
        )
        .unwrap();

        let picked = super::strata::find_latest_main_engine_exe(&td)
            .expect("应优先选中 manifest 版本更新且自定义入口的主引擎");
        assert_eq!(picked, new_bin);

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn test_gpu_parsers_ignore_non_finite_values() {
        assert!(super::proc_gpu::parse_windows_gpu_csv("NaN, inf, NaN, inf\n").is_none());
        let (vram, temp, util) =
            super::proc_gpu::parse_windows_gpu_csv("1024, 8192, NaN, inf\n").unwrap();
        assert_eq!(vram, "1.0 / 8.0 GB");
        assert_eq!(temp, None);
        assert_eq!(util, None);

        assert!(super::proc_gpu::parse_windows_fallback_gpu("NaN|inf|NaN").is_none());
        let (fv, _, fu) =
            super::proc_gpu::parse_windows_fallback_gpu("2048|8192|NaN").unwrap();
        assert_eq!(fv, "2.0 / 8.0 GB");
        assert_eq!(fu, None);
    }

    #[test]
    fn test_parse_extended_nvidia_csv() {
        let raw = "NVIDIA GeForce RTX 3080, 2662, 20480, 43, 45, P0, 1800, 2115, 44.2, 370.0, 31, 4, 8\n";
        let (vram, temp, util, ext) = super::proc_gpu::parse_extended_nvidia_csv(raw).unwrap();
        assert_eq!(vram, "2.6 / 20.0 GB");
        assert_eq!(temp, Some(43.0));
        assert_eq!(util, Some(45.0));
        assert_eq!(ext.gpu_name, "NVIDIA GeForce RTX 3080");
        assert_eq!(ext.clock_mhz, Some(1800));
        assert_eq!(ext.power_w, Some(44.2));
        assert_eq!(ext.power_limit_w, Some(370.0));
        assert_eq!(ext.fan_pct, Some(31));
        assert_eq!(ext.pcie_gen, Some(4));
        assert_eq!(ext.pcie_width, Some(8));

        let na = "NVIDIA Virtual GPU, 1024, 8192, 50, 20, P8, 210, 2100, [N/A], [N/A], [N/A], [N/A], [N/A]\n";
        let (v2, t2, u2, ext2) = super::proc_gpu::parse_extended_nvidia_csv(na).unwrap();
        assert_eq!(v2, "1.0 / 8.0 GB");
        assert_eq!(t2, Some(50.0));
        assert_eq!(u2, Some(2.0));
        assert_eq!(ext2.power_w, None);
        assert_eq!(ext2.fan_pct, None);
        assert_eq!(ext2.pcie_gen, None);
    }

    #[test]
    fn test_firewall_port_range_and_asset_url_validation() {
        assert!(super::is_valid_firewall_port_range("8080"));
        assert!(super::is_valid_firewall_port_range("8000-8099"));
        assert!(super::is_valid_firewall_port_range("8080,8090-8099,65535"));
        assert!(!super::is_valid_firewall_port_range(""));
        assert!(!super::is_valid_firewall_port_range("-"));
        assert!(!super::is_valid_firewall_port_range(","));
        assert!(!super::is_valid_firewall_port_range("8080-"));
        assert!(!super::is_valid_firewall_port_range("8090-8080"));
        assert!(!super::is_valid_firewall_port_range("0"));
        assert!(!super::is_valid_firewall_port_range("65536"));
        assert!(!super::is_valid_firewall_port_range("8080-8090-8100"));
        assert!(!super::is_valid_firewall_port_range("8080, "));

        if let Some(want) = super::platform_asset_name() {
            let bad = serde_json::json!({
                "assets": [{
                    "name": want,
                    "browser_download_url": "https://example.com/bad url\n--config"
                }]
            });
            let (name, url, _, _) = super::pick_platform_asset(&bad);
            assert_eq!(name, None);
            assert_eq!(url, None);
        }
    }

    #[test]
    fn test_linux_hybrid_igpu_nvidia_fallback_and_comma_gpu_name() {
        let nv_csv = "NVIDIA GeForce RTX 4090, 24GB, 4096, 24576, 61, 88, P0, 2520, 2610, 320.5, 450.0, 55, 4, 16";
        let (vram, temp, util, ext) =
            super::proc_gpu::parse_extended_nvidia_csv(nv_csv).expect("extended csv");
        assert_eq!(ext.gpu_name, "NVIDIA GeForce RTX 4090, 24GB");
        assert_eq!(vram, "4.0 / 24.0 GB");
        assert_eq!(temp, Some(61.0));
        assert_eq!(util, Some(88.0));
        assert_eq!(ext.pcie_gen, Some(4));
        assert_eq!(ext.pcie_width, Some(16));

        // 核显 hwmon 仅上报温度（vram="?"）时仍应优先回退到 NVIDIA 独显读数
        let st = super::proc_gpu::resolve_linux_gpu_status(
            ("?".to_string(), "42°C".to_string(), "-".to_string()),
            Some(nv_csv),
        );
        assert_eq!(st.vram, "4.0 / 24.0 GB");
        assert_eq!(st.temp, "61°C");
        assert_eq!(st.util, "88%");
        assert_eq!(st.ext.gpu_name, "NVIDIA GeForce RTX 4090, 24GB");
    }

    #[test]
    fn test_round10_proxy_empty_host_ifconfig_filter_and_annotated_comfy_version() {
        assert!(!super::test_proxy("http://user@/").0);
        assert!(!super::test_proxy("http://user@:7890").0);

        let ifc = "en0: flags=8863\n\tinet 0.0.0.0 netmask 0x0\n\tinet 224.0.0.1 netmask 0xf0000000\n\tinet 192.168.50.10 netmask 0xffffff00\n";
        assert_eq!(super::parse_ifconfig_ipv4(ifc), vec!["192.168.50.10".to_string()]);

        let td = std::env::temp_dir().join(format!("ai_launcher_comfy_ann_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&td);
        std::fs::write(td.join("comfyui_version.py"), "__version__: str = \"0.3.20\"\n").unwrap();
        assert_eq!(super::comfyui_version(&td.to_string_lossy()), "0.3.20");
        let _ = std::fs::remove_dir_all(&td);
    }
}
