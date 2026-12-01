"""Keep a selection of an FBX mesh's triangles, decimate it to a triangle budget and export it with its textures.

Used by swap_torso.py: the selection is a boolean `.npy` over the mesh's loop triangles (all-triangle AI meshes, so
loop triangle i is polygon i). Collapse decimation keeps the UVs; vertices are exported in glTF axes (x, z, -y).

  Blender -b --factory-startup --python avatar-pipeline/decimate_selection.py -- model.fbx keep.npy 90000 out_prefix
"""
import sys

import bmesh
import bpy
import numpy as np

src, keep_path, budget, out = sys.argv[sys.argv.index("--") + 1:][:4]
budget = int(budget)
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.fbx(filepath=src)
obj = next(o for o in bpy.data.objects if o.type == 'MESH')
obj.data.transform(obj.matrix_world)
obj.matrix_world.identity()
me = obj.data
keep = np.load(keep_path)
assert len(me.polygons) == len(keep), f"{len(me.polygons)} polygons vs {len(keep)} selection entries"
assert all(len(p.vertices) == 3 for p in me.polygons[:1000]), "triangle mesh expected"

bm = bmesh.new()
bm.from_mesh(me)
bm.faces.ensure_lookup_table()
bmesh.ops.delete(bm, geom=[f for f, k in zip(bm.faces, keep) if not k], context='FACES')
bm.to_mesh(me)
bm.free()
kept = len(me.polygons)

bpy.context.view_layer.objects.active = obj
mod = obj.modifiers.new("decimate", 'DECIMATE')
mod.decimate_type = 'COLLAPSE'
mod.ratio = min(1.0, budget / max(kept, 1))
mod.use_collapse_triangulate = True
bpy.ops.object.modifier_apply(modifier=mod.name)

me = obj.data
me.calc_loop_triangles()
co = np.empty(len(me.vertices) * 3, np.float32)
me.vertices.foreach_get("co", co)
co = co.reshape(-1, 3)
tris = np.empty(len(me.loop_triangles) * 3, np.int32)
me.loop_triangles.foreach_get("vertices", tris)
loops = np.empty(len(me.loop_triangles) * 3, np.int32)
me.loop_triangles.foreach_get("loops", loops)
uv = np.empty(len(me.loops) * 2, np.float32)
me.uv_layers.active.data.foreach_get("uv", uv)
uv = uv.reshape(-1, 2)
np.savez(out, verts=np.stack([co[:, 0], co[:, 2], -co[:, 1]], 1), tris=tris.reshape(-1, 3),
         tri_uv=uv[loops].reshape(-1, 3, 2))

for img in bpy.data.images:
    name = img.name.lower()
    kind = next((k for k in ("metallic", "normal", "roughness") if k in name), "albedo")
    img.filepath_raw = f"{out}_{kind}.png"
    img.file_format = 'PNG'
    img.save()
print(f"kept {kept} triangles, decimated to {len(tris) // 3}; wrote {out}.npz and textures")
