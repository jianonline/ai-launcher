<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  NAlert, NButton, NCheckbox, NCollapse, NCollapseItem, NFormItem, NGrid, NGi,
  NInput, NSelect, NSpace, NSpin, NTag, useMessage,
} from "naive-ui";
import { api, type LibraryModelParams, type LibraryModelPreset, type LibraryModelTune } from "../api";

const props = defineProps<{ modelName: string }>();
const emit = defineEmits<{ saved: [] }>();
const message = useMessage();
const tune = ref<LibraryModelTune | null>(null);
const loading = ref(false);
const saving = ref(false);
const tuning = ref(false);
const snapshot = ref("");
const presets = ref<LibraryModelPreset[]>([]);
const selectedPreset = ref<string | null>(null);
const presetName = ref("");
const presetBusy = ref(false);

type StringKey = {
  [K in keyof LibraryModelParams]: LibraryModelParams[K] extends string ? K : never;
}[keyof LibraryModelParams];
type BoolKey = {
  [K in keyof LibraryModelParams]: LibraryModelParams[K] extends boolean ? K : never;
}[keyof LibraryModelParams];
interface Field { key: StringKey; label: string; options?: string[]; wide?: boolean }

const llamaCommon: Field[] = [
  { key: "ctx", label: "上下文 -c" },
  { key: "kv", label: "KV 量化", options: ["", "f16", "q8_0", "q4_0", "q4_1", "q5_0", "q5_1"] },
  { key: "ngl", label: "GPU 层数 -ngl" },
  { key: "fa", label: "Flash Attention", options: ["", "auto", "on", "off"] },
  { key: "parallel", label: "并发 -np" },
  { key: "threads", label: "线程 -t" },
  { key: "batch", label: "批大小 -b" },
  { key: "ubatch", label: "微批 -ub" },
  { key: "n_cpu_moe", label: "MoE CPU 层" },
];
const llamaAdvanced: Field[] = [
  { key: "fit", label: "显存自适应 -fit", options: ["", "on", "off"] },
  { key: "fit_target", label: "fit 显存目标 MiB" },
  { key: "fit_ctx", label: "fit 最小上下文" },
  { key: "cache_ram", label: "Prompt 缓存 MiB" },
  { key: "cache_reuse", label: "缓存复用块" },
  { key: "kv_unified", label: "统一 KV 池", options: ["", "on", "off"] },
  { key: "context_shift", label: "上下文位移", options: ["", "on", "off"] },
  { key: "split_mode", label: "多卡切分", options: ["", "none", "layer", "row", "tensor"] },
  { key: "main_gpu", label: "主 GPU 序号" },
  { key: "reasoning", label: "思考模式", options: ["", "auto", "on", "off"] },
  { key: "reasoning_format", label: "思考格式", options: ["", "auto", "deepseek", "deepseek-legacy", "none"] },
  { key: "reasoning_budget", label: "思考 Token 预算" },
  { key: "reasoning_effort", label: "思考力度", options: ["", "minimal", "low", "medium", "high", "xhigh", "max"] },
  { key: "spec_type", label: "投机解码类型" },
  { key: "spec_draft_n_max", label: "投机草稿上限" },
  { key: "shard", label: "分片 / N-gram 文件", wide: true },
  { key: "vision", label: "视觉模式", options: ["", "on", "cpu", "off"] },
  { key: "api_key", label: "API Key" },
];
const strataCommon: Field[] = [
  { key: "ctx", label: "上下文 --context" },
  { key: "kv", label: "KV 精度", options: ["", "int8", "q4_0", "k8v4", "fp8", "k8v8", "fp16"] },
  { key: "parallel", label: "并发 --parallel" },
  { key: "gpu", label: "GPU 编号，如 0,1" },
  { key: "drafting", label: "草稿策略", options: ["", "auto", "mtp", "dflash2", "dfly", "off"] },
  { key: "turbo", label: "专家剪枝加速", options: ["", "turbo", "turbo-max"] },
  { key: "idle_unload", label: "空闲卸载分钟" },
  { key: "kv_resident", label: "KV 常驻 Token" },
  { key: "kv_offload", label: "KV 内存卸载", options: ["", "auto", "on", "off"] },
];
const strataAdvanced: Field[] = [
  { key: "draft", label: "DFlash 2 开关", options: ["", "on", "off"] },
  { key: "draft_vocab", label: "草稿词表", options: ["", "cjk", "en", "cyrillic", "fr", "latin", "arabic"] },
  { key: "mtp", label: "MTP 层", options: ["", "on", "off"] },
  { key: "split_engine", label: "多卡切分引擎", options: ["", "auto", "on", "off"] },
  { key: "qwen4_route", label: "Qwen4 引擎路由", options: ["", "main", "q4_lite"] },
  { key: "ram_keep_gib", label: "系统内存预留 GiB" },
  { key: "tune", label: "启动调参", options: ["", "skip", "quick", "thorough"] },
  { key: "vision", label: "视觉模式", options: ["", "on", "gpu", "cpu", "off"] },
  { key: "reasoning", label: "思考模式", options: ["", "on", "off"] },
  { key: "reasoning_effort", label: "思考力度", options: ["", "off", "low", "medium", "high", "xhigh"] },
  { key: "ple_gguf", label: "PLE 权重文件", wide: true },
  { key: "ngram", label: "N-gram 权重文件", wide: true },
  { key: "api_key", label: "API Key" },
];
const llamaBools: { key: BoolKey; label: string }[] = [
  { key: "jinja", label: "Jinja 模板" }, { key: "no_mmap", label: "禁用 mmap" },
  { key: "mlock", label: "锁定内存" }, { key: "no_warmup", label: "跳过预热" },
];
const strataBools: { key: BoolKey; label: string }[] = [
  { key: "no_api_key", label: "显式无鉴权" }, { key: "lazy_load", label: "延迟加载" },
  { key: "fast_kernels", label: "快速核" }, { key: "deterministic", label: "确定性输出" },
  { key: "kv_prealloc", label: "预分配 KV" }, { key: "tune_allow_small", label: "允许轻微改措辞" },
];

const isStrata = computed(() => tune.value?.engine === "strata");
const commonFields = computed(() => isStrata.value ? strataCommon : llamaCommon);
const advancedFields = computed(() => isStrata.value ? strataAdvanced : llamaAdvanced);
const boolFields = computed(() => isStrata.value ? strataBools : llamaBools);
const presetOptions = computed(() => presets.value.map((preset) => ({ label: preset.name, value: preset.name })));
const dirty = computed(() => tune.value !== null && JSON.stringify({ params: tune.value.params, mmproj: tune.value.mmproj }) !== snapshot.value);

function take(value: LibraryModelTune): void {
  tune.value = value;
  snapshot.value = JSON.stringify({ params: value.params, mmproj: value.mmproj });
}
function fill(value: LibraryModelTune): void {
  tune.value = value;
}
async function load(): Promise<void> {
  const name = props.modelName;
  loading.value = true;
  try {
    const value = await api.getLibraryModelTune(name);
    if (props.modelName === name) take(value);
  } catch (e) {
    message.error("读取模型参数失败：" + String(e));
  } finally {
    loading.value = false;
  }
}
async function loadPresets(): Promise<void> {
  if (!tune.value) return;
  try { presets.value = await api.listLibraryModelPresets(tune.value.engine); }
  catch (e) { message.error("读取调参预设失败：" + String(e)); }
}
function applyPreset(): void {
  if (!tune.value || !selectedPreset.value) return;
  const preset = presets.value.find((item) => item.name === selectedPreset.value);
  if (!preset) return;
  const current = tune.value.params;
  const next = { ...preset.params };
  if (!next.shard.trim()) next.shard = current.shard;
  if (!next.ple_gguf.trim()) next.ple_gguf = current.ple_gguf;
  if (!next.ngram.trim()) next.ngram = current.ngram;
  if (next.no_api_key) next.api_key = "";
  else if (!next.api_key.trim()) { next.api_key = current.api_key; next.no_api_key = current.no_api_key; }
  tune.value.params = next;
  message.success(`已套用预设「${preset.name}」，确认后保存`);
}
async function savePreset(): Promise<void> {
  if (!tune.value || !presetName.value.trim() || presetBusy.value) return;
  presetBusy.value = true;
  try {
    await api.saveLibraryModelPreset(presetName.value.trim(), tune.value.engine, tune.value.params);
    selectedPreset.value = presetName.value.trim();
    presetName.value = "";
    await loadPresets();
    message.success("调参预设已保存");
  } catch (e) { message.error("保存预设失败：" + String(e)); }
  finally { presetBusy.value = false; }
}
async function deletePreset(): Promise<void> {
  if (!tune.value || !selectedPreset.value || presetBusy.value) return;
  presetBusy.value = true;
  try {
    await api.deleteLibraryModelPreset(selectedPreset.value, tune.value.engine);
    selectedPreset.value = null;
    await loadPresets();
    message.success("调参预设已删除");
  } catch (e) { message.error("删除预设失败：" + String(e)); }
  finally { presetBusy.value = false; }
}
watch(() => props.modelName, () => { tune.value = null; snapshot.value = ""; void load(); }, { immediate: true });

async function save(): Promise<void> {
  if (!tune.value || !dirty.value) return;
  const name = tune.value.name;
  saving.value = true;
  try {
    const value = await api.saveLibraryModelTune(name, tune.value.params, tune.value.mmproj);
    if (tune.value?.name === name) take(value);
    message.success("模型参数已保存，下次启动生效");
    emit("saved");
  } catch (e) {
    message.error("保存模型参数失败：" + String(e));
  } finally { saving.value = false; }
}
async function reset(): Promise<void> {
  if (!tune.value) return;
  const name = tune.value.name;
  try {
    const value = await api.resetLibraryModelTune(name);
    if (tune.value?.name === name) fill(value);
    message.info("已填入引擎默认参数，点击保存后生效");
  } catch (e) { message.error(String(e)); }
}
async function recommend(): Promise<void> {
  if (!tune.value || tuning.value) return;
  const name = tune.value.name;
  tuning.value = true;
  try {
    const value = await api.recommendLibraryModelTune(name);
    if (tune.value?.name === name) fill(value);
    message.success(value.description || "已按本机显存填入推荐参数，尚未保存");
  } catch (e) { message.error("显存推荐失败：" + String(e)); }
  finally { tuning.value = false; }
}
async function autoTune(): Promise<void> {
  if (!tune.value || tuning.value) return;
  const name = tune.value.name;
  tuning.value = true;
  message.info("llama-bench 实测中，可能需要 1～3 分钟；结果不会自动保存");
  try {
    const value = await api.autoTuneLibraryModel(name);
    if (tune.value?.name === name) fill(value);
    message.success("实测调优完成，已填入结果，确认后保存");
  } catch (e) { message.error("自动调优失败：" + String(e)); }
  finally { tuning.value = false; }
}
</script>

<template>
  <n-spin :show="loading">
    <div v-if="tune" class="tune-panel">
      <div class="tune-toolbar">
        <n-space size="small" wrap>
          <n-button size="small" :loading="tuning" @click="recommend">✨ 按显存推荐</n-button>
          <n-button v-if="!isStrata" size="small" type="warning" :loading="tuning" @click="autoTune">⚡ 实测调优</n-button>
          <n-button size="small" :disabled="tuning" @click="reset">恢复默认</n-button>
          <n-button size="small" type="primary" :disabled="!dirty || tuning" :loading="saving" @click="save">保存参数</n-button>
        </n-space>
        <n-tag v-if="dirty" size="small" type="warning">未保存</n-tag>
        <n-tag v-else size="small" type="success">已同步</n-tag>
      </div>
      <p class="hint">{{ isStrata ? "Strata 自动分配显存与专家路由；空值由引擎决定。" : "llama.cpp 参数留空表示使用引擎默认值。" }}修改在下次启动时生效。</p>
      <div class="preset-bar">
        <n-select v-model:value="selectedPreset" :options="presetOptions" size="small" clearable placeholder="选择自定义预设" class="preset-select" @focus="loadPresets" />
        <n-button size="small" :disabled="!selectedPreset" @click="applyPreset">套用</n-button>
        <n-button size="small" :disabled="!selectedPreset" :loading="presetBusy" @click="deletePreset">删除</n-button>
        <n-input v-model:value="presetName" size="small" maxlength="80" placeholder="新预设名称" class="preset-name" @keyup.enter="savePreset" />
        <n-button size="small" :disabled="!presetName.trim()" :loading="presetBusy" @click="savePreset">存为预设</n-button>
      </div>

      <n-grid :x-gap="12" :y-gap="2" cols="1 m:2">
        <n-gi v-for="field in commonFields" :key="field.key" :span="field.wide ? 2 : 1">
          <n-form-item :label="field.label" label-placement="left" size="small" :show-feedback="false">
            <n-select v-if="field.options" v-model:value="tune.params[field.key]" size="small" :options="field.options.map((value) => ({ label: value || '（引擎默认）', value }))" />
            <n-input v-else v-model:value="tune.params[field.key]" size="small" clearable />
          </n-form-item>
        </n-gi>
        <n-gi :span="2">
          <n-form-item label="视觉投影 mmproj" label-placement="left" size="small" :show-feedback="false">
            <n-input v-model:value="tune.mmproj" size="small" clearable placeholder="可选，视觉模型投影文件路径" />
          </n-form-item>
        </n-gi>
      </n-grid>

      <n-collapse class="advanced">
        <n-collapse-item title="高级参数与启动开关" name="advanced">
          <n-grid :x-gap="12" :y-gap="2" cols="1 m:2">
            <n-gi v-for="field in advancedFields" :key="field.key" :span="field.wide ? 2 : 1">
              <n-form-item :label="field.label" label-placement="left" size="small" :show-feedback="false">
                <n-select v-if="field.options" v-model:value="tune.params[field.key]" size="small" :options="field.options.map((value) => ({ label: value || '（引擎默认）', value }))" />
                <n-input v-else v-model:value="tune.params[field.key]" size="small" clearable />
              </n-form-item>
            </n-gi>
            <n-gi :span="2">
              <n-form-item label="额外参数" label-placement="left" size="small" :show-feedback="false">
                <n-input v-model:value="tune.params.extra" size="small" clearable placeholder="原样追加到引擎命令行末尾" />
              </n-form-item>
            </n-gi>
          </n-grid>
          <n-space size="small" wrap>
            <n-checkbox v-for="item in boolFields" :key="item.key" v-model:checked="tune.params[item.key]" size="small">{{ item.label }}</n-checkbox>
          </n-space>
        </n-collapse-item>
      </n-collapse>
      <n-alert v-if="tune.description" class="description" type="info" :show-icon="false">{{ tune.description }}</n-alert>
    </div>
  </n-spin>
</template>

<style scoped>
.tune-panel { min-height: 260px; }
.preset-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 7px; margin-bottom: 12px; }
.preset-select { width: 180px; }
.preset-name { width: 160px; }
.tune-toolbar { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 8px; }
.hint { margin: 0 0 14px; color: #828da1; font-size: 12px; }
.advanced { margin-top: 8px; }
.description { margin-top: 14px; white-space: pre-wrap; }
:deep(.n-form-item-label) { color: #9ca8bc; font-size: 11px; }
</style>
