# 更新日志 / Changelog

本文档记录 `ai-launcher` 的主要版本更新（中英文对照）。
This document lists notable changes to `ai-launcher` (Chinese & English).

---

## [v1.0.70] - 2026-12-02

### 简体中文

#### 修复 (Fixed)
- **修复三处输入框无法编辑**：脚本详情页「端口」、设置页「自定义出图目录」、模型库 Strata 调参页「上下文 / 并行」改用跨帧持久编辑缓冲并补充端口 `1~65535` 校验，不再每帧重置覆盖用户输入。
- **修复 Windows `stop_script` PowerShell 自杀漏杀与注入风险**：参数改走环境变量传入、校验纯数字端口、过滤 `$_.ProcessId -ne $PID` 并用 `.IndexOf()` 替代通配符 `-like`，防止强杀自身导致 ComfyUI 等后续进程漏杀。
- **修复切模型误报端口占用**：新增同步实时端口探测 `port_listening_fresh` 与 `invalidate_port_cache`，停机/清场后立即失效旧缓存，启动前做实时冲突检测。
- **消除 Strata 探活与扫描线程/重绘风暴**：`spawn_strata_probe` 加入 2.5 秒冷却并按脚本 key 隔离缓存；`strata_engines` 扫描与刷新接入 `BusyGuard` 防并发起线程；基准/调优轮询改为 250ms 节流重绘。
- **消除 PowerShell 参数注入与多线程 `set_var` UB**：`engine::set_proxy` 改为进程内互斥锁 + 子进程 `.env()` 传入；GitHub Token 与代理测试统一通过环境变量 / `curl --config -` stdin 传递，新增 URL 白名单校验与 Linux `curl` 支持。
- **修复 Windows GBK 编码误判与乱码**：`open_firewall` 改按 `ExitStatus` 判成败（解决中文 Windows 恒报失败）；Windows `all_processes` 与注册表探测强制 UTF-8 输出，修复中文模型路径与中文用户名乱码。
- **修复环境检测 GPU 信息显示错乱**：预格式化显存小数位并修正 `tf!` 占位符，恢复显存与驱动版本号正常显示。
- **修复 `Config::default()` 零值错误**：首次启动无 `config.json` 时正确使用默认配置（`comfy_pure=true`、`lan_port_chat="8090"`、`lan_port_draw="8091"`、`log_retention_days=3`）。
- **修复三处 Panic 与管道断流隐患**：`load_ops_log` 校验 ASCII 日期前缀再切片；`log_actual_path` 改用 `strip_prefix`/`strip_suffix`；`--wrap` 日志读取改用 `read_until(b'\n')` + `from_utf8_lossy` 容忍 GBK 等非 UTF-8 字节。
- **修复 `start_strata_direct`、Linux 进程树与 `sys_tool("powershell")`**：`start_strata_direct` 支持 Linux `setsid`、尊重自定义 `m.port`、先清场再实时检端口；新增子进程后台回收防止 Linux 僵尸进程锁死重启；`pid_alive` 排除 Linux 僵尸与 Windows 已退出进程、`pid_alive_cached` 按 PID 独立过期、`kill_pid_tree` 按进程组杀树；修正 `sys_tool("powershell")` 路径。
- **修复模型误删改与导入覆盖风险**：侧边栏删/改模型前拦截运行态与调优态；脚本导入防自拷贝 0 字节截断、自动补 `NN-` 前缀与重名去重；模型库导入忽略 `.gguf` 大小写并重名自动加序号后缀。
- **消除 UI 线程阻塞与超时孙进程挂死**：`run_cmd_timeout` 超时杀进程树且不再 `join` 读线程（16 MiB 上限）；`read_gguf_meta` 改为流式 `BufReader` 避免每文件预读 64MB；文件/目录选择器、引擎版本探测、代理测试、防火墙、IP 刷新、Strata API Token 读取与架构探测全部后台化。

### English

#### Fixed
- **Fixed 3 non-editable `TextEdit` fields**: Persisted input buffers across frames for Script Port (with `1..=65535` validation), Custom Output Directory, and Strata Model Context/Parallel inputs.
- **Fixed Windows `stop_script` PowerShell self-termination & injection**: Passed port/script name via environment variables, validated numeric ports, excluded `$_.ProcessId -ne $PID`, and switched from wildcard `-like` to `.IndexOf()`.
- **Fixed false port-conflict errors when switching models**: Added synchronous `port_listening_fresh` and `invalidate_port_cache`, invalidating stale 1.2s cache on stop and checking ports live before launch.
- **Eliminated Strata probe/scan thread & repaint storms**: Added 2.5s cooldown and script-keyed cache to `spawn_strata_probe`, guarded `strata_engines` scan/rescan with `BusyGuard`, and throttled benchmark/tune polling repaints to 250ms.
- **Eliminated PowerShell injection & multi-threaded `std::env::set_var` UB**: Replaced global `set_var` in `engine::set_proxy` with a mutex + child `.env()`; passed GitHub tokens and proxy URLs via env vars / `curl --config -` stdin with strict URL validation and Linux `curl` support.
- **Fixed Windows GBK/CP936 output decoding**: `open_firewall` now checks `ExitStatus::success()`; forced UTF-8 output in Windows `all_processes` and Uninstall registry lookup so Chinese model paths and usernames work reliably.
- **Fixed broken GPU VRAM/driver formatting in environment check**: Pre-formatted VRAM to 1 decimal place and fixed the `tf!` placeholder in `src/i18n.rs`.
- **Fixed zeroed `Config::default()` values**: Implemented explicit `Default` matching documented defaults (`comfy_pure=true`, `lan_port_chat="8090"`, `lan_port_draw="8091"`, `log_retention_days=3`).
- **Fixed 3 panic / broken-pipe bugs**: Safe ASCII date prefix check in `load_ops_log`, `strip_prefix`/`strip_suffix` in `log_actual_path`, and lossy `read_until(b'\n')` in `--wrap` so non-UTF-8/GBK output never breaks the pipe.
- **Fixed `start_strata_direct`, Linux process lifecycle & `sys_tool("powershell")`**: Added Linux `setsid` support, respected `m.port`, ordered cleanup before live port checks, reaped child processes in background to prevent Linux zombies, checked process exit/zombie state in `pid_alive`, made `pid_alive_cached` expire per-PID, killed Linux process groups in `kill_pid_tree`, and fixed the Windows PowerShell path in `sys_tool`.
- **Protected running models & prevented import data loss**: Blocked deleting/renaming running or tuning models from the sidebar; prevented 0-byte self-copy truncation, silent overwrites, and missing `NN-` prefixes on script import; handled case-insensitive `.gguf` and duplicate model names safely.
- **Removed UI-thread blocking & grandchild timeout hangs**: Hardened `run_cmd_timeout` to kill process trees and detach readers on timeout (16 MiB cap); rewrote `read_gguf_meta` to stream headers via `BufReader` instead of reading 64 MB upfront; moved file/directory pickers, engine version probes, proxy test, firewall, LAN IP refresh, Strata API token lookup, and arch probing to background threads.

---

## [v1.0.69] - 2026-12-02

### 简体中文

#### 修复 (Fixed)
- **Linux 直启端口冲突检查**：`start_llama_direct` 在跨平台分支之前统一先清理本启动器拉起的模型进程并执行 `port_listening` 端口占用检测，修复 Linux 端端口被占用时静默失败或撞端口的问题。
- **Strata 直启残留进程清理**：`stop_llama_direct`、`kill_owned_model_pids` 与 `kill_all_owned_pids` 在清理记录的 PID 后，始终按已记录的监听端口兜底清理实际占用端口的子服务进程树，避免 `cmd.exe` 退出后 Strata 子服务残留。
- **模型库操作按钮运行态门控**：模型库列表新增运行态检测，运行时禁用「▶ 启动 / 自动调优 / 删除」并显示绿色「运行中」标记，未运行时禁用「停止」。
- **ComfyUI 额外参数解析增强**：`ComfyParams::from_args` 支持单/双引号包裹参数（如 `--title "hello world"`）以及负数值参数（如 `--temp -0.5`），不再截断或丢失。
- **后台启停与一键停止不阻塞 UI**：脚本详情页「▶ 启动 / 停止 / 切换到此 / ■ 一键停止」以及模型库与模型详情页「▶ 启动 / 停止」统一改为后台线程执行，配合 `BusyGuard` 防止重复触发与状态残留。
- **基准测试与自动调优轮询可靠性**：`bench_handle` 与 `tune_result_handle` 引入双层 `Option` 与 `Arc<AtomicBool>` + `BusyGuard`，异常退出或失败时正确复位 busy 状态并提示错误，不再卡死或空转重绘。
- **系统探测加固（超时 / JSON / 多卡）**：
  - `run_stdout` 升级为带 15 秒超时的 `run_stdout_timeout`，超时自动终止挂起子进程。
  - 使用 `serde_json` 替换手写 JSON 字符串切片，正确处理转义引号（`\"`）与杂项前后缀。
  - Linux / Windows 显存、温度与 GPU 占用改为聚合多卡数据（多卡总显存并标注 `(Nx)`、取最高温度与最高利用率）。

#### 改进 (Changed)
- **声明 MSRV**：在 `Cargo.toml` 中明确声明 `rust-version = "1.89"`（匹配 `File::try_lock()` 最低版本要求）。
- **完善中英双语国际化**：收敛 `panels.rs`、`settings.rs`、`logs.rs`、`tune.rs`、`library.rs` 与 `main.rs` 中的硬编码中文文案至 `i18n::t` / `tf!`，并补齐 `src/i18n.rs` 全部 121 条缺失的英文翻译（435/435 全覆盖）。

### English

#### Fixed
- **Linux direct-launch port conflict check**: Unified `kill_owned_model_pids()` and `port_listening()` checks before OS-specific branches in `start_llama_direct`, preventing silent failures or port collisions on Linux.
- **Strata direct-launch orphan process cleanup**: `stop_llama_direct`, `kill_owned_model_pids`, and `kill_all_owned_pids` now always clean up the actual process tree listening on the recorded port after killing the recorded launcher PID, preventing orphaned Strata child services after `cmd.exe` exits.
- **Model library button state gating**: Model library entries now reflect live running status—disabling Start / Auto-tune / Delete and showing a green Running badge while running, and disabling Stop when stopped.
- **Quote- and negative-number-aware ComfyUI arg parsing**: `ComfyParams::from_args` now preserves quoted arguments (e.g. `--title "hello world"`) and negative numeric values (e.g. `--temp -0.5`).
- **Non-blocking background Start / Stop / Stop-All**: Script Start, Stop, Switch, and Stop-All, as well as direct model Start and Stop, now run on background threads guarded by `BusyGuard` so the UI never freezes.
- **Benchmark & auto-tune polling reliability**: Wrapped `bench_handle` and `tune_result_handle` with nested `Option` plus `Arc<AtomicBool>` and `BusyGuard` so failures or panics cleanly clear busy state and stop repaint loops.
- **System probe hardening (timeouts, JSON, multi-GPU)**:
  - Upgraded `run_stdout` to `run_stdout_timeout` (15s timeout with forced kill on hung commands).
  - Replaced hand-rolled JSON slicing with `serde_json` to handle escaped quotes (`\"`) and surrounding noise safely.
  - Aggregated multi-GPU metrics on Linux & Windows (total VRAM with `(Nx)` suffix, peak temperature, and peak utilization).

#### Changed
- **Declared MSRV**: Added `rust-version = "1.89"` to `Cargo.toml` (required by `File::try_lock()`).
- **Complete Chinese/English i18n coverage**: Migrated remaining hardcoded Chinese UI strings across `panels.rs`, `settings.rs`, `logs.rs`, `tune.rs`, `library.rs`, and `main.rs` to `i18n::t` / `tf!`, adding 121 missing English translations in `src/i18n.rs` (435/435 covered).

---

## [v1.0.68] - 2026-12-02

### 简体中文
- 修复 `.bat` 端口修改（识别 `rem @port` 并保留 `set "PORT=..."` 包裹）。
- 修复 `commit_line` 按字节切片导致中文日志超 60KB 时 UTF-8 边界 panic。
- 修复 `App::drop` 无条件按镜像名 `taskkill` 误杀外部同名进程，改为仅按已记录 PID 精确清理。
- `config.rs` 与 `model_store.rs` 改为临时文件 + 原子 rename 写入，并补齐 `tuned.kv` / `tuned.tune` 序列化。
- 用量统计持久化每端口 `last` 基线，防止重启启动器后重复累计历史 token。
- 保留 `ComfyParams::from_args` 未知参数取值、补齐 `start_script` 早退路径标记清理、后台化模型切换与 Strata 调参计划查询、统一引入 `BusyGuard` 并在失焦/回车时保存日志保留天数。

### English
- Fixed `.bat` port updates (`rem @port` detection and preserving `set "PORT=..."` quoting).
- Fixed UTF-8 boundary panic in `commit_line` when trimming Chinese logs beyond 60 KB.
- Replaced global image-name `taskkill` in `App::drop` with PID-scoped cleanup so external processes are never killed.
- Switched `config.rs` and `model_store.rs` to atomic write-and-rename and persisted `tuned.kv` / `tuned.tune`.
- Persisted per-port `last` usage baseline to prevent duplicate token counting across launcher restarts.
- Preserved unknown flag values in `ComfyParams::from_args`, cleaned launch marks on `start_script` early errors, moved model switching and Strata plan lookup off the UI thread, introduced `BusyGuard`, and saved log retention days on blur/Enter.

---

## [v1.0.67] - 2026-12-02

### 简体中文
- 修复窗口拖动每 3 秒卡顿问题（端口与进程探活全面后台化），新增 Strata 用量统计支持。
- 修复 `llama` 标签页运行时预填速度、解码速度与草稿接受率一直显示 `-/-` 的问题（兼容 `--wrap` 中文日志并新增 `/metrics` & `/props` 后台探活）。
- 拆分 `main.rs` 与 `script.rs` 为模块化子目录结构，修复 `Cargo.toml` 平台依赖与 `engine.rs` 重复代理参数。

### English
- Fixed periodic 3-second window-drag stutter by moving port/process probing to background threads, and added Strata usage metrics support.
- Fixed llama runtime metrics (prefill speed, decode speed, draft acceptance rate) showing `-/-` via `--wrap` log parsing and background `/metrics` & `/props` probing.
- Modularized `main.rs` and `script.rs` into sub-modules, and fixed platform dependency config in `Cargo.toml` and duplicate proxy flags in `engine.rs`.
