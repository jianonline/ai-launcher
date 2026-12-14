<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import {
  NAlert, NButton, NCard, NFormItem, NGrid, NGi, NInput, NInputNumber,
  NInputGroup, NModal, NSelect, NSpin, NSwitch, NTag, useMessage,
} from "naive-ui";
import {
  api, type AppConfig, type AppInfo, type AppUpdateStatus, type EnginePathStatus,
  type LibraryModelRow, type RouterLogEntry, type RouterStatus,
} from "../api";

const props = defineProps<{ info: AppInfo | null }>();
type Section = "engine" | "network" | "general" | "about";
type PathKey = "llama_path" | "sd_path" | "comfy_path" | "strata_path" | "output_path";
type PortKey = "lan_port_chat" | "lan_port_strata" | "lan_port_draw" | "router_port";
const PORT_LABELS: Record<PortKey, string> = {
  lan_port_chat: "对话端口", lan_port_strata: "Strata 端口",
  lan_port_draw: "绘图端口", router_port: "路由端口",
};
const PATH_ROWS: { key: PathKey; kind: string; label: string; placeholder: string }[] = [
  { key: "llama_path", kind: "llama", label: "llama.cpp bin 目录", placeholder: "留空 = 使用脚本默认值" },
  { key: "sd_path", kind: "sd", label: "sd.cpp 目录", placeholder: "留空 = 使用脚本默认值" },
  { key: "comfy_path", kind: "comfy", label: "ComfyUI 工作目录", placeholder: "留空 = 自动探测" },
  { key: "strata_path", kind: "strata", label: "Strata 安装根目录", placeholder: "留空 = 自动探测" },
  { key: "output_path", kind: "output", label: "出图目录", placeholder: "留空 = ComfyUI output" },
];
const MENU: { id: Section; icon: string; title: string; subtitle: string }[] = [
  { id: "engine", icon: "▣", title: "引擎", subtitle: "模型与绘图引擎路径" },
  { id: "network", icon: "⇄", title: "网络", subtitle: "代理、令牌与局域网" },
  { id: "general", icon: "☷", title: "通用", subtitle: "启动、日志与更新" },
  { id: "about", icon: "ⓘ", title: "关于", subtitle: "版本与项目信息" },
];

const section = ref<Section>("engine");
const config = ref<AppConfig | null>(null);
const loading = ref(true);
const saving = ref(false);
const loadError = ref("");
const savedSnapshot = ref("");
const message = useMessage();
const pathStatus = ref<Partial<Record<PathKey, EnginePathStatus>>>({});
const checkingPaths = ref<PathKey[]>([]);
const pathValidationSeq: Record<PathKey, number> = { llama_path: 0, sd_path: 0, comfy_path: 0, strata_path: 0, output_path: 0 };
const lanIps = ref<string[]>([]);
const lanLoading = ref(false);
const firewallOpening = ref(false);
const libraryModels = ref<LibraryModelRow[]>([]);
const libraryLoading = ref(false);
const routerStatus = ref<RouterStatus | null>(null);
const routerLogs = ref<RouterLogEntry[]>([]);
const routerPollError = ref("");
const routerRefreshing = ref(false);
const clearingLogs = ref(false);
const backupBusy = ref<"export" | "import" | null>(null);
const importConfirmVisible = ref(false);
const updateStatus = ref<AppUpdateStatus | null>(null);
const updateError = ref("");
const updateChecking = ref(false);
const releaseOpening = ref(false);
let destroyed = false;
let loadSeq = 0;
let lanSeq = 0;
let librarySeq = 0;
let routerSeq = 0;
let updateSeq = 0;
let autoCheckStarted = false;
let routerTimer: ReturnType<typeof setInterval> | null = null;

const currentTitle = computed(() => MENU.find((item) => item.id === section.value)?.title ?? "设置");
const dirty = computed(() => config.value !== null && JSON.stringify(config.value) !== savedSnapshot.value);
const routerPort = computed(() => config.value?.router_port.trim() || "8000");
const routerBaseUrl = computed(() => `http://127.0.0.1:${routerPort.value}`);
const routerApiUrl = computed(() => `${routerBaseUrl.value}/v1`);
const residentOptions = computed(() => libraryModels.value.map((model) => ({
  label: `${model.name} · ${model.effectiveEngine || model.engine}${model.port ? ` · :${model.port}` : ""}`,
  value: model.name,
})));
const recentRouterLogs = computed(() => routerLogs.value.slice().reverse());
const formattedAssetSize = computed(() => {
  const bytes = updateStatus.value?.assetSize;
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = units[0];
  for (let index = 1; index < units.length && value >= 1024; index += 1) {
    value /= 1024;
    unit = units[index];
  }
  return `${value >= 10 ? value.toFixed(1) : value.toFixed(2)} ${unit}`;
});
const lanLinks = computed(() => {
  if (!config.value) return [];
  const services = [
    { label: "对话", port: config.value.lan_port_chat.trim() },
    { label: "Strata", port: config.value.lan_port_strata.trim() },
    { label: "绘图", port: config.value.lan_port_draw.trim() },
  ];
  return lanIps.value.slice(0, 3).flatMap((ip) => services.map((service) => ({
    ip, label: service.label, url: `http://${ip}:${service.port}`,
  })));
});
const portWarnings = computed(() => {
  if (!config.value) return [];
  return (Object.keys(PORT_LABELS) as PortKey[])
    .map((key) => portConflict(key))
    .filter((warning, index, all) => warning && all.indexOf(warning) === index);
});

function portRangeIssue(key: PortKey): string {
  const value = config.value?.[key].trim() ?? "";
  return /^\d+$/.test(value) && Number(value) >= 1 && Number(value) <= 65535
    ? "" : `${PORT_LABELS[key]}必须是 1–65535 的整数`;
}

function portConflict(key: PortKey): string {
  const cfg = config.value;
  if (!cfg || portRangeIssue(key)) return "";
  const value = Number(cfg[key]);
  const lanKeys: PortKey[] = ["lan_port_chat", "lan_port_strata", "lan_port_draw"];
  if (key === "router_port") {
    if (!cfg.router_enabled) return "";
    const other = lanKeys.find((item) => Number(cfg[item]) === value);
    return other ? `路由端口与${PORT_LABELS[other]}相同，同时启用会发生端口冲突` : "";
  }
  if (!cfg.lan_share) return "";
  const other = lanKeys.find((item) => item !== key && Number(cfg[item]) === value);
  if (other) return `${PORT_LABELS[key]}与${PORT_LABELS[other]}相同，同时运行会发生端口冲突`;
  if (cfg.router_enabled && Number(cfg.router_port) === value) {
    return `${PORT_LABELS[key]}与路由端口相同，同时启用会发生端口冲突`;
  }
  return "";
}

function portIssue(key: PortKey): string {
  return portRangeIssue(key) || portConflict(key);
}

async function load() {
  const seq = ++loadSeq;
  loading.value = true;
  loadError.value = "";
  PATH_ROWS.forEach((row) => { pathValidationSeq[row.key] += 1; });
  try {
    const fresh = await api.getAppConfig();
    if (destroyed || seq !== loadSeq) return;
    config.value = fresh;
    savedSnapshot.value = JSON.stringify(fresh);
    if (fresh.auto_check_update && !autoCheckStarted) {
      autoCheckStarted = true;
      void checkAppUpdate();
    }
    await Promise.all(PATH_ROWS.map((row) => validatePath(row.key, false)));
    if (!destroyed && seq === loadSeq && section.value === "network") refreshNetwork();
  } catch (e) {
    if (!destroyed && seq === loadSeq) loadError.value = String(e);
  } finally {
    if (!destroyed && seq === loadSeq) loading.value = false;
  }
}

async function save() {
  if (!config.value || saving.value) return;
  const invalid = (Object.keys(PORT_LABELS) as PortKey[]).find((key) => portRangeIssue(key));
  if (invalid) { message.error(portRangeIssue(invalid)); return; }
  saving.value = true;
  try {
    await api.setAppConfig(JSON.parse(JSON.stringify(config.value)) as AppConfig);
    const fresh = await api.getAppConfig();
    if (destroyed) return;
    config.value = fresh;
    savedSnapshot.value = JSON.stringify(fresh);
    message.success("设置已保存到 config.json");
    if (portWarnings.value.length) message.warning("配置已保存，但仍有端口冲突提示，请在同时启用前调整");
    void refreshRouter();
  } catch (e) {
    if (!destroyed) message.error(String(e));
  } finally {
    if (!destroyed) saving.value = false;
  }
}

async function exportBackup() {
  if (backupBusy.value || destroyed) return;
  backupBusy.value = "export";
  try {
    const result = await api.exportAppBackup();
    if (destroyed) return;
    if (result === null) {
      message.info("已取消导出");
      return;
    }
    message.success(`备份已导出：${result}`);
  } catch (e) {
    if (!destroyed) message.error(`导出备份失败：${String(e)}`);
  } finally {
    if (!destroyed) backupBusy.value = null;
  }
}

function requestImportBackup() {
  if (!backupBusy.value && !destroyed) importConfirmVisible.value = true;
}

async function importBackup() {
  importConfirmVisible.value = false;
  if (backupBusy.value || destroyed) return;
  backupBusy.value = "import";
  try {
    const result = await api.importAppBackup();
    if (destroyed) return;
    if (result.cancelled) {
      message.info(result.message || "已取消导入");
      return;
    }

    // 导入会替换磁盘上的配置与模型库；所有依赖这些数据的视图都重新读取，
    // 不复用导入前的路径校验、LAN 地址或路由状态。
    await load();
    if (destroyed) return;
    lanSeq += 1;
    librarySeq += 1;
    routerSeq += 1;
    lanLoading.value = false;
    libraryLoading.value = false;
    routerRefreshing.value = false;
    await Promise.all([refreshLanIps(), loadLibraryModels(), refreshRouter()]);
    if (destroyed) return;
    if (section.value !== "network") stopRouterPolling();

    const details = [`已还原 ${result.modelCount} 个模型`];
    if (result.snapshotPath) details.push(`回滚快照：${result.snapshotPath}`);
    message.success(`${result.message || "备份导入成功"}；${details.join("；")}`);
  } catch (e) {
    if (!destroyed) message.error(`导入备份失败：${String(e)}`);
  } finally {
    if (!destroyed) backupBusy.value = null;
  }
}

async function checkAppUpdate() {
  if (updateChecking.value || destroyed) return;
  const seq = ++updateSeq;
  updateChecking.value = true;
  updateError.value = "";
  try {
    const status = await api.checkAppUpdate();
    if (!destroyed && seq === updateSeq) updateStatus.value = status;
  } catch (e) {
    if (!destroyed && seq === updateSeq) {
      updateStatus.value = null;
      updateError.value = String(e);
    }
  } finally {
    if (!destroyed && seq === updateSeq) updateChecking.value = false;
  }
}

async function openAppRelease() {
  if (releaseOpening.value || destroyed) return;
  releaseOpening.value = true;
  try {
    const result = await api.openAppRelease();
    if (!destroyed) message.success(result || "已打开 GitHub 发布页");
  } catch (e) {
    if (!destroyed) message.error(`打开发布页失败：${String(e)}`);
  } finally {
    if (!destroyed) releaseOpening.value = false;
  }
}

async function copyText(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text);
    if (!destroyed) message.success(`已复制${label}`);
  } catch (e) {
    if (!destroyed) message.error(`复制失败：${String(e)}`);
  }
}

function claudeCodeEnv(): string {
  const model = (routerStatus.value?.activeModel || libraryModels.value[0]?.name || "auto").replace(/[\r\n]/g, "");
  if (props.info?.os === "windows") {
    const escape = (value: string) => value.replaceAll("'", "''");
    return `$env:ANTHROPIC_BASE_URL='${escape(routerBaseUrl.value)}'\n$env:ANTHROPIC_AUTH_TOKEN='local'\n$env:ANTHROPIC_MODEL='${escape(model)}'`;
  }
  const escape = (value: string) => value.replaceAll("'", "'\\''");
  return `export ANTHROPIC_BASE_URL='${escape(routerBaseUrl.value)}'\nexport ANTHROPIC_AUTH_TOKEN='local'\nexport ANTHROPIC_MODEL='${escape(model)}'`;
}

async function refreshLanIps() {
  if (lanLoading.value || destroyed) return;
  const seq = ++lanSeq;
  lanLoading.value = true;
  try {
    const ips = await api.getLanIps();
    if (!destroyed && seq === lanSeq) lanIps.value = ips;
  } catch (e) {
    if (!destroyed && seq === lanSeq) message.error(`局域网 IP 获取失败：${String(e)}`);
  } finally {
    if (seq === lanSeq) lanLoading.value = false;
  }
}

async function openFirewall() {
  if (!config.value || firewallOpening.value) return;
  const invalid = (Object.keys(PORT_LABELS) as PortKey[]).find((key) => portRangeIssue(key));
  if (invalid) { message.error(portRangeIssue(invalid)); return; }
  if (dirty.value) { message.warning("请先保存设置，防火墙将使用已保存的端口"); return; }
  firewallOpening.value = true;
  try {
    const result = await api.openLanFirewall();
    if (!destroyed) message.success(result || "防火墙放行命令已执行（仅 private/domain）");
  } catch (e) {
    if (!destroyed) message.error(String(e));
  } finally {
    if (!destroyed) firewallOpening.value = false;
  }
}

async function loadLibraryModels() {
  if (libraryLoading.value || destroyed) return;
  const seq = ++librarySeq;
  libraryLoading.value = true;
  try {
    const models = await api.listLibraryModels();
    if (!destroyed && seq === librarySeq) libraryModels.value = models;
  } catch (e) {
    if (!destroyed && seq === librarySeq) message.error(`模型库读取失败：${String(e)}`);
  } finally {
    if (seq === librarySeq) libraryLoading.value = false;
  }
}

async function refreshRouter() {
  if (routerRefreshing.value || destroyed) return;
  const seq = ++routerSeq;
  routerRefreshing.value = true;
  try {
    const [status, logs] = await Promise.all([api.getRouterStatus(), api.listRouterLogs()]);
    if (!destroyed && seq === routerSeq) {
      routerStatus.value = status;
      routerLogs.value = logs;
      routerPollError.value = "";
    }
  } catch (e) {
    if (!destroyed && seq === routerSeq) routerPollError.value = String(e);
  } finally {
    if (seq === routerSeq) routerRefreshing.value = false;
  }
}

async function clearRouterLogs() {
  if (clearingLogs.value || destroyed) return;
  clearingLogs.value = true;
  try {
    await api.clearRouterLogs();
    if (destroyed) return;
    routerSeq += 1;
    routerRefreshing.value = false;
    await refreshRouter();
    if (!destroyed) message.success("路由请求记录已清空");
  } catch (e) {
    if (!destroyed) message.error(String(e));
  } finally {
    if (!destroyed) clearingLogs.value = false;
  }
}

function startRouterPolling() {
  if (routerTimer !== null || destroyed) return;
  void refreshRouter();
  routerTimer = setInterval(() => void refreshRouter(), 3000);
}

function stopRouterPolling() {
  if (routerTimer !== null) clearInterval(routerTimer);
  routerTimer = null;
  routerSeq += 1;
  routerRefreshing.value = false;
}

function refreshNetwork() {
  void refreshLanIps();
  void loadLibraryModels();
  startRouterPolling();
}

async function browsePath(key: PathKey) {
  if (!config.value) return;
  try {
    const selected = await api.pickSettingsDirectory();
    if (selected && !destroyed && config.value) {
      config.value[key] = selected;
      await validatePath(key);
    }
  } catch (e) { if (!destroyed) message.error(String(e)); }
}

async function validatePath(key: PathKey, reportError = true) {
  if (!config.value || destroyed) return;
  const row = PATH_ROWS.find((item) => item.key === key)!;
  const seq = ++pathValidationSeq[key];
  const path = config.value[key];
  const comfyPath = config.value.comfy_path;
  if (!checkingPaths.value.includes(key)) checkingPaths.value.push(key);
  try {
    const status = await api.checkEnginePath(row.kind, path, comfyPath);
    if (!destroyed && seq === pathValidationSeq[key]) pathStatus.value[key] = status;
  } catch (e) {
    if (!destroyed && seq === pathValidationSeq[key]) {
      delete pathStatus.value[key];
      if (reportError) message.error(String(e));
    }
  } finally {
    if (seq === pathValidationSeq[key]) checkingPaths.value = checkingPaths.value.filter((item) => item !== key);
  }
}

watch(section, (value) => {
  if (value === "network") refreshNetwork();
  else stopRouterPolling();
});

onMounted(load);
onUnmounted(() => {
  destroyed = true;
  updateSeq += 1;
  loadSeq += 1;
  lanSeq += 1;
  librarySeq += 1;
  stopRouterPolling();
  PATH_ROWS.forEach((row) => { pathValidationSeq[row.key] += 1; });
});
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
              <n-gi v-for="row in PATH_ROWS.slice(0, 4)" :key="row.key">
                <n-form-item :label="row.label">
                  <n-input-group>
                    <n-input v-model:value="config[row.key]" :placeholder="row.placeholder" @blur="validatePath(row.key)" />
                    <n-button :loading="checkingPaths.includes(row.key)" @click="browsePath(row.key)">选择目录</n-button>
                  </n-input-group>
                  <div v-if="pathStatus[row.key]" class="path-feedback">
                    <n-tag size="small" :type="pathStatus[row.key]!.valid ? 'success' : 'warning'">
                      {{ pathStatus[row.key]!.version || (pathStatus[row.key]!.valid ? "路径可用" : "未检测到引擎") }}
                    </n-tag>
                    <span>{{ pathStatus[row.key]!.message }}</span>
                  </div>
                </n-form-item>
              </n-gi>
              <n-gi><n-form-item label="Strata API Key"><n-input v-model:value="config.strata_api_key" type="password" show-password-on="click" placeholder="可选，统一用于 Strata 启动" /></n-form-item></n-gi>
              <n-gi>
                <n-form-item label="出图目录">
                  <n-input-group>
                    <n-input v-model:value="config.output_path" placeholder="留空 = ComfyUI output" @blur="validatePath('output_path')" />
                    <n-button :loading="checkingPaths.includes('output_path')" @click="browsePath('output_path')">选择目录</n-button>
                  </n-input-group>
                  <div v-if="pathStatus.output_path" class="path-feedback">
                    <n-tag size="small" :type="pathStatus.output_path.valid ? 'success' : 'warning'">{{ pathStatus.output_path.valid ? "目录可用" : "目录不可用" }}</n-tag>
                    <span>{{ pathStatus.output_path.message }}</span>
                  </div>
                </n-form-item>
              </n-gi>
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
            <n-alert v-if="portWarnings.length" type="warning" title="检测到端口冲突" style="margin-bottom: 14px">
              <div v-for="warning in portWarnings" :key="warning">{{ warning }}</div>
              <div>仅提示，不阻止保存；同时启用前请调整。</div>
            </n-alert>

            <n-card title="局域网共享" size="small" style="margin-bottom: 14px">
              <n-form-item label="允许局域网访问">
                <n-switch v-model:value="config.lan_share" />
                <span class="field-hint">服务监听 0.0.0.0，本机仍可使用原端口</span>
              </n-form-item>
              <n-grid :x-gap="16" :y-gap="4" cols="1 m:3" responsive="screen">
                <n-gi><n-form-item label="对话端口" :feedback="portIssue('lan_port_chat')" :validation-status="portRangeIssue('lan_port_chat') ? 'error' : portConflict('lan_port_chat') ? 'warning' : undefined"><n-input v-model:value="config.lan_port_chat" placeholder="8090" /></n-form-item></n-gi>
                <n-gi><n-form-item label="Strata 端口" :feedback="portIssue('lan_port_strata')" :validation-status="portRangeIssue('lan_port_strata') ? 'error' : portConflict('lan_port_strata') ? 'warning' : undefined"><n-input v-model:value="config.lan_port_strata" placeholder="8190" /></n-form-item></n-gi>
                <n-gi><n-form-item label="绘图端口" :feedback="portIssue('lan_port_draw')" :validation-status="portRangeIssue('lan_port_draw') ? 'error' : portConflict('lan_port_draw') ? 'warning' : undefined"><n-input v-model:value="config.lan_port_draw" placeholder="8091" /></n-form-item></n-gi>
              </n-grid>
              <div class="network-actions">
                <n-button size="small" :loading="lanLoading" @click="refreshLanIps">刷新 IP</n-button>
                <n-button size="small" :loading="firewallOpening" @click="openFirewall">放行防火墙</n-button>
                <span class="field-hint inline-hint">仅放行 private/domain 配置，不会撤销已有规则；请先保存端口设置</span>
              </div>
              <template v-if="config.lan_share">
                <n-alert v-if="!lanIps.length && !lanLoading" type="warning" :bordered="false" style="margin-top: 12px">未检测到局域网 IP，请检查网线或无线连接。</n-alert>
                <div v-else class="lan-links">
                  <div v-for="link in lanLinks" :key="`${link.ip}-${link.label}`" class="lan-link-row">
                    <n-tag size="small">{{ link.label }}</n-tag>
                    <code>{{ link.url }}</code>
                    <n-button size="tiny" @click="copyText(link.url, `${link.label}访问地址`)">复制</n-button>
                  </div>
                </div>
              </template>
            </n-card>

            <n-card title="OpenAI 兼容统一路由" size="small">
              <n-alert type="warning" :bordered="false" style="margin-bottom: 14px">
                停止路由只停止代理，不会停止已启动的模型。开启 LAN 共享后路由监听 0.0.0.0，无鉴权且 CORS = *，局域网设备均可调用。
              </n-alert>
              <n-form-item label="启用统一路由"><n-switch v-model:value="config.router_enabled" /><span class="field-hint">保存后生效，支持 /v1 与 Anthropic /v1/messages</span></n-form-item>
              <n-grid :x-gap="16" :y-gap="4" cols="1 m:2" responsive="screen">
                <n-gi><n-form-item label="路由监听端口" :feedback="portIssue('router_port')" :validation-status="portRangeIssue('router_port') ? 'error' : portConflict('router_port') ? 'warning' : undefined"><n-input v-model:value="config.router_port" placeholder="8000" /></n-form-item></n-gi>
                <n-gi><n-form-item label="空闲自动卸载（分钟）"><n-input-number :value="config.router_idle_unload_min" :min="0" :precision="0" style="width: 180px" @update:value="config.router_idle_unload_min = $event ?? 0" /><span class="field-hint">0 = 不自动卸载</span></n-form-item></n-gi>
              </n-grid>

              <n-alert v-if="routerPollError" type="error" title="路由状态读取失败" style="margin-bottom: 12px">{{ routerPollError }}</n-alert>
              <div v-else class="router-status">
                <n-tag :type="routerStatus?.running ? 'success' : 'default'">{{ routerStatus?.running ? "运行中" : "未运行" }}</n-tag>
                <span v-if="routerStatus?.running">监听 {{ routerStatus.bindAddr }}</span>
                <span>当前模型：{{ routerStatus?.activeModel || "暂无（首次请求自动加载）" }}</span>
                <span v-if="routerStatus?.switchingTo">正在切换：{{ routerStatus.switchingTo }}</span>
                <span>已转发 {{ routerStatus?.requestsServed ?? 0 }} 次请求</span>
              </div>
              <n-alert v-if="routerStatus?.lastError" type="error" title="路由错误" style="margin: 12px 0">{{ routerStatus.lastError }}</n-alert>

              <div class="network-actions router-copy-actions">
                <n-input :value="routerApiUrl" readonly size="small" class="router-url" />
                <n-button size="small" @click="copyText(routerApiUrl, '统一路由 /v1 地址')">复制 /v1</n-button>
                <n-button size="small" @click="copyText(claudeCodeEnv(), 'Claude Code 环境变量')">复制 Claude Code env</n-button>
              </div>

              <n-form-item label="常驻模型（不与主模型互斥切换）">
                <n-select
                  v-model:value="config.router_resident_models"
                  multiple filterable clearable
                  :options="residentOptions"
                  :loading="libraryLoading"
                  max-tag-count="responsive"
                  placeholder="选择 Embedding / Rerank 等常驻小模型"
                />
              </n-form-item>

              <div class="log-heading">
                <strong>最近路由请求（{{ routerLogs.length }} 条）</strong>
                <n-button size="tiny" :disabled="!routerLogs.length" :loading="clearingLogs" @click="clearRouterLogs">清空记录</n-button>
              </div>
              <div v-if="recentRouterLogs.length" class="router-log-wrap">
                <table class="router-log-table">
                  <thead><tr><th>时间</th><th>状态</th><th>模型 / 引擎</th><th>路径</th><th>耗时</th><th>标记</th></tr></thead>
                  <tbody>
                    <tr v-for="(log, index) in recentRouterLogs" :key="`${log.timeHms}-${index}`">
                      <td>{{ log.timeHms }}</td>
                      <td><span :class="log.status >= 200 && log.status < 300 ? 'log-ok' : 'log-error'">{{ log.status }}</span></td>
                      <td>{{ log.model }} <span class="muted">[{{ log.engine }}]</span></td>
                      <td class="log-path">{{ log.path }}</td>
                      <td>{{ log.elapsedMs }} ms</td>
                      <td><n-tag v-if="log.switched" size="tiny" type="warning">热切</n-tag> <n-tag v-if="log.resident" size="tiny" type="info">常驻</n-tag></td>
                    </tr>
                  </tbody>
                </table>
              </div>
              <div v-else class="empty-logs">暂无路由请求记录</div>
            </n-card>
          </template>

          <template v-else-if="section === 'general'">
            <n-card title="应用行为" size="small" style="margin-bottom: 14px">
              <n-form-item label="模型启动后打开浏览器"><n-switch v-model:value="config.open_browser" /></n-form-item>
              <n-form-item label="日志保留天数">
                <n-input-number v-model:value="config.log_retention_days" :min="0" :max="365" style="width: 160px" />
                <span class="field-hint">0 = 不自动清理</span>
              </n-form-item>
              <n-form-item label="启动时检查新版本"><n-switch v-model:value="config.auto_check_update" /></n-form-item>
              <n-form-item label="检测到新版本后自动下载">
                <n-switch v-model:value="config.auto_update" :disabled="true" />
                <span class="field-hint">Tauri v2 暂不提供直接下载安装，请等待 v2 安装包。</span>
              </n-form-item>
            </n-card>

            <n-card title="备份与还原" size="small">
              <p class="backup-description">备份包含 config.json 与 models.json，可导出到指定位置，或从已有备份还原。</p>
              <n-alert type="warning" :bordered="false" style="margin-bottom: 14px">
                导入会覆盖当前配置和模型库；导入前会自动生成回滚快照。
              </n-alert>
              <div class="network-actions">
                <n-button
                  type="primary" secondary
                  :loading="backupBusy === 'export'"
                  :disabled="backupBusy !== null"
                  @click="exportBackup"
                >导出备份</n-button>
                <n-button
                  :loading="backupBusy === 'import'"
                  :disabled="backupBusy !== null"
                  @click="requestImportBackup"
                >导入备份</n-button>
              </div>
            </n-card>
          </template>

          <template v-else>
            <n-card title="AI Launcher" size="small" style="margin-bottom: 14px">
              <div class="about-hero"><div class="about-logo">AI</div><div><h3>AI Launcher</h3><p>本地模型启动、调参与统一路由工具</p></div></div>
              <div class="about-grid">
                <span>当前版本</span><strong>v{{ info?.version ?? "未知" }}</strong>
                <span>运行平台</span><strong>{{ info ? info.os + " / " + info.arch : "未知" }}</strong>
                <span>界面技术</span><strong>Tauri v2 · Vue 3 · Naive UI</strong>
                <span>项目仓库</span><a href="https://github.com/jianonline/ai-launcher" target="_blank" rel="noreferrer">github.com/jianonline/ai-launcher</a>
              </div>
              <n-alert type="info" :bordered="false" style="margin-top: 18px">当前为 Tauri v2 迁移分支；原 egui 版核心逻辑继续复用。</n-alert>
            </n-card>

            <n-card title="应用更新" size="small">
              <div class="update-version-row">
                <span>当前版本</span><strong>v{{ updateStatus?.currentVersion || info?.version || "未知" }}</strong>
                <n-button size="small" :loading="updateChecking" @click="checkAppUpdate">手动检查更新</n-button>
              </div>
              <n-alert v-if="updateError" type="error" title="检查更新失败" style="margin-top: 14px">{{ updateError }}</n-alert>
              <template v-else-if="updateStatus">
                <n-alert
                  :type="!updateStatus.checked ? 'error' : updateStatus.updateAvailable ? 'info' : 'success'"
                  :bordered="false"
                  style="margin-top: 14px"
                >
                  <template v-if="!updateStatus.checked">{{ updateStatus.message || "未能完成更新检查" }}</template>
                  <template v-else-if="updateStatus.updateAvailable">
                    发现新版本{{ updateStatus.latestVersion ? `：v${updateStatus.latestVersion}` : "" }}
                    <div v-if="updateStatus.message" class="update-message">{{ updateStatus.message }}</div>
                  </template>
                  <template v-else>
                    当前已是最新版本{{ updateStatus.latestVersion ? `（v${updateStatus.latestVersion}）` : "" }}
                    <div v-if="updateStatus.message" class="update-message">{{ updateStatus.message }}</div>
                  </template>
                </n-alert>
                <div v-if="updateStatus.assetName" class="update-asset">
                  <span>发布资产</span><strong>{{ updateStatus.assetName }}</strong>
                  <span v-if="formattedAssetSize">{{ formattedAssetSize }}</span>
                </div>
              </template>
              <div v-else class="update-idle">尚未检查更新，点击“手动检查更新”获取 GitHub 最新发布信息。</div>
              <n-alert type="warning" :bordered="false" style="margin: 14px 0">
                发布资产仍为旧版 egui，Tauri v2 仅提供发布页，避免覆盖回旧 UI；本版本不提供直接下载安装。
              </n-alert>
              <n-button :loading="releaseOpening" @click="openAppRelease">打开 GitHub 发布页</n-button>
            </n-card>
          </template>

          <div v-if="section !== 'about'" class="settings-actions">
            <n-button :disabled="!dirty || saving" @click="load">放弃更改</n-button>
            <n-button type="primary" :loading="saving" :disabled="!dirty" @click="save">保存更改</n-button>
          </div>
        </template>
      </n-spin>
      <n-button v-if="loadError && !config" style="margin-top: 12px" @click="load">重试</n-button>
    </section>

    <n-modal
      v-model:show="importConfirmVisible"
      preset="dialog"
      type="warning"
      title="确认导入并覆盖？"
      positive-text="确认导入"
      negative-text="取消"
      @positive-click="importBackup"
    >
      导入会覆盖当前配置和模型库。系统会在覆盖前自动生成回滚快照，是否继续？
    </n-modal>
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
.path-feedback { display: flex; align-items: flex-start; gap: 8px; margin-top: 7px; color: #8e96a9; font-size: 12px; line-height: 1.5; overflow-wrap: anywhere; }
.path-feedback .n-tag { flex: none; }
.network-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
.inline-hint { margin-left: 0; line-height: 1.5; }
.lan-links { display: grid; gap: 7px; margin-top: 14px; }
.lan-link-row { display: grid; grid-template-columns: 58px minmax(0, 1fr) auto; align-items: center; gap: 8px; min-width: 0; }
.lan-link-row code { color: #9fc5ff; overflow-wrap: anywhere; font-size: 12px; }
.router-status { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 16px; color: #a8b0c1; font-size: 12px; }
.router-copy-actions { margin: 14px 0; }
.router-url { flex: 1 1 260px; max-width: 430px; }
.log-heading { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin: 8px 0; font-size: 13px; }
.router-log-wrap { max-height: 260px; overflow: auto; border: 1px solid #2b2b36; border-radius: 7px; }
.router-log-table { width: 100%; border-collapse: collapse; font-size: 12px; white-space: nowrap; }
.router-log-table th, .router-log-table td { padding: 7px 9px; border-bottom: 1px solid #292932; text-align: left; }
.router-log-table th { position: sticky; top: 0; z-index: 1; color: #8e96a9; background: #1b1b23; font-weight: 500; }
.router-log-table tr:last-child td { border-bottom: 0; }
.router-log-table .log-path { max-width: 240px; overflow: hidden; text-overflow: ellipsis; }
.log-ok { color: #63d69b; font-weight: 600; }
.log-error { color: #ef8d8d; font-weight: 600; }
.muted, .empty-logs { color: #858da0; }
.empty-logs { padding: 16px 0 6px; font-size: 12px; }
.settings-actions { display: flex; justify-content: flex-end; gap: 10px; margin-top: 16px; }
.about-hero { display: flex; align-items: center; gap: 14px; margin-bottom: 22px; }
.about-logo { width: 54px; height: 54px; display: grid; place-items: center; border-radius: 15px; background: #8bb8ff; color: #101014; font-weight: 800; font-size: 20px; }
.about-hero h3 { margin: 0 0 4px; font-size: 20px; }
.about-hero p { margin: 0; color: #8e96a9; }
.about-grid { display: grid; grid-template-columns: 100px minmax(0, 1fr); gap: 13px 16px; font-size: 13px; }
.about-grid > span { color: #8e96a9; }
.about-grid a { color: #8bb8ff; overflow-wrap: anywhere; }
.backup-description { margin: 0 0 14px; color: #a8b0c1; font-size: 13px; line-height: 1.6; }
.update-version-row { display: flex; align-items: center; flex-wrap: wrap; gap: 12px; }
.update-version-row > span { color: #8e96a9; }
.update-version-row .n-button { margin-left: auto; }
.update-message { margin-top: 5px; }
.update-asset { display: flex; align-items: baseline; flex-wrap: wrap; gap: 8px 12px; margin-top: 14px; font-size: 12px; overflow-wrap: anywhere; }
.update-asset > span:first-child, .update-idle { color: #8e96a9; }
.update-idle { margin-top: 14px; font-size: 12px; }
@media (max-width: 900px) {
  .settings-layout { grid-template-columns: 150px minmax(0, 1fr); gap: 12px; }
  .menu-item small { display: none; }
}
</style>
