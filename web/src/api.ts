// Tauri invoke 封装与共享类型：组件只跟这层说话，不直接 import @tauri-apps。
import { invoke } from "@tauri-apps/api/core";

export interface AppInfo {
  name: string;
  version: string;
  os: string;
  arch: string;
  family: string;
}

export interface ModelScriptRow {
  num: string;
  name: string;
  kind: string;
  port: string;
  path: string;
  running: boolean;
  loading: boolean;
  strataTag: string;
}

export interface ScriptHealth {
  path: string;
  kind: string | null;
  healthy: boolean;
  reason: string | null;
}

export interface SystemStatus {
  vram: string;
  temp: string;
  util: string;
}

// config.json 中设置页可编辑的子集；其余字段由后端读改写时原样保留。
export interface AppConfig {
  llama_path: string;
  sd_path: string;
  comfy_path: string;
  strata_path: string;
  strata_api_key: string;
  output_path: string;
  comfy_pure: boolean;
  open_browser: boolean;
  lan_share: boolean;
  lan_port_chat: string;
  lan_port_strata: string;
  lan_port_draw: string;
  proxy: string;
  hf_token: string;
  github_token: string;
  router_enabled: boolean;
  router_port: string;
  log_retention_days: number;
  auto_check_update: boolean;
  auto_update: boolean;
}

// 与主 crate TuneParams 字段一一对应（serde 原样 snake_case，未提供的字段后端按 default 补齐）。
export interface TuneParams {
  ctx: string; kv: string; fa: string; ngl: string; threads: string;
  batch: string; ubatch: string; parallel: string; n_cpu_moe: string;
  fit: string; fit_target: string; fit_ctx: string; cache_ram: string; cache_reuse: string;
  kv_unified: string; context_shift: string; split_mode: string; main_gpu: string; api_key: string;
  think: string; reasoning_format: string; reasoning_budget: string; reasoning_effort: string;
  vision: string; mmproj: string; shard: string; spec_type: string; spec_draft_n_max: string;
  jinja: boolean; no_mmap: boolean; mlock: boolean; no_warmup: boolean;
}

export interface ScriptTune {
  path: string;
  kind: string;
  params: TuneParams | null;
}

export const api = {
  appInfo: () => invoke<AppInfo>("get_app_info"),
  listModelScripts: () => invoke<ModelScriptRow[]>("list_model_scripts"),
  startModelScript: (path: string) => invoke<string>("start_model_script", { path }),
  stopModelScript: (path: string) => invoke<string>("stop_model_script", { path }),
  scriptHealth: (path: string) => invoke<ScriptHealth>("check_script_health", { path }),
  systemStatus: () => invoke<[string, string][]>("system_status"),
  getScriptTune: (path: string) => invoke<ScriptTune>("get_script_tune", { path }),
  setScriptTune: (path: string, params: TuneParams) =>
    invoke<void>("set_script_tune", { path, params }),
  autoTuneScript: (path: string) => invoke<ScriptTune>("auto_tune_script", { path }),
  getAppConfig: () => invoke<AppConfig>("get_app_config"),
  setAppConfig: (cfg: AppConfig) => invoke<void>("set_app_config", { cfg }),
  readLogTail: (path: string, lines: number) =>
    invoke<string[]>("read_log_tail", { path, lines }),
  startLogStream: (path: string) => invoke<number>("start_log_stream", { path }),
  stopLogStream: (id: number) => invoke<void>("stop_log_stream", { id }),
};
