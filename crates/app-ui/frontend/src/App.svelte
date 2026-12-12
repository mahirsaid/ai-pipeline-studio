
<script lang="ts">
  import { onMount } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import Sidebar from './components/Sidebar.svelte'
  import PipelineCard from './components/PipelineCard.svelte'
  import FeedbackQueueCard from './components/FeedbackQueueCard.svelte'
  import DataGraphView from './components/DataGraphView.svelte'
  import DataCatalogModal from './components/DataCatalogModal.svelte'
  import ModelLoaderCard from './components/ModelLoaderCard.svelte'
  import ModelChatStudio from './components/ModelChatStudio.svelte'
  import ModelHubView from './components/ModelHubView.svelte'
  import ErrorModal from './components/ErrorModal.svelte'
  import SettingsRuntimesView from './components/SettingsRuntimesView.svelte'
  import IntelligenceRatingCard from './components/IntelligenceRatingCard.svelte'
  import {
    api,
    type ActiveRuntimeStatus,
    type DataCard,
    type DeepModelReport,
    type IngestionStrategy,
    type ResourceSnapshot,
    type TabId,
  } from './lib/tauri'

  let activeTab = $state<TabId>('workspace')
  let sidebarOpen = $state(true)
  let runtimeBanner = $state('Checking runtimes on boot...')
  let activeRuntime = $state<ActiveRuntimeStatus | null>(null)
  let resources = $state<ResourceSnapshot | null>(null)

  let feedbackRefreshSignal = $state(0)
  let catalogOpen = $state(false)
  let selectedCard = $state<DataCard | null>(null)
  let loadedModel = $state<DeepModelReport | null>(null)
  let inspectedModels = $state<DeepModelReport[]>([])
  let settingsChangedBanner = $state(false)

  function upsertInspectedModel(report: DeepModelReport) {
    const idx = inspectedModels.findIndex((m) => m.profile.path === report.profile.path)
    if (idx >= 0) {
      inspectedModels = inspectedModels.map((m, i) => (i === idx ? report : m))
    } else {
      inspectedModels = [report, ...inspectedModels]
    }
  }

  async function handleClearActiveModel() {
    try {
      await api.setActiveLoadedModel(null)
      loadedModel = null
      settingsChangedBanner = false
    } catch (e) {
      showErrorModal('Clear Active Model Error', e)
    }
  }

  async function handleSelectInspectedModel(report: DeepModelReport) {
    try {
      await api.setActiveLoadedModel(report.profile)
      loadedModel = report
      settingsChangedBanner = false
    } catch (e) {
      showErrorModal('Switch Model Error', e)
    }
  }

  async function handleRemoveInspectedModel(path: string) {
    inspectedModels = inspectedModels.filter((m) => m.profile.path !== path)
    if (loadedModel?.profile.path === path) {
      await handleClearActiveModel()
    }
  }
  let pendingGraphCardId = $state<string | null>(null)
  let pendingGraphStrategy = $state<IngestionStrategy | null>(null)
let errorModalOpen = $state(false)
  let errorTitle = $state('Error')
  let errorMessage = $state('')
  let errorDetails = $state<string | null>(null)

  function showErrorModal(title: string, err: unknown, details: string | null = null) {
    errorTitle = title
    errorMessage = err instanceof Error ? err.message : String(err ?? 'Unknown error')
    errorDetails = details ?? (err instanceof Error && err.stack ? err.stack : null)
    errorModalOpen = true
  }
  async function refreshResources() {
    try {
      resources = await api.getLiveResources()
    } catch {
      // ignore transient poll failures
    }
  }

  async function refreshRuntime() {
    try {
      activeRuntime = await api.getActiveRuntimeStatus()
    } catch (e) {
      runtimeBanner = `Runtime check error: ${String(e)}`
    }
  }

  async function handleCheckUpdates() {
    runtimeBanner = 'Checking runtime updates...'
    try {
      const updates = await api.checkRuntimeUpdates(true)
      runtimeBanner = `Found ${updates.length} runtime release feed(s).`
      await refreshRuntime()
    } catch (e) {
      runtimeBanner = `Update check failed: ${String(e)}`
    }
  }

  function openDatasetGraph(cardId: string | null) {
    pendingGraphCardId = cardId
    pendingGraphStrategy = null
    activeTab = 'graph'
  }

  function openModelGraph(strategy: IngestionStrategy) {
    pendingGraphStrategy = strategy
    pendingGraphCardId = null
    activeTab = 'graph'
  }

 onMount(() => {
    refreshResources()
   
    refreshRuntime()

    const onUnhandledRejection = (event: PromiseRejectionEvent) => {
      showErrorModal('Unexpected Error', event.reason)
    }
    window.addEventListener('unhandledrejection', onUnhandledRejection)

    const timer = setInterval(() => {
      refreshResources()
      refreshRuntime()
    }, 3000)

    return () => {
      clearInterval(timer)
      window.removeEventListener('unhandledrejection', onUnhandledRejection)
    }
  })
</script>

<div class="flex min-h-screen flex-col gap-3 p-4 text-slate-100">
  <header class="flex items-center justify-between">
    <div class="flex items-center gap-2">
      <button class="btn-secondary" onclick={() => (sidebarOpen = !sidebarOpen)}>
        {sidebarOpen ? '☰ Hide Panel' : '☰ Show Panel'}
      </button>
      <button class="btn-secondary" onclick={() => (catalogOpen = true)}>
        Data Catalog {selectedCard ? `(${selectedCard.name})` : ''}
      </button>
    </div>
    <span class="text-xs text-slate-400">AI Pipeline Studio</span>
  </header>

  <div class={`grid flex-1 gap-4 ${sidebarOpen ? 'grid-cols-[248px_1fr]' : 'grid-cols-1'}`}>
    {#if sidebarOpen}
      <Sidebar
        {activeTab}
        onSelectTab={(tab) => (activeTab = tab)}
        {runtimeBanner}
        {activeRuntime}
        {resources}
       onOpenPopout={() =>
          api.openCapabilityPopout().catch((e) => showErrorModal('Capability Monitor Error', e))}
        onCheckUpdates={handleCheckUpdates}
        onOpenLocation={() =>
          api.openAppDataFolder().catch((e) => showErrorModal('Open Folder Error', e))}
      />
    {/if}

    <main class="flex min-w-0 flex-col gap-4">
      {#if activeTab === 'workspace'}
        <PipelineCard
          cpuUsagePct={resources?.cpu_usage_pct ?? 0}
          onPipelineComplete={() => (feedbackRefreshSignal += 1)}
          onOpenDatasetGraph={openDatasetGraph}
          onCardSaved={(card) => (selectedCard = card)}
        />
        <FeedbackQueueCard refreshSignal={feedbackRefreshSignal} />
       <ModelLoaderCard
          {selectedCard}
          {loadedModel}
          {inspectedModels}
          {settingsChangedBanner}
          onModelLoaded={(report) => {
            loadedModel = report
            settingsChangedBanner = false
            upsertInspectedModel(report)
          }}
          onClearActiveModel={handleClearActiveModel}
          onSelectInspectedModel={handleSelectInspectedModel}
          onRemoveInspectedModel={handleRemoveInspectedModel}
          onOpenCatalog={() => (catalogOpen = true)}
          onClearCatalog={() => (selectedCard = null)}
          onOpenModelGraph={openModelGraph}
          onOpenChatTab={() => (activeTab = 'chat')}
        />
        <IntelligenceRatingCard />
      {:else if activeTab === 'chat'}
        <ModelChatStudio {loadedModel} onClearActiveModel={handleClearActiveModel} />
     {:else if activeTab === 'graph'}
        <DataGraphView
          pendingCardId={pendingGraphCardId}
          pendingStrategy={pendingGraphStrategy}
          onConsumePending={() => {
            pendingGraphCardId = null
            pendingGraphStrategy = null
          }}
        />
    {:else if activeTab === 'hub'}
      <ModelHubView
        onOpenWorkspace={() => (activeTab = 'workspace')}
        onError={(title: string, msg: string) => showErrorModal(title, msg)}
      />
     {:else if activeTab === 'settings'}
        <SettingsRuntimesView
          logicalCores={resources?.logical_cores ?? 24}
          {loadedModel}
          {activeRuntime}
          {settingsChangedBanner}
          onSettingsApplied={() => {
            refreshRuntime()
            if (loadedModel) settingsChangedBanner = true
          }}
      onReloadModelRequested={() => (activeTab = 'workspace')}
      />
      {/if}
    </main>
  </div>

  <DataCatalogModal
    open={catalogOpen}
    onClose={() => (catalogOpen = false)}
    onSelectCard={(card) => (selectedCard = card)}
    onOpenGraph={openDatasetGraph}
  />

  <ErrorModal
    open={errorModalOpen}
    title={errorTitle}
    message={errorMessage}
    details={errorDetails}
    onClose={() => (errorModalOpen = false)}
  />
</div>