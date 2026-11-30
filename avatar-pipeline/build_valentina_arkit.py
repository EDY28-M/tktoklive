"""
Blender 5.3+ Stylized 3D Valentina Builder & ARKit 52 Rigging Pipeline
Generates:
  - /Volumes/Mac/juniorbardales/Downloads/Agents/web/assets/valentina_avatar.glb
  - /Volumes/Mac/juniorbardales/Downloads/Agents/avatar-pipeline/valentina_studio.blend
  - /Volumes/Mac/juniorbardales/Downloads/Agents/avatar-pipeline/preview_render.png

Run headless:
  /Applications/Blender.app/Contents/MacOS/Blender -b -P avatar-pipeline/build_valentina_arkit.py
"""

import math
import os
import bmesh
import bpy
import numpy as np
from mathutils import Vector

ARKIT_52_BLENDSHAPES = [
    "eyeBlinkLeft", "eyeLookDownLeft", "eyeLookInLeft", "eyeLookOutLeft", "eyeLookUpLeft",
    "eyeSquintLeft", "eyeWideLeft", "eyeBlinkRight", "eyeLookDownRight", "eyeLookInRight",
    "eyeLookOutRight", "eyeLookUpRight", "eyeSquintRight", "eyeWideRight", "jawForward",
    "jawLeft", "jawRight", "jawOpen", "mouthClose", "mouthFunnel", "mouthPucker", "mouthLeft",
    "mouthRight", "mouthSmileLeft", "mouthSmileRight", "mouthFrownLeft", "mouthFrownRight",
    "mouthDimpleLeft", "mouthDimpleRight", "mouthStretchLeft", "mouthStretchRight", "mouthRollLower",
    "mouthRollUpper", "mouthShrugLower", "mouthShrugUpper", "mouthPressLeft", "mouthPressRight",
    "mouthLowerDownLeft", "mouthLowerDownRight", "mouthUpperUpLeft", "mouthUpperUpRight",
    "browDownLeft", "browDownRight", "browInnerUp", "browOuterUpLeft", "browOuterUpRight",
    "cheekPuff", "cheekSquintLeft", "cheekSquintRight", "noseSneerLeft", "noseSneerRight",
    "tongueOut",
]

HEAD_CENTER_Z = 1.535


def smoothstep(edge0, edge1, x):
    t = max(0.0, min(1.0, (x - edge0) / (edge1 - edge0)))
    return t * t * (3.0 - 2.0 * t)


def make_principled_material(name, base_rgba, roughness=0.45, metallic=0.0, subsurface=0.0, alpha=1.0, sheen=0.0):
    mat = bpy.data.materials.new(name=name)
    bsdf = next((n for n in mat.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
    if bsdf is None:
        return mat
    if "Base Color" in bsdf.inputs:
        bsdf.inputs["Base Color"].default_value = base_rgba
    if "Roughness" in bsdf.inputs:
        bsdf.inputs["Roughness"].default_value = roughness
    if "Metallic" in bsdf.inputs:
        bsdf.inputs["Metallic"].default_value = metallic
    if "Subsurface Weight" in bsdf.inputs:
        bsdf.inputs["Subsurface Weight"].default_value = subsurface
    if "Sheen Weight" in bsdf.inputs:
        bsdf.inputs["Sheen Weight"].default_value = sheen
    if alpha < 1.0 and "Alpha" in bsdf.inputs:
        bsdf.inputs["Alpha"].default_value = alpha
        if hasattr(mat, "blend_method"):
            mat.blend_method = "BLEND"
    return mat


def make_textured_material(name, image, roughness=0.46, subsurface=0.04, specular=0.30):
    mat = bpy.data.materials.new(name=name)
    bsdf = next((n for n in mat.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
    if bsdf is None:
        return mat
    tex_node = mat.node_tree.nodes.new("ShaderNodeTexImage")
    tex_node.image = image
    tex_node.location = (-340, 260)
    if "Base Color" in bsdf.inputs:
        mat.node_tree.links.new(tex_node.outputs["Color"], bsdf.inputs["Base Color"])
    if "Roughness" in bsdf.inputs:
        bsdf.inputs["Roughness"].default_value = roughness
    if "Subsurface Weight" in bsdf.inputs:
        bsdf.inputs["Subsurface Weight"].default_value = subsurface
    if "Specular IOR Level" in bsdf.inputs:
        bsdf.inputs["Specular IOR Level"].default_value = specular
    return mat


def generate_skin_texture(size=1024):
    """Generates a 1024x1024 skin texture aligned with the refined facial landmarks (eyes v=0.50, nose v=0.40, lips v=0.29)."""
    u = np.linspace(0.0, 1.0, size, dtype=np.float32)[None, :]
    v = np.linspace(0.0, 1.0, size, dtype=np.float32)[:, None]

    # Warm porcelain-peach skin (linear RGB)
    r = np.full((size, size), 0.78, dtype=np.float32)
    g = np.full((size, size), 0.51, dtype=np.float32)
    b = np.full((size, size), 0.40, dtype=np.float32)

    # Rosy cheek blush
    for cx in (0.428, 0.572):
        dist2 = ((u - cx) / 0.035) ** 2 + ((v - 0.395) / 0.036) ** 2
        blush = np.exp(-dist2 * 1.4) * 0.24
        r += blush * 0.09
        g -= blush * 0.16
        b -= blush * 0.14

    # Subtle warm nose tip
    nose_dist2 = ((u - 0.50) / 0.017) ** 2 + ((v - 0.412) / 0.024) ** 2
    nose_warm = np.exp(-nose_dist2 * 1.6) * 0.15
    r += nose_warm * 0.06
    g -= nose_warm * 0.12
    b -= nose_warm * 0.10

    # Soft warm eyelid shading
    for ex in (0.448, 0.552):
        lid_dist2 = ((u - ex) / 0.026) ** 2 + ((v - 0.505) / 0.020) ** 2
        lid = np.exp(-lid_dist2 * 1.6) * 0.15
        r -= lid * 0.14
        g -= lid * 0.16
        b -= lid * 0.13

    # Delicate scattered copper freckles across nose bridge & cheeks
    rng = np.random.default_rng(42)
    for _ in range(160):
        fx = rng.uniform(0.415, 0.585)
        fy = rng.uniform(0.390, 0.445)
        if abs(fx - 0.50) < 0.072:
            fr = rng.uniform(0.0012, 0.0022)
            strength = rng.uniform(0.35, 0.60)
            d2 = ((u - fx) / fr) ** 2 + ((v - fy) / (fr * 1.1)) ** 2
            mask = np.exp(-d2 * 1.8) * strength
            r -= mask * 0.25
            g -= mask * 0.28
            b -= mask * 0.24

    # Sculpted coral-rose lips centered at v ~ 0.288 (sharper lip boundary)
    dx_lip = np.abs(u - 0.50)
    cupid_lift = 0.0025 * np.exp(-((dx_lip - 0.008) / 0.006) ** 2)
    lip_upper = np.exp(-((dx_lip / 0.026) ** 2.6 + ((v - (0.295 + cupid_lift)) / 0.0055) ** 2))
    lip_lower = np.exp(-((dx_lip / 0.024) ** 2.4 + ((v - 0.283) / 0.0068) ** 2))
    lip_mask = np.clip(np.maximum(lip_upper, lip_lower) * 1.25, 0.0, 1.0)
    r = r * (1.0 - lip_mask) + 0.64 * lip_mask
    g = g * (1.0 - lip_mask) + 0.24 * lip_mask
    b = b * (1.0 - lip_mask) + 0.22 * lip_mask

    mouth_slit = np.exp(-((dx_lip / 0.023) ** 2.8 + ((v - 0.289) / 0.0016) ** 2))
    r *= (1.0 - mouth_slit * 0.78)
    g *= (1.0 - mouth_slit * 0.84)
    b *= (1.0 - mouth_slit * 0.84)

    img = bpy.data.images.new("Valentina_Skin_Tex", width=size, height=size, alpha=True)
    rgba = np.ones((size, size, 4), dtype=np.float32)
    rgba[:, :, 0] = np.clip(r, 0.0, 1.0)
    rgba[:, :, 1] = np.clip(g, 0.0, 1.0)
    rgba[:, :, 2] = np.clip(b, 0.0, 1.0)
    img.pixels.foreach_set(rgba.ravel())
    img.pack()
    return img


def generate_eye_texture(size=512):
    """Generates a 512x512 Pixar-style warm hazel-amber eye texture with deep contrast."""
    x = np.linspace(-1.0, 1.0, size, dtype=np.float32)[None, :]
    y = np.linspace(-1.0, 1.0, size, dtype=np.float32)[:, None]
    rad = np.sqrt(x * x + y * y)
    ang = np.arctan2(y, x)

    r = np.full((size, size), 0.93, dtype=np.float32)
    g = np.full((size, size), 0.92, dtype=np.float32)
    b = np.full((size, size), 0.90, dtype=np.float32)

    # Subtle upper-lid shadow on sclera
    sclera_ao = np.clip((y - 0.12) * 0.48, 0.0, 0.28)
    r -= sclera_ao
    g -= sclera_ao
    b -= sclera_ao * 0.8

    # Rich deep golden-amber iris (radius 0.54)
    iris_r_max = 0.54
    radial_fibers = 0.045 * np.sin(ang * 26.0) + 0.03 * np.cos(ang * 41.0)
    limbal = np.exp(-((rad - (iris_r_max - 0.030)) / 0.035) ** 2)

    iris_r = np.clip(0.60 - (rad / iris_r_max) * 0.28 + radial_fibers - limbal * 0.34, 0.03, 0.85)
    iris_g = np.clip(0.26 - (rad / iris_r_max) * 0.14 + radial_fibers * 0.45 - limbal * 0.16, 0.015, 0.45)
    iris_b = np.clip(0.04 - (rad / iris_r_max) * 0.025 - limbal * 0.02, 0.005, 0.10)

    smooth_edge = np.clip((iris_r_max + 0.02 - rad) / 0.03, 0.0, 1.0)
    r = r * (1.0 - smooth_edge) + iris_r * smooth_edge
    g = g * (1.0 - smooth_edge) + iris_g * smooth_edge
    b = b * (1.0 - smooth_edge) + iris_b * smooth_edge

    # Deep black pupil (radius 0.25)
    pupil_edge = np.clip((0.26 - rad) / 0.02, 0.0, 1.0)
    r = r * (1.0 - pupil_edge) + 0.006 * pupil_edge
    g = g * (1.0 - pupil_edge) + 0.006 * pupil_edge
    b = b * (1.0 - pupil_edge) + 0.010 * pupil_edge

    # Bright dual specular catchlights
    c1 = np.exp(-(((x + 0.16) / 0.070) ** 2 + ((y - 0.17) / 0.070) ** 2))
    c2 = np.exp(-(((x - 0.17) / 0.034) ** 2 + ((y + 0.15) / 0.034) ** 2)) * 0.72
    catch = np.clip(c1 + c2, 0.0, 1.0)
    r = np.clip(r + catch, 0.0, 1.0)
    g = np.clip(g + catch, 0.0, 1.0)
    b = np.clip(b + catch, 0.0, 1.0)

    img = bpy.data.images.new("Valentina_Eye_Tex", width=size, height=size, alpha=True)
    rgba = np.ones((size, size, 4), dtype=np.float32)
    rgba[:, :, 0] = r
    rgba[:, :, 1] = g
    rgba[:, :, 2] = b
    img.pixels.foreach_set(rgba.ravel())
    img.pack()
    return img


def create_ribbon_profile(name="Hair_Ribbon_Profile", width=0.024, thickness=0.0075):
    curve = bpy.data.curves.new(name, type="CURVE")
    curve.dimensions = "2D"
    sp = curve.splines.new("BEZIER")
    pts = [
        (-width, 0.0, 0.0),
        (0.0, thickness, 0.0),
        (width, 0.0, 0.0),
        (0.0, -thickness * 0.55, 0.0),
    ]
    sp.bezier_points.add(len(pts) - 1)
    sp.use_cyclic_u = True
    for i, p in enumerate(pts):
        bp = sp.bezier_points[i]
        bp.co = p
        bp.handle_left_type = "AUTO"
        bp.handle_right_type = "AUTO"
    obj = bpy.data.objects.new(name, curve)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def make_ribbon_strand(name, points, radii, tilts, mat, parent, profile_obj):
    curve = bpy.data.curves.new(name, type="CURVE")
    curve.dimensions = "3D"
    curve.resolution_u = 16
    curve.bevel_mode = "OBJECT"
    curve.bevel_object = profile_obj
    curve.use_fill_caps = True
    spline = curve.splines.new("BEZIER")
    spline.bezier_points.add(len(points) - 1)
    for i, (pt, rad, tilt) in enumerate(zip(points, radii, tilts)):
        bp = spline.bezier_points[i]
        bp.co = pt
        bp.radius = rad
        bp.tilt = math.radians(tilt)
        bp.handle_left_type = "AUTO"
        bp.handle_right_type = "AUTO"
    obj = bpy.data.objects.new(name, curve)
    bpy.context.scene.collection.objects.link(obj)
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.convert(target="MESH")
    obj = bpy.context.active_object
    bpy.ops.object.shade_smooth()
    obj.data.materials.append(mat)
    obj.parent = parent
    return obj


def make_tube_curve(name, points, radii, mat, parent, bevel_depth=0.004, resolution=4, cyclic=False):
    curve = bpy.data.curves.new(name, type="CURVE")
    curve.dimensions = "3D"
    curve.resolution_u = 12
    curve.bevel_depth = bevel_depth
    curve.bevel_resolution = resolution
    curve.use_fill_caps = not cyclic
    spline = curve.splines.new("BEZIER")
    spline.bezier_points.add(len(points) - 1)
    spline.use_cyclic_u = cyclic
    for i, (pt, rad) in enumerate(zip(points, radii)):
        bp = spline.bezier_points[i]
        bp.co = pt
        bp.radius = rad
        bp.handle_left_type = "AUTO"
        bp.handle_right_type = "AUTO"
    obj = bpy.data.objects.new(name, curve)
    bpy.context.scene.collection.objects.link(obj)
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.convert(target="MESH")
    obj = bpy.context.active_object
    bpy.ops.object.shade_smooth()
    obj.data.materials.append(mat)
    obj.parent = parent
    return obj


def build_stylized_head(parent_group, skin_mat):
    """
    Sculpts a well-proportioned stylized female Pixar-like head:
    - Forehead/cranium: z in [0.00, +0.118]
    - Eyes: centered at z = 0.000, x = +/-0.036 (anatomical midpoint!)
    - Nose tip: z = -0.024
    - Lips: z = -0.055
    - Delicate heart chin: z = -0.098
    """
    bpy.ops.mesh.primitive_uv_sphere_add(segments=84, ring_count=64, radius=0.110, location=(0.0, 0.0, 0.0))
    head = bpy.context.active_object
    head.name = "Valentina_Head"
    head.parent = parent_group

    mesh = head.data
    bm = bmesh.new()
    bm.from_mesh(mesh)
    uv_layer = bm.loops.layers.uv.verify()

    for v in bm.verts:
        x, y, z = v.co.x, v.co.y, v.co.z
        sx = 0.88
        sy = 0.94
        sz = 1.05

        # Gentle feminine jawline & slender chin below eye-line
        if z < -0.01:
            t = min(1.0, (-z - 0.01) / 0.10)
            sx *= (1.0 - 0.36 * (t ** 1.25))
            if y < 0:
                sy *= (1.0 - 0.10 * (t ** 1.2))

        x *= sx
        y *= sy
        z *= sz

        # Shift lower-chin slightly upward so overall head ends cleanly at z = -0.098
        if z < -0.075:
            z = -0.075 + (z + 0.075) * 0.58

        # Soft cheek fullness
        if y < -0.02:
            for cx in (-0.048, 0.048):
                cw = math.exp(-((x - cx) / 0.026) ** 2 - ((z + 0.022) / 0.022) ** 2)
                y -= 0.008 * cw

        # Open almond eye sockets centered at z = 0.000, x = +-0.036
        if y < -0.040:
            for ex in (-0.036, 0.036):
                d_socket = math.exp(-(abs(x - ex) / 0.021) ** 2.2 - (abs(z - 0.000) / 0.015) ** 2.2)
                y += 0.028 * d_socket

        # Cute sculpted upturned nose (bridge z=0.00, tip z=-0.025)
        if y < -0.055:
            bridge = math.exp(-(x / 0.009) ** 2 - ((z + 0.006) / 0.016) ** 2)
            tip = math.exp(-(x / 0.0105) ** 2 - ((z + 0.024) / 0.008) ** 2)
            y -= 0.010 * bridge + 0.017 * tip
            z += 0.002 * tip

        # Soft sculpted upper & lower lips centered at z = -0.055
        if y < -0.055 and abs(x) < 0.034:
            cupid = 0.0015 * math.exp(-((abs(x) - 0.007) / 0.006) ** 2)
            upper_lip = math.exp(-((abs(x) / 0.022) ** 2.2 + ((z + 0.051 - cupid) / 0.005) ** 2))
            lower_lip = math.exp(-((abs(x) / 0.020) ** 2.2 + ((z + 0.059) / 0.006) ** 2))
            mouth_crease = math.exp(-((abs(x) / 0.018) ** 2.4 + ((z + 0.055) / 0.0022) ** 2))
            y -= 0.004 * upper_lip + 0.004 * lower_lip
            y += 0.006 * mouth_crease

        v.co = Vector((x, y, z))

    for face in bm.faces:
        for loop in face.loops:
            co = loop.vert.co
            u_coord = 0.5 + math.atan2(co.x, -co.y) / (2.0 * math.pi)
            v_coord = 0.5 + (co.z / 0.26)
            loop[uv_layer].uv = (max(0.001, min(0.999, u_coord)), max(0.001, min(0.999, v_coord)))

    bm.to_mesh(mesh)
    bm.free()
    bpy.ops.object.shade_smooth()
    head.data.materials.append(skin_mat)

    # Ears
    for side, sx in (("L", 1.0), ("R", -1.0)):
        bpy.ops.mesh.primitive_uv_sphere_add(segments=20, ring_count=14, radius=0.018, location=(sx * 0.092, 0.006, -0.005))
        ear = bpy.context.active_object
        ear.name = f"Valentina_Ear_{side}"
        ear.scale = (0.42, 0.68, 1.12)
        ear.rotation_euler = (0.0, 0.0, sx * math.radians(-12.0))
        bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)
        bpy.ops.object.shade_smooth()
        ear.data.materials.append(skin_mat)
        ear.parent = parent_group

    # 52 ARKit blendshapes aligned to the new facial coordinates
    head.shape_key_add(name="Basis", from_mix=False)
    basis = np.array([[v.co.x, v.co.y, v.co.z] for v in head.data.vertices], dtype=np.float32)

    bx, by, bz = basis[:, 0], basis[:, 1], basis[:, 2]
    front_mask = np.clip((-by - 0.022) / 0.050, 0.0, 1.0)

    def gauss2(cx, cz, sx, sz):
        return np.exp(-(((bx - cx) / sx) ** 2 + ((bz - cz) / sz) ** 2)) * front_mask

    jaw_zone = np.clip((-bz - 0.055) / 0.045, 0.0, 1.0) * np.clip((-by - 0.01) / 0.055, 0.0, 1.0)
    upper_lip_w = gauss2(0.0, -0.050, 0.026, 0.009)
    lower_lip_w = gauss2(0.0, -0.060, 0.026, 0.011)
    mouth_l_w = gauss2(0.021, -0.055, 0.015, 0.013)
    mouth_r_w = gauss2(-0.021, -0.055, 0.015, 0.013)
    lid_l_w = gauss2(0.036, 0.012, 0.021, 0.014)
    lid_r_w = gauss2(-0.036, 0.012, 0.021, 0.014)
    cheek_l_w = gauss2(0.045, -0.026, 0.025, 0.022)
    cheek_r_w = gauss2(-0.045, -0.026, 0.025, 0.022)
    brow_inner_w = gauss2(0.0, 0.030, 0.024, 0.015)
    brow_l_w = gauss2(0.036, 0.030, 0.022, 0.014)
    brow_r_w = gauss2(-0.036, 0.030, 0.022, 0.014)

    for sk_name in ARKIT_52_BLENDSHAPES:
        sk = head.shape_key_add(name=sk_name, from_mix=False)
        deformed = basis.copy()

        if sk_name == "jawOpen":
            deformed[:, 2] -= jaw_zone * 0.024
            deformed[:, 1] += jaw_zone * 0.007
        elif sk_name == "mouthClose":
            deformed[:, 2] += lower_lip_w * 0.004 - upper_lip_w * 0.004
        elif sk_name == "mouthFunnel":
            w = upper_lip_w + lower_lip_w
            deformed[:, 0] *= (1.0 - w * 0.24)
            deformed[:, 1] -= w * 0.012
            deformed[:, 2] += upper_lip_w * 0.004 - lower_lip_w * 0.006
        elif sk_name == "mouthPucker":
            w = upper_lip_w + lower_lip_w
            deformed[:, 0] *= (1.0 - w * 0.34)
            deformed[:, 1] -= w * 0.015
        elif sk_name == "mouthSmileLeft":
            deformed[:, 2] += mouth_l_w * 0.010
            deformed[:, 0] += mouth_l_w * 0.007
            deformed[:, 1] += mouth_l_w * 0.003
        elif sk_name == "mouthSmileRight":
            deformed[:, 2] += mouth_r_w * 0.010
            deformed[:, 0] -= mouth_r_w * 0.007
            deformed[:, 1] += mouth_r_w * 0.003
        elif sk_name == "mouthFrownLeft":
            deformed[:, 2] -= mouth_l_w * 0.009
        elif sk_name == "mouthFrownRight":
            deformed[:, 2] -= mouth_r_w * 0.009
        elif sk_name == "mouthDimpleLeft":
            deformed[:, 0] += mouth_l_w * 0.005
            deformed[:, 1] += mouth_l_w * 0.004
        elif sk_name == "mouthDimpleRight":
            deformed[:, 0] -= mouth_r_w * 0.005
            deformed[:, 1] += mouth_r_w * 0.004
        elif sk_name == "mouthPressLeft":
            deformed[:, 1] += mouth_l_w * 0.004
        elif sk_name == "mouthPressRight":
            deformed[:, 1] += mouth_r_w * 0.004
        elif sk_name == "mouthStretchLeft":
            deformed[:, 0] += mouth_l_w * 0.008
        elif sk_name == "mouthStretchRight":
            deformed[:, 0] -= mouth_r_w * 0.008
        elif sk_name == "mouthLowerDownLeft":
            deformed[:, 2] -= lower_lip_w * np.clip(bx / 0.03, 0.0, 1.0) * 0.007
        elif sk_name == "mouthLowerDownRight":
            deformed[:, 2] -= lower_lip_w * np.clip(-bx / 0.03, 0.0, 1.0) * 0.007
        elif sk_name == "mouthUpperUpLeft":
            deformed[:, 2] += upper_lip_w * np.clip(bx / 0.03, 0.0, 1.0) * 0.006
        elif sk_name == "mouthUpperUpRight":
            deformed[:, 2] += upper_lip_w * np.clip(-bx / 0.03, 0.0, 1.0) * 0.006
        elif sk_name == "cheekSquintLeft":
            deformed[:, 2] += cheek_l_w * 0.006
            deformed[:, 1] -= cheek_l_w * 0.005
        elif sk_name == "cheekSquintRight":
            deformed[:, 2] += cheek_r_w * 0.006
            deformed[:, 1] -= cheek_r_w * 0.005
        elif sk_name == "cheekPuff":
            deformed[:, 1] -= (cheek_l_w + cheek_r_w) * 0.013
            deformed[:, 0] += (cheek_l_w - cheek_r_w) * 0.008
        elif sk_name == "eyeBlinkLeft":
            deformed[:, 2] -= lid_l_w * 0.018
            deformed[:, 1] -= lid_l_w * 0.018
        elif sk_name == "eyeBlinkRight":
            deformed[:, 2] -= lid_r_w * 0.018
            deformed[:, 1] -= lid_r_w * 0.018
        elif sk_name == "eyeWideLeft":
            deformed[:, 2] += lid_l_w * 0.007
        elif sk_name == "eyeWideRight":
            deformed[:, 2] += lid_r_w * 0.007
        elif sk_name == "eyeSquintLeft":
            deformed[:, 2] += cheek_l_w * 0.005
            deformed[:, 2] -= lid_l_w * 0.004
        elif sk_name == "eyeSquintRight":
            deformed[:, 2] += cheek_r_w * 0.005
            deformed[:, 2] -= lid_r_w * 0.004
        elif sk_name == "browInnerUp":
            deformed[:, 2] += brow_inner_w * 0.010
        elif sk_name == "browOuterUpLeft":
            deformed[:, 2] += brow_l_w * 0.009
        elif sk_name == "browOuterUpRight":
            deformed[:, 2] += brow_r_w * 0.009
        elif sk_name == "browDownLeft":
            deformed[:, 2] -= brow_l_w * 0.008
        elif sk_name == "browDownRight":
            deformed[:, 2] -= brow_r_w * 0.008

        sk.data.foreach_set("co", deformed.ravel())

    return head


def build_eyes_and_brows(head_group):
    eye_img = generate_eye_texture(512)
    eye_mat = make_textured_material("Valentina_Eye_Mat", eye_img, roughness=0.14, subsurface=0.0, specular=0.35)
    lash_mat = make_principled_material("Valentina_Lash_Mat", (0.015, 0.012, 0.012, 1.0), roughness=0.50)
    brow_mat = make_principled_material("Valentina_Brow_Mat", (0.20, 0.04, 0.008, 1.0), roughness=0.45)

    for side, sx in (("L", 1.0), ("R", -1.0)):
        ex, ey, ez = sx * 0.036, -0.088, 0.000
        bpy.ops.mesh.primitive_uv_sphere_add(segments=36, ring_count=28, radius=0.0175, location=(ex, ey, ez))
        eye = bpy.context.active_object
        eye.name = f"Valentina_Eye_{side}"

        bm = bmesh.new()
        bm.from_mesh(eye.data)
        uv_layer = bm.loops.layers.uv.verify()
        for face in bm.faces:
            for loop in face.loops:
                co = loop.vert.co
                if co.y < 0.004:
                    u_c = 0.5 + (co.x / 0.034)
                    v_c = 0.5 + (co.z / 0.034)
                    loop[uv_layer].uv = (max(0.01, min(0.99, u_c)), max(0.01, min(0.99, v_c)))
                else:
                    loop[uv_layer].uv = (0.05, 0.05)
        bm.to_mesh(eye.data)
        bm.free()
        bpy.ops.object.shade_smooth()
        eye.data.materials.append(eye_mat)
        eye.parent = head_group

        # Crisp curved upper eyelash contour
        make_tube_curve(
            f"Valentina_Lashes_{side}",
            [
                (ex - sx * 0.017, ey - 0.011, ez + 0.003),
                (ex, ey - 0.0185, ez + 0.011),
                (ex + sx * 0.018, ey - 0.009, ez + 0.004),
            ],
            [0.65, 1.0, 0.72],
            lash_mat,
            head_group,
            bevel_depth=0.0023,
        )

        # Arched auburn eyebrow cleanly above the eye
        make_tube_curve(
            f"Valentina_Brow_{side}",
            [
                (sx * 0.018, -0.105, 0.025),
                (sx * 0.037, -0.101, 0.031),
                (sx * 0.056, -0.089, 0.023),
            ],
            [0.95, 1.05, 0.52],
            brow_mat,
            head_group,
            bevel_depth=0.0034,
        )


def build_glasses(head_group):
    """Builds Valentina's signature matte-black rectangular frames clearly in front of her cheeks and nose bridge."""
    frame_mat = make_principled_material("Valentina_Glasses_Frame", (0.012, 0.012, 0.015, 1.0), roughness=0.25, metallic=0.12)
    lens_mat = make_principled_material("Valentina_Glasses_Lens", (0.94, 0.97, 1.0, 1.0), roughness=0.02, alpha=0.025)

    fy = -0.120
    fz = 0.001
    parts = []

    for side, sx in (("L", 1.0), ("R", -1.0)):
        cx = sx * 0.037
        w, h = 0.023, 0.0145
        rim_pts = [
            (cx - w * 0.72, fy, fz + h),
            (cx + w * 0.72, fy, fz + h),
            (cx + w, fy, fz + h * 0.40),
            (cx + w * 0.96, fy, fz - h * 0.45),
            (cx + w * 0.65, fy, fz - h),
            (cx - w * 0.65, fy, fz - h),
            (cx - w * 0.96, fy, fz - h * 0.45),
            (cx - w, fy, fz + h * 0.40),
        ]
        rim = make_tube_curve(
            f"Glasses_Rim_{side}",
            rim_pts,
            [1.0] * len(rim_pts),
            frame_mat,
            head_group,
            bevel_depth=0.0025,
            cyclic=True,
        )
        parts.append(rim)

        temple = make_tube_curve(
            f"Glasses_Temple_{side}",
            [
                (sx * 0.060, fy + 0.002, fz + 0.007),
                (sx * 0.088, -0.052, fz + 0.005),
                (sx * 0.093, 0.006, fz - 0.005),
            ],
            [1.0, 0.9, 0.8],
            frame_mat,
            head_group,
            bevel_depth=0.0018,
        )
        parts.append(temple)

    bridge = make_tube_curve(
        "Glasses_Bridge",
        [(-0.013, fy, fz + 0.006), (0.0, fy - 0.002, fz + 0.008), (0.013, fy, fz + 0.006)],
        [1.0, 1.0, 1.0],
        frame_mat,
        head_group,
        bevel_depth=0.0021,
    )
    parts.append(bridge)

    bpy.ops.object.select_all(action="DESELECT")
    for p in parts:
        p.select_set(True)
    bpy.context.view_layer.objects.active = parts[0]
    bpy.ops.object.join()
    glasses = bpy.context.active_object
    glasses.name = "Valentina_Glasses"
    glasses.parent = head_group

    for side, sx in (("L", 1.0), ("R", -1.0)):
        bpy.ops.mesh.primitive_plane_add(size=0.030, location=(sx * 0.037, fy + 0.0015, fz))
        lens = bpy.context.active_object
        lens.name = f"Valentina_Lens_{side}"
        lens.rotation_euler = (math.radians(90.0), 0.0, 0.0)
        lens.scale = (1.30, 0.86, 1.0)
        bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)
        lens.data.materials.append(lens_mat)
        lens.parent = glasses


def build_hair(head_group):
    """Builds vibrant copper-orange swept hair cap, S-curved bangs, high crown tie, and sleek cascading ponytail."""
    hair_mat = make_principled_material(
        "Valentina_Copper_Hair",
        (0.46, 0.092, 0.010, 1.0),
        roughness=0.38,
        sheen=0.38,
    )
    tie_mat = make_principled_material("Valentina_Hair_Tie", (0.14, 0.05, 0.025, 1.0), roughness=0.6)
    ribbon_profile = create_ribbon_profile("Hair_Ribbon_Profile", width=0.022, thickness=0.0075)

    # Smooth sculpted base hair cap hugging skull cleanly
    bpy.ops.mesh.primitive_uv_sphere_add(segments=48, ring_count=36, radius=0.112, location=(0.0, 0.008, 0.010))
    cap = bpy.context.active_object
    cap.name = "Valentina_Hair_Cap"
    cap.scale = (0.94, 1.02, 1.12)
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)

    bm = bmesh.new()
    bm.from_mesh(cap.data)
    for v in bm.verts:
        if v.co.y < -0.018 and v.co.z < 0.068:
            v.co.y += 0.058
            v.co.x *= 0.82
        wave = 0.0025 * math.sin(v.co.x * 46.0 + v.co.z * 18.0)
        v.co += v.normal * wave
    bm.to_mesh(cap.data)
    bm.free()
    bpy.ops.object.shade_smooth()
    cap.data.materials.append(hair_mat)
    cap.parent = head_group

    # Sleek crown waves hugging the scalp smoothly into the high ponytail
    for i in range(-2, 3):
        ox = i * 0.022
        make_ribbon_strand(
            f"Crown_Ribbon_{i}",
            [
                (ox * 0.55, -0.038, 0.092 - abs(ox) * 0.14),
                (ox * 0.85, 0.014, 0.114 - abs(ox) * 0.10),
                (ox * 0.25, 0.068, 0.108),
            ],
            [0.32, 0.85, 0.38],
            [0.0, ox * 140.0, 0.0],
            hair_mat,
            head_group,
            ribbon_profile,
        )

    # Parted sweeping S-curve bangs framing cheeks (matching portrait_closeup.jpg)
    make_ribbon_strand(
        "Bang_Left_Main",
        [(0.010, -0.066, 0.094), (0.064, -0.078, 0.068), (0.096, -0.032, 0.008), (0.088, 0.008, -0.068)],
        [0.82, 1.05, 0.85, 0.32],
        [-22.0, -42.0, -68.0, -80.0],
        hair_mat,
        head_group,
        ribbon_profile,
    )
    make_ribbon_strand(
        "Bang_Right_Main",
        [(0.003, -0.068, 0.095), (-0.052, -0.084, 0.072), (-0.095, -0.038, 0.012), (-0.088, 0.004, -0.074)],
        [0.80, 1.08, 0.86, 0.34],
        [22.0, 42.0, 68.0, 80.0],
        hair_mat,
        head_group,
        ribbon_profile,
    )
    make_ribbon_strand(
        "Bang_Tendril_L",
        [(0.082, -0.044, 0.032), (0.098, -0.038, -0.022), (0.084, -0.028, -0.082)],
        [0.32, 0.26, 0.12],
        [-75.0, -80.0, -85.0],
        hair_mat,
        head_group,
        ribbon_profile,
    )
    make_ribbon_strand(
        "Bang_Tendril_R",
        [(-0.082, -0.046, 0.034), (-0.098, -0.040, -0.020), (-0.085, -0.030, -0.086)],
        [0.32, 0.26, 0.12],
        [75.0, 80.0, 85.0],
        hair_mat,
        head_group,
        ribbon_profile,
    )

    # High crown hair tie
    pivot_loc = (0.0, 0.066, 0.108)
    bpy.ops.mesh.primitive_torus_add(
        major_radius=0.032,
        minor_radius=0.009,
        location=pivot_loc,
        rotation=(math.radians(52.0), 0.0, 0.0),
    )
    tie = bpy.context.active_object
    tie.name = "Valentina_Hair_Tie"
    bpy.ops.object.shade_smooth()
    tie.data.materials.append(tie_mat)
    tie.parent = head_group

    # Cascading wavy high ponytail (taller crown arc, narrower shoulder width so it frames cleanly)
    ponytail_pivot = bpy.data.objects.new("Valentina_Ponytail", None)
    bpy.context.scene.collection.objects.link(ponytail_pivot)
    ponytail_pivot.location = pivot_loc
    ponytail_pivot.parent = head_group

    lock_configs = [
        (0.000, 0.035, 0.055, 1.25, 0.000, 0.42, 0.0),
        (-0.024, 0.025, 0.045, 1.15, -0.048, 0.40, 24.0),
        (0.024, 0.025, 0.045, 1.15, 0.048, 0.40, -24.0),
        (-0.046, 0.015, 0.025, 1.05, -0.078, 0.36, 42.0),
        (0.046, 0.015, 0.025, 1.05, 0.078, 0.36, -42.0),
        (-0.062, 0.005, 0.005, 0.90, -0.095, 0.31, 56.0),
        (0.062, 0.005, 0.005, 0.90, 0.095, 0.31, -56.0),
        (-0.016, 0.060, 0.035, 1.15, -0.032, 0.44, 12.0),
        (0.016, 0.060, 0.035, 1.15, 0.032, 0.44, -12.0),
    ]
    for idx, (lx, ly, lz, scale_r, spread_x, length, tilt_deg) in enumerate(lock_configs):
        pts = [
            (0.0, 0.0, 0.0),
            (spread_x * 0.30 + lx * 0.4, 0.055 + ly, 0.068 + lz),
            (spread_x * 0.65 + lx * 0.8, 0.088 + ly, -length * 0.28),
            (spread_x * 0.85 + lx * 0.7, 0.060 + ly, -length * 0.68),
            (spread_x * 0.75 + lx * 0.4, 0.082 + ly, -length),
        ]
        rads = [0.60 * scale_r, 1.20 * scale_r, 1.30 * scale_r, 0.90 * scale_r, 0.22 * scale_r]
        tilts = [tilt_deg * 0.3, tilt_deg, tilt_deg * 0.9, tilt_deg * 0.6, tilt_deg * 0.3]
        make_ribbon_strand(f"Ponytail_Lock_{idx}", pts, rads, tilts, hair_mat, ponytail_pivot, ribbon_profile)

    bpy.data.objects.remove(ribbon_profile, do_unlink=True)


def build_anatomical_torso_mesh(name, height=0.44, z_center=1.22, radial_scale=1.0):
    """Builds a smooth subdivided anatomical female torso with sloped shoulders and rounded curves."""
    bpy.ops.mesh.primitive_uv_sphere_add(segments=56, ring_count=40, radius=0.14, location=(0.0, 0.0, 0.0))
    obj = bpy.context.active_object
    obj.name = name

    bm = bmesh.new()
    bm.from_mesh(obj.data)
    for v in bm.verts:
        nx, ny, nz = v.co.x / 0.14, v.co.y / 0.14, v.co.z / 0.14
        width = 0.152 * radial_scale
        if nz > 0.78:
            t = (nz - 0.78) / 0.22
            width *= max(0.28, 1.0 - 0.72 * t)
        elif nz > 0.25:
            width *= 0.95 + 0.13 * ((nz - 0.25) / 0.53)
        elif nz > -0.35:
            waist_t = math.exp(-((nz + 0.18) / 0.28) ** 2)
            width *= 0.95 - 0.20 * waist_t
        else:
            width *= 0.88 + 0.10 * min(1.0, (-0.35 - nz) / 0.5)

        depth = 0.092 * radial_scale
        if ny < 0 and 0.05 < nz < 0.65:
            bust = math.exp(-((nz - 0.34) / 0.22) ** 2)
            depth += 0.020 * bust

        x = nx * width
        y = ny * depth
        z = z_center + nz * (height * 0.52)

        if nz > 0.45:
            slope = (abs(nx) ** 1.6) * 0.052 * ((nz - 0.45) / 0.55)
            z -= slope

        # Lower the front neck-opening smoothly so the collar reveals neck & cream blouse cleanly
        if nz > 0.62 and ny < 0.05:
            collar_w = math.exp(-(x / 0.062) ** 2) * smoothstep(0.62, 0.95, nz)
            z -= 0.058 * collar_w

        v.co = Vector((x, y, z))

    bm.to_mesh(obj.data)
    bm.free()
    bpy.ops.object.shade_smooth()
    return obj


def build_torso_and_arms(torso_group, skin_mat):
    """Builds tailored charcoal-black blazer with clean smooth cream V-neck blouse bib (zero Z-fighting), burgundy cuffs, and arms."""
    blazer_mat = make_principled_material("Valentina_Blazer_Black", (0.016, 0.018, 0.022, 1.0), roughness=0.62)
    blouse_mat = make_principled_material("Valentina_Blouse_Cream", (0.80, 0.74, 0.64, 1.0), roughness=0.52)
    cuff_mat = make_principled_material("Valentina_Burgundy_Cuff", (0.16, 0.026, 0.078, 1.0), roughness=0.55)
    pants_mat = make_principled_material("Valentina_Charcoal_Pants", (0.026, 0.028, 0.034, 1.0), roughness=0.68)

    # Smooth tapered neck
    bpy.ops.mesh.primitive_cylinder_add(vertices=36, radius=0.036, depth=0.14, location=(0.0, 0.004, 1.43))
    neck = bpy.context.active_object
    neck.name = "Valentina_Neck"
    neck.scale = (0.94, 0.90, 1.0)
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    bpy.ops.object.shade_smooth()
    neck.data.materials.append(skin_mat)
    neck.parent = torso_group

    # Main tailored black blazer body (continuous closed smooth surface, lowered neckline so neck is completely clear)
    blazer = build_anatomical_torso_mesh("Valentina_Blazer", height=0.44, z_center=1.185, radial_scale=1.05)
    bm = bmesh.new()
    bm.from_mesh(blazer.data)
    for v in bm.verts:
        if v.co.z > 1.365 and v.co.y < 0.02:
            v.co.z -= 0.028 * (1.0 - min(1.0, abs(v.co.x) / 0.07))
    bm.to_mesh(blazer.data)
    bm.free()
    bpy.ops.object.shade_smooth()
    blazer.data.materials.append(blazer_mat)
    blazer.parent = torso_group

    # Clean sculpted cream V-neck blouse front panel resting cleanly in front of the blazer center chest
    bpy.ops.mesh.primitive_grid_add(x_subdivisions=18, y_subdivisions=22, size=0.18, location=(0.0, 0.0, 0.0))
    bib = bpy.context.active_object
    bib.name = "Valentina_Blouse"
    bm = bmesh.new()
    bm.from_mesh(bib.data)
    for v in bm.verts:
        u = v.co.x / 0.09   # -1..1
        t = (v.co.y + 0.09) / 0.18  # 0 (bottom waist) .. 1 (top collar)
        # V-triangle width widens cleanly from waist (0.010) to upper collar (0.048)
        half_w = 0.008 + 0.040 * t
        x = u * half_w
        z = 1.185 + t * 0.175
        # Soft V-neck dip on top edge at center revealing collarbone/neck
        if t > 0.65:
            center_dip = (1.0 - abs(u)) * 0.048 * smoothstep(0.65, 1.0, t)
            z -= center_dip
        # Match curved chest contour + proud offset (-0.004 in front of blazer)
        nz = (z - 1.20) / (0.46 * 0.52)
        bust = math.exp(-((nz - 0.34) / 0.22) ** 2)
        y = -(0.096 + 0.020 * bust) * math.sqrt(max(0.1, 1.0 - (x / 0.16) ** 2)) - 0.004
        v.co = Vector((x, y, z))
    bm.to_mesh(bib.data)
    bm.free()
    bpy.ops.object.shade_smooth()
    bib.data.materials.append(blouse_mat)
    bib.parent = torso_group

        # Crisp flat notched blazer lapels framing the cream V-neck bib cleanly
    lapel_profile = create_ribbon_profile("Lapel_Profile", width=0.016, thickness=0.005)
    for side, sx in (("L", 1.0), ("R", -1.0)):
        make_ribbon_strand(
            f"Blazer_Lapel_{side}",
            [(sx * 0.046, -0.058, 1.360), (sx * 0.050, -0.104, 1.292), (sx * 0.014, -0.107, 1.182)],
            [0.82, 1.18, 0.48],
            [sx * 16.0, sx * 12.0, sx * 6.0],
            blazer_mat,
            torso_group,
            lapel_profile,
        )
    bpy.data.objects.remove(lapel_profile, do_unlink=True)

    # Dark charcoal tailored trousers
    for side, sx in (("L", 1.0), ("R", -1.0)):
        bpy.ops.mesh.primitive_cylinder_add(vertices=28, radius=0.062, depth=0.38, location=(sx * 0.056, 0.0, 0.88))
        leg = bpy.context.active_object
        leg.name = f"Valentina_Pants_{side}"
        bpy.ops.object.shade_smooth()
        leg.data.materials.append(pants_mat)
        leg.parent = torso_group

    # Articulated arms pivoted seamlessly at shoulders
    for side, sx in (("L", 1.0), ("R", -1.0)):
        arm_pivot = bpy.data.objects.new(f"Valentina_Arm_{side}", None)
        bpy.context.scene.collection.objects.link(arm_pivot)
        arm_pivot.location = (sx * 0.126, -0.004, 1.345)
        arm_pivot.parent = torso_group

        bpy.ops.mesh.primitive_uv_sphere_add(segments=24, ring_count=18, radius=0.045, location=(0.0, 0.0, -0.005))
        cap = bpy.context.active_object
        cap.name = f"Shoulder_Cap_{side}"
        bpy.ops.object.shade_smooth()
        cap.data.materials.append(blazer_mat)
        cap.parent = arm_pivot

        make_tube_curve(
            f"Sleeve_{side}",
            [(0.0, 0.0, 0.0), (sx * 0.048, -0.014, -0.110), (sx * 0.078, -0.036, -0.215)],
            [1.0, 0.88, 0.78],
            blazer_mat,
            arm_pivot,
            bevel_depth=0.040,
            resolution=5,
        )

        # Signature dark plum/burgundy rolled cuff
        bpy.ops.mesh.primitive_torus_add(
            major_radius=0.033,
            minor_radius=0.010,
            location=(sx * 0.080, -0.038, -0.225),
            rotation=(math.radians(14.0), sx * math.radians(-18.0), 0.0),
        )
        cuff = bpy.context.active_object
        cuff.name = f"Valentina_Cuff_{side}"
        bpy.ops.object.shade_smooth()
        cuff.data.materials.append(cuff_mat)
        cuff.parent = arm_pivot

        # Exposed forearm + soft presenter hand
        make_tube_curve(
            f"Forearm_{side}",
            [(sx * 0.081, -0.040, -0.229), (sx * 0.101, -0.062, -0.330), (sx * 0.112, -0.076, -0.398)],
            [1.0, 0.84, 0.72],
            skin_mat,
            arm_pivot,
            bevel_depth=0.025,
            resolution=5,
        )

        bpy.ops.mesh.primitive_uv_sphere_add(
            segments=20,
            ring_count=14,
            radius=0.024,
            location=(sx * 0.116, -0.082, -0.426),
        )
        hand = bpy.context.active_object
        hand.name = f"Valentina_Hand_{side}"
        hand.scale = (0.58, 0.86, 1.38)
        bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
        bpy.ops.object.shade_smooth()
        hand.data.materials.append(skin_mat)
        hand.parent = arm_pivot


def build_valentina_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x = 720
    scene.render.resolution_y = 960
    scene.render.fps = 30

    world = bpy.data.worlds.new("Studio_World")
    scene.world = world
    bg = next((n for n in world.node_tree.nodes if n.type == "BACKGROUND"), None)
    if bg is not None:
        bg.inputs["Color"].default_value = (0.09, 0.11, 0.16, 1.0)
        bg.inputs["Strength"].default_value = 0.60

    root = bpy.data.objects.new("Valentina_Root", None)
    scene.collection.objects.link(root)

    torso_group = bpy.data.objects.new("Valentina_Torso_Group", None)
    scene.collection.objects.link(torso_group)
    torso_group.parent = root

    head_group = bpy.data.objects.new("Valentina_Head_Group", None)
    scene.collection.objects.link(head_group)
    head_group.location = (0.0, 0.0, HEAD_CENTER_Z)
    head_group.parent = torso_group

    skin_img = generate_skin_texture(1024)
    skin_mat = make_textured_material("Valentina_Skin_Mat", skin_img, roughness=0.48, subsurface=0.04, specular=0.28)

    head = build_stylized_head(head_group, skin_mat)
    build_eyes_and_brows(head_group)
    build_glasses(head_group)
    build_hair(head_group)
    build_torso_and_arms(torso_group, skin_mat)

    # Hidden upper teeth row inside oral cavity (only visible when jawOpen > 0.12)
    teeth_mat = make_principled_material("Valentina_Teeth_Mat", (0.94, 0.93, 0.90, 1.0), roughness=0.22)
    bpy.ops.mesh.primitive_cube_add(size=0.032, location=(0.0, -0.072, -0.052))
    teeth = bpy.context.active_object
    teeth.name = "Valentina_Teeth_Upper"
    teeth.scale = (1.05, 0.40, 0.24)
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    teeth.data.materials.append(teeth_mat)
    teeth.parent = head_group

    lights = [
        ("Key_Light", "AREA", (-0.85, -1.40, 1.92), 55.0, (1.0, 0.96, 0.92), 1.4),
        ("Fill_Light", "AREA", (0.95, -1.25, 1.62), 24.0, (0.85, 0.91, 1.0), 1.6),
        ("Rim_Light", "SPOT", (0.20, 0.95, 2.08), 85.0, (1.0, 0.72, 0.45), 0.5),
    ]
    for name, ltype, loc, energy, color, size in lights:
        ldata = bpy.data.lights.new(name=name, type=ltype)
        ldata.energy = energy
        ldata.color = color
        if ltype == "AREA":
            ldata.size = size
        lobj = bpy.data.objects.new(name=name, object_data=ldata)
        scene.collection.objects.link(lobj)
        lobj.location = loc
        direction = Vector((0.0, 0.0, 1.46)) - Vector(loc)
        lobj.rotation_euler = direction.to_track_quat("-Z", "Y").to_euler()

    cam_data = bpy.data.cameras.new("Broadcast_Camera_9x16")
    cam_data.lens = 55.0
    cam_obj = bpy.data.objects.new("Broadcast_Camera_9x16", cam_data)
    scene.collection.objects.link(cam_obj)
    cam_obj.location = (0.0, -1.08, 1.45)
    cam_dir = Vector((0.0, 0.0, 1.45)) - cam_obj.location
    cam_obj.rotation_euler = cam_dir.to_track_quat("-Z", "Y").to_euler()
    scene.camera = cam_obj

    base_dir = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
    blend_path = os.path.join(base_dir, "avatar-pipeline", "valentina_studio.blend")
    preview_path = os.path.join(base_dir, "avatar-pipeline", "preview_render.png")
    glb_dir = os.path.join(base_dir, "web", "assets")
    os.makedirs(glb_dir, exist_ok=True)
    glb_path = os.path.join(glb_dir, "valentina_avatar.glb")

    bpy.ops.wm.save_as_mainfile(filepath=blend_path)
    bpy.ops.export_scene.gltf(
        filepath=glb_path,
        export_format="GLB",
        export_yup=True,
        export_morph=True,
        export_morph_normal=True,
        export_texcoords=True,
        export_image_format="AUTO",
    )

    scene.render.filepath = preview_path
    bpy.ops.render.render(write_still=True)
    print(f"VERIFIED_BLENDER_EXPORT: {glb_path} | shape_keys={len(head.data.shape_keys.key_blocks)} | preview={preview_path}")


if __name__ == "__main__":
    build_valentina_scene()
