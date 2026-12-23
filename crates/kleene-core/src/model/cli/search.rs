//! `web_search` made by the agent's own program, for where the person's Chrome is not (a server): one run of
//! `claude -p`, `codex exec` or `cursor-agent -p`, the program and the sign-in of the agent's model, with its web
//! search turned on and nothing else of its own, asked for what it finds as data. The person's settings are kept
//! from it as they are from a model. A search was made by Claude Code 2.1.352 (`--tools WebSearch`) and by
//! cursor-agent 2026.12.15-99da7c2 (`--allowed-tools web_search_tool_call`); codex-cli 0.176.0 takes
//! `web_search="live"` (`disabled`, `cached`, `indexed` or `live`), and no search of its was seen: the account was
//! over its limit.

use super::{CODEX_OFF, Cli, CliModel, POLL, cursor_keep, cursor_seed, nowhere, parse};
use crate::interrupt::Interrupt;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const ASK: &str = "You are a web search. Search the web for the user's query with your web search tool, once or \
twice, and answer with what it found, the best first: at most 10 results, each with the page's title, its address \
as the search gave it, and a snippet, a sentence or two of what the page says on the query. Never give an address \
the search did not. Answer with the results alone: with nothing found, an empty list.";
/// For Cursor's agent, which cannot be held to a form.
const AS_JSON: &str = "Your other tools are turned off. Answer with JSON alone, in this form: \
{\"results\": [{\"title\": \"...\", \"url\": \"...\", \"content\": \"...\"}]}";
/// The longest a search is waited for. (Claude Code answered in 13 to 29 seconds, Cursor's agent in 13.)
const LONGEST: Duration = Duration::from_secs(120);

/// The form of the answer: as the search in Chrome answers.
fn form() -> Value {
    let page = ["title", "url", "content"];
    let members: serde_json::Map<String, Value> =
        page.iter().map(|name| ((*name).to_string(), json!({"type": "string"}))).collect();
    json!({"type": "object", "additionalProperties": false, "required": ["results"], "properties": {"results": {
        "type": "array",
        "items": {"type": "object", "additionalProperties": false, "required": page, "properties": members}}}})
}

/// The program that searches for an agent whose model is `name`: that model's own, asked of the same model (its
/// default one where kleene chooses, `auto`: no model of the program's); none for an endpoint's model.
pub fn by(name: &str) -> Option<CliModel> {
    let chosen = parse(name)?.1.is_none_or(|model| model == "auto");
    let mut program = CliModel::new(name)?;
    if chosen {
        program.model = None;
    }
    Some(program)
}

/// What the program's output has said of the search so far.
#[derive(Default)]
struct Heard {
    answer: String,
    /// The last error Codex told of; the reason, if its turn then fails.
    error: Option<String>,
}

impl CliModel {
    fn search_command(&self, dir: &std::path::Path) -> Command {
        let mut cmd = Command::new(&self.program);
        match self.cli {
            Cli::Claude => {
                cmd.args(["-p", "--output-format", "json", "--no-session-persistence", "--disable-slash-commands"]);
                // (No settings of the person's, as for a model; of its own tools the search alone, allowed to it.)
                cmd.args(["--setting-sources", "", "--strict-mcp-config"]);
                cmd.args(["--tools", "WebSearch", "--allowedTools", "WebSearch"]);
                cmd.args(["--system-prompt", ASK, "--effort", "low", "--json-schema", &form().to_string()]);
                if let Some(model) = &self.model {
                    cmd.args(["--model", model]);
                }
            }
            Cli::Codex => {
                cmd.args(["exec", "--json", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral"]);
                cmd.args(["--ignore-user-config", "--color", "never"]);
                for setting in CODEX_OFF {
                    cmd.args(["-c", if setting.starts_with("web_search=") { "web_search=\"live\"" } else { setting }]);
                }
                cmd.args(["-c", &format!("developer_instructions={}", Value::String(ASK.into()))]);
                cmd.args(["-c", "model_reasoning_effort=\"low\""]);
                if let Some(model) = &self.model {
                    cmd.args(["-m", model]);
                }
                cmd.arg("--output-schema").arg(dir.join("schema.json")).arg("-");
            }
            Cli::Cursor => {
                // (A search is refused without `--force`, "User Rejected"; `--allowed-tools` leaves it the search
                // alone, and asked to run a command with both it answered that it has no such tool. Its settings are
                // the empty folder's, as a model's.)
                cmd.args(["-p", "--output-format", "stream-json", "--trust", "--force"]);
                cmd.args(["--allowed-tools", "web_search_tool_call"]);
                cmd.env("CURSOR_CONFIG_DIR", dir);
                cursor_seed(dir);
                if let Some(model) = &self.model {
                    cmd.args(["--model", model]);
                }
            }
        }
        cmd.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::process::own_group(&mut cmd);
        cmd
    }

    /// Takes one line of the program's output; true when its answer is whole.
    fn heard(&self, m: &Value, heard: &mut Heard) -> Result<bool, String> {
        let kind = m["type"].as_str().unwrap_or_default();
        if self.cli == Cli::Codex {
            match kind {
                // (What it says before it searches is not the answer: the last message is.)
                "item.completed" if m["item"]["type"] == "agent_message" => {
                    heard.answer = m["item"]["text"].as_str().unwrap_or_default().to_string();
                }
                "turn.completed" => return Ok(true),
                "turn.failed" => {
                    let why = m["error"]["message"].as_str().map(String::from).or_else(|| heard.error.take());
                    return Err(why.unwrap_or_else(|| "the turn failed".into()));
                }
                "error" => heard.error = m["message"].as_str().map(String::from),
                _ => {}
            }
            return Ok(false);
        }
        if kind != "result" {
            return Ok(false);
        }
        if m["is_error"] == true || m["subtype"].as_str().is_some_and(|s| s != "success") {
            return Err(m["result"].as_str().map_or_else(|| m["subtype"].to_string(), String::from));
        }
        heard.answer = match &m["structured_output"] {
            Value::Null => m["result"].as_str().unwrap_or_default().to_string(),
            data => data.to_string(),
        };
        Ok(true)
    }

    /// What a search of the web for `query` finds, by the program's own search: a list of pages, each with its
    /// `title`, `url` and `content`.
    pub fn search(&self, query: &str, interrupt: &Interrupt) -> Result<Value, String> {
        let local = |e: std::io::Error| format!("cannot prepare it: {e}");
        let dir = nowhere().map_err(local)?;
        if self.cli == Cli::Codex {
            std::fs::write(dir.path().join("schema.json"), form().to_string()).map_err(local)?;
        }
        let mut child = (self.search_command(dir.path()).spawn())
            .map_err(|e| format!("cannot run `{}` ({e})", self.program.display()))?;
        let group = child.id();
        // (In a group of its own, it would outlive a kleene that ends while it searches.)
        let _at_work = crate::process::AtWork::new(group);
        let asked = format!("Search the web for: {query}");
        let input = match self.cli {
            Cli::Cursor => format!("<system>\n{ASK} {AS_JSON}\n</system>\n\n{asked}"),
            Cli::Claude | Cli::Codex => asked,
        };
        let mut stdin = child.stdin.take();
        let writer = std::thread::spawn(move || {
            if let Some(mut stdin) = stdin.take() {
                let _ = stdin.write_all(input.as_bytes());
            }
        });
        let said = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let said = Arc::clone(&said);
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = stderr.read_to_string(&mut text);
                if let Ok(mut said) = said.lock() {
                    *said = text;
                }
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
        let within = interrupt.with_timeout(LONGEST);
        let mut heard = Heard::default();
        let outcome = loop {
            if interrupt.is_raised() {
                break Err("stopped".to_string());
            }
            if within.is_raised() {
                break Err(format!("no answer in {} seconds", LONGEST.as_secs()));
            }
            match lines.recv_timeout(POLL) {
                Ok(line) => {
                    let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                    match self.heard(&event, &mut heard) {
                        Ok(true) => break Ok(()),
                        Ok(false) => {}
                        Err(why) => break Err(why),
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // (What it wrote on its way out says why.)
                    super::leave(&mut child, group);
                    std::thread::sleep(POLL);
                    let why = said.lock().map(|s| s.clone()).unwrap_or_default();
                    let last: Vec<&str> = why.trim().lines().rev().take(6).collect();
                    let last = last.into_iter().rev().collect::<Vec<_>>().join("\n");
                    let why = if last.is_empty() { "it ended without an answer".to_string() } else { last };
                    break Err(format!("`{}`: {}", self.cli.program(), why.chars().take(800).collect::<String>()));
                }
            }
        };
        crate::process::kill_group(group, &mut child);
        let _ = writer.join();
        if self.cli == Cli::Cursor {
            cursor_keep(dir.path());
        }
        outcome?;
        results(&heard.answer).ok_or_else(|| {
            let answer: String = heard.answer.chars().take(300).collect();
            format!("`{}` answered with no list of results: {answer}", self.cli.program())
        })
    }
}

/// The results an answer lists: its JSON, alone or among other words (the model Cursor's Auto chose, a fence of
/// Markdown).
fn results(answer: &str) -> Option<Value> {
    let (from, to) = (answer.find('{')?, answer.rfind('}')?);
    let mut data: Value = serde_json::from_str(answer.get(from..=to)?).ok()?;
    Some(data["results"].take()).filter(Value::is_array)
}
