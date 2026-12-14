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


/// 用系统文件选择器选脚本文件（Linux: kdialog/zenity，Windows: PowerShell）。
/// 走一个临时文件把 PowerShell 的结果取回来。
///
/// 之前直接把路径打在 stdout 上：GUI 进程没有控制台，PowerShell 会按系统 ANSI
/// 代码页（中文机器是 GBK）输出，Rust 这边按 UTF-8 解码就成了乱码，
/// 于是 `Path::exists()` 恒为 false —— 表现就是「选了文件但没导入」。
/// 现在让 PowerShell 自己用 UTF-8 写文件，Rust 读文件，中文路径不会再坏。
#[cfg(target_os = "windows")]
fn escape_ps_single(s: &str) -> String {
    s.replace(['\r', '\n'], " ").replace('\'', "''")
}

#[cfg(target_os = "windows")]
fn ps_pick(ps_body: &str) -> Option<String> {
    static PICK_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = PICK_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let out_file = std::env::temp_dir().join(format!(
        "ai-launcher-pick-{}-{}.txt",
        std::process::id(),
        seq
    ));
    let _ = std::fs::remove_file(&out_file);
    // PowerShell 单引号字符串是字面量：只需把单引号翻倍
    let lit = escape_ps_single(&out_file.to_string_lossy());
    let ps = ps_body.replace("@@OUT@@", &lit);
    let _ = crate::proc::hidden(crate::proc::sys_tool("powershell"))
        .args(["-NoProfile", "-STA", "-Command", &ps])
        .output();
    let text = std::fs::read_to_string(&out_file).ok();
    let _ = std::fs::remove_file(&out_file);
    let s = text?.trim_end_matches(['\r', '\n']).to_string();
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

pub(crate) fn pick_sh_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let filter = escape_ps_single(i18n::t("脚本与 Strata 配置 (*.bat;*.json)|*.bat;*.json|所有文件|*.*"));
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = '{}'
if ($d.ShowDialog() -eq 'OK') {{ [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }}
"#,
            filter
        );
        let path = ps_pick(&ps)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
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
            (
                "kdialog",
                vec![
                    "--getopenfilename".to_string(),
                    ".".to_string(),
                    "*.sh *.bash *.json".to_string(),
                ],
            )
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
        // 用 IFileOpenDialog + FOS_PICKFOLDERS 拉出 Vista 之后的「选择文件夹」对话框：
        // 带地址栏和底部「文件夹:」输入框，可以直接 Ctrl+V 粘贴路径。
        // FolderBrowserDialog 是旧式树状框，没有地址栏，没法粘贴。
        let ps = r#"
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class FolderPicker {
    [ComImport, Guid("42f85136-db7e-439c-85f1-e4075d135fc8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileDialog {
        [PreserveSig] int Show(IntPtr parent);
        void SetFileTypes(uint c, IntPtr p);
        void SetFileTypeIndex(uint i);
        void GetFileTypeIndex(out uint i);
        void Advise(IntPtr p, out uint c);
        void Unadvise(uint c);
        void SetOptions(uint fos);
        void GetOptions(out uint fos);
        void SetDefaultFolder(IntPtr psi);
        void SetFolder(IntPtr psi);
        void GetFolder(out IntPtr ppsi);
        void GetCurrentSelection(out IntPtr ppsi);
        void SetFileName([MarshalAs(UnmanagedType.LPWStr)] string n);
        void GetFileName([MarshalAs(UnmanagedType.LPWStr)] out string n);
        void SetTitle([MarshalAs(UnmanagedType.LPWStr)] string t);
        void SetOkButtonLabel([MarshalAs(UnmanagedType.LPWStr)] string t);
        void SetFileNameLabel([MarshalAs(UnmanagedType.LPWStr)] string l);
        void GetResult(out IntPtr ppsi);
    }

    [ComImport, Guid("DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7")]
    private class FileOpenDialog { }

    [ComImport, Guid("43826d1e-e718-42ee-bc55-a1e261c37bfe"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellItem {
        void BindToHandler(IntPtr pbc, ref Guid bhid, ref Guid riid, out IntPtr ppv);
        void GetParent(out IntPtr ppsi);
        void GetDisplayName(uint sigdn, [MarshalAs(UnmanagedType.LPWStr)] out string name);
    }

    public static string Pick(string title, string okBtn) {
        var dlg = (IFileDialog)new FileOpenDialog();
        uint opts;
        dlg.GetOptions(out opts);
        dlg.SetOptions(opts | 0x20u | 0x40u | 0x800u);
        dlg.SetTitle(title);
        dlg.SetOkButtonLabel(okBtn);
        if (dlg.Show(IntPtr.Zero) != 0) return null;
        IntPtr item;
        dlg.GetResult(out item);
        var shell = (IShellItem)Marshal.GetObjectForIUnknown(item);
        string path;
        shell.GetDisplayName(0x80058000u, out path);
        Marshal.Release(item);
        return path;
    }
}
"@
$p = [FolderPicker]::Pick('@@PICK_TITLE@@', '@@OK_BTN@@')
if ($p) { [IO.File]::WriteAllText('@@OUT@@', $p, (New-Object System.Text.UTF8Encoding($false))) }
"#;
        let ps = ps
            .replace("@@OK_BTN@@", &escape_ps_single(i18n::t("选择此文件夹")))
            .replace("@@PICK_TITLE@@", &escape_ps_single(i18n::t("选择目录（可直接在地址栏或「文件夹」框粘贴路径）")));
        let path = ps_pick(&ps)?;
        let p = std::path::PathBuf::from(path);
        if p.is_dir() { Some(p) } else { None }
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
        let filter = escape_ps_single(i18n::t("模型文件 (*.gguf;*.strata)|*.gguf;*.strata|所有文件|*.*"));
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = '{}'
if ($d.ShowDialog() -eq 'OK') {{ [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }}
"#,
            filter
        );
        let path = ps_pick(&ps)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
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
            (
                "kdialog",
                vec![
                    "--getopenfilename".to_string(),
                    ".".to_string(),
                    "*.gguf *.strata".to_string(),
                ],
            )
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

/// 用系统文件选择器多选 `.gguf` / `.strata` 模型；取消返回 `None`。
pub(crate) fn pick_model_files() -> Option<Vec<std::path::PathBuf>> {
    #[cfg(target_os = "windows")]
    {
        let filter = escape_ps_single(i18n::t(
            "模型文件 (*.gguf;*.strata)|*.gguf;*.strata|所有文件|*.*",
        ));
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Multiselect = $true
$d.Filter = '{}'
if ($d.ShowDialog() -eq 'OK') {{ [IO.File]::WriteAllText('@@OUT@@', ($d.FileNames -join [Environment]::NewLine), (New-Object System.Text.UTF8Encoding($false))) }}
"#,
            filter
        );
        let text = ps_pick(&ps)?;
        let paths: Vec<_> = text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)
            .filter(|p| crate::ui::library::is_supported_model_file(p))
            .collect();
        if paths.is_empty() { None } else { Some(paths) }
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = escape_applescript_str(i18n::t("添加模型"));
        let script = format!(
            "set chosenFiles to choose file with prompt \"{}\" with multiple selections allowed\nset output to \"\"\nrepeat with chosenFile in chosenFiles\nset output to output & POSIX path of chosenFile & linefeed\nend repeat\nreturn output",
            prompt
        );
        let text = osascript_pick(&script)?;
        let paths: Vec<_> = text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)
            .filter(|p| crate::ui::library::is_supported_model_file(p))
            .collect();
        if paths.is_empty() { None } else { Some(paths) }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let (prog, args): (&str, Vec<String>) = if kdialog_available() {
            ("kdialog", vec![
                "--getopenfilename".to_string(),
                ".".to_string(),
                "*.gguf *.strata".to_string(),
                "--multiple".to_string(),
                "--separate-output".to_string(),
            ])
        } else {
            let mut args = zenity_open_file_args(i18n::t("模型文件 | *.gguf *.strata"), i18n::t("所有文件"));
            args.push("--multiple".to_string());
            args.push("--separator=\n".to_string());
            ("zenity", args)
        };
        let out = crate::proc::hidden(prog).args(&args).output().ok()?;
        if !out.status.success() { return None; }
        let text = String::from_utf8_lossy(&out.stdout);
        let paths: Vec<_> = text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)
            .filter(|p| crate::ui::library::is_supported_model_file(p))
            .collect();
        if paths.is_empty() { None } else { Some(paths) }
    }
}

/// 选择多模态视觉投影文件（支持 `.gguf` 与 `.strata`，允许从任意目录选取）。
pub(crate) fn pick_mmproj_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let filter = escape_ps_single(i18n::t("视觉投影文件 (*.gguf;*.strata)|*.gguf;*.strata|所有文件|*.*"));
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = '{}'
if ($d.ShowDialog() -eq 'OK') {{ [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }}
"#,
            filter
        );
        let path = ps_pick(&ps)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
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
            (
                "kdialog",
                vec![
                    "--getopenfilename".to_string(),
                    ".".to_string(),
                    "*.gguf *.strata".to_string(),
                ],
            )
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
        let filter = escape_ps_single(i18n::t("Strata 配置文件 (*.json)|*.json|所有文件|*.*"));
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = '{}'
if ($d.ShowDialog() -eq 'OK') {{ [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }}
"#,
            filter
        );
        let path = ps_pick(&ps)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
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
            (
                "kdialog",
                vec![
                    "--getopenfilename".to_string(),
                    ".".to_string(),
                    "*.json".to_string(),
                ],
            )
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
        let filter = escape_ps_single(i18n::t("专家路由表 (*.bin)|*.bin|所有文件|*.*"));
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = '{}'
if ($d.ShowDialog() -eq 'OK') {{ [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }}
"#,
            filter
        );
        let path = ps_pick(&ps)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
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
            (
                "kdialog",
                vec![
                    "--getopenfilename".to_string(),
                    ".".to_string(),
                    "*.bin".to_string(),
                ],
            )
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
        let filter = escape_ps_single(i18n::t("图片文件 (*.png;*.jpg;*.jpeg;*.webp)|*.png;*.jpg;*.jpeg;*.webp;*.gif|所有文件|*.*"));
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = '{}'
if ($d.ShowDialog() -eq 'OK') {{ [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }}
"#,
            filter
        );
        let path = ps_pick(&ps)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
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
                vec![
                    "--getopenfilename".to_string(),
                    ".".to_string(),
                    "*.png *.jpg *.jpeg *.webp *.gif".to_string(),
                ],
            )
        } else {
            (
                "zenity",
                zenity_open_file_args(
                    i18n::t("图片文件 | *.png *.jpg *.jpeg *.webp *.gif"),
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
        let filter = escape_ps_single(i18n::t("备份文件 (*.json)|*.json|所有文件|*.*"));
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.SaveFileDialog
$d.Filter = '{}'
$d.FileName = "ai-launcher-backup.json"
if ($d.ShowDialog() -eq 'OK') {{ [IO.File]::WriteAllText('@@OUT@@', $d.FileName, (New-Object System.Text.UTF8Encoding($false))) }}
"#,
            filter
        );
        let path = ps_pick(&ps)?;
        Some(std::path::PathBuf::from(path))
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
                vec![
                    "--getsavefilename".to_string(),
                    "ai-launcher-backup.json".to_string(),
                    "*.json".to_string(),
                ],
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

#[cfg(test)]
mod dialog_args_tests {
    use super::{zenity_open_file_args, zenity_save_file_args};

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
}


#[cfg(all(test, target_os = "windows"))]
mod ps_tests {
    use super::ps_pick;

    /// 不弹窗，直接让 PowerShell 按 @@OUT@@ 约定写一个中文路径，验证读回来不坏。
    #[test]
    fn test_ps_pick_chinese_path() {
        // 沙盒/权限受限环境下临时文件可能写不了（PowerShell 也写不了）——跳过而不是失败
        let probe = std::env::temp_dir().join(format!("ai-launcher-pick-probe-{}.tmp", std::process::id()));
        if std::fs::write(&probe, b"x").is_err() {
            eprintln!("skip: 临时目录不可写，跳过 ps_pick 测试");
            return;
        }
        let _ = std::fs::remove_file(&probe);

        let ps = r#"
[IO.File]::WriteAllText('@@OUT@@', 'C:\Users\Test\传输\测试 01.bat', (New-Object System.Text.UTF8Encoding($false)))
"#;
        let got = ps_pick(ps);
        assert_eq!(got.as_deref(), Some(r"C:\Users\Test\传输\测试 01.bat"));
    }
}
