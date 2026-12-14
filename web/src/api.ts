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

export const api = {
  appInfo: () => invoke<AppInfo>("get_app_info"),
  listModelScripts: () => invoke<ModelScriptRow[]>("list_model_scripts"),
  startModelScript: (path: string) => invoke<string>("start_model_script", { path }),
  stopModelScript: (path: string) => invoke<string>("stop_model_script", { path }),
  scriptHealth: (path: string) => invoke<ScriptHealth>("check_script_health", { path }),
  systemStatus: () => invoke<[string, string][]>("system_status"),
  readLogTail: (path: string, lines: number) =>
    invoke<string[]>("read_log_tail", { path, lines }),
  startLogStream: (path: string) => invoke<number>("start_log_stream", { path }),
  stopLogStream: (id: number) => invoke<void>("stop_log_stream", { id }),
};