# @num 23
# @name Strata · Gyro-S 256K
# @kind strata
# @port 8080

#!/bin/bash
# ============================================================
#  Strata · Qwen3.8-Flash-Next (Gyro-S / TQ1_0)
#  256K 上下文 · 预填 auto:32768 · MTP 草稿 spec6 · 看图开启
#  只吃 ~28 GB 内存（三个 Strata 模型里最省），16 GB 卡跑得动
#  实测（33.8k 冷提示）：预填 503.6 / 465.4 t/s，解码 48.3 / 40.6 t/s
#  监听：0.0.0.0:8102  →  http://192.168.1.70:8102/v1   （无 API Key）
#  停止 ：关掉终端窗口 / Ctrl+C / 本脚本 --stop
# ============================================================
set -u

NAME="Strata · Gyro-S 256K"
PROFILE="gyro256s6"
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

