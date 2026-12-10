pub mod categories;
pub mod code_graph;
pub mod feedback;
pub mod indexed;
pub mod pipeline;
pub mod readiness;
pub mod sort;
pub mod stats;
pub mod usability;

use async_trait::async_trait;
use core_types::{DataRecord, Result};
use std::sync::{Arc, Mutex};

static CACHED_POOL: Mutex<Option<(usize, Arc<rayon::ThreadPool>)>> = Mutex::new(None);

fn get_or_build_pool(threads: usize) -> Arc<rayon::ThreadPool> {
    let target = threads.max(1);
    let mut guard = CACHED_POOL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((n, ref pool)) = *guard {
        if n == target {
            return Arc::clone(pool);
        }
    }
    let pool = Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(target)
            .build()
            .expect("Failed to create rayon worker pool"),
    );
    *guard = Some((target, Arc::clone(&pool)));
    pool
}

/// Runs CPU-bound batch work on a cached pool sized to `target_threads`.
pub fn run_in_sized_pool<F, R>(target_threads: usize, f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    get_or_build_pool(target_threads).install(f)
}

pub fn run_in_bounded_pool<F, R>(allow_burst: bool, f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let threads = if allow_burst {
        ((logical * 3) / 4).max(1)
    } else {
        (logical / 2).max(1)
    };
    run_in_sized_pool(threads, f)
}

#[async_trait]
pub trait DataProcessor: Send + Sync {
    fn name(&self) -> &'static str;
    async fn process_batch(&self, records: Vec<DataRecord>) -> Result<Vec<DataRecord>>;
}
