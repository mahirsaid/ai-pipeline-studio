use crate::commands::runtimes::LlamaServerSessionStatus;
use crate::state::AppState;
use core_types::{
    ChatCapabilityFlags, ChatWindowStyle, ModelCompanionStatus, ModelFormat,
};
use model_engine::loader::{inspect_companion_files, LoadedModelProfile};
use model_engine::runtime_mgr::{ChatMessage, RuntimeInferenceOutput};
use serde::Serialize;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
pub struct ModelSessionDescriptor {
    pub running: bool,
    pub format: ModelFormat,
    pub engine_id: String,
    pub model_name: String,
    pub model_path: String,
    pub default_window: ChatWindowStyle,
    pub compatible_windows: Vec<ChatWindowStyle>,
    pub webui_url: Option<String>,
    pub capabilities: ChatCapabilityFlags,
    pub companions: ModelCompanionStatus,
    pub readiness_note: Option<String>,
    pub session_meta: Option<LlamaServerSessionStatus>,
}

/// Acquires a `tokio::sync::Mutex` strictly inside a synchronous scope so the
/// `MutexGuard` is guaranteed to drop immediately and cannot overlap with
/// other locks or downstream `.await` points.
macro_rules! with_async_state {
    ($mutex:expr, |mut $guard:ident| $body:block) => {{
        let mut $guard = $mutex.lock().await;
        $body
    }};
    ($mutex:expr, |$guard:ident| $body:block) => {{
        let $guard = $mutex.lock().await;
        $body
    }};
}
/// Compile-time exhaustive routing across every supported `ModelFormat`.
macro_rules! dispatch_format {
    (
        $format:expr,
        gguf => $gguf_arm:expr,
        safetensors => $safe_arm:expr,
        onnx => $onnx_arm:expr $(,)?
    ) => {
        match $format {
            ModelFormat::Gguf => $gguf_arm,
            ModelFormat::Safetensors => $safe_arm,
            ModelFormat::Onnx => $onnx_arm,
        }
    };
}

/// Checks internal descriptor invariants in debug/dev builds without panicking
/// in release builds.
macro_rules! assert_descriptor_invariants {
    ($desc:expr) => {{
        debug_assert!(
            !$desc.model_path.trim().is_empty(),
            "ModelSessionDescriptor.model_path must not be empty"
        );
        debug_assert!(
            !$desc.compatible_windows.is_empty(),
            "ModelSessionDescriptor.compatible_windows must not be empty"
        );
        debug_assert!(
            $desc.compatible_windows.contains(&$desc.default_window),
            "ModelSessionDescriptor.default_window must be included in compatible_windows"
        );
        debug_assert!(
            !$desc.running
                || $desc.default_window != ChatWindowStyle::LlamaWebUi
                || $desc.webui_url.is_some(),
            "Running LlamaWebUi session must provide a webui_url"
        );
    }};
}

#[derive(Clone)]
struct LoadedModelMeta {
    model_name: String,
    model_path: String,
    format: ModelFormat,
    companions: ModelCompanionStatus,
}

async fn read_loaded_model_meta(state: &AppState) -> Option<LoadedModelMeta> {
    let basic = with_async_state!(state.loaded_model, |guard| {
        guard
            .as_ref()
            .map(|p| (p.model_name.clone(), p.path.clone(), p.format))
    });
    basic.map(|(model_name, path, format)| LoadedModelMeta {
        model_name,
        model_path: path.to_string_lossy().into_owned(),
        format,
        companions: inspect_companion_files(&path, format),
    })
}

fn build_descriptor(
    meta: LoadedModelMeta,
    llama_running: bool,
    session_meta: Option<LlamaServerSessionStatus>,
) -> ModelSessionDescriptor {
    let desc = dispatch_format!(
        meta.format,
        gguf => {
            let webui_url = session_meta.as_ref().map(|s| s.base_url.clone());
            ModelSessionDescriptor {
                running: llama_running,
                format: ModelFormat::Gguf,
                engine_id: "llama-server".to_string(),
                model_name: meta.model_name,
                model_path: meta.model_path,
                default_window: ChatWindowStyle::LlamaWebUi,
                compatible_windows: vec![
                    ChatWindowStyle::LlamaWebUi,
                    ChatWindowStyle::MirroredChat,
                ],
                webui_url,
                capabilities: ChatCapabilityFlags {
                    supports_streaming: true,
                    supports_file_upload: true,
                    supports_system_prompt: true,
                    supports_sampling_controls: true,
                    ready_to_execute: true,
                },
                companions: meta.companions,
                readiness_note: None,
                session_meta,
            }
        },
safetensors => {
            let missing = meta.companions.missing_requirements.clone();
            let ready = missing.is_empty();
            let readiness_note = if ready {
                None
            } else {
                Some(format!(
                    "Safetensors weight file inspected. Missing in folder for full LLM chat: {}.",
                    missing.join("; ")
                ))
            };
            ModelSessionDescriptor {
                running: ready,
                format: ModelFormat::Safetensors,
                engine_id: "candle-safetensors".to_string(),
                model_name: meta.model_name,
                model_path: meta.model_path,
                default_window: ChatWindowStyle::MirroredChat,
                compatible_windows: vec![ChatWindowStyle::MirroredChat],
                webui_url: None,
                capabilities: ChatCapabilityFlags {
                    supports_streaming: false,
                    supports_file_upload: true,
                    supports_system_prompt: true,
                    supports_sampling_controls: true,
                    ready_to_execute: ready,
                },
                companions: meta.companions,
                readiness_note,
                session_meta: None,
            }
        },
onnx => {
            let has_tok = meta.companions.has_tokenizer_json;
            let is_genai = meta.companions.has_genai_config_json && has_tok;
            let (default_window, compatible_windows, readiness_note) = if is_genai || has_tok {
                (
                    ChatWindowStyle::MirroredChat,
                    vec![ChatWindowStyle::MirroredChat, ChatWindowStyle::OnnxTensor],
                    None,
                )
            } else {
                (
                    ChatWindowStyle::OnnxTensor,
                    vec![ChatWindowStyle::OnnxTensor, ChatWindowStyle::MirroredChat],
                    Some(
                        "Standalone .onnx graph: inspect live I/O schema or run JSON tensor payloads via OnnxRuntime."
                            .to_string(),
                    ),
                )
            };
            ModelSessionDescriptor {
                running: true,
                format: ModelFormat::Onnx,
                engine_id: "onnxruntime".to_string(),
                model_name: meta.model_name,
                model_path: meta.model_path,
                default_window,
                compatible_windows,
                webui_url: None,
                capabilities: ChatCapabilityFlags {
                    supports_streaming: false,
                    supports_file_upload: true,
                    supports_system_prompt: is_genai || has_tok,
                    supports_sampling_controls: is_genai || has_tok,
                    ready_to_execute: true,
                },
                companions: meta.companions,
                readiness_note,
                session_meta: None,
            }
        }
    );

    assert_descriptor_invariants!(&desc);
    desc
}

#[tauri::command]
pub async fn get_model_session_descriptor(
    state: State<'_, AppState>,
) -> Result<Option<ModelSessionDescriptor>, String> {
    let Some(meta) = read_loaded_model_meta(&state).await else {
        return Ok(None);
    };
    let llama_running = with_async_state!(state.llama_server, |guard| { guard.is_some() });
    Ok(Some(build_descriptor(meta, llama_running, None)))
}

#[tauri::command]
pub async fn start_model_session(
    state: State<'_, AppState>,
) -> Result<ModelSessionDescriptor, String> {
    let meta = read_loaded_model_meta(&state)
        .await
        .ok_or_else(|| "No model loaded. Inspect a model in Workspace first.".to_string())?;

    dispatch_format!(
        meta.format,
        gguf => {
            let session_meta = super::runtimes::start_llama_server_session(state).await?;
            let running = session_meta.running;
            Ok(build_descriptor(meta, running, Some(session_meta)))
        },
        safetensors => Ok(build_descriptor(meta, false, None)),
        onnx => Ok(build_descriptor(meta, false, None)),
    )
}

#[tauri::command]
pub async fn stop_model_session(state: State<'_, AppState>) -> Result<(), String> {
    let Some(meta) = read_loaded_model_meta(&state).await else {
        return Ok(());
    };
    dispatch_format!(
        meta.format,
        gguf => super::runtimes::stop_llama_server_session(state).await,
        safetensors => Ok(()),
        onnx => Ok(()),
    )
}

#[tauri::command]
pub async fn run_unified_chat(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    messages: Vec<ChatMessage>,
    max_tokens: Option<u32>,
) -> Result<RuntimeInferenceOutput, String> {
    let meta = read_loaded_model_meta(&state)
        .await
        .ok_or_else(|| "No model loaded. Inspect a model in Workspace first.".to_string())?;

    dispatch_format!(
        meta.format,
        gguf => super::runtimes::run_model_chat(app, state, messages, max_tokens).await,
        safetensors => {
            if !meta.companions.missing_requirements.is_empty() {
                return Err(format!(
                    "Cannot run Safetensors chat — missing: {}.",
                    meta.companions.missing_requirements.join("; ")
                ));
            }
            let settings = super::settings::get_inference_settings().await;
            let model_path = std::path::PathBuf::from(&meta.model_path);
            tokio::task::spawn_blocking(move || {
                model_engine::safetensors_runner::run_safetensors_chat(
                    &model_path,
                    &messages,
                    &settings,
                    max_tokens,
                )
            })
            .await
            .map_err(|e| format!("Safetensors worker error: {e}"))?
            .map_err(|e| e.to_string())
        },
     onnx => {
            let settings = super::settings::get_inference_settings().await;
            let model_path = std::path::PathBuf::from(&meta.model_path);
            let data_dir = state.data_dir.clone();
            tokio::task::spawn_blocking(move || {
                model_engine::onnx_runner::run_onnx_unified(
                    &model_path,
                    &data_dir,
                    &messages,
                    &settings,
                    max_tokens,
                )
            })
            .await
            .map_err(|e| format!("ONNX worker error: {e}"))?
            .map_err(|e| e.to_string())
        },
    )
}

#[tauri::command]
pub async fn set_active_loaded_model(
    state: State<'_, AppState>,
    profile: Option<LoadedModelProfile>,
) -> Result<(), String> {
    let prev_path = with_async_state!(state.loaded_model, |mut guard| {
        let prev = guard.as_ref().map(|p| p.path.clone());
        *guard = profile.clone();
        prev
    });
    let next_path = profile.as_ref().map(|p| p.path.clone());
    if prev_path != next_path {
        super::runtimes::stop_llama_server_session(state).await?;
    }
    Ok(())
}