#!/usr/bin/env node
// Summarises transcript-eval results into the markdown tables used by VALENTINA.md.
//
//   node scripts/eval_report.mjs .valentina/eval_showcase_auto.json .valentina/eval_showcase_low.json ...
//
// Every argument is a JSON produced by `cargo run -p orchestrator --bin transcript_eval`.

import { readFileSync } from 'node:fs';

const files = process.argv.slice(2);
if (files.length === 0) {
  console.error('usage: node scripts/eval_report.mjs <eval.json> [...]');
  process.exit(2);
}

const avg = (values) => (values.length ? Math.round(values.reduce((a, b) => a + b, 0) / values.length) : 0);
const max = (values) => (values.length ? Math.max(...values) : 0);
const pct = (value) => `${(value * 100).toFixed(0)}%`;

const runs = files.map((file) => ({ file, data: JSON.parse(readFileSync(file, 'utf8')) }));

const scenarioRows = [
  '| Escenario | Intervenciones | Silencios | Palabras/intervención | ¿Termina en pregunta? | Repite explicación | Menciones comerciales | Calidad |',
  '|---|---|---|---|---|---|---|---|',
];
for (const { file, data } of runs) {
  const q = data.quality;
  scenarioRows.push(
    `| ${file.split('/').pop().replace('eval_', '').replace('.json', '')} | ${q.interventions} | ${q.silences} | ${q.avg_words.toFixed(1)} | ${pct(q.question_end_ratio)} | ${pct(q.repeated_turn_ratio)} | ${pct(q.commercial_ratio)} | ${q.passed ? 'pasa' : 'revisar: ' + q.issues.join('; ')} |`,
  );
}

const latencyRows = ['| Señal | Media | Máxima |', '|---|---|---|'];
for (const { file, data } of runs) {
  latencyRows.push(
    `| ${file.split('/').pop()} · primer encabezado #V1 | ${avg(data.first_frame_ms)} ms | ${max(data.first_frame_ms)} ms |`,
  );
  latencyRows.push(
    `| ${file.split('/').pop()} · primera frase sintetizable | ${avg(data.first_sentence_ms)} ms | ${max(data.first_sentence_ms)} ms |`,
  );
}

const protocolOverhead = runs.map(({ data }) => avg(data.first_sentence_ms) - avg(data.first_frame_ms));
const tokensPerDecision = runs.map(({ data }) => Math.round(data.tokens_total / Math.max(1, data.quality.interventions + data.quality.silences)));

const transcript = (runs.find(({ file }) => file.includes('showcase_auto'))?.data.lines ?? [])
  .slice(0, 12)
  .map(({ turn, line }) => `**${String(turn).padStart(2, '0')}** · ${line}`)
  .join('\n\n');

console.log('### Escenarios evaluados con el modelo real\n');
console.log(scenarioRows.join('\n'));
console.log('\n### Latencia del modelo por decisión (sin TTS)\n');
console.log(latencyRows.join('\n'));
console.log(`\n- Sobrecarga del encabezado de decisión (primer #V1 → primera frase): **${avg(protocolOverhead)} ms**.`);
console.log(`- Tokens por decisión (prompt + respuesta): **${avg(tokensPerDecision)}**.`);
if (transcript) {
  console.log('\n### Transcripción de la sesión de demostración (extracto real)\n');
  console.log(transcript);
}
