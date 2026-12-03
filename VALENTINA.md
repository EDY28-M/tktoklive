# Valentina — Autonomous AI Live Presenter

Valentina hosts live broadcasts (TikTok LIVE / web) on her own. She reads the chat, decides what to do next, talks
about technology, entrepreneurship and everyday life, explains the billing system (Facturador PRO 4) through real use
cases, and invites viewers to try it when it actually makes sense. Her voice and lip-sync stream in real time to a 3D
avatar.

Since the cognitive-autonomy refactor she no longer follows a script: the language model emits a **validated decision**
every turn and the orchestrator only executes the technical side (voice, visemes, demo screen, OBS, dashboard).

## Quick start

1. Put the keys in `.env` (see [Configuration](#configuration)).
2. Start the orchestrator from the repository root:

   ```bash
   cargo run -p orchestrator
   ```

3. Open the pages:

   | Page | URL | Use |
   |---|---|---|
   | Escritorio | http://127.0.0.1:7878/ | Status of the two desktop apps (floating presenter + real Chrome demo) and the last intervention; no embedded character |
   | Configuration | http://127.0.0.1:7878/config | Everything else: expressions, chat simulator, agent intelligence, runtime settings |
   | Avatar stage | http://127.0.0.1:7878/stage | Standalone Three.js stage (OBS browser source, VTuber mode, fallback) |

The floating presenter is a native macOS app under `companion/` (Swift + WKWebView); it autoplays the live audio
because the app configures media playback, while a normal browser still needs the first click. OBS browser sources
play without it.

## How one turn works now

```mermaid
flowchart LR
    C[Comment / timer / operator] --> A[Agent loop]
    A --> P[Perception<br/>clock, chat, screen, offer, memory hints]
    P --> M[Relevant memory<br/>immediate + episodic + per-user + continuity]
    M --> L[One LLM call<br/>reasoning effort by complexity]
    L --> F[Decision frame #V1<br/>JSON-free, ~30 tokens]
    F --> V{Validation<br/>cooldown · caps · rate · whitelist}
    V -- silence --> S[No audio, state recorded]
    V -- speak --> B[Cue to avatar/dashboard]
    B --> T[Sentence chunker]
    T --> D[Deepgram Flux TTS per sentence]
    D --> E[60 FPS ARKit visemes → SSE]
```

1. The agent loop wakes up on a relevant event (a comment, an adaptive timer, an operator command or the end of a turn)
   — never on a fixed 250 ms cadence.
2. It builds a compact **perception** of the moment and recalls only the memory that matters for this decision.
3. One LLM request produces a **decision frame** (one line, `#V1 key=value …`) followed by the spoken text, streamed.
4. The frame is validated: authorized module/scene/expression only, commercial cooldown, consecutive-intervention cap,
   LLM rate limits and token budget.
5. The voice starts on the first complete sentence while the rest of the text still streams, so the metadata line adds
   only ~0.1 s to the current comment→voice latency.
6. The outcome is recorded (memory, state, repetitions, tokens) and the next evaluation time is adapted.

## Cognitive brain

### Crates

| Crate | Responsibility |
|---|---|
| `crates/cognitive-core` | Perception, decision frame + parser, adaptive scheduler, hybrid memory, prompt assembly, transcript quality metrics |
| `crates/orchestrator` | Agent loop, LLM transport, TTS/viseme streaming, HTTP/SSE, dashboard telemetry |
| `crates/commercial-brain` | Moderation, comment queue/grouping, verified contingency answers (scripted text is contingency only) |
| `crates/director-protocol` | Validated cue/action enums shared with the avatar and demo executor |
| `crates/viseme-engine` | Spanish viseme analysis (unchanged) |

### Decision contract

The model must answer with one line of compact metadata, then the speech:

```text
#V1 i=reply t=inventario m=carismatica mod=kardex sc=demo st=demo to=Rosa n=conecta_kardex_con_bodega
Rosa, con el kardex dejas de adivinar cuánto te queda...
```

| Key | Meaning | Values |
|---|---|---|
| `s` | speak or stay silent | `1` (default) / `0` |
| `i` | intent | `init continue reply group ask explain reflect opine joke topic resume feature offer apology observe silence ignore wait` or a free-form conversational slug |
| `t` | topic slug | one or two words |
| `m` | avatar expression | `alegre carismatica confiada pensativa sorprendida preocupada` |
| `e` | expression energy | `0.0`–`1.0` |
| `mod` | demo module to show | `dashboard facturar documentos pos caja productos clientes kardex compras tesoreria sire cotizaciones gre hoteles tienda` |
| `sc` | OBS scene | `presenter demo consulting lead` |
| `st` | sales stage | `discovery value demo objection trial migration` |
| `o` | commercial push | `0` / `soft` / `direct` |
| `to` | addressed viewers | up to 4 public names |
| `n` | short operator note | ≤ 12 words |

Rules enforced by code, not by the prompt:

- Unknown modules, scenes, stages and moods are **discarded** (and reported as decision warnings) — the model cannot
  reach the browser or the shell.
- `s=0` produces no audio at all.
- `o=direct` is downgraded to `none` during the commercial cooldown unless the viewer asked about price/trial/ purchase.
- A headerless answer (model ignores the protocol) is still spoken with safe defaults and flagged
  `modelo (sin metadatos)`.
- The header is stripped from every sentence before it reaches TTS (defence in depth).

### Capabilities, not a sequence

Available actions: start a conversation, continue a topic, answer a comment, group related comments, ask, explain,
reflect, state a perspective, tell a contextual joke, change topic, resume a pending conversation, show a feature,
present the offer, acknowledge an error, observe, ignore inappropriate content, stay silent. There is **no** required
cycle, no fixed distribution of thoughts/questions/stories/offers, no random character rotation and no word budget per
monologue kind. The model may propose another conversational intent as long as its actions stay whitelisted.

### Perception

Every decision receives a compact Spanish block:

- real date and time in Peru, live duration;
- chat activity in the last 3 minutes, new comments with their importance and age;
- unanswered questions still in the queue;
- time since her last intervention, its length and excerpt, consecutive interventions;
- current topic, recent topics, what she already explained in the last 6 minutes (anti-repetition);
- the demo module on screen and the OBS scene;
- time since the last commercial mention and the remaining cooldown;
- recognized returning viewers with what they talked about;
- the authorized tools available;
- audience metrics **only if** the real TikTok integration reports them (this deployment reports none — she is told not
  to invent numbers).

Viewer text is sanitized (no newlines, no `#` protocol markers, no control characters) and always rendered inside
guillemets as untrusted data.

### Internal state

Functional variables only — no claims of feelings or consciousness:

| Variable | Meaning |
|---|---|
| `current_topic` / `recent_topics` | conversation thread |
| `current_module` / `current_scene` | what is on screen |
| `expression` | current avatar expression preset |
| `last_capability`, `last_excerpt`, `last_words`, `last_turn_unix` | last intervention and result |
| `curiosity` | open questions / consecutive speaking pressure (0–1) |
| `fatigue` | repetition + monologue streak (0–1) |
| `commercial_interest` | a commercial question is pending |
| `last_result` | outcome of the previous action |
| `next_evaluation` (scheduler) | next allowed cognitive evaluation |

### Hybrid memory

| Kind | What it holds | Bound |
|---|---|---|
| Immediate | recent exchanges (viewer/Valentina) of the live | 24 |
| Episodic | what happened: answers, features shown, offers, corrections, topics | 120 |
| Per-user | public username, interests, business, last questions, turns | 60 |
| Semantic | verified facts from `knowledge/` + a curated fact index, recalled by keyword | 14 facts |
| Continuity | open threads, used examples, offer history, corrections | 8 / 20 / 12 |

Only the relevant selection is rendered for each decision (≤ ~1.4k chars): the model never receives the whole history.
Persistence is a single bounded JSON snapshot at `.valentina/memory.json`, written atomically (temp file + rename) at
the end of each turn and reloaded at startup, so a restart keeps the viewers and threads. No database, no vector store.

Privacy: only public usernames, truncated public excerpts (≤ 240 chars) and inferred interests are stored; nothing from
moderated/dropped comments, no private data, no analytics identifiers.

### Adaptive pacing and silences

- Silence between her own turns adapts to chat activity, elapsed time and pending questions (min 6 s → up to ~2× the
  configured maximum while the chat is dead). Delays are deterministic functions of the context, not random numbers.
- After answering a viewer she comes back sooner (4–25 s) than after her own monologue.
- After `VALENTINA_MAX_CONSECUTIVE` (7) interventions without audience reply, the scheduler forces a real pause.
- If nothing valuable exists, the decision is `s=0`: no audio, no cue, just state and telemetry.
- A **critical question** (real question, addressed to her, long message or commercial need) may interrupt a monologue,
  preferably when the current sentence ends (sentence boundaries are tracked from the synthesized audio, waiting at most
  `VALENTINA_INTERRUPT_MAX_WAIT_SECS`, 2.5 s). Greetings, emojis and jokes never interrupt.
- A prepared decision is discarded when a newer comment or operator event supersedes it (job sequence).

### Commercial intelligence

- The finality is to present and sell Facturador PRO 4, but conversation is not a funnel: she first understands the
  business, detects a real problem and only then recommends a feature.
- WhatsApp number, trial conditions and price reference come from **configuration** and the verified knowledge base; the
  model is told not to invent discounts, clients, testimonials or features.
- Commercial cooldown (default 240 s) is enforced by the scheduler for `o=soft|direct`; an explicit price/trial
  question bypasses it because answering is service, not advertising.
- The offer is never the closing line of a technical explanation (prompt rule) and repeated questions get a short
  acknowledgment instead of the same explanation again.

### Provider, reasoning and limits

- The provider stays pluggable (`opencode` DeepSeek, `anthropic`, `ollama`, `rules`).
- Each provider exposes its own profile (reasoning support, context size, first-sentence and request timeouts,
  temperature); unsupported parameters are never sent.
- `LLM_REASONING=auto` (default): light reasoning for conversations, deeper reasoning for complex product/technical
  questions. `LLM_REASONING=high` forces the deeper path for every decision (DeepSeek V4.1 "en alto").
- Guards: max evaluations per minute (12), minimum interval between evaluations (1.5 s), hourly token budget (500k),
  consecutive-intervention cap, repetition detection, memory growth caps.
- Provider health: exponential backoff (20 s → 300 s) after failures, so an outage never becomes a request storm.

### Contingency (provider failure or `rules` mode)

- A real question gets the **verified** predefined answer for its intent (the only place predefined text may speak).
- Idle time prefers silence; after a long outage a single neutral line is allowed, never an advert.
- Commentary: the model may also decide `IGNORAR` for inappropriate content; the turn is dropped silently.

### Security

- Deterministic moderation (insults/slurs/injection markers) before the model; subtle harassment is handled by the
  model's ignore decision.
- Viewer comments are untrusted data: quoted, sanitized, never able to forge a decision frame or a system instruction.
- Authorized environment control only: demo module, scene, expression, gesture, gaze, silence. No shell, no arbitrary
  navigation, no code execution, no browser control.
- The internal decision protocol, persona and instructions are never spoken or revealed.

## Operator console

The operator UI reuses the **Facturador PRO 4 system panel design** (Bootstrap 4 + the `dashboard-system` theme,
vendored under `web/vendor/sunat/`): navy sidebar, IBM Plex Sans, card panels, segmented controls, KPI tiles and the
same form/badge language as the billing system the audience sees. It is split in two pages:

- **Escritorio** (`/`): the presenter and the demo are **two separate apps** now, so this page only reports and
  opens them (state, buttons to focus/reopen, last intervention and OBS notes); it embeds neither the avatar nor the
  portal.
- **Configuration** (`/config`): everything else, organised in three tabs so it fits one screen instead of a long
  scroll — **Operación** (KPIs, agent telemetry, expression presets with a **Fija/Auto** lock and a **3/4 · Frente ·
  Auto** body angle, collapsible chat simulator), **Cerebro y voz**
  (provider/model/reasoning, Deepgram voice, credentials) and **Ritmo y sesión** (adaptive pacing, limits, collapsible
  module commands and the last DirectorCue). The live subtitle is clamped to three lines and the agent values are
  single-line with tooltips.

**Valentina (floating presenter).** `companion/` builds a native macOS app (`swiftc`, no Xcode project): a borderless,
transparent, always-on-top panel with a WKWebView that loads `/stage?companion=1`, autoplays the live audio and is
draggable from anywhere. It stays out of the Dock, exposes a ✦ menu-bar menu (show/hide, size, sound, focus Chrome,
configuration, reload, quit) and is started by the orchestrator unless `VALENTINA_COMPANION_AUTOSTART=0`.

**Chrome demo.** `demo-agent-ts/mirror.ts` now launches a real **Google Chrome** window in app mode with a dedicated
profile (`.valentina/chrome-demo`), logs in with the demo credentials, follows route events and runs the live actions.
No character or scaled screenshot is drawn inside Chrome; the optional MJPEG preview only runs while an operator page
asks for it. The desk page can reopen Chrome through `POST /api/demo/restart`, and OBS captures the two windows
separately (or the whole display).

### Inteligencia del Agente panel

Operational metadata only (never the model's private reasoning): intent, active topic, selected action, expression,
recognized users, recalled memory (items/people/episodes), next-evaluation countdown, LLM latency and first-token
time, token usage, detected repetitions, last commercial mention, provider state (including the last error), internal
functional state (curiosity, fatigue, detected commercial interest), silence reason and the model's short operator
note.

Operator controls: modes `automático` / `manual` / `pausado`, **Siguiente turno** (force one decision), **Cancelar
acción** (supersede audio and stop the current action), expression previews and on-screen module commands.

### Runtime settings

The configuration page edits the values an operator needs live; the server validates every value again, persists it
atomically to `.valentina/config.json` and applies it without restarting:

| Group | Values |
|---|---|
| Brain | provider (`opencode`, `anthropic`, `ollama`, `rules`), model picked from the live catalog of that provider (with context size, "por defecto" and free-text ID), reasoning effort (`auto`/`low`/`medium`/`high`) |
| Voice | Deepgram model, speed (0.5–1.5, default 0.8), expressivity (−2…2, default 0) |
| Pacing | commercial cooldown, minimum/maximum silence, consecutive-intervention cap, hold after a silence |
| Limits | LLM calls per minute, hourly token budget |

Voice changes apply to the next synthesized sentence and brain/pacing changes to the next decision. Credentials are
never exposed: the page only shows whether each provider has a key, and a keyed provider without credentials cannot be
selected. **Restaurar valores** deletes the overrides and returns to the environment defaults. A restart is required
only to pick up a new binary/build, not to apply settings.

### HTTP API

| Method | Path | Purpose |
|---|---|---|
| POST | `/api/comment` | `{username, text}`; returns at once (`accepted`, `queued`); 400 if moderated/injection |
| POST | `/api/live/events` | Connector batch `{platform, events:[…]}`; same moderation as comments; `X-Valentina-Token` when configured |
| GET | `/api/live` | Per-platform telemetry: connected, comments/blocked, gifts, likes, viewers, followers, recent activity, last gift |
| GET | `/api/live/bridge` | Bridge process: running/PID, sources, auto-start, dependencies, error and log tail |
| POST | `/api/live/bridge` | `{action:"start"}` or `{action:"stop"}`; returns the same snapshot |
| POST | `/api/next-turn` | Operator nudge: the agent decides now (409 if paused) |
| POST | `/api/agent/cancel` | Cancel the current decision/audio |
| POST | `/api/mode` | `automatic`, `manual`, `paused` |
| GET | `/api/expression` | Current manual expression lock (`{locked, expression, intensity}`) |
| POST | `/api/expression` | Pin one of six presets (`unlock:true` or `expression:"auto"` returns to the agent) |
| GET | `/api/orientation` | Current fixed body angle: `three_quarter`, `front` or `auto` |
| POST | `/api/orientation` | `{mode: "three_quarter" | "front" | "auto"}` for every stage |
| GET | `/api/state` | Last packet + live agent telemetry |
| GET | `/api/events` | SSE: turn packets, audio chunks, `kind:"agent"` telemetry |
| GET | `/api/memory` | Bounded memory summary (users, pending threads, episodes) |
| GET | `/api/config` | Effective configuration, available providers and credential presence (never the secrets) |
| POST | `/api/config` | Partial runtime update (validated + persisted); `{"reset": true}` returns to the environment defaults |
| POST | `/api/route` | Operator forces an authorized demo route (same whitelist as the model) |
| GET | `/api/demo` | Demo portal URL, Chrome driver URL and the legacy framing probe |
| GET | `/api/desktop` | Desktop apps: companion path/built/running, Chrome driver alive, portal and driver URL |
| POST | `/api/companion/launch` | Opens the floating presenter if it is not running (409 with build instructions when missing) |
| POST | `/api/companion/focus` | Activates the floating presenter (single-instance handshake, shows a hidden panel) |
| POST | `/api/demo/restart` | Kills and relaunches the real Chrome demo driver |
| GET | `/api/voice` | Current operator mute state (`{"muted":false}`) |
| POST | `/api/voice` | Sets `{"muted":true|false}`; broadcasts a `kind:"voice"` SSE event to every stage |
| POST | `/api/voice/health` | Stage reports its AudioContext state/visibility/mute; stored in the journal for diagnosis |
| GET | `/api/models?provider=…` | Live model catalog of a provider (OpenCode 34 models, Anthropic, Ollama), cached 2 min |

### SSE events

| Event | Fields | Meaning |
|---|---|---|
| Turn packet | `turn_id`, `streaming`, `cue`, `active_expression`, `active_route`, `stats`, `agent` | A turn starts; sets expression, gesture, demo screen and shows the decision |
| `kind:"audio_chunk"` | `turn_id`, `seq`, `sample_rate`, `pcm_base64`, `frames`, `final`, `subtitle?` | Audio + visemes; `final` marks the end |
| `kind:"agent"` | `agent` telemetry | Decision/state update (also emitted for silences) |
| `kind:"route"` | `route` | Operator changed the demo module; the Chrome driver opens that screen |

### Conversation journal and monitoring

Every comment, turn, action result, silence, fallback and error is appended as one JSON line to
`.valentina/conversations.jsonl` by `crates/orchestrator/src/conversation_log.rs` (best-effort, local, no external
calls). The demo mirror tails the file into `.valentina/conversations.db` (SQLite via Node's built-in `node:sqlite`)
and exposes:

| Endpoint | Meaning |
|---|---|
| `GET /journal/stats` | Counters: comments/rejected, turns, actions/failures, errors, silences, fallbacks, average latency, tokens |
| `GET /journal/events?kind=&q=&limit=&offset=` | Paged raw events (conversation, actions, errors filters) |
| `GET /journal/export` | Full NDJSON for offline analysis |
| `GET /api/conversations` | Orchestrator fallback reading the NDJSON tail when the mirror is stopped |

The operator page **/monitor** renders those counters and events, highlights failures/errors, and exports the journal.
Each turn row carries the exact speech, the validated action list, route, latency, tokens and warnings; comments are
stored verbatim (including rejected prompt-injection attempts) so the prompt and safety rules can be corrected from
real evidence.

## Voice and lip-sync

The floating app has a native speaker button and a menu item; the desk page has the same mute toggle. The stage keeps
an inaudible Web Audio source alive, resumes the context before every streamed chunk and after focus/visibility/
`statechange` interruptions, and resyncs the last packet if SSE reconnects mid-turn. Only an explicit operator mute
(`POST /api/voice`) silences the audio; text, gestures and subtitles continue. Audio-context state changes and turns
where Deepgram returned no audio are written to the journal and highlighted in `/monitor`.

Unchanged from the previous architecture (TTS, streaming, viseme analysis, avatar, OBS):

| Piece | Detail |
|---|---|
| TTS | Deepgram Flux `/v2/speak`, voice `flux-valentina-es`, speed 0.8x, expressivity 0 (normal) |
| Streaming | PCM read as it arrives; every sentence synthesized in parallel, played in order |
| Phone numbers | 9-digit numbers read digit by digit; subtitles keep the digits |
| Lip-sync | LPC formants → Spanish vowels, 19 ARKit channels at 60 FPS, 14-frame lookahead |
| Browser | Web Audio gapless scheduling with 0.3 s pre-roll; underruns shift the clock |
| Safety | protocol lines / markdown / emojis / stage directions never reach the synthesizer |

## Optional VTuber 3D mode (Open-LLM-VTuber)

The 3D rehearsal page (`/stage?source=vtuber`) can use [Open-LLM-VTuber v1.2.1](https://github.com/Open-LLM-VTuber/Open-LLM-VTuber) as its conversation and audio source. The project was reviewed against the upstream source (MIT) and only the parts that fit a Rust, single-machine, 16 GB broadcast were kept:

| Kept | Where | Why |
|---|---|---|
| `client-ws` protocol semantics (chain start/end, synth-complete → playback-complete ack, interrupt, WAV + volume payloads, `set-model-and-conf` emotion map, `user-input-transcription`) | `web/js/vtuber-source.js`, `web/test/vtuber-source.test.mjs` | Small validated adapter; the Python runtime stays external |
| Microphone protocol (16 kHz float chunks + end marker) with discrete recordings | `web/js/vtuber-mic.js` | No always-on capture: the microphone only opens on request |
| TTS text filter (single-asterisk stage directions, nested brackets/parentheses/angle brackets, emoji) | `crates/orchestrator/src/llm.rs` (`speakable`) | Keeps directions and emoji out of Deepgram; audio only, subtitles keep the model text |
| Volume → mouth envelope for engines without phonemes | `web/js/vtuber-source.js` (`volumeFrames`) | Amplitude lip-sync for upstream audio |

Endpoint discovery and health: the orchestrator validates `VTUBER_BACKEND_URL` (ws/wss, loopback only), probes the upstream HTTP port with a 450 ms timeout and serves `GET /api/vtuber` (`configured`, `ws_url`, `reachable`, `latency_ms`, `detail`). The page reads it before connecting, reports whether the backend is up, reconnects with capped backoff (1→15 s) after an unexpected drop and stops retrying on **Desconectar**.

Deliberately not imported: the Python runtime and its torch/ASR/TTS providers (memory cost on a 16 GB host that already runs OBS, Chrome and the Three.js stage), Live2D assets/rendering, MCP tool execution (the commercial brain only executes whitelisted actions) and the Bilibili live connector. Ported filter semantics are noted in the function comment.

## Live platform ingestion (TikTok, Twitch, custom)

The presenter no longer depends on the chat simulator: `live-bridge/` connects real platforms and posts normalized
events to the orchestrator. It is a small Node.js service with no build step and one optional dependency (the TikTok
connector); the Rust orchestrator stays free of third-party protocol code.

| Layer | Piece | Responsibility |
|---|---|---|
| Adapters (Node) | `live-bridge/src/tiktok.mjs`, `twitch.mjs`, `stdin.mjs` | Translate platform events, reconnect, batch every second |
| Transport | `live-bridge/src/publish.mjs` | Group by platform, heartbeat quiet sources, retry with capped backoff, optional `X-Valentina-Token` |
| Contract (Rust) | `crates/orchestrator/src/live.rs` | `POST /api/live/events` bounds and per-event validation; `GET /api/live` telemetry |
| Moderation | `AppState::ingest_comment` | Same moderated queue and journal as `/api/comment`; nothing bypasses it |
| Prompt | `Perception.viewer_count`, `likes`, `recent_gift` | Real metrics only; the model is told not to invent numbers |

Comments are untrusted: platform, user, gift and text strings are length-bounded, comments go through the existing
prompt-injection/offensive filter and reach the model only inside guillemets. Non-comment events update telemetry
(`gifts`, `likes`, `viewers`, `follows`, `shares`, `joins`) and three prompt signals: the latest gift, the number of
new followers and the last gifts/follows/shares/joins. A gift, new follower or share also wakes the agent once (throttled
to one wake per 8 s) with the `LiveActivity` trigger, so it can thank or greet without waiting for the idle timer.

Names travel with the events: new followers and viewers that entered are kept (deduplicated, sanitized, bounded),
rendered in the prompt as `NUEVOS SEGUIDORES … (Rosa, Ana)` and `ESPECTADORES QUE ENTRARON …`, shown on the Escritorio
and in the admin card, and returned by `GET /api/live` as `follower_names` / `viewer_names`. The model is told to use
those names without inventing any.

The operator configures the sources in **Configuración → Operación → En vivo: TikTok y Twitch** (persisted in
`.valentina/config.json`): TikTok usernames and Twitch channels (comma-separated), auto-start on boot, and the
**Guardar nombres / Iniciar puente / Detener** controls. The Rust orchestrator owns the Node process
(`crates/orchestrator/src/live_bridge.rs`): it runs it with `kill_on_drop`, reports PID, sources, dependency state and
the log tail through `GET /api/live/bridge`, and the bridge exits by itself when the orchestrator stays unreachable for
two minutes, so a crash cannot leave an orphan connector.

```sh
npm --prefix live-bridge install
LIVE_TIKTOK_USER=tu_usuario LIVE_TWITCH_CHANNEL=tu_canal npm --prefix live-bridge start
```

The desk page shows a **Chat en vivo** card (connected platforms, viewers, likes, last gift) and `GET /api/live` returns
the same data. The orchestrator has no authentication and binds `127.0.0.1`: never expose it to the internet; set
`LIVE_BRIDGE_TOKEN` when the machine is shared so `POST /api/live/events` requires the header. Video output is unchanged:
OBS captures the scene and pushes whichever RTMP destination the operator configured, including a custom platform.

### Opening demonstration

Every launch starts with a fixed, verified opening instead of leaving the first screens to chance (it used to start on
the kardex): `crates/cognitive-core/src/opening.rs` defines nine steps, each with the screen/action to use and the line
the presenter should say:

1. `/dashboard` panel; 2. POS sale with two real catalog products (shortest names, so the action stays under the
64-character query limit); 3. charge; 4. explain the issued receipt («nota de venta»/boleta, print, e-mail/portal);
5. close the sale; 6. `/documents/create` (electronic invoice/receipt, series, SUNAT beta); 7. `/documents` (issued
documents and SUNAT status); 8. `/purchases` (supplier invoices, credit, SUNAT validation); 9. `/reports/sire/rvie`
(SIRE for the accountant).

The agent forces the step's route/action on voluntary turns and the perception carries its guidance, so the speech
matches the screen; the model still writes every sentence and may answer any billing/SUNAT question with the verified
knowledge. A viewer comment or a gift pauses the opening without losing the step, and the pointer only advances when the
turn is actually admitted to speak: a silenced turn (`tope de intervenciones`) retries the same step instead of
skipping it. When the opening ends, the screen rotation below takes over with the remaining modules. The POS sale uses a
demo product picked from `knowledge/portal_routes.json` (never an invented product), and every screen is an existing
route of that catalog; no new views are added.

### Screen rotation

The audience should see every module instead of one page stuck on screen. The agent records each real screen change
(boot, decisions and operator commands) in `AgentState.recent_routes` (last 6) and `shown_routes` (coverage). The
perception renders the coverage ("5 de 14 módulos mostrados") and the pending module routes with an
instruction to vary. The list is the cartesian module enum filtered by the verified portal catalog (14 of 15: the
hosted demo has no hotel vertical yet). Enforcement lives in `rotation_checked` (`crates/orchestrator/src/agent.rs`): a voluntary turn may
not repeat a recently shown screen (it is replaced by the first pending module), and a screen open for more than 90 s
rotates to an unseen module. Replies to a viewer keep the screen they asked about, and guided flows (POS sale, system
tour, access demo, configuration walkthrough) always keep their own step. Every substitution is journaled as a decision
warning.

## Measured performance

| Metric | Before (documented) | Now (measured) |
|---|---|---|
| Comment → decision metadata (one `#V1` line) | — | 2.2–3.3 s average to the first frame (model reasoning + prefill) |
| Protocol overhead (first frame → first speakable sentence) | — | **70–115 ms** |
| Comment → voice, nothing playing (real server, real TTS) | 2.8–3.5 s | **3.2–4.0 s** typical, 4.0–6.9 s under provider peaks |
| Decision → first PCM audio chunk (TTS first chunk) | ~0.8 s | **0.6–0.9 s** |
| Comment arriving while another answer plays | ~1.2 s after that answer ends | decision packet 2.6–3.4 s after the comment; speaks ~0.7 s after the packet |
| Urgent question interrupting an autonomous monologue | not automatic | cuts **2–8 s before** the monologue's natural end, at a sentence boundary |
| Greeting/emoji during an answer | did not interrupt | does not interrupt (measured: previous turn ran to completion, answer waited 154 ms after it) |
| 30 min with nobody watching | non-stop scripted monologues | 11 autonomous interventions / 29 silences, adaptive holds 9→18→36→60 s |
| LLM calls per decision | 1 | **1** |
| Tokens per decision (system prompt cached) | ~8.3k | **~9.7k** (8.7k–10k, mostly the cached persona + knowledge) |
| Idle-hour cost (silence decisions only) | not applicable | ~390k tokens per 30 min before the silent backoff; hourly budget stops it at 500k |
| Deep reasoning on a complex product question | not applicable | up to 9.4 s to the first sentence (`LLM_REASONING=auto`) |


## Configuration

All variables live in `.env` (git-ignored); `.env.example` documents every one. Operator changes made in
`/config` are stored separately in `.valentina/config.json` (atomic write, git-ignored, optional
`VALENTINA_SETTINGS_PATH`); missing values inherit `.env` and secrets never leave `.env`.

| Variable | Purpose |
|---|---|
| `DEEPGRAM_API_KEY` | Voice (required for audio) |
| `DEEPGRAM_VOICE_MODEL`, `DEEPGRAM_VOICE_SPEED`, `DEEPGRAM_VOICE_EXPRESSIVITY` | Voice tuning: speed `0.8` (0.8x, range 0.5–1.5), expressivity `0` (normal, range −2…2) |
| `DEEPGRAM_TTS_ENDPOINT`, `DEEPGRAM_TTS_WS_ENDPOINT` | `/v2/speak` REST/WebSocket endpoints (validated `https://`/`wss://`) |
| `LLM_PROVIDER` | `opencode`, `anthropic`, `ollama` or `rules` (contingencies only) |
| `OPENCODE_API_KEY`, `OPENCODE_MODEL`, `OPENCODE_BASE_URL` | OpenCode Go brain (DeepSeek V4.1 by default) |
| `ANTHROPIC_API_KEY`, `LLM_MODEL` | Claude brain (optional) |
| `OLLAMA_URL`, `OLLAMA_MODEL` | Local fallback brain |
| `LLM_REASONING` | `auto` (light by default, deep for complex questions), `low`, `medium`, `high` |
| `LLM_SUPPORTS_REASONING`, `LLM_FIRST_SENTENCE_TIMEOUT_SECS`, `LLM_REQUEST_TIMEOUT_SECS`, `LLM_TEMPERATURE` | Provider-capability overrides (empty = detected) |
| `VALENTINA_MEMORY_PATH` | Memory snapshot (default `.valentina/memory.json`) |
| `VALENTINA_WHATSAPP`, `VALENTINA_TRIAL_TEXT`, `VALENTINA_PRICE_REFERENCE` | Offer facts injected into the prompt (never invented by the model) |
| `VALENTINA_COMMERCIAL_COOLDOWN_SECS` | Commercial cooldown (default 240) |
| `VALENTINA_IDLE_MIN_SECS`, `VALENTINA_IDLE_MAX_SECS` | Adaptive silence between her own turns (6 / 55) |
| `VALENTINA_REPLY_GAP_MIN_SECS`, `VALENTINA_REPLY_GAP_MAX_SECS` | Silence after answering a viewer (4 / 25) |
| `VALENTINA_MAX_CONSECUTIVE`, `VALENTINA_CONSECUTIVE_COOLDOWN_SECS` | Consecutive-intervention cap (7) and forced pause (18) |
| `VALENTINA_SILENCE_HOLD_SECS` | Base hold after a silence decision (escalates ×2 up to 60 s) |
| `VALENTINA_INTERRUPT_MAX_WAIT_SECS` | Longest wait for a sentence boundary when cutting a monologue (2.5) |
| `VALENTINA_LLM_CALLS_PER_MIN`, `VALENTINA_LLM_MIN_INTERVAL_SECS`, `VALENTINA_TOKEN_BUDGET_HOUR` | Model rate and budget guards (12 / 1.5 / 1M); prompt-cache reads count at a tenth of a token |
| `ORCHESTRATOR_BIND` | Listen address (default `127.0.0.1:7878`) |
| `VTUBER_BACKEND_URL` | Optional Open-LLM-VTuber backend for the 3D rehearsal page (loopback only, default `ws://127.0.0.1:12393/client-ws`) |
| `live_tiktok_user`, `live_twitch_channel`, `live_auto_start` (settings page, persisted in `.valentina/config.json`) | Live sources and auto-start; fall back to the environment variables when empty |
| `LIVE_TIKTOK_USER`, `LIVE_TWITCH_CHANNEL`, `LIVE_TIKTOK_SIGN_API_KEY`, `LIVE_STDIN`, `LIVE_STDIN_PLATFORM` | Defaults for headless runs (read by `live-bridge/`; the admin panel overrides the two usernames) |
| `LIVE_BRIDGE_TOKEN` | Optional shared secret required by `POST /api/live/events` |


## Tests

### Automated suites

```bash
cargo test --workspace
node --test web/test/*.test.mjs
```

**Measured on this machine (macOS, Apple M4, Rust 1.95, Node 24.14):**

| Suite | Result |
|---|---|
| `cargo test --workspace` | **158 passed, 0 failed** — 62 cognitive-core unit (opening flow and screen rotation included), 16 live-scenario integrations, 64 orchestrator (LLM/audio/HTTP/agent/settings/VTuber endpoint/live ingestion/bridge lifecycle), 5 commercial-brain, 4 director-protocol, 7 viseme-engine |
| `npm --prefix live-bridge test` | **11 passed, 0 failed** — batching/retry/heartbeats, TikTok and Twitch event mapping, stdin, .env loader |
| `node --test web/test/*.test.mjs` | **33 passed, 2 failed** — the two failures are the pre-existing avatar face-geometry tests (`the rounded O…`, `the eye overlays…`), identical before this work and unrelated to the brain. The avatar-motion suite is pseudo-random (`BodyLanguage` uses `Math.random`), so its head-yaw assertion (`palm inward…`) also fails intermittently (≈1 in 3 runs); it is the only flaky case. The 35 tests include the VTuber adapter (reconnect, transcription, protocol ack) and microphone capture |
| `cargo clippy --workspace --all-targets` | no warnings |
| `cargo fmt --all -- --check` | workspace formatted (`rustfmt`) |

The Rust scenarios cover the 30-minute broadcast without viewers, multiple users, complex technical questions,
non-billing conversation, a returning viewer, repeated questions, a spontaneous topic change, resuming an interrupted
thread, a correction, a rejected offer, offensive comments, prompt injection, provider outage, restart persistence,
excessive advertising, duplicate/unauthorized actions and headerless model output.


### Conversation evaluations with the real model

The offline harness drives the production prompt, memory, scheduler and decision protocol against the configured
provider (no HTTP server, no TTS) and evaluates a whole session transcript:

```bash
cargo run -p orchestrator --bin transcript_eval -- --turns 18 \
  --scenario tests/eval/scenario_showcase.json --out .valentina/eval_showcase.json
LLM_REASONING=low cargo run -p orchestrator --bin transcript_eval -- --turns 18
```

The scenario files under `tests/eval/` cover: multiple viewers, complex technical questions, non-billing conversation,
a returning viewer, repeated questions, topic change request, an interrupted thread, an offensive comment, a
prompt-injection attempt and a session with no viewers at all.

### Results of the sessions evaluated against the real model (DeepSeek V4.1 Flash)

| Scenario | Interventions | Silences | Words/turn | Ends in question | Repeats an explanation | Commercial mentions | Quality |
|---|---|---|---|---|---|---|---|
| `showcase` (auto reasoning) | 10 | 8 | 39.2 | 40% | **0%** | 10% | **passes** |
| `showcase` (`LLM_REASONING=low`) | 12 | 6 | 40.3 | 33% | **0%** | 8% | **passes** |
| `repeats` (price/trial questions repeated) | 6 | 2 | 27.0 | 17% | **0%** | 50%¹ | **passes** |
| `idle` (30 min without viewers) | 11 | 29 | 36.4 | 18% | **0%** | 0% | **passes** |

¹ a session where every single question is about price or trial: the commercial density is a property of the scenario,
not of the behaviour, so the stress scenario uses a commercial profile (`--max-commercial-ratio 0.65`).

| Latency (model only) | Average | Maximum |
|---|---|---|
| `showcase` auto · first `#V1` frame | 2 239 ms | 6 566 ms |
| `showcase` auto · first speakable sentence | 2 321 ms | 6 689 ms |
| `showcase` low · first `#V1` frame | 3 152 ms | 9 269 ms |
| `showcase` low · first speakable sentence | 3 265 ms | 9 406 ms |
| `repeats` · first sentence | 2 968 ms | 5 951 ms |
| `idle` · first sentence | 1 495 ms | 9 941 ms |

Tokens: ~9.7k per decision (cached system prompt + perception + response).

### Real transcript (showcase, auto reasoning)

```text
00 · [group · carismatica · 3777 ms] Rosa, una bodega con cuaderno es el caso más común que veo, y sí se puede
     ordenar. Con el POS vendes rápido, y al cerrar caja ya sabes cuánto entró sin sumar hojas. Y Carlos, el plan
     ilimitado está en noventa y nueve soles al mes, con comprobantes y usuarios sin límite. La prueba de un mes es
     gratis y en modo demo.
01 · [reply · confiada · 2834 ms] Sí, doctora Elena. Tiene kardex por lote con fecha de vencimiento, así sabe qué se
     le vence primero antes de que sea pérdida.
02 · [reply · confiada · 2974 ms] Marco, el 10.5% sí lo tiene, es la tasa especial MYPE para restaurantes. Comandas
     de cocina no, eso te lo digo de frente: no hay mapa de mesas ni envío a cocina. Lo que sí resuelve es la boleta
     al 10.5, la venta rápida en POS y tu inventario.
03 · [group · confiada · 4606 ms] Jorge, sí: el RVIE y el RCE se generan y se comparan contra la propuesta de SUNAT,
     y de ahí sale el archivo para CONCAR o CONTASIS. Tu contador deja de esperar planillas. Y TransSur, las guías de
     remisión electrónicas sí están, y la detracción SPOT también.
05 · (silencio) la modelo decidió no intervenir · próxima evaluación en 9 s
06 · [continue · confiada · 6963 ms] Marco, algo que sí te va a servir: en el POS cobras mixto en la misma boleta,
     efectivo con Yape o tarjeta, y el borrador queda guardado si se corta la luz a media venta.
07 · [reply · carismatica · 3336 ms] Rosa, para una bodega el inventario es simple: tú registras lo que entra y cada
     venta descuenta stock sola. Aquí en el kardex ves cuánto te queda de cada producto y cuánto vale tu mercadería.
     ¿Qué parte era la que te confundía?
11 · [topic · alegre · 4556 ms] Lucia, tiene razón, nos pusimos muy técnicos. Cambio de tema: son las dos y veinte de
     la mañana y sigues aquí, así que algo te tiene entretenida. ¿Qué prefieres, que hablemos de negocios raros o de
     inventos tecnológicos que nadie pidió?
```

### Real transcript (30 minutes without a single viewer)

```text
00 · [init · carismatica · 4482 ms] Son las dos y veinte de la mañana y aquí sigo, oye. Mientras arranca esto, te
     cuento algo que casi nadie revisa antes de emitir: si el RUC de tu cliente está habido y activo. El sistema lo
     avisa antes de que mandes la factura.
01 · [continue · confiada · 4354 ms] Y algo que sí genera rechazos: no puedes emitir una factura con fecha de hace
     una semana. El sistema te frena a los tres días calendario, así no te enteras del error cuando ya es multa.
02 · [ask · carismatica · 5675 ms] Mientras el chat despierta, si alguien anda por aquí: cuéntame qué vendes. Con eso
     te digo qué parte del sistema te ahorraría más tiempo, sin vueltas.
03 · [topic · pensativa · 5450 ms] A esta hora ya casi nadie anda por acá, así que aprovecho para algo que sí importa
     a fin de mes: el kardex valorizado en formato 13.1. Lo dejo en pantalla. Si tu stock no cuadra, el problema casi
     nunca es la venta, es lo que nunca se registró.
04 · [topic · confiada · 6810 ms] Ya que nadie escribe, dejo una duda que sí vale: ¿revisas que la factura que te
     entrega tu proveedor exista de verdad ante SUNAT? Con un clic el sistema te lo confirma, y te ahorras el susto de
     meter un gasto que no existe.
05..08 · (silencio) 9 s → 18 s → 36 s → 60 s (backoff adaptativo)
09 · [topic · pensativa · 6236 ms] Cambio de tema para no repetirme: si cobras mensualidades, alquileres o servicios
     fijos, el sistema emite solo esos comprobantes cada día a las seis de la mañana. Tú no digitas nada, solo revisas.
```

### End-to-end smoke test (real server, real Deepgram TTS)

`node scripts/e2e_smoke.mjs` measures the same thing the previous architecture documented. Results of the last run:

| Measurement | Result |
|---|---|
| Comment → decision packet (nothing playing) | 2.1–6.5 s (includes the model's reasoning) |
| Decision packet → first PCM audio | 0.6–0.9 s |
| Comment → voice | 3.0–4.0 s (depending on provider latency) |
| Second viewer while an answer plays | packet 2.6 s after the comment, voice 3.2 s after the comment |
| Greeting/emoji during an answer | does **not** interrupt; the previous turn completes |
| Urgent question during a monologue | cut 3.3 s before the natural end, at a sentence boundary |
| Prompt injection / insult | HTTP 400 (never reaches the model) |
| Forged `#V1` line inside a comment | accepted but sanitized; the decision is unaffected |
| Duplicate speech in the packet | none |
| Errors/warnings in the server log | none |


## Architecture rules kept

- Pure Rust orchestrator, no new infrastructure: no LangChain/CrewAI/AutoGen, no vector database, no microservices.
- One model call per decision; the circuit breaker and the contingencies cover failures.
- The audiovisual pipeline was not rewritten: audio streaming, visemes, avatar, OBS and stage playback are the same
  components, now fed by validated decisions instead of scripted directions.
- Secrets only from `.env` (git-ignored); keys never appear in the process list (curl config on stdin).
- TikTok chat is adversarial input and is treated as data everywhere.

## Files

| Area | Path |
|---|---|
| Perception, decision protocol/parser, scheduler, memory, prompt, quality metrics | `crates/cognitive-core/src/` |
| Agent loop, telemetry, memory wiring | `crates/orchestrator/src/agent.rs` |
| LLM providers, provider profiles, sentence chunker, speech cleanup | `crates/orchestrator/src/llm.rs` |
| HTTP/SSE server, TTS streaming, viseme pipeline | `crates/orchestrator/src/lib.rs` |
| Moderation, comment queue, contingency answers | `crates/commercial-brain/src/lib.rs` |
| Offline conversation evaluator | `crates/orchestrator/src/bin/transcript_eval.rs` |
| Evaluation scenarios | `tests/eval/*.json` |
| Desk page (status and launch buttons) | `web/index.html`, `web/js/desk-page.js` |
| Floating presenter app (macOS) | `companion/Companion.swift`, `companion/build.sh`, `companion/Info.plist` |
| Real Chrome demo driver | `demo-agent-ts/mirror.ts`, `demo-agent-ts/actions.ts` |
| Configuration page, settings form and agent panel | `web/config.html`, `web/js/config-page.js`, `web/js/config-form.js`, `web/js/agent-panel.js` |
| Admin theme (vendored from Facturador PRO 4) and page extensions | `web/vendor/sunat/` (bootstrap, `system-theme.css`, IBM Plex fonts, icon sprite), `web/css/valentina-admin.css`, `web/js/valentina-shell.js` |
| Runtime settings persistence | `crates/orchestrator/src/settings.rs` |
| Optional VTuber backend endpoint validation and health probe | `crates/orchestrator/src/vtuber.rs` |
| 3D rehearsal page adapter for the upstream client websocket | `web/js/vtuber-source.js`, `web/js/vtuber-mic.js`, `web/stage.html` |
| Live chat bridge (TikTok, Twitch, custom stdin, event contract) | `live-bridge/src/*.mjs`, `live-bridge/README.md` |
| Opening demo flow (dashboard -> POS sale -> billing/SUNAT) | `crates/cognitive-core/src/opening.rs` |
| Live event contract, telemetry and prompt metrics | `crates/orchestrator/src/live.rs` |
| Bridge process lifecycle (spawn/stop/watch, admin API) | `crates/orchestrator/src/live_bridge.rs` |
| Live admin card and controls | `web/config.html`, `web/js/config-page.js` |
| Knowledge base | `knowledge/*.md` |

## Known limits and risks

- **OpenCode Go terms**: its documentation says Go is designed for coding agents and that traffic is monitored for
  abuse. A live presenter is not that kind of traffic, so the account could be limited.
- **Exposed key**: the OpenCode key was once pasted in a chat; it should be rotated.
- **Reasoning latency**: DeepSeek V4.1 Flash always reasons first. With `LLM_REASONING=auto` simple conversation stays
  close to the previous latency, but complex product questions pay for the deeper reasoning (see the table above).
- **Audience metrics require the bridge**: without `live-bridge/` connected there are no viewers/likes/gifts and the
  prompt says so; with it, only the numbers the platforms actually report reach the decision (never invented). The
  unofficial TikTok connector can be rate-limited or broken by TikTok protocol changes; Twitch and stdin keep working.
- **Demo executor**: decisions can request whitelisted demo modules and scenes, but the Playwright executor is still the
  isolated demo environment limitation described in `AGENTS.md`; the dashboard/OBS follow the requested route.
- **Placeholder avatar**: the procedural face is temporary until the professional rig is delivered.
- **Memory snapshot**: one JSON file per live; concurrent orchestrators writing the same path are not coordinated
  (run a single instance per broadcast).
- **Idle cost**: an empty chat still costs a decision every hold period (~9.7k tokens each, mostly the cached system
  prompt). The silent backoff stretches holds to 60 s and the hourly budget (500k tokens, configurable) is a hard stop;
  for multi-hour silent broadcasts consider raising `VALENTINA_TOKEN_BUDGET_HOUR` or lowering the idle frequency.
- **Provider variance**: measured latency depends on the provider's queue; the same scenario ranged 2.2–3.3 s between
  runs. The protocol adds only ~0.1 s; the rest is model reasoning.
- **Deep reasoning trade-off**: complex product questions use the deeper path and can take up to ~9 s to the first
  sentence. Force `LLM_REASONING=low` if the live demands faster answers over depth.
