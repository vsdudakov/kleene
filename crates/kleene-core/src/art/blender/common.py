# Shared by kleene's Blender scripts: opening any model file as the scene.
import bpy, sys, os


def arguments():
    return sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []


def open_model(path):
    """The file at `path` as the current scene: a .blend opened, anything else imported into an empty one."""
    ext = os.path.splitext(path)[1].lower()
    if ext == ".blend":
        bpy.ops.wm.open_mainfile(filepath=path)
        return
    bpy.ops.wm.read_factory_settings(use_empty=True)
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


def meshes():
    return [o for o in bpy.context.scene.objects if o.type == "MESH" and not o.hide_render]
