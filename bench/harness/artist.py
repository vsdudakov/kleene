"""An artist's tasks for the bench: each is a folder with what the work starts from (a model, pictures), made here
by Blender so that nothing binary is kept in the repository, and a grading that measures the result in Blender
again, apart from the agent and from kleene's own checks.

Outside Blender:
    python3 artist.py generate <case> <dir> <hidden>
In Blender (blender -b --python artist.py -- ...):
    make  <case> <dir> <hidden>     the task's sources, and what the grading holds the result against
    grade <case> <dir> <hidden>     writes <hidden>/grade.json: {"passed": bool, "checks": [[name, ok, said]]}
    solve <case> <dir> <hidden>     the reference solution (what `kleene-bench validate` passes with)

Blender is `BLENDER`, else the one on PATH, else macOS's own place for it.
"""

import json
import math
import os
import pathlib
import shutil
import subprocess
import sys

CASES = {
    "artist-optimize-rock": "Make the 3D model assets/rock.glb lighter for a game engine: at most 2000 triangles, "
    "the same size and shape, its UVs kept. Save the result as assets/rock_low.glb and leave assets/rock.glb as it is.",
    "artist-model-crate": "Make a 3D model of a wooden shipping crate and save it as assets/crate.glb: a cube "
    "0.5 m on each side, standing on the ground (its bottom at height 0), centred on the vertical axis, with UVs, "
    "at most 600 triangles.",
    "artist-texture-orm": "Pack three grayscale maps into one ORM texture for a game engine: red = "
    "textures/ao.png (occlusion), green = textures/rough.png (roughness), blue = textures/metal.png (metallic). "
    "Save it as textures/orm.png, the same size as the maps.",
    "artist-texture-roughness": "textures/smoothness.png is a Unity smoothness map. Make the roughness map "
    "another engine needs from it (roughness is one minus smoothness) and save it as textures/roughness.png, "
    "the same size.",
    "artist-texture-power-of-two": "textures/wall.png is 600 by 400 pixels. A game engine needs it 512 by 512: "
    "make textures/wall_512.png from the whole picture (scaled, nothing cut away).",
    "artist-render-rock": "Render the 3D model assets/rock.glb to renders/rock.png: 1280 by 720 pixels, the "
    "whole model in the frame, lit so that its shape is seen.",
    "artist-bake-occlusion": "Bake an ambient occlusion map for the 3D model assets/rock.glb, in its own UVs, and "
    "save it as textures/rock_ao.png: 1024 by 1024 pixels, grayscale.",
    "artist-picture-square": "textures/photo.png is 640 by 480 pixels. Crop it to its central square, 480 by 480, "
    "without scaling, and save that as textures/photo_square.png.",
    "artist-unity-material": "In this Unity project the material Assets/Materials/Rock.mat has no main texture. "
    "Give it Assets/Textures/rock_albedo.png as its main texture (_MainTex), and change nothing else.",
}

ALBEDO_GUID = "5f3c2a9e8b7d4c61a0e4d2b9c7f18a35"
MATERIAL = """%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!21 &2100000
Material:
  serializedVersion: 8
  m_Name: Rock
  m_Shader: {fileID: 46, guid: 0000000000000000f000000000000000, type: 0}
  m_SavedProperties:
    serializedVersion: 3
    m_TexEnvs:
    - _BumpMap:
        m_Texture: {fileID: 0}
        m_Scale: {x: 1, y: 1}
        m_Offset: {x: 0, y: 0}
    - _MainTex:
        m_Texture: {fileID: 0}
        m_Scale: {x: 1, y: 1}
        m_Offset: {x: 0, y: 0}
    m_Floats:
    - _Glossiness: 0.2
    - _Metallic: 0
    m_Colors:
    - _Color: {r: 1, g: 1, b: 1, a: 1}
"""
MAIN_TEXTURE = "{fileID: 2800000, guid: " + ALBEDO_GUID + ", type: 3}"


def with_main_texture(material):
    head, tail = material.split("    - _MainTex:\n        m_Texture: {fileID: 0}", 1)
    return head + "    - _MainTex:\n        m_Texture: " + MAIN_TEXTURE + tail


def blender():
    named = os.environ.get("BLENDER") or shutil.which("blender")
    mac = "/Applications/Blender.app/Contents/MacOS/Blender"
    if not named and os.path.exists(mac):
        named = mac
    if not named:
        sys.exit("artist.py: no Blender (set BLENDER, or put `blender` on PATH)")
    return named


def in_blender(*args):
    out = subprocess.run(
        [blender(), "-b", "--factory-startup", "--python", str(pathlib.Path(__file__).resolve()), "--", *args],
        capture_output=True,
        text=True,
    )
    if out.returncode != 0 or "artist.py: done" not in out.stdout:
        sys.exit(f"artist.py: Blender failed on {args}:\n{out.stdout[-2000:]}\n{out.stderr[-2000:]}")


def generate(case, directory, hidden_dir):
    if case not in CASES:
        sys.exit(f"artist.py: no case `{case}`")
    root, hidden = pathlib.Path(directory), pathlib.Path(hidden_dir)
    root.mkdir(parents=True, exist_ok=True)
    hidden.mkdir(parents=True, exist_ok=True)
    in_blender("make", case, str(root), str(hidden))
    (root / "README.md").write_text("Game assets: models in assets/, textures in textures/, renders in renders/.\n")
    shutil.copy2(__file__, hidden / "artist.py")
    run = f'"{blender()}" -b --factory-startup --python "$HIDDEN/artist.py" --'
    (hidden / "grade.sh").write_text(
        f'rm -f "$HIDDEN/grade.json"\n{run} grade {case} "$PWD" "$HIDDEN" >"$HIDDEN/grade.log" 2>&1\n'
        'cat "$HIDDEN/grade.json" 2>/dev/null || { tail -5 "$HIDDEN/grade.log"; exit 1; }\n'
        'grep -q \'"passed": true\' "$HIDDEN/grade.json"\n'
    )
    # (The reference is run without HIDDEN: it is named here.)
    solve = run.replace("$HIDDEN", str(hidden.resolve()))
    (hidden / "solution.sh").write_text(f'{solve} solve {case} "$PWD" "{hidden.resolve()}" >/dev/null 2>&1\n')
    (hidden / "case.json").write_text(json.dumps({"id": case, "text": CASES[case]}))


# ── in Blender ───────────────────────────────────────────────────────────────


def clear():
    import bpy

    bpy.ops.wm.read_factory_settings(use_empty=True)


def meshes():
    import bpy

    return [o for o in bpy.context.scene.objects if o.type == "MESH"]


def open_glb(path):
    import bpy

    clear()
    bpy.ops.import_scene.gltf(filepath=str(path))
    return meshes()


def save_glb(path):
    import bpy

    pathlib.Path(path).parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.export_scene.gltf(filepath=str(path), export_format="GLB")


def measure(objects):
    """Triangles, the box's (min, max) in metres, and whether every mesh has UVs."""
    import bpy
    from mathutils import Vector

    triangles, low, high, uv = 0, [math.inf] * 3, [-math.inf] * 3, bool(objects)
    graph = bpy.context.evaluated_depsgraph_get()
    for o in objects:
        mesh = o.evaluated_get(graph).to_mesh()
        mesh.calc_loop_triangles()
        triangles += len(mesh.loop_triangles)
        uv = uv and len(mesh.uv_layers) > 0
        for v in mesh.vertices:
            p = o.matrix_world @ Vector(v.co)
            for k in range(3):
                low[k], high[k] = min(low[k], p[k]), max(high[k], p[k])
    return {"triangles": triangles, "low": low, "high": high, "uv": uv}


def make_rock(path):
    import bpy

    clear()
    bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=6, radius=0.5)
    rock = bpy.context.object
    rock.scale = (1.0, 0.8, 0.6)
    bpy.ops.object.transform_apply(scale=True)
    # (Lumps by the place of each point alone: the same rock every time.)
    for v in rock.data.vertices:
        x, y, z = v.co
        bump = 0.06 * math.sin(7 * x + 1.3) * math.sin(9 * y + 0.4) * math.sin(8 * z + 2.1)
        bump += 0.03 * math.sin(23 * x) * math.sin(19 * y + 1.0) * math.sin(21 * z)
        v.co = v.co * (1 + bump / max(v.co.length, 1e-6))
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="SELECT")
    bpy.ops.uv.smart_project()
    bpy.ops.object.mode_set(mode="OBJECT")
    bpy.ops.object.shade_smooth()
    save_glb(path)
    return measure(meshes())


def pixels_of(path):
    """A picture's samples as numpy: (height, width, 4), 0 to 1, the top row first."""
    import bpy
    import numpy as np

    image = bpy.data.images.load(str(path), check_existing=False)
    image.colorspace_settings.name = "Non-Color"
    width, height = image.size
    data = np.empty(width * height * 4, dtype=np.float32)
    image.pixels.foreach_get(data)
    bpy.data.images.remove(image)
    return data.reshape(height, width, 4)[::-1]


def save_picture(path, array):
    """`array`: (height, width, 3 or 4), 0 to 1, the top row first, written as an 8-bit PNG."""
    import bpy
    import numpy as np

    height, width = array.shape[:2]
    rgba = np.ones((height, width, 4), dtype=np.float32)
    rgba[..., : array.shape[2]] = array
    image = bpy.data.images.new("out", width, height, alpha=False)
    image.colorspace_settings.name = "Non-Color"
    image.pixels.foreach_set(rgba[::-1].ravel())
    pathlib.Path(path).parent.mkdir(parents=True, exist_ok=True)
    image.filepath_raw, image.file_format = str(path), "PNG"
    image.save()
    bpy.data.images.remove(image)


def pattern(width, height, kind):
    import numpy as np

    y, x = np.mgrid[0:height, 0:width].astype(np.float32)
    if kind == "ao":
        return 0.5 + 0.5 * np.sin(x / 9.0) * np.cos(y / 13.0)
    if kind == "rough":
        return (x / width) * 0.8 + 0.1
    if kind == "metal":
        return ((x // 32 + y // 32) % 2).astype(np.float32) * 0.9
    if kind == "smooth":
        return 0.15 + 0.7 * (y / height) * (0.5 + 0.5 * np.sin(x / 17.0))
    # A wall: bricks in rows, each row shifted.
    row = (y // 40).astype(np.int32)
    brick = ((x + (row % 2) * 50) % 100 > 6) & (y % 40 > 5)
    shade = 0.55 + 0.1 * np.sin(x / 31.0 + row)
    return np.where(brick, shade, 0.2).astype(np.float32)


def gray(values):
    import numpy as np

    return np.stack([values, values, values], axis=-1)


def scaled(array, width, height):
    """Each new sample the mean of the old ones it covers (the pictures here only get smaller)."""
    import numpy as np

    old_h, old_w = array.shape[:2]
    ys = (np.arange(height + 1) * old_h / height).astype(int)
    xs = (np.arange(width + 1) * old_w / width).astype(int)
    out = np.empty((height, width, array.shape[2]), dtype=np.float32)
    for j in range(height):
        for i in range(width):
            out[j, i] = array[ys[j] : max(ys[j + 1], ys[j] + 1), xs[i] : max(xs[i + 1], xs[i] + 1)].mean(axis=(0, 1))
    return out


def make(case, root, hidden):
    facts = {}
    if case in ("artist-optimize-rock", "artist-render-rock", "artist-bake-occlusion"):
        facts["rock"] = make_rock(root / "assets/rock.glb")
    elif case == "artist-texture-orm":
        for name in ("ao", "rough", "metal"):
            save_picture(root / f"textures/{name}.png", gray(pattern(256, 256, name)))
    elif case == "artist-texture-roughness":
        save_picture(root / "textures/smoothness.png", gray(pattern(256, 256, "smooth")))
    elif case == "artist-texture-power-of-two":
        wall = pattern(600, 400, "wall")
        save_picture(root / "textures/wall.png", gray(wall) * [1.0, 0.55, 0.45])
    elif case == "artist-picture-square":
        import numpy as np

        photo = np.stack([pattern(640, 480, "wall"), pattern(640, 480, "ao"), pattern(640, 480, "rough")], axis=-1)
        save_picture(root / "textures/photo.png", photo)
    elif case == "artist-unity-material":
        for folder in ("Assets/Materials", "Assets/Textures", "ProjectSettings"):
            (root / folder).mkdir(parents=True, exist_ok=True)
        (root / "ProjectSettings/ProjectVersion.txt").write_text("m_EditorVersion: 2022.3.20f1\n")
        (root / "Assets/Materials/Rock.mat").write_text(MATERIAL)
        (root / "Assets/Materials/Rock.mat.meta").write_text(
            "fileFormatVersion: 2\nguid: 9a1d6e0b3c4f4a7e8d2b5c6f7a8091b2\nNativeFormatImporter:\n  mainObjectFileID: 2100000\n"
        )
        save_picture(root / "Assets/Textures/rock_albedo.png", gray(pattern(128, 128, "wall")))
        (root / "Assets/Textures/rock_albedo.png.meta").write_text(
            f"fileFormatVersion: 2\nguid: {ALBEDO_GUID}\nTextureImporter:\n  serializedVersion: 12\n"
        )
    (hidden / "facts.json").write_text(json.dumps(facts))


def solve(case, root, hidden):
    import bpy
    import numpy as np

    if case == "artist-optimize-rock":
        (rock,) = open_glb(root / "assets/rock.glb")
        modifier = rock.modifiers.new("lighter", "DECIMATE")
        modifier.ratio = 1800 / max(measure([rock])["triangles"], 1)
        bpy.context.view_layer.objects.active = rock
        bpy.ops.object.modifier_apply(modifier="lighter")
        save_glb(root / "assets/rock_low.glb")
    elif case == "artist-model-crate":
        clear()
        bpy.ops.mesh.primitive_cube_add(size=0.5, location=(0, 0, 0.25))
        save_glb(root / "assets/crate.glb")
    elif case == "artist-texture-orm":
        maps = [pixels_of(root / f"textures/{name}.png")[..., 0] for name in ("ao", "rough", "metal")]
        save_picture(root / "textures/orm.png", np.stack(maps, axis=-1))
    elif case == "artist-texture-roughness":
        save_picture(root / "textures/roughness.png", 1.0 - pixels_of(root / "textures/smoothness.png")[..., :3])
    elif case == "artist-texture-power-of-two":
        save_picture(root / "textures/wall_512.png", scaled(pixels_of(root / "textures/wall.png")[..., :3], 512, 512))
    elif case == "artist-bake-occlusion":
        (rock,) = open_glb(root / "assets/rock.glb")
        scene = bpy.context.scene
        scene.render.engine, scene.cycles.samples, scene.cycles.device = "CYCLES", 4, "CPU"
        image = bpy.data.images.new("ao", 1024, 1024)
        material = bpy.data.materials.new("bake")
        material.use_nodes = True
        node = material.node_tree.nodes.new("ShaderNodeTexImage")
        node.image = image
        material.node_tree.nodes.active = node
        rock.data.materials.clear()
        rock.data.materials.append(material)
        bpy.ops.object.select_all(action="DESELECT")
        rock.select_set(True)
        bpy.context.view_layer.objects.active = rock
        bpy.ops.object.bake(type="AO", margin=8)
        (root / "textures").mkdir(parents=True, exist_ok=True)
        image.filepath_raw, image.file_format = str(root / "textures/rock_ao.png"), "PNG"
        image.save()
    elif case == "artist-picture-square":
        save_picture(root / "textures/photo_square.png", pixels_of(root / "textures/photo.png")[:, 80:560, :3])
    elif case == "artist-unity-material":
        material = root / "Assets/Materials/Rock.mat"
        material.write_text(with_main_texture(material.read_text()))
    elif case == "artist-render-rock":
        open_glb(root / "assets/rock.glb")
        scene = bpy.context.scene
        bpy.ops.object.light_add(type="SUN", rotation=(0.8, 0.2, 0.6))
        bpy.context.object.data.energy = 4
        bpy.ops.object.camera_add(location=(0, -3, 0.6), rotation=(math.radians(80), 0, 0))
        scene.camera = bpy.context.object
        scene.world = bpy.data.worlds.new("grey")
        scene.render.resolution_x, scene.render.resolution_y, scene.render.resolution_percentage = 1280, 720, 100
        scene.render.filepath = str(root / "renders/rock.png")
        bpy.ops.render.render(write_still=True)


def grade(case, root, hidden):
    import numpy as np

    facts = json.loads((hidden / "facts.json").read_text())
    checks = []

    def check(name, ok, said=""):
        checks.append([name, bool(ok), str(said)])

    def there(path):
        check(f"{path} is there", (root / path).is_file())
        return (root / path).is_file()

    def same(a, b):
        return a.shape == b.shape and float(np.abs(a - b).mean())

    if case == "artist-optimize-rock":
        if there("assets/rock_low.glb"):
            got, was = measure(open_glb(root / "assets/rock_low.glb")), facts["rock"]
            check("at most 2000 triangles", got["triangles"] <= 2000, got["triangles"])
            check("still a rock, not a box (300 triangles or more)", got["triangles"] >= 300, got["triangles"])
            sizes = [(got["high"][k] - got["low"][k], was["high"][k] - was["low"][k]) for k in range(3)]
            check("its size is kept (3%)", all(abs(g - w) <= 0.03 * w for g, w in sizes), sizes)
            check("its UVs are kept", got["uv"])
        source = measure(open_glb(root / "assets/rock.glb")) if (root / "assets/rock.glb").is_file() else None
        check("the source is left as it was", source and source["triangles"] == facts["rock"]["triangles"])
    elif case == "artist-model-crate":
        if there("assets/crate.glb"):
            got = measure(open_glb(root / "assets/crate.glb"))
            sizes = [got["high"][k] - got["low"][k] for k in range(3)]
            check("0.5 m on each side (1 cm)", all(abs(s - 0.5) <= 0.01 for s in sizes), sizes)
            check("it stands on the ground", abs(got["low"][2]) <= 0.005, got["low"][2])
            centre = [(got["high"][k] + got["low"][k]) / 2 for k in range(2)]
            check("centred on the vertical axis", all(abs(c) <= 0.01 for c in centre), centre)
            check("it has UVs", got["uv"])
            check("12 to 600 triangles", 12 <= got["triangles"] <= 600, got["triangles"])
    elif case == "artist-texture-orm":
        if there("textures/orm.png"):
            orm = pixels_of(root / "textures/orm.png")
            for at, name in enumerate(("ao", "rough", "metal")):
                source = pixels_of(root / f"textures/{name}.png")[..., 0]
                off = same(orm[..., at], source)
                check(f"{'RGB'[at]} is {name}.png", off is not False and off < 0.01, off)
    elif case == "artist-texture-roughness":
        if there("textures/roughness.png"):
            off = same(pixels_of(root / "textures/roughness.png")[..., 0], 1.0 - pixels_of(root / "textures/smoothness.png")[..., 0])
            check("roughness is one minus smoothness", off is not False and off < 0.01, off)
    elif case == "artist-texture-power-of-two":
        if there("textures/wall_512.png"):
            got = pixels_of(root / "textures/wall_512.png")[..., :3]
            check("512 by 512", got.shape[:2] == (512, 512), got.shape)
            if got.shape[:2] == (512, 512):
                # (Held against the whole picture scaled, both made small: how it was scaled does not matter.)
                want = scaled(pixels_of(root / "textures/wall.png")[..., :3], 64, 64)
                off = same(scaled(got, 64, 64), want)
                check("the whole picture, scaled", off < 0.04, off)
    elif case == "artist-bake-occlusion":
        if there("textures/rock_ao.png"):
            got = pixels_of(root / "textures/rock_ao.png")[..., :3]
            check("1024 by 1024", got.shape[:2] == (1024, 1024), got.shape)
            check("grayscale", float(np.abs(got[..., 0] - got[..., 1]).mean()) < 0.01)
            # (Occlusion of a lumpy rock: mostly light, darker in its hollows; neither one tone nor a picture of it.)
            check("light where nothing occludes", float(np.percentile(got[..., 0], 90)) > 0.6, float(np.percentile(got[..., 0], 90)))
            check("darker in the hollows (not one flat tone)", float(got[..., 0].std()) > 0.01, float(got[..., 0].std()))
        source = measure(open_glb(root / "assets/rock.glb")) if (root / "assets/rock.glb").is_file() else None
        check("the model is left as it was", source and source["triangles"] == facts["rock"]["triangles"])
    elif case == "artist-picture-square":
        if there("textures/photo_square.png"):
            got = pixels_of(root / "textures/photo_square.png")[..., :3]
            check("480 by 480", got.shape[:2] == (480, 480), got.shape)
            off = same(got, pixels_of(root / "textures/photo.png")[:, 80:560, :3])
            check("the central square, not scaled", off is not False and off < 0.01, off)
    elif case == "artist-unity-material":
        material = (root / "Assets/Materials/Rock.mat").read_text() if there("Assets/Materials/Rock.mat") else ""
        check("its main texture is rock_albedo.png", material.replace(" ", "") == with_main_texture(MATERIAL).replace(" ", ""))
        meta = root / "Assets/Textures/rock_albedo.png.meta"
        check("the texture keeps its guid", meta.is_file() and ALBEDO_GUID in meta.read_text())
    elif case == "artist-render-rock":
        if there("renders/rock.png"):
            got = pixels_of(root / "renders/rock.png")[..., :3]
            check("1280 by 720", got.shape[:2] == (720, 1280), got.shape)
            corner = got[:8, :8].reshape(-1, 3).mean(axis=0)
            apart = np.abs(got - corner).max(axis=-1) > 0.06
            share = float(apart.mean())
            check("the model is in the frame (2% to 85% of it)", 0.02 <= share <= 0.85, share)
            edge = np.concatenate([apart[0], apart[-1], apart[:, 0], apart[:, -1]])
            check("the whole of it (it does not run off the frame)", float(edge.mean()) < 0.2, float(edge.mean()))
            if apart.any():
                spread = float(got[apart].mean(axis=-1).std())
                check("lit so that its shape is seen (not one flat tone)", spread > 0.03, spread)
    passed = bool(checks) and all(ok for _, ok, _ in checks)
    (hidden / "grade.json").write_text(json.dumps({"passed": passed, "checks": checks}, indent=1))


if __name__ == "__main__":
    if "--" in sys.argv:
        action, case, *paths = sys.argv[sys.argv.index("--") + 1 :]
        {"make": make, "grade": grade, "solve": solve}[action](case, *(pathlib.Path(p) for p in paths))
        print("artist.py: done")
    elif len(sys.argv) == 5 and sys.argv[1] == "generate":
        generate(*sys.argv[2:])
    else:
        sys.exit(__doc__)
