import * as THREE from 'three';
import { GLTFLoader } from '/vendor/three/jsm/loaders/GLTFLoader.js';
import { RoomEnvironment } from '/vendor/three/jsm/environments/RoomEnvironment.js';
import { OrbitControls } from '/vendor/three/jsm/controls/OrbitControls.js';
import { loadHairSpring } from '/js/hair-spring.js';
import { BodyLanguage, GAZE_TARGETS } from '/js/body-language.js';
import { enableDualQuaternionSkinning } from '/js/dq-skinning.js';
import { blendSpeech, mouthChannel, sampleSpeech } from '/js/speech-motion.js';
import { decodePcm16 } from '/js/voice-stream.js';

// Any GLB that follows the rig contract works here: ARKit-named morph targets (on every mesh that moves),
// Mixamo-named bones (mixamorigHead, ...) and optional Hair_* spring chains described by /assets/hair_chains.json.
// Override with ?model=/assets/<file>.glb (same-origin /assets/ paths only).
const DEFAULT_MODEL_URL = '/assets/valentina_rigged.glb?v=browfix-1';
const HAIR_CHAINS_URL = '/assets/hair_chains.json';
const BONES = { head: 'mixamorigHead', neck: 'mixamorigNeck', chest: 'mixamorigSpine2', spine: 'mixamorigSpine1' };
// Per-model articulation gains for the provisional lip and cavity geometry.
const MODEL_TUNING = {
  'valentina_rigged.glb': {
    gain: {
      jawOpen: 0.53, mouthFunnel: 0.64, mouthLowerDownLeft: 0.21, mouthLowerDownRight: 0.21,
      mouthUpperUpLeft: 0.25, mouthUpperUpRight: 0.25, mouthStretchLeft: 0.60, mouthStretchRight: 0.60,
    },
  },
};

const LID_ADJUSTMENTS = ['eyeWide', 'eyeSquint', 'eyeLookUp', 'eyeLookDown', 'eyeLookIn', 'eyeLookOut'];

export function applyRigMorphWeights(mesh, weights) {
  const dictionary = mesh.morphTargetDictionary;
  const influences = mesh.morphTargetInfluences;
  for (const name in dictionary) influences[dictionary[name]] = weights[name] || 0;

  // Apply after smoothing: a closed lid must win instantly over surprise and gaze.
  const side = mesh.userData.blinkControlsAperture;
  if (!side) return;
  const openness = 1 - (weights[`eyeBlink${side}`] || 0);
  for (const channel of LID_ADJUSTMENTS) {
    const index = dictionary[channel + side];
    if (index !== undefined) influences[index] *= openness;
  }
}

const EXPRESSION_PRESETS = {
  alegre: {
    morphs: {
      mouthSmileLeft: 0.80,
      mouthSmileRight: 0.80,
      cheekSquintLeft: 0.45,
      cheekSquintRight: 0.45,
      browOuterUpLeft: 0.35,
      browOuterUpRight: 0.35,
      eyeWideLeft: 0.14,
      eyeWideRight: 0.14,
    },
    headTarget: { x: -0.04, y: 0.04, z: 0.03 },
    browDelta: { y: 0.004, tilt: 0.08 },
    gazeOffset: { x: 0.0, y: 0.0 },
    arms: 'welcome_wave',
  },
  pensativa: {
    morphs: {
      browDownLeft: 0.52,
      browDownRight: 0.52,
      eyeSquintLeft: 0.28,
      eyeSquintRight: 0.28,
      mouthPressLeft: 0.35,
      mouthPressRight: 0.35,
    },
    headTarget: { x: 0.04, y: -0.11, z: 0.12 },
    browDelta: { y: -0.003, tilt: -0.11 },
    gazeOffset: { x: 0.14, y: 0.12 },
    arms: 'adjust_glasses',
  },
  sorprendida: {
    morphs: {
      eyeWideLeft: 0.85,
      eyeWideRight: 0.85,
      browInnerUp: 0.78,
      browOuterUpLeft: 0.74,
      browOuterUpRight: 0.74,
      jawOpen: 0.36,
      mouthFunnel: 0.34,
    },
    headTarget: { x: -0.07, y: 0.0, z: -0.04 },
    browDelta: { y: 0.007, tilt: 0.06 },
    gazeOffset: { x: 0.0, y: 0.03 },
    arms: 'open_surprise',
  },
  confiada: {
    morphs: {
      mouthSmileLeft: 0.38,
      mouthSmileRight: 0.38,
      mouthDimpleLeft: 0.22,
      mouthDimpleRight: 0.22,
      cheekSquintLeft: 0.15,
      cheekSquintRight: 0.15,
    },
    headTarget: { x: -0.02, y: 0.02, z: -0.03 },
    browDelta: { y: 0.001, tilt: 0.02 },
    gazeOffset: { x: 0.0, y: 0.0 },
    arms: 'confident_poise',
  },
  preocupada: {
    morphs: {
      browInnerUp: 0.76,
      mouthFrownLeft: 0.48,
      mouthFrownRight: 0.48,
      eyeSquintLeft: 0.20,
      eyeSquintRight: 0.20,
    },
    headTarget: { x: 0.07, y: 0.09, z: -0.10 },
    browDelta: { y: 0.003, tilt: 0.16 },
    gazeOffset: { x: -0.05, y: -0.04 },
    arms: 'hand_to_temple',
  },
  carismatica: {
    morphs: {
      mouthSmileLeft: 0.64,
      mouthSmileRight: 0.64,
      cheekSquintLeft: 0.32,
      cheekSquintRight: 0.32,
      browOuterUpLeft: 0.24,
      browOuterUpRight: 0.24,
      eyeWideLeft: 0.10,
      eyeWideRight: 0.10,
    },
    headTarget: { x: -0.03, y: -0.04, z: 0.06 },
    browDelta: { y: 0.003, tilt: 0.05 },
    gazeOffset: { x: 0.0, y: 0.0 },
    arms: 'open_hand_explain',
  },
};

// Framing relative to the eye-level anchor (found from the head bone after load): target height offset + camera distance.
const CAMERA_FRAMING = {
  medium: { dy: -0.14, dist: 1.18 },
  closeup: { dy: 0.0, dist: 0.58 },
  wide: { dy: -0.25, dist: 1.70, width: 0.84 },
  pip: { dy: -0.06, dist: 0.84 },
};

/**
 * Audio buffered before a streamed turn starts playing. A Flux request can lag up to ~0.3 s behind real time early on
 * (measured 2026-12-02); this absorbs that jitter. Keep `CLIENT_PREROLL` in the orchestrator in sync.
 */
const STREAM_PREROLL_S = 0.6;
/** On an underrun, rebuffer once by this much instead of stalling again a few milliseconds later. */
const STREAM_REBUFFER_S = 0.5;
const STREAM_MAX_REBUFFER_S = 2.0;

function resolveModelUrl(options) {
  if (options.modelUrl) return options.modelUrl;
  const requested = new URLSearchParams(window.location.search).get('model');
  return requested && /^\/assets\/[\w./-]+\.glb$/.test(requested) && !requested.includes('..') ? requested : DEFAULT_MODEL_URL;
}

function mapEmotionToPresetKey(emotion, activeExpression) {
  if (activeExpression && EXPRESSION_PRESETS[activeExpression]) {
    return activeExpression;
  }
  switch (emotion) {
    case 'enthusiastic': return 'alegre';
    case 'thoughtful': return 'pensativa';
    case 'surprised': return 'sorprendida';
    case 'attentive': return 'confiada';
    case 'understanding': return 'preocupada';
    case 'friendly':
    default: return 'carismatica';
  }
}

export class ValentinaAvatarStage {
  constructor(canvas, options = {}) {
    this.canvas = canvas;
    this.transparent = Boolean(options.transparent);
    this.enableOrbit = options.enableOrbit !== false;
    this.onTelemetry = options.onTelemetry || null;
    this.onReady = options.onReady || null;
    this.motionPreference = window.matchMedia('(prefers-reduced-motion: reduce)');

    this.scene = new THREE.Scene();
    if (!this.transparent) {
      this.scene.background = new THREE.Color(0x111520);
    }

    const w = canvas.clientWidth || 380;
    const h = canvas.clientHeight || 675;
    this.camera = new THREE.PerspectiveCamera(32, w / h, 0.05, 25);
    this.anchor = new THREE.Vector3(0, 1.46, 0); // eye level; replaced by the head bone's position once loaded
    this.framing = 'medium';
    this.camera.position.set(0, this.anchor.y + CAMERA_FRAMING.medium.dy + 0.01, CAMERA_FRAMING.medium.dist);

    this.renderer = new THREE.WebGLRenderer({
      canvas,
      antialias: true,
      alpha: this.transparent,
      powerPreference: 'high-performance',
    });
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    this.renderer.setSize(w, h, false);
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    this.renderer.toneMappingExposure = 1.05;
    this.renderer.outputColorSpace = THREE.SRGBColorSpace;

    const pmrem = new THREE.PMREMGenerator(this.renderer);
    this.scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
    pmrem.dispose();

    this.setupLighting();

    if (this.enableOrbit) {
      this.controls = new OrbitControls(this.camera, canvas);
      this.controls.enableDamping = true;
      this.controls.dampingFactor = 0.08;
      this.controls.enablePan = false;
      this.controls.minDistance = 0.42;
      this.controls.maxDistance = 1.85;
      this.controls.minPolarAngle = Math.PI * 0.28;
      this.controls.maxPolarAngle = Math.PI * 0.65;
      this.controls.target.set(0, this.anchor.y + CAMERA_FRAMING.medium.dy, 0);
      this.controls.update();
    }

    // Rig node references populated on GLB load
    this.headMesh = null;
    this.headGroup = null;
    this.torsoGroup = null;
    this.ponytail = null;
    this.eyeL = null;
    this.eyeR = null;
    this.browL = null;
    this.browR = null;
    this.armL = null;
    this.armR = null;
    this.baseNodeTransforms = new Map();
    // Skinned (rig-contract) models
    this.morphMeshes = [];
    this.morphNames = [];
    this.bones = {};
    this.hair = null;
    this.gazeNoise = { x: 0, y: 0, next: 0 };

    // Animation state
    this.currentPresetKey = 'carismatica';
    this.orientationMode = 'three_quarter'; // fixed 3/4 by default; the config page can switch to front/auto
    this.currentGaze = 'camera';
    this.currentGesture = null;
    this.expressionIntensity = 0.85;
    this.currentWeights = {};
    this.visemeFrames = [];
    this.playbackStartMs = 0;
    this.isSpeaking = false;
    this.currentAudio = null;
    this.stream = null;          // streamed turn: { id, ctx, startAt, nextAt, sources, done }
    this.lastStreamId = null;
    this.audioCtx = null;
    this.muted = false;          // operator mute: no audio is scheduled, but the stage keeps rendering
    this.keepAlive = null;       // inaudible source that keeps WebKit's AudioContext alive across app focus changes
    this.audioWatchdog = null;
    this.onAudioState = null;    // companion reports state changes to the macOS app
    // Browsers only start audio after a user gesture; create the context on the first one.
    const unlockAudio = () => this.audioContext();
    window.addEventListener('pointerdown', unlockAudio, { passive: true });
    window.addEventListener('keydown', unlockAudio);

    // Procedural blink & spring physics state
    this.nextBlinkAt = performance.now() + 2500;
    this.blinkPhase = 0;
    this.ponytailVel = { x: 0, z: 0 };
    this.ponytailAngle = { x: 0, z: 0 };
    this.prevHeadRot = { x: 0, y: 0, z: 0 };
    this.lastFrameMs = performance.now();
    this.lastTelemetryMs = 0;

    this.resizeObserver = new ResizeObserver(() => this.handleResize());
    this.resizeObserver.observe(canvas.parentElement || canvas);

    const modelUrl = resolveModelUrl(options);
    this.tuning = MODEL_TUNING[modelUrl.split('?')[0].split('/').pop()] || {};
    this.bodyLanguage = null;
    this.loadModel(modelUrl);
    this.animate = this.animate.bind(this);
    requestAnimationFrame(this.animate);
  }

  setupLighting() {
    const key = new THREE.DirectionalLight(0xfff4ea, 2.1);
    key.position.set(-1.1, 2.2, 1.8);
    this.scene.add(key);

    const fill = new THREE.DirectionalLight(0xd9e6ff, 1.05);
    fill.position.set(1.3, 1.5, 1.4);
    this.scene.add(fill);

    const rim = new THREE.DirectionalLight(0xffb478, 1.35);
    rim.position.set(0.3, 2.1, -1.3);
    this.scene.add(rim);

    const hemi = new THREE.HemisphereLight(0xf3f6ff, 0x1a1e2a, 0.55);
    this.scene.add(hemi);
  }

  loadModel(url) {
    const loader = new GLTFLoader();
    loader.load(
      url,
      (gltf) => {
        const root = gltf.scene;
        this.scene.add(root);

        root.traverse((obj) => {
          if (obj.name === 'Valentina_Head' && obj.isMesh && obj.morphTargetDictionary) {
            this.headMesh = obj;
          }
          if (obj.name === 'Valentina_Head_Group') this.headGroup = obj;
          if (obj.name === 'Valentina_Torso_Group') this.torsoGroup = obj;
          if (obj.name === 'Valentina_Ponytail') this.ponytail = obj;
          if (obj.name === 'Valentina_Eye_L') this.eyeL = obj;
          if (obj.name === 'Valentina_Eye_R') this.eyeR = obj;
          if (obj.name === 'Valentina_Brow_L') this.browL = obj;
          if (obj.name === 'Valentina_Brow_R') this.browR = obj;
          if (obj.name === 'Valentina_Arm_L') this.armL = obj;
          if (obj.name === 'Valentina_Arm_R') this.armR = obj;

          if (obj.name && obj.name.startsWith('Valentina_')) {
            this.baseNodeTransforms.set(obj.name, {
              pos: obj.position.clone(),
              rot: obj.rotation.clone(),
            });
          }
          if (obj.isMesh && obj.morphTargetDictionary) {
            this.morphMeshes.push(obj);
            obj.frustumCulled = false; // skinned bounds do not follow the pose
          }
        });

        // Volume-preserving skinning: elbows and twisting forearms keep their shape instead of pinching.
        enableDualQuaternionSkinning(root);

        // Every ARKit name present on any mesh; the mesh with the most targets is the face.
        this.morphNames = [...new Set(this.morphMeshes.flatMap((m) => Object.keys(m.morphTargetDictionary)))];
        if (!this.headMesh && this.morphMeshes.length) {
          this.headMesh = this.morphMeshes.reduce((a, b) =>
            Object.keys(b.morphTargetDictionary).length > Object.keys(a.morphTargetDictionary).length ? b : a);
        }

        for (const [key, name] of Object.entries(BONES)) {
          const bone = root.getObjectByName(name);
          if (bone) this.bones[key] = bone;
        }
        if (this.bones.head) {
          root.updateMatrixWorld(true);
          const head = new THREE.Vector3().setFromMatrixPosition(this.bones.head.matrixWorld);
          this.anchor.set(head.x, head.y + 0.125, head.z); // eyes sit ~12 cm above the skull pivot
          this.setFraming(this.framing);
          this.bodyLanguage = new BodyLanguage(root);
          if (this.currentGesture !== null) this.bodyLanguage.setGesture(this.currentGesture);
        }
        if (root.getObjectByName('Hair_Pony_0') || root.getObjectByName('Hair_SideL_0')) {
          loadHairSpring(root, HAIR_CHAINS_URL)
            .then((hair) => { this.hair = hair; })
            .catch((err) => console.warn('Hair springs disabled:', err));
        }

        if (this.onReady) {
          this.onReady({
            morphCount: this.morphNames.length,
            skinned: Boolean(this.bones.head),
          });
        }
      },
      undefined,
      (err) => {
        console.error('Failed loading Valentina 3D GLB:', err);
      }
    );
  }

  handleResize() {
    const parent = this.canvas.parentElement;
    if (!parent) return;
    const w = parent.clientWidth;
    const h = parent.clientHeight;
    if (w < 10 || h < 10) return;
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.renderer.setSize(w, h, false);
    if (this.framing === 'wide') this.setFraming('wide');
  }

  setFraming(mode) {
    this.framing = CAMERA_FRAMING[mode] ? mode : 'medium';
    const cfg = CAMERA_FRAMING[this.framing];
    const target = new THREE.Vector3(this.anchor.x, this.anchor.y + cfg.dy, this.anchor.z);
    const fit = cfg.width ? cfg.width / (2 * Math.tan(THREE.MathUtils.degToRad(this.camera.fov / 2)) * this.camera.aspect) : 0;
    const distance = Math.min(4.5, Math.max(cfg.dist, fit));
    this.camera.position.set(target.x, target.y + 0.01, this.anchor.z + distance);
    if (this.controls) {
      this.controls.maxDistance = Math.max(1.85, distance + 0.01);
      this.controls.target.copy(target);
      this.controls.update();
    } else {
      this.camera.lookAt(target);
    }
  }

  setExpression(presetKey, intensity = 0.85) {
    if (EXPRESSION_PRESETS[presetKey]) {
      this.currentPresetKey = presetKey;
    }
    this.expressionIntensity = Math.max(0.1, Math.min(1.0, intensity));
    if (presetKey === 'sorprendida') {
      // Impulse on ponytail spring when surprised!
      this.ponytailVel.x += 1.4;
    }
  }

  /** Fix the body/head orientation so the avatar keeps the same angle instead of turning side to side. */
  setOrientation(mode) {
    this.orientationMode = ['three_quarter', 'front', 'auto'].includes(mode) ? mode : 'auto';
    this.bodyLanguage?.setOrientation(this.orientationMode);
  }

  /** Stop the active turn, including any pending playback from a previous cue. */
  stopTurn(outcome = 'interrupted') {
    const audio = this.currentAudio;
    this.currentAudio = null;
    audio?.pause();
    const stream = this.stream;
    this.stream = null;
    stream?.sources.forEach((src) => { try { src.stop(); } catch (_) {} });
    this.visemeFrames = [];
    this.isSpeaking = false;
    this.finishTurn?.(outcome);
    this.finishTurn = null;
  }

  /** Audio-backed turns resolve to 'ended', 'interrupted', or 'failed'. */
  playTurn(packet) {
    if (!packet?.cue) return;
    const presetKey = mapEmotionToPresetKey(packet.cue.emotion, packet.active_expression);
    this.setExpression(presetKey, packet.cue.emotion_intensity ?? 0.8);
    this.currentGesture = packet.cue.gesture || '';
    this.currentGaze = Object.hasOwn(GAZE_TARGETS, packet.cue.gaze)
      ? packet.cue.gaze : this.currentGesture === 'point_to_screen' ? 'screen' : 'camera';
    this.bodyLanguage?.setGesture(this.currentGesture);
    if (this.muted) {
      // The cue still updates the expression, gesture and subtitle, but no audio starts while the voice is muted.
      this.stopTurn('muted');
      return;
    }
    this.resumeAudio();
    if (packet.streaming) {
      // The same turn can arrive twice (POST response and SSE); only the first one starts playback.
      if (packet.turn_id === this.lastStreamId) return;
      this.stopTurn();
      this.lastStreamId = packet.turn_id;
      this.stream = {
        id: packet.turn_id, ctx: this.audioContext(), startAt: null, nextAt: 0, sources: new Set(), done: false,
        rebuffer: STREAM_REBUFFER_S,
      };
      return new Promise((resolve) => { this.finishTurn = resolve; });
    }
    const frames = Array.isArray(packet.viseme_frames) ? packet.viseme_frames : [];
    if (!packet.audio_wav_base64 && !frames.length) return; // expression and mode updates are cue-only
    this.stopTurn();
    this.visemeFrames = frames;
    this.playbackStartMs = performance.now();

    if (packet.audio_wav_base64) {
      const audio = new Audio(`data:audio/wav;base64,${packet.audio_wav_base64}`);
      this.currentAudio = audio;
      return new Promise((resolve) => {
        this.finishTurn = resolve;
        const finish = (outcome) => {
          if (this.currentAudio === audio) this.stopTurn(outcome);
        };
        audio.addEventListener('ended', () => finish('ended'), { once: true });
        audio.addEventListener('error', () => finish('failed'), { once: true });
        audio.play().catch(() => finish('failed'));
      });
    }
  }

  audioContext() {
    if (!this.audioCtx) {
      this.audioCtx = new AudioContext({ latencyHint: 'interactive' });
      this.installAudioLifecycle();
    }
    this.resumeAudio();
    return this.audioCtx;
  }

  /**
   * WebKit can suspend or interrupt an AudioContext when the app loses focus (for example while the operator is
   * clicking in the demo Chrome window). Resuming it is not enough if it happens mid-turn, so we also keep an
   * inaudible source alive and retry a few times on every state change.
   */
  resumeAudio() {
    const ctx = this.audioCtx;
    if (!ctx || ctx.state === 'running') return;
    try {
      const result = ctx.resume();
      if (result && typeof result.catch === 'function') result.catch(() => {});
    } catch (_) {}
  }

  ensureAudioKeepAlive() {
    const ctx = this.audioCtx;
    if (!ctx || this.keepAlive) return;
    try {
      // A 30 Hz tone at -100 dB is inaudible but gives WebKit an active source so it does not suspend the context
      // between turns. It is not connected to the viseme analyser, so it never affects lip-sync.
      const oscillator = ctx.createOscillator();
      const gain = ctx.createGain();
      oscillator.type = 'sine';
      oscillator.frequency.value = 30;
      gain.gain.value = 0.00001;
      oscillator.connect(gain);
      gain.connect(ctx.destination);
      oscillator.start();
      this.keepAlive = oscillator;
    } catch (_) {}
  }

  installAudioLifecycle() {
    const ctx = this.audioCtx;
    if (!ctx) return;
    const report = () => {
      try { this.onAudioState?.(ctx.state); } catch (_) {}
    };
    ctx.addEventListener('statechange', () => {
      report();
      if (ctx.state === 'running') {
        this.ensureAudioKeepAlive();
      } else if (!this.muted) {
        // Interrupted contexts often need a moment; retry now and after the operator comes back to the app.
        setTimeout(() => this.resumeAudio(), 120);
        setTimeout(() => this.resumeAudio(), 900);
        setTimeout(() => this.resumeAudio(), 2500);
      }
    });
    this.ensureAudioKeepAlive();
    report();
    if (!this.audioWatchdog) {
      this.audioWatchdog = setInterval(() => {
        if (this.muted || !this.audioCtx) return;
        if (this.audioCtx.state !== 'running') {
          this.resumeAudio();
          report();
        }
      }, 1800);
    }
  }

  setMuted(muted) {
    this.muted = Boolean(muted);
    if (this.muted) {
      this.stopTurn('muted');
    } else {
      this.audioContext();
      this.ensureAudioKeepAlive();
    }
    try { this.onAudioState?.(this.audioCtx?.state || 'suspended'); } catch (_) {}
  }

  /** Schedule one streamed `audio_chunk` gaplessly after the previous one; frames share the turn clock. */
  pushAudioChunk(chunk) {
    if (this.muted) return;
    this.resumeAudio();
    const s = this.stream;
    if (!s || chunk?.turn_id !== s.id) return;
    if (Array.isArray(chunk.frames) && chunk.frames.length) this.visemeFrames.push(...chunk.frames);
    const pcm = decodePcm16(chunk.pcm_base64);
    if (pcm.length) {
      const buffer = s.ctx.createBuffer(1, pcm.length, chunk.sample_rate);
      buffer.copyToChannel(pcm, 0);
      const now = s.ctx.currentTime;
      if (s.startAt === null) {
        // The server raises the buffer while Deepgram streams slower than real time (`preroll_ms`).
        s.startAt = now + Math.max(STREAM_PREROLL_S, (Number(chunk.preroll_ms) || 0) / 1000);
        s.nextAt = s.startAt;
      } else if (s.nextAt < now + 0.03) {
        // Underrun: push the whole turn clock back so audio and frames stay aligned.
        // Each further underrun in the same turn buffers twice as much, so a slow stream pauses once, not every second.
        const shift = now + s.rebuffer - s.nextAt;
        s.rebuffer = Math.min(STREAM_MAX_REBUFFER_S, s.rebuffer * 2);
        s.startAt += shift;
        s.nextAt += shift;
      }
      const src = s.ctx.createBufferSource();
      src.buffer = buffer;
      src.connect(s.ctx.destination);
      src.onended = () => s.sources.delete(src);
      src.start(s.nextAt);
      s.sources.add(src);
      s.nextAt += buffer.duration;
    }
    if (chunk.final) s.done = true;
  }

  animate(now) {
    requestAnimationFrame(this.animate);
    const dt = Math.min(0.05, Math.max(0.001, (now - this.lastFrameMs) / 1000));
    this.lastFrameMs = now;
    const damp = 1.0 - Math.exp(-10.0 * dt);
    const slowDamp = 1.0 - Math.exp(-5.5 * dt);
    const reducedMotion = this.motionPreference.matches;
    const fixedOrientation = this.orientationMode !== 'auto';
    const effectiveGaze = fixedOrientation ? 'camera' : this.currentGaze;
    const gaze = GAZE_TARGETS[effectiveGaze];

    // Audio-backed turns never advance silently while waiting for playback; fixture-only turns use the wall clock.
    const audio = this.currentAudio;
    const stream = this.stream;
    let speech;
    if (stream) {
      const clock = stream.startAt === null ? -1 : stream.ctx.currentTime - stream.startAt;
      speech = clock < 0 ? null : sampleSpeech(this.visemeFrames, clock * 1000);
      if (stream.done && (stream.startAt === null || stream.ctx.currentTime >= stream.nextAt)) this.stopTurn('ended');
    } else {
      speech = audio?.paused || audio?.ended || (audio && audio.readyState < 2)
        ? null
        : sampleSpeech(this.visemeFrames, audio ? audio.currentTime * 1000 : now - this.playbackStartMs);
    }
    this.isSpeaking = speech !== null;

    // 2. Variable natural blinking
    if (now > this.nextBlinkAt) {
      const blinkElapsed = now - this.nextBlinkAt;
      if (blinkElapsed < 75) {
        this.blinkPhase = blinkElapsed / 75;
      } else if (blinkElapsed < 175) {
        this.blinkPhase = 1.0 - (blinkElapsed - 75) / 100;
      } else {
        this.blinkPhase = 0.0;
        this.nextBlinkAt = now + 2400 + Math.random() * 2900;
      }
    }

    // 3. Merge active expression preset + lip-sync + natural blink into ARKit 52 morph targets
    const preset = EXPRESSION_PRESETS[this.currentPresetKey] || EXPRESSION_PRESETS.carismatica;
    const targets = {};
    for (const [k, v] of Object.entries(preset.morphs)) {
      targets[k] = v * this.expressionIntensity;
    }

    if (speech) blendSpeech(targets, speech);

    targets.eyeBlinkLeft = Math.max(targets.eyeBlinkLeft || 0, this.blinkPhase);
    targets.eyeBlinkRight = Math.max(targets.eyeBlinkRight || 0, this.blinkPhase);

    // Gaze through ARKit eyeLook* when the model has no separate eye nodes
    if (!this.eyeL && this.morphNames.length) {
      if (now > this.gazeNoise.next) { // micro-saccades every 0.4-1.6 s
        this.gazeNoise = { x: (Math.random() - 0.5) * 0.08, y: (Math.random() - 0.5) * 0.05, next: now + 400 + Math.random() * 1200 };
      }
      const facingCamera = effectiveGaze === 'camera';
      const h = (facingCamera ? preset.gazeOffset.x : gaze.eyesX) + (reducedMotion ? 0 : this.gazeNoise.x);
      const v = (facingCamera ? preset.gazeOffset.y : gaze.eyesY) + (reducedMotion ? 0 : this.gazeNoise.y);
      const k = 3.0;
      targets.eyeLookOutLeft = Math.max(0, h) * k; targets.eyeLookInRight = Math.max(0, h) * k;
      targets.eyeLookInLeft = Math.max(0, -h) * k; targets.eyeLookOutRight = Math.max(0, -h) * k;
      targets.eyeLookUpLeft = targets.eyeLookUpRight = Math.max(0, v) * k;
      targets.eyeLookDownLeft = targets.eyeLookDownRight = Math.max(0, -v) * k;
    }

    const gain = this.tuning.gain || {};
    for (const name of this.morphNames) {
      const desired = Math.min(1, (targets[name] || 0.0) * (gain[name] ?? 1));
      const curr = this.currentWeights[name] || 0.0;
      const direct = name.startsWith('eyeBlink') || (speech && mouthChannel(name));
      this.currentWeights[name] = direct ? desired : curr + (desired - curr) * damp;
    }
    for (const mesh of this.morphMeshes) applyRigMorphWeights(mesh, this.currentWeights);

    // 4. Procedural breathing & organic torso presence
    const tSec = now * 0.001;
    if (this.torsoGroup) {
      const base = this.baseNodeTransforms.get('Valentina_Torso_Group');
      if (base) {
        this.torsoGroup.position.y = base.pos.y + Math.sin(tSec * 1.9) * 0.004;
        this.torsoGroup.rotation.y = fixedOrientation ? 0 : Math.sin(tSec * 0.55) * 0.025;
      }
    }

    // 5. Head expression pose + conversational cadence (scaled cleanly for upper-body neural rig)
    if (this.headGroup && !this.bones.head) {
      const speakBob = this.isSpeaking ? Math.sin(tSec * 6.5) * 0.015 : 0.0;
      const idleSway = Math.sin(tSec * 0.9) * 0.014;
      const gx = preset.headTarget.x * 0.45 + speakBob;
      const gy = preset.headTarget.y * 0.45 + (effectiveGaze === 'screen' ? 0.09 : idleSway);
      const gz = preset.headTarget.z * 0.35 + Math.cos(tSec * 0.7) * 0.010;

      this.headGroup.rotation.x += (gx - this.headGroup.rotation.x) * slowDamp;
      this.headGroup.rotation.y += (gy - this.headGroup.rotation.y) * slowDamp;
      this.headGroup.rotation.z += (gz - this.headGroup.rotation.z) * slowDamp;

      // Damped spring physics on ponytail driven by head motion
      if (this.ponytail) {
        const basePt = this.baseNodeTransforms.get('Valentina_Ponytail');
        const dHeadX = (this.headGroup.rotation.x - this.prevHeadRot.x) / dt;
        const dHeadZ = (this.headGroup.rotation.z - this.prevHeadRot.z) / dt;
        this.prevHeadRot = {
          x: this.headGroup.rotation.x,
          y: this.headGroup.rotation.y,
          z: this.headGroup.rotation.z,
        };

        this.ponytailVel.x += (-38.0 * this.ponytailAngle.x - 6.5 * this.ponytailVel.x - dHeadX * 0.25) * dt;
        this.ponytailVel.z += (-34.0 * this.ponytailAngle.z - 6.0 * this.ponytailVel.z - dHeadZ * 0.35) * dt;
        this.ponytailAngle.x = Math.max(-0.22, Math.min(0.22, this.ponytailAngle.x + this.ponytailVel.x * dt));
        this.ponytailAngle.z = Math.max(-0.26, Math.min(0.26, this.ponytailAngle.z + this.ponytailVel.z * dt));

        if (basePt) {
          this.ponytail.rotation.x = basePt.rot.x + this.ponytailAngle.x;
          this.ponytail.rotation.z = basePt.rot.z + this.ponytailAngle.z + Math.sin(tSec * 1.7) * 0.015;
        }
      }
    }

    // 5b. Skinned rig: the same head cadence on the neck/head bones (40/60 split), breathing on the spine
    if (this.bodyLanguage) {
      this.bodyLanguage.update(dt, tSec, {
        speaking: this.isSpeaking,
        stress: speech ? Math.min(1, (speech.browInnerUp || 0) / 0.22) : 0, // the analyzer marks stressed syllables on the brows
        jaw: speech ? speech.jawOpen || 0 : 0,
        gaze: effectiveGaze,
        orientation: this.orientationMode,
        armsPreset: preset.arms,
        headTarget: preset.headTarget,
        reducedMotion,
      });
      if (this.hair) this.hair.update(dt);
    }

    // 6. Separate eyebrows & eye saccades
    if (this.browL && this.browR) {
      const baseL = this.baseNodeTransforms.get('Valentina_Brow_L');
      const baseR = this.baseNodeTransforms.get('Valentina_Brow_R');
      if (baseL && baseR) {
        const dy = preset.browDelta.y * this.expressionIntensity;
        const tilt = preset.browDelta.tilt * this.expressionIntensity;
        this.browL.position.y += (baseL.pos.y + dy - this.browL.position.y) * damp;
        this.browR.position.y += (baseR.pos.y + dy - this.browR.position.y) * damp;
        this.browL.rotation.z += (baseL.rot.z + tilt - this.browL.rotation.z) * damp;
        this.browR.rotation.z += (baseR.rot.z - tilt - this.browR.rotation.z) * damp;
      }
    }

    if (this.eyeL && this.eyeR) {
      const saccadeX = reducedMotion ? 0 : Math.sin(tSec * 1.4) * 0.018;
      const lookY = (effectiveGaze === 'camera' ? preset.gazeOffset.x : gaze.eyesX) + saccadeX;
      const lookX = -(effectiveGaze === 'camera' ? preset.gazeOffset.y : gaze.eyesY);
      this.eyeL.rotation.y += (lookY - this.eyeL.rotation.y) * damp;
      this.eyeR.rotation.y += (lookY - this.eyeR.rotation.y) * damp;
      this.eyeL.rotation.x += (lookX - this.eyeL.rotation.x) * damp;
      this.eyeR.rotation.x += (lookX - this.eyeR.rotation.x) * damp;
    }

    // 7. Expressive arm gestures matching the 6 expression presets
    this.animateArms(preset.arms, tSec, slowDamp);

    if (this.controls) {
      this.controls.update();
    }
    this.renderer.render(this.scene, this.camera);

    // Emit throttled telemetry (~30 Hz) to dashboard bars
    if (this.onTelemetry && now - this.lastTelemetryMs > 32) {
      this.lastTelemetryMs = now;
      this.onTelemetry({
        jawOpen: this.currentWeights.jawOpen || 0,
        mouthFunnel: this.currentWeights.mouthFunnel || 0,
        mouthPucker: this.currentWeights.mouthPucker || 0,
        mouthSmile: Math.max(this.currentWeights.mouthSmileLeft || 0, this.currentWeights.mouthSmileRight || 0),
        eyeBlink: Math.max(this.currentWeights.eyeBlinkLeft || 0, this.currentWeights.eyeBlinkRight || 0),
      });
    }
  }

  animateArms(poseName, tSec, damp) {
    if (!this.armL || !this.armR) return;
    const baseL = this.baseNodeTransforms.get('Valentina_Arm_L');
    const baseR = this.baseNodeTransforms.get('Valentina_Arm_R');
    if (!baseL || !baseR) return;

    let lx = 0, ly = 0, lz = 0;
    let rx = 0, ry = 0, rz = 0;
    const speakWave = this.isSpeaking ? Math.sin(tSec * 3.8) * 0.08 : 0.0;

    switch (poseName) {
      case 'welcome_wave':
        rx = -0.78 + Math.sin(tSec * 4.5) * 0.14;
        rz = -0.45;
        lx = -0.18;
        lz = 0.08;
        break;
      case 'adjust_glasses':
        // Right hand raised analytically toward glasses
        rx = -1.05;
        ry = 0.25;
        rz = 0.34;
        lx = -0.12;
        break;
      case 'open_surprise':
        lx = -0.42;
        lz = 0.24;
        rx = -0.42;
        rz = -0.24;
        break;
      case 'hand_to_temple':
        // Left hand raised sympathetically
        lx = -0.96;
        ly = -0.22;
        lz = -0.28;
        rx = -0.12;
        break;
      case 'open_hand_explain':
        lx = -0.46 + speakWave;
        lz = 0.22;
        rx = -0.46 - speakWave * 0.7;
        rz = -0.22;
        break;
      case 'confident_poise':
      default:
        lx = -0.14 + speakWave * 0.35;
        lz = 0.06;
        rx = -0.14 - speakWave * 0.35;
        rz = -0.06;
        break;
    }

    this.armL.rotation.x += (baseL.rot.x + lx - this.armL.rotation.x) * damp;
    this.armL.rotation.y += (baseL.rot.y + ly - this.armL.rotation.y) * damp;
    this.armL.rotation.z += (baseL.rot.z + lz - this.armL.rotation.z) * damp;

    this.armR.rotation.x += (baseR.rot.x + rx - this.armR.rotation.x) * damp;
    this.armR.rotation.y += (baseR.rot.y + ry - this.armR.rotation.y) * damp;
    this.armR.rotation.z += (baseR.rot.z + rz - this.armR.rotation.z) * damp;
  }
}
