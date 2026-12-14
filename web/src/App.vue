<script setup lang="ts">
import { onMounted, ref } from "vue";
import { NConfigProvider, NMessageProvider, NDialogProvider, NTag, NSpace, darkTheme, zhCN, dateZhCN } from "naive-ui";
import { api, type AppInfo } from "./api";
import ScriptList from "./components/ScriptList.vue";
import TelemetryPanel from "./components/TelemetryPanel.vue";
import LogViewer from "./components/LogViewer.vue";
import TunePanel from "./components/TunePanel.vue";
import SettingsPanel from "./components/SettingsPanel.vue";
import ModelLibrary from "./components/ModelLibrary.vue";
import RuntimeBar from "./components/RuntimeBar.vue";
import EngineManagerPanel from "./components/EngineManagerPanel.vue";

type Page = "models" | "library" | "engines" | "monitor" | "logs" | "tune" | "settings";
const page = ref<Page>("models");
const logPath = ref("");
const info = ref<AppInfo | null>(null);
const infoError = ref("");
const NAV: { id: Exclude<Page, "settings">; icon: string; label: string }[] = [
  { id: "models", icon: "▦", label: "模型" },
  { id: "library", icon: "★", label: "模型库" },
  { id: "tune", icon: "⚙", label: "调参" },
  { id: "monitor", icon: "◫", label: "监测" },
  { id: "engines", icon: "▣", label: "引擎" },
  { id: "logs", icon: "≡", label: "日志" },
];

onMounted(async () => {
  try {
    info.value = await api.appInfo();
  } catch (e) {
    infoError.value = String(e);
  }
});

function openScriptLog(path: string): void {
  logPath.value = path;
  page.value = "logs";
}
</script>

<template>
  <n-config-provider :theme="darkTheme" :locale="zhCN" :date-locale="dateZhCN">
    <!-- useMessage 的祖先链要求：业务组件都在用它，缺了会抛错白屏 -->
    <n-message-provider>
      <!-- ScriptList 用 useDialog 做删除确认，缺 provider 会 setup 直接抛错整页白屏 -->
      <n-dialog-provider>
      <div class="app-frame">
        <nav class="rail" aria-label="主导航">
          <div class="brand" title="AI Launcher">AI</div>
          <button
            v-for="item in NAV"
            :key="item.id"
            class="rail-button"
            :class="{ active: page === item.id }"
            @click="page = item.id"
          >
            <span class="rail-icon" aria-hidden="true">{{ item.icon }}</span>
            <span>{{ item.label }}</span>
          </button>
          <button
            class="rail-button settings-button"
            :class="{ active: page === 'settings' }"
            title="设置"
            @click="page = 'settings'"
          >
            <span class="rail-icon" aria-hidden="true">⚙</span>
            <span>设置</span>
          </button>
        </nav>

        <main class="workspace">
          <div class="shell">
            <header class="topbar">
              <h1>AI Launcher <small>Tauri v2 · Vue 3 · Naive UI</small></h1>
              <n-space size="small" v-if="info">
                <n-tag type="info" size="small">v{{ info.version }}</n-tag>
                <n-tag size="small">{{ info.os }}/{{ info.arch }}</n-tag>
              </n-space>
              <n-tag v-else-if="infoError" type="error" size="small">{{ infoError }}</n-tag>
            </header>

            <SettingsPanel v-if="page === 'settings'" :info="info" />
            <EngineManagerPanel v-else-if="page === 'engines'" />
            <template v-else>
              <div v-show="page === 'models'">
                <ScriptList @open-log="openScriptLog" />
              </div>
              <div v-show="page === 'monitor'">
                <TelemetryPanel />
              </div>
              <LogViewer v-show="page === 'logs'" :initial-path="logPath" />
              <TunePanel v-show="page === 'tune'" />
              <ModelLibrary v-if="page === 'library'" />
            </template>
          </div>
          <RuntimeBar />
        </main>
      </div>
      </n-dialog-provider>
    </n-message-provider>
  </n-config-provider>
</template>

<style>
:root { color-scheme: dark; }
* { box-sizing: border-box; }
body { margin: 0; background: #101014; }
button, input { font: inherit; }
.app-frame { display: grid; grid-template-columns: 76px minmax(0, 1fr); min-height: 100vh; }
.rail {
  position: sticky; top: 0; height: 100vh; padding: 14px 9px;
  display: flex; flex-direction: column; gap: 9px;
  background: #15151b; border-right: 1px solid #292933;
}
.brand {
  width: 42px; height: 42px; margin: 0 auto 14px; border-radius: 12px;
  display: grid; place-items: center; font-weight: 800; letter-spacing: -1px;
  color: #101014; background: #8bb8ff;
}
.rail-button {
  width: 100%; min-height: 52px; padding: 6px 2px; border: 0; border-radius: 10px;
  display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 4px;
  color: #9ca3b5; background: transparent; cursor: pointer; font-size: 11px;
}
.rail-button:hover { color: #e5e9f2; background: #20202a; }
.rail-button.active { color: #a9c9ff; background: #23324a; }
.rail-icon { font-size: 22px; line-height: 1; }
.settings-button { margin-top: auto; }
.workspace { display: flex; min-width: 0; flex-direction: column; }
.shell { flex: 1; width: 100%; max-width: 1400px; margin: 0 auto; padding: 18px 22px 30px; }
.topbar { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 14px; }
.topbar h1 { font-size: 17px; margin: 0; }
.topbar small { color: #8a92a6; font-weight: normal; margin-left: 8px; font-size: 12px; }
@media (max-width: 720px) {
  .app-frame { grid-template-columns: 62px minmax(0, 1fr); }
  .rail { padding-inline: 6px; }
  .shell { padding-inline: 12px; }
  .topbar small { display: none; }
}
</style>
