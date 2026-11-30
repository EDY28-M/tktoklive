"""Rebuild provisional mouth contact, articulated lip rails, and localized lip colors."""

import argparse
import hashlib
from collections import defaultdict
from io import BytesIO
import json
from pathlib import Path
import struct
from tempfile import NamedTemporaryFile

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

from polish_placeholder_jaw import CHUNK_BIN, CHUNK_JSON, GLB_MAGIC, load_accessor

JAW_BASE_SHA256 = "8ccba1b8fb14e92f78158a626806c5d087d4e5e347ca8244023c937771faf24c"


def polish(source):
    if hashlib.sha256(source).hexdigest() != JAW_BASE_SHA256:
        raise ValueError(
            "Expected the matching provisional export previously processed by polish_placeholder_jaw.py."
        )
    size = struct.unpack_from("<I", source, 12)[0]
    g = json.loads(source[20 : 20 + size])
    p = memoryview(source)[28 + size :]

    def acc(index):
        return load_accessor(g, p, index)

    base_p = list(g["bufferViews"])
    blocks = [
        bytes(p[v.get("byteOffset", 0) : v.get("byteOffset", 0) + v["byteLength"]])
        for v in base_p
    ]

    def replace_view(k, arr):
        data = arr if isinstance(arr, bytes) else np.ascontiguousarray(arr).tobytes()
        if k is None:
            k = len(blocks)
            blocks.append(data)
            g["bufferViews"].append({"buffer": 0, "byteLength": len(data)})
        else:
            blocks[k] = data
        return k

    def patch_accessor(k, arr):
        a = g["accessors"][k]
        arr = np.ascontiguousarray(arr, dtype="<f4")
        if "max" in a:
            a["max"] = arr.max(0).tolist()
            a["min"] = arr.min(0).tolist()
        if "bufferView" in a:
            assert a.get("byteOffset", 0) == 0
            replace_view(a["bufferView"], arr)
        else:
            sp = a.get("sparse", {})
            ix = np.flatnonzero(np.any(np.abs(arr) > 1e-7, axis=1)).astype("<u2")
            vals = arr[ix]
            a["sparse"] = {
                "count": len(ix),
                "indices": {
                    "bufferView": replace_view(
                        sp.get("indices", {}).get("bufferView"), ix
                    ),
                    "componentType": 5123,
                },
                "values": {
                    "bufferView": replace_view(
                        sp.get("values", {}).get("bufferView"), vals
                    )
                },
            }

    def norm(x):
        return x / np.maximum(1e-20, np.linalg.norm(x, axis=1, keepdims=True))

    def smooth(a, b, x):
        t = np.clip((x - a) / (b - a), 0, 1)
        return t * t * (3 - 2 * t)

    face = g["meshes"][1]
    skin = face["primitives"][0]
    names = face["extras"]["targetNames"]
    srcP = acc(skin["attributes"]["POSITION"]).copy()
    srcN = acc(skin["attributes"]["NORMAL"]).copy()
    # Weld only for analysis; preserve every export vertex, UV seam and index when writing.
    P, selected, rev = np.unique(srcP, axis=0, return_index=True, return_inverse=True)
    triangles = acc(skin["indices"]).reshape(-1, 3)
    wI = rev[triangles]
    es = np.sort(np.concatenate([wI[:, [0, 1]], wI[:, [1, 2]], wI[:, [2, 0]]]), axis=1)
    edges, cnt = np.unique(es, axis=0, return_counts=True)
    sel = (
        (np.abs(P[:, 0] + 0.0022) < 0.05)
        & (P[:, 1] > 0.585)
        & (P[:, 1] < 0.631)
        & (P[:, 2] > 0.129)
    )
    adj = defaultdict(list)
    for a, b in edges[cnt == 1]:
        if sel[a] and sel[b]:
            adj[a].append(b)
            adj[b].append(a)
    seen = set()
    components = []
    for x in adj:
        if x in seen:
            continue
        pending = [x]
        comp = []
        while pending:
            y = pending.pop()
            if y in seen:
                continue
            seen.add(y)
            comp.append(y)
            pending.extend(adj[y])
        components.append(comp)
    ring = np.asarray(max(components, key=len))
    assert len(ring) == 234, len(ring)
    L, R = (ring[np.argmin(P[ring, 0])], ring[np.argmax(P[ring, 0])])

    def routes(s):
        if s[-1] == R:
            return [s]
        return [r for a in adj[s[-1]] if a not in s for r in routes(s + [a])]

    rs = routes([L])
    assert len(rs) == 2
    upper = max(rs, key=lambda r: P[r, 1].mean())
    sign = np.full(len(P), -1.0)
    sign[upper] = 1.0
    # Keep corners and adjacent topology; make both lips share one continuous 3-D crease instead of 5.5 mm depth mismatch.
    X, Y, Z = P.T
    mid = (X[L] + X[R]) / 2
    xx = X - mid
    ux = np.abs(xx) / ((X[R] - X[L]) / 2)
    belt = 1 - np.clip(ux, 0, 1) ** 2
    arc = 0.61315 + 0.00195 * np.minimum(ux, 1.0) ** 2
    zarc = (
        0.16545
        - 0.01735 * np.minimum(ux, 1.0) ** 2
        - 0.00120 * np.minimum(ux, 1.0) ** 4
    )
    gap = -0.00034 * belt
    neutral = P.copy()
    neutral[:, 1] = arc + sign * gap * 0.5
    neutral[:, 2] = zarc + sign * 0.00010 * belt
    fade = np.ones_like(X)
    # Harmonic, bounded correction over the existing welded surface. Never traverse non-mesh Euclidean neighbors.
    src = np.r_[edges[:, 0], edges[:, 1]]
    dst = np.r_[edges[:, 1], edges[:, 0]]
    near = np.zeros(len(P), bool)
    near[ring] = True
    for _ in range(10):
        step = np.zeros(len(P), bool)
        np.logical_or.at(step, src, near[dst])
        near |= step
    near[ring] = False
    members = np.flatnonzero(near)
    inner = near[src]
    local_src = src[inner]
    local_dst = dst[inner]
    deg = np.bincount(local_src, minlength=len(P))[members, None]

    def extend(d):
        q = np.zeros_like(P)
        q[ring] = d[ring]
        for _ in range(95):
            accum = np.zeros_like(q)
            np.add.at(accum, local_src, q[local_dst])
            q[members] = accum[members] / deg
        return q

    def normals(V):
        pos = V[wI]
        tri = np.cross(pos[:, 1] - pos[:, 0], pos[:, 2] - pos[:, 0])
        n = np.zeros_like(V)
        for c in range(3):
            np.add.at(n, wI[:, c], tri)
        return norm(n)

    baseGeomN = normals(P)
    baseShift = extend((neutral - P) * fade[:, None])
    newP = P + baseShift
    newGeomN = normals(newP)
    baseNd = (newGeomN - baseGeomN)[rev]
    baseChanged = np.max(np.abs(baseNd), axis=1) > 1e-7
    newN = srcN.copy()
    newN[baseChanged] = norm(srcN[baseChanged] + baseNd[baseChanged])
    patch_accessor(skin["attributes"]["POSITION"], newP[rev])
    patch_accessor(skin["attributes"]["NORMAL"], newN)
    # Smooth, coordinated jaw/viseme rails. Shared side actions preserve contact; opening/rounding gain separate heights.
    E = belt**1.35
    sideL = smooth(-0.009, 0.024, xx)
    sideR = smooth(-0.009, 0.024, -xx)
    cu = belt**1.0
    zero = np.zeros(len(P))

    def vec(x=0.0, y=0.0, z=0.0):
        return np.broadcast_arrays(np.asarray(x), np.asarray(y), np.asarray(z), zero)[
            :3
        ]

    deltas = {
        "jawOpen": vec(
            x=-0.085 * xx * E,
            y=np.where(sign > 0, 0.00155, -0.0170) * belt**1.65,
            z=np.where(sign > 0, 0, -0.0080) * belt**1.65,
        ),
        "mouthFunnel": vec(
            x=-0.48 * xx,
            y=np.where(sign > 0, 0.0050, -0.0060) * belt**2.65,
            z=0.0048 * E,
        ),
        "mouthPucker": vec(
            x=-0.51 * xx,
            y=np.where(sign > 0, 0.00155, -0.00175) * (belt**2.2),
            z=0.0060 * E,
        ),
        "mouthClose": vec(y=-sign * 0.00010 * belt, z=0.0004 * E),
        "mouthRollLower": vec(y=-sign * 0.00006 * belt, z=-0.0013 * E),
        "mouthRollUpper": vec(y=-sign * 0.00006 * belt, z=-0.0013 * E),
        "mouthShrugLower": vec(y=0.0014 * E, z=0.0011 * E),
        "mouthShrugUpper": vec(y=0.0014 * E, z=0.0011 * E),
    }
    for side, d, F in (("Left", 1, sideL), ("Right", -1, sideR)):
        deltas["mouthStretch" + side] = vec(
            x=d * 0.0042 * F, y=0.0005 * F, z=-0.0014 * F
        )
        deltas["mouthPress" + side] = vec(
            x=-d * 0.0008 * F, y=-sign * 0.00007 * belt * F, z=0.0017 * F
        )
        deltas["mouthSmile" + side] = vec(x=d * 0.0028 * F, y=0.0050 * F, z=-0.0018 * F)
        deltas["mouthFrown" + side] = vec(
            x=d * 0.0009 * F, y=-0.0048 * F, z=-0.0011 * F
        )
        deltas["mouthUpperUp" + side] = vec(y=np.where(sign > 0, 0.0035, 0) * F * cu)
        deltas["mouthLowerDown" + side] = vec(y=np.where(sign < 0, -0.0043, 0) * F * cu)

    for k, t in enumerate(skin["targets"]):
        name = names[k]
        # Recompute geometry-normal change on affected faces; preserve original artist/split normals elsewhere.
        old = acc(t["POSITION"]).copy()
        baseOld = old[selected]
        if name in deltas:
            # Use full correction in central area, where open contour is visible, retaining original corner-side motion.
            f = (
                np.ones_like(X)
                if name
                in {
                    "mouthFunnel",
                    "mouthPucker",
                    "mouthClose",
                    "mouthRollLower",
                    "mouthRollUpper",
                }
                else 1 - smooth(0.022, 0.033, np.abs(X + 0.0022))
            )
            shift = extend((np.column_stack(deltas[name]) - baseOld) * f[:, None])
            out = old + shift[rev]
            patch_accessor(t["POSITION"], out)
        else:
            out = old
        if "NORMAL" in t:
            oldN = acc(t["NORMAL"]).copy()
            movedNd = (normals(newP + out[selected]) - normals(P + baseOld))[rev]
            changed = np.max(np.abs(movedNd - baseNd), axis=1) > 1e-6
            nout = oldN.copy()
            nout[changed] = (
                norm(srcN[changed] + oldN[changed] + movedNd[changed]) - newN[changed]
            )
            patch_accessor(t["NORMAL"], nout)

    # Put the front cavity surface behind the tooth rows and make it low-albedo and matte.
    cavity = g["meshes"][4]["primitives"][0]
    cpos = acc(cavity["attributes"]["POSITION"]).copy()
    cpos[:, 0] = -0.0022 + (cpos[:, 0] + 0.0022) * 1.14
    cpos[:, 1] = 0.613 + (cpos[:, 1] - 0.613) * 1.28 - 0.001
    cpos[:, 2] -= 0.009
    patch_accessor(cavity["attributes"]["POSITION"], cpos)
    mat = g["materials"][cavity["material"]]["pbrMetallicRoughness"]
    mat.update(
        baseColorFactor=[0.044, 0.0085, 0.012, 1.0],
        roughnessFactor=0.91,
        metallicFactor=0.0,
    )

    # Shorter, warm tooth arcs tucked behind the closed lips. Keep separate upper/lower jaw articulation.
    mouth = g["meshes"][4]
    dent = mouth["primitives"][1]
    tp = acc(dent["attributes"]["POSITION"]).copy()
    lower = (
        np.linalg.norm(acc(dent["targets"][names.index("jawOpen")]["POSITION"]), axis=1)
        > 0.001
    )
    tp[:, 0] = -0.0022 + (tp[:, 0] + 0.0022) * np.where(lower, 0.76, 0.84)
    tp[:, 1] = np.where(
        lower,
        0.6098 + (tp[:, 1] - 0.61654) * 0.56,
        0.61465 + (tp[:, 1] - 0.61320) * 0.45,
    )
    tp[:, 2] -= 0.0017
    patch_accessor(dent["attributes"]["POSITION"], tp)
    g["materials"][dent["material"]]["pbrMetallicRoughness"].update(
        baseColorFactor=[0.66, 0.55, 0.44, 1.0],
        metallicFactor=0.0,
        roughnessFactor=0.59,
    )
    tongue = mouth["primitives"][2]
    tip = acc(tongue["attributes"]["POSITION"]).copy()
    tip[:, 1] += 0.0010
    tip[:, 2] += 0.0015
    patch_accessor(tongue["attributes"]["POSITION"], tip)
    g["materials"][tongue["material"]]["pbrMetallicRoughness"].update(
        baseColorFactor=[0.26, 0.061, 0.073, 1.0],
        metallicFactor=0.0,
        roughnessFactor=0.64,
    )

    def bake_lip_region():
        # Paint onto the existing UV charts; only selected front-of-mouth triangles are affected.
        mat = g["materials"][skin["material"]]

        def imgref(t):
            return g["images"][g["textures"][t]["source"]]

        a = imgref(mat["pbrMetallicRoughness"]["baseColorTexture"]["index"])
        n = imgref(mat["normalTexture"]["index"])
        orig = np.asarray(Image.open(BytesIO(blocks[a["bufferView"]])).convert("RGB"))
        H, W = orig.shape[:2]
        oren = np.asarray(Image.open(BytesIO(blocks[n["bufferView"]])).convert("RGB"))
        Hn, Wn = oren.shape[:2]
        C = orig.copy()
        N = oren.copy()
        UV = acc(skin["attributes"]["TEXCOORD_0"])
        xyz = srcP[triangles]
        warped = newP[rev][triangles]
        cen = xyz.mean(1)
        pick = (
            (np.abs(cen[:, 0] + 0.0022) < 0.045)
            & (cen[:, 1] > 0.580)
            & (cen[:, 1] < 0.631)
            & (cen[:, 2] > 0.133)
        )
        localUV = UV[triangles]
        V = orig[
            np.clip((UV[:, 1] * (H - 1)).astype(int), 0, H - 1),
            np.clip((UV[:, 0] * (W - 1)).astype(int), 0, W - 1),
        ]

        def sample_skin(Y):
            samples = (
                (np.abs(srcP[:, 0] + 0.0022) > 0.035)
                & (np.abs(srcP[:, 0] + 0.0022) < 0.046)
                & (np.abs(srcP[:, 1] - Y) < 0.0025)
                & (srcP[:, 2] > 0.133)
                & (V[:, 0] > 170)
                & (V[:, 1] > 140)
            )
            return (
                np.median(V[samples], axis=0)
                if samples.any()
                else np.array([234, 186, 166])
            )

        yl = np.linspace(0.581, 0.631, 13)
        ys = np.array([sample_skin(y) for y in yl])
        masks = []
        for T, Ca in ((orig, C), (oren, N)):
            H, W = T.shape[:2]
            score = np.zeros((H, W), np.float32)
            is_normal = T is oren
            for ti in np.flatnonzero(pick):
                A = localUV[ti] * np.array([W - 1, H - 1])
                ll = np.floor(np.min(A, axis=0)).astype(int)
                hh = np.ceil(np.max(A, axis=0)).astype(int) + 1
                x0, y0 = np.maximum(ll, 0)
                x1, y1 = np.minimum(hh, [W, H])
                if x1 <= x0 or y1 <= y0 or (x1 - x0) * (y1 - y0) > 200000:
                    continue
                v0 = A[1] - A[0]
                v1 = A[2] - A[0]
                den = v0[0] * v1[1] - v0[1] * v1[0]
                if abs(den) < 1e-10:
                    continue
                Xg, Yg = np.meshgrid(
                    np.arange(x0, x1) + 0.5 - A[0, 0], np.arange(y0, y1) + 0.5 - A[0, 1]
                )
                p0 = (Xg * v1[1] - Yg * v1[0]) / den
                p1 = (Yg * v0[0] - Xg * v0[1]) / den
                valid = (p0 >= -0.018) & (p1 >= -0.018) & (p0 + p1 <= 1.018)
                ix, iy = np.nonzero(valid)
                if len(ix) == 0:
                    continue
                s = p0[valid, None]
                t = p1[valid, None]
                pos = (
                    warped[ti, 0]
                    + s * (warped[ti, 1] - warped[ti, 0])
                    + t * (warped[ti, 2] - warped[ti, 0])
                )
                prev = (
                    xyz[ti, 0]
                    + s * (xyz[ti, 1] - xyz[ti, 0])
                    + t * (xyz[ti, 2] - xyz[ti, 0])
                )
                x, y, z = (pos - np.array([mid, 0, 0])).T
                u = np.clip(np.abs(x) / 0.0345, 0, 1)
                cap = 1 - u * u
                y0id = iy + x0
                x0id = ix + y0
                strength = (
                    (1 - smooth(0.033, 0.044, np.abs(x)))
                    * smooth(0.584, 0.593, prev[:, 1])
                    * (1 - smooth(0.623, 0.631, prev[:, 1]))
                    * smooth(0.132, 0.144, prev[:, 2])
                )
                accept = strength > score[x0id, y0id]
                if not accept.any():
                    continue
                x, y, u, cap, strength, x0id, y0id = [
                    v[accept] for v in (x, y, u, cap, strength, x0id, y0id)
                ]
                original = T[x0id, y0id].astype(float)
                if is_normal:
                    desired = np.broadcast_to(
                        np.array([127.5, 127.5, 254.9]), original.shape
                    )
                    strength *= 0.90
                else:
                    line = 0.61315 + 0.00195 * u * u
                    above = y >= line
                    Cupid = 0.0018 * np.exp(
                        -(((np.abs(x) - 0.0068) / 0.0050) ** 2)
                    ) - 0.00115 * np.exp(-((x / 0.0037) ** 2))
                    hu = (0.0057 + Cupid) * cap**0.75
                    hd = 0.01125 * cap**1.25
                    h = np.where(above, hu, hd)
                    frac = np.abs(y - line) / np.maximum(0.0001, h)
                    lip = (1 - smooth(0.63, 1.18, frac)) * (1 - smooth(0.89, 1.0, u))
                    shadow = (1 - smooth(0.00004, 0.00105, np.abs(y - line))) * cap
                    natural = np.stack(
                        [np.interp(y, yl, ys[:, ci]) for ci in range(3)], axis=1
                    )
                    # A small stylized warm velvet lip; color stays deepest at the inner vermilion edge.
                    rim = 1 - smooth(0, 0.82, frac)
                    base = np.where(
                        above[:, None],
                        np.array([188, 111, 105]),
                        np.array([193, 115, 112]),
                    ).astype(float)
                    base -= rim[:, None] * np.array([22, 21, 20])
                    # Lower lip rolls into the chin through a restrained, textured highlight.
                    light = np.where(above, 0.0, np.exp(-((frac - 0.55) / 0.24) ** 2))
                    base += light[:, None] * np.array([4, 4, 4])
                    warm = natural * (1 - lip[:, None]) + base * lip[:, None]
                    warm = (
                        warm * (1 - shadow[:, None] * 0.24)
                        + np.array([137, 69, 70]) * shadow[:, None] * 0.24
                    )
                    # Keep subtle texture on the vermilion without reintroducing its baked dark edge.
                    fine = np.clip(original - natural, -9.0, 9.0) * 0.23
                    desired = warm + fine * (1 - 0.70 * lip[:, None])
                score[x0id, y0id] = strength
                Ca[x0id, y0id] = np.clip(
                    original + (desired - original) * strength[:, None], 0, 255
                ).astype(np.uint8)
            # Keep the authored color through bilinear/MIP footprints at existing UV chart edges.
            # Stage sampling sees spurious white zigzags if the first neighboring texel is still the
            # original skin color; fill three pixels of gutter without crossing protected UV islands.
            added = np.argwhere(score > 0)
            for _ in range(3):
                children = []
                for dr, dc in (
                    (-1, 0),
                    (1, 0),
                    (0, -1),
                    (0, 1),
                    (-1, -1),
                    (-1, 1),
                    (1, -1),
                    (1, 1),
                ):
                    R, Cc = added.T
                    rr = R + dr
                    cc = Cc + dc
                    good = (rr >= 0) & (rr < H) & (cc >= 0) & (cc < W)
                    R, Cc, rr, cc = [v[good] for v in (R, Cc, rr, cc)]
                    good = score[rr, cc] == 0
                    R, Cc, rr, cc = [v[good] for v in (R, Cc, rr, cc)]
                    Ca[rr, cc] = Ca[R, Cc]
                    score[rr, cc] = score[R, Cc] * 0.8
                    if len(rr):
                        children.append(np.column_stack((rr, cc)))
                if not children:
                    break
                added = np.concatenate(children)
            masks.append(score > 0)
        # A few body/hair UV edge pixels share the same packed atlas. Guard every original triangle
        # footprint (and sampling gutter) on other meshes before replacing any image bytes.
        for mk, T, Ca in zip(masks, (orig, oren), (C, N)):
            H, W = mk.shape
            protect = Image.new("L", (W, H))
            draw = ImageDraw.Draw(protect)
            for j in (0, 2, 3):
                for part in g["meshes"][j]["primitives"]:
                    if "TEXCOORD_0" not in part["attributes"]:
                        continue
                    coord = acc(part["attributes"]["TEXCOORD_0"])
                    idx = acc(part["indices"]).reshape(-1, 3)
                    pts = np.rint(coord[idx] * np.array([W - 1, H - 1])).astype(int)
                    for t_ in pts:
                        draw.polygon([(x, y) for x, y in t_], fill=255)
            mask = np.asarray(protect.filter(ImageFilter.MaxFilter(3))) != 0
            print("protected overlap", int(np.sum(mk & mask)))
            Ca[mask] = T[mask]
            mk[mask] = False
        for q, im in ((a, C), (n, N)):
            out = BytesIO()
            Image.fromarray(im).save(out, format="PNG", compress_level=6)
            q["mimeType"] = "image/png"
            replace_view(q["bufferView"], out.getvalue())
        print("texture pixel coverage", [(m.shape, int(np.sum(m))) for m in masks])

    bake_lip_region()

    binary = bytearray()
    for v, b in zip(g["bufferViews"], blocks):
        binary.extend(bytes((-len(binary)) % 4))
        v["byteOffset"] = len(binary)
        v["byteLength"] = len(b)
        binary.extend(b)
    binary.extend(bytes((-len(binary)) % 4))
    g["buffers"][0]["byteLength"] = len(binary)
    jj = json.dumps(g, separators=(",", ":")).encode()
    jj += b" " * ((-len(jj)) % 4)
    size = 12 + 8 + len(jj) + 8 + len(binary)
    return (
        struct.pack("<5I", GLB_MAGIC, 2, size, len(jj), CHUNK_JSON)
        + jj
        + struct.pack("<2I", len(binary), CHUNK_BIN)
        + binary
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    if args.source.resolve() == args.output.resolve():
        parser.error("Use separate source and output paths.")
    try:
        result = polish(args.source.read_bytes())
    except (OSError, ValueError) as error:
        parser.error(str(error))
    with NamedTemporaryFile(
        dir=args.output.parent, prefix=".lips-", delete=False
    ) as tmp:
        tmp.write(result)
    path = Path(tmp.name)
    path.chmod(0o644)
    path.replace(args.output)


if __name__ == "__main__":
    main()
