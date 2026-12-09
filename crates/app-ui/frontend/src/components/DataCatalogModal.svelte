<script lang="ts">
  import { onMount } from 'svelte'
  import { api, type DataCard } from '../lib/tauri'

  interface Props {
    open: boolean
    onClose: () => void
    onSelectCard: (card: DataCard) => void
    onOpenGraph: (cardId: string) => void
  }

  let { open, onClose, onSelectCard, onOpenGraph }: Props = $props()

  let cards = $state<DataCard[]>([])
  let search = $state('')
  let err = $state('')

  const colorMap: Record<string, string> = {
    rs: 'bg-orange-400 text-slate-950',
    py: 'bg-blue-400 text-slate-950',
    js: 'bg-yellow-400 text-slate-950',
    ts: 'bg-yellow-300 text-slate-950',
    json: 'bg-emerald-400 text-slate-950',
    jsonl: 'bg-emerald-300 text-slate-950',
    csv: 'bg-green-400 text-slate-950',
    md: 'bg-violet-400 text-slate-950',
    txt: 'bg-violet-300 text-slate-950',
  }

  export async function refresh() {
    try {
      err = ''
      cards = await api.listDataCards()
    } catch (e) {
      err = String(e)
    }
  }

  let filtered = $derived.by(() => {
    const q = search.trim().toLowerCase()
    if (!q) return cards
    return cards.filter(
      (c) =>
        c.name.toLowerCase().includes(q) ||
        c.category.toLowerCase().includes(q) ||
        c.file_types.some((ft) => ft.ext.toLowerCase().includes(q)),
    )
  })

  onMount(() => {
    if (open) refresh()
  })

  $effect(() => {
    if (open) refresh()
  })
</script>

{#if open}
  <div class="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/70 p-4 backdrop-blur-md">
    <div class="glass-card flex max-h-[82vh] w-full max-w-3xl flex-col gap-3 border-sky-400/40 bg-slate-900/95">
      <div class="flex items-center justify-between gap-2">
        <h3 class="text-base font-semibold text-sky-300">Data Catalog — Saved Cleaned Datasets</h3>
        <button class="btn-secondary" onclick={onClose}>Close</button>
      </div>

      <div class="flex gap-2">
        <input
          bind:value={search}
          placeholder="Filter by card name, category, or file type (.rs, .py, .txt)..."
          class="input-glass flex-1"
        />
        <button class="btn-secondary" onclick={refresh}>Refresh</button>
      </div>

      {#if err}
        <div class="text-xs text-rose-400">{err}</div>
      {/if}

      <div class="space-y-2.5 overflow-y-auto pr-1">
        {#if filtered.length === 0}
          <div class="text-xs text-slate-400">No saved Data Cards match.</div>
        {:else}
          {#each filtered as card (card.id)}
            <div class="space-y-2 rounded-xl border border-white/12 bg-slate-950/60 p-3">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <strong class="text-sm text-slate-100">{card.name}</strong>
                  <span class="ml-2 rounded-full bg-sky-400/15 px-2 py-0.5 text-[11px] text-sky-300">
                    {card.category}
                  </span>
                </div>
                <span class="text-xs text-slate-400">
                  {card.approved_records} approved / {card.total_records} total ({(card.avg_readability * 100).toFixed(0)}% avg)
                </span>
              </div>

              <div class="flex flex-wrap gap-1.5">
                {#each card.file_types as ft}
                  <span class="inline-flex items-center gap-1.5 rounded-full border border-white/10 bg-white/5 px-2 py-0.5 text-[11px] text-slate-200">
                    <span class={`rounded px-1 font-bold text-[10px] ${colorMap[ft.ext] ?? 'bg-slate-400 text-slate-950'}`}>
                      {ft.badge}
                    </span>
                    {ft.count} ({ft.percentage.toFixed(0)}%)
                  </span>
                {/each}
              </div>

              <div class="flex flex-wrap gap-2 pt-1">
                <button
                  class="btn-primary py-1.5 text-xs"
                  onclick={() => {
                    onSelectCard(card)
                    onClose()
                  }}
                >
                  Select for Ingestion
                </button>
                <button
                  class="btn-secondary"
                  onclick={() => {
                    onOpenGraph(card.id)
                    onClose()
                  }}
                >
                  Dataset Graph
                </button>
                <button
                  class="btn-danger ml-auto"
                  onclick={async () => {
                    await api.deleteDataCard(card.id)
                    await refresh()
                  }}
                >
                  Delete
                </button>
              </div>
            </div>
          {/each}
        {/if}
      </div>
    </div>
  </div>
{/if}