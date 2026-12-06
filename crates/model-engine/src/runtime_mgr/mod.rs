
use crate::hardware::SystemCapability;
use core_types::{AppError, ModelInferenceSettings, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::AsyncWriteExt;
use zip::ZipArchive;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecommendedAsset {
    pub kind: RuntimeKind,
    pub version: String,
    pub asset: RuntimeReleaseAsset,
    pub match_reason: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeInferenceOutput {
    pub backend_used: String,
    pub gpu_layers: i32,
    pub threads_used: usize,
    pub executable: String,
    pub output_text: String,
    pub elapsed_ms: u128,
}

pub fn runtime_flavor_dir_name(asset_name: &str) -> &'static str {
    let lower = asset_name.to_lowercase();
    if lower.contains("onnxruntime") {
        if lower.contains("gpu") || lower.contains("cuda") {
            "onnxruntime-gpu"
        } else {
            "onnxruntime-cpu"
        }
    } else if lower.contains("cuda") {
        "llamacpp-cuda-gpu"
    } else if lower.contains("vulkan") {
        "llamacpp-vulkan-gpu"
    } else if lower.contains("rocm") {
        "llamacpp-rocm-gpu"
    } else if lower.contains("sycl") || lower.contains("openvino") || lower.contains("opencl") {
        "llamacpp-other-gpu"
    } else {
        "llamacpp-cpu"
    }
}

pub fn extract_zip_safe(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dest_dir)?;
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|e| AppError::Model(format!("Invalid zip archive '{}': {e}", zip_path.display())))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| AppError::Model(format!("Zip entry read error: {e}")))?;

        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dest_dir.join(rel_path);

        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut outfile = File::create(&out_path)?;
            std::io::copy(&mut entry, &mut outfile)?;
        }
    }
    Ok(())
}

/// Prefers `llama-completion.exe` (dedicated non-interactive runner) over `llama-cli.exe`.
pub fn find_llama_executable(root: &Path) -> Option<PathBuf> {
    if root.is_file() {
        let name = root.file_name()?.to_string_lossy().to_lowercase();
        if let Some(parent) = root.parent() {
            if let Some(found) = find_llama_executable_in_dir(parent, 1) {
                return Some(found);
            }
        }
        if name == "llama-completion.exe" || name == "llama-cli.exe" {
            return Some(root.to_path_buf());
        }
        return None;
    }
    find_llama_executable_in_dir(root, 3)
}

fn find_llama_executable_in_dir(dir: &Path, depth: usize) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    let mut cli_fallback: Option<PathBuf> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            subdirs.push(path);
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_lowercase();
        if lower == "llama-completion.exe" {
            return Some(path);
        }
        if lower == "llama-cli.exe" {
            cli_fallback = Some(path);
        }
    }

    if let Some(cli) = cli_fallback {
        return Some(cli);
    }

    if depth > 0 {
        for sub in subdirs {
            if let Some(found) = find_llama_executable_in_dir(&sub, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn run_gguf_with_runtime(
    runtime_path: &Path,
    model_path: &Path,
    prompt: &str,
    use_gpu: bool,
    threads: usize,
    gpu_device_index: Option<usize>,
    inference: &ModelInferenceSettings,
) -> Result<RuntimeInferenceOutput> {
    let exe = find_llama_executable(runtime_path).ok_or_else(|| {
        AppError::Model(format!(
            "Could not find llama-completion.exe or llama-cli.exe under '{}'. Install a LlamaCpp runtime in Settings first.",
            runtime_path.display()
        ))
    })?;

    let gpu_layers = if use_gpu {
        inference.gpu_layers.clamp(0, 999)
    } else {
        0
    };
    let gen_threads = threads.max(1);
    let batch_threads = inference.prompt_batch_threads.unwrap_or(gen_threads).max(1);
    let exe_name = exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    let start = std::time::Instant::now();
    let mut cmd = std::process::Command::new(&exe);
    if let Some(exe_dir) = exe.parent() {
        cmd.current_dir(exe_dir);
    }
    cmd.stdin(Stdio::null());

    if use_gpu {
        if let Some(idx) = gpu_device_index {
            cmd.env("CUDA_VISIBLE_DEVICES", idx.to_string());
            cmd.env("GGML_VK_VISIBLE_DEVICES", idx.to_string());
        }
    }

    cmd.arg("-m")
        .arg(model_path)
        .arg("-p")
        .arg(prompt)
        .arg("-n")
        .arg(inference.max_tokens.clamp(16, 8192).to_string())
        .arg("-c")
        .arg(inference.context_size.clamp(512, 131072).to_string())
        .arg("-b")
        .arg(inference.batch_size.clamp(32, 4096).to_string())
        .arg("-t")
        .arg(gen_threads.to_string())
        .arg("-tb")
        .arg(batch_threads.to_string())
        .arg("-ngl")
        .arg(gpu_layers.to_string())
        .arg("--temp")
        .arg(format!("{:.3}", inference.temperature))
        .arg("--top-p")
        .arg(format!("{:.3}", inference.top_p))
        .arg("--top-k")
        .arg(inference.top_k.to_string())
        .arg("--min-p")
        .arg(format!("{:.3}", inference.min_p))
        .arg("--repeat-penalty")
        .arg(format!("{:.3}", inference.repeat_penalty))
        .arg("--no-display-prompt");

    if exe_name == "llama-cli.exe" {
        cmd.arg("--single-turn");
    }

    if !inference.system_prompt.trim().is_empty() {
        cmd.arg("-sys").arg(inference.system_prompt.trim());
    }
    if inference.cache_type_k != "f16" {
        cmd.arg("-ctk").arg(&inference.cache_type_k);
    }
    if inference.cache_type_v != "f16" {
        cmd.arg("-ctv").arg(&inference.cache_type_v);
    }
    if !inference.memory_fit {
        cmd.arg("--fit").arg("off");
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| AppError::Model(format!("Failed to launch '{}': {e}", exe.display())))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if !output.status.success() {
        let code = output.status.code();
        if code == Some(-1073741515) {
            return Err(AppError::Model(
                "Missing CUDA DLLs (exit 0xC0000135). Install the companion 'cudart-llama-bin-win-cuda-*.zip' runtime in Settings, or switch to Vulkan/CPU."
                    .to_string(),
            ));
        }
        let combined = if stderr.is_empty() { &stdout } else { &stderr };
        if combined.contains("dflash requires ctx_other") {
            return Err(AppError::Model(
                "This GGUF uses the DFlash speculative draft architecture (`dflash requires ctx_other`), which cannot run standalone without a paired target model. Choose a standard standalone base/instruct GGUF."
                    .to_string(),
            ));
        }
        return Err(AppError::Model(format!(
            "Runtime exited with {}: {}",
            output.status,
            if combined.is_empty() {
                "process terminated with no output"
            } else {
                combined
            }
        )));
    }

    let final_text = if !stdout.is_empty() {
        stdout
    } else if !stderr.is_empty() {
        format!(
            "[Model exited 0 with no generated stdout tokens — stderr log:]\n{stderr}"
        )
    } else {
        "[Model exited 0 with empty output — try increasing Max Tokens or disabling Memory Fit in Settings.]".to_string()
    };

    Ok(RuntimeInferenceOutput {
        backend_used: if use_gpu && gpu_layers > 0 {
            format!("GPU (-ngl {gpu_layers})")
        } else {
            "CPU (-ngl 0)".to_string()
        },
        gpu_layers,
        threads_used: gen_threads,
        executable: exe.display().to_string(),
        output_text: final_text,
        elapsed_ms: start.elapsed().as_millis(),
    })
}

impl RuntimeManager {
    /// Ranks upstream Windows runtime builds against the user's actual CPU/GPU hardware.
    pub fn recommend_assets(
        releases: &[RuntimeReleaseInfo],
        cap: &SystemCapability,
    ) -> Vec<RecommendedAsset> {
        let has_nvidia = cap
            .gpus
            .iter()
            .any(|g| !g.is_software_adapter && g.name.to_lowercase().contains("nvidia"));
        let has_discrete_or_igpu = cap
            .gpus
            .iter()
            .any(|g| !g.is_software_adapter && g.vram_mb >= 1024);

        let mut list = Vec::new();
        for rel in releases {
            for asset in &rel.assets {
                if !asset.matches_host_arch {
                    continue;
                }
                let lower = asset.name.to_lowercase();
                let is_cudart_companion = lower.starts_with("cudart-");

                let (recommended, reason) = if has_nvidia && lower.contains("cuda") && !is_cudart_companion {
                    (true, "NVIDIA GPU detected — CUDA accelerated runtime".into())
                } else if is_cudart_companion {
                    (has_nvidia, "Companion CUDA runtime DLLs (required for CUDA build if CUDA Toolkit is missing)".into())
                } else if lower.contains("vulkan") && (has_discrete_or_igpu || has_nvidia) {
                    (!has_nvidia, "GPU Vulkan build (works on AMD Radeon & NVIDIA RTX)".into())
                } else if cap.arch == "aarch64" && lower.contains("arm64") {
                    (true, "Windows ARM64 native build".into())
                } else if lower.contains("-cpu-")
                    || lower.contains("avx2")
                    || (!lower.contains("cuda")
                        && !lower.contains("rocm")
                        && !lower.contains("sycl")
                        && !lower.contains("openvino")
                        && !lower.contains("opencl"))
                {
                    (true, "Windows CPU build (fallback / CPU-only mode)".into())
                } else {
                    (false, "Alternative hardware backend build".into())
                };

                list.push(RecommendedAsset {
                    kind: rel.kind,
                    version: rel.tag_name.clone(),
                    asset: asset.clone(),
                    match_reason: reason,
                    recommended,
                });
            }
        }
        list.sort_by_key(|a| {
            let is_companion = a.asset.name.to_lowercase().starts_with("cudart-");
            (std::cmp::Reverse(a.recommended), is_companion)
        });
        list
    }

    /// Unpacks an existing `.zip` archive into its flavor folder and returns the unpacked root/executable path.
    pub fn unpack_zip_into_runtime_dir(&self, zip_path: &Path) -> Result<PathBuf> {
        let name = zip_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "runtime.zip".to_string());
        let flavor_dir = self.install_dir.join(runtime_flavor_dir_name(&name));
        extract_zip_safe(zip_path, &flavor_dir)?;
        let _ = std::fs::remove_file(zip_path);
        Ok(find_llama_executable(&flavor_dir).unwrap_or(flavor_dir))
    }

    /// Downloads a chosen runtime archive, verifies SHA-256, unpacks `.zip` archives,
    /// and returns `(unpacked_path_or_exe, actual_sha256_hex)`.
    pub async fn install_asset(
        &self,
        asset: &RuntimeReleaseAsset,
        expected_sha256_hex: Option<&str>,
    ) -> Result<(PathBuf, String)> {
        let safe_name = Path::new(&asset.name)
            .file_name()
            .ok_or_else(|| AppError::Security("Invalid asset filename".into()))?;

        std::fs::create_dir_all(&self.install_dir)?;
        let temp_path = self
            .install_dir
            .join(format!("{}.part", safe_name.to_string_lossy()));
        let final_path = self.install_dir.join(safe_name);

        let mut resp = self
            .client
            .get(&asset.download_url)
            .send()
            .await
            .map_err(|e| AppError::Model(format!("Download error: {e}")))?
            .error_for_status()
            .map_err(|e| AppError::Model(format!("Download HTTP error: {e}")))?;

        let mut file = tokio::fs::File::create(&temp_path).await?;
        let mut hasher = Sha256::new();

        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| AppError::Model(format!("Stream error: {e}")))?
        {
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;

        let actual_hex = hex::encode(hasher.finalize());
        if let Some(expected) = expected_sha256_hex {
            if !actual_hex.eq_ignore_ascii_case(expected.trim()) {
                let _ = tokio::fs::remove_file(&temp_path).await;
                return Err(AppError::Security(format!(
                    "SHA-256 mismatch for {}: expected {expected}, got {actual_hex}",
                    asset.name
                )));
            }
        }

        tokio::fs::rename(&temp_path, &final_path).await?;

        if final_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.eq_ignore_ascii_case("zip"))
            .unwrap_or(false)
        {
            let flavor_dir = self
                .install_dir
                .join(runtime_flavor_dir_name(&asset.name));
            let zip_owned = final_path.clone();
            let dir_owned = flavor_dir.clone();

            let unpacked = tokio::task::spawn_blocking(move || -> Result<PathBuf> {
                extract_zip_safe(&zip_owned, &dir_owned)?;
                let _ = std::fs::remove_file(&zip_owned);
                Ok(find_llama_executable(&dir_owned).unwrap_or(dir_owned))
            })
            .await
            .map_err(|e| AppError::Model(format!("Unpack task error: {e}")))??;

            return Ok((unpacked, actual_hex));
        }

        Ok((final_path, actual_hex))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeKind {
    LlamaCpp,
    OnnxRuntime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size_bytes: u64,
    pub matches_host_arch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeReleaseInfo {
    pub kind: RuntimeKind,
    pub tag_name: String,
    pub published_at: String,
    pub assets: Vec<RuntimeReleaseAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    assets: Vec<GhAsset>,
}

/// Manages external inference/training runtimes with boot-once update checks
/// and mandatory SHA-256 verification.
pub struct RuntimeManager {
    client: Client,
    install_dir: PathBuf,
    checked_this_session: AtomicBool,
}

impl RuntimeManager {
    pub fn new(install_dir: impl AsRef<Path>) -> Result<Self> {
        let client = Client::builder()
            .user_agent("ai-pipeline-studio/0.1")
            .build()
            .map_err(|e| AppError::Model(e.to_string()))?;

        Ok(Self {
            client,
            install_dir: install_dir.as_ref().to_path_buf(),
            checked_this_session: AtomicBool::new(false),
        })
    }

    pub async fn check_updates_on_boot(&self, force: bool) -> Result<Vec<RuntimeReleaseInfo>> {
        if !force && self.checked_this_session.swap(true, Ordering::SeqCst) {
            return Ok(Vec::new());
        }

        let mut results = Vec::new();
        let mut errors = Vec::new();

        for (kind, url) in [
            (
                RuntimeKind::LlamaCpp,
                "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10",
            ),
            (
                RuntimeKind::OnnxRuntime,
                "https://api.github.com/repos/microsoft/onnxruntime/releases?per_page=10",
            ),
        ] {
            match self.fetch_latest_with_win_assets(kind, url).await {
                Ok(Some(info)) => results.push(info),
                Ok(None) => {}
                Err(e) => errors.push(e.to_string()),
            }
        }

        if results.is_empty() && !errors.is_empty() {
            return Err(AppError::Model(errors.join(" | ")));
        }
        Ok(results)
    }

    async fn fetch_latest_with_win_assets(
        &self,
        kind: RuntimeKind,
        api_url: &str,
    ) -> Result<Option<RuntimeReleaseInfo>> {
        let resp = self
            .client
            .get(api_url)
            .send()
            .await
            .map_err(|e| AppError::Model(format!("Network error ({api_url}): {e}")))?
            .error_for_status()
            .map_err(|e| AppError::Model(format!("GitHub API HTTP error: {e}")))?;

        let releases: Vec<GhRelease> = resp
            .json()
            .await
            .map_err(|e| AppError::Model(format!("Malformed release JSON: {e}")))?;

        let host_arch = std::env::consts::ARCH;

        for rel in releases {
            if rel.draft {
                continue;
            }
            let assets: Vec<RuntimeReleaseAsset> = rel
                .assets
                .into_iter()
                .filter(|a| {
                    let lower = a.name.to_lowercase();
                    lower.contains("win") && lower.ends_with(".zip")
                })
                .map(|a| {
                    let lower = a.name.to_lowercase();
                    let matches_host_arch = match host_arch {
                        "aarch64" => lower.contains("arm64") || lower.contains("aarch64"),
                        "x86_64" => lower.contains("x64") || lower.contains("x86_64"),
                        _ => false,
                    };
                    RuntimeReleaseAsset {
                        name: a.name,
                        download_url: a.browser_download_url,
                        size_bytes: a.size,
                        matches_host_arch,
                    }
                })
                .collect();

            if assets.iter().any(|a| a.matches_host_arch) {
                return Ok(Some(RuntimeReleaseInfo {
                    kind,
                    tag_name: rel.tag_name,
                    published_at: rel.published_at.unwrap_or_default(),
                    assets,
                }));
            }
        }

        Ok(None)
    }

    pub fn is_newer_version(installed: &str, latest_tag: &str) -> bool {
        let clean = |s: &str| s.trim_start_matches(['v', 'b']).to_string();
        match (
            semver::Version::parse(&clean(installed)),
            semver::Version::parse(&clean(latest_tag)),
        ) {
            (Ok(cur), Ok(lat)) => lat > cur,
            _ => installed != latest_tag,
        }
    }

    pub async fn download_verified(
        &self,
        asset: &RuntimeReleaseAsset,
        expected_sha256_hex: &str,
    ) -> Result<PathBuf> {
        let (path, _) = self
            .install_asset(asset, Some(expected_sha256_hex))
            .await?;
        Ok(path)
    }
}