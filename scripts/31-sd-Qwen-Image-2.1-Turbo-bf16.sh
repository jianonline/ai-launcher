# @num 31
# @name Qwen-Image-2.1-Turbo bf16
# @kind sd
# @port 8080

#!/bin/bash
# Qwen-Image-2.1-Turbo 官方版（bf16，8 步蒸馏，画质最好但最慢）
# 启动：bash "31-sd-Qwen-Image-2.1-Turbo-bf16.sh"        停止：bash "31-sd-Qwen-Image-2.1-Turbo-bf16.sh" --stop
NAME="Qwen-Image-2.1-Turbo bf16"
PORT=8080
DIFFUSION="/mnt/raid0/data/comfyui/ComfyUI/models/diffusion_models/qwen_image_2.1_turbo_bf16.safetensors"
LLM="/mnt/raid0/data/comfyui/ComfyUI/models/text_encoders/qwen3vl_8b_bf16.safetensors"
VAE="/mnt/raid0/data/comfyui/ComfyUI/models/vae/qwen_image_2.1_vae_bf16.safetensors"
ARGS=(--steps 8 --cfg-scale 1 --sampling-method euler --seed -1 --offload-to-cpu --vae-tiling)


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

