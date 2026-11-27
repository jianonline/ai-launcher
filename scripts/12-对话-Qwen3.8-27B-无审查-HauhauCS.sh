# @num 12
# @name Qwen3.8-27B 无审查 HauhauCS（内置 MTP）
# @kind llama
# @port 8080

#!/bin/bash
# ============================================================
#  Qwen3.8-27B 无审查 HauhauCS Aggressive IQ3_M（内置 MTP）
#  27.3B dense · 11.9GB · 16K 上下文（32K 显存不够）· 实测解码 30.8 t/s · 能看图
#  监听：0.0.0.0:8093  →  本机 http://127.0.0.1:8093  ·  局域网 http://192.168.1.70:8093
#  启动后：终端显示实时速度/延迟面板，并自动打开网页对话框
#  停止  ：关掉终端窗口 / Ctrl+C / 面板里按 q / 本脚本 --stop
# ============================================================
set -u

NAME="Qwen3.8-27B 无审查 HauhauCS（内置 MTP）"
PORT=8080
HOST="0.0.0.0"
MODEL="$HOME/Documents/Strata/Models/qwen38-27b-hauhau/Qwen3.8-27B-Uncensored-HauhauCS-Aggressive-IQ3_M.gguf"

ARGS=(
  --mmproj "$HOME/Documents/Strata/Models/qwen38-27b-hauhau/mmproj-Qwen3.8-27B-Uncensored-HauhauCS-Aggressive-BF16.gguf"
  --ctx-size 65536
  -ngl 99
  -fa on
  --no-mmproj-offload
  -ctk f8_e4m3 -ctv f8_e4m3
  --spec-type draft-mtp --spec-draft-n-max 2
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

