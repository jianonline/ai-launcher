<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from "vue";
import { NCard, NButton, NInput, NSelect } from "naive-ui";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api } from "../api";

interface LogLine {
  level: 0 | 1 | 2; // 0 全部 / 1 WARN+ / 2 ERROR
  html: string;
}

const props = withDefaults(defineProps<{ initialPath?: string }>(), { initialPath: "" });
const path = ref(props.initialPath);
const lines = ref<LogLine[]>([]);
const streaming = ref(false);
const streamCount = ref(0);
const level = ref<0 | 1 | 2>(0);
const keyword = ref("");
const status = ref("");

let streamId: number | null = null;
let unlisten: UnlistenFn | null = null;
const logBox = ref<HTMLElement | null>(null);

watch(() => props.initialPath, async (value) => {
  if (!value || value === path.value) return;
  if (streamId !== null) await stopStream();
  path.value = value;
  lines.value = [];
  await readTail();
});

const levelOptions = [
  { label: "全部", value: 0 },
  { label: "WARN+", value: 1 },
  { label: "ERROR", value: 2 },
];

// ANSI SGR -> HTML。支持 0 重置与 30-37/90-97 前景；其余 CSI 序列剔除。
const ANSI_COLORS: Record<string, string> = {
  "30": "#5c6370", "31": "#e06c75", "32": "#7de29a", "33": "#e2c97d",
  "34": "#61afef", "35": "#c678dd", "36": "#56b6c2", "37": "#d8dce6",
  "90": "#7a8194", "91": "#ff8a94", "92": "#a5f0b8", "93": "#f5e08a",
  "94": "#8ec5ff", "95": "#e0a8f0", "96": "#7fd8e8", "97": "#ffffff",
};

function ansiToHtml(raw: string): string {
  let out = "";
  let color: string | null = null;
  let rest = raw;
  for (;;) {
    const idx = rest.indexOf("\x1b[");
    if (idx < 0) break;
    out += esc(rest.slice(0, idx));
    const end = rest.indexOf("m", idx + 2);
    if (end < 0) break; // 半截序列，丢弃
    const codes = rest.slice(idx + 2, end);
    for (const c of codes.split(";")) {
      if (c === "0" || c === "") color = null;
      else if (ANSI_COLORS[c]) color = ANSI_COLORS[c];
    }
    rest = rest.slice(end + 1);
  }
  out += esc(rest);
  return color ? `<span style="color:${color}">${out}</span>` : out;
}

function esc(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function lineLevel(raw: string): 0 | 1 | 2 {
  const low = raw.toLowerCase();
  if (low.includes("[error]") || low.includes("error") || low.includes("panic")) return 2;
  if (low.includes("[warn]") || low.includes("warn")) return 1;
  return 0;
}

function pushLine(raw: string): void {
  lines.value.push({ level: lineLevel(raw), html: ansiToHtml(raw) });
  if (lines.value.length > 5000) lines.value.splice(0, lines.value.length - 5000);
}

const visible = computed<LogLine[]>(() =>
  lines.value.filter((l) => l.level >= level.value)
);

function markKeyword(html: string): string {
  const kw = keyword.value.trim();
  if (!kw) return html;
  // 只在文本节点里替换太重；直接对已转义 html 做字面替换（关键词先转义）
  const safe = kw.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  return html.split(safe).join(`<mark>${safe}</mark>`);
}

async function scrollBottom(): Promise<void> {
  await nextTick();
  if (logBox.value) logBox.value.scrollTop = logBox.value.scrollHeight;
}

async function readTail(): Promise<void> {
  const p = path.value.trim();
  if (!p) return;
  try {
    const tail = await api.readLogTail(p, 200);
    lines.value = tail.map((l) => ({ level: lineLevel(l), html: ansiToHtml(l) }));
    status.value = `已读 ${tail.length} 行`;
    void scrollBottom();
  } catch (e) {
    status.value = "读取失败：" + String(e);
  }
}

async function startStream(): Promise<void> {
  const p = path.value.trim();
  if (!p) return;
  try {
    if (!unlisten) {
      unlisten = await listen<{ stream: number; line: string }>("log-line", (ev) => {
        // 只收当前 stream 的行，旧流退出前的尾部事件不混入新日志
        if (ev.payload.stream !== streamId) return;
        pushLine(ev.payload.line);
        streamCount.value += 1;
        void scrollBottom();
      });
    }
    streamId = await api.startLogStream(p);
    streamCount.value = 0;
    streaming.value = true;
    status.value = `监听中（stream #${streamId}）`;
    void scrollBottom();
  } catch (e) {
    status.value = "监听失败：" + String(e);
  }
}

async function stopStream(): Promise<void> {
  if (streamId !== null) {
    await api.stopLogStream(streamId);
    status.value = `已停止（共收到 ${streamCount.value} 行）`;
  }
  streamId = null;
  streaming.value = false;
}

onUnmounted(() => {
  if (streamId !== null) void api.stopLogStream(streamId);
  unlisten?.();
  unlisten = null;
});
</script>

<template>
  <n-card title="运行日志" size="small">
    <template #header-extra>
      <span class="muted">{{ status }}</span>
    </template>
    <div class="toolbar">
      <n-input v-model:value="path" size="small" placeholder="日志文件路径" class="path" :disabled="streaming" @keyup.enter="readTail" />
      <n-button size="small" :disabled="streaming" @click="readTail">读尾部 200 行</n-button>
      <n-button size="small" type="primary" :disabled="streaming" @click="startStream">开始监听</n-button>
      <n-button size="small" type="error" :disabled="!streaming" @click="stopStream">停止</n-button>
      <n-select v-model:value="level" size="small" :options="levelOptions" class="level" />
      <n-input v-model:value="keyword" size="small" placeholder="关键词" class="kw" />
    </div>
    <div ref="logBox" class="box">
      <div v-for="(l, i) in visible" :key="i" class="line" v-html="markKeyword(l.html)"></div>
      <div v-if="visible.length === 0" class="line muted">（空）填日志路径后读尾部或开始监听</div>
    </div>
  </n-card>
</template>

<style scoped>
.muted { color: #8a92a6; font-size: 12px; }
.toolbar { display: flex; gap: 8px; margin-bottom: 8px; flex-wrap: wrap; }
.path { flex: 1; min-width: 240px; }
.level { width: 110px; }
.kw { width: 180px; }
.box { background: #0c0e12; border: 1px solid #262b36; border-radius: 8px; padding: 8px 12px; height: 320px; overflow: auto; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; line-height: 1.55; white-space: pre-wrap; word-break: break-all; }
.line mark { background: #6b5a1d; color: inherit; border-radius: 2px; }
</style>
