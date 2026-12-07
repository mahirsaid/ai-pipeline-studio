# AI Pipeline Studio

**AI Pipeline Studio** is a modular **Rust + Tauri v2** desktop application for Windows designed to discover, clean, deduplicate, organize, and ingest data into local AI models—while giving you direct control over hardware governance, runtime installation, model exploration, and post-ingestion evaluation.

---
## Project Purpose & Target Audience

**AI Pipeline Studio** is built to be an all-in-one, **local-first Windows AI data and model workbench**. Instead of stitching together fragile Python scripts, separate database cleaners, and external model launchers, it brings raw data preparation, hardware-safe model inspection, local GPU/CPU execution, and quality evaluation into one native Rust desktop application.

It is aimed at:
- **Local AI builders, developers, and researchers** who want full control over their datasets and open-weights models without sending private data to cloud services.
- **Windows desktop and laptop users** (including hybrid dual-GPU machines with integrated graphics + discrete NVIDIA/AMD GPUs) who want transparent control over CPU core allocation, RAM protection, GPU layer offloading, and KV-cache memory usage.

---

## End-to-End Capabilities (Complete Application Workflow)

Once all phases are complete, the full application covers the entire local AI lifecycle in one loop:
1. **Acquire & Verify Runtimes & Models:** Download hardware-matched `llama.cpp` (CUDA, Vulkan, CPU) and `onnxruntime` engines with SHA-256 verification, and browse/download open models directly from Hugging Face, Ollama, or model-verified GitHub repositories.
2. **Ingest, Clean & Deduplicate Data:** Pull raw text, spreadsheets, SQLite databases, scraped folders, or source code (`.rs`, `.py`, etc.) through a phased pipeline (*Examining → Cleaning → Cleansing → Deduplicating → Categorizing → Scoring*), automatically discarding duplicates and preserving checkpoints for safe pause/resume.
3. **Catalog & Visually Map Your Data:** Review records in the Feedback Queue, save cleaned bundles as reusable **Data Cards** (with file-type/language icons and percentages), and explore relationships, code syntax/call structures (`tree-sitter` + `petgraph`), and keyword connections in a universal interactive **Data Graph**.
4. **Prepare Training/RAG Data & Test Models:** Crawl model target layers, prepare datasets for **Pretraining**, **Supervised Fine-Tuning (SFT)**, **RAG**, or **Tokenization**, chat directly with loaded `.gguf` models via the built-in AI chat UI, and verify post-ingestion health (`NaN`/`Inf` checks) and intelligence delta (`-10` to `+10`).

---

## Supported & Targeted Models

- **Model Formats:**
  - **`.gguf`** — Full local prompt execution via `llama.cpp` (CUDA, Vulkan, or CPU), streaming topology/weight inspection, and layer offloading (`-ngl`). *(Standalone base/instruct/chat/coder/reasoning GGUFs; draft-only speculative architectures like `dflash` are flagged when lacking a paired target context.)*
  - **`.safetensors`** — Streaming header/topology inspection, target-layer crawling, and IEEE-754 `F32`/`F16`/`BF16` integrity scanning for `NaN`/`Inf` corruption.
  - **`.onnx`** — Model metadata/format inspection alongside `onnxruntime` Windows runtime support.
- **Model Scales & Hardware Matching:** Targets open-weights models across tiers—from **1B–3B** quantized models for CPU/entry laptops, **7B–14B** (`Q4_K_M`/`Q8_0`) models for midrange/workstation GPUs, up to **14B–34B+** models on high-VRAM/high-RAM systems—with automatic **Optimal / Compatible / Exceeds Safe Memory** fit scoring before you download or load.

---

## Installer Outputs (`.exe` and `.msi`)

Running `cargo tauri build` compiles the native Windows application (`app-ui.exe`) and packages it into two standard Windows installer formats:
- **NSIS Setup Installer (`.exe` in `target\release\bundle\nsis\`):** A lightweight, interactive Windows setup wizard with custom branding—ideal for direct end-user downloads and quick desktop installation.
- **WiX Windows Installer (`.msi` in `target\release\bundle\msi\`):** A standard Microsoft Installer package suited for Windows Installer management, scripted/silent enterprise rollouts, and clean upgrade/uninstall tracking.

Both installers deploy the application binaries cleanly while keeping all user-created SQLite databases, Data Cards, downloaded models, and unpacked runtimes inside writable per-user storage (`%LOCALAPPDATA%\com.aipipeline.studio\`).

## Key Features

### 1. Phased Data Pipeline & Automatic Deduplication
- **Multi-Source Ingestion:** Siphons data from SQLite databases, CSV/TSV, Excel/ODS spreadsheets (`.xlsx`, `.xls`, `.xlsm`, `.xlsb`, `.ods`), JSON/JSONL, plain text/HTML/Markdown folders, and source-code directories.
- **Phased Progress & Metadata UI:** Real-time workload tracking that stays hidden when idle and displays remaining items/bytes across phases:
  **`Examining → Cleaning → Cleansing → Deduplicating → Categorizing → Scoring`**
- **Automatic Deduplication:** Duplicate records are detected and discarded automatically during processing.
- **Checkpointing & Safe Resume:** Streams 250-record batches through SQLite WAL + FTS5 staging so aborted runs can be safely resumed or discarded.
- **Feedback Review Queue:** Inspect readability scores and categories, approve/reject records individually, or bulk-approve usable records.

### 2. Data Catalog & Reusable Data Cards
- **Named Data Cards:** Save completed datasets with a custom **Name** and **Category** instead of anonymous staging dumps.
- **File & Language Breakdown:** Each Data Card displays record counts, storage location, and file-type/language percentages (e.g., `.rs`, `.py`, `.md`, `.json`).
- **Reusable Selection Window:** Pick any saved, already-cleaned Data Card from the Data Catalog to feed directly into model ingestion or export.

### 3. Expanded Model Ingestion & Preparation Modes
- **Pretraining Corpus Prep:** Clean, deduplicated prose/code corpora formatted for continued pretraining.
- **Supervised Fine-Tuning (SFT):** Input/response instruction pairs exported for LoRA fine-tuning (`.jsonl`).
- **Retrieval-Augmented Generation (RAG):** Reference chunks indexed with chunk-length and tokenization awareness (`.json`).
- **Streaming & Hybrid Pipelines:** Supports microbatching, streaming ingestion, API-based ingestion, and Lambda-style (batch + stream) workflows.

### 4. Local Model Inspection, Chat & Intelligence Rating (`-10` to `+10`)
- **Streaming Model Inspector:** Inspects `.gguf`, `.safetensors`, and `.onnx` internals with bounded `O(1)` tensor RAM (2-pass CPU weight scan via `candle-core`, topology breakdown, and safe abort).
- **Modern AI Chat UI:** Interactive chat thread with **Enter** to send (`Shift+Enter` for newline), clear-chat controls, `"Settings changed — reload model"` reminders, and transparent GPU/CPU offload reporting (`offloaded X/Y layers`).
- **Health & Intelligence Delta (`-10..+10`):** Scans for `NaN`/`Inf` tensor corruption and computes perplexity deltas + KL-divergence drift before and after ingestion.

### 5. Free Model Hub (Hugging Face, Ollama & GitHub)
- **Zero-Key Public Access:** Search and download open models directly inside the app—no API keys required for public repositories.
  - **Hugging Face:** Searches `/api/models` by format (`gguf`, `safetensors`, `onnx`), lists file sizes, and scores hardware fit.
  - **Ollama Registry:** Dynamically resolves live Ollama library models, tags, and OCI GGUF manifests from `registry.ollama.ai`.
  - **GitHub (Model-Verified):** Searches GitHub repositories and crawls releases/trees behind the scenes to surface **only** valid model files (`.gguf`, `.safetensors`, `.onnx`) with a green verified badge.
- **Clean Folder Organization:** Downloads each model into its own clean subfolder inside `%LOCALAPPDATA%\com.aipipeline.studio\models\` with live progress and safe cancellation.

### 6. Hardware Governance, Runtime Installer & Persistent Settings
- **CPU & RAM Protection:** Global Rayon thread governance, Auto core scaling (50% baseline → 75% burst), manual `1..100%` thread slider with full override option, and configurable RAM Guard reserve floor.
- **GPU Probing & Offloading:** Enumerates DXGI adapters and probes `llama.cpp` devices (`--list-devices`), passing explicit `-dev` selection and GPU layer offload counts (`-ngl`).
- **Inference & KV Cache Controls:** Persistent SQLite-backed settings for Temperature, Top-P, Top-K, Min-P, Repeat Penalty, Max Tokens, Context Size (`-c`), Batch Size (`-b`), Prompt Batch Threads (`-tb`), KV Cache quantization (`f16`, `q8_0`, `q4_0`), and `--fit` toggle.
- **Runtime Manager:** Automatically fetches and unpacks Windows `.zip` runtimes (`ggml-org/llama.cpp` CUDA/Vulkan/CPU and `microsoft/onnxruntime`) with optional SHA-256 verification.

### 7. Planned Roadmap (Phase 3)
- **Code AST Crawling & Universal Data Graph:** `tree-sitter` (`tree-sitter-rust`, `tree-sitter-python`) + `petgraph` syntax/call-graph analysis and a Neo4j-style interactive web graph (pan, zoom, keyword search, and visual roadblock highlighting) across datasets, codebases, and model layers.

---

## Workspace Layout

```text
ai-pipeline-studio/
├── Cargo.toml                        # Workspace root (Edition 2021, Resolver 2)
├── crates/
│   ├── core-types/                   # Shared structs, errors, resource & inference settings
│   ├── storage/                      # SQLite WAL + FTS5, checkpoints, settings, data catalog
│   ├── processors/                   # Siphon, sort, readiness, categories, usability, deduplication
│   ├── model-engine/                 # Hardware monitor, GGUF/Safetensors loader, ingestion, eval, runtime_mgr, hub
│   └── app-ui/
│       ├── dist/                     # Fluent Glass frontend (index.html, styles.css, app.js, capability.html)
│       └── src-tauri/                # Tauri v2 backend, commands/, state.rs, tauri.conf.json, icons/
```

##
# To Check The Wokrspace Stability

 1.Verify workspace compilation from the repository root:**
cd <repo-root>
cargo check --workspace

### 2. Run in development mode
cd crates\app-ui\src-tauri
cargo tauri dev

### 3. Build Windows installers (.exe NSIS + .msi)
cargo tauri build
```

