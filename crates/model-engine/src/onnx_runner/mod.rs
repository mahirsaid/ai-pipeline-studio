use crate::runtime_mgr::{ChatMessage, RuntimeInferenceOutput};
use core_types::{AppError, ModelInferenceSettings, Result};
use ort::session::{Session, SessionInputValue, SessionInputs};
use ort::value::Tensor;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tokenizers::Tokenizer;

static ORT_INIT: OnceLock<std::result::Result<(ort::environment::Environment, PathBuf), String>> =
    OnceLock::new();

fn find_onnxruntime_dll_in_dir(dir: &Path, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !dir.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.eq_ignore_ascii_case("onnxruntime.dll") {
                    return Some(p);
                }
            }
        } else if p.is_dir() {
            subdirs.push(p);
        }
    }
    for sub in subdirs {
        if let Some(found) = find_onnxruntime_dll_in_dir(&sub, depth - 1) {
            return Some(found);
        }
    }
    None
}

fn ensure_ort_initialized(
    model_path: &Path,
    data_dir: &Path,
) -> Result<(&'static ort::environment::Environment, &'static PathBuf)> {
    let res = ORT_INIT.get_or_init(|| {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(env_path) = std::env::var("ORT_DYLIB_PATH") {
            let p = PathBuf::from(env_path);
            if p.is_file() {
                candidates.push(p);
            }
        }
        if let Some(parent) = model_path.parent() {
            if let Some(found) = find_onnxruntime_dll_in_dir(parent, 2) {
                candidates.push(found);
            }
        }
        let runtimes_dir = data_dir.join("runtimes");
        if let Some(found) = find_onnxruntime_dll_in_dir(&runtimes_dir, 6) {
            candidates.push(found);
        }
        if let Some(found) = find_onnxruntime_dll_in_dir(data_dir, 4) {
            candidates.push(found);
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                if let Some(found) = find_onnxruntime_dll_in_dir(exe_dir, 2) {
                    candidates.push(found);
                }
            }
        }

        let dll_path = candidates.into_iter().find(|p| p.is_file()).ok_or_else(|| {
            "onnxruntime.dll not found. Install OnnxRuntime in Settings -> Runtimes (or set ORT_DYLIB_PATH)."
                .to_string()
        })?;

        let builder = ort::init_from(&dll_path)
            .map_err(|e| format!("Failed loading {}: {e}", dll_path.display()))?;
        let env = builder
            .with_name("ai-pipeline-studio")
            .build()
            .map_err(|e| format!("Failed building ONNX Runtime environment: {e}"))?;
        Ok((env, dll_path))
    });

    match res {
        Ok((env, p)) => Ok((env, p)),
        Err(msg) => Err(AppError::Model(msg.clone())),
    }
}

fn format_onnx_prompt(messages: &[ChatMessage], tokenizer: &Tokenizer) -> (String, Vec<u32>) {
    let mut stop_ids = Vec::new();
    for tok in ["</s>", "<|endoftext|>", "<|im_end|>", "<|eot_id|>", "<|end|>"] {
        if let Some(id) = tokenizer.token_to_id(tok) {
            if !stop_ids.contains(&id) {
                stop_ids.push(id);
            }
        }
    }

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

fn sample_next_token(logits: &[f32], penalty: f32, recent: &[u32], temp: f32) -> u32 {
    if logits.is_empty() {
        return 0;
    }
    let mut adjusted = logits.to_vec();
    if (penalty - 1.0).abs() > 1e-4 {
        let window = &recent[recent.len().saturating_sub(64)..];
        for &tok in window {
            if let Some(v) = adjusted.get_mut(tok as usize) {
                if *v > 0.0 {
                    *v /= penalty;
                } else {
                    *v *= penalty;
                }
            }
        }
    }

    // Argmax for deterministic/greedy or low-temp sampling
    let _ = temp;
    let mut best_idx = 0usize;
    let mut best_val = f32::NEG_INFINITY;
    for (i, &v) in adjusted.iter().enumerate() {
        if v.is_finite() && v > best_val {
            best_val = v;
            best_idx = i;
        }
    }
    best_idx as u32
}

fn describe_io(session: &Session) -> String {
    let inputs: Vec<String> = session
        .inputs()
        .iter()
        .map(|i| format!("  - {} ({:?})", i.name(), i.dtype()))
        .collect();
    let outputs: Vec<String> = session
        .outputs()
        .iter()
        .map(|o| format!("  - {} ({:?})", o.name(), o.dtype()))
        .collect();
    format!(
        "ONNX Graph Schema:\nInputs:\n{}\nOutputs:\n{}",
        if inputs.is_empty() {
            "  (none)".to_string()
        } else {
            inputs.join("\n")
        },
        if outputs.is_empty() {
            "  (none)".to_string()
        } else {
            outputs.join("\n")
        }
    )
}

fn run_onnx_text_lm(
    session: &mut Session,
    tokenizer: &Tokenizer,
    messages: &[ChatMessage],
    settings: &ModelInferenceSettings,
    max_tokens_override: Option<u32>,
    dll_path: &Path,
    started: std::time::Instant,
) -> Result<RuntimeInferenceOutput> {
    let input_names: Vec<String> = session
        .inputs()
        .iter()
        .map(|i| i.name().to_string())
        .collect();

    // Only pure sequence-only LMs without required past_key_values tensors can run without KV-shape metadata
    let past_inputs: Vec<String> = input_names
        .iter()
        .filter(|n| n.starts_with("past_key_values"))
        .cloned()
        .collect();
    if !past_inputs.is_empty() {
        return Err(AppError::Model(format!(
            "This ONNX LM expects {} KV-cache input tensors (e.g. {}). Use the ONNX Tensor window or export a merged/stateless ONNX LM.",
            past_inputs.len(),
            past_inputs[0]
        )));
    }

    let (prompt, stop_ids) = format_onnx_prompt(messages, tokenizer);
    let enc = tokenizer
        .encode(prompt, true)
        .map_err(|e| AppError::Model(format!("ONNX tokenization error: {e}")))?;
    let mut all_tokens: Vec<u32> = enc.get_ids().to_vec();
    if all_tokens.is_empty() {
        return Err(AppError::Model("Prompt produced zero tokens".into()));
    }

    let max_new = max_tokens_override.unwrap_or(settings.max_tokens).clamp(1, 512) as usize;
    let mut generated = Vec::with_capacity(max_new);

    let needs_mask = input_names.iter().any(|n| n == "attention_mask");
    let needs_pos = input_names.iter().any(|n| n == "position_ids");

    for _ in 0..max_new {
        let seq_len = all_tokens.len();
        let ids_i64: Vec<i64> = all_tokens.iter().map(|&t| t as i64).collect();
        let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> = Vec::new();

        let ids_tensor = Tensor::from_array(([1usize, seq_len], ids_i64))
            .map_err(|e| AppError::Model(format!("ONNX input_ids tensor error: {e}")))?;
        feed.push((Cow::Borrowed("input_ids"), ids_tensor.into()));

        if needs_mask {
            let mask_tensor = Tensor::from_array(([1usize, seq_len], vec![1i64; seq_len]))
                .map_err(|e| AppError::Model(format!("ONNX attention_mask tensor error: {e}")))?;
            feed.push((Cow::Borrowed("attention_mask"), mask_tensor.into()));
        }
        if needs_pos {
            let pos: Vec<i64> = (0..seq_len as i64).collect();
            let pos_tensor = Tensor::from_array(([1usize, seq_len], pos))
                .map_err(|e| AppError::Model(format!("ONNX position_ids tensor error: {e}")))?;
            feed.push((Cow::Borrowed("position_ids"), pos_tensor.into()));
        }

        let outputs = session
            .run(SessionInputs::from(feed))
            .map_err(|e| AppError::Model(format!("ONNX execution error: {e}")))?;

        let (shape, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| AppError::Model(format!("ONNX logits output is not f32 tensor: {e}")))?;

        let last_logits: &[f32] = if shape.len() == 3 {
            let s = shape[1].max(1) as usize;
            let vocab = shape[2].max(1) as usize;
            let start = (s - 1) * vocab;
            data.get(start..start + vocab).unwrap_or(data)
        } else if shape.len() == 2 {
            let vocab = shape[1].max(1) as usize;
            let start = data.len().saturating_sub(vocab);
            data.get(start..).unwrap_or(data)
        } else {
            data
        };

        let next_tok = sample_next_token(
            last_logits,
            settings.repeat_penalty,
            &all_tokens,
            settings.temperature,
        );
        all_tokens.push(next_tok);
        if stop_ids.contains(&next_tok) {
            break;
        }
        generated.push(next_tok);
    }

    let output_text = tokenizer
        .decode(&generated, true)
        .map_err(|e| AppError::Model(format!("Tokenizer decode error: {e}")))?;

    Ok(RuntimeInferenceOutput {
        backend_used: "OnnxRuntime CPU (load-dynamic)".to_string(),
        gpu_layers: 0,
        threads_used: 1,
        executable: dll_path.to_string_lossy().into_owned(),
        output_text: output_text.trim().to_string(),
        elapsed_ms: started.elapsed().as_millis(),
        selected_device: Some("CPU".to_string()),
        offload_summary: Some(format!("{} tokens generated", generated.len())),
        diagnostic: None,
    })
}

fn flatten_json_numbers(val: &serde_json::Value, out: &mut Vec<f64>) -> bool {
    match val {
        serde_json::Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                out.push(f);
                true
            } else {
                false
            }
        }
        serde_json::Value::Array(arr) => arr.iter().all(|v| flatten_json_numbers(v, out)),
        _ => false,
    }
}

fn infer_json_shape(val: &serde_json::Value, dims: &mut Vec<usize>) {
    if let serde_json::Value::Array(arr) = val {
        dims.push(arr.len());
        if let Some(first) = arr.first() {
            infer_json_shape(first, dims);
        }
    }
}

fn run_onnx_tensor_json(
    session: &mut Session,
    raw_input: &str,
    dll_path: &Path,
    started: std::time::Instant,
) -> Result<RuntimeInferenceOutput> {
    let schema = describe_io(session);
    let parsed: serde_json::Value = match serde_json::from_str(raw_input.trim()) {
        Ok(v) => v,
        Err(_) => {
            return Ok(RuntimeInferenceOutput {
                backend_used: "OnnxRuntime Schema Inspector".to_string(),
                gpu_layers: 0,
                threads_used: 1,
                executable: dll_path.to_string_lossy().into_owned(),
                output_text: format!(
                    "{schema}\n\nSend a JSON object keyed by input tensor name, e.g.:\n{{\n  \"{}\": [[0.1, 0.2]]\n}}",
                    session
                        .inputs()
                        .first()
                        .map(|i| i.name())
                        .unwrap_or("input")
                ),
                elapsed_ms: started.elapsed().as_millis(),
                selected_device: Some("CPU".to_string()),
                offload_summary: None,
                diagnostic: None,
            });
        }
    };

    let obj = parsed
        .get("inputs")
        .and_then(|v| v.as_object())
        .or_else(|| parsed.as_object());

    let Some(map) = obj else {
        return Ok(RuntimeInferenceOutput {
            backend_used: "OnnxRuntime Schema Inspector".to_string(),
            gpu_layers: 0,
            threads_used: 1,
            executable: dll_path.to_string_lossy().into_owned(),
            output_text: schema,
            elapsed_ms: started.elapsed().as_millis(),
            selected_device: Some("CPU".to_string()),
            offload_summary: None,
            diagnostic: None,
        });
    };

    let mut matched_any = false;
    let mut input_specs: Vec<(String, String, Vec<usize>, Vec<f64>)> = Vec::new();
    for outlet in session.inputs() {
        let name = outlet.name().to_string();
        if let Some(val) = map.get(&name) {
            matched_any = true;
            let mut dims = Vec::new();
            infer_json_shape(val, &mut dims);
            let mut flat = Vec::new();
            if !flatten_json_numbers(val, &mut flat) || flat.is_empty() {
                return Err(AppError::Model(format!(
                    "Input '{name}' must contain a non-empty numeric array."
                )));
            }
            if dims.is_empty() {
                dims.push(flat.len());
            }
            input_specs.push((name, format!("{:?}", outlet.dtype()), dims, flat));
        }
    }

    if !matched_any {
        return Ok(RuntimeInferenceOutput {
            backend_used: "OnnxRuntime Schema Inspector".to_string(),
            gpu_layers: 0,
            threads_used: 1,
            executable: dll_path.to_string_lossy().into_owned(),
            output_text: format!(
                "{schema}\n\nNo input keys matched the model's declared inputs. Provide JSON keyed by the input names above."
            ),
            elapsed_ms: started.elapsed().as_millis(),
            selected_device: Some("CPU".to_string()),
            offload_summary: None,
            diagnostic: None,
        });
    }

    let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> = Vec::new();
    for (name, dtype_str, dims, flat) in &input_specs {
        if dtype_str.contains("Int64") {
            let data: Vec<i64> = flat.iter().map(|&v| v as i64).collect();
            let t = Tensor::from_array((dims.clone(), data))
                .map_err(|e| AppError::Model(format!("Tensor '{name}' error: {e}")))?;
            feed.push((Cow::Owned(name.clone()), t.into()));
        } else if dtype_str.contains("Int32") {
            let data: Vec<i32> = flat.iter().map(|&v| v as i32).collect();
            let t = Tensor::from_array((dims.clone(), data))
                .map_err(|e| AppError::Model(format!("Tensor '{name}' error: {e}")))?;
            feed.push((Cow::Owned(name.clone()), t.into()));
        } else {
            let data: Vec<f32> = flat.iter().map(|&v| v as f32).collect();
            let t = Tensor::from_array((dims.clone(), data))
                .map_err(|e| AppError::Model(format!("Tensor '{name}' error: {e}")))?;
            feed.push((Cow::Owned(name.clone()), t.into()));
        }
    }

    let output_names: Vec<String> = session
        .outputs()
        .iter()
        .map(|o| o.name().to_string())
        .collect();
    let outputs = session
        .run(SessionInputs::from(feed))
        .map_err(|e| AppError::Model(format!("ONNX execution error: {e}")))?;

    let mut lines = Vec::new();
    for (idx, name) in output_names.iter().enumerate() {
        if let Ok((shape, vals)) = outputs[idx].try_extract_tensor::<f32>() {
            let preview: Vec<String> = vals.iter().take(16).map(|v| format!("{v:.5}")).collect();
            lines.push(format!(
                "{name} (f32, shape {:?}): [{}]{}",
                shape.as_ref(),
                preview.join(", "),
                if vals.len() > 16 { " ..." } else { "" }
            ));
        } else if let Ok((shape, vals)) = outputs[idx].try_extract_tensor::<i64>() {
            let preview: Vec<String> = vals.iter().take(16).map(|v| v.to_string()).collect();
            lines.push(format!(
                "{name} (i64, shape {:?}): [{}]{}",
                shape.as_ref(),
                preview.join(", "),
                if vals.len() > 16 { " ..." } else { "" }
            ));
        } else {
            lines.push(format!("{name}: executed (non-f32/i64 output tensor)"));
        }
    }

    Ok(RuntimeInferenceOutput {
        backend_used: "OnnxRuntime CPU (load-dynamic)".to_string(),
        gpu_layers: 0,
        threads_used: 1,
        executable: dll_path.to_string_lossy().into_owned(),
        output_text: lines.join("\n"),
        elapsed_ms: started.elapsed().as_millis(),
        selected_device: Some("CPU".to_string()),
        offload_summary: Some(format!("{} output tensor(s)", output_names.len())),
        diagnostic: None,
    })
}

pub fn run_onnx_unified(
    model_path: &Path,
    data_dir: &Path,
    messages: &[ChatMessage],
    settings: &ModelInferenceSettings,
    max_tokens_override: Option<u32>,
) -> Result<RuntimeInferenceOutput> {
    let started = std::time::Instant::now();
    if !model_path.is_file() {
        return Err(AppError::Model(format!(
            "ONNX file not found: {}",
            model_path.display()
        )));
    }

let (env, dll_path) = ensure_ort_initialized(model_path, data_dir)?;
    let mut session = Session::builder(env)
        .map_err(|e| AppError::Model(format!("ONNX session builder error: {e}")))?
        .commit_from_file(model_path)
        .map_err(|e| AppError::Model(format!("Failed loading ONNX model: {e}")))?;

    let has_input_ids = session.inputs().iter().any(|i| i.name() == "input_ids");
    let tokenizer_path = model_path.parent().map(|p| p.join("tokenizer.json"));
    let _unused: HashMap<String, usize> = HashMap::new();

    if has_input_ids {
        if let Some(tok_path) = tokenizer_path.filter(|p| p.is_file()) {
            let tokenizer = Tokenizer::from_file(&tok_path)
                .map_err(|e| AppError::Model(format!("Failed loading tokenizer.json: {e}")))?;
            return run_onnx_text_lm(
                &mut session,
                &tokenizer,
                messages,
                settings,
                max_tokens_override,
                &dll_path,
                started,
            );
        }
    }

    let last_msg = messages
        .last()
        .map(|m| m.content.as_str())
        .unwrap_or("");
    run_onnx_tensor_json(&mut session, last_msg, &dll_path, started)
}