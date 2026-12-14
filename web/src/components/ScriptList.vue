<script setup lang="ts">
import { onMounted, ref } from "vue";
import { NCard, NButton, NTag, NSpace, NSpin, NEmpty, useMessage } from "naive-ui";
import { api, type ModelScriptRow } from "../api";

const rows = ref<ModelScriptRow[]>([]);
const busy = ref(false);
const msg = useMessage();

async function refresh(): Promise<void> {
  busy.value = true;
  try {
    rows.value = await api.listModelScripts();
  } catch (e) {
    msg.error("扫描失败：" + String(e));
  } finally {
    busy.value = false;
  }
}

async function toggle(s: ModelScriptRow): Promise<void> {
  busy.value = true;
  try {
    if (s.running || s.loading) {
      msg.info("停止：" + (await api.stopModelScript(s.path)));
    } else {
      msg.info("启动中…（互斥清场可能几十秒）");
      msg.success("启动：" + (await api.startModelScript(s.path)));
    }
  } catch (e) {
    msg.error("失败：" + String(e));
  } finally {
    await refresh();
  }
}

onMounted(() => {
  void refresh();
});
</script>

<template>
  <n-card title="模型脚本" size="small">
    <template #header-extra>
      <n-space size="small">
        <n-button size="tiny" :loading="busy" @click="refresh">刷新</n-button>
      </n-space>
    </template>
    <n-spin :show="busy">
      <n-empty v-if="rows.length === 0" description="scripts 目录里没有脚本" size="small" />
      <div v-else class="list">
        <div v-for="s in rows" :key="s.path" class="item">
          <span class="num">{{ s.num }}</span>
          <span class="name">{{ s.name }}<em v-if="s.strataTag">（{{ s.strataTag }}）</em></span>
          <span class="meta">{{ s.kind }}<template v-if="s.port"> · :{{ s.port }}</template></span>
          <n-tag :type="s.running ? 'success' : s.loading ? 'warning' : 'default'" size="small">
            {{ s.running ? "运行中" : s.loading ? "加载中" : "未运行" }}
          </n-tag>
          <n-button size="tiny" :type="s.running || s.loading ? 'error' : 'primary'"
                    :disabled="busy" @click="toggle(s)">
            {{ s.running || s.loading ? "停止" : "启动" }}
          </n-button>
        </div>
      </div>
    </n-spin>
  </n-card>
</template>

<style scoped>
.list { display: flex; flex-direction: column; gap: 6px; max-height: 320px; overflow: auto; }
.item { display: flex; align-items: center; gap: 10px; padding: 7px 10px; border: 1px solid #2a2f3c; border-radius: 8px; font-size: 13px; }
.num { color: #9fb4d8; min-width: 44px; }
.name { flex: 1; }
.name em { color: #8a92a6; font-style: normal; font-size: 12px; }
.meta { color: #8a92a6; font-size: 12px; }
</style>