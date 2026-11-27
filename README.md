# 模型启动器（Rust 版）

本地大模型的图形化启动器，用 Rust + egui 编写，编译成**单个自包含二进制**，不依赖 Python 环境。

**跨平台**：同一套代码，Linux 上跑 `.sh` 脚本（AMD ROCm），Windows 上跑 `.bat` 脚本（NVIDIA CUDA）。

## 目录结构

```
/mnt/raid0/AI/
├── ai-launcher            ← 编译好的启动器二进制（Linux，双击/执行即用）
├── 模型启动器.desktop      ← Linux 桌面图标
├── 50-一键-聊天加自拍.sh   ← 一键组合脚本（Linux）
├── chat.html             ← 内置聊天网页
├── scripts/               ← 模型启动脚本
│   ├── *.sh（Linux）      llama.cpp / Strata / sd.cpp / diffusers
│   └── *.bat（Windows）   llama-server.exe（CUDA）
├── src/                   ← 源码
│   ├── main.rs            界面
│   ├── script.rs          脚本扫描/解析/启停（平台感知）
│   └── system.rs          系统状态探测（Linux sysfs / Windows nvidia-smi）
├── Cargo.toml
└── target/                ← 编译产物（含 Windows exe）
```

## 使用

### Linux（AMD ROCm）

双击桌面「模型启动器」，或：

```bash
/mnt/raid0/AI/ai-launcher
```

### Windows（NVIDIA CUDA）

把 `target/x86_64-pc-windows-gnu/release/ai-launcher.exe` 和你的 `.bat` 脚本放到同一目录，`.bat` 放 `scripts/` 子目录，双击 exe 即可。

## 功能

- 左侧选模型 → 点「启动 / 切换」，新的自动停掉旧的（显存互斥）
- 状态卡 + 一排指标方块：预填/解码速度、草稿接受率、KV 缓存（无数据显示 -/-）
- 调参页：开关 + 输入框，改动标黄；「🔬 一键优化」实测基准选最优参数
- 日志/速度页：实时日志尾部
- 删除/导入脚本
- 底部「一键组合」：聊天+自拍 / 只聊天 / 只自拍 / 全部停止

## 编译

### Linux 版

```bash
cd /mnt/raid0/AI
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
```

### Windows 版（在 Linux 上交叉编译）

```bash
# 一次性准备
rustup target add x86_64-pc-windows-gnu
sudo pacman -S mingw-w64-gcc   # Arch；其他发行版装对应 mingw 包

cargo build --release --target x86_64-pc-windows-gnu
# 产物：target/x86_64-pc-windows-gnu/release/ai-launcher.exe
```

## 说明

- Linux 脚本从 `~/Desktop/AI/` 迁移而来，自包含（参数写全、自带 --stop）。
- Windows `.bat` 脚本约定：`set "LLAMA_DIR=..."`、`set "MODEL=..."`、`set "PORT=..."`，元数据头 `# @num/@name/@kind/@port`（.bat 里用 `rem @...`）。
- 元数据头用 `# @num / @name / @kind / @port` 注释，Rust 启动器据此解析。
- 端口：llama/strata/sd 组 8080，Saya 出图 8081（Windows 版按 .bat 实际端口）。
