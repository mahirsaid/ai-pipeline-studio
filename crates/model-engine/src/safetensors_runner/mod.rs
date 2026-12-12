
use crate::runtime_mgr::{ChatMessage, RuntimeInferenceOutput};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::generation::LogitsProcessor;
use candle_transformers::models::llama::{Cache as LlamaCache, Llama, LlamaConfig};
use candle_transformers::models::qwen2::{Config as Qwen2Config, ModelForCausalLM as Qwen2Model};
use core_types::{AppError, ModelInferenceSettings, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use tokenizers::Tokenizer;

fn collect_safetensor_shards(model_path: &Path, parent: &Path) -> Result<Vec<PathBuf>> {
    let index_path = parent.join("model.safetensors.index.json");
    if index_path.is_file() {
        let raw = std::fs::read_to_string(&index_path)?;
        let json: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| AppError::Model(format!("Invalid safetensors index JSON: {e}")))?;
        if let Some(map) = json.get("weight_map").and_then(|v| v.as_object()) {
            let mut shards = BTreeSet::new();
            for val in map.values() {
                if let Some(name) = val.as_str() {
                    let p = parent.join(name);
                    if !p.is_file() {
                        return Err(AppError::Model(format!(
                            "Missing safetensors shard listed in index: {}",
                            p.display()
                        )));
                    }
                    shards.insert(p);
                }
            }
            if !shards.is_empty() {
                return Ok(shards.into_iter().collect());
            }
        }
    }

    if !model_path.is_file() {
        return Err(AppError::Model(format!(
            "Safetensors file not found: {}",
            model_path.display()
        )));
    }
    Ok(vec![model_path.to_path_buf()])
}

fn format_chat_prompt(messages: &[ChatMessage], tokenizer: &Tokenizer) -> (String, Vec<u32>) {
    let mut stop_ids = Vec::new();
    for tok in ["</s>", "<|endoftext|>", "<|im_end|>", "<|eot_id|>"] {
        if let Some(id) = tokenizer.token_to_id(tok) {
            if !stop_ids.contains(&id) {
                stop_ids.push(id);
            }
        }
    }

    // ChatML (Qwen2 / Yi / Hermes)
    if tokenizer.token_to_id("<|im_start|>").is_some()
        && tokenizer.token_to_id("<|im_end|>").is_some()
    {
        let mut out = String::new();
        for m in messages {
            out.push_str("<|im_start|>");
            out.push_str(&m.role);
            out.push('\n');
            out.push_str(&m.content);
            out.push_str("<|im_end|>\n");
        }
        out.push_str("<|im_start|>assistant\n");
        return (out, stop_ids);
    }

    // Llama 3 instruct template
    if tokenizer.token_to_id("<|start_header_id|>").is_some()
        && tokenizer.token_to_id("<|eot_id|>").is_some()
    {
        let mut out = String::from("<|begin_of_text|>");
        for m in messages {
            out.push_str("<|start_header_id|>");
            out.push_str(&m.role);
            out.push_str("<|end_header_id|>\n\n");
            out.push_str(&m.content);
            out.push_str("<|eot_id|>");
        }
        out.push_str("<|start_header_id|>assistant<|end_header_id|>\n\n");
        return (out, stop_ids);
    }

    // Generic fallback prompt
    let mut out = String::new();
    for m in messages {
        let label = match m.role.as_str() {
            "system" => "System",
            "assistant" => "Assistant",
            _ => "User",
        };
        out.push_str(label);
        out.push_str(": ");
        out.push_str(m.content.trim());
        out.push('\n');
    }
    out.push_str("Assistant: ");
    (out, stop_ids)
}

fn apply_repeat_penalty(logits: &Tensor, penalty: f32, recent_tokens: &[u32]) -> Result<Tensor> {
    if (penalty - 1.0).abs() < 1e-4 || recent_tokens.is_empty() {
        return Ok(logits.clone());
    }
    let mut vec = logits
        .to_vec1::<f32>()
        .map_err(|e| AppError::Model(format!("Logits read error: {e}")))?;
    let window = &recent_tokens[recent_tokens.len().saturating_sub(64)..];
    for &tok in window {
        if let Some(val) = vec.get_mut(tok as usize) {
            if *val > 0.0 {
                *val /= penalty;
            } else {
                *val *= penalty;
            }
        }
    }
    let len = vec.len();
    Tensor::from_vec(vec, len, logits.device())
        .map_err(|e| AppError::Model(format!("Logits tensor error: {e}")))
}

fn build_sampler(settings: &ModelInferenceSettings) -> LogitsProcessor {
    let temp = if settings.temperature <= 0.01 {
        None
    } else {
        Some(settings.temperature as f64)
    };
    let top_p = if settings.top_p > 0.0 && settings.top_p < 1.0 {
        Some(settings.top_p as f64)
    } else {
        None
    };
    LogitsProcessor::new(299_792_458, temp, top_p)
}

pub fn run_safetensors_chat(
    model_path: &Path,
    messages: &[ChatMessage],
    settings: &ModelInferenceSettings,
    max_tokens_override: Option<u32>,
) -> Result<RuntimeInferenceOutput> {
    let started = std::time::Instant::now();
    let parent = model_path
        .parent()
        .ok_or_else(|| AppError::Model("Invalid safetensors path (no parent folder)".into()))?;

    let config_path = parent.join("config.json");
    let tokenizer_path = parent.join("tokenizer.json");
    if !config_path.is_file() {
        return Err(AppError::Model(format!(
            "Missing config.json in {}",
            parent.display()
        )));
    }
    if !tokenizer_path.is_file() {
        return Err(AppError::Model(format!(
            "Missing tokenizer.json in {}",
            parent.display()
        )));
    }

    let shards = collect_safetensor_shards(model_path, parent)?;
    let config_raw = std::fs::read_to_string(&config_path)?;
    let config_json: serde_json::Value = serde_json::from_str(&config_raw)
        .map_err(|e| AppError::Model(format!("Invalid config.json: {e}")))?;

    let model_type = config_json
        .get("model_type")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_lowercase();

    let tokenizer = Tokenizer::from_file(&tokenizer_path)
        .map_err(|e| AppError::Model(format!("Failed loading tokenizer.json: {e}")))?;

    let (prompt, mut stop_ids) = format_chat_prompt(messages, &tokenizer);
    if let Some(eos) = config_json.get("eos_token_id") {
        if let Some(id) = eos.as_u64() {
            if !stop_ids.contains(&(id as u32)) {
                stop_ids.push(id as u32);
            }
        } else if let Some(arr) = eos.as_array() {
            for item in arr {
                if let Some(id) = item.as_u64() {
                    if !stop_ids.contains(&(id as u32)) {
                        stop_ids.push(id as u32);
                    }
                }
            }
        }
    }

    let encoding = tokenizer
        .encode(prompt, true)
        .map_err(|e| AppError::Model(format!("Tokenization error: {e}")))?;
    let prompt_tokens = encoding.get_ids().to_vec();
    if prompt_tokens.is_empty() {
        return Err(AppError::Model("Prompt produced zero tokens".into()));
    }

    let max_new = max_tokens_override.unwrap_or(settings.max_tokens).clamp(1, 2048) as usize;
    let device = Device::Cpu;
    let dtype = DType::F32;

    // SAFETY: Each shard path was verified to exist as a regular file above, and the
    // VarBuilder lifetime stays strictly scoped to this synchronous inference call.
    let vb = unsafe {
        VarBuilder::from_mmaped_safetensors(&shards, dtype, &device)
            .map_err(|e| AppError::Model(format!("Safetensors mmap load error: {e}")))?
    };

    let mut sampler = build_sampler(settings);
    let mut all_tokens = prompt_tokens.clone();
    let mut generated = Vec::with_capacity(max_new);

    match model_type.as_str() {
        "llama" | "mistral" => {
            let llama_cfg: LlamaConfig = serde_json::from_str(&config_raw)
                .map_err(|e| AppError::Model(format!("Invalid Llama config.json: {e}")))?;
            let cfg = llama_cfg.into_config(false);
            let mut cache = LlamaCache::new(true, dtype, &cfg, &device)
                .map_err(|e| AppError::Model(format!("Llama KV cache error: {e}")))?;
            let model = Llama::load(vb, &cfg)
                .map_err(|e| AppError::Model(format!("Llama weights load error: {e}")))?;

            let mut pos = 0usize;
            for step in 0..max_new {
                let slice: &[u32] = if step == 0 {
                    &prompt_tokens
                } else {
                    &all_tokens[all_tokens.len() - 1..]
                };
                let input = Tensor::new(slice, &device)
                    .and_then(|t| t.unsqueeze(0))
                    .map_err(|e| AppError::Model(format!("Input tensor error: {e}")))?;
                let logits = model
                    .forward(&input, pos, &mut cache)
                    .map_err(|e| AppError::Model(format!("Llama forward error: {e}")))?;
                let logits = logits
                    .squeeze(0)
                    .map_err(|e| AppError::Model(format!("Logits squeeze error: {e}")))?;
                let logits = apply_repeat_penalty(&logits, settings.repeat_penalty, &all_tokens)?;
                let next_tok = sampler
                    .sample(&logits)
                    .map_err(|e| AppError::Model(format!("Sampling error: {e}")))?;

                pos += slice.len();
                all_tokens.push(next_tok);
                if stop_ids.contains(&next_tok) {
                    break;
                }
                generated.push(next_tok);
            }
        }
        "qwen2" => {
            let qwen_cfg: Qwen2Config = serde_json::from_str(&config_raw)
                .map_err(|e| AppError::Model(format!("Invalid Qwen2 config.json: {e}")))?;
            let mut model = Qwen2Model::new(&qwen_cfg, vb)
                .map_err(|e| AppError::Model(format!("Qwen2 weights load error: {e}")))?;

            let mut pos = 0usize;
            for step in 0..max_new {
                let slice: &[u32] = if step == 0 {
                    &prompt_tokens
                } else {
                    &all_tokens[all_tokens.len() - 1..]
                };
                let input = Tensor::new(slice, &device)
                    .and_then(|t| t.unsqueeze(0))
                    .map_err(|e| AppError::Model(format!("Input tensor error: {e}")))?;
                let logits = model
                    .forward(&input, pos)
                    .map_err(|e| AppError::Model(format!("Qwen2 forward error: {e}")))?;
                let logits = logits
                    .squeeze(0)
                    .map_err(|e| AppError::Model(format!("Logits squeeze error: {e}")))?;
                let last_idx = logits
                    .dim(0)
                    .map_err(|e| AppError::Model(format!("Logits dim error: {e}")))?
                    .saturating_sub(1);
                let logits = logits
                    .get(last_idx)
                    .map_err(|e| AppError::Model(format!("Logits slice error: {e}")))?;
                let logits = apply_repeat_penalty(&logits, settings.repeat_penalty, &all_tokens)?;
                let next_tok = sampler
                    .sample(&logits)
                    .map_err(|e| AppError::Model(format!("Sampling error: {e}")))?;

                pos += slice.len();
                all_tokens.push(next_tok);
                if stop_ids.contains(&next_tok) {
                    break;
                }
                generated.push(next_tok);
            }
        }
        other => {
            return Err(AppError::Model(format!(
                "Safetensors architecture '{other}' is not yet wired in Candle runner (currently supported: llama, mistral, qwen2)."
            )));
        }
    }

    let output_text = tokenizer
        .decode(&generated, true)
        .map_err(|e| AppError::Model(format!("Tokenizer decode error: {e}")))?;

    Ok(RuntimeInferenceOutput {
        backend_used: format!("Candle CPU ({model_type} · {} shard(s))", shards.len()),
        gpu_layers: 0,
        threads_used: 1,
        executable: "in-process candle-transformers".to_string(),
        output_text: output_text.trim().to_string(),
        elapsed_ms: started.elapsed().as_millis(),
        selected_device: Some("CPU (F32 mmap)".to_string()),
        offload_summary: Some(format!("{} tokens generated", generated.len())),
        diagnostic: None,
    })
}