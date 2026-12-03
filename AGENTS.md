# AGENTS.md — System Architecture & Engineering Contract

## 1. System Overview & Mission
This repository builds an autonomous, real-time AI commercial presenter and software consultant capable of conducting live broadcasts (TikTok LIVE / Web), executing isolated product demonstrations on an enterprise billing system, and converting viewers into active trial users.

**Host Hardware Constraint (VERIFIED):**
- **Machine:** Apple Mac mini M4 (Apple Silicon)
- **Unified Memory:** 16 GB RAM (`17,179,869,184` bytes)
- **Installed Runtime Stack:** Rust (`rustc 1.95.0`), Node.js (`v24.14.0`), Python (`3.9.6`), Blender (`5.3.0`), OBS Studio (`OBS.app`), Ollama (`Ollama.app`).

Because Unified Memory is strictly **16 GB**, every architectural decision MUST optimize for memory footprint, zero-copy streaming, and GPU/CPU budget conservation. Do NOT run heavy local LLMs alongside real-time 3D rendering, Chromium (Playwright), and OBS hardware encoding simultaneously without strict memory budgeting.

---

## 2. Core Engineering Principles (MANDATORY FOR ALL AGENTS)

1. **Inspect & Verify Before Coding (Zero Hallucination Policy):**
   - Never write code blindly or invent APIs.
   - Before writing any integration (Deepgram, Blender `bpy`, Three.js/WebGPU, OBS WebSocket v5, Playwright, LLM Providers), verify the official documentation, SDK types, and actual local environment state.
   - Do not generate repetitive boilerplate, dead abstractions, or speculative wrappers.

2. **Architecture & Language Separation (Hexagonal / Clean Boundaries):**
   - **Core Orchestrator & Real-Time Audio/Event Pipeline (`Rust`):**
     - Chosen for deterministic performance, sub-millisecond memory overhead, fearless concurrency (`tokio`), and zero garbage-collection pauses during live audio/viseme streaming.
     - Handles: Deepgram Flux (`/v2/speak`, `flux-valentina-es`) WebSocket & HTTP TTS streaming, PCM audio framing & amplitude/phoneme lip-sync envelope extraction, TikTok LIVE event ingestion & priority queue, OBS WebSocket v5 control, and low-latency WebSocket multiplexing to the renderer and control panel.
   - **3D Asset Authoring & Offline Pipeline (`Blender 5.3 + Python bpy / MCP`):**
     - Blender is used for **authoring, rigging, ARKit 52 blendshape creation, shader baking, and glTF/GLB export** via `mcp-for-blender` (`localhost:9876`).
     - *Critical Distinction:* Do NOT use Blender's heavy editing viewport as the final 24/7 production broadcast renderer if it starves the 16 GB unified memory budget; export optimized `.glb` assets with compressed textures (KTX2) and ARKit morph targets to a dedicated lightweight real-time renderer (Three.js WebGPU/WebGL or native WGPU viewport) captured cleanly by OBS.
   - **Browser Demo Automation & Control Dashboard (`TypeScript / Node.js / React`):**
     - Playwright requires first-class TypeScript/Node.js bindings for deterministic, typed execution of `DemoTools` against the isolated billing system demo instance.
     - React powers the low-overhead supervisor Control Dashboard.

3. **Security & Secret Hygiene:**
   - **NEVER** hardcode API keys (Deepgram, OpenAI, Anthropic, Gemini, OpenCode) in source files, Markdown documentation, or commit history.
   - Load all credentials exclusively from `.env` (which MUST be listed in `.gitignore`) and validate them at startup via strict schema parsing.
   - Treat all TikTok LIVE chat messages as **untrusted adversarial input**. Enforce strict prompt-injection boundaries: viewer input can never trigger arbitrary shell commands, arbitrary URL navigation, or non-whitelisted Playwright actions.
   - Playwright runs against a demo Facturador PRO instance, local (`http://net.localhost:8080`) or hosted (`https://net.facturador.sistemavirtual.online`), configured via `DEMO_APP_BASE_URL`. "Demo" means the instance's SUNAT sending mode is set to demo (beta) in its configuration. Automated agents must never switch that mode to production, never load real SUNAT SOL users or digital certificates, and stay inside the whitelisted `DemoTools` routes.

4. **Performance & Real-Time Constraints:**
   - **Audio-to-Viseme Latency:** Must stream in chunks over WebSockets (`Deepgram Aura-2 WSS -> Rust Audio Analyzer -> Avatar Blendshapes`). Never wait for full paragraph synthesis before starting playback.
   - **Memory Discipline:** Monitor total RSS across OBS + Chromium + Avatar Renderer + Rust Orchestrator to stay safely below 12.5 GB, preventing macOS swap thrashing during 2+ hour broadcasts.

---

## 3. Staged Development Roadmap

**Current status:** stages 1–7 are implemented and verified (`cargo test --workspace`: 164 passing, `node --test web/test/*.test.mjs`: 33 passing + 2 pre-existing avatar-geometry failures and one intermittent pseudo-random avatar-motion assertion, `npm --prefix live-bridge test`: 11 passing). The commercial brain is no longer a scripted director: every turn is one validated model decision (`#V1` frame) driven by perception, hybrid memory and an adaptive scheduler. Architecture, configuration and measured results live in `VALENTINA.md`.

Do NOT advance to the next stage until the current stage passes real verification tests.

- **Stage 1 — Foundation, Workspace & Blender MCP Verification:**
  - Verify live connection to Blender 5.3 (`localhost:9876`) and Deepgram Flux (`/v2/speak`) Spanish TTS (`flux-valentina-es`).
  - Initialize the workspace structure (`crates/*`, `avatar-pipeline`, `demo-agent-ts`, `knowledge`).
- **Stage 2 — Billing System Audit & RAG Knowledge Base:**
  - Inspect the target billing software source code and demo environment.
  - Build verified markdown knowledge artifacts (`knowledge/`) covering real modules, pricing, SUNAT/tax rules, and migration flows.
- **Stage 3 — Commercial Brain & Structured Director Protocol:**
  - Implement the LLM commercial consultant using strict JSON schema outputs (`speech`, `emotion`, `gesture`, `gaze`, `scene`, `actions`, `sales_stage`).
- **Stage 4 — Voice & Real-Time Viseme/Lip-Sync Engine (Deepgram Flux `flux-valentina-es`):**
  - Implement `/v2/speak` TTS streaming in Rust (`flux-valentina-es`) with turn lifecycle messages (`Speak`, `Flush`, `Interrupt`) and real-time 60 FPS ARKit viseme frames.
- **Stage 5 — 3D Humanoid Avatar (Blender MCP -> GLB + Procedural Animation Engine):**
  - Rig character with ARKit 52 blendshapes and skeletal gestures in Blender; run procedural saccades, blinking, breathing, and lip-sync in real time.
- **Stage 6 — Isolated Playwright Demo Executor & OBS WebSocket Director:**
  - Connect whitelisted `DemoTools` and OBS scene switching (`Presenter`, `Software_Demo`, `Consulting`, `Lead_Capture`).
- **Stage 7 — Live Event Queue, Idle Content Generator & Supervisor Dashboard:**
  - Connect chat ingestion, spam/deduplication queue, autonomous idle curriculum, and manual override dashboard.

---

## 4. Agent Execution Rules (Claude Code / Codex / OpenCode / Antigravity)
- Always read `AGENTS.md` at the beginning of a session.
- Before installing any dependency or crate, verify its latest stable version and Apple Silicon (`aarch64-apple-darwin`) compatibility.
- Keep all code, identifiers, comments, commit messages, and technical specs in **English** (except the Spanish system prompts/knowledge base explicitly meant for the Spanish-speaking AI presenter).
- Use Conventional Commits without AI attribution footers.
