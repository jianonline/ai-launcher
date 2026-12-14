<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import {
  NAlert, NButton, NCard, NFormItem, NGrid, NGi, NInput, NInputNumber,
  NSpin, NSwitch, NTag, useMessage,
} from "naive-ui";
import { api, type AppConfig, type AppInfo } from "../api";

defineProps<{ info: AppInfo | null }>();
type Section = "engine" | "network" | "general" | "about";
const section = ref<Section>("engine");
const config = ref<AppConfig | null>(null);
const loading = ref(true);
const saving = ref(false);
const loadError = ref("");
const savedSnapshot = ref("");
const message = useMessage();
const MENU: { id: Section; icon: string; title: string; subtitle: string }[] = [
  { id: "engine", icon: "▣", title: "引擎", subtitle: "模型与绘图引擎路径" },
  { id: "network", icon: "⌁", title: "网络", subtitle: "代理、令牌与局域网" },
  { id: "general", icon: "☷", title: "通用", subtitle: "启动、日志与更新" },
  { id: "about", icon: "ⓘ", title: "关于", subtitle: "版本与项目信息" },
];
const currentTitle = computed(() => MENU.find((item) => item.id === section.value)?.title ?? "设置");
const dirty = computed(() =>
  config.value !== null && JSON.stringify(config.value) !== savedSnapshot.value
);

async function load() {
  loading.value = true;
  loadError.value = "";
  try {
    config.value = await api.getAppConfig();
    savedSnapshot.value = JSON.stringify(config.value);
  } catch (e) {
    loadError.value = String(e);
  } finally {
    loading.value = false;
  }
}

async function save() {
  if (!config.value || saving.value) return;
  saving.value = true;
  try {
    await api.setAppConfig(config.value);
    savedSnapshot.value = JSON.stringify(config.value);
    message.success("设置已保存到 config.json");
  } catch (e) {
    message.error(String(e));
  } finally {
    saving.value = false;
  }
}

onMounted(load);
</script>

<template>
  <div class="settings-layout">
    <aside class="settings-menu" aria-label="设置分类">
      <div class="menu-heading">设置</div>
      <button
        v-for="item in MENU"
        :key="item.id"
        class="menu-item"
        :class="{ active: section === item.id }"
        @click="section = item.id"
      >
        <span class="menu-icon" aria-hidden="true">{{ item.icon }}</span>
        <span><strong>{{ item.title }}</strong><small>{{ item.subtitle }}</small></span>
      </button>
    </aside>

    <section class="settings-content">
      <div class="settings-heading">
        <div><h2>{{ currentTitle }}</h2><p>更改仅写入本机配置，不影响启动脚本。</p></div>
        <n-tag v-if="dirty" type="warning" size="small">未保存</n-tag>
        <n-tag v-else-if="config" type="success" size="small">已同步</n-tag>
      </div>

      <n-spin :show="loading">
        <n-alert v-if="loadError" type="error" title="配置读取失败" style="margin-bottom: 14px">
          {{ loadError }}
        </n-alert>

        <template v-if="config">
          <n-card v-if="section === 'engine'" title="引擎路径" size="small">
            <n-grid :x-gap="16" :y-gap="4" cols="1 m:2" responsive="screen">
              <n-gi><n-form-item label="llama.cpp bin 目录"><n-input v-model:value="config.llama_path" placeholder="留空 = 使用脚本默认值" /></n-form-item></n-gi>
              <n-gi><n-form-item label="sd.cpp 目录"><n-input v-model:value="config.sd_path" placeholder="留空 = 使用脚本默认值" /></n-form-item></n-gi>
              <n-gi><n-form-item label="ComfyUI 工作目录"><n-input v-model:value="config.comfy_path" placeholder="留空 = 自动探测" /></n-form-item></n-gi>
              <n-gi><n-form-item label="Strata 安装根目录"><n-input v-model:value="config.strata_path" placeholder="留空 = 自动探测" /></n-form-item></n-gi>
              <n-gi><n-form-item label="Strata API Key"><n-input v-model:value="config.strata_api_key" type="password" show-password-on="click" placeholder="可选，统一用于 Strata 启动" /></n-form-item></n-gi>
              <n-gi><n-form-item label="出图目录"><n-input v-model:value="config.output_path" placeholder="留空 = ComfyUI output" /></n-form-item></n-gi>
            </n-grid>
            <n-form-item label="ComfyUI 纯净模式">
              <n-switch v-model:value="config.comfy_pure" />
              <span class="field-hint">不加载会接管整个网页界面的插件</span>
            </n-form-item>
          </n-card>

          <template v-else-if="section === 'network'">
            <n-card title="下载与访问" size="small" style="margin-bottom: 14px">
              <n-form-item label="下载代理"><n-input v-model:value="config.proxy" placeholder="例如 http://127.0.0.1:7890，留空 = 直连" /></n-form-item>
              <n-grid :x-gap="16" :y-gap="4" cols="1 m:2" responsive="screen">
                <n-gi><n-form-item label="HuggingFace Token"><n-input v-model:value="config.hf_token" type="password" show-password-on="click" placeholder="可选" /></n-form-item></n-gi>
                <n-gi><n-form-item label="GitHub Token"><n-input v-model:value="config.github_token" type="password" show-password-on="click" placeholder="可选，提高 API 限流上限" /></n-form-item></n-gi>
              </n-grid>
            </n-card>
            <n-card title="局域网与统一路由" size="small">
              <n-form-item label="允许局域网访问"><n-switch v-model:value="config.lan_share" /><span class="field-hint">服务监听 0.0.0.0</span></n-form-item>
              <n-grid v-if="config.lan_share" :x-gap="16" :y-gap="4" cols="1 m:3" responsive="screen">
                <n-gi><n-form-item label="对话端口"><n-input v-model:value="config.lan_port_chat" /></n-form-item></n-gi>
                <n-gi><n-form-item label="Strata 端口"><n-input v-model:value="config.lan_port_strata" /></n-form-item></n-gi>
                <n-gi><n-form-item label="绘图端口"><n-input v-model:value="config.lan_port_draw" /></n-form-item></n-gi>
              </n-grid>
              <n-form-item label="OpenAI 兼容统一路由"><n-switch v-model:value="config.router_enabled" /></n-form-item>
              <n-form-item v-if="config.router_enabled" label="路由监听端口"><n-input v-model:value="config.router_port" style="max-width: 220px" /></n-form-item>
            </n-card>
          </template>

          <n-card v-else-if="section === 'general'" title="应用行为" size="small">
            <n-form-item label="模型启动后打开浏览器"><n-switch v-model:value="config.open_browser" /></n-form-item>
            <n-form-item label="日志保留天数">
              <n-input-number v-model:value="config.log_retention_days" :min="0" :max="365" style="width: 160px" />
              <span class="field-hint">0 = 不自动清理</span>
            </n-form-item>
            <n-form-item label="启动时检查新版本"><n-switch v-model:value="config.auto_check_update" /></n-form-item>
            <n-form-item label="检测到新版本后自动下载"><n-switch v-model:value="config.auto_update" :disabled="!config.auto_check_update" /></n-form-item>
          </n-card>

          <n-card v-else title="AI Launcher" size="small">
            <div class="about-hero"><div class="about-logo">AI</div><div><h3>AI Launcher</h3><p>本地模型启动、调参与统一路由工具</p></div></div>
            <div class="about-grid">
              <span>当前版本</span><strong>v{{ info?.version ?? "未知" }}</strong>
              <span>运行平台</span><strong>{{ info ? info.os + " / " + info.arch : "未知" }}</strong>
              <span>界面技术</span><strong>Tauri v2 · Vue 3 · Naive UI</strong>
              <span>项目仓库</span><a href="https://github.com/jianonline/ai-launcher" target="_blank" rel="noreferrer">github.com/jianonline/ai-launcher</a>
            </div>
            <n-alert type="info" :bordered="false" style="margin-top: 18px">当前为 Tauri v2 迁移分支；原 egui 版核心逻辑继续复用。</n-alert>
          </n-card>

          <div v-if="section !== 'about'" class="settings-actions">
            <n-button :disabled="!dirty || saving" @click="load">放弃更改</n-button>
            <n-button type="primary" :loading="saving" :disabled="!dirty" @click="save">保存更改</n-button>
          </div>
        </template>
      </n-spin>
      <n-button v-if="loadError && !config" style="margin-top: 12px" @click="load">重试</n-button>
    </section>
  </div>
</template>

<style scoped>
.settings-layout { display: grid; grid-template-columns: 210px minmax(0, 1fr); gap: 20px; align-items: start; }
.settings-menu { padding: 12px 8px; border: 1px solid #2b2b36; border-radius: 12px; background: #17171e; }
.menu-heading { padding: 4px 12px 12px; color: #848ca0; font-size: 12px; letter-spacing: 2px; }
.menu-item {
  width: 100%; border: 0; border-radius: 8px; padding: 11px 10px; margin-bottom: 4px;
  display: flex; align-items: center; gap: 11px; text-align: left;
  color: #b2b8c8; background: transparent; cursor: pointer;
}
.menu-item:hover { background: #22222c; }
.menu-item.active { color: #b5d1ff; background: #24344e; }
.menu-item strong, .menu-item small { display: block; }
.menu-item strong { font-size: 14px; font-weight: 500; }
.menu-item small { margin-top: 3px; color: #7e879b; font-size: 11px; }
.menu-icon { width: 20px; text-align: center; font-size: 19px; }
.settings-content { min-width: 0; }
.settings-heading { display: flex; align-items: center; gap: 10px; margin-bottom: 14px; }
.settings-heading > div:first-child { flex: 1; }
.settings-heading h2 { margin: 0 0 5px; font-size: 20px; }
.settings-heading p { margin: 0; color: #858da0; font-size: 12px; }
.field-hint { margin-left: 12px; color: #858da0; font-size: 12px; }
.settings-actions { display: flex; justify-content: flex-end; gap: 10px; margin-top: 16px; }
.about-hero { display: flex; align-items: center; gap: 14px; margin-bottom: 22px; }
.about-logo { width: 54px; height: 54px; display: grid; place-items: center; border-radius: 15px; background: #8bb8ff; color: #101014; font-weight: 800; font-size: 20px; }
.about-hero h3 { margin: 0 0 4px; font-size: 20px; }
.about-hero p { margin: 0; color: #8e96a9; }
.about-grid { display: grid; grid-template-columns: 100px minmax(0, 1fr); gap: 13px 16px; font-size: 13px; }
.about-grid > span { color: #8e96a9; }
.about-grid a { color: #8bb8ff; overflow-wrap: anywhere; }
@media (max-width: 900px) {
  .settings-layout { grid-template-columns: 150px minmax(0, 1fr); gap: 12px; }
  .menu-item small { display: none; }
}
</style>
