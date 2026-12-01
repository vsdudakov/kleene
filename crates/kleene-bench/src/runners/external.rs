//! Claude Code and Codex, when their CLI is installed and the person allows
//! external agents (`KLEENE_BENCH_EXTERNAL=1`): they use the person's own
//! account, which the bench never signs in or spends without being told.

use super::{AgentRun, Runner, prompt};
use crate::suite::Task;
use std::path::Path;
use std::time::Duration;

pub struct External {
    name: &'static str,
    program: &'static str,
    args: &'static [&'static str],
}

impl External {
    pub fn claude() -> External {
        External { name: "claude", program: "claude", args: &["-p", "--permission-mode", "acceptEdits"] }
    }

    pub fn codex() -> External {
        External { name: "codex", program: "codex", args: &["exec", "--full-auto"] }
    }
}

impl Runner for External {
    fn name(&self) -> String {
        self.name.into()
    }

    fn available(&self) -> Result<(), String> {
        if std::env::var("KLEENE_BENCH_EXTERNAL").as_deref() != Ok("1") {
            return Err(format!("{} uses your own account: set KLEENE_BENCH_EXTERNAL=1 to allow it", self.name));
        }
        let found = kleene_core::process::run(
            kleene_core::process::program(self.program, &["--version"], Path::new(".")),
            Duration::from_secs(20),
            &kleene_core::Interrupt::default(),
        );
        if found.is_ok_and(|o| o.success()) { Ok(()) } else { Err(format!("{} is not installed", self.program)) }
    }

    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun {
        let text = prompt(task);
        let mut args: Vec<&str> = self.args.to_vec();
        args.push(&text);
        match kleene_core::process::run(
            kleene_core::process::program(self.program, &args, dir),
            timeout,
            &kleene_core::Interrupt::default(),
        ) {
            Ok(out) => AgentRun {
                answer: out.text.clone(),
                gave_up: !out.success(),
                timed_out: out.ended == kleene_core::process::Ended::TimedOut,
                ..AgentRun::default()
            },
            Err(e) => AgentRun { crash: Some(e.to_string()), ..AgentRun::default() },
        }
    }
}
