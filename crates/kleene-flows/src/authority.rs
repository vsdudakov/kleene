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
/// Whether `gh api …` (its words after `gh`) changes something.
pub(crate) fn gh_api_writes(words: &[String]) -> bool {
    let mut words = words.iter().map(String::as_str).peekable();
    while let Some(word) = words.next() {
        let method = if let Some(m) =
            word.strip_prefix("--method=").or_else(|| word.strip_prefix("-X").filter(|m| !m.is_empty()))
        {
            Some(m.to_string())
        } else if word == "-X" || word == "--method" {
            words.next().map(str::to_string)
        } else {
            None
        };
        if method.is_some_and(|m| !m.eq_ignore_ascii_case("GET")) {
            return true;
        }
        if ["-f", "-F", "--field", "--raw-field", "--input"]
            .iter()
            .any(|f| word == *f || word.starts_with(&format!("{f}=")))
            || (word.starts_with("-f") || word.starts_with("-F")) && word.len() > 2 && !word.starts_with("--")
        {
            return true;
        }
        if word == "graphql" {
            // (A query reads; a mutation writes, and is told by its word.)
            return true;
        }
    }
    false
}

pub fn publication_command(command: &str) -> bool {
    !crate::effects::classes(command).is_empty()
}

/// The classification `effects.rs` replaced, kept for its tests' comparison only.
#[cfg(test)]
fn publication_command_by_words(command: &str) -> bool {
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
                        ["create", "merge", "edit", "comment", "close", "delete", "upload"].contains(&s.as_str())
                    }))
                // (`gh api` reads unless it is told to write: a method other than GET, or fields, which make
                // it a POST. Reading a pull request's comments was refused as a post.)
                || (program == "gh" && rest.first().is_some_and(|s| s == "api") && gh_api_writes(rest))
                || (program == "curl"
                    && rest.iter().any(|s| {
                        // A short flag is told by its start: curl takes the value joined to
                        // it, and `-XPOST`, `-dbody` and `-Ffile=@a` were let through as reads.
                        s.starts_with("-X")
                            || s.starts_with("--request")
                            || s.starts_with("--data")
                            || s.starts_with("--json")
                            || s.starts_with("-d")
                            || s.starts_with("--upload")
                            || s.starts_with("-T")
                            || s.starts_with("-F")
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
    fn the_effect_classification_sees_every_publication_the_word_one_saw_and_scripts_given_to_a_shell() {
        let commands = [
            "git push origin main",
            "git -C backend push --force-with-lease",
            "git commit -qm x && git push",
            "gh pr create --fill",
            "gh pr comment 7 --body-file r.md",
            "gh pr merge 7 --squash",
            "gh issue create -t x",
            "gh release upload v1 a.tgz",
            "gh api -X POST repos/acme/api/issues/7/comments -f body=hi",
            "gh api repos/acme/api/pulls -f title=x",
            "gh api graphql -f query=q",
            "curl -XPOST https://example.invalid",
            "curl --data body https://example.invalid",
            "curl -T a.tgz https://example.invalid",
            "wget --post-data=body https://example.invalid",
            "git send-email a.patch",
            "git push $(git rev-parse --abbrev-ref HEAD)",
            "gh pr view 7",
            "git status",
            "gh api repos/acme/api/pulls/7/comments",
            "curl https://example.invalid",
        ];
        for command in commands {
            if publication_command_by_words(command) {
                assert!(publication_command(command), "{command}");
            }
        }
        // (Read as words, these were no publication: `git push` was one argument to `sh`.)
        for script in ["sh -c 'git push origin main'", "bash -lc 'gh pr create --fill'"] {
            assert!(!publication_command_by_words(script) && publication_command(script), "{script}");
        }
    }

    #[test]
    fn gh_api_reads_and_posts_only_with_a_method_or_fields() {
        for read in [
            "gh api repos/acme/api/pulls/7/comments",
            "gh api --paginate repos/acme/api/pulls/7/comments --jq '.[].body'",
            "gh api -X GET repos/acme/api/issues",
        ] {
            assert!(!publication_command(read), "{read}");
        }
        for write in [
            "gh api -X POST repos/acme/api/issues/7/comments -f body=hi",
            "gh api --method=PATCH repos/acme/api/pulls/7",
            "gh api repos/acme/api/issues/7/comments -fbody=hi",
            "gh api repos/acme/api/issues/7/comments --input body.json",
            "gh api graphql -f query='mutation { x }'",
            "gh pr comment 7 --body hi",
        ] {
            assert!(publication_command(write), "{write}");
        }
    }

    #[test]
    fn curl_sends_with_a_flag_joined_to_its_value_and_reads_without_one() {
        for command in [
            "curl -XPOST https://example.invalid",
            "curl -dbody https://example.invalid",
            "curl -Ffile=@a https://example.invalid",
            "curl -Ta.txt https://example.invalid",
            "curl --json {} https://example.invalid",
        ] {
            assert!(crate::tools::read_only::parts(command).is_some(), "{command}");
            assert_eq!(LocalOnly.decide(Operation::Command(command)), Decision::NeedsPublication, "{command}");
        }
        for command in
            ["curl -fsSL https://example.invalid", "curl -s -D headers.txt -o page.html https://example.invalid"]
        {
            assert_eq!(LocalOnly.decide(Operation::Command(command)), Decision::Allowed, "{command}");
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
