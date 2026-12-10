use crate::hardware::SystemCapability;
use core_types::{AppError, ModelInferenceSettings, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::File;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
    #[serde(default)]
    pub selected_device: Option<String>,
    #[serde(default)]
    pub offload_summary: Option<String>,
    #[serde(default)]
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbedDevice {
    pub id: String,
    pub description: String,
    pub vram_mb: u64,
    pub is_discrete_hint: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceProbeReport {
    pub devices: Vec<ProbedDevice>,
    pub missing_cudart_dll: bool,
    pub diagnostic: Option<String>,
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
    let mut archive = ZipArchive::new(BufReader::new(file)).map_err(|e| {
        AppError::Model(format!("Invalid zip archive '{}': {e}", zip_path.display()))
    })?;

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
pub fn find_llama_server_executable(root: &Path) -> Option<PathBuf> {
    if root.is_file() {
        let name = root.file_name()?.to_string_lossy().to_lowercase();
        if name == "llama-server.exe" {
            return Some(root.to_path_buf());
        }
        if let Some(parent) = root.parent() {
            return find_llama_server_in_dir(parent, 1);
        }
        return None;
    }
    find_llama_server_in_dir(root, 3)
}

fn find_llama_server_in_dir(dir: &Path, depth: usize) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            subdirs.push(path);
            continue;
        }
        if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
            if name.eq_ignore_ascii_case("llama-server.exe") {
                return Some(path);
            }
        }
    }
    if depth > 0 {
        for sub in subdirs {
            if let Some(found) = find_llama_server_in_dir(&sub, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}
fn build_runtime_path_env(exe: &Path, runtime_root: &Path) -> OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(parent) = exe.parent() {
        dirs.push(parent.to_path_buf());
        if let Some(grandparent) = parent.parent() {
            let cuda_dir = grandparent.join("llamacpp-cuda-gpu");
            if cuda_dir.is_dir() && !dirs.contains(&cuda_dir) {
                dirs.push(cuda_dir);
            }
        }
    }
    let root_dir = if runtime_root.is_dir() {
        Some(runtime_root.to_path_buf())
    } else {
        runtime_root.parent().map(|p| p.to_path_buf())
    };
    if let Some(rd) = root_dir {
        if rd.is_dir() && !dirs.contains(&rd) {
            dirs.push(rd);
        }
    }
    if let Some(existing) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&existing) {
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

fn dir_has_prefix_dll(dir: &Path, prefix: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        e.file_name()
            .to_str()
            .map(|n| {
                let l = n.to_lowercase();
                l.starts_with(prefix) && l.ends_with(".dll")
            })
            .unwrap_or(false)
    })
}

fn parse_vram_mb(desc: &str) -> u64 {
    let lower = desc.to_lowercase();
    for part in lower.split(['(', ',', ')']) {
        let trimmed = part.trim();
        if let Some(num_str) = trimmed
            .strip_suffix("mib")
            .or_else(|| trimmed.strip_suffix("mb"))
        {
            if let Ok(val) = num_str.trim().parse::<u64>() {
                return val;
            }
        }
    }
    0
}

fn is_gpu_backend_device_id(id: &str) -> bool {
    let lower = id.to_lowercase();
    ["cuda", "vulkan", "rocm", "sycl", "opencl", "hip", "mtl"]
        .iter()
        .any(|p| {
            lower
                .strip_prefix(p)
                .map(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
                .unwrap_or(false)
        })
}

fn is_discrete_gpu_desc(desc: &str) -> bool {
    let lower = desc.to_lowercase();
    if lower.contains("microsoft basic render")
        || lower.contains("llvmpipe")
        || lower.contains("uhd graphics")
        || lower.contains("iris")
        || lower.contains("radeon(tm) graphics")
    {
        return false;
    }
    lower.contains("nvidia")
        || lower.contains("geforce")
        || lower.contains("rtx")
        || lower.contains("gtx")
        || lower.contains("quadro")
        || lower.contains("tesla")
        || lower.contains("radeon rx")
        || lower.contains("arc ")
}

pub fn probe_llama_devices(runtime_path: &Path) -> DeviceProbeReport {
    let Some(exe) = find_llama_executable(runtime_path) else {
        return DeviceProbeReport {
            devices: Vec::new(),
            missing_cudart_dll: false,
            diagnostic: Some("LlamaCpp executable not found in runtime path.".to_string()),
        };
    };

    let exe_dir = exe.parent().unwrap_or(runtime_path);
    let has_ggml_cuda = dir_has_prefix_dll(exe_dir, "ggml-cuda");
    let has_local_cudart = dir_has_prefix_dll(exe_dir, "cudart64_");

    let mut cmd = std::process::Command::new(&exe);
    cmd.current_dir(exe_dir)
        .env("PATH", build_runtime_path_env(&exe, runtime_path))
        .stdin(Stdio::null())
        .arg("--list-devices");

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let Ok(output) = cmd.output() else {
        return DeviceProbeReport {
            devices: Vec::new(),
            missing_cudart_dll: false,
            diagnostic: Some(format!(
                "Failed to launch '{}' for device probe.",
                exe.display()
            )),
        };
    };

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let mut devices = Vec::new();
    for line in combined.lines() {
        let trimmed = line.trim();
        if let Some((left, right)) = trimmed.split_once(':') {
            let dev_id = left.trim();
            let desc = right.trim();
            if is_gpu_backend_device_id(dev_id)
                && !devices.iter().any(|d: &ProbedDevice| d.id == dev_id)
            {
                devices.push(ProbedDevice {
                    id: dev_id.to_string(),
                    description: desc.to_string(),
                    vram_mb: parse_vram_mb(desc),
                    is_discrete_hint: is_discrete_gpu_desc(desc),
                });
            }
        }
    }

    let has_cuda_device = devices
        .iter()
        .any(|d| d.id.to_lowercase().starts_with("cuda"));
    let missing_cudart_dll = has_ggml_cuda && !has_cuda_device && !has_local_cudart;

    let diagnostic = if output.status.code() == Some(-1073741515) || missing_cudart_dll {
        Some(
            "CUDA runtime DLLs (cudart64_*.dll / cublas64_*.dll) are missing. Install the companion 'cudart-llama-bin-win-cuda-*.zip' runtime in Settings, or switch GPU Backend to Vulkan."
                .to_string(),
        )
    } else if devices.is_empty() {
        Some("Runtime reported no GPU devices via --list-devices (CPU-only or missing GPU driver/runtime)."
            .to_string())
    } else {
        None
    };

    DeviceProbeReport {
        devices,
        missing_cudart_dll,
        diagnostic,
    }
}

fn select_gpu_device(
    devices: &[ProbedDevice],
    gpu_device_index: Option<usize>,
) -> Option<&ProbedDevice> {
    if devices.is_empty() {
        return None;
    }
    if let Some(idx) = gpu_device_index {
        if let Some(dev) = devices.get(idx) {
            return Some(dev);
        }
    }
    devices.iter().max_by_key(|d| {
        (
            d.is_discrete_hint,
            d.id.to_lowercase().starts_with("cuda"),
            d.vram_mb,
        )
    })
}

fn parse_offload_stats(stderr: &str) -> (Option<(i32, i32)>, Option<String>) {
    let mut offloaded: Option<(i32, i32)> = None;
    let mut device_used: Option<String> = None;

    for line in stderr.lines() {
        let lower = line.to_lowercase();
        if let Some(pos) = lower.find("offloaded ") {
            let after = &line[pos + "offloaded ".len()..];
            if let Some(ratio_tok) = after.split_whitespace().next() {
                if let Some((a, b)) = ratio_tok.split_once('/') {
                    if let (Ok(off), Ok(tot)) = (a.trim().parse::<i32>(), b.trim().parse::<i32>()) {
                        offloaded = Some((off, tot));
                    }
                }
            }
        }
        if let Some(pos) = lower.find("using device ") {
            let after = line[pos + "using device ".len()..].trim();
            if let Some(dev) = after.split_whitespace().next() {
                device_used = Some(dev.trim_end_matches(',').to_string());
            }
        } else if device_used.is_none() {
            if let Some(pos) = lower.find("assigned to device ") {
                let after = line[pos + "assigned to device ".len()..].trim();
                if let Some(dev) = after.split([',', ' ']).next() {
                    if !dev.is_empty() {
                        device_used = Some(dev.to_string());
                    }
                }
            }
        }
    }

    (offloaded, device_used)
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

    let requested_gpu_layers = if use_gpu {
        inference.gpu_layers.clamp(0, 999)
    } else {
        0
    };

    let probe = if use_gpu && requested_gpu_layers > 0 {
        Some(probe_llama_devices(runtime_path))
    } else {
        None
    };

    let selected_dev = probe
        .as_ref()
        .and_then(|p| select_gpu_device(&p.devices, gpu_device_index))
        .map(|d| d.id.clone());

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
    cmd.env("PATH", build_runtime_path_env(&exe, runtime_path));
    cmd.stdin(Stdio::null());

    if use_gpu && requested_gpu_layers > 0 {
        if let Some(ref dev_id) = selected_dev {
            cmd.arg("-dev").arg(dev_id);
        } else if let Some(idx) = gpu_device_index {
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
        .arg(requested_gpu_layers.to_string())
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

    let (parsed_offload, logged_device) = parse_offload_stats(&stderr);
    let effective_device = logged_device.or(selected_dev);
    let actual_gpu_layers = parsed_offload
        .map(|(off, _)| off)
        .unwrap_or(requested_gpu_layers);
    let offload_summary = parsed_offload.map(|(off, tot)| format!("{off}/{tot} layers"));

    let mut diagnostic = probe.as_ref().and_then(|p| p.diagnostic.clone());
    let backend_used = if !use_gpu || requested_gpu_layers == 0 {
        "CPU (-ngl 0)".to_string()
    } else if let Some((0, tot)) = parsed_offload {
        if diagnostic.is_none() {
            diagnostic = Some(format!(
                "0/{tot} layers were offloaded to GPU; llama.cpp fell back to CPU. Check GPU VRAM, Memory Fit, or installed CUDA/Vulkan runtime."
            ));
        }
        format!("CPU fallback (0/{tot} layers offloaded)")
    } else if let Some((off, tot)) = parsed_offload {
        match &effective_device {
            Some(dev) => format!("GPU [{dev}] ({off}/{tot} layers)"),
            None => format!("GPU ({off}/{tot} layers)"),
        }
    } else if let Some(dev) = &effective_device {
        format!("GPU [{dev}] (requested -ngl {requested_gpu_layers})")
    } else {
        if diagnostic.is_none() {
            diagnostic = Some(
                "GPU was requested, but no GPU offload line was found in runtime logs.".to_string(),
            );
        }
        format!("CPU/Unverified (requested -ngl {requested_gpu_layers})")
    };

    let final_text = if !stdout.is_empty() {
        stdout
    } else if !stderr.is_empty() {
        format!("[Model exited 0 with no generated stdout tokens — stderr log:]\n{stderr}")
    } else {
        "[Model exited 0 with empty output — try increasing Max Tokens or disabling Memory Fit in Settings.]".to_string()
    };

    Ok(RuntimeInferenceOutput {
        backend_used,
        gpu_layers: actual_gpu_layers,
        threads_used: gen_threads,
        executable: exe.display().to_string(),
        output_text: final_text,
        elapsed_ms: start.elapsed().as_millis(),
        selected_device: effective_device,
        offload_summary,
        diagnostic,
    })
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamaServerLaunchConfig {
    pub runtime_path: PathBuf,
    pub model_path: PathBuf,
    pub use_gpu: bool,
    pub threads: usize,
    pub batch_threads: usize,
    pub gpu_device_index: Option<usize>,
    pub context_size: u32,
    pub batch_size: u32,
    pub gpu_layers: i32,
    pub cache_type_k: String,
    pub cache_type_v: String,
    pub memory_fit: bool,
}

pub struct LlamaServerHandle {
    child: Child,
    pub config: LlamaServerLaunchConfig,
    pub port: u16,
    pub base_url: String,
    pub executable: String,
    pub backend_used: String,
    pub selected_device: Option<String>,
    pub offload_summary: Option<String>,
    pub diagnostic: Option<String>,
    stderr_lines: Arc<Mutex<Vec<String>>>,
}

impl Drop for LlamaServerHandle {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl LlamaServerHandle {
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn matches_config(&mut self, next: &LlamaServerLaunchConfig) -> bool {
        self.config == *next && self.is_alive()
    }

    pub fn recent_stderr(&self) -> String {
        self.stderr_lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join("\n")
    }
}

fn pick_free_localhost_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| AppError::Model(format!("Failed to allocate local port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| AppError::Model(format!("Failed to read local port: {e}")))?
        .port();
    Ok(port)
}

pub async fn start_llama_server(
    runtime_path: &Path,
    model_path: &Path,
    use_gpu: bool,
    threads: usize,
    gpu_device_index: Option<usize>,
    inference: &ModelInferenceSettings,
) -> Result<LlamaServerHandle> {
    let exe = find_llama_server_executable(runtime_path).ok_or_else(|| {
        AppError::Model(format!(
            "llama-server.exe not found under '{}'. Re-install a LlamaCpp runtime in Settings.",
            runtime_path.display()
        ))
    })?;

    let requested_gpu_layers = if use_gpu {
        inference.gpu_layers.clamp(0, 999)
    } else {
        0
    };

    let rt_probe_path = runtime_path.to_path_buf();
    let probe = if use_gpu && requested_gpu_layers > 0 {
        Some(
            tokio::task::spawn_blocking(move || probe_llama_devices(&rt_probe_path))
                .await
                .map_err(|e| AppError::Model(format!("Device probe failed: {e}")))?,
        )
    } else {
        None
    };

    let selected_dev = probe
        .as_ref()
        .and_then(|p| select_gpu_device(&p.devices, gpu_device_index))
        .map(|d| d.id.clone());

    let gen_threads = threads.max(1);
    let batch_threads = inference.prompt_batch_threads.unwrap_or(gen_threads).max(1);
    let context_size = inference.context_size.clamp(512, 131072);
    let batch_size = inference.batch_size.clamp(32, 4096);
    let port = pick_free_localhost_port()?;

    let config = LlamaServerLaunchConfig {
        runtime_path: runtime_path.to_path_buf(),
        model_path: model_path.to_path_buf(),
        use_gpu,
        threads: gen_threads,
        batch_threads,
        gpu_device_index,
        context_size,
        batch_size,
        gpu_layers: requested_gpu_layers,
        cache_type_k: inference.cache_type_k.clone(),
        cache_type_v: inference.cache_type_v.clone(),
        memory_fit: inference.memory_fit,
    };

    let mut cmd = std::process::Command::new(&exe);
    if let Some(exe_dir) = exe.parent() {
        cmd.current_dir(exe_dir);
    }
    cmd.env("PATH", build_runtime_path_env(&exe, runtime_path));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    if use_gpu && requested_gpu_layers > 0 {
        if let Some(ref dev_id) = selected_dev {
            cmd.arg("-dev").arg(dev_id);
        } else if let Some(idx) = gpu_device_index {
            cmd.env("CUDA_VISIBLE_DEVICES", idx.to_string());
            cmd.env("GGML_VK_VISIBLE_DEVICES", idx.to_string());
        }
    }

    cmd.arg("-m")
        .arg(model_path)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("-c")
        .arg(context_size.to_string())
        .arg("-b")
        .arg(batch_size.to_string())
        .arg("-t")
        .arg(gen_threads.to_string())
        .arg("-tb")
        .arg(batch_threads.to_string())
        .arg("-ngl")
        .arg(requested_gpu_layers.to_string());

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

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Model(format!("Failed to spawn '{}': {e}", exe.display())))?;

    let stderr_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    if let Some(stderr) = child.stderr.take() {
        let sink = Arc::clone(&stderr_lines);
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(|r| r.ok()) {
                let mut guard = sink.lock().unwrap_or_else(|e| e.into_inner());
                if guard.len() >= 250 {
                    guard.remove(0);
                }
                guard.push(line);
            }
        });
    }

    let base_url = format!("http://127.0.0.1:{port}");
    let health_url = format!("{base_url}/health");
    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .map_err(|e| AppError::Model(e.to_string()))?;

    let mut ready = false;
    for _ in 0..300 {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| AppError::Model(format!("llama-server wait error: {e}")))?
        {
            std::thread::sleep(std::time::Duration::from_millis(40));
            let err_log = stderr_lines
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .join("\n");
            return Err(AppError::Model(format!(
                "llama-server exited early with {status}: {err_log}"
            )));
        }
        if let Ok(resp) = client.get(&health_url).send().await {
            if resp.status().is_success() {
                ready = true;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }

    if !ready {
        let _ = child.kill();
        let _ = child.wait();
        let err_log = stderr_lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join("\n");
        return Err(AppError::Model(format!(
            "Timed out waiting for llama-server to load model. Log:\n{err_log}"
        )));
    }

    let stderr_snapshot = stderr_lines
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .join("\n");
    let (parsed_offload, logged_device) = parse_offload_stats(&stderr_snapshot);
    let effective_device = logged_device.or(selected_dev);
    let offload_summary = parsed_offload.map(|(off, tot)| format!("{off}/{tot} layers"));
    let mut diagnostic = probe.as_ref().and_then(|p| p.diagnostic.clone());

    let backend_used = if !use_gpu || requested_gpu_layers == 0 {
        "CPU (-ngl 0)".to_string()
    } else if let Some((0, tot)) = parsed_offload {
        if diagnostic.is_none() {
            diagnostic = Some(format!(
                "0/{tot} layers were offloaded to GPU; llama-server fell back to CPU."
            ));
        }
        format!("CPU fallback (0/{tot} layers offloaded)")
    } else if let Some((off, tot)) = parsed_offload {
        match &effective_device {
            Some(dev) => format!("GPU [{dev}] ({off}/{tot} layers)"),
            None => format!("GPU ({off}/{tot} layers)"),
        }
    } else if let Some(dev) = &effective_device {
        format!("GPU [{dev}] (requested -ngl {requested_gpu_layers})")
    } else {
        format!("CPU/Unverified (requested -ngl {requested_gpu_layers})")
    };

    Ok(LlamaServerHandle {
        child,
        config,
        port,
        base_url,
        executable: exe.display().to_string(),
        backend_used,
        selected_device: effective_device,
        offload_summary,
        diagnostic,
        stderr_lines,
    })
}

pub async fn stream_chat_completion<F>(
    base_url: &str,
    messages: &[ChatMessage],
    inference: &ModelInferenceSettings,
    mut on_token: F,
) -> Result<String>
where
    F: FnMut(&str),
{
    let mut payload_msgs = Vec::with_capacity(messages.len() + 1);
    if !inference.system_prompt.trim().is_empty() && !messages.iter().any(|m| m.role == "system") {
        payload_msgs.push(serde_json::json!({
            "role": "system",
            "content": inference.system_prompt.trim(),
        }));
    }
    for m in messages {
        payload_msgs.push(serde_json::json!({
            "role": m.role,
            "content": m.content,
        }));
    }

    let body = serde_json::json!({
        "messages": payload_msgs,
        "stream": true,
        "max_tokens": inference.max_tokens.clamp(16, 8192),
        "temperature": inference.temperature,
        "top_p": inference.top_p,
        "top_k": inference.top_k,
        "min_p": inference.min_p,
        "repeat_penalty": inference.repeat_penalty,
    });

    let client = Client::builder()
        .no_proxy()
        .build()
        .map_err(|e| AppError::Model(e.to_string()))?;

    let resp = client
        .post(format!("{base_url}/v1/chat/completions"))
        .json(&body)
        .send()
        .await
        .map_err(|e| AppError::Model(format!("llama-server request error: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let err_text = resp.text().await.unwrap_or_default();
        return Err(AppError::Model(format!(
            "llama-server returned {status}: {err_text}"
        )));
    }

    let mut resp = resp;
    let mut line_buf = String::new();
    let mut full_text = String::new();

    while let Some(bytes) = resp
        .chunk()
        .await
        .map_err(|e| AppError::Model(format!("Stream read error: {e}")))?
    {
        line_buf.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(nl) = line_buf.find('\n') {
            let line = line_buf[..nl].trim_end_matches('\r').trim().to_string();
            line_buf.drain(..=nl);

            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                return Ok(full_text);
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(data) {
                if let Some(err_msg) = val
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                {
                    return Err(AppError::Model(err_msg.to_string()));
                }
                if let Some(tok) = val
                    .get("choices")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("delta"))
                    .and_then(|d| d.get("content"))
                    .and_then(|s| s.as_str())
                {
                    if !tok.is_empty() {
                        full_text.push_str(tok);
                        on_token(tok);
                    }
                }
            }
        }
    }

    Ok(full_text)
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

                let (recommended, reason) = if has_nvidia
                    && lower.contains("cuda")
                    && !is_cudart_companion
                {
                    (
                        true,
                        "NVIDIA GPU detected — CUDA accelerated runtime".into(),
                    )
                } else if is_cudart_companion {
                    (has_nvidia, "Companion CUDA runtime DLLs (required for CUDA build if CUDA Toolkit is missing)".into())
                } else if lower.contains("vulkan") && (has_discrete_or_igpu || has_nvidia) {
                    (
                        !has_nvidia,
                        "GPU Vulkan build (works on AMD Radeon & NVIDIA RTX)".into(),
                    )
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
            let flavor_dir = self.install_dir.join(runtime_flavor_dir_name(&asset.name));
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
        let (path, _) = self.install_asset(asset, Some(expected_sha256_hex)).await?;
        Ok(path)
    }
}
