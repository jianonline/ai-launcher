# @num 20
# @name Strata · Qwen3.8 IQ3_S 128K
# @kind strata
# @port 8080

#!/bin/bash
# ============================================================
#  Strata · Qwen3.8-Flash-Next IQ3_S（176.9B MoE / 3.5-bit）
#  128K 上下文 · 预填 auto:32768 · MTP 草稿 · 看图开启
#  实测：serial 28.7 t/s，首字延迟 0.25 s，热态解码可达 41 t/s
#  显存 16GB + 内存 126GB 正好吃满，单卡只能跑一个 Strata 引擎
#  监听：0.0.0.0:8099  →  http://192.168.1.70:8099/v1   （无 API Key）
#  停止 ：关掉终端窗口 / Ctrl+C / 本脚本 --stop
# ============================================================
set -u

NAME="Strata · Qwen3.8 IQ3_S 128K"
PROFILE="iq3s32768"
PORT=8080


if [ "${1:-}" = "--stop" ]; then
  "$STRATA" runtime stop --profile "$PROFILE" 2>/dev/null
  echo "已停止"
  exit 0
fi
# ---- 内联启动逻辑（替代 _strata-run.sh）----
export PATH="$HOME/.local/bin:$PATH"
STRATA="$(command -v strata || echo "$HOME/.local/bin/strata")"
if ss -ltn 2>/dev/null | grep -q ":$PORT "; then
  echo "[!] 端口 $PORT 已被占用"; exit 1
fi
echo "启动 $NAME（profile $PROFILE）…"
exec "$STRATA" runtime start --profile "$PROFILE" --wait 900 --die-with-pid $$

