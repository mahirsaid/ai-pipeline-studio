use calamine::{open_workbook_auto, Data, Reader};
use core_types::{AppError, DataRecord, PipelineStage, Result, UsabilityReport};
use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use storage::AppStorage;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum IndexSource {
    HisterSqlite {
        db_path: PathBuf,
        table_name: String,
        url_column: String,
        content_column: String,
    },
    TextFile(PathBuf),
    JsonFile(PathBuf),
    JsonlFile(PathBuf),
    CsvFile {
        path: PathBuf,
        delimiter: u8,
    },
    ExcelFile(PathBuf),
    Directory(PathBuf),
}

/// Fast workload estimate returning `(estimated_records, total_bytes)` for realistic progress tracking.
pub fn estimate_source_workload(source: &IndexSource) -> (usize, u64) {
    match source {
        IndexSource::HisterSqlite {
            db_path,
            table_name,
            content_column,
            ..
        } => {
            let bytes = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
            if validate_ident(table_name).is_err() || validate_ident(content_column).is_err() {
                return (0, bytes);
            }
            let Ok(conn) = Connection::open_with_flags(
                db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ) else {
                return (0, bytes);
            };
            let sql = format!(
                "SELECT COUNT(*) FROM {table_name} WHERE {content_column} IS NOT NULL AND TRIM({content_column}) != ''"
            );
            let count: i64 = conn.query_row(&sql, [], |r| r.get(0)).unwrap_or(0);
            (count.max(0) as usize, bytes)
        }
        IndexSource::TextFile(path) => {
            let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let est_records = ((bytes / 2048).max(if bytes > 0 { 1 } else { 0 })) as usize;
            (est_records, bytes)
        }
        IndexSource::JsonlFile(path) => {
            let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let count = count_nonempty_lines_bounded(path, 64 * 1024 * 1024)
                .unwrap_or_else(|| ((bytes / 512).max(1)) as usize);
            (count, bytes)
        }
        IndexSource::CsvFile { path, .. } => {
            let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let lines = count_nonempty_lines_bounded(path, 64 * 1024 * 1024)
                .map(|n| n.saturating_sub(1))
                .unwrap_or_else(|| ((bytes / 256).max(1)) as usize);
            (lines, bytes)
        }
        IndexSource::JsonFile(path) => {
            let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let est = if bytes <= 32 * 1024 * 1024 {
                File::open(path)
                    .ok()
                    .and_then(|f| {
                        serde_json::from_reader::<_, serde_json::Value>(BufReader::new(f)).ok()
                    })
                    .map(|root| match root {
                        serde_json::Value::Array(arr) => arr.len(),
                        serde_json::Value::Object(ref map) => map
                            .get("pages")
                            .or_else(|| map.get("items"))
                            .or_else(|| map.get("records"))
                            .or_else(|| map.get("data"))
                            .and_then(|v| v.as_array())
                            .map(|a| a.len())
                            .unwrap_or(1),
                        _ => 1,
                    })
                    .unwrap_or(1)
            } else {
                ((bytes / 512).max(1)) as usize
            };
            (est, bytes)
        }
        IndexSource::ExcelFile(path) => {
            let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let rows = open_workbook_auto(path)
                .ok()
                .map(|mut wb| {
                    let sheets = wb.sheet_names().to_vec();
                    sheets
                        .into_iter()
                        .filter_map(|s| wb.worksheet_range(&s).ok())
                        .map(|r| r.height().saturating_sub(1))
                        .sum()
                })
                .unwrap_or_else(|| ((bytes / 256).max(1)) as usize);
            (rows, bytes)
        }
        IndexSource::Directory(dir) => count_dir_workload(dir),
    }
}

fn count_nonempty_lines_bounded(path: &Path, max_scan_bytes: u64) -> Option<usize> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > max_scan_bytes {
        return None;
    }
    let file = File::open(path).ok()?;
    let reader = BufReader::new(file);
    let mut count = 0usize;
    for line in reader.lines().map_while(|r| r.ok()) {
        if !line.trim().is_empty() {
            count += 1;
        }
    }
    Some(count)
}

fn count_dir_workload(dir: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let (f, b) = count_dir_workload(&path);
            files += f;
            bytes += b;
        } else if matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .as_deref(),
            Some("txt" | "html" | "htm" | "md" | "log" | "xml")
        ) {
            files += 1;
            bytes += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        }
    }
    (files, bytes)
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(AppError::Cancelled(
            "Pipeline cancelled during siphoning".into(),
        ))
    } else {
        Ok(())
    }
}

fn push_record(batch: &mut Vec<DataRecord>, source_uri: String, raw_content: String) {
    batch.push(DataRecord {
        id: Uuid::new_v4(),
        source_uri,
        raw_content,
        cleaned_content: None,
        categories: Vec::new(),
        usability: UsabilityReport::default(),
        stage: PipelineStage::Indexed,
    });
}

fn flush_batch<F>(
    batch: &mut Vec<DataRecord>,
    store: &AppStorage,
    total: &mut usize,
    on_batch: &mut F,
) -> Result<()>
where
    F: FnMut(Vec<DataRecord>) -> Result<()>,
{
    if batch.is_empty() {
        return Ok(());
    }
    store.stage_temp_batch(batch)?;
    *total += batch.len();
    on_batch(std::mem::take(batch))
}

#[derive(Clone)]
pub struct IndexedProcessor {
    pub batch_size: usize,
}

impl Default for IndexedProcessor {
    fn default() -> Self {
        Self { batch_size: 2000 }
    }
}

impl IndexedProcessor {
    pub async fn siphon_batches<F>(
        &self,
        source: &IndexSource,
        store: &AppStorage,
        on_batch: F,
    ) -> Result<usize>
    where
        F: FnMut(Vec<DataRecord>) -> Result<()>,
    {
        let never_cancel = AtomicBool::new(false);
        self.siphon_batches_controlled(source, store, &never_cancel, on_batch)
            .await
    }

    pub async fn siphon_batches_controlled<F>(
        &self,
        source: &IndexSource,
        store: &AppStorage,
        cancel: &AtomicBool,
        on_batch: F,
    ) -> Result<usize>
    where
        F: FnMut(Vec<DataRecord>) -> Result<()>,
    {
        self.siphon_batches_sync(source, store, cancel, on_batch)
    }

    pub fn siphon_batches_sync<F>(
        &self,
        source: &IndexSource,
        store: &AppStorage,
        cancel: &AtomicBool,
        mut on_batch: F,
    ) -> Result<usize>
    where
        F: FnMut(Vec<DataRecord>) -> Result<()>,
    {
        let mut total = 0usize;
        match source {
            IndexSource::HisterSqlite {
                db_path,
                table_name,
                url_column,
                content_column,
            } => {
                validate_ident(table_name)?;
                validate_ident(url_column)?;
                validate_ident(content_column)?;

                let conn = Connection::open_with_flags(
                    db_path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
                .map_err(|e| AppError::Processor {
                    stage: "indexed",
                    message: format!("Failed to open SQLite DB: {e}"),
                })?;

                let sql = format!("SELECT {url_column}, {content_column} FROM {table_name}");
                let mut stmt = conn.prepare(&sql).map_err(|e| AppError::Processor {
                    stage: "indexed",
                    message: e.to_string(),
                })?;
                let mut rows = stmt.query([]).map_err(|e| AppError::Processor {
                    stage: "indexed",
                    message: e.to_string(),
                })?;

                let mut batch = Vec::with_capacity(self.batch_size);
                while let Some(row) = rows.next().map_err(|e| AppError::Processor {
                    stage: "indexed",
                    message: e.to_string(),
                })? {
                    check_cancel(cancel)?;
                    let uri: String = row.get(0).unwrap_or_default();
                    let content: String = row.get(1).unwrap_or_default();
                    if content.trim().is_empty() {
                        continue;
                    }
                    push_record(&mut batch, uri, content);
                    if batch.len() >= self.batch_size {
                        flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
                    }
                }
                flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
            }

            IndexSource::TextFile(path) => {
                reject_binary_file(path)?;
                let file = File::open(path)?;
                let reader = BufReader::with_capacity(256 * 1024, file);
                let uri_base = path.display().to_string();
                let mut batch = Vec::with_capacity(self.batch_size);
                let mut chunk = String::new();

                for line in reader.lines() {
                    check_cancel(cancel)?;
                    let line = line?;
                    if line.trim().is_empty() {
                        continue;
                    }
                    if !chunk.is_empty() {
                        chunk.push('\n');
                    }
                    chunk.push_str(&line);

                    if chunk.len() >= 2048 {
                        push_record(&mut batch, uri_base.clone(), std::mem::take(&mut chunk));
                        if batch.len() >= self.batch_size {
                            flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
                        }
                    }
                }
                if !chunk.trim().is_empty() {
                    push_record(&mut batch, uri_base, chunk);
                }
                flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
            }

            IndexSource::CsvFile { path, delimiter } => {
                reject_binary_file(path)?;
                let mut rdr = csv::ReaderBuilder::new()
                    .flexible(true)
                    .delimiter(*delimiter)
                    .from_path(path)
                    .map_err(|e| AppError::Processor {
                        stage: "indexed",
                        message: format!("CSV read error: {e}"),
                    })?;

                let headers = rdr.headers().ok().cloned();
                
                let mut batch = Vec::with_capacity(self.batch_size);

                for (idx, rec) in rdr.records().enumerate() {
                    check_cancel(cancel)?;
                    let rec = rec.map_err(|e| AppError::Processor {
                        stage: "indexed",
                        message: format!("CSV row {} error: {e}", idx + 1),
                    })?;

                    let row_text = if let Some(ref hdrs) = headers {
                        rec.iter()
                            .enumerate()
                            .filter(|(_, val)| !val.trim().is_empty())
                            .map(|(i, val)| {
                                let col = hdrs.get(i).unwrap_or("col");
                                format!("{col}: {val}")
                            })
                            .collect::<Vec<_>>()
                            .join(" | ")
                    } else {
                        rec.iter()
                            .filter(|v| !v.trim().is_empty())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    };

                    if row_text.trim().is_empty() {
                        continue;
                    }
                    let uri = format!("{}#row{}", path.display(), idx + 1);
                    push_record(&mut batch, uri, row_text);
                    if batch.len() >= self.batch_size {
                        flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
                    }
                }
                flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
            }

            IndexSource::ExcelFile(path) => {
                let mut workbook = open_workbook_auto(path).map_err(|e| AppError::Processor {
                    stage: "indexed",
                    message: format!("Failed to open Excel/spreadsheet: {e}"),
                })?;

                let sheet_names: Vec<String> = workbook.sheet_names().to_vec();
                let mut batch = Vec::with_capacity(self.batch_size);

                for sheet_name in sheet_names {
                    check_cancel(cancel)?;
                    let Ok(range) = workbook.worksheet_range(&sheet_name) else {
                        continue;
                    };
                    let mut rows_iter = range.rows().enumerate();
                    let header_row: Option<Vec<String>> = rows_iter
                        .next()
                        .map(|(_, r)| r.iter().map(cell_to_string).collect());

                    if let Some(ref hdrs) = header_row {
                        for (row_idx, row) in rows_iter {
                            check_cancel(cancel)?;
                            let row_text = row
                                .iter()
                                .enumerate()
                                .filter_map(|(i, cell)| {
                                    let val = cell_to_string(cell);
                                    if val.trim().is_empty() {
                                        return None;
                                    }
                                    let col = hdrs
                                        .get(i)
                                        .filter(|h| !h.is_empty())
                                        .map(|s| s.as_str())
                                        .unwrap_or("col");
                                    Some(format!("{col}: {val}"))
                                })
                                .collect::<Vec<_>>()
                                .join(" | ");

                            if row_text.trim().is_empty() {
                                continue;
                            }
                            let uri =
                                format!("{}#{}!row{}", path.display(), sheet_name, row_idx + 1);
                            push_record(&mut batch, uri, row_text);
                            if batch.len() >= self.batch_size {
                                flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
                            }
                        }
                    }
                }
                flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
            }

            IndexSource::JsonFile(path) => {
                reject_binary_file(path)?;
                let file = File::open(path)?;
                let reader = BufReader::with_capacity(256 * 1024, file);
                let root: serde_json::Value = serde_json::from_reader(BufReader::with_capacity(256 * 1024, file))
                    .map_err(|e| AppError::Processor {
                        stage: "indexed",
                        message: format!("Invalid JSON file: {e}"),
                    })?;

                let items: Vec<serde_json::Value> = match root {
                    serde_json::Value::Array(arr) => arr,
                    serde_json::Value::Object(ref map) => {
                        if let Some(arr) = map
                            .get("pages")
                            .or_else(|| map.get("items"))
                            .or_else(|| map.get("records"))
                            .or_else(|| map.get("data"))
                            .and_then(|v| v.as_array())
                        {
                            arr.clone()
                        } else {
                            vec![root]
                        }
                    }
                    _ => Vec::new(),
                };

                let mut batch = Vec::with_capacity(self.batch_size);
                for item in items {
                    check_cancel(cancel)?;
                    let uri = item["url"]
                        .as_str()
                        .or_else(|| item["uri"].as_str())
                        .or_else(|| item["link"].as_str())
                        .unwrap_or("json-item")
                        .to_string();

                    let content = item["content"]
                        .as_str()
                        .or_else(|| item["text"].as_str())
                        .or_else(|| item["body"].as_str())
                        .or_else(|| item["html"].as_str())
                        .or_else(|| item.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            item.as_object()
                                .map(|m| {
                                    m.iter()
                                        .map(|(k, v)| format!("{k}: {v}"))
                                        .collect::<Vec<_>>()
                                        .join(" | ")
                                })
                                .unwrap_or_default()
                        });

                    if content.trim().is_empty() {
                        continue;
                    }
                    push_record(&mut batch, uri, content);
                    if batch.len() >= self.batch_size {
                        flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
                    }
                }
                flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
            }

            IndexSource::JsonlFile(path) => {
                reject_binary_file(path)?;
                let file = File::open(path)?;
                let reader = BufReader::new(file);
                let mut batch = Vec::with_capacity(self.batch_size);

                for line in reader.lines() {
                    check_cancel(cancel)?;
                    let line = line?;
                    if line.trim().is_empty() {
                        continue;
                    }
                    let val: serde_json::Value =
                        serde_json::from_str(&line).map_err(|e| AppError::Processor {
                            stage: "indexed",
                            message: format!("Invalid JSONL line: {e}"),
                        })?;
                    let uri = val["url"].as_str().unwrap_or("unknown").to_string();
                    let content = val["content"].as_str().unwrap_or("").to_string();
                    if content.trim().is_empty() {
                        continue;
                    }
                    push_record(&mut batch, uri, content);
                    if batch.len() >= self.batch_size {
                        flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
                    }
                }
                flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
            }

           IndexSource::Directory(dir) => {
                let mut files = Vec::new();
                collect_dir_files(dir, cancel, &mut files)?;
                for path_chunk in files.chunks(self.batch_size) {
                    check_cancel(cancel)?;
                    let mut batch: Vec<DataRecord> = path_chunk
                        .par_iter()
                        .filter_map(|path| {
                            if cancel.load(Ordering::Relaxed) {
                                return None;
                            }
                            let bytes = std::fs::read(path).ok()?;
                            let probe_len = bytes.len().min(4096);
                            if bytes[..probe_len].contains(&0) {
                                return None;
                            }
                            let content = String::from_utf8(bytes).ok()?;
                            if content.trim().is_empty() {
                                return None;
                            }
                            Some(DataRecord {
                                id: Uuid::new_v4(),
                                source_uri: path.display().to_string(),
                                raw_content: content,
                                cleaned_content: None,
                                categories: Vec::new(),
                                usability: UsabilityReport::default(),
                                stage: PipelineStage::Indexed,
                            })
                        })
                        .collect();
                    flush_batch(&mut batch, store, &mut total, &mut on_batch)?;
                }
            }
        }
        Ok(total)
    }
}

fn collect_dir_files(dir: &Path, cancel: &AtomicBool, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        check_cancel(cancel)?;
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_dir_files(&path, cancel, out)?;
        } else if matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .as_deref(),
            Some("txt" | "html" | "htm" | "md" | "log" | "xml")
        ) {
            out.push(path);
        }
    }
    Ok(())
}


fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => f.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => dt.to_string(),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(_) => String::new(),
    }
}

/// Rejects binary/corrupt files by checking the first 4 KiB for NUL bytes.
fn reject_binary_file(path: &Path) -> Result<()> {
    let mut file = File::open(path)?;
    let mut buf = [0u8; 4096];
    let n = file.read(&mut buf)?;
    if buf[..n].contains(&0) {
        return Err(AppError::Processor {
            stage: "indexed",
            message: format!("Rejected binary/non-text file: {}", path.display()),
        });
    }
    Ok(())
}

fn validate_ident(s: &str) -> Result<()> {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Ok(())
    } else {
        Err(AppError::Processor {
            stage: "indexed",
            message: format!("Invalid SQL identifier: '{s}'"),
        })
    }
}
