use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Storage error: {0}")]
    Storage(String),
    #[error("Processor '{stage}' failed: {message}")]
    Processor {
        stage: &'static str,
        message: String,
    },
    #[error("Model engine error: {0}")]
    Model(String),
    #[error("Runtime verification failed: {0}")]
    Security(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Operation cancelled by user: {0}")]
    Cancelled(String),
}

pub type Result<T> = std::result::Result<T, AppError>;

/// Represents a single unit of data flowing through the processor pipeline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataRecord {
    pub id: Uuid,
    pub source_uri: String,
    pub raw_content: String,
    pub cleaned_content: Option<String>,
    pub categories: Vec<String>,
    pub usability: UsabilityReport,
    pub stage: PipelineStage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PipelineStage {
    Indexed,
    Sorted,
    Prepared,
    Categorized,
    EvaluatedUsability,
    AwaitingFeedback,
    ApprovedForIngestion,
    Rejected,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsabilityReport {
    /// 0.0 (garbage/binary noise) to 1.0 (clean human-readable prose)
    pub readability_score: f32,
    pub noise_ratio: f32,
    pub is_usable: bool,
    pub flags: Vec<String>,
}

/// Supported model architectures / formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelFormat {
    Gguf,
    Safetensors,
    Onnx,
}

/// Final post-ingestion evaluation output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelEvaluation {
    pub integrity_ok: bool,
    pub nan_tensor_count: usize,
    pub perplexity_before: f64,
    pub perplexity_after: f64,
    pub kl_divergence: f64,
    /// -10.0 (severely degraded) to 0.0 (neutral) to +10.0 (measurable gain)
    pub intelligence_delta_score: f32,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceSnapshot {
    pub cpu_usage_pct: f32,
    pub logical_cores: usize,
    pub physical_cores: usize,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub used_ram_mb: u64,
    pub ram_usage_pct: f32,
    pub safe_worker_threads: usize,
    pub memory_pressure: bool,
    pub cpu_pressure: bool,
    pub advisory: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumableRunInfo {
    pub run_id: String,
    pub source_kind: String,
    pub source_path: String,
    pub status: String,
    pub records_processed: usize,
    pub remaining_staged: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Default)]
pub enum ComputeDeviceMode {
    #[default]
    Auto,
    Cpu,
    Gpu,
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Default)]
pub enum GpuBackendPreference {
    #[default]
    Auto,
    Cuda,
    Vulkan,
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserResourceSettings {
    /// None = Auto (50% baseline -> 75% burst). Some(n) = user-allocated thread count up to 100%.
    pub max_cpu_threads: Option<usize>,
    /// Allow scaling up to 75% of logical cores in Auto mode when machine is idle.
    pub allow_burst: bool,
    /// Pause/throttle workers when free RAM falls below reserve floor.
    pub ram_guard_enabled: bool,
    /// Minimum free RAM (in MB) reserved for the OS.
    pub min_free_ram_mb: u64,
    /// Preferred compute backend: Auto, Cpu, or Gpu.
    #[serde(default)]
    pub compute_device: ComputeDeviceMode,
    /// Preferred GPU runtime flavor when GPU is active.
    #[serde(default)]
    pub gpu_backend: GpuBackendPreference,
    /// Optional GPU adapter index (sets CUDA_VISIBLE_DEVICES / GGML_VK_VISIBLE_DEVICES).
    #[serde(default)]
    pub gpu_device_index: Option<usize>,
    /// When true, never let CPU/RAM auto-throttling reduce manual thread allocations.
    #[serde(default)]
    pub allow_full_cpu_override: bool,
}

impl Default for UserResourceSettings {
    fn default() -> Self {
        Self {
            max_cpu_threads: None,
            allow_burst: true,
            ram_guard_enabled: true,
            min_free_ram_mb: 1536,
            compute_device: ComputeDeviceMode::Auto,
            gpu_backend: GpuBackendPreference::Auto,
            gpu_device_index: None,
            allow_full_cpu_override: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelInferenceSettings {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
    pub min_p: f32,
    pub repeat_penalty: f32,
    pub max_tokens: u32,
    pub context_size: u32,
    pub batch_size: u32,
    pub gpu_layers: i32,
    pub cache_type_k: String,
    pub cache_type_v: String,
    pub prompt_batch_threads: Option<usize>,
    pub memory_fit: bool,
    pub system_prompt: String,
}

impl Default for ModelInferenceSettings {
    fn default() -> Self {
        Self {
            temperature: 0.7,
            top_p: 0.9,
            top_k: 40,
            min_p: 0.05,
            repeat_penalty: 1.1,
            max_tokens: 256,
            context_size: 4096,
            batch_size: 512,
            gpu_layers: 99,
            cache_type_k: "f16".to_string(),
            cache_type_v: "f16".to_string(),
            prompt_batch_threads: None,
            memory_fit: true,
            system_prompt: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveRuntimeStatus {
    pub selected_mode: ComputeDeviceMode,
    pub active_backend: String,
    pub gpu_available: bool,
    pub cpu_runtime_version: Option<String>,
    pub gpu_runtime_version: Option<String>,
    pub active_install_path: Option<String>,
    pub note: String,
    #[serde(default)]
    pub detected_devices: Vec<String>,
    #[serde(default)]
    pub runtime_diagnostic: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileTypeShare {
    pub ext: String,
    pub label: String,
    pub badge: String,
    pub count: usize,
    pub percentage: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataCard {
    pub id: String,
    pub name: String,
    pub category: String,
    pub source_path: String,
    pub created_at: i64,
    pub total_records: usize,
    pub approved_records: usize,
    pub usable_records: usize,
    pub duplicates_discarded: usize,
    pub avg_readability: f32,
    pub file_types: Vec<FileTypeShare>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub group: String,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub line: Option<usize>,
    #[serde(default)]
    pub weight: usize,
    #[serde(default)]
    pub has_error: bool,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub relation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphRoadblock {
    pub file_path: String,
    pub line: usize,
    pub column: usize,
    pub kind: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UniversalGraphPayload {
    pub domain: String,
    pub title: String,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    #[serde(default)]
    pub roadblocks: Vec<GraphRoadblock>,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelCompanionStatus {
    pub has_config_json: bool,
    pub has_tokenizer_json: bool,
    pub has_tokenizer_config_json: bool,
    pub has_genai_config_json: bool,
    pub sharded_index_present: bool,
    pub detected_config_arch: Option<String>,
    pub missing_requirements: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatWindowStyle {
    LlamaWebUi,
    MirroredChat,
    OnnxTensor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatCapabilityFlags {
    pub supports_streaming: bool,
    pub supports_file_upload: bool,
    pub supports_system_prompt: bool,
    pub supports_sampling_controls: bool,
    pub ready_to_execute: bool,
}