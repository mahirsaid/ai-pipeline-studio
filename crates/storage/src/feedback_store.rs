use crate::AppStorage;
use core_types::{AppError, DataRecord, PipelineStage, Result, UsabilityReport};
use rusqlite::params;
use uuid::Uuid;

impl AppStorage {
    /// Returns a bounded page of records at the given pipeline stage (ordered by readability).
    pub fn list_records_by_stage(
        &self,
        stage: PipelineStage,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<DataRecord>> {
        let stage_json =
            serde_json::to_string(&stage).map_err(|e| AppError::Storage(e.to_string()))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut stmt = conn
            .prepare(
                r#"
                SELECT id, source_uri, raw_content, cleaned_content, categories_json,
                       readability_score, noise_ratio, is_usable, flags_json
                FROM data_records
                WHERE stage = ?1
                ORDER BY readability_score DESC, updated_at DESC
                LIMIT ?2 OFFSET ?3
                "#,
            )
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map(
                params![stage_json, limit as i64, offset as i64],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, f32>(5)?,
                        row.get::<_, f32>(6)?,
                        row.get::<_, i64>(7)?,
                        row.get::<_, String>(8)?,
                    ))
                },
            )
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut records = Vec::new();
        for row in rows {
            let (
                id_str,
                source_uri,
                raw_content,
                cleaned_content,
                cats_json,
                readability_score,
                noise_ratio,
                is_usable_int,
                flags_json,
            ) = row.map_err(|e| AppError::Storage(e.to_string()))?;

            let id = Uuid::parse_str(&id_str).map_err(|e| AppError::Storage(e.to_string()))?;
            let categories: Vec<String> =
                serde_json::from_str(&cats_json).unwrap_or_default();
            let flags: Vec<String> =
                serde_json::from_str(&flags_json).unwrap_or_default();

            records.push(DataRecord {
                id,
                source_uri,
                raw_content,
                cleaned_content,
                categories,
                usability: UsabilityReport {
                    readability_score,
                    noise_ratio,
                    is_usable: is_usable_int != 0,
                    flags,
                },
                stage,
            });
        }

        Ok(records)
    }

    /// Updates a single record's stage (e.g., ApprovedForIngestion or Rejected).
    pub fn set_record_stage(&self, record_id: Uuid, stage: PipelineStage) -> Result<bool> {
        let stage_json =
            serde_json::to_string(&stage).map_err(|e| AppError::Storage(e.to_string()))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let changed = conn
            .execute(
                "UPDATE data_records SET stage = ?1, updated_at = unixepoch() WHERE id = ?2",
                params![stage_json, record_id.to_string()],
            )
            .map_err(|e| AppError::Storage(e.to_string()))?;

        Ok(changed > 0)
    }

    /// Bulk-approves usable AwaitingFeedback records meeting the minimum readability threshold.
    pub fn bulk_approve_usable(&self, min_readability: f32) -> Result<usize> {
        let approved_json = serde_json::to_string(&PipelineStage::ApprovedForIngestion)
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let awaiting_json = serde_json::to_string(&PipelineStage::AwaitingFeedback)
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let changed = conn
            .execute(
                r#"
                UPDATE data_records
                SET stage = ?1, updated_at = unixepoch()
                WHERE stage = ?2 AND is_usable = 1 AND readability_score >= ?3
                "#,
                params![approved_json, awaiting_json, min_readability],
            )
            .map_err(|e| AppError::Storage(e.to_string()))?;

        Ok(changed)
    }

    /// Returns (awaiting_feedback, approved_for_ingestion, rejected) record counts.
    pub fn feedback_stage_counts(&self) -> Result<(u64, u64, u64)> {
        let awaiting = self.count_by_stage(PipelineStage::AwaitingFeedback)?;
        let approved = self.count_by_stage(PipelineStage::ApprovedForIngestion)?;
        let rejected = self.count_by_stage(PipelineStage::Rejected)?;
        Ok((awaiting, approved, rejected))
    }

    /// Loads a bounded batch of approved records ready for model ingestion.
    pub fn load_approved_records(&self, limit: usize) -> Result<Vec<DataRecord>> {
        self.list_records_by_stage(PipelineStage::ApprovedForIngestion, limit, 0)
    }
}