<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { NAlert, NButton, NInput, NSelect, NTag, useMessage } from "naive-ui";
import { api, type QuickChatReply } from "../api";

const props = defineProps<{ modelName: string; running: boolean; loading: boolean; port: string }>();
const message = useMessage();
const prompt = ref("你好，请用一句话介绍一下你自己。");
const maxTokens = ref(1024);
const imagePath = ref<string | null>(null);
const history = ref<[string, string][]>([]);
const result = ref<QuickChatReply | null>(null);
const error = ref("");
const busy = ref(false);
let requestSerial = 0;

const tokenOptions = [128, 256, 512, 1024, 2048].map((n) => ({ label: String(n), value: n }));
const imageName = computed(() => imagePath.value?.split(/[\\/]/).pop() ?? "");
const canSend = computed(() => props.running && !busy.value && prompt.value.trim().length > 0);

watch(() => props.modelName, () => {
  requestSerial++;
  history.value = [];
  result.value = null;
  error.value = "";
  imagePath.value = null;
  prompt.value = "你好，请用一句话介绍一下你自己。";
});

async function pickImage(): Promise<void> {
  try {
    const path = await api.pickLibraryChatImage();
    if (path) {
      imagePath.value = path;
      if (!prompt.value.trim() || prompt.value === "你好，请用一句话介绍一下你自己。") {
        prompt.value = "请简要描述这张图片里的内容。";
      }
    }
  } catch (e) {
    message.error("选择测试图片失败：" + String(e));
  }
}

function clearChat(): void {
  requestSerial++;
  busy.value = false;
  history.value = [];
  result.value = null;
  error.value = "";
  imagePath.value = null;
}

async function send(): Promise<void> {
  if (!canSend.value) return;
  const serial = ++requestSerial;
  const sentPrompt = prompt.value.trim();
  busy.value = true;
  error.value = "";
  result.value = null;
  try {
    const reply = await api.testLibraryModel({
      name: props.modelName,
      prompt: sentPrompt,
      history: history.value,
      imagePath: imagePath.value,
      maxTokens: maxTokens.value,
    });
    if (serial !== requestSerial) return;
    result.value = reply;
    history.value.push([sentPrompt, reply.content.trim()]);
    if (history.value.length > 10) history.value.shift();
    prompt.value = "";
    imagePath.value = null;
  } catch (e) {
    if (serial === requestSerial) error.value = String(e);
  } finally {
    if (serial === requestSerial) busy.value = false;
  }
}

async function copyReply(): Promise<void> {
  if (!result.value?.content) return;
  try {
    await navigator.clipboard.writeText(result.value.content);
    message.success("已复制测试回复");
  } catch (e) {
    message.error("复制失败：" + String(e));
  }
}
</script>

<template>
  <section class="quick-chat" aria-label="快速测试对话">
    <div class="quick-heading">
      <div><h3>快速测试对话</h3><p>向运行中的 OpenAI 兼容端点发送短请求，验证回复、视觉与推理速度。</p></div>
      <n-tag size="small" :type="running ? 'success' : loading ? 'warning' : 'default'">
        {{ running ? `127.0.0.1:${port}` : loading ? "模型加载中" : "模型未运行" }}
      </n-tag>
    </div>

    <n-alert v-if="!running" type="info" :show-icon="false">
      {{ loading ? "模型仍在加载，待状态变为运行中后即可测试。" : "请先在上方启动模型，再发送测试请求。" }}
    </n-alert>

    <div class="chat-controls">
      <span>max_tokens</span>
      <n-select v-model:value="maxTokens" :options="tokenOptions" :disabled="busy" class="tokens" />
      <n-button size="small" :disabled="busy || !running" @click="pickImage">附带图片</n-button>
      <n-tag v-if="imagePath" size="small" type="info" closable @close="imagePath = null">{{ imageName }}</n-tag>
      <n-button v-if="history.length" size="small" quaternary :disabled="busy" @click="clearChat">清空对话</n-button>
    </div>

    <div v-if="history.length" class="history">
      <div class="history-title">对话记录 · {{ history.length }} 轮（最多保留 10 轮）</div>
      <details v-for="(turn, index) in history" :key="index" :open="index === history.length - 1">
        <summary>第 {{ index + 1 }} 轮：{{ turn[0] }}</summary>
        <div class="answer">{{ turn[1] || "（正文为空，请查看当次思考过程）" }}</div>
      </details>
    </div>

    <div class="prompt-row">
      <n-input
        v-model:value="prompt"
        type="textarea"
        :autosize="{ minRows: 2, maxRows: 5 }"
        placeholder="输入一句测试提示词，Enter 发送，Shift+Enter 换行"
        :disabled="busy || !running"
        @keydown.enter.exact.prevent="send"
      />
      <n-button type="primary" :loading="busy" :disabled="!canSend" @click="send">发送测试</n-button>
    </div>

    <n-alert v-if="error" type="error" closable @close="error = ''">{{ error }}</n-alert>
    <div v-if="result" class="result">
      <div class="metrics">
        <n-tag size="small" type="success">耗时 {{ result.elapsedMs }} ms</n-tag>
        <n-tag v-if="result.completionTokens" size="small">输出 {{ result.completionTokens }} tokens</n-tag>
        <n-tag v-if="result.tps" size="small" type="info">解码 {{ result.tps.toFixed(1) }} t/s</n-tag>
        <n-tag v-if="result.promptTps" size="small" type="info">预填 {{ result.promptTps.toFixed(1) }} t/s</n-tag>
        <n-button v-if="result.content" size="tiny" quaternary @click="copyReply">复制回复</n-button>
      </div>
      <details v-if="result.reasoning" class="reasoning">
        <summary>思考过程</summary>
        <pre>{{ result.reasoning }}</pre>
      </details>
      <pre class="reply">{{ result.content || (result.reasoning ? "（思考过程占满了 max_tokens，请调大后重试）" : "（无正文输出）") }}</pre>
    </div>
  </section>
</template>

<style scoped>
.quick-chat { display: flex; flex-direction: column; gap: 13px; padding-top: 14px; }
.quick-heading { display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; }
.quick-heading h3 { margin: 0 0 4px; font-size: 15px; }
.quick-heading p { margin: 0; color: #8993a6; font-size: 12px; }
.chat-controls { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; color: #9aa5b8; font-size: 12px; }
.tokens { width: 92px; }
.prompt-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 9px; align-items: end; }
.history { max-height: 230px; padding: 10px 12px; overflow: auto; border: 1px solid #2a3140; border-radius: 8px; background: #14171d; }
.history-title { margin-bottom: 7px; color: #8e99ac; font-size: 11px; }
.history details { padding: 5px 0; color: #c9d3e3; font-size: 12px; }
.history summary { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; cursor: pointer; }
.answer { padding: 7px 0 4px 16px; color: #97a4b8; white-space: pre-wrap; }
.result { padding: 11px 12px; border: 1px solid #2b3c36; border-radius: 8px; background: #141c19; }
.metrics { display: flex; align-items: center; flex-wrap: wrap; gap: 7px; margin-bottom: 9px; }
.reply, .reasoning pre { margin: 0; color: #d6e0eb; font: 12px/1.65 inherit; white-space: pre-wrap; overflow-wrap: anywhere; }
.reasoning { margin-bottom: 10px; color: #9aa7b9; font-size: 12px; }
.reasoning pre { margin-top: 7px; color: #9aa7b9; }
@media (max-width: 600px) { .prompt-row { grid-template-columns: 1fr; } }
</style>
