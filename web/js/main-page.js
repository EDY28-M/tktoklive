// Live studio page: the 3D presenter and the demo browser. No operator controls here (those live in /config).

import { ValentinaAvatarStage } from '/js/avatar-stage.js';

const ERP_BASE = 'http://net.localhost:8080';
const DEFAULT_ROUTE = '/dashboard';
const MODE_LABELS = { automatic: 'Automático', manual: 'Manual', paused: 'Pausado' };

const canvas = document.getElementById('avatar-canvas');
const subtitleEl = document.getElementById('speech-subtitle');
const expressionEl = document.getElementById('live-expression');
const sceneEl = document.getElementById('active-scene-label');
const routeBadge = document.getElementById('active-route-badge');
const urlPill = document.getElementById('erp-url-pill');
const openTab = document.getElementById('open-erp-tab');
const iframe = document.getElementById('erp-live-frame');
const modeBadge = document.getElementById('live-mode-badge');
const voiceSpec = document.getElementById('voice-spec');
const arkitBadge = document.getElementById('arkit-ready-badge');

const stage = new ValentinaAvatarStage(canvas, {
  transparent: false,
  enableOrbit: false,
  onReady: (info) => {
    arkitBadge.textContent = '3D GLB · ' + info.morphCount + ' morphs';
  },
});

let currentRoute = null;

function syncRoute(routePath) {
  const route = routePath || DEFAULT_ROUTE;
  if (route === currentRoute) return;
  currentRoute = route;
  const url = ERP_BASE + route;
  routeBadge.textContent = 'net.localhost:8080' + route;
  urlPill.textContent = url;
  openTab.href = url;
  iframe.src = url;
}

function setMode(mode) {
  if (!mode) return;
  modeBadge.textContent = MODE_LABELS[mode] || mode;
  modeBadge.classList.toggle('is-manual', mode === 'manual');
  modeBadge.classList.toggle('is-paused', mode === 'paused');
}

function setVoice(source) {
  const model = source.voice_model || 'flux-valentina-es';
  const speed = Number(source.voice_speed);
  const expressivity = Number(source.voice_expressivity);
  const speedLabel = Number.isFinite(speed) ? speed.toFixed(1) + 'x' : '';
  const expLabel = Number.isFinite(expressivity) ? 'Exp ' + expressivity : '';
  voiceSpec.textContent = [model, speedLabel, expLabel].filter(Boolean).join(' · ');
}

function applyPacket(packet) {
  if (!packet) return;

  if (packet.kind === 'audio_chunk') {
    if (packet.subtitle) subtitleEl.textContent = packet.subtitle;
    return stage.pushAudioChunk(packet);
  }
  if (packet.kind === 'route') return syncRoute(packet.route);
  if (packet.kind === 'agent') return;

  if (!packet.cue) {
    // /api/state payload when no full turn packet exists yet
    setMode(packet.mode);
    if (packet.voice_model !== undefined) setVoice(packet);
    if (packet.active_route) syncRoute(packet.active_route);
    return;
  }

  setMode(packet.mode);
  if (packet.voice_model !== undefined) setVoice(packet);
  const expression = packet.active_expression || packet.cue.emotion;
  if (expression) expressionEl.textContent = expression;
  sceneEl.textContent = packet.cue.scene + ' · ' + packet.cue.sales_stage;
  if (packet.cue.speech) subtitleEl.textContent = packet.cue.speech;
  if (packet.active_route) syncRoute(packet.active_route);
  stage.playTurn(packet);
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
