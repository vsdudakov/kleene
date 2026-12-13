//! Review evidence belongs to the host, not an open-ended model/tool loop.
use crate::{
    conversation::Conversation,
    engine::{Engine, Run, Stop},
    events::Event,
    tools::ToolView,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(untagged)]
pub(super) enum Need {
    Structured(EvidenceRequest),
    Legacy(String),
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct EvidenceRequest {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub start: Option<usize>,
    #[serde(default)]
    pub end: Option<usize>,
    pub reason: String,
}
impl From<String> for Need {
    fn from(value: String) -> Self {
        serde_json::from_str(&value).unwrap_or(Self::Legacy(value))
    }
}
impl std::fmt::Display for Need {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Legacy(s) => f.write_str(s),
            Self::Structured(r) => write!(f, "{}", serde_json::to_string(r).unwrap_or_default()),
        }
    }
}
impl Need {
    /// As a person reads it: what is asked for, and why. (`Display` is the form the model is given.)
    pub(super) fn shown(&self) -> String {
        match self {
            Self::Legacy(text) => text.clone(),
            Self::Structured(r) => {
                let place = match (&r.path, &r.symbol, r.start, r.end) {
                    (Some(path), _, Some(start), Some(end)) => format!("{path}:{start}-{end}"),
                    (Some(path), Some(symbol), ..) => format!("{symbol} in {path}"),
                    (Some(path), ..) => path.clone(),
                    (None, Some(symbol), ..) => symbol.clone(),
                    (None, None, ..) => String::new(),
                };
                match (place.is_empty(), r.reason.trim()) {
                    (true, reason) => reason.to_string(),
                    (false, "") => place,
                    (false, reason) => format!("{place}: {reason}"),
                }
            }
        }
    }

    pub(super) fn request(&self) -> Result<EvidenceRequest, String> {
        let request = match self {
            Self::Structured(r) => r.clone(),
            Self::Legacy(s) => {
                let s = s.trim().trim_matches('`');
                let (s, reason) =
                    s.split_once(" (").map_or((s, "Resolve the requested review premise"), |(name, reason)| {
                        (name, reason.trim_end_matches(')'))
                    });
                if s.starts_with('{') {
                    return serde_json::from_str::<Need>(s).map_err(|e| e.to_string())?.request();
                }
                let (name, range) = s
                    .rsplit_once(':')
                    .filter(|(_, r)| r.chars().all(|c| c.is_ascii_digit() || c == '-'))
                    .map_or((s, None), |(p, r)| (p, Some(r)));
                let (start, end) = if let Some(range) = range {
                    let (a, b) = range.split_once('-').unwrap_or((range, range));
                    (
                        Some(a.parse::<usize>().map_err(|_| "invalid start")?),
                        Some(b.parse::<usize>().map_err(|_| "invalid end")?),
                    )
                } else {
                    (None, None)
                };
                let is_path = name.contains('/') || name.contains('.');
                EvidenceRequest {
                    path: is_path.then(|| name.into()),
                    symbol: (!is_path).then(|| name.into()),
                    start,
                    end,
                    reason: reason.into(),
                }
            }
        };
        if request.path.is_some() == request.symbol.is_some()
            || request.path.as_ref().or(request.symbol.as_ref()).is_none_or(|s| s.trim().is_empty())
            || request.reason.trim().is_empty()
            || request.start == Some(0)
            || request.end == Some(0)
            || request.end.is_some_and(|end| end < request.start.unwrap_or(1))
            || (request.symbol.is_some() && (request.start.is_some() || request.end.is_some()))
        {
            return Err("Need requires one path or symbol, a reason, and a valid positive range".into());
        }
        Ok(request)
    }
}

#[derive(Default)]
pub(crate) struct ReviewContext {
    pub(super) pending: Vec<Need>,
    evidence: Vec<Excerpt>,
    acknowledged: BTreeSet<String>,
    initialized: bool,
}
struct Excerpt {
    path: String,
    revision: Vec<u8>,
    first: usize,
    last: usize,
    message: usize,
    text: String,
}
impl ReviewContext {
    pub(crate) fn require_current(&self, root: &Path, conversation: &Conversation) -> Result<(), String> {
        let latest = self.evidence.iter().map(|e| (e.path.as_str(), e)).collect::<std::collections::BTreeMap<_, _>>();
        for (path, excerpt) in latest {
            let (_, full) = crate::workspace::paths::contained(root, path)?;
            let source =
                std::fs::read_to_string(full).map_err(|e| format!("Review source {path} became unavailable: {e}"))?;
            if Sha256::digest(source.as_bytes()).as_slice() != excerpt.revision {
                return Err(format!(
                    "Review source {path} changed during analysis; restart against the current revision"
                ));
            }
            if conversation.messages().get(excerpt.message).and_then(|m| m["content"].as_str())
                != Some(excerpt.text.as_str())
            {
                return Err(format!("Required review source {path} is no longer in the model context"));
            }
        }
        Ok(())
    }

    /// Only source still present in the outgoing history counts. Tool outlines,
    /// clipped results, old revisions and compacted messages cannot satisfy this.
    fn missing(
        &self,
        conversation: &Conversation,
        path: &str,
        source: &str,
        first: usize,
        last: usize,
    ) -> Vec<(usize, usize)> {
        let revision = Sha256::digest(source.as_bytes()).to_vec();
        let mut ranges = self
            .evidence
            .iter()
            .filter(|e| {
                e.path == path
                    && e.revision == revision
                    && conversation.messages().get(e.message).and_then(|m| m["content"].as_str())
                        == Some(e.text.as_str())
            })
            .map(|e| (e.first, e.last))
            .collect::<Vec<_>>();
        ranges.sort_unstable();
        let mut missing = Vec::new();
        let mut next = first;
        for (a, b) in ranges {
            if b < next || a > last {
                continue;
            }
            if a > next {
                missing.push((next, a - 1));
            }
            next = next.max(b.saturating_add(1));
        }
        if next <= last {
            missing.push((next, last));
        }
        missing
    }

    pub(super) fn supply(
        &mut self,
        conversation: &mut Conversation,
        root: &Path,
        path: &str,
        first: usize,
        end: Option<usize>,
        room: &mut usize,
    ) -> Result<(bool, String), String> {
        let (path, full) = crate::workspace::paths::contained(root, path)?;
        let source = std::fs::read_to_string(full).map_err(|e| format!("{path}: {e}"))?;
        let lines = source.lines().collect::<Vec<_>>();
        // A range past the end asks for the rest of the file: a reviewer
        // guesses a file's length before it has seen it.
        let last = end.unwrap_or(lines.len()).min(lines.len());
        if first == 0 || last < first {
            return Err(format!("{path}:{first}-{last} is outside the file ({} lines)", lines.len()));
        }
        let missing = self.missing(conversation, &path, &source, first, last);
        let revision = Sha256::digest(source.as_bytes()).to_vec();
        let version = format!("{:x}", Sha256::digest(source.as_bytes()));
        let key = format!("{path}:{first}-{last}@{version}");
        let blocks = missing
            .iter()
            .map(|&(a, b)| {
                let mut numbered = String::new();
                for n in a..=b {
                    let _ = writeln!(numbered, "{n} | {}", lines[n - 1]);
                }
                (a, b, format!("Review source {path}:{a}-{b} revision {version}\n```\n{numbered}```"))
            })
            .collect::<Vec<_>>();
        let required = blocks.iter().map(|(_, _, text)| text.len()).sum::<usize>();
        if required > *room {
            return Err(format!(
                "Required source {path}:{first}-{last} does not fit the remaining context; narrow or split the review scope"
            ));
        }
        *room -= required;
        let novel = !blocks.is_empty();
        for (a, b, text) in blocks {
            let message = conversation.messages().len();
            conversation.push_user(&text);
            self.evidence.push(Excerpt {
                path: path.clone(),
                revision: revision.clone(),
                first: a,
                last: b,
                message,
                text,
            });
        }
        Ok((novel, key))
    }
}

/// Characters of context a review keeps free of imported source.
const DEPENDENCY_HEADROOM: usize = 24_000;

/// What the sources a review's files depend on may take of the `room` (characters) left after the
/// files themselves: half of it at most, and never the headroom. The other half is the model's to
/// work in: a file that most of the project depends on filled the context to the brim with what it
/// imports, and the review stopped at the first thing the model read for itself.
fn dependency_room(room: usize) -> usize {
    room.saturating_sub(DEPENDENCY_HEADROOM).min(room / 2)
}

/// Said once to a review whose pull request is not checked out, when it asks for more source.
const DIFF_ALONE: &str = "The source you asked for cannot be supplied: the pull request's revision is not checked out here, and its diff above is all there is. Finish on the diff alone: keep the findings it establishes, drop those that depend on code you cannot see, and return needs=[].";

/// Whether the review was already told there is no more source ([`DIFF_ALONE`]).
pub(super) fn diff_alone_said(run: &Run<'_>) -> bool {
    run.conversation.messages().iter().any(|m| m["content"].as_str() == Some(DIFF_ALONE))
}

/// The room left once the dependencies took theirs, `unspent` of their share being left over: what
/// they took comes off and nothing else. It was cut to the unspent share and the headroom, so
/// dependencies that filled their half of a large room left the model the headroom alone: a file it
/// then asked for did not fit, and the review stopped on the repeated request.
fn room_after_dependencies(room: usize, unspent: usize) -> usize {
    room.saturating_sub(dependency_room(room).saturating_sub(unspent))
}

impl Engine<'_> {
    pub(super) fn collect_review_context(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        self.emit(run, Event::ToolStarted { title: "Collect context".into() });
        if let Some(draft) = run.draft.take() {
            run.conversation.push_user(&draft);
        }
        if run.no_source.is_some() {
            // (Reviewed a file at a time, a large pull request's candidates are checked against the
            // diff of the files they cite: that diff is the only source there is. All 38 files of one
            // were reviewed, and then the review stopped as "Remote diff is incomplete".)
            if run.all_diff != run.diff && !run.review_context.initialized {
                let draft = run.conversation.last_answer().unwrap_or_default().to_string();
                let cited: Vec<_> = run.all_diff.iter().filter(|f| draft.contains(&f.path)).cloned().collect();
                let whole = format!(
                    "The diff of the files the candidates cite (the pull request's source is not checked out; this is all the source there is):\n```diff\n{}```",
                    super::diff::render(&cited)
                );
                if run.conversation.estimate_tokens() + crate::budget::estimate_tokens(&whole) + 2048
                    > self.review_prompt_budget()?.prompt_tokens()
                {
                    return Err(Stop::Stuck(
                        "The pull request's diff does not fit one conversation and its source is not checked out here: check it out and review the branch, or name fewer files".into(),
                    ));
                }
                run.conversation.push_user(&whole);
            }
            if !run.review_context.initialized {
                run.review_context.initialized = true;
                return Ok(());
            }
            // (More source was asked for and there is none: said once, and the review is finished on
            // the diff. A pull request of two files stopped here at its first question.)
            let told = run.conversation.messages().iter().any(|m| m["content"].as_str() == Some(DIFF_ALONE));
            if told {
                return Err(Stop::Stuck(
                    "Requested evidence is unavailable: the reviewed revision is not checked out".into(),
                ));
            }
            run.review_context.pending.clear();
            run.conversation.push_user(DIFF_ALONE);
            let view = ToolView::Summary("no more source: the review is finished on the diff".into());
            self.emit(run, Event::ToolFinished { title: "Collect context".into(), ok: true, view });
            return Ok(());
        }
        if !run.review_context.initialized && run.all_diff != run.diff {
            let complete = format!(
                "Complete assigned diff (replaces the earlier truncated selection):\n```diff\n{}```",
                super::diff::render(&run.all_diff)
            );
            if run.conversation.estimate_tokens() + crate::budget::estimate_tokens(&complete) + 2048
                > self.review_prompt_budget()?.prompt_tokens()
            {
                return Err(Stop::Stuck(
                    "Complete assigned diff exceeds the context budget; split the review scope before analysis".into(),
                ));
            }
            run.conversation.push_user(&complete);
        }
        // Source is pinned in user messages, so compaction cannot silently erase it.
        // Leave room for the next answer and contract; fail before inference if full.
        let mut room = self
            .review_prompt_budget()?
            .prompt_tokens()
            .saturating_sub(run.conversation.estimate_tokens())
            .saturating_sub(2048)
            * 3;
        let initial = !run.review_context.initialized;
        if initial {
            let targets =
                run.all_diff.iter().filter(|f| !f.hunks.is_empty()).map(|f| f.path.clone()).collect::<Vec<_>>();
            for path in &targets {
                if self.interrupt.is_raised() {
                    return Err(Stop::Cancelled);
                }
                // Deleted files are represented completely by their immutable diff.
                if run.all_diff.iter().any(|f| f.path == *path && f.hunks.iter().all(|h| h.len == 0)) {
                    continue;
                }
                run.review_context
                    .supply(run.conversation, &self.config.root, path, 1, None, &mut room)
                    .map_err(Stop::Stuck)?;
                run.context.saw(path);
            }
            // What the targets import fills what is left, short of the
            // brim: the notes on what was left out and the step's own
            // instruction still have to fit, or the review stops before it
            // has asked the model anything.
            let mut for_dependencies = dependency_room(room);
            self.supply_review_dependencies(
                &targets,
                &mut run.review_context,
                run.conversation,
                &mut for_dependencies,
            )?;
            room = room_after_dependencies(room, for_dependencies);
            run.review_context.initialized = true;
        }
        let needs = if run.review_context.pending.is_empty() {
            super::review::needs_of(run.conversation.last_answer().unwrap_or_default())
                .into_iter()
                .map(Need::from)
                .collect()
        } else {
            std::mem::take(&mut run.review_context.pending)
        };
        let mut resolved = Vec::new();
        for need in needs {
            // A request that names nothing findable is the model's slip, not
            // the end of the review: it is told once and goes on with the
            // source it has. The same request again is no progress.
            let asked = need.to_string();
            let unresolved = |run: &mut Run, why: String| {
                if !run.review_context.acknowledged.insert(format!("unresolved:{asked}")) {
                    return Err(Stop::Stuck(why));
                }
                run.conversation.push_user(&format!(
                    "Unresolved: {asked}. {why}. Conclude from the source above and say this premise was not verified, or request an exact path with a line range once."
                ));
                Ok(())
            };
            let request = match need.request() {
                Ok(request) => request,
                Err(why) => {
                    unresolved(run, why)?;
                    continue;
                }
            };
            let locations = if let Some(path) = request.path {
                vec![(path, request.start.unwrap_or(1), request.end)]
            } else {
                match self.review_symbol(request.symbol.as_deref().unwrap_or_default()) {
                    Ok(locations) => locations,
                    Err(Stop::Stuck(why)) => {
                        unresolved(run, why)?;
                        continue;
                    }
                    Err(stop) => return Err(stop),
                }
            };
            for (path, first, last) in locations {
                if self.interrupt.is_raised() {
                    return Err(Stop::Cancelled);
                }
                let supplied =
                    run.review_context.supply(run.conversation, &self.config.root, &path, first, last, &mut room);
                let (novel, key) = match supplied {
                    Ok(supplied) => supplied,
                    Err(why) => {
                        unresolved(run, why)?;
                        continue;
                    }
                };
                if !novel && !run.review_context.acknowledged.insert(key.clone()) {
                    return Err(Stop::Stuck(format!(
                        "No evidence progress: {path}:{first} was already supplied and referenced; unresolved premise: {}",
                        request.reason
                    )));
                }
                run.context.saw(&path);
                resolved.push(format!(
                    "Resolved: {key}. {}. Source is in the Review source blocks above; do not request it again.",
                    request.reason
                ));
            }
        }
        if !resolved.is_empty() {
            run.conversation.push_user(&resolved.join("\n"));
        }
        self.emit(
            run,
            Event::ToolFinished {
                title: "Collect context".into(),
                ok: true,
                view: ToolView::Summary(format!(
                    "{} source ranges available; {} requests resolved",
                    run.review_context.evidence.len(),
                    resolved.len()
                )),
            },
        );
        Ok(())
    }

    pub(super) fn review_prompt_budget(&self) -> Result<crate::budget::Budget, Stop> {
        let flow = self.library.flow("review", &self.tools.names()).map_err(|e| Stop::Stuck(e.to_string()))?;
        let mut budget = self.config.budget;
        if let Some(crate::flow::Step::Model(step)) = flow.states.get("analyze") {
            if let Some(tokens) = step.budget {
                budget.context_tokens = tokens;
            }
            if let Some(tokens) = step.max_tokens {
                budget.answer_tokens = tokens as usize;
            }
        }
        Ok(budget)
    }

    pub(super) fn supply_review_dependencies(
        &self,
        targets: &[String],
        evidence: &mut ReviewContext,
        conversation: &mut Conversation,
        room: &mut usize,
    ) -> Result<(), Stop> {
        let mut dependencies =
            crate::languages::imports::closure_with(&self.config.languages, &self.config.root, targets.to_vec())
                .into_iter()
                .collect::<BTreeSet<_>>();
        if let Some(unit) = self.unit {
            dependencies.extend(unit.read_files.iter().cloned());
        }
        // A component's data often comes from its caller. Following only its
        // outgoing imports loses the client request that links it to the API.
        for path in crate::code_index::project_files(&self.config.root) {
            if self.interrupt.is_raised() {
                return Err(Stop::Cancelled);
            }
            if self.config.languages.for_path(&path).is_none() {
                continue;
            }
            let Ok(source) = std::fs::read_to_string(self.config.root.join(&path)) else { continue };
            let imports =
                crate::languages::imports::imports_with(&self.config.languages, &self.config.root, &path, &source);
            if imports.iter().any(|import| targets.contains(import)) {
                dependencies.extend(crate::languages::imports::closure_with(
                    &self.config.languages,
                    &self.config.root,
                    vec![path],
                ));
            }
        }
        let routes = http_dependencies(&self.config.root, &dependencies.iter().cloned().collect::<Vec<_>>());
        for route in routes {
            dependencies.extend(crate::languages::imports::closure_with(
                &self.config.languages,
                &self.config.root,
                vec![route],
            ));
        }
        for path in dependencies {
            if targets.contains(&path) {
                continue;
            }
            if self.interrupt.is_raised() {
                return Err(Stop::Cancelled);
            }
            if let Err(why) = evidence.supply(conversation, &self.config.root, &path, 1, None, room) {
                conversation.push_user(&format!("Deferred dependency (not evidence): {path}. {why}. Request the exact definition if a premise depends on it."));
            }
        }
        Ok(())
    }

    fn review_symbol(&self, name: &str) -> Result<Vec<(String, usize, Option<usize>)>, Stop> {
        let hits = self.index.symbol(name);
        let mut locations =
            hits.into_iter().filter(|h| h.line > 0).map(|h| (h.path, h.line as usize)).collect::<BTreeSet<_>>();
        if locations.is_empty() {
            let pattern = regex::Regex::new(&format!(
                r"\b(?:fn|struct|enum|trait|class|def|function|type|interface|const)\s+{}\b",
                regex::escape(name)
            ))
            .map_err(|e| Stop::Stuck(e.to_string()))?;
            for path in crate::code_index::project_files(&self.config.root) {
                if self.interrupt.is_raised() {
                    return Err(Stop::Cancelled);
                }
                if self.config.languages.for_path(&path).is_none() {
                    continue;
                }
                let Ok((_, full)) = crate::workspace::paths::contained(&self.config.root, &path) else { continue };
                let Ok(source) = std::fs::read_to_string(full) else { continue };
                for (i, _) in source.lines().enumerate().filter(|(_, line)| pattern.is_match(line)) {
                    locations.insert((path.clone(), i + 1));
                }
            }
        }
        if locations.len() != 1 {
            return Err(Stop::Stuck(format!(
                "Cannot resolve symbol {name}: {} definitions; request an exact path and range",
                locations.len()
            )));
        }
        // Full source avoids guessing a function boundary from indentation or braces.
        Ok(locations.into_iter().map(|(path, _)| (path, 1, None)).collect())
    }
}

/// Match concrete route suffixes, then include the registering file. This is
/// candidate context, not proof that two dynamic routes bind to one another.
fn http_dependencies(root: &Path, targets: &[String]) -> BTreeSet<String> {
    let quoted = regex::Regex::new(r#"["'](/[^"'\s]+)["']"#).expect("route literal");
    let mut suffixes = BTreeSet::new();
    for path in targets {
        let source = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        for c in quoted.captures_iter(&source) {
            if let Some(last) = c[1].rsplit('/').next().filter(|s| !s.is_empty() && !s.contains(['{', '}', ':'])) {
                suffixes.insert(format!("/{last}"));
            }
        }
    }
    if suffixes.is_empty() {
        return BTreeSet::new();
    }
    crate::code_index::project_files(root)
        .into_iter()
        .filter(|p| !targets.contains(p))
        .filter(|p| {
            let Ok((_, full)) = crate::workspace::paths::contained(root, p) else { return false };
            let Ok(source) = std::fs::read_to_string(full) else { return false };
            // Dispatch tables and standard-library servers do not necessarily
            // use decorators or .route(). Concrete URL literals are candidate
            // context; the reviewer still has to establish the actual binding.
            quoted.captures_iter(&source).any(|capture| suffixes.iter().any(|suffix| capture[1].ends_with(suffix)))
                || source.lines().any(|line| {
                    (line.contains(".route(")
                        || line.contains(".get(")
                        || line.contains(".post(")
                        || line.contains("@app."))
                        && suffixes.iter().any(|suffix| line.contains(suffix))
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_missing_lines_are_supplied_and_outline_is_not_source() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = String::new();
        for n in 1..=218 {
            let _ = writeln!(source, "line {n}");
        }
        std::fs::write(tmp.path().join("setup.rs"), &source).unwrap();
        let mut history = Conversation::new("review");
        history.push_user("setup.rs: outline, 218 lines");
        let mut context = ReviewContext::default();
        assert_eq!(context.missing(&history, "setup.rs", &source, 1, 218), [(1, 218)]);
        let mut room = 100_000;
        context.supply(&mut history, tmp.path(), "setup.rs", 1, Some(200), &mut room).unwrap();
        assert_eq!(context.missing(&history, "setup.rs", &source, 1, 218), [(201, 218)]);
        context.supply(&mut history, tmp.path(), "setup.rs", 1, Some(218), &mut room).unwrap();
        assert!(history.messages().last().unwrap()["content"].as_str().unwrap().contains("setup.rs:201-218"));
        assert!(!context.supply(&mut history, tmp.path(), "setup.rs", 1, Some(218), &mut room).unwrap().0);
    }

    #[test]
    fn changed_revision_and_removed_context_require_fresh_source() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.rs"), "old\n").unwrap();
        let mut history = Conversation::new("review");
        let mut context = ReviewContext::default();
        let mut room = 10000;
        context.supply(&mut history, tmp.path(), "a.rs", 1, None, &mut room).unwrap();
        assert!(context.missing(&history, "a.rs", "old\n", 1, 1).is_empty());
        assert_eq!(context.missing(&history, "a.rs", "new\n", 1, 1), [(1, 1)]);
        std::fs::write(tmp.path().join("a.rs"), "new\n").unwrap();
        assert!(context.require_current(tmp.path(), &history).unwrap_err().contains("changed during analysis"));
        history.truncate(1);
        assert_eq!(context.missing(&history, "a.rs", "old\n", 1, 1), [(1, 1)]);
        history.push_user("an unrelated message at the reused position");
        assert_eq!(context.missing(&history, "a.rs", "old\n", 1, 1), [(1, 1)]);
    }

    #[test]
    fn malformed_requests_and_escaping_paths_never_become_evidence() {
        for value in [
            serde_json::json!({"path":"x.rs","start":3,"end":2,"reason":"check"}),
            serde_json::json!({"path":"x.rs","symbol":"foo","reason":"check"}),
            serde_json::json!({"symbol":"foo","start":1,"reason":"check"}),
            serde_json::json!({"path":"x.rs","reason":""}),
        ] {
            assert!(Need::from(value.to_string()).request().is_err());
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut history = Conversation::new("review");
        let mut context = ReviewContext::default();
        assert!(context.supply(&mut history, tmp.path(), "../escape.rs", 1, None, &mut 1000).is_err());
        assert!(context.evidence.is_empty());
    }

    #[test]
    fn what_a_file_depends_on_takes_half_the_room_at_most_and_leaves_the_model_the_rest() {
        assert_eq!(dependency_room(400_000), 200_000, "half, of a large room");
        assert_eq!(dependency_room(40_000), 16_000, "never the headroom, of a small one");
        assert_eq!(dependency_room(10_000), 0);
        // What is left afterwards is the room less what they took.
        assert_eq!(room_after_dependencies(400_000, 0), 200_000, "they took all of their half");
        assert_eq!(room_after_dependencies(400_000, 200_000), 400_000, "they took nothing");
        assert_eq!(room_after_dependencies(400_000, 150_000), 350_000);
        assert_eq!(room_after_dependencies(40_000, 0), 24_000);
    }

    #[test]
    fn budget_refusal_never_records_partial_evidence() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.rs"), "some code\n").unwrap();
        let mut history = Conversation::new("review");
        let mut context = ReviewContext::default();
        assert!(context.supply(&mut history, tmp.path(), "a.rs", 1, None, &mut 1).is_err());
        assert!(context.evidence.is_empty());
        assert_eq!(history.messages().len(), 1);
    }

    #[test]
    fn pinned_source_survives_history_compaction() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.rs"), "source\n").unwrap();
        let mut history = Conversation::new("review");
        let mut context = ReviewContext::default();
        context.supply(&mut history, tmp.path(), "a.rs", 1, None, &mut 1000).unwrap();
        for i in 0..8 {
            history.push_tool(&i.to_string(), &"old result".repeat(1000));
        }
        let budget = crate::budget::Budget { context_tokens: 1000, ..Default::default() };
        assert!(history.compact(&budget) > 0);
        assert!(context.missing(&history, "a.rs", "source\n", 1, 1).is_empty());
    }
}
