<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useMessage } from "naive-ui";
import { NCard, NButton, NSelect, NInput, NInputGroup, NFormItem, NGrid, NGi, NTag, NCheckbox, NSpace } from "naive-ui";
import { api, type ModelScriptRow, type TuneParams } from "../api";

const message = useMessage();
const scripts = ref<ModelScriptRow[]>([]);
const pickedPath = ref<string | null>(null);
const params = ref<TuneParams | null>(null);
const kind = ref("");
// 已加载参数所属的脚本路径：保存/寻优只对它生效，切换脚本后旧参数不得串写。
const loadedPath = ref<string | null>(null);
let requestSerial = 0;
const loading = ref(false);
const saving = ref(false);
const tuning = ref(false);
const savedSnapshot = ref<string>("");

const llamaScripts = computed(() => scripts.value.filter((s) => s.kind.includes("llama")));
const scriptOptions = computed(() =>
  llamaScripts.value.map((s) => ({ label: `${s.num} ${s.name}`, value: s.path }))
);
const dirty = computed(() =>
  params.value !== null && JSON.stringify(params.value) !== savedSnapshot.value
);

// 切换脚本：丢弃旧参数状态（有未保存修改先确认），避免 A 的参数写进 B。
watch(pickedPath, (value) => {
  if (value === loadedPath.value) return;
  if (dirty.value && !window.confirm("当前脚本参数有未保存修改，确定切换并丢弃吗？")) {
    pickedPath.value = loadedPath.value;
    return;
  }
  params.value = null;
  kind.value = "";
  savedSnapshot.value = "";
});

// 自动寻优：跑 llama-bench 实测（每个组合最多 90s），结果只填表单，保存仍要手动点。
async function runAutoTune() {
  const target = loadedPath.value;
  if (!target || tuning.value) return;
  tuning.value = true;
  const serial = ++requestSerial;
  message.info("自动寻优运行中：llama-bench 逐组合实测，可能需要几分钟…");
  try {
    const t = await api.autoTuneScript(target);
    if (serial !== requestSerial || loadedPath.value !== target) return;
    if (t.params) {
      params.value = t.params;
      message.success("寻优完成，已按实测最优参数填入（未保存，确认后点「保存」）");
    } else {
      message.warning("寻优返回为空");
    }
  } catch (e) {
    message.error(String(e));
  } finally {
    tuning.value = false;
  }
}

// 字段定义驱动渲染：key 对应 TuneParams；options 有值则渲染下拉（空串=引擎默认/不写入）。
interface FieldDef {
  key: keyof TuneParams;
  label: string;
  group: string;
  options?: string[];
}
const FIELDS: FieldDef[] = [
  // 上下文与缓存
  { key: "ctx", label: "上下文 -c", group: "上下文 / 缓存" },
  { key: "kv", label: "KV 量化 -ctk/-ctv", group: "上下文 / 缓存", options: ["", "f16", "q8_0", "q4_0", "q4_1", "q5_0", "q5_1"] },
  { key: "fa", label: "Flash Attention -fa", group: "上下文 / 缓存", options: ["", "auto", "on", "off"] },
  { key: "parallel", label: "并行数 -np", group: "上下文 / 缓存" },
  { key: "kv_unified", label: "KV 统一池", group: "上下文 / 缓存", options: ["", "on", "off"] },
  { key: "context_shift", label: "上下文位移", group: "上下文 / 缓存", options: ["", "on", "off"] },
  // 性能与分层
  { key: "ngl", label: "GPU 层数 -ngl", group: "性能 / 分层" },
  { key: "threads", label: "线程 -t", group: "性能 / 分层" },
  { key: "batch", label: "批 -b", group: "性能 / 分层" },
  { key: "ubatch", label: "微批 -ub", group: "性能 / 分层" },
  { key: "n_cpu_moe", label: "MoE CPU 层", group: "性能 / 分层" },
  { key: "split_mode", label: "分片模式 -sm", group: "性能 / 分层" },
  { key: "main_gpu", label: "主 GPU -mg", group: "性能 / 分层" },
  // fit 自适应
  { key: "fit", label: "fit 开关", group: "fit 自适应", options: ["", "on", "off"] },
  { key: "fit_target", label: "显存目标 -fitt", group: "fit 自适应" },
  { key: "fit_ctx", label: "上下文上限 -fitc", group: "fit 自适应" },
  { key: "cache_ram", label: "缓存入内存 -cram", group: "fit 自适应" },
  { key: "cache_reuse", label: "缓存复用", group: "fit 自适应" },
  // 推理行为
  { key: "think", label: "思考模式 --reasoning", group: "推理行为", options: ["", "auto", "on", "off"] },
  { key: "reasoning_format", label: "思考格式", group: "推理行为", options: ["", "auto", "deepseek", "deepseek-legacy", "none"] },
  { key: "reasoning_budget", label: "思考预算", group: "推理行为" },
  { key: "reasoning_effort", label: "思考力度", group: "推理行为", options: ["", "minimal", "low", "medium", "high", "xhigh", "max"] },
  { key: "api_key", label: "API Key", group: "推理行为" },
  // 多模态 / 投机解码
  { key: "mmproj", label: "视觉投影 --mmproj", group: "多模态 / 投机" },
  { key: "shard", label: "分片伴随文件", group: "多模态 / 投机" },
  { key: "spec_type", label: "投机类型 --spec-type", group: "多模态 / 投机" },
  { key: "spec_draft_n_max", label: "投机上限", group: "多模态 / 投机" },
];

const GROUPS = ["上下文 / 缓存", "性能 / 分层", "fit 自适应", "推理行为", "多模态 / 投机"];

const SWITCHES: { key: keyof TuneParams; label: string }[] = [
  { key: "jinja", label: "--jinja 模板" },
  { key: "no_mmap", label: "--no-mmap" },
  { key: "mlock", label: "--mlock 锁内存" },
  { key: "no_warmup", label: "--no-warmup" },
];

async function refreshScripts(): Promise<void> {
  try {
    scripts.value = await api.listModelScripts();
  } catch (e) {
    message.error("扫描失败：" + String(e));
  }
}
void refreshScripts();

async function load(): Promise<void> {
  const target = pickedPath.value;
  if (!target) return;
  loading.value = true;
  const serial = ++requestSerial;
  try {
    const t = await api.getScriptTune(target);
    if (serial !== requestSerial) return;
    kind.value = t.kind;
    if (t.params) {
      params.value = t.params;
      savedSnapshot.value = JSON.stringify(t.params);
      loadedPath.value = target;
    } else {
      params.value = null;
      loadedPath.value = null;
      message.warning("该脚本不是 llama.cpp 组（strata 请用 Strata 专用页）");
    }
  } catch (e) {
    if (serial === requestSerial) message.error(String(e));
  } finally {
    if (serial === requestSerial) loading.value = false;
  }
}

async function save(): Promise<void> {
  const target = loadedPath.value;
  if (!target || !params.value || target !== pickedPath.value) return;
  saving.value = true;
  try {
    await api.setScriptTune(pickedPath.value, params.value);
    savedSnapshot.value = JSON.stringify(params.value);
    message.success("已写回脚本");
  } catch (e) {
    message.error("保存失败：" + String(e));
  } finally {
    saving.value = false;
  }
}

function toggleBool(key: keyof TuneParams): void {
  if (!params.value) return;
  const cur = params.value[key] as boolean;
  (params.value[key] as boolean) = !cur;
}
</script>

<template>
  <n-card title="调参" size="small">
    <template #header-extra>
      <n-space size="small">
        <n-tag v-if="dirty" type="warning" size="small">有未保存修改</n-tag>
        <n-tag v-else-if="kind" type="success" size="small">{{ kind }} · 已同步</n-tag>
      </n-space>
    </template>

    <n-input-group>
      <n-select v-model:value="pickedPath" filterable placeholder="选择 llama 脚本" :options="scriptOptions" :loading="loading" />
      <n-button :loading="loading" @click="load">读取参数</n-button>
      <n-button type="warning" :disabled="!pickedPath" :loading="tuning" @click="runAutoTune">⚡ 自动寻优</n-button>
      <n-button type="primary" :disabled="!dirty" :loading="saving" @click="save">保存</n-button>
    </n-input-group>

    <template v-if="params">
      <n-grid :x-gap="16" :y-gap="4" cols="1 m:2 l:3">
        <n-gi v-for="g in GROUPS" :key="g" :span="1">
          <div class="group-title">{{ g }}</div>
          <n-form-item v-for="f in FIELDS.filter((x) => x.group === g)" :key="f.key" :label="f.label" label-placement="left" size="small" :show-feedback="false">
            <n-select
              v-if="f.options"
              v-model:value="params[f.key] as string"
              size="small"
              :options="f.options.map((o) => ({ label: o === '' ? '（引擎默认）' : o, value: o }))"
            />
            <n-input v-else v-model:value="params[f.key] as string" size="small" />
          </n-form-item>
        </n-gi>
      </n-grid>
      <div class="group-title">启动开关</div>
      <n-space size="small">
        <n-checkbox v-for="sw in SWITCHES" :key="sw.key" :checked="params[sw.key] as boolean" @update:checked="() => toggleBool(sw.key)">
          {{ sw.label }}
        </n-checkbox>
      </n-space>
    </template>
    <p v-else class="muted">选一个脚本读取当前参数；空值 = 保留脚本原样，保存时只改 llama-server 行。</p>
  </n-card>
</template>

<style scoped>
.group-title { color: #9fb4d8; font-size: 12px; margin: 10px 0 6px; border-bottom: 1px solid #262b36; padding-bottom: 3px; }
.muted { color: #8a92a6; font-size: 12px; }
</style>
