<script lang="ts">
  import { onMount } from 'svelte'
  import { api, type DataRecord } from '../lib/tauri'

  interface Props {
    refreshSignal: number
  }

  let { refreshSignal }: Props = $props()

  const pageSize = 15
  let offset = $state(0)
  let awaitingCount = $state(0)
  let approvedCount = $state(0)
  let rejectedCount = $state(0)
  let records = $state<DataRecord[]>([])
  let statusMsg = $state('')

  export async function refresh() {
    try {
      const res = await api.getFeedbackQueue(offset, pageSize)
      awaitingCount = res.awaiting_count
      approvedCount = res.approved_count
      rejectedCount = res.rejected_count
      records = res.records
      if (offset > 0 && records.length === 0 && awaitingCount > 0) {
        offset = Math.max(0, offset - pageSize)
        const retry = await api.getFeedbackQueue(offset, pageSize)
        records = retry.records
      }
    } catch (e) {
      statusMsg = `Queue error: ${String(e)}`
    }
  }

  async function decide(id: string, approved: boolean) {
    await api.decideFeedbackRecord(id, approved)
    await refresh()
  }

  async function bulkApprove() {
    const count = await api.bulkApproveFeedback(0.55)
    statusMsg = `Approved ${count} usable record(s).`
    offset = 0
    await refresh()
  }

  onMount(() => {
    refresh()
  })

  $effect(() => {
    refreshSignal
    refresh()
  })
</script>

<section class="glass-card space-y-3">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <h3 class="text-base font-semibold text-slate-100">1B. Feedback Review Queue</h3>
    <span class="text-xs text-slate-400">
      Awaiting: <strong class="text-slate-200">{awaitingCount}</strong> |
      Approved: <strong class="text-emerald-300">{approvedCount}</strong> |
      Rejected: <strong class="text-rose-300">{rejectedCount}</strong>
    </span>
  </div>

  <div class="flex flex-wrap items-center gap-2">
    <button class="btn-secondary" onclick={refresh}>Refresh Queue</button>
    <button class="btn-good" onclick={bulkApprove}>Approve All Usable (&ge;55%)</button>
    {#if statusMsg}
      <span class="text-xs text-emerald-300">{statusMsg}</span>
    {/if}
    <div class="ml-auto flex gap-1.5">
      <button
        class="btn-secondary"
        disabled={offset === 0}
        onclick={() => {
          offset = Math.max(0, offset - pageSize)
          refresh()
        }}
      >
        Prev
      </button>
      <button
        class="btn-secondary"
        disabled={offset + pageSize >= awaitingCount}
        onclick={() => {
          offset += pageSize
          refresh()
        }}
      >
        Next
      </button>
    </div>
  </div>

  <div class="max-h-56 space-y-2 overflow-y-auto">
    {#if records.length === 0}
      <div class="text-xs text-slate-400">No records awaiting review.</div>
    {:else}
      {#each records as rec (rec.id)}
        <div class="space-y-1.5 rounded-xl border border-white/10 bg-slate-950/45 p-3">
          <div class="flex flex-wrap items-center justify-between gap-2 text-xs">
            <span class="truncate font-mono text-sky-300">{rec.source_uri}</span>
            <span class="text-slate-400">
              Score: {(rec.usability.readability_score * 100).toFixed(0)}% | {rec.categories.join(', ') || 'general'}
            </span>
          </div>
          <p class="line-clamp-3 text-xs text-slate-200">
            {rec.cleaned_content ?? rec.raw_content}
          </p>
          <div class="flex gap-2">
            <button class="btn-good py-1" onclick={() => decide(rec.id, true)}>Approve</button>
            <button class="btn-danger py-1" onclick={() => decide(rec.id, false)}>Reject</button>
          </div>
        </div>
      {/each}
    {/if}
  </div>
</section>