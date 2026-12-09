<script lang="ts">
  import type { ActiveRuntimeStatus, ResourceSnapshot, TabId } from '../lib/tauri'

  interface Props {
    activeTab: TabId
    onSelectTab: (tab: TabId) => void
    runtimeBanner: string
    activeRuntime: ActiveRuntimeStatus | null
    resources: ResourceSnapshot | null
    onOpenPopout: () => void
    onCheckUpdates: () => void
    onOpenLocation: () => void
  }

  let {
    activeTab,
    onSelectTab,
    runtimeBanner,
    activeRuntime,
    resources,
    onOpenPopout,
    onCheckUpdates,
    onOpenLocation,
  }: Props = $props()

  const tabs: { id: TabId; label: string }[] = [
    { id: 'workspace', label: 'Workspace' },
    { id: 'chat', label: 'Model Chat Studio' },
    { id: 'graph', label: 'Data Graph (AST / Web)' },
    { id: 'hub', label: 'Model Hub (HF / Ollama / GH)' },
    { id: 'settings', label: 'Settings & Runtimes' },
  ]
</script>

<aside class="glass-card flex h-full flex-col gap-2" aria-label="Workspace Navigation">
  <h2 class="mb-1 text-lg font-bold tracking-tight text-slate-100">Pipeline Studio</h2>

  {#each tabs as tab}
    <button
      class={`btn-nav ${activeTab === tab.id ? 'btn-nav-active' : ''}`}
      onclick={() => onSelectTab(tab.id)}
    >
      {tab.label}
    </button>
  {/each}

  <hr class="my-2 border-white/10" />

  <button class="btn-nav" onclick={onOpenPopout}>Machine Capability Pop-Out</button>
  <button class="btn-nav" onclick={onCheckUpdates}>Check Runtime Updates</button>
  <button class="btn-nav" onclick={onOpenLocation}>Open Location</button>

  <div class="mt-2 text-xs text-slate-400">{runtimeBanner}</div>

  <div class="glass-pill leading-relaxed">
    <div class="font-semibold text-slate-200">
      Active: {activeRuntime?.active_backend ?? 'Auto'}
    </div>
    {#if activeRuntime?.note}
      <div class="mt-0.5 text-[11px] text-slate-400">{activeRuntime.note}</div>
    {/if}
  </div>

  <div class="glass-pill mt-auto leading-relaxed">
    {#if resources}
      <div>
        CPU: {resources.cpu_usage_pct.toFixed(0)}% | RAM: {resources.used_ram_mb} / {resources.total_ram_mb} MB
      </div>
      <div class="mt-0.5 text-[11px] text-sky-300/90">{resources.advisory}</div>
    {:else}
      CPU: --% | RAM: -- / -- MB
    {/if}
  </div>
</aside>