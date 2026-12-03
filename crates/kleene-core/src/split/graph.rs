//! Bounded code evidence and validation shared by flow planners. The model
//! proposes semantic goals; only this module grants scopes and independence.
use super::{Access, Unit, groups};
use crate::{
    code_index::CodeIndex,
    project::{diff, gather},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Debug, Serialize)]
pub struct Node {
    pub path: String,
    pub symbols: Vec<String>,
    pub context_chars: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub symbol: String,
    pub provenance: String,
    pub ambiguous: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub unresolved: BTreeSet<String>,
}

/// Units one plan may hold: a change repeated over many files runs as many
/// agents (the local server serves 24 streams).
const MOST_UNITS: usize = 12;

impl Graph {
    pub fn build(root: &Path, paths: &[String], changes: &[diff::FileDiff], index: &dyn CodeIndex) -> Self {
        let mut graph = Self::default();
        let mut cache = BTreeMap::new();
        for path in paths {
            let source = std::fs::read_to_string(root.join(path)).unwrap_or_default();
            let outline = index.outline(path);
            let changed = changes.iter().find(|f| &f.path == path);
            let symbols = diff::outline_symbols(&outline);
            let touched = changed.map_or_else(|| symbols.clone(), |f| diff::changed(&symbols, &f.hunks));
            // Whole source size is only a cost estimate; model planning sees
            // bounded symbol names and diffs, not every file in the repository.
            graph.nodes.push(Node {
                path: path.clone(),
                symbols: touched.into_iter().take(24).map(|s| s.name).collect(),
                context_chars: source.len().min(12_000),
            });
            let names = changed
                .map_or_else(|| gather::called_names(&source), |f| diff::called_in_added(std::slice::from_ref(f)));
            for name in names.into_iter().take(24) {
                if !cache.contains_key(&name) && cache.len() >= 96 {
                    graph.unresolved.insert(name);
                    continue;
                }
                let hits = cache.entry(name.clone()).or_insert_with(|| index.symbol(&name));
                if hits.is_empty() || hits.len() > 1 {
                    graph.unresolved.insert(name.clone());
                }
                for hit in hits.iter().take(8).filter(|h| h.path != *path) {
                    if crate::workspace::paths::contained(root, &hit.path).is_ok() {
                        graph.edges.push(Edge {
                            from: path.clone(),
                            to: hit.path.clone(),
                            symbol: name.clone(),
                            provenance: "call spelling resolved by code index".into(),
                            ambiguous: hits.len() > 1,
                        });
                    }
                }
            }
        }
        graph
    }

    /// Review dependencies include imports and callers, not just changed callees.
    /// Ambiguous spellings remain visible evidence, never a proven call edge.
    pub fn review(
        root: &Path,
        paths: &[String],
        changes: &[diff::FileDiff],
        index: &dyn CodeIndex,
        languages: &crate::languages::Registry,
    ) -> Self {
        let mut graph = Self::build(root, paths, changes, index);
        let mut pending = paths.to_vec();
        let mut visited = BTreeSet::new();
        while let Some(path) = pending.pop() {
            if !visited.insert(path.clone()) {
                continue;
            }
            let Ok((_, full)) = crate::workspace::paths::contained(root, &path) else { continue };
            let Ok(source) = std::fs::read_to_string(full) else { continue };
            for dependency in crate::languages::imports::imports_with(languages, root, &path, &source) {
                graph.edges.push(Edge {
                    from: path.clone(),
                    to: dependency.clone(),
                    symbol: String::new(),
                    provenance: "local import".into(),
                    ambiguous: false,
                });
                pending.push(dependency);
            }
        }
        for node in &graph.nodes {
            for name in &node.symbols {
                for hit in index.usages(name) {
                    if hit.path != node.path && crate::workspace::paths::contained(root, &hit.path).is_ok() {
                        graph.edges.push(Edge {
                            from: hit.path,
                            to: node.path.clone(),
                            symbol: name.clone(),
                            provenance: "indexed reference (verify binding)".into(),
                            ambiguous: true,
                        });
                    }
                }
            }
        }
        graph
    }

    pub fn review_context(&self, files: &[String]) -> BTreeSet<String> {
        let mut found: BTreeSet<String> = files.iter().cloned().collect();
        // Include direct callers as context, then follow outgoing dependency edges.
        found.extend(self.edges.iter().filter(|e| files.contains(&e.to)).map(|e| e.from.clone()));
        loop {
            let next: BTreeSet<_> =
                self.edges.iter().filter(|e| found.contains(&e.from)).map(|e| e.to.clone()).collect();
            let before = found.len();
            found.extend(next);
            if found.len() == before {
                return found;
            }
        }
    }

    pub fn context(&self, files: &[String]) -> BTreeSet<String> {
        files
            .iter()
            .cloned()
            .chain(
                self.edges
                    .iter()
                    .filter(|e| files.contains(&e.from) || files.contains(&e.to))
                    .filter(|e| !e.ambiguous || self.nodes.iter().any(|n| n.path == e.to))
                    .flat_map(|e| [e.from.clone(), e.to.clone()]),
            )
            .collect()
    }

    /// Read branches may overlap. Writers where one changes what the other
    /// depends on, or with declared dependencies, are combined, so none
    /// consumes a stale sibling.
    pub fn validate(
        &self,
        proposals: &[Proposal],
        access: Access,
        flow: &str,
        required: &[String],
    ) -> Result<Vec<Unit>, String> {
        if proposals.is_empty() || proposals.len() > MOST_UNITS {
            return Err(format!("plan must contain one to {MOST_UNITS} units"));
        }
        let known: BTreeSet<_> = self.nodes.iter().map(|n| n.path.as_str()).collect();
        let mut covered = BTreeSet::new();
        for (i, p) in proposals.iter().enumerate() {
            if p.goal.trim().is_empty() || p.goal.len() > 800 || p.files.is_empty() {
                return Err("each unit needs a bounded goal and explicit files".into());
            }
            for path in &p.files {
                if !known.contains(path.as_str()) {
                    return Err(format!("plan named a file outside its input: {path}"));
                }
                covered.insert(path.as_str());
            }
            if p.depends_on.iter().any(|d| *d >= proposals.len() || *d == i) {
                return Err("invalid unit dependency".into());
            }
        }
        if required.iter().any(|p| !covered.contains(p.as_str())) {
            return Err("plan omitted input files".into());
        }
        let contexts: Vec<_> = proposals.iter().map(|p| self.context(&p.files)).collect();
        // Writers are combined when one changes a file the other depends on
        // (or writes the same file): then one would read the other's stale
        // state. Shared third-party context (a common module both only use)
        // does not join them; overlapping patches and the whole-task check
        // after the merge are the guard against what the graph misses.
        let writes = |i: usize| proposals[i].files.iter().cloned().collect::<BTreeSet<_>>();
        // Readers never wait on each other: each reads the source itself and
        // the parent reconciles their reports, so `depends_on` joins writers only.
        let joined = groups(proposals.len(), |a, b| {
            access == Access::Write
                && (proposals[a].depends_on.contains(&b)
                    || proposals[b].depends_on.contains(&a)
                    || !contexts[a].is_disjoint(&writes(b))
                    || !contexts[b].is_disjoint(&writes(a)))
        });
        Ok(joined
            .into_iter()
            .map(|g| {
                let files: Vec<_> = g
                    .iter()
                    .flat_map(|i| proposals[*i].files.iter().cloned())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let goal = g.iter().map(|i| proposals[*i].goal.as_str()).collect::<Vec<_>>().join("; ");
                Unit {
                    name: goal.chars().take(80).collect(),
                    flow: flow.into(),
                    task: goal,
                    read_files: self.context(&files).into_iter().collect(),
                    files,
                    access,
                    ..Unit::default()
                }
            })
            .collect())
    }
}

#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub goal: String,
    pub files: Vec<String>,
    /// Zero-based unit indices. Dependent units are combined before execution.
    #[serde(default)]
    pub depends_on: Vec<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub units: Vec<Proposal>,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn graph() -> Graph {
        Graph {
            nodes: ["a", "b", "common"].map(|p| Node { path: p.into(), symbols: vec![], context_chars: 100 }).into(),
            edges: ["a", "b"]
                .map(|p| Edge {
                    from: p.into(),
                    to: "common".into(),
                    symbol: "helper".into(),
                    provenance: "test".into(),
                    ambiguous: false,
                })
                .into(),
            unresolved: BTreeSet::new(),
        }
    }
    fn proposals() -> Vec<Proposal> {
        ["a", "b"].map(|p| Proposal { goal: format!("Check {p}"), files: vec![p.into()], depends_on: vec![] }).into()
    }
    #[test]
    fn review_context_follows_dependencies_and_callers_without_cycling() {
        let mut g = graph();
        g.edges.extend([("caller", "a"), ("common", "contract"), ("contract", "common")].map(|(from, to)| Edge {
            from: from.into(),
            to: to.into(),
            symbol: String::new(),
            provenance: "fixture".into(),
            ambiguous: false,
        }));
        let context = g.review_context(&["a".into()]);
        assert_eq!(context, ["a", "caller", "common", "contract"].into_iter().map(String::from).collect());
        assert!(!context.contains("b"), "a sibling consumer is not a dependency");
    }

    #[test]
    fn writers_that_only_share_a_common_module_stay_parallel() {
        let g = graph();
        let p = proposals();
        let read = g.validate(&p, Access::Read, "review", &[]).unwrap();
        assert_eq!(read.len(), 2);
        assert!(read.iter().all(|u| u.read_files.contains(&"common".into())));
        assert_eq!(g.validate(&p, Access::Write, "work", &[]).unwrap().len(), 2);
        let mut p = p;
        p[1].files = vec!["common".into()];
        assert_eq!(
            g.validate(&p, Access::Write, "work", &[]).unwrap().len(),
            1,
            "changing what the other uses joins them"
        );
    }
    #[test]
    fn missing_edges_cycles_overlaps_and_invalid_scopes_are_conservative() {
        let mut g = graph();
        g.edges.clear();
        let mut p = proposals();
        assert_eq!(g.validate(&p, Access::Write, "work", &[]).unwrap().len(), 2);
        g.unresolved.insert("dynamic".into());
        assert_eq!(
            g.validate(&p, Access::Write, "work", &[]).unwrap().len(),
            2,
            "an unresolved name alone joins nothing"
        );
        g.unresolved.clear();
        p[0].depends_on = vec![1];
        p[1].depends_on = vec![0];
        assert_eq!(g.validate(&p, Access::Read, "explore", &[]).unwrap().len(), 2, "readers never wait on each other");
        assert_eq!(g.validate(&p, Access::Write, "work", &[]).unwrap().len(), 1);
        p = proposals();
        p[1].files = p[0].files.clone();
        assert_eq!(g.validate(&p, Access::Write, "work", &[]).unwrap().len(), 1);
        assert!(g.validate(&p, Access::Read, "review", &["b".into()]).is_err());
        p[0].files = vec!["../outside".into()];
        assert!(g.validate(&p, Access::Read, "review", &[]).is_err());
    }
}
