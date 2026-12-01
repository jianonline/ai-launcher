<p align="center">
  <img src="assets/saya.png" width="300" alt="Saya">
</p>

<div align="right">

**English** · [简体中文](README.zh-CN.md)

</div>

# Model Launcher

A GUI launcher for local LLMs and image models, written in Rust + egui and compiled to a **single self-contained binary** — no Python runtime required.

**Cross-platform**: one codebase runs `.sh` scripts on Linux (AMD ROCm) and `.bat` scripts on Windows (NVIDIA CUDA).

## Portable by design: data lives next to the binary

Copy the whole folder to a USB stick or another machine and it just works:

- **`scripts/` next to the executable is the data directory** — nothing is written into system folders
- `models.json` (model library) and `config.json` (engine paths) also sit next to the executable
- On first run, if `scripts/` is missing it is created and any legacy `%LOCALAPPDATA%\ai-launcher` data is **copied** over (nothing is deleted; a `.migrated-from-appdata` marker prevents repeats)
- Only when the executable's directory is not writable (e.g. installed under `Program Files`) does it fall back to `%LOCALAPPDATA%\ai-launcher\scripts`
- Set `AI_SCRIPTS_DIR` to force a location

## Layout

```
ai-launcher/
├── ai-launcher.exe        ← the launcher itself
├── scripts/               ← data directory: launch scripts
│   ├── llama-path.bat     ← single source: LLAMA_DIR (rewritten from Settings)
│   ├── strata-path.bat    ← single source: STRATA_ROOT / STRATA (rewritten when a dir is set)
│   ├── comfy-path.bat     ← single source: WORK_DIR (rewritten automatically)
│   ├── sd-path.bat        ← single source: SD_DIR (rewritten automatically)
│   ├── llama/             ← llama.cpp scripts (call ..\llama-path.bat)
│   ├── strata/            ← Strata scripts (call ..\strata-path.bat)
│   ├── comfyui/           ← ComfyUI scripts (call ..\comfy-path.bat)
│   ├── sd/                ← sd.cpp scripts
│   └── .lan/              ← copies generated when LAN sharing is on — do not edit
├── models.json            ← model library (generated at runtime, not committed)
├── config.json            ← llama / sd / ComfyUI / Strata paths (runtime, not committed)
├── src/
│   ├── main.rs            entry point, App state, and background probes
│   ├── ui/                UI submodules (panels / tune / logs / settings / library / helpers)
│   ├── script/            script & engine logic (mod / launch / process / metrics / comfy / tune / tests)
│   ├── model_store.rs     model library
│   ├── engine.rs          engine update and installer
│   ├── wrap.rs            built-in --wrap log speed wrapper
│   ├── system.rs          system status and version probing (nvidia-smi / sysfs / COM)
│   ├── config.rs          engine path config
│   ├── i18n.rs            zh/en strings and locale detection
│   ├── theme.rs           colors, rounding, custom-drawn widgets
│   └── proc.rs            hidden child-process consoles (CREATE_NO_WINDOW)
├── Cargo.toml
└── .github/workflows/build.yml
```

## Usage

Put `ai-launcher.exe` and your `.bat` scripts in the same folder (scripts go into `scripts/`) and double-click. Same on Linux with `.sh` scripts and the binary.

## Features

- Two groups on the left: **Scripts** and **Models**. Double-click an entry to rename it in place; the detail page has a free-form note
- Detail page: status cards (status / port / VRAM / temperature / GPU) plus metric tiles (prefill, decode speed, draft acceptance, KV cache — shows `-/-` when idle)
- **Group exclusivity**: `llama` and `strata` never run together; `ComfyUI` and `SD` never run together. The two groups are independent
- **Direct model launch**: pick a `.gguf` → auto-tune parameters → save → one-click start, **no script needed**; the entry appears on the left automatically
- Port, model path, note and six launch parameters (ctx, ngl, fa, threads, batch, parallel) are all editable, plus an "Extra args" box for any additional llama-server flag
- Tuning page, log and speed page (only the last 64 KB of a log is read, so huge logs stay fast)
- **Usage tab**: prompt / output / cache-hit token totals and draft acceptance for the running model, read from `llama-server`'s `/metrics` (enabled automatically for launcher-started models)
- Import / delete scripts
- Settings: directories for `llama.cpp`, `sd.cpp`, `ComfyUI`, `Strata` with **automatic version detection**; the folder dialog accepts a pasted path in its address bar
- Default ports: `llama` → `8092`, `strata` → `8192`, `ComfyUI` / `SD` → `8292`
- **Strata runtime metrics**: prefill / decode speed and context occupancy come from `strata monitor` (shows `-` when idle); a "Copy API token" button fetches the real key even when the log masks it
- **Strata vision switch** (auto / on / off) and a fixed **API key** field on the tuning page — both written into the script as `@vision` / `@api_key`
- **Log retention**: logs older than N days (default 3) are pruned at startup; Settings has a "Clear logs" button
- UI: **automatic zh/en switching based on the host locale** (also switchable manually), and **light / dark / follow-system** themes

## Language and theme

- The language is chosen at startup from the host UI locale (Windows reads `GetUserDefaultUILanguage`, Linux reads `LANG` / `LC_ALL`): Chinese locales get Chinese, everything else English
- The "Interface" section in Settings switches "中文 / English" and "System / Light / Dark" manually; both choices are stored in `config.json` as `lang` and `theme`
- Dark mode is a hand-tuned palette, not an inversion; leaving `theme` empty follows the system

## Building

### Windows (native MSVC)

Requires [Rust](https://rustup.rs) and Visual Studio Build Tools (C++ workload + Windows SDK). Cargo locates MSVC automatically:

```bash
cargo build --release
# output: target/release/ai-launcher.exe
```

### Linux

```bash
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

- Windows `.bat` convention: `set "LLAMA_DIR=..."`, `set "MODEL=..."`, `set "PORT=..."`. Metadata headers are optional — the number and name are derived from the filename and the port falls back to parsing `set "PORT="`
- Metadata headers: `@num` / `@name` / `@kind` / `@port` / `@note` / `@workflow` / `@comfy_args` — the full tables for "what you can import" and "what the launcher writes back" are below
- `@kind` values: `llama`, `strata`, `sd` (alias `comfyui`), `diffusers`; anything else is treated as `llama`
- Windows `.bat` files **must use CRLF** line endings; LF makes cmd split lines mid-token
- Logs live in `$HOME/.cache/ai-launcher/<name>.log` (`%LOCALAPPDATA%` on Windows); models launched from the library log to `$HOME/ai-launcher/saya-launcher/`

### What can be imported

- **File types**: `.bat` on Windows, `.sh` on Linux; the extension picks the shell
- **Where**: `scripts/` root or the `scripts/llama/`, `scripts/strata/`, `scripts/comfyui/`, `scripts/sd/` subdirectories. The subdirectory name does **not** decide the group — only `@kind` does
- **How**: "Import script" in the detail page is a single-file picker that copies the file into `scripts/` and **does not check for number collisions**. Import in batches only after assigning numbers yourself, or two scripts fighting over one number will show up as one entry
- **Number**: the **first two digits** of the filename (`41-chat-xxx.bat` → `41`), 0 if there are none; `@num` overrides it
- **Name**: `@name`, else the filename minus the numeric prefix
- **Port**: `@port`, else `set "PORT=..."` from the script; with LAN sharing on it is **always overridden** (chat 8090, image 8091)
- **Model files**: any line containing a `.gguf` path is collected into the detail page's "Model files" list

### Metadata headers

Written at the top of the file — `rem @...` in `.bat` (`REM ` and `::` accepted too), `# @...` in `.sh`. All optional:

| Key | Purpose | Example |
|---|---|---|
| `@num` | Override the number | `rem @num 41` |
| `@name` | Display name | `rem @name chat-Qwen35-9B-Defiant` |
| `@kind` | Group and engine | `rem @kind llama` / `strata` / `comfyui` / `sd` |
| `@port` | Port | `rem @port 8292` |
| `@note` | Note | `rem @note local test entry` |
| `@workflow` | Open this ComfyUI workflow on start | `rem @workflow 17-txt2img.json` |
| `@comfy_args` | Extra ComfyUI / SD flags | `rem @comfy_args --lowvram --fp16-vae` |
| `@vision` | Strata vision: `auto` / `on` / `off` | `rem @vision off` |
| `@api_key` | Fixed Strata API key (empty = random per start) | `rem @api_key sk-strata-...` |

### What the launcher writes back

UI edits are saved into the script itself, so your own comments and commands survive — only the relevant line changes:

| You do this | Written into the script |
|---|---|
| Rename (double-click or detail page) | `@name` |
| Edit the note | `@note` |
| Renumber | `@num` |
| Save the ComfyUI / SD tuning page | `@comfy_args` (appended to the `main.py` line) |
| "Create launcher" for a workflow | a copy of the script plus `@workflow` |
| Toggle Strata vision off/on | `@vision` |
| Fill the fixed Strata API key | `@api_key` |
| "Save and apply" on the llama tuning page | **rewrites `-c` / `-ngl` / `-fa` / `-t` / `-b` / `-np` on the launch line**, no metadata |

### Where extra arguments live

Three different places — do not look in the wrong one:

| Target | Stored in | Takes effect |
|---|---|---|
| llama script | the `llama-server` command line inside the `.bat` | next start |
| ComfyUI / SD script | `rem @comfy_args ...` in the script | appended to the `main.py` line at launch; the original is never modified — the copy under `scripts/.lan/` runs |
| Library model | `params.extra` in `models.json` | spliced into the generated launch command |

### Single source of truth for paths: `scripts\*-path.bat`

Scripts used to hardcode `set "LLAMA_DIR=D:\llama\llama-b12833-..."`, so upgrading llama.cpp meant editing dozens of files. Now they just do:

```bat
call "%~dp0..\llama-path.bat"
```

The program maintains these path files under `scripts\` — **change one line and every script follows**:

| File | Provides | Maintained by |
|---|---|---|
| `llama-path.bat` | `LLAMA_DIR` | the program (rewritten on every start from the configured path) |
| `comfy-path.bat` | `WORK_DIR` | the program |
| `sd-path.bat` | `SD_DIR` | the program |
| `strata-path.bat` | `STRATA_ROOT`, `STRATA` | the program (rewritten as soon as you pick a Strata directory in Settings; left alone if that field is empty) |

- The program refreshes these files **before every script launch** and **at program start**, so changing a path in Settings needs no manual sync
- **Strata works the same way**: pick its install directory under Settings → engine paths and save, and `strata-path.bat` is immediately rewritten with the standard `STRATA_ROOT` + `STRATA` lines; clear the field and the program stops touching it, leaving your hand-written version
- In a script, `call` the path file and then use `%LLAMA_DIR%\llama-server.exe` — do not `set` it yourself
- A wrong path fails loudly with "The system cannot find the path specified" instead of silently using an old build

## LAN sharing

Tick "LAN sharing" in Settings and services stop listening on 127.0.0.1 only — they bind `0.0.0.0`, so other devices on your network can connect directly.

- **Separate ports**: while sharing, chat engines use 8090 and image engines use 8091 (configurable), so local 8092 / 8192 / 8292 stay free. The UI shows the shared port
- **Allow it through the firewall**: click "Allow through firewall" once to add an inbound rule for 8090-8299, otherwise other machines cannot connect (private/domain profiles only)
- **Addresses are ready to use**: Settings and the script detail page show `http://<local IP>:<port>`; click to copy. Multiple NICs are listed (ignore Docker's 172.x)
- **Port conflicts**: every start checks the target port first and refuses with "port X is already in use (held by python.exe PID 1234)"

## Tuned-value markers

After auto-tuning, each of the six launch parameters gets a small marker on the detail page:

| State | Shown |
|---|---|
| Value equals the tuned value | grey "tuned" |
| Manually edited | amber "tuned 8192" (shows the original tuned value for comparison) |
| Never tuned | nothing |

Tuned values live in `models.json` under `tuned`, separate from the active `params`, so hand-tuning never destroys the baseline — only re-running auto-tune refreshes it.

Auto-tune reads the GGUF header (`general.architecture` determines the key prefix, e.g. `qwen35.*` for Qwen3.5) to estimate KV cache per token, derives ctx from currently free VRAM (3 GB reserved for the CUDA context, then 85% of the rest), sets `threads` to the physical core count, and benchmarks `ngl` / `fa` for the optimum.

## Clean ComfyUI mode

Plugins that take over the web UI (FreeVideo and friends) install an aiohttp middleware plus a frontend extension, so **no matter who starts it** ComfyUI shows their chat shell instead of the node graph.

Settings → "ComfyUI UI → Clean mode" (on by default) fixes this by adding at launch time:

```
--disable-all-custom-nodes --whitelist-custom-nodes <every custom node dir except the UI hijackers>
```

Only the hijacking plugin is excluded; ComfyUI-Manager, kjnodes, WanVideo and the rest still load. Starting ComfyUI through that plugin's own launcher is unaffected.

> Your old browser tab may still show the chat page after switching — that is the plugin's registered Service Worker cache. Press `Ctrl+Shift+R` once.

## ComfyUI parameters

ComfyUI's flags are completely different from llama-server's (they belong to `main.py`), so ComfyUI / SD get their own tuning page listing only options that actually exist in `--help`:

| Item | Flag |
|---|---|
| VRAM mode | `--highvram` / `--lowvram` / `--novram` / `--gpu-only` / `--cpu` |
| Reserved VRAM | `--reserve-vram N` |
| Attention | `--use-[pytorch/sage/flash/split/quad/ck]-attention` |
| RAM cache | `--cache-ram` / `--high-ram` / `--cache-none` / `--cache-classic` |
| VAE precision | `--fp16-vae` / `--bf16-vae` / `--fp32-vae` / `--cpu-vae` |
| Preview method | `--preview-method none/auto/latent2rgb/taesd` |
| CUDA malloc | `--cuda-malloc` / `--disable-cuda-malloc` |
| Toggles | `--fast` / `--disable-smart-memory` / `--async-offload` / `--disable-auto-launch` |
| Extra args | appended verbatim (`--fp8_e4m3fn-unet`, `--enable-triton-backend`, ...) |

Saving writes `rem @comfy_args ...` into the script; at launch that fragment is appended to the `main.py` line. **The original script is never modified** — a copy under `scripts/.lan/` is what actually runs, shared with LAN mode.

### Workflows as separate launcher entries

The "Workflow" section at the bottom of the tuning page scans `ComfyUI/user/default/workflows/*.json`. Pick one and click "Create launcher" to clone the current ComfyUI script into a new entry (with the first free number) carrying `@workflow <filename>`. Starting from that entry and clicking "Open in browser" opens that workflow directly via `?workflow=<filename>`.

## Local environment check

"Check environment" at the top of Settings reports only **what actually matters for running large models** (on a background thread, so the UI never stalls):

| Item | Content |
|---|---|
| GPU | Model / VRAM / driver version (count shown when there are several) |
| CUDA | CUDA version supported by the driver (new drivers say `CUDA UMD Version`, old ones `CUDA Version` — both handled); Toolkit version shown only when nvcc is installed |
| HIP / ROCm | `hipconfig` version on AMD; on NVIDIA a missing entry is expected and shown as a grey note, not an error |

✅ OK / ⚠ problem / · informational. "Copy report" puts the result on the clipboard.

## Environment variables

| Variable | Purpose |
|---|---|
| `AI_SCRIPTS_DIR` | Force the data directory |
| `AI_LAUNCHER_DEBUG=1` | Enable slow-frame logging; UI work over 8 ms is appended to `slow.log` |
| `AI_LAUNCHER_VSYNC=0` | Disable vertical sync (on by default) |

## Credits

- **Author** — Hitomi Saya ([jianonline](https://github.com/jianonline))
- **Project** — <https://github.com/jianonline/ai-launcher>
- **Assistance** — interface design, cross-platform support and most of the implementation were done together with the AI assistant **Saya**.

Built with Rust and [eframe / egui 0.29](https://github.com/emilk/egui). Licensed under MIT.

## Engine selection

When you import a `.gguf`, the launcher reads `general.architecture` from its header and picks the engine:

| Architecture | Engine |
| --- | --- |
| `qwen4exp` / `qwen35moe` / `inkling2` | Strata |
| anything else (`qwen35` / `qwen2` / `gemma4` / `hy_v3` / …) | llama.cpp |
| unreadable | llama.cpp (conservative) |

The **Engine** row on the detail page lets you pin `llama.cpp` or `Strata` manually; your choice wins. The row also states which engine will actually be used and why.

The tuning tab follows the engine too: llama.cpp gets ctx / ngl / fa / threads / batch / parallel plus auto-tune; Strata only gets context / KV type / parallel / tune-on-launch (`--tune quick`), because Strata manages VRAM and KV quantisation itself.
