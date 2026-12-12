//! The input line editor: multiline text, a cursor, and history.

use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub struct Editor {
    text: String,
    /// A byte offset on a character boundary.
    cursor: usize,
    history: Vec<String>,
    /// Where in the history up/down is, and the draft it left.
    browsing: Option<(usize, String)>,
    /// Full pasted text stays in `text`; only its presentation is collapsed.
    pastes: Vec<std::ops::Range<usize>>,
}

impl Editor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn insert(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        self.replace(self.cursor..self.cursor, &s);
    }

    pub fn paste(&mut self, text: &str) {
        let start = self.cursor;
        self.insert(text);
        let end = self.cursor;
        let pasted = &self.text[start..end];
        if pasted.lines().count() > 3 || pasted.chars().count() > 200 {
            self.pastes.push(start..end);
            self.pastes.sort_by_key(|r| r.start);
        }
    }

    pub fn has_pastes(&self) -> bool {
        !self.pastes.is_empty()
    }

    pub fn display_text(&self) -> String {
        self.displayed().0
    }

    pub fn expand_pastes(&mut self) {
        self.pastes.clear();
    }

    fn replace(&mut self, range: std::ops::Range<usize>, replacement: &str) {
        self.pastes = self
            .pastes
            .drain(..)
            .filter_map(|paste| {
                if range.start >= paste.end {
                    Some(paste)
                } else if range.end <= paste.start {
                    let shift = |n: usize| n - range.len() + replacement.len();
                    Some(shift(paste.start)..shift(paste.end))
                } else {
                    None
                }
            })
            .collect();
        self.text.replace_range(range.clone(), replacement);
        self.cursor = range.start + replacement.len();
        self.browsing = None;
    }

    fn displayed(&self) -> (String, usize) {
        let mut text = String::new();
        let mut previous = 0;
        let mut cursor = self.cursor;
        for paste in &self.pastes {
            // A cursor inside a block exposes it for editing.
            if paste.start < self.cursor && self.cursor < paste.end {
                continue;
            }
            text.push_str(&self.text[previous..paste.start]);
            let label = format!("[Pasted text · {} lines]", self.text[paste.clone()].lines().count());
            text.push_str(&label);
            if paste.end <= self.cursor {
                cursor = cursor - paste.len() + label.len();
            }
            previous = paste.end;
        }
        text.push_str(&self.text[previous..]);
        (text, cursor)
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.cursor = self.text.len();
        self.pastes.clear();
    }

    pub fn clear(&mut self) {
        self.set("");
        self.browsing = None;
        self.pastes.clear();
    }

    /// The text, cleared from the editor and kept in the history.
    pub fn take(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        self.cursor = 0;
        self.browsing = None;
        self.pastes.clear();
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            self.history.push(text.clone());
        }
        text
    }

    /// Enter after a `\` makes a new line instead of sending.
    pub fn continues_line(&mut self) -> bool {
        if self.text[..self.cursor].ends_with('\\') {
            self.replace(self.cursor - 1..self.cursor, "\n");
            return true;
        }
        false
    }

    fn prev_boundary(&self) -> Option<usize> {
        self.text[..self.cursor].char_indices().next_back().map(|(i, _)| i)
    }

    fn next_boundary(&self) -> Option<usize> {
        self.text[self.cursor..].chars().next().map(|c| self.cursor + c.len_utf8())
    }

    pub fn backspace(&mut self) {
        let start = self.pastes.iter().find(|p| p.end == self.cursor).map(|p| p.start).or_else(|| self.prev_boundary());
        if let Some(i) = start {
            self.replace(i..self.cursor, "");
        }
    }

    pub fn delete(&mut self) {
        let end = self.pastes.iter().find(|p| p.start == self.cursor).map(|p| p.end).or_else(|| self.next_boundary());
        if let Some(i) = end {
            self.replace(self.cursor..i, "");
        }
    }

    pub fn left(&mut self) {
        if let Some(i) =
            self.pastes.iter().find(|p| p.end == self.cursor).map(|p| p.start).or_else(|| self.prev_boundary())
        {
            self.cursor = i;
        }
    }

    pub fn right(&mut self) {
        if let Some(i) =
            self.pastes.iter().find(|p| p.start == self.cursor).map(|p| p.end).or_else(|| self.next_boundary())
        {
            self.cursor = i;
        }
    }

    pub fn home(&mut self) {
        self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
    }

    pub fn end(&mut self) {
        self.cursor = self.text[self.cursor..].find('\n').map_or(self.text.len(), |i| self.cursor + i);
    }

    /// Deletes the word before the cursor (Ctrl+W).
    pub fn delete_word(&mut self) {
        let before = &self.text[..self.cursor];
        let trimmed = before.trim_end();
        let start = trimmed.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
        self.replace(start..self.cursor, "");
    }

    /// Deletes to the start of the line (Ctrl+U).
    pub fn delete_to_start(&mut self) {
        // (The line as it is shown: a collapsed paste is one piece of it, whatever
        // line breaks it holds. Cut at a break inside it, only its tail went and
        // the rest of the paste was left in the text, no longer collapsed.)
        let mut start = self.cursor;
        loop {
            start = self.text[..start].rfind('\n').map_or(0, |i| i + 1);
            let inside = |p: &&std::ops::Range<usize>| p.end <= self.cursor && p.start < start && start <= p.end;
            match self.pastes.iter().find(inside) {
                Some(paste) => start = paste.start,
                None => break,
            }
        }
        self.replace(start..self.cursor, "");
    }

    /// The cursor's line and its column in display cells.
    pub fn position(&self) -> (usize, usize) {
        let (text, cursor) = self.displayed();
        let before = &text[..cursor];
        let line = before.matches('\n').count();
        let col = crate::text::visible_text(before.rsplit('\n').next().unwrap_or_default()).width();
        (line, col)
    }

    pub fn lines(&self) -> Vec<String> {
        self.displayed().0.split('\n').map(String::from).collect()
    }

    /// Up: a line up in a multiline text, else the previous history entry.
    pub fn up(&mut self) {
        self.expand_pastes();
        let (line, col) = self.position();
        if line > 0 {
            self.move_to_line(line - 1, col);
            return;
        }
        let at = match &self.browsing {
            Some((i, _)) => i.checked_sub(1),
            None => self.history.len().checked_sub(1),
        };
        if let Some(i) = at {
            let draft = self.browsing.take().map_or_else(|| self.text.clone(), |(_, d)| d);
            self.set(&self.history[i].clone());
            self.browsing = Some((i, draft));
        }
    }

    /// Down: a line down, else forward in the history, back to the draft.
    pub fn down(&mut self) {
        self.expand_pastes();
        let (line, col) = self.position();
        if line + 1 < self.lines().len() {
            self.move_to_line(line + 1, col);
            return;
        }
        if let Some((i, draft)) = self.browsing.take() {
            if i + 1 < self.history.len() {
                self.set(&self.history[i + 1].clone());
                self.browsing = Some((i + 1, draft));
            } else {
                self.set(&draft);
            }
        }
    }

    fn move_to_line(&mut self, target: usize, col: usize) {
        let mut offset = 0;
        for (i, l) in self.text.split('\n').enumerate() {
            if i == target {
                let mut used = 0;
                let mut at = l.len();
                for (b, c) in l.char_indices() {
                    let w = crate::text::visible_text(c.encode_utf8(&mut [0; 4])).width();
                    if used + w > col {
                        at = b;
                        break;
                    }
                    used += w;
                }
                self.cursor = offset + at;
                return;
            }
            offset += l.len() + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_a_word_after_unicode_whitespace_keeps_utf8_boundaries() {
        let mut e = Editor::default();
        e.insert("hello\u{3000}мир");
        e.delete_word();
        assert_eq!(e.text(), "hello\u{3000}");
        e.delete_word();
        assert!(e.is_empty());
    }

    #[test]
    fn pasted_blocks_are_compact_but_submit_the_full_original_text() {
        let mut e = Editor::default();
        e.insert("review this:\n");
        e.paste("α\r\nβ\r\nγ\r\nδ");
        e.insert(" please");
        assert_eq!(e.display_text(), "review this:\n[Pasted text · 4 lines] please");
        assert_eq!(e.position(), (1, "[Pasted text · 4 lines] please".width()));
        assert_eq!(e.take(), "review this:\nα\nβ\nγ\nδ please");
        assert!(!e.has_pastes());
        e.up();
        assert_eq!(e.text(), "review this:\nα\nβ\nγ\nδ please");
    }

    #[test]
    fn editing_around_multiple_pastes_keeps_their_contents_and_positions() {
        let mut e = Editor::default();
        e.paste(&"a".repeat(201));
        e.paste(&"б".repeat(201));
        e.left();
        e.insert(" between ");
        assert_eq!(e.display_text(), "[Pasted text · 1 lines] between [Pasted text · 1 lines]");
        e.right();
        e.backspace();
        assert_eq!(e.text(), format!("{} between ", "a".repeat(201)));
        e.expand_pastes();
        assert!(!e.has_pastes());
        assert_eq!(e.display_text(), e.text());
    }

    #[test]
    fn deleting_a_collapsed_paste_does_not_delete_neighboring_text() {
        let mut e = Editor::default();
        e.insert("before ");
        e.paste("one\ntwo\nthree\nfour");
        e.left();
        e.insert("prefix ");
        e.delete();
        assert_eq!(e.text(), "before prefix ");
        e.paste("short\npaste");
        assert!(!e.has_pastes());
    }

    #[test]
    fn deleting_to_the_start_of_the_line_takes_a_collapsed_paste_whole() {
        let mut e = Editor::default();
        e.paste("α\nβ\nγ\nδ");
        e.insert(" please");
        assert_eq!(e.display_text(), "[Pasted text · 4 lines] please");
        e.delete_to_start();
        assert_eq!(e.text(), "", "the one line shown is the whole text");
        e.insert("review this:\n");
        e.paste("one\ntwo\nthree\nfour\n");
        e.delete_to_start();
        assert_eq!(e.text(), "review this:\n", "a paste that ends with a line break, and the line before it kept");
        e.paste("one\ntwo\nthree\nfour");
        e.home();
        e.right();
        e.delete_to_start();
        assert_eq!(e.text(), "review this:\none\ntwo\nthree\nour", "a paste the cursor is inside is shown open");
    }

    #[test]
    fn edits_multibyte_text_by_characters() {
        let mut e = Editor::default();
        e.insert("Привет");
        e.left();
        e.backspace();
        assert_eq!(e.text(), "Привт");
        assert_eq!(e.position(), (0, 4));
        e.home();
        e.delete();
        assert_eq!(e.text(), "ривт");
    }

    #[test]
    fn backslash_enter_continues_and_up_moves_between_lines() {
        let mut e = Editor::default();
        e.insert("one\\");
        assert!(e.continues_line());
        e.insert("two");
        assert_eq!(e.text(), "one\ntwo");
        e.up();
        assert_eq!(e.position(), (0, 3));
        assert!(!e.continues_line());
    }

    #[test]
    fn history_recalls_and_returns_to_the_draft() {
        let mut e = Editor::default();
        e.insert("first");
        e.take();
        e.insert("second");
        e.take();
        e.insert("draft");
        e.up();
        assert_eq!(e.text(), "second");
        e.up();
        assert_eq!(e.text(), "first");
        e.down();
        e.down();
        assert_eq!(e.text(), "draft");
    }

    #[test]
    fn word_and_line_deletion() {
        let mut e = Editor::default();
        e.insert("cargo test -q");
        e.delete_word();
        assert_eq!(e.text(), "cargo test ");
        e.delete_to_start();
        assert_eq!(e.text(), "");
    }
}
