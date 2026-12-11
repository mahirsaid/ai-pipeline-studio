# AI Pipeline Studio

**AI Pipeline Studio** is a modular **Rust + Tauri v2 + Svelte 5 (TypeScript + Tailwind CSS v4)** desktop application for Windows designed to discover, clean, deduplicate, organize, graph, and ingest data into local AI models—while giving you direct control over hardware governance, runtime installation, warm GPU chat, model exploration, and post-ingestion evaluation.

---

## Project Purpose & Target Audience

**AI Pipeline Studio** is built to be an all-in-one, **local-first Windows AI data and model workbench**. Instead of stitching together fragile Python scripts, separate database cleaners, and external model launchers, it brings raw data preparation, hardware-safe model inspection, local GPU/CPU execution, interactive graph analysis, and quality evaluation into one native Rust desktop application.

It is aimed at:
- **Local AI builders, developers, and researchers** who want full control over their datasets and open-weights models without sending private data to cloud services.
- **Windows desktop and laptop users** (including hybrid dual-GPU machines with integrated graphics + discrete NVIDIA/AMD GPUs) who want transparent control over CPU thread budgets, RAM protection, GPU layer offloading, and KV-cache memory usage.

---

## End-to-End Capabilities (Complete Application Workflow)

The application covers the full local AI lifecycle in one loop:
1. **Acquire & Verify Runtimes & Models:** Download hardware-matched `llama.cpp` (CUDA, Vulkan, CPU) and `onnxruntime` engines with on-disk binary verification (auto-pruning removed entries), and search/download open models directly from Hugging Face via the built-in Model Hub.
2. **Ingest, Clean & Deduplicate Data:** Pull raw text, spreadsheets, SQLite databases, scraped folders, or source code (`.rs`, `.py`, etc.) through a multi-core phased pipeline (*Examining → Cleaning → Cleansing → Deduplicating → Categorizing → Scoring*), automatically discarding duplicates and preserving checkpoints for safe pause/resume.
3. **Catalog & Visually Map Your Data:** Review records in the Feedback Queue, save cleaned bundles as reusable **Data Cards** in the Data Catalog, and explore dataset relationships, code syntax/call structures (`tree-sitter` + `petgraph`), and model ingestion targets in the interactive **Data Graph**.
4. **Prepare Training/RAG Data, Chat & Evaluate Models:** Crawl model target layers, prepare datasets across 5 ingestion modes (including Pretraining, SFT, RAG, and Tokenization), chat directly with loaded `.gguf` models via the persistent `llama-server.exe` warm GPU daemon with live token streaming, and verify post-ingestion health (`NaN`/`Inf` checks) and intelligence delta (`-10` to `+10`).

---

## Supported & Targeted Models

- **Model Formats:**
  - **`.gguf`** — Full local execution via `llama.cpp` (`llama-server.exe` warm GPU daemon with SSE streaming and optional Web UI, plus `llama-cli.exe` fallback), streaming topology/weight inspection, and layer offloading (`-ngl`). *(Standalone base/instruct/chat/coder/reasoning GGUFs; draft-only speculative architectures like `dflash` are flagged when lacking a paired target context.)*
  - **`.safetensors`** — Streaming header/topology inspection, target-layer crawling, and IEEE-754 `F32`/`F16`/`BF16` integrity scanning for `NaN`/`Inf` corruption.
  - **`.onnx`** — Model metadata/format inspection alongside `onnxruntime` Windows runtime support.
- **Model Scales & Hardware Matching:** Targets open-weights models across tiers—from **1B–3B** quantized models for CPU/entry laptops, **7B–14B** (`Q4_K_M`/`Q8_0`) models for midrange/workstation GPUs, up to **14B–34B+** models on high-VRAM/high-RAM systems—with hardware capability monitoring and memory-fit checks before loading.

---

## Installer Outputs (`.exe` and `.msi`)

Running `cargo tauri build --bundles msi,nsis` (from `crates\app-ui`) builds the Svelte 5 frontend, compiles the native Windows application, and packages it into two standard Windows installer formats:
- **NSIS Setup Installer (`.exe` in `target\release\bundle\nsis\`):** A lightweight, interactive Windows setup launcher—ideal for direct end-user downloads and quick desktop installation.
- **WiX Windows Installer (`.msi` in `target\release\bundle\msi\`):** A standard Microsoft Installer package suited for Windows Installer management, scripted/silent enterprise rollouts, and clean upgrade/uninstall tracking.
- **MAKE sure to doewnload the full folder for this project to compile.
Node is need along with C++ kits for rust to work visual sudio will give you the required tools needed.


Both installers deploy the application binaries cleanly while keeping user-created SQLite databases, Data Cards, downloaded models, and unpacked runtimes inside writable per-user AppData storage (`%LOCALAPPDATA%\com.aipipeline.studio\`).

---

## Key Features

### 1. Multi-Core Phased Data Pipeline & Automatic Deduplication
- **Multi-Source Ingestion:** Siphons data from SQLite databases, CSV/TSV, Excel/ODS spreadsheets (`.xlsx`, `.xls`, `.xlsm`, `.xlsb`, `.ods`), JSON/JSONL, plain text/HTML/Markdown folders, and source-code directories.
- **Phased Progress & Metadata UI:** Real-time workload tracking across phases:
  **`Examining → Cleaning → Cleansing → Deduplicating → Categorizing → Scoring`**
- **High-Throughput Parallel Processing:** Uses parallel single-pass Rayon directory traversal, `256 KiB` `BufReader` I/O, `2,000`-record batches, `mpsc::channel(16)`, and overlapped background SQLite commits concurrent with next-batch Rayon work.
- **Automatic Deduplication & Safe Resume:** Duplicate records are discarded automatically, and SQLite WAL + FTS5 checkpoints allow aborted runs to be safely resumed or discarded.
- **Feedback Review Queue:** Inspect readability scores and categories, approve/reject records individually, or bulk-approve usable records.

### 2. Data Catalog & Reusable Data Cards
- **Named Data Cards:** Save completed datasets with a custom **Name** and **Category** instead of anonymous staging dumps.
- **File & Language Breakdown:** Each Data Card displays record counts, storage location, and file-type/language percentages (e.g., `.rs`, `.py`, `.md`, `.json`).
- **Reusable Selection Modal:** Pick any saved, already-cleaned Data Card from `DataCatalogModal` to feed directly into model ingestion or graph analysis.

### 3. Code AST Crawling & Universal Data Graph (`DataGraphView`)
- **Tree-Sitter + `petgraph` Engine:** Parses codebases (`tree-sitter`) and constructs inspectable graphs across three modes:
  - **Code AST Graph** (source files and directory structures)
  - **Dataset Graph** (Data Card and pipeline record relationships)
  - **Model Target Graph** (model layer & ingestion target mapping)
- **Interactive Canvas & Table Explorer:** Supports pan, zoom, node search, detailed inspector panel, roadblock highlighting, and table toggle view.

### 4. Parallel Model Ingestion & Preparation Modes
- **5 Ingestion Strategies:** Supports Pretraining corpora, Supervised Fine-Tuning (SFT `.jsonl`), Retrieval-Augmented Generation (RAG `.json`), Tokenization prep, and hybrid workflows—each preparing chunks/JSON in parallel via Rayon and `256 KiB` `BufWriter`.

### 5. Local Model Inspection, Warm GPU Chat & Intelligence Rating (`-10` to `+10`)
- **Streaming Model Inspector (`ModelLoaderCard`):** Inspects `.gguf`, `.safetensors`, and `.onnx` internals with bounded `O(1)` tensor RAM (2-pass CPU weight scan via `candle-core`, topology breakdown, and safe abort).
- **Warm GPU Daemon (`llama-server.exe`) & Streaming Chat (`ModelChatStudio`):** Keeps `.gguf` models resident on GPU across turns via a managed localhost `llama-server` process, streams tokens over SSE (`/v1/chat/completions` → `model-chat-token`), cleans up automatically on model reload or app exit, supports 1-click launch of the built-in `llama-server` Web UI, and falls back to `llama-cli.exe` when needed.
- **Health & Intelligence Delta (`IntelligenceRatingCard`):** Scans for `NaN`/`Inf` tensor corruption and computes perplexity deltas + KL-divergence drift before and after ingestion (`-10..+10`).

### 6. Free Hugging Face Model Hub (`ModelHubView`)
- **Zero-Key Public Search & Inspection:** Searches Hugging Face repositories with quick-filter presets, inspects repository file trees (sorting `.gguf` and weight files to the top with a GGUF-only filter), and displays file sizes.
- **Streaming Downloads & Cancellation:** Streams downloads with live byte/percent progress (`hub-download-progress`), optional custom save folder selection (defaulting to AppData `models`), and clean mid-download cancellation.

### 7. Hardware Governance, Runtimes, Glass UI & Error Modal
- **CPU/GPU Workload Separation:** `pipeline_worker_threads()` gives the data pipeline full CPU core budget (up to `logical_cores - 2`), while `model_worker_threads(use_gpu, gpu_layers)` allocates `2..=4` lean driver threads when offloaded to GPU (or full CPU budget for CPU-only inference), alongside configurable RAM protection.
- **GPU Probing & Offloading:** Enumerates DXGI adapters and probes `llama.cpp` devices (`--list-devices`), passing explicit `-dev` selection and GPU layer offload counts (`-ngl`).
- **Inference & KV Cache Controls:** Persistent SQLite-backed settings for Temperature, Top-P, Top-K, Min-P, Repeat Penalty, Max Tokens, Context Size (`-c`), Batch Size (`-b`), Prompt Batch Threads (`-tb`), KV Cache quantization (`f16`, `q8_0`, `q4_0`), and `--fit` toggle.
- **Runtime Manager (`SettingsRuntimesView`):** Fetches Windows `.zip` runtimes (`ggml-org/llama.cpp` CUDA/Vulkan/CPU and `microsoft/onnxruntime`), verifies executables/DLLs on disk (pruning deleted entries), and tolerates offline startup.
- **Windows Dark Acrylic/Mica Glass & Unified Errors:** Uses dark-tinted Windows acrylic glass with Mica fallback, a dedicated **Capability Monitor** popout (`capability.html`), and `ErrorModal` for clear error inspection and copying.

---

## Workspace Layout

```text
ai-pipeline-studio/
├── Cargo.toml                             # Workspace root (Edition 2021, Resolver 2)
├── crates/
│   ├── core-types/                        # Shared structs, errors, resource & inference settings
│   ├── storage/                           # SQLite WAL + FTS5, checkpoints, settings, data catalog, runtime tracking
│   ├── processors/                        # 6-phase pipeline, stats, indexing, sort, readiness, categories, usability, feedback, code_graph
│   ├── model-engine/                      # Hardware budgeting, GGUF/Safetensors loader, ingestion, eval, llama-server/runtime_mgr, hub
│   └── app-ui/
│       ├── frontend/                      # Svelte 5 + TypeScript + Vite + Tailwind CSS v4 source
│       │   ├── index.html & capability.html
│       │   └── src/
│       │       ├── App.svelte, capabilityApp.svelte, app.css, lib/tauri.ts
│       │       └── components/            # Sidebar, PipelineCard, FeedbackQueueCard, DataCatalogModal,
│       │                                  # ModelLoaderCard, ModelChatStudio, IntelligenceRatingCard,
│       │                                  # DataGraphView, SettingsRuntimesView, ModelHubView, ErrorModal
│       ├── dist/                          # Vite production bundle served by Tauri (frontendDist: "../dist")
│       └── src-tauri/                     # Tauri v2 backend, state.rs, commands/, capabilities/, tauri.conf.json
