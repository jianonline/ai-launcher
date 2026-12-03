fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // 用 CARGO_CFG_TARGET_OS 判定目标平台而非宿主平台，使 Linux 交叉编译 Windows 产物也能嵌入图标和版本信息
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "\u{6a21}\u{578b}\u{542f}\u{52a8}\u{5668}");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winres compile failed: {}", e);
        }
    }
}
