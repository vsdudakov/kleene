//! The live area: redrawn in place, while finished output is kept above it.
//!
//! On the screen (the default), the terminal's alternate screen is drawn with ratatui: the output is a history
//! kept here and scrolled here, and the live area sits on the bottom rows. What the history shows in short (a
//! command's long output, a long diff, the reasoning) a click opens in full, and closes again ([`Fold`]). Inline, the live area follows right
//! after the output, and finished output goes into the normal scrollback.

use crate::render;
use crate::term;
use crate::text::{Line, style};
use crossterm::QueueableCommand;
use crossterm::cursor::{MoveToColumn, MoveUp};
use crossterm::style::{Attribute, Print};
use crossterm::terminal::{self, BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::Paragraph;
use std::collections::HashMap;
use std::io::{self, Write};
use unicode_width::UnicodeWidthChar;

pub struct Live {
    /// The row of the live area the cursor is on, counted from its top (inline).
    cursor_row: u16,
    screen: Option<Screen>,
}

/// The alternate screen, drawn by ratatui.
struct Screen {
    terminal: Terminal<CrosstermBackend<io::Stdout>>,
    /// The output so far, as it was printed.
    history: History,
    /// `history` broken into rows of `wrapped_at` columns, and the line of the history each row is of.
    rows: Vec<Line>,
    row_line: Vec<usize>,
    wrapped_at: u16,
    /// How many rows up from the end the history is scrolled.
    scroll: usize,
    /// The histories of the agents that are not shown, by their id.
    others: HashMap<u32, History>,
    /// The screen's row the live area begins at, as last drawn.
    top: u16,
    /// The next draw paints every cell again.
    repaint: bool,
    /// What the mouse selected in the history: where it began and where it is now, each a row of `rows` and a column.
    selection: Option<((usize, usize), (usize, usize))>,
    /// The left button is down on the history.
    selecting: bool,
}

/// An agent's output: its lines, and which of them a click opens or closes.
#[derive(Default)]
struct History {
    lines: Vec<Line>,
    /// In the order of the lines.
    folds: Vec<Fold>,
}

/// Lines of the history shown in short or in full: `len` lines from `at`, and the other form of them.
struct Fold {
    at: usize,
    len: usize,
    other: Vec<Line>,
}

impl History {
    /// The last lines, from `back` before the end and `len` of them, have `other` for their other form.
    fn fold(&mut self, back: usize, len: usize, other: Vec<Line>) {
        if let Some(at) = self.lines.len().checked_sub(back).filter(|_| len > 0 && len <= back) {
            self.folds.push(Fold { at, len, other });
        }
    }

    /// Shows the other form of the fold line `line` is of: the fold's first line; none when it is of no fold.
    fn toggle(&mut self, line: usize) -> Option<usize> {
        let k = self.folds.iter().position(|f| (f.at..f.at + f.len).contains(&line))?;
        let fold = &mut self.folds[k];
        let other = std::mem::take(&mut fold.other);
        let (was, now) = (fold.len, other.len());
        fold.other = self.lines.splice(fold.at..fold.at + was, other).collect();
        fold.len = now;
        let first = fold.at;
        for later in &mut self.folds[k + 1..] {
            later.at = later.at + now - was;
        }
        Some(first)
    }
}

/// `lines`, the first of them line `from` of the history, as rows of `columns`, and the line each row is of.
fn wrapped(lines: &[Line], from: usize, columns: u16) -> (Vec<Line>, Vec<usize>) {
    let (mut rows, mut of) = (Vec::new(), Vec::new());
    for (i, line) in lines.iter().enumerate() {
        let wrapped = render::wrap(std::slice::from_ref(line), usize::from(columns));
        of.extend(std::iter::repeat_n(from + i, wrapped.len()));
        rows.extend(wrapped);
    }
    (rows, of)
}

/// What the live area shows: rows no wider than the terminal, and where the cursor goes.
pub struct Frame {
    pub rows: Vec<Line>,
    pub cursor: (u16, u16),
    /// The rows that show the input's text, for a click on it.
    pub input: Vec<InputRow>,
    /// Its rows a click does something on.
    pub targets: Vec<(usize, Target)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The running command: its log opens and closes.
    Log,
    /// The task list: all of it is shown, or how far it is alone.
    Tasks,
    /// Open the agent list from its summary.
    Agents,
    /// An agent of the tray, by its place in the tray's list: it is shown.
    Agent(usize),
    /// The notice of a newer kleene: it is installed.
    Update,
}

/// A row of the frame that shows a part of the input's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputRow {
    /// The frame's row.
    pub row: usize,
    /// The text's line as it is shown, the column the row begins at, and how many it has.
    pub line: usize,
    pub from: usize,
    pub width: usize,
    /// The line goes on in the next row.
    pub goes_on: bool,
}

impl Live {
    /// Right after the output, as a plain inline prompt.
    pub fn inline() -> Live {
        Live { cursor_row: 0, screen: None }
    }

    /// On the alternate screen, which must be entered already.
    pub fn screen() -> io::Result<Live> {
        let terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        let screen = Screen {
            terminal,
            history: History::default(),
            rows: Vec::new(),
            row_line: Vec::new(),
            wrapped_at: 0,
            scroll: 0,
            others: HashMap::new(),
            top: 0,
            repaint: false,
            selection: None,
            selecting: false,
        };
        Ok(Live { cursor_row: 0, screen: Some(screen) })
    }

    /// Whether kleene draws on a screen of its own, not in the terminal's scrollback.
    pub fn is_screen(&self) -> bool {
        self.screen.is_some()
    }

    /// The terminal's row the live area begins at, where it is known.
    pub fn top(&self) -> Option<u16> {
        self.screen.as_ref().map(|s| s.top)
    }

    /// Scrolls the history by `rows` (up when positive); the next draw keeps it inside the history.
    pub fn scroll_by(&mut self, rows: isize) {
        if let Some(s) = &mut self.screen {
            s.scroll = s.scroll.saturating_add_signed(rows);
        }
    }

    /// Keeps `lines` in the history of agent `id`, which is not the one shown. One never shown has none: its first
    /// view is built from its transcript.
    pub fn keep(&mut self, id: u32, lines: &[Line]) {
        if let Some(history) = self.screen.as_mut().and_then(|s| s.others.get_mut(&id)) {
            history.lines.extend_from_slice(lines);
        }
    }

    /// Lines just kept — of agent `id`, or with none of the agent shown — are shown in short: `len` of them, from
    /// `back` before the end, and `full` is what a click on them opens.
    pub fn fold(&mut self, id: Option<u32>, back: usize, len: usize, full: Vec<Line>) {
        let Some(s) = &mut self.screen else { return };
        let history = match id {
            Some(id) => s.others.get_mut(&id),
            None => Some(&mut s.history),
        };
        if let Some(history) = history {
            history.fold(back, len, full);
        }
    }

    /// The left button is down on the history, with nothing selected yet.
    pub fn pressed(&self) -> bool {
        self.screen.as_ref().is_some_and(|s| s.selecting && s.range().is_none())
    }

    /// Opens or closes the last of what the history shows in short, where it is (Ctrl+O): false when there is none.
    pub fn toggle_last(&mut self) -> bool {
        let Some(s) = &mut self.screen else { return false };
        let Some(line) = s.history.folds.last().map(|fold| fold.at) else { return false };
        let Some(row) = s.row_line.iter().position(|of| *of == line) else { return false };
        s.selection = Some(((row, 0), (row, 0)));
        self.toggle()
    }

    /// A click on the row the button went down on: what it shows in short is opened, or closed again. The rows
    /// above it stay where they are; the end of the history is still followed when what was opened leaves its
    /// first row in sight, and that row is never left above the screen. False when there is nothing there to open.
    pub fn toggle(&mut self) -> bool {
        let Some(s) = &mut self.screen else { return false };
        let Some(((row, _), _)) = s.selection.take() else { return false };
        let Some(first) = s.row_line.get(row).and_then(|line| s.history.toggle(*line)) else { return false };
        let (before, followed, shown) = (s.rows.len(), s.scroll == 0, usize::from(s.top));
        (s.rows, s.row_line) = wrapped(&s.history.lines, 0, s.wrapped_at);
        let first = s.row_line.iter().position(|line| *line == first).unwrap_or(0);
        let last_page = s.rows.len().saturating_sub(shown);
        s.scroll = (s.scroll + s.rows.len()).saturating_sub(before);
        if (followed && first >= last_page) || s.rows.len() <= shown {
            s.scroll = 0;
        }
        // (The first row shown is `rows.len() - scroll - shown`.)
        s.scroll = s.scroll.min(last_page).max(last_page.saturating_sub(first));
        true
    }

    /// Shows the history of agent `to` instead of that of agent `from`; false when there was none yet (it is empty).
    pub fn show(&mut self, from: u32, to: u32) -> bool {
        let Some(s) = &mut self.screen else { return false };
        let shown = std::mem::take(&mut s.history);
        s.others.insert(from, shown);
        let had = s.others.contains_key(&to);
        s.history = s.others.remove(&to).unwrap_or_default();
        self.reset_view();
        had
    }

    /// Forgets the wrapped rows of its own screen: back at the bottom, nothing selected.
    fn reset_view(&mut self) {
        if let Some(s) = &mut self.screen {
            s.rows.clear();
            s.row_line.clear();
            s.wrapped_at = 0;
            s.repaint = true;
        }
        self.follow();
        self.deselect();
    }

    /// Empties the history shown: its own screen's, else the terminal's visible rows.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub fn clear_history(&mut self, out: &mut impl Write) -> io::Result<()> {
        if let Some(s) = &mut self.screen {
            s.history = History::default();
            s.others.clear();
            self.reset_view();
        } else {
            out.queue(crossterm::cursor::MoveTo(0, 0))?.queue(Clear(ClearType::FromCursorDown))?;
            self.cursor_row = 0;
        }
        Ok(())
    }

    /// The left button went down at this cell: a selection of the history begins when it is on the history.
    pub fn select_start(&mut self, row: u16, column: u16) -> bool {
        let Some(s) = &mut self.screen else { return false };
        s.selection = None;
        if row >= s.top || s.rows.is_empty() {
            return false;
        }
        let at = s.at(row, column);
        s.selection = Some((at, at));
        s.selecting = true;
        true
    }

    /// The mouse moved with the button down: the selection grows to this cell, and the history scrolls at its edges.
    pub fn select_drag(&mut self, row: u16, column: u16) {
        let Some(s) = &mut self.screen else { return };
        if !s.selecting || s.top == 0 || s.rows.is_empty() {
            return;
        }
        if row == 0 {
            s.scroll += 1;
            s.scroll = s.scroll.min(s.rows.len().saturating_sub(usize::from(s.top)));
        } else if row + 1 >= s.top {
            s.scroll = s.scroll.saturating_sub(1);
        }
        let head = s.at(row.min(s.top - 1), column);
        if let Some((_, to)) = &mut s.selection {
            *to = head;
        }
    }

    /// The button went up: the text that was selected, if any is (it stays marked until the next key or click).
    pub fn select_end(&mut self) -> Option<String> {
        let s = self.screen.as_mut()?;
        if !std::mem::take(&mut s.selecting) {
            return None;
        }
        s.selected_text()
    }

    /// Drops the mouse's selection in the history.
    pub fn deselect(&mut self) {
        if let Some(s) = &mut self.screen {
            s.selection = None;
            s.selecting = false;
        }
    }

    /// Shows the end of the history again.
    pub fn follow(&mut self) {
        if let Some(s) = &mut self.screen {
            s.scroll = 0;
        }
    }

    /// How many rows the history shows at once.
    pub fn page(&self) -> usize {
        self.screen.as_ref().map_or(0, |s| usize::from(s.top))
    }

    /// Clears the live area, leaving the cursor at its first row; on the screen, the next draw paints it all again.
    pub fn clear(&mut self, out: &mut impl Write) -> io::Result<()> {
        if let Some(s) = &mut self.screen {
            s.repaint = true;
            return Ok(());
        }
        out.queue(MoveToColumn(0))?;
        if self.cursor_row > 0 {
            out.queue(MoveUp(self.cursor_row))?;
        }
        out.queue(Clear(ClearType::FromCursorDown))?;
        self.cursor_row = 0;
        Ok(())
    }

    /// The terminal changed size.
    pub fn resized(&mut self) {
        if let Some(s) = &mut self.screen {
            s.repaint = true;
        }
    }

    /// Keeps `lines` above the live area (inline: prints them into the scrollback), then draws the frame.
    pub fn print_above(&mut self, out: &mut impl Write, lines: &[Line], frame: &Frame) -> io::Result<()> {
        if let Some(s) = &mut self.screen {
            let from = s.history.lines.len();
            s.history.lines.extend_from_slice(lines);
            if s.wrapped_at == size().0 {
                let (rows, of) = wrapped(lines, from, s.wrapped_at);
                if s.scroll > 0 {
                    s.scroll += rows.len();
                }
                s.rows.extend(rows);
                s.row_line.extend(of);
            }
            return s.draw(frame);
        }
        out.queue(BeginSynchronizedUpdate)?;
        self.clear(out)?;
        term::write_lines(out, lines, true)?;
        self.draw_rows(out, frame)
    }

    /// Draws the frame in place of the last one.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub fn draw(&mut self, out: &mut impl Write, frame: &Frame) -> io::Result<()> {
        if let Some(s) = &mut self.screen {
            return s.draw(frame);
        }
        out.queue(BeginSynchronizedUpdate)?;
        self.clear(out)?;
        self.draw_rows(out, frame)
    }

    /// Writes the frame's rows and leaves the cursor where the frame has it.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    fn draw_rows(&mut self, out: &mut impl Write, frame: &Frame) -> io::Result<()> {
        for (i, row) in frame.rows.iter().enumerate() {
            if i > 0 {
                out.queue(Print("\r\n"))?;
            }
            term::write_line(out, row, true)?;
        }
        let last = frame.rows.len().saturating_sub(1) as u16;
        let (row, col) = frame.cursor;
        let row = row.min(last);
        if last > row {
            out.queue(MoveUp(last - row))?;
        }
        out.queue(MoveToColumn(col))?;
        self.cursor_row = row;
        out.queue(EndSynchronizedUpdate)?;
        out.flush()
    }
}

impl Screen {
    /// The row of `rows` shown on the history's first row.
    fn first_row(&self) -> usize {
        let shown = usize::from(self.top);
        let scroll = self.scroll.min(self.rows.len().saturating_sub(shown));
        (self.rows.len() - scroll).saturating_sub(shown)
    }

    /// The row of `rows` and the column under this cell of the screen.
    fn at(&self, row: u16, column: u16) -> (usize, usize) {
        let last = self.rows.len().saturating_sub(1);
        ((self.first_row() + usize::from(row)).min(last), usize::from(column))
    }

    /// The selection with its start before its end, when it holds more than the cell it began on.
    fn range(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, b) = self.selection?;
        (a != b).then_some(if a <= b { (a, b) } else { (b, a) })
    }

    /// The text of the selected rows, joined by line ends.
    fn selected_text(&self) -> Option<String> {
        let (start, end) = self.range()?;
        let text: Vec<String> = (start.0..=end.0)
            .filter_map(|i| {
                let (from, to) = columns_of(i, start, end);
                self.rows.get(i).map(|line| text_in(line, from, to))
            })
            .collect();
        Some(text.join("\n"))
    }

    /// Draws its own screen: the history's rows above, the frame at the bottom.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    fn draw(&mut self, frame: &Frame) -> io::Result<()> {
        if self.repaint {
            self.terminal.clear()?;
            self.repaint = false;
        }
        let area = self.terminal.size()?;
        if self.wrapped_at != area.width {
            (self.rows, self.row_line) = wrapped(&self.history.lines, 0, area.width);
            self.wrapped_at = area.width;
            self.selection = None;
            self.selecting = false;
        }
        let live = u16::try_from(frame.rows.len()).unwrap_or(u16::MAX).min(area.height);
        self.top = area.height - live;
        let shown = usize::from(self.top);
        self.scroll = self.scroll.min(self.rows.len().saturating_sub(shown));
        let end = self.rows.len() - self.scroll;
        let start = self.first_row();
        let mut visible = self.rows[start..end].to_vec();
        if let Some(((r0, c0), (r1, c1))) = self.range() {
            for (k, line) in visible.iter_mut().enumerate() {
                let i = start + k;
                if (r0..=r1).contains(&i) {
                    let (from, to) = columns_of(i, (r0, c0), (r1, c1));
                    *line = marked(line, from, to);
                }
            }
        }
        let (rows, scroll, top) = (&visible, self.scroll, self.top);
        self.terminal.draw(|f| {
            let [history, bottom] =
                Layout::vertical([Constraint::Length(top), Constraint::Length(live)]).areas(f.area());
            f.render_widget(Paragraph::new(rows.iter().map(row).collect::<Vec<_>>()), history);
            if scroll > 0 && history.height > 0 {
                let note = format!(" ↓ {scroll} below · pgdn ");
                let at = Rect { y: history.bottom() - 1, height: 1, ..history };
                let style = Style::from(crate::text::style::dim());
                f.render_widget(Paragraph::new(note).style(style).alignment(Alignment::Right), at);
            }
            f.render_widget(Paragraph::new(frame.rows.iter().map(row).collect::<Vec<_>>()), bottom);
            let (cursor_row, column) = frame.cursor;
            f.set_cursor_position((column, bottom.y + cursor_row.min(live.saturating_sub(1))));
        })?;
        Ok(())
    }
}

/// The columns of row `i` that a selection from `start` to `end` covers: from the first to past the last.
fn columns_of(i: usize, start: (usize, usize), end: (usize, usize)) -> (usize, usize) {
    (if i == start.0 { start.1 } else { 0 }, if i == end.0 { end.1 + 1 } else { usize::MAX })
}

/// Whether the character that begins at column `at` takes any of the columns `from..to`.
fn covered(at: usize, c: char, from: usize, to: usize) -> bool {
    at < to && at + c.width().unwrap_or(0) > from
}

/// The line with the columns `from..to` reversed.
fn marked(line: &Line, from: usize, to: usize) -> Line {
    let mut out = Line::default();
    let mut column = 0;
    for s in &line.spans {
        let mut run = String::new();
        let mut on = false;
        for c in s.text.chars() {
            let now = covered(column, c, from, to);
            if now != on && !run.is_empty() {
                out.push(std::mem::take(&mut run), if on { style::with(s.style, Attribute::Reverse) } else { s.style });
            }
            on = now;
            run.push(c);
            column += c.width().unwrap_or(0);
        }
        if !run.is_empty() {
            out.push(run, if on { style::with(s.style, Attribute::Reverse) } else { s.style });
        }
    }
    out
}

/// The text of the columns `from..to` of the line, without the spaces that end it.
fn text_in(line: &Line, from: usize, to: usize) -> String {
    let mut column = 0;
    let mut text = String::new();
    for c in line.text().chars() {
        if covered(column, c, from, to) {
            text.push(c);
        }
        column += c.width().unwrap_or(0);
    }
    text.trim_end().to_string()
}

/// A line of text for ratatui.
fn row(line: &Line) -> ratatui::text::Line<'_> {
    line.spans.iter().map(|s| ratatui::text::Span::styled(s.text.as_str(), Style::from(s.style))).collect()
}

/// The terminal's columns and rows: 80 by 24 when it does not say.
fn size() -> (u16, u16) {
    terminal::size().unwrap_or((80, 24))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(texts: &[&str]) -> Vec<Line> {
        texts.iter().map(|text| Line::plain(*text)).collect()
    }

    fn texts(history: &History) -> Vec<String> {
        history.lines.iter().map(Line::text).collect()
    }

    #[test]
    fn a_click_opens_what_is_shown_in_short_and_closes_it_again() {
        let mut history = History { lines: lines(&["said", "tool", "… +2 lines"]), folds: Vec::new() };
        history.fold(2, 2, lines(&["tool", "one", "two", "three"]));
        history.lines.extend(lines(&["then", "diff", "… +1 line"]));
        history.fold(2, 2, lines(&["diff", "a", "b"]));
        assert!(history.toggle(0).is_none() && history.toggle(3).is_none(), "no fold there");
        assert_eq!(history.toggle(2), Some(1));
        assert_eq!(texts(&history), ["said", "tool", "one", "two", "three", "then", "diff", "… +1 line"]);
        // (The one after it is where it is now.)
        assert_eq!(history.toggle(7), Some(6));
        assert_eq!(texts(&history)[5..], ["then", "diff", "a", "b"]);
        assert_eq!(history.toggle(4), Some(1));
        assert_eq!(texts(&history), ["said", "tool", "… +2 lines", "then", "diff", "a", "b"]);
        let (rows, of) = wrapped(&lines(&["one two three four", "five"]), 10, 12);
        assert_eq!((rows.len(), of), (3, vec![10, 10, 11]));
    }
}
