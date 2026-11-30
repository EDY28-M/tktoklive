"""Shorten Valentina's provisional meshes from cuff to fingertip and correct the wrist pivots."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
from tempfile import NamedTemporaryFile

import numpy as np

from polish_placeholder_jaw import CHUNK_BIN, CHUNK_JSON, GLB_MAGIC


def glb(source):
    magic, version, size, json_size, tag = struct.unpack_from('<5I', source)
    if (magic, version, size, tag) != (GLB_MAGIC, 2, len(source), CHUNK_JSON):
        raise ValueError('Expected a glTF 2 GLB.')
    doc = json.loads(source[20:20 + json_size])
    length, tag = struct.unpack_from('<2I', source, 20 + json_size)
    data = source[28 + json_size:]
    if tag != CHUNK_BIN or length != len(data) or len(doc['buffers']) != 1:
        raise ValueError('Expected a single embedded binary buffer.')
    return doc, bytearray(data)


def encode(doc, data):
    metadata = json.dumps(doc, separators=(',', ':')).encode()
    metadata += b' ' * ((-len(metadata)) % 4)
    return (struct.pack('<5I', GLB_MAGIC, 2, 28 + len(metadata) + len(data), len(metadata), CHUNK_JSON)
            + metadata + struct.pack('<2I', len(data), CHUNK_BIN) + data)


def accessor_view(doc, data, index):
    a = doc['accessors'][index]
    view = doc['bufferViews'][a['bufferView']]
    columns = {'VEC3': 3, 'VEC4': 4, 'MAT4': 16}[a['type']]
    dtype = {5121: '<u1', 5126: '<f4'}[a['componentType']]
    if a.get('sparse') or view.get('byteStride') or view['buffer'] != 0:
        raise ValueError('Expected tightly packed provisional body and skin data.')
    return np.frombuffer(data, dtype, a['count'] * columns,
                         view.get('byteOffset', 0) + a.get('byteOffset', 0)).reshape(-1, columns)


def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def smooth_arm_weights(position, joints, weights, upper, fore, hand, axis, elbow, wrist, sign):
    elbow_t = np.einsum('ij,j->i', position - elbow, axis)
    wrist_t = np.einsum('ij,j->i', position - wrist, axis)
    chain = [upper, fore, hand]
    chain_weight = (weights * np.isin(joints, chain)).sum(1)
    active = (position[:, 0] * sign > .23) & (chain_weight > .48) & (elbow_t > -.075)
    blend = smoothstep(-.075, -.035, elbow_t)
    shoulder = 1 - smoothstep(-.060, .053, elbow_t)
    wrist_blend = smoothstep(-.037, .032, wrist_t)

    # Feather the original upper-arm weights into an anatomically local chain.
    # In particular no shoulder or sleeve weights may reach the rigid fingers.
    for i in np.flatnonzero(active):
        local = {}
        for joint, weight in zip(joints[i], weights[i]):
            if weight:
                local[joint] = local.get(joint, 0) + weight * (1 - blend[i])
        lower = 1 - shoulder[i]
        for joint, weight in zip(chain, (shoulder[i], lower * (1 - wrist_blend[i]), lower * wrist_blend[i])):
            local[joint] = local.get(joint, 0) + weight * blend[i]
        pairs = sorted(((joint, weight) for joint, weight in local.items() if weight > 1e-8),
                       key=lambda pair: pair[1], reverse=True)[:4]
        total = sum(weight for _, weight in pairs)
        joints[i], weights[i] = 0, 0
        for slot, (joint, weight) in enumerate(pairs):
            joints[i, slot], weights[i, slot] = joint, weight / total


def repair(doc, data):
    body = next(node for node in doc['nodes'] if node['name'] == 'Valentina_Body')
    (primitive,) = doc['meshes'][body['mesh']]['primitives']
    attrs = primitive['attributes']
    skin = doc['skins'][body['skin']]
    position, normal, joints, weights = [
        accessor_view(doc, data, attrs[key]) for key in ('POSITION', 'NORMAL', 'JOINTS_0', 'WEIGHTS_0')
    ]
    inverse_bind = accessor_view(doc, data, skin['inverseBindMatrices']).reshape(-1, 4, 4).transpose(0, 2, 1)
    joint_names = {doc['nodes'][index]['name']: i for i, index in enumerate(skin['joints'])}

    # Only the matching provisional body may be processed, even when a separate facial correction was applied.
    digest = hashlib.sha256()
    for array in (position, normal, joints, weights, inverse_bind):
        digest.update(array.tobytes())
    if digest.hexdigest() != '7702e0f7923d9280d59a441ab75374f2dab8256e0c0d81464bee3147a5d8a9b1':
        raise ValueError('Expected Valentina’s original provisional body and bind rig; input must not be hand-polished.')

    for side, sign in [('Left', 1), ('Right', -1)]:
        upper, fore, hand = [joint_names[f'mixamorig{side}{bone}'] for bone in ('Arm', 'ForeArm', 'Hand')]
        fore_bind, hand_bind = np.linalg.inv(inverse_bind[[fore, hand]].astype(np.float64))
        fore_axis = fore_bind[:3, 1]
        fore_axis /= np.linalg.norm(fore_axis)
        old_wrist = hand_bind[:3, 3].copy()
        cuff_t = -.112
        anatomical_wrist_t = -.062
        cuff = old_wrist + cuff_t * fore_axis
        xyz = position.astype(np.float64) - cuff
        axial = np.einsum('ij,j->i', xyz, fore_axis)
        hand_weight = (weights * (joints == hand)).sum(axis=1)
        fore_weight = (weights * (joints == fore)).sum(axis=1)
        pair_weight = hand_weight + fore_weight
        arm = (position[:, 0] * sign > .23) & (pair_weight > .45)
        active = arm & (axial > 0)
        d = axial[active]
        radial = xyz[active] - np.outer(d, fore_axis)

        # Monotone axial compression reaches ~43% at the tips, with derivative 1 at the cuff.
        target_scale, ease = .54, .018

        def shorten(u):
            return target_scale * u - (1 - target_scale) * ease * np.expm1(-u / ease)

        stretch = target_scale + (1 - target_scale) * np.exp(-d / ease)
        thin = 1 - .17 * (1 - np.exp(-(d / .053) ** 2))
        thin_slope = -.34 * d / .053**2 * np.exp(-(d / .053) ** 2)
        shortened = shorten(d)
        new_position = cuff + np.outer(shortened, fore_axis) + radial * thin[:, None]
        # Transform existing smooth normals by the inverse transpose of the local deformation.
        initial_normal = normal[active].astype(np.float64)
        parallel = np.einsum('ij,j->i', initial_normal, fore_axis)
        new_radial_normal = (initial_normal - np.outer(parallel, fore_axis)) / thin[:, None]
        axial_normal = (parallel - thin_slope * np.einsum('ij,ij->i', new_radial_normal, radial)) / stretch
        new_normal = new_radial_normal + np.outer(axial_normal, fore_axis)
        new_normal /= np.linalg.norm(new_normal, axis=1, keepdims=True)
        position[active] = new_position
        normal[active] = new_normal
        assert np.isfinite(new_position).all() and np.isfinite(new_normal).all()
        assert shorten(d.max()) < d.max() * .60

        wrist_offset = float(shorten(anatomical_wrist_t - cuff_t))
        new_wrist = cuff + wrist_offset * fore_axis
        hand_bind[:3, 3] = new_wrist
        inverse_bind[hand] = np.linalg.inv(hand_bind)
        hand_node = doc['nodes'][skin['joints'][hand]]
        hand_node['translation'] = (np.linalg.inv(fore_bind) @ [*new_wrist, 1])[:3].tolist()

        # Match the new articulation seam while preserving every unrelated joint and its weight.
        new_axial = axial.copy()
        new_axial[active] = shortened
        for i in np.flatnonzero(arm & ((axial > -.025) | (hand_weight > 0))):
            hand_amount = pair_weight[i] * smoothstep(-.020, .034, new_axial[i] - wrist_offset)
            for joint, amount in ((hand, hand_amount), (fore, pair_weight[i] - hand_amount)):
                slots = np.flatnonzero(joints[i] == joint)
                if not len(slots) and amount > 1e-7:
                    slots = np.flatnonzero(weights[i] == 0)[:1]
                    if not len(slots):
                        raise ValueError('Insufficient skin weight slots for the wrist correction.')
                    joints[i, slots[0]] = joint
                if len(slots):
                    weights[i, slots] = 0
                    weights[i, slots[0]] = amount
        smooth_arm_weights(position, joints, weights, upper, fore, hand, fore_axis,
                           fore_bind[:3, 3], new_wrist, sign)
        assert np.allclose(weights.sum(1), 1, atol=2e-6)
        print(f'{side}: cuff-to-tip {d.max()*1000:.1f} -> {shorten(d.max())*1000:.1f} mm; '
              f'pivot moved {np.linalg.norm(new_wrist-old_wrist)*1000:.1f} mm toward elbow; {active.sum()} vertices')

    info = doc['accessors'][attrs['POSITION']]
    info['min'], info['max'] = position.min(0).tolist(), position.max(0).tolist()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    if args.source.resolve() == args.output.resolve():
        parser.error('Use a separate output path, then promote only after reviewing it.')
    try:
        doc, data = glb(args.source.read_bytes())
        repair(doc, data)
        encoded = encode(doc, data)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    with NamedTemporaryFile(dir=args.output.parent, prefix='.hand-', delete=False) as tmp:
        tmp.write(encoded)
    path = Path(tmp.name)
    path.chmod(0o644)
    path.replace(args.output)


if __name__ == '__main__':
    main()
