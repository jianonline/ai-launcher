# 更新日志 / Changelog

本文档记录 `ai-launcher` 的主要版本更新（中英文对照）。
This document lists notable changes to `ai-launcher` (Chinese & English).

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
