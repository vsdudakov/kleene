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

    /// Read branches may overlap. Writers with shared context, declared
    /// dependencies, or cycles are combined, so none consumes a stale sibling.
    /// Missing symbol resolution prevents a claim of independent writers.
    pub fn validate(
        &self,
        proposals: &[Proposal],
        access: Access,
        flow: &str,
        required: &[String],
    ) -> Result<Vec<Unit>, String> {
        if proposals.is_empty() || proposals.len() > 4 {
            return Err("plan must contain one to four units".into());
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
        let joined = groups(proposals.len(), |a, b| {
            proposals[a].depends_on.contains(&b)
                || proposals[b].depends_on.contains(&a)
                || (access == Access::Write && (!self.unresolved.is_empty() || !contexts[a].is_disjoint(&contexts[b])))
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

/// Atomic review portions: hunks touching the same function stay together.
/// This refines an accepted semantic goal without inventing or losing changes.
pub fn review_parts(root: &Path, input: &[diff::FileDiff], index: &dyn CodeIndex) -> Vec<(Vec<diff::FileDiff>, usize)> {
    let mut parts = Vec::new();
    for file in input {
        let symbols = diff::outline_symbols(&index.outline(&file.path));
        let touched: Vec<_> = file.hunks.iter().map(|h| diff::changed(&symbols, std::slice::from_ref(h))).collect();
        let sets =
            groups(file.hunks.len(), |a, b| symbols.is_empty() || touched[a].iter().any(|x| touched[b].contains(x)));
        let source = std::fs::read_to_string(root.join(&file.path)).unwrap_or_default();
        let lines: Vec<_> = source.lines().collect();
        for group in sets {
            let hunks = group.iter().map(|i| file.hunks[*i].clone()).collect::<Vec<_>>();
            let mut definitions = BTreeSet::new();
            let cost = hunks.iter().map(|h| h.text.len()).sum::<usize>()
                + group
                    .iter()
                    .flat_map(|i| touched[*i].iter())
                    .filter(|s| definitions.insert(s.line))
                    .map(|s| {
                        crate::project::context::definition_span(&lines, s.line)
                            .map_or(0, |(a, b)| lines[a..b].iter().map(|l| l.len() + 1).sum::<usize>().min(8_000))
                    })
                    .sum::<usize>();
            parts.push((vec![diff::FileDiff { path: file.path.clone(), header: file.header.clone(), hunks }], cost));
        }
    }
    parts
}

/// Changed definitions matching calls in this part. These are read-only
/// context candidates, not proof of a resolved call: unchanged same-named
/// methods elsewhere must not hide a changed contract at the review boundary.
pub fn review_dependencies(
    input: &[diff::FileDiff],
    all: &[diff::FileDiff],
    index: &dyn CodeIndex,
) -> Vec<diff::FileDiff> {
    let names = diff::called_in_added(input);
    let mut kept = Vec::new();
    for file in all {
        let symbols = diff::outline_symbols(&index.outline(&file.path));
        let hunks: Vec<_> = file
            .hunks
            .iter()
            .filter(|hunk| {
                !input.iter().any(|own| own.path == file.path && own.hunks.contains(hunk))
                    && diff::changed(&symbols, std::slice::from_ref(*hunk)).iter().any(|s| names.contains(&s.name))
            })
            .cloned()
            .collect();
        if !hunks.is_empty() {
            kept.push(diff::FileDiff { path: file.path.clone(), header: file.header.clone(), hunks });
        }
    }
    kept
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
    struct Functions;
    impl CodeIndex for Functions {
        fn symbol(&self, _: &str) -> Vec<crate::code_index::Hit> {
            vec![]
        }
        fn usages(&self, _: &str) -> Vec<crate::code_index::Hit> {
            vec![]
        }
        fn implementations(&self, _: &str) -> Vec<crate::code_index::Hit> {
            vec![]
        }
        fn search(&self, _: &str) -> Vec<crate::code_index::Hit> {
            vec![]
        }
        fn outline(&self, _: &str) -> Vec<String> {
            vec![":1 a [function]".into(), ":10 b [function]".into()]
        }
    }
    #[test]
    fn function_partitions_preserve_every_original_hunk_and_keep_shared_functions_together() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.rs"), "fn a() {\n one();\n two();\n}\n\n\n\n\n\nfn b() {\n three();\n}\n")
            .unwrap();
        let input = diff::parse(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -2 +2 @@\n-old1\n+one();\n@@ -3 +3 @@\n-old2\n+two();\n@@ -11 +11 @@\n-old3\n+three();\n",
        );
        let parts = review_parts(tmp.path(), &input, &Functions);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].0[0].hunks.len(), 2);
        let recovered: Vec<_> =
            parts.into_iter().flat_map(|(files, _)| files.into_iter().flat_map(|f| f.hunks)).collect();
        assert_eq!(recovered, input[0].hunks);
    }
    #[test]
    fn review_context_keeps_changed_contracts_despite_unrelated_namesakes() {
        struct Helpers;
        impl CodeIndex for Helpers {
            fn symbol(&self, name: &str) -> Vec<crate::code_index::Hit> {
                let hit = |path: &str, line| crate::code_index::Hit {
                    path: path.into(),
                    line,
                    kind: Some("function".into()),
                    text: name.into(),
                };
                match name {
                    "helper" => vec![hit("a.rs", 10)],
                    "ambiguous" => vec![hit("a.rs", 20), hit("other.rs", 1)],
                    _ => panic!("unnecessary global lookup: {name}"),
                }
            }
            fn outline(&self, _: &str) -> Vec<String> {
                vec![
                    ":1 a [function]".into(),
                    ":10 helper [function]".into(),
                    ":20 ambiguous [function]".into(),
                    ":30 unrelated [function]".into(),
                ]
            }
            fn usages(&self, _: &str) -> Vec<crate::code_index::Hit> {
                vec![]
            }
            fn implementations(&self, _: &str) -> Vec<crate::code_index::Hit> {
                vec![]
            }
            fn search(&self, _: &str) -> Vec<crate::code_index::Hit> {
                vec![]
            }
        }
        let all = diff::parse(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -2 +2 @@\n-old();\n+helper(); ambiguous(); std_call();\n@@ -11 +11 @@\n-old();\n+fixed();\n@@ -21 +21 @@\n-old();\n+fixed();\n@@ -31 +31 @@\n-old();\n+fixed();\n",
        );
        let mut own = all[0].clone();
        own.hunks.truncate(1);
        let context = review_dependencies(&[own], &all, &Helpers);
        assert_eq!(context.len(), 1);
        assert_eq!(context[0].hunks, all[0].hunks[1..3]);
    }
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
    fn shared_reads_stay_parallel_but_shared_contract_writers_join() {
        let g = graph();
        let p = proposals();
        let read = g.validate(&p, Access::Read, "review", &[]).unwrap();
        assert_eq!(read.len(), 2);
        assert!(read.iter().all(|u| u.read_files.contains(&"common".into())));
        assert_eq!(g.validate(&p, Access::Write, "work", &[]).unwrap().len(), 1);
    }
    #[test]
    fn missing_edges_cycles_overlaps_and_invalid_scopes_are_conservative() {
        let mut g = graph();
        g.edges.clear();
        let mut p = proposals();
        assert_eq!(g.validate(&p, Access::Write, "work", &[]).unwrap().len(), 2);
        g.unresolved.insert("dynamic".into());
        assert_eq!(g.validate(&p, Access::Write, "work", &[]).unwrap().len(), 1);
        g.unresolved.clear();
        p[0].depends_on = vec![1];
        p[1].depends_on = vec![0];
        assert_eq!(g.validate(&p, Access::Read, "explore", &[]).unwrap().len(), 1);
        p = proposals();
        p[1].files = p[0].files.clone();
        assert_eq!(g.validate(&p, Access::Write, "work", &[]).unwrap().len(), 1);
        assert!(g.validate(&p, Access::Read, "review", &["b".into()]).is_err());
        p[0].files = vec!["../outside".into()];
        assert!(g.validate(&p, Access::Read, "review", &[]).is_err());
    }
}
