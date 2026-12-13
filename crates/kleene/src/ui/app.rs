//! The interactive app: the input, the agent being viewed, the tray of
//! background agents, and what their events print.

use super::frame::{self, Busy, Permission};
use super::input::Editor;
use super::live::Live;
use super::mentions;
use super::slash::{self, Parsed};
use super::tray;
use crate::render::{self, Options};
use crate::text::{Line, style};
use crate::voice::{self, Allow, Heard, Voice};
use anyhow::Result;
use crossterm::event::{self, Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use kleene_core::Mode;
use kleene_core::agents::{AgentId, AgentStatus, Agents, name_of};
use kleene_core::events::{Answer, Command, Event, Phase, Tone};
use kleene_core::model::Effort;
use kleene_core::session::{AUTO, CHAT};
use std::collections::HashMap;
use std::io::{self, Stdout, Write};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(80);
const FLASH_FOR: Duration = Duration::from_secs(3);
const MAIN: &str = "main";
const MOST_SUGGESTIONS: usize = 8;

/// A message that waits for its agent to be free.
#[derive(Debug, PartialEq, Eq)]
struct Queued {
    text: String,
    /// As the input showed it (a paste collapsed).
    display: String,
    /// Said, not typed: how its run ends is said aloud, once it is that run's turn.
    dictated: bool,
}

/// What the UI keeps per agent.
#[derive(Default)]
struct AgentUi {
    effort: Option<Effort>,
    busy: Option<Busy>,
    permission: Option<Permission>,
    person: Option<(u64, String)>,
    /// Messages typed while it worked, sent when it is free.
    queued: Vec<Queued>,
    last_task: String,
    /// The model's latest task list in the current run.
    tasks: Vec<(String, bool)>,
}

#[allow(clippy::struct_excessive_bools)]
pub struct App {
    agents: Agents,
    ui: HashMap<AgentId, AgentUi>,
    /// The main conversation.
    main: AgentId,
    /// The agent whose output is shown.
    view: AgentId,
    /// The selected tray row while the tray has the keys.
    tray_focus: Option<usize>,
    out: Stdout,
    live: Live,
    editor: Editor,
    mode: Mode,
    effort: Effort,
    reasoning: bool,
    help: bool,
    /// Selected completion, or `None` after Escape dismisses the popup.
    popup: Option<usize>,
    connection: Option<std::sync::mpsc::Receiver<Event>>,
    flash: Option<(String, Instant)>,
    exit_armed: Option<Instant>,
    tick: usize,
    quit: bool,
    /// When Esc was last pressed on an empty input: twice lists the turns to rewind to.
    last_esc: Option<Instant>,
    /// Ctrl+R: the text searched for in the history and the entry found last, while searching.
    search: Option<(String, Option<usize>)>,
    root: std::path::PathBuf,
    /// The project's files, read at the first `@`.
    files: Option<Vec<String>>,
    /// Custom commands from `.kleene/commands/` and the user's.
    custom: Vec<kleene_core::commands::CustomCommand>,
    /// Runs of the main conversation that went on in the background: what
    /// they end with is shown in the main conversation.
    backgrounded: std::collections::HashSet<AgentId>,
    /// Where the voice keeps what it needs, and the voice while it is on.
    voice_setup: Option<voice::Setup>,
    voice: Option<Voice>,
    /// The main conversation's run was dictated: how it ends is said aloud.
    voice_turn: bool,
    /// The conversation that run is in: it stays the voice's when it goes on in the background.
    voice_agent: Option<AgentId>,
    /// The model in use, as the session last said.
    model: String,
}

impl App {
    pub fn new(
        mut agents: Agents,
        live: Live,
        mode: Mode,
        effort: Effort,
        root: std::path::PathBuf,
        custom: Vec<kleene_core::commands::CustomCommand>,
    ) -> App {
        let main = agents.add(MAIN, None);
        App {
            agents,
            ui: HashMap::new(),
            main,
            view: main,
            tray_focus: None,
            out: io::stdout(),
            live,
            editor: Editor::default(),
            mode,
            effort,
            reasoning: false,
            help: false,
            popup: Some(0),
            connection: None,
            flash: None,
            exit_armed: None,
            tick: 0,
            quit: false,
            last_esc: None,
            search: None,
            root,
            files: None,
            custom,
            backgrounded: std::collections::HashSet::new(),
            voice_setup: None,
            voice: None,
            voice_turn: false,
            voice_agent: None,
            model: String::new(),
        }
    }

    pub fn set_voice(&mut self, setup: voice::Setup, model: &str) {
        self.voice_setup = Some(setup);
        self.model = model.to_string();
    }

    /// `/voice`: starts the voice, or ends it.
    pub fn toggle_voice(&mut self) -> Result<()> {
        if self.voice.take().is_some() {
            self.voice_turn = false;
            return self.say("Voice off.");
        }
        if let Some(setup) = self.voice_setup.clone() {
            self.voice = Some(Voice::start(setup));
            self.flash("Starting the voice…");
        }
        Ok(())
    }

    /// What the voice said since the last look; true when anything.
    fn on_voice(&mut self) -> Result<bool> {
        let heard = self.voice.as_ref().map(Voice::poll).unwrap_or_default();
        let any = !heard.is_empty();
        for message in heard {
            match message {
                Heard::Ready => {
                    self.say("Voice on: just say what to do. /voice turns it off.")?;
                }
                Heard::Log { kind, text } => match kind {
                    "heard" => self.print(&[Line::styled(format!("  🎙 {text}"), style::dim())])?,
                    "says" => self.print(&[Line::styled(format!("  🔊 {text}"), style::dim()), Line::default()])?,
                    "error" => self.say(&format!("Voice: {text}"))?,
                    "start" | "state" => self.flash(&format!("voice: {text}")),
                    _ => {}
                },
                Heard::Prompt { agent, text } => self.voice_prompt(agent, &text)?,
                Heard::Stop => self.agents.cancel(self.main),
                Heard::Fresh => self.agents.send(self.main, Command::Clear),
                Heard::Answer { id, allow } => {
                    let main = self.main;
                    let Some(ui) = self.ui.get_mut(&main) else { continue };
                    if ui.permission.as_ref().is_none_or(|p| p.id != id) {
                        continue;
                    }
                    ui.permission = None;
                    if let Some(b) = &mut ui.busy {
                        b.answered();
                    }
                    let answer = match allow {
                        Allow::Yes => Answer::Yes,
                        Allow::Always => Answer::Always,
                        Allow::No => Answer::No { say: None },
                    };
                    self.agents.send(main, Command::Answer { id, answer });
                }
                Heard::Gone(why) => {
                    self.voice = None;
                    self.voice_turn = false;
                    self.say(&format!("The voice stopped: {why}"))?;
                }
            }
        }
        Ok(any)
    }

    /// A dictated prompt: an answer to what the model asked, else a message
    /// for the main conversation, to the model whose name was said.
    fn voice_prompt(&mut self, agent: &str, text: &str) -> Result<()> {
        let main = self.main;
        if let Some((id, _)) = self.ui.entry(main).or_default().person.take() {
            self.voice_turn = true;
            self.voice_agent = Some(main);
            self.print(&render::user(text))?;
            if let Some(b) = &mut self.ui.entry(main).or_default().busy {
                b.answered();
            }
            self.agents.send(main, Command::Answer { id, answer: Answer::Text { text: text.to_string() } });
            return Ok(());
        }
        if let Some(model) = voice::model_for(agent, &self.model) {
            self.model.clone_from(&model);
            self.agents.send(main, Command::SetModel { model });
        }
        // (Asked how it goes while agents work in the background: kleene knows, the model does not.)
        let working = self
            .agents
            .list()
            .iter()
            .filter(|a| a.id != main && matches!(a.status, AgentStatus::Running | AgentStatus::Queued))
            .count();
        if working > 0 && voice::talk::asks_how(text) && self.ui.entry(main).or_default().busy.is_none() {
            self.print(&render::user(text))?;
            let answer = voice::talk::background(working);
            self.say(&answer)?;
            self.voice_turn = false;
            if let Some(voice) = &self.voice {
                voice.result("done", &answer);
            }
            return Ok(());
        }
        let task = format!("{text}\n\n[{}]", voice::talk::SPOKEN);
        if self.ui.entry(main).or_default().busy.is_some() {
            // (The run at work is not this request's: marked as the voice's now,
            // a typed run's result was said and the dictated one's, later, was not.)
            let waiting = Queued { text: task, display: text.to_string(), dictated: true };
            self.ui.entry(main).or_default().queued.push(waiting);
            return Ok(());
        }
        self.voice_turn = true;
        self.voice_agent = Some(main);
        if self.view != main {
            self.switch(main)?;
        }
        self.print(&render::user(text))?;
        let ui = self.ui.entry(main).or_default();
        ui.busy = Some(Busy::new());
        ui.last_task.clone_from(&task);
        self.agents.run(main, AUTO, &task);
        Ok(())
    }

    /// Tells the voice of the main conversation's events it speaks of.
    fn tell_voice(&mut self, e: &Event) {
        let Some(voice) = &self.voice else { return };
        match e {
            Event::ToolStarted { title } => voice.tool(title),
            Event::Answer { text } if self.voice_turn => voice.reply(text),
            Event::PermissionAsked { id, title, effect, .. } => {
                let effect = serde_json::to_value(effect).ok().and_then(|v| v.as_str().map(String::from));
                voice.ask(*id, title, effect.as_deref().unwrap_or_default());
            }
            Event::PersonAsked { question, .. } if self.voice_turn => voice.result("done", question),
            Event::RunFinished { result } if self.voice_turn => {
                self.voice_turn = false;
                if result.flow == "aside" {
                    return voice.aside();
                }
                let text = [&result.answer, &result.summary]
                    .into_iter()
                    .find(|t| !t.trim().is_empty())
                    .cloned()
                    .or_else(|| result.reason.clone())
                    .unwrap_or_default();
                voice.result(result.status.word(), &text);
            }
            _ => {}
        }
    }

    pub fn main_loop(&mut self) -> Result<()> {
        self.draw()?;
        while !self.quit {
            let mut changed = false;
            if let Some(event) = self.connection.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.connection = None;
                self.flash = None;
                self.print(&render::event(&event, self.options()))?;
                changed = true;
            }
            for (id, e) in self.agents.poll() {
                self.on_core(id, &e)?;
                changed = true;
            }
            changed |= self.on_voice()?;
            if event::poll(TICK)? {
                changed = true;
                match event::read()? {
                    TermEvent::Key(key) if key.kind != KeyEventKind::Release => self.on_key(key)?,
                    TermEvent::Paste(text) if self.here().permission.is_none() => {
                        self.popup = Some(0);
                        self.editor.paste(&text);
                    }
                    TermEvent::Resize(..) => self.live.resized(&mut self.out)?,
                    _ => {}
                }
            }
            self.tick += 1;
            if self.flash.as_ref().is_some_and(|(_, at)| at.elapsed() > FLASH_FOR) {
                self.flash = None;
                changed = true;
            }
            let moving = self.agents.list().iter().any(|a| a.status == AgentStatus::Running);
            if changed || moving {
                self.draw()?;
            }
        }
        for a in self.agents.list() {
            if a.status.is_active() {
                self.agents.cancel(a.id);
            }
        }
        self.live.clear(&mut self.out)?;
        self.out.flush()?;
        Ok(())
    }

    /// A command for the main conversation (resuming a kept one, say).
    pub fn send_main(&mut self, command: Command) {
        self.agents.send(self.main, command);
    }

    /// Check in the background so a missing tunnel never freezes the editor.
    pub fn check_connection(&mut self, endpoint: kleene_core::Endpoint) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.connection = Some(rx);
        self.flash("Checking model connection…");
        std::thread::spawn(move || {
            let event = match kleene_core::model::served(&endpoint.base_url, &endpoint.model) {
                Ok((place, models)) if models.contains(&endpoint.model) => {
                    Event::Note { tone: Tone::Info, text: format!("Connected to {place} · {}", endpoint.model) }
                }
                Ok((place, models)) => Event::Note {
                    tone: Tone::Warning,
                    text: format!(
                        "Connected to {place}, but model {} is not listed. Served: {}. Use /model <name> to switch.",
                        endpoint.model,
                        models.join(", ")
                    ),
                },
                Err(error) => {
                    let text = format!("{error}{}", agents_hint(&on_this_computer()).unwrap_or_default());
                    Event::Note { tone: Tone::Error, text }
                }
            };
            let _ = tx.send(event);
        });
    }

    fn here(&mut self) -> &mut AgentUi {
        self.ui.entry(self.view).or_default()
    }

    fn view(&self) -> frame::View<'_> {
        let (width, height) = terminal::size().unwrap_or((80, 24));
        let here = self.ui.get(&self.view);
        let infos = self.agents.list();
        let others = tray::listed(&infos, self.main).len().saturating_sub(1);
        let tray =
            tray::rows(&infos, self.main, self.view, self.tray_focus, self.tick, usize::from(width).saturating_sub(1));
        frame::View {
            width,
            height,
            tick: self.tick,
            editor: &self.editor,
            busy: here.and_then(|u| u.busy.as_ref()),
            permission: here.and_then(|u| u.permission.as_ref()),
            person: here.and_then(|u| u.person.as_ref()).map(|(_, q)| q.as_str()),
            mode: self.mode,
            effort: here.and_then(|u| u.effort).unwrap_or(self.effort),
            model: &self.model,
            help: self.help,
            popup: self.popup.unwrap_or_default(),
            flash: self.flash.as_ref().map(|(f, _)| f.as_str()),
            tray,
            agents: others,
            suggestions: self.suggestions(),
            tasks: here.filter(|u| u.busy.is_some()).map(|u| u.tasks.clone()).unwrap_or_default(),
            queued: here.map(|u| u.queued.iter().map(|q| q.display.clone()).collect()).unwrap_or_default(),
        }
    }

    fn draw(&mut self) -> Result<()> {
        let f = frame::frame(&self.view());
        self.live.draw(&mut self.out, &f)?;
        Ok(())
    }

    pub fn print(&mut self, lines: &[Line]) -> Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
        let lines = &render::wrap(lines, columns);
        let f = frame::frame(&self.view());
        self.live.print_above(&mut self.out, lines, &f)?;
        Ok(())
    }

    fn say(&mut self, text: &str) -> Result<()> {
        self.print(&[Line::styled(format!("  ⎿  {text}"), style::dim()), Line::default()])
    }

    fn flash(&mut self, text: &str) {
        self.flash = Some((text.to_string(), Instant::now()));
    }

    fn name(&self, id: AgentId) -> String {
        self.agents.info(id).map_or_else(|| format!("#{id}"), |a| a.name.clone())
    }

    fn options(&self) -> Options {
        Options { reasoning: self.reasoning, interactive: true }
    }

    fn on_core(&mut self, id: AgentId, e: &Event) -> Result<()> {
        track(self.ui.entry(id).or_default(), e);
        // (A dictated run that hands out agents goes on in the background: how it ends is still said.)
        if id == self.main || (self.voice_turn && self.voice_agent == Some(id)) {
            self.tell_voice(e);
        }
        // (The agents a dictated request was handed out to: how many are done is what the voice says of it.)
        if self.voice_turn
            && matches!(e, Event::RunFinished { .. } | Event::Delegated { .. })
            && let (Some(voice), Some(asked)) = (&self.voice, self.voice_agent)
        {
            let list = self.agents.list();
            let mine: Vec<_> = list.iter().filter(|a| a.parent == Some(asked)).collect();
            let at_work = mine
                .iter()
                .filter(|a| {
                    matches!(
                        a.status,
                        AgentStatus::Running
                            | AgentStatus::Queued
                            | AgentStatus::WaitingForYou
                            | AgentStatus::WaitingForLease
                    )
                })
                .count();
            let done = mine.len() - at_work;
            voice.progress((!mine.is_empty()).then(|| voice::talk::agents_progress(done, mine.len())));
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
        if id == self.view {
            let lines = render::event(e, self.options());
            self.print(&lines)?;
        } else {
            self.notify(id, e)?;
        }
        // A run of the main conversation that hands out agents goes on in
        // the background, so the conversation stays free while they work.
        if id == self.main && matches!(e, Event::Delegated { .. }) {
            self.background_main()?;
        }
        // (No server to work with, and an agent on this computer that can: said where the failure is.
        // A person typed `claude` as a request, twice, to a server that was not there.)
        if let Event::RunFinished { result } = e
            && id == self.main
            && result.reason.as_deref().is_some_and(|r| r.starts_with("Cannot reach model server"))
            && kleene_core::model::cli::parse(&self.model).is_none()
            && let Some(hint) = agents_hint(&on_this_computer())
        {
            self.print(&render::event(&Event::Note { tone: Tone::Info, text: hint.trim().into() }, self.options()))?;
        }
        if let Event::RunFinished { result } = e
            && self.backgrounded.remove(&id)
            && self.view == self.main
        {
            let name = self.name(id);
            let mut lines = vec![rule(&format!("background: {name}"))];
            if !result.answer.trim().is_empty() {
                lines.extend(render::event(&Event::Answer { text: result.answer.clone() }, self.options()));
            }
            lines.extend(render::event(e, self.options()));
            self.print(&lines)?;
        }
        let free = self.ui.get(&id).is_some_and(|u| u.busy.is_none());
        if free && let Some(next) = self.ui.get_mut(&id).filter(|u| !u.queued.is_empty()).map(|u| u.queued.remove(0)) {
            self.start_queued(id, &next)?;
        }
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
    fn notify(&mut self, id: AgentId, e: &Event) -> Result<()> {
        let name = self.name(id);
        match e {
            Event::PermissionAsked { .. } | Event::PersonAsked { .. } => {
                self.flash(&format!("agent {name} needs you — ↓ to answer"));
            }
            // Shown in full in the main conversation (see `on_core`).
            Event::RunFinished { .. } if self.backgrounded.contains(&id) && self.view == self.main => {}
            Event::RunFinished { result } => {
                // (One that is done leaves the tray: there is nothing below to open.)
                let hint = if result.status == kleene_core::Status::Done { "" } else { " — ↓ to inspect" };
                let text = format!(
                    "Agent \"{name}\" {} · {:.1}s{hint}",
                    result.status.word(),
                    result.stats.elapsed_ms as f64 / 1000.0
                );
                self.print(&render::event(
                    &Event::Note { tone: kleene_core::events::Tone::Info, text },
                    self.options(),
                ))?;
                self.flash(&format!("agent {name}: {} — ↓ to see it", result.status.word()));
            }
            _ => {}
        }
        Ok(())
    }

    fn on_key(&mut self, key: KeyEvent) -> Result<()> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('d') && self.editor.is_empty() {
            self.quit = true;
            return Ok(());
        }
        if ctrl && key.code == KeyCode::Char('c') && self.tray_focus.is_some() {
            self.tray_focus = None;
            self.on_ctrl_c();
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
        match key.code {
            KeyCode::Char('c') if ctrl => self.on_ctrl_c(),
            KeyCode::Char('d') if ctrl && self.editor.is_empty() => self.quit = true,
            KeyCode::Char('d') if ctrl => self.editor.delete(),
            KeyCode::Char('b') if ctrl => self.send_to_background()?,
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
            KeyCode::Char('z') if ctrl => self.suspend()?,
            KeyCode::Char('n') if ctrl => self.editor.down(),
            KeyCode::Char('b') if alt => self.editor.word_left(),
            KeyCode::Char('f') if alt => self.editor.word_right(),
            KeyCode::Char('d') if alt => self.editor.delete_word_forward(),
            KeyCode::Char('p') if alt => {
                self.editor.set("/model ");
                self.flash("Name a model, or ⏎ to list them");
            }
            KeyCode::Char('o') if ctrl => {
                self.reasoning = !self.reasoning;
                if self.reasoning {
                    let latest = self
                        .agents
                        .transcript(self.view)
                        .iter()
                        .rev()
                        .find(|e| matches!(e, Event::Thought { .. }))
                        .cloned();
                    if let Some(event) = latest {
                        self.print(&render::event(&event, self.options()))?;
                    }
                }
                let state = if self.reasoning { "in full" } else { "collapsed" };
                self.flash(&format!("Reasoning {state} from the next answer"));
            }
            KeyCode::Char('u') if ctrl => self.editor.delete_to_start(),
            // (A collapsed paste is opened first; with none, ↑ through the history, as in Claude Code.)
            KeyCode::Char('p') if ctrl && self.editor.has_pastes() => self.editor.expand_pastes(),
            KeyCode::Char('p') if ctrl => self.editor.up(),
            KeyCode::Char('w') if ctrl => self.editor.delete_word(),
            KeyCode::Char('a') if ctrl => self.editor.home(),
            KeyCode::Char('e') if ctrl => self.editor.end(),
            KeyCode::Char('j') if ctrl => self.editor.insert("\n"),
            KeyCode::Char('?') if self.editor.is_empty() => self.help = !self.help,
            KeyCode::Char(c)
                if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) =>
            {
                if c == '@' && self.files.is_none() {
                    self.files = Some(kleene_core::code_index::project_files(&self.root));
                }
                self.help = false;
                self.popup = Some(0);
                self.editor.insert(c.encode_utf8(&mut [0; 4]));
            }
            KeyCode::Enter if key.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) => {
                self.editor.insert("\n");
            }
            KeyCode::Enter => self.on_enter()?,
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
            KeyCode::Down if self.popup_open() => self.popup = Some(self.popup.unwrap_or_default() + 1),
            KeyCode::Down if self.editor.is_empty() && self.tray_len() > 0 => self.tray_focus = Some(0),
            // The last queued message comes back to the input while it waits.
            KeyCode::Up if self.editor.is_empty() && self.ui.get(&self.view).is_some_and(|u| !u.queued.is_empty()) => {
                if let Some(last) = self.here().queued.pop() {
                    self.editor.set(&last.text);
                }
            }
            KeyCode::Up => self.editor.up(),
            KeyCode::Down => self.editor.down(),
            _ => {}
        }
        Ok(())
    }

    fn cycle_mode(&mut self) {
        self.mode = self.mode.cycled();
        for a in self.agents.list() {
            self.agents.send(a.id, Command::SetMode { mode: self.mode });
        }
    }

    fn tray_len(&self) -> usize {
        tray::listed(&self.agents.list(), self.main).len()
    }

    fn tray_id(&self, index: usize) -> Option<AgentId> {
        tray::listed(&self.agents.list(), self.main).get(index).map(|a| a.id)
    }

    fn on_tray_key(&mut self, key: KeyEvent) -> Result<()> {
        let Some(focus) = self.tray_focus else { return Ok(()) };
        let len = self.tray_len();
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
                if let Some(id) = self.tray_id(focus) {
                    self.agents.cancel(id);
                    self.flash(&format!("cancelled agent {}", self.name(id)));
                }
            }
            KeyCode::Char(c @ '0'..='9') => {
                if let Some(id) = self.tray_id(c as usize - '0' as usize) {
                    self.switch(id)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Shows another agent: a rule, its transcript so far, then it live.
    fn switch(&mut self, id: AgentId) -> Result<()> {
        self.tray_focus = None;
        if id == self.view {
            return Ok(());
        }
        self.view = id;
        let title = if id == self.main { MAIN.to_string() } else { format!("agent: {}", self.name(id)) };
        let mut lines = vec![rule(&title)];
        for e in self.agents.transcript(id).to_vec() {
            lines.extend(render::event(&e, self.options()));
        }
        if id != self.main {
            lines.push(Line::styled("  esc or ↓ main to go back to the main conversation", style::dim()));
            lines.push(Line::default());
        }
        self.print(&lines)
    }

    /// Ctrl+B: the running turn goes on as a background agent, and a new
    /// main conversation takes its place.
    fn send_to_background(&mut self) -> Result<()> {
        if self.view != self.main || self.ui.get(&self.main).is_none_or(|u| u.busy.is_none()) {
            self.flash("nothing running to send to the background");
            return Ok(());
        }
        self.background_main()
    }

    /// The main conversation's run goes on as a background agent, and a new
    /// main agent continues the same conversation, starting what was queued.
    fn background_main(&mut self) -> Result<()> {
        let old = self.main;
        let task = self.ui.get(&old).map(|u| u.last_task.clone()).unwrap_or_default();
        self.agents.rename(old, &name_of(CHAT, &task));
        self.main = self.agents.add_continuing(MAIN, old);
        if self.view == old {
            self.view = self.main;
        }
        self.backgrounded.insert(old);
        let queued = self.ui.get_mut(&old).map(|u| std::mem::take(&mut u.queued)).unwrap_or_default();
        self.ui.entry(self.main).or_default().queued = queued;
        let name = self.name(old);
        self.print(&[rule(&format!("sent to the background: {name} — ↓ to manage")), Line::default()])?;
        let next = self.ui.get_mut(&self.main).filter(|u| !u.queued.is_empty()).map(|u| u.queued.remove(0));
        if let Some(next) = next {
            self.start_queued(self.main, &next)?;
        }
        Ok(())
    }

    /// What the input could be completed to: commands after `/`, paths after `@`.
    fn suggestions(&self) -> Vec<(String, String)> {
        if self.popup.is_none() || self.editor.has_pastes() {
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
            }
            return all;
        }
        match (mentions::typed(text), &self.files) {
            (Some((_, query)), Some(files)) => mentions::fuzzy(files, query, MOST_SUGGESTIONS)
                .into_iter()
                .map(|p| (format!("@{p}"), String::new()))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn popup_open(&self) -> bool {
        !self.suggestions().is_empty()
    }

    fn complete(&mut self) {
        let suggestions = self.suggestions();
        let Some((insert, _)) = suggestions.get(self.popup.unwrap_or_default() % suggestions.len().max(1)) else {
            return;
        };
        let text = self.editor.text().to_string();
        let start = mentions::typed(&text).map_or(0, |(start, _)| start);
        self.editor.set(&format!("{}{insert} ", &text[..start]));
        self.popup = Some(0);
    }

    fn on_ctrl_c(&mut self) {
        if !self.editor.is_empty() {
            self.editor.clear();
        } else if self.ui.get(&self.view).is_some_and(|u| u.busy.is_some()) {
            self.agents.cancel(self.view);
        } else if self.exit_armed.is_some_and(|at| at.elapsed() < FLASH_FOR) {
            self.quit = true;
        } else {
            self.exit_armed = Some(Instant::now());
            self.flash("Press Ctrl-C again to exit");
        }
    }

    fn on_esc(&mut self) -> Result<()> {
        if self.view != self.main {
            return self.switch(self.main);
        }
        if self.ui.get(&self.view).is_some_and(|u| u.busy.is_some()) {
            // Interrupted: what was queued goes right after, in order.
            self.agents.cancel(self.view);
        } else if self.help {
            self.help = false;
        } else if self.popup_open() {
            self.popup = None;
        } else if self.last_esc.is_some_and(|at| at.elapsed() < Duration::from_millis(800)) {
            self.last_esc = None;
            if self.editor.is_empty() {
                self.agents.send(self.view, Command::Rewind { turn: None, code: true, chat: true });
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

    /// Ctrl+R: the latest history entry holding the text typed; again, the one before it.
    fn search_history(&mut self) {
        let (query, before) = self.search.clone().unwrap_or_else(|| (self.editor.text().to_string(), None));
        if let Some((at, found)) = self.editor.search(&query, before) {
            self.editor.set(&found);
            self.search = Some((query.clone(), Some(at)));
            self.flash(&format!("history: \u{201c}{query}\u{201d} · ctrl+r for older · esc to cancel"));
        } else {
            self.search = Some((query.clone(), before));
            self.flash(&format!("no older entry holds \u{201c}{query}\u{201d}"));
        }
    }

    /// Ctrl+L: the screen drawn again, input and history kept.
    fn redraw(&mut self) -> Result<()> {
        self.live.clear(&mut self.out)?;
        self.out.flush()?;
        self.draw()
    }

    /// Ctrl+G: the prompt in `$VISUAL` or `$EDITOR` (else `vi`), pasted text in full; what is saved comes back.
    fn edit_outside(&mut self) -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kleene-prompt-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("prompt.md");
        std::fs::write(&file, self.editor.text())?;
        let editor = std::env::var("VISUAL")
            .or_else(|_| std::env::var("EDITOR"))
            .ok()
            .filter(|e| !e.trim().is_empty())
            .unwrap_or_else(|| "vi".into());
        self.live.clear(&mut self.out)?;
        self.out.flush()?;
        let ran = super::outside(|| {
            let mut words = editor.split_whitespace();
            let program = words.next().unwrap_or("vi");
            std::process::Command::new(program).args(words).arg(&file).status()
        });
        match ran {
            Ok(status) if status.success() => {
                let text = std::fs::read_to_string(&file).unwrap_or_default();
                self.editor.set(text.trim_end_matches('\n'));
            }
            Ok(status) => self.flash(&format!("{editor} ended with {status}: the prompt is as it was")),
            Err(e) => self.flash(&format!("{editor} did not start: {e}")),
        }
        let _ = std::fs::remove_dir_all(&dir);
        self.draw()
    }

    /// Ctrl+Z: kleene stops and the shell has the terminal; `fg` brings it back.
    fn suspend(&mut self) -> Result<()> {
        if cfg!(not(unix)) {
            self.flash("ctrl+z suspends on Unix only");
            return Ok(());
        }
        self.live.clear(&mut self.out)?;
        self.out.flush()?;
        super::outside(|| {
            let _ = std::process::Command::new("kill").arg("-TSTP").arg(std::process::id().to_string()).status();
        });
        self.redraw()
    }

    fn on_enter(&mut self) -> Result<()> {
        let typed = self.editor.text().trim().to_string();
        let exact = slash::COMMANDS.iter().any(|c| c.name == typed);
        if self.popup_open() && !exact {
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
        if let Some((id, _)) = self.here().person.take() {
            self.print(&render::user(&display))?;
            if let Some(b) = &mut self.here().busy {
                b.answered();
            }
            self.agents.send(self.view, Command::Answer { id, answer: Answer::Text { text } });
            return Ok(());
        }
        if let Some(command) = text.trim().strip_prefix('!') {
            self.print(&render::user(display.trim()))?;
            self.agents.send(self.view, Command::Shell { command: command.trim().to_string() });
            return Ok(());
        }
        let plain = self.custom_command(&text).is_none() && slash::parse(&text).is_none();
        if self.here().busy.is_some() && plain {
            // As in Claude Code: a message typed while it works goes to the run in progress, which reads it
            // at its next step (and asks it next if it ends first).
            self.print(&render::user(&display))?;
            self.agents.send(self.view, Command::Add { text: text.trim().to_string() });
            return Ok(());
        }
        let starts_a_run = self.custom_command(&text).is_some()
            || matches!(slash::parse(&text), None | Some(Parsed::Core(Command::Start { .. })));
        if self.here().busy.is_some() && starts_a_run {
            // Shown above the input as queued; ↑ takes the last one back.
            self.here().queued.push(Queued { text, display, dictated: false });
            return Ok(());
        }
        self.start_in(self.view, &text, &display)
    }

    /// Carries out a typed line for agent `id` (the one in view, or one whose queue it waited in).
    fn start_in(&mut self, id: AgentId, text: &str, display: &str) -> Result<()> {
        let parsed = match self.custom_command(text) {
            Some(start) => Some(Parsed::Core(start)),
            None => slash::parse(text),
        };
        let command = match parsed {
            None => Command::Start { flow: AUTO.into(), task: text.trim().to_string() },
            Some(Parsed::Core(c)) => c,
            Some(Parsed::Help) => return self.print(&super::help_lines()),
            Some(Parsed::Agents) => return self.print(&self.agent_list()),
            Some(Parsed::Voice) => return self.toggle_voice(),
            Some(Parsed::Exit) => {
                self.quit = true;
                return Ok(());
            }
            Some(Parsed::Usage(why)) => return self.say(&why),
            Some(Parsed::Background(Command::Start { flow, task })) => {
                let started = self.agents.start(&flow, &task, None);
                let name = self.name(started);
                return self.say(&format!("Started agent {name} in the background — ↓ to see it"));
            }
            Some(Parsed::Background(_)) => return Ok(()),
        };
        if id == self.view {
            self.print(&render::user(display.trim()))?;
        }
        if let Command::Start { flow, task } = command {
            let ui = self.ui.entry(id).or_default();
            ui.busy = Some(Busy::new());
            ui.last_task.clone_from(&task);
            self.agents.run(id, &flow, &task);
        } else {
            self.agents.send(id, command);
        }
        Ok(())
    }

    /// A typed `/name args` as the start of the custom command `name`.
    fn custom_command(&self, text: &str) -> Option<Command> {
        let rest = text.trim().strip_prefix('/')?;
        let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let c = self.custom.iter().find(|c| c.name == name)?;
        Some(Command::Start { flow: c.flow.clone(), task: c.task(args) })
    }

    fn agent_list(&self) -> Vec<Line> {
        let infos = self.agents.list();
        let listed = tray::listed(&infos, self.main);
        if listed.is_empty() {
            return vec![
                Line::styled("  No agents. Start one with /bg <task> or /review &.", style::dim()),
                Line::default(),
            ];
        }
        let mut lines = vec![Line::styled("Agents", style::bold())];
        let columns = terminal::size().map_or(80, |(w, _)| usize::from(w)).saturating_sub(3);
        lines.extend(tray::rows(&infos, self.main, self.view, None, self.tick, columns));
        lines.push(Line::default());
        lines
    }

    fn on_permission_key(&mut self, key: KeyEvent) {
        let view = self.view;
        let Some(p) = self.ui.get_mut(&view).and_then(|u| u.permission.as_mut()) else { return };
        let choice = match key.code {
            KeyCode::Up => {
                p.selected = p.selected.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                p.selected = (p.selected + 1).min(2);
                None
            }
            KeyCode::Char(c @ '1'..='3') => Some(c as usize - '1' as usize),
            KeyCode::Enter => Some(p.selected),
            KeyCode::Esc => Some(2),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.agents.cancel(view);
                Some(2)
            }
            _ => None,
        };
        let Some(choice) = choice else { return };
        let Some(ui) = self.ui.get_mut(&view) else { return };
        let Some(p) = ui.permission.take() else { return };
        if let Some(b) = &mut ui.busy {
            b.answered();
        }
        let answer = match choice {
            0 => Answer::Yes,
            1 => Answer::Always,
            _ => Answer::No { say: None },
        };
        if view == self.main
            && let Some(voice) = &self.voice
        {
            voice.asked(p.id);
        }
        self.agents.send(view, Command::Answer { id: p.id, answer });
    }
}

/// `── title ──────`
fn rule(title: &str) -> Line {
    let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
    let tail = columns.saturating_sub(crate::text::width(title) + 6).min(60);
    Line::styled(format!("── {title} {}", "─".repeat(tail)), style::fg(style::accent()))
}

/// Keeps an agent's live state in step with its events.
fn track(ui: &mut AgentUi, e: &Event) {
    match e {
        Event::RunStarted { .. } => {
            ui.tasks.clear();
            ui.busy.get_or_insert_with(Busy::new);
        }
        Event::ModelStarted { effort } => {
            ui.effort = Some(*effort);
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
        Event::ToolStarted { title } => {
            if let Some(b) = &mut ui.busy {
                b.tool = Some(title.clone());
            }
        }
        Event::UnitsWaiting { count } => {
            if let Some(b) = &mut ui.busy {
                b.tool = Some(format!("Waiting for {count} background agents"));
            }
        }
        Event::ToolFinished { view, .. } => {
            if let Some(b) = &mut ui.busy {
                b.tool = None;
            }
            if let kleene_core::tools::ToolView::Checklist(items)
            | kleene_core::tools::ToolView::Progress { items, .. } = view
            {
                ui.tasks.clone_from(items);
            }
        }
        Event::PermissionAsked { id, title, question, effect, preview, .. } => {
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
            });
        }
        Event::PersonAsked { id, question } => {
            if let Some(b) = &mut ui.busy {
                b.wait();
            }
            ui.person = Some((*id, question.clone()));
        }
        Event::RunFinished { .. } => {
            ui.effort = None;
            ui.busy = None;
            ui.permission = None;
            ui.person = None;
        }
        _ => {}
    }
}

/// The agents installed on this computer (`claude`, `codex`): the programs of those names on `PATH`.
fn on_this_computer() -> Vec<&'static str> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    ["claude", "codex"]
        .into_iter()
        .filter(|name| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
        .collect()
}

/// What to do when the model's server cannot be reached and an agent is installed: the command that
/// switches to it. Nothing when none is.
fn agents_hint(installed: &[&str]) -> Option<String> {
    let commands: Vec<String> = installed.iter().map(|name| format!("/model {name}")).collect();
    (!commands.is_empty())
        .then(|| format!(" Or work without a server, with an agent on this computer: {}.", commands.join(" or ")))
}

#[cfg(test)]
mod tests {
    #[test]
    fn with_no_server_the_agents_on_this_computer_are_offered_by_their_commands() {
        assert_eq!(
            super::agents_hint(&["claude", "codex"]).unwrap(),
            " Or work without a server, with an agent on this computer: /model claude or /model codex."
        );
        assert!(super::agents_hint(&["codex"]).unwrap().ends_with(": /model codex."));
        assert!(super::agents_hint(&[]).is_none());
    }

    use super::*;

    fn app(root: &std::path::Path) -> App {
        let config = kleene_core::Config {
            general_agent: true,
            choose_by_model: true,
            root: root.into(),
            languages: std::sync::Arc::new(kleene_core::languages::Registry::default()),
            endpoint: kleene_core::Endpoint { base_url: "http://127.0.0.1:9/v1".into(), model: "test".into() },
            effort: Effort::Medium,
            budget: kleene_core::budget::Budget::default(),
            limits: kleene_core::Limits::default(),
            memory: kleene_core::memory::MemoryDirs::for_project(&root.join("home"), root),
            flow_dirs: Vec::new(),
            runs_dir: None,
            sessions_dir: None,
            command_dirs: Vec::new(),
            settings_files: Vec::new(),
            check: None,
            protect: Vec::new(),
            mode: Mode::Ask,
            instructions: Vec::new(),
            sandbox: None,
            samples: None,
            scratch_dir: None,
            web: false,
            replay_reasoning: false,
            max_agents: 1,
            reviewer: None,
            split: kleene_core::config::SplitConfig::default(),
        };
        let shared = kleene_core::Shared::new(&config);
        App::new(Agents::new(config, shared), Live::inline(), Mode::Ask, Effort::Medium, root.into(), Vec::new())
    }

    fn typed(text: &str, display: &str) -> Queued {
        Queued { text: text.into(), display: display.into(), dictated: false }
    }

    fn result() -> kleene_core::RunResult {
        kleene_core::RunResult {
            stop: None,
            run: "test".into(),
            flow: "review".into(),
            status: kleene_core::Status::Done,
            reason: None,
            summary: String::new(),
            answer: String::new(),
            findings: None,
            checks: Vec::new(),
            patch: None,
            files_changed: Vec::new(),
            stats: kleene_core::events::Stats::default(),
            before: std::collections::BTreeMap::default(),
        }
    }

    #[test]
    fn a_main_run_that_hands_out_agents_goes_to_the_background_and_frees_the_conversation() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        let old = app.main;
        app.here().busy = Some(Busy::new());
        app.here().last_task = "how does export work".into();
        app.here().queued.push(typed("what are the agents doing?", "what are the agents doing?"));
        app.on_core(old, &Event::Delegated { id: 1, units: Vec::new() }).unwrap();
        assert_ne!(app.main, old, "a new main agent continues the conversation");
        assert_eq!(app.view, app.main);
        assert!(app.backgrounded.contains(&old));
        assert!(app.ui[&old].queued.is_empty(), "what was queued moved to the new main");
        assert!(app.ui[&app.main].busy.is_some(), "and started there at once");
        assert!(app.name(old).contains("how does export work"), "{}", app.name(old));
    }

    #[test]
    fn escape_dismisses_completion_without_erasing_the_draft() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.editor.insert("/he");
        assert!(app.popup_open());
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.editor.text(), "/he");
        assert!(!app.popup_open());
        app.on_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE)).unwrap();
        assert!(app.popup_open());
    }

    #[test]
    fn footer_follows_the_visible_agents_actual_effort_and_restores_the_default() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        let other = app.agents.add("other", None);
        track(app.ui.entry(app.main).or_default(), &Event::ModelStarted { effort: Effort::Max });
        track(app.ui.entry(other).or_default(), &Event::ModelStarted { effort: Effort::Low });
        assert_eq!(app.view().effort, Effort::Max);
        app.view = other;
        assert_eq!(app.view().effort, Effort::Low);
        app.view = app.main;
        track(app.here(), &Event::ModelStarted { effort: Effort::None });
        assert_eq!(app.view().effort, Effort::None);
        track(app.here(), &Event::RunFinished { result: result() });
        assert_eq!(app.view().effort, Effort::Medium);
        assert_eq!(app.ui[&other].effort, Some(Effort::Low));
    }

    #[test]
    fn control_keys_do_not_insert_letters_and_exit_works_from_the_tray() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL)).unwrap();
        assert!(app.editor.is_empty());
        app.tray_focus = Some(0);
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)).unwrap();
        assert!(app.tray_focus.is_none());
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)).unwrap();
        assert!(app.quit);
    }

    #[test]
    fn custom_commands_wait_for_the_current_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.custom.push(kleene_core::commands::CustomCommand {
            name: "inspect".into(),
            flow: "review".into(),
            description: "inspect".into(),
            template: "$ARGUMENTS".into(),
        });
        app.here().busy = Some(Busy::new());
        app.editor.insert("/inspect changes");
        app.on_enter().unwrap();
        assert_eq!(app.here().queued, [typed("/inspect changes", "/inspect changes")]);
    }

    #[test]
    fn pasted_text_is_queued_in_full_and_is_not_treated_as_completion() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.here().busy = Some(Busy::new());
        app.editor.insert("/review this: ");
        app.editor.paste("one\ntwo\nthree\nfour");
        app.on_enter().unwrap();
        let queued = &app.here().queued[0];
        assert_eq!(queued.text, "/review this: one\ntwo\nthree\nfour");
        assert_eq!(queued.display, "/review this: [Pasted text · 4 lines]");
        // A plain message is not queued: it goes to the run at work, as in Claude Code.
        app.editor.insert("and post a comment");
        app.on_enter().unwrap();
        assert_eq!(app.here().queued.len(), 1);
    }

    #[test]
    fn a_dictated_request_that_waits_makes_its_own_run_the_voice_s_not_the_one_at_work() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        let main = app.main;
        app.here().busy = Some(Busy::new());
        app.voice_prompt("", "what is left to do").unwrap();
        assert!(!app.voice_turn, "the run at work was typed: its result is not the voice's to say");
        assert!(app.here().queued[0].dictated);
        assert_eq!(app.here().queued[0].display, "what is left to do");
        app.on_core(main, &Event::RunFinished { result: result() }).unwrap();
        assert!(app.here().queued.is_empty() && app.here().busy.is_some(), "the dictated request started");
        assert!(app.voice_turn, "and how it ends is said");
        assert_eq!(app.voice_agent, Some(main));
    }

    #[test]
    fn a_dictated_request_with_nothing_at_work_is_the_voice_s_run_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.voice_prompt("", "what is left to do").unwrap();
        assert!(app.voice_turn && app.voice_agent == Some(app.main));
        assert!(app.here().busy.is_some() && app.here().queued.is_empty());
    }
}
