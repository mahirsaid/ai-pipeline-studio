<script lang="ts">
  import { onMount } from 'svelte'
  import { api, type SystemCapability } from './lib/tauri'

  let cap = $state<SystemCapability | null>(null)
  let errorMsg = $state<string | null>(null)

  onMount(async () => {
    try {
      const res = await api.getSystemCapability()
      cap = res.capability
    } catch (e) {
      errorMsg = String(e)
    }
  })
</script>

<main class="min-h-screen p-3.5 text-slate-100">
  <aside class="glass-card space-y-2 text-sm" aria-label="Hardware Capability Report">
    <h3 class="text-base font-semibold text-sky-300">Machine Match &amp; Specs</h3>

    {#if errorMsg}
      <p class="text-rose-400">{errorMsg}</p>
    {:else if !cap}
      <p class="text-slate-400">Profiling hardware...</p>
    {:else}
      <div class="space-y-1.5 text-xs leading-relaxed text-slate-300">
        <div><strong class="text-slate-100">CPU:</strong> {cap.cpu_brand} ({cap.physical_cores} physical cores, {cap.arch})</div>
        <div><strong class="text-slate-100">RAM:</strong> {cap.available_ram_mb} MB free / {cap.total_ram_mb} MB total</div>
        <div><strong class="text-slate-100">Best VRAM:</strong> {cap.best_vram_mb} MB</div>
        <div><strong class="text-slate-100">Tier:</strong> {cap.tier} (up to ~{cap.recommended_max_params_billions}B params)</div>
        <div class="rounded-lg border border-sky-400/30 bg-sky-400/10 p-2 text-sky-200">{cap.advisory}</div>
        <div class="pt-1 font-semibold text-slate-200">Detected GPUs:</div>
        {#each cap.gpus as gpu}
          <div class="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1.5">
            {gpu.name} — {gpu.vram_mb} MB {gpu.is_software_adapter ? '(Software)' : ''}
          </div>
        {/each}
      </div>
    {/if}
  </aside>
</main>