//! Deferred connectors, as Claude Code defers a connector's tools: the built-in browser, and MCP servers
//! with `"defer": true`. None is started with the session. The model has one tool, `tool_search`, whose
//! description names them; a search starts the connectors it reaches, and their tools join the session's
//! from then on, offered like any other connector's (`<connector>__<tool>`).

use super::{McpClient, McpServerConfig};
use crate::tools::{CallContext, Effect, Outcome, ToolProvider, ToolSpec, ToolView};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

pub const TOOL_SEARCH: &str = "tool_search";

/// A source of tools started only when the model looks for them.
pub trait Connector: Send {
    /// The prefix of its tools' names: `browser` for `browser__open`.
    fn name(&self) -> &str;
    fn start(&self) -> Result<Box<dyn ToolProvider>, String>;
}

/// An MCP server named in the settings with `"defer": true`.
pub struct DeferredServer {
    pub config: McpServerConfig,
    pub root: PathBuf,
    pub timeout: Duration,
}

impl Connector for DeferredServer {
    fn name(&self) -> &str {
        &self.config.name
    }

    fn start(&self) -> Result<Box<dyn ToolProvider>, String> {
        Ok(Box::new(McpClient::start_with_timeout(&self.config, &self.root, self.timeout)?))
    }
}

type Started = Option<Box<dyn ToolProvider>>;

pub struct Deferred {
    connectors: Vec<(Box<dyn Connector>, Started)>,
}

impl Deferred {
    /// `None` when nothing is deferred: there is nothing to search for.
    pub fn new(connectors: Vec<Box<dyn Connector>>) -> Option<Deferred> {
        (!connectors.is_empty()).then(|| Deferred { connectors: connectors.into_iter().map(|c| (c, None)).collect() })
    }

    fn search_spec(&self) -> ToolSpec {
        let names: Vec<&str> = self.connectors.iter().map(|(c, _)| c.name()).collect();
        ToolSpec {
            name: TOOL_SEARCH.into(),
            label: "ToolSearch".into(),
            description: format!(
                "Loads the tools of a connector that is not loaded yet: {}. Give words of what you need \
                 (`browser`, `click`), or `select:<tool>,<tool>` for exact names. The connector is started and \
                 the tools found are offered to you from your next call on, named `<connector>__<tool>`: call \
                 them then as any other tool.",
                names.join(", ")
            ),
            parameters: json!({"type": "object", "properties": {"query": {"type": "string", "description": "Words of what is needed, or select:<name>,<name>."}}, "required": ["query"]}),
            effect: Effect::Observe,
            subject: Some("query".into()),
        }
    }

    fn started(&self) -> impl Iterator<Item = &Box<dyn ToolProvider>> {
        self.connectors.iter().filter_map(|(_, p)| p.as_ref())
    }

    fn search(&mut self, query: &str) -> Outcome {
        let query = query.trim().to_lowercase();
        let selected: Option<Vec<String>> =
            query.strip_prefix("select:").map(|s| s.split(',').map(|n| n.trim().to_string()).collect());
        let words: Vec<&str> =
            query.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).collect();
        let mut failed = Vec::new();
        for (connector, started) in &mut self.connectors {
            if started.is_none() {
                match connector.start() {
                    Ok(provider) => *started = Some(provider),
                    Err(why) => failed.push(format!("{}: {why}", connector.name())),
                }
            }
        }
        let mut found = Vec::new();
        for (connector, started) in &self.connectors {
            let Some(provider) = started else { continue };
            let whole = words.iter().any(|w| *w == connector.name().to_lowercase());
            for spec in provider.specs() {
                let text = format!("{} {}", spec.name, spec.description).to_lowercase();
                let hit = selected.as_ref().map_or_else(
                    || whole || words.is_empty() || words.iter().any(|w| text.contains(w)),
                    |names| names.iter().any(|n| n.eq_ignore_ascii_case(&spec.name)),
                );
                if hit {
                    found.push(format!("{} — {}", spec.name, spec.description));
                }
            }
        }
        let mut text = if found.is_empty() {
            "No tool matches; search with other words.".to_string()
        } else {
            format!("Loaded; call these from your next call on:\n{}", found.join("\n"))
        };
        if !failed.is_empty() {
            text.push_str(&format!("\nNot started: {}", failed.join("; ")));
        }
        let lines = text.lines().map(String::from).collect();
        if found.is_empty() && !failed.is_empty() {
            Outcome::failed(text)
        } else {
            Outcome::done(text, ToolView::Lines(lines))
        }
    }
}

impl ToolProvider for Deferred {
    /// `tool_search`, and the tools of every connector a search started.
    fn specs(&self) -> Vec<ToolSpec> {
        let mut specs = vec![self.search_spec()];
        specs.extend(self.started().flat_map(|p| p.specs()));
        specs
    }

    fn prepare(&self, name: &str, args: &Value) -> Option<Result<Value, String>> {
        self.started().find_map(|p| p.prepare(name, args))
    }

    fn call(&mut self, name: &str, args: &Value, context: &mut CallContext) -> Option<Outcome> {
        if name == TOOL_SEARCH {
            return Some(self.search(args["query"].as_str().unwrap_or_default()));
        }
        self.connectors.iter_mut().filter_map(|(_, p)| p.as_mut()).find_map(|p| p.call(name, args, context))
    }
}
