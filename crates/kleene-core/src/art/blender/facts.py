# What a model file is, measured: written as JSON for kleene.
# blender -b --factory-startup --python-exit-code 1 --python facts.py -- <common dir> <model> <out.json>
import bpy, bmesh, sys, json
from mathutils import Vector

sys.path.insert(0, (sys.argv[sys.argv.index("--") + 1]))
import common

_, model, out = common.arguments()
common.open_model(model)
scene = bpy.context.scene
unit = scene.unit_settings.scale_length or 1.0
depsgraph = bpy.context.evaluated_depsgraph_get()

objects = []
low, high = Vector((1e30,) * 3), Vector((-1e30,) * 3)
for obj in common.meshes():
    shown = obj.evaluated_get(depsgraph)
    mesh = shown.to_mesh()
    bm = bmesh.new()
    bm.from_mesh(mesh)
    bm.transform(obj.matrix_world)
    o_low, o_high = Vector((1e30,) * 3), Vector((-1e30,) * 3)
    for v in bm.verts:
        for i in range(3):
            o_low[i] = min(o_low[i], v.co[i])
            o_high[i] = max(o_high[i], v.co[i])
    if bm.verts:
        for i in range(3):
            low[i] = min(low[i], o_low[i])
            high[i] = max(high[i], o_high[i])
    triangles = sum(len(f.verts) - 2 for f in bm.faces)
    faces = len(bm.faces)
    quads = sum(1 for f in bm.faces if len(f.verts) == 4)
    vertices = len(bm.verts)
    # Exchange formats split a vertex wherever its normal or UV differs: the
    # surface is judged with those joined again, as it lies in space.
    bmesh.ops.remove_doubles(bm, verts=bm.verts[:], dist=1e-6 / unit)
    open_edges = sum(1 for e in bm.edges if e.is_boundary)
    bad_edges = sum(1 for e in bm.edges if not e.is_manifold and not e.is_boundary)
    loose = sum(1 for v in bm.verts if not v.link_edges)
    flat = sum(1 for f in bm.faces if f.calc_area() < 1e-12)
    ngons = sum(1 for f in bm.faces if len(f.verts) > 4)
    # Faces whose normal turns over when the normals are made consistent: they point in.
    before = [f.normal.copy() for f in bm.faces]
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
    inward = sum(1 for f, n in zip(bm.faces, before) if f.normal.dot(n) < 0)
    # (All turned over is the same surface seen from inside; the fewer is the fault.)
    inward = min(inward, len(before) - inward) if open_edges == 0 and bad_edges == 0 else inward
    uv = bm.loops.layers.uv.active
    outside = 0
    if uv:
        for f in bm.faces:
            if any(not (-1e-4 <= l[uv].uv.x <= 1.0001 and -1e-4 <= l[uv].uv.y <= 1.0001) for l in f.loops):
                outside += 1
    images = []
    for slot in obj.material_slots:
        material = slot.material
        if material and material.use_nodes:
            for node in material.node_tree.nodes:
                if node.type == "TEX_IMAGE" and node.image:
                    images.append({"name": node.image.name, "size": list(node.image.size)})
    objects.append({
        "name": obj.name,
        "vertices": vertices,
        "triangles": triangles,
        "faces": faces,
        "quads": quads,
        "size": [(o_high[i] - o_low[i]) * unit if bm.verts else 0.0 for i in range(3)],
        "scale": list(obj.scale),
        "rotation": list(obj.rotation_euler),
        "open_edges": open_edges,
        "bad_edges": bad_edges,
        "loose_vertices": loose,
        "flat_faces": flat,
        "ngons": ngons,
        "inward_faces": inward,
        "uv": bool(uv),
        "uv_layers": len(mesh.uv_layers),
        "uv_outside": outside,
        "materials": [s.material.name for s in obj.material_slots if s.material],
        "images": images,
    })
    bm.free()
    shown.to_mesh_clear()

found = bool(objects) and low[0] < 1e29
json.dump({
    "blender": bpy.app.version_string,
    "unit_scale": unit,
    "objects": objects,
    "size": [(high[i] - low[i]) * unit if found else 0.0 for i in range(3)],
    "low": [low[i] * unit if found else 0.0 for i in range(3)],
    "triangles": sum(o["triangles"] for o in objects),
    "vertices": sum(o["vertices"] for o in objects),
}, open(out, "w"))
