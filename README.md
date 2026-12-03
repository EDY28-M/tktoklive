# Valentina Studio

Valentina runs the default studio and OBS output from the Rust orchestrator. The brain is autonomous: every turn the
language model emits one validated decision frame (intent, topic, expression, demo module, scene, offer) and the
orchestrator only executes it. Perception, hybrid memory, adaptive pacing, commercial cooldown and telemetry live in
`crates/cognitive-core` and `crates/orchestrator/src/agent.rs`; see [VALENTINA.md](VALENTINA.md) for the full
architecture, configuration and measured results. The optional **VTuber 3D** page uses Open-LLM-VTuber as a conversation and audio source while rendering Valentina in the existing Three.js stage. It does not install a second renderer or import Live2D assets.

## Try the optional 3D mode

1. Set up [Open-LLM-VTuber v1.2.1](https://github.com/Open-LLM-VTuber/Open-LLM-VTuber/releases/tag/v1.2.1) separately using its [quick start](https://docs.llmvtuber.com/en/docs/quick-start/). Keep its backend on `127.0.0.1:12393` (or point `VTUBER_BACKEND_URL` at another loopback port). Providers and credentials stay in that project's configuration.
2. With the Valentina orchestrator running on port `7878`, open [VTuber 3D](http://127.0.0.1:7878/stage?source=vtuber&frame=wide); the page shows whether the backend answers and then you select **Conectar**.
3. Send a message or select **Grabar voz** and grant microphone permission. Select **Enviar grabación** to send it to the upstream ASR; capture ends automatically after 20 seconds. The microphone is never opened on connect.
4. Playback proceeds one sentence at a time, with subtitles and gesture changes. **Interrumpir** stops both playback and queued sentences. Canceling before a reply starts also closes the session; select **Conectar** again to continue.

The 3D page opens its **own** WebSocket session; it does not mirror the Live2D browser tab or the Rust/OBS conversation. The mode works only from a loopback-served page. The orchestrator validates `VTUBER_BACKEND_URL` (loopback only), probes the upstream with a 450 ms timeout for `GET /api/vtuber` and the page reconnects with capped backoff (1→15 s) after a drop; **Desconectar** stops the retries. The ASR transcription is shown as "Te escuché: …". It accepts text, WAV audio and supported expression IDs; it does not load upstream avatars, images or URLs. Open-LLM-VTuber provides audio levels rather than phonemes, so its lip-sync is amplitude-based. Its TTS is not automatically Deepgram; the native Valentina mode still uses its own voice and Spanish ARKit analyzer. The integration tests use recorded and synthetic fixtures, not a live provider or a physical microphone.

If the panel says the backend is not detected, start the upstream service and check `curl -s http://127.0.0.1:12393/`; `GET http://127.0.0.1:7878/api/vtuber` reports the configured endpoint, reachability and latency. Do not run this mode with an untrusted server bound to that port or expose the scope to a remote browser. On the 16 GB host, avoid testing a heavy local LLM at the same time as Blender and OBS.

## Live chat from TikTok and other platforms

The video keeps going out through OBS; the conversation enters through a small local bridge. It translates each
platform to one normalized contract and posts it to the orchestrator, which moderates every comment with the same
filter the chat simulator uses and never lets platform data become an instruction.

Open **Configuración → Operación → En vivo: TikTok y Twitch**, type your TikTok username (a layout) and/or Twitch
channel, press **Guardar nombres** and **Iniciar puente**. The orchestrator owns the bridge process: it also starts it
on the next boot when a source is saved, stops it with **Detener**, and the bridge exits by itself if the orchestrator
disappears.

Every broadcast opens with the same verified flow instead of starting on the kardex: **dashboard → POS sale (real demo
products, charge, receipt) → receipt explanation → invoice creation → issued documents → purchases → SIRE**. It uses
only screens/actions that already exist in the demo catalog and the sale uses the demo's own products; a viewer question
pauses the opening without losing its place and a silenced turn retries its step.

The demo screens then rotate on their own: the agent sees which modules were already shown and which are pending, a
voluntary turn cannot repeat a recently shown screen, and a screen left open for more than 90 s moves to an unseen
module, so the audience keeps seeing the whole product instead of the same page (the host demo verifies 14 of the 15
modules; hotels is not in this portal instance).

```sh
npm --prefix live-bridge install          # one-time: only the TikTok adapter has a dependency
# Then use the admin panel, or run it by hand:
LIVE_TIKTOK_USER=tu_usuario LIVE_TWITCH_CHANNEL=tu_canal npm --prefix live-bridge start
```

| Source | Needs | Notes |
|---|---|---|
| TikTok LIVE | `LIVE_TIKTOK_USER` | Unofficial connector; retries automatically after a drop |
| Twitch | `LIVE_TWITCH_CHANNEL` | Anonymous read, no credentials stored |
| Any other platform (including your own) | `LIVE_STDIN=1` or a direct POST | One JSON event per line; full contract in [live-bridge/README.md](live-bridge/README.md) |

Comments, gifts, likes, viewers, follows, shares and joins reach the Escritorio card **Chat en vivo** and
`GET /api/live`; **names** of new followers and of viewers who entered are shown there and in the admin card. Viewer
counts, likes, the latest gift, follower/viewer names and the recent activity also reach the decision prompt (only when
the data is real), so Valentina can greet or thank by name without inventing anyone. Set `LIVE_BRIDGE_TOKEN` on both sides when the machine is shared. The bridge is stateless: stop it
and Valentina simply runs without an external chat source. The sources can also live in `.env`: `./scripts/up.sh`
starts the bridge automatically when one is configured (stop it with `./scripts/up.sh stop`).

## Two separate desktop apps

The presenter and the billing demo are **two independent windows**, never a character embedded in a web page:

| App | What it is | How it starts |
|---|---|---|
| **Valentina (floating)** | Native macOS app (`companion/`, Swift + WKWebView): borderless, transparent, always-on-top, draggable from anywhere. It renders the same Three.js stage, speaks with the live audio and keeps a ✦ menu in the menu bar. | `./companion/build.sh` builds it; the orchestrator opens it on startup (`VALENTINA_COMPANION_AUTOSTART=0` opts out). |
| **Chrome demo** | A real **Google Chrome window** (app mode, dedicated profile) on the demo portal, driven by Playwright. No address bar, no character overlaid. | `demo-agent-ts/mirror.ts` is started by the orchestrator; the desk page can reopen it. |

```sh
./companion/build.sh                      # builds companion/build/Valentina Companion.app
./companion/run.sh                        # optional: shows it without restarting the orchestrator
npm --prefix demo-agent-ts install        # one-time, for the Chrome driver
```

LaunchServices refuses ad-hoc-signed bundles opened from a source checkout (`open -a` → error `-10825`), so neither
the orchestrator nor `run.sh` use the Finder/open path: they run the executable directly. Do not double-click the
`.app` while it lives inside the repository; use the orchestrator, `run.sh`, or the Escritorio page buttons.

The driver (`demo-agent-ts/mirror.ts`, Playwright `playwright-core` 1.64.0 + installed Google Chrome) launches Chrome
with `--app=${DEMO_APP_BASE_URL}/dashboard`, logs in with `DEMO_ACCOUNT_USER`/`DEMO_ACCOUNT_PASS` when set, follows the
orchestrator's route events and performs the live actions. It only opens the verified tenant routes from
`demo_tools.ts`, sends back any navigation that leaves the portal and closes popups. The profile lives in
`.valentina/chrome-demo`; if automatic login is not configured, run `npm --prefix demo-agent-ts run mirror:login` once
and log in by hand. Without Chrome it falls back to a Chromium window. A CDP screencast is available on
`http://127.0.0.1:7879/mirror.mjpeg` only while an operator page actually requests it. The demo Chrome profile has
Chrome's password manager and leak-detection bubbles disabled (saved logins removed), and the demo administrator and
seller passwords are strong values stored only in `.env`; that keeps the browser's «Cambia tu contraseña» alert off
the live screen.

For OBS, capture the two windows separately (or capture the display): Valentina floats in its own app and Chrome shows
the portal in another window, so nothing has to be composited inside the browser.

**Voice control.** The floating app has a native speaker button in its top-right corner (and a «Silenciar voz» item in
the ✦ menu); the desk header has the same **Silenciar voz / Activar voz** button. Both call the local
`GET/POST /api/voice` state, so the change applies to the companion, the browser stage and the configuration page. The
stage keeps its Web Audio context alive with an inaudible source, resumes it before every audio chunk and on focus,
visibility and AudioContext state changes, and reconnects SSE mid-turn; only an explicit mute stops the voice. The
stage posts its AudioContext health to `/api/voice/health`, so a future silent turn also appears in **/monitor** as an
audio warning (and a TTS turn that returns no audio is logged there too).

**Expression and angle lock.** In **Configuración → Expresiones**, clicking a preset pins it: the badge changes to
«Fija: …», every following turn speaks with that expression (the model's mood cannot replace it), and **Auto** returns
control to the agent. The **Ángulo del avatar** buttons fix the body to **3/4**, **Frente** or **Auto**; the 3/4 angle is
the default and stays put even when a cue points at the demo screen, so the avatar never flips to the opposite side.

## Operator pages

The pages reuse the Facturador PRO 4 admin design (Bootstrap 4 + `dashboard-system` theme vendored under
`web/vendor/sunat/`): navy sidebar, IBM Plex, card panels and the same form language.

| Page | URL | Use |
|---|---|---|
| Escritorio | http://127.0.0.1:7878/ | Status and open/focus buttons for the two desktop apps; last intervention and scene notes |
| Configuration | http://127.0.0.1:7878/config | Expressions, chat simulator, agent telemetry and live settings (provider, model, reasoning, voice, pacing) |
| Monitoreo | http://127.0.0.1:7878/monitor | Conversation/action journal, filters, errors and JSONL export |
| Avatar stage | http://127.0.0.1:7878/stage | Standalone Three.js stage (OBS browser source, VTuber mode, fallback) |

**What the brain can show.** `knowledge/portal_routes.json` is the verified map of the portal: 126 screens crawled
from its own menu plus the Configuración and Reportes hubs, with their tabs, and the product names the POS really
offers. Refresh it with `npm --prefix demo-agent-ts run crawl` (or `node demo-agent-ts/crawl_routes.ts --products-only`).
The orchestrator loads it at startup: the brain gets it in its system prompt and the current screen with its sibling
pages in every perception, `/api/route` and the Chrome driver accept exactly those routes. In the decision frame the
model writes `pg=/route` to open a screen and `act=` for one live action per turn, which the driver runs in the Chrome
window right after the navigation (`demo-agent-ts/actions.ts`): `buscar:texto`, `ruc:20…` (opens Clientes → Nuevo, types the RUC
and presses SUNAT), `tab:Texto`, `clic:Texto`, `selector:Etiqueta` (opens a select/dropdown and reports its options),
`opcion:Texto` (chooses a safe option of the open dropdown; Producción is refused), `venta:producto[,producto2…]` (POS:
search and add up to five products, open the charge screen), `pagar` (emits the demo receipt against SUNAT beta),
`correo:direccion` (types it in the receipt's e-mail field and presses its «Enviar»), `cerrar` (closes the open dialog;
on a receipt it presses «Nueva venta»), `bajar`/`subir`. A turn without `pg=` keeps the screen that is open.

Four guided flows keep the show coherent without scripting the model: a **system tour** (`act=recorrido`) walks the
main screens one turn at a time — configuration hub, company data, numbering, PDF templates, scheduled tasks, sales,
inventory, clients, purchases, users/permissions and locals — before closing; an **access demo** (`act=sesion`, then
`act=entrar`) logs the demo tenant out, leaves the portal login on screen and signs back in one turn later; a read-only
**company walkthrough** (`act=empresa`) explains Datos generales, Imágenes, SUNAT y certificado (opening the SOAP Tipo
and SOAP Envío selectors, showing the OSE URL field and the certificate modal) and Credenciales API, without choosing
Producción or saving; and a **users and permissions walkthrough** (`act=usuarios`) creates a demo «Vendedor Demo» with
minimum permissions (Dashboard, Nuevo comprobante, L. Comprobantes, POS, Clientes), saves it, signs in as that seller
to show the reduced menu and returns to the administrator. In this plan users are unlimited. Comments that arrive
during a walkthrough are answered in context; a new topic gets a warm «espérate, mi amor, ahorita lo vemos» and is
picked up grouped after the current step. When the chat is quiet and no flow is running, the Chrome window returns to
`/dashboard`.

**A sale is shown end to end.** `crates/cognitive-core/src/demo_flow.rs` tracks the sale on screen: charge →
explain the «Venta exitosa» dialog and invite the chat to write an e-mail → send it → «Nueva venta». The perception
names the next step every turn, steps follow each other after a short pause (the receipt waits 20 s for an e-mail) and
a step whose action the model forgot is performed anyway. A receipt is e-mailed only to an address a viewer wrote in a
chat comment, once per address per live; WhatsApp is never pressed live because it opens the external app. DNI lookups (a private person's name on a public stream) and destructive buttons (eliminar, anular,
inhabilitar, cerrar sesión, producción) are refused by the brain and again by the executor.

Settings changed in `/config` are validated and persisted to `.valentina/config.json` (git-ignored) and apply
without restarting the orchestrator; secrets stay in `.env`.

## Monitor the conversation

Every public comment —accepted or rejected—, every turn (what Valentina said, the intent, the actions sent to the
portal, latency and tokens), every action result, silence, fallback and error is appended by the orchestrator to
`.valentina/conversations.jsonl`. The demo mirror tails that file into a local **SQLite** database
(`.valentina/conversations.db`, Node's built-in driver) and serves read-only summaries at
`GET /journal/stats`, `GET /journal/events` and `GET /journal/export`; the orchestrator also exposes
`/api/conversations` and `/api/conversations/export` as a fallback when the mirror is stopped.

Open **[/monitor](http://127.0.0.1:7878/monitor)** to see the live transcript with filters (Todo,
Conversación, Acciones, Errores), search, counters (comments, turns, failed actions, errors, average latency, tokens)
and a one-click JSONL export. Errors collected include rejected comments, failed portal actions, provider/model turn
failures, headerless protocol warnings, silences and contingency fallbacks. Everything stays on this machine; the
journal is git-ignored and never uploaded. Paths can be changed with `VALENTINA_CONVERSATIONS_PATH` and
`VALENTINA_CONVERSATIONS_DB`.

## Evaluate the brain

The autonomous behaviour is validated in three layers:

```bash
cargo test --workspace                    # unit + integration scenarios (scheduler, memory, decision protocol, quality)
node --test web/test/*.test.mjs           # dashboard panel formatting and avatar motion tests
cargo run -p orchestrator --bin transcript_eval -- --turns 18 --scenario tests/eval/scenario_showcase.json
                                          # full conversation against the configured provider (no server, no TTS)
```

`node scripts/eval_report.mjs .valentina/eval_*.json` summarises the transcripts (latency, repetition, commercial
density, quality issues). `node scripts/e2e_smoke.mjs` starts the orchestrator with the real provider and Deepgram,
sends comments, and measures comment→decision, decision→audio, queuing behind an answer, graceful interruption and the
moderation guards.

## Check or regenerate avatar motion

- In the studio, use **Retrato** for the face and **Amplio** for the hands. For an isolated recorded fixture, serve only `web/` with `python3 -m http.server 8765 --bind 127.0.0.1 --directory web` and open [the motion test](http://127.0.0.1:8765/lipsync-test.html).
- Run `node --test web/test/*.test.mjs` from the repository root. The tests do not use external providers.
- To regenerate the published provisional lips and wrists, use Python 3 with NumPy and Pillow. Start from the original export:

  ```sh
  work="$(mktemp -d)"
  python3 avatar-pipeline/polish_placeholder_jaw.py \
    avatar-pipeline/export/valentina_rigged.glb "$work/jaw.glb" &&
  python3 avatar-pipeline/polish_placeholder_lips.py "$work/jaw.glb" "$work/lips.glb" &&
  python3 avatar-pipeline/polish_placeholder_hands.py "$work/lips.glb" "$work/hands.glb" &&
  python3 avatar-pipeline/fix_arm_skinning.py "$work/hands.glb" "$work/arms.glb" &&
  python3 avatar-pipeline/build_teeth.py "$work/arms.glb" "$work/teeth.glb" &&
  python3 avatar-pipeline/repaint_eyes.py "$work/teeth.glb" "$work/eyes.glb" &&
  python3 avatar-pipeline/refine_hands.py "$work/eyes.glb" "$work/refined.glb" &&
  B=/Applications/Blender.app/Contents/MacOS/Blender &&
  $B -b --factory-startup --python avatar-pipeline/export_mesh_npz.py -- tetona3d.fbx "$work/tetona" &&
  python3 avatar-pipeline/swap_torso.py select "$work/refined.glb" "$work/tetona.npz" "$work/tetona_albedo.png" "$work/keep.npy" &&
  $B -b --factory-startup --python avatar-pipeline/decimate_selection.py -- tetona3d.fbx "$work/keep.npy" 90000 "$work/torso" &&
  python3 avatar-pipeline/swap_torso.py build "$work/refined.glb" "$work/torso" "$work/torso.glb" &&
  python3 avatar-pipeline/blend_neck_seam.py "$work/torso.glb" web/assets/valentina_rigged.glb
  ```

  `swap_torso.py` transplants the torso of `tetona3d.fbx` (a newer generation of the same character: same pose and
  scale, deeper neckline and fuller bust) onto the rigged avatar as a second Body primitive with its own textures. Its
  skin weights come from the current Body by closest point, its skin tone is matched to the current skin, it runs
  1.5 mm under the kept sleeves and tucks under the kept nape, so the arms, hands, head, mouth and eyes keep all their
  work. Without the new model, skip those four commands and run `blend_neck_seam.py` on `refined.glb`.

  `blend_neck_seam.py` hides the Face/Body junction on the neck: it fits one smooth neck surface to both walls, lays them onto it so they cross on a single straight line (Face 0.8 mm outside above it, Body outside below it), drops the Face's stretched-UV skirt, tucks the Body's lid inside the Face, gives both sides the same neck/head skin blend, fades the jaw morph deltas to zero at the junction and tints the brighter side's vertex colour to match. `refine_hands.py` subdivides and smooths the hands (crack-free at UV seams), makes the fingers slightly fuller and bakes nails, fingertip blush and crease shading into `COLOR_0`. `repaint_eyes.py` moves the eye/brow triangles into their own face primitive with a clean planar texture (painted iris, pupil, catchlights, lashes, hair-stroke brows), smooths the modelled lash spikes and keeps all ARKit morphs. `build_teeth.py` replaces the placeholder teeth with two 14-tooth arches and scalloped gums; the lower arch follows the jaw morphs. `fix_arm_skinning.py` moves the elbow to waist height above the sleeve cuff, adds `*ArmTwist`/`*ForeArmTwist` bones and rebuilds the arm weights with narrow elbow/wrist blends. The stage renders skinned meshes with dual-quaternion skinning (`web/js/dq-skinning.js`), and `web/js/body-language.js` solves each arm with a hinge elbow, clamped humeral rotation, forearm pronation from a palm target and a following clavicle.

The repair supports only the original provisional export. It preserves the Blender sources, UVs, and decoded atlas pixels outside the lip patch. For a future professional rig, use the existing `?model=/assets/<file>.glb` override; the provisional avatar has wrist bones but not individual finger bones.
