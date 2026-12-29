//! Styled text, independent of any terminal: lines of spans with a style,
//! measured by display width (Cyrillic is one column, CJK two).

use crossterm::style::{Attribute, Color, ContentStyle};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: ContentStyle,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub spans: Vec<Span>,
}

impl Line {
    /// A line of these spans.
    pub fn new(spans: Vec<Span>) -> Line {
        Line { spans }
    }

    /// A line of text with no style.
    pub fn plain(text: impl Into<String>) -> Line {
        Line::new(vec![span(text, ContentStyle::new())])
    }

    /// A line of text in one style.
    pub fn styled(text: impl Into<String>, style: ContentStyle) -> Line {
        Line::new(vec![span(text, style)])
    }

    /// Adds text in a style at the line's end.
    pub fn push(&mut self, text: impl Into<String>, style: ContentStyle) {
        self.spans.push(span(text, style));
    }

    /// The columns the line takes on a terminal.
    pub fn width(&self) -> usize {
        self.spans.iter().map(|s| s.text.width()).sum()
    }

    /// The line's text, without its styles.
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    /// The line cut to `columns`, ending in `…` when something was cut.
    pub fn truncated(&self, columns: usize) -> Line {
        if columns == 0 {
            return Line::default();
        }
        if self.width() <= columns {
            return self.clone();
        }
        let mut out = Line::default();
        let mut room = columns.saturating_sub(1);
        for s in &self.spans {
            let (part, used) = take_width(&s.text, room);
            room -= used;
            out.push(part, s.style);
            if room == 0 || part_was_cut(&s.text, used) {
                break;
            }
        }
        out.push("…", ContentStyle::new());
        out
    }

    /// The line broken into rows of at most `columns`.
    pub fn wrapped(&self, columns: usize) -> Vec<Line> {
        let columns = columns.max(1);
        let mut rows = vec![Line::default()];
        let mut room = columns;
        for s in &self.spans {
            let mut rest = s.text.as_str();
            while !rest.is_empty() {
                if room == 0 {
                    rows.push(Line::default());
                    room = columns;
                }
                let (part, used) = take_width(rest, room);
                if part.is_empty() {
                    // A wide character cannot fit even on an empty one-column row.
                    // Consume it rather than repeatedly creating empty rows.
                    if room == columns {
                        let c = rest.chars().next().unwrap();
                        rest = &rest[c.len_utf8()..];
                        rows.last_mut().unwrap().push("�", s.style);
                    }
                    room = 0;
                    continue;
                }
                rest = &rest[part.len()..];
                room -= used;
                if let Some(row) = rows.last_mut() {
                    row.push(part, s.style);
                }
            }
        }
        rows
    }
}

/// Markers after which a wrapped line's continuation is indented.
const MARKERS: &[&str] = &["⏺ ", "⎿  ", "• ", "∴ ", "> ", "│ ", "- ", "+ "];

impl Line {
    /// How far a wrapped continuation is indented: past the leading spaces
    /// and a marker (`⏺ `, `⎿  `, `• `, `1. `), so it lines up with the text.
    pub fn hang(&self) -> usize {
        let text = self.text();
        let rest = text.trim_start_matches(' ');
        let spaces = text.len() - rest.len();
        let marker = MARKERS
            .iter()
            .find(|m| rest.starts_with(**m))
            .map(|m| m.width())
            .or_else(|| {
                let digits = rest.chars().take_while(char::is_ascii_digit).count();
                (digits > 0 && rest[digits..].starts_with(". ")).then_some(digits + 2)
            })
            .unwrap_or(0);
        spaces + marker
    }

    /// The line word-wrapped to `columns`: breaks at spaces, continuations
    /// indented by [`Line::hang`]; a word longer than a whole line is the
    /// only thing broken mid-word. Styles survive the wrap.
    pub fn word_wrapped(&self, columns: usize) -> Vec<Line> {
        if columns < 8 {
            return self.wrapped(columns);
        }
        if self.width() <= columns {
            return vec![self.clone()];
        }
        let hang = self.hang().min(columns / 2);
        let cells: Vec<Cell> = self.spans.iter().flat_map(|s| s.text.chars().map(move |c| (c, s.style))).collect();
        let mut rows = Rows { done: Vec::new(), row: Vec::new(), used: 0, hang };
        let mut i = 0;
        while i < cells.len() {
            let space = cells[i].0 == ' ';
            let end = (i..cells.len()).find(|&j| (cells[j].0 == ' ') != space).unwrap_or(cells.len());
            let token = &cells[i..end];
            let w: usize = token.iter().map(|(c, _)| c.width().unwrap_or(0)).sum();
            if space {
                if !rows.fresh() && rows.used + w <= columns {
                    rows.push(token, w);
                } else if !rows.fresh() {
                    // (Spaces that do not fit end the row: left out with nothing in their place, the words on
                    // either side of them would be one.)
                    rows.next_row();
                }
            } else if rows.used + w <= columns {
                rows.push(token, w);
            } else if hang + w <= columns {
                rows.next_row();
                rows.push(token, w);
            } else {
                if rows.used > hang {
                    rows.next_row();
                }
                for cell in token {
                    let cw = cell.0.width().unwrap_or(0);
                    if rows.used + cw > columns {
                        rows.next_row();
                    }
                    rows.push(std::slice::from_ref(cell), cw);
                }
            }
            i = end;
        }
        rows.next_row();
        rows.done.iter().map(|cells| line_of(cells).trimmed_end()).collect()
    }

    /// The line without its trailing spaces; those on a background stay.
    fn trimmed_end(mut self) -> Line {
        while let Some(last) = self.spans.last_mut() {
            let kept = last.text.trim_end_matches(' ').len();
            if kept > 0 || last.style.background_color.is_some() {
                last.text.truncate(if last.style.background_color.is_some() { last.text.len() } else { kept });
                break;
            }
            self.spans.pop();
        }
        self
    }
}

type Cell = (char, ContentStyle);

/// Rows being filled by the word wrapper.
struct Rows {
    done: Vec<Vec<Cell>>,
    row: Vec<Cell>,
    used: usize,
    hang: usize,
}

impl Rows {
    /// A continuation row with nothing on it past its indent.
    fn fresh(&self) -> bool {
        !self.done.is_empty() && self.used == self.hang
    }

    /// Puts cells of `width` columns on the row being filled.
    fn push(&mut self, cells: &[Cell], width: usize) {
        self.row.extend_from_slice(cells);
        self.used += width;
    }

    /// Ends the row (without its trailing plain spaces) and starts one indented by `hang`.
    fn next_row(&mut self) {
        while self.row.last().is_some_and(|(c, st)| *c == ' ' && st.background_color.is_none()) {
            self.row.pop();
        }
        self.done.push(std::mem::take(&mut self.row));
        self.row = std::iter::repeat_n((' ', ContentStyle::new()), self.hang).collect();
        self.used = self.hang;
    }
}

/// Cells as a line: neighbours of one style make one span.
fn line_of(cells: &[Cell]) -> Line {
    let mut line = Line::default();
    for &(c, st) in cells {
        match line.spans.last_mut() {
            Some(s) if s.style == st => s.text.push(c),
            _ => line.push(c.to_string(), st),
        }
    }
    line
}

/// Whether less of `text` was taken than its width: the rest did not fit.
fn part_was_cut(text: &str, used: usize) -> bool {
    used < text.width()
}

/// The longest prefix of `text` at most `columns` wide, and its width.
fn take_width(text: &str, columns: usize) -> (String, usize) {
    let mut used = 0;
    let mut end = 0;
    for (i, c) in text.char_indices() {
        let w = c.width().unwrap_or(0);
        if used + w > columns {
            break;
        }
        used += w;
        end = i + c.len_utf8();
    }
    (text[..end].to_string(), used)
}

/// A span of `text` in a style, holding only what a terminal shows ([`visible_text`]).
pub fn span(text: impl Into<String>, style: ContentStyle) -> Span {
    Span { text: visible_text(&text.into()), style }
}

/// Tabs have a stable width; terminal controls from pasted text or tool output
/// never reach the terminal: ANSI escape sequences are removed whole and other
/// control characters are dropped, so nothing can move the cursor and no
/// control glyphs are shown. A carriage return is resolved the way a terminal
/// would show it: progress output that rewrites its line keeps only the last
/// rewrite, and a trailing `\r` (a CRLF ending) is dropped.
pub fn visible_text(text: &str) -> String {
    let text = text.trim_end_matches('\r');
    let text = text.rsplit('\r').next().unwrap_or(text);
    let mut visible = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\t' => visible.push_str("    "),
            '\x1b' => skip_escape(&mut chars),
            c if c.is_control() => {}
            c => visible.push(c),
        }
    }
    visible
}

/// Consumes the rest of an escape sequence whose ESC was already read: CSI
/// (`ESC [ … final`), OSC/DCS/PM/APC strings (ended by BEL or `ESC \`), or a
/// two-character escape.
fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    match chars.next() {
        Some('[') => {
            for c in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        }
        Some(']' | 'P' | '^' | '_') => {
            while let Some(c) = chars.next() {
                if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                    break;
                }
            }
        }
        _ => {}
    }
}

/// The columns `text` takes on a terminal.
pub fn width(text: &str) -> usize {
    text.width()
}

/// The styles the UI speaks in.
pub mod style {
    use super::{Attribute, Color, ContentStyle};

    /// Normal text, in the palette's text colour.
    pub fn plain() -> ContentStyle {
        fg(crate::theme::TEXT.color())
    }

    /// A style of this foreground colour alone.
    pub fn fg(color: Color) -> ContentStyle {
        ContentStyle { foreground_color: Some(color), ..ContentStyle::new() }
    }

    /// Secondary text, in the palette's dim colour.
    pub fn dim() -> ContentStyle {
        fg(dim_color())
    }

    /// Bold, in the terminal's own colour.
    pub fn bold() -> ContentStyle {
        with(plain(), Attribute::Bold)
    }

    /// The style with one more attribute.
    pub fn with(mut style: ContentStyle, attribute: Attribute) -> ContentStyle {
        style.attributes.set(attribute);
        style
    }

    /// The style on a background colour.
    pub fn on(mut style: ContentStyle, color: Color) -> ContentStyle {
        style.background_color = Some(color);
        style
    }

    use crate::theme;

    /// The theme's accent, as this terminal shows it.
    pub fn accent() -> Color {
        theme::ACCENT.color()
    }
    /// The theme's softer accent: inline code.
    pub fn accent_soft() -> Color {
        theme::ACCENT_SOFT.color()
    }
    /// The theme's dim colour.
    pub fn dim_color() -> Color {
        theme::DIM.color()
    }
    /// The colour of what went well.
    pub fn success() -> Color {
        theme::SUCCESS.color()
    }
    /// The colour of an error.
    pub fn error() -> Color {
        theme::ERROR.color()
    }
    /// The colour of a warning.
    pub fn warning() -> Color {
        theme::WARNING.color()
    }
    /// The background of a line an edit added.
    pub fn added_bg() -> Color {
        theme::ADDED_BG.color()
    }
    /// The background of a line an edit removed.
    pub fn removed_bg() -> Color {
        theme::REMOVED_BG.color()
    }
    /// The background of what the person wrote.
    pub fn user_bg() -> Color {
        theme::USER_BG.color()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_count_columns_not_bytes() {
        assert_eq!(Line::plain("Привет").width(), 6);
        assert_eq!(Line::plain("日本").width(), 4);
        assert_eq!(Line::plain("⎛⎜⎝⎞⎟⎠✱").width(), 7);
    }

    #[test]
    fn output_controls_are_visible_and_cannot_move_the_terminal_cursor() {
        let line = Line::plain("\x1b[2J\x1b[31mred\x1b[0m\ttext\x07\x1b]0;title\x07!\r");
        assert_eq!(line.text(), "red    text!");
        assert!(!line.text().chars().any(char::is_control));
    }

    #[test]
    fn carriage_return_progress_keeps_only_the_last_rewrite() {
        let line = Line::plain("Updating files:  97% (7361/7556)\rUpdating files: 100% (7556/7556), done.\r");
        assert_eq!(line.text(), "Updating files: 100% (7556/7556), done.");
    }

    #[test]
    fn word_wrap_breaks_at_spaces_and_hangs_under_the_marker() {
        let line = Line::plain("⏺ Проверка переводов идёт через service::i18n::tests в каталоге server/src");
        let rows: Vec<String> = line.word_wrapped(30).iter().map(Line::text).collect();
        assert_eq!(rows, ["⏺ Проверка переводов идёт", "  через service::i18n::tests в", "  каталоге server/src"]);
        assert!(line.word_wrapped(30).iter().all(|r| r.width() <= 30));
    }

    #[test]
    fn a_word_longer_than_a_line_is_the_only_thing_broken() {
        let line = Line::plain("  ⎿  see crates/app-core/src/engine/harness/imports.rs now");
        let rows: Vec<String> = line.word_wrapped(24).iter().map(Line::text).collect();
        assert_eq!(rows, ["  ⎿  see", "     crates/app-core/src", "     /engine/harness/imp", "     orts.rs now"]);
    }

    #[test]
    fn spaces_that_do_not_fit_still_part_the_words() {
        let rows: Vec<String> = Line::plain("abcdefg    xy").word_wrapped(10).iter().map(Line::text).collect();
        assert_eq!(rows, ["abcdefg", "xy"]);
    }

    #[test]
    fn styles_survive_the_wrap() {
        let code = style::fg(style::accent_soft());
        let mut line = Line::plain("⏺ run ");
        line.push("cargo test -q", code);
        line.push(" to check every crate here", style::plain());
        let rows = line.word_wrapped(20);
        assert_eq!(
            rows.iter().map(Line::text).collect::<Vec<_>>(),
            ["⏺ run cargo test -q", "  to check every", "  crate here"]
        );
        assert!(rows[0].spans.iter().any(|s| s.text == "cargo test -q" && s.style == code));
        assert_eq!(Line::plain("  12. item").hang(), 6);
        assert_eq!(Line::plain("short").word_wrapped(20).len(), 1);
    }

    #[test]
    fn truncation_and_wrapping_respect_wide_characters() {
        let line = Line::plain("Привет, мир");
        assert_eq!(line.truncated(7).text(), "Привет…");
        let rows = Line::plain("日本語").wrapped(3);
        assert_eq!(rows.iter().map(Line::text).collect::<Vec<_>>(), ["日", "本", "語"]);
        assert_eq!(Line::plain("abcdef").wrapped(4).len(), 2);
        assert_eq!(Line::plain("日本").wrapped(1).iter().map(Line::text).collect::<Vec<_>>(), ["�", "�"]);
        assert!(Line::plain("x").truncated(0).text().is_empty());
        assert!(Line::plain("abcdef").word_wrapped(2).iter().all(|l| l.width() <= 2));
    }
}
