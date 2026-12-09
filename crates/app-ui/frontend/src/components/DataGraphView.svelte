<script lang="ts">
  import { onMount, tick } from 'svelte'
  import {
    api,
    type GraphEdge,
    type GraphNode,
    type IngestionStrategy,
    type UniversalGraphPayload,
  } from '../lib/tauri'

  interface SimNode extends GraphNode {
    x: number
    y: number
    r: number
  }

  interface Props {
    pendingCardId: string | null
    pendingStrategy: IngestionStrategy | null
    onConsumePending: () => void
  }

  let { pendingCardId, pendingStrategy, onConsumePending }: Props = $props()

  let codePath = $state('')
  let loading = $state(false)
  let errorMsg = $state('')
  let payload = $state<UniversalGraphPayload | null>(null)
  let tableMode = $state(false)
  let searchQuery = $state('')

  let simNodes = $state<SimNode[]>([])
  let edges = $state<GraphEdge[]>([])
  let adjacency = new Map<string, Set<string>>()
  let nodeById = new Map<string, SimNode>()

  let selectedId = $state<string | null>(null)
  let camX = 0
  let camY = 0
  let camScale = 1

  let draggingNode: SimNode | null = null
  let panning = false
  let lastMouseX = 0
  let lastMouseY = 0
  let movedDuringDrag = false

  let wrapEl = $state<HTMLDivElement | null>(null)
  let canvasEl = $state<HTMLCanvasElement | null>(null)

  function colorForNode(node: GraphNode): string {
    if (node.has_error || node.group === 'roadblock' || node.kind === 'roadblock') {
      return '#ff6b7a'
    }
    switch (node.group) {
      case 'rust':
        return '#fb923c'
      case 'python':
        return '#60a5fa'
      case 'attention':
      case 'category':
        return '#a78bfa'
      case 'mlp':
      case 'json':
        return '#34d399'
      case 'root':
      case 'dataset':
      case 'model':
        return '#5ac8fa'
      case 'import':
      case 'block':
        return '#facc15'
      default:
        return '#94a3b8'
    }
  }

  function layoutGraph(rawNodes: GraphNode[], rawEdges: GraphEdge[]) {
    adjacency = new Map()
    nodeById = new Map()
    for (const n of rawNodes) adjacency.set(n.id, new Set())
    for (const e of rawEdges) {
      adjacency.get(e.source)?.add(e.target)
      adjacency.get(e.target)?.add(e.source)
    }

    const total = Math.max(1, rawNodes.length)
    const nodes: SimNode[] = rawNodes.map((n, idx) => {
      const isRoot = n.group === 'root' || idx === 0
      const angle = (idx / total) * Math.PI * 2
      const ring = isRoot ? 0 : 140 + (idx % 4) * 75 + Math.sqrt(total) * 14
      const sim: SimNode = {
        ...n,
        x: isRoot ? 0 : Math.cos(angle) * ring,
        y: isRoot ? 0 : Math.sin(angle) * ring,
        r: Math.min(20, Math.max(6, 5 + Math.sqrt(Math.max(1, n.weight)) * 2.1)),
      }
      nodeById.set(sim.id, sim)
      return sim
    })

    // Lightweight deterministic force refinement
    const iterations = nodes.length > 180 ? 35 : 70
    for (let step = 0; step < iterations; step++) {
      for (let i = 0; i < nodes.length; i++) {
        const a = nodes[i]
        for (let j = i + 1; j < nodes.length; j++) {
          const b = nodes[j]
          let dx = b.x - a.x
          let dy = b.y - a.y
          let d2 = dx * dx + dy * dy
          if (d2 < 1) {
            dx = 1
            dy = 0
            d2 = 1
          }
          if (d2 < 18000) {
            const force = 520 / d2
            const inv = 1 / Math.sqrt(d2)
            a.x -= dx * inv * force
            a.y -= dy * inv * force
            b.x += dx * inv * force
            b.y += dy * inv * force
          }
        }
      }
      for (const e of rawEdges) {
        const s = nodeById.get(e.source)
        const t = nodeById.get(e.target)
        if (!s || !t) continue
        const dx = t.x - s.x
        const dy = t.y - s.y
        const dist = Math.hypot(dx, dy) || 1
        const pull = (dist - 105) * 0.045
        s.x += (dx / dist) * pull
        s.y += (dy / dist) * pull
        t.x -= (dx / dist) * pull
        t.y -= (dy / dist) * pull
      }
    }

    simNodes = nodes
    edges = rawEdges
    selectedId = nodes[0]?.id ?? null
  }

  function fitCamera() {
    if (!canvasEl || simNodes.length === 0) {
      camX = 0
      camY = 0
      camScale = 1
      draw()
      return
    }
    let minX = Infinity
    let maxX = -Infinity
    let minY = Infinity
    let maxY = -Infinity
    for (const n of simNodes) {
      minX = Math.min(minX, n.x - 40)
      maxX = Math.max(maxX, n.x + 40)
      minY = Math.min(minY, n.y - 40)
      maxY = Math.max(maxY, n.y + 40)
    }
    const w = canvasEl.clientWidth || 700
    const h = canvasEl.clientHeight || 470
    const spanX = Math.max(120, maxX - minX)
    const spanY = Math.max(120, maxY - minY)
    camScale = Math.min(1.6, Math.max(0.2, Math.min(w / spanX, h / spanY) * 0.85))
    camX = (minX + maxX) / 2
    camY = (minY + maxY) / 2
    draw()
  }

  function focusNode(node: SimNode) {
    selectedId = node.id
    camX = node.x
    camY = node.y
    camScale = Math.max(camScale, 1.05)
    draw()
  }

  let matchedIds = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase()
    if (!q) return new Set<string>()
    return new Set(
      simNodes
        .filter(
          (n) =>
            n.label.toLowerCase().includes(q) ||
            n.kind.toLowerCase().includes(q) ||
            n.group.toLowerCase().includes(q) ||
            n.detail.toLowerCase().includes(q) ||
            (n.file_path ?? '').toLowerCase().includes(q),
        )
        .map((n) => n.id),
    )
  })

  function draw() {
    if (!canvasEl || tableMode) return
    const ctx = canvasEl.getContext('2d')
    if (!ctx) return
    const dpr = window.devicePixelRatio || 1
    const w = canvasEl.clientWidth
    const h = canvasEl.clientHeight
    if (w === 0 || h === 0) return

    if (canvasEl.width !== Math.floor(w * dpr) || canvasEl.height !== Math.floor(h * dpr)) {
      canvasEl.width = Math.floor(w * dpr)
      canvasEl.height = Math.floor(h * dpr)
    }

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, w, h)

    ctx.save()
    ctx.translate(w / 2, h / 2)
    ctx.scale(camScale, camScale)
    ctx.translate(-camX, -camY)

    const activeNeighbors = selectedId ? adjacency.get(selectedId) : null
    const hasSearch = searchQuery.trim().length > 0

    for (const e of edges) {
      const s = nodeById.get(e.source)
      const t = nodeById.get(e.target)
      if (!s || !t) continue
      const linkedToSelected = selectedId && (e.source === selectedId || e.target === selectedId)
      ctx.strokeStyle = linkedToSelected
        ? 'rgba(90, 200, 250, 0.72)'
        : 'rgba(148, 163, 184, 0.22)'
      ctx.lineWidth = linkedToSelected ? 1.8 / camScale : 1 / camScale
      ctx.beginPath()
      ctx.moveTo(s.x, s.y)
      ctx.lineTo(t.x, t.y)
      ctx.stroke()
    }

    for (const n of simNodes) {
      const isSel = n.id === selectedId
      const isNbr = activeNeighbors?.has(n.id) ?? false
      const isMatch = matchedIds.has(n.id)
      const dim = (hasSearch && !isMatch && !isSel) || (selectedId && !isSel && !isNbr && !isMatch)

      ctx.globalAlpha = dim ? 0.28 : 1
      ctx.fillStyle = colorForNode(n)
      ctx.beginPath()
      ctx.arc(n.x, n.y, n.r, 0, Math.PI * 2)
      ctx.fill()

      if (isSel || isMatch) {
        ctx.strokeStyle = isSel ? '#ffffff' : '#fde047'
        ctx.lineWidth = 2.4 / camScale
        ctx.stroke()
      }

      if (camScale > 0.55 || isSel || isMatch || n.r >= 11) {
        ctx.fillStyle = '#e2e8f0'
        ctx.font = `${Math.max(9, Math.round(11 / Math.sqrt(camScale)))}px Segoe UI, sans-serif`
        ctx.fillText(n.label, n.x + n.r + 4, n.y + 3)
      }
    }

    ctx.restore()
  }

  function screenToWorld(sx: number, sy: number) {
    if (!canvasEl) return { x: 0, y: 0 }
    const w = canvasEl.clientWidth
    const h = canvasEl.clientHeight
    return {
      x: (sx - w / 2) / camScale + camX,
      y: (sy - h / 2) / camScale + camY,
    }
  }

  function hitTest(sx: number, sy: number): SimNode | null {
    const pt = screenToWorld(sx, sy)
    for (let i = simNodes.length - 1; i >= 0; i--) {
      const n = simNodes[i]
      if (Math.hypot(pt.x - n.x, pt.y - n.y) <= n.r + 4 / camScale) return n
    }
    return null
  }

  function onMouseDown(ev: MouseEvent) {
    if (!canvasEl) return
    const rect = canvasEl.getBoundingClientRect()
    const sx = ev.clientX - rect.left
    const sy = ev.clientY - rect.top
    lastMouseX = ev.clientX
    lastMouseY = ev.clientY
    movedDuringDrag = false
    const hit = hitTest(sx, sy)
    if (hit) draggingNode = hit
    else panning = true
  }

  function onMouseMove(ev: MouseEvent) {
    if (!draggingNode && !panning) return
    const dx = ev.clientX - lastMouseX
    const dy = ev.clientY - lastMouseY
    if (Math.abs(dx) > 2 || Math.abs(dy) > 2) movedDuringDrag = true
    lastMouseX = ev.clientX
    lastMouseY = ev.clientY
    if (draggingNode) {
      draggingNode.x += dx / camScale
      draggingNode.y += dy / camScale
      draw()
    } else if (panning) {
      camX -= dx / camScale
      camY -= dy / camScale
      draw()
    }
  }

  function onMouseUp(ev: MouseEvent) {
    if (!movedDuringDrag && canvasEl) {
      const rect = canvasEl.getBoundingClientRect()
      const hit = hitTest(ev.clientX - rect.left, ev.clientY - rect.top)
      if (hit) {
        selectedId = hit.id
        draw()
      }
    }
    draggingNode = null
    panning = false
  }

  function onWheel(ev: WheelEvent) {
    ev.preventDefault()
    if (!canvasEl) return
    const rect = canvasEl.getBoundingClientRect()
    const sx = ev.clientX - rect.left
    const sy = ev.clientY - rect.top
    const before = screenToWorld(sx, sy)
    const factor = ev.deltaY < 0 ? 1.12 : 0.89
    camScale = Math.min(4.0, Math.max(0.15, camScale * factor))
    const after = screenToWorld(sx, sy)
    camX += before.x - after.x
    camY += before.y - after.y
    draw()
  }

  async function applyPayload(p: UniversalGraphPayload) {
    payload = p
    layoutGraph(p.nodes, p.edges)
    await tick()
    fitCamera()
  }

  async function runCodeCrawl() {
    if (!codePath.trim()) {
      errorMsg = 'Pick a .rs/.py file or code folder first.'
      return
    }
    loading = true
    errorMsg = ''
    try {
      await applyPayload(await api.analyzeCodeGraph(codePath))
    } catch (e) {
      errorMsg = String(e)
    } finally {
      loading = false
    }
  }

  async function loadDatasetGraph(cardId: string | null = null) {
    loading = true
    errorMsg = ''
    try {
      await applyPayload(await api.getDatasetGraph(cardId))
    } catch (e) {
      errorMsg = String(e)
    } finally {
      loading = false
    }
  }

  async function loadModelGraph(strategy: IngestionStrategy | null = null) {
    loading = true
    errorMsg = ''
    try {
      await applyPayload(await api.getModelTargetGraph(strategy))
    } catch (e) {
      errorMsg = String(e)
    } finally {
      loading = false
    }
  }

  function focusFirstMatch() {
    const first = simNodes.find((n) => matchedIds.has(n.id))
    if (first) focusNode(first)
  }

  onMount(() => {
    const ro = new ResizeObserver(() => draw())
    if (wrapEl) ro.observe(wrapEl)

    if (pendingCardId) {
      const cid = pendingCardId
      onConsumePending()
      loadDatasetGraph(cid)
    } else if (pendingStrategy) {
      const strat = pendingStrategy
      onConsumePending()
      loadModelGraph(strat)
    }

    return () => ro.disconnect()
  })

  $effect(() => {
    searchQuery
    tableMode
    draw()
  })

  let selectedNode = $derived(selectedId ? nodeById.get(selectedId) ?? null : null)
  let neighborNodes = $derived.by(() => {
    if (!selectedId) return []
    const ids = adjacency.get(selectedId)
    if (!ids) return []
    return Array.from(ids)
      .map((id) => nodeById.get(id))
      .filter((n): n is SimNode => Boolean(n))
  })
</script>

<div class="flex flex-col gap-3">
  <section class="glass-card space-y-3">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div>
        <h3 class="text-base font-semibold text-slate-100">
          {payload?.title ?? 'Universal Interactive Data Graph'}
        </h3>
        <div class="mt-0.5 text-xs text-sky-300">
          {payload?.summary ?? 'Inspect Code AST (.rs / .py + syntax roadblocks), Datasets / Data Cards, or Model Target Layers.'}
        </div>
      </div>
      <div class="flex gap-2">
        <button class="btn-secondary" onclick={fitCamera}>Reset Zoom</button>
        <button class="btn-secondary" onclick={() => (tableMode = !tableMode)}>
          View: {tableMode ? 'Canvas' : 'Table'}
        </button>
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <input bind:value={codePath} placeholder="Select .rs/.py file or code folder..." class="input-glass min-w-[200px] flex-1" />
      <button
        class="btn-secondary"
        onclick={async () => {
          const p = await api.pickCodePath(false)
          if (p) codePath = p
        }}
      >
        Pick .rs / .py File
      </button>
      <button
        class="btn-secondary"
        onclick={async () => {
          const p = await api.pickCodePath(true)
          if (p) codePath = p
        }}
      >
        Pick Code Folder
      </button>
      <button class="btn-primary" disabled={loading} onclick={runCodeCrawl}>Crawl Code AST</button>
      <button class="btn-good" disabled={loading} onclick={() => loadDatasetGraph(null)}>Dataset Graph</button>
      <button class="btn-secondary" disabled={loading} onclick={() => loadModelGraph(null)}>Model Layer Graph</button>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <input
        bind:value={searchQuery}
        placeholder="Search & highlight nodes (e.g. blk.5, attn_q, roadblock, fn_name, .rs)..."
        class="input-glass min-w-[220px] flex-1"
      />
      <button class="btn-secondary" onclick={focusFirstMatch}>Focus Match</button>
      <span class="text-xs text-slate-400">
        {searchQuery.trim() ? `${matchedIds.size} match(es) / ` : ''}{simNodes.length} nodes
      </span>
    </div>

    {#if errorMsg}
      <div class="text-xs text-rose-400">{errorMsg}</div>
    {/if}

    <div class="flex flex-wrap gap-3 text-[11px] text-slate-400">
      <span><i class="mr-1 inline-block h-2.5 w-2.5 rounded-full bg-sky-400"></i>Root / Dataset / Model</span>
      <span><i class="mr-1 inline-block h-2.5 w-2.5 rounded-full bg-orange-400"></i>Rust (.rs)</span>
      <span><i class="mr-1 inline-block h-2.5 w-2.5 rounded-full bg-blue-400"></i>Python (.py)</span>
      <span><i class="mr-1 inline-block h-2.5 w-2.5 rounded-full bg-violet-400"></i>Attention / Categories</span>
      <span><i class="mr-1 inline-block h-2.5 w-2.5 rounded-full bg-emerald-400"></i>MLP / JSON</span>
      <span><i class="mr-1 inline-block h-2.5 w-2.5 rounded-full bg-rose-400"></i>Syntax Roadblock / Error</span>
    </div>
  </section>

  <section class="grid gap-3 lg:grid-cols-[1fr_310px]">
    <div class="glass-card p-3">
      {#if tableMode}
        <div class="max-h-[470px] space-y-1.5 overflow-y-auto text-xs">
          {#each simNodes.filter((n) => !searchQuery.trim() || matchedIds.has(n.id)) as n (n.id)}
            <button
              class="flex w-full items-center justify-between gap-2 rounded-xl border border-white/10 bg-slate-950/50 px-3 py-2 text-left hover:border-sky-400/45"
              onclick={() => {
                tableMode = false
                tick().then(() => focusNode(n))
              }}
            >
              <span class="font-semibold text-slate-100">{n.label}</span>
              <span class="text-slate-400">{n.kind} ({n.group})</span>
            </button>
          {/each}
        </div>
      {:else}
        <div
          bind:this={wrapEl}
          class="h-[470px] w-full overflow-hidden rounded-xl border border-white/10 bg-slate-950/65"
        >
          <canvas
            bind:this={canvasEl}
            class="block h-full w-full cursor-grab active:cursor-grabbing"
            onmousedown={onMouseDown}
            onmousemove={onMouseMove}
            onmouseup={onMouseUp}
            onmouseleave={onMouseUp}
            onwheel={onWheel}
          ></canvas>
        </div>
      {/if}
    </div>

    <aside class="glass-card flex flex-col gap-3 text-xs">
      <div>
        <h4 class="mb-1.5 text-sm font-semibold text-slate-100">Node Inspector</h4>
        {#if selectedNode}
          <div class="space-y-1.5 rounded-xl border border-white/10 bg-slate-950/50 p-2.5">
            <div class="font-semibold text-sky-300">{selectedNode.label}</div>
            <div class="text-slate-400">{selectedNode.kind} · {selectedNode.group}</div>
            <div class="break-words text-slate-200">{selectedNode.detail}</div>
            {#if neighborNodes.length > 0}
              <div class="pt-1 text-[11px] text-slate-400">Connected ({neighborNodes.length}):</div>
              <div class="flex max-h-28 flex-wrap gap-1 overflow-y-auto">
                {#each neighborNodes.slice(0, 24) as nbr}
                  <button
                    class="rounded-lg border border-white/12 bg-white/6 px-2 py-0.5 text-[11px] text-slate-200 hover:border-sky-400/50"
                    onclick={() => focusNode(nbr)}
                  >
                    {nbr.label}
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {:else}
          <div class="text-slate-400">Click any node to inspect its details &amp; connections.</div>
        {/if}
      </div>

      <hr class="border-white/10" />

      <div class="flex min-h-0 flex-1 flex-col">
        <h4 class="mb-1.5 text-sm font-semibold text-slate-100">
          Syntax Roadblocks ({payload?.roadblocks.length ?? 0})
        </h4>
        <div class="max-h-52 space-y-1.5 overflow-y-auto">
          {#if !payload || payload.roadblocks.length === 0}
            <div class="text-slate-400">No syntax roadblocks reported.</div>
          {:else}
            {#each payload.roadblocks as rb}
              <button
                class="w-full rounded-xl border border-rose-400/35 bg-rose-400/10 p-2 text-left hover:bg-rose-400/20"
                onclick={() => {
                  const match = simNodes.find(
                    (n) => n.has_error && n.line === rb.line && n.file_path === rb.file_path,
                  )
                  if (match) focusNode(match)
                }}
              >
                <div class="font-semibold text-rose-300">{rb.kind} L{rb.line}:{rb.column}</div>
                <div class="truncate text-[11px] text-slate-300">{rb.file_path}</div>
                {#if rb.snippet}
                  <div class="truncate font-mono text-[11px] text-slate-400">{rb.snippet}</div>
                {/if}
              </button>
            {/each}
          {/if}
        </div>
      </div>
    </aside>
  </section>
</div>