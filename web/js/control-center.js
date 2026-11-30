import { ValentinaAvatarStage } from '/js/avatar-stage.js';
import { buildAgentView, liveElapsedLabel } from '/js/agent-panel.js';

const canvas = document.getElementById('avatar-canvas');
const erpBase = 'http://net.localhost:8080';

const stage = new ValentinaAvatarStage(canvas, {
  transparent: false,
  enableOrbit: true,
  onTelemetry: (t) => {
    document.getElementById('bar-jaw').style.width = `${Math.round(t.jawOpen * 100)}%`;
    document.getElementById('bar-funnel').style.width = `${Math.round(t.mouthFunnel * 100)}%`;
    document.getElementById('bar-pucker').style.width = `${Math.round(t.mouthPucker * 100)}%`;
    document.getElementById('bar-smile').style.width = `${Math.round(t.mouthSmile * 100)}%`;
    document.getElementById('bar-blink').style.width = `${Math.round(t.eyeBlink * 100)}%`;
  },
  onReady: (info) => {
    const badge = document.getElementById('arkit-ready-badge');
    if (badge) badge.textContent = `3D GLB · ${info.morphCount} morphs`;
  },
});

function highlightExpressionButton(exprKey) {
  document.querySelectorAll('.expr-btn').forEach((btn) => {
    btn.classList.toggle('is-active', btn.dataset.expr === exprKey);
  });
}

function highlightModeButton(mode) {
  document.querySelectorAll('.mode-btn').forEach((btn) => {
    btn.classList.toggle('is-active', btn.dataset.mode === mode);
  });
}

function syncErpRoute(routePath) {
  const cleanRoute = routePath || '/dashboard';
  const fullUrl = `${erpBase}${cleanRoute}`;
  document.getElementById('active-route-badge').textContent = `net.localhost:8080${cleanRoute}`;
  document.getElementById('erp-url-pill').textContent = fullUrl;
  document.getElementById('open-erp-tab').href = fullUrl;

  const iframe = document.getElementById('erp-live-frame');
  if (iframe && iframe.dataset.currentRoute !== cleanRoute) {
    iframe.dataset.currentRoute = cleanRoute;
    iframe.src = fullUrl;
  }

  document.querySelectorAll('.erp-nav-btn').forEach((btn) => {
    btn.classList.toggle('is-active', btn.dataset.route === cleanRoute);
  });
}

// --- Agent intelligence panel -------------------------------------------------
let lastTelemetry = null;
let lastTelemetryAt = 0;

function setBadge(element, tone, label) {
  if (!element) return;
  element.textContent = label;
  element.classList.remove('is-ok', 'is-warn', 'is-bad', 'is-muted');
  element.classList.add(`is-${tone || 'muted'}`);
}

function renderAgentPanel() {
  if (!lastTelemetry) return;
  const view = buildAgentView(lastTelemetry, Date.now());
  document.getElementById('agent-intent').textContent =
    lastTelemetry.intent ? `${lastTelemetry.capability ?? lastTelemetry.intent}` : '—';
  document.getElementById('agent-topic').textContent = lastTelemetry.topic ?? '—';
  document.getElementById('agent-live').textContent = liveElapsedLabel(lastTelemetry);
  setBadge(document.getElementById('agent-provider-badge'), view.provider.tone, view.provider.label);

  const container = document.getElementById('agent-rows');
  if (!container) return;
  const elapsedSinceUpdate = Date.now() - lastTelemetryAt;
  const remaining = Math.max(0, Number(lastTelemetry.next_evaluation_ms ?? 0) - elapsedSinceUpdate);
  container.replaceChildren(
    ...view.rows.map((row) => {
      const item = document.createElement('div');
      item.className = 'agent-row';
      item.dataset.key = row.key;
      const label = document.createElement('span');
      label.className = 'agent-label';
      label.textContent = row.label;
      const value = document.createElement('span');
      value.className = `agent-value${row.tone ? ` is-${row.tone}` : ''}`;
      value.textContent = row.key === 'next' ? `en ${Math.max(0, Math.ceil(remaining / 1000))} s` : row.value;
      item.append(label, value);
      return item;
    }),
  );
}

function applyAgentTelemetry(telemetry) {
  lastTelemetry = telemetry;
  lastTelemetryAt = Date.now();
  renderAgentPanel();
}

function updateAgentCountdown() {
  if (!lastTelemetry) return;
  const row = document.querySelector('#agent-rows .agent-row[data-key="next"] .agent-value');
  if (!row) return;
  const elapsed = Date.now() - lastTelemetryAt;
  const remaining = Math.max(0, Number(lastTelemetry.next_evaluation_ms ?? 0) - elapsed);
  row.textContent = `en ${Math.max(0, Math.ceil(remaining / 1000))} s`;
}

setInterval(updateAgentCountdown, 500);

function applyBroadcastPacket(pkt) {
  if (pkt?.kind === 'agent' && pkt.agent) {
    applyAgentTelemetry(pkt.agent);
    return;
  }
  if (pkt?.kind === 'audio_chunk') {
    if (pkt.subtitle) document.getElementById('speech-subtitle').textContent = pkt.subtitle;
    return stage.pushAudioChunk(pkt);
  }
  if (!pkt || !pkt.cue) return;
  const sp = pkt.voice_speed !== undefined ? pkt.voice_speed.toFixed(1) : '0.6';
  const ex = pkt.voice_expressivity !== undefined ? pkt.voice_expressivity : -1;
  document.getElementById('voice-spec').textContent = `${pkt.voice_model} · ${sp}x · Exp ${ex}`;

  highlightModeButton(pkt.mode);
  if (pkt.stats) {
    document.getElementById('kpi-questions').textContent = pkt.stats.questions_answered;
    document.getElementById('kpi-idle').textContent = pkt.stats.idle_segments_spoken;
    document.getElementById('kpi-leads').textContent = pkt.stats.interested_leads;
  }

  if (pkt.agent) applyAgentTelemetry(pkt.agent);
  document.getElementById('active-scene-label').textContent = `${pkt.cue.scene} · ${pkt.cue.sales_stage}`;
  document.getElementById('speech-subtitle').textContent = pkt.cue.speech;
  document.getElementById('director-json').textContent = JSON.stringify(pkt.cue, null, 2);

  if (pkt.active_expression) {
    highlightExpressionButton(pkt.active_expression);
  }
  syncErpRoute(pkt.active_route);
  stage.playTurn(pkt);
}

// 1. Expression buttons (6 character-sheet moods)
document.querySelectorAll('.expr-btn').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const expr = btn.dataset.expr;
    const speakPreview = document.getElementById('speak-on-expr-toggle').checked;
    highlightExpressionButton(expr);
    stage.setExpression(expr, 0.90);

    try {
      const res = await fetch('/api/expression', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ expression: expr, intensity: 0.90, speak_preview: speakPreview }),
      });
      const pkt = await res.json();
      if (pkt && pkt.cue) applyBroadcastPacket(pkt);
    } catch (_) {}
  });
});

// 2. Framing buttons (Medium / Portrait)
document.querySelectorAll('.framing-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('.framing-btn').forEach((b) => b.classList.remove('is-active'));
    btn.classList.add('is-active');
    stage.setFraming(btn.dataset.frame);
  });
});

// 3. Operating Mode buttons
document.querySelectorAll('.mode-btn').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const mode = btn.dataset.mode;
    highlightModeButton(mode);
    await fetch('/api/mode', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ mode }),
    });
  });
});

// 4. Agent buttons: force an evaluation or cancel the current action
document.getElementById('btn-next-turn').addEventListener('click', async () => {
  await fetch('/api/next-turn', { method: 'POST' });
});

document.getElementById('btn-cancel-action').addEventListener('click', async () => {
  await fetch('/api/agent/cancel', { method: 'POST' });
});

// 5. Chat Form & Quick Scenario Chips
async function submitViewerComment(username, text) {
  if (!text) return;
  const status = document.getElementById('chat-status');
  try {
    const res = await fetch('/api/comment', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ username, text }),
    });
    const pkt = await res.json();
    if (!res.ok || !pkt.accepted) {
      if (status) status.textContent = `Comentario descartado: ${pkt.reason ?? 'moderación'}`;
      return;
    }
    if (status) status.textContent = `Comentario aceptado (${pkt.queued} en cola). La decisión llega por SSE.`;
  } catch (_) {
    if (status) status.textContent = 'No se pudo enviar el comentario al orquestador.';
  }
}

document.getElementById('chat-form').addEventListener('submit', async (ev) => {
  ev.preventDefault();
  const userEl = document.getElementById('chat-user');
  const textEl = document.getElementById('chat-text');
  const username = userEl.value.trim() || 'Espectador';
  const text = textEl.value.trim();
  textEl.value = '';
  await submitViewerComment(username, text);
});

document.querySelectorAll('.chip-btn').forEach((btn) => {
  btn.addEventListener('click', async () => {
    document.getElementById('chat-user').value = btn.dataset.user;
    await submitViewerComment(btn.dataset.user, btn.dataset.question);
  });
});

// 6. Manual ERP Module Quick Jump
document.querySelectorAll('.erp-nav-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    syncErpRoute(btn.dataset.route);
  });
});

// Initial bootstrap + real-time SSE synchronization
fetch('/api/state').then((r) => r.json()).then(applyBroadcastPacket).catch(() => {});

const sse = new EventSource('/api/events');
sse.onmessage = (ev) => {
  try {
    applyBroadcastPacket(JSON.parse(ev.data));
  } catch (_) {}
};
