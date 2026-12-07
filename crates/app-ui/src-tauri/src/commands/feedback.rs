use crate::state::AppState;
use core_types::{DataRecord, PipelineStage};
use serde::Serialize;
use tauri::State;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct FeedbackQueuePage {
    pub awaiting_count: u64,
    pub approved_count: u64,
    pub rejected_count: u64,
    pub records: Vec<DataRecord>,
}

#[tauri::command]
pub async fn get_feedback_queue(
    state: State<'_, AppState>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<FeedbackQueuePage, String> {
    let page_limit = limit.unwrap_or(15).clamp(1, 50);
    let page_offset = offset.unwrap_or(0);

    let (awaiting_count, approved_count, rejected_count) = state
        .storage
        .feedback_stage_counts()
        .map_err(|e| e.to_string())?;

    let records = state
        .storage
        .list_records_by_stage(PipelineStage::AwaitingFeedback, page_limit, page_offset)
        .map_err(|e| e.to_string())?;

    Ok(FeedbackQueuePage {
        awaiting_count,
        approved_count,
        rejected_count,
        records,
    })
}

#[tauri::command]
pub async fn decide_feedback_record(
    state: State<'_, AppState>,
    record_id: String,
    approved: bool,
) -> Result<bool, String> {
    let id = Uuid::parse_str(&record_id).map_err(|e| format!("Invalid record ID: {e}"))?;
    let next_stage = if approved {
        PipelineStage::ApprovedForIngestion
    } else {
        PipelineStage::Rejected
    };
    state
        .storage
        .set_record_stage(id, next_stage)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn bulk_approve_feedback(
    state: State<'_, AppState>,
    min_readability: Option<f32>,
) -> Result<usize, String> {
    let threshold = min_readability.unwrap_or(0.55).clamp(0.0, 1.0);
    state
        .storage
        .bulk_approve_usable(threshold)
        .map_err(|e| e.to_string())
}
