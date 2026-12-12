//! A request no workflow fits: given to Claude Code or Codex as it was asked, to do on its own
//! ([`crate::model::cli::own`]). The session tells what the agent does and keeps the result, and adds nothing.

use super::{Session, ended};
use crate::events::{Event, RunResult, Stats, Status, Tone};
use crate::model::cli::{CliModel, own::Step};
use crate::tools::ToolView;
use crate::{Interrupt, Io, Mode};
use std::collections::BTreeMap;
use std::process::Command;
use std::time::Instant;

pub const PLAIN: &str = "plain";

/// What `git status` names in `root` as changed or new, each with its state, size and time: a file the agent
/// wrote again is seen though its state is the same. Not what this harness keeps for itself there.
fn changed(root: &std::path::Path) -> Option<BTreeMap<String, String>> {
    let out = Command::new("git").arg("-C").arg(root).args(["status", "--porcelain", "-uall"]).output().ok()?;
    out.status.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.get(3..).map(|path| (path.trim().trim_matches('"').to_string(), &l[..2])))
            .filter(|(path, _)| !path.starts_with(".kleene/"))
            .map(|(path, state)| {
                let file = std::fs::metadata(root.join(&path)).ok();
                let stamp = file.map(|m| (m.len(), m.modified().ok()));
                let state = format!("{state} {stamp:?}");
                (path, state)
            })
            .collect()
    })
}

impl Session {
    /// Whether the session's model is an agent that can work on its own (`claude`, `codex`).
    pub(super) fn has_own_agent(&self) -> bool {
        crate::model::cli::parse(self.shared.model().name()).is_some()
    }

    pub(super) fn run_plain(&mut self, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        let name = self.shared.model().name().to_string();
        let Some(agent) = CliModel::new(&name) else {
            let why = format!(
                "`{name}` is a model, not an agent: only Claude Code and Codex work on their own (--model claude, --model codex)"
            );
            return ended(PLAIN, Status::Stuck, &why, io);
        };
        let writes = io.mode() == Mode::Auto;
        let started = Instant::now();
        let run = format!(
            "plain-{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
        );
        io.emit(Event::RunStarted { run: run.clone(), flow: PLAIN.into() });
        if !writes {
            io.emit(Event::Note {
                tone: Tone::Info,
                text: "It only reads: changes are asked about in this mode, and nobody can be asked from inside it."
                    .into(),
            });
        }
        // What was said before resolves what the request refers to, as it does for a workflow.
        let mut prompt = String::new();
        let recent = self.recent_conversation();
        if !recent.is_empty() {
            prompt.push_str("Earlier in this conversation (for reference only, do not redo it):\n");
            for message in &recent {
                let who = if message["role"] == "user" { "User" } else { "Assistant" };
                prompt.push_str(&format!("{who}: {}\n", message["content"].as_str().unwrap_or_default()));
            }
            prompt.push_str("\nThe request now:\n");
        }
        prompt.push_str(task);
        let before = changed(&self.config.root);
        let outcome = agent.on_its_own(
            &prompt,
            &self.config.root,
            writes,
            self.config.effort,
            interrupt,
            &mut |step| match step {
                Step::Said(text) => io.emit(Event::Answer { text }),
                Step::Started(title) => io.emit(Event::ToolStarted { title }),
                Step::Finished { title, ok, lines } => {
                    io.emit(Event::ToolFinished { title, ok, view: ToolView::Lines(lines) });
                }
            },
        );
        let files_changed = match (before, changed(&self.config.root)) {
            (Some(before), Some(after)) => after
                .into_iter()
                .filter(|(path, state)| before.get(path) != Some(state))
                .map(|(path, _)| path)
                .collect(),
            _ => Vec::new(),
        };
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (status, reason, answer, stats) = match outcome {
            Ok(done) => (
                if done.interrupted { Status::Cancelled } else { Status::Done },
                done.interrupted.then(|| "interrupted".to_string()),
                done.answer,
                Stats {
                    elapsed_ms,
                    model_calls: done.turns,
                    tool_calls: done.tools,
                    tokens_sent: done.tokens_sent,
                    tokens_received: done.tokens_received,
                },
            ),
            Err(e) => (Status::Failed, Some(e.to_string()), String::new(), Stats { elapsed_ms, ..Stats::default() }),
        };
        let result = RunResult {
            run,
            flow: PLAIN.into(),
            status,
            reason,
            summary: String::new(),
            answer,
            findings: None,
            checks: Vec::new(),
            patch: None,
            files_changed,
            before: BTreeMap::new(),
            stats,
        };
        io.emit(Event::RunFinished { result: result.clone() });
        result
    }
}
