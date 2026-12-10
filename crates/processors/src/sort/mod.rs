use crate::DataProcessor;
use async_trait::async_trait;
use core_types::{DataRecord, PipelineStage, Result};
use rayon::prelude::*;
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Debug, Default)]
pub struct DedupOutcome {
    pub unique: Vec<DataRecord>,
    pub dropped_ids: Vec<Uuid>,
    pub dropped_bytes: u64,
}

#[derive(Default, Clone, Copy)]
pub struct SortProcessor;

impl SortProcessor {
    pub fn process_sync(&self, records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        let mut seen = HashSet::with_capacity(records.len());
        Ok(self.dedup_with_seen(&mut seen, records)?.unique)
    }

    /// Deduplicates records against a cross-batch fingerprint set and sorts unique entries.
    pub fn dedup_with_seen(
        &self,
        seen: &mut HashSet<(u64, u64)>,
        records: Vec<DataRecord>,
    ) -> Result<DedupOutcome> {
        let hashed: Vec<(DataRecord, (u64, u64))> = records
            .into_par_iter()
            .with_max_len(32)
            .map(|rec| {
                let text = rec.cleaned_content.as_deref().unwrap_or(&rec.raw_content);
                let fp = content_fingerprint(text);
                (rec, fp)
            })
            .collect();

        let mut unique = Vec::with_capacity(hashed.len());
        let mut dropped_ids = Vec::new();
        let mut dropped_bytes = 0u64;

        for (mut rec, fingerprint) in hashed {
            if seen.insert(fingerprint) {
                rec.stage = PipelineStage::Sorted;
                unique.push(rec);
            } else {
                dropped_bytes += rec.raw_content.len() as u64;
                dropped_ids.push(rec.id);
            }
        }

        unique.par_sort_unstable_by(|a, b| {
            a.source_uri
                .cmp(&b.source_uri)
                .then_with(|| b.raw_content.len().cmp(&a.raw_content.len()))
        });

        Ok(DedupOutcome {
            unique,
            dropped_ids,
            dropped_bytes,
        })
    }
}

#[async_trait]
impl DataProcessor for SortProcessor {
    fn name(&self) -> &'static str {
        "sort"
    }

    async fn process_batch(&self, records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        self.process_sync(records)
    }
}

/// Deterministic 128-bit dual FNV-1a fingerprint over normalized lowercase tokens.
pub fn content_fingerprint(text: &str) -> (u64, u64) {
    const FNV_OFFSET_A: u64 = 0xcbf29ce484222325;
    const FNV_PRIME_A: u64 = 0x100000001b3;
    const FNV_OFFSET_B: u64 = 0x9e3779b97f4a7c15;
    const FNV_PRIME_B: u64 = 0xbf58476d1ce4e5b9;

    let mut h1 = FNV_OFFSET_A;
    let mut h2 = FNV_OFFSET_B;

    for word in text.split_whitespace() {
        for b in word.bytes() {
            let lb = b.to_ascii_lowercase() as u64;
            h1 ^= lb;
            h1 = h1.wrapping_mul(FNV_PRIME_A);
            h2 ^= lb;
            h2 = h2.wrapping_mul(FNV_PRIME_B);
        }
        h1 ^= 0xff;
        h1 = h1.wrapping_mul(FNV_PRIME_A);
        h2 ^= 0xff;
        h2 = h2.wrapping_mul(FNV_PRIME_B);
    }

    (h1, h2)
}
