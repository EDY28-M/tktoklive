import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { VTuberSource, volumeFrames } from '../js/vtuber-source.js';

const wave = readFileSync(new URL('../assets/test/speech.wav', import.meta.url)).toString('base64');
const emptyMicrotask = async () => { await Promise.resolve(); };

class Socket extends EventTarget {
  readyState = 1;
  sent = [];

  send(message) { this.sent.push(JSON.parse(message)); }
  close() { this.readyState = 3; }
  feed(message) { this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) })); }
}

function fixture(overrides = {}) {
  const socket = new Socket();
  const subtitles = [];
  const states = [];
  const calls = [];
  const urls = [];
  let complete;
  const stage = {
    playTurn(clip) {
      calls.push(clip);
      return new Promise((resolve) => { complete = resolve; });
    },
    stopTurn() { complete?.('interrupted'); },
  };
  const source = new VTuberSource({
    stage,
    openSocket(url) {
      urls.push(url);
      return socket;
    },
    onState: (state) => states.push(state),
    onSubtitle: (text) => subtitles.push(text),
    ...overrides,
  });
  source.connect();
  socket.feed({ type: 'set-model-and-conf', model_info: { emotionMap: { joy: 0, surprise: 'shock.exp3.json' } } });
  return { source, socket, subtitles, states, calls, urls, finish: (outcome = 'ended') => complete(outcome) };
}

function feedClip(socket, text, expression) {
  socket.feed({
    type: 'audio',
    audio: wave,
    volumes: [0, 0.35, 1, 0.62, 0],
    slice_length: 20,
    display_text: { text },
    actions: { expressions: [expression], unsafe: 'ignored' },
  });
}

test('VTuber WAVs play in order, map known emotions, and ack once after synthesis and playback', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const f = fixture();
  assert.equal(f.source.text('  Hola Valentina  '), true);
  assert.deepEqual(f.socket.sent, [{ type: 'text-input', text: 'Hola Valentina' }]);
  f.socket.feed({ type: 'control', text: 'conversation-chain-start' });
  feedClip(f.socket, 'Primera frase', 0);
  feedClip(f.socket, 'Segunda frase', 'shock.exp3.json');
  f.socket.feed({ type: 'backend-synth-complete' });
  f.socket.feed({ type: 'backend-synth-complete' });
  t.mock.timers.tick(250);
  assert.equal(f.socket.sent.length, 1);
  assert.equal(f.calls.length, 1);
  assert.equal(f.calls[0].cue.emotion, 'enthusiastic');
  assert.equal(f.calls[0].viseme_frames[2].t, 40);
  assert.ok(f.calls[0].viseme_frames[2].w.jawOpen > f.calls[0].viseme_frames[1].w.jawOpen);
  f.finish();
  await emptyMicrotask();
  assert.equal(f.calls.length, 2);
  assert.equal(f.calls[1].cue.emotion, 'surprised');
  assert.deepEqual(f.subtitles, ['Primera frase', 'Segunda frase']);
  f.finish();
  await emptyMicrotask();
  t.mock.timers.tick(120);
  f.socket.feed({ type: 'backend-synth-complete' });
  t.mock.timers.tick(250);
  assert.deepEqual(f.socket.sent.at(-1), { type: 'frontend-playback-complete' });
  assert.equal(f.socket.sent.length, 2);
  f.socket.feed({ type: 'control', text: 'conversation-chain-end' });
  assert.equal(f.source.busy, false);
  assert.equal(f.states.at(-1), 'ready');
});

test('interrupt clears active and queued audio; stale packets cannot speak or acknowledge', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const f = fixture();
  f.source.text('Hola');
  f.socket.feed({ type: 'control', text: 'conversation-chain-start' });
  feedClip(f.socket, 'Activa', 'joy');
  feedClip(f.socket, 'En cola', 'joy');
  f.source.interrupt();
  feedClip(f.socket, 'Llegó tarde', 'joy');
  f.socket.feed({ type: 'backend-synth-complete' });
  await emptyMicrotask();
  t.mock.timers.tick(600);
  assert.deepEqual(f.socket.sent, [{ type: 'text-input', text: 'Hola' }, { type: 'interrupt-signal', text: '' }]);
  assert.deepEqual(f.subtitles, ['Activa']);
  assert.equal(f.source.busy, false);
  assert.equal(f.source.text('Reintentar'), true);
  f.socket.feed({ type: 'control', text: 'conversation-chain-start' });
  feedClip(f.socket, 'Nueva conversación', 'unknown.exp3.json');
  assert.equal(f.calls.at(-1).cue.emotion, 'friendly');
  assert.deepEqual(f.subtitles, ['Activa', 'Nueva conversación']);
});

test('malformed WAV or denied playback fails closed without acknowledgment', async () => {
  const f = fixture();
  f.source.text('Uno');
  f.socket.feed({ type: 'control', text: 'conversation-chain-start' });
  f.socket.feed({ type: 'audio', audio: 'not an audio file', display_text: { text: 'invalid' } });
  assert.deepEqual(f.calls, []);
  assert.equal(f.states.at(-1), 'audio-error');
  f.source.text('Dos');
  f.socket.feed({ type: 'control', text: 'conversation-chain-start' });
  feedClip(f.socket, 'Válida', 0);
  f.finish('failed');
  await emptyMicrotask();
  assert.equal(f.states.at(-1), 'audio-error');
  assert.equal(f.source.busy, false);
  assert.equal(f.socket.sent.some(({ type }) => type === 'frontend-playback-complete'), false);
});

test('direct audio keeps playing after upstream has finished a chain without an ack waiter', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const f = fixture();
  f.source.text('Direct audio');
  f.socket.feed({ type: 'control', text: 'conversation-chain-start' });
  feedClip(f.socket, 'Primera', 0);
  feedClip(f.socket, 'Segunda', 0);
  f.socket.feed({ type: 'control', text: 'conversation-chain-end' });
  assert.equal(f.source.busy, true);
  assert.equal(f.calls.length, 1);
  f.finish();
  await emptyMicrotask();
  assert.equal(f.calls.length, 2);
  f.finish();
  await emptyMicrotask();
  t.mock.timers.tick(200);
  assert.equal(f.socket.sent.length, 1);
  assert.equal(f.source.busy, false);
  assert.equal(f.states.at(-1), 'ready');
});

test('microphone PCM is sent as bounded chunks and one end marker', () => {
  const f = fixture();
  const audio = new Float32Array(5_000);
  audio.set([NaN, -2, 0.5]);
  assert.equal(f.source.microphone(audio), true);
  assert.deepEqual(f.socket.sent[0].audio.slice(0, 3), [0, -1, 0.5]);
  assert.deepEqual(f.socket.sent.map(({ type, audio }) => [type, audio?.length]), [
    ['mic-audio-data', 4096], ['mic-audio-data', 904], ['mic-audio-end', undefined],
  ]);
  assert.equal(f.source.text('Wait for transcription'), false);
});

test('stop before chain-start closes the old socket, so its start cannot resurrect playback', () => {
  const f = fixture();
  f.source.text('Cancel before backend starts');
  f.source.interrupt();
  assert.equal(f.socket.readyState, 3);
  assert.equal(f.source.ready, false);
  assert.equal(f.states.at(-1), 'stopped-before-start');
  assert.equal(f.source.busy, false);
  f.socket.feed({ type: 'control', text: 'conversation-chain-start' });
  feedClip(f.socket, 'Stale sentence', 0);
  assert.deepEqual(f.calls, []);
});

test('normalizes invalid RMS values and maintains ordered timestamps', () => {
  const frames = volumeFrames([NaN, -1, Infinity, 20], 999_000);
  assert.deepEqual(frames.map(({ t }) => t), [0, 20, 40, 60]);
  assert.deepEqual(frames.slice(0, 3).map(({ w }) => w.jawOpen), [0, 0, 0]);
  assert.ok(frames[3].w.jawOpen <= 0.56 && frames[3].w.jawOpen > 0);
});

test('uses the endpoint the orchestrator discovered and surfaces the ASR transcription', () => {
  const heard = [];
  const f = fixture({
    backendUrl: 'ws://127.0.0.1:12400/client-ws',
    onTranscription: (text) => heard.push(text),
  });
  assert.deepEqual(f.urls, ['ws://127.0.0.1:12400/client-ws']);
  f.socket.feed({ type: 'user-input-transcription', text: '  ¿cuánto cuesta?  ' });
  assert.deepEqual(heard, ['¿cuánto cuesta?']);
  // Messages this stage does not render (full text, forced message) are ignored without breaking the session.
  f.socket.feed({ type: 'full-text', text: 'Thinking...' });
  f.socket.feed({ type: 'force-new-message' });
  assert.equal(f.source.ready, true);
  assert.equal(f.source.busy, false);
});

test('reconnects after an unexpected drop and stops retrying on an explicit disconnect', (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const sockets = [];
  const states = [];
  const source = new VTuberSource({
    stage: { playTurn: async () => 'ended', stopTurn() {} },
    openSocket() {
      const socket = new Socket();
      sockets.push(socket);
      return socket;
    },
    onState: (state) => states.push(state),
  });
  source.connect();
  assert.deepEqual(states, ['connecting']);
  assert.equal(sockets.length, 1);

  sockets[0].readyState = 3;
  sockets[0].dispatchEvent(new Event('close'));
  assert.equal(states.at(-1), 'reconnecting');
  assert.equal(source.ready, false);

  t.mock.timers.tick(1_000);
  assert.equal(sockets.length, 2);
  assert.equal(states.at(-1), 'connecting');
  sockets[1].feed({ type: 'set-model-and-conf', model_info: {} });
  assert.equal(source.ready, true);
  assert.equal(states.at(-1), 'ready');

  sockets[1].readyState = 3;
  sockets[1].dispatchEvent(new Event('close'));
  assert.equal(states.at(-1), 'reconnecting');
  source.disconnect();
  t.mock.timers.tick(60_000);
  assert.equal(sockets.length, 2);
  assert.equal(states.at(-1), 'disconnected');
});
