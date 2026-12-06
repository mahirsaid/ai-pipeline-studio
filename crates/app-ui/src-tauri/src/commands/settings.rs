
use crate::state::AppState;
use core_types::{ModelInferenceSettings, UserResourceSettings};
use model_engine::hardware::global_monitor;
use tauri::State;

#[tauri::command]
pub async fn get_resource_settings() -> UserResourceSettings {
    global_monitor().get_settings()
}

#[tauri::command]
pub async fn save_resource_settings(
    state: State<'_, AppState>,
    settings: UserResourceSettings,
) -> Result<UserResourceSettings, String> {
    let saved = global_monitor().set_settings(settings);
    state
        .storage
        .save_json_setting("resource_settings", &saved)
        .map_err(|e| e.to_string())?;
    Ok(saved)
}

#[tauri::command]
pub async fn get_inference_settings() -> ModelInferenceSettings {
    global_monitor().get_inference_settings()
}

#[tauri::command]
pub async fn save_inference_settings(
    state: State<'_, AppState>,
    settings: ModelInferenceSettings,
) -> Result<ModelInferenceSettings, String> {
    let saved = global_monitor().set_inference_settings(settings);
    state
        .storage
        .save_json_setting("inference_settings", &saved)
        .map_err(|e| e.to_string())?;
    Ok(saved)
}