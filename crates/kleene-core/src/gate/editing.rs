//! Telling a shell command that only changes files of the project: what accept-edits mode runs without asking,
//! beside the file tools, as Claude Code's does (`mkdir`, `touch`, `rm`, `rmdir`, `mv`, `cp`, `sed -i`).
//!
//! Every part of the command is one of those or only reads, and every path it names is a plain one inside the
//! project and not of an agent's own control (`.git`, `.kleene`). What cannot be proved so — a variable, a pattern,
//! a substitution, a `cd` that moves the paths — asks.

use super::reading;
use crate::paths::{contained, controlled};
use std::path::Path;

const EDITORS: &[&str] = &["mkdir", "touch", "rm", "rmdir", "mv", "cp"];

/// The short flags of [`EDITORS`] that take no value (`-t`, `-S`, `-m` do, joined to them or after them).
const JOINS_NOTHING: &str = "pvrRfidnauPLHT";

/// Whether a command only edits files inside the project, or reads: it needs no asking where edits do not.
pub fn edits_files(command: &str, root: &Path) -> bool {
    let Some(parts) = reading::marked(command) else { return false };
    !parts.is_empty()
        && parts.iter().all(|(words, wild)| match words[0].as_str() {
            "cd" => false,
            "sed" if words.iter().any(|w| in_place(w)) => sed_edits(&words[1..], root),
            "cp" | "mv" => edits(&words[1..], root) && lands_inside(&words[1..], root),
            program if EDITORS.contains(&program) => edits(&words[1..], root),
            _ => !wild && reading::reads_only(words),
        })
}

/// Whether an editor's arguments are plain flags and paths inside the project, at least one path.
fn edits(args: &[String], root: &Path) -> bool {
    let mut flags_over = false;
    let mut paths = 0;
    for arg in args {
        if !flags_over && arg == "--" {
            flags_over = true;
        } else if !flags_over && arg.starts_with('-') {
            // (A flag with something joined to it, `-t.git`, `--target-directory=/x`, is not read: it asks.)
            let plain = match arg.strip_prefix("--") {
                Some(long) => long.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                None => arg[1..].chars().all(|c| JOINS_NOTHING.contains(c)),
            };
            if !plain {
                return false;
            }
        } else if inside(arg, root) {
            paths += 1;
        } else {
            return false;
        }
    }
    paths > 0
}

/// Whether what `cp` and `mv` put into a folder that is there lands on no link out of the project or into an agent's
/// control: each file's place in the folder is looked at; a folder laid over another is not, and asks.
fn lands_inside(args: &[String], root: &Path) -> bool {
    // (`--target-directory <dir>`, however cut short, names the folder first: it asks.)
    if args.iter().any(|a| a.starts_with("--t")) {
        return false;
    }
    let mut paths: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with('-')).collect();
    let Some(to) = paths.pop() else { return false };
    if !root.join(to).is_dir() {
        return true;
    }
    paths.iter().all(|from| {
        // (`a/` and `a/.` are what is in `a`, to a Mac's `cp`.)
        let name = from.rsplit('/').next().unwrap_or_default();
        let place = format!("{}/{name}", to.trim_end_matches('/'));
        !["", "."].contains(&name) && inside(&place, root) && !root.join(&place).is_dir()
    })
}

/// Whether a word is `sed`'s flag to edit in place.
fn in_place(word: &str) -> bool {
    word.starts_with("-i") || word.starts_with("--in-place")
}

/// `sed -i <script> <files>`: a script that writes no other file and runs nothing.
///
/// What follows a bare `-i` is the script to GNU's sed and a suffix to a Mac's, where the word after that is the
/// script: an empty suffix is neither, and with any other a Mac's is not read.
fn sed_edits(args: &[String], root: &Path) -> bool {
    let mut rest = args.iter().map(String::as_str).peekable();
    while let Some(flag) = rest.next_if(|w| w.starts_with('-')) {
        if flag == "-i" {
            if rest.next_if_eq(&"").is_none() && cfg!(target_os = "macos") {
                return false;
            }
        } else if !["-E", "-r", "-n", "-s", "--in-place"].contains(&flag)
            && !flag
                .strip_prefix("-i")
                .is_some_and(|suffix| suffix.starts_with('.') && !suffix.contains(['/', '$', '*']))
        {
            return false;
        }
    }
    let Some(script) = rest.next() else { return false };
    rest.peek().is_some()
        && reading::sed_script_reads_only(script)
        && rest.all(|f| !f.starts_with('-') && inside(f, root))
}

/// Whether `path`, as written, is a plain one inside the project, not the project itself, nor of an agent's control.
fn inside(path: &str, root: &Path) -> bool {
    // (A name with a space at its end is another file than the one `contained` looks at.)
    if path.contains(['$', '~', '*', '?', '[', '{', '\\']) || path != path.trim() {
        return false;
    }
    // (`.`, `a/..` and the like may be the whole project: they ask.)
    if path.split('/').all(|part| part.is_empty() || part == ".") || path.split('/').any(|part| part == "..") {
        return false;
    }
    contained(root, path).is_ok_and(|(rel, _)| !controlled(root, &rel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_changes_inside_the_project_go_ahead() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("a.txt"), "a").unwrap();
        for yes in [
            "mkdir -p src/new && touch src/new/mod.rs",
            "rm -rf build",
            "mv a.txt b.txt; ls",
            "cp -r a.txt 'with space.txt'",
            "sed -i '' 's/a/b/g' a.txt",
            "sed -i.bak -E 's/a/b/' a.txt",
        ] {
            assert!(edits_files(yes, root), "{yes}");
        }
        for no in [
            "rm -rf /",
            "rm -rf .",
            "rm -rf ./",
            "rm -rf ..",
            "rm -rf src/../..",
            "rm -rf ~/x",
            "rm -rf $HOME",
            "rm -rf *",
            "rm -rf .git",
            "rm -rf .GIT",
            "touch .kleene/settings.json",
            "cp a.txt /etc/hosts",
            "cp -t/etc a.txt",
            "cp -t.git config",
            "mv -ft.git config",
            "cp --target-directory=.git config",
            "cp --target-directory dest src/config",
            "cp --target dest src/config",
            "cp a.txt ' config'",
            "rm 'a.txt '",
            "cd /tmp && rm a.txt",
            "mkdir a && cargo build",
            "touch $(whoami)",
            "FOO=1 rm a.txt",
            "sed -i 's/a/b/w /etc/x' a.txt",
            "sed -i 's/a/b/e' a.txt",
            "sed -i '' 'w /tmp/out' a.txt",
            "sed -I '' 's/a/b/' a.txt",
            "sed -i 's/a/b/' /etc/hosts",
            "rm",
        ] {
            assert!(!edits_files(no, root), "{no}");
        }
        #[cfg(unix)]
        {
            std::fs::create_dir_all(root.join("dest/sub")).unwrap();
            std::fs::create_dir_all(root.join("src/sub")).unwrap();
            std::os::unix::fs::symlink("/etc/hosts", root.join("dest/config")).unwrap();
            for no in [
                "cp src/config dest",
                "mv src/config dest/",
                "cp -r src/ dest",
                "cp -r src/. dest",
                "cp -r src/sub dest",
            ] {
                assert!(!edits_files(no, root), "{no}");
            }
            assert!(edits_files("cp src/other a.txt dest", root));
        }
        // (A Mac's sed takes `p` for a suffix and writes what the next word says.)
        assert!(!cfg!(target_os = "macos") || !edits_files("sed -i p 'w /tmp/out' a.txt", root));
    }
}
