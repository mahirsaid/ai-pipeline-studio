use crate::loader::LoadedModelProfile;
use core_types::{
    AppError, DataRecord, GraphEdge, GraphNode, PipelineStage, Result, UniversalGraphPayload,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IngestionStrategy {
    /// Writes a LoRA / QLoRA instruction JSONL dataset and targets attention/MLP layers.
    LoraFineTuneDataset,
    /// Prepares a chunked pretraining corpus (.jsonl + document-delimited .txt).
    PretrainingCorpus,
    /// Formats Supervised Fine-Tuning (SFT) instruction/input/output & chat pairs (.jsonl).
    SupervisedFineTuning,
    /// Indexes approved records into token/chunk-aware context chunks for RAG injection (.json).
    RagContextInjection,
    /// Emits micro-batched API/Lambda envelopes + NDJSON event stream + manifest.
    StreamingMicrobatchApi,
}

#[derive(Debug, Clone, Serialize, Deserialize)]

pub struct IngestionOptions {
    pub chunk_tokens: usize,
    pub chunk_overlap_tokens: usize,
    pub microbatch_size: usize,
    pub sft_instruction_prefix: String,
}

impl Default for IngestionOptions {
    fn default() -> Self {
        Self {
            chunk_tokens: 512,
            chunk_overlap_tokens: 64,
            microbatch_size: 50,
            sft_instruction_prefix:
                "Provide an accurate technical summary or answer grounded in this verified source:"
                    .to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCrawlMap {
    pub target_layers: Vec<String>,
    pub total_target_params: u64,
    pub strategy: IngestionStrategy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestionOutcome {
    pub records_ingested: usize,
    pub output_artifact: Option<PathBuf>,
    pub crawl_map: ModelCrawlMap,
    #[serde(default)]
    pub chunks_written: usize,
    #[serde(default)]
    pub estimated_tokens: usize,
    #[serde(default)]
    pub microbatches_written: usize,
    #[serde(default)]
    pub secondary_artifacts: Vec<PathBuf>,
}
fn safe_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    if cleaned.trim().is_empty() {
        "model".to_string()
    } else {
        cleaned
    }
}

/// Fast dependency-free token count estimate (~4 chars or ~0.75 words per token).
pub fn estimate_tokens(text: &str) -> usize {
    let chars = text.chars().count();
    if chars == 0 {
        return 0;
    }
    let words = text.split_whitespace().count();
    let by_chars = chars.div_ceil(4);
    let by_words = (words * 4).div_ceil(3);
    by_chars.max(by_words).max(1)
}

/// Splits text into overlapping word-boundary chunks sized by approximate token count.
pub fn chunk_text_by_tokens(text: &str, max_tokens: usize, overlap_tokens: usize) -> Vec<String> {
    let max_tok = max_tokens.clamp(64, 8192);
    let overlap_tok = overlap_tokens.min(max_tok / 2);

    // Approximate ~0.75 words per token => words_per_chunk = max_tok * 3 / 4
    let words_per_chunk = ((max_tok * 3) / 4).max(32);
    let overlap_words = ((overlap_tok * 3) / 4).min(words_per_chunk / 2);

    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    if words.len() <= words_per_chunk {
        return vec![words.join(" ")];
    }

    let step = (words_per_chunk - overlap_words).max(1);
    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < words.len() {
        let end = (start + words_per_chunk).min(words.len());
        chunks.push(words[start..end].join(" "));
        if end >= words.len() {
            break;
        }
        start += step;
    }
    chunks
}

fn split_sft_pair(text: &str, prefix: &str, categories: &[String]) -> (String, String, String) {
    let trimmed = text.trim();
    if let Some(q_end) = trimmed.find('?') {
        let q_part = trimmed[..=q_end].trim();
        let rest = trimmed[q_end + 1..].trim();
        if q_part.len() >= 12 && q_part.len() <= 320 && rest.len() >= 24 {
            return (q_part.to_string(), String::new(), rest.to_string());
        }
    }
    let topic = categories.first().map(|s| s.as_str()).unwrap_or("general");
    let first_clause: String = trimmed
        .split_whitespace()
        .take(12)
        .collect::<Vec<_>>()
        .join(" ");
    let instruction = format!("{prefix} [{topic}]");
    let input = if first_clause.is_empty() {
        String::new()
    } else {
        format!("Topic hint: {first_clause}...")
    };
    (instruction, input, trimmed.to_string())
}

/// Crawls the model's internal tensor directory to find attention/MLP layers
/// where new knowledge/adapters attach cleanly.
pub fn crawl_model_target_layers(
    profile: &LoadedModelProfile,
    strategy: IngestionStrategy,
) -> ModelCrawlMap {
    let mut target_layers = Vec::new();
    let mut total_target_params = 0u64;

    for t in &profile.tensors {
        let lower = t.name.to_lowercase();
        let is_target = lower.contains("attn_q")
            || lower.contains("attn_v")
            || lower.contains("q_proj")
            || lower.contains("v_proj")
            || lower.contains("ffn_down")
            || lower.contains("down_proj")
            || (strategy == IngestionStrategy::PretrainingCorpus
                && (lower.contains("embd") || lower.contains("embed")));

        if is_target {
            total_target_params += t.shape.iter().product::<usize>() as u64;
            target_layers.push(t.name.clone());
        }
    }

    ModelCrawlMap {
        target_layers,
        total_target_params,
        strategy,
    }
}
pub fn build_model_target_graph(
    profile: &LoadedModelProfile,
    strategy: IngestionStrategy,
) -> UniversalGraphPayload {
    use std::collections::{HashMap, HashSet};

    let crawl = crawl_model_target_layers(profile, strategy);
    let mut nodes: Vec<GraphNode> = Vec::new();
    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut seen_nodes: HashSet<String> = HashSet::new();
    let mut degrees: HashMap<String, usize> = HashMap::new();

    let model_id = "model_root".to_string();
    seen_nodes.insert(model_id.clone());
    nodes.push(GraphNode {
        id: model_id.clone(),
        label: profile.model_name.clone(),
        kind: "model".to_string(),
        group: "root".to_string(),
        file_path: Some(profile.path.to_string_lossy().into_owned()),
        line: None,
        weight: 10,
        has_error: false,
        detail: format!(
            "{} ({}) | {} total tensors | {} target params",
            profile.model_name,
            profile.architecture,
            profile.tensor_count,
            crawl.total_target_params
        ),
    });

    let tensor_lookup: HashMap<&str, (&[usize], &str)> = profile
        .tensors
        .iter()
        .map(|t| (t.name.as_str(), (t.shape.as_slice(), t.dtype.as_str())))
        .collect();

    let max_tensor_nodes = 150usize;
    for (idx, t_name) in crawl
        .target_layers
        .iter()
        .take(max_tensor_nodes)
        .enumerate()
    {
        let lower = t_name.to_lowercase();
        let (role_id, role_label, role_group) =
            if lower.contains("attn") || lower.contains("q_proj") || lower.contains("v_proj") {
                ("role:attention", "Attention Projections (Q/V)", "attention")
            } else if lower.contains("ffn") || lower.contains("down_proj") {
                ("role:mlp", "MLP / FFN Down Projections", "mlp")
            } else {
                ("role:embedding", "Embeddings", "embedding")
            };

        if seen_nodes.insert(role_id.to_string()) {
            nodes.push(GraphNode {
                id: role_id.to_string(),
                label: role_label.to_string(),
                kind: "role".to_string(),
                group: role_group.to_string(),
                file_path: None,
                line: None,
                weight: 4,
                has_error: false,
                detail: format!("{role_label} ({:?})", strategy),
            });
            edges.push(GraphEdge {
                source: model_id.clone(),
                target: role_id.to_string(),
                relation: "targets".to_string(),
            });
            *degrees.entry(model_id.clone()).or_insert(0) += 1;
            *degrees.entry(role_id.to_string()).or_insert(0) += 1;
        }

        let block_num = lower
            .find("blk.")
            .or_else(|| lower.find("layers."))
            .and_then(|pos| lower[pos..].split('.').nth(1))
            .and_then(|s| s.parse::<usize>().ok());

        let parent_id = if let Some(b) = block_num {
            let bid = format!("blk:{b}");
            if seen_nodes.insert(bid.clone()) {
                nodes.push(GraphNode {
                    id: bid.clone(),
                    label: format!("Block {b}"),
                    kind: "block".to_string(),
                    group: "block".to_string(),
                    file_path: None,
                    line: Some(b),
                    weight: 2,
                    has_error: false,
                    detail: format!("Transformer Layer Block {b}"),
                });
                edges.push(GraphEdge {
                    source: model_id.clone(),
                    target: bid.clone(),
                    relation: "layer".to_string(),
                });
                *degrees.entry(model_id.clone()).or_insert(0) += 1;
                *degrees.entry(bid.clone()).or_insert(0) += 1;
            }
            bid
        } else {
            model_id.clone()
        };

        let tid = format!("tensor:{idx}");
        let (shape_str, dtype_str, params) = tensor_lookup
            .get(t_name.as_str())
            .map(|(sh, dt)| {
                let p = sh.iter().product::<usize>() as u64;
                (format!("{sh:?}"), (*dt).to_string(), p)
            })
            .unwrap_or_else(|| ("[]".to_string(), "unknown".to_string(), 0));

        nodes.push(GraphNode {
            id: tid.clone(),
            label: t_name.clone(),
            kind: "tensor".to_string(),
            group: role_group.to_string(),
            file_path: None,
            line: block_num,
            weight: 1,
            has_error: false,
            detail: format!("{t_name} | shape={shape_str} | dtype={dtype_str} | params={params}"),
        });
        edges.push(GraphEdge {
            source: role_id.to_string(),
            target: tid.clone(),
            relation: "role_member".to_string(),
        });
        edges.push(GraphEdge {
            source: parent_id.clone(),
            target: tid.clone(),
            relation: "contains_tensor".to_string(),
        });
        *degrees.entry(role_id.to_string()).or_insert(0) += 1;
        *degrees.entry(parent_id).or_insert(0) += 1;
        *degrees.entry(tid).or_insert(0) += 2;
    }

    for n in &mut nodes {
        n.weight = degrees.get(&n.id).copied().unwrap_or(1).max(1);
    }

    let summary = format!(
        "Model Target Graph — {} target layers ({} shown), {} total target params ({:?}).",
        crawl.target_layers.len(),
        crawl.target_layers.len().min(max_tensor_nodes),
        crawl.total_target_params,
        strategy
    );

    UniversalGraphPayload {
        domain: "model_layers".to_string(),
        title: format!("Model Target Layers: {}", profile.model_name),
        nodes,
        edges,
        roadblocks: Vec::new(),
        summary,
    }
}
pub fn ingest_approved_records(
    profile: &LoadedModelProfile,
    records: &[DataRecord],
    strategy: IngestionStrategy,
    work_dir: impl AsRef<Path>,
) -> Result<IngestionOutcome> {
    ingest_approved_records_with_options(
        profile,
        records,
        strategy,
        work_dir,
        &IngestionOptions::default(),
    )
}

/// Prepares and connects approved DataRecords to the loaded model via the chosen strategy.
pub fn ingest_approved_records_with_options(
    profile: &LoadedModelProfile,
    records: &[DataRecord],
    strategy: IngestionStrategy,
    work_dir: impl AsRef<Path>,
    options: &IngestionOptions,
) -> Result<IngestionOutcome> {
    let approved: Vec<&DataRecord> = records
        .iter()
        .filter(|r| r.stage == PipelineStage::ApprovedForIngestion && r.usability.is_usable)
        .collect();

    if approved.is_empty() {
        return Err(AppError::Model(
            "No approved usable records available for model ingestion".into(),
        ));
    }

    let crawl_map = crawl_model_target_layers(profile, strategy);

    std::fs::create_dir_all(work_dir.as_ref())?;
    let base_name = safe_filename(&profile.model_name);

    let mut chunks_written = 0usize;
    let mut estimated_tokens = 0usize;
    let mut microbatches_written = 0usize;
    let mut secondary_artifacts = Vec::new();

    let worker_threads = crate::hardware::global_monitor().pipeline_worker_threads();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(worker_threads)
        .build()
        .map_err(|e| AppError::Model(format!("Failed to build ingestion thread pool: {e}")))?;

    let artifact_path = match strategy {
        IngestionStrategy::LoraFineTuneDataset => {
            let path = work_dir
                .as_ref()
                .join(format!("{base_name}_lora_train.jsonl"));
            let prepared: Vec<(usize, String)> = pool.install(|| {
                approved
                    .par_iter()
                    .map(|rec| {
                        let text = rec.cleaned_content.as_deref().unwrap_or(&rec.raw_content);
                        let toks = estimate_tokens(text);
                        let row = serde_json::json!({
                            "source": rec.source_uri,
                            "categories": rec.categories,
                            "estimated_tokens": toks,
                            "text": text,
                        });
                        Ok((toks, row.to_string()))
                    })
                    .collect::<Result<Vec<_>>>()
            })?;

            let mut file = BufWriter::with_capacity(256 * 1024, std::fs::File::create(&path)?);
            for (toks, line) in prepared {
                estimated_tokens += toks;
                chunks_written += 1;
                writeln!(file, "{line}")?;
            }
            file.flush()?;
            Some(path)
        }

        IngestionStrategy::PretrainingCorpus => {
            let jsonl_path = work_dir
                .as_ref()
                .join(format!("{base_name}_pretrain_corpus.jsonl"));
            let txt_path = work_dir
                .as_ref()
                .join(format!("{base_name}_pretrain_raw.txt"));

            let prepared: Vec<(usize, String, String)> = pool.install(|| {
                approved
                    .par_iter()
                    .flat_map_iter(|rec| {
                        let text = rec.cleaned_content.as_deref().unwrap_or(&rec.raw_content);
                        let chunks = chunk_text_by_tokens(
                            text,
                            options.chunk_tokens,
                            options.chunk_overlap_tokens,
                        );
                        chunks.into_iter().enumerate().map(move |(cidx, chunk)| {
                            let toks = estimate_tokens(&chunk);
                            let row = serde_json::json!({
                                "id": rec.id,
                                "chunk_index": cidx,
                                "source": rec.source_uri,
                                "categories": rec.categories,
                                "estimated_tokens": toks,
                                "text": chunk,
                            });
                            (toks, row.to_string(), chunk)
                        })
                    })
                    .collect()
            });

            let mut jsonl_file =
                BufWriter::with_capacity(256 * 1024, std::fs::File::create(&jsonl_path)?);
            let mut txt_file =
                BufWriter::with_capacity(256 * 1024, std::fs::File::create(&txt_path)?);
            for (toks, json_line, chunk) in prepared {
                estimated_tokens += toks;
                chunks_written += 1;
                writeln!(jsonl_file, "{json_line}")?;
                writeln!(txt_file, "{chunk}\n<|endoftext|>")?;
            }
            jsonl_file.flush()?;
            txt_file.flush()?;
            secondary_artifacts.push(txt_path);
            Some(jsonl_path)
        }

        IngestionStrategy::SupervisedFineTuning => {
            let path = work_dir
                .as_ref()
                .join(format!("{base_name}_sft_pairs.jsonl"));

            let prepared: Vec<(usize, String)> = pool.install(|| {
                approved
                    .par_iter()
                    .flat_map_iter(|rec| {
                        let text = rec.cleaned_content.as_deref().unwrap_or(&rec.raw_content);
                        let chunks = chunk_text_by_tokens(
                            text,
                            options.chunk_tokens,
                            options.chunk_overlap_tokens,
                        );
                        chunks.into_iter().map(move |chunk| {
                            let (instruction, input, output) = split_sft_pair(
                                &chunk,
                                &options.sft_instruction_prefix,
                                &rec.categories,
                            );
                            let toks = estimate_tokens(&instruction)
                                + estimate_tokens(&input)
                                + estimate_tokens(&output);
                            let user_msg = if input.is_empty() {
                                instruction.clone()
                            } else {
                                format!("{instruction}\n{input}")
                            };
                            let row = serde_json::json!({
                                "source": rec.source_uri,
                                "categories": rec.categories,
                                "instruction": instruction,
                                "input": input,
                                "output": output,
                                "messages": [
                                    { "role": "user", "content": user_msg },
                                    { "role": "assistant", "content": output }
                                ],
                                "estimated_tokens": toks,
                            });
                            (toks, row.to_string())
                        })
                    })
                    .collect()
            });

            let mut file = BufWriter::with_capacity(256 * 1024, std::fs::File::create(&path)?);
            for (toks, line) in prepared {
                estimated_tokens += toks;
                chunks_written += 1;
                writeln!(file, "{line}")?;
            }
            file.flush()?;
            Some(path)
        }

        IngestionStrategy::RagContextInjection => {
            let path = work_dir
                .as_ref()
                .join(format!("{base_name}_rag_context.json"));

            let prepared: Vec<(usize, serde_json::Value)> = pool.install(|| {
                approved
                    .par_iter()
                    .flat_map_iter(|r| {
                        let text = r.cleaned_content.as_deref().unwrap_or(&r.raw_content);
                        let parts = chunk_text_by_tokens(
                            text,
                            options.chunk_tokens,
                            options.chunk_overlap_tokens,
                        );
                        let total_parts = parts.len();
                        parts.into_iter().enumerate().map(move |(cidx, chunk)| {
                            let toks = estimate_tokens(&chunk);
                            let val = serde_json::json!({
                                "id": r.id,
                                "chunk_index": cidx,
                                "total_chunks": total_parts,
                                "uri": r.source_uri,
                                "categories": r.categories,
                                "estimated_tokens": toks,
                                "content": chunk,
                            });
                            (toks, val)
                        })
                    })
                    .collect()
            });

            let mut chunks_json = Vec::with_capacity(prepared.len());
            for (toks, val) in prepared {
                estimated_tokens += toks;
                chunks_written += 1;
                chunks_json.push(val);
            }

            let file = BufWriter::with_capacity(256 * 1024, std::fs::File::create(&path)?);
            serde_json::to_writer_pretty(file, &chunks_json)
                .map_err(|e| AppError::Model(e.to_string()))?;
            Some(path)
        }

        IngestionStrategy::StreamingMicrobatchApi => {
            let batch_size = options.microbatch_size.clamp(1, 1000);
            let stream_dir = work_dir
                .as_ref()
                .join(format!("{base_name}_stream_microbatches"));
            std::fs::create_dir_all(&stream_dir)?;

            let ndjson_path = work_dir
                .as_ref()
                .join(format!("{base_name}_stream_events.ndjson"));
            let manifest_path = work_dir
                .as_ref()
                .join(format!("{base_name}_stream_manifest.json"));

            let mut ndjson_file =
                BufWriter::with_capacity(256 * 1024, std::fs::File::create(&ndjson_path)?);
            let mut batch_files = Vec::new();

            for (seq, chunk_slice) in approved.chunks(batch_size).enumerate() {
                microbatches_written += 1;
                let prepared: Vec<(usize, serde_json::Value, String)> = pool.install(|| {
                    chunk_slice
                        .par_iter()
                        .map(|rec| {
                            let text = rec.cleaned_content.as_deref().unwrap_or(&rec.raw_content);
                            let toks = estimate_tokens(text);
                            let ev = serde_json::json!({
                                "event_type": "record.ingested",
                                "batch_seq": seq + 1,
                                "record_id": rec.id,
                                "source_uri": rec.source_uri,
                                "categories": rec.categories,
                                "readability": rec.usability.readability_score,
                                "estimated_tokens": toks,
                                "payload": text,
                            });
                            let line = ev.to_string();
                            (toks, ev, line)
                        })
                        .collect()
                });

                let mut batch_tokens = 0usize;
                let mut events = Vec::with_capacity(prepared.len());
                for (toks, ev, line) in prepared {
                    batch_tokens += toks;
                    estimated_tokens += toks;
                    chunks_written += 1;
                    writeln!(ndjson_file, "{line}")?;
                    events.push(ev);
                }

                let envelope = serde_json::json!({
                    "mode": "batch+stream",
                    "lambda_compatible": true,
                    "batch_sequence": seq + 1,
                    "record_count": events.len(),
                    "estimated_tokens": batch_tokens,
                    "records": events,
                });
                let batch_path = stream_dir.join(format!("batch_{:04}.json", seq + 1));
                let batch_file =
                    BufWriter::with_capacity(128 * 1024, std::fs::File::create(&batch_path)?);
                serde_json::to_writer_pretty(batch_file, &envelope)
                    .map_err(|e| AppError::Model(e.to_string()))?;
                batch_files.push(batch_path.to_string_lossy().into_owned());
                secondary_artifacts.push(batch_path);
            }
            ndjson_file.flush()?;

            let manifest = serde_json::json!({
                "model_name": profile.model_name,
                "mode": "Streaming / Microbatching / API / Lambda (batch + stream)",
                "microbatch_size": batch_size,
                "microbatches_written": microbatches_written,
                "records_ingested": approved.len(),
                "estimated_tokens": estimated_tokens,
                "ndjson_stream_path": ndjson_path,
                "batch_files": batch_files,
            });
            std::fs::write(
                &manifest_path,
                serde_json::to_vec_pretty(&manifest).map_err(|e| AppError::Model(e.to_string()))?,
            )?;
            secondary_artifacts.insert(0, ndjson_path);
            Some(manifest_path)
        }
    };

    Ok(IngestionOutcome {
        records_ingested: approved.len(),
        output_artifact: artifact_path,
        crawl_map,
        chunks_written,
        estimated_tokens,
        microbatches_written,
        secondary_artifacts,
    })
}
