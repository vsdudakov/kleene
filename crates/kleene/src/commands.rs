//! Custom commands: markdown files whose name is the command
//! (`.kleene/commands/commit.md` is `/commit`). The text is the task, with
//! `$ARGUMENTS` replaced by what follows the command; a first block
//! `---\ndescription: …\n---` describes it.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomCommand {
    pub name: String,
    pub description: String,
    pub template: String,
    /// The skill it is, typed by the person: its arguments and folder are put in as the skill tool puts them.
    pub skill: Option<kleene_core::skills::Skill>,
}

impl CustomCommand {
    /// The task for these arguments.
    pub fn task(&self, arguments: &str) -> String {
        if let Some(skill) = &self.skill {
            format!(
                "(The skill `{}`; its folder: {}.)\n\n{}",
                skill.name,
                skill.dir.display(),
                skill.instructions(arguments)
            )
        } else if self.template.contains("$ARGUMENTS") {
            self.template.replace("$ARGUMENTS", arguments.trim())
        } else if arguments.trim().is_empty() {
            self.template.clone()
        } else {
            format!("{}\n\n{}", self.template, arguments.trim())
        }
    }
}

/// The commands in `dirs`, the first directory's winning over later ones of the same name.
pub fn load(dirs: &[PathBuf]) -> Vec<CustomCommand> {
    let mut out: Vec<CustomCommand> = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut files: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "md")).collect();
        files.sort();
        for file in files {
            if let Some(c) = parse(&file)
                && !out.iter().any(|o| o.name == c.name)
            {
                out.push(c);
            }
        }
    }
    out
}

fn parse(file: &Path) -> Option<CustomCommand> {
    let name = file.file_stem()?.to_string_lossy().into_owned();
    // (A file checked out on Windows ends its lines with `\r\n`.)
    let text = fs::read_to_string(file).ok()?.replace("\r\n", "\n");
    let (head, body) = match text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---")) {
        Some((head, body)) => (head, body.trim_start_matches('\n')),
        None => ("", text.as_str()),
    };
    let field = |key: &str| {
        head.lines().find_map(|l| l.strip_prefix(key).map(|v| v.trim_start_matches(':').trim().to_string()))
    };
    let body = body.trim().to_string();
    let description =
        field("description").unwrap_or_else(|| body.lines().next().unwrap_or_default().chars().take(60).collect());
    Some(CustomCommand { name, description, template: body, skill: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_come_from_markdown_files() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let user = tmp.path().join("user");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&user).unwrap();
        fs::write(
            project.join("commit.md"),
            "---\ndescription: commit the work\n---\nWrite a commit message for: $ARGUMENTS",
        )
        .unwrap();
        fs::write(user.join("commit.md"), "the user's").unwrap();
        fs::write(user.join("sec.md"), "---\nflow: review\n---\nReview for security issues.").unwrap();
        let commands = load(&[project, user]);
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].description, "commit the work");
        assert_eq!(commands[0].task("the parser fix"), "Write a commit message for: the parser fix");
        assert_eq!(commands[1].task("src/a.rs"), "Review for security issues.\n\nsrc/a.rs");
    }
}
