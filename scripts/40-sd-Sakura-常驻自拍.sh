# @num 40
# @name Saya 常驻自拍（diffusers / Pony V6 XL + SDXL LoRA）
# @kind diffusers
# @port 8081

#!/bin/bash
# 40-sd-Sakura-常驻自拍.sh
# Saya 常驻自拍服务 —— diffusers(ROCm) 后端，端口 8081
#
# 为什么不用 stable-diffusion.cpp 了：
#   sd.cpp 走 Vulkan fp16，同一个 prompt / seed / 步数，SDXL 出的人脸偏硬、棱角分明，
#   跟 outputs/compare/ 那批（diffusers 出的）明显不是一张脸 —— 实测 diffusers 能字节级
#   复现 compare 的图，sd.cpp 不能。这是渲染后端差异，不是提示词问题，也不是 LoRA 问题。
#
# 接口（A1111 兼容，LoRA 写在 prompt 里）：
#   POST http://127.0.0.1:8081/sdapi/v1/txt2img
#   POST http://127.0.0.1:8081/v1/images/generations   （面板探针用）
#   GET  /v1/models  /health
#
# 参数走环境变量：
#   SAYA_BASE       底模目录（默认 pony-v6-xl）
#   SAYA_LORA_DIR   LoRA 目录（默认 models/loras/sdxl）
#   SAYA_TAG        prompt 前自动补的质量标签（Pony 需要 score_9 那串，WAI 留空）
#   SAYA_PORT       端口（默认 8081）
#
# 调用示例：
#   curl -X POST http://127.0.0.1:8081/sdapi/v1/txt2img -H 'Content-Type: application/json' \
#     -d '{"prompt":"saya, 1girl, fox ears, blonde hair, twintails <lora:saya_sdxl_pony_v1:1.0>",
#          "negative_prompt":"lowres, bad anatomy","width":1024,"height":1024,
#          "steps":28,"cfg_scale":5,"seed":42}'
#
# 换 WAI 底模：SAYA_BASE=models/diffusers/wai-mature-xl SAYA_TAG="" bash 本脚本
NAME="Saya 常驻自拍（diffusers / Pony V6 XL + SDXL LoRA）"
PORT="${SAYA_PORT:-8081}"
WORK=${WORK:-/mnt/raid0/dsh/ai}

# 面板会传 --plain / --no-browser，忽略即可；--stop 用于面板的停止按钮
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

cd "$WORK" || { echo "找不到工作目录 $WORK"; exit 1; }

export HSA_OVERRIDE_GFX_VERSION=10.3.0
export SAYA_BASE="${SAYA_BASE:-models/diffusers/pony-v6-xl}"
export SAYA_LORA_DIR="${SAYA_LORA_DIR:-models/loras/sdxl}"
export SAYA_TAG="${SAYA_TAG-score_9, score_8_up, score_7_up, }"
export SAYA_PORT="$PORT"

echo "── $NAME"
echo "   底模：$SAYA_BASE"
echo "   LoRA：$SAYA_LORA_DIR"
echo "   质量标签：${SAYA_TAG:-（无）}"
echo "   地址：http://127.0.0.1:$PORT/  （A1111 兼容：/sdapi/v1/txt2img）"

exec "$WORK/.venv/bin/python" "$WORK/scripts/serve_saya.py"
