<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import {
    api,
    type ChatMessage,
    type DeepModelReport,
    type LlamaServerSessionStatus,
    type ModelInferenceSettings,
  } from '../lib/tauri'

  interface UiChatEntry {
    role: 'user' | 'assistant' | 'error'
    content: string
    meta?: string
    diagnostic?: string
  }

  interface Props {
    loadedModel: DeepModelReport | null
  }

  let { loadedModel }: Props = $props()

  let session = $state<LlamaServerSessionStatus | null>(null)
  let warming = $state(false)
  let sending = $state(false)
  let showControls = $state(true)
  let promptInput = $state('')
  let entries = $state<UiChatEntry[]>([])
  let streamingReply = $state('')
  let inf = $state<ModelInferenceSettings | null>(null)
  let controlsMsg = $state('')

  let threadEl = $state<HTMLDivElement | null>(null)
  let textareaEl = $state<HTMLTextAreaElement | null>(null)

  async function scrollToBottom() {
    await tick()
    if (threadEl) {
      threadEl.scrollTop = threadEl.scrollHeight
    }
  }

  function autoResizeComposer() {
    if (!textareaEl) return
    textareaEl.style.height = 'auto'
    textareaEl.style.height = `${Math.min(240, Math.max(84, textareaEl.scrollHeight))}px`
  }

  async function warmGpuServer() {
    warming = true
    controlsMsg = ''
    try {
      session = await api.startLlamaServerSession()
    } catch (e) {
      entries = [
        ...entries,
        { role: 'error', content: `Failed to start llama-server: ${String(e)}` },
      ]
      await scrollToBottom()
    } finally {
      warming = false
    }
  }

  async function stopGpuServer() {
    await api.stopLlamaServerSession()
    session = null
  }

  async function openWebUi() {
    warming = true
    try {
      session = await api.openLlamaServerWebui()
    } catch (e) {
      entries = [
        ...entries,
        { role: 'error', content: `WebUI error: ${String(e)}` },
      ]
    } finally {
      warming = false
    }
  }

  async function saveInlineControls() {
    if (!inf) return
    try {
      inf = await api.saveInferenceSettings(inf)
      controlsMsg = 'Saved inference controls (GPU/context changes apply on next warm load).'
    } catch (e) {
      controlsMsg = `Save error: ${String(e)}`
    }
  }

  async function sendMessage() {
    const text = promptInput.trim()
    if (!text || sending) return

    promptInput = ''
    if (textareaEl) textareaEl.style.height = '84px'

    const nextEntries: UiChatEntry[] = [...entries, { role: 'user', content: text }]
    entries = nextEntries
    sending = true
    streamingReply = ''
    await scrollToBottom()

    const payloadMessages: ChatMessage[] = nextEntries
      .filter((m) => m.role === 'user' || m.role === 'assistant')
      .map((m) => ({
        role: m.role as 'user' | 'assistant',
        content: m.content,
      }))

    try {
      const res = await api.runModelChat(payloadMessages, inf?.max_tokens)
      const finalText = res.output_text || streamingReply
      entries = [
        ...entries,
        {
          role: 'assistant',
          content: finalText,
          meta: `${res.backend_used} | ${res.elapsed_ms} ms | ${res.threads_used} CPU helper threads`,
          diagnostic: res.diagnostic ?? undefined,
        },
      ]
      streamingReply = ''
      if (!session) {
        try {
          session = await api.startLlamaServerSession()
        } catch {
          // ignore status refresh failure
        }
      }
    } catch (e) {
      entries = [...entries, { role: 'error', content: String(e) }]
      streamingReply = ''
    } finally {
      sending = false
      await scrollToBottom()
    }
  }

  function onComposerKeydown(ev: KeyboardEvent) {
    if (ev.key === 'Enter' && !ev.shiftKey) {
      ev.preventDefault()
      sendMessage()
    }
  }

  onMount(() => {
    api.getInferenceSettings().then((s) => (inf = s)).catch(() => {})
    const unlisten = listen<string>('model-chat-token', (ev) => {
      if (!sending) return
      streamingReply += ev.payload
      scrollToBottom()
    })
    return () => {
      unlisten.then((fn) => fn())
    }
  })
</script>

<section class="flex h-[calc(100vh-88px)] min-h-[540px] flex-col gap-3">
  <div class="glass-card flex flex-wrap items-center justify-between gap-2 py-3">
    <div>
      <h3 class="text-base font-semibold text-slate-100">
        Model Chat Studio
        {#if loadedModel}
          <span class="ml-2 text-xs font-normal text-sky-300">({loadedModel.profile.model_name})</span>
        {/if}
      </h3>
      <div class="mt-0.5 text-xs text-slate-400">
        {#if session?.running}
          <span class="text-emerald-300">● Warm on {session.backend_used}</span>
          — port {session.port} {session.offload_summary ? `(${session.offload_summary})` : ''}
        {:else}
          Idle — daemon auto-warms on first message or click "Warm Up on GPU"
        {/if}
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <button class="btn-good" disabled={warming || !loadedModel} onclick={warmGpuServer}>
        {warming ? 'Starting...' : 'Warm Up on GPU'}
      </button>
      <button class="btn-danger" disabled={!session?.running} onclick={stopGpuServer}>
        Unload VRAM
      </button>
      <button class="btn-secondary" disabled={warming || !loadedModel} onclick={openWebUi}>
        Open llama.cpp WebUI
      </button>
      <button
        class="btn-secondary"
        onclick={() => {
          entries = []
          streamingReply = ''
        }}
      >
        Clear Chat
      </button>
      <button class="btn-secondary" onclick={() => (showControls = !showControls)}>
        {showControls ? 'Hide Controls' : 'Show Controls'}
      </button>
    </div>
  </div>

  <div class={`grid min-h-0 flex-1 gap-3 ${showControls ? 'grid-cols-1 lg:grid-cols-[1fr_290px]' : 'grid-cols-1'}`}>
    <div class="glass-card flex min-h-0 flex-col gap-3">
      <div
        bind:this={threadEl}
        class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto rounded-xl border border-white/10 bg-slate-950/55 p-3.5"
      >
        {#if entries.length === 0 && !sending}
          <div class="m-auto max-w-md text-center text-xs leading-relaxed text-slate-400">
            Load a <code>.gguf</code> model in Workspace, then chat here.
            <br />
            The model stays hot on your GPU between messages for fast multi-turn responses.
          </div>
        {:else}
          {#each entries as msg}
            <div
              class={`flex max-w-[90%] flex-col gap-1 ${
                msg.role === 'user' ? 'self-end' : 'self-start'
              }`}
            >
              <div
                class={`whitespace-pre-wrap break-words rounded-2xl border px-3.5 py-2.5 text-sm leading-relaxed ${
                  msg.role === 'user'
                    ? 'border-sky-400/40 bg-sky-400/18 text-slate-100'
                    : msg.role === 'error'
                      ? 'border-rose-400/45 bg-rose-400/15 text-rose-200'
                      : 'border-white/12 bg-white/6 text-slate-100'
                }`}
              >
                {msg.content}
              </div>
              {#if msg.meta}
                <div class="px-1 text-[11px] text-slate-400">{msg.meta}</div>
              {/if}
              {#if msg.diagnostic}
                <div class="px-1 text-[11px] text-amber-300">{msg.diagnostic}</div>
              {/if}
            </div>
          {/each}

          {#if sending}
            <div class="flex max-w-[90%] flex-col gap-1 self-start">
              <div class="whitespace-pre-wrap break-words rounded-2xl border border-sky-400/30 bg-white/6 px-3.5 py-2.5 text-sm leading-relaxed text-slate-100">
                {streamingReply || 'Thinking...'}
              </div>
            </div>
          {/if}
        {/if}
      </div>

      <div class="flex items-end gap-2">
        <textarea
          bind:this={textareaEl}
          bind:value={promptInput}
          oninput={autoResizeComposer}
          onkeydown={onComposerKeydown}
          placeholder="Ask your loaded GGUF model... (Enter to send, Shift+Enter for newline)"
          class="input-glass min-h-[84px] max-h-[240px] flex-1 resize-y font-sans text-sm leading-relaxed"
        ></textarea>
        <button
          class="btn-primary h-[44px] px-5"
          disabled={sending || !loadedModel}
          onclick={sendMessage}
        >
          {sending ? 'Streaming...' : 'Send'}
        </button>
      </div>
    </div>

    {#if showControls}
      <aside class="glass-card flex flex-col gap-2.5 overflow-y-auto text-xs">
        <h4 class="text-sm font-semibold text-sky-300">Adaptive Model Controls</h4>
        {#if inf}
          <label class="flex flex-col gap-1 text-slate-300">
            Temperature ({inf.temperature.toFixed(2)})
            <input type="range" bind:value={inf.temperature} min="0" max="2" step="0.05" />
          </label>
          <label class="flex flex-col gap-1 text-slate-300">
            Max Tokens (-n)
            <input type="number" bind:value={inf.max_tokens} min="16" max="8192" step="32" class="input-glass" />
          </label>
          <label class="flex flex-col gap-1 text-slate-300">
            Context Size (-c)
            <input type="number" bind:value={inf.context_size} min="512" max="131072" step="512" class="input-glass" />
          </label>
          <label class="flex flex-col gap-1 text-slate-300">
            GPU Layers (-ngl)
            <input type="number" bind:value={inf.gpu_layers} min="0" max="999" class="input-glass" />
          </label>
          <label class="flex flex-col gap-1 text-slate-300">
            System Prompt
            <textarea bind:value={inf.system_prompt} rows="4" class="input-glass resize-y font-sans" placeholder="Optional system instruction..."></textarea>
          </label>
          <button class="btn-primary mt-1 py-2 text-xs" onclick={saveInlineControls}>
            Apply Controls
          </button>
          {#if controlsMsg}
            <div class="text-[11px] text-emerald-300">{controlsMsg}</div>
          {/if}
        {:else}
          <div class="text-slate-400">Loading inference settings...</div>
        {/if}
      </aside>
    {/if}
  </div>
</section>