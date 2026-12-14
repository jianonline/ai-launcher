<script setup lang="ts">
import { onMounted, ref } from "vue";
import { NConfigProvider, NMessageProvider, NGrid, NGi, NTag, NSpace, darkTheme, zhCN, dateZhCN } from "naive-ui";
import { api, type AppInfo } from "./api";
import ScriptList from "./components/ScriptList.vue";
import TelemetryPanel from "./components/TelemetryPanel.vue";
import LogViewer from "./components/LogViewer.vue";
import HealthPanel from "./components/HealthPanel.vue";
import TunePanel from "./components/TunePanel.vue";

const info = ref<AppInfo | null>(null);
const infoError = ref("");

onMounted(async () => {
  try {
    info.value = await api.appInfo();
  } catch (e) {
    infoError.value = String(e);
  }
});
</script>

<template>
  <n-config-provider :theme="darkTheme" :locale="zhCN" :date-locale="dateZhCN">
    <!-- useMessage 的祖先链要求：ScriptList / TunePanel 都在用它，缺了会抛错白屏 -->
    <n-message-provider>
    <div class="shell">
      <header class="topbar">
        <h1>AI Launcher <small>Tauri v2 · Vue 3 · Naive UI</small></h1>
        <n-space size="small" v-if="info">
          <n-tag type="info" size="small">v{{ info.version }}</n-tag>
          <n-tag size="small">{{ info.os }}/{{ info.arch }}</n-tag>
        </n-space>
        <n-tag v-else-if="infoError" type="error" size="small">{{ infoError }}</n-tag>
      </header>

      <n-grid :x-gap="14" :y-gap="14" cols="1 l:2" responsive="screen">
        <n-gi span="1 l:1">
          <ScriptList />
        </n-gi>
        <n-gi span="1 l:1">
          <TelemetryPanel />
        </n-gi>
        <n-gi span="2">
          <LogViewer />
        </n-gi>
        <n-gi span="2">
          <HealthPanel />
        </n-gi>
        <n-gi span="2">
          <TunePanel />
        </n-gi>
      </n-grid>
    </div>
    </n-message-provider>
  </n-config-provider>
</template>

<style>
:root { color-scheme: dark; }
body { margin: 0; background: #101014; }
.shell { max-width: 1400px; margin: 0 auto; padding: 18px 22px 30px; }
.topbar { display: flex; align-items: center; justify-content: space-between; margin-bottom: 14px; }
.topbar h1 { font-size: 17px; margin: 0; }
.topbar small { color: #8a92a6; font-weight: normal; margin-left: 8px; font-size: 12px; }
</style>