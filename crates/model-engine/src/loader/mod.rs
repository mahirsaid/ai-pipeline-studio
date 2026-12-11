use candle_core::quantized::gguf_file;
use candle_core::Device;
use core_types::{AppError, ModelFormat, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TensorDescriptor {
    pub name: String,
    pub shape: Vec<usize>,
    pub dtype: String,
    pub byte_offset: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedModelProfile {
    pub path: PathBuf,
    pub format: ModelFormat,
    pub architecture: String,
    pub model_name: String,
    pub context_length: Option<u64>,
    pub tensor_count: usize,
    pub estimated_params: u64,
    pub file_size_bytes: u64,
    pub tensors: Vec<TensorDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeuralTopologyStats {
    pub attention_params: u64,
    pub attention_ratio_pct: f32,
    pub mlp_params: u64,
    pub mlp_ratio_pct: f32,
    pub embedding_params: u64,
    pub embedding_ratio_pct: f32,
    pub norm_params: u64,
    pub layer_blocks_detected: usize,
    pub effective_bits_per_weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeightDistributionStats {
    pub scanned_tensors: usize,
    pub scanned_weights: u64,
    pub min_weight: f32,
    pub max_weight: f32,
    pub mean_weight: f64,
    pub std_dev: f64,
    /// % of weights with |w| < 1e-4 (sparsity / dead-weight ratio)
    pub sparsity_rate_pct: f64,
    /// % of weights beyond 3 standard deviations (outlier spikes)
    pub outlier_rate_pct: f64,
    pub nan_inf_count: u64,
    pub threads_used: usize,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeepModelReport {
    pub profile: LoadedModelProfile,
    pub topology: NeuralTopologyStats,
    pub weights: WeightDistributionStats,
    #[serde(default)]
    pub companions: core_types::ModelCompanionStatus,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectStageProgress {
    pub step_index: u8, // 1..=4
    pub label: String,
    pub completed: bool,
    pub detail: String,
    pub progress_pct: f32,
}

pub fn detect_format(path: &Path) -> Result<ModelFormat> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .as_deref()
    {
        Some("gguf") => Ok(ModelFormat::Gguf),
        Some("safetensors") => Ok(ModelFormat::Safetensors),
        Some("onnx") => Ok(ModelFormat::Onnx),
        other => Err(AppError::Model(format!(
            "Unsupported model extension: {:?}",
            other
        ))),
    }
}

pub fn inspect_model(path: impl AsRef<Path>) -> Result<LoadedModelProfile> {
    let path = path.as_ref();
    let format = detect_format(path)?;
    let file_size_bytes = std::fs::metadata(path)?.len();

    match format {
        ModelFormat::Gguf => inspect_gguf_header(path, file_size_bytes).map(|(p, _)| p),
        ModelFormat::Safetensors => inspect_safetensors(path, file_size_bytes),
        ModelFormat::Onnx => inspect_onnx(path, file_size_bytes),
    }
}

/// Performs multi-threaded deep inspection of internal model tensors, neural layer
/// distribution, and weight statistics while emitting live stage checkmarks.
pub fn deep_inspect_model<F>(path: impl AsRef<Path>, on_progress: F) -> Result<DeepModelReport>
where
    F: FnMut(InspectStageProgress) + Send,
{
    deep_inspect_model_controlled(path, &AtomicBool::new(false), on_progress)
}

pub fn deep_inspect_model_controlled<F>(
    path: impl AsRef<Path>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<DeepModelReport>
where
    F: FnMut(InspectStageProgress) + Send,
{
    if cancel.load(Ordering::Relaxed) {
        return Err(AppError::Cancelled("Model inspection cancelled".into()));
    }
    let start = std::time::Instant::now();
    let path = path.as_ref();
    let format = detect_format(path)?;
    let file_size_bytes = std::fs::metadata(path)?.len();

    on_progress(InspectStageProgress {
        step_index: 1,
        label: "Parse Model Header & Metadata".into(),
        completed: false,
        detail: "Reading binary header and tensor directory...".into(),
        progress_pct: 5.0,
    });

    let (profile, gguf_content) = match format {
        ModelFormat::Gguf => {
            let (p, c) = inspect_gguf_header(path, file_size_bytes)?;
            (p, Some(Arc::new(c)))
        }
        ModelFormat::Safetensors => (inspect_safetensors(path, file_size_bytes)?, None),
        ModelFormat::Onnx => (inspect_onnx(path, file_size_bytes)?, None),
    };

    if cancel.load(Ordering::Relaxed) {
        return Err(AppError::Cancelled("Model inspection cancelled".into()));
    }

    on_progress(InspectStageProgress {
        step_index: 1,
        label: "Parse Model Header & Metadata".into(),
        completed: true,
        detail: format!(
            "{} ({}) — {} tensors, {} params",
            profile.model_name,
            profile.architecture,
            profile.tensor_count,
            profile.estimated_params
        ),
        progress_pct: 20.0,
    });

    on_progress(InspectStageProgress {
        step_index: 2,
        label: "Map Neural Network Topology".into(),
        completed: false,
        detail: "Classifying Attention, MLP, Embedding, and Norm layers...".into(),
        progress_pct: 25.0,
    });

    let topology = compute_topology(&profile);

    on_progress(InspectStageProgress {
        step_index: 2,
        label: "Map Neural Network Topology".into(),
        completed: true,
        detail: format!(
            "Attn {:.1}% | MLP {:.1}% | Emb {:.1}% | {:.2} bits/weight",
            topology.attention_ratio_pct,
            topology.mlp_ratio_pct,
            topology.embedding_ratio_pct,
            topology.effective_bits_per_weight
        ),
        progress_pct: 40.0,
    });

    let res_snap = crate::hardware::global_monitor().sample();
    let worker_threads = crate::hardware::global_monitor().adaptive_worker_threads(true);

    on_progress(InspectStageProgress {
        step_index: 3,
        label: format!("Streaming Weight Scan ({worker_threads} safe threads)"),
        completed: false,
        detail: format!("Dequantizing 1 tensor at a time ({})...", res_snap.advisory),
        progress_pct: 45.0,
    });

    let weights = match (format, gguf_content) {
        (ModelFormat::Gguf, Some(content)) => {
            scan_gguf_weights_parallel(path, content, worker_threads, cancel, &mut on_progress)?
        }
        _ => WeightDistributionStats {
            scanned_tensors: 0,
            scanned_weights: 0,
            min_weight: 0.0,
            max_weight: 0.0,
            mean_weight: 0.0,
            std_dev: 0.0,
            sparsity_rate_pct: 0.0,
            outlier_rate_pct: 0.0,
            nan_inf_count: 0,
            threads_used: worker_threads,
            elapsed_ms: start.elapsed().as_millis(),
        },
    };

    on_progress(InspectStageProgress {
        step_index: 3,
        label: format!("Streaming Weight Scan ({worker_threads} safe threads)"),
        completed: true,
        detail: format!(
            "Scanned {} weights in {} ms (NaN/Inf: {})",
            weights.scanned_weights, weights.elapsed_ms, weights.nan_inf_count
        ),
        progress_pct: 95.0,
    });

    on_progress(InspectStageProgress {
        step_index: 4,
        label: "Compile Neural Statistics".into(),
        completed: true,
        detail: "All model checks complete.".into(),
        progress_pct: 100.0,
    });

   let companions = inspect_companion_files(path, profile.format);
    Ok(DeepModelReport {
        profile,
        topology,
        weights,
        companions,
    })
}
#[derive(Default)]
struct PartialTensorStat {
    count: u64,
    sum: f64,
    sum_sq: f64,
    min: f32,
    max: f32,
    near_zero: u64,
    nan_inf: u64,
}

fn scan_gguf_weights_parallel<F>(
    path: &Path,
    content: Arc<gguf_file::Content>,
    worker_threads: usize,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<WeightDistributionStats>
where
    F: FnMut(InspectStageProgress),
{
    let scan_start = std::time::Instant::now();
    let tensor_names: Vec<String> = content.tensor_infos.keys().cloned().collect();
    let total = tensor_names.len().max(1);
    let done_counter = Arc::new(AtomicUsize::new(0));
    let giant_tensor_lock = Arc::new(std::sync::Mutex::new(()));

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(worker_threads.max(1))
        .build()
        .map_err(|e| AppError::Model(format!("Thread pool error: {e}")))?;

    // Pass 1: Compute stats one tensor at a time and immediately drop f32 buffer (O(1) tensor RAM).
    let (tx, rx) = std::sync::mpsc::channel::<usize>();
    let tx_sync = std::sync::Mutex::new(tx);

    let partials: Vec<Result<PartialTensorStat>> = std::thread::scope(|s| {
        let tensor_names_ref = &tensor_names;
        let content_ref = &content;
        let pool_ref = &pool;
        let done_ref = &done_counter;
        let lock_ref = &giant_tensor_lock;
        let handle = s.spawn(move || {
            let tx_owned = tx_sync;
            pool_ref.install(|| {
                tensor_names_ref
                    .par_iter()
                    .with_max_len(1)
                    .map_init(
                        || File::open(path).map(BufReader::new),
                        |reader_res, name| {
                            if cancel.load(Ordering::Relaxed) {
                                return Err(AppError::Cancelled("Model scan aborted".into()));
                            }
                            let elems = content_ref
                                .tensor_infos
                                .get(name)
                                .map(|i| i.shape.dims().iter().product::<usize>() as u64)
                                .unwrap_or(0);
                            let est_mb = ((elems * 4) / (1024 * 1024)).max(1);
                            let _giant_guard = if est_mb >= 128 {
                                Some(lock_ref.lock().unwrap_or_else(|e| e.into_inner()))
                            } else {
                                None
                            };
                            crate::hardware::global_monitor().wait_for_headroom(cancel, est_mb)?;

                            let reader = reader_res
                                .as_mut()
                                .map_err(|e| AppError::Model(e.to_string()))?;
                            let qtensor =
                                content_ref
                                    .tensor(reader, name, &Device::Cpu)
                                    .map_err(|e| {
                                        AppError::Model(format!("Tensor '{name}' read error: {e}"))
                                    })?;
                            let vals = qtensor
                                .dequantize(&Device::Cpu)
                                .and_then(|t| t.flatten_all())
                                .and_then(|t| t.to_vec1::<f32>())
                                .map_err(|e| {
                                    AppError::Model(format!("Dequantize '{name}' error: {e}"))
                                })?;

                            let mut st = PartialTensorStat {
                                min: f32::INFINITY,
                                max: f32::NEG_INFINITY,
                                ..Default::default()
                            };
                            for &v in &vals {
                                if !v.is_finite() {
                                    st.nan_inf += 1;
                                    continue;
                                }
                                st.count += 1;
                                let d = v as f64;
                                st.sum += d;
                                st.sum_sq += d * d;
                                if v < st.min {
                                    st.min = v;
                                }
                                if v > st.max {
                                    st.max = v;
                                }
                                if v.abs() < 1e-4 {
                                    st.near_zero += 1;
                                }
                            }
                            drop(vals);

                            let finished = done_ref.fetch_add(1, Ordering::Relaxed) + 1;
                            if finished.is_multiple_of(12) || finished == total {
                                if let Ok(guard) = tx_owned.lock() {
                                    let _ = guard.send(finished);
                                }
                            }
                            Ok(st)
                        },
                    )
                    .collect()
            })
        });

        while let Ok(done) = rx.recv() {
            let pct = 45.0 + (done as f32 / total as f32) * 35.0;
            on_progress(InspectStageProgress {
                step_index: 3,
                label: format!("Streaming Weight Scan ({worker_threads} safe threads)"),
                completed: false,
                detail: format!("Pass 1/2: {done} / {total} tensors..."),
                progress_pct: pct,
            });
        }
        handle
            .join()
            .map_err(|_| AppError::Model("Worker thread panicked".into()))
    })?;

    let mut total_count = 0u64;
    let mut total_sum = 0.0f64;
    let mut total_sum_sq = 0.0f64;
    let mut global_min = f32::INFINITY;
    let mut global_max = f32::NEG_INFINITY;
    let mut total_near_zero = 0u64;
    let mut total_nan_inf = 0u64;
    let mut scanned_tensors = 0usize;

    for item in partials {
        let st = item?;
        scanned_tensors += 1;
        total_count += st.count;
        total_sum += st.sum;
        total_sum_sq += st.sum_sq;
        total_near_zero += st.near_zero;
        total_nan_inf += st.nan_inf;
        if st.min < global_min {
            global_min = st.min;
        }
        if st.max > global_max {
            global_max = st.max;
        }
    }

    let mean = if total_count > 0 {
        total_sum / total_count as f64
    } else {
        0.0
    };
    let variance = if total_count > 0 {
        ((total_sum_sq / total_count as f64) - (mean * mean)).max(0.0)
    } else {
        0.0
    };
    let std_dev = variance.sqrt();
    let threshold = 3.0 * std_dev;

    // Pass 2: Streaming outlier count without holding all tensors in RAM.
    on_progress(InspectStageProgress {
        step_index: 3,
        label: format!("Streaming Weight Scan ({worker_threads} safe threads)"),
        completed: false,
        detail: "Pass 2/2: Checking >3σ outlier distribution...".into(),
        progress_pct: 82.0,
    });

    let burst_threads = crate::hardware::global_monitor().adaptive_worker_threads(true);
    let pass2_pool = if burst_threads > worker_threads {
        rayon::ThreadPoolBuilder::new()
            .num_threads(burst_threads)
            .build()
            .ok()
    } else {
        None
    };

    let active_pool = pass2_pool.as_ref().unwrap_or(&pool);

    let outlier_results: Vec<Result<u64>> = active_pool.install(|| {
        tensor_names
            .par_iter()
            .with_max_len(1)
            .map_init(
                || File::open(path).map(BufReader::new),
                |reader_res, name| {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(AppError::Cancelled("Model scan aborted".into()));
                    }
                    let elems = content
                        .tensor_infos
                        .get(name)
                        .map(|i| i.shape.dims().iter().product::<usize>() as u64)
                        .unwrap_or(0);
                    let est_mb = ((elems * 4) / (1024 * 1024)).max(1);
                    let _giant_guard = if est_mb >= 128 {
                        Some(giant_tensor_lock.lock().unwrap_or_else(|e| e.into_inner()))
                    } else {
                        None
                    };
                    crate::hardware::global_monitor().wait_for_headroom(cancel, est_mb)?;

                    let reader = reader_res
                        .as_mut()
                        .map_err(|e| AppError::Model(e.to_string()))?;
                    let qtensor = content
                        .tensor(reader, name, &Device::Cpu)
                        .map_err(|e| AppError::Model(format!("Tensor '{name}' read error: {e}")))?;
                    let vals = qtensor
                        .dequantize(&Device::Cpu)
                        .and_then(|t| t.flatten_all())
                        .and_then(|t| t.to_vec1::<f32>())
                        .map_err(|e| AppError::Model(format!("Dequantize '{name}' error: {e}")))?;

                    let count = vals
                        .iter()
                        .filter(|&&v| v.is_finite() && (v as f64 - mean).abs() > threshold)
                        .count() as u64;
                    Ok(count)
                },
            )
            .collect()
    });

    let mut outliers = 0u64;
    for r in outlier_results {
        outliers += r?;
    }

    Ok(WeightDistributionStats {
        scanned_tensors,
        scanned_weights: total_count,
        min_weight: if global_min.is_finite() {
            global_min
        } else {
            0.0
        },
        max_weight: if global_max.is_finite() {
            global_max
        } else {
            0.0
        },
        mean_weight: mean,
        std_dev,
        sparsity_rate_pct: if total_count > 0 {
            (total_near_zero as f64 / total_count as f64) * 100.0
        } else {
            0.0
        },
        outlier_rate_pct: if total_count > 0 {
            (outliers as f64 / total_count as f64) * 100.0
        } else {
            0.0
        },

        nan_inf_count: total_nan_inf,
        threads_used: burst_threads.max(worker_threads),
        elapsed_ms: scan_start.elapsed().as_millis(),
    })
}

fn compute_topology(profile: &LoadedModelProfile) -> NeuralTopologyStats {
    let mut attn = 0u64;
    let mut mlp = 0u64;
    let mut emb = 0u64;
    let mut norm = 0u64;
    let mut max_block_idx: Option<usize> = None;

    for t in &profile.tensors {
        let count = t.shape.iter().product::<usize>() as u64;
        let lower = t.name.to_lowercase();

        if let Some(pos) = lower.find("blk.").or_else(|| lower.find("layers.")) {
            let rest = &lower[pos..];
            if let Some(num) = rest.split('.').nth(1).and_then(|s| s.parse::<usize>().ok()) {
                max_block_idx = Some(max_block_idx.map_or(num, |m| m.max(num)));
            }
        }

        if lower.contains("norm") {
            norm += count;
        } else if lower.contains("attn")
            || lower.contains("_proj")
                && (lower.contains("q_")
                    || lower.contains("k_")
                    || lower.contains("v_")
                    || lower.contains("o_"))
        {
            attn += count;
        } else if lower.contains("ffn")
            || lower.contains("mlp")
            || lower.contains("gate")
            || lower.contains("up_proj")
            || lower.contains("down_proj")
        {
            mlp += count;
        } else if lower.contains("embd")
            || lower.contains("embed")
            || lower == "output.weight"
            || lower == "lm_head.weight"
        {
            emb += count;
        }
    }

    let total = profile.estimated_params.max(1) as f32;
    let bpw = (profile.file_size_bytes as f64 * 8.0) / (profile.estimated_params.max(1) as f64);

    NeuralTopologyStats {
        attention_params: attn,
        attention_ratio_pct: (attn as f32 / total) * 100.0,
        mlp_params: mlp,
        mlp_ratio_pct: (mlp as f32 / total) * 100.0,
        embedding_params: emb,
        embedding_ratio_pct: (emb as f32 / total) * 100.0,
        norm_params: norm,
        layer_blocks_detected: max_block_idx.map(|i| i + 1).unwrap_or(0),
        effective_bits_per_weight: bpw,
    }
}

fn inspect_gguf_header(
    path: &Path,
    file_size_bytes: u64,
) -> Result<(LoadedModelProfile, gguf_file::Content)> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let content = gguf_file::Content::read(&mut reader)
        .map_err(|e| AppError::Model(format!("Invalid GGUF header: {e}")))?;

    let arch = content
        .metadata
        .get("general.architecture")
        .and_then(|v| v.to_string().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "unknown".into());

    let model_name = content
        .metadata
        .get("general.name")
        .and_then(|v| v.to_string().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });

    let ctx_key = format!("{arch}.context_length");
    let context_length = content.metadata.get(&ctx_key).and_then(|v| v.to_u64().ok());

    let mut estimated_params = 0u64;
    let mut tensors = Vec::with_capacity(content.tensor_infos.len());

    for (name, info) in &content.tensor_infos {
        let dims = info.shape.dims().to_vec();
        let elems: usize = dims.iter().product();
        estimated_params += elems as u64;
        tensors.push(TensorDescriptor {
            name: name.clone(),
            shape: dims,
            dtype: format!("{:?}", info.ggml_dtype),
            byte_offset: info.offset,
        });
    }

    let profile = LoadedModelProfile {
        path: path.to_path_buf(),
        format: ModelFormat::Gguf,
        architecture: arch,
        model_name,
        context_length,
        tensor_count: tensors.len(),
        estimated_params,
        file_size_bytes,
        tensors,
    };

    Ok((profile, content))
}

fn inspect_safetensors(path: &Path, file_size_bytes: u64) -> Result<LoadedModelProfile> {
    let mut file = File::open(path)?;
    let mut len_buf = [0u8; 8];
    file.read_exact(&mut len_buf)?;
    let header_len = u64::from_le_bytes(len_buf) as usize;
    if header_len > 64 * 1024 * 1024 {
        return Err(AppError::Security(
            "Safetensors header exceeds 64 MiB limit".into(),
        ));
    }
    let mut header_bytes = vec![0u8; header_len];
    file.read_exact(&mut header_bytes)?;
    let header_json: serde_json::Value = serde_json::from_slice(&header_bytes)
        .map_err(|e| AppError::Model(format!("Invalid Safetensors JSON header: {e}")))?;

    let mut tensors = Vec::new();
    let mut estimated_params = 0u64;
    if let Some(obj) = header_json.as_object() {
        for (name, val) in obj {
            if name == "__metadata__" {
                continue;
            }
            let dtype = val["dtype"].as_str().unwrap_or("unknown").to_string();
            let shape: Vec<usize> = val["shape"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|n| n.as_u64().map(|v| v as usize))
                        .collect()
                })
                .unwrap_or_default();
            let offset = val["data_offsets"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                + 8
                + header_len as u64;
            estimated_params += shape.iter().product::<usize>() as u64;
            tensors.push(TensorDescriptor {
                name: name.clone(),
                shape,
                dtype,
                byte_offset: offset,
            });
        }
    }

    Ok(LoadedModelProfile {
        path: path.to_path_buf(),
        format: ModelFormat::Safetensors,
        architecture: "safetensors".into(),
        model_name: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        context_length: None,
        tensor_count: tensors.len(),
        estimated_params,
        file_size_bytes,
        tensors,
    })
}

fn inspect_onnx(path: &Path, file_size_bytes: u64) -> Result<LoadedModelProfile> {
    if file_size_bytes < 16 {
        return Err(AppError::Model("ONNX file is too small to be valid".into()));
    }
    Ok(LoadedModelProfile {
        path: path.to_path_buf(),
        format: ModelFormat::Onnx,
        architecture: "onnx-graph".into(),
        model_name: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        context_length: None,
        tensor_count: 0,
        estimated_params: 0,
        file_size_bytes,
        tensors: Vec::new(),
    })
}

pub fn inspect_companion_files(
    path: &Path,
    format: ModelFormat,
) -> core_types::ModelCompanionStatus {
    let mut status = core_types::ModelCompanionStatus::default();
    let Some(parent) = path.parent() else {
        return status;
    };

    let config_path = parent.join("config.json");
    let tokenizer_path = parent.join("tokenizer.json");
    let tokenizer_cfg_path = parent.join("tokenizer_config.json");
    let genai_cfg_path = parent.join("genai_config.json");
    let shard_index_path = parent.join("model.safetensors.index.json");

    status.has_config_json = config_path.is_file();
    status.has_tokenizer_json = tokenizer_path.is_file();
    status.has_tokenizer_config_json = tokenizer_cfg_path.is_file();
    status.has_genai_config_json = genai_cfg_path.is_file();
    status.sharded_index_present = shard_index_path.is_file();

    if status.has_config_json {
        if let Ok(meta) = std::fs::metadata(&config_path) {
            if meta.len() <= 2 * 1024 * 1024 {
                if let Ok(raw) = std::fs::read_to_string(&config_path) {
                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                        let arch = json
                            .get("architectures")
                            .and_then(|v| v.as_array())
                            .and_then(|arr| arr.first())
                            .and_then(|v| v.as_str())
                            .or_else(|| json.get("model_type").and_then(|v| v.as_str()));
                        if let Some(a) = arch {
                            status.detected_config_arch = Some(a.to_string());
                        }
                    }
                }
            }
        }
    }

    match format {
        ModelFormat::Gguf => {}
        ModelFormat::Safetensors => {
            if !status.has_config_json {
                status
                    .missing_requirements
                    .push("config.json not found in model folder".to_string());
            }
            if !status.has_tokenizer_json && !status.has_tokenizer_config_json {
                status
                    .missing_requirements
                    .push("tokenizer.json not found in model folder".to_string());
            }
        }
        ModelFormat::Onnx => {
            if !status.has_genai_config_json {
                status
                    .missing_requirements
                    .push("genai_config.json not found (standalone tensor ONNX)".to_string());
            }
            if !status.has_tokenizer_json {
                status
                    .missing_requirements
                    .push("tokenizer.json not found in model folder".to_string());
            }
        }
    }

    status
}
