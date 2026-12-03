// Bridge configuration: everything comes from the environment so the service stays stateless.
// The bridge only talks to the orchestrator on loopback by default; LIVE_BRIDGE_TOKEN must match the orchestrator
// when that variable is set there.

export const DEFAULT_ORCHESTRATOR = "http://127.0.0.1:7878";
export const MIN_BATCH_MS = 250;
export const MAX_BATCH_MS = 5_000;

function list(value) {
  return String(value || "")
    .split(",")
    .map((entry) => entry.trim().replace(/^@/, ""))
    .filter(Boolean);
}

function clamp(value, min, max, fallback) {
  const parsed = Number.parseInt(String(value ?? ""), 10);
  if (!Number.isFinite(parsed)) return fallback;
  return Math.min(max, Math.max(min, parsed));
}

export function loadConfig(env = process.env) {
  return {
    orchestratorUrl: (env.ORCHESTRATOR_URL || DEFAULT_ORCHESTRATOR).replace(/\/+$/, ""),
    token: String(env.LIVE_BRIDGE_TOKEN || "").trim(),
    tiktok: list(env.LIVE_TIKTOK_USER),
    tiktokSignApiKey: String(env.LIVE_TIKTOK_SIGN_API_KEY || "").trim(),
    twitch: list(env.LIVE_TWITCH_CHANNEL),
    stdin: env.LIVE_STDIN === "1",
    batchMs: clamp(env.LIVE_BATCH_MS, MIN_BATCH_MS, MAX_BATCH_MS, 1_000),
    stdinPlatform: String(env.LIVE_STDIN_PLATFORM || "custom").trim().toLowerCase() || "custom",
    heartbeatMs: clamp(env.LIVE_HEARTBEAT_MS, 2_000, 120_000, 25_000),
  };
}

/** True when at least one ingestion source was configured. */
export function hasSource(config) {
  return config.tiktok.length > 0 || config.twitch.length > 0 || config.stdin;
}
