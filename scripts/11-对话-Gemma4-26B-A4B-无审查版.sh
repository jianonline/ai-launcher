# @num 11
# @name Gemma 4 26B-A4B 无审查版 + 外挂 MTP
# @kind llama
# @port 8080

#!/bin/bash
# ============================================================
#  Gemma 4 26B-A4B 无审查版 Q4_K_M + 外挂 MTP
#  25.2B MoE · 15.6GB · 32K 上下文 · ncmoe 5（实测最优）· 解码 44-52 t/s · 能看图（已调优：ncmoe 5 + f8 KV + -t 6）
#  监听：0.0.0.0:8080  →  本机 http://127.0.0.1:8080  ·  局域网 http://192.168.1.70:8080
#  启动后：终端显示实时速度/延迟面板，并自动打开网页对话框
#  停止  ：关掉终端窗口 / Ctrl+C / 面板里按 q / 本脚本 --stop
# ============================================================
set -u

NAME="Gemma 4 26B-A4B 无审查版 + 外挂 MTP"
PORT=8080
HOST="0.0.0.0"
MODEL="$HOME/Documents/Strata/Models/gemma4-26b-uncensored/Gemma4-26B-A4B-QAT-Uncensored-HauhauCS-Balanced-Q4_K_M.gguf"

ARGS=(
  --mmproj "$HOME/Documents/Strata/Models/gemma4-26b-uncensored/mmproj-Gemma4-26B-A4B-QAT-Uncensored-HauhauCS-Balanced-BF16.gguf"
  -md "$HOME/Documents/Strata/Models/gemma4-26b-uncensored/mtp-gemma-4-26B-A4B-it.gguf"
  --spec-type draft-mtp --spec-draft-n-max 2
  --ctx-size 32768
  -ngl 99 -ncmoe 5
  -fa on
  -ctk f8_e4m3 -ctv f8_e4m3
  -t 6
  -lm none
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

