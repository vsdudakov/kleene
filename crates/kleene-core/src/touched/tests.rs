use super::*;

fn run(root: &Path, command: &str) {
    let done = crate::process::shell(command, root).output().unwrap();
    assert!(done.status.success(), "{command}: {}", String::from_utf8_lossy(&done.stderr));
}

/// A folder with these files, watched; in a Git repository that has them committed when `git`.
fn project(git: bool, files: &[(&str, &[u8])]) -> (tempfile::TempDir, Touched) {
    let tmp = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        fs::create_dir_all(tmp.path().join(name).parent().unwrap()).unwrap();
        fs::write(tmp.path().join(name), bytes).unwrap();
    }
    if git {
        run(tmp.path(), "git init -q . && git config user.name a && git config user.email a@b");
        // (And no signing of commits, which the person's own Git settings may ask a passphrase for.)
        run(tmp.path(), "git config commit.gpgsign false");
        // (No upkeep of Git's own in the background: it comes and goes in .git while a test looks.)
        run(tmp.path(), "git config core.autocrlf false && git config maintenance.auto false");
        run(tmp.path(), "git add -A && git commit -qm one");
    }
    let touched = Touched::default();
    touched.watch(tmp.path(), None);
    (tmp, touched)
}

/// The command as `shell` runs it, in a turn of its own.
fn turn(touched: &Touched, root: &Path, command: &str) -> Arc<Turn> {
    let watch = touched.before_command(command);
    run(root, command);
    drop(watch);
    touched.take()
}

#[test]
fn what_an_agent_in_the_background_changed_while_a_command_ran_is_not_the_turns() {
    for git in [true, false] {
        let (tmp, touched) = project(git, &[("mine", b"old"), ("theirs", b"old"), ("both", b"old")]);
        let root = tmp.path();
        let (others, agent) = (Others::default(), Touched::default());
        touched.beside(&others);
        agent.note_in(&others);
        let write = |name: &str, text: &str| {
            let change = agent.before_change(&root.join(name));
            fs::write(root.join(name), text).unwrap();
            agent.keep(change);
        };
        // (Before the command: not looked at by it, and nothing of the turn's either way.)
        write("earlier", "agent");
        let watch = touched.before_command("make");
        write("theirs", "agent");
        write("made", "agent");
        write("both", "agent");
        run(root, "echo new > mine; echo more >> both");
        drop(watch);
        let done = undone(&touched.take());
        let read = |name: &str| fs::read_to_string(root.join(name)).unwrap();
        assert_eq!((read("mine"), read("theirs"), read("made")), ("old".into(), "agent".into(), "agent".into()));
        assert_eq!((read("earlier"), read("both")), ("agent".into(), "agentmore\n".into()), "git: {git}");
        assert!(done.unkept.len() == 1 && done.unkept[0].contains("both (an agent"), "git: {git}: {:?}", done.unkept);
    }
}

fn undone(turn: &Arc<Turn>) -> PutBack {
    let done = put_back(std::slice::from_ref(turn));
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    done
}

#[test]
fn what_a_command_changed_made_removed_and_renamed_is_put_back_in_git_and_outside() {
    for git in [true, false] {
        let binary: &[u8] = &[0, 159, 146, 150, b'\n', 255];
        let files: &[(&str, &[u8])] =
            &[("a.bin", binary), ("gone/b", b"b"), ("c", b"c"), ("d", b"same"), ("f", b"file"), ("g/h", b"h")];
        let (tmp, touched) = project(git, files);
        let root = tmp.path();
        // (Not committed: copied, not read from Git.)
        fs::write(root.join("new"), binary).unwrap();
        let command = "echo x >> a.bin; rm -r gone; mv c c2; echo x >> c2; touch d; echo y > new; mkdir -p m/n; \
                           echo z > m/n/o; rm f; mkdir f; echo in > f/in; mv g g2";
        let done = undone(&turn(&touched, root, command));
        assert!(done.unkept.is_empty(), "git: {git}: {:?}", done.unkept);
        for (name, bytes) in files {
            assert_eq!(fs::read(root.join(name)).unwrap(), *bytes, "{name}, git: {git}");
        }
        assert_eq!(fs::read(root.join("new")).unwrap(), binary);
        assert!(!root.join("c2").exists() && !root.join("m").exists() && !root.join("g2/h").exists());
    }
}

#[cfg(unix)]
#[test]
fn permissions_and_links_come_back_as_they_were() {
    use std::os::unix::fs::PermissionsExt as _;
    for git in [true, false] {
        let (tmp, touched) = project(git, &[("run.sh", b"#!/bin/sh\n"), ("plain", b"plain"), ("locked", b"l")]);
        let root = tmp.path();
        let set = |name: &str, mode| fs::set_permissions(root.join(name), fs::Permissions::from_mode(mode)).unwrap();
        set("run.sh", 0o755);
        set("locked", 0o444);
        link(Path::new("plain"), &root.join("link")).unwrap();
        let command = "rm run.sh; chmod +x plain; rm link; ln -s run.sh link; chmod u+w locked; echo x > locked; \
                           chmod 400 locked";
        undone(&turn(&touched, root, command));
        let mode = |name: &str| super::mode(&fs::symlink_metadata(root.join(name)).unwrap());
        assert_eq!((mode("run.sh"), mode("plain") & 0o111, mode("locked")), (0o755, 0, 0o444), "git: {git}");
        assert_eq!(fs::read_link(root.join("link")).unwrap(), Path::new("plain"));
        assert_eq!(fs::read(root.join("locked")).unwrap(), b"l");
    }
}

#[test]
fn git_itself_stays_as_the_commands_left_it() {
    let (tmp, touched) = project(true, &[("a", b"one\n"), ("sub/b", b"b\n")]);
    let root = tmp.path();
    let state = || {
        let mut state = Vec::new();
        let mut folders = vec![root.join(".git")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                let (path, meta) = (entry.path(), entry.metadata().unwrap());
                if meta.is_dir() {
                    folders.push(path);
                } else {
                    state.push((path.clone(), meta.modified().unwrap(), fs::read(path).unwrap()));
                }
            }
        }
        state.sort();
        state
    };
    // (A file changed and not committed: what Git has of it is not the file.)
    fs::write(root.join("a"), "mine\n").unwrap();
    let before = state();
    undone(&turn(&touched, root, "echo x > a; echo x > sub/b; echo x > c"));
    // (Which files, when it fails: those only of one side.)
    let differ = |was: &[(PathBuf, std::time::SystemTime, Vec<u8>)]| {
        let now = state();
        let gone = was.iter().filter(|file| !now.contains(file)).map(|file| file.0.clone());
        gone.chain(now.iter().filter(|file| !was.contains(file)).map(|file| file.0.clone())).collect::<Vec<_>>()
    };
    assert_eq!(differ(&before), Vec::<PathBuf>::new(), "not an object written, not a time in the index");
    assert_eq!(fs::read(root.join("a")).unwrap(), b"mine\n");

    let committed = turn(&touched, root, "echo two > a; git add -A; git commit -qm two; git checkout -qb other");
    let before = state();
    undone(&committed);
    assert!(state() == before, "the commit and the branch stay");
    assert_eq!(fs::read(root.join("a")).unwrap(), b"mine\n");
    undone(&turn(&touched, root, "git checkout -q -f HEAD~1"));
    assert_eq!(fs::read(root.join("a")).unwrap(), b"mine\n");
}

#[test]
fn what_could_not_be_kept_is_said_and_never_removed() {
    let (tmp, touched) = project(true, &[(".gitignore", b"secret\nout/\n"), ("a", b"a")]);
    let (root, elsewhere) = (tmp.path(), tempfile::tempdir().unwrap());
    File::create(root.join("large")).unwrap().set_len(LARGEST + 1).unwrap();
    fs::write(root.join("secret"), "the only copy").unwrap();
    let photo = elsewhere.path().join("photo");
    fs::write(&photo, "the only copy").unwrap();
    std::thread::sleep(TICK * 2);
    let photo = photo.to_string_lossy().replace('\\', "/");
    // (Copied with its time, as `mv` does it from another disk: born now, and older than the command.)
    let command = format!("echo x >> large; echo > .gitignore; cp -p '{photo}' disk; mv '{photo}' photo; echo x > a");
    let done = undone(&turn(&touched, root, &command));
    for (name, why) in [
        ("large", "larger than 10 MB"),
        ("photo", "moved here"),
        ("disk", "moved here"),
        ("secret", "ignored before it"),
    ] {
        let said = done.unkept.iter().any(|one| one.contains(name) && one.contains(why));
        assert!(said, "{name}: {:?}", done.unkept);
    }
    for name in ["secret", "photo", "disk"] {
        assert_eq!(fs::read(root.join(name)).unwrap(), b"the only copy");
    }
    assert_eq!(fs::read(root.join("a")).unwrap(), b"a");
    let many: Vec<String> = (0..12).map(|n| n.to_string()).collect();
    assert!(listed(&many).ends_with("9; and 2 more"));
}

#[test]
fn a_file_git_does_not_tell_the_changes_of_is_copied_and_one_it_filters_comes_back_filtered() {
    let files: &[(&str, &[u8])] = &[
        (".gitattributes", b"*.txt text eol=crlf\n"),
        ("sub/hidden", b"committed"),
        ("sub/crlf.txt", b"a\r\nb\r\n"),
        ("sub/more.txt", b"c\r\n"),
    ];
    let (tmp, touched) = project(true, files);
    let root = tmp.path().join("sub");
    run(&root, "git update-index --assume-unchanged hidden");
    fs::write(root.join("hidden"), "mine only").unwrap();
    // (The project is a folder inside the repository.)
    touched.watch(&root, None);
    let done = undone(&turn(&touched, &root, "echo x > crlf.txt; rm more.txt; echo x > hidden"));
    assert_eq!((done.files, done.unkept.len()), (3, 0), "{:?}", done.unkept);
    let read = |name: &str| fs::read(root.join(name)).unwrap();
    assert_eq!((read("crlf.txt"), read("more.txt")), (b"a\r\nb\r\n".to_vec(), b"c\r\n".to_vec()));
    assert_eq!(read("hidden"), b"mine only");
}

#[test]
fn a_command_that_ends_after_its_turn_on_another_thread_is_still_of_that_turn() {
    let (tmp, touched) = project(false, &[("a", b"a"), ("b", b"b")]);
    let root = tmp.path().to_path_buf();
    let watch = touched.before_command("make").unwrap();
    fs::write(root.join("a"), "first").unwrap();
    let first = touched.take();
    // (A tool changes the file in the next turn, the command still at work.)
    let change = touched.before_change(&root.join("a"));
    fs::write(root.join("a"), "second").unwrap();
    touched.keep(change);
    assert_eq!(undone(&touched.take()).unkept.len(), 0);
    assert_eq!(fs::read(root.join("a")).unwrap(), b"first");
    // (Rewound while it runs: what it did so far, and that it goes on is said.)
    let done = undone(&first);
    assert!(done.files == 1 && done.unkept[0].contains("`make`, still running"), "{:?}", done.unkept);
    assert_eq!(fs::read(root.join("a")).unwrap(), b"a");
    let late = root.join("b");
    let end = move || {
        fs::write(late, "late").unwrap();
        drop(watch);
    };
    std::thread::spawn(end).join().unwrap();
    assert!(touched.take().is_empty());
    assert_eq!(undone(&first).unkept.len(), 0);
    assert_eq!(fs::read(root.join("b")).unwrap(), b"b");
}

#[test]
fn a_file_the_command_left_as_it_was_is_not_put_back_over_the_person_s_work() {
    for git in [true, false] {
        let (tmp, touched) = project(git, &[("a", b"a"), ("b", b"b")]);
        let turn = turn(&touched, tmp.path(), "touch a; cp b c; mv c b; echo x > d");
        for name in ["a", "b"] {
            fs::write(tmp.path().join(name), "mine").unwrap();
        }
        assert_eq!(undone(&turn).files, 1, "only d");
        for name in ["a", "b"] {
            assert_eq!(fs::read(tmp.path().join(name)).unwrap(), b"mine", "{name}, git: {git}");
        }
    }
}

#[test]
fn a_file_changed_after_the_turn_is_known_and_one_left_as_the_turn_made_it_is_not() {
    for git in [true, false] {
        let (tmp, touched) = project(git, &[("a", b"a"), ("b", b"b"), ("c", b"c"), ("e", b"e"), ("f", b"f")]);
        let file = |name: &str| tmp.path().canonicalize().unwrap().join(name);
        let first = turn(&touched, tmp.path(), "for f in a b c d e f; do echo one > $f; done");
        let second = turn(&touched, tmp.path(), "echo two > b");
        let both = [first, second];
        let changed = |turns: &[Arc<Turn>]| changed_after(turns).into_iter().map(|(p, _)| p).collect::<Vec<_>>();
        assert!(changed(&both).is_empty(), "git: {git}");
        assert_eq!(changed(&both[..1]), [file("b")], "the second turn's is not the first's");
        // (Written anew with the same in it, put back by hand, and removed: nothing of these is lost.)
        fs::write(file("a"), "one\n").unwrap();
        fs::write(file("e"), "e").unwrap();
        fs::remove_file(file("f")).unwrap();
        assert!(changed(&both).is_empty(), "git: {git}");
        fs::write(file("c"), "mine").unwrap();
        fs::write(file("d"), "mine").unwrap();
        assert_eq!(changed(&both), [file("c"), file("d")], "git: {git}");
    }
}

#[test]
fn a_file_grown_too_large_to_copy_and_changed_again_is_as_the_turn_left_it() {
    let (tmp, touched) = project(false, &[("a", b"a")]);
    let grow = format!("head -c {} /dev/zero > a", LARGEST + 1);
    let turns = [turn(&touched, tmp.path(), &grow), turn(&touched, tmp.path(), "echo more >> a")];
    assert!(changed_after(&turns).is_empty());
}

#[test]
fn what_the_hooks_make_of_the_turns_files_is_the_turns_and_what_a_person_made_before_them_is_not() {
    let (tmp, touched) = project(false, &[("a", b"a"), ("b", b"b")]);
    let file = |name: &str| tmp.path().canonicalize().unwrap().join(name);
    for name in ["a", "b"] {
        let change = touched.before_change(&file(name));
        fs::write(file(name), "new").unwrap();
        touched.keep(change);
    }
    fs::write(file("b"), "mine").unwrap();
    touched.with_hooks(|| {
        for name in ["a", "b"] {
            fs::write(file(name), "formatted").unwrap();
        }
    });
    let changed: Vec<_> = changed_after(&[touched.take()]).into_iter().map(|(path, _)| path).collect();
    assert_eq!(changed, [file("b")]);
}

#[test]
fn a_command_that_only_reads_is_not_looked_around_for_nor_one_of_an_agent_not_rewound() {
    let (_tmp, touched) = project(false, &[("a", b"a")]);
    assert!(touched.before_command("grep -r a . | head").is_none());
    assert!(touched.before_command("make").is_some());
    assert!(Touched::default().before_command("make").is_none());
}

#[test]
fn a_folder_with_too_many_files_is_not_looked_through_again_and_that_is_said() {
    let (tmp, touched) = project(false, &[("a", b"a")]);
    touched.look_ahead();
    touched.project().unwrap().copies.too_many.store(true, Ordering::Relaxed);
    let turn = turn(&touched, tmp.path(), "echo x > a");
    assert!(undone(&turn).unkept[0].contains("what commands changed here"));
    touched.watch(Path::new(&crate::home().unwrap()), None);
    assert!(touched.before_command("make").is_none(), "the home folder");
}

#[test]
fn a_renamed_file_there_is_no_copy_of_is_left() {
    let (tmp, touched) = project(true, &[("a", b"the only copy")]);
    lock(&touched.project().unwrap().copies.file).1 = MOST_IN_ALL;
    let done = undone(&turn(&touched, tmp.path(), "rm -rf .git; git init -q .; mv a b"));
    assert_eq!(fs::read(tmp.path().join("b")).unwrap(), b"the only copy");
    assert_eq!(done.unkept.len(), 2, "{:?}", done.unkept);
}

#[test]
fn what_fits_is_counted_from_the_first() {
    assert_eq!(fitting([4; 100].into_iter(), 256), 64);
    assert_eq!(fitting([4; 3].into_iter(), 256), 3);
    assert_eq!(fitting([300].into_iter(), 256), 0);
}

#[test]
fn a_file_is_not_put_back_as_a_filter_the_command_set_would_write_it() {
    for how in ["echo '*.txt filter=up' > .gitattributes", "true"] {
        let (tmp, touched) = project(true, &[(".gitattributes", b"*.txt filter=up\n"), ("a.txt", b"old")]);
        let command = format!("{how}; git config filter.up.smudge 'tr a-z A-Z'; echo x > a.txt");
        let done = undone(&turn(&touched, tmp.path(), &command));
        assert_eq!(fs::read(tmp.path().join("a.txt")).unwrap(), b"x\n", "left, and said");
        assert!(done.unkept.iter().any(|one| one.contains("how Git writes files")), "{:?}", done.unkept);
    }
    // (The first attributes of all, with the filter there before.)
    let (tmp, touched) = project(true, &[("a.txt", b"old")]);
    run(tmp.path(), "git config filter.up.smudge 'tr a-z A-Z'");
    let done = undone(&turn(&touched, tmp.path(), "echo '*.txt filter=up' > .gitattributes; echo x > a.txt"));
    assert!(done.unkept.iter().any(|one| one.contains("how Git writes files")), "{:?}", done.unkept);
    assert!(!tmp.path().join(".gitattributes").exists());
}

/// A repository whose filter runs `smudge` when Git gives `a.txt` back.
#[cfg(unix)]
fn filtered(smudge: &str) -> (tempfile::TempDir, Touched) {
    let (tmp, touched) = project(true, &[(".gitattributes", b"*.txt filter=own\n"), ("a.txt", b"a")]);
    run(tmp.path(), &format!("git config filter.own.smudge \"{smudge}\""));
    (tmp, touched)
}

#[cfg(unix)]
#[test]
fn a_filter_of_the_repository_runs_in_the_commands_sandbox() {
    if crate::sandbox::missing().is_some() {
        return;
    }
    // (Not in the temp folder, where the sandbox lets a command write.)
    let outside = tempfile::tempdir_in(crate::home().unwrap()).unwrap();
    let out = outside.path().join("out");
    for (sandboxed, written) in [(false, true), (true, false)] {
        let (tmp, touched) = filtered(&format!("echo x > '{}'; cat", out.display()));
        let sandbox = Sandbox { writable: vec![tmp.path().canonicalize().unwrap()], network: false, readable: None };
        touched.watch(tmp.path(), sandboxed.then_some(sandbox));
        undone(&turn(&touched, tmp.path(), "echo x > a.txt"));
        assert_eq!(fs::read(tmp.path().join("a.txt")).unwrap(), b"a", "sandboxed: {sandboxed}");
        assert_eq!(out.exists(), written, "sandboxed: {sandboxed}");
        let _ = fs::remove_file(&out);
    }
}

#[cfg(unix)]
#[test]
fn a_filter_that_never_ends_is_stopped_and_the_file_is_said_not_to_be_kept() {
    let (tmp, touched) = filtered("sleep 100");
    let started = Instant::now();
    let done = undone(&turn(&touched, tmp.path(), "echo x > a.txt"));
    assert!(started.elapsed() < PATIENCE * 4, "{:?}", started.elapsed());
    assert!(done.unkept[0].contains("a.txt"), "{:?}", done.unkept);
}
