<script lang="ts">
  import { onMount } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import {
    api,
    type DataCard,
    type DeepModelReport,
    type IngestionStrategy,
    type ModelScanProgress,
  } from '../lib/tauri'

  interface Props {
    selectedCard: DataCard | null
    loadedModel: DeepModelReport | null
    inspectedModels?: DeepModelReport[]
    settingsChangedBanner: boolean
    onModelLoaded: (report: DeepModelReport) => void
    onClearActiveModel?: () => void | Promise<void>
    onSelectInspectedModel?: (report: DeepModelReport) => void | Promise<void>
    onRemoveInspectedModel?: (path: string) => void | Promise<void>
    onOpenCatalog: () => void
    onClearCatalog: () => void
    onOpenModelGraph: (strategy: IngestionStrategy) => void
    onOpenChatTab: () => void
  }

  let {
    selectedCard,
    loadedModel,
    inspectedModels = [],
    settingsChangedBanner,
    onModelLoaded,
    onClearActiveModel,
    onSelectInspectedModel,
    onRemoveInspectedModel,
    onOpenCatalog,
    onClearCatalog,
    onOpenModelGraph,
    onOpenChatTab,
  }: Props = $props()

  const steps = [
    '1. Parse Model Header & Metadata',
    '2. Map Neural Network Topology',
    '3. Streaming Weight Scan (Safe Threads)',
    '4. Compile Neural Statistics',
  ]

  let modelPath = $state('')
  let scanning = $state(false)
  let scanStep = $state(0)
  let scanPct = $state(0)
  let modelInfo = $state('')

  let strategy = $state<IngestionStrategy>('LoraFineTuneDataset')
  let chunkTokens = $state(512)
  let overlapTokens = $state(64)
  let microbatchSize = $state(50)
  let ingestInfo = $state('')
  let ingesting = $state(false)

  async function pickModel() {
    const picked = await api.pickModelFile()
    if (picked) modelPath = picked
  }

  export async function inspectCurrentModel() {
    if (!modelPath.trim()) {
      modelInfo = 'Select a .gguf, .safetensors, or .onnx model file first.'
      return
    }
    scanning = true
    scanStep = 1
    scanPct = 10
    modelInfo = 'Inspecting model...'
    try {
      const report = await api.loadAndInspectModel(modelPath)
      scanStep = 4
      scanPct = 100
      const p = report.profile
      modelInfo = `Loaded: ${p.model_name} | Format: ${p.format} | Arch: ${p.architecture} | Tensors: ${p.tensor_count}`
      onModelLoaded(report)
    } catch (e) {
      modelInfo = `Inspect failed: ${String(e)}`
    } finally {
      scanning = false
    }
  }

  async function crawlTargets() {
    try {
      const res = await api.crawlLoadedModelTargets(strategy)
      ingestInfo = `Target Layers (${res.strategy}): ${res.target_layers.length} layer(s), ${res.total_target_params.toLocaleString()} target params.`
    } catch (e) {
      ingestInfo = `Crawl failed: ${String(e)}`
    }
  }

  async function runIngestion() {
    ingesting = true
    ingestInfo = 'Running model ingestion...'
    try {
      const res = await api.runModelIngestion(strategy, selectedCard?.id ?? null, {
        chunk_tokens: chunkTokens,
        chunk_overlap_tokens: overlapTokens,
        microbatch_size: microbatchSize,
        sft_instruction_prefix:
          'Provide an accurate technical summary or answer grounded in this verified source:',
      })
      ingestInfo = `Ingested ${res.records_ingested} record(s), ${res.chunks_written} chunk(s), ~${res.estimated_tokens} tokens.\nArtifact: ${res.output_artifact ?? 'none'}`
    } catch (e) {
      ingestInfo = `Ingestion error: ${String(e)}`
    } finally {
      ingesting = false
    }
  }

async function useNewModel() {
    await onClearActiveModel?.()
    modelPath = ''
    scanStep = 0
    scanPct = 0
    modelInfo = 'Ready to inspect a new model (previously inspected models remain saved below).'
  }

  async function activateKeptModel(report: DeepModelReport) {
    await onSelectInspectedModel?.(report)
    const p = report.profile
    modelPath = p.path
    scanStep = 4
    scanPct = 100
    modelInfo = `Active: ${p.model_name} | Format: ${p.format} | Arch: ${p.architecture} | Tensors: ${p.tensor_count}`
  }

  onMount(() => {
    if (loadedModel?.profile?.path) {
      modelPath = loadedModel.profile.path
      scanStep = 4
      scanPct = 100
    }
    const unlisten = listen<ModelScanProgress>('model-inspect-progress', (ev) => {
      const nextStep = ev.payload.step_index ?? ev.payload.step
      const nextPct = ev.payload.progress_pct ?? ev.payload.percent
      const nextMsg =
        ev.payload.label && ev.payload.detail
          ? `${ev.payload.label}: ${ev.payload.detail}`
          : (ev.payload.detail ?? ev.payload.label ?? ev.payload.message)
      if (typeof nextStep === 'number') scanStep = nextStep
      if (typeof nextPct === 'number') scanPct = nextPct
      if (nextMsg) modelInfo = nextMsg
    })
    return () => {
      unlisten.then((fn) => fn())
    }
  })
</script>

<section class="glass-card space-y-3">
<div class="flex flex-wrap items-center justify-between gap-2">
    <h3 class="text-base font-semibold text-slate-100">2. Model Loader &amp; Ingestion</h3>
    {#if loadedModel}
      <div class="flex flex-wrap items-center gap-2">
        <button
          type="button"
          class="btn-secondary py-1.5 text-xs"
          disabled={scanning}
          onclick={useNewModel}
        >
          Use New Model (Keep Inspected)
        </button>
        <button class="btn-primary py-1.5 text-xs" onclick={onOpenChatTab}>
          {loadedModel.profile.format === 'Gguf'
            ? 'Open llama.cpp Chat →'
            : loadedModel.profile.format === 'Onnx'
              ? 'Open ONNX Prompt Window →'
              : 'Open Safetensors Chat →'}
        </button>
      </div>
    {/if}
  </div>

  {#if inspectedModels.length > 0}
    <div class="flex flex-wrap items-center gap-1.5 rounded-xl border border-white/10 bg-slate-950/40 px-3 py-2 text-xs">
      <span class="mr-1 text-slate-400">Inspected Shelf:</span>
      {#each inspectedModels as item (item.profile.path)}
        {@const isActive = loadedModel?.profile.path === item.profile.path}
        <div
          class="inline-flex items-center gap-1 rounded-lg border px-2 py-0.5 {isActive
            ? 'border-sky-400/60 bg-sky-500/20 text-sky-200'
            : 'border-white/10 bg-white/5 text-slate-300'}"
        >
          <button
            type="button"
            disabled={scanning}
            onclick={() => activateKeptModel(item)}
            class="hover:underline disabled:opacity-50"
          >
            {item.profile.model_name} ({item.profile.format})
          </button>
          <button
            type="button"
            aria-label="Remove from shelf"
            onclick={() => onRemoveInspectedModel?.(item.profile.path)}
            class="ml-1 text-slate-400 hover:text-rose-300"
          >
            ×
          </button>
        </div>
      {/each}
    </div>
  {/if}

  <div class="flex flex-wrap gap-2">
    <input
      bind:value={modelPath}
      placeholder="Select or paste path to .gguf / .safetensors / .onnx..."
      class="input-glass min-w-[220px] flex-1"
    />
    <button class="btn-secondary" disabled={scanning} onclick={pickModel}>Browse Model</button>
    <button class="btn-primary" disabled={scanning} onclick={inspectCurrentModel}>
      {scanning ? 'Inspecting...' : 'Inspect Model Internals'}
    </button>
    {#if scanning}
      <button class="btn-danger" onclick={() => api.cancelModelInspect()}>Abort Scan</button>
    {/if}
  </div>

  {#if loadedModel?.companions && loadedModel.profile.format !== 'Gguf'}
    <div class="flex flex-wrap items-center gap-2 rounded-xl border border-white/10 bg-slate-950/40 px-3 py-2 text-[11px] text-slate-300">
      <span class="text-slate-400">Folder Companions:</span>
      <span class={loadedModel.companions.has_config_json ? 'text-emerald-300' : 'text-slate-500'}>
        config.json {loadedModel.companions.has_config_json ? '✓' : '—'}
      </span>
      <span class={loadedModel.companions.has_tokenizer_json ? 'text-emerald-300' : 'text-slate-500'}>
        tokenizer.json {loadedModel.companions.has_tokenizer_json ? '✓' : '—'}
      </span>
      {#if loadedModel.profile.format === 'Onnx'}
        <span class={loadedModel.companions.has_genai_config_json ? 'text-emerald-300' : 'text-amber-300'}>
          genai_config.json {loadedModel.companions.has_genai_config_json ? '✓' : '—'}
        </span>
      {/if}
      {#if loadedModel.companions.detected_config_arch}
        <span class="rounded bg-white/10 px-1.5 py-0.5 text-sky-300">
          {loadedModel.companions.detected_config_arch}
        </span>
      {/if}
    </div>
  {/if}

  {#if settingsChangedBanner}
    <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-amber-400/45 bg-amber-400/12 px-3 py-2 text-xs text-amber-200">
      <span>Settings changed — reload model to apply updated config &amp; diagnostics.</span>
      <button class="btn-primary py-1 text-xs" onclick={inspectCurrentModel}>Reload Model</button>
    </div>
  {/if}
  <div class="grid gap-1 text-xs sm:grid-cols-2">
    {#each steps as label, idx}
      <div class={scanStep > idx ? 'text-emerald-300' : scanStep === idx + 1 ? 'text-sky-300' : 'text-slate-400'}>
        {scanStep > idx ? '●' : '○'} {label}
      </div>
    {/each}
  </div>

  <div class="h-2 overflow-hidden rounded-full bg-white/10">
    <div class="h-full bg-emerald-400 transition-all" style={`width:${Math.min(100, Math.max(0, scanPct))}%`}></div>
  </div>

  {#if modelInfo}
    <pre class="whitespace-pre-wrap rounded-xl border border-white/10 bg-slate-950/45 p-2.5 text-xs text-slate-300">{modelInfo}</pre>
  {/if}

  <hr class="border-white/10" />

  <div class="flex flex-wrap items-center gap-2">
    <div class="flex-1 rounded-xl border border-sky-400/30 bg-sky-400/10 px-3 py-1.5 text-xs text-slate-100">
      Dataset Source:
      <strong>
        {selectedCard
          ? `${selectedCard.name} (${selectedCard.approved_records} approved)`
          : 'Active Approved Queue'}
      </strong>
    </div>
    <button class="btn-secondary" onclick={onOpenCatalog}>Data Catalog</button>
    {#if selectedCard}
      <button class="btn-secondary" onclick={onClearCatalog}>Use Queue</button>
    {/if}
  </div>

  <div class="flex flex-wrap items-center gap-2">
    <select bind:value={strategy} class="input-glass min-w-[230px] flex-1" aria-label="Ingestion Strategy">
      <option value="LoraFineTuneDataset">LoRA Fine-Tune Dataset (.jsonl)</option>
      <option value="PretrainingCorpus">Pretraining Corpus (.jsonl + .txt)</option>
      <option value="SupervisedFineTuning">Supervised Fine-Tuning / SFT Pairs (.jsonl)</option>
      <option value="RagContextInjection">RAG Context Injection (Token-Chunked .json)</option>
      <option value="StreamingMicrobatchApi">Streaming / Microbatch / API &amp; Lambda (.ndjson)</option>
    </select>
    <button class="btn-secondary" onclick={crawlTargets}>Crawl Target Layers</button>
    <button class="btn-secondary" onclick={() => onOpenModelGraph(strategy)}>Layer Graph</button>
    <button class="btn-good" disabled={ingesting} onclick={runIngestion}>
      {ingesting ? 'Ingesting...' : 'Ingest Approved Data'}
    </button>
  </div>

  <div class="flex flex-wrap items-center gap-3 text-xs text-slate-400">
    <label class="flex items-center gap-1.5">
      Chunk Tokens
      <input type="number" bind:value={chunkTokens} min="64" max="8192" step="64" class="input-glass w-20" />
    </label>
    <label class="flex items-center gap-1.5">
      Overlap
      <input type="number" bind:value={overlapTokens} min="0" max="1024" step="16" class="input-glass w-20" />
    </label>
    <label class="flex items-center gap-1.5">
      Microbatch
      <input type="number" bind:value={microbatchSize} min="1" max="1000" step="10" class="input-glass w-20" />
    </label>
  </div>

  {#if ingestInfo}
    <pre class="whitespace-pre-wrap rounded-xl border border-white/10 bg-slate-950/45 p-2.5 text-xs text-slate-300">{ingestInfo}</pre>
  {/if}
</section>