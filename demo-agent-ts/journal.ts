// Offline conversation journal: the orchestrator appends NDJSON events; this module tails that file into a local
// SQLite database and exposes summaries/rows for the monitoring page. It uses Node's built-in SQLite (no dependency).
import { existsSync, mkdirSync, openSync, readSync, statSync, closeSync } from 'node:fs';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';

export interface JournalOptions {
  jsonlPath: string;
  dbPath: string;
}

interface RawEvent {
  [key: string]: unknown;
}

const STATEMENTS = [
  `CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT UNIQUE,
    session TEXT,
    kind TEXT NOT NULL,
    ts_ms INTEGER,
    turn_id INTEGER,
    username TEXT,
    comment TEXT,
    speech TEXT,
    action TEXT,
    route TEXT,
    ok INTEGER,
    detail TEXT,
    error TEXT,
    latency_ms INTEGER,
    tokens_in INTEGER,
    tokens_out INTEGER,
    raw TEXT NOT NULL
  )`,
  'CREATE INDEX IF NOT EXISTS idx_events_kind ON events(kind, id)',
  'CREATE INDEX IF NOT EXISTS idx_events_ts ON events(ts_ms)',
  'CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT)',
];

export class ConversationJournal {
  readonly jsonlPath: string;
  readonly dbPath: string;
  private db: DatabaseSync;
  private timer: NodeJS.Timeout | null = null;
  private offset = 0;
  private buffer = '';
  private closed = false;
  private lastMtimeMs = 0;
  private lastIno = 0;

  constructor(options: JournalOptions) {
    this.jsonlPath = options.jsonlPath;
    this.dbPath = options.dbPath;
    mkdirSync(path.dirname(this.dbPath), { recursive: true });
    this.db = new DatabaseSync(this.dbPath);
    for (const statement of STATEMENTS) this.db.exec(statement);
    const stored = this.meta('jsonl_offset');
    this.offset = stored ? Number(stored) : 0;
    this.offset = Number.isFinite(this.offset) && this.offset >= 0 ? this.offset : 0;
    this.lastMtimeMs = Number(this.meta('jsonl_mtime') || 0) || 0;
    this.lastIno = Number(this.meta('jsonl_ino') || 0) || 0;
  }

  start(intervalMs = 1000): void {
    this.ingest();
    this.timer = setInterval(() => this.ingest(), intervalMs);
    this.timer.unref?.();
  }

  close(): void {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
    if (!this.closed) {
      this.closed = true;
      this.db.close();
    }
  }

  private meta(key: string): string | undefined {
    const row = this.db.prepare('SELECT value FROM meta WHERE key = ?').get(key) as { value?: string } | undefined;
    return row?.value;
  }

  private setMeta(key: string, value: string): void {
    this.db.prepare('INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value').run(key, value);
  }

  /** Reads new complete lines from the NDJSON file and stores them (idempotent by event_id). */
  ingest(): number {
    if (this.closed) return 0;
    let size = 0;
    let mtimeMs = 0;
    let inode = 0;
    try {
      const stat = statSync(this.jsonlPath);
      size = stat.size;
      mtimeMs = stat.mtimeMs;
      inode = Number(stat.ino ?? 0);
    } catch {
      return 0;
    }
    // The orchestrator may recreate the NDJSON with the same length; inode/mtime tell us it is a new file.
    const replaced =
      (this.lastIno !== 0 && inode !== 0 && inode !== this.lastIno) ||
      (size === this.offset && this.lastMtimeMs !== 0 && mtimeMs !== this.lastMtimeMs);
    if (size < this.offset || replaced) {
      this.offset = 0;
      this.buffer = '';
    }
    this.lastMtimeMs = mtimeMs;
    this.lastIno = inode;
    if (size === this.offset) {
      this.setMeta('jsonl_mtime', String(Math.round(mtimeMs)));
      this.setMeta('jsonl_ino', String(inode));
      return 0;
    }
    const length = size - this.offset;
    const chunk = Buffer.allocUnsafe(length);
    let fd: number | null = null;
    try {
      fd = openSync(this.jsonlPath, 'r');
      const read = readSync(fd, chunk, 0, length, this.offset);
      this.offset = size;
      this.buffer += chunk.subarray(0, read).toString('utf8');
    } catch {
      return 0;
    } finally {
      if (fd !== null) closeSync(fd);
    }
    const lines = this.buffer.split('\n');
    this.buffer = lines.pop() || '';
    let inserted = 0;
    for (const line of lines) {
      const trimmed = line.trim();
      if (!trimmed) continue;
      let event: RawEvent;
      try {
        event = JSON.parse(trimmed) as RawEvent;
      } catch {
        continue;
      }
      inserted += this.insertEvent(event, trimmed);
    }
    this.setMeta('jsonl_offset', String(this.offset));
    this.setMeta('jsonl_mtime', String(Math.round(this.lastMtimeMs)));
    this.setMeta('jsonl_ino', String(this.lastIno));
    return inserted;
  }

  /** Inserts an event produced by this process (browser console errors, navigation failures). */
  record(event: RawEvent): number {
    const enriched: RawEvent = {
      event_id: 'browser:' + Date.now() + ':' + Math.random().toString(36).slice(2, 8),
      session: 'browser',
      ts_ms: Date.now(),
      ...event,
    };
    return this.insertEvent(enriched, JSON.stringify(enriched));
  }

  private insertEvent(event: RawEvent, raw: string): number {
    const insert = this.db.prepare(`INSERT OR IGNORE INTO events
      (event_id, session, kind, ts_ms, turn_id, username, comment, speech, action, route, ok, detail, error, latency_ms, tokens_in, tokens_out, raw)
      VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`);
    const result = insert.run(
      String(event.event_id ?? ''),
      String(event.session ?? ''),
      String(event.kind ?? 'unknown'),
      number(event.ts_ms),
      number(event.turn_id),
      string(event.username ?? event.viewer),
      string(event.comment ?? event.question ?? event.text),
      string(event.speech),
      stringifyAction(event),
      string(event.route),
      event.kind === 'action'
        ? event.ok
          ? 1
          : 0
        : event.kind === 'comment'
          ? event.accepted === false
            ? 0
            : 1
          : null,
      string(event.detail ?? event.reason ?? event.message),
      string(event.message ?? event.error),
      number(event.latency_ms),
      number(event.tokens_in),
      number(event.tokens_out),
      raw,
    );
    return Number(result.changes ?? 0);
  }

  stats(): Record<string, unknown> {
    const one = (sql: string, ...params: unknown[]) => {
      const row = this.db.prepare(sql).get(...params) as Record<string, unknown> | undefined;
      return row ?? {};
    };
    const byKind = this.db.prepare('SELECT kind, COUNT(*) AS total FROM events GROUP BY kind ORDER BY total DESC').all();
    return {
      total: Number(one('SELECT COUNT(*) AS total FROM events').total ?? 0),
      comments: Number(one("SELECT COUNT(*) AS total FROM events WHERE kind = 'comment'").total ?? 0),
      rejectedComments: Number(one("SELECT COUNT(*) AS total FROM events WHERE kind = 'comment' AND ok = 0").total ?? 0),
      turns: Number(one("SELECT COUNT(*) AS total FROM events WHERE kind = 'turn'").total ?? 0),
      actions: Number(one("SELECT COUNT(*) AS total FROM events WHERE kind = 'action'").total ?? 0),
      failedActions: Number(one("SELECT COUNT(*) AS total FROM events WHERE kind = 'action' AND ok = 0").total ?? 0),
      errors: Number(one("SELECT COUNT(*) AS total FROM events WHERE kind IN ('error','warning')").total ?? 0),
      fallbacks: Number(one("SELECT COUNT(*) AS total FROM events WHERE kind = 'fallback'").total ?? 0),
      silences: Number(one("SELECT COUNT(*) AS total FROM events WHERE kind = 'silence'").total ?? 0),
      averageLatencyMs: Math.round(Number(one("SELECT AVG(latency_ms) AS avg FROM events WHERE kind = 'turn' AND latency_ms IS NOT NULL").avg ?? 0)),
      tokensIn: Number(one("SELECT SUM(tokens_in) AS total FROM events WHERE kind = 'turn'").total ?? 0),
      tokensOut: Number(one("SELECT SUM(tokens_out) AS total FROM events WHERE kind = 'turn'").total ?? 0),
      lastEventMs: Number(one('SELECT MAX(ts_ms) AS last FROM events').last ?? 0),
      byKind,
    };
  }

  events(options: { limit?: number; offset?: number; kind?: string; errors?: boolean; q?: string } = {}): {
    events: Array<Record<string, unknown>>;
    total: number;
    limit: number;
    offset: number;
  } {
    const limit = Math.min(Math.max(Number(options.limit ?? 200), 1), 500);
    const offset = Math.max(Number(options.offset ?? 0), 0);
    const where: string[] = [];
    const params: unknown[] = [];
    const kind = (options.kind || '').trim();
    if (kind === 'conversation') where.push("kind IN ('comment','turn','silence','fallback')");
    else if (kind === 'actions') where.push("kind = 'action'");
    else if (kind === 'errors') where.push("kind IN ('error','warning') OR ok = 0");
    else if (kind) {
      where.push('kind = ?');
      params.push(kind);
    }
    if (options.q) {
      where.push('(username LIKE ? OR comment LIKE ? OR speech LIKE ? OR detail LIKE ? OR error LIKE ?)');
      const query = '%' + options.q + '%';
      params.push(query, query, query, query, query);
    }
    const clause = where.length ? ' WHERE ' + where.join(' AND ') : '';
    const total = Number(this.db.prepare('SELECT COUNT(*) AS total FROM events' + clause).get(...params).total ?? 0);
    const rows = this.db
      .prepare('SELECT id, raw FROM events' + clause + ' ORDER BY id DESC LIMIT ? OFFSET ?')
      .all(...params, limit, offset) as Array<{ id: number; raw: string }>;
    const events = rows.map((row) => {
      try {
        return { id: row.id, ...(JSON.parse(row.raw) as Record<string, unknown>) };
      } catch {
        return { id: row.id, raw: row.raw };
      }
    });
    return { events, total, limit, offset };
  }

  exportLines(): string {
    const rows = this.db.prepare('SELECT raw FROM events ORDER BY id').all() as Array<{ raw: string }>;
    return rows.map((row) => row.raw).join('\n') + '\n';
  }
}

function string(value: unknown): string | null {
  if (value === null || value === undefined) return null;
  const text = String(value);
  return text.length ? text.slice(0, 8000) : null;
}

function number(value: unknown): number | null {
  const numeric = Number(value);
  return Number.isFinite(numeric) ? Math.round(numeric) : null;
}

function stringifyAction(event: RawEvent): string | null {
  if (event.action !== undefined) return string(event.action);
  if (Array.isArray(event.actions)) {
    return event.actions
      .map((action) => {
        if (action && typeof action === 'object') {
          const item = action as Record<string, unknown>;
          return String(item.tool ?? item.name ?? JSON.stringify(item));
        }
        return String(action);
      })
      .join(', ')
      .slice(0, 2000);
  }
  return null;
}
