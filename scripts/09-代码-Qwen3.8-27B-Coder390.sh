# @num 09
# @name Qwen3.8-27B Coder390（代码 · 无审查）
# @kind llama
# @port 8080

#!/bin/bash
# ============================================================
#  Qwen3.8-27B Coder390（代码 / 无审查 · 接入 DSH · WorkBuddy 用）
#  27.3B dense · 12.35GB IQ3_S 3.4375bpw · 内置 MTP 头
#
#  ★ 2026-11-14 按「Agent 场景」重测（llama.cpp v1.0.0，2.6 万 token 冷预填）
#    32K 上下文 + q8 KV：预填 444 t/s（2.67 万 token 用时 60 秒）
#                        解码 42~43 t/s · 显存 15685 MiB
#    默认 16K + f16 KV 在 32K 会 OOM，所以这里必须用 -ctk/-ctv q8_0。
#    3 轮连续压测稳定，是这台机器上「代码能力 / 速度」平衡最好的一档。
#
#  接 DSH / WorkBuddy：把接口填 http://192.168.1.70:8097/v1 ，模型名随便填
#  首字约 60 秒（DSH 每次带约 2 万 token 的系统提示 + 工具定义，这是硬成本）
#
#  看图：VISION=1 ./09-...sh  （自动降到 16K + q8 KV，显存取不下 32K）
#  监听：0.0.0.0:8097  →  局域网 http://192.168.1.70:8097
#  停止：关终端 / Ctrl+C / 面板按 q / 本脚本 --stop
# ============================================================
set -u

NAME="Qwen3.8-27B Coder390（代码 · 无审查）"
PORT=8080
HOST="0.0.0.0"
MODEL="$HOME/Documents/Strata/Models/qwen38-27b-coder390/Qwen3.8-27B-Coder390-Q3LynnStyle16G-MTP.gguf"
MMPROJ="$HOME/Documents/Strata/Models/qwen38-27b-coder390/mmproj-Qwen3.8-27B-Q8_0.gguf"

# 用 v1.0.0 构建（这台机器上 09/13/14 三个脚本都在 v1.0.0 上验证过）
LLAMA="$HOME/llama.cpp/build-v100/bin"

VISION="${VISION:-0}"

if [ "$VISION" = 1 ]; then
  ARGS=(
    --mmproj "$MMPROJ"
    --spec-type draft-mtp --spec-draft-n-max 2
    --ctx-size 16384
    -ngl 99 -fa on
    -ctk f8_e4m3 -ctv f8_e4m3
  )
else
  ARGS=(
    --spec-type draft-mtp --spec-draft-n-max 2
    --ctx-size 65536
    -ngl 99 -fa on
    -ctk f8_e4m3 -ctv f8_e4m3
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

