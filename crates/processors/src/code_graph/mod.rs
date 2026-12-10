use core_types::{AppError, GraphEdge, GraphNode, GraphRoadblock, Result, UniversalGraphPayload};
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::Direction;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tree_sitter::{Node, Parser};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CodeLang {
    Rust,
    Python,
}

struct AstNodeData {
    id: String,
    label: String,
    kind: String,
    group: String,
    file_path: Option<String>,
    line: Option<usize>,
    has_error: bool,
    detail: String,
}

struct AstEdgeData {
    relation: String,
}

struct PendingCall {
    caller_idx: NodeIndex,
    callee_name: String,
    line: usize,
}

const SKIP_DIRS: &[&str] = &[
    "target",
    "node_modules",
    ".git",
    "__pycache__",
    ".venv",
    "venv",
    "dist",
    "build",
];

fn detect_lang(path: &Path) -> Option<CodeLang> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("rs") => Some(CodeLang::Rust),
        Some("py") => Some(CodeLang::Python),
        _ => None,
    }
}

fn collect_code_files(root: &Path, max_files: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= max_files {
        return;
    }
    if root.is_file() {
        if detect_lang(root).is_some() {
            out.push(root.to_path_buf());
        }
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= max_files {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            let dir_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if SKIP_DIRS.iter().any(|s| *s == dir_name) {
                continue;
            }
            collect_code_files(&path, max_files, out);
        } else if detect_lang(&path).is_some() {
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if size > 0 && size <= 2 * 1024 * 1024 {
                out.push(path);
            }
        }
    }
}

fn node_text<'a>(node: Node<'_>, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or("").trim()
}

fn shorten(text: &str, max_len: usize) -> String {
    let single_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() <= max_len {
        single_line
    } else {
        let head: String = single_line.chars().take(max_len).collect();
        format!("{head}...")
    }
}

fn extract_callee_ident(raw: &str) -> String {
    let clean = raw.split(['(', '<', '[']).next().unwrap_or(raw).trim();
    clean
        .rsplit([':', '.'])
        .next()
        .unwrap_or(clean)
        .trim()
        .to_string()
}

fn is_trivial_callee(name: &str) -> bool {
    matches!(
        name,
        "" | "clone"
            | "to_string"
            | "into"
            | "from"
            | "unwrap"
            | "expect"
            | "ok"
            | "err"
            | "some"
            | "none"
            | "push"
            | "len"
            | "is_empty"
            | "iter"
            | "collect"
            | "map"
            | "filter"
            | "print"
            | "println"
            | "format"
            | "str"
            | "int"
            | "float"
            | "list"
            | "dict"
            | "set"
            | "range"
            | "enumerate"
            | "append"
            | "get"
    )
}

#[allow(clippy::too_many_arguments)]
fn walk_cst(
    node: Node<'_>,
    lang: CodeLang,
    src: &[u8],
    file_label: &str,
    scope_idx: NodeIndex,
    graph: &mut DiGraph<AstNodeData, AstEdgeData>,
    defined_symbols: &mut HashMap<String, Vec<NodeIndex>>,
    pending_calls: &mut Vec<PendingCall>,
    roadblocks: &mut Vec<GraphRoadblock>,
    next_id: &mut usize,
) {
    let line = node.start_position().row + 1;
    let col = node.start_position().column + 1;

    if node.is_error() || node.is_missing() {
        let rb_kind = if node.is_missing() {
            "MISSING_TOKEN"
        } else {
            "SYNTAX_ERROR"
        };
        let snippet = shorten(node_text(node, src), 72);
        roadblocks.push(GraphRoadblock {
            file_path: file_label.to_string(),
            line,
            column: col,
            kind: rb_kind.to_string(),
            snippet: snippet.clone(),
        });

        *next_id += 1;
        let rb_idx = graph.add_node(AstNodeData {
            id: format!("rb_{}", *next_id),
            label: format!("{rb_kind} L{line}:{col}"),
            kind: "roadblock".to_string(),
            group: "roadblock".to_string(),
            file_path: Some(file_label.to_string()),
            line: Some(line),
            has_error: true,
            detail: if snippet.is_empty() {
                format!("{rb_kind} at {file_label}:{line}:{col}")
            } else {
                format!("{rb_kind} at {file_label}:{line}:{col} — `{snippet}`")
            },
        });
        graph.add_edge(
            scope_idx,
            rb_idx,
            AstEdgeData {
                relation: "roadblock".to_string(),
            },
        );
        if let Some(scope_data) = graph.node_weight_mut(scope_idx) {
            scope_data.has_error = true;
        }
        return;
    }

    let kind = node.kind();
    let mut next_scope = scope_idx;

    let def_group = match (lang, kind) {
        (CodeLang::Rust, "function_item") => Some(("fn", "function")),
        (CodeLang::Rust, "struct_item" | "enum_item" | "trait_item") => Some(("type", "type")),
        (CodeLang::Rust, "impl_item") => Some(("impl", "impl")),
        (CodeLang::Rust, "mod_item") => Some(("mod", "module")),
        (CodeLang::Python, "function_definition") => Some(("def", "function")),
        (CodeLang::Python, "class_definition") => Some(("class", "type")),
        _ => None,
    };

    if let Some((prefix, group_name)) = def_group {
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| node.child_by_field_name("type"));
        let sym_name = name_node
            .map(|n| shorten(node_text(n, src), 40))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{prefix}_L{line}"));

        *next_id += 1;
        let sym_idx = graph.add_node(AstNodeData {
            id: format!("sym_{}", *next_id),
            label: format!("{prefix} {sym_name}"),
            kind: group_name.to_string(),
            group: match lang {
                CodeLang::Rust => "rust".to_string(),
                CodeLang::Python => "python".to_string(),
            },
            file_path: Some(file_label.to_string()),
            line: Some(line),
            has_error: node.has_error(),
            detail: format!("{file_label}:{line} ({kind})"),
        });
        graph.add_edge(
            scope_idx,
            sym_idx,
            AstEdgeData {
                relation: "defines".to_string(),
            },
        );
        defined_symbols.entry(sym_name).or_default().push(sym_idx);
        next_scope = sym_idx;
    } else if matches!(
        (lang, kind),
        (CodeLang::Rust, "call_expression") | (CodeLang::Python, "call")
    ) {
        if let Some(func_node) = node.child_by_field_name("function") {
            let callee = extract_callee_ident(node_text(func_node, src));
            if !is_trivial_callee(&callee) {
                pending_calls.push(PendingCall {
                    caller_idx: scope_idx,
                    callee_name: callee,
                    line,
                });
            }
        }
    } else if matches!(
        (lang, kind),
        (CodeLang::Rust, "use_declaration")
            | (
                CodeLang::Python,
                "import_statement" | "import_from_statement"
            )
    ) {
        let imp = shorten(node_text(node, src), 48);
        if !imp.is_empty() {
            *next_id += 1;
            let imp_idx = graph.add_node(AstNodeData {
                id: format!("imp_{}", *next_id),
                label: imp.clone(),
                kind: "import".to_string(),
                group: "import".to_string(),
                file_path: Some(file_label.to_string()),
                line: Some(line),
                has_error: false,
                detail: format!("Import at {file_label}:{line}"),
            });
            graph.add_edge(
                scope_idx,
                imp_idx,
                AstEdgeData {
                    relation: "imports".to_string(),
                },
            );
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_cst(
            child,
            lang,
            src,
            file_label,
            next_scope,
            graph,
            defined_symbols,
            pending_calls,
            roadblocks,
            next_id,
        );
    }
}

pub fn analyze_code_path(path: &Path, max_files: usize) -> Result<UniversalGraphPayload> {
    if !path.exists() {
        return Err(AppError::Processor {
            stage: "code_graph",
            message: format!("Path does not exist: {}", path.display()),
        });
    }

    let mut files = Vec::new();
    collect_code_files(path, max_files.clamp(1, 250), &mut files);
    if files.is_empty() {
        return Err(AppError::Processor {
            stage: "code_graph",
            message: "No .rs or .py files found at the selected path.".into(),
        });
    }

    let mut rust_parser = Parser::new();
    rust_parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .map_err(|e| AppError::Processor {
            stage: "code_graph",
            message: format!("Failed to load tree-sitter-rust: {e}"),
        })?;

    let mut py_parser = Parser::new();
    py_parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .map_err(|e| AppError::Processor {
            stage: "code_graph",
            message: format!("Failed to load tree-sitter-python: {e}"),
        })?;

    let mut graph = DiGraph::<AstNodeData, AstEdgeData>::new();
    let mut defined_symbols: HashMap<String, Vec<NodeIndex>> = HashMap::new();
    let mut pending_calls: Vec<PendingCall> = Vec::new();
    let mut roadblocks: Vec<GraphRoadblock> = Vec::new();
    let mut next_id = 0usize;

    for file_path in &files {
        let Some(lang) = detect_lang(file_path) else {
            continue;
        };
        let Ok(src) = std::fs::read_to_string(file_path) else {
            continue;
        };
        let tree = match lang {
            CodeLang::Rust => rust_parser.parse(&src, None),
            CodeLang::Python => py_parser.parse(&src, None),
        };
        let Some(tree) = tree else {
            continue;
        };

        let file_label = file_path
            .strip_prefix(path)
            .ok()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(file_path)
            .to_string_lossy()
            .into_owned();

        next_id += 1;
        let file_idx = graph.add_node(AstNodeData {
            id: format!("file_{next_id}"),
            label: file_label.clone(),
            kind: "file".to_string(),
            group: match lang {
                CodeLang::Rust => "rust".to_string(),
                CodeLang::Python => "python".to_string(),
            },
            file_path: Some(file_path.to_string_lossy().into_owned()),
            line: Some(1),
            has_error: tree.root_node().has_error(),
            detail: format!("{} ({} bytes)", file_label, src.len()),
        });

        walk_cst(
            tree.root_node(),
            lang,
            src.as_bytes(),
            &file_label,
            file_idx,
            &mut graph,
            &mut defined_symbols,
            &mut pending_calls,
            &mut roadblocks,
            &mut next_id,
        );
    }

    // Resolve call edges via petgraph
    let mut external_nodes: HashMap<String, NodeIndex> = HashMap::new();
    let mut edge_dedup: HashSet<(NodeIndex, NodeIndex, String)> = HashSet::new();

    for call in pending_calls {
        let target_idx = if let Some(targets) = defined_symbols.get(&call.callee_name) {
            Some(targets[0])
        } else if external_nodes.len() < 40 {
            let ext_idx = *external_nodes
                .entry(call.callee_name.clone())
                .or_insert_with(|| {
                    next_id += 1;
                    graph.add_node(AstNodeData {
                        id: format!("ext_{next_id}"),
                        label: format!("{}()", call.callee_name),
                        kind: "external".to_string(),
                        group: "external".to_string(),
                        file_path: None,
                        line: Some(call.line),
                        has_error: false,
                        detail: format!("External/unresolved symbol `{}`", call.callee_name),
                    })
                });
            Some(ext_idx)
        } else {
            None
        };

        if let Some(t_idx) = target_idx {
            if call.caller_idx != t_idx
                && edge_dedup.insert((call.caller_idx, t_idx, "calls".to_string()))
            {
                graph.add_edge(
                    call.caller_idx,
                    t_idx,
                    AstEdgeData {
                        relation: "calls".to_string(),
                    },
                );
            }
        }
    }

    let nodes: Vec<GraphNode> = graph
        .node_indices()
        .map(|idx| {
            let data = &graph[idx];
            let deg = graph.edges_directed(idx, Direction::Incoming).count()
                + graph.edges_directed(idx, Direction::Outgoing).count();
            GraphNode {
                id: data.id.clone(),
                label: data.label.clone(),
                kind: data.kind.clone(),
                group: data.group.clone(),
                file_path: data.file_path.clone(),
                line: data.line,
                weight: deg.max(1),
                has_error: data.has_error,
                detail: format!("{} | Connections: {deg}", data.detail),
            }
        })
        .collect();

    let edges: Vec<GraphEdge> = graph
        .edge_indices()
        .filter_map(|eidx| {
            let (s, t) = graph.edge_endpoints(eidx)?;
            let rel = &graph[eidx].relation;
            Some(GraphEdge {
                source: graph[s].id.clone(),
                target: graph[t].id.clone(),
                relation: rel.clone(),
            })
        })
        .collect();

    let summary = format!(
        "Parsed {} code file(s) (.rs/.py) — {} AST nodes, {} edges, {} syntax roadblock(s).",
        files.len(),
        nodes.len(),
        edges.len(),
        roadblocks.len()
    );

    Ok(UniversalGraphPayload {
        domain: "code_ast".to_string(),
        title: format!(
            "Code AST & Roadblocks: {}",
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("workspace")
        ),
        nodes,
        edges,
        roadblocks,
        summary,
    })
}
