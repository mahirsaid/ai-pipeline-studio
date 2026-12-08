use crate::DataProcessor;
use async_trait::async_trait;
use core_types::{DataRecord, PipelineStage, Result};
use rayon::prelude::*; 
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
        let thresh = self.auto_approve_threshold;
        records.par_iter_mut().with_max_len(32).for_each(|rec| {
            if !rec.usability.is_usable {
                rec.stage = PipelineStage::Rejected;
                return;
            }
            if let Some(t) = thresh {
                if rec.usability.readability_score >= t {
                    rec.stage = PipelineStage::ApprovedForIngestion;
                    return;
                }
            }
            rec.stage = PipelineStage::AwaitingFeedback;
        });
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
