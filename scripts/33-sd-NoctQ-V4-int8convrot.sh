# @num 33
# @name Noct Q V4 int8
# @kind sd
# @port 8080

#!/bin/bash
# Noct Q V4 无审查版 int8_convrot（ComfyUI 原位宽格式；sd.cpp 能解码，显存省一半）
# 启动：bash "33-sd-NoctQ-V4-int8convrot.sh"        停止：bash "33-sd-NoctQ-V4-int8convrot.sh" --stop
NAME="Noct Q V4 int8"
PORT=8080
DIFFUSION="/mnt/raid0/data/comfyui/ComfyUI/models/diffusion_models/NoctQ_V4_int8_convrot.safetensors"
LLM="/mnt/raid0/data/comfyui/ComfyUI/models/text_encoders/qwen3vl_8b_int8_convrot.safetensors"
VAE="/mnt/raid0/data/comfyui/ComfyUI/models/vae/qwen_image_2.1_vae_bf16.safetensors"
ARGS=(--steps 25 --cfg-scale 3 --sampling-method euler --seed -1 --vae-tiling)


if [ "${1:-}" = "--stop" ]; then
  pkill -f "sd-server.*--listen-port $PORT" 2>/dev/null
  echo "已停止"
  exit 0
fi
# ---- 内联启动逻辑（替代 _sd-run.sh）----
SD="${SD:-"/mnt/raid0/data/sdcpp/vulkan-sd"}"
if ss -ltn 2>/dev/null | grep -q ":$PORT "; then
  echo "[!] 端口 $PORT 已被占用，先停掉：bash $0 --stop"; exit 1
fi
cd "$SD" || exit 1
echo "启动 $NAME（端口 $PORT）…"
exec "$SD/sd-server" --diffusion-model "$DIFFUSION" --vae "$VAE" --llm "$LLM" \
  --listen-ip "${HOST:-0.0.0.0}" --listen-port "$PORT" ${ARGS[@]+"${ARGS[@]}"}

