use crate::loader::LoadedModelProfile;
use core_types::{ModelEvaluation, ModelFormat, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Scans float tensors in Safetensors files for IEEE-754 NaN/Inf corruption.
/// Streams in 4 MiB buffers to stay memory-safe on large models.
pub fn check_model_integrity(profile: &LoadedModelProfile) -> Result<(bool, usize)> {
    if profile.tensor_count == 0 && profile.format != ModelFormat::Onnx {
        return Ok((false, 0));
    }
    if profile.format != ModelFormat::Safetensors {
        // GGUF header already validated by candle-core magic + metadata parse;
        // quantized block integrity is verified by runtime load.
        return Ok((true, 0));
    }

    let mut file = File::open(&profile.path)?;
    let mut bad_tensors = 0usize;

    for t in &profile.tensors {
        let elem_bytes = match t.dtype.as_str() {
            "F32" => 4usize,
            "F16" | "BF16" => 2usize,
            _ => continue,
        };
        let total_elems: usize = t.shape.iter().product();
        let total_bytes = total_elems.saturating_mul(elem_bytes);
        if total_bytes == 0 {
            continue;
        }

        file.seek(SeekFrom::Start(t.byte_offset))?;
        let mut remaining = total_bytes;
        let mut buf = vec![0u8; remaining.min(4 * 1024 * 1024)];
        let mut found_nan = false;

        while remaining > 0 {
            let to_read = remaining.min(buf.len());
            file.read_exact(&mut buf[..to_read])?;
            let slice = &buf[..to_read];

            found_nan = match elem_bytes {
                4 => slice.as_chunks::<4>().0.iter().any(|c| {
                    let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                    !v.is_finite()
                }),
                2 if t.dtype == "F16" => slice.as_chunks::<2>().0.iter().any(|c| {
                    let bits = u16::from_le_bytes([c[0], c[1]]);
                    (bits & 0x7C00) == 0x7C00 // IEEE-754 F16 NaN or Inf
                }),
                2 => slice.as_chunks::<2>().0.iter().any(|c| {
                    let bits = u16::from_le_bytes([c[0], c[1]]);
                    (bits & 0x7F80) == 0x7F80 // BF16 NaN or Inf
                }),
                _ => false,
            };

            if found_nan {
                break;
            }
            remaining -= to_read;
        }

        if found_nan {
            bad_tensors += 1;
        }
    }

    Ok((bad_tensors == 0, bad_tensors))
}

/// Computes Perplexity = exp(-1/N * sum(log_probs)).
/// Lower perplexity indicates stronger predictive accuracy.
pub fn compute_perplexity(token_logprobs: &[f64]) -> f64 {
    if token_logprobs.is_empty() {
        return f64::INFINITY;
    }
    let mean_nll = -token_logprobs.iter().sum::<f64>() / (token_logprobs.len() as f64);
    mean_nll.exp()
}

/// Computes KL-Divergence D_KL(P || Q) over normalized output token probability distributions
/// to measure model drift / catastrophic forgetting after ingestion.
pub fn compute_kl_divergence(p_probs: &[f64], q_probs: &[f64]) -> f64 {
    if p_probs.len() != q_probs.len() || p_probs.is_empty() {
        return f64::INFINITY;
    }
    const EPS: f64 = 1e-12;
    let sum_p: f64 = p_probs.iter().sum::<f64>().max(EPS);
    let sum_q: f64 = q_probs.iter().sum::<f64>().max(EPS);

    p_probs
        .iter()
        .zip(q_probs.iter())
        .map(|(&p_raw, &q_raw)| {
            let p = (p_raw / sum_p).max(EPS);
            let q = (q_raw / sum_q).max(EPS);
            p * (p / q).ln()
        })
        .sum::<f64>()
        .max(0.0)
}

/// Evaluates model health and computes the factual -10.0 .. +10.0 intelligence delta
/// from baseline (before) vs post-ingestion validation logprobs and logit drift.
pub fn evaluate_model(
    profile: &LoadedModelProfile,
    before_logprobs: &[f64],
    after_logprobs: &[f64],
    baseline_probs: &[f64],
    post_probs: &[f64],
) -> Result<ModelEvaluation> {
    let (integrity_ok, nan_tensor_count) = check_model_integrity(profile)?;
    let ppl_before = compute_perplexity(before_logprobs);
    let ppl_after = compute_perplexity(after_logprobs);
    let kl_div = compute_kl_divergence(baseline_probs, post_probs);

    let score = if !integrity_ok
        || !ppl_after.is_finite()
        || !ppl_before.is_finite()
        || ppl_before <= 0.0
    {
        -10.0
    } else {
        // Relative perplexity reduction: positive = model became more accurate.
        let rel_gain = (ppl_before - ppl_after) / ppl_before;
        // Penalize severe general-knowledge drift (catastrophic forgetting) if KL > 0.35.
        let forgetting_penalty = (kl_div - 0.35).max(0.0) * 4.0;
        let raw = (rel_gain * 20.0) - forgetting_penalty;
        (raw.tanh() * 10.0) as f32
    };

    let summary = if !integrity_ok {
        format!("CORRUPT: Detected {nan_tensor_count} NaN/Inf tensor(s); model unsafe for use.")
    } else if score > 0.25 {
        format!(
            "Healthy gain (+{score:.2}): Perplexity improved from {ppl_before:.2} to {ppl_after:.2} (KL drift {kl_div:.4})."
        )
    } else if score < -0.25 {
        format!(
            "Degraded ({score:.2}): Perplexity/drift worsened ({ppl_before:.2} -> {ppl_after:.2}, KL {kl_div:.4})."
        )
    } else {
        format!(
            "Neutral ({score:.2}): Minimal change ({ppl_before:.2} -> {ppl_after:.2}, KL {kl_div:.4})."
        )
    };

    Ok(ModelEvaluation {
        integrity_ok,
        nan_tensor_count,
        perplexity_before: ppl_before,
        perplexity_after: ppl_after,
        kl_divergence: kl_div,
        intelligence_delta_score: score,
        summary,
    })
}
