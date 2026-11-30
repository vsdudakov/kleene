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
    pub fn new(spans: Vec<Span>) -> Line {
        Line { spans }
    }

    pub fn plain(text: impl Into<String>) -> Line {
        Line::new(vec![span(text, ContentStyle::new())])
    }

    pub fn styled(text: impl Into<String>, style: ContentStyle) -> Line {
        Line::new(vec![span(text, style)])
    }

    pub fn push(&mut self, text: impl Into<String>, style: ContentStyle) {
        self.spans.push(span(text, style));
    }

    pub fn width(&self) -> usize {
        self.spans.iter().map(|s| s.text.width()).sum()
    }

    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    /// The line cut to `columns`, ending in `…` when something was cut.
    pub fn truncated(&self, columns: usize) -> Line {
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
        if self.width() <= columns || columns < 8 {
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

pub fn span(text: impl Into<String>, style: ContentStyle) -> Span {
    Span { text: text.into(), style }
}

pub fn width(text: &str) -> usize {
    text.width()
}

/// The styles the UI speaks in.
pub mod style {
    use super::{Attribute, Color, ContentStyle};

    pub fn plain() -> ContentStyle {
        ContentStyle::new()
    }

    pub fn fg(color: Color) -> ContentStyle {
        ContentStyle { foreground_color: Some(color), ..ContentStyle::new() }
    }

    pub fn dim() -> ContentStyle {
        with(plain(), Attribute::Dim)
    }

    pub fn bold() -> ContentStyle {
        with(plain(), Attribute::Bold)
    }

    pub fn with(mut style: ContentStyle, attribute: Attribute) -> ContentStyle {
        style.attributes.set(attribute);
        style
    }

    pub fn on(mut style: ContentStyle, color: Color) -> ContentStyle {
        style.background_color = Some(color);
        style
    }

    /// The accent, ultramarine: in truecolor where the terminal has it, else
    /// colour 63 of the 256. Chosen once at start ([`use_truecolor`]).
    pub fn accent() -> Color {
        if TRUECOLOR.get().copied().unwrap_or(true) { ACCENT_TRUE } else { ACCENT_256 }
    }

    /// Says once, at start, whether the terminal shows 24-bit colour.
    pub fn use_truecolor(truecolor: bool) {
        let _ = TRUECOLOR.set(truecolor);
    }

    static TRUECOLOR: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    const ACCENT_TRUE: Color = Color::Rgb { r: 0x41, g: 0x66, b: 0xF5 };
    const ACCENT_256: Color = Color::AnsiValue(63);
    pub const OK: Color = Color::Rgb { r: 78, g: 186, b: 101 };
    pub const FAIL: Color = Color::Rgb { r: 255, g: 107, b: 128 };
    pub const RUNNING: Color = Color::Rgb { r: 177, g: 185, b: 249 };
    pub const CODE: Color = Color::Rgb { r: 177, g: 185, b: 249 };
    pub const GRAY: Color = Color::Rgb { r: 153, g: 153, b: 153 };
    pub const ADDED_BG: Color = Color::Rgb { r: 34, g: 92, b: 43 };
    pub const REMOVED_BG: Color = Color::Rgb { r: 122, g: 41, b: 54 };
    pub const USER_BG: Color = Color::Rgb { r: 55, g: 55, b: 55 };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_count_columns_not_bytes() {
        assert_eq!(Line::plain("Привет").width(), 6);
        assert_eq!(Line::plain("日本").width(), 4);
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
        let line = Line::plain("  ⎿  see crates/slm-core/src/engine/harness/imports.rs now");
        let rows: Vec<String> = line.word_wrapped(24).iter().map(Line::text).collect();
        assert_eq!(rows, ["  ⎿  see", "     crates/slm-core/src", "     /engine/harness/imp", "     orts.rs now"]);
    }

    #[test]
    fn styles_survive_the_wrap() {
        let code = style::fg(style::CODE);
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
    }
}
