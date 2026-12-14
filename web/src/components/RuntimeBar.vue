<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { NButton, NTag, useMessage } from "naive-ui";
import { api } from "../api";

interface RunningItem { key: string; name: string; kind: string }
const scripts = ref<RunningItem[]>([]);
const models = ref<RunningItem[]>([]);
const stopping = ref(false);
const message = useMessage();
let timer: ReturnType<typeof setInterval> | null = null;

const items = computed(() => [...scripts.value, ...models.value]);
const summary = computed(() => {
  if (!items.value.length) return "当前没有运行或加载中的服务";
  const names = items.value.slice(0, 2).map((item) => item.name).join("、");
  return items.value.length > 2 ? `${names} 等 ${items.value.length} 项` : names;
});

async function refresh(): Promise<void> {
  if (stopping.value) return;
  try {
    const [scriptRows, modelRows] = await Promise.all([api.listModelScripts(), api.listLibraryModels()]);
    scripts.value = scriptRows
      .filter((s) => s.running || s.loading)
      .map((s) => ({ key: `script:${s.path}`, name: s.name, kind: s.kind }));
    models.value = modelRows
      .filter((m) => m.running || m.loading)
      .map((m) => ({ key: `model:${m.name}`, name: m.name, kind: m.effectiveEngine }));
  } catch {
    // 状态栏轮询失败时保留上一轮状态，下一周期自动恢复。
  }
}

async function stopAll(): Promise<void> {
  if (!items.value.length || stopping.value) return;
  stopping.value = true;
  try {
    const [scriptRows, modelRows] = await Promise.all([api.listModelScripts(), api.listLibraryModels()]);
    const jobs: Promise<string>[] = [
      ...scriptRows.filter((s) => s.running || s.loading).map((s) => api.stopModelScript(s.path)),
      ...modelRows.filter((m) => m.running || m.loading).map((m) => api.stopLibraryModel(m.name)),
    ];
    const results = await Promise.allSettled(jobs);
    const failed = results.filter((r): r is PromiseRejectedResult => r.status === "rejected");
    if (failed.length) {
      message.warning(`已提交停止，${failed.length} 项失败：${String(failed[0].reason)}`);
    } else {
      message.success(`已停止 ${results.length} 项服务`);
    }
    scripts.value = [];
    models.value = [];
  } catch (e) {
    message.error("停止失败：" + String(e));
  } finally {
    stopping.value = false;
    await refresh();
  }
}

onMounted(async () => {
  await refresh();
  timer = setInterval(() => void refresh(), 2500);
});
onUnmounted(() => { if (timer) clearInterval(timer); });
</script>

<template>
  <footer class="runtime-bar" aria-label="全局运行状态">
    <span class="pulse" :class="{ active: items.length }"></span>
    <div class="runtime-copy">
      <strong>{{ items.length ? `${items.length} 项服务运行中` : "全部空闲" }}</strong>
      <span :title="summary">{{ summary }}</span>
    </div>
    <n-tag v-if="models.length" size="small" type="info">模型 {{ models.length }}</n-tag>
    <n-tag v-if="scripts.length" size="small">脚本 {{ scripts.length }}</n-tag>
    <n-button size="small" type="error" secondary :disabled="!items.length" :loading="stopping" @click="stopAll">
      ■ 一键停止
    </n-button>
  </footer>
</template>

<style scoped>
.runtime-bar { position: sticky; bottom: 0; z-index: 10; display: flex; align-items: center; gap: 12px; min-height: 58px; padding: 9px 22px; border-top: 1px solid #30323d; background: rgba(20, 20, 27, 0.96); backdrop-filter: blur(12px); }
.pulse { flex: none; width: 8px; height: 8px; border-radius: 50%; background: #555d6e; }
.pulse.active { background: #6ed69a; box-shadow: 0 0 9px rgba(110, 214, 154, 0.55); }
.runtime-copy { display: flex; flex: 1; align-items: baseline; gap: 12px; min-width: 0; }
.runtime-copy strong { flex: none; font-size: 12px; }
.runtime-copy span { min-width: 0; overflow: hidden; color: #8993a7; font-size: 11px; text-overflow: ellipsis; white-space: nowrap; }
@media (max-width: 650px) {
  .runtime-bar { padding-inline: 12px; gap: 8px; }
  .runtime-copy { display: block; }
  .runtime-copy span { display: none; }
}
</style>