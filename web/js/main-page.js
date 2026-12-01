// Live studio page (admin theme): the 3D presenter and the demo browser the audience sees.
// Operator controls live in /config.

import { ValentinaAvatarStage } from '/js/avatar-stage.js';
import { announceVoicePlayer } from '/js/voice-stream.js';

const DEFAULT_ROUTE = '/dashboard';
let erpBase = 'http://net.localhost:8080';

const canvas = document.getElementById('avatar-canvas');
const subtitleEl = document.getElementById('speech-subtitle');
const iframe = document.getElementById('erp-live-frame');
const soundUnlock = document.getElementById('sound-unlock');
const providerDot = document.getElementById('provider-dot');
const providerLabel = document.getElementById('provider-label');
const providerState = document.getElementById('provider-state');

const browserPanel = iframe ? iframe.closest('.system-panel') : null;

// The billing portal sends X-Frame-Options: SAMEORIGIN, so a cross-origin iframe stays blank. The server probes the
// headers; when the portal cannot be embedded the panel shows the live mirror (demo-agent-ts/mirror.ts: a Chromium
// page on the portal that follows the same route events, streamed as MJPEG). If the mirror is not running the panel
// says how to start it and keeps retrying.
const MIRROR_RETRY_MS = 5000;

function mirrorFallback(demo) {
  const fallback = document.createElement('div');
  fallback.className = 'vl-embed-fallback';
  fallback.innerHTML =
    '<svg class="sys-icon" aria-hidden="true"><use href="/vendor/sunat/images/system-icons.svg#monitor"></use></svg>' +
    '<h3>Espejo del portal detenido</h3>' +
    '<p>El portal no permite vista embebida; la vista previa la da el espejo en vivo.</p>' +
    '<p class="system-field-hint">Inícialo con <code>npm --prefix demo-agent-ts run mirror</code>. Se conecta solo en cuanto arranque.</p>' +
    '<a class="system-button system-button-primary" href="' + demo.url + (currentRoute || DEFAULT_ROUTE) + '" target="_blank" rel="noopener">Abrir portal en ventana</a>';
  return fallback;
}

// The mirror renders the portal at the pane's exact aspect ratio, so the whole page fills the pane with nothing cut
// off at the bottom or letterboxed at the sides, whatever the screen size. The portal is drawn MIRROR_ZOOM x smaller
// than the pane (more of the system visible, text like a normal laptop browser, not magnified); the zoom only drifts
// from that when the mirror's size limits (MIN/MAX below, same as clampViewport in mirror.ts) would break the ratio.
const MIRROR_ZOOM = 0.85;
const MIRROR_MIN = { width: 1100, height: 620 };
const MIRROR_MAX = { width: 2560, height: 1440 };

function mirrorViewportFor(paneWidth, paneHeight) {
  let zoom = Math.max(MIRROR_ZOOM, paneWidth / MIRROR_MAX.width, paneHeight / MIRROR_MAX.height);
  zoom = Math.min(zoom, paneWidth / MIRROR_MIN.width, paneHeight / MIRROR_MIN.height);
  return { width: Math.round(paneWidth / zoom), height: Math.round(paneHeight / zoom) };
}

// Returns announce(): tell the mirror the pane size. Several studio windows can be open at once (another monitor,
// the desktop app's browser pane), each with its own pane size, and the mirror only has one viewport. So only the
// window the operator is actually using drives it: announcements happen on resize / stream (re)connect while the
// page is visible, and the periodic re-sync (which heals a restarted mirror or a stale size) runs only while the
// page has focus. Background windows never fight over the size.
function fitMirrorViewport(host, demo) {
  let timer = null;
  let sent = '';
  const visible = () => document.visibilityState === 'visible';
  const focused = () => visible() && document.hasFocus();
  const send = () => {
    timer = null;
    if (!visible() || host.clientWidth < 200 || host.clientHeight < 200) return;
    const { width, height } = mirrorViewportFor(host.clientWidth, host.clientHeight);
    const key = width + 'x' + height;
    if (key === sent) return;
    sent = key;
    fetch(demo.mirror + '/viewport?width=' + width + '&height=' + height, { method: 'POST' }).catch(() => {
      sent = ''; // mirror not running yet: retry on the next tick
    });
  };
  const announce = () => { sent = ''; send(); };
  new ResizeObserver(() => {
    clearTimeout(timer);
    timer = setTimeout(send, 350);
  }).observe(host);
  window.addEventListener('focus', announce);
  document.addEventListener('visibilitychange', () => { if (focused()) announce(); });
  setInterval(() => { if (focused()) announce(); }, MIRROR_RETRY_MS);
  send();
  return announce;
}

function mountMirror(body, demo) {
  const image = document.createElement('img');
  image.className = 'vl-browser-frame vl-mirror';
  image.alt = 'Facturador PRO 4 — demo en vivo';
  const fallback = mirrorFallback(demo);
  fallback.hidden = true;
  const host = document.createElement('div');
  host.className = 'vl-mirror-host';
  host.append(image, fallback);
  body.append(host);
  const announce = fitMirrorViewport(host, demo);
  let retry = null;
  let latestBoot = null; // start id the mirror reports now
  let streamBoot = null; // start id of the mirror this <img> is streaming from

  const showLive = (live) => {
    image.hidden = !live;
    fallback.hidden = live;
  };
  const connect = () => {
    retry = null;
    streamBoot = latestBoot;
    image.src = demo.mirror + '/mirror.mjpeg?t=' + Date.now();
  };
  const down = () => {
    showLive(false);
    if (!retry) retry = setTimeout(connect, MIRROR_RETRY_MS);
  };
  const readStatus = () =>
    fetch(demo.mirror + '/status', { cache: 'no-store' })
      .then((response) => (response.ok ? response.json() : null))
      .catch(() => null);
  // A stream is dead when the mirror restarted (new start id) or counts no viewer at all: a restart ends the MJPEG
  // response without firing `error`, and the <img> would stay blank (white pane) until a manual reload.
  const streamIsDead = (status) => image.hidden || status.boot !== streamBoot || status.clients === 0;

  const watch = async () => {
    const status = await readStatus();
    if (!status) return down();
    latestBoot = status.boot ?? null;
    if (retry || !streamIsDead(status)) return;
    connect();
  };

  image.addEventListener('load', () => {
    announce();
    showLive(true);
  });
  image.addEventListener('error', down);
  setInterval(watch, MIRROR_RETRY_MS);
  readStatus().then((status) => {
    latestBoot = status?.boot ?? null;
    connect();
  });
}

async function configureBrowserPanel() {
  try {
    const response = await fetch('/api/demo');
    const demo = await response.json();
    if (demo.url) erpBase = demo.url;
    if (demo.embeddable || !browserPanel || !demo.mirror) return;
    iframe.remove();
    mountMirror(browserPanel.querySelector('.vl-browser-body') || browserPanel, demo);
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
  });
} catch (error) {
  // no WebGL: the page still shows the subtitles and the demo browser
}

// The browser keeps audio blocked until the page gets a click or a key. Until then the stage offers a button, and
// once the voice can play here this page tells the other tabs (the configuration page with the chat simulator plays
// the voice itself only while no studio does).
const audioRunning = () => Boolean(stage && stage.audioCtx && stage.audioCtx.state === 'running');
if (stage) {
  stage.audioContext(); // starts right away when the browser already allows audio for this site
  announceVoicePlayer(audioRunning);
  if (soundUnlock) {
    soundUnlock.addEventListener('click', () => {
      stage.audioContext();
      soundUnlock.hidden = true;
    });
    const refresh = () => { soundUnlock.hidden = audioRunning(); };
    setInterval(refresh, 1000);
    setTimeout(refresh, 600);
  }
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
  if (iframe && iframe.isConnected) iframe.src = erpBase + route;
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
    if (packet.active_route) syncRoute(packet.active_route);
    applyAgentTelemetry(packet.agent);
    return;
  }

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
