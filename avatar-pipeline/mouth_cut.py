"""
Step 1 of the mouth rig: tidy the lip slit that was cut out of `Valentina_Face`.

The slit comes from deleting the lip "shelf" faces (see the Blender session notes).  This script
  * fills the two tiny holes left at the mouth corners,
  * replaces the ragged boundary loop with smooth upper/lower lip edges (polynomial fit in X),
  * pre-closes the lips so the neutral pose is a thin line instead of a 4 mm gap,
  * stores the ordered ring of boundary vertices on the object as custom property `mouth_ring`.
Run inside Blender:  exec(open("avatar-pipeline/mouth_cut.py").read())
World space: +X = character's left, -Y = front, +Z = up.
"""
import bpy, bmesh
import numpy as np

X0 = -0.0022
GAP = 0.0007            # remaining vertical opening at the centre of the closed mouth


def smooth(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def run(obj_name="Valentina_Face"):
    obj = bpy.data.objects[obj_name]; me = obj.data
    M = np.array(obj.matrix_world.to_3x3()); T = np.array(obj.matrix_world.translation)
    Minv = np.linalg.inv(M)
    bm = bmesh.new(); bm.from_mesh(me); bm.verts.ensure_lookup_table()

    def world(v): return np.array(v.co) @ M.T + T

    def mouth_boundary():
        out = []
        for e in bm.edges:
            if not e.is_boundary: continue
            p = world(e.verts[0])
            if abs(p[0] - X0) < 0.05 and 0.585 < p[2] < 0.630 and p[1] < -0.13: out.append(e)
        return out

    def components(edges):
        adj = {}
        for e in edges:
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
        comps.sort(key=len, reverse=True)
        return comps

    edges = mouth_boundary()
    comps = components(edges)
    main = set(comps[0])
    # 1) fill the tiny corner holes
    small_edges = [e for e in edges if e.verts[0].index not in main]
    if small_edges:
        bmesh.ops.holes_fill(bm, edges=small_edges, sides=12)
    bm.verts.ensure_lookup_table(); bm.faces.ensure_lookup_table()

    # 2) smooth upper / lower chains of the main loop
    ids = sorted(main)
    P = np.array([world(bm.verts[i]) for i in ids])
    x = P[:, 0] - X0
    # split at the mid curve (average of the two chains) -> robust even when the loop is ragged
    zc = np.polyval(np.polyfit(x, P[:, 2], 4), x)
    up = P[:, 2] >= zc
    new = P.copy()
    for mask in (up, ~up):
        xs = x[mask]
        for ax in (1, 2):
            c = np.polyfit(xs, P[mask, ax], 6)
            new[mask, ax] = np.polyval(c, xs)
    # 3) pre-close the lips: lower chain rises to GAP below the upper chain (zero gap at the corners)
    half = max(np.abs(x).max(), 1e-6)
    gap = GAP * (1.0 - (np.abs(x) / half) ** 2)
    zu = np.polyval(np.polyfit(x[up], new[up, 2], 6), x)
    lift = np.zeros(len(ids))
    lo_idx = np.nonzero(~up)[0]
    target = zu[lo_idx] - gap[lo_idx]
    lift[lo_idx] = target - new[lo_idx, 2]
    new[lo_idx, 2] = target
    for k, i in enumerate(ids):
        bm.verts[i].co = (new[k] - T) @ Minv.T

    # lift the lower lip skin below the chain smoothly (so it does not tear)
    chain_x = x[lo_idx]; chain_lift = lift[lo_idx]; chain_z = new[lo_idx, 2]
    order = np.argsort(chain_x); chain_x, chain_lift, chain_z = chain_x[order], chain_lift[order], chain_z[order]
    for v in bm.verts:
        if v.index in main: continue
        p = world(v)
        if p[1] > -0.12 or abs(p[0] - X0) > 0.045: continue
        lz = np.interp(p[0] - X0, chain_x, chain_lift)
        zz = np.interp(p[0] - X0, chain_x, chain_z)
        if p[2] < zz:
            w = smooth(zz - 0.010, zz, p[2])
            if w > 0:
                q = p.copy(); q[2] += lz * w; v.co = (q - T) @ Minv.T
    bm.to_mesh(me); me.update()

    # remember the ring (ordered by angle around its centre in the X/Z plane)
    ring = np.array([world(bm.verts[i]) for i in ids])
    bm.free()
    ctr = ring.mean(0)
    ang = np.arctan2(ring[:, 2] - ctr[2], (ring[:, 0] - ctr[0]) * 8.0)   # x stretched: the loop is a long thin lens
    order = np.argsort(ang)
    obj["mouth_ring_vertex_ids"] = [int(ids[k]) for k in order]
    print("mouth ring vertices:", len(ids), "upper:", int(up.sum()), "lower:", int((~up).sum()),
          "corner span x:", ring[:, 0].min().round(4), ring[:, 0].max().round(4))
    return ring[order]


def refresh_ring(obj_name="Valentina_Face"):
    """Recompute `mouth_ring_vertex_ids` after any topology change (largest boundary loop at the mouth)."""
    obj = bpy.data.objects[obj_name]; me = obj.data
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


def clean_slivers(obj_name="Valentina_Face", max_edge=0.0007):
    """Collapse the needle-thin triangles left around the mouth corners by the cut (keeps the ring)."""
    obj = bpy.data.objects[obj_name]; me = obj.data
    M = np.array(obj.matrix_world.to_3x3()); T = np.array(obj.matrix_world.translation)
    ring = set(obj["mouth_ring_vertex_ids"])
    bm = bmesh.new(); bm.from_mesh(me); bm.verts.ensure_lookup_table()
    edges = []
    for e in bm.edges:
        a, b = e.verts
        if a.index in ring or b.index in ring: continue
        p = np.array(a.co) @ M.T + T
        if abs(p[0] - X0) < 0.065 and 0.585 < p[2] < 0.635 and p[1] < -0.13 and e.calc_length() < max_edge:
            edges.append(e)
    before = len(bm.verts)
    bmesh.ops.dissolve_degenerate(bm, dist=max_edge, edges=edges)
    bm.to_mesh(me); bm.free(); me.update()
    for p in me.polygons: p.use_smooth = True
    refresh_ring(obj_name)
    print("sliver cleanup: candidate edges", len(edges), "| verts", before, "->", len(me.vertices))


if __name__ == "__main__" or True:
    RING = run()
