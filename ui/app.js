/* AURAForge Gamepad Suite - 60 FPS Frontend Engine */
let currentTab = 0;
let currentDs4Sub = 0;
let stickChartMode = "polar";
let lastPadSignature = "";
let lastEditTs = 0;
let conflictDismissed = false;
let dismissedTransportHint = "";
let settingsHydrated = false;
let latestState = null;
let pollInFlight = false;
let customTrigTimers = { L2: null, R2: null };

/* ---------- SVG CONTROLLER GENERATOR (LIVE MAP & GUIDED REMAPPER) ---------- */
const SVG_BUTTON_SPOTS = [
  { id: "L2", x: 95, y: 26, w: 52, h: 20, rx: 6, lbl: "L2" },
  { id: "R2", x: 313, y: 26, w: 52, h: 20, rx: 6, lbl: "R2" },
  { id: "L1", x: 90, y: 50, w: 62, h: 20, rx: 6, lbl: "L1" },
  { id: "R1", x: 308, y: 50, w: 62, h: 20, rx: 6, lbl: "R1" },
  { id: "D-Up", x: 103, y: 102, w: 24, h: 24, rx: 5, lbl: "U" },
  { id: "D-Down", x: 103, y: 150, w: 24, h: 24, rx: 5, lbl: "D" },
  { id: "D-Left", x: 79, y: 126, w: 24, h: 24, rx: 5, lbl: "L" },
  { id: "D-Right", x: 127, y: 126, w: 24, h: 24, rx: 5, lbl: "R" },
  { id: "Triangle", x: 332, y: 98, w: 28, h: 28, rx: 14, lbl: "\u25B3" },
  { id: "Circle", x: 360, y: 126, w: 28, h: 28, rx: 14, lbl: "\u25CB" },
  { id: "Cross", x: 332, y: 154, w: 28, h: 28, rx: 14, lbl: "\u2715" },
  { id: "Square", x: 304, y: 126, w: 28, h: 28, rx: 14, lbl: "\u25A1" },
  { id: "Share", x: 152, y: 84, w: 22, h: 16, rx: 5, lbl: "SH" },
  { id: "Options", x: 286, y: 84, w: 22, h: 16, rx: 5, lbl: "OP" },
  { id: "TouchClk", x: 180, y: 76, w: 100, h: 54, rx: 8, lbl: "TOUCH" },
  { id: "PS", x: 217, y: 170, w: 26, h: 20, rx: 8, lbl: "PS" },
  { id: "MicMute", x: 220, y: 196, w: 20, h: 12, rx: 4, lbl: "MIC" },
  { id: "L3", x: 155, y: 172, w: 40, h: 40, rx: 20, lbl: "L3" },
  { id: "R3", x: 265, y: 172, w: 40, h: 40, rx: 20, lbl: "R3" }
];

const LABEL_ALIAS = {
  "A": "Cross", "B": "Circle", "X": "Square", "Y": "Triangle",
  "LB": "L1", "RB": "R1", "Back": "Share", "Create": "Share",
  "Start": "Options", "Guide": "PS", "LS": "L3", "RS": "R3"
};

function buildControllerSVG(prefix, clickable) {
  const parts = [
    `<svg viewBox="0 0 460 255" width="100%" style="max-width:430px;height:auto">`,
    `<path d="M95,68 C58,72 34,115 28,178 C24,218 48,242 78,232 C104,222 122,198 148,198 L312,198 C338,198 356,222 382,232 C412,242 436,218 432,178 C426,115 402,72 365,68 Z" fill="#1e293b" stroke="#475569" stroke-width="2.5"/>`,
    `<rect id="${prefix}-ledbar" x="176" y="73" width="108" height="60" rx="10" fill="none" stroke="#38bdf8" stroke-width="2" opacity="0.75"/>`
  ];
  for (const b of SVG_BUTTON_SPOTS) {
    const cursor = clickable ? "cursor:pointer" : "";
    const clickAttr = clickable ? `onclick="selectRemapBtn('${b.id}')"` : "";
    parts.push(
      `<g ${clickAttr} style="${cursor}">`,
      `<rect id="${prefix}-btn-${b.id}" x="${b.x}" y="${b.y}" width="${b.w}" height="${b.h}" rx="${b.rx}" fill="#0f172a" stroke="#64748b" stroke-width="1.6"/>`,
      `<text x="${b.x + b.w / 2}" y="${b.y + b.h / 2 + 4}" text-anchor="middle" fill="#cbd5e1" font-size="10" font-weight="700">${b.lbl}</text>`,
      `</g>`
    );
  }
  if (!clickable) {
    parts.push(
      `<circle id="${prefix}-stick-l" cx="175" cy="192" r="10" fill="#38bdf8" opacity="0.85"/>`,
      `<circle id="${prefix}-stick-r" cx="285" cy="192" r="10" fill="#38bdf8" opacity="0.85"/>`,
      `<circle id="${prefix}-tp-f0" cx="230" cy="103" r="5" fill="#38bdf8" visibility="hidden"/>`,
      `<circle id="${prefix}-tp-f1" cx="230" cy="103" r="5" fill="#f472b6" visibility="hidden"/>`
    );
  }
  parts.push(`</svg>`);
  return parts.join("");
}

function getPressedSpotSet(s) {
  const pressedSet = new Set();
  for (const b of s.buttons) {
    if (b.pressed && b.label) pressedSet.add(LABEL_ALIAS[b.label] || b.label);
  }
  for (const h of s.hats) {
    if (h.hy === 1) pressedSet.add("D-Up");
    if (h.hy === -1) pressedSet.add("D-Down");
    if (h.hx === -1) pressedSet.add("D-Left");
    if (h.hx === 1) pressedSet.add("D-Right");
  }
  if (s.axes.length > 4 && s.axes[4].current > -0.4) pressedSet.add("L2");
  if (s.axes.length > 5 && s.axes[5].current > -0.4) pressedSet.add("R2");
  return pressedSet;
}

/* ---------- NAVIGATION, THEMES & ACTIONS ---------- */
function switchTab(idx) {
  currentTab = idx;
  document.querySelectorAll(".nav-btn").forEach(b => b.classList.toggle("active", parseInt(b.dataset.tab) === idx));
  document.querySelectorAll(".tab-pane").forEach((p, i) => p.classList.toggle("active", i === idx));
  if (idx === 5) refreshSystemInfo();
}

function switchDs4Sub(idx) {
  currentDs4Sub = idx;
  document.querySelectorAll(".subtab-btn").forEach(b => b.classList.toggle("active", parseInt(b.dataset.sub) === idx));
  document.querySelectorAll(".ds4-sub").forEach((p, i) => p.classList.toggle("hidden", i !== idx));
}

async function apiAction(action, value = null) {
  if (!window.pywebview || !window.pywebview.api) return;
  lastEditTs = Date.now();
  try {
    return await window.pywebview.api.run_action(action, value);
  } catch (e) {
    console.error(e);
  }
}

async function onSelectController(val) {
  if (!window.pywebview) return;
  lastPadSignature = "";
  await window.pywebview.api.select_controller(parseInt(val));
}

async function refreshControllers() {
  if (window.pywebview) await window.pywebview.api.refresh_controllers();
}

function onCustomColor(hex) {
  const r = parseInt(hex.slice(1, 3), 16);
  const g = parseInt(hex.slice(3, 5), 16);
  const b = parseInt(hex.slice(5, 7), 16);
  apiAction("custom_rgb", [r, g, b]);
}

function onCustomTrigger(side) {
  lastEditTs = Date.now();
  const sEl = document.getElementById(side === "L2" ? "rngL2Start" : "rngR2Start");
  const fEl = document.getElementById(side === "L2" ? "rngL2Force" : "rngR2Force");
  const vEl = document.getElementById(side === "L2" ? "valL2Custom" : "valR2Custom");
  if (!sEl || !fEl) return;
  const start = parseInt(sEl.value) || 0;
  const force = parseInt(fEl.value) || 0;
  if (vEl) vEl.textContent = `${start} / ${force}`;

  if (customTrigTimers[side]) clearTimeout(customTrigTimers[side]);
  customTrigTimers[side] = setTimeout(() => {
    apiAction("ps5_custom_trigger", { side, start, force });
  }, 40);
}

async function applyRecDeadzone() {
  await apiAction("apply_rec_deadzone");
  const btn = document.getElementById("btnApplyRecDz");
  if (btn) {
    const old = btn.textContent;
    btn.textContent = "Applied!";
    btn.classList.add("success");
    setTimeout(() => {
      btn.textContent = old;
      btn.classList.remove("success");
    }, 1200);
  }
}

function updateDs4Field(field, val) {
  lastEditTs = Date.now();
  const payload = {};
  payload[field] = val;
  apiAction("ds4_update_profile", payload);
}

function createNewProfile() {
  const inp = document.getElementById("newProfName");
  const name = (inp.value || "").trim() || "Custom Profile";
  inp.value = "";
  apiAction("ds4_new_profile", name);
}

function selectRemapBtn(btnId) {
  apiAction("ds4_select_btn", btnId);
}

function removeSingleRemap(btnId) {
  apiAction("ds4_remove_remap", btnId);
}

async function saveSetting(key, val) {
  lastEditTs = Date.now();
  if (!window.pywebview || !window.pywebview.api) return;
  const obj = {};
  obj[key] = val;
  await window.pywebview.api.update_settings(obj);
}

function applyTheme(theme, persist = true) {
  const clean = ["midnight", "cyber", "oled", "emerald"].includes(theme) ? theme : "midnight";
  document.documentElement.setAttribute("data-theme", clean);
  const qSel = document.getElementById("quickThemeSelect");
  const sSel = document.getElementById("setThemeSelect");
  if (qSel) qSel.value = clean;
  if (sSel) sSel.value = clean;
  if (persist) saveSetting("ui_theme", clean);
}

function setStickChartMode(mode, persist = true) {
  const clean = ["polar", "dual", "curve"].includes(mode) ? mode : "polar";
  stickChartMode = clean;
  const showPolar = clean === "polar" || clean === "dual";
  const showCurve = clean === "curve" || clean === "dual";

  const lp = document.getElementById("lsPolarWrap");
  const rp = document.getElementById("rsPolarWrap");
  const lc = document.getElementById("lsCurveWrap");
  const rc = document.getElementById("rsCurveWrap");
  if (lp) lp.classList.toggle("hidden", !showPolar);
  if (rp) rp.classList.toggle("hidden", !showPolar);
  if (lc) lc.classList.toggle("hidden", !showCurve);
  if (rc) rc.classList.toggle("hidden", !showCurve);

  const bp = document.getElementById("chartModePolar");
  const bd = document.getElementById("chartModeDual");
  const bc = document.getElementById("chartModeCurve");
  if (bp) bp.classList.toggle("active-choice", clean === "polar");
  if (bd) bd.classList.toggle("active-choice", clean === "dual");
  if (bc) bc.classList.toggle("active-choice", clean === "curve");

  const sel = document.getElementById("setChartModeSelect");
  if (sel) sel.value = clean;
  if (persist) saveSetting("stick_chart_mode", clean);
}

function applyCompactMode(enabled, persist = true) {
  document.body.classList.toggle("compact-mode", Boolean(enabled));
  const chk = document.getElementById("setCompactMode");
  if (chk) chk.checked = Boolean(enabled);
  if (persist) saveSetting("compact_mode", Boolean(enabled));
}

function applyUiScale(pct, persist = true) {
  const clean = Math.max(85, Math.min(130, parseInt(pct) || 100));
  document.documentElement.style.zoom = (clean / 100).toString();
  const sel = document.getElementById("setUiScale");
  if (sel) sel.value = String(clean);
  if (persist) saveSetting("ui_scale_pct", clean);
}

function hydrateSettingsOnce(st) {
  if (!st || settingsHydrated) return;
  settingsHydrated = true;
  applyTheme(st.ui_theme || "midnight", false);
  setStickChartMode(st.stick_chart_mode || "polar", false);
  applyCompactMode(Boolean(st.compact_mode), false);
  applyUiScale(st.ui_scale_pct || 100, false);
}

async function openReportsDir() {
  if (window.pywebview) await window.pywebview.api.open_reports_folder();
}

async function exportDebugLog() {
  if (!window.pywebview) return;
  const res = await window.pywebview.api.export_debug_log();
  document.getElementById("debugLogStatus").textContent = res.path ? `Saved: ${res.path}` : "Failed";
}

function dismissConflict() {
  conflictDismissed = true;
  document.getElementById("conflictBanner").classList.add("hidden");
}

function dismissTransportHint() {
  if (latestState && latestState.session) {
    dismissedTransportHint = latestState.session.transport_hint || "";
  }
  document.getElementById("transportBanner").classList.add("hidden");
}

function openSetupModal() {
  document.getElementById("setupModal").classList.remove("hidden");
  refreshSystemInfo();
}

async function finishFirstRun() {
  document.getElementById("setupModal").classList.add("hidden");
  if (window.pywebview) await window.pywebview.api.complete_first_run();
}

async function triggerDriverInstall(key) {
  if (!window.pywebview) return;
  const msgEl = document.getElementById("modalInstallMsg");
  if (msgEl) msgEl.textContent = `Launching ${key} installer...`;
  const res = await window.pywebview.api.install_driver(key);
  if (msgEl) msgEl.textContent = res.message || "";
  setTimeout(refreshSystemInfo, 2500);
}

/* ---------- SYSTEM & DRIVER INFO ---------- */
async function refreshSystemInfo() {
  if (!window.pywebview || !window.pywebview.api) return;
  const info = await window.pywebview.api.get_system_info();
  if (!info) return;

  hydrateSettingsOnce(info.settings);

  const spkSel = document.getElementById("setSpeakerDev");
  const spkOpts = ["Auto (Controller USB)", "System Default", ...(info.audio_outputs || [])];
  spkSel.innerHTML = spkOpts.map(o => `<option value="${escapeHtml(o)}">${escapeHtml(o)}</option>`).join("");
  spkSel.value = info.settings.preferred_speaker || "Auto (Controller USB)";

  const micSel = document.getElementById("setMicDev");
  const micOpts = ["Auto (Controller USB)", "System Default", ...(info.audio_inputs || [])];
  micSel.innerHTML = micOpts.map(o => `<option value="${escapeHtml(o)}">${escapeHtml(o)}</option>`).join("");
  micSel.value = info.settings.preferred_mic || "Auto (Controller USB)";

  const vigem = info.drivers.vigembus;
  const hh = info.drivers.hidhide;
  const wv2 = info.drivers.webview2;

  const cardsHtml = `
    <table>
      <tr><th>Component</th><th>Status</th><th>Action</th></tr>
      <tr>
        <td><b>ViGEmBus Virtual Gamepad Driver</b></td>
        <td><span class="pill ${vigem.installed && vigem.running ? 'pass' : 'warn'}">${escapeHtml(vigem.detail)}</span></td>
        <td><button class="btn sm primary" onclick="triggerDriverInstall('vigembus')">${vigem.installed ? 'Repair / Reinstall' : 'Install ViGEmBus (Admin)'}</button></td>
      </tr>
      <tr>
        <td><b>HidHide Double-Input Cloaking Driver</b></td>
        <td><span class="pill ${hh.installed ? 'pass' : ''}">${escapeHtml(hh.detail)}</span></td>
        <td><button class="btn sm" onclick="triggerDriverInstall('hidhide')">${hh.installed ? 'Reinstall HidHide' : 'Install HidHide (Optional)'}</button></td>
      </tr>
      <tr>
        <td><b>Microsoft Edge WebView2 UI Runtime</b></td>
        <td><span class="pill pass">${escapeHtml(wv2.detail)}</span></td>
        <td><span style="color:var(--text-muted);font-size:11.5px">Active</span></td>
      </tr>
    </table>`;
  document.getElementById("driverCardsContainer").innerHTML = cardsHtml;
  document.getElementById("modalDriverList").innerHTML = cardsHtml;

  if (!info.settings.first_run_completed && !vigem.installed) {
    document.getElementById("setupModal").classList.remove("hidden");
  }
}

/* ---------- HELPERS ---------- */
function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

function canSyncInputs() {
  const tag = document.activeElement ? document.activeElement.tagName : "";
  if (tag === "INPUT" || tag === "SELECT") return false;
  return (Date.now() - lastEditTs) > 380;
}

function setupHiDPICanvas(canvas, fluidWidth = false) {
  const dpr = window.devicePixelRatio || 1;
  const logicalW = parseInt(canvas.getAttribute("data-lw") || canvas.width);
  const logicalH = parseInt(canvas.getAttribute("data-lh") || canvas.height);
  if (!canvas.hasAttribute("data-lw")) {
    canvas.setAttribute("data-lw", logicalW);
    canvas.setAttribute("data-lh", logicalH);
    if (!fluidWidth) {
      canvas.style.width = logicalW + "px";
      canvas.style.height = logicalH + "px";
    }
  }
  if (canvas.width !== Math.round(logicalW * dpr) || canvas.height !== Math.round(logicalH * dpr)) {
    canvas.width = Math.round(logicalW * dpr);
    canvas.height = Math.round(logicalH * dpr);
  }
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { ctx, w: logicalW, h: logicalH };
}

/* ---------- STATIC DOM BUILDERS ON CONTROLLER CHANGE ---------- */
function rebuildControllerDOM(snap) {
  const s = snap.session;
  const c = snap.constants;

  document.getElementById("axesContainer").innerHTML = s.axes.map(a => `
    <div class="axis-row">
      <div><b>#${a.index} ${escapeHtml(a.label)}</b></div>
      <div id="ax-val-${a.index}" style="font-family:Consolas,monospace">+0.000</div>
      <div class="bar-track">
        <div class="bar-fill" id="ax-fill-${a.index}"></div>
        <div class="bar-needle" id="ax-ndl-${a.index}"></div>
      </div>
      <div id="ax-drf-${a.index}" style="font-size:11px;color:var(--text-muted)">Drf: 0.0%</div>
      <div><span class="pill" id="ax-st-${a.index}">PASS</span></div>
    </div>
  `).join("");

  document.getElementById("bitDepthContainer").innerHTML = s.axes.map(a => `
    <div class="axis-row" style="grid-template-columns:90px 140px 1fr 140px">
      <div><b>#${a.index} ${escapeHtml(a.label)}</b></div>
      <div id="bd-steps-${a.index}">0 steps</div>
      <div class="bar-track"><div class="bar-fill" id="bd-bar-${a.index}" style="left:0;width:0%"></div></div>
      <div id="bd-bits-${a.index}" style="text-align:right;font-family:Consolas,monospace">0.00-bit</div>
    </div>
  `).join("");

  document.getElementById("buttonsGrid").innerHTML = s.buttons.map(b => `
    <div class="pad-cell" id="bcell-${b.index}">
      <div class="b-name">${escapeHtml(b.display)}</div>
      <div class="b-meta" id="bmeta-${b.index}">Hits: 0 \u2022 Clean</div>
    </div>
  `).join("");

  document.getElementById("l2PresetBtns").innerHTML = c.ds5_triggers.map(m =>
    `<button class="btn sm" id="l2p-${m}" onclick="apiAction('ps5_l2','${m}')">${m}</button>`
  ).join("");
  document.getElementById("r2PresetBtns").innerHTML = c.ds5_triggers.map(m =>
    `<button class="btn sm" id="r2p-${m}" onclick="apiAction('ps5_r2','${m}')">${m}</button>`
  ).join("");

  const curveHtml = c.curves.map(x => `<option value="${x}">${x}</option>`).join("");
  document.getElementById("lsCurveSelect").innerHTML = curveHtml;
  document.getElementById("rsCurveSelect").innerHTML = curveHtml;
  document.getElementById("ds4GyroMode").innerHTML = c.gyro_modes.map(x => `<option value="${x}">${x}</option>`).join("");
  document.getElementById("ds4TouchMode").innerHTML = c.touch_modes.map(x => `<option value="${x}">${x}</option>`).join("");
  document.getElementById("ds4LedMode").innerHTML = c.lightbar_modes.map(x => `<option value="${x}">${x}</option>`).join("");

  document.getElementById("remapTargetsGrid").innerHTML = c.remap_targets.map(t =>
    `<button class="btn sm" data-target="${escapeHtml(t)}" onclick="apiAction('ds4_set_remap', '${escapeHtml(t)}')">${escapeHtml(t)}</button>`
  ).join("");
}

/* ---------- 60 FPS RENDERERS ---------- */
function renderLiveSVG(s) {
  const pressedSet = getPressedSpotSet(s);
  for (const spot of SVG_BUTTON_SPOTS) {
    const el = document.getElementById(`live-btn-${spot.id}`);
    if (el) {
      const act = pressedSet.has(spot.id);
      el.setAttribute("fill", act ? "#2563eb" : "#0f172a");
      el.setAttribute("stroke", act ? "#7dd3fc" : "#64748b");
    }
  }
  const rgb = s.ps5.custom_rgb || [0, 80, 255];
  const led = document.getElementById("live-ledbar");
  if (led) led.setAttribute("stroke", `rgb(${rgb[0]},${rgb[1]},${rgb[2]})`);

  if (s.sticks.length >= 1) {
    const sl = document.getElementById("live-stick-l");
    if (sl) {
      sl.setAttribute("cx", (175 + s.sticks[0].x * 14).toFixed(1));
      sl.setAttribute("cy", (192 + s.sticks[0].y * 14).toFixed(1));
    }
  }
  if (s.sticks.length >= 2) {
    const sr = document.getElementById("live-stick-r");
    if (sr) {
      sr.setAttribute("cx", (285 + s.sticks[1].x * 14).toFixed(1));
      sr.setAttribute("cy", (192 + s.sticks[1].y * 14).toFixed(1));
    }
  }

  for (let fid = 0; fid < 2; fid++) {
    const dot = document.getElementById(`live-tp-f${fid}`);
    const f = s.touchpad.fingers.find(x => x.id === fid);
    if (dot) {
      if (f) {
        dot.setAttribute("visibility", "visible");
        dot.setAttribute("cx", (184 + f.x * 92).toFixed(1));
        dot.setAttribute("cy", (80 + f.y * 46).toFixed(1));
      } else {
        dot.setAttribute("visibility", "hidden");
      }
    }
  }
}

function drawStickCanvas(canvasId, stick, badgeId, coordId) {
  const canvas = document.getElementById(canvasId);
  if (!canvas) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas);
  ctx.clearRect(0, 0, w, h);
  const cx = w / 2, cy = h / 2, rUnit = 78;

  ctx.strokeStyle = "rgba(148, 163, 184, 0.16)";
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(12, cy); ctx.lineTo(w - 12, cy);
  ctx.moveTo(cx, 12); ctx.lineTo(cx, h - 12);
  ctx.stroke();

  ctx.setLineDash([4, 4]);
  ctx.strokeStyle = "#475569";
  ctx.beginPath(); ctx.arc(cx, cy, rUnit, 0, Math.PI * 2); ctx.stroke();
  ctx.setLineDash([]);

  if (!stick) return;

  const pts = [];
  stick.bins.forEach((val, idx) => {
    if (val > 0) {
      const rad = (idx * 10) * Math.PI / 180;
      const rr = Math.min(1.25, val) * rUnit;
      pts.push([cx + Math.cos(rad) * rr, cy + Math.sin(rad) * rr]);
    }
  });
  if (pts.length >= 3) {
    ctx.fillStyle = "rgba(56, 189, 248, 0.22)";
    ctx.strokeStyle = "#38bdf8";
    ctx.lineWidth = 1.8;
    ctx.beginPath();
    pts.forEach(([px, py], i) => i === 0 ? ctx.moveTo(px, py) : ctx.lineTo(px, py));
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
  }

  ctx.fillStyle = "rgba(56, 189, 248, 0.65)";
  for (const [tx, ty] of stick.trace) {
    ctx.fillRect(cx + tx * rUnit - 1, cy + ty * rUnit - 1, 2, 2);
  }

  const lx = cx + stick.x * rUnit, ly = cy + stick.y * rUnit;
  ctx.fillStyle = "#facc15";
  ctx.beginPath(); ctx.arc(lx, ly, 5.5, 0, Math.PI * 2); ctx.fill();

  const bEl = document.getElementById(badgeId);
  if (bEl) {
    bEl.textContent = stick.err_pct !== null ? `Err: ${stick.err_pct.toFixed(1)}%` : `${stick.sectors}/36`;
    bEl.className = "pill " + (stick.err_pct !== null ? (stick.err_pct < 12 ? "pass" : "warn") : "");
  }
  const cEl = document.getElementById(coordId);
  if (cEl) cEl.textContent = `X: ${stick.x >= 0 ? '+' : ''}${stick.x.toFixed(3)} \u2022 Y: ${stick.y >= 0 ? '+' : ''}${stick.y.toFixed(3)}`;
}

function drawDriftSparkline(history) {
  const canvas = document.getElementById("driftSparkCanvas");
  if (!canvas) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas, true);
  ctx.clearRect(0, 0, w, h);

  const midY = h / 2;
  ctx.strokeStyle = "rgba(148, 163, 184, 0.2)";
  ctx.lineWidth = 1;
  ctx.beginPath(); ctx.moveTo(6, midY); ctx.lineTo(w - 6, midY); ctx.stroke();

  if (!history || history.length < 2) return;

  // Dynamic zoom around resting center (default +-0.12 = +-12%, expands up to +-1.0 on deflection)
  let peakAbs = 0.01;
  for (const pt of history) {
    for (let c = 0; c < 4; c++) peakAbs = Math.max(peakAbs, Math.abs(pt[c] || 0));
  }
  const scaleMax = Math.max(0.10, Math.min(1.0, peakAbs * 1.25));
  const colors = ["#38bdf8", "#60a5fa", "#facc15", "#f472b6"];

  for (let ch = 0; ch < 4; ch++) {
    ctx.strokeStyle = colors[ch];
    ctx.lineWidth = 1.4;
    ctx.beginPath();
    for (let i = 0; i < history.length; i++) {
      const x = 6 + (i / Math.max(1, history.length - 1)) * (w - 12);
      const norm = Math.max(-1, Math.min(1, (history[i][ch] || 0) / scaleMax));
      const y = midY - norm * (midY - 6);
      i === 0 ? ctx.moveTo(x, y) : ctx.lineTo(x, y);
    }
    ctx.stroke();
  }

  const metaEl = document.getElementById("driftSparkMeta");
  if (metaEl) {
    metaEl.textContent = `Scale: \u00B1${(scaleMax * 100).toFixed(0)}% \u2022 Peak Offset: ${(peakAbs * 100).toFixed(2)}%`;
  }
}

function drawTouchpadCanvas(tp) {
  const canvas = document.getElementById("touchpadCanvas");
  if (!canvas) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas, true);
  ctx.clearRect(0, 0, w, h);

  const hw = w / 2, hh = h / 2;
  const quads = [["TL", 0, 0], ["TR", hw, 0], ["BL", 0, hh], ["BR", hw, hh]];
  for (const [q, qx, qy] of quads) {
    const hit = tp.quadrants.includes(q);
    ctx.fillStyle = hit ? "rgba(22, 163, 74, 0.25)" : "#0f172a";
    ctx.fillRect(qx + 2, qy + 2, hw - 4, hh - 4);
    ctx.fillStyle = "#64748b";
    ctx.font = "11px Segoe UI";
    ctx.fillText(q, qx + 10, qy + 18);
  }

  for (const [tx, ty, fid] of tp.trail) {
    ctx.fillStyle = fid === 0 ? "#38bdf8" : "#f472b6";
    ctx.beginPath(); ctx.arc(tx * (w - 12) + 6, ty * (h - 12) + 6, 2.2, 0, Math.PI * 2); ctx.fill();
  }
  for (const f of tp.fingers) {
    ctx.fillStyle = f.id === 0 ? "#38bdf8" : "#f472b6";
    ctx.beginPath(); ctx.arc(f.x * (w - 12) + 6, f.y * (h - 12) + 6, 7.5, 0, Math.PI * 2); ctx.fill();
  }

  document.getElementById("tpBadge").textContent = `${tp.quadrants.length}/4 Corners \u2022 ${tp.max_fingers}F`;
  document.getElementById("tpBadge").className = "pill " + (tp.quadrants.length === 4 ? "pass" : "");
  document.getElementById("tpMetaText").textContent =
    `Span: ${tp.span_x}% \u00D7 ${tp.span_y}% \u2022 Touch Downs: ${tp.downs} \u2022 Motion Packets: ${tp.moves}`;
}

function drawHorizonCanvas(m) {
  const canvas = document.getElementById("horizonCanvas");
  if (!canvas) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas);
  ctx.clearRect(0, 0, w, h);
  const cx = w / 2, cy = h / 2, r = 82;

  ctx.save();
  ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2); ctx.clip();
  ctx.translate(cx, cy);
  ctx.rotate((m.roll * Math.PI) / 180);
  const py = Math.max(-r, Math.min(r, m.pitch * 1.4));

  ctx.fillStyle = "#0c4a6e";
  ctx.fillRect(-r * 2, -r * 2, r * 4, r * 2 + py);
  ctx.fillStyle = "#1e293b";
  ctx.fillRect(-r * 2, py, r * 4, r * 2);

  ctx.strokeStyle = "#38bdf8";
  ctx.lineWidth = 2.5;
  ctx.beginPath(); ctx.moveTo(-r, py); ctx.lineTo(r, py); ctx.stroke();
  ctx.restore();

  ctx.strokeStyle = "#475569";
  ctx.lineWidth = 2;
  ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2); ctx.stroke();
  ctx.fillStyle = "#facc15";
  ctx.beginPath(); ctx.arc(cx, cy, 4, 0, Math.PI * 2); ctx.fill();
}

function drawPollingCanvas(intervals) {
  const canvas = document.getElementById("pollingCanvas");
  if (!canvas) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas, true);
  ctx.clearRect(0, 0, w, h);
  if (!intervals || intervals.length < 3) {
    ctx.fillStyle = "#64748b";
    ctx.font = "12px Segoe UI";
    ctx.fillText("Waiting for HID/stick interval packets...", 18, h / 2);
    return;
  }
  const maxV = Math.max(10, Math.min(30, Math.max(...intervals)));
  const bw = Math.max(2, (w - 16) / intervals.length);
  intervals.forEach((dt, i) => {
    const bh = Math.min(h - 16, (dt / maxV) * (h - 18));
    ctx.fillStyle = dt > 12 ? "#ef4444" : (dt > 6.5 ? "#f59e0b" : "#38bdf8");
    ctx.fillRect(8 + i * bw, h - 8 - bh, Math.max(1.5, bw - 0.8), bh);
  });
}

/* ---------- TASK 4: 360-DEGREE CIRCULAR POLAR STICK RADAR ---------- */
function drawPolarRadarCanvas(canvasId, readoutId, rawX, rawY, outX, outY, dz, antiDz, maxZ, curveName) {
  const canvas = document.getElementById(canvasId);
  if (!canvas) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas);
  ctx.clearRect(0, 0, w, h);

  const cx = w / 2;
  const cy = h / 2;
  const rUnit = 88;

  // 1) Concentric radial grid (0.2, 0.4, 0.6, 0.8, 1.0)
  ctx.lineWidth = 1;
  for (const ring of [0.2, 0.4, 0.6, 0.8, 1.0]) {
    ctx.strokeStyle = ring === 1.0 ? "rgba(148, 163, 184, 0.45)" : "rgba(148, 163, 184, 0.14)";
    ctx.beginPath();
    ctx.arc(cx, cy, ring * rUnit, 0, Math.PI * 2);
    ctx.stroke();
  }

  // 2) 30-degree radial spokes + degree markers (0..330 deg)
  ctx.font = "10px Consolas, monospace";
  ctx.fillStyle = "#64748b";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  for (let deg = 0; deg < 360; deg += 30) {
    const rad = (deg * Math.PI) / 180;
    ctx.strokeStyle = (deg % 90 === 0) ? "rgba(148, 163, 184, 0.28)" : "rgba(148, 163, 184, 0.10)";
    ctx.beginPath();
    ctx.moveTo(cx, cy);
    ctx.lineTo(cx + Math.cos(rad) * rUnit, cy + Math.sin(rad) * rUnit);
    ctx.stroke();

    const lblR = rUnit + 16;
    ctx.fillText(`${deg}\u00B0`, cx + Math.cos(rad) * lblR, cy + Math.sin(rad) * lblR);
  }

  // 3) Outer Max-Zone boundary ring
  if (maxZ < 0.999) {
    ctx.strokeStyle = "rgba(56, 189, 248, 0.55)";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.arc(cx, cy, maxZ * rUnit, 0, Math.PI * 2);
    ctx.stroke();
  }

  // 4) Anti-Deadzone ring (purple dashed)
  if (antiDz > 0.005) {
    ctx.save();
    ctx.setLineDash([4, 3]);
    ctx.strokeStyle = "#a855f7";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.arc(cx, cy, antiDz * rUnit, 0, Math.PI * 2);
    ctx.stroke();
    ctx.restore();
  }

  // 5) Inner Deadzone shaded amber ring
  if (dz > 0.005) {
    ctx.fillStyle = "rgba(245, 158, 11, 0.22)";
    ctx.strokeStyle = "#f59e0b";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.arc(cx, cy, dz * rUnit, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
  }

  // 6) Raw Input vector & cyan dot
  const rawClampedX = Math.max(-1.15, Math.min(1.15, rawX));
  const rawClampedY = Math.max(-1.15, Math.min(1.15, rawY));
  const rxPx = cx + rawClampedX * rUnit;
  const ryPx = cy + rawClampedY * rUnit;

  ctx.strokeStyle = "rgba(56, 189, 248, 0.45)";
  ctx.lineWidth = 1.4;
  ctx.beginPath(); ctx.moveTo(cx, cy); ctx.lineTo(rxPx, ryPx); ctx.stroke();

  ctx.fillStyle = "#38bdf8";
  ctx.beginPath(); ctx.arc(rxPx, ryPx, 4.5, 0, Math.PI * 2); ctx.fill();

  // 7) Shaped Virtual Output vector & gold dot
  const oxPx = cx + outX * rUnit;
  const oyPx = cy + outY * rUnit;
  ctx.strokeStyle = "#facc15";
  ctx.lineWidth = 2.4;
  ctx.beginPath(); ctx.moveTo(cx, cy); ctx.lineTo(oxPx, oyPx); ctx.stroke();

  ctx.fillStyle = "#facc15";
  ctx.beginPath(); ctx.arc(oxPx, oyPx, 5.5, 0, Math.PI * 2); ctx.fill();

  // 8) Live Readout Footer
  const rawR = Math.hypot(rawX, rawY);
  const outR = Math.hypot(outX, outY);
  const degVal = rawR > 0.015 ? ((Math.atan2(rawY, rawX) * 180 / Math.PI) + 360) % 360 : 0;
  const rEl = document.getElementById(readoutId);
  if (rEl) {
    rEl.textContent = `Angle: ${degVal.toFixed(0)}\u00B0 | Raw R: ${rawR.toFixed(3)} | Shaped R: ${outR.toFixed(3)} | ${curveName}`;
  }
}

function drawCurveCanvas(canvasId, pts, dz, maxZ, rawX, rawY, outX, outY) {
  const canvas = document.getElementById(canvasId);
  if (!canvas || !pts) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas);
  ctx.clearRect(0, 0, w, h);
  const pad = 20, gw = w - pad * 2, gh = h - pad * 2;

  ctx.fillStyle = "rgba(245, 158, 11, 0.18)";
  ctx.fillRect(pad, pad, gw * dz, gh);

  ctx.setLineDash([4, 4]);
  ctx.strokeStyle = "#334155";
  ctx.beginPath(); ctx.moveTo(pad, pad + gh); ctx.lineTo(pad + gw, pad); ctx.stroke();
  ctx.setLineDash([]);

  ctx.strokeStyle = "#38bdf8";
  ctx.lineWidth = 2.2;
  ctx.beginPath();
  pts.forEach(([x, y], i) => {
    const px = pad + x * gw, py = pad + gh - y * gh;
    i === 0 ? ctx.moveTo(px, py) : ctx.lineTo(px, py);
  });
  ctx.stroke();

  const inR = Math.min(1, Math.hypot(rawX, rawY));
  const outR = Math.min(1, Math.hypot(outX, outY));
  ctx.fillStyle = "#facc15";
  ctx.beginPath(); ctx.arc(pad + inR * gw, pad + gh - outR * gh, 5, 0, Math.PI * 2); ctx.fill();
}

/* ---------- MAIN STATE UPDATE LOOP ---------- */
function renderState(snap) {
  latestState = snap;
  hydrateSettingsOnce(snap.settings);

  // Sidebar footer
  const s = snap.session;
  document.getElementById("sbHid").textContent = (s && s.direct_hid)
    ? `Active (${s.bus})`
    : (snap.system.has_hidapi ? "Standby" : "Missing");
  document.getElementById("sbVigem").textContent = snap.system.vigembus_installed
    ? (snap.system.vigembus_running ? "Running" : "Stopped")
    : "Not Installed";
  document.getElementById("sbHidHide").textContent = snap.system.hidhide_available ? "Ready" : "Optional";

  // Conflict banner
  if (snap.system.conflicts && snap.system.conflicts.length > 0 && !conflictDismissed) {
    document.getElementById("conflictBanner").classList.remove("hidden");
    document.getElementById("conflictText").textContent =
      `Conflicting software running (${snap.system.conflicts.join(", ")}). Close them if Adaptive Triggers or Rumble are blocked.`;
  } else {
    document.getElementById("conflictBanner").classList.add("hidden");
  }

  // Controller dropdown
  const padSel = document.getElementById("padSelect");
  const listSig = (snap.controller_list || []).join("|");
  if (padSel.getAttribute("data-sig") !== listSig && canSyncInputs()) {
    padSel.setAttribute("data-sig", listSig);
    padSel.innerHTML = snap.controller_count > 0
      ? snap.controller_list.map((nm, i) => `<option value="${i}">${escapeHtml(nm)}</option>`).join("")
      : `<option value="0">Waiting for controller...</option>`;
    padSel.value = String(snap.active_idx);
  }

  if (!snap.connected || !s) {
    document.getElementById("emptyState").classList.remove("hidden");
    document.getElementById("connectedViews").classList.add("hidden");
    document.getElementById("transportBanner").classList.add("hidden");
    document.getElementById("statusBanner").classList.add("hidden");
    return;
  }

  document.getElementById("emptyState").classList.add("hidden");
  document.getElementById("connectedViews").classList.remove("hidden");

  const sig = `${s.guid}_${s.axes.length}_${s.buttons.length}`;
  if (sig !== lastPadSignature) {
    lastPadSignature = sig;
    rebuildControllerDOM(snap);
  }

  // Transport diagnostic hint banner (Task 1)
  const tb = document.getElementById("transportBanner");
  if (s.transport_hint && s.transport_hint !== dismissedTransportHint) {
    tb.classList.remove("hidden");
    document.getElementById("transportText").textContent = s.transport_hint;
  } else {
    tb.classList.add("hidden");
  }

  // Top badges
  const busEl = document.getElementById("badgeBus");
  busEl.textContent = `${s.family} \u2022 ${s.bus}`;
  busEl.className = "pill " + (s.bus === "USB" ? "pass" : "info");
  document.getElementById("badgeBoard").textContent = s.board_revision !== "N/A" ? s.board_revision : s.vid_pid;
  document.getElementById("badgePower").textContent = `Bat: ${s.power}`;
  const hzVal = s.polling.avg_hz > 0 ? `${s.polling.avg_hz.toFixed(0)} Hz` : (s.polling.peak_hz > 0 ? `${s.polling.peak_hz.toFixed(0)} Hz` : "Idle");
  document.getElementById("badgePoll").textContent = `Poll: ${hzVal}`;
  const rBadge = document.getElementById("badgeRumble");
  rBadge.textContent = `Rumble: ${s.rumble_short}`;
  rBadge.className = "pill " + (s.rumble_code === "SUPPORTED_FELT" ? "pass" : (s.rumble_code === "NO_RESPONSE" ? "fail" : ""));

  // Dynamic Status Banner
  const sb = document.getElementById("statusBanner");
  const bTitle = document.getElementById("bannerTitle");
  const bSub = document.getElementById("bannerSub");
  const bAct = document.getElementById("bannerActions");

  if (s.auto.active) {
    sb.className = "banner auto";
    bTitle.textContent = `${s.auto.mode} [${s.auto.step_num}/${s.auto.total_steps}] \u2014 ${s.auto.stage_title}`;
    bSub.textContent = s.auto.prompt;
    let btns = `<button class="btn sm danger" onclick="apiAction('stop_auto')">Stop (Esc)</button>`;
    if (s.auto.stage_id === "RUMBLE_CONFIRM") {
      btns = `<button class="btn sm success" onclick="apiAction('rumble_yes')">YES Felt It</button>
              <button class="btn sm warn" onclick="apiAction('rumble_no')">NO Vibe</button>
              <button class="btn sm primary" onclick="apiAction('rumble')">Pulse Again</button>` + btns;
    } else if (!["IDLE_CHECK", "CALIB_DRIFT", "LED_CYCLE", "RUMBLE_SWEEP"].includes(s.auto.stage_id)) {
      btns = `<button class="btn sm" onclick="apiAction('skip_auto')">Skip</button>
              <button class="btn sm danger" onclick="apiAction('fail_auto')">Mark Broken</button>` + btns;
    }
    if (bAct.getAttribute("data-stage") !== s.auto.stage_id) {
      bAct.setAttribute("data-stage", s.auto.stage_id);
      bAct.innerHTML = btns;
    }
  } else if (s.rumble_code === "AWAITING_CONFIRM") {
    sb.className = "banner warn";
    bTitle.textContent = "Physical Rumble Confirmation";
    bSub.textContent = "Did the controller vibrate? Click YES or NO (or press Cross / Circle on controller).";
    if (bAct.getAttribute("data-stage") !== "MANUAL_RUMBLE") {
      bAct.setAttribute("data-stage", "MANUAL_RUMBLE");
      bAct.innerHTML = `<button class="btn sm success" onclick="apiAction('rumble_yes')">YES Felt It</button>
                        <button class="btn sm danger" onclick="apiAction('rumble_no')">NO Vibe</button>
                        <button class="btn sm primary" onclick="apiAction('rumble')">Pulse Again</button>`;
    }
  } else if (s.calibrating) {
    sb.className = "banner warn";
    bTitle.textContent = `HANDS OFF CONTROLLER! Calibrating... (${s.calib_remaining}s)`;
    bSub.textContent = "Measuring resting stick drift, trigger bleed, and 6-axis gyroscope noise floor.";
    bAct.setAttribute("data-stage", "CALIB");
    bAct.innerHTML = "";
  } else {
    sb.classList.add("hidden");
  }

  // Render active tab only for maximum 60 FPS performance
  if (currentTab === 0) {
    document.getElementById("diagDeadzoneRec").textContent = `Rec DZ: ${s.recommended_deadzone_pct}%`;
    renderLiveSVG(s);
    drawStickCanvas("lsCircCanvas", s.sticks[0], "lsCircBadge", "lsCoordText");
    drawStickCanvas("rsCircCanvas", s.sticks[1], "rsCircBadge", "rsCoordText");
    drawDriftSparkline(s.drift_sparkline);
    drawTouchpadCanvas(s.touchpad);

    for (const a of s.axes) {
      const vEl = document.getElementById(`ax-val-${a.index}`);
      const fEl = document.getElementById(`ax-fill-${a.index}`);
      const nEl = document.getElementById(`ax-ndl-${a.index}`);
      const dEl = document.getElementById(`ax-drf-${a.index}`);
      const sEl = document.getElementById(`ax-st-${a.index}`);
      if (!vEl) continue;
      vEl.textContent = (a.current >= 0 ? "+" : "") + a.current.toFixed(3);
      const x1 = ((a.min_val + 1) / 2) * 100;
      const x2 = ((a.max_val + 1) / 2) * 100;
      fEl.style.left = `${x1}%`;
      fEl.style.width = `${Math.max(1, x2 - x1)}%`;
      fEl.className = "bar-fill" + (a.full_hit ? " full" : "");
      nEl.style.left = `${((a.current + 1) / 2) * 100}%`;
      dEl.textContent = `Drf: ${a.drift_pct.toFixed(1)}%`;
      sEl.textContent = a.status;
      sEl.className = "pill " + a.status.toLowerCase();
    }

    const testedCnt = s.buttons.filter(b => b.count > 0).length;
    document.getElementById("btnCardTitle").textContent =
      `Digital Buttons & Mechanical Switch Chatter (${testedCnt}/${s.buttons.length} Tested)`;

    for (const b of s.buttons) {
      const cell = document.getElementById(`bcell-${b.index}`);
      const meta = document.getElementById(`bmeta-${b.index}`);
      if (!cell) continue;
      let cls = "pad-cell";
      if (b.pressed) cls += " pressed";
      else if (b.stuck || b.dead || b.chatter >= 2) cls += " fail";
      else if (b.chatter === 1) cls += " warn";
      else if (b.count > 0) cls += " tested";
      cell.className = cls;
      meta.textContent = `Hits: ${b.count} \u2022 ` + (b.chatter > 0 ? `Chat:${b.chatter} (${b.fastest_gap})` : b.fastest_gap);
    }
  } else if (currentTab === 1) {
    const m = s.motion;
    document.getElementById("imuSourceBadge").textContent = m.source;
    drawHorizonCanvas(m);
    document.getElementById("imuStatsList").innerHTML = `
      <div><b>Gyro (rad/s):</b> X=${m.gx} &nbsp; Y=${m.gy} &nbsp; Z=${m.gz}</div>
      <div><b>Accel (m/s\u00B2):</b> X=${m.ax} &nbsp; Y=${m.ay} &nbsp; Z=${m.az}</div>
      <div><b>Attitude:</b> Pitch=${m.pitch}\u00B0 &nbsp;|&nbsp; Roll=${m.roll}\u00B0</div>
      <div><b>Rest Drift:</b> ${m.drift_dps} deg/s &nbsp;|&nbsp; <b>Peak:</b> ${m.peak_dps} deg/s</div>
      <div><b>Sensor Grade:</b> <span class="pill ${m.status.toLowerCase()}">${m.status}</span></div>`;

    const p = s.polling;
    document.getElementById("pollHzBig").textContent = `${p.avg_hz || p.peak_hz} Hz`;
    document.getElementById("kpiAvgHz").textContent = `${p.avg_hz} Hz`;
    document.getElementById("kpiPeakHz").textContent = `${p.peak_hz} Hz`;
    document.getElementById("kpiJitter").textContent = `${p.mean_ms} / \u00B1${p.jitter_ms} ms`;
    document.getElementById("kpiOutliers").textContent = String(p.outliers);
    drawPollingCanvas(p.intervals);

    for (const a of s.axes) {
      const st = document.getElementById(`bd-steps-${a.index}`);
      const br = document.getElementById(`bd-bar-${a.index}`);
      const bt = document.getElementById(`bd-bits-${a.index}`);
      if (!st) continue;
      st.textContent = `${a.unique_steps} unique steps`;
      br.style.width = `${Math.min(100, (a.bits / 11) * 100)}%`;
      bt.textContent = `${a.bits.toFixed(2)}-bit (${a.span_pct.toFixed(0)}%)`;
    }
  } else if (currentTab === 2) {
    document.getElementById("ps5TrigStatus").textContent = s.ps5.trigger_status;
    snap.constants.ds5_triggers.forEach(m => {
      const lb = document.getElementById(`l2p-${m}`);
      const rb = document.getElementById(`r2p-${m}`);
      if (lb) lb.classList.toggle("active-choice", s.ps5.l2_effect === m);
      if (rb) rb.classList.toggle("active-choice", s.ps5.r2_effect === m);
    });

    if (canSyncInputs() && s.ps5.l2_custom && s.ps5.r2_custom) {
      document.getElementById("rngL2Start").value = s.ps5.l2_custom[0];
      document.getElementById("rngL2Force").value = s.ps5.l2_custom[1];
      document.getElementById("valL2Custom").textContent = `${s.ps5.l2_custom[0]} / ${s.ps5.l2_custom[1]}`;
      document.getElementById("rngR2Start").value = s.ps5.r2_custom[0];
      document.getElementById("rngR2Force").value = s.ps5.r2_custom[1];
      document.getElementById("valR2Custom").textContent = `${s.ps5.r2_custom[0]} / ${s.ps5.r2_custom[1]}`;
    }

    const l2p = s.axes.length > 4 ? Math.round(((s.axes[4].current + 1) / 2) * 100) : 0;
    const r2p = s.axes.length > 5 ? Math.round(((s.axes[5].current + 1) / 2) * 100) : 0;
    document.getElementById("ps5L2Bar").style.width = `${l2p}%`;
    document.getElementById("ps5L2Pct").textContent = `${l2p}%`;
    document.getElementById("ps5R2Bar").style.width = `${r2p}%`;
    document.getElementById("ps5R2Pct").textContent = `${r2p}%`;

    document.querySelectorAll("#playerLedBtns button").forEach((b, idx) => {
      b.classList.toggle("active-choice", s.ps5.player_leds === idx);
    });
    document.querySelectorAll("#micLedBtns button").forEach((b, idx) => {
      b.classList.toggle("active-choice", s.ps5.mic_led === idx);
    });

    const mb = document.getElementById("hwMicBtnBadge");
    mb.textContent = s.ps5.hw_mic_muted ? "HW MicMute: PRESSED" : "HW MicMute: Released";
    mb.className = "pill " + (s.ps5.hw_mic_muted ? "warn" : "");

    const ab = document.getElementById("authBadge");
    ab.textContent = s.auth_status;
    ab.className = "pill " + s.auth_status.toLowerCase();

    const inspSig = `${s.auth_verdict}_${s.board_revision}_${s.bus}_${s.firmware}_${s.serial}`;
    const inspTbl = document.getElementById("inspectorTable");
    if (inspTbl.getAttribute("data-sig") !== inspSig) {
      inspTbl.setAttribute("data-sig", inspSig);
      inspTbl.innerHTML = `
        <tr><td><b>Verdict</b></td><td>${escapeHtml(s.auth_verdict)}</td></tr>
        <tr><td><b>Board Revision</b></td><td>${escapeHtml(s.board_revision)} &nbsp;(${escapeHtml(s.bus)})</td></tr>
        <tr><td><b>VID : PID</b></td><td>${escapeHtml(s.vid_pid)}</td></tr>
        <tr><td><b>Firmware</b></td><td>${escapeHtml(s.firmware)} ${s.fw_build_date ? '(' + escapeHtml(s.fw_build_date) + ')' : ''}</td></tr>
        <tr><td><b>Serial / MAC</b></td><td>${escapeHtml(s.serial)}</td></tr>
        <tr><td><b>HID Transport</b></td><td>${escapeHtml(s.hid_status)}</td></tr>`;
    }

    const au = snap.audio;
    document.getElementById("audioBusNotice").textContent = s.bus === "BT"
      ? "Bluetooth 0x31 Haptics Ready (USB Audio Idle)"
      : "USB 0x02 + 48kHz Audio Ready";
    if (s.wireless_haptic_status) {
      document.getElementById("wirelessHapticStatus").textContent = s.wireless_haptic_status;
    }
    document.getElementById("speakerStatusText").textContent = au.speaker_status;
    const mBtn = document.getElementById("micToggleBtn");
    mBtn.textContent = au.mic_running ? "Stop Mic Meter" : "Start Live Mic Meter";
    mBtn.className = "btn " + (au.mic_running ? "danger" : "success");
    document.getElementById("micStatusText").textContent = `${au.mic_device} ${au.mic_format ? '(' + au.mic_format + ')' : ''}`;
    document.getElementById("micLevelBar").style.width = `${Math.round(au.mic_level * 100)}%`;
  } else if (currentTab === 3) {
    const tm = document.getElementById("btnTouchMouse");
    tm.textContent = s.tools.touch_mouse ? "Enabled (M)" : "Disabled (M)";
    tm.className = "btn sm " + (s.tools.touch_mouse ? "success" : "");
    document.getElementById("valTouchSens").textContent = `${s.tools.touch_sens.toFixed(1)}x`;
    if (canSyncInputs()) document.getElementById("rngTouchSens").value = s.tools.touch_sens;

    const th = document.getElementById("btnTrigHaptics");
    th.textContent = s.tools.trigger_haptics ? "Enabled" : "Disabled";
    th.className = "btn sm " + (s.tools.trigger_haptics ? "success" : "");
    document.getElementById("hapModeBalanced").classList.toggle("active-choice", s.tools.haptics_mode === "Balanced");
    document.getElementById("hapModeSplit").classList.toggle("active-choice", s.tools.haptics_mode === "Split");

    const hist = snap.qc_history || [];
    const qcWrap = document.getElementById("qcHistoryWrap");
    const qcSig = JSON.stringify(hist);
    if (qcWrap.getAttribute("data-sig") !== qcSig) {
      qcWrap.setAttribute("data-sig", qcSig);
      qcWrap.innerHTML = hist.length === 0
        ? `<p style="color:var(--text-muted)">No QC runs saved for this controller yet. Click <b>Export Report</b> to record Baseline #1.</p>`
        : `<table><tr><th>Timestamp</th><th>Mode</th><th>Verdict</th><th>Max Drift</th><th>Rec DZ</th><th>L-Circ</th><th>R-Circ</th><th>Avg Hz</th><th>Buttons</th></tr>` +
          hist.slice().reverse().map(h => `<tr>
            <td>${escapeHtml(h.timestamp)}</td><td>${escapeHtml(h.mode)}</td>
            <td><span class="pill ${String(h.verdict).toLowerCase()}">${escapeHtml(h.verdict)}</span></td>
            <td>${Number(h.max_drift_pct).toFixed(2)}%</td><td>${h.deadzone_pct}%</td>
            <td>${h.left_circ_err != null ? h.left_circ_err + '%' : 'N/A'}</td>
            <td>${h.right_circ_err != null ? h.right_circ_err + '%' : 'N/A'}</td>
            <td>${h.avg_hz} Hz</td><td>${escapeHtml(h.buttons)}</td></tr>`).join("") + `</table>`;
    }
  } else if (currentTab === 4) {
    const d = s.ds4;
    const p = d.profile;

    const wb = document.getElementById("ds4WirelessBadge");
    wb.textContent = s.bus === "BT" ? "Wireless Bluetooth 0x31 Active" : `Wired ${s.bus} Active`;
    wb.className = "pill " + (s.bus === "BT" ? "info" : "pass");

    const vigemOk = snap.system.vigembus_installed && snap.system.vigembus_running;
    document.getElementById("ds4VigemInstallWrap").classList.toggle("hidden", vigemOk);

    const runB = document.getElementById("ds4RunBadge");
    runB.textContent = d.output_type;
    runB.className = "pill " + (d.active ? "pass" : "");
    const stBtn = document.getElementById("ds4StartBtn");
    stBtn.textContent = d.active ? "Stop Virtual Controller" : "Start Virtual Controller";
    stBtn.className = "btn " + (d.active ? "danger" : "success");

    document.getElementById("ds4OutX360").classList.toggle("active-choice", p.output_mode === "Xbox 360");
    document.getElementById("ds4OutDS4").classList.toggle("active-choice", p.output_mode === "DualShock 4");
    document.getElementById("ds4DriverInfo").innerHTML =
      `<b>ViGEmBus Kernel Driver:</b> ${escapeHtml(snap.system.vigembus_detail || d.driver_status)}<br>` +
      `<b>HidHide Cloaking:</b> ${escapeHtml(snap.system.hidhide_status)}<br>` +
      `<b>Transport &amp; Coexistence:</b> ${escapeHtml(s.bus)} Atomic DualSense Compositor (Zero Trigger/LED Collisions)`;
    document.getElementById("ds4StatusMsg").textContent = d.status_msg;

    if (canSyncInputs()) {
      const pSel = document.getElementById("ds4ProfileSelect");
      pSel.innerHTML = d.profile_names.map((nm, i) => `<option value="${i}">${escapeHtml(nm)}</option>`).join("");
      pSel.value = String(d.prof_idx);

      document.getElementById("lsCurveSelect").value = p.ls_curve;
      document.getElementById("rsCurveSelect").value = p.rs_curve;
      document.getElementById("rngLsDz").value = p.ls_deadzone;
      document.getElementById("rngLsAdz").value = p.ls_anti_deadzone;
      document.getElementById("rngLsMax").value = p.ls_max_zone;
      document.getElementById("rngLsSens").value = p.ls_sensitivity;
      document.getElementById("rngRsDz").value = p.rs_deadzone;
      document.getElementById("rngRsAdz").value = p.rs_anti_deadzone;
      document.getElementById("rngRsMax").value = p.rs_max_zone;
      document.getElementById("rngRsSens").value = p.rs_sensitivity;
      document.getElementById("rngL2Dz").value = p.l2_deadzone;
      document.getElementById("rngR2Dz").value = p.r2_deadzone;
      document.getElementById("rngTrigSens").value = p.trigger_sensitivity;

      document.getElementById("ds4GyroMode").value = p.gyro_mode;
      document.getElementById("rngGyroSens").value = p.gyro_sensitivity;
      document.getElementById("chkGyroInv").checked = p.gyro_invert_y;
      document.getElementById("ds4TouchMode").value = p.touchpad_mode;
      document.getElementById("rngDs4TpSens").value = p.touchpad_sens;
      document.getElementById("ds4LedMode").value = p.lightbar_mode;
      document.getElementById("rngRumbleBoost").value = p.rumble_boost;
      document.getElementById("chkShiftMedia").checked = p.shift_share_media;
      document.getElementById("ds4IdleMin").value = String(p.idle_disconnect_min);
    }

    document.getElementById("valLsDz").textContent = `${Math.round(p.ls_deadzone * 100)}%`;
    document.getElementById("valLsAdz").textContent = `${Math.round(p.ls_anti_deadzone * 100)}%`;
    document.getElementById("valLsMax").textContent = `${Math.round(p.ls_max_zone * 100)}%`;
    document.getElementById("valLsSens").textContent = `${p.ls_sensitivity.toFixed(2)}x`;
    document.getElementById("valRsDz").textContent = `${Math.round(p.rs_deadzone * 100)}%`;
    document.getElementById("valRsAdz").textContent = `${Math.round(p.rs_anti_deadzone * 100)}%`;
    document.getElementById("valRsMax").textContent = `${Math.round(p.rs_max_zone * 100)}%`;
    document.getElementById("valRsSens").textContent = `${p.rs_sensitivity.toFixed(2)}x`;
    document.getElementById("valL2Dz").textContent = `${Math.round(p.l2_deadzone * 100)}%`;
    document.getElementById("valR2Dz").textContent = `${Math.round(p.r2_deadzone * 100)}%`;
    document.getElementById("valTrigSens").textContent = `${p.trigger_sensitivity.toFixed(2)}x`;
    document.getElementById("valGyroSens").textContent = `${p.gyro_sensitivity.toFixed(1)}x`;
    document.getElementById("valDs4TpSens").textContent = `${p.touchpad_sens.toFixed(1)}x`;
    document.getElementById("valRumbleBoost").textContent = `${Math.round(p.rumble_boost * 100)}%`;

    document.getElementById("ds4OutLS").textContent = `${d.out_ls[0].toFixed(2)}, ${d.out_ls[1].toFixed(2)}`;
    document.getElementById("ds4OutRS").textContent = `${d.out_rs[0].toFixed(2)}, ${d.out_rs[1].toFixed(2)}`;
    document.getElementById("ds4OutL2").textContent = `${(d.out_l2 * 100).toFixed(1)}%`;
    document.getElementById("ds4OutR2").textContent = `${(d.out_r2 * 100).toFixed(1)}%`;
    document.getElementById("ds4OutBtns").textContent = d.out_buttons.length ? d.out_buttons.join(", ") : "None";
    document.getElementById("ds4GameRumbleBadge").textContent = `Game Rumble: L=${d.game_rumble[0]} R=${d.game_rumble[1]}`;

    if (currentDs4Sub === 1) {
      const lx = s.sticks[0] ? s.sticks[0].x : 0, ly = s.sticks[0] ? s.sticks[0].y : 0;
      const rx = s.sticks[1] ? s.sticks[1].x : 0, ry = s.sticks[1] ? s.sticks[1].y : 0;
      // When emulator service is stopped, preview shaped output locally so radar vector responds live!
      const prevL = d.active ? d.out_ls : previewRadialStick(lx, ly, p.ls_deadzone, p.ls_anti_deadzone, p.ls_max_zone, p.ls_sensitivity, p.ls_curve);
      const prevR = d.active ? d.out_rs : previewRadialStick(rx, ry, p.rs_deadzone, p.rs_anti_deadzone, p.rs_max_zone, p.rs_sensitivity, p.rs_curve);

      if (stickChartMode === "polar" || stickChartMode === "dual") {
        drawPolarRadarCanvas("lsPolarCanvas", "lsPolarReadout", lx, ly, prevL[0], prevL[1], p.ls_deadzone, p.ls_anti_deadzone, p.ls_max_zone, p.ls_curve);
        drawPolarRadarCanvas("rsPolarCanvas", "rsPolarReadout", rx, ry, prevR[0], prevR[1], p.rs_deadzone, p.rs_anti_deadzone, p.rs_max_zone, p.rs_curve);
      }
      if (stickChartMode === "curve" || stickChartMode === "dual") {
        drawCurveCanvas("lsCurveCanvas", d.ls_curve_pts, p.ls_deadzone, p.ls_max_zone, lx, ly, prevL[0], prevL[1]);
        drawCurveCanvas("rsCurveCanvas", d.rs_curve_pts, p.rs_deadzone, p.rs_max_zone, rx, ry, prevR[0], prevR[1]);
      }
    } else if (currentDs4Sub === 3) {
      document.getElementById("remapSelectedLbl").textContent = d.selected_btn;
      const curT = (p.remaps && p.remaps[d.selected_btn]) ? p.remaps[d.selected_btn] : "Default (1:1)";
      document.getElementById("remapCurrentTarget").textContent = curT;

      const listenBtn = document.getElementById("btnListenPhysical");
      listenBtn.textContent = d.listen_btn ? "Press Physical Button: ON" : "Press Physical Button: OFF";
      listenBtn.className = "btn sm " + (d.listen_btn ? "success" : "");

      const pressedSet = getPressedSpotSet(s);
      for (const spot of SVG_BUTTON_SPOTS) {
        const el = document.getElementById(`remap-btn-${spot.id}`);
        if (!el) continue;
        const isSel = d.selected_btn === spot.id;
        const isMapped = Boolean(p.remaps && p.remaps[spot.id]);
        const isPhysDown = pressedSet.has(spot.id);

        el.setAttribute("fill", isSel ? "#d97706" : (isMapped ? "#15803d" : (isPhysDown ? "#1d4ed8" : "#0f172a")));
        el.setAttribute("stroke", isPhysDown ? "#38bdf8" : (isSel ? "#fde047" : (isMapped ? "#4ade80" : "#64748b")));
        el.setAttribute("stroke-width", isPhysDown ? "2.8" : "1.7");
      }

      document.querySelectorAll("#remapTargetsGrid button").forEach(btn => {
        btn.classList.toggle("active-choice", btn.getAttribute("data-target") === curT);
      });

      const entries = Object.entries(p.remaps || {});
      const pillsWrap = document.getElementById("activeRemapPills");
      const pillsSig = JSON.stringify(entries);
      if (pillsWrap.getAttribute("data-sig") !== pillsSig) {
        pillsWrap.setAttribute("data-sig", pillsSig);
        if (entries.length === 0) {
          pillsWrap.innerHTML = `<span style="font-size:12px;color:var(--text-muted)">All buttons currently mapped 1:1 (Default). Select a button to customize.</span>`;
        } else {
          pillsWrap.innerHTML = entries.map(([k, v]) => `
            <span class="remap-pill">
              <span style="cursor:pointer" onclick="selectRemapBtn('${escapeHtml(k)}')"><b>${escapeHtml(k)}</b> \u2192 ${escapeHtml(v)}</span>
              <button title="Reset ${escapeHtml(k)} to Default 1:1" onclick="removeSingleRemap('${escapeHtml(k)}')">&times;</button>
            </span>
          `).join("");
        }
      }
    }
  } else if (currentTab === 5 && canSyncInputs()) {
    const st = snap.settings;
    document.getElementById("setThemeSelect").value = st.ui_theme || "midnight";
    document.getElementById("setChartModeSelect").value = st.stick_chart_mode || "polar";
    document.getElementById("setCompactMode").checked = Boolean(st.compact_mode);
    document.getElementById("setUiScale").value = String(st.ui_scale_pct);
    document.getElementById("setChatterGap").value = st.chatter_gap_ms;
    document.getElementById("valChatterGap").textContent = `${st.chatter_gap_ms.toFixed(1)} ms`;
    document.getElementById("setChatterHold").value = st.chatter_max_hold_ms;
    document.getElementById("valChatterHold").textContent = `${st.chatter_max_hold_ms} ms`;
    document.getElementById("setDriftWarn").value = st.stick_drift_warn_pct;
    document.getElementById("setDriftFail").value = st.stick_drift_fail_pct;
    document.getElementById("setGyroFail").value = st.gyro_drift_fail_dps;
    document.getElementById("setAutoCloak").checked = st.auto_cloak_hidhide;
    document.getElementById("setAutoOpenHtml").checked = st.auto_open_html_report;
  }
}

function previewRadialStick(rx, ry, dz, adz, maxZ, sens, curve) {
  const r = Math.hypot(rx, ry);
  if (r <= dz || r < 1e-6) return [0, 0];
  const norm = Math.min(1, (r - dz) / Math.max(0.05, maxZ - dz));
  let sh = norm;
  if (curve === "Enhanced") sh = 0.55 * norm + 0.45 * (norm * norm * norm);
  else if (curve === "Quadratic") sh = norm * norm;
  else if (curve === "Instant") sh = Math.sqrt(norm);
  sh = Math.min(1, sh * sens);
  if (adz > 0 && sh > 0) sh = adz + sh * (1 - adz);
  sh = Math.min(1, Math.max(0, sh));
  return [(rx / r) * sh, (ry / r) * sh];
}

/* ---------- KEYBOARD SHORTCUTS & STARTUP ---------- */
window.addEventListener("keydown", (e) => {
  if (e.target && (e.target.tagName === "INPUT" || e.target.tagName === "SELECT")) return;
  // Ctrl/Alt combos (Ctrl+R reload, Ctrl+A select-all) must not fire Reset / Auto-Test.
  if (e.ctrlKey || e.altKey || e.metaKey || e.repeat) return;
  // Space/Enter on a focused button already clicks it; don't ALSO calibrate / export.
  if ((e.key === " " || e.key === "Enter") && e.target && e.target.tagName === "BUTTON") return;
  if (e.key >= "1" && e.key <= "7") switchTab(parseInt(e.key) - 1);
  else if (e.key === "a" || e.key === "A") { switchTab(0); apiAction("auto_self"); }
  else if (e.key === "g" || e.key === "G") { switchTab(0); apiAction("guided_full"); }
  else if (e.key === "Escape") apiAction("stop_auto");
  else if (e.key === " ") { e.preventDefault(); apiAction("calib"); }
  else if (e.key === "v" || e.key === "V") apiAction("rumble");
  else if (e.key === "m" || e.key === "M") apiAction("toggle_mouse");
  else if (e.key === "r" || e.key === "R") apiAction("reset");
  else if (e.key === "Enter") apiAction("export_report");
});

window.addEventListener("DOMContentLoaded", () => {
  document.getElementById("liveSvgContainer").innerHTML = buildControllerSVG("live", false);
  document.getElementById("remapSvgContainer").innerHTML = buildControllerSVG("remap", true);
});

window.addEventListener("pywebviewready", async () => {
  await refreshSystemInfo();
  setInterval(async () => {
    if (pollInFlight || !window.pywebview || !window.pywebview.api) return;
    pollInFlight = true;
    try {
      const snap = await window.pywebview.api.get_state();
      if (snap) renderState(snap);
    } catch (err) {
      console.error(err);
    } finally {
      pollInFlight = false;
    }
  }, 16);
});