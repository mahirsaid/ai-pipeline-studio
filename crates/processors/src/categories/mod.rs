use crate::DataProcessor;
use async_trait::async_trait;
use core_types::{DataRecord, PipelineStage, Result};
use rayon::prelude::*;

#[derive(Default, Clone, Copy)]
pub struct CategoriesProcessor;

impl CategoriesProcessor {
    pub fn process_sync(&self, mut records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        records.par_iter_mut().with_max_len(32).for_each(|rec| {
            let text = rec.cleaned_content.as_deref().unwrap_or(&rec.raw_content);
            let lower = text.to_lowercase();
            let mut tags = Vec::new();

            if lower.contains("fn ") || lower.contains("class ") || lower.contains("import ") {
                tags.push("code-snippet".to_string());
            }
            if lower.contains("api") || lower.contains("documentation") || lower.contains("guide") {
                tags.push("technical-docs".to_string());
            }
            if text.contains('?') && text.len() > 80 {
                tags.push("qa-explanation".to_string());
            }
            if rec.source_uri.contains("wiki") || text.split('.').count() >= 4 {
                tags.push("prose-knowledge".to_string());
            }
            if tags.is_empty() {
                tags.push("general".to_string());
            }

            rec.categories = tags;
            rec.stage = PipelineStage::Categorized;
        });
        Ok(records)
    }
}

#[async_trait]
impl DataProcessor for CategoriesProcessor {
    fn name(&self) -> &'static str {
        "categories"
    }

    async fn process_batch(&self, records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        self.process_sync(records)
    }
}
