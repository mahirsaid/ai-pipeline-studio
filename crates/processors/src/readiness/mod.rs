use crate::DataProcessor;
use async_trait::async_trait;
use core_types::{DataRecord, PipelineStage, Result};
use rayon::prelude::*;

#[derive(Default, Clone)]
pub struct ReadinessProcessor {
    pub max_chars_per_record: usize,
}

impl ReadinessProcessor {
    pub fn new(max_chars_per_record: usize) -> Self {
        Self {
            max_chars_per_record,
        }
    }

    pub fn process_sync(&self, mut records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        let limit = if self.max_chars_per_record == 0 {
            16_384
        } else {
            self.max_chars_per_record
        };

        records.par_iter_mut().for_each(|rec| {
            rec.cleaned_content = Some(clean_and_truncate(&rec.raw_content, limit));
            rec.stage = PipelineStage::Prepared;
        });

        Ok(records)
    }
}

#[async_trait]
impl DataProcessor for ReadinessProcessor {
    fn name(&self) -> &'static str {
        "readiness"
    }

    async fn process_batch(&self, records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        self.process_sync(records)
    }
}

fn clean_and_truncate(input: &str, limit: usize) -> String {
    let mut out = String::with_capacity(input.len().min(limit));
    let mut in_tag = false;
    let mut prev_space = true;
    let mut char_count = 0usize;

    for ch in input.chars() {
        if char_count >= limit {
            break;
        }
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                if !prev_space {
                    out.push(' ');
                    char_count += 1;
                    prev_space = true;
                }
            }
            _ if in_tag => {}
            c if c.is_whitespace() => {
                if !prev_space {
                    out.push(' ');
                    char_count += 1;
                    prev_space = true;
                }
            }
            c if c.is_control() => {}
            c => {
                out.push(c);
                char_count += 1;
                prev_space = false;
            }
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}
