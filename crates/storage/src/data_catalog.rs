use crate::AppStorage;
use core_types::{
    AppError, DataCard, DataRecord, FileTypeShare, GraphEdge, GraphNode, PipelineStage, Result,
    UniversalGraphPayload, UsabilityReport,
};
use rusqlite::params;
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;
fn describe_extension(ext: &str) -> (&'static str, String) {
    match ext {
        "rs" => ("Rust", "RS".to_string()),
        "py" => ("Python", "PY".to_string()),
        "js" => ("JavaScript", "JS".to_string()),
        "ts" => ("TypeScript", "TS".to_string()),
        "json" | "jsonl" => ("JSON", "JSON".to_string()),
        "csv" | "tsv" => ("CSV / TSV", "CSV".to_string()),
        "xlsx" | "xls" | "xlsm" | "xlsb" | "ods" => ("Spreadsheet", "XLS".to_string()),
        "html" | "htm" | "xml" => ("HTML / XML", "HTML".to_string()),
        "md" => ("Markdown", "MD".to_string()),
        "txt" | "log" | "text" => ("Plain Text", "TXT".to_string()),
        "db" | "sqlite" | "sqlite3" => ("SQLite", "SQL".to_string()),
        "web" => ("Web Page", "WEB".to_string()),
        other => ("Other", other.to_ascii_uppercase()),
    }
}

fn extract_ext(source_uri: &str) -> String {
    let base = source_uri.split('#').next().unwrap_or(source_uri).trim();
    if base.starts_with("http://") || base.starts_with("https://") {
        return "web".to_string();
    }
    let clean = base.split('!').next().unwrap_or(base);
    if let Some(dot) = clean.rfind('.') {
        let ext = clean[dot + 1..].trim().to_ascii_lowercase();
        if !ext.is_empty() && ext.len() <= 10 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
            return ext;
        }
    }
    "text".to_string()
}

pub fn build_file_type_shares(ext_counts: &BTreeMap<String, usize>) -> Vec<FileTypeShare> {
    let total: usize = ext_counts.values().sum();
    if total == 0 {
        return Vec::new();
    }
    let mut list: Vec<FileTypeShare> = ext_counts
        .iter()
        .map(|(ext, &count)| {
            let (label, badge) = describe_extension(ext);
            FileTypeShare {
                ext: ext.clone(),
                label: label.to_string(),
                badge,
                count,
                percentage: (count as f32 / total as f32) * 100.0,
            }
        })
        .collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then(a.ext.cmp(&b.ext)));
    list
}

impl AppStorage {
    pub fn create_data_card(
        &self,
        name: &str,
        category: &str,
        run_id: Option<&str>,
        source_path: &str,
        duplicates_discarded: usize,
        auto_approve_usable: bool,
    ) -> Result<DataCard> {
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err(AppError::Storage("Data Card name cannot be empty.".into()));
        }
        let clean_category = if category.trim().is_empty() {
            "general".to_string()
        } else {
            category.trim().to_string()
        };

        let awaiting_json = serde_json::to_string(&PipelineStage::AwaitingFeedback)
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let approved_json = serde_json::to_string(&PipelineStage::ApprovedForIngestion)
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        if auto_approve_usable {
            if let Some(rid) = run_id.filter(|s| !s.trim().is_empty()) {
                tx.execute(
                    "UPDATE data_records SET stage = ?1, updated_at = unixepoch() WHERE run_id = ?2 AND is_usable = 1 AND stage = ?3",
                    params![approved_json, rid, awaiting_json],
                )
                .map_err(|e| AppError::Storage(e.to_string()))?;
            } else {
                tx.execute(
                    "UPDATE data_records SET stage = ?1, updated_at = unixepoch() WHERE is_usable = 1 AND stage = ?2",
                    params![approved_json, awaiting_json],
                )
                .map_err(|e| AppError::Storage(e.to_string()))?;
            }
        }

        fn map_card_row(
            row: &rusqlite::Row<'_>,
        ) -> rusqlite::Result<(String, String, f32, i64, String)> {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, f32>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
            ))
        }

        let mut rows_data: Vec<(String, String, f32, i64, String)> = Vec::new();
        {
            let sql = if run_id.filter(|s| !s.trim().is_empty()).is_some() {
                "SELECT id, source_uri, readability_score, is_usable, stage FROM data_records WHERE run_id = ?1"
            } else {
                "SELECT id, source_uri, readability_score, is_usable, stage FROM data_records WHERE is_usable = 1"
            };
            let mut stmt = tx
                .prepare(sql)
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mapped = if let Some(rid) = run_id.filter(|s| !s.trim().is_empty()) {
                stmt.query_map(params![rid], map_card_row)
                    .map_err(|e| AppError::Storage(e.to_string()))?
            } else {
                stmt.query_map([], map_card_row)
                    .map_err(|e| AppError::Storage(e.to_string()))?
            };
            for r in mapped {
                rows_data.push(r.map_err(|e| AppError::Storage(e.to_string()))?);
            }
        }
        if rows_data.is_empty() {
            return Err(AppError::Storage(
                "No processed records found to save into this Data Card.".into(),
            ));
        }

        let total_records = rows_data.len();
        let mut usable_records = 0usize;
        let mut approved_records = 0usize;
        let mut sum_readability = 0.0f32;
        let mut ext_counts: BTreeMap<String, usize> = BTreeMap::new();

        for (_, uri, read, is_usable, stage) in &rows_data {
            if *is_usable != 0 {
                usable_records += 1;
            }
            if stage == &approved_json {
                approved_records += 1;
            }
            sum_readability += *read;
            *ext_counts.entry(extract_ext(uri)).or_insert(0) += 1;
        }

        let avg_readability = sum_readability / total_records as f32;
        let file_types = build_file_type_shares(&ext_counts);
        let file_types_json =
            serde_json::to_string(&file_types).map_err(|e| AppError::Storage(e.to_string()))?;

        let card_id = Uuid::new_v4().to_string();
        let created_at: i64 = tx
            .query_row("SELECT unixepoch()", [], |r| r.get(0))
            .unwrap_or(0);

        tx.execute(
            r#"
            INSERT INTO data_cards (
                id, name, category, source_path, created_at, total_records,
                approved_records, usable_records, duplicates_discarded,
                avg_readability, file_types_json
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            "#,
            params![
                card_id,
                clean_name,
                clean_category,
                source_path,
                created_at,
                total_records as i64,
                approved_records as i64,
                usable_records as i64,
                duplicates_discarded as i64,
                avg_readability,
                file_types_json
            ],
        )
        .map_err(|e| AppError::Storage(e.to_string()))?;

        {
            let mut ins = tx
                .prepare(
                    "INSERT OR IGNORE INTO data_card_records (card_id, record_id) VALUES (?1, ?2)",
                )
                .map_err(|e| AppError::Storage(e.to_string()))?;
            for (rec_id, _, _, _, _) in &rows_data {
                ins.execute(params![card_id, rec_id])
                    .map_err(|e| AppError::Storage(e.to_string()))?;
            }
        }

        tx.commit().map_err(|e| AppError::Storage(e.to_string()))?;

        Ok(DataCard {
            id: card_id,
            name: clean_name.to_string(),
            category: clean_category,
            source_path: source_path.to_string(),
            created_at,
            total_records,
            approved_records,
            usable_records,
            duplicates_discarded,
            avg_readability,
            file_types,
        })
    }

    pub fn list_data_cards(&self) -> Result<Vec<DataCard>> {
        let approved_json = serde_json::to_string(&PipelineStage::ApprovedForIngestion)
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut stmt = conn
            .prepare(
                r#"
                SELECT c.id, c.name, c.category, c.source_path, c.created_at,
                       c.total_records,
                       COALESCE((
                           SELECT COUNT(*) FROM data_card_records cr
                           JOIN data_records dr ON dr.id = cr.record_id
                           WHERE cr.card_id = c.id AND dr.stage = ?1
                       ), c.approved_records),
                       c.usable_records, c.duplicates_discarded, c.avg_readability,
                       c.file_types_json
                FROM data_cards c
                ORDER BY c.created_at DESC
                "#,
            )
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map(params![approved_json], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, f32>(9)?,
                    row.get::<_, String>(10)?,
                ))
            })
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut cards = Vec::new();
        for r in rows {
            let (
                id,
                name,
                category,
                source_path,
                created_at,
                total_records,
                approved_records,
                usable_records,
                duplicates_discarded,
                avg_readability,
                ft_json,
            ) = r.map_err(|e| AppError::Storage(e.to_string()))?;

            let file_types: Vec<FileTypeShare> = serde_json::from_str(&ft_json).unwrap_or_default();
            cards.push(DataCard {
                id,
                name,
                category,
                source_path,
                created_at,
                total_records: total_records.max(0) as usize,
                approved_records: approved_records.max(0) as usize,
                usable_records: usable_records.max(0) as usize,
                duplicates_discarded: duplicates_discarded.max(0) as usize,
                avg_readability,
                file_types,
            });
        }
        Ok(cards)
    }

    pub fn delete_data_card(&self, card_id: &str) -> Result<bool> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let deleted = conn
            .execute("DELETE FROM data_cards WHERE id = ?1", params![card_id])
            .map_err(|e| AppError::Storage(e.to_string()))?;
        Ok(deleted > 0)
    }

    pub fn load_approved_records_for_card(
        &self,
        card_id: &str,
        limit: usize,
    ) -> Result<Vec<DataRecord>> {
        let stage_json = serde_json::to_string(&PipelineStage::ApprovedForIngestion)
            .map_err(|e| AppError::Storage(e.to_string()))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut stmt = conn
            .prepare(
                r#"
                SELECT d.id, d.source_uri, d.raw_content, d.cleaned_content, d.categories_json,
                       d.readability_score, d.noise_ratio, d.is_usable, d.flags_json
                FROM data_records d
                INNER JOIN data_card_records cr ON cr.record_id = d.id
                WHERE cr.card_id = ?1 AND d.stage = ?2
                ORDER BY d.readability_score DESC, d.updated_at DESC
                LIMIT ?3
                "#,
            )
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map(params![card_id, stage_json, limit as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, f32>(5)?,
                    row.get::<_, f32>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, String>(8)?,
                ))
            })
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let mut records = Vec::new();
        for row in rows {
            let (
                id_str,
                source_uri,
                raw_content,
                cleaned_content,
                cats_json,
                readability_score,
                noise_ratio,
                is_usable_int,
                flags_json,
            ) = row.map_err(|e| AppError::Storage(e.to_string()))?;

            let id = Uuid::parse_str(&id_str).map_err(|e| AppError::Storage(e.to_string()))?;
            let categories: Vec<String> = serde_json::from_str(&cats_json).unwrap_or_default();
            let flags: Vec<String> = serde_json::from_str(&flags_json).unwrap_or_default();

            records.push(DataRecord {
                id,
                source_uri,
                raw_content,
                cleaned_content,
                categories,
                usability: UsabilityReport {
                    readability_score,
                    noise_ratio,
                    is_usable: is_usable_int != 0,
                    flags,
                },
                stage: PipelineStage::ApprovedForIngestion,
            });
        }
        Ok(records)
    }
    pub fn build_dataset_graph(
        &self,
        card_id: Option<&str>,
        max_records: usize,
    ) -> Result<UniversalGraphPayload> {
        let limit = max_records.clamp(1, 150) as i64;
        let clean_card_id = card_id.map(str::trim).filter(|s| !s.is_empty());

        fn map_graph_row(
            row: &rusqlite::Row<'_>,
        ) -> rusqlite::Result<(String, String, String, f32, i64)> {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, f32>(3)?,
                row.get::<_, i64>(4)?,
            ))
        }

        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Storage(e.to_string()))?;

        let (title, rows_data) = if let Some(cid) = clean_card_id {
            let card_name: String = conn
                .query_row(
                    "SELECT name FROM data_cards WHERE id = ?1",
                    params![cid],
                    |r| r.get(0),
                )
                .map_err(|_| AppError::Storage(format!("Data Card '{cid}' not found.")))?;

            let mut stmt = conn
                .prepare(
                    r#"
                    SELECT d.id, d.source_uri, d.categories_json, d.readability_score, d.is_usable
                    FROM data_records d
                    INNER JOIN data_card_records cr ON cr.record_id = d.id
                    WHERE cr.card_id = ?1
                    ORDER BY d.readability_score DESC, d.updated_at DESC
                    LIMIT ?2
                    "#,
                )
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mapped = stmt
                .query_map(params![cid, limit], map_graph_row)
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mut list = Vec::new();
            for r in mapped {
                list.push(r.map_err(|e| AppError::Storage(e.to_string()))?);
            }
            (format!("Data Card Graph: {card_name}"), list)
        } else {
            let mut stmt = conn
                .prepare(
                    r#"
                    SELECT id, source_uri, categories_json, readability_score, is_usable
                    FROM data_records
                    ORDER BY is_usable DESC, readability_score DESC, updated_at DESC
                    LIMIT ?1
                    "#,
                )
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mapped = stmt
                .query_map(params![limit], map_graph_row)
                .map_err(|e| AppError::Storage(e.to_string()))?;
            let mut list = Vec::new();
            for r in mapped {
                list.push(r.map_err(|e| AppError::Storage(e.to_string()))?);
            }
            ("Dataset Knowledge Graph (Stored Records)".to_string(), list)
        };

        if rows_data.is_empty() {
            return Err(AppError::Storage(
                "No records available to build a Dataset Graph yet.".into(),
            ));
        }

        let mut nodes_map: HashMap<String, GraphNode> = HashMap::new();
        let mut edges = Vec::new();
        let mut edge_seen: HashSet<(String, String, String)> = HashSet::new();
        let mut degrees: HashMap<String, usize> = HashMap::new();

        let root_id = "dataset_root".to_string();
        nodes_map.insert(
            root_id.clone(),
            GraphNode {
                id: root_id.clone(),
                label: title.clone(),
                kind: "dataset".to_string(),
                group: "root".to_string(),
                file_path: None,
                line: None,
                weight: rows_data.len(),
                has_error: false,
                detail: format!("{} sampled record(s)", rows_data.len()),
            },
        );

        let mut add_edge = |src: &str, dst: &str, rel: &str| {
            if edge_seen.insert((src.to_string(), dst.to_string(), rel.to_string())) {
                *degrees.entry(src.to_string()).or_insert(0) += 1;
                *degrees.entry(dst.to_string()).or_insert(0) += 1;
                edges.push(GraphEdge {
                    source: src.to_string(),
                    target: dst.to_string(),
                    relation: rel.to_string(),
                });
            }
        };

        for (idx, (_id, uri, cats_json, read_score, is_usable)) in rows_data.iter().enumerate() {
            let ext = extract_ext(uri);
            let (ext_label, _) = describe_extension(&ext);
            let ext_node_id = format!("ext:{ext}");
            nodes_map
                .entry(ext_node_id.clone())
                .or_insert_with(|| GraphNode {
                    id: ext_node_id.clone(),
                    label: format!(".{ext} ({ext_label})"),
                    kind: "filetype".to_string(),
                    group: ext.clone(),
                    file_path: None,
                    line: None,
                    weight: 1,
                    has_error: false,
                    detail: format!("File type .{ext} ({ext_label})"),
                });
            add_edge(&root_id, &ext_node_id, "contains_type");

            let short_uri = uri
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(uri)
                .chars()
                .take(36)
                .collect::<String>();
            let rec_node_id = format!("rec:{idx}");
            let cats: Vec<String> = serde_json::from_str(cats_json).unwrap_or_default();
            nodes_map.insert(
                rec_node_id.clone(),
                GraphNode {
                    id: rec_node_id.clone(),
                    label: if short_uri.is_empty() {
                        format!("record_{idx}")
                    } else {
                        short_uri
                    },
                    kind: "record".to_string(),
                    group: ext.clone(),
                    file_path: Some(uri.clone()),
                    line: None,
                    weight: 1,
                    has_error: *is_usable == 0,
                    detail: format!(
                        "{uri} | Readability: {:.0}% | Usable: {} | Categories: [{}]",
                        read_score * 100.0,
                        *is_usable != 0,
                        cats.join(", ")
                    ),
                },
            );
            add_edge(&ext_node_id, &rec_node_id, "file");

            for cat in cats {
                let cat_node_id = format!("cat:{cat}");
                nodes_map
                    .entry(cat_node_id.clone())
                    .or_insert_with(|| GraphNode {
                        id: cat_node_id.clone(),
                        label: cat.clone(),
                        kind: "category".to_string(),
                        group: "category".to_string(),
                        file_path: None,
                        line: None,
                        weight: 1,
                        has_error: false,
                        detail: format!("Category: {cat}"),
                    });
                add_edge(&root_id, &cat_node_id, "has_category");
                add_edge(&rec_node_id, &cat_node_id, "tagged");
            }
        }

        let nodes: Vec<GraphNode> = nodes_map
            .into_values()
            .map(|mut n| {
                n.weight = degrees.get(&n.id).copied().unwrap_or(1).max(1);
                n
            })
            .collect();

        let summary = format!(
            "Dataset Graph — {} nodes, {} connections across {} sampled records.",
            nodes.len(),
            edges.len(),
            rows_data.len()
        );

        Ok(UniversalGraphPayload {
            domain: "dataset".to_string(),
            title,
            nodes,
            edges,
            roadblocks: Vec::new(),
            summary,
        })
    }
}
