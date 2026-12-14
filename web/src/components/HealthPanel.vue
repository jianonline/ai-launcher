<script setup lang="ts">
import { ref } from "vue";
import { NCard, NButton, NInput, NTag, NSpace } from "naive-ui";
import { api, type ScriptHealth } from "../api";

const path = ref("");
const result = ref<ScriptHealth | null>(null);
const busy = ref(false);

async function check(): Promise<void> {
  const p = path.value.trim();
  if (!p) return;
  busy.value = true;
  result.value = null;
  try {
    result.value = await api.scriptHealth(p);
  } finally {
    busy.value = false;
  }
}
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
    </n-space>
  </n-card>
</template>

<style scoped>
.muted { color: #8a92a6; font-size: 12px; }
.reason { color: #e2a07d; font-size: 12px; }
</style>