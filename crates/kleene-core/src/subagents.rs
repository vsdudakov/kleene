//! Agents of the person's or the project's own, as Claude Code's subagents: a markdown file whose frontmatter says
//! what the agent is for and what it may use, and whose text is its instructions. As in Claude Code, the main agent
//! gives work to one with `start_agent` when the work is one it is for, writing in its task what it needs from the
//! conversation, and answers from its report; a message that names one (`@reviewer look at the diff`) is to be
//! given to it. A flow's steps ([`crate::flows`]) use them too.
//!
//! ```markdown
//! ---
//! name: reviewer
//! description: Reviews a change for bugs; use after a change is made
//! tools: Read, Grep, Glob, Bash
//! skills: review-checklist
//! ---
//! You review code. Read the diff, then …
//! ```
//!
//! The frontmatter read: `name` (the file's name when left out), `description`, `tools` (only these; all when left
//! out), `disallowedTools` (all but these), `model` (`inherit`, and Claude's own names `sonnet`, `opus`, `haiku`,
//! `fable`, keep the session's), `effort` and `skills` (skills whose instructions it starts with). Tools are named
//! as kleene names them (`read`, `shell`, `art__guide`) or as Claude Code does (`Read`, `Bash`, `mcp__art__guide`).

use crate::model::Effort;
use crate::skills::{Skill, frontmatter_field};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Subagent {
    pub name: String,
    /// What it is for: when the main agent starts it.
    pub description: String,
    /// Its instructions.
    pub prompt: String,
    /// The tools it may use, as kleene names them (a server's name: all its tools); `None`: all.
    pub tools: Option<Vec<String>>,
    /// The tools it may not use.
    pub disallowed: Vec<String>,
    /// The model it works with, in place of the session's.
    pub model: Option<String>,
    pub effort: Option<Effort>,
    /// The models that take over when its model is not there; none: the session's.
    pub fallback: Vec<String>,
    /// The skills whose instructions it starts with.
    pub skills: Vec<String>,
}

impl Subagent {
    /// Whether it may use the tool `name`.
    pub fn may_use(&self, name: &str) -> bool {
        let server = name.split_once("__").map(|(server, _)| server);
        let names = |list: &[String]| list.iter().any(|t| t == name || Some(t.as_str()) == server);
        self.tools.as_ref().is_none_or(|tools| names(tools)) && !names(&self.disallowed)
    }

    /// What it is told after the agent's own prompt: who it is, its instructions, and the skills it starts with.
    pub fn role(&self, skills: &[Skill]) -> String {
        let mut role = format!("You are the agent `{}`: {}\n\n{}", self.name, self.description, self.prompt);
        for name in &self.skills {
            if let Some(skill) = skills.iter().find(|s| &s.name == name) {
                role.push_str(&format!(
                    "\n\nThe skill `{}` (its folder: {}):\n\n{}",
                    skill.name,
                    skill.dir.display(),
                    skill.instructions("")
                ));
            }
        }
        role
    }
}

/// The agents a message names as `@<name>` (at its start or after a space, a mark after it allowed).
pub fn named<'a>(kinds: &'a [Subagent], text: &str) -> Vec<&'a Subagent> {
    let mut out: Vec<&Subagent> = Vec::new();
    for word in text.split_whitespace() {
        let bare = word.strip_prefix('@').map(|w| w.trim_end_matches([',', ':', '.', ';', '!', '?', ')']));
        if let Some(kind) = bare.and_then(|name| kinds.iter().find(|k| k.name == name))
            && !out.iter().any(|o| o.name == kind.name)
        {
            out.push(kind);
        }
    }
    out
}

/// The person's message as the main agent reads it: for each agent of theirs it names, that the work is to be
/// given to that agent, as Claude Code does with an `@` mention.
pub fn noted(kinds: &[Subagent], text: &str) -> String {
    let mut out = text.to_string();
    for kind in named(kinds, text) {
        out.push_str(&format!(
            "\n\n(I named my agent `{0}` with @: give it this work with `start_agent` and `agent: \"{0}\"`, writing in \
             its task everything it needs to know from this conversation; then wait for its report \
             (`agent_result` with `wait: true`) and answer me from it.)",
            kind.name
        ));
    }
    out
}

/// The agents in `dirs` (folders of `<name>.md`), the first directory's winning over later ones of the same name.
pub fn load(dirs: &[PathBuf]) -> Vec<Subagent> {
    let mut out: Vec<Subagent> = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut files: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "md")).collect();
        files.sort();
        for file in files {
            if let Some(agent) = parse(&file)
                && !out.iter().any(|o| o.name == agent.name)
            {
                out.push(agent);
            }
        }
    }
    out
}

fn parse(file: &Path) -> Option<Subagent> {
    let text = fs::read_to_string(file).ok()?.replace("\r\n", "\n");
    let (head, body) = match text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---")) {
        Some((head, body)) => (head, body.trim_start_matches(|c| c != '\n').trim_start_matches('\n')),
        None => ("", text.as_str()),
    };
    let field = |key: &str| frontmatter_field(head, key).filter(|v| !v.is_empty());
    let list = |key: &str| list_field(head, key);
    let prompt = body.trim().to_string();
    let name = field("name").or_else(|| Some(file.file_stem()?.to_string_lossy().into_owned()))?;
    let description = field("description")
        .unwrap_or_else(|| prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim().to_string());
    let tools = list("tools").map(|tools| tools.iter().flat_map(|t| kleene_names(t)).collect());
    let disallowed = list("disallowedTools").unwrap_or_default().iter().flat_map(|t| kleene_names(t)).collect();
    let model = field("model").filter(|m| !["inherit", "sonnet", "opus", "haiku", "fable"].contains(&m.as_str()));
    let effort = field("effort").and_then(|e| e.parse().ok());
    let skills = list("skills").unwrap_or_default();
    let fallback = list("fallback").unwrap_or_default();
    Some(Subagent { name, description, prompt, tools, disallowed, model, effort, fallback, skills })
}

/// A list in frontmatter: `a, b`, `[a, b]` or lines `- a` under the key.
fn list_field(head: &str, key: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = head.lines().collect();
    let at = lines
        .iter()
        .position(|l| !l.starts_with([' ', '\t']) && l.split_once(':').is_some_and(|(k, _)| k.trim() == key))?;
    // (A ` #` comment is dropped, as YAML drops it: `Write # read-only` names Write.)
    let uncommented = |line: &str| line.split_once(" #").map_or(line, |(kept, _)| kept).trim().to_string();
    let value = uncommented(lines[at].split_once(':')?.1);
    let items: Vec<String> = if value.is_empty() {
        lines[at + 1..]
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .take_while(|l| l.starts_with('-'))
            .map(|l| uncommented(l.trim_start_matches('-')))
            .collect()
    } else {
        // (A comma inside parentheses, as in `Bash(git add, git commit)`, is not between two items.)
        let value = value.trim_start_matches('[').trim_end_matches(']');
        let (mut items, mut item, mut depth) = (Vec::new(), String::new(), 0);
        for c in value.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ',' if depth == 0 => items.push(std::mem::take(&mut item)),
                _ => {}
            }
            if c != ',' || depth > 0 {
                item.push(c);
            }
        }
        items.push(item);
        items
    };
    let items = items
        .into_iter()
        .map(|i| i.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
        .filter(|i| !i.is_empty())
        .collect();
    Some(items)
}

/// The kleene tools a tool's name stands for: kleene's own names as they are, and Claude Code's put as kleene names
/// them (`Bash(git:*)` is the shell; `mcp__art__guide` is `art__guide`, `mcp__art` the server).
fn kleene_names(name: &str) -> Vec<String> {
    let name = name.split_once('(').map_or(name, |(tool, _)| tool).trim();
    let claude = match name {
        "Read" | "NotebookRead" => &["read"][..],
        "Edit" | "MultiEdit" | "NotebookEdit" => &["edit"],
        "Write" => &["write"],
        "Glob" | "LS" => &["glob"],
        "Grep" => &["grep"],
        "Bash" => &["shell"],
        "WebFetch" => &["fetch"],
        "WebSearch" => &["web_search"],
        "TodoWrite" => &["todo"],
        "Skill" => &["skill"],
        _ => &[],
    };
    if !claude.is_empty() {
        return claude.iter().map(ToString::to_string).collect();
    }
    vec![name.strip_prefix("mcp__").unwrap_or(name).to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_comes_from_a_markdown_file_as_claude_code_writes_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (project, user) = (tmp.path().join("project"), tmp.path().join("user"));
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&user).unwrap();
        fs::write(
            project.join("reviewer.md"),
            "---\r\nname: reviewer\r\ndescription: Reviews a change\r\ntools: Read, Grep, Bash(git diff:*, git log:*), mcp__art\r\nmodel: sonnet\r\neffort: high\r\nskills:\r\n  - checklist\r\n---\r\nYou review code.\r\n",
        )
        .unwrap();
        fs::write(user.join("reviewer.md"), "---\ndescription: the user's\n---\nother").unwrap();
        let writer = "---\ndisallowedTools: [Write, edit] # read-only\nmodel: qwen3\n---\nYou write docs.";
        fs::write(user.join("writer.md"), writer).unwrap();
        fs::write(user.join("z.md"), "---\ntools:\n  # only these\n  - Read # to look\n  - Bash # git\n---\nx")
            .unwrap();
        let agents = load(&[project, user]);
        assert_eq!(agents.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["reviewer", "writer", "z"]);
        assert_eq!(agents[2].tools.as_deref(), Some(&["read", "shell"].map(String::from)[..]));
        let reviewer = &agents[0];
        assert_eq!(reviewer.tools.as_deref(), Some(&["read", "grep", "shell", "art"].map(String::from)[..]));
        assert!(reviewer.may_use("art__guide") && reviewer.may_use("shell") && !reviewer.may_use("write"));
        assert_eq!((reviewer.model.as_deref(), reviewer.effort), (None, Some(Effort::High)));
        assert_eq!(reviewer.skills, ["checklist"]);
        let writer = &agents[1];
        assert!(writer.may_use("read") && !writer.may_use("write") && !writer.may_use("edit"));
        assert_eq!((writer.model.as_deref(), writer.description.as_str()), (Some("qwen3"), "You write docs."));
        let skill = Skill {
            name: "checklist".into(),
            description: String::new(),
            dir: PathBuf::from("/s"),
            body: "Check the tests.".into(),
            by_model: true,
            by_person: true,
        };
        let names = |text: &str| named(&agents, text).iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("please @reviewer: look, then @writer, @reviewer"), ["reviewer", "writer"]);
        assert!(names("mail me@reviewer or @nobody").is_empty());
        let note = noted(&agents, "@reviewer the diff");
        assert!(note.starts_with("@reviewer the diff\n\n(I named my agent `reviewer` with @"), "{note}");
        assert_eq!(noted(&agents, "no names"), "no names");
        let role = reviewer.role(&[skill]);
        assert!(role.starts_with("You are the agent `reviewer`: Reviews a change\n\nYou review code."), "{role}");
        assert!(role.ends_with("Check the tests."));
    }
}
