import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const glb = readFileSync(process.env.VALENTINA_FACE_CANDIDATE || new URL('../assets/valentina_rigged.glb', import.meta.url));
const size = glb.readUInt32LE(12);
const doc = JSON.parse(glb.subarray(20, 20 + size));
const offset = (part) => 28 + size + (doc.bufferViews[part.bufferView].byteOffset || 0) + (part.byteOffset || 0);

function position(index, vertex) {
  const accessor = doc.accessors[index];
  let address = accessor.bufferView === undefined ? null : offset(accessor) + 12 * vertex;
  const sparse = accessor.sparse;
  if (sparse) {
    const bytes = { 5121: 1, 5123: 2, 5125: 4 }[sparse.indices.componentType];
    const base = offset(sparse.indices);
    let lo = 0, hi = sparse.count;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const id = glb.readUIntLE(base + mid * bytes, bytes);
      if (id === vertex) { address = offset(sparse.values) + 12 * mid; break; }
      if (id < vertex) lo = mid + 1;
      else hi = mid;
    }
  }
  return address === null ? [0, 0, 0] : [0, 4, 8].map((i) => glb.readFloatLE(address + i));
}

test('the rounded O has a narrower opening than A without sacrificing the consonant seal', () => {
  const mesh = doc.meshes[doc.nodes.find((node) => node.name === 'Valentina_Face').mesh];
  const primitive = mesh.primitives[0];
  const at = (vertex, weights) => {
    const p = position(primitive.attributes.POSITION, vertex);
    for (const [name, weight] of Object.entries(weights)) {
      const target = primitive.targets[mesh.extras.targetNames.indexOf(name)];
      position(target.POSITION, vertex).forEach((delta, axis) => { p[axis] += delta * weight; });
    }
    return p;
  };
  // Center and corners of the original welded lip rim, in the unchanged exported vertex order.
  const upper = [13834, 13842, 13821, 13833, 13848];
  const lower = [13823, 13824, 13819, 10644, 13811];
  const centerY = (vertices, weights) => vertices.reduce((sum, vertex) => sum + at(vertex, weights)[1], 0) / vertices.length;
  const gap = (weights) => centerY(upper, weights) - centerY(lower, weights);
  const width = (weights) => at(9887, weights)[0] - at(3089, weights)[0];
  const seal = { mouthClose: .85, mouthPressLeft: .65, mouthPressRight: .65 };
  const a = { jawOpen: .59 * .53, mouthFunnel: .13 * .64, mouthLowerDownLeft: .22 * .21, mouthLowerDownRight: .22 * .21 };
  const o = { jawOpen: .38 * .53, mouthFunnel: .48 * .64, mouthPucker: .33 };
  assert.ok(gap(seal) <= 0 && gap(seal) > -.001, 'the lip rails must meet without a large overlap');
  assert.ok(gap(a) > .0062 && gap(o) - gap(a) > .0012, 'A and O must have distinct vertical openings');
  assert.ok(width(o) < width(a) * .73, 'O must visibly round inward rather than looking like A');
});

test('the actual eye overlays close bilaterally while separate irises keep their size under gaze', () => {
  const meshNamed = (name) => {
    const node = doc.nodes.find((node) => node.name === name);
    assert.ok(node, `${name} is a separate mesh`);
    const mesh = doc.meshes[node.mesh];
    return { node, names: mesh.extras.targetNames, primitive: mesh.primitives[0] };
  };
  const at = ({ primitive, names }, vertex, name) => {
    const base = position(primitive.attributes.POSITION, vertex);
    const delta = position(primitive.targets[names.indexOf(name)].POSITION, vertex);
    return base.map((value, axis) => value + delta[axis]);
  };
  const head = doc.nodes.find(({ name }) => name === 'mixamorigHead');
  for (const side of ['Left', 'Right']) {
    const lid = meshNamed(`Eyelids ${side}`);
    const lash = meshNamed(`Upper eyelashes ${side}`);
    const iris = meshNamed(`Iris ${side}`);
    assert.equal(lid.node.extras.blinkControlsAperture, side);
    assert.equal(lash.node.extras.blinkControlsAperture, side);
    assert.ok(!iris.node.extras?.blinkControlsAperture);
    for (const layer of [lid, lash, iris]) {
      assert.ok(head.children.includes(doc.nodes.indexOf(layer.node)), 'eye elements remain fixed to the head');
      assert.ok(layer.names.length <= 6, 'eye elements have only local morph channels');
      assert.ok(layer.primitive.targets.every((target) => target.POSITION !== undefined && target.NORMAL !== undefined));
    }
    assert.ok(!iris.names.some((name) => !name.startsWith('eyeLook')), 'blinking and emoting cannot deform the iris');
    for (const i of [16, 24, 32]) {
      // The first 96 vertices outline the aperture; mirrored samples share the same X.
      const upper = at(lid, i, `eyeBlink${side}`);
      const lower = at(lid, 96 - i, `eyeBlink${side}`);
      assert.ok(upper[1] < lower[1] - .0005, `closed ${side} lid halves overlap`);
      const wideUpper = at(lid, i, `eyeWide${side}`);
      assert.ok(wideUpper[1] > lower[1] + .007, `surprise ${side} aperture remains available when open`);
    }
    const ids = [15 * 64, 15 * 64 + 32];
    const widthAt = (target) => at(iris, ids[0], target)[0] - at(iris, ids[1], target)[0];
    const width = position(iris.primitive.attributes.POSITION, ids[0])[0] - position(iris.primitive.attributes.POSITION, ids[1])[0];
    for (const name of iris.names) assert.ok(Math.abs(widthAt(name) - width) < 1e-6);
  }
});
