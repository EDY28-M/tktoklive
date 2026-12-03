import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { registerHooks } from 'node:module';
import { test } from 'node:test';

const web = new URL('../', import.meta.url);
registerHooks({
  resolve(specifier, context, nextResolve) {
    const path = specifier === 'three' ? 'vendor/three/build/three.module.js' : specifier;
    return nextResolve(path !== specifier || /^\/(js|vendor)\//.test(path) ? new URL(path.replace(/^\//, ''), web).href : path, context);
  },
});

const { Bone, Group, Quaternion, Vector3 } = await import('three');
const { BodyLanguage } = await import('../js/body-language.js');
const { blendSpeech, sampleSpeech } = await import('../js/speech-motion.js');
const { ValentinaAvatarStage, applyRigMorphWeights } = await import('../js/avatar-stage.js');

test('timestamped lip sync interpolates sparse channels and lets the next sound reset them', () => {
  const frames = [
    { t: 0, w: { jawOpen: 0.6 } },
    { t: 20, w: { mouthFunnel: 0.8 } },
    { t: 45, w: {} },
  ];
  assert.deepEqual(sampleSpeech(frames, 10), { jawOpen: 0.3, mouthFunnel: 0.4 });
  assert.deepEqual(sampleSpeech(frames, 32.5), { mouthFunnel: 0.4 });
  assert.equal(sampleSpeech(frames, 66), null);
  assert.equal(sampleSpeech([{ jaw_open: 0.6 }], 0).jawOpen, 0.6);
});

test('closed consonants beat the expression without discarding brow emotion', () => {
  const face = { mouthSmileLeft: 0.68, jawOpen: 0.5, mouthFunnel: 0.3, browInnerUp: 0.7, eyeWideLeft: 0.5 };
  blendSpeech(face, { mouthPressLeft: 0.55, jawOpen: 0.24, mouthLowerDownLeft: 0.15, browInnerUp: 0.6 });
  assert.deepEqual(face, { mouthPressLeft: 0.55, jawOpen: 0, mouthLowerDownLeft: 0, browInnerUp: 1, eyeWideLeft: 0.5 });
  const rounded = {};
  blendSpeech(rounded, { jawOpen: 0.35, mouthFunnel: 0.32, mouthPucker: 0.4 });
  assert.deepEqual(rounded, { jawOpen: 0.35, mouthFunnel: 0.32, mouthPucker: 0.4 });
});

test('a full blink closes authored lids even in surprise; iris gaze and artist rigs stay independent', () => {
  const dictionary = { eyeBlinkLeft: 0, eyeWideLeft: 1, eyeSquintLeft: 2, eyeLookUpLeft: 3, browOuterUpLeft: 4 };
  const eyelid = { userData: { blinkControlsAperture: 'Left' }, morphTargetDictionary: dictionary, morphTargetInfluences: [] };
  const iris = { userData: {}, morphTargetDictionary: dictionary, morphTargetInfluences: [] };
  const surprise = { eyeBlinkLeft: 1, eyeWideLeft: .75, eyeSquintLeft: .2, eyeLookUpLeft: .3, browOuterUpLeft: .65 };
  applyRigMorphWeights(eyelid, surprise);
  applyRigMorphWeights(iris, surprise);
  assert.deepEqual(eyelid.morphTargetInfluences, [1, 0, 0, 0, .65]);
  assert.deepEqual(iris.morphTargetInfluences, [1, .75, .2, .3, .65]);
  applyRigMorphWeights(eyelid, { ...surprise, eyeBlinkLeft: .5 });
  assert.deepEqual(eyelid.morphTargetInfluences, [.5, .375, .1, .15, .65]);
  applyRigMorphWeights(eyelid, { ...surprise, eyeBlinkLeft: 0 });
  assert.deepEqual(eyelid.morphTargetInfluences, [0, .75, .2, .3, .65]);
});

// Use the real GLB node hierarchy and bind rotations without loading textures or a WebGL context.
function openRig() {
  const glb = readFileSync(new URL('assets/valentina_rigged.glb', web));
  const { nodes, scenes, scene } = JSON.parse(glb.subarray(20, 20 + glb.readUInt32LE(12)));
  const objects = nodes.map(({ name, translation, rotation, scale }) => {
    const object = name.startsWith('mixamorig') ? new Bone() : new Group();
    object.name = name;
    if (translation) object.position.fromArray(translation);
    if (rotation) object.quaternion.fromArray(rotation);
    if (scale) object.scale.fromArray(scale);
    return object;
  });
  nodes.forEach(({ children }, i) => children?.forEach((child) => objects[i].add(objects[child])));
  return new Group().add(...scenes[scene].nodes.map((i) => objects[i]));
}

const baseCue = { speaking: true, stress: 0, jaw: 0, gaze: 'camera', armsPreset: 'open_hand_explain' };
function settle(body, first, last, cue = baseCue) {
  for (let i = first; i <= last; i++) body.update(1 / 60, i / 60, cue);
}

const spanYaw = (bone) => {
  const forward = new Vector3(0, 0, 1).transformDirection(bone.matrixWorld);
  return Math.atan2(forward.x, forward.z);
};

test('real rig follows director poses; all four limb directions stay in the same chest space', () => {
  const body = new BodyLanguage(openRig());
  body.setGesture('welcome_wave');
  settle(body, 0, 60);
  assert.equal(body.pose, 'wave');
  assert.ok(new Vector3(0, 1, 0).transformDirection(body.b.lFore.matrixWorld).y > 0.75);
  assert.ok(new Vector3(0, 1, 0).transformDirection(body.b.rFore.matrixWorld).y < -0.45);

  body.setGesture('point_to_screen');
  settle(body, 61, 121, { ...baseCue, gaze: 'screen' });
  assert.equal(body.pose, 'pointScreen');
  body.b.head.updateWorldMatrix(true, false);
  assert.ok(spanYaw(body.b.head) > 0.29, 'head faces the demo screen (viewer\'s right), the same side as the pointing arm');
  for (const key of ['lArm', 'lFore', 'rArm', 'rFore']) {
    const actual = new Vector3(0, 1, 0).transformDirection(body.b[key].matrixWorld);
    const target = body.dirs[key].clone().applyQuaternion(body.chestDelta);
    assert.ok(actual.angleTo(target) < 1e-5, key);
  }

  settle(body, 122, 182, { ...baseCue, gaze: 'chat_feed' });
  body.b.head.updateWorldMatrix(true, false);
  assert.ok(spanYaw(body.b.head) < -0.15);
  assert.notEqual(body.pose, 'pointScreen');
  settle(body, 183, 240, { ...baseCue, speaking: false });
  assert.equal(body.pose, 'relaxed');
});

test('fixed 3/4 orientation keeps the body and head on the same angle', () => {
  const body = new BodyLanguage(openRig());
  const fixed = { ...baseCue, gaze: 'screen', orientation: 'three_quarter' };
  settle(body, 0, 120, fixed);
  body.b.head.updateWorldMatrix(true, false);
  const firstYaw = spanYaw(body.b.head);
  assert.ok(body.bodyYaw > 0.20, 'body holds the 3/4 angle');
  settle(body, 121, 240, { ...fixed, gaze: 'chat_feed' });
  body.b.head.updateWorldMatrix(true, false);
  const secondYaw = spanYaw(body.b.head);
  assert.ok(Math.abs(secondYaw - firstYaw) < 0.06, 'the head does not flip to the opposite side');
  body.setOrientation('front');
  settle(body, 241, 400, { ...fixed, orientation: 'front' });
  assert.ok(Math.abs(body.bodyYaw) < 0.04, 'front mode faces the camera');
});

test('missing forearm still allows a gentler explicit turn in reduced-motion mode', () => {
  const rig = openRig();
  rig.getObjectByName('mixamorigLeftForeArm').removeFromParent();
  const body = new BodyLanguage(rig);
  body.setGesture('point_to_screen');
  settle(body, 0, 120, { ...baseCue, gaze: 'screen', reducedMotion: true });
  body.b.head.updateWorldMatrix(true, false);
  assert.equal(body.pose, 'pointScreen');
  assert.ok(spanYaw(body.b.head) > 0.07 && spanYaw(body.b.head) < 0.2);
});

test('wrists inherit the elbow frame and stay within a small anatomical correction through interrupted poses', () => {
  const body = new BodyLanguage(openRig());
  const gestures = ['idle_breath', 'open_hand_explain', 'welcome_wave', 'point_to_screen', 'head_tilt_listen'];
  for (let f = 0; f < 500; f++) {
    if (f % 100 === 0) body.setGesture(gestures[f / 100]);
    body.update(1 / 60, f / 60, { ...baseCue, stress: f % 30 / 30, jaw: .4 });
    for (const [side, hand] of [['l', body.b.lHand], ['r', body.b.rHand]]) {
      // Pronation is the forearm's (shared with the twist bone); what is left on the wrist is a small flexion.
      const unrolled = new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), -body.arms[side].roll).multiply(hand.quaternion);
      assert.ok(unrolled.angleTo(body.rest.get(hand)) < .25);
      const actual = new Vector3(0, 1, 0).transformDirection(hand.matrixWorld);
      const forearm = new Vector3(0, 1, 0).transformDirection(hand.parent.matrixWorld);
      assert.ok(actual.angleTo(forearm) < .30);
    }
  }
});

test('explanation presents the palm inward and up; screen gaze does not pin the arm', () => {
  const body = new BodyLanguage(openRig());
  body.setGesture('open_hand_explain');
  settle(body, 0, 90);
  const palm = new Vector3(-1, 0, 0).transformDirection(body.b.lHand.matrixWorld);
  assert.ok(palm.y > .20 && palm.x < -.50);
  assert.ok(new Vector3(0, 1, 0).transformDirection(body.b.lFore.matrixWorld).x > .52);
  body.setGesture('point_to_screen');
  const screen = { ...baseCue, gaze: 'screen' };
  settle(body, 91, 150, screen);
  assert.equal(body.pose, 'pointScreen');
  settle(body, 151, 330, screen);
  assert.notEqual(body.pose, 'pointScreen');
  body.b.head.updateWorldMatrix(true, false);
  assert.ok(spanYaw(body.b.head) > .29);
});

test('new audio interrupts the old promise and stale playback errors do not stop it', async (t) => {
  class FakeAudio extends EventTarget {
    constructor() {
      super();
      this.paused = true;
    }
    play() {
      this.paused = false;
      return new Promise((resolve, reject) => { this.fail = reject; });
    }
    pause() {
      this.paused = true;
    }
  }
  globalThis.Audio = FakeAudio;
  t.after(() => { delete globalThis.Audio; });
  const stage = Object.create(ValentinaAvatarStage.prototype);
  const packet = { cue: { gesture: 'welcome_wave' }, audio_wav_base64: 'sound', viseme_frames: [{}] };
  const first = stage.playTurn(packet);
  const previous = stage.currentAudio;
  const second = stage.playTurn(packet);
  const playing = stage.currentAudio;
  assert.equal(await first, 'interrupted');
  assert.ok(previous.paused);
  stage.playTurn({ cue: { gesture: 'nod_affirmative', gaze: 'chat_feed' }, viseme_frames: [], audio_wav_base64: null });
  assert.equal(stage.currentGesture, 'nod_affirmative');
  assert.equal(stage.currentGaze, 'chat_feed');
  assert.equal(stage.currentAudio, playing);
  assert.equal(stage.visemeFrames.length, 1);
  previous.fail(new Error('interrupted old turn'));
  await Promise.resolve();
  assert.equal(stage.currentAudio, playing);
  playing.dispatchEvent(new Event('ended'));
  assert.equal(await second, 'ended');
  assert.deepEqual(stage.visemeFrames, []);
});
