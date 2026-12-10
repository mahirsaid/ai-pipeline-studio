<script lang="ts">
  import { onDestroy, onMount } from 'svelte'
  import { listen, type UnlistenFn } from '@tauri-apps/api/event'
  import {
    api,
    type HubModelSummary,
    type HubRepoFile,
    type HubDownloadProgress,
  } from '../lib/tauri'

  interface Props {
    onOpenWorkspace?: () => void
    onError?: (title: string, message: string) => void
  }

  let { onOpenWorkspace, onError }: Props = $props()

  const QUICK_QUERIES = ['gguf', 'qwen2.5 gguf', 'llama 3 gguf', 'mistral gguf', 'deepseek gguf']

  let query = $state('gguf')
  let limit = $state(20)
  let searching = $state(false)
  let models = $state<HubModelSummary[]>([])
  let searchStatus = $state('')

  let selectedRepo = $state<HubModelSummary | null>(null)
  let loadingFiles = $state(false)
  let files = $state<HubRepoFile[]>([])
  let ggufOnly = $state(false)

  let saveDir = $state('')
  let downloading = $state(false)
  let cancelling = $state(false)
  let activeDownloadFile = $state<string | null>(null)
  let progress = $state<HubDownloadProgress | null>(null)
  let lastSavedPath = $state<string | null>(null)
  let copiedPath = $state(false)

  let unlistenProgress: UnlistenFn | null = null

  const visibleFiles = $derived(
    ggufOnly ? files.filter((f) => f.is_gguf) : files
  )

  onMount(() => {
    void listen<HubDownloadProgress>('hub-download-progress', (event) => {
      progress = event.payload
      if (event.payload.saved_path) {
        lastSavedPath = event.payload.saved_path
      }
    }).then((fn) => {
      unlistenProgress = fn
    })

    void handleSearch()
  })

  onDestroy(() => {
    unlistenProgress?.()
    unlistenProgress = null
  })

  function formatBytes(bytes: number | null | undefined): string {
    if (bytes == null || bytes <= 0) return '—'
    const units = ['B', 'KB', 'MB', 'GB', 'TB']
    let v = bytes
    let idx = 0
    while (v >= 1024 && idx < units.length - 1) {
      v /= 1024
      idx++
    }
    return `${v.toFixed(idx === 0 ? 0 : 2)} ${units[idx]}`
  }

  function formatCount(n: number): string {
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`
    if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
    return String(n)
  }

  async function handleSearch(overrideQuery?: string) {
    if (overrideQuery !== undefined) {
      query = overrideQuery
    }
    searching = true
    searchStatus = ''
    try {
      const results = await api.searchHubModels(query.trim(), limit)
      models = results
      searchStatus = `${results.length} model${results.length === 1 ? '' : 's'} loaded`
      if (
        results.length > 0 &&
        (!selectedRepo || !results.some((m) => m.repo_id === selectedRepo?.repo_id))
      ) {
        await selectModel(results[0])
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      searchStatus = `Search failed: ${msg}`
      onError?.('Hugging Face Search Failed', msg)
    } finally {
      searching = false
    }
  }

  async function selectModel(model: HubModelSummary) {
    selectedRepo = model
    loadingFiles = true
    files = []
    try {
      files = await api.getHubModelFiles(model.repo_id)
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      onError?.('Failed to Load Repo Files', msg)
    } finally {
      loadingFiles = false
    }
  }

  async function handleBrowseSaveDir() {
    try {
      const picked = await api.pickDataFolder()
      if (picked) saveDir = picked
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      onError?.('Folder Picker Error', msg)
    }
  }

  async function handleDownload(file: HubRepoFile) {
    if (!selectedRepo || downloading) return
    downloading = true
    cancelling = false
    activeDownloadFile = file.filename
    lastSavedPath = null
    copiedPath = false
    progress = {
      repo_id: selectedRepo.repo_id,
      filename: file.filename,
      downloaded_bytes: 0,
      total_bytes: file.size_bytes,
      percent: 0,
      status: 'starting',
      saved_path: null,
    }

    try {
      const saved = await api.downloadHubModelFile(
        selectedRepo.repo_id,
        file.filename,
        saveDir.trim() || null
      )
      lastSavedPath = saved
      progress = {
        repo_id: selectedRepo.repo_id,
        filename: file.filename,
        downloaded_bytes: file.size_bytes ?? progress?.downloaded_bytes ?? 0,
        total_bytes: file.size_bytes ?? progress?.total_bytes ?? null,
        percent: 100,
        status: 'done',
        saved_path: saved,
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      if (msg.toLowerCase().includes('cancel')) {
        progress = progress ? { ...progress, status: 'cancelled' } : null
      } else {
        progress = progress ? { ...progress, status: 'error' } : null
        onError?.('Model Download Failed', msg)
      }
    } finally {
      downloading = false
      cancelling = false
      activeDownloadFile = null
    }
  }

  async function handleCancelDownload() {
    if (!downloading || cancelling) return
    cancelling = true
    try {
      await api.cancelHubDownload()
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      onError?.('Cancel Download Failed', msg)
    }
  }

  async function copySavedPath() {
    if (!lastSavedPath) return
    try {
      await navigator.clipboard.writeText(lastSavedPath)
      copiedPath = true
      setTimeout(() => (copiedPath = false), 2000)
    } catch {
      // Ignore clipboard failures
    }
  }
</script>

<div class="flex flex-col gap-4">
  <section class="glass-card flex flex-col gap-3">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div>
        <h3 class="text-base font-semibold text-slate-100">Hugging Face Model Hub</h3>
        <p class="text-xs text-slate-400">
          Search public repositories, inspect GGUF &amp; weight files, and stream downloads locally.
        </p>
      </div>
      {#if searchStatus}
        <span class="badge-info">{searchStatus}</span>
      {/if}
    </div>

    <form
      class="flex flex-wrap items-center gap-2"
      onsubmit={(e) => {
        e.preventDefault()
        void handleSearch()
      }}
    >
      <input
        type="text"
        class="input-dark flex-1 min-w-[220px]"
        placeholder="Search Hugging Face (e.g. qwen2.5 gguf, llama, mistral)..."
        bind:value={query}
      />
      <select class="input-dark w-28" bind:value={limit} aria-label="Result limit">
        <option value={12}>12 results</option>
        <option value={20}>20 results</option>
        <option value={40}>40 results</option>
      </select>
      <button type="submit" class="btn-primary" disabled={searching}>
        {searching ? 'Searching...' : 'Search Hub'}
      </button>
    </form>

    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex flex-wrap items-center gap-1.5">
        <span class="text-[11px] text-slate-400 mr-1">Quick:</span>
        {#each QUICK_QUERIES as preset}
          <button
            type="button"
            class="pill-tag hover:bg-white/15 cursor-pointer transition"
            onclick={() => void handleSearch(preset)}
          >
            {preset}
          </button>
        {/each}
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <input
          type="text"
          class="input-dark w-64 text-xs"
          placeholder="Save folder (optional — defaults to AppData/models)"
          bind:value={saveDir}
        />
        <button type="button" class="btn-secondary text-xs" onclick={handleBrowseSaveDir}>
          Browse Folder
        </button>
      </div>
    </div>
  </section>

  {#if progress}
    <section class="glass-card flex flex-col gap-2">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="min-w-0">
          <div class="flex items-center gap-2">
            <span class="text-sm font-medium text-slate-100 truncate">
              {progress.repo_id} / {progress.filename}
            </span>
            <span
              class={progress.status === 'done'
                ? 'badge-ok'
                : progress.status === 'error'
                  ? 'badge-err'
                  : progress.status === 'cancelled'
                    ? 'badge-warn'
                    : 'badge-info'}
            >
              {progress.status}
            </span>
          </div>
          <div class="text-xs text-slate-400 mt-0.5">
            {formatBytes(progress.downloaded_bytes)}
            {#if progress.total_bytes}
              / {formatBytes(progress.total_bytes)}
            {/if}
            ({progress.percent.toFixed(1)}%)
          </div>
        </div>

        <div class="flex items-center gap-2 shrink-0">
          {#if downloading}
            <button
              type="button"
              class="btn-danger text-xs"
              disabled={cancelling}
              onclick={handleCancelDownload}
            >
              {cancelling ? 'Cancelling...' : 'Cancel Download'}
            </button>
          {/if}
          {#if lastSavedPath && !downloading}
            <button type="button" class="btn-secondary text-xs" onclick={copySavedPath}>
              {copiedPath ? 'Copied Path' : 'Copy Path'}
            </button>
            {#if onOpenWorkspace}
              <button type="button" class="btn-primary text-xs" onclick={onOpenWorkspace}>
                Open Workspace
              </button>
            {/if}
          {/if}
        </div>
      </div>

      <div class="h-2 w-full rounded-full bg-white/10 overflow-hidden">
        <div
          class="h-full bg-sky-400 transition-all duration-150"
          style={`width: ${Math.max(0, Math.min(100, progress.percent))}%`}
        ></div>
      </div>

      {#if lastSavedPath}
        <div class="text-[11px] font-mono text-emerald-300/90 break-all">
          Saved to: {lastSavedPath}
        </div>
      {/if}
    </section>
  {/if}

  <div class="grid grid-cols-1 xl:grid-cols-12 gap-4">
    <section class="glass-card xl:col-span-5 flex flex-col gap-3 min-h-[420px]">
      <div class="flex items-center justify-between">
        <h4 class="text-sm font-semibold text-slate-100">Repositories</h4>
        <span class="text-xs text-slate-400">{models.length}</span>
      </div>

      {#if searching && models.length === 0}
        <div class="text-sm text-slate-400 py-8 text-center">Searching Hugging Face...</div>
      {:else if models.length === 0}
        <div class="text-sm text-slate-400 py-8 text-center">
          No models found. Try another query.
        </div>
      {:else}
        <div class="flex flex-col gap-2 max-h-[540px] overflow-y-auto pr-1">
          {#each models as m (m.repo_id)}
            {@const isSelected = selectedRepo?.repo_id === m.repo_id}
            <button
              type="button"
              class={`text-left rounded-xl border p-3 transition cursor-pointer ${
                isSelected
                  ? 'border-sky-400/50 bg-sky-400/12'
                  : 'border-white/10 bg-black/25 hover:bg-white/6'
              }`}
              onclick={() => void selectModel(m)}
            >
              <div class="flex items-start justify-between gap-2">
                <span class="text-sm font-medium text-slate-100 break-all">{m.repo_id}</span>
                {#if m.pipeline_tag}
                  <span class="pill-tag shrink-0">{m.pipeline_tag}</span>
                {/if}
              </div>
              <div class="mt-1.5 flex flex-wrap items-center gap-3 text-xs text-slate-400">
                <span>⬇ {formatCount(m.downloads)}</span>
                <span>♥ {formatCount(m.likes)}</span>
                {#if m.private}
                  <span class="badge-warn">Private</span>
                {/if}
              </div>
              {#if m.tags.length > 0}
                <div class="mt-2 flex flex-wrap gap-1">
                  {#each m.tags.slice(0, 4) as tag}
                    <span class="text-[10px] px-1.5 py-0.5 rounded bg-white/6 text-slate-300 border border-white/10">
                      {tag}
                    </span>
                  {/each}
                </div>
              {/if}
            </button>
          {/each}
        </div>
      {/if}
    </section>

    <section class="glass-card xl:col-span-7 flex flex-col gap-3 min-h-[420px]">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="min-w-0">
          <h4 class="text-sm font-semibold text-slate-100 truncate">
            {selectedRepo ? selectedRepo.repo_id : 'Repository Files'}
          </h4>
          <p class="text-xs text-slate-400">
            GGUF and weight files are sorted to the top.
          </p>
        </div>

        <label class="flex items-center gap-2 text-xs text-slate-300 cursor-pointer select-none">
          <input type="checkbox" class="accent-sky-400" bind:checked={ggufOnly} />
          GGUF only
        </label>
      </div>

      {#if !selectedRepo}
        <div class="text-sm text-slate-400 py-8 text-center">
          Select a repository on the left to inspect downloadable files.
        </div>
      {:else if loadingFiles}
        <div class="text-sm text-slate-400 py-8 text-center">Loading repository file tree...</div>
      {:else if visibleFiles.length === 0}
        <div class="text-sm text-slate-400 py-8 text-center">
          {ggufOnly ? 'No .gguf files found in this repo. Uncheck "GGUF only" to see all files.' : 'No files listed in this repository.'}
        </div>
      {:else}
        <div class="flex flex-col gap-2 max-h-[540px] overflow-y-auto pr-1">
          {#each visibleFiles as file (file.filename)}
            <div class="rounded-xl border border-white/10 bg-black/25 px-3 py-2.5 flex flex-wrap items-center justify-between gap-2">
              <div class="min-w-0 flex-1">
                <div class="flex flex-wrap items-center gap-2">
                  <span class="text-xs font-mono text-slate-100 break-all">{file.filename}</span>
                  {#if file.is_gguf}
                    <span class="badge-ok">GGUF</span>
                  {:else if file.is_model_weight}
                    <span class="badge-info">Weight</span>
                  {/if}
                </div>
                <div class="text-[11px] text-slate-400 mt-0.5">
                  Size: {formatBytes(file.size_bytes)}
                </div>
              </div>

              <button
                type="button"
                class={file.is_gguf ? 'btn-primary text-xs shrink-0' : 'btn-secondary text-xs shrink-0'}
                disabled={downloading}
                onclick={() => void handleDownload(file)}
              >
                {activeDownloadFile === file.filename ? 'Downloading...' : 'Download'}
              </button>
            </div>
          {/each}
        </div>
      {/if}
    </section>
  </div>
</div>