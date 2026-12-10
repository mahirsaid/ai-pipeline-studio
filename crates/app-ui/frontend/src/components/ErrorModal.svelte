<script lang="ts">
  interface Props {
    open: boolean
    title: string
    message: string
    details?: string | null
    onClose: () => void
  }

  let { open, title, message, details = null, onClose }: Props = $props()

  let copied = $state(false)

  async function copyError() {
    const text = details ? `${title}\n${message}\n\n${details}` : `${title}\n${message}`
    try {
      await navigator.clipboard.writeText(text)
      copied = true
      setTimeout(() => (copied = false), 2000)
    } catch {
      // Ignore clipboard failures
    }
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (open && e.key === 'Escape') onClose()
  }}
/>

{#if open}
  <div
    class="fixed inset-0 z-50 bg-black/70 backdrop-blur-sm flex items-center justify-center p-4"
    role="dialog"
    aria-modal="true"
    aria-labelledby="error-modal-title"
  >
    <div
      class="glass-card w-full max-w-lg max-h-[85vh] overflow-y-auto flex flex-col gap-4 border border-rose-400/35 bg-slate-950/95 shadow-2xl"
    >
      <div class="flex items-center justify-between gap-3 border-b border-white/10 pb-3">
        <div class="flex items-center gap-2.5 min-w-0">
          <span class="badge-err shrink-0">Error</span>
          <h3 id="error-modal-title" class="text-base font-semibold text-slate-100 truncate">
            {title}
          </h3>
        </div>
        <button type="button" class="btn-secondary text-xs" onclick={onClose}>
          Close
        </button>
      </div>

      <p class="text-sm text-rose-200/95 break-words whitespace-pre-wrap">{message}</p>

      {#if details}
        <pre
          class="max-h-48 overflow-auto rounded-lg border border-white/10 bg-black/40 p-3 text-[11px] font-mono text-slate-300 whitespace-pre-wrap break-all"
        >{details}</pre>
      {/if}

      <div class="flex items-center justify-end gap-2 pt-2 border-t border-white/10">
        <button type="button" class="btn-secondary text-xs" onclick={copyError}>
          {copied ? 'Copied' : 'Copy Details'}
        </button>
        <button type="button" class="btn-primary text-xs" onclick={onClose}>
          Dismiss
        </button>
      </div>
    </div>
  </div>
{/if}