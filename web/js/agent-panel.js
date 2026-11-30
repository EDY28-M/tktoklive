// Pure formatting for the agent intelligence panel.
//
// The dashboard shows only operational metadata: what Valentina decided, with which memory and at what cost. It never
// shows the model's private reasoning. Keeping the formatting pure makes it testable without a DOM (node --test).

const PROVIDER_STATES = {
  ready: { label: 'listo', tone: 'ok' },
  listo: { label: 'listo', tone: 'ok' },
  degradado: { label: 'degradado', tone: 'warn' },
  caído: { label: 'caído', tone: 'bad' },
  'solo contingencias': { label: 'solo contingencias', tone: 'muted' },
};

export function providerBadge(state) {
  const key = String(state ?? '').toLowerCase();
  const found = PROVIDER_STATES[key];
  return found ?? { label: String(state ?? '—'), tone: 'muted' };
}

export function formatMs(ms) {
  const value = Number(ms ?? 0);
  if (!Number.isFinite(value) || value <= 0) return '—';
  if (value < 1000) return `${Math.round(value)} ms`;
  return `${(value / 1000).toFixed(1)} s`;
}

export function formatDuration(secs) {
  const value = Number(secs ?? 0);
  if (!Number.isFinite(value) || value <= 0) return '—';
  if (value < 90) return `${Math.round(value)} s`;
  if (value < 3600) return `${Math.round(value / 60)} min`;
  const hours = Math.floor(value / 3600);
  const minutes = Math.round((value % 3600) / 60);
  return `${hours} h ${String(minutes).padStart(2, '0')} min`;
}

export function formatCountdown(ms) {
  const value = Math.max(0, Number(ms ?? 0));
  if (!Number.isFinite(value) || value <= 0) return 'ahora';
  if (value < 1000) return '<1 s';
  return `${Math.ceil(value / 1000)} s`;
}

export function toneForLatency(ms) {
  const value = Number(ms ?? 0);
  if (value <= 0) return 'muted';
  if (value <= 2500) return 'ok';
  if (value <= 5000) return 'warn';
  return 'bad';
}

/// Builds the rows of the panel from the telemetry event.
export function buildAgentView(telemetry, nowMs = Date.now()) {
  if (!telemetry) {
    return { rows: [], provider: providerBadge('—'), countdown: '—', updatedAt: nowMs };
  }
  const state = telemetry.provider_state ?? '';
  const users = Array.isArray(telemetry.recognized_users) && telemetry.recognized_users.length
    ? telemetry.recognized_users.join(', ')
    : 'ninguno todavía';
  const warnings = Array.isArray(telemetry.decision_warnings) ? telemetry.decision_warnings : [];
  const nextMs = Number(telemetry.next_evaluation_ms ?? 0);
  const rows = [
    { key: 'intent', label: 'Intención', value: telemetry.capability || telemetry.intent || '—' },
    { key: 'topic', label: 'Tema activo', value: telemetry.topic || '—' },
    { key: 'action', label: 'Acción seleccionada', value: telemetry.action || '—' },
    { key: 'expression', label: 'Expresión', value: telemetry.expression || '—' },
    { key: 'users', label: 'Usuarios reconocidos', value: users },
    {
      key: 'memory',
      label: 'Memoria recuperada',
      value: `${telemetry.memory_items ?? 0} ítems · ${telemetry.memory_users ?? 0} personas · ${telemetry.memory_episodes ?? 0} episodios`,
    },
    { key: 'next', label: 'Próxima evaluación', value: formatCountdown(nextMs) },
    {
      key: 'latency',
      label: 'Latencia LLM',
      value: `${formatMs(telemetry.llm_latency_ms)} · primer token ${formatMs(telemetry.first_token_ms)}`,
      tone: toneForLatency(telemetry.llm_latency_ms),
    },
    {
      key: 'tokens',
      label: 'Tokens',
      value: `${telemetry.tokens_in ?? 0} in / ${telemetry.tokens_out ?? 0} out · sesión ${telemetry.tokens_total_session ?? 0}`,
    },
    {
      key: 'repetitions',
      label: 'Repeticiones',
      value: String(telemetry.repetitions ?? 0),
      tone: Number(telemetry.repetitions ?? 0) > 0 ? 'warn' : 'ok',
    },
    {
      key: 'offer',
      label: 'Última mención comercial',
      value: telemetry.last_commercial_secs_ago != null ? `hace ${formatDuration(telemetry.last_commercial_secs_ago)}` : 'sin menciones',
    },
    {
      key: 'provider',
      label: 'Estado del proveedor',
      value: telemetry.provider_last_error
        ? `${telemetry.provider ?? '—'} · ${providerBadge(state).label} · ${telemetry.provider_last_error}`
        : `${telemetry.provider ?? '—'} · ${providerBadge(state).label}`,
      tone: providerBadge(state).tone,
    },
    {
      key: 'state',
      label: 'Estado interno',
      value: `curiosidad ${Math.round((telemetry.curiosity ?? 0) * 100)}% · fatiga ${Math.round((telemetry.fatigue ?? 0) * 100)}% · interés comercial ${telemetry.commercial_interest ? 'sí' : 'no'}`,
      tone: (telemetry.fatigue ?? 0) > 0.7 ? 'warn' : 'muted',
    },
    {
      key: 'silence',
      label: 'Silencio / motivo',
      value: telemetry.silence_reason || (telemetry.decision_source === 'silencio' ? 'decisión de silencio' : '—'),
    },
    {
      key: 'note',
      label: 'Nota de decisión',
      value: warnings.length ? `${telemetry.decision_note ?? '—'} (${warnings.join('; ')})` : telemetry.decision_note || '—',
    },
  ];
  return { rows, provider: providerBadge(state), countdown: formatCountdown(nextMs), updatedAt: nowMs, raw: telemetry };
}

/// Seconds of live broadcast, from the telemetry payload.
export function liveElapsedLabel(telemetry) {
  if (!telemetry) return '—';
  return formatDuration(telemetry.live_elapsed_secs ?? 0);
}
