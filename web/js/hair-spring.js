// Spring-bone hair physics for Valentina (no VRM extension needed).
// Chains come from avatar-pipeline/hair_chains.json (generated from the Blender rig); every bone's local +Y points
// along the bone (child.position = (0, length, 0)), which is how the glTF exporter writes Blender bones.
//
// Algorithm = three-vrm / UniVRM spring bones, one point mass per bone tail:
//   next = cur + (cur - prev) * (1 - drag) + restDirWorld * stiffness * dt + gravity * dt ; then re-project to bone length.
// Runs on the main thread in <0.1 ms for ~16 bones; call update(dt) once per frame AFTER animation/pose is applied.
import * as THREE from 'three';

const _q = new THREE.Quaternion();
const _v = new THREE.Vector3();
const _w = new THREE.Vector3();
const _m = new THREE.Matrix4();

export class HairSpring {
  /**
   * @param {THREE.Object3D} root skeleton root (the loaded glTF scene)
   * @param {{chains: Record<string, {bones: string[], lengths: number[], stiffness: number, drag: number, gravity: number, radius: number}>}} config
   * @param {{colliders?: {center: THREE.Vector3, radius: number, parent?: THREE.Object3D}[]}} [opts]
   */
  constructor(root, config, opts = {}) {
    this.chains = [];
    this.gravityDir = new THREE.Vector3(0, -1, 0);
    this.external = new THREE.Vector3(); // wind etc., world space, m/s^2
    this.colliders = opts.colliders ?? [];
    root.updateWorldMatrix(true, true);
    for (const [name, c] of Object.entries(config.chains)) {
      const bones = c.bones.map((b) => root.getObjectByName(b)).filter(Boolean);
      if (bones.length !== c.bones.length) {
        console.warn(`[HairSpring] chain ${name}: missing bones, skipped`);
        continue;
      }
      const joints = bones.map((bone, i) => {
        const length = c.lengths[i];
        const tail = new THREE.Vector3(0, length, 0);
        const world = bone.localToWorld(tail.clone());
        return {
          bone, length, rest: tail.clone(), // local rest tail offset (+Y)
          restQuat: bone.quaternion.clone(),
          cur: world.clone(), prev: world.clone(),
        };
      });
      this.chains.push({ name, ...c, joints });
    }
  }

  /** Reset every tail to the current animated pose (call after teleporting / loading). */
  reset() {
    for (const ch of this.chains) {
      for (const j of ch.joints) {
        j.bone.updateWorldMatrix(true, false);
        j.cur.copy(j.rest).applyMatrix4(j.bone.matrixWorld);
        j.prev.copy(j.cur);
      }
    }
  }

  update(dt) {
    dt = Math.min(dt, 1 / 20); // clamp so a stalled tab does not explode the chain
    if (dt <= 0) return;
    for (const ch of this.chains) {
      const g = this.gravityDir.clone().multiplyScalar(ch.gravity * dt);
      const ext = this.external.clone().multiplyScalar(dt);
      for (const j of ch.joints) {
        const bone = j.bone;
        // restore the animated local rotation, so the parent's simulated motion is inherited but ours is recomputed
        bone.quaternion.copy(j.restQuat);
        bone.updateWorldMatrix(true, false);
        const head = _v.setFromMatrixPosition(bone.matrixWorld).clone();
        const restTail = j.rest.clone().applyMatrix4(bone.matrixWorld); // where the tail sits if this bone follows its parent
        const restDir = restTail.clone().sub(head).normalize();

        const inertia = j.cur.clone().sub(j.prev).multiplyScalar(1 - ch.drag);
        const next = j.cur.clone().add(inertia).addScaledVector(restDir, ch.stiffness * dt).add(g).add(ext);

        // keep the bone length
        let dir = next.clone().sub(head);
        if (dir.lengthSq() < 1e-12) dir = restDir.clone();
        next.copy(head).addScaledVector(dir.normalize(), j.length);

        // colliders (spheres in world space)
        for (const col of this.colliders) {
          const c = col.parent ? col.parent.localToWorld(col.center.clone()) : col.center;
          const r = col.radius + ch.radius;
          const d = next.clone().sub(c);
          const dist = d.length();
          if (dist < r && dist > 1e-8) {
            next.copy(c).addScaledVector(d.divideScalar(dist), r);
            next.copy(head).addScaledVector(next.clone().sub(head).normalize(), j.length);
          }
        }

        j.prev.copy(j.cur); j.cur.copy(next);

        // rotate the bone so local +Y points at `next`
        bone.updateWorldMatrix(true, false);
        _m.copy(bone.matrixWorld).invert();
        _w.copy(next).applyMatrix4(_m).normalize();          // desired direction in the bone's current frame
        _q.setFromUnitVectors(j.rest.clone().normalize(), _w); // rotate rest axis -> desired
        bone.quaternion.multiply(_q);
        bone.updateWorldMatrix(false, false);
      }
    }
  }
}

export async function loadHairSpring(root, url = '/assets/hair_chains.json', opts) {
  const config = await (await fetch(url)).json();
  return new HairSpring(root, config, opts);
}
