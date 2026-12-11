<script lang="ts">
  import {
    api,
    type ChatMessage,
    type ModelInferenceSettings,
    type ModelSessionDescriptor,
    type RuntimeInferenceOutput,
  } from '../../lib/tauri';

  interface AttachedFile {
    name: string;
    size: number;
    content: string;
  }

  interface UiMessage {
    role: 'user' | 'assistant';
    content: string;
    attachments?: string[];
    meta?: string;
  }

  interface Props {
    descriptor: ModelSessionDescriptor;
    settings: ModelInferenceSettings | null;
    onSettingsSaved?: (updated: ModelInferenceSettings) => void;
  }

  let { descriptor, settings, onSettingsSaved }: Props = $props();

  let messages = $state<UiMessage[]>([]);
  let input = $state('');
  let attachments = $state<AttachedFile[]>([]);
  let sending = $state(false);
  let showSampler = $state(false);
  let savingSampler = $state(false);
  let chatError = $state<string | null>(null);
  let lastOutput = $state<RuntimeInferenceOutput | null>(null);
  let copiedIdx = $state<number | null>(null);

  let localSystemPrompt = $state('');
  let localTemp = $state(0.7);
  let localTopP = $state(0.9);
  let localTopK = $state(40);
  let localMinP = $state(0.05);
  let localRepeat = $state(1.1);
  let localMaxTokens = $state(512);

  $effect(() => {
    if (settings) {
      localSystemPrompt = settings.system_prompt;
      localTemp = settings.temperature;
      localTopP = settings.top_p;
      localTopK = settings.top_k;
      localMinP = settings.min_p;
      localRepeat = settings.repeat_penalty;
      localMaxTokens = settings.max_tokens;
    }
  });

  async function handleFileUpload(e: Event) {
    const target = e.currentTarget as HTMLInputElement;
    const fileList = target.files;
    if (!fileList || fileList.length === 0) return;

    for (const file of Array.from(fileList)) {
      if (file.size > 2 * 1024 * 1024) {
        chatError = `Skipped '${file.name}' (exceeds 2 MB text attachment limit).`;
        continue;
      }
      const text = await file.text();
      attachments = [...attachments, { name: file.name, size: file.size, content: text }];
    }
    target.value = '';
  }

  function removeAttachment(idx: number) {
    attachments = attachments.filter((_, i) => i !== idx);
  }

  async function saveSampling() {
    if (!settings) return;
    savingSampler = true;
    chatError = null;
    try {
      const updated = await api.saveInferenceSettings({
        ...settings,
        system_prompt: localSystemPrompt,
        temperature: Number(localTemp),
        top_p: Number(localTopP),
        top_k: Number(localTopK),
        min_p: Number(localMinP),
        repeat_penalty: Number(localRepeat),
        max_tokens: Number(localMaxTokens),
      });
      onSettingsSaved?.(updated);
    } catch (e) {
      chatError = e instanceof Error ? e.message : String(e);
    } finally {
      savingSampler = false;
    }
  }

  async function sendPrompt(overridePrompt?: string) {
    const rawText = (overridePrompt ?? input).trim();
    if ((!rawText && attachments.length === 0) || sending) return;

    const currentAttachments = overridePrompt ? [] : [...attachments];
    const attachedBlock = currentAttachments
      .map((f) => `\n\n[Attached file: ${f.name}]\n\`\`\`\n${f.content}\n\`\`\``)
      .join('');
    const fullUserContent = `${rawText}${attachedBlock}`.trim();

    const nextMessages: UiMessage[] = [
      ...messages,
      {
        role: 'user',
        content: rawText || '(Attached files)',
        attachments: currentAttachments.map((f) => f.name),
      },
    ];
    messages = nextMessages;
    if (!overridePrompt) {
      input = '';
      attachments = [];
    }

    await executeChat(
      nextMessages.map((m, idx) => ({
        role: m.role,
        content: idx === nextMessages.length - 1 ? fullUserContent : m.content,
      }))
    );
  }

  async function executeChat(history: ChatMessage[]) {
    sending = true;
    chatError = null;
    try {
      const payload: ChatMessage[] = localSystemPrompt.trim()
        ? [{ role: 'system', content: localSystemPrompt.trim() }, ...history]
        : history;
      const out = await api.runUnifiedChat(payload, Number(localMaxTokens) || undefined);
      lastOutput = out;
      messages = [
        ...messages,
        {
          role: 'assistant',
          content: out.output_text,
          meta: `${out.backend_used} · ${out.elapsed_ms} ms`,
        },
      ];
    } catch (e) {
      chatError = e instanceof Error ? e.message : String(e);
    } finally {
      sending = false;
    }
  }

  async function regenerateLast() {
    if (sending || messages.length === 0) return;
    let trimmed = [...messages];
    if (trimmed[trimmed.length - 1].role === 'assistant') {
      trimmed = trimmed.slice(0, -1);
    }
    if (trimmed.length === 0) return;
    messages = trimmed;
    await executeChat(trimmed.map((m) => ({ role: m.role, content: m.content })));
  }

  function editUserMessage(idx: number) {
    const target = messages[idx];
    if (!target || target.role !== 'user' || sending) return;
    input = target.content;
    messages = messages.slice(0, idx);
  }

  async function copyMessage(idx: number, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copiedIdx = idx;
      setTimeout(() => {
        if (copiedIdx === idx) copiedIdx = null;
      }, 1500);
    } catch {
      // clipboard unavailable
    }
  }

  function exportJson() {
    const blob = new Blob(
      [
        JSON.stringify(
          {
            model: descriptor.model_name,
            format: descriptor.format,
            engine: descriptor.engine_id,
            system_prompt: localSystemPrompt,
            messages,
          },
          null,
          2
        ),
      ],
      { type: 'application/json' }
    );
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `${descriptor.model_name.replace(/[^a-zA-Z0-9._-]/g, '_')}-chat.json`;
    a.click();
    URL.revokeObjectURL(url);
  }
</script>

<div class="flex min-h-0 flex-1 flex-col">
  <!-- Mirrored llama.cpp Toolbar -->
  <div class="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800 bg-slate-900/50 px-4 py-2">
    <div class="flex flex-wrap items-center gap-2 text-xs">
      <span class="rounded bg-slate-800 px-2 py-0.5 font-medium text-slate-200">
        Engine: {descriptor.engine_id}
      </span>
      <span
        class="rounded px-2 py-0.5 text-[11px] {descriptor.capabilities.ready_to_execute
          ? 'bg-emerald-500/20 text-emerald-300'
          : 'bg-amber-500/20 text-amber-300'}"
      >
        {descriptor.capabilities.ready_to_execute ? 'Execution Ready' : 'Companion / Runner Pending'}
      </span>
      {#if lastOutput}
        <span class="text-[11px] text-slate-400">
          {lastOutput.backend_used} · {lastOutput.elapsed_ms} ms
        </span>
      {/if}
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onclick={() => (showSampler = !showSampler)}
        class="btn-secondary text-xs"
      >
        {showSampler ? 'Hide Prompt & Sampling' : 'System Prompt & Sampling'}
      </button>
      <button
        type="button"
        disabled={messages.length === 0 || sending}
        onclick={regenerateLast}
        class="btn-secondary text-xs disabled:opacity-40"
      >
        Regenerate
      </button>
      <button
        type="button"
        disabled={messages.length === 0}
        onclick={exportJson}
        class="btn-secondary text-xs disabled:opacity-40"
      >
        Export JSON
      </button>
      <button
        type="button"
        disabled={messages.length === 0 || sending}
        onclick={() => (messages = [])}
        class="btn-secondary text-xs disabled:opacity-40"
      >
        Clear
      </button>
    </div>
  </div>

  <!-- Companion / Readiness Banner -->
  {#if descriptor.readiness_note}
    <div class="border-b border-amber-500/30 bg-amber-950/30 px-4 py-2 text-xs text-amber-200">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <span>{descriptor.readiness_note}</span>
        <div class="flex flex-wrap gap-1.5 text-[10px]">
          <span class="rounded px-1.5 py-0.5 {descriptor.companions.has_config_json ? 'bg-emerald-500/20 text-emerald-300' : 'bg-slate-800 text-slate-400'}">
            config.json {descriptor.companions.has_config_json ? '✓' : '—'}
          </span>
          <span class="rounded px-1.5 py-0.5 {descriptor.companions.has_tokenizer_json ? 'bg-emerald-500/20 text-emerald-300' : 'bg-slate-800 text-slate-400'}">
            tokenizer.json {descriptor.companions.has_tokenizer_json ? '✓' : '—'}
          </span>
          <span class="rounded px-1.5 py-0.5 {descriptor.companions.has_genai_config_json ? 'bg-emerald-500/20 text-emerald-300' : 'bg-slate-800 text-slate-400'}">
            genai_config.json {descriptor.companions.has_genai_config_json ? '✓' : '—'}
          </span>
        </div>
      </div>
    </div>
  {/if}

  <!-- Collapsible System Prompt & Sampling Drawer -->
  {#if showSampler}
    <div class="space-y-3 border-b border-slate-800 bg-slate-900/70 px-4 py-3">
      <label class="block text-xs text-slate-300">
        System Prompt
        <textarea
          rows="2"
          bind:value={localSystemPrompt}
          placeholder="Optional system instruction..."
          class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-100"
        ></textarea>
      </label>

      <div class="grid gap-3 sm:grid-cols-3 lg:grid-cols-7">
        <label class="text-xs text-slate-300">
          Temp
          <input type="number" step="0.05" min="0" max="2" bind:value={localTemp} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          Top-P
          <input type="number" step="0.05" min="0" max="1" bind:value={localTopP} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          Top-K
          <input type="number" step="1" min="0" bind:value={localTopK} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          Min-P
          <input type="number" step="0.01" min="0" max="1" bind:value={localMinP} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          Repeat Penalty
          <input type="number" step="0.05" min="0.5" max="2" bind:value={localRepeat} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <label class="text-xs text-slate-300">
          Max Tokens
          <input type="number" step="64" min="32" bind:value={localMaxTokens} class="mt-1 w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100" />
        </label>
        <div class="flex items-end">
          <button
            type="button"
            disabled={!settings || savingSampler}
            onclick={saveSampling}
            class="w-full rounded bg-sky-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-500 disabled:opacity-40"
          >
            {savingSampler ? 'Saving...' : 'Save Sampler'}
          </button>
        </div>
      </div>
    </div>
  {/if}

  <!-- Messages Thread -->
  <div class="flex-1 space-y-3 overflow-y-auto p-4">
    {#if messages.length === 0}
      <div class="flex h-full flex-col items-center justify-center gap-2 py-12 text-center text-xs text-slate-400">
        <p class="text-sm font-medium text-slate-200">{descriptor.model_name}</p>
        <p class="max-w-md">
          Mirrored chat prompt ready. Attach code/text files, tune sampling presets above, or send a prompt below.
        </p>
      </div>
    {/if}

    {#each messages as msg, i}
      <div class="flex {msg.role === 'user' ? 'justify-end' : 'justify-start'}">
        <div
          class="max-w-[85%] rounded-xl border px-3.5 py-2.5 text-sm {msg.role === 'user'
            ? 'border-sky-500/40 bg-sky-950/40 text-slate-100'
            : 'border-slate-800 bg-slate-900/80 text-slate-100'}"
        >
          <div class="mb-1 flex items-center justify-between gap-4 text-[10px] uppercase text-slate-400">
            <span>{msg.role}</span>
            <div class="flex items-center gap-2">
              {#if msg.meta}
                <span>{msg.meta}</span>
              {/if}
              {#if msg.role === 'user'}
                <button type="button" onclick={() => editUserMessage(i)} class="hover:text-sky-300">
                  Edit
                </button>
              {/if}
              <button type="button" onclick={() => copyMessage(i, msg.content)} class="hover:text-sky-300">
                {copiedIdx === i ? 'Copied' : 'Copy'}
              </button>
            </div>
          </div>
          {#if msg.attachments && msg.attachments.length > 0}
            <div class="mb-1.5 flex flex-wrap gap-1">
              {#each msg.attachments as fileName}
                <span class="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-sky-300">
                  📎 {fileName}
                </span>
              {/each}
            </div>
          {/if}
          <pre class="whitespace-pre-wrap break-words font-sans text-sm leading-relaxed">{msg.content}</pre>
        </div>
      </div>
    {/each}
  </div>

  {#if chatError}
    <div class="mx-4 mb-2 rounded-lg border border-rose-500/40 bg-rose-950/40 px-3 py-2 text-xs text-rose-200">
      {chatError}
    </div>
  {/if}

  <!-- Prompt Composer with File Upload -->
  <div class="border-t border-slate-800 bg-slate-900/60 p-3">
    {#if attachments.length > 0}
      <div class="mb-2 flex flex-wrap gap-1.5">
        {#each attachments as file, idx}
          <span class="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-800 px-2 py-0.5 text-xs text-slate-200">
            <span>📎 {file.name}</span>
            <button type="button" onclick={() => removeAttachment(idx)} class="text-slate-400 hover:text-rose-300">
              ×
            </button>
          </span>
        {/each}
      </div>
    {/if}

    <div class="flex items-end gap-2">
      <label class="btn-secondary cursor-pointer text-xs">
        📎 Attach File
        <input
          type="file"
          multiple
          accept=".txt,.md,.json,.csv,.py,.rs,.ts,.js,.yaml,.yml,.toml,.log"
          onchange={handleFileUpload}
          class="hidden"
        />
      </label>

      <textarea
        rows="2"
        bind:value={input}
        placeholder="Ask anything... (Ctrl+Enter to send)"
        onkeydown={(e) => {
          if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
            e.preventDefault();
            sendPrompt();
          }
        }}
        class="flex-1 resize-none rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-sky-500 focus:outline-none"
      ></textarea>

      <button
        type="button"
        disabled={sending || (!input.trim() && attachments.length === 0)}
        onclick={() => sendPrompt()}
        class="btn-primary h-[44px] px-5 disabled:opacity-40"
      >
        {sending ? 'Running...' : 'Send'}
      </button>
    </div>
  </div>
</div>