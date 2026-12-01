"""Give the rigged Valentina the torso of a newer generation of the same character, keeping her arms, hands and head.

`tetona3d.fbx` is the same design as `IAsistemas.fbx` (same pose and scale: the arms match within ~2 mm) whose intended
change is the chest (deeper V neckline, fuller bust). Re-rigging the whole character for it would throw away the face
split, ARKit keys, mouth, teeth, eyes, arm skinning and hand detail, so only the torso is transplanted:

  * the new model's torso (blazer, blouse, neckline, neck, trousers) replaces the Body's torso as a second primitive
    with its own material and textures; its skin weights are transferred from the current Body by closest point, so
    it deforms exactly like the surface it replaces;
  * the current Body keeps its sleeves and hands (primitive 0, untouched apart from the removed torso triangles);
  * the junction is the upper sleeve (black on black): the new torso continues a little under the kept sleeve and is
    conformed 1.5 mm beneath it there, so there is no gap and nothing pokes through when the arms move;
  * the new model leans back slightly (head ~15 mm behind, arms in place): a posture ramp moves its upper torso
    forward so its neck meets the current head; blend_neck_seam.py then blends the neck as before.

Pipeline (input = refine_hands.py output, i.e. before blend_neck_seam.py):
  Blender -b --factory-startup --python avatar-pipeline/export_mesh_npz.py -- tetona3d.fbx /tmp/tetona
  python3 avatar-pipeline/swap_torso.py select in.glb /tmp/tetona.npz /tmp/tetona_albedo.png /tmp/tetona_keep.npy
  Blender -b --factory-startup --python avatar-pipeline/decimate_selection.py -- tetona3d.fbx /tmp/tetona_keep.npy 90000 /tmp/torso
  python3 avatar-pipeline/swap_torso.py build in.glb /tmp/torso out.glb
  python3 avatar-pipeline/blend_neck_seam.py out.glb final.glb
"""
import argparse
import copy
import io
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.spatial import cKDTree

from refine_hands import add_accessor, read, read_glb, smoothstep, welded, write_glb

Image.MAX_IMAGE_PIXELS = None

POSTURE = np.array([-0.0001, -0.0050, 0.0149])     # new-model face -> current face offset (fitted), ramped in on y
NECK_CUT = 0.570                                    # new triangles above this belong to its head (front)
BACK_CUT = 0.585                                    # behind the face the new neck runs a little higher...
BACK_KEEP = 0.565                                   # ...under the current nape/back of the head, kept above this
BACK_THETA = np.radians(100)                        # "behind the face": angle around the neck axis
NECK_AXIS_Z = 0.05
UNDER_NAPE = 0.0008
ARM_KEEP = 0.60                                     # new torso continues under the sleeve up to this arm weight
ARM_DROP = 0.30                                     # current Body triangles below this arm weight are replaced
UNDER_SLEEVE = 0.0015                               # depth of the new torso under the kept sleeve
ARM_BONES = ('Arm', 'Hand')                         # LeftArm, LeftArmTwist, LeftForeArm(Twist), LeftHand (not Shoulder)


def behind_face(P):
    """Behind the Face primitive's coverage of the neck (the current Body keeps the nape and back of the head there)."""
    return np.abs(np.arctan2(P[:, 0], P[:, 2] - NECK_AXIS_Z)) > BACK_THETA


def posture(P):
    return P + POSTURE * smoothstep(0.30, 0.55, P[:, 1])[:, None]


def hair_triangles(tri_uv, albedo):
    """Hair is the strongly saturated orange of the texture (skin and fabrics are far less saturated)."""
    c = tri_uv.mean(1)
    h, w = albedo.shape[:2]
    rgb = albedo[np.clip(((1 - c[:, 1]) * h).astype(int), 0, h - 1), np.clip((c[:, 0] * w).astype(int), 0, w - 1)]
    mx, mn = rgb.max(1), rgb.min(1)
    sat = (mx - mn) / np.maximum(mx, 1e-6)
    return (sat > 0.55) & (rgb[:, 0] >= rgb[:, 1]) & (rgb[:, 1] >= rgb[:, 2]) & (mx > 0.25)


def body_primitive(doc):
    mesh = next(m for m in doc['meshes'] if m['name'].startswith('Valentina_Body'))
    return mesh, mesh['primitives'][0]


def load_body(doc, data):
    _, prim = body_primitive(doc)
    A = prim['attributes']
    joints = [doc['nodes'][j]['name'] for j in doc['skins'][0]['joints']]
    P = read(doc, data, A['POSITION']).astype(np.float64)
    N = read(doc, data, A['NORMAL']).astype(np.float64)
    I = read(doc, data, prim['indices']).reshape(-1, 3).astype(np.int64)
    J = read(doc, data, A['JOINTS_0']).astype(int)
    W = read(doc, data, A['WEIGHTS_0']).astype(np.float64)
    dense = np.zeros((len(P), len(joints)))
    np.put_along_axis(dense, J, W, 1)
    arm = dense[:, [i for i, n in enumerate(joints) if any(k in n for k in ARM_BONES)]].sum(1)
    return prim, P, N, I, dense, arm


# ------------------------------------------------------------------ closest point on a triangle mesh
def closest_bary(p, a, b, c):
    """Ericson, Real-Time Collision Detection 5.1.5, vectorised: barycentrics of the closest point of abc to p."""
    ab, ac, ap = b - a, c - a, p - a
    d1, d2 = (ab * ap).sum(1), (ac * ap).sum(1)
    bp = p - b
    d3, d4 = (ab * bp).sum(1), (ac * bp).sum(1)
    cp = p - c
    d5, d6 = (ab * cp).sum(1), (ac * cp).sum(1)
    va, vb, vc = d3 * d6 - d5 * d4, d5 * d2 - d1 * d6, d1 * d4 - d3 * d2
    den = va + vb + vc
    den = np.where(np.abs(den) < 1e-20, 1e-20, den)
    out = np.stack([1 - (vb + vc) / den, vb / den, vc / den], 1)
    sd = lambda n, d: n / np.where(np.abs(d) < 1e-20, 1e-20, d)
    z, o = np.zeros(len(p)), np.ones(len(p))
    t = sd(d1, d1 - d3)
    m = (vc <= 0) & (d1 >= 0) & (d3 <= 0); out[m] = np.stack([1 - t, t, z], 1)[m]
    t = sd(d2, d2 - d6)
    m = (vb <= 0) & (d2 >= 0) & (d6 <= 0); out[m] = np.stack([1 - t, z, t], 1)[m]
    t = sd(d4 - d3, (d4 - d3) + (d5 - d6))
    m = (va <= 0) & ((d4 - d3) >= 0) & ((d5 - d6) >= 0); out[m] = np.stack([z, 1 - t, t], 1)[m]
    m = (d1 <= 0) & (d2 <= 0); out[m] = np.stack([o, z, z], 1)[m]
    m = (d3 >= 0) & (d4 <= d3); out[m] = np.stack([z, o, z], 1)[m]
    m = (d6 >= 0) & (d5 <= d6); out[m] = np.stack([z, z, o], 1)[m]
    return out


def closest_on_mesh(Q, P, I, k=16):
    tree = cKDTree(P[I].mean(1))
    _, cand = tree.query(Q, k=k)
    best = np.full(len(Q), np.inf)
    bt = np.zeros(len(Q), int)
    bb = np.zeros((len(Q), 3))
    for j in range(k):
        t = cand[:, j]
        bary = closest_bary(Q, P[I[t, 0]], P[I[t, 1]], P[I[t, 2]])
        X = np.einsum('nk,nkd->nd', bary, P[I[t]])
        d = np.linalg.norm(Q - X, axis=1)
        m = d < best
        best[m], bt[m], bb[m] = d[m], t[m], bary[m]
    return best, bt, bb


# ------------------------------------------------------------------ select: which new triangles form the torso
def select(args):
    doc, data = read_glb(args.source)
    _, P, _, I, _, arm = load_body(doc, data)
    new = np.load(args.new_npz)
    NP = posture(new['verts'].astype(np.float64))
    T = new['tris']
    albedo = np.asarray(Image.open(args.new_albedo).convert('RGB'), dtype=np.float32) / 255
    hair = hair_triangles(new['tri_uv'].astype(np.float64), albedo)
    _, nearest = cKDTree(P).query(NP)
    arm_new = arm[nearest]
    cen = NP[T].mean(1)
    cy = cen[:, 1]
    keep = ~hair & (cy < np.where(behind_face(cen), BACK_CUT, NECK_CUT)) & (arm_new[T].max(1) < ARM_KEEP)
    np.save(args.keep, keep)
    print(f'torso: {int(keep.sum())} of {len(T)} triangles ({int(hair.sum())} hair, '
          f'{int((cy >= NECK_CUT).sum())} head, {int((arm_new[T].max(1) >= ARM_KEEP).sum())} arms left out)')


# ------------------------------------------------------------------ skin tone
def skin_pixels(rgb):
    """Skin in these textures: warm hue, moderate saturation, bright (hair is far more saturated, fabrics darker)."""
    mx, mn = rgb.max(-1), rgb.min(-1)
    sat = (mx - mn) / np.maximum(mx, 1e-6)
    warm = (rgb[..., 0] >= rgb[..., 1]) & (rgb[..., 1] >= rgb[..., 2])
    return warm & (sat > 0.08) & (sat < 0.50) & (mx > 0.45)


def current_skin(doc, data, prim, P, I):
    """Mean skin colour of the current Body (neck and hands), in linear RGB."""
    mat = doc['materials'][prim['material']]
    tex = doc['textures'][mat['pbrMetallicRoughness']['baseColorTexture']['index']]
    img = doc['images'][tex['source']]
    v = doc['bufferViews'][img['bufferView']]
    arr = np.asarray(Image.open(io.BytesIO(bytes(data[v.get('byteOffset', 0):v.get('byteOffset', 0) + v['byteLength']]))).convert('RGB'),
                     dtype=np.float32) / 255
    UV = read(doc, data, prim['attributes']['TEXCOORD_0']).astype(np.float64)
    h, w = arr.shape[:2]
    rgb = arr[np.clip((UV[:, 1] * h).astype(int), 0, h - 1), np.clip((UV[:, 0] * w).astype(int), 0, w - 1)]
    skin = skin_pixels(rgb) & (P[:, 1] > 0.45)          # neck and upper chest (the hands carry painted nails)
    return linear(rgb[skin]).mean(0)


def linear(c):
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def srgb(c):
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * np.power(np.maximum(c, 0), 1 / 2.4) - 0.055)


def match_skin(pil, target_linear):
    """Scales the skin of the new texture to the current skin tone (face, neck, hands), feathered at its edges so
    fabrics, lips and freckles keep their colour."""
    arr = np.asarray(pil.convert('RGB'), dtype=np.float32) / 255
    skin = skin_pixels(arr)
    lin = linear(arr)
    gain = target_linear / lin[skin].mean(0)
    print(f'skin tone: new {np.round(srgb(lin[skin].mean(0)) * 255)} -> current {np.round(srgb(target_linear) * 255)} '
          f'(gain {np.round(gain, 3)})')
    from PIL import ImageFilter
    mask = Image.fromarray((skin * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(3))
    m = np.asarray(mask, dtype=np.float32)[..., None] / 255
    out = srgb(np.clip(lin * (1 + (gain - 1) * m), 0, 1))
    return Image.fromarray((np.clip(out, 0, 1) * 255).astype(np.uint8))


# ------------------------------------------------------------------ build: new torso primitive + trimmed Body
def add_image(doc, data, pil, fmt, quality=92):
    buf = io.BytesIO()
    if fmt == 'JPEG':
        pil.convert('RGB').save(buf, 'JPEG', quality=quality, subsampling=0)
        mime = 'image/jpeg'
    else:
        pil.save(buf, 'PNG', optimize=True)
        mime = 'image/png'
    raw = buf.getvalue()
    data += b'\0' * ((-len(data)) % 4)
    doc['bufferViews'].append({'buffer': 0, 'byteOffset': len(data), 'byteLength': len(raw)})
    data += raw
    doc['images'].append({'bufferView': len(doc['bufferViews']) - 1, 'mimeType': mime})
    doc['textures'].append({'source': len(doc['images']) - 1, **({'sampler': doc['textures'][0]['sampler']} if doc['textures'] and 'sampler' in doc['textures'][0] else {})})
    return len(doc['textures']) - 1


def build(args):
    doc, data = read_glb(args.source)
    mesh, prim = body_primitive(doc)
    assert len(mesh['primitives']) == 1, 'the Body already has a transplanted torso'
    _, P, N, I, dense, arm = load_body(doc, data)

    torso = np.load(str(args.torso) + '.npz')
    TP = posture(torso['verts'].astype(np.float64))
    TT = torso['tris'].astype(np.int64)
    corner_uv = torso['tri_uv'].astype(np.float64)

    # one vertex per (position, uv) pair: the glTF layout
    key = np.column_stack([TT.reshape(-1), np.round(corner_uv.reshape(-1, 2) * 1e6).astype(np.int64)])
    uniq, inv = np.unique(key, axis=0, return_inverse=True)
    inv = inv.ravel()
    VP = TP[uniq[:, 0]]
    VUV = np.zeros((len(uniq), 2))
    VUV[inv] = corner_uv.reshape(-1, 2)
    VUV[:, 1] = 1 - VUV[:, 1]                       # Blender UV (v up) -> glTF (v down)
    VI = inv.reshape(-1, 3)

    # skin weights and the sleeve junction from the current Body's closest surface point
    dist, tri, bary = closest_on_mesh(VP, P, I)
    corners = I[tri]
    Wn = np.einsum('nk,nkj->nj', bary, dense[corners])
    arm_n = np.einsum('nk,nk->n', bary, arm[corners])
    on_old = np.einsum('nk,nkd->nd', bary, P[corners])
    n_old = np.einsum('nk,nkd->nd', bary, N[corners])
    n_old /= np.linalg.norm(n_old, axis=1, keepdims=True) + 1e-12
    under = smoothstep(0.15, 0.40, arm_n)[:, None]
    VP = VP * (1 - under) + (on_old - n_old * UNDER_SLEEVE) * under
    # behind the face, the top of the new neck tucks just under the kept nape
    nape_old = I[(P[I][:, :, 1].min(1) > BACK_KEEP) & behind_face(P[I].mean(1))]
    if len(nape_old):
        d2, t2, b2 = closest_on_mesh(VP, P, nape_old)
        c2 = nape_old[t2]
        on2 = np.einsum('nk,nkd->nd', b2, P[c2])
        n2 = np.einsum('nk,nkd->nd', b2, N[c2])
        n2 /= np.linalg.norm(n2, axis=1, keepdims=True) + 1e-12
        tuck = (smoothstep(BACK_KEEP - 0.004, BACK_KEEP + 0.004, VP[:, 1]) * behind_face(VP) * (d2 < 0.02))[:, None]
        VP = VP * (1 - tuck) + (on2 - n2 * UNDER_NAPE) * tuck
        print(f'nape: {int((tuck[:, 0] > 0.5).sum())} new vertices tucked under the kept nape')
    print(f'torso: {len(VP)} vertices, {len(VI)} triangles; {int((under[:, 0] > 0.5).sum())} conformed under the sleeves; '
          f'distance to the current body: median {np.median(dist) * 1000:.1f} mm')

    # smooth normals on the welded positions
    weld = welded(VP)
    fn = np.cross(VP[VI[:, 1]] - VP[VI[:, 0]], VP[VI[:, 2]] - VP[VI[:, 0]])
    nw = np.zeros((weld.max() + 1, 3))
    for k in range(3):
        np.add.at(nw, weld[VI[:, k]], fn)
    length = np.linalg.norm(nw, axis=1, keepdims=True)
    nw = np.where(length > 1e-9, nw / np.maximum(length, 1e-12), [0.0, 0.0, 1.0])   # loose vertices of the decimation
    VN = nw[weld]

    top = np.argsort(-Wn, axis=1)[:, :4]
    tw = np.take_along_axis(Wn, top, 1)
    tw /= np.maximum(tw.sum(1, keepdims=True), 1e-12)
    A = prim['attributes']
    jt = np.uint8 if doc['accessors'][A['JOINTS_0']]['componentType'] == 5121 else np.uint16

    # material: the Body's settings with the new model's textures (metallic-roughness packed as glTF expects)
    base = match_skin(Image.open(str(args.torso) + '_albedo.png'), current_skin(doc, data, prim, P, I))
    rough = Image.open(str(args.torso) + '_roughness.png').convert('L')
    metal = Image.open(str(args.torso) + '_metallic.png').convert('L')
    normal = Image.open(str(args.torso) + '_normal.png').convert('RGB')
    half = (2048, 2048)
    mr = Image.merge('RGB', (Image.new('L', half, 0), rough.resize(half, Image.LANCZOS), metal.resize(half, Image.LANCZOS)))
    mat = copy.deepcopy(doc['materials'][prim['material']])
    mat['name'] = 'Valentina_Torso'
    mat['pbrMetallicRoughness']['baseColorTexture'] = {'index': add_image(doc, data, base, 'JPEG', 93)}
    mat['pbrMetallicRoughness']['metallicRoughnessTexture'] = {'index': add_image(doc, data, mr, 'JPEG', 90)}
    if 'normalTexture' in mat:
        mat['normalTexture'] = {**mat['normalTexture'], 'index': add_image(doc, data, normal.resize(half, Image.LANCZOS), 'JPEG', 92)}
    doc['materials'].append(mat)

    torso_prim = {
        'attributes': {
            'POSITION': add_accessor(doc, data, VP.astype(np.float32), 'VEC3', minmax=True),
            'NORMAL': add_accessor(doc, data, VN.astype(np.float32), 'VEC3'),
            'TEXCOORD_0': add_accessor(doc, data, VUV.astype(np.float32), 'VEC2'),
            'COLOR_0': add_accessor(doc, data, np.full((len(VP), 4), 255, np.uint8), 'VEC4', normalized=True),
            'JOINTS_0': add_accessor(doc, data, top.astype(jt), 'VEC4'),
            'WEIGHTS_0': add_accessor(doc, data, tw.astype(np.float32), 'VEC4'),
        },
        'indices': add_accessor(doc, data, VI.astype(np.uint32).reshape(-1), 'SCALAR', 34963),
        'material': len(doc['materials']) - 1,
        'extras': {'torsoTransplanted': True},
    }

    # the current Body keeps only its sleeves and hands
    keep_old = (arm[I].max(1) >= ARM_DROP) | ((P[I][:, :, 1].min(1) > BACK_KEEP) & behind_face(P[I].mean(1)))
    prim['indices'] = add_accessor(doc, data, I[keep_old].astype(np.uint32).reshape(-1), 'SCALAR', 34963)
    mesh['primitives'].append(torso_prim)
    print(f'body: kept {int(keep_old.sum())} of {len(I)} triangles (sleeves, hands, nape)')
    write_glb(args.output, doc, data)
    print(f'wrote {args.output}')


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest='cmd', required=True)
    s = sub.add_parser('select')
    s.add_argument('source', type=Path)
    s.add_argument('new_npz', type=Path)
    s.add_argument('new_albedo', type=Path)
    s.add_argument('keep', type=Path)
    b = sub.add_parser('build')
    b.add_argument('source', type=Path)
    b.add_argument('torso', type=Path, help='prefix written by decimate_selection.py')
    b.add_argument('output', type=Path)
    args = ap.parse_args()
    if args.cmd == 'select':
        select(args)
    else:
        if args.source.resolve() == args.output.resolve():
            ap.error('Write to a separate path, then promote it.')
        build(args)


if __name__ == '__main__':
    main()
