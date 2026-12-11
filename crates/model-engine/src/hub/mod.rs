use crate::hardware::{match_model_fit, SystemCapability};
use core_types::{AppError, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubModelSummary {
    pub source: String,
    pub id: String,
    pub author: String,
    pub downloads: u64,
    pub likes: u64,
    pub tags: Vec<String>,
    pub summary: String,
    #[serde(default)]
    pub has_verified_models: bool,
    #[serde(default)]
    pub verified_file_count: usize,
    #[serde(default)]
    pub preloaded_files: Vec<HubModelFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubModelFile {
    pub source: String,
    pub repo_id: String,
    pub filename: String,
    pub download_url: String,
    pub size_bytes: u64,
    pub fit_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubDownloadProgress {
    pub filename: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub progress_pct: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalModelEntry {
    pub filename: String,
    pub folder: String,
    pub path: String,
    pub size_bytes: u64,
    pub format: String,
}

#[derive(Deserialize)]
struct HfModelItem {
    id: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    pipeline_tag: Option<String>,
}

#[derive(Deserialize)]
struct HfLfs {
    size: Option<u64>,
}

#[derive(Deserialize)]
struct HfSibling {
    rfilename: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    lfs: Option<HfLfs>,
}

#[derive(Deserialize)]
struct HfModelDetails {
    #[serde(default)]
    siblings: Vec<HfSibling>,
}

#[derive(Deserialize)]
struct OciLayer {
    #[serde(rename = "mediaType")]
    media_type: String,
    digest: String,
    size: u64,
}

#[derive(Deserialize)]
struct OciManifest {
    #[serde(default)]
    layers: Vec<OciLayer>,
}

#[derive(Deserialize)]
struct GhSearchResp {
    #[serde(default)]
    items: Vec<GhRepoItem>,
}

#[derive(Deserialize)]
struct GhRepoItem {
    full_name: String,
    #[serde(default)]
    default_branch: String,
    #[serde(default)]
    stargazers_count: u64,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize)]
struct GhReleaseAssetItem {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Deserialize)]
struct GhReleaseItem {
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhReleaseAssetItem>,
}

#[derive(Deserialize)]
struct GhTreeEntry {
    path: String,
    #[serde(rename = "type")]
    entry_type: String,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Deserialize)]
struct GhTreeResp {
    #[serde(default)]
    tree: Vec<GhTreeEntry>,
}

fn build_client() -> Result<Client> {
    Client::builder()
        .user_agent("ai-pipeline-studio/0.1")
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| AppError::Model(format!("HTTP client error: {e}")))
}

fn format_reqwest_err(prefix: &str, err: &reqwest::Error) -> AppError {
    let mut chain = vec![err.to_string()];
    let mut src: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(err);
    while let Some(s) = src {
        chain.push(s.to_string());
        src = s.source();
    }
    AppError::Model(format!("{prefix}: {}", chain.join(" -> ")))
}
fn is_accepted_model_ext(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with(".gguf") || lower.ends_with(".safetensors") || lower.ends_with(".onnx")
}

fn sanitize_windows_component(raw: &str) -> Result<String> {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(raw)
        .trim();
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == ' ').to_string();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(AppError::Security("Invalid model path component".into()));
    }
    Ok(trimmed)
}

fn validate_repo_id(repo_id: &str) -> Result<&str> {
    let trimmed = repo_id.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('\\')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':'))
    {
        return Err(AppError::Security(format!(
            "Invalid repository identifier: '{repo_id}'"
        )));
    }
    Ok(trimmed)
}

pub async fn search_huggingface_models(
    query: &str,
    format_filter: &str,
    limit: usize,
) -> Result<Vec<HubModelSummary>> {
    let client = build_client()?;
    let lim = limit.clamp(1, 40).to_string();
    let mut params: Vec<(&str, String)> = vec![
        ("sort", "downloads".to_string()),
        ("direction", "-1".to_string()),
        ("limit", lim),
    ];
    let q = query.trim();
    if !q.is_empty() {
        params.push(("search", q.to_string()));
    }
    let fmt = format_filter.trim().to_lowercase();
    if matches!(fmt.as_str(), "gguf" | "safetensors" | "onnx") {
        params.push(("filter", fmt));
    }

   let resp = client
        .get("https://huggingface.co/api/models")
        .query(&params)
        .send()
        .await
        .map_err(|e| format_reqwest_err("Hugging Face search error", &e))?
        .error_for_status()
        .map_err(|e| AppError::Model(format!("Hugging Face HTTP error: {e}")))?;
    let items: Vec<HfModelItem> = resp
        .json()
        .await
        .map_err(|e| AppError::Model(format!("Invalid Hugging Face JSON: {e}")))?;

    Ok(items
        .into_iter()
        .map(|m| {
            let author = m.id.split('/').next().unwrap_or("hf").to_string();
            let summary = m.pipeline_tag.unwrap_or_else(|| "open-weights".to_string());
            HubModelSummary {
                source: "huggingface".to_string(),
                id: m.id,
                author,
                downloads: m.downloads,
                likes: m.likes,
                tags: m.tags.into_iter().take(6).collect(),
                summary,
                has_verified_models: true,
                verified_file_count: 0,
                preloaded_files: Vec::new(),
            }
        })
        .collect())
}

pub async fn list_huggingface_files(
    repo_id: &str,
    cap: &SystemCapability,
) -> Result<Vec<HubModelFile>> {
    let repo = validate_repo_id(repo_id)?;
    let client = build_client()?;
    let url = format!("https://huggingface.co/api/models/{repo}?blobs=true");

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::Model(format!("Hugging Face files error: {e}")))?;
    if matches!(resp.status().as_u16(), 401 | 403) {
        return Err(AppError::Model(format!(
            "Hugging Face repository '{repo}' is gated or requires authorization (HTTP {}). Choose a public ungated model (e.g., Qwen2.5, Mistral, Phi, or community GGUF quantizations).",
            resp.status().as_u16()
        )));
    }
    if resp.status().as_u16() == 404 {
        return Err(AppError::Model(format!(
            "Hugging Face repository '{repo}' was not found (HTTP 404)."
        )));
    }
    let resp = resp
        .error_for_status()
        .map_err(|e| AppError::Model(format!("Hugging Face HTTP error: {e}")))?;
    let details: HfModelDetails = resp
        .json()
        .await
        .map_err(|e| AppError::Model(format!("Invalid Hugging Face model JSON: {e}")))?;

    let mut files = Vec::new();
    for sib in details.siblings {
        if !is_accepted_model_ext(&sib.rfilename) {
            continue;
        }
        let size_bytes = sib
            .lfs
            .as_ref()
            .and_then(|l| l.size)
            .or(sib.size)
            .unwrap_or(0);
        let size_gb = size_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
        let fit_label = if size_bytes > 0 {
            match_model_fit(cap, size_gb, false).to_string()
        } else {
            "Size unknown".to_string()
        };

        files.push(HubModelFile {
            source: "huggingface".to_string(),
            repo_id: repo.to_string(),
            filename: sib.rfilename.clone(),
            download_url: format!(
                "https://huggingface.co/{repo}/resolve/main/{}?download=true",
                sib.rfilename
            ),
            size_bytes,
            fit_label,
        });
    }

    files.sort_by_key(|f| f.size_bytes);
    Ok(files)
}

fn extract_ollama_library_hrefs(html: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let marker = "href=\"/library/";
    let mut rest = html;

    while let Some(idx) = rest.find(marker) {
        let after = &rest[idx + marker.len()..];
        let Some(end) = after.find('"') else {
            break;
        };
        let slug = after[..end].trim();
        rest = &after[end..];

        if slug.is_empty() || slug.contains('/') || slug.contains('?') || slug.contains('#') {
            continue;
        }
        if slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
            && seen.insert(slug.to_string())
        {
            out.push(slug.to_string());
        }
    }
    out
}

pub async fn search_ollama_models(query: &str, limit: usize) -> Result<Vec<HubModelSummary>> {
    let client = build_client()?;
    let q = query.trim();
    let base_ref = q.split(':').next().unwrap_or("").trim();

    let resp = if base_ref.is_empty() {
        client.get("https://ollama.com/library").send().await
    } else {
        client
            .get("https://ollama.com/search")
            .query(&[("q", base_ref)])
            .send()
            .await
    }
    .map_err(|e| AppError::Model(format!("Ollama search error: {e}")))?
    .error_for_status()
    .map_err(|e| AppError::Model(format!("Ollama HTTP error: {e}")))?;

    let html = resp
        .text()
        .await
        .map_err(|e| AppError::Model(format!("Failed reading Ollama response: {e}")))?;

    let mut slugs = extract_ollama_library_hrefs(&html);
    if !q.is_empty() && q.contains(':') && !slugs.iter().any(|s| s.eq_ignore_ascii_case(q)) {
        slugs.insert(0, q.to_string());
    }

    Ok(slugs
        .into_iter()
        .take(limit.clamp(1, 30))
        .map(|id| HubModelSummary {
            source: "ollama".to_string(),
            id: id.clone(),
            author: "ollama.com".to_string(),
            downloads: 0,
            likes: 0,
            tags: vec!["gguf".to_string(), "ollama-live".to_string()],
            summary: format!("Live Ollama library model ({id}) — click View Models to fetch tags"),
            has_verified_models: true,
            verified_file_count: 0,
            preloaded_files: Vec::new(),
        })
        .collect())
}

async fn fetch_ollama_manifest_file(
    client: &Client,
    namespace: &str,
    name: &str,
    tag: &str,
    cap: &SystemCapability,
) -> Option<HubModelFile> {
    let manifest_url = format!("https://registry.ollama.ai/v2/{namespace}/{name}/manifests/{tag}");
    let resp = client
        .get(&manifest_url)
        .header(
            "Accept",
            "application/vnd.docker.distribution.manifest.v2+json",
        )
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;

    let manifest: OciManifest = resp.json().await.ok()?;
    for layer in manifest.layers {
        if layer.media_type == "application/vnd.ollama.image.model" {
            let safe_name = sanitize_windows_component(&format!("{name}-{tag}.gguf")).ok()?;
            let size_gb = layer.size as f32 / (1024.0 * 1024.0 * 1024.0);
            return Some(HubModelFile {
                source: "ollama".to_string(),
                repo_id: format!("{name}:{tag}"),
                filename: safe_name,
                download_url: format!(
                    "https://registry.ollama.ai/v2/{namespace}/{name}/blobs/{}",
                    layer.digest
                ),
                size_bytes: layer.size,
                fit_label: match_model_fit(cap, size_gb, false).to_string(),
            });
        }
    }
    None
}

pub async fn resolve_ollama_files(
    model_ref: &str,
    cap: &SystemCapability,
) -> Result<Vec<HubModelFile>> {
    let trimmed = validate_repo_id(model_ref)?;
    let client = build_client()?;

    if let Some((repo_part, tag)) = trimmed.split_once(':').filter(|(_, t)| !t.is_empty()) {
        let (namespace, name) = match repo_part.split_once('/') {
            Some((ns, n)) if !ns.is_empty() && !n.is_empty() => (ns, n),
            _ => ("library", repo_part),
        };
        let file = fetch_ollama_manifest_file(&client, namespace, name, tag, cap)
            .await
            .ok_or_else(|| {
                AppError::Model(format!(
                    "No GGUF model found in Ollama registry for '{trimmed}'."
                ))
            })?;
        return Ok(vec![file]);
    }

    let (namespace, name) = match trimmed.split_once('/') {
        Some((ns, n)) if !ns.is_empty() && !n.is_empty() => (ns, n),
        _ => ("library", trimmed),
    };

    let mut candidate_tags: Vec<String> = Vec::new();
    let tags_url = format!("https://ollama.com/{namespace}/{name}/tags");
    if let Ok(resp) = client.get(&tags_url).send().await {
        if let Ok(html) = resp.text().await {
            let prefix = format!("{name}:");
            for slug in extract_ollama_library_hrefs(&html) {
                if let Some(tag) = slug.strip_prefix(&prefix) {
                    if !tag.is_empty() && !candidate_tags.iter().any(|t| t == tag) {
                        candidate_tags.push(tag.to_string());
                    }
                }
            }
        }
    }
    if candidate_tags.is_empty() {
        candidate_tags.push("latest".to_string());
    }

    let mut files = Vec::new();
    for tag in candidate_tags.into_iter().take(6) {
        if let Some(f) = fetch_ollama_manifest_file(&client, namespace, name, &tag, cap).await {
            files.push(f);
        }
    }

    if files.is_empty() {
        return Err(AppError::Model(format!(
            "Could not resolve any downloadable GGUF tags for Ollama model '{trimmed}'."
        )));
    }
    files.sort_by_key(|f| f.size_bytes);
    Ok(files)
}

async fn crawl_github_repo_models(
    client: &Client,
    repo_full_name: &str,
    default_branch: &str,
    format_filter: &str,
    cap: &SystemCapability,
) -> Vec<HubModelFile> {
    let mut found = Vec::new();
    let mut seen_urls = BTreeSet::new();
    let fmt = format_filter.trim().to_lowercase();
    let matches_filter = |name: &str| {
        if !is_accepted_model_ext(name) {
            return false;
        }
        match fmt.as_str() {
            "gguf" => name.to_lowercase().ends_with(".gguf"),
            "safetensors" => name.to_lowercase().ends_with(".safetensors"),
            "onnx" => name.to_lowercase().ends_with(".onnx"),
            _ => true,
        }
    };

    // 1. Check GitHub Releases first (only accepted model extensions)
    let rel_url = format!("https://api.github.com/repos/{repo_full_name}/releases?per_page=3");
    if let Ok(resp) = client.get(&rel_url).send().await {
        if let Ok(releases) = resp.json::<Vec<GhReleaseItem>>().await {
            for rel in releases.into_iter().filter(|r| !r.draft) {
                for a in rel.assets {
                    if matches_filter(&a.name) && seen_urls.insert(a.browser_download_url.clone()) {
                        let size_gb = a.size as f32 / (1024.0 * 1024.0 * 1024.0);
                        found.push(HubModelFile {
                            source: "github".to_string(),
                            repo_id: repo_full_name.to_string(),
                            filename: a.name,
                            download_url: a.browser_download_url,
                            size_bytes: a.size,
                            fit_label: if a.size > 0 {
                                match_model_fit(cap, size_gb, false).to_string()
                            } else {
                                "Size unknown".to_string()
                            },
                        });
                    }
                }
            }
        }
    }

    // 2. Crawl repo tree behind the scenes if releases didn't already list model files
    if found.is_empty() && !default_branch.is_empty() {
        let tree_url = format!(
            "https://api.github.com/repos/{repo_full_name}/git/trees/{default_branch}?recursive=1"
        );
        if let Ok(resp) = client.get(&tree_url).send().await {
            if let Ok(tree) = resp.json::<GhTreeResp>().await {
                for entry in tree.tree {
                    if entry.entry_type != "blob" || !matches_filter(&entry.path) {
                        continue;
                    }
                    let raw_url = format!(
                        "https://raw.githubusercontent.com/{repo_full_name}/{default_branch}/{}",
                        entry.path
                    );
                    if seen_urls.insert(raw_url.clone()) {
                        let size_bytes = entry.size.unwrap_or(0);
                        let size_gb = size_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
                        found.push(HubModelFile {
                            source: "github".to_string(),
                            repo_id: repo_full_name.to_string(),
                            filename: entry.path,
                            download_url: raw_url,
                            size_bytes,
                            fit_label: if size_bytes > 0 {
                                match_model_fit(cap, size_gb, false).to_string()
                            } else {
                                "Size unknown".to_string()
                            },
                        });
                    }
                }
            }
        }
    }

    found.sort_by_key(|f| f.size_bytes);
    found
}

pub async fn search_github_models(
    query: &str,
    format_filter: &str,
    cap: &SystemCapability,
    limit: usize,
) -> Result<Vec<HubModelSummary>> {
    let client = build_client()?;
    let q_clean = query.trim();
    let ext_hint = match format_filter.trim().to_lowercase().as_str() {
        "gguf" => "gguf",
        "safetensors" => "safetensors",
        "onnx" => "onnx",
        _ => "gguf OR safetensors OR onnx",
    };
    let search_q = if q_clean.is_empty() {
        format!("model ({ext_hint})")
    } else {
        format!("{q_clean} ({ext_hint})")
    };

    let resp = client
        .get("https://api.github.com/search/repositories")
        .query(&[
            ("q", search_q),
            ("sort", "stars".to_string()),
            ("order", "desc".to_string()),
            ("per_page", limit.clamp(1, 10).to_string()),
        ])
        .send()
        .await
        .map_err(|e| AppError::Model(format!("GitHub search error: {e}")))?;
    if matches!(resp.status().as_u16(), 403 | 429) {
        return Err(AppError::Model(format!(
            "GitHub API unauthenticated rate limit reached (HTTP {}, max 60 req/hr). Use Hugging Face or Ollama, or try again later.",
            resp.status().as_u16()
        )));
    }
    let resp = resp
        .error_for_status()
        .map_err(|e| AppError::Model(format!("GitHub API HTTP error: {e}")))?;

    let search: GhSearchResp = resp
        .json()
        .await
        .map_err(|e| AppError::Model(format!("Invalid GitHub JSON: {e}")))?;

    let mut out = Vec::new();
    for repo in search.items.into_iter().take(limit.clamp(1, 8)) {
        let model_files = crawl_github_repo_models(
            &client,
            &repo.full_name,
            &repo.default_branch,
            format_filter,
            cap,
        )
        .await;

        if model_files.is_empty() {
            continue;
        }

        let author = repo
            .full_name
            .split('/')
            .next()
            .unwrap_or("github")
            .to_string();
        let count = model_files.len();
        out.push(HubModelSummary {
            source: "github".to_string(),
            id: repo.full_name,
            author,
            downloads: 0,
            likes: repo.stargazers_count,
            tags: vec![
                "github".to_string(),
                format!("{count} verified model file(s)"),
            ],
            summary: repo
                .description
                .unwrap_or_else(|| "Verified GitHub model repository".to_string()),
            has_verified_models: true,
            verified_file_count: count,
            preloaded_files: model_files,
        });
    }

    Ok(out)
}

pub async fn list_github_files(
    repo_id: &str,
    format_filter: &str,
    cap: &SystemCapability,
) -> Result<Vec<HubModelFile>> {
    let repo = validate_repo_id(repo_id)?;
    let client = build_client()?;
    let meta_url = format!("https://api.github.com/repos/{repo}");
    let default_branch = match client.get(&meta_url).send().await {
        Ok(r) => r
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|v| v["default_branch"].as_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "main".to_string()),
        Err(_) => "main".to_string(),
    };
    Ok(crawl_github_repo_models(&client, repo, &default_branch, format_filter, cap).await)
}

pub async fn download_model_file<F>(
    download_url: &str,
    repo_id: &str,
    filename: &str,
    models_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(HubDownloadProgress),
{
    let safe_file = sanitize_windows_component(filename)?;
    let folder_hint = repo_id
        .split('/')
        .next_back()
        .unwrap_or(repo_id)
        .split(':')
        .next()
        .unwrap_or(repo_id);
    let safe_folder =
        sanitize_windows_component(folder_hint).unwrap_or_else(|_| "downloaded-model".to_string());

    let model_folder = models_dir.join(safe_folder);
    tokio::fs::create_dir_all(&model_folder).await?;

    let temp_path = model_folder.join(format!("{safe_file}.part"));
    let final_path = model_folder.join(&safe_file);

    let client = build_client()?;
    let mut resp = client
        .get(download_url)
        .send()
        .await
        .map_err(|e| AppError::Model(format!("Download request failed: {e}")))?
        .error_for_status()
        .map_err(|e| AppError::Model(format!("Download HTTP error: {e}")))?;

    let total_bytes = resp.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(&temp_path).await?;
    let mut downloaded = 0u64;
    let mut last_emit_bytes = 0u64;

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| AppError::Model(format!("Download stream error: {e}")))?
    {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = tokio::fs::remove_file(&temp_path).await;
            return Err(AppError::Cancelled(format!(
                "Cancelled download of '{safe_file}'."
            )));
        }
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;

        if downloaded - last_emit_bytes >= 1024 * 1024
            || (total_bytes > 0 && downloaded >= total_bytes)
        {
            last_emit_bytes = downloaded;
            let pct = if total_bytes > 0 {
                ((downloaded as f64 / total_bytes as f64) * 100.0) as f32
            } else {
                0.0
            };
            on_progress(HubDownloadProgress {
                filename: safe_file.clone(),
                downloaded_bytes: downloaded,
                total_bytes,
                progress_pct: pct,
            });
        }
    }

    file.flush().await?;
    drop(file);
    tokio::fs::rename(&temp_path, &final_path).await?;

    on_progress(HubDownloadProgress {
        filename: safe_file,
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.max(downloaded),
        progress_pct: 100.0,
    });

    Ok(final_path)
}

fn collect_local_models_in_dir(dir: &Path, depth: usize, out: &mut Vec<LocalModelEntry>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && depth > 0 {
            collect_local_models_in_dir(&path, depth - 1, out);
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let lower_ext = ext.to_lowercase();
        if !matches!(lower_ext.as_str(), "gguf" | "safetensors" | "onnx") {
            continue;
        }
        let filename = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        out.push(LocalModelEntry {
            filename,
            folder,
            path: path.to_string_lossy().into_owned(),
            size_bytes,
            format: lower_ext,
        });
    }
}

pub fn list_local_models(models_dir: &Path) -> Vec<LocalModelEntry> {
    let mut list = Vec::new();
    collect_local_models_in_dir(models_dir, 2, &mut list);
    list.sort_by(|a, b| a.folder.cmp(&b.folder).then(a.filename.cmp(&b.filename)));
    list
}
