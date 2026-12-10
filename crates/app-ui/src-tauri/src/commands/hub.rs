use crate::state::AppState;
use model_engine::hardware::profile_system;
use model_engine::hub::{
    download_model_file, list_github_files, list_huggingface_files, list_local_models,
    resolve_ollama_files, search_github_models, search_huggingface_models, search_ollama_models,
    HubModelFile, HubModelSummary,
};
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};

#[tauri::command]
pub async fn search_hub_models(
    source: String,
    query: String,
    format_filter: String,
) -> Result<Vec<HubModelSummary>, String> {
    let src = source.trim().to_lowercase();
    let cap = profile_system();

    match src.as_str() {
        "huggingface" => search_huggingface_models(&query, &format_filter, 18)
            .await
            .map_err(|e| e.to_string()),
        "ollama" => search_ollama_models(&query, 18)
            .await
            .map_err(|e| e.to_string()),
        "github" => search_github_models(&query, &format_filter, &cap, 6)
            .await
            .map_err(|e| e.to_string()),
        _ => {
            let (hf, ol, gh) = tokio::join!(
                search_huggingface_models(&query, &format_filter, 10),
                search_ollama_models(&query, 8),
                search_github_models(&query, &format_filter, &cap, 5),
            );
            let mut merged = Vec::new();
            let mut errs = Vec::new();

            for res in [hf, ol, gh] {
                match res {
                    Ok(list) => merged.extend(list),
                    Err(e) => errs.push(e.to_string()),
                }
            }
            if merged.is_empty() && !errs.is_empty() {
                return Err(errs.join(" | "));
            }
            Ok(merged)
        }
    }
}

#[tauri::command]
pub async fn get_hub_model_files(
    source: String,
    repo_id: String,
    format_filter: Option<String>,
) -> Result<Vec<HubModelFile>, String> {
    let cap = profile_system();
    match source.trim().to_lowercase().as_str() {
        "ollama" => resolve_ollama_files(&repo_id, &cap)
            .await
            .map_err(|e| e.to_string()),
        "github" => list_github_files(&repo_id, format_filter.as_deref().unwrap_or("all"), &cap)
            .await
            .map_err(|e| e.to_string()),
        _ => list_huggingface_files(&repo_id, &cap)
            .await
            .map_err(|e| e.to_string()),
    }
}

#[tauri::command]
pub async fn download_hub_model(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    download_url: String,
    repo_id: String,
    filename: String,
    save_dir: Option<String>,
) -> Result<String, String> {
    state.cancel_hub_download.store(false, Ordering::Relaxed);
    let models_dir = match save_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => std::path::PathBuf::from(custom),
        None => state.data_dir.join("models"),
    };
    let app_handle = app.clone();

    let saved_path = download_model_file(
        &download_url,
        &repo_id,
        &filename,
        &models_dir,
        &state.cancel_hub_download,
        move |prog| {
            let _ = app_handle.emit("hub-download-progress", &prog);
        },
    )
    .await
    .map_err(|e| e.to_string())?;

    Ok(saved_path.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn cancel_hub_download(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_hub_download.store(true, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
pub async fn list_downloaded_models(
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let models_dir = state.data_dir.join("models");
    let _ = std::fs::create_dir_all(&models_dir);
    let models = list_local_models(&models_dir);
    Ok(serde_json::json!({
        "data_dir": state.data_dir.to_string_lossy(),
        "models_dir": models_dir.to_string_lossy(),
        "models": models
    }))
}

#[tauri::command]
pub async fn open_app_data_folder(state: State<'_, AppState>) -> Result<(), String> {
    let _ = std::fs::create_dir_all(&state.data_dir);
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&state.data_dir)
            .spawn()
            .map_err(|e| format!("Failed to open folder: {e}"))?;
    }
    Ok(())
}
