use crate::state::AppState;
use core_types::DataCard;
use tauri::State;

#[tauri::command]
pub async fn create_data_card(
    state: State<'_, AppState>,
    name: String,
    category: String,
    run_id: Option<String>,
    source_path: String,
    duplicates_discarded: usize,
    auto_approve_usable: bool,
) -> Result<DataCard, String> {
    state
        .storage
        .create_data_card(
            &name,
            &category,
            run_id.as_deref(),
            &source_path,
            duplicates_discarded,
            auto_approve_usable,
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_data_cards(state: State<'_, AppState>) -> Result<Vec<DataCard>, String> {
    state.storage.list_data_cards().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_data_card(
    state: State<'_, AppState>,
    card_id: String,
) -> Result<bool, String> {
    state
        .storage
        .delete_data_card(&card_id)
        .map_err(|e| e.to_string())
}