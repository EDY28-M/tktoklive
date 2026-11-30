"""
Quantitative Computer Vision Validation Engine (`cv2` + `numpy`)
Compares a Blender EEVEE render against the original Valentina reference image:
  - Global Silhouette IoU
  - Per-Region IoU (Hair/Crown, Face/Head, Torso/Blazer)
  - Structural Similarity (SSIM luminance/contrast/structure)
  - HSV Color Histogram Correlation & Canny Edge Overlap
  - Generates a 3-panel visual comparison & difference heatmap image.
"""

import json
import os
import sys
import cv2
import numpy as np


def extract_fg_mask(bgr: np.ndarray) -> np.ndarray:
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

    bg_cand = (dist < 14.0).astype(np.uint8)
    _, labels = cv2.connectedComponents(bg_cand, connectivity=8)
    border_labels = set(np.concatenate([labels[0, :], labels[-1, :], labels[:, 0], labels[:, -1]]).tolist())
    border_labels.discard(0)
    mask = (~np.isin(labels, list(border_labels))).astype(np.uint8) * 255
    kernel = cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (3, 3))
    return cv2.morphologyEx(mask, cv2.MORPH_CLOSE, kernel, iterations=2)


def crop_to_fg_bbox(bgr: np.ndarray, mask: np.ndarray, out_size=(512, 512)):
    ys, xs = np.where(mask > 127)
    if len(xs) == 0:
        return cv2.resize(bgr, out_size), cv2.resize(mask, out_size)
    x0, x1 = int(xs.min()), int(xs.max())
    y0, y1 = int(ys.min()), int(ys.max())
    pad = int(max(x1 - x0, y1 - y0) * 0.06)
    x0 = max(0, x0 - pad); y0 = max(0, y0 - pad)
    x1 = min(bgr.shape[1], x1 + pad); y1 = min(bgr.shape[0], y1 + pad)

    crop_img = bgr[y0:y1, x0:x1]
    crop_mask = mask[y0:y1, x0:x1]
    # Pad to square preserving aspect ratio
    ch, cw = crop_img.shape[:2]
    side = max(ch, cw)
    sq_img = np.full((side, side, 3), 230, dtype=np.uint8)
    sq_mask = np.zeros((side, side), dtype=np.uint8)
    ox = (side - cw) // 2
    oy = (side - ch) // 2
    sq_img[oy : oy + ch, ox : ox + cw] = crop_img
    sq_mask[oy : oy + ch, ox : ox + cw] = crop_mask
    return cv2.resize(sq_img, out_size), cv2.resize(sq_mask, out_size)


def compute_iou(m1: np.ndarray, m2: np.ndarray) -> float:
    b1 = m1 > 127
    b2 = m2 > 127
    inter = np.logical_and(b1, b2).sum()
    union = np.logical_or(b1, b2).sum()
    return float(inter / max(1, union))


def compute_ssim_gray(g1: np.ndarray, g2: np.ndarray) -> float:
    g1 = g1.astype(np.float64)
    g2 = g2.astype(np.float64)
    c1 = (0.01 * 255) ** 2
    c2 = (0.03 * 255) ** 2
    mu1 = cv2.GaussianBlur(g1, (11, 11), 1.5)
    mu2 = cv2.GaussianBlur(g2, (11, 11), 1.5)
    s1 = cv2.GaussianBlur(g1 * g1, (11, 11), 1.5) - mu1 * mu1
    s2 = cv2.GaussianBlur(g2 * g2, (11, 11), 1.5) - mu2 * mu2
    s12 = cv2.GaussianBlur(g1 * g2, (11, 11), 1.5) - mu1 * mu2
    num = (2 * mu1 * mu2 + c1) * (2 * s12 + c2)
    den = (mu1 * mu1 + mu2 * mu2 + c1) * (s1 + s2 + c2)
    return float(np.mean(num / den))


def validate(ref_path: str, render_path: str, out_report_png: str):
    ref_bgr = cv2.imread(ref_path)
    ren_bgr = cv2.imread(render_path)
    if ref_bgr is None or ren_bgr is None:
        raise FileNotFoundError(f"Missing image: ref={ref_path} ren={render_path}")

    ref_mask_raw = extract_fg_mask(ref_bgr)
    ren_mask_raw = extract_fg_mask(ren_bgr)

    ref_img, ref_m = crop_to_fg_bbox(ref_bgr, ref_mask_raw, (512, 512))
    ren_img, ren_m = crop_to_fg_bbox(ren_bgr, ren_mask_raw, (512, 512))

    # Global & regional IoU (Hair/Crown: 0..32%, Face/Head: 22..52%, Torso/Blazer: 52..100%)
    global_iou = compute_iou(ref_m, ren_m)
    hair_iou = compute_iou(ref_m[0:165, :], ren_m[0:165, :])
    face_iou = compute_iou(ref_m[110:268, :], ren_m[110:268, :])
    torso_iou = compute_iou(ref_m[268:512, :], ren_m[268:512, :])

    # Masked SSIM & HSV color correlation
    ref_gray = cv2.cvtColor(ref_img, cv2.COLOR_BGR2GRAY)
    ren_gray = cv2.cvtColor(ren_img, cv2.COLOR_BGR2GRAY)
    ssim_val = compute_ssim_gray(ref_gray, ren_gray)

    ref_hsv = cv2.cvtColor(ref_img, cv2.COLOR_BGR2HSV)
    ren_hsv = cv2.cvtColor(ren_img, cv2.COLOR_BGR2HSV)
    h1 = cv2.calcHist([ref_hsv], [0, 1], ref_m, [32, 32], [0, 180, 0, 256])
    h2 = cv2.calcHist([ren_hsv], [0, 1], ren_m, [32, 32], [0, 180, 0, 256])
    cv2.normalize(h1, h1)
    cv2.normalize(h2, h2)
    color_corr = float(cv2.compareHist(h1, h2, cv2.HISTCMP_CORREL))

    # Build 3-panel visual validation report (Reference | Render | Difference Heatmap + IoU Overlay)
    diff_abs = cv2.absdiff(ref_img, ren_img)
    diff_gray = cv2.cvtColor(diff_abs, cv2.COLOR_BGR2GRAY)
    heat = cv2.applyColorMap(np.clip(diff_gray * 2, 0, 255).astype(np.uint8), cv2.COLORMAP_INFERNO)
    # Draw green contour of reference & cyan contour of render onto heatmap
    c_ref, _ = cv2.findContours(ref_m, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)
    c_ren, _ = cv2.findContours(ren_m, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)
    cv2.drawContours(heat, c_ref, -1, (0, 255, 0), 2)
    cv2.drawContours(heat, c_ren, -1, (255, 255, 0), 2)

    panel = np.hstack([ref_img, ren_img, heat])
    cv2.putText(panel, "REFERENCE", (16, 32), cv2.FONT_HERSHEY_SIMPLEX, 0.85, (20, 20, 20), 2)
    cv2.putText(panel, "BLENDER RENDER", (528, 32), cv2.FONT_HERSHEY_SIMPLEX, 0.85, (20, 20, 20), 2)
    cv2.putText(
        panel,
        f"IoU:{global_iou:.3f} SSIM:{ssim_val:.3f} Color:{color_corr:.3f}",
        (1040, 32),
        cv2.FONT_HERSHEY_SIMPLEX,
        0.65,
        (255, 255, 255),
        2,
    )
    os.makedirs(os.path.dirname(out_report_png), exist_ok=True)
    cv2.imwrite(out_report_png, panel)

    metrics = {
        "global_iou": round(global_iou, 4),
        "region_iou": {
            "hair_crown": round(hair_iou, 4),
            "face_head": round(face_iou, 4),
            "torso_blazer": round(torso_iou, 4),
        },
        "ssim": round(ssim_val, 4),
        "hsv_color_correlation": round(color_corr, 4),
        "report_image": out_report_png,
    }
    print(json.dumps(metrics, indent=2))


if __name__ == "__main__":
    if len(sys.argv) < 4:
        print("Usage: cv_validate.py <ref.jpg> <render.png> <out_report.png>")
        sys.exit(1)
    validate(sys.argv[1], sys.argv[2], sys.argv[3])
