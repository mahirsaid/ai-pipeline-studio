use crate::loader::LoadedModelProfile;
use core_types::{AppError, DataRecord, PipelineStage, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IngestionStrategy {
    /// Writes a LoRA / QLoRA instruction JSON dataset and targets attention/MLP layers.
    LoraFineTuneDataset,
    /// Indexes approved records into SQLite FTS5 + context chunks for runtime injection.
    RagContextInjection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCrawlMap {
    pub target_layers: Vec<String>,
    pub total_target_params: u64,
    pub strategy: IngestionStrategy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestionOutcome {
    pub records_ingested: usize,
    pub output_artifact: Option<PathBuf>,
    pub crawl_map: ModelCrawlMap,
}

fn safe_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    if cleaned.trim().is_empty() {
        "model".to_string()
    } else {
        cleaned
    }
}

/// Crawls the model's internal tensor directory to find attention/MLP layers
/// where new knowledge/adapters attach cleanly.
pub fn crawl_model_target_layers(
    profile: &LoadedModelProfile,
    strategy: IngestionStrategy,
) -> ModelCrawlMap {
    let mut target_layers = Vec::new();
    let mut total_target_params = 0u64;

    for t in &profile.tensors {
        let lower = t.name.to_lowercase();
        let is_target = lower.contains("attn_q")
            || lower.contains("attn_v")
            || lower.contains("q_proj")
            || lower.contains("v_proj")
            || lower.contains("ffn_down")
            || lower.contains("down_proj");

        if is_target {
            total_target_params += t.shape.iter().product::<usize>() as u64;
            target_layers.push(t.name.clone());
        }
    }

    ModelCrawlMap {
        target_layers,
        total_target_params,
        strategy,
    }
}

/// Prepares and connects approved DataRecords to the loaded model via the chosen strategy.
pub fn ingest_approved_records(
    profile: &LoadedModelProfile,
    records: &[DataRecord],
    strategy: IngestionStrategy,
    work_dir: impl AsRef<Path>,
) -> Result<IngestionOutcome> {
    let approved: Vec<&DataRecord> = records
        .iter()
        .filter(|r| r.stage == PipelineStage::ApprovedForIngestion && r.usability.is_usable)
        .collect();

    if approved.is_empty() {
        return Err(AppError::Model(
            "No approved usable records available for model ingestion".into(),
        ));
    }

    let crawl_map = crawl_model_target_layers(profile, strategy);
    std::fs::create_dir_all(work_dir.as_ref())?;
    let base_name = safe_filename(&profile.model_name);

    let artifact_path = match strategy {
        IngestionStrategy::LoraFineTuneDataset => {
            let path = work_dir
                .as_ref()
                .join(format!("{base_name}_lora_train.jsonl"));
            let mut file = std::fs::File::create(&path)?;
            for rec in &approved {
                let text = rec.cleaned_content.as_deref().unwrap_or(&rec.raw_content);
                let row = serde_json::json!({
                    "source": rec.source_uri,
                    "categories": rec.categories,
                    "text": text,
                });
                writeln!(file, "{row}")?;
            }
            Some(path)
        }
        IngestionStrategy::RagContextInjection => {
            let path = work_dir
                .as_ref()
                .join(format!("{base_name}_rag_context.json"));
            let chunks: Vec<_> = approved
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "id": r.id,
                        "uri": r.source_uri,
                        "categories": r.categories,
                        "content": r.cleaned_content.as_deref().unwrap_or(&r.raw_content),
                    })
                })
                .collect();
            std::fs::write(
                &path,
                serde_json::to_vec_pretty(&chunks).map_err(|e| AppError::Model(e.to_string()))?,
            )?;
            Some(path)
        }
    };

    Ok(IngestionOutcome {
        records_ingested: approved.len(),
        output_artifact: artifact_path,
        crawl_map,
    })
}
