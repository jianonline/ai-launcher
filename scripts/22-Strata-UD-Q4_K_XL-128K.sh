# @num 22
# @name Strata · Qwen3.8 UD-Q4_K_XL 128K
# @kind strata
# @port 8080

#!/bin/bash
# ============================================================
#  Strata · Qwen3.8-Flash-Next UD-Q4_K_XL（4-bit Unsloth Dynamic）
#  128K 上下文 · 预填 auto:32768 · 质量最高的一档
#  实测：serial 20.3 t/s，首字延迟 0.43 s，mixed 17.6 t/s
#  比 IQ3_S 慢约 30%，但 4-bit 质量明显更好，适合写代码/长文
#  监听：0.0.0.0:8100  →  http://192.168.1.70:8100/v1   （无 API Key）
#  停止 ：关掉终端窗口 / Ctrl+C / 本脚本 --stop
# ============================================================
set -u

NAME="Strata · Qwen3.8 UD-Q4_K_XL 128K"
PROFILE="udq4p"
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

