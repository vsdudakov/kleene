//! The run log: every event of a run, timed, one JSON line each, in
//! `<runs_dir>/<run id>.jsonl` — for evaluating a change to a flow or a prompt.

use crate::events::Event;
use serde_json::json;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::Instant;

pub struct RunLog {
    file: Option<File>,
    started: Instant,
}

impl RunLog {
    /// A log in `dir`, or none when there is no directory or it cannot be written.
    pub fn open(dir: Option<&Path>, run: &str) -> RunLog {
        let file = dir.and_then(|d| {
            fs::create_dir_all(d).ok()?;
            File::create(d.join(format!("{run}.jsonl"))).ok()
        });
        RunLog { file, started: Instant::now() }
    }

    pub fn write(&mut self, event: &Event) {
        if let Some(file) = &mut self.file {
            let line = json!({"ms": self.started.elapsed().as_millis() as u64, "event": event});
            let _ = writeln!(file, "{line}");
        }
    }

    /// A record that is not an event (a model's raw reply), under `kind`.
    pub fn record(&mut self, kind: &str, value: &serde_json::Value) {
        if let Some(file) = &mut self.file {
            let line = json!({"ms": self.started.elapsed().as_millis() as u64, kind: value});
            let _ = writeln!(file, "{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_one_line_per_event() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = RunLog::open(Some(tmp.path()), "r1");
        log.write(&Event::StateEntered { state: "check".into() });
        log.write(&Event::StateEntered { state: "edit".into() });
        let text = fs::read_to_string(tmp.path().join("r1.jsonl")).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains(r#""state":"check""#));
        log.record("reply", &json!({"finish": "length"}));
        assert!(fs::read_to_string(tmp.path().join("r1.jsonl")).unwrap().contains(r#""reply":{"finish":"length"}"#));
        RunLog::open(None, "r2").write(&Event::StateEntered { state: "x".into() });
    }
}
