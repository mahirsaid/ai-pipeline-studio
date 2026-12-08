(() => {
  const GROUP_COLORS = {
    root: "#5ac8fa",
    rust: "#fb923c",
    python: "#60a5fa",
    attention: "#a78bfa",
    mlp: "#34d399",
    embedding: "#facc15",
    block: "#38bdf8",
    category: "#c084fc",
    import: "#94a3b8",
    external: "#64748b",
    roadblock: "#ff6b7a",
    rs: "#fb923c",
    py: "#60a5fa",
    json: "#34d399",
    jsonl: "#34d399",
    csv: "#4ade80",
    html: "#f472b6",
    web: "#f472b6",
    md: "#a78bfa",
    txt: "#a78bfa",
    text: "#a78bfa",
  };

  function colorForNode(node) {
    if (node.has_error || node.kind === "roadblock") return "#ff6b7a";
    return GROUP_COLORS[(node.group || "").toLowerCase()] || "#5ac8fa";
  }

  const state = {
    payload: null,
    nodes: [],
    edges: [],
    nodeById: new Map(),
    adj: new Map(),
    camera: { x: 0, y: 0, zoom: 1 },
    selectedId: null,
    hoveredId: null,
    dragNode: null,
    isPanning: false,
    panStart: { x: 0, y: 0 },
    searchQuery: "",
    matchedIds: new Set(),
    tableMode: false,
    canvas: null,
    ctx: null,
    width: 720,
    height: 480,
  };

  function buildAdjacency(nodes, edges) {
    const map = new Map();
    nodes.forEach((n) => map.set(n.id, []));
    edges.forEach((e) => {
      if (map.has(e.source)) map.get(e.source).push({ id: e.target, relation: e.relation, dir: "out" });
      if (map.has(e.target)) map.get(e.target).push({ id: e.source, relation: e.relation, dir: "in" });
    });
    return map;
  }

  function layoutNodes(rawNodes, rawEdges) {
    const nCount = rawNodes.length;
    if (nCount === 0) return [];

    // Seed radial rings by kind/weight so layout starts organized and converges fast
    const simNodes = rawNodes.map((n, idx) => {
      let ring = 220;
      if (n.group === "root" || n.kind === "model" || n.kind === "dataset") ring = 0;
      else if (["file", "role", "filetype", "category", "module"].includes(n.kind)) ring = 130;
      else if (["block", "type", "impl", "function"].includes(n.kind)) ring = 235;
      else ring = 330;

      const angle = (idx / Math.max(1, nCount)) * Math.PI * 2;
      const jitter = ((idx % 5) - 2) * 14;
      return {
        ...n,
        x: ring === 0 ? 0 : Math.cos(angle) * (ring + jitter),
        y: ring === 0 ? 0 : Math.sin(angle) * (ring + jitter),
        vx: 0,
        vy: 0,
        radius: Math.max(6, Math.min(20, 6 + Math.sqrt(n.weight || 1) * 2.4)),
      };
    });

    const byId = new Map(simNodes.map((n) => [n.id, n]));
    const iterations = nCount > 140 ? 75 : 130;
    const repulsion = nCount > 120 ? 1800 : 2800;
    const springLen = 105;

    for (let it = 0; it < iterations; it++) {
      const cooling = 1 - it / iterations;

      for (let i = 0; i < simNodes.length; i++) {
        const a = simNodes[i];
        for (let j = i + 1; j < simNodes.length; j++) {
          const b = simNodes[j];
          let dx = b.x - a.x;
          let dy = b.y - a.y;
          let distSq = dx * dx + dy * dy + 0.01;
          if (distSq > 260000) continue;
          const dist = Math.sqrt(distSq);
          const force = (repulsion / distSq) * cooling;
          const fx = (dx / dist) * force;
          const fy = (dy / dist) * force;
          a.vx -= fx;
          a.vy -= fy;
          b.vx += fx;
          b.vy += fy;
        }
      }

      for (const e of rawEdges) {
        const a = byId.get(e.source);
        const b = byId.get(e.target);
        if (!a || !b) continue;
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const dist = Math.sqrt(dx * dx + dy * dy) || 1;
        const force = (dist - springLen) * 0.035 * cooling;
        const fx = (dx / dist) * force;
        const fy = (dy / dist) * force;
        a.vx += fx;
        a.vy += fy;
        b.vx -= fx;
        b.vy -= fy;
      }

      for (const n of simNodes) {
        // Gentle centering pull
        n.vx -= n.x * 0.008 * cooling;
        n.vy -= n.y * 0.008 * cooling;
        n.vx *= 0.65;
        n.vy *= 0.65;
        n.x += Math.max(-18, Math.min(18, n.vx));
        n.y += Math.max(-18, Math.min(18, n.vy));
      }
    }

    return simNodes;
  }

  function screenToWorld(sx, sy) {
    return {
      x: (sx - state.width / 2 - state.camera.x) / state.camera.zoom,
      y: (sy - state.height / 2 - state.camera.y) / state.camera.zoom,
    };
  }

  function hitTestNode(sx, sy) {
    const w = screenToWorld(sx, sy);
    for (let i = state.nodes.length - 1; i >= 0; i--) {
      const n = state.nodes[i];
      const dx = w.x - n.x;
      const dy = w.y - n.y;
      const r = n.radius + 5 / state.camera.zoom;
      if (dx * dx + dy * dy <= r * r) return n;
    }
    return null;
  }

  function fitCamera() {
    if (state.nodes.length === 0) {
      state.camera = { x: 0, y: 0, zoom: 1 };
      return;
    }
    let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
    for (const n of state.nodes) {
      if (n.x < minX) minX = n.x;
      if (n.x > maxX) maxX = n.x;
      if (n.y < minY) minY = n.y;
      if (n.y > maxY) maxY = n.y;
    }
    const spanX = Math.max(120, maxX - minX + 100);
    const spanY = Math.max(120, maxY - minY + 100);
    const zoom = Math.max(0.25, Math.min(1.6, Math.min(state.width / spanX, state.height / spanY) * 0.9));
    const cx = (minX + maxX) / 2;
    const cy = (minY + maxY) / 2;
    state.camera = { x: -cx * zoom, y: -cy * zoom, zoom };
  }

  function focusOnNode(node) {
    if (!node) return;
    state.selectedId = node.id;
    const targetZoom = Math.max(state.camera.zoom, 1.15);
    state.camera = {
      x: -node.x * targetZoom,
      y: -node.y * targetZoom,
      zoom: targetZoom,
    };
    renderInspector();
    draw();
  }

  function updateSearchMatches(query) {
    state.searchQuery = (query || "").trim().toLowerCase();
    state.matchedIds.clear();
    if (state.searchQuery) {
      for (const n of state.nodes) {
        const hay = `${n.label} ${n.kind} ${n.group} ${n.detail} ${n.file_path || ""}`.toLowerCase();
        if (hay.includes(state.searchQuery)) {
          state.matchedIds.add(n.id);
        }
      }
    }
    const countEl = document.getElementById("graph-match-count");
    if (countEl) {
      countEl.textContent = state.searchQuery
        ? `${state.matchedIds.size} match(es)`
        : `${state.nodes.length} nodes • ${state.edges.length} edges`;
    }
    if (state.tableMode) renderTableView();
    draw();
  }

  function renderInspector() {
    const panel = document.getElementById("graph-inspector");
    if (!panel) return;
    panel.replaceChildren();

    const node = state.selectedId ? state.nodeById.get(state.selectedId) : null;
    if (!node) {
      const empty = document.createElement("div");
      empty.style.fontSize = "0.82rem";
      empty.style.color = "var(--text-muted)";
      empty.textContent = state.payload
        ? "Click any node on the web graph to inspect its metadata, file/line, and connected neighbors."
        : "Load a Code AST (.rs/.py), Dataset/Data Card, or Model Target Layers graph to begin.";
      panel.appendChild(empty);
      return;
    }

    const title = document.createElement("div");
    title.style.fontWeight = "700";
    title.style.color = colorForNode(node);
    title.style.marginBottom = "4px";
    title.textContent = `${node.label} [${node.kind}]`;
    panel.appendChild(title);

    const detail = document.createElement("div");
    detail.style.fontSize = "0.8rem";
    detail.style.color = "var(--text-main)";
    detail.style.marginBottom = "8px";
    detail.style.wordBreak = "break-word";
    detail.textContent = node.detail || node.id;
    panel.appendChild(detail);

    if (node.file_path) {
      const loc = document.createElement("div");
      loc.style.fontSize = "0.76rem";
      loc.style.color = "var(--text-muted)";
      loc.style.marginBottom = "8px";
      loc.textContent = node.line ? `${node.file_path} (Line ${node.line})` : node.file_path;
      panel.appendChild(loc);
    }

    const neighbors = state.adj.get(node.id) || [];
    if (neighbors.length > 0) {
      const hdr = document.createElement("div");
      hdr.style.fontSize = "0.76rem";
      hdr.style.color = "var(--accent)";
      hdr.style.marginBottom = "4px";
      hdr.textContent = `Connected Nodes (${neighbors.length}):`;
      panel.appendChild(hdr);

      const list = document.createElement("div");
      list.style.display = "flex";
      list.style.flexWrap = "wrap";
      list.style.gap = "5px";

      for (const nb of neighbors.slice(0, 24)) {
        const target = state.nodeById.get(nb.id);
        if (!target) continue;
        const chip = document.createElement("button");
        chip.className = "nav-btn";
        chip.style.width = "auto";
        chip.style.margin = "0";
        chip.style.padding = "3px 8px";
        chip.style.fontSize = "0.72rem";
        chip.textContent = `${nb.dir === "out" ? "→" : "←"} ${nb.relation}: ${target.label}`;
        chip.addEventListener("click", () => focusOnNode(target));
        list.appendChild(chip);
      }
      panel.appendChild(list);
    }
  }

  function renderRoadblocks() {
    const box = document.getElementById("graph-roadblocks");
    if (!box) return;
    box.replaceChildren();

    const rbs = state.payload?.roadblocks || [];
    if (rbs.length === 0) {
      const ok = document.createElement("div");
      ok.style.fontSize = "0.78rem";
      ok.style.color = "var(--good)";
      ok.textContent = state.payload
        ? "0 syntax roadblocks detected."
        : "No graph loaded.";
      box.appendChild(ok);
      return;
    }

    for (const rb of rbs) {
      const row = document.createElement("button");
      row.className = "feedback-card";
      row.style.width = "100%";
      row.style.textAlign = "left";
      row.style.cursor = "pointer";
      row.style.borderColor = "rgba(255, 107, 122, 0.45)";

      const meta = document.createElement("div");
      meta.className = "feedback-meta";
      meta.style.color = "var(--bad)";
      meta.textContent = `${rb.kind} • ${rb.file_path}:${rb.line}:${rb.column}`;

      const snip = document.createElement("div");
      snip.className = "feedback-preview";
      snip.textContent = rb.snippet || "(missing token)";

      row.appendChild(meta);
      row.appendChild(snip);
      row.addEventListener("click", () => {
        const match = state.nodes.find(
          (n) => n.kind === "roadblock" && n.line === rb.line && (n.file_path || "") === rb.file_path
        );
        if (match) focusOnNode(match);
      });
      box.appendChild(row);
    }
  }

  function renderTableView() {
    const tableEl = document.getElementById("graph-table-view");
    if (!tableEl) return;
    tableEl.replaceChildren();

    const q = state.searchQuery;
    const filtered = state.nodes.filter((n) => !q || state.matchedIds.has(n.id));
    if (filtered.length === 0) {
      const empty = document.createElement("div");
      empty.style.fontSize = "0.84rem";
      empty.style.color = "var(--text-muted)";
      empty.textContent = "No nodes match the current filter.";
      tableEl.appendChild(empty);
      return;
    }

    for (const n of filtered.slice(0, 150)) {
      const card = document.createElement("div");
      card.className = "feedback-card";
      if (n.has_error) card.style.borderColor = "rgba(255, 107, 122, 0.5)";

      const meta = document.createElement("div");
      meta.className = "feedback-meta";
      meta.style.color = colorForNode(n);
      meta.textContent = `${n.label} • ${n.kind} (${n.group}) • ${n.weight} link(s)`;

      const det = document.createElement("div");
      det.className = "feedback-preview";
      det.textContent = n.detail;

      card.appendChild(meta);
      card.appendChild(det);
      card.addEventListener("click", () => {
        state.selectedId = n.id;
        renderInspector();
      });
      tableEl.appendChild(card);
    }
  }

  function draw() {
    const canvas = state.canvas;
    const ctx = state.ctx;
    if (!canvas || !ctx || state.tableMode) return;

    const dpr = window.devicePixelRatio || 1;
    const w = state.width;
    const h = state.height;
    if (canvas.width !== Math.floor(w * dpr) || canvas.height !== Math.floor(h * dpr)) {
      canvas.width = Math.floor(w * dpr);
      canvas.height = Math.floor(h * dpr);
    }

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);

    if (state.nodes.length === 0) {
      ctx.fillStyle = "#a9b4c6";
      ctx.font = "13px Segoe UI, sans-serif";
      ctx.textAlign = "center";
      ctx.fillText("Choose Code AST, Dataset Graph, or Model Target Layers above to render.", w / 2, h / 2);
      return;
    }

    ctx.save();
    ctx.translate(w / 2 + state.camera.x, h / 2 + state.camera.y);
    ctx.scale(state.camera.zoom, state.camera.zoom);

    const activeId = state.hoveredId || state.selectedId;
    const hasSearch = state.searchQuery.length > 0;

    // Edges
    for (const e of state.edges) {
      const a = state.nodeById.get(e.source);
      const b = state.nodeById.get(e.target);
      if (!a || !b) continue;

      const isActiveEdge = activeId && (a.id === activeId || b.id === activeId);
      const isSearchEdge = hasSearch && (state.matchedIds.has(a.id) || state.matchedIds.has(b.id));
      const isRoadblockEdge = e.relation === "roadblock";

      ctx.beginPath();
      ctx.moveTo(a.x, a.y);
      ctx.lineTo(b.x, b.y);
      if (isRoadblockEdge) {
        ctx.strokeStyle = "rgba(255, 107, 122, 0.72)";
        ctx.lineWidth = 1.6 / state.camera.zoom;
      } else if (isActiveEdge) {
        ctx.strokeStyle = "rgba(90, 200, 250, 0.85)";
        ctx.lineWidth = 1.8 / state.camera.zoom;
      } else if (hasSearch && !isSearchEdge) {
        ctx.strokeStyle = "rgba(255, 255, 255, 0.05)";
        ctx.lineWidth = 0.8 / state.camera.zoom;
      } else {
        ctx.strokeStyle = "rgba(255, 255, 255, 0.16)";
        ctx.lineWidth = 1.0 / state.camera.zoom;
      }
      ctx.stroke();
    }

    // Nodes
    const showAllLabels = state.camera.zoom >= 0.85 || state.nodes.length <= 45;
    ctx.textAlign = "center";
    ctx.textBaseline = "top";

    for (const n of state.nodes) {
      const col = colorForNode(n);
      const isSelected = n.id === state.selectedId;
      const isHovered = n.id === state.hoveredId;
      const isMatched = hasSearch && state.matchedIds.has(n.id);
      const dimmed = hasSearch && !isMatched && !isSelected;

      ctx.globalAlpha = dimmed ? 0.18 : 1.0;

      if (isMatched || isSelected || n.has_error) {
        ctx.beginPath();
        ctx.arc(n.x, n.y, n.radius + 4 / state.camera.zoom, 0, Math.PI * 2);
        ctx.strokeStyle = isSelected ? "#ffffff" : n.has_error ? "#ff6b7a" : "#5ac8fa";
        ctx.lineWidth = 2 / state.camera.zoom;
        ctx.stroke();
      }

      ctx.beginPath();
      ctx.arc(n.x, n.y, n.radius, 0, Math.PI * 2);
      ctx.fillStyle = col;
      ctx.fill();
      ctx.strokeStyle = "rgba(10, 14, 22, 0.85)";
      ctx.lineWidth = 1.2 / state.camera.zoom;
      ctx.stroke();

      if (showAllLabels || isSelected || isHovered || isMatched || n.weight >= 4) {
        const fontSize = Math.max(9, Math.min(13, 11 / Math.sqrt(state.camera.zoom)));
        ctx.font = `${isSelected || isMatched ? "600 " : ""}${fontSize.toFixed(1)}px Segoe UI, sans-serif`;
        ctx.fillStyle = isSelected || isMatched ? "#ffffff" : "#dce6f5";
        ctx.fillText(n.label, n.x, n.y + n.radius + 3 / state.camera.zoom);
      }
    }

    ctx.globalAlpha = 1.0;
    ctx.restore();
  }

  function resize() {
    const canvas = state.canvas;
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    if (rect.width > 40 && rect.height > 40) {
      state.width = rect.width;
      state.height = rect.height;
    }
    draw();
  }

  function loadPayload(payload) {
    state.payload = payload;
    state.edges = payload?.edges || [];
    state.nodes = layoutNodes(payload?.nodes || [], state.edges);
    state.nodeById = new Map(state.nodes.map((n) => [n.id, n]));
    state.adj = buildAdjacency(state.nodes, state.edges);
    state.selectedId = state.nodes[0]?.id || null;
    state.hoveredId = null;

    const titleEl = document.getElementById("graph-title");
    const summaryEl = document.getElementById("graph-summary");
    if (titleEl) titleEl.textContent = payload?.title || "Universal Data Graph";
    if (summaryEl) summaryEl.textContent = payload?.summary || "";

    resize();
    fitCamera();
    updateSearchMatches(document.getElementById("graph-search-input")?.value || "");
    renderRoadblocks();
    renderInspector();
    if (state.tableMode) renderTableView();
    draw();
  }

  function init() {
    const canvas = document.getElementById("universal-graph-canvas");
    if (!canvas) return;
    state.canvas = canvas;
    state.ctx = canvas.getContext("2d");

    canvas.addEventListener("mousedown", (e) => {
      const rect = canvas.getBoundingClientRect();
      const sx = e.clientX - rect.left;
      const sy = e.clientY - rect.top;
      const hit = hitTestNode(sx, sy);
      if (hit) {
        state.dragNode = hit;
        state.selectedId = hit.id;
        renderInspector();
        draw();
      } else {
        state.isPanning = true;
        state.panStart = { x: e.clientX - state.camera.x, y: e.clientY - state.camera.y };
      }
    });

    window.addEventListener("mousemove", (e) => {
      if (state.dragNode) {
        const rect = canvas.getBoundingClientRect();
        const w = screenToWorld(e.clientX - rect.left, e.clientY - rect.top);
        state.dragNode.x = w.x;
        state.dragNode.y = w.y;
        draw();
      } else if (state.isPanning) {
        state.camera.x = e.clientX - state.panStart.x;
        state.camera.y = e.clientY - state.panStart.y;
        draw();
      } else if (canvas.offsetParent !== null) {
        const rect = canvas.getBoundingClientRect();
        const hit = hitTestNode(e.clientX - rect.left, e.clientY - rect.top);
        const nextHover = hit ? hit.id : null;
        if (nextHover !== state.hoveredId) {
          state.hoveredId = nextHover;
          canvas.style.cursor = hit ? "pointer" : "grab";
          draw();
        }
      }
    });

    window.addEventListener("mouseup", () => {
      state.dragNode = null;
      state.isPanning = false;
    });

    canvas.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        const rect = canvas.getBoundingClientRect();
        const sx = e.clientX - rect.left;
        const sy = e.clientY - rect.top;
        const before = screenToWorld(sx, sy);
        const factor = e.deltaY < 0 ? 1.12 : 0.89;
        const nextZoom = Math.max(0.2, Math.min(4.0, state.camera.zoom * factor));
        state.camera.zoom = nextZoom;
        state.camera.x = sx - state.width / 2 - before.x * nextZoom;
        state.camera.y = sy - state.height / 2 - before.y * nextZoom;
        draw();
      },
      { passive: false }
    );

    window.addEventListener("resize", resize);
    resize();
  }

  window.UniversalDataGraph = {
    init,
    resize,
    loadPayload,
    fitCamera,
    updateSearchMatches,
    focusFirstMatch() {
      for (const n of state.nodes) {
        if (state.matchedIds.has(n.id)) {
          focusOnNode(n);
          return;
        }
      }
    },
    toggleMode() {
      state.tableMode = !state.tableMode;
      const canvasWrap = document.getElementById("graph-canvas-wrap");
      const tableWrap = document.getElementById("graph-table-view");
      const btn = document.getElementById("btn-graph-toggle-mode");
      if (canvasWrap) canvasWrap.hidden = state.tableMode;
      if (tableWrap) tableWrap.hidden = !state.tableMode;
      if (btn) btn.textContent = state.tableMode ? "View: Web Graph" : "View: Table";
      if (state.tableMode) renderTableView();
      else {
        resize();
        draw();
      }
    },
  };
})();