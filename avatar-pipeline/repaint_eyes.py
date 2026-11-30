"""Repaint Valentina's eyes, lashes and brows on a clean, high-resolution texture.

The AI-generated atlas splits each eye over dozens of tiny UV islands and is low-res there: skin-coloured shards sit on
the iris and in the lash line, the pupil is grey and blocky, brows are flat blocks with a light fringe.

This script (pure NumPy/Pillow, operates on the published GLB):
  1. moves every face triangle of the eye/brow area into a new primitive of the SAME face mesh (so skinning and all
     52 ARKit morphs - blink, gaze, squint - keep working) with a planar UV;
  2. re-projects the original colour, roughness and normal maps into that planar layout at ~13 px/mm (bilinear, normal
     vectors re-encoded per triangle so the lids keep their shading);
  3. measures the lid aperture and brow shape from the original paint, removes the shards (skin inpainting) and paints:
     sclera with lid shadow and caruncle, a fibrous iris with limbal ring, a black pupil, catchlights, tapered upper
     lashes with a flick, a soft lower lash line, lid crease, and strand-painted brows with feathered edges.

Usage:  python3 avatar-pipeline/repaint_eyes.py in.glb out.glb [--debug DIR]
"""
import argparse
import io
import json
import struct
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import binary_fill_holes, gaussian_filter, label, uniform_filter1d

Image.MAX_IMAGE_PIXELS = None
GLB_MAGIC, CHUNK_JSON, CHUNK_BIN = 0x46546C67, 0x4E4F534A, 0x004E4942

REGION_X = (0.004, 0.080)      # |x| range of one side (m)
REGION_Y = (0.648, 0.728)      # height range (eye + brow)
SIDE_PX = 1024                 # output texels per side (square)
FIN_SWATCH = 24                # texels of solid lash colour reserved for the lash fins
SS = 2                         # supersampling while painting
IRIS_R = 0.0117                # measured iris radius (m)
# measured per side (the mesh is ~5 mm asymmetric): original pupil centre + 0.7 mm outward; gaze morph cores sit here
# brow design measured on the cleanly painted side, applied mirrored to both (relative to each iris centre):
# head/tail = offset toward the nose (-) / temple (+), centre-line height above the iris at u = 0, .25, .5, .75, 1
BROW = {'head': -0.0243, 'tail': 0.0245, 'thick': 0.0092, 'profile': [0.0297, 0.0326, 0.0352, 0.0353, 0.0312]}
IRIS_C = {1: (0.0385, 0.6786), -1: (-0.0435, 0.6786)}
PUPIL_FRAC = 0.40
SEED = 7


# ------------------------------------------------------------------ glb io
def read_glb(path):
    src = path.read_bytes()
    magic, version, size, jl, tag = struct.unpack_from('<5I', src)
    if (magic, version, tag) != (GLB_MAGIC, 2, CHUNK_JSON):
        raise ValueError('Expected a glTF 2 GLB.')
    doc = json.loads(src[20:20 + jl])
    bl, _ = struct.unpack_from('<2I', src, 20 + jl)
    return doc, bytearray(src[28 + jl:28 + jl + bl])


def write_glb(path, doc, data):
    data += b'\0' * ((-len(data)) % 4)
    doc['buffers'][0]['byteLength'] = len(data)
    meta = json.dumps(doc, separators=(',', ':')).encode()
    meta += b' ' * ((-len(meta)) % 4)
    tmp = path.with_suffix('.tmp')
    tmp.write_bytes(struct.pack('<5I', GLB_MAGIC, 2, 28 + len(meta) + len(data), len(meta), CHUNK_JSON)
                    + meta + struct.pack('<2I', len(data), CHUNK_BIN) + data)
    tmp.replace(path)


def read(doc, data, index):
    a = doc['accessors'][index]
    cols = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4}[a['type']]
    dtype = {5121: '<u1', 5123: '<u2', 5125: '<u4', 5126: '<f4'}[a['componentType']]
    out = np.zeros((a['count'], cols), dtype)
    if 'bufferView' in a:
        v = doc['bufferViews'][a['bufferView']]
        out = np.frombuffer(data, dtype, a['count'] * cols, v.get('byteOffset', 0) + a.get('byteOffset', 0)).reshape(-1, cols).copy()
    if a.get('sparse'):
        sp = a['sparse']
        iv, vv = doc['bufferViews'][sp['indices']['bufferView']], doc['bufferViews'][sp['values']['bufferView']]
        idt = {5121: '<u1', 5123: '<u2', 5125: '<u4'}[sp['indices']['componentType']]
        ii = np.frombuffer(data, idt, sp['count'], iv.get('byteOffset', 0) + sp['indices'].get('byteOffset', 0))
        out[ii] = np.frombuffer(data, dtype, sp['count'] * cols, vv.get('byteOffset', 0) + sp['values'].get('byteOffset', 0)).reshape(-1, cols)
    return out


def add_view(doc, data, raw, target=None):
    data += b'\0' * ((-len(data)) % 4)
    view = {'buffer': 0, 'byteOffset': len(data), 'byteLength': len(raw)}
    if target:
        view['target'] = target
    doc['bufferViews'].append(view)
    data += raw
    return len(doc['bufferViews']) - 1


def add_accessor(doc, data, array, kind, target=34962, minmax=False):
    array = np.ascontiguousarray(array)
    ctype = {np.dtype('float32'): 5126, np.dtype('uint8'): 5121, np.dtype('uint16'): 5123, np.dtype('uint32'): 5125}[array.dtype]
    acc = {'bufferView': add_view(doc, data, array.tobytes(), target), 'componentType': ctype,
           'count': len(array) if array.ndim > 1 else array.size, 'type': kind}
    if minmax:
        acc['min'], acc['max'] = array.min(0).tolist(), array.max(0).tolist()
    doc['accessors'].append(acc)
    return len(doc['accessors']) - 1


def image_of(doc, data, tex_index):
    img = doc['images'][doc['textures'][tex_index]['source']]
    v = doc['bufferViews'][img['bufferView']]
    return Image.open(io.BytesIO(bytes(data[v.get('byteOffset', 0):v.get('byteOffset', 0) + v['byteLength']])))


# ------------------------------------------------------------------ helpers
def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def bilinear(img, u, v):
    h, w = img.shape[:2]
    x = np.clip(u * w - 0.5, 0, w - 1.001)
    y = np.clip(v * h - 0.5, 0, h - 1.001)
    x0, y0 = x.astype(int), y.astype(int)
    fx, fy = (x - x0)[:, None], (y - y0)[:, None]
    return ((img[y0, x0] * (1 - fx) + img[y0, x0 + 1] * fx) * (1 - fy)
            + (img[y0 + 1, x0] * (1 - fx) + img[y0 + 1, x0 + 1] * fx) * fy)


def blur(a, r):
    if r <= 0:
        return a
    sigma = (r, r) if a.ndim == 2 else (r, r, 0)
    return gaussian_filter(a.astype(np.float32), sigma, mode='nearest')


def fill_from(img, known, iters=6):
    """Normalized-convolution inpainting: replace ~known pixels with a smooth continuation of known ones."""
    out = img.copy()
    k = known.astype(np.float32)
    for r in (2, 4, 8, 16, 32, 64)[:iters]:
        num = blur(img * k[..., None], r)
        den = blur(k, r)[..., None]
        est = num / np.maximum(den, 1e-6)
        out = np.where((~known)[..., None] & (den > 1e-3), est, out)
        img = np.where(known[..., None], img, out)
        k = np.maximum(k, (den[..., 0] > 0.15).astype(np.float32))
    return out


def rgb_to_hsv(c):
    mx, mn = c.max(-1), c.min(-1)
    d = mx - mn + 1e-9
    r, g, b = c[..., 0], c[..., 1], c[..., 2]
    h = np.where(mx == r, (g - b) / d % 6, np.where(mx == g, (b - r) / d + 2, (r - g) / d + 4)) * 60
    return h, d / (mx + 1e-9), mx


def srgb(c):
    return np.asarray(c, np.float32)


# ------------------------------------------------------------------ rasterisation into the planar layout
def rasterise(P, tris, uv_new, size, fn):
    """For every texel of the new layout, call fn(tri, bary) and keep the front-most surface. Returns per-texel values."""
    H = W = size
    out, zbuf = None, np.full((H, W), -np.inf)
    px, py = uv_new[:, 0] * W, uv_new[:, 1] * H
    for ti, t in enumerate(tris):
        xs, ys = px[t], py[t]
        x_lo, x_hi = max(int(xs.min()), 0), min(int(np.ceil(xs.max())), W - 1)
        y_lo, y_hi = max(int(ys.min()), 0), min(int(np.ceil(ys.max())), H - 1)
        if x_lo > x_hi or y_lo > y_hi:
            continue
        gx, gy = np.meshgrid(np.arange(x_lo, x_hi + 1) + 0.5, np.arange(y_lo, y_hi + 1) + 0.5)
        d = (ys[1] - ys[2]) * (xs[0] - xs[2]) + (xs[2] - xs[1]) * (ys[0] - ys[2])
        if abs(d) < 1e-12:
            continue
        l0 = ((ys[1] - ys[2]) * (gx - xs[2]) + (xs[2] - xs[1]) * (gy - ys[2])) / d
        l1 = ((ys[2] - ys[0]) * (gx - xs[2]) + (xs[0] - xs[2]) * (gy - ys[2])) / d
        l2 = 1 - l0 - l1
        inside = (l0 >= -2e-3) & (l1 >= -2e-3) & (l2 >= -2e-3)
        if not inside.any():
            continue
        z = l0 * P[t[0], 2] + l1 * P[t[1], 2] + l2 * P[t[2], 2]
        yy, xx, zz = (gy[inside] - 0.5).astype(int), (gx[inside] - 0.5).astype(int), z[inside]
        win = zz > zbuf[yy, xx]
        if not win.any():
            continue
        bary = np.stack([l0[inside][win], l1[inside][win], l2[inside][win]], 1)
        val = fn(ti, bary)
        if out is None:
            out = np.zeros((H, W, val.shape[1]), np.float32)
        out[yy[win], xx[win]] = val
        zbuf[yy[win], xx[win]] = zz[win]
    return out, np.isfinite(zbuf), zbuf


def tangent_frame(Pt, UVt):
    """Per-triangle dP/du, dP/dv (as used by derivative-based normal mapping) and the face normal."""
    e1, e2 = Pt[1] - Pt[0], Pt[2] - Pt[0]
    d1, d2 = UVt[1] - UVt[0], UVt[2] - UVt[0]
    det = d1[0] * d2[1] - d2[0] * d1[1]
    if abs(det) < 1e-14:
        return None
    T = (e1 * d2[1] - e2 * d1[1]) / det
    B = (e2 * d1[0] - e1 * d2[0]) / det
    n = np.cross(e1, e2)
    n /= np.linalg.norm(n) + 1e-12
    return T / (np.linalg.norm(T) + 1e-12), B / (np.linalg.norm(B) + 1e-12), n


# ------------------------------------------------------------------ painting
class Canvas:
    """Planar painting canvas of one side: metres <-> pixels (supersampled)."""

    def __init__(self, sign, base, rough, normal, valid):
        self.sign, self.n = sign, base.shape[0]
        self.base, self.rough, self.normal, self.valid = base, rough, normal, valid
        xs = np.sort([sign * REGION_X[0], sign * REGION_X[1]])
        self.x0, self.x1 = xs
        self.y0, self.y1 = REGION_Y
        ii, jj = np.mgrid[0:self.n, 0:self.n]
        self.X = self.x0 + (jj + 0.5) / self.n * (self.x1 - self.x0)
        self.Y = self.y1 - (ii + 0.5) / self.n * (self.y1 - self.y0)
        self.mm = self.n / ((self.x1 - self.x0) * 1000)     # pixels per mm

    def px(self, x, y):
        return (x - self.x0) / (self.x1 - self.x0) * self.n, (self.y1 - y) / (self.y1 - self.y0) * self.n


def column_curves(c, mask, smooth_mm):
    """Per-column top/bottom (metres) of a mask, smoothed along x. Columns without mask get NaN."""
    top = np.full(c.n, np.nan)
    bot = np.full(c.n, np.nan)
    has = mask.any(0)
    idx = np.arange(c.n)[:, None]
    top[has] = c.Y[np.where(mask, idx, c.n).min(0)[has], 0]
    bot[has] = c.Y[np.where(mask, idx, -1).max(0)[has], 0]
    k = max(1, int(smooth_mm * c.mm))
    for arr in (top, bot):
        good = ~np.isnan(arr)
        if good.sum() > 2:
            fill = np.interp(np.arange(c.n), np.flatnonzero(good), arr[good])
            sm = uniform_filter1d(fill, k, mode='nearest')
            arr[good] = sm[good]
    return top, bot, has


def largest(mask, keep_frac=0.0):
    """Largest connected component, plus any other component at least keep_frac of its size."""
    lab, n = label(mask)
    if n == 0:
        return mask
    sizes = np.bincount(lab.ravel())[1:]
    return np.isin(lab, np.flatnonzero(sizes >= max(sizes.max() * keep_frac, sizes.max() if keep_frac == 0 else 1)) + 1)


def stroke(c, layer, color_layer, x0, y0, ang, length, width, col, alpha, curl=0.0, taper=1.0):
    """Anti-aliased tapered stroke from (x0, y0), drawn into a local bounding box."""
    dx, dy = np.cos(ang), np.sin(ang)
    x1, y1 = x0 + dx * length, y0 + dy * length
    pad = length * (abs(curl) + 0.2) + width * 2
    px0, py0 = c.px(min(x0, x1) - pad, max(y0, y1) + pad)
    px1, py1 = c.px(max(x0, x1) + pad, min(y0, y1) - pad)
    j0, j1 = max(int(px0), 0), min(int(px1) + 1, c.n)
    i0, i1 = max(int(py0), 0), min(int(py1) + 1, c.n)
    if j0 >= j1 or i0 >= i1:
        return
    X, Y = c.X[i0:i1, j0:j1], c.Y[i0:i1, j0:j1]
    s = ((X - x0) * dx + (Y - y0) * dy) / length
    sc = np.clip(s, 0, 1)
    perp = -(X - x0) * dy + (Y - y0) * dx - curl * length * sc ** 2
    w = width * (1 - taper * sc) + width * 0.15
    a = smoothstep(w + c.aa, w - c.aa, np.abs(perp)) * (s > -0.02) * (s < 1.0) * alpha * (1 - 0.5 * sc ** 3)
    region = layer[i0:i1, j0:j1]
    new = np.maximum(region, a)
    gain = (new - region)[..., None]
    color_layer[i0:i1, j0:j1] = color_layer[i0:i1, j0:j1] * (1 - gain / np.maximum(new[..., None], 1e-6)) + np.asarray(col) * (gain / np.maximum(new[..., None], 1e-6))
    layer[i0:i1, j0:j1] = new


def paint_side(c, rng, debug=None):
    base = c.base.copy()
    h, s, v = rgb_to_hsv(base)
    sign = c.sign
    c.aa = 1.0 / (c.mm * 1000)                       # one texel in metres (anti-aliasing width)
    ix, iy = IRIS_C[sign]

    # ---------- measure the old paint
    eye_zone = (np.abs(c.X - ix) < 0.031) & (c.Y > 0.656) & (c.Y < 0.695)
    sclera = eye_zone & (s < 0.18) & (v > 0.70)
    near_iris = eye_zone & (np.hypot(c.X - ix, c.Y - iy) < IRIS_R * 1.35)
    iris_old = near_iris & ((s > 0.35) | (v < 0.5))                      # everything to repaint
    lash_dark = (v < 0.40) & (s > 0.42)
    iris_ap = near_iris & (np.hypot(c.X - ix, c.Y - iy) < IRIS_R * 1.06) & ((((s > 0.42) & (v > 0.36)) | ((v < 0.38) & (s < 0.45))) & ~lash_dark)
    ap = largest(blur((sclera | iris_ap).astype(np.float32), 0.35 * c.mm) > 0.5, keep_frac=0.04)
    ap = binary_fill_holes(ap)
    ap = blur(ap.astype(np.float32), 0.6 * c.mm) > 0.5          # smooth outline
    ap_measured = ap
    up_raw, lo_raw, has_raw = column_curves(c, ap, 1.0)
    cols = np.flatnonzero(has_raw)
    j_in, j_out = (cols.min(), cols.max()) if sign > 0 else (cols.max(), cols.min())   # nasal / temporal corner
    x_in, x_out = c.X[0, j_in], c.X[0, j_out]
    # smooth almond: low-order fits of both lids, pinched together at the canthi
    tc = (c.X[0, cols] - x_in) / (x_out - x_in)
    core = (tc > 0.04) & (tc < 0.96)
    fu = np.polynomial.polynomial.Polynomial.fit(tc[core], up_raw[cols][core], 4)
    fl_ = np.polynomial.polynomial.Polynomial.fit(tc[core], lo_raw[cols][core], 3)
    tt = np.clip((c.X[0] - x_in) / (x_out - x_in), 0, 1)
    has = (tt > 0) & (tt < 1)
    y_in = 0.5 * (fu(0.0) + fl_(0.0)) - 0.0003
    y_out = 0.5 * (fu(1.0) + fl_(1.0)) + 0.0004                        # temporal corner sits slightly higher
    corner_line = y_in + (y_out - y_in) * tt
    pin = np.sqrt(np.clip(smoothstep(0.0, 0.16, tt) * smoothstep(1.0, 0.88, tt), 0, 1))
    up = np.where(has, corner_line + (fu(tt) - corner_line) * pin, np.nan)
    lo = np.where(has, corner_line + (fl_(tt) - corner_line) * pin, np.nan)
    ap = (c.Y < np.nan_to_num(up, nan=-1)[None]) & (c.Y > np.nan_to_num(lo, nan=9)[None]) & has[None]
    ap_soft = np.clip(blur(ap.astype(np.float32), 0.12 * c.mm), 0, 1)
    # per-pixel curve values
    UP = np.broadcast_to(np.nan_to_num(up, nan=-1), c.X.shape)
    LO = np.broadcast_to(np.nan_to_num(lo, nan=-1), c.X.shape)
    in_x = np.broadcast_to(has, c.X.shape)
    t_out = np.clip((c.X - x_in) / (x_out - x_in), 0, 1)          # 0 nasal corner -> 1 temporal corner
    open_h = np.maximum(UP - LO, 1e-5)

    lash_old = (eye_zone | ((np.abs(c.Y - 0.682) < 0.016) & (np.abs(c.X - sign * 0.040) < 0.036))) & (v < 0.62) & (s > 0.30) & ~ap
    brow_zone = (c.Y > 0.692) & (c.Y < 0.722) & (np.abs(c.X - ix) < 0.036)
    brow_old = (brow_zone | ((c.Y > 0.692) & (c.Y < 0.727) & (np.abs(c.X - ix) < 0.030))) & (h > 4) & (h < 38) & (s > 0.42) & (v > 0.18)
    brow_old = binary_fill_holes(blur(brow_old.astype(np.float32), 0.25 * c.mm) > 0.5)
    brow_main = largest(brow_old)
    skin_ref = np.median(base[(~brow_zone) & (~eye_zone) & c.valid & (v > 0.6)], axis=0)
    dist = np.linalg.norm(base - skin_ref, axis=-1)
    near_feature = blur((ap | ap_measured | lash_old | brow_old).astype(np.float32), 1.6 * c.mm) > 0.02
    shards = near_feature & (dist > 0.09)
    defect = ap | ap_measured | iris_old | lash_old | brow_old | shards
    defect = blur(defect.astype(np.float32), 0.25 * c.mm) > 0.05
    known = ~(blur(defect.astype(np.float32), 0.35 * c.mm) > 0.02) & c.valid
    clean = fill_from(base, known)
    m = np.clip(blur(defect.astype(np.float32), 0.3 * c.mm) * 2.0, 0, 1)[..., None]
    out = base * (1 - m) + clean * m
    rough, nrm = c.rough.copy(), c.normal.copy()

    def over(color, alpha, rgh=None, flat=False):
        nonlocal out, rough, nrm
        a = np.clip(alpha, 0, 1)
        out = out * (1 - a[..., None]) + np.asarray(color, np.float32) * a[..., None]
        if rgh is not None:
            rough = rough * (1 - a) + rgh * a
        if flat:
            nrm = nrm * (1 - a[..., None]) + np.array([0.5, 0.5, 1.0], np.float32) * a[..., None]

    def mul(factor, alpha):
        nonlocal out
        a = np.clip(alpha, 0, 1)[..., None]
        out = out * (1 - a + a * np.asarray(factor, np.float32))

    # ---------- lid crease + soft shadow above the lash line
    above = c.Y - UP
    crease_y = 0.0036 + 0.0010 * np.sin(np.pi * t_out)
    corner_fade = smoothstep(0.0, 0.18, t_out) * smoothstep(1.06, 0.80, t_out)
    mul([0.82, 0.68, 0.64], np.exp(-((above - crease_y) / 0.0012) ** 2) * corner_fade * in_x * 0.55)
    mul([0.88, 0.75, 0.70], smoothstep(0.0042, 0.0, above) * (above > 0) * corner_fade * in_x * 0.40)

    # ---------- sclera
    y_rel = np.clip((c.Y - LO) / open_h, 0, 1)
    scl = np.stack([0.95 - 0.05 * (1 - y_rel), 0.945 - 0.06 * (1 - y_rel), 0.94 - 0.04 * (1 - y_rel)], -1)
    scl = scl * (1 - 0.40 * smoothstep(0.50, 1.0, y_rel))[..., None]            # upper-lid shadow
    scl = scl * (1 - 0.24 * smoothstep(0.28, 0.0, np.minimum(t_out, 1 - t_out)))[..., None]
    veins = blur(rng.standard_normal(c.X.shape).astype(np.float32), 0.5 * c.mm)
    scl = scl * (1 - 0.03 * np.clip(veins / (np.abs(veins).max() + 1e-6), -1, 1))[..., None]
    over(scl, ap_soft, 0.10, flat=True)
    car = np.exp(-(((c.X - x_in) * sign - 0.0016) / 0.0018) ** 2 - ((c.Y - (UP * 0.45 + LO * 0.55)) / (open_h * 0.30 + 1e-5)) ** 2)
    over([0.90, 0.60, 0.60], car * ap_soft * 0.85)

    # ---------- iris + pupil
    dx, dy = c.X - ix, c.Y - iy
    r = np.hypot(dx, dy) / IRIS_R
    th = np.arctan2(dy, dx)
    fib = np.zeros_like(r)
    for k, a in ((19, 0.30), (37, 0.25), (61, 0.22), (97, 0.15), (151, 0.08)):
        ph = rng.uniform(0, 2 * np.pi)
        fib += a * np.sin(k * th + ph + 1.2 * np.sin(4 * th + ph) * r)
    crypt = blur(rng.standard_normal(r.shape).astype(np.float32), 0.25 * c.mm)
    crypt /= np.abs(crypt).max() + 1e-6
    amber = np.array([0.72, 0.38, 0.12], np.float32)
    gold = np.array([0.94, 0.68, 0.30], np.float32)
    ring = np.array([0.22, 0.10, 0.04], np.float32)
    lum = 0.78 + 0.18 * fib + 0.08 * crypt
    col = amber[None, None] * lum[..., None]
    collar = np.exp(-((r - (PUPIL_FRAC + 0.12)) / 0.09) ** 2)                 # bright collarette around the pupil
    col = col * (1 - 0.55 * collar[..., None]) + gold * (0.55 * collar)[..., None]
    limbal = smoothstep(0.78, 0.97, r)
    col = col * (1 - limbal[..., None]) + ring * limbal[..., None]
    col = col * (1 - 0.48 * smoothstep(0.32, 0.0, (UP - c.Y) / open_h))[..., None]   # lid shadow on the iris top
    iris_a = smoothstep(1.02, 0.985, r) * ap_soft
    over(col, iris_a, 0.08, flat=True)
    over([0.02, 0.016, 0.018], smoothstep(PUPIL_FRAC + 0.012, PUPIL_FRAC - 0.012, r) * ap_soft, 0.06)

    def glint(cx, cy, rx, ry):
        e = ((c.X - cx) / rx) ** 2 + ((c.Y - cy) / ry) ** 2
        return smoothstep(1.0, 0.45, e)
    over([1, 1, 1], (glint(ix + 0.34 * IRIS_R, iy + 0.34 * IRIS_R, 0.17 * IRIS_R, 0.14 * IRIS_R) * 0.95
                     + glint(ix - 0.30 * IRIS_R, iy - 0.40 * IRIS_R, 0.07 * IRIS_R, 0.055 * IRIS_R) * 0.5) * ap_soft)

    # ---------- upper lash line (lid margin), thicker toward the temporal corner, with a flick
    lash = np.array([0.07, 0.045, 0.040], np.float32)
    thick = 0.00050 + 0.00085 * smoothstep(0.05, 0.85, t_out)
    line = smoothstep(thick + c.aa, thick - c.aa, above) * smoothstep(-0.00035, 0.0, above) * in_x
    over(lash, line * 0.97, 0.55, flat=True)
    layer = np.zeros(c.X.shape, np.float32)
    colr = np.zeros(c.X.shape + (3,), np.float32)
    # flick: tapered stroke leaving the lash line ~1.5 mm before the temporal corner, rising outward
    j_f = int(round(j_out - (j_out - j_in) * 0.06))
    ang_f = np.radians(24) if sign > 0 else np.pi - np.radians(24)
    stroke(c, layer, colr, c.X[0, j_f], up[j_f] + float(thick[0, j_f]) * 0.5, ang_f, 0.0042, 0.00062, lash, 0.97, curl=0.10 * sign, taper=1.0)
    for k in range(90):
        tk = rng.uniform(0.03, 1.0) ** 0.75
        j = int(round(j_in + tk * (j_out - j_in)))
        if np.isnan(up[j]):
            continue
        x0, y0 = c.X[0, j], up[j] + float(thick[0, j]) * 0.6
        ln = (0.0011 + 0.0027 * tk ** 1.3) * rng.uniform(0.8, 1.15)
        ang_deg = 82 - 50 * tk + rng.uniform(-7, 7)
        ang = np.radians(ang_deg) if sign > 0 else np.pi - np.radians(ang_deg)
        stroke(c, layer, colr, x0, y0, ang, ln, 0.00012, lash, rng.uniform(0.75, 0.95), curl=-0.30 * sign * (1 if sign > 0 else -1), taper=0.9)
    over(colr, layer, 0.55)

    # ---------- lower lash line
    below = LO - c.Y
    over([0.34, 0.19, 0.16], smoothstep(0.00042 + c.aa, 0.0001, below) * smoothstep(-0.0003, 0.0, below)
         * smoothstep(0.15, 0.6, t_out) * in_x * 0.55, 0.5)
    layer[:] = 0
    for k in range(18):
        tk = rng.uniform(0.40, 0.97)
        j = int(round(j_in + tk * (j_out - j_in)))
        if np.isnan(lo[j]):
            continue
        ang_deg = -84 + 34 * tk + rng.uniform(-5, 5)
        ang = np.radians(ang_deg) if sign > 0 else np.pi - np.radians(ang_deg)
        stroke(c, layer, colr, c.X[0, j], lo[j] - 0.00015, ang, (0.0005 + 0.0008 * tk) * rng.uniform(0.8, 1.2),
               0.00006, [0.26, 0.15, 0.12], 0.6)
    over(colr, layer)


    # ---------- brows: smooth centreline + designed thickness profile, painted hair by hair
    head_x, tail_x = ix + sign * BROW['head'], ix + sign * BROW['tail']
    centre = np.polynomial.polynomial.Polynomial.fit(np.linspace(0, 1, 5), iy + np.asarray(BROW['profile']), 3)
    thick_max = BROW['thick']
    U = (c.X - head_x) / (tail_x - head_x)
    Uc = np.clip(U, 0, 1)
    half = 0.5 * thick_max * (0.78 + 0.22 * smoothstep(0.0, 0.25, Uc)) * (1 - 0.82 * smoothstep(0.55, 1.0, Uc))
    head_round = np.sqrt(np.clip(U / 0.06, 0, 1))
    half = half * head_round
    yc = centre(Uc) - 0.0004 * smoothstep(0.6, 1.0, Uc)      # tail dips slightly
    # the mesh models the brow as a raised slab shaped like the old paint: hair must cover that footprint and its walls
    slab = blur(binary_fill_holes(brow_main & (c.Y > 0.697)).astype(np.float32), 0.5 * c.mm) > 0.5
    slab = blur(slab.astype(np.float32), 0.3 * c.mm)
    shape = np.clip(slab * 1.6, 0, 1)
    in_slab = slab > 0.2
    brow_mid = np.array([0.60, 0.24, 0.08], np.float32)
    over(brow_mid, shape * 0.85, 0.6)
    layer[:] = 0
    colr[:] = 0
    light = np.array([0.86, 0.43, 0.15], np.float32)
    dark = np.array([0.42, 0.15, 0.05], np.float32)
    n_hairs = 2600
    us = rng.uniform(-0.12, 1.12, n_hairs * 6)
    vs = rng.uniform(-1.6, 1.6, n_hairs * 6)
    placed = 0
    for uu, vv in zip(us, vs):
        if placed >= n_hairs:
            break
        uuc = min(max(uu, 0), 1)
        hh = 1.6 * thick_max * (0.78 + 0.22 * smoothstep(0.0, 0.25, uuc)) * (1 - 0.82 * smoothstep(0.55, 1.0, uuc)) * np.sqrt(min(max(uu / 0.06, 0), 1))
        if hh <= 0 or abs(vv) > 1.0 + 0.15 * rng.random():
            continue
        x0 = head_x + uu * (tail_x - head_x)
        y0 = float(centre(uuc)) + vv * hh - 0.0004 * float(smoothstep(0.6, 1.0, uuc))
        pj, pi = c.px(x0, y0)
        if not (0 <= int(pi) < c.n and 0 <= int(pj) < c.n and in_slab[int(pi), int(pj)]):
            continue
        # hair direction: upward at the head, flowing to the tail, lower hairs point up, upper hairs point down
        base_ang = 68 - 62 * smoothstep(0.0, 0.30, uuc) - 14 * smoothstep(0.6, 1.0, uuc) - 10 * vv
        base_ang += rng.normal(0, 6)
        ang = np.radians(base_ang) if sign > 0 else np.pi - np.radians(base_ang)
        ln = (0.0016 + 0.0012 * rng.random()) * (0.8 if uuc > 0.8 else 1.0)
        mix = rng.random()
        col = light * (1 - mix) + dark * mix
        stroke(c, layer, colr, x0, y0, ang, ln, 0.000075, col, rng.uniform(0.55, 0.95), curl=0.12 * sign * (1 if sign > 0 else -1), taper=0.85)
        placed += 1
    over(colr, layer, 0.65)

    out = np.clip(out, 0, 1)
    if debug is not None:
        Image.fromarray((out * 255).astype(np.uint8)).save(debug / f'paint_{"L" if sign > 0 else "R"}.png')
    good = ~np.isnan(up)
    lids = (c.X[0][good], up[good], float(x_in), float(x_out))
    return out, np.clip(rough, 0, 1), np.clip(nrm, 0, 1), lids


# ------------------------------------------------------------------ main repair
def repair(doc, data, debug=None):
    rng = np.random.default_rng(SEED)
    node = next(n for n in doc['nodes'] if n['name'] == 'Valentina_Face')
    mesh = doc['meshes'][node['mesh']]
    if len(mesh['primitives']) != 1:
        raise ValueError('Expected the single-primitive face; eyes already repainted?')
    prim = mesh['primitives'][0]
    mat = doc['materials'][prim['material']]
    A = prim['attributes']
    P = read(doc, data, A['POSITION']).astype(np.float64)
    UV = read(doc, data, A['TEXCOORD_0']).astype(np.float64)
    VN = read(doc, data, A['NORMAL']).astype(np.float64)
    I = read(doc, data, prim['indices']).reshape(-1, 3).astype(np.int64)

    color = np.asarray(image_of(doc, data, mat['pbrMetallicRoughness']['baseColorTexture']['index']).convert('RGB'), np.float32) / 255
    mr = np.asarray(image_of(doc, data, mat['pbrMetallicRoughness']['metallicRoughnessTexture']['index']).convert('RGB'), np.float32) / 255
    nm = np.asarray(image_of(doc, data, mat['normalTexture']['index']).convert('RGB'), np.float32) / 255

    Pt = P[I]
    fz = np.cross(Pt[:, 1] - Pt[:, 0], Pt[:, 2] - Pt[:, 0])[:, 2]
    moved = np.zeros(len(I), bool)
    side_tris = {}
    for sign in (1, -1):
        ax = Pt[:, :, 0] * sign
        sel = ((ax.min(1) > REGION_X[0]) & (ax.max(1) < REGION_X[1]) & (Pt[:, :, 1].min(1) > REGION_Y[0])
               & (Pt[:, :, 1].max(1) < REGION_Y[1]) & (Pt[:, :, 2].min(1) > 0.06) & ~moved)
        side_tris[sign] = np.flatnonzero(sel)
        moved |= sel

    # new planar UVs (per side halves of a 2:1 atlas)
    def project(Pc):
        rng = np.random.default_rng(SEED)
        n = SIDE_PX * SS
        textures = {}
        vert_uv = {}
        zbufs = {}
        for sign in (1, -1):
            tri_ids = side_tris[sign]
            verts = np.unique(I[tri_ids])
            xs = np.sort([sign * REGION_X[0], sign * REGION_X[1]])
            u_local = (Pc[verts, 0] - xs[0]) / (xs[1] - xs[0])
            v_local = (REGION_Y[1] - Pc[verts, 1]) / (REGION_Y[1] - REGION_Y[0])
            vert_uv[sign] = dict(zip(verts.tolist(), np.stack([u_local, v_local], 1)))
            # local per-side layout for rasterising
            loc = np.zeros((len(Pc), 2))
            loc[verts] = np.stack([u_local, v_local], 1)
            tris = I[tri_ids]

            frames = [tangent_frame(Pc[t], UV[t]) for t in tris]
            frames_new = [tangent_frame(Pc[t], loc[t] * [1, 1]) for t in tris]

            def sample(ti, bary, tris=tris, frames=frames, frames_new=frames_new):
                uv = bary @ UV[tris[ti]]
                col = bilinear(color, uv[:, 0], uv[:, 1])
                rough = bilinear(mr, uv[:, 0], uv[:, 1])[:, 1:2]
                ns = bilinear(nm, uv[:, 0], uv[:, 1]) * 2 - 1
                f, g = frames[ti], frames_new[ti]
                if f is None or g is None:
                    nn = np.tile([0.5, 0.5, 1.0], (len(uv), 1))
                else:
                    T, B, N = f
                    T2, B2, _ = g
                    vec = ns[:, :1] * T + ns[:, 1:2] * B           # tangent-plane perturbation in object space
                    M = np.stack([T2, B2], 1)                      # 3x2
                    xy = np.linalg.lstsq(M, vec.T, rcond=None)[0].T
                    nn = np.concatenate([xy, ns[:, 2:3]], 1)
                    nn /= np.linalg.norm(nn, axis=1, keepdims=True) + 1e-9
                    nn = nn * 0.5 + 0.5
                nz = (bary @ VN[tris[ti]])[:, 2:3]                  # how much the surface faces the camera
                return np.concatenate([col, rough, nn, nz], 1)

            layer, valid, zbuf = rasterise(Pc, tris, loc, n, sample)
            zbufs[sign] = (zbuf, loc)
            base = layer[..., :3]
            # fill texels no triangle covers (gutters) so mip-maps do not bleed black
            base = np.where(valid[..., None], base, fill_from(base, valid))
            rough = np.where(valid, layer[..., 3], fill_from(layer[..., 3:4], valid)[..., 0])
            normal = np.where(valid[..., None], layer[..., 4:7], 0.5)
            normal[~valid] = [0.5, 0.5, 1.0]
            canvas = Canvas(sign, base, rough, normal, valid)
            canvas.nz = np.where(valid, layer[..., 7], 1.0)
            textures[sign] = paint_side(canvas, rng, debug)
        return textures, vert_uv, zbufs

    tri_new = np.concatenate([side_tris[-1], side_tris[1]])
    def classify(Pc, textures, zbufs):
        fin = np.zeros(len(tri_new), bool)
        hidden = np.zeros(len(tri_new), bool)
        off = 0
        for sign in (-1, 1):
            tt = I[side_tris[sign]]
            C = Pc[tt].mean(1)
            fn = np.cross(Pc[tt[:, 1]] - Pc[tt[:, 0]], Pc[tt[:, 2]] - Pc[tt[:, 0]])
            fnz = np.abs(fn[:, 2]) / (np.linalg.norm(fn, axis=1) + 1e-12)
            lx, lu, x_in, x_out = textures[sign][3]
            o = np.argsort(lx)
            above = C[:, 1] - np.interp(C[:, 0], lx[o], lu[o])
            along = (C[:, 0] - x_in) * sign
            span = (x_out - x_in) * sign
            zone = (((above > -0.0004) & (above < 0.0045) & (along > 0.20 * span) & (along < span + 0.008))
                        | ((above > -0.0006) & (above < 0.0080) & (along > 0.70 * span) & (along < span + 0.012)))
            # triangles hidden behind another surface in the front projection cannot be painted by it
            zb, loc = zbufs[sign]
            cuv = loc[tt].mean(1)
            jj = np.clip((cuv[:, 0] * zb.shape[1]).astype(int), 0, zb.shape[1] - 1)
            ii = np.clip((cuv[:, 1] * zb.shape[0]).astype(int), 0, zb.shape[0] - 1)
            occluded = C[:, 2] < zb[ii, jj] - 0.0006
            fin[off:off + len(tt)] = zone & ((fnz < 0.60) | occluded)
            hidden[off:off + len(tt)] = occluded & ~zone
            off += len(tt)
        return fin, hidden

    # pass 1: find the modelled lash spikes, melt them into the lid surface (Taubin smoothing on the welded mesh,
    # so UV-seam duplicates stay together), then project and paint again on the cleaned shape.
    textures, vert_uv, zbufs = project(P)
    fin1, _ = classify(P, textures, zbufs)
    key = np.round(P, 6)
    _, weld = np.unique(key, axis=0, return_inverse=True)
    weld = weld.ravel()
    nw = weld.max() + 1
    Q = np.zeros((nw, 3))
    Q[weld] = P
    E = np.concatenate([weld[I[:, [0, 1]]], weld[I[:, [1, 2]]], weld[I[:, [2, 0]]]])
    E = np.unique(np.sort(E, 1), axis=0)
    spike = np.zeros(nw, bool)
    spike[weld[I[tri_new[fin1]]].ravel()] = True
    ring = spike.copy()
    ring[E[spike[E[:, 0]], 1]] = True
    ring[E[spike[E[:, 1]], 0]] = True
    deg = np.bincount(E.ravel(), minlength=nw).astype(float)
    for k in range(24):
        acc = np.zeros_like(Q)
        np.add.at(acc, E[:, 0], Q[E[:, 1]])
        np.add.at(acc, E[:, 1], Q[E[:, 0]])
        lap = acc / np.maximum(deg, 1)[:, None] - Q
        Q[ring] += (0.6 if k % 2 == 0 else -0.62) * lap[ring]
    P_old = P
    P = Q[weld]
    moved_v = ring[weld]
    print(f'lash spikes smoothed: {int(spike.sum())} welded vertices (+ring {int(ring.sum())}), '
          f'max move {np.linalg.norm(P - P_old, axis=1).max() * 1000:.2f} mm')
    # normals of the moved vertices from the new geometry
    fnrm = np.cross(P[I[:, 1]] - P[I[:, 0]], P[I[:, 2]] - P[I[:, 0]])
    vn_w = np.zeros((nw, 3))
    for k in range(3):
        np.add.at(vn_w, weld[I[:, k]], fnrm)
    vn_w /= np.linalg.norm(vn_w, axis=1, keepdims=True) + 1e-12
    VN = np.where(moved_v[:, None], vn_w[weld], VN)
    textures, vert_uv, zbufs = project(P)

    def down(a):
        im = a if a.ndim == 3 else a[..., None]
        h, w, ch = im.shape
        return im.reshape(h // SS, SS, w // SS, SS, ch).mean((1, 3))

    # x<0 side on the left half, x>0 on the right half
    col = np.concatenate([down(textures[-1][0]), down(textures[1][0])], 1)
    rgh = np.concatenate([down(textures[-1][1]), down(textures[1][1])], 1)[..., 0]
    nrm = np.concatenate([down(textures[-1][2]), down(textures[1][2])], 1)
    # reserved lash swatch (top-right corner, outside the face projection) for the modelled lash fins
    sw = FIN_SWATCH
    col[:sw, -sw:] = np.array([0.075, 0.048, 0.042], np.float32)
    skin_tone = np.median(col[col.shape[0] // 2:, col.shape[1] // 2 + 50:col.shape[1] // 2 + 300].reshape(-1, 3), axis=0)
    col[:sw, -2 * sw:-sw] = skin_tone                    # skin swatch for occluded fold triangles
    rgh[:sw, -2 * sw:] = 0.55
    nrm[:sw, -2 * sw:] = [0.5, 0.5, 1.0]
    mr_img = np.stack([np.zeros_like(rgh), rgh, np.zeros_like(rgh)], -1)

    def png(a):
        buf = io.BytesIO()
        Image.fromarray((np.clip(a, 0, 1) * 255 + 0.5).astype(np.uint8)).save(buf, 'PNG', optimize=True)
        return buf.getvalue()

    if debug is not None:
        Image.fromarray((col * 255).astype(np.uint8)).save(debug / 'eyes_color.png')
    tex_ids = []
    for name, arr in (('valentina_eyes_color', col), ('valentina_eyes_mr', mr_img), ('valentina_eyes_normal', nrm)):
        doc['images'].append({'name': name, 'mimeType': 'image/png', 'bufferView': add_view(doc, data, png(arr))})
        doc['textures'].append({'sampler': doc['textures'][mat['pbrMetallicRoughness']['baseColorTexture']['index']].get('sampler', 0),
                                'source': len(doc['images']) - 1})
        tex_ids.append(len(doc['textures']) - 1)
    new_mat = json.loads(json.dumps(mat))
    new_mat['name'] = 'Valentina_Eyes'
    new_mat['pbrMetallicRoughness']['baseColorTexture'] = {'index': tex_ids[0]}
    new_mat['pbrMetallicRoughness']['metallicRoughnessTexture'] = {'index': tex_ids[1]}
    new_mat['normalTexture'] = {'index': tex_ids[2]}
    doc['materials'].append(new_mat)

    # ---- split the primitive
    # lash fins: steep triangles just above / beyond the upper lid. A front projection cannot texture them (they overlap
    # other surfaces), so they get their own vertices mapped onto the solid lash swatch.
    fin, hidden = classify(P, textures, zbufs)
    verts = np.unique(I[tri_new])
    remap = -np.ones(len(P), np.int64)
    remap[verts] = np.arange(len(verts))
    fin_src = np.unique(I[tri_new[fin]])
    fin_remap = -np.ones(len(P), np.int64)
    fin_remap[fin_src] = len(verts) + np.arange(len(fin_src))
    hid_src = np.unique(I[tri_new[hidden]])
    hid_remap = -np.ones(len(P), np.int64)
    hid_remap[hid_src] = len(verts) + len(fin_src) + np.arange(len(hid_src))
    all_src = np.concatenate([verts, fin_src, hid_src])
    uv_new = np.zeros((len(all_src), 2))
    for sign, half in ((-1, 0.0), (1, 0.5)):
        for vi, (uu, vv) in vert_uv[sign].items():
            uv_new[remap[vi]] = [half + uu * 0.5, vv]
    uv_new[len(verts):len(verts) + len(fin_src)] = [1 - FIN_SWATCH / 2 / col.shape[1], FIN_SWATCH / 2 / col.shape[0]]
    uv_new[len(verts) + len(fin_src):] = [1 - 1.5 * FIN_SWATCH / col.shape[1], FIN_SWATCH / 2 / col.shape[0]]
    local_idx = remap[I[tri_new]]
    local_idx[fin] = fin_remap[I[tri_new[fin]]]
    local_idx[hidden] = hid_remap[I[tri_new[hidden]]]
    print(f'lash fins: {fin.sum()} triangles; hidden folds: {hidden.sum()} triangles')
    verts = all_src
    # a vertex shared by both halves cannot exist (x sign separates them)
    attrs = {}
    for key, acc in A.items():
        arr = read(doc, data, acc)[verts]
        if key == 'TEXCOORD_0':
            arr = uv_new.astype(np.float32)
        elif key == 'POSITION':
            arr = P[verts].astype(np.float32)          # lash spikes smoothed
        elif key == 'NORMAL':
            arr = VN[verts].astype(np.float32)
        attrs[key] = add_accessor(doc, data, arr, doc['accessors'][acc]['type'], minmax=(key == 'POSITION'))
    targets = []
    for tgt in prim.get('targets', []):
        nt = {}
        for key, acc in tgt.items():
            arr = read(doc, data, acc)[verts].astype(np.float32)
            nt[key] = add_accessor(doc, data, arr, 'VEC3', minmax=True)
        targets.append(nt)
    new_prim = {'attributes': attrs, 'indices': add_accessor(doc, data, local_idx.astype(np.uint32).reshape(-1), 'SCALAR', 34963),
                'material': len(doc['materials']) - 1, 'mode': 4}
    if targets:
        new_prim['targets'] = targets
    keep = I[~moved].astype(np.uint32).reshape(-1)
    prim['indices'] = add_accessor(doc, data, keep, 'SCALAR', 34963)
    mesh['primitives'].append(new_prim)
    print(f'eye/brow primitive: {len(tri_new)} triangles, {len(verts)} vertices; texture {col.shape[1]}x{col.shape[0]}')
    return data


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('source', type=Path)
    ap.add_argument('output', type=Path)
    ap.add_argument('--debug', type=Path)
    args = ap.parse_args()
    if args.source.resolve() == args.output.resolve():
        ap.error('Write to a separate path, then promote it.')
    doc, data = read_glb(args.source)
    data = repair(doc, data, args.debug)
    write_glb(args.output, doc, data)


if __name__ == '__main__':
    main()
