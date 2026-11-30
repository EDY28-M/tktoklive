# Valentina — AI Live Presenter

Valentina is an AI host for TikTok LIVE and web broadcasts. She runs the show on her own, reads and answers chat comments, explains the billing system (Facturador PRO 4) through real-life cases, and invites viewers to the current offer. Her voice and lip-sync stream in real time to a 3D avatar.

This document describes the current state of everything that makes up Valentina: brain, show logic, voice, avatar, configuration, and known limits.

## Quick start

1. Put the keys in `.env` (see [Configuration](#configuration)).
2. Start the orchestrator from the repository root:

   ```bash
   cargo run -p orchestrator
   ```

3. Open the pages:

   | Page | URL | Use |
   |---|---|---|
   | Control dashboard | http://127.0.0.1:7878/ | Chat simulator, modes, expressions, demo screen |
   | OBS stage | http://127.0.0.1:7878/stage | Browser source for OBS (`?frame=portrait`, `?chroma=1`, `?nosub=1`) |

Browsers only play audio after a first click on the page. OBS browser sources play without it.

## How one turn works

```mermaid
flowchart LR
    C[Chat comment] --> M{Moderation}
    M -- insult --> X[Dropped]
    M -- ok --> D[Director]
    I[No comments] --> D
    D --> L[LLM streams text]
    L --> S[Sentence chunker]
    S --> T[Deepgram TTS per sentence]
    T --> A[Viseme analyzer]
    A --> E[SSE audio_chunk events]
    E --> B[Stage: Web Audio + ARKit lip-sync]
```

1. The **director** picks the next job: a queued comment first, otherwise one of Valentina's own lines.
2. The **LLM** streams the answer. It opens with a mood tag (`[alegre]`, `[pensativa]`…) that sets the avatar's expression.
3. Each finished sentence goes to **Deepgram** right away; sentences are synthesized in parallel and played in order.
4. The **viseme analyzer** turns the audio into 60 FPS ARKit mouth weights.
5. Audio and weights reach the browser as ~250 ms chunks over Server-Sent Events, and the stage plays them gaplessly.

## Brain

### Provider

The brain is pluggable. The active one is chosen with `LLM_PROVIDER`:

| Value | Model | Notes |
|---|---|---|
| `opencode` (current) | `deepseek-v4.1-flash` via OpenCode Go | OpenAI-compatible chat completions, `reasoning_effort: low` |
| `anthropic` | `LLM_MODEL` (e.g. `claude-sonnet-5-5`) | Needs `ANTHROPIC_API_KEY` |
| `ollama` | `qwen2.5:7b` local | Free, ~5 GB RAM, lower quality; warmed up at startup |
| `rules` | none | Scripted answers only |

If the chosen provider has no key, the server falls back to the local Ollama model. If the model fails or takes more than 12 s to produce its first sentence, the scripted line for that topic plays instead, so she never freezes.

Requests run through `curl` with its configuration piped on stdin, so API keys never appear in the process list.

### What she knows

The system prompt is built once at startup from:

- **Persona** (`VALENTINA_SYSTEM_PROMPT` in `crates/commercial-brain/src/lib.rs`): a calm, warm, funny Peruvian AI host who is also the team's data analyst and programmer. She talks like a person, not a brochure, and uses short sentences, natural pauses ("…") and an occasional soft filler or sigh. She doesn't greet like a manual, doesn't introduce herself again and again, and doesn't talk just to fill air.
- **Sales goal**: win clients without sounding pushy. Current offer: write to WhatsApp **973 601 133** for a discount and a one-month free trial. She mentions it now and then, not every turn.
- **Honesty rules**: system facts, prices and plans come only from the knowledge base. She matches features to the viewer's business and invents no prizes, raffles, dates, holidays or news. She never asks for private data in public chat.
- **Knowledge base**: `knowledge/producto.md`, `knowledge/funcionalidades.md`, `knowledge/migracion_y_planes.md`.

Every request also carries today's date in Peru, so she never guesses the day.

### Memory

She remembers the last 12 exchanges of the live (24 messages: viewer comments, show directions and her own lines). This is how she recalls a viewer's business or city and avoids repeating stories.

### Moderation and safety

- **Word filter** (`is_offensive`): insults and slurs in Peruvian and general Spanish (including leetspeak and stretched letters) are rejected before reaching the model.
- **LLM judgment**: for subtler cases (harassment, sexual content, mockery) the model answers `IGNORAR` and the turn is dropped silently, without interrupting her.
- **Prompt injection**: comments are quoted as untrusted text. Demo screens, scenes and gestures are chosen deterministically from the comment's topic, never by the model, so viewers cannot drive the browser demo.
- **Language guard**: a sentence in a non-Latin script (a known qwen drift into Chinese) cuts the answer before it reaches the voice.

## Show director

The director (`run_director` in `crates/orchestrator/src/main.rs`) ticks every 250 ms.

**Priority**

- A new comment replaces a monologue at once (playing or being prepared).
- A comment that arrives while another viewer's answer plays waits its turn.
- Insults never interrupt anything.

**Own lines (automatic mode)**

Each round of 7 monologues is shuffled at random:

| Kind | Per round | Word budget | Content |
|---|---|---|---|
| Thought | 3 | 32 | A short remark, reflection or observation; no pitch |
| Audience question | 1 | 32 | Invites the chat to comment |
| Work case | 1 | 65 | A realistic case from her job, ending on a real feature if natural |
| System tip | 1 | 45 | One useful thing about the module on screen, through a simple case |
| Offer | 1 | 45 | The WhatsApp offer, told through a client |

Work cases draw a character (18), a situation (18) and a tone (6) from shuffle bags, so nothing repeats until the whole list is used. Only cases and tips advance the on-screen demo module, so consecutive ones show different screens.

**Rests and pacing**

- After her own line she stays quiet for 6–14 s, as if reading the chat. After answering a viewer she picks up again after 2.5–5 s.
- The next line is generated while the current one still plays, so a turn starts right when the previous one ends.
- Inside a turn, real silence is inserted after each sentence: 650 ms after "…", 500 ms after a question, 320 ms after a period, 140 ms after a comma cut.
- Answers stop at the first sentence ending past the word budget (never mid-sentence), with a hard ceiling 30 words above it.

**Replies to comments**

Up to 55 words. Short and direct by default; when a viewer asks something that invites one (a business problem, something curious, what happened to her), she tells a brief case from her job.

## Voice and lip-sync

| Piece | Detail |
|---|---|
| TTS | Deepgram Flux `/v2/speak`, voice `flux-valentina-es`, speed 0.6, expressivity −1 |
| Streaming | PCM read as it arrives; each sentence synthesized in parallel |
| Phone numbers | 9-digit numbers are read digit by digit in groups ("nueve siete tres, seis cero uno…"); subtitles keep the digits |
| Currency | "S/ 99" is spoken as "99 soles" |
| Lip-sync | `SpeechVisemeAnalyzer`: LPC formants → Spanish vowels, lip closures, 19 ARKit channels at 60 FPS, 14-frame lookahead, 1.5 s context window |
| Browser | Web Audio schedules chunks gaplessly with a 0.3 s pre-roll; underruns shift the clock so lips stay in sync |
| Subtitles | The full text so far travels with the first chunk of each sentence |

### SSE events (`GET /api/events`)

| Event | Fields | Meaning |
|---|---|---|
| Turn packet | `turn_id`, `streaming: true`, `cue`, `active_expression`, `active_route`, `stats` | A new turn starts; sets expression, gesture and demo screen |
| `kind: "audio_chunk"` | `turn_id`, `seq`, `sample_rate`, `pcm_base64`, `frames`, `final`, `subtitle?` | Audio and visemes for the turn; `final` marks the end |

### HTTP API

| Method | Path | Purpose |
|---|---|---|
| POST | `/api/comment` | `{username, text}`; returns at once (`accepted`, `answering`, `queued`); 400 if moderated |
| POST | `/api/next-turn` | Operator skip: start the next comment or a new line now |
| POST | `/api/mode` | `automatic` (talks on her own), `manual` (answers only), `paused` |
| POST | `/api/expression` | Force one of six expression presets, optionally with a spoken preview |
| GET | `/api/state` | Last turn packet |

## Avatar

The current model is `web/assets/valentina_rigged.glb`, a contract-compatible placeholder until the commissioned professional rig arrives (brief in `avatar-pipeline/references/commission/`).

- **Rig**: Mixamo-named bones for the bust, arms (with twist bones) and hands, plus hair spring chains; dual-quaternion skinning; procedural arm solver, blinking, gaze and breathing.
- **Face**: 52 ARKit blend shapes; six expression presets (`alegre`, `carismatica`, `confiada`, `pensativa`, `sorprendida`, `preocupada`) driven by the model's mood tag.
- **Teeth**: two 14-tooth arches with gums (`avatar-pipeline/build_teeth.py`). The arch is centred on the mouth (the face is ~2.5 mm asymmetric) and follows the cheek profile, so the teeth reach both lip corners without dark gaps. A poke-through check confirmed no tooth or gum crosses the skin at rest, with the jaw fully open, or smiling.
- **Rebuild order**: `fix_arm_skinning` → `build_teeth` → `repaint_eyes` → `refine_hands` (see `README.md`). The pre-fix model is kept as `avatar-pipeline/export/valentina_rigged_preteethfix.glb`.

## Measured performance

| Metric | Before | Now |
|---|---|---|
| Comment → first audio (scripted answer) | 19.5 s | 0.8 s |
| Comment → voice heard (DeepSeek, interrupting a monologue) | — | 2.8–3.5 s |
| Comment → voice heard (waiting behind another answer) | — | ~1.2 s after that answer ends |
| Silence between back-to-back turns | ~3.6 s | ~1.2 s |
| Quiet rest between her own lines | none | 6–14 s (by design) |
| DeepSeek thinking before the first sentence | — | 1.7–2.4 s (cannot be disabled on this model) |

## Configuration

| Variable | Purpose |
|---|---|
| `DEEPGRAM_API_KEY` | Voice (required for audio) |
| `DEEPGRAM_VOICE_MODEL`, `DEEPGRAM_VOICE_SPEED`, `DEEPGRAM_VOICE_EXPRESSIVITY` | Voice tuning |
| `LLM_PROVIDER` | `opencode`, `anthropic`, `ollama` or `rules` |
| `OPENCODE_API_KEY`, `OPENCODE_MODEL`, `OPENCODE_BASE_URL` | OpenCode Go brain |
| `ANTHROPIC_API_KEY`, `LLM_MODEL` | Claude brain (optional) |
| `OLLAMA_URL`, `OLLAMA_MODEL` | Local fallback brain |
| `ORCHESTRATOR_BIND` | Listen address (default `127.0.0.1:7878`) |

`.env` is git-ignored; `.env.example` lists every variable.

## Files

| Area | Path |
|---|---|
| Persona, show planner, moderation, scripted fallbacks | `crates/commercial-brain/src/lib.rs` |
| LLM providers, sentence chunker, mood tags, voicing | `crates/orchestrator/src/llm.rs` |
| Director, turns, audio streaming, HTTP/SSE server | `crates/orchestrator/src/main.rs` |
| Viseme analyzer | `crates/viseme-engine/src/analyzer.rs` |
| Stage renderer and streamed playback | `web/js/avatar-stage.js` |
| Dashboard and OBS page | `web/js/control-center.js`, `web/stage.html` |
| Knowledge base | `knowledge/*.md` |
| Avatar pipeline | `avatar-pipeline/*.py` |

## Tests

```bash
cargo test --workspace
```

```bash
node --test web/test/*.test.mjs
```

Rust tests cover moderation, the show planner (no repeats, round mix), the sentence chunker, mood tags, phone-number voicing, pauses and the date. Two web face tests ("rounded O" and the eyelids test) were already failing before this work.

## Known limits and risks

- **OpenCode Go terms**: its documentation says Go is designed for coding agents and that traffic is monitored for abuse. A live presenter is not that kind of traffic, so the account could be limited. Usage limits: 20% of the monthly allowance per 5 hours, 50% per week.
- **Exposed key**: the OpenCode key was once pasted in a chat; it should be rotated.
- **Response time**: DeepSeek V4.1 Flash always reasons first (~2 s). Faster answers would need a model that can switch reasoning off.
- **Restarts**: the story shuffle bags and chat memory reset when the server restarts.
- **Placeholder avatar**: the procedural face is temporary until the professional rig is delivered.
- **Not under version control**: the project folder is not a git repository, so none of this is committed.
