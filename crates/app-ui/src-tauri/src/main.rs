#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

mod state;

use core_types::{
    AppError, ModelInferenceSettings, ResourceSnapshot, ResumableRunInfo, UserResourceSettings,
};

use model_engine::hardware::{global_monitor, match_model_fit, profile_system, SystemCapability};
use model_engine::loader::{deep_inspect_model_controlled, DeepModelReport};
use model_engine::runtime_mgr::RuntimeManager;
use processors::indexed::{estimate_source_workload, IndexSource};
use processors::pipeline::{PipelineControl, ProcessingPipeline};
use processors::stats::PipelineStatsSnapshot;
use state::AppState;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use storage::AppStorage;
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::Mutex;

#[tauri::command]
async fn get_live_resources() -> ResourceSnapshot {
    global_monitor().sample()
}

#[tauri::command]
async fn cancel_pipeline(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_pipeline.store(true, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
async fn cancel_model_inspect(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_model_scan.store(true, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
async fn get_resumable_run(state: State<'_, AppState>) -> Result<Option<ResumableRunInfo>, String> {
    state.storage.get_resumable_run().map_err(|e| e.to_string())
}

#[tauri::command]
async fn discard_resumable_run(state: State<'_, AppState>) -> Result<(), String> {
    state
        .storage
        .discard_resumable_run()
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn resume_data_pipeline(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<PipelineStatsSnapshot, String> {
    let run = state
        .storage
        .get_resumable_run()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "No resumable run found.".to_string())?;

    state.cancel_pipeline.store(false, Ordering::Relaxed);
    let _ = app.emit(
        "pipeline-status",
        format!(
            "Resuming from {} saved records ({} remaining)...",
            run.records_processed, run.remaining_staged
        ),
    );

    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let app_handle = app.clone();
    tokio::spawn(async move {
        while let Some(snap) = rx.recv().await {
            let _ = app_handle.emit("pipeline-progress", &snap);
        }
    });

    let (stx, mut srx) = tokio::sync::mpsc::channel(32);
    let app_status = app.clone();
    tokio::spawn(async move {
        while let Some(msg) = srx.recv().await {
            let _ = app_status.emit("pipeline-status", &msg);
        }
    });

    let control = PipelineControl {
        cancel: state.cancel_pipeline.clone(),
        sample_resources: Arc::new(|| global_monitor().sample()),
        resolve_threads: Arc::new(|_| global_monitor().pipeline_worker_threads()),
    };
    let pipeline = ProcessingPipeline::default();
    pipeline
        .resume_controlled(
            &run.run_id,
            run.records_processed,
            &state.storage,
            &control,
            Some(tx),
            Some(stx),
        )
        .await
        .map_err(|e| match e {
            AppError::Cancelled(msg) => msg,
            other => other.to_string(),
        })
}

#[tauri::command]
async fn get_system_capability(model_gb: Option<f32>, training: Option<bool>) -> serde_json::Value {
    let cap: SystemCapability = profile_system();
    let fit = model_gb.map(|gb| match_model_fit(&cap, gb, training.unwrap_or(false)));
    serde_json::json!({ "capability": cap, "model_fit": fit })
}

#[allow(dead_code)]
fn has_allowed_ext(path: &std::path::Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| allowed.iter().any(|a| ext.eq_ignore_ascii_case(a)))
        .unwrap_or(false)
}

const BLOCKED_BINARY_EXTS: &[&str] = &[
    "exe", "dll", "sys", "msi", "bat", "cmd", "ps1", "bin", "iso", "img", "zip", "7z", "rar",
    "tar", "gz", "xz", "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "mp3", "mp4", "wav",
    "flac", "avi", "mkv", "mov",
];

fn is_blocked_binary(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            BLOCKED_BINARY_EXTS
                .iter()
                .any(|b| ext.eq_ignore_ascii_case(b))
        })
        .unwrap_or(false)
}

fn build_index_source(path: &PathBuf) -> Result<IndexSource, String> {
    if !path.exists() {
        return Err(format!("Path does not exist: {}", path.display()));
    }
    if path.is_dir() {
        return Ok(IndexSource::Directory(path.clone()));
    }
    if is_blocked_binary(path) {
        return Err("Blocked binary/media file — not usable plain-English data.".into());
    }
    Ok(
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_lowercase())
            .as_deref()
        {
            Some("db" | "sqlite" | "sqlite3") => IndexSource::HisterSqlite {
                db_path: path.clone(),
                table_name: "pages".into(),
                url_column: "url".into(),
                content_column: "content".into(),
            },
            Some("json") => IndexSource::JsonFile(path.clone()),
            Some("jsonl") => IndexSource::JsonlFile(path.clone()),
            Some("csv") => IndexSource::CsvFile {
                path: path.clone(),
                delimiter: b',',
            },
            Some("tsv") => IndexSource::CsvFile {
                path: path.clone(),
                delimiter: b'\t',
            },
            Some("xlsx" | "xls" | "xlsm" | "xlsb" | "ods") => IndexSource::ExcelFile(path.clone()),
            _ => IndexSource::TextFile(path.clone()),
        },
    )
}

#[tauri::command]
async fn preview_data_source(source_path: String) -> Result<serde_json::Value, String> {
    let path = PathBuf::from(&source_path);
    let source = build_index_source(&path)?;
    let (estimated_records, total_bytes) =
        tokio::task::spawn_blocking(move || estimate_source_workload(&source))
            .await
            .map_err(|e| format!("Preview estimate failed: {e}"))?;

    Ok(serde_json::json!({
        "source_path": source_path,
        "estimated_records": estimated_records,
        "total_bytes": total_bytes
    }))
}

#[tauri::command]
async fn pick_data_file(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Select Readable Data File")
        .add_filter(
            "All Readable Data",
            &[
                "txt", "md", "json", "jsonl", "csv", "tsv", "xlsx", "xls", "xlsm", "xlsb", "ods",
                "html", "htm", "xml", "log", "db", "sqlite", "sqlite3",
            ],
        )
        .add_filter(
            "Spreadsheets & Tables",
            &["csv", "tsv", "xlsx", "xls", "xlsm", "xlsb", "ods"],
        )
        .add_filter(
            "Text & Structured",
            &["txt", "md", "json", "jsonl", "html", "htm", "xml", "log"],
        )
        .add_filter("Databases", &["db", "sqlite", "sqlite3"])
        .pick_file()
        .await;

    let Some(handle) = picked else {
        return Ok(None);
    };
    let path = handle.path();
    if is_blocked_binary(path) {
        return Err(
            "Blocked binary/media file. Choose a text, CSV, Excel, JSON, or SQLite file.".into(),
        );
    }
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[tauri::command]
async fn pick_data_folder(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Select Scraped Text/HTML Folder")
        .pick_folder()
        .await;

    Ok(picked.map(|h| h.path().to_string_lossy().into_owned()))
}

#[tauri::command]
async fn pick_model_file(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Select AI Model (.gguf, .safetensors, .onnx)")
        .add_filter(
            "AI Models (*.gguf, *.safetensors, *.onnx)",
            &["gguf", "safetensors", "onnx"],
        )
        .pick_file()
        .await;

    Ok(picked.map(|h| h.path().to_string_lossy().into_owned()))
}

#[tauri::command]
async fn open_capability_popout(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("machine-capability") {
        let _ = win.set_focus();
        return Ok(());
    }
    let popout = WebviewWindowBuilder::new(
        &app,
        "machine-capability",
        WebviewUrl::App("capability.html".into()),
    )
    .title("Machine Capability & Model Fit")
    .inner_size(390.0, 560.0)
    .transparent(true)
    .resizable(true)
    .always_on_top(true)
    .focused(true)
    .build()
    .map_err(|e| e.to_string())?;

    apply_windows_glass(&popout);

    if let Some(main_win) = app.get_webview_window("main") {
        let _ = main_win.set_enabled(false);
        let app_handle = app.clone();
        popout.on_window_event(move |event| {
            if let tauri::WindowEvent::Destroyed = event {
                if let Some(main) = app_handle.get_webview_window("main") {
                    let _ = main.set_enabled(true);
                    let _ = main.set_focus();
                }
            }
        });
    }

    Ok(())
}
#[tauri::command]
async fn run_data_pipeline(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    source_kind: String,
    source_path: String,
) -> Result<PipelineStatsSnapshot, String> {
    let path = PathBuf::from(&source_path);
    let source = build_index_source(&path)?;
    let _ = app.emit(
        "pipeline-status",
        "Starting upload — siphoning, sorting, cleaning, and scoring usability...",
    );

    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let app_handle = app.clone();
    tokio::spawn(async move {
        while let Some(snap) = rx.recv().await {
            let _ = app_handle.emit("pipeline-progress", &snap);
        }
    });

    let (stx, mut srx) = tokio::sync::mpsc::channel(32);
    let app_status = app.clone();
    tokio::spawn(async move {
        while let Some(msg) = srx.recv().await {
            let _ = app_status.emit("pipeline-status", &msg);
        }
    });

    state.cancel_pipeline.store(false, Ordering::Relaxed);
    let control = PipelineControl {
        cancel: state.cancel_pipeline.clone(),
        sample_resources: Arc::new(|| global_monitor().sample()),
        resolve_threads: Arc::new(|_| global_monitor().pipeline_worker_threads()),
    };
    let pipeline = ProcessingPipeline::default();
    let result = pipeline
        .run_controlled(
            &source,
            &state.storage,
            &source_kind,
            &source_path,
            &control,
            Some(tx),
            Some(stx),
        )
        .await
        .map_err(|e| match e {
            AppError::Cancelled(msg) => msg,
            other => other.to_string(),
        })?;

    let _ = app.emit("pipeline-status", "Pipeline complete.");
    Ok(result)
}

#[tauri::command]
async fn load_and_inspect_model(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    model_path: String,
) -> Result<DeepModelReport, String> {
    state.cancel_model_scan.store(false, Ordering::Relaxed);
    let cancel_flag = state.cancel_model_scan.clone();
    let app_handle = app.clone();
    let report = tokio::task::spawn_blocking(move || {
        deep_inspect_model_controlled(&model_path, &cancel_flag, |ev| {
            let _ = app_handle.emit("model-inspect-progress", &ev);
        })
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
    .map_err(|e| e.to_string())?;
*state.llama_server.lock().await = None;
    *state.loaded_model.lock().await = Some(report.profile.clone());
    
    Ok(report)
}

fn apply_windows_glass(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        if window_vibrancy::apply_acrylic(window, Some((12, 16, 25, 205))).is_err() {
            let _ = window_vibrancy::apply_mica(window, Some(true));
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

fn main() {
    model_engine::hardware::init_global_thread_limits();

    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;

            let storage =
                AppStorage::open(data_dir.join("pipeline.db")).expect("Failed to open SQLite DB");

            if let Ok(Some(saved_res)) =
                storage.load_json_setting::<UserResourceSettings>("resource_settings")
            {
                global_monitor().set_settings(saved_res);
            }
            if let Ok(Some(saved_inf)) =
                storage.load_json_setting::<ModelInferenceSettings>("inference_settings")
            {
                global_monitor().set_inference_settings(saved_inf);
            }

            let runtime_mgr = RuntimeManager::new(data_dir.join("runtimes"))
                .expect("Failed to init runtime manager");

            let state = AppState {
                data_dir,
                storage,
                runtime_mgr,
                loaded_model: Arc::new(Mutex::new(None)),
                llama_server: Arc::new(Mutex::new(None)),
                boot_updates: Arc::new(Mutex::new(Vec::new())),
                cancel_pipeline: Arc::new(AtomicBool::new(false)),
                cancel_model_scan: Arc::new(AtomicBool::new(false)),
                cancel_hub_download: Arc::new(AtomicBool::new(false)),
            };
            app.manage(state);

            if let Some(main_win) = app.get_webview_window("main") {
                apply_windows_glass(&main_win);
            }

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let st: State<'_, AppState> = handle.state();
                if let Ok(updates) = st.runtime_mgr.check_updates_on_boot(false).await {
                    *st.boot_updates.lock().await = updates.clone();
                    let _ = handle.emit("runtime-updates-ready", &updates);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_system_capability,
            get_live_resources,
            open_capability_popout,
            preview_data_source,
            run_data_pipeline,
            cancel_pipeline,
            get_resumable_run,
            resume_data_pipeline,
            discard_resumable_run,
            pick_data_file,
            pick_data_folder,
            pick_model_file,
            load_and_inspect_model,
            cancel_model_inspect,
            commands::feedback::get_feedback_queue,
            commands::feedback::decide_feedback_record,
            commands::feedback::bulk_approve_feedback,
            commands::ingestion::crawl_loaded_model_targets,
            commands::ingestion::run_model_ingestion,
            commands::evaluation::check_loaded_model_health,
            commands::evaluation::run_model_evaluation,
            commands::catalog::create_data_card,
            commands::catalog::list_data_cards,
            commands::catalog::delete_data_card,
            commands::runtimes::check_runtime_updates,
            commands::runtimes::get_recommended_runtimes,
            commands::runtimes::install_runtime_asset,
            commands::runtimes::get_active_runtime_status,
            commands::runtimes::unpack_saved_runtimes,
            commands::runtimes::run_model_prompt,
            commands::runtimes::run_model_chat,
            commands::runtimes::start_llama_server_session,
            commands::runtimes::stop_llama_server_session,
            commands::runtimes::open_llama_server_webui,
            commands::runtimes::open_llama_server_webui,
            commands::model_session::get_model_session_descriptor,
            commands::model_session::start_model_session,
            commands::model_session::stop_model_session,
            commands::model_session::run_unified_chat,
            
            commands::model_session::set_active_loaded_model,
            commands::hub::search_hub_models,
            commands::graph::pick_code_path,
            commands::graph::analyze_code_graph,
            commands::graph::get_dataset_graph,
            commands::graph::get_model_target_graph,
            commands::hub::get_hub_model_files,
            commands::hub::download_hub_model,
            commands::hub::cancel_hub_download,
            commands::hub::list_downloaded_models,
            commands::hub::open_app_data_folder,
            commands::settings::get_resource_settings,
            commands::settings::save_resource_settings,
            commands::settings::get_inference_settings,
            commands::settings::save_inference_settings,
        ])
       .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(st) = app_handle.try_state::<AppState>() {
                    if let Ok(mut guard) = st.llama_server.try_lock() {
                        *guard = None;
                    }
                }
            }
        });
}
