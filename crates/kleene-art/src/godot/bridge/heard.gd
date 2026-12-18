@tool
extends Logger
## What the engine printed and failed with while kleene's code ran: the bridge has it kept from `begin` to `end`.
## (A script of its own, loaded only where the engine has a Logger: Godot 4.5 and later.)

var _keeping := false
var _printed := ""
var _failed := ""
var _lock := Mutex.new()


func begin() -> void:
	_lock.lock()
	_keeping = true
	_printed = ""
	_failed = ""
	_lock.unlock()


func end() -> Dictionary:
	_lock.lock()
	_keeping = false
	var heard := {"printed": _printed.strip_edges(), "failed": _failed.strip_edges()}
	_lock.unlock()
	return heard


func _log_message(message: String, error: bool) -> void:
	_lock.lock()
	if _keeping:
		if error:
			_failed += message
		else:
			_printed += message
	_lock.unlock()


func _log_error(function: String, file: String, line: int, code: String, rationale: String, _editor_notify: bool, error_type: int, _script_backtraces: Array) -> void:
	_lock.lock()
	# (A warning is not a failure.)
	if _keeping and error_type != ERROR_TYPE_WARNING:
		var what := rationale if not rationale.is_empty() else code
		_failed += "%s (%s:%d, in %s)\n" % [what, file, line, function]
	_lock.unlock()
