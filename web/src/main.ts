// Tauri v2 骨架前端：演示 command 调用与事件推送的最小通路。
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

interface AppInfo {
  name: string;
  version: string;
  os: string;
  arch: string;
  family: string;
}

interface ScriptEntry {
  name: string;
  path: string;
  size: number;
  modifiedMs: number;
}

interface ScriptHealth {
  path: string;
  kind: string | null;
  healthy: boolean;
  reason: string | null;
}

const $ = <T extends HTMLElement>(id: string): T =>
  document.getElementById(id) as T;

const el = {
  appInfo: $("app-info"),
  scriptsDir: $("scripts-dir") as HTMLInputElement,
  btnList: $("btn-list-scripts") as HTMLButtonElement,
  scriptsOut: $("scripts-out"),
  logPath: $("log-path") as HTMLInputElement,
  btnTail: $("btn-tail") as HTMLButtonElement,
  btnStream: $("btn-stream") as HTMLButtonElement,
  btnStop: $("btn-stop") as HTMLButtonElement,
  logOut: $("log-out"),
};

const fmtSize = (n: number): string =>
  n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`;

// ---- command 1: get_app_info ----
invoke<AppInfo>("get_app_info")
  .then((info) => {
    el.appInfo.textContent = JSON.stringify(info, null, 2);
  })
  .catch((e) => {
    el.appInfo.textContent = `失败：${e}`;
  });

// ---- command 2: list_scripts ----
el.btnList.addEventListener("click", () => {
  const dir = el.scriptsDir.value.trim();
  if (!dir) {
    el.scriptsOut.textContent = "请先填目录";
    return;
  }
  el.btnList.disabled = true;
  invoke<ScriptEntry[]>("list_scripts", { dir })
    .then((entries) => {
      el.scriptsOut.textContent = entries.length === 0
        ? "（目录里没有 .sh / .bat 脚本）"
        : entries
            .map(
              (s) =>
                `${s.name.padEnd(24)} ${fmtSize(s.size).padStart(9)}  ${s.path}`
            )
            .join("\n");
    })
    .catch((e) => {
      el.scriptsOut.textContent = `失败：${e}`;
    })
    .finally(() => {
      el.btnList.disabled = false;
    });
});

// ---- command: list/start/stop_model_script（主 crate 全套逻辑） ----
interface ModelScriptRow {
  num: string;
  name: string;
  kind: string;
  port: string;
  path: string;
  running: boolean;
  loading: boolean;
  strataTag: string;
}

const btnMsList = $("btn-ms-list") as HTMLButtonElement;
const msOut = $("ms-out");
const msHint = $("ms-hint");

function renderScripts(rows: ModelScriptRow[]): void {
  if (rows.length === 0) {
    msOut.textContent = "（scripts 目录里没有脚本）";
    return;
  }
  msOut.textContent = "";
  for (const s of rows) {
    const item = document.createElement("div");
    item.className = "script-item";

    const num = document.createElement("span");
    num.className = "num";
    num.textContent = s.num;
    item.appendChild(num);

    const name = document.createElement("span");
    name.className = "sname";
    name.textContent = s.name + (s.strataTag ? "（" + s.strataTag + "）" : "");
    item.appendChild(name);

    const meta = document.createElement("span");
    meta.className = "meta";
    meta.textContent = s.kind + (s.port ? " · :" + s.port : "");
    item.appendChild(meta);

    const badge = document.createElement("span");
    badge.className = "badge " + (s.running ? "run" : s.loading ? "load" : "stop");
    badge.textContent = s.running ? "运行中" : s.loading ? "加载中" : "未运行";
    item.appendChild(badge);

    const btn = document.createElement("button");
    btn.className = "small " + (s.running || s.loading ? "danger" : "");
    btn.textContent = s.running || s.loading ? "停止" : "启动";
    btn.addEventListener("click", async () => {
      btn.disabled = true;
      try {
        if (s.running || s.loading) {
          const msg = await invoke<string>("stop_model_script", { path: s.path });
          msHint.textContent = "停止：" + msg;
        } else {
          msHint.textContent = "启动中…（互斥清场可能需要几十秒）";
          const msg = await invoke<string>("start_model_script", { path: s.path });
          msHint.textContent = "启动：" + msg;
        }
      } catch (e) {
        msHint.textContent = "失败：" + e;
      }
      refreshScripts();
    });
    item.appendChild(btn);
    msOut.appendChild(item);
  }
}

async function refreshScripts(): Promise<void> {
  btnMsList.disabled = true;
  msOut.textContent = "扫描中…";
  try {
    const rows = await invoke<ModelScriptRow[]>("list_model_scripts");
    renderScripts(rows);
  } catch (e) {
    msOut.textContent = "失败：" + e;
  } finally {
    btnMsList.disabled = false;
  }
}

btnMsList.addEventListener("click", () => {
  void refreshScripts();
});
// ---- command: check_script_health（主 crate 真实逻辑） ----
const elHealthPath = $("health-path") as HTMLInputElement;
const btnHealth = $("btn-health") as HTMLButtonElement;
const healthOut = $("health-out");

btnHealth.addEventListener("click", () => {
  const path = elHealthPath.value.trim();
  if (!path) {
    healthOut.textContent = "请先填脚本路径";
    return;
  }
  btnHealth.disabled = true;
  healthOut.textContent = "检查中…";
  invoke<ScriptHealth>("check_script_health", { path })
    .then((r) => {
      const kind = r.kind ?? "未知";
      healthOut.textContent = r.healthy
        ? "✅ 健康（种类：" + kind + "）—— 引用的模型与配置文件都在"
        : "❌ 已失效（种类：" + kind + "）\n原因：" + (r.reason ?? "未知");
    })
    .catch((e) => {
      healthOut.textContent = "失败：" + e;
    })
    .finally(() => {
      btnHealth.disabled = false;
    });
});

// ---- command 3+4: read_log_tail / start_log_stream + event ----
let unlisten: UnlistenFn | null = null;
let streamId: number | null = null;
let streamLines = 0;

el.btnTail.addEventListener("click", () => {
  const path = el.logPath.value.trim();
  if (!path) {
    el.logOut.textContent = "请先填日志文件路径";
    return;
  }
  invoke<string[]>("read_log_tail", { path, lines: 20 })
    .then((lines) => {
      el.logOut.textContent = lines.join("\n") || "（空文件）";
    })
    .catch((e) => {
      el.logOut.textContent = `失败：${e}`;
    });
});

el.btnStream.addEventListener("click", async () => {
  const path = el.logPath.value.trim();
  if (!path) {
    el.logOut.textContent = "请先填日志文件路径";
    return;
  }
  try {
    if (!unlisten) {
      unlisten = await listen<{ stream: number; line: string }>("log-line", (ev) => {
        streamLines += 1;
        el.logOut.textContent += (el.logOut.textContent ? "\n" : "") + ev.payload.line;
        el.logOut.scrollTop = el.logOut.scrollHeight;
      });
    }
    streamId = await invoke<number>("start_log_stream", { path });
    streamLines = 0;
    el.logOut.textContent = `已开始监听（stream #${streamId}），追加新行中…`;
    el.btnStream.disabled = true;
    el.btnStop.disabled = false;
  } catch (e) {
    el.logOut.textContent = `监听失败：${e}`;
  }
});

el.btnStop.addEventListener("click", async () => {
  if (streamId !== null) {
    await invoke("stop_log_stream", { id: streamId });
    el.logOut.textContent += `\n— 已停止（共收到 ${streamLines} 行） —`;
  }
  streamId = null;
  el.btnStream.disabled = false;
  el.btnStop.disabled = true;
});