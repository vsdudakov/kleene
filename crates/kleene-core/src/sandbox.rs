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
        let sandbox = Sandbox { writable: Vec::new(), network: false, readable: None };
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
    /// `None`: a command reads the whole disk. Else it is closed: it reads the system's programs and libraries, the
    /// directories it may write under and these alone, and of the temp folder only kleene's own; on Linux it sees no
    /// process but its own (so no other's environment in `/proc`). For a server that runs kleene for others.
    pub readable: Option<Vec<PathBuf>>,
}

/// What a closed sandbox reads of the system on Linux: programs, libraries and `/etc`.
const LINUX_SYSTEM: [&str; 8] = ["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc"];
/// Where a system keeps the resolver's settings `/etc/resolv.conf` is a link to.
const LINUX_RESOLVERS: [&str; 3] = ["/run/systemd/resolve", "/run/NetworkManager", "/run/resolvconf"];
/// Folders of sockets through which a program asks a service of the system to act for it, outside any sandbox:
/// each person's session (its D-Bus, its systemd), and the system's D-Bus.
const LINUX_SERVICES: [&str; 2] = ["/run/user", "/run/dbus"];
/// Sockets of services that run what they are asked as root.
const LINUX_SOCKETS: [&str; 3] = ["/run/docker.sock", "/run/containerd/containerd.sock", "/run/podman/podman.sock"];
/// What a closed sandbox reads of the system on macOS: programs, libraries, the developer tools and `/etc`.
const MACOS_SYSTEM: [&str; 11] = [
    "/System",
    "/usr",
    "/bin",
    "/sbin",
    "/Library",
    "/Applications/Xcode.app",
    "/opt/homebrew",
    "/private/etc",
    "/private/var/db",
    "/private/var/select",
    "/dev",
];

impl Sandbox {
    /// The `sandbox-exec` profile.
    pub fn profile(&self) -> String {
        let quote = |p: &Path| p.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
        let subpaths = |paths: &mut dyn Iterator<Item = &Path>| {
            paths.fold(String::new(), |mut all, p| {
                all.push_str(&format!(" (subpath \"{}\")", quote(p)));
                all
            })
        };
        let network = if self.network { "" } else { "(deny network-outbound (remote ip))" };
        let devices = "(literal \"/dev/null\") (literal \"/dev/tty\") (regex #\"^/dev/fd/\")";
        let Some(readable) = &self.readable else {
            let writable = subpaths(&mut self.writable.iter().map(PathBuf::as_path));
            return format!(
                "(version 1)(allow default)(deny file-write*)(allow file-write*{writable} (subpath \"/private/tmp\") (subpath \"/private/var/folders\") {devices}){network}"
            );
        };
        // (Closed: of the temp folders only kleene's own, which is under one of them.)
        let scratch = crate::process::scratch().map(|p| p.canonicalize().unwrap_or(p));
        let writable = subpaths(&mut self.writable.iter().map(PathBuf::as_path).chain(scratch.as_deref()));
        let system = subpaths(&mut MACOS_SYSTEM.iter().map(Path::new));
        let read = subpaths(&mut readable.iter().map(PathBuf::as_path));
        // (`/` itself, not what is under it: no program starts without reading it.)
        format!(
            "(version 1)(allow default)(deny file-read* file-write*)(allow file-read-metadata)(allow file-read* (literal \"/\"){system}{read}{writable} {devices})(allow file-write*{writable} {devices}){network}"
        )
    }

    /// The arguments of `bwrap` before the command's own: the whole disk to read, the same places to write as on macOS;
    /// closed, the system, the places to write and those named to read, in namespaces of their own.
    fn bwrap(&self, root: &Path) -> Vec<std::ffi::OsString> {
        let mut args: Vec<std::ffi::OsString> = vec!["--die-with-parent".into()];
        let temp: Vec<PathBuf> = if let Some(readable) = &self.readable {
            args.extend(["--unshare-pid", "--unshare-ipc", "--unshare-uts", "--new-session"].map(Into::into));
            for place in LINUX_SYSTEM.iter().map(PathBuf::from).chain(readable.iter().cloned()) {
                args.extend(["--ro-bind-try".into(), place.clone().into(), place.into()]);
            }
            args.extend(["--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/var/tmp"].map(Into::into));
            // (Where `/etc/resolv.conf` leads on many systems: without it no name is found on the network allowed.)
            if self.network {
                for place in LINUX_RESOLVERS {
                    args.extend(["--ro-bind-try", place, place].map(Into::into));
                }
            }
            crate::process::scratch().into_iter().collect()
        } else {
            args.extend(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"].map(Into::into));
            // (A socket is answered though the disk is read-only: through the person's session bus a command
            // asks systemd to start a program outside the sandbox, through Docker's a container with the disk in
            // it. The folders are emptied and the sockets covered, where they are there.)
            for folder in LINUX_SERVICES.iter().filter(|folder| Path::new(folder).is_dir()) {
                args.extend(["--tmpfs", folder].map(Into::into));
            }
            for socket in LINUX_SOCKETS.iter().filter(|socket| Path::new(socket).exists()) {
                args.extend(["--ro-bind", "/dev/null", socket].map(Into::into));
            }
            vec![PathBuf::from("/tmp"), PathBuf::from("/var/tmp"), std::env::temp_dir()]
        };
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
        let s = Sandbox { writable: vec![PathBuf::from("/work/p")], network: false, readable: None };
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
            let sandbox = Sandbox { writable: vec![inside.clone()], network, readable: None };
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

    /// Closed, a command reads the system, where it writes and what is named alone, and sees no other process.
    /// (Run where `bwrap` works; `KLEENE_TEST_SANDBOX=1` says that it must.)
    #[cfg(target_os = "linux")]
    #[test]
    fn a_closed_sandbox_on_linux_reads_only_what_it_is_given_and_sees_no_other_process() {
        if let Some(why) = missing() {
            assert!(std::env::var_os("KLEENE_TEST_SANDBOX").is_none(), "{why}");
            return;
        }
        let home = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let [inside, named, secret] = ["inside", "named", "secret"].map(|d| home.path().join(d));
        for dir in [&inside, &named, &secret] {
            std::fs::create_dir(dir).unwrap();
            std::fs::write(dir.join("file"), "seen").unwrap();
        }
        let sandbox = Sandbox { writable: vec![inside.clone()], network: false, readable: Some(vec![named.clone()]) };
        let command = format!(
            "cat file {}/file {}/file 2>/dev/null; echo; ls /proc | grep -c '^[0-9]'; echo $$ > /tmp/mine; ls /tmp",
            named.display(),
            secret.display()
        );
        let out = crate::process::run(
            sandbox.program("bash", &["-c", &command], &inside),
            std::time::Duration::from_secs(10),
            &crate::interrupt::Interrupt::default(),
        )
        .unwrap();
        let lines: Vec<&str> = out.text.lines().collect();
        assert_eq!(lines[0], "seenseen", "its own and the named, not the secret: {}", out.text);
        assert!(lines[1].parse::<u32>().is_ok_and(|n| n < 10), "its own processes alone: {}", out.text);
        let scratch = crate::process::scratch().unwrap();
        let mut temp: Vec<&str> = lines[2..].to_vec();
        temp.sort_unstable();
        let own = scratch.file_name().unwrap().to_string_lossy();
        assert_eq!(temp, [own.as_ref(), "mine"], "a /tmp of its own, kleene's scratch in it: {}", out.text);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_sandboxed_command_cannot_write_outside() {
        let tmp = tempfile::tempdir().unwrap();
        let inside = tmp.path().canonicalize().unwrap();
        let s = Sandbox { writable: vec![inside.clone()], network: false, readable: None };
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

    /// Closed, a command reads the system, where it writes and what is named alone: git still runs.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_closed_sandbox_on_macos_reads_only_what_it_is_given() {
        // (Not under the temp folder, which kleene's own scratch is in.)
        let home = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let home = home.path().canonicalize().unwrap();
        let [inside, named, secret] = ["inside", "named", "secret"].map(|d| home.join(d));
        for dir in [&inside, &named, &secret] {
            std::fs::create_dir(dir).unwrap();
            std::fs::write(dir.join("file"), "seen").unwrap();
        }
        let sandbox = Sandbox { writable: vec![inside.clone()], network: false, readable: Some(vec![named.clone()]) };
        let command = format!(
            "cat file {}/file {}/file 2>/dev/null; echo; git init -q . && echo git; echo ok > made && cat made",
            named.display(),
            secret.display()
        );
        // (Git stops at a settings file it may not read: its home is one it may.)
        let mut shell = sandbox.shell(&command, &inside);
        shell.env("HOME", &inside);
        let out =
            crate::process::run(shell, std::time::Duration::from_secs(20), &crate::interrupt::Interrupt::default())
                .unwrap();
        let lines: Vec<&str> = out.text.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(lines, ["seenseen", "git", "ok"], "its own and the named, not the secret: {}", out.text);
    }
}
