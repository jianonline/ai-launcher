# @num 21
# @name Strata · Qwen3.8 IQ3_XXS 128K
# @kind strata
# @port 8080

#!/bin/bash
# ============================================================
#  Strata · Qwen3.8-Flash-Next IQ3_XXS（2.4-bit，体积更小）
#  128K 上下文 · 预填 auto:32768 · MTP 草稿 · 看图开启
#  实测：serial 36.2 t/s（比 IQ3_S 快 26%），首字延迟 0.19 s
#  质量略低于 IQ3_S，日常对话/翻译足够
#  监听：0.0.0.0:8098  →  http://192.168.1.70:8098/v1   （无 API Key）
#  停止 ：关掉终端窗口 / Ctrl+C / 本脚本 --stop
# ============================================================
set -u

NAME="Strata · Qwen3.8 IQ3_XXS 128K"
PROFILE="xxs32768"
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

