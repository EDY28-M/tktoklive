"""
Step 2 of the mouth rig: build `Valentina_Mouth`, the oral cavity behind the lip slit.

Contents (one mesh, three materials):
  * a pocket (pillow-shaped bag) that hangs behind the slit and is pinched shut at the corners,
  * an upper and a lower row of teeth,
  * a tongue.
Vertex groups `jaw_w` (0 = static with the skull, 1 = moves with the jaw) are written for every
vertex so the shape-key generator knows what follows the jaw.
Run after mouth_cut.py:  exec(open("avatar-pipeline/mouth_cavity.py").read())
"""
import bpy, bmesh, math
import numpy as np
from mathutils import Matrix

X0 = -0.0022


def chains(face):
    ids = list(face["mouth_ring_vertex_ids"])
    M = np.array(face.matrix_world.to_3x3()); T = np.array(face.matrix_world.translation)
    P = np.array([np.array(face.data.vertices[i].co) @ M.T + T for i in ids])
    x = P[:, 0] - X0
    zc = np.polyval(np.polyfit(x, P[:, 2], 4), x)
    up = P[:, 2] >= zc
    def sorted_chain(mask):
        o = np.argsort(x[mask]); return x[mask][o], P[mask][o][:, 1], P[mask][o][:, 2]
    xu, yu, zu = sorted_chain(up); xl, yl, zl = sorted_chain(~up)
    return (xu, yu, zu), (xl, yl, zl), x.min(), x.max()


def make_materials():
    def mat(name, color, rough, spec=0.3):
        m = bpy.data.materials.get(name) or bpy.data.materials.new(name)
        m.use_nodes = True
        b = next(n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
        b.inputs["Base Color"].default_value = color; b.inputs["Roughness"].default_value = rough
        b.inputs["Specular IOR Level"].default_value = spec
        m.use_backface_culling = False
        return m
    return (mat("Mouth_Inside", (0.20, 0.035, 0.05, 1), 0.65, 0.2),
            mat("Teeth", (0.93, 0.90, 0.84, 1), 0.35, 0.4),
            mat("Tongue", (0.62, 0.20, 0.22, 1), 0.55, 0.3))


def build(face_name="Valentina_Face", name="Valentina_Mouth", depth=0.034, half_h=0.012, nx=36, nphi=20):
    face = bpy.data.objects[face_name]
    (xu, yu, zu), (xl, yl, zl), xmin, xmax = chains(face)
    Minv = np.linalg.inv(np.array(face.matrix_world.to_3x3())); T = np.array(face.matrix_world.translation)

    def U(x): return np.interp(x, xu, yu), np.interp(x, xu, zu)
    def L(x): return np.interp(x, xl, yl), np.interp(x, xl, zl)

    bm = bmesh.new()
    uv_layer = bm.loops.layers.uv.new("UVMap")
    jaw = bm.verts.layers.float.new("jaw_w")
    pocket = bm.verts.layers.float.new("pocket_w")
    state = {"pocket": 1.0}

    def add_vert(p, w):
        v = bm.verts.new(tuple(p)); v[jaw] = w; v[pocket] = state["pocket"]; return v

    # ---------- pocket ----------
    xs = np.linspace(xmin * 0.80, xmax * 0.80, nx)
    cols = []
    for x in xs:
        t = (x - xmin * 0.80) / ((xmax - xmin) * 0.80)
        pinch = math.sin(math.pi * t) ** 0.6            # 0 at both corners, ~1 in the middle
        yu_, zu_ = U(x); yl_, zl_ = L(x)
        ym, zm = (yu_ + yl_) / 2 + 0.0022, (zu_ + zl_) / 2   # sit just behind the lip edges
        a, b = depth * pinch / 2, half_h * pinch
        col = []
        for k in range(nphi):
            phi = 2 * math.pi * k / nphi
            p = np.array([X0 + x, ym + a * (1 - math.cos(phi)), zm + b * math.sin(phi)])
            # z-based jaw weight mirrors the face's jawOpen mask so the pocket follows the lower lip
            col.append(add_vert(p, 1.0 if math.sin(phi) < -1e-6 else 0.0))
        cols.append(col)
    for j in range(nx - 1):
        for k in range(nphi):
            k2 = (k + 1) % nphi
            f = bm.faces.new((cols[j][k], cols[j][k2], cols[j + 1][k2], cols[j + 1][k]))
            f.material_index = 0
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-5)
    bm.faces.ensure_lookup_table()
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)

    state["pocket"] = 0.0
    # ---------- teeth ----------
    def teeth_strip(is_upper, x0, x1, height, thick, y_off, n=14):
        xs_ = np.linspace(x0, x1, n)
        rows = []
        for x in xs_:
            yy, zz = U(x) if is_upper else L(x)
            sign = -1.0 if is_upper else 1.0                       # upper teeth hang down, lower ones rise
            z_edge = zz + sign * 0.0004
            tp = (1 - (abs(x - (x0 + x1) / 2) / ((x1 - x0) / 2)) ** 2) ** 0.5   # taper to the sides
            h = height * (0.65 + 0.35 * tp)
            yfront = yy + y_off
            rows.append([
                add_vert((X0 + x, yfront, z_edge), 0.0 if is_upper else 1.0),
                add_vert((X0 + x, yfront, z_edge + sign * h), 0.0 if is_upper else 1.0),
                add_vert((X0 + x, yfront + thick, z_edge + sign * h), 0.0 if is_upper else 1.0),
                add_vert((X0 + x, yfront + thick, z_edge), 0.0 if is_upper else 1.0)])
        for j in range(n - 1):
            for k in range(4):
                k2 = (k + 1) % 4
                f = bm.faces.new((rows[j][k], rows[j][k2], rows[j + 1][k2], rows[j + 1][k]))
                f.material_index = 1
        for end in (rows[0], rows[-1]):
            f = bm.faces.new(end); f.material_index = 1
    teeth_strip(True, -0.020, 0.020, 0.0046, 0.0018, 0.0095)
    teeth_strip(False, -0.017, 0.017, 0.0036, 0.0018, 0.0050)

    # ---------- tongue (ellipsoid resting on the floor of the mouth) ----------
    yl0, zl0 = L(0.0)
    cen = np.array([X0, yl0 + 0.025, zl0 - 0.0030])
    ntu, nrg = 16, 10
    rings = []
    for r_ in range(1, nrg):
        th = math.pi * r_ / nrg
        ring = []
        for k in range(ntu):
            ph = 2 * math.pi * k / ntu
            p = cen + np.array([0.0105 * math.sin(th) * math.cos(ph), 0.0170 * math.cos(th), 0.0036 * math.sin(th) * math.sin(ph)])
            ring.append(add_vert(p, 1.0))
        rings.append(ring)
    top = add_vert(cen + np.array([0, 0.0170, 0]), 1.0); bot = add_vert(cen - np.array([0, 0.0170, 0]), 1.0)
    for r_ in range(len(rings) - 1):
        for k in range(ntu):
            k2 = (k + 1) % ntu
            f = bm.faces.new((rings[r_][k], rings[r_][k2], rings[r_ + 1][k2], rings[r_ + 1][k])); f.material_index = 2
    for k in range(ntu):
        k2 = (k + 1) % ntu
        f = bm.faces.new((top, rings[0][k2], rings[0][k])); f.material_index = 2
        f = bm.faces.new((bot, rings[-1][k], rings[-1][k2])); f.material_index = 2
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)

    # ---------- world -> face-local, create object ----------
    for v in bm.verts:
        v.co = tuple((np.array(v.co) - T) @ Minv.T)
    me = bpy.data.meshes.get(name) or bpy.data.meshes.new(name)
    old = bpy.data.objects.get(name)
    if old: bpy.data.objects.remove(old, do_unlink=True)
    me.clear_geometry()
    bm.to_mesh(me)
    jaw_vals = [v[jaw] for v in bm.verts]
    pocket_vals = [v[pocket] for v in bm.verts]
    bm.free()
    for m in make_materials(): me.materials.append(m)
    for p in me.polygons: p.use_smooth = True
    obj = bpy.data.objects.new(name, me); obj.matrix_world = face.matrix_world.copy()
    bpy.context.scene.collection.objects.link(obj)
    vg = obj.vertex_groups.new(name="jaw_w")
    for i, w in enumerate(jaw_vals):
        if w > 0: vg.add([i], float(w), 'REPLACE')
    vp = obj.vertex_groups.new(name="pocket_w")
    for i, w in enumerate(pocket_vals):
        if w > 0: vp.add([i], float(w), 'REPLACE')
    # tongue vertices (for the tongueOut key) = jaw-following, non-pocket, y behind the lower teeth
    obj["tongue_hint"] = "non-pocket verts with jaw_w==1 and |x|<0.012 behind the lower teeth"
    print(name, "verts", len(me.vertices), "faces", len(me.polygons))
    return obj


if __name__ == "__main__" or True:
    build()
