//! What lives for one request only (ADR 0012, stage 2).
//!
//! A request begins at the first `Session::run` and ends when that call returns: the state is made new at the
//! start and dropped at the end, whatever path the request took and wherever it returned. A session that works
//! for the same request (in a worktree, a workflow run as the agent's helper) is handed the state with
//! `Session::run_within` and hands it back, instead of copying fields one by one.
//!
//! Before this, the fields were set before a run and reset after it in `run_auto` alone, so a request that took
//! another path, or returned early, left them for the next one.

use crate::config::TaskIntent;
use crate::engine::Publish;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Request {
    /// What the chooser read the request to be; `None` for a workflow the person named.
    pub intent: Option<TaskIntent>,
    /// Whether the result is to be posted, or which kept review is.
    pub publish: Publish,
    /// Model calls already spent on this request (the chooser's), out of its one budget.
    pub spent: usize,
    /// The general agent is carrying the request on (ADR 0010): it is not carried on again.
    pub carrying: bool,
    /// The request is worked in a worktree already: no other is made for it.
    pub in_worktree: bool,
    /// The general agent leads the request: no workflow was named for it (ADR 0012, one path).
    pub led: bool,
}

/// A review kept with its report, for a later "post it" in the same conversation. It is kept in the
/// conversation's turns, so it survives `/resume` and the compaction of old messages, and goes with its turn on
/// `/rewind` and `/clear`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct KeptReview {
    /// The request that asked for the review, naming its pull request.
    pub asked: String,
    pub report: String,
}
