"""Export an AI-generated character FBX (one welded mesh + PBR textures) to NumPy for the GLB post-process scripts.

Writes `<out>.npz` (vertices in glTF axes x, z, -y; triangles; per-corner UVs) and `<out>_albedo.png` (base colour).

Run headless:
  /Applications/Blender.app/Contents/MacOS/Blender -b --factory-startup \
      --python avatar-pipeline/export_mesh_npz.py -- model.fbx out_prefix
"""
import os
import sys

import bpy
import numpy as np

src, out = sys.argv[sys.argv.index("--") + 1:][:2]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.fbx(filepath=src)
obj = next(o for o in bpy.data.objects if o.type == 'MESH')
obj.data.transform(obj.matrix_world)
obj.matrix_world.identity()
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
albedo = next(i for i in bpy.data.images if not any(k in i.name.lower() for k in ("metallic", "normal", "roughness")))
albedo.filepath_raw = out + "_albedo.png"
albedo.file_format = 'PNG'
albedo.save()
np.savez(out, verts=np.stack([co[:, 0], co[:, 2], -co[:, 1]], 1), tris=tris.reshape(-1, 3),
         tri_uv=uv[loops].reshape(-1, 3, 2))
print(f"exported {len(co)} vertices, {len(tris) // 3} triangles, albedo {albedo.size[0]}x{albedo.size[1]} -> {out}.npz")
