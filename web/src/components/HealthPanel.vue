<script setup lang="ts">
import { ref, watch } from "vue";
import { NCard, NButton, NInput, NTag, NSpace } from "naive-ui";
import { api, type ScriptHealth } from "../api";

const props = withDefaults(defineProps<{ initialPath?: string }>(), { initialPath: "" });
const path = ref(props.initialPath);
const result = ref<ScriptHealth | null>(null);
const busy = ref(false);
const error = ref("");
let requestSerial = 0;

async function check(): Promise<void> {
  const p = path.value.trim();
  if (!p) return;
  const serial = ++requestSerial;
  busy.value = true;
  result.value = null;
  error.value = "";
  try {
    const r = await api.scriptHealth(p);
    if (serial !== requestSerial) return;
    result.value = r;
  } catch (e) {
    if (serial === requestSerial) error.value = String(e);
  } finally {
    if (serial === requestSerial) busy.value = false;
  }
}

watch(() => props.initialPath, (value) => {
  requestSerial += 1; // 让旧请求的结果作废
  path.value = value;
  result.value = null;
  error.value = "";
  if (value) void check();
}, { immediate: true });
</script>

<template>
  <n-card title="脚本体检" size="small">
    <template #header-extra>
      <span class="muted">主 crate 引用校验：主模型 / Strata 配置 / 伴随文件</span>
    </template>
    <n-space vertical size="small">
      <n-space size="small" :wrap="false">
        <n-input v-model:value="path" placeholder="脚本文件路径" @keyup.enter="check" />
        <n-button type="primary" :loading="busy" @click="check">体检</n-button>
      </n-space>
      <n-space v-if="result" size="small" vertical>
        <n-space size="small">
          <n-tag :type="result.healthy ? 'success' : result.kind ? 'error' : 'warning'" size="small">
            {{ result.healthy ? "健康" : result.kind ? "已失效" : "种类未知" }}
          </n-tag>
          <n-tag v-if="result.kind" size="small" type="info">{{ result.kind }}</n-tag>
        </n-space>
        <div v-if="result.reason" class="reason">{{ result.reason }}</div>
      </n-space>
      <div v-if="error" class="reason">体检失败：{{ error }}</div>
    </n-space>
  </n-card>
</template>

<style scoped>
.muted { color: #8a92a6; font-size: 12px; }
.reason { color: #e2a07d; font-size: 12px; }
</style>
