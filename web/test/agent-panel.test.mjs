import test from 'node:test';
import assert from 'node:assert/strict';

import {
  buildAgentView,
  formatCountdown,
  formatDuration,
  formatMs,
  liveElapsedLabel,
  providerBadge,
  toneForLatency,
} from '../js/agent-panel.js';

const telemetry = {
  intent: 'reply',
  capability: 'responder comentario',
  topic: 'inventario de ferretería',
  action: 'responder comentario · kardex · escena demo',
  decision_source: 'modelo',
  expression: 'carismatica',
  recognized_users: ['Rosa', 'Luis'],
  memory_items: 12,
  memory_users: 2,
  memory_episodes: 3,
  next_evaluation_ms: 8400,
  llm_latency_ms: 3100,
  first_token_ms: 2600,
  tokens_in: 9100,
  tokens_out: 140,
  tokens_total_session: 184000,
  repetitions: 0,
  last_commercial_secs_ago: 320,
  provider: 'opencode/deepseek-v4.1-flash',
  provider_state: 'listo',
  provider_last_error: null,
  curiosity: 0.4,
  fatigue: 0.12,
  commercial_interest: true,
  silence_reason: null,
  decision_note: 'conecta kardex con su bodega',
  decision_warnings: [],
  live_elapsed_secs: 3720,
};

test('formats latency, durations and countdowns for the operator', () => {
  assert.equal(formatMs(0), '—');
  assert.equal(formatMs(850), '850 ms');
  assert.equal(formatMs(3100), '3.1 s');
  assert.equal(formatDuration(42), '42 s');
  assert.equal(formatDuration(320), '5 min');
  assert.equal(formatDuration(3720), '1 h 02 min');
  assert.equal(formatCountdown(0), 'ahora');
  assert.equal(formatCountdown(400), '<1 s');
  assert.equal(formatCountdown(8400), '9 s');
  assert.equal(toneForLatency(1200), 'ok');
  assert.equal(toneForLatency(3200), 'warn');
  assert.equal(toneForLatency(9000), 'bad');
});

test('builds the agent panel rows from real telemetry', () => {
  const view = buildAgentView(telemetry, 1_000);
  assert.equal(view.countdown, '9 s');
  const rows = Object.fromEntries(view.rows.map((row) => [row.key, row.value]));
  assert.equal(rows.intent, 'responder comentario');
  assert.equal(rows.topic, 'inventario de ferretería');
  assert.equal(rows.users, 'Rosa, Luis');
  assert.match(rows.memory, /12 ítems · 2 personas · 3 episodios/);
  assert.match(rows.latency, /3.1 s/);
  assert.match(rows.tokens, /9100 in \/ 140 out/);
  assert.equal(rows.offer, 'hace 5 min');
  assert.match(rows.provider, /deepseek/);
  assert.equal(rows.silence, '—');
  assert.match(rows.state, /curiosidad 40% · fatiga 12% · interés comercial sí/);
  assert.equal(view.provider.tone, 'ok');
  assert.equal(liveElapsedLabel(telemetry), '1 h 02 min');
});

test('handles missing telemetry and degraded providers gracefully', () => {
  const empty = buildAgentView(null, 5);
  assert.deepEqual(empty.rows, []);
  assert.equal(empty.countdown, '—');
  assert.equal(providerBadge('degradado').tone, 'warn');
  assert.equal(providerBadge('caído').tone, 'bad');
  assert.equal(providerBadge('solo contingencias').tone, 'muted');
  assert.equal(providerBadge(undefined).tone, 'muted');
  assert.equal(liveElapsedLabel(null), '—');
  const silenced = buildAgentView({ ...telemetry, silence_reason: 'tope de intervenciones consecutivas', decision_warnings: ['oferta retirada'] }, 1);
  const rows = Object.fromEntries(silenced.rows.map((row) => [row.key, row.value]));
  assert.equal(rows.silence, 'tope de intervenciones consecutivas');
  assert.match(rows.note, /oferta retirada/);
  const failing = buildAgentView({ ...telemetry, provider_state: 'degradado', provider_last_error: 'timeout' }, 1);
  const failingRows = Object.fromEntries(failing.rows.map((row) => [row.key, row.value]));
  assert.match(failingRows.provider, /degradado · timeout/);
  assert.equal(failing.provider.tone, 'warn');
  const tired = buildAgentView({ ...telemetry, fatigue: 0.9 }, 1);
  const tiredRows = Object.fromEntries(tired.rows.map((row) => [row.key, row.tone]));
  assert.equal(tiredRows.state, 'warn');
});
