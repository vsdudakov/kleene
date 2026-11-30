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

    pub const ACCENT: Color = Color::Rgb { r: 215, g: 119, b: 87 };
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
    fn truncation_and_wrapping_respect_wide_characters() {
        let line = Line::plain("Привет, мир");
        assert_eq!(line.truncated(7).text(), "Привет…");
        let rows = Line::plain("日本語").wrapped(3);
        assert_eq!(rows.iter().map(Line::text).collect::<Vec<_>>(), ["日", "本", "語"]);
        assert_eq!(Line::plain("abcdef").wrapped(4).len(), 2);
    }
}
