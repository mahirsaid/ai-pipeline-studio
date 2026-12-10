<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import {
    api,
    type HubModelSummary,
    type HubModelFile,
    type HubDownloadProgress,
  } from '../lib/tauri';

  interface Props {
    onOpenWorkspace?: () => void;
    onError?: (title: string, msg: string) => void;
  }

  let { onOpenWorkspace, onError }: Props = $props();

  let source = $state<'all' | 'huggingface' | 'ollama' | 'github'>('all');
  let formatFilter = $state<'all' | 'gguf' | 'safetensors' | 'onnx'>('gguf');
  let query = $state('Qwen2.5');
  let searching = $state(false);
  let results = $state<HubModelSummary[]>([]);
  let searchError = $state<string | null>(null);

  let selectedModel = $state<HubModelSummary | null>(null);
  let files = $state<HubModelFile[]>([]);
  let loadingFiles = $state(false);
  let filesError = $state<string | null>(null);

  let saveDir = $state('');
  let activeFilename = $state<string | null>(null);
  let activeRepoId = $state<string | null>(null);
  let progress = $state<HubDownloadProgress | null>(null);
  let downloadStatus = $state<'idle' | 'downloading' | 'done' | 'error'>('idle');
  let savedPath = $state<string | null>(null);
  let downloadError = $state<string | null>(null);

  let unlistenProgress: UnlistenFn | null = null;

  const PRESETS = [
    { label: 'Qwen2.5 7B', q: 'Qwen2.5-7B-Instruct' },
    { label: 'Llama 3.2 3B', q: 'Llama-3.2-3B-Instruct' },
    { label: 'Mistral 7B', q: 'Mistral-7B-Instruct' },
    { label: 'Phi-3.5 Mini', q: 'Phi-3.5-mini-instruct' },
    { label: 'DeepSeek R1 Distill', q: 'DeepSeek-R1-Distill-Qwen-7B' },
  ];

  onMount(async () => {
    unlistenProgress = await listen<HubDownloadProgress>('hub-download-progress', (event) => {
      const p = event.payload;
      progress = p;
      if (activeFilename && p.filename === activeFilename) {
        downloadStatus = 'downloading';
      }
    });
    await runSearch();
  });

  onDestroy(() => {
    unlistenProgress?.();
  });

  async function runSearch() {
    searching = true;
    searchError = null;
    try {
      results = await api.searchHubModels(source, query.trim(), formatFilter);
    } catch (e) {
      searchError = e instanceof Error ? e.message : String(e);
    } finally {
      searching = false;
    }
  }

  function filterPreloaded(items: HubModelFile[]): HubModelFile[] {
    if (formatFilter === 'all') return items;
    const ext = `.${formatFilter}`;
    return items.filter((f) => f.filename.toLowerCase().endsWith(ext));
  }

  async function selectModel(model: HubModelSummary) {
    selectedModel = model;
    files = [];
    filesError = null;

    if (model.source === 'github' && model.preloaded_files.length > 0) {
      files = filterPreloaded(model.preloaded_files);
      return;
    }

    loadingFiles = true;
    try {
      const fetched = await api.getHubModelFiles(
        model.source,
        model.id,
        formatFilter === 'all' ? null : formatFilter
      );
      files = fetched.length > 0 ? fetched : filterPreloaded(model.preloaded_files);
    } catch (e) {
      filesError = e instanceof Error ? e.message : String(e);
    } finally {
      loadingFiles = false;
    }
  }

  async function pickSaveFolder() {
    const picked = await api.pickDataFolder();
    if (picked) saveDir = picked;
  }

  async function startDownload(file: HubModelFile) {
    activeFilename = file.filename;
    activeRepoId = file.repo_id;
    downloadStatus = 'downloading';
    savedPath = null;
    downloadError = null;
    progress = {
      filename: file.filename,
      downloaded_bytes: 0,
      total_bytes: file.size_bytes,
      progress_pct: 0,
    };

    try {
      const path = await api.downloadHubModel(
        file.download_url,
        file.repo_id,
        file.filename,
        saveDir.trim() || null
      );
      savedPath = path;
      downloadStatus = 'done';
      if (progress) {
        progress = { ...progress, progress_pct: 100 };
      }
    } catch (e) {
      downloadStatus = 'error';
      const msg = e instanceof Error ? e.message : String(e);
      downloadError = msg;
      onError?.('Hub Download Error', msg);
    }
  }

  async function cancelDownload() {
    if (!activeFilename) return;
    try {
      await api.cancelHubDownload();
      downloadStatus = 'idle';
      activeFilename = null;
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      downloadError = msg;
      onError?.('Hub Cancel Error', msg);
    }
  }

  function formatBytes(bytes: number | null | undefined): string {
    if (bytes == null || bytes <= 0) return '—';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let val = bytes;
    let i = 0;
    while (val >= 1024 && i < units.length - 1) {
      val /= 1024;
      i++;
    }
    return `${val.toFixed(val >= 100 || i === 0 ? 0 : 1)} ${units[i]}`;
  }

  function formatCount(n: number): string {
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
    if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
    return String(n);
  }
</script>

<div class="space-y-6">
  <!-- Search & Filters -->
  <section class="rounded-xl border border-slate-800 bg-slate-900/60 p-5">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h2 class="text-base font-semibold text-slate-100">Model Hub Browser</h2>
        <p class="text-xs text-slate-400">
          Search Hugging Face, Ollama, and GitHub Releases, inspect VRAM fit, and stream downloads locally.
        </p>
      </div>
      <div class="flex flex-wrap gap-1.5">
        {#each PRESETS as preset}
          <button
            type="button"
            onclick={() => {
              query = preset.q;
              runSearch();
            }}
            class="rounded-md border border-slate-700/80 bg-slate-800/70 px-2.5 py-1 text-xs text-slate-300 hover:border-sky-500/60 hover:text-sky-200"
          >
            {preset.label}
          </button>
        {/each}
      </div>
    </div>

    <form
      class="mt-4 flex flex-wrap gap-2"
      onsubmit={(e) => {
        e.preventDefault();
        runSearch();
      }}
    >
      <select
        bind:value={source}
        onchange={runSearch}
        aria-label="Model hub source"
        class="rounded-lg border border-slate-700 bg-slate-950/80 px-3 py-2 text-sm text-slate-100 focus:border-sky-500 focus:outline-none"
      >
        <option value="all">All Sources</option>
        <option value="huggingface">Hugging Face</option>
        <option value="ollama">Ollama</option>
        <option value="github">GitHub</option>
      </select>

      <select
        bind:value={formatFilter}
        onchange={() => {
          runSearch();
          if (selectedModel) selectModel(selectedModel);
        }}
        aria-label="Model format filter"
        class="rounded-lg border border-slate-700 bg-slate-950/80 px-3 py-2 text-sm text-slate-100 focus:border-sky-500 focus:outline-none"
      >
        <option value="gguf">GGUF (Chat Ready)</option>
        <option value="all">All Formats</option>
        <option value="safetensors">Safetensors</option>
        <option value="onnx">ONNX</option>
      </select>

      <input
        type="text"
        bind:value={query}
        placeholder="Search models (e.g. Qwen2.5, Llama-3.2, Mistral)..."
        class="min-w-[220px] flex-1 rounded-lg border border-slate-700 bg-slate-950/80 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-sky-500 focus:outline-none"
      />

      <button
        type="submit"
        disabled={searching}
        class="rounded-lg bg-sky-600 px-4 py-2 text-sm font-medium text-white hover:bg-sky-500 disabled:opacity-50"
      >
        {searching ? 'Searching...' : 'Search'}
      </button>
    </form>

    <div class="mt-3 flex flex-wrap items-center gap-2 text-xs">
      <span class="text-slate-400">Save folder:</span>
      <input
        type="text"
        bind:value={saveDir}
        placeholder="Default (AppData/models)"
        class="min-w-[220px] flex-1 rounded-md border border-slate-700/80 bg-slate-950/70 px-2.5 py-1 text-xs text-slate-200 placeholder-slate-500 focus:border-sky-500 focus:outline-none"
      />
      <button
        type="button"
        onclick={pickSaveFolder}
        class="rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1 text-xs text-slate-200 hover:border-slate-500"
      >
        Browse Folder
      </button>
      {#if saveDir}
        <button
          type="button"
          onclick={() => (saveDir = '')}
          class="text-xs text-slate-400 hover:text-slate-200"
        >
          Reset
        </button>
      {/if}
    </div>

    {#if searchError}
      <div class="mt-3 rounded-lg border border-rose-500/40 bg-rose-950/40 px-3 py-2 text-xs text-rose-200">
        {searchError}
      </div>
    {/if}
  </section>

  <!-- Active Download Banner -->
  {#if downloadStatus !== 'idle'}
    <section class="rounded-xl border border-slate-700 bg-slate-900/80 p-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="min-w-0 flex-1">
          <div class="flex items-center gap-2 text-sm font-medium text-slate-100">
            <span class="truncate">{activeRepoId ? `${activeRepoId} / ` : ''}{activeFilename ?? ''}</span>
            <span
              class="rounded px-1.5 py-0.5 text-[10px] uppercase {downloadStatus === 'done'
                ? 'bg-emerald-500/20 text-emerald-300'
                : downloadStatus === 'error'
                  ? 'bg-rose-500/20 text-rose-300'
                  : 'bg-sky-500/20 text-sky-300'}"
            >
              {downloadStatus}
            </span>
          </div>
          {#if progress}
            <div class="mt-2 h-2 w-full overflow-hidden rounded-full bg-slate-800">
              <div
                class="h-full bg-sky-500 transition-all"
                style="width: {Math.min(100, Math.max(0, progress.progress_pct ?? 0))}%"
              ></div>
            </div>
            <div class="mt-1 flex justify-between text-xs text-slate-400">
              <span>
                {formatBytes(progress.downloaded_bytes)} / {formatBytes(progress.total_bytes)}
              </span>
              <span>{(progress.progress_pct ?? 0).toFixed(1)}%</span>
            </div>
          {/if}
          {#if savedPath}
            <p class="mt-1.5 truncate text-xs text-emerald-300">Saved to: {savedPath}</p>
          {/if}
          {#if downloadError}
            <p class="mt-1.5 text-xs text-rose-300">{downloadError}</p>
          {/if}
        </div>

        <div class="flex items-center gap-2">
          {#if downloadStatus === 'downloading'}
            <button
              type="button"
              onclick={cancelDownload}
              class="rounded-lg border border-rose-500/50 bg-rose-950/50 px-3 py-1.5 text-xs font-medium text-rose-200 hover:bg-rose-900/60"
            >
              Cancel
            </button>
          {/if}
          {#if downloadStatus === 'done' && savedPath && onOpenWorkspace}
            <button
              type="button"
              onclick={() => onOpenWorkspace?.()}
              class="rounded-lg bg-emerald-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-emerald-500"
            >
              Open Workspace →
            </button>
          {/if}
        </div>
      </div>
    </section>
  {/if}

  <!-- Two-column Results & Files -->
  <div class="grid gap-5 lg:grid-cols-12">
    <section class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 lg:col-span-5">
      <div class="mb-3 flex items-center justify-between">
        <h3 class="text-sm font-semibold text-slate-200">Repositories ({results.length})</h3>
      </div>

      {#if results.length === 0 && !searching}
        <p class="py-8 text-center text-xs text-slate-500">
          No repositories matched your query and format filter.
        </p>
      {:else}
        <div class="max-h-[540px] space-y-2 overflow-y-auto pr-1">
          {#each results as model (`${model.source}:${model.id}`)}
            {@const isSelected =
              selectedModel?.source === model.source && selectedModel?.id === model.id}
            <button
              type="button"
              onclick={() => selectModel(model)}
              class="w-full rounded-lg border p-3 text-left transition {isSelected
                ? 'border-sky-500 bg-sky-950/30'
                : 'border-slate-800 bg-slate-950/50 hover:border-slate-700'}"
            >
              <div class="flex items-start justify-between gap-2">
                <span class="break-all text-sm font-medium text-slate-100">{model.id}</span>
                <span class="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 text-[10px] uppercase text-slate-300">
                  {model.source}
                </span>
              </div>
              {#if model.summary}
                <p class="mt-1 line-clamp-2 text-xs text-slate-400">{model.summary}</p>
              {/if}
              <div class="mt-2 flex flex-wrap items-center gap-3 text-[11px] text-slate-400">
                {#if model.downloads > 0}
                  <span>↓ {formatCount(model.downloads)}</span>
                {/if}
                {#if model.likes > 0}
                  <span>♥ {formatCount(model.likes)}</span>
                {/if}
                {#if model.verified_file_count > 0}
                  <span class="text-emerald-400">{model.verified_file_count} verified files</span>
                {/if}
              </div>
            </button>
          {/each}
        </div>
      {/if}
    </section>

    <section class="rounded-xl border border-slate-800 bg-slate-900/60 p-4 lg:col-span-7">
      <div class="mb-3 flex items-center justify-between gap-2">
        <h3 class="truncate text-sm font-semibold text-slate-200">
          {selectedModel ? `Files in ${selectedModel.id}` : 'Select a repository to inspect files'}
        </h3>
      </div>

      {#if loadingFiles}
        <p class="py-10 text-center text-xs text-slate-400">Fetching repository files...</p>
      {:else if filesError}
        <div class="rounded-lg border border-rose-500/40 bg-rose-950/40 px-3 py-2 text-xs text-rose-200">
          {filesError}
        </div>
      {:else if !selectedModel}
        <p class="py-10 text-center text-xs text-slate-500">
          Pick a model on the left to inspect available weights and VRAM fit.
        </p>
      {:else if files.length === 0}
        <p class="py-10 text-center text-xs text-slate-500">
          No matching files found for format filter "{formatFilter}".
        </p>
      {:else}
        <div class="max-h-[540px] space-y-2 overflow-y-auto pr-1">
          {#each files as file (`${file.repo_id}:${file.filename}`)}
            {@const isGguf = file.filename.toLowerCase().endsWith('.gguf')}
            {@const isDownloadingThis =
              downloadStatus === 'downloading' && activeFilename === file.filename}
            <div class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-slate-800 bg-slate-950/60 p-3">
              <div class="min-w-0 flex-1">
                <div class="flex flex-wrap items-center gap-2">
                  <span class="break-all text-sm font-medium text-slate-100">{file.filename}</span>
                  <span
                    class="rounded px-1.5 py-0.5 text-[10px] font-medium {isGguf
                      ? 'bg-emerald-500/20 text-emerald-300'
                      : 'bg-amber-500/20 text-amber-300'}"
                  >
                    {isGguf ? 'GGUF · Chat Ready' : 'Inspect Only'}
                  </span>
                  {#if file.fit_label}
                    <span class="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
                      {file.fit_label}
                    </span>
                  {/if}
                </div>
                <p class="mt-1 text-xs text-slate-400">{formatBytes(file.size_bytes)}</p>
              </div>

              <button
                type="button"
                disabled={downloadStatus === 'downloading'}
                onclick={() => startDownload(file)}
                class="shrink-0 rounded-lg bg-sky-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-500 disabled:opacity-50"
              >
                {isDownloadingThis ? 'Downloading...' : 'Download'}
              </button>
            </div>
          {/each}
        </div>
      {/if}
    </section>
  </div>
</div>