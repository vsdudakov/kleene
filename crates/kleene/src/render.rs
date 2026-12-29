//! How events look once they are finished and printed into the scrollback:
//! `⏺ Tool(args)` with its result under `  ⎿  `, diffs in red and green,
//! answers as markdown, reasoning collapsed to one line.

use crate::markdown;
use crate::text::{Line, span, style};
use crossterm::style::Color;
use kleene_core::events::{Event, Status, Stop, Tone, TurnResult};
use kleene_core::tools::{Diff, View};

const RESULT_LINES: usize = 4;
const DIFF_LINES: usize = 16;
/// The most lines of a result or a diff opened by a click.
const OPEN_LINES: usize = 2000;
const RESULT_MARK: &str = "  ⎿  ";
const UNDER: &str = "     ";

#[derive(Clone, Copy, Default)]
pub struct Options {
    /// Reasoning in full instead of one line.
    pub reasoning: bool,
    /// Keys can change what is shown (the interactive UI).
    pub interactive: bool,
    /// A click opens what is shown in short (the UI's own screen): said where something is left out.
    pub folds: bool,
}

/// The lines an event leaves in the scrollback; most events leave none.
pub fn event(event: &Event, options: Options) -> Vec<Line> {
    match event {
        Event::Thought { text, seconds } => thought(text, *seconds, options),
        // (What an answer says aloud, where the voice asked for it, reads as its last lines.)
        // (Dictated words that were no request: nothing to show but that.)
        Event::Answer { text } if crate::voice::talk::is_aside(text) => note(Tone::Info, "Not a request: left alone."),
        Event::Answer { text } => answer(&shown(&crate::voice::talk::without_aside(text))),
        // (The task list is shown above the input, as it is now: not again in the conversation at each change.)
        Event::ToolFinished { ok: true, view: View::Checklist(..), .. } if options.interactive => Vec::new(),
        Event::ToolFinished { title, ok, view } => tool(title, *ok, view, shown_lines(options)),
        Event::Note { tone, text } => note(*tone, text),
        // (What a background agent was told. The person's own messages the interface prints as they were typed.)
        Event::Heard { text, .. } | Event::Earlier { user: true, text } => user(text),
        Event::Earlier { text, .. } => answer(&shown(text)),
        Event::QuestionAsked { question, .. } => answer(question),
        Event::PlanAsked { plan, .. } => answer(plan),
        Event::TurnFinished { result } => finished(result, options),
        // (A background agent's: its finished tools and its end, under its number.)
        Event::Agent { agent, event } => match event.as_ref() {
            Event::ToolFinished { ok: true, view: View::Checklist(..), .. } if options.interactive => Vec::new(),
            Event::ToolFinished { title, ok, view } => {
                tool(&format!("{agent} · {title}"), *ok, view, shown_lines(options))
            }
            Event::TurnFinished { result } => {
                let word = if result.status == Status::Done { "finished" } else { "stopped" };
                note(Tone::Info, &format!("Agent {agent} {word}."))
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// How many lines of a result and of a diff are shown, and what is said of the rest.
#[derive(Clone, Copy)]
pub struct Shown {
    result: usize,
    diff: usize,
    /// A click opens and closes it: `▸` marks what is left out, `▾` where it ends once open.
    folds: bool,
}

/// In short, as the conversation shows a result.
fn shown_lines(options: Options) -> Shown {
    Shown { result: RESULT_LINES, diff: DIFF_LINES, folds: options.folds }
}

/// The row that says `more` lines are left out.
fn left_out(more: usize, shown: Shown) -> Line {
    let mark = if shown.folds { "▸" } else { "…" };
    result_line(UNDER, &format!("{mark} +{more} lines"), style::dim())
}

/// The event in full, where [`event`] shows it in short: what a click on it opens.
pub fn unfolded(event: &Event, options: Options) -> Option<Vec<Line>> {
    let open = Shown { result: OPEN_LINES, diff: OPEN_LINES, folds: false };
    // (Its last row says that it closes again.)
    let opened = |title: &str, ok: bool, view: &View| {
        let mut lines = tool(title, ok, view, open);
        lines.insert(lines.len() - 1, result_line(UNDER, "▾ less", style::dim()));
        lines
    };
    let longer = |view: &View| match view {
        View::Lines(all) => all.iter().filter(|l| !l.trim().is_empty()).count() > RESULT_LINES,
        View::Diff(diff) => diff.added.len() + diff.removed.len() > DIFF_LINES,
        View::Summary(_) | View::Checklist(..) => false,
    };
    match event {
        Event::Thought { text, seconds } if !options.reasoning => {
            Some(thought(text, *seconds, Options { reasoning: true, ..options }))
        }
        Event::ToolFinished { title, ok, view } if longer(view) => Some(opened(title, *ok, view)),
        Event::Agent { agent, event } => match event.as_ref() {
            Event::ToolFinished { title, ok, view } if longer(view) => {
                Some(opened(&format!("{agent} · {title}"), *ok, view))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Lines word-wrapped for a terminal `columns` wide, with a right margin of two.
pub fn wrap(lines: &[Line], columns: usize) -> Vec<Line> {
    let room = columns.saturating_sub(2);
    lines.iter().flat_map(|l| l.word_wrapped(room)).collect()
}

/// What the person wrote, on their background, `> ` before its first line.
pub fn user(text: &str) -> Vec<Line> {
    let bg = style::on(style::plain(), style::user_bg());
    let mut lines: Vec<Line> = text
        .lines()
        .enumerate()
        .map(|(i, l)| Line::styled(format!("{}{l} ", if i == 0 { "> " } else { "  " }), bg))
        .collect();
    if lines.is_empty() {
        lines.push(Line::styled("> ", bg));
    }
    lines.push(Line::default());
    lines
}

/// The model's reasoning: one line of how long it took, or its text when reasoning is shown.
fn thought(text: &str, seconds: f64, options: Options) -> Vec<Line> {
    if !options.reasoning {
        let hint = match (options.interactive, options.folds) {
            (true, true) => " ▸",
            (true, false) => " (ctrl+o to show latest reasoning)",
            (false, _) => "",
        };
        return vec![Line::styled(format!("∴ Thought for {seconds:.0}s{hint}"), style::dim()), Line::default()];
    }
    let mut lines = vec![Line::styled("∴ Thinking…", style::dim())];
    lines.extend(
        text.lines()
            .map(|l| Line::styled(format!("  {l}"), style::with(style::dim(), crossterm::style::Attribute::Italic))),
    );
    lines.push(Line::default());
    lines
}

/// The model's answer, as markdown under its mark.
fn answer(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    for (i, line) in markdown::render(text).into_iter().enumerate() {
        let mut out = Line::plain(if i == 0 { "⏺ " } else { "  " });
        out.spans.extend(line.spans);
        lines.push(out);
    }
    lines.push(Line::default());
    lines
}

/// A tool call's first line: the mark in `color`, the name bold, its arguments dim.
pub fn tool_header(title: &str, color: Color) -> Line {
    let (name, args) = title.split_once('(').map_or((title, ""), |(n, a)| (n, a));
    let mut line = Line::styled("⏺ ", style::fg(color));
    line.push(name, style::bold());
    if !args.is_empty() {
        line.push(format!("({args}"), style::dim());
    }
    line
}

/// A finished tool call: its header, green or red, then its result.
fn tool(title: &str, ok: bool, view: &View, shown: Shown) -> Vec<Line> {
    let mut lines = vec![tool_header(title, if ok { style::success() } else { style::error() })];
    lines.extend(view_shown(view, ok, shown));
    lines.push(Line::default());
    lines
}

/// A tool's result as lines, as long as the default options show it.
pub fn view_lines(view: &View, ok: bool) -> Vec<Line> {
    view_shown(view, ok, shown_lines(Options::default()))
}

/// A tool's result as lines, no more of them than `most`; in red when it failed.
fn view_shown(view: &View, ok: bool, most: Shown) -> Vec<Line> {
    let tone = if ok { style::dim() } else { style::fg(style::error()) };
    match view {
        View::Summary(s) => vec![result_line(RESULT_MARK, s, tone)],
        View::Lines(all) => {
            let shown: Vec<&String> = all.iter().filter(|l| !l.trim().is_empty()).collect();
            let mut lines: Vec<Line> = shown
                .iter()
                .take(most.result)
                .enumerate()
                .map(|(i, l)| result_line(if i == 0 { RESULT_MARK } else { UNDER }, l, tone))
                .collect();
            if lines.is_empty() {
                lines.push(result_line(RESULT_MARK, "(no output)", style::dim()));
            }
            if shown.len() > most.result {
                lines.push(left_out(shown.len() - most.result, most));
            }
            lines
        }
        View::Diff(diff) => diff_shown(diff, most),
        View::Checklist(items, _) => checklist(items),
    }
}

/// The model's task list: `☒ done` and `☐ to do`.
pub fn checklist(items: &[(String, bool)]) -> Vec<Line> {
    items
        .iter()
        .enumerate()
        .map(|(i, (text, done))| {
            let mark = if *done { "☒ " } else { "☐ " };
            let tone =
                if *done { style::with(style::dim(), crossterm::style::Attribute::CrossedOut) } else { style::plain() };
            Line::new(vec![
                span(if i == 0 { RESULT_MARK } else { UNDER }, style::dim()),
                span(mark, style::fg(style::accent_soft())),
                span(text.clone(), tone),
            ])
        })
        .collect()
}

/// One line of a result: a dim prefix, then the text without its trailing spaces.
fn result_line(prefix: &str, text: &str, tone: crossterm::style::ContentStyle) -> Line {
    Line::new(vec![span(prefix, style::dim()), span(text.trim_end(), tone)])
}

/// An edit: its counts, then its removed and added lines, numbered when the first line is known.
fn diff_shown(diff: &Diff, most: Shown) -> Vec<Line> {
    let (a, r) = (diff.added.len(), diff.removed.len());
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let head = format!("Updated {} with {} and {}", diff.path, plural(a, "addition"), plural(r, "removal"));
    let mut lines = vec![result_line(RESULT_MARK, &head, style::dim())];
    let number = |offset: usize| {
        if diff.first_line == 0 { "    ".to_string() } else { format!("{:>4}", diff.first_line + offset) }
    };
    let rows = diff
        .removed
        .iter()
        .enumerate()
        .map(|(i, l)| (number(i), '-', l, style::removed_bg()))
        .chain(diff.added.iter().enumerate().map(|(i, l)| (number(i), '+', l, style::added_bg())));
    let total = a + r;
    for (n, sign, text, bg) in rows.take(most.diff) {
        lines.push(Line::new(vec![
            span(UNDER, style::plain()),
            span(format!("{n} "), style::dim()),
            span(format!("{sign} {text}"), style::on(style::plain(), bg)),
        ]));
    }
    if total > most.diff {
        lines.push(left_out(total - most.diff, most));
    }
    lines
}

/// A note in the colour of its tone, under the result's mark.
fn note(tone: Tone, text: &str) -> Vec<Line> {
    let color = match tone {
        Tone::Info => style::dim(),
        Tone::Warning => style::fg(style::warning()),
        Tone::Error => style::fg(style::error()),
    };
    let mut lines: Vec<Line> = text
        .lines()
        .enumerate()
        .map(|(i, l)| Line::new(vec![span(if i == 0 { RESULT_MARK } else { UNDER }, style::dim()), span(l, color)]))
        .collect();
    lines.push(Line::default());
    lines
}

/// The end of a turn: why it stopped or failed, when it did, and what it took.
fn finished(result: &TurnResult, options: Options) -> Vec<Line> {
    let mut lines = Vec::new();
    match (result.status, result.stop) {
        (Status::Done, _) => {}
        (Status::Stopped, Some(Stop::Cancelled)) => {
            lines.push(Line::styled("Interrupted by you.", style::fg(style::warning())));
        }
        (Status::Stopped | Status::Failed, _) => {
            let word = if result.status == Status::Failed { "Failed: " } else { "Stopped: " };
            let mut l = Line::styled(word, style::fg(style::error()));
            let mut reason = result.reason.as_deref().unwrap_or_default();
            if options.interactive {
                reason = reason.strip_prefix("the model server reported an error: ").unwrap_or(reason);
            }
            l.push(reason, style::plain());
            lines.push(l);
        }
    }
    if !options.interactive
        || result.status != Status::Failed
        || result.stats.elapsed_ms >= 1000
        || !result.files_changed.is_empty()
    {
        lines.push(stats_line(result, options));
    }
    lines.push(Line::default());
    lines
}

/// What the turn took. For the person at the screen: how long, and how many files it changed. With no one there
/// (a log, a script's output): the model's calls and the tokens too.
fn stats_line(result: &TurnResult, options: Options) -> Line {
    let s = &result.stats;
    let seconds = s.elapsed_ms as f64 / 1000.0;
    if options.interactive {
        let files = match result.files_changed.len() {
            0 => String::new(),
            1 => " · 1 file changed".into(),
            n => format!(" · {n} files changed"),
        };
        return Line::styled(format!("✻ {seconds:.1}s{files}"), style::dim());
    }
    let calls = if s.model_calls == 1 { "1 model call".to_string() } else { format!("{} model calls", s.model_calls) };
    // (Where the model said what its calls cost.)
    let cost = s.cost_usd.map(|usd| format!(" · ${usd:.4}")).unwrap_or_default();
    Line::styled(format!("✻ {seconds:.1}s · {calls} · {} tokens sent{cost}", thousands(s.tokens_sent)), style::dim())
}

/// `4100` → `4.1K`.
pub fn thousands(n: u64) -> String {
    if n < 1000 { n.to_string() } else { format!("{:.1}K", n as f64 / 1000.0) }
}

/// An answer as it is shown: what it has for the voice alone (`<say>…</say>`, said and printed as said)
/// is left out, unless that is all there is.
fn shown(text: &str) -> String {
    let (mut out, mut left) = (String::new(), text);
    while let Some(start) = left.find("<say>") {
        out.push_str(&left[..start]);
        left = left[start..].find("</say>").map_or("", |end| &left[start + end + "</say>".len()..]);
    }
    out.push_str(left);
    if out.trim().is_empty() { text.replace("<say>", "").replace("</say>", "") } else { out.trim_end().to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(lines: &[Line]) -> Vec<String> {
        lines.iter().map(Line::text).collect()
    }

    #[test]
    fn a_quick_failure_keeps_the_action_and_any_changes() {
        let mut result = TurnResult {
            turn: "1".into(),
            status: Status::Failed,
            stop: None,
            reason: Some("the model server reported an error: Run claude in another terminal".into()),
            answer: String::new(),
            files_changed: Vec::new(),
            stats: kleene_core::events::Stats::default(),
        };
        let screen = Options { interactive: true, ..Options::default() };
        assert_eq!(texts(&finished(&result, screen)), ["Failed: Run claude in another terminal", ""]);
        let log = texts(&finished(&result, Options::default()));
        assert!(log[0].contains("the model server reported an error"));
        assert!(log[1].contains("0 model calls"));
        result.files_changed.push("a.rs".into());
        assert!(texts(&finished(&result, screen))[1].contains("1 file changed"));
    }

    #[test]
    fn a_tool_shows_its_first_lines_and_how_many_more() {
        let view = View::Lines((1..=7).map(|i| format!("line {i}")).collect());
        let event = Event::ToolFinished { title: "Shell(cargo test -q)".into(), ok: true, view };
        let screen = Options { reasoning: false, interactive: true, folds: true };
        assert_eq!(
            texts(&super::event(&event, Options::default())),
            [
                "⏺ Shell(cargo test -q)",
                "  ⎿  line 1",
                "     line 2",
                "     line 3",
                "     line 4",
                "     … +3 lines",
                ""
            ]
        );
        // (Where a click opens it, that is said, and all of it is what the click shows.)
        assert_eq!(texts(&super::event(&event, screen))[5], "     ▸ +3 lines");
        let full = texts(&unfolded(&event, screen).unwrap());
        assert_eq!(full[7..], ["     line 7", "     ▾ less", ""]);
        let short = Event::ToolFinished { title: "Read(a)".into(), ok: true, view: View::Lines(vec!["x".into()]) };
        assert!(unfolded(&short, screen).is_none(), "nothing of it is left out");
    }

    #[test]
    fn the_task_list_is_not_printed_into_the_conversation_where_it_is_shown_above_the_input() {
        let view = View::Checklist(vec![("read".into(), true), ("fix".into(), false)], None);
        let event = Event::ToolFinished { title: "Tasks".into(), ok: true, view };
        assert!(super::event(&event, Options { interactive: true, ..Options::default() }).is_empty());
        assert_eq!(super::event(&event, Options::default()).len(), 4, "with no one at the screen it is");
    }

    #[test]
    fn a_diff_numbers_its_lines() {
        let diff = Diff {
            path: "src/a.rs".into(),
            first_line: 12,
            removed: vec!["old".into()],
            added: vec!["new".into(), "more".into()],
        };
        assert_eq!(
            texts(&diff_shown(&diff, shown_lines(Options::default()))),
            [
                "  ⎿  Updated src/a.rs with 2 additions and 1 removal",
                "       12 - old",
                "       12 + new",
                "       13 + more"
            ]
        );
    }

    #[test]
    fn reasoning_collapses_and_counts_read_well() {
        assert_eq!(
            texts(&thought("a\nb", 3.2, Options { reasoning: false, interactive: true, folds: false }))[0],
            "∴ Thought for 3s (ctrl+o to show latest reasoning)"
        );
        assert_eq!(texts(&thought("a\nb", 3.2, Options { reasoning: true, interactive: true, folds: false })).len(), 4);
        assert_eq!(thousands(4100), "4.1K");
        assert_eq!(texts(&answer("**Готово**"))[0], "⏺ Готово");
    }

    #[test]
    fn what_is_for_the_voice_alone_is_not_shown_twice() {
        assert_eq!(shown("Fixed `a.rs`.\n\n<say>Починил.</say>"), "Fixed `a.rs`.");
        assert_eq!(shown("<say>Починил.</say>"), "Починил.", "all there is, is shown");
        assert_eq!(shown("No voice here."), "No voice here.");
    }
}
