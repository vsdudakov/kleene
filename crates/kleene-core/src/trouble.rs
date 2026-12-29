//! Whether a turn's model fails at the work, read from its calls alone: no model is asked.
//!
//! Two signs, and they count only as they stand when the turn ends:
//! - one check (a build, a test) failed again and again, with an edit made before each run;
//! - the model made one call again and again, after it was told that the call is not run any more.
//!
//! A failure that is expected is no sign: a test red before the fix (no edit came before it), a search that finds
//! nothing, a check that passes in the end.

use crate::gate::reading;
use crate::tools::{Outcome, View, text};
use serde_json::Value;

/// A check that failed this many times, an edit before each: a test written first and red once is two tries short.
const FAILED: u32 = 3;
/// A call refused this many times running for being the same one.
const REPEATED: u32 = 2;
/// Commands that compare or ask: to end with an error is their answer. (Those that only read are known to the gate.)
const ASKING: [&str; 5] = ["test", "[", "diff", "cmp", "!"];

#[derive(Default)]
pub struct Trouble {
    /// The edits of the turn so far.
    edits: u32,
    /// The checks that fail, as they were last run.
    failing: Vec<Check>,
    passed: bool,
    /// The call made again and again, and how often it was refused for it.
    repeated: Option<(String, u32)>,
}

struct Check {
    command: String,
    /// How often it failed with an edit made since the run before.
    failed: u32,
    /// The edits made before its last run.
    edits: u32,
}

impl Trouble {
    /// A call was not run, being the same as those before it.
    pub fn refused_again(&mut self, title: &str) {
        let times = self.repeated.take().filter(|(before, _)| before == title).map_or(0, |(_, times)| times);
        self.repeated = Some((title.to_string(), times + 1));
    }

    /// A call that ran, and what came of it.
    pub fn saw(&mut self, tool: &str, args: &Value, outcome: &Outcome) {
        if outcome.refused {
            return;
        }
        if outcome.ok {
            self.repeated = None;
        }
        if matches!(outcome.view, View::Diff(_)) && outcome.ok {
            self.edits += 1;
        }
        if tool == "shell" {
            self.ran(text(args, "command"), outcome.ok);
        }
    }

    /// A shell command that ran: a check that fails is counted, and one that passes clears those it answers for.
    fn ran(&mut self, command: &str, ok: bool) {
        let command = check(command);
        let words = kind(command);
        if words.first().is_none_or(|program| ASKING.contains(program)) || reading::is_read_only(command) {
            return;
        }
        if ok {
            // (The narrow check it failed may never run again: a wider one that passes answers for it, and one of
            // another part does not.)
            let wider = |c: &Check| parts(command).iter().all(|part| parts(&c.command).contains(part));
            self.failing.retain(|c| kind(&c.command) != words || !wider(c));
            self.passed = true;
            return;
        }
        let edits = self.edits;
        match self.failing.iter_mut().find(|c| c.command == command) {
            Some(known) => {
                known.failed += u32::from(edits > known.edits);
                known.edits = edits;
            }
            None => self.failing.push(Check { command: command.to_string(), failed: u32::from(edits > 0), edits }),
        }
    }

    /// Why the model fails at the work, in words that go after "it"; none when it does not.
    pub fn why(&self) -> Option<String> {
        if let Some(check) = self.failing.iter().filter(|c| c.failed >= FAILED).max_by_key(|c| c.failed) {
            return Some(format!("`{}` failed {} times, each after an edit", check.command, check.failed));
        }
        let (title, _) = self.repeated.as_ref().filter(|(_, times)| *times >= REPEATED)?;
        Some(format!("it made the same call again and again, {title}"))
    }

    /// Whether the turn did work and nothing it ran is left failing. (A turn of words alone proves neither.)
    pub fn none(&self) -> bool {
        (self.edits > 0 || self.passed) && self.failing.is_empty() && self.repeated.is_none()
    }
}

/// The check of a command line: without what is done to its output, which changes from run to run (`2>&1 | tail -20`).
fn check(command: &str) -> &str {
    let end = command.find(['|', '>', '\n']).unwrap_or(command.len());
    let kept = &command[..end];
    // (The `2` of `2>&1`, the `&` of `&>`.)
    let kept = if command[end..].starts_with('>') { kept.trim_end_matches(['1', '2', '&']) } else { kept };
    kept.trim()
}

/// What a check runs, whatever part of the work it runs on: `cargo test` of `cd app && cargo test -p core parses`.
fn kind(command: &str) -> Vec<&str> {
    let plain = |w: &&str| !w.starts_with('-') && !w.contains(['/', '.', ':']);
    words(command).enumerate().take_while(|(i, w)| *i == 0 || plain(w)).map(|(_, w)| w).take(2).collect()
}

/// The parts of the work a check names: `core` and `parses` of `cargo test -p core parses`.
fn parts(command: &str) -> Vec<&str> {
    // (A number is the value of an option, as in `--test-threads 1`.)
    let names = |w: &&str| !w.starts_with('-') && w.contains(char::is_alphabetic);
    words(command).skip(kind(command).len()).filter(names).collect()
}

/// The words of the last command of a line, without the variables set for it.
fn words(command: &str) -> impl Iterator<Item = &str> {
    let last = command.rsplit("&&").next().unwrap_or_default();
    last.split_whitespace().skip_while(|w| w.contains('=') && !w.starts_with('-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Diff;
    use serde_json::json;

    enum Did {
        Edit,
        Ran(&'static str, bool),
    }
    use Did::{Edit, Ran};

    fn after(calls: &[Did]) -> Trouble {
        let mut trouble = Trouble::default();
        for call in calls {
            match call {
                Edit => {
                    let diff = Diff { path: "a".into(), first_line: 1, removed: Vec::new(), added: Vec::new() };
                    trouble.saw("edit", &json!({}), &Outcome::done("", View::Diff(diff)));
                }
                Ran(command, ok) => {
                    let outcome = Outcome { ok: *ok, ..Outcome::failed("") };
                    trouble.saw("shell", &json!({"command": command}), &outcome);
                }
            }
        }
        trouble
    }

    #[test]
    fn a_check_that_fails_after_every_edit_is_a_failure_whatever_is_done_to_its_output() {
        let trouble = after(&[
            Edit,
            Ran("cargo test -p core", false),
            Edit,
            Ran("cargo test -p core 2>&1 | tail -20", false),
            Edit,
            Ran("cargo test -p core 2>&1 | grep FAILED", false),
        ]);
        assert_eq!(trouble.why().unwrap(), "`cargo test -p core` failed 3 times, each after an edit");
        assert!(!trouble.none());
    }

    #[test]
    fn a_failure_that_is_expected_or_mended_is_none() {
        let red = || Ran("cargo test", false);
        for (what, calls) in [
            ("run again with nothing changed", vec![red(), red(), red(), red(), Edit, red()]),
            ("red before the fix, and once on the way", vec![red(), Edit, red(), Edit, red()]),
            (
                "a search that finds nothing",
                vec![
                    Edit,
                    Ran("grep -rn old src", false),
                    Edit,
                    Ran("grep -rn old src", false),
                    Edit,
                    Ran("grep -rn old src", false),
                ],
            ),
            (
                "a comparison",
                vec![Edit, Ran("diff a b", false), Edit, Ran("diff a b", false), Edit, Ran("diff a b", false)],
            ),
            ("passed in the end", vec![Edit, red(), Edit, red(), Edit, red(), Edit, Ran("cargo test", true)]),
            (
                "the whole check passed",
                vec![
                    Edit,
                    Ran("cargo test one", false),
                    Edit,
                    Ran("cargo test one", false),
                    Edit,
                    Ran("cargo test one", false),
                    Ran("cd . && cargo test --workspace", true),
                ],
            ),
        ] {
            assert_eq!(after(&calls).why(), None, "{what}");
        }
    }

    #[test]
    fn a_check_of_another_part_that_passes_does_not_answer_for_the_one_that_fails() {
        let failed = || [Edit, Ran("cargo test -p core parses", false)];
        let with =
            |last| after(&failed().into_iter().chain(failed()).chain(failed()).chain([last]).collect::<Vec<_>>());
        assert!(with(Ran("cargo test -p cli", true)).why().is_some());
        for wider in ["cargo test -q -p core", "cargo test -- --test-threads 1"] {
            assert_eq!(with(Ran(wider, true)).why(), None, "{wider}");
        }
    }

    #[test]
    fn work_is_done_when_something_was_changed_or_passed_and_nothing_is_left_failing() {
        assert!(!after(&[]).none(), "words alone prove nothing");
        assert!(!after(&[Edit, Ran("cargo test", false)]).none());
        assert!(after(&[Edit]).none());
        assert!(after(&[Ran("cargo test", false), Edit, Ran("cargo test", true)]).none());
        assert!(!after(&[Edit, Ran("cargo test", false), Ran("cargo fmt", true)]).none(), "another check");
    }

    #[test]
    fn a_call_made_on_and_on_is_a_failure_until_another_one_works() {
        let mut trouble = Trouble::default();
        trouble.refused_again("Read(a)");
        assert_eq!(trouble.why(), None, "told once, it may do something else");
        trouble.refused_again("Read(a)");
        assert!(trouble.why().unwrap().ends_with("again and again, Read(a)"));
        trouble.saw("read", &json!({}), &Outcome::done("", View::Summary(String::new())));
        assert_eq!(trouble.why(), None);
    }
}
