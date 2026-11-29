fn main() {
    // 只在 Windows 上把 assets/icon.ico 塞进 exe 资源表
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "\u{6a21}\u{578b}\u{542f}\u{52a8}\u{5668}");
        let _ = res.compile();
    }
}
