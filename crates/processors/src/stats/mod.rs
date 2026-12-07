use core_types::{DataRecord, PipelineStage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineStatsSnapshot {
    pub total_records: usize,
    pub usable_count: usize,
    pub dirty_wasted_count: usize,
    pub usable_percentage: f32,
    pub avg_readability: f32,
    pub total_estimated_records: usize,
    pub remaining_records: usize,
    pub total_bytes: u64,
    pub processed_bytes: u64,
    pub remaining_bytes: u64,
    pub progress_pct: f32,
    pub stage_counts: BTreeMap<String, usize>,
    pub category_counts: BTreeMap<String, usize>,
}

pub fn compute_snapshot(records: &[DataRecord]) -> PipelineStatsSnapshot {
    let mut snap = PipelineStatsSnapshot {
        total_records: records.len(),
        total_estimated_records: records.len(),
        progress_pct: if records.is_empty() { 0.0 } else { 100.0 },
        ..Default::default()
    };
    if records.is_empty() {
        return snap;
    }

    let mut sum_readability = 0.0f32;
    let mut bytes = 0u64;
    for rec in records {
        bytes += rec.raw_content.len() as u64;
        if rec.usability.is_usable {
            snap.usable_count += 1;
        } else {
            snap.dirty_wasted_count += 1;
        }
        sum_readability += rec.usability.readability_score;

        let stage_key = stage_label(rec.stage).to_string();
        *snap.stage_counts.entry(stage_key).or_insert(0) += 1;

        for cat in &rec.categories {
            *snap.category_counts.entry(cat.clone()).or_insert(0) += 1;
        }
    }

    snap.total_bytes = bytes;
    snap.processed_bytes = bytes;
    snap.usable_percentage = (snap.usable_count as f32 / records.len() as f32) * 100.0;
    snap.avg_readability = sum_readability / records.len() as f32;
    snap
}

#[derive(Debug, Clone, Default)]
pub struct StatsAccumulator {
    total_records: usize,
    usable_count: usize,
    dirty_wasted_count: usize,
    sum_readability: f32,
    total_estimated_records: usize,
    total_bytes: u64,
    processed_bytes: u64,
    stage_counts: BTreeMap<String, usize>,
    category_counts: BTreeMap<String, usize>,
}

impl StatsAccumulator {
    pub fn seed_processed_count(&mut self, already_processed: usize) {
        self.total_records = already_processed;
    }

    pub fn set_estimated_totals(&mut self, total_records: usize, total_bytes: u64) {
        self.total_estimated_records = total_records;
        self.total_bytes = total_bytes;
    }

    pub fn add_batch(&mut self, records: &[DataRecord]) {
        for rec in records {
            self.total_records += 1;
            self.processed_bytes += rec.raw_content.len() as u64;
            if rec.usability.is_usable {
                self.usable_count += 1;
            } else {
                self.dirty_wasted_count += 1;
            }
            self.sum_readability += rec.usability.readability_score;
            *self
                .stage_counts
                .entry(stage_label(rec.stage).to_string())
                .or_insert(0) += 1;
            for cat in &rec.categories {
                *self.category_counts.entry(cat.clone()).or_insert(0) += 1;
            }
        }
    }

    pub fn snapshot(&self) -> PipelineStatsSnapshot {
        let denom = (self.usable_count + self.dirty_wasted_count).max(1) as f32;
        let est_total = self.total_estimated_records.max(self.total_records);
        let remaining_records = est_total.saturating_sub(self.total_records);
        let total_bytes = self.total_bytes.max(self.processed_bytes);
        let remaining_bytes = total_bytes.saturating_sub(self.processed_bytes);

        let progress_pct = if est_total > 0 {
            ((self.total_records as f32 / est_total as f32) * 100.0).clamp(0.0, 100.0)
        } else if total_bytes > 0 {
            ((self.processed_bytes as f32 / total_bytes as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        PipelineStatsSnapshot {
            total_records: self.total_records,
            usable_count: self.usable_count,
            dirty_wasted_count: self.dirty_wasted_count,
            usable_percentage: (self.usable_count as f32 / denom) * 100.0,
            avg_readability: self.sum_readability / denom,
            total_estimated_records: est_total,
            remaining_records,
            total_bytes,
            processed_bytes: self.processed_bytes,
            remaining_bytes,
            progress_pct,
            stage_counts: self.stage_counts.clone(),
            category_counts: self.category_counts.clone(),
        }
    }
}

fn stage_label(stage: PipelineStage) -> &'static str {
    match stage {
        PipelineStage::Indexed => "Indexed",
        PipelineStage::Sorted => "Sorted",
        PipelineStage::Prepared => "Prepared",
        PipelineStage::Categorized => "Categorized",
        PipelineStage::EvaluatedUsability => "Evaluated",
        PipelineStage::AwaitingFeedback => "AwaitingFeedback",
        PipelineStage::ApprovedForIngestion => "Approved",
        PipelineStage::Rejected => "Rejected",
    }
}
