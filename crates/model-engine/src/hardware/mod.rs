use core_types::{
    AppError, ComputeDeviceMode, ModelInferenceSettings, ResourceSnapshot, Result,
    UserResourceSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::System;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vram_mb: u64,
    pub is_software_adapter: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MachineTier {
    EntryCpuOnly,
    MidrangeDesktop,
    Workstation,
    HighCompute,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemCapability {
    pub arch: String,
    pub cpu_brand: String,
    pub physical_cores: usize,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub gpus: Vec<GpuInfo>,
    pub best_vram_mb: u64,
    pub tier: MachineTier,
    pub recommended_max_params_billions: f32,
    pub advisory: String,
}

pub fn init_global_thread_limits() {
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);

    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var("RAYON_NUM_THREADS", logical.to_string());
    }
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(logical)
        .build_global();
}

pub fn has_usable_gpu() -> bool {
    detect_gpus()
        .iter()
        .any(|g| !g.is_software_adapter && g.vram_mb >= 1024)
}

fn sanitize_cache_type(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "q8_0" => "q8_0".to_string(),
        "q4_0" => "q4_0".to_string(),
        _ => "f16".to_string(),
    }
}

struct MonitorInner {
    sys: System,
    last_sample: Option<(Instant, ResourceSnapshot)>,
}

pub struct ResourceMonitor {
    inner: Mutex<MonitorInner>,
    settings: Mutex<UserResourceSettings>,
    inference: Mutex<ModelInferenceSettings>,
}

static MONITOR: OnceLock<ResourceMonitor> = OnceLock::new();

pub fn global_monitor() -> &'static ResourceMonitor {
    MONITOR.get_or_init(ResourceMonitor::new)
}

impl ResourceMonitor {
    pub fn new() -> Self {
        let mut sys = System::new_all();
        sys.refresh_cpu_usage();
        std::thread::sleep(Duration::from_millis(120));
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        Self {
            inner: Mutex::new(MonitorInner {
                sys,
                last_sample: None,
            }),
            settings: Mutex::new(UserResourceSettings::default()),
            inference: Mutex::new(ModelInferenceSettings::default()),
        }
    }

    pub fn get_settings(&self) -> UserResourceSettings {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_settings(&self, mut next: UserResourceSettings) -> UserResourceSettings {
        let logical = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        next.max_cpu_threads = next.max_cpu_threads.map(|n| n.clamp(1, logical));
        next.min_free_ram_mb = next.min_free_ram_mb.clamp(512, 32768);

        {
            let mut guard = self.settings.lock().unwrap_or_else(|e| e.into_inner());
            *guard = next.clone();
        }
        if let Ok(mut inner) = self.inner.lock() {
            inner.last_sample = None;
        }
        next
    }
    pub fn get_inference_settings(&self) -> ModelInferenceSettings {
        self.inference
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_inference_settings(
        &self,
        mut next: ModelInferenceSettings,
    ) -> ModelInferenceSettings {
        let logical = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        next.temperature = next.temperature.clamp(0.0, 2.0);
        next.top_p = next.top_p.clamp(0.0, 1.0);
        next.top_k = next.top_k.clamp(0, 200);
        next.min_p = next.min_p.clamp(0.0, 1.0);
        next.repeat_penalty = next.repeat_penalty.clamp(0.8, 2.0);
        next.max_tokens = next.max_tokens.clamp(16, 8192);
        next.context_size = next.context_size.clamp(512, 131072);
        next.batch_size = next.batch_size.clamp(32, 4096);
        next.gpu_layers = next.gpu_layers.clamp(0, 999);
        next.cache_type_k = sanitize_cache_type(&next.cache_type_k);
        next.cache_type_v = sanitize_cache_type(&next.cache_type_v);
        next.prompt_batch_threads = next.prompt_batch_threads.map(|n| n.clamp(1, logical));

        let mut guard = self.inference.lock().unwrap_or_else(|e| e.into_inner());
        *guard = next.clone();
        next
    }

    pub fn sample(&self) -> ResourceSnapshot {
        let cfg = self.get_settings();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((ts, ref cached)) = inner.last_sample {
            if ts.elapsed() < Duration::from_millis(200) {
                return cached.clone();
            }
        }

        inner.sys.refresh_memory();
        inner.sys.refresh_cpu_usage();

        let logical_cores = inner.sys.cpus().len().max(1);
        let physical_cores = inner
            .sys
            .physical_core_count()
            .unwrap_or(logical_cores)
            .max(1);
        let total_ram_mb = inner.sys.total_memory() / (1024 * 1024);
        let available_ram_mb = inner.sys.available_memory() / (1024 * 1024);
        let used_ram_mb = total_ram_mb.saturating_sub(available_ram_mb);
        let ram_usage_pct = if total_ram_mb > 0 {
            (used_ram_mb as f32 / total_ram_mb as f32) * 100.0
        } else {
            0.0
        };
        let cpu_usage_pct = inner.sys.global_cpu_usage();

        let reserve_mb = if cfg.ram_guard_enabled {
            cfg.min_free_ram_mb.min(total_ram_mb / 2)
        } else {
            384
        };
        let memory_pressure =
            cfg.ram_guard_enabled && (available_ram_mb < reserve_mb || ram_usage_pct >= 96.0);
        let cpu_pressure = cpu_usage_pct >= 92.0;

        let half_threads = (logical_cores / 2).max(1);
        let _burst_max = if cfg.allow_burst {
            ((logical_cores * 3) / 4)
                .max(half_threads)
                .min(logical_cores)
        } else {
            half_threads
        };

        let safe_worker_threads = if let Some(explicit) = cfg.max_cpu_threads {
            if cfg.ram_guard_enabled && !cfg.allow_full_cpu_override && available_ram_mb < 384 {
                1
            } else {
                explicit.clamp(1, logical_cores)
            }
        } else if memory_pressure && !cfg.allow_full_cpu_override {
            1
        } else if cpu_pressure && !cfg.allow_full_cpu_override {
            (logical_cores / 4).max(2).min(half_threads)
        } else {
            half_threads
        };

        let mode_tag = match cfg.compute_device {
            ComputeDeviceMode::Auto => "Auto",
            ComputeDeviceMode::Cpu => "CPU",
            ComputeDeviceMode::Gpu => "GPU",
        };

        let pipeline_threads = if let Some(explicit) = cfg.max_cpu_threads {
            explicit.clamp(1, logical_cores)
        } else if memory_pressure && !cfg.allow_full_cpu_override {
            1
        } else if cfg.allow_full_cpu_override {
            logical_cores
        } else if cfg.allow_burst {
            logical_cores
                .saturating_sub(2)
                .max((logical_cores * 3) / 4)
                .max(1)
                .min(logical_cores)
        } else {
            half_threads
        };

        let advisory = if let Some(explicit) = cfg.max_cpu_threads {
            let lock_tag = if cfg.allow_full_cpu_override {
                "Locked"
            } else {
                "Chosen"
            };
            format!("[Model: {mode_tag} | App CPU {lock_tag}: {explicit}/{logical_cores} threads]")
        } else if memory_pressure && !cfg.allow_full_cpu_override {
            format!("[Model: {mode_tag} | RAM tight ({available_ram_mb} MB free) — throttled to 1 thread]")
        } else {
            format!("[Model: {mode_tag} | App CPU: {pipeline_threads}/{logical_cores} threads]")
        };
        let snap = ResourceSnapshot {
            cpu_usage_pct,
            logical_cores,
            physical_cores,
            total_ram_mb,
            available_ram_mb,
            used_ram_mb,
            ram_usage_pct,
            safe_worker_threads,
            memory_pressure,
            cpu_pressure,
            advisory,
        };

        inner.last_sample = Some((Instant::now(), snap.clone()));
        snap
    }
    pub fn adaptive_worker_threads(&self, allow_burst: bool) -> usize {
        let cfg = self.get_settings();
        let snap = self.sample();
        if cfg.max_cpu_threads.is_some() {
            return snap.safe_worker_threads;
        }
        if snap.memory_pressure && !cfg.allow_full_cpu_override {
            return 1;
        }
        if cfg.allow_full_cpu_override {
            return snap.logical_cores;
        }
        if !allow_burst || !cfg.allow_burst {
            return snap.safe_worker_threads;
        }
        snap.logical_cores
            .saturating_sub(2)
            .max((snap.logical_cores * 3) / 4)
            .max(snap.safe_worker_threads)
            .min(snap.logical_cores)
    }

    /// CPU thread budget for data processing, ingestion, and AST work (always CPU-bound).
    pub fn pipeline_worker_threads(&self) -> usize {
        let cfg = self.get_settings();
        let snap = self.sample();
        if let Some(explicit) = cfg.max_cpu_threads {
            if cfg.ram_guard_enabled && !cfg.allow_full_cpu_override && snap.available_ram_mb < 384
            {
                return 1;
            }
            return explicit.clamp(1, snap.logical_cores);
        }
        if snap.memory_pressure && !cfg.allow_full_cpu_override {
            return 1;
        }
        if cfg.allow_full_cpu_override {
            return snap.logical_cores;
        }
        if cfg.allow_burst {
            snap.logical_cores
                .saturating_sub(2)
                .max((snap.logical_cores * 3) / 4)
                .max(1)
                .min(snap.logical_cores)
        } else {
            (snap.logical_cores / 2).max(1)
        }
    }

    /// CPU thread budget for model execution: lean driver threads when offloaded to GPU,
    /// full CPU worker budget when running on CPU.
    pub fn model_worker_threads(&self, use_gpu: bool, gpu_layers: i32) -> usize {
        let snap = self.sample();
        if use_gpu && gpu_layers > 0 {
            snap.physical_cores.clamp(2, 4).min(snap.logical_cores)
        } else {
            self.adaptive_worker_threads(true)
        }
    }
    pub fn wait_for_headroom(
        &self,
        cancel: &AtomicBool,
        extra_needed_mb: u64,
    ) -> Result<ResourceSnapshot> {
        let cfg = self.get_settings();
        if !cfg.ram_guard_enabled || cfg.allow_full_cpu_override {
            if cancel.load(Ordering::Relaxed) {
                return Err(AppError::Cancelled("Cancelled by user".into()));
            }
            return Ok(self.sample());
        }

        for _ in 0..40 {
            if cancel.load(Ordering::Relaxed) {
                return Err(AppError::Cancelled("Cancelled by user".into()));
            }
            let snap = self.sample();
            let reserve_mb = cfg.min_free_ram_mb.min(snap.total_ram_mb / 2);
            if snap.available_ram_mb >= reserve_mb + extra_needed_mb && snap.cpu_usage_pct < 92.0 {
                return Ok(snap);
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }

        if cancel.load(Ordering::Relaxed) {
            return Err(AppError::Cancelled("Cancelled by user".into()));
        }
        let snap = self.sample();
        if snap.available_ram_mb < 1024 + extra_needed_mb {
            return Err(AppError::Model(format!(
                "Stopped to protect system stability: only {} MB RAM free (needed ~{} MB headroom).",
                snap.available_ram_mb,
                1024 + extra_needed_mb
            )));
        }
        Ok(snap)
    }
}

impl Default for ResourceMonitor {
    fn default() -> Self {
        Self::new()
    }
}

pub fn profile_system() -> SystemCapability {
    let sys = System::new_all();
    let arch = std::env::consts::ARCH.to_string();

    let cpu_brand = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .unwrap_or_else(|| "Unknown CPU".to_string());

    let physical_cores = sys
        .physical_core_count()
        .unwrap_or_else(|| sys.cpus().len());
    let total_ram_mb = sys.total_memory() / (1024 * 1024);
    let available_ram_mb = sys.available_memory() / (1024 * 1024);

    let gpus = detect_gpus();
    let best_vram_mb = gpus
        .iter()
        .filter(|g| !g.is_software_adapter)
        .map(|g| g.vram_mb)
        .max()
        .unwrap_or(0);

    let (tier, max_params, advisory) = evaluate_tier(total_ram_mb, best_vram_mb);

    SystemCapability {
        arch,
        cpu_brand,
        physical_cores,
        total_ram_mb,
        available_ram_mb,
        gpus,
        best_vram_mb,
        tier,
        recommended_max_params_billions: max_params,
        advisory,
    }
}

pub fn match_model_fit(
    cap: &SystemCapability,
    estimated_model_gb: f32,
    training: bool,
) -> &'static str {
    let multiplier = if training { 2.5 } else { 1.25 };
    let required_mb = (estimated_model_gb * 1024.0 * multiplier) as u64;

    if cap.best_vram_mb >= required_mb {
        "Optimal (Fits fully in GPU VRAM)"
    } else if cap.available_ram_mb >= required_mb {
        "Compatible (CPU / Partial GPU Offload — slower throughput)"
    } else {
        "Exceeds Safe Memory (High risk of OOM or heavy disk paging)"
    }
}

fn evaluate_tier(total_ram_mb: u64, best_vram_mb: u64) -> (MachineTier, f32, String) {
    if best_vram_mb >= 22_000 || (total_ram_mb >= 62_000 && best_vram_mb >= 12_000) {
        (
            MachineTier::HighCompute,
            34.0,
            "Suitable for 14B–34B quantized models and local LoRA fine-tuning.".into(),
        )
    } else if best_vram_mb >= 10_000 || total_ram_mb >= 30_000 {
        (
            MachineTier::Workstation,
            14.0,
            "Suitable for 7B–14B Q4_K_M models and lightweight LoRA adapters.".into(),
        )
    } else if best_vram_mb >= 5_500 || total_ram_mb >= 14_000 {
        (
            MachineTier::MidrangeDesktop,
            8.0,
            "Best suited for 3B–8B Q4_K_M models; use RAG or small-batch LoRA.".into(),
        )
    } else {
        (
            MachineTier::EntryCpuOnly,
            3.0,
            "Low memory/VRAM detected. Stick to 1B–3B quantized models (Q4) and CPU/RAG mode."
                .into(),
        )
    }
}

#[cfg(target_os = "windows")]
fn detect_gpus() -> Vec<GpuInfo> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };

    let mut result = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return result;
        };

        let mut index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            if let Ok(desc) = adapter.GetDesc1() {
                let end = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..end]);
                let vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);
                let is_software_adapter = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0;

                result.push(GpuInfo {
                    name,
                    vram_mb,
                    is_software_adapter,
                });
            }
            index += 1;
        }
    }
    result
}

#[cfg(not(target_os = "windows"))]
fn detect_gpus() -> Vec<GpuInfo> {
    Vec::new()
}
