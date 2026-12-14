<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { NCard, NButton, NTag, NSpace } from "naive-ui";
import * as echarts from "echarts";
import { api } from "../api";

const running = ref(true);
const latest = ref({ vram: "-", temp: "-", util: "-" });

const MAX_POINTS = 120;
const labels: string[] = [];
const vramSeries: (number | null)[] = [];
const tempSeries: (number | null)[] = [];
const utilSeries: (number | null)[] = [];

let chart: echarts.ECharts | null = null;
let timer: ReturnType<typeof setInterval> | null = null;
let el: HTMLElement | null = null;
let observer: ResizeObserver | null = null;
let sampling = false;

// '12.3 GiB / 16.0 GiB' -> 12595（MB）；'819 MB' -> 819；'-' -> null
function parseMb(raw: string): number | null {
  const m = raw.match(/([\d.]+)\s*(GiB|GB|MB)/i);
  if (!m) return null;
  const v = parseFloat(m[1]);
  if (Number.isNaN(v)) return null;
  if (/gi?b/i.test(m[2])) return Math.round(v * 1024);
  return Math.round(v);
}

// '65 C' -> 65；'87 %' -> 87；'-' -> null
function parseNum(raw: string): number | null {
  const m = raw.match(/[\d.]+/);
  if (!m) return null;
  const v = parseFloat(m[0]);
  return Number.isNaN(v) ? null : v;
}

function option(): echarts.EChartsOption {
  return {
    animation: false,
    grid: { left: 46, right: 40, top: 26, bottom: 22 },
    legend: { textStyle: { color: "#8a92a6", fontSize: 11 }, top: 0 },
    tooltip: { trigger: "axis" },
    xAxis: { type: "category", data: labels, axisLabel: { color: "#8a92a6" } },
    yAxis: [
      { type: "value", name: "MB", axisLabel: { color: "#8a92a6" }, splitLine: { lineStyle: { color: "#22262f" } } },
      { type: "value", name: "C/%", min: 0, max: 100, axisLabel: { color: "#8a92a6" }, splitLine: { show: false } },
    ],
    series: [
      { name: "显存已用(MB)", type: "line", showSymbol: false, data: vramSeries, yAxisIndex: 0, lineStyle: { color: "#4f8ef7" }, itemStyle: { color: "#4f8ef7" } },
      { name: "温度(C)", type: "line", showSymbol: false, data: tempSeries, yAxisIndex: 1, lineStyle: { color: "#e2a07d" }, itemStyle: { color: "#e2a07d" } },
      { name: "占用(%)", type: "line", showSymbol: false, data: utilSeries, yAxisIndex: 1, lineStyle: { color: "#7de29a" }, itemStyle: { color: "#7de29a" } },
    ],
  };
}

async function sample(): Promise<void> {
  if (sampling) return; // 上一轮探测还没回来时不叠加
  sampling = true;
  try {
    const pairs = await api.systemStatus();
    const map = new Map(pairs);
    const vram = map.get("vram") ?? "-";
    const temp = map.get("temp") ?? "-";
    const util = map.get("util") ?? "-";
    latest.value = { vram, temp, util };

    labels.push(new Date().toLocaleTimeString("zh-CN", { hour12: false }));
    vramSeries.push(parseMb(vram));
    tempSeries.push(parseNum(temp));
    utilSeries.push(parseNum(util));
    if (labels.length > MAX_POINTS) {
      labels.shift();
      vramSeries.shift();
      tempSeries.shift();
      utilSeries.shift();
    }
    chart?.setOption({ xAxis: { data: labels }, series: [
      { data: vramSeries }, { data: tempSeries }, { data: utilSeries },
    ] });
  } catch {
    // 探测失败一轮不算事，下一轮再试
  } finally {
    sampling = false;
  }
}

function start(): void {
  if (timer) return;
  running.value = true;
  void sample();
  timer = setInterval(() => { void sample(); }, 1000);
}

function stop(): void {
  if (timer) {
    clearInterval(timer);
    timer = null;
  }
  running.value = false;
}

onMounted(() => {
  el = document.getElementById("telemetry-chart");
  if (el) {
    chart = echarts.init(el);
    chart.setOption(option());
    // 面板在 v-show 容器里：隐藏时 init 会得到 0 宽画布，切回也不触发 window resize。
    // 用 ResizeObserver 盯容器，宽度从 0 恢复或窗口缩放时自动重排。
    observer = new ResizeObserver(() => { chart?.resize(); });
    observer.observe(el);
  }
  start();
});

onUnmounted(() => {
  stop();
  observer?.disconnect();
  observer = null;
  chart?.dispose();
  chart = null;
});
</script>

<template>
  <n-card title="系统遥测" size="small">
    <template #header-extra>
      <n-button size="tiny" @click="running ? stop() : start()">{{ running ? "暂停" : "继续" }}</n-button>
    </template>
    <div id="telemetry-chart" class="chart"></div>
    <n-space size="small" style="margin-top: 8px">
      <n-tag size="small" type="info">显存 {{ latest.vram }}</n-tag>
      <n-tag size="small" type="warning">温度 {{ latest.temp }}</n-tag>
      <n-tag size="small" type="success">占用 {{ latest.util }}</n-tag>
    </n-space>
  </n-card>
</template>

<style scoped>
.chart { width: 100%; height: 240px; }
</style>
