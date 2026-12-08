use crate::DataProcessor;
use async_trait::async_trait;
use core_types::{DataRecord, PipelineStage, Result, UsabilityReport};
use rayon::prelude::*;
use std::collections::HashSet;

#[derive(Clone)]
pub struct UsabilityProcessor {
    pub min_readability: f32,
    pub max_noise_ratio: f32,
}

impl Default for UsabilityProcessor {
    fn default() -> Self {
        Self {
            min_readability: 0.55,
            max_noise_ratio: 0.28,
        }
    }
}

impl UsabilityProcessor {
    pub fn process_sync(&self, mut records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        let min_r = self.min_readability;
        let max_n = self.max_noise_ratio;
        records.par_iter_mut().with_max_len(32).for_each(|rec| {
            let text = rec.cleaned_content.as_deref().unwrap_or(&rec.raw_content);
            rec.usability = evaluate_usability(text, min_r, max_n);
            rec.stage = PipelineStage::EvaluatedUsability;
        });
        Ok(records)
    }
}

#[async_trait]
impl DataProcessor for UsabilityProcessor {
    fn name(&self) -> &'static str {
        "usability"
    }

    async fn process_batch(&self, records: Vec<DataRecord>) -> Result<Vec<DataRecord>> {
        self.process_sync(records)
    }
}

pub fn evaluate_usability(text: &str, min_readability: f32, max_noise: f32) -> UsabilityReport {
    let total_chars = text.chars().count();
    if total_chars < 40 {
        return UsabilityReport {
            readability_score: 0.0,
            noise_ratio: 1.0,
            is_usable: false,
            flags: vec!["too-short".into()],
        };
    }

    let mut ascii_letters = 0usize;
    let mut spaces = 0usize;
    let mut punctuation = 0usize;
    let mut dirty_chars = 0usize;

    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            ascii_letters += 1;
        } else if ch == ' ' {
            spaces += 1;
        } else if matches!(
            ch,
            '.' | ',' | '!' | '?' | ':' | ';' | '\'' | '"' | '-' | '(' | ')'
        ) {
            punctuation += 1;
        } else if ch.is_ascii_digit() {
            // Digits are neutral, not dirty.
        } else {
            dirty_chars += 1;
        }
    }

    let noise_ratio = dirty_chars as f32 / total_chars as f32;

    const COMMON_EN: &[&str] = &[
        "the", "and", "is", "in", "to", "of", "for", "that", "with", "on", "as", "are", "this",
    ];
    let mut word_count = 0usize;
    let mut stopword_hits = 0usize;
    let mut unique_words: HashSet<String> = HashSet::new();

    for w in text.split_whitespace() {
        word_count += 1;
        if COMMON_EN.iter().any(|&cw| w.eq_ignore_ascii_case(cw)) {
            stopword_hits += 1;
        }
        unique_words.insert(w.to_ascii_lowercase());
    }

    let lexical_diversity = if word_count > 0 {
        unique_words.len() as f32 / word_count as f32
    } else {
        0.0
    };

    let english_prose_ratio = if word_count > 0 {
        (stopword_hits as f32 / word_count as f32).min(0.35) / 0.35
    } else {
        0.0
    };

    let letter_density = (ascii_letters + spaces + punctuation) as f32 / total_chars as f32;

    let mut flags = Vec::new();
    if noise_ratio > max_noise {
        flags.push("high-symbol-or-encoding-noise".into());
    }
    if lexical_diversity < 0.25 && word_count > 20 {
        flags.push("repetitive-spam".into());
    }
    if english_prose_ratio < 0.15 {
        flags.push("low-english-sentence-structure".into());
    }
    if word_count < 12 {
        flags.push("fragmented-text".into());
    }

    let readability_score = (0.40 * letter_density
        + 0.35 * english_prose_ratio
        + 0.25 * lexical_diversity.min(0.8) / 0.8)
        .clamp(0.0, 1.0);

    let is_usable =
        readability_score >= min_readability && noise_ratio <= max_noise && word_count >= 12;

    UsabilityReport {
        readability_score,
        noise_ratio,
        is_usable,
        flags,
    }
}
