<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import {
  NAlert, NButton, NCheckbox, NEmpty, NInput, NProgress, NRadio, NSelect, NSpace, NSpin, NTag,
  useMessage,
} from "naive-ui";
import { api, type HubDownloadResult, type HubDownloadState, type HubFilesResult } from "../api";

const emit = defineEmits<{ imported: [addedNames: string[]] }>();
const message = useMessage();
const source = ref("hf");
const hfMirror = ref(false);
const input = ref("");
const parsing = ref(false);
const starting = ref(false);
const cancelling = ref(false);
const cleaning = ref(false);
const picking = ref(false);
const hub = ref<HubFilesResult | null>(null);
const selectedModel = ref("");
const selectedVision = ref("");
const destDir = ref("");
const fileFilter = ref("");
const errorText = ref("");
const state = ref<HubDownloadState>({
  active: false, fileIdx: 0, totalFiles: 0, currentName: "", currentDone: 0, currentTotal: 0,
  totalDone: 0, totalAll: 0, speedBps: 0, result: null,
});
let timer: ReturnType<typeof setInterval> | null = null;
let observedActive = false;
let polling = false;
let pollErrorShown = false;

const sourceOptions = [
  { label: "Hugging Face", value: "hf" },
  { label: "ModelScope", value: "ms" },
];
const busy = computed(() => parsing.value || starting.value || state.value.active);
const modelFiles = computed(() => {
  const query = fileFilter.value.trim().toLocaleLowerCase();
  return (hub.value?.files ?? []).filter((file) => !file.isVision)
    .filter((file) => !query || `${file.name}\n${file.path}`.toLocaleLowerCase().includes(query));
});
const visionOptions = computed(() => {
  const query = fileFilter.value.trim().toLocaleLowerCase();
  const files = (hub.value?.files ?? []).filter((file) => file.isVision)
    .filter((file) => !query || `${file.name}\n${file.path}`.toLocaleLowerCase().includes(query));
  return [
    { label: "不下载视觉文件", value: "" },
    ...files.map((file) => ({ label: `${file.name} · ${formatBytes(file.size)}`, value: file.path })),
  ];
});
const progress = computed(() => state.value.totalAll > 0
  ? Math.min(100, Math.max(0, state.value.totalDone / state.value.totalAll * 100))
  : 0);

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  return `${(bytes / 1024 ** index).toFixed(index === 0 ? 0 : index >= 3 ? 2 : 1)} ${units[index]}`;
}

function formatEta(seconds?: number): string {
  if (seconds === undefined || !Number.isFinite(seconds) || seconds < 0) return "未知";
  const total = Math.ceil(seconds);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total % 3600 / 60);
  const secs = total % 60;
  return hours ? `${hours} 小时 ${minutes} 分` : minutes ? `${minutes} 分 ${secs} 秒` : `${secs} 秒`;
}

function chooseModel(path: string, checked: boolean): void {
  if (checked && !busy.value) selectedModel.value = path;
}

function handleResult(result: HubDownloadResult): void {
  if (result.addedNames.length) {
    message.success(result.message || `已下载并入库 ${result.addedNames.length} 个模型`);
    emit("imported", result.addedNames);
  } else {
    message.info(result.message || "下载完成，没有新增模型");
  }
}

async function pollState(): Promise<void> {
  if (polling) return;
  polling = true;
  try {
    const next = await api.getHubDownloadState();
    const finished = observedActive && !next.active;
    state.value = next;
    observedActive = next.active;
    pollErrorShown = false;
    if (finished && next.result) handleResult(next.result);
  } catch (e) {
    if (!pollErrorShown) {
      errorText.value = String(e);
      pollErrorShown = true;
    }
    if (observedActive) {
      observedActive = false;
      state.value.active = false;
    }
  } finally {
    polling = false;
  }
}

async function resolveFiles(): Promise<void> {
  if (!input.value.trim() || busy.value) return;
  parsing.value = true;
  errorText.value = "";
  try {
    const result = await api.fetchHubFiles(input.value.trim(), source.value, hfMirror.value);
    hub.value = result;
    selectedModel.value = result.selectedModel;
    selectedVision.value = result.selectedVision;
    destDir.value = result.defaultDir;
    if (!result.files.length) message.warning("仓库中没有可下载的 GGUF 文件");
  } catch (e) {
    errorText.value = String(e);
  } finally {
    parsing.value = false;
  }
}

async function pickDirectory(): Promise<void> {
  if (busy.value || picking.value) return;
  picking.value = true;
  try {
    const path = await api.pickHubDownloadDirectory();
    if (path) destDir.value = path;
  } catch (e) {
    errorText.value = String(e);
  } finally {
    picking.value = false;
  }
}

async function startDownload(): Promise<void> {
  if ((!selectedModel.value && !selectedVision.value) || !destDir.value.trim() || busy.value) return;
  starting.value = true;
  errorText.value = "";
  state.value.result = null;
  try {
    await api.startHubDownload(selectedModel.value, selectedVision.value, destDir.value.trim());
    state.value.active = true;
    observedActive = true;
    await pollState();
  } catch (e) {
    errorText.value = String(e);
    observedActive = false;
    state.value.active = false;
  } finally {
    starting.value = false;
  }
}

async function cancelDownload(): Promise<void> {
  if (!state.value.active || cancelling.value) return;
  cancelling.value = true;
  errorText.value = "";
  try {
    await api.cancelHubDownload();
    message.info("已请求取消下载");
    await pollState();
  } catch (e) {
    errorText.value = String(e);
  } finally {
    cancelling.value = false;
  }
}

async function cleanPartFiles(): Promise<void> {
  if (!destDir.value.trim() || busy.value || cleaning.value) return;
  cleaning.value = true;
  errorText.value = "";
  try {
    const result = await api.cleanHubPartFiles(destDir.value.trim());
    message.success(typeof result === "string"
      ? result
      : `已清理 ${result.count} 个残留文件，释放 ${formatBytes(result.bytes)}`);
  } catch (e) {
    errorText.value = String(e);
  } finally {
    cleaning.value = false;
  }
}

onMounted(() => {
  void pollState();
  timer = setInterval(() => { void pollState(); }, 500);
});
onUnmounted(() => {
  if (timer) clearInterval(timer);
});
</script>

<template>
  <section class="hub-panel" aria-label="模型在线下载">
    <div class="hub-heading">
      <div>
        <h3>在线下载</h3>
        <p>从 Hugging Face / ModelScope 下载 GGUF，完成后自动加入模型库</p>
      </div>
      <n-tag v-if="state.active" size="small" type="warning">下载中</n-tag>
      <n-tag v-else-if="hub" size="small" type="info">{{ hub.repoId }}</n-tag>
    </div>

    <n-space size="small" wrap class="source-row">
      <n-select v-model:value="source" :options="sourceOptions" :disabled="busy" class="source-select" size="small" />
      <n-checkbox v-if="source === 'hf'" v-model:checked="hfMirror" :disabled="busy" size="small">使用 HF-Mirror</n-checkbox>
    </n-space>

    <div class="resolve-row">
      <n-input
        v-model:value="input"
        :disabled="busy"
        clearable
        placeholder="owner/repo、仓库链接或 .gguf 直链"
        @keyup.enter="resolveFiles"
      />
      <n-button type="primary" :loading="parsing" :disabled="!input.trim() || state.active || starting" @click="resolveFiles">解析文件</n-button>
    </div>

    <div class="directory-row">
      <n-input v-model:value="destDir" :disabled="busy" placeholder="保存目录（必填）" />
      <n-button :loading="picking" :disabled="busy" @click="pickDirectory">浏览…</n-button>
      <n-button :loading="cleaning" :disabled="busy || !destDir.trim()" @click="cleanPartFiles">清理残留</n-button>
    </div>

    <n-spin :show="parsing">
      <div v-if="hub" class="files-area">
        <div class="files-heading">
          <strong>{{ hub.label || hub.repoId }}</strong>
          <span>{{ hub.files.length }} 个文件</span>
        </div>
        <n-input v-model:value="fileFilter" size="small" clearable placeholder="筛选主模型或视觉文件" class="file-filter" />

        <div class="selection-grid">
          <div class="model-selection">
            <div class="selection-title">
              <span>主模型（单选，分片自动整组下载）</span>
              <n-button v-if="selectedModel" size="tiny" quaternary :disabled="busy" @click="selectedModel = ''">不下载主模型</n-button>
            </div>
            <n-empty v-if="!modelFiles.length" size="small" description="没有匹配的主模型" />
            <div v-else class="file-list">
              <label v-for="file in modelFiles" :key="file.path" class="file-item" :class="{ chosen: selectedModel === file.path }">
                <n-radio :checked="selectedModel === file.path" :disabled="busy" @update:checked="chooseModel(file.path, $event)" />
                <span class="file-copy">
                  <strong :title="file.path">{{ file.name }}</strong>
                  <small>{{ formatBytes(file.size) }} · 整组 {{ formatBytes(file.groupSize) }}<template v-if="file.shardTotal"> · {{ file.shardTotal }} 个分片</template></small>
                </span>
              </label>
            </div>
          </div>
          <div class="vision-selection">
            <div class="selection-title">视觉文件（可选）</div>
            <n-select v-model:value="selectedVision" :options="visionOptions" :disabled="busy" size="small" />
            <p>仅视觉模型需要 mmproj；普通模型请选择“不下载视觉文件”。</p>
          </div>
        </div>
      </div>
    </n-spin>

    <div v-if="state.active || state.result" class="download-status">
      <div class="status-line">
        <strong>{{ state.active ? `文件 ${state.fileIdx} / ${state.totalFiles}` : "下载结果" }}</strong>
        <span v-if="state.active">{{ formatBytes(state.totalDone) }} / {{ formatBytes(state.totalAll) }}</span>
      </div>
      <div v-if="state.active" class="current-file" :title="state.currentName">
        {{ state.currentName || "正在准备下载…" }}
        <span v-if="state.currentTotal">（{{ formatBytes(state.currentDone) }} / {{ formatBytes(state.currentTotal) }}）</span>
      </div>
      <n-progress v-if="state.active" type="line" :percentage="progress" :show-indicator="true" processing />
      <div v-if="state.active" class="transfer-meta">
        <span>{{ formatBytes(state.speedBps) }}/s</span>
        <span>预计剩余 {{ formatEta(state.etaSecs) }}</span>
      </div>
      <n-alert v-if="state.result" :type="state.result.addedNames.length ? 'success' : 'info'" :show-icon="false" class="result-alert">
        {{ state.result.message }}
        <div class="result-detail">扫描 {{ state.result.scanned }} 个，新增 {{ state.result.addedNames.length }} 个，重复 {{ state.result.duplicates }} 个。</div>
      </n-alert>
    </div>

    <n-alert v-if="errorText" type="error" closable class="error-alert" @close="errorText = ''">{{ errorText }}</n-alert>
    <div class="actions">
      <n-button
        type="primary"
        :loading="starting"
        :disabled="!hub || (!selectedModel && !selectedVision) || !destDir.trim() || parsing || state.active"
        @click="startDownload"
      >开始下载并入库</n-button>
      <n-button v-if="state.active" type="error" secondary :loading="cancelling" @click="cancelDownload">取消下载</n-button>
      <span v-if="state.active" class="background-hint">关闭此面板不会中断后台下载</span>
    </div>
  </section>
</template>

<style scoped>
.hub-panel { margin-bottom: 14px; padding: 16px; border: 1px solid #31415a; border-radius: 12px; background: #141a24; }
.hub-heading, .files-heading, .status-line, .transfer-meta { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
.hub-heading h3 { margin: 0 0 4px; font-size: 16px; }
.hub-heading p, .vision-selection p { margin: 0; color: #8490a4; font-size: 11px; }
.source-row { margin-top: 14px; }
.source-select { width: 160px; }
.resolve-row, .directory-row { display: flex; gap: 8px; margin-top: 10px; }
.files-area { margin-top: 14px; padding-top: 13px; border-top: 1px solid #283142; }
.files-heading { color: #d5deed; font-size: 12px; }
.files-heading span { color: #7f8b9f; font-size: 11px; }
.file-filter { margin: 10px 0; }
.selection-grid { display: grid; grid-template-columns: minmax(0, 1.5fr) minmax(220px, 1fr); gap: 14px; }
.model-selection, .vision-selection { min-width: 0; padding: 11px; border: 1px solid #293244; border-radius: 9px; background: #11161e; }
.selection-title { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-bottom: 9px; color: #91b7ed; font-size: 11px; }
.file-list { display: flex; flex-direction: column; gap: 6px; max-height: 220px; overflow: auto; }
.file-item { display: flex; align-items: center; gap: 8px; padding: 8px; border: 1px solid transparent; border-radius: 7px; cursor: pointer; }
.file-item:hover { background: #192231; }
.file-item.chosen { border-color: #456a9f; background: #1b283b; }
.file-copy { min-width: 0; }
.file-copy strong, .file-copy small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.file-copy strong { color: #d6dfed; font-size: 12px; font-weight: 500; }
.file-copy small { margin-top: 4px; color: #7f8b9f; font-size: 10px; }
.vision-selection p { margin-top: 9px; line-height: 1.6; }
.download-status { margin-top: 14px; padding: 12px; border-radius: 9px; background: #10151d; }
.status-line { color: #cdd8e8; font-size: 12px; }
.status-line span, .transfer-meta { color: #8491a6; font-size: 11px; }
.current-file { margin: 8px 0; overflow: hidden; color: #9eacc0; font-size: 11px; text-overflow: ellipsis; white-space: nowrap; }
.transfer-meta { margin-top: 5px; }
.result-alert, .error-alert { margin-top: 12px; }
.result-detail { margin-top: 4px; opacity: .8; font-size: 11px; }
.actions { display: flex; align-items: center; gap: 9px; margin-top: 14px; }
.background-hint { color: #7e8b9e; font-size: 11px; }
@media (max-width: 700px) {
  .selection-grid { grid-template-columns: 1fr; }
  .resolve-row, .directory-row { flex-wrap: wrap; }
  .resolve-row .n-input, .directory-row .n-input { flex-basis: 100%; }
}
</style>
