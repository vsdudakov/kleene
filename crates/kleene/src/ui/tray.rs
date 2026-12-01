//! The agents tray under the input box: one row per agent, children
//! indented under their parent, at most `MOST_ROWS` and then `+N more`.

use crate::render::thousands;
use crate::text::{Line, span, style};
use kleene_core::agents::{AgentId, AgentInfo, AgentStatus};
use std::time::Duration;

pub const MOST_ROWS: usize = 4;
const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// The agents the tray lists, in order: each parent followed by its children.
pub fn listed(infos: &[AgentInfo], main: AgentId) -> Vec<&AgentInfo> {
    let top = infos.iter().filter(|a| a.id != main && a.parent.is_none_or(|p| p == main));
    let mut out = Vec::new();
    for parent in top {
        out.push(parent);
        out.extend(infos.iter().filter(|a| a.parent == Some(parent.id)));
    }
    out
}

/// The tray's rows; `focus` is the selected row's index in [`listed`].
pub fn rows(
    infos: &[AgentInfo],
    main: AgentId,
    view: AgentId,
    focus: Option<usize>,
    tick: usize,
    width: usize,
) -> Vec<Line> {
    let listed = listed(infos, main);
    let first = focus.map_or(0, |f| f.saturating_sub(MOST_ROWS - 1));
    let mut lines: Vec<Line> = listed
        .iter()
        .enumerate()
        .skip(first)
        .take(MOST_ROWS)
        .map(|(i, a)| row(a, i, focus == Some(i), a.id == view, tick, width))
        .collect();
    let more = listed.len().saturating_sub(first + MOST_ROWS);
    if more > 0 {
        lines.push(Line::styled(format!("    +{more} more"), style::dim()));
    }
    lines
}

fn row(a: &AgentInfo, index: usize, selected: bool, viewed: bool, tick: usize, width: usize) -> Line {
    let (glyph, color) = glyph(a.status, tick);
    let pointer = if selected { "❯ " } else { "  " };
    let indent = if a.parent.is_some() { "  " } else { "" };
    let name_tone = if selected { style::fg(style::accent_soft()) } else { style::plain() };
    let mut line = Line::new(vec![
        span(pointer, style::fg(style::accent())),
        span(format!("{indent}{glyph} "), style::fg(color)),
        span(format!("{} ", index + 1), style::dim()),
        span(a.name.clone(), name_tone),
    ]);
    let detail = detail(a, viewed);
    let used = line.width() + crate::text::width(&detail);
    if used >= width {
        return line.truncated(width);
    }
    let room = width - used;
    line.push(" ".repeat(room), style::plain());
    line.push(detail, style::dim());
    line.truncated(width)
}

fn glyph(status: AgentStatus, tick: usize) -> (&'static str, crossterm::style::Color) {
    match status {
        AgentStatus::Running | AgentStatus::WaitingForUnits => (SPINNER[tick % SPINNER.len()], style::accent()),
        AgentStatus::WaitingForYou => ("⏸", style::warning()),
        AgentStatus::WaitingForLease | AgentStatus::Queued | AgentStatus::Idle => ("·", style::dim_color()),
        AgentStatus::Done => ("✓", style::success()),
        AgentStatus::Stuck | AgentStatus::Failed => ("✗", style::error()),
        AgentStatus::Cancelled => ("✗", style::dim_color()),
    }
}

/// `2m 13s · 3 calls · ↓ 1.2k` and what it waits for.
fn detail(a: &AgentInfo, viewed: bool) -> String {
    let elapsed = a.elapsed.or_else(|| a.started.map(|s| s.elapsed())).unwrap_or_default();
    let state = match a.status {
        AgentStatus::Queued => "queued · ",
        AgentStatus::WaitingForLease => "waiting for the write lease · ",
        AgentStatus::WaitingForYou => "needs you · ",
        AgentStatus::WaitingForUnits => "waiting for its units · ",
        _ => "",
    };
    let seen = if viewed { " · shown" } else { "" };
    format!(
        "{state}{} · {} call{} · ↓ {}{seen} ",
        clock(elapsed),
        a.model_calls,
        if a.model_calls == 1 { "" } else { "s" },
        thousands(a.tokens_received).to_lowercase()
    )
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 { format!("{s}s") } else { format!("{}m {:02}s", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: AgentId, name: &str, status: AgentStatus, parent: Option<AgentId>) -> AgentInfo {
        AgentInfo {
            id,
            name: name.into(),
            status,
            parent,
            started: None,
            elapsed: Some(Duration::from_secs(75)),
            model_calls: 2,
            tokens_received: 1200,
        }
    }

    #[test]
    fn rows_fit_the_width_and_children_sit_under_their_parent() {
        let infos = vec![
            agent(1, "main", AgentStatus::Idle, None),
            agent(2, "review: Review the changes.", AgentStatus::Done, None),
            agent(3, "fix: make the check pass", AgentStatus::WaitingForYou, None),
            agent(4, "fix: unit 1", AgentStatus::Running, Some(3)),
        ];
        let lines = rows(&infos, 1, 1, Some(1), 0, 60);
        let texts: Vec<String> = lines.iter().map(Line::text).collect();
        assert_eq!(texts.len(), 3);
        assert!(texts[0].starts_with("  ✓ 1 review: Review the changes."), "{}", texts[0]);
        assert!(texts[1].starts_with("❯ ⏸ 2 fix: make the check pass"), "{}", texts[1]);
        assert!(texts[2].starts_with("    ⠋ 3 fix: unit 1"), "{}", texts[2]);
        assert!(texts[0].ends_with("1m 15s · 2 calls · ↓ 1.2k "), "{}", texts[0]);
        assert!(lines.iter().all(|l| l.width() <= 60));
        let narrow = rows(&infos, 1, 1, None, 0, 20);
        assert!(narrow.iter().all(|l| l.width() <= 20));
    }

    #[test]
    fn many_agents_show_four_and_how_many_more() {
        let infos: Vec<AgentInfo> = (1..=7).map(|i| agent(i, &format!("chat: {i}"), AgentStatus::Done, None)).collect();
        let texts: Vec<String> = rows(&infos, 1, 1, None, 0, 80).iter().map(Line::text).collect();
        assert_eq!(texts.len(), 5);
        assert_eq!(texts[4].trim(), "+2 more");
        let focused: Vec<String> = rows(&infos, 1, 1, Some(5), 0, 80).iter().map(Line::text).collect();
        assert!(focused.iter().any(|t| t.starts_with("❯ ✓ 6 chat: 7")), "{focused:?}");
    }
}
