//! Literal bulk changes use private branches and the same publication gate as edits.
use super::{BTreeMap, Duration, Error, Host, Receipt, Snapshot, TaskSpec, journal};
use crate::artifacts::findings::{Finding, Findings, ProposedFinding, Severity};
use crate::workspace::{Patch, ProjectTree, Workspace};

impl Host<'_> {
    pub(super) fn bulk(&mut self, task: &TaskSpec, receipt: &Receipt) -> Result<bool, Error> {
        let rule =
            task.replacement.as_ref().ok_or_else(|| Error("needs_input: provide a literal replacement".into()))?;
        if task.files.is_empty() || rule.from.is_empty() || rule.from == rule.to {
            return Err(Error("needs_input: name the files and distinct replacement strings".into()));
        }
        let base = Snapshot::capture(&self.session.config.root).map_err(|e| Error(e.to_string()))?;
        let mut findings = Findings { snapshot: base.id.clone(), entries: Vec::new() };
        for path in &task.files {
            if !task.requirement.contains(path) {
                return Err(Error(format!("Bulk scope was not explicitly requested: {path}")));
            }
            if crate::workspace::paths::is_protected(path, &self.session.config.protect)
                || receipt.required.iter().any(|s| s.pins.contains_key(path))
                || crate::workspace::paths::PROTECTED_TESTS.iter().any(|g| crate::workspace::paths::glob_match(g, path))
            {
                return Err(Error(format!("Bulk edit cannot change protected check input {path}")));
            }
            let source = base.files.get(path).ok_or_else(|| Error(format!("Missing bulk input {path}")))?;
            let text = std::str::from_utf8(&source.bytes).map_err(|e| Error(e.to_string()))?;
            for (line, source) in text.lines().enumerate().filter(|(_, line)| line.contains(&rule.from)) {
                findings.entries.push(Finding {
                    proposal: ProposedFinding {
                        path: path.clone(),
                        line: line + 1,
                        severity: Severity::Suggestion,
                        message: format!("Literal replacement: {:?} -> {:?}", rule.from, rule.to),
                    },
                    source: source.into(),
                });
            }
        }
        if findings.entries.is_empty() {
            return Err(Error("No occurrences found in the requested scope".into()));
        }
        let config = &self.session.config;
        let patches = crate::workspace::bulk::prepare(
            &base,
            &findings,
            &rule.from,
            &rule.to,
            config.split.write_branches.max(1),
            self.interrupt,
            |copy| {
                copy.copy_dependencies(&config.root).map_err(|e| e.to_string())?;
                let patch = copy.patch().map_err(|e| e.to_string())?;
                for path in patch.changes.keys() {
                    let command =
                        config.languages.for_path(path).and_then(|l| l.diagnostics(copy.root(), path, &|_| false));
                    if let Some(command) = command {
                        let mut sandbox = config.sandbox.clone();
                        if let Some(s) = &mut sandbox {
                            s.writable = vec![copy.root().into()];
                        }
                        let cmd = sandbox.as_ref().map_or_else(
                            || crate::process::shell(&command, copy.root()),
                            |s| s.shell(&command, copy.root()),
                        );
                        let output = crate::process::run(cmd, config.limits.check_timeout, self.interrupt)
                            .map_err(|e| e.to_string())?;
                        if !output.success() {
                            return Err(format!("Branch check failed for {path}: {}", output.text));
                        }
                    }
                }
                Ok(())
            },
        )
        .map_err(Error)?;
        let mut combined = Patch { base: base.id.clone(), changes: BTreeMap::new() };
        for patch in patches {
            patch.require_scope(&task.files).map_err(Error)?;
            for (path, change) in patch.changes {
                if combined.changes.insert(path.clone(), change).is_some() {
                    return Err(Error(format!("Overlapping bulk branches at {path}")));
                }
            }
        }
        let spec = self.session.tools.find("write").cloned().ok_or_else(|| Error("No publication tool".into()))?;
        let mut id = 910_000;
        let mut waited = Duration::ZERO;
        let mut access = super::super::LeaseKeeper {
            leases: self.session.shared.leases.clone(),
            holder: self.session.holder,
            scope: crate::leases::Scope::Files(task.files.clone()),
            held: None,
        };
        for (path, change) in &combined.changes {
            let mut gate = crate::engine::io::Asker {
                io: self.io,
                permissions: &mut self.session.permissions,
                next_id: &mut id,
                waited: &mut waited,
                read_only: false,
                scope: Some(&task.files),
                access: &mut access,
                interrupt: self.interrupt,
                root: &self.session.config.root,
                log: &mut |_| {},
            };
            let args = serde_json::json!({"path":path,"content": change.after.as_ref()
                .map(|e| String::from_utf8_lossy(&e.bytes).into_owned()).unwrap_or_default()});
            if !matches!(
                crate::tools::Gate::admit(&mut gate, &spec, &format!("Bulk edit {path}"), &args),
                crate::tools::Admission::Allow
            ) {
                return Err(Error(format!("Publication denied for {path}")));
            }
        }
        // No write occurs until every branch and every permission is accepted.
        if Snapshot::capture(&self.session.config.root).map_err(|e| Error(e.to_string()))?.id != base.id {
            return Err(Error("Bulk baseline changed; replan required".into()));
        }
        journal::save(
            &self.session.config.root.join(".kleene/tasks").join(format!("{}.bulk.json", self.result.run)),
            &combined,
        )
        .map_err(|e| Error(e.to_string()))?;
        combined.apply(&ProjectTree(self.session.config.root.clone())).map_err(|e| Error(e.to_string()))?;
        Ok(true)
    }
}
