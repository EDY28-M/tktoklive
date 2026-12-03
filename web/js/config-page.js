// Configuration page (admin theme): operator controls, agent telemetry and runtime settings.
// The floating presenter app and the real Chrome demo are separate apps; the Escritorio page only reports them.

import { buildAgentView, liveElapsedLabel } from '/js/agent-panel.js';
import { VoiceStream, watchVoicePlayers } from '/js/voice-stream.js';
import {
  buildModelOptions,
  formatBrain,
  formatVoice,
  modelCatalogHint,
  parseSettingsForm,
  providerOptions,
  secretChips,
  settingsFormValues,
} from '/js/config-form.js';

const MODE_LABELS = { automatic: 'Automático', manual: 'Manual', paused: 'Pausado' };
const FIELD_IDS = {
  provider: 'cfg-provider',
  model: 'cfg-model',
  reasoning: 'cfg-reasoning',
  voice_model: 'cfg-voice-model',
  voice_speed: 'cfg-voice-speed',
  voice_expressivity: 'cfg-voice-expressivity',
  commercial_cooldown_secs: 'cfg-cooldown',
  idle_min_secs: 'cfg-idle-min',
  idle_max_secs: 'cfg-idle-max',
  max_consecutive: 'cfg-max-consecutive',
  silence_hold_secs: 'cfg-silence-hold',
  llm_calls_per_min: 'cfg-calls',
  token_budget_hour: 'cfg-token-budget',
};

const TAB_HASHES = {
  '#agent': 'operacion',
  '#expressions': 'operacion',
  '#chat': 'operacion',
  '#module': 'ritmo',
  '#brain': 'cerebro',
  '#voice': 'cerebro',
  '#credentials': 'cerebro',
  '#pacing': 'ritmo',
  '#session': 'ritmo',
};

const statusEl = document.getElementById('cfg-status');

// Live platform admin (bridge lifecycle + telemetry).
const liveBadge = document.getElementById('live-bridge-badge');
const liveState = document.getElementById('live-bridge-state');
const livePlatformsEl = document.getElementById('live-admin-platforms');
const liveViewers = document.getElementById('live-admin-viewers');
const liveLikes = document.getElementById('live-admin-likes');
const liveFollowers = document.getElementById('live-admin-followers');
const liveViewerNames = document.getElementById('live-admin-viewer-names');
const liveGift = document.getElementById('live-admin-gift');
const liveActivity = document.getElementById('live-admin-activity');
const liveHint = document.getElementById('live-admin-hint');
const liveStatus = document.getElementById('live-admin-status');
const liveTikTokInput = document.getElementById('live-tiktok-user');
const liveTwitchInput = document.getElementById('live-twitch-channel');
const liveAutoStart = document.getElementById('live-auto-start');
const liveStartButton = document.getElementById('live-start');
const liveStopButton = document.getElementById('live-stop');
const errorsEl = document.getElementById('cfg-errors');
const agentRows = document.getElementById('agent-rows');
const agentRowsMore = document.getElementById('agent-rows-more');
const PRIMARY_AGENT_ROWS = [
  'intent',
  'topic',
  'action',
  'expression',
  'memory',
  'next',
  'latency',
  'provider',
  'state',
  'silence',
];
const voiceSpec = document.getElementById('voice-spec');
const directorJson = document.getElementById('director-json');
const providerDot = document.getElementById('provider-dot');
const providerLabel = document.getElementById('provider-label');
const providerState = document.getElementById('provider-state');
const sessionRoute = document.getElementById('session-route');

let currentConfig = null;
let modelCatalog = null;
let lastTelemetry = null;
let lastTelemetryAt = 0;
let activeMode = 'automatic';
const savebar = document.getElementById('config-savebar');

function activateTab(tab, focusHash) {
  document.querySelectorAll('.vl-tab').forEach((button) => {
    button.classList.toggle('is-active', button.dataset.tab === tab);
  });
  document.querySelectorAll('.vl-tab-panel').forEach((panel) => {
    panel.classList.toggle('is-active', panel.dataset.tab === tab);
  });
  if (savebar) savebar.classList.toggle('vl-hidden', tab === 'operacion');
  if (focusHash) {
    const target = document.querySelector(focusHash);
    if (target) target.scrollIntoView({ block: 'start', behavior: 'smooth' });
  }
}

document.querySelectorAll('.vl-tab').forEach((button) => {
  button.addEventListener('click', () => activateTab(button.dataset.tab));
});

window.addEventListener('hashchange', () => {
  const tab = TAB_HASHES[window.location.hash];
  if (tab) activateTab(tab, window.location.hash);
});


// ------------------------------------------------------------- live admin
function fillLiveForm() {
  if (!currentConfig || !liveTikTokInput) return;
  const settings = currentConfig.settings || {};
  liveTikTokInput.value = settings.live_tiktok_user || '';
  liveTwitchInput.value = settings.live_twitch_channel || '';
  liveAutoStart.checked = settings.live_auto_start !== false;
}

function setLiveHint(text) {
  if (liveHint) liveHint.textContent = text;
}

function setLiveStatus(text, tone) {
  if (!liveStatus) return;
  liveStatus.textContent = text || '';
  liveStatus.classList.remove('is-ok', 'is-warn', 'is-bad');
  if (tone) liveStatus.classList.add('is-' + tone);
}

function renderLiveAdmin(bridge, live) {
  if (!liveBadge) return;
  const running = Boolean(bridge && bridge.running);
  const dependencies = bridge ? bridge.dependencies !== false : true;
  if (!dependencies) {
    liveBadge.textContent = 'faltan dependencias';
    liveBadge.className = 'system-badge is-bad';
    setLiveHint('Instala el puente una vez: npm --prefix live-bridge install');
  } else {
    liveBadge.textContent = running ? 'en vivo' : 'detenido';
    liveBadge.className = 'system-badge ' + (running ? 'is-ok' : 'is-muted');
  }
  if (liveState) {
    const parts = [];
    if (running) {
      parts.push('corriendo');
      if (bridge.pid) parts.push('PID ' + bridge.pid);
      const sources = bridge.sources || {};
      const names = [
        ...(sources.tiktok || []).map((name) => 'TikTok @' + name),
        ...(sources.twitch || []).map((name) => 'Twitch #' + name),
      ];
      if (names.length) parts.push(names.join(' · '));
    } else if (bridge && bridge.error) {
      parts.push(bridge.error);
    } else {
      parts.push('detenido');
    }
    liveState.textContent = parts.join(' · ');
  }
  const platforms = Object.entries((live && live.platforms) || {});
  const connected = platforms.filter(([, stats]) => stats.connected).map(([name]) => name);
  if (livePlatformsEl) {
    livePlatformsEl.textContent = platforms.length
      ? platforms.map(([name, stats]) => name + (stats.connected ? '' : ' (inactiva)')).join(', ')
      : '—';
  }
  if (liveViewers) liveViewers.textContent = live && live.viewers != null ? String(live.viewers) : '—';
  if (liveLikes) liveLikes.textContent = live && live.likes ? String(live.likes) : '—';
  if (liveFollowers) {
    const count = Number((live && live.followers) || 0);
    const names = (live && Array.isArray(live.follower_names) && live.follower_names) || [];
    liveFollowers.textContent = count ? count + (names.length ? ' · ' + names.join(', ') : '') : '—';
  }
  if (liveViewerNames) {
    const names = (live && Array.isArray(live.viewer_names) && live.viewer_names) || [];
    liveViewerNames.textContent = names.length ? names.join(', ') : '—';
  }
  if (liveGift) liveGift.textContent = (live && live.recent_gift) || '—';
  if (liveActivity) {
    liveActivity.textContent = live && Array.isArray(live.recent_activity) && live.recent_activity.length
      ? live.recent_activity.join('; ')
      : '—';
  }
  if (liveStartButton) liveStartButton.disabled = running || !dependencies;
  if (liveStopButton) liveStopButton.disabled = !running;
  if (dependencies && !platforms.length) {
    setLiveHint('Escribe tu usuario de TikTok o tu canal de Twitch, guarda e inicia el puente.');
  } else if (connected.length) {
    setLiveHint('Conectado a ' + connected.join(', ') + '. El agente ya recibe comentarios y métricas reales.');
  }
}

async function refreshLiveAdmin() {
  try {
    const [bridge, live] = await Promise.all([request('/api/live/bridge'), request('/api/live')]);
    renderLiveAdmin(bridge.ok ? bridge.body : null, live.ok ? live.body : null);
  } catch (_) {
    // the orchestrator is restarting; the next tick retries
  }
}

async function saveLiveSettings() {
  setLiveStatus('Guardando…');
  const patch = {
    live_tiktok_user: liveTikTokInput.value.trim(),
    live_twitch_channel: liveTwitchInput.value.trim(),
    live_auto_start: liveAutoStart.checked,
  };
  const response = await request('/api/config', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(patch),
  });
  if (!response.ok) {
    setLiveStatus(response.body.error || 'No se pudo guardar', 'error');
    return;
  }
  currentConfig = response.body.config || currentConfig;
  fillLiveForm();
  setLiveStatus('Nombres guardados.', 'ok');
  await refreshLiveAdmin();
}

async function bridgeAction(action) {
  setLiveStatus(action === 'start' ? 'Iniciando el puente…' : 'Deteniendo…');
  const response = await request('/api/live/bridge', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ action }),
  });
  const bridge = response.body.bridge || null;
  const live = await request('/api/live');
  renderLiveAdmin(bridge, live.ok ? live.body : null);
  if (!response.ok) {
    const tail = bridge && Array.isArray(bridge.log_tail) && bridge.log_tail.length ? ' · ' + bridge.log_tail.join(' | ') : '';
    setLiveStatus((response.body.error || 'No se pudo cambiar el estado') + tail, 'error');
    return;
  }
  setLiveStatus(action === 'start' ? 'Puente iniciado.' : 'Puente detenido.', 'ok');
}
async function request(path, options) {
  const response = await fetch(path, options);
  const body = await response.json().catch(() => ({}));
  return { ok: response.ok, status: response.status, body };
}

function setStatus(text, tone) {
  statusEl.textContent = text;
  statusEl.classList.remove('is-ok', 'is-error');
  if (tone) statusEl.classList.add('is-' + tone);
}

function setBadge(element, tone, label) {
  if (!element) return;
  element.textContent = label;
  element.classList.remove('is-ok', 'is-warn', 'is-bad', 'is-muted');
  element.classList.add('is-' + (tone || 'muted'));
}

function setProvider(label, state) {
  if (label) providerLabel.textContent = label;
  if (state) providerState.textContent = state;
  if (!providerDot) return;
  providerDot.classList.remove('is-ok', 'is-warn', 'is-bad');
  const normalized = String(state || '').toLowerCase();
  providerDot.classList.add(
    normalized === 'listo' ? 'is-ok' : normalized === 'degradado' ? 'is-warn' : normalized ? 'is-bad' : 'is-ok',
  );
}

// ------------------------------------------------------------------ settings
function renderProviderSelect() {
  const select = document.getElementById('cfg-provider');
  if (!select) return;
  const previous = select.value;
  const options = providerOptions(currentConfig);
  select.replaceChildren(
    ...options.map((option) => {
      const element = document.createElement('option');
      element.value = option.value;
      element.textContent = option.configured ? option.label : option.label + ' (sin clave)';
      element.disabled = option.disabled;
      return element;
    }),
  );
  if ([...select.options].some((option) => option.value === previous && !option.disabled)) {
    select.value = previous;
  }
}

function applyModelSelection(selected) {
  const select = document.getElementById('cfg-model');
  const custom = document.getElementById('cfg-model-custom');
  const hint = document.getElementById('cfg-model-hint');
  if (!select) return;
  const view = buildModelOptions(modelCatalog, selected);
  select.replaceChildren(
    ...view.options.map((option) => {
      const element = document.createElement('option');
      element.value = option.value;
      element.textContent = option.label;
      return element;
    }),
  );
  select.value = view.selectValue;
  if (custom) {
    custom.hidden = view.selectValue !== '__custom__';
    custom.value = view.customValue;
  }
  if (hint) hint.textContent = modelCatalogHint(modelCatalog);
}

async function loadModels(provider, selected) {
  const select = document.getElementById('cfg-model');
  if (select) {
    select.disabled = true;
    select.replaceChildren(new Option('Cargando modelos…', ''));
  }
  const response = await request('/api/models?provider=' + encodeURIComponent(provider || 'opencode'));
  modelCatalog = response.ok
    ? response.body
    : { provider, models: [], default_model: '', error: 'no se pudieron cargar los modelos' };
  if (select) select.disabled = false;
  applyModelSelection(selected);
}

function setupModelField() {
  const select = document.getElementById('cfg-model');
  const custom = document.getElementById('cfg-model-custom');
  if (!select || !custom) return;
  select.addEventListener('change', () => {
    custom.hidden = select.value !== '__custom__';
    if (custom.hidden) custom.value = '';
    else custom.focus();
  });
}

function fillForm() {
  if (!currentConfig) return;
  const values = settingsFormValues(currentConfig);
  for (const [field, id] of Object.entries(FIELD_IDS)) {
    if (field === 'model') continue;
    const element = document.getElementById(id);
    if (!element) continue;
    const value = values[field];
    element.value = value === null || value === undefined ? '' : String(value);
  }
  renderProviderSelect();
  applyModelSelection(values.model);
}

function readForm() {
  const values = {};
  for (const [field, id] of Object.entries(FIELD_IDS)) {
    if (field === 'model') continue;
    const element = document.getElementById(id);
    values[field] = element ? element.value : '';
  }
  const select = document.getElementById('cfg-model');
  const custom = document.getElementById('cfg-model-custom');
  values.model = select && select.value === '__custom__' ? (custom ? custom.value : '') : (select ? select.value : '');
  return values;
}

function clearFieldErrors() {
  document.querySelectorAll('.system-field input, .system-field select').forEach((element) => {
    element.classList.remove('is-invalid');
  });
  errorsEl.replaceChildren();
  errorsEl.hidden = true;
}

function showErrors(errors) {
  clearFieldErrors();
  if (!errors.length) return;
  errorsEl.replaceChildren(
    ...errors.map((error) => {
      const item = document.createElement('li');
      item.textContent = error.field ? error.field + ': ' + error.message : error.message;
      if (error.field && FIELD_IDS[error.field]) {
        document.getElementById(FIELD_IDS[error.field]).classList.add('is-invalid');
      }
      return item;
    }),
  );
  errorsEl.hidden = false;
}

function renderSecrets() {
  const container = document.getElementById('cfg-secrets');
  if (!container || !currentConfig) return;
  container.replaceChildren(
    ...secretChips(currentConfig).map((chip) => {
      const element = document.createElement('span');
      element.className = 'config-chip ' + (chip.ok ? 'is-ok' : 'is-missing');
      element.textContent = chip.name + (chip.ok ? ' ✓' : ' ✗');
      return element;
    }),
  );
  const paths = document.getElementById('cfg-paths');
  if (paths) {
    paths.textContent =
      'Configuración: ' + currentConfig.paths.settings + ' · Memoria: ' + currentConfig.paths.memory;
  }
}

function renderEffective() {
  if (!currentConfig) return;
  voiceSpec.textContent = formatVoice(currentConfig);
  const brain = document.getElementById('cfg-brain-status');
  if (brain) brain.textContent = formatBrain(currentConfig);
  const voice = document.getElementById('cfg-voice-status');
  if (voice) {
    const effective = currentConfig.effective.voice;
    voice.textContent =
      'Activo: ' + effective.model + ' · ' + Number(effective.speed).toFixed(2) + 'x · expresividad ' + effective.expressivity;
  }
  const provider = currentConfig.effective.provider || {};
  setProvider(provider.label, provider.state);
}

async function loadConfig() {
  setStatus('Cargando configuración…');
  const { ok, body } = await request('/api/config');
  if (!ok) {
    setStatus('No se pudo leer la configuración del servidor', 'error');
    return;
  }
  currentConfig = body;
  const values = settingsFormValues(currentConfig);
  renderProviderSelect();
  await loadModels(values.provider, values.model);
  fillForm();
  fillLiveForm();
  renderSecrets();
  renderEffective();
  setStatus('Configuración cargada', 'ok');
}

async function submitConfig(event) {
  event.preventDefault();
  const { ok, patch, errors } = parseSettingsForm(readForm());
  if (!ok) {
    showErrors(errors);
    setStatus('Revisa los campos marcados', 'error');
    return;
  }
  setStatus('Guardando…');
  const response = await request('/api/config', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(patch),
  });
  if (!response.ok) {
    showErrors([{ field: null, message: response.body.error || 'no se pudo guardar' }]);
    setStatus('No se pudo guardar', 'error');
    return;
  }
  clearFieldErrors();
  currentConfig = response.body.config || currentConfig;
  const values = settingsFormValues(currentConfig);
  await loadModels(values.provider, values.model);
  fillForm();
  fillLiveForm();
  renderSecrets();
  renderEffective();
  setStatus('Guardado y aplicado', 'ok');
}

async function resetConfig() {
  const response = await request('/api/config', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ reset: true }),
  });
  if (!response.ok) {
    setStatus(response.body.error || 'No se pudo restaurar', 'error');
    return;
  }
  currentConfig = response.body.config || currentConfig;
  const values = settingsFormValues(currentConfig);
  await loadModels(values.provider, values.model);
  fillForm();
  fillLiveForm();
  renderSecrets();
  renderEffective();
  setStatus('Valores restaurados desde el entorno', 'ok');
}

// ------------------------------------------------------------- agent telemetry
function renderAgentPanel() {
  if (!lastTelemetry) return;
  const view = buildAgentView(lastTelemetry, Date.now());
  if (!agentRows) return;
  const elapsed = Date.now() - lastTelemetryAt;
  const remaining = Math.max(0, Number(lastTelemetry.next_evaluation_ms || 0) - elapsed);
  const buildRow = (row) => {
    const item = document.createElement('div');
    item.dataset.key = row.key;
    const label = document.createElement('dt');
    label.textContent = row.label;
    const value = document.createElement('dd');
    value.dataset.key = row.key;
    value.className = row.tone ? 'is-' + row.tone : '';
    value.textContent = row.key === 'next' ? 'en ' + Math.max(0, Math.ceil(remaining / 1000)) + ' s' : row.value;
    value.title = value.textContent;
    item.append(label, value);
    return item;
  };
  const primary = view.rows.filter((row) => PRIMARY_AGENT_ROWS.includes(row.key));
  const secondary = view.rows.filter((row) => !PRIMARY_AGENT_ROWS.includes(row.key));
  agentRows.replaceChildren(...primary.map(buildRow));
  if (agentRowsMore) agentRowsMore.replaceChildren(...secondary.map(buildRow));
  setBadge(document.getElementById('agent-provider-badge'), view.provider.tone, view.provider.label);
  if (lastTelemetry.live_elapsed_secs !== undefined) {
    document.getElementById('kpi-uptime').textContent = liveElapsedLabel(lastTelemetry);
  }
  setProvider(lastTelemetry.provider, lastTelemetry.provider_state);
}

function applyTelemetry(telemetry) {
  lastTelemetry = telemetry;
  lastTelemetryAt = Date.now();
  renderAgentPanel();
}

function updateCountdown() {
  if (!lastTelemetry || !agentRows) return;
  const row = agentRows.querySelector('dd[data-key="next"]');
  if (!row) return;
  const elapsed = Date.now() - lastTelemetryAt;
  const remaining = Math.max(0, Number(lastTelemetry.next_evaluation_ms || 0) - elapsed);
  row.textContent = 'en ' + Math.max(0, Math.ceil(remaining / 1000)) + ' s';
}

setInterval(updateCountdown, 500);

// ---------------------------------------------------------------- live state
function highlightExpression(key) {
  document.querySelectorAll('.vl-expr').forEach((label) => {
    const selected = label.dataset.expr === key;
    label.classList.toggle('is-selected', selected);
    const input = label.querySelector('input');
    if (input) input.checked = selected;
  });
}

const EXPRESSION_LABELS = {
  alegre: 'Alegre',
  carismatica: 'Carismática',
  confiada: 'Confiada',
  pensativa: 'Pensativa',
  sorprendida: 'Sorprendida',
  preocupada: 'Preocupada',
};
const exprLockState = document.getElementById('expr-lock-state');
const exprAutoButton = document.getElementById('expr-auto');
const orientationButtons = Array.from(document.querySelectorAll('[data-orientation]'));
let expressionLocked = false;
let lockedExpression = null;
let orientationMode = 'three_quarter';

function expressionLabel(key) {
  return EXPRESSION_LABELS[key] || key || '';
}

/** A card click pins the expression; the server keeps it for every following turn until «Automático». */
function setExpressionLock(locked, expression = null) {
  expressionLocked = Boolean(locked);
  lockedExpression = expressionLocked ? expression : null;
  if (exprLockState) {
    exprLockState.textContent = expressionLocked ? 'Fija: ' + expressionLabel(lockedExpression) : 'Automático';
    exprLockState.classList.remove('is-ok', 'is-warn', 'is-muted');
    exprLockState.classList.add(expressionLocked ? 'is-ok' : 'is-muted');
  }
  exprAutoButton?.classList.toggle('is-active', !expressionLocked);
  if (expressionLocked && lockedExpression) highlightExpression(lockedExpression);
}

async function refreshExpressionLock() {
  try {
    const response = await request('/api/expression', { cache: 'no-store' });
    if (response.ok && response.body) {
      setExpressionLock(Boolean(response.body.locked), response.body.expression || null);
    }
  } catch (_) {}
}

async function unlockExpression() {
  setExpressionLock(false);
  await request('/api/expression', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ expression: 'auto', unlock: true }),
  });
}

function applyOrientation(mode) {
  orientationMode = ['three_quarter', 'front', 'auto'].includes(mode) ? mode : 'auto';
  orientationButtons.forEach((button) => {
    button.classList.toggle('is-active', button.dataset.orientation === orientationMode);
  });
}

async function setOrientation(mode) {
  applyOrientation(mode);
  await request('/api/orientation', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ mode: orientationMode }),
  });
}

async function refreshOrientation() {
  try {
    const response = await request('/api/orientation', { cache: 'no-store' });
    if (response.ok && response.body && response.body.mode) applyOrientation(response.body.mode);
  } catch (_) {}
}

function highlightMode(mode) {
  activeMode = mode;
  document.querySelectorAll('.mode-btn').forEach((button) => {
    button.classList.toggle('is-active', button.dataset.mode === mode);
  });
  const badge = document.getElementById('kpi-mode');
  if (badge) badge.textContent = MODE_LABELS[mode] || mode;
}

// Host of the demo portal (DEMO_APP_BASE_URL on the server), shown in the route status line.
let demoHost = 'net.localhost:8080';
fetch('/api/demo')
  .then((response) => response.json())
  .then((demo) => { if (demo.url) demoHost = new URL(demo.url).host; })
  .catch(() => {});

function highlightRoute(route) {
  document.querySelectorAll('.erp-nav-btn').forEach((button) => {
    button.classList.toggle('is-active', button.dataset.route === route);
  });
  if (sessionRoute) sessionRoute.textContent = route;
  const status = document.getElementById('route-status');
  if (status) status.textContent = 'Pantalla solicitada: ' + demoHost + route;
}

// Valentina's voice also plays here (the chat simulator lives on this page), unless the floating app or a stage tab
// is already playing it: then this page stays quiet so the voice is never heard twice.
const voice = new VoiceStream();
const studioPlaying = watchVoicePlayers();
const voiceStatus = document.getElementById('voice-status');
// The floating macOS app plays the live voice on its own and is outside this browser's tab presence: ask the server
// whether it is running so this page never doubles the audio.
let companionPlaying = false;
let voiceMuted = false;

function setVoiceMuted(muted) {
  voiceMuted = Boolean(muted);
  voice.setMuted(voiceMuted);
  showVoiceStatus();
}

async function refreshVoiceMute() {
  try {
    const response = await request('/api/voice', { cache: 'no-store' });
    if (response.ok && response.body && typeof response.body.muted === 'boolean' && response.body.muted !== voiceMuted) {
      setVoiceMuted(response.body.muted);
    }
  } catch (_) {}
}

async function refreshCompanionPlayer() {
  try {
    const response = await request('/api/desktop', { cache: 'no-store' });
    companionPlaying = Boolean(response.ok && response.body.companion && response.body.companion.running);
  } catch (_) {
    companionPlaying = false;
  }
}

const voicePlayingElsewhere = () => studioPlaying() || companionPlaying;

function showVoiceStatus() {
  if (!voiceStatus) return;
  voiceStatus.textContent = voiceMuted
    ? 'Voz: silenciada por el operador. Usa el botón de voz del escritorio o del menú ✦ para activarla.'
    : companionPlaying
      ? 'Voz: suena en la app Valentina (escritorio).'
      : studioPlaying()
        ? 'Voz: suena en otra ventana en vivo.'
        : voice.running
          ? 'Voz: suena en esta página.'
          : 'Voz: haz clic en cualquier parte de esta página para escucharla aquí.';
}
setInterval(showVoiceStatus, 1500);
setInterval(refreshCompanionPlayer, 5000);
setInterval(refreshVoiceMute, 2000);
showVoiceStatus();
refreshCompanionPlayer();
refreshVoiceMute();

function playVoice(packet) {
  if (packet.kind === 'voice') {
    setVoiceMuted(Boolean(packet.muted));
    return;
  }
  if (packet.kind === 'audio_chunk') {
    if (!voicePlayingElsewhere()) voice.pushChunk(packet);
    return;
  }
  if (packet.cue && packet.streaming && packet.turn_id !== undefined) {
    if (voicePlayingElsewhere()) voice.stop();
    else voice.startTurn(packet.turn_id);
  }
}

function applyPacket(packet) {
  if (!packet) return;
  playVoice(packet);
  if (packet.kind === 'audio_chunk') return;
  if (packet.kind === 'voice') return;
  if (packet.kind === 'orientation') return applyOrientation(packet.mode);
  if (packet.kind === 'agent') return applyTelemetry(packet.agent);
  if (packet.kind === 'route') return highlightRoute(packet.route);

  if (!packet.cue) {
    if (packet.mode) highlightMode(packet.mode);
    if (packet.active_route) highlightRoute(packet.active_route);
    applyTelemetry(packet.agent);
    return;
  }

  if (packet.mode) highlightMode(packet.mode);
  const expression = packet.active_expression || packet.cue.emotion;
  if (expression) highlightExpression(expressionLocked && lockedExpression ? lockedExpression : expression);
  if (packet.active_route) highlightRoute(packet.active_route);
  if (packet.stats) {
    document.getElementById('kpi-questions').textContent = packet.stats.questions_answered;
    document.getElementById('kpi-idle').textContent = packet.stats.idle_segments_spoken;
    document.getElementById('kpi-leads').textContent = packet.stats.interested_leads;
  }
  directorJson.textContent = JSON.stringify(packet.cue, null, 2);
  applyTelemetry(packet.agent);
}

fetch('/api/state')
  .then((response) => response.json())
  .then(applyPacket)
  .catch(() => {});

const events = new EventSource('/api/events');
events.onmessage = (event) => {
  try {
    applyPacket(JSON.parse(event.data));
  } catch (_) {}
};

// ------------------------------------------------------------------- controls
async function lockExpression(expression) {
  const speakPreview = document.getElementById('speak-on-expr-toggle').checked;
  setExpressionLock(true, expression);
  await request('/api/expression', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ expression, intensity: 0.9, speak_preview: speakPreview }),
  });
}

document.querySelectorAll('input[name="vl-expression"]').forEach((input) => {
  input.addEventListener('change', async () => {
    if (!input.checked) return;
    await lockExpression(input.value);
  });
});

// Clicking the already-selected card after «Auto» must pin it again; a radio change alone does not fire in that case.
document.querySelectorAll('.vl-expr').forEach((label) => {
  label.addEventListener('click', async () => {
    const input = label.querySelector('input');
    if (!input || !input.checked) return;
    if (expressionLocked && lockedExpression === input.value) return;
    await lockExpression(input.value);
  });
});

exprAutoButton?.addEventListener('click', unlockExpression);
orientationButtons.forEach((button) => {
  button.addEventListener('click', () => setOrientation(button.dataset.orientation));
});

async function submitComment(username, text) {
  const status = document.getElementById('chat-status');
  if (!text) return;
  const response = await request('/api/comment', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username, text }),
  });
  if (!response.ok || !response.body.accepted) {
    status.textContent = 'Comentario descartado: ' + (response.body.reason || 'moderación');
    return;
  }
  const queued = response.body.queued || 0;
  if (response.body.budget_exhausted) {
    // The agent spends no model call until the hourly token budget resets: the comment waits in the queue.
    const minutes = Math.max(1, Math.ceil((response.body.resume_in_secs || 0) / 60));
    status.textContent =
      'Comentario en cola (' + queued + '), pero se agotó el presupuesto de tokens por hora: Valentina vuelve a responder en ' +
      minutes + ' min (VALENTINA_TOKEN_BUDGET_HOUR en .env).';
    return;
  }
  status.textContent = 'Comentario aceptado (' + queued + ' en cola). La decisión llega por SSE.';
}

document.getElementById('chat-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const user = document.getElementById('chat-user');
  const text = document.getElementById('chat-text');
  const username = user.value.trim() || 'Espectador';
  const content = text.value.trim();
  text.value = '';
  await submitComment(username, content);
});

document.querySelectorAll('.chip-btn').forEach((button) => {
  button.addEventListener('click', async () => {
    document.getElementById('chat-user').value = button.dataset.user;
    await submitComment(button.dataset.user, button.dataset.question);
  });
});

document.querySelectorAll('.mode-btn').forEach((button) => {
  button.addEventListener('click', async () => {
    highlightMode(button.dataset.mode);
    await request('/api/mode', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ mode: button.dataset.mode }),
    });
  });
});

document.getElementById('btn-next-turn').addEventListener('click', () => request('/api/next-turn', { method: 'POST' }));
document.getElementById('btn-cancel-action').addEventListener('click', () => request('/api/agent/cancel', { method: 'POST' }));

document.querySelectorAll('.erp-nav-btn').forEach((button) => {
  button.addEventListener('click', async () => {
    const response = await request('/api/route', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ route: button.dataset.route }),
    });
    if (response.ok) highlightRoute(button.dataset.route);
    else {
      const status = document.getElementById('route-status');
      if (status) status.textContent = response.body.error || 'Ruta no autorizada';
    }
  });
});

document.getElementById('config-form').addEventListener('submit', submitConfig);
document.getElementById('cfg-reload').addEventListener('click', loadConfig);
document.getElementById('cfg-reset').addEventListener('click', resetConfig);
document.getElementById('cfg-provider').addEventListener('change', async () => {
  await loadModels(document.getElementById('cfg-provider').value, '');
});
setupModelField();

const liveSaveButton = document.getElementById('live-save');
if (liveSaveButton) liveSaveButton.addEventListener('click', () => void saveLiveSettings());
if (liveStartButton) liveStartButton.addEventListener('click', () => void bridgeAction('start'));
if (liveStopButton) liveStopButton.addEventListener('click', () => void bridgeAction('stop'));
void refreshLiveAdmin();
setInterval(() => void refreshLiveAdmin(), 5_000);
highlightExpression('carismatica');
setExpressionLock(false);
refreshExpressionLock();
refreshOrientation();
activateTab(TAB_HASHES[window.location.hash] || 'operacion');
loadConfig();
