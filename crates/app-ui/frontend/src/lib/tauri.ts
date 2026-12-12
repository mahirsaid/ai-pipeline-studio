import { invoke } from '@tauri-apps/api/core'

export type TabId = 'workspace' | 'chat' | 'graph' | 'hub' | 'settings'
export type ComputeDeviceMode = 'Auto' | 'Cpu' | 'Gpu'
export type GpuBackendPreference = 'Auto' | 'Cuda' | 'Vulkan'

export interface GpuInfo {
  name: string
  vram_mb: number
  is_software_adapter: boolean
}

export interface SystemCapability {
  arch: string
  cpu_brand: string
  physical_cores: number
  total_ram_mb: number
  available_ram_mb: number
  gpus: GpuInfo[]
  best_vram_mb: number
  tier: string
  recommended_max_params_billions: number
  advisory: string
}

export interface ResourceSnapshot {
  cpu_usage_pct: number
  logical_cores: number
  physical_cores: number
  total_ram_mb: number
  available_ram_mb: number
  used_ram_mb: number
  ram_usage_pct: number
  safe_worker_threads: number
  memory_pressure: boolean
  cpu_pressure: boolean
  advisory: string
}

export interface ActiveRuntimeStatus {
  selected_mode: ComputeDeviceMode
  active_backend: string
  gpu_available: boolean
  cpu_runtime_version: string | null
  gpu_runtime_version: string | null
  active_install_path: string | null
  note: string
  detected_devices: string[]
  runtime_diagnostic: string | null
}

export interface ChatMessage {
  role: 'system' | 'user' | 'assistant'
  content: string
}
export interface PipelineStatsSnapshot {
  run_id: string
  total_records: number
  duplicates_discarded: number
  usable_count: number
  dirty_wasted_count: number
  usable_percentage: number
  avg_readability: number
  total_estimated_records: number
  remaining_records: number
  total_bytes: number
  processed_bytes: number
  remaining_bytes: number
  progress_pct: number
  current_phase: string
  phase_index: number
  phase_total: number
  stage_counts: Record<string, number>
  category_counts: Record<string, number>
  extension_counts: Record<string, number>
}

export interface ResumableRunInfo {
  run_id: string
  source_kind: string
  source_path: string
  status: string
  records_processed: number
  remaining_staged: number
}

export interface UsabilityReport {
  readability_score: number
  noise_ratio: number
  is_usable: boolean
  flags: string[]
}

export interface DataRecord {
  id: string
  source_uri: string
  raw_content: string
  cleaned_content: string | null
  categories: string[]
  usability: UsabilityReport
  stage: string
}

export interface FeedbackQueueResponse {
  awaiting_count: number
  approved_count: number
  rejected_count: number
  records: DataRecord[]
}

export interface FileTypeShare {
  ext: string
  label: string
  badge: string
  count: number
  percentage: number
}

export interface DataCard {
  id: string
  name: string
  category: string
  source_path: string
  created_at: number
  total_records: number
  approved_records: number
  usable_records: number
  duplicates_discarded: number
  avg_readability: number
  file_types: FileTypeShare[]
}

export interface LlamaServerSessionStatus {
  running: boolean
  port: number
  base_url: string
  model_name: string
  backend_used: string
  gpu_layers: number
  threads_used: number
  executable: string
  selected_device: string | null
  offload_summary: string | null
  diagnostic: string | null
}

export interface RuntimeInferenceOutput {
  backend_used: string
  gpu_layers: number
  threads_used: number
  executable: string
  output_text: string
  elapsed_ms: number
  selected_device: string | null
  offload_summary: string | null
  diagnostic: string | null
}
export type IngestionStrategy =
  | 'LoraFineTuneDataset'
  | 'PretrainingCorpus'
  | 'SupervisedFineTuning'
  | 'RagContextInjection'
  | 'StreamingMicrobatchApi'

export interface IngestionOptions {
  chunk_tokens: number
  chunk_overlap_tokens: number
  microbatch_size: number
  sft_instruction_prefix: string
}

export type ChatWindowStyle = 'llama_web_ui' | 'mirrored_chat' | 'onnx_tensor'

export interface ModelCompanionStatus {
  has_config_json: boolean
  has_tokenizer_json: boolean
  has_tokenizer_config_json: boolean
  has_genai_config_json: boolean
  sharded_index_present: boolean
  detected_config_arch: string | null
  missing_requirements: string[]
}

export interface ChatCapabilityFlags {
  supports_streaming: boolean
  supports_file_upload: boolean
  supports_system_prompt: boolean
  supports_sampling_controls: boolean
  ready_to_execute: boolean
}

export interface ModelSessionDescriptor {
  running: boolean
  format: 'Gguf' | 'Safetensors' | 'Onnx'
  engine_id: string
  model_name: string
  model_path: string
  default_window: ChatWindowStyle
  compatible_windows: ChatWindowStyle[]
  webui_url: string | null
  capabilities: ChatCapabilityFlags
  companions: ModelCompanionStatus
  readiness_note: string | null
  session_meta: LlamaServerSessionStatus | null
}

export interface LoadedModelProfile {
  model_name: string
  format: 'Gguf' | 'Safetensors' | 'Onnx'
  architecture: string
  path: string
  tensor_count: number
 estimated_params?: number
  file_size_bytes?: number
  context_length?: number | null
  tensors?: unknown[]
}

export interface DeepModelReport {
  profile: LoadedModelProfile
  companions?: ModelCompanionStatus
  [key: string]: unknown
}
export interface ModelScanProgress {
  step_index?: number
  label?: string
  completed?: boolean
  detail?: string
  progress_pct?: number
  step?: number
  percent?: number
  message?: string
}
export interface ModelCrawlMap {
  target_layers: string[]
  total_target_params: number
  strategy: IngestionStrategy
}

export interface IngestionOutcome {
  records_ingested: number
  output_artifact: string | null
  crawl_map: ModelCrawlMap
  chunks_written: number
  estimated_tokens: number
  microbatches_written: number
  secondary_artifacts: string[]
}

export interface HealthReport {
  model_name: string
  format: string
  file_exists: boolean
  tensor_count: number
  zero_byte_tensors: number
  integrity_ok: boolean
  note: string
}

export interface ModelEvaluation {
  integrity_ok: boolean
  nan_tensor_count: number
  perplexity_before: number
  perplexity_after: number
  kl_divergence: number
  intelligence_delta_score: number
  summary: string
}
export interface GraphNode {
  id: string
  label: string
  kind: string
  group: string
  file_path?: string | null
  line?: number | null
  weight: number
  has_error: boolean
  detail: string
}

export interface GraphEdge {
  source: string
  target: string
  relation: string
}

export interface GraphRoadblock {
  file_path: string
  line: number
  column: number
  kind: string
  snippet: string
}
export interface UserResourceSettings {
  max_cpu_threads: number | null
  allow_burst: boolean
  ram_guard_enabled: boolean
  min_free_ram_mb: number
  compute_device: ComputeDeviceMode
  gpu_backend: GpuBackendPreference
  gpu_device_index: number | null
  allow_full_cpu_override: boolean
}

export interface RuntimeReleaseAsset {
  name: string
  download_url: string
  size_bytes: number
  matches_host_arch: boolean
}

export interface RecommendedAsset {
  kind: 'LlamaCpp' | 'OnnxRuntime'
  version: string
  asset: RuntimeReleaseAsset
  match_reason: string
  recommended: boolean
}

export interface RecommendedRuntimesResponse {
  capability: SystemCapability
  recommended_assets: RecommendedAsset[]
  installed: [string, string, string, string][]
  fetch_error?: string | null
}
export interface UniversalGraphPayload {
  domain: string
  title: string
  nodes: GraphNode[]
  edges: GraphEdge[]
  roadblocks: GraphRoadblock[]
  summary: string
}
export interface ModelInferenceSettings {
  temperature: number
  top_p: number
  top_k: number
  min_p: number
  repeat_penalty: number
  max_tokens: number
  context_size: number
  batch_size: number
  gpu_layers: number
  cache_type_k: string
  cache_type_v: string
  prompt_batch_threads: number | null
  memory_fit: boolean
  system_prompt: string
}
export interface HubModelFile {
  source: string;
  repo_id: string;
  filename: string;
  download_url: string;
  size_bytes: number | null;
  fit_label: string;
}

export interface HubModelSummary {
  source: string;
  id: string;
  author: string;
  downloads: number;
  likes: number;
  tags: string[];
  summary: string;
  has_verified_models: boolean;
  verified_file_count: number;
  preloaded_files: HubModelFile[];
}

export interface HubDownloadProgress {
  filename: string;
  downloaded_bytes: number;
  total_bytes: number | null;
  progress_pct: number;
}

export interface HubRepoFile {
  filename: string
  size_bytes: number | null
  is_model_weight: boolean
  is_gguf: boolean
}


export const api = {
  getResourceSettings: () => invoke<UserResourceSettings>('get_resource_settings'),
  saveResourceSettings: (settings: UserResourceSettings) =>
    invoke<UserResourceSettings>('save_resource_settings', { settings }),

  getRecommendedRuntimes: (force?: boolean) =>
    invoke<RecommendedRuntimesResponse>('get_recommended_runtimes', { force }),
  installRuntimeAsset: (
    runtimeId: string,
    version: string,
    asset: RuntimeReleaseAsset,
    expectedSha256: string | null,
  ) =>
    invoke<string>('install_runtime_asset', {
      runtimeId,
      version,
      asset,
      expectedSha256,
    }),
  pickCodePath: (folder: boolean) => invoke<string | null>('pick_code_path', { folder }),
  analyzeCodeGraph: (path: string) =>
    invoke<UniversalGraphPayload>('analyze_code_graph', { path }),
  getDatasetGraph: (cardId?: string | null) =>
    invoke<UniversalGraphPayload>('get_dataset_graph', { cardId }),
  getModelTargetGraph: (strategy?: IngestionStrategy | null) =>
    invoke<UniversalGraphPayload>('get_model_target_graph', { strategy }),
  pickModelFile: () => invoke<string | null>('pick_model_file'),
  loadAndInspectModel: (modelPath: string) =>
    invoke<DeepModelReport>('load_and_inspect_model', { modelPath }),
  cancelModelInspect: () => invoke<void>('cancel_model_inspect'),

  crawlLoadedModelTargets: (strategy?: IngestionStrategy) =>
    invoke<ModelCrawlMap>('crawl_loaded_model_targets', { strategy }),
  runModelIngestion: (
    strategy: IngestionStrategy,
    cardId?: string | null,
    options?: IngestionOptions,
  ) => invoke<IngestionOutcome>('run_model_ingestion', { strategy, cardId, options }),

  checkLoadedModelHealth: () => invoke<HealthReport>('check_loaded_model_health'),
  runModelEvaluation: (
    beforeLogprobs: number[],
    afterLogprobs: number[],
    baseDist: number[],
    postDist: number[],
  ) =>
    invoke<ModelEvaluation>('run_model_evaluation', {
      beforeLogprobs,
      afterLogprobs,
      baseDist,
      postDist,
    }),

  getInferenceSettings: () => invoke<ModelInferenceSettings>('get_inference_settings'),
  saveInferenceSettings: (settings: ModelInferenceSettings) =>
    invoke<ModelInferenceSettings>('save_inference_settings', { settings }),

  startLlamaServerSession: () =>
    invoke<LlamaServerSessionStatus>('start_llama_server_session'),
  stopLlamaServerSession: () => invoke<void>('stop_llama_server_session'),
 openLlamaServerWebui: () =>
    invoke<LlamaServerSessionStatus>('open_llama_server_webui'),
  getModelSessionDescriptor: () =>
    invoke<ModelSessionDescriptor | null>('get_model_session_descriptor'),
  startModelSession: () =>
    invoke<ModelSessionDescriptor>('start_model_session'),
  stopModelSession: () => invoke<void>('stop_model_session'),
  runUnifiedChat: (messages: ChatMessage[], maxTokens?: number) =>
    invoke<RuntimeInferenceOutput>('run_unified_chat', { messages, maxTokens }),
  setActiveLoadedModel: (profile: LoadedModelProfile | null) =>
    invoke<void>('set_active_loaded_model', { profile }),
  runModelChat: (messages: ChatMessage[], maxTokens?: number) =>
    invoke<RuntimeInferenceOutput>('run_model_chat', { messages, maxTokens }),
  pickDataFile: () => invoke<string | null>('pick_data_file'),
  pickDataFolder: () => invoke<string | null>('pick_data_folder'),
  previewDataSource: (sourcePath: string) =>
    invoke<{ source_path: string; estimated_records: number; total_bytes: number }>(
      'preview_data_source',
      { sourcePath },
    ),
    
  runDataPipeline: (sourceKind: string, sourcePath: string) =>
    invoke<PipelineStatsSnapshot>('run_data_pipeline', { sourceKind, sourcePath }),
  cancelPipeline: () => invoke<void>('cancel_pipeline'),
  getResumableRun: () => invoke<ResumableRunInfo | null>('get_resumable_run'),
  resumeDataPipeline: () => invoke<PipelineStatsSnapshot>('resume_data_pipeline'),
  discardResumableRun: () => invoke<void>('discard_resumable_run'),

  getFeedbackQueue: (offset?: number, limit?: number) =>
    invoke<FeedbackQueueResponse>('get_feedback_queue', { offset, limit }),
  decideFeedbackRecord: (id: string, approved: boolean) =>
    invoke<void>('decide_feedback_record', { id, approved }),
  bulkApproveFeedback: (minReadability?: number) =>
    invoke<number>('bulk_approve_feedback', { minReadability }),

  createDataCard: (
    runId: string,
    name: string,
    category: string,
    autoApproveUsable?: boolean,
  ) =>
    invoke<DataCard>('create_data_card', { runId, name, category, autoApproveUsable }),
  listDataCards: () => invoke<DataCard[]>('list_data_cards'),
  deleteDataCard: (cardId: string) => invoke<void>('delete_data_card', { cardId }),
  getLiveResources: () => invoke<ResourceSnapshot>('get_live_resources'),
  getSystemCapability: (modelGb?: number, training?: boolean) =>
    invoke<{ capability: SystemCapability; model_fit: string | null }>('get_system_capability', {
      modelGb,
      training,
    }),
  openCapabilityPopout: () => invoke<void>('open_capability_popout'),
  getActiveRuntimeStatus: () => invoke<ActiveRuntimeStatus>('get_active_runtime_status'),
  checkRuntimeUpdates: (force: boolean) =>
    invoke<unknown[]>('check_runtime_updates', { force }),
  openAppDataFolder: () => invoke<void>('open_app_data_folder'),

  searchHubModels: (source: string, query: string, formatFilter: string) =>
    invoke<HubModelSummary[]>('search_hub_models', { source, query, formatFilter }),
  getHubModelFiles: (source: string, repoId: string, formatFilter?: string | null) =>
    invoke<HubModelFile[]>('get_hub_model_files', {
      source,
      repoId,
      formatFilter: formatFilter ?? null,
    }),
  downloadHubModel: (
    downloadUrl: string,
    repoId: string,
    filename: string,
    saveDir?: string | null
  ) =>
    invoke<string>('download_hub_model', {
      downloadUrl,
      repoId,
      filename,
      saveDir: saveDir ?? null,
    }),
  cancelHubDownload: () => invoke<void>('cancel_hub_download'),
}
