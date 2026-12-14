// Tauri invoke 封装与共享类型：组件只跟这层说话，不直接 import @tauri-apps。
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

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

export interface ScriptDocument {
  path: string;
  content: string;
  encoding: string;
  modifiedMs: number;
  size: number;
}

export interface SystemStatus {
  vram: string;
  temp: string;
  util: string;
}

export interface LibraryModelRow {
  name: string;
  path: string;
  mmproj: string;
  note: string;
  engine: string;
  effectiveEngine: string;
  arch: string;
  pinned: boolean;
  lastUsed: number;
  fileSize: number;
  tags: string[];
  port: string;
  fileExists: boolean;
  running: boolean;
  loading: boolean;
  params: LibraryModelParams;
}

export interface LibraryModelParams {
  ctx: string; ngl: string; fa: string; threads: string; batch: string; parallel: string;
  extra: string; kv: string; shard: string; spec_type: string; spec_draft_n_max: string;
  ubatch: string; n_cpu_moe: string; fit: string; reasoning: string; cache_ram: string;
  split_mode: string; main_gpu: string; api_key: string; jinja: boolean; no_mmap: boolean;
  mlock: boolean; no_warmup: boolean; reasoning_format: string; reasoning_budget: string;
  reasoning_effort: string; kv_unified: string; fit_target: string; fit_ctx: string;
  cache_reuse: string; context_shift: string; tune: string; vision: string; drafting: string;
  draft: string; draft_vocab: string; mtp: string; split_engine: string; gpu: string;
  idle_unload: string; kv_resident: string; no_api_key: boolean; lazy_load: boolean;
  turbo: string; fast_kernels: boolean; deterministic: boolean; kv_prealloc: boolean;
  kv_offload: string; tune_allow_small: boolean; ple_gguf: string; ngram: string;
  qwen4_route: string; ram_keep_gib: string;
}

export interface LibraryModelTune {
  name: string;
  engine: string;
  params: LibraryModelParams;
  mmproj: string;
  running: boolean;
  loading: boolean;
  description: string;
}

export interface ImportLibraryModelsResult {
  addedNames: string[];
  duplicates: number;
  scanned: number;
}

export interface HubFileItem {
  path: string;
  name: string;
  size: number;
  isVision: boolean;
  shardTotal?: number;
  groupSize: number;
}

export interface HubFilesResult {
  label: string;
  repoId: string;
  files: HubFileItem[];
  selectedModel: string;
  selectedVision: string;
  defaultDir: string;
}

export interface HubDownloadResult extends ImportLibraryModelsResult {
  message: string;
}

export interface HubDownloadState {
  active: boolean;
  fileIdx: number;
  totalFiles: number;
  currentName: string;
  currentDone: number;
  currentTotal: number;
  totalDone: number;
  totalAll: number;
  speedBps: number;
  etaSecs?: number;
  result?: HubDownloadResult | null;
}

export interface HubCleanResult {
  count: number;
  bytes: number;
}

type HubDownloadStateWire = Omit<HubDownloadState, "result"> & {
  result?: HubDownloadResult | { Ok: HubDownloadResult } | { Err: string } | null;
};

export interface QuickChatReply {
  content: string;
  reasoning: string;
  elapsedMs: number;
  completionTokens: number;
  tps: number | null;
  promptTps: number | null;
}

export interface QuickChatRequest {
  name: string;
  prompt: string;
  history: [string, string][];
  imagePath: string | null;
  maxTokens: number;
}

// 原生文件拖放由 Tauri 提供，路径不会经过浏览器 File 对象，后端可直接读取 GGUF。
export function onNativeModelDrop(handlers: {
  onHover: (hovering: boolean) => void;
  onDrop: (paths: string[]) => void;
}): Promise<() => void> {
  return getCurrentWebviewWindow().onDragDropEvent((event) => {
    const payload = event.payload;
    if (payload.type === "enter" || payload.type === "over") handlers.onHover(true);
    if (payload.type === "leave") handlers.onHover(false);
    if (payload.type === "drop") {
      handlers.onHover(false);
      if (payload.paths.length) handlers.onDrop(payload.paths);
    }
  });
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
  router_idle_unload_min: number;
  router_resident_models: string[];
  log_retention_days: number;
  auto_check_update: boolean;
  auto_update: boolean;
}

export interface AppUpdateStatus {
  currentVersion: string;
  checked: boolean;
  latestVersion: string | null;
  updateAvailable: boolean;
  releaseUrl: string | null;
  assetName: string | null;
  assetSize: number | null;
  selfUpdateSupported: boolean;
  message: string;
}

export interface BackupImportResult {
  cancelled: boolean;
  message: string;
  snapshotPath: string | null;
  modelCount: number;
  appConfig: AppConfig | null;
}

export interface RouterStatus {
  running: boolean;
  port: string;
  bindAddr: string;
  activeModel: string | null;
  lastError: string | null;
  requestsServed: number;
  switchingTo: string | null;
}

export interface RouterLogEntry {
  timeHms: string;
  path: string;
  model: string;
  engine: string;
  switched: boolean;
  resident: boolean;
  status: number;
  elapsedMs: number;
}
export interface EnginePathStatus {
  path: string;
  resolvedPath: string;
  exists: boolean;
  valid: boolean;
  version: string;
  message: string;
}

export interface EngineManagementItem extends EnginePathStatus {
  kind: string;
  cudaReady: boolean;
}

export interface LlamaVersionItem {
  slotName: string;
  tag: string;
  path: string;
  sizeBytes: number;
  isLegacy: boolean;
  active: boolean;
}

export interface EngineJobState {
  running: boolean;
  kind: string;
  phase: string;
  pct: number;
  detail: string;
  done: boolean;
  ok: boolean;
  version: string;
  newPath: string;
}

export interface EngineManagementState {
  engines: EngineManagementItem[];
  llamaVersions: LlamaVersionItem[];
  job: EngineJobState;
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

export interface LibraryModelPreset {
  name: string;
  engine: string;
  params: LibraryModelParams;
}

export interface ScriptMutationResult {
  path: string;
  message: string;
}

export interface BatchDeleteResult {
  message: string;
  deleted: number;
  skipped: number;
  failed: number;
}

export interface ScriptDetail {
  path: string;
  name: string;
  kind: string;
  port: string;
  running: boolean;
  loading: boolean;
  strataTag: string;
  note: string;
  launchCommand: string;
  apiUrl: string;
  strataConfig: string | null;
  modelFiles: string[];
}

export const api = {
  appInfo: () => invoke<AppInfo>("get_app_info"),
  listModelScripts: () => invoke<ModelScriptRow[]>("list_model_scripts"),
  startModelScript: (path: string) => invoke<string>("start_model_script", { path }),
  stopModelScript: (path: string) => invoke<string>("stop_model_script", { path }),
  readScriptDocument: (path: string) => invoke<ScriptDocument>("read_script_document", { path }),
  saveScriptDocument: (path: string, content: string, expectedModifiedMs: number) =>
    invoke<ScriptDocument>("save_script_document", { path, content, expectedModifiedMs }),
  scriptLogPath: (path: string) => invoke<string>("script_log_path", { path }),
  revealPath: (path: string) => invoke<string>("reveal_path", { path }),
  importScript: () => invoke<ScriptMutationResult>("import_script"),
  importScriptFrom: (path: string) =>
    invoke<ScriptMutationResult>("import_script_from", { path }),
  importStrataJson: (path: string) =>
    invoke<ScriptMutationResult>("import_strata_json", { path }),
  deleteScripts: (paths: string[]) =>
    invoke<BatchDeleteResult>("delete_scripts", { paths }),
  renameScript: (path: string, newName: string) =>
    invoke<string>("rename_script", { path, newName }),
  scriptDetail: (path: string) => invoke<ScriptDetail>("script_detail", { path }),
  setScriptPort: (path: string, port: string) =>
    invoke<string>("set_script_port", { path, port }),
  setScriptKind: (path: string, kind: string) =>
    invoke<ScriptMutationResult>("set_script_kind", { path, kind }),
  setScriptNote: (path: string, note: string) =>
    invoke<string>("set_script_note", { path, note }),
  openScriptPage: (path: string) => invoke<string>("open_script_page", { path }),
  openScriptInEditor: (path: string) => invoke<string>("open_script_in_editor", { path }),
  pickStrataJsonFile: () => invoke<string | null>("pick_strata_json_file"),
  attachScriptStrataJson: (path: string, jsonPath: string) =>
    invoke<string>("attach_script_strata_json", { path, jsonPath }),
  scriptToModelLibrary: (path: string) =>
    invoke<string>("script_to_model_library", { path }),
  exportLibraryModelScript: (name: string) => invoke<string>("export_library_model_script", { name }),
  listLibraryModels: () => invoke<LibraryModelRow[]>("list_library_models"),
  startLibraryModel: (name: string) => invoke<string>("start_library_model", { name }),
  stopLibraryModel: (name: string) => invoke<string>("stop_library_model", { name }),
  toggleLibraryModelPin: (name: string) => invoke<string>("toggle_library_model_pin", { name }),
  updateLibraryModelMetadata: (name: string, newName: string, note: string, tags: string[], engine: string) =>
    invoke<string>("update_library_model_metadata", { name, newName, note, tags, engine }),
  relocateLibraryModel: (name: string, path: string) =>
    invoke<string>("relocate_library_model", { name, path }),
  setLibraryModelVision: (name: string, path: string) =>
    invoke<string>("set_library_model_vision", { name, path }),
  removeLibraryModel: (name: string) => invoke<string>("remove_library_model", { name }),
  pickLibraryModelFiles: () => invoke<string[]>("pick_library_model_files"),
  pickLibraryModelDirectory: () => invoke<string>("pick_library_model_directory"),
  importLibraryModels: (paths: string[]) =>
    invoke<ImportLibraryModelsResult>("import_library_models", { paths }),
  fetchHubFiles: (input: string, source: string, hfMirror: boolean) =>
    invoke<HubFilesResult>("fetch_hub_files", { input, source, hfMirror }),
  startHubDownload: (selectedModel: string, selectedVision: string, destDir: string) =>
    invoke<void>("start_hub_download", { selectedModel, selectedVision, destDir }),
  getHubDownloadState: async (): Promise<HubDownloadState> => {
    const state = await invoke<HubDownloadStateWire>("get_hub_download_state");
    const result = state.result;
    if (result && "Err" in result) throw result.Err;
    return { ...state, result: result && "Ok" in result ? result.Ok : result };
  },
  cancelHubDownload: () => invoke<void>("cancel_hub_download"),
  pickHubDownloadDirectory: () => invoke<string | null>("pick_hub_download_directory"),
  cleanHubPartFiles: (destDir: string) =>
    invoke<HubCleanResult | string>("clean_hub_part_files", { destDir }),
  getLibraryModelTune: (name: string) => invoke<LibraryModelTune>("get_library_model_tune", { name }),
  saveLibraryModelTune: (name: string, params: LibraryModelParams, mmproj: string) =>
    invoke<LibraryModelTune>("save_library_model_tune", { name, params, mmproj }),
  resetLibraryModelTune: (name: string) => invoke<LibraryModelTune>("reset_library_model_tune", { name }),
  autoTuneLibraryModel: (name: string) => invoke<LibraryModelTune>("auto_tune_library_model", { name }),
  listLibraryModelPresets: (engine: string) =>
    invoke<LibraryModelPreset[]>("list_library_model_presets", { engine }),
  saveLibraryModelPreset: (name: string, engine: string, params: LibraryModelParams) =>
    invoke<void>("save_library_model_preset", { name, engine, params }),
  deleteLibraryModelPreset: (name: string, engine: string) =>
    invoke<void>("delete_library_model_preset", { name, engine }),
  recommendLibraryModelTune: (name: string) =>
    invoke<LibraryModelTune>("recommend_library_model_tune", { name }),
  pickLibraryChatImage: () => invoke<string | null>("pick_library_chat_image"),
  testLibraryModel: (request: QuickChatRequest) =>
    invoke<QuickChatReply>("test_library_model", { ...request }),
  scriptHealth: (path: string) => invoke<ScriptHealth>("check_script_health", { path }),
  systemStatus: () => invoke<[string, string][]>("system_status"),
  getScriptTune: (path: string) => invoke<ScriptTune>("get_script_tune", { path }),
  setScriptTune: (path: string, params: TuneParams) =>
    invoke<void>("set_script_tune", { path, params }),
  autoTuneScript: (path: string) => invoke<ScriptTune>("auto_tune_script", { path }),
  getAppConfig: () => invoke<AppConfig>("get_app_config"),
  setAppConfig: (cfg: AppConfig) => invoke<void>("set_app_config", { cfg }),
  checkAppUpdate: () => invoke<AppUpdateStatus>("check_app_update"),
  openAppRelease: () => invoke<string>("open_app_release"),
  exportAppBackup: () => invoke<string | null>("export_app_backup"),
  importAppBackup: () => invoke<BackupImportResult>("import_app_backup"),
  getLanIps: () => invoke<string[]>("get_lan_ips"),
  openLanFirewall: () => invoke<string>("open_lan_firewall"),
  getRouterStatus: () => invoke<RouterStatus>("get_router_status"),
  listRouterLogs: () => invoke<RouterLogEntry[]>("list_router_logs"),
  clearRouterLogs: () => invoke<void>("clear_router_logs"),
  pickSettingsDirectory: () => invoke<string | null>("pick_settings_directory"),
  checkEnginePath: (kind: string, path: string, comfyPath = "") =>
    invoke<EnginePathStatus>("check_engine_path", { kind, path, comfyPath }),
  getEngineManagementState: () =>
    invoke<EngineManagementState>("get_engine_management_state"),
  startEngineUpdate: (kind: string) => invoke<void>("start_engine_update", { kind }),
  clearEngineJob: () => invoke<void>("clear_engine_job"),
  switchLlamaVersion: (path: string) => invoke<void>("switch_llama_version", { path }),
  deleteLlamaVersion: (path: string) => invoke<void>("delete_llama_version", { path }),
  openEngineDirectory: (kind: string) => invoke<void>("open_engine_directory", { kind }),
  readLogTail: (path: string, lines: number) =>
    invoke<string[]>("read_log_tail", { path, lines }),
  startLogStream: (path: string) => invoke<number>("start_log_stream", { path }),
  stopLogStream: (id: number) => invoke<void>("stop_log_stream", { id }),
};
