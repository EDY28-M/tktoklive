"""Give Valentina's hands real detail: smooth, fuller fingers and painted nails.

The provisional hands are ~970 triangles each with visible facets, thin fingers and nails that are only grey facets.
This script (NumPy/SciPy, on the published GLB, Body primitive only):
  1. finds each hand (Hand-bone weight), its 5 fingertips (geodesic extremities from the wrist) and the nail facets
     around each tip (the lighter facets of the original paint, refined geometrically);
  2. subdivides the hand twice (edge midpoints, crack-free closure at the wrist), Taubin-smooths away the facets and
     inflates the fingers slightly so they read fuller, then recomputes smooth normals;
  3. bakes detail into COLOR_0 (multiplied by the base texture): warm skin, cavity shading in the creases between
     fingers and at the knuckles, pink fingertips, and nails with a pink bed, a pale free edge and a cuticle line.
Skin weights, UVs and the second colour set are interpolated; nothing outside the hands changes.

Usage:  python3 avatar-pipeline/refine_hands.py in.glb out.glb [--debug-nails]
"""
import argparse
import io
import json
import struct
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.sparse import coo_matrix
from scipy.sparse.csgraph import dijkstra
from scipy.spatial import cKDTree

Image.MAX_IMAGE_PIXELS = None
GLB_MAGIC, CHUNK_JSON, CHUNK_BIN = 0x46546C67, 0x4E4F534A, 0x004E4942
SUBDIV = 2
INFLATE = 0.00055      # m, fuller fingers
SMOOTH_ITERS = 14


def read_glb(path):
    src = path.read_bytes()
    _, _, _, jl, _ = struct.unpack_from('<5I', src)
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
    cols = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4, 'MAT4': 16}[a['type']]
    dtype = {5121: '<u1', 5123: '<u2', 5125: '<u4', 5126: '<f4'}[a['componentType']]
    v = doc['bufferViews'][a['bufferView']]
    return np.frombuffer(bytes(data), dtype, a['count'] * cols, v.get('byteOffset', 0) + a.get('byteOffset', 0)).reshape(-1, cols).copy()


def add_accessor(doc, data, array, kind, ctype_target=34962, normalized=False, minmax=False):
    array = np.ascontiguousarray(array)
    ctype = {np.dtype('float32'): 5126, np.dtype('uint8'): 5121, np.dtype('uint16'): 5123, np.dtype('uint32'): 5125}[array.dtype]
    data += b'\0' * ((-len(data)) % 4)
    doc['bufferViews'].append({'buffer': 0, 'byteOffset': len(data), 'byteLength': array.nbytes, 'target': ctype_target})
    data += array.tobytes()
    acc = {'bufferView': len(doc['bufferViews']) - 1, 'componentType': ctype,
           'count': len(array) if array.ndim > 1 else array.size, 'type': kind}
    if normalized:
        acc['normalized'] = True
    if minmax:
        acc['min'], acc['max'] = array.min(0).tolist(), array.max(0).tolist()
    doc['accessors'].append(acc)
    return len(doc['accessors']) - 1


def bilinear_sample(img, uv):
    h, w = img.shape[:2]
    x = np.clip(uv[:, 0] * w - 0.5, 0, w - 1.001)
    y = np.clip(uv[:, 1] * h - 0.5, 0, h - 1.001)
    x0, y0 = x.astype(int), y.astype(int)
    fx, fy = (x - x0)[:, None], (y - y0)[:, None]
    return ((img[y0, x0] * (1 - fx) + img[y0, x0 + 1] * fx) * (1 - fy)
            + (img[y0 + 1, x0] * (1 - fx) + img[y0 + 1, x0 + 1] * fx) * fy)


def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def welded(P):
    _, w = np.unique(np.round(P, 6), axis=0, return_inverse=True)
    return w.ravel()


def edges_of(T):
    E = np.concatenate([T[:, [0, 1]], T[:, [1, 2]], T[:, [2, 0]]])
    return np.unique(np.sort(E, 1), axis=0)


def vertex_normals(P, I, weld):
    fn = np.cross(P[I[:, 1]] - P[I[:, 0]], P[I[:, 2]] - P[I[:, 0]])
    nw = np.zeros((weld.max() + 1, 3))
    for k in range(3):
        np.add.at(nw, weld[I[:, k]], fn)
    nw /= np.linalg.norm(nw, axis=1, keepdims=True) + 1e-12
    return nw[weld]


# ------------------------------------------------------------------ subdivision with crack-free closure
def subdivide(V, I, region):
    """V: dict of per-vertex float arrays. Splits every edge of region triangles at its midpoint. Edges are matched by
    POSITION (welded), so a triangle across a UV seam is split too and gets its own midpoint with its own UV: no cracks.
    Neighbours touching a split edge are split into 2, 3 or 4 children. Returns V, I, child-region mask."""
    weld = welded(V['POSITION'])
    split = {tuple(e) for e in edges_of(weld[I[region]]).tolist()}
    n0 = len(V['POSITION'])
    mids, pairs = {}, []

    def m(a, b):
        wa, wb = int(weld[a]), int(weld[b])
        if (min(wa, wb), max(wa, wb)) not in split:
            return None
        key = (min(a, b), max(a, b))
        if key not in mids:
            mids[key] = n0 + len(pairs)
            pairs.append(key)
        return mids[key]

    out, out_region = [], []
    for t, reg in zip(I.tolist(), region.tolist()):
        a, b, c = t
        ab, bc, ca = m(a, b), m(b, c), m(c, a)
        k = (ab is not None) + (bc is not None) + (ca is not None)
        if k == 0:
            out.append(t); out_region.append(False)
        elif k == 3:
            out += [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
            out_region += [reg] * 4
        else:
            for _ in range(3):
                if (k == 1 and ab is not None) or (k == 2 and ab is not None and bc is not None):
                    break
                a, b, c = b, c, a
                ab, bc, ca = bc, ca, ab
            if k == 1:
                out += [[a, ab, c], [ab, b, c]]
            else:
                out += [[a, ab, c], [ab, b, bc], [ab, bc, c]]
            out_region += [reg] * (2 if k == 1 else 3)
    E = np.asarray(pairs, np.int64)
    for key in V:
        V[key] = np.concatenate([V[key], 0.5 * (V[key][E[:, 0]] + V[key][E[:, 1]])])
    return V, np.asarray(out, np.int64), np.asarray(out_region, bool)


# ------------------------------------------------------------------ main
def repair(doc, data, debug_nails=False):
    body = next(n for n in doc['nodes'] if n['name'] == 'Valentina_Body')
    prim = doc['meshes'][body['mesh']]['primitives'][0]
    if prim.get('extras', {}).get('handsRefined'):
        raise ValueError('Hands already refined.')
    A = prim['attributes']
    skin = doc['skins'][body['skin']]
    names = [doc['nodes'][j]['name'] for j in skin['joints']]
    jid = {n: i for i, n in enumerate(names)}
    nj = len(names)
    P = read(doc, data, A['POSITION']).astype(np.float64)
    I = read(doc, data, prim['indices']).reshape(-1, 3).astype(np.int64)
    J = read(doc, data, A['JOINTS_0']).astype(np.int64)
    Wt = read(doc, data, A['WEIGHTS_0']).astype(np.float64)
    dense = np.zeros((len(P), nj))
    np.add.at(dense, (np.repeat(np.arange(len(P)), 4), J.ravel()), Wt.ravel())
    col1_acc = doc['accessors'][A['COLOR_1']]
    V = {
        'POSITION': P,
        'NORMAL': read(doc, data, A['NORMAL']).astype(np.float64),
        'TEXCOORD_0': read(doc, data, A['TEXCOORD_0']).astype(np.float64),
        'COLOR_1': read(doc, data, A['COLOR_1']).astype(np.float64),
        'W': dense,
    }
    mat = doc['materials'][prim['material']]
    tex = doc['textures'][mat['pbrMetallicRoughness']['baseColorTexture']['index']]
    img = doc['images'][tex['source']]
    view = doc['bufferViews'][img['bufferView']]
    atlas = np.asarray(Image.open(io.BytesIO(bytes(data[view.get('byteOffset', 0):view.get('byteOffset', 0) + view['byteLength']]))).convert('RGB'), np.float32) / 255
    ibm = read(doc, data, skin['inverseBindMatrices']).reshape(-1, 4, 4).transpose(0, 2, 1)

    hands = {}
    region = np.zeros(len(I), bool)
    for side in ('Left', 'Right'):
        hj = jid[f'mixamorig{side}Hand']
        hw = dense[:, hj]
        reg = (hw[I] > 0.5).all(1)
        region |= reg
        hands[side] = (hj, reg, np.linalg.inv(ibm[hj]))

    # ---- nail detection on the original mesh (texture lighter than the surrounding skin, around each fingertip)
    def sample(uv):
        h, w = atlas.shape[:2]
        return atlas[np.clip((uv[:, 1] * h).astype(int), 0, h - 1), np.clip((uv[:, 0] * w).astype(int), 0, w - 1)]

    weld = welded(P)
    tip_info = {}
    from scipy.sparse.csgraph import connected_components
    for side, (hj, reg, Hm) in hands.items():
        nwid = weld.max() + 1
        Pw = np.zeros((nwid, 3))
        Pw[weld] = P
        loc = (Pw - Hm[:3, 3]) @ Hm[:3, :3]                    # hand-bone frame: +y runs toward the fingertips
        ids = np.unique(weld[I[reg]])
        ymax = loc[ids, 1].max()
        keep = np.zeros(nwid, bool)
        keep[ids] = loc[ids, 1] > 0.62 * ymax                   # past the knuckles the four fingers separate
        T = weld[I[reg]]
        E = np.concatenate([T[:, [0, 1]], T[:, [1, 2]], T[:, [2, 0]]])
        E = E[keep[E[:, 0]] & keep[E[:, 1]]]
        _, lab = connected_components(coo_matrix((np.ones(len(E)), (E[:, 0], E[:, 1])), shape=(nwid, nwid)), directed=False)
        labs, counts = np.unique(lab[keep], return_counts=True)
        fingers = [np.flatnonzero(keep & (lab == l)) for l, c in sorted(zip(labs, counts), key=lambda q: -q[1])[:4] if c > 15]
        sx = 1.0 if side == 'Left' else -1.0
        frames = []
        for comp in fingers:
            tip = comp[np.argmax(loc[comp, 1])]
            X = Pw[comp] - Pw[comp].mean(0)
            axis = np.linalg.svd(X, full_matrices=False)[2][0]
            if axis @ (Pw[tip] - Pw[comp].mean(0)) < 0:
                axis = -axis
            want = np.array([sx, 0.0, 0.0])
            d = want - axis * (want @ axis)
            frames.append((Pw[tip].copy(), axis, d / np.linalg.norm(d), 0.0023))
        # thumb: the forward-most hand vertex outside the four fingers
        rest = ids[~np.isin(ids, np.concatenate(fingers))]
        ttip = rest[np.argmax(Pw[rest, 2])]
        near = rest[(np.linalg.norm(Pw[rest] - Pw[ttip], axis=1) > 0.008) & (np.linalg.norm(Pw[rest] - Pw[ttip], axis=1) < 0.014)]
        taxis = Pw[ttip] - Pw[near].mean(0)
        taxis /= np.linalg.norm(taxis)
        want = np.array([sx * 0.75, 0.0, 0.66])
        d = want - taxis * (want @ taxis)
        frames.append((Pw[ttip].copy(), taxis, d / np.linalg.norm(d), 0.0029))
        tip_info[side] = frames
        print(f'{side}: {len(fingers)} fingers + thumb; finger sizes {[len(c) for c in fingers]}')
    hand_w = np.zeros(len(P))
    for side, (hj, reg, Hm) in hands.items():
        hand_w = np.maximum(hand_w, dense[:, hj])
    V['HANDW'] = hand_w[:, None]

    # ---- subdivide
    for _ in range(SUBDIV):
        V, I, region = subdivide(V, I, region)
    # one more level around the fingertips so the nails get a crisp outline
    tips_all = np.array([f[0] for frames in tip_info.values() for f in frames])
    C = V['POSITION'][I].mean(1)
    near_tip = region & (cKDTree(tips_all).query(C)[0] < 0.011)
    V, I, region = subdivide(V, I, near_tip)
    region = region | (V['HANDW'][I][:, :, 0] > 0.5).all(1)
    P = V['POSITION']
    weld = welded(P)
    nw = weld.max() + 1
    Pw = np.zeros((nw, 3))
    Pw[weld] = P
    Ew = edges_of(weld[I])
    in_region = np.zeros(nw, bool)
    in_region[weld[I[region]].ravel()] = True
    on_border = np.zeros(nw, bool)
    on_border[np.intersect1d(weld[I[region]].ravel(), weld[I[~region]].ravel())] = True
    move = in_region & ~on_border
    deg = np.bincount(Ew.ravel(), minlength=nw).astype(float)

    def laplacian(X):
        acc = np.zeros_like(X)
        np.add.at(acc, Ew[:, 0], X[Ew[:, 1]])
        np.add.at(acc, Ew[:, 1], X[Ew[:, 0]])
        return acc / np.maximum(deg, 1)[:, None] - X

    for k in range(SMOOTH_ITERS):
        Pw[move] += (0.55 if k % 2 == 0 else -0.58) * laplacian(Pw)[move]
    hw_w = np.zeros(nw)
    hw_w[weld] = V['HANDW'][:, 0]
    nrm_w = vertex_normals(Pw[weld], I, weld)
    nrm_wid = np.zeros((nw, 3))
    nrm_wid[weld] = nrm_w
    fade = smoothstep(0.55, 0.95, hw_w) * move
    Pw += nrm_wid * (INFLATE * fade)[:, None]
    for k in range(4):                                        # settle the inflation
        Pw[move] += (0.5 if k % 2 == 0 else -0.52) * laplacian(Pw)[move]
    P = Pw[weld]
    N = vertex_normals(P, I, weld)
    N = np.where(in_region[weld][:, None], N, V['NORMAL'])

    # ---- baked detail into COLOR_0
    nrm_wid[weld] = N
    cav = np.einsum('ij,ij->i', laplacian(Pw), nrm_wid)       # > 0 in creases
    cav = cav / (np.percentile(np.abs(cav[in_region]), 95) + 1e-12)
    # nails: an ellipse on the back of each fingertip in the finger's own frame (PCA axis, pose-derived facing),
    # limited to the same finger by surface distance; the free edge is the part nearest the tip.
    Lw = np.linalg.norm(Pw[Ew[:, 0]] - Pw[Ew[:, 1]], axis=1)
    Gf = coo_matrix((np.concatenate([Lw, Lw]), (np.concatenate([Ew[:, 0], Ew[:, 1]]), np.concatenate([Ew[:, 1], Ew[:, 0]]))),
                    shape=(nw, nw)).tocsr()
    nail_w = np.zeros(nw)
    edge_w = np.zeros(nw)
    tip_w = np.zeros(nw)
    tree_f = cKDTree(Pw)
    for side, frames in tip_info.items():
        for tp, axis, dors, half_w in frames:
            t0 = int(tree_f.query(tp)[1])
            gd = dijkstra(Gf, indices=t0, limit=0.011)
            near = np.flatnonzero(np.isfinite(gd))
            ax = axis / np.linalg.norm(axis)
            dn = dors - ax * (dors @ ax)
            dn /= np.linalg.norm(dn)
            lat_dir = np.cross(ax, dn)
            rel = Pw[near] - Pw[t0]
            lat = rel @ lat_dir
            facing = nrm_wid[near] @ dn
            thumb = half_w > 0.0026
            length, centre, wide = (0.0064, 0.0034, 0.0029) if thumb else (0.0056, 0.0030, 0.0024)
            back = -(rel @ ax)                                   # straight distance behind the tip along the finger
            e = ((back - centre) / (length / 2)) ** 2 + (lat / wide) ** 2
            m = smoothstep(1.10, 0.75, e) * smoothstep(0.10, 0.40, facing)
            nail_w[near] = np.maximum(nail_w[near], m)
            edge_w[near] = np.maximum(edge_w[near], m * smoothstep(0.0016, 0.0006, back))
            tip_w[near] = np.maximum(tip_w[near], smoothstep(0.010, 0.002, gd[near]))
    for _ in range(3):                                         # soften the outline
        acc = np.zeros(nw)
        np.add.at(acc, Ew[:, 0], nail_w[Ew[:, 1]])
        np.add.at(acc, Ew[:, 1], nail_w[Ew[:, 0]])
        nail_w = 0.6 * nail_w + 0.4 * acc / np.maximum(deg, 1)
    nail_v, edge_v, tipness = nail_w[weld], edge_w[weld], tip_w[weld]
    hand = smoothstep(0.55, 0.95, V['HANDW'][:, 0])
    col = np.ones((len(P), 3))
    if debug_nails:
        col[:] = 1
        col[nail_v > 0.5] = [1, 0, 0]

    else:
        warm = np.array([1.0, 0.95, 0.93])
        col = col * (1 - hand[:, None]) + warm * hand[:, None]
        crease = smoothstep(0.25, 0.95, cav[weld]) * hand
        col *= (1 - crease[:, None] * (1 - np.array([0.86, 0.75, 0.73])))
        # fingertips and pads: pink
        col *= (1 - (tipness * hand * (1 - nail_v))[:, None] * (1 - np.array([1.0, 0.87, 0.86])))
        # nails: pink bed, pale free edge at the tip, a soft darker cuticle/side wall around the plate
        bed = smoothstep(0.35, 0.75, nail_v) * hand
        cuticle = np.clip(nail_v * (1 - nail_v) * 4, 0, 1) * hand * (1 - bed)
        nail_col = np.array([1.0, 0.80, 0.83]) * (1 - edge_v[:, None]) + np.array([1.0, 0.96, 0.94]) * edge_v[:, None]
        col = col * (1 - bed[:, None]) + nail_col * bed[:, None]
        col *= (1 - cuticle[:, None] * (1 - np.array([0.82, 0.68, 0.68])))
    col = np.clip(col, 0, 1)

    # ---- skin weights: subdivision interpolates them piecewise-linearly; relax the wrist blend band so the gradient is
    # even (no local stretch hot spots when the wrist flexes). The whole blend band is relaxed, inside and outside the
    # subdivided area, so no step appears at its border. Only vertices already blending are touched.
    Wd = V['W']
    Ww = np.zeros((nw, Wd.shape[1]))
    Ww[weld] = Wd
    band = np.zeros(nw, bool)
    band[weld] = (V['HANDW'][:, 0] > 0.01) & (V['HANDW'][:, 0] < 0.99)
    support = Ww > 1e-4                                         # never spread a bone onto vertices it did not touch
    for _ in range(30):
        acc = np.zeros_like(Ww)
        np.add.at(acc, Ew[:, 0], Ww[Ew[:, 1]])
        np.add.at(acc, Ew[:, 1], Ww[Ew[:, 0]])
        avg = acc / np.maximum(deg, 1)[:, None]
        Ww[band] = (0.5 * Ww[band] + 0.5 * avg[band]) * support[band]
        Ww /= Ww.sum(1, keepdims=True)
    Wd = Ww[weld]
    top = np.argsort(-Wd, axis=1)[:, :4]
    tw = np.take_along_axis(Wd, top, 1)
    tw /= tw.sum(1, keepdims=True)
    j_dtype = np.uint8 if doc['accessors'][A['JOINTS_0']]['componentType'] == 5121 else np.uint16

    new = {
        'POSITION': add_accessor(doc, data, P.astype(np.float32), 'VEC3', minmax=True),
        'NORMAL': add_accessor(doc, data, N.astype(np.float32), 'VEC3'),
        'TEXCOORD_0': add_accessor(doc, data, V['TEXCOORD_0'].astype(np.float32), 'VEC2'),
        'COLOR_0': add_accessor(doc, data, np.concatenate([np.round(col * 255), np.full((len(P), 1), 255)], 1).astype(np.uint8), 'VEC4', normalized=True),
        'COLOR_1': add_accessor(doc, data, np.round(np.clip(V['COLOR_1'], 0, 65535)).astype(np.uint16)
                                if col1_acc['componentType'] == 5123 else V['COLOR_1'].astype(np.float32), 'VEC4',
                                normalized=col1_acc.get('normalized', False)),
        'JOINTS_0': add_accessor(doc, data, top.astype(j_dtype), 'VEC4'),
        'WEIGHTS_0': add_accessor(doc, data, tw.astype(np.float32), 'VEC4'),
    }
    prim['attributes'] = new
    prim['indices'] = add_accessor(doc, data, I.astype(np.uint32).reshape(-1), 'SCALAR', 34963)
    prim.setdefault('extras', {})['handsRefined'] = True
    print(f'body: {len(P)} vertices, {len(I)} triangles ({int(region.sum())} on the hands)')
    return data


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('source', type=Path)
    ap.add_argument('output', type=Path)
    ap.add_argument('--debug-nails', action='store_true')
    args = ap.parse_args()
    if args.source.resolve() == args.output.resolve():
        ap.error('Write to a separate path, then promote it.')
    doc, data = read_glb(args.source)
    data = repair(doc, data, args.debug_nails)
    write_glb(args.output, doc, data)


if __name__ == '__main__':
    main()
