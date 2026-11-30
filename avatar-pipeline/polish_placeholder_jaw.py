"""Repair the provisional Valentina export's jagged jawOpen rim, without changing its bind mesh."""

import argparse
import hashlib
import json
from pathlib import Path
import struct
from tempfile import NamedTemporaryFile

import numpy as np


SOURCE_SHA256 = '4e9e8ba95990ddbd0d3d43ea28c3e5fa4a5fbfd5f04d67e671e554b84b0ca3a3'
GLTF_TYPES = {5121: '<u1', 5123: '<u2', 5125: '<u4', 5126: '<f4'}
CHUNK_JSON = 0x4E4F534A
CHUNK_BIN = 0x004E4942
GLB_MAGIC = 0x46546C67


def load_accessor(doc, binary, index):
    accessor = doc['accessors'][index]
    dtype = GLTF_TYPES[accessor['componentType']]
    columns = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4}[accessor['type']]

    def offset(spec):
        return doc['bufferViews'][spec['bufferView']].get('byteOffset', 0) + spec.get('byteOffset', 0)

    data = (np.frombuffer(binary, dtype, accessor['count'] * columns, offset(accessor)).reshape(-1, columns)
            if 'bufferView' in accessor else np.zeros((accessor['count'], columns), dtype))
    if (sparse := accessor.get('sparse')):
        data = data.copy()
        count = sparse['count']
        ids = sparse['indices']
        indices = np.frombuffer(binary, GLTF_TYPES[ids['componentType']], count, offset(ids))
        data[indices] = np.frombuffer(binary, dtype, count * columns, offset(sparse['values'])).reshape(-1, columns)
    return data


def mouth_rim(positions, boundary):
    # Coordinate window measured on the matching provisional export (glTF meters, +Y up).
    mouth = ((np.abs(positions[:, 0] + .0022) < .05) & (positions[:, 1] > .585)
             & (positions[:, 1] < .631) & (positions[:, 2] > .129))
    adjacency = {}
    for a, b in boundary[mouth[boundary].all(axis=1)]:
        adjacency.setdefault(a, []).append(b)
        adjacency.setdefault(b, []).append(a)

    seen = set()
    components = []
    for start in adjacency:
        if start in seen:
            continue
        component, pending = [], [start]
        while pending:
            node = pending.pop()
            if node in seen:
                continue
            seen.add(node)
            component.append(node)
            pending.extend(adjacency[node])
        components.append(component)

    rim = max(components, key=len)
    left = rim[np.argmin(positions[rim, 0])]
    right = rim[np.argmax(positions[rim, 0])]

    def routes(path):
        if path[-1] == right:
            yield path
        else:
            for next_vertex in adjacency[path[-1]]:
                if next_vertex not in path:
                    yield from routes(path + [next_vertex])

    upper = max(routes([left]), key=lambda path: positions[path, 1].mean())
    return rim, upper


def smooth_jaw(positions, edges, boundary, original):
    rim, upper = mouth_rim(positions, boundary)
    left, right = positions[rim, 0].min(), positions[rim, 0].max()
    x = np.abs((positions[:, 0] - (left + right) * .5) / ((right - left) * .5))

    def taper(factor):
        factor = np.clip(factor, 0, 1)
        return 1 - factor * factor * (3 - 2 * factor)

    # Keep the upper lip attached to the skull; rotate the lower lip rigidly with the jaw.
    angle = taper((x - .54) / .46)
    angle[upper] = 0
    c, s = np.cos(.12 * angle), np.sin(.12 * angle)
    y, z = positions[:, 1] - .655, positions[:, 2] + .015
    jaw = np.column_stack([np.zeros(len(positions)), (c - 1) * y - s * z, s * y + (c - 1) * z])
    blend = taper((np.abs(positions[:, 0] + .0022) - .018) / .008)
    correction = np.zeros_like(original)
    correction[rim] = ((jaw - original) * blend[:, None])[rim]

    # Spread the rim correction over seven topological rings, keeping all distant deltas exactly.
    a, b = edges.T
    src, dst = np.r_[a, b], np.r_[b, a]
    count = np.maximum(1, np.bincount(src, minlength=len(positions)))[:, None]
    band = np.zeros(len(positions), dtype=bool)
    band[rim] = True
    for _ in range(7):
        adjacent = np.zeros_like(band)
        np.logical_or.at(adjacent, src, band[dst])
        band |= adjacent
    band[rim] = False
    for _ in range(70):
        neighbor_sum = np.zeros_like(correction)
        np.add.at(neighbor_sum, src, correction[dst])
        correction[band] = (neighbor_sum / count)[band]

    repaired = original + correction
    rim_edges = boundary[np.isin(boundary, rim).all(axis=1)]
    jump = np.abs(np.diff(repaired[rim_edges, 1], axis=1)).max()
    if jump > .0021:
        raise ValueError(f'Lip rim has a residual jaw discontinuity of {jump * 1e3:.3f} mm')
    return repaired


def vertex_normals(positions, triangles):
    a, b, c = positions[triangles].transpose(1, 0, 2)
    cross = np.cross(b - a, c - a)
    values = np.zeros_like(positions)
    for column in triangles.T:
        np.add.at(values, column, cross)
    return values / np.maximum(1e-12, np.linalg.norm(values, axis=1, keepdims=True))


def polish(source):
    if hashlib.sha256(source).hexdigest() != SOURCE_SHA256:
        raise ValueError('Expected the original provisional GLB; use avatar-pipeline/export/valentina_rigged.glb.')

    json_size = struct.unpack_from('<I', source, 12)[0]
    doc = json.loads(source[20:20 + json_size])
    binary_start = 20 + json_size + 8
    binary = bytearray(source[binary_start:binary_start + doc['buffers'][0]['byteLength']])
    face = next(node for node in doc['nodes'] if node['name'] == 'Valentina_Face')
    mesh = doc['meshes'][face['mesh']]
    primitive, = mesh['primitives']
    target = primitive['targets'][mesh['extras']['targetNames'].index('jawOpen')]

    def read(index):
        return load_accessor(doc, binary, index)

    # Merge only for neighborhood calculations. The output keeps every exported UV/normal vertex.
    exported = read(primitive['attributes']['POSITION'])
    positions, representatives, welded = np.unique(exported, axis=0, return_index=True, return_inverse=True)
    triangles = welded[read(primitive['indices']).reshape(-1, 3)]
    raw_edges = np.concatenate([triangles[:, [0, 1]], triangles[:, [1, 2]], triangles[:, [2, 0]]])
    edges, counts = np.unique(np.sort(raw_edges, axis=1), axis=0, return_counts=True)
    original = read(target['POSITION'])[representatives]
    repaired = smooth_jaw(positions, edges, edges[counts == 1], original)

    normal_shift = (vertex_normals(positions + repaired, triangles)
                    - vertex_normals(positions + original, triangles))[welded]
    original_normals = read(target['NORMAL'])
    repaired_normals = original_normals + normal_shift
    affected = np.abs(repaired_normals - original_normals).max(axis=1) > 1e-7
    base = read(primitive['attributes']['NORMAL'])[affected]
    posed = repaired_normals[affected] + base
    repaired_normals[affected] = posed / np.maximum(1e-12, np.linalg.norm(posed, axis=1, keepdims=True)) - base
    repaired_normals[~affected] = original_normals[~affected]
    del original_normals, exported  # release views before appending buffers

    def append(array):
        binary.extend(bytes((-len(binary)) % 4))
        view = len(doc['bufferViews'])
        data = np.ascontiguousarray(array).tobytes()
        doc['bufferViews'].append({'buffer': 0, 'byteOffset': len(binary), 'byteLength': len(data)})
        binary.extend(data)
        return view

    for channel, array in [('POSITION', repaired[welded]), ('NORMAL', repaired_normals)]:
        array = np.ascontiguousarray(array, dtype='<f4')
        accessor = doc['accessors'][target[channel]]
        ids = np.flatnonzero(np.any(array != 0, axis=1)).astype('<u2')
        accessor['sparse'] = {
            'count': len(ids),
            'indices': {'bufferView': append(ids), 'componentType': 5123},
            'values': {'bufferView': append(array[ids])},
        }
        if 'max' in accessor:
            accessor['max'], accessor['min'] = array.max(0).tolist(), array.min(0).tolist()

    binary.extend(bytes((-len(binary)) % 4))
    doc['buffers'][0]['byteLength'] = len(binary)
    metadata = json.dumps(doc, separators=(',', ':')).encode()
    metadata += b' ' * ((-len(metadata)) % 4)
    return (struct.pack('<5I', GLB_MAGIC, 2, 28 + len(metadata) + len(binary), len(metadata), CHUNK_JSON)
            + metadata + struct.pack('<2I', len(binary), CHUNK_BIN) + binary)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path, help='Unmodified GLB from avatar-pipeline/export')
    parser.add_argument('output', type=Path, help='Separate destination GLB for the renderer')
    args = parser.parse_args()
    if args.source.resolve() == args.output.resolve():
        parser.error('The destination must not be the original export.')
    try:
        result = polish(args.source.read_bytes())
    except (OSError, ValueError) as error:
        parser.error(str(error))
    with NamedTemporaryFile(dir=args.output.parent, prefix='.jaw-', delete=False) as tmp:
        tmp.write(result)
    tmp_path = Path(tmp.name)
    tmp_path.chmod(0o644)
    tmp_path.replace(args.output)
    print(f'Wrote {args.output}: {hashlib.sha256(result).hexdigest()}')


if __name__ == '__main__':
    main()
