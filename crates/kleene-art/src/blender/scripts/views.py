# A model file seen from the sides an artist checks it from, one picture each.
# blender -b --factory-startup --python-exit-code 1 --python views.py -- <common dir> <model> <out dir> <pixels> <view>...
# Views: front (looking along +Y), back, right (looking along -X), left, top, bottom, corner (three quarters).
# Among them may stand how the model is shown: `wire` (its edges drawn on it), `clay` (one colour, no texture),
# `checker` (a grid of numbered squares through its unwrap: where they are stretched or of unlike size, so is the
# texture), `faces` (blue the side a face shows, red its back: a red face points in), `mask` (its outline alone);
# and `uv`, which is no view of it: the unwrap itself as a picture, uv.png.
import bpy, sys, os, math
from mathutils import Vector

sys.path.insert(0, (sys.argv[sys.argv.index("--") + 1]))
import common

args = common.arguments()
model, out, pixels, views = args[1], args[2], int(args[3]), args[4:]
common.open_model(model)
scene = bpy.context.scene
depsgraph = bpy.context.evaluated_depsgraph_get()

low, high = Vector((1e30,) * 3), Vector((-1e30,) * 3)
for obj in common.meshes():
    for corner in obj.evaluated_get(depsgraph).bound_box:
        at = obj.matrix_world @ Vector(corner)
        for i in range(3):
            low[i] = min(low[i], at[i])
            high[i] = max(high[i], at[i])
if low[0] > 1e29:
    raise SystemExit("kleene: the file has no mesh to show")
middle = (low + high) / 2
size = high - low
radius = max(size.length / 2, 1e-6)

scene.render.engine = "BLENDER_WORKBENCH"
scene.render.resolution_x = scene.render.resolution_y = pixels
scene.render.resolution_percentage = 100
scene.render.film_transparent = False
scene.render.image_settings.file_format = "PNG"
shading = scene.display.shading
shading.light = "STUDIO"
shading.color_type = "TEXTURE"
shading.show_cavity = True
shading.show_object_outline = True
scene.display.render_aa = "8"
world = bpy.data.worlds.new("kleene")
world.color = (0.22, 0.22, 0.24)
scene.world = world
scene.view_settings.view_transform = "Standard"
SHOWN = ("wire", "clay", "checker", "faces")
show = next((v for v in views if v in SHOWN), None)
unwrap = "uv" in views
views = [v for v in views if v not in SHOWN and v != "uv"]


def material(name, colour):
    made = bpy.data.materials.new(name)
    made.diffuse_color = colour
    return made


if show in ("clay", "wire"):
    shading.color_type = "SINGLE"
    shading.single_color = (0.62, 0.62, 0.64)
if show == "wire":
    # (Its edges as thin bars of ink, a copy laid on the model: the renderer without a window draws no overlay.)
    ink = material("kleene_wire", (0.02, 0.02, 0.02, 1.0))
    shading.color_type = "MATERIAL"
    clay = material("kleene_clay", (0.62, 0.62, 0.64, 1.0))
    for obj in common.meshes():
        obj.data.materials.clear()
        obj.data.materials.append(clay)
        lines = obj.copy()
        lines.data = obj.data.copy()
        scene.collection.objects.link(lines)
        lines.data.materials.clear()
        lines.data.materials.append(ink)
        bars = lines.modifiers.new("kleene_wire", "WIREFRAME")
        bars.thickness = radius * 0.004
        bars.use_relative_offset = False
        bars.use_replace = True
if show == "checker":
    grid = bpy.data.images.new("kleene_checker", 1024, 1024)
    grid.generated_type = "COLOR_GRID"
    squares = bpy.data.materials.new("kleene_checker")
    squares.use_nodes = True
    picture = squares.node_tree.nodes.new("ShaderNodeTexImage")
    picture.image = grid
    squares.node_tree.nodes.active = picture
    shader = next((n for n in squares.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
    if shader is not None:
        squares.node_tree.links.new(picture.outputs["Color"], shader.inputs["Base Color"])
    for obj in common.meshes():
        obj.data.materials.clear()
        obj.data.materials.append(squares)
if show == "faces":
    for name in ("BLENDER_EEVEE", "BLENDER_EEVEE_NEXT"):
        try:
            scene.render.engine = name
            break
        except TypeError:
            pass
    sides = bpy.data.materials.new("kleene_faces")
    sides.use_nodes = True
    sides.use_backface_culling = False
    nodes, links = sides.node_tree.nodes, sides.node_tree.links
    nodes.clear()
    seen_from = nodes.new("ShaderNodeNewGeometry")
    front, back = nodes.new("ShaderNodeEmission"), nodes.new("ShaderNodeEmission")
    front.inputs["Color"].default_value = (0.1, 0.3, 0.9, 1.0)
    back.inputs["Color"].default_value = (0.95, 0.1, 0.1, 1.0)
    either, shown_as = nodes.new("ShaderNodeMixShader"), nodes.new("ShaderNodeOutputMaterial")
    links.new(seen_from.outputs["Backfacing"], either.inputs["Fac"])
    links.new(front.outputs["Emission"], either.inputs[1])
    links.new(back.outputs["Emission"], either.inputs[2])
    links.new(either.outputs["Shader"], shown_as.inputs["Surface"])
    for obj in common.meshes():
        obj.data.materials.clear()
        obj.data.materials.append(sides)
if unwrap:
    # The unwrap of all its objects as one picture: where the islands lie in the square, and how much of it is empty.
    # (Its faces' corners are written out and kleene draws them: Blender's own drawing of an unwrap needs a window.)
    with_uv = [o for o in common.meshes() if o.data.uv_layers]
    if not with_uv:
        raise SystemExit("kleene: the model has no UVs to show")
    import json
    faces = []
    for obj in with_uv:
        corners = obj.data.uv_layers.active.data
        for polygon in obj.data.polygons:
            if len(faces) >= 300_000:
                break
            faces.append([[round(corners[i].uv.x, 5), round(corners[i].uv.y, 5)] for i in polygon.loop_indices])
    json.dump(faces, open(os.path.join(out, "uv.json"), "w"))

# The outline alone: the model white on black, with no light, texture or edge drawn.
if "mask" in views:
    views = [v for v in views if v != "mask"]
    shading.light = "FLAT"
    shading.color_type = "SINGLE"
    shading.single_color = (1, 1, 1)
    shading.show_cavity = False
    shading.show_object_outline = False
    shading.show_shadows = False
    world.color = (0, 0, 0)

# Where the camera stands (a direction from the middle), and whether it shows the model without perspective.
SIDES = {
    "front": ((0, -1, 0), True), "back": ((0, 1, 0), True),
    "right": ((1, 0, 0), True), "left": ((-1, 0, 0), True),
    "top": ((0, 0, 1), True), "bottom": ((0, 0, -1), True),
    "corner": ((1, -1, 0.7), False),
}
camera_data = bpy.data.cameras.new("kleene")
camera = bpy.data.objects.new("kleene", camera_data)
scene.collection.objects.link(camera)
scene.camera = camera
for view in views:
    direction, flat = SIDES[view]
    direction = Vector(direction).normalized()
    camera.location = middle + direction * radius * 4
    # (The camera looks along its -Z with its Y up; from above, the model's +Y is up in the picture.)
    if direction.z > 0.99:
        camera.rotation_euler = (0, 0, 0)
    elif direction.z < -0.99:
        camera.rotation_euler = (math.pi, 0, 0)
    else:
        camera.rotation_euler = (-direction).to_track_quat("-Z", "Y").to_euler()
    camera_data.clip_start = radius * 0.01
    camera_data.clip_end = radius * 20
    if flat:
        camera_data.type = "ORTHO"
        camera_data.ortho_scale = radius * 2.1
    else:
        camera_data.type = "PERSP"
        camera_data.lens = 50
        camera.location = middle + direction * radius * 3.4
    scene.render.filepath = os.path.join(out, view + ".png")
    # (Only the picture asked for is written: a file's own compositor may have an output of its own, to a file
    # anywhere, and looking at a model writes nothing else.)
    scene.render.use_compositing = False
    scene.render.use_sequencer = False
    bpy.ops.render.render(write_still=True)
