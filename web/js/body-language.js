// Procedural body language for any Mixamo-named rig: posture, body turns, head motion tied to speech, arm poses and gestures.
//
// Arm poses are written as DIRECTIONS in the character's own frame (+X = her left, +Y = up, +Z = toward the camera)
// plus an optional PALM direction. They are solved like a real arm, not aimed bone by bone:
//   * shoulder girdle: the clavicle lifts/protracts with the arm (follow-through instead of a pinned shoulder);
//   * humerus: swing to the upper-arm direction, then the axial rotation that puts the elbow hinge in the bend plane
//     (clamped to the shoulder's internal/external range); the optional `*ArmTwist` bone cancels that twist near
//     the shoulder so the deltoid does not wring;
//   * elbow: a single-axis hinge (flexion only, never sideways, never hyperextended);
//   * forearm: pronation/supination solved from the palm target and spread elbow->wrist by the `*ForeArmTwist`
//     bone, so the wrist never twists on its own;
//   * dynamics: damped springs per segment (upper arm leads, forearm follows with slight overshoot), speech beats
//     kick the forearm instead of being added as offsets, gestures are drawn at random with small variations.
import * as THREE from 'three';

const N = {
  hips: 'mixamorigHips', spine: 'mixamorigSpine1', chest: 'mixamorigSpine2', neck: 'mixamorigNeck', head: 'mixamorigHead',
  lSh: 'mixamorigLeftShoulder', lArm: 'mixamorigLeftArm', lArmTw: 'mixamorigLeftArmTwist',
  lFore: 'mixamorigLeftForeArm', lForeTw: 'mixamorigLeftForeArmTwist', lHand: 'mixamorigLeftHand',
  rSh: 'mixamorigRightShoulder', rArm: 'mixamorigRightArm', rArmTw: 'mixamorigRightArmTwist',
  rFore: 'mixamorigRightForeArm', rForeTw: 'mixamorigRightForeArmTwist', rHand: 'mixamorigRightHand',
};

// LEFT arm: [upperArm, forearm, palm|null]; the right arm mirrors X unless a pose gives `right`.
// palm = direction the palm faces (null = keep the forearm's natural roll). flex = wrist flexion (rad) [left, right].
const POSES = {
  relaxed:   { left: [[0.27, -0.96, 0.03], [0.10, -0.97, 0.20], null] },
  restTalk:  { left: [[0.22, -0.95, 0.18], [-0.12, -0.60, 0.79], [-0.88, 0.30, 0.25]], flex: [-0.10, -0.10] },
  explain:   { left: [[0.35, -0.89, 0.14], [0.62, -0.14, 0.78], [-0.70, 0.62, 0.35]],
               right: [[-0.27, -0.96, 0.06], [-0.06, -0.92, 0.36], null], flex: [-0.12, -0.06] },
  explainL:  { left: [[0.28, -0.93, 0.19], [0.50, -0.28, 0.83], [-0.75, 0.50, 0.40]],
               right: [[-0.25, -0.96, 0.03], [-0.08, -0.95, 0.30], null], flex: [-0.14, -0.06] },
  explainR:  { left: [[0.27, -0.96, 0.05], [0.08, -0.95, 0.28], null],
               right: [[-0.33, -0.92, 0.19], [-0.57, -0.21, 0.80], [0.72, 0.58, 0.36]], flex: [-0.06, -0.12] },
  handsFront:{ left: [[0.20, -0.93, 0.24], [-0.25, -0.45, 0.86], [-0.90, 0.25, 0.30]],
               right: [[-0.29, -0.94, 0.13], [0.09, -0.64, 0.77], [0.90, 0.25, 0.30]], flex: [-0.10, -0.10] },
  openWide:  { left: [[0.36, -0.90, 0.22], [0.50, -0.21, 0.83], [-0.35, 0.85, 0.40]],
               right: [[-0.37, -0.90, 0.13], [-0.48, -0.36, 0.77], [0.35, 0.85, 0.40]], flex: [-0.13, -0.12] },
  shrug:     { left: [[0.40, -0.82, 0.27], [0.54, -0.13, 0.80], [-0.25, 0.92, 0.30]], flex: [-0.15, -0.15] },
  wave:      { left: [[0.68, -0.64, 0.26], [0.29, 0.93, 0.18], [0.05, 0.15, 1.0]],
               right: [[-0.25, -0.96, 0.01], [-0.08, -0.97, 0.18], null], wave: 'left' },
  // Her LEFT arm (viewer's right) points at the demo screen; the right arm rests.
  pointScreen: { left: [[0.48, -0.80, 0.27], [0.91, -0.23, 0.35], [-0.45, 0.55, 0.70]],
                 right: [[-0.27, -0.96, 0.03], [-0.10, -0.97, 0.20], null], flex: [-0.10, -0.05] },
};
// Expression presets (avatar-stage.js `arms`) -> pose
const PRESET_POSE = {
  welcome_wave: 'wave', adjust_glasses: 'handsFront', open_surprise: 'shrug',
  hand_to_temple: 'handsFront', open_hand_explain: 'explain', confident_poise: 'relaxed',
};
const GESTURE_POSE = {
  idle_breath: 'relaxed', open_hand_explain: 'explain', welcome_wave: 'wave',
  point_to_screen: 'pointScreen', nod_affirmative: 'relaxed', head_tilt_listen: 'relaxed',
  count_on_fingers: 'explainL', // shortcut: the placeholder has no finger bones; use a single-hand beat.
};
// Talking: weighted draw without immediate repeats; every draw is also perturbed, so no two gestures are identical.
const TALK_POOL = [['explain', 3], ['explainR', 3], ['explainL', 2], ['handsFront', 2], ['restTalk', 2], ['openWide', 1.2]];

// Screen direction, eye movement and the pointing arm must agree in the character's frame.
export const GAZE_TARGETS = {
  // The demo screen sits in the right half of the frame (+X = her left = viewer's right); the chat feed on the other side.
  camera: { yaw: 0, pitch: 0, eyesX: 0, eyesY: 0 },
  screen: { yaw: 0.44, pitch: 0.06, eyesX: 0.12, eyesY: -0.06 },
  chat_feed: { yaw: -0.31, pitch: 0.07, eyesX: -0.11, eyesY: -0.08 },
  thoughtful_up_right: { yaw: -0.19, pitch: -0.10, eyesX: -0.08, eyesY: 0.09 },
};

// Anatomical limits (rad). Humeral rotation is given for the LEFT arm (negative = external); mirrored on the right.
const HUMERUS_TWIST = [-1.6, 1.2];
const ELBOW_FLEX_MAX = 2.5;
const PRONATION = 1.55;

const X = new THREE.Vector3(1, 0, 0);
const Y = new THREE.Vector3(0, 1, 0);
const Z = new THREE.Vector3(0, 0, 1);
const v3 = (a) => new THREE.Vector3(...a).normalize();
const mirror = (a) => (a ? [-a[0], a[1], a[2]] : null);
for (const pose of Object.values(POSES)) {
  const right = pose.right || pose.left.map(mirror);
  pose.right = right.map((a) => (a ? v3(a) : null));
  pose.left = pose.left.map((a) => (a ? v3(a) : null));
  pose.flex ??= [-0.06, -0.06];
}
const clamp = (x, a, b) => Math.min(b, Math.max(a, x));
const smoothstep = (a, b, x) => { const u = clamp((x - a) / (b - a), 0, 1); return u * u * (3 - 2 * u); };

/** Signed angle from a to b about `axis`, both projected onto the plane normal to the axis. */
function signedAngle(a, b, axis, tmp1, tmp2) {
  const pa = tmp1.copy(a).addScaledVector(axis, -a.dot(axis));
  const pb = tmp2.copy(b).addScaledVector(axis, -b.dot(axis));
  if (pa.lengthSq() < 1e-10 || pb.lengthSq() < 1e-10) return 0;
  const cos = pa.dot(pb);
  return Math.atan2(pa.cross(pb).dot(axis), cos);
}

/** Damped spring on a unit vector (semi-implicit Euler, sub-stepped). */
function stepSpring(s, goal, omega, zeta, dt) {
  const steps = Math.max(1, Math.ceil(dt / (1 / 120)));
  const h = Math.min(dt, 0.1) / steps;
  for (let i = 0; i < steps; i++) {
    s.v.x += (omega * omega * (goal.x - s.x.x) - 2 * zeta * omega * s.v.x) * h;
    s.v.y += (omega * omega * (goal.y - s.x.y) - 2 * zeta * omega * s.v.y) * h;
    s.v.z += (omega * omega * (goal.z - s.x.z) - 2 * zeta * omega * s.v.z) * h;
    s.x.addScaledVector(s.v, h).normalize();
    s.v.addScaledVector(s.x, -s.v.dot(s.x)); // stay tangent to the sphere
  }
}

/** Rotate `v` by a random angle up to `amp` about a random axis perpendicular to it. */
function jitter(v, amp) {
  if (!v || amp <= 0) return v;
  const axis = new THREE.Vector3(Math.random() - 0.5, Math.random() - 0.5, Math.random() - 0.5);
  axis.addScaledVector(v, -axis.dot(v));
  if (axis.lengthSq() < 1e-8) return v;
  return v.clone().applyAxisAngle(axis.normalize(), (Math.random() * 2 - 1) * amp).normalize();
}

export class BodyLanguage {
  constructor(root) {
    this.b = {};
    this.rest = new Map();
    for (const [k, name] of Object.entries(N)) {
      const bone = root.getObjectByName(name);
      if (bone?.isBone) { this.b[k] = bone; this.rest.set(bone, bone.quaternion.clone()); }
    }
    this.chest = this.b.chest || this.b.spine || this.b.hips || root;
    root.updateMatrixWorld(true);
    this.chestRestInv = this.chest.getWorldQuaternion(new THREE.Quaternion()).invert();
    this.chestDelta = new THREE.Quaternion();
    this.dirs = {}; // achieved limb directions, character frame (bone +Y)
    this.arms = {};
    for (const [side, sign] of [['l', 1], ['r', -1]]) {
      const arm = this.b[side + 'Arm'];
      if (!arm) continue;
      const fore = this.b[side + 'Fore'], hand = this.b[side + 'Hand'];
      const armQ = arm.getWorldQuaternion(new THREE.Quaternion());
      const restU = Y.clone().applyQuaternion(armQ);
      const restF = fore ? Y.clone().transformDirection(fore.matrixWorld) : restU.clone();
      // Anatomical elbow hinge: flexion carries the forearm forward and slightly toward the midline.
      const flexDir = new THREE.Vector3(-sign * Math.sin(0.2), 0, Math.cos(0.2));
      flexDir.addScaledVector(restU, -flexDir.dot(restU)).normalize();
      const hinge = new THREE.Vector3().crossVectors(restU, flexDir).normalize();
      // Palm = the hand's local ±X that faces the body at rest (A-pose palms face the thighs).
      let palmLocal = X.clone();
      let palmRest = restU.clone();
      if (hand) {
        const handQ = hand.getWorldQuaternion(new THREE.Quaternion());
        palmRest = X.clone().applyQuaternion(handQ);
        if (palmRest.x * sign > 0) { palmLocal = X.clone().negate(); palmRest.negate(); }
      }
      const phase = () => Math.random() * Math.PI * 2;
      this.arms[side] = {
        sign, index: side === 'l' ? 0 : 1,
        hingeLocal: hinge.clone().applyQuaternion(armQ.clone().invert()),
        palmLocal,
        restElev: Math.acos(clamp(-restU.y, -1, 1)),
        up: { x: restU.clone(), v: new THREE.Vector3() },
        fore: { x: restF.clone(), v: new THREE.Vector3() },
        palm: { x: palmRest.clone(), v: new THREE.Vector3() },
        phi: 0, roll: 0, flex: -0.06, wristZ: 0, active: false,
        phases: [phase(), phase(), phase(), phase()],
      };
      this.dirs[side + 'Arm'] = restU.clone();
      if (fore) this.dirs[side + 'Fore'] = restF.clone();
    }
    this.pose = 'relaxed';
    this.prevPose = 'relaxed';
    this.orientation = 'auto'; // 'three_quarter' | 'front' | 'auto'
    this.targets = null;
    this.t = 0;
    this.nextPoseAt = 0;
    this.pendingGesture = null;
    this.gesture = null;
    this.gestureAt = 0;
    this.wasSpeaking = false;
    this.armsPreset = null;
    this.look = { yaw: 0, pitch: 0, next: 0 };
    this.head = { x: 0, y: 0, z: 0 };
    this.bodyYaw = 0;
    this.nod = 0;
    this.prevStress = 0;
    this._q = new THREE.Quaternion(); this._q2 = new THREE.Quaternion(); this._q3 = new THREE.Quaternion();
    this._qa = new THREE.Quaternion(); this._qr = new THREE.Quaternion(); this._qf = new THREE.Quaternion(); this._qp = new THREE.Quaternion();
    this._e = new THREE.Euler();
    this._a = new THREE.Vector3(); this._b = new THREE.Vector3(); this._c = new THREE.Vector3();
    this._d = new THREE.Vector3(); this._n = new THREE.Vector3(); this._p = new THREE.Vector3();
    this._t1 = new THREE.Vector3(); this._t2 = new THREE.Vector3();
    this._goalU = new THREE.Vector3(); this._goalF = new THREE.Vector3(); this._goalP = new THREE.Vector3();
    this.buildTargets('relaxed', 0);
  }

  /** Fix the body/head orientation; `auto` restores the conversational look-around. */
  setOrientation(mode) {
    this.orientation = ['three_quarter', 'front', 'auto'].includes(mode) ? mode : 'auto';
  }

  /** Force a pose by name (see POSES), e.g. from the director's gesture cue. */
  setPose(name, holdSeconds = 4) {
    if (!Object.hasOwn(POSES, name)) return;
    this.nextPoseAt = this.t + holdSeconds;
    if (name === this.pose && this.targets) return; // hold, do not re-randomise
    this.prevPose = this.pose;
    this.pose = name;
    this.buildTargets(name, name === 'relaxed' ? 0.03 : 1);
  }

  setGesture(name) {
    this.pendingGesture = Object.hasOwn(GESTURE_POSE, name) ? name : '';
  }

  /** Per-draw variation: each limb direction is nudged and the gesture is scaled, so repeats never look identical. */
  buildTargets(name, variation) {
    const pose = POSES[name];
    const amount = name === 'relaxed' || name === 'wave' ? 1 : 0.85 + Math.random() * 0.25 * variation;
    this.targets = {};
    for (const [side, i] of [['l', 0], ['r', 1]]) {
      const [up, fore, palm] = i === 0 ? pose.left : pose.right;
      const [rUp, rFore] = i === 0 ? POSES.relaxed.left : POSES.relaxed.right;
      const gesturing = up.angleTo(rUp) + fore.angleTo(rFore) > 0.35;
      const u = rUp.clone().lerp(up, amount).normalize();
      const f = rFore.clone().lerp(fore, amount).normalize();
      this.targets[side] = {
        up: jitter(u, 0.07 * variation),
        fore: jitter(f, 0.12 * variation),
        palm: palm ? jitter(palm, 0.16 * variation) : null,
        flex: pose.flex[i] + (Math.random() - 0.5) * 0.04 * variation,
        gesturing,
      };
    }
  }

  pickTalkPose() {
    const pool = TALK_POOL.filter(([n]) => n !== this.pose && n !== this.prevPose);
    let r = Math.random() * pool.reduce((s, [, w]) => s + w, 0);
    for (const [n, w] of pool) if ((r -= w) <= 0) return n;
    return pool[pool.length - 1][0];
  }

  /**
   * @param {number} dt seconds
   * @param {number} t seconds
   * @param {{speaking:boolean, stress:number, jaw:number, gaze:string, armsPreset?:string, headTarget:{x:number,y:number,z:number}, reducedMotion?:boolean}} ctx
   */
  update(dt, t, ctx) {
    this.t = t;
    const k = (rate) => 1 - Math.exp(-rate * dt);
    const motion = ctx.reducedMotion ? 0.30 : 1;
    const gaze = Object.hasOwn(GAZE_TARGETS, ctx.gaze) ? GAZE_TARGETS[ctx.gaze] : GAZE_TARGETS.camera;
    const presetPose = PRESET_POSE[ctx.armsPreset] || 'relaxed';
    const leavingScreen = this.lastGaze === 'screen' && ctx.gaze !== 'screen';
    const finishedSpeaking = this.wasSpeaking && !ctx.speaking;
    const rising = ctx.stress - this.prevStress;
    const onset = ctx.speaking && rising > 0.04;

    // A director cue starts its gesture immediately. While talking, gestures change at phrase accents
    // (a stressed syllable after the minimum hold), not on a fixed clock.
    if (this.pendingGesture !== null) {
      this.gesture = this.pendingGesture;
      this.gestureAt = t;
      this.setPose(GESTURE_POSE[this.gesture] || presetPose, this.gesture === 'welcome_wave' ? 2.0 : 2.6);
      this.pendingGesture = null;
    } else if (this.armsPreset && ctx.armsPreset !== this.armsPreset) {
      this.setPose(presetPose, 2.0);
    } else if (leavingScreen || finishedSpeaking) {
      this.setPose(ctx.speaking && !ctx.reducedMotion ? this.pickTalkPose() : 'relaxed', ctx.speaking ? 1.8 : 0);
    } else if (t >= this.nextPoseAt) {
      if (ctx.speaking && !ctx.reducedMotion) {
        if (onset || t >= this.nextPoseAt + 0.35) this.setPose(this.pickTalkPose(), 1.6 + Math.random() * 2.2);
      } else this.setPose('relaxed', 0);
    }
    this.armsPreset = ctx.armsPreset;
    this.lastGaze = ctx.gaze;
    this.wasSpeaking = ctx.speaking;

    // Eyes lead, then head, then torso; all turn to the same side. A fixed orientation pins the body and head so the
    // operator's chosen angle never flips to the other side, even when a cue points at the screen.
    const orientation = ctx.orientation || this.orientation;
    const fixedYaw = orientation === 'three_quarter' ? 0.28 : orientation === 'front' ? 0 : null;
    const pointing = fixedYaw === null && (ctx.gaze === 'screen' || this.pose === 'pointScreen');
    const yawGoal = fixedYaw !== null
      ? fixedYaw
      : (pointing ? 0.25 : gaze.yaw * 0.35) + Math.sin(t * 0.23) * 0.035;
    this.bodyYaw += (yawGoal * motion - this.bodyYaw) * k(2.4);
    const breath = Math.sin(t * 1.9) * motion;
    const turnBone = this.b.hips || this.b.spine || this.b.chest;
    this.aimEuler(this.b.hips, 0, this.bodyYaw, Math.sin(t * 0.31) * 0.02 * motion);
    this.aimEuler(this.b.spine, breath * 0.008, turnBone === this.b.spine ? this.bodyYaw : 0, Math.sin(t * 0.37) * 0.015 * motion);
    this.aimEuler(this.b.chest, breath * 0.012, turnBone === this.b.chest ? this.bodyYaw : 0, 0);

    // ---- head: preset attitude + look-arounds + nods on stressed syllables + tilt while talking
    if (fixedYaw === null && t > this.look.next) {
      const idle = !ctx.speaking;
      this.look = {
        yaw: (Math.random() - 0.5) * (idle ? 0.20 : 0.12),
        pitch: (Math.random() - 0.5) * (idle ? 0.08 : 0.05),
        next: t + (idle ? 2.5 + Math.random() * 3.5 : 1.2 + Math.random() * 2.0),
      };
    } else if (fixedYaw !== null) {
      this.look.yaw = 0;
      this.look.pitch = 0;
    }
    if (onset) this.nod = Math.min(1, this.nod + rising * 4);
    this.prevStress = ctx.stress;
    this.nod *= Math.exp(-dt * 5);
    const ht = ctx.headTarget || { x: 0, y: 0, z: 0 };
    const cueAge = t - this.gestureAt;
    const cueNod = this.gesture === 'nod_affirmative' && cueAge < 0.7 ? Math.sin(Math.PI * cueAge / 0.7) * 0.18 : 0;
    const listenTilt = this.gesture === 'head_tilt_listen' && cueAge < 2.6 ? 0.12 : 0;
    const goal = {
      x: ht.x * 0.65 + gaze.pitch + this.look.pitch + cueNod + this.nod * 0.09 + (ctx.speaking ? ctx.jaw * 0.045 : 0),
      y: fixedYaw !== null ? fixedYaw * 0.82 + ht.y * 0.45 : gaze.yaw + ht.y * 0.45 + this.look.yaw,
      z: ht.z * 0.55 + listenTilt + (ctx.speaking ? Math.sin(t * 0.9) * 0.035 : Math.cos(t * 0.7) * 0.015),
    };
    for (const a of ['x', 'y', 'z']) this.head[a] += (goal[a] * motion - this.head[a]) * k(6);
    const headYaw = this.head.y - (turnBone ? this.bodyYaw : 0);
    const neckShare = this.b.neck ? 0.35 : 0;
    this.aimEuler(this.b.neck, this.head.x * neckShare, headYaw * neckShare, this.head.z * neckShare);
    this.aimEuler(this.b.head, this.head.x * (1 - neckShare), headYaw * (1 - neckShare), this.head.z * (1 - neckShare));

    // ---- arms
    this.chest.getWorldQuaternion(this.chestDelta).multiply(this.chestRestInv);
    const pose = POSES[this.pose];
    const waveEnvelope = Math.max(0, Math.min(1, cueAge / 0.45, (2.2 - cueAge) / 0.45));
    const wave = pose.wave && !ctx.reducedMotion ? Math.sin(cueAge * 8) * waveEnvelope : 0;
    const beat = onset && !ctx.reducedMotion ? Math.min(0.5, rising) : 0;
    for (const side of ['l', 'r']) {
      this.driveArm(side, dt, t, motion, breath, beat, pose.wave === (side === 'l' ? 'left' : 'right') ? wave : 0, k);
    }
  }

  driveArm(side, dt, t, motion, breath, beat, wave, k) {
    const A = this.arms[side];
    if (!A) return;
    const T = this.targets[side];
    const relaxed = side === 'l' ? POSES.relaxed.left : POSES.relaxed.right;
    const arm = this.b[side + 'Arm'], fore = this.b[side + 'Fore'], hand = this.b[side + 'Hand'];
    const sh = this.b[side + 'Sh'], armTw = this.b[side + 'ArmTw'], foreTw = this.b[side + 'ForeTw'];

    // Goals in the character frame; reduced motion stays close to the relaxed pose.
    const gU = this._goalU.copy(relaxed[0]).lerp(T.up, motion).normalize();
    const gF = this._goalF.copy(relaxed[1]).lerp(T.fore, motion).normalize();
    // Idle life: slow, incommensurate drift, different per arm.
    const [p0, p1, p2, p3] = A.phases;
    const m = motion * (T.gesturing ? 0.7 : 1);
    gU.applyAxisAngle(Z, A.sign * 0.016 * m * (Math.sin(t * 0.53 + p0) + 0.6 * Math.sin(t * 1.31 + p1)));
    gF.applyAxisAngle(X, 0.022 * m * (Math.sin(t * 0.71 + p2) + 0.5 * Math.sin(t * 1.73 + p3)));
    if (wave) gF.applyAxisAngle(Z, A.sign * wave * 0.30).normalize();

    // Proximal leads, distal follows (lower stiffness, a little overshoot).
    stepSpring(A.up, gU, 9.0, 0.9, dt);
    stepSpring(A.fore, gF, 7.2, 0.72, dt);
    if (beat > 0 && T.gesturing) {
      // A speech beat is a quick downward stroke of the forearm that the spring returns.
      const down = this._d.set(0, -1, 0).addScaledVector(A.fore.x, A.fore.x.y);
      if (down.lengthSq() > 1e-6) A.fore.v.addScaledVector(down.normalize(), 2.6 * beat);
      A.flex -= 0.10 * beat;                  // a small wrist flick; the stroke itself is the forearm's
    }

    // ---- clavicle follows the arm: elevation beyond rest lifts it, reaching forward protracts it.
    const cd = this.chestDelta;
    if (sh) {
      const elev = Math.acos(clamp(-A.up.x.y, -1, 1)) - A.restElev;
      const lift = clamp(elev * 0.30, -0.03, 0.32) + breath * 0.006;
      const prot = clamp(Math.max(0, A.up.x.z) * 0.35 + Math.max(0, A.fore.x.z) * 0.05, 0, 0.22);
      const local = this._q.setFromAxisAngle(Z, A.sign * lift).multiply(this._q2.setFromAxisAngle(Y, -A.sign * prot));
      const worldDelta = this._q3.copy(cd).multiply(local).multiply(this._q2.copy(cd).invert());
      const parentQ = sh.parent.getWorldQuaternion(this._qp);
      const world = this._q.copy(worldDelta).multiply(parentQ).multiply(this.rest.get(sh));
      sh.quaternion.copy(parentQ.invert()).multiply(world);
      sh.updateWorldMatrix(false, false);
    }

    // ---- humerus: swing + clamped axial rotation that places the elbow hinge in the bend plane
    const U = this._a.copy(A.up.x).applyQuaternion(cd);
    const F = this._b.copy(A.fore.x).applyQuaternion(cd);
    const parentQ = arm.parent.getWorldQuaternion(this._qp);
    const restWQ = this._qr.copy(parentQ).multiply(this.rest.get(arm));
    const yr = this._c.copy(Y).applyQuaternion(restWQ);
    const swing = this._q.setFromUnitVectors(yr, U);
    const nSw = this._n.copy(A.hingeLocal).applyQuaternion(restWQ).applyQuaternion(swing);
    nSw.addScaledVector(U, -nSw.dot(U)).normalize();
    let phi = 0;
    if (fore) {
      const bend = this._p.crossVectors(U, F);
      const s = bend.length();
      if (s > 1e-5) phi = signedAngle(nSw, bend.divideScalar(s), U, this._t1, this._t2) * smoothstep(0.08, 0.30, s);
    }
    const lim = A.sign > 0 ? HUMERUS_TWIST : [-HUMERUS_TWIST[1], -HUMERUS_TWIST[0]];
    phi = clamp(phi, lim[0], lim[1]);
    A.phi += (phi - A.phi) * k(14);
    const armWQ = this._qa.copy(this._q2.setFromAxisAngle(U, A.phi)).multiply(swing).multiply(restWQ);
    arm.quaternion.copy(this._q3.copy(parentQ).invert()).multiply(armWQ);
    if (armTw) armTw.quaternion.copy(this.rest.get(armTw)).multiply(this._q3.setFromAxisAngle(Y, -A.phi));
    const hinge = nSw.applyAxisAngle(U, A.phi);

    if (fore) {
      // ---- elbow: flexion about the hinge only, in [0, ELBOW_FLEX_MAX]
      const carried = this._qf.copy(armWQ).multiply(this.rest.get(fore));
      const cdir = this._c.copy(Y).applyQuaternion(carried);
      const theta = clamp(signedAngle(cdir, F, hinge, this._t1, this._t2), 0, ELBOW_FLEX_MAX);
      const foreWQ = carried.premultiply(this._q.setFromAxisAngle(hinge, theta));
      fore.quaternion.copy(this._q2.copy(armWQ).invert()).multiply(foreWQ);

      // ---- pronation/supination from the palm target, spread along the forearm by the twist bone
      const axis = this._c.copy(Y).applyQuaternion(foreWQ);
      let rollGoal = 0;
      if (hand) {
        const palm0 = this._d.copy(A.palmLocal).applyQuaternion(this._q3.copy(foreWQ).multiply(this.rest.get(hand)));
        const palmGoal = T.palm
          ? this._goalP.copy(T.palm)
          : this._goalP.copy(palm0).applyQuaternion(this._q.copy(cd).invert()); // natural roll
        stepSpring(A.palm, palmGoal, 7.0, 0.85, dt);
        const P = this._p.copy(A.palm.x).applyQuaternion(cd);
        rollGoal = signedAngle(palm0, P, axis, this._t1, this._t2);
        while (rollGoal - A.roll > Math.PI) rollGoal -= 2 * Math.PI;
        while (rollGoal - A.roll < -Math.PI) rollGoal += 2 * Math.PI;
        rollGoal = clamp(rollGoal * motion, -PRONATION, PRONATION);
      }
      A.roll += (rollGoal - A.roll) * k(12);
      if (foreTw) foreTw.quaternion.copy(this.rest.get(foreTw)).multiply(this._q.setFromAxisAngle(Y, A.roll));
      if (hand) {
        // The wrist only flexes; its roll comes from the forearm, so it never twists by itself.
        A.flex += (T.flex - A.flex) * k(6);
        A.wristZ += (wave * 0.16 - A.wristZ) * k(14);
        hand.quaternion.setFromAxisAngle(Y, A.roll)
          .multiply(this.rest.get(hand))
          .multiply(this._q.setFromEuler(this._e.set(A.flex, 0, A.wristZ)));
      }
    }
    arm.updateWorldMatrix(false, true);

    // Achieved directions (character frame) for callers and tests.
    const inv = this._q.copy(cd).invert();
    this.dirs[side + 'Arm'].copy(Y).transformDirection(arm.matrixWorld).applyQuaternion(inv);
    if (fore) this.dirs[side + 'Fore'].copy(Y).transformDirection(fore.matrixWorld).applyQuaternion(inv);
  }

  /** Rest rotation + a local Euler offset (x = nod, y = turn, z = tilt; bone +Y runs along the bone). */
  aimEuler(bone, x, y, z) {
    if (!bone) return;
    bone.quaternion.copy(this.rest.get(bone)).multiply(this._q.setFromEuler(this._e.set(x, y, z)));
  }
}
