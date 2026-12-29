//! `shell`: one command in the project's folder, with a timeout and the interrupt.

use super::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use crate::background::{Background, GO_ON, Waiting};
use crate::events::Event;
use crate::frontend::Frontend;
use crate::process;
use crate::sandbox::Sandbox;
use crate::touched::Touched;
use serde_json::{Value, json};
use std::time::Duration;

/// How long a command runs when the call names no time.
const USUAL: Duration = Duration::from_secs(120);
/// The longest a call may ask for.
const LONGEST: Duration = Duration::from_secs(600);

/// The shell, in the OS sandbox when the person asked for one.
#[derive(Default)]
pub struct Shell {
    pub sandbox: Option<Sandbox>,
    /// The turn's files, as its agent's [`super::Toolbox`] keeps them.
    pub touched: Touched,
}

impl Shell {
    /// `command` as it is run, in the sandbox when there is one.
    fn command(&self, command: &str, root: &std::path::Path) -> std::process::Command {
        // (A pipe fails when a command in it fails, not only its last: `blender … | tail` that ended in a
        // traceback said exit 0, and the model took the work for done. A shell without `pipefail` runs it as it is.)
        let piped = format!("(set -o pipefail) 2>/dev/null && set -o pipefail\n{command}");
        let mut cmd = match &self.sandbox {
            Some(sandbox) => sandbox.shell(&piped, root),
            None => process::shell(&piped, root),
        };
        // (The keys of kleene's model are not the project's: a command the model writes could print them to it.)
        for key in ["KLEENE_API_KEY", "OPENAI_API_KEY"] {
            cmd.env_remove(key);
        }
        cmd
    }
}

impl Tool for Shell {
    fn spec(&self) -> Spec {
        Spec {
            name: "shell".into(),
            label: "Shell".into(),
            description:
                "Run a shell command in the project's folder: git, a build, a test, a program. Not for files: \
                          read one with `read`, change it with `edit`, create it with `write`. `timeout` is in seconds (120 unless \
                          given, at most 600): give what the command needs, a build or a test suite its minutes. A \
                          process the command leaves running (`&`) is stopped when the command ends. With `background` \
                          true the command is started and the call returns at once, with its number: for a server, a \
                          watcher, or what takes more than ten minutes; it has no time limit, `agent_result` with the \
                          number and `wait` true waits for its end and gives its output, `stop_agent` stops it."
                    .into(),
            parameters: object(
                json!({"command": {"type": "string"}, "timeout": {"type": "integer"},
                       "background": {"type": "boolean"}}),
                &["command"],
            ),
            effect: Effect::Execute,
            subject: Some("command".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, frontend: &dyn Frontend) -> Outcome {
        let mut outcome = self.run(args, place, frontend);
        // (Where the person set no bound of its own, that of any result.)
        let most = place.budget.shell_chars.unwrap_or(place.budget.result_chars);
        outcome.for_model = kept(&outcome.for_model, most);
        outcome
    }

    fn waits(&self, _: &Value) -> bool {
        true
    }
}

impl Shell {
    /// The command run, its output whole.
    fn run(&mut self, args: &Value, place: &Place, frontend: &dyn Frontend) -> Outcome {
        let command = text(args, "command").trim();
        if command.is_empty() {
            return Outcome::failed("Give `command`.");
        }
        // (A file read with `cat` is shown as `read` shows it, its lines numbered: a line the model cites is one
        // it saw numbered. A model told so in its prompt still read with `cat` and cited line 14 for line 16.)
        if let Some(paths) = plain_cat(command, &place.root) {
            return read_all(&paths, place);
        }
        let timeout = args.get("timeout").and_then(Value::as_u64).map_or(USUAL, Duration::from_secs).min(LONGEST);
        let cmd = self.command(command, &place.root);
        // (For `/rewind`: what the command changed is looked for when this is dropped, once the command has ended.)
        let watch = self.touched.before_command(command);
        let waiting = place.background.as_ref().map(Background::wait);
        // (Asked for by the model: it goes there at once, as it goes when the person sends it.)
        if args["background"].as_bool().unwrap_or(false) {
            let Some(background) = &place.background else {
                return Outcome::failed("Nothing runs in the background here: run it without `background`.");
            };
            return match process::start(cmd) {
                Ok(running) => {
                    let id = background.keep(&self.spec().title(args), running, watch, true);
                    Outcome::done(
                        format!(
                            "It runs in the background, with no time limit, as number {id} (`stop_agent` stops it). \
                             {GO_ON}"
                        ),
                        View::Summary(format!("Runs in the background as {id} — ↓ to see it")),
                    )
                }
                Err(e) => Outcome::failed(format!("Could not run it: {e}")),
            };
        }
        let ran = process::start(cmd).and_then(|mut running| {
            // (Asked at every look at the process: what it has printed since is told on the way.)
            let news = running.news();
            let sent = || {
                if let Some(lines) = news.lines() {
                    frontend.emit(Event::ToolProgress { lines });
                }
                waiting.as_ref().is_some_and(Waiting::sent)
            };
            Ok((running.wait(Some(timeout), &place.interrupt, &sent)?, running))
        });
        let out = match (ran, &place.background) {
            (Ok((Some(out), _)), _) => out,
            (Ok((None, running)), Some(background)) => {
                let said = running.said();
                let Some(waiting) = &waiting else { unreachable!("a background has its call waiting") };
                let id = background.keep(&self.spec().title(args), running, watch, waiting.for_message());
                let so_far = if said.trim().is_empty() { "nothing yet" } else { said.trim_end() };
                let why = waiting.told("command", "with no time limit", id);
                return Outcome::done(
                    format!("{why}\nIts output so far:\n{so_far}"),
                    View::Summary(format!("Runs on in the background as {id} — ↓ to see it")),
                );
            }
            (Ok((None, _)), None) => unreachable!("only the person's key lets it go, and that needs a background"),
            (Err(e), _) => return Outcome::failed(format!("Could not run it: {e}")),
        };
        drop(watch);
        let body = out.text.trim_end();
        // (141: a command was stopped because the one reading from it had read what it needed, as `head` does.
        // Not a failure of the work, unless a command joined to it by `&&` was skipped for it.)
        let reader_stopped = out.ended == process::Ended::Exited(141);
        let status = if reader_stopped {
            "exit code 141: a command wrote into a pipe whose reader had stopped, as `head` does; a command joined \
             to it with `&&` did not run"
                .to_string()
        } else if out.ended == process::Ended::TimedOut {
            // (Told only "timed out", a model ran the same suite again at the same two minutes.)
            format!(
                "timed out: stopped after its {} s, with what it printed until then above. A command that needs longer \
                 takes a larger `timeout` (at most {}), or `background` true",
                timeout.as_secs(),
                LONGEST.as_secs()
            )
        } else {
            out.status()
        };
        let unnumbered = if !body.is_empty() && shows_unnumbered(command) { UNNUMBERED } else { "" };
        let for_model = format!("{}\n{unnumbered}({status})", if body.is_empty() { "(no output)" } else { body });
        let view = View::Lines(out.text.lines().map(String::from).collect());
        let piped = command.replace("||", "").contains('|');
        let ok = out.success() || (reader_stopped && piped && !command.contains("&&"));
        Outcome { ok, refused: false, for_model, view }
    }
}

/// `output` when it is at most `most` characters; else its beginning and its end, `most` in all, around where the
/// whole of it is kept: a file of this program's scratch folder.
fn kept(output: &str, most: usize) -> String {
    let count = output.chars().count();
    if count <= most {
        return output.to_string();
    }
    let lines = output.lines().count();
    let whole = match keep(output) {
        Ok(path) => format!(
            "The whole output, {lines} lines, is in {}: read on in it with `sed -n '<from>,<to>p'` or `grep -n`.",
            path.display()
        ),
        Err(e) => format!("The whole output could not be kept: {e}."),
    };
    let head: String = output.chars().take(most / 2).collect();
    let tail: String = output.chars().skip(count - (most - most / 2)).collect();
    format!("{head}\n… {} characters left out here. {whole}\n{tail}", count - most)
}

/// `output` in a file of its own in the scratch folder, kept until the program ends.
fn keep(output: &str) -> std::io::Result<std::path::PathBuf> {
    let dir = process::scratch().unwrap_or_else(std::env::temp_dir);
    let mut file = tempfile::Builder::new().prefix("output-").suffix(".txt").tempfile_in(dir)?;
    std::io::Write::write_all(&mut file, output.as_bytes())?;
    let (_, path) = file.keep().map_err(|e| e.error)?;
    Ok(path)
}

/// Said after text of files that came with no line numbers.
const UNNUMBERED: &str = "(Lines shown without their numbers: to cite `path:line`, take the number from `read` or `grep -n`, never \
                          by counting here.)\n";

/// Whether `command` prints a file's text or a diff, which carry no line numbers: `cd api && cat a.py`,
/// `sed -n 1,40p a.py`, `git diff main...HEAD`. (A model cited line 19 for line 14 from such output.)
fn shows_unnumbered(command: &str) -> bool {
    let Some(parts) = crate::gate::reading::parts(command) else { return false };
    parts.iter().any(|words| {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["cat", rest @ ..] => !rest.contains(&"-n") && rest.iter().any(|word| !word.starts_with('-')),
            ["head" | "tail" | "sed", rest @ ..] => rest.last().is_some_and(|word| {
                !word.starts_with('-') && std::path::Path::new(word).extension().is_some_and(|e| !e.is_empty())
            }),
            ["git", "diff" | "show", rest @ ..] => {
                !rest.iter().any(|word| word.ends_with("stat") || word.starts_with("--name-"))
            }
            _ => false,
        }
    })
}

/// The files of a command that is only `cat` of files in the project, with no option, pipe or redirection.
fn plain_cat(command: &str, root: &std::path::Path) -> Option<Vec<String>> {
    let plain = |w: &str| !w.starts_with('-') && w.chars().all(|c| c.is_alphanumeric() || "._/-".contains(c));
    // (`cd backend && cat a.py`, as a model reads a file of a folder: its paths are of that folder. Shown without
    // numbers, a model counted the lines and cited 17 for 14.)
    let (folder, cat) = match command.split_once("&&") {
        Some((cd, cat)) => {
            let mut words = cd.split_whitespace();
            match (words.next(), words.next(), words.next()) {
                // (A folder the shell could not go into fails there: the command runs as it is, to fail so.)
                (Some("cd"), Some(folder), None)
                    if plain(folder) && super::files::writable(root, folder).is_ok_and(|(_, full)| full.is_dir()) =>
                {
                    (Some(folder), cat)
                }
                _ => return None,
            }
        }
        None => (None, command),
    };
    let mut words = cat.split_whitespace();
    if words.next() != Some("cat") {
        return None;
    }
    let mut paths = Vec::new();
    for word in words {
        // (A whole path is that path, wherever the command went.)
        let path = match folder {
            Some(folder) if !word.starts_with('/') => format!("{folder}/{word}"),
            _ => word.to_string(),
        };
        // (The path as the project names it, which `read` takes and the header shows.)
        let (path, full) = super::files::writable(root, &path).ok().filter(|_| plain(word))?;
        if !full.is_file() {
            return None;
        }
        paths.push(path);
    }
    (!paths.is_empty()).then_some(paths)
}

/// Each file as `read` gives it.
fn read_all(paths: &[String], place: &Place) -> Outcome {
    let (mut for_model, mut lines, mut ok) = (String::new(), Vec::new(), true);
    for path in paths {
        let read = super::files::Read.call(&json!({"path": path}), place, &crate::frontend::Nobody);
        ok &= read.ok;
        if paths.len() > 1 {
            for_model.push_str(&format!("==> {path} <==\n"));
        }
        for_model.push_str(read.for_model.trim_end());
        for_model.push('\n');
        lines.push(path.clone());
    }
    // (Two models took the numbers for something wrong with the files, and read them again to be sure.)
    for_model.push_str("(Shown as `read` shows a file: the numbers before `|` are its lines', not in the file.)\n");
    Outcome { ok, refused: false, for_model, view: View::Lines(lines) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{budget::Budget, interrupt::Interrupt};

    #[derive(Default)]
    struct Told(std::sync::Mutex<Vec<Vec<String>>>);

    impl Frontend for Told {
        fn emit(&self, event: Event) {
            if let Event::ToolProgress { lines } = event {
                self.0.lock().unwrap().push(lines);
            }
        }
        fn ask(&self, question: crate::frontend::Question) -> crate::events::Answer {
            crate::frontend::Nobody.ask(question)
        }
        fn mode(&self) -> crate::events::Mode {
            crate::frontend::Nobody.mode()
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn what_a_command_prints_is_told_while_it_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let told = Told::default();
        // (More than one look apart, so that each is news of its own.)
        let command = "seq 1 40; sleep 1; echo; echo after; sleep 1";
        Shell::default().call(&json!({"command": command}), &place, &told);
        let told = told.0.lock().unwrap();
        let ends: Vec<&str> = told.iter().map(|lines| lines.last().unwrap().as_str()).collect();
        assert_eq!(ends, ["40", "after"]);
        assert_eq!(told[0].len(), 15, "{:?}", told[0]);
    }

    #[test]
    fn a_command_the_model_sends_to_the_background_returns_at_once_and_its_end_is_taken_by_its_number() {
        let tmp = tempfile::tempdir().unwrap();
        let agents = crate::agents::tests::agents_with(
            std::sync::Arc::new(crate::agents::tests::Echo),
            std::sync::Arc::new(Told::default()),
        );
        let mut place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let args = json!({"command": "sleep 1; echo watched", "background": true});
        let nowhere = Shell::default().call(&args, &place, &Told::default());
        assert!(!nowhere.ok && nowhere.for_model.contains("without `background`"), "{}", nowhere.for_model);
        place.background = Some(Background::new(agents.clone(), 0));
        let started = std::time::Instant::now();
        let sent = Shell::default().call(&args, &place, &Told::default());
        assert!(started.elapsed() < Duration::from_millis(900), "{:?}", started.elapsed());
        assert!(sent.ok && sent.for_model.contains("as number 1"), "{}", sent.for_model);
        let ended = agents.result(1, true, Duration::from_secs(20), &|| false).unwrap().unwrap();
        assert!(ended.answer.starts_with("watched\n(exit code 0)"), "{}", ended.answer);
    }

    #[test]
    fn a_command_that_timed_out_says_how_long_it_had_and_how_to_give_it_longer() {
        let tmp = tempfile::tempdir().unwrap();
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let out =
            Shell::default().call(&json!({"command": "echo begun; sleep 20", "timeout": 1}), &place, &Told::default());
        assert!(!out.ok && out.for_model.starts_with("begun\n(timed out: stopped after its 1 s"), "{}", out.for_model);
        assert!(out.for_model.contains("larger `timeout` (at most 600), or `background` true"), "{}", out.for_model);
    }

    #[test]
    fn a_longer_output_than_the_bound_is_kept_whole_in_a_file_it_names() {
        let tmp = tempfile::tempdir().unwrap();
        let place = |shell_chars| Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget { shell_chars, ..Budget::default() },
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let run = |shell_chars| {
            Shell::default().call(&json!({"command": "seq 1 1000"}), &place(shell_chars), &Told::default()).for_model
        };
        let whole = run(Some(100_000));
        assert!(whole.starts_with("1\n2\n") && whole.ends_with("1000\n(exit code 0)"));
        let unset = Shell::default().call(&json!({"command": "seq 1 5000"}), &place(None), &Told::default()).for_model;
        assert!(unset.starts_with("1\n2\n") && unset.ends_with("5000\n(exit code 0)"), "unset: any result's bound");
        assert!(unset.contains("characters left out here") && unset.len() < 8_400, "{}", unset.len());
        let short = run(Some(200));
        assert!(short.starts_with("1\n2\n") && short.ends_with("1000\n(exit code 0)"), "{short}");
        assert!(short.contains("characters left out here"), "{short}");
        let path = short.split(" is in ").nth(1).and_then(|rest| rest.split(": read on").next()).unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), whole, "the whole output, in the file named");
        let note = short.lines().find(|line| line.contains("left out here")).unwrap();
        assert_eq!(short.len() - note.len(), 200 + 2, "the beginning and the end, 200 characters, around the note");
        assert_eq!(run(Some(10_000)), whole, "a short output stays as it is");
    }

    #[test]
    fn a_command_runs_in_the_project_and_its_status_is_said() {
        let tmp = tempfile::tempdir().unwrap();
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let mut shell = Shell::default();
        let ok = shell.call(&json!({"command": "echo hi > a.txt && cat a.txt"}), &place, &crate::frontend::Nobody);
        assert!(ok.ok && ok.for_model.starts_with("hi\n"), "{}", ok.for_model);
        assert!(!shell.call(&json!({"command": "exit 3"}), &place, &crate::frontend::Nobody).ok);
        // (A file read with `cat` comes numbered, as `read` gives it.)
        std::fs::write(tmp.path().join("b.txt"), "one\ntwo\n").unwrap();
        let cat = shell.call(&json!({"command": "cat a.txt b.txt"}), &place, &crate::frontend::Nobody);
        assert!(
            cat.ok && cat.for_model.contains("==> b.txt <==") && cat.for_model.contains("2 | two"),
            "{}",
            cat.for_model
        );
        // (So does one read from a folder, by its path in that folder or by its whole path.)
        std::fs::create_dir(tmp.path().join("api")).unwrap();
        std::fs::write(tmp.path().join("api/c.py"), "x = 1\ny = 2\n").unwrap();
        let full = tmp.path().join("api").display().to_string();
        for command in ["cd api && cat c.py", &format!("cd {full} && cat c.py ../b.txt")] {
            let cat = shell.call(&json!({"command": command}), &place, &crate::frontend::Nobody);
            assert!(cat.ok && cat.for_model.contains("2 | y = 2"), "{command}: {}", cat.for_model);
        }
        let b = tmp.path().join("b.txt").display().to_string();
        let whole = shell.call(&json!({"command": format!("cd api && cat {b}")}), &place, &crate::frontend::Nobody);
        assert!(whole.for_model.contains("2 | two"), "the file named, not api{b}: {}", whole.for_model);
        let nowhere =
            shell.call(&json!({"command": format!("cd nowhere && cat {b}")}), &place, &crate::frontend::Nobody);
        assert!(!nowhere.ok && !nowhere.for_model.contains("2 | two"), "{}", nowhere.for_model);
        let outside = shell.call(&json!({"command": "cd .. && cat a.txt"}), &place, &crate::frontend::Nobody);
        assert!(!outside.for_model.contains("1 | "), "{}", outside.for_model);
        let piped = shell.call(&json!({"command": "cat b.txt | wc -l"}), &place, &crate::frontend::Nobody);
        assert!(piped.for_model.trim_start().starts_with('2'), "{}", piped.for_model);
    }

    #[test]
    fn the_keys_of_kleenes_model_do_not_reach_a_command() {
        let tmp = tempfile::tempdir().unwrap();
        for sandbox in [None, Some(Sandbox { writable: vec![tmp.path().into()], network: false, readable: None })] {
            let cmd = Shell { sandbox, ..Shell::default() }.command("env", tmp.path());
            let removed: Vec<_> = cmd.get_envs().filter(|(_, value)| value.is_none()).map(|(name, _)| name).collect();
            for key in ["KLEENE_API_KEY", "OPENAI_API_KEY"] {
                assert!(removed.iter().any(|name| *name == key), "{key} is not removed");
            }
        }
    }

    #[test]
    fn text_shown_without_line_numbers_says_so() {
        for shown in ["cd api && cat a.py", "cat a.py; ls", "sed -n 1,40p a.py", "git diff main...HEAD", "head -5 a.py"]
        {
            assert!(shows_unnumbered(shown), "{shown}");
        }
        for other in
            ["ls", "git diff --stat", "git diff --name-only", "make | tail -5", "cat -n a.py", "grep -n x a.py"]
        {
            assert!(!shows_unnumbered(other), "{other}");
        }
    }

    #[test]
    fn a_pipe_fails_when_a_command_in_it_fails_and_not_when_its_reader_stops_early() {
        let tmp = tempfile::tempdir().unwrap();
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let mut shell = Shell::default();
        let mut run = |command: &str| shell.call(&json!({ "command": command }), &place, &crate::frontend::Nobody);
        assert!(run("printf 'a\\nb\\n' | grep a | wc -l").ok);
        // (A shell without `pipefail`, as dash, runs the command as it is: the status is the pipe's last.)
        if !process::run(process::shell("(set -o pipefail) 2>/dev/null", tmp.path()), USUAL, &Interrupt::default())
            .is_ok_and(|out| out.success())
        {
            return;
        }
        let failed = run("sh -c 'echo Traceback; exit 1' | tail -1");
        assert!(!failed.ok && failed.for_model.ends_with("(exit code 1)"), "{}", failed.for_model);
        assert!(run("yes | head -1").ok);
        assert!(!run("sh -c 'kill -PIPE $$'").ok, "141 with no pipe is a command that died");
        let skipped = run("yes | head -1 && echo next");
        assert!(!skipped.ok && !skipped.for_model.contains("next") && skipped.for_model.contains("did not run"));
    }
}
