//! The Godot editor a person has open, seen and worked in by their kleene: the scene being edited, the nodes
//! selected, the main screen as it is on their screen, and `GDScript` run in the editor. A plugin of the project's
//! (`bridge/`, put there by `kleene art install godot`) listens on the loopback, and the two prove one secret to
//! each other before anything is asked ([`crate::bridge`], ADR 0011). The secret is kept in the person's settings
//! folder alone: nothing of it lies in the project, which others share.

use crate::bridge::{Link, Refused};
use crate::product::{Editor, Ran, Seen};
use kleene_core::Interrupt;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// The plugin's files, as written into a project's `addons/kleene_bridge/`.
const FILES: &[(&str, &str)] = &[
    ("plugin.cfg", include_str!("bridge/plugin.cfg")),
    ("bridge.gd", include_str!("bridge/bridge.gd")),
    ("heard.gd", include_str!("bridge/heard.gd")),
];
const PLUGIN: &str = "res://addons/kleene_bridge/plugin.cfg";

/// How kleene and its bridge in a Godot editor find and know each other.
pub const LINK: Link = Link {
    name: "godot",
    title: "Godot",
    ports: 18780..18790,
    token: "godot-token",
    version: 1,
    open: "project",
    install: "kleene art install godot",
    without: "Without it, read the project with `godot_check` and run Godot without its window with `godot_run`.",
};

/// A project's settings with the bridge among the plugins turned on.
fn turned_on(settings: &str) -> String {
    if settings.contains(PLUGIN) {
        return settings.to_string();
    }
    let listed = "enabled=PackedStringArray(";
    let section = settings.find("[editor_plugins]");
    match section.and_then(|at| settings[at..].find(listed).map(|found| at + found + listed.len())) {
        Some(at) => {
            let others = !settings[at..].trim_start().starts_with(')');
            format!("{}\"{PLUGIN}\"{}{}", &settings[..at], if others { ", " } else { "" }, &settings[at..])
        }
        None => match section {
            Some(at) => {
                let after = at + "[editor_plugins]".len();
                format!("{}\n\n{listed}\"{PLUGIN}\"){}", &settings[..after], &settings[after..])
            }
            None => format!("{}\n\n[editor_plugins]\n\n{listed}\"{PLUGIN}\")\n", settings.trim_end()),
        },
    }
}

/// Puts the bridge into the Godot project at `project` and turns it on; where it was written.
pub fn install(project: &Path) -> Result<String, String> {
    if !super::is_project(project) {
        return Err(format!(
            "{} is not a Godot project (no project.godot): run `kleene art install godot` in the project's folder, \
             or with `--root`. The bridge is a plugin of the project's.",
            project.display()
        ));
    }
    // (Made now, so that the plugin finds it at the editor's next start.)
    LINK.secret()?;
    let folder = project.join("addons/kleene_bridge");
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for (name, text) in FILES {
        std::fs::write(folder.join(name), text).map_err(|e| format!("{name}: {e}"))?;
    }
    // (Where the secret is, for an editor that is started without kleene's environment: in `.godot`, the editor's
    // own folder of this project on this computer, which is not shared.)
    let own = project.join(".godot");
    std::fs::create_dir_all(&own).map_err(|e| format!("{}: {e}", own.display()))?;
    let kept = crate::bridge::config_dir();
    let kept = kept.canonicalize().unwrap_or(kept);
    std::fs::write(own.join("kleene_bridge"), kept.to_string_lossy().as_bytes())
        .map_err(|e| format!(".godot/kleene_bridge: {e}"))?;
    let file = project.join("project.godot");
    let settings = std::fs::read_to_string(&file).map_err(|e| format!("project.godot: {e}"))?;
    let with = turned_on(&settings);
    if with != settings {
        std::fs::write(&file, with).map_err(|e| format!("project.godot: {e}"))?;
    }
    Ok(folder.display().to_string())
}

/// Godot as an editor kleene has a bridge for.
pub struct Godot;

fn refused(why: Refused) -> String {
    match why {
        Refused::Failed(why) => format!("Godot: {why}"),
        Refused::Busy => "The open Godot did not answer in time: it is still at work (what was asked may yet be done there). Look again when it is done.".to_string(),
        _ => "The open Godot stopped answering (it is busy, or was closed).".to_string(),
    }
}

fn number(value: &Value) -> String {
    let value = value.as_f64().unwrap_or(0.0);
    // (Metres in 3D, pixels in 2D: said as the editor shows them.)
    if value.fract().abs() < 0.0005 { format!("{value:.0}") } else { format!("{value:.3}") }
}

fn numbers(values: &Value) -> String {
    values.as_array().into_iter().flatten().map(number).collect::<Vec<_>>().join(", ")
}

/// What a Godot editor's state says to the model.
pub fn told(state: &Value) -> String {
    let text = |key: &str| state[key].as_str().unwrap_or_default();
    let mut lines = vec![format!(
        "Godot {} has open the project {} at {}; the scene edited: {}{}.",
        text("godot"),
        if text("name").is_empty() { "(unnamed)" } else { text("name") },
        LINK.named(state),
        if text("scene").is_empty() { "none saved (a new scene, or no scene open)" } else { text("scene") },
        if state["playing"] == true { "; the game is running from the editor" } else { "" },
    )];
    let open: Vec<&str> = state["open_scenes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if open.len() > 1 {
        lines.push(format!("Scenes open in tabs: {}.", open.join(", ")));
    }
    let screen = match text("screen") {
        "3d" => "the 3D view",
        "2d" => "the 2D view",
        _ => "neither the 3D nor the 2D view (a script, or another screen): the picture is of the whole window",
    };
    lines.push(format!("On its main screen: {screen}."));
    let nodes = state["nodes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let more = state["more_nodes"].as_u64().unwrap_or(0);
    let selected = nodes.iter().filter(|n| n["selected"] == true).count();
    lines.push(format!("{} node(s) in the scene, {selected} selected (marked *):", nodes.len() as u64 + more));
    // (In the tree's order, which is what a path means; the selected are marked, not moved.)
    for node in nodes.iter().take(80) {
        let mut line = format!(
            "{} {} ({})",
            if node["selected"] == true { "*" } else { "-" },
            node["path"].as_str().unwrap_or("?"),
            node["type"].as_str().unwrap_or("?")
        );
        if node["at"].is_array() {
            line.push_str(&format!(" at {}", numbers(&node["at"])));
        }
        if node["size"].is_array() {
            line.push_str(&format!(", size {}", numbers(&node["size"])));
        }
        for (key, what) in [("script", "script"), ("scene", "an instance of")] {
            if let Some(path) = node[key].as_str().filter(|p| !p.is_empty()) {
                line.push_str(&format!("; {what} {path}"));
            }
        }
        if node["hidden"] == true {
            line.push_str("; hidden");
        }
        lines.push(line);
    }
    if nodes.len() > 80 || more > 0 {
        lines.push(format!("- and {} more", nodes.len().saturating_sub(80) as u64 + more));
    }
    lines.join("\n")
}

fn seen(state: &Value) -> Seen {
    let selected: Vec<&str> = state["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["selected"] == true)
        .filter_map(|n| n["path"].as_str())
        .collect();
    let scene = state["scene"].as_str().filter(|s| !s.is_empty()).unwrap_or("a new scene");
    let on = if selected.is_empty() { scene.to_string() } else { format!("{scene}, {}", selected.join(", ")) };
    Seen { told: told(state), on }
}

impl Editor for Godot {
    fn name(&self) -> &'static str {
        "godot"
    }

    fn title(&self) -> &'static str {
        "Godot"
    }

    fn install(&self, project: &Path, _timeout: Duration, _interrupt: &Interrupt) -> Result<Vec<String>, String> {
        let folder = install(project)?;
        Ok(vec![
            format!("kleene's bridge is a plugin of this project and turned on: {folder}"),
            "Open the project in Godot again (an editor already open: Project > Reload Current Project).".into(),
            "Then kleene sees the editor you have open: the scene, your selection and its main screen,".into(),
            "and works in it. Only your own kleene is answered: the plugin and kleene prove one secret to".into(),
            "each other, kept in your settings folder and nowhere in the project.".into(),
            "The plugin is the project's: commit addons/kleene_bridge with it, or leave it out of the".into(),
            "repository; a person without kleene's secret gets a plugin that listens to nobody.".into(),
            "To take it away: Project > Project Settings > Plugins, and remove addons/kleene_bridge.".into(),
        ])
    }

    fn chooser(&self) -> &'static str {
        "project"
    }

    fn look(&self, which: Option<&str>, shot: &Path) -> Result<Seen, String> {
        let (open, secret) = LINK.chosen(which)?;
        let request = json!({"op": "look", "path": shot});
        let answer = LINK.ask(open.port, &secret, &request, Duration::from_secs(60)).map_err(refused)?;
        Ok(seen(&answer["state"]))
    }

    fn run(&self, which: Option<&str>, code: &str, shot: &Path, wait: Duration) -> Result<Ran, String> {
        let (open, secret) = LINK.chosen(which)?;
        let request = json!({"op": "run", "code": code, "path": shot});
        let answer = LINK.ask(open.port, &secret, &request, wait).map_err(refused)?;
        Ok(Ran {
            said: answer["said"].as_str().unwrap_or_default().to_string(),
            error: answer["error"].as_str().map(String::from),
            seen: seen(&answer["state"]),
        })
    }

    fn undo(&self) -> &'static str {
        "Godot keeps no undo step for it unless the code makes one (`plugin.get_undo_redo()`); the scene is not \
         saved unless the code saves it."
    }

    fn about_look(&self) -> &'static str {
        "Look into the Godot editor the person has open (it needs kleene's bridge plugin in the project: `kleene art install godot`): the project, the scene being edited and the scenes open in tabs, every node of the scene with its type, place, script and whether it is selected, and the editor's main screen as they see it now (the 3D view, the 2D view or a script), as a picture. Use it when they speak of what is on their screen (\"this node\", \"the selected one\", \"the scene I have open\"). `project`: which editor, by the end of its project's path, when several are open."
    }

    fn about_live(&self) -> &'static str {
        "Run GDScript in the Godot editor the person has open, and see its main screen after. `code` is the body of a function (no `func`, no `extends`) that is given the bridge as `plugin`, an EditorPlugin: `plugin.get_editor_interface()` is the editor (`.get_edited_scene_root()`, `.get_selection().get_selected_nodes()`, `.save_scene()`, `.open_scene_from_path(path)`), `plugin.get_undo_redo()` its undo. What the code `return`s and prints comes back, and its errors as the engine logs them. A node added to the scene needs `node.owner = root` to be kept in it. Nothing is saved unless the code saves. Keep it short: the editor waits while it runs. For work that needs no open editor (an import, a batch) use `godot_run`."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_is_put_into_a_project_and_turned_on_once() {
        let on = "enabled=PackedStringArray(\"res://addons/kleene_bridge/plugin.cfg\")";
        assert_eq!(
            turned_on("[application]\nconfig/name=\"x\"\n"),
            format!("[application]\nconfig/name=\"x\"\n\n[editor_plugins]\n\n{on}\n")
        );
        let other = "[editor_plugins]\n\nenabled=PackedStringArray(\"res://addons/a/plugin.cfg\")\n\n[rendering]\n";
        let with = turned_on(other);
        assert_eq!(
            with,
            "[editor_plugins]\n\nenabled=PackedStringArray(\"res://addons/kleene_bridge/plugin.cfg\", \"res://addons/a/plugin.cfg\")\n\n[rendering]\n"
        );
        assert_eq!(turned_on(&with), with, "turned on already: left as it is");
        assert_eq!(
            turned_on("[editor_plugins]\n\nenabled=PackedStringArray()\n"),
            format!("[editor_plugins]\n\n{on}\n")
        );
        assert_eq!(
            turned_on("[editor_plugins]\n\n[rendering]\n"),
            format!("[editor_plugins]\n\n{on}\n\n[rendering]\n")
        );
        let tmp = tempfile::tempdir().unwrap();
        assert!(install(tmp.path()).unwrap_err().contains("is not a Godot project"));
    }

    #[test]
    fn an_open_godot_is_told_as_its_scene_s_tree() {
        let state = json!({
            "godot": "4.8.stable", "project": "/work/game", "name": "Game", "scene": "res://main.tscn",
            "open_scenes": ["res://main.tscn", "res://ui.tscn"], "playing": false, "screen": "3d",
            "more_nodes": 0,
            "nodes": [
                {"path": ".", "type": "Node3D", "selected": false, "script": "", "scene": "", "at": [0, 0, 0], "hidden": false},
                {"path": "Box", "type": "MeshInstance3D", "selected": true, "script": "res://player.gd", "scene": "",
                 "at": [1.5, 0, -2], "size": [1, 1, 1], "hidden": true},
                {"path": "Enemy", "type": "Node3D", "selected": false, "script": "", "scene": "res://enemy.tscn", "at": [0, 0, 4]},
            ],
        });
        assert_eq!(
            told(&state),
            "Godot 4.8.stable has open the project Game at /work/game; the scene edited: res://main.tscn.\n\
             Scenes open in tabs: res://main.tscn, res://ui.tscn.\n\
             On its main screen: the 3D view.\n\
             3 node(s) in the scene, 1 selected (marked *):\n\
             - . (Node3D) at 0, 0, 0\n\
             * Box (MeshInstance3D) at 1.500, 0, -2, size 1, 1, 1; script res://player.gd; hidden\n\
             - Enemy (Node3D) at 0, 0, 4; an instance of res://enemy.tscn"
        );
        assert_eq!(seen(&state).on, "res://main.tscn, Box");
    }
}
