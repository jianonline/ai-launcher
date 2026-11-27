# @num 44
# @name WAI-Mature-illustrious v3 + Saya LoRA（diffusers）
# @kind diffusers
# @port 8081

#!/bin/bash
# 44-sd-WAI-Mature-XL-Saya-SDXL-LoRA.sh
# WAI-Mature-illustrious v3 + Saya SDXL LoRA —— diffusers(ROCm) 后端，端口 8085
# WAI 是 Illustrious 系，不吃 Pony 的 score_9 标签，质量标签留空。
# 老版本（sd.cpp / Vulkan fp16）备份在 44-....sh.bak-sdcpp-20261118
NAME="WAI-Mature-illustrious v3 + Saya LoRA（diffusers）"
PORT=8081
WORK=${WORK:-/mnt/raid0/dsh/ai}

for arg in "$@"; do
  case "$arg" in
    --stop)
      # 只停监听本端口的 serve_saya.py，别误伤其他端口的同类服务
      pids=$(ss -ltnp 2>/dev/null | grep ":$PORT " | grep -o 'pid=[0-9]*' | cut -d= -f2 | sort -u)
      [ -n "$pids" ] && kill $pids 2>/dev/null && sleep 1
      pids=$(ss -ltnp 2>/dev/null | grep ":$PORT " | grep -o 'pid=[0-9]*' | cut -d= -f2 | sort -u)
      [ -n "$pids" ] && kill -9 $pids 2>/dev/null
      echo "已停止（端口 $PORT）"
      exit 0
      ;;
  esac
done

cd "$WORK" || { echo "找不到 $WORK"; exit 1; }

export HSA_OVERRIDE_GFX_VERSION=10.3.0
export SAYA_BASE="$WORK/models/diffusers/wai-mature-xl"
export SAYA_LORA_DIR="$WORK/models/loras/sdxl"
export SAYA_TAG=""
export SAYA_PORT="$PORT"

echo "── $NAME"
echo "   底模：$SAYA_BASE"
echo "   LoRA：$SAYA_LORA_DIR（prompt 里写 <lora:saya_sdxl_wai_v1:1.0>）"
echo "   质量标签：（无，Illustrious 系不需要 score_9）"
echo "   地址：http://127.0.0.1:8085/  （A1111 兼容：/sdapi/v1/txt2img）"

exec "$WORK/.venv/bin/python" "$WORK/scripts/serve_saya.py"
