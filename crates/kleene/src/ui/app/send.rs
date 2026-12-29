//! What the person sends: a message, a command, a reply to a flow, and taking one back.

use super::super::core::{AgentId, Answer, Command};
use super::super::frame::Busy;
use super::super::slash::{self, Parsed};
use super::{App, Queued};
use crate::render;
use anyhow::Result;
use kleene_core::events::Mode;

impl App {
    /// Spoken and typed replies use the same focused flow and its current step.
    pub(super) fn route_flow_reply(&mut self, text: &str, display: &str, dictated: bool) -> Result<bool> {
        if let Some(wait) = self.flow_focus.and_then(|i| self.waits.get(i)) {
            if self.ui.get(&self.main).is_some_and(|u| u.busy.is_some()) {
                self.keep_flow_draft(text, dictated);
                self.warn("Wait for the current step to finish");
                return Ok(true);
            }
            let Some(args) = wait.reply(text) else {
                self.keep_flow_draft(text, dictated);
                self.warn("Choose a word or number before your answer · Esc for chat");
                return Ok(true);
            };
            if dictated {
                self.voice_turn = true;
                self.voice_agent = Some(self.main);
            }
            self.flow_focus = None;
            self.print_user(text, display)?;
            self.here().busy = Some(Busy::new());
            self.agents.send(Command::Flow { args });
            return Ok(true);
        }
        if self.step.is_some()
            && (dictated
                || matches!(self.step_agents.as_slice(), [id] if self.ui.get(id).is_some_and(|ui| ui.person.is_some())))
        {
            let [agent] = self.step_agents.as_slice() else {
                self.keep_flow_draft(text, dictated);
                self.warn(if self.step_agents.is_empty() {
                    "Command running · draft kept"
                } else {
                    "Add #id before your message or use Alt+↓"
                });
                return Ok(true);
            };
            let agent = *agent;
            if self.ui.get(&agent).is_some_and(|ui| ui.permission.is_some()) {
                self.keep_flow_draft(text, dictated);
                self.warn("Alt+↓ to review the permission request");
                return Ok(true);
            }
            if dictated {
                self.voice_turn = true;
                self.voice_agent = Some(self.main);
            }
            let ui = self.ui.entry(agent).or_default();
            if let Some((id, _)) = ui.person.take() {
                if let Some(b) = &mut ui.busy {
                    b.answered();
                }
                self.agents.send(Command::Answer { id, answer: Answer::Text { text: text.to_owned() } });
                self.print_user(text, display)?;
                return Ok(true);
            }
            self.submit_message(agent, text.to_owned(), display.to_owned());
            return Ok(true);
        }
        Ok(false)
    }

    /// Puts back in the input an answer the flow did not take; the voice is told a dictated one was no request.
    fn keep_flow_draft(&mut self, text: &str, dictated: bool) {
        self.editor.set(text);
        if dictated && let Some(voice) = &self.voice {
            voice.aside();
        }
    }

    /// Leaves the editing of a task to retry: the draft put aside is back.
    pub(super) fn cancel_retry_edit(&mut self) {
        if let Some(draft) = self.retry_draft.take() {
            self.editor = draft;
            self.pasting = None;
            self.search = None;
            self.popup = None;
            self.typed = 0;
        }
    }

    /// Runs the task in view again with this text, as its next attempt, from main.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub(super) fn retry_task(&mut self, text: String) -> Result<()> {
        let previous = self.view;
        self.switch(self.main)?;
        self.agents.start(text, Some(previous));
        Ok(())
    }

    /// Gives a message that was not read back to its agent's input, before the draft there.
    pub(super) fn restore(&mut self, id: AgentId, text: &str, stopped: bool) {
        if id == self.view {
            self.take_back(text, stopped);
        } else {
            let editor = &mut self.ui.entry(id).or_default().draft;
            let draft = editor.take();
            editor.set(text);
            if !draft.is_empty() {
                editor.insert(&format!("\n{draft}"));
            }
            self.warn(&format!("Draft restored · /agent {id} to open"));
        }
    }

    /// Puts a message that was not sent back in the input, before what is typed there; `stopped`: the turn was
    /// stopped, and it was not only the message taken back while the turn works on.
    fn take_back(&mut self, text: &str, stopped: bool) {
        let draft = self.editor.take();
        self.editor.set(text);
        if !draft.trim().is_empty() {
            self.editor.insert(&format!("\n{draft}"));
        }
        self.flash(if stopped {
            "Stopped. The message that waited is back in the input: ⏎ sends it"
        } else {
            "The message that waited is back in the input, and the turn works on: ⏎ sends it again"
        });
    }

    /// Stops what works in the view: nothing goes on after it. What waited is back in the input (see
    /// `Event::Unsent` too).
    pub(super) fn interrupt(&mut self) {
        self.agents.cancel(self.view);
        let waited: Vec<String> = self.here().queued.drain(..).map(|q| q.text).collect();
        if !waited.is_empty() {
            self.take_back(&waited.join("\n\n"), true);
        }
    }

    /// Ctrl+X Ctrl+S, Ctrl+Enter: what waits, and what is typed, goes to the main agent now. The command or the agent
    /// it waits on runs on in the background; a reply being written, or what cannot go there, is stopped.
    pub(super) fn send_now(&mut self) -> Result<()> {
        let typed = !self.editor.is_empty();
        if typed {
            self.on_enter()?;
            // (Enter only completed a word, or went to the next line: the message is still being written.)
            if !self.editor.is_empty() {
                return Ok(());
            }
        }
        let main = self.view == self.main;
        let here = self.here();
        if main && !here.unread.is_empty() {
            self.agents.send(Command::SendNow);
        } else if main && !here.queued.is_empty() {
            // (The first of the queue starts as soon as the turn has ended.)
            self.agents.cancel(self.main);
        } else if !typed {
            self.flash("No message waits to be sent");
        }
        Ok(())
    }

    /// A typed `/name args` as the message of the person's own command `name`; a flow's name runs that flow.
    fn custom_command(&self, text: &str) -> Option<Command> {
        let rest = text.trim().strip_prefix('/')?;
        let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if !self.custom.iter().any(|c| c.name == name) && self.flows.iter().any(|(f, _)| f == name) {
            return Some(Command::Flow { args: format!("{name} {args}") });
        }
        let task = self.custom.iter().find(|c| c.name == name)?.task(args);
        Some(Command::Start { task })
    }

    /// Ctrl+B: the command, the MCP call or the agent that the agent in view waits on goes on in the background, and
    /// so does the turn without it.
    pub(super) fn send_to_background(&mut self) {
        let busy = self.ui.get(&self.view).and_then(|u| u.busy.as_ref());
        if busy.is_some_and(|b| b.waits_from.is_some()) {
            self.agents.send(Command::SendToBackground { agent: self.view });
        } else {
            self.flash("No command running to send to the background");
        }
    }

    /// A command's name typed with the Russian layout on, put in English; `whole`: the line is being sent.
    pub(super) fn fix_command(&mut self, whole: bool) {
        if !self.editor.text().starts_with(['/', '!', '.']) {
            return;
        }
        let names: Vec<String> = slash::COMMANDS
            .iter()
            .map(|c| c.name.to_string())
            .chain(self.custom.iter().map(|c| format!("/{}", c.name)))
            .chain(self.flows.iter().map(|(name, _)| format!("/{name}")))
            .collect();
        self.editor.fix_command(whole, &|typed| names.iter().any(|name| name.starts_with(typed)));
    }

    /// Sends a message to an agent at work, unread until its model hears it.
    fn submit_message(&mut self, agent: AgentId, text: String, display: String) {
        self.receipt += 1;
        let message = self.receipt;
        self.ui.entry(agent).or_default().unread.push(Queued {
            message: Some(message),
            text: text.clone(),
            display,
            dictated: false,
        });
        self.agents.send(Command::Submit { agent, message, text });
        if self.view != agent {
            self.flash(&format!("Queued for agent {agent}"));
        }
    }

    /// Enter: completes a suggestion, else sends the input as a command, an answer or a message.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub(super) fn on_enter(&mut self) -> Result<()> {
        self.fix_command(true);
        let typed = self.editor.text().trim().to_string();
        let exact = slash::COMMANDS.iter().any(|c| c.name == typed)
            || self.flows.iter().any(|(name, _)| typed.strip_prefix('/') == Some(name.as_str()));
        if self.popup_open() && (!exact || self.popup.unwrap_or_default() != 0) {
            self.complete();
            return Ok(());
        }
        if self.editor.continues_line() {
            return Ok(());
        }
        let display = self.editor.display_text();
        let text = self.editor.take();
        if text.trim().is_empty() {
            return Ok(());
        }
        // (Sent by hand while the microphone is on: the request being said is over.)
        self.editor.forget_heard();
        if std::mem::take(&mut self.listening)
            && let Some(voice) = &self.voice
        {
            voice.drop_request();
        }
        // A named recipient wins over a simultaneous question in the main conversation.
        if self.view == self.main
            && let Some((tag, body)) = text.trim().split_once(char::is_whitespace)
            && let Some(agent) = tag.strip_prefix('#').and_then(|s| s.parse::<u32>().ok())
            && agent != self.main
            && (self.step.is_some() || self.ui.get(&agent).is_some_and(|ui| ui.person.is_some()))
        {
            if let Some(ui) = self.ui.get_mut(&agent)
                && let Some((id, _)) = ui.person.take()
            {
                if let Some(b) = &mut ui.busy {
                    b.answered();
                }
                self.agents.send(Command::Answer { id, answer: Answer::Text { text: body.trim().into() } });
                return self.print_user(&text, &display);
            }
            if self.step_agents.contains(&agent) && self.ui.get(&agent).is_none_or(|ui| ui.permission.is_none()) {
                self.submit_message(agent, body.trim().to_owned(), display);
            } else {
                self.editor.set(&text);
                self.warn("This agent cannot receive that message · Alt+↓ to inspect");
            }
            return Ok(());
        }
        if let Some((id, _)) = self.here().person.take() {
            self.print(&render::user(&display))?;
            if let Some(b) = &mut self.here().busy {
                b.answered();
            }
            self.agents.send(Command::Answer { id, answer: Answer::Text { text } });
            return Ok(());
        }
        if let Some(command) = text.trim().strip_prefix('!') {
            self.print(&render::user(display.trim()))?;
            self.agents.send(Command::Shell { command: command.trim().to_string() });
            return Ok(());
        }
        if text.trim() == "/retry" {
            let last = self.here().last_task.clone();
            if last.is_empty() {
                self.warn("No previous task in this chat");
            } else {
                self.editor.set(&last);
                self.flash("Edit the task · Enter to retry");
            }
            return Ok(());
        }
        if let Some(id) = text.trim().strip_prefix("/agent ").and_then(|s| s.parse::<u32>().ok()) {
            if id == self.main || self.agents.info(id).is_some() {
                return self.switch(id);
            }
            self.warn("Unknown agent · use /agents");
            return Ok(());
        }
        if self.view == self.main && text.trim() == "/flow" && !self.waits.is_empty() {
            self.flow_focus = Some(self.waits.len() - 1);
        }
        let parsed = self.custom_command(&text).map(Parsed::Core).or_else(|| slash::parse(&text));
        let plain = parsed.is_none();
        if plain && self.view == self.main && self.route_flow_reply(&text, &display, false)? {
            return Ok(());
        }
        if plain
            && self.view != self.main
            && self.agents.info(self.view).is_some_and(|a| a.command || !a.status.is_active())
        {
            self.editor.set(&text);
            self.warn("This task cannot receive messages · Esc returns to main · draft saved here");
            return Ok(());
        }
        if (self.here().busy.is_some() || self.view != self.main) && plain {
            self.submit_message(self.view, text.trim().to_owned(), display);
            return Ok(());
        }
        let starts_a_run = match parsed {
            None | Some(Parsed::Core(Command::Start { .. } | Command::Flow { .. })) => true,
            Some(Parsed::Plan(task)) => !task.is_empty(),
            Some(_) => false,
        };
        if starts_a_run && self.view != self.main {
            self.switch(self.main)?;
        }
        if self.here().busy.is_some() && starts_a_run {
            // Shown above the input as queued; ↑ takes the last one back.
            self.here().queued.push(Queued { message: None, text, display, dictated: false });
            return Ok(());
        }
        self.start_in(self.view, &text, &display)
    }

    /// Carries out a typed line for agent `id` (the one in view, or one whose queue it waited in).
    pub(super) fn start_in(&mut self, id: AgentId, text: &str, display: &str) -> Result<()> {
        let parsed = match self.custom_command(text) {
            Some(start) => Some(Parsed::Core(start)),
            None => slash::parse(text),
        };
        let command = match parsed {
            None => Command::Start { task: text.trim().to_string() },
            Some(Parsed::Core(c)) => c,
            Some(Parsed::Help) => return self.print(&super::super::help_lines()),
            Some(Parsed::Agents) => return self.open_tasks(),
            Some(Parsed::Update) => return self.update(),
            Some(Parsed::LayoutSwitch(on)) => {
                let on = on.unwrap_or(!self.layout_switch);
                self.layout_switch = on;
                let kept = crate::settings::keep_layout_switch(on)
                    .err()
                    .map(|e| format!(" (not kept for the next start: {e})"))
                    .unwrap_or_default();
                let text = if on {
                    "Layout switch on: a word typed in the wrong keyboard layout is fixed as you type it; ctrl+_ undoes one."
                } else {
                    "Layout switch off: ctrl+t still switches the word before the cursor."
                };
                return self.say(&format!("{text}{kept}"));
            }
            Some(Parsed::PickModel) => {
                self.open_picker();
                return Ok(());
            }
            Some(Parsed::Plan(task)) => {
                self.set_mode(Mode::Plan);
                if task.is_empty() {
                    return self.say("Plan mode: nothing is changed until you approve a plan. shift+tab leaves it.");
                }
                Command::Start { task }
            }
            Some(Parsed::Voice(on)) => return self.set_voice_on(on.unwrap_or(self.voice.is_none())),
            Some(Parsed::Exit) => {
                self.quit = true;
                return Ok(());
            }
            Some(Parsed::Usage(why)) => return self.say(&why),
            Some(Parsed::Settings) => return self.say(&self.settings_now()),
            Some(Parsed::Background(task)) => {
                self.agents.start(task, None);
                return Ok(());
            }
        };
        if matches!(command, Command::Clear | Command::Resume { .. }) {
            self.flow_focus = None;
            let main = self.ui.entry(self.main).or_default();
            let waiting = std::mem::take(&mut main.queued);
            if !waiting.is_empty() {
                self.restore(
                    self.main,
                    &waiting.into_iter().map(Queued::original).collect::<Vec<_>>().join("\n\n"),
                    true,
                );
            }
        }
        if id == self.view {
            self.print_user(text, display)?;
        }
        if let Command::Start { task } = command {
            let ui = self.ui.entry(id).or_default();
            ui.busy = Some(Busy::new());
            ui.last_task = text.into();
            self.agents.run(&task);
        } else {
            // (A flow runs in the main agent's place, whatever view it was typed in: shown as working until it ends.)
            if matches!(command, Command::Flow { .. }) {
                self.ui.entry(self.main).or_default().last_task = text.into();
                self.ui.entry(self.main).or_default().busy = Some(Busy::new());
            }
            self.agents.send(command);
        }
        Ok(())
    }
}
