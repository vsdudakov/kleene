# Maps baked for a model: from a detailed model onto it, or from its own materials.
# blender -b --factory-startup --python-exit-code 1 --python bake.py -- <common dir> <low model> <spec.json>
# The spec: {"high": path or null, "maps": [...], "size": px, "prefix": path, "cage": scene units or null,
#  "margin": px, "samples": n, "apply": path or null, "report": path}
import bpy, sys, json, os

sys.path.insert(0, (sys.argv[sys.argv.index("--") + 1]))
import common

args = common.arguments()
spec = json.load(open(args[2]))
common.open_model(args[1])
scene = bpy.context.scene
low = common.meshes()
if not low:
    raise SystemExit("kleene: the model to bake onto has no mesh")
for obj in low:
    if not obj.data.uv_layers:
        raise SystemExit("kleene: %s has no UVs to bake into: unwrap it first" % obj.name)
# (Everything the detailed model brought with it, not its meshes alone: a .blend comes with its
# cameras, lights and empties, and they were left in the scene and saved into the result.)
high, brought = [], []
if spec.get("high"):
    before = set(bpy.data.objects)
    high = common.add_model(spec["high"])
    brought = [o for o in bpy.data.objects if o not in before]
    if not high:
        raise SystemExit("kleene: the detailed model has no mesh")

scene.render.engine = "CYCLES"
device = common.fastest(scene)
scene.cycles.samples = int(spec["samples"])
size = int(spec["size"])
cage = spec.get("cage")
if cage is None:
    found = common.bounds(low)
    cage = (found[1] - found[0]).length * 0.02 if found else 0.01

# What Cycles bakes for each map, and whether the picture is colour (sRGB) or numbers.
KINDS = {
    "normal": ("NORMAL", None, False),
    "base_color": ("DIFFUSE", {"COLOR"}, True),
    "ao": ("AO", None, False),
    "roughness": ("ROUGHNESS", None, False),
    "emission": ("EMIT", None, True),
    "metallic": ("EMIT", None, False),
}


def with_nodes(material):
    try:
        if not material.use_nodes:
            material.use_nodes = True
    except Exception:
        pass
    return material.node_tree


def materials_of(objects):
    found = []
    for obj in objects:
        for slot in obj.material_slots:
            if slot.material and slot.material not in found:
                found.append(slot.material)
    return found


for obj in low:
    if not materials_of([obj]):
        material = bpy.data.materials.new(obj.name + "_baked_onto")
        with_nodes(material)
        obj.data.materials.append(material)


def metal_as_light(materials):
    """Metalness is not something Cycles bakes: it is shown as light for the bake, and put back after."""
    undo = []
    for material in materials:
        tree = with_nodes(material)
        if tree is None:
            continue
        out = next((n for n in tree.nodes if n.type == "OUTPUT_MATERIAL" and n.is_active_output), None)
        if out is None:
            continue
        shader = next((n for n in tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
        light = tree.nodes.new("ShaderNodeEmission")
        metal = shader.inputs.get("Metallic") if shader else None
        if metal is not None and metal.is_linked:
            tree.links.new(metal.links[0].from_socket, light.inputs["Color"])
        else:
            value = metal.default_value if metal is not None else 0.0
            light.inputs["Color"].default_value = (value, value, value, 1.0)
        surface = out.inputs["Surface"]
        was = surface.links[0].from_socket if surface.is_linked else None
        tree.links.new(light.outputs[0], surface)
        undo.append((tree, out, was, light))
    return undo


def put_back(undo):
    for tree, out, was, light in undo:
        if was is not None:
            tree.links.new(was, out.inputs["Surface"])
        tree.nodes.remove(light)


onto, taken_from = [o.name for o in low], [o.name for o in high]
baked = {}
for name in spec["maps"]:
    if name not in KINDS:
        raise SystemExit("kleene: no map `%s`: %s" % (name, ", ".join(KINDS)))
    kind, passes, colour = KINDS[name]
    image = bpy.data.images.new("kleene_" + name, size, size, alpha=False, is_data=not colour)
    if name == "normal":
        image.generated_color = (0.5, 0.5, 1.0, 1.0)
    targets = []
    for material in materials_of(low):
        tree = with_nodes(material)
        node = tree.nodes.new("ShaderNodeTexImage")
        node.image = image
        tree.nodes.active = node
        targets.append((tree, node))
    undo = metal_as_light(materials_of(high or low)) if name == "metallic" else []
    for i, obj in enumerate(low):
        bpy.ops.object.select_all(action="DESELECT")
        for other in high:
            other.select_set(True)
        obj.select_set(True)
        bpy.context.view_layer.objects.active = obj
        how = dict(type=kind, use_clear=(i == 0), margin=int(spec["margin"]), use_selected_to_active=bool(high))
        if high:
            how["cage_extrusion"] = cage
        if passes:
            how["pass_filter"] = passes
        bpy.ops.object.bake(**how)
    put_back(undo)
    for tree, node in targets:
        tree.nodes.remove(node)
    path = "%s_%s.png" % (spec["prefix"], name)
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    image.filepath_raw = path
    image.file_format = "PNG"
    image.save()
    baked[name] = (path, image)

applied = None
if spec.get("apply"):
    material = bpy.data.materials.new("baked")
    tree = with_nodes(material)
    shader = next((n for n in tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
    if shader is None:
        shader = tree.nodes.new("ShaderNodeBsdfPrincipled")
        out = next((n for n in tree.nodes if n.type == "OUTPUT_MATERIAL"), None) or tree.nodes.new("ShaderNodeOutputMaterial")
        tree.links.new(shader.outputs[0], out.inputs["Surface"])
    INPUTS = {"base_color": "Base Color", "roughness": "Roughness", "metallic": "Metallic", "emission": "Emission Color"}
    for name, (path, image) in baked.items():
        if name == "ao":
            continue
        node = tree.nodes.new("ShaderNodeTexImage")
        node.image = image
        if name == "normal":
            bump = tree.nodes.new("ShaderNodeNormalMap")
            tree.links.new(node.outputs["Color"], bump.inputs["Color"])
            tree.links.new(bump.outputs["Normal"], shader.inputs["Normal"])
        elif INPUTS[name] in shader.inputs:
            tree.links.new(node.outputs["Color"], shader.inputs[INPUTS[name]])
            if name == "emission" and "Emission Strength" in shader.inputs:
                shader.inputs["Emission Strength"].default_value = 1.0
    for obj in low:
        obj.data.materials.clear()
        obj.data.materials.append(material)
    for obj in brought:
        bpy.data.objects.remove(obj, do_unlink=True)
    common.save_model(spec["apply"])
    applied = spec["apply"]

json.dump({
    "device": device,
    "maps": {name: path for name, (path, _) in baked.items()},
    "onto": onto,
    "from": taken_from,
    "cage": cage,
    "applied": applied,
}, open(spec["report"], "w"))
