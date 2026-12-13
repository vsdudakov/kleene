//! The commit and the comment for a change to a pull request, written the way the project writes its own: by the
//! model, from the project's instructions (AGENTS.md, CLAUDE.md and the files they name) and its recent commits —
//! never the person's request copied, nor kleene's answer to them, in their language.
use crate::model::{Effort, Model, Request};
use serde::Deserialize;
use serde_json::json;

/// What a project's own text about commits and pull requests is found by, in the files its instructions link.
pub(super) const WORDS: &[&str] = &["pull", "pr", "rules", "contributing", "commit", "commits", "git"];

/// What the model wrote: the commit's message and what the comment says was done.
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub(super) struct Written {
    pub commit: String,
    pub body: String,
}

/// Everything the writer is shown.
pub(super) struct Facts<'a> {
    pub instructions: &'a str,
    pub commits: String,
    pub request: &'a str,
    pub report: &'a str,
    pub diff: String,
}

const RULES: &str = "Write the commit for the change below, and the comment on its pull request that says what was done, as this project's people write theirs.\n\
- Follow the project's instructions on commits, pull requests and outward text: they come first.\n\
- Language: the one the project's commits are written in (English when unsure), never the language of the conversation the change came from; another only when the person's request explicitly asks for it.\n\
- commit: in the form of the project's recent commits (a conventional-commit prefix when they use one), saying what the change does.\n\
- body: what changed and why, then how it was checked. Facts only: no preamble, no promises, no sentence without a fact; identifiers, paths and errors exactly as they are.\n\
- `#<number>` is this repository's issue or pull request on GitHub: an item of another tracker is written with its tracker's name (\"Rollbar item 367\") or as a link.\n\
- No mention of an assistant, of AI, or of the conversation the change came from.\n\
Return JSON only: {\"commit\": ..., \"body\": ...}.";

fn schema() -> serde_json::Value {
    let text = json!({"type": "string"});
    json!({
        "type": "object",
        "properties": {"commit": text, "body": text},
        "required": ["commit", "body"],
        "additionalProperties": false
    })
}

/// What the model writes from `facts`; `None` when it gave nothing usable (the caller asks once more).
pub(super) fn write(model: &dyn Model, facts: &Facts<'_>) -> Option<Written> {
    let mut shown = String::new();
    if !facts.instructions.trim().is_empty() {
        shown.push_str(&format!("The project's instructions:\n{}\n\n", facts.instructions.trim()));
    }
    shown.push_str(&format!("The project's recent commits:\n{}\n\n", facts.commits.trim()));
    shown.push_str(&format!("The person's request (what they asked; not its language): {}\n\n", facts.request.trim()));
    shown.push_str(&format!(
        "What was done and how it was checked (the worker's report; its language is not the project's):\n{}\n\n",
        facts.report.trim()
    ));
    shown.push_str(&format!("The change:\n{}", facts.diff));
    let messages = [json!({"role": "system", "content": RULES}), json!({"role": "user", "content": shown})];
    let (none, schema) = (json!([]), schema());
    let request = Request {
        messages: &messages,
        tools: &none,
        effort: Effort::Low,
        max_tokens: 4096,
        require_tool: false,
        schema: Some(("pull_request", &schema)),
    };
    let reply = model.complete(&request, &crate::Interrupt::default(), &mut |_| {}).ok()?;
    parse(&reply.content)
}

/// The JSON in `text`, fenced or not.
fn parse(text: &str) -> Option<Written> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let written: Written = serde_json::from_str(text.get(start..=end)?).ok()?;
    (!written.commit.trim().is_empty() && !written.body.trim().is_empty()).then_some(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_model_wrote_is_read_fenced_or_not() {
        let text = "```json\n{\"commit\": \"fix(rollbar): retry\", \"body\": \"## Summary\\nRetries.\"}\n```";
        assert_eq!(parse(text).unwrap().commit, "fix(rollbar): retry");
        assert_eq!(parse("{\"commit\": \"\", \"body\": \"x\"}"), None, "no commit");
        assert_eq!(parse("no json"), None);
    }
}
