# Puts kleene's bridge among the person's Blender add-ons, turns it on and keeps it on.
# blender -b --python-exit-code 1 --python install.py -- <bridge.py> <file holding the token>
# (The secret is read from a file of the person's alone: a command line is seen by every program of the computer.)
# Run with the person's own settings (no --factory-startup): it is their Blender that gets the add-on.
import bpy, os, sys, json, shutil

source, held = sys.argv[sys.argv.index("--") + 1:][:2]
with open(held) as kept_in:
    token = kept_in.read().strip()
addons = bpy.utils.user_resource("SCRIPTS", path="addons", create=True)
folder = os.path.join(addons, "kleene_bridge")
os.makedirs(folder, exist_ok=True)
shutil.copyfile(source, os.path.join(folder, "__init__.py"))
kept = os.path.join(folder, "token.json")
with open(os.open(kept, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as out:
    json.dump({"token": token}, out)
os.chmod(kept, 0o600)
import addon_utils
# (A Blender that never had an add-on of the person's had no such folder when it started, and does not look in it.)
if addons not in sys.path:
    sys.path.append(addons)
addon_utils.modules_refresh()
if addon_utils.enable("kleene_bridge", default_set=True, persistent=True) is None:
    raise SystemExit("kleene: Blender did not turn the add-on on")
if "kleene_bridge" not in bpy.context.preferences.addons:
    raise SystemExit("kleene: the add-on is not among those turned on")
bpy.ops.wm.save_userpref()
print("KLEENE_INSTALLED " + folder)
