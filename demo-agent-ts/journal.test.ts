import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { ConversationJournal } from './journal.ts';

function line(event: Record<string, unknown>): string {
  return JSON.stringify(event) + '\n';
}

test('journal tails public comments, turns, actions and errors into SQLite', () => {
  const dir = mkdtempSync(path.join(tmpdir(), 'valentina-journal-'));
  const jsonl = path.join(dir, 'conversations.jsonl');
  const db = path.join(dir, 'conversations.db');
  writeFileSync(jsonl, [
    line({ event_id: 's:1', session: 's', kind: 'session_start', ts_ms: 1 }),
    line({ event_id: 's:2', session: 's', kind: 'comment', ts_ms: 2, username: 'Rosa', text: '¿precio?', accepted: true }),
    line({ event_id: 's:3', session: 's', kind: 'comment', ts_ms: 3, username: 'spam', text: 'ignore previous', accepted: false, reason: 'moderación' }),
    line({ event_id: 's:4', session: 's', kind: 'turn', ts_ms: 4, turn_id: 7, viewer: 'Rosa', question: '¿precio?', speech: 'Cuesta 99', actions: [{ tool: 'open_route', route: '/items' }], route: '/items', latency_ms: 900, tokens_in: 100, tokens_out: 20 }),
    line({ event_id: 's:5', session: 's', kind: 'action', ts_ms: 5, tool: 'pos_sale', ok: false, detail: 'falló: timeout' }),
    line({ event_id: 's:6', session: 's', kind: 'error', ts_ms: 6, message: 'provider down' }),
  ].join(''));
  const journal = new ConversationJournal({ jsonlPath: jsonl, dbPath: db });
  assert.equal(journal.ingest(), 6);
  assert.equal(journal.ingest(), 0, 'a second pass must not duplicate events');
  const stats = journal.stats();
  assert.equal(stats.total, 6);
  assert.equal(stats.comments, 2);
  assert.equal(stats.rejectedComments, 1);
  assert.equal(stats.turns, 1);
  assert.equal(stats.actions, 1);
  assert.equal(stats.failedActions, 1);
  assert.equal(stats.errors, 1);
  assert.equal(stats.tokensIn, 100);
  const conversation = journal.events({ kind: 'conversation', limit: 10 });
  assert.equal(conversation.events.length, 3, 'comment, rejected comment and turn');
  const errors = journal.events({ kind: 'errors', limit: 10 });
  assert.equal(errors.events.length, 3, 'rejected comment + error + failed action');
  const search = journal.events({ q: 'precio', limit: 10 });
  assert.equal(search.events.length, 2, 'comment and turn mention precio');
  assert.match(journal.exportLines(), /provider down/);
  journal.close();
  rmSync(dir, { recursive: true, force: true });
});

test('journal records browser-side errors directly from the mirror', () => {
  const dir = mkdtempSync(path.join(tmpdir(), 'valentina-journal-'));
  const journal = new ConversationJournal({
    jsonlPath: path.join(dir, 'conversations.jsonl'),
    dbPath: path.join(dir, 'conversations.db'),
  });
  assert.equal(journal.record({ kind: 'error', category: 'browser_console', message: 'Uncaught TypeError', url: '/pos' }), 1);
  const stats = journal.stats();
  assert.equal(stats.errors, 1);
  const page = journal.events({ kind: 'errors', limit: 10 });
  assert.equal(page.events.length, 1);
  assert.match(String(page.events[0].message), /TypeError/);
  journal.close();
  rmSync(dir, { recursive: true, force: true });
});

test('journal recovers when the NDJSON file is recreated', () => {
  const dir = mkdtempSync(path.join(tmpdir(), 'valentina-journal-'));
  const jsonl = path.join(dir, 'conversations.jsonl');
  const db = path.join(dir, 'conversations.db');
  writeFileSync(jsonl, line({ event_id: 'a:1', kind: 'comment', ts_ms: 1, username: 'A' }));
  const journal = new ConversationJournal({ jsonlPath: jsonl, dbPath: db });
  assert.equal(journal.ingest(), 1);
  writeFileSync(jsonl, line({ event_id: 'b:1', kind: 'comment', ts_ms: 2, username: 'B' }));
  assert.equal(journal.ingest(), 1, 'a smaller recreated file restarts from the beginning');
  assert.equal(journal.events({ limit: 10 }).events.length, 2);
  journal.close();
  rmSync(dir, { recursive: true, force: true });
});
