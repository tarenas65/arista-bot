#!/usr/bin/env python3
"""dashboard.py — MurderBot Control Center (ESB-TKR / Pandora Games style).

Live web UI at http://127.0.0.1:8800 backed by `bot_engine.BotEngine`:
  - Overview: 9 live BlueStacks cards with real screenshots, Start/Stop, shield timer
  - Gestión de Rallies: Auto-Join presets, max marches, reserved marches, boss filters, Apply to Farms
  - Caza de Jefes: Auto-Setter (Rally 5/10/30/60m) & Solo Hunt, target levels, stamina reserve
  - Escudos, Recolección & Diarias: Truce Agreement alerts, Gather Tiles, Stamina & Alliance Help
  - Logs en Tiempo Real: Live per-account console feed
"""

from __future__ import annotations

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse

import bot_engine

HOST = "127.0.0.1"
PORT = 8800

ENGINE: bot_engine.BotEngine | None = None

HTML = r"""<!doctype html>
<html lang="es">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<title>MurderBot · ESB-TKR / Pandora Control Center</title>
<style>
  :root {
    --bg:#090d14; --sidebar:#0d131f; --card:#121a29; --card2:#172133;
    --border:#223047; --text:#e6eef8; --muted:#8ba0bd;
    --ok:#22c55e; --warn:#f59e0b; --err:#ef4444; --accent:#38bdf8; --purple:#a78bfa;
  }
  * { box-sizing:border-box; }
  body { margin:0; font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif; background:var(--bg); color:var(--text); display:flex; min-height:100vh; }
  aside { width:240px; background:var(--sidebar); border-right:1px solid var(--border); display:flex; flex-direction:column; position:sticky; top:0; height:100vh; flex-shrink:0; }
  .logo { padding:18px 18px 14px; border-bottom:1px solid var(--border); }
  .logo h1 { margin:0; font-size:17px; display:flex; align-items:center; gap:8px; }
  .logo .dot { width:9px; height:9px; border-radius:50%; background:var(--ok); box-shadow:0 0 10px var(--ok); }
  .logo .sub { font-size:11px; color:var(--muted); margin-top:4px; }
  nav { padding:12px 10px; display:flex; flex-direction:column; gap:4px; flex:1; }
  .nav-btn { background:transparent; border:1px solid transparent; color:var(--muted); text-align:left; padding:10px 12px; border-radius:8px; cursor:pointer; font-size:13px; font-weight:600; display:flex; align-items:center; justify-content:space-between; }
  .nav-btn:hover { background:#151f30; color:var(--text); }
  .nav-btn.active { background:#16253b; color:var(--accent); border-color:#244166; }
  .nav-pill { font-size:11px; background:#1e293b; color:var(--muted); padding:1px 7px; border-radius:999px; }
  .side-foot { padding:14px; border-top:1px solid var(--border); font-size:11px; color:var(--muted); display:grid; gap:8px; }
  .mode-box { display:flex; align-items:center; justify-content:space-between; background:var(--card); border:1px solid var(--border); border-radius:8px; padding:8px 10px; }
  .mode-tag { font-weight:700; font-size:11px; padding:2px 8px; border-radius:999px; }
  .mode-dry { background:#422006; color:#fbbf24; }
  .mode-live { background:#14532d; color:#4ade80; }

  .main { flex:1; display:flex; flex-direction:column; min-width:0; }
  header { display:flex; align-items:center; justify-content:space-between; gap:12px; padding:14px 24px; border-bottom:1px solid var(--border); background:#0d131f; position:sticky; top:0; z-index:10; flex-wrap:wrap; }
  .hdr-title { font-size:16px; font-weight:700; }
  .hdr-actions { display:flex; gap:8px; flex-wrap:wrap; align-items:center; }
  button { background:#1a2538; color:var(--text); border:1px solid var(--border); padding:7px 12px; border-radius:8px; cursor:pointer; font-weight:600; font-size:12px; }
  button:hover { border-color:var(--accent); }
  button.primary { background:#0284c7; border-color:#0284c7; color:#fff; }
  button.success { background:#15803d; border-color:#15803d; color:#fff; }
  button.danger { background:#991b1b; border-color:#991b1b; color:#fff; }
  button.sm { padding:5px 9px; font-size:11px; }

  .content { padding:18px 24px 36px; }
  .stats { display:grid; grid-template-columns:repeat(auto-fit,minmax(160px,1fr)); gap:12px; margin-bottom:18px; }
  .stat { background:var(--card); border:1px solid var(--border); border-radius:10px; padding:12px 14px; }
  .stat .k { font-size:11px; text-transform:uppercase; color:var(--muted); letter-spacing:.5px; }
  .stat .v { font-size:21px; font-weight:700; margin-top:4px; }

  .grid { display:grid; grid-template-columns:repeat(auto-fill,minmax(275px,1fr)); gap:14px; }
  .card { background:var(--card); border:1px solid var(--border); border-radius:12px; overflow:hidden; display:flex; flex-direction:column; }
  .card.running { border-color:#1d6f42; box-shadow:0 0 0 1px rgba(34,197,94,.25); }
  .card-hdr { display:flex; justify-content:space-between; align-items:center; padding:10px 12px; border-bottom:1px solid var(--border); }
  .name { font-weight:700; font-size:14px; display:flex; align-items:center; gap:6px; }
  .st-dot { width:8px; height:8px; border-radius:50%; background:#475569; }
  .st-dot.run { background:var(--ok); box-shadow:0 0 8px var(--ok); }
  .st-dot.disc { background:var(--err); }
  .badge { font-size:10px; padding:2px 7px; border-radius:999px; font-weight:700; text-transform:uppercase; }
  .badge.main { background:#1e3a8a; color:#93c5fd; }
  .badge.farm { background:#14532d; color:#86efac; }
  .badge.alt { background:#4c1d95; color:#ddd6fe; }

  .shot-wrap { background:#05080d; height:220px; display:flex; align-items:center; justify-content:center; position:relative; }
  .shot-wrap img { max-height:100%; max-width:100%; object-fit:contain; }
  .shot-tag { position:absolute; top:8px; left:8px; background:rgba(9,13,20,.82); border:1px solid var(--border); padding:2px 7px; border-radius:6px; font-size:10px; color:var(--accent); font-weight:600; }
  .shot-shield { position:absolute; top:8px; right:8px; background:rgba(9,13,20,.82); border:1px solid var(--border); padding:2px 7px; border-radius:6px; font-size:10px; color:#38bdf8; font-weight:700; }

  .meta { padding:10px 12px; font-size:12px; display:grid; gap:6px; }
  .row { display:flex; justify-content:space-between; gap:8px; align-items:center; }
  .lbl { color:var(--muted); }
  .chips { display:flex; flex-wrap:wrap; gap:4px; margin-top:2px; }
  .chip { font-size:10px; padding:2px 6px; border-radius:5px; background:#1a2538; color:var(--muted); border:1px solid var(--border); }
  .chip.on { background:#112b3c; color:#7dd3fc; border-color:#1e4d6b; }
  .card-foot { display:flex; gap:6px; padding:8px 12px; border-top:1px solid var(--border); background:#0f1623; }
  .card-foot button { flex:1; }

  .panel { background:var(--card); border:1px solid var(--border); border-radius:12px; padding:16px; margin-bottom:16px; }
  .panel h2 { margin:0 0 12px; font-size:15px; display:flex; align-items:center; justify-content:space-between; }
  table { width:100%; border-collapse:collapse; font-size:12px; }
  th, td { text-align:left; padding:9px 10px; border-bottom:1px solid var(--border); vertical-align:middle; }
  th { color:var(--muted); font-size:11px; text-transform:uppercase; letter-spacing:.4px; }
  input[type=number], select, input[type=text] {
    background:#0b111c; color:var(--text); border:1px solid var(--border);
    border-radius:6px; padding:4px 7px; font-size:12px;
  }
  input[type=number] { width:64px; }
  input[type=checkbox] { width:16px; height:16px; accent-color:var(--accent); cursor:pointer; }
  .boss-tags { display:flex; flex-wrap:wrap; gap:5px; margin-top:6px; }
  .boss-tag { font-size:11px; padding:3px 8px; border-radius:999px; border:1px solid var(--border); background:#0d1420; cursor:pointer; user-select:none; }
  .boss-tag.sel { background:#1e3a8a; border-color:#3b82f6; color:#dbeafe; }

  .log-box { background:#060a10; border:1px solid var(--border); border-radius:10px; padding:12px; font-family:Consolas,monospace; font-size:12px; max-height:65vh; overflow:auto; }
  .log-line { padding:4px 0; border-bottom:1px solid #121a28; display:flex; gap:10px; }
  .log-ts { color:#64748b; }
  .log-acc { color:#38bdf8; min-width:110px; font-weight:700; }
  .log-ok { color:#4ade80; }
  .log-warn { color:#fbbf24; }
  .log-info { color:#cbd5e1; }

  .tab { display:none; }
  .tab.active { display:block; }
  .toast { position:fixed; bottom:18px; right:18px; background:#0284c7; color:#fff; padding:10px 16px; border-radius:8px; font-size:12px; font-weight:600; display:none; z-index:50; box-shadow:0 8px 24px rgba(0,0,0,.45); }
</style>
</head>
<body>

<aside>
  <div class="logo">
    <h1><span class="dot"></span> MurderBot</h1>
    <div class="sub">ESB-TKR / Pandora Edition · Win</div>
  </div>
  <nav>
    <button class="nav-btn active" onclick="showTab('overview', this)"><span>Instancias en Vivo</span><span class="nav-pill" id="navCount">9</span></button>
    <button class="nav-btn" onclick="showTab('rallies', this)"><span>Gestión de Rallies</span><span class="nav-pill" id="navRallies">0</span></button>
    <button class="nav-btn" onclick="showTab('bosses', this)"><span>Caza de Jefes</span><span class="nav-pill" id="navBosses">0</span></button>
    <button class="nav-btn" onclick="showTab('defense', this)"><span>Escudos y Granja</span><span class="nav-pill">24/7</span></button>
    <button class="nav-btn" onclick="showTab('logs', this)"><span>Logs en Tiempo Real</span><span class="nav-pill" id="navLogs">0</span></button>
  </nav>
  <div class="side-foot">
    <div class="mode-box">
      <span>Modo Motor</span>
      <span id="modeBadge" class="mode-tag mode-dry">DRY-RUN</span>
    </div>
    <button onclick="toggleMode()" id="btnMode">Cambiar a LIVE</button>
    <div style="color:#22c55e;font-weight:600">✓ GEM-SAFE · Sin Quit · Sin Compras</div>
  </div>
</aside>

<div class="main">
  <header>
    <div class="hdr-title" id="hdrTitle">Instancias en Vivo (BlueStacks 540×960)</div>
    <div class="hdr-actions">
      <button class="success" onclick="bulkRun(true)">▶ Start All</button>
      <button class="danger" onclick="bulkRun(false)">■ Stop All</button>
      <button class="primary" onclick="refreshAll()">↻ Actualizar capturas</button>
    </div>
  </header>

  <div class="content">
    <section class="stats">
      <div class="stat"><div class="k">Instancias Online</div><div class="v" id="stOnline">—</div></div>
      <div class="stat"><div class="k">Cuentas Activas</div><div class="v" id="stRunning" style="color:var(--ok)">0</div></div>
      <div class="stat"><div class="k">Rallies Unidos</div><div class="v" id="stRallies" style="color:var(--accent)">0</div></div>
      <div class="stat"><div class="k">Jefes Cazados</div><div class="v" id="stBosses" style="color:var(--purple)">0</div></div>
    </section>

    <!-- TAB 1: OVERVIEW -->
    <section id="tab-overview" class="tab active">
      <div class="grid" id="cardsGrid"></div>
    </section>

    <!-- TAB 2: RALLIES -->
    <section id="tab-rallies" class="tab">
      <div class="panel">
        <h2>
          <span>Auto-Join Rallies (Pandora / ESB-TKR)</span>
          <button class="primary sm" onclick="applyFarmsRally()">Aplicar plantilla a todas las Granjas</button>
        </h2>
        <div style="display:flex;gap:14px;flex-wrap:wrap;align-items:center;margin-bottom:12px;font-size:12px;background:#0c1320;padding:10px 12px;border-radius:8px;border:1px solid var(--border)">
          <span><strong>Plantilla rápida granjas:</strong></span>
          <label>Preset <input type="number" id="tplPreset" value="1" min="1" max="8"/></label>
          <label>Max Marchas <input type="number" id="tplMax" value="5" min="1" max="6"/></label>
          <label>Reserva <input type="number" id="tplRes" value="0" min="0" max="4"/></label>
          <label>Tiempo máx (s) <input type="number" id="tplSec" value="300" min="30" max="3600"/></label>
          <label><input type="checkbox" id="tplBoss" checked/> Solo Jefes</label>
        </div>
        <div style="overflow-x:auto">
          <table>
            <thead>
              <tr>
                <th>Cuenta</th><th>Rol</th><th>Auto-Join</th><th>Preset</th><th>Max Marchas</th><th>Reserva</th><th>Solo Jefes</th><th>Máx. seg</th><th>Unidos</th>
              </tr>
            </thead>
            <tbody id="rallyTable"></tbody>
          </table>
        </div>
      </div>
    </section>

    <!-- TAB 3: BOSSES -->
    <section id="tab-bosses" class="tab">
      <div class="panel">
        <h2><span>Caza de Jefes & Auto-Setter (Rally 5/10/30/60m o Solo)</span></h2>
        <div style="overflow-x:auto">
          <table>
            <thead>
              <tr>
                <th>Cuenta</th><th>Rol</th><th>Activo</th><th>Modo</th><th>Timer Rally</th><th>Preset</th><th>Radio Alianza</th><th>Reserva Estamina</th><th>Cazados</th>
              </tr>
            </thead>
            <tbody id="bossTable"></tbody>
          </table>
        </div>
      </div>
      <div class="panel">
        <h2><span>Jefes Soportados (OCR EN + ES)</span></h2>
        <div class="boss-tags" id="bossCatalog"></div>
      </div>
    </section>

    <!-- TAB 4: DEFENSE & GATHER -->
    <section id="tab-defense" class="tab">
      <div class="panel">
        <h2><span>Auto-Shield (Burbujas en Vivo), Recolección y Tareas Diarias</span></h2>
        <div style="overflow-x:auto">
          <table>
            <thead>
              <tr>
                <th>Cuenta</th><th>Burbuja Actual</th><th>Auto-Shield</th><th>Renovar (&lt;h)</th><th>Duración</th><th>Gather Tiles</th><th>Recurso</th><th>Auto-Stamina</th><th>Ayuda Alianza</th>
              </tr>
            </thead>
            <tbody id="defenseTable"></tbody>
          </table>
        </div>
      </div>
    </section>

    <!-- TAB 5: LOGS -->
    <section id="tab-logs" class="tab">
      <div class="panel">
        <h2><span>Consola de Actividad en Tiempo Real</span></h2>
        <div class="log-box" id="logBox"></div>
      </div>
    </section>
  </div>
</div>

<div class="toast" id="toast"></div>

<script>
let STATE = { dry_run: true, accounts: [], logs: [], all_bosses: [] };
let CURRENT_TAB = 'overview';

function toast(msg) {
  const t = document.getElementById('toast');
  t.textContent = msg;
  t.style.display = 'block';
  clearTimeout(t._tm);
  t._tm = setTimeout(() => t.style.display = 'none', 2600);
}

function showTab(name, btn) {
  CURRENT_TAB = name;
  document.querySelectorAll('.tab').forEach(el => el.classList.remove('active'));
  document.getElementById('tab-' + name).classList.add('active');
  document.querySelectorAll('.nav-btn').forEach(el => el.classList.remove('active'));
  if (btn) btn.classList.add('active');
  const titles = {
    overview: 'Instancias en Vivo (BlueStacks 540×960)',
    rallies: 'Gestión de Rallies · Auto-Join Multicuenta',
    bosses: 'Caza de Jefes · Auto-Setter & Solo Hunt',
    defense: 'Escudos (Truce Agreement), Recolección y Diarias',
    logs: 'Logs en Tiempo Real',
  };
  document.getElementById('hdrTitle').textContent = titles[name] || 'MurderBot';
  renderAll();
}

async function api(path, method='GET', body=null) {
  const opt = { method, headers: {} };
  if (body !== null) {
    opt.headers['Content-Type'] = 'application/json';
    opt.body = JSON.stringify(body);
  }
  const r = await fetch(path, opt);
  return await r.json();
}

async function loadState() {
  STATE = await api('/api/state');
  renderAll();
}

async function patchAccount(device, patch) {
  await api('/api/account', 'POST', { device, patch });
  toast('Configuración guardada');
  await loadState();
}

async function toggleMode() {
  const nextDry = !STATE.dry_run;
  await api('/api/mode', 'POST', { dry_run: nextDry });
  toast(nextDry ? 'Modo cambiado a DRY-RUN (simulación)' : 'Modo cambiado a LIVE (acciones reales)');
  await loadState();
}

async function bulkRun(running) {
  await api('/api/bulk_run', 'POST', { running });
  toast(running ? 'Todas las cuentas iniciadas' : 'Todas las cuentas detenidas');
  await loadState();
}

async function refreshAll() {
  await api('/api/refresh', 'POST', {});
  toast('Actualizando capturas de las 9 instancias...');
  setTimeout(loadState, 1800);
}

async function applyFarmsRally() {
  const data = {
    enabled: true,
    preset_slot: parseInt(document.getElementById('tplPreset').value || '1'),
    max_marches: parseInt(document.getElementById('tplMax').value || '5'),
    reserved_free_marches: parseInt(document.getElementById('tplRes').value || '0'),
    max_seconds_left: parseInt(document.getElementById('tplSec').value || '300'),
    only_boss: document.getElementById('tplBoss').checked,
  };
  const res = await api('/api/apply_farms', 'POST', { section: 'rally', data });
  toast(`Aplicado a ${res.updated} granjas`);
  await loadState();
}

function renderAll() {
  const accs = STATE.accounts || [];
  const online = accs.filter(a => a.runtime.online).length;
  const running = accs.filter(a => a.config.running).length;
  const totalR = accs.reduce((s, a) => s + (a.runtime.rallies_joined || 0), 0);
  const totalB = accs.reduce((s, a) => s + (a.runtime.bosses_hunted || 0), 0);

  document.getElementById('stOnline').textContent = `${online} / ${accs.length}`;
  document.getElementById('stRunning').textContent = `${running} / ${accs.length}`;
  document.getElementById('stRallies').textContent = totalR;
  document.getElementById('stBosses').textContent = totalB;
  document.getElementById('navCount').textContent = accs.length;
  document.getElementById('navRallies').textContent = accs.filter(a => a.config.rally.enabled).length;
  document.getElementById('navBosses').textContent = accs.filter(a => a.config.boss_hunt.enabled).length;
  document.getElementById('navLogs').textContent = (STATE.logs || []).length;

  const mb = document.getElementById('modeBadge');
  mb.textContent = STATE.dry_run ? 'DRY-RUN' : 'LIVE';
  mb.className = 'mode-tag ' + (STATE.dry_run ? 'mode-dry' : 'mode-live');
  document.getElementById('btnMode').textContent = STATE.dry_run ? 'Cambiar a LIVE' : 'Volver a DRY-RUN';

  if (CURRENT_TAB === 'overview') renderCards(accs);
  if (CURRENT_TAB === 'rallies') renderRallies(accs);
  if (CURRENT_TAB === 'bosses') renderBosses(accs);
  if (CURRENT_TAB === 'defense') renderDefense(accs);
  if (CURRENT_TAB === 'logs') renderLogs(STATE.logs || []);
}

function renderCards(accs) {
  const ts = Math.floor(Date.now() / 5000);
  document.getElementById('cardsGrid').innerHTML = accs.map(({config: c, runtime: r}) => `
    <div class="card ${c.running ? 'running' : ''}">
      <div class="card-hdr">
        <span class="name">
          <span class="st-dot ${r.disconnected ? 'disc' : (c.running ? 'run' : '')}"></span>
          ${c.name}
        </span>
        <span class="badge ${c.role}">${c.role} · :${c.port}</span>
      </div>
      <div class="shot-wrap">
        <span class="shot-tag">${r.screen || '—'}</span>
        <span class="shot-shield">🛡 ${r.shield || '—'}</span>
        <img src="/api/shot/${c.port}?t=${ts}" alt="${c.name}" onerror="this.style.opacity=0.2"/>
      </div>
      <div class="meta">
        <div class="row"><span class="lbl">Evony</span><span style="color:${r.evony_up ? '#4ade80' : '#ef4444'};font-weight:700">${r.evony_up ? 'UP (' + r.resolution + ')' : 'DOWN'}</span></div>
        <div class="row"><span class="lbl">Estado</span><span style="font-size:11px;color:#cbd5e1">${r.last_action || '—'}</span></div>
        <div class="row"><span class="lbl">Rallies / Jefes</span><span><strong>${r.rallies_joined}</strong> / <strong>${r.bosses_hunted}</strong></span></div>
        <div class="chips">
          <span class="chip ${c.rally.enabled ? 'on' : ''}">Rally P${c.rally.preset_slot}</span>
          <span class="chip ${c.boss_hunt.enabled ? 'on' : ''}">Boss ${c.boss_hunt.mode}</span>
          <span class="chip ${c.shield.enabled ? 'on' : ''}">Shield &lt;${c.shield.renew_below_hours}h</span>
          <span class="chip ${c.gather.enabled ? 'on' : ''}">Gather ${c.gather.resource}</span>
          <span class="chip ${c.dailies.auto_stamina ? 'on' : ''}">Stamina</span>
        </div>
      </div>
      <div class="card-foot">
        <button class="${c.running ? 'danger' : 'success'} sm" onclick="patchAccount('${c.device}', {running: ${!c.running}})">
          ${c.running ? '■ Stop' : '▶ Start'}
        </button>
        <button class="sm" onclick="api('/api/probe','POST',{device:'${c.device}'}).then(loadState)">↻ Captura</button>
      </div>
    </div>
  `).join('');
}

function renderRallies(accs) {
  document.getElementById('rallyTable').innerHTML = accs.map(({config: c, runtime: r}) => `
    <tr>
      <td><strong>${c.name}</strong><div style="font-size:10px;color:#64748b">:${c.port}</div></td>
      <td>
        <select onchange="patchAccount('${c.device}', {role: this.value})">
          <option value="main" ${c.role==='main'?'selected':''}>main</option>
          <option value="farm" ${c.role==='farm'?'selected':''}>farm</option>
          <option value="alt" ${c.role==='alt'?'selected':''}>alt</option>
        </select>
      </td>
      <td><input type="checkbox" ${c.rally.enabled?'checked':''} onchange="patchAccount('${c.device}', {rally:{enabled:this.checked}})"/></td>
      <td><input type="number" min="1" max="8" value="${c.rally.preset_slot}" onchange="patchAccount('${c.device}', {rally:{preset_slot:+this.value}})"/></td>
      <td><input type="number" min="1" max="6" value="${c.rally.max_marches}" onchange="patchAccount('${c.device}', {rally:{max_marches:+this.value}})"/></td>
      <td><input type="number" min="0" max="4" value="${c.rally.reserved_free_marches}" onchange="patchAccount('${c.device}', {rally:{reserved_free_marches:+this.value}})"/></td>
      <td><input type="checkbox" ${c.rally.only_boss?'checked':''} onchange="patchAccount('${c.device}', {rally:{only_boss:this.checked}})"/></td>
      <td><input type="number" min="30" max="3600" value="${c.rally.max_seconds_left}" onchange="patchAccount('${c.device}', {rally:{max_seconds_left:+this.value}})"/></td>
      <td><strong>${r.rallies_joined}</strong></td>
    </tr>
  `).join('');
}

function renderBosses(accs) {
  document.getElementById('bossTable').innerHTML = accs.map(({config: c, runtime: r}) => `
    <tr>
      <td><strong>${c.name}</strong></td>
      <td><span class="badge ${c.role}">${c.role}</span></td>
      <td><input type="checkbox" ${c.boss_hunt.enabled?'checked':''} onchange="patchAccount('${c.device}', {boss_hunt:{enabled:this.checked}})"/></td>
      <td>
        <select onchange="patchAccount('${c.device}', {boss_hunt:{mode:this.value}})">
          <option value="rally" ${c.boss_hunt.mode==='rally'?'selected':''}>Crear Rally</option>
          <option value="solo" ${c.boss_hunt.mode==='solo'?'selected':''}>Solo</option>
        </select>
      </td>
      <td>
        <select onchange="patchAccount('${c.device}', {boss_hunt:{rally_minutes:+this.value}})">
          ${[5,10,30,60].map(m => `<option value="${m}" ${c.boss_hunt.rally_minutes===m?'selected':''}>${m} min</option>`).join('')}
        </select>
      </td>
      <td><input type="number" min="1" max="8" value="${c.boss_hunt.preset_slot}" onchange="patchAccount('${c.device}', {boss_hunt:{preset_slot:+this.value}})"/></td>
      <td><input type="number" min="5" max="300" value="${c.boss_hunt.max_distance || 50}" title="Radio máximo en tiles cerca de la alianza" onchange="patchAccount('${c.device}', {boss_hunt:{max_distance:+this.value}})"/></td>
      <td><input type="number" min="0" max="9999" value="${c.boss_hunt.min_stamina_reserve}" onchange="patchAccount('${c.device}', {boss_hunt:{min_stamina_reserve:+this.value}})"/></td>
      <td><strong>${r.bosses_hunted}</strong></td>
    </tr>
  `).join('');
  document.getElementById('bossCatalog').innerHTML = (STATE.all_bosses || []).map(b =>
    `<span class="boss-tag sel">${b.toUpperCase()}</span>`
  ).join('');
}

function renderDefense(accs) {
  document.getElementById('defenseTable').innerHTML = accs.map(({config: c, runtime: r}) => {
    const low = r.shield_hours !== null && r.shield_hours < c.shield.renew_below_hours;
    return `
    <tr>
      <td><strong>${c.name}</strong></td>
      <td style="color:${low ? '#ef4444' : '#38bdf8'};font-weight:700">🛡 ${r.shield || '—'}</td>
      <td><input type="checkbox" ${c.shield.enabled?'checked':''} onchange="patchAccount('${c.device}', {shield:{enabled:this.checked}})"/></td>
      <td><input type="number" step="0.5" min="0.5" max="24" value="${c.shield.renew_below_hours}" onchange="patchAccount('${c.device}', {shield:{renew_below_hours:+this.value}})"/></td>
      <td>
        <select onchange="patchAccount('${c.device}', {shield:{duration_hours:+this.value}})">
          ${[8,24,72].map(h => `<option value="${h}" ${c.shield.duration_hours===h?'selected':''}>${h===72?'3 días':h+'h'}</option>`).join('')}
        </select>
      </td>
      <td><input type="checkbox" ${c.gather.enabled?'checked':''} onchange="patchAccount('${c.device}', {gather:{enabled:this.checked}})"/></td>
      <td>
        <select onchange="patchAccount('${c.device}', {gather:{resource:this.value}})">
          ${['food','lumber','stone','ore'].map(res => `<option value="${res}" ${c.gather.resource===res?'selected':''}>${res}</option>`).join('')}
        </select>
      </td>
      <td><input type="checkbox" ${c.dailies.auto_stamina?'checked':''} onchange="patchAccount('${c.device}', {dailies:{auto_stamina:this.checked}})"/></td>
      <td><input type="checkbox" ${c.dailies.alliance_help?'checked':''} onchange="patchAccount('${c.device}', {dailies:{alliance_help:this.checked}})"/></td>
    </tr>`;
  }).join('');
}

function renderLogs(logs) {
  document.getElementById('logBox').innerHTML = logs.map(l => `
    <div class="log-line">
      <span class="log-ts">[${l.ts}]</span>
      <span class="log-acc">${l.account}</span>
      <span class="log-${l.level}">${l.msg}</span>
    </div>
  `).join('') || '<div style="color:#64748b">Sin eventos todavía...</div>';
}

loadState();
setInterval(loadState, 6000);
</script>
</body>
</html>
"""


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def _send(self, code: int, body: bytes, ctype: str):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def _read_json(self) -> dict:
        n = int(self.headers.get("Content-Length", "0") or 0)
        return json.loads(self.rfile.read(n).decode("utf-8")) if n else {}

    def do_GET(self):
        p = urlparse(self.path).path
        if p == "/":
            self._send(200, HTML.encode("utf-8"), "text/html; charset=utf-8")
            return
        if p in ("/api/state", "/api/status"):
            payload = json.dumps(ENGINE.snapshot()).encode("utf-8")
            self._send(200, payload, "application/json")
            return
        if p.startswith("/api/shot/"):
            try:
                port = int(p.split("/")[-1])
            except ValueError:
                self._send(400, b"bad port", "text/plain")
                return
            with ENGINE.lock:
                jpg = ENGINE.shots.get(port)
            if jpg:
                self._send(200, jpg, "image/jpeg")
            else:
                self._send(404, b"no screenshot yet", "text/plain")
            return
        self._send(404, b"not found", "text/plain")

    def do_POST(self):
        p = urlparse(self.path).path
        body = self._read_json()
        if p == "/api/account":
            res = ENGINE.update_account(body.get("device", ""), body.get("patch", {}))
            self._send(200, json.dumps({"ok": bool(res), "account": res}).encode(), "application/json")
            return
        if p == "/api/mode":
            ENGINE.dry_run = bool(body.get("dry_run", True))
            ENGINE.save_config()
            ENGINE.log("warn" if not ENGINE.dry_run else "info", "SYSTEM",
                       f"Modo global cambiado a {'DRY-RUN' if ENGINE.dry_run else 'LIVE'}.")
            self._send(200, json.dumps({"ok": True, "dry_run": ENGINE.dry_run}).encode(), "application/json")
            return
        if p == "/api/bulk_run":
            ENGINE.set_all_running(bool(body.get("running", False)))
            self._send(200, b'{"ok":true}', "application/json")
            return
        if p == "/api/apply_farms":
            n = ENGINE.apply_to_farms(body.get("section", "rally"), body.get("data", {}))
            self._send(200, json.dumps({"ok": True, "updated": n}).encode(), "application/json")
            return
        if p == "/api/probe":
            dev = body.get("device", "")
            threading.Thread(target=ENGINE.probe_one, args=(dev,), daemon=True).start()
            self._send(202, b'{"ok":true}', "application/json")
            return
        if p == "/api/refresh":
            threading.Thread(target=ENGINE.refresh_all, daemon=True).start()
            self._send(202, b'{"ok":true}', "application/json")
            return
        self._send(404, b"not found", "text/plain")


def main() -> None:
    import sys
    global ENGINE
    ENGINE = bot_engine.BotEngine()
    live_boot = "--live" in sys.argv
    start_all = "--start-all" in sys.argv
    if live_boot:
        ENGINE.dry_run = False
        ENGINE.log("warn", "SYSTEM", "Arrancado en modo LIVE por indicación del usuario.")
    if start_all:
        ENGINE.set_all_running(True)
    ENGINE.start_background_loop(skip_initial_scan=start_all)
    srv = ThreadingHTTPServer((HOST, PORT), Handler)
    print(f"MurderBot ESB-TKR/Pandora Control Center running at http://{HOST}:{PORT}", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
