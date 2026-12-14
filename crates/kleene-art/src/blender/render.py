# A model or a scene rendered: a still, or a turn around it as a video.
# blender -b --factory-startup --python-exit-code 1 --python render.py -- <common dir> <model> <spec.json>
# The spec: {"output": path, "view": name or null (the scene's own camera, else a corner), "width", "height",
#  "engine": eevee|cycles|workbench, "samples", "light": scene|studio|sun|warm|night, "wireframe": bool,
#  "frames": 0 for a still or how many for a turn, "fps"}
import bpy, sys, json, os, math
from mathutils import Vector

sys.path.insert(0, (sys.argv[sys.argv.index("--") + 1]))
import common

args = common.arguments()
spec = json.load(open(args[2]))
common.open_model(args[1])
scene = bpy.context.scene
found = common.bounds(common.meshes())
if found is None:
    raise SystemExit("kleene: the file has no mesh to render")
low, high = found
middle, radius = (low + high) / 2, max((high - low).length / 2, 1e-6)

scene.render.resolution_x, scene.render.resolution_y = int(spec["width"]), int(spec["height"])
scene.render.resolution_percentage = 100
samples = int(spec["samples"])
if spec["engine"] == "cycles":
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = samples
    try:
        scene.cycles.use_denoising = True
    except Exception:
        pass
elif spec["engine"] == "workbench":
    scene.render.engine = "BLENDER_WORKBENCH"
    scene.display.shading.light = "STUDIO"
    scene.display.shading.color_type = "TEXTURE"
else:
    for name in ("BLENDER_EEVEE", "BLENDER_EEVEE_NEXT"):
        try:
            scene.render.engine = name
            break
        except TypeError:
            pass
    try:
        scene.eevee.taa_render_samples = samples
    except Exception:
        pass

# Light: the scene's own, or one of a few set up here. (sky colour, sky strength, sun colour, sun strength, sun height in degrees)
LIGHTS = {
    "studio": ((0.75, 0.75, 0.78), 0.35, (1.0, 1.0, 1.0), 4.0, 40),
    "sun": ((0.55, 0.72, 1.0), 0.4, (1.0, 0.96, 0.88), 5.0, 45),
    "warm": ((0.45, 0.3, 0.22), 0.6, (1.0, 0.68, 0.4), 4.5, 14),
    "night": ((0.02, 0.03, 0.07), 0.5, (0.55, 0.65, 1.0), 0.4, 40),
}
light = spec["light"]
own_lights = [o for o in scene.objects if o.type == "LIGHT"]
# (A model imported with no light of its own, as a .glb mostly is, gets the studio: Blender's grey world alone
# renders it in one flat tone. A .blend is a scene someone set up: its world, a sky or a picture, is kept.)
authored = args[1].lower().endswith(".blend")
if light == "scene" and not own_lights and not (authored and scene.world is not None):
    light = "studio"
if light != "scene":
    sky, sky_strength, sun_colour, sun_strength, sun_height = LIGHTS[light]
    world = bpy.data.worlds.new("kleene")
    try:
        world.use_nodes = True
    except Exception:
        pass
    back = world.node_tree.nodes.get("Background") if world.node_tree else None
    if back is not None:
        back.inputs[0].default_value = (*sky, 1.0)
        back.inputs[1].default_value = sky_strength
    world.color = sky
    scene.world = world
    for obj in own_lights:
        obj.hide_render = True
    sun_data = bpy.data.lights.new("kleene_sun", "SUN")
    sun_data.color, sun_data.energy = sun_colour, sun_strength
    sun = bpy.data.objects.new("kleene_sun", sun_data)
    # (From the side and above, not from behind the camera: a light along the view shows no shape. The sky is a
    # weak fill, so the side away from the sun is darker.)
    sun.rotation_euler = (math.radians(90 - sun_height), 0, math.radians(60))
    scene.collection.objects.link(sun)
    # (Blender's own view transform, AgX, gives a light grey model on a light sky little contrast.)
    try:
        scene.view_settings.view_transform = "Standard"
    except Exception:
        pass

if spec.get("wireframe"):
    ink = bpy.data.materials.new("kleene_wire")
    ink.diffuse_color = (0.02, 0.02, 0.02, 1.0)
    try:
        ink.use_nodes = True
        shader = next((n for n in ink.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
        if shader is not None:
            shader.inputs["Base Color"].default_value = (0.02, 0.02, 0.02, 1.0)
    except Exception:
        pass
    for obj in common.meshes():
        if not obj.data.materials:
            obj.data.materials.append(bpy.data.materials.new("kleene_plain"))
        obj.data.materials.append(ink)
        wire = obj.modifiers.new("kleene_wire", "WIREFRAME")
        wire.use_replace = False
        wire.thickness = radius * 0.004
        wire.material_offset = len(obj.data.materials) - 1

SIDES = {
    "front": ((0, -1, 0), True), "back": ((0, 1, 0), True),
    "right": ((1, 0, 0), True), "left": ((-1, 0, 0), True),
    "top": ((0, 0, 1), True), "bottom": ((0, 0, -1), True),
    "corner": ((1, -1, 0.7), False),
}
frames = int(spec.get("frames") or 0)
view = spec.get("view")
if view is None and (scene.camera is None or frames):
    view = "corner"
aspect = scene.render.resolution_x / scene.render.resolution_y
if view is not None:
    if view not in SIDES:
        raise SystemExit("kleene: no view `%s`: %s" % (view, ", ".join(SIDES)))
    direction, flat = SIDES[view]
    direction = Vector(direction).normalized()
    data = bpy.data.cameras.new("kleene")
    camera = bpy.data.objects.new("kleene", data)
    scene.collection.objects.link(camera)
    scene.camera = camera
    # (The lens and the flat view's scale are both of the picture's longer side, whichever it is, so
    # the shorter side sees less by the aspect: step back, or widen, by that. Stepping back for a
    # tall picture only cut a tall model off above and below in a 1920x1080 one.)
    back = max(aspect, 1.0 / aspect)
    if direction.z > 0.99:
        camera.rotation_euler = (0, 0, 0)
    elif direction.z < -0.99:
        camera.rotation_euler = (math.pi, 0, 0)
    else:
        camera.rotation_euler = (-direction).to_track_quat("-Z", "Y").to_euler()
    data.clip_start, data.clip_end = radius * 0.01, radius * 40
    if flat:
        data.type = "ORTHO"
        data.ortho_scale = radius * 2.1 * back
        camera.location = middle + direction * radius * 4
    else:
        data.lens = 50
        camera.location = middle + direction * radius * 3.4 * back

output = spec["output"]
os.makedirs(os.path.dirname(output) or ".", exist_ok=True)
scene.render.use_file_extension = False
scene.render.filepath = output
settings = scene.render.image_settings
if frames:
    # The camera goes once around the model's middle, level, over the frames.
    pivot = bpy.data.objects.new("kleene_turn", None)
    pivot.location = middle
    scene.collection.objects.link(pivot)
    bpy.context.view_layer.update()
    camera = scene.camera
    world_matrix = camera.matrix_world.copy()
    camera.parent = pivot
    camera.matrix_parent_inverse = pivot.matrix_world.inverted()
    camera.matrix_world = world_matrix
    scene.frame_start, scene.frame_end = 1, frames
    scene.render.fps = int(spec.get("fps") or 24)

    def turn(scene, *_):
        pivot.rotation_euler = (0, 0, 2 * math.pi * (scene.frame_current - 1) / frames)

    bpy.app.handlers.frame_change_pre.append(turn)
    try:
        settings.media_type = "VIDEO"
    except Exception:
        pass
    try:
        settings.file_format = "FFMPEG"
    except Exception:
        pass
    scene.render.ffmpeg.format = "MPEG4"
    scene.render.ffmpeg.codec = "H264"
    scene.render.ffmpeg.constant_rate_factor = "MEDIUM"
    bpy.ops.render.render(animation=True)
else:
    settings.file_format = "JPEG" if output.lower().endswith((".jpg", ".jpeg")) else "PNG"
    if spec.get("transparent") and settings.file_format == "PNG":
        # (The model alone: what is not the model is see-through, and the PNG keeps it.)
        scene.render.film_transparent = True
        settings.color_mode = "RGBA"
    bpy.ops.render.render(write_still=True)
if not os.path.isfile(output):
    raise SystemExit("kleene: Blender rendered, and the file is not there")
