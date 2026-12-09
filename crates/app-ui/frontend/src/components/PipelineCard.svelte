<script lang="ts">
  import { onMount } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import {
    api,
    type DataCard,
    type PipelineStatsSnapshot,
    type ResumableRunInfo,
  } from '../lib/tauri'

  interface Props {
    cpuUsagePct: number
    onPipelineComplete: () => void
    onOpenDatasetGraph: (cardId: string | null) => void
    onCardSaved: (card: DataCard) => void
  }

  let { cpuUsagePct, onPipelineComplete, onOpenDatasetGraph, onCardSaved }: Props = $props()

  const phases = [
    { idx: 1, label: '1. Examining' },
    { idx: 2, label: '2. Cleaning' },
    { idx: 3, label: '3. Cleansing' },
    { idx: 4, label: '4. Deduplicating' },
    { idx: 5, label: '5. Categorizing' },
    { idx: 6, label: '6. Scoring' },
  ]

  let sourcePath = $state('')
  let sourceKind = $state<'file' | 'folder'>('file')
  let statusLine = $state('Idle — select a Hister DB, Excel/CSV, JSON/JSONL file, or folder.')
  let running = $state(false)
  let showNumeric = $state(false)
  let stats = $state<PipelineStatsSnapshot | null>(null)
  let resumable = $state<ResumableRunInfo | null>(null)
  let logs = $state<string[]>([])

  let showSaveCard = $state(false)
  let cardName = $state('')
  let cardCategory = $state('')
  let cardAutoApprove = $state(true)
  let cardSaveMsg = $state('')

  let canvasEl = $state<HTMLCanvasElement | null>(null)
  let cpuSamples: number[] = []

  function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
  }

  function addLog(line: string) {
    const stamped = `[${new Date().toLocaleTimeString()}] ${line}`
    logs = [...logs.slice(-80), stamped]
  }

  function drawSparkline() {
    if (!canvasEl) return
    const ctx = canvasEl.getContext('2d')
    if (!ctx) return
    const w = canvasEl.width
    const h = canvasEl.height
    ctx.clearRect(0, 0, w, h)
    if (cpuSamples.length < 2) return
    ctx.strokeStyle = '#5ac8fa'
    ctx.lineWidth = 1.75
    ctx.beginPath()
    cpuSamples.forEach((v, i) => {
      const x = (i / Math.max(1, cpuSamples.length - 1)) * (w - 4) + 2
      const y = h - 3 - (Math.min(100, Math.max(0, v)) / 100) * (h - 6)
      if (i === 0) ctx.moveTo(x, y)
      else ctx.lineTo(x, y)
    })
    ctx.stroke()
  }

  $effect(() => {
    if (running || stats) {
      cpuSamples = [...cpuSamples.slice(-35), cpuUsagePct]
      drawSparkline()
    }
  })

  async function refreshResumable() {
    try {
      resumable = await api.getResumableRun()
    } catch {
      resumable = null
    }
  }

  async function pickFile() {
    try {
      const p = await api.pickDataFile()
      if (!p) return
      sourcePath = p
      sourceKind = 'file'
      const est = await api.previewDataSource(p)
      statusLine = `Ready: ~${est.estimated_records} record(s), ${formatBytes(est.total_bytes)}`
      addLog(`Selected file: ${p} (~${est.estimated_records} records)`)
    } catch (e) {
      statusLine = `Selection error: ${String(e)}`
    }
  }

  async function pickFolder() {
    try {
      const p = await api.pickDataFolder()
      if (!p) return
      sourcePath = p
      sourceKind = 'folder'
      const est = await api.previewDataSource(p)
      statusLine = `Ready: ~${est.estimated_records} file(s), ${formatBytes(est.total_bytes)}`
      addLog(`Selected folder: ${p} (~${est.estimated_records} files)`)
    } catch (e) {
      statusLine = `Selection error: ${String(e)}`
    }
  }

  function suggestCardName(path: string): string {
    const base = path.split(/[\\/]/).filter(Boolean).pop() || 'dataset'
    return base.replace(/\.[^.]+$/, '')
  }

  async function runPipeline() {
    if (!sourcePath.trim()) {
      statusLine = 'Select a data file or folder first.'
      return
    }
    running = true
    showSaveCard = false
    cardSaveMsg = ''
    stats = null
    cpuSamples = []
    addLog(`Starting pipeline on ${sourcePath}`)
    try {
      const finalSnap = await api.runDataPipeline(sourceKind, sourcePath)
      stats = finalSnap
      statusLine = `Complete — ${finalSnap.total_records} kept, ${finalSnap.duplicates_discarded} dupes discarded, ${finalSnap.usable_count} usable.`
      if (finalSnap.run_id) {
        cardName = suggestCardName(sourcePath)
        cardCategory = Object.keys(finalSnap.category_counts)[0] || 'general'
        showSaveCard = true
      }
      await refreshResumable()
      onPipelineComplete()
    } catch (e) {
      statusLine = String(e)
      addLog(`Stopped: ${String(e)}`)
      await refreshResumable()
      onPipelineComplete()
    } finally {
      running = false
    }
  }

  async function resumePipeline() {
    running = true
    showSaveCard = false
    try {
      const finalSnap = await api.resumeDataPipeline()
      stats = finalSnap
      statusLine = `Resumed & completed — ${finalSnap.total_records} kept, ${finalSnap.usable_count} usable.`
      if (finalSnap.run_id && resumable) {
        cardName = suggestCardName(resumable.source_path)
        cardCategory = Object.keys(finalSnap.category_counts)[0] || 'general'
        showSaveCard = true
      }
      await refreshResumable()
      onPipelineComplete()
    } catch (e) {
      statusLine = String(e)
      await refreshResumable()
    } finally {
      running = false
    }
  }

  async function saveDataCard() {
    if (!stats?.run_id) return
    try {
      const card = await api.createDataCard(
        stats.run_id,
        cardName.trim() || 'dataset-card',
        cardCategory.trim() || 'general',
        cardAutoApprove,
      )
      showSaveCard = false
      cardSaveMsg = `Saved Data Card "${card.name}" (${card.approved_records} approved).`
      onCardSaved(card)
      onPipelineComplete()
    } catch (e) {
      cardSaveMsg = `Save failed: ${String(e)}`
    }
  }

  onMount(() => {
    refreshResumable()
    const u1 = listen<string>('pipeline-status', (ev) => {
      statusLine = ev.payload
      addLog(ev.payload)
    })
    const u2 = listen<PipelineStatsSnapshot>('pipeline-progress', (ev) => {
      stats = ev.payload
    })
    return () => {
      u1.then((fn) => fn())
      u2.then((fn) => fn())
    }
  })

  let usablePct = $derived.by(() => {
    if (!stats) return 0
    const tot = stats.usable_count + stats.dirty_wasted_count
    return tot > 0 ? (stats.usable_count / tot) * 100 : 0
  })
</script>

<section class="glass-card space-y-3">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <h3 class="text-base font-semibold text-slate-100">1. Stacked Data Progress &amp; Usability</h3>
    <div class="flex items-center gap-2">
      <button class="btn-secondary" onclick={() => onOpenDatasetGraph(null)}>Dataset Graph</button>
      <button class="btn-secondary" onclick={() => (showNumeric = !showNumeric)}>
        View: {showNumeric ? 'Numeric' : 'Graph'}
      </button>
    </div>
  </div>

  <div class="text-xs font-medium text-sky-300">{statusLine}</div>

  {#if resumable && !running}
    <div class="flex flex-wrap items-center gap-2 rounded-xl border border-sky-400/35 bg-sky-400/10 p-2.5 text-xs">
      <span class="flex-1 text-slate-200">
        Incomplete run: <strong>{resumable.source_path}</strong> ({resumable.records_processed} saved, {resumable.remaining_staged} staged)
      </span>
      <button class="btn-primary py-1.5 text-xs" onclick={resumePipeline}>Resume</button>
      <button
        class="btn-secondary"
        onclick={async () => {
          await api.discardResumableRun()
          await refreshResumable()
        }}
      >
        Discard
      </button>
    </div>
  {/if}

  {#if showSaveCard && stats}
    <div class="space-y-2 rounded-xl border border-emerald-400/40 bg-emerald-400/10 p-3 text-xs">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <strong class="text-emerald-300">Pipeline Complete — Save as Reusable Data Card?</strong>
        <span class="text-slate-300">
          {stats.usable_count} usable / {stats.total_records} total ({stats.duplicates_discarded} dupes dropped)
        </span>
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <input bind:value={cardName} class="input-glass min-w-[160px] flex-[2]" placeholder="Dataset name" />
        <input bind:value={cardCategory} class="input-glass min-w-[130px] flex-1" placeholder="Category" />
        <label class="flex cursor-pointer items-center gap-1.5 text-slate-200">
          <input type="checkbox" bind:checked={cardAutoApprove} />
          Approve usable (&ge;55%)
        </label>
        <button class="btn-good" onclick={saveDataCard}>Save Data Card</button>
        <button class="btn-secondary" onclick={() => (showSaveCard = false)}>Dismiss</button>
      </div>
    </div>
  {/if}

  {#if cardSaveMsg}
    <div class="text-xs text-emerald-300">{cardSaveMsg}</div>
  {/if}

  {#if running || stats}
    <div class="flex flex-wrap gap-1.5">
      {#each phases as p}
        {@const cur = stats?.phase_index ?? 1}
        <span
          class={`rounded-full border px-2.5 py-0.5 text-[11px] font-semibold ${
            cur > p.idx || stats?.current_phase === 'Complete'
              ? 'border-emerald-400/45 bg-emerald-400/15 text-emerald-300'
              : cur === p.idx
                ? 'border-sky-400/55 bg-sky-400/18 text-sky-300'
                : 'border-white/10 bg-white/5 text-slate-400'
          }`}
        >
          {p.label}
        </span>
      {/each}
    </div>

    {#if showNumeric && stats}
      <div class="grid grid-cols-2 gap-2 rounded-xl border border-white/10 bg-slate-950/50 p-3 text-xs text-slate-300 sm:grid-cols-4">
        <div>Kept: <strong class="text-slate-100">{stats.total_records}</strong></div>
        <div>Dupes Dropped: <strong class="text-slate-100">{stats.duplicates_discarded}</strong></div>
        <div>Usable: <strong class="text-emerald-300">{stats.usable_count} ({usablePct.toFixed(1)}%)</strong></div>
        <div>Dirty: <strong class="text-rose-300">{stats.dirty_wasted_count}</strong></div>
      </div>
    {:else}
      <div class="flex items-center gap-3 rounded-xl border border-white/10 bg-slate-950/45 p-2.5">
        <div class="flex flex-1 flex-col gap-1.5">
          <div class="h-2.5 overflow-hidden rounded-full bg-white/10">
            <div
              class="h-full bg-gradient-to-r from-sky-400 to-indigo-400 transition-all"
              style={`width:${(stats?.progress_pct ?? 0).toFixed(1)}%`}
            ></div>
          </div>
          <div class="flex h-3.5 overflow-hidden rounded-full bg-white/10">
            <div class="bg-emerald-400 transition-all" style={`width:${usablePct.toFixed(1)}%`}></div>
            <div
              class="bg-rose-400 transition-all"
              style={`width:${(stats && stats.usable_count + stats.dirty_wasted_count > 0 ? 100 - usablePct : 0).toFixed(1)}%`}
            ></div>
          </div>
          <div class="text-[11px] text-slate-400">
            Progress: {(stats?.progress_pct ?? 0).toFixed(1)}% | Remaining: {stats?.remaining_records ?? 0} | CPU: {cpuUsagePct.toFixed(0)}%
          </div>
        </div>
        <canvas bind:this={canvasEl} width="144" height="38" class="rounded-md border border-white/10 bg-black/30"></canvas>
      </div>
    {/if}
  {/if}

  <div class="flex flex-wrap items-center gap-2">
    <input
      bind:value={sourcePath}
      readonly
      placeholder="No data source selected..."
      class="input-glass min-w-[220px] flex-1"
    />
    <button class="btn-secondary" disabled={running} onclick={pickFile}>Browse File</button>
    <button class="btn-secondary" disabled={running} onclick={pickFolder}>Browse Folder</button>
    {#if sourcePath && !running}
      <button
        class="btn-secondary"
        onclick={() => {
          sourcePath = ''
          statusLine = 'Idle — select a data source.'
        }}
      >
        Clear
      </button>
    {/if}
    <button class="btn-primary" disabled={running} onclick={runPipeline}>
      {running ? 'Running...' : 'Run Pipeline'}
    </button>
    {#if running}
      <button class="btn-danger" onclick={() => api.cancelPipeline()}>Abort / Save</button>
    {/if}
  </div>

  <div class="h-24 overflow-y-auto whitespace-pre-wrap rounded-xl border border-white/10 bg-slate-950/50 p-2.5 font-mono text-[11px] text-slate-400">
    {logs.length > 0 ? logs.join('\n') : 'Ready — activity log will stream here during upload & processing.'}
  </div>
</section>