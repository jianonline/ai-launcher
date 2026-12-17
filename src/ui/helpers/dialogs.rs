//! 跨平台系统文件/文件夹选择对话框。

use crate::*;

/// kdialog 是否可用：进程内只探测一次（每次弹对话框都 spawn 一个 --version 子进程太浪费）。
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn kdialog_available() -> bool {
    static KDDIALOG_OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KDDIALOG_OK.get_or_init(|| {
        crate::proc::hidden("kdialog")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

/// macOS 原生文件/文件夹选择器（通过 osascript 调用 Finder 对话框）。
#[cfg(target_os = "macos")]
fn escape_applescript_str(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn osascript_pick(script: &str) -> Option<String> {
    let out = crate::proc::hidden("osascript")
        .args(["-e", script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}


#[cfg(any(test, all(not(target_os = "windows"), not(target_os = "macos"))))]
fn zenity_open_file_args(primary_filter: &str, all_files_label: &str) -> Vec<String> {
    vec![
        "--file-selection".to_string(),
        format!("--file-filter={}", primary_filter),
        format!("--file-filter={} | *", all_files_label),
    ]
}

/// Zenity 4.x（Ubuntu 24.04 / Fedora 39+ / Arch）已移除 `--confirm-overwrite`（GTK4 原生确认覆盖），
/// 继续传该参数会直接报未知选项退出导致无法导出备份；同时补上所有文件过滤器兼容大小写后缀。
#[cfg(any(test, all(not(target_os = "windows"), not(target_os = "macos"))))]
fn zenity_save_file_args(default_name: &str, primary_filter: &str, all_files_label: &str) -> Vec<String> {
    vec![
        "--file-selection".to_string(),
        "--save".to_string(),
        format!("--filename={}", default_name),
        format!("--file-filter={}", primary_filter),
        format!("--file-filter={} | *", all_files_label),
    ]
}

/// KDE kdialog 打开文件参数：除主后缀过滤外追加 `\n*` 全文件兜底，避免 Linux 区分大小写文件系统下无法选择大写后缀（如 `.GGUF`/`.JSON`）。
#[cfg(any(test, all(not(target_os = "windows"), not(target_os = "macos"))))]
fn kdialog_open_file_args(primary_patterns: &str) -> Vec<String> {
    vec![
        "--getopenfilename".to_string(),
        ".".to_string(),
        format!("{}\n*", primary_patterns),
    ]
}

/// KDE kdialog 保存文件参数：补上 `\n*` 全文件兜底。
#[cfg(any(test, all(not(target_os = "windows"), not(target_os = "macos"))))]
fn kdialog_save_file_args(default_name: &str, primary_patterns: &str) -> Vec<String> {
    vec![
        "--getsavefilename".to_string(),
        default_name.to_string(),
        format!("{}\n*", primary_patterns),
    ]
}

pub(crate) fn pick_sh_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .add_filter(i18n::t("脚本与 Strata 配置"), &["bat", "json"])
            .add_filter(i18n::t("所有文件"), &["*"])
            .pick_file()
            .filter(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("导入脚本或 Strata 配置"));
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            ("kdialog", kdialog_open_file_args("*.sh *.bash *.json"))
        } else {
            (
                "zenity",
                zenity_open_file_args(
                    i18n::t("脚本与 Strata 配置 | *.sh *.bash *.json"),
                    i18n::t("所有文件"),
                ),
            )
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    }
}

pub(crate) fn pick_directory() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        // 原生 Win32 IFileOpenDialog (FOS_PICKFOLDERS)，带现代地址栏、收藏夹与路径输入框，零子进程
        rfd::FileDialog::new()
            .set_title(i18n::t("选择文件夹"))
            .pick_folder()
            .filter(|p| p.is_dir())
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("选择文件夹"));
        let script = format!("POSIX path of (choose folder with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let trimmed = path.trim_end_matches('/');
        let p = std::path::PathBuf::from(if trimmed.is_empty() { "/" } else { trimmed });
        if p.is_dir() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, &[&str]) = if kdialog_available() {
            ("kdialog", &["--getexistingdirectory", "."])
        } else {
            ("zenity", &["--file-selection", "--directory"])
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_dir() {
            Some(p)
        } else {
            None
        }
    }
}

pub(crate) fn pick_gguf_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .add_filter(i18n::t("模型文件"), &["gguf", "strata"])
            .add_filter(i18n::t("所有文件"), &["*"])
            .pick_file()
            .filter(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        // macOS Finder 对未注册 UTI 的 .gguf/.strata 用 of type 过滤会变灰不可选，因此不加 of type
        let prompt = escape_applescript_str(i18n::t("添加模型"));
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            ("kdialog", kdialog_open_file_args("*.gguf *.strata"))
        } else {
            (
                "zenity",
                zenity_open_file_args(i18n::t("模型文件 | *.gguf *.strata"), i18n::t("所有文件")),
            )
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    }
}

/// 选择 DFlash2 投机草稿权重包（支持 Strata 0.2.33 `.df2p` / `.pack` 及 `.strata` / `.gguf`）。
pub(crate) fn pick_dflash_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .add_filter(i18n::t("DFlash2 权重包"), &["df2p", "pack", "strata", "gguf"])
            .add_filter(i18n::t("所有文件"), &["*"])
            .pick_file()
            .filter(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("选择 DFlash2 权重文件 (.df2p / .pack / .strata / .gguf)"));
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            (
                "kdialog",
                vec![
                    "--getopenfilename".into(),
                    ".".into(),
                    "*.df2p *.pack *.strata *.gguf|DFlash2".into(),
                ],
            )
        } else {
            (
                "zenity",
                vec![
                    "--file-selection".into(),
                    "--title=Select DFlash2 pack".into(),
                    "--file-filter=DFlash2 | *.df2p *.pack *.strata *.gguf".into(),
                ],
            )
        };
        let out = std::process::Command::new(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let p = std::path::PathBuf::from(s);
        if p.is_file() { Some(p) } else { None }
    }
}

/// 选择多模态视觉投影文件（支持 `.gguf` 与 `.strata`，允许从任意目录选取）。
pub(crate) fn pick_mmproj_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .add_filter(i18n::t("视觉投影文件"), &["gguf", "strata"])
            .add_filter(i18n::t("所有文件"), &["*"])
            .pick_file()
            .filter(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("选择视觉文件 (mmproj / .strata)"));
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            ("kdialog", kdialog_open_file_args("*.gguf *.strata"))
        } else {
            (
                "zenity",
                zenity_open_file_args(i18n::t("视觉投影文件 | *.gguf *.strata"), i18n::t("所有文件")),
            )
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    }
}

/// 选择 Strata 运行配置 JSON 文件（如 `strata-*.json`）。
pub(crate) fn pick_json_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .add_filter(i18n::t("Strata 配置文件"), &["json"])
            .add_filter(i18n::t("所有文件"), &["*"])
            .pick_file()
            .filter(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("选择 Strata 配置文件 (.json)"));
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            ("kdialog", kdialog_open_file_args("*.json"))
        } else {
            (
                "zenity",
                zenity_open_file_args(i18n::t("Strata 配置文件 | *.json"), i18n::t("所有文件")),
            )
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    }
}

/// 选择二进制路由表文件（如 `.bin` 专家路由配置）。
pub(crate) fn pick_bin_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .add_filter(i18n::t("专家路由表"), &["bin"])
            .add_filter(i18n::t("所有文件"), &["*"])
            .pick_file()
            .filter(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("选择专家路由表 (.bin)"));
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            ("kdialog", kdialog_open_file_args("*.bin"))
        } else {
            (
                "zenity",
                zenity_open_file_args(i18n::t("专家路由表 | *.bin"), i18n::t("所有文件")),
            )
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    }
}


/// 选择视觉测试图片（.png / .jpg / .jpeg / .webp / .gif）。
pub(crate) fn pick_image_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .add_filter(i18n::t("图片文件"), &["png", "jpg", "jpeg", "webp", "bmp", "gif"])
            .add_filter(i18n::t("所有文件"), &["*"])
            .pick_file()
            .filter(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("选择视觉测试图片"));
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            (
                "kdialog",
                kdialog_open_file_args("*.png *.jpg *.jpeg *.webp *.bmp *.gif"),
            )
        } else {
            (
                "zenity",
                zenity_open_file_args(
                    i18n::t("图片文件 | *.png *.jpg *.jpeg *.webp *.bmp *.gif"),
                    i18n::t("所有文件"),
                ),
            )
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }
}

/// 选择保存配置备份 JSON 文件的目标路径。
pub(crate) fn pick_save_backup_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .set_file_name("ai-launcher-backup.json")
            .add_filter(i18n::t("备份文件"), &["json"])
            .add_filter(i18n::t("所有文件"), &["*"])
            .save_file()
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("导出配置备份"));
        let script = format!(
            "POSIX path of (choose file name with prompt \"{}\" default name \"ai-launcher-backup.json\")",
            prompt
        );
        let path = osascript_pick(&script)?;
        Some(std::path::PathBuf::from(path))
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            (
                "kdialog",
                kdialog_save_file_args("ai-launcher-backup.json", "*.json"),
            )
        } else {
            (
                "zenity",
                zenity_save_file_args(
                    "ai-launcher-backup.json",
                    i18n::t("备份文件 | *.json"),
                    i18n::t("所有文件"),
                ),
            )
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            None
        } else {
            Some(std::path::PathBuf::from(path))
        }
    }
}

/// 选择任意单个文件（用于硬链接工具查询或选取源文件）。
pub(crate) fn pick_any_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .add_filter(i18n::t("所有文件"), &["*"])
            .add_filter(
                i18n::t("模型与伴随文件"),
                &["gguf", "strata", "json", "bin", "safetensors"],
            )
            .pick_file()
            .filter(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("选择文件"));
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            ("kdialog", kdialog_open_file_args("*"))
        } else {
            (
                "zenity",
                zenity_open_file_args(i18n::t("所有文件 | *"), i18n::t("所有文件")),
            )
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod dialog_args_tests {
    use super::{
        kdialog_open_file_args, kdialog_save_file_args, zenity_open_file_args,
        zenity_save_file_args,
    };

    #[test]
    fn test_zenity_args_avoid_zenity4_removed_flag_and_include_all_files_filter() {
        let open_args = zenity_open_file_args("模型文件 | *.gguf *.strata", "所有文件");
        assert!(open_args.iter().any(|a| a == "--file-selection"));
        assert!(open_args.iter().any(|a| a == "--file-filter=模型文件 | *.gguf *.strata"));
        assert!(open_args.iter().any(|a| a == "--file-filter=所有文件 | *"));

        let save_args =
            zenity_save_file_args("ai-launcher-backup.json", "备份文件 | *.json", "所有文件");
        assert!(save_args.iter().any(|a| a == "--save"));
        assert!(
            !save_args.iter().any(|a| a == "--confirm-overwrite"),
            "Zenity 4 已移除 --confirm-overwrite，传参会导致保存对话框直接失败"
        );
        assert!(save_args.iter().any(|a| a == "--file-filter=所有文件 | *"));
    }

    #[test]
    fn test_kdialog_args_include_all_files_fallback_for_case_sensitive_fs() {
        let open_args = kdialog_open_file_args("*.gguf *.strata");
        assert_eq!(open_args, vec!["--getopenfilename", ".", "*.gguf *.strata\n*"]);

        let save_args = kdialog_save_file_args("ai-launcher-backup.json", "*.json");
        assert_eq!(
            save_args,
            vec!["--getsavefilename", "ai-launcher-backup.json", "*.json\n*"]
        );
    }
}

