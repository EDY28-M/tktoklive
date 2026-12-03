"""Close the pale gaps at the brow tails.

repaint_eyes.py front-projects the eye/brow area onto a planar atlas. Triangles hidden behind another surface in that
projection (the overhang and walls of the modelled brow slab, the lid creases) cannot take the painted texture, so they
were all mapped to one skin-coloured swatch. On the brow slab those triangles turn toward the camera as soon as the
head yaws, and the brow tail shows pale wedges. A few loose hair islands (AI-mesh debris picked up by the hair split)
also float in front of the brows as dark-red flecks.

This step (pure NumPy/Pillow, operates on the published GLB):
  1. paints a brow-coloured swatch next to the skin swatch and remaps every hidden triangle whose planar projection
     falls inside the painted brow footprint to it;
  2. drops hair islands of fewer than HAIR_ISLAND_MAX triangles that float over a brow.

Usage:  python3 avatar-pipeline/fix_brow_folds.py in.glb out.glb
"""
import argparse
import io
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import binary_dilation, binary_opening, gaussian_filter, label, uniform_filter
from scipy.sparse import coo_matrix
from scipy.sparse.csgraph import connected_components

from repaint_eyes import (FIN_SWATCH, REGION_X, REGION_Y, add_accessor, add_view, fill_from, image_of, read, read_glb,
                          write_glb)

BROW_DILATE_PX = 12            # ~1 mm around the painted hair: the slab walls sit just outside the paint
BROW_BAND_Y = (0.695, 0.728)   # brow height range (m)
HAIR_ISLAND_MAX = 50           # triangles; the hair shell itself is one ~40k-triangle component
TEMPLE_BOX_X = ((0.02, 0.12), (0.88, 0.98))   # atlas u ranges just outside each brow tail
TEMPLE_BOX_V = (0.23, 0.39)                   # atlas v range (brow tail to upper lid)


def disk(r):
    y, x = np.mgrid[-r:r + 1, -r:r + 1]
    return x * x + y * y <= r * r


def brow_mask(col):
    """Painted brow hair in the eye atlas (both halves)."""
    mx, mn = col.max(-1), col.min(-1)
    sat = (mx - mn) / (mx + 1e-6)
    rows = np.arange(col.shape[0])[:, None]
    hair = (sat > 0.5) & (mx < 0.85) & (rows < col.shape[0] * 0.36)
    lab, _ = label(binary_opening(hair, disk(1)))
    sizes = np.bincount(lab.ravel())
    sizes[0] = 0
    hair = (sizes > 2000)[lab]
    return hair, binary_dilation(hair, disk(BROW_DILATE_PX))


def atlas_px(P, shape):
    """repaint_eyes.py planar layout: x<0 side on the left half, x>0 on the right half."""
    h, w = shape[:2]
    sign = np.where(P[:, 0] < 0, -1.0, 1.0)
    lo = np.minimum(sign * REGION_X[0], sign * REGION_X[1])
    u = (P[:, 0] - lo) / (REGION_X[1] - REGION_X[0])
    v = (REGION_Y[1] - P[:, 1]) / (REGION_Y[1] - REGION_Y[0])
    half = np.where(sign < 0, 0.0, 0.5)
    px = np.clip(((half + u * 0.5) * w).astype(int), 0, w - 1)
    py = np.clip((v * h).astype(int), 0, h - 1)
    return px, py


def blend_temple_patches(col, footprint):
    """Below each brow tail the planar layout holds a flat inpainted patch brighter than the skin around it, ringed by
    dark notches; at the temple's grazing angle it reads as white shards. Re-inpaint both from the surrounding skin."""
    c = col.astype(np.float32) / 255
    lum = c[..., 0] * 0.30 + c[..., 1] * 0.59 + c[..., 2] * 0.11
    std = np.sqrt(np.clip(uniform_filter(lum ** 2, 5) - uniform_filter(lum, 5) ** 2, 0, None))
    h, w = lum.shape
    defect = np.zeros((h, w), bool)
    for x0, x1 in TEMPLE_BOX_X:
        box = np.zeros((h, w), bool)
        box[int(TEMPLE_BOX_V[0] * h):int(TEMPLE_BOX_V[1] * h), int(x0 * w):int(x1 * w)] = True
        flat = box & (std < 0.001) & ~footprint          # the patch is one constant colour; skin never is
        lab, n = label(flat)
        if n == 0:
            continue
        sizes = np.bincount(lab.ravel())
        sizes[0] = 0
        core = lab == sizes.argmax()
        patch = box & ~footprint & (np.abs(c - c[core].mean(0)).max(-1) < 0.02)
        ring = binary_dilation(patch, disk(12)) & ~binary_dilation(patch, disk(4)) & box & ~footprint
        if lum[core].mean() < np.median(lum[ring]) + 0.02:
            continue
        notch = box & ~footprint & (lum < uniform_filter(lum, 15) - 0.08)
        defect |= binary_dilation(patch | notch, disk(2))
    out = fill_from(c, ~defect)
    out = np.where(defect[..., None], gaussian_filter(out, (2, 2, 0)), c)
    print(f'temple patches: {int(defect.sum())} texels re-inpainted')
    return (np.clip(out, 0, 1) * 255 + 0.5).astype(np.uint8)


def png_bytes(arr):
    buf = io.BytesIO()
    Image.fromarray(arr).save(buf, 'PNG', optimize=True)
    return buf.getvalue()


def replace_image(doc, data, tex_index, arr):
    img = doc['images'][doc['textures'][tex_index]['source']]
    img['bufferView'] = add_view(doc, data, png_bytes(arr))
    img['mimeType'] = 'image/png'


def recolor_brow_folds(doc, data):
    mesh = next(m for m in doc['meshes'] if any(doc['materials'][p['material']].get('name') == 'Valentina_Eyes'
                                                 for p in m['primitives']))
    prim = next(p for p in mesh['primitives'] if doc['materials'][p['material']].get('name') == 'Valentina_Eyes')
    mat = doc['materials'][prim['material']]
    pbr = mat['pbrMetallicRoughness']
    col = np.asarray(image_of(doc, data, pbr['baseColorTexture']['index']).convert('RGB')).copy()
    mr = np.asarray(image_of(doc, data, pbr['metallicRoughnessTexture']['index']).convert('RGB')).copy()
    nrm = np.asarray(image_of(doc, data, mat['normalTexture']['index']).convert('RGB')).copy()
    h, w = col.shape[:2]
    sw = FIN_SWATCH
    skin_uv = np.array([1 - 1.5 * sw / w, sw / 2 / h])
    brow_uv = np.array([1 - 0.5 * sw / w, 1.5 * sw / h])       # below the lash swatch (top-right corner)

    hair, footprint = brow_mask(col.astype(np.float32) / 255)
    col = blend_temple_patches(col, footprint)
    tone = np.median(col[hair], axis=0)
    col[sw:2 * sw, -sw:] = tone
    mr[sw:2 * sw, -sw:] = [0, 160, 0]                          # roughness ~0.63, like the painted hair
    nrm[sw:2 * sw, -sw:] = [128, 128, 255]

    A = prim['attributes']
    P = read(doc, data, A['POSITION']).astype(np.float64)
    UV = read(doc, data, A['TEXCOORD_0']).astype(np.float64)
    tris = read(doc, data, prim['indices']).reshape(-1, 3)
    folded = np.all(np.abs(UV - skin_uv) < 1e-3, axis=1)
    hidden = np.all(folded[tris], axis=1)
    centre = P[tris].mean(1)
    px, py = atlas_px(centre, col.shape)
    on_brow = hidden & footprint[py, px] & (centre[:, 1] > BROW_BAND_Y[0]) & (centre[:, 1] < BROW_BAND_Y[1])
    # per vertex: a fold tip that sticks out past the painted footprint keeps the skin tone, so it fades out
    verts = np.unique(tris[on_brow])
    vx, vy = atlas_px(P[verts], col.shape)
    verts = verts[footprint[vy, vx]]
    UV[verts] = brow_uv
    A['TEXCOORD_0'] = add_accessor(doc, data, UV.astype(np.float32), 'VEC2')

    replace_image(doc, data, pbr['baseColorTexture']['index'], col)
    replace_image(doc, data, pbr['metallicRoughnessTexture']['index'], mr)
    replace_image(doc, data, mat['normalTexture']['index'], nrm)
    print(f'brow folds: {on_brow.sum()} of {hidden.sum()} hidden triangles recoloured to the brow tone {tone.tolist()}')


def drop_brow_hair_islands(doc, data):
    mesh = next(m for m in doc['meshes'] if 'hair' in m.get('name', '').lower())
    prim = mesh['primitives'][0]
    P = read(doc, data, prim['attributes']['POSITION']).astype(np.float64)
    tris = read(doc, data, prim['indices']).reshape(-1, 3)
    _, weld = np.unique(P.round(6), axis=0, return_inverse=True)
    weld = weld.ravel()
    W = weld[tris]
    edges = np.concatenate([W[:, [0, 1]], W[:, [1, 2]], W[:, [2, 0]]])
    n = weld.max() + 1
    _, comp = connected_components(coo_matrix((np.ones(len(edges)), (edges[:, 0], edges[:, 1])), shape=(n, n)),
                                   directed=False)
    tri_comp = comp[W[:, 0]]
    sizes = np.bincount(tri_comp)
    centre = np.zeros((len(sizes), 3))
    np.add.at(centre, tri_comp, P[tris].mean(1))
    centre /= np.maximum(sizes, 1)[:, None]
    small = sizes < HAIR_ISLAND_MAX
    over_brow = ((centre[:, 1] > BROW_BAND_Y[0]) & (centre[:, 1] < BROW_BAND_Y[1])
                 & (np.abs(centre[:, 0]) > REGION_X[0]) & (np.abs(centre[:, 0]) < REGION_X[1]) & (centre[:, 2] > 0.10))
    drop = small & over_brow
    keep = ~drop[tri_comp]
    prim['indices'] = add_accessor(doc, data, tris[keep].astype(np.uint32).reshape(-1), 'SCALAR', 34963)
    print(f'hair islands over the brows: dropped {int(drop.sum())} ({int((~keep).sum())} triangles)')


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('src', type=Path)
    ap.add_argument('dst', type=Path)
    args = ap.parse_args()
    if args.src.resolve() == args.dst.resolve():
        raise SystemExit('Write to a new file; the input is the pipeline baseline.')
    doc, data = read_glb(args.src)
    recolor_brow_folds(doc, data)
    drop_brow_hair_islands(doc, data)
    write_glb(args.dst, doc, data)
    print(f'wrote {args.dst} ({args.dst.stat().st_size / 1e6:.1f} MB)')


if __name__ == '__main__':
    main()
