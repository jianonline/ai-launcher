<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { NAlert, NButton, NCard, NCheckbox, NEmpty, NInput, NModal, NSelect, NSpace, NSpin, NTag, useDialog, useMessage } from "naive-ui";
import { api, onNativeModelDrop, type ModelScriptRow, type ScriptDetail, type ScriptDocument } from "../api";
import HealthPanel from "./HealthPanel.vue";

const emit = defineEmits<{ openLog: [path: string] }>();
const rows = ref<ModelScriptRow[]>([]);
const selectedPath = ref("");
const document = ref<ScriptDocument | null>(null);
const draft = ref("");
const busy = ref(false);
const editorBusy = ref(false);
const msg = useMessage();
const dialog = useDialog();

// 多选批删
const checked = ref<string[]>([]);
const checkedCount = computed(() => checked.value.length);
// 详情资料（端口/分类/备注/Strata 关联等）
const detail = ref<ScriptDetail | null>(null);
const detailBusy = ref(false);
const portDraft = ref("");
const noteDraft = ref("");
const kindDraft = ref<string | null>(null);
const strataBusy = ref(false);
// 改名弹窗
const renameOpen = ref(false);
const renameDraft = ref("");
// 原生拖放：把脚本 / Strata JSON 拖进模型页即导入
const dropActive = ref(false);
let removeDropListener: (() => void) | null = null;

const selected = computed(() => rows.value.find((s) => s.path === selectedPath.value) ?? null);
const dirty = computed(() => document.value !== null && draft.value !== document.value.content);

const kindOptions = [
  { value: "llama", label: "llama" },
  { value: "strata", label: "strata" },
  { value: "sd", label: "ComfyUI" },
  { value: "diffusers", label: "SD" },
];

function errText(e: unknown): string {
  return typeof e === "string" ? e : String(e);
}

async function refresh(keepDoc = true): Promise<void> {
  busy.value = true;
  try {
    rows.value = await api.listModelScripts();
    if (!rows.value.some((s) => s.path === selectedPath.value)) {
      selectedPath.value = rows.value[0]?.path ?? "";
      if (selectedPath.value) await loadDocument();
      else document.value = null;
    } else if (keepDoc && dirty.value) {
      // 运行态刷新不影响正在编辑的草稿
    }
    // 已勾选但已被删除的路径清掉
    const alive = new Set(rows.value.map((s) => s.path));
    checked.value = checked.value.filter((p) => alive.has(p));
    await loadDetail();
  } catch (e) {
    msg.error("扫描失败：" + errText(e));
  } finally {
    busy.value = false;
  }
}

async function selectScript(s: ModelScriptRow): Promise<void> {
  if (s.path === selectedPath.value) return;
  if (dirty.value && !window.confirm("当前脚本有未保存修改，确定切换并丢弃吗？")) return;
  selectedPath.value = s.path;
  await Promise.all([loadDocument(), loadDetail()]);
}

async function loadDocument(): Promise<void> {
  if (!selectedPath.value) return;
  editorBusy.value = true;
  try {
    document.value = await api.readScriptDocument(selectedPath.value);
    draft.value = document.value.content;
  } catch (e) {
    document.value = null;
    draft.value = "";
    msg.error("读取脚本失败：" + errText(e));
  } finally {
    editorBusy.value = false;
  }
}

async function loadDetail(): Promise<void> {
  if (!selectedPath.value) { detail.value = null; return; }
  detailBusy.value = true;
  try {
    detail.value = await api.scriptDetail(selectedPath.value);
    portDraft.value = detail.value.port;
    noteDraft.value = detail.value.note;
    kindDraft.value = normalizeKindToken(detail.value.kind);
  } catch (e) {
    detail.value = null;
    msg.error("读取脚本详情失败：" + errText(e));
  } finally {
    detailBusy.value = false;
  }
}

function normalizeKindToken(label: string): string {
  const hit = kindOptions.find((o) => o.label === label);
  return hit ? hit.value : "llama";
}

async function reloadDocument(): Promise<void> {
  if (dirty.value && !window.confirm("确定放弃未保存修改并重新读取磁盘文件吗？")) return;
  await loadDocument();
}

async function saveDocument(): Promise<void> {
  if (!document.value || document.value.encoding !== "utf-8") return;
  editorBusy.value = true;
  try {
    document.value = await api.saveScriptDocument(document.value.path, draft.value, document.value.modifiedMs);
    draft.value = document.value.content;
    msg.success("脚本已保存");
    await refresh();
  } catch (e) {
    msg.error("保存失败：" + errText(e));
  } finally {
    editorBusy.value = false;
  }
}

async function toggle(s: ModelScriptRow): Promise<void> {
  busy.value = true;
  try {
    if (s.running || s.loading) msg.info("停止：" + (await api.stopModelScript(s.path)));
    else {
      msg.info("启动中…（互斥清场可能几十秒）");
      msg.success("启动：" + (await api.startModelScript(s.path)));
    }
  } catch (e) {
    msg.error("失败：" + errText(e));
  } finally {
    await refresh();
  }
}

async function openLog(): Promise<void> {
  if (!selected.value) return;
  try { emit("openLog", await api.scriptLogPath(selected.value.path)); }
  catch (e) { msg.error("定位日志失败：" + errText(e)); }
}

async function reveal(): Promise<void> {
  if (!selected.value) return;
  try { msg.success(await api.revealPath(selected.value.path)); }
  catch (e) { msg.error("打开文件位置失败：" + errText(e)); }
}

// ---------------- 导入

async function importScript(): Promise<void> {
  busy.value = true;
  try {
    const r = await api.importScript();
    msg.success(r.message);
    await refresh(false);
    selectedPath.value = r.path;
    await Promise.all([loadDocument(), loadDetail()]);
  } catch (e) {
    msg.error(errText(e));
  } finally {
    busy.value = false;
  }
}

// ---------------- 删除（单删走同一条批删通道，保持保护逻辑一致）

function confirmDelete(paths: string[]): void {
  const actives = paths.map((p) => rows.value.find((s) => s.path === p)).filter((s) => s && (s.running || s.loading));
  if (actives.length === paths.length) {
    msg.warning("所选脚本全部在运行/加载中，先停止再删除");
    return;
  }
  dialog.warning({
    title: "删除脚本",
    content: actives.length > 0
      ? `确定删除 ${paths.length} 项吗？运行/加载中的 ${actives.length} 项会自动跳过。`
      : `确定删除 ${paths.length} 项脚本吗？此操作不可恢复。`,
    positiveText: "删除",
    negativeText: "取消",
    onPositiveClick: async () => {
      busy.value = true;
      try {
        const r = await api.deleteScripts(paths);
        if (r.failed > 0) msg.warning(r.message);
       else msg.success(r.message);
       checked.value = [];
       await refresh(false);
      } catch (e) {
        msg.error("删除失败：" + errText(e));
      } finally {
        busy.value = false;
      }
    },
  });
}

function deleteSingle(s: ModelScriptRow): void {
  confirmDelete([s.path]);
}

function deleteChecked(): void {
  if (checked.value.length === 0) return;
  confirmDelete([...checked.value]);
}

// ---------------- 改名（按钮 + 弹窗）

function openRename(): void {
  if (!selected.value) return;
  renameDraft.value = selected.value.name;
  renameOpen.value = true;
}

async function submitRename(): Promise<void> {
  if (!selected.value) return;
  try {
    msg.success(await api.renameScript(selected.value.path, renameDraft.value));
    renameOpen.value = false;
    await refresh(false);
  } catch (e) {
    msg.error(errText(e));
  }
}

// ---------------- 复制 / 打开

async function copyText(label: string, text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    msg.success(label + "已复制");
  } catch (e) {
    msg.error(label + "复制失败：" + errText(e));
  }
}

async function openPage(): Promise<void> {
  if (!selected.value) return;
  try {
    const url = await api.openScriptPage(selected.value.path);
    msg.success("已在浏览器打开：" + url);
  } catch (e) {
    msg.error(errText(e));
  }
}

async function openInEditor(): Promise<void> {
  if (!selected.value) return;
  try { msg.success(await api.openScriptInEditor(selected.value.path)); }
  catch (e) { msg.error(errText(e)); }
}

// ---------------- 资料：端口 / 分类 / 备注 / Strata JSON

async function savePort(): Promise<void> {
  if (!selected.value) return;
  try {
    msg.success(await api.setScriptPort(selected.value.path, portDraft.value));
    await refresh(false);
  } catch (e) {
    msg.error(errText(e));
  }
}

async function saveKind(): Promise<void> {
  if (!selected.value || !kindDraft.value) return;
  try {
    const r = await api.setScriptKind(selected.value.path, kindDraft.value);
    msg.success(r.message);
    selectedPath.value = r.path;
    await refresh(false);
    await Promise.all([loadDocument(), loadDetail()]);
  } catch (e) {
    msg.error(errText(e));
  }
}

async function saveNote(): Promise<void> {
  if (!selected.value) return;
  try {
    msg.success(await api.setScriptNote(selected.value.path, noteDraft.value));
    await refresh(false);
  } catch (e) {
    msg.error(errText(e));
  }
}

async function repickStrataJson(): Promise<void> {
  if (!selected.value) return;
  strataBusy.value = true;
  try {
    const p = await api.pickStrataJsonFile();
    if (!p) return;
    msg.success(await api.attachScriptStrataJson(selected.value.path, p));
    await refresh(false);
    await loadDetail();
  } catch (e) {
    msg.error(errText(e));
  } finally {
    strataBusy.value = false;
  }
}

async function openStrataConfig(): Promise<void> {
  if (!detail.value?.strataConfig) return;
  try { msg.success(await api.revealPath(detail.value.strataConfig)); }
  catch (e) { msg.error(errText(e)); }
}

// ---------------- 转入模型库

function toModelLibrary(): void {
  if (!selected.value) return;
  const path = selected.value.path;
  busy.value = true;
  void (async () => {
    try {
      msg.success(await api.scriptToModelLibrary(path));
    } catch (e) {
      msg.error(errText(e));
    } finally {
      busy.value = false;
    }
  })();
}

function isScriptFile(p: string): boolean {
  return /\.(bat|cmd|sh)$/i.test(p);
}

function isStrataJson(p: string): boolean {
  return /\.json$/i.test(p);
}

async function handleDrop(paths: string[]): Promise<void> {
  dropActive.value = false;
  const scripts = paths.filter(isScriptFile);
  const jsons = paths.filter(isStrataJson);
  const others = paths.filter((p) => !isScriptFile(p) && !isStrataJson(p));
  if (others.length > 0) {
    msg.warning("已忽略不支持的 " + others.length + " 个文件（仅 .bat/.cmd/.sh 脚本与 .json 配置）");
  }
  if (scripts.length === 0 && jsons.length === 0) return;
  for (const p of scripts) {
    try {
      const r = await api.importScriptFrom(p);
      msg.success(r.message);
    } catch (e) {
      msg.error("导入脚本失败：" + errText(e));
    }
  }
  for (const p of jsons) {
    try {
      const r = await api.importStrataJson(p);
      msg.success(r.message);
    } catch (e) {
      msg.error("导入 Strata 配置失败：" + errText(e));
    }
  }
  await refresh(false);
}

onMounted(async () => {
  void refresh();
  removeDropListener = await onNativeModelDrop({
    onHover: (hovering) => { dropActive.value = hovering; },
    onDrop: (paths) => { void handleDrop(paths); },
  });
});

onUnmounted(() => {
  removeDropListener?.();
  removeDropListener = null;
});
</script>

<template>
  <div class="script-layout" :class="{ 'drop-active': dropActive }">
    <n-alert v-if="dropActive" type="info" :bordered="false" class="drop-hint">松开以导入脚本 / Strata JSON 配置</n-alert>
    <n-card title="模型脚本" size="small" class="script-list-card">
      <template #header-extra>
        <n-space size="small">
          <n-button v-if="checkedCount > 0" size="tiny" type="error" :loading="busy" @click="deleteChecked">删除选中({{ checkedCount }})</n-button>
          <n-button size="tiny" type="primary" :loading="busy" @click="importScript">导入脚本</n-button>
          <n-button size="tiny" :loading="busy" @click="refresh()">刷新</n-button>
        </n-space>
      </template>
      <n-spin :show="busy">
        <n-empty v-if="rows.length === 0" description="scripts 目录里没有脚本" size="small" />
        <div v-else class="list">
          <div v-for="s in rows" :key="s.path" class="item" :class="{ selected: selectedPath === s.path }" @click="selectScript(s)">
            <n-checkbox
              class="pick"
              size="small"
              :checked="checked.includes(s.path)"
              @update:checked="(v: boolean) => { if (v) checked = [...checked, s.path]; else checked = checked.filter((p) => p !== s.path); }"
              @click.stop
            />
            <span class="num">{{ s.num }}</span>
            <span class="name">{{ s.name }}<em v-if="s.strataTag">（{{ s.strataTag }}）</em><small>{{ s.kind }}<template v-if="s.port"> · :{{ s.port }}</template></small></span>
            <n-tag :type="s.running ? 'success' : s.loading ? 'warning' : 'default'" size="small">{{ s.running ? "运行中" : s.loading ? "加载中" : "未运行" }}</n-tag>
            <n-button size="tiny" :type="s.running || s.loading ? 'error' : 'primary'" :disabled="busy" @click.stop="toggle(s)">{{ s.running || s.loading ? "停止" : "启动" }}</n-button>
            <n-button size="tiny" quaternary type="error" :disabled="busy || s.running || s.loading" @click.stop="deleteSingle(s)">删除</n-button>
          </div>
        </div>
      </n-spin>
    </n-card>

    <div v-if="selected" class="script-detail">
      <n-card size="small">
        <template #header><div class="detail-title"><strong>{{ selected.name }}</strong><span>{{ selected.path }}</span></div></template>
        <template #header-extra>
          <n-space size="small">
            <n-button size="tiny" @click="openLog">运行日志</n-button>
            <n-button size="tiny" @click="reveal">定位文件</n-button>
            <n-button size="tiny" @click="openInEditor">默认编辑器</n-button>
            <n-button size="tiny" :disabled="!selected.running" @click="openPage">打开网页</n-button>
            <n-button size="tiny" @click="openRename">改名</n-button>
          </n-space>
        </template>
        <n-spin :show="editorBusy || detailBusy">
          <div class="action-row">
            <n-button size="small" @click="copyText('启动命令', detail?.launchCommand || '')">复制启动命令</n-button>
            <n-button size="small" @click="copyText('接口地址', detail?.apiUrl || '')">复制接口地址</n-button>
            <n-button
              v-if="selected.kind === 'llama' || selected.kind === 'strata'"
              size="small"
              type="primary"
              secondary
              :disabled="busy"
              @click="toModelLibrary"
            >转入模型库</n-button>
          </div>

          <div class="meta-grid">
            <label>端口</label>
            <div class="meta-cell">
              <n-input v-model:value="portDraft" size="small" placeholder="1~65535" class="port-input" />
              <n-button size="small" @click="savePort">保存端口</n-button>
            </div>

            <label>分类</label>
            <div class="meta-cell">
              <n-select v-model:value="kindDraft" size="small" :options="kindOptions" class="kind-select" :disabled="selected.running || selected.loading" />
              <n-button size="small" :disabled="selected.running || selected.loading" @click="saveKind">保存分类</n-button>
            </div>

            <label>备注</label>
            <div class="meta-cell note-cell">
              <n-input v-model:value="noteDraft" size="small" type="textarea" :autosize="{ minRows: 2, maxRows: 4 }" placeholder="端口、模型版本、注意事项…" />
              <n-button size="small" @click="saveNote">保存备注</n-button>
            </div>

            <template v-if="selected.kind === 'strata'">
              <label>Strata 配置</label>
              <div class="meta-cell">
                <span class="strata-path">{{ detail?.strataConfig || "未关联 JSON 配置" }}</span>
                <n-button size="small" v-if="detail?.strataConfig" @click="openStrataConfig">定位</n-button>
                <n-button size="small" :loading="strataBusy" @click="repickStrataJson">{{ detail?.strataConfig ? "重新指定" : "关联 JSON" }}</n-button>
              </div>
            </template>
          </div>

          <n-alert
            v-if="document?.encoding === 'legacy'"
            type="warning"
            size="small"
            class="encoding-warning"
          >此脚本不是 UTF-8，当前内容仅供查看。为避免中文乱码，请先用外部编辑器另存为 UTF-8。</n-alert>
          <n-input
            v-model:value="draft"
            type="textarea"
            :autosize="{ minRows: 12, maxRows: 24 }"
            :readonly="document?.encoding !== 'utf-8'"
            class="editor"
            placeholder="读取脚本中…"
          />
          <div class="editor-footer">
            <span>{{ document ? `${document.encoding === "utf-8" ? "UTF-8" : "本地编码"} · ${document.size} 字节${dirty ? " · 未保存" : " · 已同步"}` : "未读取" }}</span>
            <n-space size="small"><n-button size="small" :disabled="editorBusy" @click="reloadDocument">重新读取</n-button><n-button size="small" type="primary" :disabled="!dirty || document?.encoding !== 'utf-8'" :loading="editorBusy" @click="saveDocument">保存脚本</n-button></n-space>
          </div>
        </n-spin>
      </n-card>
      <HealthPanel :initial-path="selected.path" />
    </div>
    <n-empty v-else description="选择一个脚本以编辑和体检" />

    <n-modal
      v-model:show="renameOpen"
      preset="dialog"
      title="重命名脚本"
      positive-text="保存"
      negative-text="取消"
      :loading="busy"
      @positive-click="submitRename"
    >
      <n-input v-model:value="renameDraft" placeholder="新的脚本名" @keyup.enter="submitRename" />
    </n-modal>
  </div>
</template>

<style scoped>
.script-layout { display: grid; grid-template-columns: minmax(320px, .9fr) minmax(420px, 1.3fr); gap: 14px; align-items: start; }
.script-layout.drop-active { outline: 2px dashed #6699e8; outline-offset: 4px; border-radius: 10px; }
.drop-hint { margin-bottom: 10px; }
.list { display: flex; flex-direction: column; gap: 6px; max-height: calc(100vh - 190px); overflow: auto; }
.item { display: flex; align-items: center; gap: 9px; padding: 9px 10px; border: 1px solid #2a2f3c; border-radius: 8px; font-size: 13px; cursor: pointer; }
.item:hover { background: #1c202a; } .item.selected { border-color: #6699e8; background: #202b3d; }
.pick { flex: none; }
.num { color: #9fb4d8; min-width: 38px; } .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.name em { color: #8a92a6; font-style: normal; font-size: 12px; } .name small { display: block; margin-top: 3px; color: #8a92a6; }
.script-detail { display: flex; min-width: 0; flex-direction: column; gap: 14px; }
.detail-title { min-width: 0; } .detail-title strong, .detail-title span { display: block; } .detail-title span { max-width: 420px; margin-top: 4px; color: #8a92a6; font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.action-row { display: flex; flex-wrap: wrap; gap: 8px; margin-bottom: 12px; }
.meta-grid { display: grid; grid-template-columns: 78px 1fr; gap: 8px 10px; align-items: center; margin-bottom: 12px; font-size: 12px; color: #9fb4d8; }
.meta-grid label { text-align: right; }
.meta-cell { display: flex; align-items: center; gap: 8px; min-width: 0; }
.port-input { max-width: 130px; } .kind-select { max-width: 180px; }
.note-cell { align-items: flex-start; } .note-cell .n-button { margin-top: 4px; }
.strata-path { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: #8a92a6; font-size: 12px; }
.editor { font-family: ui-monospace, SFMono-Regular, Consolas, monospace; font-size: 12px; }
.encoding-warning { margin-bottom: 10px; } .editor-footer { display: flex; align-items: center; justify-content: space-between; gap: 10px; margin-top: 10px; color: #8a92a6; font-size: 11px; }
@media (max-width: 980px) { .script-layout { grid-template-columns: 1fr; } .list { max-height: 340px; } }
</style>
