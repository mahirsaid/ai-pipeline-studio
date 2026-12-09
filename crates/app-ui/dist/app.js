
const invoke = window.__TAURI__?.core?.invoke;
const listen = window.__TAURI__?.event?.listen;

let graphMode = true;
let feedbackOffset = 0;
const FEEDBACK_PAGE_SIZE = 15;
let isPipelineRunning = false;
let isModelScanning = false;
let hasChosenOrRunningSource = false;

const MAX_CHART_POINTS = 32;
const cpuHistory = [];
let latestUsablePct = 0;
let latestProcessed = 0;
let latestRemaining = 0;
let latestTotalEstimated = 0;
let latestRemainingBytes = 0;
let latestProgressPct = 0;
let latestCpuPct = 0;
let latestDupesDiscarded = 0;
let latestPhaseIndex = 0;
let latestPhaseName = "";
let latestExtensions = {};
let resumableSourcePath = "";
let lastCompletedRun = null;
let selectedDataCard = null;
let maxLogicalCores = 24;

function formatBytes(bytes) {
  const b = Number(bytes || 0);
  if (b <= 0) return "0 B";
  if (b < 1024) return `${b} B`;
  if (b < 1024 * 1024) return `${(b / 1024).toFixed(1)} KB`;
  if (b < 1024 * 1024 * 1024) return `${(b / (1024 * 1024)).toFixed(2)} MB`;
  return `${(b / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function syncTopProgressVisibility() {
  const gv = document.getElementById("graph-view");
  const nv = document.getElementById("numeric-view");
  const clearBtn = document.getElementById("btn-clear-source");
  if (gv) gv.hidden = !(hasChosenOrRunningSource && graphMode);
  if (nv) nv.hidden = !(hasChosenOrRunningSource && !graphMode);
  if (clearBtn) clearBtn.hidden = !(hasChosenOrRunningSource && !isPipelineRunning);
  const ps = document.getElementById("phase-stepper");
if (ps) ps.hidden = !hasChosenOrRunningSource;
  if (hasChosenOrRunningSource && graphMode) {
    drawMiniSparkline();
  }
}

let loadedModelPath = null;

function setReloadBannerVisible(visible) {
  const show = Boolean(visible && loadedModelPath);
  const wsBanner = document.getElementById("reload-model-banner");
  const stBanner = document.getElementById("settings-reload-banner");
  if (wsBanner) wsBanner.hidden = !show;
  if (stBanner) stBanner.hidden = !show;
}

function switchTab(tab) {
  const wsView = document.getElementById("view-workspace");
  const graphView = document.getElementById("view-graph");
  const hubView = document.getElementById("view-hub");
  const stView = document.getElementById("view-settings");
  const wsBtn = document.getElementById("tab-workspace");
  const graphBtn = document.getElementById("tab-graph");
  const hubBtn = document.getElementById("tab-hub");
  const stBtn = document.getElementById("tab-settings");

  if (wsView) wsView.hidden = tab !== "workspace";
  if (graphView) graphView.hidden = tab !== "graph";
  if (hubView) hubView.hidden = tab !== "hub";
  if (stView) stView.hidden = tab !== "settings";
  wsBtn?.classList.toggle("active-tab", tab === "workspace");
  graphBtn?.classList.toggle("active-tab", tab === "graph");
  hubBtn?.classList.toggle("active-tab", tab === "hub");
  stBtn?.classList.toggle("active-tab", tab === "settings");

  if (tab === "settings") {
    loadSettingsUI();
    refreshActiveRuntimeStatus();
    refreshRuntimesPanel(false);
  }  else if (tab === "hub") {
    refreshLocalModels();
  } else if (tab === "graph") {
    requestAnimationFrame(() => window.UniversalDataGraph?.resize());
  } else {
    syncTopProgressVisibility();
  }
}

document.getElementById("tab-workspace")?.addEventListener("click", () => switchTab("workspace"));
document.getElementById("tab-graph")?.addEventListener("click", () => switchTab("graph"));
document.getElementById("tab-hub")?.addEventListener("click", () => switchTab("hub"));
document.getElementById("tab-settings")?.addEventListener("click", () => switchTab("settings"));
function applySidebarState(collapsed) {
  const shell = document.querySelector(".app-shell");
  const nav = document.getElementById("sidebar-nav");
  const btn = document.getElementById("btn-toggle-sidebar");
  if (!shell || !nav || !btn) return;

  nav.hidden = collapsed;
  shell.classList.toggle("sidebar-collapsed", collapsed);
  btn.setAttribute("aria-expanded", String(!collapsed));
  btn.textContent = collapsed ? "☰ Show Panel" : "☰ Hide Panel";
}

let isSidebarCollapsed = false;
try {
  isSidebarCollapsed = localStorage.getItem("sidebarCollapsed") === "true";
} catch (_) {}
applySidebarState(isSidebarCollapsed);

document.getElementById("btn-toggle-sidebar")?.addEventListener("click", () => {
  isSidebarCollapsed = !isSidebarCollapsed;
  try {
    localStorage.setItem("sidebarCollapsed", String(isSidebarCollapsed));
  } catch (_) {}
  applySidebarState(isSidebarCollapsed);
});
function pushChartSample(cpuPct) {
  cpuHistory.push(Math.max(0, Math.min(100, cpuPct)));
  if (cpuHistory.length > MAX_CHART_POINTS) cpuHistory.shift();
  if (hasChosenOrRunningSource && graphMode) {
    drawMiniSparkline();
  }
}

function renderPhaseStepper() {
  const pills = document.querySelectorAll("#phase-stepper .phase-pill");
  const isDoneAll = latestPhaseName === "Complete";
  pills.forEach((pill) => {
    const idx = Number(pill.dataset.phase || 0);
    pill.classList.toggle("is-done", isDoneAll || (latestPhaseIndex > 0 && idx < latestPhaseIndex));
    pill.classList.toggle("is-active", !isDoneAll && idx === latestPhaseIndex);
  });
}

function renderProgressReadout() {
  const readout = document.getElementById("chart-readout");
  const numView = document.getElementById("numeric-view");
  const bytesPart = latestRemainingBytes > 0 ? ` (${formatBytes(latestRemainingBytes)} left)` : "";
  const phasePart = latestPhaseName ? `[${latestPhaseName}] ` : "";
  const extEntries = Object.entries(latestExtensions || {});
  const extPart = extEntries.length
    ? ` | Types: ${extEntries.slice(0, 4).map(([k, v]) => `.${k}:${v}`).join(" ")}`
    : "";
  const remText = isPipelineRunning
    ? `${phasePart}Remaining: ${latestRemaining} / ${latestTotalEstimated}${bytesPart} — ${latestProgressPct.toFixed(1)}%`
    : `${phasePart}Queued: ${latestRemaining} item(s)${bytesPart}`;

  if (readout) {
    readout.textContent =
      `${remText} | Usable: ${latestUsablePct.toFixed(1)}% | Dupes discarded: ${latestDupesDiscarded}${extPart} | CPU: ${latestCpuPct.toFixed(0)}%`;
  }
  if (numView) {
    numView.textContent =
      `${remText} | Processed: ${latestProcessed} | Dupes discarded: ${latestDupesDiscarded} | Usable: ${latestUsablePct.toFixed(1)}%${extPart}`;
  }
  renderPhaseStepper();
}
function drawMiniSparkline() {
  renderProgressReadout();
  const canvas = document.getElementById("cpu-stock-chart");
  if (!canvas || canvas.offsetParent === null) return;

  const dpr = window.devicePixelRatio || 1;
  const width = canvas.clientWidth || 144;
  const height = canvas.clientHeight || 38;
  if (canvas.width !== Math.floor(width * dpr) || canvas.height !== Math.floor(height * dpr)) {
    canvas.width = Math.floor(width * dpr);
    canvas.height = Math.floor(height * dpr);
  }

  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, width, height);

  if (cpuHistory.length < 2) return;

  const stepX = width / (MAX_CHART_POINTS - 1);
  const startOffset = MAX_CHART_POINTS - cpuHistory.length;
  const toXY = (val, i) => [
    (startOffset + i) * stepX,
    height - (val / 100) * (height - 8) - 4,
  ];

  const grad = ctx.createLinearGradient(0, 0, 0, height);
  grad.addColorStop(0, "rgba(90, 200, 250, 0.32)");
  grad.addColorStop(1, "rgba(90, 200, 250, 0.0)");

  ctx.beginPath();
  cpuHistory.forEach((v, i) => {
    const [x, y] = toXY(v, i);
    if (i === 0) ctx.moveTo(x, y);
    else ctx.lineTo(x, y);
  });
  const [lastX, lastY] = toXY(cpuHistory[cpuHistory.length - 1], cpuHistory.length - 1);
  const [firstX] = toXY(cpuHistory[0], 0);
  ctx.lineTo(lastX, height);
  ctx.lineTo(firstX, height);
  ctx.closePath();
  ctx.fillStyle = grad;
  ctx.fill();

  ctx.beginPath();
  cpuHistory.forEach((v, i) => {
    const [x, y] = toXY(v, i);
    if (i === 0) ctx.moveTo(x, y);
    else ctx.lineTo(x, y);
  });
  ctx.strokeStyle = "#5ac8fa";
  ctx.lineWidth = 1.6;
  ctx.stroke();

  ctx.beginPath();
  ctx.arc(lastX, lastY, 2.2, 0, Math.PI * 2);
  ctx.fillStyle = "#ffffff";
  ctx.fill();
}

function setPipelineRunning(running) {
  isPipelineRunning = running;
  const runBtn = document.getElementById("btn-run-pipeline");
  const cancelBtn = document.getElementById("btn-cancel-pipeline");
  if (runBtn) {
    runBtn.disabled = running;
    runBtn.textContent = running ? "Processing..." : "Run Pipeline";
  }
  if (cancelBtn) {
    cancelBtn.hidden = !running;
    cancelBtn.disabled = !running;
  }
  syncTopProgressVisibility();
}

function setModelScanning(scanning) {
  isModelScanning = scanning;
  const loadBtn = document.getElementById("btn-load-model");
  const cancelBtn = document.getElementById("btn-cancel-model");
  if (loadBtn) loadBtn.disabled = scanning;
  if (cancelBtn) {
    cancelBtn.hidden = !scanning;
    cancelBtn.disabled = !scanning;
  }
}

function appendVerbose(msg) {
  const log = document.getElementById("verbose-log");
  if (!log) return;
  const time = new Date().toLocaleTimeString();
  const lines = log.textContent.split("\n").filter(Boolean);
  lines.push(`[${time}] ${msg}`);
  if (lines.length > 60) lines.splice(0, lines.length - 60);
  log.textContent = lines.join("\n");
  log.scrollTop = log.scrollHeight;
}

function setStatus(msg, isError = false) {
  const el = document.getElementById("pipeline-status");
  if (el) {
    el.textContent = msg;
    el.style.color = isError ? "var(--bad)" : "var(--accent)";
  }
  appendVerbose(msg);
}

function showErrorModal(title, message) {
  const modal = document.getElementById("error-modal");
  const titleEl = document.getElementById("error-modal-title");
  const msgEl = document.getElementById("error-modal-msg");
  const cancelServicesBtn = document.getElementById("btn-modal-cancel-services");
  if (!modal || !titleEl || !msgEl) return;
  titleEl.textContent = title || "Operation Blocked / Error";
  msgEl.textContent = String(message || "Unknown error");
  if (cancelServicesBtn) {
    cancelServicesBtn.hidden = !(isPipelineRunning || isModelScanning);
  }
  modal.hidden = false;
  document.getElementById("btn-modal-ok")?.focus();
}

function hideErrorModal() {
  const modal = document.getElementById("error-modal");
  if (modal) modal.hidden = true;
}

document.getElementById("btn-modal-ok")?.addEventListener("click", hideErrorModal);

document.getElementById("btn-modal-cancel-services")?.addEventListener("click", async () => {
  try {
    if (isPipelineRunning) await invoke?.("cancel_pipeline");
    if (isModelScanning) await invoke?.("cancel_model_inspect");
    setStatus("Cancelled running services safely (progress preserved).", true);
  } catch (_) {}
  hideErrorModal();
  refreshResumableBanner();
});

function parseNumberList(raw, label) {
  const nums = String(raw || "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean)
    .map((s) => Number(s));
  if (nums.length === 0 || nums.some((n) => !Number.isFinite(n))) {
    throw new Error(`Invalid numeric list for '${label}'. Use comma-separated numbers.`);
  }
  return nums;
}

function updateStatsView(snap) {
  const usablePct = snap.usable_percentage || 0;
  latestUsablePct = usablePct;
  latestProcessed = snap.total_records || 0;
  latestTotalEstimated = snap.total_estimated_records || latestProcessed;
  latestRemaining = snap.remaining_records ?? Math.max(0, latestTotalEstimated - latestProcessed);
  latestRemainingBytes = snap.remaining_bytes || 0;
  latestProgressPct = snap.progress_pct || 0;
latestDupesDiscarded = snap.duplicates_discarded || 0;
latestPhaseIndex = snap.phase_index || 0;
latestPhaseName = snap.current_phase || "";
latestExtensions = snap.extension_counts || {};
  const barProg = document.getElementById("bar-progress");
  if (barProg) barProg.style.width = `${Math.max(0, Math.min(100, latestProgressPct)).toFixed(1)}%`;

  const dirtyPct = latestProcessed > 0 ? Math.max(0, 100 - usablePct) : 0;
  const barUsable = document.getElementById("bar-usable");
  const barDirty = document.getElementById("bar-dirty");
  if (barUsable && barDirty) {
    barUsable.style.width = `${(latestProcessed > 0 ? usablePct : 0).toFixed(1)}%`;
    barDirty.style.width = `${dirtyPct.toFixed(1)}%`;
  }
  renderProgressReadout();
  drawMiniSparkline();
}

async function previewChosenSource(chosen) {
  hasChosenOrRunningSource = true;
  latestProcessed = 0;
  latestUsablePct = 0;
  latestDupesDiscarded = 0; 
  latestPhaseIndex = 0;
   latestPhaseName = ""; 
   latestExtensions = {};
  latestProgressPct = 0;
  latestRemaining = 0;
  latestTotalEstimated = 0;
  latestRemainingBytes = 0;
  const barProg = document.getElementById("bar-progress");
  const barUsable = document.getElementById("bar-usable");
  const barDirty = document.getElementById("bar-dirty");
  if (barProg) barProg.style.width = "0%";
  if (barUsable) barUsable.style.width = "0%";
  if (barDirty) barDirty.style.width = "0%";

  try {
    const prev = await invoke("preview_data_source", { sourcePath: chosen });
    latestTotalEstimated = prev.estimated_records || 0;
    latestRemaining = latestTotalEstimated;
    latestRemainingBytes = prev.total_bytes || 0;
  } catch (_) {}
  syncTopProgressVisibility();
  renderProgressReadout();
}

function clearChosenSource() {
  const input = document.getElementById("source-path");
  if (input) input.value = "";
  hasChosenOrRunningSource = false;
  latestProcessed = 0;
  latestRemaining = 0;
  latestDupesDiscarded = 0; 
  latestPhaseIndex = 0; 
  latestPhaseName = ""; 
  latestExtensions = {};
  latestTotalEstimated = 0;
  latestRemainingBytes = 0;
  latestProgressPct = 0;
  syncTopProgressVisibility();
}

document.getElementById("btn-clear-source")?.addEventListener("click", () => {
  clearChosenSource();
  setStatus("Idle — select a Hister DB, Excel/CSV, JSON/JSONL file, or folder.");
});
async function refreshActiveRuntimeStatus() {
  if (!invoke) return;
  try {
    const st = await invoke("get_active_runtime_status");
    const devLine = st.detected_devices?.length
      ? `\nDevices: ${st.detected_devices.join(" | ")}`
      : "";
    const diagLine = st.runtime_diagnostic ? `\n⚠ ${st.runtime_diagnostic}` : "";
    const text =
      `Backend: ${st.active_backend}\n` +
      `CPU Runtime: ${st.cpu_runtime_version || "Built-in"}\n` +
      `GPU Runtime: ${st.gpu_runtime_version || (st.gpu_available ? "Not installed" : "No >=1GB GPU")}${devLine}${diagLine}`;

    const pill = document.getElementById("active-runtime-pill");
    if (pill) {
      pill.textContent = text;
      pill.style.whiteSpace = "pre-line";
    }
    const summary = document.getElementById("settings-runtime-summary");
    if (summary) {
      summary.textContent = `${text}\nPath: ${st.active_install_path || "Built-in"}\n${st.note}`;
      summary.style.whiteSpace = "pre-line";
    }
  } catch (_) {}
}

async function loadSettingsUI() {
  if (!invoke) return;
  try {
    const [cfg, inf] = await Promise.all([
      invoke("get_resource_settings"),
      invoke("get_inference_settings"),
    ]);

    const computeSel = document.getElementById("cfg-compute-device");
    const gpuBackendSel = document.getElementById("cfg-gpu-backend");
    const gpuIdxInput = document.getElementById("cfg-gpu-index");
    const autoChk = document.getElementById("cfg-auto-cores");
    const slider = document.getElementById("cfg-threads-slider");
    const label = document.getElementById("cfg-threads-label");
    const overrideChk = document.getElementById("cfg-allow-override");
    const burstChk = document.getElementById("cfg-allow-burst");
    const ramChk = document.getElementById("cfg-ram-guard");
    const minRam = document.getElementById("cfg-min-ram");

    if (computeSel && cfg.compute_device) computeSel.value = cfg.compute_device;
    if (gpuBackendSel && cfg.gpu_backend) gpuBackendSel.value = cfg.gpu_backend;
    if (gpuIdxInput) {
      gpuIdxInput.value =
        cfg.gpu_device_index !== null && cfg.gpu_device_index !== undefined
          ? String(cfg.gpu_device_index)
          : "";
    }
    if (slider) {
      slider.max = String(maxLogicalCores);
      slider.value = String(cfg.max_cpu_threads ?? Math.max(1, Math.floor(maxLogicalCores / 2)));
    }
    const isAuto = cfg.max_cpu_threads === null || cfg.max_cpu_threads === undefined;
    if (autoChk) autoChk.checked = isAuto;
    if (slider) slider.disabled = isAuto;
    if (label) label.textContent = isAuto ? `Auto (50%–75% of ${maxLogicalCores})` : `${cfg.max_cpu_threads} / ${maxLogicalCores}`;
    if (overrideChk) overrideChk.checked = !!cfg.allow_full_cpu_override;
    if (burstChk) burstChk.checked = !!cfg.allow_burst;
    if (ramChk) ramChk.checked = !!cfg.ram_guard_enabled;
    if (minRam) minRam.value = String(cfg.min_free_ram_mb ?? 1536);

    if (inf) {
      const setVal = (id, v) => {
        const el = document.getElementById(id);
        if (el) el.value = String(v ?? "");
      };
      setVal("inf-temp", inf.temperature);
      setVal("inf-top-p", inf.top_p);
      setVal("inf-top-k", inf.top_k);
      setVal("inf-min-p", inf.min_p);
      setVal("inf-repeat", inf.repeat_penalty);
      setVal("inf-max-tokens", inf.max_tokens);
      setVal("inf-ctx", inf.context_size);
      setVal("inf-batch", inf.batch_size);
      setVal("inf-ngl", inf.gpu_layers);
      setVal("inf-batch-threads", inf.prompt_batch_threads ?? "");
      setVal("inf-cache-k", inf.cache_type_k || "f16");
      setVal("inf-cache-v", inf.cache_type_v || "f16");
      setVal("inf-system-prompt", inf.system_prompt || "");
      const fitChk = document.getElementById("inf-memory-fit");
      if (fitChk) fitChk.checked = inf.memory_fit !== false;
    }
  } catch (err) {
    showErrorModal("Load Settings Error", err);
  }
}

document.getElementById("cfg-auto-cores")?.addEventListener("change", (e) => {
  const isAuto = e.target.checked;
  const slider = document.getElementById("cfg-threads-slider");
  const label = document.getElementById("cfg-threads-label");
  if (slider) slider.disabled = isAuto;
  if (label) {
    label.textContent = isAuto
      ? `Auto (50%–75% of ${maxLogicalCores})`
      : `${slider?.value || 1} / ${maxLogicalCores}`;
  }
});

document.getElementById("cfg-threads-slider")?.addEventListener("input", (e) => {
  const label = document.getElementById("cfg-threads-label");
  if (label) label.textContent = `${e.target.value} / ${maxLogicalCores}`;
});

document.getElementById("btn-save-settings")?.addEventListener("click", async () => {
  const computeDevice = document.getElementById("cfg-compute-device")?.value || "Auto";
  const gpuBackend = document.getElementById("cfg-gpu-backend")?.value || "Auto";
  const gpuIdxRaw = document.getElementById("cfg-gpu-index")?.value?.trim() || "";
  const gpuDeviceIndex = gpuIdxRaw === "" ? null : Math.max(0, Math.floor(Number(gpuIdxRaw)));
  const isAuto = document.getElementById("cfg-auto-cores")?.checked ?? true;
  const sliderVal = Number(document.getElementById("cfg-threads-slider")?.value || 1);
  const allowFullOverride = document.getElementById("cfg-allow-override")?.checked ?? false;
  const allowBurst = document.getElementById("cfg-allow-burst")?.checked ?? true;
  const ramGuard = document.getElementById("cfg-ram-guard")?.checked ?? true;
  const minRam = Number(document.getElementById("cfg-min-ram")?.value || 1536);
  const msgEl = document.getElementById("settings-saved-msg");

  try {
    const saved = await invoke("save_resource_settings", {
      settings: {
        max_cpu_threads: isAuto ? null : sliderVal,
        allow_burst: allowBurst,
        ram_guard_enabled: ramGuard,
        min_free_ram_mb: Math.max(512, Math.floor(minRam)),
        compute_device: computeDevice,
        gpu_backend: gpuBackend,
        gpu_device_index: Number.isFinite(gpuDeviceIndex) ? gpuDeviceIndex : null,
        allow_full_cpu_override: allowFullOverride,
      },
    });
    if (msgEl) {
      msgEl.textContent = saved.max_cpu_threads
        ? `Saved: ${saved.compute_device} (${saved.gpu_backend}), ${saved.max_cpu_threads} thread(s)${saved.allow_full_cpu_override ? " [Locked]" : ""}.`
        : `Saved: ${saved.compute_device} (${saved.gpu_backend}), Auto cores.`;
    }
    await pollResources();
    await refreshActiveRuntimeStatus();
    if (loadedModelPath) setReloadBannerVisible(true);
  } catch (err) {
    showErrorModal("Save Settings Error", err);
  }
});

document.getElementById("btn-save-inference")?.addEventListener("click", async () => {
  const msgEl = document.getElementById("inference-saved-msg");
  const num = (id, fallback) => {
    const v = Number(document.getElementById(id)?.value);
    return Number.isFinite(v) ? v : fallback;
  };
  const btRaw = document.getElementById("inf-batch-threads")?.value?.trim() || "";
  const batchThreads = btRaw === "" ? null : Math.max(1, Math.floor(Number(btRaw)));

  try {
    const saved = await invoke("save_inference_settings", {
      settings: {
        temperature: num("inf-temp", 0.7),
        top_p: num("inf-top-p", 0.9),
        top_k: Math.floor(num("inf-top-k", 40)),
        min_p: num("inf-min-p", 0.05),
        repeat_penalty: num("inf-repeat", 1.1),
        max_tokens: Math.floor(num("inf-max-tokens", 256)),
        context_size: Math.floor(num("inf-ctx", 4096)),
        batch_size: Math.floor(num("inf-batch", 512)),
        gpu_layers: Math.floor(num("inf-ngl", 99)),
        cache_type_k: document.getElementById("inf-cache-k")?.value || "f16",
        cache_type_v: document.getElementById("inf-cache-v")?.value || "f16",
        prompt_batch_threads: Number.isFinite(batchThreads) ? batchThreads : null,
        memory_fit: document.getElementById("inf-memory-fit")?.checked ?? true,
        system_prompt: document.getElementById("inf-system-prompt")?.value || "",
      },
    });
    if (msgEl) {
      msgEl.textContent =
        `Saved: Temp ${saved.temperature}, Ctx ${saved.context_size}, KV ${saved.cache_type_k}/${saved.cache_type_v}, NGL ${saved.gpu_layers}.`;
    }
    if (loadedModelPath) setReloadBannerVisible(true);
  } catch (err) {
    showErrorModal("Save Inference Settings Error", err);
  }
});

async function refreshRuntimesPanel(force = false) {
  const statusEl = document.getElementById("runtime-install-status");
  const listEl = document.getElementById("runtime-assets-list");
  const installedEl = document.getElementById("installed-runtimes-list");
  if (!listEl || !installedEl || !invoke) return;

  if (statusEl) statusEl.textContent = "Fetching compatible runtime builds...";
  try {
    const data = await invoke("get_recommended_runtimes", { force });
    listEl.replaceChildren();
    const assets = data.recommended_assets || [];
    if (assets.length === 0) {
      const empty = document.createElement("div");
      empty.style.fontSize = "0.84rem";
      empty.style.color = "var(--text-muted)";
      empty.textContent = "No matching Windows runtime assets returned (check internet or try again).";
      listEl.appendChild(empty);
    } else {
      for (const item of assets) {
        const card = document.createElement("div");
        card.className = "feedback-card";

        const meta = document.createElement("div");
        meta.className = "feedback-meta";

        const title = document.createElement("span");
        const sizeMb = ((item.asset?.size_bytes || 0) / (1024 * 1024)).toFixed(1);
        title.textContent = `${item.kind} ${item.version} — ${item.asset?.name} (${sizeMb} MB)`;

        const right = document.createElement("div");
        right.style.display = "flex";
        right.style.gap = "8px";
        right.style.alignItems = "center";

        if (item.recommended) {
          const badge = document.createElement("span");
          badge.className = "badge-rec";
          badge.textContent = "Recommended";
          right.appendChild(badge);
        }

        const btn = document.createElement("button");
        btn.className = "good-btn";
        btn.textContent = "Install";
        btn.addEventListener("click", async () => {
          btn.disabled = true;
          btn.textContent = "Installing & Unpacking...";
          if (statusEl) statusEl.textContent = `Downloading & unpacking ${item.asset.name}...`;
          try {
            const sha = document.getElementById("runtime-sha256")?.value.trim() || null;
            const resMsg = await invoke("install_runtime_asset", {
              runtimeId: String(item.kind),
              version: item.version,
              asset: item.asset,
              expectedSha256: sha,
            });
            if (statusEl) statusEl.textContent = resMsg;
            appendVerbose(resMsg);
            await refreshRuntimesPanel(false);
            await refreshActiveRuntimeStatus();
          } catch (err) {
            if (statusEl) statusEl.textContent = `Install failed: ${err}`;
            showErrorModal("Runtime Install Failed", err);
          } finally {
            btn.disabled = false;
            btn.textContent = "Install";
          }
        });
        right.appendChild(btn);

        meta.appendChild(title);
        meta.appendChild(right);

        const reason = document.createElement("div");
        reason.className = "feedback-preview";
        reason.style.color = "var(--text-muted)";
        reason.textContent = item.match_reason;

        card.appendChild(meta);
        card.appendChild(reason);
        listEl.appendChild(card);
      }
    }

    installedEl.replaceChildren();
    const installed = data.installed || [];
    if (installed.length === 0) {
      const none = document.createElement("div");
      none.style.fontSize = "0.84rem";
      none.style.color = "var(--text-muted)";
      none.textContent = "No external runtimes installed yet.";
      installedEl.appendChild(none);
    } else {
      for (const [id, ver, sha, path] of installed) {
        const row = document.createElement("div");
        row.className = "feedback-card";
        const line = document.createElement("div");
        line.className = "feedback-preview";
        line.textContent = `${id} (${ver}) | SHA-256: ${String(sha).slice(0, 16)}... | ${path}`;
        row.appendChild(line);
        installedEl.appendChild(row);
      }
    }
    if (statusEl) {
      if (data.fetch_error) {
        statusEl.textContent = `Refreshed installed runtimes from disk (update check skipped: ${data.fetch_error}).`;
      } else if (assets.length > 0) {
        statusEl.textContent = `Found ${assets.length} compatible build(s) for ${data.capability?.arch || "host"}.`;
      } else {
        statusEl.textContent = "Refreshed installed runtimes from disk.";
      }
    }
    await refreshActiveRuntimeStatus();
  } catch (err) {
    if (statusEl) statusEl.textContent = `Refresh failed: ${err}`;
    showErrorModal("Runtime Refresh Error", err);
  }
}

document.getElementById("btn-refresh-runtimes")?.addEventListener("click", () => {
  refreshRuntimesPanel(true);
});

async function refreshFeedbackQueue() {
  const countsEl = document.getElementById("feedback-counts");
  const listEl = document.getElementById("feedback-list");
  const prevBtn = document.getElementById("btn-fb-prev");
  const nextBtn = document.getElementById("btn-fb-next");
  if (!countsEl || !listEl || !invoke) return;

  try {
    const page = await invoke("get_feedback_queue", {
      limit: FEEDBACK_PAGE_SIZE,
      offset: feedbackOffset,
    });
    countsEl.textContent =
      `Awaiting: ${page.awaiting_count} | Approved: ${page.approved_count} | Rejected: ${page.rejected_count}`;

    if (prevBtn) prevBtn.disabled = feedbackOffset <= 0;
    if (nextBtn) nextBtn.disabled = feedbackOffset + FEEDBACK_PAGE_SIZE >= page.awaiting_count;

    listEl.replaceChildren();
    if (!page.records || page.records.length === 0) {
      const empty = document.createElement("div");
      empty.style.fontSize = "0.84rem";
      empty.style.color = "var(--text-muted)";
      empty.textContent = page.awaiting_count === 0
        ? "No records awaiting review."
        : "No records on this page (click Prev).";
      listEl.appendChild(empty);
      return;
    }

    for (const rec of page.records) {
      const card = document.createElement("div");
      card.className = "feedback-card";

      const meta = document.createElement("div");
      meta.className = "feedback-meta";

      const left = document.createElement("span");
      const scorePct = ((rec.usability?.readability_score || 0) * 100).toFixed(0);
      const cats = (rec.categories || []).join(", ") || "general";
      left.textContent = `${rec.source_uri} | Readability: ${scorePct}% | [${cats}]`;

      const actions = document.createElement("div");
      actions.style.display = "flex";
      actions.style.gap = "6px";

      const btnOk = document.createElement("button");
      btnOk.className = "good-btn";
      btnOk.textContent = "Approve";
      btnOk.dataset.recordId = rec.id;
      btnOk.dataset.decision = "approve";

      const btnNo = document.createElement("button");
      btnNo.className = "danger-btn compact";
      btnNo.textContent = "Reject";
      btnNo.dataset.recordId = rec.id;
      btnNo.dataset.decision = "reject";

      actions.appendChild(btnOk);
      actions.appendChild(btnNo);
      meta.appendChild(left);
      meta.appendChild(actions);

      const preview = document.createElement("div");
      preview.className = "feedback-preview";
      const text = rec.cleaned_content || rec.raw_content || "";
      preview.textContent = text.length > 240 ? `${text.slice(0, 240)}...` : text;

      card.appendChild(meta);
      card.appendChild(preview);
      listEl.appendChild(card);
    }
  } catch (err) {
    showErrorModal("Feedback Queue Error", err);
  }
}

document.getElementById("feedback-list")?.addEventListener("click", async (e) => {
  const btn = e.target.closest("button[data-record-id]");
  if (!btn) return;
  const recordId = btn.dataset.recordId;
  const approved = btn.dataset.decision === "approve";
  btn.disabled = true;
  try {
    await invoke("decide_feedback_record", { recordId, approved });
    appendVerbose(`Record ${recordId.slice(0, 8)} marked ${approved ? "Approved" : "Rejected"}.`);
    await refreshFeedbackQueue();
  } catch (err) {
    showErrorModal("Feedback Decision Error", err);
  }
});

document.getElementById("btn-refresh-feedback")?.addEventListener("click", () => {
  refreshFeedbackQueue();
});

document.getElementById("btn-approve-usable")?.addEventListener("click", async () => {
  try {
    const count = await invoke("bulk_approve_feedback", { minReadability: 0.55 });
    appendVerbose(`Bulk-approved ${count} usable record(s) for model ingestion.`);
    feedbackOffset = 0;
    await refreshFeedbackQueue();
  } catch (err) {
    showErrorModal("Bulk Approve Error", err);
  }
});

document.getElementById("btn-fb-prev")?.addEventListener("click", () => {
  feedbackOffset = Math.max(0, feedbackOffset - FEEDBACK_PAGE_SIZE);
  refreshFeedbackQueue();
});

document.getElementById("btn-fb-next")?.addEventListener("click", () => {
  feedbackOffset += FEEDBACK_PAGE_SIZE;
  refreshFeedbackQueue();
});

async function refreshResumableBanner() {
  const banner = document.getElementById("resume-banner");
  const txt = document.getElementById("resume-text");
  if (!banner || !txt || !invoke) return;
  try {
    const info = await invoke("get_resumable_run");
    if (info) {
      banner.hidden = false;
      txt.textContent = `Saved progress: ${info.records_processed} processed, ${info.remaining_staged} staged (${info.source_path})`;
      hasChosenOrRunningSource = true;
      resumableSourcePath = info.source_path || "";
      latestProcessed = info.records_processed || 0;
      latestRemaining = info.remaining_staged || 0;
      latestTotalEstimated = latestProcessed + latestRemaining;
      latestProgressPct = latestTotalEstimated > 0
        ? (latestProcessed / latestTotalEstimated) * 100
        : 0;
      const barProg = document.getElementById("bar-progress");
      if (barProg) barProg.style.width = `${latestProgressPct.toFixed(1)}%`;
      syncTopProgressVisibility();
      renderProgressReadout();
    } else {
      banner.hidden = true;
    }
  } catch (_) {
    banner.hidden = true;
  }
}

async function pollResources() {
  const el = document.getElementById("live-resources");
  if (!invoke) return;
  try {
    const r = await invoke("get_live_resources");
    latestCpuPct = r.cpu_usage_pct || 0;
    if (r.logical_cores) maxLogicalCores = r.logical_cores;
    pushChartSample(latestCpuPct);

    if (el) {
      el.textContent =
        `CPU: ${r.cpu_usage_pct.toFixed(0)}% (Cap: ${r.safe_worker_threads}/${r.logical_cores} threads)\n` +
        `RAM Free: ${r.available_ram_mb} / ${r.total_ram_mb} MB (${r.ram_usage_pct.toFixed(0)}% used)\n` +
        `${r.advisory}`;
      el.style.whiteSpace = "pre-line";
      el.style.color = (r.memory_pressure || r.cpu_pressure) ? "var(--bad)" : "var(--text-muted)";
    }
  } catch (_) {}
}

pollResources();
setInterval(pollResources, 1500);
invoke?.("unpack_saved_runtimes").catch(() => {}).finally(() => refreshActiveRuntimeStatus());
refreshResumableBanner();
refreshFeedbackQueue();
syncTopProgressVisibility();

document.getElementById("btn-toggle-view")?.addEventListener("click", (e) => {
  graphMode = !graphMode;
  e.target.textContent = graphMode ? "View: Graph" : "View: Numbers";
  syncTopProgressVisibility();
});

document.getElementById("btn-popout")?.addEventListener("click", async () => {
  try { await invoke("open_capability_popout"); }
  catch (err) {
    setStatus(`Popout error: ${err}`, true);
    showErrorModal("Capability Window Error", err);
  }
});

document.getElementById("btn-check-updates")?.addEventListener("click", async () => {
  const el = document.getElementById("runtime-status");
  el.textContent = "Checking runtime releases...";
  try {
    const updates = await invoke("check_runtime_updates", { force: true });
    el.textContent = updates?.map((u) => `${u.kind}: ${u.tag_name}`).join(" | ") || "Up to date.";
  } catch (err) {
    el.textContent = `Update check failed: ${err}`;
    showErrorModal("Runtime Update Check Failed", err);
  }
});

document.getElementById("btn-browse-data")?.addEventListener("click", async () => {
  try {
    const chosen = await invoke("pick_data_file");
    if (chosen) {
      document.getElementById("source-path").value = chosen;
      await previewChosenSource(chosen);
      setStatus(`Selected file (${latestTotalEstimated} items, ${formatBytes(latestRemainingBytes)}): ${chosen}`);
    }
  } catch (err) {
    setStatus(`Blocked file: ${err}`, true);
    showErrorModal("File Blocked", err);
  }
});

document.getElementById("btn-browse-folder")?.addEventListener("click", async () => {
  try {
    const chosen = await invoke("pick_data_folder");
    if (chosen) {
      document.getElementById("source-path").value = chosen;
      await previewChosenSource(chosen);
      setStatus(`Selected folder (${latestTotalEstimated} files, ${formatBytes(latestRemainingBytes)}): ${chosen}`);
    }
  } catch (err) {
    showErrorModal("Folder Selection Error", err);
  }
});

document.getElementById("btn-run-pipeline")?.addEventListener("click", async () => {
  const path = document.getElementById("source-path").value.trim();
  if (!path) {
    const msg = "Please select a valid data file or folder first.";
    setStatus(msg, true);
    showErrorModal("No Data Source Selected", msg);
    return;
  }
  hasChosenOrRunningSource = true;
  setPipelineRunning(true);
  setStatus("Starting data pipeline...");

  try {
    const lower = path.toLowerCase();
    const kind = (lower.endsWith(".db") || lower.endsWith(".sqlite"))
      ? "hister_sqlite"
      : lower.endsWith(".jsonl") ? "jsonl" : "dir";
    const snap = await invoke("run_data_pipeline", { sourceKind: kind, sourcePath: path });
    updateStatsView(snap);
    setStatus(`Done — ${snap.total_records} records processed (${snap.usable_count} usable, ${snap.dirty_wasted_count} dirty).`);
    clearChosenSource();
    promptSaveDataCard(snap, path);
    feedbackOffset = 0;
    await refreshFeedbackQueue();
  } catch (err) {
    const errStr = String(err);
    setStatus(errStr, true);
    if (!errStr.toLowerCase().includes("aborted safely") && !errStr.toLowerCase().includes("cancelled")) {
      showErrorModal("Pipeline Blocked / Error", errStr);
    }
  } finally {
    setPipelineRunning(false);
    refreshResumableBanner();
  }
});

document.getElementById("btn-cancel-pipeline")?.addEventListener("click", async () => {
  setStatus("Aborting safely and preserving progress...");
  await invoke("cancel_pipeline");
});

document.getElementById("btn-resume-pipeline")?.addEventListener("click", async () => {
  hasChosenOrRunningSource = true;
  setPipelineRunning(true);
  try {
    const snap = await invoke("resume_data_pipeline");
    updateStatsView(snap);
    setStatus(`Resumed & finished — ${snap.total_records} total records.`);
    clearChosenSource();
    promptSaveDataCard(snap, resumableSourcePath);
    feedbackOffset = 0;
    await refreshFeedbackQueue();
  } catch (err) {
    setStatus(`${err}`, true);
    showErrorModal("Resume Error", err);
  } finally {
    setPipelineRunning(false);
    refreshResumableBanner();
  }
});

document.getElementById("btn-discard-pipeline")?.addEventListener("click", async () => {
  await invoke("discard_resumable_run");
  clearChosenSource();
  refreshResumableBanner();
  setStatus("Discarded saved staging progress.");
});

document.getElementById("btn-browse-model")?.addEventListener("click", async () => {
  try {
    const chosen = await invoke("pick_model_file");
    if (chosen) document.getElementById("model-path").value = chosen;
  } catch (err) {
    showErrorModal("Model Selection Error", err);
  }
});

document.getElementById("btn-cancel-model")?.addEventListener("click", async () => {
  appendVerbose("Aborting model scan...");
  await invoke("cancel_model_inspect");
});

async function inspectModelPath(path) {
  const infoEl = document.getElementById("model-info");
  if (!path) {
    const msg = "Please browse and select a .gguf, .safetensors, or .onnx file first.";
    if (infoEl) infoEl.textContent = msg;
    showErrorModal("No Model Selected", msg);
    return;
  }
  setModelScanning(true);
  if (infoEl) infoEl.textContent = "Reading model structure (bounded RAM & CPU)...";
  appendVerbose(`Inspecting model: ${path}`);
  try {
    const report = await invoke("load_and_inspect_model", { modelPath: path });
    loadedModelPath = path;
    setReloadBannerVisible(false);
    if (infoEl) {
      infoEl.textContent = JSON.stringify({
        model: report.profile.model_name,
        arch: report.profile.architecture,
        layers: report.topology.layer_blocks_detected,
        neural_network_rate: {
          attention_pct: report.topology.attention_ratio_pct.toFixed(1),
          mlp_pct: report.topology.mlp_ratio_pct.toFixed(1),
          embedding_pct: report.topology.embedding_ratio_pct.toFixed(1),
          bits_per_weight: report.topology.effective_bits_per_weight.toFixed(2),
        },
        weight_distribution: {
          weights_scanned: report.weights.scanned_weights,
          mean: report.weights.mean_weight.toFixed(6),
          std_dev: report.weights.std_dev.toFixed(6),
          sparsity_pct: report.weights.sparsity_rate_pct.toFixed(2),
          outlier_pct: report.weights.outlier_rate_pct.toFixed(2),
          nan_inf: report.weights.nan_inf_count,
          cpu_threads: report.weights.threads_used,
          elapsed_ms: report.weights.elapsed_ms,
        }
      }, null, 2);
    }
    appendVerbose(`Model inspection complete (${report.weights.threads_used} threads, ${report.weights.elapsed_ms} ms).`);
  } catch (err) {
    const errStr = String(err);
    if (infoEl) infoEl.textContent = `Model load/scan stopped: ${errStr}`;
    appendVerbose(`Model scan stopped: ${errStr}`);
    if (!errStr.toLowerCase().includes("cancel") && !errStr.toLowerCase().includes("aborted")) {
      showErrorModal("Model Inspection Blocked / Error", errStr);
    }
  } finally {
    setModelScanning(false);
  }
}

document.getElementById("btn-load-model")?.addEventListener("click", () => {
  const path = document.getElementById("model-path")?.value.trim() || "";
  inspectModelPath(path);
});

document.getElementById("btn-reload-model")?.addEventListener("click", () => {
  if (loadedModelPath) inspectModelPath(loadedModelPath);
});

document.getElementById("btn-settings-reload-model")?.addEventListener("click", () => {
  if (loadedModelPath) {
    switchTab("workspace");
    inspectModelPath(loadedModelPath);
  }
});

document.getElementById("btn-crawl-targets")?.addEventListener("click", async () => {
  const strategy = document.getElementById("ingest-strategy")?.value || "lora";
  const outEl = document.getElementById("ingest-info");
  try {
    const map = await invoke("crawl_loaded_model_targets", { strategy });
    outEl.textContent =
      `Target Layers Found: ${map.target_layers.length}\n` +
      `Target Params: ${map.total_target_params}\n` +
      `Sample Layers: ${map.target_layers.slice(0, 6).join(", ")}`;
    appendVerbose(`Crawled ${map.target_layers.length} target model layers for ${strategy}.`);
  } catch (err) {
    showErrorModal("Crawl Target Layers Failed", err);
  }
});

document.getElementById("btn-ingest-data")?.addEventListener("click", async () => {
  const strategy = document.getElementById("ingest-strategy")?.value || "lora";
  const outEl = document.getElementById("ingest-info");
  const btn = document.getElementById("btn-ingest-data");
  btn.disabled = true;
  outEl.textContent = "Ingesting approved records...";
  try {
  const chunkTokens = Math.max(64, Math.floor(Number(document.getElementById("ingest-chunk-tokens")?.value || 512)));
    const overlapTokens = Math.max(0, Math.floor(Number(document.getElementById("ingest-overlap-tokens")?.value || 64)));
    const microbatchSize = Math.max(1, Math.floor(Number(document.getElementById("ingest-microbatch")?.value || 50)));

    const res = await invoke("run_model_ingestion", {
      strategy,
      maxRecords: 2000,
      dataCardId: selectedDataCard ? selectedDataCard.id : null,
      options: {
        chunk_tokens: chunkTokens,
        chunk_overlap_tokens: overlapTokens,
        microbatch_size: microbatchSize,
      },
    });
    const sourceLabel = selectedDataCard ? `Data Card "${selectedDataCard.name}"` : "Active Approved Queue";
    const batchPart = res.microbatches_written ? `\nMicrobatches: ${res.microbatches_written}` : "";
    outEl.textContent =
      `Source: ${sourceLabel}\n` +
      `Records Ingested: ${res.records_ingested} | Chunks: ${res.chunks_written || res.records_ingested} | Est. Tokens: ${(res.estimated_tokens || 0).toLocaleString()}${batchPart}\n` +
      `Target Layers: ${res.crawl_map.target_layers.length}\n` +
      `Output Artifact: ${res.output_artifact || "none"}`;
    appendVerbose(`Ingested ${res.records_ingested} record(s) [${strategy}] -> ${res.output_artifact}`);
  } catch (err) {
    outEl.textContent = `Ingestion stopped: ${err}`;
    showErrorModal("Model Ingestion Failed", err);
  } finally {
    btn.disabled = false;
  }
});

function appendChatMessage({ role, text, meta = "", diagnostic = "" }) {
  const thread = document.getElementById("model-chat-thread");
  if (!thread) return null;
  thread.querySelector(".chat-empty")?.remove();

  const row = document.createElement("div");
  row.className = `chat-msg chat-msg-${role}`;

  const bubble = document.createElement("div");
  bubble.className = "chat-bubble";
  bubble.textContent = text;
  row.appendChild(bubble);

  if (meta) {
    const metaEl = document.createElement("div");
    metaEl.className = "chat-meta";
    metaEl.textContent = meta;
    row.appendChild(metaEl);
  }
  if (diagnostic) {
    const diagEl = document.createElement("div");
    diagEl.className = "chat-diag";
    diagEl.textContent = `⚠ ${diagnostic}`;
    row.appendChild(diagEl);
  }

  thread.appendChild(row);
  thread.scrollTop = thread.scrollHeight;
  return row;
}

async function sendModelPrompt() {
  const input = document.getElementById("model-prompt-input");
  const btn = document.getElementById("btn-run-model-prompt");
  const prompt = input?.value.trim() || "";
  if (!prompt) {
    showErrorModal("Empty Prompt", "Enter a prompt to run against the loaded GGUF model.");
    return;
  }

  if (input) {
    input.value = "";
    input.disabled = true;
  }
  if (btn) btn.disabled = true;

  appendChatMessage({ role: "user", text: prompt });
  const pendingRow = appendChatMessage({
    role: "assistant",
    text: "Running on active runtime...",
  });

  try {
    const res = await invoke("run_model_prompt", { prompt, maxTokens: null });
    pendingRow?.remove();
    const metaParts = [
      res.backend_used,
      `${res.threads_used} threads`,
      `${res.elapsed_ms} ms`,
    ];
    appendChatMessage({
      role: "assistant",
      text: res.output_text,
      meta: metaParts.join(" • "),
      diagnostic: res.diagnostic || "",
    });
    appendVerbose(`Model prompt executed (${res.backend_used}, ${res.elapsed_ms} ms).`);
  } catch (err) {
    pendingRow?.remove();
    appendChatMessage({ role: "error", text: `Execution failed: ${err}` });
    showErrorModal("Runtime Execution Error", err);
  } finally {
    if (input) {
      input.disabled = false;
      input.focus();
    }
    if (btn) btn.disabled = false;
  }
}

document.getElementById("btn-run-model-prompt")?.addEventListener("click", sendModelPrompt);

document.getElementById("model-prompt-input")?.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey) {
    e.preventDefault();
    sendModelPrompt();
  }
});

document.getElementById("btn-clear-chat")?.addEventListener("click", () => {
  const thread = document.getElementById("model-chat-thread");
  if (!thread) return;
  thread.replaceChildren();
  const empty = document.createElement("div");
  empty.className = "chat-empty";
  empty.textContent = "Load a .gguf model and send a prompt below (Enter to send, Shift+Enter for newline).";
  thread.appendChild(empty);
});

document.getElementById("btn-check-health")?.addEventListener("click", async () => {
  const badge = document.getElementById("health-badge");
  const btn = document.getElementById("btn-check-health");
  btn.disabled = true;
  badge.textContent = "Checking tensor integrity...";
  try {
    const h = await invoke("check_loaded_model_health");
    badge.textContent = h.integrity_ok
      ? `Integrity: OK (${h.model_name} [${h.format}] — 0 NaN/Inf tensors)`
      : `Integrity: CORRUPT (${h.nan_tensor_count} NaN/Inf tensor(s) detected)`;
    badge.style.color = h.integrity_ok ? "var(--good)" : "var(--bad)";
    appendVerbose(`Health check (${h.model_name}): integrity_ok=${h.integrity_ok}, nan=${h.nan_tensor_count}`);
  } catch (err) {
    badge.textContent = "Integrity check failed.";
    badge.style.color = "var(--bad)";
    showErrorModal("Health Check Failed", err);
  } finally {
    btn.disabled = false;
  }
});

document.getElementById("btn-run-eval")?.addEventListener("click", async () => {
  const scoreEl = document.getElementById("intel-score");
  const badge = document.getElementById("health-badge");
  const metricsEl = document.getElementById("eval-metrics");
  const summaryEl = document.getElementById("eval-summary");
  const btn = document.getElementById("btn-run-eval");
  btn.disabled = true;
  try {
    const beforeLogprobs = parseNumberList(document.getElementById("eval-before-lp")?.value, "Before Logprobs");
    const afterLogprobs = parseNumberList(document.getElementById("eval-after-lp")?.value, "After Logprobs");
    const baselineProbs = parseNumberList(document.getElementById("eval-base-p")?.value, "Baseline Distribution P");
    const postProbs = parseNumberList(document.getElementById("eval-post-p")?.value, "Post Distribution Q");

    const ev = await invoke("run_model_evaluation", {
      beforeLogprobs,
      afterLogprobs,
      baselineProbs,
      postProbs,
    });

    const delta = Number(ev.intelligence_delta_score || 0);
    scoreEl.textContent = `${delta > 0 ? "+" : ""}${delta.toFixed(2)}`;
    scoreEl.style.color = delta > 0.25 ? "var(--good)" : delta < -0.25 ? "var(--bad)" : "var(--accent)";

    badge.textContent = ev.integrity_ok
      ? "Integrity: OK (0 NaN/Inf tensors)"
      : `Integrity: CORRUPT (${ev.nan_tensor_count} NaN/Inf tensor(s))`;
    badge.style.color = ev.integrity_ok ? "var(--good)" : "var(--bad)";

    metricsEl.textContent =
      `Perplexity: ${ev.perplexity_before.toFixed(3)} → ${ev.perplexity_after.toFixed(3)} | KL Drift: ${ev.kl_divergence.toFixed(4)}`;
    summaryEl.textContent = ev.summary;
    appendVerbose(`Model evaluated: score=${scoreEl.textContent}, ${ev.summary}`);
  } catch (err) {
    showErrorModal("Model Evaluation Failed", err);
  } finally {
    btn.disabled = false;
  }
});

listen?.("model-inspect-progress", (ev) => {
  const p = ev.payload;
  const bar = document.getElementById("model-scan-bar");
  if (bar) bar.style.width = `${p.progress_pct.toFixed(0)}%`;

  const row = document.getElementById(`step-${p.step_index}`);
  if (row) {
    const icon = p.completed ? "✓" : "⟳";
    row.textContent = `${icon} ${p.step_index}. ${p.label} — ${p.detail}`;
    row.style.color = p.completed ? "var(--good)" : "var(--accent)";
  }
});

listen?.("pipeline-progress", (ev) => updateStatsView(ev.payload));
listen?.("pipeline-status", (ev) => setStatus(ev.payload));
listen?.("runtime-updates-ready", (ev) => {
  const el = document.getElementById("runtime-status");
  if (el && ev.payload?.length) {
    el.textContent = "Latest runtimes: " + ev.payload.map((u) => `${u.kind} ${u.tag_name}`).join(" | ");
  }
});
function extBadgeClass(ext) {
  const known = ["rs", "py", "js", "ts", "json", "jsonl", "csv", "tsv", "xlsx", "xls", "html", "htm", "xml", "web", "md", "txt", "log", "text"];
  return known.includes(ext) ? `ft-${ext}` : "ft-default";
}

function extColor(ext) {
  const map = {
    rs: "#fb923c", py: "#60a5fa", js: "#facc15", ts: "#facc15",
    json: "#34d399", jsonl: "#34d399", csv: "#4ade80", tsv: "#4ade80",
    xlsx: "#4ade80", xls: "#4ade80", html: "#f472b6", htm: "#f472b6",
    xml: "#f472b6", web: "#f472b6", md: "#a78bfa", txt: "#a78bfa",
    log: "#a78bfa", text: "#a78bfa",
  };
  return map[ext] || "#94a3b8";
}

function defaultCardNameFromPath(sourcePath) {
  const clean = String(sourcePath || "").replace(/[\\/]+$/, "");
  const base = clean.split(/[\\/]/).pop() || "dataset";
  return base.replace(/\.[^.]+$/, "") || "dataset";
}

function promptSaveDataCard(snap, sourcePath) {
  const banner = document.getElementById("save-card-banner");
  if (!banner || !snap || !snap.total_records) return;

  lastCompletedRun = {
    runId: snap.run_id || null,
    sourcePath: sourcePath || "",
    duplicatesDiscarded: snap.duplicates_discarded || 0,
  };

  const nameInput = document.getElementById("card-name-input");
  const catInput = document.getElementById("card-category-input");
  const metaEl = document.getElementById("card-summary-meta");
  const topCat = Object.entries(snap.category_counts || {})
    .sort((a, b) => b[1] - a[1])[0]?.[0] || "general";
  const extSummary = Object.entries(snap.extension_counts || {})
    .map(([k, v]) => `.${k}: ${v}`)
    .join(" • ");

  if (nameInput) nameInput.value = defaultCardNameFromPath(sourcePath);
  if (catInput) catInput.value = topCat;
  if (metaEl) {
    metaEl.textContent =
      `${snap.total_records} kept (${snap.usable_count} usable, ${snap.duplicates_discarded || 0} dupes removed)` +
      (extSummary ? ` | ${extSummary}` : "");
  }
  banner.hidden = false;
}

function updateSelectedCatalogUI() {
  const pill = document.getElementById("selected-catalog-pill");
  const clearBtn = document.getElementById("btn-clear-catalog");
  if (!pill) return;
  if (!selectedDataCard) {
    pill.textContent = "Dataset Source: Active Approved Queue";
    if (clearBtn) clearBtn.hidden = true;
    return;
  }
  const topTypes = (selectedDataCard.file_types || [])
    .slice(0, 3)
    .map((ft) => `${ft.badge} ${ft.percentage.toFixed(0)}%`)
    .join(", ");
  pill.textContent =
    `Data Card: ${selectedDataCard.name} [${selectedDataCard.category}] • ${selectedDataCard.approved_records} approved` +
    (topTypes ? ` (${topTypes})` : "");
  if (clearBtn) clearBtn.hidden = false;
}

async function refreshDataCatalog() {
  const graphBtn = document.createElement("button");
      graphBtn.className = "nav-btn";
      graphBtn.style.width = "auto";
      graphBtn.style.margin = "0";
      graphBtn.style.padding = "7px 10px";
      graphBtn.textContent = "Graph";
      graphBtn.addEventListener("click", async () => {
        const modal = document.getElementById("catalog-modal");
        if (modal) modal.hidden = true;
        await openDatasetGraph(card.id);
      });
      actions.appendChild(graphBtn);
  const listEl = document.getElementById("catalog-cards-list");
  const filter = (document.getElementById("catalog-search")?.value || "").trim().toLowerCase();
  if (!listEl || !invoke) return;

  try {
    const cards = await invoke("list_data_cards");
    listEl.replaceChildren();

    const filtered = (cards || []).filter((c) => {
      if (!filter) return true;
      const ftText = (c.file_types || []).map((f) => `${f.ext} ${f.label}`).join(" ").toLowerCase();
      return (
        c.name.toLowerCase().includes(filter) ||
        c.category.toLowerCase().includes(filter) ||
        ftText.includes(filter)
      );
    });

    if (filtered.length === 0) {
      const empty = document.createElement("div");
      empty.style.fontSize = "0.84rem";
      empty.style.color = "var(--text-muted)";
      empty.textContent = cards.length === 0
        ? "No saved Data Cards yet. Run a data pipeline and click 'Save Data Card'."
        : "No Data Cards match your search filter.";
      listEl.appendChild(empty);
      return;
    }

    for (const card of filtered) {
      const item = document.createElement("div");
      item.className = "data-card-item";

      const header = document.createElement("div");
      header.className = "feedback-meta";

      const title = document.createElement("span");
      const dt = card.created_at ? new Date(card.created_at * 1000).toLocaleString() : "";
      title.textContent = `${card.name}  [${card.category}]${dt ? ` • ${dt}` : ""}`;

      const actions = document.createElement("div");
      actions.style.display = "flex";
      actions.style.gap = "6px";

      const useBtn = document.createElement("button");
      useBtn.className = "good-btn";
      useBtn.textContent = "Use for Ingestion";
      useBtn.addEventListener("click", () => {
        selectedDataCard = card;
        updateSelectedCatalogUI();
        const modal = document.getElementById("catalog-modal");
        if (modal) modal.hidden = true;
        appendVerbose(`Selected Data Card "${card.name}" (${card.approved_records} approved records) for model ingestion.`);
      });

      const delBtn = document.createElement("button");
      delBtn.className = "danger-btn compact";
      delBtn.textContent = "Delete";
      delBtn.addEventListener("click", async () => {
        delBtn.disabled = true;
        try {
          await invoke("delete_data_card", { cardId: card.id });
          if (selectedDataCard?.id === card.id) {
            selectedDataCard = null;
            updateSelectedCatalogUI();
          }
          await refreshDataCatalog();
        } catch (err) {
          showErrorModal("Delete Data Card Error", err);
        }
      });

      actions.appendChild(useBtn);
      actions.appendChild(delBtn);
      header.appendChild(title);
      header.appendChild(actions);

      const metrics = document.createElement("div");
      metrics.style.fontSize = "0.78rem";
      metrics.style.color = "var(--text-muted)";
      metrics.textContent =
        `Records: ${card.total_records} | Usable: ${card.usable_records} | Approved: ${card.approved_records} | ` +
        `Dupes discarded: ${card.duplicates_discarded} | Avg Readability: ${(card.avg_readability * 100).toFixed(0)}%`;

      const bar = document.createElement("div");
      bar.className = "filetype-bar";
      const chips = document.createElement("div");
      chips.className = "filetype-chips";

      for (const ft of card.file_types || []) {
        const seg = document.createElement("div");
        seg.style.width = `${Math.max(2, ft.percentage).toFixed(1)}%`;
        seg.style.background = extColor(ft.ext);
        seg.title = `${ft.label}: ${ft.percentage.toFixed(1)}%`;
        bar.appendChild(seg);

        const chip = document.createElement("span");
        chip.className = "filetype-chip";
        const badge = document.createElement("span");
        badge.className = `filetype-badge ${extBadgeClass(ft.ext)}`;
        badge.textContent = ft.badge;
        const txt = document.createElement("span");
        txt.textContent = `${ft.label} ${ft.percentage.toFixed(1)}% (${ft.count})`;
        chip.appendChild(badge);
        chip.appendChild(txt);
        chips.appendChild(chip);
      }

      item.appendChild(header);
      item.appendChild(metrics);
      if ((card.file_types || []).length > 0) {
        item.appendChild(bar);
        item.appendChild(chips);
      }
      listEl.appendChild(item);
    }
  } catch (err) {
    showErrorModal("Data Catalog Error", err);
  }
}

document.getElementById("btn-save-data-card")?.addEventListener("click", async () => {
  if (!lastCompletedRun) return;
  const name = document.getElementById("card-name-input")?.value.trim() || "";
  const category = document.getElementById("card-category-input")?.value.trim() || "general";
  const autoApprove = document.getElementById("card-auto-approve")?.checked ?? true;
  const btn = document.getElementById("btn-save-data-card");
  if (!name) {
    showErrorModal("Missing Name", "Enter a name for this Data Card.");
    return;
  }
  if (btn) btn.disabled = true;
  try {
    const card = await invoke("create_data_card", {
      name,
      category,
      runId: lastCompletedRun.runId,
      sourcePath: lastCompletedRun.sourcePath,
      duplicatesDiscarded: lastCompletedRun.duplicatesDiscarded,
      autoApproveUsable: autoApprove,
    });
    const banner = document.getElementById("save-card-banner");
    if (banner) banner.hidden = true;
    selectedDataCard = card;
    updateSelectedCatalogUI();
    await refreshFeedbackQueue();
    appendVerbose(`Saved Data Card "${card.name}" (${card.approved_records} approved, ${card.total_records} total).`);
  } catch (err) {
    showErrorModal("Save Data Card Failed", err);
  } finally {
    if (btn) btn.disabled = false;
  }
});

document.getElementById("btn-dismiss-data-card")?.addEventListener("click", () => {
  const banner = document.getElementById("save-card-banner");
  if (banner) banner.hidden = true;
});

document.getElementById("btn-open-catalog")?.addEventListener("click", async () => {
  const modal = document.getElementById("catalog-modal");
  if (modal) modal.hidden = false;
  await refreshDataCatalog();
});

document.getElementById("btn-close-catalog")?.addEventListener("click", () => {
  const modal = document.getElementById("catalog-modal");
  if (modal) modal.hidden = true;
});

document.getElementById("btn-refresh-catalog")?.addEventListener("click", refreshDataCatalog);
document.getElementById("catalog-search")?.addEventListener("input", refreshDataCatalog);

document.getElementById("btn-clear-catalog")?.addEventListener("click", () => {
  selectedDataCard = null;
  updateSelectedCatalogUI();
});
window.UniversalDataGraph?.init();

async function openDatasetGraph(cardId = null) {
  try {
    const payload = await invoke("get_dataset_graph", {
      cardId: cardId ?? (selectedDataCard ? selectedDataCard.id : null),
      maxRecords: 60,
    });
    switchTab("graph");
    requestAnimationFrame(() => window.UniversalDataGraph?.loadPayload(payload));
  } catch (err) {
    showErrorModal("Dataset Graph Error", err);
  }
}

async function openModelLayerGraph() {
  const strategy = document.getElementById("ingest-strategy")?.value || "lora";
  try {
    const payload = await invoke("get_model_target_graph", { strategy });
    switchTab("graph");
    requestAnimationFrame(() => window.UniversalDataGraph?.loadPayload(payload));
  } catch (err) {
    showErrorModal("Model Layer Graph Error", err);
  }
}

async function runCodeAstGraph() {
  const path = document.getElementById("code-graph-path")?.value.trim() || "";
  if (!path) {
    showErrorModal("No Code Path", "Pick a .rs / .py file or folder first.");
    return;
  }
  try {
    const payload = await invoke("analyze_code_graph", { path, maxFiles: 100 });
    switchTab("graph");
    requestAnimationFrame(() => window.UniversalDataGraph?.loadPayload(payload));
  } catch (err) {
    showErrorModal("Code AST Graph Error", err);
  }
}

document.getElementById("btn-ws-dataset-graph")?.addEventListener("click", () => openDatasetGraph());
document.getElementById("btn-ws-model-graph")?.addEventListener("click", openModelLayerGraph);
document.getElementById("btn-graph-load-dataset")?.addEventListener("click", () => openDatasetGraph());
document.getElementById("btn-graph-load-model")?.addEventListener("click", openModelLayerGraph);
document.getElementById("btn-graph-analyze-code")?.addEventListener("click", runCodeAstGraph);

document.getElementById("btn-graph-pick-file")?.addEventListener("click", async () => {
  try {
    const chosen = await invoke("pick_code_path", { folder: false });
    if (chosen) {
      const inp = document.getElementById("code-graph-path");
      if (inp) inp.value = chosen;
      await runCodeAstGraph();
    }
  } catch (err) {
    showErrorModal("Code Picker Error", err);
  }
});

document.getElementById("btn-graph-pick-folder")?.addEventListener("click", async () => {
  try {
    const chosen = await invoke("pick_code_path", { folder: true });
    if (chosen) {
      const inp = document.getElementById("code-graph-path");
      if (inp) inp.value = chosen;
      await runCodeAstGraph();
    }
  } catch (err) {
    showErrorModal("Code Folder Error", err);
  }
});

document.getElementById("btn-graph-fit")?.addEventListener("click", () => {
  window.UniversalDataGraph?.fitCamera();
  window.UniversalDataGraph?.resize();
});

document.getElementById("btn-graph-toggle-mode")?.addEventListener("click", () => {
  window.UniversalDataGraph?.toggleMode();
});

document.getElementById("graph-search-input")?.addEventListener("input", (e) => {
  window.UniversalDataGraph?.updateSearchMatches(e.target.value);
});

document.getElementById("graph-search-input")?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    window.UniversalDataGraph?.focusFirstMatch();
  }
});

document.getElementById("btn-graph-focus-match")?.addEventListener("click", () => {
  window.UniversalDataGraph?.focusFirstMatch();
});
if (document.getElementById("cap-details")) {
  invoke?.("get_system_capability", { modelGb: 4.5, training: false }).then((res) => {
    const c = res.capability;
    const container = document.getElementById("cap-details");
    container.textContent =
      `Arch: ${c.arch} | CPU: ${c.cpu_brand} (${c.physical_cores} cores)\n` +
      `RAM: ${c.available_ram_mb} / ${c.total_ram_mb} MB | Best GPU VRAM: ${c.best_vram_mb} MB\n` +
      `Tier: ${c.tier} (Max ~${c.recommended_max_params_billions}B params)\n` +
      `Advisory: ${c.advisory}\n` +
      `Sample 4.5GB Model Fit: ${res.model_fit}`;
    container.style.whiteSpace = "pre-line";
  });
}
async function openStorageLocation() {
  try {
    await invoke?.("open_app_data_folder");
  } catch (err) {
    showErrorModal("Open Location Error", err);
  }
}

document.getElementById("btn-open-data-dir")?.addEventListener("click", openStorageLocation);
document.getElementById("btn-hub-open-dir")?.addEventListener("click", openStorageLocation);

function renderHubFiles(source, repoId, files) {
  const panel = document.getElementById("hub-files-panel");
  const title = document.getElementById("hub-files-title");
  const list = document.getElementById("hub-files-list");
  if (!panel || !list) return;

  if (title) title.textContent = `Available Model Files — ${repoId} (${source})`;
  list.replaceChildren();

  if (!files || files.length === 0) {
    const empty = document.createElement("div");
    empty.style.fontSize = "0.84rem";
    empty.style.color = "var(--text-muted)";
    empty.textContent = "No matching .gguf, .safetensors, or .onnx files found in this repo.";
    list.appendChild(empty);
    panel.hidden = false;
    return;
  }

  for (const f of files) {
    const card = document.createElement("div");
    card.className = "feedback-card";

    const meta = document.createElement("div");
    meta.className = "feedback-meta";

    const nameEl = document.createElement("span");
    const sizeText = f.size_bytes > 0 ? formatBytes(f.size_bytes) : "Size unknown";
    nameEl.textContent = `${f.filename} (${sizeText})`;

    const dlBtn = document.createElement("button");
    dlBtn.className = "good-btn";
    dlBtn.textContent = "Download";
    dlBtn.addEventListener("click", async () => {
      const dlBox = document.getElementById("hub-dl-box");
      const dlLabel = document.getElementById("hub-dl-label");
      const dlBar = document.getElementById("hub-dl-bar");
      const hubStatus = document.getElementById("hub-status");
      dlBtn.disabled = true;
      if (dlBox) dlBox.hidden = false;
      if (dlBar) dlBar.style.width = "0%";
      if (dlLabel) dlLabel.textContent = `Starting download of ${f.filename}...`;
      if (hubStatus) {
        hubStatus.style.color = "var(--accent)";
        hubStatus.textContent = `Downloading ${f.filename} from ${f.source}...`;
      }
      try {
        const savedPath = await invoke("download_hub_model", {
          downloadUrl: f.download_url,
          repoId: f.repo_id,
          filename: f.filename,
        });
        if (hubStatus) {
          hubStatus.style.color = "var(--good)";
          hubStatus.textContent = `Downloaded to ${savedPath}`;
        }
        appendVerbose(`Downloaded model: ${savedPath}`);
        await refreshLocalModels();
      } catch (err) {
        const errStr = String(err);
        if (hubStatus) {
          hubStatus.style.color = "var(--bad)";
          hubStatus.textContent = `Download stopped: ${errStr}`;
        }
        if (!errStr.toLowerCase().includes("cancel")) {
          showErrorModal("Model Download Failed", errStr);
        }
      } finally {
        dlBtn.disabled = false;
        if (dlBox) dlBox.hidden = true;
      }
    });

    meta.appendChild(nameEl);
    meta.appendChild(dlBtn);

    const fitEl = document.createElement("div");
    fitEl.className = "feedback-preview";
    fitEl.style.color = "var(--text-muted)";
    fitEl.textContent = `Hardware Fit: ${f.fit_label}`;

    card.appendChild(meta);
    card.appendChild(fitEl);
    list.appendChild(card);
  }

  panel.hidden = false;
}

async function runHubSearch() {
  const source = document.getElementById("hub-source")?.value || "all";
  const formatFilter = document.getElementById("hub-format")?.value || "gguf";
  const query = document.getElementById("hub-query")?.value.trim() || "";
  const statusEl = document.getElementById("hub-status");
  const resultsEl = document.getElementById("hub-results-list");
  const btn = document.getElementById("btn-hub-search");
  if (!resultsEl || !invoke) return;

  if (btn) btn.disabled = true;
  if (statusEl) {
    statusEl.style.color = "var(--accent)";
    statusEl.textContent = `Searching ${source} for "${query || "popular models"}" (${formatFilter})...`;
  }

  try {
    const items = await invoke("search_hub_models", { source, query, formatFilter });
    resultsEl.replaceChildren();
    if (!items || items.length === 0) {
      const empty = document.createElement("div");
      empty.style.fontSize = "0.84rem";
      empty.style.color = "var(--text-muted)";
      empty.textContent = "No matching public models found.";
      resultsEl.appendChild(empty);
      if (statusEl) statusEl.textContent = "0 models matched.";
      return;
    }

    for (const item of items) {
      const card = document.createElement("div");
      card.className = "feedback-card";

      const meta = document.createElement("div");
      meta.className = "feedback-meta";

      const title = document.createElement("span");
      const stats = [
        item.source.toUpperCase(),
        item.id,
        item.downloads ? `↓ ${item.downloads.toLocaleString()}` : null,
        item.likes ? `★ ${item.likes.toLocaleString()}` : null,
      ].filter(Boolean).join(" • ");
      title.textContent = stats;

      const viewBtn = document.createElement("button");
      viewBtn.className = "primary-btn";
      viewBtn.style.width = "auto";
      viewBtn.style.margin = "0";
      viewBtn.style.padding = "6px 12px";
      viewBtn.textContent = "View Files";
      viewBtn.addEventListener("click", async () => {
        if (item.preloaded_files?.length) {
          renderHubFiles(item.source, item.id, item.preloaded_files);
          return;
        }
        viewBtn.disabled = true;
        viewBtn.textContent = "Loading...";
        try {
          const files = await invoke("get_hub_model_files", {
            source: item.source,
            repoId: item.id,
            formatFilter,
          });
          renderHubFiles(item.source, item.id, files);
        } catch (err) {
          showErrorModal("Model Files Error", err);
        } finally {
          viewBtn.disabled = false;
          viewBtn.textContent = "View Files";
        }
      });

      meta.appendChild(title);
      meta.appendChild(viewBtn);

      const summary = document.createElement("div");
      summary.className = "feedback-preview";
      const tagStr = item.tags?.length ? ` [${item.tags.join(", ")}]` : "";
      summary.textContent = `${item.summary || "Open model"}${tagStr}`;

      card.appendChild(meta);
      card.appendChild(summary);
      resultsEl.appendChild(card);
    }

    if (statusEl) statusEl.textContent = `Found ${items.length} model(s). Select "View Files" to inspect sizes & download.`;
  } catch (err) {
    if (statusEl) {
      statusEl.style.color = "var(--bad)";
      statusEl.textContent = `Search failed: ${err}`;
    }
    showErrorModal("Model Hub Search Error", err);
  } finally {
    if (btn) btn.disabled = false;
  }
}

async function refreshLocalModels() {
  const dirEl = document.getElementById("hub-models-dir");
  const listEl = document.getElementById("local-models-list");
  if (!listEl || !invoke) return;

  try {
    const data = await invoke("list_downloaded_models");
    if (dirEl) dirEl.textContent = `Location: ${data.models_dir}`;
    listEl.replaceChildren();

    const models = data.models || [];
    if (models.length === 0) {
      const empty = document.createElement("div");
      empty.style.fontSize = "0.84rem";
      empty.style.color = "var(--text-muted)";
      empty.textContent = "No downloaded models in storage yet.";
      listEl.appendChild(empty);
      return;
    }

    for (const m of models) {
      const card = document.createElement("div");
      card.className = "feedback-card";

      const meta = document.createElement("div");
      meta.className = "feedback-meta";

      const label = document.createElement("span");
      label.textContent = `${m.folder} / ${m.filename} (${m.format.toUpperCase()} • ${formatBytes(m.size_bytes)})`;

      const loadBtn = document.createElement("button");
      loadBtn.className = "good-btn";
      loadBtn.textContent = "Load in Workspace";
      loadBtn.addEventListener("click", () => {
        const modelInput = document.getElementById("model-path");
        if (modelInput) modelInput.value = m.path;
        switchTab("workspace");
        inspectModelPath(m.path);
      });

      meta.appendChild(label);
      meta.appendChild(loadBtn);

      const pathEl = document.createElement("div");
      pathEl.className = "feedback-preview";
      pathEl.style.color = "var(--text-muted)";
      pathEl.textContent = m.path;

      card.appendChild(meta);
      card.appendChild(pathEl);
      listEl.appendChild(card);
    }
  } catch (err) {
    showErrorModal("Local Models Error", err);
  }
}

document.getElementById("btn-hub-search")?.addEventListener("click", runHubSearch);
document.getElementById("hub-query")?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    runHubSearch();
  }
});
document.getElementById("btn-hub-close-files")?.addEventListener("click", () => {
  const panel = document.getElementById("hub-files-panel");
  if (panel) panel.hidden = true;
});
document.getElementById("btn-hub-cancel-dl")?.addEventListener("click", async () => {
  await invoke?.("cancel_hub_download");
});
document.getElementById("btn-refresh-local-models")?.addEventListener("click", refreshLocalModels);

listen?.("hub-download-progress", (ev) => {
  const p = ev.payload;
  const dlBox = document.getElementById("hub-dl-box");
  const dlLabel = document.getElementById("hub-dl-label");
  const dlBar = document.getElementById("hub-dl-bar");
  if (dlBox) dlBox.hidden = false;
  if (dlBar) dlBar.style.width = `${Math.max(0, Math.min(100, p.progress_pct || 0)).toFixed(1)}%`;
  if (dlLabel) {
    const total = p.total_bytes > 0 ? formatBytes(p.total_bytes) : "unknown size";
    dlLabel.textContent = `${p.filename}: ${formatBytes(p.downloaded_bytes)} / ${total} (${(p.progress_pct || 0).toFixed(1)}%)`;
  }
});