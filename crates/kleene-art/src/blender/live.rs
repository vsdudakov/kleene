//! The Blender a person has open, seen and worked in by their kleene: the scene, the selection and the viewport
//! as they are on the screen, and Python run in the file being worked on. A bridge add-on in that Blender
//! (`blender/bridge.py`, put there by `kleene art install`) listens on the loopback; the two prove one secret to
//! each other before anything is asked (ADR 0022), as kleene and its browser extension do. [`Blender`] is this
//! as the [`Editor`] the tools are made from.

use crate::product::{Editor, Ran, Seen};
use kleene_core::Interrupt;
use kleene_core::proof::{mac, random, same, token};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The add-on, as written among the person's Blender add-ons.
pub const BRIDGE: &str = include_str!("scripts/bridge.py");
const INSTALL: &str = include_str!("scripts/install.py");
/// One for each Blender open with the add-on.
pub const PORTS: std::ops::Range<u16> = 18770..18780;
/// The version of the bridge this kleene speaks with.
const VERSION: u64 = 1;

/// The person's own folder of kleene: `KLEENE_CONFIG_DIR`, else `~/.config/kleene`.
fn config_dir() -> PathBuf {
    match std::env::var("KLEENE_CONFIG_DIR") {
        Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => kleene_core::home().map_or_else(|| PathBuf::from("."), PathBuf::from).join(".config/kleene"),
    }
}

/// The secret of this person's kleene and its bridge in Blender; made the first time it is asked for.
pub fn secret() -> Result<String, String> {
    token(&config_dir(), "blender-token")
}

/// Puts the bridge among the add-ons of the person's Blender, with the secret beside it, and turns it on; where
/// it was written.
pub fn install(timeout: Duration, interrupt: &Interrupt) -> Result<String, String> {
    let secret = secret()?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (bridge, script) = (dir.path().join("bridge.py"), dir.path().join("install.py"));
    // (The secret goes to Blender in a file of the person's alone, not on its command line, which every program
    // of the computer may read.)
    let held = dir.path().join("token");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&held).and_then(|mut file| file.write_all(secret.as_bytes())).map_err(|e| e.to_string())?;
    std::fs::write(&bridge, BRIDGE).map_err(|e| e.to_string())?;
    std::fs::write(&script, INSTALL).map_err(|e| e.to_string())?;
    // (With the person's own settings, not the factory's: it is their Blender that gets the add-on.)
    let mut cmd = std::process::Command::new(crate::blender::program()?);
    cmd.args(["-b", "--python-exit-code", "1", "--python"]).arg(&script).arg("--").arg(&bridge).arg(&held);
    let out = kleene_core::process::run(cmd, timeout, interrupt).map_err(|e| format!("Blender did not start: {e}"))?;
    out.text
        .lines()
        .find_map(|line| line.strip_prefix("KLEENE_INSTALLED "))
        .map(String::from)
        .ok_or_else(|| format!("Blender did not install the add-on ({}):\n{}", out.status(), tail(&out.text)))
}

fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(8)..].join("\n")
}

/// Why a port gave no answer of the bridge's.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing listens there, or what does is not the bridge.
    Nothing,
    /// A bridge that holds another secret (an add-on installed by another person's kleene, or before the secret
    /// was made anew), or a program posing as one.
    Stranger,
    /// The bridge answered with a failure of its own.
    Failed(String),
}

/// One request of the bridge on `port`, each side proving the secret first.
pub fn ask(port: u16, secret: &str, request: &Value, wait: Duration) -> Result<Value, Refused> {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let stream = TcpStream::connect_timeout(&address, Duration::from_millis(400)).map_err(|_| Refused::Nothing)?;
    // (Its first answer comes at Blender's next tick; a Blender busy with a render answers when it is done.)
    stream.set_read_timeout(Some(Duration::from_secs(4))).map_err(|_| Refused::Nothing)?;
    stream.set_write_timeout(Some(Duration::from_secs(4))).map_err(|_| Refused::Nothing)?;
    let mut reader = BufReader::new(stream.try_clone().map_err(|_| Refused::Nothing)?);
    let mut stream = stream;
    let mine = random(16).map_err(Refused::Failed)?;
    let mut heard = |stream: &mut TcpStream, said: Value| -> Result<Value, Refused> {
        writeln!(stream, "{said}").map_err(|_| Refused::Nothing)?;
        let mut line = String::new();
        // (Never more than a state is long: a program that sends without end is not read without end.)
        std::io::Read::take(&mut reader, 16 << 20).read_line(&mut line).map_err(|_| Refused::Nothing)?;
        serde_json::from_str(&line).map_err(|_| Refused::Nothing)
    };
    let first = heard(&mut stream, json!({"hello": mine}))?;
    let expected = mac(secret, &format!("blender:{port}:{mine}"));
    let Some(theirs) = first["nonce"].as_str() else { return Err(Refused::Nothing) };
    if !same(first["proof"].as_str().unwrap_or_default(), &expected) {
        return Err(Refused::Stranger);
    }
    if first["version"].as_u64() != Some(VERSION) {
        return Err(Refused::Failed(
            "the bridge in Blender is of another version than this kleene: run `kleene art install` and restart Blender"
                .into(),
        ));
    }
    let mut request = request.clone();
    request["proof"] = json!(mac(secret, &format!("kleene:{port}:{theirs}")));
    stream.set_read_timeout(Some(wait)).map_err(|_| Refused::Nothing)?;
    let answer = heard(&mut stream, request)?;
    match answer.get("error").and_then(Value::as_str) {
        Some(why) => Err(Refused::Failed(why.to_string())),
        None => Ok(answer["ok"].clone()),
    }
}

/// A Blender open with the bridge.
#[derive(Clone, Debug)]
pub struct Open {
    pub port: u16,
    pub state: Value,
}

/// Every Blender open with this person's bridge, and whether one was met that holds another secret.
pub fn open(secret: &str) -> (Vec<Open>, bool) {
    let (mut found, mut stranger) = (Vec::new(), false);
    for port in PORTS {
        match ask(port, secret, &json!({"op": "state"}), Duration::from_secs(20)) {
            Ok(state) => found.push(Open { port, state }),
            Err(Refused::Stranger) => stranger = true,
            Err(_) => {}
        }
    }
    (found, stranger)
}

/// The file a Blender has open, as a person names it.
fn file_of(state: &Value) -> String {
    match state["file"].as_str().filter(|f| !f.is_empty()) {
        Some(file) => file.to_string(),
        None => "a file not saved yet".to_string(),
    }
}

/// The one Blender meant: the only one open, or the one whose file's path ends with `file`.
pub fn chosen(file: Option<&str>) -> Result<(Open, String), String> {
    let secret = secret()?;
    let (mut found, stranger) = open(&secret);
    if let Some(file) = file.map(str::trim).filter(|f| !f.is_empty()) {
        found.retain(|open| Path::new(&file_of(&open.state)).ends_with(file));
    }
    match found.len() {
        1 => Ok((found.remove(0), secret)),
        0 if stranger => Err("A Blender is open with a bridge that holds another secret than this kleene's: run `kleene art install` and restart Blender.".into()),
        0 => Err(format!(
            "No Blender is open with kleene's bridge{}. The person installs it once with `kleene art install` and starts Blender again; then the Blender they have open is seen here. (Without it, work on the file with `blender`, which runs without a window.)",
            file.map_or(String::new(), |f| format!(" on a file named {f}"))
        )),
        _ => Err(format!(
            "{} Blenders are open: say which with `file`: {}.",
            found.len(),
            found.iter().map(|open| file_of(&open.state)).collect::<Vec<_>>().join("; ")
        )),
    }
}

/// Blender as an editor kleene has a bridge for.
pub struct Blender;

/// What the bridge answered, as a failure of the tool.
fn refused(why: Refused) -> String {
    match why {
        Refused::Failed(why) => format!("Blender: {why}"),
        _ => "The open Blender stopped answering (it is busy, or was closed).".to_string(),
    }
}

fn seen(state: &Value) -> Seen {
    Seen { told: told(state), on: state["active"].as_str().unwrap_or("nothing active").to_string() }
}

impl Editor for Blender {
    fn name(&self) -> &'static str {
        "blender"
    }

    fn title(&self) -> &'static str {
        "Blender"
    }

    fn install(&self, _project: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<Vec<String>, String> {
        let folder = install(timeout, interrupt)?;
        Ok(vec![
            format!("kleene's bridge is among your Blender add-ons and turned on: {folder}"),
            "Start Blender again (a Blender already open gets it at its next start).".into(),
            "Then kleene sees the Blender you have open: its scene, your selection and the viewport,".into(),
            "and works in the file you are in. Only your own kleene is answered: the add-on and kleene".into(),
            "prove one secret to each other, kept beside the add-on and in your settings folder.".into(),
            "To take it away: Blender > Preferences > Add-ons > kleene bridge > Uninstall.".into(),
        ])
    }

    fn chooser(&self) -> &'static str {
        "file"
    }

    fn look(&self, which: Option<&str>, shot: &Path) -> Result<Seen, String> {
        let (open, secret) = chosen(which)?;
        let request = json!({"op": "look", "path": shot});
        let answer = ask(open.port, &secret, &request, Duration::from_secs(60)).map_err(refused)?;
        Ok(seen(&answer["state"]))
    }

    fn run(&self, which: Option<&str>, code: &str, shot: &Path, wait: Duration) -> Result<Ran, String> {
        let (open, secret) = chosen(which)?;
        let request = json!({"op": "run", "code": code, "path": shot});
        let answer = ask(open.port, &secret, &request, wait).map_err(refused)?;
        Ok(Ran {
            said: answer["said"].as_str().unwrap_or_default().to_string(),
            error: answer["error"].as_str().map(String::from),
            seen: seen(&answer["state"]),
        })
    }

    fn about_look(&self) -> &'static str {
        "Look into the Blender the person has open (it needs kleene's bridge add-on there: `kleene art install`): the file, the mode, the active object and what is selected, every object with its size and place, and the viewport as they see it now, as a picture. Use it when they speak of what is on their screen (\"this\", \"the selected one\", \"what I have open\"). `file`: which Blender, by the end of its file's path, when several are open."
    }

    fn about_live(&self) -> &'static str {
        "Run Python (bpy) in the Blender the person has open, in the file they are working on, and see the viewport after: `code` runs on Blender's main thread with a 3D viewport as its context, so operators work as from its own console; `bpy.context` is theirs (selection, mode, active object). What it changes is one undo step of theirs. Nothing is saved unless the code saves. Keep it short: Blender's window waits while it runs. For work that needs no open window (a batch, a bake, an export of a file) use `blender` instead."
    }
}

fn mm(value: &Value) -> String {
    format!("{:.1}", value.as_f64().unwrap_or(0.0) * 1000.0)
}

/// What a Blender's state says to the model.
pub fn told(state: &Value) -> String {
    let unit = state["unit"].as_f64().filter(|u| *u > 0.0).unwrap_or(1.0);
    let scaled = |v: &Value| json!(v.as_f64().unwrap_or(0.0) * unit);
    let mut lines = vec![format!(
        "Blender {} has open {}{}; scene {}, frame {} of {}-{}, engine {}, camera {}.",
        state["blender"].as_str().unwrap_or("?"),
        file_of(state),
        if state["unsaved"] == true { " (with changes not saved)" } else { "" },
        state["scene"].as_str().unwrap_or("?"),
        state["frame"],
        state["frames"][0],
        state["frames"][1],
        state["engine"].as_str().unwrap_or("?").to_lowercase(),
        state["camera"].as_str().unwrap_or("none"),
    )];
    let mut mode = format!(
        "Mode {}; active object: {}.",
        state["mode"].as_str().unwrap_or("OBJECT").to_lowercase(),
        state["active"].as_str().unwrap_or("none")
    );
    if let Some(edit) = state["edit_selection"].as_object() {
        mode.push_str(&format!(
            " Selected in it: {} vertices, {} edges, {} faces.",
            edit["vertices"], edit["edges"], edit["faces"]
        ));
    }
    lines.push(mode);
    if let Some(view) = state["viewport"].as_object() {
        lines.push(format!(
            "The viewport: {} shading, {} view{}, {}x{} px.",
            view["shading"].as_str().unwrap_or("?").to_lowercase(),
            match view["perspective"].as_str().unwrap_or("?") {
                "PERSP" => "perspective",
                "ORTHO" => "orthographic",
                "CAMERA" => "the camera's",
                other => other,
            },
            if view["local_view"] == true { ", local view (only what was selected is shown)" } else { "" },
            view["pixels"][0],
            view["pixels"][1]
        ));
    } else {
        lines.push("No 3D viewport is open in it.".into());
    }
    let objects = state["objects"].as_array().map(Vec::as_slice).unwrap_or_default();
    let selected = objects.iter().filter(|o| o["selected"] == true).count();
    lines.push(format!(
        "{} object(s), {selected} selected (marked *):",
        objects.len() as u64 + state["more_objects"].as_u64().unwrap_or(0)
    ));
    // (The selected first: they are what the person means by "this".)
    let mut ordered: Vec<&Value> = objects.iter().collect();
    ordered.sort_by_key(|o| o["selected"] != true);
    for object in ordered.iter().take(60) {
        let mut line = format!(
            "{} {} ({}): {} x {} x {} mm at {}, {}, {} mm",
            if object["selected"] == true { "*" } else { "-" },
            object["name"].as_str().unwrap_or("?"),
            object["type"].as_str().unwrap_or("?").to_lowercase(),
            mm(&scaled(&object["size"][0])),
            mm(&scaled(&object["size"][1])),
            mm(&scaled(&object["size"][2])),
            mm(&scaled(&object["at"][0])),
            mm(&scaled(&object["at"][1])),
            mm(&scaled(&object["at"][2])),
        );
        if let Some(triangles) = object["triangles"].as_u64() {
            line.push_str(&format!(", {triangles} triangles"));
        }
        let names = |key: &str| {
            object[key].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
        };
        if !names("materials").is_empty() {
            line.push_str(&format!("; materials: {}", names("materials")));
        }
        if !names("modifiers").is_empty() {
            line.push_str(&format!("; modifiers: {}", names("modifiers").to_lowercase()));
        }
        if let Some(parent) = object["parent"].as_str() {
            line.push_str(&format!("; child of {parent}"));
        }
        if object["hidden"] == true {
            line.push_str("; hidden");
        }
        lines.push(line);
    }
    if ordered.len() > 60 || state["more_objects"].as_u64().unwrap_or(0) > 0 {
        lines.push(format!(
            "- and {} more",
            ordered.len().saturating_sub(60) as u64 + state["more_objects"].as_u64().unwrap_or(0)
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A bridge as the add-on is one, for one connection: it proves `secret` and answers `answer` to what proves it.
    fn bridge(listener: TcpListener, secret: &'static str, answer: Value) -> std::thread::JoinHandle<Option<Value>> {
        std::thread::spawn(move || {
            let port = listener.local_addr().unwrap().port();
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut stream = stream;
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let hello: Value = serde_json::from_str(&line).unwrap();
            let proof = mac(secret, &format!("blender:{port}:{}", hello["hello"].as_str().unwrap()));
            writeln!(stream, "{}", json!({"proof": proof, "nonce": "0123456789abcdef", "version": VERSION})).unwrap();
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return None;
            }
            let asked: Value = serde_json::from_str(&line).unwrap();
            // (As the add-on: what does not prove the secret is not answered.)
            if asked["proof"] != json!(mac(secret, &format!("kleene:{port}:0123456789abcdef"))) {
                return None;
            }
            writeln!(stream, "{answer}").unwrap();
            Some(asked)
        })
    }

    #[test]
    fn kleene_and_the_bridge_prove_the_secret_to_each_other_before_anything_is_asked() {
        let listen = || TcpListener::bind("127.0.0.1:0").unwrap();
        let wait = Duration::from_secs(5);
        // Both hold the secret: the request is answered.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        let ours = bridge(listener, "the secret of this person's kleene!!", json!({"ok": {"scene": "Scene"}}));
        let answer = ask(port, "the secret of this person's kleene!!", &json!({"op": "state"}), wait);
        assert_eq!(answer, Ok(json!({"scene": "Scene"})));
        assert_eq!(ours.join().unwrap().unwrap()["op"], "state");
        // A program that listens on the port without the secret gets no request: kleene stops at its proof.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        let other = bridge(listener, "another secret, of some other program", json!({"ok": {}}));
        assert_eq!(
            ask(port, "the secret of this person's kleene!!", &json!({"op": "run", "code": "x"}), wait),
            Err(Refused::Stranger)
        );
        assert_eq!(other.join().unwrap(), None, "nothing was asked of it");
        // The bridge's own failure is said as it is; a port nothing listens on is nothing.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        bridge(listener, "the secret of this person's kleene!!", json!({"error": "RuntimeError: no 3D viewport"}));
        assert_eq!(
            ask(port, "the secret of this person's kleene!!", &json!({"op": "look"}), wait),
            Err(Refused::Failed("RuntimeError: no 3D viewport".into()))
        );
        let free = listen().local_addr().unwrap().port();
        assert_eq!(
            ask(free, "the secret of this person's kleene!!", &json!({"op": "state"}), wait),
            Err(Refused::Nothing)
        );
    }

    #[test]
    fn an_open_blender_is_told_with_what_is_selected_first() {
        let state = json!({
            "blender": "5.1.2", "file": "/work/crate.blend", "unsaved": true, "scene": "Scene", "frame": 12,
            "frames": [1, 250], "unit": 1.0, "engine": "CYCLES", "camera": "Camera", "mode": "EDIT", "active": "Lid",
            "edit_selection": {"vertices": 8, "edges": 12, "faces": 6}, "more_objects": 0,
            "viewport": {"shading": "SOLID", "perspective": "ORTHO", "local_view": false, "pixels": [1200, 800]},
            "objects": [
                {"name": "Crate", "type": "MESH", "selected": false, "hidden": false, "size": [1.2, 0.8, 0.6],
                 "at": [0, 0, 0.3], "parent": null, "modifiers": ["BEVEL"], "materials": ["wood"], "triangles": 420},
                {"name": "Lid", "type": "MESH", "selected": true, "hidden": true, "size": [1.2, 0.8, 0.05],
                 "at": [0, 0, 0.6], "parent": "Crate", "modifiers": [], "materials": [], "triangles": 12},
            ],
        });
        assert_eq!(
            told(&state),
            "Blender 5.1.2 has open /work/crate.blend (with changes not saved); scene Scene, frame 12 of 1-250, engine cycles, camera Camera.\n\
             Mode edit; active object: Lid. Selected in it: 8 vertices, 12 edges, 6 faces.\n\
             The viewport: solid shading, orthographic view, 1200x800 px.\n\
             2 object(s), 1 selected (marked *):\n\
             * Lid (mesh): 1200.0 x 800.0 x 50.0 mm at 0.0, 0.0, 600.0 mm, 12 triangles; child of Crate; hidden\n\
             - Crate (mesh): 1200.0 x 800.0 x 600.0 mm at 0.0, 0.0, 300.0 mm, 420 triangles; materials: wood; modifiers: bevel"
        );
        assert!(told(&json!({"file": "", "objects": []})).contains("a file not saved yet"));
    }
}
