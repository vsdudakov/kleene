//! The built-in tools: files, the code index, the shell and memory.

mod code;
pub mod files;
mod memory;
mod shell;
pub mod workflow;

use super::{CallContext, Effect, Outcome, ToolProvider, ToolSpec, ToolView};
use crate::budget::Budget;
use crate::code_index::CodeIndex;
use crate::config::Limits;
use crate::memory::MemoryStore;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub struct Builtin {
    root: PathBuf,
    languages: Arc<crate::languages::Registry>,
    sandbox: Option<crate::sandbox::Sandbox>,
    protect: Vec<String>,
    limits: Limits,
    budget: Budget,
    index: Arc<dyn CodeIndex>,
    memory: Arc<Mutex<MemoryStore>>,
}

impl Builtin {
    pub fn new(
        root: PathBuf,
        protect: Vec<String>,
        limits: Limits,
        budget: Budget,
        index: Arc<dyn CodeIndex>,
        memory: Arc<Mutex<MemoryStore>>,
    ) -> Builtin {
        Builtin {
            root,
            languages: Arc::new(crate::languages::Registry::default()),
            sandbox: None,
            protect,
            limits,
            budget,
            index,
            memory,
        }
    }
}

fn spec(
    name: &str,
    label: &str,
    effect: Effect,
    subject: Option<&str>,
    description: &str,
    parameters: Value,
) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        label: label.into(),
        description: description.into(),
        parameters,
        effect,
        subject: subject.map(String::from),
    }
}

fn object(properties: &Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required})
}

fn name_only(what: &str) -> Value {
    object(&json!({"name": {"type": "string", "description": what}}), &["name"])
}

/// Candidates shown per page, at most.
const PAGE: usize = 60;

impl Builtin {
    /// `literals` and `matches`: the harness's own searches, paged.
    fn candidates(&self, name: &str, args: &Value) -> Outcome {
        use crate::project::candidates;
        let list = |key: &str| -> Vec<String> {
            args.get(key)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        let number = |key: &str, default: usize| args.get(key).and_then(Value::as_u64).map_or(default, |n| n as usize);
        let (offset, limit) = (number("offset", 0), number("limit", PAGE).clamp(1, PAGE));
        let files = crate::code_index::project_files(&self.root);
        let found = if name == "literals" {
            Ok(candidates::literals_with(
                &self.languages,
                &self.root,
                &files,
                &list("globs"),
                &list("exclude_calls"),
                2,
            ))
        } else {
            let pattern = args.get("pattern").and_then(Value::as_str).unwrap_or_default();
            let literal = args.get("literal").and_then(Value::as_bool).unwrap_or(false);
            candidates::matches(&self.root, &files, &list("globs"), pattern, literal)
        };
        match found {
            Ok(found) => Outcome::done(
                candidates::page(&found, offset, limit),
                crate::tools::ToolView::Summary(format!("{} found", found.len())),
            ),
            Err(why) => Outcome::failed(format!("The pattern does not parse: {why}")),
        }
    }

    /// Use the same language services as the session's harness.
    pub fn with_languages(mut self, languages: Arc<crate::languages::Registry>) -> Self {
        self.languages = languages;
        self
    }

    /// Runs the model's shell commands in `sandbox`.
    pub fn sandboxed(mut self, sandbox: Option<crate::sandbox::Sandbox>) -> Builtin {
        self.sandbox = sandbox;
        self
    }
}

impl ToolProvider for Builtin {
    fn specs(&self) -> Vec<ToolSpec> {
        use Effect::{Change, Execute, Observe};
        let s = json!({"type": "string"});
        let n = json!({"type": "integer"});
        let block = json!({"type": "string", "enum": ["human", "persona", "project"]});
        vec![
            spec(
                "list_clients",
                "MCP clients",
                Observe,
                None,
                "List connected MCP clients, tool schemas and effects. Use the actual schemas; never invent service APIs.",
                object(&json!({}), &[]),
            ),
            spec(
                "plan_work",
                "Plan",
                Observe,
                None,
                "Record the question and a bounded list of verifiable investigation or service steps.",
                serde_json::to_value(schemars::schema_for!(workflow::Plan)).expect("plan schema"),
            ),
            spec(
                "assess_result",
                "Assess",
                Observe,
                None,
                "Assess observed evidence against the plan. Cite actual call IDs and exact quotes. Continue, request an experiment, conclude, or report blocked.",
                serde_json::to_value(schemars::schema_for!(workflow::Report)).expect("assessment schema"),
            ),
            spec(
                "experiment",
                "Experiment",
                Execute,
                None,
                "Run a discriminating probe or literal argv command in a private copy of the project. No experiment edits are published. Nonzero exit is evidence, not an infrastructure success claim.",
                serde_json::to_value(schemars::schema_for!(crate::languages::probe::Proposal)).expect("probe schema"),
            ),
            spec(
                "read",
                "Read",
                Observe,
                Some("path"),
                "Read a file. A picture (PNG, JPEG, GIF, WebP and others) is shown to you: read it to look at it. Small files come whole; a big one gives its outline. For a range, prefer start and count: start=190, count=80 reads lines 190–269. Alternatively use start and end, where end is the inclusive last line number. To read several files at once, name the others in `also`: each comes whole (or its outline), one after another, in this one call.",
                object(
                    &json!({
                        "path": s,
                        "start": {"type": "integer", "minimum": 1, "description": "First line number (1-based, inclusive); defaults to 1."},
                        "count": {"type": "integer", "minimum": 1, "description": "Number of lines to read from start, capped by the read limit. If both count and end are supplied, count takes precedence."},
                        "end": {"type": "integer", "minimum": 1, "description": "Inclusive last line number, not a count; must be >= start. Prefer count; do not combine with count."},
                        "also": {"type": "array", "items": {"type": "string"}, "maxItems": 8, "description": "More files to read whole in the same call."}
                    }),
                    &["path"],
                ),
            ),
            spec(
                "edit",
                "Update",
                Change,
                Some("path"),
                "Replace exact text in a file. `old` is copied exactly from the file and occurs once; `new` replaces it.",
                object(&json!({"path": s, "old": s, "new": s}), &["path", "old", "new"]),
            ),
            spec(
                "write",
                "Write",
                Change,
                Some("path"),
                "Create a new file.",
                object(&json!({"path": s, "content": s}), &["path", "content"]),
            ),
            spec(
                "shell",
                "Shell",
                Execute,
                Some("command"),
                "Run a shell command in the project root. Prefer the narrowest check.",
                object(&json!({"command": s, "timeout": {"type": "integer", "description": "seconds"}}), &["command"]),
            ),
            spec(
                "symbol",
                "Symbol",
                Observe,
                Some("name"),
                "Where a symbol (function, type, class) is defined.",
                name_only("the symbol's name"),
            ),
            spec(
                "usages",
                "Usages",
                Observe,
                Some("name"),
                "Where a symbol is used or called.",
                name_only("the symbol's name"),
            ),
            spec(
                "implementations",
                "Implementations",
                Observe,
                Some("name"),
                "Types that implement or extend a trait, interface or class.",
                name_only("the trait, interface or class"),
            ),
            spec(
                "outline",
                "Outline",
                Observe,
                Some("path"),
                "The symbols of one file with their lines.",
                object(&json!({"path": s}), &["path"]),
            ),
            spec(
                "search",
                "Search",
                Observe,
                Some("query"),
                "Search files, symbols and text in the project by a word or an exact phrase. A folder (`crates/app/src`) lists its files; a file's name (`pipeline.rs`) says where it is. The query is not a regex: `a|b` or `[a-z]` finds nothing.",
                object(&json!({"query": s}), &["query"]),
            ),
            spec(
                "todo",
                "Tasks",
                Observe,
                None,
                "Keep your task list for this request: the whole list each time, each item with done true or false. The person sees it.",
                object(
                    &json!({"items": {"type": "array", "items": object(&json!({"text": s, "done": {"type": "boolean"}}), &["text", "done"])}}),
                    &["items"],
                ),
            ),
            spec(
                "literals",
                "Literals",
                Observe,
                Some("globs"),
                "String literals in the files the globs select (all source when empty), with path:line, leaving out those inside the calls named in exclude_calls (e.g. [\"t\", \"tr!\"]). For finding text that is not translated, not configurable, or hardcoded. Paged: offset, limit.",
                object(
                    &json!({"globs": {"type": "array", "items": s}, "exclude_calls": {"type": "array", "items": s}, "offset": n, "limit": n}),
                    &[],
                ),
            ),
            spec(
                "matches",
                "Matches",
                Observe,
                Some("pattern"),
                "Lines that match a pattern (a regex, or exact text with literal: true) in the files the globs select, with path:line. Paged: offset, limit.",
                object(
                    &json!({"pattern": s, "literal": {"type": "boolean"}, "globs": {"type": "array", "items": s}, "offset": n, "limit": n}),
                    &["pattern"],
                ),
            ),
            spec(
                "start_agent",
                "Agent",
                Observe,
                Some("task"),
                "Ask for a background agent to do a task while you go on (the person's /bg does the same). It runs on its own and shows in the person's tray; the harness starts or queues it. flow: chat (default), review (the uncommitted changes) or fix (make the check pass). read_only: true when it only needs to look. Returns its id; read its result with agent_result.",
                object(
                    &json!({"task": s, "flow": {"type": "string", "enum": ["chat", "review", "spike", "fix", "implement"]}, "read_only": {"type": "boolean"}}),
                    &["task"],
                ),
            ),
            spec(
                "workflow",
                "Workflow",
                Observe,
                Some("flow"),
                "Run one of kleene's workflows on a part of the work and get its account back: review (a pull request, a branch's or the uncommitted changes, named files or folders; publish: true posts its report on the pull request), self-review (your change so far: findings to repair), and the artist's — render, bake, optimize, texture, model3d, picture, unity. task says what it is to do, in the person's words. Use one when the work is what it is made for; it runs with your permissions and returns its answer, the files it changed and what it found.",
                object(&json!({"flow": s, "task": s, "publish": {"type": "boolean"}}), &["flow", "task"]),
            ),
            spec(
                "report_findings",
                "Review findings",
                Observe,
                None,
                "Finish the review with structured findings. Each must cite a file you read and its actual line. Use an empty list for no findings. A cited line proves provenance, not the correctness of the claim.",
                serde_json::to_value(schemars::schema_for!(crate::artifacts::findings::Proposal))
                    .expect("schema serializes"),
            ),
            spec(
                "propose_check",
                "Check proposal",
                Execute,
                Some("command"),
                "Propose one regression check. Prefer source (an existing project file) and code (a check in its runtime language). For Rust, code is fn main() using project::<public API>; the adapter links the built crate and runs it in a temporary directory. For Python provide imports and assertions; for TypeScript/JavaScript use JavaScript importing the actual build output. Alternatively give program and literal args. The original check runs first, then this executable, before and after the repair. Do not repeat the original build/check or wrap code in shell quotes. Assert the required behavior without modifying files. Available only before acceptance.",
                serde_json::to_value(schemars::schema_for!(crate::languages::probe::Proposal))
                    .expect("schema serializes"),
            ),
            spec(
                "agent_result",
                "Agent result",
                Observe,
                Some("id"),
                "How a background agent you started ended: its report, or that it still runs.",
                object(&json!({"id": n}), &["id"]),
            ),
            spec(
                "memory_get",
                "Memory",
                Observe,
                Some("block"),
                "Read a memory block.",
                object(&json!({"block": block}), &["block"]),
            ),
            spec(
                "memory_set",
                "Remember",
                Observe,
                Some("block"),
                "Replace a memory block's whole text. Keep durable facts only: commands, conventions, where things are.",
                object(&json!({"block": block, "text": s}), &["block", "text"]),
            ),
            spec(
                "memory_add",
                "Remember",
                Observe,
                Some("block"),
                "Add one line to a memory block and keep the rest: a durable fact, or how the person wants something done (what they corrected, what they answered when asked).",
                object(&json!({"block": block, "text": s}), &["block", "text"]),
            ),
            spec(
                "ask",
                "Ask",
                Observe,
                Some("question"),
                "Ask the person one short question and wait for the answer. Only when the request can be read in ways that lead to different work and neither the conversation, the memory nor the repository settles it. Give 2 to 4 `options` when the answers can be listed. Never ask for permission or for what a tool can find out.",
                object(&json!({"question": s, "options": {"type": "array", "items": s}}), &["question"]),
            ),
            spec(
                "memory_replace",
                "Remember",
                Observe,
                Some("block"),
                "Replace exact text inside a memory block.",
                object(&json!({"block": block, "old": s, "new": s}), &["block", "old", "new"]),
            ),
        ]
    }

    fn prepare(&self, name: &str, args: &Value) -> Option<Result<Value, String>> {
        if !matches!(name, "propose_check" | "experiment") {
            return None;
        }
        Some(
            serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid check proposal: {e}"))
                .and_then(|proposal| crate::languages::probe::prepare(&self.languages, &self.root, proposal))
                .and_then(|command| serde_json::to_value(command).map_err(|e| e.to_string())),
        )
    }

    fn call(&mut self, name: &str, args: &Value, context: &mut CallContext) -> Option<Outcome> {
        let outcome = match name {
            "read" => self.read(args, context),
            "edit" => self.edit(args, context),
            "write" => self.write(args, context),
            "shell" => self.shell(args, context),
            "plan_work" => workflow::plan(args, context),
            "assess_result" => workflow::assess(args, context),
            "experiment" => self.experiment(args, context),
            "list_clients" => Outcome::failed("Client discovery is handled by the engine."),
            "propose_check" => propose_check(args, context),
            "report_findings" => self.report_findings(args, context),
            "symbol" | "usages" | "implementations" | "outline" | "search" => self.lookup(name, args, context),
            "memory_get" | "memory_set" | "memory_add" | "memory_replace" => self.remember(name, args),
            "ask" => Outcome::failed("There is nobody to ask here; decide and say what you assumed."),
            "todo" => todo(args),
            "start_agent" | "agent_result" | "workflow" => {
                Outcome::failed("Agents and workflows are started by the engine, not here.")
            }
            "literals" | "matches" => self.candidates(name, args),
            _ => return None,
        };
        Some(outcome)
    }
}

impl Builtin {
    fn report_findings(&self, args: &Value, context: &mut CallContext) -> Outcome {
        if !context.allow_findings {
            return Outcome::refused("Structured findings belong to a review step.");
        }
        let proposal = match serde_json::from_value(args.clone()) {
            Ok(value) => value,
            Err(e) => return Outcome::failed(format!("Invalid finding schema: {e}")),
        };
        match crate::artifacts::findings::Findings::accept(&self.root, &context.shown, proposal) {
            Ok(findings) => {
                let count = findings.entries.len();
                context.findings = Some(findings);
                Outcome::done(
                    format!("{count} findings recorded with code citations."),
                    ToolView::Summary(format!("{count} review findings")),
                )
            }
            Err(why) => Outcome::failed(why),
        }
    }
}

fn propose_check(args: &Value, context: &mut CallContext) -> Outcome {
    if !context.allow_check_proposal {
        return Outcome::refused("Check proposals are only accepted during reproduction, before the check is pinned.");
    }
    let proposal: crate::artifacts::ProposedCheck = match serde_json::from_value(args.clone()) {
        Ok(value) => value,
        Err(e) => return Outcome::failed(format!("Invalid check proposal: {e}")),
    };
    if let Err(why) = proposal.validate() {
        return Outcome::failed(why);
    }
    if context.proposed_check.is_some() {
        return Outcome::failed("One check proposal at a time; wait for its result.");
    }
    context.proposed_check = Some(proposal);
    Outcome::done(
        "Check proposed. The harness will run it; it is not yet accepted evidence.",
        ToolView::Summary("Regression check proposed".into()),
    )
}

/// `todo`: the model's task list, shown to the person and echoed back short.
fn todo(args: &Value) -> Outcome {
    let items: Vec<(String, bool)> = args["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| Some((i["text"].as_str()?.to_string(), i["done"].as_bool().unwrap_or(false))))
        .collect();
    if items.is_empty() {
        return Outcome::failed("Give `items`: each with `text` and `done`.");
    }
    let done = items.iter().filter(|(_, d)| *d).count();
    // (A list all done is the work's end: said so, a model does not send it again and again instead of answering.)
    let text = if done == items.len() {
        format!(
            "Task list kept: all {done} done. Do not send the list again: give your final answer now, in words, with no tool call."
        )
    } else {
        format!("Task list kept: {done} of {} done.", items.len())
    };
    Outcome::done(text, crate::tools::ToolView::Checklist(items))
}
