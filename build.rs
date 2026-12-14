use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    if std::env::var_os("CARGO_FEATURE_TAURI").is_some() {
        return;
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "gnu" {
        // GNU 目标（含 Linux/ubuntu-latest 使用 mingw-w64 交叉编译 Windows）：
        // winres 0.1 在 Linux 下默认找裸名 `windres`/`ar` 会静默失败，且 Rust 1.61+
        // 静态归档 libresource.a 可能被链接器丢弃导致 exe 无图标。
        // 直接用目标前缀 windres 编译 COFF .o 并经 rustc-link-arg-bin 注入最终 exe。
        let manifest_dir = PathBuf::from(
            std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"),
        );
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR not set"));
        let icon_path = manifest_dir
            .join("assets")
            .join("icon.ico")
            .to_string_lossy()
            .replace('\\', "/");
        let major: u32 = std::env::var("CARGO_PKG_VERSION_MAJOR")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        let minor: u32 = std::env::var("CARGO_PKG_VERSION_MINOR")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let patch: u32 = std::env::var("CARGO_PKG_VERSION_PATCH")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let ver_str = format!("{}.{}.{}.0", major, minor, patch);

        let rc_content = format!(
            concat!(
                "1 ICON \"{icon}\"\n",
                "1 VERSIONINFO\n",
                "FILEVERSION {major},{minor},{patch},0\n",
                "PRODUCTVERSION {major},{minor},{patch},0\n",
                "FILEOS 0x40004\n",
                "FILETYPE 0x1\n",
                "BEGIN\n",
                "  BLOCK \"StringFileInfo\"\n",
                "  BEGIN\n",
                "    BLOCK \"040904b0\"\n",
                "    BEGIN\n",
                "      VALUE \"FileDescription\", \"ai-launcher\"\n",
                "      VALUE \"FileVersion\", \"{ver_str}\"\n",
                "      VALUE \"ProductName\", \"ai-launcher\"\n",
                "      VALUE \"ProductVersion\", \"{ver_str}\"\n",
                "    END\n",
                "  END\n",
                "  BLOCK \"VarFileInfo\"\n",
                "  BEGIN\n",
                "    VALUE \"Translation\", 0x0409, 1200\n",
                "  END\n",
                "END\n",
            ),
            icon = icon_path,
            major = major,
            minor = minor,
            patch = patch,
            ver_str = ver_str,
        );

        let rc_path = out_dir.join("ai-launcher.rc");
        let obj_path = out_dir.join("ai-launcher-res.o");
        std::fs::write(&rc_path, rc_content).expect("failed to write ai-launcher.rc");

        let windres = if cfg!(unix) {
            match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
                Ok("x86") => "i686-w64-mingw32-windres",
                Ok("aarch64") => "aarch64-w64-mingw32-windres",
                _ => "x86_64-w64-mingw32-windres",
            }
        } else {
            "windres"
        };

        let status = std::process::Command::new(windres)
            .args(["-O", "coff", "-i"])
            .arg(&rc_path)
            .arg("-o")
            .arg(&obj_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to run {}: {}", windres, e));
        if !status.success() {
            panic!("{} exited with status: {}", windres, status);
        }
        println!("cargo:rustc-link-arg-bin=ai-launcher={}", obj_path.display());
    } else {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "ai-launcher");
        res.compile().expect("winres compile failed");
    }
}
