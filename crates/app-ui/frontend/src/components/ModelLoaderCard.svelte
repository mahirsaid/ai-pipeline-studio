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
    settingsChangedBanner: boolean
    onModelLoaded: (report: DeepModelReport) => void
    onOpenCatalog: () => void
    onClearCatalog: () => void
    onOpenModelGraph: (strategy: IngestionStrategy) => void
    onOpenChatTab: () => void
  }

  let {
    selectedCard,
    loadedModel,
    settingsChangedBanner,
    onModelLoaded,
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

  onMount(() => {
    if (loadedModel?.profile?.path) {
      modelPath = loadedModel.profile.path
      scanStep = 4
      scanPct = 100
    }
    const unlisten = listen<ModelScanProgress>('model-inspect-progress', (ev) => {
      if (typeof ev.payload.step === 'number') scanStep = ev.payload.step
      if (typeof ev.payload.percent === 'number') scanPct = ev.payload.percent
      if (ev.payload.message) modelInfo = ev.payload.message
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
      <button class="btn-primary py-1.5 text-xs" onclick={onOpenChatTab}>
        Open Model Chat Studio →
      </button>
    {/if}
  </div>

  <div class="flex flex-wrap gap-2">
    <input
      bind:value={modelPath}
      readonly
      placeholder="Select .gguf / .safetensors / .onnx..."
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