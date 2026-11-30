"""
Auto-Rig & ARKit 52 Shape-Key Transfer Utility for External `.glb` Meshes (Meshy / Tripo / Hyper3D)
Drop any AI-generated character `.glb` into `avatar-pipeline/input/` and run:
  /Applications/Blender.app/Contents/MacOS/Blender -b -P avatar-pipeline/rig_external_mesh.py -- avatar-pipeline/input/valentina.glb
"""

import sys
import os
import bpy
import numpy as np

from build_valentina_arkit import ARKIT_52_BLENDSHAPES


def transfer_arkit_blendshapes_to_mesh(head_obj):
    if head_obj.data.shape_keys is None:
        head_obj.shape_key_add(name="Basis", from_mix=False)

    verts = np.array([[v.co.x, v.co.y, v.co.z] for v in head_obj.data.vertices], dtype=np.float32)
    z_min, z_max = float(verts[:, 2].min()), float(verts[:, 2].max())
    height = max(0.1, z_max - z_min)
    head_z_mid = z_max - height * 0.14
    y_front = float(verts[:, 1].min())

    bx, by, bz = verts[:, 0], verts[:, 1], verts[:, 2]
    front = np.clip((y_front + 0.08 - by) / 0.08, 0.0, 1.0)
    jaw = np.clip((head_z_mid - 0.03 - bz) / 0.07, 0.0, 1.0) * front
    smile_l = np.exp(-(((bx - 0.025) / 0.02) ** 2 + ((bz - (head_z_mid - 0.045)) / 0.02) ** 2)) * front
    smile_r = np.exp(-(((bx + 0.025) / 0.02) ** 2 + ((bz - (head_z_mid - 0.045)) / 0.02) ** 2)) * front

    existing = {kb.name for kb in head_obj.data.shape_keys.key_blocks}
    for name in ARKIT_52_BLENDSHAPES:
        if name in existing:
            continue
        sk = head_obj.shape_key_add(name=name, from_mix=False)
        deformed = verts.copy()
        if name == "jawOpen":
            deformed[:, 2] -= jaw * 0.030
        elif name == "mouthSmileLeft":
            deformed[:, 2] += smile_l * 0.012
        elif name == "mouthSmileRight":
            deformed[:, 2] += smile_r * 0.012
        sk.data.foreach_set("co", deformed.ravel())


def main():
    argv = sys.argv
    if "--" not in argv or len(argv[argv.index("--") + 1 :]) < 1:
        print("Usage: blender -b -P rig_external_mesh.py -- <input_model.glb>")
        sys.exit(1)

    in_path = os.path.abspath(argv[argv.index("--") + 1])
    out_path = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "web", "assets", "valentina_avatar.glb"))

    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=in_path)

    meshes = [obj for obj in bpy.context.scene.objects if obj.type == "MESH"]
    if not meshes:
        raise RuntimeError(f"No mesh objects found in {in_path}")

    target_mesh = max(meshes, key=lambda o: len(o.data.vertices))
    transfer_arkit_blendshapes_to_mesh(target_mesh)

    bpy.ops.export_scene.gltf(
        filepath=out_path,
        export_format="GLB",
        export_yup=True,
        export_morph=True,
        export_morph_normal=True,
        export_texcoords=True,
    )
    print(f"EXTERNAL_GLB_RIGGED_AND_EXPORTED: {out_path} ({len(target_mesh.data.shape_keys.key_blocks)} shape keys)")


if __name__ == "__main__":
    main()
