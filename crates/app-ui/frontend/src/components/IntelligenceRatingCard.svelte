<script lang="ts">
  import { api, type HealthReport, type ModelEvaluation } from '../lib/tauri'

  let beforeLp = $state('-2.1, -1.9, -2.4, -2.0')
  let afterLp = $state('-1.7, -1.5, -1.9, -1.6')
  let baseP = $state('0.25, 0.25, 0.25, 0.25')
  let postP = $state('0.27, 0.24, 0.26, 0.23')

  let health = $state<HealthReport | null>(null)
  let evalResult = $state<ModelEvaluation | null>(null)
  let statusErr = $state('')

  function parseList(raw: string, label: string): number[] {
    const nums = raw
      .split(',')
      .map((s) => Number(s.trim()))
      .filter((n) => !Number.isNaN(n))
    if (nums.length === 0) throw new Error(`${label} needs comma-separated numbers.`)
    return nums
  }

  async function checkHealth() {
    statusErr = ''
    try {
      health = await api.checkLoadedModelHealth()
    } catch (e) {
      statusErr = String(e)
    }
  }

  async function runEval() {
    statusErr = ''
    try {
      evalResult = await api.runModelEvaluation(
        parseList(beforeLp, 'Before Logprobs'),
        parseList(afterLp, 'After Logprobs'),
        parseList(baseP, 'Baseline Distribution P'),
        parseList(postP, 'Post Distribution Q'),
      )
    } catch (e) {
      statusErr = String(e)
    }
  }
</script>

<section class="glass-card space-y-3">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h3 class="text-base font-semibold text-slate-100">3. Intelligence Rating (-10 to +10)</h3>
      <div class="mt-0.5 text-xs text-slate-400">
        {#if health}
          Integrity:
          <strong class={health.integrity_ok ? 'text-emerald-300' : 'text-rose-300'}>
            {health.integrity_ok ? 'OK' : 'Issues Found'}
          </strong>
          — {health.note}
        {:else}
          Integrity: Not checked yet
        {/if}
      </div>
    </div>

    <div class="text-3xl font-bold tracking-tight text-sky-300">
      {evalResult ? evalResult.intelligence_delta_score.toFixed(2) : '0.00'}
    </div>
  </div>

  {#if evalResult}
    <div class="text-xs text-sky-300">
      PPL: {evalResult.perplexity_before.toFixed(2)} → {evalResult.perplexity_after.toFixed(2)} |
      KL: {evalResult.kl_divergence.toFixed(4)} | NaN tensors: {evalResult.nan_tensor_count}
    </div>
    <p class="text-xs text-slate-300">{evalResult.summary}</p>
  {:else}
    <p class="text-xs text-slate-400">
      Baseline 0.00 — load a model to verify integrity or compute post-ingestion intelligence delta.
    </p>
  {/if}

  {#if statusErr}
    <div class="text-xs text-rose-400">{statusErr}</div>
  {/if}

  <div class="flex flex-wrap gap-2">
    <button class="btn-secondary" onclick={checkHealth}>Check Model Health</button>
    <button class="btn-primary" onclick={runEval}>Evaluate Intelligence (-10..+10)</button>
  </div>

  <details class="text-xs text-slate-400">
    <summary class="cursor-pointer font-medium text-slate-300">Validation Logprobs &amp; Probability Vectors</summary>
    <div class="mt-2 grid gap-2 sm:grid-cols-2">
      <label class="flex flex-col gap-1">
        Before Logprobs
        <input bind:value={beforeLp} class="input-glass font-mono" />
      </label>
      <label class="flex flex-col gap-1">
        After Logprobs
        <input bind:value={afterLp} class="input-glass font-mono" />
      </label>
      <label class="flex flex-col gap-1">
        Baseline Distribution P
        <input bind:value={baseP} class="input-glass font-mono" />
      </label>
      <label class="flex flex-col gap-1">
        Post Distribution Q
        <input bind:value={postP} class="input-glass font-mono" />
      </label>
    </div>
  </details>
</section>