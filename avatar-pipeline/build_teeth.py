"""Replace Valentina's placeholder teeth (112 vertices, two 2.5 mm strips hidden behind the upper lip) with a full dentition.

  * 14 teeth per arch (central/lateral incisors, canines, premolars, molars) laid edge-to-edge along a parabolic arch,
    each a tapered superellipsoid: thin incisal edges, labial inclination, canine cusps, no gaps between crowns;
  * scalloped gums (papillae between teeth) on both arches;
  * placement from the measured lip slit: upper incisal edges sit ~3 mm below the upper lip line so they show when
    she speaks, the lower incisors sit behind them with a 1 mm overbite / 1.5 mm overjet;
  * the lower arch follows the jaw: jawOpen/jawLeft/jawRight/jawForward deltas come from the rigid jaw motion fitted
    to the existing tongue morphs (exactly rigid in this rig);
  * baked vertex colours: enamel with a cooler incisal edge and warmer cervical third, darker toward the back.

Usage:  python3 avatar-pipeline/build_teeth.py in.glb out.glb
"""
import argparse
import json
import struct
from pathlib import Path

import numpy as np

GLB_MAGIC, CHUNK_JSON, CHUNK_BIN = 0x46546C67, 0x4E4F534A, 0x004E4942
JAW_TARGETS = ('jawOpen', 'jawLeft', 'jawRight', 'jawForward')

# Mesh-space placement (metres), measured from the face's mouth boundary and the lip profile.
MID_X = -0.0025         # mouth midline: the lip/cheek profile is symmetric about x = -2.5 mm (the face is asymmetric)
UPPER_EDGE = 0.6105     # upper incisal edge (lip line at rest: 0.6135)
LOWER_EDGE = 0.6115     # lower incisal edge (1 mm overbite)
UPPER_FRONT = 0.1612    # labial face of the upper centrals (lip edge: 0.1653)
OVERJET = 0.0021        # lower labial face sits this far behind the upper labial face

#            half-width, depth, crown height, kind
UPPER = [(0.0040, 0.0030, 0.0108, 'incisor'), (0.0032, 0.0028, 0.0094, 'incisor'), (0.0034, 0.0042, 0.0104, 'canine'),
         (0.0030, 0.0052, 0.0082, 'premolar'), (0.0029, 0.0052, 0.0078, 'premolar'),
         (0.0040, 0.0064, 0.0070, 'molar'), (0.0037, 0.0060, 0.0064, 'molar')]
LOWER = [(0.0026, 0.0026, 0.0090, 'incisor'), (0.0029, 0.0027, 0.0092, 'incisor'), (0.0032, 0.0040, 0.0098, 'canine'),
         (0.0031, 0.0050, 0.0080, 'premolar'), (0.0031, 0.0052, 0.0076, 'premolar'),
         (0.0050, 0.0062, 0.0068, 'molar'), (0.0045, 0.0060, 0.0062, 'molar')]
CONTACT_OVERLAP = 1.14
ARCH_CURVE = {'upper': 24.0, 'lower': 40.0}   # z = front - a * x^2; upper close to the cheek profile (~17) to fill the lip corners while its gums stay under the skin; lower stays behind the chin fold

ENAMEL = np.array([0.82, 0.80, 0.74])
EDGE = np.array([0.72, 0.75, 0.78])           # cooler, slightly translucent incisal third
CERVICAL = np.array([0.80, 0.72, 0.60])       # warmer near the gum
GUM = np.array([0.62, 0.22, 0.25])


# ---------------------------------------------------------------- glb io
def read_glb(path):
    src = path.read_bytes()
    magic, version, size, json_len, tag = struct.unpack_from('<5I', src)
    if (magic, version, tag) != (GLB_MAGIC, 2, CHUNK_JSON) or size != len(src):
        raise ValueError('Expected a glTF 2 GLB.')
    doc = json.loads(src[20:20 + json_len])
    bin_len, tag = struct.unpack_from('<2I', src, 20 + json_len)
    return doc, bytearray(src[28 + json_len:28 + json_len + bin_len])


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
    if 'bufferView' not in a:
        return np.zeros((a['count'], cols), dtype)
    v = doc['bufferViews'][a['bufferView']]
    return np.frombuffer(bytes(data), dtype, a['count'] * cols,
                         v.get('byteOffset', 0) + a.get('byteOffset', 0)).reshape(-1, cols).copy()


def add_accessor(doc, data, array, kind, target=None, minmax=False):
    array = np.ascontiguousarray(array)
    ctype = {np.dtype('float32'): 5126, np.dtype('uint8'): 5121, np.dtype('uint16'): 5123, np.dtype('uint32'): 5125}[array.dtype]
    data += b'\0' * ((-len(data)) % 4)
    view = {'buffer': 0, 'byteOffset': len(data), 'byteLength': array.nbytes}
    if target:
        view['target'] = target
    doc['bufferViews'].append(view)
    data += array.tobytes()
    acc = {'bufferView': len(doc['bufferViews']) - 1, 'componentType': ctype,
           'count': len(array) if array.ndim > 1 else array.size, 'type': kind}
    if minmax:
        acc['min'], acc['max'] = array.min(0).tolist(), array.max(0).tolist()
    doc['accessors'].append(acc)
    return len(doc['accessors']) - 1


def zero_accessor(doc, count):
    doc['accessors'].append({'componentType': 5126, 'count': count, 'type': 'VEC3', 'min': [0, 0, 0], 'max': [0, 0, 0]})
    return len(doc['accessors']) - 1


# ---------------------------------------------------------------- geometry
def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def spow(x, e):
    return np.sign(x) * np.abs(x) ** e


def arch(front_z, a, half_widths):
    """Tooth centres along z = front - a x^2: positions, labial normals, tangents, arclength of each centre."""
    xs = np.linspace(0, 0.05, 4001)
    zs = front_z - a * xs ** 2
    seg = np.hypot(np.diff(xs), np.diff(zs))
    s = np.concatenate([[0], np.cumsum(seg)])
    out = []
    edge = 0.0
    for hw in half_widths:
        centre = edge + hw
        edge += 2 * hw
        x = np.interp(centre, s, xs)
        out.append((x, centre))
    return out


def frame_at(x, a):
    t = np.array([1.0, 0.0, -2 * a * x])
    t /= np.linalg.norm(t)
    n = np.array([2 * a * x, 0.0, 1.0])
    n /= np.linalg.norm(n)
    return t, n


def tooth(centre, t, n, hw, depth, height, kind, upper, nu=28, nv=18):
    """Tapered superellipsoid crown. Returns vertices (nv*nu, 3), local params (vertical 0=edge..1=cervical, labial)."""
    u = np.linspace(-np.pi, np.pi, nu, endpoint=False)
    v = np.linspace(-np.pi / 2, np.pi / 2, nv)
    U, V = np.meshgrid(u, v)
    # incisors: nearly square tips so the two centrals meet flush (a rounded tip reads as a gap)
    e_v, e_u = {'incisor': (0.20, 0.26), 'canine': (0.32, 0.36), 'premolar': (0.40, 0.45), 'molar': (0.45, 0.60)}[kind]
    cx = spow(np.cos(V), e_v) * spow(np.cos(U), e_u)          # along the arch
    cy = spow(np.cos(V), e_v) * spow(np.sin(U), e_u)          # labial (+) / lingual (-)
    cz = spow(np.sin(V), e_v)                                  # -1 = incisal edge, +1 = cervical
    h = (cz + 1) / 2                                           # 0 at the edge, 1 at the cervical end
    w = hw * (1.32 if kind == 'incisor' else CONTACT_OVERLAP) * np.ones_like(h)   # rounded side faces buried in the neighbour: closed contacts
    d = depth / 2 * np.ones_like(h)
    if kind == 'incisor':
        d = d * (0.42 + 0.58 * smoothstep(0.0, 0.75, h))       # thin edge, thicker cingulum
        w = w * (1.0 - 0.07 * h)                               # slightly wider at the edge
    elif kind == 'canine':
        d = d * (0.55 + 0.45 * smoothstep(0.0, 0.7, h))
        w = w * (1.0 - 0.06 * h)
    else:
        w = w * (1.0 - 0.05 * h)
    lab = cy * d
    # labial convexity: lingual face slightly concave on incisors
    if kind == 'incisor':
        lab = np.where(cy < 0, lab * (0.85 + 0.15 * np.abs(np.cos(V))), lab)
    vert = (h * height)
    if kind == 'canine':                                      # cusp: the edge rises toward the corners
        vert = vert + (1 - h) * 0.0012 * np.abs(cx) ** 1.2
    # long-axis inclination: crowns lean labially at the edge
    lean = (0.20 if upper else 0.08) if kind in ('incisor', 'canine') else 0.04
    lab = lab + (1 - h) * height * np.tan(lean) * (1 if upper else 1)
    sign = 1 if upper else -1
    P = (centre[None, None, :]
         + (cx * w)[..., None] * t
         + lab[..., None] * n
         + (sign * vert)[..., None] * np.array([0.0, 1.0, 0.0]))
    return P.reshape(-1, 3), h.reshape(-1), cy.reshape(-1), nu, nv


def grid_faces(nu, nv, base, wrap=True):
    f = []
    for j in range(nv - 1):
        for i in range(nu if wrap else nu - 1):
            a = base + j * nu + i
            b = base + j * nu + (i + 1) % nu
            c = a + nu
            d = b + nu
            f += [(a, b, d), (a, d, c)]
    return f


def vertex_normals(P, F):
    F = np.asarray(F)
    fn = np.cross(P[F[:, 1]] - P[F[:, 0]], P[F[:, 2]] - P[F[:, 0]])
    N = np.zeros_like(P)
    for k in range(3):
        np.add.at(N, F[:, k], fn)
    L = np.linalg.norm(N, axis=1, keepdims=True)
    L[L == 0] = 1
    return N / L


def build_arch(which):
    upper = which == 'upper'
    spec = UPPER if upper else LOWER
    a = ARCH_CURVE[which]
    front_lab = UPPER_FRONT if upper else UPPER_FRONT - OVERJET
    centre_front = front_lab - spec[0][1] / 2
    edge = UPPER_EDGE if upper else LOWER_EDGE
    centres = arch(centre_front, a, [s[0] for s in spec])
    P, F, C = [], [], []
    for side in (1, -1):
        for k, ((x, s), (hw, depth, height, kind)) in enumerate(zip(centres, spec)):
            x = side * x
            t, n = frame_at(x, a)
            centre = np.array([MID_X + x, edge, centre_front - a * x * x])
            verts, hpar, lab, nu, nv = tooth(centre, t, n, hw, depth, height, kind, upper)
            base = sum(len(p) for p in P)
            F += grid_faces(nu, nv, base)
            P.append(verts)
            col = ENAMEL[None, :] * np.ones((len(verts), 1))
            col = col + (EDGE - ENAMEL)[None, :] * (1 - smoothstep(0.0, 0.35, hpar))[:, None] * (0.6 if kind == 'incisor' else 0.3)
            col = col + (CERVICAL - ENAMEL)[None, :] * smoothstep(0.55, 1.0, hpar)[:, None]
            depth_ao = 1 - 0.38 * smoothstep(0.012, 0.036, s)   # side teeth stay light: dark ones read as gaps
            col = col * depth_ao * np.where(lab < -0.2, 0.82, 1.0)[:, None]
            C.append(col)
    return np.concatenate(P), F, np.concatenate(C), centres, spec, a, centre_front, edge


def build_gum(which, centres, spec, a, centre_front, edge):
    upper = which == 'upper'
    sign = 1 if upper else -1
    widths = [2 * s[0] for s in spec]
    total = sum(widths)
    xs = np.linspace(0, 0.05, 4001)
    zs = centre_front - a * xs ** 2
    sl = np.concatenate([[0], np.cumsum(np.hypot(np.diff(xs), np.diff(zs)))])
    samples = np.linspace(-total, total, 220)
    rings = []
    cols = []
    bounds = np.cumsum([0] + widths)
    for s in samples:
        side = 1 if s >= 0 else -1
        sa = abs(s)
        k = min(int(np.searchsorted(bounds, sa, side='right') - 1), len(spec) - 1)
        frac = (sa - bounds[k]) / widths[k]
        hw, depth, height, kind = spec[k]
        x = side * np.interp(sa, sl, xs)
        t, n = frame_at(x, a)
        c = np.array([MID_X + x, edge, centre_front - a * x * x])
        margin = height * (0.56 + 0.26 * np.clip(np.sin(np.pi * np.clip(frac, 0, 1)), 0, 1) ** 0.8)   # papillae dip between crowns
        top = height + 0.0030
        dl = depth / 2 + 0.0009
        g = 0.0011
        lean = (0.20 if upper else 0.08) if kind in ('incisor', 'canine') else 0.04
        lab_shift = lambda hh: (1 - hh / height) * height * np.tan(lean) if hh < height else 0.0
        prof = [(dl + lab_shift(margin), margin - 0.0004), (dl + g + lab_shift(margin), margin + 0.0006),
                (dl + g * 1.4, (margin + top) / 2), (dl + g, top - 0.0008), (dl * 0.4, top), (-dl * 0.4, top),
                (-dl - g, top - 0.0008), (-dl - g, margin + 0.0008), (-dl, margin - 0.0002)]
        ring = [c + o * n + sign * yy * np.array([0.0, 1.0, 0.0]) for o, yy in prof]
        rings.append(ring)
        ao = 1 - 0.38 * smoothstep(0.012, 0.036, sa)
        cols.append([GUM * ao * (0.9 if j >= 5 else 1.0) for j in range(len(prof))])
    rings = np.array(rings)
    nr, npf = rings.shape[:2]
    P = rings.reshape(-1, 3)
    C = np.array(cols).reshape(-1, 3)
    F = []
    for i in range(nr - 1):
        for j in range(npf - 1):
            a0 = i * npf + j
            b0 = a0 + npf
            F += [(a0, b0, b0 + 1), (a0, b0 + 1, a0 + 1)] if upper else [(a0, b0 + 1, b0), (a0, a0 + 1, b0 + 1)]
    return P, F, C


def fit_rigid(A, B):
    ca, cb = A.mean(0), B.mean(0)
    H = (A - ca).T @ (B - cb)
    U_, _, Vt = np.linalg.svd(H)
    R = Vt.T @ U_.T
    if np.linalg.det(R) < 0:
        Vt[-1] *= -1
        R = Vt.T @ U_.T
    return R, cb - ca @ R.T


# ---------------------------------------------------------------- main
def repair(doc, data):
    node = next(n for n in doc['nodes'] if n['name'] == 'Valentina_Mouth')
    mesh = doc['meshes'][node['mesh']]
    names = mesh['extras']['targetNames']
    prims = mesh['primitives']
    mats = {doc['materials'][p['material']]['name']: i for i, p in enumerate(prims)}
    if 'Gums' in mats:
        raise ValueError('Teeth already rebuilt.')
    teeth_i, tongue_i = mats['Teeth'], mats['Tongue']
    old = prims[teeth_i]
    joints = read(doc, data, old['attributes']['JOINTS_0'])
    head_joint = int(joints[0][np.argmax(read(doc, data, old['attributes']['WEIGHTS_0'])[0])])

    # jaw motion = rigid transform fitted to the tongue (it moves with the jaw on every jaw target)
    tongue = prims[tongue_i]
    TP = read(doc, data, tongue['attributes']['POSITION']).astype(np.float64)
    jaw = {}
    for name in JAW_TARGETS:
        D = read(doc, data, tongue['targets'][names.index(name)]['POSITION']).astype(np.float64)
        R, tr = fit_rigid(TP, TP + D)
        assert np.abs(TP @ R.T + tr - TP - D).max() < 1e-4, name
        jaw[name] = (R, tr)

    # tuck the tongue behind the new lower incisors
    tongue_shift = np.array([0.0, -0.0018, -0.0012])
    TPn = (TP + tongue_shift).astype(np.float32)
    tongue['attributes']['POSITION'] = add_accessor(doc, data, TPn, 'VEC3', 34962, minmax=True)

    parts = {}
    for which in ('upper', 'lower'):
        P, F, C, centres, spec, a, cf, edge = build_arch(which)
        GP, GF, GC = build_gum(which, centres, spec, a, cf, edge)
        parts[which] = (P, F, C, GP, GF, GC)

    def assemble(kind):
        Ps, Fs, Cs, lower_mask = [], [], [], []
        base = 0
        for which in ('upper', 'lower'):
            P, F, C, GP, GF, GC = parts[which]
            p, f, c = (P, F, C) if kind == 'teeth' else (GP, GF, GC)
            Ps.append(p)
            Fs.append(np.asarray(f) + base)
            Cs.append(c)
            lower_mask.append(np.full(len(p), which == 'lower'))
            base += len(p)
        return np.concatenate(Ps), np.concatenate(Fs), np.concatenate(Cs), np.concatenate(lower_mask)

    new_prims = []
    for kind, mat_name, rough in (('teeth', 'Teeth', 0.30), ('gums', 'Gums', 0.48)):
        P, F, C, lower = assemble(kind)
        assert np.isfinite(P).all(), kind
        N = vertex_normals(P, F)
        attrs = {
            'POSITION': add_accessor(doc, data, P.astype(np.float32), 'VEC3', 34962, minmax=True),
            'NORMAL': add_accessor(doc, data, N.astype(np.float32), 'VEC3', 34962),
            'COLOR_0': add_accessor(doc, data, np.clip(C, 0, 1).astype(np.float32), 'VEC3', 34962),
            'JOINTS_0': add_accessor(doc, data, np.tile(np.array([head_joint, 0, 0, 0], joints.dtype), (len(P), 1)), 'VEC4', 34962),
            'WEIGHTS_0': add_accessor(doc, data, np.tile(np.array([1, 0, 0, 0], np.float32), (len(P), 1)), 'VEC4', 34962),
        }
        targets = []
        zero = None
        for name in names:
            if name in jaw:
                R, tr = jaw[name]
                D = np.where(lower[:, None], np.einsum('ij,kj->ik', P, R) + tr - P, 0.0).astype(np.float32)
                assert np.isfinite(D).all()
                targets.append({'POSITION': add_accessor(doc, data, D, 'VEC3', 34962, minmax=True)})
            else:
                zero = zero if zero is not None else zero_accessor(doc, len(P))
                targets.append({'POSITION': zero})
        idx = np.asarray(F, np.uint32).reshape(-1)
        if mat_name == 'Teeth':
            mat_index = old['material']
        else:
            doc['materials'].append({'name': 'Gums'})
            mat_index = len(doc['materials']) - 1
        doc['materials'][mat_index] = {
            'name': mat_name,
            'pbrMetallicRoughness': {'baseColorFactor': [1, 1, 1, 1], 'metallicFactor': 0.0, 'roughnessFactor': rough},
            'doubleSided': True,
            'extensions': {'KHR_materials_specular': {'specularFactor': 0.55 if kind == 'teeth' else 0.35}},
        }
        new_prims.append({
            'attributes': attrs,
            'indices': add_accessor(doc, data, idx, 'SCALAR', 34963),
            'material': mat_index,
            'mode': 4,
            'targets': targets,
        })
        print(f'{mat_name}: {len(P)} vertices, {len(F)} triangles')
    prims[teeth_i] = new_prims[0]
    prims.append(new_prims[1])
    if 'KHR_materials_specular' not in doc.get('extensionsUsed', []):
        doc.setdefault('extensionsUsed', []).append('KHR_materials_specular')
    return data


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('source', type=Path)
    ap.add_argument('output', type=Path)
    args = ap.parse_args()
    if args.source.resolve() == args.output.resolve():
        ap.error('Write to a separate path, then promote it.')
    doc, data = read_glb(args.source)
    data = repair(doc, data)
    write_glb(args.output, doc, data)


if __name__ == '__main__':
    main()
