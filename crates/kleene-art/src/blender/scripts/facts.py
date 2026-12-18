# What a model file is, measured: written as JSON for kleene.
# blender -b --factory-startup --python-exit-code 1 --python facts.py -- <common dir> <model> <out.json>
import bpy, bmesh, sys, json, os
import numpy as np
from mathutils import Vector

sys.path.insert(0, (sys.argv[sys.argv.index("--") + 1]))
import common

_, model, out = common.arguments()
common.open_model(model)
scene = bpy.context.scene
unit = scene.unit_settings.scale_length or 1.0
depsgraph = bpy.context.evaluated_depsgraph_get()


def coverage(bm, uv, side=1024, most=200_000, work=200_000_000):
    """How many faces lie on each texel of the UV square, counted by the texels' middles. None for a model too
    heavy to count in a few seconds: too many faces, or large ones stacked. (A middle on an edge is in neither.)"""
    loops = bm.calc_loop_triangles()
    if len(loops) > most:
        return None
    count = np.zeros((side, side), dtype=np.uint16)
    for corners in loops:
        (ax, ay), (bx, by), (cx, cy) = (tuple(l[uv].uv * side) for l in corners)
        area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay)
        if abs(area) < 1e-9:
            continue
        x0, x1 = max(int(min(ax, bx, cx)), 0), min(int(max(ax, bx, cx)) + 1, side)
        y0, y1 = max(int(min(ay, by, cy)), 0), min(int(max(ay, by, cy)) + 1, side)
        if x0 >= x1 or y0 >= y1:
            continue
        work -= (x1 - x0) * (y1 - y0)
        if work < 0:
            return None
        x, y = np.arange(x0, x1) + 0.5, (np.arange(y0, y1) + 0.5)[:, None]
        one = ((bx - ax) * (y - ay) - (x - ax) * (by - ay)) / area
        two = ((cx - bx) * (y - by) - (x - bx) * (cy - by)) / area
        three = ((ax - cx) * (y - cy) - (x - cx) * (ay - cy)) / area
        count[y0:y1, x0:x1] += (one > 1e-6) & (two > 1e-6) & (three > 1e-6)
    return count


def shared(count):
    """How much of what is covered at all is covered more than once."""
    covered = 0 if count is None else int((count > 0).sum())
    return float((count > 1).sum()) / covered if covered else None


def unwrap(bm, uv, most=600_000):
    """Of an unwrap: the part of the UV square its faces' own areas add up to, how many faces are mirrored (their
    corners go round the other way: a normal map reads turned over there), and its islands (faces that share a
    corner of the unwrap are of one). The islands are not counted on a model too heavy."""
    area, mirrored, loops = 0.0, 0, 0
    parent, at = {}, {}

    def root(i):
        while parent.setdefault(i, i) != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    for f in bm.faces:
        corners = [l[uv].uv for l in f.loops]
        n = len(corners)
        signed = sum(corners[i].x * corners[(i + 1) % n].y - corners[(i + 1) % n].x * corners[i].y for i in range(n)) / 2
        area += abs(signed)
        mirrored += signed < -1e-12
        loops += n
        if loops > most:
            continue
        for l in f.loops:
            # (By where the corner lies, not by its vertex: an exchange format gives each face corners of its own
            # wherever the shading is flat, and every face was an island.)
            co = l.vert.co
            key = (round(co.x, 6), round(co.y, 6), round(co.z, 6), round(l[uv].uv.x, 5), round(l[uv].uv.y, 5))
            other = at.setdefault(key, f.index)
            parent[root(f.index)] = root(other)
    islands = len({root(f.index) for f in bm.faces}) if loops <= most else None
    return area, mirrored, islands


def skinned(obj):
    """Of an object a skeleton bends: the skeleton's bones, the vertices no bone moves (they stay behind when it
    walks), and those more than four bones move (an engine for a phone or a headset takes four). None with no
    skeleton."""
    armature = next((m.object for m in obj.modifiers if m.type == "ARMATURE" and m.object), None)
    if armature is None and obj.parent is not None and obj.parent.type == "ARMATURE":
        armature = obj.parent
    if armature is None:
        return None
    bones = {b.name for b in armature.data.bones}
    moving = {g.index for g in obj.vertex_groups if g.name in bones}
    unweighted = over = 0
    for v in obj.data.vertices:
        held = sum(1 for g in v.groups if g.group in moving and g.weight > 1e-4)
        unweighted += held == 0
        over += held > 4
    return {"skeleton": armature.name, "bones": len(bones), "unweighted": unweighted, "over_four": over}


def picture(image):
    """A picture a material uses: its size, and whether its file is there."""
    path = bpy.path.abspath(image.filepath) if image.filepath else ""
    missing = image.source == "FILE" and not image.packed_file and bool(path) and not os.path.exists(path)
    return {"name": image.name, "size": list(image.size), "missing": bool(missing or (image.size[0] == 0 and image.source == "FILE"))}


objects = []
# On each texel of the UV square, how many of the objects lie there: one picture baked for all needs them apart.
together, unmeasured = np.zeros((1024, 1024), dtype=np.uint16), False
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
    # (Before the vertices are joined: two faces in one place become one then, and their UVs with them.)
    uv = bm.loops.layers.uv.active
    # (Before the vertices are joined too: the surface's area, and what the unwrap makes of it.)
    area = sum(f.calc_area() for f in bm.faces) * unit * unit
    uv_area, mirrored, islands = unwrap(bm, uv) if uv else (0.0, 0, None)
    outside = 0
    if uv:
        for f in bm.faces:
            if any(not (-1e-4 <= l[uv].uv.x <= 1.0001 and -1e-4 <= l[uv].uv.y <= 1.0001) for l in f.loops):
                outside += 1
    count = coverage(bm, uv) if uv and not outside else None
    if count is not None:
        together += count > 0
    elif uv:
        unmeasured = True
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
    # (What it holds, for a print: only a closed surface holds anything.)
    volume = abs(bm.calc_volume()) * unit ** 3 if open_edges == 0 and bad_edges == 0 and bm.faces else None
    images = []
    for slot in obj.material_slots:
        material = slot.material
        if material and material.use_nodes:
            for node in material.node_tree.nodes:
                if node.type == "TEX_IMAGE" and node.image:
                    images.append(picture(node.image))
    objects.append({
        "name": obj.name,
        "vertices": vertices,
        "triangles": triangles,
        "faces": faces,
        "quads": quads,
        "size": [(o_high[i] - o_low[i]) * unit if bm.verts else 0.0 for i in range(3)],
        "scale": list(obj.scale),
        # Where its origin is from the centre of its bottom: what it stands on and turns about in an engine.
        "origin": [(obj.matrix_world.translation[i] - ((o_low[i] + o_high[i]) / 2 if i < 2 else o_low[i])) * unit
                   if bm.verts else 0.0 for i in range(3)],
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
        "uv_overlap": shared(count),
        "materials": [s.material.name for s in obj.material_slots if s.material],
        "empty_slots": sum(1 for s in obj.material_slots if not s.material),
        "images": images,
        "area": area,
        "uv_area": uv_area if uv else None,
        "uv_mirrored": mirrored,
        "uv_islands": islands,
        "uv_used": float((count > 0).sum()) / count.size if count is not None else None,
        "volume": volume,
        "skin": skinned(obj),
        "shape_keys": max(len(obj.data.shape_keys.key_blocks) - 1, 0) if obj.data.shape_keys else 0,
        "modifiers": [m.type for m in obj.modifiers],
    })
    bm.free()
    shown.to_mesh_clear()

# What else the file holds, which the meshes above do not say: what is not a mesh (a curve, a text), copies made
# by an instancer (geometry nodes, a collection placed many times: each is drawn, none is in the counts above),
# its cameras and lights, its skeletons and what moves them, and what it names that is not there.
others, hidden = {}, 0
for obj in scene.objects:
    if obj.type == "MESH":
        hidden += bool(obj.hide_render)
    elif obj.type in ("CURVE", "FONT", "SURFACE", "META", "GREASEPENCIL", "GPENCIL", "VOLUME", "POINTCLOUD", "CURVES"):
        others[obj.type.lower()] = others.get(obj.type.lower(), 0) + 1
instanced, copies, counted = 0, 0, {}
for instance in depsgraph.object_instances:
    if copies > 200_000:
        break
    if instance.is_instance and instance.object.type == "MESH":
        copies += 1
        mesh = instance.object.data
        if mesh.name_full not in counted:
            counted[mesh.name_full] = sum(len(p.vertices) - 2 for p in mesh.polygons)
        instanced += counted[mesh.name_full]
lights = {}
for obj in scene.objects:
    if obj.type == "LIGHT":
        lights[obj.data.type.lower()] = lights.get(obj.data.type.lower(), 0) + 1
fps = scene.render.fps / (scene.render.fps_base or 1.0)
holds = {
    "cameras": [o.name for o in scene.objects if o.type == "CAMERA"],
    "camera": scene.camera.name if scene.camera else None,
    "lights": lights,
    "skeletons": [{"name": o.name, "bones": len(o.data.bones)} for o in scene.objects if o.type == "ARMATURE"],
    "animations": [{"name": a.name, "seconds": (a.frame_range[1] - a.frame_range[0]) / fps} for a in bpy.data.actions],
    "others": others,
    "hidden_meshes": hidden,
    "instances": copies,
    "instanced_triangles": instanced,
    "missing_libraries": [l.filepath for l in bpy.data.libraries if not os.path.exists(bpy.path.abspath(l.filepath))],
}

found = bool(objects) and low[0] < 1e29
json.dump({
    "holds": holds,
    "blender": bpy.app.version_string,
    "unit_scale": unit,
    "objects": objects,
    "uv_together": None if unmeasured or len(objects) < 2 else shared(together),
    "size": [(high[i] - low[i]) * unit if found else 0.0 for i in range(3)],
    "low": [low[i] * unit if found else 0.0 for i in range(3)],
    "triangles": sum(o["triangles"] for o in objects),
    "vertices": sum(o["vertices"] for o in objects),
}, open(out, "w"))
