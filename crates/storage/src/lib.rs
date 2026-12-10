pub mod data_catalog;
pub mod feedback_store;
use core_types::{
    AppError, DataRecord, ModelEvaluation, PipelineStage, Result, ResumableRunInfo, UsabilityReport,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Thread-safe SQLite store using WAL mode and FTS5 indexing.
/// Uses parameterized queries exclusively to prevent SQL injection.
#[derive(Clone)]
pub struct AppStorage {
    conn: Arc<Mutex<Connection>>,
}

impl AppStorage {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(db_path).map_err(|e| AppError::Storage(e.to_string()))?;

        // WAL mode allows concurrent reads (UI stats) while processors write batches.
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn save_json_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let json = serde_json::to_string(value).map_err(|e| AppError::Storage(e.to_string()))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT OR REPLACE INTO app_settings (key, value_json, updated_at) VALUES (?1, ?2, unixepoch())",
            params![key, json],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_json_setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        match raw {
            Some(s) => {
                let parsed =
                    serde_json::from_str(&s).map_err(|e| AppError::Storage(e.to_string()))?;
                Ok(Some(parsed))
            }
            None => Ok(None),
        }
    }

    pub fn stage_temp_batch(&self, records: &[DataRecord]) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO temp_staging (id, source_uri, payload) VALUES (?1, ?2, ?3)")
                .map_err(|e| AppError::Storage(e.to_string()))?;
            for r in records {
                stmt.execute(params![r.id.to_string(), r.source_uri, r.raw_content])
                    .map_err(|e| AppError::Storage(e.to_string()))?;
            }
        }
        tx.commit().map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn start_pipeline_run(&self, source_kind: &str, source_path: &str) -> Result<String> {
        let run_id = Uuid::new_v4().to_string();
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE pipeline_runs SET status = 'cancelled', updated_at = unixepoch() WHERE status = 'running'",
            [],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO pipeline_runs (run_id, source_kind, source_path, status, records_processed) VALUES (?1, ?2, ?3, 'running', 0)",
            params![run_id, source_kind, source_path],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(run_id)
    }

    pub fn mark_run_status(
        &self,
        run_id: &str,
        status: &str,
        records_processed: usize,
    ) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE pipeline_runs SET status = ?1, records_processed = ?2, updated_at = unixepoch() WHERE run_id = ?3",
            params![status, records_processed as i64, run_id],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Commits processed records to data_records + FTS5 and removes only those IDs from temp_staging.
    pub fn commit_batch_and_clear_staging(
        &self,
        run_id: &str,
        records: &[DataRecord],
        total_processed: usize,
    ) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        {
            let mut stmt = tx
                .prepare(
                    r#"
                    INSERT INTO data_records (
                     id, source_uri, raw_content, cleaned_content, categories_json,
                     readability_score, noise_ratio, is_usable, flags_json, stage, run_id
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(id) DO UPDATE SET
                     cleaned_content = excluded.cleaned_content,
                     categories_json = excluded.categories_json,
                     readability_score = excluded.readability_score,
                     noise_ratio = excluded.noise_ratio,
                     is_usable = excluded.is_usable,
                     flags_json = excluded.flags_json,
                     stage = excluded.stage,
                     run_id = excluded.run_id,
                     updated_at = unixepoch()
                    "#,
                )
                .map_err(|e| AppError::Storage(e.to_string()))?;

            let mut fts_del = tx
                .prepare("DELETE FROM records_fts WHERE record_id = ?1")
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mut fts_ins = tx
                .prepare("INSERT INTO records_fts (record_id, content) VALUES (?1, ?2)")
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mut del_stage = tx
                .prepare("DELETE FROM temp_staging WHERE id = ?1")
                .map_err(|e| AppError::Storage(e.to_string()))?;

            for r in records {
                let id_str = r.id.to_string();
                let cats = serde_json::to_string(&r.categories)
                    .map_err(|e| AppError::Storage(e.to_string()))?;
                let flags = serde_json::to_string(&r.usability.flags)
                    .map_err(|e| AppError::Storage(e.to_string()))?;
                let stage = serde_json::to_string(&r.stage)
                    .map_err(|e| AppError::Storage(e.to_string()))?;

                stmt.execute(params![
                    id_str,
                    r.source_uri,
                    r.raw_content,
                    r.cleaned_content,
                    cats,
                    r.usability.readability_score,
                    r.usability.noise_ratio,
                    if r.usability.is_usable { 1 } else { 0 },
                    flags,
                    stage,
                    run_id
                ])
                .map_err(|e| AppError::Storage(e.to_string()))?;

                let searchable = r.cleaned_content.as_deref().unwrap_or(&r.raw_content);
                fts_del
                    .execute(params![id_str])
                    .map_err(|e| AppError::Storage(e.to_string()))?;
                fts_ins
                    .execute(params![id_str, searchable])
                    .map_err(|e| AppError::Storage(e.to_string()))?;
                del_stage
                    .execute(params![id_str])
                    .map_err(|e| AppError::Storage(e.to_string()))?;
            }

            tx.execute(
                "UPDATE pipeline_runs SET records_processed = ?1, updated_at = unixepoch() WHERE run_id = ?2",
                params![total_processed as i64, run_id],
            )
            .map_err(|e| AppError::Storage(e.to_string()))?;
        }

        tx.commit().map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_staged_batch(&self, limit: usize) -> Result<Vec<DataRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare("SELECT id, source_uri, payload FROM temp_staging ORDER BY created_at ASC, rowid ASC LIMIT ?1")
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut batch = Vec::new();
        for row in rows {
            let (id_str, source_uri, raw_content) =
                row.map_err(|e| AppError::Storage(e.to_string()))?;
            let id = Uuid::parse_str(&id_str).map_err(|e| AppError::Storage(e.to_string()))?;
            batch.push(DataRecord {
                id,
                source_uri,
                raw_content,
                cleaned_content: None,
                categories: Vec::new(),
                usability: UsabilityReport::default(),
                stage: PipelineStage::Indexed,
            });
        }
        Ok(batch)
    }
    pub fn delete_staged_ids(&self, ids: &[Uuid]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare("DELETE FROM temp_staging WHERE id = ?1")
                .map_err(|e| AppError::Storage(e.to_string()))?;
            for id in ids {
                stmt.execute(params![id.to_string()])
                    .map_err(|e| AppError::Storage(e.to_string()))?;
            }
        }
        tx.commit().map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }
    pub fn get_resumable_run(&self) -> Result<Option<ResumableRunInfo>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let remaining: i64 = conn
            .query_row("SELECT COUNT(*) FROM temp_staging", [], |r| r.get(0))
            .unwrap_or(0);
        if remaining <= 0 {
            return Ok(None);
        }
        let info = conn
            .query_row(
                "SELECT run_id, source_kind, source_path, status, records_processed FROM pipeline_runs WHERE status IN ('cancelled', 'running') ORDER BY updated_at DESC LIMIT 1",
                [],
                |row| {
                    Ok(ResumableRunInfo {
                        run_id: row.get(0)?,
                        source_kind: row.get(1)?,
                        source_path: row.get(2)?,
                        status: row.get(3)?,
                        records_processed: row.get::<_, i64>(4)? as usize,
                        remaining_staged: remaining as usize,
                    })
                },
            )
            .optional()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(info)
    }

    pub fn discard_resumable_run(&self) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute("DELETE FROM temp_staging", [])
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE pipeline_runs SET status = 'discarded', updated_at = unixepoch() WHERE status IN ('cancelled', 'running')",
            [],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn save_installed_runtime(
        &self,
        runtime_id: &str,
        version: &str,
        sha256: &str,
        install_path: &str,
    ) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            r#"
            INSERT OR REPLACE INTO runtime_registry
                (runtime_id, version, sha256, install_path, last_checked_at)
            VALUES (?1, ?2, ?3, ?4, unixepoch())
            "#,
            params![runtime_id, version, sha256, install_path],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn get_installed_runtimes(&self) -> Result<Vec<(String, String, String, String)>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare("SELECT runtime_id, version, sha256, install_path FROM runtime_registry")
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| AppError::Storage(e.to_string()))?);
        }
        Ok(out)
    }
    pub fn remove_installed_runtime(&self, runtime_id: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            "DELETE FROM runtime_registry WHERE runtime_id = ?1",
            params![runtime_id],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    fn init_schema(&self) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT (unixepoch())
            );

            CREATE TABLE IF NOT EXISTS temp_staging (
                id TEXT PRIMARY KEY,
                source_uri TEXT NOT NULL,
                payload TEXT NOT NULL,
                created_at INTEGER NOT NULL DEFAULT (unixepoch())
            );

            CREATE TABLE IF NOT EXISTS data_records (
                id TEXT PRIMARY KEY,
                source_uri TEXT NOT NULL,
                raw_content TEXT NOT NULL,
                cleaned_content TEXT,
                categories_json TEXT NOT NULL,
                readability_score REAL NOT NULL,
                noise_ratio REAL NOT NULL,
                is_usable INTEGER NOT NULL,
                flags_json TEXT NOT NULL,
                stage TEXT NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT (unixepoch())
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS records_fts USING fts5(
                record_id UNINDEXED,
                content,
                tokenize='porter unicode61'
            );

            CREATE TABLE IF NOT EXISTS model_evaluations (
                id TEXT PRIMARY KEY,
                model_name TEXT NOT NULL,
                model_format TEXT NOT NULL,
                integrity_ok INTEGER NOT NULL,
                nan_tensor_count INTEGER NOT NULL,
                perplexity_before REAL NOT NULL,
                perplexity_after REAL NOT NULL,
                kl_divergence REAL NOT NULL,
                intelligence_delta REAL NOT NULL,
                summary TEXT NOT NULL,
                evaluated_at INTEGER NOT NULL DEFAULT (unixepoch())
            );

            CREATE TABLE IF NOT EXISTS runtime_registry (
                runtime_id TEXT PRIMARY KEY,
                version TEXT NOT NULL,
                sha256 TEXT NOT NULL,
                install_path TEXT NOT NULL,
                last_checked_at INTEGER NOT NULL
            );
CREATE TABLE IF NOT EXISTS data_cards (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             category TEXT NOT NULL,
             source_path TEXT NOT NULL,
             created_at INTEGER NOT NULL DEFAULT (unixepoch()),
             total_records INTEGER NOT NULL,
             approved_records INTEGER NOT NULL,
             usable_records INTEGER NOT NULL,
             duplicates_discarded INTEGER NOT NULL DEFAULT 0,
             avg_readability REAL NOT NULL,
             file_types_json TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS data_card_records (
             card_id TEXT NOT NULL REFERENCES data_cards(id) ON DELETE CASCADE,
             record_id TEXT NOT NULL,
             PRIMARY KEY (card_id, record_id)
         );
            CREATE TABLE IF NOT EXISTS pipeline_runs (
                run_id TEXT PRIMARY KEY,
                source_kind TEXT NOT NULL,
                source_path TEXT NOT NULL,
                status TEXT NOT NULL,
                records_processed INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT (unixepoch())
            );
            "#,
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        let has_run_id: bool = {
            let mut stmt = conn
                .prepare("PRAGMA table_info(data_records)")
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mut rows = stmt
                .query([])
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mut found = false;
            while let Some(row) = rows.next().map_err(|e| AppError::Storage(e.to_string()))? {
                if row.get::<_, String>(1).unwrap_or_default() == "run_id" {
                    found = true;
                    break;
                }
            }
            found
        };
        if !has_run_id {
            conn.execute("ALTER TABLE data_records ADD COLUMN run_id TEXT", [])
                .map_err(|e| AppError::Storage(e.to_string()))?;
        }
        Ok(())
    }

    /// Stage raw siphoned chunks on disk instead of holding large datasets in RAM.
    pub fn stage_temp_chunk(&self, id: Uuid, source_uri: &str, payload: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT OR REPLACE INTO temp_staging (id, source_uri, payload) VALUES (?1, ?2, ?3)",
            params![id.to_string(), source_uri, payload],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn purge_temp_staging(&self) -> Result<usize> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let deleted = conn
            .execute("DELETE FROM temp_staging", [])
            .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(deleted)
    }

    /// Persist a batch of processed records inside a single transaction for speed.
    pub fn upsert_records(&self, records: &[DataRecord]) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        {
            let mut stmt = tx
                .prepare(
                    r#"
                    INSERT INTO data_records (
                        id, source_uri, raw_content, cleaned_content, categories_json,
                        readability_score, noise_ratio, is_usable, flags_json, stage
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                    ON CONFLICT(id) DO UPDATE SET
                        cleaned_content = excluded.cleaned_content,
                        categories_json = excluded.categories_json,
                        readability_score = excluded.readability_score,
                        noise_ratio = excluded.noise_ratio,
                        is_usable = excluded.is_usable,
                        flags_json = excluded.flags_json,
                        stage = excluded.stage,
                        updated_at = unixepoch()
                    "#,
                )
                .map_err(|e| AppError::Storage(e.to_string()))?;

            let mut fts_del = tx
                .prepare("DELETE FROM records_fts WHERE record_id = ?1")
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mut fts_ins = tx
                .prepare("INSERT INTO records_fts (record_id, content) VALUES (?1, ?2)")
                .map_err(|e| AppError::Storage(e.to_string()))?;

            for r in records {
                let id_str = r.id.to_string();
                let cats = serde_json::to_string(&r.categories)
                    .map_err(|e| AppError::Storage(e.to_string()))?;
                let flags = serde_json::to_string(&r.usability.flags)
                    .map_err(|e| AppError::Storage(e.to_string()))?;
                let stage = serde_json::to_string(&r.stage)
                    .map_err(|e| AppError::Storage(e.to_string()))?;

                stmt.execute(params![
                    id_str,
                    r.source_uri,
                    r.raw_content,
                    r.cleaned_content,
                    cats,
                    r.usability.readability_score,
                    r.usability.noise_ratio,
                    if r.usability.is_usable { 1 } else { 0 },
                    flags,
                    stage
                ])
                .map_err(|e| AppError::Storage(e.to_string()))?;

                let searchable = r.cleaned_content.as_deref().unwrap_or(&r.raw_content);
                fts_del
                    .execute(params![id_str])
                    .map_err(|e| AppError::Storage(e.to_string()))?;
                fts_ins
                    .execute(params![id_str, searchable])
                    .map_err(|e| AppError::Storage(e.to_string()))?;
            }
        }

        tx.commit().map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn save_evaluation(
        &self,
        model_name: &str,
        model_format: &str,
        eval: &ModelEvaluation,
    ) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        conn.execute(
            r#"
            INSERT INTO model_evaluations (
                id, model_name, model_format, integrity_ok, nan_tensor_count,
                perplexity_before, perplexity_after, kl_divergence, intelligence_delta, summary
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            "#,
            params![
                Uuid::new_v4().to_string(),
                model_name,
                model_format,
                if eval.integrity_ok { 1 } else { 0 },
                eval.nan_tensor_count as i64,
                eval.perplexity_before,
                eval.perplexity_after,
                eval.kl_divergence,
                eval.intelligence_delta_score,
                eval.summary
            ],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn count_by_stage(&self, stage: PipelineStage) -> Result<u64> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let stage_json =
            serde_json::to_string(&stage).map_err(|e| AppError::Storage(e.to_string()))?;
        let count: Option<i64> = conn
            .query_row(
                "SELECT COUNT(*) FROM data_records WHERE stage = ?1",
                params![stage_json],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(count.unwrap_or(0) as u64)
    }
}
