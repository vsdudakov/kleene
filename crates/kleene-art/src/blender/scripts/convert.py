# A model written in another format, with what an engine wants beside it made on the way.
# blender -b --factory-startup --python-exit-code 1 --python convert.py -- <common dir> <model> <spec.json>
# The spec: {"output": path, "lods": [0.5, 0.25] (the part of the triangles each lighter copy keeps),
#  "collision": bool (a convex hull for each object, named UCX_<object>_00 as Unreal and many importers read it),
#  "lightmap_uv": bool (a second UV set where nothing overlaps, for baked light), "apply_transforms": bool,
#  "triangulate": bool, "report": path}
import bpy, bmesh, sys, json

sys.path.insert(0, (sys.argv[sys.argv.index("--") + 1]))
import common

args = common.arguments()
spec = json.load(open(args[2]))
common.open_model(args[1])
objects = common.meshes()
if not objects:
    raise SystemExit("kleene: the file has no mesh to convert")
made = {"lods": [], "collision": [], "lightmap_uv": [], "applied": 0}


def only(obj):
    bpy.ops.object.select_all(action="DESELECT")
    # (One hidden in the viewport cannot be selected; how it renders and exports is not this.)
    obj.hide_viewport = False
    obj.hide_set(False)
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj


def triangles(obj):
    return sum(len(p.vertices) - 2 for p in obj.data.polygons)


if spec.get("apply_transforms"):
    for obj in objects:
        only(obj)
        if obj.data.users > 1:
            obj.data = obj.data.copy()
        bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)
        made["applied"] += 1
if spec.get("triangulate"):
    for obj in objects:
        whole = bmesh.new()
        whole.from_mesh(obj.data)
        bmesh.ops.triangulate(whole, faces=whole.faces[:])
        whole.to_mesh(obj.data)
        whole.free()
if spec.get("lightmap_uv"):
    for obj in objects:
        only(obj)
        if not obj.data.uv_layers:
            obj.data.uv_layers.new(name="UVMap")
        if obj.data.uv_layers.get("Lightmap") is None:
            obj.data.uv_layers.new(name="Lightmap")
        obj.data.uv_layers.active = obj.data.uv_layers["Lightmap"]
        bpy.ops.object.mode_set(mode="EDIT")
        bpy.ops.mesh.select_all(action="SELECT")
        bpy.ops.uv.smart_project(island_margin=0.02)
        bpy.ops.object.mode_set(mode="OBJECT")
        # (The first set stays the one a texture is read by.)
        # (Asked for again: a set added, or the edit, moves them all in memory.)
        obj.data.uv_layers.active = obj.data.uv_layers[0]
        obj.data.uv_layers[0].active_render = True
        made["lightmap_uv"].append(obj.name)
for obj in objects:
    name = obj.name
    ratios = [r for r in (spec.get("lods") or []) if 0 < r < 1]
    if ratios:
        obj.name = name + "_LOD0"
        made["lods"].append({"name": obj.name, "triangles": triangles(obj)})
    for level, ratio in enumerate(ratios, 1):
        lighter = obj.copy()
        lighter.data = obj.data.copy()
        lighter.name = "%s_LOD%d" % (name, level)
        bpy.context.scene.collection.objects.link(lighter)
        only(lighter)
        fewer = lighter.modifiers.new("kleene_lod", "DECIMATE")
        fewer.ratio = ratio
        bpy.ops.object.modifier_apply(modifier=fewer.name)
        made["lods"].append({"name": lighter.name, "triangles": triangles(lighter)})
    if spec.get("collision"):
        hull = bmesh.new()
        hull.from_mesh(obj.data)
        found = bmesh.ops.convex_hull(hull, input=hull.verts[:])
        bmesh.ops.delete(hull, geom=list(set(found["geom_unused"] + found["geom_interior"])), context="VERTS")
        shape = bpy.data.meshes.new("UCX_%s_00" % name)
        hull.to_mesh(shape)
        hull.free()
        around = bpy.data.objects.new("UCX_%s_00" % name, shape)
        around.matrix_world = obj.matrix_world
        bpy.context.scene.collection.objects.link(around)
        made["collision"].append({"name": around.name, "triangles": triangles(around)})
common.save_model(spec["output"])
json.dump(made, open(spec["report"], "w"))
