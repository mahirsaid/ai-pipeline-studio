use crate::state::AppState;
use model_engine::ingestion::{
    crawl_model_target_layers, ingest_approved_records, IngestionOutcome, IngestionStrategy,
    ModelCrawlMap,
};
use tauri::State;

fn parse_strategy(strategy: &str) -> Result<IngestionStrategy, String> {
    match strategy.to_lowercase().as_str() {
        "lora" | "lora_fine_tune" | "lorafinetunedataset" => {
            Ok(IngestionStrategy::LoraFineTuneDataset)
        }
        "rag" | "rag_context" | "ragcontextinjection" => {
            Ok(IngestionStrategy::RagContextInjection)
        }
        other => Err(format!(
            "Unsupported ingestion strategy '{other}'. Use 'lora' or 'rag'."
        )),
    }
}

#[tauri::command]
pub async fn crawl_loaded_model_targets(
    state: State<'_, AppState>,
    strategy: String,
) -> Result<ModelCrawlMap, String> {
    let strat = parse_strategy(&strategy)?;
    let guard = state.loaded_model.lock().await;
    let profile = guard
        .as_ref()
        .ok_or_else(|| "No model loaded. Inspect a model first.".to_string())?;
    Ok(crawl_model_target_layers(profile, strat))
}

#[tauri::command]
pub async fn run_model_ingestion(
    state: State<'_, AppState>,
    strategy: String,
    max_records: Option<usize>,
) -> Result<IngestionOutcome, String> {
    let strat = parse_strategy(&strategy)?;
    let profile = {
        let guard = state.loaded_model.lock().await;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "No model loaded. Inspect a model first.".to_string())?
    };

    let limit = max_records.unwrap_or(2000).clamp(1, 10_000);
    let records = state
        .storage
        .load_approved_records(limit)
        .map_err(|e| e.to_string())?;

    let out_dir = state.data_dir.join("ingestion_artifacts");
    tokio::task::spawn_blocking(move || ingest_approved_records(&profile, &records, strat, out_dir))
        .await
        .map_err(|e| format!("Ingestion task error: {e}"))?
        .map_err(|e| e.to_string())
}