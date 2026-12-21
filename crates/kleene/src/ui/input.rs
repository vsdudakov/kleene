//! The input line editor: multiline text, a cursor, and history.

use kleene_core::model::images;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub struct Editor {
    text: String,
    /// A byte offset on a character boundary.
    cursor: usize,
    /// Where a selection by the mouse was begun: it goes from there to the cursor.
    anchor: Option<usize>,
    history: Vec<String>,
    /// Where in the history up/down is, and the draft it left.
    browsing: Option<(usize, String)>,
    /// Full pasted text stays in `text`; only its presentation is collapsed.
    pastes: Vec<std::ops::Range<usize>>,
    /// The text the last Ctrl+K, Ctrl+U, Ctrl+W or Alt+D cut, for Ctrl+Y.
    killed: String,
    /// The texts before each edit, the latest last, for Ctrl+_.
    undo: Vec<(String, usize, Vec<std::ops::Range<usize>>)>,
    /// A prompt put aside with Ctrl+S, brought back by Ctrl+S on an empty one.
    stash: Option<(String, usize, Vec<std::ops::Range<usize>>)>,
    /// The words the voice has put into the text so far.
    heard: String,
    /// Start of an unchanged dictated suffix, including its leading space.
    heard_start: Option<usize>,
}

/// The most edits Ctrl+_ goes back through.
const MOST_UNDO: usize = 200;

impl Editor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn insert(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        self.replace(self.selection().unwrap_or(self.cursor..self.cursor), &s);
    }

    /// The voice has heard `words` of its request so far: they take the place of the words it put in before,
    /// where those are still at the end. Where the text was edited since, only what is new is added after it.
    pub fn hear(&mut self, words: &str) {
        let before = std::mem::replace(&mut self.heard, words.to_string());
        let end = self.text.len();
        let cursor = self.cursor;
        if before.is_empty() {
            self.heard_start = Some(end);
        } else if !self.text.ends_with(&before) {
            self.heard_start = None;
        }
        let (start, mut added) = if !before.is_empty() && self.text.ends_with(&before) {
            (end - before.len(), words)
        } else if !before.is_empty() && words.starts_with(&before) {
            (end, &words[before.len()..])
        } else {
            (end, words)
        };
        if start == end && !self.text.is_empty() {
            let (spaced, spacious) = (self.text.ends_with(char::is_whitespace), added.starts_with(char::is_whitespace));
            if spaced {
                added = added.trim_start();
            } else if !added.is_empty() && !spacious {
                self.replace(end..end, " ");
            }
        }
        let start = if start == end { self.text.len() } else { start };
        self.replace(start..self.text.len(), added);
        if cursor < start && cursor != end {
            self.cursor = cursor;
        }
    }

    /// The words the voice has put in the text, which it no longer changes.
    pub fn forget_heard(&mut self) -> String {
        self.heard_start = None;
        std::mem::take(&mut self.heard)
    }

    /// Keep the original draft. When the user has edited the dictation, leave the edit intact.
    pub fn cancel_dictation(&mut self) {
        let start = self.heard_start;
        let heard = self.forget_heard();
        if let Some(start) = start
            && let Some(tail) = self.text.get(start..)
            && !tail.is_empty()
            && (tail == heard || tail.strip_prefix(' ') == Some(&heard))
        {
            let cursor = self.cursor;
            self.replace(start..self.text.len(), "");
            self.cursor = cursor.min(start);
        }
    }

    pub fn paste(&mut self, text: &str) {
        let start = self.selection().map_or(self.cursor, |s| s.start);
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
        self.remember();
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
        self.anchor = None;
        self.browsing = None;
    }

    /// What is shown as one piece: the pictures (their markers, as `[Image #1]`) and the long pastes.
    fn blocks(&self) -> Vec<(std::ops::Range<usize>, String)> {
        let mut blocks: Vec<_> = self
            .pastes
            .iter()
            .map(|p| (p.clone(), format!("[Pasted text · {} lines]", self.text[p.clone()].lines().count())))
            .collect();
        for (i, (range, _)) in images::markers(&self.text).into_iter().enumerate() {
            if !self.pastes.iter().any(|p| p.start < range.end && range.start < p.end) {
                blocks.push((range, images::label(i + 1)));
            }
        }
        blocks.sort_by_key(|(range, _)| range.start);
        blocks
    }

    /// The start of the block that ends at the cursor, or the end of the one that starts there.
    fn block_before(&self) -> Option<usize> {
        self.blocks().into_iter().find(|(b, _)| b.end == self.cursor).map(|(b, _)| b.start)
    }

    fn block_after(&self) -> Option<usize> {
        self.blocks().into_iter().find(|(b, _)| b.start == self.cursor).map(|(b, _)| b.end)
    }

    /// The picture `at` is inside of: the cursor never stands there.
    fn picture_around(&self, at: usize) -> Option<std::ops::Range<usize>> {
        images::markers(&self.text).into_iter().map(|(range, _)| range).find(|r| r.start < at && at < r.end)
    }

    /// What is selected, when something is.
    fn selection(&self) -> Option<std::ops::Range<usize>> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| anchor.min(self.cursor)..anchor.max(self.cursor))
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|s| &self.text[s])
    }

    pub fn deselect(&mut self) {
        self.anchor = None;
    }

    /// The mouse dragged with its button held: what is between where it was pressed and here is selected.
    pub fn drag(&mut self, line: usize, col: usize) {
        self.keep_open();
        let anchor = self.anchor.unwrap_or(self.cursor);
        self.click(line, col);
        self.anchor = Some(anchor);
    }

    /// A long paste the cursor is inside of stays in full: collapsed again as the cursor leaves it, it would hide
    /// where a selection was begun.
    fn keep_open(&mut self) {
        let cursor = self.cursor;
        self.pastes.retain(|p| !(p.start < cursor && cursor < p.end));
    }

    /// A double click: the word the cursor is in is selected, never a part of a block beside it.
    pub fn select_word(&mut self) {
        self.keep_open();
        let blocks = self.blocks();
        let from = blocks.iter().map(|(b, _)| b.end).filter(|end| *end <= self.cursor).max().unwrap_or(0);
        let to = blocks.iter().map(|(b, _)| b.start).find(|start| *start >= self.cursor).unwrap_or(self.text.len());
        let word = |c: &char| c.is_alphanumeric() || *c == '_';
        let before: usize = self.text[from..self.cursor].chars().rev().take_while(word).map(char::len_utf8).sum();
        let after: usize = self.text[self.cursor..to].chars().take_while(word).map(char::len_utf8).sum();
        self.anchor = Some(self.cursor - before);
        self.cursor += after;
    }

    /// Deletes what is selected; false when nothing is.
    pub fn delete_selection(&mut self) -> bool {
        let Some(selection) = self.selection() else { return false };
        self.replace(selection, "");
        true
    }

    /// The selection in what is shown: its bytes of `display_text`.
    pub fn shown_selection(&self) -> Option<std::ops::Range<usize>> {
        let selection = self.selection()?;
        let shown = |at: usize| {
            let mut out = at;
            for (block, label) in self.blocks() {
                if block.end <= at && !(block.start < self.cursor && self.cursor < block.end) {
                    out = out + label.len() - block.len();
                }
            }
            out
        };
        Some(shown(selection.start)..shown(selection.end))
    }

    fn displayed(&self) -> (String, usize) {
        let mut text = String::new();
        let mut previous = 0;
        let mut cursor = self.cursor;
        for (block, label) in self.blocks() {
            // A cursor inside a block exposes it for editing.
            if block.start < self.cursor && self.cursor < block.end {
                continue;
            }
            text.push_str(&self.text[previous..block.start]);
            text.push_str(&label);
            if block.end <= self.cursor {
                cursor = cursor + label.len() - block.len();
            }
            previous = block.end;
        }
        text.push_str(&self.text[previous..]);
        (text, cursor)
    }

    /// Puts the cursor where the text was clicked: on this line of what is shown, at this column of it. (On a block,
    /// to its nearer side.)
    pub fn click(&mut self, line: usize, col: usize) {
        self.anchor = None;
        let (shown, _) = self.displayed();
        let start: usize = shown.split('\n').take(line).map(|l| l.len() + 1).sum();
        let Some(clicked) = shown.split('\n').nth(line) else { return };
        // (The width of all that is before, not of each character: a joined emoji, `👩‍💻`, is two cells, as it is drawn.)
        let wide = |to: usize| crate::text::visible_text(&clicked[..to]).width();
        let mut target = start;
        for end in clicked.char_indices().map(|(b, c)| b + c.len_utf8()) {
            // (Wider only for a moment, `👩` and then its other half, it is not past the click yet.)
            if wide(end) <= col {
                target = start + end;
            } else if wide(end) > col + 1 {
                break;
            }
        }
        // (From what is shown to the text: a block is as long as its label there.)
        let (mut at, mut previous) = (0, 0);
        for (block, label) in self.blocks() {
            if block.start < self.cursor && self.cursor < block.end {
                continue;
            }
            let before = block.start - previous;
            if target <= at + before {
                break;
            }
            at += before;
            if target < at + label.len() {
                self.cursor = if target - at < label.len() / 2 { block.start } else { block.end };
                return;
            }
            at += label.len();
            previous = block.end;
        }
        self.cursor = previous + (target - at);
    }

    /// Ctrl+T: the word before the cursor, in the other keyboard layout (`ghbdtn` → «привет»; pressed again, back).
    /// False when there is no word to turn.
    pub fn switch_layout(&mut self) -> bool {
        let range = super::layout::last_word(&self.text[..self.cursor]);
        if range.is_empty() || self.picture_around(range.end).is_some() || self.picture_around(range.start).is_some() {
            return false;
        }
        let after = self.cursor - range.end;
        let switched = super::layout::switch(&self.text[range.clone()]);
        self.replace(range, &switched);
        self.cursor += after;
        true
    }

    /// After a character is typed: a command's name typed with the Russian layout on is put in English
    /// ([`super::layout::command`]); `known` says which names begin a command, `whole` that the line is being sent.
    /// The cursor stays at its character.
    pub fn fix_command(&mut self, whole: bool, known: &dyn Fn(&str) -> bool) -> bool {
        if self.has_pastes() || self.text.contains('\n') {
            return false;
        }
        let Some(meant) = super::layout::command(&self.text, whole, known) else { return false };
        let at = self.text[..self.cursor].chars().count();
        self.replace(0..self.text.len(), &meant);
        self.cursor = self.text.char_indices().nth(at).map_or(self.text.len(), |(i, _)| i);
        true
    }

    /// After a space is typed: the word before it turned into the other layout if it was surely typed in the wrong
    /// one (Ctrl+_ takes it back). `typed`: how many characters were typed one by one just now, the space with them:
    /// only a word typed whole is judged, never pasted text. Never in a command (`/`, `!`) or inside backticks.
    pub fn fix_layout(&mut self, typed: usize) -> bool {
        let before = &self.text[..self.cursor];
        let command = self.text.trim_start().starts_with(['/', '!']);
        if !before.ends_with(' ') || command {
            return false;
        }
        let range = super::layout::last_word(before);
        // (In code, as Markdown has it: a run of backticks opens a span or a fence, and only a run as long closes it.)
        let mut open: Option<usize> = None;
        for run in before[..range.start].split(|c| c != '`').filter(|run| !run.is_empty()) {
            open = match open {
                None => Some(run.len()),
                Some(n) if n == run.len() => None,
                inside => inside,
            };
        }
        let quoted = open.is_some();
        let whole = before[range.start..].chars().count() <= typed;
        if range.is_empty() || quoted || !whole {
            return false;
        }
        // (The word before, for a short word the letters cannot tell: «сделай nfr» is «сделай так».)
        let previous = super::layout::last_word(&before[..range.start]);
        let previous = (!previous.is_empty()).then(|| previous.clone());
        let Some(other) = super::layout::mistyped(&before[range.clone()], previous.clone().map(|p| &before[p])) else {
            return false;
        };
        // (A short common word typed just before it, in the same wrong layout, goes with it: `z ghjdthbk` is
        // «я проверил». One edit: Ctrl+_ takes both back.)
        let with = previous.filter(|p| {
            let word = &before[p.clone()];
            before[p.start..].chars().count() <= typed
                && super::layout::language(word) != super::layout::language(&other)
                && super::layout::mistyped_before(word).is_some()
        });
        let after = self.cursor - range.end;
        match with {
            Some(p) => {
                let first = super::layout::mistyped_before(&before[p.clone()]).unwrap_or_default();
                let joined = format!("{first}{}{other}", &before[p.end..range.start]);
                self.replace(p.start..range.end, &joined);
            }
            None => self.replace(range, &other),
        }
        self.cursor += after;
        true
    }

    /// The text as it is, for Ctrl+_ to go back to.
    fn remember(&mut self) {
        let now = (self.text.clone(), self.cursor, self.pastes.clone());
        if self.undo.last() != Some(&now) {
            self.undo.push(now);
            if self.undo.len() > MOST_UNDO {
                self.undo.remove(0);
            }
        }
    }

    /// Ctrl+_: the text as it was before the last edit.
    pub fn undo(&mut self) -> bool {
        let Some((text, cursor, pastes)) = self.undo.pop() else { return false };
        (self.text, self.cursor, self.pastes) = (text, cursor, pastes);
        self.anchor = None;
        self.browsing = None;
        true
    }

    /// Ctrl+S: a prompt with text is put aside and cleared; on an empty one, what was put aside comes back.
    /// Says which it did: `Some(true)` stashed, `Some(false)` restored, `None` nothing to do.
    pub fn stash(&mut self) -> Option<bool> {
        if !self.text.is_empty() {
            self.remember();
            let text = std::mem::take(&mut self.text);
            self.stash = Some((text, self.cursor, std::mem::take(&mut self.pastes)));
            self.cursor = 0;
            self.anchor = None;
            self.browsing = None;
            return Some(true);
        }
        let (text, cursor, pastes) = self.stash.take()?;
        (self.text, self.cursor, self.pastes) = (text, cursor, pastes);
        Some(false)
    }

    /// Ctrl+K: deletes from the cursor to the end of its line, kept for Ctrl+Y.
    pub fn delete_to_end(&mut self) {
        let end = self.text[self.cursor..].find('\n').map_or(self.text.len(), |i| self.cursor + i);
        // (At a line's end it takes the line break, as readline does.)
        let end = if end == self.cursor && end < self.text.len() { end + 1 } else { end };
        self.kill(self.cursor..end);
    }

    /// Ctrl+Y: puts back what was cut last.
    pub fn yank(&mut self) {
        if !self.killed.is_empty() {
            let killed = self.killed.clone();
            self.insert(&killed);
        }
    }

    fn kill(&mut self, range: std::ops::Range<usize>) {
        if !range.is_empty() {
            self.killed = self.text[range.clone()].to_string();
            self.replace(range, "");
        }
    }

    /// Where the word before the cursor starts (Alt+B): punctuation (`_ . /` and the like) parts words.
    fn word_start(&self) -> usize {
        let before = &self.text[..self.cursor];
        let word = |c: char| c.is_alphanumeric();
        let end = before.char_indices().rev().find(|(_, c)| word(*c)).map_or(0, |(i, c)| i + c.len_utf8());
        let at = before[..end].char_indices().rev().find(|(_, c)| !word(*c)).map_or(0, |(i, c)| i + c.len_utf8());
        self.picture_around(at).map_or(at, |picture| picture.start)
    }

    /// Where the word after the cursor ends (Alt+F).
    fn word_end(&self) -> usize {
        let after = &self.text[self.cursor..];
        let word = |c: char| c.is_alphanumeric();
        let start = after.char_indices().find(|(_, c)| word(*c)).map_or(after.len(), |(i, _)| i);
        let end = after[start..].char_indices().find(|(_, c)| !word(*c)).map_or(after.len(), |(i, _)| start + i);
        let at = self.cursor + end;
        self.picture_around(at).map_or(at, |picture| picture.end)
    }

    /// Alt+B: a word back.
    pub fn word_left(&mut self) {
        self.cursor = self.word_start();
    }

    /// Alt+F: a word forward.
    pub fn word_right(&mut self) {
        self.cursor = self.word_end();
    }

    /// Alt+D: deletes to the end of the word, kept for Ctrl+Y.
    pub fn delete_word_forward(&mut self) {
        self.kill(self.cursor..self.word_end());
    }

    /// Ctrl+R: the latest history entry before entry `before` (from the end with `None`) that holds
    /// `query`, with its index.
    pub fn search(&self, query: &str, before: Option<usize>) -> Option<(usize, String)> {
        let end = before.unwrap_or(self.history.len()).min(self.history.len());
        self.history[..end].iter().enumerate().rev().find(|(_, h)| h.contains(query)).map(|(i, h)| (i, h.clone()))
    }

    /// Esc Esc or Ctrl+C with text: the text is cleared and kept in the history (↑ brings it back).
    pub fn discard_to_history(&mut self) {
        let _ = self.take();
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.cursor = self.text.len();
        self.anchor = None;
        self.pastes.clear();
    }

    /// The text, cleared from the editor and kept in the history.
    pub fn take(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        self.cursor = 0;
        self.anchor = None;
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
        if self.delete_selection() {
            return;
        }
        let start = self.block_before().or_else(|| self.prev_boundary());
        if let Some(i) = start {
            self.replace(i..self.cursor, "");
        }
    }

    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        let end = self.block_after().or_else(|| self.next_boundary());
        if let Some(i) = end {
            self.replace(self.cursor..i, "");
        }
    }

    pub fn left(&mut self) {
        if let Some(i) = self.block_before().or_else(|| self.prev_boundary()) {
            self.cursor = i;
        }
    }

    pub fn right(&mut self) {
        if let Some(i) = self.block_after().or_else(|| self.next_boundary()) {
            self.cursor = i;
        }
    }

    pub fn home(&mut self) {
        self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
    }

    pub fn end(&mut self) {
        self.cursor = self.text[self.cursor..].find('\n').map_or(self.text.len(), |i| self.cursor + i);
    }

    /// Deletes back to the whitespace before the cursor (Ctrl+W: a whole path or `--flag=value`).
    pub fn delete_word(&mut self) {
        let before = &self.text[..self.cursor];
        let trimmed = before.trim_end();
        let start = trimmed.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
        let start = self.picture_around(start).map_or(start, |picture| picture.start);
        self.kill(start..self.cursor);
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
        self.kill(start..self.cursor);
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
        // (Along the line as it is shown, where a picture is as wide as its label.)
        let blocks = self.blocks();
        let mut offset = 0;
        for (i, l) in self.text.split('\n').enumerate() {
            if i == target {
                let mut used = 0;
                let mut at = l.len();
                for (b, c) in l.char_indices() {
                    let block = blocks.iter().find(|(block, _)| block.contains(&(offset + b)));
                    let w = match block {
                        Some((block, label)) if block.start == offset + b => label.width(),
                        Some(_) => continue,
                        None => crate::text::visible_text(c.encode_utf8(&mut [0; 4])).width(),
                    };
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
    fn cancelling_dictation_preserves_typed_drafts() {
        let mut e = Editor::default();
        for draft in ["", "черновик", "draft  "] {
            e.set(draft);
            e.hear("");
            e.hear("hello");
            e.hear("hello world");
            e.cancel_dictation();
            assert_eq!(e.text(), draft);
        }
        e.hear("hello");
        e.insert("!");
        e.cancel_dictation();
        assert_eq!(e.text(), "draft  hello!");
    }

    #[test]
    fn heard_words_grow_in_the_input_beside_what_is_typed() {
        let mut e = Editor::default();
        e.insert("fix");
        e.hear("the");
        assert_eq!(e.text(), "fix the");
        e.hear("the bug");
        assert_eq!(e.text(), "fix the bug");
        // (Edited by hand meanwhile: the new words come after, the edit stays.)
        e.insert("!");
        e.hear("the bug in main");
        assert_eq!(e.text(), "fix the bug! in main");
        assert_eq!(e.forget_heard(), "the bug in main");
        assert_eq!(e.forget_heard(), "");
    }

    #[test]
    fn a_click_puts_the_cursor_where_the_text_is() {
        let mut e = Editor::default();
        e.insert("привет мир\nвторая");
        for (line, col, before) in [(0, 0, ""), (0, 7, "привет "), (0, 99, "привет мир"), (1, 2, "привет мир\nвт")]
        {
            e.click(line, col);
            assert_eq!(&e.text()[..e.cursor], before, "{line}:{col}");
        }
        e.click(5, 0);
        assert_eq!(&e.text()[..e.cursor], "привет мир\nвт", "no such line");
        let mut e = Editor::default();
        e.insert("👩‍💻abc");
        e.click(0, 2);
        assert_eq!(&e.text()[e.cursor..], "abc");
        e.click(0, 1);
        assert_eq!(e.cursor, 0, "the emoji's second cell");
        // (A pasted block is one piece, its lines not lines of what is shown.)
        let mut e = Editor::default();
        e.insert("a ");
        let pasted = "x\n".repeat(40);
        e.paste(&pasted);
        e.insert(" end");
        e.click(0, 3);
        assert_eq!(e.cursor, 2, "before the block");
        let label = e.lines()[0].chars().count() - " end".len();
        e.click(0, label - 1);
        assert_eq!(e.cursor, 2 + pasted.len(), "after it");
        e.click(0, label + 1);
        assert_eq!(&e.text()[e.cursor..], "end");
    }

    #[test]
    fn what_the_mouse_selected_is_replaced_and_deleted() {
        let mut e = Editor::default();
        e.insert("один два три");
        e.click(0, 5);
        e.drag(0, 8);
        assert_eq!(e.selected_text(), Some("два"));
        e.insert("2");
        assert_eq!((e.text(), e.selected_text()), ("один 2 три", None));
        e.undo();
        assert_eq!(e.text(), "один два три");
        // (Dragged leftwards, and over the line's end.)
        e.click(0, 8);
        e.drag(0, 4);
        assert_eq!(e.selected_text(), Some(" два"));
        e.backspace();
        assert_eq!(e.text(), "один три");
        e.click(0, 6);
        e.select_word();
        assert_eq!(e.selected_text(), Some("три"));
        e.delete();
        assert_eq!(e.text(), "один ");
    }

    #[test]
    fn a_selection_takes_a_collapsed_paste_whole() {
        let mut e = Editor::default();
        e.insert("a ");
        let pasted = "x\n".repeat(40);
        e.paste(&pasted);
        e.insert(" end");
        e.click(0, 0);
        e.drag(0, 99);
        assert_eq!(e.selected_text(), Some(e.text()));
        assert_eq!(e.shown_selection(), Some(0..e.display_text().len()));
        e.paste("new");
        assert_eq!(e.display_text(), "new");
    }

    #[test]
    fn a_double_click_beside_a_collapsed_paste_takes_the_word_alone() {
        let mut e = Editor::default();
        e.insert("один");
        e.paste("слово\n".repeat(40).trim_end());
        e.insert("два");
        let shown = e.display_text();
        e.click(0, 2);
        e.select_word();
        assert_eq!((e.selected_text(), e.display_text()), (Some("один"), shown.clone()));
        e.click(0, shown.width() - 1);
        e.select_word();
        assert_eq!((e.selected_text(), e.display_text()), (Some("два"), shown));
    }

    #[test]
    fn a_selection_begun_inside_a_paste_goes_out_of_it() {
        let mut e = Editor::default();
        e.paste(&"слово\n".repeat(40));
        e.insert("конец");
        e.cursor = "сл".len();
        e.drag(40, 3);
        assert_eq!(e.selected_text(), Some(&e.text()["сл".len()..e.text().len() - "ец".len()]));
        let shown = e.display_text();
        assert_eq!(&shown[e.shown_selection().unwrap()], e.selected_text().unwrap());
    }

    #[test]
    fn ctrl_t_switches_the_last_word_and_back() {
        let mut e = Editor::default();
        e.insert("сделай ghbdtn ");
        assert!(e.switch_layout());
        assert_eq!((e.text(), e.cursor), ("сделай привет ", "сделай привет ".len()));
        assert!(e.switch_layout());
        assert_eq!(e.text(), "сделай ghbdtn ");
        let mut empty = Editor::default();
        assert!(!empty.switch_layout());
    }

    #[test]
    fn a_word_in_the_wrong_layout_is_fixed_after_its_space_and_undone_by_ctrl_underscore() {
        let mut e = Editor::default();
        for c in "ghjdthm cargo ".chars() {
            e.insert(&c.to_string());
            if c == ' ' {
                e.fix_layout(usize::MAX);
            }
        }
        assert_eq!(e.text(), "проверь cargo ");
        for (typed, fixed) in [
            ("z ghjdthbk ", "я проверил "),
            ("сделай nfr ", "сделай так "),
            ("lf ", "да "),
            ("обнови dnf ", "обнови dnf "),
        ] {
            let mut e = Editor::default();
            for c in typed.chars() {
                e.insert(&c.to_string());
                if c == ' ' {
                    e.fix_layout(usize::MAX);
                }
            }
            assert_eq!(e.text(), fixed, "{typed}");
        }
        let mut e = Editor::default();
        e.insert("ghbdtn ");
        assert!(!e.fix_layout(1), "pasted, the space alone typed");
        assert!(e.fix_layout(7));
        assert!(e.undo());
        assert_eq!(e.text(), "ghbdtn ", "ctrl+_ takes the switch back");
        for kept in [
            "/review ghbdtn ",
            "!ls ghbdtn ",
            "  !echo ghbdtn ",
            "run `ghbdtn ",
            "run ``ghbdtn ",
            "```\nlet s = \"`\";\nghbdtn ",
        ] {
            let mut e = Editor::default();
            e.insert(kept);
            assert!(!e.fix_layout(usize::MAX), "{kept}");
        }
    }

    #[test]
    fn cut_paste_back_undo_and_stash_work_as_in_claude_code() {
        let mut e = Editor::default();
        e.insert("fix src/main.rs now");
        e.home();
        e.word_right();
        assert_eq!(&e.text()[e.cursor..], " src/main.rs now");
        e.delete_word_forward();
        assert_eq!(e.text(), "fix/main.rs now");
        e.yank();
        assert_eq!(e.text(), "fix src/main.rs now");
        assert!(e.undo());
        assert_eq!(e.text(), "fix/main.rs now");
        e.end();
        e.word_left();
        e.delete_to_end();
        assert_eq!(e.text(), "fix/main.rs ");
        assert_eq!(e.stash(), Some(true));
        assert!(e.is_empty());
        e.insert("other");
        e.set("");
        assert_eq!(e.stash(), Some(false));
        assert_eq!(e.text(), "fix/main.rs ");
        assert_eq!(e.stash(), Some(true));
        assert_eq!(e.stash(), Some(false));
        e.set("");
        assert_eq!(e.stash(), None);
    }

    #[test]
    fn the_history_is_searched_back_from_the_latest_and_a_cleared_prompt_is_kept_in_it() {
        let mut e = Editor::default();
        for text in ["review the pr", "fix a bug", "review it again"] {
            e.insert(text);
            let _ = e.take();
        }
        assert_eq!(e.search("review", None), Some((2, "review it again".into())));
        assert_eq!(e.search("review", Some(2)), Some((0, "review the pr".into())));
        assert_eq!(e.search("review", Some(0)), None);
        e.insert("half a thought");
        e.discard_to_history();
        assert!(e.is_empty());
        e.up();
        assert_eq!(e.text(), "half a thought");
    }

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
    fn a_picture_is_one_piece_of_the_input() {
        let marker = format!("[[image:/my project/.kleene/images/{}.png]]", "a1".repeat(12));
        let mut e = Editor::default();
        e.insert(&format!("{marker} как {marker} "));
        assert_eq!(e.display_text(), "[Image #1] как [Image #2] ");
        assert_eq!(e.position(), (0, 26));
        assert!(!e.has_pastes());
        e.backspace();
        assert!(!e.switch_layout(), "its path is not a word");
        e.backspace();
        assert_eq!(e.text(), format!("{marker} как "));
        e.undo();
        e.delete_word();
        assert_eq!(e.text(), format!("{marker} как "), "a path with a space goes whole");
        e.home();
        e.word_right();
        assert_eq!(e.cursor, marker.len());
        e.word_left();
        assert_eq!(e.cursor, 0);
        e.right();
        assert_eq!(e.cursor, marker.len());
        e.end();
        e.insert("\nabcdefghijkl");
        e.up();
        assert_eq!(e.position(), (0, 12), "up goes by what is shown");
        e.set(&format!("{marker}\nabc"));
        e.up();
        assert_eq!(e.cursor, 0, "never inside it");
        let sent = e.take();
        e.up();
        assert_eq!((e.display_text(), sent), ("[Image #1]\nabc".into(), format!("{marker}\nabc")));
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
