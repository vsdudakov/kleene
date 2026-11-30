//! Background processes: start a long-running command (a dev server), read
//! what it printed when asked, stop it. They live as long as the session.

use super::{CallContext, Effect, Outcome, ToolProvider, ToolSpec, ToolView};
use serde_json::{Value, json};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

const KEPT_BYTES: usize = 1 << 20;
const SHOWN_LINES: usize = 40;

struct Running {
    id: u32,
    command: String,
    child: Child,
    output: Arc<Mutex<Vec<u8>>>,
}

pub struct Processes {
    root: PathBuf,
    running: Vec<Running>,
    next: u32,
}

impl Processes {
    pub fn new(root: PathBuf) -> Processes {
        Processes { root, running: Vec::new(), next: 1 }
    }

    fn start(&mut self, command: &str) -> Outcome {
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(command)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.process_group(0);
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => return Outcome::failed(format!("Could not start it: {e}")),
        };
        let output = Arc::new(Mutex::new(Vec::new()));
        for stream in [
            child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
            child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let sink = Arc::clone(&output);
            thread::spawn(move || collect(stream, &sink));
        }
        let id = self.next;
        self.next += 1;
        self.running.push(Running { id, command: command.to_string(), child, output });
        Outcome::done(
            format!("Started process {id}: {command}. Read it with process_output, stop it with process_stop."),
            ToolView::Summary(format!("process {id} started")),
        )
    }

    fn output(&mut self, id: u64) -> Outcome {
        let Some(p) = self.running.iter_mut().find(|p| u64::from(p.id) == id) else {
            return Outcome::failed(format!("No process {id}. Running: {}", self.list()));
        };
        let text = p.output.lock().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let tail = lines[lines.len().saturating_sub(SHOWN_LINES)..].join("\n");
        let state = match p.child.try_wait() {
            Ok(Some(status)) => format!("ended ({status})"),
            _ => "running".into(),
        };
        let shown = tail.lines().map(String::from).collect();
        Outcome::done(
            format!("Process {id} `{}` is {state}. Its last lines:\n{tail}", p.command),
            ToolView::Lines(shown),
        )
    }

    fn stop(&mut self, id: u64) -> Outcome {
        let Some(at) = self.running.iter().position(|p| u64::from(p.id) == id) else {
            return Outcome::failed(format!("No process {id}."));
        };
        let mut p = self.running.remove(at);
        stop(&mut p.child);
        Outcome::done(format!("Stopped process {id}."), ToolView::Summary(format!("process {id} stopped")))
    }

    fn list(&self) -> String {
        if self.running.is_empty() {
            return "none".into();
        }
        self.running.iter().map(|p| format!("{} `{}`", p.id, p.command)).collect::<Vec<_>>().join(", ")
    }
}

fn collect(mut stream: Box<dyn Read + Send>, sink: &Mutex<Vec<u8>>) {
    let mut chunk = [0u8; 8192];
    while let Ok(n) = stream.read(&mut chunk) {
        if n == 0 {
            break;
        }
        if let Ok(mut kept) = sink.lock() {
            kept.extend_from_slice(&chunk[..n]);
            let over = kept.len().saturating_sub(KEPT_BYTES);
            kept.drain(..over);
        }
    }
}

fn stop(child: &mut Child) {
    let _ = Command::new("kill").args(["-TERM", &format!("-{}", child.id())]).status();
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Processes {
    fn drop(&mut self) {
        for p in &mut self.running {
            stop(&mut p.child);
        }
    }
}

impl ToolProvider for Processes {
    fn specs(&self) -> Vec<ToolSpec> {
        let spec = |name: &str, effect, subject: &str, description: &str, parameters: Value| ToolSpec {
            name: name.into(),
            label: "Process".into(),
            description: description.into(),
            parameters,
            effect,
            subject: Some(subject.into()),
        };
        vec![
            spec(
                "process_start",
                Effect::Execute,
                "command",
                "Start a long-running command in the background (a dev server, a watcher).",
                json!({"type": "object", "properties": {"command": {"type": "string"}}, "required": ["command"]}),
            ),
            spec(
                "process_output",
                Effect::Observe,
                "id",
                "The last lines a background process printed, and whether it still runs.",
                json!({"type": "object", "properties": {"id": {"type": "integer"}}, "required": ["id"]}),
            ),
            spec(
                "process_stop",
                Effect::Observe,
                "id",
                "Stop a background process.",
                json!({"type": "object", "properties": {"id": {"type": "integer"}}, "required": ["id"]}),
            ),
        ]
    }

    fn call(&mut self, name: &str, args: &Value, _: &mut CallContext) -> Option<Outcome> {
        let id = args["id"].as_u64().unwrap_or(0);
        Some(match name {
            "process_start" => self.start(args["command"].as_str().unwrap_or_default()),
            "process_output" => self.output(id),
            "process_stop" => self.stop(id),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interrupt::Interrupt;

    #[test]
    fn a_process_runs_in_the_background_and_stops() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = Processes::new(tmp.path().to_path_buf());
        let mut cx = CallContext::new(Interrupt::default());
        let started = p.call("process_start", &json!({"command": "echo ready; sleep 30"}), &mut cx).unwrap();
        assert!(started.ok, "{}", started.for_model);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let out = p.call("process_output", &json!({"id": 1}), &mut cx).unwrap();
        assert!(out.for_model.contains("is running") && out.for_model.contains("ready"), "{}", out.for_model);
        assert!(p.call("process_stop", &json!({"id": 1}), &mut cx).unwrap().ok);
        assert!(!p.call("process_output", &json!({"id": 1}), &mut cx).unwrap().ok);
    }
}
