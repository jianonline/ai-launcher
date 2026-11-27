# @num 14
# @name Gemma 4 12B 无审查版（256K · 看图 · MTP）
# @kind llama
# @port 8080

#!/bin/bash
# ============================================================
#  Gemma 4 12B 无审查版（QAT · 256K 上下文 · 看图 · 外挂 MTP）
#  12B dense · 6.9GB · 显存 14.5GB
#
#  ★ 2026-11-14 按「Agent 场景」重测（llama.cpp v1.0.0，2.57 万 token 冷预填）
#    256K 上下文 + f16 KV：预填 739 t/s（2.57 万 token 用时 35 秒）
#                           解码 86.7 t/s · 显存 14552 MiB
#    上下文从 32K 开到 256K 预填速度几乎不变（734 / 727 / 739），显存只多 4GB，
#    所以直接给满 256K —— 这是本机接 DSH / WorkBuddy 最省心的一档：
#    首字只要 35 秒，解码 87 t/s，256K 够塞下一整轮长对话。
#
#  MTP 是真收益：d3 最佳（接受率 77%）。想再省显存可 CTX=131072。
#
#  接 DSH / WorkBuddy：http://192.168.1.70:8095/v1
#  ★ 综合推荐：接 Agent 首选这个（14 号），代码专用再挂 09 号。
#
#  看图：默认已开（mmproj 只多占 0.2GB）。不要就 VISION=0 ./14-...sh
#  监听：0.0.0.0:8095  →  局域网 http://192.168.1.70:8095
#  停止：关终端 / Ctrl+C / 面板按 q / 本脚本 --stop
# ============================================================
set -u

NAME="Gemma 4 12B 无审查版（256K · 看图 · MTP）"
PORT=8080
HOST="0.0.0.0"
MODEL="$HOME/Documents/Strata/Models/gemma4-12b-uncensored/Gemma4-12B-QAT-Uncensored-HauhauCS-Balanced-Q4_K_M.gguf"
MMPROJ="$HOME/Documents/Strata/Models/gemma4-12b-uncensored/mmproj-Gemma4-12B-QAT-Uncensored-HauhauCS-Balanced-BF16.gguf"
MTP="$HOME/Documents/Strata/Models/gemma4-12b-uncensored/mtp-gemma-4-12B-it.gguf"

LLAMA="$HOME/llama.cpp/build-v100/bin"

# 256K 是模型原生上限；显存不够时用 CTX=131072 或 CTX=65536 启动
CTX="${CTX:-262144}"
VISION="${VISION:-1}"

if [ "$VISION" = 1 ]; then
  ARGS=(
    --mmproj "$MMPROJ"
    -md "$MTP" --spec-type draft-mtp --spec-draft-n-max 3
    --ctx-size "$CTX"
    -ngl 99 -fa on
    -ctk f8_e4m3 -ctv f8_e4m3
  )
else
  ARGS=(
    -md "$MTP" --spec-type draft-mtp --spec-draft-n-max 3
    --ctx-size "$CTX"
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

