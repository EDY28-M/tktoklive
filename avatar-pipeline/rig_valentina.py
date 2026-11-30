"""
Humanoid + hair rig for Valentina (bust: head, neck, torso, arms, hands; no legs, the mesh ends at the hips).

Run inside Blender AFTER arkit_face_keys.py, with the five parts applied to world space (identity transforms):
  exec(open("avatar-pipeline/rig_valentina.py").read())

Skeleton (Mixamo names, so Mixamo clips retarget by name; no finger bones, a single hand bone):
  mixamorigHips > Spine > Spine1 > Spine2 > Neck > Head
  Spine2 > LeftShoulder > LeftArm > LeftForeArm > LeftHand   (and Right)
Hair bones (parented to Head; spring-simulated at runtime, see hair_chains.json):
  Hair_Pony_0..6, Hair_SideL_0..4, Hair_SideR_0..4
Face expressions stay on shape keys (52 ARKit); the jaw is a shape key too, so there is no jaw bone.

Weights are computed here (capsule-distance falloff + graph smoothing) instead of Blender's bone heat: the parts are
open, non-manifold meshes and heat weighting fails on them.
World space: +X = character's LEFT, the character faces -Y, +Z is up.
"""
import json
import bpy
import numpy as np

PARTS = ("Valentina_Body", "Valentina_Face", "Valentina_Mouth", "Valentina_Glasses", "Valentina_Hair")
P_ = "mixamorig"

# (name, head, tail, parent)
BODY_BONES = [
    ("Hips",     (0, -0.070, 0.140), (0, -0.070, 0.220), None),
    ("Spine",    (0, -0.070, 0.220), (0, -0.070, 0.330), "Hips"),
    ("Spine1",   (0, -0.070, 0.330), (0, -0.070, 0.430), "Spine"),
    ("Spine2",   (0, -0.070, 0.430), (0, -0.065, 0.500), "Spine1"),
    ("Neck",     (0, -0.065, 0.500), (0, -0.050, 0.550), "Spine2"),
    ("Head",     (0, -0.050, 0.550), (0, -0.040, 0.780), "Neck"),
]
ARM = [  # per side, sx = +1 (character left) / -1
    ("Shoulder", (0.020, -0.060, 0.480), (0.145, -0.045, 0.425), "Spine2"),
    ("Arm",      (0.145, -0.045, 0.425), (0.268, -0.030, 0.240), "Shoulder"),
    ("ForeArm",  (0.268, -0.030, 0.240), (0.340, -0.067, 0.095), "Arm"),
    ("Hand",     (0.340, -0.067, 0.095), (0.395, -0.070, 0.000), "ForeArm"),
]
PONY = [(0, 0.100, 0.780), (0, 0.125, 0.710), (0, 0.135, 0.630), (0, 0.140, 0.545), (0, 0.148, 0.460), (0, 0.155, 0.385), (0, 0.160, 0.310)]
SIDE = [(0.092, 0.000, 0.700), (0.095, 0.020, 0.620), (0.120, 0.060, 0.540), (0.140, 0.090, 0.465), (0.150, 0.110, 0.385)]


def bone_table():
    rows = []
    for n, h, t, par in BODY_BONES:
        rows.append((P_ + n, h, t, (P_ + par) if par else None, "body"))
    for side, sx in (("Left", 1), ("Right", -1)):
        for n, h, t, par in ARM:
            hh = (h[0] * sx, h[1], h[2]); tt = (t[0] * sx, t[1], t[2])
            parent = (P_ + side + par) if par in ("Shoulder", "Arm", "ForeArm") else P_ + par
            rows.append((P_ + side + n, hh, tt, parent, "body"))
    for i in range(len(PONY) - 1):
        rows.append((f"Hair_Pony_{i}", PONY[i], PONY[i + 1], P_ + "Head" if i == 0 else f"Hair_Pony_{i-1}", "hair"))
    for side, sx in (("L", 1), ("R", -1)):
        for i in range(len(SIDE) - 1):
            a = (SIDE[i][0] * sx, SIDE[i][1], SIDE[i][2]); b = (SIDE[i + 1][0] * sx, SIDE[i + 1][1], SIDE[i + 1][2])
            rows.append((f"Hair_Side{side}_{i}", a, b, P_ + "Head" if i == 0 else f"Hair_Side{side}_{i-1}", "hair"))
    return rows


def build_armature(name="Valentina_Rig"):
    old = bpy.data.objects.get(name)
    if old:
        d = old.data; bpy.data.objects.remove(old, do_unlink=True)
        if d.users == 0: bpy.data.armatures.remove(d)
    arm = bpy.data.armatures.new(name); obj = bpy.data.objects.new(name, arm)
    bpy.context.scene.collection.objects.link(obj)
    bpy.ops.object.select_all(action='DESELECT'); obj.select_set(True); bpy.context.view_layer.objects.active = obj
    bpy.ops.object.mode_set(mode='EDIT')
    eb = {}
    rows = bone_table()
    for n, h, t, par, kind in rows:
        b = arm.edit_bones.new(n); b.head = h; b.tail = t; eb[n] = b
    for n, h, t, par, kind in rows:
        if par: eb[n].parent = eb[par]; eb[n].use_connect = np.allclose(eb[par].tail, eb[n].head, atol=1e-6)
    bpy.ops.object.mode_set(mode='OBJECT')
    arm.display_type = 'OCTAHEDRAL'; obj.show_in_front = True
    return obj, rows


def seg_dist(P, a, b):
    ab = b - a; t = np.clip(((P - a) @ ab) / max(ab @ ab, 1e-12), 0, 1)
    q = a + t[:, None] * ab
    return np.linalg.norm(P - q, axis=1), t


def smooth_graph(me, W, iters, keep=None):
    ed = np.empty(len(me.edges) * 2, dtype=np.int32); me.edges.foreach_get("vertices", ed); ed = ed.reshape(-1, 2)
    n = len(me.vertices)
    for _ in range(iters):
        acc = np.zeros_like(W); cnt = np.zeros(n)
        np.add.at(acc, ed[:, 0], W[ed[:, 1]]); np.add.at(acc, ed[:, 1], W[ed[:, 0]])
        np.add.at(cnt, ed[:, 0], 1); np.add.at(cnt, ed[:, 1], 1)
        avg = (W + acc) / (1 + cnt)[:, None]
        W = avg if keep is None else np.where(keep[:, None], W, avg)
    return W


def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1); return t * t * (3 - 2 * t)


def world_pts(o):
    me = o.data; n = len(me.vertices)
    co = np.empty(n * 3, dtype=np.float32); me.vertices.foreach_get("co", co)
    M = np.array(o.matrix_world.to_3x3()); T = np.array(o.matrix_world.translation)
    return co.reshape(-1, 3).astype(np.float64) @ M.T + T


def limit_normalize(W, k=4):
    out = np.zeros_like(W)
    idx = np.argsort(-W, axis=1)[:, :k]
    rows = np.arange(len(W))[:, None]
    out[rows, idx] = W[rows, idx]
    s = out.sum(1, keepdims=True); s[s == 0] = 1
    return out / s


def write_groups(o, names, W, thresh=0.004):
    for g in list(o.vertex_groups): o.vertex_groups.remove(g)
    for j, nm in enumerate(names):
        col = W[:, j]
        nz = np.nonzero(col > thresh)[0]
        if len(nz) == 0: continue
        vg = o.vertex_groups.new(name=nm)
        for i in nz: vg.add([int(i)], float(col[i]), 'REPLACE')


def neck_blend(z):
    """Shared by Body and Face so the neck seam keeps closing: weights (spine2, neck, head) as a function of height."""
    head = smoothstep(0.530, 0.585, z)
    spine = 1.0 - smoothstep(0.470, 0.525, z)
    neck = np.clip(1.0 - head - spine, 0, 1)
    s = head + spine + neck; return spine / s, neck / s, head / s


def body_weights(o, rows):
    P = world_pts(o); me = o.data
    names = [r[0] for r in rows if r[4] == "body"]
    segs = {r[0]: (np.array(r[1]), np.array(r[2])) for r in rows if r[4] == "body"}
    D = np.stack([seg_dist(P, *segs[n])[0] for n in names], axis=1)
    W = 1.0 / (D + 0.004) ** 3
    # arm bones must not leak into the torso: far from the arm line -> zero (soft)
    for j, n in enumerate(names):
        if any(k in n for k in ("Arm", "Hand")) and "Shoulder" not in n:
            W[:, j] *= smoothstep(0.075, 0.03, D[:, j])
        if "Shoulder" in n:
            W[:, j] *= smoothstep(0.11, 0.04, D[:, j])
    # neck tube: same height blend as the face
    ax = np.hypot(P[:, 0], P[:, 1] + 0.055)
    tube = (ax < 0.052) & (P[:, 2] > 0.46)
    sp, nk, hd = neck_blend(P[:, 2])
    ji = {n: i for i, n in enumerate(names)}
    Wn = np.zeros_like(W)
    Wn[:, ji[P_ + "Spine2"]] = sp; Wn[:, ji[P_ + "Neck"]] = nk; Wn[:, ji[P_ + "Head"]] = hd
    Wn *= W.sum(1, keepdims=True)
    W = np.where(tube[:, None], Wn, W)
    W = W / W.sum(1, keepdims=True)
    W = smooth_graph(me, W, 6)
    W = limit_normalize(W, 4)
    return names, W


def face_weights(o, rows):
    P = world_pts(o)
    names = [P_ + "Spine2", P_ + "Neck", P_ + "Head"]
    sp, nk, hd = neck_blend(P[:, 2])
    W = np.stack([sp, nk, hd], axis=1)
    return names, W


def rigid_weights(o, bone):
    n = len(o.data.vertices); return [bone], np.ones((n, 1))


def hair_weights(o, rows):
    P = world_pts(o); me = o.data
    hair = [r for r in rows if r[4] == "hair"]
    names = [P_ + "Head"] + [r[0] for r in hair]
    D = np.zeros((len(P), len(names)))
    # Head: distance to the skull ball (hair hugging the head belongs to the head)
    hc = np.array([0.0, -0.035, 0.675])
    D[:, 0] = np.maximum(np.linalg.norm((P - hc) * np.array([1.0, 0.85, 1.0]), axis=1) - 0.100, 0.0)
    for j, r in enumerate(hair, start=1):
        D[:, j] = seg_dist(P, np.array(r[1]), np.array(r[2]))[0]
    W = 1.0 / (D + 0.006) ** 3
    W[:, 0] *= 2.5                                   # bias to the head near the roots
    # the first bone of every chain mostly follows the head (a rooted hair tie)
    for j, r in enumerate(hair, start=1):
        if r[0].endswith("_0"): W[:, j] *= 0.5
    W = W / W.sum(1, keepdims=True)
    W = smooth_graph(me, W, 8)
    W = limit_normalize(W, 4)
    return names, W


def bind(o, arm_obj, names, W):
    write_groups(o, names, W)
    for m in list(o.modifiers):
        if m.type == 'ARMATURE': o.modifiers.remove(m)
    mod = o.modifiers.new("Armature", 'ARMATURE'); mod.object = arm_obj; mod.use_vertex_groups = True
    # (no other modifiers on these parts; shape keys always evaluate before the armature modifier)
    o.parent = arm_obj; o.matrix_parent_inverse.identity()


def run():
    for n in PARTS:
        o = bpy.data.objects[n]
        assert np.allclose(np.array(o.matrix_world), np.eye(4), atol=1e-6), f"{n} must have identity transform (apply them)"
    arm_obj, rows = build_armature()
    results = {}
    results["Valentina_Body"] = body_weights(bpy.data.objects["Valentina_Body"], rows)
    results["Valentina_Face"] = face_weights(bpy.data.objects["Valentina_Face"], rows)
    results["Valentina_Mouth"] = rigid_weights(bpy.data.objects["Valentina_Mouth"], P_ + "Head")
    results["Valentina_Glasses"] = rigid_weights(bpy.data.objects["Valentina_Glasses"], P_ + "Head")
    results["Valentina_Hair"] = hair_weights(bpy.data.objects["Valentina_Hair"], rows)
    for n, (names, W) in results.items():
        bind(bpy.data.objects[n], arm_obj, names, W)
    chains = {
        "pony": {"bones": [f"Hair_Pony_{i}" for i in range(len(PONY) - 1)], "stiffness": 0.55, "drag": 0.35, "gravity": 0.6, "radius": 0.02},
        "sideL": {"bones": [f"Hair_SideL_{i}" for i in range(len(SIDE) - 1)], "stiffness": 0.70, "drag": 0.45, "gravity": 0.5, "radius": 0.015},
        "sideR": {"bones": [f"Hair_SideR_{i}" for i in range(len(SIDE) - 1)], "stiffness": 0.70, "drag": 0.45, "gravity": 0.5, "radius": 0.015},
    }
    arm_obj["hair_chains"] = json.dumps(chains)
    print("rig built:", len(rows), "bones |", {n: len(w[0]) for n, w in results.items()})
    return arm_obj, chains


if __name__ == "__main__" or True:
    ARM_OBJ, CHAINS = run()
