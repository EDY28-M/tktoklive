// Dual-quaternion skinning for three.js materials (r187 shader chunks).
//
// Linear blend skinning averages bone MATRICES, so a vertex shared by two bones that differ by a twist or a strong
// bend is pulled toward the bone axis: elbows pinch, forearms collapse when they pronate ("candy wrapper").
// Blending unit dual quaternions instead keeps the rigid part rigid, so volume is preserved across joints.
// Only the skinning chunks of the patched materials change; everything stays behind USE_SKINNING.

const DQ_PARS = /* glsl */ `
vec4 dqRotation(mat4 m) {
  vec3 c0 = normalize(m[0].xyz), c1 = normalize(m[1].xyz), c2 = normalize(m[2].xyz);
  float tr = c0.x + c1.y + c2.z;
  vec4 q;
  if (tr > 0.0) {
    float s = sqrt(tr + 1.0) * 2.0;
    q = vec4((c1.z - c2.y) / s, (c2.x - c0.z) / s, (c0.y - c1.x) / s, 0.25 * s);
  } else if (c0.x > c1.y && c0.x > c2.z) {
    float s = sqrt(1.0 + c0.x - c1.y - c2.z) * 2.0;
    q = vec4(0.25 * s, (c1.x + c0.y) / s, (c2.x + c0.z) / s, (c1.z - c2.y) / s);
  } else if (c1.y > c2.z) {
    float s = sqrt(1.0 + c1.y - c0.x - c2.z) * 2.0;
    q = vec4((c1.x + c0.y) / s, 0.25 * s, (c2.y + c1.z) / s, (c2.x - c0.z) / s);
  } else {
    float s = sqrt(1.0 + c2.z - c0.x - c1.y) * 2.0;
    q = vec4((c2.x + c0.z) / s, (c2.y + c1.z) / s, 0.25 * s, (c0.y - c1.x) / s);
  }
  return normalize(q);
}
vec4 dqDual(vec4 q, vec3 t) {
  return 0.5 * vec4(
     t.x * q.w + t.y * q.z - t.z * q.y,
    -t.x * q.z + t.y * q.w + t.z * q.x,
     t.x * q.y - t.y * q.x + t.z * q.w,
    -t.x * q.x - t.y * q.y - t.z * q.z);
}
vec3 dqRotate(vec4 r, vec3 v) {
  return v + 2.0 * cross(r.xyz, cross(r.xyz, v) + r.w * v);
}
`;

const DQ_BLEND = /* glsl */ `
#ifdef USE_SKINNING
  vec4 dqR0 = dqRotation(boneMatX), dqR1 = dqRotation(boneMatY), dqR2 = dqRotation(boneMatZ), dqR3 = dqRotation(boneMatW);
  // keep every rotation in the same hemisphere as the dominant one (shortest path)
  float dqW1 = skinWeight.y * sign(dot(dqR0, dqR1) + 1e-6);
  float dqW2 = skinWeight.z * sign(dot(dqR0, dqR2) + 1e-6);
  float dqW3 = skinWeight.w * sign(dot(dqR0, dqR3) + 1e-6);
  vec4 dqReal = skinWeight.x * dqR0 + dqW1 * dqR1 + dqW2 * dqR2 + dqW3 * dqR3;
  vec4 dqDualPart = skinWeight.x * dqDual(dqR0, boneMatX[3].xyz) + dqW1 * dqDual(dqR1, boneMatY[3].xyz)
                  + dqW2 * dqDual(dqR2, boneMatZ[3].xyz) + dqW3 * dqDual(dqR3, boneMatW[3].xyz);
  float dqLen = length(dqReal);
  dqReal /= dqLen;
  dqDualPart /= dqLen;
  vec3 dqTranslation = 2.0 * (dqReal.w * dqDualPart.xyz - dqDualPart.w * dqReal.xyz + cross(dqReal.xyz, dqDualPart.xyz));
#endif
`;

const DQ_NORMAL = /* glsl */ `
#ifdef USE_SKINNING
  objectNormal = mat3(bindMatrixInverse) * dqRotate(dqReal, mat3(bindMatrix) * objectNormal);
  #ifdef USE_TANGENT
    objectTangent = mat3(bindMatrixInverse) * dqRotate(dqReal, mat3(bindMatrix) * objectTangent);
  #endif
#endif
`;

const DQ_POSITION = /* glsl */ `
#ifdef USE_SKINNING
  vec3 dqBound = (bindMatrix * vec4(transformed, 1.0)).xyz;
  transformed = (bindMatrixInverse * vec4(dqRotate(dqReal, dqBound) + dqTranslation, 1.0)).xyz;
#endif
`;

function patch(material) {
  if (material.userData.dqSkinning) return;
  material.userData.dqSkinning = true;
  const previous = material.onBeforeCompile;
  material.onBeforeCompile = (shader, renderer) => {
    previous?.call(material, shader, renderer);
    const vs = shader.vertexShader;
    if (!vs.includes('#include <skinbase_vertex>') || !vs.includes('#include <skinning_vertex>')) return;
    shader.vertexShader = vs
      .replace('#include <skinning_pars_vertex>', `#include <skinning_pars_vertex>\n#ifdef USE_SKINNING\n${DQ_PARS}\n#endif`)
      .replace('#include <skinbase_vertex>', `#include <skinbase_vertex>\n${DQ_BLEND}`)
      .replace('#include <skinnormal_vertex>', DQ_NORMAL)
      .replace('#include <skinning_vertex>', DQ_POSITION);
  };
  const key = material.customProgramCacheKey?.bind(material);
  material.customProgramCacheKey = () => `${key ? key() : ''}|dq-skinning`;
  material.needsUpdate = true;
}

/** Switch every skinned mesh under `root` to dual-quaternion skinning. Returns the number of meshes patched. */
export function enableDualQuaternionSkinning(root) {
  let count = 0;
  root.traverse((obj) => {
    if (!obj.isSkinnedMesh) return;
    for (const material of Array.isArray(obj.material) ? obj.material : [obj.material]) if (material) patch(material);
    count++;
  });
  return count;
}
