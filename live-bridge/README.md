# Valentina live bridge

Connects **TikTok LIVE** and **Twitch** chat to the Valentina orchestrator, plus any custom platform through stdin.
The bridge is a small stateless Node.js service; the video itself keeps going out through OBS, exactly as before.

In the normal flow the **orchestrator owns this process**: save the TikTok username / Twitch channel in
**Configuración → Operación → En vivo** and press **Iniciar puente**. This README is for manual runs and for adapting
the bridge to other platforms.

## Why a bridge

Valentina's Rust orchestrator must stay deterministic and must never talk to a third-party platform directly. The bridge
is the equivalent of a chat adapter: it translates each platform's events to one normalized contract and posts them to
`POST /api/live/events` on loopback. The orchestrator validates every event, sends comments through the same moderated
queue as the chat simulator and records per-platform telemetry for `GET /api/live` and the Escritorio page.

## Install

```sh
npm --prefix live-bridge install
```

Only the TikTok adapter has a dependency (`tiktok-live-connector`, a reverse-engineering project). Twitch uses the
public IRC WebSocket gateway, so it needs no credentials and no extra package.

## Run

```sh
# TikTok LIVE (username without @)
LIVE_TIKTOK_USER=tu_usuario npm --prefix live-bridge start

# Twitch (channel name, # optional)
LIVE_TWITCH_CHANNEL=tu_canal npm --prefix live-bridge start

# Both at once
LIVE_TIKTOK_USER=tu_usuario LIVE_TWITCH_CHANNEL=tu_canal npm --prefix live-bridge start

# Generic source: one normalized JSON event per line on stdin
LIVE_STDIN=1 npm --prefix live-bridge start < eventos.ndjson
```

The bridge loads the repository `.env` (exported variables win), so the sources can also live there: `./scripts/up.sh`
starts the bridge automatically when a source is configured and `live-bridge/node_modules` exists. Success looks like:

```
[twitch] joined #tu_canal
bridge running: tiktok=[tu_usuario] twitch=[tu_canal] stdin=false -> http://127.0.0.1:7878
```

Check the result on the desk page (card **Chat en vivo**) or with `curl -s http://127.0.0.1:7878/api/live`.

## Environment variables

| Variable | Default | Purpose |
|---|---|---|
| `ORCHESTRATOR_URL` | `http://127.0.0.1:7878` | Orchestrator base URL (keep it on loopback) |
| `LIVE_TIKTOK_USER` | — | TikTok username(s), comma-separated; enables the TikTok adapter |
| `LIVE_TIKTOK_SIGN_API_KEY` | — | Optional Euler Stream signing key for the unofficial TikTok connector |
| `LIVE_TWITCH_CHANNEL` | — | Twitch channel(s), comma-separated; enables the Twitch adapter |
| `LIVE_STDIN` | `0` | `1` reads normalized events from stdin |
| `LIVE_STDIN_PLATFORM` | `custom` | Platform name reported for stdin events |
| `LIVE_BRIDGE_TOKEN` | — | Must match the orchestrator's `LIVE_BRIDGE_TOKEN`; sent as `X-Valentina-Token` |
| `LIVE_BATCH_MS` | `1000` | Batch window (250–5000 ms) |
| `LIVE_HEARTBEAT_MS` | `25000` | How often a quiet platform is marked as connected |

## The event contract

The bridge posts one JSON document per platform batch:

```json
{
  "platform": "tiktok",
  "events": [
    { "kind": "comment", "user": "rosa", "text": "¿cuánto cuesta?" },
    { "kind": "gift", "user": "luis", "gift": "Rosa", "count": 5 },
    { "kind": "like", "user": "ana", "count": 7 },
    { "kind": "viewers", "count": 128 },
    { "kind": "follow", "user": "nuevo" },
    { "kind": "share", "user": "rosa", "count": 1 },
    { "kind": "join", "user": "nuevo" }
  ]
}
```

Any tool can post this contract directly; an empty `events` array is a heartbeat. Limits: 24-character platform
name (`[a-z0-9_-]`), 256 events per batch, 64-character user names, 280-character comments. Comments are still
filtered by the orchestrator's moderation; the bridge never bypasses it.

## Other platforms, including your own

- **Any platform with a chat API**: post the contract above with `curl` or a script (the stdin adapter is a
  convenience wrapper for the same JSON).
- **Your own platform**: OBS pushes the video to its RTMP endpoint; pipe that platform's chat into the bridge with
  `LIVE_STDIN=1`.
- The orchestrator has no authentication and binds `127.0.0.1` by default: never expose it to the internet. If
  `LIVE_BRIDGE_TOKEN` is set, every `POST /api/live/events` also needs the `X-Valentina-Token` header.

## Notes and limits

- The TikTok connector is an unofficial reverse-engineering project: TikTok changes its protocol and the Euler sign
  server can rate-limit. If it disconnects, the bridge retries after 20 s and keeps working for the other platforms.
- Twitch chat is read anonymously (justinfan), so no login is stored anywhere.
- The bridge uses roughly 40–80 MB of RAM; it does not run a model, a browser or a renderer.
- It exits by itself when the orchestrator has been unreachable for two minutes, so a crash never leaves it orphaned.
- Events are untrusted data end to end: the orchestrator sanitizes them and the model can never execute platform input.

## Tests

```sh
npm --prefix live-bridge test
```
