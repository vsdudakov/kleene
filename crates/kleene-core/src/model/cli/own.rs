//! Claude Code or Codex left to itself: `claude -p` and `codex exec` in the project, with its own instructions,
//! its own tools and its own way of working, the request given as it was asked. Nothing of this harness is
//! between them and the task: no workflow, no prompt, no tool, no gate. What it does is read from its output
//! and told as it goes.

use super::{Cli, CliModel, claude_effort, codex_effort};
use crate::interrupt::Interrupt;
use crate::model::{Effort, ModelError};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(25);
/// The lines of a tool's output that are told.
const SHOWN: usize = 12;

/// What the agent did, as it does it.
pub enum Step {
    /// Words of its own.
    Said(String),
    Started(String),
    Finished {
        title: String,
        ok: bool,
        lines: Vec<String>,
    },
}

/// How its work ended.
#[derive(Default)]
pub struct Ended {
    /// Its last words: the answer.
    pub answer: String,
    pub interrupted: bool,
    pub turns: u32,
    pub tools: u32,
    pub tokens_sent: u64,
    pub tokens_received: u64,
}

fn shown(text: &str) -> Vec<String> {
    text.lines().filter(|l| !l.trim().is_empty()).take(SHOWN).map(|l| l.chars().take(200).collect()).collect()
}

fn one_line(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
    if line.chars().count() > 100 { format!("{}…", line.chars().take(100).collect::<String>()) } else { line.into() }
}

/// What a call of Claude Code's is called: the tool and what it is given.
fn claude_title(block: &Value) -> String {
    let (name, input) = (block["name"].as_str().unwrap_or("tool"), &block["input"]);
    let about = ["description", "file_path", "path", "pattern", "command", "url", "query", "prompt"]
        .iter()
        .find_map(|key| input[*key].as_str())
        .unwrap_or_default();
    if about.is_empty() { name.to_string() } else { format!("{name}: {}", one_line(about)) }
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

impl CliModel {
    fn own_command(&self, root: &Path, writes: bool, effort: Effort) -> Command {
        let mut cmd = Command::new(&self.program);
        match self.cli {
            Cli::Claude => {
                cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--effort", claude_effort(effort)]);
                // Changes and commands in the project go ahead, as they do in a workflow; told to ask, it only reads.
                if writes {
                    cmd.args(["--permission-mode", "acceptEdits", "--allowedTools", "Bash"]);
                }
                if let Some(model) = &self.model {
                    cmd.args(["--model", model]);
                }
            }
            Cli::Codex => {
                cmd.args(["exec", "--json", "--skip-git-repo-check", "--color", "never"]);
                cmd.args(["--sandbox", if writes { "workspace-write" } else { "read-only" }]);
                cmd.args(["-c", &format!("model_reasoning_effort=\"{}\"", codex_effort(effort))]);
                if let Some(model) = &self.model {
                    cmd.args(["-m", model]);
                }
                cmd.arg("-");
            }
        }
        cmd.current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::process::own_group(&mut cmd);
        cmd
    }

    /// The agent on `prompt` in `root`, on its own. `writes`: whether it may change files and run commands.
    ///
    /// # Errors
    /// The program is not there, or it ended with an error of its own.
    pub fn on_its_own(
        &self,
        prompt: &str,
        root: &Path,
        writes: bool,
        effort: Effort,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(Step),
    ) -> Result<Ended, ModelError> {
        let mut child = self.own_command(root, writes, effort).spawn().map_err(|e| self.missing(&e))?;
        let group = child.id();
        let (mut stdin, input) = (child.stdin.take(), prompt.to_string());
        let writer = std::thread::spawn(move || {
            if let Some(mut stdin) = stdin.take() {
                let _ = stdin.write_all(input.as_bytes());
            }
        });
        // What it said of its own failure, given once it has said all of it.
        let (said_tx, said) = mpsc::channel::<String>();
        if let Some(mut stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = stderr.read_to_string(&mut text);
                let _ = said_tx.send(text);
            });
        }
        let (tx, lines) = mpsc::channel::<String>();
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        let mut reading = Reading { cli: self.cli, ended: Ended::default(), open: BTreeMap::new(), failed: None };
        let outcome = loop {
            if interrupt.is_raised() {
                reading.ended.interrupted = true;
                break Ok(());
            }
            match lines.recv_timeout(POLL) {
                Ok(line) => {
                    let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                    if reading.event(&event, on) {
                        break reading.failed.take().map_or(Ok(()), |why| Err(ModelError::Stream(why)));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = child.wait();
                    // (Waited for, not guessed at; a process it left holding the stream is not waited on for long.)
                    let why = said.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
                    let last: Vec<&str> = why.lines().rev().take(6).collect();
                    let last = last.into_iter().rev().collect::<Vec<_>>().join("\n");
                    break Err(ModelError::Stream(if last.trim().is_empty() {
                        "it ended without an answer".into()
                    } else {
                        last.chars().take(800).collect()
                    }));
                }
            }
        };
        crate::process::kill_group(group, &mut child);
        let _ = writer.join();
        outcome.map(|()| reading.ended)
    }
}

struct Reading {
    cli: Cli,
    ended: Ended,
    /// Calls begun and not yet finished, by their ids: what each was called.
    open: BTreeMap<String, String>,
    failed: Option<String>,
}

impl Reading {
    /// Takes one line of its output; true when its work is over.
    fn event(&mut self, m: &Value, on: &mut dyn FnMut(Step)) -> bool {
        match self.cli {
            Cli::Claude => self.claude(m, on),
            Cli::Codex => self.codex(m, on),
        }
    }

    fn claude(&mut self, m: &Value, on: &mut dyn FnMut(Step)) -> bool {
        let blocks = || m["message"]["content"].as_array().into_iter().flatten();
        match m["type"].as_str().unwrap_or_default() {
            "assistant" => {
                self.ended.turns += 1;
                for block in blocks() {
                    match block["type"].as_str().unwrap_or_default() {
                        "text" => {
                            let text = block["text"].as_str().unwrap_or_default();
                            if !text.trim().is_empty() {
                                self.ended.answer = text.to_string();
                                on(Step::Said(text.to_string()));
                            }
                        }
                        "tool_use" => {
                            let title = claude_title(block);
                            self.ended.tools += 1;
                            self.open.insert(block["id"].as_str().unwrap_or_default().into(), title.clone());
                            on(Step::Started(title));
                        }
                        _ => {}
                    }
                }
                false
            }
            "user" => {
                for block in blocks().filter(|b| b["type"] == "tool_result") {
                    if let Some(title) = self.open.remove(block["tool_use_id"].as_str().unwrap_or_default()) {
                        let ok = !block["is_error"].as_bool().unwrap_or(false);
                        on(Step::Finished { title, ok, lines: shown(&text_of(&block["content"])) });
                    }
                }
                false
            }
            "result" => {
                let usage = &m["usage"];
                let count = |key: &str| usage[key].as_u64().unwrap_or(0);
                self.ended.tokens_sent =
                    count("input_tokens") + count("cache_creation_input_tokens") + count("cache_read_input_tokens");
                self.ended.tokens_received = count("output_tokens");
                let last = m["result"].as_str().unwrap_or_default();
                if m["is_error"].as_bool().unwrap_or(false) {
                    self.failed =
                        Some(if last.is_empty() { "Claude Code ended with an error".into() } else { last.into() });
                } else if !last.trim().is_empty() {
                    self.ended.answer = last.to_string();
                }
                true
            }
            _ => false,
        }
    }

    fn codex(&mut self, m: &Value, on: &mut dyn FnMut(Step)) -> bool {
        let item = &m["item"];
        let id = || item["id"].as_str().unwrap_or_default().to_string();
        let title = || match item["type"].as_str().unwrap_or_default() {
            "command_execution" => format!("Shell: {}", one_line(item["command"].as_str().unwrap_or_default())),
            "file_change" => {
                let files: Vec<&str> =
                    item["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).collect();
                format!("Edit: {}", files.join(", "))
            }
            other => other.replace('_', " "),
        };
        match m["type"].as_str().unwrap_or_default() {
            "item.started" if item["type"] != "agent_message" && item["type"] != "reasoning" => {
                self.ended.tools += 1;
                self.open.insert(id(), title());
                on(Step::Started(title()));
                false
            }
            "item.completed" => {
                match item["type"].as_str().unwrap_or_default() {
                    "agent_message" => {
                        let text = item["text"].as_str().unwrap_or_default();
                        if !text.trim().is_empty() {
                            self.ended.turns += 1;
                            self.ended.answer = text.trim().to_string();
                            on(Step::Said(text.trim().to_string()));
                        }
                    }
                    "reasoning" => {}
                    _ => {
                        if self.open.remove(&id()).is_none() {
                            self.ended.tools += 1;
                            on(Step::Started(title()));
                        }
                        let ok = item["exit_code"].as_i64().is_none_or(|code| code == 0) && item["status"] != "failed";
                        let lines = shown(item["aggregated_output"].as_str().unwrap_or_default());
                        on(Step::Finished { title: title(), ok, lines });
                    }
                }
                false
            }
            "turn.completed" => {
                let count = |key: &str| m["usage"][key].as_u64().unwrap_or(0);
                self.ended.tokens_sent = count("input_tokens");
                self.ended.tokens_received = count("output_tokens");
                true
            }
            "turn.failed" | "error" => {
                let why = m["error"]["message"]
                    .as_str()
                    .or_else(|| m["message"].as_str())
                    .unwrap_or("Codex ended with an error");
                // (An error it goes on after, a reconnect, is told again as the turn's failure if it is one.)
                if m["type"] == "turn.failed" {
                    self.failed = Some(why.to_string());
                    return true;
                }
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn told(cli: Cli, events: &[Value]) -> (Vec<String>, Ended, Option<String>) {
        let mut reading = Reading { cli, ended: Ended::default(), open: BTreeMap::new(), failed: None };
        let mut steps = Vec::new();
        for event in events {
            let over = reading.event(event, &mut |step| {
                steps.push(match step {
                    Step::Said(text) => format!("said {text}"),
                    Step::Started(title) => format!("started {title}"),
                    Step::Finished { title, ok, lines } => format!("finished {title} {ok} {}", lines.join("|")),
                });
            });
            if over {
                break;
            }
        }
        (steps, reading.ended, reading.failed)
    }

    #[test]
    fn claude_codes_own_work_is_told_as_it_goes() {
        let (steps, ended, failed) = told(
            Cli::Claude,
            &[
                json!({"type": "system", "subtype": "init"}),
                json!({"type": "assistant", "message": {"content": [
                    {"type": "text", "text": "I will append it."},
                    {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "echo world >> a.txt", "description": "Append world"}}]}}),
                json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok\n\nmore", "is_error": false}]}}),
                json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Two lines."}]}}),
                json!({"type": "result", "is_error": false, "result": "Two lines.",
                    "usage": {"input_tokens": 6, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 10, "output_tokens": 50}}),
                json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "never read"}]}}),
            ],
        );
        assert_eq!(
            steps,
            [
                "said I will append it.",
                "started Bash: Append world",
                "finished Bash: Append world true ok|more",
                "said Two lines."
            ]
        );
        assert_eq!((ended.answer.as_str(), ended.turns, ended.tools), ("Two lines.", 2, 1));
        assert_eq!((ended.tokens_sent, ended.tokens_received), (116, 50));
        assert!(failed.is_none());
        let (_, _, failed) =
            told(Cli::Claude, &[json!({"type": "result", "is_error": true, "result": "Not logged in"})]);
        assert_eq!(failed.as_deref(), Some("Not logged in"));
    }

    #[test]
    fn codexs_own_work_is_told_as_it_goes() {
        let command = json!({"id": "i1", "type": "command_execution", "command": "/bin/zsh -lc \"wc -l a.txt\"", "aggregated_output": "3 a.txt\n", "exit_code": 0});
        let (steps, ended, failed) = told(
            Cli::Codex,
            &[
                json!({"type": "thread.started"}),
                json!({"type": "item.completed", "item": {"id": "i0", "type": "agent_message", "text": "I will count.\n"}}),
                json!({"type": "item.started", "item": command}),
                json!({"type": "item.completed", "item": command}),
                json!({"type": "item.completed", "item": {"id": "i2", "type": "file_change", "changes": [{"path": "a.txt", "kind": "update"}]}}),
                json!({"type": "item.completed", "item": {"id": "i3", "type": "agent_message", "text": "3 lines."}}),
                json!({"type": "turn.completed", "usage": {"input_tokens": 26298, "output_tokens": 151}}),
            ],
        );
        assert_eq!(
            steps,
            [
                "said I will count.",
                "started Shell: /bin/zsh -lc \"wc -l a.txt\"",
                "finished Shell: /bin/zsh -lc \"wc -l a.txt\" true 3 a.txt",
                "started Edit: a.txt",
                "finished Edit: a.txt true ",
                "said 3 lines.",
            ]
        );
        assert_eq!((ended.answer.as_str(), ended.tools, ended.tokens_sent), ("3 lines.", 2, 26298));
        assert!(failed.is_none());
        let (_, _, failed) = told(Cli::Codex, &[json!({"type": "turn.failed", "error": {"message": "usage limit"}})]);
        assert_eq!(failed.as_deref(), Some("usage limit"));
    }
}
