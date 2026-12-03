// Batching HTTP publisher. Connectors only produce normalized events; this module owns the wire to the orchestrator:
// grouping by platform, bounded memory, retry with backoff and a token header when configured.

export const MAX_EVENTS_PER_BATCH = 256;
export const MAX_PENDING_EVENTS = 2_048;
const RETRY_DELAYS_MS = [1_000, 2_000, 4_000, 8_000, 15_000];
const DEFAULT_HEARTBEAT_MS = 25_000;

export class Publisher {
  constructor({
    url,
    token = "",
    batchMs = 1_000,
    fetchImpl = globalThis.fetch,
    retryDelaysMs = RETRY_DELAYS_MS,
    heartbeatMs = DEFAULT_HEARTBEAT_MS,
    log = () => {},
  }) {
    this.url = url;
    this.token = token;
    this.batchMs = batchMs;
    this.fetchImpl = fetchImpl;
    this.retryDelaysMs = retryDelaysMs;
    this.log = log;
    this.pending = new Map();
    this.timer = null;
    this.inFlight = null;
    this.retries = 0;
    this.heartbeatMs = heartbeatMs;
    this.heartbeats = new Map();
    this.sent = 0;
    this.failed = 0;
    this.closed = false;
    this.lastSuccessMs = Date.now();
  }

  /**
   * Registers a platform as alive and keeps it marked as such with an empty heartbeat batch, so a quiet chat still
   * shows as connected in GET /api/live. Adapters call this once when they start.
   */
  register(platform) {
    if (this.closed || this.heartbeats.has(platform)) return;
    const timer = setInterval(() => {
      this.heartbeat(platform);
    }, this.heartbeatMs);
    timer.unref?.();
    this.heartbeats.set(platform, timer);
    this.heartbeat(platform);
  }

  heartbeat(platform) {
    this.post(platform, []).catch((error) => {
      this.log("[publish] heartbeat for " + platform + " failed: " + error.message);
    });
  }

  /** Queues one event for a platform. The event is the same object the orchestrator validates. */
  push(platform, event) {
    if (this.closed) return false;
    const events = this.pending.get(platform) || [];
    events.push(event);
    this.pending.set(platform, events);
    if (this.pendingSize() > MAX_PENDING_EVENTS) {
      const [oldestPlatform, oldestEvents] = this.pending.entries().next().value;
      oldestEvents.shift();
      if (oldestEvents.length === 0) this.pending.delete(oldestPlatform);
      this.log("[publish] queue full, dropping the oldest event");
    }
    if (events.length >= MAX_EVENTS_PER_BATCH) void this.flush();
    else this.schedule();
    return true;
  }

  pendingSize() {
    let total = 0;
    for (const events of this.pending.values()) total += events.length;
    return total;
  }

  schedule(delayMs = this.batchMs) {
    if (this.closed || this.timer !== null) return;
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.flush();
    }, delayMs);
  }

  /** Sends every pending platform batch. A failed POST is retried with capped backoff and its events are kept. */
  async flush() {
    if (this.closed || this.inFlight) return this.inFlight;
    if (this.pending.size === 0) return undefined;
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.inFlight = this.sendPending();
    try {
      await this.inFlight;
    } finally {
      this.inFlight = null;
    }
    return undefined;
  }

  async sendPending() {
    const batches = [...this.pending.entries()].map(([platform, events]) => ({
      platform,
      events: events.splice(0, MAX_EVENTS_PER_BATCH),
    })).filter((batch) => batch.events.length > 0);
    for (const [platform, events] of this.pending.entries()) {
      if (events.length === 0) this.pending.delete(platform);
    }
    let failed = null;
    for (const batch of batches) {
      try {
        await this.post(batch.platform, batch.events);
        this.sent += batch.events.length;
        this.retries = 0;
      } catch (error) {
        failed = batch.platform;
        this.failed += batch.events.length;
        this.log("[publish] " + batch.platform + " batch failed: " + error.message);
        const kept = this.pending.get(batch.platform) || [];
        this.pending.set(batch.platform, batch.events.concat(kept));
      }
    }
    if (failed) {
      const delay = this.retryDelaysMs[Math.min(this.retries, this.retryDelaysMs.length - 1)];
      this.retries += 1;
      this.schedule(delay);
    } else if (this.pendingSize() > 0) {
      this.schedule();
    }
  }

  async post(platform, events) {
    const headers = { "Content-Type": "application/json" };
    if (this.token) headers["X-Valentina-Token"] = this.token;
    const response = await this.fetchImpl(this.url + "/api/live/events", {
      method: "POST",
      headers,
      body: JSON.stringify({ platform, events }),
      signal: AbortSignal.timeout(5_000),
    });
    if (response.ok) this.lastSuccessMs = Date.now();
    if (!response.ok) {
      const detail = await response.text().catch(() => "");
      throw new Error("HTTP " + response.status + " " + detail.slice(0, 200));
    }
    return response.json().catch(() => ({}));
  }

  /** Cancels timers, sends what is pending and reports what happened. */
  async close() {
    if (this.closed) return { sent: this.sent, failed: this.failed };
    this.closed = true;
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    for (const timer of this.heartbeats.values()) clearInterval(timer);
    this.heartbeats.clear();
    if (this.inFlight) await this.inFlight.catch(() => {});
    try {
      await this.sendPending();
    } catch (error) {
      this.log("[publish] final flush failed: " + error.message);
    }
    return { sent: this.sent, failed: this.failed };
  }
}
