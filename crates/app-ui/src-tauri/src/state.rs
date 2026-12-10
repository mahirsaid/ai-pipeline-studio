use model_engine::loader::LoadedModelProfile;
use model_engine::runtime_mgr::{LlamaServerHandle, RuntimeManager, RuntimeReleaseInfo};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use storage::AppStorage;
use tokio::sync::Mutex;

pub(crate) struct AppState {
    pub(crate) data_dir: PathBuf,
    pub(crate) storage: AppStorage,
    pub(crate) runtime_mgr: RuntimeManager,
    pub(crate) loaded_model: Arc<Mutex<Option<LoadedModelProfile>>>,
    pub(crate) boot_updates: Arc<Mutex<Vec<RuntimeReleaseInfo>>>,
    pub(crate) cancel_pipeline: Arc<AtomicBool>,
    pub(crate) cancel_model_scan: Arc<AtomicBool>,
    pub(crate) cancel_hub_download: Arc<AtomicBool>,
    pub(crate) llama_server: Arc<Mutex<Option<LlamaServerHandle>>>,
}
