# @num 46
# @name Saya 高清出图（官方 Qwen-Image 2.1 Turbo bf16 + v4 LoRA）
# @kind saya
# @port 8081

#!/bin/bash
# 46-sd-Saya-高清出图.sh
# Saya 高清出图（官方 Qwen-Image 2.1 Turbo bf16）· 对外端口 8081（统一）
#
# 与 45 的区别：45 是 Q4_K_M 量化 + 无审查文本编码器（快、可与聊天并存）；
#               46 是官方 bf16 全精度 + 官方文本编码器（慢、占用大、细节最好）。
#
# 【端口】对外统一 8081，sd-server 内部 127.0.0.1:8090，前面挂 _saya-proxy.py
#   自动注入 LoRA —— 客户端只指向 http://<主机>:8081/v1 即可。
#   同一时间只开一个 Saya 出图服务，切脚本前先 --stop。
#
# 【风格前缀·必读】同 45 号，近景必须带：
#   anime style, cel shading, lineart, flat color
#
# 【推荐提示词模板】
#   saya, 1girl, solo, fox ears, animal ears, blonde hair, long hair, twintails,
#   black ribbon, amber eyes, fox tail, anime style, cel shading, lineart, flat color,
#   <构图词>, <表情>, <场景>
#
# 显存：默认 MAXVRAM=12（权重 29.7 GB 压内存。.70 是 4×32GB NUMA、GPU 在 node 0，
#       压太满会 OOM 杀掉 sd-server 甚至 plasmashell）。跑单张时不要再起聊天模型。
NAME="Saya 高清出图（官方 Qwen-Image 2.1 Turbo bf16 + v4 LoRA）"

MODELS="${MODELS:-/mnt/raid0/data/comfyui/ComfyUI/models}"
DIFFUSION="$MODELS/diffusion_models/qwen_image_2.1_turbo_bf16.safetensors"
LLM="$MODELS/text_encoders/qwen3vl_8b_bf16.safetensors"
VAE="$MODELS/vae/qwen_image_2.1_vae_bf16.safetensors"
LORA_FILE="$MODELS/loras/saya/saya21v4_final_a1111.safetensors"

MAXVRAM="${MAXVRAM:-12}"

ARGS=(
  --cfg-scale 1
  --sampling-method euler
  --seed -1
  --sigmas qwen-image-2.1-turbo
  --max-vram "$MAXVRAM"
  --lora-model-dir "$MODELS/loras/saya"
)


if [ "${1:-}" = "--stop" ]; then
  pkill -f "_saya-proxy.py" 2>/dev/null; pkill -f "sd-server.*--listen-port 8090" 2>/dev/null
  echo "已停止"
  exit 0
fi
# ---- 内联启动逻辑（替代 _saya-run.sh：代理 8081 -> 8090）----
SD="${SD:-"/mnt/raid0/data/sdcpp/vulkan-sd"}"
PROXY="$HOME/Desktop/AI/_saya-proxy.py"
if ss -ltn 2>/dev/null | grep -q ":8081 "; then
  echo "[!] 端口 8081 已被占用，先停掉：bash $0 --stop"; exit 1
fi
LOGDIR="$HOME/.cache/saya-launcher"
mkdir -p "$LOGDIR"
PROXY_PORT=8081 UPSTREAM_PORT=8090 SAYA_LORA_PATH="$LORA_FILE" SAYA_LORA_MULT=1.0 SAYA_CFG_SCALE=1.0 \
  nohup python3 "$PROXY" >"$LOGDIR/$(basename "$0" .sh).proxy.log" 2>&1 &
for i in $(seq 1 30); do ss -ltn 2>/dev/null | grep -q ':8081 ' && break; sleep 1; done
echo "启动 $NAME（对外 8081）…"
exec "$SD/sd-server" --diffusion-model "$DIFFUSION" --llm "$LLM" --vae "$VAE" \
  --listen-ip 127.0.0.1 --listen-port 8090 ${ARGS[@]+"${ARGS[@]}"}

