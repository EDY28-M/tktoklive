// Optional rehearsal / standalone render source. Does not share the Rust director transport.
// The message protocol below mirrors Open-LLM-VTuber v1.2.1 client websocket (MIT, websocket_handler.py and
// conversations/conversation_utils.py); only the minimum our stage needs is implemented, and every message is
// validated before it reaches the renderer.
export const DEFAULT_BACKEND_URL = 'ws://127.0.0.1:12393/client-ws';
const MAX_MESSAGE = 8_100_000;
const MAX_AUDIO = 8_000_000;
const MAX_BUFFERED_AUDIO = 16_000_000;
const MAX_CLIPS = 32;
const MAX_TEXT = 2_000;
export const MIC_HZ = 16_000;
export const MAX_MIC_SECONDS = 20;
const MIC_CHUNK_SAMPLES = 4_096;

const EMOTIONS = new Map([
  ['neutral', ['friendly', 'open_hand_explain', 'camera']],
  ['joy', ['enthusiastic', 'open_hand_explain', 'camera']],
  ['happy', ['enthusiastic', 'open_hand_explain', 'camera']],
  ['surprise', ['surprised', 'open_hand_explain', 'camera']],
  ['surprised', ['surprised', 'open_hand_explain', 'camera']],
  ['anger', ['attentive', 'nod_affirmative', 'camera']],
  ['sadness', ['understanding', 'head_tilt_listen', 'camera']],
  ['sad', ['understanding', 'head_tilt_listen', 'camera']],
  ['fear', ['understanding', 'head_tilt_listen', 'camera']],
  ['disgust', ['thoughtful', 'head_tilt_listen', 'thoughtful_up_right']],
  ['confusion', ['thoughtful', 'head_tilt_listen', 'thoughtful_up_right']],
  ['thinking', ['thoughtful', 'head_tilt_listen', 'thoughtful_up_right']],
]);

const textOnly = (value, limit = MAX_TEXT) => typeof value === 'string' ? value.trim().slice(0, limit) : '';

function expressionMap(info) {
  const result = new Map();
  const definitions = info?.emotionMap;
  if (!definitions || typeof definitions !== 'object' || Array.isArray(definitions)) return result;
  for (const [key, id] of Object.entries(definitions).slice(0, 128)) {
    const emotion = EMOTIONS.get(key.toLowerCase());
    if (emotion && (typeof id === 'string' || Number.isFinite(id))) result.set(String(id), emotion);
  }
  return result;
}

function readAudio(value) {
  if (typeof value !== 'string' || value.length > MAX_AUDIO || value.length < 60 || value.length % 4 !== 0) return '';
  try {
    if (!/^[A-Za-z0-9+/]+={0,2}$/.test(value)) return '';
    const header = atob(value.slice(0, 16));
    return header.startsWith('RIFF') && header.slice(8) === 'WAVE' ? value : '';
  } catch {
    return '';
  }
}

/** Upstream supplies amplitude only, not phonemes. Keep articulation understated on the provisional rig. */
export function volumeFrames(volumes, sliceMs) {
  if (!Array.isArray(volumes)) return [];
  const step = Number.isFinite(sliceMs) && sliceMs >= 4 && sliceMs <= 250 ? sliceMs : 20;
  let level = 0;
  return volumes.slice(0, Math.min(16_000, Math.ceil(180_000 / step))).map((volume, index) => {
    const energy = Number.isFinite(volume) ? Math.max(0, Math.min(1, (volume - 0.07) / 0.93)) : 0;
    const smooth = Math.sqrt(energy);
    level += (smooth - level) * (smooth > level ? 0.78 : 0.58);
    return { t: Math.round(index * step), w: { jawOpen: level * 0.56, mouthFunnel: level * 0.08 } };
  });
}

export class VTuberSource {
  constructor({
    stage,
    onState,
    onSubtitle,
    onTranscription = () => {},
    backendUrl = DEFAULT_BACKEND_URL,
    reconnectDelays = [1_000, 2_000, 4_000, 8_000, 15_000],
    openSocket = (url) => new WebSocket(url),
  }) {
    this.stage = stage;
    this.onState = onState;
    this.onSubtitle = onSubtitle;
    this.onTranscription = onTranscription;
    this.backendUrl = backendUrl;
    this.reconnectDelays = reconnectDelays;
    this.openSocket = openSocket;
    this.socket = null;
    this.ready = false;
    this.waiting = false;
    this.chain = null;
    this.emotions = new Map();
    /** Operator still wants this page connected; a transport drop retries while it is true. */
    this.intent = false;
    this.reconnectTimer = null;
    this.reconnectAttempt = 0;
  }

  get busy() {
    return this.waiting || this.chain !== null;
  }

  connect() {
    this.intent = true;
    this.cancelReconnect();
    if (this.socket) return;
    let socket;
    try {
      socket = this.openSocket(this.backendUrl);
    } catch {
      this.onState('connection-error');
      this.scheduleReconnect();
      return;
    }
    this.socket = socket;
    this.onState('connecting');
    this.connectTimeout = setTimeout(() => {
      if (!this.ready) this.connectionLost('connection-error');
    }, 8_000);
    socket.addEventListener('message', (event) => {
      if (this.socket === socket) this.handle(event.data);
    });
    socket.addEventListener('error', () => {
      if (this.socket === socket) this.connectionLost('connection-error');
    });
    socket.addEventListener('close', () => {
      if (this.socket === socket) this.connectionLost('disconnected');
    });
  }

  /** Transport failure: tear down and retry while the operator still wants the page connected. */
  connectionLost(state) {
    this.disconnect(state, { keepIntent: true });
    this.scheduleReconnect();
  }

  scheduleReconnect() {
    if (!this.intent || this.socket || this.reconnectTimer !== null) return;
    const index = Math.min(this.reconnectAttempt, this.reconnectDelays.length - 1);
    const delay = this.reconnectDelays[index];
    this.reconnectAttempt += 1;
    this.onState('reconnecting');
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      if (this.intent && !this.socket) this.connect();
    }, delay);
  }

  cancelReconnect() {
    if (this.reconnectTimer === null) return;
    clearTimeout(this.reconnectTimer);
    this.reconnectTimer = null;
  }

  disconnect(state = 'disconnected', { keepIntent = false } = {}) {
    if (!keepIntent) {
      this.intent = false;
      this.cancelReconnect();
    }
    const socket = this.socket;
    this.socket = null;
    this.ready = false;
    this.emotions.clear();
    clearTimeout(this.connectTimeout);
    this.cancelChain();
    if (socket && socket.readyState < 2) socket.close(1000);
    this.onState(state);
  }

  send(message) {
    if (this.socket?.readyState !== 1) return false;
    try {
      this.socket.send(JSON.stringify(message));
      return true;
    } catch {
      this.disconnect('connection-error');
      return false;
    }
  }

  text(text) {
    const clean = textOnly(text);
    if (!this.ready || this.busy || !clean || !this.send({ type: 'text-input', text: clean })) return false;
    this.waiting = true;
    this.onState('thinking');
    return true;
  }

  microphone(samples) {
    if (!this.ready || this.busy || !(samples instanceof Float32Array) || samples.length === 0 || samples.length > MIC_HZ * MAX_MIC_SECONDS) return false;
    for (let start = 0; start < samples.length; start += MIC_CHUNK_SAMPLES) {
      const audio = Array.from(samples.subarray(start, start + MIC_CHUNK_SAMPLES),
        (value) => Number.isFinite(value) ? Math.max(-1, Math.min(1, value)) : 0);
      if (!this.send({ type: 'mic-audio-data', audio })) return false;
    }
    if (!this.send({ type: 'mic-audio-end' })) return false;
    this.waiting = true;
    this.onState('thinking');
    return true;
  }

  cancelChain() {
    if (this.chain) clearTimeout(this.chain.ackTimer);
    this.chain = null;
    this.waiting = false;
    this.stage.stopTurn();
  }

  interrupt(state = 'stopped') {
    if (!this.busy) return;
    const beforeStart = this.waiting && !this.chain;
    const heard = this.chain?.heard || '';
    this.cancelChain();
    this.send({ type: 'interrupt-signal', text: heard });
    if (beforeStart && this.socket) {
      // No IDs on the wire: a pending old chain-start is indistinguishable from a new request on this socket.
      this.disconnect('stopped-before-start');
      return;
    }
    if (this.ready) this.onState(state);
  }

  handle(raw) {
    if (typeof raw !== 'string' || raw.length > MAX_MESSAGE) return;
    let message;
    try {
      message = JSON.parse(raw);
    } catch {
      return;
    }
    if (!message || typeof message !== 'object') return;
    if (message.type === 'set-model-and-conf') {
      this.emotions = expressionMap(message.model_info);
      this.ready = true;
      this.reconnectAttempt = 0;
      clearTimeout(this.connectTimeout);
      if (!this.busy) this.onState('ready');
      return;
    }
    if (!this.ready) return;
    if (message.type === 'user-input-transcription') {
      const heard = textOnly(message.text, 600);
      if (heard) this.onTranscription(heard);
      return;
    }
    if (message.type === 'control') {
      switch (message.text) {
        case 'conversation-chain-start':
          if (!this.waiting) break;
          this.cancelChain();
          this.chain = { queue: [], playing: false, pendingBytes: 0, heard: '', synthesized: false, acknowledged: false, serverEnded: false };
          this.onState('thinking');
          break;
        case 'conversation-chain-end':
          if (this.chain) {
            // Direct AudioOutput has no TTS task waiter; the backend can finish while audio is still playing.
            this.chain.serverEnded = true;
            this.ackWhenDrained(this.chain);
          }
          break;
        case 'interrupt':
          if (this.busy) {
            this.cancelChain();
            this.onState('stopped');
          }
          break;
        // The upstream start-mic instruction does not grant this page microphone permission.
      }
    } else if (message.type === 'interrupt-signal') {
      if (this.busy) {
        this.cancelChain();
        this.onState('stopped');
      }
    } else if (message.type === 'audio') {
      this.enqueue(message);
    } else if (message.type === 'backend-synth-complete' && this.chain) {
      this.chain.synthesized = true;
      this.ackWhenDrained(this.chain);
    } else if (message.type === 'error') {
      this.cancelChain();
      this.onState('response-error');
    }
  }

  enqueue(message) {
    const chain = this.chain;
    if (!chain || chain.acknowledged || chain.serverEnded || message.forwarded) return;
    const audio = readAudio(message.audio);
    const speech = textOnly(message.display_text?.text);
    if (message.audio && !audio) {
      this.interrupt('audio-error');
      return;
    }
    if (!speech && !audio) return;
    if (chain.queue.length >= MAX_CLIPS || chain.pendingBytes + audio.length > MAX_BUFFERED_AUDIO) {
      this.interrupt('queue-limit');
      return;
    }

    const expressions = message.actions?.expressions;
    let pose;
    if (Array.isArray(expressions)) {
      for (const id of expressions.slice(0, 16)) {
        if (typeof id !== 'string' && !Number.isFinite(id)) continue;
        pose = this.emotions.get(String(id)) || (typeof id === 'string' ? EMOTIONS.get(id.toLowerCase()) : undefined);
        if (pose) break;
      }
    }
    const [emotion, gesture, gaze] = pose ?? EMOTIONS.get('neutral');
    chain.queue.push({
      cue: { speech, emotion, gesture, gaze },
      audio_wav_base64: audio,
      viseme_frames: audio ? volumeFrames(message.volumes, message.slice_length) : [],
    });
    chain.pendingBytes += audio.length;
    void this.drain(chain);
  }

  async drain(chain) {
    if (chain.playing) return;
    chain.playing = true;
    while (chain === this.chain && chain.queue.length > 0) {
      const clip = chain.queue.shift();
      if (clip.cue.speech) this.onSubtitle(clip.cue.speech);
      this.onState('speaking');
      let outcome;
      try {
        outcome = await this.stage.playTurn(clip);
      } catch {
        outcome = 'failed';
      }
      if (chain !== this.chain) return;
      chain.pendingBytes -= clip.audio_wav_base64.length;
      if (outcome === 'failed') {
        this.interrupt('audio-error');
        return;
      }
      if (clip.cue.speech) chain.heard = textOnly(chain.heard + ' ' + clip.cue.speech);
    }
    chain.playing = false;
    this.ackWhenDrained(chain);
  }

  ackWhenDrained(chain) {
    if (chain !== this.chain || chain.playing || chain.queue.length) return;
    if (chain.serverEnded) {
      clearTimeout(chain.ackTimer);
      this.chain = null;
      this.onState('ready');
      return;
    }
    if (chain.acknowledged || !chain.synthesized) return;
    clearTimeout(chain.ackTimer);
    // v1.2.1 may emit the synth marker twice before its waiter starts listening for this ack.
    chain.ackTimer = setTimeout(() => {
      if (chain !== this.chain || chain.acknowledged || chain.playing || chain.queue.length) return;
      chain.acknowledged = true;
      this.send({ type: 'frontend-playback-complete' });
    }, 120);
  }
}
