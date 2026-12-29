//! The keys: the input's, the tray's, the model card's and a permission's.

use super::super::core::Command;
use super::super::frame::Permission;
use super::super::mentions;
use super::super::picker::{Ask, Outcome};
use super::super::slash;
use super::super::tray;
use super::{App, FLASH_FOR, MOST_SUGGESTIONS};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kleene_core::events::Mode;
use std::time::{Duration, Instant};

impl App {
    /// Takes one key: scrolling, a card or permission that asks, the task list, then the input and its shortcuts.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub(super) fn on_key(&mut self, key: KeyEvent) -> Result<()> {
        let key = option_as_alt(key);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let chord = std::mem::take(&mut self.chord);
        match key.code {
            KeyCode::PageUp if self.live.is_screen() => {
                self.live.scroll_by(isize::try_from(self.live.page().saturating_sub(1).max(1)).unwrap_or(1));
                return Ok(());
            }
            KeyCode::PageDown if self.live.is_screen() => {
                self.live.scroll_by(-isize::try_from(self.live.page().saturating_sub(1).max(1)).unwrap_or(1));
                return Ok(());
            }
            _ => {
                self.live.follow();
                self.live.deselect();
            }
        }
        // (Typing one character after another goes on only with a plain character: any other key ends it.)
        let plain = matches!(key.code, KeyCode::Char(_))
            && !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        if !plain {
            self.typed = 0;
        }
        if ctrl && key.code == KeyCode::Char('d') && self.editor.is_empty() {
            self.quit = true;
            return Ok(());
        }
        if ctrl && key.code == KeyCode::Char('c') && self.tray_focus.is_some() {
            self.tray_focus = None;
            self.on_ctrl_c();
            return Ok(());
        }
        if self.picker.is_some() {
            return self.on_picker_key(key);
        }
        if ctrl && matches!(key.code, KeyCode::Char('f' | 'F' | 'а' | 'А')) {
            if self.voice_ask.take().is_some() {
                return Ok(());
            }
            return self.set_voice_on(self.voice.is_none());
        }
        if let Some(card) = &mut self.voice_ask {
            match card.key(key) {
                Outcome::Stay => {}
                Outcome::Done(true) => {
                    self.voice_ask = None;
                    if self.voice.is_none() {
                        self.start_voice();
                    }
                }
                Outcome::Done(false) | Outcome::Cancel => {
                    self.voice_ask = None;
                    return self.say("Nothing is downloaded, and the voice stays as it was: /voice asks again.");
                }
            }
            return Ok(());
        }
        if self.ui.get(&self.view).is_some_and(|u| u.permission.is_some()) {
            self.on_permission_key(key);
            return Ok(());
        }
        if self.tray_focus.is_some() {
            return self.on_tray_key(key);
        }
        if !(ctrl && key.code == KeyCode::Char('c')) {
            self.exit_armed = None;
        }
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if self.retry_draft.is_some() {
            match key.code {
                KeyCode::Esc | KeyCode::Char('c') if ctrl || key.code == KeyCode::Esc => {
                    self.cancel_retry_edit();
                    return Ok(());
                }
                KeyCode::Enter if !key.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) => {
                    if key.modifiers.is_empty()
                        && !self.editor.continues_line()
                        && !self.editor.text().trim().is_empty()
                    {
                        self.retry_task(self.editor.text().to_owned())?;
                    }
                    return Ok(());
                }
                KeyCode::Char('s') if ctrl && chord => return Ok(()),
                _ => {}
            }
        } else if let Some(task) = self.read_only_task()
            && !(ctrl && matches!(key.code, KeyCode::Char('o' | 'l')))
        {
            match key.code {
                KeyCode::Left | KeyCode::Right => {
                    let to = if key.code == KeyCode::Left { task.previous } else { task.next };
                    if let Some(id) = to {
                        self.switch(id)?;
                    }
                }
                KeyCode::Char('r' | 'R') if plain && task.can_retry() => self.retry_task(task.name.clone())?,
                KeyCode::Char('e' | 'E') if plain && task.can_retry() => {
                    let text = task.name.clone();
                    self.retry_draft = Some(std::mem::take(&mut self.editor));
                    self.editor.set(&text);
                    self.flash = None;
                }
                KeyCode::Esc => self.switch(self.main)?,
                KeyCode::Down => self.manage_agents()?,
                KeyCode::Char('c') if ctrl && self.at_work() => self.interrupt(),
                KeyCode::Char('c') if ctrl => self.switch(self.main)?,
                _ => self.flash("Read only · Esc back to chat"),
            }
            return Ok(());
        }
        if let Some((query, _)) = self.search.clone() {
            match key.code {
                KeyCode::Char('r') if ctrl => {}
                // (Esc or Ctrl+C: the text as it was before the search.)
                KeyCode::Esc => {
                    self.search = None;
                    self.editor.set(&query);
                    return Ok(());
                }
                KeyCode::Char('c') if ctrl => {
                    self.search = None;
                    self.editor.set(&query);
                    return Ok(());
                }
                _ => self.search = None,
            }
        }
        if self.editor.selected_text().is_some() {
            let command = ctrl || key.modifiers.contains(KeyModifiers::SUPER);
            match key.code {
                KeyCode::Char('c') if command => {
                    self.copy_selection();
                    return Ok(());
                }
                KeyCode::Char('x') if command => {
                    self.copy_selection_and_delete();
                    return Ok(());
                }
                KeyCode::Esc => {
                    self.editor.deselect();
                    return Ok(());
                }
                // (These put their text in its place, or delete it.)
                KeyCode::Backspace | KeyCode::Delete => {}
                KeyCode::Char('v') if ctrl || alt => {}
                KeyCode::Char('y' | 'j') if ctrl => {}
                KeyCode::Char(_) if plain => {}
                _ => self.editor.deselect(),
            }
        }
        match key.code {
            KeyCode::Char('c') if ctrl => self.on_ctrl_c(),
            KeyCode::Char('d') if ctrl && self.editor.is_empty() => self.quit = true,
            KeyCode::Char('d') if ctrl => self.editor.delete(),
            KeyCode::Char('b') if ctrl => self.send_to_background(),
            KeyCode::Char('x') if ctrl => {
                self.chord = true;
                self.flash("ctrl+x · ctrl+s: the waiting message is read now");
            }
            KeyCode::Char('s') if ctrl && chord => self.send_now()?,
            KeyCode::Char('r') if ctrl => self.search_history(),
            KeyCode::Char('s') if ctrl => match self.editor.stash() {
                Some(true) => self.flash("Prompt stashed: ctrl+s on an empty prompt brings it back"),
                Some(false) => self.flash("Stashed prompt restored"),
                None => self.flash("Nothing stashed"),
            },
            KeyCode::Char('l') if ctrl => self.redraw()?,
            KeyCode::Char('k') if ctrl => self.editor.delete_to_end(),
            KeyCode::Char('y') if ctrl => self.editor.yank(),
            KeyCode::Char('_' | '7' | '-') if ctrl => {
                if !self.editor.undo() {
                    self.flash("Nothing to undo");
                }
            }
            KeyCode::Char('g') if ctrl => self.edit_outside()?,
            // (Alt+V too: Windows's terminal keeps Ctrl+V for itself.)
            KeyCode::Char('v') if ctrl || alt => self.paste_clipboard(),
            KeyCode::Char('z') if ctrl => self.suspend()?,
            KeyCode::Char('n') if ctrl => self.editor.down(),
            KeyCode::Char('b') if alt => self.editor.word_left(),
            KeyCode::Char('f') if alt => self.editor.word_right(),
            KeyCode::Char('d') if alt => self.editor.delete_word_forward(),
            KeyCode::Char('p') if alt => self.open_picker(),
            KeyCode::Char('q') if ctrl => self.tasks_open = !self.tasks_open,
            KeyCode::Char('t') if alt => self.tasks_open = !self.tasks_open,
            // (The voice on and off, as `/voice on` and `/voice off`: a key of this window, not of the system.)
            KeyCode::Char('m') if alt => {
                self.set_voice_on(self.voice.is_none())?;
            }
            // (Ctrl+O opens what is shown in short: first the pasted text in the input, which is nearest.)
            KeyCode::Char('o') if ctrl && self.editor.has_pastes() => self.editor.expand_pastes(),
            KeyCode::Char('o') if ctrl && self.has_log() => self.toggle_log(),
            // (The last of what the conversation shows in short opens where it is, and closes: what a click does.
            // Where a click reaches nothing, the reasoning is shown in full from here on, or in short again.)
            KeyCode::Char('o') if ctrl && self.live.is_screen() => {
                if !self.live.toggle_last() {
                    self.flash("Nothing here is shown in short");
                }
            }
            KeyCode::Char('o') if ctrl => {
                self.reasoning = !self.reasoning;
                let state = if self.reasoning { "in full" } else { "collapsed" };
                self.flash(&format!("Reasoning {state} from the next answer"));
            }
            KeyCode::Char('u') if ctrl => self.editor.delete_to_start(),
            KeyCode::Char('p') if ctrl => self.editor.up(),
            KeyCode::Char('w') if ctrl => self.editor.delete_word(),
            KeyCode::Char('a') if ctrl => self.editor.home(),
            KeyCode::Char('e') if ctrl => self.editor.end(),
            KeyCode::Char('j') if ctrl => self.editor.insert("\n"),
            KeyCode::Char('t') if ctrl => {
                if !self.editor.switch_layout() {
                    self.flash("ctrl+t turns the word before the cursor into the other keyboard layout");
                }
            }
            KeyCode::Char('?') if self.editor.is_empty() => self.help = !self.help,
            KeyCode::Char(c)
                if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) =>
            {
                if c == '@' && self.files.is_none() {
                    self.files = Some(kleene_core::tools::search::project_files(&self.root));
                }
                self.help = false;
                self.popup = Some(0);
                self.editor.insert(c.encode_utf8(&mut [0; 4]));
                self.typed += 1;
                if c == ' ' && self.layout_switch {
                    self.editor.fix_layout(self.typed);
                }
                // (A command's name is in English whatever the layout is: `/рудз` is `/help`, `!пше` is `!git`.)
                if self.retry_draft.is_none() {
                    self.fix_command(false);
                }
            }
            KeyCode::Enter if key.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) => {
                self.editor.insert("\n");
            }
            KeyCode::Enter if ctrl => self.send_now()?,
            KeyCode::Enter => self.on_enter()?,
            KeyCode::Tab
                if self.view == self.main
                    && self.flow_focus.is_some()
                    && self.editor.is_empty()
                    && !self.waits.is_empty() =>
            {
                self.flow_focus = Some((self.flow_focus.unwrap_or_default() + 1) % self.waits.len());
            }
            KeyCode::Tab => self.complete(),
            KeyCode::BackTab => self.cycle_mode(),
            KeyCode::Esc => self.on_esc()?,
            KeyCode::Backspace => {
                self.popup = Some(0);
                self.editor.backspace();
            }
            KeyCode::Delete => {
                self.popup = Some(0);
                self.editor.delete();
            }
            KeyCode::Left => self.editor.left(),
            KeyCode::Right => self.editor.right(),
            KeyCode::Home => self.editor.home(),
            KeyCode::End => self.editor.end(),
            KeyCode::Up if self.popup_open() => {
                self.popup = Some(
                    self.popup.unwrap_or_default().checked_sub(1).unwrap_or(self.suggestions().len().saturating_sub(1)),
                );
            }
            KeyCode::Down
                if self.retry_draft.is_none()
                    && (alt || self.editor.is_empty())
                    && (self.tray_len() > 0 || self.waiting().next().is_some()) =>
            {
                self.manage_agents()?;
            }
            KeyCode::Down if self.popup_open() => self.popup = Some(self.popup.unwrap_or_default() + 1),
            // The last queued message comes back to the input while it waits.
            KeyCode::Up if self.editor.is_empty() && self.ui.get(&self.view).is_some_and(|u| !u.queued.is_empty()) => {
                if let Some(last) = self.here().queued.pop() {
                    self.editor.set(&last.text);
                }
            }
            // (One the model has not read yet is taken back too: it comes as `Event::Unsent`.)
            KeyCode::Up if self.editor.is_empty() && self.view == self.main && !self.here().unread.is_empty() => {
                self.asked_back = true;
                self.agents.send(Command::TakeBack);
            }
            KeyCode::Up => self.editor.up(),
            KeyCode::Down => self.editor.down(),
            _ => {}
        }
        Ok(())
    }

    /// Shift+Tab: goes to the next mode and says which it is.
    fn cycle_mode(&mut self) {
        self.set_mode(self.mode.cycled());
        self.flash(match self.mode {
            Mode::Manual => "Manual · ask before changes",
            Mode::AcceptEdits => "Edit · allow file changes",
            Mode::Plan => "Plan · read only",
            Mode::Auto => "Auto · allow edits and commands",
        });
    }

    /// Sets the mode here and in the core.
    pub(super) fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.agents.send(Command::SetMode { mode });
    }

    /// Answers what was asked; the mode the answer turns on is set first, for the agent goes on in it.
    pub(super) fn answer(&mut self, asked: &Permission, choice: usize) {
        let (mode, answer) = asked.chosen(choice, self.mode);
        if let Some(mode) = mode {
            self.set_mode(mode);
        }
        self.agents.send(Command::Answer { id: asked.id, answer });
    }

    /// A key in the task list: move, open, `x` stops an agent at work, Esc closes.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    fn on_tray_key(&mut self, key: KeyEvent) -> Result<()> {
        let Some(focus) = self.tray_focus else { return Ok(()) };
        let len = tray::choices(self.agents.list(), self.main).len();
        match key.code {
            KeyCode::Up if focus == 0 => self.tray_focus = None,
            KeyCode::Up => self.tray_focus = Some(focus - 1),
            KeyCode::Down => self.tray_focus = Some((focus + 1).min(len.saturating_sub(1))),
            KeyCode::Esc => self.tray_focus = None,
            KeyCode::Enter => {
                if let Some(id) = self.tray_id(focus) {
                    self.switch(id)?;
                }
            }
            KeyCode::Char('x') => {
                if let Some(id) = self.tray_id(focus)
                    && self.agents.info(id).is_some_and(|a| a.status.is_active())
                {
                    self.agents.cancel(id);
                    self.tray_focus = None;
                    self.flash(&format!("cancelled agent {}", self.name(id)));
                }
            }
            KeyCode::Char(c @ '0'..='9') => {
                let id = u32::from(c) - u32::from('0');
                if tray::choices(self.agents.list(), self.main).iter().any(|a| a.id == id) {
                    self.switch(id)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// What the input could be completed to: commands after `/`, paths after `@`.
    pub(super) fn suggestions(&self) -> Vec<(String, String)> {
        if self.tray_focus.is_some()
            || self.read_only_task().is_some()
            || self.popup.is_none()
            || self.editor.has_pastes()
        {
            return Vec::new();
        }
        let text = self.editor.text();
        if text.starts_with('/') {
            let mut all = slash::suggestions(text);
            let word = text.split_whitespace().next().unwrap_or(text);
            if !text.contains(' ') {
                all.extend(
                    self.custom
                        .iter()
                        .filter(|c| format!("/{}", c.name).starts_with(word))
                        .map(|c| (format!("/{}", c.name), c.description.clone())),
                );
                all.extend(
                    self.flows
                        .iter()
                        .filter(|(name, _)| format!("/{name}").starts_with(word))
                        .map(|(name, about)| (format!("/{name}"), format!("flow: {about}"))),
                );
            } else if let Some(partial) = text.strip_prefix("/flow ").filter(|p| !p.contains(' ')) {
                // (`/flow <Tab>` names the flows of one's own, as `/flow <name> <input>` takes them.)
                all.extend(
                    self.flows
                        .iter()
                        .filter(|(name, _)| name.starts_with(partial))
                        .map(|(name, about)| (format!("/flow {name}"), format!("flow: {about}"))),
                );
            }
            return all;
        }
        let Some((_, query)) = mentions::typed(text) else { return Vec::new() };
        // (Your agents first, then the project's files.)
        let mut all: Vec<(String, String)> = self
            .named_agents
            .iter()
            .filter(|(name, _)| name.starts_with(query))
            .map(|(name, about)| (format!("@{name}"), format!("agent: {about}")))
            .collect();
        if let Some(files) = &self.files {
            let left = MOST_SUGGESTIONS.saturating_sub(all.len());
            all.extend(mentions::fuzzy(files, query, left).into_iter().map(|p| (format!("@{p}"), String::new())));
        }
        all
    }

    /// Whether suggestions are shown under the input.
    pub(super) fn popup_open(&self) -> bool {
        !self.suggestions().is_empty()
    }

    /// Puts the chosen suggestion in place of the word being typed.
    pub(super) fn complete(&mut self) {
        let suggestions = self.suggestions();
        let Some((insert, _)) = suggestions.get(self.popup.unwrap_or_default() % suggestions.len().max(1)) else {
            return;
        };
        let text = self.editor.text().to_string();
        let start = mentions::typed(&text).map_or(0, |(start, _)| start);
        self.editor.set(&format!("{}{insert} ", &text[..start]));
        self.popup = Some(0);
    }

    /// Ctrl+C: what works is interrupted; with nothing at work the text is cleared, then kleene is left.
    fn on_ctrl_c(&mut self) {
        if self.at_work() {
            self.interrupt();
        } else if !self.editor.is_empty() {
            self.editor.discard_to_history();
            self.flash("Cleared: ↑ brings it back");
        } else if self.exit_armed.is_some_and(|at| at.elapsed() < FLASH_FOR) {
            self.quit = true;
        } else {
            self.exit_armed = Some(Instant::now());
            self.warn("Press Ctrl-C again to exit");
        }
    }

    /// Esc: closes what is open, else stops the turn; twice within 0.8 s rewinds, or clears the input.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub(super) fn on_esc(&mut self) -> Result<()> {
        if std::mem::take(&mut self.help) {
            return Ok(());
        }
        if self.view != self.main {
            return self.switch(self.main);
        }
        if !self.at_work() && self.flow_focus.take().is_some() {
            return Ok(());
        }
        if self.at_work() {
            self.interrupt();
        } else if self.popup_open() {
            self.popup = None;
        } else if self.last_esc.is_some_and(|at| at.elapsed() < Duration::from_millis(800)) {
            self.last_esc = None;
            if self.editor.is_empty() {
                self.agents.send(Command::Rewind { turn: None, code: true, chat: true });
            } else {
                // (With text, as in Claude Code: it is cleared and kept in the history.)
                self.editor.discard_to_history();
                self.flash("Cleared: ↑ brings it back");
            }
        } else {
            self.last_esc = Some(Instant::now());
        }
        Ok(())
    }

    /// A key for the model card: closed on Esc, the chosen model put to use.
    ///
    /// # Errors
    ///
    /// Fails when the chosen model cannot be put to use.
    fn on_picker_key(&mut self, key: KeyEvent) -> Result<()> {
        let Some(card) = &mut self.picker else { return Ok(()) };
        match card.key(key) {
            Outcome::Stay => Ok(()),
            Outcome::Cancel => {
                self.picker = None;
                Ok(())
            }
            Outcome::Done(chosen) => {
                self.picker = None;
                self.use_model(chosen)
            }
        }
    }

    /// A key for the permission asked: move, a number, Enter; Esc and Ctrl+C refuse.
    fn on_permission_key(&mut self, key: KeyEvent) {
        let view = self.view;
        let Some(p) = self.ui.get_mut(&view).and_then(|u| u.permission.as_mut()) else { return };
        let last = p.choices().len() - 1;
        let choice = match key.code {
            KeyCode::Up => {
                p.selected = p.selected.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                p.selected = (p.selected + 1).min(last);
                None
            }
            KeyCode::Char(c @ '1'..='4') if c as usize - '1' as usize <= last => Some(c as usize - '1' as usize),
            KeyCode::Enter => Some(p.selected),
            KeyCode::Esc => Some(last),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                // (As a stop anywhere else: what waited for its turn is back in the input, not the next turn.)
                self.interrupt();
                Some(last)
            }
            _ => None,
        };
        let Some(choice) = choice else { return };
        let Some(ui) = self.ui.get_mut(&view) else { return };
        let Some(p) = ui.permission.take() else { return };
        if let Some(b) = &mut ui.busy {
            b.answered();
        }
        if view == self.main
            && let Some(voice) = &self.voice
        {
            voice.asked(p.id);
        }
        self.answer(&p, choice);
    }
}

/// macOS's terminals write a letter for Option with a key unless told to send Alt (Option+P is `π`): those letters
/// are the Alt keys they stand for, so that the keys work in a terminal as it comes. (The US layout's; they are not
/// typed into a prompt.)
fn option_as_alt(key: KeyEvent) -> KeyEvent {
    let KeyCode::Char(written) = key.code else { return key };
    let of = match written {
        'π' => 'p',
        '†' => 't',
        'µ' => 'm',
        '∫' => 'b',
        'ƒ' => 'f',
        '∂' => 'd',
        '√' => 'v',
        _ => return key,
    };
    if !cfg!(target_os = "macos") || key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
        return key;
    }
    KeyEvent::new(KeyCode::Char(of), KeyModifiers::ALT)
}
