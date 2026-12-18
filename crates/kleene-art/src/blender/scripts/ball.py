# A ball that wears a material made of the maps given, saved as a .blend for a render to look at them on.
# blender -b --factory-startup --python-exit-code 1 --python ball.py -- <common dir> <spec.json> <out.blend>
# The spec: {"base_color", "normal", "roughness", "metallic", "orm" (occlusion red, roughness green, metal blue),
#  "emission": paths or null, "repeat": how many times the maps go round it}
import bpy, sys, json

sys.path.insert(0, (sys.argv[sys.argv.index("--") + 1]))
import common

args = common.arguments()
spec = json.load(open(args[1]))
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.mesh.primitive_uv_sphere_add(segments=96, ring_count=48, radius=0.5, location=(0, 0, 0.5))
ball = bpy.context.object
bpy.ops.object.shade_smooth()
worn = bpy.data.materials.new("kleene_ball")
worn.use_nodes = True
nodes, links = worn.node_tree.nodes, worn.node_tree.links
shader = next(n for n in nodes if n.type == "BSDF_PRINCIPLED")
placed = nodes.new("ShaderNodeMapping")
placed.inputs["Scale"].default_value = (float(spec.get("repeat") or 2) * 2, float(spec.get("repeat") or 2), 1)
links.new(nodes.new("ShaderNodeTexCoord").outputs["UV"], placed.inputs["Vector"])


def picture(path, colour):
    node = nodes.new("ShaderNodeTexImage")
    node.image = bpy.data.images.load(path)
    if not colour:
        node.image.colorspace_settings.name = "Non-Color"
    links.new(placed.outputs["Vector"], node.inputs["Vector"])
    return node


if spec.get("base_color"):
    links.new(picture(spec["base_color"], True).outputs["Color"], shader.inputs["Base Color"])
if spec.get("normal"):
    bumps = nodes.new("ShaderNodeNormalMap")
    links.new(picture(spec["normal"], False).outputs["Color"], bumps.inputs["Color"])
    links.new(bumps.outputs["Normal"], shader.inputs["Normal"])
if spec.get("orm"):
    parts = nodes.new("ShaderNodeSeparateColor")
    links.new(picture(spec["orm"], False).outputs["Color"], parts.inputs["Color"])
    links.new(parts.outputs["Green"], shader.inputs["Roughness"])
    links.new(parts.outputs["Blue"], shader.inputs["Metallic"])
if spec.get("roughness"):
    links.new(picture(spec["roughness"], False).outputs["Color"], shader.inputs["Roughness"])
if spec.get("metallic"):
    links.new(picture(spec["metallic"], False).outputs["Color"], shader.inputs["Metallic"])
if spec.get("emission"):
    links.new(picture(spec["emission"], True).outputs["Color"], shader.inputs["Emission Color"])
    shader.inputs["Emission Strength"].default_value = 1.0
ball.data.materials.append(worn)
bpy.ops.file.pack_all()
bpy.ops.wm.save_as_mainfile(filepath=args[2])
