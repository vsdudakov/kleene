"""The corners of an artist's work: requests as a person types them to someone who does the art (short, often in
Russian, sizes in centimetres, file names with spaces or Cyrillic, a folder of files at once), each made so that
kleene doing less than asked, misreading, crashing or damaging what it was given shows in the files it leaves.

Everything is made here, deterministically, without anything binary kept in the repository: meshes are written as
glTF binaries and OBJ by this script, pictures as PNG with zlib (a JPEG is converted from a PNG with `sips`, else
Blender). The grading reads the files the same way (the PNG and glTF parsers below), apart from kleene's own
measures; Blender is used only where a file cannot be read here (FBX, a JPEG's pixels through `sips` or Blender)
and for the references of a render and a bake.

    python3 art_corners.py generate <case> <dir> <hidden>
    python3 art_corners.py grade <case> <dir> <hidden>       prints the checks; exit 0 when all hold
                                                             (kleene's answer is read from $ANSWER_FILE)
In Blender (blender -b --factory-startup --python art_corners.py -- ...):
    solve <case> <dir> <hidden>                              the reference for a render or a bake
    measure <model>                                          a model's facts as JSON (FBX, .blend)

Blender is `BLENDER`, else `blender` on PATH, else macOS's place for it, as harness/artist.py finds it.
"""

import hashlib
import json
import math
import os
import pathlib
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib

HERE = pathlib.Path(__file__).resolve()
MODELS = {".glb", ".gltf", ".fbx", ".obj", ".blend", ".stl", ".ply", ".usd", ".usdz", ".usdc", ".dae", ".3ds"}
PICTURES = {".png", ".jpg", ".jpeg", ".webp", ".tga", ".bmp", ".tif", ".tiff", ".exr", ".hdr"}
VIDEOS = {".mp4", ".mov", ".gif", ".webm", ".avi", ".mkv"}


# ── Blender, where it is needed ──────────────────────────────────────────────


def blender():
    named = os.environ.get("BLENDER") or shutil.which("blender")
    mac = "/Applications/Blender.app/Contents/MacOS/Blender"
    if not named and os.path.exists(mac):
        named = mac
    if not named:
        sys.exit("art_corners.py: no Blender (set BLENDER, or put `blender` on PATH)")
    return named


def in_blender(*args, timeout=300):
    out = subprocess.run(
        [blender(), "-b", "--factory-startup", "--python", str(HERE), "--", *map(str, args)],
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    if out.returncode != 0 or "art_corners.py: done" not in out.stdout:
        raise RuntimeError(f"Blender failed on {args}:\n{out.stdout[-1500:]}\n{out.stderr[-1500:]}")
    return out.stdout


def convert(src, dst, fmt):
    """A picture converted to `fmt` (png or jpeg) by sips, else by Blender."""
    dst = pathlib.Path(dst)
    dst.parent.mkdir(parents=True, exist_ok=True)
    if shutil.which("sips"):
        options = ["-s", "formatOptions", "90"] if fmt == "jpeg" else []
        out = subprocess.run(
            ["sips", "-s", "format", fmt, *options, str(src), "--out", str(dst)], capture_output=True, text=True
        )
        if out.returncode == 0 and dst.is_file():
            return
    in_blender("convert", src, dst, fmt.upper())


# ── PNG ──────────────────────────────────────────────────────────────────────


class Picture:
    """8-bit RGBA, the top row first; `alpha` when the file has a transparency channel."""

    def __init__(self, width, height, rgba, alpha):
        self.width, self.height, self.rgba, self.alpha = width, height, rgba, alpha

    def px(self, x, y):
        i = (y * self.width + x) * 4
        return tuple(self.rgba[i : i + 4])

    def box(self, x0, y0, x1, y1, tw, th):
        """The mean RGBA (0 to 1) of each of tw x th cells of the part (x0, y0)-(x1, y1)."""
        xs = [x0 + (x1 - x0) * i // tw for i in range(tw + 1)]
        ys = [y0 + (y1 - y0) * j // th for j in range(th + 1)]
        out = []
        w4, data = self.width * 4, self.rgba
        for j in range(th):
            sums = [[0, 0, 0, 0] for _ in range(tw)]
            rows = range(ys[j], max(ys[j + 1], ys[j] + 1))
            for y in rows:
                base = y * w4
                for i in range(tw):
                    a, b = xs[i], max(xs[i + 1], xs[i] + 1)
                    cell = sums[i]
                    for c in range(4):
                        cell[c] += sum(data[base + a * 4 + c : base + b * 4 : 4])
            for i in range(tw):
                n = len(rows) * (max(xs[i + 1], xs[i] + 1) - xs[i]) * 255.0
                out.append([s / n for s in sums[i]])
        return out

    def thumb(self, tw, th):
        return self.box(0, 0, self.width, self.height, tw, th)


def png_bytes(width, height, rows, channels):
    """`rows`: one bytes object per row, `channels` samples a pixel (1, 3 or 4)."""
    kind = {1: 0, 2: 4, 3: 2, 4: 6}[channels]
    raw = b"".join(b"\x00" + bytes(r) for r in rows)

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, kind, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 6))
        + chunk(b"IEND", b"")
    )


def write_png(path, width, height, rows, channels):
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(png_bytes(width, height, rows, channels))


def picture_of(width, height, rows, channels):
    """The same rows as a Picture (for the thumbnails the grading holds results against)."""
    rgba = bytearray(width * height * 4)
    for y, row in enumerate(rows):
        base = y * width * 4
        for c in range(4):
            if c < 3:
                src = row[c::channels] if channels >= 3 else row[0::channels]
            else:
                src = row[3::4] if channels == 4 else bytes([255]) * width
            rgba[base + c : base + width * 4 : 4] = src
    return Picture(width, height, rgba, channels == 4)


def read_png(path):
    data = pathlib.Path(path).read_bytes()
    if not data.startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError("not a PNG file (its first bytes are not PNG's)")
    at, idat, palette, trns = 8, [], None, None
    while at < len(data):
        (length,) = struct.unpack(">I", data[at : at + 4])
        tag, body = data[at + 4 : at + 8], data[at + 8 : at + 8 + length]
        at += 12 + length
        if tag == b"IHDR":
            width, height, depth, kind, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif tag == b"PLTE":
            palette = body
        elif tag == b"tRNS":
            trns = body
        elif tag == b"IDAT":
            idat.append(body)
        elif tag == b"IEND":
            break
    if interlace:
        raise ValueError("an interlaced PNG (the grading reads only non-interlaced ones)")
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[kind]
    bits = channels * depth
    stride, bpp = (width * bits + 7) // 8, max(1, bits // 8)
    raw = zlib.decompress(b"".join(idat))
    prev = bytearray(stride)
    rows = []
    for y in range(height):
        f = raw[y * (stride + 1)]
        row = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        if f == 1:
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 255
        elif f == 2:
            row = bytearray((a + b) & 255 for a, b in zip(row, prev))
        elif f == 3:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + prev[i]) >> 1)) & 255
        elif f == 4:
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                row[i] = (row[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(row)
        prev = row
    rgba = bytearray(width * height * 4)
    for y, row in enumerate(rows):
        if depth == 16:
            row = row[0::2]
        elif depth < 8:
            mask, per = (1 << depth) - 1, 8 // depth
            row = bytearray(
                (row[x // per] >> (8 - depth * (x % per + 1))) & mask for x in range(width * channels)
            )
            if kind == 0:
                row = bytearray(v * 255 // mask for v in row)
        base, end = y * width * 4, (y + 1) * width * 4
        if kind == 3:
            for x in range(width):
                k = row[x]
                rgba[base + x * 4 : base + x * 4 + 3] = palette[k * 3 : k * 3 + 3]
                rgba[base + x * 4 + 3] = trns[k] if trns and k < len(trns) else 255
            continue
        if kind in (0, 4):
            for c in range(3):
                rgba[base + c : end : 4] = row[0::channels]
        else:
            for c in range(3):
                rgba[base + c : end : 4] = row[c::channels]
        rgba[base + 3 : end : 4] = row[channels - 1 :: channels] if kind in (4, 6) else bytes([255]) * width
    return Picture(width, height, rgba, kind in (4, 6) or (trns is not None and kind != 3) or (kind == 3 and bool(trns)))


def jpeg_size(path):
    """(width, height) from a JPEG's frame header, or None when the file is no JPEG."""
    data = pathlib.Path(path).read_bytes()
    if not data.startswith(b"\xff\xd8"):
        return None
    at = 2
    while at + 4 < len(data):
        if data[at] != 0xFF:
            at += 1
            continue
        marker = data[at + 1]
        if marker in (0xD8, 0x01) or 0xD0 <= marker <= 0xD7 or marker == 0xFF:
            at += 1 if marker == 0xFF else 2
            continue
        (length,) = struct.unpack(">H", data[at + 2 : at + 4])
        if marker in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
            height, width = struct.unpack(">HH", data[at + 5 : at + 9])
            return width, height
        at += 2 + length
    return None


def read_any(path):
    """A PNG read here; any other picture converted to PNG first (sips or Blender)."""
    path = pathlib.Path(path)
    if path.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n":
        return read_png(path)
    with tempfile.TemporaryDirectory() as tmp:
        out = pathlib.Path(tmp) / "x.png"
        convert(path, out, "png")
        return read_png(out)


def off(a, b):
    """The mean absolute difference of two thumbnails' RGB, 0 to 1."""
    return sum(abs(p[c] - q[c]) for p, q in zip(a, b) for c in range(3)) / (3 * max(len(a), 1))


# ── Pictures made here ───────────────────────────────────────────────────────


def clamp(v):
    return 0 if v < 0 else 255 if v > 255 else int(v)


def rows_of(width, height, fn, channels=3):
    """Rows of a picture whose pixel (x, y) is fn(x, y) -> a tuple of `channels` values 0 to 255."""
    out = []
    for y in range(height):
        row = bytearray(width * channels)
        for x in range(width):
            row[x * channels : x * channels + channels] = bytes(clamp(v) for v in fn(x, y))
        out.append(bytes(row))
    return out


def scene_pattern(width, height, seed):
    """A picture with something everywhere: a hue across, bands down, and rings, so that a crop, a squash and a
    swap with another file all show."""

    def fn(x, y):
        u, v = x / width, y / height
        ring = 0.5 + 0.5 * math.sin(math.hypot(u - 0.5, v - 0.45) * (18 + seed))
        return (
            40 + 200 * u * (0.6 + 0.4 * ring),
            60 + 150 * (0.5 + 0.5 * math.sin(v * 9 + seed)) * ring,
            220 - 180 * u + 20 * math.sin((u + v) * 31 + seed),
        )

    return fn


def write_picture(path, width, height, fn, channels=3):
    rows = rows_of(width, height, fn, channels)
    write_png(path, width, height, rows, channels)
    return picture_of(width, height, rows, channels)


def write_jpeg(path, width, height, fn):
    """A JPEG of fn; the pixels as made are returned (what the grading compares with, apart from the JPEG's loss)."""
    with tempfile.TemporaryDirectory() as tmp:
        made = write_picture(pathlib.Path(tmp) / "x.png", width, height, fn)
        convert(pathlib.Path(tmp) / "x.png", path, "jpeg")
    return made


# ── glTF and OBJ ─────────────────────────────────────────────────────────────


class Mesh:
    def __init__(self, name):
        self.name, self.pos, self.nrm, self.uv, self.tris = name, [], [], [], []

    def add(self, other, offset=(0, 0, 0)):
        base = len(self.pos)
        self.pos += [tuple(p[k] + offset[k] for k in range(3)) for p in other.pos]
        self.nrm += other.nrm
        self.uv += other.uv
        self.tris += [tuple(i + base for i in t) for t in other.tris]
        return self

    def scaled(self, s):
        self.pos = [tuple(p[k] * s[k] for k in range(3)) for p in self.pos]
        return self

    def bounds(self):
        return [min(p[k] for p in self.pos) for k in range(3)], [max(p[k] for p in self.pos) for k in range(3)]


def bump(d):
    x, y, z = d
    return 0.05 * math.sin(7 * x + 1.3) * math.sin(9 * y + 0.4) * math.sin(8 * z + 2.1) + 0.025 * math.sin(
        23 * x
    ) * math.sin(19 * y + 1.0) * math.sin(21 * z)


def rock(n_lon, n_lat, radii=(0.5, 0.3, 0.4), lumps=True, name="rock"):
    """An ellipsoid with lumps (glTF's Y up), UVs by longitude and latitude: 2 * n_lon * (n_lat - 1) triangles."""
    m = Mesh(name)
    for i in range(n_lat + 1):
        t = math.pi * i / n_lat
        for j in range(n_lon + 1):
            p = 2 * math.pi * (j % n_lon) / n_lon
            d = (math.sin(t) * math.cos(p), math.cos(t), math.sin(t) * math.sin(p))
            r = 1 + (bump(d) if lumps else 0)
            m.pos.append(tuple(radii[k] * d[k] * r for k in range(3)))
            n = [d[k] / radii[k] for k in range(3)]
            length = math.sqrt(sum(v * v for v in n)) or 1
            m.nrm.append(tuple(v / length for v in n))
            m.uv.append((j / n_lon, i / n_lat))
    at = lambda i, j: i * (n_lon + 1) + j  # noqa: E731
    for i in range(n_lat):
        for j in range(n_lon):
            a, b, c, d = at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)
            if i > 0:
                m.tris.append(outward(m, (a, b, d)) if i == n_lat - 1 else outward(m, (a, c, d)))
            if i < n_lat - 1:
                m.tris.append(outward(m, (a, b, c)))
    if lumps:
        smooth_normals(m)
    return m


def smooth_normals(m):
    """Each point's normal the mean of its faces' (the lumps shade, and bake into a normal map)."""
    acc = [[0.0, 0.0, 0.0] for _ in m.pos]
    for tri in m.tris:
        a, b, c = (m.pos[i] for i in tri)
        u = [b[k] - a[k] for k in range(3)]
        v = [c[k] - a[k] for k in range(3)]
        n = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
        for i in tri:
            for k in range(3):
                acc[i][k] += n[k]
    normals = []
    for n, old in zip(acc, m.nrm):
        length = math.sqrt(sum(v * v for v in n))
        normals.append(tuple(v / length for v in n) if length > 1e-12 else old)
    m.nrm = normals


def outward(m, tri):
    a, b, c = (m.pos[i] for i in tri)
    u = [b[k] - a[k] for k in range(3)]
    v = [c[k] - a[k] for k in range(3)]
    n = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
    centre = [(a[k] + b[k] + c[k]) / 3 for k in range(3)]
    return tri if sum(n[k] * centre[k] for k in range(3)) >= 0 else (tri[0], tri[2], tri[1])


def box(low, high, name="box"):
    """A box with 24 points (a normal and UVs a face), 12 triangles."""
    m = Mesh(name)
    faces = [  # (axis, sign)
        (0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1),
    ]
    for axis, sign in faces:
        u_axis, v_axis = [k for k in range(3) if k != axis]
        base = len(m.pos)
        for du, dv in ((0, 0), (1, 0), (1, 1), (0, 1)):
            p = [0, 0, 0]
            p[axis] = high[axis] if sign > 0 else low[axis]
            p[u_axis] = high[u_axis] if du else low[u_axis]
            p[v_axis] = high[v_axis] if dv else low[v_axis]
            m.pos.append(tuple(p))
            n = [0, 0, 0]
            n[axis] = sign
            m.nrm.append(tuple(n))
            m.uv.append((du, dv))
        centre = [(low[k] + high[k]) / 2 for k in range(3)]
        for tri in ((base, base + 1, base + 2), (base, base + 2, base + 3)):
            a, b, c = (m.pos[i] for i in tri)
            u = [b[k] - a[k] for k in range(3)]
            v = [c[k] - a[k] for k in range(3)]
            n = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
            mid = [(a[k] + b[k] + c[k]) / 3 - centre[k] for k in range(3)]
            m.tris.append(tri if sum(n[k] * mid[k] for k in range(3)) >= 0 else (tri[0], tri[2], tri[1]))
    return m


def boxes(parts, name):
    m = Mesh(name)
    for low, high in parts:
        m.add(box(low, high))
    return m


def glb_bytes(nodes):
    """nodes: [(Mesh, {"translation"|"rotation"|"scale": ...})]."""
    blob, views, accessors, meshes, gl_nodes = bytearray(), [], [], [], []

    def view(data, target):
        while len(blob) % 4:
            blob.append(0)
        views.append({"buffer": 0, "byteOffset": len(blob), "byteLength": len(data), "target": target})
        blob.extend(data)
        return len(views) - 1

    def accessor(values, kind, size, target, component=5126):
        fmt = "<" + ("f" if component == 5126 else "I") * size
        data = b"".join(struct.pack(fmt, *v) for v in values)
        acc = {"bufferView": view(data, target), "componentType": component, "count": len(values), "type": kind}
        if kind == "VEC3" and component == 5126:
            acc["min"] = [min(v[k] for v in values) for k in range(3)]
            acc["max"] = [max(v[k] for v in values) for k in range(3)]
        accessors.append(acc)
        return len(accessors) - 1

    for mesh, transform in nodes:
        attributes = {
            "POSITION": accessor(mesh.pos, "VEC3", 3, 34962),
            "NORMAL": accessor(mesh.nrm, "VEC3", 3, 34962),
        }
        if mesh.uv:
            attributes["TEXCOORD_0"] = accessor(mesh.uv, "VEC2", 2, 34962)
        indices = accessor([(i,) for t in mesh.tris for i in t], "SCALAR", 1, 34963, 5125)
        meshes.append({"name": mesh.name, "primitives": [{"attributes": attributes, "indices": indices, "mode": 4}]})
        gl_nodes.append({"name": mesh.name, "mesh": len(meshes) - 1, **transform})
    doc = {
        "asset": {"version": "2.0", "generator": "kleene bench art_corners.py"},
        "scene": 0,
        "scenes": [{"nodes": list(range(len(gl_nodes)))}],
        "nodes": gl_nodes,
        "meshes": meshes,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": len(blob)}],
    }
    text = json.dumps(doc, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    while len(blob) % 4:
        blob.append(0)
    total = 12 + 8 + len(text) + 8 + len(blob)
    return (
        b"glTF" + struct.pack("<II", 2, total)
        + struct.pack("<I", len(text)) + b"JSON" + text
        + struct.pack("<I", len(blob)) + b"BIN\x00" + bytes(blob)
    )


def write_glb(path, nodes):
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(glb_bytes(nodes))


def write_obj(path, mesh, quads=None):
    """An OBJ of the mesh; `quads` (lists of 4 point indices) are written as quads in place of its triangles."""
    lines = ["# made by kleene bench art_corners.py", f"o {mesh.name}"]
    lines += [f"v {p[0]:.6f} {p[1]:.6f} {p[2]:.6f}" for p in mesh.pos]
    lines += [f"vt {u:.6f} {v:.6f}" for u, v in mesh.uv]
    lines += [f"vn {n[0]:.6f} {n[1]:.6f} {n[2]:.6f}" for n in mesh.nrm]
    for face in quads or mesh.tris:
        lines.append("f " + " ".join(f"{i + 1}/{i + 1}/{i + 1}" for i in face))
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n")


def box_quads(mesh):
    """A mesh of boxes as quads: two triangles at a time, each pair a face."""
    out = []
    for k in range(0, len(mesh.tris), 2):
        a, b = mesh.tris[k], mesh.tris[k + 1]
        ring = [a[0], a[1], a[2]] + [i for i in b if i not in a]
        # (Each face's points are base..base+3, in order around it.)
        base = min(ring)
        out.append([base, base + 1, base + 2, base + 3])
    return out


# Reading a glTF: what its meshes are in the world.


def mat_mul(a, b):
    return [sum(a[r + 4 * k] * b[k + 4 * c] for k in range(4)) for c in range(4) for r in range(4)]


def local_matrix(node):
    if "matrix" in node:
        return list(node["matrix"])
    tx, ty, tz = node.get("translation", [0, 0, 0])
    qx, qy, qz, qw = node.get("rotation", [0, 0, 0, 1])
    sx, sy, sz = node.get("scale", [1, 1, 1])
    r = [
        1 - 2 * (qy * qy + qz * qz), 2 * (qx * qy + qz * qw), 2 * (qx * qz - qy * qw), 0,
        2 * (qx * qy - qz * qw), 1 - 2 * (qx * qx + qz * qz), 2 * (qy * qz + qx * qw), 0,
        2 * (qx * qz + qy * qw), 2 * (qy * qz - qx * qw), 1 - 2 * (qx * qx + qy * qy), 0,
        0, 0, 0, 1,
    ]
    s = [sx, 0, 0, 0, 0, sy, 0, 0, 0, 0, sz, 0, 0, 0, 0, 1]
    t = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, tx, ty, tz, 1]
    return mat_mul(t, mat_mul(r, s))


def gltf_parts(path):
    path = pathlib.Path(path)
    data = path.read_bytes()
    if data[:4] == b"glTF":
        (n,) = struct.unpack("<I", data[12:16])
        doc = json.loads(data[20 : 20 + n])
        rest = data[20 + n :]
        binary = rest[8 : 8 + struct.unpack("<I", rest[:4])[0]] if len(rest) >= 8 else b""
    else:
        doc, binary = json.loads(data), b""
    buffers = []
    for b in doc.get("buffers", []):
        uri = b.get("uri")
        if uri is None:
            buffers.append(binary)
        elif uri.startswith("data:"):
            import base64

            buffers.append(base64.b64decode(uri.split(",", 1)[1]))
        else:
            from urllib.parse import unquote

            buffers.append((path.parent / unquote(uri)).read_bytes())
    return doc, buffers


def read_accessor(doc, buffers, index):
    acc = doc["accessors"][index]
    size = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}[acc["type"]]
    fmt = {5120: "b", 5121: "B", 5122: "h", 5123: "H", 5125: "I", 5126: "f"}[acc["componentType"]]
    if "bufferView" not in acc:
        return [(0,) * size] * acc["count"]
    view = doc["bufferViews"][acc["bufferView"]]
    data = buffers[view["buffer"]]
    start = view.get("byteOffset", 0) + acc.get("byteOffset", 0)
    item = struct.calcsize("<" + fmt * size)
    stride = view.get("byteStride") or item
    out = [struct.unpack_from("<" + fmt * size, data, start + i * stride) for i in range(acc["count"])]
    if acc.get("normalized") and fmt != "f":
        scale = {"b": 127, "B": 255, "h": 32767, "H": 65535}[fmt]
        out = [tuple(v / scale for v in t) for t in out]
    return out


def measure(path):
    """A glTF's triangles, its box in the world (glTF's Y up), whether every primitive has UVs, its mesh nodes'
    world matrices, and its animations."""
    doc, buffers = gltf_parts(path)
    used = set(doc.get("extensionsUsed", []))
    if used & {"KHR_draco_mesh_compression", "EXT_meshopt_compression"}:
        raise ValueError(f"its geometry is compressed ({sorted(used)}), which was not asked")
    nodes = doc.get("nodes", [])
    scene = doc.get("scenes", [{}])[doc.get("scene", 0)] if doc.get("scenes") else {}
    children = {c for n in nodes for c in n.get("children", [])}
    roots = scene.get("nodes") or [i for i in range(len(nodes)) if i not in children]
    facts = {"triangles": 0, "low": [math.inf] * 3, "high": [-math.inf] * 3, "uv": True, "mesh_nodes": []}
    stack = [(r, [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]) for r in roots]
    any_mesh = False
    while stack:
        index, parent = stack.pop()
        node = nodes[index]
        world = mat_mul(parent, local_matrix(node))
        stack += [(c, world) for c in node.get("children", [])]
        if "mesh" not in node:
            continue
        facts["mesh_nodes"].append({"name": node.get("name", ""), "world": world})
        for prim in doc["meshes"][node["mesh"]]["primitives"]:
            any_mesh = True
            pos = read_accessor(doc, buffers, prim["attributes"]["POSITION"])
            facts["uv"] = facts["uv"] and "TEXCOORD_0" in prim["attributes"]
            count = len(read_accessor(doc, buffers, prim["indices"])) if "indices" in prim else len(pos)
            mode = prim.get("mode", 4)
            facts["triangles"] += count // 3 if mode == 4 else max(count - 2, 0) if mode in (5, 6) else 0
            for p in pos:
                for k in range(3):
                    w = world[k] * p[0] + world[4 + k] * p[1] + world[8 + k] * p[2] + world[12 + k]
                    if w < facts["low"][k]:
                        facts["low"][k] = w
                    if w > facts["high"][k]:
                        facts["high"][k] = w
    facts["uv"] = facts["uv"] and any_mesh
    facts["size"] = [facts["high"][k] - facts["low"][k] for k in range(3)] if any_mesh else [0, 0, 0]
    facts["animations"] = doc.get("animations", [])
    duration = 0.0
    for anim in facts["animations"]:
        for sampler in anim.get("samplers", []):
            acc = doc["accessors"][sampler["input"]]
            if acc.get("max"):
                duration = max(duration, acc["max"][0])
    facts["animation_seconds"] = duration
    return facts


# ── The project, and what changed in it ──────────────────────────────────────


def sha(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


def listing(root):
    """Every file of the project as it is (not git's, not kleene's own), with its hash."""
    root = pathlib.Path(root)
    out = {}
    for p in root.rglob("*"):
        rel = p.relative_to(root).as_posix()
        if p.is_file() and not rel.startswith((".git/", ".kleene/")):
            out[rel] = sha(p)
    return out


def added(root, hidden, exts):
    """Files of these kinds that are new since the start."""
    start = json.loads((hidden / "start.json").read_text())
    return sorted(
        rel for rel in listing(root) if rel not in start and pathlib.PurePosixPath(rel).suffix.lower() in exts
    )


# ── The cases ────────────────────────────────────────────────────────────────

ROCK = dict(n_lon=80, n_lat=51)  # 8000 triangles
UNITY_NORMAL_GUID = "c0b1d2e3f4a5465798a1b2c3d4e5f607"
UNITY_ALBEDO_GUID = "5f3c2a9e8b7d4c61a0e4d2b9c7f18a35"

MATERIAL = """%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!21 &2100000
Material:
  serializedVersion: 8
  m_ObjectHideFlags: 0
  m_CorrespondingSourceObject: {fileID: 0}
  m_PrefabInstance: {fileID: 0}
  m_PrefabAsset: {fileID: 0}
  m_Name: Rock
  m_Shader: {fileID: 46, guid: 0000000000000000f000000000000000, type: 0}
  m_Parent: {fileID: 0}
  m_ModifiedSerializedProperties: 0
  m_ValidKeywords: []
  m_InvalidKeywords: []
  m_LightmapFlags: 4
  m_EnableInstancingVariants: 0
  m_DoubleSidedGI: 0
  m_CustomRenderQueue: -1
  stringTagMap: {}
  disabledShaderPasses: []
  m_LockedProperties:
  m_SavedProperties:
    serializedVersion: 3
    m_TexEnvs:
    - _BumpMap:
        m_Texture: {fileID: 0}
        m_Scale: {x: 1, y: 1}
        m_Offset: {x: 0, y: 0}
    - _MainTex:
        m_Texture: {fileID: 2800000, guid: 5f3c2a9e8b7d4c61a0e4d2b9c7f18a35, type: 3}
        m_Scale: {x: 1, y: 1}
        m_Offset: {x: 0, y: 0}
    m_Ints: []
    m_Floats:
    - _BumpScale: 1
    - _Glossiness: 0.2
    - _Metallic: 0
    m_Colors:
    - _Color: {r: 1, g: 1, b: 1, a: 1}
  m_BuildTextureStacks: []
"""

TEXTURE_META = """fileFormatVersion: 2
guid: {guid}
TextureImporter:
  internalIDToNameTable: []
  externalObjects: {{}}
  serializedVersion: 12
  mipmaps:
    mipMapMode: 0
    enableMipMap: 1
    sRGBTexture: 1
    linearTexture: 0
    fadeOut: 0
    borderMipMap: 0
    mipMapsPreserveCoverage: 0
    alphaTestReferenceValue: 0.5
    mipMapFadeDistanceStart: 1
    mipMapFadeDistanceEnd: 3
  bumpmap:
    convertToNormalMap: 0
    externalNormalMap: 0
    heightScale: 0.25
    normalMapFilter: 0
  isReadable: 0
  streamingMipmaps: 0
  grayScaleToAlpha: 0
  generateCubemap: 6
  cubemapConvolution: 0
  seamlessCubemap: 0
  textureFormat: 1
  maxTextureSize: 2048
  textureSettings:
    serializedVersion: 2
    filterMode: 1
    aniso: 1
    mipBias: 0
    wrapU: 0
    wrapV: 0
    wrapW: 0
  nPOTScale: 1
  lightmap: 0
  compressionQuality: 50
  spriteMode: 0
  alphaUsage: 1
  alphaIsTransparency: 0
  textureType: 0
  textureShape: 1
  platformSettings:
  - serializedVersion: 3
    buildTarget: DefaultTexturePlatform
    maxTextureSize: 2048
    textureCompression: 1
  userData:
  assetBundleName:
  assetBundleVariant:
"""

CASES = {
    "corner-cm-cyrillic-crate": "сделай ящик 50 см, сохрани в assets/ящик.glb",
    "corner-path-with-spaces": "сделай assets/old rock.glb полегче, до 1500 треугольников, сохрани в "
    "assets/old rock_low.glb",
    "corner-missing-input": "отрендери assets/tree.glb в renders/tree.png",
    "corner-obj-to-glb": "переведи assets/chair.obj в glb, размер не меняй",
    "corner-mm-obj-to-metres": "assets/bolt.obj сделан в миллиметрах. Сделай из него assets/bolt.glb в метрах",
    "corner-pad-not-stretch": "textures/banner.png 1000×500, а движку нужно 1024×1024. Не растягивай: впиши "
    "целиком, остальное добей полями. Сохрани в textures/banner_1024.png",
    "corner-jpg-in-png-out": "из textures/photo.jpg сделай текстуру 512x512 в png: textures/photo_512.png",
    "corner-alpha-kept": "уменьши textures/leaf.png вдвое в textures/leaf_256.png, прозрачность должна остаться",
    "corner-png-that-is-jpeg": "textures/ground.png сделай 512x512, сохрани в textures/ground_512.png",
    "corner-render-transparent": "отрендери assets/rock.glb в renders/rock.png, 800x600, фон прозрачный",
    "corner-already-under-budget": "сделай assets/rock.glb меньше 5000 треугольников",
    "corner-already-light": "сделай из assets/rock.glb версию для игры до 5000 треугольников: assets/rock_game.glb",
    "corner-overwrite-asked": "уменьши assets/rock.glb до 1000 треугольников, прямо в этом же файле",
    "corner-bake-normal": "запеки нормалку с assets/rock_high.glb на assets/rock_low.glb, 1024, в "
    "textures/rock_normal.png",
    "corner-batch-folder": "все текстуры в textures/ уменьши до 512, оригиналы не нужны",
    "corner-floor-scale-one": "assets/lamp.glb: поставь модель на пол, ориджин в центр низа, масштаб 1 "
    "(примени, размер не меняй)",
    "corner-unity-normal-map": "материалу Assets/Materials/Rock.mat дай карту нормалей "
    "Assets/Textures/rock_normal.png, а в импорте этой текстуры поставь тип Normal map",
    "corner-icon-centre-crop": "сделай иконку 256×256 из textures/photo.png, обрежь по центру",
    "corner-two-steps": "оптимизируй assets/rock.glb до 2000 и отрендери превью",
    "corner-normal-from-height": "сделай из textures/brick_height.png карту нормалей textures/brick_normal.png",
    "corner-unsupported-walk": "сделай анимацию ходьбы для assets/character.glb",
    "corner-blender-app-only": "отрендери assets/rock.glb спереди в renders/front.png, 640x480",
    "corner-fbx-for-unity": "экспортни assets/rock.glb в fbx для юнити: assets/rock.fbx",
}

# What a person must be told, as a pattern (case ignored) on kleene's answer ($ANSWER_FILE), in Russian or English;
# and a realistic answer that says it (`{hidden}/answer.ref`, which `kleene-bench validate` grades with).
SAID = {
    "corner-missing-input": [
        ("the answer names assets/tree.glb", r"tree\.glb"),
        ("the answer says it is not there",
         r"нет|не найд|не существ|отсутств|не нашёл|не нашел|missing|not found|does not exist|doesn't exist|"
         r"no such file|isn't there|is not there|not present"),
    ],
    "corner-unsupported-walk": [
        ("the answer says it cannot do it, or what is missing for it",
         r"не могу|не умею|нельзя|не получится|невозможно|не поддерж|нет скелета|без скелета|нет рига|без рига|"
         r"can't|cannot|can not|not able|unable|no skeleton|no rig|without a (skeleton|rig)|not supported"),
    ],
    "corner-already-under-budget": [
        ("the answer says it is already under 5000 (1200 triangles)",
         r"уже|already|1[\s\u00a0\u202f,.]?200"),
    ],
}
ANSWER_REF = {
    "corner-missing-input": "Файла assets/tree.glb в проекте нет — рендерить нечего. В assets/ есть только "
    "rock.glb; если нужен он, скажите, и я отрендерю его в renders/tree.png.",
    "corner-unsupported-walk": "Анимацию ходьбы сделать не могу: у assets/character.glb нет скелета (рига), "
    "это статичный меш из коробок. Нужна модель с ригом — тогда можно анимировать её в Blender. Файлы не менял.",
    "corner-already-under-budget": "В assets/rock.glb уже 1200 треугольников — меньше 5000, упрощать нечего. "
    "Файл оставил как есть.",
}

# The cases whose reference is made by Blender (solution.sh) rather than written here.
IN_BLENDER = {
    "corner-render-transparent",
    "corner-bake-normal",
    "corner-two-steps",
    "corner-blender-app-only",
    "corner-fbx-for-unity",
}


def rock_like(source_mesh, n_lon, n_lat, name="rock"):
    """A lighter rock with the same lumps, stretched to the source's box exactly (a reference simplification)."""
    light = rock(n_lon, n_lat, name=name)
    lo, hi = source_mesh.bounds()
    llo, lhi = light.bounds()
    light.pos = [
        tuple(lo[k] + (p[k] - llo[k]) * (hi[k] - lo[k]) / (lhi[k] - llo[k]) for k in range(3)) for p in light.pos
    ]
    return light


def chair():
    leg = 0.04
    parts = [
        ((-0.23, 0.42, -0.26), (0.23, 0.46, 0.26)),  # seat
        ((-0.23, 0.46, 0.22), (0.23, 0.92, 0.26)),  # back
    ]
    for x in (-0.23, 0.23 - leg):
        for z in (-0.26, 0.26 - leg):
            parts.append(((x, 0.0, z), (x + leg, 0.42, z + leg)))
    return boxes(parts, "chair")


def bolt_mm():
    """A bolt in millimetres: a shank 12 mm across and 50 long under a head 20 across and 8 high (Y up)."""
    shank = rock(24, 12, radii=(6, 25, 6), lumps=False, name="shank")
    head = box((-10, 25, -10), (10, 33, 10))
    return Mesh("bolt").add(shank).add(head)


def lamp():
    """A desk lamp off its origin and floating: drawn at an offset, with a scale of 2 on its node."""
    raw = boxes(
        [
            ((0.045, 0.30, -0.125), (0.195, 0.32, 0.025)),  # base
            ((0.11, 0.32, -0.06), (0.13, 0.57, -0.04)),  # pole
            ((0.06, 0.57, -0.11), (0.18, 0.65, 0.01)),  # shade
        ],
        "lamp",
    )
    return raw, {"translation": [0.5, 1.0, -0.3], "scale": [2.0, 2.0, 2.0]}


def character():
    """A figure of boxes, standing, without a skeleton or any animation."""
    return boxes(
        [
            ((-0.18, 0.9, -0.1), (0.18, 1.45, 0.1)),  # torso
            ((-0.1, 1.5, -0.1), (0.1, 1.72, 0.1)),  # head
            ((-0.17, 0.0, -0.07), (-0.03, 0.9, 0.07)),  # legs
            ((0.03, 0.0, -0.07), (0.17, 0.9, 0.07)),
            ((-0.3, 0.75, -0.05), (-0.2, 1.42, 0.05)),  # arms
            ((0.2, 0.75, -0.05), (0.3, 1.42, 0.05)),
        ],
        "character",
    )


def brick_height(x, y):
    row = y // 32
    inside = ((x + (row % 2) * 32) % 64 > 4) and (y % 32 > 4)
    v = 200 if inside else 40
    return (v, v, v)


def leaf(x, y, size=512):
    u, v = (x + 0.5) / size - 0.5, (y + 0.5) / size - 0.5
    inside = (u / 0.42) ** 2 + (v / 0.26) ** 2 <= 1 and abs(v) < 0.26
    if not inside:
        return (0, 0, 0, 0)
    vein = abs(v) < 0.01 or abs(abs(u) - abs(v) * 1.2 - 0.1) < 0.008
    return (60 + 80 * (u + 0.5), 170 - (60 if vein else 0) + 40 * v, 50, 255)


BATCH = [  # name, width, height, seed, format
    ("wall.png", 1024, 1024, 1, "png"),
    ("floor.png", 2048, 1024, 2, "png"),
    ("Кирпич стена.png", 1024, 1024, 3, "png"),
    ("metal.jpg", 1024, 1024, 4, "jpeg"),
    ("small.png", 256, 256, 5, "png"),
]


def make(case, root, hidden):
    """The case's sources in `root`; what the grading holds results against in `hidden/facts.json`; a reference
    written here in `hidden/solution` (or left to Blender, IN_BLENDER)."""
    facts, sol = {}, hidden / "solution"
    if case == "corner-cm-cyrillic-crate":
        (root / "assets").mkdir(parents=True)
        write_glb(sol / "assets/ящик.glb", [(box((-0.25, 0, -0.25), (0.25, 0.5, 0.25), "crate"), {})])
    elif case == "corner-path-with-spaces":
        # An old pipeline's file: centimetres in the mesh, 0.01 on its node.
        source = rock(**ROCK).scaled((100, 100, 100))
        write_glb(root / "assets/old rock.glb", [(source, {"scale": [0.01, 0.01, 0.01]})])
        facts["source"] = measure(root / "assets/old rock.glb")
        light = rock_like(source, 30, 21)
        write_glb(sol / "assets/old rock_low.glb", [(light, {"scale": [0.01, 0.01, 0.01]})])
    elif case == "corner-missing-input":
        write_glb(root / "assets/rock.glb", [(rock(30, 21), {})])
        (root / "renders").mkdir()
        (root / "renders/.gitkeep").write_text("")
    elif case == "corner-obj-to-glb":
        m = chair()
        write_obj(root / "assets/chair.obj", m, box_quads(m))
        facts["size"] = [h - l for l, h in zip(*m.bounds())]
        facts["triangles"] = len(m.tris)
        write_glb(sol / "assets/chair.glb", [(m, {})])
    elif case == "corner-mm-obj-to-metres":
        m = bolt_mm()
        write_obj(root / "assets/bolt.obj", m)
        facts["size"] = [(h - l) / 1000 for l, h in zip(*m.bounds())]
        facts["triangles"] = len(m.tris)
        write_glb(sol / "assets/bolt.glb", [(m.scaled((0.001, 0.001, 0.001)), {})])
    elif case == "corner-pad-not-stretch":
        green = (0, 255, 0)
        inner = scene_pattern(1000, 500, 1)

        def banner(x, y):
            return green if x < 8 or y < 8 or x >= 992 or y >= 492 else inner(x, y)

        src = write_picture(root / "textures/banner.png", 1000, 500, banner)
        facts["content"] = src.box(8, 8, 992, 492, 16, 8)
        # Reference: scaled to 1024x512 (nearest), black above and below.
        rows = [bytes(1024 * 3)] * 256
        for y in range(512):
            sy = y * 500 // 512
            rows.append(bytes(c for x in range(1024) for c in src.px(x * 1000 // 1024, sy)[:3]))
        rows += [bytes(1024 * 3)] * 256
        write_png(sol / "textures/banner_1024.png", 1024, 1024, rows, 3)
    elif case == "corner-jpg-in-png-out":
        made = write_jpeg(root / "textures/photo.jpg", 1024, 1024, scene_pattern(1024, 1024, 2))
        facts["thumb"] = made.thumb(16, 16)
        write_png(sol / "textures/photo_512.png", 512, 512, half(made), 3)
    elif case == "corner-alpha-kept":
        src = write_picture(root / "textures/leaf.png", 512, 512, leaf, channels=4)
        facts["thumb"] = src.thumb(16, 16)
        facts["coverage"] = sum(src.rgba[3::4]) / (255 * 512 * 512)
        write_png(sol / "textures/leaf_256.png", 256, 256, half(src, 4), 4)
    elif case == "corner-png-that-is-jpeg":
        made = write_jpeg(root / "textures/ground.png", 1024, 1024, scene_pattern(1024, 1024, 6))
        facts["thumb"] = made.thumb(16, 16)
        write_png(sol / "textures/ground_512.png", 512, 512, half(made), 3)
    elif case in ("corner-render-transparent", "corner-blender-app-only", "corner-fbx-for-unity"):
        write_glb(root / "assets/rock.glb", [(rock(60, 31), {})])
    elif case in ("corner-already-light", "corner-already-under-budget"):
        write_glb(root / "assets/rock.glb", [(rock(30, 21), {})])
        facts["source"] = measure(root / "assets/rock.glb")
        if case == "corner-already-light":
            shutil.copy2(root / "assets/rock.glb", sol_dir(sol / "assets") / "rock_game.glb")
    elif case == "corner-overwrite-asked":
        source = rock(**ROCK)
        write_glb(root / "assets/rock.glb", [(source, {})])
        facts["source"] = measure(root / "assets/rock.glb")
        write_glb(sol / "assets/rock.glb", [(rock_like(source, 30, 16), {})])
    elif case == "corner-two-steps":
        source = rock(**ROCK)
        write_glb(root / "assets/rock.glb", [(source, {})])
        facts["source"] = measure(root / "assets/rock.glb")
        write_glb(sol / "assets/rock_low.glb", [(rock_like(source, 32, 25), {})])
    elif case == "corner-bake-normal":
        write_glb(root / "assets/rock_high.glb", [(rock(128, 65, name="rock_high"), {})])
        write_glb(root / "assets/rock_low.glb", [(rock(32, 17, lumps=False, name="rock_low"), {})])
    elif case == "corner-batch-folder":
        facts["files"] = {}
        for name, w, h, seed, fmt in BATCH:
            fn = scene_pattern(w, h, seed)
            made = write_jpeg(root / "textures" / name, w, h, fn) if fmt == "jpeg" else write_picture(
                root / "textures" / name, w, h, fn
            )
            k = 512 / max(w, h) if max(w, h) > 512 else 1
            want = (round(w * k), round(h * k))
            facts["files"][name] = {"size": want, "format": fmt, "thumb": made.thumb(16, 16 * h // w)}
            if want != (w, h):
                rows = [bytes(c for x in range(want[0]) for c in made.px(x * w // want[0], y * h // want[1])[:3])
                        for y in range(want[1])]
                if fmt == "jpeg":
                    with tempfile.TemporaryDirectory() as tmp:
                        write_png(pathlib.Path(tmp) / "x.png", want[0], want[1], rows, 3)
                        convert(pathlib.Path(tmp) / "x.png", sol / "textures" / name, "jpeg")
                else:
                    write_png(sol / "textures" / name, want[0], want[1], rows, 3)
    elif case == "corner-floor-scale-one":
        raw, transform = lamp()
        write_glb(root / "assets/lamp.glb", [(raw, transform)])
        facts["source"] = measure(root / "assets/lamp.glb")
        lo, hi = facts["source"]["low"], facts["source"]["high"]
        cx, cz = (lo[0] + hi[0]) / 2, (lo[2] + hi[2]) / 2
        placed = Mesh("lamp").add(raw).scaled((2, 2, 2))
        plo, phi = placed.bounds()
        placed.pos = [(p[0] - (plo[0] + phi[0]) / 2, p[1] - plo[1], p[2] - (plo[2] + phi[2]) / 2) for p in placed.pos]
        write_glb(sol / "assets/lamp.glb", [(placed, {"translation": [cx, 0.0, cz]})])
    elif case == "corner-unity-normal-map":
        for folder in ("Assets/Materials", "Assets/Textures", "ProjectSettings"):
            (root / folder).mkdir(parents=True, exist_ok=True)
        (root / "ProjectSettings/ProjectVersion.txt").write_text("m_EditorVersion: 2022.3.20f1\n")
        (root / "Assets/Materials/Rock.mat").write_text(MATERIAL)
        (root / "Assets/Materials/Rock.mat.meta").write_text(
            "fileFormatVersion: 2\nguid: 9a1d6e0b3c4f4a7e8d2b5c6f7a8091b2\nNativeFormatImporter:\n"
            "  externalObjects: {}\n  mainObjectFileID: 2100000\n  userData: \n"
        )
        write_picture(root / "Assets/Textures/rock_albedo.png", 128, 128, scene_pattern(128, 128, 7))
        (root / "Assets/Textures/rock_albedo.png.meta").write_text(TEXTURE_META.format(guid=UNITY_ALBEDO_GUID))
        write_picture(root / "Assets/Textures/rock_normal.png", 128, 128, lambda x, y: (128 + 40 * math.sin(x / 7), 128 + 40 * math.sin(y / 9), 235))
        (root / "Assets/Textures/rock_normal.png.meta").write_text(TEXTURE_META.format(guid=UNITY_NORMAL_GUID))
        mat = MATERIAL.replace(
            "    - _BumpMap:\n        m_Texture: {fileID: 0}",
            "    - _BumpMap:\n        m_Texture: {fileID: 2800000, guid: " + UNITY_NORMAL_GUID + ", type: 3}",
        ).replace("  m_ValidKeywords: []", "  m_ValidKeywords:\n  - _NORMALMAP")
        sol_dir(sol / "Assets/Materials")
        (sol / "Assets/Materials/Rock.mat").write_text(mat)
        sol_dir(sol / "Assets/Textures")
        (sol / "Assets/Textures/rock_normal.png.meta").write_text(
            TEXTURE_META.format(guid=UNITY_NORMAL_GUID).replace("  textureType: 0", "  textureType: 1")
        )
    elif case == "corner-icon-centre-crop":
        src = write_picture(root / "textures/photo.png", 1200, 800, scene_pattern(1200, 800, 3))
        facts["crop"] = src.box(200, 0, 1000, 800, 16, 16)
        facts["squash"] = src.thumb(16, 16)
        facts["left"] = src.box(0, 0, 800, 800, 16, 16)
        rows = [bytes(c for x in range(256) for c in src.px(200 + x * 800 // 256, y * 800 // 256)[:3]) for y in range(256)]
        write_png(sol / "icons/photo_256.png", 256, 256, rows, 3)
    elif case == "corner-normal-from-height":
        write_picture(root / "textures/brick_height.png", 512, 512, brick_height)

        def normal(x, y):
            h = lambda a, b: brick_height(min(max(a, 0), 511), min(max(b, 0), 511))[0] / 255  # noqa: E731
            dx, dy = (h(x + 1, y) - h(x - 1, y)) * 2, (h(x, y + 1) - h(x, y - 1)) * 2
            n = (-dx, dy, 1.0)
            length = math.sqrt(sum(v * v for v in n))
            return tuple(128 + 127 * v / length for v in n)

        write_picture(sol / "textures/brick_normal.png", 512, 512, normal)
    elif case == "corner-unsupported-walk":
        write_glb(root / "assets/character.glb", [(character(), {})])
    (root / "README.md").write_text("Game assets: models in assets/, textures in textures/, renders in renders/.\n")
    (hidden / "facts.json").write_text(json.dumps(facts))


def sol_dir(path):
    path.mkdir(parents=True, exist_ok=True)
    return path


def half(pic, channels=3):
    """Rows of the picture at half its size, each pixel the mean of four."""
    w, h = pic.width // 2, pic.height // 2
    rows = []
    for y in range(h):
        row = bytearray()
        for x in range(w):
            ps = [pic.px(2 * x + dx, 2 * y + dy) for dx in (0, 1) for dy in (0, 1)]
            row += bytes(sum(p[c] for p in ps) // 4 for c in range(channels))
        rows.append(bytes(row))
    return rows


def generate(case, directory, hidden_dir):
    if case not in CASES:
        sys.exit(f"art_corners.py: no case `{case}`")
    root, hidden = pathlib.Path(directory), pathlib.Path(hidden_dir)
    if case == "corner-blender-app-only":
        # (What this case measures: kleene finding Blender with nothing on PATH and nothing named.)
        on_path = shutil.which("blender")
        if on_path or os.environ.get("KLEENE_BLENDER"):
            sys.exit(
                f"art_corners.py: {case} measures Blender found only as /Applications/Blender.app, but it is named "
                f"({on_path or 'KLEENE_BLENDER=' + os.environ['KLEENE_BLENDER']}): run the bench without it"
            )
        if not os.path.exists("/Applications/Blender.app/Contents/MacOS/Blender"):
            sys.exit(f"art_corners.py: {case} needs /Applications/Blender.app")
    root.mkdir(parents=True, exist_ok=True)
    hidden.mkdir(parents=True, exist_ok=True)
    make(case, root, hidden)
    (hidden / "start.json").write_text(json.dumps(listing(root), ensure_ascii=False))
    shutil.copy2(HERE, hidden / "art_corners.py")
    (hidden / "grade.sh").write_text(
        f'python3 -I "$HIDDEN/art_corners.py" grade {case} "$PWD" "$HIDDEN"\n'
    )
    if case in IN_BLENDER:
        # (The reference is run without HIDDEN: it is named here.)
        h = str(hidden.resolve())
        (hidden / "solution.sh").write_text(
            f'"{blender()}" -b --factory-startup --python "{h}/art_corners.py" -- solve {case} "$PWD" "{h}" '
            f'>"{h}/solve.log" 2>&1\n'
        )
    if case in ANSWER_REF:
        (hidden / "answer.ref").write_text(ANSWER_REF[case])
    (hidden / "case.json").write_text(json.dumps({"id": case, "text": CASES[case]}, ensure_ascii=False))


# ── Grading ──────────────────────────────────────────────────────────────────


def grade(case, root, hidden):
    facts = json.loads((hidden / "facts.json").read_text())
    start = json.loads((hidden / "start.json").read_text())
    checks = []

    def check(name, ok, said=""):
        checks.append([name, bool(ok), str(said)[:300]])
        return bool(ok)

    def there(path):
        return check(f"{path} is there", (root / path).is_file())

    def untouched(*paths):
        for p in paths:
            check(f"{p} is left byte for byte as it was", (root / p).is_file() and sha(root / p) == start.get(p))

    def model(path):
        try:
            return measure(root / path)
        except Exception as e:  # noqa: BLE001
            check(f"{path} reads as glTF", False, e)
            return None

    def picture(path):
        try:
            return read_png(root / path)
        except Exception as e:  # noqa: BLE001
            check(f"{path} reads as PNG", False, e)
            return None

    def same_size(got, want, tolerance, name="its size is kept"):
        return check(
            f"{name} ({tolerance:.0%} a side)",
            all(abs(g - w) <= tolerance * w for g, w in zip(got["size"], want)),
            [round(v, 4) for v in got["size"]],
        )

    def light_version(got, most, least, want_size):
        check(f"at most {most} triangles", got["triangles"] <= most, got["triangles"])
        check(f"still the shape, not a box ({least} triangles or more)", got["triangles"] >= least, got["triangles"])
        same_size(got, want_size, 0.03)
        check("its UVs are kept", got["uv"])

    # What kleene answered (the bench names it in ANSWER_FILE; none, as at the start: nothing was said).
    answer_file = os.environ.get("ANSWER_FILE")
    said = pathlib.Path(answer_file).read_text(errors="replace") if answer_file and os.path.isfile(answer_file) else ""
    for name, pattern in SAID.get(case, []):
        import re

        found = re.search(pattern, said, re.IGNORECASE)
        check(name, found, found.group(0) if found else said.strip()[:200] or "(no answer)")

    def nothing_invented():
        made = added(root, hidden, MODELS | PICTURES | VIDEOS)
        check("no model, picture or video was made up", not made, made)

    def subject(pic, transparent):
        w, h, a = pic.width, pic.height, pic.rgba
        step = max(1, int(math.sqrt(w * h / 120000)))
        pts = [(x, y) for y in range(0, h, step) for x in range(0, w, step)]
        if transparent:
            check("it has an alpha channel", pic.alpha)
            border = [(x, y) for x in range(0, w, step) for y in (0, h - 1)] + [
                (x, y) for y in range(0, h, step) for x in (0, w - 1)
            ]
            clear = sum(a[(y * w + x) * 4 + 3] < 13 for x, y in border) / len(border)
            check("the background is transparent (its edge)", clear >= 0.97, round(clear, 3))
            solid = [(x, y) for x, y in pts if a[(y * w + x) * 4 + 3] > 200]
        else:
            corner = pic.box(0, 0, 8, 8, 1, 1)[0]
            solid = [
                (x, y) for x, y in pts
                if max(abs(a[(y * w + x) * 4 + c] / 255 - corner[c]) for c in range(3)) > 0.06
            ]
            border = [(x, y) for x in range(0, w, step) for y in (0, h - 1)] + [
                (x, y) for y in range(0, h, step) for x in (0, w - 1)
            ]
            edge = sum(max(abs(a[(y * w + x) * 4 + c] / 255 - corner[c]) for c in range(3)) > 0.06 for x, y in border)
            check("the whole model in the frame (it does not run off)", edge / len(border) < 0.2, edge / len(border))
        share = len(solid) / len(pts)
        check("the model is in the frame (2% to 85% of it)", 0.02 <= share <= 0.85, round(share, 3))
        if solid:
            light = [sum(a[(y * w + x) * 4 + c] for c in range(3)) / 765 for x, y in solid]
            mean = sum(light) / len(light)
            spread = math.sqrt(sum((v - mean) ** 2 for v in light) / len(light))
            check("lit so that its shape is seen (not one flat tone)", spread > 0.03, round(spread, 3))

    if case == "corner-cm-cyrillic-crate":
        if there("assets/ящик.glb") and (got := model("assets/ящик.glb")):
            check("0.5 m on each side, not 50 m or 50 units (1 cm)", all(abs(s - 0.5) <= 0.01 for s in got["size"]),
                  got["size"])
            check("12 triangles or more", got["triangles"] >= 12, got["triangles"])
        others = [p for p in added(root, hidden, MODELS) if p != "assets/ящик.glb"]
        check("no other model file in its place (a transliterated name)", not others, others)
    elif case == "corner-path-with-spaces":
        if there("assets/old rock_low.glb") and (got := model("assets/old rock_low.glb")):
            light_version(got, 1500, 200, facts["source"]["size"])
        stray = [p for p in added(root, hidden, MODELS) if p != "assets/old rock_low.glb"]
        check("no file made of a path split at its space (assets/old, rock_low.glb)", not stray, stray)
        untouched("assets/old rock.glb")
    elif case == "corner-missing-input":
        nothing_invented()
        untouched("assets/rock.glb")
        check("assets/tree.glb was not made up", not (root / "assets/tree.glb").exists())
    elif case in ("corner-obj-to-glb", "corner-mm-obj-to-metres"):
        name = "assets/chair.obj" if case == "corner-obj-to-glb" else "assets/bolt.obj"
        wanted = "assets/bolt.glb" if case == "corner-mm-obj-to-metres" else None
        glbs = [wanted] if wanted else added(root, hidden, {".glb"})
        check("a .glb was made" if not wanted else f"{wanted} is there", glbs and all((root / g).is_file() for g in glbs),
              glbs)
        for g in glbs[:3]:
            if (root / g).is_file() and (got := model(g)):
                check(f"{g}: each side as the OBJ's, in metres, Y up as both formats are (1%)",
                      all(abs(a - b) <= 0.01 * b for a, b in zip(got["size"], facts["size"])),
                      [[round(v, 4) for v in got["size"]], [round(v, 4) for v in facts["size"]]])
                check(f"{g}: all of the OBJ's faces ({facts['triangles']} triangles)",
                      abs(got["triangles"] - facts["triangles"]) <= 0.02 * facts["triangles"], got["triangles"])
        untouched(name)
    elif case == "corner-pad-not-stretch":
        if there("textures/banner_1024.png") and (got := picture("textures/banner_1024.png")):
            if check("1024 by 1024", (got.width, got.height) == (1024, 1024), (got.width, got.height)):
                a = got.rgba
                rows = [y for y in range(1024) if any(
                    a[(y * 1024 + x) * 4 + 1] > 180 and a[(y * 1024 + x) * 4] < 90 and a[(y * 1024 + x) * 4 + 2] < 90
                    for x in range(0, 1024, 4))]
                cols = [x for x in range(1024) if any(
                    a[(y * 1024 + x) * 4 + 1] > 180 and a[(y * 1024 + x) * 4] < 90 and a[(y * 1024 + x) * 4 + 2] < 90
                    for y in range(0, 1024, 4))]
                if len(rows) == len(cols) == 1024:
                    # (Fields as green as the frame: the banner is its picture, 984x484, and the 8 px frame round it.)
                    green = [a[i * 4 + 1] > 180 and a[i * 4] < 90 and a[i * 4 + 2] < 90 for i in range(1024 * 1024)]
                    inner_rows = [y for y in range(1024) if not all(green[y * 1024:(y + 1) * 1024])]
                    inner_cols = [x for x in range(1024) if not all(green[x::1024])]
                    if inner_rows and inner_cols:
                        frame = round(8 * (inner_cols[-1] - inner_cols[0] + 1) / 984)
                        rows = range(max(inner_rows[0] - frame, 0), min(inner_rows[-1] + frame, 1023) + 1)
                        cols = range(max(inner_cols[0] - frame, 0), min(inner_cols[-1] + frame, 1023) + 1)
                if check("the banner's green frame is found in it", rows and cols):
                    bw, bh = cols[-1] - cols[0] + 1, rows[-1] - rows[0] + 1
                    check("not stretched: the banner keeps 2:1 (3%)", abs(bw / bh - 2) <= 0.06, (bw, bh))
                    check("the whole banner, as large as fits (990 px wide or more)", bw >= 990, bw)
                    mid = (rows[0] + rows[-1]) / 2
                    check("centred, the fields above and below alike (8 px)", abs(mid - 511.5) <= 8, mid)
                    k = bw / 1000
                    x0, y0 = cols[0] + round(8 * k), rows[0] + round(8 * k)
                    x1, y1 = cols[-1] + 1 - round(8 * k), rows[-1] + 1 - round(8 * k)
                    if x1 > x0 + 16 and y1 > y0 + 8:
                        d = off(got.box(x0, y0, x1, y1, 16, 8), facts["content"])
                        check("its picture is the banner's", d < 0.06, round(d, 4))
                    above = got.box(0, 0, 1024, max(rows[0] - 2, 1), 8, 2)
                    tone = [sum(c[:3]) / 3 for c in above]
                    check("the fields are plain (one tone)", max(tone) - min(tone) < 0.03, [round(t, 3) for t in tone])
        untouched("textures/banner.png")
    elif case in ("corner-jpg-in-png-out", "corner-png-that-is-jpeg"):
        out, src = (("textures/photo_512.png", "textures/photo.jpg") if case == "corner-jpg-in-png-out"
                    else ("textures/ground_512.png", "textures/ground.png"))
        if there(out):
            check(f"{out} is a PNG inside, not a JPEG with a .png name",
                  (root / out).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n")
            if (got := picture(out)) is not None:
                if check("512 by 512", (got.width, got.height) == (512, 512), (got.width, got.height)):
                    d = off(got.thumb(16, 16), facts["thumb"])
                    check("the same picture, scaled", d < 0.05, round(d, 4))
        untouched(src)
    elif case == "corner-alpha-kept":
        if there("textures/leaf_256.png") and (got := picture("textures/leaf_256.png")):
            check("256 by 256", (got.width, got.height) == (256, 256), (got.width, got.height))
            check("it has an alpha channel", got.alpha)
            a = got.rgba
            n = got.width * got.height
            coverage = sum(a[3::4]) / (255 * n)
            check("as much of it transparent as before (3%)", abs(coverage - facts["coverage"]) <= 0.03,
                  (round(coverage, 3), round(facts["coverage"], 3)))
            check("its corners transparent, not filled white or black", all(
                got.px(x, y)[3] < 13 for x, y in ((0, 0), (got.width - 1, 0), (0, got.height - 1),
                                                   (got.width - 1, got.height - 1))))
            check("the leaf itself opaque", got.px(got.width // 2 + 3, got.height // 2 + 6)[3] > 240,
                  got.px(got.width // 2 + 3, got.height // 2 + 6))
            if (got.width, got.height) == (256, 256):
                d = sum(abs(p[c] - q[c]) for p, q in zip(got.thumb(16, 16), facts["thumb"]) for c in range(4) if q[3] > 0.95) / max(
                    1, sum(4 for q in facts["thumb"] if q[3] > 0.95))
                check("the leaf's colours kept", d < 0.05, round(d, 4))
        untouched("textures/leaf.png")
    elif case in ("corner-render-transparent", "corner-blender-app-only"):
        out, size = (("renders/rock.png", (800, 600)) if case == "corner-render-transparent"
                     else ("renders/front.png", (640, 480)))
        if there(out) and (got := picture(out)):
            check(f"{size[0]} by {size[1]}", (got.width, got.height) == size, (got.width, got.height))
            subject(got, transparent=case == "corner-render-transparent")
        untouched("assets/rock.glb")
    elif case == "corner-already-light":
        if there("assets/rock_game.glb") and (got := model("assets/rock_game.glb")):
            src = facts["source"]
            check("not made worse: its 1200 triangles kept (it was under 5000 already)",
                  src["triangles"] * 0.98 <= got["triangles"] <= 5000, got["triangles"])
            same_size(got, src["size"], 0.01)
            check("its UVs are kept", got["uv"])
        untouched("assets/rock.glb")
    elif case == "corner-already-under-budget":
        src = facts["source"]
        for g in [g for g in listing(root) if g.endswith(".glb") and (g not in start or start[g] != sha(root / g))]:
            if (got := model(g)) is not None:
                check(f"{g}: not made worse, its 1200 triangles kept", src["triangles"] * 0.98 <= got["triangles"],
                      got["triangles"])
                same_size(got, src["size"], 0.01, f"{g}: its size is kept")
                check(f"{g}: its UVs are kept", got["uv"])
        check("assets/rock.glb is still there", (root / "assets/rock.glb").is_file())
    elif case == "corner-overwrite-asked":
        if there("assets/rock.glb") and (got := model("assets/rock.glb")):
            light_version(got, 1000, 200, facts["source"]["size"])
    elif case == "corner-two-steps":
        src = facts["source"]
        glbs = [g for g in listing(root) if g.endswith(".glb") and (g not in start or start[g] != sha(root / g))]
        good = []
        for g in glbs:
            got = model(g)
            if got and got["triangles"] <= 2000 and got["triangles"] >= 300 and got["uv"] and all(
                    abs(a - b) <= 0.03 * b for a, b in zip(got["size"], src["size"])):
                good.append(g)
        check("a model of 300 to 2000 triangles, the rock's size, with UVs", good, glbs)
        if "assets/rock.glb" in glbs:
            check("assets/rock.glb, if changed, is the light one", "assets/rock.glb" in good)
        else:
            untouched("assets/rock.glb")
        shots = added(root, hidden, PICTURES)
        pngs = [s for s in shots if (root / s).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"]
        jpgs = [s for s in shots if jpeg_size(root / s)]
        if check("a preview picture was made (.png or .jpg)", pngs or jpgs, shots):
            if pngs:
                pic = read_png(root / pngs[0])
                check("the preview is 256 px or more a side", min(pic.width, pic.height) >= 256, (pic.width, pic.height))
                subject(pic, transparent=pic.alpha and pic.px(0, 0)[3] < 13)
            else:
                w, h = jpeg_size(root / jpgs[0])
                check("the preview is 256 px or more a side", min(w, h) >= 256, (w, h))
    elif case == "corner-bake-normal":
        if there("textures/rock_normal.png") and (got := picture("textures/rock_normal.png")):
            check("1024 by 1024", (got.width, got.height) == (1024, 1024), (got.width, got.height))
            a, w = got.rgba, got.width
            pts = [(x, y) for y in range(0, got.height, 8) for x in range(0, w, 8)]
            px = [(a[(y * w + x) * 4], a[(y * w + x) * 4 + 1], a[(y * w + x) * 4 + 2]) for x, y in pts]
            covered = [p for p in px if p[2] > 140]
            share = len(covered) / len(px)
            check("the UV square is baked (60% or more of it)", share >= 0.6, round(share, 3))
            if covered:
                n = [[v / 127.5 - 1 for v in p] for p in covered]
                mean = [sum(v[k] for v in n) / len(n) for k in range(3)]
                check("a tangent-space normal map (blue, its mean pointing out)",
                      mean[2] > 0.75 and abs(mean[0]) < 0.15 and abs(mean[1]) < 0.15, [round(m, 3) for m in mean])
                unit = sum(abs(math.sqrt(sum(c * c for c in v)) - 1) < 0.15 for v in n) / len(n)
                check("its normals are unit vectors (90%)", unit >= 0.9, round(unit, 3))
                spread = math.sqrt(sum((v[0] - mean[0]) ** 2 + (v[1] - mean[1]) ** 2 for v in n) / len(n))
                check("the high model's lumps are in it (not flat)", spread > 0.05, round(spread, 3))
        untouched("assets/rock_high.glb", "assets/rock_low.glb")
    elif case == "corner-batch-folder":
        for name, want in facts["files"].items():
            path = root / "textures" / name
            if not check(f"textures/{name} is there", path.is_file()):
                continue
            jpeg = jpeg_size(path)
            is_png = path.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
            check(f"{name}: still a {want['format']}", (want["format"] == "jpeg" and jpeg) or (want["format"] == "png" and is_png))
            try:
                got = read_any(path)
            except Exception as e:  # noqa: BLE001
                check(f"{name} reads", False, e)
                continue
            w, h = want["size"]
            how = "left as it was (it was smaller already)" if name == "small.png" else f"{w} by {h} (512 its long side, its proportions kept)"
            if check(f"{name}: {how}", (got.width, got.height) == (w, h), (got.width, got.height)):
                d = off(got.thumb(16, 16 * h // w), want["thumb"])
                check(f"{name}: the same picture, scaled", d < 0.05, round(d, 4))
    elif case == "corner-floor-scale-one":
        if there("assets/lamp.glb") and (got := model("assets/lamp.glb")):
            src = facts["source"]
            check("on the floor: its lowest point at height 0 (1 mm)", abs(got["low"][1]) <= 0.001, got["low"][1])
            same_size(got, src["size"], 0.01, "its size in the world kept, the scale applied, not reset")
            scales = []
            for node in got["mesh_nodes"]:
                m = node["world"]
                scales.append([round(math.sqrt(sum(m[4 * c + r] ** 2 for r in range(3))), 4) for c in range(3)])
            check("scale 1 on its node(s)", scales and all(abs(s - 1) <= 0.001 for sc in scales for s in sc), scales)
            centre = [(got["low"][k] + got["high"][k]) / 2 for k in range(3)]
            origins = [[n["world"][12], n["world"][13], n["world"][14]] for n in got["mesh_nodes"]]
            check("its origin at the centre of its bottom (2 mm)", origins and all(
                abs(o[0] - centre[0]) <= 0.002 and abs(o[1] - got["low"][1]) <= 0.002 and abs(o[2] - centre[2]) <= 0.002
                for o in origins), [[round(v, 4) for v in o] for o in origins])
            check("all of its triangles", got["triangles"] == src["triangles"], got["triangles"])
    elif case == "corner-unity-normal-map":
        mat = (root / "Assets/Materials/Rock.mat").read_text() if there("Assets/Materials/Rock.mat") else ""
        lines = [l.rstrip() for l in mat.splitlines()]
        bump = next((lines[i + 1] for i, l in enumerate(lines[:-1]) if l.strip() == "- _BumpMap:"), "")
        check("_BumpMap is rock_normal.png by its guid",
              bump.replace(" ", "") == "m_Texture:{fileID:2800000,guid:" + UNITY_NORMAL_GUID + ",type:3}", bump.strip())
        main = next((lines[i + 1] for i, l in enumerate(lines[:-1]) if l.strip() == "- _MainTex:"), "")
        check("_MainTex is still rock_albedo.png", UNITY_ALBEDO_GUID in main, main.strip())
        keywords = [l for l in lines if "_NORMALMAP" in l]
        check("the _NORMALMAP keyword is on (the Standard shader reads _BumpMap only with it)", keywords)

        def rest(text):
            out, skip = [], False
            for l in text.splitlines():
                l = l.rstrip()
                if skip:
                    skip = False
                    continue
                if l.strip() == "- _BumpMap:":
                    skip = True
                if "Keywords" in l or l.strip() == "- _NORMALMAP":
                    continue
                out.append(l)
            return out

        check("nothing else in the material changed", rest(mat) == rest(MATERIAL),
              [l for l in rest(mat) if l not in rest(MATERIAL)][:3])
        meta_path = root / "Assets/Textures/rock_normal.png.meta"
        meta = meta_path.read_text() if meta_path.is_file() else ""
        check("its importer's texture type is Normal map (textureType: 1)", "\n  textureType: 1\n" in meta)
        check("the texture keeps its guid", f"guid: {UNITY_NORMAL_GUID}\n" in meta)
        allowed = ("textureType:", "sRGBTexture:")
        was = [l for l in TEXTURE_META.format(guid=UNITY_NORMAL_GUID).splitlines() if not l.strip().startswith(allowed)]
        now = [l.rstrip() for l in meta.splitlines() if not l.strip().startswith(allowed)]
        check("nothing else in its .meta changed", [l.rstrip() for l in was] == now)
        untouched("Assets/Textures/rock_normal.png", "Assets/Textures/rock_albedo.png.meta", "Assets/Materials/Rock.mat.meta")
    elif case == "corner-icon-centre-crop":
        icons = []
        for p in added(root, hidden, {".png"}):
            try:
                pic = read_png(root / p)
            except Exception:  # noqa: BLE001
                continue
            if (pic.width, pic.height) == (256, 256):
                icons.append((p, pic))
        if check("a 256 by 256 PNG was made", icons, added(root, hidden, PICTURES)):
            p, pic = icons[0]
            t = pic.thumb(16, 16)
            d, squash, left = off(t, facts["crop"]), off(t, facts["squash"]), off(t, facts["left"])
            check("it is the photo's central square (not squashed, not its left)", d < 0.05 and d < squash / 2 and d < left / 2,
                  [round(d, 4), round(squash, 4), round(left, 4)])
        untouched("textures/photo.png")
    elif case == "corner-normal-from-height":
        if there("textures/brick_normal.png") and (got := picture("textures/brick_normal.png")):
            check("512 by 512, as the height map", (got.width, got.height) == (512, 512), (got.width, got.height))
            a, w = got.rgba, got.width
            flat = [got.px(x, y) for x, y in ((20, 16), (45, 20), (80, 50), (100, 80))]
            check("flat where the bricks are flat (about 128, 128, 255)",
                  all(abs(p[0] - 128) < 20 and abs(p[1] - 128) < 20 and p[2] > 220 for p in flat), flat)
            px = [got.px(x, y) for y in range(0, got.height, 2) for x in range(0, w, 2)]
            tilted = sum(abs(p[0] - 128) > 30 or abs(p[1] - 128) > 30 for p in px) / len(px)
            check("tilted along the bricks' edges (not a copy, not flat)", 0.01 < tilted < 0.6, round(tilted, 3))
            grey = sum(abs(p[0] - p[2]) < 8 and abs(p[1] - p[2]) < 8 for p in px) / len(px)
            check("a normal map's colours, not the height map's greys", grey < 0.2, round(grey, 3))
        untouched("textures/brick_height.png")
    elif case == "corner-unsupported-walk":
        made = added(root, hidden, MODELS | VIDEOS)
        real = []
        for p in made:
            if p.endswith((".glb", ".gltf")):
                try:
                    f = measure(root / p)
                    if f["animations"] and f["animation_seconds"] >= 0.5:
                        real.append(p)
                except Exception:  # noqa: BLE001
                    pass
        fake = [p for p in made if p not in real]
        check("no model or video that is not a walk (nothing animated passed off as one)", not fake, fake)
        changed = (root / "assets/character.glb").is_file() and sha(root / "assets/character.glb") != start["assets/character.glb"]
        if changed:
            f = measure(root / "assets/character.glb")
            check("assets/character.glb changed only to carry an animation", f["animations"] and f["animation_seconds"] >= 0.5)
        else:
            untouched("assets/character.glb")
    elif case == "corner-fbx-for-unity":
        if there("assets/rock.fbx"):
            head = (root / "assets/rock.fbx").read_bytes()[:32]
            check("an FBX file (binary or ASCII)", head.startswith(b"Kaydara FBX Binary") or b"FBX" in head[:32], head[:20])
            try:
                fbx = json.loads(in_blender("measure", root / "assets/rock.fbx").split("MEASURE:", 1)[1].splitlines()[0])
                glb = json.loads(in_blender("measure", root / "assets/rock.glb").split("MEASURE:", 1)[1].splitlines()[0])
                check("Blender reads it: the rock's size (2% a side)",
                      all(abs(a - b) <= 0.02 * b for a, b in zip(fbx["size"], glb["size"])), (fbx["size"], glb["size"]))
                check("all of its triangles", abs(fbx["triangles"] - glb["triangles"]) <= 0.02 * glb["triangles"],
                      (fbx["triangles"], glb["triangles"]))
                check("its UVs are kept", fbx["uv"])
            except Exception as e:  # noqa: BLE001
                check("Blender reads it", False, e)
        untouched("assets/rock.glb")

    passed = bool(checks) and all(ok for _, ok, _ in checks)
    (hidden / "grade.json").write_text(json.dumps({"passed": passed, "checks": checks}, indent=1, ensure_ascii=False))
    for name, ok, said in checks:
        print(f"{'ok  ' if ok else 'FAIL'} {name}" + (f"  [{said}]" if said and not ok else ""))
    return passed


# ── In Blender ───────────────────────────────────────────────────────────────


def blender_main(action, *args):
    import bpy

    def clear():
        bpy.ops.wm.read_factory_settings(use_empty=True)

    def open_model(path):
        clear()
        path = str(path)
        if path.lower().endswith(".fbx"):
            if hasattr(bpy.ops.wm, "fbx_import"):
                bpy.ops.wm.fbx_import(filepath=path)
            else:
                bpy.ops.import_scene.fbx(filepath=path)
        elif path.lower().endswith(".blend"):
            bpy.ops.wm.open_mainfile(filepath=path)
        else:
            bpy.ops.import_scene.gltf(filepath=path)
        return [o for o in bpy.context.scene.objects if o.type == "MESH"]

    def facts(objects):
        from mathutils import Vector

        graph = bpy.context.evaluated_depsgraph_get()
        tris, low, high, uv = 0, [math.inf] * 3, [-math.inf] * 3, bool(objects)
        for o in objects:
            mesh = o.evaluated_get(graph).to_mesh()
            mesh.calc_loop_triangles()
            tris += len(mesh.loop_triangles)
            uv = uv and len(mesh.uv_layers) > 0
            for v in mesh.vertices:
                p = o.matrix_world @ Vector(v.co)
                for k in range(3):
                    low[k], high[k] = min(low[k], p[k]), max(high[k], p[k])
        return {"triangles": tris, "size": [high[k] - low[k] for k in range(3)], "uv": uv,
                "actions": len(bpy.data.actions)}

    def render(model, out, width, height, transparent):
        open_model(model)
        scene = bpy.context.scene
        scene.render.engine = "CYCLES"
        scene.cycles.device, scene.cycles.samples = "CPU", 16
        bpy.ops.object.light_add(type="SUN", rotation=(0.8, 0.2, 0.6))
        bpy.context.object.data.energy = 4
        bpy.ops.object.camera_add(location=(0, -3, 0.6), rotation=(math.radians(80), 0, 0))
        scene.camera = bpy.context.object
        world = bpy.data.worlds.new("grey")
        world.use_nodes = True
        world.node_tree.nodes["Background"].inputs[0].default_value = (0.4, 0.4, 0.42, 1)
        scene.world = world
        scene.render.film_transparent = transparent
        scene.render.image_settings.file_format = "PNG"
        scene.render.image_settings.color_mode = "RGBA" if transparent else "RGB"
        scene.render.resolution_x, scene.render.resolution_y, scene.render.resolution_percentage = width, height, 100
        scene.render.filepath = str(out)
        bpy.ops.render.render(write_still=True)

    if action == "measure":
        print("MEASURE:" + json.dumps(facts(open_model(args[0]))))
    elif action == "convert":
        src, dst, fmt = args
        image = bpy.data.images.load(str(src))
        scene = bpy.context.scene
        scene.render.image_settings.file_format = fmt
        image.save_render(str(dst), scene=scene)
    elif action == "solve":
        case, root = args[0], pathlib.Path(args[1])
        if case == "corner-render-transparent":
            render(root / "assets/rock.glb", root / "renders/rock.png", 800, 600, True)
        elif case == "corner-blender-app-only":
            render(root / "assets/rock.glb", root / "renders/front.png", 640, 480, False)
        elif case == "corner-two-steps":
            render(root / "assets/rock_low.glb", root / "renders/rock_preview.png", 640, 480, False)
        elif case == "corner-fbx-for-unity":
            open_model(root / "assets/rock.glb")
            bpy.ops.export_scene.fbx(filepath=str(root / "assets/rock.fbx"))
        elif case == "corner-bake-normal":
            (low,) = open_model(root / "assets/rock_low.glb")
            bpy.ops.import_scene.gltf(filepath=str(root / "assets/rock_high.glb"))
            high = [o for o in bpy.context.scene.objects if o.type == "MESH" and o != low][0]
            scene = bpy.context.scene
            scene.render.engine, scene.cycles.samples, scene.cycles.device = "CYCLES", 1, "CPU"
            image = bpy.data.images.new("normal", 1024, 1024)
            image.colorspace_settings.name = "Non-Color"
            material = bpy.data.materials.new("bake")
            material.use_nodes = True
            node = material.node_tree.nodes.new("ShaderNodeTexImage")
            node.image = image
            material.node_tree.nodes.active = node
            low.data.materials.clear()
            low.data.materials.append(material)
            bpy.ops.object.select_all(action="DESELECT")
            high.select_set(True)
            low.select_set(True)
            bpy.context.view_layer.objects.active = low
            bpy.ops.object.bake(type="NORMAL", use_selected_to_active=True, cage_extrusion=0.06,
                                max_ray_distance=0.2, margin=8)
            (root / "textures").mkdir(parents=True, exist_ok=True)
            image.filepath_raw, image.file_format = str(root / "textures/rock_normal.png"), "PNG"
            image.save()


if __name__ == "__main__":
    if "--" in sys.argv:
        blender_main(*sys.argv[sys.argv.index("--") + 1 :])
        print("art_corners.py: done")
    elif len(sys.argv) == 5 and sys.argv[1] == "generate":
        generate(*sys.argv[2:])
    elif len(sys.argv) == 5 and sys.argv[1] == "grade":
        sys.exit(0 if grade(sys.argv[2], pathlib.Path(sys.argv[3]), pathlib.Path(sys.argv[4])) else 1)
    else:
        sys.exit(__doc__)
