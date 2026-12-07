use crate::categories::CategoriesProcessor;
use crate::feedback::FeedbackProcessor;
use crate::indexed::{estimate_source_workload, IndexSource, IndexedProcessor};
use crate::readiness::ReadinessProcessor;
use crate::sort::SortProcessor;
use crate::stats::{PipelineStatsSnapshot, StatsAccumulator};
use crate::usability::UsabilityProcessor;
use core_types::{AppError, DataRecord, ResourceSnapshot, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use storage::AppStorage;
use tokio::sync::mpsc;

pub struct PipelineControl {
    pub cancel: Arc<AtomicBool>,
    pub sample_resources: Arc<dyn Fn() -> ResourceSnapshot + Send + Sync>,
    pub resolve_threads: Arc<dyn Fn(bool) -> usize + Send + Sync>,
}

pub struct ProcessingPipeline {
    pub indexed: IndexedProcessor,
    pub sort: SortProcessor,
    pub readiness: ReadinessProcessor,
    pub categories: CategoriesProcessor,
    pub usability: UsabilityProcessor,
    pub feedback: FeedbackProcessor,
}

impl Default for ProcessingPipeline {
    fn default() -> Self {
        Self {
            indexed: IndexedProcessor::default(),
            sort: SortProcessor,
            readiness: ReadinessProcessor::default(),
            categories: CategoriesProcessor,
            usability: UsabilityProcessor::default(),
            feedback: FeedbackProcessor::default(),
        }
    }
}

impl ProcessingPipeline {
    pub async fn run(
        &self,
        source: &IndexSource,
        store: &AppStorage,
        progress_tx: Option<mpsc::Sender<PipelineStatsSnapshot>>,
    ) -> Result<PipelineStatsSnapshot> {
        let cancel = Arc::new(AtomicBool::new(false));
        let control = PipelineControl {
            cancel,
            sample_resources: Arc::new(|| ResourceSnapshot {
                cpu_usage_pct: 0.0,
                logical_cores: 2,
                physical_cores: 2,
                total_ram_mb: 8192,
                available_ram_mb: 4096,
                used_ram_mb: 4096,
                ram_usage_pct: 50.0,
                safe_worker_threads: 1,
                memory_pressure: false,
                cpu_pressure: false,
                advisory: "Default".into(),
            }),
            resolve_threads: Arc::new(|_| 1),
        };
        self.run_controlled(source, store, "auto", "", &control, progress_tx, None)
            .await
    }

    pub async fn run_controlled(
        &self,
        source: &IndexSource,
        store: &AppStorage,
        source_kind: &str,
        source_path: &str,
        control: &PipelineControl,
        progress_tx: Option<mpsc::Sender<PipelineStatsSnapshot>>,
        status_tx: Option<mpsc::Sender<String>>,
    ) -> Result<PipelineStatsSnapshot> {
        let run_id = store.start_pipeline_run(source_kind, source_path)?;
        emit_status(
            &status_tx,
            format!("Estimating workload & siphoning data from '{source_path}'..."),
        );

        let src_est = source.clone();
        let (est_records, est_bytes) =
            tokio::task::spawn_blocking(move || estimate_source_workload(&src_est))
                .await
                .unwrap_or((0, 0));

        let mut stats = StatsAccumulator::default();
        stats.set_estimated_totals(est_records, est_bytes);
        if let Some(tx) = &progress_tx {
            let _ = tx.try_send(stats.snapshot());
        }

        let (batch_tx, mut batch_rx) = mpsc::channel::<Vec<DataRecord>>(2);

        let indexed = self.indexed.clone();
        let src_owned = source.clone();
        let store_owned = store.clone();
        let cancel_prod = control.cancel.clone();

        let siphon_task = tokio::task::spawn_blocking(move || {
            indexed.siphon_batches_sync(&src_owned, &store_owned, &cancel_prod, |batch| {
                batch_tx
                    .blocking_send(batch)
                    .map_err(|_| AppError::Cancelled("Pipeline stopped".into()))
            })
        });

        let mut processed_total = 0usize;
        let mut batch_num = 0usize;

        while let Some(batch) = batch_rx.recv().await {
            if control.cancel.load(Ordering::Relaxed) {
                store.mark_run_status(&run_id, "cancelled", processed_total)?;
                drop(batch_rx);
                let _ = siphon_task.await;
                return Err(AppError::Cancelled(format!(
                    "Aborted safely — {processed_total} records saved, remaining chunks staged for resume."
                )));
            }

            batch_num += 1;
            let raw_len = batch.len();
            let target_threads = self.throttle_if_needed(control, &status_tx).await?;
            emit_status(
                &status_tx,
                format!(
                    "Batch #{batch_num} ({raw_len} items): Sort → Readiness → Categories → Usability → Feedback ({target_threads} threads)..."
                ),
            );

            let b = self.process_single_batch(batch, target_threads).await?;
            processed_total += b.len();
            store.commit_batch_and_clear_staging(&run_id, &b, processed_total)?;
            stats.add_batch(&b);
            let snap = stats.snapshot();

            emit_status(
                &status_tx,
                format!(
                    "Batch #{batch_num} committed — {processed_total} processed, {} remaining ({} usable, {} dirty).",
                    snap.remaining_records, snap.usable_count, snap.dirty_wasted_count
                ),
            );

            if let Some(tx) = &progress_tx {
                let _ = tx.try_send(snap);
            }
            tokio::task::yield_now().await;
        }

        match siphon_task.await {
            Ok(Ok(_)) => {
                store.mark_run_status(&run_id, "completed", processed_total)?;
                store.purge_temp_staging()?;
                Ok(stats.snapshot())
            }
            Ok(Err(AppError::Cancelled(msg))) => {
                store.mark_run_status(&run_id, "cancelled", processed_total)?;
                Err(AppError::Cancelled(format!(
                    "{msg} ({processed_total} records preserved)"
                )))
            }
            Ok(Err(e)) => {
                store.mark_run_status(&run_id, "cancelled", processed_total)?;
                Err(e)
            }
            Err(e) => {
                store.mark_run_status(&run_id, "cancelled", processed_total)?;
                Err(AppError::Processor {
                    stage: "indexed",
                    message: format!("Siphon worker failed: {e}"),
                })
            }
        }
    }

    pub async fn resume_controlled(
        &self,
        run_id: &str,
        already_processed: usize,
        store: &AppStorage,
        control: &PipelineControl,
        progress_tx: Option<mpsc::Sender<PipelineStatsSnapshot>>,
        status_tx: Option<mpsc::Sender<String>>,
    ) -> Result<PipelineStatsSnapshot> {
        store.mark_run_status(run_id, "running", already_processed)?;
        let remaining_staged = store
            .get_resumable_run()
            .ok()
            .flatten()
            .map(|r| r.remaining_staged)
            .unwrap_or(0);

        let mut stats = StatsAccumulator::default();
        stats.seed_processed_count(already_processed);
        stats.set_estimated_totals(already_processed + remaining_staged, 0);
        if let Some(tx) = &progress_tx {
            let _ = tx.try_send(stats.snapshot());
        }

        let mut processed_total = already_processed;
        let mut batch_num = 0usize;

        loop {
            if control.cancel.load(Ordering::Relaxed) {
                store.mark_run_status(run_id, "cancelled", processed_total)?;
                return Err(AppError::Cancelled(format!(
                    "Paused safely — {processed_total} records saved."
                )));
            }

            let batch = store.load_staged_batch(self.indexed.batch_size)?;
            if batch.is_empty() {
                break;
            }

            batch_num += 1;
            let raw_len = batch.len();
            let target_threads = self.throttle_if_needed(control, &status_tx).await?;
            emit_status(
                &status_tx,
                format!("Resuming batch #{batch_num} ({raw_len} staged items, {target_threads} threads)..."),
            );

            let b = self.process_single_batch(batch, target_threads).await?;
            processed_total += b.len();
            store.commit_batch_and_clear_staging(run_id, &b, processed_total)?;
            stats.add_batch(&b);
            let snap = stats.snapshot();

            emit_status(
                &status_tx,
                format!(
                    "Resume batch #{batch_num} committed — {processed_total} processed, {} remaining ({} usable, {} dirty).",
                    snap.remaining_records, snap.usable_count, snap.dirty_wasted_count
                ),
            );

            if let Some(tx) = &progress_tx {
                let _ = tx.try_send(snap);
            }
            tokio::task::yield_now().await;
        }

        store.mark_run_status(run_id, "completed", processed_total)?;
        store.purge_temp_staging()?;
        Ok(stats.snapshot())
    }

    async fn process_single_batch(
        &self,
        batch: Vec<DataRecord>,
        target_threads: usize,
    ) -> Result<Vec<DataRecord>> {
        let sort = self.sort;
        let readiness = self.readiness.clone();
        let categories = self.categories;
        let usability = self.usability.clone();
        let feedback = self.feedback.clone();

        tokio::task::spawn_blocking(move || {
            crate::run_in_sized_pool(target_threads, move || {
                let b = sort.process_sync(batch)?;
                let b = readiness.process_sync(b)?;
                let b = categories.process_sync(b)?;
                let b = usability.process_sync(b)?;
                feedback.process_sync(b)
            })
        })
        .await
        .map_err(|e| AppError::Processor {
            stage: "pipeline",
            message: format!("Batch worker failed: {e}"),
        })?
    }

    async fn throttle_if_needed(
        &self,
        control: &PipelineControl,
        status_tx: &Option<mpsc::Sender<String>>,
    ) -> Result<usize> {
        for attempt in 0..20 {
            if control.cancel.load(Ordering::Relaxed) {
                return Err(AppError::Cancelled("Cancelled by user".into()));
            }
            let resolved = (control.resolve_threads)(true);
            let snap = (control.sample_resources)();
            if !snap.memory_pressure || resolved > 1 {
                return Ok(resolved);
            }
            if attempt == 0 {
                emit_status(
                    status_tx,
                    format!(
                        "RAM Guard pausing briefly — Free RAM {} MB...",
                        snap.available_ram_mb
                    ),
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        Ok((control.resolve_threads)(false))
    }
}

fn emit_status(status_tx: &Option<mpsc::Sender<String>>, msg: String) {
    if let Some(tx) = status_tx {
        let _ = tx.try_send(msg);
    }
}
