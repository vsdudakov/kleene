//! The Unity editor a person has open, seen and worked in by their kleene: the scene being edited, the objects
//! selected, the scene view from where they look, and C# run in the editor. A package of the project's (`bridge/`,
//! put into `Packages/com.kleene.bridge` by `kleene art install unity`, or by the first tool that finds none) listens on the loopback, and the two prove
//! one secret to each other before anything is asked ([`crate::bridge`], ADR 0011). The secret is kept in the
//! person's settings folder alone: nothing of it lies in what the project shares.

use crate::bridge::{Link, Open, Refused, excluded, no_picture, renewed, written};
use crate::product::{Editor, Ran, Seen};
use kleene_core::Interrupt;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// The package's files, as written into a project's `Packages/com.kleene.bridge/`.
const FILES: &[(&str, &str)] = &[
    ("package.json", include_str!("bridge/package.json")),
    ("Editor/Kleene.Bridge.Editor.asmdef", include_str!("bridge/Kleene.Bridge.Editor.asmdef")),
    ("Editor/KleeneBridge.cs", include_str!("bridge/KleeneBridge.cs")),
];

const FOLDER: &str = "Packages/com.kleene.bridge";

/// How kleene and its bridge in a Unity editor find and know each other.
pub const LINK: Link = Link {
    name: "unity",
    title: "Unity",
    ports: 18790..18800,
    token: "unity-token",
    version: 1,
    open: "project",
    install: "kleene art install unity",
    then: "bring Unity's window forward (an editor that has the project open compiles the package then; one that is closed takes it in when it opens the project)",
    without: "Without it, read the project with `unity_check` and run Unity without its window with `unity_run`.",
};

/// Puts the bridge into the Unity project at `project`; where it was written.
pub fn install(project: &Path) -> Result<String, String> {
    if !super::is_project(project) {
        return Err(format!(
            "{} is not a Unity project (no Assets and ProjectSettings): run `kleene art install unity` in the \
             project's folder, or with `--root`. The bridge is a package of the project's.",
            project.display()
        ));
    }
    // (Made now, so that the package finds it when the editor next loads its scripts.)
    LINK.secret()?;
    let folder = project.join(FOLDER);
    written(&folder, FILES)?;
    // (Where the secret is, for an editor that is started without kleene's environment: in `Library`, the editor's
    // own folder of this project on this computer, which is not shared.)
    let own = project.join("Library");
    std::fs::create_dir_all(&own).map_err(|e| format!("{}: {e}", own.display()))?;
    let kept = crate::bridge::config_dir();
    let kept = kept.canonicalize().unwrap_or(kept);
    std::fs::write(own.join("kleene_bridge"), kept.to_string_lossy().as_bytes())
        .map_err(|e| format!("Library/kleene_bridge: {e}"))?;
    Ok(folder.display().to_string())
}

/// Unity as an editor kleene has a bridge for.
pub struct Unity;

/// What the bridge answered, as a failure of the tool.
fn refused(why: Refused) -> String {
    match why {
        Refused::Failed(why) => format!("Unity: {why}"),
        Refused::Stopped => "Stopped.".to_string(),
        Refused::Busy => "The open Unity did not answer in time: it is still at work (compiling, importing, or what was asked may yet be done there). Look again when it is done.".to_string(),
        _ => "The open Unity stopped answering (it is loading its scripts anew, or was closed). Ask again in a moment.".to_string(),
    }
}

/// A number as the editor shows it: whole when it is, else to three places.
fn number(value: &Value) -> String {
    let value = value.as_f64().unwrap_or(0.0);
    if value.fract().abs() < 0.0005 { format!("{value:.0}") } else { format!("{value:.3}") }
}

/// A list of numbers, each as [`number`] says it.
fn numbers(values: &Value) -> String {
    values.as_array().into_iter().flatten().map(number).collect::<Vec<_>>().join(", ")
}

/// What a Unity editor's state says to the model.
pub fn told(state: &Value) -> String {
    let text = |key: &str| state[key].as_str().unwrap_or_default();
    let mut lines = vec![format!(
        "Unity {} has open the project {} at {}; the scene edited: {}{}{}{}.",
        text("unity"),
        if text("name").is_empty() { "(unnamed)" } else { text("name") },
        LINK.named(state),
        if text("scene").is_empty() { "one not saved yet" } else { text("scene") },
        if state["unsaved"] == true { " (with changes not saved)" } else { "" },
        if state["playing"] == true {
            "; the game is playing in the editor (what is changed now is lost when it stops)"
        } else {
            ""
        },
        if state["compiling"] == true { "; the editor is compiling scripts" } else { "" },
    )];
    if !text("prefab").is_empty() {
        lines.push(format!("A prefab is open for editing, and the objects below are its own: {}.", text("prefab")));
    }
    let open: Vec<&str> = state["open_scenes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if open.len() > 1 {
        lines.push(format!("Scenes loaded together: {}.", open.join(", ")));
    }
    let assets: Vec<&str> =
        state["assets_selected"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !assets.is_empty() {
        lines.push(format!("Selected in the Project window: {}.", assets.join(", ")));
    }
    lines.push(match text("view") {
        "3d" => "Its scene view is in 3D.".to_string(),
        "2d" => "Its scene view is in 2D.".to_string(),
        _ => "No scene view is open.".to_string(),
    });
    let objects = state["objects"].as_array().map(Vec::as_slice).unwrap_or_default();
    let more = state["more_objects"].as_u64().unwrap_or(0);
    let selected = objects.iter().filter(|o| o["selected"] == true).count();
    lines.push(format!("{} object(s) in the scene, {selected} selected (marked *):", objects.len() as u64 + more));
    // (The selected first: they are what the person means; then the rest, from the roots down.)
    let ordered =
        objects.iter().filter(|o| o["selected"] == true).chain(objects.iter().filter(|o| o["selected"] != true));
    for object in ordered.take(80) {
        let mut line = format!(
            "{} {} at {}",
            if object["selected"] == true { "*" } else { "-" },
            object["path"].as_str().unwrap_or("?"),
            numbers(&object["at"])
        );
        if object["size"].is_array() {
            line.push_str(&format!(", size {}", numbers(&object["size"])));
        }
        let has: Vec<&str> = object["has"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !has.is_empty() {
            line.push_str(&format!("; {}", has.join(", ")));
        }
        if let Some(missing) = object["missing_scripts"].as_u64().filter(|n| *n > 0) {
            line.push_str(&format!("; {missing} MISSING SCRIPT(S)"));
        }
        if let Some(prefab) = object["prefab"].as_str().filter(|p| !p.is_empty()) {
            line.push_str(&format!("; an instance of {prefab}"));
        }
        if object["hidden"] == true {
            line.push_str("; inactive");
        }
        lines.push(line);
    }
    if objects.len() > 80 || more > 0 {
        lines.push(format!("- and {} more", objects.len().saturating_sub(80) as u64 + more));
    }
    lines.join("\n")
}

/// What the bridge's answer shows: the editor's state, and the scene with what is selected in it.
fn seen(answer: &Value) -> Seen {
    let state = &answer["state"];
    let selected: Vec<&str> = state["objects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["selected"] == true)
        .filter_map(|o| o["path"].as_str())
        .collect();
    let scene = state["scene"].as_str().filter(|s| !s.is_empty()).unwrap_or("a new scene");
    let on = if selected.is_empty() { scene.to_string() } else { format!("{scene}, {}", selected.join(", ")) };
    Seen { told: told(state), on, no_picture: no_picture(answer) }
}

impl Editor for Unity {
    fn name(&self) -> &'static str {
        "unity"
    }

    fn title(&self) -> &'static str {
        "Unity"
    }

    fn install(&self, project: &Path, _timeout: Duration, _interrupt: &Interrupt) -> Result<Vec<String>, String> {
        let folder = install(project)?;
        Ok(vec![
            format!("kleene's bridge is a package of this project: {folder}"),
            "An editor that has the project open takes it in when it next has the window in front (it compiles".into(),
            "the package); one that is closed, when it opens the project.".into(),
            "Then kleene sees the editor you have open: the scene, your selection and the scene view,".into(),
            "and works in it. Only your own kleene is answered: the package and kleene prove one secret to".into(),
            "each other, kept in your settings folder and nowhere in what the project shares.".into(),
            "The package is the project's: commit Packages/com.kleene.bridge with it, or leave it out of the".into(),
            "repository; a person without kleene's secret gets a package that listens to nobody.".into(),
            "To take it away: delete Packages/com.kleene.bridge.".into(),
        ])
    }

    fn link(&self) -> &'static Link {
        &LINK
    }

    fn install_unasked(&self, project: &Path, _timeout: Duration, _interrupt: &Interrupt) -> Result<String, String> {
        install(project)?;
        let kept_out = if excluded(project, FOLDER) {
            ", kept out of what git offers to commit by a line in the repository's own .git/info/exclude (the person \
             removes the line to share the package)"
        } else {
            ""
        };
        Ok(format!("it is a package of this project now ({FOLDER}){kept_out}"))
    }

    fn installed(&self, project: &Path) -> bool {
        project.join("Packages/com.kleene.bridge/package.json").is_file()
    }

    fn refresh(&self, project: &Path) -> Option<String> {
        let folder = project.join(FOLDER);
        let main = "Editor/KleeneBridge.cs";
        (self.installed(project) && renewed(&folder, main, FILES)).then(|| folder.display().to_string())
    }

    fn chooser(&self) -> &'static str {
        "project"
    }

    fn look(&self, open: &Open, secret: &str, shot: &Path, interrupt: &Interrupt) -> Result<Seen, String> {
        let request = json!({"op": "look", "path": shot});
        let answer = LINK.ask(open.port, secret, &request, Duration::from_secs(60), interrupt).map_err(refused)?;
        Ok(seen(&answer))
    }

    fn run(
        &self,
        open: &Open,
        secret: &str,
        code: &str,
        shot: &Path,
        wait: Duration,
        interrupt: &Interrupt,
    ) -> Result<Ran, String> {
        let request = json!({"op": "run", "code": code, "path": shot});
        let answer = LINK.ask(open.port, secret, &request, wait, interrupt).map_err(refused)?;
        Ok(Ran {
            said: answer["said"].as_str().unwrap_or_default().to_string(),
            error: answer["error"].as_str().map(String::from),
            no_picture: no_picture(&answer),
            seen: seen(&answer),
        })
    }

    fn undo(&self) -> &'static str {
        "The person's undo takes back what the code recorded with Unity's `Undo` (`Undo.RecordObject`, `Undo.RegisterCreatedObjectUndo`, `Undo.AddComponent`), and nothing else; the scene is not saved unless the code saves it."
    }

    fn about_look(&self) -> &'static str {
        "Look into the Unity editor the person has open (through kleene's bridge package in the project, which this tool installs when it is not, in a Unity project at the root: the person then brings Unity's window forward): the project, the scene being edited and whether it has unsaved changes, a prefab open for editing, what is selected in the Project window, every object of the scene with its place, size, components, missing scripts and whether it is selected, and the scene from where their scene view looks, as a picture. Use it when they speak of what is on their screen (\"this object\", \"the selected one\", \"the scene I have open\"). `project`: which editor, by the end of its project's path, when several are open."
    }

    fn about_live(&self) -> &'static str {
        "Run C# in the Unity editor the person has open, and see its scene view after. `code` is the body of a static method (statements; no class, no `using`): UnityEngine, UnityEditor, UnityEditor.SceneManagement, UnityEngine.SceneManagement, System, System.Linq, System.IO and System.Collections.Generic are in scope, and so are the project's own scripts. `return` a value to get it back (a list comes back as its items); `Debug.Log` comes back too, and errors with their place. Record what you change so that the person can undo it: `Undo.RecordObject(obj, \"why\")` before changing an object, `Undo.RegisterCreatedObjectUndo(go, \"why\")` for one made, `Undo.AddComponent<T>(go)`, `Undo.DestroyObjectImmediate(go)`. `Selection.activeGameObject` and `Selection.gameObjects` are what they have selected. Mark a changed scene with `EditorSceneManager.MarkSceneDirty(scene)`; nothing is saved unless the code saves (`EditorSceneManager.SaveOpenScenes()`, `AssetDatabase.SaveAssets()`). Each call is compiled first, a second or two; while the editor compiles the project's scripts it answers \"ask again\". For work that needs no open editor (an import, a batch, a build) use `unity_run`."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_is_a_package_of_a_unity_project_and_of_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(install(tmp.path()).unwrap_err().contains("is not a Unity project"));
        assert!(!Unity.installed(tmp.path()));
        assert_eq!(Unity.refresh(tmp.path()), None, "nothing is installed by a refresh");
    }

    #[test]
    fn an_installed_bridge_of_an_older_kleene_is_made_this_one_s() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path();
        let script = project.join(FOLDER).join("Editor/KleeneBridge.cs");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(project.join(FOLDER).join("package.json"), "{}").unwrap();
        std::fs::write(&script, "// an older kleene's\n").unwrap();
        assert_eq!(Unity.refresh(project), Some(project.join(FOLDER).display().to_string()));
        assert_eq!(std::fs::read_to_string(&script).unwrap(), FILES[2].1);
        assert_eq!(Unity.refresh(project), None, "written once");
        let recorded = (crate::bridge::build(FILES[2].1), crate::bridge::tests::sum(FILES));
        assert_eq!(
            recorded,
            (1, 5_649_572_278_308_175_480),
            "the package changed: raise KleeneBridge.cs's kleene-bridge-build, and record both here"
        );
    }

    #[test]
    fn an_open_unity_is_told_with_what_is_selected_first() {
        let state = json!({
            "unity": "6000.7.1f1", "project": "/work/game", "name": "Game", "scene": "Assets/Main.unity",
            "unsaved": true, "open_scenes": ["Assets/Main.unity"], "prefab": "", "playing": false,
            "compiling": false, "view": "3d", "assets_selected": ["Assets/Rock.fbx"], "more_objects": 0,
            "objects": [
                {"path": "Main Camera", "selected": false, "hidden": false, "at": [0, 1, -10],
                 "has": ["Camera", "AudioListener"], "missing_scripts": 0, "prefab": ""},
                {"path": "Level/Rock", "selected": true, "hidden": true, "at": [1.5, 0, 2], "size": [2, 1, 2],
                 "has": ["MeshFilter", "MeshRenderer"], "missing_scripts": 1, "prefab": "Assets/Rock.prefab"},
            ],
        });
        assert_eq!(
            told(&state),
            "Unity 6000.7.1f1 has open the project Game at /work/game; the scene edited: Assets/Main.unity (with changes not saved).\n\
             Selected in the Project window: Assets/Rock.fbx.\n\
             Its scene view is in 3D.\n\
             2 object(s) in the scene, 1 selected (marked *):\n\
             * Level/Rock at 1.500, 0, 2, size 2, 1, 2; MeshFilter, MeshRenderer; 1 MISSING SCRIPT(S); an instance of Assets/Rock.prefab; inactive\n\
             - Main Camera at 0, 1, -10; Camera, AudioListener"
        );
        assert_eq!(seen(&json!({ "state": state })).on, "Assets/Main.unity, Level/Rock");
    }
}
