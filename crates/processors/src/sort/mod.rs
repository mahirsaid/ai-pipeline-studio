use crate::DataProcessor;
use async_trait::async_trait;
use core_types::{DataRecord, PipelineStage, Result};
use rayon::prelude::*;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

#[derive(Default, Clone, Copy)]
pub struct SortProcessor;

impl SortProcessor {
    pub fn process_sync(&self, records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        let hashed: Vec<(DataRecord, u64)> = records
            .into_par_iter()
            .map(|rec| {
                let fp = content_hash(&rec.raw_content);
                (rec, fp)
            })
            .collect();

        let mut seen = HashSet::with_capacity(hashed.len());
        let mut unique = Vec::with_capacity(hashed.len());

        for (mut rec, fingerprint) in hashed {
            if seen.insert(fingerprint) {
                rec.stage = PipelineStage::Sorted;
                unique.push(rec);
            }
        }

        unique.sort_by(|a, b| {
            a.source_uri
                .cmp(&b.source_uri)
                .then_with(|| b.raw_content.len().cmp(&a.raw_content.len()))
        });

        Ok(unique)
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

fn content_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    for word in text.split_whitespace() {
        word.hash(&mut hasher);
    }
    hasher.finish()
}
