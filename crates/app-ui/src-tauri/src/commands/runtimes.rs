use crate::state::AppState;
use core_types::{ActiveRuntimeStatus, ComputeDeviceMode, GpuBackendPreference, ModelFormat};
use model_engine::hardware::{global_monitor, has_usable_gpu, profile_system};
use model_engine::runtime_mgr::{
    find_llama_executable, probe_llama_devices, run_gguf_with_runtime, RecommendedAsset,
    RuntimeInferenceOutput, RuntimeManager, RuntimeReleaseAsset, RuntimeReleaseInfo,
};
use std::path::{Path, PathBuf};

use tauri::State;
fn is_llamacpp_entry(id: &str, path: &str) -> bool {
    let id_lower = id.to_lowercase();
    if id_lower.contains("onnxruntime") || id_lower.contains("cudart-companion") {
        return false;
    }
    find_llama_executable(&PathBuf::from(path)).is_some()
}

fn is_gpu_runtime(id: &str, path: &str) -> bool {
    let combined = format!("{id} {path}").to_lowercase();
    combined.contains("cuda")
        || combined.contains("vulkan")
        || combined.contains("rocm")
        || combined.contains("directml")
        || combined.contains("gpu")
}
fn dir_has_any_file(dir: &Path, depth: usize) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            return true;
        }
        if depth > 0 && p.is_dir() && dir_has_any_file(&p, depth - 1) {
            return true;
        }
    }
    false
}

fn dir_has_dll_prefix(dir: &Path, prefix: &str, depth: usize) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                let lower = name.to_lowercase();
                if lower.starts_with(prefix) && lower.ends_with(".dll") {
                    return true;
                }
            }
        } else if depth > 0 && p.is_dir() && dir_has_dll_prefix(&p, prefix, depth - 1) {
            return true;
        }
    }
    false
}

fn runtime_entry_exists_on_disk(id: &str, path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    if path.is_file() {
        return true;
    }
    let id_lower = id.to_lowercase();
    if id_lower.contains("cudart-companion") {
        dir_has_dll_prefix(path, "cudart64_", 2)
    } else if id_lower.contains("onnxruntime") {
        dir_has_any_file(path, 2)
    } else {
        find_llama_executable(path).is_some()
    }
}

/// Automatically unpacks any `.zip` entries and prunes runtimes deleted from disk.

/// Automatically unpacks any previously downloaded `.zip` entries in runtime_registry.
fn ensure_unpacked_runtimes(
    state: &AppState,
) -> Result<Vec<(String, String, String, String)>, String> {
    let installed = state
        .storage
        .get_installed_runtimes()
        .map_err(|e| e.to_string())?;

    let mut updated = Vec::with_capacity(installed.len());
    for (id, ver, sha, path_str) in installed {
        let p = PathBuf::from(&path_str);
        if p.exists()
            && p.extension()
                .and_then(|e| e.to_str())
                .map(|s| s.eq_ignore_ascii_case("zip"))
                .unwrap_or(false)
        {
            if let Ok(unpacked) = state.runtime_mgr.unpack_zip_into_runtime_dir(&p) {
                let unpacked_str = unpacked.to_string_lossy().into_owned();
                let _ = state
                    .storage
                    .save_installed_runtime(&id, &ver, &sha, &unpacked_str);
                updated.push((id, ver, sha, unpacked_str));
                continue;
            }
        }
        updated.push((id, ver, sha, path_str));
    }
    Ok(updated)
}

fn pick_preferred_gpu(
    entries: &[(String, String, String)],
    pref: GpuBackendPreference,
) -> Option<(String, String)> {
    let find_by = |needle: &str| {
        entries
            .iter()
            .find(|(id, _, path)| {
                let c = format!("{id} {path}").to_lowercase();
                c.contains(needle)
            })
            .map(|(_, label, path)| (label.clone(), path.clone()))
    };

    match pref {
        GpuBackendPreference::Cuda => find_by("cuda").or_else(|| find_by("vulkan")),
        GpuBackendPreference::Vulkan => find_by("vulkan").or_else(|| find_by("cuda")),
        GpuBackendPreference::Auto => find_by("cuda")
            .or_else(|| find_by("vulkan"))
            .or_else(|| entries.first().map(|(_, l, p)| (l.clone(), p.clone()))),
    }
}

fn select_runtime_for_mode(
    installed: &[(String, String, String, String)],
    mode: ComputeDeviceMode,
    pref: GpuBackendPreference,
    gpu_available: bool,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
    String,
    String,
) {
    let mut cpu_entry: Option<(String, String)> = None;
    let mut gpu_entries: Vec<(String, String, String)> = Vec::new();

    for (id, ver, _sha, path) in installed {
        if !is_llamacpp_entry(id, path) {
            continue;
        }
        if is_gpu_runtime(id, path) {
            gpu_entries.push((id.clone(), format!("{id} {ver}"), path.clone()));
        } else {
            cpu_entry = Some((format!("{id} {ver}"), path.clone()));
        }
    }

    let gpu_entry = pick_preferred_gpu(&gpu_entries, pref);

    let (active_backend, active_path, use_gpu, note) = match mode {
        ComputeDeviceMode::Cpu => match &cpu_entry {
            Some((v, p)) => (
                "CPU".to_string(),
                Some(p.clone()),
                false,
                format!("Using unpacked CPU runtime: {v}"),
            ),
            None => (
                "CPU (built-in fallback)".to_string(),
                None,
                false,
                "No external CPU LlamaCpp runtime installed yet.".to_string(),
            ),
        },
        ComputeDeviceMode::Gpu => {
            if let Some((v, p)) = &gpu_entry {
                (
                    "GPU".to_string(),
                    Some(p.clone()),
                    true,
                    format!("Using unpacked GPU runtime: {v}"),
                )
            } else if gpu_available {
                (
                    "CPU fallback (GPU runtime missing)".to_string(),
                    cpu_entry.as_ref().map(|x| x.1.clone()),
                    false,
                    "GPU hardware detected, but no CUDA/Vulkan LlamaCpp runtime is installed yet."
                        .to_string(),
                )
            } else {
                (
                    "CPU fallback (no >=1GB GPU)".to_string(),
                    cpu_entry.as_ref().map(|x| x.1.clone()),
                    false,
                    "No usable GPU detected; falling back to CPU.".to_string(),
                )
            }
        }
        ComputeDeviceMode::Auto => {
            if gpu_available {
                if let Some((v, p)) = &gpu_entry {
                    (
                        "GPU (Auto)".to_string(),
                        Some(p.clone()),
                        true,
                        format!("Auto-selected unpacked GPU runtime: {v}"),
                    )
                } else if let Some((v, p)) = &cpu_entry {
                    (
                        "CPU (Auto)".to_string(),
                        Some(p.clone()),
                        false,
                        format!("GPU ready; using CPU runtime ({v}) until CUDA/Vulkan LlamaCpp is installed."),
                    )
                } else {
                    (
                        "CPU (built-in)".to_string(),
                        None,
                        false,
                        "Auto mode ready (install CUDA/Vulkan or CPU LlamaCpp runtime in Settings)."
                            .to_string(),
                    )
                }
            } else if let Some((v, p)) = &cpu_entry {
                (
                    "CPU (Auto)".to_string(),
                    Some(p.clone()),
                    false,
                    format!("Auto-selected unpacked CPU runtime: {v}"),
                )
            } else {
                (
                    "CPU (built-in)".to_string(),
                    None,
                    false,
                    "Auto mode using built-in CPU engine.".to_string(),
                )
            }
        }
    };

    (
        cpu_entry.map(|x| x.0),
        gpu_entry.map(|x| x.0),
        active_path,
        use_gpu,
        active_backend,
        note,
    )
}

#[tauri::command]
pub async fn get_active_runtime_status(
    state: State<'_, AppState>,
) -> Result<ActiveRuntimeStatus, String> {
    let settings = global_monitor().get_settings();
    let gpu_available = has_usable_gpu();
    let installed = ensure_unpacked_runtimes(&state)?;
    let (cpu_ver, gpu_ver, active_install_path, use_gpu, active_backend, note) =
        select_runtime_for_mode(
            &installed,
            settings.compute_device,
            settings.gpu_backend,
            gpu_available,
        );

    let (detected_devices, runtime_diagnostic) = if use_gpu {
        if let Some(ref path_str) = active_install_path {
            let probe_path = PathBuf::from(path_str);
            let report = tokio::task::spawn_blocking(move || probe_llama_devices(&probe_path))
                .await
                .map_err(|e| format!("Device probe task error: {e}"))?;
            let devs = report
                .devices
                .into_iter()
                .map(|d| format!("{}: {}", d.id, d.description))
                .collect();
            (devs, report.diagnostic)
        } else {
            (Vec::new(), None)
        }
    } else {
        (Vec::new(), None)
    };

    Ok(ActiveRuntimeStatus {
        selected_mode: settings.compute_device,
        active_backend,
        gpu_available,
        cpu_runtime_version: cpu_ver,
        gpu_runtime_version: gpu_ver,
        active_install_path,
        note,
        detected_devices,
        runtime_diagnostic,
    })
}
#[tauri::command]
pub async fn unpack_saved_runtimes(state: State<'_, AppState>) -> Result<usize, String> {
    let list = ensure_unpacked_runtimes(&state)?;
    Ok(list.len())
}

#[tauri::command]
pub async fn run_model_prompt(
    state: State<'_, AppState>,
    prompt: String,
    max_tokens: Option<u32>,
) -> Result<RuntimeInferenceOutput, String> {
    if prompt.trim().is_empty() {
        return Err("Enter a prompt to run on the model.".to_string());
    }
    let profile = {
        let guard = state.loaded_model.lock().await;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "No model loaded. Inspect a .gguf model first.".to_string())?
    };

    if profile.format != ModelFormat::Gguf {
        return Err(
            "Direct LlamaCpp GPU/CPU runtime execution currently supports .gguf models."
                .to_string(),
        );
    }

    let settings = global_monitor().get_settings();
    let mut inference = global_monitor().get_inference_settings();
    if let Some(tokens) = max_tokens {
        inference.max_tokens = tokens.clamp(16, 8192);
    }

    let gpu_available = has_usable_gpu();
    let installed = ensure_unpacked_runtimes(&state)?;
    let (_cpu_ver, _gpu_ver, active_path, use_gpu, _backend, _note) = select_runtime_for_mode(
        &installed,
        settings.compute_device,
        settings.gpu_backend,
        gpu_available,
    );

    let runtime_path_str = active_path.ok_or_else(|| {
        "No LlamaCpp runtime installed yet. Go to Settings & Runtimes to install a GPU (CUDA/Vulkan) or CPU build."
            .to_string()
    })?;
    let runtime_path = PathBuf::from(&runtime_path_str);
    if find_llama_executable(&runtime_path).is_none() {
        return Err(format!(
            "No llama-completion.exe or llama-cli.exe found inside '{}'. Install a LlamaCpp binary zip (not just cudart DLLs).",
            runtime_path.display()
        ));
    }

    let threads = global_monitor().adaptive_worker_threads(true);
    let model_path = profile.path;
    let gpu_idx = settings.gpu_device_index;

    tokio::task::spawn_blocking(move || {
        run_gguf_with_runtime(
            &runtime_path,
            &model_path,
            &prompt,
            use_gpu,
            threads,
            gpu_idx,
            &inference,
        )
    })
    .await
    .map_err(|e| format!("Runtime task error: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_runtime_updates(
    state: State<'_, AppState>,
    force: bool,
) -> Result<Vec<RuntimeReleaseInfo>, String> {
    if !force {
        let cached = state.boot_updates.lock().await;
        if !cached.is_empty() {
            return Ok(cached.clone());
        }
    }
    let updates = state
        .runtime_mgr
        .check_updates_on_boot(force)
        .await
        .map_err(|e| e.to_string())?;
    *state.boot_updates.lock().await = updates.clone();
    Ok(updates)
}

#[tauri::command]
pub async fn get_recommended_runtimes(
    state: State<'_, AppState>,
    force: Option<bool>,
) -> Result<serde_json::Value, String> {
    let cap = profile_system();
    let force_refresh = force.unwrap_or(false);
    let mut fetch_error: Option<String> = None;
    let mut cached = state.boot_updates.lock().await;
    if force_refresh || cached.is_empty() {
        match state.runtime_mgr.check_updates_on_boot(force_refresh).await {
            Ok(updates) => *cached = updates,
            Err(e) => {
                if force_refresh {
                    return Err(e.to_string());
                }
                fetch_error = Some(e.to_string());
            }
        }
    }
    let recommended: Vec<RecommendedAsset> = RuntimeManager::recommend_assets(&cached, &cap);
    let installed = ensure_unpacked_runtimes(&state)?;

    Ok(serde_json::json!({
        "capability": cap,
        "recommended_assets": recommended,
        "installed": installed,
        "fetch_error": fetch_error
    }))
}

#[tauri::command]
pub async fn install_runtime_asset(
    state: State<'_, AppState>,
    runtime_id: String,
    version: String,
    asset: RuntimeReleaseAsset,
    expected_sha256: Option<String>,
) -> Result<String, String> {
    let (path, sha) = state
        .runtime_mgr
        .install_asset(&asset, expected_sha256.as_deref())
        .await
        .map_err(|e| e.to_string())?;

    let lower_name = asset.name.to_lowercase();
    let flavor = if lower_name.starts_with("cudart-") {
        "cudart-companion"
    } else if lower_name.contains("cuda") {
        "cuda-gpu"
    } else if lower_name.contains("vulkan") {
        "vulkan-gpu"
    } else {
        "cpu"
    };
    let stored_id = format!("{runtime_id}:{flavor}");

    state
        .storage
        .save_installed_runtime(&stored_id, &version, &sha, &path.to_string_lossy())
        .map_err(|e| e.to_string())?;

    Ok(format!(
        "Installed & unpacked {} ({}) as {} → {} (SHA-256: {})",
        asset.name,
        version,
        stored_id,
        path.display(),
        sha
    ))
}
