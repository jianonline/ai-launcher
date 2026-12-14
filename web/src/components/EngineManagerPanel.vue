<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import {
  NAlert, NButton, NCard, NEmpty, NGrid, NGi, NPopconfirm, NProgress,
  NSpace, NSpin, NTag, useMessage,
} from "naive-ui";
import {
  api,
  type EngineManagementItem,
  type EngineManagementState,
  type LlamaVersionItem,
} from "../api";

const message = useMessage();
const state = ref<EngineManagementState | null>(null);
const loading = ref(true);
const loadError = ref("");
const actionKind = ref("");
const actionPath = ref("");
let timer: ReturnType<typeof setInterval> | null = null;
let requestInFlight = false;
let requestSequence = 0;
let disposed = false;
let observedRunning = false;

const engines = computed(() => state.value?.engines ?? []);
const versions = computed(() => state.value?.llamaVersions ?? []);
const job = computed(() => state.value?.job ?? null);
const running = computed(() => job.value?.running ?? false);
const busy = computed(() => running.value || Boolean(actionKind.value || actionPath.value));

function engine(kind: string): EngineManagementItem | undefined {
  return engines.value.find((item) => item.kind === kind);
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  return `${(bytes / 1024 ** index).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

function progressPct(value: number): number {
  return Math.min(100, Math.max(0, Number.isFinite(value) ? value : 0));
}

async function refreshState(showSpinner = false): Promise<void> {
  if (disposed || requestInFlight) return;
  requestInFlight = true;
  const sequence = ++requestSequence;
  if (showSpinner) loading.value = true;
  loadError.value = "";
  try {
    const next = await api.getEngineManagementState();
    if (disposed || sequence !== requestSequence) return;
    const completed = observedRunning && !next.job.running && next.job.done;
    state.value = next;
    observedRunning = next.job.running;
    if (completed) {
      if (next.job.ok) message.success(`引擎任务完成${next.job.version ? `：${next.job.version}` : ""}`);
      else message.error(next.job.detail || "引擎任务失败");
    }
  } catch (e) {
    if (!disposed && sequence === requestSequence) loadError.value = String(e);
  } finally {
    if (sequence === requestSequence) {
      requestInFlight = false;
      loading.value = false;
    }
  }
}

async function startUpdate(kind: string): Promise<void> {
  if (busy.value) return;
  actionKind.value = kind;
  loadError.value = "";
  try {
    await api.startEngineUpdate(kind);
    observedRunning = true;
    message.info(kind === "llama" ? "已开始检查并更新 llama.cpp" : "已开始检查并更新 Strata");
    await refreshState();
  } catch (e) {
    message.error(String(e));
    observedRunning = false;
  } finally {
    actionKind.value = "";
  }
}

async function clearJob(): Promise<void> {
  if (running.value || actionKind.value) return;
  actionKind.value = "clear";
  try {
    await api.clearEngineJob();
    await refreshState();
  } catch (e) {
    message.error(String(e));
  } finally {
    actionKind.value = "";
  }
}

async function switchVersion(version: LlamaVersionItem): Promise<void> {
  if (busy.value || version.active) return;
  actionPath.value = version.path;
  try {
    await api.switchLlamaVersion(version.path);
    message.success(`已切换到 ${version.tag || version.slotName}`);
    await refreshState();
  } catch (e) {
    message.error(String(e));
  } finally {
    actionPath.value = "";
  }
}

async function deleteVersion(version: LlamaVersionItem): Promise<void> {
  if (busy.value) return;
  actionPath.value = version.path;
  try {
    await api.deleteLlamaVersion(version.path);
    message.success(`已删除 ${version.tag || version.slotName}`);
    await refreshState();
  } catch (e) {
    message.error(String(e));
  } finally {
    actionPath.value = "";
  }
}

async function openDirectory(kind: string): Promise<void> {
  if (busy.value) return;
  actionKind.value = `open:${kind}`;
  try {
    await api.openEngineDirectory(kind);
  } catch (e) {
    message.error(String(e));
  } finally {
    actionKind.value = "";
  }
}

onMounted(() => {
  void refreshState(true);
  timer = setInterval(() => {
    if (running.value && !requestInFlight) void refreshState();
  }, 1500);
});

onUnmounted(() => {
  disposed = true;
  requestSequence += 1;
  if (timer) clearInterval(timer);
  timer = null;
});
</script>

<template>
  <section class="engine-manager" aria-label="引擎管理">
    <div class="engine-heading">
      <div>
        <h2>引擎管理</h2>
        <p>检查更新、切换 llama.cpp 版本，并查看各引擎安装状态</p>
      </div>
      <n-button :loading="loading" :disabled="busy" @click="refreshState(true)">刷新</n-button>
    </div>

    <n-alert v-if="loadError" type="error" closable class="section-gap" @close="loadError = ''">
      {{ loadError }}
    </n-alert>

    <n-card v-if="job && (job.running || job.done)" size="small" class="section-gap job-card">
      <div class="job-heading">
        <strong>{{ job.running ? "引擎任务进行中" : job.ok ? "引擎任务已完成" : "引擎任务失败" }}</strong>
        <n-tag size="small" :type="job.running ? 'warning' : job.ok ? 'success' : 'error'">
          {{ job.kind || "引擎" }}
        </n-tag>
      </div>
      <n-progress
        v-if="job.running"
        type="line"
        :percentage="progressPct(job.pct)"
        :status="job.pct >= 100 ? 'success' : 'default'"
        processing
      />
      <div class="job-detail">
        <span v-if="job.phase">{{ job.phase }}</span>
        <span>{{ job.detail || (job.running ? "正在准备…" : "") }}</span>
      </div>
      <div v-if="job.done && (job.version || job.newPath)" class="job-result">
        <span v-if="job.version">版本：{{ job.version }}</span>
        <span v-if="job.newPath" class="path-text">{{ job.newPath }}</span>
      </div>
      <n-button v-if="job.done" size="small" :loading="actionKind === 'clear'" @click="clearJob">清除任务</n-button>
    </n-card>

    <n-spin :show="loading && !state">
      <n-grid :x-gap="14" :y-gap="14" cols="1 l:2" responsive="screen">
        <n-gi v-for="kind in ['llama', 'strata']" :key="kind">
          <n-card size="small" class="engine-card">
            <template #header>{{ kind === 'llama' ? 'llama.cpp' : 'Strata' }}</template>
            <template #header-extra>
              <n-tag size="small" :type="engine(kind)?.valid ? 'success' : 'warning'">
                {{ engine(kind)?.valid ? "可用" : "未就绪" }}
              </n-tag>
            </template>
            <div class="engine-meta">
              <span>版本</span><strong>{{ engine(kind)?.version || "未知" }}</strong>
              <span>路径</span><span class="path-text">{{ engine(kind)?.resolvedPath || engine(kind)?.path || "未配置" }}</span>
            </div>
            <p class="engine-message">{{ engine(kind)?.message || "正在读取引擎状态…" }}</p>
            <n-alert v-if="kind === 'llama' && engine(kind) && !engine(kind)!.cudaReady" type="warning" :show-icon="false" class="cuda-warning">
              当前 CUDA 版缺少运行库 DLL，llama.cpp 可能退回 CPU；检查更新可自动补齐。
            </n-alert>
            <n-space size="small" wrap>
              <n-button
                type="primary"
                :loading="actionKind === kind"
                :disabled="busy"
                @click="startUpdate(kind)"
              >检查并更新</n-button>
              <n-button :loading="actionKind === `open:${kind}`" :disabled="busy" @click="openDirectory(kind)">打开目录</n-button>
            </n-space>
          </n-card>
        </n-gi>
      </n-grid>

      <n-card title="llama.cpp 版本" size="small" class="section-gap versions-card">
        <template #header-extra><span class="muted">切换后立即作为当前启动版本</span></template>
        <n-empty v-if="!versions.length" size="small" description="暂无已下载的 llama.cpp 版本" />
        <div v-else class="version-list">
          <div class="version-row version-header">
            <span>槽位 / 版本</span><span>大小</span><span>状态</span><span>操作</span>
          </div>
          <div v-for="version in versions" :key="version.path" class="version-row" :class="{ active: version.active }">
            <div class="version-name">
              <strong>{{ version.slotName }}</strong>
              <span>{{ version.tag || "未知版本" }}<template v-if="version.isLegacy"> · 旧版</template></span>
              <small class="path-text" :title="version.path">{{ version.path }}</small>
            </div>
            <span class="version-size">{{ formatBytes(version.sizeBytes) }}</span>
            <n-tag size="small" :type="version.active ? 'success' : 'default'">
              {{ version.active ? "当前使用" : "可切换" }}
            </n-tag>
            <n-space size="small" :wrap="false">
              <n-button
                size="small"
                :disabled="busy || version.active"
                :loading="actionPath === version.path"
                @click="switchVersion(version)"
              >切换</n-button>
              <n-popconfirm :disabled="busy" @positive-click="deleteVersion(version)">
                <template #trigger>
                  <n-button size="small" type="error" secondary :disabled="busy">删除</n-button>
                </template>
                确定删除 {{ version.tag || version.slotName }}？此操作不可撤销。
              </n-popconfirm>
            </n-space>
          </div>
        </div>
      </n-card>

      <n-grid :x-gap="14" :y-gap="14" cols="1 l:2" responsive="screen" class="section-gap">
        <n-gi v-for="item in [{ kind: 'sd', name: 'sd.cpp' }, { kind: 'comfy', name: 'ComfyUI' }]" :key="item.kind">
          <n-card :title="item.name" size="small" class="engine-card readonly-card">
            <template #header-extra>
              <n-tag size="small" :type="engine(item.kind)?.valid ? 'success' : 'warning'">
                {{ engine(item.kind)?.valid ? "可用" : "未就绪" }}
              </n-tag>
            </template>
            <div class="engine-meta">
              <span>版本</span><strong>{{ engine(item.kind)?.version || "未知" }}</strong>
              <span>路径</span><span class="path-text">{{ engine(item.kind)?.resolvedPath || engine(item.kind)?.path || "未配置" }}</span>
            </div>
            <p class="engine-message">{{ engine(item.kind)?.message }}</p>
            <n-alert type="info" :show-icon="false">此引擎为只读状态，请前往“设置 → 引擎”修改路径。</n-alert>
          </n-card>
        </n-gi>
      </n-grid>
    </n-spin>
  </section>
</template>

<style scoped>
.engine-heading, .job-heading, .job-detail, .job-result { display: flex; align-items: center; gap: 12px; }
.engine-heading { justify-content: space-between; margin-bottom: 14px; }
.engine-heading h2 { margin: 0 0 5px; font-size: 20px; }
.engine-heading p { margin: 0; color: #858da0; font-size: 12px; }
.section-gap { margin-top: 14px; }
.engine-heading + .section-gap { margin-top: 0; margin-bottom: 14px; }
.engine-card { height: 100%; }
.engine-meta { display: grid; grid-template-columns: 48px minmax(0, 1fr); gap: 10px 12px; margin-bottom: 12px; font-size: 12px; }
.engine-meta > span:first-child, .engine-meta > span:nth-child(3) { color: #858da0; }
.path-text { overflow-wrap: anywhere; word-break: break-all; color: #a3adbf; }
.engine-message { min-height: 18px; margin: 0 0 14px; color: #8e96a9; font-size: 12px; line-height: 1.5; }
.cuda-warning { margin: -2px 0 14px; }
.job-card { border-color: #3b4b64; }
.job-heading { justify-content: space-between; margin-bottom: 12px; }
.job-detail { justify-content: space-between; margin: 8px 0 12px; color: #8f9bb0; font-size: 12px; }
.job-result { align-items: flex-start; flex-direction: column; gap: 4px; margin-bottom: 12px; font-size: 12px; }
.muted { color: #858da0; font-size: 11px; }
.version-list { overflow-x: auto; }
.version-row { min-width: 650px; display: grid; grid-template-columns: minmax(260px, 1fr) 90px 90px 140px; align-items: center; gap: 12px; padding: 10px 8px; border-bottom: 1px solid #292933; }
.version-row:last-child { border-bottom: 0; }
.version-row.active { border-radius: 7px; background: #17251f; }
.version-header { padding-block: 4px 9px; color: #7f899d; font-size: 11px; }
.version-name { min-width: 0; }
.version-name strong { margin-right: 9px; color: #d8e1ef; font-size: 12px; }
.version-name > span { color: #a8b4c7; font-size: 12px; }
.version-name small { display: block; margin-top: 4px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 10px; }
.version-size { color: #99a5b8; font-size: 12px; }
.readonly-card :deep(.n-alert) { margin-top: 4px; }
@media (max-width: 720px) {
  .engine-heading { align-items: flex-start; }
  .engine-heading p { max-width: 250px; }
  .job-detail { align-items: flex-start; flex-direction: column; gap: 4px; }
}
</style>
