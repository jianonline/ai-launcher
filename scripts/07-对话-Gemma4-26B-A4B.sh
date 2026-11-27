# @num 07
# @name Gemma 4 26B-A4B QAT-UD（日常对话）
# @kind llama
# @port 8080

#!/bin/bash
# ============================================================
#  Gemma 4 26B-A4B QAT-UD（日常对话，最快）
#  25.2B MoE · 13.3GB 全进显存 · 32K 上下文 · 外挂 MTP 实测解码 151 t/s
#  监听：0.0.0.0:8090  →  本机 http://127.0.0.1:8090  ·  局域网 http://192.168.1.70:8090
#  启动后：终端显示实时速度/延迟面板，并自动打开网页对话框
#  停止  ：关掉终端窗口 / Ctrl+C / 面板里按 q / 本脚本 --stop
# ============================================================
set -u

NAME="Gemma 4 26B-A4B QAT-UD（日常对话）"
PORT=8080
HOST="0.0.0.0"
MODEL="$HOME/Documents/Strata/Models/gemma4/gemma-4-26B-A4B-it-qat-UD-Q4_K_XL.gguf"

ARGS=(
  -md "$HOME/Documents/Strata/Models/gemma4/mtp-gemma-4-26B-A4B-it-Q8_0.gguf"
  --spec-type draft-mtp --spec-draft-n-max 2
  --ctx-size 65536
  -ngl 99
  -fa on
  -ctk f8_e4m3 -ctv f8_e4m3
)


if [ "${1:-}" = "--stop" ]; then
  pkill -f "llama-server .*--port $PORT" 2>/dev/null
  echo "已停止"
  exit 0
fi
# ---- 内联启动逻辑（替代 _ai-run.sh）----
# 端口占用检查
if ss -ltn 2>/dev/null | grep -q ":$PORT "; then
  echo "[!] 端口 $PORT 已被占用，先停掉：bash $0 --stop"
  exit 1
fi
# 其他 llama-server 互斥
OTHER="$(pgrep -af 'llama-server .*--port' 2>/dev/null | grep -v -- "--port $PORT" | head -1 || true)"
if [ -n "$OTHER" ]; then
  echo "[!] 已有 llama-server 在跑：$OTHER（16G 显存只够一个）"
  exit 1
fi
LLAMA="${LLAMA:-$HOME/llama.cpp/build-v100/bin}"
export LD_LIBRARY_PATH="/home/hermit/llama.cpp/build-v100/bin:${LD_LIBRARY_PATH:-}"
LOGDIR="$HOME/.cache/ai-launcher"
mkdir -p "$LOGDIR"
LOG="$LOGDIR/$(basename "$0" .sh).log"
: >"$LOG"

# 带 --mmproj 时把 multimodal 后端放 CPU（ROCm 崩溃 workaround）
MMDEV_ARGS=()
case " ${ARGS[*]:-} " in
  *" --mmproj "*) MMDEV_ARGS=(--mmproj-device none) ;;
esac

echo "启动 $NAME（端口 $PORT）… 日志 $LOG"
exec "$LLAMA/llama-server" --model "$MODEL" --host "${HOST:-0.0.0.0}" --port "$PORT" \
  --metrics -np 1 ${MMDEV_ARGS[@]+"${MMDEV_ARGS[@]}"} ${ARGS[@]+"${ARGS[@]}"} >>"$LOG" 2>&1

