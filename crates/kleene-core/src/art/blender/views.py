# A model file seen from the sides an artist checks it from, one picture each.
# blender -b --factory-startup --python-exit-code 1 --python views.py -- <common dir> <model> <out dir> <pixels> <view>...
# Views: front (looking along +Y), back, right (looking along -X), left, top, bottom, corner (three quarters).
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
    bpy.ops.render.render(write_still=True)
