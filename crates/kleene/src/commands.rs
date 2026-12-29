//! Custom commands: markdown files whose name is the command
//! (`.kleene/commands/commit.md` is `/commit`). The text is the task, with
//! `$ARGUMENTS` replaced by what follows the command; a first block
//! `---\ndescription: …\n---` describes it.

use kleene_core::own_files;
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
    own_files::load(dirs, |file| own_files::has_extension(file, "md"), parse, |command| &command.name)
}

/// A custom command read from its file: named by the file, described by its front matter, else by its first line.
fn parse(file: &Path) -> Option<CustomCommand> {
    let name = file.file_stem()?.to_string_lossy().into_owned();
    let text = own_files::read(file)?;
    let (head, body) = own_files::front_matter(&text);
    let body = body.trim().to_string();
    let description = own_files::field(head, "description")
        .unwrap_or_else(|| body.lines().next().unwrap_or_default().chars().take(60).collect());
    Some(CustomCommand { name, description, template: body, skill: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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

    #[test]
    fn a_quoted_description_loses_its_quotes_as_a_skill_s_does() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |name: &str, head: &str| {
            fs::write(tmp.path().join(name), format!("---\n{head}\n---\nDo the work.")).unwrap();
        };
        write("double.md", "description: \"ship: build, then tag\"");
        write("single.md", "description: 'the person''s own'");
        write("block.md", "description: |\n  Line one\n  and two.");
        write("plain.md", "description: commit the work # ours");
        let said: Vec<(String, String)> =
            load(&[tmp.path().to_path_buf()]).into_iter().map(|c| (c.name, c.description)).collect();
        let expected = [
            ("block", "Line one and two."),
            ("double", "ship: build, then tag"),
            ("plain", "commit the work"),
            ("single", "the person's own"),
        ];
        assert_eq!(said, expected.map(|(name, description)| (name.to_string(), description.to_string())));
        let skill = tmp.path().join("skills/double");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), "---\ndescription: \"ship: build, then tag\"\n---\nDo the work.").unwrap();
        assert_eq!(kleene_core::skills::load(&[tmp.path().join("skills")])[0].description, said[1].1);
    }
}
