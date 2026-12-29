//! What an agent's events print and change in the app.

use super::super::core::AgentId;
use super::super::frame::{Busy, Permission};
use super::{AgentUi, App, Queued, WaitingFlow, agents_hint, on_this_computer};
use crate::render::{self, Options};
use crate::text::{Line, style};
use crate::voice;
use anyhow::Result;
use crossterm::terminal;
use kleene_core::events::{Event, Phase, Tone};

impl App {
    /// The options `e` of agent `id` is shown with: the first reasoning of a turn is in full whatever the person
    /// chose, since it says what the agent took on and will do; the rest is as chosen.
    pub(super) fn options_for(&mut self, id: AgentId, e: &Event) -> Options {
        let options = self.options();
        if let Event::Thought { .. } = e
            && let Some(ui) = self.ui.get_mut(&id)
            && !std::mem::replace(&mut ui.thought_shown, true)
        {
            return Options { reasoning: true, ..options };
        }
        options
    }

    /// Takes one event of an agent: its state here is updated, and it is printed when that agent is in view.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub(super) fn on_core(&mut self, id: AgentId, e: &Event) -> Result<()> {
        if id == self.main {
            match e {
                Event::FlowWaits { run, revision, input, flow, state, words } => {
                    self.waits.retain(|w| w.run != *run);
                    self.waits.push(WaitingFlow {
                        revision: *revision,
                        input: input.clone(),
                        run: run.clone(),
                        flow: flow.clone(),
                        state: state.clone(),
                        words: words.clone(),
                    });
                    self.step = None;
                    self.step_agents.clear();
                    if self.view == self.main && self.editor.is_empty() {
                        self.flow_focus = Some(self.waits.len() - 1);
                    }
                }
                // (Of a conversation that goes on: its `Kept` came just before, and cleared the list.)
                Event::FlowsWaiting { runs } => {
                    self.waits = runs
                        .iter()
                        .cloned()
                        .map(|w| WaitingFlow {
                            run: w.run,
                            revision: w.revision,
                            input: w.input,
                            flow: w.flow,
                            state: w.state,
                            words: w.words,
                        })
                        .collect();
                }
                Event::FlowStarted { run, .. } | Event::FlowEnded { run, .. } => {
                    self.waits.retain(|w| w.run != *run);
                    self.flow_focus = None;
                    self.step = None;
                    self.step_agents.clear();
                }
                Event::AgentFinished { agent } => self.step_agents.retain(|a| a != agent),
                Event::FlowStep { flow, state, agent, .. } => {
                    if *agent != 0 {
                        self.step_agents.push(*agent);
                    }
                    self.step = Some(format!("{flow} › {state}"));
                }
                _ => {}
            }
        }
        let ui = self.ui.entry(id).or_default();
        if id == self.main && matches!(e, Event::TurnStarted { .. }) {
            // A chat turn temporarily replaces the running flow's timer and tool display.
            let outer = if self.main_turns.is_empty() { None } else { ui.busy.take() };
            self.main_turns.push(outer);
        }
        track(ui, e);
        if id == self.main && matches!(e, Event::TurnFinished { .. }) {
            ui.busy = self.main_turns.pop().flatten();
            if self.main_turns.is_empty() {
                self.step = None;
                self.step_agents.clear();
            }
        }
        if matches!(e, Event::TurnFinished { .. }) {
            self.plan.spent();
        }
        // (A dictated run that hands out agents goes on in the background: how it ends is still said.)
        if id == self.main || (self.voice_turn && self.voice_agent == Some(id)) {
            self.tell_voice(e);
        }
        // (The agents a dictated request was handed out to: how many are done is what the voice says of it.)
        if self.voice_turn
            && matches!(e, Event::TurnFinished { .. })
            && let (Some(voice), Some(asked)) = (&self.voice, self.voice_agent)
        {
            let list = self.agents.list();
            let language = self.voice_running_language;
            let mine: Vec<_> = list.iter().filter(|a| a.parent == Some(asked)).collect();
            let at_work = mine.iter().filter(|a| a.status.is_active()).count();
            let done = mine.len() - at_work;
            voice.progress((!mine.is_empty()).then(|| voice::talk::agents_progress(done, mine.len(), language)));
        }
        if id == self.main && matches!(e, Event::Kept { id: None, .. }) {
            self.switch(self.main)?;
            self.live.clear_history(&mut self.out)?;
        }
        if id == self.main
            && let Event::Kept { id, resumed } = e
        {
            if *resumed || id.is_none() {
                self.flow_focus = None;
                self.waits.clear();
            }
            // (Another conversation, or a new one: the list of the one before is not its own.)
            if id.is_none() || (self.kept.is_some() && self.kept != *id) {
                self.ui.entry(self.main).or_default().last_task.clear();
                self.ui.entry(self.main).or_default().tasks.clear();
                self.ui.entry(self.main).or_default().progress = None;
            }
            self.kept.clone_from(id);
        }
        if let Event::Unsent { message, text } = e {
            let stopped = !(id == self.main && std::mem::take(&mut self.asked_back));
            let unread = &mut self.ui.entry(id).or_default().unread;
            if let Some(at) = unread.iter().position(|q| q.matches(*message, text)) {
                let item = unread.remove(at);
                self.restore(id, &item.original(), stopped);
            } else if message.is_none() {
                self.restore(id, text, stopped);
            }
        }
        // (Read before ↑ reached it, or the turn ended: nothing comes back for that ↑ any more.)
        if id == self.main && matches!(e, Event::Heard { .. } | Event::TurnFinished { .. }) {
            self.asked_back = false;
        }
        if let Event::Heard { message, text } = e {
            return self.heard(id, *message, text);
        }
        // (A background agent that was stopped reads nothing more.)
        if let Event::TurnFinished { result } = e
            && id != self.main
            && result.stop == Some(kleene_core::events::Stop::Cancelled)
        {
            let pending = std::mem::take(&mut self.ui.entry(id).or_default().unread);
            if !pending.is_empty() {
                self.restore(id, &pending.into_iter().map(Queued::original).collect::<Vec<_>>().join("\n\n"), true);
            }
        }
        if let Event::Settings { mode, effort, model } = e {
            if id == self.main {
                self.model.clone_from(model);
            }
            let changed = *effort != self.effort;
            self.mode = *mode;
            self.effort = *effort;
            if changed && id == self.view {
                self.say(&format!("Effort {effort} · model {model}"))?;
            }
        }
        // (What is shown in short, a click opens in full.)
        let options = self.options_for(id, e);
        let mut lines = render::event(e, options);
        // (The task list leaves the screen with the turn that finished it: how far it came stays in the conversation.)
        if matches!(e, Event::TurnFinished { .. })
            && let Some(tasks) = self.ui.get(&id).map(|u| &u.tasks).filter(|tasks| !tasks.is_empty())
        {
            let done = tasks.iter().filter(|(_, done)| *done).count();
            lines.insert(0, Line::styled(format!("☑ Tasks {done}/{}", tasks.len()), style::dim()));
        }
        let full = render::unfolded(e, options).filter(|_| !lines.is_empty());
        if id == self.view {
            self.print(&lines)?;
        } else {
            self.live.keep(id, &lines);
            self.notify(id, e)?;
        }
        if let Some(full) = full {
            self.live.fold((id != self.view).then_some(id), lines.len(), lines.len(), full);
        }
        // (No server to work with, and an agent on this computer that can: said where the failure is.
        // A person typed `claude` as a request, twice, to a server that was not there.)
        if let Event::TurnFinished { result } = e
            && id == self.main
            && result.reason.as_deref().is_some_and(|r| r.starts_with("Cannot reach model server"))
            && kleene_core::model::cli::parse(&self.model).is_none()
            && let Some(hint) = agents_hint(&on_this_computer())
        {
            self.print(&render::event(&Event::Note { tone: Tone::Info, text: hint.trim().into() }, self.options()))?;
        }
        let free = self.ui.get(&id).is_some_and(|u| u.busy.is_none());
        if free && let Some(next) = self.ui.get_mut(&id).filter(|u| !u.queued.is_empty()).map(|u| u.queued.remove(0)) {
            self.start_queued(id, &next)?;
        }
        Ok(())
    }

    /// The person's message as it was shown in the input; a click on it opens the pasted text in full.
    pub(super) fn print_user(&mut self, text: &str, display: &str) -> Result<()> {
        let lines = render::user(display.trim());
        self.print(&lines)?;
        if display.trim() != text.trim() {
            self.live.fold(None, lines.len(), lines.len(), render::user(text.trim()));
        }
        Ok(())
    }

    /// Agent `id`'s model reads `text` now: it is in the conversation from here.
    fn heard(&mut self, id: AgentId, message: Option<u64>, text: &str) -> Result<()> {
        let unread = &mut self.ui.entry(id).or_default().unread;
        let shown = match unread.iter().position(|q| q.matches(message, text)) {
            Some(at) => {
                let display = unread.remove(at).display;
                if self.view == id || (self.view == self.main && self.step_agents.contains(&id)) {
                    self.print_user(text, &display)?;
                }
                if self.view != id {
                    self.live.keep(id, &render::user(&display));
                }
                return Ok(());
            }
            // (One that did not wait was printed as it was sent.)
            None if id == self.main => return Ok(()),
            // (The main agent told it.)
            None => text.to_string(),
        };
        if self.view == id {
            return self.print(&render::user(&shown));
        }
        // (Kept for when the agent is opened again: its transcript is not read anew.)
        self.live.keep(id, &render::user(&shown));
        Ok(())
    }

    /// Starts for agent `id` what waited in its queue; a dictated request's run is the voice's from here.
    fn start_queued(&mut self, id: AgentId, next: &Queued) -> Result<()> {
        if next.dictated {
            self.voice_turn = true;
            self.voice_agent = Some(id);
        }
        self.start_in(id, &next.text, &next.display)
    }

    /// One line about what a background agent did that needs a look.
    pub(super) fn notify(&mut self, id: AgentId, e: &Event) -> Result<()> {
        match e {
            Event::PermissionAsked { .. } | Event::PlanAsked { .. } | Event::QuestionAsked { .. } => {
                self.warn(&format!("{} needs you", self.task_title(id, 14)));
            }
            Event::TurnFinished { result } => {
                let attempt = self.agents.info(id).map_or(1, |a| a.attempt);
                let retry = if attempt > 1 { format!(" · ×{attempt}") } else { String::new() };
                let status = match status_word(result) {
                    "failed" => "✗",
                    "done" => "✓",
                    other => other,
                };
                // Reserve the note marker and margins before fitting the title.
                let title = self.task_title(id, 8 + crate::text::width(status) + crate::text::width(&retry));
                let mut text = format!("{status} {title}{retry}");
                let open = format!(" · /agent {id}");
                if id != self.main
                    && crate::text::width(&text) + crate::text::width(&open) + 7
                        <= terminal::size().map_or(80, |(w, _)| usize::from(w))
                {
                    text.push_str(&open);
                }
                self.print(&render::event(&Event::Note { tone: Tone::Info, text }, self.options()))?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// How a turn ended, in a word.
pub(super) fn status_word(result: &kleene_core::events::TurnResult) -> &'static str {
    use kleene_core::events::{Status, Stop};
    match (result.status, result.stop) {
        (Status::Done, _) => "done",
        (Status::Stopped, Some(Stop::Cancelled)) => "cancelled",
        (Status::Stopped, _) => "stopped",
        (Status::Failed, _) => "failed",
    }
}

/// Keeps an agent's live state in step with its events.
pub(super) fn track(ui: &mut AgentUi, e: &Event) {
    match e {
        Event::TurnStarted { .. } => {
            ui.failed = false;
            ui.tasks.clear();
            ui.progress = None;
            ui.thought_shown = false;
            ui.busy.get_or_insert_with(Busy::new);
        }
        Event::ModelStarted { effort, model } => {
            ui.effort = Some(*effort);
            ui.model.clone_from(model);
            if let Some(b) = &mut ui.busy {
                b.earlier_tokens += b.tokens;
                b.tokens = 0;
                b.phase = Phase::Thinking;
            }
        }
        Event::ModelProgress { phase, tokens } => {
            if let Some(b) = &mut ui.busy {
                b.phase = *phase;
                b.tokens = *tokens;
            }
        }
        Event::ToolStarted { title, waits } => {
            if let Some(b) = &mut ui.busy {
                b.tool = Some(title.clone());
                b.waits_from = waits.then(|| b.working());
                (b.log, b.log_open) = (Vec::new(), false);
            }
        }
        Event::ToolProgress { lines } => {
            if let Some(b) = &mut ui.busy {
                b.log.clone_from(lines);
            }
        }
        Event::ToolFinished { view, .. } => {
            if let Some(b) = &mut ui.busy {
                (b.tool, b.waits_from) = (None, None);
                (b.log, b.log_open) = (Vec::new(), false);
            }
            if let kleene_core::tools::View::Checklist(items, progress) = view {
                ui.tasks.clone_from(items);
                ui.progress = *progress;
            }
        }
        Event::PermissionAsked { id, title, question, effect, preview, kind, .. } => {
            if let Some(b) = &mut ui.busy {
                b.wait();
            }
            ui.permission = Some(Permission {
                id: *id,
                title: title.clone(),
                question: question.clone(),
                effect: *effect,
                preview: preview.clone(),
                selected: 0,
                plan: false,
                kind: kind.clone(),
            });
        }
        Event::PlanAsked { id, .. } => {
            if let Some(b) = &mut ui.busy {
                b.wait();
            }
            ui.permission = Some(Permission {
                id: *id,
                title: "Plan".into(),
                question: "The plan is above. Would you like to proceed?".into(),
                effect: kleene_core::tools::Effect::Observe,
                preview: None,
                selected: 0,
                kind: None,
                plan: true,
            });
        }
        Event::QuestionAsked { id, question, .. } => {
            if let Some(b) = &mut ui.busy {
                b.wait();
            }
            ui.person = Some((*id, question.clone()));
        }
        Event::TurnFinished { result } => {
            ui.failed = result.status == kleene_core::events::Status::Failed;
            ui.effort = None;
            ui.model = None;
            ui.busy = None;
            ui.permission = None;
            ui.person = None;
        }
        _ => {}
    }
}
