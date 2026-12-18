# Shared by kleene's Blender scripts: opening any model file as the scene.
import bpy, sys, os


def arguments():
    return sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []


def _import(path, ext):
    if ext in (".glb", ".gltf"):
        bpy.ops.import_scene.gltf(filepath=path)
    elif ext == ".fbx":
        if hasattr(bpy.ops.wm, "fbx_import"):
            bpy.ops.wm.fbx_import(filepath=path)
        else:
            bpy.ops.import_scene.fbx(filepath=path)
    elif ext == ".obj":
        bpy.ops.wm.obj_import(filepath=path)
    elif ext == ".stl":
        bpy.ops.wm.stl_import(filepath=path)
    elif ext == ".ply":
        bpy.ops.wm.ply_import(filepath=path)
    elif ext in (".usd", ".usda", ".usdc", ".usdz"):
        bpy.ops.wm.usd_import(filepath=path)
    else:
        raise SystemExit("kleene: no importer for " + ext)


def open_model(path):
    """The file at `path` as the current scene: a .blend opened, anything else imported into an empty one."""
    ext = os.path.splitext(path)[1].lower()
    if ext == ".blend":
        bpy.ops.wm.open_mainfile(filepath=path)
        return
    bpy.ops.wm.read_factory_settings(use_empty=True)
    _import(path, ext)


def add_model(path):
    """The meshes of the file at `path` brought into the current scene beside what is there; returns them."""
    before = set(bpy.data.objects)
    ext = os.path.splitext(path)[1].lower()
    if ext == ".blend":
        with bpy.data.libraries.load(path) as (theirs, ours):
            ours.objects = list(theirs.objects)
        for obj in ours.objects:
            if obj is not None:
                bpy.context.scene.collection.objects.link(obj)
    else:
        _import(path, ext)
    return [o for o in bpy.data.objects if o not in before and o.type == "MESH"]


def save_model(path):
    """The current scene written as the file at `path`, by its extension."""
    ext = os.path.splitext(path)[1].lower()
    if ext == ".blend":
        bpy.ops.wm.save_as_mainfile(filepath=path)
    elif ext in (".glb", ".gltf"):
        bpy.ops.export_scene.gltf(filepath=path, export_format="GLB" if ext == ".glb" else "GLTF_SEPARATE")
    elif ext == ".fbx":
        bpy.ops.export_scene.fbx(filepath=path, path_mode="COPY", embed_textures=True)
    elif ext == ".obj":
        bpy.ops.wm.obj_export(filepath=path)
    elif ext == ".stl":
        bpy.ops.wm.stl_export(filepath=path)
    else:
        raise SystemExit("kleene: no exporter for " + ext)


def bounds(objects):
    """The lowest and highest corners of `objects` in the scene, or None when they have no extent."""
    from mathutils import Vector
    depsgraph = bpy.context.evaluated_depsgraph_get()
    low, high = Vector((1e30,) * 3), Vector((-1e30,) * 3)
    for obj in objects:
        for corner in obj.evaluated_get(depsgraph).bound_box:
            at = obj.matrix_world @ Vector(corner)
            for i in range(3):
                low[i] = min(low[i], at[i])
                high[i] = max(high[i], at[i])
    return None if low[0] > 1e29 else (low, high)


def fastest(scene):
    """Cycles on the computer's graphics card where it has one Cycles can use (Metal, OptiX, CUDA, HIP, oneAPI),
    else on its processor; which, as it is said to the person. (Started without the person's settings, Blender
    knows of no card until it is asked: a bake and a render ran on the processor alone.)"""
    scene.cycles.device = "CPU"
    if os.environ.get("KLEENE_BLENDER_CPU") == "1":
        return "CPU"
    try:
        cycles = bpy.context.preferences.addons["cycles"].preferences
    except Exception:
        return "CPU"
    for kind in ("METAL", "OPTIX", "CUDA", "HIP", "ONEAPI"):
        try:
            cycles.compute_device_type = kind
            cycles.get_devices()
        except Exception:
            continue
        cards = [d for d in cycles.devices if d.type == kind]
        if not cards:
            continue
        for device in cycles.devices:
            device.use = device.type == kind
        scene.cycles.device = "GPU"
        return cards[0].name
    return "CPU"


def meshes():
    return [o for o in bpy.context.scene.objects if o.type == "MESH" and not o.hide_render]
