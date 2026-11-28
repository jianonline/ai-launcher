# 模型启动器（Rust 版）

本地大模型的图形化启动器，用 Rust + egui 编写，编译成**单个自包含二进制**，不依赖 Python 环境。

**跨平台**：同一套代码，Linux 上跑 `.sh` 脚本（AMD ROCm），Windows 上跑 `.bat` 脚本（NVIDIA CUDA）。

## 绿色软件：数据跟着程序走

整个文件夹拷到别处（U 盘、另一台机器）双击就能接着用：

- **`exe` 旁边的 `scripts/` 就是数据目录** —— 放哪都是绿色版，不往系统目录里塞东西
- `models.json`（模型库）、`config.json`（各推理程序路径）也在 `exe` 旁边
- 首次运行旁边没有 `scripts/` 时会自动创建，并把旧版 `%LOCALAPPDATA%\ai-launcher` 里的数据**复制**过来（只复制不删原件，留 `.migrated-from-appdata` 标记防重复）
- 只有 `exe` 所在目录不可写（比如装在 `Program Files`）时才退回 `%LOCALAPPDATA%\ai-launcher\scripts`
- 想强制指定位置，设环境变量 `AI_SCRIPTS_DIR` 即可

## 目录结构

```
ai-launcher/
├── ai-launcher.exe        ← 启动器本体
├── scripts/               ← 数据目录：模型启动脚本
│   ├── *.bat（Windows）    llama-server.exe / ComfyUI / sd-server
│   └── *.sh（Linux）       llama.cpp / Strata / sd.cpp / diffusers
├── models.json            ← 模型库（运行时生成，不入库）
├── config.json            ← llama / sd / ComfyUI / Strata 路径（运行时生成，不入库）
├── chat.html              ← 内置聊天网页
├── src/
│   ├── main.rs            界面
│   ├── script.rs          脚本扫描 / 解析 / 启停（平台感知）
│   ├── model_store.rs     模型库
│   ├── system.rs          系统状态与版本探测（nvidia-smi / sysfs / COM）
│   ├── config.rs          程序路径配置
│   └── proc.rs            隐藏子进程黑框（CREATE_NO_WINDOW）
├── Cargo.toml
└── .github/workflows/build.yml
```

## 使用

把 `ai-launcher.exe` 和你的 `.bat` 脚本放同一目录（`.bat` 放 `scripts/` 子目录），双击即可。Linux 同理，换成 `.sh` 与二进制。

## 功能

- 左侧两组：**脚本**、**模型库**。条目双击原地改名，详情页可写备注
- 详情页：状态卡（状态 / 端口 / 显存 / 温度 / GPU）+ 指标方块（预填 / 解码速度、草稿接受率、KV 缓存，无数据显示 `-/-`）
- **组互斥**：`llama` 和 `strata` 同时只开一个；`ComfyUI` 和 `SD` 同时只开一个。两组互不影响
- **模型库直启**：选 `.gguf` → 自动调优生成参数 → 保存 → 一键启动，**不需要写脚本**；条目自动出现在左侧
- 端口 / 模型路径 / 备注 / 六个启动参数（ctx、ngl、fa、threads、batch、parallel）都可手改
- 调参页、日志与速度页（日志只读尾部 64KB，大日志也不卡）
- 导入 / 删除脚本
- 设置页：`llama.cpp`、`sd.cpp`、`ComfyUI`、`Strata` 四个目录 + **自动版本检测**；文件夹对话框支持在地址栏直接粘贴路径
- 默认端口：`llama` / `strata` → `8080`，`ComfyUI` / `SD` → `8081`

## 编译

### Windows（原生 MSVC）

需 [Rust](https://rustup.rs) + Visual Studio Build Tools（含 C++ 与 Windows SDK），cargo 会自动探测 MSVC：

```bash
cargo build --release
# 产物：target/release/ai-launcher.exe
```

### Linux

```bash
cargo build --release
# 产物：target/release/ai-launcher
```

### 交叉编译 Windows 版（在 Linux 上）

```bash
rustup target add x86_64-pc-windows-gnu
sudo pacman -S mingw-w64-gcc   # Arch；其他发行版装对应 mingw 包
cargo build --release --target x86_64-pc-windows-gnu
```

> 注意：mingw 交叉编译出来的 exe **没有** `windows_subsystem` 之外的 MSVC 运行库绑定问题，但版本探测、文件夹对话框等 Windows 专有代码路径建议用 MSVC 构建验证。

## 说明

- Windows `.bat` 脚本约定：`set "LLAMA_DIR=..."`、`set "MODEL=..."`、`set "PORT=..."`；脚本里可以没有元数据头，编号和名字会从文件名提取、端口从 `set "PORT="` 兜底解析
- 元数据头：`@num` / `@name` / `@kind` / `@port` / `@note`，`.sh` 用 `# @...`，`.bat` 用 `rem @...`（也认 `REM ` / `::`）
- `@kind` 取值：`llama`、`strata`、`sd`（别名 `comfyui`）、`diffusers`，缺省按 `llama` 处理
- 日志在 `$HOME/.cache/ai-launcher/<名字>.log`（Windows 为 `%LOCALAPPDATA%`），模型库直启的日志在 `$HOME/ai-launcher/saya-launcher/`
