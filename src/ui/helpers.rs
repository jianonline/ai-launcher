//! 通用 UI 控件、文件选择对话框、字体初始化与帧耗时调试工具。

use crate::*;

/// kdialog 是否可用：进程内只探测一次（每次弹对话框都 spawn 一个 --version 子进程太浪费）。
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn kdialog_available() -> bool {
    static KDDIALOG_OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KDDIALOG_OK.get_or_init(|| {
        crate::proc::hidden("kdialog").arg("--version").output().is_ok()
    })
}

/// macOS 原生文件/文件夹选择器（通过 osascript 调用 Finder 对话框）。
#[cfg(target_os = "macos")]
fn osascript_pick(script: &str) -> Option<String> {
    let out = crate::proc::hidden("osascript")
        .args(["-e", script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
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
    ui.add_sized([w, 22.0], te);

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

pub(crate) fn status_card(ui: &mut egui::Ui, label: &str, value: &str, color: egui::Color32) {
    let t = theme::Theme::from_ctx(ui.ctx());
    let (fill, stroke, label_color) = if t.dark {
        (
            egui::Color32::from_rgb(36, 39, 47),
            egui::Color32::from_rgb(58, 63, 75),
            t.text_weak,
        )
    } else {
        (
            egui::Color32::from_rgb(247, 248, 251),
            egui::Color32::from_rgb(231, 235, 242),
            t.text_weak,
        )
    };
    // 调用方常传 WHITE 或暗色系亮色，浅色主题下统一压深以保证白底对比度
    let value_color = if color == egui::Color32::WHITE {
        ui.visuals().strong_text_color()
    } else if !t.dark {
        egui::Color32::from_rgb(
            (color.r() as f32 * 0.62) as u8,
            (color.g() as f32 * 0.62) as u8,
            (color.b() as f32 * 0.62) as u8,
        )
    } else {
        color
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

/// 用系统文件选择器选脚本文件（Linux: kdialog/zenity，Windows: PowerShell）。
/// 走一个临时文件把 PowerShell 的结果取回来。
///
/// 之前直接把路径打在 stdout 上：GUI 进程没有控制台，PowerShell 会按系统 ANSI
/// 代码页（中文机器是 GBK）输出，Rust 这边按 UTF-8 解码就成了乱码，
/// 于是 `Path::exists()` 恒为 false —— 表现就是「选了文件但没导入」。
/// 现在让 PowerShell 自己用 UTF-8 写文件，Rust 读文件，中文路径不会再坏。
#[cfg(target_os = "windows")]
fn ps_pick(ps_body: &str) -> Option<String> {
    let out_file = std::env::temp_dir().join(format!("ai-launcher-pick-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&out_file);
    // PowerShell 单引号字符串是字面量：只需把单引号翻倍
    let lit = out_file.to_string_lossy().replace('\'', "''");
    let ps = ps_body.replace("@@OUT@@", &lit);
    let _ = crate::proc::hidden(crate::proc::sys_tool("powershell"))
        .args(["-NoProfile", "-STA", "-Command", &ps])
        .output();
    let text = std::fs::read_to_string(&out_file).ok();
    let _ = std::fs::remove_file(&out_file);
    let s = text?.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

pub(crate) fn pick_sh_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let filter = i18n::t("脚本与 Strata 配置 (*.bat;*.json)|*.bat;*.json|所有文件|*.*");
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = "{}"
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
        let prompt = i18n::t("导入脚本或 Strata 配置").replace('"', "'");
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let zf = format!("--file-filter={}", i18n::t("脚本与 Strata 配置 | *.sh *.bash *.json"));
        let (prog, args): (&str, Vec<&str>) = if kdialog_available() {
            ("kdialog", vec!["--getopenfilename", ".", "*.sh *.bash *.json"])
        } else {
            ("zenity", vec!["--file-selection", zf.as_str()])
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.exists() {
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

    public static string Pick(string title) {
        var dlg = (IFileDialog)new FileOpenDialog();
        uint opts;
        dlg.GetOptions(out opts);
        dlg.SetOptions(opts | 0x20u | 0x40u | 0x800u);
        dlg.SetTitle(title);
        dlg.SetOkButtonLabel("@@OK_BTN@@");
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
$p = [FolderPicker]::Pick("@@PICK_TITLE@@")
if ($p) { [IO.File]::WriteAllText('@@OUT@@', $p, (New-Object System.Text.UTF8Encoding($false))) }
"#;
        let ps = ps
            .replace("@@OK_BTN@@", i18n::t("选择此文件夹"))
            .replace("@@PICK_TITLE@@", i18n::t("选择目录（可直接在地址栏或「文件夹」框粘贴路径）"));
        let path = ps_pick(&ps)?;
        let p = std::path::PathBuf::from(path);
        if p.is_dir() { Some(p) } else { None }
    }

    #[cfg(target_os = "macos")]
    {
        let prompt = i18n::t("选择文件夹").replace('"', "'");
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
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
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
        let filter = i18n::t("模型文件 (*.gguf;*.strata)|*.gguf;*.strata|所有文件|*.*");
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = "{}"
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
        let prompt = i18n::t("添加模型").replace('"', "'");
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let zf = format!("--file-filter={}", i18n::t("模型文件 | *.gguf *.strata"));
        let (prog, args): (&str, Vec<&str>) = if kdialog_available() {
            ("kdialog", vec!["--getopenfilename", ".", "*.gguf *.strata"])
        } else {
            ("zenity", vec!["--file-selection", zf.as_str()])
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.exists() {
            Some(p)
        } else {
            None
        }
    }
}

/// 选择多模态视觉投影文件（支持 `.gguf` 与 `.strata`，允许从任意目录选取）。
pub(crate) fn pick_mmproj_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let filter = i18n::t("视觉投影文件 (*.gguf;*.strata)|*.gguf;*.strata|所有文件|*.*");
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = "{}"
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
        let prompt = i18n::t("选择视觉文件 (mmproj / .strata)").replace('"', "'");
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let zf = format!("--file-filter={}", i18n::t("视觉投影文件 | *.gguf *.strata"));
        let (prog, args): (&str, Vec<&str>) = if kdialog_available() {
            ("kdialog", vec!["--getopenfilename", ".", "*.gguf *.strata"])
        } else {
            ("zenity", vec!["--file-selection", zf.as_str()])
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.exists() {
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
        let filter = i18n::t("Strata 配置文件 (*.json)|*.json|所有文件|*.*");
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Filter = "{}"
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
        let prompt = i18n::t("选择 Strata 配置文件 (.json)").replace('"', "'");
        let script = format!("POSIX path of (choose file with prompt \"{}\")", prompt);
        let path = osascript_pick(&script)?;
        let p = std::path::PathBuf::from(path);
        if p.is_file() { Some(p) } else { None }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let zf = format!("--file-filter={}", i18n::t("Strata 配置文件 | *.json"));
        let (prog, args): (&str, Vec<&str>) = if kdialog_available() {
            ("kdialog", vec!["--getopenfilename", ".", "*.json"])
        } else {
            ("zenity", vec!["--file-selection", zf.as_str()])
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(path);
        if p.exists() {
            Some(p)
        } else {
            None
        }
    }
}

/// 带 4 秒 TTL 的文件存在性检查缓存（避免每帧在休眠机械盘/SMB 共享盘上重复 stat mmproj 路径）。
fn file_exists_cache_cell(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, bool)>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, (std::time::Instant, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn file_exists_cached(path: &str) -> bool {
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return false;
    }
    let cell = file_exists_cache_cell();
    let now = Instant::now();
    if let Ok(g) = cell.lock() {
        if let Some((at, exists)) = g.get(key) {
            if now.duration_since(*at) < Duration::from_secs(4) {
                return *exists;
            }
        }
    }
    let exists = std::path::Path::new(key).is_file();
    if let Ok(mut g) = cell.lock() {
        if g.len() >= 512 {
            g.retain(|_, (at, _)| now.duration_since(*at) < Duration::from_secs(4));
        }
        g.insert(key.to_string(), (now, exists));
    }
    exists
}

pub(crate) fn invalidate_file_exists_cache(path: &str) {
    let key = path.trim();
    if key.is_empty() {
        return;
    }
    if let Ok(mut g) = file_exists_cache_cell().lock() {
        g.remove(key);
    }
}

/// 带 4 秒 TTL 的路径存在性检查缓存（同时兼容文件与目录，如 Strata 0.2.29 的 `mtp-rt-blk40/` 与 `tokenizer/` 目录）。
pub(crate) fn path_exists_cached(path: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return false;
    }
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    if let Ok(g) = cell.lock() {
        if let Some((at, exists)) = g.get(key) {
            if now.duration_since(*at) < Duration::from_secs(4) {
                return *exists;
            }
        }
    }
    let exists = std::path::Path::new(key).exists();
    if let Ok(mut g) = cell.lock() {
        if g.len() >= 512 {
            g.retain(|_, (at, _)| now.duration_since(*at) < Duration::from_secs(4));
        }
        g.insert(key.to_string(), (now, exists));
    }
    exists
}

type ModelFileStatusMap = std::collections::HashMap<String, (std::time::Instant, bool, u64)>;

/// 异步后台缓存模型文件的存在性与字节大小（10 秒 TTL），避免侧边栏/模型库在 NAS 或机械盘上每帧同步 stat。
/// 首次尚未探测完时返回 `None`（UI 视作正常不误报红标），探测完成后返回 `Some((exists, file_size))`。
fn model_file_status_cell() -> &'static std::sync::Mutex<ModelFileStatusMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ModelFileStatusMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn model_file_status_cached(ctx: &egui::Context, path: &str) -> Option<(bool, u64)> {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return Some((false, 0));
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = model_file_status_cell();
    let now = Instant::now();
    let mut cached: Option<(bool, u64)> = None;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, exists, sz)) = g.get(key) {
            cached = Some((*exists, *sz));
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(key.to_string()))
            .unwrap_or(false);
        if start {
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let p = std::path::Path::new(&p_owned);
                let (exists, sz) = match std::fs::metadata(p) {
                    Ok(m) if m.is_file() => {
                        let total = total_model_file_size(p);
                        (true, if total > 0 { total } else { m.len() })
                    }
                    _ => (false, 0),
                };
                let ts = Instant::now();
                if let Ok(mut g) = model_file_status_cell().lock() {
                    if g.len() > 512 {
                        g.retain(|_, (t, _, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(p_owned.clone(), (ts, exists, sz));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&p_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

type ModelShardCacheMap = std::collections::HashMap<String, (std::time::Instant, Option<GgufShardStatus>)>;

fn model_shard_status_cell() -> &'static std::sync::Mutex<ModelShardCacheMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ModelShardCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_model_file_status_cache(path: &str) {
    let key = path.trim();
    if key.is_empty() {
        return;
    }
    if let Ok(mut g) = model_file_status_cell().lock() {
        g.remove(key);
    }
    if let Ok(mut g) = model_shard_status_cell().lock() {
        g.remove(key);
    }
    invalidate_gguf_meta_cache(key);
    invalidate_model_companions_cache(key);
    invalidate_file_exists_cache(key);
}

/// 解析分片 GGUF 文件名：`*-<idx>-of-<total>.gguf`，返回 `(prefix, idx, total, width, ext)`。
pub(crate) fn parse_gguf_shard_parts(name: &str) -> Option<(String, u32, u32, usize, String)> {
    let low = name.to_ascii_lowercase();
    let ext_idx = low.rfind(".gguf")?;
    if ext_idx + 5 != low.len() {
        return None;
    }
    let stem = &name[..ext_idx];
    let (before_of, total_str) = stem
        .rsplit_once("-of-")
        .or_else(|| stem.rsplit_once("-OF-"))?;
    if total_str.is_empty() || !total_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (prefix, idx_str) = before_of.rsplit_once('-')?;
    if idx_str.is_empty() || !idx_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let idx = idx_str.parse::<u32>().ok()?;
    let total = total_str.parse::<u32>().ok()?;
    if total <= 1 || total > 1024 {
        return None;
    }
    let width = idx_str.len().max(total_str.len());
    let ext = name[ext_idx..].to_string();
    Some((prefix.to_string(), idx, total, width, ext))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GgufShardStatus {
    pub(crate) total: u32,
    pub(crate) present: u32,
    pub(crate) missing: Vec<u32>,
}

/// 检查分片 GGUF（`*-00001-of-0000N.gguf`）同目录下 1..=N 全部分片是否完整。
pub(crate) fn check_gguf_shards(p: &std::path::Path) -> Option<GgufShardStatus> {
    let name = p.file_name().and_then(|n| n.to_str())?;
    let (prefix, _, total, width, ext) = parse_gguf_shard_parts(name)?;
    let dir = p.parent()?;
    let mut present = 0u32;
    let mut missing = Vec::new();
    for i in 1..=total {
        let shard_name = format!("{}-{:0width$}-of-{:0width$}{}", prefix, i, total, ext, width = width);
        if dir.join(shard_name).is_file() {
            present += 1;
        } else {
            missing.push(i);
        }
    }
    Some(GgufShardStatus {
        total,
        present,
        missing,
    })
}

/// 判断模型是否已通过 `--shard`（结构化字段或额外参数）挂载外部伴随分片（如 Qwen4 的 ngram/PLE 表）。
pub(crate) fn model_has_external_shard(m: &model_store::LlamaModel) -> bool {
    !m.params.shard.trim().is_empty()
        || m.params
            .extra
            .split_whitespace()
            .any(|t| t == "--shard" || t.starts_with("--shard="))
}

/// 文件名是否属于「常驻内存的查表类伴随文件」（N-gram 预测表 / PLE 逐层嵌入表），这类文件不占显存。
pub(crate) fn is_ram_table_companion_path(path: &str) -> bool {
    let name = std::path::Path::new(path.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name.contains("ngram") || name.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| t == "ple")
}

/// 估算真正占 GPU 显存的权重字节与常驻主机内存的查表字节：`(gpu_weight_bytes, host_ram_table_bytes)`。
/// 双分片 Qwen4 这类模型的第 2 分片（PLE / N-gram 表）与 `--ple-gguf` / `--ngram` / `--shard` 均只放内存，
/// 不再被重复累加为显存。`params` 传入当前生效（或编辑中）的参数。
pub(crate) fn estimate_gpu_weight_bytes(
    m: &model_store::LlamaModel,
    params: &model_store::ModelParams,
    total_disk_bytes: u64,
    file_size_of: impl Fn(&str) -> u64,
) -> (u64, u64) {
    let mut gpu_w = total_disk_bytes;
    let mut ram_tbl = 0u64;
    let mut shard1_norm = String::new();
    let mut shard2_norm = String::new();
    if let Some(fname) = std::path::Path::new(&m.path).file_name().and_then(|n| n.to_str()) {
        if let Some((prefix, _, total, width, ext)) = parse_gguf_shard_parts(fname) {
            if total == 2 {
                if let Some(dir) = std::path::Path::new(&m.path).parent() {
                    let mk = |i: u32| {
                        dir.join(format!("{}-{:0width$}-of-{:0width$}{}", prefix, i, total, ext, width = width))
                            .to_string_lossy()
                            .to_string()
                    };
                    let (p1, p2) = (mk(1), mk(2));
                    let (s1, s2) = (file_size_of(&p1), file_size_of(&p2));
                    shard1_norm = script::norm_path_cmp(&p1);
                    shard2_norm = script::norm_path_cmp(&p2);
                    if s1 > 0 && s2 > 0 {
                        let arch = m.arch.to_ascii_lowercase();
                        let named_ram = [&params.ple_gguf, &params.ngram]
                            .iter()
                            .any(|p| !p.trim().is_empty() && script::norm_path_cmp(p) == shard2_norm)
                            || (!params.ngram.trim().is_empty() && file_size_of(&params.ngram) == s2)
                            || (is_ram_table_companion_path(&params.shard)
                                && file_size_of(&params.shard) == s2);
                        let family_ram = (m.is_qwen4_like() || arch.contains("qwen3.8") || arch.contains("gemma4"))
                            && s2 > s1;
                        if named_ram || family_ram {
                            gpu_w = s1;
                            ram_tbl = s2;
                        }
                    }
                }
            }
        }
    }
    for p in [&params.ple_gguf, &params.ngram] {
        if !p.trim().is_empty() {
            ram_tbl = ram_tbl.max(file_size_of(p));
        }
    }
    let sh = params.shard.trim();
    if !sh.is_empty() {
        if is_ram_table_companion_path(sh) {
            ram_tbl = ram_tbl.max(file_size_of(sh));
        } else {
            let n = script::norm_path_cmp(sh);
            if n != shard1_norm && n != shard2_norm {
                gpu_w = gpu_w.saturating_add(file_size_of(sh));
            }
        }
    }
    (gpu_w, ram_tbl)
}

/// `--n-cpu-moe N`：前 N 层专家权重放内存，按 MoE 专家约占 78% 权重折算显存权重。
pub(crate) fn apply_moe_cpu_offload_weight(gpu_weight_bytes: u64, n_cpu_moe: &str, block_count: u64) -> u64 {
    let n = n_cpu_moe.trim().parse::<u64>().unwrap_or(0);
    if n == 0 || block_count == 0 {
        return gpu_weight_bytes;
    }
    let ratio = (n.min(block_count) as f64 / block_count as f64) * 0.78;
    (gpu_weight_bytes as f64 * (1.0 - ratio)) as u64
}

/// Strata `kv-resident`：只有常驻 token 的 KV 占显存，其余流式放内存。
pub(crate) fn effective_kv_vram_tokens(is_strata: bool, ctx_tokens: u64, kv_resident: &str) -> u64 {
    if !is_strata {
        return ctx_tokens;
    }
    let r = script::ctx_label_tokens(kv_resident)
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| kv_resident.trim().parse::<u64>().ok())
        .unwrap_or(0);
    if r > 0 && r < ctx_tokens {
        r
    } else {
        ctx_tokens
    }
}

/// 缓存单个文件的字节大小（10 秒 TTL），供显存估算计入 `--mmproj` / `--shard` / `--ple-gguf` / `--ngram` 体积。
pub(crate) fn file_size_cached(path: &str) -> u64 {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return 0;
    }
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, u64)>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    if let Ok(g) = cell.lock() {
        if let Some(&(at, sz)) = g.get(key) {
            if now.duration_since(at) < Duration::from_secs(10) {
                return sz;
            }
        }
    }
    let sz = match std::fs::metadata(key) {
        Ok(m) if m.is_file() => m.len(),
        Ok(m) if m.is_dir() => std::fs::read_dir(key)
            .ok()
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| e.metadata().ok())
                    .filter(|em| em.is_file())
                    .map(|em| em.len())
                    .fold(0u64, u64::saturating_add)
            })
            .unwrap_or(0),
        _ => 0,
    };
    if let Ok(mut g) = cell.lock() {
        if g.len() > 256 {
            g.retain(|_, (t, _)| now.duration_since(*t) < Duration::from_secs(60));
        }
        g.insert(key.to_string(), (now, sz));
    }
    sz
}

/// 格式化缺失分片编号列表（如 `00002, 00004`），超过 4 个时折叠显示。
pub(crate) fn format_missing_shards(missing: &[u32]) -> String {
    let mut parts: Vec<String> = missing.iter().take(4).map(|n| format!("{:05}", n)).collect();
    if missing.len() > 4 {
        parts.push(format!("+{}…", missing.len() - 4));
    }
    parts.join(", ")
}

/// 异步后台缓存分片 GGUF 完整性检查（10 秒 TTL；非分片模型零开销直接返回 `None`）。
pub(crate) fn model_shard_status_cached(ctx: &egui::Context, path: &str) -> Option<GgufShardStatus> {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return None;
    }
    let name = std::path::Path::new(key).file_name().and_then(|n| n.to_str())?;
    parse_gguf_shard_parts(name)?;
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = model_shard_status_cell();
    let now = Instant::now();
    let mut cached: Option<GgufShardStatus> = None;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, st)) = g.get(key) {
            cached = st.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(key.to_string()))
            .unwrap_or(false);
        if start {
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let st = check_gguf_shards(std::path::Path::new(&p_owned));
                let ts = Instant::now();
                if let Ok(mut g) = model_shard_status_cell().lock() {
                    if g.len() > 256 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(p_owned.clone(), (ts, st));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&p_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

/// 计算模型文件的总字节数：对于分片 GGUF（如 `model-00001-of-00004.gguf`），自动累加同目录全部 `00001..=NNNNN` 分片大小。
pub(crate) fn total_model_file_size(p: &std::path::Path) -> u64 {
    let Ok(meta) = std::fs::metadata(p) else {
        return 0;
    };
    if !meta.is_file() {
        return 0;
    }
    let single = meta.len();
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return single;
    };
    let Some((prefix, _, total, width, ext)) = parse_gguf_shard_parts(name) else {
        return single;
    };
    let Some(dir) = p.parent() else {
        return single;
    };
    let mut sum = 0u64;
    for i in 1..=total {
        let shard_name = format!("{}-{:0width$}-of-{:0width$}{}", prefix, i, total, ext, width = width);
        let shard_path = dir.join(shard_name);
        if let Ok(sm) = std::fs::metadata(&shard_path) {
            if sm.is_file() {
                sum = sum.saturating_add(sm.len());
            }
        }
    }
    if sum > 0 { sum } else { single }
}

type SiblingMmprojMap = std::collections::HashMap<String, (std::time::Instant, Vec<String>)>;

/// 异步后台缓存同目录可用视觉投影文件列表（10 秒 TTL），供详情页「快速切换视觉」菜单使用。
pub(crate) fn sibling_mmproj_cached(ctx: &egui::Context, model_path: &str) -> Vec<String> {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = model_path.trim();
    if key.is_empty() {
        return Vec::new();
    }
    static CACHE: OnceLock<Mutex<SiblingMmprojMap>> = OnceLock::new();
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let mut cached: Vec<String> = Vec::new();
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, list)) = g.get(key) {
            cached = list.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(key.to_string()))
            .unwrap_or(false);
        if start {
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let list = script::find_all_mmproj(&p_owned);
                let ts = Instant::now();
                if let Ok(mut g) = cell.lock() {
                    if g.len() > 256 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(p_owned.clone(), (ts, list));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&p_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

type GgufMetaCacheMap = std::collections::HashMap<String, (std::time::Instant, Option<script::GgufMeta>)>;

fn gguf_meta_cache_cell() -> &'static std::sync::Mutex<GgufMetaCacheMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<GgufMetaCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_gguf_meta_cache(path: &str) {
    let key = path.trim();
    if key.is_empty() {
        return;
    }
    if let Ok(mut g) = gguf_meta_cache_cell().lock() {
        g.remove(key);
    }
}

/// 异步后台缓存 GGUF 头部元数据（30 秒 TTL），避免详情页每帧同步解析文件头。
pub(crate) fn gguf_meta_cached(ctx: &egui::Context, path: &str) -> Option<script::GgufMeta> {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() || script::is_strata_file(key) {
        return None;
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = gguf_meta_cache_cell();
    let now = Instant::now();
    let mut cached: Option<script::GgufMeta> = None;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, meta)) = g.get(key) {
            cached = meta.clone();
            if now.duration_since(*at) < Duration::from_secs(30) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(key.to_string()))
            .unwrap_or(false);
        if start {
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let meta = script::read_gguf_meta(&p_owned);
                let ts = Instant::now();
                if let Ok(mut g) = cell.lock() {
                    if g.len() > 256 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(120));
                    }
                    g.insert(p_owned.clone(), (ts, meta));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&p_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

type ModelCompanionsCacheMap = std::collections::HashMap<String, (std::time::Instant, script::ModelCompanions)>;

fn model_companions_cache_cell() -> &'static std::sync::Mutex<ModelCompanionsCacheMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ModelCompanionsCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_model_companions_cache(path: &str) {
    let key = path.trim();
    if key.is_empty() {
        return;
    }
    if let Ok(mut g) = model_companions_cache_cell().lock() {
        g.remove(key);
    }
}

/// 异步后台缓存同目录 Qwen4 / Strata 伴随组件（PLE、MTP、N-gram、Tokenizer，10 秒 TTL）。
pub(crate) fn model_companions_cached(ctx: &egui::Context, model_path: &str) -> script::ModelCompanions {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = model_path.trim();
    if key.is_empty() {
        return script::ModelCompanions::default();
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = model_companions_cache_cell();
    let now = Instant::now();
    let mut cached = script::ModelCompanions::default();
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, comp)) = g.get(key) {
            cached = comp.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(key.to_string()))
            .unwrap_or(false);
        if start {
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let comp = script::find_model_companions(&p_owned);
                let ts = Instant::now();
                if let Ok(mut g) = model_companions_cache_cell().lock() {
                    if g.len() > 256 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(p_owned.clone(), (ts, comp));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&p_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

type MatchedStrataCfgMap = std::collections::HashMap<String, (std::time::Instant, Option<std::path::PathBuf>)>;

fn matched_strata_cfg_cell() -> &'static std::sync::Mutex<MatchedStrataCfgMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<MatchedStrataCfgMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_matched_strata_cfg_cache() {
    script::invalidate_strata_config_match_cache();
    if let Ok(mut g) = matched_strata_cfg_cell().lock() {
        g.clear();
    }
}

/// 异步后台缓存模型关联的本机已安装 `strata-*.json`（15 秒 TTL），避免详情/调参页每帧扫盘。
pub(crate) fn matched_strata_cfg_cached(
    ctx: &egui::Context,
    model_path: &str,
    strata_bin: &str,
) -> Option<std::path::PathBuf> {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let mp = model_path.trim();
    if mp.is_empty() {
        return None;
    }
    let key = format!("{}|{}", mp, strata_bin.trim());
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = matched_strata_cfg_cell();
    let now = Instant::now();
    let mut cached: Option<std::path::PathBuf> = None;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, res)) = g.get(&key) {
            cached = res.clone();
            if now.duration_since(*at) < Duration::from_secs(15) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(key.clone()))
            .unwrap_or(false);
        if start {
            let mp_owned = mp.to_string();
            let sb_owned = strata_bin.trim().to_string();
            let k_owned = key;
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let res = script::find_installed_strata_config_for_model(&mp_owned, &sb_owned);
                let ts = Instant::now();
                if let Ok(mut g) = matched_strata_cfg_cell().lock() {
                    if g.len() > 128 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(k_owned.clone(), (ts, res));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&k_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

type StrataCfgCompanionsMap = std::collections::HashMap<String, (std::time::Instant, Vec<(String, String, bool)>)>;

fn strata_cfg_companions_cell() -> &'static std::sync::Mutex<StrataCfgCompanionsMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<StrataCfgCompanionsMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_strata_cfg_companions_cache(cfg_path: &std::path::Path) {
    let key = cfg_path.display().to_string();
    if let Ok(mut g) = strata_cfg_companions_cell().lock() {
        g.remove(&key);
    }
}

/// 异步后台缓存 Strata 运行配置 JSON 中关联的组件与存在状态（10 秒 TTL），避免详情页每帧同步读盘。
pub(crate) fn strata_cfg_companions_cached(
    ctx: &egui::Context,
    cfg_path: &std::path::Path,
) -> Vec<(String, String, bool)> {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = cfg_path.display().to_string();
    if key.is_empty() {
        return Vec::new();
    }
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = strata_cfg_companions_cell();
    let now = Instant::now();
    let mut cached: Vec<(String, String, bool)> = Vec::new();
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, list)) = g.get(&key) {
            cached = list.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(key.clone()))
            .unwrap_or(false);
        if start {
            let p_owned = cfg_path.to_path_buf();
            let k_owned = key.clone();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let list = script::load_strata_config_companions(&p_owned);
                let ts = Instant::now();
                if let Ok(mut g) = strata_cfg_companions_cell().lock() {
                    if g.len() > 128 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(k_owned.clone(), (ts, list));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&k_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

pub(crate) fn companion_display_label(label: &str) -> &str {
    match label {
        "模型" | "主模型" => i18n::t("模型"),
        "视觉" => i18n::t("视觉"),
        "分片2" => i18n::t("分片2"),
        other => other,
    }
}

/// 同步校验单个脚本的外部引用是否有效（脚本文件、主模型、Strata 运行配置、视觉/分片伴随文件）。
/// 返回 `None` 表示健康，`Some(原因)` 表示已失效。
pub(crate) fn check_script_health(path: &std::path::Path, kind: script::ScriptKind) -> Option<String> {
    if !path.is_file() {
        return Some(i18n::t("脚本文件已缺失").to_string());
    }
    let content = script::read_script_text(path).unwrap_or_default();
    let parent = path.parent();
    match kind {
        script::ScriptKind::Strata => {
            if let Some(cfg) = parent.and_then(|d| script::strata_run_config_path(&content, d)) {
                if !cfg.is_file() {
                    return Some(crate::tf!("Strata 运行配置缺失：{}", cfg.display()));
                }
                let vis_enabled = script::load_strata_vision_from_config(&cfg)
                    .map(|v| v.enabled)
                    .unwrap_or(true);
                let mtp_off = script::load_strata_extra_from_config(&cfg)
                    .is_some_and(|e| e.qwen4_mtp_mode.eq_ignore_ascii_case("off"));
                for (label, cpath, exists) in script::load_strata_config_companions(&cfg) {
                    if exists {
                        continue;
                    }
                    if label == "视觉" && !vis_enabled {
                        continue;
                    }
                    if label == "MTP" && mtp_off {
                        continue;
                    }
                    let disp = companion_display_label(&label);
                    return Some(crate::tf!("Strata 配置组件缺失（{}）：{}", disp, cpath));
                }
            } else if let Some(mp) = script::extract_model_path_in(&content, parent) {
                let low = mp.to_ascii_lowercase();
                let looks_path = mp.contains('/')
                    || mp.contains('\\')
                    || low.ends_with(".gguf")
                    || low.ends_with(".strata");
                if looks_path
                    && !mp.contains('%')
                    && !mp.contains('$')
                    && !std::path::Path::new(&mp).is_file()
                {
                    return Some(crate::tf!("模型文件缺失：{}", mp));
                }
            }
        }
        script::ScriptKind::Llama => {
            if let Some(mp) = script::extract_model_path_in(&content, parent) {
                if !mp.contains('%') && !mp.contains('$') && !std::path::Path::new(&mp).is_file() {
                    return Some(crate::tf!("模型文件缺失：{}", mp));
                }
            }
            let tp = script::TuneParams::from_content_in(&content, parent);
            if tp.vision != "off" {
                let mm = tp.mmproj.trim();
                if !mm.is_empty()
                    && !mm.contains('%')
                    && !mm.contains('$')
                    && !std::path::Path::new(mm).is_file()
                {
                    return Some(crate::tf!("视觉文件缺失：{}", mm));
                }
            }
            let sh = tp.shard.trim();
            if !sh.is_empty()
                && !sh.contains('%')
                && !sh.contains('$')
                && !std::path::Path::new(sh).is_file()
            {
                return Some(crate::tf!("伴随分片 (--shard) 缺失：{}", sh));
            }
        }
        _ => {}
    }
    None
}

type ScriptHealthMap = std::collections::HashMap<std::path::PathBuf, (std::time::Instant, Option<String>)>;

fn script_health_cache_cell() -> &'static std::sync::Mutex<ScriptHealthMap> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<ScriptHealthMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn invalidate_script_health_cache(path: &std::path::Path) {
    if let Ok(mut g) = script_health_cache_cell().lock() {
        g.remove(path);
    }
}

/// 异步后台缓存脚本健康状态（10 秒 TTL），避免侧边栏与详情页每帧同步读盘。
pub(crate) fn script_health_cached(
    ctx: &egui::Context,
    path: &std::path::Path,
    kind: script::ScriptKind,
) -> Option<String> {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static IN_FLIGHT: OnceLock<Mutex<HashSet<std::path::PathBuf>>> = OnceLock::new();
    let cell = script_health_cache_cell();
    let now = Instant::now();
    let mut cached: Option<String> = None;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, res)) = g.get(path) {
            cached = res.clone();
            if now.duration_since(*at) < Duration::from_secs(10) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(path.to_path_buf()))
            .unwrap_or(false);
        if start {
            let p_owned = path.to_path_buf();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let res = check_script_health(&p_owned, kind);
                let ts = Instant::now();
                if let Ok(mut g) = script_health_cache_cell().lock() {
                    if g.len() > 256 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(p_owned.clone(), (ts, res));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&p_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
}

type InnerLogTailMap = std::collections::HashMap<String, (std::time::Instant, String)>;

/// 异步后台缓存内层引擎日志尾部（5 秒 TTL），供 Strata 崩溃诊断横幅折叠预览而零 UI 阻塞。
pub(crate) fn inner_log_tail_cached(ctx: &egui::Context, path: &str, max_lines: usize) -> Option<String> {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    let key = path.trim();
    if key.is_empty() {
        return None;
    }
    static CACHE: OnceLock<Mutex<InnerLogTailMap>> = OnceLock::new();
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let mut cached: Option<String> = None;
    let mut stale = true;
    if let Ok(g) = cell.lock() {
        if let Some((at, text)) = g.get(key) {
            cached = Some(text.clone());
            if now.duration_since(*at) < Duration::from_secs(5) {
                stale = false;
            }
        }
    }
    if stale {
        let flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
        let start = flight
            .lock()
            .map(|mut s| s.insert(key.to_string()))
            .unwrap_or(false);
        if start {
            let p_owned = key.to_string();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let tail = script::read_tail_lines(std::path::Path::new(&p_owned), max_lines);
                let ts = Instant::now();
                if let Ok(mut g) = cell.lock() {
                    if g.len() > 64 {
                        g.retain(|_, (t, _)| ts.duration_since(*t) < Duration::from_secs(60));
                    }
                    g.insert(p_owned.clone(), (ts, tail));
                }
                if let Ok(mut s) = flight.lock() {
                    s.remove(&p_owned);
                }
                ctx2.request_repaint();
            });
        }
    }
    cached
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

/// 选择保存配置备份 JSON 文件的目标路径。
pub(crate) fn pick_save_backup_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let filter = i18n::t("备份文件 (*.json)|*.json|所有文件|*.*");
        let ps = format!(
            r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.SaveFileDialog
$d.Filter = "{}"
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
        let prompt = i18n::t("导出配置备份").replace('"', "'");
        let script = format!(
            "POSIX path of (choose file name with prompt \"{}\" default name \"ai-launcher-backup.json\")",
            prompt
        );
        let path = osascript_pick(&script)?;
        Some(std::path::PathBuf::from(path))
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let zf = format!("--file-filter={}", i18n::t("备份文件 | *.json"));
        let (prog, args): (&str, Vec<&str>) = if kdialog_available() {
            ("kdialog", vec!["--getsavefilename", "ai-launcher-backup.json", "*.json"])
        } else {
            (
                "zenity",
                vec![
                    "--file-selection",
                    "--save",
                    "--confirm-overwrite",
                    "--filename=ai-launcher-backup.json",
                    zf.as_str(),
                ],
            )
        };
        let out = crate::proc::hidden(prog).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            None
        } else {
            Some(std::path::PathBuf::from(path))
        }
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

pub fn open_in_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        // 避免 `cmd /c start` 把 URL 中的 `&` / `|` / `^` 当作命令分隔符截断
        let _ = crate::proc::hidden(crate::proc::sys_tool("rundll32"))
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = crate::proc::hidden("open").arg(url).spawn();
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = crate::proc::hidden("xdg-open").arg(url).spawn();
    }
}

/// egui 的字体图集是「用到才光栅化」的：界面上第一次出现某个字时，那一帧要重新生成
/// 字体纹理并上传，表现为「切几次标签页就卡一下」。启动时把界面里会出现的字先排一遍版，
/// 之后就不会再有这种一次性卡顿。
pub(crate) fn warm_up_fonts(ctx: &egui::Context, extra: &[String]) {
    let mut sample = String::from(
        "详情调参日志速度模型库设置全部脚本删除选中导入脚本启动停止切换到此出图文件夹打开网页\
自动优改名保存修改参数清空检测本机环境数据目录绿色软件压缩包纯净模式不加会接管整个网页界面的\
插件第三方启动器时不受这里影响仍走自己局域网共享允许内其他设备访问服务监听对话绘图口放行防火\
墙刷新程序路径可指定各推理序的录根识别子包含留空则用默认值版本未选定后说明配置保存在项目文\
件号已停止运行中加载中显存温度端口状态调优额外上下文线程批并接受率草稿缓存预填解码速度\
共扫到个工作流生成为启动项扫描正在读取失败成功请先设置磁盘显存占用被进程需要重启才能生效\
詳情調參日誌設定啟動網路關於繁體中文日本語起動停止設定詳細調整ログモデル一覧韓国語실행중지설정상세로그",
    );
    for e in extra {
        sample.push_str(e);
    }
    let ids = [
        egui::FontId::proportional(11.0),
        egui::FontId::proportional(12.0),
        egui::FontId::proportional(13.0),
        egui::FontId::proportional(15.0),
        egui::FontId::proportional(17.0),
        egui::FontId::proportional(20.0),
        egui::FontId::monospace(11.0),
    ];
    ctx.fonts(|f| {
        for id in &ids {
            let _ = f.layout_no_wrap(sample.clone(), id.clone(), egui::Color32::WHITE);
        }
    });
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

pub(crate) fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    let mut loaded_paths: Vec<String> = Vec::new();
    let mut load_first = |name: &str, candidates: &[String]| {
        for path in candidates {
            if loaded_paths.iter().any(|p| p == path) {
                return;
            }
            if std::path::Path::new(path.as_str()).exists() {
                if let Ok(bytes) = std::fs::read(path) {
                    fonts
                        .font_data
                        .insert(name.to_owned(), egui::FontData::from_owned(bytes));
                    for family in [FontFamily::Proportional, FontFamily::Monospace] {
                        fonts
                            .families
                            .entry(family)
                            .or_default()
                            .push(name.to_owned());
                    }
                    loaded_paths.push(path.clone());
                    return;
                }
            }
        }
    };
    // 主 CJK 字体（覆盖简繁中文）+ 日文/韩文回退字体，避免切换多语言时出现方块字
    load_first("cjk", &cjk_font_candidates());
    load_first("cjk_jp", &jp_font_candidates());
    load_first("cjk_kr", &kr_font_candidates());
    ctx.set_fonts(fonts);
}

/// 各平台常见的中文字体路径（按优先级排列）。
fn cjk_font_candidates() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        [
            "msyh.ttc",   // 微软雅黑
            "msjh.ttc",   // 微软正黑体
            "msyhbd.ttc", // 微软雅黑 Bold
            "simhei.ttf", // 黑体
            "Deng.ttf",   // 等线
            "simsun.ttc", // 宋体
            "NotoSansCJKsc-Regular.otf",
        ]
        .iter()
        .map(|f| format!("{}\\Fonts\\{}", windir, f))
        .collect()
    }
    #[cfg(target_os = "macos")]
    {
        [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        [
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Light.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Medium.ttc",
            "/usr/share/fonts/sarasa-gothic/Sarasa-Regular.ttc",
            "/usr/share/fonts/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}

/// 日文回退字体候选。
fn jp_font_candidates() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        ["YuGothR.ttc", "meiryo.ttc", "msgothic.ttc"]
            .iter()
            .map(|f| format!("{}\\Fonts\\{}", windir, f))
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        [
            "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            "/System/Library/Fonts/Hiragino Sans W3.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/AquaKana.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        [
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}

/// 韩文回退字体候选。
fn kr_font_candidates() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        ["malgun.ttf", "gulim.ttc"]
            .iter()
            .map(|f| format!("{}\\Fonts\\{}", windir, f))
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        ["/System/Library/Fonts/AppleSDGothicNeo.ttc"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        [
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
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
        assert_eq!(ram, 20 * GB);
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
}
