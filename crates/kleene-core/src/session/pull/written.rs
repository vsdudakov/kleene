//! A pull request written the way the project writes its own: its branch, commit, title and body by the model,
//! from the project's instructions (AGENTS.md, CLAUDE.md and the files they name), its pull request template and
//! its recent commits — never the person's request copied as the title, nor kleene's answer to them, in their
//! language, as the body.
use crate::model::{Effort, Model, Request};
use serde::Deserialize;
use serde_json::json;
use std::path::Path;

/// What a project's own text about branches, commits and pull requests is found by, in the files its
/// instructions link.
pub(super) const WORDS: &[&str] =
    &["pull", "pr", "rules", "contributing", "commit", "commits", "git", "branch", "branches"];

/// What the model wrote for the pull request.
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub(super) struct Written {
    pub branch: String,
    pub commit: String,
    pub title: String,
    pub body: String,
}

/// Everything the writer is shown.
pub(super) struct Facts<'a> {
    pub instructions: &'a str,
    pub template: Option<String>,
    pub commits: String,
    pub author: String,
    pub request: &'a str,
    pub report: &'a str,
    pub diff: String,
}

const RULES: &str = "Write the pull request for the change below, as this project's people write theirs.\n\
- Follow the project's instructions on branches, commits, pull requests and outward text: they come first.\n\
- Language: the one the project's commits are written in (English when unsure), never the language of the conversation the change came from; another only when the person's request explicitly asks for the pull request in it.\n\
- branch: the project's naming rule for a working branch if it has one (its author's first name is given); otherwise kleene/<a-few-words-in-kebab-case>.\n\
- commit and title: in the form of the project's recent commits (a conventional-commit prefix when they use one), saying what the change does.\n\
- body: the project's pull request template filled in when it has one (keep its headings and boxes; tick a box only when it is true, \"n/a — why\" when it does not apply); else what changed and why, then how it was checked. Facts only: no preamble, no promises, no sentence without a fact; identifiers, paths and errors exactly as they are.\n\
- `#<number>` is this repository's issue or pull request on GitHub: an item of another tracker is written with its tracker's name (\"Rollbar item 367\") or as a link.\n\
- No mention of an assistant, of AI, or of the conversation the change came from.\n\
Return JSON only: {\"branch\": ..., \"commit\": ..., \"title\": ..., \"body\": ...}.";

fn schema() -> serde_json::Value {
    let text = json!({"type": "string"});
    json!({
        "type": "object",
        "properties": {"branch": text, "commit": text, "title": text, "body": text},
        "required": ["branch", "commit", "title", "body"],
        "additionalProperties": false
    })
}

/// The pull request the model writes from `facts`; `None` when it gave nothing usable (the caller falls back).
pub(super) fn write(model: &dyn Model, facts: &Facts<'_>) -> Option<Written> {
    let mut shown = String::new();
    if !facts.instructions.trim().is_empty() {
        shown.push_str(&format!("The project's instructions:\n{}\n\n", facts.instructions.trim()));
    }
    if let Some(template) = &facts.template {
        shown.push_str(&format!("The project's pull request template:\n{}\n\n", template.trim()));
    }
    shown.push_str(&format!("The project's recent commits:\n{}\n\n", facts.commits.trim()));
    shown.push_str(&format!("The change's author: {}\n\n", facts.author.trim()));
    shown.push_str(&format!(
        "The person's request (what they asked of the pull request; not its language): {}\n\n",
        facts.request.trim()
    ));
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

/// The JSON in `text`, fenced or not; its branch made a safe git ref name.
fn parse(text: &str) -> Option<Written> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let mut written: Written = serde_json::from_str(text.get(start..=end)?).ok()?;
    written.branch = ref_name(&written.branch)?;
    written.title = written.title.lines().next().unwrap_or_default().trim().to_string();
    (!written.title.is_empty() && !written.commit.trim().is_empty() && !written.body.trim().is_empty())
        .then_some(written)
}

/// `name` as a branch git takes: ASCII letters, digits, `/`, `-`, `_` and `.`, no empty or dotted parts.
fn ref_name(name: &str) -> Option<String> {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '.') {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let parts: Vec<&str> = out.split('/').map(|p| p.trim_matches(['-', '.'])).filter(|p| !p.is_empty()).collect();
    (parts.len() >= 2 || parts.first().is_some_and(|p| p.len() > 2)).then(|| parts.join("/"))
}

/// The project's pull request template, where GitHub looks for one.
pub(super) fn template(root: &Path) -> Option<String> {
    [
        ".github/pull_request_template.md",
        ".github/PULL_REQUEST_TEMPLATE.md",
        "docs/pull_request_template.md",
        "pull_request_template.md",
    ]
    .iter()
    .find_map(|p| std::fs::read_to_string(root.join(p)).ok())
    .filter(|t| !t.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_model_wrote_is_read_and_its_branch_made_a_ref() {
        let text = "```json\n{\"branch\": \"Seva/Rollbar fixes!\", \"commit\": \"fix(rollbar): retry\", \"title\": \"fix(rollbar): retry\\nmore\", \"body\": \"## Summary\\nRetries.\"}\n```";
        let written = parse(text).unwrap();
        assert_eq!(written.branch, "seva/rollbar-fixes");
        assert_eq!(written.title, "fix(rollbar): retry");
        assert_eq!(
            parse("{\"branch\": \"\", \"commit\": \"x\", \"title\": \"x\", \"body\": \"x\"}"),
            None,
            "no branch"
        );
        assert_eq!(parse("{\"branch\": \"kleene/x-y\", \"commit\": \"x\", \"title\": \"\", \"body\": \"x\"}"), None);
        assert_eq!(parse("no json"), None);
    }

    #[test]
    fn the_template_is_found_where_github_looks() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(template(tmp.path()), None);
        std::fs::create_dir_all(tmp.path().join(".github")).unwrap();
        std::fs::write(tmp.path().join(".github/pull_request_template.md"), "## Summary\n").unwrap();
        assert_eq!(template(tmp.path()).as_deref(), Some("## Summary\n"));
    }
}
