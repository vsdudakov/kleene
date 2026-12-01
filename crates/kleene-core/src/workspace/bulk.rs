//! Deterministic literal edits grounded in snapshot-bound audit/review findings.
use super::{Patch, ScratchCopy, Workspace, foreach};
use crate::Interrupt;
use crate::artifacts::{findings::Findings, snapshot::Snapshot};
use std::collections::BTreeMap;

/// Prepare independent patches; caller serially authorizes/publishes them and
/// verifies the combined result. A branch pass is never a parent pass.
pub fn prepare(
    base: &Snapshot,
    findings: &Findings,
    from: &str,
    to: &str,
    workers: usize,
    interrupt: &Interrupt,
    check: impl Fn(&ScratchCopy) -> Result<(), String> + Sync,
) -> Result<Vec<Patch>, String> {
    if findings.snapshot != base.id || from.is_empty() || from.contains('\n') || to.contains('\n') {
        return Err("Stale findings or empty replacement".into());
    }
    let mut files: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for finding in &findings.entries {
        let p = &finding.proposal;
        let source = base.files.get(&p.path).ok_or("Missing finding input")?;
        let text = std::str::from_utf8(&source.bytes).map_err(|e| e.to_string())?;
        if p.line == 0
            || text.lines().nth(p.line - 1) != Some(finding.source.as_str())
            || !finding.source.contains(from)
        {
            return Err(format!("Finding is not an unambiguous replacement: {}:{}", p.path, p.line));
        }
        files.entry(p.path.clone()).or_default().push(p.line);
    }
    let items: Vec<_> = files.into_iter().collect();
    foreach::for_each(&items, workers, interrupt, |(path, lines)| {
        let copy = ScratchCopy::from_snapshot(base).map_err(|e| e.to_string())?;
        let source = std::str::from_utf8(&base.files[path].bytes).map_err(|e| e.to_string())?;
        let updated: String = source
            .split_inclusive('\n')
            .enumerate()
            .map(|(index, line)| if lines.contains(&(index + 1)) { line.replace(from, to) } else { line.into() })
            .collect();
        std::fs::write(copy.root().join(path), updated).map_err(|e| e.to_string())?;
        check(&copy)?;
        copy.patch().map_err(|e| e.to_string())
    })
    .into_iter()
    .map(|r| r.map_err(|e| e.to_string()))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::findings::{Finding, ProposedFinding, Severity};
    #[test]
    fn two_checked_branches_merge_in_order_and_a_failed_branch_prevents_publication() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["a.py", "b.py"] {
            std::fs::write(dir.path().join(file), "old()\n").unwrap();
        }
        let base = Snapshot::capture(dir.path()).unwrap();
        let findings = Findings {
            snapshot: base.id.clone(),
            entries: ["a.py", "b.py"]
                .into_iter()
                .map(|file| Finding {
                    proposal: ProposedFinding {
                        path: file.into(),
                        line: 1,
                        severity: Severity::Bug,
                        message: "rename".into(),
                    },
                    source: "old()".into(),
                })
                .collect(),
        };
        let patches = prepare(&base, &findings, "old", "new", 2, &Interrupt::default(), |_| Ok(())).unwrap();
        assert_eq!(patches.len(), 2);
        assert_eq!(Snapshot::capture(dir.path()).unwrap(), base);
        assert!(
            prepare(&base, &findings, "old", "new", 2, &Interrupt::default(), |_| Err("check failed".into())).is_err()
        );
        for patch in patches {
            patch.apply(&super::super::ProjectTree(dir.path().into())).unwrap();
        }
        assert_eq!(std::fs::read_to_string(dir.path().join("a.py")).unwrap(), "new()\n");
        assert_eq!(std::fs::read_to_string(dir.path().join("b.py")).unwrap(), "new()\n");
    }
}
