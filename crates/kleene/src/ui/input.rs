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
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
        self.browsing = None;
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.cursor = self.text.len();
    }

    pub fn clear(&mut self) {
        self.set("");
        self.browsing = None;
    }

    /// The text, cleared from the editor and kept in the history.
    pub fn take(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        self.cursor = 0;
        self.browsing = None;
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            self.history.push(text.clone());
        }
        text
    }

    /// Enter after a `\` makes a new line instead of sending.
    pub fn continues_line(&mut self) -> bool {
        if self.text[..self.cursor].ends_with('\\') {
            self.cursor -= 1;
            self.text.remove(self.cursor);
            self.insert("\n");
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
        if let Some(i) = self.prev_boundary() {
            self.text.replace_range(i..self.cursor, "");
            self.cursor = i;
        }
    }

    pub fn delete(&mut self) {
        if let Some(i) = self.next_boundary() {
            self.text.replace_range(self.cursor..i, "");
        }
    }

    pub fn left(&mut self) {
        if let Some(i) = self.prev_boundary() {
            self.cursor = i;
        }
    }

    pub fn right(&mut self) {
        if let Some(i) = self.next_boundary() {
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
        let start = trimmed.rfind(char::is_whitespace).map_or(0, |i| i + 1);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Deletes to the start of the line (Ctrl+U).
    pub fn delete_to_start(&mut self) {
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// The cursor's line and its column in display cells.
    pub fn position(&self) -> (usize, usize) {
        let before = &self.text[..self.cursor];
        let line = before.matches('\n').count();
        let col = before.rsplit('\n').next().unwrap_or_default().width();
        (line, col)
    }

    pub fn lines(&self) -> Vec<&str> {
        self.text.split('\n').collect()
    }

    /// Up: a line up in a multiline text, else the previous history entry.
    pub fn up(&mut self) {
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
                    let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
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
