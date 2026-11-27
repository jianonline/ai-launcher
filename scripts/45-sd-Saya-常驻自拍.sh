# @num 45
# @name Saya 常驻自拍（Sakura 无审查 + v4 LoRA）
# @kind saya
# @port 8081

#!/bin/bash
# 45-sd-Saya-常驻自拍.sh
# Saya 常驻自拍（与聊天模型并存）· 对外端口 8081（统一）
#
# 底座：Sakura-Image-2.1-Turbo-Q4_K_M.gguf（无审查）+ Sakura 无审查 8bit 文本编码器
# LoRA：saya21v4_final_a1111.safetensors（103 张数据集 / 600 步 / rank 4）
#
# 【端口】对外统一 8081，sd-server 内部在 127.0.0.1:8090。
#   前面挂 _saya-proxy.py 自动注入 LoRA/cfg_scale/seed，
#   所以客户端（DSH、本机配置）只指向 http://<主机>:8081/v1 就行，一个字都不用改。
#   同一时间只开一个 Saya 出图服务，切脚本前先 --stop。
#
# 【风格前缀·必读】近景提示词必须带这一组，否则掉回写实厚涂：
#   anime style, cel shading, lineart, flat color
#   实测：只加 anime style 仍偏厚涂；再加上 cel shading/lineart/flat color 才是动漫平涂。
#
# 【推荐提示词模板】
#   saya, 1girl, solo, fox ears, animal ears, blonde hair, long hair, twintails,
#   black ribbon, amber eyes, fox tail, anime style, cel shading, lineart, flat color,
#   <构图词>, <表情>, <场景>
#
# 【LoRA】由代理自动注入，提示词里不用再写 <sd_cpp_extra_args>。
#   手工直连 8090 调试时才需要自己加，路径必须绝对。
#
# 显存：默认 MAXVRAM=5，权重压内存、只借计算缓冲（实测仅占 0.85 GB 显存），
#       可与 14 号聊天模型并存。
NAME="Saya 常驻自拍（Sakura 无审查 + v4 LoRA）"

MODELS="${MODELS:-/mnt/raid0/data/comfyui/ComfyUI/models}"
DIFFUSION="$MODELS/diffusion_models/Sakura-Image-2.1-Turbo-Q4_K_M.gguf"
LLM="$MODELS/text_encoders/Sakura-TextEncoder-Qwen3VL-8B-Uncensored-8bit.gguf"
VAE="$MODELS/vae/qwen_image_2.1_vae_bf16.safetensors"
LORA_FILE="$MODELS/loras/saya/saya21v4_final_a1111.safetensors"

MAXVRAM="${MAXVRAM:-5}"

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

