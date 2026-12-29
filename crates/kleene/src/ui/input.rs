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
    /// The whole text, long pastes in full.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether nothing is typed.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Types text at the cursor, in place of the selection; line ends become `\n`.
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

    /// Inserts a paste: one of more than 3 lines or 200 characters is shown collapsed.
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

    /// Whether a paste is shown collapsed.
    pub fn has_pastes(&self) -> bool {
        !self.pastes.is_empty()
    }

    /// The text as the input shows it: pastes and pictures as their labels.
    pub fn display_text(&self) -> String {
        self.displayed().0
    }

    /// Shows the collapsed pastes in full.
    pub fn expand_pastes(&mut self) {
        self.pastes.clear();
    }

    /// The one edit all others go through: kept for undo, the pastes moved or dropped with it.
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

    /// The end of the block that starts at the cursor.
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

    /// The text the mouse selected, when some is.
    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|s| &self.text[s])
    }

    /// Drops the selection, the text untouched.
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

    /// The text as shown and the cursor's place in it: a block is its label unless the cursor is inside.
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

    /// Cuts a range and keeps it for Ctrl+Y.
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

    /// Replaces the whole text, the cursor at its end; not kept for undo.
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

    /// The start of the character before the cursor.
    fn prev_boundary(&self) -> Option<usize> {
        self.text[..self.cursor].char_indices().next_back().map(|(i, _)| i)
    }

    /// The end of the character at the cursor.
    fn next_boundary(&self) -> Option<usize> {
        self.text[self.cursor..].chars().next().map(|c| self.cursor + c.len_utf8())
    }

    /// Deletes the selection, else the character or the whole block before the cursor.
    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        let start = self.block_before().or_else(|| self.prev_boundary());
        if let Some(i) = start {
            self.replace(i..self.cursor, "");
        }
    }

    /// Deletes the selection, else the character or the whole block at the cursor.
    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        let end = self.block_after().or_else(|| self.next_boundary());
        if let Some(i) = end {
            self.replace(self.cursor..i, "");
        }
    }

    /// Moves the cursor one character back, over a block at once.
    pub fn left(&mut self) {
        if let Some(i) = self.block_before().or_else(|| self.prev_boundary()) {
            self.cursor = i;
        }
    }

    /// Moves the cursor one character on, over a block at once.
    pub fn right(&mut self) {
        if let Some(i) = self.block_after().or_else(|| self.next_boundary()) {
            self.cursor = i;
        }
    }

    /// Moves the cursor to the start of its line.
    pub fn home(&mut self) {
        self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
    }

    /// Moves the cursor to the end of its line.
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

    /// The lines of the text as shown.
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

    /// Puts the cursor on line `target` at column `col` of what is shown, or at the line's end.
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
mod tests;
