#!/bin/bash
# ============================================================
#  50-一键-聊天加自拍.sh
#
#  一键同时启动：
#     · 14 号聊天模型  llama-server  → 0.0.0.0:8080
#     · 45 号自拍出图  sd-server     → 0.0.0.0:8081（经注入代理）
#
#  设计原则：显存优先给聊天
#     14 号聊天 ~12.5 GB，45 号自拍权重全压内存、只占 ~0.7 GB 显存。
#     一键启动时把 45 号的 --max-vram 压到 3.5 GB，出图瞬间也不会挤爆聊天。
#
#  用法：
#     bash 50-一键-聊天加自拍.sh            启动两个（已在跑的就跳过）
#     bash 50-一键-聊天加自拍.sh --chat-only 只启动聊天，不占用出图服务
#     bash 50-一键-聊天加自拍.sh --stop      两个都停
#     bash 50-一键-聊天加自拍.sh --status    只看状态不动手
# ============================================================
set -u

SELF="$(readlink -f "${BASH_SOURCE[0]}")"
DIR="$(cd "$(dirname "$SELF")" && pwd)"
CHAT="$DIR/scripts/14-对话-Gemma4-12B-无审查版.sh"
DRAW="$DIR/scripts/45-sd-Saya-常驻自拍.sh"
LOGDIR="$HOME/.cache/ai-launcher"
mkdir -p "$LOGDIR"
CHAT_LOG="$LOGDIR/50-chat.log"
DRAW_LOG="$LOGDIR/50-draw.log"

# 出图服务并发时的显存预算（聊天优先，这个值不要调大）
#   实测（14 号常驻 11.2 GB 的前提下）：
#     --max-vram 3.5 → 峰值 15.40 GB，出图 37.3 s（只剩 0.6 GB 余量，太危险）
#     --max-vram 2.5 → 峰值 14.37 GB，出图 39.5 s
#     --max-vram 2.0 → 峰值 13.92 GB，出图 39.7 s  ← 选这个，慢 2 秒换 2 GB 余量
DRAW_MAXVRAM="${DRAW_MAXVRAM:-2.0}"

CHAT_PORT=8080
DRAW_PORT=8081

# ---- 无终端时自己开一个 konsole（仅双击/无参数时；没有图形会话就别开，否则 konsole 会 abort） ----
if [ $# -eq 0 ] \
   && { [ ! -t 0 ] || [ ! -t 1 ]; } \
   && [ -z "${AI_IN_TERMINAL:-}" ] \
   && { [ -n "${DISPLAY:-}" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; }; then
  export AI_IN_TERMINAL=1
  if command -v konsole >/dev/null 2>&1; then
    exec konsole --hide-menubar -p "tabtitle=Saya 聊天+自拍" -e bash "$SELF"
  elif command -v alacritty >/dev/null 2>&1; then
    exec alacritty -t "Saya 聊天+自拍" -e bash "$SELF"
  fi
fi

hr() { printf '%s\n' "------------------------------------------------------------"; }
say() { printf '  %s\n' "$*"; }

port_busy() { ss -ltn 2>/dev/null | grep -q ":$1 "; }

vram_used() {
  local f
  for f in /sys/class/drm/card*/device/mem_info_vram_used; do
    [ -r "$f" ] || continue
    awk -v b="$(cat "$f" 2>/dev/null || echo 0)" \
      'BEGIN{printf "%.2f GB", b/1073741824}' && return 0
  done
  echo "未知"
}

# 等待 HTTP 返回 200
wait_http() {
  local url="$1" timeout="$2" i=0
  while [ "$i" -lt "$timeout" ]; do
    if curl -s -o /dev/null -w '%{http_code}' --max-time 2 "$url" 2>/dev/null | grep -qE '^20[04]$'; then
      return 0
    fi
    sleep 1
    i=$((i + 1))
    if [ $((i % 10)) -eq 0 ]; then
      printf '    …已等 %d 秒\n' "$i"
    fi
  done
  return 1
}

pid_of() { pgrep -f "$1" 2>/dev/null | head -1; }

# ============================================================
#  状态
# ============================================================
show_status() {
  hr
  printf '  Saya 服务状态\n'
  hr
  local c="未运行" d="未运行" p="未运行"

  if port_busy "$CHAT_PORT"; then
    if curl -s --max-time 3 "http://127.0.0.1:$CHAT_PORT/health" 2>/dev/null | grep -q '"ok"'; then
      c="运行中（/health ok）"
    else
      c="端口占用但还没就绪（加载中）"
    fi
  fi

  if port_busy "$DRAW_PORT"; then
    if curl -s -o /dev/null -w '%{http_code}' --max-time 3 \
        "http://127.0.0.1:$DRAW_PORT/v1/models" 2>/dev/null | grep -q '200'; then
      d="运行中（/v1/models 200）"
    else
      d="端口占用但接口没响应"
    fi
  fi

  if [ -n "$(pid_of '_saya-proxy.py')" ]; then p="运行中"; fi

  say "聊天模型 8080 : $c"
  say "自拍出图 8081 : $d"
  say "注入代理      : $p"
  say "显存占用      : $(vram_used)"
  hr
  local lan
  lan="$(ip -4 -o addr show scope global 2>/dev/null \
    | awk '$2 !~ /^(lo|docker|br-|veth|virbr|tun|tap|wg)/ {sub("/.*","",$4); print $4; exit}')"
  [ -n "${lan:-}" ] || lan="127.0.0.1"
  say "聊天  http://$lan:$CHAT_PORT/"
  say "出图  http://$lan:$DRAW_PORT/v1/images/generations"
  hr
}

# ============================================================
#  停止
# ============================================================
stop_all() {
  hr
  printf '  正在停止全部服务\n'
  hr

  say "停止自拍出图（45 号）…"
  bash "$DRAW" --stop 2>&1 | sed 's/^/    /' | head -12

  say "停止聊天模型（14 号）…"
  bash "$CHAT" --stop 2>&1 | sed 's/^/    /' | head -8

  # 兜底：清掉可能残留的进程
  pkill -f "sd-server.*--listen-port 8090" 2>/dev/null
  pkill -f "_saya-proxy.py" 2>/dev/null
  pkill -f "llama-server .*--port 8080" 2>/dev/null
  sleep 2
  pkill -9 -f "sd-server.*--listen-port 8090" 2>/dev/null
  pkill -9 -f "_saya-proxy.py" 2>/dev/null
  pkill -9 -f "llama-server .*--port 8080" 2>/dev/null

  sleep 1
  hr
  say "8080 = $(port_busy $CHAT_PORT && echo 仍占用 || echo 0)"
  say "8081 = $(port_busy $DRAW_PORT && echo 仍占用 || echo 0)"
  say "8090 = $(port_busy 8090 && echo 仍占用 || echo 0)"
  say "显存 = $(vram_used)"
  hr
}

# ============================================================
#  启动
# ============================================================
start_chat() {
  if port_busy "$CHAT_PORT"; then
    say "聊天模型已在 8080 运行，跳过启动。"
    return 0
  fi
  if [ ! -f "$CHAT" ]; then
    say "✗ 找不到聊天脚本：$CHAT"
    return 1
  fi

  say "启动聊天模型（14 号 · Gemma 4 12B · 256K 上下文）…"
  # AI_IN_TERMINAL=1 → 让 _ai-run.sh 跳过 konsole，直接后台跑
  AI_IN_TERMINAL=1 setsid nohup bash "$CHAT" >"$CHAT_LOG" 2>&1 &
  local pid=$!
  say "  后台进程 $pid，日志 $CHAT_LOG"

  sleep 3
  if ! kill -0 "$pid" 2>/dev/null && ! port_busy "$CHAT_PORT"; then
    say "  ✗ 启动失败，日志尾部："
    tail -8 "$CHAT_LOG" 2>/dev/null | sed 's/^/    /'
    return 1
  fi

  say "  等待模型加载（12B 权重 + 256K 上下文，通常 40~90 秒）…"
  if wait_http "http://127.0.0.1:$CHAT_PORT/health" 240; then
    say "  ✓ 聊天就绪"
    return 0
  fi
  say "  ✗ 240 秒内没就绪，日志尾部："
  tail -12 "$CHAT_LOG" 2>/dev/null | sed 's/^/    /'
  return 1
}

start_draw() {
  if port_busy "$DRAW_PORT"; then
    say "自拍服务已在 8081 运行，跳过启动。"
    return 0
  fi
  if [ ! -f "$DRAW" ]; then
    say "✗ 找不到自拍脚本：$DRAW"
    return 1
  fi

  say "启动自拍出图（45 号 · Sakura Q4_K_M · 显存预算 ${DRAW_MAXVRAM} GB）…"
  AI_IN_TERMINAL=1 MAXVRAM="$DRAW_MAXVRAM" setsid nohup bash "$DRAW" >"$DRAW_LOG" 2>&1 &
  local pid=$!
  say "  后台进程 $pid，日志 $DRAW_LOG"

  say "  等待服务就绪（权重走内存，通常 2~5 秒）…"
  if wait_http "http://127.0.0.1:$DRAW_PORT/v1/models" 90; then
    say "  ✓ 出图就绪"
    return 0
  fi
  say "  ✗ 90 秒内没就绪，日志尾部："
  tail -12 "$DRAW_LOG" 2>/dev/null | sed 's/^/    /'
  return 1
}

# ============================================================
#  主流程
# ============================================================
MODE="all"
case "${1:-}" in
  --stop|-s)       MODE="stop" ;;
  --status|-st)    MODE="status" ;;
  --chat-only|-c)  MODE="chat" ;;
  --draw-only|-d)  MODE="draw" ;;
  ""|--start)      MODE="all" ;;
  -h|--help)
    sed -n '4,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  *)
    say "未知参数：$1（试试 --help）"
    exit 2
    ;;
esac

case "$MODE" in
  status) show_status; exit 0 ;;
  stop)   stop_all;   exit 0 ;;
esac

hr
printf '  Saya 一键启动\n'
hr

FAIL=0
if [ "$MODE" = "all" ] || [ "$MODE" = "chat" ]; then
  start_chat || FAIL=1
fi
if [ "$MODE" = "all" ] || [ "$MODE" = "draw" ]; then
  start_draw || FAIL=1
fi

echo
show_status

if [ "$FAIL" -ne 0 ]; then
  printf '  ⚠  有服务没起来，日志在 %s\n' "$LOGDIR"
fi

# 双击进来的窗口停住，方便看结果（命令行调用不等）
if [ -t 0 ] && [ -z "${AI_IN_TERMINAL:-}" ]; then
  echo
  read -r -n 1 -s -p "  按任意键关闭窗口…" || true
  echo
fi
