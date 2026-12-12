<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    type ChatWindowStyle,
    type DeepModelReport,
    type ModelInferenceSettings,
    type ModelSessionDescriptor,
  } from '../lib/tauri';
  import LlamaWebUiWindow from './chat/LlamaWebUiWindow.svelte';
  import MirroredChatWindow from './chat/MirroredChatWindow.svelte';
  import OnnxTensorWindow from './chat/OnnxTensorWindow.svelte';

  interface Props {
    loadedModel: DeepModelReport | null;
    onClearActiveModel?: () => void | Promise<void>;
  }

  let { loadedModel, onClearActiveModel }: Props = $props();

  let descriptor = $state<ModelSessionDescriptor | null>(null);
  let selectedWindow = $state<ChatWindowStyle | null>(null);
  let settings = $state<ModelInferenceSettings | null>(null);
  let warming = $state(false);
  let savingSettings = $state(false);
  let manuallyStopped = $state(false);
  let showControls = $state(false);
  let statusError = $state<string | null>(null);
  let iframeKey = $state(0);

  let prevModelPath: string | null = null;

  const modelPath = $derived(loadedModel?.profile.path ?? null);
  const activeWindow = $derived(
    selectedWindow ?? descriptor?.default_window ?? 'mirrored_chat'
  );

  onMount(async () => {
    try {
      settings = await api.getInferenceSettings();
    } catch {
      // non-fatal
    }
  });

  $effect(() => {
    const currentPath = modelPath;
    if (currentPath !== prevModelPath) {
      prevModelPath = currentPath;
      manuallyStopped = false;
      statusError = null;
      selectedWindow = null;
      if (!currentPath) {
        descriptor = null;
        return;
      }
      void startOrReuseSession();
    }
  });

  async function startOrReuseSession() {
    if (!loadedModel) return;
    warming = true;
    manuallyStopped = false;
    statusError = null;
    try {
      const next = await api.startModelSession();
      descriptor = next;
      if (!selectedWindow || !next.compatible_windows.includes(selectedWindow)) {
        selectedWindow = next.default_window;
      }
      iframeKey += 1;
    } catch (e) {
      statusError = e instanceof Error ? e.message : String(e);
      descriptor = await api.getModelSessionDescriptor().catch(() => null);
    } finally {
      warming = false;
    }
  }

  async function stopSession() {
    warming = true;
    manuallyStopped = true;
    statusError = null;
    try {
      await api.stopModelSession();
      descriptor = await api.getModelSessionDescriptor().catch(() => null);
    } catch (e) {
      statusError = e instanceof Error ? e.message : String(e);
    } finally {
      warming = false;
    }
  }

  async function saveAndApplyHardware() {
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
      if (descriptor?.format === 'Gguf' && !manuallyStopped) {
        await api.stopModelSession().catch(() => {});
        await startOrReuseSession();
      }
    } catch (e) {
      statusError = e instanceof Error ? e.message : String(e);
    } finally {
      savingSettings = false;
    }
  }

  function windowLabel(style: ChatWindowStyle): string {
    if (style === 'llama_web_ui') return 'llama.cpp WebUI';
    if (style === 'mirrored_chat') return 'Mirrored Chat';
    return 'ONNX Tensor';
  }
</script>

<div class="flex h-[calc(100vh-110px)] min-h-[620px] flex-col gap-3">
  <!-- Top Session & Window-Style Bar -->
  <section class="rounded-xl border border-slate-800 bg-slate-900/70 px-4 py-3">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-2">
          <h2 class="text-sm font-semibold text-slate-100">Model Chat Studio</h2>
          {#if loadedModel}
            <span class="rounded bg-slate-800 px-2 py-0.5 text-xs text-sky-300">
              {loadedModel.profile.model_name}
            </span>
            <span class="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] font-medium uppercase text-slate-300">
              {loadedModel.profile.format}
            </span>
          {/if}
          {#if descriptor}
            <span class="rounded bg-slate-800/80 px-1.5 py-0.5 text-[10px] text-slate-400">
              {descriptor.engine_id}
            </span>
          {/if}
        </div>

        {#if descriptor?.session_meta?.running}
          <p class="mt-1 truncate text-xs text-slate-400">
            {descriptor.session_meta.backend_used} · {descriptor.session_meta.gpu_layers} GPU layers ·
            {descriptor.session_meta.threads_used} threads
            {#if descriptor.session_meta.selected_device}
              · {descriptor.session_meta.selected_device}
            {/if}
            {#if descriptor.session_meta.offload_summary}
              · {descriptor.session_meta.offload_summary}
            {/if}
          </p>
        {/if}
      </div>

      <div class="flex flex-wrap items-center gap-2">
        {#if descriptor && descriptor.compatible_windows.length > 1}
          <div class="flex items-center rounded-lg border border-slate-700 bg-slate-950/70 p-0.5 text-xs">
            {#each descriptor.compatible_windows as style}
              <button
                type="button"
                onclick={() => (selectedWindow = style)}
                class="rounded-md px-2.5 py-1 transition {activeWindow === style
                  ? 'bg-sky-600 text-white'
                  : 'text-slate-300 hover:text-white'}"
              >
                {windowLabel(style)}
              </button>
            {/each}
          </div>
        {/if}

        {#if settings && descriptor?.format === 'Gguf'}
          <button
            type="button"
            onclick={() => (showControls = !showControls)}
            class="btn-secondary text-xs"
          >
            {showControls ? 'Hide Hardware' : 'Hardware Controls'}
          </button>
        {/if}

      {#if loadedModel}
          <button
            type="button"
            class="btn-good text-xs"
            disabled={warming}
            onclick={startOrReuseSession}
          >
            {warming ? 'Starting...' : descriptor?.running ? 'Restart Server' : 'Start / Refresh'}
          </button>
          {#if onClearActiveModel}
            <button
              type="button"
              class="btn-secondary text-xs"
              disabled={warming}
              onclick={() => onClearActiveModel?.()}
            >
              Use New Model
            </button>
          {/if}
        {/if}
        {#if descriptor?.running}
          <button
            type="button"
            class="btn-secondary text-xs"
            disabled={warming}
            onclick={stopSession}
          >
            Unload VRAM
          </button>
          {#if activeWindow === 'llama_web_ui'}
            <button
              type="button"
              class="btn-secondary text-xs"
              onclick={() => (iframeKey += 1)}
            >
              Reload UI
            </button>
          {/if}
        {/if}
      </div>
    </div>

    {#if descriptor?.session_meta?.diagnostic}
      <p class="mt-2 rounded border border-amber-500/30 bg-amber-950/30 px-2.5 py-1.5 text-xs text-amber-200">
        {descriptor.session_meta.diagnostic}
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
          <input type="number" min="512" step="512" bind:value={settings.context_size} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          GPU Layers (-ngl)
          <input type="number" min="-1" bind:value={settings.gpu_layers} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          Batch Size
          <input type="number" min="64" step="64" bind:value={settings.batch_size} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          KV Cache K
          <input type="text" bind:value={settings.cache_type_k} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          KV Cache V
          <input type="text" bind:value={settings.cache_type_v} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <div class="flex items-end justify-between gap-2">
          <label class="flex items-center gap-1.5 text-xs text-slate-300">
            <input type="checkbox" bind:checked={settings.memory_fit} />
            Memory Fit
          </label>
          <button
            type="button"
            disabled={savingSettings}
            onclick={saveAndApplyHardware}
            class="rounded bg-sky-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-500 disabled:opacity-50"
          >
            {savingSettings ? 'Applying...' : 'Apply'}
          </button>
        </div>
      </div>
    {/if}
  </section>

  <!-- Pluggable Window Dispatcher -->
  <section class="flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-slate-800 bg-slate-950/90">
    {#if !loadedModel}
      <div class="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center">
        <p class="text-sm font-medium text-slate-200">No model loaded yet</p>
        <p class="max-w-md text-xs text-slate-400">
          Load a <code class="text-emerald-300">.gguf</code>, <code class="text-amber-300">.safetensors</code>, or
          <code class="text-sky-300">.onnx</code> model in Workspace—Chat Studio will automatically dispatch the matching engine and window.
        </p>
      </div>
    {:else if !descriptor}
      <div class="flex flex-1 items-center justify-center p-8 text-xs text-slate-400">
        {warming ? `Preparing ${loadedModel.profile.model_name} session...` : 'Click Start / Refresh above to initialize session.'}
      </div>
    {:else if activeWindow === 'llama_web_ui'}
      <LlamaWebUiWindow {descriptor} {warming} {iframeKey} />
    {:else if activeWindow === 'onnx_tensor'}
      <OnnxTensorWindow {descriptor} {loadedModel} />
    {:else}
      <MirroredChatWindow
        {descriptor}
        {settings}
        onSettingsSaved={(updated) => (settings = updated)}
      />
    {/if}
  </section>
</div>