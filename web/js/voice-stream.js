// Streamed voice of Valentina for pages without the 3D stage (the configuration page with the chat simulator), and
// the tab-to-tab presence signal that keeps the voice from playing twice.
//
// The floating macOS presenter plays the voice with the avatar's lip-sync (the server reports it through
// /api/desktop). A browser tab that also mounts the stage announces itself on a BroadcastChannel; any other page only
// plays the voice when neither the app nor another stage tab is playing it, so the operator hears it once.

const CHANNEL = 'valentina-voice';
const HEARTBEAT_MS = 1500;
const PRESENCE_TTL_MS = 4000;
/** Audio buffered before a streamed turn starts playing, and again after an underrun. Same value as the avatar stage. */
const STREAM_PREROLL_S = 0.6;

/** Little-endian 16-bit PCM (base64) to Web Audio floats. */
export function decodePcm16(base64) {
  if (!base64) return new Float32Array(0);
  const bin = atob(base64);
  const out = new Float32Array(bin.length >> 1);
  for (let i = 0; i < out.length; i++) {
    const v = bin.charCodeAt(2 * i) | (bin.charCodeAt(2 * i + 1) << 8);
    out[i] = (v & 0x8000 ? v - 0x10000 : v) / 32768;
  }
  return out;
}

function channel() {
  try {
    return new BroadcastChannel(CHANNEL);
  } catch (_) {
    return null; // very old browser: every page plays on its own
  }
}

/** A stage tab: announces, while `isPlaying()` is true, that this page is the one playing the voice. */
export function announceVoicePlayer(isPlaying) {
  const bus = channel();
  if (!bus) return;
  setInterval(() => {
    if (isPlaying()) bus.postMessage({ type: 'voice-player' });
  }, HEARTBEAT_MS);
}

/** Whether another stage tab with running audio announced itself recently. */
export function watchVoicePlayers() {
  const bus = channel();
  let lastSeen = 0;
  if (bus) {
    bus.onmessage = (event) => {
      if (event.data && event.data.type === 'voice-player') lastSeen = Date.now();
    };
  }
  return () => Date.now() - lastSeen < PRESENCE_TTL_MS;
}

/** Plays the streamed turns (`streaming` turn packet + `audio_chunk` events) without a stage. */
export class VoiceStream {
  constructor() {
    this.ctx = null;
    this.turn = null; // { id, nextAt, sources }
    this.lastId = null;
    this.muted = false;
    this.keepAlive = null;
    this.watchdog = null;
    // Browsers only start audio after a user gesture: the first click or key on the page (e.g. «Enviar») unlocks it.
    const unlock = () => this.context();
    window.addEventListener('pointerdown', unlock, { passive: true });
    window.addEventListener('keydown', unlock);
  }

  context() {
    if (!this.ctx) {
      this.ctx = new AudioContext({ latencyHint: 'interactive' });
      this.installAudioLifecycle();
    }
    if (this.ctx.state !== 'running') {
      try {
        this.ctx.resume().catch(() => {});
      } catch (_) {}
    }
    return this.ctx;
  }

  ensureKeepAlive() {
    if (!this.ctx || this.keepAlive) return;
    try {
      // Same trick as the avatar stage: keep WebKit from suspending the context between streamed turns.
      const oscillator = this.ctx.createOscillator();
      const gain = this.ctx.createGain();
      oscillator.type = 'sine';
      oscillator.frequency.value = 30;
      gain.gain.value = 0.00001;
      oscillator.connect(gain);
      gain.connect(this.ctx.destination);
      oscillator.start();
      this.keepAlive = oscillator;
    } catch (_) {}
  }

  installAudioLifecycle() {
    if (!this.ctx) return;
    const ctx = this.ctx;
    ctx.addEventListener('statechange', () => {
      if (ctx.state === 'running') {
        this.ensureKeepAlive();
      } else if (!this.muted) {
        setTimeout(() => this.context(), 120);
        setTimeout(() => this.context(), 900);
      }
    });
    this.ensureKeepAlive();
    if (!this.watchdog) {
      this.watchdog = setInterval(() => {
        if (!this.muted && this.ctx && this.ctx.state !== 'running') this.context();
      }, 1800);
    }
  }

  setMuted(muted) {
    this.muted = Boolean(muted);
    if (this.muted) this.stop();
    else this.context();
  }

  get running() {
    return Boolean(this.ctx && this.ctx.state === 'running');
  }

  /** A new streamed turn starts: the previous one stops (it was interrupted or superseded). */
  startTurn(id) {
    if (id === this.lastId) return;
    this.stop();
    this.lastId = id;
    this.turn = { id, nextAt: 0, sources: new Set() };
  }

  pushChunk(chunk) {
    if (this.muted) return;
    const turn = this.turn;
    if (!turn || chunk.turn_id !== turn.id) return;
    const pcm = decodePcm16(chunk.pcm_base64);
    if (!pcm.length) {
      if (chunk.final && !chunk.seq) this.stop(); // operator cancel: an empty final chunk
      return;
    }
    const ctx = this.context();
    const buffer = ctx.createBuffer(1, pcm.length, chunk.sample_rate);
    buffer.copyToChannel(pcm, 0);
    const now = ctx.currentTime;
    if (turn.nextAt < now + 0.03) {
      // First chunk: the server's adaptive buffer (`preroll_ms`); later underruns rebuffer with the same floor.
      turn.nextAt = now + Math.max(STREAM_PREROLL_S, (Number(chunk.preroll_ms) || 0) / 1000);
    }
    const source = ctx.createBufferSource();
    source.buffer = buffer;
    source.connect(ctx.destination);
    source.onended = () => turn.sources.delete(source);
    source.start(turn.nextAt);
    turn.sources.add(source);
    turn.nextAt += buffer.duration;
  }

  stop() {
    if (!this.turn) return;
    for (const source of this.turn.sources) {
      try {
        source.stop();
      } catch (_) {}
    }
    this.turn = null;
  }
}
