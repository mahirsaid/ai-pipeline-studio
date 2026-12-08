use core_types::{DataRecord, PipelineStage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineStatsSnapshot {
    pub run_id: String,
    pub total_records: usize,
    pub duplicates_discarded: usize,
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
    pub current_phase: String,
    pub phase_index: usize,
    pub phase_total: usize,
    pub stage_counts: BTreeMap<String, usize>,
    pub category_counts: BTreeMap<String, usize>,
    pub extension_counts: BTreeMap<String, usize>,
}

pub fn compute_snapshot(records: &[DataRecord]) -> PipelineStatsSnapshot {
    let mut snap = PipelineStatsSnapshot {
        total_records: records.len(),
        total_estimated_records: records.len(),
        progress_pct: if records.is_empty() { 0.0 } else { 100.0 },
        current_phase: if records.is_empty() {
            "Idle".to_string()
        } else {
            "Complete".to_string()
        },
        phase_index: if records.is_empty() { 0 } else { 6 },
        phase_total: 6,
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
        let ext = extract_source_extension(&rec.source_uri);
        *snap.extension_counts.entry(ext).or_insert(0) += 1;
    }

    snap.total_bytes = bytes;
    snap.processed_bytes = bytes;
    snap.usable_percentage = (snap.usable_count as f32 / records.len() as f32) * 100.0;
    snap.avg_readability = sum_readability / records.len() as f32;
    snap
}

#[derive(Debug, Clone, Default)]
pub struct StatsAccumulator {
    run_id: String,
    total_records: usize,
    duplicates_discarded: usize,
    usable_count: usize,
    dirty_wasted_count: usize,
    sum_readability: f32,
    total_estimated_records: usize,
    total_bytes: u64,
    processed_bytes: u64,
    current_phase: String,
    phase_index: usize,
    is_complete: bool,
    stage_counts: BTreeMap<String, usize>,
    category_counts: BTreeMap<String, usize>,
    extension_counts: BTreeMap<String, usize>,
}

impl StatsAccumulator {
    pub fn seed_processed_count(&mut self, already_processed: usize) {
        self.total_records = already_processed;
    }
    pub fn set_run_id(&mut self, run_id: &str) {
        self.run_id = run_id.to_string();
    }
    pub fn set_estimated_totals(&mut self, total_records: usize, total_bytes: u64) {
        self.total_estimated_records = total_records;
        self.total_bytes = total_bytes;
    }

    pub fn set_phase(&mut self, phase_index: usize, phase_name: &str) {
        self.phase_index = phase_index;
        self.current_phase = phase_name.to_string();
    }

    pub fn mark_complete(&mut self) {
        self.is_complete = true;
        self.phase_index = 6;
        self.current_phase = "Complete".to_string();
    }

    pub fn add_duplicates(&mut self, count: usize, dropped_bytes: u64) {
        self.duplicates_discarded += count;
        self.processed_bytes += dropped_bytes;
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
            let ext = extract_source_extension(&rec.source_uri);
            *self.extension_counts.entry(ext).or_insert(0) += 1;
        }
    }

    pub fn snapshot(&self) -> PipelineStatsSnapshot {
        let denom = (self.usable_count + self.dirty_wasted_count).max(1) as f32;
        let examined_total = self.total_records + self.duplicates_discarded;
        let est_total = self.total_estimated_records.max(examined_total);
        let remaining_records = if self.is_complete {
            0
        } else {
            est_total.saturating_sub(examined_total)
        };
        let total_bytes = self.total_bytes.max(self.processed_bytes);
        let remaining_bytes = if self.is_complete {
            0
        } else {
            total_bytes.saturating_sub(self.processed_bytes)
        };

        let progress_pct = if self.is_complete {
            100.0
        } else if est_total > 0 {
            ((examined_total as f32 / est_total as f32) * 100.0).clamp(0.0, 100.0)
        } else if total_bytes > 0 {
            ((self.processed_bytes as f32 / total_bytes as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        PipelineStatsSnapshot {
         
            total_records: self.total_records,
            duplicates_discarded: self.duplicates_discarded,
            usable_count: self.usable_count,
            dirty_wasted_count: self.dirty_wasted_count,
            usable_percentage: (self.usable_count as f32 / denom) * 100.0,
            avg_readability: self.sum_readability / denom,
            total_estimated_records: est_total,
            remaining_records,
            run_id: self.run_id.clone(),
            total_bytes,
            processed_bytes: self.processed_bytes,
            remaining_bytes,
            progress_pct,
            current_phase: if self.current_phase.is_empty() {
                "Examining".to_string()
            } else {
                self.current_phase.clone()
            },
            phase_index: self.phase_index.max(1),
            phase_total: 6,
            stage_counts: self.stage_counts.clone(),
            category_counts: self.category_counts.clone(),
            extension_counts: self.extension_counts.clone(),
        }
    }
}

pub fn extract_source_extension(source_uri: &str) -> String {
    let base = source_uri.split('#').next().unwrap_or(source_uri).trim();
    if base.starts_with("http://") || base.starts_with("https://") {
        return "web".to_string();
    }
    let clean = base.split('!').next().unwrap_or(base);
    if let Some(dot) = clean.rfind('.') {
        let ext = clean[dot + 1..].trim().to_ascii_lowercase();
        if !ext.is_empty() && ext.len() <= 10 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
            return ext;
        }
    }
    "text".to_string()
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
