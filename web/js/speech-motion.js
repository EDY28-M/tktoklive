const FRAME_MS = 1000 / 60;

const mouthChannel = (name) => name.startsWith('mouth') || name.startsWith('jaw') || name.startsWith('tongue');
const weight = (value) => Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : 0;
const frameTime = (frames, i) => Number.isFinite(frames[i].t) ? frames[i].t : i * FRAME_MS;

function frameWeights(frame) {
  if (frame.w) return frame.w;
  return {
    jawOpen: frame.jaw_open,
    mouthFunnel: frame.mouth_funnel,
    mouthPucker: frame.mouth_pucker,
    mouthClose: frame.mouth_close,
    mouthSmileLeft: weight(frame.mouth_smile) * 0.6,
    mouthSmileRight: weight(frame.mouth_smile) * 0.6,
  };
}

/** Sample the analyzer's timestamped, sparse ARKit frames in the same clock as the audio. */
export function sampleSpeech(frames, elapsedMs) {
  const last = frames.length - 1;
  if (last < 0 || elapsedMs < frameTime(frames, 0) || elapsedMs >= frameTime(frames, last) + FRAME_MS) return null;

  let lo = 0;
  let hi = last + 1;
  while (lo + 1 < hi) {
    const mid = (lo + hi) >>> 1;
    if (frameTime(frames, mid) <= elapsedMs) lo = mid;
    else hi = mid;
  }
  const from = frameWeights(frames[lo]);
  const to = lo === last ? {} : frameWeights(frames[lo + 1]);
  const t0 = frameTime(frames, lo);
  const t1 = lo === last ? t0 + FRAME_MS : frameTime(frames, lo + 1);
  const mix = (elapsedMs - t0) / (t1 - t0);
  const values = {};
  for (const name in from) values[name] = weight(from[name]) * (1 - mix) + weight(to[name]) * mix;
  for (const name in to) if (!Object.hasOwn(values, name)) values[name] = weight(to[name]) * mix;
  return values;
}

/** During speech the analyzer owns the lips, including absent channels and closed consonants. */
export function blendSpeech(targets, speech) {
  for (const name in targets) {
    if (mouthChannel(name)) delete targets[name];
  }
  for (const name in speech) {
    if (mouthChannel(name)) targets[name] = speech[name];
    else if (name.startsWith('brow')) targets[name] = weight((targets[name] || 0) + speech[name]);
  }

  const seal = Math.max(speech.mouthClose || 0, speech.mouthPressLeft || 0, speech.mouthPressRight || 0);
  const opening = 1 - weight((seal - 0.16) / 0.36);
  for (const name of ['jawOpen', 'mouthFunnel', 'mouthLowerDownLeft', 'mouthLowerDownRight', 'mouthUpperUpLeft', 'mouthUpperUpRight']) {
    if (targets[name]) targets[name] *= opening;
  }
}

export { mouthChannel };
