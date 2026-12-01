# Valentina Studio

Valentina runs the default studio and OBS output from the Rust orchestrator. The brain is autonomous: every turn the
language model emits one validated decision frame (intent, topic, expression, demo module, scene, offer) and the
orchestrator only executes it. Perception, hybrid memory, adaptive pacing, commercial cooldown and telemetry live in
`crates/cognitive-core` and `crates/orchestrator/src/agent.rs`; see [VALENTINA.md](VALENTINA.md) for the full
architecture, configuration and measured results. The optional **VTuber 3D** page uses Open-LLM-VTuber as a conversation and audio source while rendering Valentina in the existing Three.js stage. It does not install a second renderer or import Live2D assets.

## Try the optional 3D mode

1. Set up [Open-LLM-VTuber v1.2.1](https://github.com/Open-LLM-VTuber/Open-LLM-VTuber/releases/tag/v1.2.1) separately using its [quick start](https://docs.llmvtuber.com/en/docs/quick-start/). Keep its backend on `127.0.0.1:12393`. Providers and credentials stay in that project's configuration.
2. With the Valentina orchestrator running on port `7878`, open [VTuber 3D](http://127.0.0.1:7878/stage?source=vtuber&frame=wide) and select **Conectar**.
3. Send a message or select **Grabar voz** and grant microphone permission. Select **Enviar grabación** to send it to the upstream ASR; capture ends automatically after 20 seconds. The microphone is never opened on connect.
4. Playback proceeds one sentence at a time, with subtitles and gesture changes. **Interrumpir** stops both playback and queued sentences. Canceling before a reply starts also closes the session; select **Conectar** again to continue.

The 3D page opens its **own** WebSocket session; it does not mirror the Live2D browser tab or the Rust/OBS conversation. The mode works only from a loopback-served page. It accepts text, WAV audio and supported expression IDs; it does not load upstream avatars, images or URLs. Open-LLM-VTuber provides audio levels rather than phonemes, so its lip-sync is amplitude-based. Its TTS is not automatically Deepgram; the native Valentina mode still uses its own voice and Spanish ARKit analyzer. The integration tests use recorded and synthetic fixtures, not a live provider or a physical microphone.

For a disconnected status, confirm the upstream web service responds on port `12393`. Do not run this mode with an untrusted server bound to that port or expose the scope to a remote browser. On the 16 GB host, avoid testing a heavy local LLM at the same time as Blender and OBS.

## Operator pages

Both pages reuse the Facturador PRO 4 admin design (Bootstrap 4 + `dashboard-system` theme vendored under
`web/vendor/sunat/`): navy sidebar, IBM Plex, card panels and the same form language.

| Page | URL | Use |
|---|---|---|
| Live studio | http://127.0.0.1:7878/ | Only the face and the demo browser (the on-air view) |
| Configuration | http://127.0.0.1:7878/config | Expressions, chat simulator, agent telemetry and live settings (provider, model, reasoning, voice, pacing) |
| OBS stage | http://127.0.0.1:7878/stage | Browser source for OBS |

The demo portal refuses to be embedded cross-origin (`X-Frame-Options: SAMEORIGIN`): the live page detects it via
`/api/demo` and shows the **live portal mirror** instead. The orchestrator starts the mirror itself (logs in
`.valentina/mirror.log`) when `demo-agent-ts/node_modules` exists and nothing listens on the mirror port; set
`DEMO_MIRROR_AUTOSTART=0` to opt out. To run it by hand (or after the first install):

```sh
npm --prefix demo-agent-ts install
npm --prefix demo-agent-ts run mirror
```

The mirror (`demo-agent-ts/mirror.ts`, Playwright `playwright-core` 1.64.0 with its cached Chromium) keeps one headless
page on `DEMO_APP_BASE_URL`, follows the orchestrator's route events and streams the page as MJPEG on
`http://127.0.0.1:7879/mirror.mjpeg` (`/status` reports its state). It only opens the verified tenant routes from
`demo_tools.ts`, sends back any navigation that leaves the portal and closes popups. It logs in with
`DEMO_ACCOUNT_USER`/`DEMO_ACCOUNT_PASS` when set; otherwise run `npm --prefix demo-agent-ts run mirror:login` once and
log in by hand in the window (the profile in `.valentina/demo-browser` keeps the session). If the mirror is down the
panel says how to start it and reconnects on its own.

**What the brain can show.** `knowledge/portal_routes.json` is the verified map of the portal: 126 screens crawled
from its own menu plus the Configuración and Reportes hubs, with their tabs, and the product names the POS really
offers. Refresh it with `npm --prefix demo-agent-ts run crawl` (or `node demo-agent-ts/crawl_routes.ts --products-only`).
The orchestrator loads it at startup: the brain gets it in its system prompt and the current screen with its sibling
pages in every perception, `/api/route` and the mirror accept exactly those routes. In the decision frame the model
writes `pg=/route` to open a screen and `act=` for one live action per turn, which the mirror runs on the page right
after the navigation (`demo-agent-ts/actions.ts`): `buscar:texto`, `ruc:20…` (opens Clientes → Nuevo, types the RUC
and presses SUNAT), `tab:Texto`, `clic:Texto`, `venta:producto[,producto2…]` (POS: search and add up to five products,
open the charge screen), `pagar` (emits the demo receipt against SUNAT beta), `correo:direccion` (types it in the
receipt's e-mail field and presses its «Enviar»), `cerrar` (closes the open dialog; on a receipt it presses «Nueva
venta»), `bajar`/`subir`. A turn without `pg=` keeps the screen that is open.

**A sale is shown end to end.** `crates/cognitive-core/src/demo_flow.rs` tracks the sale on screen: charge →
explain the «Venta exitosa» dialog and invite the chat to write an e-mail → send it → «Nueva venta». The perception
names the next step every turn, steps follow each other after a short pause (the receipt waits 20 s for an e-mail) and
a step whose action the model forgot is performed anyway. A receipt is e-mailed only to an address a viewer wrote in a
chat comment, once per address per live; WhatsApp is never pressed live because it opens the external app. DNI lookups (a private person's name on a public stream) and destructive buttons (eliminar, anular,
inhabilitar, cerrar sesión, producción) are refused by the brain and again by the executor.

Settings changed in `/config` are validated and persisted to `.valentina/config.json` (git-ignored) and apply
without restarting the orchestrator; secrets stay in `.env`.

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
