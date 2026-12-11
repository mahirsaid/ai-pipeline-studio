<script lang="ts">
  import {
    api,
    type DeepModelReport,
    type ModelSessionDescriptor,
  } from '../../lib/tauri';

  interface Props {
    descriptor: ModelSessionDescriptor;
    loadedModel: DeepModelReport;
  }

  let { descriptor, loadedModel }: Props = $props();

  let inputPayload = $state('{\n  "prompt_or_tensor": "Hello ONNX"\n}');
  let statusMessage = $state<string | null>(null);
  let running = $state(false);

  async function handleJsonUpload(e: Event) {
    const target = e.currentTarget as HTMLInputElement;
    const file = target.files?.[0];
    if (!file) return;
    if (file.size > 2 * 1024 * 1024) {
      statusMessage = `File '${file.name}' exceeds 2 MB limit.`;
      target.value = '';
      return;
    }
    inputPayload = await file.text();
    target.value = '';
  }

  async function runOnnxTest() {
    running = true;
    statusMessage = null;
    try {
      const out = await api.runUnifiedChat(
        [{ role: 'user', content: inputPayload }],
        256
      );
      statusMessage = out.output_text;
    } catch (e) {
      statusMessage = e instanceof Error ? e.message : String(e);
    } finally {
      running = false;
    }
  }
</script>

<div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-5">
  <div class="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div>
        <h3 class="text-sm font-semibold text-slate-100">ONNX Runtime Prompt &amp; Tensor Window</h3>
        <p class="mt-0.5 text-xs text-slate-400">
          Routed to <code class="text-sky-300">{descriptor.engine_id}</code> (bypassing llama-server GGUF validation).
        </p>
      </div>
      <span class="rounded bg-amber-500/20 px-2 py-0.5 text-[11px] text-amber-300">
        {descriptor.companions.has_genai_config_json ? 'ONNX GenAI' : 'Standalone ONNX Graph'}
      </span>
    </div>

    {#if descriptor.readiness_note}
      <p class="mt-3 rounded-lg border border-amber-500/30 bg-amber-950/30 px-3 py-2 text-xs text-amber-200">
        {descriptor.readiness_note}
      </p>
    {/if}

    <div class="mt-3 grid gap-2 text-xs text-slate-300 sm:grid-cols-3">
      <div class="rounded border border-slate-800 bg-slate-950/60 p-2.5">
        <span class="text-slate-500">Architecture:</span> {loadedModel.profile.architecture}
      </div>
      <div class="rounded border border-slate-800 bg-slate-950/60 p-2.5">
        <span class="text-slate-500">genai_config.json:</span> {descriptor.companions.has_genai_config_json ? 'Present ✓' : 'Missing'}
      </div>
      <div class="rounded border border-slate-800 bg-slate-950/60 p-2.5">
        <span class="text-slate-500">tokenizer.json:</span> {descriptor.companions.has_tokenizer_json ? 'Present ✓' : 'Missing'}
      </div>
    </div>
  </div>

  <div class="flex flex-1 flex-col rounded-xl border border-slate-800 bg-slate-900/60 p-4">
    <div class="mb-2 flex items-center justify-between">
      <span class="text-xs font-medium text-slate-300">Structured Input / Prompt Payload</span>
      <label class="btn-secondary cursor-pointer text-xs">
        📎 Load JSON / Text
        <input type="file" accept=".json,.txt" onchange={handleJsonUpload} class="hidden" />
      </label>
    </div>

    <textarea
      rows="8"
      bind:value={inputPayload}
      class="flex-1 rounded-lg border border-slate-700 bg-slate-950 p-3 font-mono text-xs text-slate-100 focus:border-sky-500 focus:outline-none"
    ></textarea>

    <div class="mt-3 flex items-center justify-between gap-3">
      <span class="text-xs text-slate-400">
        Uses unified backend dispatch (`run_unified_chat`).
      </span>
      <button
        type="button"
        disabled={running}
        onclick={runOnnxTest}
        class="btn-primary text-xs disabled:opacity-50"
      >
        {running ? 'Running...' : 'Run ONNX Dispatch'}
      </button>
    </div>

    {#if statusMessage}
      <div class="mt-3 rounded-lg border border-slate-700 bg-slate-950 p-3 text-xs text-slate-200">
        {statusMessage}
      </div>
    {/if}
  </div>
</div>