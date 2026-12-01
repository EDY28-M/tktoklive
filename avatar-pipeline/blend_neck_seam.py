"""Make the Face/Body junction on Valentina's neck invisible.

The AI mesh was split into Face and Body at the neck. What the camera saw there:
  * the Body neck is a tube closed by a flat lid at y~0.553; its rim is ragged and its rim normals are averaged with
    the lid, so the top of the neck caught extra light (a pale band);
  * the Face ends in a "skirt" of long triangles (y 0.528-0.556) whose UVs are squeezed to ~1/5 of the face's texel
    density (a flat, poreless colour) that dives inside the Body, so the two surfaces crossed along a jagged line;
  * the skirt carries jaw morph deltas (jawOpen up to 10 mm), so the junction moved on its own while talking;
  * the two albedo textures differ slightly in tone at the junction.

Fix (NumPy, on the published GLB):
  1. fit one smooth neck surface S(theta, y) (Fourier in theta x quadratic in y) to the Body wall below the seam and
     the Face wall above it;
  2. pick a straight seam height just above the top of the skirt; lay both walls onto S in a band around
     it, the Face 0.8 mm outside above the seam and inside below it, the Body the other way round, so they cross on
     one smooth line with identical positions and analytic normals; the Body tube is stretched up so its lid and rim
     end tucked inside the Face; the skirt below the seam is dropped;
  3. give both sides the same skin weights in the band (the rig's shared neck height blend), fade the Face morph
     deltas to zero at the seam, and tint the brighter side's vertex colour towards the other at the junction.

Usage:  python3 avatar-pipeline/blend_neck_seam.py in.glb out.glb
"""
import argparse
import io
from pathlib import Path

import numpy as np
from PIL import Image

from repaint_eyes import read_glb, write_glb, read, add_accessor, smoothstep

Image.MAX_IMAGE_PIXELS = None

AXIS_Z = 0.05            # provisional neck axis (x = 0, z = AXIS_Z); the fit absorbs any offset
THETA_FULL, THETA_ZERO = np.radians(110), np.radians(128)   # the Face covers the front; the back is under the hair
BAND_IN, BAND_OUT = 0.008, 0.024                            # full blend within +-8 mm of the seam, fading out at 24 mm
# Layering around the seam: the Body's neck rows are ~1-3 cm apart, so its flat triangles sag up to ~0.5 mm off S;
# 0.8 mm keeps every chord on the right side of the Face.
OFFSET, OFFSET_SOFT = 0.0008, 0.0025
SEAM_ABOVE_SKIN = 0.002                                     # seam this far above the top of the squeezed skirt
TUCK = 0.007                                                # Body lid ends this far above the seam, inside the Face
Y_LO = 0.505                                                # Body stretch starts here
WALL = 0.006                                                # max distance from S to count as neck wall
HARMONICS, Y_MID, Y_SPAN = 6, 0.55, 0.03
NECK_BLEND = ((0.530, 0.585), (0.470, 0.525))               # rig_valentina.neck_blend (head rise, spine fall), y-up


# ------------------------------------------------------------------ glTF helpers
def write_in_place(doc, data, index, array):
    """Overwrite an accessor's stored values (dense, or the values of a sparse one) without moving any bytes."""
    a = doc['accessors'][index]
    dtype = {5121: '<u1', 5123: '<u2', 5125: '<u4', 5126: '<f4'}[a['componentType']]
    cols = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4}[a['type']]
    array = np.ascontiguousarray(array, dtype=dtype).reshape(-1, cols)
    if 'bufferView' in a:
        v = doc['bufferViews'][a['bufferView']]
        assert v.get('byteStride', 0) in (0, cols * np.dtype(dtype).itemsize), 'interleaved buffers are not supported'
        off = v.get('byteOffset', 0) + a.get('byteOffset', 0)
        data[off:off + array.nbytes] = array.tobytes()
    if a.get('sparse'):
        sp = a['sparse']
        iv, vv = doc['bufferViews'][sp['indices']['bufferView']], doc['bufferViews'][sp['values']['bufferView']]
        idt = {5121: '<u1', 5123: '<u2', 5125: '<u4'}[sp['indices']['componentType']]
        ii = np.frombuffer(data, idt, sp['count'], iv.get('byteOffset', 0) + sp['indices'].get('byteOffset', 0))
        off = vv.get('byteOffset', 0) + sp['values'].get('byteOffset', 0)
        vals = array[ii]
        data[off:off + vals.nbytes] = vals.tobytes()
    if 'min' in a:
        a['min'], a['max'] = array.min(0).tolist(), array.max(0).tolist()


def texture(doc, data, tex_index):
    img = doc['images'][doc['textures'][tex_index]['source']]
    v = doc['bufferViews'][img['bufferView']]
    raw = bytes(data[v.get('byteOffset', 0):v.get('byteOffset', 0) + v['byteLength']])
    return np.asarray(Image.open(io.BytesIO(raw)).convert('RGB'), dtype=np.float32) / 255


def sample(img, uv):
    h, w = img.shape[:2]
    x = np.clip(uv[:, 0] * w - 0.5, 0, w - 1.001)
    y = np.clip(uv[:, 1] * h - 0.5, 0, h - 1.001)
    x0, y0 = x.astype(int), y.astype(int)
    fx, fy = (x - x0)[:, None], (y - y0)[:, None]
    return ((img[y0, x0] * (1 - fx) + img[y0, x0 + 1] * fx) * (1 - fy)
            + (img[y0 + 1, x0] * (1 - fx) + img[y0 + 1, x0 + 1] * fx) * fy)


def linear(c):
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


# ------------------------------------------------------------------ neck surface
def cylinder(P):
    return np.arctan2(P[:, 0], P[:, 2] - AXIS_Z), np.hypot(P[:, 0], P[:, 2] - AXIS_Z)


def basis(th, y):
    t = (y - Y_MID) / Y_SPAN
    ang = [np.ones_like(th)]
    for k in range(1, HARMONICS + 1):
        ang += [np.cos(k * th), np.sin(k * th)]
    ang = np.stack(ang, 1)
    return np.concatenate([ang, ang * t[:, None], ang * (t * t)[:, None]], 1)


class NeckSurface:
    def __init__(self, th, y, r):
        keep = np.ones(len(r), bool)
        for _ in range(3):
            self.c, *_ = np.linalg.lstsq(basis(th[keep], y[keep]), r[keep], rcond=None)
            res = r - self(th, y)
            keep = np.abs(res) < max(0.0015, 3 * res[keep].std())
        self.rms = float(res[keep].std())
        self.used = int(keep.sum())

    def __call__(self, th, y):
        return basis(th, y) @ self.c

    def point(self, th, y, dr=0.0):
        r = self(th, y) + dr
        return np.stack([r * np.sin(th), y, AXIS_Z + r * np.cos(th)], 1)

    def normal(self, th, y):
        e = 1e-4
        dth = (self.point(th + e, y) - self.point(th - e, y)) / (2 * e)
        dy = (self.point(th, y + e) - self.point(th, y - e)) / (2 * e)
        n = np.cross(dth, dy)
        return n / np.linalg.norm(n, axis=1, keepdims=True)


def neck_weights(y):
    (h0, h1), (s0, s1) = NECK_BLEND
    head = smoothstep(h0, h1, y)
    spine = 1.0 - smoothstep(s0, s1, y)
    neck = np.clip(1.0 - head - spine, 0, 1)
    s = head + spine + neck
    return np.stack([spine / s, neck / s, head / s], 1)


def blend_skin(J, W, rows, target_joints, target_w, amount, n_joints):
    """Blend the skin of `rows` towards (target_joints, target_w) by `amount`; keep the 4 largest, renormalised."""
    dense = np.zeros((len(rows), n_joints))
    np.add.at(dense, (np.repeat(np.arange(len(rows)), 4), J[rows].astype(int).ravel()), W[rows].ravel())
    tgt = np.zeros_like(dense)
    tgt[:, target_joints] = target_w
    dense = dense * (1 - amount[:, None]) + tgt * amount[:, None]
    top = np.argsort(-dense, 1)[:, :4]
    w = np.take_along_axis(dense, top, 1)
    w /= w.sum(1, keepdims=True)
    w[w < 1e-4] = 0
    w /= w.sum(1, keepdims=True)
    J[rows] = top.astype(J.dtype)
    W[rows] = w.astype(W.dtype)


def surface_samples(P, tris, UV, tex, vcol, n=6):
    """Linear albedo (x vertex colour) on a barycentric grid over each triangle; returns (theta, colour, points)."""
    g = [(i / n, j / n) for i in range(n + 1) for j in range(n + 1 - i)]
    bary = np.array([(1 - u - v, u, v) for u, v in g])
    pts = np.einsum('sk,tkd->tsd', bary, P[tris]).reshape(-1, 3)
    uvs = np.einsum('sk,tkd->tsd', bary, UV[tris].astype(np.float64)).reshape(-1, 2)
    col = linear(sample(tex, uvs))
    if vcol is not None:
        col = col * np.einsum('sk,tkd->tsd', bary, vcol[tris]).reshape(-1, 3)
    return cylinder(pts)[0], col, pts


def offset(y):
    return OFFSET * np.tanh((y - Y_SEAM) / OFFSET_SOFT)


def theta_fade(th):
    return smoothstep(THETA_ZERO, THETA_FULL, np.abs(th))


# ------------------------------------------------------------------ main repair
def repair(doc, data):
    global Y_SEAM
    mesh = {m['name']: m for m in doc['meshes']}
    fprim = next(m for n, m in mesh.items() if n.startswith('Valentina_Face'))['primitives'][0]
    bprim = neck_primitive(doc, data)
    joints = [doc['nodes'][j]['name'] for j in doc['skins'][0]['joints']]
    neck_j = [joints.index('mixamorig' + n) for n in ('Spine2', 'Neck', 'Head')]

    def attrs(p):
        out = {k: read(doc, data, v) for k, v in p['attributes'].items()}
        out['I'] = read(doc, data, p['indices']).reshape(-1, 3).astype(np.int64)
        return out

    F, B = attrs(fprim), attrs(bprim)
    FP, BP = F['POSITION'].astype(np.float64), B['POSITION'].astype(np.float64)
    fth, fr = cylinder(FP)
    bth, br = cylinder(BP)
    fmat, bmat = doc['materials'][fprim['material']], doc['materials'][bprim['material']]
    ftex = texture(doc, data, fmat['pbrMetallicRoughness']['baseColorTexture']['index'])
    btex = texture(doc, data, bmat['pbrMetallicRoughness']['baseColorTexture']['index'])

    # --- the skirt: neck triangles whose UVs are squeezed far below the face's texel density
    I = F['I']
    uv, xyz = F['TEXCOORD_0'][I].astype(np.float64), FP[I]
    a_uv = 0.5 * np.abs(np.cross(uv[:, 1] - uv[:, 0], uv[:, 2] - uv[:, 0]))
    a_3d = 0.5 * np.linalg.norm(np.cross(xyz[:, 1] - xyz[:, 0], xyz[:, 2] - xyz[:, 0]), axis=1) + 1e-14
    density = a_uv / a_3d
    neckish = (xyz[:, :, 1].mean(1) < 0.565) & (fr[I].mean(1) < 0.05)
    skirt = neckish & (density < 0.3 * np.median(density))
    skin = neckish & ~skirt & (np.abs(fth[I].mean(1)) < THETA_FULL)
    front_skirt = skirt & (np.abs(fth[I].mean(1)) < THETA_ZERO)
    skirt_top = float(np.percentile(xyz[front_skirt][:, :, 1].max(1), 98))
    Y_SEAM = skirt_top + SEAM_ABOVE_SKIN
    print(f'skirt triangles {skirt.sum()}, skirt top {skirt_top:.4f} -> seam y {Y_SEAM:.4f}')

    # --- fit S on clean walls: Body below the seam, textured Face above it
    def outward(P, N, th):
        radial = np.stack([np.sin(th), np.zeros_like(th), np.cos(th)], 1)
        return (N * radial).sum(1)
    fn_out = outward(FP, F['NORMAL'], fth)
    bn_out = outward(BP, B['NORMAL'], bth)
    on_skin = np.zeros(len(FP), bool)
    on_skin[I[skin].ravel()] = True
    blum = sample(btex, B['TEXCOORD_0']).mean(1)
    fs = on_skin & (FP[:, 1] > Y_SEAM + 0.001) & (FP[:, 1] < 0.575) & (fr > 0.02) & (fr < 0.05) & (fn_out > 0.5)
    bs = (BP[:, 1] > Y_LO) & (BP[:, 1] < Y_SEAM - 0.012) & (br > 0.02) & (br < 0.045) & (bn_out > 0.5) & (blum > 0.45) \
        & (np.abs(bth) < THETA_ZERO)
    S = NeckSurface(np.concatenate([fth[fs], bth[bs]]), np.concatenate([FP[fs, 1], BP[bs, 1]]), np.concatenate([fr[fs], br[bs]]))
    print(f'neck surface: {S.used} samples ({fs.sum()} face, {bs.sum()} body), rms {S.rms * 1000:.2f} mm')

    # --- Face: lay the wall onto S around the seam, drop the skirt below it, fade jaw deltas to zero at the seam
    f_wall = (np.abs(fr - S(fth, FP[:, 1])) < WALL + 0.004) & (FP[:, 1] < Y_SEAM + BAND_OUT) & (np.abs(fth) < THETA_ZERO)
    wf = np.where(FP[:, 1] < Y_SEAM + BAND_IN, 1.0, smoothstep(Y_SEAM + BAND_OUT, Y_SEAM + BAND_IN, FP[:, 1]))
    wf = wf * theta_fade(fth) * f_wall
    target = S.point(fth, FP[:, 1], offset(FP[:, 1]))
    newF = FP + (target - FP) * wf[:, None]
    nS = S.normal(fth, FP[:, 1])
    nF = F['NORMAL'] * (1 - wf[:, None]) + nS * wf[:, None]
    nF /= np.linalg.norm(nF, axis=1, keepdims=True) + 1e-12
    dropped = front_skirt | ((FP[I, 1] < Y_SEAM - 0.006).all(1) & (fr[I] < 0.05).all(1) & (np.abs(fth[I]) < THETA_FULL).all(1))
    print(f'face: {np.count_nonzero(wf > 1e-3)} vertices laid onto the neck, max move {np.abs(newF - FP).max() * 1000:.1f} mm, '
          f'{dropped.sum()} skirt triangles dropped')

    fJ, fW = F['JOINTS_0'].copy(), F['WEIGHTS_0'].copy()
    rows = np.where(wf > 1e-3)[0]
    blend_skin(fJ, fW, rows, neck_j, neck_weights(newF[rows, 1]), wf[rows], len(joints))

    morph_keep = np.where(f_wall & (np.abs(fth) < THETA_ZERO),
                          smoothstep(Y_SEAM - 0.001, Y_SEAM + BAND_OUT + 0.004, FP[:, 1]), 1.0)
    morph_keep = 1 - (1 - morph_keep) * theta_fade(fth)

    # --- Body: stretch the tube so the lid ends inside the Face, lay the wall onto S, same skin as the Face
    b_tube = (np.abs(bth) < THETA_ZERO) & (BP[:, 1] > Y_LO) & (BP[:, 1] < Y_SEAM + 0.012) & (blum > 0.45) \
        & (br < S(bth, BP[:, 1]) + WALL)
    BI = B['I']
    cen = BP[BI].mean(1)
    fnrm = np.cross(BP[BI[:, 1]] - BP[BI[:, 0]], BP[BI[:, 2]] - BP[BI[:, 0]])
    fnrm /= np.linalg.norm(fnrm, axis=1, keepdims=True) + 1e-14
    lid_tri = b_tube[BI].all(1) & (np.abs(fnrm[:, 1]) > 0.6) & (cen[:, 1] > Y_SEAM - 0.02)
    lid = np.zeros(len(BP), bool)
    lid[BI[lid_tri].ravel()] = True
    b_wall = b_tube & (np.abs(br - S(bth, BP[:, 1])) < WALL)
    rim = lid & b_wall
    tf = theta_fade(bth)
    y_top = Y_SEAM + TUCK
    # A transplanted torso (swap_torso.py) has an open neck that already reaches into the face: never stretch it.
    transplanted = bprim.get('extras', {}).get('torsoTransplanted', False)
    if rim.any() and not transplanted:
        order = np.argsort(bth[rim])
        rth, ry = bth[rim][order], BP[rim, 1][order]
        rim_y = np.interp(bth, np.concatenate([rth - 2 * np.pi, rth, rth + 2 * np.pi]), np.concatenate([ry, ry, ry]))
        stretch = np.clip((BP[:, 1] - Y_LO) / np.maximum(rim_y - Y_LO, 1e-3), 0, 1)
        newY = np.where(b_tube & (BP[:, 1] > Y_LO), Y_LO + stretch * (y_top - Y_LO), BP[:, 1])
        newY = np.where(lid & b_tube, y_top, newY)
        newY = BP[:, 1] + (newY - BP[:, 1]) * tf
        print(f'body: lid {lid.sum()} vertices, rim height {ry.min():.4f}..{ry.max():.4f} -> {y_top:.4f}')
    else:
        # An open neck that already reaches above the seam (transplanted torso): nothing to stretch.
        newY = BP[:, 1].copy()
        top = BP[b_tube, 1].max() if b_tube.any() else 0.0
        print(f'body: open neck up to {top:.4f} (seam {Y_SEAM:.4f}); no stretch needed')
        if top < y_top:
            print('WARNING: the neck ends below the tuck height; the seam may show')

    wb = np.where(newY > Y_SEAM - BAND_IN, 1.0, smoothstep(Y_SEAM - BAND_OUT, Y_SEAM - BAND_IN, newY))
    wb = wb * tf * (b_wall & ~(lid & ~rim)) if not transplanted else wb * tf * b_wall
    newB = BP.copy()
    newB[:, 1] = newY
    target = S.point(bth, newY, -offset(newY))
    newB = newB + (target - newB) * wb[:, None]
    nS = S.normal(bth, newY)
    nB = B['NORMAL'] * (1 - wb[:, None]) + nS * wb[:, None]
    nB /= np.linalg.norm(nB, axis=1, keepdims=True) + 1e-12
    print(f'body: {np.count_nonzero(np.abs(newB - BP).max(1) > 1e-6)} vertices moved, max {np.abs(newB - BP).max() * 1000:.1f} mm')

    bJ, bW = B['JOINTS_0'].copy(), B['WEIGHTS_0'].copy()
    skin_amt = smoothstep(Y_SEAM - BAND_OUT, Y_SEAM - BAND_IN, newY) * tf * b_tube
    rows = np.where(skin_amt > 1e-3)[0]
    blend_skin(bJ, bW, rows, neck_j, neck_weights(newY[rows]), skin_amt[rows], len(joints))

    # --- tone: tint the brighter side towards the other at the seam (vertex colour multiplies the albedo)
    # Sampled over triangle surfaces, not vertices: the Body's neck vertices are sparse and its old rim vertices
    # carry the lid's UVs. Body side = the skin just below the old rim, which is what now meets the Face.
    nbins = 12
    edges = np.linspace(-THETA_ZERO, THETA_ZERO, nbins + 1)
    bcol0 = B['COLOR_0'].astype(np.float64) / 255
    f_tris = I[~dropped][((FP[I[~dropped], 1] > Y_SEAM + 0.0015) & (FP[I[~dropped], 1] < Y_SEAM + 0.010)).all(1)
                         & (wf[I[~dropped]] > 0.5).all(1)]
    b_tris = BI[b_tube[BI].all(1) & ~lid[BI].any(1)]
    fth_s, fa, _ = surface_samples(FP, f_tris, F['TEXCOORD_0'], ftex, None)
    bth_s, ba, bpts = surface_samples(BP, b_tris, B['TEXCOORD_0'], btex, bcol0[:, :3], n=12)
    if rim.any() and not transplanted:
        below_rim = np.interp(bth_s, np.concatenate([rth - 2 * np.pi, rth, rth + 2 * np.pi]), np.concatenate([ry, ry, ry])) - bpts[:, 1]
        keep = (below_rim > 0.001) & (below_rim < 0.015)
    else:
        # an open neck: the skin just below the seam is what meets the Face
        keep = (bpts[:, 1] > Y_SEAM - 0.015) & (bpts[:, 1] < Y_SEAM - 0.001)
    bth_s, ba = bth_s[keep], ba[keep]
    fb, bb = np.digitize(fth_s, edges) - 1, np.digitize(bth_s, edges) - 1
    ratio = np.full((nbins, 3), np.nan)
    for k in range(nbins):
        if (fb == k).sum() >= 20 and (bb == k).sum() >= 20:
            ratio[k] = fa[fb == k].mean(0) / ba[bb == k].mean(0)
    for c in range(3):  # bins without both sides take the nearest measured value
        ok = np.isfinite(ratio[:, c])
        ratio[:, c] = np.interp(np.arange(nbins), np.where(ok)[0], ratio[ok, c])
    print(f'tone samples: {len(fa)} face, {len(ba)} body')
    ratio = np.stack([np.convolve(np.pad(ratio[:, c], 1, mode='edge'), np.ones(3) / 3, 'valid') for c in range(3)], 1)
    print('face/body albedo ratio at the seam (min, mean, max):', ratio.min(0).round(3), ratio.mean(0).round(3), ratio.max(0).round(3))
    centres = 0.5 * (edges[1:] + edges[:-1])
    rat_b = np.stack([np.interp(bth, centres, ratio[:, c]) for c in range(3)], 1)
    rat_f = np.stack([np.interp(fth, centres, ratio[:, c]) for c in range(3)], 1)
    amt_b = (smoothstep(Y_SEAM - 0.030, Y_SEAM - 0.002, newY) * tf * b_tube)[:, None]
    amt_f = (smoothstep(Y_SEAM + 0.020, Y_SEAM + 0.002, FP[:, 1]) * theta_fade(fth) * f_wall)[:, None]
    bcol = bcol0.copy()
    bcol[:, :3] *= 1 - (1 - np.minimum(1.0, rat_b)) * amt_b
    fcol = np.ones((len(FP), 4))
    fcol[:, :3] = 1 - (1 - np.minimum(1.0, 1 / rat_f)) * amt_f

    # --- write back
    write_in_place(doc, data, fprim['attributes']['POSITION'], newF.astype(np.float32))
    write_in_place(doc, data, fprim['attributes']['NORMAL'], nF.astype(np.float32))
    write_in_place(doc, data, fprim['attributes']['JOINTS_0'], fJ)
    write_in_place(doc, data, fprim['attributes']['WEIGHTS_0'], fW)
    kept = I[~dropped].astype(np.uint32)
    write_in_place(doc, data, fprim['indices'], kept.ravel()[:, None])
    doc['accessors'][fprim['indices']]['count'] = int(kept.size)
    for tgt in fprim.get('targets', []):
        for key in ('POSITION', 'NORMAL'):
            if key in tgt:
                d = read(doc, data, tgt[key]).astype(np.float64) * morph_keep[:, None]
                write_in_place(doc, data, tgt[key], d.astype(np.float32))
    fprim['attributes']['COLOR_0'] = add_accessor(doc, data, np.round(fcol * 255).astype(np.uint8), 'VEC4')
    doc['accessors'][fprim['attributes']['COLOR_0']]['normalized'] = True
    write_in_place(doc, data, bprim['attributes']['POSITION'], newB.astype(np.float32))
    write_in_place(doc, data, bprim['attributes']['NORMAL'], nB.astype(np.float32))
    write_in_place(doc, data, bprim['attributes']['JOINTS_0'], bJ)
    write_in_place(doc, data, bprim['attributes']['WEIGHTS_0'], bW)
    write_in_place(doc, data, bprim['attributes']['COLOR_0'], np.round(bcol * 255).astype(np.uint8))
    return data


def neck_primitive(doc, data):
    """The Body primitive that carries the neck: the original Body, or the transplanted torso (swap_torso.py)."""
    body = next(m for m in doc['meshes'] if m['name'].startswith('Valentina_Body'))

    def neck_vertices(p):
        P = read(doc, data, p['attributes']['POSITION'])
        return int(((P[:, 1] > 0.52) & (P[:, 1] < 0.58) & (np.hypot(P[:, 0], P[:, 2] - AXIS_Z) < 0.06)).sum())

    return max(body['primitives'], key=neck_vertices)


def check_unshared(doc, prims):
    """In-place writes are only safe for accessors no other primitive reads."""
    count = {}
    for m in doc['meshes']:
        for p in m['primitives']:
            refs = list(p['attributes'].values()) + [p['indices']] + [v for t in p.get('targets', []) for v in t.values()]
            for r in refs:
                count[r] = count.get(r, 0) + 1
    for p in prims:
        for r in list(p['attributes'].values()) + [p['indices']] + [v for t in p.get('targets', []) for v in t.values()]:
            assert count[r] == 1, f'accessor {r} is shared'


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('source', type=Path)
    ap.add_argument('output', type=Path)
    args = ap.parse_args()
    if args.source.resolve() == args.output.resolve():
        ap.error('Write to a separate path, then promote it.')
    doc, data = read_glb(args.source)
    prims = [m['primitives'][0] for m in doc['meshes'] if m['name'].startswith('Valentina_Face')]
    prims.append(neck_primitive(doc, data))
    check_unshared(doc, prims)
    data = repair(doc, data)
    write_glb(args.output, doc, data)


if __name__ == '__main__':
    main()
