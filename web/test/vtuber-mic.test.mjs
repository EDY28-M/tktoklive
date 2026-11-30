import assert from 'node:assert/strict';
import { test } from 'node:test';
import { VTuberMic } from '../js/vtuber-mic.js';

class Recorder extends EventTarget {
  mimeType = 'audio/webm';
  state = 'inactive';
  start() { this.state = 'recording'; }
  stop() {
    this.state = 'inactive';
    queueMicrotask(() => {
      this.dispatchEvent(Object.assign(new Event('dataavailable'), { data: new Blob(['fixture']) }));
      this.dispatchEvent(new Event('stop'));
    });
  }
}

function makeFixture(overrides = {}) {
  let released = 0;
  const stream = { getTracks: () => [{ stop: () => released++ }] };
  const recorder = new Recorder();
  const states = [];
  const audio = [];
  const mic = new VTuberMic({
    request: () => Promise.resolve(stream),
    recorderFor: () => recorder,
    decode: async (blob) => {
      assert.equal(await blob.text(), 'fixture');
      return new Float32Array([0.125, -0.25]);
    },
    onStatus: (state) => states.push(state),
    onSamples: (samples) => { audio.push([...samples]); return true; },
    ...overrides,
  });
  return { mic, stream, recorder, states, audio, released: () => released };
}

test('records only once requested and releases capture at the 20-second limit', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const f = makeFixture();
  assert.equal(f.recorder.state, 'inactive');
  await f.mic.start();
  assert.equal(f.mic.phase, 'recording');
  t.mock.timers.tick(20_000);
  assert.equal(f.mic.phase, 'processing');
  assert.equal(f.released(), 1);
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(f.audio, [[0.125, -0.25]]);
  assert.equal(f.mic.phase, 'idle');
  assert.deepEqual(f.states, ['mic-request', 'mic-recording', 'mic-processing']);
});

test('disconnect during permission request stops the eventual tracks without recording', async () => {
  let grantPermission;
  const f = makeFixture({ request: () => new Promise((resolve) => { grantPermission = resolve; }) });
  const start = f.mic.start();
  assert.equal(f.mic.phase, 'requesting');
  assert.ok(f.mic.cancel());
  grantPermission(f.stream);
  await start;
  assert.equal(f.mic.phase, 'idle');
  assert.equal(f.released(), 1);
  assert.equal(f.recorder.state, 'inactive');
  assert.deepEqual(f.audio, []);
});

test('cancelling a processing recording prevents stale PCM from being sent', async () => {
  let complete;
  const f = makeFixture({ decode: () => new Promise((resolve) => { complete = resolve; }) });
  await f.mic.start();
  f.mic.finish();
  await Promise.resolve();
  assert.ok(f.mic.cancel());
  complete(new Float32Array([0.5]));
  await Promise.resolve();
  assert.equal(f.released(), 1);
  assert.equal(f.mic.phase, 'idle');
  assert.deepEqual(f.audio, []);
});

test('denied microphone permission returns controls to idle with a visible error', async () => {
  const f = makeFixture({ request: () => Promise.reject(new Error('denied')) });
  await f.mic.start();
  assert.equal(f.mic.phase, 'idle');
  assert.deepEqual(f.states, ['mic-request', 'mic-error']);
  assert.deepEqual(f.audio, []);
});
