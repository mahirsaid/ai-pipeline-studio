
use crate::DataProcessor;
use async_trait::async_trait;
use core_types::{DataRecord, PipelineStage, Result};

#[derive(Clone)]
pub struct FeedbackProcessor {
    /// If Some(threshold), records >= threshold auto-approve without blocking.
    /// Otherwise they wait in AwaitingFeedback for explicit user sign-off in UI.
    pub auto_approve_threshold: Option<f32>,
}

impl Default for FeedbackProcessor {
    fn default() -> Self {
        Self {
            auto_approve_threshold: None,
        }
    }
}

impl FeedbackProcessor {
    pub fn process_sync(&self, mut records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        for rec in &mut records {
            if !rec.usability.is_usable {
                rec.stage = PipelineStage::Rejected;
                continue;
            }

            if let Some(thresh) = self.auto_approve_threshold {
                if rec.usability.readability_score >= thresh {
                    rec.stage = PipelineStage::ApprovedForIngestion;
                    continue;
                }
            }
            rec.stage = PipelineStage::AwaitingFeedback;
        }
        Ok(records)
    }
}

#[async_trait]
impl DataProcessor for FeedbackProcessor {
    fn name(&self) -> &'static str {
        "feedback"
    }

    async fn process_batch(&self, records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        self.process_sync(records)
    }
}

/// Called by the UI when the user explicitly approves or rejects a record.
pub fn apply_user_decision(rec: &mut DataRecord, approved: bool) {
    rec.stage = if approved {
        PipelineStage::ApprovedForIngestion
    } else {
        PipelineStage::Rejected
    };
}