//! Windows 系统托盘常驻与右键菜单（非 Windows 平台为空实现）。
//! 零额外第三方依赖，直接通过 `windows-sys` 调用 Win32 `Shell_NotifyIconW` 与 `TrackPopupMenu`。

/// 托盘菜单发回主界面的指令。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum TrayCmd {
    Show,
    StopAll,
    Quit,
}

#[cfg(target_os = "windows")]
mod imp {
    use super::TrayCmd;
    use eframe::egui;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{mpsc, Arc, OnceLock};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW,
        PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
        TrackPopupMenu, TranslateMessage, IDI_APPLICATION, MF_SEPARATOR, MF_STRING, MSG,
        TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, WM_CLOSE, WM_DESTROY,
        WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_USER, WNDCLASSW,
    };

    const WM_TRAY_ICON: u32 = WM_USER + 0x41;
    const TRAY_UID: u32 = 1;
    const CMD_SHOW: u32 = 1001;
    const CMD_STOP_ALL: u32 = 1002;
    const CMD_QUIT: u32 = 1003;

    static TASKBAR_CREATED_MSG: std::sync::atomic::AtomicU32 =
        std::sync::atomic::AtomicU32::new(0);

    struct TraySink {
        tx: mpsc::Sender<TrayCmd>,
        ctx: egui::Context,
    }

    static SINK: OnceLock<std::sync::Mutex<Option<TraySink>>> = OnceLock::new();

    fn emit(cmd: TrayCmd) {
        if let Some(cell) = SINK.get() {
            let g = cell.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = g.as_ref() {
                let _ = s.tx.send(cmd);
                s.ctx.request_repaint();
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAY_ICON => {
                let ev = (lparam as u32) & 0xFFFF;
                if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                    emit(TrayCmd::Show);
                    return 0;
                }
                if ev == WM_RBUTTONUP {
                    let menu = CreatePopupMenu();
                    if !menu.is_null() {
                        let lbl_show = to_wide_null(crate::i18n::t("显示主窗口"));
                        let lbl_stop = to_wide_null(crate::i18n::t("停止全部运行中模型"));
                        let lbl_quit = to_wide_null(crate::i18n::t("退出程序"));
                        AppendMenuW(menu, MF_STRING, CMD_SHOW as usize, lbl_show.as_ptr());
                        AppendMenuW(menu, MF_STRING, CMD_STOP_ALL as usize, lbl_stop.as_ptr());
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                        AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, lbl_quit.as_ptr());

                        let mut pt = POINT { x: 0, y: 0 };
                        let _ = GetCursorPos(&mut pt);
                        SetForegroundWindow(hwnd);
                        let chosen = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
                            pt.x,
                            pt.y,
                            0,
                            hwnd,
                            std::ptr::null(),
                        ) as u32;
                        DestroyMenu(menu);
                        PostMessageW(hwnd, WM_NULL, 0, 0);
                        match chosen {
                            CMD_SHOW => emit(TrayCmd::Show),
                            CMD_STOP_ALL => emit(TrayCmd::StopAll),
                            CMD_QUIT => emit(TrayCmd::Quit),
                            _ => {}
                        }
                    }
                    return 0;
                }
                0
            }
            WM_CLOSE => {
                remove_icon(hwnd);
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                remove_icon(hwnd);
                PostQuitMessage(0);
                0
            }
            other => {
                let tb = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
                if tb != 0 && other == tb {
                    add_icon(hwnd);
                    return 0;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }

    unsafe fn add_icon(hwnd: HWND) {
        let hinst = GetModuleHandleW(std::ptr::null());
        // 优先取 exe 内嵌资源图标（winres ID=1，等价 MAKEINTRESOURCEW(1)），失败回落系统默认图标
        #[allow(clippy::manual_dangling_ptr)]
        let mut hicon = LoadIconW(hinst, 1usize as *const u16);
        if hicon.is_null() {
            hicon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_UID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = hicon;
        let tip = to_wide_null("AI Launcher");
        let copy_len = tip.len().min(nid.szTip.len());
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
        if copy_len > 0 {
            nid.szTip[copy_len - 1] = 0;
        }
        Shell_NotifyIconW(NIM_ADD, &nid);
    }

    unsafe fn remove_icon(hwnd: HWND) {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_UID;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }

    /// 第二个实例抢锁失败时调用：唤醒已运行（可能藏在托盘里）的主窗口。
    pub fn wake_existing_instance() {
        let class_name = to_wide_null("AiLauncherTrayWndClass");
        unsafe {
            let hwnd = FindWindowW(class_name.as_ptr(), std::ptr::null());
            if !hwnd.is_null() {
                PostMessageW(hwnd, WM_TRAY_ICON, 0, WM_LBUTTONUP as LPARAM);
            }
        }
    }

    pub struct TrayHandle {
        rx: mpsc::Receiver<TrayCmd>,
        hwnd: Arc<AtomicIsize>,
        stop: Arc<AtomicBool>,
    }

    impl TrayHandle {
        pub fn start(ctx: egui::Context) -> Self {
            let (tx, rx) = mpsc::channel();
            let cell = SINK.get_or_init(|| std::sync::Mutex::new(None));
            {
                let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
                *g = Some(TraySink { tx, ctx });
            }
            let hwnd_cell = Arc::new(AtomicIsize::new(0));
            let hwnd_bg = Arc::clone(&hwnd_cell);
            let stop_cell = Arc::new(AtomicBool::new(false));
            let stop_bg = Arc::clone(&stop_cell);

            std::thread::spawn(move || unsafe {
                if stop_bg.load(Ordering::SeqCst) {
                    return;
                }
                let hinst = GetModuleHandleW(std::ptr::null());
                let class_name = to_wide_null("AiLauncherTrayWndClass");
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinst,
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                RegisterClassW(&wc);

                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    class_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    return;
                }
                hwnd_bg.store(hwnd as isize, Ordering::SeqCst);
                // 竞态兜底：若主线程在建窗完成前已 Drop，立刻销毁窗口退出而不添加幽灵托盘图标
                if stop_bg.load(Ordering::SeqCst) {
                    hwnd_bg.store(0, Ordering::SeqCst);
                    DestroyWindow(hwnd);
                    return;
                }

                let tb_name = to_wide_null("TaskbarCreated");
                let tb_msg = RegisterWindowMessageW(tb_name.as_ptr());
                TASKBAR_CREATED_MSG.store(tb_msg, Ordering::SeqCst);

                add_icon(hwnd);

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            });

            Self {
                rx,
                hwnd: hwnd_cell,
                stop: stop_cell,
            }
        }

        pub fn try_recv(&self) -> Option<TrayCmd> {
            self.rx.try_recv().ok()
        }

        /// 显式移除托盘图标并销毁消息窗口（用于 `std::process::exit` 等跳过 `Drop` 的退出路径）。
        pub fn cleanup(&self) {
            self.stop.store(true, Ordering::SeqCst);
            let raw = self.hwnd.swap(0, Ordering::SeqCst);
            if raw != 0 {
                unsafe {
                    remove_icon(raw as HWND);
                    PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
                }
            }
            if let Some(cell) = SINK.get() {
                let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
                *g = None;
            }
        }
    }

    impl Drop for TrayHandle {
        fn drop(&mut self) {
            self.cleanup();
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::TrayCmd;
    use eframe::egui;

    pub fn wake_existing_instance() {}

    pub struct TrayHandle;

    impl TrayHandle {
        pub fn start(_ctx: egui::Context) -> Self {
            Self
        }

        pub fn try_recv(&self) -> Option<TrayCmd> {
            None
        }

        pub fn cleanup(&self) {}
    }
}

pub use imp::{wake_existing_instance, TrayHandle};
