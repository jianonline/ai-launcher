# 更新日志 / Changelog

本文档记录 `ai-launcher` 的主要版本更新（中英文对照）。
This document lists notable changes to `ai-launcher` (Chinese & English).

---

## [v1.5.19] - 2027-01-01

### 简体中文

#### Strata 0.2.47 适配与多轮深度审计修复
- **Strata 0.2.47（Control / 引擎 `0.1.99`）适配 (`src/script/launch/direct.rs`, `src/script/tune/{strata_cfg,strata_series}.rs`, `src/system/strata.rs`, `src/ui/library/health.rs`, `src/ui/settings/engines.rs`, `src/ui/tune/model_strata.rs`, `lang/en.json`)**：
  - **NemoChonk KV 与视觉**：新增 `bf16 / q8_0 / q4_0 / fp8` KV 格式与 `int8/q8`、`int4/q4`、`e4m3/f8_e4m3` 别名归一化；支持 `--no-vision` 识别与开关清理；识别 `.strata` v3.1 `architecture: "nemochonk_*"`；兼容 `#12332` 占位 `"drafting": "off"`（区分显式关闭与 `--mtp-dir` / `--mtp-gguf`）。
  - **Hy4.1-Flash 双引擎与 Engram 量化**：补齐 `hy4.1-flash / hy4.1_flash / hy4.1` 架构与 `hy4_engram_quant` 识别；设置页同时检测到 `strata-hy4` 与 `strata-hy4-gguf` 时显示 `双引擎 · SQ + GGUF` 标签；导入路径绝对化补齐 `--conversation-spill-dir`；`engine-dsv41` 探测改为选取最新版本执行 `--families` 并注册 `dsv41 / deepseek41`。
  - **Inkling-2 与提示文案**：`inkling2` 自动剥离不兼容的 `--prompt-cache-spread`；更新 KV（NemoChonk `0.2.47+` `q8_0/q4_0/fp8`）与视觉（全 GPU 弹性视觉，Qwen3.8-Flash-Next 保留 `<23 GB / Intel CPU`）提示文案；`lang/en.json` 新增 `双引擎 · SQ + GGUF` 等词条（共 2,416 键，0 重复，0 占位符错配）。
- **多轮全仓深度审计修复（累计 12 轮只读审计收敛清零）**：
  - **配置解析与脚本安全 (`src/script/tune/{strata_cfg,strata_series}.rs`, `src/script/launch/export.rs`, `src/script/companions.rs`)**：
    - 统一 `cfg_arch_lower` 跳过空/`null` `"arch"` 回退 `"architecture"`，覆盖全部 `strata_cfg_is_*_engine` 谓词及 `default_ctx_flag` / `default_kv_flag`（补齐 `qwen4_moe` 与缺省 `arch` 的 Qwen4 `.strata` 兜底）。
    - `load_strata_vision_from_config` 新增 `flag_value_last` 并按 `user_args` 最后出现顺序判定 `--no-vision` / `--vision`（含裸开关）/ `--vision-mode` / `--vision-shard` / `--mmproj`；`save_strata_vision_to_config` 统一以 `eff_enabled` 写入 `ui_vision_enabled` / `ui_vision_device` / `vision` 对象并同步 `own_gguf_files.mmproj`。
    - `absolutize_imported_script_paths` 改用平台区分转义（POSIX 单引号 `escape_sh_single`；`.bat` `%`→`%%` 并补齐 `& | ^ ! ( ) , ; =` 引号），收紧 `is_posix_sh` / `has_bat_markers`（剥离 UTF-8 BOM、跳过注释、区分 `set <ident>=` 与 `set -euo pipefail`）；`export.rs` 拦阻 Windows 保留设备名。
    - `strata_series.rs` 消除 `q4_lite` 父目录与 `qwen4-35b-a3b` 对其它家族的误抢占，补齐 Glimmer / DSV41 hint 键与 `deepseek41`；`companions.rs` 补齐 `qwen3.8` / `qwen38`、`qwen3.6` / `qwen36`、`hy4.1`。
    - `idle_unload_s` 保留 CLI `--idle-unload` 与顶层非 60s 倍数秒级精度；清除 CLI `--drafting off` 同步清理 `qwen4_mtp_mode: "off"`，并支持大小写不敏感 `supports_top_drafting`；验证失败前不再误清已有配置值。
  - **进程生命周期、路由与更新器 (`src/script/process.rs`, `src/script/launch/stop.rs`, `src/router.rs`, `src/system/{strata,update_net}.rs`, `src/update.rs`, `src/model_hub.rs`)**：
    - `kill_recorded_port_owner` 区分 `pid_was_ours`：确认自有 PID 时不再拿显示名/脚本名误拦孤儿进程清理；否则仅在命令行非空且满足字符边界匹配（`cmd_has_stem_boundary`、`chars().count() >= 3`）时动手。
    - `router.rs` `prune_dead_active` 加 `launch_lock.try_lock()` 与 `in_flight` `SeqCst` / `generation` 双检；chunked `raw_limit` 计入分块头与 trailer 开销；`nemochonk` 全路径统一剥离 `enable_thinking: false` 并清理空的 `chat_template_kwargs: {}`。
    - `update.rs` 修复 `zip_safe()` 的 `&&` 短路、macOS 无 CLT 弹窗规避与 `unzip -Z -l` fail-closed，修复 `is_curl_range_retryable` 在续传重试期间误禁 416 回退，并用 `verified_part_hash` 避免重复 SHA-256；`model_hub.rs` 改为无损 `OsString` `.part` 路径并直传 `cmd.arg("-o").arg(&part)`。
    - `update_net.rs` 新增 `parse_json_value_matching`（流式跳过前导 `{...}` 噪声与桩对象，容忍尾部 `}` 日志，统一支持 `/engine/offered` 与 `/app/offered` 字符串/对象）；`StrataShapeUpdate::outdated()` 与设置页徽章对齐 `non_installable` 与 `installed` 状态。
  - **模型库、健康体检、缓存与 UI (`src/model_store.rs`, `src/ui/library/{health,mod}.rs`, `src/ui/helpers/cache.rs`, `src/ui/panels/{chat,model_detail,script_detail,sidebar_actions}.rs`, `src/ui/tune/{model_strata,strata_script}.rs`)**：
    - 抽出 `model_store::strata_default_kv_tag` 与 `strata_supports_kv_offload` 统一多处口径；`strata_drift_known_shape` 在 `detect_strata_config_drift` 与 `auto_fix_model_issue` 之间共享，未知 shape 保留 `effort` 并集避免误折叠与死循环。
    - 新增异步 `strata_cfg_effort_shape_cached`（区分 `Some("")` 与 `None`），消除 `model_strata.rs` 每帧读盘并统一绑定 `matched_cfg` / `cfg_path` 防止跨模型残留 `self.strata_cfg_path`；重命名/删除同步维护 `chat_ui.synced_model_key`；补齐 `cache.rs` 全部路径缓存键 `norm_path_cmp` 归一化。
  - 新增/扩展回归测试（`cargo test --offline --bin ai-launcher`: **480 passed / 0 failed / 1 ignored**，`cargo clippy --offline --all-targets -- -D warnings`: 0 警告）。

### English

#### Strata 0.2.47 Adaptation & Multi-Round Deep Audit Fixes
- **Strata 0.2.47 (Control / engine `0.1.99`) Adaptation (`src/script/launch/direct.rs`, `src/script/tune/{strata_cfg,strata_series}.rs`, `src/system/strata.rs`, `src/ui/library/health.rs`, `src/ui/settings/engines.rs`, `src/ui/tune/model_strata.rs`, `lang/en.json`)**:
  - **NemoChonk KV & Vision**: Added `bf16 / q8_0 / q4_0 / fp8` KV handling and `int8/q8`, `int4/q4`, `e4m3/f8_e4m3` normalization; recognized/cleared `--no-vision`; handled `.strata` v3.1 `architecture: "nemochonk_*"`; handled `#12332` placeholder `"drafting": "off"` (distinguishing explicit off and `--mtp-dir` / `--mtp-gguf`).
  - **Hy4.1-Flash Dual Engine & Engram Quant**: Added `hy4.1-flash / hy4.1_flash / hy4.1` and `hy4_engram_quant` recognition; surfaced `Dual engine · SQ + GGUF` chip only when both `strata-hy4` and `strata-hy4-gguf` are present; absolutized `--conversation-spill-dir` on import; probed only the latest `engine-dsv41` executable for `--families` and registered `dsv41 / deepseek41`.
  - **Inkling-2 & Hints**: Stripped incompatible `--prompt-cache-spread` on `inkling2`; updated KV (NemoChonk `0.2.47+` `q8_0/q4_0/fp8`) and Vision (all-GPU elastic vision, keeping Qwen3.8-Flash-Next `<23 GB / Intel CPU`) hints; updated `lang/en.json` (2,416 keys, 0 duplicates, 0 placeholder mismatches).
- **Multi-Round Deep Audit Fixes (12 read-only audit passes to convergence)**:
  - **Config Parsing & Script Safety (`src/script/tune/{strata_cfg,strata_series}.rs`, `src/script/launch/export.rs`, `src/script/companions.rs`)**:
    - Added `cfg_arch_lower` skipping empty/`null` `"arch"` to fall back to `"architecture"` across all `strata_cfg_is_*_engine` predicates, `default_ctx_flag`, and `default_kv_flag` (including `qwen4_moe` and arch-less Qwen4 `.strata` fallback).
    - Added `flag_value_last` and last-seen precedence across `--no-vision`, bare/valued `--vision`, `--vision-mode`, `--vision-shard`, and `--mmproj` in `load_strata_vision_from_config`; unified `eff_enabled` across `save_strata_vision_to_config` (`ui_vision_enabled`, `ui_vision_device`, `vision` object creation, and `own_gguf_files.mmproj`).
    - Made `absolutize_imported_script_paths` platform-aware (POSIX single-quoted `escape_sh_single`; `.bat` `%`→`%%` with `& | ^ ! ( ) , ; =` quoting) and tightened `is_posix_sh` / `has_bat_markers` (UTF-8 BOM stripping, comment skipping, `set <ident>=` vs `set -euo pipefail`); prefixed Windows reserved device names in `export.rs`.
    - Prevented `q4_lite` parent-dir and `qwen4-35b-a3b` hijacking in `strata_series.rs`, aligned Glimmer/DSV41 hint keys and `deepseek41`; added `qwen3.8`/`qwen38`, `qwen3.6`/`qwen36`, and `hy4.1` in `companions.rs`.
    - Preserved non-60s-multiple `idle_unload_s` from CLI `--idle-unload` and top-level keys; cleared `qwen4_mtp_mode: "off"` when clearing CLI `--drafting off`, with case-insensitive `supports_top_drafting`; validated config values before clearing existing keys.
  - **Process Lifecycle, Router & Updater (`src/script/process.rs`, `src/script/launch/stop.rs`, `src/router.rs`, `src/system/{strata,update_net}.rs`, `src/update.rs`, `src/model_hub.rs`)**:
    - Fixed `kill_recorded_port_owner` so confirmed owned PIDs never false-skip renamed models/scripts, while `!pid_was_ours` requires non-empty cmdline and `cmd_has_stem_boundary` with `chars().count() >= 3`.
    - Hardened `router.rs` `prune_dead_active` with `launch_lock.try_lock()`, `SeqCst` `in_flight`, and `generation` checks; accounted for chunk overhead/trailers in chunked `raw_limit`; consistently stripped `enable_thinking: false` and empty `chat_template_kwargs: {}` on `nemochonk`.
    - Fixed `update.rs` `zip_safe()` `&&` chaining, macOS CLT stub avoidance, and fail-closed `unzip -Z -l`; fixed `is_curl_range_retryable` to keep working while resume is active; tracked `verified_part_hash` to avoid double SHA-256; switched `model_hub.rs` `.part` paths and `curl -o` args to lossless `OsString`.
    - Added `parse_json_value_matching` in `update_net.rs` to tolerate leading `{...}` stubs and trailing `}` logs (supporting string/object `/engine/offered` and `/app/offered`); aligned `StrataShapeUpdate::outdated()` and engine UI badges on non-installable and `installed` statuses.
  - **Store, Health, Cache & UI (`src/model_store.rs`, `src/ui/library/{health,mod}.rs`, `src/ui/helpers/cache.rs`, `src/ui/panels/{chat,model_detail,script_detail,sidebar_actions}.rs`, `src/ui/tune/{model_strata,strata_script}.rs`)**:
    - Centralized `model_store::strata_default_kv_tag` and `strata_supports_kv_offload`; shared `strata_drift_known_shape` between `detect_strata_config_drift` and `auto_fix_model_issue`, preserving effort union on unknown shapes.
    - Added async `strata_cfg_effort_shape_cached` (preserving `Some("")` vs `None`), eliminating per-frame disk I/O in `model_strata.rs` and binding lookups to `matched_cfg`/`cfg_path` instead of stale `self.strata_cfg_path`; synced `chat_ui.synced_model_key` across rename/delete/switch paths; completed `norm_path_cmp` normalization across remaining `cache.rs` path caches.
  - Added/expanded regression tests (`cargo test --offline --bin ai-launcher`: **480 passed / 0 failed / 1 ignored**, `cargo clippy --offline --all-targets -- -D warnings`: 0 warnings).

---

## [v1.5.18] - 2026-12-30

### 简体中文

#### Strata 0.2.45–0.2.46 适配与四轮深度审计修复
- **KV 驻留与弹性增长 (`src/script/tune/strata_cfg.rs`, `src/script/launch/direct.rs`, `src/script/tune/mod.rs`, `src/ui/tune/{model_strata,strata_script}.rs`)**：
  - 放开 `NemoChonk` 与 `Hy4.1-Flash` 的 `--kv-resident`（含 `0` = 显式禁用自动常驻）与顶层 `kv_resident` 读写；支持 `--no-kv-grow` 与顶层 `kv_grow` 布尔往返。
  - `apply_strata_tune` 按 shape 门控 Inkling 专属 flag 与 `--kv-resident`；一键显存配参放开 `strata-nemochonk` / `strata-hy4` 的 `allow_strata_kv_resident`；非 `--config` 脚本自动保存补齐 `kvr_ok` 校验守卫并更新 `kv_resident = "0"` 提示文案。
- **Hy4.1-Flash / Qwen4 目录、伴生与视觉 (`src/script/tune/{strata_series,strata_cfg}.rs`, `src/script/companions.rs`, `src/ui/library/{cards,scanner}.rs`, `src/ui/panels/{model_form,script_detail}.rs`)**：
  - 补齐 Hy4.1-Flash 官方 `ISTA-DASLab GSQ-RCO` 构建档位（及旧别名）与裸 `"hy4.1"`，补齐 Qwen4 14 个额外 Unsloth 构建名（Dynamic v3.5）。
  - `ModelCompanions` 新增独立 `engram` 字段避免混入或抢占 `ngram`，并在卡片/表单/共享统计中展示 `Engram ✓`。
  - 补齐 Hy4.1-Flash `--vision-shard` / `vision_mode` / `hy4_vision` / `hy4_engram` / `hy4_dfly` 读写、关闭再重开保留键与 `own_gguf_files.mmproj` 同步清理；`vis_flag_explicit_off` 识别 `--vision-mode off` 与顶层 `vision_mode: "off"`；导入脚本路径绝对化新增 `--vision-shard` 与 `--session-cache-dir`。
  - 收紧 `exe` 的 `"hy4"` 匹配为可执行文件名，排除 `strata_cfg_is_qwen4_engine` 与其它 shape 的碰撞；`strata_config_args_are_compatible` 与 `repair_incompatible_strata_config_args` 统一覆盖 `user_args` / `args` / `args_written`；Qwen4 脚本详情徽章与 `model_detail.rs` 对齐。
- **推理强度、聊天与遥测 (`src/model_store.rs`, `src/router.rs`, `src/script/metrics.rs`, `src/ui/panels/chat.rs`)**：
  - 补齐 `"hy4"` 全链路 `effort` 家族映射（`none / low / high / max`）；`sync_active_profile` 切向 llama 时同步清理 `no_think` 别名；内置聊天按 Strata shape 归一化并动态生成下拉选项（含已停止模型兜底）。
  - `http_get_auth_status` 统一归一化并校验端口（1–65535）。
- **更新检测、健康修复、生命周期与安全 (`src/system/{strata,update_net}.rs`, `src/ui/settings/engines.rs`, `src/ui/library/health.rs`, `src/ui/helpers/cache.rs`, `src/ui/panels/model_detail.rs`, `src/script/launch/{export,stop}.rs`, `src/script/process.rs`, `src/update.rs`, `src/model_hub.rs`)**：
  - `StrataShapeUpdate` 解析并保留 `status` / `note` / `reasons`（含 `withdrawn` 撤回与自动回滚等待新版状态）；设置页展示状态徽章与 hover 说明，主引擎 `offered` 为空时不再误标「已是最新」；`parse_json_value` 容忍前导含 `{` 日志并限制回溯次数。
  - 修复 `StrataConfigDrift` 自动修复误清 `strata-*.json` 中模型库留空字段；Windows 导出 `.bat` 文件名清洗补齐 `& ^ % !`；停止失败时保留 PID / `launch_mark` / `port_override` 追踪。
  - `update.rs` 复用 `model_hub::is_curl_range_retryable` 移除宽松 `"416"` 子串匹配；`build_unix_update_script` 的 `zip_safe()` `unzip` 回退校验退出码/非空输出并拦截 symlink；`cache.rs` 统一 `norm_path_cmp` 缓存键；自动 A/B 对比改为推理期后台采样峰值显存。
  - `lang/en.json` 新增 7 条英文词条（共 2,415 键，0 重复，0 占位符不匹配）；新增/扩展回归测试（`cargo test --offline --bin ai-launcher`: **479 passed / 0 failed / 1 ignored**，`cargo clippy --offline --all-targets -- -D warnings`: 0 警告）。

### English

#### Strata 0.2.45–0.2.46 Adaptation & 4-Round Deep Audit Fixes
- **KV Residency & Elastic Growth (`src/script/tune/strata_cfg.rs`, `src/script/launch/direct.rs`, `src/script/tune/mod.rs`, `src/ui/tune/{model_strata,strata_script}.rs`)**:
  - Enabled `--kv-resident` (including `0` to disable auto-resident) and top-level `kv_resident` round-tripping for `NemoChonk` and `Hy4.1-Flash`, plus `--no-kv-grow` and top-level `kv_grow` boolean round-tripping.
  - Gated Inkling-only flags and `--kv-resident` by shape in `apply_strata_tune`; enabled `allow_strata_kv_resident` for `strata-nemochonk` / `strata-hy4` in auto-tuning; added missing `kvr_ok` autosave guards for non-config Strata scripts and updated `kv_resident = "0"` hints.
- **Hy4.1-Flash / Qwen4 Catalogs, Companions & Vision (`src/script/tune/{strata_series,strata_cfg}.rs`, `src/script/companions.rs`, `src/ui/library/{cards,scanner}.rs`, `src/ui/panels/{model_form,script_detail}.rs`)**:
  - Added Hy4.1-Flash official `ISTA-DASLab GSQ-RCO` builds (plus legacy aliases and bare `"hy4.1"`) and 14 additional Qwen4 Unsloth builds (Dynamic v3.5).
  - Split `ModelCompanions.engram` from `ngram` so `*Engram*` files never collide with or override N-gram companions, and wired `Engram ✓` chips and shared-companion counting.
  - Added Hy4.1-Flash `--vision-shard` / `vision_mode` / `hy4_vision` / `hy4_engram` / `hy4_dfly` support, preserved `hy4_vision` across off→on toggles, cleaned matching `own_gguf_files.mmproj` on disable, treated `--vision-mode off` / `vision_mode: "off"` as disabled, and absolutized `--vision-shard` and `--session-cache-dir` on import.
  - Scoped `"hy4"` executable matching to the basename only, prevented `strata_cfg_is_qwen4_engine` from matching other shapes, aligned `strata_config_args_are_compatible` and `repair_incompatible_strata_config_args` across `user_args`/`args`/`args_written`, and aligned Qwen4 script badges with `model_detail.rs`.
- **Reasoning Effort, Chat & Telemetry (`src/model_store.rs`, `src/router.rs`, `src/script/metrics.rs`, `src/ui/panels/chat.rs`)**:
  - Added full `"hy4"` `effort` normalization/choices (`none / low / high / max`), cleared `no_think` aliases when switching back to llama.cpp, and made built-in chat payloads and effort dropdowns shape-aware (including stopped-model fallback).
  - Normalized and validated ports (1–65535) inside `http_get_auth_status`.
- **Updater, Drift Repair, Lifecycle & Safety (`src/system/{strata,update_net}.rs`, `src/ui/settings/engines.rs`, `src/ui/library/health.rs`, `src/ui/helpers/cache.rs`, `src/ui/panels/model_detail.rs`, `src/script/launch/{export,stop}.rs`, `src/script/process.rs`, `src/update.rs`, `src/model_hub.rs`)**:
  - Parsed and surfaced `status`/`note`/`reasons` on `shape_engines[]` (including `withdrawn` and auto-rollback states), stopped showing "up to date" when main `engine_offered` is empty, and hardened `parse_json_value` against braced log prefixes and quadratic backtracking.
  - Fixed `StrataConfigDrift` auto-repair to overlay only drifted/non-empty fields instead of wiping untouched JSON keys; stripped `& ^ % !` from Windows exported `.bat` filenames; kept PID/`launch_mark`/`port_override` tracking when `kill_pid_tree` fails.
  - Reused `model_hub::is_curl_range_retryable` in `update.rs`, hardened `build_unix_update_script`'s `unzip` fallback against empty/error output and symlinks, normalized `strata_cfg_*` cache keys with `norm_path_cmp`, and sampled peak VRAM during auto A/B benchmarks instead of only after completion.
  - Updated `lang/en.json` (+7 keys, 2,415 total, 0 duplicates, 0 placeholder mismatches) and expanded regression tests (`cargo test --offline --bin ai-launcher`: **479 passed / 0 failed / 1 ignored**, `cargo clippy --offline --all-targets -- -D warnings`: 0 warnings).

---

## [v1.5.17] - 2026-12-28

### 简体中文

#### 四轮全仓深度审计与安全加固 (4-Round Audit & Hardening)
- **安全与鉴权加固 (`src/config.rs`, `src/proc.rs`, `src/wrap.rs`, `src/router.rs`, `src/router_anthropic.rs`, `src/engine.rs`, `src/update.rs`, `src/system/update_net.rs`, `src/script/launch/{script_run,export}.rs`)**：
  - `generate_router_api_key` 移除可预测降级分支，强熵源失败时拒绝保存 LAN 配置；Windows `.cmd`/`.bat` 加固 `/d /v:off`、元字符校验与 `script_run.rs` 拒执危险路径；导出 `.sh` 与 `.lan/` 副本在 Unix 改用 `0o700`。
  - 统一路由（含 Anthropic `/v1/messages`）CORS 收窄为同源或本机回环（要求 `http(s)://`、拒绝 userinfo `@` 与非法端口）；本机模式校验 `Host` 防 DNS rebinding；限制转发路径为 `/v1/*` 白名单并拦截穿越；`GET /v1/models/<id>` 直返快照，未匹配路径返回 404 不再冷启动默认模型。
  - 引擎更新 SHA-256 校验改为 fail-closed，Unix `curl` 全量补齐 `--proto =https --proto-redir =https` 与 GitHub 主机白名单；解压前增加 zip/tar 路径穿越与软链检查；更新/下载目录私有化并拒绝软链跟随。
- **并发、进程生命周期与数据安全 (`src/ui/panels/{tools,strata_monitor,bg_results,actions,mod}.rs`, `src/script/{process,metrics}.rs`, `src/script/launch/{direct,stop,script_run}.rs`, `src/main.rs`)**：
  - 硬链接去重增加双哈希前后元数据与身份复核（防 TOCTOU）、Windows 单句柄 `SetFileInformationByHandle` 安全删除、`file_index == 0` / `nlinks >= 2` 统一校验、组外 `keep_src` 不丢组、扫描/比对/去重互斥及保留设备名拦截；伴随查重增加全量 SHA-256 复核。
  - 修复 Linux `/proc/<pid>/stat` `starttime` 下标 `.nth(18) → .nth(19)`；`script_run.rs` 在 `spawn` 后立即登记 PID；`process.rs` 串行化持久化快照写盘并让 `kill_pid_tree` 返回 `Result<(), String>`；`stop_*` 接入 `launch_serial_lock`（内部使用 `stop_script_unlocked` 防死锁）；`App::drop` 优先调用 `kill_all_owned_pids()`。
  - 路由增加按代次 `in_flight` 保护（切模型等待排空或返回 503，不强杀流式输出）、停机短读超时退出，并在调优/测速/引擎更新期间自动暂停；Strata SSE 线程补齐 RAII 守卫与代次校验。
  - `stage_external_shards_into_model_dir` 与 `stage_strata_ple_into_model_dir` 统一 `si != 0` 与临时链接原子替换/回滚；Strata 临时运行配置改用私有唯一文件并上报写失败。
- **网络、代理、协议与解析修复 (`src/model_hub.rs`, `src/script/{metrics,companions,comfy}.rs`, `src/router_anthropic.rs`, `src/system/{env,proc_gpu,update_net}.rs`, `src/script/tune/{mod,gguf,strata_cfg}.rs`)**：
  - `http_get_auth_status` 严格校验响应体完整与 3s 总超时，杜绝截断 Prometheus 触发误重启双倍累计；`quick_chat_bench_stream` 与 `openai_to_anthropic_response` 不再吞错；`decode_chunked_body_bytes` 兼容裸 `\n` 并保留已解码内容。
  - `model_hub.rs` 移除宽泛 `"416"` 子串匹配防误删 `.part`，并添加 `--speed-limit 1024 --speed-time 60`；Windows PowerShell 代理支持 `user:pass@` 凭据并显式禁用直连默认代理，全仓库统一清理 `NO_PROXY`/`no_proxy`。
  - 修复 Anthropic 混排 `tool_result`/`tool_use`/`text` 顺序、未开块调用被清、合成 ID 碰撞与流式 `Content-Length` 截断；统一 `resolve_backend_bearer` 覆盖聊天、快捷测速、遥测与用量轮询。
  - 修复 Strata 脚本 `idle_unload` 分钟/秒 60 倍错位、移除退役 `--set lazy-load=1`、按 shape 过滤 Inkling 专属 flag、补齐 `effort` 分 shape 与 `--mtp auto` 全调用点、保留行尾续行符。
  - 修复跨平台细节：Windows 下 `.sh` 副本保持 LF 与 `sh_quote_arg`、统一 `strip_win_extended_prefix` 处理 `\\?\UNC\`、Unix `cut -c` 改 UTF-8 安全截断、macOS `detached_cmd` `process_group(0)`、Linux `physical_cores()` 与 `lan_ips()` 回退、`amdhip64*.dll` 排序、`nvidia-smi` 右对齐、通用分片与 `Model-1-of-10.gguf`。
- **UI、调参、国际化与测试 (`src/ui/**`, `lang/en.json`)**：
  - 修复 Strata 监控 HTTP 轮询快照丢失（`strata_probe_seq`）、`total_model_file_size` 统一与显存双计、聊天重新生成预校验、模型改名/脚本改分类迁移 `chat_store`、拖放错误/busy 守卫、`QuickChatDone.is_bench` 隔离、倒计时重绘、`model_strata` 自动保存与 `ignored` 提示、引擎更新写配置失败保留状态、以及 `CardSig` 高度键。
  - `lang/en.json` 补齐 45 条新增英文译文；新增 38 条回归单测（`cargo test --offline --bin ai-launcher`: **478 passed / 0 failed / 1 ignored**，`cargo clippy --offline --all-targets -- -D warnings`: 0 警告）。

### English

#### 4-Round Deep Audit & Hardening
- **Security & Auth (`src/config.rs`, `src/proc.rs`, `src/wrap.rs`, `src/router.rs`, `src/router_anthropic.rs`, `src/engine.rs`, `src/update.rs`, `src/system/update_net.rs`, `src/script/launch/{script_run,export}.rs`)**:
  - Removed predictable fallback in `generate_router_api_key` (fails closed); hardened Windows `.cmd`/`.bat` handling (`/d /v:off`, metacharacter checks, refuse unsafe paths in `script_run.rs`); wrote exported `.sh` and `.lan/` copies with mode `0o700` on Unix.
  - Narrowed router & Anthropic `/v1/messages` CORS to same-origin/loopback (`http(s)://` only, rejecting userinfo `@` and invalid ports); validated `Host` in local mode against DNS rebinding; enforced `/v1/*` proxy allowlist and traversal blocking; served `GET /v1/models/<id>` from snapshot and returned 404 for unmatched routes instead of cold-starting a default model.
  - Made engine updater SHA-256 checks fail-closed; added `--proto =https --proto-redir =https` and GitHub host allowlists across Unix/Windows update paths; added archive zip/tar path-traversal and symlink checks; moved staging to private directories with symlink rejection.
- **Concurrency, Lifecycle & Data Safety (`src/ui/panels/{tools,strata_monitor,bg_results,actions,mod}.rs`, `src/script/{process,metrics}.rs`, `src/script/launch/{direct,stop,script_run}.rs`, `src/main.rs`)**:
  - Added pre/post-hash metadata and identity verification in hardlink dedupe (TOCTOU fix), Windows single-handle `SetFileInformationByHandle` delete, unified `file_index != 0` / `nlinks >= 2` checks, group preservation when `keep_src` is external, scan/compare/dedupe mutexes, reserved NTFS name rejection, and full SHA-256 verification for companion dedupe.
  - Fixed Linux `/proc/<pid>/stat` `starttime` index (`.nth(18) → .nth(19)`); recorded script PIDs immediately after spawn; serialized `launch_pids`/`overrides` disk writes; changed `kill_pid_tree` to return `Result<(), String>`; guarded `stop_*` with `launch_serial_lock` (`stop_script_unlocked` internally); prioritized `kill_all_owned_pids()` in `App::drop`.
  - Added per-backend `in_flight`/generation draining before model switch (503 if still busy), short poll loops checking `stop_flag` on streaming proxies, automatic router pause during tuning/benchmark/update jobs, and RAII + generation guards on Strata SSE telemetry threads.
  - Unified `si != 0` and temp-link atomic swap/rollback across shard & PLE staging; moved Strata temporary JSON configs to private unique files and propagated write errors.
- **Networking, Proxy, Protocols & Parsing (`src/model_hub.rs`, `src/script/{metrics,companions,comfy}.rs`, `src/router_anthropic.rs`, `src/system/{env,proc_gpu,update_net}.rs`, `src/script/tune/{mod,gguf,strata_cfg}.rs`)**:
  - Required complete response bodies and a 3s deadline in `http_get_auth_status` to prevent truncated Prometheus reads from double-counting `usage.json`; surfaced stream errors in `quick_chat_bench_stream` and HTTP 200 error bodies in `openai_to_anthropic_response`; accepted bare `\n` in `decode_chunked_body_bytes` without discarding decoded output.
  - Narrowed `is_curl_range_retryable` to explicit HTTP 416 errors and added `--speed-limit 1024 --speed-time 60` in `model_hub.rs`; supported `user:pass@` proxy credentials on Windows PowerShell, disabled default proxy in direct mode, and cleared inherited `NO_PROXY`/`no_proxy`.
  - Fixed Anthropic mixed `tool_result`/`tool_use`/`text` ordering, unopened pending tool preservation, synthetic ID collisions, and non-chunked stream `Content-Length` bounding; unified `resolve_backend_bearer` across chat, quick bench, telemetry, and usage polling.
  - Fixed 60× `idle_unload` minutes/seconds mismatch in Strata script tuning, stopped writing retired `--set lazy-load=1`, filtered Inkling-only flags by shape, completed shape-aware `effort` and `--mtp auto` paths, and preserved attached trailing continuations.
  - Fixed cross-platform bugs: LF + `sh_quote_arg` for `.sh` copies on Windows, unified `strip_win_extended_prefix` for `\\?\UNC\`, UTF-8-safe progress truncation in Unix Strata installer, macOS `process_group(0)`, Linux `physical_cores()` and `lan_ips()` fallbacks, `amdhip64*.dll` sorting, right-anchored `nvidia-smi` CSV, generic shard scoring, and unpadded `Model-1-of-10.gguf`.
- **UI, Tuning, i18n & Tests (`src/ui/**`, `lang/en.json`)**:
  - Fixed dropped HTTP-polled Strata snapshots (`strata_probe_seq`), local-only `m.file_size` and VRAM double-counting, chat regenerate pre-validation, `chat_store` rename/move migration, drag-and-drop message/busy guards, `QuickChatDone.is_bench` separation, timed-confirm repaints, `model_strata` autosave validation and `ignored` surfacing, engine apply retry/error handling, and `CardSig` height keys.
  - Added 45 missing English translations to `lang/en.json`; added 38 regression tests (`cargo test --offline --bin ai-launcher`: **478 passed / 0 failed / 1 ignored**, `cargo clippy --offline --all-targets -- -D warnings`: 0 warnings).

---

## [v1.5.16] - 2026-12-27

### 简体中文

#### Strata 0.2.38–0.2.44 全量适配 (Strata Adaptation)
- **新模型家族与引擎识别 (`src/system/strata.rs`, `src/script/tune/strata_series.rs`)**：
  - 补齐 `Muse-Glimmer 1.5 30B (glimmer)`、`DeepSeek-V4.1-Flash (dsv41)`、`Hy4.1-Flash (hy4)` 的架构判定、显示名、构建档位（含 NemoChonk GSQ-RCO 与 `CHiPS-Ultra` / `CHiPS-Compact`）及 `cli_family`。
- **运行配置参数与直启 CLI 对齐 (`src/script/tune/strata_cfg.rs`, `src/script/launch/direct.rs`)**：
  - 按家族修正 `default_ctx_flag` 与 `default_kv_flag`；`save_strata_params_to_config` 与直启路径按 shape 剥离不兼容的 `--prompt-cache-spread` 等标志（主引擎 Qwen3.8 保留）。
  - `idle_unload` 统一读写 `idle_unload_s`（秒），直启 CLI 注入 `--set idle-unload=<mins*60>`；移除已失效的 `--set lazy-load=1`（保留 JSON 顶层 `"lazy_load": true`）。
- **Glimmer / DSV41 视觉与伴随文件读写 (`src/script/tune/strata_cfg.rs`, `src/script/companions.rs`, `src/script/mod.rs`)**：
  - 适配真实 schema：`glimmer_mmproj` / `glimmer_vision_device`、`dsv41_mmproj` / `dsv41_vision_device` 与 `--mmproj` / `--vision-mode` 双向同步，不再误写旧版 `vision` 对象或 `--vision <path>`；关闭 DSV41 视觉时同步清理 `--vision-resident` / `--vision-lazy`。
  - `load_strata_config_companions` 补齐 `Glimmer Draft`、`Engram`、`DSpark-3`、`DFly2.1` 并过滤 `on`/`off`/`auto`/`none` 开关词；导入路径绝对化与辅助文件判定覆盖 `--engram`、`--dspark-gguf`、`--dfly-model` 与 `engram`/`dspark`/`dfly`/`dfly2`。
- **按家族精确化 KV / MTP / 推理强度与 UI 交互 (`src/model_store.rs`, `src/ui/helpers/cache.rs`, `src/ui/library/health.rs`, `src/ui/tune/{model_strata,strata_config,strata_script}.rs`)**：
  - `sanitize_strata_kv_for_model` 在 NemoChonk 保留 `bf16` / `q8_0` / `q4_0` 并映射 `int8 → q8_0`，常规路径支持 `auto` / `q5_0` / `q4_1` / `nvfp4`；允许 `--mtp auto`。
  - 新增 `normalize_effort_for_strata_shape`、`strata_effort_choices`、`strata_effort_tooltip` 与 `strata_cfg_shape_cached`（30s TTL），模型库、运行配置、脚本三处调参页按 shape 动态显示 `effort` 档位与提示；健康检查与自动推荐排除非 Inkling shape 引擎。
- **统一路由按家族规范化与重命名回退 (`src/router.rs`)**：
  - 新增 `normalize_strata_request_body_for_model_with_shape`：NemoChonk 剥离拒绝参数并在关闭思考时同步剥离 `reasoning_budget`；Glimmer 保留 `medium` 并剥离 `logprobs`/`logit_bias`；DSV41 保留 `none/low/medium/high/max`；Hy4 剥离 `logprobs`。
  - 新增 `strata_shape_cache`（30s TTL）与 `resolve_strata_shape_for_router`，重命名模型无法直接识别 shape 时回退查询已匹配的 `strata-*.json`。
- **国际化与测试 (`lang/en.json`, `src/script/tests/strata_tests.rs`, `src/system/tests.rs`, `src/router.rs`)**：
  - 补充 4 条 shape 专属 `effort` 提示翻译（`lang/en.json` 共 2,365 键）。
  - 新增/更新 `test_strata_0244_new_families_kv_ctx_and_prompt_cache_spread`、`test_strata_glimmer_dsv41_vision_and_companions`、`test_normalize_strata_request_body_for_model_v0244` 等回归测试。

### English

#### Strata 0.2.38–0.2.44 Adaptation
- **New model families and engine detection (`src/system/strata.rs`, `src/script/tune/strata_series.rs`)**:
  - Added detection, display names, build catalogs (including NemoChonk GSQ-RCO and `CHiPS-Ultra` / `CHiPS-Compact`), and `cli_family` for `Muse-Glimmer 1.5 30B (glimmer)`, `DeepSeek-V4.1-Flash (dsv41)`, and `Hy4.1-Flash (hy4)`.
- **Config parameter and direct CLI alignment (`src/script/tune/strata_cfg.rs`, `src/script/launch/direct.rs`)**:
  - Aligned `default_ctx_flag` / `default_kv_flag` per family; stripped incompatible `--prompt-cache-spread` and Inkling flags on non-Inkling shape engines while preserving `--prompt-cache-spread` for main Qwen3.8.
  - Switched `idle_unload` to `idle_unload_s` (seconds) and CLI `--set idle-unload=<mins*60>`; removed ineffective `--set lazy-load=1` from direct CLI args while keeping top-level JSON `"lazy_load": true`.
- **Glimmer / DSV41 vision and companion R/W (`src/script/tune/strata_cfg.rs`, `src/script/companions.rs`, `src/script/mod.rs`)**:
  - Matched real schemas: sync top-level `glimmer_mmproj` / `glimmer_vision_device` and `dsv41_mmproj` / `dsv41_vision_device` with `--mmproj` / `--vision-mode` in `args` / `args_written` (never writing legacy `vision` objects or `--vision <path>`); strip `--vision-resident` / `--vision-lazy` when disabling DSV41 vision.
  - Extended `load_strata_config_companions` to extract `Glimmer Draft`, `Engram`, `DSpark-3`, and `DFly2.1` while ignoring `on`/`off`/`auto`/`none` toggles; updated import path absolutization and auxiliary-file filters for `--engram`, `--dspark-gguf`, `--dfly-model`, and `engram`/`dspark`/`dfly`/`dfly2`.
- **Shape-aware KV / MTP / reasoning effort UI (`src/model_store.rs`, `src/ui/helpers/cache.rs`, `src/ui/library/health.rs`, `src/ui/tune/{model_strata,strata_config,strata_script}.rs`)**:
  - Preserved `bf16`/`q8_0`/`q4_0` (mapping `int8 → q8_0`) on NemoChonk, added `auto`/`q5_0`/`q4_1`/`nvfp4` support on general paths, and allowed `--mtp auto`.
  - Added `normalize_effort_for_strata_shape`, `strata_effort_choices`, `strata_effort_tooltip`, and `strata_cfg_shape_cached` (30s TTL) across model, config, and script tune panels; excluded non-Inkling shape engines from Inkling auto-recommendations and offload checks.
- **Router normalization & renamed-model fallback (`src/router.rs`)**:
  - Added `normalize_strata_request_body_for_model_with_shape` to strip NemoChonk refused keys (and `reasoning_budget` when closing thinking), preserve Glimmer `medium` and DSV41 `none/low/medium/high/max`, and strip `logprobs` on Glimmer/Hy4.
  - Added `strata_shape_cache` (30s TTL) and `resolve_strata_shape_for_router` to resolve shapes from matched `strata-*.json` configs for renamed models.
- **i18n & tests (`lang/en.json`, `src/script/tests/strata_tests.rs`, `src/system/tests.rs`, `src/router.rs`)**:
  - Added 4 shape-specific `effort` tooltip translations (`lang/en.json`: 2,365 keys) and expanded regression tests for Glimmer/DSV41 vision/companions, NemoChonk `reasoning_budget`, and renamed-model shape overrides.

---

## [v1.5.15] - 2026-12-22

### 简体中文

#### 平台支持变更 (Platform Support)
- **macOS 仅支持 Apple Silicon (`arm64`) (`.github/workflows/build.yml`, `src/system/update_net.rs`, `src/engine.rs`, `src/system/proc_gpu.rs`, `README.zh-CN.md`, `README.md`)**：
  - 取消对 `macos-x64`（Intel Mac）的构建、发布资产打包、内置自更新资产匹配与 `llama.cpp` 自动更新支持；macOS 非 `aarch64` 环境明确返回不支持提示。

#### Bug 修复与后端加固 (Bug Fixes & Backend Hardening)
- **统一路由 Strata 思考参数规范化 (`src/router.rs`)**：
  - 修复 `normalize_strata_request_body` 在收到大写或带首尾空白的合法强度值（如 `"HIGH"`、`" low "`、`" XHigh "`）时未规范化直接透传给 Strata 的问题。
  - 补齐仅传顶层 `enable_thinking: false` 或 `chat_template_kwargs.enable_thinking: false` 时的处理：自动注入 `"reasoning_effort": "off"`，与内置对话页保持一致并补充单元测试。
- **Anthropic `output_config.effort` 扩展映射 (`src/router_anthropic.rs`)**：
  - 支持 `none` / `off` / `minimal` / `xhigh`（`none` / `off` 同步写入 `enable_thinking: false`、`reasoning_budget: 0`、`reasoning_effort: "none"`），并新增单元测试验证。
- **导出脚本编号前缀严格解析 (`src/script/launch/export.rs`)**：
  - 将脚本编号槽位扫描改为严格校验前两位 ASCII 数字与第三位 `-`，避免 `+1-foo.bat` 等带符号前缀被误判占槽。

#### UI 实时校验与草稿保护 (UI Validation & Draft Protection)
- **llama.cpp 调参全量自动保存拦截 (`src/ui/tune/model_llama.rs`, `src/ui/tune/llama_script.rs`)**：
  - 为模型调参页 12 项数值参数（`ctx`、`ngl`、`threads`、`batch`、`ubatch`、`parallel`、`n_cpu_moe`、`fit_target`、`fit_ctx`、`cache_ram`、`cache_reuse`、`main_gpu`）及脚本调参页 7 项基础数值参数补齐实时红字校验、自动保存拦截与非法草稿保留。
- **设置页与模型表单实时校验 (`src/ui/settings/{basic,engines,network}.rs`, `src/ui/panels/model_form.rs`)**：
  - 为日志保留天数（`log_days_buf`）、Strata 默认 API Key（`strata_api_key_cfg_buf`）、路由 API Key（`router_api_key_buf`）、GitHub / HuggingFace Token（`github_token_buf` / `hf_token_buf`）补充实时红字校验与保存拦截，校验失败时保留草稿不误清空。
  - 为模型详情表单的主模型路径（`edit_path`）补充空路径/文件不存在实时红色告警，并在修改路径保存时同步清理 `file_exists_cache`。

#### 文档同步与国际化 (Documentation & i18n)
- **双语 README 与日志注释同步 (`README.zh-CN.md`, `README.md`, `src/script/mod.rs`)**：
  - 修正日志目录说明为实际路径（`$HOME/ai-launcher/<name>.log` / `%LOCALAPPDATA%\ai-launcher\<name>.log`），并同步独立一级导航「引擎 / Engines」页与「设置 → 网络 / 通用 / 关于」分组入口描述。
- **验证**：`lang/en.json`（2,361 键，0 缺失中文键、0 占位符错位）；`cargo clippy --offline --all-targets -- -D warnings` 0 告警；`cargo test --offline`（428 passed / 0 failed，跳过 4 个沙盒网络绑定受限测试）通过。

### English

#### Platform Support
- **Apple Silicon (`arm64`) only on macOS (`.github/workflows/build.yml`, `src/system/update_net.rs`, `src/engine.rs`, `src/system/proc_gpu.rs`, `README.zh-CN.md`, `README.md`)**:
  - Dropped `macos-x64` (Intel Mac) CI builds, release archive uploads, in-app self-update asset matching, and `llama.cpp` auto-update support; non-`aarch64` macOS now explicitly returns an unsupported error.

#### Bug Fixes & Backend Hardening
- **Unified router Strata thinking normalization (`src/router.rs`)**:
  - Fixed `normalize_strata_request_body` forwarding uppercase or padded valid effort values (e.g. `"HIGH"`, `" low "`, `" XHigh "`) verbatim instead of normalizing to lowercase.
  - Automatically injects `"reasoning_effort": "off"` when `reasoning_effort` is omitted but top-level `enable_thinking: false` or `chat_template_kwargs.enable_thinking: false` is set, matching the built-in chat panel, with expanded unit tests.
- **Extended Anthropic `output_config.effort` mapping (`src/router_anthropic.rs`)**:
  - Added support for `none`, `off`, `minimal`, and `xhigh` (`none`/`off` also set `enable_thinking: false`, `reasoning_budget: 0`, and `reasoning_effort: "none"`), with new unit tests.
- **Strict ASCII script slot prefix parsing (`src/script/launch/export.rs`)**:
  - Tightened exported script slot scanning to require two ASCII digits followed by `-`, preventing signed prefixes like `+1-foo.bat` from being misparsed as occupied slots.

#### UI Validation & Draft Protection
- **Complete llama.cpp autosave validation (`src/ui/tune/model_llama.rs`, `src/ui/tune/llama_script.rs`)**:
  - Added inline validation, autosave guards, and invalid-draft preservation across all 12 numeric fields in model tuning (`ctx`, `ngl`, `threads`, `batch`, `ubatch`, `parallel`, `n_cpu_moe`, `fit_target`, `fit_ctx`, `cache_ram`, `cache_reuse`, `main_gpu`) and all 7 basic numeric fields in script tuning.
- **Settings & model form inline validation (`src/ui/settings/{basic,engines,network}.rs`, `src/ui/panels/model_form.rs`)**:
  - Added real-time inline validation and save guards (preserving user drafts on error) for log retention days (`log_days_buf`), Strata default API key (`strata_api_key_cfg_buf`), router API key (`router_api_key_buf`), and GitHub / HuggingFace tokens (`github_token_buf`, `hf_token_buf`).
  - Added real-time empty/missing-file warnings for the main model path (`edit_path`) in the model form, and invalidated `file_exists_cache` on path changes.

#### Documentation & i18n
- **Bilingual README & log path sync (`README.zh-CN.md`, `README.md`, `src/script/mod.rs`)**:
  - Corrected documented log file paths (`$HOME/ai-launcher/<name>.log` / `%LOCALAPPDATA%\ai-launcher\<name>.log`) and updated UI navigation descriptions to match the dedicated top-level **Engines** tab and **Settings → Network / General / About** layout.
- **Verification**: `lang/en.json` (2,361 keys, 0 missing CJK keys, 0 placeholder mismatches); `cargo clippy --offline --all-targets -- -D warnings` passed with 0 warnings; `cargo test --offline` passed (428 passed / 0 failed, 4 sandbox-blocked localhost bind tests skipped).

---

## [v1.5.14] - 2026-12-22

### 简体中文

#### Bug 修复与后端加固 (Bug Fixes & Backend Hardening)
- **Strata 思考开关请求载荷修复 (`src/script/metrics.rs`, `src/script/tests/core_tests.rs`)**：
  - 修复内置对话关闭思考时向 Strata 发送 `"reasoning_effort": "none"` 的问题，现统一发送 `"off"` 并附带顶层 `"enable_thinking": false`（开启思考时发送 `"enable_thinking": true`）；聊天面板显示 `思考：跟随 (...)` 时同步规范化默认强度。
- **Strata 写盘参数严格校验 (`src/script/tune/strata_cfg.rs`)**：
  - 在 `save_strata_extra_to_config` 中拒绝 `qwen4_mtp_spec == 0`、非正整数 `--spec` 及非 `0..=1` 有限小数的 `--spec-min-p`（返回 `InvalidInput`），并补充 `test_save_strata_extra_rejects_invalid_spec_and_mtp_spec` 单元测试覆盖非法拦截与 `effort` 归一化。
- **边界防护与潜在 panic 消除 (`src/update.rs`, `src/system/proc_gpu.rs`, `src/system/env.rs`, `src/ui/panels/tools.rs`, `src/script/metrics.rs`)**：
  - `update.rs` 改用 `.chars().take(12).collect::<String>()` 替代字节切片，消除短摘要或非 ASCII 切片 panic。
  - Linux sysfs VRAM/温度解析、`nvidia-smi` 显存解析与日志速度提取 `extract_speed_num` 补齐 `.is_finite()` 及正值范围防护，避免异常输出 `NaN`/`0.0 GB`。
  - `tools.rs` 消除 `by_inode.into_values().next().unwrap()` 裸解包。

#### 全量表单实时校验与保存保护 (UI Validation & Draft Protection)
- **模型库与脚本调参全覆盖实时校验 (`src/ui/tune/{model_llama,llama_script,model_strata,strata_script,strata_config}.rs`, `src/ui/panels/model_form.rs`, `src/ui/settings/network.rs`)**：
  - **llama.cpp 调参**：为模型/脚本调参补齐 `ctx`、`ngl`、`threads`、`batch`、`parallel`、`ubatch`、`--n-cpu-moe`、`--fit-target`（支持多卡逗号列表）、`--fit-ctx`、`--cache-ram`、`--cache-reuse`、`--reasoning-budget`、`--spec-draft-n-max`、`--main-gpu` 实时内联红字提示与自动保存拦截，修复脚本自动保存未写盘分支覆盖非法草稿的问题。
  - **Strata 调参**：为 `ctx`、`parallel`、`--kv-resident`、`--spec`、`--spec-min-p`、`qwen4_mtp_spec` 及视觉 `max_tokens`/`threads` 补齐实时内联红字提示与保存拦截（保留用户草稿）。
  - **网络与端口设置**：为模型端口、统一路由端口/空闲超时、局域网 `llama`/`Strata`/绘图端口与代理 URL 增加实时内联校验，开启局域网或统一路由时常驻检测并告警端口冲突。

#### 文档同步与国际化 (Documentation & i18n)
- **中英文 README 全面对齐最新代码 (`README.zh-CN.md`, `README.md`)**：
  - 更新目录结构（补全 `lang/`、`router.rs`、`router_anthropic.rs`、`chat_store.rs`、`model_hub.rs`、`tray.rs`、`system/`）、功能概览（统一路由 OpenAI/Anthropic 兼容、内置对话、模型中心、Strata 0.2.34+ 变更、ComfyUI 完整调参项）、外部语言包机制、局域网默认端口（llama `8090` / Strata `8190` / 绘图 `8091`）、macOS 数据目录与 `AI_LAUNCHER_TRACE=1` 环境变量。
- **验证**：`lang/en.json`（2,349 键，0 缺失中文键、0 占位符错位）；`cargo clippy --offline --all-targets -- -D warnings` 0 告警；`cargo test --offline`（427 passed / 0 failed，跳过 4 个沙盒网络绑定受限测试）通过。

### English

#### Bug Fixes & Backend Hardening
- **Strata thinking toggle payload fix (`src/script/metrics.rs`, `src/script/tests/core_tests.rs`, `src/ui/panels/chat.rs`)**:
  - Fixed `build_chat_completion_payload` sending `"reasoning_effort": "none"` to Strata when thinking is disabled; now sends `"off"` with top-level `"enable_thinking": false` (and `"enable_thinking": true` when enabled), while normalizing default effort display in the Chat panel.
- **Strict Strata config write validation (`src/script/tune/strata_cfg.rs`)**:
  - Rejected `qwen4_mtp_spec == 0`, non-positive `--spec`, and non-finite or out-of-range `--spec-min-p` (`0..=1`) in `save_strata_extra_to_config` with `InvalidInput`, backed by a new unit test (`test_save_strata_extra_rejects_invalid_spec_and_mtp_spec`).
- **Safety & finite-number guards (`src/update.rs`, `src/system/proc_gpu.rs`, `src/system/env.rs`, `src/ui/panels/tools.rs`, `src/script/metrics.rs`)**:
  - Replaced byte slicing in `update.rs` with `.chars().take(12).collect::<String>()`; added `.is_finite()` / positive-range guards to Linux sysfs VRAM/temperature, `nvidia-smi` VRAM parsing, and `extract_speed_num`; removed `.unwrap()` in `tools.rs`.

#### Comprehensive Inline UI Validation & Save Guards
- **Full-form real-time validation (`src/ui/tune/{model_llama,llama_script,model_strata,strata_script,strata_config}.rs`, `src/ui/panels/model_form.rs`, `src/ui/settings/network.rs`)**:
  - **llama.cpp tuning**: Added inline red validation and save guards for `ctx`, `ngl`, `threads`, `batch`, `parallel`, `ubatch`, `--n-cpu-moe`, `--fit-target` (single or comma-separated multi-GPU), `--fit-ctx`, `--cache-ram`, `--cache-reuse`, `--reasoning-budget`, `--spec-draft-n-max`, and `--main-gpu`, fixing a draft-overwrite bug in script autosave.
  - **Strata tuning**: Added inline red validation and save guards (preserving user drafts) for `ctx`, `parallel`, `--kv-resident`, `--spec`, `--spec-min-p`, `qwen4_mtp_spec`, and vision `max_tokens`/`threads`.
  - **Network & port settings**: Added real-time validation for model port, router port/idle timeout, LAN `llama`/`Strata`/image ports, and proxy URLs, plus persistent port-collision warnings when LAN sharing or the router is enabled.

#### Documentation & i18n
- **Bilingual README sync (`README.md`, `README.zh-CN.md`)**:
  - Updated repository layout (`lang/`, `router.rs`, `router_anthropic.rs`, `chat_store.rs`, `model_hub.rs`, `tray.rs`, `system/`), feature overview (OpenAI/Anthropic unified router, built-in Chat, Model Hub, Strata 0.2.34+, complete ComfyUI tuning options), external language pack architecture, LAN default ports (llama `8090`, Strata `8190`, image `8091`), macOS data directory, and `AI_LAUNCHER_TRACE=1`.
- **Verification**: `lang/en.json` (2,349 keys, 0 missing CJK keys, 0 placeholder mismatches); `cargo clippy --offline --all-targets -- -D warnings` (0 warnings); `cargo test --offline` (427 passed / 0 failed; 4 sandbox TCP-bind tests skipped).

---

## [v1.5.13] - 2026-12-22

### 简体中文

#### 失效参数清理与新增参数补全 (Deprecated Flag Cleanup & New Parameter Completion)
- **llama.cpp 现代参数迁移与补全 (`src/model_store.rs`, `src/script/tune/mod.rs`, `src/script/launch/direct.rs`, `src/ui/tune/{model_llama,llama_script}.rs`)**：
  - 补全 `--no-kv-offload`（兼容解析旧简写 `-nkvo` 并统一写回 `--no-kv-offload`）与 `--direct-io`（`extra` 中含 `--no-direct-io` 时自动避让不冲突），并在模型/脚本调参 UI 中提供对应勾选开关。
  - 自动迁移旧版无值裸 `-fa` / `--flash-attn` 为 `-fa on`、`--no-flash-attn` 为 `-fa off`、`--no-mmap` / `--mlock` 合并为 `--load-mode`、`--draft` / `--draft-n` / `--draft-max` 统一迁移为 `--spec-draft-n-max`。
  - 修复模型详情页、健康检查与脚本调参页显存估算未计入 `--no-kv-offload` 的问题（开启后 KV Cache 显存占用正确归零）。
- **Strata 参数规范化与退役标志清理 (`src/model_store.rs`, `src/script/tune/{mod,strata_cfg}.rs`, `src/script/launch/direct.rs`, `src/router.rs`)**：
  - 全面清理退役的 `--vram-reserve`（保留 `--vram-reserve-mib`）与 `STRATA_QWEN4_ON_MAIN`；直启 CLI 自动剥离仅属于 `strata-*.json` 底层引擎的 `--ple-gguf`、`--expert-profile`、`--ngram` 以防启动报错。
  - `strata launch`、`strata-*.json`、`model_store` 与路由器转发四处统一规范化 `reasoning_effort`（`none`→`off`、`minimal`→`low`、`medium`→`high`、`max`→`xhigh`），并清洗非法路径形态的 `--mtp`（仅接受 `on` / `off`）。
- **ComfyUI 参数补全 (`src/script/comfy.rs`, `src/ui/tune/comfy.rs`)**：
  - 新增 `Text Encoder 精度`（`--fp8_e4m3fn-text-enc` / `--fp8_e5m2-text-enc` / `--fp16-text-enc` / `--bf16-text-enc` / `--fp32-text-enc`）选择器，以及 `--disable-metadata`、`--supports-fp8-compute`、`--mmap-torch-files` 开关（均支持 `extra` 去重与参数往返解析）。

#### Bug 修复、路由兼容与 UI 校验优化 (Bug Fixes, Router & UI Polish)
- **Anthropic 协议路由增强 (`src/router_anthropic.rs`, `src/router.rs`)**：支持映射 Anthropic `output_config.effort`（`low`/`medium`/`high`/`max`）到 `reasoning_effort`（尊重 `thinking.type == "disabled"`），转发至 Strata 后端时自动规范化 `reasoning_effort`。
- **全链路输入防呆校验与 UI 提示统一 (`src/ui/tune/{model_llama,llama_script,model_strata,strata_script,comfy}.rs`, `src/script/launch/direct.rs`)**：
  - llama.cpp 模型/脚本调参与直启前补齐 `cache_disk_max_size`、`cache_disk_min_tokens`、`reasoning_budget`、`spec_draft_n_max` 校验拦截与错误 Toast，校验失败不覆写用户草稿。
  - Strata 模型/脚本调参与直启前补齐 `idle_unload`（非负整数）与 `ram_keep_gib`（正数）内联红字提示、保存拦截与启动前防呆校验。
  - ComfyUI 调参界面为 `预留显存(G)` 与 `LRU 缓存` 增加实时内联红字校验提示。
- **健康检查精确化 (`src/ui/library/health.rs`)**：修复 Strata `--mtp` 非 `on`/`off` 路径值漏报及一键清理；当 `extra` 已显式指定 `-ngl` / `--gpu-layers` 时不再误报 `EmptyNgl`。
- **验证**：`lang/en.json`（2,329 键，0 缺失中文键、0 占位符错位）；`cargo clippy --offline --all-targets -- -D warnings` 0 告警；`cargo test --offline`（426 passed / 0 failed，跳过 4 个沙盒网络绑定受限测试）通过。

### English

#### Deprecated Flag Cleanup & New Parameter Completion
- **llama.cpp modern flag migration & completion (`src/model_store.rs`, `src/script/tune/mod.rs`, `src/script/launch/direct.rs`, `src/ui/tune/{model_llama,llama_script}.rs`)**:
  - Added `--no-kv-offload` (parsing legacy `-nkvo` and normalizing to `--no-kv-offload`) and `--direct-io` (deferring when `--no-direct-io` is present in `extra`), with checkboxes in both model and script tuning panels.
  - Migrated bare `-fa` / `--flash-attn` to `-fa on`, `--no-flash-attn` to `-fa off`, `--no-mmap` / `--mlock` into `--load-mode`, and `--draft` / `--draft-n` / `--draft-max` to `--spec-draft-n-max`.
  - Fixed VRAM estimation in model detail, health audit, and llama script tuning to zero out KV cache VRAM when `--no-kv-offload` is enabled.
- **Strata normalization & retired flag cleanup (`src/model_store.rs`, `src/script/tune/{mod,strata_cfg}.rs`, `src/script/launch/direct.rs`, `src/router.rs`)**:
  - Stripped retired `--vram-reserve` (preserving `--vram-reserve-mib`) and `STRATA_QWEN4_ON_MAIN`, and filtered `strata-*.json`-only flags (`--ple-gguf`, `--expert-profile`, `--ngram`) from `strata launch` CLI extra args.
  - Unified `reasoning_effort` normalization (`none`→`off`, `minimal`→`low`, `medium`→`high`, `max`→`xhigh`) across `model_store`, `strata launch`, `strata-*.json`, and router forwarding; sanitized invalid path values on `--mtp` (allowing only `on` / `off`).
- **ComfyUI parameter completion (`src/script/comfy.rs`, `src/ui/tune/comfy.rs`)**:
  - Added `Text Encoder precision` (`--fp8_e4m3fn-text-enc`, `--fp8_e5m2-text-enc`, `--fp16-text-enc`, `--bf16-text-enc`, `--fp32-text-enc`) and toggle flags `--disable-metadata`, `--supports-fp8-compute`, and `--mmap-torch-files` with `extra` deduplication and round-trip parsing.

#### Bug Fixes, Router & UI Polish
- **Anthropic router enhancements (`src/router_anthropic.rs`, `src/router.rs`)**: Mapped Anthropic `output_config.effort` (`low`/`medium`/`high`/`max`) to `reasoning_effort` (respecting `thinking.type == "disabled"`) and normalized `reasoning_effort` when forwarding JSON requests to Strata backends.
- **Unified inline/save/pre-launch validation (`src/ui/tune/{model_llama,llama_script,model_strata,strata_script,comfy}.rs`, `src/script/launch/direct.rs`)**:
  - Aligned save-time & pre-launch validation and error toasts for `cache_disk_max_size`, `cache_disk_min_tokens`, `reasoning_budget`, and `spec_draft_n_max` across llama.cpp panels without overwriting user drafts.
  - Added inline red warnings, save guards, and pre-launch validation for Strata `idle_unload` (non-negative integer) and `ram_keep_gib` (positive number), plus inline validation for ComfyUI `--reserve-vram` and `--cache-lru`.
- **Health audit accuracy (`src/ui/library/health.rs`)**: Fixed Strata `--mtp` non-`on`/`off` validation and auto-fix, and avoided false-positive `EmptyNgl` alerts when `-ngl` / `--gpu-layers` is explicitly provided in `extra`.
- **Verification**: `lang/en.json` (2,329 keys, 0 missing CJK keys, 0 placeholder mismatches); `cargo clippy --offline --all-targets -- -D warnings` (0 warnings); `cargo test --offline` (426 passed / 0 failed; 4 sandbox TCP-bind tests skipped).

---

## [v1.5.12] - 2026-12-22

### 简体中文

#### Bug 修复与深度审计加固 (Bug Fixes & Deep Audit Hardening)
- **修复导入 llama.cpp 脚本时 `--model-draft` 与 `%DIR%` 未绝对化导致找不到草稿模型 (`src/script/tune/strata_cfg.rs`, `src/ui/panels/bg_results.rs`, `lang/en.json`)**：
  - 补全 `absolutize_imported_script_paths` 遗漏的路径参数：`--model-draft` / `-md` / `--draft-model`、`-cdisk`、`--mtp-gguf` / `--mtp-dir`、`--dmtp5`、`--spec-pack`、`--lora` / `--lora-scaled`、`--control-vector` / `--control-vector-scaled`、`--chat-template-file`、`--grammar-file`、`--slot-save-path`、`--tokenizer`、`--vocoder`、`--ssl-*-file`、`--api-key-file`、`--log-file`、`--models-dir` / `--models-preset`、`--media-path`、`--path`、`--vision`（跳过模式关键字）。
  - 支持展开纯脚本目录变量赋值（如 `set "DIR=%~dp0"` / `DIR="$(dirname "$0")"`），校验左值合法标识符以免误伤 `echo "dir=$(dirname "$0")"`；`format_abs_cli` 正确处理尾反斜杠与 cmd 元字符引号。
  - 按 `(alias, raw_val)` 精准逐行全量替换，解决多个重复 `--lora` / `--control-vector` 串位或漏改问题，并跳过注释/`echo`/`title`/`printf`/赋值行。
  - `import_script_file` 剥离 UTF-8 BOM；对非 UTF-8（如 GBK）脚本在纯 ASCII 目录下走无损单字节映射绝对化，含非 ASCII 路径时原样导入并提示用户另存 UTF-8；`strata_run_config_path` 拒绝含未展开 `%`/`$` 的路径。
- **路由与流式代理紧急修复 (`src/router_anthropic.rs`, `src/router.rs`)**：
  - **修复 `proxy_anthropic_stream` 非 2xx 挂死 600s**：`read_http_body_framed` 仅跳过以 `HTTP/` 开头的状态行（不再无条件 `.skip(1)` 误丢首行 `Content-Length`）；`Content-Length` 提前 EOF 明确报错；`proxy_anthropic_non_stream` 响应头上限收紧至 64 KiB；非 2xx 超限不再吞成空消息；`MAX_SSE_TOOL_CALLS = 128` 改为按去重工具索引计数并限制 `tool_id_to_oa_idx`。
  - **修复 `Authorization` 非 ASCII UTF-8 panic 与预鉴权 DoS**：`extract_request_api_key` 改用字节切片并支持 HTAB；`constant_time_eq` 避免长度不等提前返回；拆分 `read_http_request_head` / `read_http_request_body`，将 `OPTIONS`、`/health`、`/` 与 `check_inbound_auth` 前移至预留 32 MiB 内存配额与发 `100 Continue` 之前。
  - 修复 `proxy_to_backend` 的 `1xx` 跳过逻辑跨 `read()` 边界问题；向后端转发前剥离客户端入站 `Authorization` / `X-Api-Key` 以防泄漏路由 Key。
- **原子写入、损坏备份与查重缓存加固 (`src/config.rs`, `src/main.rs`, `src/ui/panels/tools.rs`, `src/ui/panels/bg_results.rs`)**：
  - `backup_corrupt_file` 增加最新内容去重与最多保留 5 份上限，避免每次启动无限刷 `.corrupt.<ts>`。
  - Windows `atomic_write_impl` 先完成全部 `MoveFileExW` 重试再走 `.bak` 兜底，非 `PermissionDenied` 才回退且回滚失败明确返回备份路径。
  - `lan_share` 路由 Key 自动生成前移到 `save_config()` 落盘前，消除双写盘与吞错；备份导入后补同步 `router_api_key_buf`。
  - 查重缓存新增 `FlushDigestCacheGuard`（取消/早退也会落盘），加写盘互斥锁串行化 `flush`/`clear`/`invalidate` 并失败重标脏，加载时小写化摘要。
- **启停、伴生探测、脚本改写与调参 UI 加固 (`src/script/launch/{stop,script_run,direct}.rs`, `src/script/{companions,comfy}.rs`, `src/script/tune/mod.rs`, `src/ui/tune/{llama_script,model_llama}.rs`)**：
  - Windows 停止正则修复 `strata-q4-lite.exe` 漏杀，为 `CommandLine` 分支补通用运行时 `$_.Name` 限定，补 `serve\.server`、`powershell`/`pwsh` 与 ComfyUI 引号端口；Unix 补 `llama_server` 与 `strata` 边界；收紧 `script_has_stop_handler`。
  - `script_run.rs` 注入 `--api-key` 按平台加引号，修复 `strip_api_key_flags` 撇号与跨行续行，`rewrite_port_text` 补 `(?i)` / 单引号 / `-p=` / `"-p"`，防止非 UTF-8 脚本混入中文 `extra_args`。
  - `direct.rs` 端口统一 `normalize_port_token`、`strata_model_preset` 补清洗 `& | ^ % !`、`extra_has_shard` 改用 `parse_extra_args`、`spawn()` 后立即登记 PID/mark（早退清理）消除启停竞态。
  - `companions.rs` 按 `_` 拆出 `size_tag`/`active_tag` 避免 `35B_A3B` 粘连；`parent/ngram` 改标 `tier = 2` 强制家族/规格校验，同时保留模型目录直属 `mtp-rt-*`。
  - `comfy.rs` `split_cmd_trailing_suffix` 支持 `&&` / `||` / `|` / `&` 并跳过 `echo`/`title`/`printf`；`tune/mod.rs` 修复 `"--flag=value"` 整段引号替换、变量展开与严格 ASCII `valid_api_key`、特殊字符加引号写入、非执行行跳过、预设剥离 `cache_disk` 与可选字段空值同步清空；`llama_script.rs` / `model_llama.rs` 不再覆写非法输入草稿或静默阻塞其它字段保存，`PickedMmprojForModel` 重选视觉文件时复位 `vision = "off"`。
- **验证**：`lang/en.json`（2074 键）；`cargo test --locked --bin ai-launcher`（410 passed / 0 failed / 1 ignored）、`cargo clippy --locked --all-targets -- -D warnings` 与 `cargo build --locked --release` 通过。

### English

#### Bug Fixes & Deep Audit Hardening
- **Fixed missing `--model-draft` / `%DIR%` absolutization on imported llama.cpp scripts (`src/script/tune/strata_cfg.rs`, `src/ui/panels/bg_results.rs`, `lang/en.json`)**:
  - Added `--model-draft` / `-md` / `--draft-model`, `-cdisk`, `--mtp-gguf` / `--mtp-dir`, `--dmtp5`, `--spec-pack`, `--lora` / `--lora-scaled`, `--control-vector` / `--control-vector-scaled`, `--chat-template-file`, `--grammar-file`, `--slot-save-path`, `--tokenizer`, `--vocoder`, `--ssl-*-file`, `--api-key-file`, `--log-file`, `--models-dir` / `--models-preset`, `--media-path`, `--path`, and `--vision` (skipping mode keywords) to `absolutize_imported_script_paths`.
  - Expanded standalone script-dir assignments (`set "DIR=%~dp0"`, `DIR="$(dirname "$0")"`) with identifier validation (so `echo "dir=$(dirname "$0")"` is untouched), proper trailing-backslash and cmd metacharacter quoting, and exact per-`(alias, raw_val)` replacement across all lines (fixing multiple `--lora` flags) while skipping comment/echo/assignment lines.
  - Stripped UTF-8 BOM on import; handled non-UTF-8 (GBK) scripts under ASCII directories losslessly and warned when non-ASCII paths cannot be auto-absolutized; rejected unexpanded `%`/`$` in `strata_run_config_path`.
- **Router & streaming proxy fixes (`src/router_anthropic.rs`, `src/router.rs`)**:
  - Fixed a 600s hang on non-2xx `proxy_anthropic_stream` responses by skipping only `HTTP/` status lines in `read_http_body_framed` (instead of blindly `.skip(1)`); rejected truncated `Content-Length` bodies; capped `proxy_anthropic_non_stream` headers at 64 KiB; stopped swallowing oversized non-2xx errors as empty strings; counted `MAX_SSE_TOOL_CALLS = 128` across deduplicated tool indices.
  - Fixed non-ASCII UTF-8 `Authorization` slicing panic (byte-based check + HTAB support), removed early length return in `constant_time_eq`, split request head/body reading so `OPTIONS`/`/health`/`/` and `check_inbound_auth` run before `100 Continue` and 32 MiB buffer reservation, fixed `1xx` skipping across `read()` boundaries, and stripped inbound `Authorization` / `X-Api-Key` before forwarding to backends.
- **Atomic writes, corrupt backups & digest cache hardening (`src/config.rs`, `src/main.rs`, `src/ui/panels/tools.rs`, `src/ui/panels/bg_results.rs`)**:
  - Deduplicated `backup_corrupt_file` against the latest backup and capped retention at 5 copies.
  - Exhausted Windows `MoveFileExW` retries before falling back to `.bak` rename (skipping fallback on `PermissionDenied` and reporting the `.bak` path on rollback failure).
  - Generated LAN router API keys inside `save_config()` before writing (single write + surfaced errors) and synced `router_api_key_buf` on backup import.
  - Added `FlushDigestCacheGuard` so canceled/errored scans still flush computed hashes, serialized `flush`/`clear`/`invalidate` with a write lock, and lowercased loaded cache digests.
- **Launch, stop, companion detection & tune UI hardening (`src/script/launch/{stop,script_run,direct}.rs`, `src/script/{companions,comfy}.rs`, `src/script/tune/mod.rs`, `src/ui/tune/{llama_script,model_llama}.rs`)**:
  - Fixed Windows stop regex for multi-hyphen `strata-*` binaries, gated `CommandLine` matches on generic runtimes, added `serve\.server` / `powershell` / `pwsh` / quoted ComfyUI ports, tightened Unix `pkill` boundaries and `llama_server`, and narrowed `script_has_stop_handler`.
  - Quoted injected `--api-key`, fixed `strip_api_key_flags` apostrophes and line continuations, improved `rewrite_port_text` (`(?i)`, single quotes, `-p=`/`"-p"`), and guarded against mixing UTF-8 `extra_args` into non-UTF-8 scripts.
  - Normalized ports in `direct.rs`, sanitized `& | ^ % !` in `strata_model_preset`, parsed `extra_has_shard` with `parse_extra_args`, and recorded PID/mark immediately after `spawn()` to close the launch/stop race.
  - Split underscore-joined `size_tag`/`active_tag` in `companions.rs`, promoted `parent/ngram` to `tier = 2` (keeping direct `mtp-rt-*` child dirs working).
  - Handled `&&`/`||`/`|`/`&` in `split_cmd_trailing_suffix`, skipped `echo`/`title`/`printf` in `inject_extra_args`/`replace_flag_non_comment`/`insert_llama_flag`/`remove_*_flag_non_comment`, handled whole-quoted `"--flag=value"`, enforced printable ASCII `valid_api_key` with quoting on special chars, expanded `%API_KEY%` on load, stripped `cache_disk` from presets, allowed clearing optional/tristate fields on sync, preserved invalid drafts in tune UIs without blocking other saves, and cleared `vision = "off"` when picking an `mmproj` for a library model.
- **Verification**: `lang/en.json` (2074 keys); `cargo test --locked --bin ai-launcher` (410 passed / 0 failed / 1 ignored), `cargo clippy --locked --all-targets -- -D warnings`, and `cargo build --locked --release` green.

---

## [v1.5.11] - 2026-12-22

### 简体中文

#### Strata 0.2.37 适配 (Strata 0.2.37 Adaptation)
- **保留 `component:strata-q4-lite` 引用以防降级 (`src/script/tune/strata_cfg.rs`, `src/ui/settings/engines.rs`)**：仅将显式旧独立二进制路径 `strata-q4-lite(.exe)` 迁移到 `strata(.exe)` 或 `component:strata-q4-lite`，避免 Qwen4 从形状包 `0.1.89` 被误降级到 `components/engine` `0.1.84`。
- **形状引擎更新检查与展示 (`src/system/strata.rs`, `src/system/update_net.rs`, `src/ui/settings/engines.rs`)**：新增 `StrataShapeUpdate` 与 `StrataLatest.shape_engines`，`parse_strata_feed_check` 支持字符串与对象版本号；界面区分未安装/可安装状态并隐藏空引擎行。
- **参数与模型目录同步 (`src/script/tune/{strata_cfg,strata_series}.rs`, `src/script/launch/direct.rs`, `src/ui/tune/{strata_config,model_strata,strata_script}.rs`)**：移除 Strata 0.2.37 不再接受的 `medium` 推理档位（旧值 `medium` 自动映射为 `high`）；补充 `GSQ-RCO-Q4_K_S-abliterated` 与 8 档 `AD-Uncensored-*` 构建；修复 `canonical_q4_lite_model_name_for_custom_cfg`、`default_ctx_flag`、`save_strata_vision_to_config`（`vision: null` 安全检查）与 NemoChonk 草稿参数同步；更新 DFlash2 / Vision / PLE 提示说明。

#### 安全与稳定性修复（三轮深度审计）(Security, Concurrency & Reliability Fixes)
- **统一路由局域网入站鉴权 (`src/config.rs`, `src/router.rs`, `src/main.rs`, `src/ui/settings/network.rs`, `lang/en.json`)**：新增 `router_api_key` 配置与随机生成（`sk-` + 48 位 hex，Windows `RtlGenRandom` / Unix `/dev/urandom`）；`lan_share = true` 时自动生成并强制校验 `Authorization: Bearer <Key>` 或 `x-api-key`（常量时间比较，fail-closed），仅放行 `OPTIONS`、`/health`、`/`，设置页补充密钥管理与 Claude Code `ANTHROPIC_AUTH_TOKEN` 透传。
- **路由与流式代理加固 (`src/router.rs`, `src/router_anthropic.rs`)**：`maybe_idle_unload` 改用 `try_lock()` 防阻塞；跳过 `1xx` 临时状态行；请求写入按 64 KiB 分界合并/分段写入；`translate_openai_sse_stream` 增加 `MAX_SSE_TOOL_CALLS = 128` 上限；提取共享 `read_http_body_framed` 精确按 `Content-Length` / `chunked` 读取 `proxy_anthropic_stream` 非 2xx 错误体，避免 Keep-Alive 挂等。
- **进程启动、停止与死锁修复 (`src/script/process.rs`, `src/script/launch/{mod,export,script_run,stop}.rs`)**：修复 `model_loading()` 自死锁及锁内调用；收紧 `bat_quote_arg` 尾反斜杠与 `%` 四倍转义；`@comfy_args` 安全引用及 Windows `.bat`/`.cmd` 通过 `raw_arg("/c")` 保留环境与工作目录；收紧 Windows 停止匹配正则。
- **存储原子性与数据保护 (`src/config.rs`, `src/model_store.rs`, `src/ui/panels/tools.rs`)**：Windows `atomic_write_impl` 优先使用 `MoveFileExW`（`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`）原子替换；`ModelStore::load()` 用线程局部标记追踪被丢弃的损坏单条并自动留存 `.corrupt.<ts>` 备份；查重摘要缓存改为批量标脏落盘并校验十六进制长度。
- **下载、更新与 UI 细节修复 (`src/update.rs`, `src/model_hub.rs`, `src/engine.rs`, `src/script/metrics.rs`, `src/ui/...`)**：curl 下载强制 `--proto =https --proto-redir =https` 并在未设代理时清除继承代理环境变量；macOS 提权更新备份改用 `mktemp -d`；Windows `New-Item` 移入 `try/catch`；`.part` 路径改用 `OsString::push`；移除 3 处隐式 `port_api_key` 回退并校验 `no_api_key`；修复 `llama_script.rs` 切脚本清定时器与非法 Key 无限重试、查重跨卷检查与忙态按钮禁用、分片索引 `1` 优先及运行中模型跳过配置漂移自动修复。
- **i18n 与验证**：补齐 `lang/en.json`（2073 键）；新增多项回归测试，`cargo test --locked --bin ai-launcher`（409 passed / 0 failed / 1 ignored）、`cargo clippy --locked --all-targets -- -D warnings` 与 `cargo build --release` 通过。

### English

#### Strata 0.2.37 Adaptation
- **Preserve `component:strata-q4-lite` reference (`src/script/tune/strata_cfg.rs`, `src/ui/settings/engines.rs`)**: migrate only explicit legacy `strata-q4-lite(.exe)` binary paths to `strata(.exe)` or `component:strata-q4-lite`, preventing Qwen4 from downgrading from `0.1.89` to `components/engine` `0.1.84`.
- **Shape engine update checks & UI (`src/system/strata.rs`, `src/system/update_net.rs`, `src/ui/settings/engines.rs`)**: added `StrataShapeUpdate` and `StrataLatest.shape_engines`, accepted string or object versions in `parse_strata_feed_check`, distinguished uninstalled/available states, and hid empty engine rows.
- **Flags & model catalog sync (`src/script/tune/{strata_cfg,strata_series}.rs`, `src/script/launch/direct.rs`, `src/ui/tune/{strata_config,model_strata,strata_script}.rs`)**: removed the `medium` effort pill (legacy `medium` maps to `high`); added `GSQ-RCO-Q4_K_S-abliterated` and 8 `AD-Uncensored-*` builds; fixed `canonical_q4_lite_model_name_for_custom_cfg`, `default_ctx_flag`, `save_strata_vision_to_config` (`vision: null` guard), NemoChonk draft flag sync, and DFlash2 / Vision / PLE tooltips.

#### Security, Concurrency & Reliability Fixes (3 Audit Rounds)
- **Unified Router LAN inbound auth (`src/config.rs`, `src/router.rs`, `src/main.rs`, `src/ui/settings/network.rs`, `lang/en.json`)**: added `router_api_key` and CSPRNG key generation (`sk-` + 48 hex via `RtlGenRandom` / `/dev/urandom`); when `lan_share = true`, auto-generates a key and enforces constant-time Bearer / `x-api-key` verification (fail-closed) on all endpoints except `OPTIONS`, `/health`, and `/`. Added key management UI and wired the key into client connect cards and `ANTHROPIC_AUTH_TOKEN`.
- **Router & streaming hardening (`src/router.rs`, `src/router_anthropic.rs`)**: used `try_lock()` in `maybe_idle_unload`; skipped `1xx` provisional status lines; added a 64 KiB combined/split write threshold; capped SSE tool calls at `MAX_SSE_TOOL_CALLS = 128`; extracted `read_http_body_framed` to read `proxy_anthropic_stream` non-2xx error bodies accurately by `Content-Length` / `chunked` without waiting for EOF.
- **Process launch, stop & deadlock fixes (`src/script/process.rs`, `src/script/launch/{mod,export,script_run,stop}.rs`)**: fixed `model_loading()` self-deadlock and lock-held helper calls; fixed trailing backslash and 4x `%` escaping in batch quoting; quoted `@comfy_args` and launched Windows `.bat`/`.cmd` via `raw_arg("/c")`; tightened Windows stop regexes.
- **Atomic storage & data protection (`src/config.rs`, `src/model_store.rs`, `src/ui/panels/tools.rs`)**: used `MoveFileExW` (`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`) for atomic config replacement on Windows; switched `ModelStore::load()` to thread-local dropped-entry tracking with automatic `.corrupt.<ts>` backup when invalid entries are skipped; batched duplicate digest cache writes with hex validation.
- **Download, update & UI fixes (`src/update.rs`, `src/model_hub.rs`, `src/engine.rs`, `src/script/metrics.rs`, `src/ui/...`)**: enforced `--proto =https --proto-redir =https` and cleared inherited proxy env vars when proxy is empty; used `mktemp -d` for macOS elevated update backups; moved Windows `New-Item` inside `try/catch`; used `OsString::push(".part")`; removed 3 implicit `port_api_key` fallbacks and honored `no_api_key`; fixed `llama_script.rs` autosave timers and invalid-key retry loop, cross-volume hardlink checks, shard index `1` preference, and active-model drift auto-fix skips.
- **i18n & verification**: updated `lang/en.json` (2073 keys); added regression tests; `cargo test --locked --bin ai-launcher` (409 passed / 0 failed / 1 ignored), `cargo clippy --locked --all-targets -- -D warnings`, and `cargo build --release` green.

---

## [v1.5.10] - 2026-12-21

### 简体中文

#### 性能与体验优化 (Performance & UX Fixes)
- **大文件转硬链接并行复核、实时进度与可取消 (`src/ui/panels/tools.rs`, `lang/en.json`)**：
  - 针对超大模型（如两份 22 GB GGUF，共 44 GB）确认替换为硬链接时因单线程静默重算双哈希导致按钮长时间置灰看似卡死的问题：保留 100% 实时 MD5 + SHA-256 校验，改为 `std::thread::scope` 双线程并行校验两份文件（NVMe 上耗时明显缩短），一方失败时立即通知另一方停止。
  - 新增 `dup_dedupe_progress` 与 `dup_dedupe_cancel`，在重复文件列表上方实时展示转圈、阶段、已读/总字节数、百分比、当前文件名、动态进度条与「取消」按钮；补齐 `lang/en.json`（2046 键）。
- **修复浅色模式禁用按钮双重压暗 (`src/theme.rs`)**：
  - `dim_if_disabled_flag` 不透明度由 `0.48` 调整至 `0.80`，避免与 `egui::add_enabled(false, ...)` 叠加压暗导致禁用态按钮文字几乎不可读。
- **验证**：`cargo test ui::panels::tools::`（6 passed / 0 failed）、`cargo clippy --all-targets -- -D warnings` 与 `cargo build --release` 通过。

### English

#### Performance & UX Fixes
- **Parallel verification, live progress & cancel for hardlink deduplication (`src/ui/panels/tools.rs`, `lang/en.json`)**:
  - Previously, confirming hardlink conversion on huge models (e.g., two 22 GB GGUFs = 44 GB) silently re-hashed both files sequentially with no progress feedback, making disabled buttons look frozen. Both files are now re-hashed concurrently via `std::thread::scope` (preserving full live MD5 + SHA-256 verification and stopping the sibling thread immediately on error/cancel).
  - Added `dup_dedupe_progress` and `dup_dedupe_cancel` with a live spinner, byte count, percentage, current filename, animated progress bar, and Cancel button; updated `lang/en.json` (2046 keys).
- **Fixed double-dimmed disabled buttons in light mode (`src/theme.rs`)**:
  - Raised `dim_if_disabled_flag` alpha multiplier from `0.48` to `0.80` so `egui::add_enabled(false, ...)` no longer washes out disabled button labels on light backgrounds.
- **Verification**: `cargo test ui::panels::tools::` (6 passed / 0 failed), `cargo clippy --all-targets -- -D warnings`, and `cargo build --release` green.

---

## [v1.5.9] - 2026-12-21

### 简体中文

#### Bug 修复 (Bug Fixes)
- **查重工具转为硬链接后自动清理过期记录加固 (`src/main.rs`, `src/ui/panels/{tools,bg_results}.rs`)**：
  - `replace_duplicate_with_hardlink` 删除临时备份 `.ai_launcher_bak_*.tmp` 增加最多 4 次重试（80ms 间隔），避免 Windows 杀毒/索引服务短暂占用导致误报失败。
  - `BgUiResult::DupDedupeDone` 新增语言无关的 `already_linked` 底层 `(volume, inode)` 实测字段：即便临时备份清理失败或两路径原本已是硬链接返回提示错误，界面也会立即调用 `apply_hardlink_conversion` 并刷新双文件比对状态，不再遗留过期重复记录。
  - `cargo test ui::panels::tools::`（6 passed / 0 failed）、`cargo clippy --all-targets -- -D warnings` 与 `cargo build --release` 通过。

### English

#### Bug Fixes
- **Hardened duplicate-checker auto-removal after hardlink conversion (`src/main.rs`, `src/ui/panels/{tools,bg_results}.rs`)**:
  - Added up to 4 short retries (80ms) when removing `.ai_launcher_bak_*.tmp` in `replace_duplicate_with_hardlink` to tolerate transient Windows AV/indexer locks.
  - Added a language-independent `already_linked` `(volume, inode)` check to `BgUiResult::DupDedupeDone` so stale entries are always cleared via `apply_hardlink_conversion` (and pair compare state refreshed) whenever the two paths actually share the same inode on disk, even if temp-backup cleanup warns or they were already linked.
  - `cargo test ui::panels::tools::` (6 passed / 0 failed), `cargo clippy --all-targets -- -D warnings`, and `cargo build --release` green.

---

## [v1.5.8] - 2026-12-21

### 简体中文

#### 界面优化与 bug 修复 (UI Polish & Bug Fixes)
- **调参页与高级配置布局打磨 (`src/ui/tune/{llama_script,model_llama,strata_config}.rs`, `src/main.rs`, `src/ui/panels/bg_results.rs`, `lang/en.json`)**：
  - `llama_script.rs` 将 19 行平铺项重构为核心参数 + 可折叠「高级缓存 / 多卡与内存开关」（有非空值时自动展开）；`model_llama.rs` / `llama_script.rs` / `strata_config.rs` 统一划分分组小标题（缓存与 KV 调度、多卡与鉴权、内存与实验开关；资源与调度、投机与加载项、分词与环境）。
  - 模型库与脚本调参页为 `--cache-disk` 增加「浏览… / 清除」目录选择器；目录存在性检测改走已有异步 `ui::library::dir_exists_cached`，消除每帧同步磁盘 `is_dir()`。
  - 修正 `--cache-disk-min-tokens` 默认值占位提示（`256` → `1024`，对齐 `llama-server b13559` 实际默认值），并为非法 `--cache-disk-max-size`（`0` / `< -1` / 非整数）与负数 `--cache-disk-min-tokens` 增加实时红字校验提示。
- **多轮深度审计与 bug 修复 (`src/script/tune/{mod,strata_cfg}.rs`, `src/script/launch/direct.rs`, `src/script/companions.rs`, `src/ui/library/health.rs`, `src/ui/tune/{model_llama,model_strata,llama_script}.rs`, `src/ui/panels/bg_results.rs`)**：
  - **llama.cpp `b13559`**：`TuneParams::from_content` 补全 `--draft` / `--draft-n` 旧别名解析并自动迁移至 `--spec-draft-n-max`；新增 `quote_script_path()` 修复含空格路径与非根目录尾反斜杠引号转义（如 `"D:\AI Cache\"`）；`start_llama_direct` 新增 `--cache-disk` 目录、`--cache-disk-max-size` 与 `--cache-disk-min-tokens` 启动前校验，避免静默闪退。
  - **跨引擎 KV 映射与漂移检测**：`sanitize_llama_kv` 补 `k4v4`/`int4` → `q4_0`；`sanitize_strata_kv` 与 `detect_strata_config_drift` 补 `f8_e4m3` → `fp8`（及 `k4v4`/`int4` → `q4_0`）。
  - **Strata 0.2.36 / NemoChonk 适配加固**：`save_strata_vision_to_config` 同步更新 `ui_vision_device`（`yes` / `cpu` / `no`）；`save_strata_extra_to_config` 清理 `user_args` 中残留旧 `--dmtp5` 且仅在实际变动时写回 `args` / `args_written`；`load_strata_params_from_config` 改为先查 `user_args` 全别名再回落 `args`，防止跨别名遮蔽；`companions.rs` 支持自动识别 `tokenizer-serve` / `tokenizer-*` / `tokenizer_*` 目录；`strata_supports_kv_offload` 与一键显存配参正确排除 NemoChonk 不支持的 `--turbo` / `--kv-offload` / `--kv-resident`。
  - **交互与持久化一致性**：修复 `PickedCacheDiskForModel` 未匹配 `m:<name>|<profile>`、缺少 `mut_busy` 保护 / `sync_active_profile()` / 失败回滚的问题；`llama_script.rs` 与 `model_llama.rs` 补齐 `cache_disk*` trim；更新 `model_store.rs` `PARAM_KEYS` 注释（`53` → `60`）并补齐 `lang/en.json`（2038 键）。
- **回归测试与静态检查**：新增 NemoChonk `ui_vision_device` / 残留 `--dmtp5` / `tokenizer-serve` / 跨别名覆盖、llama `--draft`/`--draft-n` 迁移、尾斜杠引号转义、跨引擎 KV 映射及 `--cache-disk*` 启动校验等回归测试；`cargo test`（399 passed / 0 failed）、`cargo clippy --all-targets -- -D warnings` 与 `cargo build --release` 全量通过。

### English

#### UI Polish & Bug Fixes
- **Tuning & advanced-config layout polish (`src/ui/tune/{llama_script,model_llama,strata_config}.rs`, `src/main.rs`, `src/ui/panels/bg_results.rs`, `lang/en.json`)**:
  - Reorganized `llama_script.rs` from 19 flat rows into core controls plus a collapsible advanced section (auto-opened when non-empty); added consistent section sub-headers across `model_llama.rs`, `llama_script.rs`, and `strata_config.rs`.
  - Added Browse / Clear folder pickers for `--cache-disk` in both model and script tuning views, and switched directory checks to the existing async `ui::library::dir_exists_cached`.
  - Fixed the `--cache-disk-min-tokens` placeholder hint (`256` → `1024`, matching `llama-server b13559`) and added inline validation warnings for invalid `--cache-disk-max-size` / negative `--cache-disk-min-tokens`.
- **Multi-round audit & bug fixes (`src/script/tune/{mod,strata_cfg}.rs`, `src/script/launch/direct.rs`, `src/script/companions.rs`, `src/ui/library/health.rs`, `src/ui/tune/{model_llama,model_strata,llama_script}.rs`, `src/ui/panels/bg_results.rs`)**:
  - **llama.cpp `b13559`**: parsed legacy `--draft` / `--draft-n` and migrated them to `--spec-draft-n-max`; added `quote_script_path()` to safely quote spaced paths and strip non-root trailing backslashes; added pre-launch validation for `--cache-disk`, `--cache-disk-max-size`, and `--cache-disk-min-tokens`.
  - **Cross-engine KV mapping & drift detection**: mapped `k4v4`/`int4` → `q4_0` in `sanitize_llama_kv` and `f8_e4m3` → `fp8` (plus `k4v4`/`int4` → `q4_0`) in `sanitize_strata_kv` and `detect_strata_config_drift`.
  - **Strata 0.2.36 / NemoChonk hardening**: synced `ui_vision_device` when saving NemoChonk vision; cleared stale `--dmtp5` from `user_args` and avoided spurious `args` / `args_written` rewrites; checked all `user_args` ctx/kv aliases before falling back to `args`; recognized `tokenizer-serve` / `tokenizer-*` / `tokenizer_*` directories in `companions.rs`; excluded unsupported `--turbo` / `--kv-offload` / `--kv-resident` for NemoChonk in `health.rs` and auto-recommendation.
  - **UI & persistence consistency**: fixed `PickedCacheDiskForModel` profile-key matching, `mut_busy` guard, `sync_active_profile()`, and save rollback; trimmed `cache_disk*` fields in both tune editors; updated the `PARAM_KEYS` comment (`53` → `60`) and `lang/en.json` (2038 keys).
- **Regression & static checks**: added tests covering NemoChonk `ui_vision_device`, stale `--dmtp5`, `tokenizer-serve`, cross-alias precedence, `--draft`/`--draft-n` migration, trailing-backslash quoting, cross-engine KV mapping, and `--cache-disk*` launch validation; `cargo test` (399 passed / 0 failed), `cargo clippy --all-targets -- -D warnings`, and `cargo build --release` green.

---

## [v1.5.7] - 2026-12-21

### 简体中文

#### 新功能与生态适配 (Features & Adaptations)
- **Strata 0.2.35 / 0.2.36（含 0.2.36.1 热修 `strata-nemochonk 0.1.88`）适配 (`src/system/strata.rs`, `src/script/tune/{strata_cfg,strata_series}.rs`, `src/script/{mod,companions}.rs`, `src/ui/library/classify.rs`, `src/ui/*`)**：
  - 新增 `NemoChonk-Nano-95B-A7B` 家族与专用分引擎 `strata-nemochonk`（`shape = nemochonk`）的展示名、架构标识、系列识别与 `Mistral` 家族归类，覆盖 `Ultra` / `Compact` / `UD-Q4_K_XL` / `Q4_K_M` / `BF16-MXFP4` 及 `nemochonk_*` 配置提示键。
  - 辅助分片过滤与自动关联：`is_auxiliary_model_file` 与 `companions.rs` 支持识别并过滤 `DMTP5.strata`（`dmtp` / `dmtp5`），避免目录扫描误将草稿分片导入为主模型；`Vision.strata` 继续自动识别关联；`FAMILIES` 加入 `nemochonk`。
  - 运行配置读写与真实配置同步修复：`default_ctx_flag` → `--ctx`、`default_kv_flag` → `--kv`，剥离不兼容的 `--turbo` / `--turbo-max` / `--fast-kernels` / `--kv-prealloc` / `--kv-offload` / `--kv-resident` / `--vram-reserve`，且不将并发改为 `--batch`；读写 `nemochonk_vision` / `nemochonk_vision_device` / `--vision-mode` / `--mmproj` 与 `nemochonk_dmtp5` / `--dmtp5` / `--spec-pack`（不污染 `qwen4_mtp` 或旧版 `vision` 对象）。对照本机真实 `strata-nemochonk-compact.json` 发现并修复保存时 `args` / `args_written` 与顶层键不同步的问题，并明确 `nemochonk_vision_device` 优先级高于残留 `ui_vision_device`。
  - 核实 Strata v0.2.35/v0.2.36 的 AMD/Mac `q4_lite` 包内仍为统一主引擎 `strata`，保留 v1.5.6 Qwen4 统一主引擎逻辑；更新引擎页、KV 提示、环境变量提示（`NCXV_THREADS=4` / `NCX_PEER_POOL=1`）及 `lang/en.json`。
- **llama.cpp Pre-release `b13559` 适配与真机参数实测 (`src/model_store.rs`, `src/script/launch/direct.rs`, `src/script/tune/{mod,gguf}.rs`, `src/ui/tune/{model_llama,llama_script}.rs`, `lang/en.json`)**：
  - 破坏性参数迁移（已在真机 `llama-server.exe b13559` 验证）：已移除 `--no-mmap` / `--mlock` 统一改为 `--load-mode none|mmap+mlock|mlock`（解析兼容 `-lm`/`--load-mode` 与旧 flag，并保留用户显式 `--load-mode dio/mmap/auto`）；已移除 `--draft` / `--draft-n` / `--draft-max` 自动迁移为 `--spec-draft-n-max`。
  - 原生 FP8 KV Cache：支持 `f8_e4m3`（`fp8` 映射到原生 `f8_e4m3`，显存估算按 `(1, 2)` 计算）；`--spec-type` 选项补充 `draft-dflash` / `draft-dflash2` / `draft-eagle3`。
  - 新增 `b13559` 开关与持久化（`PARAM_KEYS` 增至 60 键）：`--moe-cache-fit`、`--cache-disk`（带实时 `⚠ 目录不存在` 提醒）、`--cache-disk-max-size`、`--cache-disk-min-tokens`、`--kv-unified-preempt`、`--cache-idle-slots`、`--no-chat-input-special`，同步补齐模型页、脚本调参页及英文翻译。
- **回归测试与静态检查**：新增 NemoChonk 辅助分片/伴随关联/真实配置同步测试与 `llama.cpp b13559` 全参数迁移/开关回归测试；`cargo test`（399 passed / 0 failed）、`cargo clippy --all-targets -- -D warnings` 与 `cargo build --release` 全量通过。

### English

#### Features & Adaptations
- **Strata 0.2.35 / 0.2.36 (incl. 0.2.36.1 `strata-nemochonk 0.1.88` hotfix) adaptation (`src/system/strata.rs`, `src/script/tune/{strata_cfg,strata_series}.rs`, `src/script/{mod,companions}.rs`, `src/ui/library/classify.rs`, `src/ui/*`)**:
  - Added `NemoChonk-Nano-95B-A7B` / `strata-nemochonk` (`shape = nemochonk`) display name, known arch, series detection (`Ultra`, `Compact`, `UD-Q4_K_XL`, `Q4_K_M`, `BF16-MXFP4`, `nemochonk_*` config hints), and `Mistral` family classification.
  - Companion filtering & discovery: recognized `dmtp` / `dmtp5` in `is_auxiliary_model_file` and `companions.rs` so `DMTP5.strata` draft shards are skipped during model scans and auto-linked as companions; added `nemochonk` to `FAMILIES`.
  - Run-config read/write & real-config sync fix: `--ctx` and `--kv` defaults for NemoChonk, stripping incompatible Qwen4/Inkling flags without rewriting concurrency to `--batch`; read/write `nemochonk_vision` / `nemochonk_vision_device` / `--vision-mode` / `--mmproj` and `nemochonk_dmtp5` / `--dmtp5` / `--spec-pack` without polluting `qwen4_mtp` or legacy `vision` objects. Fixed `args` / `args_written` sync against real local `strata-nemochonk-compact.json`, and ensured `nemochonk_vision_device` takes precedence over stale `ui_vision_device`.
  - Confirmed upstream AMD/Mac `q4_lite` packages in v0.2.35/v0.2.36 still ship the unified main `strata` binary; updated engine hints, KV/env tooltips (`NCXV_THREADS=4` / `NCX_PEER_POOL=1`), and `lang/en.json`.
- **llama.cpp Pre-release `b13559` adaptation & real-binary verification (`src/model_store.rs`, `src/script/launch/direct.rs`, `src/script/tune/{mod,gguf}.rs`, `src/ui/tune/{model_llama,llama_script}.rs`, `lang/en.json`)**:
  - Breaking flag migration (verified against live `llama-server.exe b13559`): replaced removed `--no-mmap` / `--mlock` with `--load-mode none|mmap+mlock|mlock` (parsing `-lm` / `--load-mode` and legacy flags while preserving explicit `dio`/`mmap`/`auto`); auto-migrated removed `--draft` / `--draft-n` / `--draft-max` to `--spec-draft-n-max`.
  - Native FP8 KV cache: added `f8_e4m3` (mapping `fp8` → `f8_e4m3`, `(1, 2)` VRAM ratio); expanded `--spec-type` choices with `draft-dflash`, `draft-dflash2`, and `draft-eagle3`.
  - Added UI toggles & persistence (`PARAM_KEYS` → 60 keys) for `--moe-cache-fit`, `--cache-disk` (with live missing-dir warning), `--cache-disk-max-size`, `--cache-disk-min-tokens`, `--kv-unified-preempt`, `--cache-idle-slots`, and `--no-chat-input-special`, plus `lang/en.json` translations.
- **Regression & static checks**: added NemoChonk companion/config-sync tests and `llama.cpp b13559` migration/toggle tests; `cargo test` (399 passed / 0 failed), `cargo clippy --all-targets -- -D warnings`, and `cargo build --release` green.

---

## [v1.5.6] - 2026-12-19

### 简体中文

#### 重大适配 (Breaking Adaptation)
- **Strata 0.2.34 适配：Qwen4 全平台统一主引擎 (`src/script/tune/{strata_cfg,strata_series,mod}.rs`, `src/script/launch/{direct,export}.rs`, `src/router.rs`, `src/ui/*`)**：
  - Strata `v0.2.34` 彻底移除 `strata-q4-lite` 二进制与 `STRATA_QWEN4_ON_MAIN` 环境变量（含 AMD HIP 平台），Qwen4 全系固定由主引擎 `strata` 运行；启动、导出脚本与推荐预设不再注入/写出路由变量，旧值一律忽略并在下次写回时清理。
  - 旧配置自动迁移：读取或保存 `strata-*.json` 时，旧 `strata-q4-lite` exe 改写为主引擎（`component:strata-q4-lite/...` → `component:strata`，裸名 `strata-q4-lite.exe` → `strata.exe`），缺失 `arch` 时补 `qwen4exp_q4_lite`；`env.STRATA_QWEN4_ON_MAIN` 删键（env 删空移除整段）；Qwen4 并发参数 `--parallel N` / 顶层 `parallel` 统一转成主引擎 `--batch N`（非 Qwen4 引擎仍写 `--parallel`）；旧 `--vram-reserve N` 剥离并按需转写为 `--vram-reserve-mib N`（保留 `--vram-reserve-mib` 原值）；首次迁移自动在同目录留 `*.bak` 备份（不覆盖既有备份），修复函数一并应用迁移。
  - 高级项同步加固：Strata 高级页并发槽保存后同步刷新 `--batch` 快照，防止旧快照把刚写的 `--batch` 当空值清掉；`save_strata_extra_to_config` 跳过退役 env 行并顺手清 `--vram-reserve`；`STRATA_RAM_KEEP_GIB` 注入保留不变。
  - UI 全面更新：调参页/模型页移除「Qwen4 引擎路由」切换，改为「固定主引擎 strata」标识；并发槽提示更新为「Qwen4 写主引擎 `--batch N`，其他引擎写 `--parallel`」；引擎页文案更新为 0.2.34 全平台统一主引擎（旧独立引擎仅提示可删除遗留文件）；模型详情不再显示路由徽标；推荐配参不再写 `qwen4_route`，低显存时仅保留 `STRATA_RAM_KEEP_GIB` 兜底。
- **回归测试与静态检查**：新增 Strata 0.2.34 迁移回归测试（值级/文件级/幂等/备份/非 Strata JSON 不动/读取不改盘/extra env 退役行跳过/非 Qwen4 仍写 `--parallel` 等 6 例）；目录条目快照缓存测试改用独立快照表，消除并行测试互相清空全局缓存导致的偶发失败；全量 `cargo test`（397 passed / 0 failed）与 `cargo clippy --all-targets -- -D warnings` 通过。

### English

#### Breaking Adaptation
- **Strata 0.2.34 adaptation: unified main engine for Qwen4 (`src/script/tune/{strata_cfg,strata_series,mod}.rs`, `src/script/launch/{direct,export}.rs`, `src/router.rs`, `src/ui/*`)**:
  - Strata `v0.2.34` removes the `strata-q4-lite` binary and the `STRATA_QWEN4_ON_MAIN` env var on every platform (including AMD HIP); Qwen4 always runs on the main `strata` engine. Launch, script export and recommendation presets no longer inject the retired route var, and stale values are ignored and cleaned on the next save.
  - Automatic legacy-config migration on load/save of `strata-*.json`: old `strata-q4-lite` exe rewritten to the main engine, missing `arch` stamped as `qwen4exp_q4_lite`; `env.STRATA_QWEN4_ON_MAIN` dropped (empty `env` removed); Qwen4 concurrency `--parallel N` / top-level `parallel` converted to main-engine `--batch N` (non-Qwen4 engines keep `--parallel`); legacy `--vram-reserve N` stripped and converted to `--vram-reserve-mib N` when the layer lacks it; the first migration leaves a `*.bak` backup (existing backups untouched), and the args repair applies the same migration.
  - Hardened advanced-config sync: the concurrency slot save now refreshes the `--batch` snapshot so a stale snapshot cannot wipe it; `save_strata_extra_to_config` skips the retired env line and clears legacy `--vram-reserve`; `STRATA_RAM_KEEP_GIB` injection is unchanged.
  - UI refresh: tuning/model pages drop the Qwen4 engine-route picker in favor of a fixed-main-engine badge; the concurrency hint explains Qwen4 writes main-engine `--batch N` while other engines use `--parallel`; the engines page documents the 0.2.34 unified main engine; model detail no longer shows route badges; recommendation presets no longer write `qwen4_route`, keeping only the `STRATA_RAM_KEEP_GIB` fallback under low VRAM.
- **Regression & static checks**: new Strata 0.2.34 migration regression tests (value/file level, idempotence, backup, non-Strata JSON untouched, read-only loads, retired env line skipping, non-Qwen4 keeps `--parallel`, 6 cases); the companion directory-snapshot cache test now uses a private snapshot map so parallel tests clearing the global cache can no longer flake it; full `cargo test` (397 passed / 0 failed) and `cargo clippy --all-targets -- -D warnings` green.

---

## [v1.5.5] - 2026-12-17

### 简体中文

#### 新功能与生态升级 (Features)
- **Strata 0.2.33 适配与 Qwen4 DFlash2 支持 (`src/system/strata.rs`, `src/script/tune/{strata_cfg,strata_series}.rs`, `src/ui/panels/{monitor,strata_monitor}.rs`, `src/ui/tune/{model_strata,strata_config,strata_script}.rs`)**：
  - 跟进 Strata `v0.2.33` 发布变更，开放 Qwen4 系列模型的 DFlash2 投机采样支持（不再仅限 Qwen3.8 Flash），完善配置写回、系列识别与调参交互。
  - 修复启动 Strata 引擎时「监测」页面速度显示不可用的问题，打通实时预填/解码速度与遥测展示。
- **重复文件扫描记录与硬链接转换自动移出 (`src/ui/panels/tools.rs`, `src/ui/panels/file_hash.rs`)**：
  - 在重复文件扫描中记录并保留已扫描文件数据，点击「转为硬链接」完成后自动从重复列表中移除已处理条目；加固 `quick_file_fingerprint` 对已打开文件句柄元信息与长度的校验。
- **新 UI 视觉与布局持续打磨 (`src/theme.rs`, `src/ui/*`, `lang/en.json`)**：
  - 持续优化模型库、监测、对话、工具、详情、调参与设置页的视觉层级、间距、自动换行、对比度与窄窗响应式布局，并同步更新英文语言包 `lang/en.json`。

#### 深度审计与健壮性加固 (Fixed & Hardened)
- **统一路由与 Anthropic 代理 (`src/router.rs`, `src/router_anthropic.rs`)**：
  - `RouterHandle::reconcile` 归一化端口比较；按 RFC 7230 §3.3.3 拒绝同时携带 `Transfer-Encoding: chunked` 与 `Content-Length` 的请求并校验 origin-form 请求目标；OpenAI 与 Anthropic 转译请求均正确剥离 `@preset` 档位后缀。
- **模型中心、应用自更新与引擎更新 (`src/model_hub.rs`, `src/update.rs`, `src/engine.rs`)**：
  - 严格校验 `owner/repo` 双段格式（拦截 `ftp://`、`file://` 等非法 scheme）、裁剪 Windows 保留设备名主干（如 `CON .gguf`）并校验 HTTPS authority 主机；配置自定义代理时清空 `ALL_PROXY`/`all_proxy`。
  - 下载原子改名前循环内校验 SHA-256（不匹配自动从 0 重试）；`list_llama_versions_in` 防符号链接穿透；Unix 更新脚本补齐 `python3 hashlib.sha256` 校验回退与 `--` 参数分隔符。
- **包装器、进程治理与系统探针 (`src/wrap.rs`, `src/proc.rs`, `src/system/*`, `src/script/*`)**：
  - 正则匹配前剥离 ANSI CSI/OSC 转义序列，扩展 `st_ready` 匹配 `https?://`；裁剪 Windows 批处理路径与 `sys_tool` 名称；加固 `comfyui_version.py` 解析、代理/资源 URL 主机校验，并从局域网 IP 列表过滤 `0.0.0.0`/广播/组播地址。
- **模型库、体检、显存估算、遥测与 i18n (`src/ui/library/*`, `src/ui/helpers/*`, `src/ui/panels/telemetry_chart.rs`, `src/i18n/mod.rs`)**：
  - `fast_path_key` 保留根目录，Ollama 查重复用 `same_model_path`，扩展 `*vl`/`4v`/`internvl` 视觉分类；修复 `estimate_vram_for_audit` 外置分片重复计入，在 `audit_models` 新增 Strata 失效 `mtp` 路径体检，并在 `estimate_gpu_weight_bytes*` 中对 Strata 模型忽略 llama 专属 `params.shard`。
  - `parse_vram_pair` 补齐 `'b'` 字节单位与设备前缀剥离（如 `GPU0: 12.4 / 24.0 GB`）；语言包在泄漏 `LeakMap` 前去重，支持基础语言码回退地区码（`"en"` → `"en-us"`），并全面启用 `RwLock` 锁中毒恢复。
- **回归测试与静态检查**：`cargo test --offline --locked`（387 passed / 0 failed）与 `cargo clippy --offline --locked --all-targets -- -D warnings`（0 警告）全量通过。

### English

#### Features
- **Strata 0.2.33 & DFlash2 for Qwen4 (`src/system/strata.rs`, `src/script/tune/{strata_cfg,strata_series}.rs`, `src/ui/panels/{monitor,strata_monitor}.rs`, `src/ui/tune/{model_strata,strata_config,strata_script}.rs`)**:
  - Updated for Strata `v0.2.33`, enabling DFlash2 speculative decoding for Qwen4 models (no longer restricted to Qwen3.8 Flash) across config sync, series detection, and tuning UI.
  - Fixed Strata engine speed showing as unavailable on the Monitor page, restoring live prefill/decode speed telemetry.
- **Duplicate Scanner Persistence & Auto-Removal on Hardlink Conversion (`src/ui/panels/tools.rs`, `src/ui/panels/file_hash.rs`)**:
  - Preserved scanned file data in the duplicate scanner and automatically removed converted items from the duplicate list after converting to hardlinks; tightened `quick_file_fingerprint` handle metadata/length validation.
- **UI Visual & Layout Refinements (`src/theme.rs`, `src/ui/*`, `lang/en.json`)**:
  - Continued refining visual hierarchy, spacing, wrapping, contrast, and responsive layouts across Library, Monitor, Chat, Tools, Detail, Tune, and Settings, with synced `lang/en.json`.

#### Fixed & Hardened
- **Unified Router & Anthropic Proxy (`src/router.rs`, `src/router_anthropic.rs`)**:
  - Normalized ports in `RouterHandle::reconcile`, rejected dual `Transfer-Encoding: chunked` + `Content-Length` requests per RFC 7230 §3.3.3, validated origin-form request targets, and stripped `@preset` suffixes for both OpenAI and Anthropic translated requests.
- **Model Hub, Self-Update & Engine Updater (`src/model_hub.rs`, `src/update.rs`, `src/engine.rs`)**:
  - Enforced strict 2-segment `owner/repo` validation (rejecting `ftp://`/`file://`), trimmed Windows reserved device stems (`CON .gguf`), validated HTTPS authority hosts, and cleared `ALL_PROXY`/`all_proxy` when a custom proxy is active.
  - Added in-loop SHA-256 verification before atomic rename with retry-from-0 on mismatch, symlink-safe `list_llama_versions_in`, and `python3 hashlib.sha256` fallback + `--` separators in Unix update scripts.
- **Wrapper, Process & System Probes (`src/wrap.rs`, `src/proc.rs`, `src/system/*`, `src/script/*`)**:
  - Stripped ANSI CSI/OSC sequences before regex matching and matched `https?://` in `st_ready`; trimmed Windows batch paths and `sys_tool` names; hardened `comfyui_version.py` parsing, proxy/asset URL host validation, and filtered `0.0.0.0`/broadcast/multicast from LAN IPs.
- **Model Library, Health, VRAM, Telemetry & i18n (`src/ui/library/*`, `src/ui/helpers/*`, `src/ui/panels/telemetry_chart.rs`, `src/i18n/mod.rs`)**:
  - Preserved root paths in `fast_path_key`, deduplicated Ollama imports via `same_model_path`, expanded `*vl`/`4v`/`internvl` vision classification, fixed external-shard double-counting in `estimate_vram_for_audit`, added broken Strata `mtp` path checks in `audit_models`, and ignored llama-only `params.shard` on Strata models in `estimate_gpu_weight_bytes*`.
  - Added `'b'` byte unit and device-prefix stripping (`GPU0: 12.4 / 24.0 GB`) in `parse_vram_pair`; deduplicated i18n packs before leaking `LeakMap`, added base-to-regional language fallback (`"en"` -> `"en-us"`), and added poison-recovering `RwLock` access.
- **Tests & lint**: `cargo test --offline --locked` (387 passed / 0 failed) and `cargo clippy --offline --locked --all-targets -- -D warnings` (0 warnings) pass cleanly.

---

## [v1.5.4] - 2026-12-16

### 简体中文

#### 新功能与生态升级 (Features)
- **Strata 0.2.32 统一主引擎全面适配 (`src/system/strata.rs`, `src/script/tune/strata_cfg.rs`, `src/ui/settings/engines.rs`, `src/ui/panels/model_detail.rs`)**：
  - 适配非 AMD 平台将 Qwen4 (`strata-q4-lite`) 并入统一 `strata` 主引擎，保留 AMD HIP / 旧版 `strata-q4-lite` 分引擎识别与状态展示；支持 4 级专家调度遥测指标与 `strata-*.json` 双向同步 (`qwen4_mtp_mode` / `--drafting`)。
- **内置「对话」工作区与思考程度联动 (`src/chat_store.rs`, `src/ui/panels/chat.rs`, `src/script/metrics.rs`)**：
  - 左侧导航栏「模型」上方新增「对话」标签，默认自动连接当前运行中的 LLM 模型（`llama.cpp` / `Strata`），流式 SSE 实时输出 `<think>` 折叠思考与正式回复，按模型分组持久化对话历史到 `chat_history.json`，支持二级模型侧边栏切换、搜索、内联重命名与导出 Markdown。
  - 在「附带图片」右侧新增引擎联动的思考程度开关（同步发送 `reasoning_effort` / `chat_template_kwargs.enable_thinking` / `reasoning_budget`），支持视觉图片提问与多轮历史降级容错。
- **跨目录伴随文件 & GGUF 多分片复用与手动分片管理 (`src/script/companions.rs`, `src/ui/panels/model_form.rs`, `src/ui/panels/model_detail.rs`)**：
  - 自动在当前目录与已配置模型目录的各子文件夹之间发现并复用 `mmproj`、`tokenizer`、`PLE`、`N-gram`、`MTP`、`DFlash2` 及 GGUF 第 `2..=N` 分片；支持逐片手动指定分片，启动前 0 字节硬链接挂载（跨盘自动回退）。
- **左侧「工具」页：硬链接管理 & 重复文件排查 (`src/ui/panels/tools.rs`, `src/ui/panels/file_hash.rs`)**：
  - 支持单文件/目录硬链接查询、跨模型共享硬链接创建（带同分区校验与重命名）以及保护最后一份真实数据的安全删除；支持双文件与目录重复文件扫描（先索引秒判硬链接，再流式校验 MD5 / SHA-256 并支持一键无损转为硬链接）。
- **统一监控大屏风格 (`src/ui/panels/monitor.rs`, `src/script/metrics.rs`)**：
  - 将 `llama.cpp` 监测页面全面统一为 Strata 监控大屏布局（KPI 卡片、实时速率曲线、`/metrics` 与 `/props` KV/槽位状态与一键复制 JSON 快照）。

#### 性能优化与 Bug 修复 (Performance & Fixed)
- **模型库流畅度重构 (`src/ui/library/*`, `src/ui/helpers/*`)**：
  - 引入 3 线程有界异步探测池、8 秒共享目录快照（`dir_entries_cached`）、`show_viewport` 卡片视口裁剪及 `GALLEY_CACHE` 上限控制，消除大库卡顿与顶部按钮错位/大面积空白；修复「共享伴随文件」卡片换行与 `Tokenizer` 汇总遗漏。
- **全仓深度审计修复**：
  - 修复历史图片失效阻塞多轮对话、`delta.reasoning_content: null` 丢思考、SSE 尾行丢失/静默空成功、对话 IME/Enter 发送与内联重命名 `Escape` 判定、监控暂停采样与停止后残留缓存、Strata `drafting`/`qwen4_mtp_mode` 回写冲突、通用分片名跨模型误复用、硬链接/查重工具对符号链接/Unix 扫描根目录的安全防护，以及补全 `lang/en.json` 去重与英文词条。

### English

#### Features
- **Strata 0.2.32 Unified Main Engine Support (`src/system/strata.rs`, `src/script/tune/strata_cfg.rs`, `src/ui/settings/engines.rs`, `src/ui/panels/model_detail.rs`)**:
  - Updated detection and UI status for merging `strata-q4-lite` (Qwen4) into the unified main `strata` engine on non-AMD platforms while preserving standalone `strata-q4-lite` support for AMD HIP / legacy installs, with 4-tier telemetry metrics and `strata-*.json` sync (`qwen4_mtp_mode` / `--drafting`).
- **Built-in Chat Tab with Engine-Linked Thinking Effort (`src/chat_store.rs`, `src/ui/panels/chat.rs`, `src/script/metrics.rs`)**:
  - Added `Chat` above `Models` on the nav rail: auto-connects to active LLM servers (`llama.cpp` / `Strata`), streams SSE tokens with collapsible `<think>` reasoning, persists per-model conversation history in `chat_history.json`, and provides a secondary model-history sidebar with search, inline rename, and Markdown export.
  - Added an engine-linked thinking effort selector next to `Attach Image` (sending `reasoning_effort`, `chat_template_kwargs.enable_thinking`, and `reasoning_budget` as appropriate), plus vision image attachment support.
- **Cross-Folder Companion & Multi-Shard GGUF Reuse (`src/script/companions.rs`, `src/ui/panels/model_form.rs`, `src/ui/panels/model_detail.rs`)**:
  - Automatically discovers reusable `mmproj`, `tokenizer`, `PLE`, `N-gram`, `MTP`, `DFlash2`, and `2..=N` GGUF shards across model subfolders with manual per-slot shard assignment and zero-byte hardlink staging on launch.
- **Tools Tab: Hardlink Manager & Duplicate File Checker (`src/ui/panels/tools.rs`, `src/ui/panels/file_hash.rs`)**:
  - Query hardlinks for files/folders, create hardlinks with same-volume verification and custom names, safely delete non-last links, compare pairs or scan directories (fast hardlink detection + streaming MD5 / SHA-256 verification), and deduplicate into hardlinks safely.
- **Unified Strata-Style Monitor for `llama.cpp` (`src/ui/panels/monitor.rs`, `src/script/metrics.rs`)**:
  - Redesigned the standard monitor view to match the Strata KPI/telemetry dashboard using live `/metrics` + `/props` data and JSON snapshot export.

#### Performance & Bug Fixes
- **Model Library Responsiveness & UI Polish (`src/ui/library/*`, `src/ui/helpers/*`)**:
  - Added bounded background probe pools, 8s shared directory snapshots (`dir_entries_cached`), `show_viewport` card culling, and `Shared Companions` layout/tokenizer fixes.
- **End-to-End Audit Fixes**:
  - Fixed multi-turn chat bricking on deleted historical images, `delta.reasoning_content: null` fallback, SSE trailing-line & error handling, IME/Enter & inline rename `Escape` handling, monitor pause/stopped-state isolation, `strata-*.json` `drafting` sync overwrites, generic shard conflict guards, symlink/Unix root safety guards in Tools, cross-platform clippy/test issues, and `lang/en.json` deduplication/completeness.

---

## [v1.5.3] - 2026-12-15

### 简体中文

#### 视觉与布局优化 (UI & Layout)
- **新 UI 视觉、排版、窄屏与高缩放适配 (`src/theme.rs`, `src/ui/*`)**：
  - 全面打磨导航栏、顶部状态栏、底部运行栏、侧边栏、监控页、用量统计页、模型库、详情页、调参页与设置页的响应式布局、间距层次、长路径/模型名截断与自动换行（`.wrap()`），修复窄窗口与高 DPI 缩放下的文字错位、溢出与截断问题。
  - 全项目补齐浅色主题可读对比度（`theme::readable_accent` 覆盖模型库工具/徽章、侧边栏微标、用量表运行圆点与状态提示），同步补齐导航栏更新状态联动与设置「关于」子项状态点。
  - 为全界面禁用态按钮统一补充 `on_disabled_hover_text` 说明（引擎管理、模型库、侧边栏、详情页、调参表单与关于页），并优化侧边栏批量删除 6 秒确认自动重绘复位。

#### 深层 Bug 修复与健壮性加固 (Fixed & Improved)
- **并发互斥守卫与异步回调安全 (`src/ui/panels/*`, `src/ui/tune/*`, `src/ui/library/*`, `src/ui/settings/*`)**：
  - 为托盘/底栏一键停止、侧边栏与详情页停止/转入模型库、模型表单与 Strata/ComfyUI 调参控件全面补齐调优/压测/引擎任务并发互斥守卫，防止并发编辑与自动保存竞态。
  - 在 `bg_results.rs` 的异步文件选择器回调（重定位、`mmproj`、`--shard`、`--ple-gguf`、Strata JSON）中复核运行态与忙锁，避免打开对话框期间新启动的服务被异步覆盖。
  - `delete_sidebar_selected_batch` 将多模型批量删除合并为单次事务写盘（`purge_models_ui_state`），消除循环多次落盘风险。
- **Strata 监控、协议与底层边界加固 (`src/ui/panels/strata_monitor.rs`, `src/router_anthropic.rs`, `src/script/metrics.rs`, `src/model_hub.rs`, `src/proc.rs`, `src/tray.rs`)**：
  - Strata SSE 退避与不支持缓存改为按 `"{key}@{port}"` 维度键控，修复更改端口后误继承旧端口 60 秒退避的问题；`strata_reset` 成功后清理残留自动保存重试标记。
  - 补全 `proc::format_win_cmd_batch_arg` 对批处理路径中 NUL 字符的剔除，并确保 Win32 托盘 `NOTIFYICONDATAW.szTip` 始终以 NUL 结尾。
  - 持续加固 Anthropic SSE 协议转译、遥测解析、下载器校验、配置/模型库容错及跨平台对话框与进程治理。
- **回归测试与静态检查**：`cargo test --offline --locked`（335 passed / 0 failed）与 `cargo clippy --offline --locked --all-targets -- -D warnings`（0 警告）全量通过。

### English

#### UI & Layout
- **Modern UI visual polish, responsive wrapping & high-DPI scaling (`src/theme.rs`, `src/ui/*`)**:
  - Refined spacing, truncation with full-path hover tooltips, and `.wrap()` text flow across the nav rail, top/bottom bars, sidebar, Monitor/Usage tabs, Model Library, Detail views, Tune tabs, and Settings, fixing text misalignment and clipping under narrow viewports and high-DPI scaling.
  - Applied `theme::readable_accent` across Model Library tools/chips, sidebar badges, and Usage running indicators for crisp light-theme contrast, and synced update status indicators across the nav rail and Settings -> About.
  - Added clear `on_disabled_hover_text` explanations on disabled buttons across Settings, Model Library, Sidebar, Detail, and Tune views, and scheduled repaint wakeups so the 6-second batch-delete confirmation resets automatically.

#### Fixed & Improved
- **Concurrency mutual-exclusion guards & async callback safety (`src/ui/panels/*`, `src/ui/tune/*`, `src/ui/library/*`, `src/ui/settings/*`)**:
  - Extended busy/running guards across Stop All (tray & runbar), sidebar/detail Stop & Import-to-Library, Model Form, and Strata/ComfyUI tune grids to prevent mid-tune/mid-bench/mid-launch races.
  - Re-validated running and busy state inside async file-picker callbacks in `bg_results.rs` (`PickedGgufForEdit`, `PickedMmprojForModel`, `PickedShardForModel`, `PickedPleForModel`, `PickedStrataJsonForScript`).
  - Batched multi-model deletion in `delete_sidebar_selected_batch` into a single `purge_models_ui_state` write instead of N separate disk writes.
- **Strata monitor, protocol & low-level hardening (`src/ui/panels/strata_monitor.rs`, `src/router_anthropic.rs`, `src/script/metrics.rs`, `src/model_hub.rs`, `src/proc.rs`, `src/tray.rs`)**:
  - Keyed Strata SSE `unsupported_keys` and `retry_after` by `"{key}@{port}"` so changing a port never inherits a stale 60s backoff; cleared pending tune autosave retries on `strata_reset`.
  - Stripped NUL bytes from `batch` paths in `proc::format_win_cmd_batch_arg` and guaranteed NUL termination on Win32 `NOTIFYICONDATAW.szTip`.
  - Further hardened Anthropic SSE translation, telemetry parsing, Model Hub verification, config/store resilience, and cross-platform dialogs/process management.
- **Tests & lint**: `cargo test --offline --locked` (335 passed / 0 failed) and `cargo clippy --offline --locked --all-targets -- -D warnings` (0 warnings) pass cleanly.

---

## [v1.5.2] - 2026-12-14

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **端口归一化与脏端口自愈 (`src/script/mod.rs`, `src/script/process.rs`, `src/main.rs`, `src/router.rs`, `src/ui/library/health.rs`, `src/ui/library/tools.rs`, `src/ui/panels/actions.rs`, `src/ui/settings/network.rs`)**：
  - 新增 `normalize_port_token` / `normalize_port_str`，统一去除端口前后空白与前导零（如 `" 08092 "` → `"8092"`），非法值回退 `trim()`；路由、启停、模型库、网络设置与保留端口检测全部改走归一化比较，修复前导零端口导致的鉴权/占用判断失配，并自愈历史配置中的脏端口。
- **锁中毒恢复与并发健壮性**：全项目将 `if let Ok(g) = lock()` 的静默失败改为 `lock().unwrap_or_else(|e| e.into_inner())`，避免任一 Mutex/RwLock 中毒导致缓存、路由快照、进程记录静默失效；同步用 `let-else`、`is_some_and` 等现代语法精简。
- **断点续传魔数校验 (`src/model_hub.rs`, `src/update.rs`)**：
  - GGUF `.part` 续传前检查前 4 字节魔数（`discard_corrupt_gguf_part`）；自更新 `.part` 校验平台可执行/压缩包魔数（`discard_corrupt_part_magic`，Windows `MZ` / Linux `ELF` / macOS `PK`），被代理/认证 HTML 错误页污染的损坏分片立即删除，避免 curl `-C -` 续传完整大文件后才失败。
- **macOS 自更新加固 (`src/update.rs`)**：osascript 跨卷 `mv` 失败自动回退 `ditto`；清理步骤补删 `$bak`；tar 解包用 `--` 分隔路径防选项注入。
- **llama.cpp API Key 解析 (`src/script/mod.rs`)**：新增 `resolve_llama_port_api_key`，空 `api_key` 不再遮蔽 extra 参数中的 `--api-key`。
- **Strata 快照 KV 提取 (`src/ui/panels/strata_monitor.rs`)**：新增 `single_slot_max_held_tokens`，优先逐槽 `slot_rows` 最大值，多槽 `held_tokens` 总和不再误判为单槽超限。
- **配置与代理清洗扩展 (`src/config.rs`, `src/model_store.rs`, `src/system/update_net.rs`)**：`strip_ctrl` 覆盖 `mtp` / `draft` / `draft_vocab`；GitHub token 与代理地址去除控制字符；代理 scheme 前缀匹配大小写不敏感。
- **引擎操作互斥 (`src/ui/settings/engines.rs`, `src/ui/library/tools.rs`)**：启动/切换期间禁止删除引擎版本、自动修复与统一伴随引用（`engine_action_busy()` 守卫）；删引擎版本前同时检查运行态与 busy。
- **统一伴随引用结果细化 (`src/ui/library/tools.rs`)**：区分模型更新与 Strata 配置写入失败，部分失败提示包含失败计数与首条错误，不再笼统报成功。
- **日志裁剪 UTF-8 边界 (`src/ui/helpers/cache.rs`)**：60k/40k 裁剪重构并对齐字符边界，含中文日志切片不 panic。
- **Qwen4 视觉路径同步 (`src/script/tune/strata_cfg.rs`)**：运行配置同时写 `own_gguf_files.mmproj` 视觉路径，避免重复下载与去重失效。
- **Windows 防火墙规则 (`src/system/update_net.rs`)**：修正 netsh 参数顺序（`dir=in` 置于 `new` 之前）。
- **回归测试**：新增端口归一化、损坏分片魔数、llama API Key 回退、Qwen4 视觉同步等回归测试；`cargo test --all-targets` 310 passed / 0 failed。

### English

#### Fixed & Improved
- **Port normalization & dirty-port self-healing (`src/script/mod.rs`, `src/script/process.rs`, `src/main.rs`, `src/router.rs`, `src/ui/library/health.rs`, `src/ui/library/tools.rs`, `src/ui/panels/actions.rs`, `src/ui/settings/network.rs`)**:
  - Added `normalize_port_token` / `normalize_port_str` to strip surrounding whitespace and leading zeros (e.g. `" 08092 "` → `"8092"`) with `trim()` fallback for invalid values; router, lifecycle, model library, network settings and reserved-port checks now compare normalized ports, fixing auth/occupancy mismatches caused by zero-padded ports and self-healing legacy dirty ports.
- **Poison-recovery locking**: replaced silent `if let Ok(g) = lock()` failures with `lock().unwrap_or_else(|e| e.into_inner())` across the codebase so a poisoned Mutex/RwLock can no longer silently disable caches, router snapshots or process records; simplified with `let-else` / `is_some_and`.
- **Resume magic-byte validation (`src/model_hub.rs`, `src/update.rs`)**:
  - GGUF `.part` resume now checks the first 4 magic bytes (`discard_corrupt_gguf_part`), and self-update `.part` files are validated against platform executable/archive magic (`discard_corrupt_part_magic`, `MZ`/`ELF`/`PK`); corrupted shards polluted by proxy/auth HTML error pages are deleted up front instead of failing after resuming a full download.
- **macOS self-update hardening (`src/update.rs`)**: fall back to `ditto` when the osascript `mv` fails across volumes; clean up `$bak`; use `--` to separate tar paths from options.
- **llama.cpp API key resolution (`src/script/mod.rs`)**: added `resolve_llama_port_api_key` so an empty `api_key` no longer shadows `--api-key` in extra args.
- **Strata snapshot KV extraction (`src/ui/panels/strata_monitor.rs`)**: added `single_slot_max_held_tokens` to prefer per-slot `slot_rows` maxima; multi-slot `held_tokens` sums no longer masquerade as a single-slot overflow.
- **Config & proxy sanitization (`src/config.rs`, `src/model_store.rs`, `src/system/update_net.rs`)**: `strip_ctrl` now covers `mtp` / `draft` / `draft_vocab`; GitHub tokens and proxy addresses are stripped of control characters; proxy scheme prefixes match case-insensitively.
- **Engine-action mutual exclusion (`src/ui/settings/engines.rs`, `src/ui/library/tools.rs`)**: deleting an engine version, auto-fix and companion-repoint are now blocked while a launch/switch is in progress (`engine_action_busy()`), and engine deletion checks both running state and busy state.
- **Companion repoint result detail (`src/ui/library/tools.rs`)**: model updates and Strata config write failures are reported separately, with failure counts and the first error instead of a blanket success message.
- **UTF-8 log truncation (`src/ui/helpers/cache.rs`)**: the 60k/40k trim was reworked to stay on char boundaries so Chinese log slices never panic.
- **Qwen4 vision path sync (`src/script/tune/strata_cfg.rs`)**: run configs now also write `own_gguf_files.mmproj` so vision files aren't re-downloaded or deduped away.
- **Windows firewall rule (`src/system/update_net.rs`)**: fixed netsh argument order (`dir=in` before `new`).
- **Regression tests**: added tests for port normalization, corrupt-part magic, llama API-key fallback and Qwen4 vision sync; `cargo test --all-targets` 310 passed / 0 failed.

## [v1.5.1] - 2026-12-13

### 简体中文

#### 新增与适配 (Added)
- **Strata 0.2.30 Qwen4 新主引擎支持、参数协同与自动回落 (`src/script/tune/strata_series.rs`, `src/script/launch/{direct,export}.rs`, `src/script/tune/{mod,strata_cfg}.rs`, `src/ui/tune/{model_strata,strata_config}.rs`, `src/ui/helpers/vram.rs`, `src/system/strata.rs`, `src/router.rs`, `lang/en.json`)**：
  - 完整适配 Strata 0.2.30 的 Qwen4 主引擎路由（`STRATA_QWEN4_ON_MAIN`）、内存保留量（`STRATA_RAM_KEEP_GIB`）与主引擎卸载档位（`Qwen4MainOffload`），支持 CLI 直启、脚本导出、运行配置 JSON 往返读写与调参 UI 联动（含 `q4-lite` 连字符别名规范化）。
  - 支持主引擎探测（优先读取 manifest 版本与真实入口二进制）以及在 Strata 主引擎/Strata 组件不可用时自动平滑回落至 `q4-lite` 或 `llama.cpp`（覆盖直启、导出脚本、复制启动命令与统一路由预设切换）。
  - 显存智能配参（`recommend_optimal_params`）新增 Qwen4 主引擎卸载推荐与清理逻辑，并修正伴随 RAM 表路径识别（含 Windows 反斜杠）。

#### 修复与优化 (Fixed & Improved)
- **统一模型路由与 Anthropic 协议转发深度加固 (`src/router.rs`, `src/router_anthropic.rs`)**：
  - `resolve_target_model` 改用跨平台 `rsplit(['\\', '/'])` 提取模型文件名主干，避免 Windows 路径在 Unix 上匹配失败；补齐后端 Bearer 鉴权优先级与 `--no-api-key` 尊重。
  - 修复 Anthropic 协议转译边界：过滤空白/空工具名（含 `tool_choice` `"tool"` 裁剪空白名）、压缩 `tool_result` 内嵌图片、过滤无效 `stop_sequences`、加固流式 SSE 工具调用参数与空 `finish_reason` 处理。
- **配置持久化、模型库存储与备份安全 (`src/config.rs`, `src/model_store.rs`)**：
  - `import_backup` 丢弃未知/空引擎预设、通过 `clean_api_key` 清洗预设 `api_key` 并剥离 `shard` / `ple_gguf` / `ngram` 中的控制字符。
  - 双引擎参数种子复制（`seed_llama_from_strata` / `seed_strata_from_llama`）尊重 `no_api_key`，防止泄漏过期 `api_key`。
- **启停生命周期、脚本解析与调参同步 (`src/script/launch/*`, `src/script/process.rs`, `src/script/metrics.rs`, `src/script/comfy.rs`, `src/script/tune/*`)**：
  - `stop_llama_direct` 新增跨平台 `model_file_stem` 提取与 Windows 保留名日志路径转义；`cmd_port` 支持短参数 `-p`、等号与引号形式；`extract_var` 兼容 `.bat` 大小写不敏感；`update_port` 兼容 Shell `${PORT:-...}` 默认值语法；`absolutize_imported_script_paths` 兼容 `export` 与大小写变量。
  - `TuneParams` / `StrataTuneParams` 与模型库互转剥离敏感 `api_key`、严格隔离当前活动引擎槽位、同步视觉模式（`on`/`cpu`/`off` ↔ `""`/`cpu`/`off`）、不区分大小写匹配 `--set key=val`，并修复行尾裸开关替换、带引号布尔值移除、`--mmproj` 注释行注入与 `Hy4-Flash` 上下文标志写回。
  - `metrics.rs` 修复多序列 Prometheus 指标累加并跳过负值、拒绝 chunked 长度 `+` 号、任意计数器回落即判定重启重置统计、尊重注释/引号内的 `--no-api-key` 与预设提取。
  - `gguf.rs` 支持解析非 `u32` 数组类型的 `head_count_kv`；`comfy.rs` 裁剪工作流名首尾空白并剥离 `--reserve-vram`/`--preview-method` 引号。
- **模型中心下载、引擎更新与系统探针 (`src/model_hub.rs`, `src/engine.rs`, `src/update.rs`, `src/system/*`, `src/wrap.rs`)**：
  - `model_hub` 保留查询参数末尾斜杠、修复 ModelScope 文件预览 URL 与大小写不敏感分片匹配、修复视觉与次分片预选以及无 `.part` 文件时的 Range 重试触发。
  - GPU 解析器忽略 `NaN`/无穷大等非有限数值；引擎更新与自更新加固跨平台边界处理。
- **模型库分类、显存体检、对话窗口与 UI 面板 (`src/ui/helpers/*`, `src/ui/library/*`, `src/ui/panels/*`, `src/ui/settings/*`, `src/ui/tune/*`, `src/ui/logs.rs`, `src/main.rs`)**：
  - `classify_model` 通过 `rsplit(['\\', '/'])` 提取文件名，防止 Windows 目录名污染模型家族/视觉/代码/量化/规模标签；显存估算修复单文件重复计入自身分片与混合大小写 `-of-` 分片统计；体检补齐 `llama.cpp` 缺失分片检测、非有限显存保护、CPU-only 与已缓解显存告警过滤、自动修复保留端口。
  - Linux `zenity` 对话框移除 Zenity 4 已废弃参数并补全“全部文件”筛选；`Strata` 监控历史在无 `seq` 时保留最新事件；清理非活动 Strata 草稿伴随健康误报并正确解析 llama 相对路径。
- **回归测试与代码质量**：新增 40+ 项回归单元测试，全量通过 `cargo test --offline --locked` 与 `cargo clippy --offline --locked --all-targets -- -D warnings`（0 警告）。

### English

#### Added
- **Strata 0.2.30 Qwen4 main-engine support, parameter tuning & automatic fallback (`src/script/tune/strata_series.rs`, `src/script/launch/{direct,export}.rs`, `src/script/tune/{mod,strata_cfg}.rs`, `src/ui/tune/{model_strata,strata_config}.rs`, `src/ui/helpers/vram.rs`, `src/system/strata.rs`, `src/router.rs`, `lang/en.json`)**:
  - Added full support for Strata 0.2.30 Qwen4 main-engine routing (`STRATA_QWEN4_ON_MAIN`), host RAM reserve (`STRATA_RAM_KEEP_GIB`), and main-engine offload profiles (`Qwen4MainOffload`) across direct launch, script export, Strata JSON config round-trip, and Tune UI (including `q4-lite` hyphen alias normalization).
  - Upgraded engine discovery to prefer manifest versions and real entrypoints, with seamless fallback to `q4-lite` or `llama.cpp` across direct launch, script export, launch command formatting, and router preset switching when Strata is unavailable.
  - Added Qwen4 main-engine offload recommendations and clearing in `recommend_optimal_params`, and hardened RAM-table companion path detection (including Windows backslashes).

#### Fixed & Improved
- **Unified Router & Anthropic proxy hardening (`src/router.rs`, `src/router_anthropic.rs`)**:
  - Used cross-platform `rsplit(['\\', '/'])` stem extraction in `resolve_target_model` and honored `--no-api-key` and bearer precedence when resolving backend auth.
  - Hardened Anthropic translation: skipped empty/whitespace tool names (including `tool_choice` `"tool"`), compacted embedded `tool_result` images, filtered invalid `stop_sequences`, and improved streaming SSE tool-call & empty `finish_reason` handling.
- **Config persistence, Model Store & backup sanitization (`src/config.rs`, `src/model_store.rs`)**:
  - Dropped unknown/empty-engine presets on `import_backup`, sanitized preset `api_key` via `clean_api_key`, and stripped control characters from `shard` / `ple_gguf` / `ngram`.
  - Preserved `no_api_key` when seeding cross-engine profiles (`seed_llama_from_strata` / `seed_strata_from_llama`) so stale `api_key` values never leak.
- **Process lifecycle, script parsing & tune synchronization (`src/script/launch/*`, `src/script/process.rs`, `src/script/metrics.rs`, `src/script/comfy.rs`, `src/script/tune/*`)**:
  - Added cross-platform `model_file_stem` in `stop_llama_direct` and Windows reserved-stem escaping in `model_log_path`; improved `cmd_port` (`-p`, `=`, quoted), case-insensitive `.bat` `extract_var`, shell `${PORT:-...}` in `update_port`, and `export`/case handling in `absolutize_imported_script_paths`.
  - Stripped `api_key` in tune-to-model conversion, respected active engine compartments, synced vision modes (`on`/`cpu`/`off` ↔ `""`/`cpu`/`off`), matched Strata `--set key=val` case-insensitively, and fixed EOL bare flag replacement, quoted bool removal, commented `--mmproj` injection, and `Hy4-Flash` context flags.
  - Hardened `metrics.rs` (skip negative Prometheus counters, reject `+` in chunked lengths, reset stats on any counter/seconds drop, respect comments/quotes for `--no-api-key` and presets), `gguf.rs` (non-`u32` array `head_count_kv`), and `comfy.rs` (trim workflow names, strip quotes on reserve/preview args).
- **Model Hub, engine/self-update & system probes (`src/model_hub.rs`, `src/engine.rs`, `src/update.rs`, `src/system/*`, `src/wrap.rs`)**:
  - Fixed Hub URL trailing-slash query handling, ModelScope file-view URLs & case-insensitive shards, vision/secondary-shard preselection, and curl range-retry triggering without `.part` files; ignored non-finite values in GPU parsers.
- **Library classification, VRAM health checks, dialogs & UI panels (`src/ui/helpers/*`, `src/ui/library/*`, `src/ui/panels/*`, `src/ui/settings/*`, `src/ui/tune/*`, `src/ui/logs.rs`, `src/main.rs`)**:
  - Fixed `classify_model` to extract basenames across both `\` and `/` so Windows directory names never pollute model tags; prevented single-file self-shard double-counting and fixed mixed-case `-of-` shard checks; detected missing `llama.cpp` shards in health checks, guarded non-finite VRAM estimates, filtered mitigated/CPU-only warnings, and preserved ports on auto-fix.
  - Updated Linux `zenity` flags for Zenity 4 compatibility, retained latest events in `Strata` monitor history without `seq`, and skipped inactive Strata draft companions during script health checks.
- **Regression tests & lint**: Added 40+ unit tests; `cargo test --offline --locked` and `cargo clippy --offline --locked --all-targets -- -D warnings` pass with 0 warnings.

---

## [v1.5.0] - 2026-12-13

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **路由层资源耗尽与慢客户端防护 (`src/router.rs`)**：新增每客户端 permit 上限 64、全局请求体预算 128 MiB、chunk 数上限 65536、请求总读取时限 120 秒与分块流式解码；停止标志贯穿读取循环，30 秒写超时防挂死。
- **Unix 引擎更新备份恢复 (`src/engine.rs`)**：更新前先识别并恢复中断残留的 latest/备份目录，不再因先删除 `latest.old` / `_rot_latest` 而丢失唯一完整安装。
- **配置文件权限 (`src/config.rs`, `src/model_store.rs`, `src/script/launch/export.rs`)**：新增 `atomic_write_private`，敏感配置以 0600 模式创建写入，覆盖 GitHub/HF token、模型库与导出备份。
- **模型库损坏预设容错 (`src/model_store.rs`)**：presets 单项损坏/null/字符串不再连累整个模型库退化为空。
- **异步扫描结果防过期 (`src/ui/panels/model_form.rs`, `src/ui/tune/model_strata.rs`, `src/ui/library/mod.rs`, `src/ui/panels/bg_results.rs`)**：后台任务携带捕获时的模型路径，消费时校验，路径已变则丢弃，避免旧结果覆盖新模型。
- **UI 跨文件半提交回滚**：备份导入改两阶段提交（磁盘先落盘、失败回滚 config）；Strata JSON 快照式回滚用于体检修复与统一指向；保存失败同时失效缓存并提示，不再出现 config/models 不一致。
- **导出批处理注入防护 (`src/script/mod.rs`, `src/script/launch/export.rs`, `src/script/tune/strata_cfg.rs`)**：BAT 元数据剥离 CMD 元字符、启用 `DisableDelayedExpansion`、端口严格校验 u16；危险值直接拒绝写入。
- **运行中模型身份保护 (`src/ui/panels/model_form.rs`)**：模型运行中禁用端口/路径编辑与浏览按钮，保存路径也拦截变更，防止运行态与配置脱锚。
- **调参页自动保存可靠性 (`src/ui/tune/llama_script.rs`, `src/ui/tune/strata_script.rs`)**：写盘失败保留脏状态并 2 秒后重试，API Key 非法不再标记为已保存。

### English

#### Fixed & Improved
- **Router resource exhaustion & slow-client protection (`src/router.rs`)**: added a 64-client permit cap, 128 MiB global body budget, 65,536-chunk limit, 120 s request deadline, streaming chunked decoding, stop-flag propagation, and a 30 s write timeout.
- **Unix engine update recovery (`src/engine.rs`)**: validate and recover interrupted latest/backup directories before cleanup instead of deleting the only complete install (`latest.old` / `_rot_latest`).
- **Private config permissions (`src/config.rs`, `src/model_store.rs`, `src/script/launch/export.rs`)**: introduced `atomic_write_private` so token-bearing config, model store, and backups are created with mode 0600.
- **Damaged preset tolerance (`src/model_store.rs`)**: malformed/null/string preset entries no longer wipe the whole model library.
- **Stale async scan results (`src/ui/panels/model_form.rs`, `src/ui/tune/model_strata.rs`, `src/ui/library/mod.rs`, `src/ui/panels/bg_results.rs`)**: background results carry the captured model path and are discarded when the path no longer matches.
- **Cross-file UI rollback**: two-phase backup import (disk first, config rollback on failure) and snapshot-based Strata JSON rollback for auto-fix/unify actions; caches are invalidated on failure.
- **Batch export injection hardening (`src/script/mod.rs`, `src/script/launch/export.rs`, `src/script/tune/strata_cfg.rs`)**: sanitized CMD metacharacters, `DisableDelayedExpansion`, strict u16 port validation, and rejection of dangerous metadata values.
- **Running-model identity lock (`src/ui/panels/model_form.rs`)**: port/path fields and browse are disabled while running, with a save-time guard.
- **Reliable tune autosave (`src/ui/tune/llama_script.rs`, `src/ui/tune/strata_script.rs`)**: failed writes remain dirty and retry after 2 s; invalid API keys no longer count as saved.

---

## [v1.4.9] - 2026-12-12

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **统一模型路由与 Anthropic 协议转发加固 (`src/router.rs`, `src/router_anthropic.rs`)**：
  - `RouterHandle::reconcile` 在绑定 TCP 端口前严格校验 `1..=65535`，避免端口为 `0` 时随机绑定临时端口或返回不明确错误；`parse_http_request_head` 拒绝不含 `:` 的畸形非空请求头行；`read_full_http_request` 仅在非 chunked 请求下对 `Content-Length` 强制校验 `MAX_BODY_BYTES`；`handle_client` 在 `anthropic_to_openai_request` 转换失败返回 `400` 时同步记入路由调用日志。
  - `openai_to_anthropic_response` 改用 `strip_prefix("chatcmpl-")` 替代 `trim_start_matches("chatcmpl-")` 防止误裁 ID 字符；`proxy_anthropic_non_stream` 改用 `MAX_ANTH_NON_STREAM_BYTES + 1` 检测并显式报错拒绝超限上游响应而非静默截断；`proxy_anthropic_stream` 新增带 `EINTR` 重试的有界行读取 `read_line_capped`（状态行/响应头 64 KiB、SSE 行 4 MiB）替换无界 `read_line`/`read_until`。
- **设置页持久化回滚与忙态防重入 (`src/ui/settings/{engines,network,about}.rs`)**：
  - `engines.rs` 为 `comfy_pure`、`output_path`、引擎路径清除、`strata_clear`、`commit_strata_key` 与 `switch_llama_ver` 全部补齐 `save_config()` 失败回滚（并将缓存/环境变量/API Key 副作用延后至落盘成功之后），`delete_llama_ver` 在 `bg_ui_busy` 期间给出明确提示。
  - `network.rs` 将 `run_proxy_test` 门控在 `proxy_saved_ok` 之后避免覆盖保存失败提示；`about.rs` 在 `env_busy` 期间禁用「检测本机环境」按钮。
- **详情页交互、A/B 测速探针与侧边栏快捷键 (`src/ui/panels/{actions,model_detail,sidebar}.rs`)**：
  - `quick_chat_drawer` 修复单行输入框按 Enter 发送条件（`r.lost_focus() || r.has_focus()`），并在 `chat_busy` 期间禁用「清空对话」防止历史竞态。
  - `model_detail.rs` 移除 `run_auto_ab` 就绪探针中错误的 `"127.0.0.1:8090"` 回退端口，并为 `save_live_bench` 补齐 `save_models()` 失败回滚。
  - `sidebar.rs` 记录 `search_consumed_esc`，确保在侧边栏搜索框内按 `Esc` 仅清空搜索词而不同时退出多选模式。
- **模型库端口保留、下载防竞态与写盘回滚 (`src/ui/library/{tools,hub,mod}.rs`)**：
  - `tools.rs` 与 `mod.rs` 将空的 `router_port` 统一按默认 `"8000"` 计入端口保留集；`tools.rs` `do_batch_remove` 及 `mod.rs` `do_rescan_vision` / `do_prune_missing` 全部补齐 `prev_models` 失败回滚，且 `do_prune_missing` 与「一键清除缺失」按钮受 `engine_action_busy() || tune_busy` 门控；`hub.rs` 在 `hub_fetching` 期间禁用「开始下载并入库」防止基于过期文件列表发起下载。
- **后台缓存防 panic 卡死、跨 DPI 排版、语言包去重、对话框路径与显存精度 (`src/ui/helpers/{cache,dialogs,vram}.rs`, `src/theme.rs`, `src/i18n/mod.rs`)**：
  - `cache.rs` 新增 RAII `InFlightGuard` 覆盖全部 9 个异步后台探测线程，线程即使发生 panic 也能自动清理 `IN_FLIGHT` 避免永久卡死不刷新。
  - `theme.rs` 将 `pixels_per_point` 纳入 `galley_key` 哈希，避免窗口跨不同缩放比例显示器移动时复用旧 DPI 排版；`i18n/mod.rs` 对规范化后相同的语言代码（如 `en_US.json` 与 `en-us.json`）在 `options` 中去重；`dialogs.rs` 跨平台对话框输出改用 `trim_end_matches(['\r', '\n'])` 保留含首尾空格的真实路径；`vram.rs` `apply_moe_cpu_offload_weight` 改用 `.round() as u64` 与 `apply_ngl_gpu_weight` 对齐。

### English

#### Fixed & Improved
- **Unified Router & Anthropic proxy hardening (`src/router.rs`, `src/router_anthropic.rs`)**:
  - Validated `1..=65535` port range in `RouterHandle::reconcile` before `TcpListener::bind`, rejected colonless non-empty headers in `parse_http_request_head`, enforced `MAX_BODY_BYTES` on `Content-Length` only when `!head.is_chunked`, and logged `400 Bad Request` via `push_router_log` when `anthropic_to_openai_request` fails.
  - Replaced `trim_start_matches("chatcmpl-")` with `strip_prefix("chatcmpl-")` in `openai_to_anthropic_response`, returned an explicit error instead of silently truncating oversized non-stream upstream responses (>32 MiB) in `proxy_anthropic_non_stream`, and replaced unbounded `read_line`/`read_until` in `proxy_anthropic_stream` with bounded `EINTR`-retrying `read_line_capped` (64 KiB headers, 4 MiB SSE lines).
- **Settings save-failure rollbacks & busy gating (`src/ui/settings/{engines,network,about}.rs`)**:
  - Added `save_config()` rollback and deferred cache/env/API-key side effects across `comfy_pure`, `output_path`, engine path clear actions, `strata_clear`, `commit_strata_key`, and `switch_llama_ver`, plus a busy toast when `delete_llama_ver` collides with `bg_ui_busy`.
  - Gated `run_proxy_test` on `proxy_saved_ok` in `network.rs` and disabled the environment probe button while `env_busy` is active in `about.rs`.
- **Detail interactions, A/B bench probe & sidebar Escape handling (`src/ui/panels/{actions,model_detail,sidebar}.rs`)**:
  - Fixed Enter-to-send in `quick_chat_drawer` (`r.lost_focus() || r.has_focus()`) and disabled clearing chat history while `chat_busy`; removed the erroneous `"127.0.0.1:8090"` fallback in `run_auto_ab` and added `save_models()` rollback in `save_live_bench`; prevented `Escape` inside `sidebar_search` from also exiting `sidebar_multi_mode`.
- **Library port reservation, hub fetch guard & save rollbacks (`src/ui/library/{tools,hub,mod}.rs`)**:
  - Resolved empty `router_port` to `"8000"` in reserved/used port sets (`tools.rs`, `mod.rs`), added `prev_models` rollback on `save_models()` failure in `do_batch_remove`, `do_rescan_vision`, and `do_prune_missing`, gated `do_prune_missing` on `engine_action_busy() || tune_busy`, and disabled Hub download start while `hub_fetching` is active.
- **Panic-safe async cache, DPI-aware galley keys, i18n dedup, dialog paths & VRAM rounding (`src/ui/helpers/{cache,dialogs,vram}.rs`, `src/theme.rs`, `src/i18n/mod.rs`)**:
  - Added an RAII `InFlightGuard` across all 9 background probe threads in `cache.rs` so panics never leave keys permanently stuck in `IN_FLIGHT`.
  - Included `pixels_per_point` in `theme::galley_key`, deduplicated normalized language codes (e.g. `en_US.json` + `en-us.json`) in `i18n::reload_packs_from`, switched dialog output parsing in `dialogs.rs` to `trim_end_matches(['\r', '\n'])` to preserve paths with leading/trailing spaces, and used `.round() as u64` in `apply_moe_cpu_offload_weight`.

---

## [v1.4.8] - 2026-12-12

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **日志轮询、端口密钥清理与双引擎对比状态同步 (`src/main.rs`)**：
  - `refresh_selected_log_inner` 在日志未变化时跳过冗余的 `read_log_tail` 与误触发的 `log_gen` 递增。
  - `refresh_state` 在直启模型于默认或配置端口外部退出且无其它活跃实例共用该端口时，自动清理端口 API Key。
  - `start_bench` 停止脚本时同步将其从 `was_running` 与 `launching` 中移除，避免误报异常退出。
- **Prometheus 指标、HTTP 响应解析与日志速度提取 (`src/script/metrics.rs`)**：
  - Prometheus 多序列 token 计数器改用 `saturating_add` 累加汇总，不再互相覆盖。
  - `http_get_auth_status` 与 `quick_chat_messages_test` 在存在 `Transfer-Encoding: chunked` 时忽略 `Content-Length`；HTTP 状态码校验改为解析首行 `split_whitespace().nth(1) != Some("200")`。
  - `log_tail_reason` 通过 `.take(16 * 1024)` 限制读取上限；`extract_speed` 支持从同一行同时提取预填与解码速度。
- **进程端口识别、文件移动防覆盖与编码前置校验 (`src/script/process.rs`, `src/script/mod.rs`)**：
  - `cmd_port` 要求 `--port` / `-p` / `--port=` 后跟非空纯 ASCII 数字；`run_state` 的 `!s.model_files.is_empty()` 分支补齐 `proc_matches_kind` 校验。
  - `move_script_kind_in` 在冲突重命名循环后补齐 `if dst.exists()` 校验并返回 `AlreadyExists`；`fix_script_paths` 在生成 `.bak` 备份前先校验 `ensure_utf8_script`。
- **启停参数规范化与端口密钥保护 (`src/script/launch/{script_run,direct,stop}.rs`)**：
  - `start_script_keeping` 在停止旧脚本后的成功分支保留 `lan_note` 提示；直启构造器统一 `.trim()` 模型路径；`stop_llama_direct` 仅在 `killed || !foreign_on_port` 时清理端口 API Key。
- **调参解析、Strata 端口校验与系统探针加固 (`src/script/tune/{mod,strata_cfg}.rs`, `src/system/{mod,env,strata}.rs`)**：
  - `TuneParams::from_content_in` 的 KV 量化标志列表补入 `--cache-type-v`；`set_strata_config_port` 严格校验 `1..=65535`；`convert_script_to_strata_config` 与 `import_strata_json_config` 统一通过 `load_strata_port_from_config` 读取端口，并在冲突循环后校验 `dst.exists()`。
  - 新增 `run_strata_cmd_checked` / `run_stdout_checked` / `run_stdout_timeout_checked`，在 `detect_amd_hip_version` 与 `collect_families_from_exe` 中拒绝非零退出输出并校验架构 token 字符；`find_strata_bin_uncached` 支持直接可执行文件路径；`strata_components_dir_with_hint` 裁剪环境变量空白。
- **UI 路由同步、缓存失效、持久化回滚与交互细节 (`src/ui/panels/*`, `src/ui/tune/*`, `src/ui/library/*`, `src/ui/logs.rs`, `src/ui/settings/basic.rs`)**：
  - 在 `PickedBackupImport`、`commit_edit`、`model_form`、`model_llama`、`model_strata`、`llama_script` 与 `strata_script` 全部保存/同步成功路径补齐 `sync_router()`，并同步失效 `gguf_meta_cache`、`matched_strata_cfg_cache`、`file_exists_cache` 及侧栏选中/锚点路径；`switch_to` 停止活动模型时写入 `stopped_keys` 防止误报「意外退出」。
  - `model_form::manual_save` 在端口留空且未改动时不再把默认端口硬编码写回 `entry.port`；`script_detail` 在 `action_busy` 期间锁定分类切换；`parse_first_f32` 限制小数点个数并过滤非有限浮点；`strata_config` 为 API Key 输入框启用 `.password(true)` 掩码并改用 `port_listening_fresh`。
  - 模型库卡片收藏/加视觉与目录移除补齐写盘失败回滚，且卡片操作按钮改用 `engine_action_busy()` 统一门控；`extract_size_tag` 限制数值段为纯数字/小数点防止 `1E2B` 误匹配；`usage_tab` 消除端口监听 TOCTOU 分叉；设置页语言包缺失回落中文时自动持久化，路径修复仅在全部成功时清空问题列表并在部分失败时重扫。

### English

#### Fixed & Improved
- **Log polling, port API key cleanup & A/B bench state sync (`src/main.rs`)**:
  - Skipped redundant `read_log_tail` reads and spurious `log_gen` bumps in `refresh_selected_log_inner`.
  - Cleared port API keys in `refresh_state` when a direct-launched model exits externally on its default/configured port and no other active instance shares that port; removed scripts stopped by `start_bench` from `was_running` and `launching`.
- **Prometheus metrics, HTTP framing & log speed extraction (`src/script/metrics.rs`)**:
  - Summed multi-series Prometheus token counters via `saturating_add`; ignored `Content-Length` when `Transfer-Encoding: chunked` is present in `http_get_auth_status` and `quick_chat_messages_test`; checked HTTP status via `split_whitespace().nth(1) != Some("200")`.
  - Bounded `log_tail_reason` reads with `.take(16 * 1024)` and allowed `extract_speed` to parse both prompt and decode speeds on the same line.
- **Process port matching, file-move collision guard & UTF-8 pre-check (`src/script/process.rs`, `src/script/mod.rs`)**:
  - Required non-empty ASCII digits for `--port`/`-p`/`--port=` in `cmd_port` and enforced `proc_matches_kind` in `run_state`'s `!s.model_files.is_empty()` branch.
  - Added `if dst.exists()` guard after the collision loop in `move_script_kind_in` and validated `ensure_utf8_script` before writing `.bak` files in `fix_script_paths`.
- **Launch/stop normalization & port key guard (`src/script/launch/{script_run,direct,stop}.rs`)**:
  - Preserved `lan_note` in the `!stopped.is_empty()` branch of `start_script_keeping`, consistently trimmed model paths in direct launchers, and cleared port API keys in `stop_llama_direct` only when `killed || !foreign_on_port`.
- **Tune parsing, Strata port validation & system probe hardening (`src/script/tune/{mod,strata_cfg}.rs`, `src/system/{mod,env,strata}.rs`)**:
  - Added `--cache-type-v` to `TuneParams::from_content_in`'s KV flag list, validated `1..=65535` in `set_strata_config_port`, unified port reading via `load_strata_port_from_config`, and guarded `dst.exists()` after the collision loop in `import_strata_json_config`.
  - Added checked command helpers (`run_strata_cmd_checked`, `run_stdout_checked`, `run_stdout_timeout_checked`) to reject non-zero exit output in `detect_amd_hip_version` and `collect_families_from_exe` (with arch token char validation); supported direct executable paths in `find_strata_bin_uncached` and trimmed `STRATA_COMPONENTS_DIR`.
- **UI router sync, cache invalidation, save-failure rollbacks & polish (`src/ui/panels/*`, `src/ui/tune/*`, `src/ui/library/*`, `src/ui/logs.rs`, `src/ui/settings/basic.rs`)**:
  - Added `sync_router()` across `PickedBackupImport`, `commit_edit`, `model_form`, `model_llama`, `model_strata`, `llama_script`, and `strata_script`, invalidated `gguf_meta_cache`, `matched_strata_cfg_cache`, and `file_exists_cache`, updated sidebar selection/anchor on script move, and tracked `stopped_keys` in `switch_to` to prevent false unexpected-exit toasts.
  - Prevented `manual_save` from hardcoding default ports when unchanged, gated script kind changes on `action_busy`, rejected multi-dot/non-finite floats in `parse_first_f32`, masked Strata API keys with `.password(true)`, and switched auto-tune port checks to `port_listening_fresh`.
  - Added save-failure rollbacks for pin, add-vision, and model-dir removal, unified card busy gating onto `engine_action_busy()`, restricted `extract_size_tag` numeric segments to digits/dots, removed TOCTOU port check in `usage_tab`, persisted fallback `lang = "zh"` when an external language pack is removed, and retained/rescanned remaining path issues on partial `do_fix` failures.

---

## [v1.4.7] - 2026-12-12

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **配置持久化、自更新回滚、模型库容错与系统工具路径 (`src/config.rs`, `src/update.rs`, `src/wrap.rs`, `src/model_store.rs`, `src/proc.rs`)**：
  - `atomic_write` 在创建、写入或刷盘失败时自动清理残留 `.tmp` 临时文件；`import_backup` 改用 `read_to_string_retry` 提升 Windows 文件占用重试韧性。
  - `build_unix_update_script` 裸二进制分支改用 `if cp ... && mv ...` 保证 `.old` 备份成功后才覆写主程序；`wrap::run_wrapped` 扩展 PolyStrata 判定覆盖 `serve.server` 与 `--engine=strata`。
  - `EngineBench` / `EngineProfile` 新增 `f64_or_zero` 与 `bench_or_none` 容错反序列化，防止异常/空基准字段导致整个 `models.json` 解析失败；`proc::sys_tool` 裁剪 `SystemRoot` 末尾斜杠。
- **路由状态码跨包读取、模型中心路径防护与引擎安装脚本加固 (`src/router.rs`, `src/model_hub.rs`, `src/engine.rs`)**：
  - `router::proxy_to_backend` 在首个 TCP 读包较短时跨多次读取累计至多 64 字节（或直至换行）再解析上游 HTTP 状态码。
  - `model_hub` 的 HF/ModelScope 文件树解析拒绝含 `..` / `.` 路径段；`scan_part_files` 改用 `entry.file_type()` 跳过符号链接。
  - `engine.rs` 的 Windows PowerShell 脚本路径操作切换为 `-LiteralPath`（避免安装目录含 `[`/`]` 通配符失效）；Unix 心跳子进程在算术展开前校验 `$got` 为纯数字。
- **启动/导出脚本安全、ComfyUI 解析与防僵尸进程 (`src/script/launch/direct.rs`, `src/script/launch/export.rs`, `src/script/comfy.rs`, `src/script/tune/strata_cfg.rs`)**：
  - `start_llama_direct_inner` 在日志文件句柄克隆失败时显式将 `stdout` 重定向至 `Stdio::null()`；`export_model_to_script_with_strata_entry` 导出前剔除参数中的 `\r`/`\n`。
  - `ComfyParams::from_args` 解析 `--reserve-vram` / `--preview-method` 前校验下一个 token 非开关；`open_folder` / `reveal_file` / `open_with_default_app` 统一经由 `proc::spawn_and_reap` 消除僵尸进程。
  - `import_strata_json_config` 加固生成脚本文件名清洗（剔除控制字符、首尾点及 Windows 保留设备名 `CON`/`NUL`/`COM1-9`/`LPT1-9`）。
- **网络/代理诊断、内存计算与界面缓存一致性 (`src/system/update_net.rs`, `src/system/proc_gpu.rs`, `src/ui/helpers/mod.rs`, `src/ui/helpers/cache.rs`)**：
  - Windows `test_proxy` 捕获 PowerShell 异常中的 HTTP 状态码（`100..500 && != 407` 均视为代理可达，对齐 Unix `curl`）；`open_firewall` 校验端口范围仅含数字、`-` 与 `,`。
  - `parse_macos_vm_stat` 全程改用饱和运算防止大内存加法溢出；Windows 接入卡片 `curl.exe` 命令剔除换行并转义 `%` → `%%`；`open_in_browser` 校验 URL 不含控制字符并在 Windows 侧改用 `spawn_and_reap`。
  - `invalidate_file_exists_cache` 同步清理 `path_exists_cache` 与 `file_size_cache`，刷新或删除文件后立即生效。
- **模型库扫描、体检、批量重排端口与 Strata 监控内存治理 (`src/ui/library/scanner.rs`, `src/ui/library/health.rs`, `src/ui/library/tools.rs`, `src/ui/panels/strata_monitor.rs`)**：
  - `walk_model_dir` 与 `walk_ollama_manifests` 改用 `entry.file_type()` 跳过符号链接，防止目录循环或越界遍历；`rescan_model_companions` 直接以 `Path::is_file()` 校验伴随文件，避免命中 4 秒 TTL 过期缓存。
  - `health::file_size_on_disk` 仅统计常规文件大小（排除目录 inode 大小）；`auto_fix_model_issue` 与 `do_batch_repack_ports` 在端口探寻达 `65535` 时额外校验未被占用，防止端口耗尽误覆写冲突端口。
  - `StrataStreamHandle::ensure_running` 在 `unsupported_keys` 超过 64 条时自动回收已过期的冷却记录。

### English

#### Fixed & Improved
- **Config persistence, self-update rollback, Model Store resilience & system tool paths (`src/config.rs`, `src/update.rs`, `src/wrap.rs`, `src/model_store.rs`, `src/proc.rs`)**:
  - Cleaned up orphaned `.tmp` files on `atomic_write` errors and switched `import_backup` to `read_to_string_retry` for Windows sharing-violation resilience.
  - Changed Unix bare-binary self-update to `if cp ... && mv ...` so the binary is never overwritten without a verified `.old` backup; extended PolyStrata detection in `wrap::run_wrapped` to match `serve.server` and `--engine=strata`.
  - Added tolerant `f64_or_zero` and `bench_or_none` deserializers on `EngineBench` / `EngineProfile` so malformed bench fields never break `models.json`; trimmed trailing slashes from `SystemRoot` in `proc::sys_tool`.
- **Router status-line buffering, Model Hub path guards & engine updater hardening (`src/router.rs`, `src/model_hub.rs`, `src/engine.rs`)**:
  - Accumulated up to 64 bytes (or until `\n`) across initial TCP reads in `proxy_to_backend` before parsing upstream HTTP status codes.
  - Rejected `..`/`.` path segments in HF/ModelScope repo trees and skipped symlinks via `entry.file_type()` in `scan_part_files`.
  - Switched Windows PowerShell updater path cmdlets to `-LiteralPath` and validated numeric `$got` before arithmetic expansion in Unix heartbeat subshells.
- **Launch/export script safety, ComfyUI arg parsing & zombie-process prevention (`src/script/launch/direct.rs`, `src/script/launch/export.rs`, `src/script/comfy.rs`, `src/script/tune/strata_cfg.rs`)**:
  - Redirected `stdout` to `Stdio::null()` if log handle cloning fails in `start_llama_direct_inner`; stripped `\r`/`\n` from exported script arguments.
  - Guarded `--reserve-vram` and `--preview-method` value consumption with `!is_flag(v)` in `ComfyParams::from_args`; routed `open_folder` / `reveal_file` / `open_with_default_app` through `proc::spawn_and_reap`.
  - Hardened filename sanitization in `import_strata_json_config` against control chars, leading/trailing dots, and Windows reserved device names.
- **Proxy/firewall checks, macOS memory arithmetic & UI cache invalidation (`src/system/update_net.rs`, `src/system/proc_gpu.rs`, `src/ui/helpers/mod.rs`, `src/ui/helpers/cache.rs`)**:
  - Inspected HTTP response status codes inside PowerShell `catch` in Windows `test_proxy` (treating `100..500 && != 407` as reachable, matching Unix `curl`); validated `port_range` before passing to `netsh`.
  - Used saturating arithmetic in `parse_macos_vm_stat`; sanitized newlines and escaped `%` -> `%%` in Windows `curl.exe` client snippets; validated URLs and used `spawn_and_reap` in `open_in_browser`.
  - Extended `invalidate_file_exists_cache` to also clear `path_exists_cache` and `file_size_cache`.
- **Library scanning, health checks, batch port repacking & Strata monitor cleanup (`src/ui/library/scanner.rs`, `src/ui/library/health.rs`, `src/ui/library/tools.rs`, `src/ui/panels/strata_monitor.rs`)**:
  - Skipped symlinks via `entry.file_type()` in `walk_model_dir` and `walk_ollama_manifests`; checked `Path::is_file()` directly in `rescan_model_companions` to avoid stale 4s TTL hits.
  - Filtered `file_size_on_disk` to regular files only; guarded `u16::MAX` port exhaustion in both `auto_fix_model_issue` and `do_batch_repack_ports`.
  - Pruned expired cooldown entries from `StrataStreamHandle::unsupported_keys` when size exceeds 64.

---

## [v1.4.6] - 2026-12-12

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **HTTP 协议解析、流式转发与下载稳定性 (`src/router.rs`, `src/router_anthropic.rs`, `src/model_hub.rs`)**：
  - `ChunkedReader::read_line_crlf` 限制单行 chunk 大小/trailer 长度不超过 1024 字节，防止恶意或畸形上游无限占用缓冲。
  - `backend_http_ready` 抽取 `http_status_ready` 仅校验 HTTP 状态首行（`200`/`401`/`403`）并改用带 `EINTR` 重试的 `read_stream_retry`。
  - `proxy_anthropic_non_stream` 在收到非法 chunked 响应体时明确返回错误，不再透传损坏内容；`proxy_anthropic_stream` 为状态行与响应头补齐 `EINTR` 重试、错误传播与 64 KiB 头部上限。
  - `model_hub::download_file_resumable` 的 `stderr` 排空线程补齐 `ErrorKind::Interrupted` (`EINTR`) 重试。
- **遥测解析、进程识别与直启/脚本启动参数归一化 (`src/script/metrics.rs`, `src/script/process.rs`, `src/script/launch/direct.rs`, `src/script/launch/script_run.rs`)**：
  - `quick_chat_bench_stream` 增加 `EINTR` 重试、仅校验状态首行 `200`、传播头部读错并限制 64 KiB 响应头上限；`stream_strata_telemetry` 在正常读取分支同步强制 `MAX_SSE_LINE_BYTES` 上限。
  - `process::run_state` 将大小写敏感的 `cmd.contains("strata")` 替换为 `proc_matches_kind(..., ScriptKind::Strata)`。
  - `start_llama_direct_inner`、`start_strata_direct_inner` 与 `start_script_keeping` 统一裁剪引擎路径与端口首尾空白，并复用校验后的 `want_port` 登记端口覆盖与 API Key。
- **Linux 显存汇总、脚本续行/引号解析、引擎标签识别与代理测试 (`src/script/tune/gguf.rs`, `src/script/tune/mod.rs`, `src/engine.rs`, `src/system/update_net.rs`, `src/script/tests/core_tests.rs`)**：
  - Linux DRM `vram_mb` 改为汇总 `card0..8` 全部独立显卡显存（与 `nvidia-smi` / `read_vram` 保持一致）；`auto_tune_model` 裁剪并拒绝空的二进制/模型路径。
  - `StrataTuneParams::from_content` 补齐 `^` / `\` 跨行续行合并；`remove_set_key_non_comment` 支持带引号的 `--set "KEY=VAL"` / `"--set" "KEY=VAL"` 写法并新增回归单测。
  - `engine::llama_tag_of` 为 `'b'` 前缀补充词边界检查（避免 `sub1`/`lib2` 误匹配），并添加单元测试；`has_strata_cmd` 裁剪路径首尾空白；`update_net::test_proxy` 按行匹配 `OK:` 避免非致命 stderr 警告干扰结果。
- **UI 持久化失败回滚、图表与交互边界修复 (`src/ui/panels/*`, `src/ui/tune/mod.rs`, `src/ui/settings/*`, `src/ui/library/hub.rs`, `src/ui/logs.rs`)**：
  - 为模型分片/PLE 选配、星标收藏、显存一键优化、自定义预设增删、路由常驻模型、基础设置开关与模型中心下载目录统一补齐 `save_models()` / `save_config()` 失败时的内存状态回滚（且仅在落盘成功后触发路由清理）。
  - `TelemetryHistory::draw_card` 修复纯 CPU 机器误绘 y=0 显存平线；`sidebar_actions::commit_edit` 对模型同名提交静默结束不再误报重名错误；`model_detail` 自动双引擎对比就绪探针改为仅解析状态首行并重试 `EINTR`；`logs::extract_strata_crash_info` 从 `EngineDied:` 位置向后搜索 `(see `，避免前置文本干扰内层日志路径提取。

### English

#### Fixed & Improved
- **HTTP framing, streaming proxy & download resilience (`src/router.rs`, `src/router_anthropic.rs`, `src/model_hub.rs`)**:
  - Capped `ChunkedReader::read_line_crlf` lines at 1024 bytes; restricted `backend_http_ready` (`http_status_ready`) to the HTTP status line (`200`/`401`/`403`) with `EINTR`-retrying reads.
  - Made `proxy_anthropic_non_stream` return an error on malformed chunked bodies; added `EINTR` retry, error propagation, and a 64 KiB header cap in `proxy_anthropic_stream`; added `EINTR` retry to the `stderr` drainer thread in `download_file_resumable`.
- **Telemetry, process detection & launch input normalization (`src/script/metrics.rs`, `src/script/process.rs`, `src/script/launch/direct.rs`, `src/script/launch/script_run.rs`)**:
  - Added `EINTR` retry, strict status-line `200` parsing, header error propagation, and 64 KiB header cap to `quick_chat_bench_stream`; enforced `MAX_SSE_LINE_BYTES` on normal reads in `stream_strata_telemetry`.
  - Replaced case-sensitive `cmd.contains("strata")` in `run_state` with `proc_matches_kind(..., ScriptKind::Strata)`, trimmed binary paths in direct launchers, and reused trimmed `want_port` in `start_script_keeping`.
- **Linux VRAM aggregation, script continuation/quoting, engine tags & proxy check (`src/script/tune/gguf.rs`, `src/script/tune/mod.rs`, `src/engine.rs`, `src/system/update_net.rs`, `src/script/tests/core_tests.rs`)**:
  - Summed Linux DRM `card0..8` VRAM in `vram_mb` and trimmed/validated paths in `auto_tune_model`.
  - Merged `^`/`\` continuations in `StrataTuneParams::from_content`, supported quoted `--set "KEY=VAL"` / `"--set" "KEY=VAL"` in `remove_set_key_non_comment`, enforced word boundaries in `llama_tag_of`, trimmed `has_strata_cmd`, and matched `OK:` per-line in `test_proxy` (with regression unit tests).
- **UI save-failure rollbacks, chart & log parsing (`src/ui/panels/*`, `src/ui/tune/mod.rs`, `src/ui/settings/*`, `src/ui/library/hub.rs`, `src/ui/logs.rs`)**:
  - Added full in-memory rollbacks on `save_models()` / `save_config()` failure across shard/PLE pickers, pinning, quick VRAM tweaks, custom presets, router resident models, basic settings, and Model Hub download directory.
  - Fixed flat VRAM line on CPU-only hosts in `TelemetryHistory::draw_card`, no-op rename false error in `sidebar_actions::commit_edit`, HTTP readiness status-line parsing + `EINTR` retry in auto A/B bench, and relative `(see ` search in `extract_strata_crash_info`.

---

## [v1.4.5] - 2026-12-12

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **统一模型路由代理与常驻模型状态一致性 (`src/router.rs`, `src/router_anthropic.rs`, `src/main.rs`, `src/ui/panels/*`, `src/ui/settings/network.rs`, `src/ui/library/mod.rs`)**：
  - 拆分 `RouterHandle::clear_active()`（保留常驻模型预设映射）、`clear_resident(model_name)` 与 `clear_all()`（清空当前活动与全部常驻状态），修复普通对话模型切换或停止时误清空常驻模型 `@preset` 追踪、以及一键停止/托盘停止/脚本切换/双引擎对比（`start_bench`）/改名/取消勾选常驻/移除模型时残留过期路由映射的问题。
  - 在 `prune_dead_active` 与 `ensure_backend_ready` 中补充 `script::launch_pid_alive` 探活校验，防止已退出后端被误判存活；限制 Chunked 请求体与 Anthropic 上游错误响应读取上限（64 KiB），并在 `ChunkedReader` 中严格校验 CRLF 边界。
  - 在 `poll_tune_result` 自动调优落盘后主动调用 `sync_router()`，使统一路由立即同步最新调优参数。
- **进程生命周期、`--wrap`、遥测解析与 ComfyUI 参数注入 (`src/script/process.rs`, `src/wrap.rs`, `src/script/metrics.rs`, `src/script/comfy.rs`)**：
  - `launch_pid_still_ours` 补齐 `pid_alive` 校验；`kill_pid_tree` 内主动调用 `invalidate_launch_pid_cache` 避免僵尸/已回收 PID 缓存残留。
  - 为 `wrap.rs` 的 `pump` 与 `metrics.rs` 补齐 `EINTR` 重试循环；`chunked_body_complete` 统一委托 `router::decode_chunked_bytes` 消除协议判定分叉。
  - 修复 `comfy.rs` `inject_extra_args` 对带引号 `strata"` / `strata'` 命令行的识别遗漏。
- **脚本解析、双引擎配置同步与模型中心路径归一化 (`src/script/mod.rs`, `src/model_hub.rs`, `src/ui/panels/model_form.rs`)**：
  - `abs_paths` 收紧 Windows 盘符判定为 `is_ascii_alphabetic()`；`read_meta` 委托 `parse_meta`（跳过非注释行并兼容大小写 `rem\t`）；`update_port` 支持不区分大小写匹配 `set PORT=`；`find_exec_dir` 改为 `.is_file()` 避免将同名目录误当可执行文件。
  - 归一化 HuggingFace / ModelScope 仓库文件树路径前导 `/`。
  - 在 `model_form.rs` 全部参数保存路径（`sync_from_json`、自定义预设与手动/自动保存）同步调用 `entry.sync_active_profile()`，防止 `llama_profile` / `strata_profile` 与主参数漂移。
- **回归测试 (`src/router.rs`, `src/script/metrics.rs`, `src/script/tests/core_tests.rs`)**：
  - 新增 `test_chunked_reader_rejects_bad_or_truncated_crlf`、`test_router_clear_active_resident_and_all`、`test_chunked_body_complete_variants` 与 `test_read_meta_update_port_find_exec_dir_and_abs_paths_edge_cases`。

### English

#### Fixed & Improved
- **Unified Router & resident-model state consistency (`src/router.rs`, `src/router_anthropic.rs`, `src/main.rs`, `src/ui/panels/*`, `src/ui/settings/network.rs`, `src/ui/library/mod.rs`)**:
  - Separated `RouterHandle::clear_active()` (preserving resident `@preset` tracking), `clear_resident(model_name)`, and `clear_all()` (clearing both active and resident state), preventing stale router state across stop-all, tray stop, script switch, dual-engine bench (`start_bench`), model rename, resident uncheck, and model purge.
  - Added `script::launch_pid_alive` checks to `prune_dead_active` and `ensure_backend_ready`, bounded chunked request buffers and Anthropic upstream error body reads (64 KiB), and enforced strict CRLF validation in `ChunkedReader`.
  - Called `sync_router()` after `poll_tune_result` saves updated model parameters so the router reflects tuned settings immediately.
- **Process lifecycle, `--wrap`, metrics & ComfyUI injection (`src/script/process.rs`, `src/wrap.rs`, `src/script/metrics.rs`, `src/script/comfy.rs`)**:
  - Added `pid_alive` validation in `launch_pid_still_ours` and invalidated `launch_pid` cache inside `kill_pid_tree`.
  - Added `EINTR` retry loops in `wrap.rs` `pump` and `metrics.rs`, and unified `chunked_body_complete` onto `router::decode_chunked_bytes`.
  - Fixed quoted `strata"` / `strata'` detection in `comfy.rs` `inject_extra_args`.
- **Script parsing, dual-engine profile sync & Model Hub paths (`src/script/mod.rs`, `src/model_hub.rs`, `src/ui/panels/model_form.rs`)**:
  - Restricted Windows drive letters in `abs_paths` to `is_ascii_alphabetic()`, delegated `read_meta` to `parse_meta`, made `update_port` match `set PORT=` case-insensitively, and tightened `find_exec_dir` to `.is_file()`.
  - Normalized leading `/` in HuggingFace and ModelScope repo file paths.
  - Called `entry.sync_active_profile()` across all parameter-saving paths in `model_form.rs` to keep `llama_profile` / `strata_profile` in sync.
- **Regression tests (`src/router.rs`, `src/script/metrics.rs`, `src/script/tests/core_tests.rs`)**:
  - Added `test_chunked_reader_rejects_bad_or_truncated_crlf`, `test_router_clear_active_resident_and_all`, `test_chunked_body_complete_variants`, and `test_read_meta_update_port_find_exec_dir_and_abs_paths_edge_cases`.

---

## [v1.4.4] - 2026-12-12

### 简体中文

#### 新功能 (Added)
- **右侧可折叠 Strata 原生状态监控面板 (`src/ui/panels/strata_monitor.rs`, `src/script/metrics.rs`, `src/ui/panels/mod.rs`, `src/main.rs`)**：
  - 接入 Strata 原生 SSE 流式遥测（`GET /v1/telemetry/stream`），并无缝支持 `GET /v1/telemetry` 1.5s 轮询与旧版 `/v1/status` 自动降级；支持多实例切换、暂停/恢复与手动刷新。
  - 新增 60 采样点实时速率折线图（Prefill / Decode / 聚合 tok/s，支持鼠标悬停十字准星查看明细）、逐槽位 KV 上下文与阶段进度条、按 `seq` 去重的活动事件流（点击复制 Request ID）。
  - 新增分级告警高亮（`Warn` 琥珀色 / `Crit` 红色），覆盖高显存、槽位饱和、入场配额耗尽、高频 KV 驱逐/重试、解码降速、流断连与引擎崩溃，并在顶部状态栏同步展示可点击告警计数徽标。

#### 修复与优化 (Fixed & Improved)
- **统一模型路由代理与 Anthropic 协议转译加固 (`src/router.rs`, `src/router_anthropic.rs`)**：
  - 严格校验 HTTP/1.1 请求/响应首行与畸形 CR/LF，拦截走私与畸形头；重写流式 `ChunkedReader` 在 `WouldBlock`/`TimedOut` 下完整保留跨包 chunk 长度行与 trailer，并校验结束块完整性。
  - 修复常驻模型 `@preset` 档位追踪与就绪快路径；切换或停止前清理过期的 `active` 后端引用；应用自定义预设时保留模型专属伴随文件、`--no-api-key` 与原有 API Key。
  - 修复 Anthropic SSE 多工具并发交错流（改用 `BTreeMap<usize, usize>` 索引映射）、补齐 `tool_choice`（`any`→`required`、`tool` 指定工具）映射，并在上游读取异常时下发规范 SSE 错误事件。
- **模型中心下载器、引擎更新与自更新可靠性 (`src/model_hub.rs`, `src/engine.rs`, `src/update.rs`)**：
  - 启动 `curl` 前尊重预置取消标记；拒绝复用 0 字节或未校验未知大小的本地文件；已有文件或写满的 `.part` 原子改名前强制校验 GGUF 魔数与 SHA-256（避免 Windows `AlreadyExists` 引发 416 死循环）。
  - 独立 `stderr` 排空线程消除管道缓冲死锁；加固安全文件名/子目录校验与 HF/ModelScope 递归树解析；加固引擎安装与自更新脚本边界处理。
- **进程生命周期、启停治理与 `--wrap` (`src/script/process.rs`, `src/script/launch/*`, `src/wrap.rs`, `src/proc.rs`, `src/tray.rs`)**：
  - Linux 新增基于 `/proc/<pid>/stat` 的进程组存活判定（`parse_linux_proc_stat_pgrp_alive`），防止主进程先退出时提前跳过 `SIGKILL` 留下孙进程。
  - 对齐 `proc_matches_kind` 的 Diffusers / SD 分类判定；清理 `strata_model_preset` 文件名特殊字符；Unix `--wrap` 增加 `SIGINT`/`SIGTERM` 信号处理并转发至子进程组；路由冷启动前通过 `kill_owned_dialog_script_pids` 清理占用进程；增强内联 API Key 提取。
- **配置、模型库存储与 Strata 配置解析 (`src/config.rs`, `src/model_store.rs`, `src/script/tune/strata_cfg.rs`, `src/script/tune/gguf.rs`, `src/system/proc_gpu.rs`)**：
  - `atomic_write` 在 Unix 上保留原文件权限位（避免覆写 `.sh` 脚本时丢失 `0755` 可执行权限）；导入前快照清理改为确定性 `(mtime, name)` 排序，保护最新快照不被误删。
  - 修复双引擎 A/B 对比首次切换前基准记录初始化与保留；`save_single_gpu` 清理基础参数中残留的 `--gpu`；修复 GGUF / Strata 配置解析与 Linux sysfs GPU 探测回退。
- **显存估算、模型库体检与持久化回滚 (`src/ui/helpers/vram.rs`, `src/ui/library/*`)**：
  - 在体检显存估算（`health.rs`）与 `llama_script.rs` 实时显存预览中统一应用 `apply_ngl_gpu_weight`（正确处理 `ngl == "0"` 纯 CPU 与部分卸载）；`recommend_optimal_params` 对非 MoE 模型自动清理残留的 `n_cpu_moe`。
  - 在 `scanner.rs`、`tools.rs`、`model_form.rs`、`llama_script.rs`、`strata_script.rs` 中引入完整的 `prev_models` 快照，当 `save_models()` 失败时完整回滚内存状态；`do_batch_repack_ports` 裁剪端口空白。
- **界面面板、日志、设置与调参边界修复 (`src/ui/panels/*`, `src/ui/logs.rs`, `src/ui/settings/*`, `src/ui/tune/*`)**：
  - `extract_strata_crash_info` 改用 `rfind(')')` 正确提取含括号路径（如 Windows `Program Files (x86)`）的引擎日志路径；清空日志时同步重置 `log_file_sig = None`。
  - `settings/network.rs` 与 `settings/basic.rs` 保存失败时同步回滚配置与运行时全局状态，并将 `log_retention_days` 上限钳制为 `3650` 天。
  - `script_detail.rs` 修改端口或分类后即时失效健康与编辑缓存；`llama_script.rs` 忙锁期间禁用「一键优化」；`strata_script.rs` 仅在重置写盘成功后更新 `strata_params`；`comfy.rs` 校验 `--reserve-vram` 为非负有限浮点数。

### English

#### Added
- **Collapsible right-side Strata Native Status Monitor panel (`src/ui/panels/strata_monitor.rs`, `src/script/metrics.rs`, `src/ui/panels/mod.rs`, `src/main.rs`)**:
  - Streams live Strata telemetry via SSE (`GET /v1/telemetry/stream`) with seamless fallback to 1.5s `GET /v1/telemetry` polling and legacy `/v1/status`, supporting multi-instance switching, pause/resume, and manual refresh.
  - Added a 60-sample interactive rate sparkline (prefill / decode / aggregate tok/s with hover crosshair), per-slot KV context & phase progress bars, and a `seq`-deduplicated activity event stream with click-to-copy Request IDs.
  - Added severity-tiered alert highlighting (`Warn` amber / `Crit` red) for high VRAM, slot saturation, admission quota exhaustion, frequent KV evictions/retries, decode slowdowns, stream disconnects, and engine crashes, synced with a clickable top-bar badge.

#### Fixed & Improved
- **Unified Router & Anthropic proxy hardening (`src/router.rs`, `src/router_anthropic.rs`)**:
  - Enforced strict HTTP/1.1 head & CR/LF validation; rewrote streaming `ChunkedReader` to preserve partial chunk-size/trailer lines across `WouldBlock`/`TimedOut` and validate terminator/trailer completion.
  - Fixed resident model `@preset` tracking & ready fast-path, cleared stale `active` backend before switching/stopping, and preserved model-specific companion files, `--no-api-key`, and API keys when applying custom presets.
  - Fixed concurrent multi-tool Anthropic SSE interleaving (`BTreeMap<usize, usize>`), `tool_choice` mapping (`any`->`required`, `tool`), and SSE error emission on upstream read failure.
- **Model Hub downloader, engine & self-update reliability (`src/model_hub.rs`, `src/engine.rs`, `src/update.rs`)**:
  - Honored pre-cancelled flag before spawning `curl`, rejected 0-byte or unverified unknown-size file reuse, verified GGUF magic & SHA-256 on existing/completed `.part` files before atomic rename (avoiding Windows `AlreadyExists` -> 416 loops), drained `stderr` on a dedicated thread to prevent pipe deadlocks, hardened filename/subdir validation and recursive HF/MS tree parsing, and hardened engine/self-update scripts.
- **Process lifecycle, launch/stop & `--wrap` (`src/script/process.rs`, `src/script/launch/*`, `src/wrap.rs`, `src/proc.rs`, `src/tray.rs`)**:
  - Added Linux `/proc/<pid>/stat` process-group liveness check (`parse_linux_proc_stat_pgrp_alive`), aligned `proc_matches_kind` for Diffusers/SD, sanitized `strata_model_preset` filenames, added Unix `--wrap` `SIGINT`/`SIGTERM` forwarding to child process groups, cleaned up owned dialog script PIDs via `kill_owned_dialog_script_pids` before router cold-starts, and improved inline API key extraction.
- **Config, Model Store & Strata config (`src/config.rs`, `src/model_store.rs`, `src/script/tune/strata_cfg.rs`, `src/script/tune/gguf.rs`, `src/system/proc_gpu.rs`)**:
  - Preserved Unix file permissions (`0755` on `.sh` scripts) in `atomic_write`, sorted pre-import snapshots deterministically by `(mtime, name)`, preserved A/B benchmark records before first switch, cleared stale `--gpu` in `save_single_gpu`, and improved GGUF/Strata config parsing & Linux sysfs GPU fallback.
- **VRAM estimation, Library health & save rollback (`src/ui/helpers/vram.rs`, `src/ui/library/*`)**:
  - Applied `apply_ngl_gpu_weight` in health-check VRAM estimation (`health.rs`) and `llama_script.rs` live VRAM preview (`ngl == "0"` and partial offload), cleared stale `n_cpu_moe` on non-MoE models in `recommend_optimal_params`, added full `prev_models` rollback on `!save_models()` across `scanner.rs`, `tools.rs`, `model_form.rs`, `llama_script.rs`, and `strata_script.rs`, and trimmed ports in `do_batch_repack_ports`.
- **UI panels, logs, settings & tune edge cases (`src/ui/panels/*`, `src/ui/logs.rs`, `src/ui/settings/*`, `src/ui/tune/*`)**:
  - Used `rfind(')')` in `extract_strata_crash_info` for Windows `Program Files (x86)` paths, reset `log_file_sig = None` on log clear, rolled back config & runtime globals on save failure in `settings/network.rs` & `settings/basic.rs` with `log_retention_days <= 3650`, invalidated caches on port/kind change in `script_detail.rs`, gated `llama_script.rs` optimize button while busy, updated `strata_params` only after successful reset write, and validated `--reserve-vram` as non-negative finite `f64` in `comfy.rs`.

---

## [v1.4.3] - 2026-12-10

### 简体中文

#### 新功能 (Added)
- **模型库「一键清除缺失」(`src/ui/library/mod.rs`, `src/main.rs`)**：
  - 工具栏新增「⚠ 一键清除缺失 (N)」按钮（6 秒二次确认防误删），批量清除「文件已缺失、未运行、未加载」的模型条目，并同步清理侧栏选中、健康问题、重复项等残留 UI 状态后持久化落盘；「文件缺失」筛选下清空后自动回到「全部」。

#### 修复与优化 (Fixed & Improved)
- **下载断点续传与看门狗自愈 (`src/update.rs`, `src/engine.rs`, `src/model_hub.rs`)**：
  - 应用自更新与 PowerShell 下载引擎支持 `Range` 断点续传；`.part` 已写满但未来得及改名（进程被杀/断电）时先补改名再走哈希校验，避免 `curl -C -` 收到 416 永久失败；自更新下载超时 300→900 秒、最多 3 次续传尝试。
  - `mtime` 位于未来（时钟回拨/复制时间戳）导致 `elapsed()` 返回 Err 时不再跳过看门狗（原会永久卡「下载中」）；慢速下载每 30 秒强制心跳一次，防看门狗误判失活后放行第二个下载进程。
  - 修复 Strata 安装脚本退出码捕获、macOS `osascript` 升级路径引号、`Invoke-RestMethod | ConvertTo-Json` 默认深度截断（补 `-Depth 10`）。
- **进程 PID 复用误杀防护与加载态自愈 (`src/script/process.rs`, `src/script/launch/stop.rs`)**：
  - 记录进程创建时间指纹（Windows FILETIME / macOS `etimes` / Linux `starttime`），杀进程前比对，防旧 PID 被新进程占走误杀。
  - 引擎在 400ms 早退检测之后、90 秒加载窗口内悄悄退出时，自动清理加载标记与端口覆盖、立即结束「加载中」，不再卡满 90 秒。
- **显存/内存估算修正 (`src/ui/helpers/vram.rs`, `src/ui/helpers/mod.rs`, `src/ui/library/health.rs`, `src/ui/panels/model_detail.rs`, `src/ui/tune/*`)**：
  - RAM 表去重从「按字节数相等」改为「按归一化路径」，两个不同文件恰好同大小时不再被误判为镜像导致 RAM 低估。
  - 删除按「模型族 + 大小」猜测权重分片的 `family_ram` 逻辑（显存低估比高估危险：用户以为跑得下、实际 OOM）。
  - 默认上下文估算去掉 `.min(32768)` 钳制，与实际启动一致（不再低估 KV 数倍）。
- **脚本生成 `%` 转义 (`src/script/launch/export.rs`, `src/script/comfy.rs`)**：Windows `.bat` 中模型路径 / Python 路径 / 提示词含字面 `%` 时转义为 `%%`，防 cmd 当变量展开。
- **模型改名状态同步 (`src/ui/panels/sidebar_actions.rs`)**：改名成功后同步健康问题、重复项、侧栏/库选中等残留引用，避免指向旧名。
- **双引擎对比不再误杀 (`src/ui/panels/model_detail.rs`)**：自动对比超时/失败路径只停止本次引擎，不再全杀用户其他运行中的模型。
- **删除/启动/切换并发门控 (`src/ui/panels/sidebar.rs`, `src/ui/panels/sidebar_actions.rs`, `src/ui/library/tools.rs`, `src/main.rs`)**：忙锁占用时给出明确提示而非静默返回，避免同帧竞态。
- **异步文件选择 miss 提示 (`src/ui/panels/bg_results.rs`)**：重定位 / mmproj / shard / PLE 选择器目标模型不存在时给出明确提示，不再静默。
- **模型中心文件名安全校验 (`src/model_hub.rs`)**：新增路径穿越防护（拒绝 `..`、路径分隔符、Windows 保留名、尾空格/点），HF 树与 ModelScope 列表解析均过滤。
- **`llama_current_pointer` 编码兼容 (`src/script/mod.rs`)**：按字节读入并剥离 UTF-8 BOM，兼容 GBK/ANSI 编码的 `current.txt`（原 `read_to_string` 遇 GBK 会静默失效）。

### English

#### Added
- **Model library "one-click clear missing" (`src/ui/library/mod.rs`, `src/main.rs`)**: a "⚠ Clear missing (N)" toolbar button (with a 6-second confirm) removes library entries whose files are missing, not running, and not loading, purging leftover sidebar-selection/health/duplicate UI state before persisting.

#### Fixed & Improved
- **Resumable downloads & watchdog self-heal (`src/update.rs`, `src/engine.rs`, `src/model_hub.rs`)**: `Range` resume for self-update and the PowerShell downloader; a fully-written-but-not-renamed `.part` is renamed first (avoiding a permanent 416 on `curl -C -`); self-update timeout raised 300→900 s with up to 3 resume attempts; future `mtime` (clock skew) no longer skips the watchdog; a 30-second heartbeat prevents false dead-lockouts; fixed Strata installer exit-code capture, macOS `osascript` quoting, and `ConvertTo-Json` depth truncation.
- **PID-reuse kill guard & loading-state self-heal (`src/script/process.rs`, `src/script/launch/stop.rs`)**: process-creation-time fingerprinting before kill; an engine that dies silently after the early-exit probe now clears its loading state immediately instead of pinning "loading" for 90 s.
- **VRAM/RAM estimation fixes (`src/ui/helpers/vram.rs` + others)**: RAM-table de-duplication now keys on normalized path (not byte size); removed `family_ram` guessing; default-context estimation no longer clamps to 32K.
- **`%` escaping in generated `.bat` scripts (`src/script/launch/export.rs`, `src/script/comfy.rs`)**.
- **Model rename state sync (`src/ui/panels/sidebar_actions.rs`)**, **dual-engine bench no longer kills unrelated models (`src/ui/panels/model_detail.rs`)**, **delete/launch/switch concurrency gating**, **async file-picker miss toasts (`src/ui/panels/bg_results.rs`)**, **model-hub filename path-traversal guard (`src/model_hub.rs`)**, and **GBK/BOM-tolerant `current.txt` reading (`src/script/mod.rs`)**.

---

## [v1.4.2] - 2026-12-10

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **Windows `llama.cpp` 自动更新配对下载并注入 CUDA 运行库 (`src/engine.rs`, `src/system/env.rs`, `src/ui/settings/engines.rs`, `lang/en.json`)**：
  - 修复自动下载 Windows CUDA 版 `llama.cpp` 时仅拉取主压缩包（含 `ggml-cuda.dll`）却缺少配套 `cudart-llama-bin-win-cuda-*.zip`（`cublas64` / `cublasLt64` / `cudart64`）导致运行时加载 CUDA 失败并静默退回纯 CPU 的问题：现自动配对同一 Release 下的 `cudart` 运行库包、优先复用并独立缓存于 `downloads/`（与 `llama-*` 分开清理），解压注入后再轮转至 `latest`。
  - 补充 `nvidia-smi` 在 Windows 常见驱动目录（`System32` / `NVSMI`）的兜底探测与 AMD ROCm Windows 资源匹配模式（`llama-b*-bin-win-rocm-*-x64.zip`）。
  - 设置页 `llama.cpp` 卡片新增缺失 CUDA 运行库 DLL 检测与提醒，提示一键「检查并更新」自动补齐。
- **修复 `llama.cpp` 启动脚本导入被误归入 `ComfyUI` 分类 (`src/script/mod.rs`)**：
  - `detect_kind_from_content` 将 `llama-server` / `llama-cli` / `llama-bench` / `llama-completion` / `llama-mtmd-cli` 等明确可执行名特征优先于 `comfyui` 子串判断，避免因脚本内包含从 `ComfyUI` 目录拷贝 CUDA DLL 的辅助命令而被误判归组。
- **强制 `llama.cpp` 量化 KV 缓存启用 `-fa on` (`src/script/launch/direct.rs`, `src/model_store.rs`, `src/ui/panels/model_detail.rs`, `src/ui/tune/model_llama.rs`)**：
  - 当 KV 缓存使用量化格式（如 `q8_0` / `q4_0`）时，启动参数构造、双引擎参数同步与调参 UI 自动开启并强制保留 `-fa on`，避免 `llama-server` 因未开 Flash Attention 报错退出。
- **修复快捷修改按钮被同帧旧快照回滚 (`src/ui/panels/model_detail.rs`, `src/ui/panels/model_form.rs`)**：
  - 修复「一键设为 -ngl 99」等快捷修正按钮写入后下一帧被 `m_edit` / 自动保存旧快照覆写回退的问题。
- **完善 Qwen4 `.strata` 模型支持：PLE 表挂载、Tokenizer 自愈、参数兼容过滤与视觉保留 (`src/script/mod.rs`, `src/script/tune/strata_cfg.rs`, `src/script/launch/direct.rs`, `src/script/launch/script_run.rs`, `src/ui/panels/model_form.rs`, `src/ui/tune/model_strata.rs`, `src/ui/panels/bg_results.rs`, `src/main.rs`)**：
  - 新增 Qwen4 `.strata` 的 `PLE` 辅助文件选择器、同目录自动发现、硬链接/兜底挂载进模型目录，以及 `--ple q4|q8` 自动推断。
  - 启动与配置加载时自动从同族 pack / 同目录 `strata-*.json` 修复缺失的 `tokenizer\vocab.json`。
  - 自动剥离 `strata-q4-lite` 不支持的 `--kv-offload` / `--kv-resident` 参数，并在临时启动配置中将自定义 Qwen4 `.strata` 的 `model_name` 映射为标准名称，避免 `server.py` 剥离 `--vision` 视觉能力。
- **优化快捷对话思考链 token 预算 (`src/main.rs`, `src/script/metrics.rs`, `src/ui/panels/actions.rs`)**：
  - 将快捷对话默认 `max_tokens` 提升至 `1024`（支持滑档至 `2048`、上限 `4096`、超时放宽至 `120s`），并在思考过程耗尽 `max_tokens` 时给出明确提示。

### English

#### Fixed & Improved
- **Pair and cache Windows CUDA runtime DLLs for `llama.cpp` updates (`src/engine.rs`, `src/system/env.rs`, `src/ui/settings/engines.rs`, `lang/en.json`)**:
  - Windows CUDA `llama.cpp` downloads now automatically match, verify, cache (separately from `llama-*` archives), and extract the corresponding `cudart-llama-bin-win-cuda-*.zip` (`cublas64` / `cublasLt64` / `cudart64`) alongside `ggml-cuda.dll` before rotating into `latest`, preventing silent CPU fallback.
  - Added Windows fallback paths for `nvidia-smi`, Windows ROCm asset matching (`llama-b*-bin-win-rocm-*-x64.zip`), and a Settings UI warning when an installed CUDA `llama.cpp` directory is missing runtime DLLs.
- **Fix `llama.cpp` scripts misclassified as `ComfyUI` on import (`src/script/mod.rs`)**:
  - Prioritized explicit `llama.cpp` executable markers (`llama-server`, `llama-cli`, `llama-bench`, `llama-completion`, `llama-mtmd-cli`) over bare `comfyui` substrings in `detect_kind_from_content` so scripts referencing a `ComfyUI` folder in DLL-copy helpers classify as `Llama`.
- **Enforce `-fa on` with quantized `llama.cpp` KV caches (`src/script/launch/direct.rs`, `src/model_store.rs`, `src/ui/panels/model_detail.rs`, `src/ui/tune/model_llama.rs`)**:
  - Automatically enable `-fa on` during launch argument construction, cross-engine parameter sync, and tune presets whenever quantized KV cache formats (`q8_0`, `q4_0`, etc.) are active.
- **Fix one-click quick-fix buttons reverting on the next frame (`src/ui/panels/model_detail.rs`, `src/ui/panels/model_form.rs`)**:
  - Refresh live `model_store` state and guard same-frame auto-save so quick actions like setting `-ngl 99` persist reliably.
- **Enhance Qwen4 `.strata` support: PLE picking/staging, tokenizer repair, arg filtering, and vision retention (`src/script/mod.rs`, `src/script/tune/strata_cfg.rs`, `src/script/launch/direct.rs`, `src/script/launch/script_run.rs`, `src/ui/panels/model_form.rs`, `src/ui/tune/model_strata.rs`, `src/ui/panels/bg_results.rs`, `src/main.rs`)**:
  - Added PLE file picker, sibling auto-discovery, zero-copy hard-link staging, and `--ple q4|q8` inference for `.strata` models.
  - Self-heal missing `tokenizer/vocab.json` paths from sibling packs or peer configs; strip `strata-q4-lite`-incompatible `--kv-offload`/`--kv-resident` flags; rewrite custom Qwen4 `.strata` `model_name` in temp launch configs so `--vision` is preserved.
- **Increase Quick Chat token budget for thinking models (`src/main.rs`, `src/script/metrics.rs`, `src/ui/panels/actions.rs`)**:
  - Raised default Quick Chat `max_tokens` to `1024` (with selectable presets up to `2048`, clamped at `4096`, `120s` timeout) and added clear diagnostics when thinking exhausts `max_tokens`.

---

## [v1.4.1] - 2026-12-09

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **修复 `llama.cpp` 启动/导出传入 `.strata` 视觉文件导致秒退 (`src/script/launch/direct.rs`)**：
  - `build_llama_direct_args` 与 `start_llama_direct_inner` 自动跳过 `.strata` 扩展名的视觉文件（如 `Inkling-2-Mini-Vision-v2.strata`），避免 `llama-server` 因不认识 `'STRA'` 文件头报错退出，同时不影响 `.gguf` `mmproj` 的正常传递与脚本导出。
- **修复 Strata 升级后旧运行配置 `cwd` 目录失效导致 `WinError 267` (`src/script/tune/strata_cfg.rs`, `src/script/launch/direct.rs`, `src/script/launch/script_run.rs`)**：
  - 同模型匹配到多份 `strata-*.json`（如旧 `custom` 配置与新标准配置共存）时，优先选用 `cwd` 目录仍存活的配置。
  - 新增 `repair_stale_strata_config_cwd`：在转换、导入以及脚本/模型库启动时自动把已失效的旧版 `cwd` 写回当前有效控制目录（原 JSON 只读时自动回退至临时修复副本），彻底消除 `server.py` 启动报 `NotADirectoryError: [WinError 267]` 的问题。
- **增强自动双引擎 A/B 对比报错诊断与超时健壮性 (`src/ui/panels/model_detail.rs`, `lang/en.json`)**：
  - 早退失败时自动截取当前模型日志末尾关键报错行展示，避免第二引擎覆盖共用日志后丢失第一引擎失败原因。
  - `bearer` 鉴权补齐 `port_api_key_for(&port)` 回退（修复配置了 API Key 的 `llama.cpp` / Strata 测速鉴权）；将 Strata 等待超时放宽至 `180` 秒（llama 保持 `90` 秒）。

### English

#### Fixed & Improved
- **Skip `.strata` vision files when launching/exporting with `llama.cpp` (`src/script/launch/direct.rs`)**:
  - `build_llama_direct_args` and `start_llama_direct_inner` now ignore `.strata` vision files (e.g. `Inkling-2-Mini-Vision-v2.strata`) so `llama-server` does not exit with `invalid magic characters: 'STRA'`, while keeping `.gguf` `mmproj` handling intact.
- **Prefer live-`cwd` Strata configs and auto-heal stale `cwd` paths (`src/script/tune/strata_cfg.rs`, `src/script/launch/direct.rs`, `src/script/launch/script_run.rs`)**:
  - When multiple `strata-*.json` configs match the same model, prefer the config whose `cwd` directory still exists.
  - Added `repair_stale_strata_config_cwd` to rewrite deleted old control-version `cwd` paths back to the active control directory during import, script launch, and direct launch (falling back to a temp copy if the original JSON is read-only), preventing `NotADirectoryError: [WinError 267]`.
- **Improve automated dual-engine benchmark diagnostics and timeouts (`src/ui/panels/model_detail.rs`, `lang/en.json`)**:
  - Capture the trailing error line from the model log before returning early-exit failures so diagnostics are preserved across sequential runs.
  - Added `port_api_key_for(&port)` fallback for benchmark bearer auth and increased the Strata startup timeout to `180s` (keeping `90s` for llama).

---

## [v1.4.0] - 2026-12-09

### 简体中文

#### 新增与重大升级 (Added & Major Features)
- **统一模型路由代理 + 原生 Anthropic `/v1/messages` 协议转译 (`src/router.rs`, `src/router_anthropic.rs`)**：
  - 提供单端口 OpenAI 兼容统一入口（`/v1/models`、`/v1/*`），支持请求按模型名自动按需拉起/切换后端、空闲自动卸载、常驻小模型（如 Embedding / Rerank）共存，并记录最近 50 条调用历史（耗时、状态码、模型与路径）。
  - 原生支持 **Anthropic Messages API (`/v1/messages`)** 协议双向转译（含 SSE 流式事件、`thinking` 思考块、多模态视觉图片、Tool Call 工具调用与 `Claude Code` 环境变量一键复制），无需额外代理即可直连 Claude Code 等 Anthropic 客户端。
  - 支持 **`@档位` 后缀动态切换预设**（如 `Qwen4@longctx`、`Qwen4@fast`），自动应用对应调参档位并按需切换后端。
  - 完整处理 HTTP `Expect: 100-continue`、Chunked 传输解码防溢出保护及全局固定 Strata API Key 透传。
- **自动双引擎 A/B 性能对比 & 60 秒 GPU 实时曲线 (`src/ui/panels/actions.rs`, `src/ui/panels/telemetry_chart.rs`)**：
  - 新增「🏁 自动双引擎对比」，按各引擎当前参数一键依次在 `llama.cpp` 与 `Strata` 下跑流式测速，自动记录首字延迟（TTFT）、解码速度（tok/s）与峰值显存并生成对比报告，异常退出快速失败并保留已完成侧数据。
  - 模型详情页新增原生 `egui::Painter` 绘制的 60 秒实时 GPU 显存 / 温度 / 解码速度趋势图，零额外依赖。
- **Windows 系统托盘 & 单实例唤醒 (`src/tray.rs`, `src/main.rs`)**：
  - 新增原生 Windows 系统托盘图标、右键菜单、关闭最小化到托盘选项、`TaskbarCreated` 资源管理器重启重建图标以及单实例自动唤醒已有窗口。
- **智能调参、快捷对话升级与一键体检增强 (`src/ui/helpers/vram.rs`, `src/ui/panels/model_detail.rs`, `src/ui/library/health.rs`)**：
  - 新增「✨ 按本机显存配参」按本机 GPU 显存与模型结构（含 Qwen4 GSQ-RCO 多分片与 PLE/NGram 辅助文件去重）自动推荐上下文与 KV 量化；调参页面改为实时自动保存且双引擎通用参数双向同步。
  - 新增常用客户端一键接入卡片（CherryStudio / Cursor / Cline / Claude Code / curl）。
  - 快捷测速对话升级支持多轮上下文与拖放图片进行多模态视觉验证（零依赖 Base64 编码）。
  - 「一键体检」新增 `models.json` 与关联 `strata-*.json` 参数漂移检测与一键修复；`llama.cpp` 引擎版本管理升级为固定 `latest` 目录 + 最多保留 3 份历史版本供手动切换/清理。
- **代码架构模块化重构**：
  - 拆解超大文件：`src/ui/settings.rs` 拆分为 `src/ui/settings/{mod,basic,engines,network,about}.rs`，`src/ui/helpers.rs` 拆分为 `src/ui/helpers/{mod,dialogs,vram,cache,fonts}.rs`。

#### 安全与稳定性修复 (Fixed)
- **多轮深度审计全面修复（50+ 项）**：
  - **命令行与脚本安全**：统一所有 Windows `cmd /c` 调用至 `proc::win_cmd_batch`（防空格、`&`、`(`、`^` 注入与转义错误）；补齐导出脚本 Windows `LLAMA_EXE` PATH 回退；修复 UTF-8 多字节字符（如中文注释/变量名）在脚本解析中的字节边界切片 panic。
  - **进程与端口治理**：加固 `stop.rs` 引擎归属校验（防误杀无关进程）与 Unix 侧 `script_has_stop_handler`；修复后台安装/更新子进程僵尸累积（统一 `proc::spawn_and_reap`）；Unix 侧 `wrap.rs` / `system/mod.rs` 引入进程组回收，防止孙进程持有管道导致挂起。
  - **网络与协议边界**：修复 `try_decode_chunked_bytes` 超大十六进制 chunk 长度溢出 panic；修复 SSE 流式工具调用空名称分片异常；补齐 `model_hub.rs` 仓库子目录隔离（保留 `owner` 防重名覆盖）及断点续传命中已有文件时的 SHA-256 校验；放宽慢盘大文件校验超时并修复 Windows 自更新失败后的自动拉起逻辑。
  - **数据完整性与渲染性能**：修复 `Config` / `ModelStore` 在 Windows 文件短暂被占用时误判损坏并清空配置的问题（区分 IO 错误与 JSON 解析失败并支持重试）；修复 Qwen4 GSQ-RCO 等多分片模型显存估算严重偏高及 `vram.rs` 区间 `clamp` panic；修复 `strata_cfg.rs` 整数乘法溢出；修复托盘线程关闭竞态；优化详情页与关于页缓存渲染帧耗时。

### English

#### Added & Major Features
- **Unified Model Router Proxy + Native Anthropic `/v1/messages` Translation (`src/router.rs`, `src/router_anthropic.rs`)**:
  - Single-port OpenAI-compatible router (`/v1/models`, `/v1/*`) with on-demand model startup/switching, idle auto-unload, resident small-model coexistence (e.g. embedding/rerank), and a 50-entry request history log.
  - Native **Anthropic Messages API (`/v1/messages`)** translation (SSE streaming, thinking blocks, vision images, tool calls, plus one-click Claude Code env export) allowing direct connection from Claude Code and other Anthropic clients.
  - Dynamic **`@preset` suffix routing** (e.g., `Qwen4@longctx`, `Qwen4@fast`) to apply parameter presets per request.
  - Proper handling of `Expect: 100-continue`, overflow-safe chunked decoding, and global fixed Strata API key forwarding.
- **Automated Dual-Engine A/B Benchmark & 60s Live GPU Telemetry Chart (`src/ui/panels/actions.rs`, `src/ui/panels/telemetry_chart.rs`)**:
  - One-click dual-engine benchmark comparing `llama.cpp` vs `Strata` with streaming TTFT, decode tok/s, peak VRAM, fail-fast exit handling, and partial result preservation.
  - Native `egui::Painter` 60-second GPU VRAM / temperature / decode tok/s sparkline in Model Detail.
- **Windows System Tray & Single-Instance Activation (`src/tray.rs`, `src/main.rs`)**:
  - Native Windows tray icon, context menu, close-to-tray option, `TaskbarCreated` recovery, and single-instance wake-up.
- **VRAM-Aware Auto-Tuning, Multi-Turn Vision Chat & Health Check Upgrades**:
  - One-click VRAM-based parameter recommendation with accurate multi-shard / Qwen4 GSQ-RCO VRAM estimation; auto-saving tune controls with cross-engine shared parameter sync.
  - One-click client setup cards (CherryStudio / Cursor / Cline / Claude Code / curl), multi-turn + drag-and-drop vision test chat, `models.json` ↔ `strata-*.json` drift detection in Health Check, and fixed `latest` + up-to-3 retained `llama.cpp` engine versions.
- **Modular Refactoring**:
  - Split `src/ui/settings.rs` into `src/ui/settings/{mod,basic,engines,network,about}.rs` and `src/ui/helpers.rs` into `src/ui/helpers/{mod,dialogs,vram,cache,fonts}.rs`.

#### Fixed
- **50+ stability, security, and edge-case fixes from deep audits**:
  - Unified Windows `cmd /c` invocations via `proc::win_cmd_batch`, added Windows `LLAMA_EXE` PATH fallback in exported scripts, and fixed UTF-8 slicing panics in script parsing.
  - Hardened engine process ownership checks in `stop.rs`, added Unix process-group cleanup in `wrap.rs`/`system/mod.rs`, and prevented zombie accumulation via `proc::spawn_and_reap`.
  - Guarded `try_decode_chunked_bytes` against length overflow, fixed empty-name streaming tool-call chunks, isolated `model_hub.rs` repo subdirs by `owner/repo` with SHA-256 verification on existing files, scaled slow-disk checksum timeouts, and fixed Windows self-updater fallback relaunch.
  - Prevented transient file-lock IO errors from resetting `Config` / `ModelStore`, fixed Qwen4 GSQ-RCO VRAM over-estimation and `clamp` panic, fixed `strata_cfg.rs` checked multiplication, eliminated tray shutdown race, and reduced UI frame latency.

---

## [v1.3.38] - 2026-12-09

### 简体中文

#### 新增与优化 (Added & Improved)
- **Strata 引擎全面升级与模型识别增强**：
  - 默认局域网端口与引擎分离：`llama` 默认 `8090`、`Strata` 默认 `8190`；新增设置页固定全局 Strata API Key，生效后所有 Strata 脚本与直启模型统一使用固定 Key。
  - 模型库 Strata 直启自动优先复用本机已安装的 `strata-*.json`（经由 `serve/server.py` 启动，获得与原生 `run-*.bat` 一致的性能与加载项）；「打开网页」按引擎跳转对应网页入口（不再把 Strata 错打开为 llama 页）。
  - 彻底移除每 2.5 秒轮询起 Python 监控子进程的开销，改为直接通过 HTTP `GET /v1/telemetry`（零子进程）采集 Strata 预填/解码速度、上下文长度与占用。
  - 增强 Strata 多引擎系列识别（`src/script/tune/strata_series.rs`），精确区分 `Qwen4-35B-A3B`、`Qwen3.8-Flash-Next`、`Inkling-2-Mini`、`Hy4-Flash`、`Ling-3.2-Air`、`DeepSeek-V4.1` 等系列及底层组件（如 `strata-q4-lite` / `strata-engine`）。
- **Qwen4 / Strata JSON 全加载项解析与模型库直编 (`src/script/tune/strata_cfg.rs`, `src/ui/tune/model_strata.rs`, `src/ui/tune/strata_config.rs`)**：
  - 支持读取/写回 `--pack`、`--native`、`--native-dense-gguf`、`--expert-profile`、`--ple-gguf`、`qwen4_mtp` / `--mtp`、`--dflash`、`--ngram`、`thinking`、`effort`、`vram_reserve_mib`、`ui_resource_profile`、`--spec`、`--expert-cache`、`--prefill`、`tokenizer` 与顶层 `env` 环境变量，完整支持 UTF-8 BOM 与 `--flag=val`。
  - 在模型库 Strata 调参页直接内嵌 `render_strata_config_extra_panel`：匹配到 `strata-*.json` 时可直接编辑与保存高级加载项/环境变量，无需额外切换界面；未匹配 JSON 时支持 `strata launch --thinking on|off` 与 `--effort off|low|high|xhigh`。
  - 模型库扫描自动识别同目录 `expert-profile-*.bin`，并在同目录未找到视觉文件时按高词元重合度智能回退识别父目录共享 `mmproj`。
- **脚本与模型库同模型双向关联与防重复 (`src/script/mod.rs`, `src/script/process.rs`, `src/ui/panels/*`)**：
  - 统一通过 canonical 路径、GGUF 分片前缀归一化及共享 `strata-*.json` 识别「脚本 ↔ 模型库」是否为同一模型；修正 `scan_scripts_in()` 对 Strata JSON 的 `primary_model_path`、`model_files`、JSON 端口回退及关联 JSON 修改缓存失效问题，并修复模型库 Strata JSON 条目在启动器重启后的运行态识别。
  - 「转入模型库」与 Strata JSON 导入自动查重并跳转到已有条目；脚本详情、模型详情、Strata 调参页与左侧边栏互显关联徽章/提示，且在同模型正由对端运行时主动告警提示。
- **默认简体中文 + 外部语言包按需加载 (`src/i18n/mod.rs`, `lang/en.json`)**：
  - 界面文案改为默认内置简体中文、零翻译查表开销；英文包外置到 `lang/en.json`（随 Release 一并发布），支持按程序目录、用户配置目录与开发目录自动发现多语言包。
- **侧边栏多选与模块拆分重构**：
  - 左侧列表支持多选模式、`Ctrl/Cmd+Click`、`Shift+Click` 连续区间勾选及批量删除（区分脚本与模型库安全清理）。
  - 完成 `src/script/launch/`、`src/script/tune/`、`src/script/tests/`、`src/system/` 与 `src/ui/library/` 模块化拆分。

#### 修复 (Fixed)
- 修复 `.lan/` 临时启动副本跨分类同名脚本（如 `llama/01` 与 `strata/01`）互相覆盖、Windows `stop_script()` `AI_STOP_SP` / `AI_STOP_LAN` 匹配、`PORT_API_KEYS` 外部退出清理及 Strata 停止提示前缀等隐藏 Bug；消除全部 `cargo clippy --all-targets -- -D warnings` 告警。

### English

#### Added & Improved
- **Strata Engine Enhancements & Multi-Series Identification**:
  - Separated default LAN ports (`8090` for llama, `8190` for Strata) and added an optional fixed global Strata API key in Settings.
  - Model Library Strata direct launch reuses installed `strata-*.json` via `serve/server.py` when matched (matching native `run-*.bat` performance) and opens the proper Strata web UI instead of llama's page.
  - Eliminated spawning Python monitoring subprocesses every 2.5s; telemetry is now collected zero-subprocess via HTTP `GET /v1/telemetry`.
  - Added multi-engine Strata family/component detection (`Qwen4-35B-A3B`, `Qwen3.8-Flash-Next`, `Inkling-2-Mini`, `Hy4-Flash`, `Ling-3.2-Air`, `DeepSeek-V4.1`, `strata-q4-lite`, `strata-engine`, etc.).
- **Qwen4 / Strata JSON Full Parameter Sync & Library Editing**:
  - Full read/write support for `--pack`, `--native`, `--native-dense-gguf`, `--expert-profile`, `--ple-gguf`, `qwen4_mtp`/`--mtp`, `--dflash`, `--ngram`, `thinking`, `effort`, `vram_reserve_mib`, `ui_resource_profile`, `--spec`, `--expert-cache`, `--prefill`, `tokenizer`, and `env` vars (with UTF-8 BOM & `--flag=val` support).
  - Embedded direct `StrataConfigExtra` editing in the Model Library Strata Tune page when a `strata-*.json` matches, plus `--thinking` & `--effort` support for direct `strata launch`.
  - Added companion detection for `expert-profile-*.bin` and parent-directory shared `mmproj` fallback.
- **Same-Model Identity Linking Between Scripts and Model Library**:
  - Unified matching across canonical paths, multi-shard GGUF stems, and shared `strata-*.json` configs; populated `primary_model_path`/`model_files`/JSON port fallback in `scan_scripts_in()` with JSON-edit cache invalidation; fixed post-restart status detection for Strata JSON-backed Model Library entries.
  - Prevented duplicate imports on "Import to Library" and Strata JSON import, and added bidirectional jump buttons, runtime peer notices, and sidebar tooltips.
- **Default Chinese UI & External Language Packs**:
  - Switched built-in UI strings to Simplified Chinese by default and externalized English into `lang/en.json` (also attached as a Release asset).
- **Sidebar Multi-Select Batch Delete & Codebase Modularization**:
  - Added sidebar multi-select (`Ctrl/Cmd+Click`, `Shift+Click` range selection, batch delete) and split monolith modules into cohesive `src/system/`, `src/ui/library/`, `src/script/launch/`, `src/script/tune/`, and `src/script/tests/`.

#### Fixed
- Fixed `.lan/` cross-category filename collisions (`<kind_dir>__<filename>`), Windows `stop_script()` path matching, `PORT_API_KEYS` cleanup on external process exit, and cleared all `cargo clippy --all-targets -- -D warnings` lints.

---

## [v1.3.37] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复拖入 Strata `.json` 配置后启动或底栏误显示/串台为 `llamacpp` 的多项根因 (`src/ui/panels/script_detail.rs`, `src/ui/panels/sidebar_actions.rs`, `src/ui/panels/mod.rs`, `src/script/process.rs`)**：
  - 详情页与侧边栏右键「▶ 启动」在后台停掉同组旧脚本时，改为把被停掉的同组脚本 key 回传主线程（不再传空 `Vec::new()`），彻底清理 `self.launching` 中残留的旧 `llama` 加载态。
  - 底部 `runbar` 不再按脚本目录字母顺序盲取第一条活跃脚本（`llama` 排在 `strata` 前导致底栏误显 `llamacpp`），改为优先展示最近启动（`last_launch`）与当前选中的活跃脚本。
  - 加固 `match_model_in_procs()` 对非 Strata 模型库条目的判定，强制校验监听进程确为 `llama-server`，防止同端口运行的 Strata 进程被误认成 `llamacpp` 模型库运行中。
- **修复同端口切换引擎误报端口占用与重入顺序 (`src/script/launch.rs`)**：将 `start_script()` 的 `launch_pid_alive` / `launch_in_flight` 防重入检查前置到清场之前（避免连点误停同组健康服务）；在停掉同组脚本或模型库直启服务后增加最多 600ms 端口释放轮询，避免从 `llama` 切换到同端口 `Strata` 时误报端口被占用。
- **增强 Strata 0.2.29 `server.py` 与 Python 入口探测 (`src/script/tune.rs`)**：`resolve_strata_server_entry()` 补齐 `control/serve/server.py`、`terminal/serve/server.py`、`components/control/<ver>`（按版本号降序）及 `.venv` / `venv` Python 路径回退查找。
- **修复 Strata 0.2.29 GSQ-RCO 脚本「转入模型库」误存 `--pack` 目录 (`src/script/tune.rs`, `src/ui/panels/actions.rs`)**：新增 `strata_primary_model_file_from_config()`，优先提取 `own_gguf_files.shard1` / `--model` / `--native` 真实模型文件而非 `--pack` 目录。

#### 改进 (Improved)
- **脚本与模型详情页操作栏窄窗自适应换行 (`src/ui/panels/script_detail.rs`, `src/ui/panels/model_detail.rs`)**：将操作按钮行、端口行、脚本路径行、`Strata 配置文件` 路径与按钮行及分类胶囊行统一改为 `horizontal_wrapped`，窄窗口下长路径与按钮不再裁切。
- **新增回归单元测试 (`src/script/tests.rs`)**：新增 `test_v1337_llama_proc_kind_strata_entry_and_primary_model`。

### English

#### Fixed
- **Fixed multiple root causes behind dropped Strata `.json` launches showing/conflicting with `llamacpp` (`src/ui/panels/script_detail.rs`, `src/ui/panels/sidebar_actions.rs`, `src/ui/panels/mod.rs`, `src/script/process.rs`)**:
  - Propagated stopped same-group script keys back to the UI thread from Detail and Sidebar Start actions (instead of `Vec::new()`) so stale `llama` entries are removed from `self.launching`.
  - Updated the bottom `runbar` to prioritize `last_launch` and the currently selected active script rather than picking the first active script alphabetically (`llama` before `strata`).
  - Required `proc_matches_kind(..., ScriptKind::Llama)` in `match_model_in_procs()` so a Strata process listening on the same port can never falsely mark a `llama` Model Library entry as running.
- **Fixed same-port engine-switch races & re-entry order in `start_script()` (`src/script/launch.rs`)**: Moved `launch_pid_alive` / `launch_in_flight` guards ahead of stopping peer scripts, and added bounded port-release polling (up to 600ms) after stopping same-group services before checking port conflicts.
- **Enhanced Strata 0.2.29 `server.py` & Python resolution (`src/script/tune.rs`)**: Extended `resolve_strata_server_entry()` to check `control/serve/server.py`, `terminal/serve/server.py`, numerically sorted `components/control/<ver>`, and `.venv` / `venv` Python executables.
- **Fixed "Import to Library" saving `--pack` directory for Strata 0.2.29 GSQ-RCO configs (`src/script/tune.rs`, `src/ui/panels/actions.rs`)**: Added `strata_primary_model_file_from_config()` preferring real model files (`own_gguf_files.shard1`, `--model`, `--native`) over `--pack` directories.

#### Improved
- **Responsive wrapping in Script & Model Detail (`src/ui/panels/script_detail.rs`, `src/ui/panels/model_detail.rs`)**: Switched action toolbars, port row, script/config path rows, and category pills to `horizontal_wrapped`.
- **Added unit tests (`src/script/tests.rs`)**: Added `test_v1337_llama_proc_kind_strata_entry_and_primary_model`.

---

## [v1.3.36] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.3.35` 全平台 GitHub Actions 编译失败 (`E0603`, `src/script/mod.rs`)**：移除第 21 行多余的私有导入 `use metrics::read_tail_lines;`，解决其遮蔽 `pub use metrics::*;` 导致 `src/ui/helpers.rs` 调用 `script::read_tail_lines()` 报错 `function import 'read_tail_lines' is private` 的问题。
- **修复设置页 GitHub Token 未裁剪首尾空白及 Token / 代理输入框不支持回车保存 (`src/ui/settings.rs`)**：保存 GitHub Token 时自动 `.trim()`（防止粘贴带空格或换行导致 `Authorization: Bearer` 鉴权失败）；为 GitHub Token、HuggingFace Token 与下载代理输入框补齐 `Enter` 回车直接保存并提示。
- **修复在线下载「保存目录」手动输入不持久化与下载中可误改 (`src/ui/library.rs`)**：下载进行中自动锁定保存目录输入框，失焦或回车时立即持久化手动编辑的 `hub_download_dir` 到 `config.json`。

#### 改进 (Improved)
- **设置页全面窄窗自适应换行 (`src/ui/settings.rs`)**：将「基本 / 引擎 / 网络 / 关于」四个分区中含长路径、长提示文案与多按钮组合的行（含引擎路径卡片、Strata 引擎目录、出图目录、局域网端口与防火墙操作行、Token/代理行、界面诊断行）统一改为 `horizontal_wrapped`，窄窗口或高缩放下不再向右裁切。

### English

#### Fixed
- **Fixed `v1.3.35` cross-platform GitHub Actions build failure (`E0603`, `src/script/mod.rs`)**: Removed the redundant private `use metrics::read_tail_lines;` import that shadowed `pub use metrics::*;` and caused `error[E0603]: function import 'read_tail_lines' is private` in `src/ui/helpers.rs`.
- **Fixed untrimmed GitHub Token & missing Enter-to-save in Settings -> Network (`src/ui/settings.rs`)**: Trimmed leading/trailing whitespace when saving `github_token`, and added Enter-key save support for GitHub Token, HuggingFace Token, and Download Proxy inputs.
- **Fixed manual Model Hub download directory edits not persisting (`src/ui/library.rs`)**: Persisted manually edited `hub_download_dir` to `config.json` on blur/Enter and disabled editing while a download is actively running.

#### Improved
- **Responsive wrapping across Settings (`src/ui/settings.rs`)**: Switched rows with long paths, hints, and multi-button toolbars across General, Engines, Network, and About to `horizontal_wrapped` to prevent right-edge clipping on narrow windows.

---

## [v1.3.35] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复 Strata 高级配置清空 `vram_reserve_mib` 与 `ui_resource_profile` 写回不生效 (`src/script/tune.rs`)**：清空「显存预留」或将「资源档位」切回「引擎默认」保存时，现在会真正移除 JSON 中的 `vram_reserve_mib` / `ui_reserve_applied` / `ui_resource_profile`，不再残留旧值（并补充单元测试）。
- **修复脚本「转入模型库」重名大小写覆盖与局域网端口串写 (`src/ui/panels/actions.rs`)**：重名避让改为不区分 ASCII 大小写（与 `ModelStore::upsert` 对齐），端口改读 `script::configured_port()`，开启局域网共享时不再把临时共享端口（如 `8090`）永久写进 `models.json`。
- **修复 GBK/ANSI 脚本健康检查静默跳过 (`src/ui/helpers.rs`)**：`check_script_health()` 改用 `script::read_script_text()`，非 UTF-8 编码的 Windows `.bat` 脚本现可正常巡检失效引用。
- **修复 Strata 自动调参 `.cmd`/`.bat` 大小写敏感与拖拽提示滞后 (`src/ui/tune/strata_config.rs`, `src/ui/panels/bg_results.rs`)**：`strata tune auto` 改为按小写匹配 `.cmd`/`.bat` 扩展名；同步更新拖拽扫描为空时的错误提示以包含 `.bat/.sh` 启动脚本。
- **消除 `LlamaScenePreset::Qwen4Rec` 重复实现 (`src/script/tune.rs`, `src/ui/tune/model_llama.rs`, `src/ui/tune/llama_script.rs`)**：模型库与脚本 llama 调参页的「Qwen4 / 3.5 推荐」按钮统一接入 `LlamaScenePreset::Qwen4Rec`，移除 `#[allow(dead_code)]`。

#### 新增与改进 (Added & Improved)
- **Strata 崩溃诊断横幅升级并全覆盖模型库与脚本日志页 (`src/ui/logs.rs`, `src/ui/helpers.rs`, `src/ui/panels/model_detail.rs`, `src/script/metrics.rs`)**：
  - 抽取统一 `render_strata_crash_banner()`，同时覆盖脚本运行中/加载中/历史日志与模型库日志页。
  - 新增后台 5 秒 TTL 异步缓存 `inner_log_tail_cached()`，当 Strata 日志包含 `(see <path>)` 时，直接在启动器内提供 **「查看内层引擎日志尾部」** 折叠预览（最近 40 行）与一键 **「复制引擎日志」**，零 UI 线程阻塞。
- **详情页状态卡与实时指标卡窄窗自适应换行 (`src/ui/panels/script_detail.rs`, `src/ui/panels/model_detail.rs`)**：将状态卡与速度/显存指标行改为 `horizontal_wrapped`，窄窗口或高缩放下不再向右裁切。
- **中英文 i18n 100% 同步 (`src/i18n/en.rs`)**。

### English

#### Fixed
- **Fixed clearing `vram_reserve_mib` and `ui_resource_profile` in Strata Advanced Config (`src/script/tune.rs`)**: Clearing VRAM Reserve or resetting Resource Profile to Engine Default now removes `vram_reserve_mib`, `ui_reserve_applied`, and `ui_resource_profile` from the JSON instead of leaving stale values (with unit test coverage).
- **Fixed "Import to Library" case-insensitive name collision & LAN port leak (`src/ui/panels/actions.rs`)**: Deduplicated names case-insensitively to match `ModelStore::upsert()` and read `script::configured_port()` instead of the temporary LAN port.
- **Fixed `check_script_health()` silently skipping GBK/ANSI scripts (`src/ui/helpers.rs`)**: Switched from `std::fs::read_to_string()` to `script::read_script_text()` so non-UTF-8 `.bat` scripts are validated properly.
- **Fixed case-sensitive `.cmd`/`.bat` check in Strata auto-tune & stale drag-drop toast (`src/ui/tune/strata_config.rs`, `src/ui/panels/bg_results.rs`)**.
- **Wired `LlamaScenePreset::Qwen4Rec` in both llama Tune tabs (`src/script/tune.rs`, `src/ui/tune/model_llama.rs`, `src/ui/tune/llama_script.rs`)**, removing the duplicate logic and `#[allow(dead_code)]`.

#### Added & Improved
- **Upgraded Strata crash diagnostic banner across Script & Model Log tabs (`src/ui/logs.rs`, `src/ui/helpers.rs`, `src/ui/panels/model_detail.rs`, `src/script/metrics.rs`)**:
  - Unified `render_strata_crash_banner()` across live/loading/historical Script logs and Model Library logs.
  - Added async 5s-TTL `inner_log_tail_cached()` with a collapsible **Preview Inner Engine Log Tail** (last 40 lines) and one-click **Copy Engine Log** right inside the launcher without blocking the UI thread.
- **Responsive wrapping for Detail status & runtime metric cards (`src/ui/panels/script_detail.rs`, `src/ui/panels/model_detail.rs`)**: Switched card rows to `horizontal_wrapped` to prevent right-edge clipping on narrow windows.
- **100% Simplified Chinese / English i18n sync (`src/i18n/en.rs`)**.

---

## [v1.3.34] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复模型库直启 Strata 报 `--ngram is not a strata launch option` (`src/script/launch.rs`, `src/main.rs`, `src/ui/tune/model_strata.rs`, `src/ui/panels/model_form.rs`)**：`--ple-gguf` 与 `--ngram` 是底层 `strata-q4-lite` JSON `args` 参数而非 `strata launch` CLI 选项；移除 `build_strata_direct_args()` 误传及对应无效 UI 按钮/输入框，改为清晰提示 `strata launch` 会自动发现同目录分片与伴随权重，手动覆盖请导入 Strata `.json` 运行配置。
- **修复拖入/运行 Strata `run-*.bat` 脚本在启动器内启动异常 (`src/script/launch.rs`, `src/script/tune.rs`)**：
  - 按引擎类型严格隔离注入环境变量（不再向 Strata 进程泄漏 `LLAMA_ARG_ENDPOINT_METRICS=1` / `LLAMA_DIR` / `LLAMA`）。
  - 对 `--config` 型 Strata 脚本在 Windows 上将工作目录（`current_dir`）设为 `--config` JSON 所在目录（与直接双击 `run-*.bat` 一致），不再强行覆盖为 `paths.strata`。
  - 仅在脚本非注释行实际包含 `--open` 时才生成 `.lan/` 剥离副本，并补齐 Windows `start_strata_direct()` 的 `Stdio::null()`。
  - 修复 `replace_flag_non_comment()` 正则未兼容逐参数加引号写法（`"--config" "old.json"`），使导入路径绝对化与「重新指定 JSON」对 Strata `run-*.bat` 生效。
  - 脚本启动后 350ms 内秒退时自动附带日志末尾报错行，告别笼统的「脚本没跑起来」。

#### 新增与改进 (Added & Improved)
- **支持直接拖拽 `.bat` / `.sh` 启动脚本到窗口导入 (`src/ui/panels/mod.rs`, `src/ui/panels/bg_results.rs`)**：复用统一 `import_script_file()` 逻辑，拖入脚本自动归类、绝对化路径并选中跳转详情页。
- **日志页新增 Strata 引擎崩溃诊断横幅与一键「打开引擎日志」 (`src/ui/logs.rs`)**：自动提取 `EngineDied` / `0xC0000005` / `access violation` / `is not a strata launch option` 报错摘要及 `(see <path>)` 指向的内层引擎日志路径，支持一键定位真实 `strata-*.log` 排查原因，并扩充 `ERROR` 级别日志筛选关键词。
- **同步更新单元测试与中英文 i18n (`src/script/tests.rs`, `src/ui/logs.rs`, `src/i18n/en.rs`)**。

### English

#### Fixed
- **Fixed `strata: '--ngram' is not a strata launch option` on Model Library direct launch (`src/script/launch.rs`, `src/main.rs`, `src/ui/tune/model_strata.rs`, `src/ui/panels/model_form.rs`)**: `--ple-gguf` and `--ngram` are internal `strata-q4-lite` JSON `args` rather than `strata launch` CLI flags; stopped emitting them in `build_strata_direct_args()` and removed misleading direct-launch UI fields/buttons in favor of a clear hint to use Strata `.json` run configs for manual overrides.
- **Fixed imported Strata `run-*.bat` scripts failing inside the launcher (`src/script/launch.rs`, `src/script/tune.rs`)**:
  - Scoped injected environment variables strictly per engine kind so `LLAMA_ARG_ENDPOINT_METRICS=1`, `LLAMA_DIR`, and `LLAMA` no longer leak into Strata processes.
  - Set Windows `current_dir` for `--config`-based Strata scripts to the `--config` JSON parent directory (matching double-clicking `run-*.bat`) instead of overriding with `paths.strata`.
  - Avoided creating unnecessary `.lan/` copies when the script does not contain `--open`, and attached `Stdio::null()` on Windows `start_strata_direct()`.
  - Fixed `replace_flag_non_comment()` to match per-argument quoted flags (`"--config" "old.json"`), fixing path absolutization and "Relink JSON" for Strata `run-*.bat` files.
  - Surfaced the last non-empty log line on 350ms early-exit errors.

#### Added & Improved
- **Drag-and-drop `.bat` / `.sh` launch script import (`src/ui/panels/mod.rs`, `src/ui/panels/bg_results.rs`)**: Unified script import via `import_script_file()` so dropped scripts are auto-categorized, path-absolutized, and opened in Detail.
- **Strata crash diagnostic banner & one-click "Open Engine Log" (`src/ui/logs.rs`)**: Automatically extracts `EngineDied` / `0xC0000005` / `access violation` / `is not a strata launch option` errors and `(see <path>)` inner engine log paths with a one-click reveal button, plus expanded `ERROR` log filter keywords.
- **Updated unit tests and synced Simplified Chinese / English i18n (`src/script/tests.rs`, `src/ui/logs.rs`, `src/i18n/en.rs`)**.

---

## [v1.3.33] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复侧边栏导入模型量化标签被 `VL` 覆盖 (`src/ui/library.rs`, `src/ui/panels/sidebar.rs`)**：重构 `ModelTags::sidebar_badge_with_fallback()`，优先展示量化精度（`Q4_K_XL` / `UD-Q4_K_XL` / `IQ3_XXS` 等，并通过徽标配色区分视觉/代码/推理能力，不再因为挂了 `mmproj` 而一律显示 `VL`）；扩展 `extract_quant_tag()` 支持全系 `UD-*`、`Q4_K`、`IQ4_S`、`F32` 等量化命名，文件名缺失量化时自动回退读取 GGUF 头部 `general.file_type`，并补充悬停明细提示。

#### 新增与改进 (Added & Improved)
- **拆巨型 UI 文件至千行以内子模块 (`src/ui/panels/`, `src/ui/tune/`)**：将原 `src/ui/panels.rs`（4816 行）拆分为 8 个职责清晰的子模块（`mod.rs`、`bg_results.rs`、`sidebar.rs`、`sidebar_actions.rs`、`script_detail.rs`、`model_detail.rs`、`model_form.rs`、`actions.rs`），将原 `src/ui/tune.rs`（4420 行）拆分为 7 个子模块（`mod.rs`、`comfy.rs`、`model_strata.rs`、`model_llama.rs`、`strata_script.rs`、`strata_config.rs`、`llama_script.rs`），每个文件均 `< 1000` 行。
- **调参逻辑下沉去重 (`src/script/tune.rs`, `src/ui/tune/`)**：将场景预设（`StrataScenePreset` / `LlamaScenePreset`）以及脚本/模型库参数互转与同步函数统一下沉至 `src/script/tune.rs`，UI 层只负责渲染，并抽取共用 `render_vram_estimate_row()` 消除 3 处重复显存预估渲染。
- **精简多语言为简体中文 + 英文 (`src/i18n/`)**：移除手工同步成本高的 `zh_tw`、`ja`、`ko` 译文表与枚举分支（旧 `config.json` 中繁体配置平滑映射为简体中文），全量同步 `en.rs`（1153 条，0 缺失、0 重复、0 占位符错配）。
- **跨引擎重复伴随文件检测与一键统一 (`src/script/tune.rs`, `src/ui/library.rs`)**：「检测重复伴随」现同时扫描模型库与 Strata JSON 运行配置中的伴随文件，点击「统一指向首个」同步改写 `models.json` 与 Strata JSON（含 `own_gguf_files.mmproj`）。
- **残留 `.part` / `.download` 清理预览与勾选确认 (`src/main.rs`, `src/ui/library.rs`, `src/ui/panels/bg_results.rs`)**：「清理残留」改为先后台扫描并展示可勾选的文件清单（支持全选/取消全选/打开所在位置），确认后再删除选中临时文件。

### English

#### Fixed
- **Fixed sidebar quant badges being masked by `VL` (`src/ui/library.rs`, `src/ui/panels/sidebar.rs`)**: Refactored `ModelTags::sidebar_badge_with_fallback()` to prioritize quantization tags (`Q4_K_XL`, `UD-Q4_K_XL`, `IQ3_XXS`, etc.) while color-coding capability categories, expanded `extract_quant_tag()` for `UD-*` and additional quant names, added GGUF header `general.file_type` fallback, and added hover metadata tooltips.

#### Added & Improved
- **Split giant UI files into `< 1000`-line submodules (`src/ui/panels/`, `src/ui/tune/`)**: Modularized `src/ui/panels.rs` (4,816 lines) into 8 focused submodules and `src/ui/tune.rs` (4,420 lines) into 7 submodules, with every file strictly under 1,000 lines.
- **Deduplicated tuning logic (`src/script/tune.rs`, `src/ui/tune/`)**: Moved scene presets (`StrataScenePreset`, `LlamaScenePreset`) and script/library parameter conversion & sync helpers down to `src/script/tune.rs`, leaving the UI layer focused on rendering, and consolidated VRAM estimate rows into `render_vram_estimate_row()`.
- **Simplified i18n to Simplified Chinese + English (`src/i18n/`)**: Removed `zh_tw`, `ja`, and `ko` translation tables and enum variants (mapping legacy Traditional Chinese configs gracefully to Simplified Chinese), keeping `en.rs` 100% synchronized (1,153 entries, 0 missing/duplicates/placeholder mismatches).
- **Cross-engine duplicate companion unify (`src/script/tune.rs`, `src/ui/library.rs`)**: Extended duplicate companion detection and one-click unify to cover both Model Library entries and Strata JSON configs (syncing `own_gguf_files.mmproj`).
- **Leftover `.part` / `.download` preview & checkbox cleanup (`src/main.rs`, `src/ui/library.rs`, `src/ui/panels/bg_results.rs`)**: Changed leftover cleanup to scan first and present a reviewable checkbox list before deleting selected temp files.

---

## [v1.3.32] - 2026-12-08

### 简体中文

#### 新增与改进 (Added & Improved)
- **Strata JSON 深度健康体检**：扩展 `check_script_health()` 自动校验 Strata 运行配置 JSON 内部启用的主模型、PLE、MTP（跳过 `qwen4_mtp_mode=off`）、DFlash2、N-gram、视觉（跳过 `ui_vision_enabled=false`）与 Tokenizer 路径，缺失组件同步在侧边栏「⚠ 失效脚本」、详情页告警横幅与启动前拦截中透出，并新增单元测试覆盖。
- **`.part` 与 Strata `.download` 残留一键后台清理**：扩展断点扫描支持 4 层目录深度及 Strata 准备阶段残留的 `*.gguf.download` / `*.strata.download` / `*.bin.download` 文件（同时覆盖下载目录、常用模型目录与模型所在目录）；清理流程迁至后台线程不阻塞 UI，并在模型库工具栏新增直达「清理残留」入口。
- **重复伴随文件检测与一键统一引用**：模型库新增「检测重复伴随」后台体检，按文件体积与首尾 64 KiB 内容指纹识别内容完全一致的重复视觉/伴随副本，展示可节省空间与涉及模型，支持一键「统一指向首个」更新全部模型引用（不静默删除磁盘文件）。
- **模型库存储概览与筛选体验优化**：模型库顶部容量摘要新增「共享伴随 ×N」与「重复伴随 ×M · 可省 X」微标；侧边栏勾选「⚠ 失效脚本」时自动隐藏健康的模型库条目，聚焦待修复脚本。

#### 修复 (Fixed)
- **修复伴随目录体积误显示为 4 KB**：`file_size_cached()` 针对 `mtp-rt-blk40/` 等目录改为累加直接子文件真实字节数，不再错误显示目录 inode 大小。
- **修复缓存未即时失效问题**：保存 Strata 视觉/高级配置、重新指定 Strata JSON 以及为模型选择新视觉文件后立即失效脚本健康缓存与文件存在性缓存。
- **多语言同步**：补齐简体中文、繁体中文、英文、日文、韩文全部新增界面文案（1140 条，0 缺失、0 重复）。

### English

#### Added & Improved
- **Deep Strata JSON Health Check**: Extended `check_script_health()` to validate active model, PLE, MTP (skipping `qwen4_mtp_mode=off`), DFlash2, N-gram, vision (skipping `ui_vision_enabled=false`), and Tokenizer paths inside Strata JSON configs, surfacing missing components in the sidebar broken-script filter, detail banner, and pre-launch guard.
- **Background `.part` & Strata `.download` Leftover Cleanup**: Expanded leftover file scanning to depth 4 and added support for Strata `*.gguf.download`, `*.strata.download`, and `*.bin.download` files across download, registered, and model parent directories; moved scanning/cleanup to a background thread with a direct toolbar button.
- **Duplicate Companion Detection & One-Click Unify**: Added background duplicate-companion detection using exact size + 64 KiB head/tail fingerprinting to identify identical redundant vision/companion files, display reclaimable space, and unify all model references to the canonical path in one click (without deleting files on disk).
- **Model Library Summary & Filter Polish**: Added inline shared/duplicate companion badges to the Model Library storage summary and hid healthy Model Library items when the sidebar broken-scripts filter is active.

#### Fixed
- **Fixed Directory Size Display**: Updated `file_size_cached()` to sum direct child file sizes for directories like `mtp-rt-blk40/` instead of displaying a bogus 4 KB directory inode size.
- **Fixed Stale Cache Invalidation**: Immediately invalidate script health and file-exists caches after saving Strata vision/extra configs, re-pointing Strata JSON, or picking a new mmproj file.
- **i18n Sync**: Synchronized all 24 new UI strings across `en`, `zh_tw`, `ja`, and `ko` (1,140 entries total, 0 missing, 0 duplicates).

---

## [v1.3.31] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.3.30` 全平台 GitHub Actions 编译失败 (`src/ui/library.rs`)**：将共享伴随文件面板误调用的未定义函数 `reveal_in_file_manager` 修正为 `script::reveal_file` 并反馈状态提示。
- **修复 Strata 0.2.29 目录式 MTP (`mtp-rt-blk40/`) 被误报「⚠ 缺失」 (`src/ui/helpers.rs`, `src/ui/tune.rs`)**：新增兼容文件与目录的 `path_exists_cached()`，用于校验 `qwen4_mtp` 与 `tokenizer` 路径，真实存在的 `mtp-rt-blk40/` 目录不再误显红色告警。

#### 新增与改进 (Added & Improved)
- **深度适配 Strata 0.2.29 GSQ-RCO 实际配置格式 (`src/script/tune.rs`, `src/ui/tune.rs`)**：
  - `save_strata_vision_to_config` 在保存 `vision.mmproj` 时同步更新 `own_gguf_files.mmproj`，防止用户已指定自定义视觉文件（如 `mmproj-Qwen4-35B-A3B-BF16.gguf`）后 Strata 仍重复下载 `mmproj-BF16.gguf`。
  - `StrataConfigExtra` 与 Strata 运行配置高级参数区新增 **`qwen4_mtp_spec`**（MTP 投机步数，默认提示 `3`），`vram_reserve_mib` 兼容读写 CLI `--vram-reserve-mib` 并同步写入 `user_args`；`load_strata_config_companions` 补齐 `--native` 与 `own_gguf_files.shard1` 主模型识别。
  - `qwen4_mtp` 行新增 **「选目录…」** 按钮，同时支持选择 `.strata` 文件或 `mtp-rt-*` 运行时目录。
- **伴随扫描与目录过滤增强 (`src/script/mod.rs`)**：`find_model_companions` 自动识别 `mtp-rt-*` 运行时 MTP 目录（校验含 `experts.bin`/`dense.bin`/`draft_vocab.bin`）；`is_auxiliary_model_file` 跳过 Strata `prepared/` 下的 `trunk40-*.gguf` 内部拆分文件，避免扫目录误当独立模型入库。
- **四语言 i18n 100% 同步 (`src/i18n/{en,zh_tw,ja,ko}.rs`)**（1116 条零缺失、零重复、零占位符错配）及新增 `test_strata_0229_gsq_rco_config_and_mtp_rt_dir` 单元测试。

### English

#### Fixed
- **Fixed `v1.3.30` cross-platform GitHub Actions build failure (`src/ui/library.rs`)**: Replaced undefined `reveal_in_file_manager` with `script::reveal_file` in the shared companions panel.
- **Fixed false-positive missing warning on Strata 0.2.29 directory-based MTP (`mtp-rt-blk40/`) (`src/ui/helpers.rs`, `src/ui/tune.rs`)**: Added `path_exists_cached()` (checking files and directories) for `qwen4_mtp` and `tokenizer`.

#### Added & Improved
- **Full adaptation to real Strata 0.2.29 GSQ-RCO JSON configs (`src/script/tune.rs`, `src/ui/tune.rs`)**:
  - `save_strata_vision_to_config` now also syncs `own_gguf_files.mmproj` when present so Strata does not re-download `mmproj-BF16.gguf` after pointing vision to an existing file.
  - Added `qwen4_mtp_spec` support in `StrataConfigExtra` and UI, synced `--vram-reserve-mib` in `user_args`, and added `--native` / `own_gguf_files.shard1` fallback in `load_strata_config_companions`.
  - Added a **Folder...** picker button next to `qwen4_mtp` to select either `.strata` files or `mtp-rt-*` directories.
- **Companion & scan improvements (`src/script/mod.rs`)**: Auto-detect `mtp-rt-*` runtime MTP directories in `find_model_companions` and skip Strata internal `trunk40-*.gguf` files in `is_auxiliary_model_file`.
- **100% 4-language i18n sync (`src/i18n/{en,zh_tw,ja,ko}.rs`)** (1116 keys) and added `test_strata_0229_gsq_rco_config_and_mtp_rt_dir`.

---

## [v1.3.30] - 2026-12-08

### 简体中文

#### 新增与改进 (Added & Improved)
- **跟进 Strata 0.2.29（适配阿里 Qwen 官方新版 MTP 草稿层与可选 DFlash2 投机采样器） (`src/script/mod.rs`, `src/script/tune.rs`, `src/ui/tune.rs`, `src/ui/panels.rs`)**：
  - `is_auxiliary_model_file` 与 `find_model_companions` 新增识别 `dflash` / `dflash2` 草稿模型权重（含 `dflash/`、`dflash2/`、`draft/` 子目录），导入文件夹时自动跳过避免误当主模型入库。
  - `StrataConfigExtra` 与 Strata 运行配置高级参数区新增 **`--dflash`**（DFlash2 草稿权重路径，支持浏览/清除/存在性校验/自动扫描补全）、**`--draft-conf`**（置信阈值，推荐 `0.35`）与 **`--draft-cap`**（草稿窗口上限，默认 `6`），顶层 `drafting` 支持任意 Strata 配置直接写入 `mtp` / `dflash2` / `auto` / `off`。
  - 模型库与脚本调参页的 Strata 场景预设更新 **「Qwen4-35B 推荐」**（阿里官方新版 MTP）并新增 **「Qwen4 DFlash2 加速」** 一键预设。
- **多模型共享伴随文件可视化（视觉 / MTP / DFlash2 / 分片 / PLE / N-gram） (`src/ui/library.rs`)**：
  - 模型库顶部新增可折叠 **「共享伴随文件 (N)」** 面板，汇总列出所有被 2 个及以上模型共用的视觉、MTP、DFlash2、`--shard`、PLE 与 N-gram 文件（含类型微标、体积、共享模型清单与一键「打开所在位置」）。
  - 每张模型卡片的视觉行与伴随组件徽标旁自动标注 **`共享 ×N`**（悬停显示全部共享模型名），并采用零磁盘 IO 路径归一化（`fast_path_key`）避免界面卡顿。
- **侧边栏一键筛选失效脚本 (`src/main.rs`, `src/ui/panels.rs`)**：
  - 左侧边栏 **`⚠ 失效脚本 (N)`** 升级为可点击筛选开关，点击即可切换「仅看失效脚本」，失效项归零时自动退出筛选。
- **四语言 i18n 100% 同步 (`src/i18n/{en,zh_tw,ja,ko}.rs`)**（1112 条零缺失、零重复、零占位符错配）。

### English

#### Added & Improved
- **Strata 0.2.29 support (official Qwen new MTP draft layer & opt-in DFlash2 speculative sampler) (`src/script/mod.rs`, `src/script/tune.rs`, `src/ui/tune.rs`, `src/ui/panels.rs`)**:
  - Extended `is_auxiliary_model_file` and `find_model_companions` to recognize `dflash` / `dflash2` draft weights (including `dflash/`, `dflash2/`, `draft/` subdirectories) so folder scans never import them as standalone models.
  - Added `--dflash`, `--draft-conf` (recommended `0.35`), and `--draft-cap` (default `6`) to `StrataConfigExtra` and the Strata runtime config UI (with Browse, Clear, existence check, and Auto-scan fill); top-level `drafting` now supports `mtp` / `dflash2` / `auto` / `off` cleanly.
  - Updated **Qwen4-35B Recommended** preset to official MTP and added a **Qwen4 DFlash2 Boost** preset in both Model Library and Script Tuning tabs.
- **Multi-model shared companion file visibility (Vision / MTP / DFlash2 / Shard / PLE / N-gram) (`src/ui/library.rs`)**:
  - Added a collapsible **Shared Companion Files (N)** summary panel in the Model Library listing every companion file referenced by 2+ models with type chip, size, sharing model list, and Reveal in File Manager button.
  - Added **`Shared ×N`** badges on model cards next to shared vision and companion chips using zero-IO path normalization (`fast_path_key`).
- **One-click broken-script filter in sidebar (`src/main.rs`, `src/ui/panels.rs`)**:
  - Upgraded **`⚠ Broken Scripts (N)`** to an interactive filter pill that toggles showing broken scripts only.
- **100% 4-language i18n sync (`src/i18n/{en,zh_tw,ja,ko}.rs`)** (1112 keys, zero missing/duplicates/placeholder mismatches).

---

## [v1.3.29] - 2026-12-08

### 简体中文

#### 新增与改进 (Added & Improved)
- **自动检测失效脚本与启动前预检 (`src/ui/helpers.rs`, `src/ui/panels.rs`)**：
  - 新增后台异步缓存的 `script_health_cached` 与同步 `check_script_health`，自动巡检脚本本体、主模型文件、Strata `--config` 运行配置 JSON、`llama.cpp` 启用中的 `--mmproj` 与 `--shard` 路径是否存在（零 UI 线程磁盘阻塞）。
  - 左侧边栏自动汇总展示红色 **`⚠ 失效脚本 (N)`** 微标，失效脚本条目以红点与 `⚠ :端口` 高亮并悬停显示缺失详情；脚本详情页顶部显示红色失效横幅并提供 **「去调参修复」** 快捷跳转。
  - 在侧边栏右键启动、详情页「▶ 启动」与「切换到此」三处入口均加入启动前预检，脚本引用失效时直接拦截并提示缺失原因，不再先停掉其它健康运行中的模型。
- **调参页 UI 分层更合理 (`src/ui/tune.rs`)**：
  - 模型库 `llama.cpp` 调参页将低频参数（Prompt 缓存、缓存位移复用、上下文滚动、多卡切分、主卡、API Key 与 `--no-mmap`/`--mlock`/`--no-warmup`）收拢至 **「高级缓存 / 多卡与内存开关」** 折叠面板（有配置值时自动展开），核心参数与操作按钮更紧凑易用。
- **Strata 脚本调参页新增一键「同步到模型库」 (`src/ui/tune.rs`)**：
  - 按模型路径或名称自动匹配模型库已有条目，支持一键将 Strata 脚本调好的启动参数回写到模型库；保存脚本参数后同步刷新脚本健康缓存。
- **四语言 i18n 100% 同步 (`src/i18n/{en,zh_tw,ja,ko}.rs`)**（1100 条零缺失、零重复、零占位符错配）。

### English

#### Added & Improved
- **Automatic broken-script detection & pre-launch validation (`src/ui/helpers.rs`, `src/ui/panels.rs`)**:
  - Added background-cached `script_health_cached` and `check_script_health` to automatically detect missing script files, model files, Strata `--config` JSON files, and active llama.cpp `--mmproj` / `--shard` references without blocking the UI thread.
  - Sidebar displays a red **`⚠ Broken Scripts (N)`** summary chip and flags affected scripts with a red dot, `⚠ :port`, and hover tooltip; the Script Detail view shows an actionable banner with a **Fix in Tune** shortcut.
  - Added pre-launch health checks across context-menu start, Detail Start, and Switch-to actions so broken scripts fail fast without stopping healthy running models.
- **Cleaner, better-organized tuning UI (`src/ui/tune.rs`)**:
  - Grouped secondary llama.cpp parameters (Prompt cache, cache reuse, context shift, multi-GPU split/main-gpu, API key, and memory flags) into a collapsible **Advanced Cache / Multi-GPU & Memory** section (auto-expanded when any value is set).
- **One-click Sync to Model Library in Strata Script Tuning (`src/ui/tune.rs`)**:
  - Automatically matches Strata scripts to Model Library entries by path or name and lets users sync tuned parameters back with one click; invalidates script health cache on save.
- **100% 4-language i18n sync (`src/i18n/{en,zh_tw,ja,ko}.rs`)** (1100 keys, zero missing/duplicates/placeholder mismatches).

---

## [v1.3.28] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复伴随文件失效时启动先停掉健康运行模型的问题 (`src/main.rs`)**：
  - 在 `spawn_model_start` 停止其它同组运行中模型前，新增对已配置 `--mmproj`、`--shard`（llama.cpp）、`--ple-gguf` 与 `--ngram`（Strata）路径的存在性预检；若伴随文件已移动或删除，直接拦截启动并给出明确修复指引，不再误停当前正常运行的模型。
- **修复 llama.cpp 直启参数未裁剪 `--mmproj` 首尾空白 (`src/script/launch.rs`)**：
  - `build_llama_direct_args` 对 `model.mmproj` 执行 `.trim()` 后再写入命令行参数，防止粘贴路径带空格/换行导致加载失败。

#### 新增与改进 (Added & Improved)
- **脚本调参页支持直接「存为预设」 (`src/ui/tune.rs`)**：
  - `llama.cpp` 与 `Strata` 脚本调参页的「自定义预设」栏均新增 **「存为预设」** 菜单，可直接把当前脚本调好的参数保存为可跨模型复用的自定义预设（自动剥离视觉与伴随分片路径），与模型库共享预设列表。
- **llama.cpp 脚本调参页新增一键「同步到模型库」 (`src/ui/tune.rs`)**：
  - 当脚本内主模型路径与模型库中已有模型匹配时，调参页底部自动显示 **「同步到模型库」** 按钮，可一键把脚本中调好的参数（含 `--shard` 与已启用的 `--mmproj`）回写到模型库条目，打通脚本与模型库的参数闭环。
- **四语言 i18n 100% 同步 (`src/i18n/{en,zh_tw,ja,ko}.rs`)**（1091 条零缺失、零重复、零占位符错配）。

### English

#### Fixed
- **Prevented stopping healthy running models when companion files are missing (`src/main.rs`)**:
  - Added pre-launch file existence checks in `spawn_model_start` for configured `--mmproj`, `--shard` (llama.cpp), `--ple-gguf`, and `--ngram` (Strata) paths before stopping any running models, returning actionable error messages immediately.
- **Trimmed whitespace on `--mmproj` path in `build_llama_direct_args` (`src/script/launch.rs`)**:
  - Ensured leading/trailing whitespace in `model.mmproj` is trimmed before passing to `llama-server`.

#### Added & Improved
- **Save-as-Preset directly from Script Tuning tabs (`src/ui/tune.rs`)**:
  - Both `llama.cpp` and `Strata` script tuning tabs now include a **Save as Preset** menu to persist current script parameters as reusable cross-model custom presets (stripping vision/companion paths) shared with the Model Library.
- **One-click Sync to Model Library in llama.cpp Script Tuning (`src/ui/tune.rs`)**:
  - When a script's model path matches an entry in the Model Library, a **Sync to Model Library** button appears to write tuned parameters (including `--shard` and active `--mmproj`) back to the library entry.
- **100% 4-language i18n sync (`src/i18n/{en,zh_tw,ja,ko}.rs`)** (1091 keys, zero missing/duplicates/placeholder mismatches).

---

## [v1.3.27] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.3.26` GitHub Actions Clippy 报错 (`src/ui/tune.rs`)**：
  - 为 `script_model_path_cached` 内的 `HashMap<PathBuf, (Instant, Option<String>)>` 提取类型别名 `ScriptPathCache`，修复 macOS / Linux `cargo clippy --locked --all-targets -- -D warnings` 的 `clippy::type_complexity` 报错。
- **修复全库重扫未清理失效伴随文件引用的问题 (`src/ui/library.rs`)**：
  - 抽取统一逻辑 `rescan_model_companions`，重扫时若 Strata 的 `ple_gguf` / `ngram` 或 llama.cpp 的 `--shard` 指向已移动/删除的文件，优先重新匹配同目录新文件，找不到时自动清理失效路径并计入清理数。

#### 新增与改进 (Added & Improved)
- **脚本调参页支持复用模型库自定义预设 (`src/ui/tune.rs`)**：
  - `llama.cpp` 脚本调参页与 `Strata` 脚本调参页在「场景预设」下方同步显示模型库已保存的同引擎「自定义预设」，点击即可一键套用（自动保留当前脚本的 `--mmproj` 视觉与 `--shard` 伴随文件路径）。
- **模型库批量操作新增「批量重扫伴随」 (`src/ui/library.rs`)**：
  - 在模型库「批量操作」工具栏新增 **「批量重扫伴随」** 按钮，支持仅对勾选的模型重扫同目录视觉与伴随分片（`mmproj` / `--shard` / `--ple-gguf` / `--ngram`）并清理失效引用。
- **四语言 i18n 100% 同步 (`src/i18n/{en,zh_tw,ja,ko}.rs`)**（1084 条零缺失、零重复、零占位符错配）。

### English

#### Fixed
- **Fixed `v1.3.26` GitHub Actions Clippy failure (`src/ui/tune.rs`)**:
  - Extracted `type ScriptPathCache = HashMap<std::path::PathBuf, (Instant, Option<String>)>` in `script_model_path_cached` to resolve `-D clippy::type_complexity` on macOS and Linux CI.
- **Fixed stale companion file references not being cleared during rescan (`src/ui/library.rs`)**:
  - Unified companion rescanning in `rescan_model_companions` so missing `ple_gguf`, `ngram`, and `--shard` paths are either relinked to newly discovered files or cleared cleanly.

#### Added & Improved
- **Custom preset reuse in script tuning tabs (`src/ui/tune.rs`)**:
  - Both `llama.cpp` and `Strata` script tuning tabs now show saved same-engine custom presets from the Model Library below Scene Presets for one-click application (preserving the script's own `--mmproj` and `--shard` paths).
- **Batch Rescan Companions in Model Library (`src/ui/library.rs`)**:
  - Added a **Batch Rescan Companions** button to the Model Library batch toolbar to rescan `mmproj` / `--shard` / `--ple-gguf` / `--ngram` and clean stale references for checked models only.
- **100% 4-language i18n sync (`src/i18n/{en,zh_tw,ja,ko}.rs`)** (1084 keys, zero missing/duplicates/placeholder mismatches).

---

## [v1.3.26] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.3.25` GitHub Actions 编译错误 (`src/script/tests.rs`)**：
  - `test_direct_args_shard_mtp_and_strata_companions` 中 `launch::build_strata_direct_args(&ms, "8081")` 补齐第 3 参数 `false`（`lan` 标志），修复三平台测试编译 `E0061` 报错。
- **修复模型详情页顶部仍对已挂载 `--shard` 的 Qwen4 分片模型误报红色缺分片 (`src/ui/panels.rs`)**：
  - 详情页顶部摘要在 `missing.len() == 1 && model_has_external_shard(&m)` 时改为显示绿色 **`--shard 已挂载 ✓`** 与说明文字，与模型库卡片和下方 `--shard` 区保持一致。
- **修复「复制参数自…」跨模型串用伴随文件路径 (`src/ui/panels.rs`)**：
  - 使用模型详情页「复制参数自…」从同引擎其它模型复制参数时，自动保留当前模型自身的 `shard`、`ple_gguf`、`ngram` 路径，防止把 Qwen4 的伴随分片路径误复制到其它模型导致加载失败。

#### 新增与改进 (Added & Improved)
- **模型库批量操作新增「批量套用预设」 (`src/ui/library.rs`)**：
  - 在模型库「批量操作」工具栏新增 **「批量套用预设」** 菜单，可一键将已保存的自定义预设批量套用到全部已勾选的同引擎模型（自动跳过不同引擎模型并保留每个模型各自的 `--shard` / `--ple-gguf` / `--ngram` 伴随路径）。
- **模型详情页路径行新增一键「打开所在位置」 (`src/ui/panels.rs`)**：
  - 在模型详情页「模型路径」旁新增 **「打开所在位置」** 按钮，点击即可在系统文件管理器中高亮定位主模型文件，方便检查同目录 `ngram/` 或 `mmproj` 布局。
- **四语言 i18n 100% 同步 (`src/i18n/{en,zh_tw,ja,ko}.rs`)**（1079 条零缺失、零重复、零占位符错配）。

### English

#### Fixed
- **Fixed `v1.3.25` GitHub Actions compile error (`src/script/tests.rs`)**:
  - Passed the missing 3rd `lan: bool` argument (`false`) to `launch::build_strata_direct_args(&ms, "8081", false)` in `test_direct_args_shard_mtp_and_strata_companions` (`E0061`).
- **Fixed false red missing-shard banner at the top of Model Detail when `--shard` is mounted (`src/ui/panels.rs`)**:
  - Displays a green **`--shard mounted ✓`** chip instead of the red incomplete-shard warning when `missing.len() == 1 && model_has_external_shard(&m)`.
- **Fixed "Copy params from..." leaking companion file paths across models (`src/ui/panels.rs`)**:
  - Preserved the current model's own `shard`, `ple_gguf`, and `ngram` paths when copying parameters from a peer model.

#### Added & Improved
- **Batch "Apply Preset" in Model Library (`src/ui/library.rs`)**:
  - Added an **Apply Preset** menu to the Model Library batch toolbar to apply any saved custom preset across all checked same-engine models while preserving each model's own companion paths (`shard` / `ple_gguf` / `ngram`).
- **One-click "Reveal in file manager" on Model Detail path row (`src/ui/panels.rs`)**:
  - Added a **Reveal in file manager** button next to the Model Path input for quick inspection of sibling `ngram/` and `mmproj` files.
- **100% 4-language i18n parity (`src/i18n/{en,zh_tw,ja,ko}.rs`)** (1079 keys).

---

## [v1.3.25] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.3.24` GitHub Actions Clippy `-D warnings` 告警**：
  - `src/model_store.rs`、`src/ui/library.rs`、`src/ui/panels.rs`：将 `let mut params = ModelParams::default();` 后逐项赋值的写法统一重构为结构体字面量 + `..Default::default()`，彻底消除 `clippy::field_reassign_with_default`。
  - `src/script/mod.rs`：将 `find_model_companions()` 中不再复用的 `std::fs::read_dir(&p)` 改为 `std::fs::read_dir(p)`，消除 `clippy::needless_borrows_for_generic_args`。
  - `src/ui/helpers.rs`：`file_size_cached()` 使用 `map_or(0, |m| m.len())` 精简表达。

#### 新增与改进 (Added & Improved)
- **模型详情页一键「自动扫描」伴随文件 (`src/ui/panels.rs`)**：
  - 在模型详情页 `--shard` 行新增 **「自动扫描」** 按钮：针对先入库主模型、后续才补下载 `ngram/` 或 `mmproj` 的场景，一键扫描同目录及子/父级 `ngram/` 目录并自动绑定保存。
- **模型库批量重扫同步关联伴随分片 (`src/ui/library.rs`)**：
  - 升级模型库「重扫同目录视觉」操作，同时为所有 `llama.cpp` 模型自动补全 `--shard`（`ngram`）、为 Strata 模型自动补全 `--ple-gguf` / `--ngram`，并在状态栏汇总展示关联数量。
- **四语言 i18n 100% 同步 (`src/i18n/{en,zh_tw,ja,ko}.rs`)**（1075 条零缺失）。

### English

#### Fixed
- **Fixed `v1.3.24` GitHub Actions Clippy `-D warnings` errors**:
  - `src/model_store.rs`, `src/ui/library.rs`, `src/ui/panels.rs`: Refactored `ModelParams::default()` + field reassignment into struct literals with `..Default::default()` to resolve `clippy::field_reassign_with_default`.
  - `src/script/mod.rs`: Changed `std::fs::read_dir(&p)` to `std::fs::read_dir(p)` where `p` is not reused (`clippy::needless_borrows_for_generic_args`).
  - `src/ui/helpers.rs`: Simplified `file_size_cached()` with `map_or(0, |m| m.len())`.

#### Added & Improved
- **One-click "Auto-Scan" companion button in Model Detail (`src/ui/panels.rs`)**:
  - Added an **Auto-Scan** button next to `--shard` in Model Detail to re-scan the model directory and `ngram/` subdirectories for newly downloaded `ngram` / `mmproj` files and bind them immediately.
- **Library batch rescan now also binds companion shards (`src/ui/library.rs`)**:
  - Extended the Model Library vision rescan action to also auto-bind `--shard` (`llama.cpp`) and `--ple-gguf` / `--ngram` (Strata) across all stored models.
- **100% 4-language i18n parity (`src/i18n/{en,zh_tw,ja,ko}.rs`)** (1075 keys).

---

## [v1.3.24] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.3.23` GitHub Actions 编译错误（4 处）**：
  - `src/model_store.rs`：`ModelStore::remove_preset()` 返回值类型修正为 `bool`（原返回 `()` 导致调用处与单测类型不匹配）。
  - `src/main.rs`：`App.quick_chat_busy` 字段类型修正为 `bool`（原声明为 `Arc<AtomicBool>` 与 `panels.rs` 的布尔读写不匹配）。
  - `src/ui/tune.rs`：修复 Strata 高级配置「自动扫描补全」调用 `script::find_model_companions(&mp)` 的参数类型与字段名（`comps.mtp` / `comps.tokenizer`，均为 `Option<String>`）。
  - `src/script/tests.rs`：修复 `test_find_companions_in_ngram_subdir` 传参为 `&str` 并对齐 `Option<&str>` 断言。

#### 新增与改进 (Added & Improved)
- **模型详情页右侧直设 `--shard` 与 Qwen4 N-gram 缺失分片引导 (`src/ui/panels.rs`、`src/script/mod.rs`)**：
  - 在模型详情页「视觉文件 (mmproj)」下方直接新增 **「伴随分片 / N-gram (--shard)」** 输入框、**「浏览…」** 与 **「清除」** 按钮；同时实时展示分片状态：若为 `00001-of-00002` 仅缺 1 个分片（如 HuggingFace `ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF` 的 N-gram 分片），直接给出琥珀色提示与一键 **「指定 --shard…」** 按钮，挂载后显示绿色 **`--shard 已挂载 ✓`**，无需手动硬链接 `00002`。
  - `find_model_companions()` 扩展兼容父目录 `ngram/` / `ngrm/` 布局（适配 HuggingFace 仓库把量化权重放在子目录、把 `ngram/` 放在仓库根目录的目录结构）。
- **脚本详情页一键「转入模型库」(`src/ui/panels.rs`)**：
  - 为 `llama.cpp` 与 Strata 脚本新增 **「转入模型库」** 按钮，自动提取脚本中的主模型路径、视觉文件、`--shard`、`--spec-type` / `--spec-draft-n-max`、`--ple-gguf` / `--ngram` 及全部调优参数并导入 `models.json`，直接切换至新建的模型库条目。
- **实时显存预估计入伴随文件与 MTP 显存 (`src/ui/helpers.rs`、`src/ui/tune.rs`)**：
  - 新增 10 秒 TTL 缓存 `file_size_cached()`，在 llama.cpp / Strata 模型调参页与 llama.cpp 脚本调参页的实时显存预估中自动计入已挂载的 `--mmproj`、`--shard`、`--ple-gguf`、`--ngram` 体积及 `draft-mtp`（约 520 MiB）。
- **快速测试对话体验增强 (`src/script/metrics.rs`、`src/ui/panels.rs`)**：
  - 新增 `max_tokens` 档位切换（`64` / `128` / `256`）以及 **「复制回复」** / **「清空」** 快捷按钮。
- **单元测试与多行续行回归覆盖 (`src/script/tests.rs`)**：
  - 新增多行 `^` 续行 `.bat` 追加 `--jinja` / `--cache-reuse 256` 续行符完整性断言，以及父目录 `ngram/` 自动发现单测。

### English

#### Fixed
- **Fixed 4 `v1.3.23` GitHub Actions compilation errors**:
  - `src/model_store.rs`: Changed `ModelStore::remove_preset()` return type to `bool`.
  - `src/main.rs`: Changed `App.quick_chat_busy` from `Arc<AtomicBool>` to `bool` to match UI-thread usage in `src/ui/panels.rs`.
  - `src/ui/tune.rs`: Fixed `auto_scan_extra` to pass `&str` to `script::find_model_companions(&mp)` and use `comps.mtp` / `comps.tokenizer`.
  - `src/script/tests.rs`: Fixed `test_find_companions_in_ngram_subdir` argument and assertion types.

#### Added & Improved
- **Direct `--shard` picker & missing-shard guidance in right-hand Model Detail (`src/ui/panels.rs`, `src/script/mod.rs`)**:
  - Added a dedicated **Companion Shard / N-gram (--shard)** row with **Browse…** / **Clear** directly below `mmproj` in Model Detail, plus live shard-status guidance with a one-click **Pick --shard…** button when 1 shard (e.g. `00002` in `ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF`) is missing—no manual hardlink required.
  - Extended `find_model_companions()` to also check parent-level `ngram/` / `ngrm/` directories for HuggingFace repo layouts with quantized weights in subfolders.
- **One-click "Import to Library" on Script Detail (`src/ui/panels.rs`)**:
  - Extracts primary model path, `mmproj`, `--shard`, `--spec-type`, `--spec-draft-n-max`, `--ple-gguf` / `--ngram`, and tuning parameters from `llama.cpp` / Strata scripts directly into `models.json`.
- **Companion & MTP VRAM included in live VRAM estimation (`src/ui/helpers.rs`, `src/ui/tune.rs`)**:
  - Added 10s-TTL `file_size_cached()` so live VRAM estimates include mounted `mmproj`, `--shard`, `--ple-gguf`, `--ngram`, and `draft-mtp` (~520 MiB).
- **Quick Chat Test polish (`src/script/metrics.rs`, `src/ui/panels.rs`)**:
  - Added `max_tokens` selector (`64` / `128` / `256`) and **Copy Reply** / **Clear** buttons.

---

## [v1.3.23] - 2026-12-08

### 简体中文

#### 修复 (Fixed)
- **修复 `.bat`/`.sh` 脚本中 `%MMPROJ%` / `%NGRAM%` 等变量引用在调参页识别错误的问题 (`src/script/tune.rs`、`src/ui/tune.rs`)**：
  - `TuneParams::from_content()` 新增 `from_content_in(content, script_dir)`，解析 `--mmproj` 与 `--shard` 时自动调用 `expand_script_vars()` 展开 `set "MMPROJ=..."` / `set "NGRAM=..."` / `export` 与 `%~dp0` 变量，不再显示字面量 `%MMPROJ%` 并误报「视觉文件不存在」。
  - `apply_tune()` 写回 `--mmproj` / `--shard` 时具备变量感知能力：路径未改动时保留脚本原有的 `"%MMPROJ%"` / `"%NGRAM%"` 引用不被硬编码覆盖；路径改动时优先原地更新对应的 `set "VAR=..."` 变量定义。
- **修复 Qwen4 `00001-of-00002` + `--shard` N-gram 伴随分片误判缺分片拦截启动的问题 (`src/ui/helpers.rs`、`src/main.rs`、`src/ui/library.rs`)**：
  - 当模型仅缺 1 个标准分片且已配置有效 `--shard` 伴随分片时，不再拦截启动，并在模型库卡片中以绿色 `--shard 已挂载 ✓` 替代红色缺分片告警。

#### 新增与改进 (Added & Improved)
- **完整补齐 `llama.cpp` 对 Qwen4 的全链路支持（`--shard` + `ngram/` 子目录扫描 + MTP 投机解码）(`src/model_store.rs`、`src/script/mod.rs`、`src/script/launch.rs`、`src/script/tune.rs`、`src/ui/library.rs`、`src/ui/tune.rs`、`src/ui/panels.rs`)**：
  - `find_model_companions()` 扩展扫描 `ngram/`、`ngrm/`、`ple/`、`mtp/`、`companions/` 一级子目录；扫描入库时自动为 `llama.cpp` 模型绑定 `--shard`（指向 `ngram/*.gguf`），为 Strata 模型自动绑定 `--ple-gguf` / `--ngram`。
  - `ModelParams`、`TuneParams`、`build_llama_direct_args()`、`apply_tune()` 与调参页全链路新增 **`--shard`**（伴随分片 / N-gram 权重）、**`--spec-type`**（支持 `draft-mtp` / `ngram-simple` / `ngram-map-k` / `ngram-mod` / `none`）与 **`--spec-draft-n-max`**（投机步数，Qwen4 `draft-mtp` 推荐 `3`）；模型详情页「关联组件」提供一键 **「设为 --shard」**。
- **Strata 高级配置伴随文件选择器与一键自动补全 (`src/ui/tune.rs`、`src/ui/panels.rs`、`src/main.rs`)**：
  - 为 Strata 调参页「高级参数」中的 `qwen4_mtp`、`ple_gguf`、`ngram` 与 `tokenizer` 补齐图形化 **「浏览…」** / **「清除」** 按钮，并新增一键 **「自动扫描补全」**，自动扫描主模型目录及子目录填入未设置的组件路径。
- **Strata 直启伴随权重与双引擎实时显存预估 (`src/model_store.rs`、`src/script/launch.rs`、`src/ui/tune.rs`)**：
  - 模型库 Strata 直启参数 `ModelParams` 新增 `ple_gguf` 与 `ngram` 字段（支持浏览/清除与启动前存在性校验，直启自动拼接 `--ple-gguf` / `--ngram`）。
  - 将实时显存与 KV 缓存交互预估扩展至 **Strata 模型调参页**（GGUF 精确计算，`.strata` 按权重 + 经验 KV 估算）与 **`llama.cpp` 脚本调参页**（10 秒 TTL 缓存主模型路径，零每帧读盘）。
- **内置轻量「快速测试对话」烟雾测试抽屉 (`src/script/metrics.rs`、`src/ui/panels.rs`、`src/main.rs`)**：
  - 在运行中的 `llama.cpp` / Strata 脚本详情页与模型详情页新增可折叠 **「快速测试对话」** 面板，通过零依赖原生 TCP HTTP/1.1 直连 `/v1/chat/completions`（自动携带 Strata Bearer Key），实时展示耗时、输出 token 数、生成速度（t/s）、可折叠思考过程与正文回复。
- **模型库用户自定义调参预设 (`src/model_store.rs`、`src/ui/tune.rs`、`src/ui/panels.rs`)**：
  - `models.json` 新增向后兼容的 `presets` 字段，在模型调参页与模型详情页新增 **「自定义预设」** 工具栏，支持按引擎保存命名预设（自动剥离模型专属伴随路径以防误串）、一键套用与删除。
- **四语言 i18n 100% 同步 (`src/i18n/{en,zh_tw,ja,ko}.rs`)** 与新增单元测试 (`src/script/tests.rs`、`src/model_store.rs`)。

### English

#### Fixed
- **Fixed `%MMPROJ%` / `%NGRAM%` batch variable expansion in `.bat`/`.sh` script parsing (`src/script/tune.rs`, `src/ui/tune.rs`)**:
  - Added `TuneParams::from_content_in(content, script_dir)` so `--mmproj` and `--shard` values expand script variables (`set "MMPROJ=..."`, `set "NGRAM=..."`, `export`, `%~dp0`) instead of showing literal `%MMPROJ%` and triggering false missing-file warnings.
  - Made `apply_tune()` variable-aware for `--mmproj` and `--shard`: preserves `%VAR%` references when unchanged and updates the `set "VAR=..."` definition in place when modified.
- **Fixed false missing-shard launch block for Qwen4 `00001-of-00002` + `--shard` setups (`src/ui/helpers.rs`, `src/main.rs`, `src/ui/library.rs`)**:
  - Models missing 1 shard with a valid `--shard` companion file are no longer blocked at launch and display a green `--shard mounted ✓` badge in the Model Library.

#### Added & Improved
- **Full `llama.cpp` Qwen4 support (`--shard`, `ngram/` subdirectory discovery, and MTP speculative decoding)**:
  - `find_model_companions()` now scans `ngram/`, `ngrm/`, `ple/`, `mtp/`, and `companions/` subdirectories and auto-binds `--shard` (for `llama.cpp`) or `--ple-gguf` / `--ngram` (for Strata) during library scan.
  - Added first-class `--shard`, `--spec-type` (`draft-mtp`, `ngram-simple`, `ngram-map-k`, `ngram-mod`, `none`), and `--spec-draft-n-max` support across `ModelParams`, `TuneParams`, direct launch args, script write-back, and Tune UI, plus one-click **Set as --shard** in Model Detail.
- **Strata Advanced Config companion pickers & one-click Auto-Scan & Fill**:
  - Added graphical **Browse…** / **Clear** buttons for `qwen4_mtp`, `ple_gguf`, `ngram`, and `tokenizer` in Strata Script Tune, plus an **Auto-Scan & Fill** button.
- **Strata direct-launch companion weights & expanded live VRAM estimation**:
  - Added `ple_gguf` and `ngram` fields to `ModelParams` with pre-launch validation and automatic `--ple-gguf` / `--ngram` emission on Strata direct launch.
  - Extended interactive live VRAM estimation to Strata Model Tune and `llama.cpp` Script Tune.
- **Built-in lightweight "Quick Chat Test" drawer (`src/script/metrics.rs`, `src/ui/panels.rs`)**:
  - Added a collapsible smoke-test drawer on running `llama.cpp` / Strata detail views sending a zero-dependency TCP HTTP/1.1 request to `/v1/chat/completions` (auto-attaching Strata Bearer keys) and displaying latency, tokens, tok/s, collapsible reasoning, and reply.
- **Model Library custom tune presets (`src/model_store.rs`, `src/ui/tune.rs`, `src/ui/panels.rs`)**:
  - Added backwards-compatible `presets` storage in `models.json` with Save / Apply / Delete controls per engine while preserving model-specific companion paths.
- **100% 4-language i18n parity (`src/i18n/{en,zh_tw,ja,ko}.rs`)** and expanded unit tests (`src/script/tests.rs`, `src/model_store.rs`).

---

## [v1.3.22] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.3.21` GitHub Actions Clippy 编译错误 (`src/script/tune.rs`)**：移除 `estimate_ctx()` 中冗余的 `as u64` 类型转换（`clippy::unnecessary_cast`），通过 `cargo clippy --locked --all-targets -- -D warnings`。

#### 新增与改进 (Added & Improved)
- **Qwen4 / Strata 伴随组件（`PLE-Q8`、`MTP`、`N-gram`/`ngrm`、`Tokenizer`、`Vision`）全链路识别、防误入库与界面可视化 (`src/script/mod.rs`、`src/script/tune.rs`、`src/ui/helpers.rs`、`src/ui/library.rs`、`src/ui/tune.rs`、`src/ui/panels.rs`)**：
  - 新增 `script::is_auxiliary_model_file()`（覆盖视觉投影与 `PLE` / `MTP` / `ngram` / `ngrm` 伴随权重）并接入目录扫描与拖拽过滤，避免把 Qwen4 辅助文件误当独立对话模型入库。
  - 新增 `script::ModelCompanions`、`find_model_companions()` 与 10 秒 TTL 异步缓存 `model_companions_cached()`，自动探测模型同目录下的 `PLE`、`MTP`、`N-gram` 与 `Tokenizer` 组件，在模型库卡片与模型详情页展示带路径悬停的绿色组件徽标（Strata 模型详情页额外提供一键 **「写入 --ple-gguf」** / **「写入 --ngram」**）。
  - 扩展 `StrataConfigExtra` 与 Strata 运行配置读写逻辑支持 `--ngram` / `ngram` / `qwen4_ngram`；Strata 调参页「高级参数」在检测到任意 Qwen4 组件时自动展开，并在 `qwen4_mtp` / `ple_gguf` / `ngram` / `tokenizer` 旁实时展示绿色 `✓` 或红色 `⚠ 缺失` 状态。
  - 新增 `load_strata_config_companions()` 与异步缓存 `strata_cfg_companions_cached()`，在 Strata 脚本详情页「Strata 配置文件」下方直观列出已关联的 `模型`、`PLE`、`MTP`、`N-gram`、`视觉`、`Tokenizer` 组件及存在状态（保存视觉/高级配置时自动刷新缓存）。
- **调参页实时显存与 KV 缓存交互预估 (`src/script/tune.rs`、`src/ui/tune.rs`)**：
  - 新增 `estimate_vram_usage()` 并接入模型库 `llama.cpp` 调参页，随上下文 `ctx`、KV 量化（`f16`/`q8_0`/`q5_0`/`q4_0`）、并发槽 `parallel` 与统一共享 KV 池实时联动计算「权重 + KV + 运行缓冲」总显存占用，并对比本机显存/统一内存自动标绿/标黄/标红。
- **GGUF 内置聊天模板预览与一键复制 (`src/script/tune.rs`、`src/ui/panels.rs`)**：
  - 扩展 `read_gguf_meta()` 读取 `tokenizer.chat_template` 正文（上限 64 KiB），在模型详情页「GGUF 规格」下方新增可折叠 **「查看聊天模板」** 与 **「复制模板」** 按钮。
- **侧边栏右键菜单快捷标签管理 (`src/ui/panels.rs`)**：
  - 侧边栏模型右键菜单新增 **「标签」** 子菜单，无需切到详情页即可一键为模型勾选或取消已有自定义标签。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 17 条新增译文（共 1007 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 新增 `script::tests::test_qwen4_companions_auxiliary_filter_and_vram_estimate` 单元测试，覆盖 `is_auxiliary_model_file()`、`find_model_companions()`、`StrataConfigExtra.ngram` 往返读写、`load_strata_config_companions()` 及 `estimate_vram_usage()`。

### English

#### Fixed
- **Fixed `v1.3.21` GitHub Actions Clippy error (`src/script/tune.rs`)**: Removed the redundant `as u64` cast in `estimate_ctx()` (`clippy::unnecessary_cast`) to pass `cargo clippy --locked --all-targets -- -D warnings`.

#### Added & Improved
- **Full Qwen4 / Strata companion file (`PLE-Q8`, `MTP`, `N-gram`/`ngrm`, `Tokenizer`, `Vision`) discovery & UI visibility (`src/script/mod.rs`, `src/script/tune.rs`, `src/ui/helpers.rs`, `src/ui/library.rs`, `src/ui/tune.rs`, `src/ui/panels.rs`)**:
  - Added `script::is_auxiliary_model_file()` (covering vision projectors plus `PLE`, `MTP`, `ngram`, and `ngrm` weights) and wired it into folder/drop scanning so companion weights are never mis-imported as standalone chat models.
  - Added `script::ModelCompanions`, `find_model_companions()`, and async 10s-TTL `model_companions_cached()` to detect sibling `PLE`, `MTP`, `N-gram`, and `Tokenizer` assets and display hoverable chips in Model Library cards and Model Detail (plus one-click **"Add --ple-gguf"** / **"Add --ngram"** buttons for Strata models).
  - Extended `StrataConfigExtra` and Strata run-config load/save to support `--ngram` / `ngram` / `qwen4_ngram`; auto-expanded the Strata Advanced Config section whenever Qwen4 companions are present, with inline green `✓` / red `⚠ Missing` indicators beside `qwen4_mtp`, `ple_gguf`, `ngram`, and `tokenizer`.
  - Added `load_strata_config_companions()` and async `strata_cfg_companions_cached()` to display all linked components (`Model`, `PLE`, `MTP`, `N-gram`, `Vision`, `Tokenizer`) and their on-disk status right below the Strata config path in Script Detail.
- **Live interactive VRAM & KV cache estimation (`src/script/tune.rs`, `src/ui/tune.rs`)**:
  - Added `estimate_vram_usage()` in the Model Library `llama.cpp` Tune tab, recalculating weights + KV cache + compute buffer live as `ctx`, KV quant, `parallel`, or `--kv-unified` changes, color-coded against local VRAM / Unified Memory.
- **Built-in GGUF chat template preview & copy (`src/script/tune.rs`, `src/ui/panels.rs`)**:
  - Populated `GgufMeta.chat_template` (up to 64 KiB) in `read_gguf_meta()` and added a collapsible **"View chat template"** viewer with **"Copy template"** in Model Detail.
- **Sidebar right-click quick tag submenu (`src/ui/panels.rs`)**:
  - Added a **"Tags"** submenu in the sidebar model context menu to toggle existing custom tags in one click.
- **5-language i18n parity**: Synced all 17 new strings across `en`, `zh_tw`, `ja`, and `ko` (1007 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Added `script::tests::test_qwen4_companions_auxiliary_filter_and_vram_estimate` covering `is_auxiliary_model_file()`, `find_model_companions()`, `StrataConfigExtra.ngram` round-trip, `load_strata_config_companions()`, and `estimate_vram_usage()`.

---

## [v1.3.21] - 2026-12-07

### 简体中文

#### 新增与改进 (Added & Improved)
- **全面加强 GGUF 模型属性读取与可视化展示 (`src/script/tune.rs`、`src/ui/panels.rs`、`src/ui/library.rs`)**：
  - 扩展 `GgufMeta` 与 `read_gguf_meta()` 单遍流式解析能力，补齐 `u16` / `i32` / `i64` / `f32` / `f64` 读取器，新增提取 `general.name`（官方模型名）、`general.size_label`（参数规模标签，如 `35B-A3B` / `8B`）、`general.file_type`（新增 `gguf_file_type_name()` 完整映射 llama.cpp `LLAMA_FTYPE_*` 至 `Q4_K_M` / `IQ4_XS` / `BF16` / `MXFP4_MOE` 等量化名）、`general.organization` / `general.author`、`general.license`、`feed_forward_length`、`attention.sliding_window`、`rope.freq_base` 及 `vocab_size`（支持按 `tokenizer.ggml.tokens` 数组长度零分配回退读取）。
  - 模型详情页「GGUF 规格」区域升级展示参数规模、量化精度、隐藏层维度 `dim`（悬停查看 FFN 维度）、`Q/KV` 注意力头（悬停查看显式 `head_dim`）、**理论 `KV/1K` 缓存开销**（F16 每 1024 token 估算值及量化说明）、词表大小、RoPE 基频、混合注意力间隔（`1/N`）、滑窗大小、MoE 专家数、张量数与聊天模板状态，并在下方补充官方名 / 机构 / 协议元信息行。
  - 模型库列表卡片在文件名未包含参数规模或量化后缀时（如 Ollama `sha256-*` blob 或重命名 GGUF），自动回退读取 `gguf_meta_cached()` 补全规模与量化徽标。
- **左侧边栏支持按自定义标签筛选 (`src/main.rs`、`src/ui/panels.rs`)**：
  - 当模型库存在自定义标签时，左侧边栏搜索栏下方自动聚合展示 `#标签 (N)` 筛选胶囊（按使用频次降序），点击一键切换过滤左侧模型列表，并在空态提供「清除标签筛选」快捷按钮。
  - 模型详情页「自定义标签」下方同步展示当前模型的可点击 `#标签` 胶囊，点击即可联动左侧边栏快速按同标签筛选模型。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 10 条新增译文（共 990 条，0 重复、0 缺失、0 占位符错配）。

#### 修复 (Fixed)
- **修复分片 GGUF 自动调优上下文严重高估 (`src/script/tune.rs`)**：`estimate_ctx()` 改用 `crate::ui::total_model_file_size()` 累加全部分片体积，替代原先仅按首片 `std::fs::metadata().len()` 估算，避免多片大模型自动调优推算出超出显存的 `-c` 导致 OOM。
- **修复模型重新定位、修改路径与刷新元数据后 GGUF 规格缓存残留 (`src/ui/helpers.rs`、`src/ui/panels.rs`)**：新增 `invalidate_gguf_meta_cache()` 并接入 `invalidate_model_file_status_cache()` 与 `BgUiResult::RefreshedModelsMeta`，确保路径变更或元数据刷新后立即重读最新 GGUF 头部。
- **修复左侧边栏在非「全部」筛选下叠加搜索/标签过滤时重复显示空态提示 (`src/ui/panels.rs`)**。

#### 测试 (Testing)
- 新增 `script::tests::test_read_gguf_meta_extended_attributes_and_file_type` 单元测试，覆盖 `gguf_file_type_name()` 与全部新增 GGUF 扩展属性及 `tokenizer.ggml.tokens` 数组长度解析。

### English

#### Added & Improved
- **Expanded GGUF model attribute reading & display (`src/script/tune.rs`, `src/ui/panels.rs`, `src/ui/library.rs`)**:
  - Extended `GgufMeta` and `read_gguf_meta()` with `u16`/`i32`/`i64`/`f32`/`f64` readers to extract `general.name`, `general.size_label`, `general.file_type` (mapped via `gguf_file_type_name()` covering all `LLAMA_FTYPE_*` quantization types including `Q4_K_M`, `IQ4_XS`, `BF16`, and `MXFP4_MOE`), `general.organization`/`general.author`, `general.license`, `feed_forward_length`, `attention.sliding_window`, `rope.freq_base`, and `vocab_size` (with zero-allocation fallback to `tokenizer.ggml.tokens` array length).
  - Upgraded Model Detail's "GGUF Specs" row to display size label, quantization, hidden dim (with FFN dim tooltip), Q/KV heads (with explicit `head_dim` tooltip), theoretical **F16 `KV/1K` cache cost**, vocab size, RoPE freq base, hybrid attention interval (`1/N`), sliding window, MoE experts, tensor count, chat template status, plus a secondary `name · organization · license` metadata line.
  - Added `gguf_meta_cached()` fallback on Model Library cards so models without size/quant tags in their filenames (e.g. Ollama `sha256-*` blobs or renamed GGUFs) still display accurate size and quantization chips.
- **Left sidebar custom tag filtering (`src/main.rs`, `src/ui/panels.rs`)**:
  - Aggregated custom `#tag (N)` filter pills below the sidebar search bar whenever models have custom tags, filtering the sidebar model list with one click and showing a "Clear tag filter" action when empty.
  - Added clickable `#tag` pills under "Custom tags" in Model Detail to toggle the sidebar tag filter directly.
- **5-language i18n parity**: Synced all 10 new strings across `en`, `zh_tw`, `ja`, and `ko` (990 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Fixed
- **Fixed sharded GGUF context overestimation in auto-tune (`src/script/tune.rs`)**: Updated `estimate_ctx()` to use `crate::ui::total_model_file_size()` instead of single-shard `std::fs::metadata().len()`, preventing OOM context estimates on multi-shard models.
- **Fixed stale GGUF header cache after relocation, path edits, or metadata refresh (`src/ui/helpers.rs`, `src/ui/panels.rs`)**: Added `invalidate_gguf_meta_cache()` wired into `invalidate_model_file_status_cache()` and `BgUiResult::RefreshedModelsMeta`.
- **Fixed duplicate sidebar empty-state notices (`src/ui/panels.rs`)** when combining engine filters with search, running-only, or tag filters.

#### Testing
- Added `script::tests::test_read_gguf_meta_extended_attributes_and_file_type` covering `gguf_file_type_name()` and all new GGUF header attributes.

---

## [v1.3.20] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.3.19` GitHub Actions 编译与测试报错 (`src/ui/panels.rs`、`src/script/tests.rs`、`src/main.rs`)**：
  - 修复 `panels.rs` 调用 `probe_scanned_model` 作用域缺失 (`E0425`)，并将在线下载完成后的文件探测移至后台线程（`BgUiResult::HubDownloadDone` 直接传递 `Vec<ScannedModel>`），同步消除 UI 线程阻塞。
  - 补齐 `tests.rs` 中 `StrataConfigExtra` 初始化默认字段 (`E0063`)，移除 `build_llama_direct_args` 多余参数 (`E0061`) 并修正 `--ctx-size 65536` 断言。
- **修复在线下载器 6 处可靠性与安全边界 (`src/model_hub.rs`、`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - **消除 `curl` stderr 管道缓冲死锁**：为 `download_file_resumable()` 增加独立后台线程持续排空 `stderr`（上限 16 KB），避免代理/TLS 重试日志写满管道卡死下载进程。
  - **完善断点续传完整性校验**：自动清理超长损坏 `.part` 文件，校验最终文件大小不超预期、`.gguf` 前 4 字节 `GGUF` 魔数（拦截代理/认证 HTML 页）以及 HF `lfs.oid` / ModelScope `Sha256` 摘要。
  - **仓库子目录隔离与 URL 百分号解码**：新增 `safe_repo_subdir()` 将不同仓库下载自动隔离到 `<保存目录>/<仓库名>/` 避免同名 `mmproj-F16.gguf` 互相覆盖；新增 `percent_decode()` 还原 URL 编码文件名。
  - **修复下载空目录、重复入库更新与纯视觉文件下载**：空保存目录启动前明确拦截提示；重下已入库模型时自动更新新下载的 `mmproj` 与文件大小；仅下载视觉文件时自动关联同目录模型或清晰提示。
- **修复跨平台日志路径、导出脚本局域网参数与 macOS 提权回滚 (`src/script/launch.rs`、`src/update.rs`)**：
  - `model_log_path()` 全平台统一走 `engine::appdata_dir()`，不再在 macOS / Linux 污染 `$HOME/ai-launcher`。
  - `start_strata_direct()` 在停止运行中模型前先校验非空 `mmproj` 文件存在；`export_model_to_script_in()` 导出的 Strata 脚本改为按 `LAN_HOST` 动态传递 `--access lan/local`。
  - `update.rs` 移除 macOS `osascript` 提权替换命令中过早删除备份的 `&& rm -rf "$bak"`，保障新版启动失败时可正常回滚。
- **消除 UI 主线程多处每帧同步磁盘 I/O (`src/ui/library.rs`、`src/ui/logs.rs`、`src/main.rs`)**：
  - 模型库目录存在性检测与常见目录发现改为后台 TTL 缓存（`dir_exists_cached` / `common_model_dirs_cached`）；关于页更新日志按钮改用 `file_exists_cached()`；后台轮询仅在日志页或存在活跃 `llama.cpp` 模型且文件大小/修改时间变化时才重读日志。

#### 新增与改进 (Added & Improved)
- **在线下载器体验全面升级 (`src/config.rs`、`src/model_hub.rs`、`src/ui/library.rs`)**：
  - 持久化记住模型下载目录（`Config.hub_download_dir`），支持文件列表实时关键词筛选、逐文件显存适配预判徽标（全卡 / 部分卸载 / 显存紧张），以及下载过程中的实时速率（`MB/s`）、预计剩余时间（`ETA`）与整组总进度展示。
- **Strata 调参新增「Qwen4-35B 推荐」场景预设 (`src/ui/tune.rs`)**：在模型库与脚本 Strata 调参页一键应用 `64k` 上下文 + `int8` KV + 自动预测草稿 + 单并发配置。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 12 条新增与 1 条更新译文（共 980 条）。

#### 测试 (Testing)
- 新增 `model_hub::hub_tests::test_percent_decode_safe_subdir_and_sha256_parse`，并更新 `config::tests::test_save_keys_unchanged`（22 键）。

### English

#### Fixed
- **Fixed `v1.3.19` GitHub Actions compile & test errors (`src/ui/panels.rs`, `src/script/tests.rs`, `src/main.rs`)**:
  - Fixed `E0425` (`probe_scanned_model` out of scope) by moving post-download probing onto the background download thread (`BgUiResult::HubDownloadDone` now carries `Vec<ScannedModel>`), also eliminating UI-thread stalls.
  - Fixed `E0063` (`StrataConfigExtra` missing fields via `..Default::default()`) and `E0061` (extra 3rd arg to `build_llama_direct_args`) in `src/script/tests.rs` and updated the `--ctx-size 65536` assertion.
- **Hardened Model Hub downloader reliability & integrity (`src/model_hub.rs`, `src/ui/library.rs`, `src/ui/panels.rs`)**:
  - **Eliminated `curl` stderr pipe deadlock**: Spawned a dedicated reader thread (16 KB cap) in `download_file_resumable()` to drain `stderr` continuously.
  - **Full download verification**: Cleans oversized stale `.part` files, rejects oversized downloads, validates the 4-byte `GGUF` magic header on `.gguf` files, and verifies HF `lfs.oid` / ModelScope `Sha256` digests.
  - **Per-repo subfolder isolation & percent-decoding**: Added `safe_repo_subdir()` so sibling `mmproj-F16.gguf` files from different repos never overwrite each other, and `percent_decode()` for URL-encoded filenames.
  - **Edge-case guards**: Validated non-empty download folder before starting, updated existing library entries with newly downloaded `mmproj`/`file_size`, and auto-linked vision-only downloads.
- **Fixed cross-platform log path, exported Strata LAN access & macOS updater rollback (`src/script/launch.rs`, `src/update.rs`)**:
  - Unified `model_log_path()` onto `engine::appdata_dir()` across all platforms instead of writing into `$HOME/ai-launcher`.
  - Verified non-empty `m.mmproj` exists before stopping active models in `start_strata_direct()`, made exported Strata scripts map `LAN_HOST` dynamically to `--access lan/local`, and removed premature `&& rm -rf "$bak"` from macOS `osascript` elevation so rollback works if relaunch fails.
- **Eliminated remaining per-frame UI-thread disk I/O (`src/ui/library.rs`, `src/ui/logs.rs`, `src/main.rs`)**:
  - Added async TTL caches (`dir_exists_cached`, `common_model_dirs_cached`) in Model Library, switched About's `update.log` check to `file_exists_cached()`, and skipped log file re-reads unless on the Log tab or an active `llama.cpp` model with changed `(path, len, mtime)`.

#### Added & Improved
- **Model Hub UX upgrades (`src/config.rs`, `src/model_hub.rs`, `src/ui/library.rs`)**:
  - Persisted `Config.hub_download_dir`, added a live file filter box and per-file VRAM fit chips, and displayed real-time download speed (`MB/s`), `ETA`, and overall queue progress.
- **Added "Qwen4-35B Recommended" Strata preset (`src/ui/tune.rs`)**: One-click `64k` context + `int8` KV + auto drafting + 1 slot preset in both Model Library and Script Strata Tune tabs.
- **5-Language i18n Sync**: Synced 12 new and 1 updated string across `en`, `zh_tw`, `ja`, and `ko` (980 entries total).

#### Testing
- Added `model_hub::hub_tests::test_percent_decode_safe_subdir_and_sha256_parse` and updated `config::tests::test_save_keys_unchanged` (22 keys).

---

## [v1.3.19] - 2026-12-07

### 简体中文

#### 新增与改进 (Added & Improved)
- **完善 `llama.cpp` 对 Qwen4（含 MoE）与 Qwen3.5 的原生支持 (`src/script/tune.rs`、`src/script/launch.rs`、`src/main.rs`、`src/ui/panels.rs`、`src/ui/tune.rs`)**：
  - **GGUF MoE 元数据解析与展示**：扩展 `GgufMeta` 与 `read_gguf_meta()` 单遍提取 `expert_count` 与 `expert_used_count`（兼容 `*.expert_count` / `*.expert_used_count` 架构前缀），并在模型详情页「GGUF 规格」行展示 `MoE {used}/{total} 专家`（或 `MoE {total} 专家`）芯片。
  - **自动调优 `--jinja` 自动启用**：`auto_tune_model()` 与 `poll_tune_result()` 在检测到 `has_chat_template` 或 `arch` 包含 `qwen4` / `qwen35` 时自动开启 `--jinja`，避免工具调用与思考模板失效。
  - **补齐核心调参项与「Qwen4 / 3.5 推荐」预设**：在模型库 `llama.cpp` 调参页补齐 `ctx`（`8k`~`256k` 快捷按钮与输入框）、`ngl`、`threads`、`batch`、`parallel` 核心参数，并在模型库与脚本调参页新增 **「Qwen4 / 3.5 推荐」** 预设（`64k` 上下文 + `q8_0` KV + FlashAttn + Jinja + `deepseek` 思考格式 + 缓存复用 `256` + 单并发）。
  - **扩展量化标签识别 (`src/ui/library.rs`)**：`extract_quant_tag()` 新增识别 `MXFP4_MOE` 与 `Q8_K_XL` / `Q6_K_XL` / `Q5_K_XL` / `Q4_K_XL` / `Q3_K_XL` / `Q2_K_XL`。
- **模型库全面增强 (`src/ui/library.rs`、`src/main.rs`、`src/ui/panels.rs`)**：
  - 新增后台 **「刷新元数据」**（`BgUiResult::RefreshedModelsMeta`）重新扫描已有模型的文件体积与 GGUF 架构、顶部 **「共 N 个模型 · 占用 X GB」** 磁盘占用汇总、批量操作 **「批量清标签」** 以及 **可点击模型卡片标题** 一键跳转详情页。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 16 条新增译文（共 968 条）。

#### 修复 (Fixed)
- **修复 `llama.cpp` 直启 `ctx` 单位与跨引擎 KV 冲突 (`src/script/launch.rs`)**：`build_llama_direct_args()` 通过 `ctx_label_tokens()` 自动将 `64k` / `128k` 等标签转换为 `65536` / `131072` 传给 `llama-server -c`；新增 `sanitize_llama_kv()` 与 `sanitize_strata_kv()` 在跨引擎切换时自动映射或过滤不兼容的 KV 值（如 `int8` ↔ `q8_0`、`fp16` ↔ `f16`、过滤 `k8v4`/`bf16` 跨引擎误传）。
- **修复模型详情保存视觉路径后存在性缓存未失效 (`src/ui/panels.rs`)**：保存修改且 `mmproj_edited` 时同步失效新旧 `mmproj` 路径的 `file_exists_cached` 缓存。

#### 测试 (Testing)
- 新增 `script::tests::test_build_llama_direct_args_ctx_and_kv_sanitization` 与 `script::tests::test_read_gguf_meta_moe_and_chat_template`。

### English

#### Added & Improved
- **Expanded `llama.cpp` Support for Qwen4 (incl. MoE) & Qwen3.5 (`src/script/tune.rs`, `src/script/launch.rs`, `src/main.rs`, `src/ui/panels.rs`, `src/ui/tune.rs`)**:
  - **GGUF MoE Metadata**: Extended `GgufMeta` and `read_gguf_meta()` to extract `expert_count` and `expert_used_count`, displaying `MoE {used}/{total} experts` chips in Model Detail's GGUF Specs row.
  - **Auto-Enable `--jinja` in Auto-Tune**: `auto_tune_model()` and `poll_tune_result()` now automatically enable `--jinja` when `has_chat_template` is true or `arch` contains `qwen4` / `qwen35`.
  - **Core Tune Params & "Qwen4 / 3.5 Recommended" Preset**: Added `ctx` (`8k`–`256k` pills + input), `ngl`, `threads`, `batch`, and `parallel` to Model Library `llama.cpp` Tune, plus a **"Qwen4 / 3.5 Recommended"** preset in both Model Library and Script Tune (`64k` + `q8_0` KV + FlashAttn + Jinja + `deepseek` reasoning + cache reuse `256` + 1 slot).
  - **Quant Tag Coverage (`src/ui/library.rs`)**: Added `MXFP4_MOE` and `Q8_K_XL`–`Q2_K_XL` to `extract_quant_tag()`.
- **Model Library Enhancements (`src/ui/library.rs`, `src/main.rs`, `src/ui/panels.rs`)**:
  - Added background **"Refresh Metadata"** (`BgUiResult::RefreshedModelsMeta`), total library disk-usage summary, batch **"Clear Tags"**, and clickable card titles jumping directly to Model Detail.
- **5-Language i18n Sync**: Added all 16 new strings across `en`, `zh_tw`, `ja`, and `ko` (968 entries total).

#### Fixed
- **Fixed `llama.cpp` Direct-Launch `ctx` Suffixes & Cross-Engine KV Sanitization (`src/script/launch.rs`)**: `build_llama_direct_args()` now converts `64k`/`128k` via `ctx_label_tokens()`, and `sanitize_llama_kv()` / `sanitize_strata_kv()` map or filter incompatible KV values (`int8` ↔ `q8_0`, `fp16` ↔ `f16`) when switching engines.
- **Invalidated `file_exists_cached` on Model Detail `mmproj` Save (`src/ui/panels.rs`)**: Cleared cached existence state for both old and new `mmproj` paths when `mmproj_edited` is true.

#### Testing
- Added `test_build_llama_direct_args_ctx_and_kv_sanitization` and `test_read_gguf_meta_moe_and_chat_template`.

---

## [v1.3.18] - 2026-12-07

### 简体中文

#### 新增与改进 (Added & Improved)
- **深化 Qwen4 (`qwen4exp_q4_lite`) Strata 运行配置支持与边界修复 (`src/script/tune.rs`、`src/ui/tune.rs`)**：
  - 修复 `load_strata_vision_from_config()` / `save_strata_vision_to_config()` 对 Qwen4 配置的兼容问题：兼容读取 `--vision <path>` 与 `ui_vision_device`（`yes` / `cpu` / `no`），保存时按 `arg_groups` 整组更新或清理 `--vision <path>`（同步 `args`、`args_written` 与 `user_args`），不再在关闭视觉后遗留孤立路径 token。
  - 修复 `load_strata_params_from_config()` / `save_strata_params_to_config()` 忽略顶层 `drafting` 的问题：支持直接读写 Qwen4 顶层 `drafting`（`auto` / `off` 等），不再误报为不支持并丢弃。
  - 扩展 `StrataConfigExtra` 与「Strata 运行配置高级参数」面板，支持编辑并回写 Qwen4 专属加载项：`--ple-gguf`（PLE 权重）、`qwen4_mtp`（MTP `.strata` 路径）、`qwen4_mtp_mode`（`auto` / `on` / `off`）、`thinking`（同步 `ui_thinking_written`）、`effort`（`low` / `medium` / `high`）与 `tokenizer`（外置分词器目录）。
- **HuggingFace Token 鉴权下载 (`src/config.rs`、`src/system.rs`、`src/model_hub.rs`、`src/ui/settings.rs`、`src/ui/library.rs`)**：
  - `Config` 向后兼容新增 `hf_token`，在「设置 → 网络」新增密码掩码输入与保存；拉取 HuggingFace 仓库文件列表与断点续传下载时通过 `curl --config -` 标准输入安全传递 Bearer Token（严格校验仅对 `huggingface.co` / `hf.co` / `hf-mirror.com` HTTPS 域名发送），支持下载受限（Gated）或私有仓库模型。
- **在线下载断点 `.part` 文件一键清理 (`src/model_hub.rs`、`src/ui/library.rs`)**：
  - 新增 `scan_part_files()` 与 `remove_part_files()`，在「下载模型 (HF / MS)」面板提供 **「清理断点 (.part)」** 按钮，扫描并清理下载目录与常用模型目录中残留的 `.gguf.part` / `.strata.part` 临时文件并报告释放空间。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 23 条新增译文（共 952 条）。

#### 测试 (Testing)
- 新增 `script::tests::test_qwen4_strata_config_vision_drafting_and_extra_roundtrip` 与 `model_hub::hub_tests::test_part_files_scan_and_remove`，并更新 `config::tests::test_save_keys_unchanged`（21 键）。

### English

#### Added & Improved
- **Full Qwen4 (`qwen4exp_q4_lite`) Strata Run-Config Support & Bug Fixes (`src/script/tune.rs`, `src/ui/tune.rs`)**:
  - Updated `load_strata_vision_from_config()` / `save_strata_vision_to_config()` to support Qwen4's `--vision <path>` + `ui_vision_device` (`yes` / `cpu` / `no`) layout, updating/removing `--vision <path>` cleanly as a whole argument group across `args`, `args_written`, and `user_args` so disabling vision never leaves an orphan path token.
  - Updated `load_strata_params_from_config()` / `save_strata_params_to_config()` to read and write Qwen4's top-level `drafting` field instead of ignoring it.
  - Extended `StrataConfigExtra` and the collapsible Strata Advanced Config UI to edit `--ple-gguf`, `qwen4_mtp`, `qwen4_mtp_mode`, `thinking` (syncing `ui_thinking_written`), `effort` (`low` / `medium` / `high`), and `tokenizer`.
- **HuggingFace Token Authentication (`src/config.rs`, `src/system.rs`, `src/model_hub.rs`, `src/ui/settings.rs`, `src/ui/library.rs`)**:
  - Added backwards-compatible `hf_token` to `Config` with a masked input in Settings -> Network, passing Bearer auth via `curl --config -` stdin exclusively for HTTPS HuggingFace / HF-Mirror hosts to support gated and private repos.
- **Leftover `.part` Resume File Cleanup (`src/model_hub.rs`, `src/ui/library.rs`)**:
  - Added `scan_part_files()` / `remove_part_files()` and a **"Clean .part files"** button in the Model Hub downloader to reclaim space from leftover `.gguf.part` / `.strata.part` files.
- **5-Language i18n Sync**: Added all 23 new strings across `en`, `zh_tw`, `ja`, and `ko` (952 entries total).

#### Testing
- Added `test_qwen4_strata_config_vision_drafting_and_extra_roundtrip` and `test_part_files_scan_and_remove`, and updated `config::tests::test_save_keys_unchanged` (21 keys).

---

## [v1.3.17] - 2026-12-07

### 简体中文

#### 新增与改进 (Added & Improved)
- **HuggingFace / ModelScope 模型仓库解析与断点续传下载 (`src/model_hub.rs`、`src/main.rs`、`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - 模型库新增 **「下载模型 (HF / MS)」** 面板，支持直接输入 `owner/repo`、`hf:owner/repo`、`ms:owner/repo`、HuggingFace / HF-Mirror / ModelScope 仓库链接或 `.gguf` / `.strata` 直链。
  - 后台调用系统 `curl`（继承应用代理设置）解析仓库文件列表，自动识别分片 GGUF 完整大小与同仓库视觉文件（`mmproj` / `.strata`），支持 `curl -C -` 后台断点续传、实时进度条、取消保留 `.part` 断点文件，下载完成后自动入库并触发调优。
- **分片 GGUF 完整性校验与启动前拦截 (`src/ui/helpers.rs`、`src/main.rs`、`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - 新增 `parse_gguf_shard_parts()`、`check_gguf_shards()` 与 10 秒 TTL 异步缓存 `model_shard_status_cached()`：在模型库卡片与详情页展示 `⚠ 缺分片 (present/total)` 提示及缺失编号列表，并在 `spawn_model_start()` 启动前主动拦截缺片模型，避免 `llama-server` 加载到一半才报错；同时修复 `spawn_model_start()` 中按单分片更新 `file_size` 的遗漏，统一使用 `total_model_file_size()`。
- **失效视觉文件引用联动清理 (`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - 点击模型库 **「重扫同目录视觉」** 时，若旧视觉文件已缺失且同目录无可用替换，自动清理失效 `mmproj` 引用并汇总提示；模型详情页 `⚠ 视觉文件不存在` 警告旁新增 **「清理失效视觉」** 快捷按钮。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 45 条新增译文（共 929 条）。

#### 测试 (Testing)
- 新增 `model_hub::hub_tests::test_parse_hub_input_variants`、`model_hub::hub_tests::test_parse_hf_and_ms_json_and_shard_expand` 与 `ui::helpers::helpers_tests` 缺片校验断言。

### English

#### Added & Improved
- **HuggingFace / ModelScope Repo Browser & Resumable Downloader (`src/model_hub.rs`, `src/main.rs`, `src/ui/library.rs`, `src/ui/panels.rs`)**:
  - Added **"Download Model (HF / MS)"** in Model Library supporting `owner/repo`, `hf:`/`ms:` prefixes, HuggingFace / HF-Mirror / ModelScope URLs, and direct `.gguf`/`.strata` links.
  - Resolves repo file trees via system `curl` (respecting configured proxy), groups split GGUF shards, lists optional sibling vision files, and downloads in background with `curl -C -` resume support, live progress bar, `.part` cancellation preservation, and automatic library import.
- **Sharded GGUF Integrity Check & Pre-Launch Guard (`src/ui/helpers.rs`, `src/main.rs`, `src/ui/library.rs`, `src/ui/panels.rs`)**:
  - Added `check_gguf_shards()` and `model_shard_status_cached()` to flag incomplete sharded GGUF sets (`⚠ Missing shards (present/total)`) in Model Library cards and Model Detail, and block launching incomplete sharded models before `llama-server` fails mid-load; also updated `spawn_model_start()` to record `total_model_file_size()`.
- **Dead Vision Reference Cleanup (`src/ui/library.rs`, `src/ui/panels.rs`)**:
  - **"Rescan sibling vision"** now clears dead `mmproj` references when no replacement exists on disk, and Model Detail offers a **"Clear missing vision"** quick button next to missing-vision warnings.
- **5-Language i18n Sync**: Added all 45 new strings across `en`, `zh_tw`, `ja`, and `ko` (929 entries total).

#### Testing
- Added `test_parse_hub_input_variants`, `test_parse_hf_and_ms_json_and_shard_expand`, and `check_gguf_shards` unit tests.

---

## [v1.3.16] - 2026-12-07

### 简体中文

#### 修复与优化 (Fixed & Improved)
- **全面自适应右侧输入控件与窄窗布局 (`src/ui/helpers.rs`、`src/ui/settings.rs`、`src/ui/tune.rs`、`src/ui/panels.rs`、`src/ui/logs.rs`)**：
  - 将「详情 / 调参 / 设置 / 关于 / 模型参数表」中的固定大宽度控件（如 `param_row` 260px、`edit_path` 520px、`edit_mmproj` 450px、`edit_note` / `edit_tags` 430px、`github_token` / `output_path` 360px、进度条、以及 `about_body` 左栏 `360px` 下限）全部改为基于 `ui.available_width().clamp(...)` 的响应式宽度，确保在窄窗口或拖窄右侧面板时不再出现水平裁剪或溢出。
- **分片 GGUF 完整体积累加 (`src/ui/helpers.rs`、`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - 新增 `total_model_file_size()`，自动识别 `*-00001-of-0000N.gguf` 分片并累加同目录全部分片字节数，接入 `model_file_status_cached()`、`probe_scanned_model()`、缺失重新定位与路径修改保存流程，使模型体积芯片与显存可运行性预判（全卡 / 部分卸载 / 显存紧张）对多片大模型完全准确。
- **同目录多视觉候选「快速切换视觉」菜单 (`src/script/mod.rs`、`src/ui/helpers.rs`、`src/ui/panels.rs`)**：
  - 拆分导出 `script::find_all_mmproj()`，并新增 10 秒 TTL 异步缓存 `sibling_mmproj_cached()`；在模型详情页「视觉文件 (mmproj)」旁提供 **「快速切换视觉」** 下拉菜单，支持一键切换同目录多个不同精度/版本的 `.gguf` 或 `.strata` 视觉文件。
- **模型库一键「导出为脚本」(`src/script/launch.rs`、`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - 新增 `script::export_model_to_script()`，支持在模型库卡片、模型详情页与侧边栏右键菜单中一键生成包含完整 `@kind` / `@name` / `@port` / `@note` 元数据与启动参数的独立 `.bat` / `.sh` 脚本并写入 `scripts/<llama|strata>/`。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 7 条新增译文。

#### 测试 (Testing)
- 新增 `ui::helpers::helpers_tests::test_total_model_file_size_sharded_and_single`、`script::tests::test_find_all_mmproj_returns_all_sorted_candidates` 与 `script::launch::launch_export_tests::test_export_model_to_script_in_llama_and_strata` 单元测试。

### English

#### Fixed & Improved
- **Responsive Right-Panel Controls & Narrow-Window Layout (`src/ui/helpers.rs`, `src/ui/settings.rs`, `src/ui/tune.rs`, `src/ui/panels.rs`, `src/ui/logs.rs`)**:
  - Replaced oversized fixed widget widths across Detail, Tune, Settings, Helpers, and About (`param_row`, `edit_path`, `edit_mmproj`, `edit_note`, `edit_tags`, `output_path_buf`, `github_token`, progress bars, and `about_body` min width) with `ui.available_width().clamp(...)` so narrow windows never clip or overflow horizontally.
- **Full Sharded GGUF Size Calculation (`src/ui/helpers.rs`, `src/ui/library.rs`, `src/ui/panels.rs`)**:
  - Added `total_model_file_size()` to sum all `00001..=NNNNN` shards for split GGUF files (`*-00001-of-0000N.gguf`) across async status probing, folder scanning, file relocation, and path edits, making model size chips and VRAM fit estimates accurate for multi-shard models.
- **Quick Sibling Vision Switcher (`src/script/mod.rs`, `src/ui/helpers.rs`, `src/ui/panels.rs`)**:
  - Added `script::find_all_mmproj()` and `sibling_mmproj_cached()`, plus a **"Quick switch vision"** menu in Model Detail to switch between multiple compatible `.gguf` / `.strata` vision files in the same folder with one click.
- **One-Click "Export as Script" for Model Library (`src/script/launch.rs`, `src/ui/library.rs`, `src/ui/panels.rs`)**:
  - Added `script::export_model_to_script()` wired into Model Library cards, Model Detail, and the sidebar context menu to generate standalone `.bat` / `.sh` launch scripts with full `@kind` / `@name` / `@port` / `@note` metadata.
- **5-Language i18n Sync**: Added all 7 new strings across `en`, `zh_tw`, `ja`, and `ko`.

#### Testing
- Added unit tests `test_total_model_file_size_sharded_and_single`, `test_find_all_mmproj_returns_all_sorted_candidates`, and `test_export_model_to_script_in_llama_and_strata`.

---

## [v1.3.15] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **彻底修复 Windows 右侧主面板自动收缩、拖回后又自动弹回、拖到最左出现黑区且无法操作的问题 (`src/ui/panels.rs`)**：
  - 定位根本原因：左侧边栏搜索行中 `TextEdit` 的 `desired_width(ui.available_width() - 86.0)` 与右侧「仅看运行中」胶囊（微软雅黑字宽 + 内边距 + 间距）在 Windows 下合计超出 `ui.available_width()`，在无 `.max_width()` 约束的 `SidePanel::left("list")` 中形成每帧宽度正反馈循环（左侧栏每帧自动右扩并挤压右侧 `CentralPanel`，手动拖回也会被内容最小宽度拉回）。
  - 改用固定总宽的 `ui.allocate_ui_with_layout(..., Layout::right_to_left)` 容器包裹搜索框与「仅看运行中」开关，使输入框严格填充剩余可用宽度、绝不反向撑大侧边栏；为 `SidePanel::left("list")` 增加 `.min_width(240.0)` 与基于窗口宽度的 `.max_width(...)`（确保右侧主面板始终保留 ≥420px 可用空间），并将筛选与操作按钮行改为 `horizontal_wrapped`、侧边栏滚动区启用 `auto_shrink([false, false])`。

#### 新增与改进 (Added & Improved)
- **GGUF 头部元数据深度解析与详情展示 (`src/script/tune.rs`、`src/ui/helpers.rs`、`src/ui/panels.rs`)**：
  - 扩展 `GgufMeta` 与 `read_gguf_meta()` 单遍流式提取 `tensor_count` 与 `has_chat_template`（`tokenizer.chat_template`）；新增 30 秒 TTL 异步缓存 `gguf_meta_cached()`，在模型详情页直观展示 **GGUF 规格**（架构、总层数、原生上下文上限、Q/KV 注意力头数、张量数与是否内置聊天模板），辅助精准设置 `-c` 与 `-ngl`。
- **模型库「批量操作」模式 (`src/main.rs`、`src/ui/library.rs`)**：
  - 模型库新增 **「批量操作」** 开关，卡片展示勾选框并弹出批量工具栏，支持 **全选当前 / 清空选择**、**批量加标签**、**批量设置引擎**（自动 / llama.cpp / Strata）、**重排连续无冲突端口** 与 6 秒二次确认 **批量移除**（不删除磁盘文件）。
- **Ollama / LM Studio 本地模型一键导入 (`src/ui/library.rs`)**：
  - 新增 `collect_ollama_models_in()`、`discover_ollama_dirs()`、`discover_lmstudio_dirs()` 与 **「导入 Ollama / LM Studio」** 后台扫描按钮：自动解析 Ollama `manifests` JSON + `blobs`（校验 `GGUF` 魔数并还原 `ollama/<model>-<tag>` 友好名称）及 LM Studio 模型目录一键入库。
- **启动时后台静默增量同步常用模型目录 (`src/config.rs`、`src/ui/settings.rs`、`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - `Config` 向后兼容新增 `auto_sync_model_dirs`（默认关闭），在「设置 → 基本」提供开关；开启后每次启动自动在后台增量扫描 `model_dirs` 下的新下载模型，有新增时自动入库并提示。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 27 条新增译文（共 878 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 更新 `config::tests::test_save_keys_unchanged`（20 键），新增 `ui::library::library_tests::test_collect_ollama_models_in` 单元测试。

### English

#### Fixed
- **Fixed Windows right-side `CentralPanel` auto-shrinking, snapping back when dragged, and showing a black area (`src/ui/panels.rs`)**:
  - Root cause: in `SidePanel::left("list")` (which had no `.max_width(...)`), the sidebar search `TextEdit` used `desired_width(ui.available_width() - 86.0)` alongside the "Running only" pill whose rendered width + spacing exceeded `86.0` on Windows fonts, creating a per-frame positive feedback loop that ratcheted the left panel across the window and crushed `CentralPanel`.
  - Replaced the row with a bounded `allocate_ui_with_layout(..., Layout::right_to_left)` container so the `TextEdit` fills remaining space without ever expanding the parent panel; added `.min_width(240.0)` and screen-aware `.max_width(...)` (guaranteeing >=420px for `CentralPanel`), wrapped filter/action rows with `horizontal_wrapped`, and set `auto_shrink([false, false])` on the sidebar `ScrollArea`.

#### Added & Improved
- **GGUF header metadata specs in Model Detail (`src/script/tune.rs`, `src/ui/helpers.rs`, `src/ui/panels.rs`)**:
  - Extended `GgufMeta` / `read_gguf_meta()` to extract `tensor_count` and `has_chat_template`, backed by an async 30s-TTL cache (`gguf_meta_cached()`), displaying architecture, layer count, native `context_length`, Q/KV head counts, tensor count, and built-in chat template status right in Model Detail.
- **Model Library "Batch actions" mode (`src/main.rs`, `src/ui/library.rs`)**:
  - Added a **"Batch actions"** toggle with per-card checkboxes and a batch toolbar supporting Select All / Clear, Batch Add Tags, Batch Engine Override (Auto / llama.cpp / Strata), Reassign Conflict-Free Ports, and two-click Batch Remove (files kept on disk).
- **One-click Ollama / LM Studio local model import (`src/ui/library.rs`)**:
  - Added `collect_ollama_models_in()` and **"Import Ollama / LM Studio"** to scan Ollama `manifests` + `blobs` (validating `GGUF` headers and restoring `ollama/<model>-<tag>` names) and LM Studio folders in the background.
- **Optional background auto-sync of saved model folders on startup (`src/config.rs`, `src/ui/settings.rs`, `src/ui/library.rs`, `src/ui/panels.rs`)**:
  - Added backwards-compatible `auto_sync_model_dirs` to `Config` with a toggle in Settings -> General to silently scan `model_dirs` on launch and import newly downloaded models.
- **5-language i18n parity**: Added all 27 new strings across `en`, `zh_tw`, `ja`, and `ko` (878 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Updated `config::tests::test_save_keys_unchanged` (20 keys) and added `ui::library::library_tests::test_collect_ollama_models_in`.

---

## [v1.3.14] - 2026-12-07

### 简体中文

#### 新增与改进 (Added & Improved)
- **模型库「常用模型目录」与一键「同步新增」 (`src/config.rs`、`src/ui/library.rs`、`src/ui/panels.rs`、`src/main.rs`)**：
  - `Config` 向后兼容新增 `model_dirs`（旧版 `config.json` 无缝加载）；每次使用「导入文件夹」时自动记住该目录。
  - 模型库顶部新增 **「一键同步新增」** 与 **「模型目录 (N)」** 折叠管理栏：支持手动添加/移除目录、自动发现本机常见目录（`~/Models`、`~/.lmstudio/models`、Windows `D:\Models` 等）一键添加，以及后台一键增量同步全部已登记目录中的新模型。
- **显存 / 统一内存估算与可运行性预判 (`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - 新增 `parse_total_vram_gb()`、`VramFit` 与 `estimate_model_fit()`，结合模型文件体积（权重 + ~18% KV/激活余量）与本机显存/macOS 统一内存预算（75% / 92%），在模型库卡片与模型详情页直观标注 **「全卡」**（绿）/ **「部分卸载」**（黄）/ **「显存紧张」**（红）徽标并附悬停明细（`预计显存占用约 X.X GB / 本机 Y.Y GB`）。
- **自定义分组标签（Tag）与一键「复制参数自…」 (`src/model_store.rs`、`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - `LlamaModel` 向后兼容新增 `tags: Vec<String>` 字段；模型详情页新增「自定义标签」输入（支持逗号/空格分隔自动去重）并展示在模型卡片上，模型库顶部自动聚合所有自定义标签为 `#标签 (N)` 筛选胶囊，侧边栏与模型库搜索同步支持按标签检索。
  - 模型详情页启动参数栏新增 **「复制参数自…」** 菜单，按同引擎筛选其它已有模型，一键复制整套调优参数到编辑区免去重复填写。
- **侧边栏模型右键菜单补齐「查看日志」与「自动调优」 (`src/ui/panels.rs`)**：右键任意模型库条目即可直达日志页或对 `llama.cpp` 模型发起后台自动调优。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 23 条新增译文（共 851 条，0 重复、0 缺失、0 占位符错配）。

#### 修复 (Fixed)
- **加固直启前模型与视觉文件存在性校验 (`src/script/launch.rs`)**：`start_llama_direct()` 与 `start_strata_direct()` 将 `exists()` 收紧为 `is_file()`，并在 `start_llama_direct()` 清理运行中模型前先校验非空 `mmproj` 文件仍在磁盘上，避免因失效视觉路径先误停当前运行中的模型。
- **防护模型库自动分配端口 `u16` 溢出 (`src/ui/library.rs`)**：`add_scanned_models()` 端口自增循环增加 `port < u16::MAX` 边界守卫。

#### 测试 (Testing)
- 更新 `config::tests::test_save_keys_unchanged`（19 键）与 `model_store::tests`（13 键 + 旧 JSON 兼容），新增 `ui::library::library_tests::test_vram_fit_and_custom_tags_parser` 单元测试。

### English

#### Added & Improved
- **Saved model root folders & one-click "Sync new models" (`src/config.rs`, `src/ui/library.rs`, `src/ui/panels.rs`, `src/main.rs`)**:
  - Added backwards-compatible `model_dirs` to `Config` (auto-remembering folders chosen via "Import folder").
  - Added **"Sync new models"** and a collapsible **"Folders (N)"** panel in Model Library with manual add/remove, auto-detected common local folders (`~/Models`, `~/.lmstudio/models`, `D:\Models`, etc.), and background incremental sync across all saved folders.
- **VRAM / Unified Memory fit estimation (`src/ui/library.rs`, `src/ui/panels.rs`)**:
  - Added `parse_total_vram_gb()`, `VramFit`, and `estimate_model_fit()` comparing estimated runtime memory (~1.18× file size) against system VRAM or macOS Unified Memory budget, showing **"Full GPU"** / **"Partial offload"** / **"Tight VRAM"** chips with hover details on Model Library cards and Model Detail.
- **Custom tags & "Copy params from..." (`src/model_store.rs`, `src/ui/library.rs`, `src/ui/panels.rs`)**:
  - Added backwards-compatible `tags: Vec<String>` to `LlamaModel`, editable in Model Detail, displayed as `#tag` chips on cards, aggregated into `#tag (N)` filter pills in Model Library, and searchable from both Library and Sidebar.
  - Added a **"Copy params from..."** menu in Model Detail to copy tuned parameters from any same-engine peer model.
- **Sidebar model context menu "View logs" & "Auto-tune" (`src/ui/panels.rs`)**: Jump straight to logs or start background auto-tuning for `llama.cpp` models from the sidebar right-click menu.
- **5-language i18n parity**: Added all 23 new strings across `en`, `zh_tw`, `ja`, and `ko` (851 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Fixed
- **Hardened pre-launch model & vision file checks (`src/script/launch.rs`)**: Tightened `exists()` to `is_file()` in `start_llama_direct()` / `start_strata_direct()`, and verified non-empty `mmproj` paths exist before stopping currently running models.
- **Guarded `u16` port auto-allocation against overflow (`src/ui/library.rs`)**: Added `port < u16::MAX` guard in `add_scanned_models()`.

#### Testing
- Updated `config::tests::test_save_keys_unchanged` (19 keys) and `model_store::tests` (13 keys + legacy compatibility), and added `ui::library::library_tests::test_vram_fit_and_custom_tags_parser`.

---

## [v1.3.13] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **修复 Rust 1.100 Clippy `doc_lazy_continuation` 编译错误 (`src/script/mod.rs`)**：为 `find_mmproj()` 文档注释列表前后补齐空行，通过 `cargo clippy --locked --all-targets -- -D warnings`。
- **修复启动缺失模型文件时误停当前正在运行的模型 (`src/main.rs`)**：`spawn_model_start()` 在停止同组运行中脚本/模型前先快速校验目标模型文件仍在磁盘上，缺失时直接报错提示「重新定位」，不再打断当前运行中的模型。
- **修复模型库视觉文件缺失时仍显示绿色 `视觉 ✓` (`src/ui/library.rs`)**：模型库卡片同步校验已绑定 `mmproj` 文件是否存在，缺失时标红提醒 `⚠ 视觉文件缺失`；「重扫同目录视觉」同步覆盖已失效的视觉绑定。
- **修复模型改名后残留旧运行态缓存键 (`src/ui/panels.rs`)**：模型库改名成功时同步清理 `model_states` 中的旧名称键。

#### 新增与改进 (Added & Improved)
- **模型文件缺失检测、一键「重新定位」与安全「清理缺失」 (`src/ui/helpers.rs`、`src/ui/library.rs`、`src/ui/panels.rs`、`src/main.rs`)**：
  - 新增异步后台缓存 `model_file_status_cached()`（10s TTL，返回存在性与文件体积字节，避免机械盘/NAS 卡顿 UI）并将 `file_exists_cached()` 容量提升至 512。
  - 模型文件被移动、删除或位于未挂载外接盘时，模型库卡片、模型详情页与左侧边栏均显示红色缺失提醒，自动禁用启动并支持一键 **「重新定位」**（更新路径、体积、重新读取 GGUF 架构并自动重新关联同目录视觉，完整保留原有调参）；模型库新增 6 秒二次确认的 **「清理缺失」** 按钮（仅移除非运行中的库条目，不删除任何磁盘文件）。
- **大目录与全局拖拽导入完全后台化 + 实时扫描进度 (`src/ui/library.rs`、`src/ui/panels.rs`、`src/main.rs`)**：
  - 新增 `ScannedModel`、`App::spawn_import_scan()` 与 `BgUiResult::ScannedImportModels`，将「导入文件夹」与全局拖拽的 3 层目录扫描、GGUF 头解析、文件体积读取与同目录视觉匹配全部移至后台线程执行，模型库实时展示扫描旋转指示与已发现模型数。
- **模型库排序、星标收藏置顶与文件体积展示 (`src/model_store.rs`、`src/ui/library.rs`、`src/ui/panels.rs`)**：
  - `LlamaModel` 向后兼容地新增 `pinned`、`last_used`（启动时自动记录）与 `file_size` 字段（旧 9 字段 `models.json` 无缝加载）。
  - 模型库卡片、模型详情页标题与侧边栏右键菜单均支持一键星标收藏置顶（`★` / `☆`）；模型库新增 `★ 收藏` / `⚠ 文件缺失` 筛选胶囊、体积徽标（如 `4.7 GB`）以及 **「默认 / 名称 / 最近使用 / 文件大小 / 引擎」** 排序栏。
- **左侧边栏模型微标与标签检索 (`src/theme.rs`、`src/ui/panels.rs`、`src/ui/library.rs`)**：
  - 新增 `theme::model_list_row()`，在侧边栏模型行展示收藏星标 `★`、能力/量化微标（`VL` / `Code` / `R1` / `SQ-20` / `Q4_K_M`）或红色 `缺失` 标识，并按收藏置顶排序；侧边栏搜索同步支持按模型家族、量化、规模、类别、引擎与备注过滤。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 31 条新增译文（共 828 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 更新 `model_store::tests::test_param_keys_unchanged` 与 `test_old_json_with_numbers_still_parses`（验证 12 字段与旧 JSON 向后兼容），扩展 `ui::library::library_tests` 覆盖 `sidebar_badge()` 与 `fmt_bytes()`。

### English

#### Fixed
- **Fixed Rust 1.100 Clippy `doc_lazy_continuation` error (`src/script/mod.rs`)**: Added blank doc lines around the list in `find_mmproj()` so `cargo clippy --locked --all-targets -- -D warnings` passes cleanly.
- **Prevented stopping active models when launching a missing model file (`src/main.rs`)**: `spawn_model_start()` now verifies the target model file exists on disk before stopping currently running scripts/models.
- **Fixed missing `mmproj` files showing green `Vision ✓` on Model Library cards (`src/ui/library.rs`)**: Verified `file_exists_cached(&m.mmproj)` on cards (displaying red `⚠ Missing vision file` when broken) and included broken `mmproj` links in "Rescan sibling vision".
- **Cleared stale `model_states` entry on model rename (`src/ui/panels.rs`)**.

#### Added & Improved
- **Model missing-file detection, one-click "Relocate" & two-click "Prune missing" (`src/ui/helpers.rs`, `src/ui/library.rs`, `src/ui/panels.rs`, `src/main.rs`)**:
  - Added async `model_file_status_cached()` (10s TTL, returning `(exists, file_size)` off the UI thread) and raised `file_exists_cached()` capacity to 512.
  - Missing model files show red warnings across Model Library, Model Detail, and Sidebar with Start disabled and a one-click **"Relocate"** button (updating path, size, GGUF arch, and sibling vision while preserving tuned params), plus a two-click **"Prune missing"** button in Model Library.
- **Background folder & drag-and-drop import scanning with live progress (`src/ui/library.rs`, `src/ui/panels.rs`, `src/main.rs`)**:
  - Added `ScannedModel`, `App::spawn_import_scan()`, and `BgUiResult::ScannedImportModels` to run recursive folder scanning, GGUF header reads, file sizing, and sibling vision lookup on a background thread with a live found-count spinner.
- **Model Library sorting, star pinning & file size badges (`src/model_store.rs`, `src/ui/library.rs`, `src/ui/panels.rs`)**:
  - Added backwards-compatible `pinned`, `last_used`, and `file_size` fields to `LlamaModel` (old 9-key `models.json` files load seamlessly).
  - Added `★`/`☆` pinning in Model Library cards, Model Detail header, and Sidebar context menu; added `★ Pinned` / `⚠ Missing` filter pills, file-size chips, and **"Default / Name / Recent / File size / Engine"** sorting.
- **Sidebar model micro-badges & richer search (`src/theme.rs`, `src/ui/panels.rs`, `src/ui/library.rs`)**:
  - Added `theme::model_list_row()` showing pin stars, compact capability/quant badges (`VL`, `Code`, `R1`, `SQ-20`, `Q4_K_M`) or red `Missing` badges with pinned-first ordering; expanded sidebar search to match family, quant, size, category, engine, and notes.
- **5-language i18n parity**: Added all 31 new strings across `en`, `zh_tw`, `ja`, and `ko` (828 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Updated `model_store::tests::test_param_keys_unchanged` and `test_old_json_with_numbers_still_parses` (12 fields + legacy JSON compatibility), and expanded `ui::library::library_tests` for `sidebar_badge()` and `fmt_bytes()`.

---

## [v1.3.12] - 2026-12-07

### 简体中文

#### 新增与改进 (Added & Improved)
- **原生支持 Strata `.strata` 视觉文件与同目录自动加载 (`src/script/mod.rs`、`src/ui/library.rs`、`src/ui/panels.rs`、`src/ui/helpers.rs`、`src/ui/tune.rs`)**：
  - 新增 `script::is_vision_projector_file()`，统一识别 `mmproj*.gguf`、`*mmproj*`/`*projector*`/`*vision-proj*`/`*vision-encoder*`/`*vl-proj*` `.strata` 以及 Strata 原生 `*-Vision*.strata` 视觉分片（如 `Inkling-2-Mini-Vision-v2.strata`，同时排除含 `instruct`/`chat`/`base`/`sq*` 的主模型文件），导入模型或扫描目录时自动跳过视觉文件，避免误当作独立对话模型入库。
  - 升级 `script::find_mmproj()`：对 `.strata` 模型优先匹配同目录 `.strata` 视觉文件（兼容回退 `.gguf`），按文件名词元重合度排序；对 `.gguf` 模型仅匹配 `.gguf` 视觉文件，防止误传 `.strata` 给 `llama-server`。模型导入与修改模型路径时均为 `.gguf` 与 `.strata` 自动绑定同目录视觉文件。
  - `pick_mmproj_file()` 在 Windows / macOS / Linux (`kdialog`/`zenity`) 全部补齐 `*.strata` 过滤；模型库列表与模型详情页均支持为 Strata 模型展示视觉状态、浏览/更换 `.strata` / `.gguf` 视觉文件；新增 **「重扫同目录视觉」** 按钮一键批量补齐已有模型的视觉绑定。
- **以直接导入模型为主体升级模型库与自动分类 (`src/ui/library.rs`、`src/ui/panels.rs`、`src/main.rs`)**：
  - 左侧栏操作行新增前置 **「导入模型」** 按钮；模型库页新增 **「导入文件夹」**（`BgUiResult::PickedModelFolder`），`collect_dropped_model_paths()` 支持最深 3 层递归扫描子目录（自动跳过隐藏目录、`node_modules`、`__pycache__`、`target`、视觉文件与 GGUF 后续分片）。
  - 新增 `ModelCategory` / `ModelTags` / `classify_model()` 自动分类：按模型文件名、架构与视觉绑定自动提取引擎（`llama.cpp` / `Strata`）、能力类别（**视觉** / **代码** / **推理** / **对话**）、模型家族（如 `Qwen` / `DeepSeek` / `Inkling` / `Gemma` / `Llama` 等）、参数规模（`7B` / `32B` / `A3B` 等）与量化标签（`Q4_K_M` / `UD-Q4_K_XL` / `SQ-20` 等），在模型卡片展示彩色标签。
  - 模型库页新增 **自动分类筛选栏**（`全部` / `llama.cpp` / `Strata` / `视觉` / `代码` / `推理` 及实时计数）与 **搜索框**（按名称、路径、家族、规模、量化、类别模糊检索）。
- **落地 4 项实用优化 (`src/system.rs`、`src/ui/panels.rs`、`src/ui/logs.rs`、`src/main.rs`)**：
  - **Windows 非 NVIDIA GPU（AMD / Intel）监控回退**：`probe_windows_gpu()` 在 `nvidia-smi` 不可用时自动通过 WDDM 性能计数器与注册表/CIM（`probe_windows_fallback_gpu()` / `parse_windows_fallback_gpu()`）探测独立显存占用与 GPU 利用率（60s NVIDIA 负缓存 + 20s 整体负缓存）。
  - **外部端口占用横幅一键「结束进程」**：新增 `confirm_kill_pid` 6 秒二次确认机制与后台 `script::kill_pid_tree()` + 端口缓存失效，无需切到任务管理器即可直接释放被占用的端口。
  - **日志面板快捷「打开所在位置」**：脚本日志页与模型库日志页工具栏均新增「打开所在位置」按钮，一键调用 `script::reveal_file()` 定位日志文件。
  - **左侧边栏「仅看运行中」快速开关**：侧边栏搜索栏旁新增「仅看运行中」切换按钮，一键过滤所有脚本与模型库条目。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 40 条新增译文（共 797 条，0 重复、0 缺失、0 占位符错配）。

#### 修复 (Fixed)
- **修复模型库直接导入时的重名覆盖与路径重复判断 (`src/ui/library.rs`)**：`add_models_from_paths()` 将名称查重改为忽略大小写（对齐 `ModelStore::upsert()`，防止大小写差异静默覆盖已有已调参模型），并新增 `same_model_path()` 规范化路径比对（Windows/macOS 忽略大小写与斜杠差异）。
- **修复模型库列表超出窗口高度后被裁切 (`src/ui/library.rs`)**：为模型库列表区域包裹 `egui::ScrollArea::vertical()`，大量直接导入模型后可流畅滚动浏览。

#### 测试 (Testing)
- 新增 `script::tests::test_strata_vision_projector_detection_and_find_mmproj`、`system::tests::test_windows_fallback_gpu_parser`、`ui::library::tests::test_classify_model_auto_tags` 与 `ui::library::tests::test_collect_dropped_model_paths_recursive_and_skips_strata_vision` 单元测试。

### English

#### Added & Improved
- **Native Strata `.strata` vision file support & same-directory auto-loading (`src/script/mod.rs`, `src/ui/library.rs`, `src/ui/panels.rs`, `src/ui/helpers.rs`, `src/ui/tune.rs`)**:
  - Added `script::is_vision_projector_file()` to recognize `mmproj*.gguf`, `*mmproj*`/`*projector*`/`*vision-proj*`/`*vision-encoder*`/`*vl-proj*` `.strata`, and native Strata `*-Vision*.strata` shards (such as `Inkling-2-Mini-Vision-v2.strata`, while excluding main models containing `instruct`/`chat`/`base`/`sq*`), skipping them during model/folder imports so they are never added as standalone chat models.
  - Upgraded `script::find_mmproj()` to prefer matching extensions (`.strata` first with `.gguf` fallback for `.strata` models, ranked by stem token overlap; `.gguf`-only for `.gguf` models so `llama-server` never receives `.strata`). Enabled auto-discovery on both model import and path edits for `.strata` models.
  - Updated `pick_mmproj_file()` across Windows, macOS, and Linux (`kdialog`/`zenity`) to accept `*.strata`, exposed vision status and picker buttons for Strata models in Model Library, and added a one-click **"Rescan sibling vision"** action.
- **Direct-model-first workflow & automatic model classification (`src/ui/library.rs`, `src/ui/panels.rs`, `src/main.rs`)**:
  - Added a prominent **"Import model"** button in the sidebar action row and **"Import folder"** in Model Library (`BgUiResult::PickedModelFolder`), upgrading `collect_dropped_model_paths()` to scan up to 3 levels deep (skipping hidden dirs, `node_modules`, `__pycache__`, `target`, vision files, and secondary GGUF shards).
  - Added `ModelCategory`, `ModelTags`, and `classify_model()` to automatically classify imported models by engine (`llama.cpp` / `Strata`), capability (**Vision** / **Code** / **Reasoning** / **Chat**), family, parameter size, and quantization, displaying colored chips on Model Library cards.
  - Added category filter pills (`All` / `llama.cpp` / `Strata` / `Vision` / `Code` / `Reasoning` with live counts) and a live search bar in Model Library.
- **4 Quality-of-Life Enhancements (`src/system.rs`, `src/ui/panels.rs`, `src/ui/logs.rs`, `src/main.rs`)**:
  - **Windows non-NVIDIA GPU (AMD / Intel) fallback**: Added `probe_windows_fallback_gpu()` and `parse_windows_fallback_gpu()` using WDDM performance counters + registry/CIM VRAM when `nvidia-smi` is unavailable (with 60s NVIDIA and 20s overall negative caches).
  - **One-click "Kill process" on external port occupation banner**: Added a two-click (6s confirmation) "Kill process" button backed by background `script::kill_pid_tree()` and port-cache invalidation.
  - **Quick "Reveal" button in Log panels**: Added a "Reveal" (`script::reveal_file()`) button to both Script Log and Model Log toolbars.
  - **Sidebar "Running only" filter toggle**: Added a quick toggle pill beside the sidebar search bar to filter both scripts and models to active instances.
- **5-language i18n parity**: Added all 40 new strings across `en`, `zh_tw`, `ja`, and `ko` (797 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Fixed
- **Fixed case-insensitive name collision & path dedup on direct model import (`src/ui/library.rs`)**: Made `add_models_from_paths()` deduplicate names case-insensitively (matching `ModelStore::upsert()` so existing tuned models are never silently overwritten) and added `same_model_path()` for normalized path comparison.
- **Fixed Model Library overflow clipping (`src/ui/library.rs`)**: Wrapped the model card list in `egui::ScrollArea::vertical()`.

#### Testing
- Added `script::tests::test_strata_vision_projector_detection_and_find_mmproj`, `system::tests::test_windows_fallback_gpu_parser`, `ui::library::tests::test_classify_model_auto_tags`, and `ui::library::tests::test_collect_dropped_model_paths_recursive_and_skips_strata_vision`.

---

## [v1.3.11] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **修复 Win11 顶栏与状态卡 GPU 使用率虚高 (`src/system.rs`、`src/ui/panels.rs`)**：
  - `probe_windows_gpu()` 新增 `parse_windows_gpu_csv()` 与 `smooth_windows_gpu_util()`，扩展 `nvidia-smi` 查询 `pstate,clocks.current.graphics,clocks.max.graphics`（不兼容驱动自动回退 4 列）：在低功耗空闲档（`P5`～`P12`，常见 `P8` 仅 210 MHz）按 `cur_clock / max_clock` 折算等效占用，避免 Win11 WDDM 桌面合成/OpenGL 重绘导致 NVML `utilization.gpu` 虚高至 20%～45%；而在高负载推理档（`P0`～`P3`）保持原值不折算。同时对小幅波动做轻度 EMA 平滑、大跳变（≥35%）即时响应，并在顶栏 GPU 标签补充悬停说明。
  - 修复 `panels.rs` 在轮询到点前调用 `request_repaint_after(Duration::ZERO)` 导致每 3s/10s 多触发一帧 0ms OpenGL 重绘干扰 GPU 采样的问题（改为在重置 `last_refresh` 后安排下一次定时唤醒）。
- **收紧模型库 Strata 直启状态识别 (`src/script/process.rs`、`src/main.rs`)**：
  - `model_running()` 移除对持久化 `port_override` 的归属放行，仅在启动器记录的 PID 仍存活时视为本条目归属；`match_model_in_procs()` 在 `pid_line` 缺失时要求 `owned_by_launcher`，Strata 进程文件名匹配改为 `strata_procs_mention()` 避免无关进程串台；`refresh_state()` 同步清理失效的模型库 `port_overrides`。

#### 新增与改进 (Added & Improved)
- **外部端口占用告警横幅与一键导入 Strata 配置 (`src/script/process.rs`、`src/ui/panels.rs`)**：
  - 新增零阻塞 `external_port_info()`（直接复用端口缓存与进程快照）；当脚本或模型未运行、且端口正被未纳入本启动器管理的外部进程占用时，详情页展示醒目的琥珀色横幅 `⚠ 端口 X 正被外部进程占用（进程名 · PID）`。
  - 若外部占用者是带 `--config <path.json>` 的 Strata 实例且 JSON 文件存在，横幅直接提供 **「导入该 Strata 配置」** 一键按钮，导入后自动切换并接管状态显示。
- **日志面板关键词搜索与自动换行切换 (`src/main.rs`、`src/ui/logs.rs`、`src/ui/panels.rs`)**：
  - 脚本日志页与模型库日志页均新增关键词搜索框（支持不区分大小写子串过滤，联动「运行日志」「操作记录」与「复制全部」）以及 **「自动换行」** 开关（关闭时自动切换双向滚动查看宽表格/长命令）。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 6 条新增译文（共 757 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 新增 `system::tests::test_windows_gpu_csv_pstate_scaling_and_smoothing`、`script::tests::test_external_port_info_and_strict_model_matching`，并扩展 `ui::logs::log_filter_tests::test_filter_log_lines_levels` 回归测试。

### English

#### Fixed
- **Fixed inflated GPU utilization readings on Windows 11 (`src/system.rs`, `src/ui/panels.rs`)**:
  - Added `parse_windows_gpu_csv()` and `smooth_windows_gpu_util()`, extending `nvidia-smi` queries with `pstate,clocks.current.graphics,clocks.max.graphics` (with automatic fallback to the 4-column query): scales down raw NVML `utilization.gpu` by `cur_clock / max_clock` only in low-power idle P-states (`P5`–`P12`, e.g. `P8` at 210 MHz) so WDDM desktop/OpenGL repaints no longer spike idle readings to 20–45%, while preserving unscaled readings in active compute P-states (`P0`–`P3`). Added light EMA smoothing with immediate snap on large (≥35%) load transitions and a Windows hover tooltip on the top-bar GPU chip.
  - Moved `ctx.request_repaint_after(...)` after resetting `self.last_refresh` in `panels.rs` to eliminate an unnecessary 0ms back-to-back OpenGL repaint right as `nvidia-smi` spawns.
- **Tightened Model Library Strata direct-launch detection (`src/script/process.rs`, `src/main.rs`)**:
  - Removed stale persisted `port_override` ownership from `model_running()` (requiring live `launch_pid_alive`), tightened `match_model_in_procs()` when `pid_line` is absent and via `strata_procs_mention()`, and pruned stale Model Library `port_overrides` in `refresh_state()`.

#### Added & Improved
- **External port occupation warning banner & one-click Strata config import (`src/script/process.rs`, `src/ui/panels.rs`)**:
  - Added zero-blocking `external_port_info()` reusing cached listening PIDs and process snapshots; when a stopped script or model's port is held by an unmanaged external process, Detail views show an amber warning banner with process name and PID.
  - When the external occupant is a Strata `serve.server --config <path.json>` instance whose JSON exists on disk, the banner offers a one-click **"Import this Strata config"** button.
- **Log panel keyword search & word-wrap toggle (`src/main.rs`, `src/ui/logs.rs`, `src/ui/panels.rs`)**:
  - Added case-insensitive keyword search (wired into Runtime Log, Action History, and Copy All) and a **"Word wrap"** toggle (switching between vertical and 2D scroll) to both Script Log and Model Log tabs.
- **5-language i18n parity**: Added all 6 new strings across `en`, `zh_tw`, `ja`, and `ko` (757 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Added `system::tests::test_windows_gpu_csv_pstate_scaling_and_smoothing` and `script::tests::test_external_port_info_and_strict_model_matching`, and expanded `ui::logs::log_filter_tests::test_filter_log_lines_levels`.

---

## [v1.3.10] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **修复外部未导入脚本使用相同端口时误点亮列表第一条脚本的问题 (`src/script/process.rs`、`src/script/mod.rs`)**：
  - 在 `ModelScript` 中缓存 `strata_config`（`--config` JSON 路径）与 `strata_model`（`--model` 目标），并补齐命令行 `-m`/`--model` 模型文件名提取到 `model_files`。
  - `run_state()` 改用 `port_matches_script()` 按进程命令行精准校验脚本归属：Strata 优先比对 `--config` 指向的 JSON 配置文件（路径或文件名不一致即拒绝认领，哪怕存在过期端口覆盖也不串台），无 `--config` 时核对 `--model`/模型指纹或启动器归属；`llama.cpp` 校验监听进程命令行是否包含本脚本主模型文件。用未导入启动器的外部脚本在同端口启动 Strata 或 `llama-server` 时，不再误将同端口第一条脚本标为「运行中」。

#### 新增与改进 (Added & Improved)
- **macOS 顶栏与状态卡片区分「内存 / 统一内存」并显示 Metal 实际占用 (`src/system.rs`、`src/ui/panels.rs`)**：
  - `parse_macos_gpu_stats()` 同步解析 `IOAccelerator` 的 `In use system memory`（Metal 实际占用字节），在 Apple Silicon 上展示为 `已用/总量 GB (Metal X.XG)`；顶栏与状态卡片在 macOS 上分别显示「内存」「统一内存」而非「显存」。
- **导入脚本路径绝对化支持工作目录切换与相对引擎二进制 (`src/script/tune.rs`)**：
  - 扩展 `absolutize_imported_script_paths()`，同步将外部脚本中的 `cd /d "%~dp0"`、`cd "$(dirname "$0")"`、`BIN=`/`SERVER=`/`LLAMA_DIR=` 及行首存在的相对引擎路径（如 `.\llama-server.exe`、`./llama-server`）转换为规范绝对路径。
- **导入配置备份前自动留存回滚快照 (`src/config.rs`、`src/ui/panels.rs`)**：
  - 新增 `snapshot_before_import()`，还原备份覆盖 `config.json` 与 `models.json` 前自动在配置目录生成 `backup-before-import.<ts>.json`（保留最近 5 份），误导入旧备份时可直接重新导入该快照一键回退。
- **日志面板与 Strata 调参输出增强 (`src/ui/logs.rs`、`src/ui/panels.rs`、`src/ui/tune.rs`)**：
  - 脚本日志页与模型库日志页新增「复制全部」按钮与 `全部` / `WARN+` / `ERROR` 级别快速筛选，方便快速定位 OOM 或参数报错；Strata 调参实时输出区同步新增「复制全部」按钮。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 6 条新增译文（共 751 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 新增 `test_port_matches_script_prevents_external_strata_false_positive`、`log_filter_tests::test_filter_log_lines_levels`，并扩展 `test_macos_parsers`、`test_backup_export_and_import_roundtrip` 与 `test_absolutize_imported_script_paths_and_convert_strata` 回归测试。

### English

#### Fixed
- **Fixed external unimported scripts falsely lighting up the first script on the same port (`src/script/process.rs`, `src/script/mod.rs`)**:
  - Cached `strata_config` (`--config` JSON path) and `strata_model` (`--model` target) on `ModelScript`, and populated `model_files` from inline `-m`/`--model` flags as well.
  - Replaced broad kind-only port matching in `run_state()` with `port_matches_script()`, verifying `--config` JSON identity (or `--model`/model fingerprint/launcher ownership) for Strata and primary model filename for `llama.cpp` so an external unimported script running on the same port no longer marks the first imported script as running.

#### Added & Improved
- **macOS Unified Memory / Metal memory reporting (`src/system.rs`, `src/ui/panels.rs`)**:
  - Extended `parse_macos_gpu_stats()` to extract `In use system memory` (Metal active allocation) from `IOAccelerator` and display `used/total GB (Metal X.XG)`; switched macOS top-bar and status card labels from "VRAM" to "Mem" / "Unified Memory".
- **Extended imported script path absolutization (`src/script/tune.rs`)**:
  - Updated `absolutize_imported_script_paths()` to also rewrite `cd /d "%~dp0"`, `cd "$(dirname "$0")"`, `BIN=`/`SERVER=`/`LLAMA_DIR=`, and leading relative engine binaries (e.g. `.\llama-server.exe`, `./llama-server`) when present in the source folder.
- **Automatic pre-import rollback snapshot (`src/config.rs`, `src/ui/panels.rs`)**:
  - Added `snapshot_before_import()` to save `backup-before-import.<ts>.json` (pruned to the latest 5) before restoring a config backup so users can roll back in one click.
- **Log panel & Strata tune output enhancements (`src/ui/logs.rs`, `src/ui/panels.rs`, `src/ui/tune.rs`)**:
  - Added "Copy All" and `All` / `WARN+` / `ERROR` quick filters to both Script and Model Log tabs, plus "Copy All" for Strata auto-tune output.
- **5-language i18n parity**: Added all 6 new strings across `en`, `zh_tw`, `ja`, and `ko` (751 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Added `test_port_matches_script_prevents_external_strata_false_positive` and `log_filter_tests::test_filter_log_lines_levels`, and expanded `test_macos_parsers`, `test_backup_export_and_import_roundtrip`, and `test_absolutize_imported_script_paths_and_convert_strata`.

---

## [v1.3.9] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **修复 macOS 上 GPU 占用率始终显示 `-` 的问题 (`src/system.rs`)**：
  - 新增 `parse_macos_gpu_stats()`，在 `probe_macos_memory()` 中通过 `ioreg -r -d 1 -w 0 -c IOAccelerator` 免 root 实时读取 `PerformanceStatistics` 中的 `Device Utilization %`（兼容回退 `Renderer Utilization %` / `GPU Activity(%)`）以及可选 `Temperature(C)`，Apple Silicon（M1～M4）与 Intel/AMD Mac 顶部栏和状态卡片均可实时显示 GPU 占用率。
- **修复外部导入 `.bat`/`.sh` 脚本相对路径断链 (`src/script/tune.rs`、`src/ui/panels.rs`)**：
  - 新增 `absolutize_imported_script_paths()`，导入 UTF-8 脚本并复制到 `scripts/<kind>/` 前，自动将基于原目录的相对路径或 `%~dp0` 引用的 `--config`、`-m`/`--model`/`--model-path`、`--mmproj` 及 `MODEL=`/`MMPROJ=` 改写为规范绝对路径，彻底避免导入后找不到配置文件或模型文件（非 UTF-8/GBK 脚本保持原样拷贝不破坏编码）。

#### 新增与改进 (Added & Improved)
- **无 `--config` 的 Strata 脚本支持原地「关联 Strata 配置 (.json)」 (`src/script/tune.rs`、`src/ui/panels.rs`、`src/ui/tune.rs`)**：
  - 新增 `convert_script_to_strata_config()`，在脚本详情页与 Strata 调参页为未关联 JSON 的 Strata 脚本提供「关联 Strata 配置 (.json)」按钮，一键原地转为运行配置包装脚本，完整保留原编号、名称与备注并即刻解锁自定义 `mmproj` 与高级参数编辑。
- **`mmproj` 文件存在性检查增加 4 秒 TTL 缓存 (`src/ui/helpers.rs`、`src/ui/panels.rs`、`src/ui/tune.rs`)**：新增 `file_exists_cached()` 替代每帧同步 `Path::is_file()`，避免在休眠机械盘或 SMB 网络共享盘上频繁 `stat` 影响帧率。
- **一键「备份与还原」配置与模型库 (`src/config.rs`、`src/ui/helpers.rs`、`src/ui/settings.rs`、`src/ui/panels.rs`)**：
  - 新增 `AppBackup`、`export_backup()`、`import_backup()` 与跨平台保存对话框 `pick_save_backup_file()`，在「设置 → 基本」提供「导出配置备份 / 导入配置备份」，一键迁移 `config.json` 与 `models.json` 并即时刷新界面主题、语言、代理与路径。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 12 条新增译文（共 745 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 新增 `test_macos_parsers` 中的 `ioreg` Apple Silicon/dGPU 解析断言、`config::tests::test_backup_export_and_import_roundtrip` 与 `test_absolutize_imported_script_paths_and_convert_strata` 回归测试。

### English

#### Fixed
- **Fixed macOS GPU utilization always showing `-` (`src/system.rs`)**:
  - Added `parse_macos_gpu_stats()` and queried `ioreg -r -d 1 -w 0 -c IOAccelerator` (no root required) in `probe_macos_memory()` to read `Device Utilization %` (with fallback to `Renderer Utilization %` / `GPU Activity(%)`) and optional `Temperature(C)`, enabling live GPU utilization display on Apple Silicon (M1–M4) and Intel/AMD Macs.
- **Fixed broken relative paths when importing external `.bat`/`.sh` scripts (`src/script/tune.rs`, `src/ui/panels.rs`)**:
  - Added `absolutize_imported_script_paths()` so relative or `%~dp0` references in `--config`, `-m`/`--model`/`--model-path`, `--mmproj`, and `MODEL=`/`MMPROJ=` are rewritten to canonical absolute paths based on the source directory before copying into `scripts/<kind>/` (non-UTF-8/GBK scripts remain untouched via raw copy).

#### Added & Improved
- **In-place "Link Strata Config (.json)" for Strata scripts without `--config` (`src/script/tune.rs`, `src/ui/panels.rs`, `src/ui/tune.rs`)**:
  - Added `convert_script_to_strata_config()` and exposed a "Link Strata Config (.json)" button in both Script Detail and Strata Tune, converting legacy Strata scripts in-place while preserving `@num`, `@name`, and `@note` and unlocking custom `mmproj` and advanced JSON settings.
- **4-second TTL cache for `mmproj` existence checks (`src/ui/helpers.rs`, `src/ui/panels.rs`, `src/ui/tune.rs`)**: Replaced per-frame `Path::is_file()` checks with `file_exists_cached()` to avoid repeated `stat` stalls on sleeping HDDs or SMB shares.
- **One-click Backup & Restore (`src/config.rs`, `src/ui/helpers.rs`, `src/ui/settings.rs`, `src/ui/panels.rs`)**:
  - Added `AppBackup`, `export_backup()`, `import_backup()`, and cross-platform `pick_save_backup_file()` in Settings -> General to export/restore `config.json` and `models.json` in one click with live UI refresh.
- **5-language i18n parity**: Added all 12 new strings across `en`, `zh_tw`, `ja`, and `ko` (745 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Expanded `test_macos_parsers` for `ioreg` GPU utilization/temperature parsing, and added `config::tests::test_backup_export_and_import_roundtrip` and `test_absolutize_imported_script_paths_and_convert_strata`.

---

## [v1.3.8] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **修复 Win11 已导入 `.bat` 脚本不显示自定义 `mmproj` 且无法启动调参的问题 (`src/script/tune.rs`、`src/script/mod.rs`、`src/ui/tune.rs`)**：
  - **批处理变量与路径展开**：新增 `expand_script_vars()`（支持多轮展开 `set "K=V"` / `set K=V`、`%~dp0`、`%LOCALAPPDATA%`、`%USERPROFILE%`、`%APPDATA%`、`%VAR%` 与 `$HOME`，并防护自引用变量死循环）；`strata_run_config_path()` 先展开变量再校验 `.json` 后缀与 Windows 绝对路径，解决 Win11 已导入 `run-*.bat` 中通过 `%CFG%` / `%LOCALAPPDATA%` / `%~dp0` 引用 JSON 时识别失败、导致不显示自定义 `mmproj` 视觉配置的问题。
  - **Strata 调参对象自动补齐**：新增 `strata_model_from_config()`；当导入的 Strata `.bat` 脚本不含 `--model` 参数时，自动回退读取 `--config` JSON 中的 `model_name`（或 `--model-path` / `MODEL=` 变量），恢复「查看调参计划」与「开始自动调参」按钮可用。
  - **`llama.cpp` 导入脚本一键优化与回写增强**：新增 `extract_model_path_in()` 与 `infer_llama_dir_from_content()`，支持直接解析命令行 `-m` / `--model` / `--model-path`（无需 `set MODEL=`）并自动从命令行 `llama-server.exe` 路径推断同目录 `llama-bench.exe`；`insert_llama_flag()` 支持回退至 `%BIN% -m ...` 命令行追加 `--mmproj` 与调参项；`detect_kind_from_content()` 补齐 `strata launch` 与 `strata.exe` 识别。
  - 无 `--config` 的 `strata launch` 脚本在视觉行补齐清晰提示，引导直接导入 Strata `.json` 配置以指定自定义 `mmproj`。

#### 改进与新增 (Improved & Added)
- **消除脚本详情页 Strata 配置的每帧磁盘 I/O (`src/main.rs`、`src/ui/panels.rs`)**：新增 `detail_strata_cfg_key` / `detail_strata_cfg_path` / `detail_strata_cfg_exists` 缓存，仅在切换脚本、`refresh()` 或重新指定 JSON 时读盘校验。
- **全场景自定义 `mmproj` 文件缺失告警 (`src/ui/panels.rs`、`src/ui/tune.rs`)**：在模型详情、`llama.cpp` 模型/脚本调参页及 Strata 视觉配置中，当非空自定义 `mmproj` 路径不存在时统一显示红色「⚠ 视觉文件不存在（可能已被移动或删除）」提醒。
- **一键场景预设模板 (`src/ui/tune.rs`)**：在 `llama.cpp`（模型库与脚本）与 `Strata`（模型库与脚本）调参页新增「场景预设」快捷按钮：
  - `llama.cpp`：**超长上下文省显存** / **代码 / 思考优先** / **多并发服务**。
  - `Strata`：**超长上下文省显存** / **代码 / 速度优先** / **多并发服务**。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 13 条新增译文（共 733 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 新增 `test_win11_imported_bat_var_expansion_and_model_fallback` 回归测试，覆盖 `%CFG%` / `%~dp0` 展开、自引用防死循环、`strata_model_from_config`、`extract_model_path_in`、`%BIN%` 回写 `--mmproj` 与 `strata launch` 分类识别。

### English

#### Fixed
- **Fixed Win11 imported `.bat` scripts not showing custom `mmproj` or failing to start tuning (`src/script/tune.rs`, `src/script/mod.rs`, `src/ui/tune.rs`)**:
  - **Batch variable & path expansion**: Added `expand_script_vars()` (multi-pass expansion of `set "K=V"`, `%~dp0`, `%LOCALAPPDATA%`, `%USERPROFILE%`, `%APPDATA%`, `%VAR%`, and `$HOME` with self-reference loop protection); `strata_run_config_path()` now expands variables before checking `.json` and Windows absolute paths so Win11 imported `run-*.bat` scripts resolve their JSON and display custom `mmproj` settings.
  - **Strata auto-tune target fallback**: Added `strata_model_from_config()`; when an imported Strata `.bat` omits `--model`, the tune tab falls back to `model_name` from its `--config` JSON (or `--model-path` / `MODEL=`), re-enabling "Show plan" and "Start auto-tune".
  - **`llama.cpp` imported `.bat` benchmark & writeback**: Added `extract_model_path_in()` and `infer_llama_dir_from_content()` to parse inline `-m` / `--model` / `--model-path` without `set MODEL=` and locate `llama-bench.exe` beside `llama-server.exe`; updated `insert_llama_flag()` to fall back to `%BIN% -m ...` lines; added `strata launch` and `strata.exe` to `detect_kind_from_content()`.
  - Added a clear hint for `strata launch` scripts without `--config` guiding users to import the Strata `.json` config for custom `mmproj` paths.

#### Improved & Added
- **Eliminated per-frame disk I/O in Script Detail (`src/main.rs`, `src/ui/panels.rs`)**: Cached `detail_strata_cfg_path` and `detail_strata_cfg_exists` per script, refreshing only on selection change, `refresh()`, or relink.
- **Missing custom `mmproj` warning everywhere (`src/ui/panels.rs`, `src/ui/tune.rs`)**: Displayed a red missing-file warning whenever a non-empty custom `mmproj` path does not exist on disk across Model Detail, `llama.cpp` Tune, and Strata Vision Config.
- **One-click Preset Templates (`src/ui/tune.rs`)**: Added quick preset buttons for both `llama.cpp` ("Long Context (Low VRAM)", "Coding / Reasoning", "Multi-Slot Server") and `Strata` ("Long Context (Low VRAM)", "Coding / Speed", "Multi-Slot Server").
- **5-language i18n parity**: Added all 13 new strings across `en`, `zh_tw`, `ja`, and `ko` (733 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Added `test_win11_imported_bat_var_expansion_and_model_fallback` covering `%CFG%`/`%~dp0` expansion, self-reference safety, `strata_model_from_config`, `extract_model_path_in`, `%BIN%` `--mmproj` writeback, and `strata launch` kind detection.

---

## [v1.3.7] - 2026-12-07

### 简体中文

#### 新增 (Added)
- **Strata 运行配置（`strata-*.json`）原生高级参数可视化 (`src/script/tune.rs`、`src/ui/tune.rs`)**：
  - 新增 `StrataConfigExtra` 与 `load/save_strata_extra_from_config()`，在 Strata 调参页增加「Strata 运行配置高级参数（资源与投机）」折叠区，支持编辑并回写 `vram_reserve_mib`（显存预留 MiB，同步更新 `ui_reserve_applied`）、`ui_resource_profile`（`performance` / `balanced` / `memory`）、`--spec`（投机步数）、`--spec-min-p`（投机最小概率阈值）、`--expert-cache`（专家缓存）与 `--prefill`（预填策略），均附带 `ⓘ` 参数说明。
  - `StrataVisionConfig` 扩展支持直接编辑 `vision.max_tokens` 与 `vision.threads`（带悬浮说明）。
- **Strata 配置文件路径展示、缺失检测与「重新指定 JSON」 (`src/ui/panels.rs`、`src/script/tune.rs`、`src/ui/helpers.rs`)**：
  - 导入型 Strata 脚本详情页直接展示 `--config` 指向的 JSON 路径并检测文件是否存在：存在时提供「打开所在位置」「用默认编辑器打开」「重新指定 JSON」；若原 JSON 已被移动或删除，显示红色缺失提醒并支持一键「重新指定 JSON」（经 `update_strata_run_config_path()` 安全写回脚本并即时刷新调参页）。
- **一键「复制启动命令」 (`src/script/launch.rs`、`src/ui/panels.rs`)**：
  - 抽取 `build_llama_direct_args()` 并新增 `format_model_launch_command()` 与 `format_script_launch_command()`，在侧边栏右键菜单与脚本/模型详情页均提供「复制启动命令」按钮，一键复制完整终端命令便于调试复现。

#### 改进与修复 (Improved & Fixed)
- **去掉重复的「关于」入口 (`src/main.rs`、`src/ui/panels.rs`、`src/ui/logs.rs`、`src/ui/library.rs`)**：
  - 移除顶部标签栏重复的「关于」标签页（保留「设置 → 关于」唯一入口），顶部栏更新徽标点击后直接跳转至「设置 → 关于」。
- **修复删除 Strata 脚本后元数据缓存残留 (`src/ui/panels.rs`)**：删除脚本时同步清理 `self.strata_meta_path`，避免同路径重新导入时读到旧缓存。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 29 条新增译文（共 720 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 扩展 `test_strata_json_config_vision_and_gpu_roundtrip` 覆盖 `vision.max_tokens`/`threads`、`StrataConfigExtra` 往返读写与 `update_strata_run_config_path()`；新增 `test_format_model_launch_command` 单元测试。

### English

#### Added
- **Native advanced fields UI for Strata run configs (`strata-*.json`) (`src/script/tune.rs`, `src/ui/tune.rs`)**:
  - Added `StrataConfigExtra` and `load/save_strata_extra_from_config()` with a collapsible "Strata Run-Config Advanced (Resources & Speculative)" section to edit `vram_reserve_mib` (syncing `ui_reserve_applied`), `ui_resource_profile` (`performance` / `balanced` / `memory`), `--spec`, `--spec-min-p`, `--expert-cache`, and `--prefill`, each with `ⓘ` tooltips.
  - Extended `StrataVisionConfig` to edit `vision.max_tokens` and `vision.threads` directly.
- **Strata JSON path display, missing-file detection & "Relink JSON" (`src/ui/panels.rs`, `src/script/tune.rs`, `src/ui/helpers.rs`)**:
  - Script Detail now displays the `--config` JSON path for Strata config-backed scripts with quick "Reveal", "Open in Default Editor", and "Relink JSON" actions, highlighting a red warning if the referenced JSON was moved or deleted.
- **One-click "Copy Launch Command" (`src/script/launch.rs`, `src/ui/panels.rs`)**:
  - Extracted `build_llama_direct_args()` and added `format_model_launch_command()` / `format_script_launch_command()`, exposed in both sidebar context menus and Detail views for quick terminal reproduction.

#### Improved & Fixed
- **Removed duplicate "About" tab (`src/main.rs`, `src/ui/panels.rs`, `src/ui/logs.rs`, `src/ui/library.rs`)**:
  - Removed the redundant top-bar About tab (keeping Settings -> About as the single About page) and routed the top-bar update badge straight to Settings -> About.
- **Cleared `strata_meta_path` on script deletion (`src/ui/panels.rs`)**: Prevents stale cached metadata if a script is re-imported at the same path.
- **5-language i18n parity**: Added all 29 new strings across `en`, `zh_tw`, `ja`, and `ko` (720 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Expanded `test_strata_json_config_vision_and_gpu_roundtrip` for `vision.max_tokens`/`threads`, `StrataConfigExtra`, and `update_strata_run_config_path()`; added `test_format_model_launch_command`.

---

## [v1.3.6] - 2026-12-07

### 简体中文

#### 新增 (Added)
- **支持直接导入 Strata 运行配置 `.json` 文件 (`src/script/tune.rs`、`src/ui/panels.rs`、`src/ui/helpers.rs`)**：
  - 新增 `is_strata_json_config()` 与 `import_strata_json_config()`，可直接识别 Strata 原生生成的运行配置（如 `strata-iq3_xxs.json`，自动解析 `model_name`、`port`、`cwd`、`args`、`gpu` 与 `vision` 字段），自动定位嵌入式 Python 与 `serve/server.py` 并在 `scripts/strata/` 生成规范包装启动脚本，完整保留 `--pack`、`--ple-gguf`、`--mtp`、`--expert-profile` 等全部原生参数。
  - 同时支持通过左侧「导入脚本」按钮（文件选择器新增 `.json` 过滤）与**全局拖拽 `.json` 到窗口**一键导入，导入后自动选中并跳转至「调参」页。
- **全场景支持自由指定视觉投影文件 `mmproj` 路径 (`src/ui/tune.rs`、`src/ui/panels.rs`、`src/ui/library.rs`、`src/script/tune.rs`)**：
  - 不再局限于寻找模型同目录的 `mmproj` 文件，新增跨平台 `pick_mmproj_file()` 文件选择器，支持从任意目录指定或清除 `mmproj-*.gguf`：
    - **Strata 运行配置调参页**：新增 `StrataVisionConfig` 与 `load/save_strata_vision_to_config()`，可直接开关 `ui_vision_enabled`、切换 `CPU`/`GPU`（`vision.gpu`）、浏览并写回任意路径的 `vision.mmproj`（保留 `exe`、`model`、`threads` 等其它字段，并同步 `--vision` 标志），同时支持读写顶层 `gpu` 设备号。
    - **模型库详情页 / 调参页 / 列表卡片**：模型详情与 `llama.cpp` 调参页新增可编辑「视觉文件 (`mmproj`)」路径、浏览与清除按钮；模型库列表「添加视觉 / 更换视觉」不再因同目录无文件而禁用，点击即可浏览任意目录选择。
    - **`llama.cpp` 脚本调参页**：`TuneParams` 新增 `mmproj` 字段，支持解析（含已注释行）并可视化指定/浏览自定义 `--mmproj` 路径，保存后自动写回脚本（含空格路径自动加引号）。
- **Strata 与 `llama.cpp` 全量参数悬浮说明 (`src/ui/tune.rs`)**：
  - 新增带 `ⓘ` 图标的 `param_label()` 参数标签，为 Strata（对齐 Strata 原生 UI）与 `llama.cpp`（对齐 `llama-server --help`）的全部核心参数、草稿/KV/多卡/思考选项及布尔开关补齐清晰悬浮说明。
- **左侧边栏快速搜索与右键菜单增强 (`src/ui/panels.rs`、`src/script/comfy.rs`)**：
  - 侧边栏新增快速搜索框（支持 `Ctrl+F` / `Cmd+F` 快捷聚焦、`Esc` 与 `×` 一键清空），按名称、编号、端口或引擎实时过滤脚本与模型库条目。
  - 右键快捷菜单新增 **▶ 启动 / 停止**（脚本与模型库条目均可直接启停）以及脚本专属的 **用默认编辑器打开**（新增 `script::open_with_default_app()`：Windows 用记事本打开防误执行 `.bat`，macOS 用 `open -t`，Linux 用 `xdg-open`）。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐 81 条新增译文（共 691 条，0 重复、0 缺失、0 占位符错配）。

#### 测试 (Testing)
- 新增 `test_strata_json_config_vision_and_gpu_roundtrip` 与 `test_tune_params_custom_mmproj_roundtrip` 单元测试，覆盖 Strata `.json` 识别、视觉/GPU 往返读写及 `llama.cpp` 自定义 `--mmproj` 含空格路径往返。

### English

#### Added
- **Direct Strata `.json` run-config import (`src/script/tune.rs`, `src/ui/panels.rs`, `src/ui/helpers.rs`)**:
  - Added `is_strata_json_config()` and `import_strata_json_config()` to recognize Strata-generated run configs (such as `strata-iq3_xxs.json`), automatically extracting `model_name`, `port`, `cwd`, `args`, `gpu`, and `vision`, resolving Python + `serve/server.py`, and generating a clean wrapper script under `scripts/strata/` while preserving all native flags (`--pack`, `--ple-gguf`, `--mtp`, `--expert-profile`, etc.).
  - Works via both the sidebar "Import script" dialog (updated filter includes `.json`) and **global drag-and-drop**, automatically selecting the imported entry and opening its Tune tab.
- **Explicit vision `mmproj` file selection from any directory (`src/ui/tune.rs`, `src/ui/panels.rs`, `src/ui/library.rs`, `src/script/tune.rs`)**:
  - Added cross-platform `pick_mmproj_file()` so users are no longer restricted to auto-discovery in the model's current folder:
    - **Strata run-config Tune tab**: Added `StrataVisionConfig` and `load/save_strata_vision_to_config()` to toggle `ui_vision_enabled`, switch `CPU`/`GPU` (`vision.gpu`), and browse/save `vision.mmproj` from any folder (preserving `exe`/`model`/`threads` and syncing `--vision`), plus reading/writing top-level `gpu`.
    - **Model Library Detail / Tune / Cards**: Added editable `mmproj` path + Browse + Clear in Model Detail and `llama.cpp` Tune; kept the Model Library "Add/Change Vision" button always enabled to browse any folder.
    - **`llama.cpp` Script Tune tab**: Added `TuneParams.mmproj` to parse (including commented lines) and browse/write custom `--mmproj` paths with automatic quoting for spaces.
- **Parameter hover tooltips for Strata & `llama.cpp` (`src/ui/tune.rs`)**:
  - Added `param_label()` with an `ⓘ` indicator and detailed hover explanations across all Strata (aligned with Strata's native UI) and `llama.cpp` parameters and switches.
- **Sidebar quick search & enhanced right-click menu (`src/ui/panels.rs`, `src/script/comfy.rs`)**:
  - Added a sidebar quick-filter search bar (`Ctrl/Cmd+F` to focus, `Esc` / `×` to clear) filtering scripts and Model Library items by name, number, port, or engine.
  - Added **▶ Start / Stop** to both script and Model Library right-click menus and **Open in Default Editor** (`script::open_with_default_app()`: `notepad` on Windows so `.bat` files aren't executed, `open -t` on macOS, `xdg-open` on Linux).
- **5-language i18n parity**: Added all 81 new strings across `en`, `zh_tw`, `ja`, and `ko` (691 entries, 0 duplicates, 0 missing, 0 placeholder mismatches).

#### Testing
- Added `test_strata_json_config_vision_and_gpu_roundtrip` and `test_tune_params_custom_mmproj_roundtrip` unit tests.

---

## [v1.3.5] - 2026-12-07

### 简体中文

#### 新增 (Added)
- **左侧脚本与模型列表支持右键快捷菜单 (`src/ui/panels.rs`、`src/script/comfy.rs`)**：
  - 右键点击左侧任意脚本或模型库条目，弹出快捷菜单，支持 **打开所在位置**（新增 `script::reveal_file()`：Windows 通过 `explorer /select,`、macOS 通过 `open -R` 直接高亮定位到具体脚本或模型文件，Linux 打开所在目录）、**改名**（原地进入重命名）、**复制接口地址** 以及 **删除**（运行/加载/调优中自动禁用保护，且删除非当前选中项时不丢失原有选中状态）。
- **`llama.cpp` 自动下载全平台接入 SHA-256 摘要校验 (`src/engine.rs`)**：
  - Windows (`engine-llama.ps1`) 与 macOS/Linux (`engine-llama.sh`) 读取 GitHub Releases 资产 `digest` 字段并在解压前执行原生 SHA-256 校验（`Get-FileHash` / `shasum -a 256` / `sha256sum`），摘要不匹配时自动删除损坏包并报错，与 `Strata` 和应用自更新安全标准一致。
- **「关于」页新增「查看更新日志」快捷入口 (`src/ui/logs.rs`)**：
  - 当数据目录存在 `update.log` 时自动展示「查看更新日志」按钮，一键定位日志文件方便排查自动更新问题。
- **多语言全量同步**：4 份译文表（`en` / `zh_tw` / `ja` / `ko`）同步补齐全部 610 条键（0 重复、0 缺失）。

### English

#### Added
- **Right-click context menu for sidebar scripts & Model Library entries (`src/ui/panels.rs`, `src/script/comfy.rs`)**:
  - Right-clicking any script or Model Library row opens a context menu with **Reveal in file manager** (new `script::reveal_file()`: highlights the exact file via `explorer /select,` on Windows and `open -R` on macOS, or opens the parent folder on Linux), **Rename** (in-place), **Copy endpoint URL**, and **Delete** (automatically disabled while running/loading/tuning, and preserves current selection when deleting another row).
- **SHA-256 digest verification for `llama.cpp` auto-downloads across all platforms (`src/engine.rs`)**:
  - Both Windows (`engine-llama.ps1`) and macOS/Linux (`engine-llama.sh`) read the GitHub Releases `digest` field and verify the archive via native SHA-256 (`Get-FileHash` / `shasum -a 256` / `sha256sum`) before extraction, deleting corrupt archives on mismatch.
- **Quick "View update log" button on the About page (`src/ui/logs.rs`)**:
  - Automatically displays a "View update log" button whenever `update.log` exists in the app data directory to reveal it in one click.
- **5-language i18n parity**: Added all new strings across `en`, `zh_tw`, `ja`, and `ko` (610 entries, 0 duplicates, 0 missing).

---

## [v1.3.4] - 2026-12-07

### 简体中文

#### 修复 (Fixed)
- **彻底修复 macOS 应用内自动更新无法替换原 `AI Launcher.app` 的问题 (`src/update.rs`)**：
  - **排除 `__MACOSX` 干扰目录**：`ditto -c -k --sequesterRsrc` 打包的 `.zip` 解压时会产生 `__MACOSX/AI Launcher.app`，原先 `find` 未排除该目录且按文件系统顺序返回，命中 `__MACOSX` 后会校验失败或回滚并重新打开旧版；现改为遍历候选 `.app` 显式跳过 `__MACOSX` 并确认 `Contents/MacOS/ai-launcher` 存在（裸二进制提取同步补齐 `-not -path '*/__MACOSX/*'`）。
  - **独立进程组防退出被杀**：`spawn_helper()` 在 Unix 平台启用 `.process_group(0)` 并在脚本开头加入 `trap '' HUP`，避免主进程退出后 macOS LaunchServices 回收进程组提前终止更新助手。
  - **跨卷复制、权限提权与缓存刷新**：替换 `.app` 时支持 `mv || ditto` 跨卷兜底；当目标目录（如 `/Applications`）无普通用户写权限时自动经 `osascript ... with administrator privileges` 弹出 macOS 原生授权框完成替换；替换完成后执行 `touch` 与 `lsregister -f` 刷新访达/Dock 图标与版本缓存，并将更新全过程日志写入 `~/Library/Application Support/ai-launcher/update.log` 便于排查。
  - **检测 macOS App Translocation 只读隔离**：新增 `is_macos_translocated()`，若用户直接从下载目录运行未移入「应用程序」的隔离应用，点击更新时明确提示先拖入「应用程序」文件夹，不再静默重启旧版。

#### 新增 (Added)
- **macOS 与 Linux 一键自动下载/更新 `llama.cpp` 引擎 (`src/engine.rs`)**：
  - 新增 `build_unix_llama_update_script()` 并在 `spawn_llama_update()` 开放非 Windows 支持：macOS 自动匹配 Apple Silicon (Metal) `macos-arm64` / Intel `macos-x64` 预编译包并自动清除 `com.apple.quarantine`；Linux 自动识别 x64 / ARM64 与 CUDA 13/12 / ROCm / Vulkan / CPU 后端包。
  - 支持复用已下载完整包、后台实时 MB/百分比进度心跳、`.tar.gz`/`.zip` 解压、`.old` 原子备份回滚，以及通过 `curl --config -` 安全透传 GitHub Token 与下载代理。
  - 更新设置页 `llama.cpp` 按钮跨平台提示，并补齐 5 语言翻译（606 条全覆盖，0 重复、0 缺失）。

#### 测试 (Testing)
- 扩展 `update::tests::macos_app_bundle_detection_and_zip_update_scripts` 覆盖 `is_macos_translocated()`、`__MACOSX` 过滤、`trap '' HUP` 与 `osascript` 提权回退；新增 `engine::tests::unix_llama_update_script_contains_patterns_and_quarantine_strip` 单元测试。

### English

#### Fixed
- **Fixed macOS in-app auto-update failing to replace the existing `AI Launcher.app` (`src/update.rs`)**:
  - **Excluded `__MACOSX` metadata bundles**: `ditto -c -k --sequesterRsrc` zips contain `__MACOSX/AI Launcher.app`; the previous `find` command could pick it first and abort/reopen the old app. Both `.app` and bare-binary extraction now explicitly skip `__MACOSX` and verify `Contents/MacOS/ai-launcher`.
  - **Detached helper process group**: Added `.process_group(0)` in Unix `spawn_helper()` and `trap '' HUP` in the helper script so macOS LaunchServices teardown never kills the updater when the parent app exits.
  - **Cross-volume fallback, admin elevation & cache refresh**: Added `mv || ditto` fallback, automatic macOS authorization prompt via `osascript ... with administrator privileges` when `/Applications` is not user-writable, `touch` + `lsregister -f` to refresh Finder/Dock metadata, and persistent logging to `~/Library/Application Support/ai-launcher/update.log`.
  - **Detected macOS App Translocation**: Added `is_macos_translocated()` to warn users clearly if the app is running from a read-only translocated path instead of silently reopening the old version.

#### Added
- **One-click `llama.cpp` auto-download & update on macOS and Linux (`src/engine.rs`)**:
  - Added `build_unix_llama_update_script()` and enabled `spawn_llama_update()` on non-Windows: macOS auto-selects Apple Silicon (Metal) `macos-arm64` or Intel `macos-x64` archives and strips `com.apple.quarantine`; Linux auto-detects x64/ARM64 and CUDA 13/12 / ROCm / Vulkan / CPU backends.
  - Supports cached archive reuse, live MB/percent progress heartbeats, `.tar.gz`/`.zip` extraction, `.old` atomic rollback, and secure GitHub token (`curl --config -`) + proxy forwarding.
  - Updated the Settings `llama.cpp` tooltip to be platform-aware across all 5 languages (606 entries, 0 duplicates, 0 missing).

#### Testing
- Expanded `update::tests::macos_app_bundle_detection_and_zip_update_scripts` for `is_macos_translocated()`, `__MACOSX` filtering, `trap '' HUP`, and `osascript` elevation; added `engine::tests::unix_llama_update_script_contains_patterns_and_quarantine_strip`.

---

## [v1.3.3] - 2026-12-07

### 简体中文

#### 新增 (Added)
- **macOS (Apple Silicon) 与 Linux 支持自动下载并安装 Strata 引擎**：
  - `src/engine.rs` 新增 `build_unix_strata_install_script()`、`write_unix_script()` 与 `run_unix_script()`，在 macOS Apple Silicon 与 Linux 上通过 Strata 官方安装脚本（`https://github.com/Niko1221/Strata/releases/latest/download/install.sh`）免管理员权限自动安装至 `~/.local/bin/strata` 与用户数据目录（`~/Library/Application Support/Strata` / `~/.local/share/strata`），支持代理透传、后台心跳保活防超时、实时进度回传与自动识别版本和路径写回；Intel Mac 快速提示暂不支持。
  - 设置页 Strata 引擎卡片按钮文案与悬浮提示改为跨平台自适应，并同步补齐 5 种语言翻译（`en` / `zh_tw` / `ja` / `ko`）。

#### 改进 (Improved)
- **重制符合 Apple macOS HIG 规范的应用图标 (`assets/icon-macos.png`)**：按 1024×1024 画布内嵌 824×824 主体（约 10% 透明留白）、连续超椭圆圆角（squircle）、柔和底部投影与细腻高光内描边生成 macOS 专属图标；`.github/scripts/package-macos-app.sh` 优先采用 `assets/icon-macos.png` 生成全分辨率 `AppIcon.icns`，Dock 与访达中尺寸比例与圆角视觉与原生应用一致。

#### 修复 (Fixed)
- **修复 `engine::has_strata_cmd()` 在 macOS/Linux 恒为 `false`**：补齐非 Windows 平台对 `control/bin/strata`、`bin/strata`、`strata` 与 `components/` 目录的检测。
- **加固应用内自动更新与错误诊断 (`src/update.rs`)**：`download_asset()` 启用 `curl -sSL` 并捕获 stderr，下载失败时展示真实网络/HTTP 错误原因；macOS `.app` 更新脚本在移走旧 `.app` 之前先校验解压包内 `Contents/MacOS/ai-launcher` 存在并补齐 `chmod 755` 权限，防止损坏压缩包破坏现有应用。

#### 测试 (Testing)
- 新增 `engine::tests::unix_strata_install_script_contains_official_url_and_heartbeat` 与 `engine::tests::has_strata_cmd_rejects_empty_and_missing_dir` 单元测试。

### English

#### Added
- **Automatic Strata engine download & install on macOS (Apple Silicon) and Linux**:
  - Added `build_unix_strata_install_script()`, `write_unix_script()`, and `run_unix_script()` in `src/engine.rs` to run the official Strata installer (`https://github.com/Niko1221/Strata/releases/latest/download/install.sh`) without admin privileges into `~/.local/bin/strata` and the user data directory (`~/Library/Application Support/Strata` / `~/.local/share/strata`), with proxy forwarding, heartbeat progress updates, and automatic path/version detection; Intel Macs fail fast with a clear message.
  - Made the Settings Strata install button label and tooltip platform-aware and added translations across all 5 languages (`en`, `zh_tw`, `ja`, `ko`).

#### Improved
- **Native Apple macOS HIG app icon (`assets/icon-macos.png`)**: Rendered a 1024×1024 macOS-styled icon with 824×824 centered artwork (~10% outer padding), continuous squircle rounding, soft drop shadow, and subtle inner rim; updated `.github/scripts/package-macos-app.sh` to build multi-resolution `AppIcon.icns` from `assets/icon-macos.png` so its Dock and Finder sizing matches native macOS apps.

#### Fixed
- **Fixed `engine::has_strata_cmd()` always returning `false` on macOS/Linux**: Added non-Windows checks for `control/bin/strata`, `bin/strata`, `strata`, and `components/`.
- **Hardened in-app self-update & error reporting (`src/update.rs`)**: Switched `download_asset()` to `curl -sSL` with stderr capture so real download failures are surfaced; validated `Contents/MacOS/ai-launcher` and applied `chmod 755` inside extracted macOS `.app` bundles before moving the existing `.app` aside.

#### Testing
- Added `engine::tests::unix_strata_install_script_contains_official_url_and_heartbeat` and `engine::tests::has_strata_cmd_rejects_empty_and_missing_dir` unit tests.

---

## [v1.3.2] - 2026-12-06

### 简体中文

#### 修复 (Fixed)
- **macOS 改为标准 `AI Launcher.app` 应用包（`.zip`）发布**：解决之前裸二进制下载后无应用图标、丢失 `+x` 可执行权限导致双击被「文本编辑」按 UTF-8 打开报错的问题：
  - 新增 `.github/scripts/package-macos-app.sh` 并接入 GitHub Actions，为 **Apple Silicon (`ai-launcher-macos-arm64.zip`)** 与 **Intel (`ai-launcher-macos-x64.zip`)** 自动生成多分辨率 `AppIcon.icns`、`Info.plist`、`chmod 755` 可执行权限、Apple Silicon 必需的 ad-hoc 签名（`codesign --force --deep --sign -` + 严格验签），并通过 `ditto -c -k --sequesterRsrc --keepParent` 打包保留全部权限与图标资源。
- **macOS `.app` 包数据目录规范化**：新增 `engine::macos_app_bundle_root()`，macOS 应用数据目录改为标准 `~/Library/Application Support/ai-launcher/`；从 `AI Launcher.app` 运行时不再把 `scripts/`、`config.json` 或引擎目录写进 `*.app/Contents/MacOS/`（避免破坏代码签名或在升级替换 `.app` 时丢失数据），同时支持在 `.app` 同级放置便携 `scripts/` 目录。
- **适配 macOS `.app.zip` 应用内自动更新**：`platform_asset_name()` 切换为 `ai-launcher-macos-arm64.zip` / `ai-launcher-macos-x64.zip`；`update.rs` 支持校验 ZIP 魔数、使用 `ditto -x -k` 解压、递归清除 `com.apple.quarantine`、整体替换旧 `.app` 并通过 `open -n` 重启（失败自动回滚 `.app.old`）。

#### 文档与测试 (Docs & Testing)
- 更新 `README.md` / `README.zh-CN.md` 的 macOS `.app.zip` 安装与首次运行说明。
- 新增 `macos_app_bundle_detection_and_zip_update_scripts` 单元测试覆盖 `.app` 路径识别与 `.zip` 更新脚本生成。

### English

#### Fixed
- **Packaged macOS releases as native `AI Launcher.app` bundles (`.zip`)**: Fixes the issue where downloading raw Mach-O binaries showed no app icon and lost `+x` permissions, causing Finder double-click to open them in TextEdit with a UTF-8 encoding error:
  - Added `.github/scripts/package-macos-app.sh` in GitHub Actions for **Apple Silicon (`ai-launcher-macos-arm64.zip`)** and **Intel (`ai-launcher-macos-x64.zip`)** with multi-resolution `AppIcon.icns`, `Info.plist`, `chmod 755`, ad-hoc code signing (`codesign --force --deep --sign -` + strict verification), and `ditto -c -k --sequesterRsrc --keepParent` zipping.
- **Proper macOS `.app` bundle data storage**: Added `engine::macos_app_bundle_root()` and switched macOS `appdata_dir()` to `~/Library/Application Support/ai-launcher/`; running from `AI Launcher.app` no longer writes `scripts/`, `config.json`, or engines inside `*.app/Contents/MacOS/` (preserving code signatures and user data across upgrades), while still honoring a sibling portable `scripts/` folder if present.
- **macOS `.app.zip` self-update support**: Updated `platform_asset_name()` to `ai-launcher-macos-arm64.zip` / `ai-launcher-macos-x64.zip` and extended `update.rs` to validate ZIP headers, extract with `ditto -x -k`, strip `com.apple.quarantine` recursively, atomically replace the `.app` bundle, and relaunch via `open -n` with `.app.old` rollback on failure.

#### Docs & Testing
- Updated `README.md` and `README.zh-CN.md` with macOS `.app.zip` install and Gatekeeper instructions.
- Added `macos_app_bundle_detection_and_zip_update_scripts` unit tests covering `.app` bundle detection and `.zip` updater script generation.

---

## [v1.3.1] - 2026-12-06

### 简体中文

#### 修复 (Fixed)
- **修复 macOS GitHub Actions 构建失败 (`macos-14` 已退役)**：`.github/workflows/build.yml` 将 `build-macos-arm64` 与 `build-macos-x64` 从已退役的 `macos-14` 升级为 `macos-15`（Apple Silicon ARM64），解决 `The configuration 'macos-14-arm64-us-default' is not supported` 报错。
- **修复 macOS `kill_pid_tree` 漏杀多层孙进程且无超时保护**：`src/script/process.rs` 新增 `collect_descendant_pids()`，在 macOS 上通过 `ps -axo pid=,ppid=` 递归收集整棵进程子树并统一 `SIGTERM → SIGKILL` 清理，解决无 `setsid` 时 `bash` 派生的多层 `llama-server` / `python` 孙进程残留问题；同步为全平台 `kill_pid_tree` 与 `launch.rs` 非 Windows `pkill` 兜底调用补齐 3~5 秒超时保护。
- **修复 macOS `pid_alive` 将僵尸进程误判为存活**：无 `/proc` 平台不再使用对僵尸进程 (`Z`) 仍返回 0 的 `kill -0`，改为 `ps -o stat= -p <pid>` 并通过 `parse_unix_ps_stat_alive()` 排除 `Z`/`X` 状态。
- **修复 macOS Strata 组件目录与根目录选择/字体边界**：`strata_components_dir_with_hint()` 补齐 `~/Library/Application Support/Strata/components` 探测；`pick_directory()` 选中 `/` 根目录时不再因剥离末尾 `/` 变为空串；`cjk_font_candidates()` / `jp_font_candidates()` 适配 macOS 15+ 实际系统字体（补入 `STHeiti Medium.ttc` 与 `Hiragino Sans GB.ttc`）。
- **增强 macOS 自动更新兼容性**：`update.rs` 的 Unix 更新脚本在 `chmod +x` 后自动尝试 `xattr -d com.apple.quarantine` 移除隔离属性，避免新版二进制被 Gatekeeper 拦截。

#### 测试 (Testing)
- 新增 `test_collect_descendant_pids_and_unix_ps_stat` 单元测试覆盖递归进程子树收集与 Unix `ps stat` 僵尸状态过滤。

### English

#### Fixed
- **Fixed macOS GitHub Actions failure (retired `macos-14` runner)**: Migrated `build-macos-arm64` and `build-macos-x64` in `.github/workflows/build.yml` from retired `macos-14` to `macos-15` (resolving `The configuration 'macos-14-arm64-us-default' is not supported`).
- **Fixed incomplete grandchild cleanup & missing timeouts in `kill_pid_tree` on macOS**: Added `collect_descendant_pids()` in `src/script/process.rs` to recursively collect all descendant PIDs via `ps -axo pid=,ppid=` on macOS before `SIGTERM -> SIGKILL`, and routed `kill_pid_tree` plus non-Windows `pkill` fallbacks in `launch.rs` through `run_cmd_timeout`.
- **Fixed zombie processes reported as alive in macOS `pid_alive`**: Replaced `kill -0` (which succeeds on zombie processes) with `ps -o stat= -p <pid>` and `parse_unix_ps_stat_alive()` to exclude `Z`/`X` states.
- **Fixed macOS Strata components lookup, root-folder picker & macOS 15+ font fallbacks**: Added `~/Library/Application Support/Strata/components` to `strata_components_dir_with_hint()`, preserved `"/"` in macOS `pick_directory()`, and added `STHeiti Medium.ttc` and `Hiragino Sans GB.ttc` to macOS font fallbacks.
- **Hardened macOS self-update**: Added best-effort `xattr -d com.apple.quarantine` in `build_unix_update_script()` after `chmod +x` so updated binaries are not blocked by Gatekeeper.

#### Testing
- Added `test_collect_descendant_pids_and_unix_ps_stat` covering recursive descendant PID collection and Unix `ps stat` zombie filtering.

---

## [v1.3.0] - 2026-12-06

### 简体中文

#### 新增 (Added)
- **5 语言国际化支持 (`src/i18n/`)**：
  - 将原先单文件 `src/i18n.rs` 重构为模块化 `src/i18n/`（`mod.rs`、`en.rs`、`zh_tw.rs`、`ja.rs`、`ko.rs`），完整覆盖全部 596 条界面文案，支持 **简体中文**、**繁體中文**、**English**、**日本語**、**한국어** 五种语言。
  - 宿主机语言自动探测：Windows `GetUserDefaultUILanguage` 精准区分简/繁中文（`0x0404` / `0x0c04` / `0x1404`）、日语（`0x11`）与韩语（`0x12`）；macOS 支持环境变量与 `defaults read -g AppleLanguages` 回退；Linux 读取 `LC_ALL` / `LC_MESSAGES` / `LANG`。
  - 设置页「界面」语言切换栏升级为自适应换行展示全部 5 种语言；`setup_fonts()` 与 `warm_up_fonts()` 新增日文（`cjk_jp`）与韩文（`cjk_kr`）系统字体回退链，消除多语言切换缺字方框。
- **全量 macOS 支持（Apple Silicon Metal & Intel）**：
  - 原生文件/文件夹选择器：通过 `osascript` 实现 macOS 原生 Finder 对话框（主动省略 `of type` 过滤，避免未注册 UTI 的 `.gguf` / `.strata` 文件灰显无法选择）。
  - 系统监控与环境检测：新增 macOS 统一内存探测（`vm_stat` + `sysctl hw.memsize`）、物理核心数（`sysctl hw.physicalcpu`）、Metal GPU 探测（`system_profiler SPDisplaysDataType`）、深色模式跟随（`defaults read -g AppleInterfaceStyle`）、局域网 IP 探测（`ifconfig`）与进程枚举（`ps -axo pid=,ucomm=,args=`）。
  - 引擎发现与自动调优：macOS 自动识别 Homebrew（`/opt/homebrew/bin`、`/usr/local/bin`）及 `~/Library/Application Support/Strata` 下的 `llama-server` / `strata`；自动调优按统一内存 75% 作为 Metal 显存预算，并按真实物理核心数设置 `threads`。
  - 自动更新与 CI/Release：内置自动更新支持匹配 `ai-launcher-macos-arm64` 与 `ai-launcher-macos-x64` 产物；`.github/workflows/build.yml` 新增 `build-macos-arm64` 与 `build-macos-x64` 构建、测试、Clippy 与自动发布任务。
- **完善中英文文档 (`README.md` / `README.zh-CN.md`)**：同步更新 3 平台支持、5 语言 UI、macOS 安装与编译指南、内置自动更新、全局拖拽导入及新版 `llama.cpp` / `Strata` 参数说明。

#### 修复 (Fixed)
- **修复 `open_firewall` 多语言下错误误判**：改为返回结构化 `(bool, String)` 元组，替代对 `"失败"` / `"failed"` 子串的脆弱匹配，并补充 macOS 防火墙设置指引。
- **修复多处平台与文案硬编码**：本地化 `env_report()` 全部标签和设置页 Strata 主引擎族名称；按操作系统区分缺失 `llama-server`（Linux/macOS）与 `llama-server.exe`（Windows）提示；将 Linux sysfs 探测与 `kdialog_available()` 严格限定在非 Windows / 非 macOS 平台，避免 macOS 编出死代码或无效探测。

#### 测试 (Testing)
- 新增 `i18n::tests::all_translation_tables_are_consistent`、`i18n::tests::lang_codes_and_locale_detection`、`system::tests::test_macos_parsers` 单元测试，并扩展 `test_pick_platform_asset` 覆盖 macOS ARM64 / x64 资产匹配。

### English

#### Added
- **5-language i18n support (`src/i18n/`)**:
  - Modularized `src/i18n.rs` into `src/i18n/` (`mod.rs`, `en.rs`, `zh_tw.rs`, `ja.rs`, `ko.rs`) covering all 596 UI strings across **Simplified Chinese**, **Traditional Chinese**, **English**, **Japanese**, and **Korean**.
  - Host locale auto-detection: Windows `GetUserDefaultUILanguage` distinguishes Simplified vs. Traditional Chinese (`0x0404` / `0x0c04` / `0x1404`), Japanese (`0x11`), and Korean (`0x12`); macOS reads env vars with `defaults read -g AppleLanguages` fallback; Linux reads `LC_ALL` / `LC_MESSAGES` / `LANG`.
  - Updated the Settings language switcher to wrap all 5 languages cleanly and added Japanese (`cjk_jp`) and Korean (`cjk_kr`) fallback font chains in `setup_fonts()` / `warm_up_fonts()`.
- **Full macOS support (Apple Silicon Metal & Intel)**:
  - Native Finder file/folder dialogs via `osascript` (omitting `of type` so unregistered `.gguf` / `.strata` UTIs are never greyed out).
  - System status & environment diagnostics: Unified Memory probing (`vm_stat` + `sysctl hw.memsize`), physical core count (`sysctl hw.physicalcpu`), Metal GPU report (`system_profiler SPDisplaysDataType`), dark-mode detection (`defaults read -g AppleInterfaceStyle`), LAN IP parsing (`ifconfig`), and process enumeration (`ps -axo pid=,ucomm=,args=`).
  - Engine discovery & auto-tune: auto-detects `llama-server` and `strata` in Homebrew (`/opt/homebrew/bin`, `/usr/local/bin`) and `~/Library/Application Support/Strata`; auto-tune uses 75% of Unified Memory as the Metal VRAM budget and exact physical core count.
  - Self-update & CI/Release: added `ai-launcher-macos-arm64` and `ai-launcher-macos-x64` asset matching in `platform_asset_name()` and added `build-macos-arm64` / `build-macos-x64` jobs (test, clippy, release) to `.github/workflows/build.yml`.
- **Updated bilingual documentation (`README.md` / `README.zh-CN.md`)**: Documented 3-platform support, 5-language UI, macOS setup & build steps, in-app self-update, global drag-and-drop, and modern `llama.cpp` / `Strata` parameters.

#### Fixed
- **Fixed fragile localized substring check on `open_firewall` results**: Changed `open_firewall()` to return `(bool, String)` instead of checking for `"失败"` / `"failed"`, and added macOS Firewall guidance.
- **Fixed platform-specific & hardcoded UI strings**: Localized all `env_report()` labels and the primary Strata family label; made the missing `llama-server` warning platform-aware (`llama-server.exe` on Windows vs `llama-server` on macOS/Linux); gated Linux sysfs probes and `kdialog_available()` cleanly so macOS builds stay warning-free.

#### Testing
- Added `i18n::tests::all_translation_tables_are_consistent`, `i18n::tests::lang_codes_and_locale_detection`, and `system::tests::test_macos_parsers`, and extended `test_pick_platform_asset` for macOS ARM64 / x64 assets.

---

## [v1.2.9] - 2026-12-06

### 简体中文

#### 新增 (Added)
- **完善新版 `llama.cpp` (`llama-server`) 参数支持**（同步覆盖模型库直启与脚本调参页，向后兼容旧 `models.json`）：
  - **思考与推理控制**：新增 `--reasoning-format`（`auto` / `deepseek` / `deepseek-legacy` / `none`）、`--reasoning-budget`（`-1` 不限 / `0` 立即停止 / 正数 token 上限）、`--reasoning-effort`（`minimal` / `low` / `medium` / `high` / `xhigh` / `max`），并将 `--reasoning` 补齐 `auto` 选项。
  - **显存自适应与 KV 缓存**：新增 `--fit-target`（每卡预留显存 MiB）、`--fit-ctx`（自适应最小上下文）、`--kv-unified` / `--no-kv-unified`（统一共享 KV 池三态开关）、`--cache-reuse`（KV 位移复用最小块大小）与 `--context-shift` / `--no-context-shift`；KV 量化快捷选项扩展至 `f16` / `bf16` / `q8_0` / `q5_0` / `q4_0`。
- **完善新版 `Strata` (`strata launch` / `strata-*.json`) 参数支持**：
  - 新增 `--gpu`（多卡设备选择，如 `0,1`）、`--set kv-resident=<tokens>`（超长上下文流式 KV 常驻显存）、`--set idle-unload=<分钟>`（空闲自动卸载释放显存）、`--set lazy-load=1`（按需延迟加载权重）及 `--api-key` / `--no-api-key` 鉴权控制（模型库直启与「复制 API Token」按钮同步生效）。
  - 导入型 `run-*.bat` 运行配置（`strata-*.json`）同步支持读写 `--kv-resident` 与顶层 `lazy_load` 字段。

#### 修复 (Fixed)
- **修复 `TuneParams::from_content` 将负数值参数误判为无值开关**：`--cache-ram -1`、`--reasoning-budget -1` 等负数取值不再因 `-` 前缀被误判成 `"on"` 并清空。
- **修复 `parse_extra_args` 不识别单引号**：补齐单引号 `'...'` 支持，修复传入 `--chat-template-kwargs '{"enable_thinking": false}'` 等含空格 JSON 参数时被拆断导致启动失败的问题。
- **修复 `start_llama_direct` 端口冲突或早退时误覆盖运行中服务的 API Key**：将 `metrics::set_port_api_key()` 移至进程确认存活后登记；`start_strata_direct` 同步改用有界轮询等待端口释放并登记 API Key。
- **修复侧边栏删除与模型库 Strata 调参页状态不同步**：侧边栏「删除选中」同步清理脚本/模型的 PID、端口覆盖、运行态与编辑缓存；模型库 Strata 调参页统一复用 `self.m_edit` 跨帧缓冲，消除切换回详情页保存时覆盖刚修改的 Strata 参数的问题。

#### 测试 (Testing)
- 更新 `model_store::tests::test_param_keys_unchanged`（46 个字段），新增 `test_parse_extra_args_single_and_double_quotes`、`test_llama_modern_params_and_negative_values` 与 `test_strata_modern_params_launch_and_config` 单元测试。

### English

#### Added
- **Expanded modern `llama.cpp` (`llama-server`) parameter support** across both Model Library direct launches and script tuning (backwards-compatible with existing `models.json`):
  - **Reasoning controls**: Added `--reasoning-format` (`auto` / `deepseek` / `deepseek-legacy` / `none`), `--reasoning-budget` (`-1` unlimited / `0` immediate end / positive token cap), `--reasoning-effort` (`minimal` / `low` / `medium` / `high` / `xhigh` / `max`), and `auto` for `--reasoning`.
  - **Memory fit & KV cache**: Added `--fit-target`, `--fit-ctx`, tri-state `--kv-unified` / `--no-kv-unified`, `--cache-reuse`, and tri-state `--context-shift` / `--no-context-shift`; expanded KV quantization pills to `f16` / `bf16` / `q8_0` / `q5_0` / `q4_0`.
- **Expanded modern `Strata` (`strata launch` / `strata-*.json`) parameter support**:
  - Added `--gpu` (multi-GPU device list such as `0,1`), `--set kv-resident=<tokens>` (streamed KV cache), `--set idle-unload=<minutes>`, `--set lazy-load=1`, and `--api-key` / `--no-api-key` auth controls (also honored by Model Library direct launch and Copy API Token).
  - Added `--kv-resident` and top-level `lazy_load` round-trip support for imported `strata-*.json` run configs.

#### Fixed
- **Fixed negative numeric values being misparsed in `TuneParams::from_content`**: Values such as `--cache-ram -1` and `--reasoning-budget -1` are no longer mistaken for adjacent flags and cleared.
- **Fixed single-quote handling in `parse_extra_args`**: Added `'...'` quote support so JSON flags with spaces (e.g. `--chat-template-kwargs '{"enable_thinking": false}'`) are not split mid-argument.
- **Fixed premature API key registration on failed direct launches**: Deferred `metrics::set_port_api_key()` in `start_llama_direct` until the spawned server passes its early-exit check; added bounded port-release polling and API key registration to `start_strata_direct`.
- **Fixed sidebar deletion cleanup & Strata Tune/Detail state sync**: Cleaned up PID/port/edit caches when deleting items from the sidebar, and unified Model Library Strata Tune onto `self.m_edit` so switching back to Detail never overwrites saved Strata settings.

#### Testing
- Updated `model_store::tests::test_param_keys_unchanged` (46 keys) and added `test_parse_extra_args_single_and_double_quotes`, `test_llama_modern_params_and_negative_values`, and `test_strata_modern_params_launch_and_config`.

---

## [v1.2.8] - 2026-12-06

### 简体中文

#### 修复 (Fixed)
- **修复非 Windows 自动更新回滚死代码**：`update.rs` `spawn_helper` 原先使用 `if nohup ... & then` 判断启动成败，在 POSIX `sh` 中后台任务条件恒为真导致 `else` 回滚分支永远不会触发；现改为记录 `$!` 并短等 0.5 秒后通过 `kill -0` 验活，秒退时自动还原 `.old` 并重启旧版；同时为 Windows 与 Unix 等待旧进程退出增加最大超时上限，并在失败路径兜底清理临时文件。
- **修复 Strata 静默安装在含空格路径下失败**：`engine.rs` `spawn_strata_install` 改用单字符串参数传递 `/S /D=<root>`，避免 PowerShell 对含空格路径自动添加双引号导致 NSIS 忽略目标安装目录。
- **完善 macOS 跨平台适配**：`launch.rs` 新增 `detached_cmd()`（Linux 用 `setsid`，macOS 直接拉起，避免 macOS 缺少 `setsid` 命令直接失败）；`open_folder()` 与 `open_in_browser()` 在 macOS 改用 `open`；`process.rs` 端口检测、监听表与属主查询在 macOS 改用 `lsof -nP -iTCP -sTCP:LISTEN -F pcn`。
- **修复 ComfyUI 工作流生成遇 GBK 模板报错与换行破坏**：`make_workflow_script()` 改用 `read_script_text()` 兼容 GBK/ANSI 模板脚本；`inject_extra_args()` 保留原脚本的 CRLF/LF 换行风格与末尾换行符。
- **补齐剩余子进程超时与模型库直启防重入保护**：`llama_version()`（8s）、`find_bash()`（5s + `sys_tool("where")`）与非 Windows `stop_script()` 的 `--stop`（8s）统一接入 `run_cmd_timeout`；`start_llama_direct()` / `start_strata_direct()` 补充 `launch_pid_alive || launch_in_flight` 防重入保护；删除模型库条目时同步清理 `model_states`、编辑缓冲与 PID/端口覆盖残留。

#### 改进 (Improved)
- **`llama.cpp` 解压更新改为备份回滚**：覆盖同版本目录前先将旧目录改名为 `.old`，移入新文件失败时自动回滚，避免 `llama-server.exe` 被占用时删掉一半留下残破目录。
- **严格限制日志尾部单次读取量与关窗清理超时**：`read_tail_lines()` 增加 `.take(64 KiB)` 上限防止高频刷日志时内存抖动；`App::drop()` 统一在 2 秒超时预算线程内完成脚本与模型库直启进程清理，避免关窗卡顿。

#### 测试 (Testing)
- 新增 `update_helper_scripts_have_bounded_wait_and_liveness_check`、`test_inject_extra_args_preserves_crlf_and_trailing_newline` 与 `test_parse_lsof_pcn` 单元测试。

### English

#### Fixed
- **Fixed dead rollback branch in non-Windows self-updater**: Replaced `if nohup ... & then` (always true in POSIX `sh`) in `update.rs` `spawn_helper` with `$!` capture plus a 0.5s `kill -0` liveness check so failed launches restore `.old` and restart the previous binary; added bounded wait loops and temp-file cleanup on both Windows and Unix.
- **Fixed Strata silent installer failing on paths with spaces**: Passed `/S /D=<root>` as a single string argument in `engine.rs` `spawn_strata_install` so PowerShell does not quote `/D=...` (which NSIS rejects).
- **Fixed macOS cross-platform support**: Added `detached_cmd()` in `launch.rs` (avoiding missing `setsid` on macOS), switched `open_folder()` and `open_in_browser()` to `open` on macOS, and added `lsof -nP -iTCP -sTCP:LISTEN -F pcn` port probing in `process.rs`.
- **Fixed GBK template crash in `make_workflow_script` & newline mangling in `inject_extra_args`**: Used `read_script_text()` in `make_workflow_script()` and preserved original CRLF/LF and trailing newline in `inject_extra_args()`.
- **Added remaining subprocess timeouts & Model Library re-entry guards**: Routed `llama_version()` (8s), `find_bash()` (5s via `sys_tool("where")`), and Unix `stop_script --stop` (8s) through `run_cmd_timeout`; added `launch_pid_alive || launch_in_flight` guards to `start_llama_direct()` / `start_strata_direct()`; cleaned up `model_states`, edit buffers, and PID/port records when deleting a model.

#### Improved
- **Atomic backup/rollback for `llama.cpp` updates**: Renamed existing target folder to `.old` before moving extracted files and rolled back automatically on error.
- **Bounded log-tail reads & unified exit-cleanup budget**: Capped `read_tail_lines()` with `.take(64 KiB)` and moved all `App::drop()` process cleanup into the 2-second bounded thread.

#### Testing
- Added unit tests for update helper script generation, CRLF/newline preservation in `inject_extra_args`, and `parse_lsof_pcn`.

---

## [v1.2.7] - 2026-12-06

### 简体中文

#### 修复 (Fixed)
- **修复模型库冷启动误亮与 Strata 直启模型无法标绿**：`model_running()` 在进程快照尚未返回（`procs` 为空）时不再误判端口上所有模型都在运行；针对 Strata 直启模型（监听进程为 `python -m serve.server`、命令行常不含模型文件名），改为校验端口属主确为 Strata 引擎并结合启动器归属判定。
- **修复 `kill_owned_model_pids` / `kill_all_owned_pids` 持锁写盘**：将 `save_launch_pids()` 移至 `launch_pids()` 互斥锁作用域之外，消除与 `launch_pid_alive()` 的锁竞争。
- **为端口探测、Strata 监控与显存查询补齐超时保护**：将 `process.rs`（`port_proc` / `collect_listening_ports` / `port_owner` / `port_pid`）、`metrics.rs`（`strata_api_key_for_preset` / `strata_snapshot_with_key`）及 `tune.rs`（Windows `vram_mb` `nvidia-smi`）中的无界 `.output()` 全部替换为 `run_cmd_timeout`（5s / 10s），防止系统工具或驱动异常挂死后台线程。
- **修复 `http_get_auth` 读取 chunked 响应必等满 800ms 超时**：在读循环中识别 `Transfer-Encoding: chunked` 并在收到结束块（`0\r\n\r\n`）后立即返回。
- **修复非 UTF-8（GBK）Strata 脚本无法读取预设名**：`strata_preset_from_script()` 改用 `read_script_text()`，恢复 GBK 编码 Strata 脚本的 API Key 与监控采集。
- **修复 `remove_kv_flag_non_comment` 吞行尾续行符与截断带空格引号值**：升级正则支持含空格引号值与负数值，不吞行尾 `^` / `\` 或紧邻的下一开关，并同步清理无值裸开关。
- **修复 llama.cpp 引擎更新未携带已配置 GitHub Token 及 Strata 安装非 Windows 未快速失败**：`engine.rs` 新增进程内 `set_github_token()` 并经 `AI_LAUNCHER_GH_TOKEN` 环境变量传入 PowerShell 请求头（降低 60 次/小时匿名限流风险）；`spawn_strata_install()` 在非 Windows 平台写盘前即快速返回错误。

#### 改进 (Improved)
- **消除 UI 每帧进程扫描与端口表深拷贝**：在 `App::refresh_state()` 预计算 `model_states` 缓存供侧边栏、运行栏、详情页、模型库与调参页直接读取；`port_cache` 升级为 `Arc<HashMap<String, u32>>` 实现 O(1) 零拷贝快照共享。
- **补齐非 Windows `--wrap` 真实时间戳**：`wrap.rs` 非 Windows 平台改由 `SystemTime` 输出真实 `HH:MM:SS` 时间戳，替代固定占位符 `--:--:--`。

#### 测试 (Testing)
- 新增 `test_remove_kv_flag_preserves_continuation_and_handles_quotes`、`test_chunked_body_complete` 与 `test_match_model_in_procs_empty_and_strata` 单元测试。

### English

#### Fixed
- **Fixed Model Library cold-start false positives & Strata direct-launch detection**: `model_running()` no longer marks models as running while the initial process snapshot is empty, and recognizes Strata direct-launched models (`python -m serve.server` without the model filename in cmdline) by verifying Strata port ownership plus launcher ownership.
- **Removed disk I/O under mutex lock in `kill_owned_model_pids` / `kill_all_owned_pids`**: Cloned state inside `launch_pids().lock()` and called `save_launch_pids()` after dropping the lock.
- **Added timeouts to all remaining unbounded `.output()` calls**: Routed `process.rs` (`port_proc`, `collect_listening_ports`, `port_owner`, `port_pid`), `metrics.rs` (`strata_api_key_for_preset`, `strata_snapshot_with_key`), and `tune.rs` (Windows `vram_mb` `nvidia-smi`) through `run_cmd_timeout` (5s / 10s).
- **Fixed 800ms read-timeout stalls on HTTP chunked responses**: Detected `Transfer-Encoding: chunked` in `http_get_auth()` and exited immediately upon receiving the terminating `0\r\n\r\n` chunk.
- **Fixed GBK/non-UTF-8 Strata preset extraction**: Switched `strata_preset_from_script()` to `read_script_text()` so non-UTF-8 Strata scripts resolve API keys and monitoring properly.
- **Fixed `remove_kv_flag_non_comment` swallowing continuations & truncating quoted values**: Handled quoted values with spaces and negative numbers cleanly without eating trailing `^`/`\` continuations or adjacent flags, and stripped bare valueless flags.
- **Forwarded configured GitHub token to llama.cpp updater & added non-Windows fast-fail for Strata install**: Added `engine::set_github_token()` passed via `AI_LAUNCHER_GH_TOKEN` env var (never hardcoded in `.ps1`), and returned `Unsupported` immediately in `spawn_strata_install()` on non-Windows.

#### Improved
- **Eliminated per-frame process scans & `PortCache` HashMap clones**: Precomputed `App::model_states` in `refresh_state()` for sidebar, runbar, detail, library, and tune views, and wrapped `PortCache` in `Arc<HashMap<String, u32>>` for O(1) refcount snapshots.
- **Real `HH:MM:SS` timestamps in non-Windows `--wrap` mode**: Replaced the `--:--:--` placeholder in `src/wrap.rs` with `SystemTime`-based timestamps.

#### Testing
- Added unit tests for `remove_kv_flag_non_comment` (continuations, quotes, negatives), `chunked_body_complete`, and `match_model_in_procs` (empty procs and Strata direct launches).

---

## [v1.2.6] - 2026-12-06

### 简体中文

#### 修复 (Fixed)
- **修复无匹配资产时自动更新状态永久锁死**：`spawn_update_download` 改为先确认存在平台资产 URL 再占用 `update_busy` 锁；「关于」页仅在存在当前平台产物时显示下载按钮，避免 macOS 或缺失资产版本陷入无限转圈。
- **修复 Windows 自动更新回滚静默失败**：`spawn_helper` 在新版启动异常回滚前先删除已写入的新 `.exe` 再还原 `.old`（避免 PowerShell 5.1 下 `Move-Item -Force` 因目标已存在而失败），且仅在旧版成功移走为 `.old` 后才执行覆写；Linux/Unix 同步补齐 `.old` 备份与异常回滚。
- **修复后台扫描与 `scan_epoch` 冲突导致 UI 线程重复扫盘**：拆分 `refresh()`（显式操作后同步重扫并递增 `scan_epoch`）与 `refresh_from_bg()`（后台探活/扫描完成后的轻量状态同步），并将 `cleanup_stale_lan_copies()` 移至后台扫描线程，彻底消除每 3 秒主线程同步读盘。
- **修复自动更新下载 Token 命令行暴露与跨重定向 400 风险**：公开 Release 资产下载不再通过 `curl -H` 传递 `Authorization` 头；同步收紧下载地址仅允许 `https://`、清理临时文件名版本号字符、仅读取前 4 字节校验魔数并修复 macOS 小端 Mach-O 魔数判断；SHA-256 工具输出无法解析时明确报错。
- **修复 GBK 脚本生成 `.lan/` 副本破坏中文路径**：`make_port_override_script_in` 对非 UTF-8 脚本改用单字节无损映射改写纯 ASCII 参数，完整保留原始 GBK 中文模型路径字节。
- **修复重启安装更新丢用量与手动清/刷日志统计滞后**：点击「重启安装更新」退出前先调用 `script::flush_usage()` 落盘 Token 用量；日志页清空与手动刷新日志时同步递增 `log_gen` 刷新速度缓存。

#### 改进 (Improved)
- **顶部栏更新徽标直达安装**：新版本下载就绪后，顶部栏切换为绿色「⬆ 重启更新 vX.Y.Z」，点击直接跳转「关于」页安装，不再多余打开浏览器。

#### 测试 (Testing)
- 增强 GBK `.lan/` 启动副本测试断言原始中文路径字节无损保留；新增更新版本号路径清理、非 HTTPS 地址拦截及 macOS 小端 Mach-O 魔数单元测试。

### English

#### Fixed
- **Fixed permanent `update_busy` lock when no platform asset exists**: Checked `asset_url` before setting `update_busy` in `spawn_update_download`, and hid the About-page download button when no matching platform binary is published.
- **Fixed silent Windows updater rollback failure**: Removed the newly written `.exe` before restoring `.old` on launch failure (PowerShell 5.1 `Move-Item -Force` fails if destination exists), guarded overwrite on successful `.old` backup, and added symmetric `.old` backup & rollback for Linux/Unix.
- **Fixed background scan / `scan_epoch` conflict causing repeated UI-thread disk scans**: Split explicit `refresh()` from lightweight `refresh_from_bg()` so background process/GPU probes no longer trigger synchronous `scan_scripts()` or bump `scan_epoch`, and moved `cleanup_stale_lan_copies()` off the 3-second UI tick into the background scan thread.
- **Hardened self-update downloads**: Stopped passing `Authorization` headers via `curl -H` CLI args (preventing process-list leakage and object-storage 400 errors on redirect), enforced `https://` URLs, sanitized version strings in temp filenames, read only the first 4 bytes for magic verification, fixed little-endian macOS Mach-O magic detection, and errored when SHA-256 tool output cannot be parsed.
- **Fixed GBK `.lan/` launch copies corrupting Chinese paths**: Preserved raw non-UTF-8 bytes losslessly when rewriting ASCII flags (`PORT=`, `--port`, `--open`, extra args) for non-UTF-8 scripts.
- **Fixed lost usage on updater restart & stale speed cache after log clear/reload**: Flushed token usage via `script::flush_usage()` before exiting for self-update, and incremented `log_gen` when clearing or manually reloading logs.

#### Improved
- **Top-bar badge jumps straight to About when ready**: Switched the top-bar badge to a green `⬆ Restart to update vX.Y.Z` button once downloaded, navigating directly to the About tab instead of opening a browser.

#### Testing
- Strengthened GBK `.lan/` override test to assert lossless preservation of raw GBK Chinese model path bytes; added unit tests for version filename sanitization, non-HTTPS rejection, and little-endian macOS Mach-O magic bytes.

---

## [v1.2.5] - 2026-12-06

### 简体中文

#### 修复 (Fixed)
- **自动更新校验与异常回滚**：下载更新资产后新增文件大小、可执行文件魔数（`MZ` / `ELF` / Mach-O）与 SHA-256 摘要校验（读取 GitHub Release API `digest`，调用系统原生 `certutil` / `sha256sum` / `shasum`），失败时自动清理临时文件；Windows 覆盖主程序前先重试备份为 `.old`，替换失败或新版启动异常时自动回滚并重启旧版；非 Windows/Linux 平台自动回退浏览器下载。
- **后台脚本扫描防竞态**：为后台 `scripts/` 定时重扫引入 `scan_epoch` 校验，避免导入、改名或移动脚本后被旧的后台扫描结果覆盖。
- **非 UTF-8（GBK）脚本启动副本兼容**：局域网共享与剥离 `--open` 生成 `.lan/` 启动副本时改用 `read_script_text`，修复 GBK/ANSI 编码脚本无法生成启动副本的问题。
- **修复构建与依赖回归**：恢复被误覆写的 `Cargo.toml`、`Cargo.lock` 与 `src/proc.rs`（`BusyGuard` / `StaticBusyGuard` / `sys_tool`），并抽取 `ScanPending` 类型别名消除 `clippy::type_complexity` 告警，恢复全平台 `--locked` 测试与构建通过。

#### 测试 (Testing)
- 新增 SHA-256 摘要校验往返测试、可执行文件魔数校验、平台资产选择测试与隔离目录的 GBK `.lan` 启动副本测试。

### English

#### Fixed
- **Self-update integrity verification & rollback**: Verified downloaded update binaries against expected file size, executable magic bytes (`MZ` / `ELF` / Mach-O), and SHA-256 digest from GitHub Releases (using native `certutil` / `sha256sum` / `shasum`), cleaning up invalid files automatically; Windows updater now backs up the current binary to `.old` with retries and rolls back / restarts the backup if replacement or launching the new binary fails; platforms without published binaries fall back to opening the release page in a browser.
- **Prevented stale background scan overwrites**: Added `scan_epoch` tracking to background `scripts/` rescans so stale scan results can no longer overwrite fresh changes after importing, renaming, or moving scripts.
- **GBK / non-UTF-8 launch copy compatibility**: Switched `.lan/` override copy creation to `read_script_text` so non-UTF-8 scripts launch cleanly under LAN sharing and `--open` stripping.
- **Restored build & dependency integrity**: Restored `Cargo.toml`, `Cargo.lock`, and `src/proc.rs` (`BusyGuard`, `StaticBusyGuard`, `sys_tool`) after accidental overwrites and extracted `ScanPending` to satisfy `clippy::type_complexity` with zero warnings under `--locked`.

#### Testing
- Added unit tests for SHA-256 verification roundtrip, executable magic validation, platform asset selection, and isolated-directory GBK `.lan` override copies.

---

## [v1.2.4] - 2026-12-06

### 简体中文

#### 改进 (Improved)
- **scripts 扫描后台化**：定时重扫 scripts 目录移到后台线程执行，UI 线程不再每 3 秒同步读盘解析（导入/移动后仍即时刷新）。
- **kdialog 探测缓存**：Linux 下系统文件选择器的可用性只在进程内探测一次，不再每次弹对话框都 spawn 子进程。

### English

#### Improved
- Script directory re-scan now runs on a background thread instead of synchronously on the UI thread every 3 seconds (post-action refresh still updates immediately).
- kdialog availability is probed once per process instead of spawning a subprocess on every dialog open.

---

## [v1.2.3] - 2026-12-06

### 简体中文

#### 改进 (Improved)
- **失效端口覆盖快速回收**：端口都没监听、且脚本未在启动中的 `port_overrides` 现在会被自动清理，避免过期覆盖导致脚本状态/显示跟错端口。
- **`.lan/` 孤儿副本自动清理**：脚本被删/改名后，`scripts/.lan/` 里对应的局域网共享副本现在会被清掉（只删文件名不在当前脚本集合里的副本，不误删同名有效副本）。
- **端口保存失败提示更完整**：导入的 Strata 脚本改端口时，若运行配置的同步失败，现在会在提示里写出失败原因（脚本已改，配置没同步），而不是静默忽略。

### English

#### Improved
- Stale `port_overrides` entries (ports not listening, script not launching) are now auto-cleared so they can't mis-drive display/state.
- `.lan/` orphaned LAN-share copies (script renamed/deleted) are automatically removed; only files whose name no longer matches any live script are deleted.
- Port saves now surface Strata run-config sync failures instead of silently swallowing them (script is saved; config sync is reported).

---

## [v1.2.2] - 2026-12-06

### 简体中文

#### 修复 (Fixed)
- **分类元数据歧义**：归到「SD（Diffusers）」时会写 `@kind sd`，而 `@kind sd` 历来指 ComfyUI，下次扫描变回 ComfyUI。现在 `@kind` 用能原样读回的 token（Diffusers → `diffusers`），目录仍放 `sd/`。
- **导入脚本路径带空格**：`--config "C:\Program Files\Strata\...json"` 这类写法以前按空白拆 token 会拆断，启动参数写不回去。改为引号感知的命令行拆分，`--engine=strata` 也能识别为 Strata。
- **自动开浏览器设置对导入脚本无效**：Strata 的 `run-*.bat` 写死 `--open`，且 server.py 不读 `AI_OPEN_BROWSER`；关闭该设置时启动器现在会在启动副本里摘掉 `--open`。
- **改分类后启停/端口记录错位**：`launch_pids` / `port_overrides` 以脚本路径为 key，移动文件后旧 key 停不掉进程、还可能被新脚本继承；现在移动时一并迁移。
- **端口编辑框显示实际共享端口**：局域网共享时 `s.port` 是实际监听端口，点一下「保存端口」会把共享端口永久写回脚本；编辑框改用脚本里配置的端口。
- **非 UTF-8 脚本直接消失**：GBK/ANSI 编码的旧脚本以前 `read_to_string` 失败就被扫描静默跳过（导入成功但列表没有）。现在有损读入可正常显示/启动；改写（改名/备注/端口）会被拒绝并提示先另存为 UTF-8，避免把中文注释焊成 `�`。
- **上下文参数 flag 猜测**：配置里没有上下文 flag 时按架构选（Qwen4 `.strata` → `--max-ctx`、Ling → `--ctx`、hy4-flash → `--context`，其它 `--max-context`），不再一律写 `--max-context`（猜错引擎会拒启）。
- **运行配置防误伤**：`--config` 指向的 JSON 不是 Strata 运行配置（无 `args` 数组）时拒绝改写；`server.py` 行只在带 strata/serve 特征时才追加额外参数。

#### 测试 (Testing)
- 新增 8 个回归测试（分类 token 回读、Diffusers 移动、带空格 config 路径、`--engine=strata`、`--open` 剥离、按架构选 ctx flag、非运行配置拒绝、非 UTF-8 只读保护）；`cargo test` 81 passed / 0 failed，`cargo clippy --all-targets -- -D warnings` 0 warnings。

### English

#### Fixed
- Category metadata ambiguity for Diffusers (`@kind sd` used to mean ComfyUI), whitespace-splitting of quoted `--config` paths, ignored browser-open setting for imported Strata scripts (`--open`), pid/port records not following a moved script, the port editor writing the LAN-share port back into the script, non-UTF-8 scripts silently disappearing from the list, arch-aware context flag fallback, and guards so only real Strata run configs / `server.py` wrapper lines are modified.
- 81 tests passing, clippy clean.

---

## [v1.2.1] - 2026-12-06

### 简体中文

#### 新增 (Added)
- **脚本分类**：详情页多了一排分类按钮（llama / strata / comfyui / sd），点一下写 `@kind` 并把脚本挪进对应子目录；运行中锁定。`@kind` 缺失时改为按内容特征（`--engine strata` 等，含逐参数加引号的写法）→ 所在子目录 → llama.cpp 兜底判定，导入的 Strata 脚本不会再被塞进 llama 组。
- **导入的 Strata 脚本可改启动参数**：Strata 自己生成的 `run-*.bat` 是 `python serve\server.py --engine strata --config <run.json>` 包装器，参数不在脚本行里。启动参数页现在会读/写这个运行配置的 `user_args`（Strata 官方给手工修改留的覆盖层，启动时覆盖 `args`），上下文 / 并行槽 / KV / 草稿关闭 / `--turbo` / `--fast-kernels` / KV 预分配 / KV 卸载都能保存；该形态确实没有对应开关的项（`--drafting`、`--draft-vocab`、`--mtp`、`--split-engine` 等）会明确提示“不支持”，不再假装保存成功。

#### 修复 (Fixed)
- **逐参数加引号的端口写法**：`"--port" "8080"` 这种 Strata 生成的命令行以前解析不出端口，详情页回落到默认 8192——实际跑在 8080 上，状态永远不变绿，用户再点一次启动会拉起第二个实例抢 8080 直接失败（看起来就是“改完参数无法启动”）。端口解析、端口改写（含局域网共享副本）、进程端口匹配现在都认这种写法；改端口时同步运行配置的 `port`。
- **`@vision` 不再塞给 `server.py`**：该形态的图片开关在运行配置里，server.py 不认 `--vision <值>`，硬塞会让它启动即退出；视觉一排按钮对这类脚本改为提示在 Strata 里改。`@api-key`（server.py 支持）仍会追加到启动行。
- **参数保存不再静默失败**：既没有 `launch` 行也没有 `--config` 的脚本，保存时直接提示写不进去，而不是报“已保存”却什么都没变。

#### 测试 (Testing)
- 新增 `test_parse_port_quoted_strata_bat`、`test_update_port_quoted_strata_bat`、`test_rewrite_port_text_quoted_strata_bat`、`test_inject_extra_args_server_py`、`test_strata_run_config_params_roundtrip`；`cargo test` 73 passed / 0 failed，`cargo clippy --all-targets -- -D warnings` 0 warnings。

### English

#### Added
- **Script categories**: a row of category buttons (llama / strata / comfyui / sd) in the detail panel writes `@kind` and moves the file into that sub-folder; locked while running. When `@kind` is missing, kind detection now falls back to content hints (including `"--engine" "strata"` with every argument quoted), then the sub-folder, then llama.cpp — imported Strata scripts no longer land in the llama group.
- **Launch params for imported Strata scripts**: Strata's own `run-*.bat` is a `python serve\server.py --engine strata --config <run.json>` wrapper, so its params live in the run config, not on the script line. The params tab now reads/writes that config's `user_args` (Strata's official hand-edit overlay, applied over `args` at start): context, parallel slots, KV, draft off, `--turbo`, `--fast-kernels`, KV prealloc and KV offload. Items this script form genuinely cannot express (`--drafting`, `--draft-vocab`, `--mtp`, `--split-engine`, …) are reported as unsupported instead of silently “saved”.

#### Fixed
- **Per-argument quoted port**: `"--port" "8080"`, as Strata generates it, used to be unparseable, so the detail page fell back to the default 8192 while the server actually listened on 8080 — the entry never turned green, and clicking start again spawned a second instance that failed on 8080 (the reported “cannot start after changing params”). Port parsing, port rewriting (LAN-share copies) and process port matching now all accept that form; changing the port also syncs the run config's `port`.
- **No `--vision` for `server.py`**: the picture reader of that form is configured in the run config and `server.py` rejects `--vision <value>`, which made it exit immediately; the vision row now shows a hint for such scripts. `@api-key` (supported by `server.py`) is still appended to the launch line.
- **Param saves no longer fail silently**: scripts with neither a `launch` line nor a `--config` now report that params cannot be written instead of claiming success.

#### Testing
- New tests for quoted-port parsing/updating, port rewriting, `server.py` extra-arg injection and the run-config round trip; `cargo test` 73 passed / 0 failed, `cargo clippy --all-targets -- -D warnings` 0 warnings.

---

## [v1.1.1] - 2026-12-06

### 简体中文

#### 修复 (Fixed)
- **PEB 命令行读取的越界防护**：`src/system.rs` 的 PEB 读取不再假设布局常量正确——16 字节缓冲头上的 `us[buf_off..buf_off + 8]` 改为 `.get()` 带回退，常量异常时安静返回空串而不是 panic。

#### 测试 (Testing)
- 文件系统相关测试改用唯一临时目录（`ai-launcher-test-{tag}-{pid}-{seq}`），临时目录不可用时优雅跳过而不是 panic；修复沙盒/受限环境下 11 个测试因 `PermissionDenied` 失败的问题（`test_comfy_pure_args`、`test_find_exec_dir`、`test_find_mmproj`、`test_check_and_fix_script_paths`、`test_meta_roundtrip`、`test_atomic_write_overwrites_safely`、`test_meta_key_boundary_no_clobber`、`test_fix_script_paths_preserves_exe_suffix`、`test_git_head_short_unicode_and_packed_refs`、`test_ps_pick_chinese_path` 等）。

#### 工程 (Chore)
- `Cargo.toml` 补全 `license` / `repository` / `keywords` / `categories` / `exclude` 元数据。
- CI 收紧：clippy 从信息性改为 `cargo clippy --locked --all-targets -- -D warnings`（不再 `|| true`）；所有 action 固定到完整 SHA（`checkout` v5、`rust-toolchain` v1、`rust-cache` v2、`upload/download-artifact` v4、`action-gh-release` v2）。

#### 测试结果
- `cargo test --locked` 64 passed / 0 failed（沙盒环境下 temp-dir 测试优雅跳过，CI 上全量运行）；`cargo clippy --all-targets -- -D warnings` 0 warnings。

### English

#### Fixed
- **Bounds-check the PEB command-line read**: In `src/system.rs`, the PEB read no longer assumes the layout constants are correct — `us[buf_off..buf_off + 8]` on the 16-byte buffer header is now `.get()`-based with a fallback, returning an empty string quietly instead of panicking when a layout constant is off.

#### Testing
- Filesystem-dependent tests now use unique temp dirs (`ai-launcher-test-{tag}-{pid}-{seq}`) and skip gracefully when the temp dir is unavailable instead of panicking; fixes 11 tests failing with `PermissionDenied` in sandboxed/restricted environments (`test_comfy_pure_args`, `test_find_exec_dir`, `test_find_mmproj`, `test_check_and_fix_script_paths`, `test_meta_roundtrip`, `test_atomic_write_overwrites_safely`, `test_meta_key_boundary_no_clobber`, `test_fix_script_paths_preserves_exe_suffix`, `test_git_head_short_unicode_and_packed_refs`, `test_ps_pick_chinese_path`, etc.).

#### Chore
- `Cargo.toml` metadata completed: `license` / `repository` / `keywords` / `categories` / `exclude`.
- CI tightened: clippy is now enforced (`cargo clippy --locked --all-targets -- -D warnings`, no more `|| true`); all actions pinned to full SHAs (`checkout` v5, `rust-toolchain` v1, `rust-cache` v2, `upload/download-artifact` v4, `action-gh-release` v2).

#### Test results
- `cargo test --locked` 64 passed / 0 failed (temp-dir tests skip gracefully in the sandbox; full run in CI); `cargo clippy --all-targets -- -D warnings` 0 warnings.

---

## [v1.1.0] - 2026-12-05

### 简体中文

#### 修复 (Fixed)
- **原生进程枚举压平多行命令行**：`src/system.rs` 的 `collect_process` 不再把含换行的命令行原样写进 `pid|name|cmdline` 行协议。多行命令行（如 `pwsh -Command` 多行脚本、`python -c` 多行代码）会在首个换行处被截断——`.gguf` / `--wrap` 指纹写在换行后就匹配不上（进程明明在跑却显示「未运行」），余下行还会以碎片形式污染下游 `process.rs` 的 `splitn(3,'|')` 解析。现在拼行前先把 `\r`/`\n` 压成空格，且在指纹匹配之前压，匹配反而更准；同时修复 `snapshot_machinery_works` 在宿主存在此类进程时的随机失败。

#### 测试 (Testing)
- `cargo test --locked` 64 passed / 0 failed；`cargo clippy --all-targets` 0 warnings。

### English

#### Fixed
- **Flatten multi-line command lines in native process enumeration**: `collect_process` in `src/system.rs` no longer writes a command line containing newlines verbatim into the `pid|name|cmdline` line protocol. A multi-line command line (e.g. `pwsh -Command` multi-line scripts, `python -c` multi-line code) truncated the record at the first newline — `.gguf` / `--wrap` fingerprints after it went unmatched ("running but shown as not running"), and leftover fragments polluted downstream `splitn(3,'|')` parsing in `process.rs`. `\r`/`\n` are now flattened to spaces before building the line — and before fingerprint matching, which makes matching more accurate. Also fixes the random failure of `snapshot_machinery_works` when such a process exists on the host.

#### Testing
- `cargo test --locked` 64 passed / 0 failed; `cargo clippy --all-targets` 0 warnings.

---

## [v1.0.96] - 2026-12-05

### 简体中文

#### 改进 (Changed)
- **UI 排版结果缓存（galley cache）**：`src/theme.rs` 里 4 处 `layout_no_wrap` 与 3 处 `painter.text` 每帧对同一批文本（状态栏、表格、标签）重复排版，稳态下每帧约 150 次字形布局。现在全部经过 `thread_local` 的 `RefCell<GalleyCache>`（key = 文本 + 字体 + 颜色 + 换行宽度位模式），帧末由 `Context::on_end_pass` 清扫、只保留本帧命中的条目，另有 512 条上限兜底；稳态每帧排版降为 0 次。同时截断不再按字符数近似，改用 `truncate_to_width()` 逐字形扫描真实宽度，中英混排的列宽不再抖动。
- **配置结构 serde 化**：`Config`（18 字段）、`ModelParams`（33 字段）、`LlamaModel`（9 字段）原先各维护手写 struct + Default + load 逐字段解析 + save 逐字段写出的四份实现，容易漏字段。统一收敛为 `serde::Serialize/Deserialize` derive，加载容错全部保留（BOM 剥离、损坏文件备份回落、`lan_port` 空串回落 8090/8091、数字与字符串互容），并新增 9 个单测锁定字段集合。
- **进程枚举原生化**：`src/system.rs` 的 `all_processes()` 不再每次轮询都起 PowerShell 子进程跑 `Get-CimInstance`，改用 `CreateToolhelp32Snapshot` 枚举 + ntdll 读命令行（优先 `NtQueryInformationProcess(ProcessCommandLineInformation)`，不支持的系统回落 PEB 直读，含 WOW64 32 位目标布局）；原 PowerShell 路径保留为最终兜底。已用探针与本机 WMI 输出逐字节比对一致。
- **clippy 警告清零**：61 → 0（`--fix` 自动修 + 手工等价重构），为后续 CI 开启 `-D warnings` 门槛铺路。

#### 测试 (Testing)
- `cargo check --all-targets` / `cargo clippy --all-targets`（0 警告）/ `cargo build --release --locked` 通过；`cargo test --locked` 64 passed / 0 failed（新增 12 个单测）。

### English

#### Changed
- **Galley (text layout) cache**: 4 `layout_no_wrap` + 3 `painter.text` call sites in `src/theme.rs` re-laid-out the same texts (status bar, tables, labels) every frame — ~150 glyph layouts per frame steady state. They now go through a `thread_local RefCell<GalleyCache>` (key = text + font + color + wrap-width bits); `Context::on_end_pass` sweeps each frame keeping only entries hit that frame, with a 512-entry cap as fallback. Steady-state per-frame layout count drops to zero. Truncation also scans real glyph widths via `truncate_to_width()` instead of approximating by character count, so mixed CJK/Latin columns no longer jitter.
- **serde-ized config structs**: `Config` (18 fields), `ModelParams` (33) and `LlamaModel` (9) each maintained four hand-written copies (struct + Default + per-field load + per-field save). Consolidated onto `serde::Serialize/Deserialize` derives while keeping all load-time tolerance (BOM stripping, corrupt-file backup fallback, empty `lan_port` → 8090/8091, number/string leniency); 9 new unit tests lock the field sets.
- **Native process enumeration**: `all_processes()` in `src/system.rs` no longer spawns a PowerShell child per poll (`Get-CimInstance`); it now uses `CreateToolhelp32Snapshot` plus ntdll command-line reads (preferring `NtQueryInformationProcess(ProcessCommandLineInformation)`, falling back to a direct PEB read incl. WOW64 32-bit layout). The PowerShell path remains as the last-resort fallback. Verified byte-for-byte against local WMI output with a probe.
- **clippy warnings zeroed**: 61 → 0 (`--fix` plus manual equivalent refactors), paving the way for a `-D warnings` CI gate.

#### Testing
- `cargo check --all-targets` / `cargo clippy --all-targets` (0 warnings) / `cargo build --release --locked` clean; `cargo test --locked` 64 passed / 0 failed (12 new unit tests).

---

## [v1.0.95] - 2026-12-05

### 简体中文

#### 改进 (Changed)
- **去掉渲染路径上的每帧深拷贝**（承接 v1.0.94 的缓存优化，这一版专攻每帧复制）：
  - 进程快照缓存由 `Arc<Mutex<String>>` 改为 `Arc<Mutex<Arc<str>>>`：Windows 上那份 `Get-CimInstance` 快照有几百 KB，原来 `panels.rs` / `library.rs` / `tune.rs` 共 4 处**每帧各拷一份整串**，现在只是引用计数 +1。新增 `App::procs_now()` 统一取快照，同时不再吞锁中毒。
  - 新增 `script::ScriptView` 轻量视图与 `App::scripts_view`（在 `refresh()` 里算一次）：左侧列表不再每帧 `self.scripts.clone()`——那会连每条脚本的 `model_files`（若干条完整模型路径）一起深拷贝，现在只克隆列表真正显示的 7 个字段。
- **确认启动/停止已在后台线程**：本版核查了全部 7 处 `start_script` / `stop_script` / `stop_llama_direct` 调用点，均已通过 `switch_busy` + `thread::spawn` + `BgActionResult` 在后台执行，UI 线程不再等待 netstat 重试与停止进程。

#### 测试 (Testing)
- `cargo check --all-targets` 通过；`cargo test --locked` 52 passed / 0 failed；`cargo build --release --locked` 通过。

### English

#### Changed
- **Removed per-frame deep copies from the render path**: the process snapshot is now `Arc<Mutex<Arc<str>>>`, so the four per-frame readers take a refcount bump instead of copying a several-hundred-KB string; a new `App::procs_now()` centralizes it (and no longer swallows mutex poisoning). Added `script::ScriptView` + `App::scripts_view`, computed once per `refresh()`, so the left-hand list no longer deep-clones `self.scripts` (including every script's `model_files` paths) each frame.
- **Verified launch/stop already run off the UI thread**: all seven `start_script` / `stop_script` / `stop_llama_direct` call sites go through `switch_busy` + `thread::spawn` + `BgActionResult`.

#### Testing
- `cargo check --all-targets` clean; `cargo test --locked` 52 passed / 0 failed; `cargo build --release --locked` succeeded.

---

## [v1.0.94] - 2026-12-05

### 简体中文

#### 修复 (Fixed)
- **修复空闲降频漏判模型库直启服务**：`src/ui/panels.rs` 的 `has_active` 只检查 `self.scripts`，模型库直启的模型不在其中，导致「只跑一个直启模型」被当成空闲、探测周期降到 10 秒（显存/温度卡片与崩溃检测同步变慢，而底部状态条仍显示运行中）。`src/main.rs` 新增 `active_models`（在 `refresh()` 里用 `model_running` / `model_loading` 统计），并纳入 `has_active` 判定。
- **修复 `run_cmd_timeout` 超时泄漏读线程**：`src/system.rs` 原实现超时后直接返回、既不 join 也不释放管道，每超时一次永久留下 2 个线程（v1.0.93 新增的 5 个超时调用点放大了该问题）。现在读线程通过 channel 交付结果，调用方用 `recv_timeout` 有界收尾（先杀进程树再等一次 EOF），既不阻塞调用方也不再累积线程。
- **修复进程快照按名过滤漏判**：`all_processes()` 的 WQL 过滤新增 `CommandLine LIKE '%.gguf%'` 与 `LIKE '%--wrap%'` 兜底条件——用户常把推理程序改名（`server.exe` 等），只按进程名过滤会匹配不上，出现「明明在跑却显示未运行」；同时去掉无命令行信息的 `conhost.exe` 噪声。

#### 改进 (Changed)
- **`nvidia-smi` 超时与负缓存更保守**：超时 2s → 5s（驱动繁忙或混合显卡 dGPU 刚唤醒时 2~4 秒很常见），无卡负缓存 60s → 20s，避免一次瞬时失败把界面锁成 `-` 一分钟。
- **去掉每帧整段日志哈希**：`src/main.rs` 的运行时指标缓存改按日志代次 `log_gen`（仅在 `refresh_selected_log` 真正重读时递增）失效，取代每帧对最多 64 KB 日志做 FNV 哈希。
- **脚本元数据缓存不再只增不减**：`scan_scripts()` 每轮按实际存在的脚本清理缓存条目。
- **清理告警**：`AtomicU32::fetch_update`（已弃用）改 `fetch_add`；移除未用导入 `vram_mb`；`egui::Stroke::new(2.0, ..)` 显式写成 `2.0_f32`（该写法已被标记为将来硬错误）。

### English

#### Fixed
- **Idle polling no longer misses library-launched models**: `has_active` only looked at `self.scripts`, so a directly launched library model was treated as idle and the probe interval dropped to 10 s (VRAM/temperature cards and crash detection lagged while the run bar still showed "running"). `App::active_models` is now computed in `refresh()` and included.
- **`run_cmd_timeout` no longer leaks reader threads on timeout**: readers now deliver results over a channel and the caller drains them with a bounded `recv_timeout` after killing the process tree, instead of abandoning two blocked threads per timeout.
- **Process snapshot filter no longer hides renamed engines**: the WQL filter also matches `CommandLine LIKE '%.gguf%'` / `'%--wrap%'`; noise-only `conhost.exe` dropped.

#### Changed
- `nvidia-smi` timeout 2 s → 5 s, negative cache 60 s → 20 s.
- Runtime-stat cache is invalidated by a log generation counter instead of hashing the whole log tail every frame.
- `scan_scripts()` prunes cache entries for scripts that no longer exist.
- Warning cleanup: deprecated `fetch_update` → `fetch_add`, unused import removed, `Stroke::new(2.0_f32, ..)`.

---

## [v1.0.93] - 2026-12-04

### 简体中文

#### 修复 (Fixed)
- **修复 `--wrap` 模式孙进程继承管道导致的退出自锁**：`src/wrap.rs` 在子进程退出后、调用 `handles.join()` 之前主动调用 `TerminateJobObject` 并释放 `JobGuard`，彻底避免孙进程持有 stdout/stderr 管道句柄时永久挂起。
- **修复引擎更新任务的互斥竞态与崩溃锁死**：`src/engine.rs` 新增进程内 `ENGINE_JOB_STARTING` 原子锁拦截双击并发，并在 `read_job_checked()` 中增加 180 秒 `mtime` 超时判活，防止 PowerShell 异常退出后 `running: true` 永久锁死更新按钮。
- **全部用户脚本写盘改用原子写入**：`src/script/mod.rs`、`src/script/launch.rs` 与 `src/script/comfy.rs` 中改写 `.bat`/`.sh` 的裸 `fs::write` 统一切换为 `config::atomic_write`，避免崩溃或断电截断脚本。
- **为 `llama-bench` 与 Windows `stop_script` 补齐超时保护**：`src/script/tune.rs` 的 `bench_optimize` / `auto_tune_model` 改用 90 秒 `run_cmd_timeout`，`src/script/launch.rs` 的 Windows PowerShell 停止命令改用 10 秒超时；`App::drop` 退出清理限定 2 秒总预算，防止关窗卡死。
- **修复锁中毒静默丢数据与大小写冲突**：`src/main.rs` 关键共享状态改用 `unwrap_or_else(|e| e.into_inner())`；`src/model_store.rs` 的增删改名改按忽略 ASCII 大小写去重，避免 Windows/macOS 大小写不敏感路径冲突。

#### 改进 (Changed)
- **显著降低渲染与空闲轮询开销**：
  - `src/script/mod.rs`：`scan_scripts()` 按 `(path, mtime, size)` 缓存未变动脚本元数据；`llama_current_pointer()` 增加 5 秒 TTL 缓存消除每帧读盘。
  - `src/system.rs`：Windows `all_processes()` 通过 WQL `-Filter` 仅拉取模型/脚本相关进程（大幅缩小 PowerShell 进程快照体积）；`probe_windows_gpu()` 超时缩至 2 秒并增加 60 秒无卡负缓存；缓存 `find_strata_bin()` 与 `system_dark()` 并移除死代码 `reg_value_line`。
  - `src/ui/panels.rs` 与 `src/main.rs`：完全空闲时后台探测周期自动由 3 秒放宽至 10 秒；`Strata` 监控探活失败时按 `2.5s → 5s → 15s` 指数退避；按 `(len, hash)` 缓存日志解析 `RuntimeStats`、缓存 `log_actual_path` 消除日志页每帧 `read_dir` 和 `log_cache.clone()`；`refresh()` 预计算排序键并用 `HashSet` 将 `launching.retain` 降至 O(n)。
  - `src/script/tune.rs`：将 `replace_flag_non_comment` 中的 `Regex::new` 移出每行循环、`insert_after_launch` 正则与 `physical_cores()` 改用 `OnceLock` 缓存。
- **增强 CI 测试覆盖**：`.github/workflows/build.yml` 新增 `windows-latest` 上的 Windows MSVC `cargo test --locked` 任务，并在 Linux 构建中增加 `cargo clippy` 检查。

### English

#### Fixed
- **Fixed `--wrap` exit deadlock when grandchildren inherit stdout/stderr pipes**: `src/wrap.rs` now calls `TerminateJobObject` and drops `JobGuard` immediately after child exit before joining reader threads.
- **Fixed engine updater race & stale-lock hang**: Added an in-process `ENGINE_JOB_STARTING` atomic guard and a 180s `mtime` staleness check in `src/engine.rs` so crashed PowerShell jobs never leave update buttons permanently locked.
- **Switched script writes to atomic writes**: Replaced raw `fs::write` calls on user/temp scripts in `src/script/mod.rs`, `src/script/launch.rs`, and `src/script/comfy.rs` with `config::atomic_write`.
- **Added timeouts to `llama-bench`, Windows `stop_script`, and `App::drop`**: Routed `llama-bench` (90s) and Windows PowerShell stop (10s) through `run_cmd_timeout`, and bounded `App::drop` cleanup to a 2s budget.
- **Hardened mutex recovery & case-insensitive model dedup**: Replaced silent `if let Ok` lock drops in critical `main.rs` paths with `unwrap_or_else(|e| e.into_inner())`, and made `ModelStore` deduplication ASCII case-insensitive.

#### Changed
- **Reduced per-frame and idle overhead**:
  - Cached unchanged script metadata by `(path, mtime, size)` in `scan_scripts()` and added a 5s TTL cache to `llama_current_pointer()`.
  - Filtered Windows `Get-CimInstance Win32_Process` via WQL `-Filter` to relevant processes only, lowered `nvidia-smi` timeout to 2s with a 60s negative cache, cached `find_strata_bin()` and `system_dark()`, and removed dead `reg_value_line`.
  - Relaxed idle background polling from 3s to 10s, added exponential backoff (`2.5s -> 5s -> 15s`) to Strata monitor probes, cached parsed `RuntimeStats` and `log_actual_path`, removed per-frame `log_cache.clone()`, precomputed sort keys in `refresh()`, hoisted `Regex::new` out of loops in `script/tune.rs`, and cached `physical_cores()`.
- **Expanded CI**: Added a `windows-latest` MSVC `cargo test --locked` job and informational `cargo clippy` check to `.github/workflows/build.yml`.

---

## [v1.0.92] - 2026-12-04

### 简体中文

#### 修复 (Fixed)
- **修复 Windows 可执行文件图标在 Linux 交叉编译后消失的问题**：`build.rs` 针对 `x86_64-pc-windows-gnu` 目标不再依赖会静默失败的 `winres` 裸名 `windres`/`ar`，改为直接调用 `x86_64-w64-mingw32-windres` 编译 `assets/icon.ico` 与版本信息为 COFF `.o` 并通过 `cargo:rustc-link-arg-bin=ai-launcher=...` 强制注入最终 `.exe`，彻底恢复桌面/资源管理器/任务栏图标。
- **完善 Strata v0.2.25（引擎 0.1.73 / `Ling-3.2-Air` `strata-ling32`）进程状态识别**：`src/script/process.rs` 的 `run_state()` 将 Strata 进程名匹配由精确匹配扩展为 `strata*` 前缀匹配，正确识别 `strata-ling32`、`strata-inkling`、`strata-hy4` 等全部分架构引擎，并更新调参页版本说明至 `v0.2.25`。

#### 新增 (Added)
- **新增 `ai-launcher` 自动检测新版本功能**：
  - 启动首帧在后台静默查询 GitHub Releases 最新版本（走已配置的下载代理与可选 GitHub Token，按语义化数值版本比较，不阻塞 UI）。
  - 检测到更高版本时在顶部状态栏显示可点击的 `⬆ 新版本 vX.Y.Z` 徽标，一键直达下载页。
  - 「关于」页与「设置 · 关于」新增「检查更新」手动检测按钮与状态展示；「设置 · 基本」新增「启动时自动检查新版本」开关（默认开启，持久化至 `config.json`），补齐全部中英文翻译。

### English

#### Fixed
- **Fixed missing Windows `.exe` icon when cross-compiling from Linux**: Updated `build.rs` for GNU targets (`x86_64-pc-windows-gnu`) to compile `assets/icon.ico` and `VERSIONINFO` directly via `x86_64-w64-mingw32-windres` into a COFF `.o` object and link it with `cargo:rustc-link-arg-bin=ai-launcher=...`, restoring the executable icon in Windows Explorer and taskbar.
- **Improved Strata v0.2.25 (engine 0.1.73 / `Ling-3.2-Air` `strata-ling32`) process detection**: Expanded Strata process matching in `src/script/process.rs` `run_state()` to match the `strata*` prefix so `strata-ling32`, `strata-inkling`, and `strata-hy4` are all recognized during loading, and updated Strata Tune version labels to `v0.2.25`.

#### Added
- **Added automatic update checking for `ai-launcher`**:
  - Silently checks GitHub Releases on startup in a background thread (honoring configured proxy and optional GitHub token, using numeric semantic version comparison).
  - Displays a clickable `⬆ Update vX.Y.Z` badge in the top bar when a newer release is available.
  - Added a manual "Check for updates" button and status indicator on the About page, plus an "Auto-check for updates on startup" toggle in Settings -> General (enabled by default, persisted in `config.json`), with full English translations.

---

## [v1.0.91] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **加固 `run_strata_cli()` 的系统工具路径与超时保护**：`src/script/mod.rs` 改用大小写不敏感判断 `.cmd`/`.bat`、统一走 `crate::proc::sys_tool("cmd")`，并复用 `system::run_cmd_timeout()` 增加 30 秒超时与进程树清理，防止子进程挂死。

#### 改进 (Changed)
- **消除冷启动首帧状态卡短暂空白**：为 `SystemStatus::default()` 提供 `"-"` 默认占位符，后台探测返回前的首帧视觉过渡更平滑。

### English

#### Fixed
- **Hardened `run_strata_cli()` with `sys_tool("cmd")` & timeout protection**: Switched `.cmd`/`.bat` detection in `src/script/mod.rs` to case-insensitive matching via `crate::proc::sys_tool("cmd")` and enforced a 30s timeout with process-tree cleanup via `system::run_cmd_timeout()`.

#### Changed
- **Smoothed cold-start first-frame status cards**: Initialized `SystemStatus::default()` with `"-"` placeholders so top-bar and status cards do not flash empty before background probes return.

---

## [v1.0.90] - 2026-12-03

### 简体中文

#### 改进 (Changed)
- **消除冷启动主线程同步子进程阻塞**：将 `App::new` 中的 `SystemStatus::probe()`、`system::lan_ips()` 与 `system::all_processes()` 移至首帧后台异步探测，Windows 下不再在建窗前串行等待多次 PowerShell 与 `nvidia-smi` 冷启动。
- **消除「用量」页空闲探活与重绘空转**：`usage_tab()` 仅在目标端口实际处于监听状态时才触发后台 `/metrics` 探活与 1 秒定时重绘；模型未运行时直接静默显示「模型未运行，暂无实时用量」。
- **模型库直启改为结构化 `Result` 判成败**：`start_llama_direct()` 与 `start_strata_direct()` 改为返回 `Result<String, String>`，`spawn_model_start()` 不再依赖脆弱的中英文错误子串匹配。
- **统一设置页数据目录打开逻辑**：数据目录「打开」按钮改走 `script::open_folder()` 并统一展示成功/失败提示。

### English

#### Changed
- **Eliminated cold-start UI-thread subprocess probes**: Deferred initial `SystemStatus::probe()`, `system::lan_ips()`, and `system::all_processes()` from `App::new` to first-frame background threads so the window opens immediately on Windows without waiting for PowerShell and `nvidia-smi`.
- **Stopped idle polling & repaint loops in Usage tab**: `usage_tab()` now triggers background `/metrics` probes and 1s repaints only while the target port is actually listening; stopped models immediately display the idle notice with zero wasted probes.
- **Switched Model Library direct launch to structured `Result`**: Updated `start_llama_direct()` and `start_strata_direct()` to return `Result<String, String>`, removing fragile localized substring error detection in `spawn_model_start()`.
- **Unified Settings data-directory open button**: Routed the Settings data-directory "Open" button through `script::open_folder()` with consistent toast feedback.

---

## [v1.0.89] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **消除点击 llama.cpp「检查并更新」时的 UI 主线程阻塞**：`engine::spawn_llama_update()` 提前拦截非 Windows 平台并立即写入初始运行态，将 `detect_llama_download_backend()` 显卡/驱动探测与安装脚本拉起全部移入后台线程，失败时通过进度文件回传错误。
- **修复 Strata `↻` 刷新与路径变动缓存残留**：设置页点击 Strata「重新扫描引擎目录」`↻` 时同步失效 `strata_archs_cache`、`system::invalidate_strata_archs_cache()` 与 `strata_engine_exe_cached` 静态缓存；切换/清空 `strata_path` 及自动安装完成后同步失效可执行文件缓存，确保新装分架构引擎（如 `inkling2`）无需重启即可自动路由。
- **完善自定义 `strata_path` 子目录回溯与监控回退**：`strata_components_dir_with_hint()` 支持从子目录（如 `control\bin`）向上回溯查找 `components`；`metrics::strata_cmd_from_env()` 在缺少 `scripts/strata-path.bat` 时回退读取进程内 `current_strata_hint()`。
- **补齐剩余 Windows 系统命令绝对路径解析**：将 `src/script/launch.rs`、`src/script/metrics.rs` 中的 `cmd` 以及 `src/system.rs` 中的 `taskkill`、`tasklist`、`where` 统一改为 `crate::proc::sys_tool(...)`。
- **修正「打开文件夹」失败与调参元信息写盘错误反馈**：`script::open_folder()` 改为返回 `Result<String, String>` 使失败提示按红色错误态展示；Strata 调参页 `@vision` / `@api_key` 写盘失败时弹出错误提示并回滚输入框。

#### 改进 (Changed)
- **模型库 `has_mmproj_cached()` 扫盘后台化**：改为后台线程异步刷新（5 秒 TTL + 按路径去重防并发），消除慢速磁盘下模型库页面周期性同步 `read_dir` 掉帧。
- **补齐设置页「指定目录」按钮选择器门控**：llama.cpp 与 Strata 更新卡片的「指定目录」按钮补齐 `!picking` 检查，与同页「选择文件夹」保持一致。

### English

#### Fixed
- **Eliminated UI-thread freeze on llama.cpp "Check & update"**: `engine::spawn_llama_update()` now fails fast on non-Windows, writes the initial running job immediately, and runs `detect_llama_download_backend()` and PowerShell launch on a background thread (reporting errors via `engine-job.json`).
- **Fixed stale Strata caches on `↻` rescan and path updates**: Clicking `↻` ("Rescan engine directory") now invalidates `strata_archs_cache`, `system::invalidate_strata_archs_cache()`, and `strata_engine_exe_cached`, and path changes/clears/auto-installs also clear the cached executable path so newly installed shape engines (e.g. `inkling2`) route automatically without restarting.
- **Improved custom `strata_path` ancestor lookup & metrics fallback**: `strata_components_dir_with_hint()` now walks parent directories to locate `components` when a subfolder such as `control\bin` is selected, and `strata_cmd_from_env()` falls back to `system::current_strata_hint()`.
- **Unified remaining bare Windows system commands via `sys_tool`**: Replaced remaining bare `cmd`, `taskkill`, `tasklist`, and `where` calls in `launch.rs`, `metrics.rs`, and `system.rs` with `crate::proc::sys_tool(...)`.
- **Fixed error feedback for `open_folder()` and Strata metadata writes**: Changed `script::open_folder()` to return `Result<String, String>` so missing-folder errors render in red, and surfaced `set_meta` write errors for `@vision` / `@api_key` in the Strata Tune tab.

#### Changed
- **Backgrounded `has_mmproj_cached()` scans in Model Library**: Moved 5s-TTL `find_mmproj()` scans to background threads with per-path in-flight deduplication to avoid periodic UI-thread `read_dir` stalls.
- **Added `!picking` guard to Settings engine-card folder pickers**: Gated both llama.cpp and Strata "Choose folder" buttons in the update cards on `!busy && !picking`.

---

## [v1.0.88] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复 Strata 动态架构缓存卡死与自定义路径未联动**：
  - `src/system.rs` 新增 `probe_strata_supported_archs_sync()` 与进程内 `set_strata_hint()` 路径提示，使 `strata_components_dir()` 在默认目录之外也能识别用户在设置页配置的自定义 `strata_path`（启动、修改或清空 Strata 路径以及 Strata 自动安装完成后同步更新并失效缓存）。
  - `src/main.rs` 后台探测线程 `strata_archs_cached()` 改为直接调用 `probe_strata_supported_archs_sync()`，避免在异步缓存尚未完成填充前把空结果对应的基础列表（`["qwen4exp", "qwen35moe"]`）永久缓存，从而导致已安装 `inkling2` 等额外 shape 组件时界面误路由到 `llama.cpp`。
- **统一收口残留的状态提示赋值**：将 `src/ui/panels.rs`（27 处）与 `src/ui/settings.rs`（2 处）中直接修改 `self.message` 的逻辑全部迁移至 `self.set_msg(..., err)`，消除成功/失败提示颜色偶发残留问题。
- **统一 Windows `cmd` 系统工具绝对路径**：将 `src/system.rs` 与 `src/ui/tune.rs` 中裸调用 `"cmd"` 改为 `crate::proc::sys_tool("cmd")`，提升精简 `PATH` 环境下的稳定性。

#### 改进 (Changed)
- **设置页 Strata 可执行文件探测后台化**：`src/ui/settings.rs` 中 `strata_engine_exe_cached()` 改为后台线程异步刷新（5 秒 TTL + `StaticBusyGuard` 防重入），消除设置页在缓存过期帧上于 UI 线程同步 `read_dir` 扫盘的微卡顿。

### English

#### Fixed
- **Fixed Strata dynamic architecture cache pinning & custom path propagation**:
  - Added `probe_strata_supported_archs_sync()` and an in-process `set_strata_hint()` in `src/system.rs` so `strata_components_dir()` honors the user's configured `config.strata_path` (updated and cache-invalidated on startup, path change/clear, and Strata auto-install completion).
  - Updated `strata_archs_cached()` in `src/main.rs` to call `probe_strata_supported_archs_sync()` on its background thread instead of reading the async cache prematurely and pinning the baseline list (`["qwen4exp", "qwen35moe"]`), ensuring installed shape components such as `inkling2` route dynamically to Strata.
- **Migrated all remaining raw toast assignments**: Converted the last 29 raw `self.message = ...` writes (`src/ui/panels.rs` and `src/ui/settings.rs`) to `self.set_msg(..., err)` so stale error colors never leak across toasts.
- **Unified Windows `cmd` resolution via `sys_tool`**: Replaced remaining bare `"cmd"` invocations in `src/system.rs` and `src/ui/tune.rs` with `crate::proc::sys_tool("cmd")`.

#### Changed
- **Backgrounded Strata executable lookup in Settings**: Converted `strata_engine_exe_cached()` in `src/ui/settings.rs` to an async background refresh (5s TTL with `StaticBusyGuard`), eliminating synchronous `read_dir` scans on the UI thread when the cache expires.

---

## [v1.0.87] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.0.86` Actions 构建错误**：`launch.rs` 中正则表达式改用 Rust raw string，避免普通字符串的非法转义；`process.rs` 中 Windows `tasklist` CSV 字段分隔符修正为逗号与引号组合。
- **修复 CI 中 Strata 架构测试的环境依赖**：`inkling2` 仅在本机安装对应 shape 组件时才由运行时动态识别，测试不再假设 CI runner 已安装 Strata；不改变产品运行逻辑。

### English

#### Fixed
- **Fixed the `v1.0.86` Actions build errors**: used a Rust raw string for the regex in `launch.rs` and corrected the Windows `tasklist` CSV delimiter in `process.rs`.
- **Removed an environment-dependent Strata architecture test assumption**: `inkling2` is detected dynamically only when its shape component is installed; product runtime behavior is unchanged.

---

## [v1.0.86] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.0.85` GitHub Actions 编译报错 (`E0500`)**：在 `src/ui/tune.rs` 的 `strata_tab_inner` 与 `tune_tab_inner` 中将 `self.set_msg(...)` 延迟到 `self.strata_params` / `self.tune_params` 及 `&self.bench_results` 借用作用域结束之后再调用，彻底消除闭包可变借用冲突。
- **统一状态提示与锁异常恢复**：将 `src/main.rs`、`src/ui/logs.rs` 与 `src/ui/panels.rs` 中残留的 `self.message = ...` 全部收敛至 `self.set_msg(...)`，并将 `main_tests` 锁读取改为 `unwrap_or_else(|e| e.into_inner())`。
- **加固脚本启停并发与跨平台安全性 (`src/script/`)**：
  - `launch.rs` 新增 `LAUNCH_SERIAL_LOCK` 串行锁消除启停 TOCTOU 竞态；校验 `@vision` 与 `@api_key` 参数合法性；Windows `.sh` 改为直接调用 `bash` 执行避免 `cmd /c` 引号截断；`start_strata_direct` 增加 350ms 早退日志检查；Linux `stop_script` 跳过注释行检查 `--stop`、校验端口范围并移除无端口约束的宽泛 `pkill -f` 兜底。
  - `process.rs` 将 `save_launch_pids` / `save_overrides` 磁盘写入移出互斥锁；非 Windows `kill_pid_tree` 在 `SIGKILL` 前轮询等待退出，`pid_alive` 在无 `/proc` 平台（如 macOS）回退 `kill -0`；Windows `port_proc` 过滤 `tasklist` CSV 引号行。
  - `metrics.rs` 过滤 `http_get_auth` Bearer 头中的 `\r`/`\n` 换行符，修复 `strata_snapshot_with_key` 的 JSON 尾边界切片；`tune.rs` 的 `parse_bench_tg` 改为按列精确匹配 `tg<数字>` 单元格；`mod.rs` 的 `ModelScript::log_path` 改用 `file_stem()` 剥离扩展名，且 `extract_var` 跳过注释行。
- **修复引擎下载、系统探测与控制台包装器边界**：
  - `src/proc.rs`：`sys_tool` 处理空 `SystemRoot` 并避免重复拼接 `.exe`。
  - `src/engine.rs`：强制 `Tls12`、拦截 Windows `socks5://` 代理、使用 `.GetAwaiter().GetResult()` 暴露真实异常、支持未知 `Content-Length` 进度显示、优先匹配最新非草稿发行版内的可用后端包，并在解压失败后清理损坏压缩包与临时安装包。
  - `src/system.rs`：`detect_llama_download_backend` 要求 `nvidia-smi` 退出码为 0 且成功解析 CUDA 版本后才判定 NVIDIA 后端；将 Windows `SystemStatus::probe()` 合并为单次 `nvidia-smi` 查询并统一 `sys_tool("powershell")` 路径。
  - `src/wrap.rs`：首个 token 到达时立即输出耗时提示，不再受 1 秒节流延迟；`src/model_store.rs` 支持解析手写 JSON 中的数字字段。

#### 改进 (Changed)
- **增强 CI 编译与测试检查**：在 `.github/workflows/build.yml` 中为 Linux 构建增加 `cargo test --locked`，为 Windows 交叉编译增加 `cargo check --locked --target x86_64-pc-windows-gnu --tests`。

### English

#### Fixed
- **Fixed `v1.0.85` GitHub Actions compile error (`E0500`)**: Deferred `self.set_msg(...)` calls in `strata_tab_inner` and `tune_tab_inner` (`src/ui/tune.rs`) until after mutable borrows of `self.strata_params` / `self.tune_params` and `&self.bench_results` end.
- **Unified toast helpers & mutex poison recovery**: Migrated remaining raw `self.message = ...` assignments in `src/main.rs`, `src/ui/logs.rs`, and `src/ui/panels.rs` to `self.set_msg(...)`, and switched `main_tests` lock acquisition to `unwrap_or_else(|e| e.into_inner())`.
- **Hardened script launch/stop concurrency & cross-platform safety (`src/script/`)**:
  - `launch.rs`: Added `LAUNCH_SERIAL_LOCK` to prevent launch TOCTOU races; validated `@vision` and `@api_key`; spawned `bash` directly for `.sh` on Windows without `cmd /c` quote mangling; added 350ms early-exit log inspection in `start_strata_direct`; skipped comment lines on `--stop` checks, validated `u16` ports, and removed broad un-ported `pkill -f` fallbacks on Linux.
  - `process.rs`: Moved `save_launch_pids` / `save_overrides` disk writes outside mutex locks; polled `pid_alive` before `SIGKILL` in `kill_pid_tree`; fell back to `kill -0` in `pid_alive` when `/proc` is absent (macOS); filtered CSV quoted lines in Windows `port_proc`.
  - `metrics.rs`: Stripped `\r`/`\n` from `http_get_auth` Bearer headers and bounded `strata_snapshot_with_key` JSON slicing with `rfind('}')`; matched `tg<digits>` per column in `parse_bench_tg`; used `file_stem()` in `ModelScript::log_path` and skipped comment lines in `extract_var`.
- **Fixed engine downloader, system probes & wrapper edge cases**:
  - `src/proc.rs`: Handled empty `SystemRoot` and avoided double `.exe` in `sys_tool`.
  - `src/engine.rs`: Enforced `Tls12`, rejected `socks5://` proxies on Windows, switched `.Result` to `.GetAwaiter().GetResult()`, reported chunked progress when `Content-Length` is unknown, prioritized the newest non-draft release before matching backend assets, and cleaned up corrupt zips and temporary installers.
  - `src/system.rs`: Required exit 0 and parsed `CUDA Version:` in `detect_llama_download_backend`, merged Windows `SystemStatus::probe()` into a single `nvidia-smi` call, and routed remaining PowerShell calls through `sys_tool("powershell")`.
  - `src/wrap.rs` & `src/model_store.rs`: Printed first-token timing immediately without waiting for the 1s throttle, and supported numeric JSON fields in `ModelStore::load`.

#### Changed
- **Added CI test checks**: Added `cargo test --locked` on Linux and `cargo check --locked --target x86_64-pc-windows-gnu --tests` on Windows in `.github/workflows/build.yml`.

---

## [v1.0.85] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.0.84` GitHub Actions 交叉编译报错 (`E0433`)**：将 `Cargo.toml` 中的 `winres = "0.1"` 从 `[target.'cfg(windows)'.build-dependencies]` 移回 `[build-dependencies]`，确保在 Linux 主机执行 `cargo build --release --target x86_64-pc-windows-gnu` 时 `build.rs` 能正常链接 `winres`。
- **修复状态提示颜色残留与静默丢弃保存错误**：在 `src/main.rs` 新增 `App::set_msg`、`App::save_config` 与 `App::save_models` 辅助方法并统一替换 `panels.rs`、`tune.rs`、`logs.rs`、`library.rs`、`settings.rs` 中的直接赋值与 `let _ = *.save()`，消除 `message_err` 错色及配置/模型库写盘失败静默吞错问题。
- **修复手动停机误报意外退出**：在 `BgActionResult::Stop` 与 `BgActionResult::Message` 处理中同步清理 `self.was_running`，避免点击「停止」或「■ 一键停止」后误触发意外退出提示。
- **修复界面交互与表单覆盖问题**：模型详情页 `edit_key` 仅绑定模型名（不再因切换至调参页而覆盖未保存的表单输入）；切换左侧筛选标签时自动清理 `self.editing` 原地改名状态；未选中条目时禁用「删除选中」按钮；修复浅色主题下底部「■ 一键停止」按钮文字与背景对比度。
- **修复未运行模型的用量页误导提示**：`usage_tab` 在模型未运行或端口未监听时改显示中性提示「模型未运行，暂无实时用量」，并清理 `tune.rs` 中未使用的 `clear_bench` 残留代码。

#### 改进 (Changed)
- **清理 `i18n.rs` 冗余翻译**：移除 45 条已废弃的英文映射（含 5 条带前导空格的重复条目），补充「模型未运行，暂无实时用量」英文翻译（526 条映射，0 重复、0 缺失、0 冗余）。

### English

#### Fixed
- **Fixed `v1.0.84` GitHub Actions cross-compile error (`E0433`)**: Moved `winres = "0.1"` back from `[target.'cfg(windows)'.build-dependencies]` to `[build-dependencies]` in `Cargo.toml` so `build.rs` can resolve `winres` when cross-compiling from Linux hosts (`--target x86_64-pc-windows-gnu`).
- **Fixed stale toast error colors & silent config/model save failures**: Added `App::set_msg`, `App::save_config`, and `App::save_models` in `src/main.rs` and migrated `panels.rs`, `tune.rs`, `logs.rs`, `library.rs`, and `settings.rs` away from raw `self.message =` assignments and `let _ = *.save()`.
- **Fixed false crash alert on manual Stop**: Cleared stopped keys (or all keys on Stop-All) from `self.was_running` in `BgActionResult::Stop` / `Message` so manual stops never trigger unexpected-exit alerts.
- **Fixed UI state & contrast issues**: Keyed Model Detail `edit_key` on `m.name` to preserve unsaved inputs across tab switches; cleared `self.editing` when changing sidebar filters; disabled "Delete selected" when nothing is selected; improved light-theme contrast on the runbar "■ Stop all" button.
- **Improved Usage tab idle state & dead-code cleanup**: Displayed a neutral `"Model is not running - no live usage yet"` notice in `usage_tab` when stopped, and removed unused `clear_bench` code in `tune.rs`.

#### Changed
- **Cleaned up `i18n.rs`**: Removed 45 unused entries (including 5 leading-space duplicates) and added the translation for `"Model is not running - no live usage yet"` (526 entries; 0 duplicates, 0 missing, 0 unused).

---

## [v1.0.84] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.0.83` 编译报错**：修正 `src/wrap.rs` 中 `process_line()` 提取后的 `continue;` 与多余闭合大括号导致的语法错误。
- **修复 AMD HIP DLL 版本提取与系统工具路径**：`detect_amd_hip_version()` 改用剥离 `amdhip64` 前缀并按数值元组排序（避免 `amdhip64_6.dll` 被误解析为 `HIP 64_6`），`detect_llama_download_backend()` 统一通过 `sys_tool("powershell")` 调用。
- **修复 HTTP Chunked 解码与 Prometheus 标签空格解析**：`http_get_auth()` 完整解码 `Transfer-Encoding: chunked` 响应体，`parse_usage_prometheus()` 与 `parse_llama_metrics_text()` 跳过 `{...}` 标签内空格，避免指标数值错位。
- **修复端口属主误判、切模型端口竞态与调参正则吞参数**：`port_owned_by_kind()` 对 `pid == 0` 或未知端口返回 `false`；`model_running()` 绑定端口 PID 核对模型名；`start_llama_direct()` 杀旧进程后短暂轮询等待端口释放；`replace_flag_non_comment()` 不再把紧邻的无值参数（如 `-fa -ngl 99`）误当键值吞掉。
- **修复模型库端口冲突、Strata 日志速度与用量清空竞态**：模型库自动分配端口同时避开脚本与局域网端口，已关联视觉时禁用重复点击「添加视觉」；`log_tab` 为 Strata 脚本接入 `spawn_strata_probe` 实时速度并为三个 `ScrollArea` 增加独立 `id_salt`；`usage_tab` 引入代际号防止清空用量后被在途探测写回旧值，并移除重复提示。

#### 改进 (Changed)
- **降低空闲重绘与磁盘轮询开销**：`panels.rs` 按 Toast 剩余时间与 3 秒周期精准排期重绘，仅在 `engine_job.running` 时轮询 `engine-job.json`，并由后台探活的 `probe_dirty` 驱动 `refresh()`。
- **优化查找与渲染性能**：`i18n::t` 英文查表改用 `OnceLock<HashMap>` O(1) 查找；`theme::pill` / `chip` 直接复用 `Galley` 避免重复排版；`about_body` 改用静态字节加载 `saya.png` 消除每帧 335 KB 堆拷贝；`Cargo.toml` 将 `winres` 移至 Windows 目标专属 `build-dependencies`。

### English

#### Fixed
- **Fixed `v1.0.83` build error (`src/wrap.rs`)**: Replaced leftover `continue;` statements with `return;` and removed the stray closing brace in `process_line()`.
- **Fixed AMD HIP DLL version parsing & PowerShell path**: Stripped the `amdhip64` prefix and sorted DLLs numerically in `detect_amd_hip_version()` (fixing `amdhip64_6.dll` -> `HIP 64_6`), and routed `detect_llama_download_backend()` through `sys_tool("powershell")`.
- **Fixed HTTP chunked decoding & Prometheus label-space parsing**: Decoded `Transfer-Encoding: chunked` bodies in `http_get_auth()`, and skipped `{...}` label contents before parsing metric values.
- **Hardened port ownership, model-switch race & tuning flag replacement**: Returned `false` in `port_owned_by_kind()` when `pid == 0` or unmapped, bound `model_running()` checks to the listening PID, polled briefly for port release in `start_llama_direct()`, and prevented `replace_flag_non_comment()` from swallowing adjacent bare flags.
- **Fixed Model Library port collisions, Strata log speed & usage clear race**: Avoided script and LAN ports when auto-assigning Model Library ports, disabled redundant "Add vision" clicks, wired `spawn_strata_probe` into `log_tab` with distinct `ScrollArea` `id_salt`s, and added a generation counter to `usage_tab` clears.

#### Changed
- **Reduced idle repaints & disk polling**: Scheduled `panels.rs` repaints by remaining toast/refresh intervals, polled `engine-job.json` only while `engine_job.running`, and let `probe_dirty` drive `refresh()`.
- **Performance & build cleanup**: Switched `i18n::t` English lookup to `OnceLock<HashMap>`, reused `Galley` in `theme::pill` / `chip`, used static `Bytes` for `saya.png` in `about_body`, and scoped `winres` under `[target.'cfg(windows)'.build-dependencies]`.

---

## [v1.0.83] - 2026-12-03

### 简体中文

#### 新增 (Added)
- **自动检测 AMD HIP / ROCm 版本并匹配 `llama.cpp` 后端包**：新增 `detect_amd_hip_version()` 与 `detect_llama_download_backend()`，自动识别本机 CUDA（`13.*` → `12.*`）与 AMD HIP/ROCm（`hip-radeon` / `hip-*`），在缺少对应 GPU 发行包时依次回退至 `vulkan` 与 `cpu`，并在环境检测报告中显示检测到的后端与版本。

#### 修复 (Fixed)
- **加固后台引擎下载与并发控制**：新增 `read_job_checked()` 与并发锁检查防止重复启动下载/安装任务；PowerShell 进度文件改用 `$PID.tmp` 原子替换并增加重试，`Get-File` 校对实际下载字节数，外层按后端优先级遍历正则、内层过滤非草稿版本挑选最新可用发行包。
- **修复配置文件、模型库与控制台包装器边界**：`config.rs` 与 `model_store.rs` 自动剥离 UTF-8 BOM 并在读取异常或结构损坏时备份原文件；`wrap.rs` 新增 Windows Job Object (`KILL_ON_JOB_CLOSE`) 防孤儿进程、恢复控制台代码页、`cmd /c` 包装 `.cmd`/`.bat`、64 KiB 有界行缓冲与 `BrokenPipe` 安全输出；`main.rs` 改用 `appdata_dir/instance.lock` 单实例锁、UTF-8 跨块缓冲解码及调优保存失败提示。
- **修复系统探测与代理校验**：`system.rs` 补齐 Linux `/proc` 进程扫描、`strata` 相对路径与可执行权限过滤、`socks5://` 下载代理拦截、Strata 架构 `RwLock` 缓存与清空接口，以及超时子进程 `stdin` 关闭。

#### 改进 (Changed)
- **优化左右侧边栏与顶部标签页切换逻辑**：
  - 点击左侧任意脚本或模型（即使当前已选中）自动从「设置 / 模型库 / 关于」切回「详情」页。
  - 底部「设置」按钮改为在「设置 ↔ 详情」之间切换；未选中任何项目时，顶部栏隐藏仅针对具体项目的「调参 / 日志/速度 / 用量」标签。
  - 模型库卡片新增「查看详情」快捷按钮，在「设置 / 关于」页拖入单个模型时自动跳转至该模型详情页。

### English

#### Added
- **Auto-detect AMD HIP / ROCm version for `llama.cpp` downloads**: Added `detect_amd_hip_version()` and `detect_llama_download_backend()` to match NVIDIA CUDA (`13.*` -> `12.*`) and AMD HIP/ROCm (`hip-radeon` / `hip-*`) Windows releases, falling back cleanly through `vulkan` to `cpu` and reporting detected backends in environment diagnostics.

#### Fixed
- **Hardened engine downloader & concurrency guards**: Added `read_job_checked()` and concurrent launch checks; used `$PID.tmp` atomic writes with retries for PowerShell progress, verified exact downloaded byte counts in `Get-File`, and selected the newest non-draft release matching backend priority order.
- **Hardened config, model store, wrapper & app lifecycle**: Stripped UTF-8 BOM and backed up corrupt/unreadable files in `config.rs` and `model_store.rs`; added Windows Job Objects (`KILL_ON_JOB_CLOSE`), console codepage restoration, `.cmd`/`.bat` `cmd /c` wrapping, 64 KiB bounded line buffering, and `BrokenPipe`-safe stdout in `wrap.rs`; moved `instance.lock` to `appdata_dir`, added UTF-8 chunk buffering, and surfaced auto-tune save errors in `main.rs`.
- **Hardened system probes & proxy checks**: Added Linux `/proc` enumeration, relative `.local/bin` Strata root inference, executable filtering, Windows `socks5://` proxy rejection, and `RwLock`-backed `strata_supported_archs` invalidation.

#### Changed
- **Streamlined sidebar & top-tab navigation**:
  - Clicking any sidebar script or model now switches from Settings / Models / About back to Detail (even if already selected).
  - Bottom Settings button toggles between Settings and Detail; item-only tabs (Tune / Log / Usage) are hidden when no item is selected.
  - Added a "View detail" button to Model Library cards and switched to Detail when dropping a single model from Settings or About.

---

## [v1.0.82] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复模型详情页「浏览…」修改模型路径无效**：`PickedGgufForEdit` 同时兼容 `edit_key` 前缀匹配（`m:<name>` / `m:<name>|...`）与当前选中的 `SelectedItem::Model`，解决选完文件后 `edit_path` 不回填的问题。
- **修复自动调优完成后 `edit_key` 前缀匹配不一致**：`poll_tune_result()` 同步匹配 `m:<name>` 与 `m:<name>|...` 两种缓冲 key，确保停留在详情页或调参页时都能即时刷新调优参数。
- **修复侧边栏筛选空状态误报**：在 `llama` / `strata` 筛选下同时统计脚本与模型库条目，纯模型库用户不再看到「这个筛选下没有脚本」误提示。
- **修复手动修改/清除 Strata 路径后缓存残留与按钮连点**：修改或清除 `strata_path` 时同步清空 `strata_engines` 与 `strata_archs_cache` 并立即重写 `scripts/*-path.bat`；为设置页 Strata「选择文件夹」按钮补齐 `!picking` 门控。

#### 改进 (Changed)
- **模型库「日志/速度」页启用自动滚底**：为模型库日志滚动区补齐 `.stick_to_bottom(true)`，查看模型加载日志时自动跟随最新输出。
- **完善设置页代理保存反馈与引擎路径同步**：点击下载代理「保存」后给出明确提示（「代理已保存」/「已清除代理（恢复直连）」），并在保存或清除各引擎路径时立即同步 `scripts/*-path.bat`。

### English

#### Fixed
- **Fixed Browse button in Model Detail not updating model path**: Updated `PickedGgufForEdit` to match both `m:<name>` / `m:<name>|...` edit keys and the active `SelectedItem::Model` so newly picked paths fill in reliably.
- **Fixed `edit_key` prefix mismatch after auto-tune**: Updated `poll_tune_result()` to invalidate both `m:<name>` and `m:<name>|...` edit buffers on Detail and Tune tabs.
- **Fixed false empty-filter notice in sidebar**: Counted both scripts and Model Library entries under `llama` / `strata` filters so Model Library-only users no longer see "No scripts match this filter".
- **Cleared Strata caches & gated folder picker on path changes**: Invalidated `strata_engines` and `strata_archs_cache` and synced `scripts/*-path.bat` when setting or clearing `strata_path`; disabled Strata's "Choose folder" button while a picker is already open.

#### Changed
- **Auto-scroll in Model Library Log tab**: Added `.stick_to_bottom(true)` to the Model Library log `ScrollArea` to follow live loading output.
- **Added proxy save feedback & immediate path-env sync**: Displayed confirmation toasts when saving or clearing the download proxy, and synced `scripts/*-path.bat` immediately on engine path changes.

---

## [v1.0.81] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复 `v1.0.80` 编译报错**：修正 `src/ui/panels.rs` 中 `super::library::collect_dropped_model_paths` 的模块路径引用（解决 `E0425`）。
- **补齐模型库直启 Strata 模型的实时监控、API Token 复制与鉴权用量统计**：新增 `strata_model_preset()`、`strata_api_key_for_preset()`、`strata_snapshot_by_preset()` 与 `usage_tick_strata_preset()`，模型库直启 Strata 模型现可正常显示预填/解码/上下文占用指标、一键复制 API Token 并携带 Bearer Key 读取 `/metrics/prometheus` 用量。
- **补齐模型库直启「加载中…」状态与防重复启动门控**：新增 `model_loading()`（结合启动 PID 与近期启动窗口），大型 GGUF 与 Strata 冷启动期间在侧边栏、模型库卡片与详情页显示黄色「加载中…」(`◐`)，锁定重复启动/删除/改名并支持点击「停止」或「■ 一键停止」中止加载。
- **拖拽目录自动过滤分片 GGUF 后续分片**：新增 `is_secondary_gguf_shard()`，拖入含 `*-00001-of-00004.gguf` 等分片模型的文件夹时仅导入首片，不再把 `00002`～`0000N` 误当作独立模型入库。
- **修复 Strata 模型库直启日志不断追加堆积**：`start_strata_direct()` 改为每次启动优先截断重建日志（文件被占用时再回退追加），与脚本和 llama.cpp 直启行为一致。

#### 改进 (Changed)
- **模型库卡片与详情页按引擎区分展示字段**：Strata 模型卡片改为展示 `strata · ctx / kv / parallel / turbo` 并隐藏 llama.cpp 专属的 `mmproj` 视觉提示；模型详情页对 Strata 仅展示 `ctx / parallel / 额外参数` 及对应说明。
- **模型库详情页补齐「局域网」接口地址**：开启局域网共享后同步展示可点击复制的 `http://<LAN_IP>:<port>/v1` 地址。

### English

#### Fixed
- **Fixed `v1.0.80` build error (`E0425`)**: Qualified `super::library::collect_dropped_model_paths` in `src/ui/panels.rs`.
- **Added live monitoring, API Token copy, and authenticated Usage for Model Library Strata models**: Added `strata_model_preset()`, `strata_api_key_for_preset()`, `strata_snapshot_by_preset()`, and `usage_tick_strata_preset()` so direct-launched Strata models show Prefill/Decode/Context cards, a Copy API Token button, and Bearer-authenticated `/metrics/prometheus` usage.
- **Added "Loading..." state & launch guards for Model Library models**: Added `model_loading()` so large GGUF and Strata cold starts show amber "Loading..." (`◐`) in the sidebar, Library cards, and Detail view, blocking duplicate launches/deletes/renames while allowing Stop / Stop-All to abort.
- **Skipped secondary split-GGUF shards on folder drag-and-drop**: Added `is_secondary_gguf_shard()` so dropping a sharded GGUF folder imports only shard `00001` instead of adding every shard separately.
- **Truncated logs on `start_strata_direct()`**: Truncated the model log file on each direct Strata launch (falling back to append only if locked), matching `start_script()` and `start_llama_direct()`.

#### Changed
- **Engine-aware Model Library cards & Detail fields**: Displayed `strata · ctx / kv / parallel / turbo` (hiding llama.cpp `mmproj` rows) on Strata Library cards, and showed only `ctx / parallel / Extra args` with Strata hints on Strata Model Detail.
- **Added clickable LAN endpoint to Model Library Detail**: Displayed the `http://<LAN_IP>:<port>/v1` copyable address when LAN sharing is enabled.

---

## [v1.0.80] - 2026-12-03

### 简体中文

#### 新增 (Added)
- **完整支持 Strata `.strata` 格式模型**：
  - 模型库导入、文件选择器（Windows / Linux `zenity` / `kdialog`）与脚本模型扫描同步支持 `.strata` 与 `.gguf` 文件。
  - 新增 `is_strata_file()`，自动剥离 `.strata` 扩展名、跳过 GGUF 头部解析与 `llama-bench` 自动调优、自动路由至 Strata 引擎、默认从 `8192` 起分配端口，并在模型详情页显示「实际用 Strata（.strata 格式）」。
- **全局拖拽导入模型文件到模型库**：
  - 将拖拽导入由「模型库」页提升至主窗口全局生效，任意页面直接拖入 `.gguf` / `.strata` 模型文件或包含它们的文件夹即可自动入库（单层目录扫描）。
  - 拖入文件悬停在窗口上方时显示高亮边框与提示遮罩；拖入不支持的文件类型时给出明确错误提示；单个模型导入成功后自动选中该模型。

#### 修复 (Fixed)
- **拖拽/扫目录自动过滤 `mmproj` 视觉投影文件**：新增 `is_mmproj_file()`，拖入整个模型目录或多选文件时自动跳过 `mmproj-*.gguf`，避免把视觉投影权重误当作独立对话模型入库。
- **修复 Linux 停止模型库直启 llama.cpp 时的端口前缀误匹配**：`stop_llama_direct()` 兜底 `pkill -f` 补齐 `--port(=|[[:space:]]+)<port>([[:space:]]|$)` 词边界，防止端口 `808` 误杀 `8080`。

### English

#### Added
- **Full `.strata` model format support**:
  - Model Library import, file pickers (Windows / Linux `zenity` / `kdialog`), and script model scanning now recognize `.strata` alongside `.gguf`.
  - Added `is_strata_file()` to strip `.strata` suffixes, skip GGUF header parsing and `llama-bench` auto-tuning, route automatically to the Strata engine, allocate default ports starting from `8192`, and display `Using Strata (.strata format)` in Model Detail.
- **Global drag-and-drop into Model Library**:
  - Promoted drag-and-drop import to the entire window so dropping `.gguf` / `.strata` files or folders containing them works from any tab (with 1-level directory scanning).
  - Added a foreground drag-hover overlay with accent border and prompt, explicit feedback when dropping unsupported files, and automatic selection when a single model is imported.

#### Fixed
- **Filtered `mmproj` vision projector files during drag/folder import**: Added `is_mmproj_file()` so dropping a model folder or multi-selecting files skips `mmproj-*.gguf` instead of importing it as a standalone chat model.
- **Fixed Linux `stop_llama_direct()` port prefix over-matching**: Added strict `--port(=|[[:space:]]+)<port>([[:space:]]|$)` word boundaries to the fallback `pkill -f` pattern so port `808` cannot match `8080`.

---

## [v1.0.79] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复「重新自动调优」清空用户高级参数**：`poll_tune_result()` 仅回写自动调优实际测出的 6 项核心参数（`ctx` / `ngl` / `fa` / `threads` / `batch` / `parallel`），完整保留用户已配置的 KV 量化、MoE CPU 卸载、显存自适应、思考开关、API Key、布尔开关、额外参数及 Strata 选项。
- **修复自动调优完成后详情/调参页未刷新缓存**：调优落盘后自动清空当前模型的 `edit_key` 与 `strata_model_edit_key`，防止旧输入缓冲在失焦或保存时反覆写刚测出的最优参数。
- **修复模型库直启停掉同组脚本后可能残留「加载中…」**：`spawn_model_start()` 将后台停掉的对话类脚本 key 回传主线程移出 `self.launching`，保证侧边栏状态即时同步。

### English

#### Fixed
- **Preserved advanced user parameters on re-auto-tune**: `poll_tune_result()` now updates only the 6 benchmarked fields (`ctx`, `ngl`, `fa`, `threads`, `batch`, `parallel`), keeping user-configured KV quantization, MoE offload, `--fit`, reasoning, API key, boolean toggles, extra args, and Strata settings intact.
- **Refreshed Detail/Tune edit buffers after auto-tune**: Cleared `edit_key` and `strata_model_edit_key` when auto-tune completes so stale UI buffers cannot overwrite newly tuned values on blur or save.
- **Cleared `self.launching` for scripts stopped by Model Library launch**: Propagated stopped group-0 script keys from `spawn_model_start()` back to the UI thread so stopped loading scripts never stay stuck as "Loading...".

---

## [v1.0.78] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复 llama.cpp 脚本调参页切回「引擎默认」无法删除旧参数**：`apply_tune()` 对 `-fa`、`--fit`、`--reasoning` 三个药丸开关在置空时主动调用 `remove_kv_flag_non_comment()` 移除脚本中的旧参数，不再静默跳过。
- **修复模型库「调参」页与「详情」页缓存互相覆盖**：模型库 llama.cpp 调参页改用 `self.m_edit` 跨帧缓冲（失焦/回车/点保存时落盘，消除逐字写盘），并与详情页天然同步；Strata 调参页保存后亦重置 `self.edit_key`，彻底杜绝切页保存时旧缓存回写。
- **加固 `llama.cpp` `--api-key` 校验与监控鉴权**：新增 `valid_api_key()` 在模型库与脚本调参页统一拦截空格及 shell 元字符；启动 llama.cpp 时自动登记端口 API Key，`/metrics` 与 `/props` 探活自动携带 `Authorization: Bearer <key>` 请求头，启用鉴权后速度与用量统计正常工作。
- **修复 `insert_llama_flag()` 误插到变量赋值行**：跳过 `set ...`、`export ...` 及 `VAR=...` 变量定义行，仅向实际执行 `llama-server` 的命令行追加新参数。

### English

#### Fixed
- **Fixed llama.cpp script Tune "Engine default" not removing old flags**: `apply_tune()` now removes existing `-fa`, `--fit`, and `--reasoning` flags from the script when reset to empty instead of skipping them.
- **Fixed Model Library Tune vs. Detail cache overwrites**: Shared `self.m_edit` as the cross-frame buffer in the llama.cpp Model Tune tab (persisting on blur/Enter/Save instead of every keystroke) and invalidated `self.edit_key` after Strata Tune saves so switching tabs never overwrites edits with stale values.
- **Hardened `llama.cpp` `--api-key` validation & metrics auth**: Added `valid_api_key()` validation against whitespace/shell metacharacters in both Model Tune and Script Tune; registered port API keys on launch so `/metrics` and `/props` automatically send `Authorization: Bearer <key>` headers.
- **Prevented `insert_llama_flag()` from appending to variable assignments**: Skipped `set ...`, `export ...`, and `VAR=...` lines so new flags are only appended to the actual `llama-server` invocation line.

---

## [v1.0.77] - 2026-12-03

### 简体中文

#### 新增 (Added)
- **全面补齐最新版 `llama.cpp` (`llama-server`) 常用启动参数与开关**（同步支持模型库直启与 llama.cpp 脚本调参页，完全向后兼容旧 `models.json`）：
  - **FlashAttn (`-fa`)**：支持 `auto` / `on` / `off` 与「引擎默认」切换。
  - **KV 缓存量化 (`-ctk` / `-ctv`)**：模型库直启新增 `f16` / `q8_0` / `q4_0` 一键切换，长上下文显著节省显存。
  - **性能与显存控制**：新增物理批大小 (`-ub` / `--ubatch-size`)、MoE 专家 CPU 卸载层数 (`--n-cpu-moe`)、显存自适应开关 (`--fit on/off`) 及 Prompt KV 内存缓存上限 (`--cache-ram`)。
  - **推理、多卡与鉴权**：新增思考开关 (`--reasoning on/off`)、多卡切分 (`--split-mode none/layer/row/tensor`)、主卡序号 (`--main-gpu`) 与掩码输入的 `--api-key`。
  - **常用布尔开关**：新增 `--jinja`、`--no-mmap`、`--mlock`、`--no-warmup` 独立复选框。
- **统一模型库 `llama.cpp` 调参体验**：模型库「调参」页由只读预览升级为可滚动的完整交互编辑表单（与 Strata 调参页体验一致），并保留「重新自动调优」按钮。

#### 修复 (Fixed)
- **修复 llama.cpp 脚本调参页静默丢弃新增参数**：`apply_tune()` 在脚本中未找到已有参数时不再忽略，而是通过 `insert_llama_flag()` 自动追加到 `llama-server` 命令行（保留行尾续行符 `^`/`\` 与输出重定向）；布尔开关先清理旧项再按需写入。
- **修正模型详情页中文标签**：将误标的「KV 类型 fa」修正为「FlashAttn fa」并更新提示为 `auto / on / off`；补齐全部 16 条新增中英双语翻译（551 条映射，0 重复、0 缺失）。

### English

#### Added
- **Expanded modern `llama.cpp` (`llama-server`) launch parameter & toggle support** across both Model Library direct launch and llama.cpp script tuning (fully backwards-compatible with existing `models.json`):
  - **FlashAttn (`-fa`)**: Supports `auto` / `on` / `off` plus "Engine default".
  - **KV cache quantization (`-ctk` / `-ctv`)**: Added `f16` / `q8_0` / `q4_0` selector for Model Library direct launches.
  - **Performance & VRAM tuning**: Added micro-batch size (`-ub` / `--ubatch-size`), MoE CPU offload layers (`--n-cpu-moe`), auto-fit VRAM toggle (`--fit on/off`), and Prompt KV RAM cache cap (`--cache-ram`).
  - **Reasoning, multi-GPU & auth**: Added `--reasoning on/off`, `--split-mode` (`none`/`layer`/`row`/`tensor`), `--main-gpu`, and masked `--api-key` input.
  - **Common boolean switches**: Added checkboxes for `--jinja`, `--no-mmap`, `--mlock`, and `--no-warmup`.
- **Unified Model Library `llama.cpp` tuning tab**: Upgraded the Model Library llama.cpp Tune tab from read-only preview to a full scrollable interactive editor alongside "Re-run auto-tune".

#### Fixed
- **Fixed `apply_tune()` silently dropping newly added flags**: Missing flags are now appended cleanly to the `llama-server` command line via `insert_llama_flag()` (preserving trailing `^`/`\` continuations and redirections), and boolean toggles are deduplicated before writing.
- **Fixed mislabeled Chinese `fa` field**: Renamed `"KV 类型 fa"` to `"FlashAttn fa"` with `auto / on / off` hint, and added all 16 new English translations (100% i18n coverage).

---

## [v1.0.76] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **消除 UI 线程首次同步探测 Strata 架构**：`system::strata_supported_archs()` 改为首次在后台线程异步探测并回填缓存，移除 `engine_for_arch()` 的冗余 `OnceLock`，避免首帧渲染自动引擎模型时同步启动 `strata --families` 导致短暂卡顿。
- **补齐 `%USERPROFILE%` 路径展开**：`extract_model_path()` 同步展开 Windows 批处理常用的 `%USERPROFILE%`（兼容大小写），修复含该变量的 `.bat` 脚本无法执行基准优化的问题。
- **统一 Windows 系统工具绝对路径解析**：将 `sys_tool()` 提升至 `src/proc.rs` 供全局复用，`engine.rs`、`system.rs` 与 `ui/helpers.rs` 中全部 `powershell`、`netsh`、`reg`、`rundll32` 调用统一解析至 `System32` 绝对路径，避免精简 `PATH` 环境下静默失效。
- **补齐 `update_port()` 硬编码 `--port` 改写**：当外部导入脚本未定义 `PORT=` 变量而是在命令行直接写死 `--port N` / `--port=N` 时，保存端口时自动兜底改写非注释行中的 `--port` 参数。

### English

#### Fixed
- **Eliminated first-frame synchronous `strata --families` probe on UI thread**: Updated `system::strata_supported_archs()` to populate its cache asynchronously in a background thread and removed the redundant `OnceLock` in `engine_for_arch()`, preventing UI stalls when first rendering auto-engine models.
- **Expanded `%USERPROFILE%` in `extract_model_path()`**: Added `%USERPROFILE%` expansion (case-insensitive) alongside `$HOME` / `${HOME}` so Windows `.bat` scripts referencing `%USERPROFILE%` work properly with `bench_optimize`.
- **Unified Windows `System32` tool path resolution**: Promoted `sys_tool()` to `src/proc.rs` and updated all remaining bare `powershell`, `netsh`, `reg`, and `rundll32` calls across `engine.rs`, `system.rs`, and `ui/helpers.rs` so they never fail silently when `System32` is missing from `PATH`.
- **Fallback `--port` rewrite in `update_port()`**: When an imported script hardcodes `--port N` / `--port=N` on the launch line without a `PORT=` variable, `update_port()` now rewrites that non-comment CLI flag directly.

---

## [v1.0.75] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复 Linux 停止自动生成的 ComfyUI 脚本时重拉服务并卡死**：`stop_script()` 仅在脚本正文包含 `--stop` 处理逻辑时才调用 `bash <script> --stop`，并为 `render_comfy_script()` 的 Linux `.sh` 模板补齐 `--stop` 立即退出逻辑，彻底避免停机变成前台重拉并阻塞后台线程。
- **修复程序退出时遗留脚本托管的后台引擎进程**：`kill_all_owned_pids()` 对全部非 `tune:` 的已记录条目（含脚本与模型库直启）统一执行端口属主清理，解决 Strata 脚本在 `strata.cmd` 退出后关闭启动器仍残留后台 Python 服务与显存占用的问题。
- **加固跨平台停机与系统工具路径**：Linux `stop_script()` 保留 `kill_launch_pid()` 返回值避免误走全局 `pkill -f`，`llama-server` 端口正则补齐词边界防前缀误杀；Windows `stop_script()` 与 `physical_cores()` 统一改用 `sys_tool("powershell")`，ComfyUI 兜底匹配同时兼容根目录 `main.py`、`--port=N` 与严格端口词边界。
- **修复状态切换与缓存刷新缺陷**：「切换到此」将全部被停旧脚本 key 回传主线程移出 `self.launching`，消除残留「加载中…」假状态；Strata 自动安装写回路径后立即清空 `strata_slot` 与 `strata_engines` 缓存，使设置页与调参页即时识别新引擎。
- **修复模型详情与模型库交互边界**：模型详情页后台选文件 `PickedGgufForEdit` 绑定发起时的 `model_key`，防止选文件期间切换模型写错路径；模型库卡片「删除」按钮补齐 `!tune_busy && !action_busy` 门控并在删除当前选中模型时清理 `self.selected`。
- **修复 ComfyUI 参数解析与界面细节**：`ComfyParams::from_args()` 不再丢弃非 `-attention` 结尾的 `--use-*` 自定义参数；设置页 Strata 空态提示同时检查 `scanning_engines` 并为 `strata_engine_exe` 增加 5 秒缓存消除每帧同步扫盘；顶部提示条超时清空时同步重置 `message_err` 与 `message_seen`；优化浅色主题下运行栏、状态卡片与运行中列表行的文字对比度；将文件对话框、关于页致谢与环境报告标题接入 `i18n::t`，并修正 `D:\llama\current.txt` 双反斜杠显示。

### English

#### Fixed
- **Fixed Linux ComfyUI stop relaunching & hanging**: `stop_script()` on Linux now invokes `bash <script> --stop` only when the script actually handles `--stop`, and `render_comfy_script()` adds an early `--stop` exit guard to generated `.sh` scripts.
- **Fixed orphaned script-launched servers on app exit**: `kill_all_owned_pids()` now runs `kill_recorded_port_owner()` for all non-`tune:` tracked entries (both scripts and Model Library direct launches), preventing Strata Python servers from leaking VRAM/ports after `strata.cmd` exits.
- **Hardened cross-platform stop & system tool resolution**: Preserved the `kill_launch_pid()` result in Linux `stop_script()` to avoid unnecessary global `pkill -f` fallbacks and added strict port word boundaries for `llama-server`; routed Windows `stop_script()` and `physical_cores()` through `sys_tool("powershell")` and hardened Windows ComfyUI `main.py` / `--port` matching.
- **Fixed switch-state & Strata install cache staleness**: Propagated stopped script keys from "Switch to this" to clear `self.launching` and prevent stuck "Loading..." badges; cleared `strata_slot` and `strata_engines` caches immediately after Strata auto-install completes.
- **Fixed Model Detail picker crosstalk & Library delete guards**: Tagged `PickedGgufForEdit` with the originating `model_key` so switching models while the dialog is open cannot overwrite another model's path; gated Library card Delete on `!tune_busy && !action_busy` and cleared `self.selected` when deleting the active model.
- **Fixed ComfyUI arg preservation, light-theme contrast & i18n polish**: Preserved unknown `--use-*` flags not ending in `-attention` in `ComfyParams::from_args()`; checked `scanning_engines` for Strata empty state and cached `strata_engine_exe()` (5s TTL); reset `message_err` and `message_seen` on toast expiry; improved light-theme contrast across the runbar, status cards, and running sidebar rows; localized file dialogs, About credits, and environment report header; fixed double-backslash `D:\llama\current.txt` display.

---

## [v1.0.74] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **修复引擎下载启动失败后状态永久锁死**：`spawn_llama_update` 与 `spawn_strata_install` 在非 Windows 或启动 PowerShell 失败时立即调用 `clear_job()` 清理 `engine-job.json`，避免按钮与进度条长期卡在「运行中」。
- **消除 Strata 版本检测并发竞态并隐藏 GitHub Token 明文**：`do_check_latest` 改用 `strata_busy.swap(true, SeqCst)` 原子防重入；设置页 GitHub Token 输入框启用 `.password(true)` 掩码显示，避免屏幕共享或截图时泄露凭据。
- **加固 Strata 自动调参的互斥校验与进程生命周期**：启动 `strata tune auto` 前同时检查其他运行/加载中的脚本与模型库直启模型；记录调参子进程 PID 至 `launch_pids` 并在退出后清理，防止关闭启动器遗留孤儿占卡进程；`child.wait()` 后 `join` `stderr` 读取线程避免丢失末尾报错输出。
- **修复 Strata 脚本参数回写边界与 GGUF 溢出风险**：`insert_after_launch` 改用正则边界 `(^|\s)launch(\s|$)` 兼容行尾与 Tab 分隔；`GgufMeta::kv_bytes_per_token` 改用 `checked_add` / `checked_mul` 防止损坏 GGUF 头部超大数值触发整数溢出。
- **清理 `i18n` 重复键**：移除 `src/i18n.rs` 中 5 处不可达重复英文映射并补充新增提示译文。

#### 改进 (Changed)
- **GitHub Release 自动填充更新日志**：`build.yml` 的 `release` 任务新增检出仓库并从 `CHANGELOG.md` 自动提取对应版本章节写入 `release_notes.md`，通过 `body_path` 传入 GitHub Release，发布页不再空白。

### English

#### Fixed
- **Fixed permanent engine-updater lock on spawn failure**: `spawn_llama_update` and `spawn_strata_install` now call `clear_job()` whenever launching the background PowerShell installer fails (including on non-Windows), preventing `engine-job.json` from staying stuck in a running state.
- **Eliminated Strata version-check race & masked GitHub Token input**: Switched `do_check_latest` to atomic `strata_busy.swap(true, SeqCst)` and enabled `.password(true)` on the GitHub Token `TextEdit` in Settings.
- **Hardened Strata auto-tune exclusivity & child process lifecycle**: Checked all active scripts and Model Library models before starting `strata tune auto`, tracked the child PID in `launch_pids` so closing the app cleans up the GPU process tree, and joined the `stderr` reader thread after `child.wait()` so trailing errors are never truncated.
- **Fixed Strata script writeback boundary & GGUF overflow guard**: Updated `insert_after_launch` to match `(^|\s)launch(\s|$)` (handling EOL and tabs), and switched `GgufMeta::kv_bytes_per_token` to checked arithmetic (`checked_add` / `checked_mul`).
- **Removed duplicate i18n keys**: Cleaned up 5 unreachable duplicate entries in `src/i18n.rs` and added the English translation for the new tuning conflict notice.

#### Changed
- **Automatic Changelog in GitHub Releases**: Updated `.github/workflows/build.yml` so the `release` job checks out the repository, extracts the matching version section from `CHANGELOG.md` into `release_notes.md`, and publishes it via `body_path` instead of creating blank Release notes.

---

## [v1.0.73] - 2026-12-03

### 简体中文

#### 修复 (Fixed)
- **消除两处高风险 Panic 崩溃**：`port_cache` 改为 `Option<Instant>` 消除系统开机 60 秒内 `Instant` 减法下溢崩溃；模型库导入剥离 `.gguf` 后缀前增加 UTF-8 字符边界校验，修复导入非 `.gguf` 中文文件名时切片崩溃。
- **修复 llama.cpp 调参解析、可逆视觉开关与基准测试**：`TuneParams::from_content` 改为跳过注释并按 token 解析，兼容单行与多行脚本；`apply_tune` 切换 `vision` 改为注释/取消注释 `--mmproj` 行使其可逆；`bench_optimize` 优先使用设置页 / `current.txt` 解析的 `llama_dir` 并移除非 Windows 平台硬编码的 `HSA_OVERRIDE_GFX_VERSION=10.3.0`。
- **补齐模型库直启互斥停机与参数/路径修复**：`spawn_model_start` 启动模型库模型前先停同组运行/加载中的对话类脚本；`rewrite_port_text` 补齐正则边界校验防止前缀端口误改；`build_strata_direct_args` 改用 `parse_extra_args` 保留引号与空格参数；Windows 启动脚本按引擎类型设置 `cwd`，停机兜底限定脚本/引擎进程名防误杀编辑器；修复非局域网共享时误显空「局域网端口」提示。
- **修复局域网 ComfyUI、防火墙与监控/日志缺陷**：`render_comfy_script` 补齐 `--listen %LAN_HOST%`；「放行防火墙」将自定义对话/绘图端口纳入放行并在添加前先清理旧同名规则；`strata_snapshot` 改用实际覆盖端口并在 Key 失效时强制刷新重试；`clear_log` 同步清空备用日志；`http_get_auth` 增加 4 MiB 响应体上限；`--wrap` 取消事件清除 `state.task`；`port_owner` / `port_pid` 走 `sys_tool` 与精确列匹配。
- **加固引擎下载与界面体验**：引擎下载进度改用临时文件原子替换并在启动前立即写入初始运行态锁定按钮，Strata 安装包 sha256 校验失败自动删除损坏文件；左侧筛选栏按实际解析引擎正确归类模型库中的 Strata 模型；模型库 `find_mmproj` 增加 5 秒缓存避免每帧同步扫盘。

### English

#### Fixed
- **Eliminated two crash/panic bugs**: Switched `port_cache` timestamps to `Option<Instant>` to prevent `Instant` underflow panics within 60s of boot; added UTF-8 char boundary checks before slicing `.gguf` suffixes in `add_models_from_paths`.
- **Fixed llama.cpp tuning parser, reversible vision toggle & benchmark runner**: Rewrote `TuneParams::from_content` to skip comments and parse single-line/multi-line flags via tokens; made `vision` toggle in `apply_tune` reversible by commenting/uncommenting `--mmproj`; passed resolved `llama_dir` into `bench_optimize` and removed hardcoded `HSA_OVERRIDE_GFX_VERSION=10.3.0` on non-Windows.
- **Fixed Model Library launch exclusivity, port rewriting & process lifecycle**: Stopped active group-0 scripts before direct-launching a Model Library model; added regex boundary checks to `rewrite_port_text`; parsed quoted `extra` args via `parse_extra_args` in `build_strata_direct_args`; set Windows script `cwd` per `ScriptKind`, restricted Windows `stop_script` fallback to script/engine executables, and fixed empty LAN port notice when LAN override is off.
- **Fixed ComfyUI LAN binding, firewall rules, Strata monitoring & logging**: Added `--listen %LAN_HOST%` to `render_comfy_script`; included custom LAN chat/draw ports in firewall rules and removed duplicate rules before adding; retried `strata_snapshot` with refreshed API key on failure using actual override port; cleared active fallback log in `clear_log`; capped `http_get_auth` responses at 4 MiB; cleared `state.task` on `--wrap` cancel; hardened `port_owner` and `port_pid`.
- **Hardened engine updater & UI filtering/performance**: Made PowerShell progress updates atomic, wrote initial running state immediately to prevent concurrent download clicks, and deleted corrupt Strata installers on sha256 mismatch; routed Model Library Strata entries to the `strata` sidebar filter; cached `find_mmproj` lookups (5s TTL) in `library_tab`.

---

## [v1.0.72] - 2026-12-02

### 简体中文

#### 新增 (Added)
- **完整支持 Strata v0.2.22～v0.2.24 启动参数与加速开关**：同步适配模型库 Strata 直启与 Strata 脚本调参页，新增/扩展全部常用参数：
  - **KV 精度 (`--kv`)**：新增 `fp8`、`k8v8` 选项并支持「引擎默认」（留空时不强传 `--kv`，适配 Inkling-2-Mini N 卡默认 `fp8` 且拒绝 `int8`、Qwen 默认 `int8` 的差异）。
  - **并发槽数 (`--parallel`)**：扩展至最高 `64`（适配 Inkling-2-Mini 并发槽），支持留空由引擎自动决定。
  - **视觉编码器 (`--vision` / `@vision`)**：新增 `gpu` / `cpu` 强制设备选项。
  - **推测解码与分离引擎**：`--drafting` 新增 `dfly`（Hy4）并支持回退引擎默认；新增 `--draft`（`on`/`off`）、`--draft-vocab`（`cjk`/`en`/`cyrillic`/`fr`/`latin`/`arabic`）、`--mtp`（`on`/`off`）与 `--split-engine`（`auto`/`on`/`off`）。
  - **专家剪枝加速 (`--turbo` / `--turbo-max`)**：提供互斥单选开关（关闭 / `--turbo` / `--turbo-max`）。
  - **独立引擎开关与 KV 策略**：新增 `--fast-kernels`（R9700 快速核）、`--deterministic`（Qwen 确定性输出）、`--tune-allow-small`（调参放宽项）、`--set STRATA_INK_KV_PREALLOC=1`（NVIDIA 单槽 KV 预分配，兼容解析 `--kv-prealloc`）及 `--set kv-offload=<auto|on|off>`（兼容解析 `--kv-offload`）。

#### 改进 (Changed)
- **Strata 脚本参数解析与回写增强**：`StrataTuneParams` 与 `apply_strata_tune` 支持 `--flag val`、`--flag=val`、独立布尔开关及 `--set KEY=VAL` 的解析与无损回写；清空选项或关闭开关时自动移除旧参数且跳过注释行，严格词边界避免 `--turbo` 误删 `--turbo-max`。
- **界面与兼容优化**：Strata 脚本调参页支持垂直滚动，无 `--model` 的自定义 `--model-path` 脚本也可编辑启动参数（仅禁用 `strata tune auto` 按钮）；模型详情页保存常规字段时保留 Strata 专属参数；`models.json` 完全向后兼容旧配置；补齐全部 27 条新增英文翻译（526 条映射，0 缺失）。

### English

#### Added
- **Full support for Strata v0.2.22–v0.2.24 launch parameters & switches**: Added consistent support across both Model Library Strata direct launch and the Strata script tuning tab:
  - **KV precision (`--kv`)**: Added `fp8` and `k8v8` options plus "Engine default" (omits `--kv` when blank so Inkling-2-Mini uses its default `fp8` on NVIDIA while Qwen uses `int8`).
  - **Parallel slots (`--parallel`)**: Expanded up to `64` concurrent slots (for Inkling-2-Mini), with blank left to engine auto-selection.
  - **Vision encoder (`--vision` / `@vision`)**: Added explicit `gpu` and `cpu` device modes.
  - **Speculative decoding & split engine**: Added `dfly` (Hy4) and engine-default option to `--drafting`; added `--draft` (`on`/`off`), `--draft-vocab` (`cjk`/`en`/`cyrillic`/`fr`/`latin`/`arabic`), `--mtp` (`on`/`off`), and `--split-engine` (`auto`/`on`/`off`).
  - **Expert pruning acceleration (`--turbo` / `--turbo-max`)**: Added mutually exclusive acceleration selector (Off / `--turbo` / `--turbo-max`).
  - **Feature toggles & KV policies**: Added `--fast-kernels` (R9700 fast kernels), `--deterministic` (Qwen deterministic output), `--tune-allow-small`, `--set STRATA_INK_KV_PREALLOC=1` (NVIDIA single-slot KV preallocation, also parses `--kv-prealloc`), and `--set kv-offload=<auto|on|off>` (also parses `--kv-offload`).

#### Changed
- **Improved Strata script parsing & writeback**: `StrataTuneParams` and `apply_strata_tune` now parse and rewrite `--flag val`, `--flag=val`, standalone boolean flags, and `--set KEY=VAL` pairs without touching comment lines; clearing options or toggling off switches removes old flags cleanly with strict word boundaries (`--turbo` never clobbers `--turbo-max`).
- **UI & compatibility polish**: Added vertical scrolling to the Strata script tuning tab and allowed editing launch parameters even for custom `--model-path` scripts without `--model` (disabling only `strata tune auto` actions); preserved Strata-specific fields when saving general settings in Model Detail; kept `models.json` backwards-compatible; added all 27 new English translations (100% i18n coverage).

---

## [v1.0.71] - 2026-12-02

### 简体中文

#### 修复 (Fixed)
- **消除跨引擎同编号/同名冲突**：同组互斥停机、崩溃日志定位、详情页备注、ComfyUI/Strata 调参缓存与「切换到此」统一改为按 `script_key` / `PathBuf` 精确匹配，并在切换前同时清理 `loading` 脚本与运行中的直启模型。
- **全局「■ 一键停止」与精准端口匹配**：将底部运行状态与「一键停止」条提升至主面板全局显示（脚本、模型库、直启模型统一可用），停机时仅停止实际运行/加载中的条目；`port_proc` 在 Windows (`netstat`) 与 Linux (`ss`) 均改为按本地地址列精确比对端口，避免 `:80` 误匹配 `:8080`。
- **修复配置/表单状态覆写与校验**：重启时将 `engine_applied` 初始化为 `engine_job.done` 防止旧安装记录覆写手动路径；模型详情页端口编辑框改从 `m.port` 预填（避免写入临时局域网共享端口）、补齐 `edit_key` 字段、增加端口 `1~65535` 校验并在修改模型路径后自动重算 `arch` 与 `mmproj`。
- **完善 Strata 模型库直启**：后台启动 Strata 时若尚未探测则按需自动探测并回填缓存，补充 `"未知"` / `"Unknown"` 失败判定；无 `llama.cpp` 目录也可直启 Strata 模型，单模型导入识别为 Strata 时跳过 `llama-bench` 自动调优。
- **修复交叉编译与跨平台缺口**：`build.rs` 改用 `CARGO_CFG_TARGET_OS` 判定目标平台并上报 `winres` 告警；Linux 脚本启动日志落盘到 `s.log_path()`；非 Windows 实现 `SystemTime` 版 `now_stamp` / `cutoff_day`；`strata_api_key` / `strata_snapshot` 跨平台化并复用 `@api_key` 缓存；`resolve_output_dir` 改用 `Path::join`、`make_workflow_script` 为 `.sh` 使用 `\n` 并设 `0o755` 权限；Linux 温度改为动态遍历 `hwmon*`；`engine::appdata_dir` 非 Windows 遵循 `XDG_DATA_HOME` / `$HOME/.local/share` 并在非 Windows 上优雅拒绝 PowerShell 下载。
- **加固脚本与参数解析/写回边界**：`@name` / `@port` 统一按 key 边界解析避免误改 `@name_en`；`parse_port` 拒绝空值/0 并增加 `--port` 兜底；`strata_model_of` 严格界定 `--model` 边界（不误匹配 `--model-path`）并解引号；`fix_script_paths` 按 `script_path` 匹配并保留可执行文件名后缀；`apply_tune` / `apply_strata_tune` 跳过注释行、支持短参数别名并用 `regex::NoExpand` 防 `$` 展开；`inject_extra_args` 跳过注释、支持 `$STRATA` 并保留行尾续行符与重定向；`comfy_pure_args` 对含空格或特殊字符的节点目录自动加引号。
- **消除状态刷新滞后与调优结果串扰**：后台状态/进程探测完成后经 `probe_dirty` 触发下一帧立即 `refresh()`；`bench_results`、`strata_plan` 与 `strata_tune_out/done` 按 `script_key` 隔离并以布尔值判定成败（修复英文模式下失败判定失效）；`auto_tune_model` 单组合失败继续尝试其余组合，全未测出正速率时返回 `None`。
- **加固配置文件与系统工具健壮性**：损坏 JSON 回退默认前自动备份 `.corrupt`；`tasklist` 兜底转为 `PID|Name|` 格式；版本号比较改按数值元组排序（修复 `0.1.99 > 0.1.100`）；`git_head_short` 字符边界安全并兼容 `.git/packed-refs`；`lan_ips` 严格校验 `Ipv4Addr`；Windows `open_in_browser` 改用 `rundll32 url.dll,FileProtocolHandler` 防止 URL 含 `&`/`|` 被截断；`model_log_path` 过滤全部 Windows 非法文件名字符。

#### 改进 (Changed)
- **界面交互与浅色主题打磨**：`@api_key` 输入校验禁止空格与 shell 元字符；局域网对话/绘图端口改为缓冲输入与 `1~65535` 校验；调参页 `Color32::WHITE` 替换为 `ui.visuals().text_color()` 适配浅色主题；模型详情「打开网页」与「自动调优」按钮按运行/忙碌态禁用；运行日志自动滚底。
- **性能与代码整洁**：`usage_tab` 引入 `usage_view` + `usage_dirty` 避免每帧抢锁；`update_port`、`strata_preset_from_script` 与 `--mmproj` 正则改用 `OnceLock` 缓存；消除生产代码 `.unwrap()` 与全部 6 个 `dead_code` 编译警告并移除含旧个人路径的废弃函数；PowerShell 下载流改用 `try/finally` 释放句柄；补全 ComfyUI 调参页与 Strata 直启等 26 条英文翻译（499 条全覆盖，0 缺失）。

### English

#### Fixed
- **Eliminated cross-engine number/name collisions**: Switched group exclusivity, crash detection, script notes, ComfyUI/Strata tune caches, and "Switch to this" to match by `script_key` / `PathBuf`, stopping both `loading` scripts and active direct models before switching.
- **Global "■ Stop all" bar & exact port matching**: Moved the bottom runbar to `CentralPanel` so active scripts and direct-launched models can always be stopped from any view, stopping only actually running/loading items; updated `port_proc` on Windows (`netstat`) and Linux (`ss`) to match the exact local port column.
- **Fixed config/form overwrites & validation**: Initialized `engine_applied` from `engine_job.done` on startup to avoid overwriting manually changed paths; prefilled model detail port from `m.port` (instead of temporary LAN override), expanded `edit_key`, validated ports (`1..=65535`), and recomputed `arch` and `mmproj` when model path changes.
- **Improved Strata direct launch in Model Library**: Auto-probed Strata in the background if not yet cached, added `"未知"` / `"Unknown"` failure detection, allowed launching Strata models without `llama.cpp`, and skipped `llama-bench` auto-tuning for imported Strata models.
- **Fixed cross-compilation & cross-platform gaps**: Checked `CARGO_CFG_TARGET_OS` in `build.rs` with `cargo:warning` on `winres` failure; redirected Linux script stdout/stderr to `s.log_path()`; implemented `SystemTime`-based `now_stamp` / `cutoff_day` on non-Windows; made `strata_api_key` / `strata_snapshot` cross-platform and reused cached `@api_key`; used `Path::join` in `resolve_output_dir` and `\n` + `0o755` for `.sh` workflow scripts; scanned Linux `hwmon*` dynamically; used XDG paths in `engine::appdata_dir` and returned a clear error for Windows-only engine downloads on non-Windows.
- **Hardened script & parameter parsing/writing**: Enforced metadata key boundaries (`@name` vs `@name_en`), rejected empty/0 ports with `--port` fallback, fixed `--model` boundary and quote unwrapping in `strata_model_of`, matched `fix_script_paths` by `script_path` preserving executable suffixes, skipped comments and supported short flag aliases with `regex::NoExpand` in `apply_tune`, preserved trailing continuations/redirections and `$STRATA` in `inject_extra_args`, and quoted node directories containing spaces or metacharacters in `comfy_pure_args`.
- **Eliminated status lag & tune result crosstalk**: Added `probe_dirty` to trigger an immediate `refresh()` when background status/process probes finish; bound `bench_results`, `strata_plan`, and `strata_tune_out/done` to `script_key` with boolean status instead of Chinese substring matching; returned `None` from `auto_tune_model` when no positive speed is measured.
- **Hardened config backups & system helpers**: Backed up corrupt JSON files to `.corrupt.*` before falling back to defaults; normalized Windows `tasklist` fallback to `PID|Name|`; sorted version directories numerically (`0.1.100 > 0.1.99`); made `git_head_short` UTF-8 safe with `.git/packed-refs` fallback; strictly validated `Ipv4Addr` in `lan_ips`; switched Windows `open_in_browser` to `rundll32 url.dll,FileProtocolHandler`; sanitized all Windows-illegal filename characters in `model_log_path`.

#### Changed
- **UI polish & light theme support**: Validated `@api_key` against whitespace/shell metacharacters, buffered and validated LAN port inputs (`1..=65535`), replaced hardcoded `Color32::WHITE` with `ui.visuals().text_color()`, gated Model Detail Open Web / Auto-tune buttons by running/busy state, and enabled auto-scroll on live logs.
- **Performance & code cleanliness**: Added UI-local `usage_view` + `usage_dirty` in `usage_tab` to avoid per-frame mutex locks; cached regexes in `OnceLock`; removed production `.unwrap()` calls, all 6 `dead_code` compiler warnings, and obsolete `combo()`; wrapped PowerShell download cleanup in `try/finally`; added 26 missing English translations (100% i18n coverage).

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
