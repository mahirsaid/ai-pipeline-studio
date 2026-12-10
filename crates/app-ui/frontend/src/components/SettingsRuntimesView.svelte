<script lang="ts">
  import { onMount } from 'svelte'
  import {
    api,
    type ActiveRuntimeStatus,
    type DeepModelReport,
    type ModelInferenceSettings,
    type RecommendedAsset,
    type UserResourceSettings,
  } from '../lib/tauri'

  interface Props {
    logicalCores: number
    loadedModel: DeepModelReport | null
    activeRuntime: ActiveRuntimeStatus | null
    settingsChangedBanner: boolean
    onSettingsApplied: () => void
    onReloadModelRequested: () => void
  }

  let {
    logicalCores,
    loadedModel,
    activeRuntime,
    settingsChangedBanner,
    onSettingsApplied,
    onReloadModelRequested,
  }: Props = $props()

  let res = $state<UserResourceSettings | null>(null)
  let autoCores = $state(true)
  let sliderThreads = $state(12)
  let gpuIndexText = $state('')
  let resMsg = $state('')

  let inf = $state<ModelInferenceSettings | null>(null)
  let batchThreadsText = $state('')
  let infMsg = $state('')

  let expectedSha256 = $state('')
  let runtimeStatusMsg = $state('')
  let recommended = $state<RecommendedAsset[]>([])
  let installed = $state<[string, string, string, string][]>([])
  let installingName = $state<string | null>(null)
  let refreshing = $state(false)

  function formatMb(bytes: number): string {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  }

  async function loadAllSettings() {
    try {
      const r = await api.getResourceSettings()
      res = r
      autoCores = r.max_cpu_threads === null
      sliderThreads = r.max_cpu_threads ?? Math.max(1, Math.floor(logicalCores / 2))
      gpuIndexText = r.gpu_device_index === null ? '' : String(r.gpu_device_index)
    } catch (e) {
      resMsg = `Load error: ${String(e)}`
    }

    try {
      const i = await api.getInferenceSettings()
      inf = i
      batchThreadsText = i.prompt_batch_threads === null ? '' : String(i.prompt_batch_threads)
    } catch (e) {
      infMsg = `Load error: ${String(e)}`
    }
  }

  async function saveResource() {
    if (!res) return
    resMsg = ''
    const parsedIdx = gpuIndexText.trim() === '' ? null : Number(gpuIndexText.trim())
    const next: UserResourceSettings = {
      ...res,
      max_cpu_threads: autoCores ? null : sliderThreads,
      gpu_device_index:
        parsedIdx !== null && !Number.isNaN(parsedIdx) ? Math.max(0, parsedIdx) : null,
    }
    try {
      res = await api.saveResourceSettings(next)
      resMsg = 'Resource settings saved.'
      onSettingsApplied()
    } catch (e) {
      resMsg = `Save failed: ${String(e)}`
    }
  }

  async function saveInference() {
    if (!inf) return
    infMsg = ''
    const parsedBt =
      batchThreadsText.trim() === '' ? null : Number(batchThreadsText.trim())
    const next: ModelInferenceSettings = {
      ...inf,
      prompt_batch_threads:
        parsedBt !== null && !Number.isNaN(parsedBt) ? Math.max(1, parsedBt) : null,
    }
    try {
      inf = await api.saveInferenceSettings(next)
      infMsg = 'Inference & KV cache settings saved.'
      onSettingsApplied()
    } catch (e) {
      infMsg = `Save failed: ${String(e)}`
    }
  }

  async function refreshRuntimes(force = false) {
    refreshing = true
    try {
      const data = await api.getRecommendedRuntimes(force)
      recommended = data.recommended_assets
      installed = data.installed
      if (data.fetch_error) {
        runtimeStatusMsg = `Refreshed installed runtimes from disk (release check skipped: ${data.fetch_error}).`
      } else if (recommended.length > 0) {
        runtimeStatusMsg = `Found ${recommended.length} compatible build(s) for ${data.capability.arch}.`
      } else {
        runtimeStatusMsg = 'Refreshed installed runtimes from disk.'
      }
      onSettingsApplied()
    } catch (e) {
      runtimeStatusMsg = `Refresh failed: ${String(e)}`
    } finally {
      refreshing = false
    }
  }

  async function installAsset(item: RecommendedAsset) {
    installingName = item.asset.name
    runtimeStatusMsg = `Downloading & verifying ${item.asset.name}...`
    try {
      const runtimeId = item.kind === 'OnnxRuntime' ? 'onnxruntime' : 'llamacpp'
      const sha = expectedSha256.trim() === '' ? null : expectedSha256.trim()
      runtimeStatusMsg = await api.installRuntimeAsset(
        runtimeId,
        item.version,
        item.asset,
        sha,
      )
      await refreshRuntimes(false)
    } catch (e) {
      runtimeStatusMsg = `Install failed: ${String(e)}`
    } finally {
      installingName = null
    }
  }

  onMount(() => {
    loadAllSettings()
    refreshRuntimes(false)
  })
</script>

<div class="flex flex-col gap-4">
  <section class="glass-card space-y-2.5 text-xs">
    <h3 class="text-base font-semibold text-slate-100">
      Compute Device, CPU Cores &amp; Memory Protection
    </h3>

    {#if settingsChangedBanner && loadedModel}
      <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-amber-400/45 bg-amber-400/12 px-3 py-2 text-amber-200">
        <span>Settings changed while a model is loaded — reload model in Workspace.</span>
        <button class="btn-primary py-1 text-xs" onclick={onReloadModelRequested}>
          Go to Workspace
        </button>
      </div>
    {/if}

    {#if res}
      <div class="divide-y divide-white/10">
        <div class="flex flex-wrap items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">Compute Backend (CPU / GPU Switch)</strong>
            <div class="text-slate-400">Auto prefers your installed GPU runtime when a &ge;1 GB GPU is detected.</div>
          </div>
          <select bind:value={res.compute_device} class="input-glass w-52">
            <option value="Auto">Auto (GPU if available)</option>
            <option value="Cpu">CPU Only</option>
            <option value="Gpu">GPU Preferred (CUDA / Vulkan)</option>
          </select>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">Preferred GPU Runtime</strong>
            <div class="text-slate-400">Choose CUDA (NVIDIA) or Vulkan (AMD Radeon &amp; NVIDIA).</div>
          </div>
          <select bind:value={res.gpu_backend} class="input-glass w-52">
            <option value="Auto">Auto (CUDA first, then Vulkan)</option>
            <option value="Cuda">NVIDIA CUDA</option>
            <option value="Vulkan">Vulkan (AMD / NVIDIA)</option>
          </select>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">GPU Adapter Index (Optional)</strong>
            <div class="text-slate-400">Leave blank for auto, or 0 / 1 on multi-GPU systems.</div>
          </div>
          <input bind:value={gpuIndexText} type="number" min="0" max="8" placeholder="Auto" class="input-glass w-28" />
        </div>

        <div class="flex items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">Auto Core Scaling</strong>
            <div class="text-slate-400">Uncheck to manually lock exact app/CPU worker threads.</div>
          </div>
          <input type="checkbox" bind:checked={autoCores} />
        </div>

        <div class="flex flex-wrap items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">
              Allocated CPU Threads: {autoCores ? 'Auto' : `${sliderThreads}/${logicalCores}`}
            </strong>
            <div class="text-slate-400">Pipeline workers &amp; CPU-mode generation threads.</div>
          </div>
          <input
            type="range"
            bind:value={sliderThreads}
            min="1"
            max={Math.max(1, logicalCores)}
            disabled={autoCores}
            class="w-48"
          />
        </div>

        <div class="flex items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">Allow Full CPU Override</strong>
            <div class="text-slate-400">Prevent auto-throttling from lowering your thread count.</div>
          </div>
          <input type="checkbox" bind:checked={res.allow_full_cpu_override} />
        </div>

        <div class="flex items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">Allow Adaptive Burst</strong>
            <div class="text-slate-400">In Auto mode, scale pipeline CPU threads up while keeping 2 OS cores free.</div>
          </div>
          <input type="checkbox" bind:checked={res.allow_burst} />
        </div>

        <div class="flex items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">RAM Guard Protection</strong>
            <div class="text-slate-400">Pause/throttle heavy allocations if free RAM drops below floor.</div>
          </div>
          <input type="checkbox" bind:checked={res.ram_guard_enabled} />
        </div>

        <div class="flex flex-wrap items-center justify-between gap-3 py-2.5">
          <div>
            <strong class="text-sm text-slate-100">Minimum Free RAM Reserve (MB)</strong>
            <div class="text-slate-400">OS headroom floor (512 – 32768 MB).</div>
          </div>
          <input type="number" bind:value={res.min_free_ram_mb} min="512" max="32768" step="256" class="input-glass w-32" />
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-3 pt-1">
        <button class="btn-primary" onclick={saveResource}>Apply Resource Settings</button>
        {#if resMsg}
          <span class="text-emerald-300">{resMsg}</span>
        {/if}
      </div>
    {/if}

    <div class="glass-pill mt-2 space-y-1">
      <div><strong>Active Backend:</strong> {activeRuntime?.active_backend ?? 'Checking...'}</div>
      {#if activeRuntime?.note}
        <div class="text-slate-400">{activeRuntime.note}</div>
      {/if}
      {#if activeRuntime?.detected_devices && activeRuntime.detected_devices.length > 0}
        <div class="text-sky-300">Devices: {activeRuntime.detected_devices.join(' | ')}</div>
      {/if}
      {#if activeRuntime?.runtime_diagnostic}
        <div class="text-amber-300">{activeRuntime.runtime_diagnostic}</div>
      {/if}
    </div>
  </section>

  <section class="glass-card space-y-3 text-xs">
    <h3 class="text-base font-semibold text-slate-100">Model Inference, Sampling &amp; KV Cache Settings</h3>

    {#if inf}
      <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <label class="flex flex-col gap-1 text-slate-300">
          Temperature (0.0 – 2.0)
          <input type="number" bind:value={inf.temperature} min="0" max="2" step="0.05" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          Top-P (0.0 – 1.0)
          <input type="number" bind:value={inf.top_p} min="0" max="1" step="0.05" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          Top-K (0 – 200)
          <input type="number" bind:value={inf.top_k} min="0" max="200" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          Min-P (0.0 – 1.0)
          <input type="number" bind:value={inf.min_p} min="0" max="1" step="0.01" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          Repeat Penalty (0.8 – 2.0)
          <input type="number" bind:value={inf.repeat_penalty} min="0.8" max="2" step="0.05" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          Max Output Tokens (-n)
          <input type="number" bind:value={inf.max_tokens} min="16" max="8192" step="32" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          Context Size (-c)
          <input type="number" bind:value={inf.context_size} min="512" max="131072" step="512" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          Batch Size (-b)
          <input type="number" bind:value={inf.batch_size} min="32" max="4096" step="32" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          GPU Layers (-ngl, 0–999)
          <input type="number" bind:value={inf.gpu_layers} min="0" max="999" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          Prompt Batch Threads (-tb)
          <input bind:value={batchThreadsText} type="number" min="1" max="64" placeholder="Auto" class="input-glass" />
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          KV Cache K (-ctk)
          <select bind:value={inf.cache_type_k} class="input-glass">
            <option value="f16">f16 (Default)</option>
            <option value="q8_0">q8_0 (~45% less VRAM)</option>
            <option value="q4_0">q4_0 (~70% less VRAM)</option>
          </select>
        </label>
        <label class="flex flex-col gap-1 text-slate-300">
          KV Cache V (-ctv)
          <select bind:value={inf.cache_type_v} class="input-glass">
            <option value="f16">f16 (Default)</option>
            <option value="q8_0">q8_0 (~45% less VRAM)</option>
            <option value="q4_0">q4_0 (~70% less VRAM)</option>
          </select>
        </label>
      </div>

      <div class="flex items-center justify-between gap-3 py-1">
        <div>
          <strong class="text-sm text-slate-100">Auto Memory Fit (--fit)</strong>
          <div class="text-slate-400">Uncheck to pass <code>--fit off</code> if llama.cpp fails memory fitting.</div>
        </div>
        <input type="checkbox" bind:checked={inf.memory_fit} />
      </div>

      <label class="flex flex-col gap-1 text-slate-300">
        System Prompt (Optional)
        <input bind:value={inf.system_prompt} placeholder="You are a helpful AI assistant..." class="input-glass" />
      </label>

      <div class="flex flex-wrap items-center gap-3 pt-1">
        <button class="btn-primary" onclick={saveInference}>Save Inference &amp; Cache Settings</button>
        {#if infMsg}
          <span class="text-emerald-300">{infMsg}</span>
        {/if}
      </div>
    {/if}
  </section>

  <section class="glass-card space-y-3 text-xs">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h3 class="text-base font-semibold text-slate-100">Runtime Manager &amp; SHA-256 Installer</h3>
      <button class="btn-secondary" disabled={refreshing} onclick={() => refreshRuntimes(true)}>
        {refreshing ? 'Refreshing...' : 'Refresh Available Releases'}
      </button>
    </div>

    <label class="flex flex-col gap-1 text-slate-400">
      Optional Expected SHA-256 Checksum
      <input bind:value={expectedSha256} placeholder="64-char hex SHA-256 (optional)..." class="input-glass font-mono" />
    </label>

    {#if runtimeStatusMsg}
      <div class="text-sky-300">{runtimeStatusMsg}</div>
    {/if}

    <div class="max-h-56 space-y-2 overflow-y-auto">
      {#each recommended as item}
        <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-white/10 bg-slate-950/50 p-2.5">
          <div class="min-w-0 flex-1">
            <div class="flex flex-wrap items-center gap-2">
              <strong class="text-slate-100">{item.asset.name}</strong>
              <span class="text-slate-400">{item.version} ({formatMb(item.asset.size_bytes)})</span>
              {#if item.recommended}
                <span class="rounded-full border border-emerald-400/45 bg-emerald-400/15 px-2 py-0.5 text-[10px] font-bold text-emerald-300">
                  Recommended
                </span>
              {/if}
            </div>
            <div class="text-slate-400">{item.match_reason}</div>
          </div>
          <button
            class="btn-primary py-1.5 text-xs"
            disabled={installingName !== null}
            onclick={() => installAsset(item)}
          >
            {installingName === item.asset.name ? 'Installing...' : 'Install'}
          </button>
        </div>
      {/each}
    </div>

    <hr class="border-white/10" />
    <h4 class="text-sm font-semibold text-slate-100">Installed Runtimes (Verified on Disk)</h4>
    <div class="max-h-48 space-y-1.5 overflow-y-auto">
      {#if installed.length === 0}
        <div class="text-slate-400">No external runtimes installed on disk.</div>
      {:else}
        {#each installed as [id, ver, sha, path]}
          <div class="rounded-xl border border-white/10 bg-slate-950/50 p-2.5">
            <div class="flex flex-wrap justify-between gap-2">
              <strong class="text-sky-300">{id}</strong>
              <span class="text-slate-400">{ver}</span>
            </div>
            <div class="truncate font-mono text-[11px] text-slate-300">{path}</div>
          <div class="truncate font-mono text-[10px] text-slate-500">SHA-256: {sha}</div>
          </div>
        {/each}
      {/if}
    </div>
  </section>
</div>