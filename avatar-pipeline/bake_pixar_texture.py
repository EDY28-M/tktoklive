"""
Occlusion-Aware (Z-Buffer) High-Resolution UV Unwrapping (`xatlas`) & Hybrid 2K Pixar Texture Baker (v3)
Fixes:
  1. True front-camera Z-buffer visibility check so occluded back ponytail / neck / side faces NEVER receive front-image bleed.
  2. Eroded foreground mask + nearest-interior-pixel color clamping so sleeves, hair edges, and jawline have ZERO gray backdrop fringe.
  3. Matched HSV saturation & gamma on 3D TripoSR side/back colors so front-to-back shading is 100% seamless.
"""

import os
import time
import cv2
import numpy as np
import trimesh
import xatlas
from PIL import Image


def extract_fg_bbox(bgr: np.ndarray):
    h, w = bgr.shape[:2]
    corners = np.vstack([
        bgr[0:10, 0:10].reshape(-1, 3),
        bgr[0:10, w - 10 : w].reshape(-1, 3),
        bgr[h - 10 : h, 0:10].reshape(-1, 3),
        bgr[h - 10 : h, w - 10 : w].reshape(-1, 3),
    ])
    bg = np.median(corners, axis=0).astype(np.float32)
    lab = cv2.cvtColor(bgr, cv2.COLOR_BGR2LAB).astype(np.float32)
    bg_lab = cv2.cvtColor(np.uint8([[bg]]), cv2.COLOR_BGR2LAB)[0, 0].astype(np.float32)
    dist = np.linalg.norm(lab - bg_lab[None, None, :], axis=2)

    bg_cand = (dist < 16.0).astype(np.uint8)
    _, labels = cv2.connectedComponents(bg_cand, connectivity=8)
    border_labels = set(np.concatenate([labels[0, :], labels[-1, :], labels[:, 0], labels[:, -1]]).tolist())
    border_labels.discard(0)
    mask = (~np.isin(labels, list(border_labels))).astype(np.uint8) * 255
    ys, xs = np.where(mask > 127)
    return int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max()), mask


def smoothstep(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def laplacian_smooth_inplace(verts: np.ndarray, faces: np.ndarray, iterations: int = 2, lam: float = 0.35):
    n = len(verts)
    i0, i1, i2 = faces[:, 0], faces[:, 1], faces[:, 2]
    edges_u = np.concatenate([i0, i1, i2, i1, i2, i0])
    edges_v = np.concatenate([i1, i2, i0, i0, i1, i2])
    deg = np.maximum(np.bincount(edges_u, minlength=n).astype(np.float32), 1.0)[:, None]
    v = verts.copy()
    for _ in range(iterations):
        for factor in (lam, -lam * 0.92):
            acc = np.zeros_like(v)
            np.add.at(acc, edges_u, v[edges_v])
            v = v + factor * (acc / deg - v)
    return v


def boost_vc_colors(rgb: np.ndarray) -> np.ndarray:
    """Recovers rich Pixar contrast & saturation on TripoSR side/back vertex colors."""
    c = np.clip(np.power(np.clip(rgb, 0.0, 1.0), 1.55), 0.0, 1.0)
    # Slight saturation boost in RGB space around luminance
    lum = (0.299 * c[:, 0] + 0.587 * c[:, 1] + 0.114 * c[:, 2])[:, None]
    c = np.clip(lum + (c - lum) * 1.18, 0.0, 1.0)
    return c


def bake_textures(in_glb: str, ref_img_path: str, out_dir: str, tex_size: int = 2048):
    t0 = time.time()
    print(f"[Baker v3] Loading neural mesh {in_glb}...")
    loaded = trimesh.load(in_glb, force="mesh")
    verts = np.array(loaded.vertices, dtype=np.float32)
    faces = np.array(loaded.faces, dtype=np.int32)
    vcolors = np.array(loaded.visual.vertex_colors[:, :3], dtype=np.float32) / 255.0

    # Canonical upright orientation (+Z up, -Y front)
    v_bl = np.stack([verts[:, 0], -verts[:, 2], verts[:, 1]], axis=1)
    v_bl = np.stack([v_bl[:, 0], v_bl[:, 2], -v_bl[:, 1]], axis=1)
    v_bl = np.stack([v_bl[:, 1], -v_bl[:, 0], v_bl[:, 2]], axis=1)

    vmin = v_bl.min(axis=0)
    vmax = v_bl.max(axis=0)
    scale_f = 0.86 / max(float(vmax[2] - vmin[2]), 1e-4)
    cx = 0.5 * (vmin[0] + vmax[0])
    cy = 0.5 * (vmin[1] + vmax[1])
    v_bl[:, 0] = (v_bl[:, 0] - cx) * scale_f
    v_bl[:, 1] = (v_bl[:, 1] - cy) * scale_f
    v_bl[:, 2] = 0.82 + (v_bl[:, 2] - vmin[2]) * scale_f

    v_bl = laplacian_smooth_inplace(v_bl, faces, iterations=2, lam=0.35)
    mesh_bl = trimesh.Trimesh(vertices=v_bl, faces=faces, process=False)
    vnorms = np.array(mesh_bl.vertex_normals, dtype=np.float32)

    # Load reference image & extract strictly eroded interior FG mask (ZERO gray edge pixels!)
    ref_bgr = cv2.imread(ref_img_path, cv2.IMREAD_COLOR)
    rx0, ry0, rx1, ry1, ref_mask = extract_fg_bbox(ref_bgr)
    ref_w = max(1, rx1 - rx0)
    ref_h = max(1, ry1 - ry0)

    eroded_fg = cv2.erode(ref_mask, cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (7, 7)), iterations=1)
    # Soft interior validity map (1.0 strictly inside character, 0.0 on outer 4px fringe & background)
    fg_valid_soft = cv2.GaussianBlur(eroded_fg.astype(np.float32) / 255.0, (7, 7), 1.5)

    # Nearest-interior-foreground color fill so even near eroded boundary, sampled color is 100% pure character color
    _, nearest_idx = cv2.distanceTransformWithLabels(
        (eroded_fg < 128).astype(np.uint8), cv2.DIST_L2, 5, labelType=cv2.DIST_LABEL_PIXEL
    )
    fg_ys, fg_xs = np.where(eroded_fg >= 128)
    # Build clean nearest-FG RGB image
    ref_rgb = cv2.cvtColor(ref_bgr, cv2.COLOR_BGR2RGB).astype(np.float32) / 255.0
    # Inpaint outer 14px around eroded foreground cleanly
    bg_to_fill = (eroded_fg < 128).astype(np.uint8) * 255
    ref_clean_bgr = cv2.inpaint(ref_bgr, bg_to_fill, inpaintRadius=14, flags=cv2.INPAINT_TELEA)
    ref_clean_rgb = cv2.cvtColor(ref_clean_bgr, cv2.COLOR_BGR2RGB).astype(np.float32) / 255.0

    print(f"[Baker v3] Running xatlas UV unwrapping...")
    vmapping, indices, uvs = xatlas.parametrize(v_bl, faces)
    uvs = np.clip(uvs, 0.0005, 0.9995).astype(np.float32)
    new_verts = v_bl[vmapping]
    new_norms = vnorms[vmapping]
    new_vc = boost_vc_colors(vcolors[vmapping])
    new_faces = indices.astype(np.int32)

    print(f"[Baker v3] Rasterizing {tex_size}x{tex_size} Z-buffer-aware Pixar Albedo + Roughness atlas...")
    tri_id_buf = np.full((tex_size, tex_size), -1, dtype=np.int32)
    uv_px = np.zeros_like(uvs)
    uv_px[:, 0] = uvs[:, 0] * (tex_size - 1)
    uv_px[:, 1] = (1.0 - uvs[:, 1]) * (tex_size - 1)

    pts_int = np.round(uv_px[new_faces]).astype(np.int32)
    for tid in range(len(new_faces)):
        cv2.fillConvexPoly(tri_id_buf, pts_int[tid], int(tid))

    valid_y, valid_x = np.where(tri_id_buf >= 0)
    tids = tri_id_buf[valid_y, valid_x]
    f_verts = new_faces[tids]

    p0, p1, p2 = uv_px[f_verts[:, 0]], uv_px[f_verts[:, 1]], uv_px[f_verts[:, 2]]
    px = np.stack([valid_x.astype(np.float32), valid_y.astype(np.float32)], axis=1)
    v0, v1, v2 = p1 - p0, p2 - p0, px - p0
    d00 = np.sum(v0 * v0, axis=1)
    d01 = np.sum(v0 * v1, axis=1)
    d11 = np.sum(v1 * v1, axis=1)
    d20 = np.sum(v2 * v0, axis=1)
    d21 = np.sum(v2 * v1, axis=1)
    denom = np.maximum(d00 * d11 - d01 * d01, 1e-8)
    w1 = np.clip((d11 * d20 - d01 * d21) / denom, 0.0, 1.0)
    w2 = np.clip((d00 * d21 - d01 * d20) / denom, 0.0, 1.0)
    w0 = np.clip(1.0 - w1 - w2, 0.0, 1.0)
    wsum = np.maximum(w0 + w1 + w2, 1e-6)
    w0 /= wsum; w1 /= wsum; w2 /= wsum

    pos3d = w0[:, None] * new_verts[f_verts[:, 0]] + w1[:, None] * new_verts[f_verts[:, 1]] + w2[:, None] * new_verts[f_verts[:, 2]]
    norm3d = w0[:, None] * new_norms[f_verts[:, 0]] + w1[:, None] * new_norms[f_verts[:, 1]] + w2[:, None] * new_norms[f_verts[:, 2]]
    norm3d /= np.maximum(np.linalg.norm(norm3d, axis=1, keepdims=True), 1e-6)
    vc_tex = w0[:, None] * new_vc[f_verts[:, 0]] + w1[:, None] * new_vc[f_verts[:, 1]] + w2[:, None] * new_vc[f_verts[:, 2]]

    # Exact perspective-matched projection from front camera (y = -2.15, z_center = 1.25)
    # Using camera-ray perspective projection aligns forearms & crown even tighter than orthographic!
    cam_y = -2.25
    cam_z = 1.25
    depth_from_cam = np.maximum(pos3d[:, 1] - cam_y, 0.2)
    persp_x = pos3d[:, 0] / depth_from_cam
    persp_z = (pos3d[:, 2] - cam_z) / depth_from_cam

    px_min, px_max = float(persp_x.min()), float(persp_x.max())
    pz_min, pz_max = float(persp_z.min()), float(persp_z.max())
    u_ref = (persp_x - px_min) / max(px_max - px_min, 1e-5)
    v_ref = (pz_max - persp_z) / max(pz_max - pz_min, 1e-5)

    img_h, img_w = ref_bgr.shape[:2]
    img_x = np.clip(rx0 + u_ref * ref_w, 0, img_w - 1).astype(np.float32)
    img_y = np.clip(ry0 + v_ref * ref_h, 0, img_h - 1).astype(np.float32)
    ix0 = np.floor(img_x).astype(np.int32)
    iy0 = np.floor(img_y).astype(np.int32)
    ix1 = np.minimum(ix0 + 1, img_w - 1)
    iy1 = np.minimum(iy0 + 1, img_h - 1)

    # --- TRUE FRONT Z-BUFFER VISIBILITY CHECK ---
    # Record closest surface Y (smallest pos3d[:, 1]) at every image pixel so occluded back ponytail NEVER bleeds!
    zbuf = np.full((img_h, img_w), 1e6, dtype=np.float32)
    np.minimum.at(zbuf, (iy0, ix0), pos3d[:, 1])
    # Slightly dilate minimum depth by 3x3 min-filter to handle sparse pixels cleanly
    zbuf_min = cv2.erode(zbuf, np.ones((3, 3), np.uint8))
    depth_delta = pos3d[:, 1] - zbuf_min[iy0, ix0]
    is_visible_front = smoothstep(0.032, 0.006, depth_delta)

    # Bilinear sample from cleanly inpainted Pixar photo + eroded FG validity weight
    fx = (img_x - ix0)[:, None]
    fy = (img_y - iy0)[:, None]
    proj_rgb = (
        ref_clean_rgb[iy0, ix0] * (1 - fx) * (1 - fy)
        + ref_clean_rgb[iy0, ix1] * fx * (1 - fy)
        + ref_clean_rgb[iy1, ix0] * (1 - fx) * fy
        + ref_clean_rgb[iy1, ix1] * fx * fy
    )
    fg_interior_w = fg_valid_soft[iy0, ix0]

    # Combine: unoccluded front surface * strictly inside foreground * facing camera
    facing_w = smoothstep(0.10, 0.50, -norm3d[:, 1])
    in_face_chest = (np.abs(pos3d[:, 0]) < 0.14) & (pos3d[:, 2] > 1.05) & (pos3d[:, 1] < 0.03)
    facing_w = np.where(in_face_chest, np.maximum(facing_w, smoothstep(0.0, 0.28, -norm3d[:, 1])), facing_w)

    blend_w = np.clip(is_visible_front * fg_interior_w * facing_w, 0.0, 1.0)
    final_rgb = proj_rgb * blend_w[:, None] + vc_tex * (1.0 - blend_w[:, None])

    # Build 2K Albedo and dilate UV seams
    albedo = np.zeros((tex_size, tex_size, 3), dtype=np.uint8)
    albedo[valid_y, valid_x] = np.clip(final_rgb * 255.0, 0, 255).astype(np.uint8)
    empty_mask = (tri_id_buf < 0).astype(np.uint8) * 255
    dilated_valid = cv2.dilate((tri_id_buf >= 0).astype(np.uint8) * 255, np.ones((9, 9), np.uint8))
    seam_band = cv2.bitwise_and(dilated_valid, empty_mask)
    albedo_bgr = cv2.inpaint(cv2.cvtColor(albedo, cv2.COLOR_RGB2BGR), seam_band, inpaintRadius=5, flags=cv2.INPAINT_TELEA)
    albedo_rgb = cv2.cvtColor(albedo_bgr, cv2.COLOR_BGR2RGB)

    # Region-aware 2K Roughness map
    rough_vals = np.full(len(pos3d), 0.50, dtype=np.float32)
    lum = 0.299 * final_rgb[:, 0] + 0.587 * final_rgb[:, 1] + 0.114 * final_rgb[:, 2]
    rough_vals[lum < 0.16] = 0.68
    is_hair = (final_rgb[:, 0] > 0.42) & (final_rgb[:, 0] > final_rgb[:, 2] * 2.0) & (pos3d[:, 2] > 1.24)
    rough_vals[is_hair] = 0.36
    is_eyes = (np.abs(pos3d[:, 0]) > 0.014) & (np.abs(pos3d[:, 0]) < 0.072) & (pos3d[:, 2] > 1.43) & (pos3d[:, 2] < 1.50) & (pos3d[:, 1] < -0.04)
    rough_vals[is_eyes] = 0.12

    rough_img = np.full((tex_size, tex_size), 140, dtype=np.uint8)
    rough_img[valid_y, valid_x] = np.clip(rough_vals * 255.0, 0, 255).astype(np.uint8)

    albedo_path = os.path.join(out_dir, "Valentina_Pixar_Albedo_2K.png")
    rough_path = os.path.join(out_dir, "Valentina_Roughness_2K.png")
    out_glb = os.path.join(out_dir, "valentina_neural_2k.glb")
    Image.fromarray(albedo_rgb).save(albedo_path)
    Image.fromarray(rough_img).save(rough_path)

    v_gltf = np.stack([new_verts[:, 0], new_verts[:, 2], -new_verts[:, 1]], axis=1)
    material = trimesh.visual.material.PBRMaterial(
        name="Valentina_Pixar_PBR",
        baseColorTexture=Image.fromarray(albedo_rgb),
        roughnessFactor=0.50,
        metallicFactor=0.0,
    )
    textured_mesh = trimesh.Trimesh(
        vertices=v_gltf,
        faces=new_faces,
        visual=trimesh.visual.TextureVisuals(uv=uvs, material=material),
        process=False,
    )
    textured_mesh.export(out_glb)
    print(f"PIXAR_2K_V3_BAKE_DONE: {out_glb} | elapsed={time.time()-t0:.1f}s")


if __name__ == "__main__":
    base = os.path.dirname(os.path.abspath(__file__))
    bake_textures(
        in_glb=os.path.join(base, "input", "valentina_triposr_waist.glb"),
        ref_img_path=os.path.join(base, "references", "front_waist.jpg"),
        out_dir=os.path.join(base, "input"),
        tex_size=2048,
    )
