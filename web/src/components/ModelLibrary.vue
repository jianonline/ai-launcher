<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import {
  NAlert, NButton, NCard, NCheckbox, NEmpty, NForm, NFormItem, NInput, NModal, NPopconfirm, NSelect, NSpace, NSpin, NTabPane, NTabs, NTag,
  useMessage,
} from "naive-ui";
import { api, onNativeModelDrop, type ImportLibraryModelsResult, type LibraryModelRow } from "../api";
import ModelTunePanel from "./ModelTunePanel.vue";
import QuickChatPanel from "./QuickChatPanel.vue";
import HubDownloadPanel from "./HubDownloadPanel.vue";

const rows = ref<LibraryModelRow[]>([]);
const selectedName = ref<string | null>(null);
const search = ref("");
const engine = ref("all");
const pinnedOnly = ref(false);
const loading = ref(true);
const operating = ref(false);
const importing = ref(false);
const dragActive = ref(false);
const importResult = ref<ImportLibraryModelsResult | null>(null);
const detailTab = ref("detail");
const showHubDownload = ref(false);
const editing = ref(false);
const editName = ref("");
const editNote = ref("");
const editTags = ref("");
const editEngine = ref("llama");
const message = useMessage();
let timer: ReturnType<typeof setInterval> | null = null;
let removeDropListener: (() => void) | null = null;

const engineOptions = [
  { label: "全部引擎", value: "all" },
  { label: "llama.cpp", value: "llama" },
  { label: "Strata", value: "strata" },
];

const filtered = computed(() => {
  const query = search.value.trim().toLocaleLowerCase();
  return rows.value
    .filter((m) => engine.value === "all" || m.effectiveEngine === engine.value)
    .filter((m) => !pinnedOnly.value || m.pinned)
    .filter((m) => {
      if (!query) return true;
      return [m.name, m.path, m.note, m.arch, ...m.tags]
        .join("\n")
        .toLocaleLowerCase()
        .includes(query);
    })
    .sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.lastUsed - a.lastUsed || a.name.localeCompare(b.name));
});

const selected = computed(() =>
  rows.value.find((m) => m.name === selectedName.value) ?? filtered.value[0] ?? null,
);

function formatSize(bytes: number): string {
  if (!bytes) return "未知";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  return `${(bytes / 1024 ** index).toFixed(index >= 3 ? 2 : 0)} ${units[index]}`;
}

function formatTime(timestamp: number): string {
  return timestamp ? new Date(timestamp * 1000).toLocaleString("zh-CN", { hour12: false }) : "尚未启动";
}

function engineLabel(m: LibraryModelRow): string {
  return m.effectiveEngine === "strata" ? "Strata" : "llama.cpp";
}

async function refresh(quiet = false): Promise<void> {
  if (!quiet) loading.value = true;
  try {
    rows.value = await api.listLibraryModels();
    if (selectedName.value && !rows.value.some((m) => m.name === selectedName.value)) {
      selectedName.value = null;
    }
  } catch (e) {
    if (!quiet) message.error("读取模型库失败：" + String(e));
  } finally {
    if (!quiet) loading.value = false;
  }
}

async function toggleModel(m: LibraryModelRow): Promise<void> {
  if (operating.value) return;
  operating.value = true;
  try {
    const text = m.running || m.loading
      ? await api.stopLibraryModel(m.name)
      : await api.startLibraryModel(m.name);
    message.success(text);
  } catch (e) {
    message.error(String(e));
  } finally {
    operating.value = false;
    await refresh();
  }
}

async function exportScript(m: LibraryModelRow): Promise<void> {
  if (operating.value) return;
  operating.value = true;
  try {
    message.success("已导出启动脚本：" + (await api.exportLibraryModelScript(m.name)));
  } catch (e) {
    message.error("导出启动脚本失败：" + String(e));
  } finally {
    operating.value = false;
  }
}

async function togglePin(m: LibraryModelRow): Promise<void> {
  if (operating.value) return;
  operating.value = true;
  try { message.success(await api.toggleLibraryModelPin(m.name)); await refresh(true); }
  catch (e) { message.error(String(e)); }
  finally { operating.value = false; }
}

function openEditor(m: LibraryModelRow): void {
  editName.value = m.name;
  editNote.value = m.note;
  editTags.value = m.tags.join("，");
  editEngine.value = m.effectiveEngine;
  editing.value = true;
}

async function saveMetadata(): Promise<void> {
  const m = selected.value;
  if (!m || operating.value || !editName.value.trim()) return;
  operating.value = true;
  try {
    const tags = editTags.value.split(/[，,;；\s]+/).map((tag) => tag.trim()).filter(Boolean);
    message.success(await api.updateLibraryModelMetadata(m.name, editName.value, editNote.value, tags, editEngine.value));
    selectedName.value = editName.value.trim();
    editing.value = false;
    await refresh(true);
  } catch (e) { message.error(String(e)); }
  finally { operating.value = false; }
}

async function relocate(m: LibraryModelRow): Promise<void> {
  if (operating.value) return;
  try {
    const paths = await api.pickLibraryModelFiles();
    if (!paths.length) return;
    operating.value = true;
    message.success(await api.relocateLibraryModel(m.name, paths[0]));
    await refresh(true);
  } catch (e) { message.error("重新定位失败：" + String(e)); }
  finally { operating.value = false; }
}

async function changeVision(m: LibraryModelRow): Promise<void> {
  if (operating.value) return;
  try {
    const paths = await api.pickLibraryModelFiles();
    if (!paths.length) return;
    operating.value = true;
    message.success(await api.setLibraryModelVision(m.name, paths[0]));
    await refresh(true);
  } catch (e) { message.error("设置视觉文件失败：" + String(e)); }
  finally { operating.value = false; }
}

async function clearVision(m: LibraryModelRow): Promise<void> {
  if (operating.value) return;
  operating.value = true;
  try { message.success(await api.setLibraryModelVision(m.name, "")); await refresh(true); }
  catch (e) { message.error(String(e)); }
  finally { operating.value = false; }
}

async function removeModel(m: LibraryModelRow): Promise<void> {
  if (operating.value) return;
  operating.value = true;
  try {
    message.success(await api.removeLibraryModel(m.name));
    selectedName.value = null;
    await refresh(true);
  } catch (e) { message.error(String(e)); }
  finally { operating.value = false; }
}

async function importPaths(paths: string[]): Promise<void> {
  if (importing.value || paths.length === 0) return;
  importing.value = true;
  importResult.value = null;
  try {
    const result = await api.importLibraryModels(paths);
    importResult.value = result;
    if (result.addedNames.length) {
      selectedName.value = result.addedNames.length === 1 ? result.addedNames[0] : null;
      message.success(`已导入 ${result.addedNames.length} 个模型`);
    } else if (result.duplicates > 0) {
      message.info("这些模型已经在库里了");
    } else {
      message.warning("没有找到可导入的 GGUF / Strata 模型");
    }
    await refresh(true);
  } catch (e) {
    message.error("导入模型失败：" + String(e));
  } finally {
    importing.value = false;
  }
}

async function pickModels(): Promise<void> {
  if (importing.value) return;
  importing.value = true;
  try {
    const paths = await api.pickLibraryModelFiles();
    importing.value = false;
    if (paths.length) await importPaths(paths);
  } catch (e) {
    importing.value = false;
    message.error("选择模型文件失败：" + String(e));
  }
}

async function pickDirectory(): Promise<void> {
  if (importing.value) return;
  importing.value = true;
  try {
    const path = await api.pickLibraryModelDirectory();
    importing.value = false;
    if (path) await importPaths([path]);
  } catch (e) {
    importing.value = false;
    message.error("选择模型目录失败：" + String(e));
  }
}

async function onHubImported(addedNames: string[]): Promise<void> {
  if (!addedNames.length) return;
  selectedName.value = addedNames[0];
  await refresh(true);
}

onMounted(async () => {
  await refresh();
  try {
    removeDropListener = await onNativeModelDrop({
      onHover: (hovering) => { dragActive.value = hovering; },
      onDrop: (paths) => { void importPaths(paths); },
    });
  } catch {
    // 纯浏览器开发预览没有原生拖放；文件选择按钮仍可在 Tauri 中使用。
  }
  timer = setInterval(() => {
    if (!operating.value && !importing.value) void refresh(true);
  }, 2500);
});

onUnmounted(() => {
  if (timer) clearInterval(timer);
  removeDropListener?.();
});
</script>

<template>
  <n-card class="library-card" size="small">
    <template #header>
      <div class="title-row">
        <div><h2>模型库</h2><p>直接管理并启动本地 GGUF / Strata 模型</p></div>
        <n-tag size="small" type="info">{{ rows.length }} 个模型</n-tag>
      </div>
    </template>
    <template #header-extra>
      <n-space size="small">
        <n-button size="small" type="primary" :loading="importing" @click="pickModels">添加模型</n-button>
        <n-button size="small" :disabled="importing" @click="pickDirectory">导入文件夹</n-button>
        <n-button size="small" :loading="loading" @click="refresh()">刷新</n-button>
      </n-space>
    </template>

    <div class="dropzone" :class="{ active: dragActive, importing }" role="region" aria-label="模型导入区">
      <strong>{{ importing ? "正在读取模型信息…" : dragActive ? "松开即可导入" : "把模型文件或文件夹拖到这里" }}</strong>
      <span>支持 .gguf / .strata；自动识别视觉文件、分片与 Strata 配置，目录最多扫描 3 层</span>
    </div>
    <n-alert v-if="importResult" class="import-result" :type="importResult.addedNames.length ? 'success' : 'info'" closable @close="importResult = null">
      扫描到 {{ importResult.scanned }} 个模型，新增 {{ importResult.addedNames.length }} 个，跳过重复 {{ importResult.duplicates }} 个。
      <template v-if="importResult.addedNames.length">名称：{{ importResult.addedNames.join("、") }}</template>
    </n-alert>

    <div class="toolbar">
      <n-input v-model:value="search" clearable placeholder="搜索名称、路径、备注或标签" class="search" />
      <n-select v-model:value="engine" :options="engineOptions" class="engine" />
      <n-checkbox v-model:checked="pinnedOnly">仅看收藏</n-checkbox>
      <n-button size="small" :type="showHubDownload ? 'primary' : 'default'" @click="showHubDownload = !showHubDownload">
        在线下载
      </n-button>
    </div>

    <HubDownloadPanel v-if="showHubDownload" @imported="onHubImported" />

    <n-spin :show="loading">
      <n-empty v-if="filtered.length === 0" :description="rows.length ? '没有符合筛选条件的模型' : '模型库还是空的，点击添加模型或拖入本地文件'" />
      <div v-else class="library-layout">
        <div class="model-list" role="list" aria-label="模型列表">
          <button
            v-for="m in filtered"
            :key="m.name"
            class="model-item"
            :class="{ selected: selected?.name === m.name }"
            role="listitem"
            @click="selectedName = m.name"
          >
            <span class="pin" :title="m.pinned ? '已收藏' : '未收藏'">{{ m.pinned ? "★" : "☆" }}</span>
            <span class="model-main">
              <strong>{{ m.name }}</strong>
              <small>{{ engineLabel(m) }}<template v-if="m.arch"> · {{ m.arch }}</template> · {{ formatSize(m.fileSize) }}</small>
            </span>
            <span class="state" :class="{ online: m.running, pending: m.loading, missing: !m.fileExists }">
              {{ !m.fileExists ? "文件缺失" : m.running ? "运行中" : m.loading ? "加载中" : "未运行" }}
            </span>
          </button>
        </div>

        <section v-if="selected" class="details" aria-label="模型详情">
          <div class="details-heading">
            <div>
              <div class="eyebrow">{{ engineLabel(selected) }}<template v-if="selected.arch"> / {{ selected.arch }}</template></div>
              <h3>{{ selected.pinned ? "★ " : "" }}{{ selected.name }}</h3>
            </div>
            <n-tag :type="selected.running ? 'success' : selected.loading ? 'warning' : 'default'">
              {{ selected.running ? "运行中" : selected.loading ? "加载中" : "未运行" }}
            </n-tag>
          </div>

          <div v-if="!selected.fileExists" class="warning">模型文件不存在，请点击“重新定位”选择新路径；原有调参会保留。</div>

          <div class="action-row">
            <n-button
              :type="selected.running || selected.loading ? 'error' : 'primary'"
              :disabled="operating || (!selected.fileExists && !selected.running && !selected.loading)"
              :loading="operating"
              @click="toggleModel(selected)"
            >
              {{ selected.running || selected.loading ? "停止模型" : "启动模型" }}
            </n-button>
            <n-button :disabled="operating" @click="exportScript(selected)">导出启动脚本</n-button>
            <n-button :disabled="operating" @click="togglePin(selected)">{{ selected.pinned ? "取消收藏" : "收藏置顶" }}</n-button>
            <n-button :disabled="operating" @click="openEditor(selected)">编辑资料</n-button>
            <n-button :disabled="operating || selected.running || selected.loading" @click="relocate(selected)">重新定位</n-button>
            <n-button :disabled="operating" @click="changeVision(selected)">{{ selected.mmproj ? "更换视觉" : "添加视觉" }}</n-button>
            <n-button v-if="selected.mmproj" :disabled="operating" @click="clearVision(selected)">清除视觉</n-button>
            <n-popconfirm :disabled="operating || selected.running || selected.loading" @positive-click="removeModel(selected)">
              <template #trigger><n-button type="error" secondary :disabled="operating || selected.running || selected.loading">从库中移除</n-button></template>
              仅移除模型库记录，不删除磁盘文件。确定继续吗？
            </n-popconfirm>
            <span v-if="selected.port" class="endpoint">端口 {{ selected.port }}</span>
          </div>

          <n-tabs v-model:value="detailTab" type="line" size="small" animated>
            <n-tab-pane name="detail" tab="模型详情">
          <dl class="facts">
            <dt>模型文件</dt><dd :title="selected.path">{{ selected.path }}</dd>
            <dt>文件大小</dt><dd>{{ formatSize(selected.fileSize) }}</dd>
            <dt>视觉文件</dt><dd :title="selected.mmproj">{{ selected.mmproj || "未配置" }}</dd>
            <dt>最近使用</dt><dd>{{ formatTime(selected.lastUsed) }}</dd>
            <dt>标签</dt>
            <dd><n-space v-if="selected.tags.length" size="small"><n-tag v-for="tag in selected.tags" :key="tag" size="small">{{ tag }}</n-tag></n-space><span v-else>无</span></dd>
            <dt>备注</dt><dd class="note">{{ selected.note || "暂无备注" }}</dd>
          </dl>

          <div class="params">
            <div class="section-title">当前启动参数</div>
            <div class="param-grid">
              <div><span>上下文</span><strong>{{ selected.params.ctx || "默认" }}</strong></div>
              <div><span>KV 精度</span><strong>{{ selected.params.kv || "默认" }}</strong></div>
              <div><span>GPU 层数</span><strong>{{ selected.params.ngl || "默认" }}</strong></div>
              <div><span>Flash Attention</span><strong>{{ selected.params.fa || "默认" }}</strong></div>
              <div><span>并发</span><strong>{{ selected.params.parallel || "默认" }}</strong></div>
            </div>
            <div v-if="selected.params.extra" class="extra"><span>额外参数</span><code>{{ selected.params.extra }}</code></div>
          </div>
            </n-tab-pane>
            <n-tab-pane name="tune" tab="模型调参">
              <ModelTunePanel :model-name="selected.name" @saved="refresh(true)" />
            </n-tab-pane>
            <n-tab-pane name="quick-test" tab="快速测试">
              <QuickChatPanel
                :model-name="selected.name"
                :running="selected.running"
                :loading="selected.loading"
                :port="selected.port"
              />
            </n-tab-pane>
          </n-tabs>
        </section>
      </div>
    </n-spin>
  </n-card>
  <n-modal v-model:show="editing" preset="card" title="编辑模型资料" style="width: min(520px, 92vw)">
    <n-form label-placement="top">
      <n-form-item label="模型名称" required><n-input v-model:value="editName" maxlength="120" /></n-form-item>
      <n-form-item label="默认引擎"><n-select v-model:value="editEngine" :options="engineOptions.slice(1)" :disabled="selected?.running || selected?.loading" /></n-form-item>
      <n-form-item label="标签（逗号或空格分隔，最多 10 个）"><n-input v-model:value="editTags" placeholder="例如：常用，编程，视觉" /></n-form-item>
      <n-form-item label="备注"><n-input v-model:value="editNote" type="textarea" :rows="4" maxlength="2000" /></n-form-item>
    </n-form>
    <template #footer><n-space justify="end"><n-button @click="editing = false">取消</n-button><n-button type="primary" :loading="operating" :disabled="!editName.trim()" @click="saveMetadata">保存资料</n-button></n-space></template>
  </n-modal>
</template>

<style scoped>
.library-card { min-height: calc(100vh - 145px); }
.title-row { display: flex; align-items: center; gap: 12px; }
.title-row h2 { margin: 0 0 3px; font-size: 20px; }
.title-row p { margin: 0; color: #858da0; font-size: 12px; font-weight: normal; }
.toolbar { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; margin-bottom: 14px; }
.search { flex: 1 1 320px; min-width: 180px; }
.engine { flex: none; width: 150px; }
.dropzone { display: flex; flex-direction: column; align-items: center; gap: 5px; margin-bottom: 14px; padding: 15px; border: 1px dashed #3c4658; border-radius: 10px; color: #aab5c8; background: #14171d; text-align: center; transition: border-color .15s, background .15s; }
.dropzone strong { color: #d6deeb; font-size: 13px; }
.dropzone span { color: #7f899c; font-size: 11px; }
.dropzone.active { border-color: #78aef8; background: #1c2b40; }
.dropzone.importing { opacity: .72; }
.import-result { margin-bottom: 14px; }
.library-layout { display: grid; grid-template-columns: minmax(280px, 0.85fr) minmax(360px, 1.35fr); gap: 16px; min-height: 490px; }
.model-list { display: flex; flex-direction: column; gap: 7px; max-height: calc(100vh - 275px); min-height: 300px; padding-right: 4px; overflow: auto; }
.model-item { display: flex; align-items: center; gap: 10px; width: 100%; padding: 12px; border: 1px solid #2a2f3c; border-radius: 10px; color: #d9dfeb; background: #171920; text-align: left; cursor: pointer; }
.model-item:hover { border-color: #405577; background: #1c202a; }
.model-item.selected { border-color: #6699e8; background: #202b3d; box-shadow: inset 3px 0 #8bb8ff; }
.pin { flex: none; color: #e8bd65; font-size: 17px; }
.model-main { flex: 1; min-width: 0; }
.model-main strong, .model-main small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.model-main strong { font-size: 13px; font-weight: 600; }
.model-main small { margin-top: 5px; color: #8791a5; font-size: 11px; }
.state { flex: none; color: #7f8899; font-size: 11px; }
.state.online { color: #75d69c; }
.state.pending { color: #e5bc72; }
.state.missing { color: #e88d8d; }
.details { min-width: 0; padding: 20px; border: 1px solid #2a2f3c; border-radius: 12px; background: #14171d; }
.details-heading { display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; padding-bottom: 16px; border-bottom: 1px solid #262b36; }
.details-heading h3 { margin: 4px 0 0; font-size: 20px; overflow-wrap: anywhere; }
.eyebrow, .section-title { color: #8fb5ed; font-size: 11px; letter-spacing: 0.6px; }
.warning { margin-top: 14px; padding: 9px 12px; border: 1px solid #714848; border-radius: 8px; color: #f0aaaa; background: #352124; font-size: 12px; }
.action-row { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; margin: 16px 0; }
.endpoint { color: #9da8bb; font: 12px ui-monospace, SFMono-Regular, Consolas, monospace; }
.facts { display: grid; grid-template-columns: 84px minmax(0, 1fr); gap: 12px 14px; margin: 0; font-size: 12px; }
.facts { margin-top: 14px; }
.facts dt { color: #7f899d; }
.facts dd { min-width: 0; margin: 0; color: #c9d1df; overflow-wrap: anywhere; }
.facts .note { white-space: pre-wrap; }
.params { margin-top: 20px; padding-top: 16px; border-top: 1px solid #262b36; }
.param-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; margin-top: 10px; }
.param-grid > div { padding: 9px 10px; border-radius: 8px; background: #1b1f28; }
.param-grid span, .param-grid strong { display: block; }
.param-grid span, .extra span { margin-bottom: 4px; color: #7f899d; font-size: 10px; }
.param-grid strong { color: #d9e3f3; font-size: 12px; font-weight: 500; overflow-wrap: anywhere; }
.extra { margin-top: 10px; }
.extra span { display: block; }
.extra code { display: block; padding: 8px 10px; border-radius: 7px; color: #aebbd0; background: #0f1116; white-space: pre-wrap; overflow-wrap: anywhere; }
@media (max-width: 940px) {
  .library-layout { grid-template-columns: 1fr; }
  .model-list { max-height: 320px; }
  .param-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}
@media (max-width: 620px) {
  .toolbar { flex-wrap: wrap; }
  .search { flex-basis: 100%; }
  .details { padding: 14px; }
}
</style>
