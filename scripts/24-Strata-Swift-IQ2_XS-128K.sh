# @num 24
# @name Strata · Swift IQ2_XS 128K
# @kind strata
# @port 8080

#!/bin/bash
# ============================================================
#  Strata · Swift 1.5 (Qwen3.8-Flash-Next IQ2_XS)
#  128K 上下文 · 预填 auto（256K 反而掉解码，别开）
#  MTP 草稿 spec4 · 看图开启（mmproj-Swift-...-BF16）
#  UkisAI 微调：思考量少 63%，回答更快出；但吃 ~68 GB 内存
#  实测（33.8k 冷提示）：预填 477.4 / 476.2 t/s，解码 38.0 / 31.7 t/s
#  监听：0.0.0.0:8101  →  http://192.168.1.70:8101/v1   （无 API Key）
#  停止 ：关掉终端窗口 / Ctrl+C / 本脚本 --stop
# ============================================================
set -u

NAME="Strata · Swift IQ2_XS 128K"
PROFILE="swift"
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

