// Desktop desk: Valentina is its own floating macOS app and the demo runs in a real Chrome window.
// This page only reports status and opens/focuses the two apps; it never embeds the character or the portal.

const providerDot = document.getElementById('provider-dot');
const providerLabel = document.getElementById('provider-label');
const providerState = document.getElementById('provider-state');
const voiceSpec = document.getElementById('voice-spec');
const companionBadge = document.getElementById('companion-badge');
const companionState = document.getElementById('companion-state');
const companionPath = document.getElementById('companion-path');
const companionHint = document.getElementById('companion-hint');
const companionMessage = document.getElementById('companion-message');
const chromeBadge = document.getElementById('chrome-badge');
const chromeBrowser = document.getElementById('chrome-browser');
const chromeState = document.getElementById('chrome-state');
const chromeRoute = document.getElementById('chrome-route');
const chromePortal = document.getElementById('chrome-portal');
const chromeHint = document.getElementById('chrome-hint');
const chromeMessage = document.getElementById('chrome-message');
const lastSpeech = document.getElementById('last-speech');
const turnRoute = document.getElementById('turn-route');
const turnAction = document.getElementById('turn-action');
const turnCapability = document.getElementById('turn-capability');
const turnVoice = document.getElementById('turn-voice');
const turnMode = document.getElementById('turn-mode');
const voiceButton = document.getElementById('btn-voice');
const voiceButtonLabel = document.getElementById('btn-voice-label');
const voiceState = document.getElementById('voice-state');
const liveBadge = document.getElementById('live-badge');
const livePlatforms = document.getElementById('live-platforms');
const liveViewers = document.getElementById('live-viewers');
const liveLikes = document.getElementById('live-likes');
const liveGift = document.getElementById('live-gift');
const liveHint = document.getElementById('live-hint');

let demo = null;
let mirrorReachable = false;
let voiceMuted = false;
let voiceAudio = 'unknown';

const ACTION_LABELS = {
  open_route: 'abrir pantalla',
  open_demo_module: 'abrir módulo',
  pos_sale: 'armar venta POS',
  pos_pay: 'cobrar venta',
  send_receipt_email: 'enviar comprobante',
  close_dialog: 'cerrar ventana',
  search_product: 'buscar producto',
  lookup_ruc_or_dni: 'consultar RUC',
  open_tab: 'abrir pestaña',
  click_text: 'clic',
  scroll: 'desplazar',
  reset_demo: 'volver al panel',
  logout_demo: 'cerrar sesión demo',
  login_demo: 'iniciar sesión demo',
};

function setBadge(element, text, tone = 'muted') {
  if (!element) return;
  element.textContent = text;
  element.classList.remove('is-ok', 'is-warn', 'is-bad', 'is-muted');
  element.classList.add('is-' + tone);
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


// Live chat sources are optional: the bridge posts normalized events to /api/live/events. This card only reports.
function renderLive(body) {
  if (!liveBadge) return;
  const platforms = Object.entries(body?.platforms || {});
  const connected = platforms.filter(([, stats]) => stats.connected).map(([name]) => name);
  setBadge(liveBadge, connected.length ? connected.length + ' en vivo' : 'sin fuente', connected.length ? 'ok' : 'muted');
  if (livePlatforms) {
    livePlatforms.textContent = platforms.length
      ? platforms.map(([name, stats]) => name + (stats.connected ? '' : ' (inactiva)')).join(', ')
      : '—';
  }
  if (liveViewers) liveViewers.textContent = body?.viewers ?? '—';
  if (liveLikes) liveLikes.textContent = body?.likes ? body.likes : '—';
  if (liveGift) liveGift.textContent = body?.recent_gift || '—';
  const liveFollowersEl = document.getElementById('live-followers');
  if (liveFollowersEl) {
    const count = Number(body?.followers || 0);
    const names = Array.isArray(body?.follower_names) ? body.follower_names : [];
    liveFollowersEl.textContent = count ? count + (names.length ? ' · ' + names.join(', ') : '') : '—';
  }
  const liveViewerNamesEl = document.getElementById('live-viewer-names');
  if (liveViewerNamesEl) {
    const names = Array.isArray(body?.viewer_names) ? body.viewer_names : [];
    liveViewerNamesEl.textContent = names.length ? names.join(', ') : '—';
  }
  const liveActivityEl = document.getElementById('live-activity');
  if (liveActivityEl) {
    liveActivityEl.textContent = Array.isArray(body?.recent_activity) && body.recent_activity.length
      ? body.recent_activity.join('; ')
      : '—';
  }
  if (liveHint) {
    liveHint.textContent = platforms.length
      ? 'Los comentarios de estas plataformas ya pasan por la cola moderada del agente.'
      : 'Sin conectores activos: arranca npm --prefix live-bridge start con LIVE_TIKTOK_USER o LIVE_TWITCH_CHANNEL.';
  }
}

async function refreshLive() {
  try {
    const response = await fetch('/api/live', { cache: 'no-store' });
    if (response.ok) renderLive(await response.json());
  } catch (_) {
    // the orchestrator is restarting; the next tick retries
  }
}
function formatAction(action) {
  if (!action) return '—';
  if (typeof action === 'string') return action;
  const tool = action.tool || '';
  if (tool === 'open_route') return 'abrir ' + (action.route || 'pantalla');
  if (tool === 'open_demo_module') return 'abrir ' + (action.module || 'módulo');
  return ACTION_LABELS[tool] || tool;
}

async function request(path, options) {
  const response = await fetch(path, options);
  const body = await response.json().catch(() => ({}));
  return { ok: response.ok, status: response.status, body };
}

function post(path) {
  return request(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
}

function say(element, text, tone) {
  if (!element) return;
  element.textContent = text;
  element.classList.remove('is-ok', 'is-error');
  if (tone) element.classList.add('is-' + tone);
}

function applyVoiceState(muted, audio = 'unknown') {
  voiceMuted = Boolean(muted);
  voiceAudio = audio || 'unknown';
  if (voiceButton) {
    voiceButton.setAttribute('aria-pressed', String(voiceMuted));
    voiceButton.classList.toggle('is-muted', voiceMuted);
    voiceButton.title = voiceMuted
      ? 'Activar la voz de Valentina'
      : audio && audio !== 'running' && audio !== 'unknown'
        ? 'El audio está en estado «' + audio + '»; pulsa para reanudarlo'
        : 'Silenciar la voz de Valentina';
  }
  if (voiceButtonLabel) voiceButtonLabel.textContent = voiceMuted ? 'Activar voz' : 'Silenciar voz';
  if (voiceState) {
    voiceState.textContent = voiceMuted
      ? 'silenciada'
      : audio && audio !== 'running' && audio !== 'unknown'
        ? 'audio ' + audio
        : 'activa';
  }
}

async function refreshVoice() {
  if (!voiceButton) return;
  try {
    const { ok, body } = await request('/api/voice', { cache: 'no-store' });
    if (ok && typeof body.muted === 'boolean') applyVoiceState(body.muted, body.audio || 'unknown');
  } catch (_) {}
}

async function toggleVoice() {
  // If the audio context drifted to suspended/interrupted, a click first asks the stage to resume it without muting.
  if (!voiceMuted && voiceAudio !== 'running' && voiceAudio !== 'unknown') {
    try {
      await request('/api/voice', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ muted: false }),
      });
    } catch (_) {}
    await refreshVoice();
    return;
  }
  const next = !voiceMuted;
  applyVoiceState(next, voiceAudio);
  try {
    await request('/api/voice', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ muted: next }),
    });
  } catch (_) {
    applyVoiceState(!next, voiceAudio);
  }
  await refreshVoice();
}

async function refreshCompanion() {
  let response;
  try {
    response = await request('/api/desktop', { cache: 'no-store' });
  } catch (_) {
    setBadge(companionBadge, 'sin datos', 'warn');
    companionState.textContent = 'servidor sin respuesta';
    return;
  }
  const { ok, body } = response;
  if (!ok) {
    setBadge(companionBadge, 'sin datos', 'warn');
    companionState.textContent = 'servidor sin respuesta';
    return;
  }
  const companion = body.companion || {};
  companionPath.textContent = companion.path ? companion.path.split('/').slice(-1)[0] : '—';
  companionPath.title = companion.path || '';
  if (!companion.built) {
    setBadge(companionBadge, 'no compilada', 'warn');
    companionState.textContent = 'compílala con ./companion/build.sh';
    companionHint.textContent = 'La app flotante todavía no está construida: ./companion/build.sh y se abre sola.';
  } else if (companion.running) {
    setBadge(companionBadge, 'activa', 'ok');
    companionState.textContent = 'flotando en el escritorio';
    companionHint.textContent = 'Arrástrala desde cualquier punto, o usa el menú ✦ de la barra para tamaño, sonido y salir.';
  } else {
    setBadge(companionBadge, 'cerrada', 'warn');
    companionState.textContent = 'lista para abrir';
    companionHint.textContent = 'Ábrela con el botón o deja que el orquestador la inicie en el próximo arranque.';
  }
  if (body.demo) {
    try {
      if (body.demo.portal) chromePortal.textContent = new URL(body.demo.portal).host;
    } catch (_) {
      chromePortal.textContent = '—';
    }
    if (!body.demo.driver && body.demo.note) say(chromeMessage, body.demo.note, 'error');
  }
}

async function refreshChrome() {
  if (!demo) {
    setBadge(chromeBadge, 'sin datos', 'warn');
    chromeState.textContent = 'servidor sin respuesta';
    chromeHint.textContent = 'No se pudo leer la configuración del demo; recarga la página.';
    return;
  }
  try {
    const response = await fetch(demo.mirror + '/status', { cache: 'no-store' });
    if (!response.ok) throw new Error('status ' + response.status);
    const status = await response.json();
    mirrorReachable = true;
    const route = status.route || '—';
    chromeRoute.textContent = route;
    chromeBrowser.textContent = status.browser === 'chrome' ? 'Google Chrome (ventana real)' : 'Chromium';
    if (status.status === 'live') {
      setBadge(chromeBadge, 'en vivo', 'ok');
      chromeState.textContent = 'mostrando ' + route;
    } else if (status.status === 'login_required' || status.status === 'login_failed') {
      setBadge(chromeBadge, 'pide login', 'warn');
      chromeState.textContent = 'revisa las credenciales demo';
    } else if (status.status === 'starting') {
      setBadge(chromeBadge, 'abriendo', 'warn');
      chromeState.textContent = 'iniciando Chrome…';
    } else {
      setBadge(chromeBadge, 'con error', 'bad');
      chromeState.textContent = status.error || 'revisa el log del demo';
    }
    chromeHint.textContent = status.login === 'auto'
      ? 'La sesión demo se inicia sola con las credenciales de .env.'
      : 'Sin credenciales automáticas: inicia sesión una vez con el perfil del navegador.';
  } catch (error) {
    mirrorReachable = false;
    setBadge(chromeBadge, 'detenido', 'bad');
    chromeState.textContent = 'no responde en ' + demo.mirror;
    chromeHint.textContent = 'Pulsa «Reabrir demo» para lanzar la ventana de Chrome otra vez.';
  }
}

function applyState(packet) {
  if (!packet) return;
  if (packet.voice_model) {
    const speed = Number(packet.voice_speed || 0).toFixed(2).replace(/0+$/, '').replace(/\.$/, '');
    voiceSpec.textContent = packet.voice_model + (speed ? ' · ' + speed + 'x' : '');
  }
  if (packet.agent) {
    setProvider(packet.agent.provider, packet.agent.provider_state);
    turnCapability.textContent = packet.agent.capability || '—';
  }
  const modeLabels = { automatic: 'Automático', manual: 'Manual', paused: 'Pausado' };
  if (packet.mode) turnMode.textContent = modeLabels[packet.mode] || packet.mode;
  if (packet.active_route) turnRoute.textContent = packet.active_route;
  const cue = packet.cue || {};
  if (cue.speech) lastSpeech.textContent = cue.speech;
  const action = (cue.actions || [])[0];
  turnAction.textContent = formatAction(action);
  if (cue.speech) turnVoice.textContent = packet.voice_model || '—';
}

async function companionAction(message, path) {
  say(companionMessage, message);
  try {
    const { ok, body } = await post(path);
    say(companionMessage, ok ? (body.running === false ? 'La app no quedó activa.' : 'Valentina al frente.') : (body.error || 'No se pudo abrir la app.'), ok ? 'ok' : 'error');
  } catch (_) {
    say(companionMessage, 'No se pudo hablar con el servidor.', 'error');
  }
  await refreshCompanion();
}

if (voiceButton) voiceButton.addEventListener('click', toggleVoice);
setInterval(refreshVoice, 3000);
refreshVoice();

document.getElementById('btn-open-companion').addEventListener('click', () => companionAction('Abriendo Valentina…', '/api/companion/launch'));
document.getElementById('btn-focus-companion').addEventListener('click', () => companionAction('Trayendo a Valentina…', '/api/companion/focus'));
document.getElementById('btn-reload-companion').addEventListener('click', () => companionAction('Volviendo a abrir a Valentina…', '/api/companion/launch'));

document.getElementById('btn-focus-chrome').addEventListener('click', async () => {
  if (!demo || !mirrorReachable) {
    say(chromeMessage, 'El navegador demo no está abierto.', 'error');
    return;
  }
  try {
    const { ok, body } = await request(demo.mirror + '/focus', { method: 'POST' });
    say(chromeMessage, ok ? 'Chrome demo al frente.' : (body.error || 'No se pudo enfocar Chrome.'), ok ? 'ok' : 'error');
  } catch (_) {
    say(chromeMessage, 'No se pudo hablar con el navegador demo.', 'error');
  }
});

document.getElementById('btn-restart-chrome').addEventListener('click', async () => {
  say(chromeMessage, 'Reabriendo Chrome demo…');
  try {
    const { ok, body } = await post('/api/demo/restart');
    say(chromeMessage, ok ? 'Chrome demo abierto.' : (body.error || 'No se pudo reabrir.'), ok ? 'ok' : 'error');
  } catch (_) {
    say(chromeMessage, 'No se pudo hablar con el servidor.', 'error');
  }
  await new Promise((resolve) => setTimeout(resolve, 2500));
  await Promise.all([refreshChrome(), refreshCompanion()]);
});

async function boot() {
  const demoResponse = await request('/api/demo', { cache: 'no-store' }).catch(() => null);
  if (demoResponse && demoResponse.ok) demo = demoResponse.body;
  if (demo && demo.mirror) {
    chromeHint.textContent = 'La ventana de Chrome se abre con el orquestador; el personaje no se muestra dentro.';
  }
  await Promise.all([refreshCompanion(), refreshChrome()]);
  setInterval(refreshCompanion, 5000);
  setInterval(refreshChrome, 4000);

  fetch('/api/state')
    .then((response) => response.json())
    .then(applyState)
    .catch(() => {});
  const events = new EventSource('/api/events');
  events.onerror = () => {};
  events.onmessage = (event) => {
    try {
      applyState(JSON.parse(event.data));
    } catch (_) {}
  };
}

boot();

void refreshLive();
setInterval(() => void refreshLive(), 10_000);
