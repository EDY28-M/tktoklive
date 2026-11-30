"""
ARKit 52 shape keys for the fused, single-mesh stylized head.

Targets (same key names on both, so Three.js can drive them with one weight table):
  * `Valentina_Face`   - skin, eyes, brows (cut open at the lips by mouth_cut.py)
  * `Valentina_Mouth`  - oral cavity: pocket + teeth + tongue (mouth_cavity.py)

Run inside Blender:  exec(open("avatar-pipeline/arkit_face_keys.py").read())

Every key is a soft-masked displacement field built from landmarks measured on this mesh:
  * eyelids rotate around the eyeball centre, eyeballs rotate for gaze,
  * brows/cheeks/nose/mouth use gaussian falloffs around landmarks,
  * the jaw rotates around an axis through the ears; weights come from the signed distance to
    the lip slit, so the lower lip follows the jaw and the upper lip stays with the skull.
World space: +X = character's LEFT (the character faces -Y, +Z is up). Amplitudes are metres.
"""
import bpy
import numpy as np
from mathutils import kdtree

ARKIT_52 = [
    "eyeBlinkLeft", "eyeLookDownLeft", "eyeLookInLeft", "eyeLookOutLeft", "eyeLookUpLeft",
    "eyeSquintLeft", "eyeWideLeft", "eyeBlinkRight", "eyeLookDownRight", "eyeLookInRight",
    "eyeLookOutRight", "eyeLookUpRight", "eyeSquintRight", "eyeWideRight", "jawForward",
    "jawLeft", "jawRight", "jawOpen", "mouthClose", "mouthFunnel", "mouthPucker", "mouthLeft",
    "mouthRight", "mouthSmileLeft", "mouthSmileRight", "mouthFrownLeft", "mouthFrownRight",
    "mouthDimpleLeft", "mouthDimpleRight", "mouthStretchLeft", "mouthStretchRight", "mouthRollLower",
    "mouthRollUpper", "mouthShrugLower", "mouthShrugUpper", "mouthPressLeft", "mouthPressRight",
    "mouthLowerDownLeft", "mouthLowerDownRight", "mouthUpperUpLeft", "mouthUpperUpRight",
    "browDownLeft", "browDownRight", "browInnerUp", "browOuterUpLeft", "browOuterUpRight",
    "cheekPuff", "cheekSquintLeft", "cheekSquintRight", "noseSneerLeft", "noseSneerRight",
    "tongueOut",
]

# ---- landmarks measured on the mesh (world space, metres) ---------------------------------
X0 = -0.0022                 # facial midline
EYE_CX, EYE_CZ, IRIS_R = 0.0380, 0.6776, 0.0117   # iris centre offset from the midline / height / radius
EYE_UP, EYE_LO = 0.0160, 0.0125                    # lid reach above / below the eye centre line
TMJ_Y, TMJ_Z = 0.015, 0.655  # jaw hinge axis (parallel to X)
RELAX_ITERS = 10              # graph smoothing passes for the jaw weights


def smooth(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def gauss(d, sigma):
    return np.exp(-(d / sigma) ** 2)


def rot_about_x(P, c, ang):
    q = P - c
    s, co = np.sin(ang), np.cos(ang)
    out = P.copy()
    out[:, 1] = c[1] + q[:, 1] * co - q[:, 2] * s
    out[:, 2] = c[2] + q[:, 1] * s + q[:, 2] * co
    return out


def rot_about_z(P, c, ang):
    q = P - c
    s, co = np.sin(ang), np.cos(ang)
    out = P.copy()
    out[:, 0] = c[0] + q[:, 0] * co - q[:, 1] * s
    out[:, 1] = c[1] + q[:, 0] * s + q[:, 1] * co
    return out


def _world_points(obj):
    me = obj.data
    M = np.array(obj.matrix_world.to_3x3()); T = np.array(obj.matrix_world.translation)
    n = len(me.vertices)
    co = np.empty(n * 3, dtype=np.float32); me.vertices.foreach_get("co", co)
    P = co.reshape(-1, 3).astype(np.float64) @ M.T + T
    nr = np.empty(n * 3, dtype=np.float32); me.vertices.foreach_get("normal", nr)
    N = nr.reshape(-1, 3).astype(np.float64) @ M.T
    return P, N, M, T


def _vertex_colors(me):
    n = len(me.vertices); nl = len(me.loops)
    vi = np.empty(nl, dtype=np.int32); me.loops.foreach_get("vertex_index", vi)
    uv = np.empty(nl * 2, dtype=np.float32); me.uv_layers[0].uv.foreach_get("vector", uv); uv = uv.reshape(-1, 2)
    img = bpy.data.images["texture_pbr_20260108.jpeg"]; W, H = img.size
    px = np.empty(W * H * 4, dtype=np.float32); img.pixels.foreach_get(px); px = px.reshape(H, W, 4)[:, :, :3]
    cl = px[np.clip((uv[:, 1] % 1 * H).astype(int), 0, H - 1), np.clip((uv[:, 0] % 1 * W).astype(int), 0, W - 1)]
    acc = np.zeros((n, 3)); cnt = np.zeros(n); np.add.at(acc, vi, cl); np.add.at(cnt, vi, 1)
    vc = acc / np.maximum(cnt, 1)[:, None]
    return np.where(vc <= 0.0031308, vc * 12.92, 1.055 * np.power(np.maximum(vc, 1e-6), 1 / 2.4) - 0.055) * 255


def _group_weights(obj, name):
    w = np.zeros(len(obj.data.vertices))
    g = obj.vertex_groups.get(name)
    if g is None: return w
    for v in obj.data.vertices:
        for ge in v.groups:
            if ge.group == g.index: w[v.index] = ge.weight
    return w


def compute_keys(P, N, vc, jaw_override=None, pocket=None, tongue=None, n_face=None):
    """Displacement fields for all ARKit keys on the points P (face verts first, then mouth verts)."""
    n = len(P)
    X, Y, Z = P.T
    R, G, B = vc.T
    front = smooth(-0.06, -0.12, Y)
    sides = {"Left": +1, "Right": -1}
    keys = {}

    # ---------------- slit geometry (from mouth_cut.py) ----------------
    face = bpy.data.objects["Valentina_Face"]
    from_ring = face.get("mouth_ring_vertex_ids")
    Pf = P[:n_face]
    ring = Pf[list(from_ring)]
    rx = ring[:, 0] - X0
    zc = np.polyval(np.polyfit(rx, ring[:, 2], 4), rx)
    up = ring[:, 2] >= zc
    xs_u, o_u = np.sort(rx[up]), np.argsort(rx[up])
    zu = ring[up][o_u][:, 2]
    xs_l, o_l = np.sort(rx[~up]), np.argsort(rx[~up])
    zl = ring[~up][o_l][:, 2]
    x_lo, x_hi = rx.min(), rx.max()
    xe = np.clip(X - X0, x_lo, x_hi)
    z_mid = (np.interp(xe, xs_u, zu) + np.interp(xe, xs_l, zl)) / 2          # slit centre height at each x
    seam_z = float(z_mid[np.argmin(np.abs(X - X0) + 10 * np.abs(Y + 0.165) + 10 * np.abs(Z - 0.612))])
    s = Z - z_mid                                                           # signed height above the slit
    out_x = np.maximum(0.0, np.abs(X - X0) - max(abs(x_lo), abs(x_hi)))     # distance beyond the mouth corners
    half = 0.5 * (x_hi - x_lo); xc = 0.5 * (x_hi + x_lo)
    u = np.abs((X - X0) - xc) / half                                        # 0 at the slit centre, 1 at the corners
    tw = 0.0004 + 0.012 * smooth(0.45, 1.0, u) + 3.0 * out_x                # transition widens towards/beyond the corners
    corner_dx = 0.5 * (x_hi - x_lo) * 0.97
    corner_z = float(np.interp(0.0, [0, 1], [seam_z, seam_z]))

    # ---------------- eyes ----------------
    # The eyeball is fused with the lids, so blinking squashes the eye opening (and both lids) onto a thin
    # line with a monotonic vertical mapping, and gaze slides the iris inside the opening.
    eye = {}
    for nm, sd in sides.items():
        cx = X0 + sd * EYE_CX; cz = EYE_CZ
        lidmask = smooth(0.034, 0.022, np.hypot((X - cx) / 1.4, Z - cz)) * (Y < -0.10)
        eye[nm] = dict(cx=cx, cz=cz, lid=lidmask)

    def closure(nm, k_up, k_lo, line_drop=0.0012):
        e = eye[nm]
        dz = Z - (e["cz"] - line_drop)
        t = np.abs(dz)
        d1 = np.where(dz > 0, EYE_UP, EYE_LO)                 # everything closer than d1 collapses to the line
        d2 = np.where(dz > 0, EYE_UP + 0.012, EYE_LO + 0.012)
        H = np.where(t < d1, t, d1 * (1.0 - smooth(d1, d2, t)))
        k = np.where(dz > 0, k_up, k_lo)
        wx = 1.0 - smooth(0.019, 0.030, np.abs(X - e["cx"]))
        out = np.zeros((n, 3))
        out[:, 2] = -np.sign(dz) * k * H * wx * (Y < -0.10)
        return out

    def iris_shift(nm, dx_, dz_):
        e = eye[nm]
        dist = np.hypot(X - e["cx"], Z - e["cz"])
        w = (1.0 - smooth(0.85 * IRIS_R, 1.55 * IRIS_R, dist)) * (Y < -0.10)
        out = np.zeros((n, 3)); out[:, 0] = dx_ * w; out[:, 2] = dz_ * w
        return out

    for nm, sd in sides.items():
        keys[f"eyeBlink{nm}"] = closure(nm, 0.97, 0.90)
        keys[f"eyeSquint{nm}"] = closure(nm, 0.28, 0.40)
        keys[f"eyeWide{nm}"] = closure(nm, -0.16, -0.04)
        keys[f"eyeLookDown{nm}"] = iris_shift(nm, 0.0, -0.0050) + closure(nm, 0.12, -0.05)
        keys[f"eyeLookUp{nm}"] = iris_shift(nm, 0.0, 0.0040) + closure(nm, -0.08, 0.05)
        keys[f"eyeLookIn{nm}"] = iris_shift(nm, -sd * 0.0070, 0.0)
        keys[f"eyeLookOut{nm}"] = iris_shift(nm, sd * 0.0070, 0.0)

    # ---------------- brows ----------------
    core = (R - G > 55) & (Z > 0.703) & (Z < 0.732) & (np.abs(X - X0) > 0.012) & (np.abs(X - X0) < 0.068) & (Y < -0.12)
    core[n_face:] = False
    brow = {}
    for nm, sd in sides.items():
        m = core & (np.sign(X - X0) == sd)
        tree = kdtree.KDTree(max(int(m.sum()), 1))
        for k, i in enumerate(np.nonzero(m)[0]): tree.insert(tuple(P[i]), k)
        tree.balance()
        dist = np.array([tree.find(tuple(p))[2] for p in P]) if m.sum() else np.full(n, 1.0)
        gate = smooth(-0.002, 0.006, sd * (X - X0))
        w = gauss(dist, 0.010) * gate * front * (1.0 - 0.85 * eye[nm]["lid"])
        brow[nm] = (w, np.clip((np.abs(X - X0) - 0.012) / 0.052, 0, 1))
    for nm, sd in sides.items():
        w, t = brow[nm]
        d = np.zeros((n, 3)); d[:, 2] = -0.0065 * w * (0.8 + 0.2 * (1 - t)); d[:, 0] = -sd * 0.0025 * w * (1 - t)
        keys[f"browDown{nm}"] = d
        d = np.zeros((n, 3)); d[:, 2] = 0.0075 * w * smooth(0.15, 0.9, t); keys[f"browOuterUp{nm}"] = d
    d = np.zeros((n, 3))
    for nm in sides:
        w, t = brow[nm]; d[:, 2] += 0.0090 * w * smooth(0.75, 0.0, t)
    keys["browInnerUp"] = d

    # ---------------- cheeks & nose ----------------
    band = (Z > 0.625) & (Z < 0.640) & (Y < -0.10)
    band[n_face:] = False
    x_edge = np.abs(X[band] - X0).max()
    for nm, sd in sides.items():
        cc = np.array([X0 + sd * 0.65 * x_edge, -0.135, 0.632])
        wc = gauss(np.linalg.norm(P - cc, axis=1), 0.022) * front * (np.sign(X - X0) == sd)
        d = np.zeros((n, 3)); d[:, 2] = 0.0050 * wc; d += N * (0.0020 * wc)[:, None]
        keys[f"cheekSquint{nm}"] = d
        cn = np.array([X0 + sd * 0.012, -0.172, 0.632])
        wn = gauss(np.linalg.norm(P - cn, axis=1), 0.008) * (np.sign(X - X0) == sd)
        d = np.zeros((n, 3)); d[:, 2] = 0.0040 * wn; d[:, 0] = sd * 0.0010 * wn
        keys[f"noseSneer{nm}"] = d
    wc = sum(gauss(np.linalg.norm(P - np.array([X0 + sd * 0.65 * x_edge, -0.135, 0.632]), axis=1), 0.024) for sd in (1, -1)) * front
    keys["cheekPuff"] = N * (0.0070 * wc)[:, None]

    # ---------------- jaw ----------------
    wz = smooth(tw, -tw, s)                                                 # 0 above the slit .. 1 below it
    wlat = 1.0 - smooth(0.045, 0.085, np.abs(X - X0)) * smooth(0.575, 0.600, Z)
    wneck = smooth(0.545, 0.562, Z)
    wy = smooth(0.03, -0.05, Y)
    corner_fade = 1.0 - 0.97 * smooth(0.50, 0.95, u) * smooth(0.575, 0.603, Z)    # lips stay joined at the corners; the chin/jaw body is unaffected
    wj = wz * wlat * wneck * wy * corner_fade
    # relax the jaw weights over the mesh graph (keeps the slit edges fixed) so no triangle is
    # stretched across the mouth corners
    fm = face.data
    ed = np.empty(len(fm.edges) * 2, dtype=np.int32); fm.edges.foreach_get("vertices", ed); ed = ed.reshape(-1, 2)
    fixed = np.zeros(n, dtype=bool); fixed[list(from_ring)] = True
    zone = (np.abs(X - X0) < 0.11) & (Z > 0.55) & (Z < 0.67)
    zone[n_face:] = False
    free = zone & ~fixed
    for _ in range(int(RELAX_ITERS)):
        acc = np.zeros(n); cnt = np.zeros(n)
        np.add.at(acc, ed[:, 0], wj[ed[:, 1]]); np.add.at(acc, ed[:, 1], wj[ed[:, 0]])
        np.add.at(cnt, ed[:, 0], 1); np.add.at(cnt, ed[:, 1], 1)
        avg = (wj + acc) / (1 + cnt)
        wj = np.where(free, 0.5 * wj + 0.5 * avg, wj)
    if jaw_override is not None:
        wj = np.where(np.isnan(jaw_override), wj, jaw_override * corner_fade)
    hinge = np.array([X0, TMJ_Y, TMJ_Z])
    keys["jawOpen"] = rot_about_x(P, hinge, 0.12 * wj) - P
    d = np.zeros((n, 3)); d[:, 1] = -0.0060 * wj; keys["jawForward"] = d
    d = np.zeros((n, 3)); d[:, 0] = 0.0080 * wj; keys["jawLeft"] = d
    d = np.zeros((n, 3)); d[:, 0] = -0.0080 * wj; keys["jawRight"] = d

    # ---------------- mouth ----------------
    mzone = gauss(np.hypot((X - X0) / 0.050, (Z - seam_z) / 0.024), 1.0) * front
    upper = mzone * smooth(-0.0003, 0.0030, s)
    lower = mzone * smooth(0.0003, -0.0030, s)

    def at_corner(sd, sigma):
        cc = np.array([X0 + sd * corner_dx, -0.150, seam_z + 0.003])
        return gauss(np.linalg.norm(P - cc, axis=1), sigma) * (np.sign(X - X0) == sd)

    for nm, sd in sides.items():
        wc = at_corner(sd, 0.014)
        d = np.zeros((n, 3)); d[:, 2] = 0.0070 * wc; d[:, 0] = sd * 0.0040 * wc; d[:, 1] = 0.0020 * wc; keys[f"mouthSmile{nm}"] = d
        wc = at_corner(sd, 0.012)
        d = np.zeros((n, 3)); d[:, 2] = -0.0060 * wc; d[:, 0] = sd * 0.0010 * wc; keys[f"mouthFrown{nm}"] = d
        wc = at_corner(sd, 0.008)
        d = np.zeros((n, 3)); d[:, 0] = sd * 0.0040 * wc; d[:, 1] = 0.0030 * wc; keys[f"mouthDimple{nm}"] = d
        wc = at_corner(sd, 0.014)
        d = np.zeros((n, 3)); d[:, 0] = sd * 0.0080 * wc; d[:, 2] = -0.0010 * wc; keys[f"mouthStretch{nm}"] = d
        half = (np.sign(X - X0) == sd) * smooth(0.0, 0.010, sd * (X - X0))
        d = np.zeros((n, 3)); d[:, 2] = 0.0020 * lower * half - 0.0020 * upper * half; d[:, 0] = sd * 0.0020 * at_corner(sd, 0.010)
        keys[f"mouthPress{nm}"] = d
        d = np.zeros((n, 3)); d[:, 2] = -0.0060 * lower * half; keys[f"mouthLowerDown{nm}"] = d
        d = np.zeros((n, 3)); d[:, 2] = 0.0050 * upper * half; keys[f"mouthUpperUp{nm}"] = d

    d = np.zeros((n, 3)); d[:, 0] = 0.0080 * mzone; keys["mouthLeft"] = d
    d = np.zeros((n, 3)); d[:, 0] = -0.0080 * mzone; keys["mouthRight"] = d
    d = np.zeros((n, 3)); d[:, 0] = -(X - X0) * 0.35 * mzone; d[:, 1] = -0.0070 * mzone; keys["mouthPucker"] = d
    d = np.zeros((n, 3)); d[:, 0] = -(X - X0) * 0.22 * mzone; d[:, 1] = -0.0100 * mzone
    d[:, 2] = 0.0030 * upper - 0.0030 * lower; keys["mouthFunnel"] = d
    d = np.zeros((n, 3)); d[:, 2] = 0.0020 * lower - 0.0020 * upper; keys["mouthClose"] = d
    d = np.zeros((n, 3)); d[:, 1] = 0.0040 * lower; d[:, 2] = 0.0030 * lower; keys["mouthRollLower"] = d
    d = np.zeros((n, 3)); d[:, 1] = 0.0040 * upper; d[:, 2] = -0.0030 * upper; keys["mouthRollUpper"] = d
    d = np.zeros((n, 3)); d[:, 2] = 0.0040 * lower; d[:, 1] = -0.0020 * lower; keys["mouthShrugLower"] = d
    d = np.zeros((n, 3)); d[:, 2] = 0.0040 * upper; keys["mouthShrugUpper"] = d
    d = np.zeros((n, 3))
    if tongue is not None:
        d[tongue, 1] = -0.025; d[tongue, 2] = 0.0015
    keys["tongueOut"] = d

    # inside the mouth object only the pocket follows the lips; teeth/tongue ride the jaw only
    if pocket is not None:
        non_mouth_prefix = ("eye", "brow", "cheek", "nose")
        for k in keys:
            if k.startswith(non_mouth_prefix):
                keys[k][n_face:] = 0.0
            elif not k.startswith("jaw") and k != "tongueOut":
                keys[k][n_face:] *= pocket[n_face:, None]
    return keys


def _write(obj, P, T, Minv, disp):
    me = obj.data
    if me.shape_keys: obj.shape_key_clear()
    obj.shape_key_add(name="Basis", from_mix=False)
    for name in ARKIT_52:
        sk = obj.shape_key_add(name=name, from_mix=False)
        local = (P + disp[name] - T) @ Minv.T
        sk.data.foreach_set("co", local.astype(np.float32).ravel())
        sk.slider_min, sk.slider_max = 0.0, 1.0
        sk.value = 0.0
    me.shape_keys.key_blocks["Basis"].value = 0.0
    me.update()


def build(face_name="Valentina_Face", mouth_name="Valentina_Mouth"):
    face = bpy.data.objects[face_name]
    Pf, Nf, M, T = _world_points(face)
    vcf = _vertex_colors(face.data)
    mouth = bpy.data.objects.get(mouth_name)
    nf = len(Pf)
    if mouth is not None:
        Pm, Nm, _, _ = _world_points(mouth)
        P = np.vstack([Pf, Pm]); N = np.vstack([Nf, Nm]); vc = np.vstack([vcf, np.zeros((len(Pm), 3))])
        jaw = np.concatenate([np.full(nf, np.nan), _group_weights(mouth, "jaw_w")])
        pocket = np.concatenate([np.ones(nf), _group_weights(mouth, "pocket_w")])
        # tongue = vertices used by faces with material index 2
        tmask = np.zeros(len(Pm), dtype=bool)
        for p in mouth.data.polygons:
            if p.material_index == 2: tmask[list(p.vertices)] = True
        tongue = np.concatenate([np.zeros(nf, dtype=bool), tmask])
    else:
        P, N, vc, jaw, pocket, tongue = Pf, Nf, vcf, None, None, None
    keys = compute_keys(P, N, vc, jaw_override=jaw, pocket=pocket, tongue=tongue, n_face=nf)
    Minv = np.linalg.inv(M)
    _write(face, Pf, T, Minv, {k: v[:nf] for k, v in keys.items()})
    if mouth is not None:
        _write(mouth, Pm, T, Minv, {k: v[nf:] for k, v in keys.items()})
    mx = {k: round(float(np.abs(v).max()) * 1000, 1) for k, v in keys.items()}
    print("shape keys:", len(ARKIT_52), "| largest (mm):", dict(sorted(mx.items(), key=lambda kv: -kv[1])[:5]))
    return keys


if __name__ == "__main__" or True:
    build()
