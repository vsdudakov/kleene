//! A sandbox for the commands the model runs: on macOS through
//! `sandbox-exec`, on Linux through `bwrap` (bubblewrap), writes only where the sandbox allows (the project, temp
//! and the caches the caller names), the network only when allowed. On Windows through a token of fewer rights, which
//! holds the writes, and neither deleting nor the network ([`limits`]).
//! Elsewhere the command runs as it is, and the session says so ([`missing`]).

#[cfg(windows)]
mod windows;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// To be called first in the `main` of a program that runs commands in the sandbox: on Windows it is started again
/// between itself and the command. Elsewhere it does nothing.
pub fn enter() {
    #[cfg(windows)]
    windows::enter();
}

/// What the sandbox does not hold on this computer, for the person who asked for it; `None` where it holds all.
pub fn limits() -> Option<&'static str> {
    (cfg!(windows) && missing().is_none()).then_some(
        "--sandbox holds less on Windows. Commands make and change files only in the project, kleene's own temp \
         folder, the caches, and folders open to every user; but they can delete and rename your files anywhere, and \
         change their permissions. The network is not cut: they reach it without --web too. The project and the \
         caches keep an entry in their permissions for it, which lets no account in.",
    )
}

/// Why commands are not isolated on this computer, for the person who asked for it; `None` where they are.
#[cfg(windows)]
pub fn missing() -> Option<&'static str> {
    static MISSING: OnceLock<Option<String>> = OnceLock::new();
    let missing = MISSING.get_or_init(|| {
        windows::works().err().map(|why| {
            format!(
                "--sandbox isolates nothing here: it needs `busybox` on the path (`scoop install busybox`), as Git's \
                 `sh` does not start with fewer rights, and a system that then refuses its writes. Commands run as \
                 they are. What was tried: {why}."
            )
        })
    });
    missing.as_deref()
}

/// Why commands are not isolated on this computer, for the person who asked for it; `None` where they are.
#[cfg(not(windows))]
pub fn missing() -> Option<&'static str> {
    static WORKS: OnceLock<bool> = OnceLock::new();
    if cfg!(target_os = "macos") {
        return None;
    }
    if !cfg!(target_os = "linux") {
        return Some(
            "--sandbox isolates nothing here: kleene has no sandbox for this system. Commands run as they are.",
        );
    }
    // (Installed is not enough: a system may refuse it the namespaces it needs, as a container does and Ubuntu 24.04
    // for a program it has no profile of. Asked once, with all a command would be given.)
    let works = *WORKS.get_or_init(|| {
        let sandbox = Sandbox { writable: Vec::new(), network: false };
        let mut command = Command::new("bwrap");
        command.args(sandbox.bwrap(Path::new("/"))).arg("true");
        command.stdin(std::process::Stdio::null());
        command.output().is_ok_and(|out| out.status.success())
    });
    (!works).then_some(
        "--sandbox isolates nothing here: it needs `bwrap` (the package bubblewrap), installed and allowed to make \
         user namespaces. Commands run as they are.",
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sandbox {
    /// Directories a command may write under.
    pub writable: Vec<PathBuf>,
    pub network: bool,
}

impl Sandbox {
    /// The `sandbox-exec` profile.
    pub fn profile(&self) -> String {
        let quote = |p: &PathBuf| p.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
        let mut writable = String::new();
        for p in &self.writable {
            writable.push_str(&format!(" (subpath \"{}\")", quote(p)));
        }
        let network = if self.network { "" } else { "(deny network-outbound (remote ip))" };
        format!(
            "(version 1)(allow default)(deny file-write*)(allow file-write*{writable} (subpath \"/private/tmp\") (subpath \"/private/var/folders\") (literal \"/dev/null\") (literal \"/dev/tty\") (regex #\"^/dev/fd/\")){network}"
        )
    }

    /// The arguments of `bwrap` before the command's own: the whole disk to read, the same places to write as on macOS.
    fn bwrap(&self, root: &Path) -> Vec<std::ffi::OsString> {
        let mut args: Vec<std::ffi::OsString> =
            ["--die-with-parent", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"].map(Into::into).into();
        let temp = [PathBuf::from("/tmp"), PathBuf::from("/var/tmp"), std::env::temp_dir()];
        for place in temp.iter().chain(&self.writable) {
            // (A cache that is not there yet is left out: it cannot be made inside.)
            args.extend(["--bind-try".into(), place.into(), place.into()]);
        }
        if !self.network {
            args.push("--unshare-net".into());
        }
        args.extend(["--chdir".into(), root.into()]);
        args
    }

    /// Execute literal arguments under the same sandbox as shell commands.
    pub fn program(&self, program: &str, args: &[&str], root: &Path) -> Command {
        #[cfg(windows)]
        if missing().is_none() {
            return windows::command(self, program, args, root);
        }
        let mut command = if cfg!(target_os = "macos") {
            let mut command = Command::new("sandbox-exec");
            command.arg("-p").arg(self.profile());
            command
        } else if missing().is_none() {
            let mut command = Command::new("bwrap");
            command.args(self.bwrap(root));
            command
        } else {
            return crate::process::program(program, args, root);
        };
        command.arg(program).args(args).current_dir(root);
        crate::process::own_scratch(&mut command);
        command
    }

    /// `sh -c command` inside the sandbox, where the system has one.
    pub fn shell(&self, command: &str, root: &Path) -> Command {
        #[cfg(windows)]
        if missing().is_none() {
            return windows::shell(self, command, root);
        }
        self.program("sh", &["-c", command], root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_allows_writes_only_where_named() {
        let s = Sandbox { writable: vec![PathBuf::from("/work/p")], network: false };
        let p = s.profile();
        assert!(
            p.contains("(deny file-write*)") && p.contains("(subpath \"/work/p\")") && p.contains("network-outbound")
        );
        assert!(!Sandbox { network: true, ..s }.profile().contains("network-outbound"));
    }

    /// (Run where `bwrap` works; `KLEENE_TEST_SANDBOX=1` says that it must.)
    #[cfg(target_os = "linux")]
    #[test]
    fn a_sandboxed_command_on_linux_writes_and_connects_only_where_allowed() {
        if let Some(why) = missing() {
            assert!(std::env::var_os("KLEENE_TEST_SANDBOX").is_none(), "{why}");
            return;
        }
        // (Not under the temp folder, which every command may write to.)
        let home = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let (inside, outside) = (home.path().join("inside"), home.path().join("outside"));
        std::fs::create_dir(&inside).unwrap();
        std::fs::create_dir(&outside).unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let command = format!(
            "echo ok > in.txt; echo no > {}/out.txt; (exec 3<>/dev/tcp/127.0.0.1/{port}) && echo connected; pwd",
            outside.display()
        );
        for network in [false, true] {
            let sandbox = Sandbox { writable: vec![inside.clone()], network };
            let out = crate::process::run(
                sandbox.program("bash", &["-c", &command], &inside),
                std::time::Duration::from_secs(10),
                &crate::interrupt::Interrupt::default(),
            )
            .unwrap();
            assert!(out.text.lines().any(|l| l == inside.to_string_lossy()), "{}", out.text);
            assert_eq!(out.text.lines().any(|l| l == "connected"), network, "{}", out.text);
            assert!(inside.join("in.txt").exists() && !outside.join("out.txt").exists(), "{}", out.text);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_sandboxed_command_cannot_write_outside() {
        let tmp = tempfile::tempdir().unwrap();
        let inside = tmp.path().canonicalize().unwrap();
        let s = Sandbox { writable: vec![inside.clone()], network: false };
        let out = crate::process::run(
            s.shell(
                "echo ok > inside.txt && (echo no > /Users/Shared/kleene-sandbox-test 2>/dev/null; echo $?)",
                &inside,
            ),
            std::time::Duration::from_secs(10),
            &crate::interrupt::Interrupt::default(),
        )
        .unwrap();
        assert!(inside.join("inside.txt").exists());
        // Standard output and error arrive through two pipes, in either order.
        assert!(out.text.contains("Operation not permitted") && out.text.lines().any(|l| l == "1"), "{}", out.text);
        assert!(!std::path::Path::new("/Users/Shared/kleene-sandbox-test").exists());
    }
}
