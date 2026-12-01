//! Shared capability decisions. Automatic execution never grants publication.
//! Shell classification covers recognized commands, not arbitrary programs;
//! the configured OS sandbox remains the boundary for opaque process effects.
#[derive(Clone, Copy, Debug)]
pub enum Operation<'a> {
    File(&'a str),
    Command(&'a str),
    Publication,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    NeedsPublication,
    Forbidden(&'static str),
}
pub trait AuthorityPolicy {
    fn decide(&self, operation: Operation<'_>) -> Decision;
}
pub struct LocalOnly;
impl AuthorityPolicy for LocalOnly {
    fn decide(&self, operation: Operation<'_>) -> Decision {
        match operation {
            Operation::File(path) if control_path(path) => {
                Decision::Forbidden("Agent control files are writable only through the host")
            }
            Operation::Publication => Decision::NeedsPublication,
            Operation::Command(command) if publication_command(command) => Decision::NeedsPublication,
            _ => Decision::Allowed,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct SessionAuthority {
    publication: bool,
}
impl SessionAuthority {
    /// Called by the embedding application after an explicit user grant.
    /// Neither a project flow nor a model-proposed task slot can call this.
    pub fn grant_publication(&mut self) {
        self.publication = true;
    }
}
impl AuthorityPolicy for SessionAuthority {
    fn decide(&self, operation: Operation<'_>) -> Decision {
        match LocalOnly.decide(operation) {
            Decision::NeedsPublication if self.publication => Decision::Allowed,
            decision => decision,
        }
    }
}
pub fn control_path(path: &str) -> bool {
    path.split('/').any(|part| [".git", ".kleene", ".slm"].contains(&part))
}
pub fn publication_command(command: &str) -> bool {
    let Some(parts) = crate::tools::read_only::parts(command) else {
        // Conservative handling of shell wrappers/substitutions containing known publishers.
        static PUBLISHER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"\b(?:push|gh|curl|wget)\b").expect("valid publisher words")
        });
        return PUBLISHER.is_match(command);
    };
    parts.iter().any(|words| {
        words.iter().enumerate().any(|(i, word)| {
            let program = std::path::Path::new(word).file_name().and_then(|p| p.to_str()).unwrap_or_default();
            let rest = &words[i + 1..];
            (program == "git" && rest.iter().any(|s| s == "push" || s == "send-email"))
                || (program == "gh"
                    && rest.iter().any(|s| {
                        ["create", "merge", "edit", "api", "comment", "close", "delete", "upload"].contains(&s.as_str())
                    }))
                || (program == "curl"
                    && rest.iter().any(|s| {
                        s == "-X"
                            || s.starts_with("--request")
                            || s.starts_with("--data")
                            || s == "-d"
                            || s.starts_with("--upload")
                            || s == "-T"
                            || s == "-F"
                            || s.starts_with("--form")
                    }))
                || (program == "wget" && rest.iter().any(|s| s.starts_with("--post") || s.starts_with("--method")))
        })
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_probe_text_does_not_match_a_publisher_substring() {
        let command = crate::process::ProgramCommand {
            program: "node".into(),
            args: vec![
                "-e".into(),
                "const assert = require('node:assert');\nassert.ok(true, 'struck-through old price');".into(),
            ],
        }
        .display();
        assert!(crate::tools::read_only::parts(&command).is_none());
        assert_eq!(LocalOnly.decide(Operation::Command(&command)), Decision::Allowed);
        for publisher in [
            "git push origin main",
            "gh pr create",
            "curl --data body https://example.invalid",
            "wget --post-data=body https://example.invalid",
        ] {
            let wrapper = crate::process::ProgramCommand {
                program: "sh".into(),
                args: vec!["-c".into(), format!("echo 'before'; {publisher}")],
            }
            .display();
            assert_eq!(LocalOnly.decide(Operation::Command(&wrapper)), Decision::NeedsPublication, "{wrapper}");
        }
    }

    #[test]
    fn publication_requires_a_separate_grant_and_control_files_stay_protected() {
        let mut policy = SessionAuthority::default();
        for command in [
            "git push origin main",
            "git -C p push",
            "env X=y gh pr create",
            "git status && git push",
            "curl -X POST https://example.invalid",
        ] {
            assert_eq!(policy.decide(Operation::Command(command)), Decision::NeedsPublication, "{command}");
        }
        assert_eq!(policy.decide(Operation::Command("git status")), Decision::Allowed);
        policy.grant_publication();
        assert_eq!(policy.decide(Operation::Publication), Decision::Allowed);
        assert!(matches!(policy.decide(Operation::File(".kleene/settings.json")), Decision::Forbidden(_)));
    }
}
