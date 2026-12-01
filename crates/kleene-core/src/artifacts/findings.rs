//! Model finding proposals and their harness-checked code citations.
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Bug,
    Risk,
    Suggestion,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposedFinding {
    pub path: String,
    pub line: usize,
    pub severity: Severity,
    pub message: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub findings: Vec<ProposedFinding>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Finding {
    pub proposal: ProposedFinding,
    /// The cited source line observed by the harness, not supplied by the model.
    pub source: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Findings {
    pub snapshot: String,
    pub entries: Vec<Finding>,
}
impl Findings {
    pub fn accept(root: &Path, shown: &[String], proposal: Proposal) -> Result<Self, String> {
        let snapshot = super::snapshot::Snapshot::capture(root).map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        for mut p in proposal.findings {
            let (path, _) = crate::workspace::paths::contained(root, &p.path)?;
            p.path = path;
            if !shown.contains(&p.path) || p.line == 0 || p.message.trim().is_empty() {
                return Err("Every finding needs a shown file, a positive line and an explanation".into());
            }
            let file = snapshot.files.get(&p.path).ok_or("Cited file is absent from the snapshot")?;
            let source = std::str::from_utf8(&file.bytes)
                .map_err(|_| "Cited file is not text")?
                .lines()
                .nth(p.line - 1)
                .ok_or("Cited line does not exist")?
                .to_string();
            entries.push(Finding { proposal: p, source });
        }
        Ok(Self { snapshot: snapshot.id, entries })
    }
    pub fn bugs(&self) -> impl Iterator<Item = &Finding> {
        self.entries.iter().filter(|f| f.proposal.severity == Severity::Bug)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acceptance_requires_an_observed_file_and_existing_line() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.py"), "return False\n").unwrap();
        let proposal = |line| Proposal {
            findings: vec![ProposedFinding {
                path: "a.py".into(),
                line,
                severity: Severity::Bug,
                message: "Wrong return value".into(),
            }],
        };
        assert!(Findings::accept(dir.path(), &[], proposal(1)).is_err());
        assert!(Findings::accept(dir.path(), &["a.py".into()], proposal(2)).is_err());
        let accepted = Findings::accept(dir.path(), &["a.py".into()], proposal(1)).unwrap();
        assert_eq!(accepted.entries[0].source, "return False");
        assert_eq!(accepted.bugs().count(), 1);
    }
}
