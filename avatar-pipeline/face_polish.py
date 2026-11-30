"""
Face clean-up for `Valentina_Face` (run BEFORE arkit_face_keys.py; it removes shape keys).

  1. delete orange hair shards that stayed welded to the skin (brows and lashes are kept),
  2. fill the small holes left behind (ears, temples, nose sides) with skin-coloured patches,
  3. recolour the brown glasses-pad sliver next to the nose instead of deleting geometry,
  4. refresh the lip-slit ring ids.
Conservative on purpose: an earlier attempt that deleted by normal direction removed the side of the nose.
Run inside Blender:  exec(open("avatar-pipeline/face_polish.py").read())
"""
import bpy, bmesh
import numpy as np

SKIN_UV = (0.789547, 0.22925)      # a plain cheek texel of the albedo atlas
X0 = -0.0022


def _arrays(obj):
    me = obj.data
    M = np.array(obj.matrix_world.to_3x3()); T = np.array(obj.matrix_world.translation)
    n = len(me.vertices)
    co = np.empty(n * 3, dtype=np.float32); me.vertices.foreach_get("co", co)
    P = co.reshape(-1, 3).astype(np.float64) @ M.T + T
    nl = len(me.loops)
    lv = np.empty(nl, dtype=np.int32); me.loops.foreach_get("vertex_index", lv)
    uv = np.empty(nl * 2, dtype=np.float32); me.uv_layers[0].uv.foreach_get("vector", uv); uv = uv.reshape(-1, 2)
    img = bpy.data.images["texture_pbr_20260108.jpeg"]; W, H = img.size
    px = np.empty(W * H * 4, dtype=np.float32); img.pixels.foreach_get(px); px = px.reshape(H, W, 4)[:, :, :3]
    cl = px[np.clip((uv[:, 1] % 1 * H).astype(int), 0, H - 1), np.clip((uv[:, 0] % 1 * W).astype(int), 0, W - 1)]
    acc = np.zeros((n, 3)); cnt = np.zeros(n); np.add.at(acc, lv, cl); np.add.at(cnt, lv, 1)
    vc = acc / np.maximum(cnt, 1)[:, None]
    vc = np.where(vc <= 0.0031308, vc * 12.92, 1.055 * np.power(np.maximum(vc, 1e-6), 1 / 2.4) - 0.055) * 255
    return P, vc, M, T, lv, uv


def _boundary_loops(bm):
    adj = {}
    for e in bm.edges:
        if e.is_boundary:
            a, b = e.verts[0].index, e.verts[1].index
            adj.setdefault(a, []).append(b); adj.setdefault(b, []).append(a)
    seen, comps = set(), []
    for s in adj:
        if s in seen: continue
        st, c = [s], []
        while st:
            x = st.pop()
            if x in seen: continue
            seen.add(x); c.append(x); st += [y for y in adj[x] if y not in seen]
        comps.append(c)
    return comps


def run(obj_name="Valentina_Face"):
    obj = bpy.data.objects[obj_name]; me = obj.data
    if me.shape_keys: obj.shape_key_clear()
    P, vc, M, T, lv, uv = _arrays(obj)
    R, G, B = vc.T
    dx = np.abs(P[:, 0] - X0)
    orange = (R - G > 55) & (R > 140) & (B < 125)
    brow_box = (dx > 0.010) & (dx < 0.066) & (P[:, 2] > 0.698) & (P[:, 2] < 0.724) & (P[:, 1] < -0.125)
    lashes = (np.hypot(dx - 0.038, P[:, 2] - 0.6776) < 0.030) & (P[:, 1] < -0.12)
    shards = orange & ~brow_box & ~lashes & (P[:, 2] > 0.60)
    shards |= orange & (P[:, 2] > 0.724) & (dx > 0.040)          # tuft above the outer end of the brows
    ring = set(obj["mouth_ring_vertex_ids"])

    bm = bmesh.new(); bm.from_mesh(me); bm.verts.ensure_lookup_table()
    bmesh.ops.delete(bm, geom=[bm.verts[i] for i in np.nonzero(shards)[0] if i not in ring], context='VERTS')
    loose = [v for v in bm.verts if not v.link_faces]
    if loose: bmesh.ops.delete(bm, geom=loose, context='VERTS')
    bm.verts.ensure_lookup_table()
    # drop floating shards
    seen, comps = set(), []
    for v in bm.verts:
        if v.index in seen: continue
        st, c = [v], [v]; seen.add(v.index)
        while st:
            x = st.pop()
            for e in x.link_edges:
                w = e.other_vert(x)
                if w.index not in seen: seen.add(w.index); st.append(w); c.append(w)
        comps.append(c)
    comps.sort(key=len, reverse=True)
    floating = [v for c in comps[1:] for v in c]
    if floating: bmesh.ops.delete(bm, geom=floating, context='VERTS')
    bm.to_mesh(me); bm.free(); me.update()
    refresh = _refresh_ring(obj)

    # fill the small holes (skip the lip slit ring and the big skull / neck rims)
    P, vc, M, T, lv, uv = _arrays(obj)
    ring = set(obj["mouth_ring_vertex_ids"])
    bm = bmesh.new(); bm.from_mesh(me); bm.verts.ensure_lookup_table()
    filled = 0
    for c in _boundary_loops(bm):
        if set(c) & ring or not (5 <= len(c) <= 150): continue
        p = P[c].mean(0)
        if P[c][:, 2].min() < 0.585 or p[1] > 0.10: continue          # never cap the neck rim
        cs = set(c)
        edges = [e for e in bm.edges if e.is_boundary and e.verts[0].index in cs and e.verts[1].index in cs]
        try:
            bmesh.ops.triangle_fill(bm, edges=edges, use_beauty=True); filled += 1
        except Exception:
            pass
    bm.to_mesh(me); bm.free(); me.update()
    for p_ in me.polygons: p_.use_smooth = True

    # junk-UV faces (fills / glasses-pad remnants) beside the nose -> plain skin texel
    P, vc, M, T, lv, uv = _arrays(obj)
    npoly = len(me.polygons); ls = np.empty(npoly, dtype=np.int32); me.polygons.foreach_get("loop_start", ls)
    lt = np.empty(npoly, dtype=np.int32); me.polygons.foreach_get("loop_total", lt)
    tri = lt == 3
    i0, i1, i2 = ls[tri], ls[tri] + 1, ls[tri] + 2
    A3 = 0.5 * np.linalg.norm(np.cross(P[lv[i1]] - P[lv[i0]], P[lv[i2]] - P[lv[i0]]), axis=1)
    u0, u1, u2 = uv[i0], uv[i1], uv[i2]
    A2 = 0.5 * np.abs((u1[:, 0] - u0[:, 0]) * (u2[:, 1] - u0[:, 1]) - (u2[:, 0] - u0[:, 0]) * (u1[:, 1] - u0[:, 1]))
    ratio = (A2 + 1e-12) / (A3 + 1e-12); med = np.median(ratio[A3 > 1e-9])
    cen = (P[lv[i0]] + P[lv[i1]] + P[lv[i2]]) / 3
    box = (cen[:, 0] < X0 - 0.003) & (cen[:, 0] > X0 - 0.040) & (cen[:, 2] > 0.632) & (cen[:, 2] < 0.676) & (cen[:, 1] < -0.14)
    span = np.maximum(np.abs(u0 - u1).max(1), np.maximum(np.abs(u1 - u2).max(1), np.abs(u2 - u0).max(1)))
    bad = box & ((ratio > 8 * med) | (ratio < med / 8) | (span > 0.02))
    for k in np.nonzero(bad)[0]:
        uv[i0[k]] = uv[i1[k]] = uv[i2[k]] = SKIN_UV
    brown = bad
    uv[np.abs(uv).sum(1) < 1e-6] = SKIN_UV
    me.uv_layers[0].uv.foreach_set("vector", uv.ravel()); me.update()
    _refresh_ring(obj)
    print("face polish: shards removed", int(shards.sum()), "| holes filled", filled, "| recoloured sliver faces", int(brown.sum()),
          "| verts now", len(me.vertices), "| ring", len(obj["mouth_ring_vertex_ids"]))


def _refresh_ring(obj):
    src = open(bpy.path.abspath("//") + "mouth_cut.py").read() if False else None
    # inline copy of mouth_cut.refresh_ring (keeps this file standalone)
    me = obj.data
    M = np.array(obj.matrix_world.to_3x3()); T = np.array(obj.matrix_world.translation)
    bm = bmesh.new(); bm.from_mesh(me); bm.verts.ensure_lookup_table()
    adj = {}
    for e in bm.edges:
        if not e.is_boundary: continue
        p = np.array(e.verts[0].co) @ M.T + T
        if abs(p[0] - X0) < 0.05 and 0.585 < p[2] < 0.630 and p[1] < -0.13:
            a, b = e.verts[0].index, e.verts[1].index
            adj.setdefault(a, []).append(b); adj.setdefault(b, []).append(a)
    seen, comps = set(), []
    for s in adj:
        if s in seen: continue
        st, c = [s], []
        while st:
            x = st.pop()
            if x in seen: continue
            seen.add(x); c.append(x); st += [y for y in adj[x] if y not in seen]
        comps.append(c)
    main = max(comps, key=len)
    ring = np.array([np.array(bm.verts[i].co) @ M.T + T for i in main])
    bm.free()
    ang = np.arctan2(ring[:, 2] - ring[:, 2].mean(), (ring[:, 0] - ring[:, 0].mean()) * 8.0)
    obj["mouth_ring_vertex_ids"] = [int(main[k]) for k in np.argsort(ang)]
    return len(main)


def neck_skirt(obj_name="Valentina_Face", drop=0.024, grow=0.0003):  # grow<0 tucks the skirt inside the body
    """Seal the neck seam: remove any cap inside the neck tube, then extrude the rim loop downwards as a skin-coloured
    'skirt' that overlaps the body neck (the face and body were decimated separately, their rims do not match)."""
    obj = bpy.data.objects[obj_name]; me = obj.data
    P, vc, M, T, lv, uv = _arrays(obj)
    Minv = np.linalg.inv(M)
    npoly = len(me.polygons)
    ls = np.empty(npoly, dtype=np.int32); me.polygons.foreach_get("loop_start", ls)
    lt = np.empty(npoly, dtype=np.int32); me.polygons.foreach_get("loop_total", lt)
    cen = np.add.reduceat(P[lv], ls, axis=0) / lt[:, None]
    zmax = np.maximum.reduceat(P[lv, 2], ls)
    low = P[:, 2] < 0.56
    c = P[low].mean(0); R = np.median(np.hypot(P[low, 0] - c[0], P[low, 1] - c[1]))
    cap = (zmax < 0.575) & (np.hypot(cen[:, 0] - c[0], cen[:, 1] - c[1]) < 0.8 * R)
    bm = bmesh.new(); bm.from_mesh(me); bm.faces.ensure_lookup_table()
    if cap.any(): bmesh.ops.delete(bm, geom=[bm.faces[i] for i in np.nonzero(cap)[0]], context='FACES_ONLY')
    loose = [v for v in bm.verts if not v.link_faces]
    if loose: bmesh.ops.delete(bm, geom=loose, context='VERTS')
    rim = []
    for e in bm.edges:
        if e.is_boundary:
            a = np.array(e.verts[0].co) @ M.T + T; b = np.array(e.verts[1].co) @ M.T + T
            if a[2] < 0.575 and b[2] < 0.575 and abs(a[0] - X0) < 0.07 and abs(a[1] - c[1]) < 0.07: rim.append(e)
    res = bmesh.ops.extrude_edge_only(bm, edges=rim)
    nv = [g for g in res["geom"] if isinstance(g, bmesh.types.BMVert)]
    nf = [g for g in res["geom"] if isinstance(g, bmesh.types.BMFace)]
    axis = c[:2]
    for v in nv:
        p = np.array(v.co) @ M.T + T
        p[2] -= drop
        d = p[:2] - axis; n = np.linalg.norm(d)
        if n > 1e-6: p[:2] = axis + d * (1 + grow / n)
        v.co = tuple((p - T) @ Minv.T)
    for fc in nf:
        fc.smooth = True          # keep the UVs the extrusion copied from the rim: the neck's own baked skin shading continues
    bm.to_mesh(me); bm.free(); me.update()
    _refresh_ring(obj)
    print("neck skirt: cap faces removed", int(cap.sum()), "| rim edges", len(rim), "| skirt faces", len(nf))


SKIRT_UV = (0.02766448, 0.81508434)     # one plain neck-skin texel of the atlas (median colour of the body neck)


def neck_finish(obj_name="Valentina_Face"):
    """Make the neck skirt invisible-by-design.  Lessons from the failed attempts (all left vertical stripes):
      * copying atlas UVs from the rim / original mesh smears the atlas across the skirt (the AI atlas is fragmented),
      * identical UVs on every corner make the tangent frame degenerate (normal map becomes noise),
      * ragged rim + smooth normals gives striped lighting, and a skirt flush with the body z-fights with it.
    So: one skin texel with a tiny non-degenerate UV ramp, radial (horizontal) normals blended into the skin normals,
    and the skirt tucked 4 mm inside the body so the body always wins."""
    obj = bpy.data.objects[obj_name]; me = obj.data
    P, vc, M, T, lv, uv = _arrays(obj); Minv = np.linalg.inv(M)
    n = len(me.vertices)
    ax = np.array([-0.002, -0.05])
    sk = (P[:, 2] < 0.5446) & (np.hypot(P[:, 0] - ax[0], P[:, 1] - ax[1]) < 0.045)
    # 1) UV
    npoly = len(me.polygons)
    ls = np.empty(npoly, dtype=np.int32); me.polygons.foreach_get("loop_start", ls)
    lt = np.empty(npoly, dtype=np.int32); me.polygons.foreach_get("loop_total", lt)
    cen = np.add.reduceat(P[lv], ls, axis=0) / lt[:, None]
    zmin = np.minimum.reduceat(P[lv, 2], ls)
    faces = np.nonzero((zmin < 0.5446) & (np.hypot(cen[:, 0] - ax[0], cen[:, 1] - ax[1]) < 0.045))[0]
    for fi in faces:
        for j in range(ls[fi], ls[fi] + lt[fi]):
            p = P[lv[j]]; s_ = 0.0343 * np.arctan2(p[0] - ax[0], -(p[1] - ax[1]))
            uv[j] = np.array(SKIRT_UV) + 0.004 * np.array([s_, p[2] - 0.5486])
    me.uv_layers[0].uv.foreach_set("vector", uv.ravel())
    # 2) normals
    nr = np.empty(n * 3, dtype=np.float32); me.vertices.foreach_get("normal", nr)
    N = nr.reshape(-1, 3).astype(np.float64) @ M.T
    rim = (~sk) & (P[:, 2] < 0.5600) & (np.hypot(P[:, 0] - ax[0], P[:, 1] - ax[1]) < 0.045)
    rad = np.zeros((n, 3)); d = P[:, :2] - ax; rad[:, :2] = d / np.maximum(np.linalg.norm(d, axis=1), 1e-9)[:, None]
    N2 = N.copy(); N2[sk] = rad[sk]
    w = np.clip((0.560 - P[:, 2]) / 0.0115, 0, 1)
    N2[rim] = rad[rim] * w[rim, None] + N[rim] * (1 - w[rim, None])
    N2 /= np.linalg.norm(N2, axis=1)[:, None] + 1e-12
    Nl = N2 @ Minv.T; Nl /= np.linalg.norm(Nl, axis=1)[:, None]
    me.normals_split_custom_set_from_vertices([tuple(v) for v in Nl])
    me.update()
    print("neck finish: skirt faces", len(faces), "| normals blended on", int(rim.sum()), "verts")


if __name__ == "__main__" or True:
    run()
    neck_skirt(grow=-0.0037)      # tuck the skirt under the body
    neck_finish()
