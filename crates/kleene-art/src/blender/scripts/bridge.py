# kleene's bridge into the Blender a person has open: their kleene sees the scene, the selection and the viewport,
# and runs Python here, in the file they are working on. Installed by `kleene art install`, which writes the
# secret beside it (token.json): this add-on answers only a program that proves it holds the same secret, and
# proves the same of itself first, so no other program of the computer is listened to (kleene's ADR 0011).
#
# It listens on 127.0.0.1, on the first free port of 18770-18779 (one for each Blender open), from Blender's own
# timer: every request is answered on Blender's main thread, between two redraws, where bpy may be used.
bl_info = {
    "name": "kleene bridge",
    "author": "kleene",
    "version": (1, 0, 0),
    "blender": (3, 6, 0),
    "category": "Development",
    "description": "Lets your kleene see this Blender (scene, selection, viewport) and work in it",
}
VERSION = 1
# (Raised with every change of this file: kleene replaces an installed bridge by a later one only.)
# kleene-bridge-build: 1

import contextlib
import hashlib
import hmac
import io
import json
import os
import secrets
import socket
import time
import traceback

import bpy

PORTS = range(18770, 18780)
_link = {"server": None, "port": 0, "clients": [], "said": "not started"}
_kept = {"changed": None, "token": None}


def _secret():
    """The secret beside the add-on: read when its file changed, not at every tick."""
    path = os.path.join(os.path.dirname(__file__), "token.json")
    try:
        changed = os.stat(path).st_mtime_ns
        if changed != _kept["changed"]:
            with open(path) as kept:
                token = json.load(kept).get("token", "")
            _kept.update(changed=changed, token=token if len(token) >= 32 else None)
    except Exception:
        _kept.update(changed=None, token=None)
    return _kept["token"]


def _mac(secret, text):
    return hmac.new(secret.encode(), text.encode(), hashlib.sha256).hexdigest()


def _window():
    windows = bpy.context.window_manager.windows
    return windows[0] if windows else None


def _view():
    """The window, area and region of the largest 3D viewport open: what the person looks at."""
    best = None
    for window in bpy.context.window_manager.windows:
        for area in window.screen.areas:
            if area.type != "VIEW_3D":
                continue
            region = next((r for r in area.regions if r.type == "WINDOW"), None)
            if region and (best is None or area.width * area.height > best[1].width * best[1].height):
                best = (window, area, region)
    return best


def _state():
    window = _window()
    scene = window.scene if window else bpy.data.scenes[0]
    layer = window.view_layer if window else scene.view_layers[0]
    active = layer.objects.active
    mode = active.mode if active else "OBJECT"
    objects = []
    for obj in list(scene.objects)[:400]:
        told = {
            "name": obj.name,
            "type": obj.type,
            "selected": obj.select_get(view_layer=layer),
            "hidden": obj.hide_get(view_layer=layer),
            "size": [round(v, 5) for v in obj.dimensions],
            "at": [round(v, 5) for v in obj.matrix_world.translation],
            "parent": obj.parent.name if obj.parent else None,
            "modifiers": [m.type for m in obj.modifiers],
            "materials": [s.material.name for s in obj.material_slots if s.material],
        }
        if obj.type == "MESH":
            told["triangles"] = sum(len(p.vertices) - 2 for p in obj.data.polygons)
        objects.append(told)
    edit = None
    if active and active.type == "MESH" and mode == "EDIT":
        active.update_from_editmode()
        mesh = active.data
        edit = {"vertices": mesh.total_vert_sel, "edges": mesh.total_edge_sel, "faces": mesh.total_face_sel}
    seen = None
    view = _view()
    if view:
        space = view[1].spaces.active
        seen = {
            "shading": space.shading.type,
            "perspective": space.region_3d.view_perspective,
            "local_view": bool(space.local_view),
            "pixels": [view[2].width, view[2].height],
        }
    return {
        "version": VERSION,
        "blender": bpy.app.version_string,
        "pid": os.getpid(),
        "file": bpy.data.filepath,
        "unsaved": bool(bpy.data.is_dirty),
        "scene": scene.name,
        "frame": scene.frame_current,
        "frames": [scene.frame_start, scene.frame_end],
        "unit": scene.unit_settings.scale_length,
        "engine": scene.render.engine,
        "camera": scene.camera.name if scene.camera else None,
        "mode": mode,
        "active": active.name if active else None,
        "edit_selection": edit,
        "objects": objects,
        "more_objects": max(len(scene.objects) - 400, 0),
        "viewport": seen,
    }


def _look(path):
    """The viewport as the person sees it, written as a picture at `path`."""
    view = _view()
    if not view:
        raise RuntimeError("no 3D viewport is open in this Blender")
    window, area, region = view
    with bpy.context.temp_override(window=window, area=area, region=region):
        try:
            bpy.ops.screen.screenshot_area(filepath=path)
            if os.path.isfile(path):
                return
        except Exception:
            pass
        # (Where the window cannot be read, the viewport drawn again: the same view, without the interface.)
        render = window.scene.render
        kept = (render.filepath, render.image_settings.file_format, render.resolution_x, render.resolution_y,
                render.resolution_percentage)
        try:
            render.filepath, render.image_settings.file_format = path, "PNG"
            render.resolution_x, render.resolution_y, render.resolution_percentage = region.width, region.height, 100
            bpy.ops.render.opengl(write_still=True, view_context=True)
        finally:
            (render.filepath, render.image_settings.file_format, render.resolution_x, render.resolution_y,
             render.resolution_percentage) = kept


def _held():
    """How many of each kind of data the file holds, and each scene's frame: what a change shows in when the
    scene's own update does not see it (a material nothing wears yet, another frame)."""
    kinds = (getattr(bpy.data, name) for name in dir(bpy.data) if not name.startswith("_"))
    held = [len(kind) for kind in kinds if isinstance(kind, bpy.types.bpy_prop_collection)]
    return held + [scene.frame_current for scene in bpy.data.scenes]


def _run(code):
    """Python run here, with what it printed; an undo step after it, so that one Ctrl+Z takes back what kleene
    did and nothing of the person's. Code that changed nothing leaves no step: a step marks the file as changed,
    and Blender would ask to save what was only looked at. (A change neither the scene's update nor `_held`
    shows, as the pixels of a picture, leaves none either.)"""
    said, error = io.StringIO(), None
    was = {"held": _held(), "changed": False}

    @bpy.app.handlers.persistent
    def updated(_scene, depsgraph):
        was["changed"] = was["changed"] or len(depsgraph.updates) > 0

    @bpy.app.handlers.persistent
    def loaded(*_):
        # (A file opened by the code is as it is on the disk, and its undo begins anew.)
        was.update(held=_held(), changed=False)

    def work():
        nonlocal error
        with contextlib.redirect_stdout(said), contextlib.redirect_stderr(said):
            try:
                exec(compile(code, "<kleene>", "exec"), {"bpy": bpy, "__name__": "__kleene__"})
            except BaseException:
                error = traceback.format_exc(limit=-6)

    bpy.app.handlers.depsgraph_update_post.append(updated)
    bpy.app.handlers.load_post.append(loaded)
    try:
        view = _view()
        if view:
            with bpy.context.temp_override(window=view[0], area=view[1], region=view[2]):
                work()
        else:
            work()
        # (What the code changed is told to `updated` now, not at the next redraw.)
        with contextlib.suppress(Exception):
            for window in bpy.context.window_manager.windows:
                window.view_layer.update()
    finally:
        bpy.app.handlers.depsgraph_update_post.remove(updated)
        bpy.app.handlers.load_post.remove(loaded)
    if not was["changed"] and was["held"] == _held():
        return {"said": said.getvalue()[-20000:], "error": error}
    # (Pushed with the viewport as its context: without one Blender has no window to keep the step for. Found
    # anew: code that opened a file left the windows found before it dead.)
    view = _view()
    try:
        if view:
            with bpy.context.temp_override(window=view[0], area=view[1], region=view[2]):
                bpy.ops.ed.undo_push(message="kleene")
        else:
            bpy.ops.ed.undo_push(message="kleene")
    except Exception as why:
        said.write("\n(no undo step was kept: %s)" % why)
    return {"said": said.getvalue()[-20000:], "error": error}


def _answer(asked):
    op = asked.get("op")
    if op == "state":
        return _state()
    if op == "look":
        _look(asked["path"])
        return {"state": _state()}
    if op == "run":
        return _run(asked.get("code", ""))
    raise RuntimeError("no such request: %r" % (op,))


def _after(client):
    """What a run is answered with: the viewport and the state once the window was drawn again."""
    done, path = client["after"]
    try:
        if path:
            try:
                _look(path)
            except Exception as why:
                done["no_picture"] = str(why)
        done["state"] = _state()
        _send(client, {"ok": done})
    except Exception as why:
        _send(client, {"error": "%s: %s" % (type(why).__name__, why)})


def _send(client, what):
    sock = client["sock"]
    sock.setblocking(True)
    sock.settimeout(5)
    sock.sendall((json.dumps(what) + "\n").encode())
    sock.setblocking(False)


def _heard(client, line, secret):
    """One line of a connection; whether it stays open."""
    asked = json.loads(line)
    port = _link["port"]
    if client["nonce"] is None:
        # (Its first words: a number of its own. This side proves itself on it, and gives one to be proved on.)
        theirs = str(asked.get("hello", ""))
        if len(theirs) < 16:
            return False
        client["nonce"] = secrets.token_hex(16)
        _send(client, {"proof": _mac(secret, "blender:%d:%s" % (port, theirs)), "nonce": client["nonce"],
                       "version": VERSION})
        return True
    expected = _mac(secret, "kleene:%d:%s" % (port, client["nonce"]))
    if not hmac.compare_digest(str(asked.get("proof", "")), expected):
        return False
    try:
        answer = _answer(asked)
        if asked.get("op") == "run":
            # (Answered at the next tick: the window is drawn between two, and until then shows what was there
            # before the code.)
            for window in bpy.context.window_manager.windows:
                for area in window.screen.areas:
                    area.tag_redraw()
            client["after"] = (answer, asked.get("path"))
            return True
        _send(client, {"ok": answer})
    except Exception as why:
        _send(client, {"error": "%s: %s" % (type(why).__name__, why)})
    return False


def _drop(client):
    with contextlib.suppress(Exception):
        client["sock"].close()
    if client in _link["clients"]:
        _link["clients"].remove(client)


def _tick():
    # (A timer that raises is never called again: whatever goes wrong with one connection, the next is heard.)
    try:
        return _heard_all()
    except Exception:
        traceback.print_exc()
        return 0.5


MOST_CLIENTS = 8


def _heard_all():
    server, secret = _link["server"], _secret()
    if server is None:
        return None
    try:
        while True:
            sock, _ = server.accept()
            sock.setblocking(False)
            # (No more than a few at once: the oldest gives its place.)
            while len(_link["clients"]) >= MOST_CLIENTS:
                _drop(_link["clients"][0])
            _link["clients"].append({"sock": sock, "buf": b"", "nonce": None, "born": time.monotonic()})
    except (BlockingIOError, OSError):
        pass
    for client in list(_link["clients"]):
        if client.get("after"):
            with contextlib.suppress(Exception):
                _after(client)
            _drop(client)
            continue
        try:
            data = client["sock"].recv(1 << 20)
            if data == b"":
                _drop(client)
                continue
            client["buf"] += data
        except BlockingIOError:
            pass
        except OSError:
            _drop(client)
            continue
        # (Before the greeting nothing long is kept: a greeting is a line of a hundred bytes.)
        most = (8 << 20) if client["nonce"] else 1024
        if secret is None or len(client["buf"]) > most or time.monotonic() - client["born"] > 30:
            _drop(client)
            continue
        while b"\n" in client["buf"]:
            line, client["buf"] = client["buf"].split(b"\n", 1)
            try:
                stays = _heard(client, line, secret)
            except Exception:
                stays = False
            if not stays:
                _drop(client)
            if not stays or client.get("after"):
                break
    return 0.1


def _start():
    if _secret() is None:
        _link["said"] = "no secret beside the add-on: run `kleene art install` again"
        return
    for port in PORTS:
        server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        try:
            server.bind(("127.0.0.1", port))
            server.listen(8)
            server.setblocking(False)
        except OSError:
            server.close()
            continue
        _link.update(server=server, port=port, said="listening for your kleene on 127.0.0.1:%d" % port)
        bpy.app.timers.register(_tick, first_interval=0.2, persistent=True)
        return
    _link["said"] = "no free port of 18770-18779: ten Blenders are open with it already"


def _stop():
    if bpy.app.timers.is_registered(_tick):
        bpy.app.timers.unregister(_tick)
    for client in list(_link["clients"]):
        _drop(client)
    if _link["server"] is not None:
        _link["server"].close()
    _link.update(server=None, port=0, said="stopped")


class KleeneBridge(bpy.types.AddonPreferences):
    bl_idname = __name__

    def draw(self, _context):
        self.layout.label(text="kleene bridge: " + _link["said"])
        self.layout.label(text="Only your own kleene is answered: both prove the secret `kleene art install` wrote.")


def register():
    bpy.utils.register_class(KleeneBridge)
    # (Without a window Blender is a script's own, started by kleene or by the person: nothing to look into.)
    if not bpy.app.background:
        _start()


def unregister():
    _stop()
    bpy.utils.unregister_class(KleeneBridge)
