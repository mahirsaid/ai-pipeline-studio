use crate::commands::ingestion::parse_strategy;
use crate::state::AppState;
use core_types::UniversalGraphPayload;
use model_engine::ingestion::build_model_target_graph;
use processors::code_graph::analyze_code_path;
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub async fn pick_code_path(
    window: tauri::WebviewWindow,
    folder: bool,
) -> Result<Option<String>, String> {
    let dialog = rfd::AsyncFileDialog::new().set_parent(&window);
    let picked = if folder {
        dialog
            .set_title("Select Code Folder (.rs / .py)")
            .pick_folder()
            .await
    } else {
        dialog
            .set_title("Select Rust or Python File (.rs, .py)")
            .add_filter("Rust & Python Code", &["rs", "py"])
            .pick_file()
            .await
    };
    Ok(picked.map(|h| h.path().to_string_lossy().into_owned()))
}

#[tauri::command]
pub async fn analyze_code_graph(
    path: String,
    max_files: Option<usize>,
) -> Result<UniversalGraphPayload, String> {
    let target = PathBuf::from(path.trim());
    let limit = max_files.unwrap_or(100);
    tokio::task::spawn_blocking(move || analyze_code_path(&target, limit))
        .await
        .map_err(|e| format!("Code graph task failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_dataset_graph(
    state: State<'_, AppState>,
    card_id: Option<String>,
    max_records: Option<usize>,
) -> Result<UniversalGraphPayload, String> {
    state
        .storage
        .build_dataset_graph(card_id.as_deref(), max_records.unwrap_or(60))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_model_target_graph(
    state: State<'_, AppState>,
    strategy: String,
) -> Result<UniversalGraphPayload, String> {
    let strat = parse_strategy(&strategy)?;
    let guard = state.loaded_model.lock().await;
    let profile = guard
        .as_ref()
        .ok_or_else(|| "No model loaded. Inspect a model first.".to_string())?;
    Ok(build_model_target_graph(profile, strat))
}
