<p align="center">
  <img src="assets/saya.png" width="300" alt="Saya">
</p>

<div align="right">

**简体中文** · [English](README.md)

</div>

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
│   ├── llama-path.bat     ← 路径单一来源：LLAMA_DIR（程序按设置自动重写）
│   ├── strata-path.bat    ← 路径单一来源：STRATA_ROOT / STRATA（选过目录才重写）
│   ├── comfy-path.bat     ← 路径单一来源：WORK_DIR（程序自动重写）
│   ├── sd-path.bat        ← 路径单一来源：SD_DIR（程序自动重写）
│   ├── llama/             ← llama.cpp 脚本（call ..\llama-path.bat）
│   ├── strata/            ← Strata 脚本（call ..\strata-path.bat）
│   ├── comfyui/           ← ComfyUI 脚本（call ..\comfy-path.bat）
│   ├── sd/                ← sd.cpp 脚本
│   └── .lan/              ← 局域网共享时自动生成的副本，别手改
├── models.json            ← 模型库（运行时生成，不入库）
├── config.json            ← llama / sd / ComfyUI / Strata 路径（运行时生成，不入库）
├── src/
│   ├── main.rs            入口、App 状态与后台探活
│   ├── ui/                界面子模块（panels / tune / logs / settings / library / helpers）
│   ├── script/            脚本与引擎业务（mod / launch / process / metrics / comfy / tune / tests）
│   ├── model_store.rs     模型库
│   ├── engine.rs          引擎在线更新与安装
│   ├── wrap.rs            内置 --wrap 日志速度包装器
│   ├── system.rs          系统状态与版本探测（nvidia-smi / sysfs / COM）
│   ├── config.rs          程序路径配置
│   ├── i18n.rs            中英文案与语言探测
│   ├── theme.rs           配色、圆角、自绘控件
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
- 端口 / 模型路径 / 备注 / 六个启动参数（ctx、ngl、fa、threads、batch、parallel）都可手改，另有「额外参数」框填任意 llama-server 参数
- 调参页、日志与速度页（日志只读尾部 64KB，大日志也不卡）
- **用量统计页**：读运行中模型的 `/metrics`，显示总输入 / 输出 / 缓存命中 Token 与草稿接受率（启动器启动的模型会自动开启 metrics）
- 导入 / 删除脚本
- 设置页：`llama.cpp`、`sd.cpp`、`ComfyUI`、`Strata` 四个目录 + **自动版本检测**；文件夹对话框支持在地址栏直接粘贴路径
- 默认端口：`llama` → `8092`，`strata` → `8192`，`ComfyUI` / `SD` → `8292`
- **Strata 运行指标**：预填/解码速度与上下文占用来自 `strata monitor`（空闲显示 `-`）；「复制 API Token」能拿到日志里被星号遮住的真 key
- **Strata 视觉开关**（自动 / 开 / 关）与固定 **API Key** 输入框在调参页，分别写进脚本的 `@vision` / `@api_key`
- **日志保留**：启动时清理超过 N 天（默认 3 天）的日志；设置页有「清空日志」按钮
- 界面：**跟随宿主机语言自动切中英文**（也可在设置里手动切），**浅色 / 深色 / 跟随系统**三种主题

## 界面语言与主题

- 语言在启动时按宿主机 UI 语言判断（Windows 读 `GetUserDefaultUILanguage`，Linux 读 `LANG` / `LC_ALL`），中文环境显示中文，其余显示英文
- 设置页「界面」区块可手动切「中文 / English」和「跟随系统 / 浅色 / 深色」，选择存进 `config.json` 的 `lang` / `theme`
- 深色模式是独立调过的一套配色，不是简单反色；`theme` 留空 = 跟随系统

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

> 注意：mingw 交叉编译能出可用的 exe，但版本探测、文件夹对话框等 Windows 专有代码路径建议用 MSVC 构建验证。

## 说明

- Windows `.bat` 脚本约定：`set "LLAMA_DIR=..."`、`set "MODEL=..."`、`set "PORT=..."`；脚本里可以没有元数据头，编号和名字会从文件名提取、端口从 `set "PORT="` 兜底解析
- 元数据头：`@num` / `@name` / `@kind` / `@port` / `@note` / `@workflow` / `@comfy_args` / `@vision` / `@api_key`，`.sh` 用 `# @...`，`.bat` 用 `rem @...`（也认 `REM ` / `::`）——完整表格见下面「能导入什么」「程序会回写哪些元数据」两节
- `@kind` 取值：`llama`、`strata`、`sd`（别名 `comfyui`）、`diffusers`，缺省按 `llama` 处理
- Windows 的 `.bat` **必须 CRLF 换行**，LF 会被 cmd 按块撕行
- 日志在 `$HOME/.cache/ai-launcher/<名字>.log`（Windows 为 `%LOCALAPPDATA%`），模型库直启的日志在 `$HOME/ai-launcher/saya-launcher/`

### 能导入什么

- **文件类型**：Windows 放 `.bat`，Linux 放 `.sh`；扩展名决定用哪个 shell 跑
- **放哪里**：`scripts/` 根目录，或 `scripts/llama/`、`scripts/strata/`、`scripts/comfyui/`、`scripts/sd/` 四个子目录。子目录名**不影响**分组，分组只认 `@kind`
- **怎么导入**：详情页「导入脚本」是单文件选择器，直接复制进 `scripts/`，**不检查编号冲突**——批量导入请自己先排好号，否则两个脚本抢同一个编号时列表只会显示其中一个
- **编号**：取文件名**前两位数字**（`41-对话-xxx.bat` → `41`），没有数字则按 0 处理；`@num` 能覆盖文件名
- **名字**：取 `@name`，否则用文件名去掉前缀编号
- **端口**：取 `@port`，否则解析脚本里的 `set "PORT=..."`；勾了局域网共享后**一律被覆盖**（对话类 8090、绘图类 8091）
- **模型文件**：脚本里出现 `.gguf` 路径的行会被收集到详情页的「模型文件」

### 元数据头

写在文件最前面，`.bat` 用 `rem @...`（也认 `REM `、`::`），`.sh` 用 `# @...`。全部可选：

| 键 | 作用 | 示例 |
|---|---|---|
| `@num` | 覆盖编号 | `rem @num 41` |
| `@name` | 显示名 | `rem @name 对话-Qwen35-9B-Defiant` |
| `@kind` | 分组与引擎 | `rem @kind llama` / `strata` / `comfyui` / `sd` |
| `@port` | 端口 | `rem @port 8292` |
| `@note` | 备注 | `rem @note 本地测试条目` |
| `@workflow` | 启动后直接打开该 ComfyUI 工作流 | `rem @workflow 17-文生图.json` |
| `@comfy_args` | ComfyUI / SD 的额外参数 | `rem @comfy_args --lowvram --fp16-vae` |
| `@vision` | Strata 视觉：`auto` / `on` / `off` | `rem @vision off` |
| `@api_key` | 固定 Strata API Key（留空=每次随机） | `rem @api_key sk-strata-...` |

### 程序会回写哪些元数据

界面上的改动会写回脚本本身，所以你手写的注释和命令不会被冲掉（只改对应那一行）：

| 你在界面上做什么 | 写到脚本里的什么 |
|---|---|
| 双击改名 / 详情页改名 | `@name` |
| 改备注 | `@note` |
| 重新编号 | `@num` |
| ComfyUI / SD 调参页保存 | `@comfy_args`（追加到 `main.py` 那一行） |
| 「创建工作流启动项」 | 复制一份脚本 + `@workflow` |
| 视觉开关关/开 | `@vision` |
| 填固定 API Key | `@api_key` |
| llama 调参页「保存并应用」 | **直接改写启动行里的 `-c` / `-ngl` / `-fa` / `-t` / `-b` / `-np`**，不写元数据 |

### 额外参数存在哪

三类对象的额外参数位置不同，别找错地方：

| 对象 | 存在哪 | 生效方式 |
|---|---|---|
| llama 脚本 | `.bat` 里 `llama-server` 那一行的命令行 | 下一次启动 |
| ComfyUI / SD 脚本 | 脚本里的 `rem @comfy_args ...` | 启动时追加到 `main.py` 行尾；原脚本不改，跑的是 `scripts/.lan/` 下的副本 |
| 模型库直启 | `models.json` 里的 `params.extra` | 生成启动命令时拼进去 |

### 路径单一来源：`scripts\*-path.bat`

以前每个脚本都写死 `set "LLAMA_DIR=D:\llama\llama-b12833-..."`，升级 llama.cpp 就得改几十个文件。现在改成：

```bat
call "%~dp0..\llama-path.bat"
```

`scripts\` 下有这么几个由程序维护的「路径文件」，**升级 / 搬家只改对应那一行，所有脚本立刻跟随**：

| 文件 | 提供的变量 | 谁维护 |
|---|---|---|
| `llama-path.bat` | `LLAMA_DIR` | 程序（每次启动按设置里的路径重写） |
| `comfy-path.bat` | `WORK_DIR` | 程序 |
| `sd-path.bat` | `SD_DIR` | 程序 |
| `strata-path.bat` | `STRATA_ROOT`、`STRATA` | 程序（设置页**选过 Strata 目录就自动重写**；留空则保留你手写的那份） |

- 程序在**每次启动脚本前**和**程序启动时**各刷新一次这几个文件，所以设置页改了路径不用手动同步
- **Strata 也一样**：设置 → 引擎路径里选中 Strata 安装目录并保存，程序会立刻把 `strata-path.bat` 重写成 `STRATA_ROOT` + `STRATA` 两行的标准版本；清空那一栏则程序不再动它，你可以自己写
- 想让新旧脚本都能跑：脚本里写 `call "%~dp0..\llama-path.bat"` 后直接用 `%LLAMA_DIR%\llama-server.exe`，不要再自己 `set`
- 路径写错时脚本会立刻报「系统找不到指定的路径」，不会悄悄用旧版本

## 局域网共享

设置页勾选「局域网共享」后，启动的服务不再只监听 127.0.0.1，而是监听 `0.0.0.0`，
局域网里的其他设备可以直接连。

- **端口另行分配**：共享时对话类跑 8090、绘图类跑 8091（可在设置页改），
  不和本机的 8092 / 8192 / 8292 抢。窗口里显示的仍是共享端口。
- **先放行防火墙**：点一次「放行防火墙」给 8090-8299 开一条入站规则，
  否则别的机器连不上（只对「专用/域」网络生效）。
- **地址看完事**：设置页和脚本详情页会显示 `http://<本机IP>:<端口>`，
  点一下复制。多网卡时会列出多个地址（Docker 的 172.x 可以忽略）。
- **端口冲突**：启动任何一个服务前都会检查目标端口；被占用时直接提示
  「端口 X 已被占用（被 python.exe PID 1234 占用）」并拒绝启动。

## 调优值标记

自动调优跑完后，详情页六个启动参数后面会跟一截小字：

| 状态 | 显示 |
|---|---|
| 参数值 = 调优值 | 灰色「调优」 |
| 手动改过 | 黄色「调优 8192」（写出调优算出来的原值，方便对照） |
| 从没调优过 | 什么都不显示 |

调优值单独存在 `models.json` 的 `tuned` 里，和当前生效的 `params` 分开，所以手工微调不会把调优基线冲掉；重新点一次「自动调优」才会刷新基线。

调优会读 GGUF 头（`general.architecture` 决定 key 前缀，比如 Qwen3.5 是 `qwen35.*`）估算 KV 缓存占用，
再按当前空闲显存（留 3GB 给 CUDA context、打 85 折）算出 ctx；`threads` 取物理核心数，`ngl` / `fa` 实测 bench 取最优。

## ComfyUI 纯净模式

装过 FreeVideo 这类插件后，它会给 ComfyUI 的首页塞一个 middleware + 前端扩展，**不管谁启动**都把界面换成它的聊天窗口（纯 ComfyUI 启动也只看到一片 "Hello there"）。

设置页「ComfyUI 界面 → 纯净模式」（默认开）解决这个：启动时自动加

```
--disable-all-custom-nodes --whitelist-custom-nodes <除接管类插件外所有自定义节点目录>
```

只把接管网页的插件排除在外，ComfyUI-Manager / kjnodes / WanVideo 这些照常加载。用插件自己的启动器打开时不受影响，仍是它自己的界面。

> 换过来之后，浏览器里那个旧标签可能还显示聊天页——那是插件注册的 Service Worker 缓存，`Ctrl+Shift+R` 强刷一次就好。

## ComfyUI 调参

ComfyUI 的参数和 llama-server 完全不是一套（它是 `main.py` 自己的命令行参数），
所以启动器给 ComfyUI / SD 单独做了一页调参，只列 `--help` 里真实存在的项：

| 项 | 对应参数 |
|---|---|
| 显存模式 | `--highvram` / `--lowvram` / `--novram` / `--gpu-only` / `--cpu` |
| 预留显存 | `--reserve-vram N` |
| Attention | `--use-[pytorch/sage/flash/split/quad/ck]-attention` |
| 内存缓存 | `--cache-ram` / `--high-ram` / `--cache-none` / `--cache-classic` |
| VAE 精度 | `--fp16-vae` / `--bf16-vae` / `--fp32-vae` / `--cpu-vae` |
| 采样预览 | `--preview-method none/auto/latent2rgb/taesd` |
| CUDA malloc | `--cuda-malloc` / `--disable-cuda-malloc` |
| 开关 | `--fast` / `--disable-smart-memory` / `--async-offload` / `--disable-auto-launch` |
| 额外参数 | 原样追加（`--fp8_e4m3fn-unet`、`--enable-triton-backend` 之类） |

保存后写进脚本的 `rem @comfy_args ...`，启动时把这一段追加到 `main.py` 那一行。
**原脚本不会被改动**——实际跑的是 `scripts/.lan/` 下的副本，调参和局域网共享共用这一套。

### 工作流作为独立启动项

调参页底部「工作流」区块扫 `ComfyUI/user/default/workflows/*.json`，
选中一个点「生成为启动项」，会复制当前 ComfyUI 脚本做成新条目（自动分配没占用的编号），
写进 `@workflow <文件名>`。之后从这个条目启动，点「打开网页」直接带着
`?workflow=<文件名>` 打开那个工作流。

## 本机环境检测

设置页顶部「检测本机环境」，只看**跑大模型真正需要的东西**（后台线程跑，不卡界面）：

| 项 | 内容 |
|---|---|
| 显卡 | 型号 / 显存 / 驱动版本（有多张会标数量） |
| CUDA | 驱动支持的 CUDA 版本（新驱动叫 `CUDA UMD Version`，老驱动叫 `CUDA Version`，两种都认）；装了 nvcc 才显示 Toolkit 版本 |
| HIP / ROCm | A 卡的 `hipconfig` 版本；N 卡没有是正常的，显示为灰色提示而不是报错 |

✅ 正常 / ⚠ 有问题 / · 纯信息。「复制报告」把结果丢进剪贴板。

## 环境变量

| 变量 | 作用 |
|---|---|
| `AI_SCRIPTS_DIR` | 强制指定数据目录 |
| `AI_LAUNCHER_DEBUG=1` | 打开慢帧日志，>8ms 的界面操作追加到 `slow.log` |
| `AI_LAUNCHER_VSYNC=0` | 关闭垂直同步（默认开） |

## 致谢

- **作者** — Hitomi Saya（[jianonline](https://github.com/jianonline)）
- **项目地址** — <https://github.com/jianonline/ai-launcher>
- **协助** — 界面设计、跨平台适配与大部分功能实现，由 AI 助手 **Saya** 一起完成。

使用 Rust 与 [eframe / egui 0.29](https://github.com/emilk/egui) 构建，MIT 许可证。

## 引擎选择

模型库导入 .gguf 时读文件头的 `general.architecture`，自动决定用哪个引擎：

| 架构 | 引擎 |
| --- | --- |
| `qwen4exp` / `qwen35moe` / `inkling2` | Strata |
| 其余（`qwen35` / `qwen2` / `gemma4` / `hy_v3` / …） | llama.cpp |
| 读不到 | llama.cpp（保守） |

详情页「引擎」那行可以手动改成 `llama.cpp` 或 `Strata`，手选优先。旁边会写清实际用哪个、依据是什么。

调参页也跟着引擎切换：llama.cpp 给 ctx / ngl / fa / threads / batch / parallel + 自动调优；Strata 只给上下文 / KV 类型 / 并行 / 启动时调参（`--tune quick`），因为它自己管显存和 KV 量化。
