"""Rebuild Valentina's arm skinning so the arms bend like arms instead of rubber hoses.

What was wrong in the provisional export (+ polish_placeholder_hands.py):
  * the elbow joint sat inside the sleeve cuff, so every bend folded the cuff band;
  * the elbow/wrist blends were ~13 cm and ~7 cm wide on a ~9 cm forearm, so the forearm never moved rigidly;
  * forearm pronation (up to ~86 deg) was carried by ONE bone, collapsing the elbow/wrist ("candy wrapper").

This script (run on the published asset, after the jaw/lips/hands polish):
  * moves the elbow up the arm axis to just above the cuff (the mesh rest pose does not change);
  * adds twist bones (Mixamo-style names, rest = identity under their parent):
      mixamorig{Side}ArmTwist      child of {Side}Arm      -> carries the counter-twist near the shoulder
      mixamorig{Side}ForeArmTwist  child of {Side}ForeArm  -> carries pronation/supination along the forearm
  * rewrites only the arm-chain share of every vertex weight (torso/shoulder shares are kept) with narrow,
    anatomically placed blends: bisector planes at elbow and wrist, linear twist ramps along each segment.

Usage:  python3 avatar-pipeline/fix_arm_skinning.py web/assets/valentina_rigged.glb /tmp/out.glb
"""
import argparse
import json
import struct
from pathlib import Path

import numpy as np

GLB_MAGIC, CHUNK_JSON, CHUNK_BIN = 0x46546C67, 0x4E4F534A, 0x004E4942

ELBOW_T = 0.160        # elbow at waist level (z≈0.29), ~4 cm above the sleeve cuff; upper:fore ≈ 1.1
ELBOW_HALF = (0.016, 0.020)   # blend reach above / below the elbow bisector plane (m)
WRIST_HALF = (0.011, 0.016)   # blend reach above / below the wrist bisector plane (m); ~2.7 cm band like a real wrist
UPPER_TWIST_END = 0.85        # fraction of the upper arm over which the shoulder counter-twist fades out


def read_glb(path):
    src = path.read_bytes()
    magic, version, size, json_len, tag = struct.unpack_from('<5I', src)
    if (magic, version, tag) != (GLB_MAGIC, 2, CHUNK_JSON) or size != len(src):
        raise ValueError('Expected a glTF 2 GLB.')
    doc = json.loads(src[20:20 + json_len])
    bin_len, tag = struct.unpack_from('<2I', src, 20 + json_len)
    if tag != CHUNK_BIN or len(doc['buffers']) != 1:
        raise ValueError('Expected a single embedded binary buffer.')
    return doc, bytearray(src[28 + json_len:28 + json_len + bin_len])


def write_glb(path, doc, data):
    data += b'\0' * ((-len(data)) % 4)
    doc['buffers'][0]['byteLength'] = len(data)
    meta = json.dumps(doc, separators=(',', ':')).encode()
    meta += b' ' * ((-len(meta)) % 4)
    out = (struct.pack('<5I', GLB_MAGIC, 2, 28 + len(meta) + len(data), len(meta), CHUNK_JSON)
           + meta + struct.pack('<2I', len(data), CHUNK_BIN) + data)
    tmp = path.with_suffix('.tmp')
    tmp.write_bytes(out)
    tmp.replace(path)


def view(doc, data, index):
    a = doc['accessors'][index]
    v = doc['bufferViews'][a['bufferView']]
    cols = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4, 'MAT4': 16}[a['type']]
    dtype = {5121: '<u1', 5123: '<u2', 5125: '<u4', 5126: '<f4'}[a['componentType']]
    if a.get('sparse') or v.get('byteStride'):
        raise ValueError('Expected tightly packed accessors.')
    return np.frombuffer(data, dtype, a['count'] * cols,
                         v.get('byteOffset', 0) + a.get('byteOffset', 0)).reshape(-1, cols)


def append_view(doc, data, raw):
    data += b'\0' * ((-len(data)) % 4)
    doc['bufferViews'].append({'buffer': 0, 'byteOffset': len(data), 'byteLength': len(raw)})
    data += raw
    return len(doc['bufferViews']) - 1


def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0.0, 1.0)
    return t * t * (3 - 2 * t)


def unit(v):
    return v / np.linalg.norm(v)


def quat_from_matrix(m):
    """(x, y, z, w) from a rotation matrix (columns = basis vectors)."""
    r = m[:3, :3]
    tr = np.trace(r)
    if tr > 0:
        s = np.sqrt(tr + 1.0) * 2
        q = [(r[2, 1] - r[1, 2]) / s, (r[0, 2] - r[2, 0]) / s, (r[1, 0] - r[0, 1]) / s, 0.25 * s]
    elif r[0, 0] > r[1, 1] and r[0, 0] > r[2, 2]:
        s = np.sqrt(1.0 + r[0, 0] - r[1, 1] - r[2, 2]) * 2
        q = [0.25 * s, (r[0, 1] + r[1, 0]) / s, (r[0, 2] + r[2, 0]) / s, (r[2, 1] - r[1, 2]) / s]
    elif r[1, 1] > r[2, 2]:
        s = np.sqrt(1.0 + r[1, 1] - r[0, 0] - r[2, 2]) * 2
        q = [(r[0, 1] + r[1, 0]) / s, 0.25 * s, (r[1, 2] + r[2, 1]) / s, (r[0, 2] - r[2, 0]) / s]
    else:
        s = np.sqrt(1.0 + r[2, 2] - r[0, 0] - r[1, 1]) * 2
        q = [(r[0, 2] + r[2, 0]) / s, (r[1, 2] + r[2, 1]) / s, 0.25 * s, (r[1, 0] - r[0, 1]) / s]
    q = np.array(q)
    return (q / np.linalg.norm(q)).tolist()


def frame(head, y_axis, x_hint):
    """Rigid world matrix whose +Y runs along the bone, keeping the old X (roll) as closely as possible."""
    y = unit(y_axis)
    x = unit(x_hint - y * (x_hint @ y))
    z = np.cross(x, y)
    m = np.eye(4)
    m[:3, 0], m[:3, 1], m[:3, 2], m[:3, 3] = x, y, z, head
    return m


def set_local(node, parent_world, world):
    local = np.linalg.inv(parent_world) @ world
    node['translation'] = local[:3, 3].tolist()
    node['rotation'] = quat_from_matrix(local)
    node['scale'] = [1.0, 1.0, 1.0]


def repair(doc, data):
    nodes = doc['nodes']
    body = next(n for n in nodes if n['name'] == 'Valentina_Body')
    skin = doc['skins'][body['skin']]
    joint_nodes = skin['joints']
    names = [nodes[j]['name'] for j in joint_nodes]
    if any(n.endswith('Twist') for n in names):
        raise ValueError('Twist bones already present: run this on the un-fixed asset only.')
    if any(m['skin'] != body['skin'] for m in nodes if 'skin' in m):
        raise ValueError('Expected one shared skin.')

    ibm = view(doc, data, skin['inverseBindMatrices']).reshape(-1, 4, 4).transpose(0, 2, 1).astype(np.float64)
    world = {n: np.linalg.inv(ibm[i]) for i, n in enumerate(names)}
    jid = {n: i for i, n in enumerate(names)}
    node_of = {nodes[j]['name']: nodes[j] for j in joint_nodes}

    (prim,) = doc['meshes'][body['mesh']]['primitives']
    pos = view(doc, data, prim['attributes']['POSITION']).astype(np.float64)
    if doc['accessors'][prim['attributes']['JOINTS_0']]['componentType'] != 5121:
        raise ValueError('Expected UNSIGNED_BYTE joints.')
    J = view(doc, data, prim['attributes']['JOINTS_0']).astype(np.int64)
    W = view(doc, data, prim['attributes']['WEIGHTS_0']).astype(np.float64)

    new_world = dict(world)
    new_names = list(names)
    for side, sign in (('Left', 1.0), ('Right', -1.0)):
        p = 'mixamorig' + side
        sh, arm, fore, hand = (p + 'Shoulder', p + 'Arm', p + 'ForeArm', p + 'Hand')
        S, Wr = world[arm][:3, 3], world[hand][:3, 3]
        axis = unit(Wr - S)
        E = S + axis * ELBOW_T
        new_world[arm] = frame(S, E - S, world[arm][:3, 0])
        new_world[fore] = frame(E, Wr - E, world[fore][:3, 0])
        set_local(node_of[arm], new_world[sh], new_world[arm])
        set_local(node_of[fore], new_world[arm], new_world[fore])
        set_local(node_of[hand], new_world[fore], new_world[hand])

        # Twist bones: same rest frame as their parent, so their rest local transform is identity.
        for twist, parent in ((p + 'ArmTwist', arm), (p + 'ForeArmTwist', fore)):
            nodes.append({'name': twist})
            node_of[parent].setdefault('children', []).append(len(nodes) - 1)
            joint_nodes.append(len(nodes) - 1)
            new_names.append(twist)
            new_world[twist] = new_world[parent].copy()

        # ---- weights: redistribute only the arm-chain share
        idx = {k: new_names.index(k) for k in (arm, fore, hand, p + 'ArmTwist', p + 'ForeArmTwist')}
        chain = np.isin(J, [jid[arm], jid[fore], jid[hand]])
        c = (W * chain).sum(1)
        sel = (c > 1e-6) & (pos[:, 0] * sign > 0)
        if not sel.any():
            raise ValueError(f'No {side} arm vertices found.')
        P = pos[sel]
        du, df = unit(E - S), unit(Wr - E)
        dh = unit(new_world[hand][:3, 1])
        de = np.einsum('ij,j->i', P - E, unit(du + df))                # signed distance to the elbow bisector plane
        dw = np.einsum('ij,j->i', P - Wr, unit(df + dh))               # ... and to the wrist bisector plane
        lower = smoothstep(-ELBOW_HALF[0], ELBOW_HALF[1], de)
        # mostly linear across the wrist: the lowest peak gradient for the band width (less skin strain when the wrist
        # bends); a little smoothstep keeps the ends soft
        lin = np.clip((dw + WRIST_HALF[0]) / (WRIST_HALF[0] + WRIST_HALF[1]), 0, 1)
        handw = (0.7 * lin + 0.3 * smoothstep(-WRIST_HALF[0], WRIST_HALF[1], dw)) * lower
        forew = lower - handw
        upperw = 1.0 - lower
        su = np.clip(np.einsum('ij,j->i', P - S, du) / np.linalg.norm(E - S), 0, 1)
        sf = np.clip(np.einsum('ij,j->i', P - E, df) / np.linalg.norm(Wr - E), 0, 1)
        arm_twist_share = 1.0 - smoothstep(0.0, UPPER_TWIST_END, su)
        fore_twist_share = np.clip(sf / 0.85, 0, 1)   # pronation ramps elbow -> wrist like the radius, complete before the wrist band

        # Torso/clavicle influence must be gone by mid upper arm: even 1% left on a cuff drags it when the arm lifts.
        g = np.einsum('ij,j->i', P - S, du) / np.linalg.norm(E - S)
        cs_old = c[sel]
        cs = cs_old + (1 - cs_old) * smoothstep(0.25, 0.60, g)
        rest_scale = np.where(cs_old < 1, (1 - cs) / np.maximum(1 - cs_old, 1e-9), 0.0)
        share = {
            idx[p + 'ArmTwist']: cs * upperw * arm_twist_share,
            idx[arm]: cs * upperw * (1 - arm_twist_share),
            idx[fore]: cs * forew * (1 - fore_twist_share),
            idx[p + 'ForeArmTwist']: cs * forew * fore_twist_share,
            idx[hand]: cs * handw,
        }
        rows = np.flatnonzero(sel)
        for k, i in enumerate(rows):
            infl = {}
            for j, w in zip(J[i], W[i]):
                if w > 0 and j not in (jid[arm], jid[fore], jid[hand]):
                    infl[int(j)] = infl.get(int(j), 0.0) + float(w) * rest_scale[k]
            for j, w in share.items():
                if w[k] > 1e-6:
                    infl[j] = infl.get(j, 0.0) + float(w[k])
            top = sorted(infl.items(), key=lambda kv: kv[1], reverse=True)[:4]
            tot = sum(w for _, w in top)
            J[i] = 0
            W[i] = 0
            for slot, (j, w) in enumerate(top):
                J[i, slot], W[i, slot] = j, w / tot
        print(f'{side}: elbow moved {np.linalg.norm(E - world[fore][:3, 3]) * 1000:.1f} mm, '
              f'upper {np.linalg.norm(E - S) * 1000:.0f} mm / forearm {np.linalg.norm(Wr - E) * 1000:.0f} mm, '
              f'{len(rows)} vertices reweighted')

    if len(new_names) > 255:
        raise ValueError('Too many joints for UNSIGNED_BYTE indices.')
    assert np.allclose(W.sum(1), 1, atol=1e-5)

    # write weights back in place (same accessors, same sizes)
    jv = view(doc, data, prim['attributes']['JOINTS_0'])
    wv = view(doc, data, prim['attributes']['WEIGHTS_0'])
    jv[...] = J.astype(np.uint8)
    wv[...] = W.astype(np.float32)
    del jv, wv   # release the buffer exports before the bytearray grows

    # new inverse bind matrices for every joint (moved arm bones + appended twist bones)
    orig_ibm = view(doc, data, skin['inverseBindMatrices']).reshape(-1, 4, 4).copy()   # column-major, as stored
    moved = {n for n in new_names if n.endswith(('Arm', 'ForeArm', 'Twist'))}
    out_ibm = np.stack([np.linalg.inv(new_world[n]).T.astype('<f4') if n in moved or i >= len(orig_ibm) else orig_ibm[i]
                        for i, n in enumerate(new_names)])
    acc = doc['accessors'][skin['inverseBindMatrices']]
    acc['bufferView'] = append_view(doc, data, out_ibm.tobytes())
    acc['byteOffset'] = 0
    acc['count'] = len(new_names)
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
