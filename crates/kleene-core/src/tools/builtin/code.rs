//! The code index tools: `symbol`, `usages`, `implementations`, `outline`, `search`.

use super::Builtin;
use crate::code_index::Hit;
use crate::tools::{Outcome, ToolView};
use serde_json::Value;

const MOST_HITS: usize = 30;

impl Builtin {
    pub(super) fn lookup(&self, name: &str, args: &Value, context: &mut crate::tools::CallContext) -> Outcome {
        let key = match name {
            "outline" => "path",
            "search" => "query",
            _ => "name",
        };
        let what = args.get(key).and_then(Value::as_str).unwrap_or_default().trim();
        if what.is_empty() {
            return Outcome::failed(format!("Give `{key}`."));
        }
        let lines: Vec<String> = if name == "outline" {
            context.discovered.insert(what.into());
            self.index.outline(what)
        } else {
            let hits = match name {
                "symbol" => self.index.symbol(what),
                "usages" => self.index.usages(what),
                "implementations" => self.index.implementations(what),
                _ => self.index.search(what),
            };
            context.discovered.extend(hits.iter().take(MOST_HITS).map(|h| h.path.clone()));
            described(&hits)
        };
        if lines.is_empty() {
            return Outcome::done("Nothing found.", ToolView::Summary("Nothing found".into()));
        }
        let total = lines.len();
        let shown: Vec<String> = lines.into_iter().take(MOST_HITS).collect();
        let mut text = shown.join("\n");
        if total > MOST_HITS {
            text.push_str(&format!("\n… {} more, narrow the name or query", total - MOST_HITS));
        }
        let text = self.budget.clip(&text, "a narrower name or query");
        Outcome::done(text, ToolView::Lines(shown))
    }
}

fn described(hits: &[Hit]) -> Vec<String> {
    hits.iter().map(Hit::describe).collect()
}
