"""
Local Neural Image-to-3D Reconstruction Pipeline for Valentina (Apple Silicon M4 / TripoSR)
Uses OpenCV border-connected studio background matting + TripoSR neural triplane reconstruction
at high resolution (`mc_resolution=320`) to produce a true sculpted 3D mesh (ZERO geometric primitives).
"""

import os
import sys
import time
import cv2
import numpy as np
import torch
from PIL import Image

TRIPOSR_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "TripoSR")
sys.path.insert(0, TRIPOSR_DIR)

from tsr.system import TSR
from tsr.utils import resize_foreground


def matte_studio_background(image_path: str, out_rgba_path: str) -> Image.Image:
    """Cleanly removes the uniform light-gray studio backdrop using border flood-fill + feathered alpha."""
    bgr = cv2.imread(image_path, cv2.IMREAD_COLOR)
    if bgr is None:
        raise FileNotFoundError(f"Could not read reference image: {image_path}")

    h, w = bgr.shape[:2]
    # Sample studio background color from the four corners
    corners = np.vstack([
        bgr[0:12, 0:12].reshape(-1, 3),
        bgr[0:12, w - 12 : w].reshape(-1, 3),
        bgr[h - 12 : h, 0:12].reshape(-1, 3),
        bgr[h - 12 : h, w - 12 : w].reshape(-1, 3),
    ])
    bg_color = np.median(corners, axis=0).astype(np.float32)

    # Color distance in Lab space for clean separation even near cream blouse
    lab = cv2.cvtColor(bgr, cv2.COLOR_BGR2LAB).astype(np.float32)
    bg_bgr_patch = np.uint8([[bg_color]])
    bg_lab = cv2.cvtColor(bg_bgr_patch, cv2.COLOR_BGR2LAB)[0, 0].astype(np.float32)
    dist = np.linalg.norm(lab - bg_lab[None, None, :], axis=2)

    # Border-connected background mask so interior cream blouse is NEVER removed!
    bg_candidates = (dist < 14.0).astype(np.uint8)
    num_labels, labels = cv2.connectedComponents(bg_candidates, connectivity=8)
    border_labels = set(
        np.concatenate([labels[0, :], labels[-1, :], labels[:, 0], labels[:, -1]]).tolist()
    )
    border_labels.discard(0)

    is_bg = np.isin(labels, list(border_labels)).astype(np.uint8)
    fg_mask = (1 - is_bg) * 255

    # Clean morphological close + subtle anti-aliased edge feather
    kernel = cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (3, 3))
    fg_mask = cv2.morphologyEx(fg_mask, cv2.MORPH_CLOSE, kernel, iterations=2)
    alpha = cv2.GaussianBlur(fg_mask, (3, 3), 0.7)

    rgb = cv2.cvtColor(bgr, cv2.COLOR_BGR2RGB)
    rgba = np.dstack([rgb, alpha])
    pil_rgba = Image.fromarray(rgba, mode="RGBA")
    pil_rgba.save(out_rgba_path)
    return pil_rgba


def reconstruct_valentina(ref_path: str, out_glb_path: str, out_obj_path: str, mc_resolution: int = 320):
    t0 = time.time()
    device = "mps" if torch.backends.mps.is_available() else "cpu"
    print(f"[TripoSR] Loading model on device={device} (mc_resolution={mc_resolution})...")

    model = TSR.from_pretrained(
        "stabilityai/TripoSR",
        config_name="config.yaml",
        weight_name="model.ckpt",
    )
    model.renderer.set_chunk_size(8192)
    model.to(device)

    rgba_path = out_glb_path.replace(".glb", "_matte.png")
    pil_rgba = matte_studio_background(ref_path, rgba_path)
    image = resize_foreground(pil_rgba, ratio=0.85)
    # Composite onto 50% gray as expected by TripoSR training distribution
    arr = np.array(image, dtype=np.float32) / 255.0
    comp = arr[:, :, :3] * arr[:, :, 3:4] + (1.0 - arr[:, :, 3:4]) * 0.5
    input_img = Image.fromarray((comp * 255.0).astype(np.uint8))

    print(f"[TripoSR] Running neural triplane inference on {os.path.basename(ref_path)}...")
    with torch.no_grad():
        scene_codes = model([input_img], device=device)

    print(f"[TripoSR] Extracting high-resolution 3D mesh (mc_resolution={mc_resolution})...")
    meshes = model.extract_mesh(scene_codes, has_vertex_color=True, resolution=mc_resolution)
    mesh = meshes[0]

    os.makedirs(os.path.dirname(out_glb_path), exist_ok=True)
    mesh.export(out_glb_path)
    mesh.export(out_obj_path)
    elapsed = time.time() - t0
    print(
        f"TRIPOSR_RECONSTRUCTION_DONE: {out_glb_path} | verts={len(mesh.vertices)} | faces={len(mesh.faces)} | elapsed={elapsed:.1f}s"
    )


if __name__ == "__main__":
    base = os.path.dirname(os.path.abspath(__file__))
    ref = os.path.join(base, "references", "front_waist.jpg")
    out_glb = os.path.join(base, "input", "valentina_triposr_waist.glb")
    out_obj = os.path.join(base, "input", "valentina_triposr_waist.obj")
    reconstruct_valentina(ref, out_glb, out_obj, mc_resolution=320)
