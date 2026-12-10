
<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    type DeepModelReport,
    type LlamaServerSessionStatus,
    type ModelInferenceSettings,
  } from '../lib/tauri';

  interface Props {
    loadedModel: DeepModelReport | null;
  }

  let { loadedModel }: Props = $props();

  let session = $state<LlamaServerSessionStatus | null>(null);
  let settings = $state<ModelInferenceSettings | null>(null);
  let warming = $state(false);
  let savingSettings = $state(false);
  let manuallyStopped = $state(false);
  let showControls = $state(false);
  let statusError = $state<string | null>(null);
  let iframeKey = $state(0);

  let prevModelPath: string | null = null;

  const modelFormat = $derived(loadedModel?.profile.format ?? null);
  const isGguf = $derived(modelFormat === 'Gguf');
  const modelPath = $derived(loadedModel?.profile.path ?? null);

  onMount(async () => {
    try {
      settings = await api.getInferenceSettings();
    } catch {
      // non-fatal; user can still use llama-server defaults
    }
  });

  $effect(() => {
    const currentPath = modelPath;
    const gguf = isGguf;
    if (currentPath !== prevModelPath) {
      prevModelPath = currentPath;
      manuallyStopped = false;
      statusError = null;
      if (!currentPath || !gguf) {
        session = null;
        return;
      }
      void startOrReuseServer();
    }
  });

  async function startOrReuseServer() {
    if (!loadedModel || !isGguf) return;
    warming = true;
    manuallyStopped = false;
    statusError = null;
    try {
      session = await api.startLlamaServerSession();
      iframeKey += 1;
    } catch (e) {
      session = null;
      statusError = e instanceof Error ? e.message : String(e);
    } finally {
      warming = false;
    }
  }

  async function stopServer() {
    warming = true;
    manuallyStopped = true;
    statusError = null;
    try {
      await api.stopLlamaServerSession();
      session = null;
    } catch (e) {
      statusError = e instanceof Error ? e.message : String(e);
    } finally {
      warming = false;
    }
  }

  async function saveAndApplySettings() {
    if (!settings) return;
    savingSettings = true;
    statusError = null;
    try {
      const normalized: ModelInferenceSettings = {
        ...settings,
        prompt_batch_threads: settings.prompt_batch_threads
          ? Number(settings.prompt_batch_threads)
          : null,
      };
      settings = await api.saveInferenceSettings(normalized);
      if (isGguf && !manuallyStopped) {
        await api.stopLlamaServerSession().catch(() => {});
        await startOrReuseServer();
      }
    } catch (e) {
      statusError = e instanceof Error ? e.message : String(e);
    } finally {
      savingSettings = false;
    }
  }
</script>

<div class="flex h-[calc(100vh-110px)] min-h-[620px] flex-col gap-3">
  <!-- Compact Top Control Bar -->
  <section class="rounded-xl border border-slate-800 bg-slate-900/70 px-4 py-3">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-2">
          <h2 class="text-sm font-semibold text-slate-100">Model Chat Studio (llama.cpp WebUI)</h2>
          {#if loadedModel}
            <span class="rounded bg-slate-800 px-2 py-0.5 text-xs text-sky-300">
              {loadedModel.profile.model_name}
            </span>
            <span
              class="rounded px-1.5 py-0.5 text-[10px] font-medium uppercase {isGguf
                ? 'bg-emerald-500/20 text-emerald-300'
                : 'bg-amber-500/20 text-amber-300'}"
            >
              {loadedModel.profile.format}
            </span>
          {/if}
        </div>

        {#if session?.running}
          <p class="mt-1 truncate text-xs text-slate-400">
            {session.backend_used} · {session.gpu_layers} GPU layers · {session.threads_used} threads
            {#if session.selected_device}
              · {session.selected_device}
            {/if}
            {#if session.offload_summary}
              · {session.offload_summary}
            {/if}
          </p>
        {:else if loadedModel && isGguf}
          <p class="mt-1 text-xs text-slate-400">
            {warming ? 'Starting warm llama-server daemon...' : 'Server stopped (VRAM unloaded).'}
          </p>
        {/if}
      </div>

      <div class="flex flex-wrap items-center gap-2">
        {#if settings}
          <button
            type="button"
            onclick={() => (showControls = !showControls)}
            class="btn-secondary text-xs"
          >
            {showControls ? 'Hide Hardware Controls' : 'Hardware Controls'}
          </button>
        {/if}

        <button
          type="button"
          class="btn-good text-xs"
          disabled={warming || !loadedModel || !isGguf}
          onclick={startOrReuseServer}
        >
          {warming ? 'Starting...' : session?.running ? 'Restart Server' : 'Start Server'}
        </button>

        {#if session?.running}
          <button
            type="button"
            class="btn-secondary text-xs"
            disabled={warming}
            onclick={stopServer}
          >
            Unload VRAM
          </button>
          <button
            type="button"
            class="btn-secondary text-xs"
            onclick={() => (iframeKey += 1)}
          >
            Reload UI
          </button>
        {/if}
      </div>
    </div>

    {#if session?.diagnostic}
      <p class="mt-2 rounded border border-amber-500/30 bg-amber-950/30 px-2.5 py-1.5 text-xs text-amber-200">
        {session.diagnostic}
      </p>
    {/if}

    {#if statusError}
      <p class="mt-2 rounded border border-rose-500/40 bg-rose-950/40 px-2.5 py-1.5 text-xs text-rose-200">
        {statusError}
      </p>
    {/if}

    {#if showControls && settings}
      <div class="mt-3 grid gap-3 border-t border-slate-800 pt-3 sm:grid-cols-3 lg:grid-cols-6">
        <label class="text-xs text-slate-300">
          Context (-c)
          <input
            type="number"
            min="512"
            step="512"
            bind:value={settings.context_size}
            class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100"
          />
        </label>

        <label class="text-xs text-slate-300">
          GPU Layers (-ngl)
          <input
            type="number"
            min="-1"
            bind:value={settings.gpu_layers}
            class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100"
          />
        </label>

        <label class="text-xs text-slate-300">
          Batch Size
          <input
            type="number"
            min="64"
            step="64"
            bind:value={settings.batch_size}
            class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100"
          />
        </label>

        <label class="text-xs text-slate-300">
          KV Cache K
          <input
            type="text"
            bind:value={settings.cache_type_k}
            class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100"
          />
        </label>

        <label class="text-xs text-slate-300">
          KV Cache V
          <input
            type="text"
            bind:value={settings.cache_type_v}
            class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100"
          />
        </label>

        <div class="flex items-end justify-between gap-2">
          <label class="flex items-center gap-1.5 text-xs text-slate-300">
            <input type="checkbox" bind:checked={settings.memory_fit} />
            Memory Fit
          </label>
          <button
            type="button"
            disabled={savingSettings}
            onclick={saveAndApplySettings}
            class="rounded bg-sky-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-500 disabled:opacity-50"
          >
            {savingSettings ? 'Applying...' : 'Apply'}
          </button>
        </div>
      </div>
    {/if}
  </section>

  <!-- Main Embedded llama.cpp WebUI Area -->
  <section class="flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-slate-800 bg-slate-950/90">
    {#if !loadedModel}
      <div class="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center">
        <p class="text-sm font-medium text-slate-200">No model loaded yet</p>
        <p class="max-w-md text-xs text-slate-400">
          Go to the Workspace tab and inspect a <span class="text-emerald-300">.gguf</span> model in Model Loader.
          The full llama.cpp WebUI will launch and embed right here automatically.
        </p>
      </div>
    {:else if !isGguf}
      <div class="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
        <span class="rounded-full bg-amber-500/20 px-3 py-1 text-xs font-medium text-amber-300">
          {loadedModel.profile.format} Format — Inspect &amp; Ingest Only
        </span>
        <p class="max-w-lg text-sm text-slate-200">
          Interactive chat uses <code class="text-sky-300">llama-server</code>, which currently runs
          <code class="text-emerald-300">.gguf</code> models.
        </p>
        <p class="max-w-lg text-xs text-slate-400">
          Your loaded <code class="text-slate-300">{loadedModel.profile.model_name}</code> file is ready for
          metadata inspection, Target Graph visualization, and dataset ingestion, or you can download a
          <code class="text-emerald-300">.gguf</code> model from the Model Hub tab for chat.
        </p>
      </div>
    {:else if warming && !session?.running}
      <div class="flex flex-1 items-center justify-center p-8 text-xs text-slate-400">
        Loading {loadedModel.profile.model_name} into llama-server...
      </div>
    {:else if session?.running}
      {#key `${session.base_url}:${iframeKey}`}
        <iframe
          title="llama.cpp WebUI"
          src={session.base_url}
          class="h-full w-full flex-1 border-0 bg-slate-950"
          allow="clipboard-read; clipboard-write"
        ></iframe>
      {/key}
    {:else}
      <div class="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
        <p class="text-xs text-slate-400">
          llama-server is currently stopped. Click <strong class="text-slate-200">Start Server</strong> above to launch the embedded llama.cpp WebUI.
        </p>
      </div>
    {/if}
  </section>
</div>