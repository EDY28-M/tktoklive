import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { registerHooks } from 'node:module';
import { test } from 'node:test';
import { Bone, Group, Matrix4, Quaternion, Vector3 } from '../vendor/three/build/three.module.js';

const project = new URL('../../', import.meta.url);
const original = new URL('avatar-pipeline/export/valentina_rigged.glb', project);
const published = process.env.VALENTINA_HAND_CANDIDATE || new URL('web/assets/valentina_rigged.glb', project);
// refine_hands.py later subdivides the hands; the cuff/wrist topology check targets the stage before it.
const beforeHandRefine = process.env.VALENTINA_HAND_CANDIDATE || new URL('avatar-pipeline/export/valentina_rigged_eyes.glb', project);
registerHooks({ resolve: (path, context, next) => next(path === 'three' ? new URL('web/vendor/three/build/three.module.js', project).href : path, context) });
// Gestures are drawn with random variation; a seeded generator keeps this geometric check reproducible.
let seed = Number(process.env.VALENTINA_SEED || 12345) >>> 0;
Math.random = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
const { BodyLanguage } = await import('../js/body-language.js');

function loadBody(path) {
  const glb = readFileSync(path);
  const metaSize = glb.readUInt32LE(12);
  const doc = JSON.parse(glb.subarray(20, 20 + metaSize));
  const node = doc.nodes.find(({ name }) => name === 'Valentina_Body');
  const { attributes, indices } = doc.meshes[node.mesh].primitives[0];
  const { joints, inverseBindMatrices } = doc.skins[node.skin];
  const boneIndices = Object.fromEntries(joints.map((i, index) => [doc.nodes[i].name, index]));
  function accessor(i) {
    const acc = doc.accessors[i];
    const view = doc.bufferViews[acc.bufferView];
    const offset = 28 + metaSize + (view.byteOffset || 0) + (acc.byteOffset || 0);
    return glb.subarray(offset, offset + view.byteLength);
  }
  return { doc, attributes, indices, boneIndices, inverseBindMatrices, accessor };
}

const tuple = (buffer, index, width) => Array.from({ length: width }, (_, k) => buffer.readFloatLE(4 * (index * width + k)));
const xyz = (buffer, index) => new Vector3().fromArray(tuple(buffer, index, 3));
const inverse = (g, index) => new Matrix4().fromArray(tuple(g.accessor(g.inverseBindMatrices), index, 16));

test('provisional wrist/cuff geometry is shorter without moving unaffected joints, topology or UVs', () => {
  const base = loadBody(original);
  const fixed = loadBody(beforeHandRefine);
  for (const [name, index] of Object.entries(base.attributes)) {
    if (!['POSITION', 'NORMAL', 'JOINTS_0', 'WEIGHTS_0'].includes(name)) {
      assert.deepEqual(base.accessor(index), fixed.accessor(fixed.attributes[name]), name);
    }
  }
  assert.deepEqual(base.accessor(base.indices), fixed.accessor(fixed.indices));
  const p = base.accessor(base.attributes.POSITION);
  const q = fixed.accessor(fixed.attributes.POSITION);
  const normals = fixed.accessor(fixed.attributes.NORMAL);
  const baseJoints = base.accessor(base.attributes.JOINTS_0);
  const baseWeights = base.accessor(base.attributes.WEIGHTS_0);
  const fixedJoints = fixed.accessor(fixed.attributes.JOINTS_0);
  const fixedWeights = fixed.accessor(fixed.attributes.WEIGHTS_0);

  for (const name of Object.keys(base.boneIndices)) {
    // fix_arm_skinning.py later moves the elbow (Arm/ForeArm binds) and adds twist bones.
    if (!/(Arm|Hand)$/.test(name)) assert.deepEqual(inverse(base, base.boneIndices[name]).elements, inverse(fixed, fixed.boneIndices[name]).elements);
  }

  let changedVertices = 0;
  for (const side of ['Left', 'Right']) {
    const fore = base.boneIndices[`mixamorig${side}ForeArm`];
    const hand = base.boneIndices[`mixamorig${side}Hand`];
    const foreWorld = inverse(base, fore).invert();
    const axis = new Vector3().setFromMatrixColumn(foreWorld, 1).normalize();
    const oldWrist = new Vector3().setFromMatrixPosition(inverse(base, hand).invert());
    const fixedWrist = new Vector3().setFromMatrixPosition(inverse(fixed, hand).invert());
    const cuff = oldWrist.clone().addScaledVector(axis, -.112);
    assert.ok(fixedWrist.clone().sub(oldWrist).dot(axis) < -.07);
    const boundNode = fixed.doc.nodes.find(({ name }) => name === `mixamorig${side}Hand`);
    const fixedForeWorld = inverse(fixed, fixed.boneIndices[`mixamorig${side}ForeArm`]).invert();
    assert.ok(new Vector3(...boundNode.translation).applyMatrix4(fixedForeWorld).distanceTo(fixedWrist) < 1e-5);
    let beforeTip = 0;
    let afterTip = 0;

    for (let i = 0; i < p.length / 12; i++) {
      const originalPosition = xyz(p, i);
      const baseTransformed = originalPosition.clone().sub(cuff).dot(axis);
      const updated = xyz(q, i);
      const originalWeights = tuple(baseWeights, i, 4);
      const newWeights = tuple(fixedWeights, i, 4);
      const pairWeight = originalWeights.reduce((sum, w, k) => sum + ([hand, fore].includes(baseJoints[i * 4 + k]) ? w : 0), 0);
      const arm = originalPosition.x * (side === 'Left' ? 1 : -1) > .23 && pairWeight > .45;
      if (arm) {
        beforeTip = Math.max(beforeTip, baseTransformed);
        afterTip = Math.max(afterTip, updated.clone().sub(cuff).dot(axis));
        if (baseTransformed <= 0) assert.deepEqual(originalPosition, updated);
        else {
          changedVertices++;
          assert.ok(Math.abs(xyz(normals, i).length() - 1) < 1e-5);
        }
      }
      if (side === 'Right') {
        assert.ok(Math.abs(newWeights.reduce((a, b) => a + b) - 1) < 2e-6);
        const armChain = ['Left', 'Right'].flatMap((s) => ['Arm', 'ForeArm', 'Hand'].map((b) => base.boneIndices[`mixamorig${s}${b}`]));
        const touchesArm = originalWeights.some((w, k) => w > 0 && armChain.includes(baseJoints[i * 4 + k]));
        if (Math.abs(originalPosition.x) <= .23 && !touchesArm) {
          assert.deepEqual(fixedJoints.subarray(4 * i, 4 * i + 4), baseJoints.subarray(4 * i, 4 * i + 4));
          assert.deepEqual(newWeights, originalWeights);
        }
      }
    }
    assert.ok(beforeTip > .21 && afterTip > .11 && afterTip < beforeTip * .61);
  }
  assert.ok(changedVertices > 1500 && changedVertices < 2500);
});

test('skinned cuff and wrist resist stretching while waving, explaining and pointing', () => {
  const g = loadBody(published);
  const root = new Group();
  const nodes = g.doc.nodes.map(({ name, translation, rotation, scale }) => {
    const node = name.startsWith('mixamorig') ? new Bone() : new Group();
    node.name = name;
    if (translation) node.position.fromArray(translation);
    if (rotation) node.quaternion.fromArray(rotation);
    if (scale) node.scale.fromArray(scale);
    return node;
  });
  g.doc.nodes.forEach(({ children }, i) => children?.forEach((child) => nodes[i].add(nodes[child])));
  root.add(...g.doc.scenes[g.doc.scene].nodes.map((i) => nodes[i]));
  const body = new BodyLanguage(root);
  const bones = Object.keys(g.boneIndices).map((name) => root.getObjectByName(name));
  const bind = bones.map((_, i) => inverse(g, i));
  const p = g.accessor(g.attributes.POSITION), j = g.accessor(g.attributes.JOINTS_0);
  const w = g.accessor(g.attributes.WEIGHTS_0), triangles = g.accessor(g.indices);
  const positions = Array.from({ length: p.length / 12 }, (_, i) => xyz(p, i));
  const wristBands = ['Left', 'Right'].map((side) => {
    const matrix = bind[g.boneIndices[`mixamorig${side}Hand`]].clone().invert();
    const wrist = new Vector3().setFromMatrixPosition(matrix);
    const axis = new Vector3().setFromMatrixColumn(bind[g.boneIndices[`mixamorig${side}ForeArm`]].clone().invert(), 1).normalize();
    return positions.map((position) => position.x * (side === 'Left' ? 1 : -1) > .23
      ? position.clone().sub(wrist).dot(axis) : Infinity);
  });
  const edges = new Map();
  const wide = g.doc.accessors[g.indices].componentType === 5125;
  const step = wide ? 12 : 6;
  for (let offset = 0; offset < triangles.length; offset += step) {
    const vertices = [0, 1, 2].map((k) => (wide ? triangles.readUInt32LE(offset + 4 * k) : triangles.readUInt16LE(offset + 2 * k)));
    for (let k = 0; k < 3; k++) {
      const [a, b] = [vertices[k], vertices[(k + 1) % 3]].sort((x, y) => x - y);
      const length = positions[a].distanceTo(positions[b]);
      if (length < .001 || !wristBands.some((band) => [a, b].every((i) => band[i] > -.038 && band[i] < .030))) continue;
      edges.set(`${a}:${b}`, [a, b, length]);
    }
  }
  assert.ok(edges.size > 350, 'must sample both wrists');
  let frame = 0;
  for (const gesture of ['welcome_wave', 'open_hand_explain', 'point_to_screen']) {
    body.setGesture(gesture);
    for (let i = 0; i < 62; i++, frame++) {
      body.update(1 / 60, frame / 60, { speaking: true, stress: .65, jaw: .5, gaze: gesture === 'point_to_screen' ? 'screen' : 'camera' });
      if (i % 6 !== 5) continue;
      root.updateMatrixWorld(true);
      // Dual-quaternion skinning, exactly as web/js/dq-skinning.js does on the GPU.
      const skin = bones.map((bone, k) => {
        const m = new Matrix4().multiplyMatrices(bone.matrixWorld, bind[k]);
        const q = new Quaternion().setFromRotationMatrix(m);
        const t = new Vector3().setFromMatrixPosition(m);
        const d = new Quaternion(
          0.5 * (t.x * q.w + t.y * q.z - t.z * q.y), 0.5 * (-t.x * q.z + t.y * q.w + t.z * q.x),
          0.5 * (t.x * q.y - t.y * q.x + t.z * q.w), -0.5 * (t.x * q.x + t.y * q.y + t.z * q.z));
        return { q, d };
      });
      const cache = new Map();
      function posed(index) {
        if (!cache.has(index)) {
          const real = [0, 0, 0, 0], dual = [0, 0, 0, 0];
          const q0 = skin[j[4 * index]].q;
          for (let slot = 0; slot < 4; slot++) {
            const offset = 4 * index + slot, weight = w.readFloatLE(4 * offset);
            if (!weight) continue;
            const { q, d } = skin[j[offset]];
            const s = weight * Math.sign(q.dot(q0) + 1e-6);
            [q.x, q.y, q.z, q.w].forEach((v, k) => { real[k] += s * v; });
            [d.x, d.y, d.z, d.w].forEach((v, k) => { dual[k] += s * v; });
          }
          const len = Math.hypot(...real);
          const r = new Quaternion(...real.map((v) => v / len));
          const [dx, dy, dz, dw] = dual.map((v) => v / len);
          const rv = new Vector3(r.x, r.y, r.z), dv = new Vector3(dx, dy, dz);
          const translation = dv.clone().multiplyScalar(r.w).addScaledVector(rv, -dw).add(rv.clone().cross(dv)).multiplyScalar(2);
          cache.set(index, positions[index].clone().applyQuaternion(r).add(translation));
        }
        return cache.get(index);
      }
      for (const [a, b, length] of edges.values()) {
        const stretch = posed(a).distanceTo(posed(b)) / length;
        assert.ok(stretch > .80 && stretch < 1.25, `${gesture} edge ${a}:${b} ratio ${stretch.toFixed(3)}`);
      }
    }
  }
});
