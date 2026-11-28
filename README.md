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
│   ├── *.bat (Windows)    llama-server.exe / ComfyUI / sd-server
│   └── *.sh (Linux)       llama.cpp / Strata / sd.cpp / diffusers
├── models.json            ← model library (generated at runtime, not committed)
├── config.json            ← llama / sd / ComfyUI / Strata paths (runtime, not committed)
├── src/
│   ├── main.rs            UI
│   ├── script.rs          script scanning / parsing / start-stop (platform aware)
│   ├── model_store.rs     model library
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
- Import / delete scripts
- Settings: directories for `llama.cpp`, `sd.cpp`, `ComfyUI`, `Strata` with **automatic version detection**; the folder dialog accepts a pasted path in its address bar
- Default ports: `llama` / `strata` → `8080`, `ComfyUI` / `SD` → `8081`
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
- Metadata headers: `@num` / `@name` / `@kind` / `@port` / `@note`, written as `# @...` in `.sh` and `rem @...` in `.bat` (`REM ` and `::` are also accepted)
- `@kind` values: `llama`, `strata`, `sd` (alias `comfyui`), `diffusers`; anything else is treated as `llama`
- Windows `.bat` files **must use CRLF** line endings; LF makes cmd split lines mid-token
- Logs live in `$HOME/.cache/ai-launcher/<name>.log` (`%LOCALAPPDATA%` on Windows); models launched from the library log to `$HOME/ai-launcher/saya-launcher/`

## LAN sharing

Tick "LAN sharing" in Settings and services stop listening on 127.0.0.1 only — they bind `0.0.0.0`, so other devices on your network can connect directly.

- **Separate ports**: while sharing, chat engines use 8090 and image engines use 8091 (configurable), so local 8080 / 8081 stay free. The UI shows the shared port
- **Allow it through the firewall**: click "Allow through firewall" once to add an inbound rule for 8080-8099, otherwise other machines cannot connect (private/domain profiles only)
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
