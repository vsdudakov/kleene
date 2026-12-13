//! A publication known by what it does — this commit on that branch of that remote, this text on that pull
//! request, a pull request for that branch — and looked up on the remote before it is done (ADR 0010). Two
//! commands that do the same are the same publication; the same command after new commits is another. A
//! publication whose answer was lost is found done there, and not done twice.
use std::path::Path;
use std::time::Duration;

/// What `command` would publish that is already on the remote, said in a few words; `None` when it is not
/// there, when the command is no publication known here, or when the remote cannot be asked.
///
/// A command is refused only when everything it publishes is already there, and nothing in it before the
/// publications can change what they publish: `git tag -f v1 abc && git push origin v1` moves the tag first,
/// and the tag as it is before the command is not what it pushes.
pub fn already_done(root: &Path, command: &str) -> Option<String> {
    already_done_with(root, command, &|args| output(root, "gh", args))
}

/// What `gh` answers to these arguments, when it answers.
type Gh<'a> = &'a dyn Fn(&[&str]) -> Option<String>;

fn already_done_with(root: &Path, command: &str, gh: Gh<'_>) -> Option<String> {
    let parts = crate::tools::read_only::parts(command)?;
    let mut done = Vec::new();
    for words in &parts {
        let Some(at) = words.iter().position(|w| matches!(program(w), "git" | "gh")) else {
            // (Some other program before or between: what it does to the tree is not known here.)
            if done.is_empty()
                && !words.first().is_some_and(|w| matches!(program(w), "echo" | "true" | "printf" | "cd"))
            {
                return None;
            }
            continue;
        };
        let rest: Vec<&str> = words[at + 1..].iter().map(String::as_str).collect();
        let publication = match (program(&words[at]), rest.as_slice()) {
            ("git", ["push", args @ ..]) => Some(pushed(root, args)),
            ("gh", ["pr", "comment", args @ ..]) => Some(commented(root, args, gh)),
            ("gh", ["pr", "create", args @ ..]) => Some(opened(root, args, gh)),
            ("git", [sub, ..]) if !READS.contains(sub) => return None,
            _ => None,
        };
        match publication {
            Some(Some(what)) => done.push(what),
            // (One of its publications is not there yet: the command is let through, whole.)
            Some(None) => return None,
            None => {}
        }
    }
    (!done.is_empty()).then(|| done.join("; "))
}

/// Git commands that change no ref and no file, before a publication.
const READS: &[&str] =
    &["status", "log", "show", "rev-parse", "ls-remote", "diff", "fetch", "remote", "branch", "describe"];

fn program(word: &str) -> &str {
    Path::new(word).file_name().and_then(|p| p.to_str()).unwrap_or_default()
}

fn output(root: &Path, program: &str, args: &[&str]) -> Option<String> {
    let cmd = crate::process::program(program, args, root);
    let out = crate::process::run(cmd, Duration::from_secs(30), &crate::Interrupt::default()).ok()?;
    out.success().then(|| out.text.trim().to_string())
}

/// The value of `--flag value` or `--flag=value` among `args`, for any of `names`.
fn flag<'a>(args: &[&'a str], names: &[&str]) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(i, a)| {
        names.iter().find_map(|n| {
            if *a == *n {
                args.get(i + 1).copied()
            } else {
                a.strip_prefix(&format!("{n}=")).filter(|_| n.starts_with("--"))
            }
        })
    })
}

/// A push whose every ref is on the remote at the commit it would push.
fn pushed(root: &Path, args: &[&str]) -> Option<String> {
    // (Pushes of everything, deletions and mirrors are not judged: they are let through to be asked about.)
    if args.iter().any(|a| matches!(*a, "--all" | "--tags" | "--mirror" | "--delete" | "-d" | "--prune")) {
        return None;
    }
    let takes_value = ["-o", "--push-option", "--repo", "--receive-pack", "--exec"];
    let mut positional = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if takes_value.contains(a) {
            skip = true;
        } else if !a.starts_with('-') {
            positional.push(*a);
        }
    }
    let branch = output(root, "git", &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let (remote, specs): (String, Vec<&str>) = match positional.split_first() {
        Some((remote, specs)) if !specs.is_empty() => ((*remote).to_string(), specs.to_vec()),
        Some((remote, _)) => ((*remote).to_string(), vec![branch.as_str()]),
        None => {
            let upstream = output(root, "git", &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])?;
            let (remote, _) = upstream.split_once('/')?;
            (remote.to_string(), vec![branch.as_str()])
        }
    };
    let mut done = Vec::new();
    for spec in specs {
        let spec = spec.trim_start_matches('+');
        let (source, target) = spec.split_once(':').unwrap_or((spec, spec));
        let source = if source == "HEAD" { branch.as_str() } else { source };
        let target = if target == "HEAD" { branch.as_str() } else { target };
        let local = output(root, "git", &["rev-parse", "--verify", "--quiet", source])?;
        let tag = output(root, "git", &["show-ref", "--verify", "--quiet", &format!("refs/tags/{source}")]).is_some();
        let name = if target.starts_with("refs/") {
            target.to_string()
        } else if tag {
            format!("refs/tags/{target}")
        } else {
            format!("refs/heads/{target}")
        };
        let listed = output(root, "git", &["ls-remote", &remote, &name])?;
        let remote_sha = listed.lines().find(|l| l.ends_with(&name))?.split_whitespace().next()?.to_string();
        if remote_sha != local {
            return None;
        }
        done.push(format!("{name} at {}", &local[..local.len().min(10)]));
    }
    (!done.is_empty()).then(|| format!("{remote} already has {}", done.join(", ")))
}

/// A comment whose text is already on its pull request.
fn commented(root: &Path, args: &[&str], gh: Gh<'_>) -> Option<String> {
    let target = args.iter().find(|a| {
        !a.starts_with('-') && flag(args, &["--body", "-b", "--body-file", "-F", "--repo", "-R"]) != Some(**a)
    })?;
    let body = match (flag(args, &["--body", "-b"]), flag(args, &["--body-file", "-F"])) {
        (Some(body), _) => body.to_string(),
        (None, Some(file)) if file != "-" => std::fs::read_to_string(root.join(file)).ok()?,
        _ => return None,
    };
    let mut view = vec!["pr", "view", target, "--json", "comments"];
    if let Some(repo) = flag(args, &["--repo", "-R"]) {
        view.extend(["--repo", repo]);
    }
    let listed: serde_json::Value = serde_json::from_str(&gh(&view)?).ok()?;
    let posted =
        listed["comments"].as_array()?.iter().any(|c| c["body"].as_str().is_some_and(|b| b.trim() == body.trim()));
    posted.then(|| format!("this text is already a comment on {target}"))
}

/// A pull request already open for the branch.
fn opened(root: &Path, args: &[&str], gh: Gh<'_>) -> Option<String> {
    let head = match flag(args, &["--head", "-H"]) {
        Some(head) => head.to_string(),
        None => output(root, "git", &["rev-parse", "--abbrev-ref", "HEAD"])?,
    };
    let mut view = vec!["pr", "view", head.as_str(), "--json", "url,state"];
    if let Some(repo) = flag(args, &["--repo", "-R"]) {
        view.extend(["--repo", repo]);
    }
    let found: serde_json::Value = serde_json::from_str(&gh(&view)?).ok()?;
    let url = found["url"].as_str()?;
    (found["state"].as_str() == Some("OPEN")).then(|| format!("a pull request is already open for {head}: {url}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "tag.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn a_push_is_known_by_its_commit_on_the_remote_not_by_its_words() {
        let tmp = tempfile::tempdir().unwrap();
        let (remote, work) = (tmp.path().join("remote.git"), tmp.path().join("work"));
        git(tmp.path(), &["init", "-q", "--bare", "-b", "main", remote.to_str().unwrap()]);
        git(tmp.path(), &["init", "-q", "-b", "main", work.to_str().unwrap()]);
        std::fs::write(work.join("a.txt"), "1").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-qm", "one"]);
        git(&work, &["remote", "add", "origin", remote.to_str().unwrap()]);
        assert_eq!(already_done(&work, "git push -u origin main"), None, "not on the remote yet");
        git(&work, &["push", "-q", "-u", "origin", "main"]);
        // (Pushed, its answer lost, or said again in other words: the same publication, found done.)
        for again in
            ["git push -u origin main", "git push", "git push origin HEAD", "cd . && git push origin main:main"]
        {
            assert!(already_done(&work, again).is_some_and(|d| d.contains("refs/heads/main")), "{again}");
        }
        // (A new commit is another publication: pushed again, as it should be.)
        std::fs::write(work.join("a.txt"), "2").unwrap();
        git(&work, &["commit", "-qam", "two"]);
        assert_eq!(already_done(&work, "git push"), None);
        assert_eq!(already_done(&work, "git push --tags"), None, "not judged");
        assert_eq!(already_done(&work, "git status"), None);
        // (A tag on the remote, moved in the same command before it is pushed: what is pushed is the moved tag.)
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["tag", "v1", "HEAD~"]);
        git(&work, &["push", "-q", "origin", "v1"]);
        assert!(already_done(&work, "git push origin v1").is_some());
        assert_eq!(already_done(&work, "git tag -f v1 HEAD && git push --force origin v1"), None);
        // (Part of it not there yet — a branch never pushed — and the whole command goes through.)
        git(&work, &["branch", "release"]);
        assert_eq!(already_done(&work, "git push origin main; git push origin release"), None);
        assert!(already_done(&work, "git status && git push origin main").is_some());
    }
    #[test]
    fn a_comment_and_a_pull_request_are_known_by_what_is_on_github_not_by_their_words() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("r.md"), "No confirmed findings.\n").unwrap();
        let github = |args: &[&str]| -> Option<String> {
            match args {
                ["pr", "view", "7", "--json", "comments", ..] => {
                    Some(r#"{"comments":[{"body":"No confirmed findings."}]}"#.into())
                }
                ["pr", "view", "fix/qty", "--json", "url,state", ..] => {
                    Some(r#"{"url":"https://github.com/acme/api/pull/9","state":"OPEN"}"#.into())
                }
                ["pr", "view", "old", "--json", "url,state", ..] => {
                    Some(r#"{"url":"https://github.com/acme/api/pull/3","state":"MERGED"}"#.into())
                }
                _ => None,
            }
        };
        let done = |command: &str| already_done_with(tmp.path(), command, &github);
        // (The same text posted again, by its body or by its file, is the same comment: not posted twice.)
        assert!(done("gh pr comment 7 --body-file r.md").is_some_and(|d| d.contains("already a comment on 7")));
        assert!(done("gh pr comment 7 --body 'No confirmed findings.'").is_some());
        assert_eq!(done("gh pr comment 7 --body 'Another finding.'"), None, "another text is another comment");
        assert_eq!(done("gh pr comment 8 --body-file r.md"), None, "another pull request");
        // (A pull request open for the branch is not opened again; one merged is no reason not to open one.)
        assert!(done("gh pr create --head fix/qty --fill").is_some_and(|d| d.contains("pull/9")));
        assert_eq!(done("gh pr create --head old --fill"), None);
        assert_eq!(done("gh pr create --head new --fill"), None, "gh knows none: let through");
    }
}
