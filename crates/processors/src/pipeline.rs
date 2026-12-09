use crate::categories::CategoriesProcessor;
use crate::feedback::FeedbackProcessor;
use crate::indexed::{estimate_source_workload, IndexSource, IndexedProcessor};
use crate::readiness::ReadinessProcessor;
use crate::sort::SortProcessor;
use crate::stats::{PipelineStatsSnapshot, StatsAccumulator};
use crate::usability::UsabilityProcessor;
use core_types::{AppError, DataRecord, ResourceSnapshot, Result};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use storage::AppStorage;
use tokio::sync::mpsc;
use uuid::Uuid;

pub struct PipelineControl {
    pub cancel: Arc<AtomicBool>,
    pub sample_resources: Arc<dyn Fn() -> ResourceSnapshot + Send + Sync>,
    pub resolve_threads: Arc<dyn Fn(bool) -> usize + Send + Sync>,
}

struct BatchOutcome {
    unique: Vec<DataRecord>,
    dropped_ids: Vec<Uuid>,
    dropped_bytes: u64,
}
struct CommitOutcome {
    batch_num: usize,
    kept: usize,
    dropped: usize,
    dropped_bytes: u64,
    unique: Vec<DataRecord>,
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
            format!("Phase 1/6 (Examining): estimating workload & siphoning '{source_path}'..."),
        );

        let src_est = source.clone();
        let (est_records, est_bytes) =
            tokio::task::spawn_blocking(move || estimate_source_workload(&src_est))
                .await
                .unwrap_or((0, 0));

        let mut stats = StatsAccumulator::default();
        stats.set_estimated_totals(est_records, est_bytes);
        stats.set_run_id(&run_id);
        stats.set_phase(1, "Examining");
        if let Some(tx) = &progress_tx {
            let _ = tx.try_send(stats.snapshot());
        }

        let (batch_tx, mut batch_rx) = mpsc::channel::<Vec<DataRecord>>(16);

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

        let seen_fingerprints = Arc::new(Mutex::new(HashSet::<(u64, u64)>::new()));
       let mut processed_total = 0usize;
        let mut batch_num = 0usize;
        let mut pending_commit: Option<tokio::task::JoinHandle<Result<CommitOutcome>>> = None;

        while let Some(batch) = batch_rx.recv().await {
            if control.cancel.load(Ordering::Relaxed) {
                if let Some(handle) = pending_commit.take() {
                    if let Ok(Ok(done)) = handle.await {
                        processed_total += done.kept;
                    }
                }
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
                    "Batch #{batch_num} ({raw_len} items): Cleaning → Cleansing → Deduplicating → Categorizing → Scoring ({target_threads} threads)..."
                ),
            );

            let base_snap = stats.snapshot();
            let outcome = self
                .process_single_batch(
                    batch,
                    target_threads,
                    Arc::clone(&seen_fingerprints),
                    progress_tx.clone(),
                    base_snap,
                )
                .await?;

            if let Some(handle) = pending_commit.take() {
                let done = handle.await.map_err(|e| AppError::Processor {
                    stage: "storage",
                    message: format!("Commit task failed: {e}"),
                })??;
                processed_total += done.kept;
                stats.add_batch(&done.unique);
                stats.add_duplicates(done.dropped, done.dropped_bytes);
                stats.set_phase(6, "Scoring");
                let snap = stats.snapshot();
                emit_status(
                    &status_tx,
                    format!(
                        "Batch #{} committed — {} kept, {} dupes discarded, {} remaining ({} usable, {} dirty).",
                        done.batch_num,
                        done.kept,
                        done.dropped,
                        snap.remaining_records,
                        snap.usable_count,
                        snap.dirty_wasted_count
                    ),
                );
                if let Some(tx) = &progress_tx {
                    let _ = tx.try_send(snap);
                }
            }

            let store_commit = store.clone();
            let run_id_commit = run_id.clone();
            let cur_batch_num = batch_num;
            let next_total_hint = processed_total + outcome.unique.len();
            pending_commit = Some(tokio::task::spawn_blocking(move || {
                let kept = outcome.unique.len();
                let dropped = outcome.dropped_ids.len();
                store_commit.commit_batch_and_clear_staging(
                    &run_id_commit,
                    &outcome.unique,
                    next_total_hint,
                )?;
                store_commit.delete_staged_ids(&outcome.dropped_ids)?;
                Ok(CommitOutcome {
                    batch_num: cur_batch_num,
                    kept,
                    dropped,
                    dropped_bytes: outcome.dropped_bytes,
                    unique: outcome.unique,
                })
            }));

            tokio::task::yield_now().await;
        }

        if let Some(handle) = pending_commit.take() {
            let done = handle.await.map_err(|e| AppError::Processor {
                stage: "storage",
                message: format!("Final commit task failed: {e}"),
            })??;
            processed_total += done.kept;
            stats.add_batch(&done.unique);
            stats.add_duplicates(done.dropped, done.dropped_bytes);
            stats.set_phase(6, "Scoring");
            let snap = stats.snapshot();
            emit_status(
                &status_tx,
                format!(
                    "Batch #{} committed — {} kept, {} dupes discarded, {} remaining ({} usable, {} dirty).",
                    done.batch_num,
                    done.kept,
                    done.dropped,
                    snap.remaining_records,
                    snap.usable_count,
                    snap.dirty_wasted_count
                ),
            );
            if let Some(tx) = &progress_tx {
                let _ = tx.try_send(snap);
            }
        
        }

        match siphon_task.await {
            Ok(Ok(_)) => {
                store.mark_run_status(&run_id, "completed", processed_total)?;
                store.purge_temp_staging()?;
                stats.mark_complete();
                let final_snap = stats.snapshot();
                if let Some(tx) = &progress_tx {
                    let _ = tx.try_send(final_snap.clone());
                }
                Ok(final_snap)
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
        stats.set_run_id(run_id);
        stats.set_estimated_totals(already_processed + remaining_staged, 0);
        stats.set_phase(1, "Examining");
        if let Some(tx) = &progress_tx {
            let _ = tx.try_send(stats.snapshot());
        }

        let seen_fingerprints = Arc::new(Mutex::new(HashSet::<(u64, u64)>::new()));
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

            let base_snap = stats.snapshot();
            let outcome = self
                .process_single_batch(
                    batch,
                    target_threads,
                    Arc::clone(&seen_fingerprints),
                    progress_tx.clone(),
                    base_snap,
                )
                .await?;

            let kept = outcome.unique.len();
            let dropped = outcome.dropped_ids.len();
            processed_total += kept;

            store.commit_batch_and_clear_staging(run_id, &outcome.unique, processed_total)?;
            store.delete_staged_ids(&outcome.dropped_ids)?;

            stats.add_batch(&outcome.unique);
            stats.add_duplicates(dropped, outcome.dropped_bytes);
            stats.set_phase(6, "Scoring");
            let snap = stats.snapshot();

            emit_status(
                &status_tx,
                format!(
                    "Resume batch #{batch_num} committed — {kept} kept, {dropped} dupes discarded, {} remaining ({} usable, {} dirty).",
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
        stats.mark_complete();
        let final_snap = stats.snapshot();
        if let Some(tx) = &progress_tx {
            let _ = tx.try_send(final_snap.clone());
        }
        Ok(final_snap)
    }

    async fn process_single_batch(
        &self,
        batch: Vec<DataRecord>,
        target_threads: usize,
        seen_fingerprints: Arc<Mutex<HashSet<(u64, u64)>>>,
        progress_tx: Option<mpsc::Sender<PipelineStatsSnapshot>>,
        base_snap: PipelineStatsSnapshot,
    ) -> Result<BatchOutcome> {
        let sort = self.sort;
        let readiness = self.readiness.clone();
        let categories = self.categories;
        let usability = self.usability.clone();
        let feedback = self.feedback.clone();

        tokio::task::spawn_blocking(move || {
            crate::run_in_sized_pool(target_threads, move || {
                emit_phase(&progress_tx, &base_snap, 2, "Cleaning");
                let b = readiness.process_sync(batch)?;

                emit_phase(&progress_tx, &base_snap, 3, "Cleansing");
                let b = readiness.cleanse_sync(b)?;

                emit_phase(&progress_tx, &base_snap, 4, "Deduplicating");
                let dedup = {
                    let mut guard = seen_fingerprints.lock().unwrap_or_else(|e| e.into_inner());
                    sort.dedup_with_seen(&mut guard, b)?
                };

                emit_phase(&progress_tx, &base_snap, 5, "Categorizing");
                let b = categories.process_sync(dedup.unique)?;

                emit_phase(&progress_tx, &base_snap, 6, "Scoring");
                let b = usability.process_sync(b)?;
                let unique = feedback.process_sync(b)?;

                Ok(BatchOutcome {
                    unique,
                    dropped_ids: dedup.dropped_ids,
                    dropped_bytes: dedup.dropped_bytes,
                })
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
            if !snap.memory_pressure || resolved > 1 || snap.available_ram_mb >= 512 {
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

fn emit_phase(
    progress_tx: &Option<mpsc::Sender<PipelineStatsSnapshot>>,
    base: &PipelineStatsSnapshot,
    phase_index: usize,
    phase_name: &str,
) {
    if let Some(tx) = progress_tx {
        let mut snap = base.clone();
        snap.phase_index = phase_index;
        snap.phase_total = 6;
        snap.current_phase = phase_name.to_string();
        let _ = tx.try_send(snap);
    }
}

fn emit_status(status_tx: &Option<mpsc::Sender<String>>, msg: String) {
    if let Some(tx) = status_tx {
        let _ = tx.try_send(msg);
    }
}
