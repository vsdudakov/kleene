@tool
extends EditorPlugin
## kleene's bridge into the Godot editor a person has open: their kleene sees the scene, the selection and the
## main screen, and runs GDScript here, in the project they are working on. Put into the project by
## `kleene art install godot`.
##
## It listens on 127.0.0.1, on the first free port of 18780-18789 (one for each editor open), and answers only a
## program that proves it holds the secret of this person's kleene (`godot-token` in their settings folder,
## never in the project), proving the same of itself first (kleene's ADR 0011).

const VERSION := 1
# (Raised with every change of the plugin's files: kleene replaces an installed bridge by a later one only.)
# kleene-bridge-build: 1
const FIRST_PORT := 18780
const PORTS := 10
const MOST_NODES := 400
const MOST_CLIENTS := 8

var _server := TCPServer.new()
var _port := 0
var _clients: Array[Dictionary] = []
var _crypto := Crypto.new()
var _log: Object = null


func _enter_tree() -> void:
	if _secret().is_empty():
		push_warning("kleene bridge: no secret of your kleene was found; run `kleene art install godot` again.")
		return
	for port in range(FIRST_PORT, FIRST_PORT + PORTS):
		if _server.listen(port, "127.0.0.1") == OK:
			_port = port
			break
	if _port == 0:
		push_warning("kleene bridge: no free port of 18780-18789.")
		return
	# (What a run prints and fails with is read by a logger of the engine's, where it has one: Godot 4.5.)
	if ClassDB.class_exists("Logger"):
		var kept = load(get_script().resource_path.get_base_dir().path_join("heard.gd"))
		if kept != null:
			_log = kept.new()
			OS.call("add_logger", _log)
	set_process(true)
	print("kleene bridge: listening for your kleene on 127.0.0.1:%d" % _port)


func _exit_tree() -> void:
	for client in _clients:
		client.peer.disconnect_from_host()
	_clients.clear()
	if _server.is_listening():
		_server.stop()
	if _log != null:
		OS.call("remove_logger", _log)
		_log = null


func _secret() -> String:
	# (Where the kleene that installed this keeps it, written by it into the project's own folder of the editor's,
	# `.godot`, which is nobody else's: an editor started from the Dock knows nothing of kleene's environment.)
	var folder := ""
	var told := FileAccess.open(ProjectSettings.globalize_path("res://.godot/kleene_bridge"), FileAccess.READ)
	if told != null:
		folder = told.get_as_text().strip_edges()
	if folder.is_empty():
		folder = OS.get_environment("KLEENE_CONFIG_DIR")
	if folder.strip_edges().is_empty():
		var home := OS.get_environment("HOME")
		if home.is_empty():
			home = OS.get_environment("USERPROFILE")
		folder = home.path_join(".config/kleene")
	var kept := FileAccess.open(folder.path_join("godot-token"), FileAccess.READ)
	if kept == null:
		return ""
	var token := kept.get_as_text().strip_edges()
	return token if token.length() >= 32 else ""


func _mac(secret: String, text: String) -> String:
	return _crypto.hmac_digest(HashingContext.HASH_SHA256, secret.to_utf8_buffer(), text.to_utf8_buffer()).hex_encode()


func _process(_delta: float) -> void:
	if not _server.is_listening():
		return
	while _server.is_connection_available():
		var peer := _server.take_connection()
		# (No more than a few at once: the oldest gives its place.)
		while _clients.size() >= MOST_CLIENTS:
			_drop(_clients[0])
		_clients.append({"peer": peer, "buf": PackedByteArray(), "nonce": "", "born": Time.get_ticks_msec()})
	for client in _clients.duplicate():
		var peer: StreamPeerTCP = client.peer
		peer.poll()
		if peer.get_status() != StreamPeerTCP.STATUS_CONNECTED or Time.get_ticks_msec() - client.born > 30000:
			_drop(client)
			continue
		var waiting := peer.get_available_bytes()
		if waiting > 0:
			var got := peer.get_data(waiting)
			if got[0] != OK:
				_drop(client)
				continue
			client.buf.append_array(got[1])
		# (Before the greeting nothing long is kept: a greeting is a line of a hundred bytes.)
		if client.buf.size() > ((8 << 20) if client.nonce != "" else 1024):
			_drop(client)
			continue
		var end: int = client.buf.find(10)
		while end >= 0:
			var line: String = client.buf.slice(0, end).get_string_from_utf8()
			client.buf = client.buf.slice(end + 1)
			if not _heard(client, line):
				_drop(client)
				break
			end = client.buf.find(10)


func _drop(client: Dictionary) -> void:
	client.peer.disconnect_from_host()
	_clients.erase(client)


func _send(client: Dictionary, what: Dictionary) -> void:
	client.peer.put_data((JSON.stringify(what) + "\n").to_utf8_buffer())


## One line of a connection; whether it stays open.
func _heard(client: Dictionary, line: String) -> bool:
	var asked = JSON.parse_string(line)
	if typeof(asked) != TYPE_DICTIONARY:
		return false
	var secret := _secret()
	if secret.is_empty():
		return false
	if client.nonce == "":
		# (Its first words: a number of its own. This side proves itself on it, and gives one to be proved on.)
		var theirs := str(asked.get("hello", ""))
		if theirs.length() < 16:
			return false
		client.nonce = _crypto.generate_random_bytes(16).hex_encode()
		_send(client, {"proof": _mac(secret, "godot:%d:%s" % [_port, theirs]), "nonce": client.nonce, "version": VERSION})
		return true
	var expected := _mac(secret, "kleene:%d:%s" % [_port, client.nonce])
	var given := str(asked.get("proof", ""))
	if given.length() != expected.length() or not _crypto.constant_time_compare(given.to_utf8_buffer(), expected.to_utf8_buffer()):
		return false
	_send(client, _answer(asked))
	return false


func _answer(asked: Dictionary) -> Dictionary:
	match str(asked.get("op", "")):
		"state":
			return {"ok": _state()}
		"look":
			var none := _look(str(asked.get("path", "")))
			return {"ok": {"state": _state(), "no_picture": none}}
		"run":
			var done := _run(str(asked.get("code", "")))
			if asked.has("path"):
				done["no_picture"] = _look(str(asked.path))
			done["state"] = _state()
			return {"ok": done}
	return {"error": "no such request: %s" % str(asked.get("op", ""))}


func _state() -> Dictionary:
	var editor := get_editor_interface()
	var root := editor.get_edited_scene_root()
	var selected := editor.get_selection().get_selected_nodes()
	var nodes: Array = []
	var more := 0
	if root != null:
		var queue: Array[Node] = [root]
		while not queue.is_empty():
			var node: Node = queue.pop_front()
			# (What a scene placed inside this one holds is that scene's own, not this one's to change.)
			if node != root and node.owner != root:
				continue
			if nodes.size() >= MOST_NODES:
				more += 1
			else:
				nodes.append(_node(node, root, selected))
			queue.append_array(node.get_children())
	var shown := _shown()
	return {
		"version": VERSION,
		"godot": Engine.get_version_info().string,
		"project": ProjectSettings.globalize_path("res://").trim_suffix("/"),
		"name": str(ProjectSettings.get_setting("application/config/name", "")),
		"scene": root.scene_file_path if root != null else "",
		"open_scenes": Array(editor.get_open_scenes()),
		"playing": editor.is_playing_scene(),
		"screen": shown[0],
		"nodes": nodes,
		"more_nodes": more,
	}


func _node(node: Node, root: Node, selected: Array) -> Dictionary:
	var told := {
		"path": "." if node == root else str(root.get_path_to(node)),
		"type": node.get_class(),
		"selected": selected.has(node),
		"script": node.get_script().resource_path if node.get_script() != null else "",
		"scene": node.scene_file_path if node != root else "",
	}
	if node is Node3D:
		var at: Vector3 = node.global_position
		told["at"] = [at.x, at.y, at.z]
		told["hidden"] = not node.visible
		if node is VisualInstance3D:
			var size: Vector3 = (node.global_transform * node.get_aabb()).size
			told["size"] = [size.x, size.y, size.z]
	elif node is CanvasItem:
		told["hidden"] = not node.visible
		if node is Node2D:
			told["at"] = [node.global_position.x, node.global_position.y]
		elif node is Control:
			told["at"] = [node.global_position.x, node.global_position.y]
			told["size"] = [node.size.x, node.size.y]
	return told


## What is on the editor's main screen, and where in the window: `3d` or `2d` with the view's own place, or
## `other` (a script, the asset library) with none.
func _shown() -> Array:
	var editor := get_editor_interface()
	var views := {"3d": editor.get_editor_viewport_3d(0), "2d": editor.get_editor_viewport_2d()}
	for name in views:
		var held = views[name].get_parent() if views[name] != null else null
		if held is Control and held.is_visible_in_tree() and held.size.x >= 8 and held.size.y >= 8:
			return [name, held.get_global_rect()]
	return ["other", Rect2()]


## The editor as the person sees it, written as a picture at `path`: the 3D or the 2D view where one is on the
## main screen, else the whole window (a script being written); why not, when there is none.
func _look(path: String) -> String:
	if path.is_empty():
		return "no path to write to"
	var window := get_editor_interface().get_base_control().get_viewport().get_texture().get_image()
	if window == null or window.is_empty():
		return "the editor's window is not drawn (it is minimized, or runs without one)"
	var where: Rect2 = _shown()[1]
	if where.has_area():
		var area := Rect2i(where).intersection(Rect2i(Vector2i.ZERO, window.get_size()))
		if area.size.x >= 8 and area.size.y >= 8:
			window = window.get_region(area)
	return "" if window.save_png(path) == OK else "the picture could not be written"


## GDScript run here: the body of a function that is given this plugin as `plugin` (and so the editor:
## `plugin.get_editor_interface()`), and whose `return` comes back. What it printed and failed with is read from
## the engine's log where the engine gives one.
func _run(code: String) -> Dictionary:
	var source := "@tool\nextends RefCounted\n\nfunc run(plugin: EditorPlugin):\n"
	for line in code.split("\n"):
		source += "\t" + line + "\n"
	source += "\tpass\n"
	if _log != null:
		_log.call("begin")
	var made := GDScript.new()
	made.source_code = source
	var said := ""
	var error = null
	if made.reload() != OK:
		error = "the code does not parse as GDScript (the body of a function: no `func`, no `extends`)"
	else:
		var holder = made.new()
		var back = holder.call("run", self)
		if back != null:
			said = str(back)
	if _log != null:
		var heard: Dictionary = _log.call("end")
		if not str(heard.printed).is_empty():
			said = str(heard.printed) + ("\n" + said if not said.is_empty() else "")
		if not str(heard.failed).is_empty():
			error = (str(error) + "\n" if error != null else "") + str(heard.failed)
	return {"said": said.right(20000), "error": error}
