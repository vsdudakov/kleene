//! Markdown to styled lines: bold, italics, inline code, headings, lists,
//! quotes and fenced code blocks (indented and dimmed). A link keeps where it
//! points: the address follows the text, a local path shortened from the folder.

use crate::text::{Line, style};
use crossterm::style::{Attribute, ContentStyle};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

pub fn render(markdown: &str) -> Vec<Line> {
    let mut r = Renderer::default();
    for event in Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES) {
        r.event(event);
    }
    r.flush();
    while r.lines.last().is_some_and(|l| l.text().trim().is_empty()) {
        r.lines.pop();
    }
    r.lines
}

/// Where a link points, as a person reads it: `file://` dropped, a path in the
/// current folder made relative to it, one in the home folder written from `~`.
fn target(dest: &str) -> String {
    let dest = dest.trim();
    let path = dest.strip_prefix("file://").unwrap_or(dest);
    if !path.starts_with('/') {
        return dest.to_string();
    }
    let under = |dir: Option<std::path::PathBuf>| {
        let dir = dir?.to_string_lossy().trim_end_matches('/').to_string();
        let rest = path.strip_prefix(&dir)?;
        match rest.strip_prefix('/') {
            Some(rel) => Some(rel.to_string()),
            None => rest.is_empty().then(String::new),
        }
    };
    if let Some(rel) = under(std::env::current_dir().ok()) {
        return if rel.is_empty() { ".".into() } else { rel };
    }
    if let Some(rel) = under(std::env::var_os("HOME").map(Into::into)) {
        return if rel.is_empty() { "~".into() } else { format!("~/{rel}") };
    }
    path.to_string()
}

#[derive(Default)]
struct Renderer {
    lines: Vec<Line>,
    current: Line,
    styles: Vec<ContentStyle>,
    /// One entry per open list: the next number, or `None` for bullets.
    lists: Vec<Option<u64>>,
    quote: usize,
    in_code: bool,
    /// The prefix the current line still owes (a bullet, a number).
    pending_marker: Option<String>,
    /// One entry per open link: where it points, and its text so far.
    links: Vec<(String, String)>,
}

impl Renderer {
    fn style(&self) -> ContentStyle {
        self.styles.last().copied().unwrap_or_default()
    }

    fn push_style(&mut self, f: impl FnOnce(ContentStyle) -> ContentStyle) {
        let next = f(self.style());
        self.styles.push(next);
    }

    fn indent(&self) -> String {
        let list = self.lists.len().saturating_sub(1) * 2;
        format!("{}{}", "  ".repeat(self.quote), " ".repeat(list))
    }

    fn start_line(&mut self) {
        if !self.current.spans.is_empty() {
            return;
        }
        let indent = self.indent();
        if self.quote > 0 {
            self.current.push(format!("{}│ ", " ".repeat(indent.len().saturating_sub(2))), style::dim());
        } else if !indent.is_empty() {
            self.current.push(indent, style::plain());
        }
        if let Some(marker) = self.pending_marker.take() {
            self.current.push(marker, style::plain());
        } else if !self.lists.is_empty() {
            self.current.push("  ", style::plain());
        }
    }

    fn text(&mut self, text: &str) {
        if let Some((_, shown)) = self.links.last_mut() {
            shown.push_str(text);
        }
        self.start_line();
        let s = self.style();
        self.current.push(text, s);
    }

    fn flush(&mut self) {
        if !self.current.spans.is_empty() {
            self.lines.push(std::mem::take(&mut self.current));
        }
    }

    fn blank(&mut self) {
        self.flush();
        if self.lists.is_empty() && self.lines.last().is_some_and(|l| !l.spans.is_empty()) {
            self.lines.push(Line::default());
        }
    }

    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) if self.in_code => self.code_text(&t),
            Event::Text(t) => self.text(&t),
            Event::Code(t) => {
                if let Some((_, shown)) = self.links.last_mut() {
                    shown.push_str(&t);
                }
                self.start_line();
                self.current.push(t.to_string(), style::fg(style::accent_soft()));
            }
            Event::SoftBreak => self.text(" "),
            Event::HardBreak => self.flush(),
            Event::Rule => {
                self.blank();
                self.lines.push(Line::styled("─".repeat(40), style::dim()));
            }
            Event::TaskListMarker(done) => self.text(if done { "☒ " } else { "☐ " }),
            _ => {}
        }
    }

    fn code_text(&mut self, text: &str) {
        for line in text.trim_end_matches('\n').split('\n') {
            let indent = format!("{}    ", self.indent());
            self.lines.push(Line::new(vec![
                crate::text::span(indent, style::plain()),
                crate::text::span(line, style::fg(style::dim_color())),
            ]));
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => {
                self.blank();
                self.push_style(|s| {
                    let s = style::with(s, Attribute::Bold);
                    if level == HeadingLevel::H1 { style::with(s, Attribute::Underlined) } else { s }
                });
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quote += 1;
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.in_code = true;
                if let CodeBlockKind::Fenced(lang) = kind
                    && !lang.is_empty()
                {
                    self.lines.push(Line::styled(format!("{}  {lang}", self.indent()), style::dim()));
                }
            }
            Tag::List(start) => {
                self.flush();
                self.lists.push(start);
            }
            Tag::Item => {
                self.flush();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    _ => "• ".to_string(),
                };
                self.pending_marker = Some(marker);
            }
            Tag::Emphasis => self.push_style(|s| style::with(s, Attribute::Italic)),
            Tag::Strong => self.push_style(|s| style::with(s, Attribute::Bold)),
            Tag::Strikethrough => self.push_style(|s| style::with(s, Attribute::CrossedOut)),
            Tag::Link { dest_url, .. } => {
                self.links.push((dest_url.to_string(), String::new()));
                self.push_style(|s| style::with(s, Attribute::Underlined));
            }
            Tag::TableCell => self.text("│ "),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.blank(),
            TagEnd::Heading(_) => {
                self.styles.pop();
                self.blank();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quote = self.quote.saturating_sub(1);
                self.blank();
            }
            TagEnd::CodeBlock => {
                self.in_code = false;
                self.blank();
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
                if self.lists.is_empty() {
                    self.blank();
                }
            }
            TagEnd::Item | TagEnd::TableRow | TagEnd::TableHead => self.flush(),
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            TagEnd::Link => {
                self.styles.pop();
                if let Some((dest, shown)) = self.links.pop() {
                    let target = target(&dest);
                    if !target.is_empty() && target != shown.trim() && !self.in_code {
                        self.start_line();
                        self.current.push(format!(" ({target})"), style::dim());
                    }
                }
            }
            TagEnd::TableCell => self.text(" "),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(md: &str) -> Vec<String> {
        render(md).iter().map(Line::text).collect()
    }

    #[test]
    fn paragraphs_lists_and_code() {
        let md =
            "Fix **this** in `cart.rs`:\n\n1. one\n2. two\n   - nested\n\n```rust\nfn a() {}\n```\n\nПривет, *мир*.";
        assert_eq!(
            texts(md),
            [
                "Fix this in cart.rs:",
                "",
                "1. one",
                "2. two",
                "  • nested",
                "",
                "  rust",
                "    fn a() {}",
                "",
                "Привет, мир."
            ]
        );
    }

    #[test]
    fn styles_follow_the_markup() {
        let lines = render("a **b** `c`");
        let spans = &lines[0].spans;
        assert!(spans[1].style.attributes.has(Attribute::Bold));
        assert_eq!(spans[3].style.foreground_color, Some(style::accent_soft()));
        let heading = render("# Title");
        assert!(heading[0].spans[0].style.attributes.has(Attribute::Underlined));
    }

    #[test]
    fn a_link_keeps_where_it_points() {
        let here = std::env::current_dir().unwrap();
        let md = format!(
            "See [Classifier]({}/src/ivr.py:212) · [CI job](https://ci.example/1) · <https://a.example> · [`x.rs`](x.rs)",
            here.display()
        );
        assert_eq!(
            texts(&md),
            ["See Classifier (src/ivr.py:212) · CI job (https://ci.example/1) · https://a.example · x.rs"]
        );
        assert_eq!(target("file:///elsewhere/a.rs:3"), "/elsewhere/a.rs:3");
        assert_eq!(target(&format!("{}/", here.display())), ".");
        assert_eq!(target(&here.display().to_string()), ".");
    }

    #[test]
    fn quotes_and_rules() {
        assert_eq!(texts("> said\n\n---\n\nend"), ["│ said", "", "────────────────────────────────────────", "end"]);
    }
}
