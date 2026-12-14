//! 本地模型启动器（Rust 版）bin 入口。
//!
//! release 构建隐藏多余的控制台窗口（调试构建保留，便于看日志）。
//! 全部实现都在 lib（`ai_launcher`），Tauri 壳复用同一份代码。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    ai_launcher::run_gui()
}