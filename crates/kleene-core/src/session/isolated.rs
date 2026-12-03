//! A child works on a private tree and returns a patch; only its parent publishes it.
use super::{Event, Interrupt, Io, RunResult, Session, Shared, Status, Unit};
use crate::artifacts::snapshot::Snapshot;
use crate::config::Mode;
use crate::events::Answer;
use crate::workspace::{ScratchCopy, Workspace};
use std::time::Duration;

struct ChildIo<'a>(&'a mut dyn Io);
impl Io for ChildIo<'_> {
    fn emit(&mut self, event: Event) {
        if !matches!(event, Event::RunFinished { .. }) {
            self.0.emit(event);
        }
    }
    fn answer(&mut self, id: u64) -> Answer {
        self.0.answer(id)
    }
    fn mode(&mut self) -> Mode {
        self.0.mode()
    }
}
impl Session {
    pub(super) fn isolated_unit(&mut self, unit: &Unit, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        if unit.access == crate::split::Access::Read {
            return self.read_unit(unit, io, interrupt);
        }
        let prepared = (|| -> Result<_, String> {
            let base = Snapshot::capture(&self.config.root).map_err(|e| e.to_string())?;
            if unit.baseline.as_ref().is_some_and(|expected| expected != &base.id) {
                return Err("Branch baseline changed before execution; replan required".into());
            }
            let copy = ScratchCopy::from_snapshot(&base).map_err(|e| e.to_string())?;
            copy.copy_dependencies(&self.config.root).map_err(|e| e.to_string())?;
            // A private Git directory lets read-only review enumerate new files;
            // no worktree, branch or index in the user's repository is modified.
            let initialized = crate::process::run(
                crate::process::program("git", &["init", "-q"], copy.root()),
                Duration::from_secs(15),
                interrupt,
            )
            .map_err(|e| e.to_string())?;
            if !initialized.success() {
                return Err("Could not initialize branch metadata".into());
            }
            std::fs::write(copy.root().join(".git/info/exclude"), ".kleene/\ntarget/\n__pycache__/\n")
                .map_err(|e| e.to_string())?;
            let mut config = self.config.clone();
            config.root = copy.root().into();
            config.sessions_dir = None;
            // A plan unit may not satisfy unrelated whole-task checks alone.
            // Its explicit narrow check is local; the parent retains the full check.
            if unit.flow == "chat" {
                config.check.clone_from(&unit.check);
            }
            config.scratch_dir = Some(copy.root().join(".kleene/candidates"));
            config.memory = crate::memory::MemoryDirs::for_project(&copy.root().join(".kleene/home"), copy.root());
            if let Some(sandbox) = &mut config.sandbox {
                sandbox.writable = vec![copy.root().into()];
            }
            let shared = Shared::from_parts(&config, self.shared.model(), std::sync::Arc::clone(&self.shared.index));
            let mut child = Session::with_shared(config, &shared, Vec::new());
            child.permissions = self.permissions.clone();
            Ok((copy, child))
        })();
        let (copy, mut child) = match prepared {
            Ok(parts) => parts,
            Err(message) => return super::failed(&unit.flow, &message, io),
        };
        let timeout =
            if unit.flow == "review" { self.config.limits.review_branch_timeout } else { Duration::from_secs(600) };
        let bounded = interrupt.with_timeout(timeout);
        let mut result = child.run_primitive(&unit.flow, &unit.task, Some(unit), &mut ChildIo(io), &bounded, None);
        // HTTP deadline rounding can return a timeout just before the shared
        // clock expires. Report the branch limit, not a misleading broken stream.
        if result.status != Status::Done
            && bounded.remaining().is_some_and(|left| left < Duration::from_secs(1))
            && !interrupt.is_raised()
        {
            result.status = Status::Stuck;
            result.reason =
                Some(format!("Branch exceeded its {}-second time allowance; task incomplete", timeout.as_secs()));
        }
        match copy.patch().map_err(|e| e.to_string()).and_then(|patch| {
            patch.require_scope(&unit.files)?;
            Ok(patch)
        }) {
            Ok(patch) => {
                if unit.access == crate::split::Access::Read && !patch.changes.is_empty() {
                    result.status = Status::Stuck;
                    result.reason = Some("Read-only branch changed its input tree".into());
                } else {
                    result.patch = Some(patch);
                }
            }
            Err(message) => {
                result.status = Status::Stuck;
                result.reason = Some(message);
            }
        }
        // Preserve private evidence locally even when the scratch tree is dropped.
        let preserved = (|| -> std::io::Result<()> {
            let evidence = copy.root().join(".kleene/evidence");
            let destination = self.config.root.join(".kleene/branch-evidence").join(&result.run);
            if evidence.exists() {
                archive_evidence(&evidence, &destination)?;
            }
            crate::artifacts::journal::save(&destination.join("base.json"), &copy.base)?;
            crate::artifacts::journal::save(&destination.join("patch.json"), &result.patch)
        })();
        if let Err(e) = preserved {
            result.status = Status::Stuck;
            result.reason = Some(format!("Could not retain branch evidence: {e}"));
        }
        io.emit(Event::RunFinished { result: result.clone() });
        result
    }
}
impl Session {
    /// A unit that only reads (a review of part of a change, a question of
    /// an investigation): it reads the checkout in place, with no copy and
    /// no snapshot, and returns its report. Its flow keeps it read-only.
    fn read_unit(&mut self, unit: &Unit, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        let mut config = self.config.clone();
        if let Some(root) = &unit.root {
            config.root.clone_from(root);
        }
        config.sessions_dir = None;
        let index = if config.root == self.config.root {
            std::sync::Arc::clone(&self.shared.index)
        } else {
            std::sync::Arc::new(crate::code_index::AstIndex::prepare(&config.root))
        };
        let shared = Shared::from_parts(&config, self.shared.model(), index);
        let mut child = Session::with_shared(config, &shared, Vec::new());
        child.permissions = self.permissions.clone();
        let timeout =
            if unit.flow == "review" { self.config.limits.review_branch_timeout } else { Duration::from_secs(600) };
        let bounded = interrupt.with_timeout(timeout);
        let mut result = child.run_primitive(&unit.flow, &unit.task, Some(unit), &mut ChildIo(io), &bounded, None);
        if result.status != Status::Done
            && bounded.remaining().is_some_and(|left| left < Duration::from_secs(1))
            && !interrupt.is_raised()
        {
            result.status = Status::Stuck;
            result.reason =
                Some(format!("Branch exceeded its {}-second time allowance; task incomplete", timeout.as_secs()));
        }
        io.emit(Event::RunFinished { result: result.clone() });
        result
    }
}

fn archive_evidence(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for file in std::fs::read_dir(from)? {
        let file = file?;
        if file.file_type()?.is_file() {
            std::fs::copy(file.path(), to.join(file.file_name()))?;
        }
    }
    Ok(())
}
