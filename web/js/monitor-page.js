// Monitoring page: reads the local SQLite journal served by the portal mirror and falls back to the orchestrator's
// NDJSON when the mirror is offline. It never edits anything; it only shows what the audience asked, what Valentina
// answered, which actions ran and which errors appeared.

const rowsEl = document.getElementById('monitor-rows');
const emptyEl = document.getElementById('monitor-empty');
const sourceEl = document.getElementById('monitor-source');
const statusEl = document.getElementById('monitor-status');
const refreshBtn = document.getElementById('monitor-refresh');
const exportLink = document.getElementById('monitor-export');
const searchEl = document.getElementById('monitor-search');
const limitEl = document.getElementById('monitor-limit');
const tabs = Array.from(document.querySelectorAll('.vl-monitor-tab'));

const KPI = {
  comments: document.getElementById('kpi-comments'),
  commentsSub: document.getElementById('kpi-comments-sub'),
  turns: document.getElementById('kpi-turns'),
  turnsSub: document.getElementById('kpi-turns-sub'),
  actions: document.getElementById('kpi-actions'),
  actionsSub: document.getElementById('kpi-actions-sub'),
  errors: document.getElementById('kpi-errors'),
  errorsSub: document.getElementById('kpi-errors-sub'),
  latency: document.getElementById('kpi-latency'),
  tokens: document.getElementById('kpi-tokens'),
  tokensSub: document.getElementById('kpi-tokens-sub'),
};

const KIND_LABEL = {
  comment: 'Comentario',
  turn: 'Turno',
  action: 'Acción',
  error: 'Error',
  warning: 'Aviso',
  silence: 'Silencio',
  fallback: 'Respaldo',
  operator: 'Operador',
  audio: 'Audio',
  session_start: 'Sesión',
  session_meta: 'Sesión',
};

let mirror = '';
let kind = '';
let search = '';
let loading = false;
let timer = null;

const text = (value) => (value === null || value === undefined ? '' : String(value));
const formatTime = (milliseconds) => {
  const value = Number(milliseconds);
  if (!Number.isFinite(value) || value <= 0) return '—';
  try {
    return new Intl.DateTimeFormat('es-PE', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' }).format(new Date(value));
  } catch (_) {
    return new Date(value).toLocaleTimeString();
  }
};

function actionText(event) {
  if (Array.isArray(event.actions) && event.actions.length) {
    const tools = event.actions.map((action) => (action && typeof action === 'object' ? (action.tool || action.name || '') : text(action))).filter(Boolean);
    const route = event.route || event.actions.find((action) => action && action.route)?.route || '';
    return [tools.join(', '), route].filter(Boolean).join(' · ');
  }
  return event.tool || event.action || event.route || '';
}

function publicText(event) {
  const user = text(event.username || event.viewer).trim();
  const message = text(event.comment || event.question || event.text).trim();
  if (!user && !message) return '—';
  return [user ? user + ': ' : '', message].join('');
}

function systemText(event) {
  switch (event.kind) {
    case 'turn':
      return text(event.speech) || '—';
    case 'action':
      return [text(event.detail), text(event.error)].filter(Boolean).join(' · ') || '—';
    case 'error':
    case 'warning':
      return [text(event.category), text(event.message || event.error)].filter(Boolean).join(': ') || '—';
    case 'silence':
      return 'Valentina decidió no intervenir: ' + text(event.reason || 'silencio');
    case 'fallback':
      return 'Respuesta de respaldo: ' + text(event.reason || 'proveedor no disponible');
    case 'comment':
      return event.accepted === false ? 'Comentario rechazado: ' + text(event.reason || 'moderación') : 'Comentario aceptado y en cola';
    case 'operator':
      if (event.action === 'voice_mute') {
        return event.muted ? 'El operador silenció la voz de Valentina.' : 'El operador activó la voz de Valentina.';
      }
      if (event.action === 'expression_lock') {
        return 'Expresión fija: ' + text(event.expression) + ' · ' + text(event.intensity);
      }
      if (event.action === 'expression_unlock') return 'Expresión otra vez automática.';
      if (event.action === 'avatar_orientation') return 'Ángulo fijo: ' + text(event.mode);
      return text(event.action);
    case 'audio':
      return 'Contexto de audio: ' + text(event.state || '—') + (event.event ? ' · ' + text(event.event) : '');
    case 'session_start':
    case 'session_meta':
      return 'Inicio de sesión del agente';
    default:
      return '—';
  }
}

function statusFor(event) {
  if (event.kind === 'comment') {
    if (event.accepted === false) return { label: 'Rechazado', tone: 'bad' };
    return { label: 'Aceptado', tone: 'ok' };
  }
  if (event.kind === 'action') return event.ok ? { label: 'OK', tone: 'ok' } : { label: 'Falló', tone: 'bad' };
  if (event.kind === 'error') return { label: 'Error', tone: 'bad' };
  if (event.kind === 'warning') return { label: 'Aviso', tone: 'warn' };
  if (event.kind === 'fallback') return { label: 'Respaldo', tone: 'warn' };
  if (event.kind === 'silence') return { label: 'Silencio', tone: 'muted' };
  if (event.kind === 'operator') {
    if (event.action === 'expression_lock') return { label: 'Fija', tone: 'ok' };
    if (event.action === 'expression_unlock') return { label: 'Auto', tone: 'ok' };
    if (event.action === 'avatar_orientation') return { label: 'Ángulo', tone: 'ok' };
    return { label: event.muted ? 'Silencio' : 'Voz', tone: event.muted ? 'warn' : 'ok' };
  }
  if (event.kind === 'audio') return { label: event.state === 'running' ? 'Audio OK' : 'Audio ' + text(event.state), tone: event.state === 'running' ? 'ok' : 'warn' };
  if (event.kind === 'turn') {
    if (Array.isArray(event.warnings) && event.warnings.length) return { label: 'Con avisos', tone: 'warn' };
    return { label: 'OK', tone: 'ok' };
  }
  return { label: '—', tone: 'muted' };
}

function addCell(row, content, className) {
  const cell = document.createElement('td');
  if (content instanceof Node) cell.appendChild(content);
  else cell.textContent = content || '—';
  if (className) cell.classList.add(className);
  row.appendChild(cell);
}

function renderRows(events) {
  rowsEl.textContent = '';
  if (!events.length) {
    emptyEl.hidden = false;
    return;
  }
  emptyEl.hidden = true;
  for (const event of events) {
    const row = document.createElement('tr');
    const status = statusFor(event);
    row.className = 'vl-monitor-row is-' + status.tone;
    addCell(row, formatTime(event.ts_ms), 'vl-monitor-time');
    const kindCell = document.createElement('span');
    kindCell.className = 'vl-monitor-kind is-' + text(event.kind);
    kindCell.textContent = KIND_LABEL[event.kind] || text(event.kind) || 'Evento';
    addCell(row, kindCell);
    addCell(row, publicText(event), 'vl-monitor-public');
    addCell(row, systemText(event), 'vl-monitor-system');
    addCell(row, actionText(event), 'vl-monitor-action');
    const badge = document.createElement('span');
    badge.className = 'vl-monitor-status is-' + status.tone;
    badge.textContent = status.label;
    addCell(row, badge, 'vl-monitor-status-cell');
    row.title = JSON.stringify(event).slice(0, 1000);
    rowsEl.appendChild(row);
  }
}

function renderStats(stats) {
  KPI.comments.textContent = Number(stats.comments || 0).toLocaleString('es-PE');
  KPI.commentsSub.textContent = Number(stats.rejectedComments || 0) + ' rechazados';
  KPI.turns.textContent = Number(stats.turns || 0).toLocaleString('es-PE');
  KPI.turnsSub.textContent = Number(stats.silences || 0) + ' silencios · ' + Number(stats.fallbacks || 0) + ' respaldos';
  KPI.actions.textContent = Number(stats.failedActions || 0).toLocaleString('es-PE');
  KPI.actionsSub.textContent = Number(stats.actions || 0) + ' acciones en total';
  KPI.errors.textContent = Number(stats.errors || 0).toLocaleString('es-PE');
  KPI.errorsSub.textContent = 'errores y avisos del agente';
  KPI.latency.textContent = stats.averageLatencyMs ? Math.round(Number(stats.averageLatencyMs) / 100) / 10 + ' s' : '—';
  const tokensIn = Number(stats.tokensIn || 0);
  const tokensOut = Number(stats.tokensOut || 0);
  KPI.tokens.textContent = tokensIn + tokensOut ? (tokensIn + tokensOut).toLocaleString('es-PE') : '—';
  KPI.tokensSub.textContent = tokensIn.toLocaleString('es-PE') + ' / ' + tokensOut.toLocaleString('es-PE');
}

async function getJSON(url) {
  const response = await fetch(url, { cache: 'no-store' });
  if (!response.ok) throw new Error('HTTP ' + response.status);
  return response.json();
}

async function resolveMirror() {
  try {
    const demo = await getJSON('/api/demo');
    if (demo && demo.mirror) mirror = String(demo.mirror).replace(/\/+$/, '');
  } catch (_) {
    mirror = '';
  }
}

function params() {
  const query = new URLSearchParams();
  query.set('limit', limitEl.value || '200');
  if (kind) query.set('kind', kind);
  if (search) query.set('q', search);
  return query.toString();
}

async function load() {
  if (loading) return;
  loading = true;
  statusEl.textContent = 'Actualizando…';
  try {
    if (mirror) {
      try {
        const base = mirror + '/journal';
        const [stats, page] = await Promise.all([getJSON(base + '/stats'), getJSON(base + '/events?' + params())]);
        renderStats(stats);
        renderRows(Array.isArray(page.events) ? page.events : []);
        sourceEl.textContent = 'SQLite local: ' + (stats.dbPath || stats.jsonlPath || 'journal');
        if (stats.jsonlPath) sourceEl.title = 'NDJSON: ' + stats.jsonlPath;
        exportLink.href = base + '/export';
        exportLink.download = 'valentina-conversaciones.jsonl';
        statusEl.textContent = 'Actualizado ' + new Date().toLocaleTimeString('es-PE', { hourCycle: 'h23' }) + ' · ' + Number(page.total || 0) + ' eventos';
        loading = false;
        return;
      } catch (_) {
        // Mirror offline: fall back to the orchestrator's NDJSON.
      }
    }
    const page = await getJSON('/api/conversations?limit=' + encodeURIComponent(limitEl.value || '200'));
    const events = Array.isArray(page.events) ? page.events.slice().reverse() : [];
    const filtered = events.filter((event) => {
      if (kind === 'conversation' && !['comment', 'turn', 'silence', 'fallback'].includes(event.kind)) return false;
      if (kind === 'actions' && event.kind !== 'action') return false;
      if (kind === 'errors' && !(event.kind === 'error' || event.kind === 'warning' || event.ok === false)) return false;
      if (search) {
        const haystack = JSON.stringify(event).toLowerCase();
        if (!haystack.includes(search.toLowerCase())) return false;
      }
      return true;
    });
    const turns = events.filter((event) => event.kind === 'turn');
    const latency = turns.reduce((sum, event) => sum + Number(event.latency_ms || 0), 0) / Math.max(turns.length, 1);
    renderStats({
      comments: events.filter((event) => event.kind === 'comment').length,
      rejectedComments: events.filter((event) => event.kind === 'comment' && event.accepted === false).length,
      turns: turns.length,
      actions: events.filter((event) => event.kind === 'action').length,
      failedActions: events.filter((event) => event.kind === 'action' && event.ok === false).length,
      errors: events.filter((event) => event.kind === 'error' || event.kind === 'warning').length,
      silences: events.filter((event) => event.kind === 'silence').length,
      fallbacks: events.filter((event) => event.kind === 'fallback').length,
      averageLatencyMs: latency,
      tokensIn: turns.reduce((sum, event) => sum + Number(event.tokens_in || 0), 0),
      tokensOut: turns.reduce((sum, event) => sum + Number(event.tokens_out || 0), 0),
    });
    renderRows(filtered);
    sourceEl.textContent = 'NDJSON local (espejo no disponible): ' + (page.path || '—');
    exportLink.href = '/api/conversations/export';
    exportLink.download = 'valentina-conversaciones.jsonl';
    statusEl.textContent = 'Actualizado ' + new Date().toLocaleTimeString('es-PE', { hourCycle: 'h23' }) + ' · modo sin SQLite';
  } catch (error) {
    statusEl.textContent = 'No se pudo leer el historial: ' + (error.message || error);
    sourceEl.textContent = 'Revisa que el orquestador y el espejo estén activos.';
  } finally {
    loading = false;
  }
}

function schedule() {
  if (timer) clearInterval(timer);
  timer = setInterval(load, 5000);
}

tabs.forEach((tab) => {
  tab.addEventListener('click', () => {
    tabs.forEach((other) => other.classList.toggle('is-active', other === tab));
    kind = tab.dataset.kind || '';
    load();
  });
});

let searchTimer = null;
searchEl.addEventListener('input', () => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    search = searchEl.value.trim();
    load();
  }, 300);
});
limitEl.addEventListener('change', load);
refreshBtn.addEventListener('click', load);
document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible') load(); });

resolveMirror().then(() => {
  load();
  schedule();
});
