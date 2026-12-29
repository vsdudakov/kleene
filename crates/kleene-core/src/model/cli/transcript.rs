//! The conversation as an agent's program is given it: the system prompt, and the messages as a transcript, one
//! piece a message; cut at its beginning when it is longer than the model takes; and the step's tools as the MCP
//! tools the agent is offered.

use super::agent::Agent;
use crate::model::{ModelError, Request, images};
use serde_json::{Value, json};
use std::path::PathBuf;

/// How an agent is told it is called, one process a call. (A session's: [`super::live::PROTOCOL`].)
pub(super) const PROTOCOL: &str = "\n\n# How you are called\n\
You are the model inside the Kleene harness, called once for each step of its work. \
What was said and done so far is given to you as a transcript: <user> messages, <assistant> messages \
(your own earlier replies, with the <tool_call>s you made) and each <tool_result>. Write only your next reply.\n\
To act, call the tools of the MCP server `kleene`: a tool these instructions call `read` is that server's `read`. \
Call them as tools, never as text, several at once when they do not depend on each other, then stop: \
the harness runs them and calls you again with their results. A call that comes back as not run, refused or \
cancelled was taken by the harness all the same; do not repeat it and do not comment on it.\n\
You have no other tools: no shell, no files and no web of your own. Never write the transcript's tags yourself.";

/// A message's content as text: a string as it is, the text parts of a list joined by lines.
pub(super) fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Array(parts) => {
            parts.iter().filter_map(|p| p["text"].as_str().map(String::from)).collect::<Vec<_>>().join("\n")
        }
        other => other.to_string(),
    }
}

/// The system prompt and the conversation as the agent is given it: one
/// piece a message, so a conversation that grew by a message begins with the
/// same pieces (what the agent's provider caches). A call is written with the name the agent calls the tool by
/// (`prefix` and the tool's: Claude Code's `mcp__kleene__read`), so that it copies what it sees and calls it right.
pub(super) fn transcript(request: &Request<'_>, prefix: &str) -> (String, Vec<String>, Vec<Vec<PathBuf>>) {
    let mut system = String::new();
    let mut rest = request.messages;
    while let Some(first) = rest.first().filter(|m| m["role"] == "system") {
        if !system.is_empty() {
            system.push_str("\n\n");
        }
        system.push_str(&text_of(&first["content"]));
        rest = &rest[1..];
    }
    system.push_str(PROTOCOL);
    let mut pieces = Vec::new();
    // The pictures the tools' results show, beside the piece that names each.
    let mut pictures = images::of_messages(rest);
    for message in rest {
        let content = text_of(&message["content"]);
        pieces.push(match message["role"].as_str().unwrap_or("user") {
            "assistant" => {
                let mut piece = format!("<assistant>\n{content}");
                for call in message["tool_calls"].as_array().into_iter().flatten() {
                    let f = &call["function"];
                    piece.push_str(&format!(
                        "\n<tool_call id=\"{}\" name=\"{prefix}{}\">{}</tool_call>",
                        call["id"].as_str().unwrap_or_default(),
                        f["name"].as_str().unwrap_or_default(),
                        f["arguments"].as_str().map_or_else(|| f["arguments"].to_string(), String::from)
                    ));
                }
                piece + "\n</assistant>"
            }
            "tool" => format!(
                "<tool_result id=\"{}\">\n{content}\n</tool_result>",
                message["tool_call_id"].as_str().unwrap_or_default()
            ),
            "system" => format!("<system>\n{content}\n</system>"),
            _ => format!("<user>\n{content}\n</user>"),
        });
    }
    let mut last = String::new();
    if request.require_tool {
        last.push_str("Your next reply must call a tool.");
    }
    if request.schema.is_some() {
        last.push_str("Your next reply is data: answer in the required JSON form only.");
    }
    if !last.is_empty() {
        pieces.push(format!("<system>\n{last}\n</system>"));
    }
    if pieces.is_empty() {
        pieces.push("<user>\n\n</user>".into());
    }
    pictures.resize(pieces.len(), Vec::new());
    (system, pieces, pictures)
}

/// Only a new process gets the history. Keep the saved messages and live session indices intact.
pub(super) fn fit_history(
    agent: &dyn Agent,
    request: &Request<'_>,
    system: &str,
    pieces: &mut Vec<String>,
    pictures: &mut Vec<Vec<PathBuf>>,
) -> Result<(), ModelError> {
    let fixed = agent.fixed_size(system, request);
    // Inverse of budget::estimate_tokens. Codex also checks the text of turn/start itself.
    let mut limit = (request.prompt_tokens.saturating_mul(7) / 2).saturating_sub(fixed);
    if let Some(most) = agent.most_input() {
        limit = limit.min(most);
    }
    let sizes: Vec<_> = pieces.iter().map(|p| p.chars().count() + 2).collect();
    let mut total = sizes.iter().sum::<usize>().saturating_sub(2);
    if total <= limit {
        return Ok(());
    }
    let messages = request.messages;
    let messages = &messages[messages.iter().take_while(|m| m["role"] == "system").count()..];
    let user = messages.iter().rposition(|m| m["role"] == "user");
    let omitted = "<system>Earlier messages omitted to fit the context.</system>";
    let notice_size = omitted.len() + 2;
    total += notice_size;
    let mut end = 0;
    let mut show_notice = true;
    while total > limit {
        let start = end;
        end += 1;
        // A call and all its results leave together. Keep the latest exchange and any final instructions.
        while end < messages.len() && messages[end]["role"] == "tool" {
            end += 1;
        }
        if end >= messages.len() {
            if start > 0 && total - notice_size <= limit {
                end = start;
                show_notice = false;
                break;
            }
            return Err(ModelError::Limit(format!(
                "The latest request and required instructions exceed the available context ({limit} characters for messages). Shorten the request or tool output."
            )));
        }
        if Some(start) != user {
            total -= sizes[start..end].iter().sum::<usize>();
        }
    }
    let mut kept = Vec::new();
    let mut images = Vec::new();
    if show_notice {
        kept.push(omitted.to_owned());
        images.push(Vec::new());
    }
    if let Some(i) = user.filter(|&i| i < end) {
        kept.push(std::mem::take(&mut pieces[i]));
        images.push(std::mem::take(&mut pictures[i]));
    }
    pieces.splice(..end, kept);
    pictures.splice(..end, images);
    Ok(())
}

/// The failure an agent's program ended with, `why` being what it said: an input too long for its model is a
/// limit, anything else a dropped connection, to be asked again.
pub(super) fn stream_error(why: &str) -> ModelError {
    let detail = why.chars().take(800).collect();
    let lower = why.to_ascii_lowercase();
    if ["input_too_large", "input exceeds the maximum length", "context_length_exceeded", "prompt is too long"]
        .iter()
        .any(|s| lower.contains(s))
    {
        ModelError::Limit(detail)
    } else {
        ModelError::Stream(detail)
    }
}

/// The step's functions as MCP tools.
pub(super) fn mcp_tools(tools: &Value) -> Vec<Value> {
    tools
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            let f = tool.get("function").unwrap_or(tool);
            let name = f["name"].as_str()?;
            let schema = match &f["parameters"] {
                Value::Object(schema) if schema.get("type").is_some_and(|t| t == "object") => f["parameters"].clone(),
                _ => json!({"type": "object", "properties": {}}),
            };
            let description = f["description"].as_str().unwrap_or_default();
            // (A tool marked as only reading is one the agent may call several of at once.)
            let annotations = json!({"readOnlyHint": reads_only(name)});
            Some(json!({"name": name, "description": description, "inputSchema": schema, "annotations": annotations}))
        })
        .collect()
}

/// Whether kleene's tool `name` only reads, so that its calls of one step may run at once (`Toolbox::runs_beside`).
pub(super) fn reads_only(name: &str) -> bool {
    matches!(name, "read" | "grep" | "glob")
}
