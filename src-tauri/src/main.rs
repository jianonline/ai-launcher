//! 桌面入口：Tauri v2 主程序。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    ai_launcher_tauri_lib::run()
}