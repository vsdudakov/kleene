//! The split and merge steps: independent units handed to child agents
//! when it pays, and their results put together.

use super::{diff, gather};
use crate::engine::{Engine, Run, Stop};
use crate::events::{Answer, Event, Status, Tone};
use crate::split::{self, Decision, Unit};
use std::collections::BTreeSet;

impl Engine<'_> {
    pub(super) fn split(&mut self, run: &mut Run<'_>) {
        if self.unit.is_some() {
            return;
        }
        let units = if !run.diff.is_empty() {
            self.review_units(run)
        } else if run.last_check.as_ref().is_some_and(|c| !c.passes) {
            self.fix_units(run)
        } else {
            self.plan_units(run)
        };
        let mut units = match units {
            Ok(units) => units,
            Err(why) => return self.say(run, &format!("Kept sequential: {why}.")),
        };
        if let Decision::Sequential(why) = split::decide(units.len(), &self.config.split) {
            return self.say(run, &format!("Kept sequential: {why}."));
        }
        let snapshot = match crate::artifacts::snapshot::Snapshot::capture(&self.config.root) {
            Ok(snapshot) => snapshot,
            Err(e) => return self.say(run, &format!("Kept sequential: {e}")),
        };
        for unit in &mut units {
            unit.baseline = Some(snapshot.id.clone());
        }
        let names: Vec<&str> = units.iter().map(|u| u.name.as_str()).collect();
        self.say(run, &format!("Running {} units in parallel: {}.", units.len(), names.join("; ")));
        run.next_id += 1;
        let id = run.next_id;
        self.emit(run, Event::Delegated { id, units: units.clone() });
        match self.io.answer(id) {
            Answer::Results { results } if results.len() == units.len() => {
                for r in &results {
                    run.stats.model_calls += r.stats.model_calls;
                    run.stats.tool_calls += r.stats.tool_calls;
                    run.stats.tokens_sent += r.stats.tokens_sent;
                    run.stats.tokens_received += r.stats.tokens_received;
                }
                run.children = units.into_iter().zip(results).collect();
                run.facts.set("split.ran");
            }
            _ => self.say(run, "No agents to run the units: kept sequential."),
        }
    }

    fn say(&mut self, run: &mut Run<'_>, text: &str) {
        self.emit(run, Event::Note { tone: Tone::Info, text: text.to_string() });
    }

    /// A large diff by groups of files that reference each other.
    fn review_units(&self, run: &Run<'_>) -> Result<Vec<Unit>, String> {
        let (added, removed) = diff::counts(&run.diff);
        if added + removed < self.config.split.review_lines {
            return Err(format!("the diff is small ({} lines)", added + removed));
        }
        // One call that sees everything beats parallel calls that each see a part.
        let size: usize =
            run.diff.iter().map(|f| f.header.len() + f.hunks.iter().map(|h| h.text.len()).sum::<usize>()).sum();
        if size <= self.source_chars() {
            return Err("the whole diff fits one call".into());
        }
        let refs: Vec<BTreeSet<String>> = run
            .diff
            .iter()
            .map(|f| {
                let called = diff::called_in_added(std::slice::from_ref(f));
                called.iter().flat_map(|n| self.index.symbol(n)).map(|h| h.path).collect()
            })
            .collect();
        let paths: Vec<&str> = run.diff.iter().map(|f| f.path.as_str()).collect();
        let groups = split::groups(paths.len(), |a, b| refs[a].contains(paths[b]) || refs[b].contains(paths[a]));
        Ok(groups
            .into_iter()
            .map(|g| {
                let files: Vec<String> = g.iter().map(|i| paths[*i].to_string()).collect();
                Unit {
                    baseline: None,
                    name: format!("review {}", files.join(", ")),
                    flow: "review".into(),
                    task: format!("{}\nFiles: {}", run.task.lines().next().unwrap_or_default(), files.join(", ")),
                    files,
                    check: None,
                }
            })
            .collect())
    }

    /// Failing tests clustered by the code they point at.
    fn fix_units(&self, run: &Run<'_>) -> Result<Vec<Unit>, String> {
        let output = run.last_check.as_ref().map(|c| c.output.clone()).unwrap_or_default();
        let check = run.check.clone().unwrap_or_default();
        let failures = split::failures(&output);
        if failures.len() < 2 {
            return Err("there is one failure".into());
        }
        let mut sets = Vec::new();
        for f in &failures {
            let files = self.files_behind(&f.text);
            if files.is_empty() {
                return Err(format!("the failure of {} names no file", f.test));
            }
            sets.push(files);
        }
        let all: BTreeSet<&String> = sets.iter().flatten().collect();
        let size: usize =
            all.iter().map(|f| std::fs::metadata(self.config.root.join(f)).map_or(0, |m| m.len() as usize)).sum();
        if size <= self.source_chars() {
            return Err("all the failing code fits one call".into());
        }
        let groups = split::groups(sets.len(), |a, b| !sets[a].is_disjoint(&sets[b]));
        let mut units = Vec::new();
        for g in groups {
            let tests: Vec<String> = g.iter().map(|i| failures[*i].test.clone()).collect();
            let narrowed = split::narrowed_check(&check, &tests).ok_or("the check cannot be narrowed to one test")?;
            let files: Vec<String> =
                g.iter().flat_map(|i| sets[*i].iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect();
            units.push(Unit {
                baseline: None,
                name: format!("fix {}", tests.join(", ")),
                flow: "fix".into(),
                task: format!("{}\nFix only: {}", run.task, tests.join(", ")),
                files,
                check: Some(narrowed),
            });
        }
        Ok(units)
    }

    /// The files a failure names, and the files defining what they call.
    fn files_behind(&self, text: &str) -> BTreeSet<String> {
        let root = &self.config.root;
        let named = gather::named_files(root, text);
        let mut files: BTreeSet<String> = named.iter().cloned().collect();
        for path in &named {
            let source = std::fs::read_to_string(root.join(path)).unwrap_or_default();
            for name in gather::called_names(&source).iter().take(15) {
                for hit in self.index.symbol(name) {
                    let defines =
                        hit.kind.as_deref().is_some_and(|k| matches!(k, "function" | "method" | "struct" | "class"));
                    if defines && root.join(&hit.path).is_file() {
                        files.insert(hit.path);
                    }
                }
            }
        }
        files
    }

    /// A model's plan (a JSON list of goals and files), merged until independent.
    fn plan_units(&self, run: &Run<'_>) -> Result<Vec<Unit>, String> {
        let proposed = split::proposed(run.conversation.last_answer().unwrap_or_default());
        if proposed.is_empty() {
            return Err("there is no plan to split".into());
        }
        let root = &self.config.root;
        let known: Vec<split::Proposed> = proposed
            .into_iter()
            .map(|p| {
                let files = p.files.iter().filter_map(|f| self.resolve(f)).collect();
                split::Proposed { goal: p.goal, files }
            })
            .collect();
        let refs = |x: &str, y: &str| {
            let source = std::fs::read_to_string(root.join(x)).unwrap_or_default();
            gather::called_names(&source).iter().take(15).any(|n| self.index.symbol(n).iter().any(|h| h.path == y))
        };
        let units = split::independent(&known, refs);
        Ok(units
            .into_iter()
            .map(|u| Unit {
                baseline: None,
                name: u.goal.chars().take(40).collect(),
                flow: "chat".into(),
                task: format!("{}\nChange only: {}", u.goal, u.files.join(", ")),
                files: u.files,
                check: None,
            })
            .collect())
    }

    /// A file the model named, as a path, or the file defining a symbol it named.
    fn resolve(&self, name: &str) -> Option<String> {
        let path = name.trim().trim_start_matches("./");
        if self.config.root.join(path).is_file() {
            return Some(path.to_string());
        }
        self.index.symbol(path).into_iter().next().map(|h| h.path)
    }

    pub(super) fn merge(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        if run.children.is_empty() {
            return Ok(());
        }
        if run.children.iter().any(|(_, r)| r.status != Status::Done) {
            return Err(Stop::Stuck(format!(
                "partial: {}; patches retained, main tree unchanged",
                run.children
                    .iter()
                    .filter(|(_, r)| r.status != Status::Done)
                    .map(|(u, r)| format!("{}: {}", u.name, r.reason.as_deref().unwrap_or("incomplete")))
                    .collect::<Vec<_>>()
                    .join("; ")
            )));
        }
        if run.children.iter().all(|(u, _)| u.flow == "review") {
            let answers: Vec<String> = run.children.iter().map(|(_, r)| r.answer.clone()).collect();
            let merged = split::merge_reviews(&answers);
            run.review_report = Some(merged.clone());
            run.summary = Some(merged.clone());
            self.emit(run, Event::Answer { text: format!("{merged}\n\nOutcome: done") });
            return Ok(());
        }
        let check = run
            .check
            .clone()
            .or_else(|| self.config.check.clone())
            .or_else(|| self.config.languages.detect_check(&self.config.root))
            .ok_or_else(|| Stop::Stuck("Merging changing branches requires a whole-task check".into()))?;
        let mut obligations = Vec::new();
        let mut combined = crate::workspace::Patch { base: String::new(), changes: std::collections::BTreeMap::new() };
        for (unit, child) in &run.children {
            let patch = child.patch.as_ref().ok_or_else(|| Stop::Stuck("Branch returned no isolated patch".into()))?;
            patch.require_scope(&unit.files).map_err(Stop::Stuck)?;
            if unit.baseline.as_ref().is_some_and(|id| id != &patch.base) {
                return Err(Stop::Stuck("merge_conflict: branch baseline mismatch".into()));
            }
            if combined.base.is_empty() {
                combined.base.clone_from(&patch.base);
            }
            if combined.base != patch.base {
                return Err(Stop::Stuck("merge_conflict: branches used different baselines".into()));
            }
            for (path, change) in &patch.changes {
                if combined.changes.insert(path.clone(), change.clone()).is_some() {
                    return Err(Stop::Stuck(format!("merge_conflict: overlapping branch patches at {path}")));
                }
            }
            for spec in &child.checks {
                if !obligations.contains(spec) {
                    obligations.push(spec.clone());
                }
            }
        }
        self.authorize_patch(&combined, run)?;
        for path in combined.changes.keys() {
            run.changes.keep(&self.config.root, path);
        }
        let applied = combined
            .apply(&crate::workspace::ProjectTree(self.config.root.clone()))
            .map_err(|e| Stop::Stuck(e.to_string()))?;
        for path in applied {
            if !run.context.shown.contains(&path) {
                run.context.saw(&path);
            }
        }
        let current =
            crate::artifacts::snapshot::Snapshot::capture(&self.config.root).map_err(|e| Stop::Stuck(e.to_string()))?;
        obligations.push(crate::artifacts::CheckSpec {
            command: check,
            additional: None,
            base: current.id.clone(),
            pins: std::collections::BTreeMap::new(),
            requirement: run.task.clone(),
        });
        let report = crate::checks::batch::verify(self.config, &obligations, self.interrupt).map_err(Stop::Stuck)?;
        report.require_success().map_err(Stop::Stuck)?;
        if let Some(dir) = &self.config.runs_dir {
            crate::artifacts::journal::save(&dir.join(format!("{}.merged-verification.json", run.id)), &report)
                .map_err(|e| Stop::Stuck(e.to_string()))?;
        }
        let lines: Vec<String> = run
            .children
            .iter()
            .map(|(u, r)| {
                let said = if r.summary.is_empty() { r.answer.lines().next().unwrap_or_default() } else { &r.summary };
                format!("{}: {} — {said}", u.name, r.status.word())
            })
            .collect();
        let all_done = run.children.iter().all(|(_, r)| r.status == Status::Done);
        run.summary = Some(lines.join("\n"));
        let tone = if all_done { Tone::Info } else { Tone::Warning };
        self.emit(run, Event::Note { tone, text: lines.join("\n") });
        Ok(())
    }
}
