//! Drawing the live area from the UI's state: the running tool, the spinner,
//! the input box or the permission box, and the footer or the command list.

use super::boxes;
use super::input::Editor;
use crate::render;
use crate::text::{Line, span, style};
use kleene_core::Mode;
use kleene_core::events::Phase;
use kleene_core::model::Effort;
use kleene_core::tools::{Effect, ToolView};
use std::time::{Duration, Instant};

const SPINNER: &[&str] = &["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"];

pub struct Busy {
    pub started: Instant,
    /// Tokens of the calls before this one in the run.
    pub earlier_tokens: u64,
    pub tokens: u64,
    pub phase: Phase,
    pub tool: Option<String>,
    /// Since when the run waits for the person's answer.
    pub waiting_since: Option<Instant>,
    /// Time already spent waiting, left out of the clock.
    pub waited: Duration,
}

impl Busy {
    pub fn new() -> Busy {
        Busy {
            started: Instant::now(),
            earlier_tokens: 0,
            tokens: 0,
            phase: Phase::Thinking,
            tool: None,
            waiting_since: None,
            waited: Duration::ZERO,
        }
    }

    /// The run's time, not counting the time it waited for the person.
    pub fn working(&self) -> Duration {
        let waiting = self.waiting_since.map_or(Duration::ZERO, |at| at.elapsed());
        self.started.elapsed().saturating_sub(self.waited + waiting)
    }

    pub fn wait(&mut self) {
        self.waiting_since.get_or_insert_with(Instant::now);
    }

    pub fn answered(&mut self) {
        if let Some(at) = self.waiting_since.take() {
            self.waited += at.elapsed();
        }
    }
}

pub struct Permission {
    pub id: u64,
    pub title: String,
    pub question: String,
    pub effect: Effect,
    pub preview: Option<ToolView>,
    pub selected: usize,
}

impl Permission {
    pub fn choices(&self) -> [String; 3] {
        let always = match self.effect {
            Effect::Execute => {
                let command = self.title.split_once('(').map_or("", |(_, c)| c.trim_end_matches(')'));
                format!("Yes, and don't ask again for {command}")
            }
            _ => "Yes, allow all edits during this session".to_string(),
        };
        ["Yes".to_string(), always, "No, and tell kleene what to do differently (esc)".to_string()]
    }
}

pub struct View<'a> {
    pub width: u16,
    pub tick: usize,
    pub editor: &'a Editor,
    pub busy: Option<&'a Busy>,
    pub permission: Option<&'a Permission>,
    pub person: Option<&'a str>,
    pub mode: Mode,
    pub effort: Effort,
    pub help: bool,
    pub popup: usize,
    pub flash: Option<&'a str>,
    /// The agents tray's rows, already laid out.
    pub tray: Vec<Line>,
    /// How many agents there are besides the main conversation.
    pub agents: usize,
    /// What the input could be completed to: (insert, about).
    pub suggestions: Vec<(String, String)>,
    /// The running agent's task list, shown above the input.
    pub tasks: Vec<(String, bool)>,
    /// Messages typed while the agent in view works, in the order they go.
    pub queued: &'a [String],
}

/// Queued messages listed above the input; the rest counted.
const MOST_QUEUED: usize = 3;

/// The rows of the live area and the cursor's place among them.
pub fn frame(v: &View<'_>) -> super::live::Frame {
    let width = usize::from(v.width.max(20)) - 1;
    let mut rows = Vec::new();
    if !v.tasks.is_empty() {
        rows.extend(crate::render::checklist(&v.tasks));
    }
    if let Some(b) = v.busy {
        rows.extend(busy_rows(b, v.tick, width));
    }
    for text in v.queued.iter().take(MOST_QUEUED) {
        let first = text.lines().next().unwrap_or_default();
        let mut row = Line::styled(format!("> {first}"), style::plain());
        let room = width.saturating_sub(row.width() + 9);
        if room == 0 {
            row = row.truncated(width.saturating_sub(9));
        }
        row.push("  · queued", style::dim());
        rows.push(row);
    }
    if v.queued.len() > MOST_QUEUED {
        rows.push(Line::styled(format!("  +{} more queued", v.queued.len() - MOST_QUEUED), style::dim()));
    }
    let mut cursor = (0, 0);
    if let Some(p) = v.permission {
        rows.extend(permission_box(p, width));
    } else {
        let top = rows.len();
        let (input, (r, c)) = input_box(v, width);
        rows.extend(input);
        cursor = ((top + r) as u16, c as u16);
    }
    rows.extend(v.tray.iter().cloned());
    rows.extend(footer(v, width));
    let rows = rows.into_iter().map(|r| r.truncated(width)).collect();
    if v.permission.is_some() {
        cursor = (0, 0);
    }
    super::live::Frame { rows, cursor }
}

fn busy_rows(b: &Busy, tick: usize, width: usize) -> Vec<Line> {
    let mut rows = Vec::new();
    let waiting = b.waiting_since.is_some();
    if let Some(tool) = &b.tool {
        let color = if waiting || tick % 10 < 5 { style::accent() } else { style::dim_color() };
        rows.push(render::tool_header(tool, color));
    }
    if waiting {
        let mut line = Line::styled("⏸ ", style::fg(style::accent()));
        line.push("Waiting for your answer…", style::fg(style::accent()));
        line.push(format!(" ({}s working)", b.working().as_secs()), style::dim());
        rows.push(line.truncated(width));
        rows.push(Line::default());
        return rows;
    }
    let verb = match (&b.tool, b.phase) {
        (Some(_), _) => "Running…",
        (None, Phase::Thinking) => "Thinking…",
        (None, Phase::Writing) => "Writing…",
        (None, Phase::Calling) => "Calling tools…",
    };
    let secs = b.working().as_secs();
    let tokens = render::thousands(b.earlier_tokens + b.tokens).to_lowercase();
    let mut line = Line::styled(format!("{} ", SPINNER[tick % SPINNER.len()]), style::fg(style::accent()));
    line.push(verb, style::fg(style::accent()));
    line.push(format!(" ({secs}s · ↓ {tokens} tokens · esc to interrupt)"), style::dim());
    rows.push(line.truncated(width));
    rows.push(Line::default());
    rows
}

/// The input box and the cursor's row and column within it.
fn input_box(v: &View<'_>, width: usize) -> (Vec<Line>, (usize, usize)) {
    let inner = width.saturating_sub(8).max(1);
    let (cursor_line, cursor_col) = v.editor.position();
    let mut content = Vec::new();
    let mut cursor = (1, 4);
    if v.editor.is_empty() {
        let hint = v.person.map_or("", |_| "type your answer").to_string();
        content.push(Line::new(vec![span("> ", style::plain()), span(hint, style::dim())]));
    }
    for (i, text) in v.editor.lines().iter().enumerate() {
        if v.editor.is_empty() {
            break;
        }
        let wrapped = Line::plain(*text).wrapped(inner);
        if i == cursor_line {
            let (r, c) = (cursor_col / inner, cursor_col % inner);
            cursor = (1 + content.len() + r.min(wrapped.len().saturating_sub(1)), 4 + c);
        }
        for (j, row) in wrapped.into_iter().enumerate() {
            let prompt = if i == 0 && j == 0 { "> " } else { "  " };
            let mut line = Line::plain(prompt);
            line.spans.extend(row.spans);
            content.push(line);
        }
    }
    (boxes::boxed(content, Some(width), style::fg(style::accent())), cursor)
}

fn permission_box(p: &Permission, width: usize) -> Vec<Line> {
    let kind = match p.effect {
        Effect::Execute => "Shell command",
        _ => "Edit file",
    };
    let mut content = vec![Line::styled(kind, style::bold()), Line::default()];
    if let Some(view) = &p.preview {
        content.extend(render::view_lines(view, true).into_iter().skip(1).take(12));
    } else {
        let subject = p.title.split_once('(').map_or(p.title.as_str(), |(_, s)| s.strip_suffix(')').unwrap_or(s));
        content.push(Line::plain(format!("  {subject}")));
    }
    content.push(Line::default());
    content.push(Line::plain(p.question.clone()));
    for (i, choice) in p.choices().iter().enumerate() {
        let chosen = i == p.selected;
        let mark = if chosen { "❯ " } else { "  " };
        let tone = if chosen { style::fg(style::accent_soft()) } else { style::plain() };
        content.push(Line::new(vec![span(mark, tone), span(format!("{}. {choice}", i + 1), tone)]));
    }
    boxes::boxed(content, Some(width), style::fg(style::accent()))
}

fn footer(v: &View<'_>, width: usize) -> Vec<Line> {
    if !v.suggestions.is_empty() && v.permission.is_none() {
        let width = v.suggestions.iter().map(|(s, _)| crate::text::width(s)).max().unwrap_or(0).min(40) + 2;
        return v
            .suggestions
            .iter()
            .enumerate()
            .map(|(i, (insert, about))| {
                let chosen = i == v.popup % v.suggestions.len();
                let tone = if chosen { style::fg(style::accent_soft()) } else { style::dim() };
                let pad = width.saturating_sub(crate::text::width(insert));
                Line::new(vec![span(format!("  {insert}{}", " ".repeat(pad)), tone), span(about.clone(), style::dim())])
            })
            .collect();
    }
    if v.help {
        return SHORTCUTS.iter().map(|s| Line::styled(format!("  {s}"), style::dim())).collect();
    }
    let agents = match v.agents {
        0 => String::new(),
        1 => "1 agent · ↓ to manage · ".into(),
        n => format!("{n} agents · ↓ to manage · "),
    };
    let right = format!("{agents}effort {} ", v.effort);
    let room = width.saturating_sub(crate::text::width(&right) + 1);
    let full = left_of(v, false);
    let left = if full.width() <= room { full } else { left_of(v, true).truncated(room.saturating_sub(1)) };
    let gap = width.saturating_sub(left.width() + crate::text::width(&right));
    let mut line = left;
    line.push(" ".repeat(gap), style::plain());
    line.push(right, style::dim());
    vec![line]
}

/// The footer's left part; `short` leaves out the explanations.
fn left_of(v: &View<'_>, short: bool) -> Line {
    let line = |text: &str, tone| if short { Line::styled(format!("  {text}"), tone) } else { mode_line(text, tone) };
    match (v.flash, v.mode) {
        (Some(f), _) => Line::styled(format!("  {f}"), style::fg(style::warning())),
        (None, Mode::Ask) => Line::styled("  ? for shortcuts", style::dim()),
        (None, Mode::AcceptEdits) => line("⏵⏵ auto-accept edits on", style::fg(style::accent_soft())),
        (None, Mode::Plan) => line("⏸ plan mode on", style::fg(style::success())),
        (None, Mode::Auto) if short => line("⏵⏵ auto mode on", style::fg(style::warning())),
        (None, Mode::Auto) => line("⏵⏵ auto mode on — runs everything without asking", style::fg(style::warning())),
    }
}

fn mode_line(text: &str, tone: crossterm::style::ContentStyle) -> Line {
    Line::new(vec![span(format!("  {text}"), tone), span(" (shift+tab to cycle)", style::dim())])
}

pub const SHORTCUTS: &[&str] = &[
    "/ for commands          shift+tab to cycle modes      ctrl+r to show reasoning",
    "\\⏎ or shift+⏎ for a new line   ↑ for history          esc to interrupt",
    "ctrl+c to clear or exit  ctrl+d to exit",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn view(editor: &Editor) -> View<'_> {
        View {
            width: 40,
            tick: 0,
            editor,
            busy: None,
            permission: None,
            person: None,
            mode: Mode::AcceptEdits,
            effort: Effort::Medium,
            help: false,
            popup: 0,
            flash: None,
            tray: Vec::new(),
            agents: 0,
            suggestions: Vec::new(),
            tasks: Vec::new(),
            queued: &[],
        }
    }

    #[test]
    fn the_input_box_wraps_and_places_the_cursor() {
        let mut editor = Editor::default();
        editor.insert("Привет");
        let f = frame(&view(&editor));
        let texts: Vec<String> = f.rows.iter().map(Line::text).collect();
        assert!(texts[0].starts_with("╭─") && texts[0].ends_with('╮'));
        assert!(texts[1].starts_with("│ > Привет"));
        assert_eq!(f.cursor, (1, 10));
        assert!(texts[3].starts_with("  ⏵⏵ auto-accept edits"), "{}", texts[3]);
        assert!(f.rows.iter().all(|r| r.width() <= 39));
    }

    #[test]
    fn waiting_for_an_answer_stops_the_clock() {
        let mut busy = Busy::new();
        busy.started = Instant::now().checked_sub(Duration::from_secs(10)).unwrap();
        busy.waiting_since = Instant::now().checked_sub(Duration::from_secs(4));
        assert_eq!(busy.working().as_secs(), 6);
        let rows = busy_rows(&busy, 0, 80);
        assert_eq!(rows[0].text(), "⏸ Waiting for your answer… (6s working)");
        busy.answered();
        assert_eq!(busy.waited.as_secs(), 4);
    }

    #[test]
    fn queued_messages_show_above_the_input_in_order() {
        let editor = Editor::default();
        let queued = vec!["first thing".to_string(), "second thing".to_string()];
        let v = View { queued: &queued, ..view(&editor) };
        let texts: Vec<String> = frame(&v).rows.iter().map(Line::text).collect();
        assert!(texts[0].starts_with("> first thing") && texts[0].ends_with("queued"), "{texts:?}");
        assert!(texts[1].starts_with("> second thing"), "{texts:?}");
        assert!(texts[2].starts_with("╭─"), "{texts:?}");
    }

    #[test]
    fn typing_a_slash_lists_the_commands() {
        let mut editor = Editor::default();
        editor.insert("/e");
        let v = View { suggestions: super::super::slash::suggestions("/e"), ..view(&editor) };
        let texts: Vec<String> = frame(&v).rows.iter().map(Line::text).collect();
        assert!(texts[3].trim_start().starts_with("/effort"));
        assert!(texts[4].trim_start().starts_with("/exit"));
    }
}
