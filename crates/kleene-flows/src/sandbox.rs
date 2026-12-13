//! A sandbox for the commands the model runs: on macOS through
//! `sandbox-exec`, writes only where the sandbox allows (the project, temp
//! and the caches the caller names), the network only when allowed.
//! Elsewhere the command runs as it is, and the session says so.

use std::path::PathBuf;
use std::process::Command;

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

    /// Execute literal arguments under the same sandbox as shell commands.
    pub fn program(&self, program: &str, args: &[&str], root: &std::path::Path) -> Command {
        if cfg!(target_os = "macos") {
            let mut command = Command::new("sandbox-exec");
            command.arg("-p").arg(self.profile()).arg(program).args(args).current_dir(root);
            crate::process::isolate_outputs(&mut command, root);
            command
        } else {
            crate::process::program(program, args, root)
        }
    }

    /// `sh -c command` inside the sandbox, where the system has one.
    pub fn shell(&self, command: &str, root: &std::path::Path) -> Command {
        if cfg!(target_os = "macos") {
            let mut cmd = Command::new("sandbox-exec");
            cmd.arg("-p").arg(self.profile()).arg("sh").arg("-c").arg(command).current_dir(root);
            crate::process::isolate_outputs(&mut cmd, root);
            cmd
        } else {
            crate::process::shell(command, root)
        }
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
