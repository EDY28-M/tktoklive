import { MAX_MIC_SECONDS, MIC_HZ } from './vtuber-source.js';

const MAX_RECORDING_BYTES = 4_000_000;

async function decodeRecording(blob) {
  // decodeAudioData resamples to its context's sample rate, not the microphone's hardware rate.
  const context = new OfflineAudioContext(1, 1, MIC_HZ);
  const decoded = await context.decodeAudioData(await blob.arrayBuffer());
  const mono = new Float32Array(Math.min(decoded.length, MIC_HZ * MAX_MIC_SECONDS));
  for (let c = 0; c < decoded.numberOfChannels; c++) {
    const channel = decoded.getChannelData(c);
    for (let i = 0; i < mono.length; i++) mono[i] += channel[i] / decoded.numberOfChannels;
  }
  return mono;
}

const releaseTracks = (stream) => stream?.getTracks().forEach((track) => track.stop());

/** Discrete recordings only; disconnecting invalidates any pending permission or decoder callback. */
export class VTuberMic {
  constructor({
    onStatus,
    onSamples,
    request = () => navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 }, video: false }),
    recorderFor = (stream) => new MediaRecorder(stream),
    decode = decodeRecording,
  }) {
    this.onStatus = onStatus;
    this.onSamples = onSamples;
    this.request = request;
    this.recorderFor = recorderFor;
    this.decode = decode;
    this.session = null;
  }

  get phase() { return this.session?.phase || 'idle'; }

  async start() {
    if (this.session) return;
    const session = { phase: 'requesting', parts: [], byteLength: 0 };
    this.session = session;
    this.onStatus('mic-request');
    try {
      const stream = await this.request();
      if (this.session !== session) {
        releaseTracks(stream);
        return;
      }
      session.stream = stream;
      const recorder = this.recorderFor(stream);
      session.recorder = recorder;
      recorder.addEventListener('dataavailable', ({ data }) => {
        if (this.session !== session || !data?.size) return;
        session.byteLength += data.size;
        if (session.byteLength > MAX_RECORDING_BYTES) this.fail(session);
        else session.parts.push(data);
      });
      recorder.addEventListener('stop', () => { void this.finishCapture(session); }, { once: true });
      recorder.addEventListener('error', () => this.fail(session), { once: true });
      recorder.start();
      session.phase = 'recording';
      session.timer = setTimeout(() => this.finish(), MAX_MIC_SECONDS * 1000);
      this.onStatus('mic-recording');
    } catch {
      this.fail(session);
    }
  }

  finish() {
    const session = this.session;
    if (session?.phase !== 'recording') return;
    clearTimeout(session.timer);
    session.phase = 'processing';
    this.onStatus('mic-processing');
    try {
      session.recorder.stop();
      releaseTracks(session.stream);
      session.stream = null;
    } catch {
      this.fail(session);
    }
  }

  cancel() {
    const session = this.session;
    if (!session) return false;
    this.session = null;
    clearTimeout(session.timer);
    releaseTracks(session.stream);
    if (session.recorder?.state === 'recording' || session.recorder?.state === 'paused') {
      try { session.recorder.stop(); } catch { /* tracks are already released */ }
    }
    return true;
  }

  fail(session) {
    if (this.session !== session) return;
    this.cancel();
    this.onStatus('mic-error');
  }

  async finishCapture(session) {
    if (this.session !== session) return;
    clearTimeout(session.timer);
    releaseTracks(session.stream);
    session.stream = null;
    if (session.phase === 'recording') {
      session.phase = 'processing';
      this.onStatus('mic-processing');
    }
    let samples;
    try {
      if (!session.parts.length) {
        this.cancel();
        this.onStatus('mic-empty');
        return;
      }
      const recording = new Blob(session.parts, { type: session.recorder.mimeType });
      samples = await this.decode(recording);
    } catch {
      this.fail(session);
      return;
    }
    if (this.session !== session) return;
    this.session = null;
    if (!samples.length) this.onStatus('mic-empty');
    else if (!this.onSamples(samples)) this.onStatus('mic-error');
  }
}
