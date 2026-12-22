<p align="center">
  <img src="assets/saya.png" width="300" alt="Saya">
</p>

<div align="right">

**简体中文** · [English](README.md)

</div>

# 模型启动器（Rust 版）

本地大模型的图形化启动器，用 Rust + egui 编写，编译成**单个自包含二进制**，不依赖 Python 环境。

**全平台支持**：同一套代码支持 **Windows**（NVIDIA CUDA / AMD HIP / Vulkan / CPU，`.bat` 脚本）、**Linux**（AMD ROCm / NVIDIA CUDA / CPU，`.sh` 脚本）与 **macOS**（Apple Silicon Metal 与 Intel，`.sh` 脚本）。

## 绿色软件：数据跟着程序走

整个文件夹拷到别处（U 盘、另一台机器）双击就能接着用：

- **程序旁边的 `scripts/` 就是数据目录** —— 放哪都是绿色版，不往系统目录里塞东西
- `models.json`（模型库）、`config.json`（引擎路径、语言、主题等设置）也在程序旁边
- Windows 首次运行旁边没有 `scripts/` 时会自动创建，并把旧版 `%LOCALAPPDATA%\ai-launcher` 里的数据**复制**过来（只复制不删原件，留 `.migrated-from-appdata` 标记防重复）
- 只有程序所在目录不可写（例如安装在 `Program Files` 或 `/Applications`）时才退回系统用户数据目录（Windows 为 `%LOCALAPPDATA%\ai-launcher\scripts`，Linux 为 `~/.local/share/ai-launcher/scripts`，macOS 为 `~/Library/Application Support/ai-launcher/scripts`）
- 想强制指定位置，设环境变量 `AI_SCRIPTS_DIR` 即可

## 目录结构

```
ai-launcher/
├── ai-launcher(.exe)      ← 启动器本体
├── scripts/               ← 数据目录：模型启动脚本
│   ├── llama-path.bat     ← Windows 路径单一来源：LLAMA_DIR（程序按设置自动重写）
│   ├── strata-path.bat    ← Windows 路径单一来源：STRATA_ROOT / STRATA
│   ├── comfy-path.bat     ← Windows 路径单一来源：WORK_DIR
│   ├── sd-path.bat        ← Windows 路径单一来源：SD_DIR
│   ├── llama/             ← llama.cpp 脚本
│   ├── strata/            ← Strata 脚本
│   ├── comfyui/           ← ComfyUI 脚本
│   ├── sd/                ← sd.cpp / Diffusers 脚本
│   └── .lan/              ← 局域网共享或附加参数时自动生成的运行副本，别手改
├── lang/                  ← 外部语言包目录（内置简体中文，自带 en.json，可扩展其他语言）
├── models.json            ← 模型库（运行时生成，不入库）
├── config.json            ← 引擎路径、语言、主题、路由与更新配置（运行时生成，不入库）
├── src/
│   ├── main.rs            入口、App 状态与后台探活
│   ├── ui/                界面子模块（panels / tune / logs / settings / library / helpers）
│   ├── script/            脚本与引擎业务（mod / launch / process / metrics / comfy / companions / tune / tests）
│   ├── router.rs          OpenAI 兼容多模型统一路由（按模型名自动切换、预设后缀与空闲卸载）
│   ├── router_anthropic.rs Anthropic Messages 协议适配与流式 SSE 翻译
│   ├── chat_store.rs      内置多会话对话记录与 Markdown 导出
│   ├── model_hub.rs       HuggingFace / ModelScope 模型搜索、分片解析与断点续传下载
│   ├── i18n/              外部语言包加载（默认内置简体中文 + lang/*.json）与宿主机语言探测
│   ├── model_store.rs     模型库、多引擎参数隔离与 GGUF / Strata 元数据
│   ├── engine.rs          引擎在线更新与安装
│   ├── update.rs          启动器内置自动更新（GitHub Releases + SHA-256 校验 + 异常回滚）
│   ├── wrap.rs            内置 --wrap 日志速度包装器
│   ├── system/            跨平台系统状态、GPU / Metal / 统一内存、Strata 与进程探测
│   ├── tray.rs            系统托盘支持
│   ├── config.rs          引擎路径、网络与界面配置
│   ├── theme.rs           配色、圆角、排版缓存与自绘控件
│   └── proc.rs            隐藏子进程黑框与 System32 工具路径解析
├── Cargo.toml
└── .github/workflows/build.yml
```

## 使用

把 `ai-launcher`（Windows 为 `ai-launcher.exe`）和脚本放同一目录（脚本放 `scripts/` 子目录），直接运行即可；也可以直接将 `.gguf` / `.strata` 模型文件（或包含它们的文件夹）拖入主窗口，无需手写脚本即可一键启动。

## 功能

- **左侧两组**：**脚本**、**模型库**。条目双击原地改名，详情页可写备注并支持一键切换脚本分类（`llama` / `strata` / `comfyui` / `sd`）
- **详情页**：实时状态卡（状态 / 端口 / 显存或统一内存 / 温度 / GPU）+ 指标方块（预填 / 解码速度、草稿接受率、KV 缓存，空闲显示 `-/-`）
- **组互斥与全局停机**：`llama` 和 `strata` 同时只开一个；`ComfyUI` 和 `SD` 同时只开一个，两组互不影响；底部全局运行栏支持「■ 一键停止」
- **模型库直启与全局拖拽导入**：在任意页面拖入 `.gguf` / `.strata` 文件或文件夹（自动过滤 `mmproj` 视觉投影与分片 GGUF 后续分片）→ 自动调优参数 → 一键启动，**不需要写脚本**
- **多模型统一路由（OpenAI & Anthropic 兼容）**：默认监听 `8000` 端口，支持 `/v1/chat/completions`、`/v1/models` 与 `/v1/messages`（Anthropic Messages 流式/非流式自动转译），按请求 `model` 名自动切换并拉起对应本地模型，支持 `@预设名` 后缀、Bearer 鉴权与空闲自动卸载
- **内置对话与模型下载中心**：内置多会话聊天面板（支持思考开关/强度控制、多模态图片输入与 Markdown 导出），以及 HuggingFace / ModelScope 模型搜索、多片 GGUF/Strata 自动展开与断点续传下载
- **完善新版 `llama.cpp` (`llama-server`) 参数支持**：模型库直启与脚本调参页同步支持 `ctx`、`ngl`、`fa`（`auto`/`on`/`off`）、`threads`、`batch`、`ubatch`、`parallel`、KV 量化（`f16`/`bf16`/`q8_0`/`q5_0`/`q4_0`）、`--n-cpu-moe`、`--fit` / `--fit-target` / `--fit-ctx`、`--kv-unified`、`--cache-ram`、`--cache-reuse`、`--cache-disk`、`--cache-idle-slots`、`--context-shift`、投机解码（`--draft-max`）、思考与推理控制（`--reasoning`、`--reasoning-format`、`--reasoning-budget`、`--reasoning-effort`）、`--split-mode`、`--main-gpu`、`--api-key`、布尔开关（`--jinja`、`--no-mmap`、`--mlock`、`--no-warmup`）以及「额外参数」框
- **完善新版 `Strata` (`strata launch` / `strata-*.json`) 参数支持**：同步适配 Strata 0.2.34+（Qwen4 统一走主引擎 `strata`，自动清理已退役的 `strata-q4-lite` / `STRATA_QWEN4_ON_MAIN` / `--vram-reserve`），支持上下文、KV 精度（`int8`/`fp8`/`k8v8`）、并发槽数（最高 64）、视觉开关（`auto`/`on`/`off`/`gpu`/`cpu`）、`--gpu` 多卡选择、`--kv-resident`、`--idle-unload`、`lazy_load`、`--kv-offload`、`--kv-prealloc`、`STRATA_RAM_KEEP_GIB`、`--turbo` / `--turbo-max`、`--fast-kernels`、`--deterministic`、`--draft` / `--drafting` / `--spec` / `--spec-min-p` / `--mtp` / `dflash2`（`.df2p`）、思考开关与强度（`--thinking` / `--effort`）、`--api-key` / `--no-api-key`、`strata monitor` 实时指标与「复制 API Token」
- **日志与用量统计页**：日志只读尾部 64KB，大日志也不卡；**用量统计页**读取 `/metrics`（Strata 自动携带 Bearer Token 读取 `/metrics/prometheus`），统计总输入 / 输出 / 缓存命中 Token 与草稿接受率
- **内置自动更新**：启动时后台静默检查 GitHub Releases（支持代理与可选 GitHub Token），下载后执行文件大小、可执行魔数与 SHA-256 校验，Windows / Linux / macOS 均支持一键重启替换与异常自动回滚
- **日志保留**：启动时清理超过 N 天（默认 3 天）的日志；设置页有「清空日志」按钮
- **设置页**：`llama.cpp`、`sd.cpp`、`ComfyUI`、`Strata` 四个目录 + 自动版本检测，统一路由与局域网共享端口实时校验，Windows / Linux（`zenity` / `kdialog`）/ macOS（`osascript`）原生文件与文件夹对话框，以及**外部语言包切换**与**浅色 / 深色 / 跟随系统**三种主题

## 多语言与主题

- **内置简体中文 + 可扩展外部语言包**：程序默认内置**简体中文**，其他语言通过 `lang/<代码>.json` 按需加载（仓库自带 `lang/en.json` 英文语言包，放置自定义语言包即可自动识别；缺失词条自动回落简体中文）
- **宿主机语言自动探测**：
  - Windows：读取 `GetUserDefaultUILanguage`
  - macOS：读取 `LC_ALL` / `LC_MESSAGES` / `LANG`，未设置时回退读取 `defaults read -g AppleLanguages`
  - Linux：读取 `LC_ALL` / `LC_MESSAGES` / `LANG`
- **多语种字体回退**：自动加载系统 CJK、日文与韩文字体作为回退链，切换或扩展多语种语言包时无缺字方框
- 在设置页「界面」区块可随时手动切换语言和主题（跟随系统 / 浅色 / 深色），选择保存至 `config.json` 的 `lang`（如 `zh` / `en`）与 `theme`

## macOS 支持

- GitHub Releases 直接提供 **Apple Silicon (`ai-launcher-macos-arm64.zip`)** 与 **Intel (`ai-launcher-macos-x64.zip`)** 双架构 `.app` 安装包——解压即得带图标的 **`AI Launcher.app`**（含 `AppIcon.icns`、`Info.plist` 与 ad-hoc 签名），可直接拖入 `/Applications` 双击运行；配置与脚本默认保存在 `~/Library/Application Support/ai-launcher/`（若在 `.app` 同级手动放置了 `scripts/` 则自动走便携模式）
- 完整的原生 macOS 适配：
  - **系统状态与环境检测**：通过 `vm_stat` + `sysctl hw.memsize` 探测统一内存占用、`sysctl hw.physicalcpu` 获取真实物理核心数、`system_profiler SPDisplaysDataType` 获取 Metal GPU 型号与核心数
  - **自动调优**：按统一内存的 75% 作为 Metal 显存预算，并按真实物理核心数设置 `threads`
  - **对话框与系统工具**：通过 `osascript` 调用原生 Finder 文件/文件夹选择器（不限制 UTI，确保 `.gguf` / `.strata` 始终可选）、`open` 打开目录与网页、`lsof` 探测端口属主、`ifconfig` 获取局域网 IP、`ps -axo pid=,ucomm=,args=` 枚举进程、`defaults read -g AppleInterfaceStyle` 跟随系统深色模式
  - **引擎自动发现**：自动扫描 Homebrew（`/opt/homebrew/bin`、`/usr/local/bin`）与 `~/Library/Application Support/Strata` 下的 `llama-server` 与 `strata`
- 首次运行提示：预编译包仅含 ad-hoc 签名（未经 Apple 公证），若双击时被 Gatekeeper 拦截，在「系统设置 → 隐私与安全性」点「仍要打开」，或在终端执行一次：
  ```bash
  xattr -dr com.apple.quarantine "AI Launcher.app"
  ```

## 编译

需 [Rust](https://rustup.rs) 1.89+。

### Windows（原生 MSVC）

需 Visual Studio Build Tools（含 C++ 与 Windows SDK），cargo 会自动探测 MSVC：

```bash
cargo build --release
# 产物：target/release/ai-launcher.exe
```

### Linux

```bash
cargo build --release
# 产物：target/release/ai-launcher
```

### macOS（Apple Silicon & Intel）

```bash
# 本机原生架构编译（Apple Silicon 为 arm64，Intel Mac 为 x86_64）
cargo build --release
# 产物：target/release/ai-launcher

# 在 Apple Silicon 上交叉编译 Intel x86_64 版
rustup target add x86_64-apple-darwin
cargo build --release --target x86_64-apple-darwin
```

### 交叉编译 Windows 版（在 Linux 上）

```bash
rustup target add x86_64-pc-windows-gnu
sudo pacman -S mingw-w64-gcc   # Arch；其他发行版装对应 mingw 包
cargo build --release --target x86_64-pc-windows-gnu
```

> 注意：mingw 交叉编译能出可用的 exe，但版本探测、文件夹对话框等 Windows 专有代码路径建议用 MSVC 构建验证。

## 说明

- Windows `.bat` 脚本约定：`set "LLAMA_DIR=..."`、`set "MODEL=..."`、`set "PORT=..."`；脚本里可以没有元数据头，编号和名字会从文件名提取、端口从 `set "PORT="` 或 `--port` 兜底解析
- 元数据头：`@num` / `@name` / `@kind` / `@port` / `@note` / `@workflow` / `@comfy_args` / `@vision` / `@api_key`，`.sh` 用 `# @...`，`.bat` 用 `rem @...`（也认 `REM ` / `::`）
- `@kind` 取值：`llama`、`strata`、`comfyui`（别名 `sd`）、`diffusers`，缺省时按脚本内容特征 → 所在子目录 → `llama` 判定
- Windows 的 `.bat` **必须 CRLF 换行**，LF 会被 cmd 按块撕行
- 日志在 `$HOME/.cache/ai-launcher/<名字>.log`（Windows 为 `%LOCALAPPDATA%`），模型库直启的日志在 `$HOME/ai-launcher/saya-launcher/`

### 能导入什么

- **文件类型**：Windows 放 `.bat`，Linux / macOS 放 `.sh`；扩展名决定用哪个 shell 跑
- **放哪里**：`scripts/` 根目录，或 `scripts/llama/`、`scripts/strata/`、`scripts/comfyui/`、`scripts/sd/` 四个子目录。`@kind` 优先于子目录名
- **编号**：取文件名**前两位数字**（`41-对话-xxx.bat` → `41`），没有数字则按 0 处理；`@num` 能覆盖文件名
- **名字**：取 `@name`，否则用文件名去掉前缀编号
- **端口**：取 `@port`，否则解析脚本里的 `set "PORT=..."` 或 `--port`；勾了局域网共享后**一律被覆盖**（默认 llama `8090`、Strata `8190`、绘图 `8091`，均可在设置页修改）
- **模型文件**：脚本里出现 `.gguf` 或 `.strata` 路径的行会被收集到详情页的「模型文件」

### 元数据头

写在文件最前面，`.bat` 用 `rem @...`（也认 `REM `、`::`），`.sh` 用 `# @...`。全部可选：

| 键 | 作用 | 示例 |
|---|---|---|
| `@num` | 覆盖编号 | `rem @num 41` |
| `@name` | 显示名 | `rem @name 对话-Qwen35-9B-Defiant` |
| `@kind` | 分组与引擎 | `rem @kind llama` / `strata` / `comfyui` / `diffusers` |
| `@port` | 端口 | `rem @port 8292` |
| `@note` | 备注 | `rem @note 本地测试条目` |
| `@workflow` | 启动后直接打开该 ComfyUI 工作流 | `rem @workflow 17-文生图.json` |
| `@comfy_args` | ComfyUI / SD 的额外参数 | `rem @comfy_args --lowvram --fp16-vae` |
| `@vision` | Strata 视觉：`auto` / `on` / `off` / `gpu` / `cpu` | `rem @vision off` |
| `@api_key` | 固定 Strata API Key（留空=每次随机） | `rem @api_key sk-strata-...` |

### 程序会回写哪些元数据

界面上的改动会通过原子写入保存回脚本本身，手写的注释和命令不会被冲掉：

| 你在界面上做什么 | 写到脚本里的什么 |
|---|---|
| 双击改名 / 详情页改名 | `@name` |
| 改备注 | `@note` |
| 切换分类 | `@kind` 并移动到对应子目录 |
| 重新编号 | `@num` |
| ComfyUI / SD 调参页保存 | `@comfy_args`（启动时追加到 `main.py` 行尾） |
| 「创建工作流启动项」 | 复制一份脚本 + `@workflow` |
| 切换 Strata 视觉 / API Key | `@vision` / `@api_key` |
| llama 调参页「保存并应用」 | **直接改写/追加 `llama-server` 启动行参数**，不写元数据 |
| 保存导入型 Strata `run-*.bat` 参数 | 更新对应 `strata-*.json` 运行配置的 `user_args` |

### 额外参数存在哪

| 对象 | 存在哪 | 生效方式 |
|---|---|---|
| llama 脚本 | `.bat` / `.sh` 里 `llama-server` 那一行的命令行 | 下一次启动 |
| ComfyUI / SD 脚本 | 脚本里的 `rem @comfy_args ...` / `# @comfy_args ...` | 启动时追加到 `scripts/.lan/` 副本的 `main.py` 行尾；原脚本不改 |
| 模型库直启 | `models.json` 里的 `params.extra` | 生成启动命令时拼进去（支持单/双引号包裹含空格参数） |

### 路径单一来源：`scripts\*-path.bat`（Windows）

脚本里统一引用路径文件，升级或搬家只需在设置页改一次目录，所有脚本立刻跟随：

```bat
call "%~dp0..\llama-path.bat"
```

| 文件 | 提供的变量 | 谁维护 |
|---|---|---|
| `llama-path.bat` | `LLAMA_DIR` | 程序（每次启动与运行脚本前按设置重写） |
| `comfy-path.bat` | `WORK_DIR` | 程序 |
| `sd-path.bat` | `SD_DIR` | 程序 |
| `strata-path.bat` | `STRATA_ROOT`、`STRATA` | 程序（设置页选过 Strata 目录就自动重写；留空则保留手写版） |

## 局域网共享

设置页勾选「局域网共享」后，服务改监听 `0.0.0.0`，局域网内其他设备可直接连接：

- **端口另行分配**：共享时默认 llama `8090`、Strata `8190`（与 llama 隔离以防浏览器 Service Worker 缓存串页）、绘图 `8091`（均可在设置页修改并实时检测冲突），不和本机的 8092 / 8192 / 8292 冲突
- **防火墙放行**：Windows 点一次「放行防火墙」自动为 8090-8299 添加入站规则（仅专用/域网络）；macOS 在「系统设置 → 网络 → 防火墙」允许入站连接即可
- **一键复制地址**：设置页与详情页显示 `http://<本机IP>:<端口>`，点击即复制
- **实时端口冲突检测**：启动前实时检查目标端口，被占用时直接提示占用进程名与 PID 并拒绝启动

## 调优值标记

自动调优跑完后，详情页六个核心启动参数后面会跟一截小字：

| 状态 | 显示 |
|---|---|
| 参数值 = 调优值 | 灰色「调优」 |
| 手动改过 | 黄色「调优 8192」（写出调优算出来的原值，方便对照） |
| 从没调优过 | 什么都不显示 |

调优值单独存在 `models.json` 的 `tuned` 里，和当前生效的 `params` 分开；重新自动调优也只会更新核心 6 项，不会覆盖你手动配置的高级开关与额外参数。

调优会读 GGUF 头（`general.architecture` 决定 key 前缀）估算 KV 缓存占用，按当前空闲显存（macOS 按统一内存的 75%）算出 `ctx`；`threads` 取真实物理核心数，`ngl` / `fa` 实测 bench 取最优。

## ComfyUI 纯净模式

装过 FreeVideo 等会接管首页的插件后，设置页「ComfyUI 界面 → 纯净模式」（默认开）会在启动时自动注入 `--disable-all-custom-nodes --whitelist-custom-nodes ...`，只排除接管类插件，ComfyUI-Manager / kjnodes / WanVideo 等照常加载。

> 切换后浏览器旧标签若仍显示旧页面，按 `Ctrl+Shift+R`（macOS 为 `Cmd+Shift+R`）强刷清除 Service Worker 缓存即可。

## ComfyUI 调参

ComfyUI / SD 拥有独立调参页，仅列 `main.py --help` 中真实存在的参数：显存模式、`--reserve-vram`、Attention 后端、内存缓存与 `--cache-lru`、UNet / VAE / Text Encoder 精度、采样预览、CUDA malloc、常用开关（`--fast`、`--disable-smart-memory`、`--async-offload`、`--disable-auto-launch`、`--disable-metadata`、`--supports-fp8-compute`、`--mmap-torch-files`）及额外参数。页面底部「工作流」区块可扫描 `ComfyUI/user/default/workflows/*.json` 并一键生成带 `@workflow` 的独立启动项。

## 本机环境检测

设置页顶部「检测本机环境」在后台线程运行，只检查跑本地模型真正关心的环境：

| 平台 | 检测项 |
|---|---|
| Windows | 显卡型号 / 显存 / 驱动版本、CUDA（驱动 UMD 与可选 `nvcc` Toolkit）、AMD HIP / ROCm、自动匹配的 `llama.cpp` 后端 |
| Linux | 显卡型号 / 显存 / 驱动版本、CUDA、AMD HIP / ROCm |
| macOS | CPU 型号与物理核心数、统一内存总量、Metal GPU 型号与核心数（`system_profiler SPDisplaysDataType`） |

✅ 正常 / ⚠ 有问题 / · 纯信息。「复制报告」可将完整结果复制到剪贴板。

## 引擎选择

模型库导入 `.gguf` 或 `.strata` 时自动决定推理引擎：

| 文件 / 架构 | 引擎 |
| --- | --- |
| `.strata` 文件 | Strata |
| `qwen4exp` / `qwen35moe` / 本机已装 Strata 分架构引擎（如 `inkling2`） | Strata |
| 其余（`qwen35` / `qwen2` / `gemma4` / `hy_v3` / …） | llama.cpp |
| 读不到 | llama.cpp（保守） |

详情页「引擎」那行可以手动指定 `llama.cpp` 或 `Strata`，手选优先。

## 环境变量

| 变量 | 作用 |
|---|---|
| `AI_SCRIPTS_DIR` | 强制指定数据目录 |
| `AI_LAUNCHER_DEBUG=1` | 打开慢帧日志，>8ms 的界面操作追加到 `slow.log` |
| `AI_LAUNCHER_TRACE=1` | 开启启动链路诊断追踪日志（排查启动异常时临时启用） |
| `AI_LAUNCHER_VSYNC=0` | 关闭垂直同步（默认开） |

## 致谢

- **作者** — Hitomi Saya（[jianonline](https://github.com/jianonline)）
- **项目地址** — <https://github.com/jianonline/ai-launcher>
- **协助** — 界面设计、跨平台适配与大部分功能实现，由 AI 助手 **Saya** 一起完成。

使用 Rust 与 [eframe / egui 0.29](https://github.com/emilk/egui) 构建，MIT 许可证。
