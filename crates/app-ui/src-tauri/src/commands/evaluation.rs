use crate::state::AppState;
use core_types::ModelEvaluation;
use model_engine::evaluator::{check_model_integrity, evaluate_model};
use serde::Serialize;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
pub struct ModelHealthReport {
    pub model_name: String,
    pub format: String,
    pub integrity_ok: bool,
    pub nan_tensor_count: usize,
}

#[tauri::command]
pub async fn check_loaded_model_health(
    state: State<'_, AppState>,
) -> Result<ModelHealthReport, String> {
    let profile = {
        let guard = state.loaded_model.lock().await;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "No model loaded. Inspect a model first.".to_string())?
    };

    let model_name = profile.model_name.clone();
    let format = format!("{:?}", profile.format);

    let (integrity_ok, nan_tensor_count) =
        tokio::task::spawn_blocking(move || check_model_integrity(&profile))
            .await
            .map_err(|e| format!("Health check task error: {e}"))?
            .map_err(|e| e.to_string())?;

    Ok(ModelHealthReport {
        model_name,
        format,
        integrity_ok,
        nan_tensor_count,
    })
}

#[tauri::command]
pub async fn run_model_evaluation(
    state: State<'_, AppState>,
    before_logprobs: Vec<f64>,
    after_logprobs: Vec<f64>,
    baseline_probs: Vec<f64>,
    post_probs: Vec<f64>,
) -> Result<ModelEvaluation, String> {
    if before_logprobs.is_empty()
        || after_logprobs.is_empty()
        || baseline_probs.is_empty()
        || post_probs.is_empty()
    {
        return Err(
            "Provide non-empty before/after logprobs and baseline/post probability vectors."
                .to_string(),
        );
    }

    let profile = {
        let guard = state.loaded_model.lock().await;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "No model loaded. Inspect a model first.".to_string())?
    };

    let model_name = profile.model_name.clone();
    let model_format = format!("{:?}", profile.format);

    let eval = tokio::task::spawn_blocking(move || {
        evaluate_model(
            &profile,
            &before_logprobs,
            &after_logprobs,
            &baseline_probs,
            &post_probs,
        )
    })
    .await
    .map_err(|e| format!("Evaluation task error: {e}"))?
    .map_err(|e| e.to_string())?;

    state
        .storage
        .save_evaluation(&model_name, &model_format, &eval)
        .map_err(|e| e.to_string())?;

    Ok(eval)
}
