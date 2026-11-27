# 模型启动器（Rust 版）

本地大模型的图形化启动器，用 Rust + egui 编写，编译成**单个自包含二进制**，不依赖 Python 环境。

## 目录结构

```
/mnt/raid0/AI/
├── ai-launcher            ← 编译好的启动器二进制（双击/执行即用）
├── 模型启动器.desktop      ← 桌面图标（桌面和「启动集合」里各有一份）
├── 50-一键-聊天加自拍.sh   ← 一键组合脚本（聊天+自拍）
├── scripts/               ← 29 个模型启动脚本（自包含，英文目录）
│   ├── 01-翻译-*.sh ~ 14-对话-*.sh   llama.cpp 文本/代码/翻译
│   ├── 20-Strata-*.sh ~ 24-Strata-*.sh  Strata 大模型
│   ├── 30-sd-*.sh ~ 34-sd-*.sh       sd.cpp 图像生成
│   └── 40~47-sd-Saya-*.sh           Saya 角色出图（diffusers/sd.cpp）
├── src/                   ← 源码
│   ├── main.rs            界面
│   ├── script.rs          脚本扫描/解析/启停
│   └── system.rs          系统状态探测（显存/温度/GPU）
├── Cargo.toml
└── target/                ← 编译产物
```

## 使用

双击桌面「模型启动器」图标，或直接执行：

```bash
/mnt/raid0/AI/ai-launcher
```

- 左侧选模型 → 点「启动 / 切换」，新的会自动停掉旧的（16G 显存互斥）
- 右侧显示详情 + 实时状态（显存/温度/GPU/端口）
- 底部「一键组合」：聊天+自拍 / 只聊天 / 只自拍 / 全部停止

## 重新编译

改了源码后：

```bash
cd /mnt/raid0/AI
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
cp target/release/ai-launcher ./ai-launcher
```

## 说明

- 脚本从 `~/Desktop/AI/` 迁移而来，已整理为自包含脚本（参数写全、自带 --stop），不再依赖 `_ai-run.sh` 等框架。
- 元数据头用 `# @num / @name / @kind / @port` 注释，Rust 启动器据此解析。
- 模型文件仍在 `~/Documents/Strata/Models` 和 `/mnt/raid0/data/comfyui/ComfyUI/models`，未移动。
- 端口：llama/strata/sd 组统一 8080，Saya 出图对外 8081。
