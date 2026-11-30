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
`/api/demo` and shows a clean fallback, while OBS captures the portal directly for the broadcast.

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
  python3 avatar-pipeline/refine_hands.py "$work/eyes.glb" web/assets/valentina_rigged.glb
  ```

  `refine_hands.py` subdivides and smooths the hands (crack-free at UV seams), makes the fingers slightly fuller and bakes nails, fingertip blush and crease shading into `COLOR_0`. `repaint_eyes.py` moves the eye/brow triangles into their own face primitive with a clean planar texture (painted iris, pupil, catchlights, lashes, hair-stroke brows), smooths the modelled lash spikes and keeps all ARKit morphs. `build_teeth.py` replaces the placeholder teeth with two 14-tooth arches and scalloped gums; the lower arch follows the jaw morphs. `fix_arm_skinning.py` moves the elbow to waist height above the sleeve cuff, adds `*ArmTwist`/`*ForeArmTwist` bones and rebuilds the arm weights with narrow elbow/wrist blends. The stage renders skinned meshes with dual-quaternion skinning (`web/js/dq-skinning.js`), and `web/js/body-language.js` solves each arm with a hinge elbow, clamped humeral rotation, forearm pronation from a palm target and a following clavicle.

The repair supports only the original provisional export. It preserves the Blender sources, UVs, and decoded atlas pixels outside the lip patch. For a future professional rig, use the existing `?model=/assets/<file>.glb` override; the provisional avatar has wrist bones but not individual finger bones.
