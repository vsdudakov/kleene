# How far the surface of a model lies from the surface of the one it was made from, written as JSON for kleene.
# blender -b --factory-startup --python-exit-code 1 --python apart.py -- <common dir> <model> <source> <out.json>
# Both as they lie in their files: a model moved or sized otherwise is far from its source everywhere, and that is
# said by the numbers.
import bpy, bmesh, sys, json, random
from mathutils.bvhtree import BVHTree

sys.path.insert(0, (sys.argv[sys.argv.index("--") + 1]))
import common

_, model, source, out = common.arguments()
common.open_model(model)
unit = bpy.context.scene.unit_settings.scale_length or 1.0
ours = common.meshes()
theirs = common.add_model(source)
depsgraph = bpy.context.evaluated_depsgraph_get()


def surface(objects):
    """The objects' surfaces as one, where they lie in the scene."""
    whole = bmesh.new()
    for obj in objects:
        shown = obj.evaluated_get(depsgraph)
        mesh = shown.to_mesh()
        mesh.transform(obj.matrix_world)
        whole.from_mesh(mesh)
        shown.to_mesh_clear()
    return whole


def far(points, tree):
    """From each of the points to the nearest of the surface: the mean, what 95 of 100 are within, and the most."""
    gaps = sorted(found[3] for found in (tree.find_nearest(p) for p in points) if found[0] is not None)
    if not gaps:
        return None
    return {"mean": sum(gaps) / len(gaps) * unit, "most_of": gaps[int(len(gaps) * 0.95) - 1] * unit, "most": gaps[-1] * unit}


def points(bm, most=30_000):
    """Points of a surface: its corners and the middles of its faces, no more than a model of any weight is
    measured by in a few seconds."""
    all_points = [v.co.copy() for v in bm.verts] + [f.calc_center_median() for f in bm.faces]
    random.seed(1)
    return all_points if len(all_points) <= most else random.sample(all_points, most)


mine, source_surface = surface(ours), surface(theirs)
if not mine.faces or not source_surface.faces:
    raise SystemExit("kleene: one of the two models has no surface")
json.dump({
    # (From the model to its source: where it stands off it. From the source to the model: what of the source it
    # has lost, a part taken away is far from everything left.)
    "from_model": far(points(mine), BVHTree.FromBMesh(source_surface)),
    "from_source": far(points(source_surface), BVHTree.FromBMesh(mine)),
}, open(out, "w"))
