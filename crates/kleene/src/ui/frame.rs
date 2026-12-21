//! Drawing the live area from the UI's state: the running tool, the spinner,
//! the input box or the permission box, and the footer or the command list.

use super::boxes;
use super::core::Answer;
use super::input::Editor;
use super::live::{InputRow, Target};
use crate::render;
use crate::text::{Line, span, style};
use crossterm::style::Attribute;
use kleene_core::events::Mode;
use kleene_core::events::Phase;
use kleene_core::model::Effort;
use kleene_core::tools::{Effect, View as ToolView};
use std::time::{Duration, Instant};

const SPINNER: &[&str] = &["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"];

pub struct Busy {
    pub started: Instant,
    /// Tokens of the calls before this one in the run.
    pub earlier_tokens: u64,
    pub tokens: u64,
    pub phase: Phase,
    pub tool: Option<String>,
    /// Where the clock stood when a call began whose wait can go on in the background (Ctrl+B); none for any other.
    pub waits_from: Option<Duration>,
    /// The last lines the running command has printed; and whether all of them are shown, not only the last.
    pub log: Vec<String>,
    pub log_open: bool,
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
            waits_from: None,
            log: Vec::new(),
            log_open: false,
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
    /// It is the plan of plan mode (shown above the card) that is asked about.
    pub plan: bool,
    /// The kind of command that may be allowed whole (`` `git push *` ``).
    pub kind: Option<String>,
}

impl Permission {
    /// The answers to choose from; the last is the no.
    pub fn choices(&self) -> Vec<String> {
        if self.plan {
            return ["Yes, and use auto mode", "Yes, manually approve edits", "No, keep planning (esc)"]
                .map(String::from)
                .to_vec();
        }
        let always = match self.effect {
            Effect::Execute => {
                let command = self.title.split_once('(').map_or("", |(_, c)| c.trim_end_matches(')'));
                format!("Yes, and don't ask again for exactly {command}")
            }
            Effect::Publish => format!("Yes, and don't ask again for {} this session", self.title),
            _ => "Yes, allow all edits during this session".to_string(),
        };
        let mut choices = vec!["Yes, this time".to_string(), always];
        choices.extend(self.kind.as_ref().map(|kind| format!("Yes, and don't ask again for any {kind}")));
        choices.push("No (esc)".to_string());
        choices
    }

    /// What the choice of this number does: the mode it turns on, and the answer.
    pub fn chosen(&self, choice: usize, mode: Mode) -> (Option<Mode>, Answer) {
        match (self.plan, choice) {
            (true, 0) => (Some(Mode::Auto), Answer::Yes),
            (true, 1) => (Some(Mode::Manual), Answer::Yes),
            (false, 0) => (None, Answer::Yes),
            // (All edits allowed is accept-edits mode, as in Claude Code: the footer says so, Shift+Tab takes it back.)
            (false, 1) if self.effect == Effect::Change && mode == Mode::Manual => {
                (Some(Mode::AcceptEdits), Answer::Always)
            }
            (false, 1) => (None, Answer::Always),
            (false, 2) if self.kind.is_some() => (None, Answer::AlwaysKind),
            _ => (None, Answer::No { say: None }),
        }
    }
}

#[allow(clippy::struct_excessive_bools)]
pub struct View<'a> {
    pub width: u16,
    pub height: u16,
    pub tick: usize,
    pub editor: &'a Editor,
    pub read_only: Option<String>,
    pub welcome: bool,
    /// The microphone is on for a request: the voice's red circle blinks.
    pub listening: bool,
    /// The voice is on: the words that are waited for now, shown by a red circle at the input's bottom right
    /// (the word that begins a request; while one is said, those that send and clear it).
    pub voice: Option<&'a str>,
    pub busy: Option<&'a Busy>,
    pub permission: Option<&'a Permission>,
    /// A card that asks something (the model to work with), in place of the input.
    pub card: Option<super::picker::Card>,
    pub person: Option<&'a str>,
    pub mode: Mode,
    pub effort: Effort,
    /// The model in use (`claude`, `codex`, a served model's name); empty before it is known.
    pub model: &'a str,
    /// The model the turn at work was given, when the one in use chooses by the request (`claude:auto`).
    pub chosen: Option<&'a str>,
    /// What is left of the model's plan and when it begins again; empty when there is none, or it is not known.
    pub plan: &'a str,
    pub help: bool,
    pub popup: usize,
    pub flash: Option<&'a str>,
    /// What it says went wrong: it has the colour of a warning, not of a word in passing.
    pub flash_warning: bool,
    /// The agents tray's rows, already laid out.
    pub tray: Vec<Line>,
    /// Which of the agents the tray's first row is.
    pub tray_first: usize,
    /// A click reaches the interface: where it cannot, the keys alone are named.
    pub clickable: bool,
    /// Background task states and the current action.
    pub agents: String,
    /// What the input could be completed to: (insert, about).
    pub suggestions: Vec<(String, String)>,
    /// The running agent's task list, shown above the input: in one line, how far it is and what is being done; with
    /// `tasks_open`, every item.
    pub tasks: Vec<(String, bool)>,
    pub tasks_open: bool,
    /// How far the item at work is, in percent, as the model says.
    pub progress: Option<u8>,
    /// Messages given to the run at work that its model has not read yet.
    pub context: Vec<String>,
    pub unread: Vec<String>,
    /// Messages typed while the agent in view works, in the order they go.
    pub queued: Vec<String>,
    /// The version of a newer kleene that is out: a row says so, and a click on it updates.
    pub update: Option<&'a str>,
}

/// Waiting messages listed above the input; the rest counted.
const MOST_QUEUED: usize = 3;
/// The lines shown of one waiting message; the rest counted.
const MOST_LINES: usize = 2;

/// The rows the task list and the waiting messages may each take above the input: a third of the screen, so that
/// the conversation and the input keep theirs.
fn share(height: u16) -> usize {
    usize::from(height / 3).max(4)
}

/// The task list above the input: how far it is and what is being done, in one row; open, every item, as many as
/// there is room for.
fn task_rows(v: &View<'_>, width: usize) -> Vec<Line> {
    let done = v.tasks.iter().filter(|(_, done)| *done).count();
    let now = v.tasks.iter().find(|(_, done)| !done).map_or("all done", |(text, _)| text.as_str());
    let mut head = Line::styled(if v.tasks_open { "  ▾ " } else { "  ▸ " }, style::dim());
    head.push(format!("{done}/{}", v.tasks.len()), style::fg(style::accent_soft()));
    let percent = v.progress.map(|p| format!("{p}% ")).unwrap_or_default();
    let spinner = SPINNER[v.tick % SPINNER.len()];
    if !v.tasks_open {
        if done < v.tasks.len() {
            head.push(format!(" · {spinner} "), style::fg(style::accent()));
            head.push(percent, style::fg(style::accent_soft()));
            head.push(now, style::plain());
        } else {
            head.push(format!(" · {now}"), style::plain());
        }
        return vec![head.truncated(width)];
    }
    let room = share(v.height).saturating_sub(1).max(1);
    let mut rows = vec![head];
    // (What is left to do is what there is room for first: the items done are the ones counted.)
    let more = v.tasks.len().saturating_sub(room);
    let hidden = v.tasks.iter().filter(|(_, done)| *done).count().min(more);
    let listed: Vec<(String, bool)> = v.tasks.iter().skip(hidden).take(room).cloned().collect();
    let mut items = crate::render::checklist(&listed);
    // (The item at work turns: its box is the spinner.)
    if let Some(at) = listed.iter().position(|(_, done)| !done) {
        let mark = if at == 0 { "  ⎿  " } else { "     " };
        items[at] = Line::new(vec![
            span(mark, style::dim()),
            span(format!("{spinner} "), style::fg(style::accent())),
            span(percent, style::fg(style::accent_soft())),
            span(listed[at].0.clone(), style::bold()),
        ]);
    }
    rows.extend(items.into_iter().map(|row| row.truncated(width)));
    if more > 0 {
        rows.push(Line::styled(format!("     … +{more} more"), style::dim()));
    }
    rows
}
/// The columns from which a waiting message's row has room for the keys that send it.
const WIDE: usize = 60;

/// The rows of the live area and the cursor's place among them.
pub fn frame(v: &View<'_>) -> super::live::Frame {
    let width = usize::from(v.width.saturating_sub(1).max(1));
    let mut rows = Vec::new();
    let mut targets = Vec::new();
    if !v.tasks.is_empty() {
        let tasks = task_rows(v, width);
        targets.extend((0..tasks.len()).map(|row| (row, Target::Tasks)));
        rows.extend(tasks);
    }
    if let Some(b) = v.busy {
        let top = rows.len();
        let (busy, log) = busy_rows(b, v, width);
        rows.extend(busy);
        targets.extend(log.map(|row| (top + row, Target::Log)));
        // (The status sits on the input: a row between them is kept only for a message that waits there.)
        if !v.unread.is_empty() || !v.queued.is_empty() {
            rows.push(Line::default());
        }
    }
    // (Each as the conversation will show it once it is read, and under it what it waits for. Together they take
    // their share of the screen and no more: the rest are counted.)
    let mut room = share(v.height);
    for (waiting, until) in [(&v.unread, "awaiting delivery"), (&v.queued, "starts when this turn ends")] {
        let mut shown = 0;
        for text in waiting.iter().take(MOST_QUEUED) {
            let needs = text.lines().count().clamp(1, MOST_LINES) + 2;
            if shown > 0 && needs > room {
                break;
            }
            (shown, room) = (shown + 1, room.saturating_sub(needs));
            let mut message = crate::render::user(text);
            // (Without the empty row that ends it there.)
            message.pop();
            let more = message.len().saturating_sub(MOST_LINES);
            rows.extend(message.into_iter().take(MOST_LINES).map(|row| row.truncated(width)));
            let mut how = format!("  └ Queued · {until}");
            if more > 0 {
                how.push_str(&format!(" · {more} more line{}", if more == 1 { "" } else { "s" }));
            }
            rows.push(Line::styled(how, style::dim()).truncated(width));
            rows.push(Line::default());
        }
        if waiting.len() > shown {
            rows.push(Line::styled(format!("  +{} more queued", waiting.len() - shown), style::dim()));
        }
    }
    for line in &v.context {
        rows.push(Line::styled(format!("  {line}"), style::fg(style::accent_soft())).truncated(width));
    }
    let cursor;
    let mut input_rows = Vec::new();
    if let Some(card) = &v.card {
        // (The tray and the footer below it take a few rows.)
        let below = v.tray.len() + usize::from(!v.agents.is_empty()) + footer(v, width).len().max(2);
        let room = usize::from(v.height).saturating_sub(rows.len() + below);
        let (card, (r, c)) = card.rows(width, room);
        cursor = (rows.len() + r, c);
        rows.extend(card);
    } else if let Some(p) = v.permission {
        let permission = permission_box(p, width);
        cursor = (rows.len() + permission.len().saturating_sub(p.choices().len() + 1) + p.selected, 2);
        rows.extend(permission);
    } else if let Some(actions) = &v.read_only {
        cursor = (rows.len(), 0);
        rows.push(Line::styled(format!("  {actions}"), style::fg(style::accent_soft())).truncated(width));
    } else {
        let top = rows.len();
        let (input, (r, c), shown) = input_box(v, width);
        rows.extend(input);
        input_rows = shown;
        for row in &mut input_rows {
            row.row += top;
        }
        cursor = (top + r, c);
    }
    if let Some(version) = v.update {
        let how = if v.clickable { "click here or /update" } else { "/update" };
        targets.push((rows.len(), Target::Update));
        rows.push(Line::styled(format!("  ⬆ kleene {version} is out · {how}"), style::fg(style::success())));
    }
    // (The line that says how many more there are is none of theirs.)
    let agents = 0..v.tray.len().min(super::tray::MOST_ROWS);
    targets.extend(agents.map(|i| (rows.len() + i, Target::Agent(v.tray_first + i))));
    rows.extend(v.tray.iter().cloned());
    if !v.agents.is_empty() {
        targets.push((rows.len(), Target::Agents));
        rows.push(Line::styled(format!("  {}", v.agents), style::dim()).truncated(width));
    }
    rows.extend(footer(v, width));
    let height = usize::from(v.height.max(1));
    // Keep the editing cursor or selected permission visible, even with a long
    // paste, a large checklist, or a terminal that has just become shorter.
    let first = cursor.0.saturating_sub(height / 2).min(rows.len().saturating_sub(height));
    let rows = rows.into_iter().skip(first).take(height).map(|r| r.truncated(width)).collect();
    let cursor = ((cursor.0 - first) as u16, cursor.1.min(width.saturating_sub(1)) as u16);
    let input =
        input_rows.into_iter().filter(|r| r.row >= first).map(|r| InputRow { row: r.row - first, ..r }).collect();
    let targets = targets.into_iter().filter(|(row, _)| (first..first + height).contains(row));
    let targets = targets.map(|(row, target)| (row - first, target)).collect();
    super::live::Frame { rows, cursor, input, targets }
}

/// How long a call runs before it is said that it can go to the background.
const LONG: Duration = Duration::from_secs(5);

/// The keys that send a call to the background. (tmux keeps the first Ctrl+B for itself.)
fn background_keys() -> &'static str {
    if std::env::var_os("TMUX").is_some() { "ctrl+b ctrl+b" } else { "ctrl+b" }
}

/// The running command's rows, and which of them a click opens or closes its log on.
fn busy_rows(b: &Busy, v: &View<'_>, width: usize) -> (Vec<Line>, std::ops::Range<usize>) {
    let tick = v.tick;
    let mut rows = Vec::new();
    let mut log = 0..0;
    let waiting = b.waiting_since.is_some();
    if let Some(tool) = &b.tool {
        let color = if waiting || tick % 10 < 5 { style::accent() } else { style::dim_color() };
        rows.push(render::tool_header(tool, color));
        if !b.log.is_empty() && !waiting {
            rows.extend(log_rows(b, v, width));
            // (The command's name too: all of what stands for it.)
            log = 0..rows.len();
        }
    }
    if waiting {
        let mut line = Line::styled("⏸ ", style::fg(style::accent()));
        line.push("Waiting for your answer…", style::fg(style::accent()));
        line.push(format!(" ({}s working)", b.working().as_secs()), style::dim());
        rows.push(line.truncated(width));
        return (rows, log);
    }
    if b.waits_from.is_some_and(|from| b.working().saturating_sub(from) >= LONG) {
        rows.push(Line::styled(format!("  ⎿  {} to run in the background", background_keys()), style::dim()));
    }
    let verb = match (&b.tool, b.phase) {
        (Some(_), _) => "Running…",
        (None, Phase::Thinking) => "Thinking…",
        (None, Phase::Writing) => "Writing…",
        (None, Phase::Calling) => "Calling tools…",
    };
    // (How long, and how to stop it: how far the work is, the task list says, in its own row.)
    let secs = b.working().as_secs();
    let mut line = Line::styled(format!("{} ", SPINNER[tick % SPINNER.len()]), style::fg(style::accent()));
    line.push(verb, style::fg(style::accent()));
    line.push(format!(" ({secs}s · esc to interrupt)"), style::dim());
    rows.push(line.truncated(width));
    (rows, log)
}

/// What the running command has printed: its last line, or with the log open its last lines, and how to switch.
fn log_rows(b: &Busy, v: &View<'_>, width: usize) -> Vec<Line> {
    let how = if v.clickable { "click or ctrl+o" } else { "ctrl+o" };
    if !b.log_open {
        // (A narrow terminal keeps its columns for what the command said.)
        let hint = if width >= WIDE { format!("  · {how} to expand") } else { "  · ctrl+o".to_string() };
        let room = width.saturating_sub(crate::text::width(&hint));
        let last = b.log.last().map_or("", String::as_str);
        let mut row = Line::styled(format!("  ⎿  {last}"), style::dim()).truncated(room);
        row.push(hint, style::dim());
        return vec![row];
    }
    // (Half the screen at most: the input stays in sight.)
    let shown = b.log.len().min(usize::from(v.height / 2).max(1));
    let mut rows: Vec<Line> = b.log[b.log.len() - shown..]
        .iter()
        .enumerate()
        .map(|(i, l)| Line::styled(format!("{}{l}", if i == 0 { "  ⎿  " } else { "     " }), style::dim()))
        .map(|row| row.truncated(width))
        .collect();
    rows.push(Line::styled(format!("     {how} to collapse"), style::dim()));
    rows
}

/// The columns before the input's text: the box's side and the prompt.
pub const INPUT_LEFT: usize = 4;

/// The input box, the cursor's row and column within it, and which of its rows show what of the text.
fn input_box(v: &View<'_>, width: usize) -> (Vec<Line>, (usize, usize), Vec<InputRow>) {
    let inner = width.saturating_sub(8).max(1);
    let (cursor_line, cursor_col) = v.editor.position();
    let mut content = Vec::new();
    let mut cursor = (1, 4);
    let mut shown = Vec::new();
    // (A line that begins with `!` is a shell command: the box says so.)
    let shell = v.editor.text().trim_start().starts_with('!');
    if v.editor.is_empty() {
        let hint = v.person.map_or("", |_| "type your answer").to_string();
        content.push(Line::new(vec![span("> ", style::plain()), span(hint, style::dim())]));
    }
    let selection = v.editor.shown_selection();
    // (Where each line begins in what is shown.)
    let mut start = 0;
    for (i, text) in v.editor.lines().iter().enumerate() {
        if v.editor.is_empty() {
            break;
        }
        let within = |at: usize| at.saturating_sub(start).min(text.len());
        let chosen = selection.as_ref().map_or(0..0, |s| within(s.start)..within(s.end));
        start += text.len() + 1;
        let parts = [
            span(&text[..chosen.start], style::plain()),
            span(&text[chosen.clone()], style::with(style::plain(), Attribute::Reverse)),
            span(&text[chosen.end..], style::plain()),
        ];
        let mut wrapped = Line::new(parts.into_iter().filter(|s| !s.text.is_empty()).collect()).wrapped(inner);
        if i == cursor_line {
            let mut col = cursor_col;
            for row in 0..wrapped.len() {
                let cells = wrapped[row].width();
                if col < cells || row + 1 == wrapped.len() {
                    if col == inner {
                        wrapped.push(Line::default());
                        cursor = (1 + content.len() + row + 1, 4);
                    } else {
                        cursor = (1 + content.len() + row, 4 + col);
                    }
                    break;
                }
                col = col.saturating_sub(cells);
            }
        }
        let (mut from, last) = (0, wrapped.len() - 1);
        for (j, row) in wrapped.into_iter().enumerate() {
            let cells = row.width();
            shown.push(InputRow { row: 1 + content.len(), line: i, from, width: cells, goes_on: j < last });
            from += cells;
            let prompt = if i == 0 && j == 0 { "> " } else { "  " };
            let mut line = Line::styled(prompt, if shell { style::fg(style::warning()) } else { style::plain() });
            line.spans.extend(row.spans);
            content.push(line);
        }
    }
    let border = if shell { style::warning() } else { style::accent() };
    let mut rows = boxes::boxed(content, Some(width), style::fg(border));
    if !v.listening
        && v.voice.is_none()
        && (v.welcome || v.help)
        && !v.model.is_empty()
        && width >= 24
        && let Some(last) = rows.last_mut()
    {
        let label = " Voice off · Ctrl+F ";
        let dash = last.width().saturating_sub(crate::text::width(label) + 3);
        *last = Line::new(vec![
            span(format!("╰{}", "─".repeat(dash)), style::fg(border)),
            span(label, style::dim()),
            span("─╯", style::fg(border)),
        ]);
    } else if (v.listening || v.voice.is_some())
        && let Some(last) = rows.last_mut()
    {
        // (The circle sits in the bottom border, at the right: still while the voice waits for its word, blinking
        // while a request is said. Before it, the words waited for, where there is room.)
        let words = v.voice.map(|words| format!(" {words}")).unwrap_or_default();
        let words = if crate::text::width(&words) + 12 <= last.width() { words } else { String::new() };
        let dash = last.width().saturating_sub(6 + crate::text::width(&words));
        let lit = !v.listening || v.tick % 10 < 5;
        let circle = if lit { style::fg(style::error()) } else { style::dim() };
        *last = Line::new(vec![
            span(format!("╰{}", "─".repeat(dash)), style::fg(border)),
            span(format!("{words} "), style::dim()),
            span("●", circle),
            span(" ─╯", style::fg(border)),
        ]);
    }
    (rows, cursor, shown)
}

fn permission_box(p: &Permission, width: usize) -> Vec<Line> {
    let kind = match p.effect {
        _ if p.plan => "Ready to start?",
        Effect::Execute => "Shell command",
        Effect::Publish => "Send",
        _ => "Edit file",
    };
    let mut content = vec![Line::styled(kind, style::bold()), Line::default()];
    if p.plan {
        content.pop();
    } else if let Some(view) = &p.preview {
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
    if !v.suggestions.is_empty() && v.permission.is_none() && v.card.is_none() {
        let selected = v.popup % v.suggestions.len();
        let count = usize::from(v.height.saturating_sub(6)).clamp(1, 8);
        let first = selected.saturating_sub(count - 1);
        let visible = v.suggestions.iter().enumerate().skip(first).take(count);
        let column = visible.clone().map(|(_, (s, _))| crate::text::width(s)).max().unwrap_or(0).min(width / 3);
        let mut rows: Vec<_> = visible
            .map(|(i, (insert, about))| {
                let (pointer, tone) =
                    if i == selected { ("❯ ", style::fg(style::accent_soft())) } else { ("  ", style::dim()) };
                let pad = column.saturating_sub(crate::text::width(insert)) + 2;
                Line::new(vec![
                    span(format!("{pointer}{insert}{}", " ".repeat(pad)), tone),
                    span(about.clone(), style::dim()),
                ])
                .truncated(width)
            })
            .collect();
        let name = &v.suggestions[selected].0;
        if name.starts_with('/') {
            let args = super::slash::COMMANDS.iter().find(|c| c.name == name).map_or("", |c| c.args);
            let hint = if args.is_empty() {
                "  ↑↓ select · Tab complete · Esc close".to_string()
            } else {
                format!("  {name} {args}")
            };
            rows.push(Line::styled(hint, style::dim()).truncated(width));
        }
        return rows;
    }
    if v.help {
        let mut shortcuts = SHORTCUTS[..2].to_vec();
        if v.voice.is_some() {
            shortcuts.push("ctrl+f: turn voice off");
        }
        let mut lines = columns(&shortcuts, width);
        lines.truncate(usize::from(v.height.saturating_sub(4)));
        lines.push(Line::styled("  Esc close · /help for all shortcuts", style::dim()).truncated(width));
        return lines;
    }

    // (Said when it was chosen: `auto`, as it is unless the person says otherwise, is not news.)
    let effort = if v.effort == Effort::Auto { String::new() } else { format!("effort {} ", v.effort) };
    let right_row = |text: &str| {
        let pad = " ".repeat(width.saturating_sub(crate::text::width(text)));
        Line::styled(format!("{pad}{text}"), style::dim()).truncated(width)
    };
    // (`claude:auto → opus`: the agent's name is not said twice.)
    let name = match v.chosen {
        Some(chosen) => format!("{} → {}", v.model, chosen.split_once(':').map_or(chosen, |(_, m)| m)),
        None => v.model.to_string(),
    };
    if v.flash.is_some() && left_of(v, false).width() + crate::text::width(&name) + 8 >= width {
        return vec![left_of(v, false).truncated(width)];
    }
    if width < 60 && v.read_only.is_some() && v.flash.is_none() && v.plan.is_empty() {
        let mode = match v.mode {
            Mode::Manual => "manual",
            Mode::AcceptEdits => "accept edits",
            Mode::Plan => "plan",
            Mode::Auto => "auto",
        };
        return vec![Line::styled(format!("  {mode} · {name} {effort}"), style::dim()).truncated(width)];
    }
    let model = match (name.is_empty(), effort.is_empty()) {
        (true, _) => String::new(),
        (false, true) => format!("model {name} "),
        (false, false) => format!("model {name} · "),
    };
    let whole = format!("{model}{effort}");
    // (What is left of the plan: on that line where there is room for it too, else on one of its own.)
    if !v.plan.is_empty() {
        let with_plan = format!("{whole}· {} ", v.plan);
        if left_of(v, true).width() + crate::text::width(&with_plan) < width {
            return vec![beside(v, &with_plan, width)];
        }
    }
    let plan = (!v.plan.is_empty()).then(|| right_row(&format!("{} ", v.plan)));
    // (The short left, `▶ auto mode on`, keeps it one line where the long one would not: `beside` takes it.)
    if left_of(v, true).width() + crate::text::width(&whole) < width || v.model.is_empty() {
        return std::iter::once(beside(v, &whole, width)).chain(plan).collect();
    }
    let model = format!("model {name} ");
    std::iter::once(beside(v, &model, width))
        .chain((!effort.is_empty()).then(|| right_row(&effort)))
        .chain(plan)
        .collect()
}

/// The left of the footer with `right` at the line's end: the left shortened to leave `right` its room.
fn beside(v: &View<'_>, right: &str, width: usize) -> Line {
    let room = width.saturating_sub(crate::text::width(right) + 1);
    let full = left_of(v, false);
    let left = if full.width() <= room { full } else { left_of(v, true).truncated(room.saturating_sub(1)) };
    let gap = width.saturating_sub(left.width() + crate::text::width(right));
    let mut line = left;
    line.push(" ".repeat(gap), style::plain());
    line.push(right, style::dim());
    line.truncated(width)
}

fn left_of(v: &View<'_>, short: bool) -> Line {
    if v.read_only.is_none() && v.editor.has_pastes() && v.flash.is_none() {
        return Line::styled("  ctrl+o to expand pasted text", style::dim());
    }
    let line = |text: &str, tone| if short { Line::styled(format!("  {text}"), tone) } else { mode_line(text, tone) };
    match (v.flash, v.mode) {
        (Some(f), _) if v.flash_warning => Line::styled(format!("  {f}"), style::fg(style::warning())),
        (Some(f), _) => Line::styled(format!("  {f}"), style::plain()),
        (None, Mode::Manual) => line("? manual mode on", style::fg(style::accent_soft())),
        (None, Mode::AcceptEdits) => line("⏵⏵ accept edits on", style::fg(style::accent_soft())),
        (None, Mode::Plan) => line("≡ plan mode on", style::fg(style::success())),
        // (The mode kleene is in unless the person says otherwise: nothing to warn of.)
        (None, Mode::Auto) => line("▶ auto mode on", style::dim()),
    }
}

fn mode_line(text: &str, tone: crossterm::style::ContentStyle) -> Line {
    Line::new(vec![span(format!("  {text}"), tone)])
}

/// What is needed every day: shown for `?`, in as many columns as the width has room for.
pub const SHORTCUTS: &[&str] = &[
    "/ for commands",
    "shift+tab to cycle modes",
    "↓ answer or open task list",
    "ctrl+f: voice on or off",
    "esc to interrupt",
    "! for a shell command",
    "\\⏎ or shift+⏎ for a new line",
    "↑ for history",
    "ctrl+r to search history",
    "⏎ to send a clarification",
    "esc esc to clear or rewind",
    "click or ctrl+o opens a result",
    "ctrl+q for the task list",
    "alt+p to choose the model",
    "ctrl+b: command to background",
    "ctrl+c to interrupt or exit",
    "ctrl+d to exit",
];

/// `items` in columns of one width, as many as fit: none is cut short where one column fits it.
fn columns(items: &[&str], width: usize) -> Vec<Line> {
    let widest = items.iter().map(|item| crate::text::width(item)).max().unwrap_or(0) + 3;
    let across = (width.saturating_sub(2) / widest.max(1)).max(1);
    let rows = items.chunks(across).map(|row| {
        let cells = row.iter().map(|item| format!("{item}{}", " ".repeat(widest - crate::text::width(item))));
        Line::styled(format!("  {}", cells.collect::<String>().trim_end()), style::dim()).truncated(width)
    });
    rows.collect()
}

/// The rest, with them in `/help`.
pub const MORE_SHORTCUTS: &[&str] = &[
    "ctrl+p ctrl+n for history   ↑ to take back a message not yet read",
    "ctrl+x ctrl+s or ctrl+⏎: a waiting message is read now, and the reply being written is stopped for it",
    "ctrl+g to edit in $EDITOR",
    "ctrl+s to stash         ctrl+_ to undo                ctrl+k ctrl+y to cut and paste back",
    "ctrl+l to redraw        ctrl+z to suspend             ctrl+o opens pasted text",
    "alt+t, alt+m: the task list and the voice too (on macOS option is alt, with no setup)",
    "ctrl+v to paste (alt+v on Windows); drop a picture's file on the terminal",
    "drag to select, then ctrl+c copies, ctrl+x cuts; right click pastes",
    "ctrl+t to switch the last word's keyboard layout (ghbdtn → привет)",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn view(editor: &Editor) -> View<'_> {
        View {
            card: None,
            width: 40,
            height: 24,
            tick: 0,
            editor,
            read_only: None,
            welcome: false,
            listening: false,
            voice: None,
            busy: None,
            permission: None,
            person: None,
            mode: Mode::AcceptEdits,
            effort: Effort::Medium,
            model: "",
            chosen: None,
            plan: "",
            help: false,
            popup: 0,
            flash: None,
            flash_warning: false,
            tray: Vec::new(),
            tray_first: 0,
            clickable: true,
            agents: String::new(),
            suggestions: Vec::new(),
            tasks: Vec::new(),
            context: Vec::new(),
            unread: Vec::new(),
            queued: Vec::new(),
            tasks_open: false,
            progress: None,
            update: None,
        }
    }

    #[test]
    fn a_red_circle_blinks_at_the_inputs_bottom_right_while_it_listens() {
        let editor = Editor::default();
        let mut v = view(&editor);
        let plain = input_box(&v, 40).0;
        assert!(!plain.last().unwrap().text().contains('●'));
        v.listening = true;
        let (on, off) = (input_box(&v, 40).0, {
            v.tick = 5;
            input_box(&v, 40).0
        });
        let bottom = on.last().unwrap();
        assert!(bottom.text().ends_with("● ─╯") && bottom.text().starts_with('╰'));
        assert_eq!(bottom.width(), plain.last().unwrap().width());
        assert_ne!(bottom.spans[2].style, off.last().unwrap().spans[2].style, "it blinks");
        // (The voice on and waiting: the circle is still, with the word it waits for.)
        v.listening = false;
        v.voice = Some("«клини»");
        let (on, later) = (input_box(&v, 40).0, {
            v.tick = 0;
            input_box(&v, 40).0
        });
        let bottom = on.last().unwrap();
        assert!(bottom.text().ends_with("─ «клини» ● ─╯"), "{}", bottom.text());
        assert_eq!(bottom.width(), plain.last().unwrap().width());
        assert_eq!(bottom.spans[2].style, later.last().unwrap().spans[2].style, "it is still");
    }

    #[test]
    fn the_footer_starts_on_its_first_line_and_takes_one_line_where_it_fits() {
        let editor = Editor::default();
        let mut v = view(&editor);
        assert_eq!(footer(&v, 40).len(), 1, "not before the model is known");
        v.model = "codex";
        let wide = footer(&v, 100);
        assert_eq!(wide.len(), 1, "{:?}", wide.iter().map(Line::text).collect::<Vec<_>>());
        let (left, short) = (left_of(&v, false).text(), left_of(&v, true).text());
        assert!(wide[0].text().starts_with(&left), "{:?}", wide[0].text());
        assert!(wide[0].text().ends_with("model codex · effort medium "));
        v.chosen = Some("codex:gpt-6.2-sol");
        assert!(footer(&v, 120)[0].text().ends_with("model codex → gpt-6.2-sol · effort medium "));
        v.chosen = None;
        v.mode = Mode::Auto;
        let auto = footer(&v, 93);
        assert_eq!(
            auto.len(),
            1,
            "the short mode line beside the model: {:?}",
            auto.iter().map(Line::text).collect::<Vec<_>>()
        );
        assert!(auto[0].text().contains("auto mode on") && auto[0].text().ends_with("model codex · effort medium "));
        v.mode = Mode::AcceptEdits;
        let rows = footer(&v, 40);
        let texts: Vec<String> = rows.iter().map(Line::text).collect();
        assert_eq!(texts.len(), 2);
        let first: String = short.chars().take(8).collect();
        assert!(texts[0].starts_with(&first), "the left on the first line: {texts:?}");
        assert!(texts[0].ends_with("model codex ") && texts[1].ends_with("effort medium "), "{texts:?}");
        assert_eq!((rows[0].width(), rows[1].width()), (40, 40), "both at the right edge");
    }

    #[test]
    fn what_is_left_of_the_plan_is_on_the_footers_line_or_under_it() {
        let editor = Editor::default();
        let plan = "week 19% left, resets in 2d 0h";
        let v = View { model: "claude:auto", plan, ..view(&editor) };
        let texts = |width| footer(&v, width).iter().map(Line::text).collect::<Vec<_>>();
        let wide = texts(140);
        assert_eq!(wide.len(), 1);
        assert!(wide[0].ends_with(&format!("effort medium · {plan} ")), "{wide:?}");
        let usual = texts(80);
        assert_eq!(usual.len(), 2, "{usual:?}");
        assert!(usual[0].ends_with("effort medium ") && usual[1].ends_with(&format!("  {plan} ")), "{usual:?}");
        assert_eq!(texts(40).len(), 3);
        assert!(footer(&v, 20).iter().all(|l| l.width() <= 20));
    }

    #[test]
    fn a_click_is_told_by_the_rows_the_text_is_on() {
        let mut editor = Editor::default();
        editor.insert(&format!("{}\nsecond", "a".repeat(100)));
        let f = frame(&view(&editor));
        let first = f.input[0];
        assert!(first.goes_on && first.line == 0 && first.from == 0);
        assert_eq!((f.input[1].line, f.input[1].from), (0, first.width));
        let last = *f.input.last().unwrap();
        assert!(last.line == 1 && last.from == 0 && !last.goes_on);
        assert!(f.rows[last.row].text().contains("second"));
        assert!(frame(&view(&Editor::default())).input.is_empty());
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
        assert!(texts[3].starts_with("  ⏵⏵ accept edits"), "{}", texts[3]);
        assert!(f.rows.iter().all(|r| r.width() <= 39));
    }

    #[test]
    fn the_cursor_follows_actual_wraps_and_exactly_full_rows() {
        let mut editor = Editor::default();
        editor.insert(&"a".repeat(31));
        assert_eq!(frame(&view(&editor)).cursor, (2, 4));
        editor.set(&"日".repeat(16));
        assert_eq!(frame(&view(&editor)).cursor, (2, 6));
        editor.left();
        assert_eq!(frame(&view(&editor)).cursor, (2, 4));
    }

    #[test]
    fn long_input_fits_short_and_narrow_terminals_and_keeps_the_cursor_visible() {
        let mut editor = Editor::default();
        editor.insert(&format!("{}end", "line\n".repeat(100)));
        for width in [1, 2, 8, 20, 40] {
            let v = View { width, height: 6, ..view(&editor) };
            let f = frame(&v);
            assert!(f.rows.len() <= 6);
            assert!(usize::from(f.cursor.0) < f.rows.len());
            assert!(f.cursor.1 < width);
            assert!(f.rows.iter().all(|l| l.width() <= usize::from(width)));
            if width >= 20 {
                assert!(f.rows[usize::from(f.cursor.0)].text().contains("end"));
            }
        }
    }

    #[test]
    fn short_permission_view_keeps_the_selected_answer_visible() {
        let editor = Editor::default();
        let permission = Permission {
            id: 1,
            title: "Shell(cargo test)".into(),
            question: "Run it?".into(),
            effect: Effect::Execute,
            preview: None,
            selected: 3,
            plan: false,
            kind: Some("`cargo test *`".into()),
        };
        let v = View { height: 5, permission: Some(&permission), ..view(&editor) };
        let f = frame(&v);
        assert!(f.rows.len() <= 5);
        assert!(f.rows[usize::from(f.cursor.0)].text().contains("4. No (esc)"));
        assert_eq!(permission.chosen(2, Mode::Manual), (None, Answer::AlwaysKind));
        assert_eq!(permission.chosen(3, Mode::Manual), (None, Answer::No { say: None }));
    }

    #[test]
    fn the_answers_turn_on_the_mode_they_name() {
        let mut p = Permission {
            id: 1,
            title: "Update(a.rs)".into(),
            question: String::new(),
            effect: Effect::Change,
            preview: None,
            selected: 0,
            plan: false,
            kind: None,
        };
        assert_eq!(p.chosen(1, Mode::Manual), (Some(Mode::AcceptEdits), Answer::Always));
        assert_eq!(p.chosen(1, Mode::Auto), (None, Answer::Always), "never a step back from auto");
        p.plan = true;
        assert_eq!(p.chosen(0, Mode::Plan), (Some(Mode::Auto), Answer::Yes));
        assert_eq!(p.chosen(1, Mode::Plan), (Some(Mode::Manual), Answer::Yes));
        assert_eq!(p.chosen(2, Mode::Plan), (None, Answer::No { say: None }));
    }

    #[test]
    fn a_paste_is_shown_as_one_block_with_an_expansion_hint() {
        let mut editor = Editor::default();
        editor.paste(&"source line\n".repeat(120));
        let f = frame(&view(&editor));
        let text = f.rows.iter().map(Line::text).collect::<Vec<_>>().join("\n");
        assert!(text.contains("Pasted text · 120 lines"));
        assert!(text.contains("ctrl+o"));
        assert!(!text.contains("source line"));
        assert!(f.rows.len() <= 5);
    }

    #[test]
    fn waiting_for_an_answer_stops_the_clock() {
        let mut busy = Busy::new();
        busy.started = Instant::now().checked_sub(Duration::from_secs(10)).unwrap();
        busy.waiting_since = Instant::now().checked_sub(Duration::from_secs(4));
        assert_eq!(busy.working().as_secs(), 6);
        let rows = busy_rows(&busy, &view(&Editor::default()), 80).0;
        assert_eq!(rows[0].text(), "⏸ Waiting for your answer… (6s working)");
        busy.answered();
        assert_eq!(busy.waited.as_secs(), 4);
    }

    #[test]
    fn queued_messages_show_above_the_input_in_order() {
        let editor = Editor::default();
        let queued = vec!["first thing".to_string(), "second thing".to_string()];
        let unread = vec!["a message longer than the forty columns there are\nwith\nfive\nlines\nin all".to_string()];
        let v = View { unread, queued, ..view(&editor) };
        let texts: Vec<String> = frame(&v).rows.iter().map(Line::text).collect();
        // (As the conversation shows a message, two lines of it, and under it what it waits for. What waits takes
        // a third of the screen and no more: the rest is counted.)
        assert!(texts[0].starts_with("> a message") && texts[0].ends_with('…'), "{texts:?}");
        assert!(frame(&v).rows.iter().all(|row| row.width() <= 40), "{texts:?}");
        assert_eq!(texts[1], "  with ", "{texts:?}");
        assert!(texts[2].starts_with("  └ Queued · awaiting delivery"), "{texts:?}");
        assert_eq!(texts[4], "> first thing ", "{texts:?}");
        assert!(texts[5].starts_with("  └ Queued · starts when this turn"), "{texts:?}");
        assert_eq!(texts[7], "  +1 more queued", "{texts:?}");
        assert!(texts[8].starts_with("╭─"), "{texts:?}");
        let wide = View { width: 100, height: 60, ..v };
        let texts: Vec<String> = frame(&wide).rows.iter().map(Line::text).collect();
        assert_eq!(texts[2], "  └ Queued · awaiting delivery · 3 more lines", "{texts:?}");
        assert_eq!(texts[8], "  └ Queued · starts when this turn ends", "{texts:?}");
    }

    #[test]
    fn the_keys_shown_for_a_question_mark_are_in_columns_and_none_is_cut() {
        for width in [40, 80, 100, 160] {
            let rows = columns(SHORTCUTS, width);
            assert!(rows.iter().all(|row| row.width() <= width && !row.text().ends_with('…')), "{width}");
            assert_eq!(rows.len(), SHORTCUTS.len().div_ceil(((width - 2) / 34).max(1)), "{width}");
        }
        // (Each column begins where the one above it does.)
        let texts: Vec<String> = columns(SHORTCUTS, 110).iter().map(Line::text).collect();
        let before = |text: &str, item: &str| crate::text::width(&text[..text.find(item).unwrap()]);
        assert_eq!(before(&texts[0], "shift+tab"), before(&texts[1], "esc to"), "{texts:?}");
        assert_eq!(before(&texts[0], "↓ answer"), before(&texts[4], "ctrl+b"), "{texts:?}");
    }

    #[test]
    fn the_task_list_is_one_row_until_it_is_opened_and_never_takes_the_input_its_room() {
        let editor = Editor::default();
        let tasks: Vec<(String, bool)> = (0..30).map(|i| (format!("step {i}"), i < 3)).collect();
        let v = View { tasks, progress: Some(40), ..view(&editor) };
        let f = frame(&v);
        assert_eq!(f.rows[0].text(), "  ▸ 3/30 · · 40% step 3");
        assert!(f.rows[1].text().starts_with("╭─"), "one row, then the input");
        assert!(f.targets.contains(&(0, Target::Tasks)), "a click opens it");
        let open = frame(&View { tasks_open: true, ..v });
        let texts: Vec<String> = open.rows.iter().map(Line::text).collect();
        assert_eq!(texts[0], "  ▾ 3/30");
        // (What is done is the first to be left out; a third of the screen, and the input is still there.)
        assert!(texts[1].contains("step 3") && texts[8] == "     … +23 more", "{texts:?}");
        assert!(texts[9].starts_with("╭─"), "{texts:?}");
        let done = View { tasks: vec![("a".into(), true)], ..view(&editor) };
        assert_eq!(frame(&done).rows[0].text(), "  ▸ 1/1 · all done");
    }

    #[test]
    fn a_call_that_runs_long_says_it_can_go_to_the_background() {
        let editor = Editor::default();
        let said = |busy: &Busy| {
            busy_rows(busy, &view(&editor), 80).0.iter().any(|r| r.text().contains("to run in the background"))
        };
        let mut busy = Busy::new();
        busy.started = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        busy.tool = Some("Shell(make)".into());
        assert!(!said(&busy), "it cannot go there");
        busy.waits_from = Some(Duration::from_secs(58));
        assert!(!said(&busy), "it has only begun");
        busy.waits_from = Some(Duration::from_secs(50));
        assert!(said(&busy));
        busy.wait();
        assert!(!said(&busy), "it waits for the person");
    }

    #[test]
    fn the_update_row_does_not_steal_or_shift_a_tray_click() {
        let editor = Editor::default();
        let f = frame(&View {
            update: Some("2.0"),
            tray: vec![Line::plain("main"), Line::plain("worker")],
            ..view(&editor)
        });
        let row = f.rows.iter().position(|l| l.text() == "main").unwrap();
        assert_eq!(f.targets, [(row - 1, Target::Update), (row, Target::Agent(0)), (row + 1, Target::Agent(1))]);
    }

    #[test]
    fn a_running_command_shows_its_last_line_and_opens_its_log() {
        let editor = Editor::default();
        let mut busy = Busy::new();
        busy.tool = Some("Shell(make)".into());
        busy.log = (1..=15).map(|i| format!("step {i} of a build that says a great deal about itself")).collect();
        let tray = vec![Line::plain("main conversation"), Line::plain("agent")];
        let v = View { busy: Some(&busy), tray, ..view(&editor) };
        let f = frame(&v);
        let texts: Vec<String> = f.rows.iter().map(Line::text).collect();
        assert!(texts[1].starts_with("  ⎿  step 15") && texts[1].ends_with("…  · ctrl+o"), "{texts:?}");
        assert!(f.rows.iter().all(|r| r.width() < 40), "{texts:?}");
        let wide = frame(&View { width: 100, busy: Some(&busy), ..view(&editor) });
        assert!(wide.rows[1].text().ends_with("  · click or ctrl+o to expand"));
        // (The command's name and its line open the log; each row of the tray shows its agent.)
        let agent = texts.iter().position(|t| t == "agent").unwrap();
        assert_eq!(
            f.targets,
            [(0, Target::Log), (1, Target::Log), (agent - 1, Target::Agent(0)), (agent, Target::Agent(1))]
        );
        let keys = View { width: 100, clickable: false, ..v };
        assert!(frame(&keys).rows[1].text().ends_with("· ctrl+o to expand"));

        busy.log_open = true;
        let v = View { busy: Some(&busy), ..view(&editor) };
        let f = frame(&v);
        let texts: Vec<String> = f.rows.iter().map(Line::text).collect();
        // (Half of the 24 rows at most.)
        assert!(texts[1].starts_with("  ⎿  step 4 ") && texts[12].starts_with("     step 15"), "{texts:?}");
        assert_eq!(texts[13], "     click or ctrl+o to collapse");
        assert_eq!(f.targets.len(), 14);
    }

    #[test]
    fn compact_help_and_selected_usage_fit_a_split_terminal() {
        let editor = Editor::default();
        let mut v = View { width: 46, height: 14, help: true, model: "claude", ..view(&editor) };
        let lines = frame(&v).rows.iter().map(Line::text).collect::<Vec<_>>();
        assert!(lines.iter().any(|s| s.contains("Voice off · Ctrl+F")));
        assert!(lines.last().unwrap().contains("Esc close"));
        assert!(
            !lines.iter().any(|s| s.contains("agents") || s.contains("interrupt") || s.contains("voice on or off"))
        );
        v.help = false;
        assert!(!frame(&v).rows.iter().any(|line| line.text().contains("Voice off")));
        v.welcome = true;
        assert!(frame(&v).rows.iter().any(|line| line.text().contains("Voice off · Ctrl+F")));
        v.welcome = false;
        v.suggestions = super::super::slash::suggestions("/");
        v.popup = 1;
        let lines = frame(&v).rows.iter().map(Line::text).collect::<Vec<_>>();
        assert!(lines.iter().any(|s| s.starts_with("❯ /review") && s.contains("review changes")));
        assert!(lines.last().unwrap().contains("/review [description | PR | --base ref]"));
    }

    #[test]
    fn typing_a_slash_lists_the_commands() {
        let mut editor = Editor::default();
        editor.insert("/e");
        let v = View { suggestions: super::super::slash::suggestions("/e"), ..view(&editor) };
        let texts: Vec<String> = frame(&v).rows.iter().map(Line::text).collect();
        assert!(texts[3].starts_with("❯ /effort"));
        assert!(texts[4].trim_start().starts_with("/exit"));
    }
}
