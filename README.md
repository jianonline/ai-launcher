<p align="center">
  <img src="assets/saya.png" width="300" alt="Saya">
</p>

<div align="right">

**English** · [简体中文](README.zh-CN.md)

</div>

# Model Launcher

A GUI launcher for local LLMs and image models, written in Rust + egui and compiled to a **single self-contained binary** — no Python runtime required.

**Cross-platform**: one codebase runs on **Windows** (NVIDIA CUDA / AMD HIP / Vulkan / CPU, `.bat` scripts), **Linux** (AMD ROCm / NVIDIA CUDA / CPU, `.sh` scripts), and **macOS** (Apple Silicon arm64 / Metal, `.sh` scripts).

## Portable by design: data lives next to the binary

Copy the whole folder to a USB stick or another machine and it just works:

- **`scripts/` next to the executable is the data directory** — nothing is written into system folders
- `models.json` (model library) and `config.json` (engine paths) also sit next to the executable
- On first run on Windows, if `scripts/` is missing it is created and any legacy `%LOCALAPPDATA%\ai-launcher` data is **copied** over (nothing is deleted; a `.migrated-from-appdata` marker prevents repeats)
- Only when the executable's directory is not writable (e.g. installed under `Program Files` or `/Applications`) does it fall back to the user's app-data directory (`%LOCALAPPDATA%\ai-launcher\scripts` on Windows, `~/.local/share/ai-launcher/scripts` on Linux, `~/Library/Application Support/ai-launcher/scripts` on macOS)
- Set `AI_SCRIPTS_DIR` to force a custom location

## Layout

```
ai-launcher/
├── ai-launcher(.exe)      ← the launcher itself
├── scripts/               ← data directory: launch scripts
│   ├── llama-path.bat     ← single source on Windows: LLAMA_DIR (rewritten from Settings)
│   ├── strata-path.bat    ← single source on Windows: STRATA_ROOT / STRATA
│   ├── comfy-path.bat     ← single source on Windows: WORK_DIR
│   ├── sd-path.bat        ← single source on Windows: SD_DIR
│   ├── llama/             ← llama.cpp scripts
│   ├── strata/            ← Strata scripts
│   ├── comfyui/           ← ComfyUI scripts
│   ├── sd/                ← sd.cpp / Diffusers scripts
│   └── .lan/              ← temporary copies generated for LAN sharing / extra args — do not edit
├── lang/                  ← external language packs (Simplified Chinese built-in; ships en.json, extensible)
├── models.json            ← model library (generated at runtime, not committed)
├── config.json            ← engine paths, language, theme, router & update settings (runtime, not committed)
├── src/
│   ├── main.rs            entry point, App state, and background probes
│   ├── ui/                UI submodules (panels / tune / logs / settings / library / helpers)
│   ├── script/            script & engine logic (mod / launch / process / metrics / comfy / companions / tune / tests)
│   ├── router.rs          OpenAI-compatible multi-model router (on-demand switching, presets & idle unload)
│   ├── router_anthropic.rs Anthropic Messages API adapter & streaming SSE translator
│   ├── chat_store.rs      built-in multi-session chat history & Markdown export
│   ├── model_hub.rs       HuggingFace / ModelScope model search, shard expansion & resumable downloads
│   ├── i18n/              external language pack loader (built-in zh + lang/*.json) & locale detection
│   ├── model_store.rs     model library, per-engine param isolation & GGUF/Strata metadata
│   ├── engine.rs          engine update and installer
│   ├── update.rs          in-app self-updater (GitHub Releases + SHA-256 verification + rollback)
│   ├── wrap.rs            built-in --wrap log speed wrapper
│   ├── system/            cross-platform system status, GPU/Metal/unified RAM, Strata & process probing
│   ├── tray.rs            system tray integration
│   ├── config.rs          engine path, network & UI config
│   ├── theme.rs           colors, rounding, galley cache & custom-drawn widgets
│   └── proc.rs            hidden child-process consoles & System32 tool lookup
├── Cargo.toml
└── .github/workflows/build.yml
```

## Usage

Put `ai-launcher` (`ai-launcher.exe` on Windows) and your scripts in the same folder (scripts go into `scripts/`) and launch it. Or drop any `.gguf` / `.strata` model file (or folder) straight onto the window to start without writing a script.

## Features

- **Two groups on the left**: **Scripts** and **Models**. Double-click an entry to rename it in place; the detail page has a free-form note and one-click script category switching (`llama` / `strata` / `comfyui` / `sd`)
- **Detail page**: live status cards (status / port / VRAM or Unified RAM / temperature / GPU) plus metric tiles (prefill, decode speed, draft acceptance, KV cache — shows `-/-` when idle)
- **Group exclusivity**: `llama` and `strata` never run together; `ComfyUI` and `SD` never run together. The two groups are independent, and a global bottom runbar offers one-click **Stop all**
- **Direct model launch & global drag-and-drop**: drop `.gguf` or `.strata` files (or a whole folder — `mmproj` projectors and secondary split-GGUF shards are filtered automatically) anywhere onto the window → auto-tune parameters → one-click start, **no script needed**
- **Multi-model unified router (OpenAI & Anthropic compatible)**: listens on port `8000` by default, supporting `/v1/chat/completions`, `/v1/models`, and `/v1/messages` (streaming & non-streaming Anthropic Messages translation). Automatically switches and starts the requested local model, with `@preset` suffixes, optional Bearer auth, and idle auto-unload
- **Built-in Chat & Model Hub**: multi-session chat UI (thinking toggle/effort controls, multimodal image input, and Markdown export) plus integrated HuggingFace / ModelScope model search, multi-shard GGUF/Strata resolution, and resumable downloads
- **Modern `llama.cpp` (`llama-server`) parameter support**: full interactive tuning for both Model Library and scripts — `ctx`, `ngl`, `fa` (`auto`/`on`/`off`), `threads`, `batch`, `ubatch`, `parallel`, KV quantization (`f16`/`bf16`/`q8_0`/`q5_0`/`q4_0`), `--n-cpu-moe`, `--fit` / `--fit-target` / `--fit-ctx`, `--kv-unified`, `--cache-ram`, `--cache-reuse`, `--cache-disk`, `--cache-idle-slots`, `--context-shift`, speculative decoding (`--draft-max`), reasoning controls (`--reasoning`, `--reasoning-format`, `--reasoning-budget`, `--reasoning-effort`), `--split-mode`, `--main-gpu`, `--api-key`, boolean flags (`--jinja`, `--no-mmap`, `--mlock`, `--no-warmup`), plus an "Extra args" box
- **Modern `Strata` (`strata launch` / `strata-*.json`) parameter support**: up to date with Strata 0.2.34+ (Qwen4 runs uniformly on the main `strata` engine; retired `strata-q4-lite` / `STRATA_QWEN4_ON_MAIN` / `--vram-reserve` flags are cleaned automatically), covering context, KV precision (`int8`/`fp8`/`k8v8`), parallel slots (up to 64), `--vision` (`auto`/`on`/`off`/`gpu`/`cpu`), `--gpu` multi-GPU device list, `--kv-resident`, `--idle-unload`, `lazy_load`, `--kv-offload`, `--kv-prealloc`, `STRATA_RAM_KEEP_GIB`, `--turbo` / `--turbo-max`, `--fast-kernels`, `--deterministic`, `--draft` / `--drafting` / `--spec` / `--spec-min-p` / `--mtp` / `dflash2` (`.df2p`), thinking controls (`--thinking` / `--effort`), `--api-key` / `--no-api-key`, live `strata monitor` metrics, and a **Copy API token** button
- **Logs & Usage tabs**: tail-only log reading (last 64 KB) keeps huge logs fast; **Usage tab** reads `/metrics` (or `/metrics/prometheus` for Strata with Bearer auth) to track prompt / output / cache-hit tokens and draft acceptance
- **In-app self-update**: silent startup check against GitHub Releases (respects configured proxy & optional GitHub token), SHA-256 + executable header verification, and one-click download & restart with automatic rollback on Windows, Linux, and macOS
- **Log retention**: logs older than N days (default 3) are pruned at startup; **Settings → General** provides inline retention-day validation and a one-click "Clear logs" button
- **Dedicated Engines page & structured Settings**: top-level **Engines** tab manages `llama.cpp`, `sd.cpp`, `ComfyUI`, and `Strata` directories, auto version detection/updates, and ComfyUI clean mode; **Settings** is split into **Network** (unified router, LAN sharing, inline API Key / Token & proxy validation), **General** (startup, log retention, external language packs, and light / dark / follow-system themes), and **About** (environment check & self-update), with native file/folder dialogs on Windows, Linux (`zenity` / `kdialog`), and macOS (`osascript`)

## Languages and theme

- **Built-in Simplified Chinese + extensible external language packs**: Simplified Chinese is built in, and additional languages load on demand from `lang/<code>.json` (ships with `lang/en.json` for English; drop in additional JSON packs to add languages, with missing keys falling back to Simplified Chinese)
- **Host locale auto-detection** at startup:
  - Windows: `GetUserDefaultUILanguage`
  - macOS: `LC_ALL` / `LC_MESSAGES` / `LANG` with `defaults read -g AppleLanguages` fallback
  - Linux: `LC_ALL` / `LC_MESSAGES` / `LANG`
- **CJK / JP / KR font fallback**: automatically loads platform CJK, Japanese, and Korean fonts so non-ASCII language packs render cleanly without tofu boxes
- Switch language or theme (**System / Light / Dark**) manually in **Settings → General** (Interface section); choices are stored in `config.json` as `lang` (e.g. `zh`, `en`) and `theme`

## macOS support

- A prebuilt `.app` bundle for **Apple Silicon (`ai-launcher-macos-arm64.zip`)** is published on GitHub Releases (macOS supports Apple Silicon arm64 only) — unzip to get **`AI Launcher.app`** (with icon, `Info.plist`, and ad-hoc signature), drag to `/Applications` if desired, and double-click to launch; data/scripts are stored in `~/Library/Application Support/ai-launcher/` (or a sibling `scripts/` folder if placed next to `AI Launcher.app`)
- Native macOS integrations:
  - **System status**: probes Unified Memory usage via `vm_stat` + `sysctl hw.memsize`, physical CPU cores via `sysctl hw.physicalcpu`, and Metal GPU info via `system_profiler SPDisplaysDataType`
  - **Auto-tune**: uses 75% of Unified Memory as the Metal VRAM budget and exact physical core count for `threads`
  - **Dialogs & shell**: native Finder dialogs via `osascript` (without UTI filtering so `.gguf` / `.strata` files are always selectable), `open` for folders/URLs, `lsof` for port inspection, `ifconfig` for LAN IP detection, `ps -axo pid=,ucomm=,args=` for process enumeration, and `defaults read -g AppleInterfaceStyle` for dark mode
  - **Engine discovery**: auto-detects `llama-server` and `strata` from Homebrew (`/opt/homebrew/bin`, `/usr/local/bin`) and `~/Library/Application Support/Strata`
- First launch on macOS: since release bundles are ad-hoc signed (not Apple-notarized), if Gatekeeper blocks opening `AI Launcher.app`, run `xattr -dr com.apple.quarantine "AI Launcher.app"` once (or allow it in **System Settings → Privacy & Security → Open Anyway**).

## Building

Requires [Rust](https://rustup.rs) 1.89+.

### Windows (native MSVC)

Requires Visual Studio Build Tools (C++ workload + Windows SDK). Cargo locates MSVC automatically:

```bash
cargo build --release
# output: target/release/ai-launcher.exe
```

### Linux

```bash
cargo build --release
# output: target/release/ai-launcher
```

### macOS (Apple Silicon / arm64)

```bash
# Native Apple Silicon (arm64) build
cargo build --release
# output: target/release/ai-launcher
```

### Cross-compiling the Windows build on Linux

```bash
rustup target add x86_64-pc-windows-gnu
sudo pacman -S mingw-w64-gcc   # Arch; use the equivalent mingw package elsewhere
cargo build --release --target x86_64-pc-windows-gnu
```

> Note: the mingw build works, but Windows-specific paths (version probing, folder dialogs) are best verified with an MSVC build.

## Script conventions

- Windows `.bat` convention: `set "LLAMA_DIR=..."`, `set "MODEL=..."`, `set "PORT=..."`. Metadata headers are optional — the number and name are derived from the filename and the port falls back to parsing `set "PORT="` or `--port`
- Metadata headers: `@num` / `@name` / `@kind` / `@port` / `@note` / `@workflow` / `@comfy_args` / `@vision` / `@api_key`
- `@kind` values: `llama`, `strata`, `comfyui` (alias `sd`), `diffusers`; anything else falls back to content detection / subdirectory / `llama`
- Windows `.bat` files **must use CRLF** line endings; LF makes cmd split lines mid-token
- Logs live in `$HOME/ai-launcher/<name>.log` (`%LOCALAPPDATA%\ai-launcher\<name>.log` on Windows); Saya image-group logs live under the `saya-launcher/` subdirectory

### What can be imported

- **File types**: `.bat` on Windows, `.sh` on Linux and macOS; the extension picks the shell
- **Where**: `scripts/` root or the `scripts/llama/`, `scripts/strata/`, `scripts/comfyui/`, `scripts/sd/` subdirectories. `@kind` takes precedence over subdirectory name
- **Number**: the **first two digits** of the filename (`41-chat-xxx.bat` → `41`), 0 if there are none; `@num` overrides it
- **Name**: `@name`, else the filename minus the numeric prefix
- **Port**: `@port`, else `set "PORT=..."` or `--port` from the script; with LAN sharing on it is **always overridden** (default: llama `8090`, Strata `8190`, image `8091` — all configurable in Settings)
- **Model files**: any line containing a `.gguf` or `.strata` path is collected into the detail page's "Model files" list

### Metadata headers

Written at the top of the file — `rem @...` in `.bat` (`REM ` and `::` accepted too), `# @...` in `.sh`. All optional:

| Key | Purpose | Example |
|---|---|---|
| `@num` | Override the number | `rem @num 41` |
| `@name` | Display name | `rem @name chat-Qwen35-9B-Defiant` |
| `@kind` | Group and engine | `rem @kind llama` / `strata` / `comfyui` / `diffusers` |
| `@port` | Port | `rem @port 8292` |
| `@note` | Note | `rem @note local test entry` |
| `@workflow` | Open this ComfyUI workflow on start | `rem @workflow 17-txt2img.json` |
| `@comfy_args` | Extra ComfyUI / SD flags | `rem @comfy_args --lowvram --fp16-vae` |
| `@vision` | Strata vision: `auto` / `on` / `off` / `gpu` / `cpu` | `rem @vision off` |
| `@api_key` | Fixed Strata API key (empty = random per start) | `rem @api_key sk-strata-...` |

### What the launcher writes back

UI edits are saved into the script itself (via atomic write), so your own comments and commands survive — only the relevant line changes:

| You do this | Written into the script |
|---|---|
| Rename (double-click or detail page) | `@name` |
| Edit the note | `@note` |
| Change category | `@kind` + move to matching subdirectory |
| Renumber | `@num` |
| Save the ComfyUI / SD tuning page | `@comfy_args` (appended to the `main.py` line at launch) |
| "Create launcher" for a workflow | a copy of the script plus `@workflow` |
| Toggle Strata vision / API key | `@vision` / `@api_key` |
| "Save and apply" on the llama tuning page | **rewrites/inserts flags directly on the `llama-server` launch line**, no metadata |
| Save imported Strata `run-*.bat` tuning | updates `user_args` in the referenced `strata-*.json` run config |

### Where extra arguments live

| Target | Stored in | Takes effect |
|---|---|---|
| llama script | the `llama-server` command line inside the `.bat` / `.sh` | next start |
| ComfyUI / SD script | `rem @comfy_args ...` / `# @comfy_args ...` | appended to `main.py` on the `.lan/` launch copy; original untouched |
| Library model | `params.extra` in `models.json` | spliced into the generated launch command (respects single & double quotes) |

### Single source of truth for paths: `scripts\*-path.bat` (Windows)

Scripts can reference engine directories centrally:

```bat
call "%~dp0..\llama-path.bat"
```

| File | Provides | Maintained by |
|---|---|---|
| `llama-path.bat` | `LLAMA_DIR` | the program (rewritten on start & launch from Settings) |
| `comfy-path.bat` | `WORK_DIR` | the program |
| `sd-path.bat` | `SD_DIR` | the program |
| `strata-path.bat` | `STRATA_ROOT`, `STRATA` | the program (rewritten when a Strata directory is set in Settings; untouched if empty) |

## LAN sharing

Tick "LAN sharing" in Settings and services bind `0.0.0.0` instead of `127.0.0.1`, so other devices on your network can connect directly.

- **Separate ports**: while sharing, default ports are llama `8090`, Strata `8190` (isolated from llama to prevent browser Service Worker cache collisions), and image `8091` (all configurable with live conflict checks), keeping local 8092 / 8192 / 8292 free
- **Firewall**: on Windows, click "Allow through firewall" once to add an inbound rule for 8090-8299 (private/domain profiles); on macOS, allow incoming connections in System Settings → Network → Firewall
- **Ready-to-copy addresses**: Settings and Detail views display `http://<local IP>:<port>`; click to copy
- **Port conflicts**: every start checks the target port live first and refuses with the owning process name and PID

## Tuned-value markers

After auto-tuning, each of the six core launch parameters gets a small marker on the detail page:

| State | Shown |
|---|---|
| Value equals the tuned value | grey "tuned" |
| Manually edited | amber "tuned 8192" (shows the original tuned value for comparison) |
| Never tuned | nothing |

Tuned values live in `models.json` under `tuned`, separate from the active `params`, so hand-tuning or re-auto-tuning never destroys your advanced flags.

Auto-tune reads the GGUF header (`general.architecture` determines the key prefix) to estimate KV cache per token, derives `ctx` from free VRAM (or 75% of Unified Memory on macOS), sets `threads` to the physical core count, and benchmarks `ngl` / `fa` for the optimum.

## Clean ComfyUI mode

Plugins that take over the web UI (FreeVideo and friends) install an aiohttp middleware plus a frontend extension. **Engines** → "ComfyUI UI → Clean mode" (on by default) excludes only UI-hijacking plugins via `--disable-all-custom-nodes --whitelist-custom-nodes ...` while keeping ComfyUI-Manager, kjnodes, WanVideo, and other nodes active.

> If an old browser tab still shows the hijacked page, press `Ctrl+Shift+R` (`Cmd+Shift+R` on macOS) once to clear its Service Worker cache.

## ComfyUI parameters

ComfyUI / SD have a dedicated tuning tab matching `main.py --help`: VRAM mode, `--reserve-vram`, Attention backend, RAM cache & `--cache-lru`, UNet / VAE / Text Encoder precision, `--preview-method`, `--cuda-malloc`, toggles (`--fast`, `--disable-smart-memory`, `--async-offload`, `--disable-auto-launch`, `--disable-metadata`, `--supports-fp8-compute`, `--mmap-torch-files`), and verbatim extra args. The bottom **Workflow** section scans `ComfyUI/user/default/workflows/*.json` and can clone the script into a dedicated `@workflow` launcher entry.

## Local environment check

"Check environment" in **Settings → About** runs on a background thread and reports what matters for local inference:

| Platform | Items checked |
|---|---|
| Windows | GPU model / VRAM / driver, CUDA (driver UMD + optional `nvcc` Toolkit), AMD HIP / ROCm, auto-detected `llama.cpp` backend |
| Linux | GPU model / VRAM / driver, CUDA, AMD HIP / ROCm |
| macOS | CPU model & physical core count, Unified Memory total, Metal GPU & core count (`system_profiler SPDisplaysDataType`) |

✅ OK / ⚠ problem / · informational. "Copy report" puts the result on the clipboard.

## Engine selection

When you import a `.gguf` or `.strata` model, the launcher picks the engine automatically:

| Input / Architecture | Engine |
| --- | --- |
| `.strata` file | Strata |
| `qwen4exp` / `qwen35moe` / installed Strata shape archs (e.g. `inkling2`) | Strata |
| anything else (`qwen35` / `qwen2` / `gemma4` / `hy_v3` / …) | llama.cpp |
| unreadable | llama.cpp (conservative) |

The **Engine** row on the detail page lets you pin `llama.cpp` or `Strata` manually; your choice wins.

## Environment variables

| Variable | Purpose |
|---|---|
| `AI_SCRIPTS_DIR` | Force the data directory |
| `AI_LAUNCHER_DEBUG=1` | Enable slow-frame logging; UI work over 8 ms is appended to `slow.log` |
| `AI_LAUNCHER_TRACE=1` | Enable launch-pipeline diagnostic trace logging when troubleshooting startup issues |
| `AI_LAUNCHER_VSYNC=0` | Disable vertical sync (on by default) |

## Credits

- **Author** — Hitomi Saya ([jianonline](https://github.com/jianonline))
- **Project** — <https://github.com/jianonline/ai-launcher>
- **Assistance** — interface design, cross-platform support and most of the implementation were done together with the AI assistant **Saya**.

Built with Rust and [eframe / egui 0.29](https://github.com/emilk/egui). Licensed under MIT.
