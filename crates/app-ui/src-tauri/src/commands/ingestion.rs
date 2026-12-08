
use crate::state::AppState;
use model_engine::ingestion::{
    crawl_model_target_layers, ingest_approved_records_with_options, IngestionOptions,
    IngestionOutcome, IngestionStrategy, ModelCrawlMap,
};
use tauri::State;

pub(crate) fn parse_strategy(strategy: &str) -> Result<IngestionStrategy, String> {
    match strategy.trim().to_lowercase().as_str() {
        "lora" | "lora_fine_tune" | "lorafinetunedataset" => {
            Ok(IngestionStrategy::LoraFineTuneDataset)
        }
        "pretrain" | "pretraining" | "pretraining_corpus" | "pretrainingcorpus" => {
            Ok(IngestionStrategy::PretrainingCorpus)
        }
        "sft" | "supervised_fine_tuning" | "supervisedfinetuning" => {
            Ok(IngestionStrategy::SupervisedFineTuning)
        }
        "rag" | "rag_context" | "ragcontextinjection" => Ok(IngestionStrategy::RagContextInjection),
        "stream" | "streaming" | "microbatch" | "api" | "lambda" | "streamingmicrobatchapi" => {
            Ok(IngestionStrategy::StreamingMicrobatchApi)
        }
        other => Err(format!(
            "Unsupported ingestion strategy '{other}'. Use 'lora', 'pretrain', 'sft', 'rag', or 'stream'."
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
    data_card_id: Option<String>,
    options: Option<IngestionOptions>,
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
    let records = match data_card_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(card_id) => state
            .storage
            .load_approved_records_for_card(card_id, limit)
            .map_err(|e| e.to_string())?,
        None => state
            .storage
            .load_approved_records(limit)
            .map_err(|e| e.to_string())?,
    };

    let opts = options.unwrap_or_default();
    let out_dir = state.data_dir.join("ingestion_artifacts");
    tokio::task::spawn_blocking(move || {
        ingest_approved_records_with_options(&profile, &records, strat, out_dir, &opts)
    })
    .await
    .map_err(|e| format!("Ingestion task error: {e}"))?
    .map_err(|e| e.to_string())
}