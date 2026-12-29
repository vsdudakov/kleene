//! Skills, as Claude Code has them: a folder `<name>/SKILL.md` of instructions for one kind of work, with the
//! files they use beside them. The prompt names each skill with what it is for; its instructions are read when the
//! model calls `skill` with its name, or when the person types `/<name>`.
//!
//! ```markdown
//! ---
//! name: release-notes
//! description: Write the release notes from the commits since the last tag
//! ---
//! Read `git log $(git describe --tags --abbrev=0)..HEAD` and …
//! ```
//!
//! The frontmatter read: `name` (the folder's name when left out), `description` (the first line when left out),
//! `when_to_use` (added to the description), `disable-model-invocation` (only the person calls it) and
//! `user-invocable` (`false`: only the model does). Other keys are left as they are.

use crate::frontend::Frontend;
use crate::own_files;
use crate::tools::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// A description and its `when_to_use` are cut at this many characters in the prompt, as Claude Code cuts them.
const LISTED: usize = 1536;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    /// What it is for, with when to use it.
    pub description: String,
    /// Its folder, where the files it names are.
    pub dir: PathBuf,
    /// Its instructions: SKILL.md without its frontmatter.
    pub body: String,
    /// The model may call it (not `disable-model-invocation`).
    pub by_model: bool,
    /// The person may type it as `/<name>` (not `user-invocable: false`).
    pub by_person: bool,
}

impl Skill {
    /// Its instructions for these arguments: `$ARGUMENTS` (and `$0`, `$1` …, the words) replaced, and its folder
    /// named (`${CLAUDE_SKILL_DIR}`, `${KLEENE_SKILL_DIR}`); arguments with no place for them are added after.
    pub fn instructions(&self, arguments: &str) -> String {
        let arguments = arguments.trim();
        let dir = self.dir.display().to_string();
        let words: Vec<&str> = arguments.split_whitespace().collect();
        // (One pass over the body: what is put in is never read again for placeholders, so arguments that hold
        // `$1` stay as they were given.)
        let (mut out, mut rest, mut placed) = (String::new(), self.body.as_str(), false);
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            // (`$ARGUMENTS[1]` and `$1` are the second word; `$10` the eleventh, not `$1` and a 0.)
            let index = |from: &str| -> Option<(usize, usize)> {
                let digits: String = from.chars().take_while(char::is_ascii_digit).collect();
                digits.parse().ok().map(|n| (n, digits.len()))
            };
            let word = |n: usize| words.get(n).copied().unwrap_or("");
            let (taken, put) = if let Some(name) =
                ["${CLAUDE_SKILL_DIR}", "${KLEENE_SKILL_DIR}"].iter().find(|n| rest.starts_with(**n))
            {
                (name.len(), dir.as_str())
            } else if let Some((n, len)) = rest
                .strip_prefix("$ARGUMENTS[")
                .and_then(index)
                .filter(|&(_, len)| rest["$ARGUMENTS[".len() + len..].starts_with(']'))
            {
                placed = true;
                ("$ARGUMENTS[".len() + len + 1, word(n))
            } else if rest.starts_with("$ARGUMENTS") {
                placed = true;
                ("$ARGUMENTS".len(), arguments)
            } else if let Some((n, len)) = index(&rest[1..]) {
                placed = true;
                (1 + len, word(n))
            } else {
                (1, "$")
            };
            out.push_str(put);
            rest = &rest[taken..];
        }
        out.push_str(rest);
        if !placed && !arguments.is_empty() {
            out.push_str(&format!("\n\nARGUMENTS: {arguments}"));
        }
        out
    }

    /// The files of its folder besides SKILL.md, as paths inside it.
    fn files(&self) -> Vec<String> {
        /// At most this many are named: a folder that holds more is not one to list.
        const MOST: usize = 200;
        // (A link is named, never followed: a link to a folder above would walk it again and again.)
        /// Names the files under `dir`, relative to `root`, into `out`: at most `MOST`.
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                if out.len() >= MOST {
                    return;
                }
                let path = entry.path();
                let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
                if is_dir {
                    walk(root, &path, out);
                } else if let Ok(rel) = path.strip_prefix(root) {
                    out.push(rel.to_string_lossy().into_owned());
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.dir, &self.dir, &mut out);
        out.retain(|f| f != "SKILL.md");
        out.sort();
        out
    }
}

/// The skills in `dirs` (each a folder of skill folders), the first directory's winning over later ones of the
/// same name.
pub fn load(dirs: &[PathBuf]) -> Vec<Skill> {
    crate::own_files::load(dirs, Path::is_dir, parse, |skill| &skill.name)
}

/// Reads a skill from its folder's `SKILL.md`; none when the file is missing or nothing names it.
fn parse(folder: &Path) -> Option<Skill> {
    let text = own_files::read(&folder.join("SKILL.md"))?;
    let (head, body) = own_files::front_matter(&text);
    let field = |key: &str| own_files::field(head, key);
    let yes = |key: &str, default: bool| {
        field(key).map_or(default, |v| matches!(v.to_lowercase().as_str(), "true" | "yes" | "on" | "1"))
    };
    let body = body.trim().to_string();
    let name = field("name")
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| folder.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()));
    let mut description = field("description")
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| body.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim().to_string());
    if let Some(when) = field("when_to_use").filter(|w| !w.is_empty()) {
        description = format!("{description} {when}");
    }
    let description: String = description.chars().take(LISTED).collect();
    (!name.is_empty()).then(|| Skill {
        name,
        description,
        dir: folder.to_path_buf(),
        body,
        by_model: !yes("disable-model-invocation", false),
        by_person: yes("user-invocable", true),
    })
}

/// The prompt's section naming the skills the model may call; empty when there is none.
pub fn prompt_section(skills: &[Skill]) -> String {
    let listed: Vec<String> =
        skills.iter().filter(|s| s.by_model).map(|s| format!("- `{}`: {}", s.name, s.description)).collect();
    if listed.is_empty() {
        return String::new();
    }
    format!(
        "Skills: instructions for a kind of work, kept by the person or the project. When the work is one a skill \
         is for, call `skill` with its name before you start, and follow what it says.\n{}",
        listed.join("\n")
    )
}

/// `skill`: a skill's instructions, read when the work is one it is for.
pub struct SkillTool(pub Vec<Skill>);

impl Tool for SkillTool {
    fn spec(&self) -> Spec {
        let names: Vec<&str> = self.0.iter().filter(|s| s.by_model).map(|s| s.name.as_str()).collect();
        Spec {
            name: "skill".into(),
            label: "Skill".into(),
            description: "Read a skill's instructions (the skills are named in your instructions), with the \
                arguments the work gives it; then follow them."
                .into(),
            parameters: object(
                json!({"name": {"type": "string", "enum": names}, "arguments": {"type": "string"}}),
                &["name"],
            ),
            effect: Effect::Observe,
            subject: Some("name".into()),
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let name = text(args, "name").trim();
        let Some(skill) = self.0.iter().find(|s| s.name == name && s.by_model) else {
            let names: Vec<&str> = self.0.iter().filter(|s| s.by_model).map(|s| s.name.as_str()).collect();
            return Outcome::failed(format!("No skill `{name}`: there are {}.", names.join(", ")));
        };
        let files = skill.files();
        let mut told = format!(
            "The skill `{}` (its folder: {}):\n\n{}",
            skill.name,
            skill.dir.display(),
            skill.instructions(text(args, "arguments"))
        );
        if !files.is_empty() {
            told.push_str(&format!("\n\nIts files, in its folder: {}", files.join(", ")));
        }
        Outcome::done(told, View::Summary(format!("Read the skill {}", skill.name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        fs::create_dir_all(dir.join(name)).unwrap();
        fs::write(dir.join(name).join("SKILL.md"), text).unwrap();
    }

    #[test]
    fn skills_come_from_folders_and_the_first_place_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let (project, user) = (tmp.path().join("project"), tmp.path().join("user"));
        write(
            &project,
            "notes",
            "---\nname: release-notes\ndescription: Write the release notes\nwhen_to_use: before a tag\n---\nRead the log since $0.",
        );
        fs::write(project.join("notes/template.md"), "x").unwrap();
        write(&user, "release-notes", "---\ndescription: the user's\n---\nother");
        write(&user, "quiet", "---\ndisable-model-invocation: true\n---\nOnly when typed.");
        write(&user, "hidden", "---\nuser-invocable: false\n---\nOnly the model.");
        let skills = load(&[project.clone(), user]);
        let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["release-notes", "hidden", "quiet"]);
        let notes = &skills[0];
        assert_eq!(notes.description, "Write the release notes before a tag");
        assert_eq!(notes.instructions("v1.2 extra"), "Read the log since v1.2.");
        assert_eq!(notes.files(), ["template.md"]);
        assert!(!skills[2].by_model && skills[2].by_person && skills[1].by_model && !skills[1].by_person);
        let section = prompt_section(&skills);
        assert!(section.contains("`release-notes`: Write the release notes") && section.contains("`hidden`"));
        assert!(!section.contains("`quiet`"), "a skill only the person calls is not offered to the model");
    }

    #[test]
    fn arguments_are_put_in_and_windows_line_ends_are_read() {
        let skill = |body: &str| Skill {
            name: "s".into(),
            description: String::new(),
            dir: PathBuf::from("/s"),
            body: body.into(),
            by_model: true,
            by_person: true,
        };
        assert_eq!(
            skill("Review $ARGUMENTS in ${CLAUDE_SKILL_DIR}, cost $5").instructions("echo $1"),
            "Review echo $1 in /s, cost "
        );
        assert_eq!(skill("$1 then $0").instructions("a b"), "b then a");
        assert_eq!(skill("to $ARGUMENTS[1], $10.").instructions("staging production"), "to production, .");
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "win", "---\r\nname: windows\r\ndisable-model-invocation: true\r\n---\r\nBody.\r\n");
        let read = &load(&[tmp.path().to_path_buf()])[0];
        assert_eq!((read.name.as_str(), read.by_model, read.body.as_str()), ("windows", false, "Body."));
    }

    #[test]
    fn the_tool_gives_a_skill_s_instructions_with_its_folder_and_arguments() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "deploy", "Deploy $ARGUMENTS with ${CLAUDE_SKILL_DIR}/run.sh");
        let mut tool = SkillTool(load(&[tmp.path().to_path_buf()]));
        let place = Place {
            root: tmp.path().into(),
            interrupt: crate::interrupt::Interrupt::default(),
            budget: crate::budget::Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let done = tool.call(&json!({"name": "deploy", "arguments": "staging"}), &place, &crate::frontend::Nobody);
        let dir = tmp.path().join("deploy").display().to_string();
        assert!(done.ok && done.for_model.contains(&format!("Deploy staging with {dir}/run.sh")), "{}", done.for_model);
        let missing = tool.call(&json!({"name": "nope"}), &place, &crate::frontend::Nobody);
        assert!(!missing.ok && missing.for_model.contains("deploy"));
        // (No placeholder: the arguments are added after.)
        let plain = Skill {
            name: "p".into(),
            description: String::new(),
            dir: PathBuf::new(),
            body: "Do it.".into(),
            by_model: true,
            by_person: true,
        };
        assert_eq!(plain.instructions("now"), "Do it.\n\nARGUMENTS: now");
    }
}
