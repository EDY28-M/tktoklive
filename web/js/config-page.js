// Configuration page: operator controls, agent telemetry and runtime settings.
// The live studio (/ ) only shows the face and the demo browser; everything else is here.

import { buildAgentView, liveElapsedLabel } from '/js/agent-panel.js';
import {
  formatBrain,
  formatVoice,
  parseSettingsForm,
  providerDefaultModel,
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

const statusEl = document.getElementById('cfg-status');
const errorsEl = document.getElementById('cfg-errors');
const agentRows = document.getElementById('agent-rows');
const modeBadge = document.getElementById('cfg-mode-badge');
const voiceSpec = document.getElementById('voice-spec');
const directorJson = document.getElementById('director-json');

let currentConfig = null;
let lastTelemetry = null;
let lastTelemetryAt = 0;
let activeMode = 'automatic';
let activeExpression = null;
let activeRoute = '/dashboard';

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

function renderModelHints() {
  const modelInput = document.getElementById('cfg-model');
  const datalist = document.getElementById('cfg-model-options');
  const options = providerOptions(currentConfig);
  datalist.replaceChildren(
    ...options
      .filter((option) => option.defaultModel)
      .map((option) => {
        const element = document.createElement('option');
        element.value = option.defaultModel;
        element.label = option.value;
        return element;
      }),
  );
  const selected = document.getElementById('cfg-provider').value;
  const defaultModel = providerDefaultModel(currentConfig, selected);
  modelInput.placeholder = defaultModel ? 'por defecto: ' + defaultModel : 'modelo del proveedor';
}

function fillForm() {
  if (!currentConfig) return;
  const values = settingsFormValues(currentConfig);
  for (const [field, id] of Object.entries(FIELD_IDS)) {
    const element = document.getElementById(id);
    if (!element) continue;
    const value = values[field];
    element.value = value === null || value === undefined ? '' : String(value);
  }
  renderProviderSelect();
  renderModelHints();
}

function readForm() {
  const values = {};
  for (const [field, id] of Object.entries(FIELD_IDS)) {
    const element = document.getElementById(id);
    values[field] = element ? element.value : '';
  }
  return values;
}

function clearFieldErrors() {
  document.querySelectorAll('.config-field input, .config-field select').forEach((element) => {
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
}

async function loadConfig() {
  setStatus('Cargando configuración…');
  const { ok, body } = await request('/api/config');
  if (!ok) {
    setStatus('No se pudo leer la configuración del servidor', 'error');
    return;
  }
  currentConfig = body;
  fillForm();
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
  fillForm();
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
  fillForm();
  renderSecrets();
  renderEffective();
  setStatus('Valores restaurados desde el entorno', 'ok');
}

// ------------------------------------------------------------- agent telemetry
function renderAgentPanel() {
  if (!lastTelemetry) return;
  const view = buildAgentView(lastTelemetry, Date.now());
  const container = agentRows;
  if (!container) return;
  const elapsed = Date.now() - lastTelemetryAt;
  const remaining = Math.max(0, Number(lastTelemetry.next_evaluation_ms || 0) - elapsed);
  container.replaceChildren(
    ...view.rows.map((row) => {
      const item = document.createElement('div');
      item.className = 'agent-row';
      item.dataset.key = row.key;
      const label = document.createElement('span');
      label.className = 'agent-label';
      label.textContent = row.label;
      const value = document.createElement('span');
      value.className = 'agent-value' + (row.tone ? ' is-' + row.tone : '');
      value.textContent = row.key === 'next' ? 'en ' + Math.max(0, Math.ceil(remaining / 1000)) + ' s' : row.value;
      item.append(label, value);
      return item;
    }),
  );
  setBadge(document.getElementById('agent-provider-badge'), view.provider.tone, view.provider.label);
  if (lastTelemetry.live_elapsed_secs !== undefined) {
    modeBadge.textContent = 'live ' + liveElapsedLabel(lastTelemetry);
  }
}

function applyTelemetry(telemetry) {
  lastTelemetry = telemetry;
  lastTelemetryAt = Date.now();
  renderAgentPanel();
}

function updateCountdown() {
  if (!lastTelemetry) return;
  const row = agentRows && agentRows.querySelector('.agent-row[data-key="next"] .agent-value');
  if (!row) return;
  const elapsed = Date.now() - lastTelemetryAt;
  const remaining = Math.max(0, Number(lastTelemetry.next_evaluation_ms || 0) - elapsed);
  row.textContent = 'en ' + Math.max(0, Math.ceil(remaining / 1000)) + ' s';
}

setInterval(updateCountdown, 500);

// ---------------------------------------------------------------- live state
function highlightExpression(key) {
  activeExpression = key;
  document.querySelectorAll('.expr-btn').forEach((button) => {
    button.classList.toggle('is-active', button.dataset.expr === key);
  });
}

function highlightMode(mode) {
  activeMode = mode;
  document.querySelectorAll('.mode-btn').forEach((button) => {
    button.classList.toggle('is-active', button.dataset.mode === mode);
  });
}

function highlightRoute(route) {
  activeRoute = route;
  document.querySelectorAll('.erp-nav-btn').forEach((button) => {
    button.classList.toggle('is-active', button.dataset.route === route);
  });
  const status = document.getElementById('route-status');
  if (status) status.textContent = 'Pantalla solicitada: net.localhost:8080' + route;
}

function applyPacket(packet) {
  if (!packet) return;
  if (packet.kind === 'audio_chunk') return;
  if (packet.kind === 'agent') return applyTelemetry(packet.agent);
  if (packet.kind === 'route') return highlightRoute(packet.route);

  if (!packet.cue) {
    if (packet.mode) highlightMode(packet.mode);
    if (packet.active_route) highlightRoute(packet.active_route);
    return;
  }

  if (packet.mode) highlightMode(packet.mode);
  const expression = packet.active_expression || packet.cue.emotion;
  if (expression) highlightExpression(expression);
  if (packet.active_route) highlightRoute(packet.active_route);
  if (packet.stats) {
    document.getElementById('kpi-questions').textContent = packet.stats.questions_answered;
    document.getElementById('kpi-idle').textContent = packet.stats.idle_segments_spoken;
    document.getElementById('kpi-leads').textContent = packet.stats.interested_leads;
  }
  directorJson.textContent = JSON.stringify(packet.cue, null, 2);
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
document.querySelectorAll('.expr-btn').forEach((button) => {
  button.addEventListener('click', async () => {
    const expression = button.dataset.expr;
    const speakPreview = document.getElementById('speak-on-expr-toggle').checked;
    highlightExpression(expression);
    await request('/api/expression', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ expression, intensity: 0.9, speak_preview: speakPreview }),
    });
  });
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
  status.textContent = 'Comentario aceptado (' + (response.body.queued || 0) + ' en cola). La decisión llega por SSE.';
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
document.getElementById('cfg-provider').addEventListener('change', renderModelHints);

loadConfig();
