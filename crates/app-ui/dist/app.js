
const invoke = window.__TAURI__?.core?.invoke;
const listen = window.__TAURI__?.event?.listen;

let graphMode = true;
let feedbackOffset = 0;
const FEEDBACK_PAGE_SIZE = 15;
let isPipelineRunning = false;
let isModelScanning = false;

const MAX_CHART_POINTS = 32;
const cpuHistory = [];
let latestUsablePct = 0;
let latestProcessed = 0;
let latestCpuPct = 0;
let maxLogicalCores = 24;

function switchTab(tab) {
  const wsView = document.getElementById("view-workspace");
  const stView = document.getElementById("view-settings");
  const wsBtn = document.getElementById("tab-workspace");
  const stBtn = document.getElementById("tab-settings");
  const isSettings = tab === "settings";
  if (wsView) wsView.hidden = isSettings;
  if (stView) stView.hidden = !isSettings;
  wsBtn?.classList.toggle("active-tab", !isSettings);
  stBtn?.classList.toggle("active-tab", isSettings);
  if (isSettings) {
    loadSettingsUI();
    refreshActiveRuntimeStatus();
  } else {
    drawMiniSparkline();
  }
}

document.getElementById("tab-workspace")?.addEventListener("click", () => switchTab("workspace"));
document.getElementById("tab-settings")?.addEventListener("click", () => switchTab("settings"));

function pushChartSample(cpuPct) {
  cpuHistory.push(Math.max(0, Math.min(100, cpuPct)));
  if (cpuHistory.length > MAX_CHART_POINTS) cpuHistory.shift();
  drawMiniSparkline();
}

function drawMiniSparkline() {
  const canvas = document.getElementById("cpu-stock-chart");
  const readout = document.getElementById("chart-readout");
  if (readout) {
    readout.textContent =
      `CPU: ${latestCpuPct.toFixed(0)}% | Usable: ${latestUsablePct.toFixed(1)}% | Processed: ${latestProcessed}`;
  }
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
  const dirtyPct = Math.max(0, 100 - usablePct);
  const barUsable = document.getElementById("bar-usable");
  const barDirty = document.getElementById("bar-dirty");
  if (barUsable && barDirty) {
    barUsable.style.width = `${usablePct.toFixed(1)}%`;
    barDirty.style.width = `${dirtyPct.toFixed(1)}%`;
  }
  const numView = document.getElementById("numeric-view");
  if (numView) {
    numView.textContent =
      `Total: ${snap.total_records} | Usable English: ${snap.usable_count} (${usablePct.toFixed(1)}%) | ` +
      `Dirty/Wasted: ${snap.dirty_wasted_count} | Avg Readability: ${(snap.avg_readability * 100).toFixed(1)}%`;
  }
  drawMiniSparkline();
}

async function refreshActiveRuntimeStatus() {
  if (!invoke) return;
  try {
    const st = await invoke("get_active_runtime_status");
    const text =
      `Backend: ${st.active_backend}\n` +
      `CPU Runtime: ${st.cpu_runtime_version || "Built-in"}\n` +
      `GPU Runtime: ${st.gpu_runtime_version || (st.gpu_available ? "Not installed" : "No >=2GB GPU")}`;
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
    const cfg = await invoke("get_resource_settings");
    const computeSel = document.getElementById("cfg-compute-device");
    const autoChk = document.getElementById("cfg-auto-cores");
    const slider = document.getElementById("cfg-threads-slider");
    const label = document.getElementById("cfg-threads-label");
    const burstChk = document.getElementById("cfg-allow-burst");
    const ramChk = document.getElementById("cfg-ram-guard");
    const minRam = document.getElementById("cfg-min-ram");

    if (computeSel && cfg.compute_device) computeSel.value = cfg.compute_device;
    if (slider) {
      slider.max = String(maxLogicalCores);
      slider.value = String(cfg.max_cpu_threads ?? Math.max(1, Math.floor(maxLogicalCores / 2)));
    }
    const isAuto = cfg.max_cpu_threads === null || cfg.max_cpu_threads === undefined;
    if (autoChk) autoChk.checked = isAuto;
    if (slider) slider.disabled = isAuto;
    if (label) label.textContent = isAuto ? `Auto (50%–75% of ${maxLogicalCores})` : `${cfg.max_cpu_threads} / ${maxLogicalCores}`;
    if (burstChk) burstChk.checked = !!cfg.allow_burst;
    if (ramChk) ramChk.checked = !!cfg.ram_guard_enabled;
    if (minRam) minRam.value = String(cfg.min_free_ram_mb ?? 1536);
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
  const isAuto = document.getElementById("cfg-auto-cores")?.checked ?? true;
  const sliderVal = Number(document.getElementById("cfg-threads-slider")?.value || 1);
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
      },
    });
    if (msgEl) {
      msgEl.textContent = saved.max_cpu_threads
        ? `Applied: ${saved.compute_device} mode, ${saved.max_cpu_threads} thread(s).`
        : `Applied: ${saved.compute_device} mode, Auto cores.`;
    }
    await pollResources();
    await refreshActiveRuntimeStatus();
  } catch (err) {
    showErrorModal("Save Settings Error", err);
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
    if (statusEl && assets.length > 0) {
      statusEl.textContent = `Found ${assets.length} compatible build(s) for ${data.capability?.arch || "host"}.`;
    }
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

document.getElementById("btn-toggle-view")?.addEventListener("click", (e) => {
  graphMode = !graphMode;
  document.getElementById("graph-view").hidden = !graphMode;
  document.getElementById("numeric-view").hidden = graphMode;
  e.target.textContent = graphMode ? "View: Graph" : "View: Numbers";
  if (graphMode) drawMiniSparkline();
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
      setStatus(`Selected file: ${chosen}`);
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
      setStatus(`Selected folder: ${chosen}`);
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
  setPipelineRunning(true);
  try {
    const snap = await invoke("resume_data_pipeline");
    updateStatsView(snap);
    setStatus(`Resumed & finished — ${snap.total_records} total records.`);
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

document.getElementById("btn-load-model")?.addEventListener("click", async () => {
  const path = document.getElementById("model-path").value.trim();
  const infoEl = document.getElementById("model-info");
  if (!path) {
    const msg = "Please browse and select a .gguf, .safetensors, or .onnx file first.";
    infoEl.textContent = msg;
    showErrorModal("No Model Selected", msg);
    return;
  }
  setModelScanning(true);
  infoEl.textContent = "Reading model structure (bounded RAM & CPU)...";
  appendVerbose(`Inspecting model: ${path}`);
  try {
    const report = await invoke("load_and_inspect_model", { modelPath: path });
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
    appendVerbose(`Model inspection complete (${report.weights.threads_used} threads, ${report.weights.elapsed_ms} ms).`);
  } catch (err) {
    const errStr = String(err);
    infoEl.textContent = `Model load/scan stopped: ${errStr}`;
    appendVerbose(`Model scan stopped: ${errStr}`);
    if (!errStr.toLowerCase().includes("cancel") && !errStr.toLowerCase().includes("aborted")) {
      showErrorModal("Model Inspection Blocked / Error", errStr);
    }
  } finally {
    setModelScanning(false);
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
    const res = await invoke("run_model_ingestion", { strategy, maxRecords: 2000 });
    outEl.textContent =
      `Records Ingested: ${res.records_ingested}\n` +
      `Target Layers: ${res.crawl_map.target_layers.length}\n` +
      `Output Artifact: ${res.output_artifact || "none"}`;
    appendVerbose(`Ingested ${res.records_ingested} approved record(s) -> ${res.output_artifact}`);
  } catch (err) {
    outEl.textContent = `Ingestion stopped: ${err}`;
    showErrorModal("Model Ingestion Failed", err);
  } finally {
    btn.disabled = false;
  }
});

document.getElementById("btn-run-model-prompt")?.addEventListener("click", async () => {
  const prompt = document.getElementById("model-prompt-input")?.value.trim() || "";
  const outEl = document.getElementById("model-prompt-output");
  const btn = document.getElementById("btn-run-model-prompt");
  if (!prompt) {
    showErrorModal("Empty Prompt", "Enter a prompt to run against the loaded GGUF model.");
    return;
  }
  btn.disabled = true;
  outEl.textContent = "Running on active runtime...";
  try {
    const res = await invoke("run_model_prompt", { prompt, maxTokens: 128 });
    outEl.textContent =
      `[${res.backend_used} | ${res.threads_used} threads | ${res.elapsed_ms} ms]\n` +
      `${res.output_text}`;
    appendVerbose(`Model prompt executed (${res.backend_used}, ${res.elapsed_ms} ms).`);
  } catch (err) {
    outEl.textContent = `Execution failed: ${err}`;
    showErrorModal("Runtime Execution Error", err);
  } finally {
    btn.disabled = false;
  }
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