//! The interactive app: the input, the agent being viewed, the tray of
//! background agents, and what their events print.

use super::clipboard;
use super::core::{AgentId, AgentStatus, Agents, Command, MAIN_ID};
use super::frame::{self, Busy, Permission};
use super::input::Editor;
use super::live::Live;
use super::picker::{self, Ask, ModelPicker};
use super::plan::Plan;
use super::tray;
use crate::render::{self, Options};
use crate::text::{Line, style};
use crate::voice::{self, Voice};
use anyhow::Result;
use crossterm::event::{self, Event as TermEvent, KeyEventKind};
use crossterm::terminal;
use kleene_core::events::Mode;
use kleene_core::events::{Event, Tone};
use kleene_core::model::Effort;
use std::collections::HashMap;
use std::io::{self, Stdout, Write};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(40);
/// How long what is typed waits for the clipboard to answer.
const PASTE_WAIT: Duration = Duration::from_secs(5);
const FLASH_FOR: Duration = Duration::from_secs(3);
/// How soon a second press on the same cell is a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// How long the mouse stays the terminal's after the wheel or a press beside the input.
const MOUSE_LEFT_FOR: Duration = Duration::from_secs(5);
const MAIN: &str = "main";
const MOST_SUGGESTIONS: usize = 8;

/// A message that waits for its agent to be free.
#[derive(Debug, PartialEq, Eq)]
struct Queued {
    message: Option<u64>,
    text: String,
    /// As the input showed it (a paste collapsed).
    display: String,
    /// Said, not typed: how its run ends is said aloud, once it is that run's turn.
    dictated: bool,
}

impl Queued {
    /// Whether this is the message the core names: by its number, or by its text when it has none.
    fn matches(&self, message: Option<u64>, text: &str) -> bool {
        message.map_or_else(|| self.message.is_none() && self.text == text, |id| self.message == Some(id))
    }
    /// The text to give back to the input: a dictated one as it was shown.
    fn original(self) -> String {
        if self.dictated { self.display } else { self.text }
    }
}

/// What the UI keeps per agent.
#[derive(Default)]
struct AgentUi {
    draft: Editor,
    effort: Option<Effort>,
    /// The model chosen for the turn at work (`claude:auto`).
    model: Option<String>,
    busy: Option<Busy>,
    permission: Option<Permission>,
    person: Option<(u64, String)>,
    /// Messages typed while it worked, sent when it is free.
    queued: Vec<Queued>,
    /// Messages given to the run at work that its model has not read yet (see `Event::Heard`).
    unread: Vec<Queued>,
    last_task: String,
    failed: bool,
    /// The model's latest task list in the current run.
    tasks: Vec<(String, bool)>,
    /// How far the item at work is, in percent, as the model said with that list.
    progress: Option<u8>,
    /// The turn's first reasoning was shown: it says what the agent took on and will do, and is shown in full.
    thought_shown: bool,
}

struct WaitingFlow {
    run: String,
    revision: u64,
    input: String,
    flow: String,
    state: String,
    words: Vec<String>,
}

impl WaitingFlow {
    /// Whether the flow waits for any text, not for one of several words.
    fn free_text(&self) -> bool {
        self.words.len() == 1 && matches!(self.words[0].as_str(), "continue" | "reply" | "answer" | "next")
    }
    /// The `resume` command for the person's answer: none when it names no choice the flow offers.
    fn reply(&self, text: &str) -> Option<String> {
        if self.free_text() {
            return Some(format!("resume {}@{} {} {}", self.run, self.revision, self.words[0], text.trim()));
        }
        let (word, more) = text.trim().split_once(char::is_whitespace).unwrap_or((text.trim(), ""));
        let normalized = word.trim_end_matches([',', '.', '!']).to_lowercase();
        let choice = self
            .words
            .iter()
            .find(|w| w.to_lowercase() == normalized)
            .or_else(|| self.words.get(normalized.parse::<usize>().ok()?.checked_sub(1)?));
        let choice = choice?;
        Some(format!("resume {}@{} {choice} {}", self.run, self.revision, more.trim()))
    }
}

#[allow(clippy::struct_excessive_bools)]
pub struct App {
    waits: Vec<WaitingFlow>,
    flow_focus: Option<usize>,
    main_turns: Vec<Option<Busy>>,
    step: Option<String>,
    step_agents: Vec<u32>,
    receipt: u64,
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
    /// The task's draft while a separate editor holds the next attempt.
    retry_draft: Option<Editor>,
    mode: Mode,
    effort: Effort,
    reasoning: bool,
    help: bool,
    /// Selected completion, or `None` after Escape dismisses the popup.
    popup: Option<usize>,
    connection: Option<std::sync::mpsc::Receiver<Option<Event>>>,
    /// The latest release's version, on its way from the check at the start.
    update_check: Option<std::sync::mpsc::Receiver<Option<String>>>,
    /// A newer kleene that is out, once known.
    newer: Option<String>,
    flash: Option<(String, Instant)>,
    /// What the flash says went wrong, or needs the person.
    flash_warns: bool,
    /// The task list above the input shows every item, not how far it is alone.
    tasks_open: bool,
    exit_armed: Option<Instant>,
    /// ↑ asked for the message that waits to come back, and the answer has not come: nothing was stopped for it.
    asked_back: bool,
    /// Ctrl+X was the last key: the next one may end the chord.
    chord: bool,
    tick: usize,
    quit: bool,
    /// `/update` installed a newer kleene: it is started in this one's place on leaving.
    pub restart: bool,
    /// The id the conversation is kept under, said on leaving.
    pub kept: Option<String>,
    /// When Esc was last pressed on an empty input: twice lists the turns to rewind to.
    last_esc: Option<Instant>,
    /// Ctrl+R: the text searched for in the history and the entry found last, while searching.
    search: Option<(String, Option<usize>)>,
    root: std::path::PathBuf,
    /// The project's files, read at the first `@`.
    files: Option<Vec<String>>,
    /// Where the voice keeps what it needs, and the voice while it is on.
    voice_setup: Option<voice::Setup>,
    voice: Option<Voice>,
    /// The main conversation's run was dictated: how it ends is said aloud.
    voice_turn: bool,
    /// The language the voice that is on was started in (it changes only when the voice starts again).
    voice_running_language: &'static str,
    /// The conversation that run is in: it stays the voice's when it goes on in the background.
    voice_agent: Option<AgentId>,
    /// The model in use, as the session last said.
    model: String,
    /// What is left of the plan of Claude or Codex, while one of them is in use.
    plan: Plan,
    /// The endpoint a model of an API is asked at, and its key: what the model card offers first.
    base_url: String,
    api_key: Option<kleene_core::model::Key>,
    /// The card that chooses the model, while it is open.
    picker: Option<ModelPicker>,
    /// The card that asks to fetch the voice's models, while it is open.
    voice_ask: Option<picker::Download>,
    /// Whether a word typed in the wrong keyboard layout is turned as it is finished (`"layout_switch": true`).
    pub layout_switch: bool,
    /// How many characters were typed one after another just now (any other key or a paste starts it again).
    typed: usize,
    /// What the voice is doing while it starts (fetching its models, loading them): shown until it is ready or
    /// fails, not for `FLASH_FOR` only, since a model's next percent can be longer in coming than that.
    voice_status: Option<String>,
    /// The words the voice waits for, once it listens: the one that begins a request, and those that end one.
    voice_words: Option<(String, String)>,
    /// The microphone is on for a request: the input shows a red circle, and what is heard goes into it.
    listening: bool,
    /// The terminal tells of clicks now.
    clicks: bool,
    /// When the mouse was last used for something that is the terminal's own.
    mouse_left: Option<Instant>,
    /// What the clipboard has, on its way to the input, and since when.
    pasting: Option<(std::sync::mpsc::Receiver<Result<clipboard::Content, String>>, Instant)>,
    /// The left button was pressed on the input's text and is still down.
    dragging: bool,
    /// When and where it was last pressed there, for a double click.
    pressed: Option<(Instant, u16, u16)>,
    /// The header printed at the start: an agent's screen begins with it too.
    pub header: Vec<Line>,
    /// The person's own commands: markdown in `.kleene/commands` and their kleene folder's `commands`.
    custom: Vec<crate::commands::CustomCommand>,
    /// The person's flows, each with what it is for: `/<name>` runs one as `/flow <name>` does.
    flows: Vec<(String, String)>,
    /// The person's own agents, each with what it is for: `@<name>` in a message gives it to that agent.
    named_agents: Vec<(String, String)>,
}

impl App {
    /// The interface of one session: its agents started, the person's commands, flows and agents loaded.
    pub fn new(setup: kleene_core::chat::Setup, live: Live) -> App {
        let main = MAIN_ID;
        let (mode, effort, root) = (setup.mode, setup.effort, setup.root.clone());
        let named_agents =
            kleene_core::subagents::load(&setup.agent_dirs).into_iter().map(|a| (a.name, a.description)).collect();
        let flows = kleene_core::flows::load(&setup.flow_dirs).0;
        let flows = flows.into_iter().map(|f| (f.name, f.description)).collect();
        // (A skill the person may type is a command, and wins over a command of the same name, as in Claude Code.)
        let mut custom: Vec<crate::commands::CustomCommand> = kleene_core::skills::load(&setup.skill_dirs)
            .into_iter()
            .filter(|skill| skill.by_person)
            .map(|skill| crate::commands::CustomCommand {
                name: skill.name.clone(),
                description: skill.description.clone(),
                template: skill.body.clone(),
                skill: Some(skill),
            })
            .collect();
        for command in crate::commands::load(&crate::settings::command_dirs(&root)) {
            if !custom.iter().any(|c| c.name == command.name) {
                custom.push(command);
            }
        }
        App {
            waits: Vec::new(),
            flow_focus: None,
            main_turns: Vec::new(),
            step: None,
            step_agents: Vec::new(),
            receipt: 0,
            agents: Agents::new(setup),
            ui: HashMap::new(),
            main,
            view: main,
            tray_focus: None,
            out: io::stdout(),
            live,
            editor: Editor::default(),
            retry_draft: None,
            mode,
            effort,
            reasoning: true,
            help: false,
            popup: Some(0),
            connection: None,
            update_check: None,
            newer: None,
            flash: None,
            flash_warns: false,
            tasks_open: false,
            exit_armed: None,
            asked_back: false,
            chord: false,
            tick: 0,
            quit: false,
            kept: None,
            restart: false,
            last_esc: None,
            search: None,
            root,
            files: None,
            voice_setup: None,
            voice: None,
            voice_turn: false,
            voice_running_language: "en",
            voice_agent: None,
            model: String::new(),
            plan: Plan::default(),
            base_url: String::new(),
            api_key: None,
            picker: None,
            voice_ask: None,
            layout_switch: false,
            typed: 0,
            voice_status: None,
            voice_words: None,
            listening: false,
            clicks: false,
            mouse_left: None,
            pasting: None,
            dragging: false,
            pressed: None,
            custom,
            flows,
            named_agents,
            header: Vec::new(),
        }
    }

    /// What is set now, and what changes each: `/settings`.
    fn settings_now(&self) -> String {
        let on = |on: bool| if on { "on" } else { "off" };
        let voice = match (&self.voice, &self.voice_setup) {
            (Some(_), Some(setup)) => {
                let lang = self.voice_language();
                let word = setup.word().0;
                format!(
                    "{} · {lang} · \"{}\" begins, \"{}\" sends, \"{}\" clears",
                    "Parakeet + BlueTTS",
                    word.written(lang),
                    word.stop(lang),
                    word.cancel(lang)
                )
            }
            _ => "off".to_string(),
        };
        let search = match crate::settings::search() {
            Ok(Some(kleene_core::tools::web::Search::Chrome)) => "your Chrome".to_string(),
            Ok(Some(kleene_core::tools::web::Search::Model)) => match kleene_core::model::cli::parse(&self.model) {
                Some(_) => "the model's own program".to_string(),
                None => "off: this model has no program of its own".to_string(),
            },
            Ok(None) => "off".to_string(),
            Err(why) => why,
        };
        let rows = [
            ("model", self.model.clone(), "/model · alt+p"),
            ("effort", self.effort.as_str().to_string(), "/effort <level>"),
            ("mode", format!("{:?}", self.mode).to_lowercase(), "shift+tab · /plan"),
            ("voice", voice, "/voice · ctrl+f"),
            ("layout fix", on(self.layout_switch).to_string(), "/settings layout [on|off] · ctrl+t: one word"),
            ("web search", search, "\"search\" in settings.json"),
            ("rules", "allow and deny".to_string(), "/settings permissions"),
            ("memory", "what kleene keeps".to_string(), "/settings memory · /remember"),
        ];
        let mut text = String::from("Settings now");
        for (name, value, how) in rows {
            let _ = std::fmt::Write::write_fmt(&mut text, format_args!("\n{name:<11} {value:<44} {how}"));
        }
        let file = crate::settings::config_dir().join("settings.json");
        let _ = std::fmt::Write::write_fmt(&mut text, format_args!("\nThe file: {}", file.display()));
        text
    }

    /// Runs the interface until the person quits: the core's events, the voice and the terminal, a frame per change.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be read or drawn.
    pub fn main_loop(&mut self) -> Result<()> {
        self.draw()?;
        while !self.quit {
            let mut changed = false;
            if let Some(event) = self.connection.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.connection = None;
                if self.flash.as_ref().is_some_and(|(text, _)| text == "Checking model connection…") {
                    self.flash = None;
                }
                if let Some(event) = event {
                    self.print(&render::event(&event, self.options()))?;
                }
                changed = true;
            }
            if let Some(latest) = self.update_check.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.update_check = None;
                self.newer = latest.and_then(|l| crate::update::newer(&l, crate::update::current()));
                if let Some(version) = self.newer.clone() {
                    let text =
                        format!("kleene {version} is out (this is {}): /update installs it.", crate::update::current());
                    self.print(&render::event(&Event::Note { tone: Tone::Info, text }, self.options()))?;
                    changed = true;
                }
            }
            // Tray indices move when another agent completes. Keep the selection on the same task.
            let selected = self.tray_focus.and_then(|i| self.tray_id(i));
            let events = self.agents.poll();
            if let Some(agent) = selected {
                self.tray_focus = tray::choices(self.agents.list(), self.main).iter().position(|a| a.id == agent);
            }
            for (id, e) in events {
                self.on_core(id, &e)?;
                changed = true;
            }
            changed |= self.on_voice()?;
            let at_work = self.ui.get(&self.view).and_then(|u| u.model.as_ref()).unwrap_or(&self.model);
            changed |= self.plan.poll(at_work);
            changed |= self.picker.as_mut().is_some_and(Ask::poll);
            // (What is typed after a paste waits for it in the terminal: an Enter must not send the message without it.)
            if self.pasting.is_some() {
                changed |= self.on_clipboard(TICK);
            } else if event::poll(TICK)? {
                changed = true;
                match event::read()? {
                    TermEvent::Key(key) if key.kind != KeyEventKind::Release => self.on_key(key)?,
                    TermEvent::Paste(text) if self.picker.is_some() => {
                        if let Some(p) = &mut self.picker {
                            p.paste(&text);
                        }
                    }
                    TermEvent::Paste(text) if self.here().permission.is_none() => {
                        self.popup = Some(0);
                        self.typed = 0;
                        self.on_paste(&text);
                    }
                    TermEvent::Resize(..) => self.live.resized(),
                    TermEvent::Mouse(mouse) => self.on_mouse(mouse)?,
                    _ => {}
                }
            }
            self.ask_for_clicks()?;
            self.tick += 1;
            if self.flash.as_ref().is_some_and(|(_, at)| at.elapsed() > FLASH_FOR) {
                self.flash = None;
                changed = true;
            }
            let moving = self.agents.list().iter().any(|a| a.status == AgentStatus::Running);
            if changed || moving || self.listening {
                self.draw()?;
            }
        }
        self.agents.shutdown();
        self.live.clear(&mut self.out)?;
        self.out.flush()?;
        Ok(())
    }

    /// A command for the main conversation (resuming a kept one, say).
    pub fn send_main(&mut self, command: Command) {
        self.agents.send(command);
    }

    /// Check in the background so a missing tunnel never freezes the editor.
    pub fn check_connection(&mut self, model: String, base_url: String, key: Option<kleene_core::model::Key>) {
        (self.base_url, self.api_key) = (base_url.clone(), key.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        self.connection = Some(rx);
        self.flash("Checking model connection…");
        std::thread::spawn(move || {
            let event = match kleene_core::model::served(&base_url, key.as_ref(), &model) {
                Ok((_, models)) if models.contains(&model) => None,
                Ok((place, models)) => Some(Event::Note {
                    tone: Tone::Warning,
                    text: format!(
                        "Connected to {place}, but model {model} is not listed. Served: {}. /model chooses another.",
                        models.join(", ")
                    ),
                }),
                Err(error) => {
                    let text = format!("{error}{}", agents_hint(&on_this_computer()).unwrap_or_default());
                    Some(Event::Note { tone: Tone::Error, text })
                }
            };
            let _ = tx.send(event);
        });
    }

    /// What the UI keeps for the agent in view, made on first use.
    fn here(&mut self) -> &mut AgentUi {
        self.ui.entry(self.view).or_default()
    }

    /// The agent in view when the input cannot write to it: a command, or an agent that has ended.
    fn read_only_task(&self) -> Option<&super::core::AgentInfo> {
        self.agents.info(self.view).filter(|a| self.view != self.main && (a.command || !a.status.is_active()))
    }

    /// The lines above the input that say where the person is: a task's attempts, agents' questions, waiting flows.
    fn context(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.view != self.main {
            if self.retry_draft.is_some() {
                lines.push("Edit task · Enter retry · Esc cancel".into());
            } else if self.read_only_task().is_some() {
                if let Some(task) = self.read_only_task()
                    && (task.previous.is_some() || task.next.is_some())
                {
                    let back = if task.previous.is_some() { " · ← previous" } else { "" };
                    let forward = if task.next.is_some() { " · → next" } else { "" };
                    lines.push(format!("Attempt {}{back}{forward}", task.attempt));
                }
                if !self.editor.is_empty() {
                    lines.push("Unsent draft".into());
                }
            }
            return lines;
        }
        if let Some(step) = &self.step {
            match self.step_agents.as_slice() {
                [id] if self.ui.get(id).is_some_and(|ui| ui.person.is_some()) => {
                    lines.push(format!("{step} · Enter to answer agent {id}"));
                }
                [id] => lines.push(format!("{step} · Enter for chat · #{id} message")),
                [] => lines.push(step.clone()),
                ids => {
                    let names = ids.iter().take(4).map(|id| format!("#{id}")).collect::<Vec<_>>().join(" ");
                    lines.push(format!("{names} · Enter for chat · #id message · Alt+↓ select"));
                }
            }
        } else if self.editor.is_empty()
            && let Some(ui) = self.ui.get(&self.main).filter(|ui| ui.failed && !ui.last_task.is_empty())
        {
            let title = ui.last_task.split_whitespace().collect::<Vec<_>>().join(" ");
            lines.push(format!("/retry · edit main · {title}"));
        }
        let mut questions: Vec<_> = self
            .ui
            .iter()
            .filter(|(id, _)| **id != self.main)
            .filter_map(|(id, u)| u.person.as_ref().map(|(_, q)| (*id, q)))
            .collect();
        questions.sort_by_key(|(id, _)| *id);
        for (id, q) in questions.iter().take(2) {
            lines.push(format!("#{id} <answer> · {}", q.lines().next().unwrap_or_default()));
        }
        if let Some(i) = self.flow_focus
            && let Some(w) = self.waits.get(i)
        {
            let choices =
                w.words.iter().enumerate().map(|(j, name)| format!("{} {name}", j + 1)).collect::<Vec<_>>().join("   ");
            let count = if self.waits.len() > 1 {
                format!(" {}/{} · Tab switch", i + 1, self.waits.len())
            } else {
                String::new()
            };
            lines.push(format!("{} · {}{count} · Esc chat", w.flow, w.state));
            if self.waits.len() > 1 {
                lines.push(format!("{} · {}", w.input, w.run));
            }
            if w.free_text() {
                lines.push("↳ Type your answer · Enter to continue".into());
            } else {
                lines.push(format!("↳ {choices} · number or word + details"));
            }
        } else if !self.waits.is_empty() {
            lines.push(format!("{} paused · /flow to continue", self.waits.len()));
        }
        lines
    }

    /// All the frame is drawn from, as the state is now.
    fn view(&self) -> frame::View<'_> {
        let (width, height) = terminal::size().unwrap_or((80, 24));
        let here = self.ui.get(&self.view);
        let infos = self.agents.list();
        let tray = self.tray_focus.map_or_else(Vec::new, |_| {
            tray::rows(infos, self.main, self.view, self.tray_focus, self.tick, usize::from(width).saturating_sub(1))
        });
        frame::View {
            width,
            height,
            tick: self.tick,
            editor: &self.editor,
            read_only: self.read_only_task().filter(|_| self.retry_draft.is_none()).map(|a| {
                let state = match a.status {
                    AgentStatus::Done => "Finished",
                    AgentStatus::Failed => "Failed",
                    AgentStatus::Cancelled => "Cancelled",
                    AgentStatus::Stuck => "Stopped",
                    AgentStatus::Idle => "Starting",
                    _ => "Command",
                };
                let action = if a.can_retry() {
                    "R retry · E edit · "
                } else if self.at_work() {
                    "Ctrl+C stop · "
                } else {
                    ""
                };
                format!("{state} · {action}Esc back")
            }),
            welcome: self.view == self.main
                && infos.len() <= 1
                && here.is_none_or(|u| u.last_task.is_empty() && u.busy.is_none())
                && self.editor.is_empty(),
            listening: self.listening,
            voice: match (&self.voice, &self.voice_words) {
                (Some(_), Some((begins, ends))) => Some(if self.listening { ends } else { begins }),
                (Some(_), None) => Some("Voice on"),
                _ => None,
            },
            busy: here.and_then(|u| u.busy.as_ref()),
            permission: here.and_then(|u| u.permission.as_ref()),
            card: self.picker.as_ref().map(Ask::card).or_else(|| self.voice_ask.as_ref().map(Ask::card)),
            person: here.and_then(|u| u.person.as_ref()).map(|(_, q)| q.as_str()),
            mode: self.mode,
            effort: here.and_then(|u| u.effort).unwrap_or(self.effort),
            model: &self.model,
            chosen: here.and_then(|u| u.model.as_deref()),
            plan: &self.plan.text,
            help: self.help,
            popup: self.popup.unwrap_or_default(),
            flash: if let Some(index) = self.tray_focus {
                if self.tray_id(index).and_then(|id| self.agents.info(id)).is_some_and(|a| a.status.is_active()) {
                    Some("↑↓ move · Enter open · Esc close · x stop")
                } else {
                    Some("↑↓ move · Enter open · Esc close")
                }
            } else {
                self.flash.as_ref().map(|(f, _)| f.as_str()).or(self.voice_status.as_deref())
            },
            flash_warning: self.tray_focus.is_none() && self.flash.is_some() && self.flash_warns,
            tray,
            tray_first: tray::first(self.tray_focus),
            clickable: self.live.top().is_some(),
            agents: self.agent_summary(),
            aside: self.view != self.main,
            suggestions: self.suggestions(),
            // (While the turn works; and after it, for as long as something of it is left to do.)
            tasks: here
                .filter(|u| u.busy.is_some() || u.tasks.iter().any(|(_, done)| !done))
                .map(|u| u.tasks.clone())
                .unwrap_or_default(),
            progress: here.and_then(|u| u.progress),
            context: self.context(),
            unread: here.map(|u| u.unread.iter().map(|q| q.display.clone()).collect()).unwrap_or_default(),
            queued: here.map(|u| u.queued.iter().map(|q| q.display.clone()).collect()).unwrap_or_default(),
            tasks_open: self.tasks_open,
            update: self.newer.as_deref(),
        }
    }

    /// Draws the live region anew.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    fn draw(&mut self) -> Result<()> {
        let f = frame::frame(&self.view());
        self.live.draw(&mut self.out, &f)?;
        Ok(())
    }

    /// Prints lines into the history above the live region, wrapped to the width unless the screen is kleene's own.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    pub fn print(&mut self, lines: &[Line]) -> Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
        let wrapped;
        let lines = if self.live.is_screen() {
            lines
        } else {
            wrapped = render::wrap(lines, columns);
            &wrapped
        };
        let f = frame::frame(&self.view());
        self.live.print_above(&mut self.out, lines, &f)?;
        Ok(())
    }

    /// Prints kleene's own answer to a command, dim under a `⎿`.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    fn say(&mut self, text: &str) -> Result<()> {
        let mut lines: Vec<Line> = text
            .lines()
            .enumerate()
            .map(|(i, line)| Line::styled(format!("{}{line}", if i == 0 { "  ⎿  " } else { "     " }), style::dim()))
            .collect();
        lines.push(Line::default());
        self.print(&lines)
    }

    /// Shows a short notice in the footer, gone after a moment.
    fn flash(&mut self, text: &str) {
        self.flash = Some((text.to_string(), Instant::now()));
        self.flash_warns = false;
    }

    /// A flash of what went wrong or needs the person: in the colour of a warning.
    fn warn(&mut self, text: &str) {
        self.flash(text);
        self.flash_warns = true;
    }

    /// An agent's name on one line, cut to the terminal's width less `reserved` columns.
    fn task_title(&self, id: AgentId, reserved: usize) -> String {
        if id == self.main {
            return MAIN.to_string();
        }
        let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
        let name = self.name(id).split_whitespace().collect::<Vec<_>>().join(" ");
        Line::plain(name).truncated(columns.saturating_sub(reserved)).text()
    }

    /// An agent's name, or its number when it is not listed.
    fn name(&self, id: AgentId) -> String {
        self.agents.info(id).map_or_else(|| format!("#{id}"), |a| a.name.clone())
    }

    /// How events are rendered here: interactive, folding only on kleene's own screen.
    fn options(&self) -> Options {
        Options { reasoning: self.reasoning, interactive: true, folds: self.live.is_screen() }
    }

    /// The agents out of view that wait for the person: a permission or a question.
    fn waiting(&self) -> impl Iterator<Item = AgentId> + '_ {
        self.agents.list().iter().map(|a| a.id).filter(|id| {
            *id != self.view && self.ui.get(id).is_some_and(|u| u.permission.is_some() || u.person.is_some())
        })
    }

    /// Goes to the agent that waits for the person, else to the only one running, else opens the task list.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    fn manage_agents(&mut self) -> Result<()> {
        self.help = false;
        let waiting = self.waiting().next();
        match waiting.or_else(|| self.only_running()) {
            Some(id) => self.switch(id),
            None => self.open_tasks(),
        }
    }

    /// From main, the one background task when it still works: opened without the list.
    fn only_running(&self) -> Option<AgentId> {
        match tray::choices(self.agents.list(), self.main).as_slice() {
            [_, one] if self.view == self.main && (one.status == AgentStatus::Idle || one.status.is_active()) => {
                Some(one.id)
            }
            _ => None,
        }
    }

    /// The footer's word about the other agents: how many work or wait and the key that opens them.
    fn agent_summary(&self) -> String {
        if self.tray_focus.is_some() {
            return String::new();
        }
        // (Under the input, where main says `↓ open`: the way back is read where the way in was.)
        if self.view != self.main {
            if self.retry_draft.is_some() || self.read_only_task().is_some() {
                return String::new();
            }
            let stop = if self.at_work() { " · Ctrl+C stop" } else { "" };
            return format!("Agent {} · Esc back to main{stop}", self.view);
        }
        let key = if self.editor.is_empty() { "↓" } else { "Alt+↓" };
        let waiting = self.waiting().count();
        if waiting > 0 {
            let verb = if waiting == 1 { "needs" } else { "need" };
            return format!("{waiting} {verb} you · {key} answer");
        }
        let (mut running, mut failed, mut stopped) = (0, 0, 0);
        for a in tray::listed(self.agents.list(), self.main).into_iter().skip(1) {
            match a.status {
                AgentStatus::Failed => failed += 1,
                AgentStatus::Stuck => stopped += 1,
                AgentStatus::Done | AgentStatus::Cancelled => {}
                _ => running += 1,
            }
        }
        let mut states = Vec::new();
        for (count, label) in [(running, "running"), (failed, "failed"), (stopped, "stopped")] {
            if count > 0 {
                states.push(format!("{count} {label}"));
            }
        }
        let action = match states.len() {
            0 if self.help && self.tray_len() > 0 => return format!("{key} task history"),
            0 => return String::new(),
            1 if self.only_running().is_some() => " open",
            1 if running > 0 => " list",
            1 => " review",
            _ => "",
        };
        format!("{} · {key}{action}", states.join(" · "))
    }

    /// How many rows the task list has.
    fn tray_len(&self) -> usize {
        tray::choices(self.agents.list(), self.main).len()
    }

    /// The agent on a row of the task list.
    fn tray_id(&self, index: usize) -> Option<AgentId> {
        tray::choices(self.agents.list(), self.main).get(index).map(|a| a.id)
    }

    /// Shows another agent: a rule, its transcript so far, then it live.
    fn switch(&mut self, id: AgentId) -> Result<()> {
        self.tray_focus = None;
        if id == self.view {
            return Ok(());
        }
        self.flash = None;
        self.cancel_retry_edit();
        let from = std::mem::replace(&mut self.view, id);
        self.ui.entry(from).or_default().draft = std::mem::take(&mut self.editor);
        self.editor = std::mem::take(&mut self.ui.entry(id).or_default().draft);
        self.popup = None;
        self.search = None;
        self.typed = 0;
        // (On the screen each agent has a history of its own: the one shown is swapped, not added to.)
        if self.live.is_screen() && self.live.show(from, id) {
            return self.draw();
        }
        let mut lines = if self.live.is_screen() && id == self.main { self.header.clone() } else { Vec::new() };
        lines.push(if id == self.main {
            rule(MAIN)
        } else {
            Line::styled(format!("── {}", self.task_title(id, 5)), style::fg(style::accent()))
        });
        let main = id == self.main;
        let mut folds = Vec::new();
        let mut thought_shown = false;
        for e in self.agents.transcript(id) {
            // (The person's own messages are not in the main agent's transcript, but those that waited are.)
            if main && matches!(e, Event::Heard { .. }) {
                continue;
            }
            if matches!(e, Event::TurnStarted { .. }) {
                thought_shown = false;
            }
            let options = match e {
                Event::Thought { .. } if !std::mem::replace(&mut thought_shown, true) => {
                    Options { reasoning: true, ..self.options() }
                }
                _ => self.options(),
            };
            let shown = render::event(e, options);
            if let Some(full) = render::unfolded(e, options).filter(|_| !shown.is_empty()) {
                folds.push((lines.len(), shown.len(), full));
            }
            lines.extend(shown);
        }

        self.print(&lines)?;
        for (at, len, full) in folds {
            self.live.fold(None, lines.len() - at, len, full);
        }
        Ok(())
    }

    /// Whether the agent in view works, or a `!` command runs: what Esc and Ctrl+C stop.
    fn at_work(&self) -> bool {
        self.ui.get(&self.view).is_some_and(|u| u.busy.is_some())
            || (self.view == self.main && self.agents.runs_shell())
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
        // (A folder for this editing alone, made now, under a name nobody could have guessed and open to nobody
        // else: a command of the model's cannot have put a link there for the prompt to be written through. What an
        // earlier editing left, saved as what could not be read, stays.)
        let dir = tempfile::Builder::new().prefix("kleene-prompt-").tempdir()?.keep();
        let file = dir.join("prompt.md");
        std::fs::write(&file, self.editor.text())?;
        let editor = std::env::var("VISUAL")
            .or_else(|_| std::env::var("EDITOR"))
            .ok()
            .filter(|e| !e.trim().is_empty())
            .unwrap_or_else(|| "vi".into());
        self.live.clear(&mut self.out)?;
        self.out.flush()?;
        self.clicks = false;
        let ran = super::outside(self.live.is_screen(), || {
            let words = command_words(&editor);
            let program = words.first().map_or("vi", String::as_str);
            std::process::Command::new(program).args(words.iter().skip(1)).arg(&file).status()
        });
        let mut kept = false;
        match ran {
            Ok(status) if status.success() => match std::fs::read_to_string(&file) {
                Ok(text) => self.editor.set(text.trim_end_matches('\n')),
                // (Saved as what is no UTF-8: what was written is not thrown away with the prompt.)
                Err(e) => {
                    kept = true;
                    self.warn(&format!(
                        "{} could not be read ({e}): the prompt is as it was, and what was saved is still there",
                        file.display()
                    ));
                }
            },
            Ok(status) => self.flash(&format!("{editor} ended with {status}: the prompt is as it was")),
            Err(e) => self.warn(&format!("{editor} did not start: {e}")),
        }
        if !kept {
            let _ = std::fs::remove_dir_all(&dir);
        }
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
        self.clicks = false;
        super::outside(self.live.is_screen(), || {
            let _ = std::process::Command::new("kill").arg("-TSTP").arg(std::process::id().to_string()).status();
        });
        self.redraw()
    }

    /// Opens the task list, on the first task when main is in view; says so when there is none.
    ///
    /// # Errors
    ///
    /// Fails when the terminal cannot be written.
    fn open_tasks(&mut self) -> Result<()> {
        let tasks = tray::choices(self.agents.list(), self.main);
        if tasks.is_empty() {
            return self
                .print(&[Line::styled("  No agents. Start one with /bg <task>.", style::dim()), Line::default()]);
        }
        self.help = false;
        self.tray_focus = Some(usize::from(self.view == self.main && tasks.len() > 1));
        Ok(())
    }

    /// Asks, on a thread of its own, whether a newer kleene is out: said when it is.
    pub fn check_update(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_check = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(crate::update::latest(&crate::settings::config_dir(), false));
        });
    }

    /// `/update`: kleene updated the way it was installed, the command run here at the terminal (where `sudo` can
    /// ask for the password); where that cannot be, what to do.
    fn update(&mut self) -> Result<()> {
        use crate::update::Outcome;
        let current = crate::update::current();
        let newer = if let Some(version) = self.newer.clone() {
            Some(version)
        } else {
            self.flash("Asking GitHub for the latest kleene…");
            self.draw()?;
            // (Asked of GitHub now: what was kept may be from before the release.)
            let latest = crate::update::latest(&crate::settings::config_dir(), true);
            if latest.is_none() {
                return self.say("The latest kleene could not be asked for now: is the network there?");
            }
            latest.and_then(|l| crate::update::newer(&l, current))
        };
        let Some(version) = newer else {
            return self.say(&format!("kleene {current} is the latest."));
        };
        let installed = crate::update::Installed::here();
        let Some(command) = installed.command() else {
            return self.say(&format!(
                "kleene {version} is out (this is {current}). Download it: {}",
                crate::update::RELEASES
            ));
        };
        if !installed.runs_here() {
            return self.say(&format!("kleene {version} is out (this is {current}). Quit kleene, then run: {command}"));
        }
        self.print(&[Line::styled(format!("  Updating kleene to {version}: {command}"), style::dim())])?;
        self.live.clear(&mut self.out)?;
        self.out.flush()?;
        self.clicks = false;
        let (tone, text) = match super::outside(self.live.is_screen(), || crate::update::apply(command, &version)) {
            Outcome::Installed => {
                self.newer = None;
                // (What still works is not cut off: then the person starts it when they are ready.)
                if self.agents.list().iter().any(|a| a.status.is_active()) {
                    let text = format!("kleene {version} is installed: quit (/exit) and start kleene again to use it.");
                    (Tone::Info, text)
                } else {
                    (self.restart, self.quit) = (true, true);
                    (Tone::Info, format!("kleene {version} is installed: starting it in this chat…"))
                }
            }
            Outcome::NotYet(says) => (
                Tone::Warning,
                format!(
                    "The update ran, but `kleene --version` says {says}: its repository may not have {version} yet; \
                     try /update again later."
                ),
            ),
            Outcome::Ended(status) => {
                (Tone::Warning, format!("The update ended with {status}: kleene is {current} still."))
            }
            Outcome::NotStarted(why) => (Tone::Warning, format!("The update did not start: {why}")),
        };
        self.print(&render::event(&Event::Note { tone, text }, self.options()))?;
        self.redraw()
    }

    /// Opens the card that chooses the model.
    fn open_picker(&mut self) {
        self.picker = Some(ModelPicker::new(self.known(), false));
    }

    /// What the model card knows: the model in use, the endpoint to offer, the agents on this computer.
    fn known(&self) -> picker::Known {
        known(&self.model, &self.base_url)
    }

    /// Works with the model chosen from now on, and from the next start: it is kept in the person's settings.
    fn use_model(&mut self, chosen: picker::Picked) -> Result<()> {
        let picker::Picked { model, endpoint } = chosen;
        let kept =
            crate::settings::keep_model(&model, endpoint.as_ref().map(|(url, key)| (url.as_str(), key.as_ref())));
        let (base_url, key) = match &endpoint {
            Some((url, key)) => (url.trim_end_matches('/').to_string(), key.clone()),
            None => (self.base_url.clone(), self.api_key.clone()),
        };
        self.model.clone_from(&model);
        self.agents.send(Command::SetModel {
            model: model.clone(),
            endpoint: endpoint.map(|(_, key)| (base_url.clone(), key)),
        });
        if let Err(why) = kept {
            self.print(&render::event(
                &Event::Note { tone: Tone::Warning, text: format!("Not kept for the next start: {why}") },
                self.options(),
            ))?;
        }
        self.check_connection(model, base_url, key);
        Ok(())
    }
}

/// `── title ──────`
fn rule(title: &str) -> Line {
    let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
    let tail = columns.saturating_sub(crate::text::width(title) + 6).min(60);
    Line::styled(format!("── {title} {}", "─".repeat(tail)), style::fg(style::accent()))
}

/// The agents installed on this computer (`claude`, `codex`, `cursor-agent`): the programs of those names on `PATH`
/// (on Windows, as `.exe` or the `.cmd` npm installs).
pub(super) fn on_this_computer() -> Vec<&'static str> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let names = |name: &str| [name.to_string(), format!("{name}.exe"), format!("{name}.cmd")];
    ["claude", "codex", "cursor-agent"]
        .into_iter()
        .filter(|name| std::env::split_paths(&path).any(|dir| names(name).iter().any(|n| dir.join(n).is_file())))
        .collect()
}

/// What the model card knows: the model in use (empty when none was chosen), the endpoint of an API to offer
/// first (the one in use for a model of an API, else `OpenAI`'s), and the agents on this computer.
pub(super) fn known(model: &str, base_url: &str) -> picker::Known {
    let is_api = !model.is_empty() && kleene_core::model::cli::parse(model).is_none();
    picker::Known {
        model: model.to_string(),
        base_url: if is_api { base_url.to_string() } else { crate::settings::OPENAI_URL.to_string() },
        key_of: Box::new(crate::settings::api_key),
        installed: on_this_computer(),
    }
}

/// The words of `$EDITOR`: a program and its arguments, between spaces; what is in quotes is one word, as a path
/// with spaces in it (`"C:\\Program Files\\…\\editor.exe" -w`).
fn command_words(command: &str) -> Vec<String> {
    let (mut words, mut word, mut quote, mut begun) = (Vec::new(), String::new(), None, false);
    for c in command.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.push(c),
            None if c == '"' || c == '\'' => (quote, begun) = (Some(c), true),
            None if c.is_whitespace() => {
                if begun {
                    words.push(std::mem::take(&mut word));
                }
                begun = false;
            }
            None => {
                word.push(c);
                begun = true;
            }
        }
    }
    if begun {
        words.push(word);
    }
    words
}

/// What to do when the model's server cannot be reached and an agent is installed: the command that
/// switches to it. Nothing when none is.
fn agents_hint(installed: &[&str]) -> Option<String> {
    // (Cursor's program is `cursor-agent`, its models `cursor`.)
    let commands: Vec<String> =
        installed.iter().map(|name| format!("/model {}", name.trim_end_matches("-agent"))).collect();
    (!commands.is_empty())
        .then(|| format!(" Or work without a server, with an agent on this computer: {}.", commands.join(" or ")))
}

mod events;
mod keys;
mod mouse;
mod send;
mod speech;
#[cfg(test)]
mod tests;
