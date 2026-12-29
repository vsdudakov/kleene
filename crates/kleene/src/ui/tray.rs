//! The agents tray under the input box: one row per agent, children
//! indented under their parent, at most `MOST_ROWS` and then `+N more`.

use super::core::{AgentId, AgentInfo, AgentStatus};
use crate::render::thousands;
use crate::text::{Line, span, style};
use std::time::Duration;

pub const MOST_ROWS: usize = 4;
/// The most characters of what an agent does now that its row shows.
const DOING: usize = 28;
const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Finished with nothing left to look at: done, or stopped by the person. It leaves the tray, which is
/// of what is at work (a review's forty agents stayed under the input for the whole session). One
/// that did not finish stays, for its reason to be read.
fn gone(status: AgentStatus) -> bool {
    matches!(status, AgentStatus::Done | AgentStatus::Cancelled)
}

/// The tray's rows, in order: the main conversation first (row 0, the way
/// back), then each agent followed by its children. Empty without agents. An agent that is done is
/// not listed ([`gone`]), unless one of its own is still listed.
pub fn listed(infos: &[AgentInfo], main: AgentId) -> Vec<&AgentInfo> {
    // (A command that made way for the person's message is the turn's own business while the turn works: the
    // person did not ask for it there. Left running when the turn has ended, it is theirs to see and to stop.)
    let at_work = infos.iter().any(|a| a.id == main && a.status.is_active());
    let stays = |a: &AgentInfo| {
        !(a.quiet && at_work)
            && ((a.next.is_none() && !gone(a.status))
                || infos.iter().any(|c| c.parent == Some(a.id) && !gone(c.status)))
    };
    let infos: Vec<&AgentInfo> = infos.iter().filter(|a| a.id == main || stays(a)).collect();
    let top: Vec<&AgentInfo> =
        infos.iter().copied().filter(|a| a.id != main && a.parent.is_none_or(|p| p == main)).collect();
    if top.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<&AgentInfo> = infos.iter().copied().filter(|a| a.id == main).collect();
    for parent in top {
        out.push(parent);
        out.extend(infos.iter().copied().filter(|a| a.parent == Some(parent.id)));
    }
    out
}

/// Keep finished tasks available in the picker without crowding the live tray.
pub fn choices(infos: &[AgentInfo], main: AgentId) -> Vec<&AgentInfo> {
    let mut tasks = listed(infos, main);
    for a in infos.iter().filter(|a| a.id != main && a.next.is_none() && !a.quiet && gone(a.status)) {
        if tasks.is_empty() {
            tasks.extend(infos.iter().find(|a| a.id == main));
        }
        if !tasks.iter().any(|task| task.id == a.id) {
            tasks.push(a);
        }
    }
    tasks
}

/// Which agent of [`listed`] the tray's first row shows.
pub fn first(focus: Option<usize>) -> usize {
    focus.map_or(0, |f| f.saturating_sub(MOST_ROWS - 1))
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
    let listed = if focus.is_some() { choices(infos, main) } else { listed(infos, main) };
    let first = self::first(focus);
    let mut lines: Vec<Line> = listed
        .iter()
        .enumerate()
        .skip(first)
        .take(MOST_ROWS)
        .map(|(i, a)| row(a, focus == Some(i), a.id == view, a.id == main, tick, width))
        .collect();
    let more = listed.len().saturating_sub(first + MOST_ROWS);
    if more > 0 {
        lines.push(Line::styled(format!("    +{more} more"), style::dim()));
    }
    lines
}

/// One row of the task list: pointer, glyph and name, the detail at the right when it fits.
fn row(a: &AgentInfo, selected: bool, viewed: bool, is_main: bool, tick: usize, width: usize) -> Line {
    let (glyph, color) = if is_main { main_glyph(a.status, tick) } else { glyph(a.status, tick) };
    // ❯ is the row ↓ moved to; ● the conversation on screen.
    let pointer = if selected {
        "❯ "
    } else if viewed {
        "● "
    } else {
        "  "
    };
    let indent = if a.parent.is_some() { "  " } else { "" };
    let name_tone = match (selected, viewed) {
        (true, _) => style::fg(style::accent_soft()),
        (false, true) => style::bold(),
        (false, false) => style::plain(),
    };
    let name = if is_main {
        "main conversation".to_string()
    } else {
        let title = a.name.split_whitespace().collect::<Vec<_>>().join(" ");
        if a.attempt > 1 { format!("{} attempts · {title}", a.attempt) } else { title }
    };
    let mut line = Line::new(vec![
        span(pointer, style::fg(style::accent())),
        span(format!("{indent}{glyph} "), style::fg(color)),
        span(name, name_tone),
    ]);
    let detail = if is_main { main_detail(a) } else { detail(a) };
    let used = line.width() + crate::text::width(&detail);
    if used >= width {
        return line.truncated(width);
    }
    let room = width - used;
    line.push(" ".repeat(room), style::plain());
    line.push(detail, style::dim());
    line.truncated(width)
}

/// The sign and colour of an agent's status; the running one spins with `tick`.
fn glyph(status: AgentStatus, tick: usize) -> (&'static str, crossterm::style::Color) {
    match status {
        AgentStatus::Running => (SPINNER[tick % SPINNER.len()], style::accent()),
        AgentStatus::WaitingForYou => ("⏸", style::warning()),
        AgentStatus::Idle => ("·", style::dim_color()),
        AgentStatus::Done => ("✓", style::success()),
        AgentStatus::Stuck | AgentStatus::Failed => ("✗", style::error()),
        AgentStatus::Cancelled => ("✗", style::dim_color()),
    }
}

/// The main conversation's mark: ◆, spinning while it works.
fn main_glyph(status: AgentStatus, tick: usize) -> (&'static str, crossterm::style::Color) {
    match status {
        AgentStatus::Running => (SPINNER[tick % SPINNER.len()], style::accent()),
        AgentStatus::WaitingForYou => ("⏸", style::warning()),
        _ => ("◆", style::accent()),
    }
}

/// `idle`, `working` or `waiting for you`.
fn main_detail(a: &AgentInfo) -> String {
    let state = match a.status {
        AgentStatus::Running => "working",
        AgentStatus::WaitingForYou => "waiting for you",
        _ => "idle",
    };
    format!("{state} ")
}

/// `2m 13s · 3 calls · ↓ 1.2k` and what it waits for.
fn detail(a: &AgentInfo) -> String {
    let elapsed = a.elapsed.or_else(|| a.started.map(|s| s.elapsed())).unwrap_or_default();
    let state = match a.status {
        AgentStatus::WaitingForYou => "needs you · ",
        _ => "",
    };
    // (What it does now, so that a long task shows it is alive and where it is: the screen redraws as it spins.)
    let doing = match a.doing.trim() {
        line if a.status == AgentStatus::Running && !line.is_empty() => {
            let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
            let shown: String = line.chars().take(DOING).collect();
            format!("{shown}{} · ", if line.chars().count() > DOING { "…" } else { "" })
        }
        _ => String::new(),
    };
    let mut text = format!("{state}{doing}{}", clock(elapsed));
    if !a.command && a.model_calls > 0 {
        text.push_str(&format!(" · {} call{}", a.model_calls, if a.model_calls == 1 { "" } else { "s" }));
    }
    if !a.command && a.tokens_received > 0 {
        text.push_str(&format!(" · ↓ {}", thousands(a.tokens_received).to_lowercase()));
    }
    text.push(' ');
    text
}

/// A duration for a row: seconds, or minutes and seconds.
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s == 0 {
        "<1s".into()
    } else if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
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
            command: false,
            retryable: false,
            attempt: 1,
            previous: None,
            next: None,
            quiet: false,
            started: None,
            elapsed: Some(Duration::from_secs(75)),
            model_calls: 2,
            tokens_received: 1200,
            doing: String::new(),
        }
    }

    #[test]
    fn only_finished_user_tasks_can_be_replayed() {
        let mut task = agent(1, "check", AgentStatus::Failed, None);
        task.model_calls = 0;
        task.tokens_received = 0;
        assert_eq!(detail(&task), "1m 15s ");
        assert!(!task.can_retry());
        task.retryable = true;
        assert!(task.can_retry());
        task.status = AgentStatus::Running;
        assert!(!task.can_retry());
    }

    #[test]
    fn a_working_agent_shows_what_it_does_now_and_a_finished_one_does_not() {
        let working = AgentInfo {
            doing: "Shell(cargo test -q --workspace --locked)".into(),
            ..agent(1, "x", AgentStatus::Running, None)
        };
        let text = row(&working, false, false, false, 0, 120).text();
        assert!(
            text.contains("Shell(cargo test -q --worksp…") && text.ends_with("1m 15s · 2 calls · ↓ 1.2k "),
            "{text}"
        );
        let done = AgentInfo { status: AgentStatus::Done, ..working };
        assert!(!row(&done, false, false, false, 0, 120).text().contains("Shell("));
    }

    #[test]
    fn a_command_that_made_way_for_a_message_is_listed_only_once_the_turn_has_ended() {
        let command = AgentInfo { command: true, quiet: true, ..agent(2, "make", AgentStatus::Running, Some(1)) };
        let at_work = [agent(1, "main", AgentStatus::Running, None), command.clone()];
        assert!(listed(&at_work, 1).is_empty(), "the turn goes back to it by itself");
        let ended = [agent(1, "main", AgentStatus::Idle, None), command.clone()];
        assert_eq!(listed(&ended, 1).len(), 2, "left running: the person's to see and to stop");
        let sent = AgentInfo { quiet: false, ..command };
        assert_eq!(listed(&[agent(1, "main", AgentStatus::Running, None), sent], 1).len(), 2, "sent by their key");
    }

    #[test]
    fn rows_fit_the_width_and_children_sit_under_their_parent() {
        let infos = vec![
            agent(0, "main", AgentStatus::Idle, None),
            agent(1, "review: Review the changes.", AgentStatus::Stuck, None),
            agent(2, "fix: make the check pass", AgentStatus::WaitingForYou, None),
            agent(3, "fix: unit 1", AgentStatus::Running, Some(2)),
        ];
        let lines = rows(&infos, 0, 0, Some(2), 0, 60);
        let texts: Vec<String> = lines.iter().map(Line::text).collect();
        assert_eq!(texts.len(), 4);
        assert!(texts[0].starts_with("● ◆ main conversation"), "{}", texts[0]);
        assert!(texts[0].contains("idle") && !texts[0].contains("shown"), "{}", texts[0]);
        assert!(texts[1].starts_with("  ✗ review: Review the changes."), "{}", texts[1]);
        assert!(texts[2].starts_with("❯ ⏸ fix: make the check pass"), "{}", texts[2]);
        assert!(texts[3].starts_with("    ⠋ fix: unit 1"), "{}", texts[3]);
        assert!(texts[1].ends_with("1m 15s · 2 calls · ↓ 1.2k "), "{}", texts[1]);
        // Viewing an agent: main is how to get back, and the agent is the one shown.
        let away: Vec<String> = rows(&infos, 0, 2, None, 0, 100).iter().map(Line::text).collect();
        assert!(away[0].starts_with("  ◆") && away[2].starts_with("● ⏸ fix: make the check pass"), "{away:?}");
        assert!(listed(&infos[..1], 0).is_empty(), "no agents: no tray, no main row");
        assert!(lines.iter().all(|l| l.width() <= 60));
        let narrow = rows(&infos, 0, 0, None, 0, 20);
        assert!(narrow.iter().all(|l| l.width() <= 20));
    }

    #[test]
    fn many_agents_show_four_and_how_many_more() {
        let infos: Vec<AgentInfo> =
            (1..=7).map(|i| agent(i, &format!("chat: {i}"), AgentStatus::Running, None)).collect();
        let texts: Vec<String> = rows(&infos, 1, 1, None, 0, 80).iter().map(Line::text).collect();
        assert_eq!(texts.len(), 5);
        assert_eq!(texts[4].trim(), "+3 more");
        let focused: Vec<String> = rows(&infos, 1, 1, Some(6), 0, 80).iter().map(Line::text).collect();
        assert!(focused.iter().any(|t| t.starts_with("❯ ⠋ chat: 7")), "{focused:?}");
    }

    #[test]
    fn a_remaining_agent_is_shown_by_task_without_its_registry_number() {
        let infos = vec![
            agent(0, "main", AgentStatus::Running, None),
            agent(1, "Shell(sleep 280)", AgentStatus::Done, None),
            agent(3, "Shell(sleep 290)", AgentStatus::Done, None),
            agent(4, "Shell(sleep 300)", AgentStatus::Running, None),
        ];
        let texts: Vec<String> = rows(&infos, 0, 0, None, 0, 80).iter().map(Line::text).collect();
        assert!(texts[1].starts_with("  ⠋ Shell(sleep 300)"), "{texts:?}");
    }

    #[test]
    fn an_agent_that_is_done_leaves_the_tray_and_one_that_did_not_finish_stays() {
        let infos = vec![
            agent(1, "main", AgentStatus::Idle, None),
            agent(2, "review: all", AgentStatus::Done, None),
            agent(3, "review: a.rs", AgentStatus::Done, Some(2)),
            agent(4, "review: b.rs", AgentStatus::Running, Some(2)),
            agent(5, "fix: c", AgentStatus::Stuck, None),
            agent(6, "chat: d", AgentStatus::Cancelled, None),
        ];
        let names = |infos: &[AgentInfo]| listed(infos, 1).iter().map(|a| a.id).collect::<Vec<_>>();
        // (A parent is listed while one of its own is at work.)
        assert_eq!(names(&infos), [1, 2, 4, 5]);
        let mut over = infos.clone();
        over[3].status = AgentStatus::Done;
        assert_eq!(names(&over), [1, 5]);
        over[4].status = AgentStatus::Done;
        assert!(names(&over).is_empty(), "nothing at work: no tray");
        assert_eq!(choices(&over, 1).iter().map(|a| a.id).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
        assert!(rows(&over, 1, 1, Some(2), 0, 80)[2].text().starts_with("❯ "));
    }
}
