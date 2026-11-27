# @num 13
# @name Qwen3.8-27B TURBO NEO-CODER MAX（无审查）
# @kind llama
# @port 8080

#!/bin/bash
# ============================================================
#  Qwen3.8-27B TURBO NEO-CODER MAX（无审查 · 代码 / 写作）
#  27.3B dense · 13.1GB IQ3_M · 无内置 MTP（官方 MTP 量化实测无收益，留在目录里备用）
#
#  ★ 2026-11-14 按「Agent 场景」重测（llama.cpp v1.0.0，2.67 万 token 冷预填）
#    32K 上下文 + q8 KV：预填 460 t/s · 解码 24 t/s · 显存约 15.1GB
#    不用 q8 KV 时 32K 要占 16137 MiB，只剩 231 MiB 余量，长跑容易在
#    CUDA graph 捕获时 OOM，所以这里统一加 -ctk/-ctv q8_0。
#    3 轮连续压测稳定。
#
#  和 09 号的区别：13 号是更晚的训练配方（代码/写作更全能），但解码只有
#  09 号的一半（24 vs 43 t/s）。要速度选 09，要文笔选 13。
#
#  接 DSH / WorkBuddy：http://192.168.1.70:8094/v1   （首字约 58 秒）
#  看图：VISION=1 ./13-...sh  （降到 8K + q8 KV）
#  监听：0.0.0.0:8094  →  局域网 http://192.168.1.70:8094
#  停止：关终端 / Ctrl+C / 面板按 q / 本脚本 --stop
# ============================================================
set -u

NAME="Qwen3.8-27B TURBO NEO-CODER MAX（无审查）"
PORT=8080
HOST="0.0.0.0"
MODEL="$HOME/Documents/Strata/Models/qwen38-27b-turbo-neocoder/Qwen3.8-27B-TurboFCFusion-735-882-Here-Uncen-NEO-CODER-MAX-IQ3_M.gguf"
MMPROJ="$HOME/Documents/Strata/Models/qwen38-27b-turbo-neocoder/mmproj-BF16.gguf"

LLAMA="$HOME/llama.cpp/build-v100/bin"

VISION="${VISION:-0}"

if [ "$VISION" = 1 ]; then
  ARGS=(
    --mmproj "$MMPROJ"
    --ctx-size 8192
    -ngl 99 -fa on
    -ctk q8_0 -ctv q8_0
  )
else
  ARGS=(
    --ctx-size 32768
    -ngl 99 -fa on
    -ub 1024 -tb 16
    -ctk q8_0 -ctv q8_0
  )
fi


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

