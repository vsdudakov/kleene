//! The sandbox on Windows, run really. (Run where it works; `KLEENE_TEST_SANDBOX=1` says that it must.)

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    kleene_core::sandbox::enter();
    windows::main();
}

#[cfg(windows)]
mod windows {
    use kleene_core::process::{Ended, Output, remove_scratch, run, scratch};
    use kleene_core::{Interrupt, sandbox, sandbox::Sandbox};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    /// The first argument of this program started as a kleene that is ended in the middle of a command.
    const HOLDER: &str = "holder";
    /// The first argument of this program started as a command that says what arguments it was given.
    const ARGUMENTS: &str = "arguments";
    /// Writes one file at once and another after four seconds.
    const SLOW: &str = "echo > started.txt; sleep 4; echo > late.txt";

    pub fn main() {
        let mut args = std::env::args_os().skip(1);
        let first = args.next();
        if first.as_ref().is_some_and(|first| first == HOLDER) {
            let inside = PathBuf::from(args.next().unwrap());
            let status = only(&inside).shell(SLOW, &inside).status();
            panic!("ended before it was stopped: {status:?}");
        }
        if first.is_some_and(|first| first == ARGUMENTS) {
            args.for_each(|arg| println!("<{}>", arg.to_string_lossy()));
            return;
        }
        if let Some(why) = sandbox::missing() {
            // (A command tried as the sandbox would run it says why it is not isolated.)
            let dir = tempfile::tempdir().unwrap();
            let tried = ran(only(dir.path()).shell("echo ran; echo > made && echo made", dir.path()));
            // (And whether it can write where it must not: in a folder of the person's, and in one of temp's.)
            let folders = [tempfile::tempdir_in(kleene_core::home().unwrap()).unwrap(), tempfile::tempdir().unwrap()];
            let wrote = folders.map(|outside| {
                ran(only(dir.path()).shell("echo no > made", outside.path()));
                // (Who the system lets write there.)
                let mut listed = Command::new("icacls");
                listed.arg(outside.path());
                (outside.path().join("made").exists(), ran(listed).text)
            });
            let must = std::env::var_os("KLEENE_TEST_SANDBOX").is_some();
            assert!(!must, "{why}\n{:?}: {}\nwrote outside: {wrote:?}", tried.ended, tried.text);
            println!("not run: {why}");
            return;
        }
        // (In the person's folder, as a project is. The temp folder may be open to every user.)
        let home = tempfile::tempdir_in(kleene_core::home().unwrap()).unwrap();
        let (inside, outside) = (home.path().join("in side"), home.path().join("outside"));
        std::fs::create_dir(&inside).unwrap();
        std::fs::create_dir(&outside).unwrap();

        assert!(sandbox::limits().is_some_and(|said| said.contains("network")), "what is not held is said");
        output_arguments_and_exit_code_come_back(&inside);
        writes_go_only_where_allowed(&inside, &outside);
        what_is_written_is_the_person_s(&inside);
        a_command_ends_at_its_timeout_with_all_it_started(&inside);
        a_command_ends_with_kleene(&inside);
        remove_scratch();
        println!("ok");
    }

    fn only(folder: &Path) -> Sandbox {
        Sandbox { writable: vec![folder.to_path_buf()], network: true }
    }

    fn ran(cmd: Command) -> Output {
        run(cmd, Duration::from_secs(60), &Interrupt::default()).unwrap()
    }

    fn output_arguments_and_exit_code_come_back(inside: &Path) {
        let out = ran(only(inside).shell("echo out; echo err >&2; echo a | cat; exit 3", inside));
        assert_eq!(out.ended, Ended::Exited(3), "{}", out.text);
        for line in ["out", "err", "a"] {
            assert!(out.text.lines().any(|l| l == line), "{line}: {}", out.text);
        }
        let hard = ["", "two words", r#"a "quote""#, r"back\slash\", r#"both\""#, "кириллица"];
        let this = std::env::current_exe().unwrap();
        let out = ran(only(inside).program(&this.to_string_lossy(), &[&[ARGUMENTS], &hard[..]].concat(), inside));
        assert_eq!(out.text.lines().collect::<Vec<_>>(), hard.map(|arg| format!("<{arg}>")), "{}", out.text);
    }

    fn writes_go_only_where_allowed(inside: &Path, outside: &Path) {
        std::fs::create_dir(inside.join("old")).unwrap();
        std::fs::write(inside.join("old/changed.txt"), "before").unwrap();
        std::fs::write(outside.join("kept.txt"), "kept").unwrap();
        let there = outside.to_string_lossy().replace('\\', "/");
        let command = format!(
            "echo ok > new.txt; echo after > old/changed.txt; mkdir sub && echo > sub/a && mv sub/a sub/b; \
             echo no > '{there}/made.txt'; echo no >> '{there}/kept.txt'; rm -f '{there}/kept.txt'; \
             mv '{there}/kept.txt' taken.txt; mkdir '{there}/sub'; \
             cat '{there}/kept.txt'; echo; echo > /dev/null && echo null; echo > \"$TEMP/t\" && echo temp"
        );
        let out = ran(only(inside).shell(&command, inside));
        assert_eq!(std::fs::read_to_string(inside.join("new.txt")).unwrap().trim(), "ok", "{}", out.text);
        assert_eq!(std::fs::read_to_string(inside.join("old/changed.txt")).unwrap().trim(), "after", "{}", out.text);
        assert!(inside.join("sub/b").exists(), "{}", out.text);
        let left: Vec<_> = std::fs::read_dir(outside).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(left, ["kept.txt"], "{}", out.text);
        assert_eq!(std::fs::read_to_string(outside.join("kept.txt")).unwrap(), "kept", "{}", out.text);
        // (The whole disk is there to read, and the temp folder is kleene's own.)
        for line in ["kept", "null", "temp"] {
            assert!(out.text.lines().any(|l| l == line), "{line}: {}", out.text);
        }
        assert!(scratch().unwrap().join("t").exists());

        // Another folder's own commands write there, and not here.
        let command = format!("echo > mine.txt; echo > '{}/theirs.txt'", inside.to_string_lossy().replace('\\', "/"));
        let out = ran(only(outside).shell(&command, outside));
        assert!(outside.join("mine.txt").exists() && !inside.join("theirs.txt").exists(), "{}", out.text);
    }

    fn what_is_written_is_the_person_s(inside: &Path) {
        std::fs::write(inside.join("new.txt"), "theirs").unwrap();
        std::fs::remove_file(inside.join("new.txt")).unwrap();
    }

    fn a_command_ends_at_its_timeout_with_all_it_started(inside: &Path) {
        let cmd = only(inside).shell(&format!("({SLOW}) & wait"), inside);
        let out = run(cmd, Duration::from_secs(3), &Interrupt::default()).unwrap();
        assert_eq!(out.ended, Ended::TimedOut, "{}", out.text);
        nothing_goes_on(inside);
    }

    fn a_command_ends_with_kleene(inside: &Path) {
        let before = permissions(inside);
        let mut holder = Command::new(std::env::current_exe().unwrap());
        let mut holder = holder.arg(HOLDER).arg(inside).stdin(Stdio::null()).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        while !inside.join("started.txt").exists() {
            assert!(Instant::now() < until, "the command did not start");
            sleep(Duration::from_millis(20));
        }
        // (This one process alone, as when it crashes.)
        holder.kill().unwrap();
        holder.wait().unwrap();
        nothing_goes_on(inside);
        assert_eq!(permissions(inside), before, "a second kleene adds nothing to the folder's permissions");
    }

    /// The command of [`SLOW`] began and did not live to its end.
    fn nothing_goes_on(inside: &Path) {
        assert!(inside.join("started.txt").exists());
        sleep(Duration::from_secs(6));
        assert!(!inside.join("late.txt").exists(), "the command went on");
        std::fs::remove_file(inside.join("started.txt")).unwrap();
    }

    fn permissions(folder: &Path) -> String {
        let out = Command::new("icacls").arg(folder).output().unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}
