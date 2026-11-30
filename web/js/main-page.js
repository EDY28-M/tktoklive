// Live studio page (admin theme): the 3D presenter and the demo browser the audience sees.
// Operator controls live in /config.

import { ValentinaAvatarStage } from '/js/avatar-stage.js';

const DEFAULT_ROUTE = '/dashboard';
let erpBase = 'http://net.localhost:8080';
const MODE_LABELS = { automatic: 'Automático', manual: 'Manual', paused: 'Pausado' };
const MODE_TONES = { automatic: 'is-ok', manual: 'is-warn', paused: 'is-bad' };

const canvas = document.getElementById('avatar-canvas');
const subtitleEl = document.getElementById('speech-subtitle');
const expressionEl = document.getElementById('live-expression');
const sceneEl = document.getElementById('active-scene-label');
const routeBadge = document.getElementById('active-route-badge');
const urlPill = document.getElementById('erp-url-pill');
const openTab = document.getElementById('open-erp-tab');
const iframe = document.getElementById('erp-live-frame');
const modeBadge = document.getElementById('live-mode-badge');
const uptimeEl = document.getElementById('live-uptime');
const voiceSpec = document.getElementById('voice-spec');
const arkitBadge = document.getElementById('arkit-ready-badge');
const providerDot = document.getElementById('provider-dot');
const providerLabel = document.getElementById('provider-label');
const providerState = document.getElementById('provider-state');

const browserPanel = iframe ? iframe.closest('.system-panel') : null;

// The billing portal sends X-Frame-Options: SAMEORIGIN, so a cross-origin iframe stays blank. The server probes the
// headers and the page shows a clean fallback instead of a broken frame (OBS can still capture the portal directly).
async function configureBrowserPanel() {
  try {
    const response = await fetch('/api/demo');
    const demo = await response.json();
    if (demo.url) {
      erpBase = demo.url;
      urlPill.textContent = demo.url + (currentRoute || DEFAULT_ROUTE);
      openTab.href = demo.url + (currentRoute || DEFAULT_ROUTE);
    }
    if (demo.embeddable) return;
    if (!browserPanel) return;
    const fallback = document.createElement('div');
    fallback.className = 'vl-embed-fallback';
    fallback.innerHTML =
      '<svg class="sys-icon" aria-hidden="true"><use href="/vendor/sunat/images/system-icons.svg#monitor"></use></svg>' +
      '<h3>Vista previa no disponible</h3>' +
      '<p>' + (demo.reason || 'El portal no permite vista embebida.') + '</p>' +
      '<p class="system-field-hint">Para la transmisión, OBS captura esta pantalla directamente. Aquí puedes abrirla en una ventana aparte.</p>' +
      '<a class="system-button system-button-primary" href="' + demo.url + (currentRoute || DEFAULT_ROUTE) + '" target="_blank" rel="noopener">Abrir portal en ventana</a>';
    iframe.remove();
    const body = browserPanel.querySelector('.vl-browser-body') || browserPanel;
    body.append(fallback);
  } catch (error) {
    // keep the iframe: the panel is a monitor, not a dependency of the show
  }
}

// The 3D renderer needs WebGL; if the browser/GPU cannot provide it the studio still serves the live panel and the
// embedded preview, only without the avatar.
let stage = null;
try {
  stage = new ValentinaAvatarStage(canvas, {
    transparent: false,
    enableOrbit: false,
    onReady: (info) => {
      arkitBadge.textContent = '3D GLB · ' + info.morphCount + ' morphs';
    },
  });
} catch (error) {
  arkitBadge.textContent = '3D no disponible';
}

const avatar = stage || {
  playTurn() {},
  pushAudioChunk() {},
};

let currentRoute = null;

function syncRoute(routePath) {
  const route = routePath || DEFAULT_ROUTE;
  if (route === currentRoute) return;
  currentRoute = route;
  const url = erpBase + route;
  routeBadge.textContent = route;
  routeBadge.title = url;
  urlPill.textContent = url;
  openTab.href = url;
  if (iframe && iframe.isConnected) iframe.src = url;
}

function setMode(mode) {
  if (!mode) return;
  modeBadge.textContent = MODE_LABELS[mode] || mode;
  modeBadge.classList.remove('is-ok', 'is-warn', 'is-bad', 'is-muted');
  modeBadge.classList.add(MODE_TONES[mode] || 'is-muted');
  const kpi = document.getElementById('kpi-mode');
  if (kpi) kpi.textContent = MODE_LABELS[mode] || mode;
}

function setVoice(source) {
  const model = source.voice_model || 'flux-valentina-es';
  const speed = Number(source.voice_speed);
  const expressivity = Number(source.voice_expressivity);
  const speedLabel = Number.isFinite(speed) ? speed.toFixed(1) + 'x' : '';
  const expLabel = Number.isFinite(expressivity) ? 'Exp ' + expressivity : '';
  voiceSpec.textContent = [model, speedLabel, expLabel].filter(Boolean).join(' · ');
}

function setUptime(seconds) {
  const value = Math.max(0, Number(seconds) || 0);
  const minutes = Math.floor(value / 60);
  const secs = Math.floor(value % 60);
  uptimeEl.textContent =
    minutes >= 60
      ? Math.floor(minutes / 60) + ' h ' + String(minutes % 60).padStart(2, '0') + ' min'
      : String(minutes).padStart(2, '0') + ':' + String(secs).padStart(2, '0');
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

function applyAgentTelemetry(agent) {
  if (!agent) return;
  setUptime(agent.live_elapsed_secs);
  setProvider(agent.provider, agent.provider_state);
}

function applyPacket(packet) {
  if (!packet) return;

  if (packet.kind === 'audio_chunk') {
    if (packet.subtitle) subtitleEl.textContent = packet.subtitle;
    return avatar.pushAudioChunk(packet);
  }
  if (packet.kind === 'route') return syncRoute(packet.route);
  if (packet.kind === 'agent') return applyAgentTelemetry(packet.agent);

  if (!packet.cue) {
    // /api/state payload when no full turn packet exists yet
    setMode(packet.mode);
    if (packet.voice_model !== undefined) setVoice(packet);
    if (packet.active_route) syncRoute(packet.active_route);
    applyAgentTelemetry(packet.agent);
    return;
  }

  setMode(packet.mode);
  if (packet.voice_model !== undefined) setVoice(packet);
  const expression = packet.active_expression || packet.cue.emotion;
  if (expression) expressionEl.textContent = expression;
  sceneEl.textContent = packet.cue.scene + ' · ' + packet.cue.sales_stage;
  if (packet.cue.speech) subtitleEl.textContent = packet.cue.speech;
  if (packet.active_route) syncRoute(packet.active_route);
  applyAgentTelemetry(packet.agent);
  avatar.playTurn(packet);
}

configureBrowserPanel();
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
