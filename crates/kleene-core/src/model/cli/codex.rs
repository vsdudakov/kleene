//! Codex, `codex exec`: its options as a model, in a session and for a search, what of its own is turned off,
//! the reading of its output, and how it tells what is left of the plan. The form it takes a schema in is in
//! [`schema`].

mod schema;
#[cfg(test)]
mod tests;

use super::agent::{Agent, Call, Output};
use super::plan::{Limit, left};
use super::search::{self, Heard};
use super::{SERVER, stub};
use crate::model::{Delta, Effort, ModelError, Reply, ToolCall, Usage};
use schema::{codex_answer, codex_schema};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// What Codex has of its own and kleene has no use for. Its shell stands in an empty read-only folder: gpt-6-luna
/// worked with it, not with kleene's tools, and answered that the project has no files. The rest is sent with every
/// call of the model, a third of the 15,000 tokens Codex 0.176 adds to each; its account of the folder, the sandbox
/// and the approvals is of that empty folder, not of the project.
pub(super) const CODEX_OFF: [&str; 12] = [
    "features.shell_tool=false",
    "features.apps=false",
    "features.browser_use=false",
    "features.browser_use_external=false",
    "features.computer_use=false",
    "features.image_generation=false",
    "features.multi_agent=false",
    "features.plugins=false",
    "web_search=\"disabled\"",
    "include_permissions_instructions=false",
    "include_apps_instructions=false",
    "include_environment_context=false",
];
/// Codex has its calls refused one after another as fast as it makes them;
/// this long with no further call after one, and its answer was that batch.
const BATCH_QUIET: Duration = Duration::from_millis(400);

pub(super) struct CodexExec;

impl Agent for CodexExec {
    fn program(&self) -> &'static str {
        "codex"
    }

    fn headless(&self) -> &'static str {
        "codex exec"
    }

    fn usual_models(&self) -> &'static [&'static str] {
        &["codex:auto", "codex:default"]
    }

    fn flags(&self, cmd: &mut Command, call: &Call<'_>) {
        cmd.args(["exec", "--json", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral"]);
        cmd.args(["--ignore-user-config", "--color", "never"]);
        for setting in CODEX_OFF {
            cmd.args(["-c", setting]);
        }
        // (A JSON string is a TOML basic string.)
        cmd.args(["-c", &format!("developer_instructions={}", Value::String(call.system.into()))]);
        cmd.args(["-c", &format!("model_reasoning_effort=\"{}\"", effort(call.request.effort))]);
        if let Some(port) = call.port {
            cmd.args(["-c", &format!("mcp_servers.{SERVER}.url=\"{}\"", stub::url(port))]);
            // (Waited for: else the first request may go before the tools are listed, and the model answers
            // that it has none.)
            cmd.args(["-c", &format!("mcp_servers.{SERVER}.required=true")]);
        }
        if let Some(model) = call.model {
            cmd.args(["-m", model]);
        }
        if call.request.schema.is_some() {
            cmd.arg("--output-schema").arg(call.dir.join("schema.json"));
        }
        // (In the order the conversation names them.)
        for picture in call.pictures.iter().flatten() {
            cmd.arg(format!("--image={}", picture.display()));
        }
        cmd.arg("-");
    }

    /// (The form of the answer is a file it is given the path of.)
    fn write_files(&self, dir: &Path, schema: Option<&Value>, _: Option<u16>) -> std::io::Result<()> {
        match schema {
            Some(schema) => std::fs::write(dir.join("schema.json"), codex_schema(schema).to_string()),
            None => Ok(()),
        }
    }

    fn prepare(&self, cmd: &mut Command, _: &Path, _: u16) -> std::io::Result<()> {
        cmd.args(["-c", &format!("mcp_servers.{SERVER}.tool_timeout_sec=86400")]);
        cmd.args(["-c", &format!("mcp_servers.{SERVER}.default_tools_approval_mode=\"approve\"")]);
        cmd.args(["-c", "approval_policy=\"never\""]);
        Ok(())
    }

    /// (`codex exec` reads its request to the end of its input, and ends with its turn: nothing further.)
    fn input(&self, _: &str, _: &Value, pieces: &[String], _: &[Vec<PathBuf>], _: Option<(&str, &Value)>) -> String {
        pieces.join("\n\n")
    }

    /// (It checks the text of a turn's start itself.)
    fn most_input(&self) -> Option<usize> {
        Some(1_048_576)
    }

    /// (Codex's pictures in a result are not tried.)
    fn sees_pictures(&self) -> bool {
        false
    }

    fn output_of_call(&self) -> Box<dyn Output> {
        Box::new(OneCall::default())
    }

    fn output_of_turn(&self) -> Box<dyn Output> {
        Box::new(InSession(OneCall::default()))
    }

    fn shaped(&self, answer: String, schema: &Value) -> String {
        codex_answer(&answer, schema["type"] != "object")
    }

    fn search_flags(&self, cmd: &mut Command, model: Option<&str>, dir: &Path) -> std::io::Result<()> {
        std::fs::write(dir.join("schema.json"), search::form().to_string())?;
        cmd.args(["exec", "--json", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral"]);
        cmd.args(["--ignore-user-config", "--color", "never"]);
        for setting in CODEX_OFF {
            cmd.args(["-c", if setting.starts_with("web_search=") { "web_search=\"live\"" } else { setting }]);
        }
        cmd.args(["-c", &format!("developer_instructions={}", Value::String(search::ASK.into()))]);
        cmd.args(["-c", "model_reasoning_effort=\"low\""]);
        if let Some(model) = model {
            cmd.args(["-m", model]);
        }
        cmd.arg("--output-schema").arg(dir.join("schema.json")).arg("-");
        Ok(())
    }

    fn search_event(&self, m: &Value, heard: &mut Heard) -> Result<bool, String> {
        match m["type"].as_str().unwrap_or_default() {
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
        Ok(false)
    }

    /// (`account/rateLimits/read` of its app server.)
    fn limits_asked(&self, cmd: &mut Command) -> Option<Vec<Value>> {
        cmd.arg("app-server");
        let client = json!({"name": "kleene", "version": env!("CARGO_PKG_VERSION")});
        Some(vec![
            json!({"id": 1, "method": "initialize", "params": {"clientInfo": client}}),
            json!({"method": "initialized"}),
            json!({"id": 2, "method": "account/rateLimits/read"}),
        ])
    }

    fn tells_limits(&self, said: &Value) -> bool {
        said["id"] == 2
    }

    fn limits(&self, said: &Value) -> Option<Vec<Limit>> {
        limits(&said["result"]["rateLimits"])
    }
}

/// Its levels of effort end at `xhigh`.
fn effort(effort: Effort) -> &'static str {
    match effort {
        Effort::None | Effort::Minimal | Effort::Low => "low",
        Effort::Medium | Effort::Auto => "medium",
        Effort::High => "high",
        Effort::Xhigh | Effort::Max => "xhigh",
    }
}

/// `codex exec --json` in a call of its own: whole items, no pieces of text as it is written.
#[derive(Default)]
struct OneCall {
    reply: Reply,
    /// When the last call of the step's came back refused, until another begins.
    quiet_since: Option<Instant>,
    /// The last error it told of; the reason, if it then ends with no answer.
    error: Option<String>,
}

impl Output for OneCall {
    fn event(&mut self, m: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        let item = &m["item"];
        let kind = item["type"].as_str().unwrap_or_default();
        let ours = kind == "mcp_tool_call" && item["server"] == SERVER;
        match m["type"].as_str().unwrap_or_default() {
            "item.started" | "item.completed" if !ours && !self.reply.tool_calls.is_empty() => {
                // It went on after its calls (to say they did not run): the answer was the calls.
                return Ok(true);
            }
            "item.started" if ours => {
                self.quiet_since = None;
                let name = item["tool"].as_str().unwrap_or_default().to_string();
                on(&Delta::Tool(name.clone()));
                let arguments = if item["arguments"].is_null() { "{}".into() } else { item["arguments"].to_string() };
                self.reply.tool_calls.push(ToolCall { id: String::new(), name, arguments });
            }
            "item.completed" if ours => self.quiet_since = Some(Instant::now()),
            "item.completed" if kind == "agent_message" => {
                let text = item["text"].as_str().unwrap_or_default();
                if !self.reply.content.is_empty() {
                    self.reply.content.push_str("\n\n");
                }
                self.reply.content.push_str(text);
                on(&Delta::Text(text.into()));
            }
            "item.completed" if kind == "reasoning" => {
                let text = item["text"].as_str().unwrap_or_default();
                self.reply.reasoning.push_str(text);
                on(&Delta::Reasoning(text.into()));
            }
            "turn.completed" => {
                let n = |key: &str| m["usage"][key].as_u64();
                if let Some(prompt) = n("input_tokens") {
                    self.reply.usage = Some(Usage {
                        estimated: false,
                        prompt,
                        completion: n("output_tokens").unwrap_or(0),
                        cached: n("cached_input_tokens"),
                        cost_usd: None,
                    });
                }
                return Ok(true);
            }
            "turn.failed" => {
                let why = m["error"]["message"].as_str().map(String::from).or_else(|| self.error.take());
                return Err(ModelError::Server(why.unwrap_or_else(|| "the turn failed".into())));
            }
            // (Said of each try at reaching its provider too, "Reconnecting... 1/5": it goes on.)
            "error" => self.error = m["message"].as_str().map(String::from),
            _ => {}
        }
        Ok(false)
    }

    fn batch_over(&self) -> bool {
        self.quiet_since.is_some_and(|at| at.elapsed() >= BATCH_QUIET)
    }

    fn error(&self) -> Option<String> {
        self.error.clone()
    }

    fn reply(self: Box<Self>) -> Reply {
        self.reply
    }
}

/// Its output in a session. (Its calls are the ones the server holds; its account of them is not read twice.)
struct InSession(OneCall);

impl Output for InSession {
    fn event(&mut self, event: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        let done = self.0.event(event, on);
        self.0.reply.tool_calls.clear();
        done.map(|_| event["type"] == "turn.completed")
    }

    fn error(&self) -> Option<String> {
        self.0.error.clone()
    }

    fn reply(self: Box<Self>) -> Reply {
        self.0.reply
    }
}

/// The limits of the plan in its answer to `account/rateLimits/read`.
fn limits(said: &Value) -> Option<Vec<Limit>> {
    said.as_object()?;
    let limit = |said: &Value| {
        Some(Limit {
            window: match said["windowDurationMins"].as_u64()? {
                10_080 => "week".into(),
                minutes if minutes % 1440 == 0 => format!("{}d", minutes / 1440),
                minutes if minutes % 60 == 0 => format!("{}h", minutes / 60),
                minutes => format!("{minutes}m"),
            },
            model: None,
            left: left(said["usedPercent"].as_f64()?),
            resets_at: said["resetsAt"].as_u64(),
        })
    };
    Some([limit(&said["primary"]), limit(&said["secondary"])].into_iter().flatten().collect())
}
