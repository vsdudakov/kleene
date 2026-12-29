//! The mouse and the clipboard: clicks, the selection, and what is pasted.

use super::super::clipboard;
use super::super::frame;
use super::super::live::Target;
use super::super::tray;
use super::{App, DOUBLE_CLICK, MOUSE_LEFT_FOR, PASTE_WAIT};
use anyhow::Result;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use kleene_core::model::images;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

impl App {
    /// Whether the command running in the view has printed anything to open.
    pub(super) fn has_log(&self) -> bool {
        self.ui.get(&self.view).and_then(|u| u.busy.as_ref()).is_some_and(|b| !b.log.is_empty())
    }

    /// Opens or closes the log of the turn at work.
    pub(super) fn toggle_log(&mut self) {
        if let Some(b) = &mut self.here().busy {
            b.log_open = !b.log_open;
        }
    }

    /// What a click on this row of the screen does, if anything.
    fn target_under(&self, mouse: MouseEvent) -> Option<Target> {
        let row = usize::from(mouse.row).checked_sub(usize::from(self.live.top()?))?;
        frame::frame(&self.view()).targets.iter().find(|(r, _)| *r == row).map(|(_, target)| *target)
    }

    /// Does what a click on a row of the frame asks.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub(super) fn click_target(&mut self, target: Target) -> Result<()> {
        match target {
            Target::Log => self.toggle_log(),
            Target::Tasks => self.tasks_open = !self.tasks_open,
            Target::Update => self.update()?,
            // (In an agent the row says the way back: a click takes it.)
            Target::Agents if self.view != self.main => self.switch(self.main)?,
            Target::Agents => self.manage_agents()?,
            Target::Agent(index) => {
                if let Some(id) = self.tray_id(index) {
                    self.switch(id)?;
                }
            }
        }
        Ok(())
    }

    /// Clicks are asked for only while there is something to click on, and not for a while after the mouse was used for
    /// something else: the wheel and a selection are the terminal's own.
    pub(super) fn ask_for_clicks(&mut self) -> Result<()> {
        let resting = self.mouse_left.is_some_and(|at| at.elapsed() < MOUSE_LEFT_FOR);
        let wanted = self.live.is_screen()
            || !resting
                && self.live.top().is_some()
                && (!self.editor.is_empty()
                    || self.has_log()
                    || self.tray_focus.is_some()
                    || (self.view == self.main && !tray::listed(self.agents.list(), self.main).is_empty()));
        if wanted != self.clicks {
            self.clicks = wanted;
            super::super::clicks(&mut self.out, wanted)?;
        }
        Ok(())
    }

    /// The mouse on the input's text: a click puts the cursor there, a drag or a double click selects, the right
    /// button copies what is selected, else pastes. Beside it the mouse is left to the terminal from here on: the next
    /// turn of the wheel scrolls, the next drag selects.
    pub(super) fn on_mouse(&mut self, mouse: MouseEvent) -> Result<()> {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if self.live.select_start(mouse.row, mouse.column) => {}
            MouseEventKind::Drag(MouseButton::Left) if self.live.is_screen() && !self.dragging => {
                self.live.select_drag(mouse.row, mouse.column);
            }
            MouseEventKind::Up(MouseButton::Left) if self.live.is_screen() && !self.dragging => {
                // (Pressed and let go with nothing selected: a click, which opens what the row shows in short.)
                let clicked = self.live.pressed();
                if let Some(text) = self.live.select_end() {
                    match clipboard::copy(&text, &mut self.out) {
                        Ok(()) => self.flash("Copied"),
                        Err(e) => self.warn(&format!("Not copied: {e}")),
                    }
                } else if clicked {
                    self.live.toggle();
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(target) = self.target_under(mouse) {
                    return self.click_target(target);
                }
                let Some((line, col)) = self.under_mouse(mouse, false) else {
                    self.mouse_left = Some(Instant::now());
                    return Ok(());
                };
                let again = self.pressed.take().is_some_and(|(at, column, row)| {
                    at.elapsed() < DOUBLE_CLICK && (column, row) == (mouse.column, mouse.row)
                });
                self.editor.click(line, col);
                if again {
                    self.editor.select_word();
                } else {
                    self.pressed = Some((Instant::now(), mouse.column, mouse.row));
                }
                self.dragging = !again;
                self.typed = 0;
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging => {
                if let Some((line, col)) = self.under_mouse(mouse, true) {
                    self.editor.drag(line, col);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.dragging = false;
                if self.editor.selected_text().is_some() {
                    self.flash("ctrl+c or right click copies · ctrl+x cuts");
                }
            }
            MouseEventKind::Down(MouseButton::Right) if self.under_mouse(mouse, false).is_some() => {
                if self.editor.selected_text().is_some() {
                    self.copy_selection();
                } else {
                    self.paste_clipboard();
                }
            }
            MouseEventKind::ScrollUp if self.live.is_screen() => self.live.scroll_by(3),
            MouseEventKind::ScrollDown if self.live.is_screen() => self.live.scroll_by(-3),
            MouseEventKind::Down(_)
            | MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => self.mouse_left = Some(Instant::now()),
            _ => {}
        }
        Ok(())
    }

    /// The line of what is shown and the column of it under the mouse, when it is on the input's text; `near`: else
    /// those of the text's nearest row (a drag goes on beside it).
    fn under_mouse(&self, mouse: MouseEvent, near: bool) -> Option<(usize, usize)> {
        let f = frame::frame(&self.view());
        let row = usize::from(mouse.row).saturating_sub(usize::from(self.live.top()?));
        let on = f.input.iter().find(|r| r.row == row);
        let r = if near { on.or_else(|| f.input.iter().min_by_key(|r| r.row.abs_diff(row)))? } else { on? };
        let col = usize::from(mouse.column).saturating_sub(frame::INPUT_LEFT);
        // (Past the end of a row that goes on: the row's last letter, not the next row's first.)
        let col = if r.goes_on { col.min(r.width.saturating_sub(1)) } else { col };
        Some((r.line, r.from + col))
    }

    /// Cuts the input's selection to the clipboard: left in place when the copy fails.
    pub(super) fn copy_selection_and_delete(&mut self) {
        let Some(text) = self.editor.selected_text() else { return };
        match clipboard::copy(text, &mut self.out) {
            Ok(()) => {
                self.editor.delete_selection();
            }
            Err(e) => self.warn(&format!("Not cut: {e}")),
        }
    }

    /// Copies the input's selection to the clipboard and drops the selection.
    pub(super) fn copy_selection(&mut self) {
        let Some(text) = self.editor.selected_text() else { return };
        match clipboard::copy(text, &mut self.out) {
            Ok(()) => self.flash("Copied"),
            Err(e) => self.warn(&format!("Not copied: {e}")),
        }
        self.editor.deselect();
    }

    /// Pasted text; a picture where its file was dropped on the terminal, or where the terminal had no text to paste
    /// (Cmd+V with a picture in the clipboard, in some of them).
    pub(super) fn on_paste(&mut self, text: &str) {
        if self.retry_draft.is_none() && self.read_only_task().is_some() {
            self.flash("Read only · Esc back to chat");
            return;
        }
        if text.is_empty() {
            self.paste_clipboard();
            return;
        }
        // (In a shell command a path is a path.)
        let dropped = if self.editor.text().trim_start().starts_with('!') { None } else { clipboard::dropped(text) };
        let kept: Option<Vec<String>> =
            dropped.and_then(|files| files.iter().map(|f| Some(images::keep(&self.root, f).ok()?.marker())).collect());
        match kept {
            Some(markers) => self.editor.insert(&format!("{} ", markers.join(" "))),
            None => self.editor.paste(text),
        }
    }

    /// Ctrl+V: the clipboard's picture, else its text.
    pub(super) fn paste_clipboard(&mut self) {
        self.popup = Some(0);
        self.pasting = Some((clipboard::read(&self.root), Instant::now()));
    }

    /// Waits up to `wait` for the clipboard, and puts what it has in the input; false while it has not answered.
    pub(super) fn on_clipboard(&mut self, wait: Duration) -> bool {
        let Some((answer, since)) = &self.pasting else { return false };
        let content = match answer.recv_timeout(wait) {
            Ok(content) => content,
            Err(RecvTimeoutError::Timeout) if since.elapsed() < PASTE_WAIT => return false,
            Err(_) => Err("The clipboard does not answer: nothing is pasted".into()),
        };
        self.pasting = None;
        if self.retry_draft.is_none() && self.read_only_task().is_some() {
            self.flash("Read only · Esc back to chat");
            return true;
        }
        match content {
            Ok(clipboard::Content::Picture(marker)) => self.editor.insert(&format!("{marker} ")),
            Ok(clipboard::Content::Text(text)) => self.editor.paste(&text),
            Err(why) => self.warn(&why),
        }
        true
    }
}
