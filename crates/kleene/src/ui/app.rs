//! The interactive app: the input, the agent being viewed, the tray of
//! background agents, and what their events print.

use super::clipboard;
use super::core::{AgentId, AgentStatus, Agents, Answer, Command, MAIN_ID};
use super::frame::{self, Busy, Permission};
use super::input::Editor;
use super::live::{Live, Target};
use super::mentions;
use super::picker::{self, Ask, ModelPicker, Outcome};
use super::plan::Plan;
use super::slash::{self, Parsed};
use super::tray;
use crate::render::{self, Options};
use crate::text::{Line, style};
use crate::voice::{self, Allow, Heard, Voice};
use anyhow::Result;
use crossterm::event::{
    self, Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::terminal;
use kleene_core::events::Mode;
use kleene_core::events::{Event, Phase, Tone};
use kleene_core::model::{Effort, images};
use std::collections::HashMap;
use std::io::{self, Stdout, Write};
use std::sync::mpsc::RecvTimeoutError;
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
    fn matches(&self, message: Option<u64>, text: &str) -> bool {
        message.map_or_else(|| self.message.is_none() && self.text == text, |id| self.message == Some(id))
    }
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
    fn free_text(&self) -> bool {
        self.words.len() == 1 && matches!(self.words[0].as_str(), "continue" | "reply" | "answer" | "next")
    }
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
    sessions_dir: Option<std::path::PathBuf>,
    flow_dirs: Vec<std::path::PathBuf>,
    waits: Vec<WaitingFlow>,
    flow_focus: Option<usize>,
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
    pub fn new(setup: kleene_core::chat::Setup, live: Live) -> App {
        let main = MAIN_ID;
        let (mode, effort, root) = (setup.mode, setup.effort, setup.root.clone());
        let named_agents = kleene_core::subagents::load(&crate::settings::agent_dirs(&root))
            .into_iter()
            .map(|a| (a.name, a.description))
            .collect();
        let flows = kleene_core::flows::load(&setup.flow_dirs).0;
        let flow_dirs = setup.flow_dirs.clone();
        let flows = flows.into_iter().map(|f| (f.name, f.description)).collect();
        // (A skill the person may type is a command, and wins over a command of the same name, as in Claude Code.)
        let mut custom: Vec<crate::commands::CustomCommand> =
            kleene_core::skills::load(&crate::settings::skill_dirs(&root))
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
            sessions_dir: setup.sessions_dir.clone(),
            flow_dirs,
            waits: Vec::new(),
            flow_focus: None,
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

    pub fn set_voice(&mut self, setup: voice::Setup, model: &str) {
        self.voice_setup = Some(setup);
        self.model = model.to_string();
    }

    /// Toggle voice immediately unless the models need downloading.
    pub fn set_voice_on(&mut self, on: bool) -> Result<()> {
        if !on {
            self.voice_ask = None;
            let was_on = self.voice.take().is_some();
            self.voice_words = None;
            self.voice_turn = false;
            self.voice_status = None;
            self.listening = false;
            self.editor.forget_heard();
            return self.say(if was_on { "Voice off." } else { "The voice is off." });
        }
        let Some(setup) = &self.voice_setup else { return Ok(()) };
        if self.voice.is_some() {
            return self.say("Voice is already on.");
        }
        let what = voice::to_fetch(setup);
        if what.is_empty() {
            self.start_voice();
        } else {
            self.voice_ask = Some(picker::Download::new(what, setup.dir.display().to_string()));
        }
        Ok(())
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

    /// The voice's language (`en`, `ru`): what it hears and says. The one it was started in while it is on (a new
    /// choice waits for its next start), else the one chosen.
    fn voice_language(&self) -> &'static str {
        if self.voice.is_some() {
            return self.voice_running_language;
        }
        self.voice_setup.as_ref().map_or("en", |setup| setup.language)
    }

    fn start_voice(&mut self) {
        if let Some(setup) = self.voice_setup.clone() {
            self.voice_running_language = setup.language;
            self.voice = Some(Voice::start(setup));
            self.voice_status = Some("Starting the voice…".into());
        }
    }

    /// What the voice said since the last look; true when anything.
    fn on_voice(&mut self) -> Result<bool> {
        let heard = self.voice.as_ref().map(Voice::poll).unwrap_or_default();
        let any = !heard.is_empty();
        for message in heard {
            match message {
                Heard::Ready => {
                    self.voice_status = None;
                    let lang = self.voice_language();
                    self.voice_words = self.voice_setup.as_ref().map(|setup| {
                        let word = setup.word().0;
                        (
                            format!("«{}»", word.written(lang)),
                            format!("«{}» · «{}»", word.stop(lang), word.cancel(lang)),
                        )
                    });
                    let word = self.voice_setup.as_ref().map(|setup| setup.word().0);
                    let on = word.map_or_else(String::new, |word| {
                        let (start, stop, cancel) = (word.written(lang), word.stop(lang), word.cancel(lang));
                        if lang == "ru" {
                            format!(
                                "Голос включён. «{start}» начинает запрос, «{stop}» отправляет его, «{cancel}» \
                                 сбрасывает. /voice off выключает голос."
                            )
                        } else {
                            format!(
                                "Voice on. \"{start}\" begins a request, \"{stop}\" sends it, \"{cancel}\" drops \
                                 it. /voice off turns it off."
                            )
                        }
                    });
                    self.say(&on)?;
                }
                Heard::Log { kind, text } => match kind {
                    "heard" => self.print(&[Line::styled(format!("  🎙 {text}"), style::dim())])?,
                    "says" => self.print(&[Line::styled(format!("  🔊 {text}"), style::dim()), Line::default()])?,
                    "error" => {
                        self.voice_status = None;
                        self.say(&format!("Voice: {text}"))?;
                    }
                    "start" if self.voice_status.is_some() => self.voice_status = Some(format!("voice: {text}")),
                    // (Shown for as long as it listens.)
                    "recording" => {
                        self.flash = None;
                        self.listening = true;
                        self.voice_status = Some(text);
                    }
                    "typing" if self.listening && self.read_only_task().is_none() => self.editor.hear(&text),
                    "rest" => {
                        self.voice_status = None;
                        // (A request dropped takes its words from the input; one sent keeps them for `Prompt`.)
                        if std::mem::take(&mut self.listening) && text != "sent" {
                            self.editor.cancel_dictation();
                        }
                        self.flash(&format!("voice: {text}"));
                    }
                    "start" | "state" => self.flash(&format!("voice: {text}")),
                    _ => {}
                },
                Heard::Prompt { agent, text } => match self.words_in_input(agent, text) {
                    Some(text) => self.voice_prompt(agent, &text)?,
                    // (The person erased it by hand: nothing is sent, and the voice is told it was no request.)
                    None => {
                        if let Some(voice) = &self.voice {
                            voice.aside();
                        }
                    }
                },
                Heard::Stop => self.agents.cancel(MAIN_ID),
                Heard::Fresh => self.agents.send(Command::Clear),
                Heard::Answer { id, allow } => {
                    let main = self.main;
                    let Some(ui) = self.ui.get_mut(&main) else { continue };
                    let Some(asked) = ui.permission.take_if(|p| p.id == id) else { continue };
                    if let Some(b) = &mut ui.busy {
                        b.answered();
                    }
                    let choice = match (allow, asked.plan) {
                        // (A plain yes to a plan approves the plan, not every change of it unseen.)
                        (Allow::Yes, true) | (Allow::Always, false) => 1,
                        (Allow::Yes, false) | (Allow::Always, true) => 0,
                        (Allow::No, _) => asked.choices().len() - 1,
                    };
                    self.answer(&asked, choice);
                }
                Heard::Gone(why) => {
                    self.voice = None;
                    self.listening = false;
                    self.editor.forget_heard();
                    self.voice_words = None;
                    self.voice_status = None;
                    self.voice_turn = false;
                    self.say(&format!("The voice stopped: {why}"))?;
                }
            }
        }
        Ok(any)
    }

    /// What a request sent by voice says, as the input has it now: the person may have edited or added to the words
    /// heard. `said` is what the voice itself made of them, kept where the input is just those words; none when the
    /// input was emptied.
    fn words_in_input(&mut self, agent: &str, said: String) -> Option<String> {
        if self.read_only_task().is_some() {
            self.flash("Read only · Esc back to chat");
            return None;
        }
        let heard = self.editor.forget_heard();
        if heard.is_empty() {
            return Some(said);
        }
        let typed = self.editor.take();
        let typed = typed.trim();
        if typed.is_empty() {
            return None;
        }
        if typed == heard.trim() {
            return Some(said);
        }
        // (The model's name that began the request is the voice's to take off, not the model's to read.)
        let from = if agent.is_empty() { 0 } else { voice::talk::name(typed).map_or(0, |(_, rest)| rest) };
        Some(typed[from..].to_string())
    }

    /// Spoken and typed replies use the same focused flow and its current step.
    fn route_flow_reply(&mut self, text: &str, display: &str, dictated: bool) -> Result<bool> {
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
        if self.step.is_some() {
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

    fn keep_flow_draft(&mut self, text: &str, dictated: bool) {
        self.editor.set(text);
        if dictated && let Some(voice) = &self.voice {
            voice.aside();
        }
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
            self.agents.send(Command::Answer { id, answer: Answer::Text { text: text.to_string() } });
            return Ok(());
        }
        if self.view == main && self.route_flow_reply(text, text, true)? {
            return Ok(());
        }
        if let Some(model) = voice::model_for(agent, &self.model) {
            self.model.clone_from(&model);
            self.agents.send(Command::SetModel { model, endpoint: None });
        }
        // (Asked how it goes while agents work in the background: kleene knows, the model does not.)
        let working = self.agents.list().iter().filter(|a| a.id != main && a.status.is_active()).count();
        if working > 0 && voice::talk::asks_how(text) && self.ui.entry(main).or_default().busy.is_none() {
            self.print(&render::user(text))?;
            let answer = voice::talk::background(working, self.voice_language());
            self.say(&answer)?;
            self.voice_turn = false;
            if let Some(voice) = &self.voice {
                voice.result("done", &answer);
            }
            return Ok(());
        }
        let task = format!("{text}\n\n[{}]", voice::talk::spoken(self.voice_language()));
        if self.ui.entry(main).or_default().busy.is_some() {
            // As a typed message: what is said while it works goes to the run in progress, which reads it at its
            // next step. The person speaks to that run now, so how it ends is said.
            self.voice_turn = true;
            self.voice_agent = Some(main);
            self.receipt += 1;
            self.ui.entry(main).or_default().unread.push(Queued {
                message: Some(self.receipt),
                text: task.clone(),
                display: text.to_string(),
                dictated: true,
            });
            self.agents.send(Command::Submit { agent: main, message: self.receipt, text: task });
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
        ui.last_task = text.into();
        self.agents.run(&task);
        Ok(())
    }

    /// Tells the voice of the main conversation's events it speaks of.
    fn tell_voice(&mut self, e: &Event) {
        let Some(voice) = &self.voice else { return };
        match e {
            Event::ToolStarted { title, .. } => voice.tool(title),
            Event::Answer { text } if self.voice_turn => voice.reply(text),
            Event::PermissionAsked { id, title, effect, .. } => {
                let effect = serde_json::to_value(effect).ok().and_then(|v| v.as_str().map(String::from));
                voice.ask(*id, title, effect.as_deref().unwrap_or_default());
            }
            Event::PlanAsked { id, .. } => voice.ask(*id, "Plan", "plan"),
            Event::QuestionAsked { question, .. } if self.voice_turn => voice.result("done", question),
            Event::TurnFinished { result } if self.voice_turn => {
                self.voice_turn = false;
                if voice::talk::is_aside(&result.answer) {
                    return voice.aside();
                }
                let text = Some(result.answer.clone())
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| result.reason.clone())
                    .unwrap_or_default();
                voice.result(status_word(result), &text);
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

    /// Whether the command running in the view has printed anything to open.
    fn has_log(&self) -> bool {
        self.ui.get(&self.view).and_then(|u| u.busy.as_ref()).is_some_and(|b| !b.log.is_empty())
    }

    fn toggle_log(&mut self) {
        if let Some(b) = &mut self.here().busy {
            b.log_open = !b.log_open;
        }
    }

    /// What a click on this row of the screen does, if anything.
    fn target_under(&self, mouse: MouseEvent) -> Option<Target> {
        let row = usize::from(mouse.row).checked_sub(usize::from(self.live.top()?))?;
        frame::frame(&self.view()).targets.iter().find(|(r, _)| *r == row).map(|(_, target)| *target)
    }

    fn click_target(&mut self, target: Target) -> Result<()> {
        match target {
            Target::Log => self.toggle_log(),
            Target::Tasks => self.tasks_open = !self.tasks_open,
            Target::Update => self.update()?,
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
    fn ask_for_clicks(&mut self) -> Result<()> {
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
            super::clicks(&mut self.out, wanted)?;
        }
        Ok(())
    }

    /// The mouse on the input's text: a click puts the cursor there, a drag or a double click selects, the right
    /// button copies what is selected, else pastes. Beside it the mouse is left to the terminal from here on: the next
    /// turn of the wheel scrolls, the next drag selects.
    fn on_mouse(&mut self, mouse: MouseEvent) -> Result<()> {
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

    fn copy_selection_and_delete(&mut self) {
        let Some(text) = self.editor.selected_text() else { return };
        match clipboard::copy(text, &mut self.out) {
            Ok(()) => {
                self.editor.delete_selection();
            }
            Err(e) => self.warn(&format!("Not cut: {e}")),
        }
    }

    fn copy_selection(&mut self) {
        let Some(text) = self.editor.selected_text() else { return };
        match clipboard::copy(text, &mut self.out) {
            Ok(()) => self.flash("Copied"),
            Err(e) => self.warn(&format!("Not copied: {e}")),
        }
        self.editor.deselect();
    }

    /// Pasted text; a picture where its file was dropped on the terminal, or where the terminal had no text to paste
    /// (Cmd+V with a picture in the clipboard, in some of them).
    fn on_paste(&mut self, text: &str) {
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
    fn paste_clipboard(&mut self) {
        self.popup = Some(0);
        self.pasting = Some((clipboard::read(&self.root), Instant::now()));
    }

    /// Waits up to `wait` for the clipboard, and puts what it has in the input; false while it has not answered.
    fn on_clipboard(&mut self, wait: Duration) -> bool {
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

    fn here(&mut self) -> &mut AgentUi {
        self.ui.entry(self.view).or_default()
    }

    fn read_only_task(&self) -> Option<&super::core::AgentInfo> {
        self.agents.info(self.view).filter(|a| self.view != self.main && (a.command || !a.status.is_active()))
    }

    fn context(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.view != self.main {
            if self.retry_draft.is_some() {
                lines.push("Edit task · Enter retry · Esc cancel".into());
            } else if self.read_only_task().is_none() {
                lines.push(if self.at_work() { "Esc back · Ctrl+C stop" } else { "Esc back" }.into());
            } else {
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
                [id] => lines.push(format!("{step} · Enter to clarify with agent {id}")),
                [] => lines.push(step.clone()),
                ids => {
                    let names = ids.iter().take(4).map(|id| format!("#{id}")).collect::<Vec<_>>().join(" ");
                    lines.push(format!("{names} · #id message · Alt+↓ select"));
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

    fn say(&mut self, text: &str) -> Result<()> {
        let mut lines: Vec<Line> = text
            .lines()
            .enumerate()
            .map(|(i, line)| Line::styled(format!("{}{line}", if i == 0 { "  ⎿  " } else { "     " }), style::dim()))
            .collect();
        lines.push(Line::default());
        self.print(&lines)
    }

    fn flash(&mut self, text: &str) {
        self.flash = Some((text.to_string(), Instant::now()));
        self.flash_warns = false;
    }

    /// A flash of what went wrong or needs the person: in the colour of a warning.
    fn warn(&mut self, text: &str) {
        self.flash(text);
        self.flash_warns = true;
    }

    fn task_title(&self, id: AgentId, reserved: usize) -> String {
        if id == self.main {
            return MAIN.to_string();
        }
        let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
        let name = self.name(id).split_whitespace().collect::<Vec<_>>().join(" ");
        Line::plain(name).truncated(columns.saturating_sub(reserved)).text()
    }

    fn name(&self, id: AgentId) -> String {
        self.agents.info(id).map_or_else(|| format!("#{id}"), |a| a.name.clone())
    }

    fn options(&self) -> Options {
        Options { reasoning: self.reasoning, interactive: true, folds: self.live.is_screen() }
    }

    /// The options `e` of agent `id` is shown with: the first reasoning of a turn is in full whatever the person
    /// chose, since it says what the agent took on and will do; the rest is as chosen.
    fn options_for(&mut self, id: AgentId, e: &Event) -> Options {
        let options = self.options();
        if let Event::Thought { .. } = e
            && let Some(ui) = self.ui.get_mut(&id)
            && !std::mem::replace(&mut ui.thought_shown, true)
        {
            return Options { reasoning: true, ..options };
        }
        options
    }

    fn on_core(&mut self, id: AgentId, e: &Event) -> Result<()> {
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
        if id == self.main && matches!(e, Event::TurnFinished { .. }) {
            self.step = None;
            self.step_agents.clear();
        }
        track(self.ui.entry(id).or_default(), e);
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
                if let (Some(dir), Some(id)) = (&self.sessions_dir, id) {
                    let flows = kleene_core::flows::load(&self.flow_dirs).0;
                    for run in kleene_core::flows::waiting(&kleene_core::sessions::flow_runs(dir, id)) {
                        if let Some(flow) = flows.iter().find(|f| f.name == run.flow)
                            && let Some(state) = flow.states.get(&run.at)
                            && let Event::FlowWaits { run, revision, input, flow, state, words } =
                                run.prompt(flow, state)
                        {
                            self.waits.push(WaitingFlow { run, revision, input, flow, state, words });
                        }
                    }
                }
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
    fn print_user(&mut self, text: &str, display: &str) -> Result<()> {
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
        if self.view == id { self.print(&render::user(&shown)) } else { Ok(()) }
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

    fn on_key(&mut self, key: KeyEvent) -> Result<()> {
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

    fn cycle_mode(&mut self) {
        self.set_mode(self.mode.cycled());
        self.flash(match self.mode {
            Mode::Manual => "Manual · ask before changes",
            Mode::AcceptEdits => "Edit · allow file changes",
            Mode::Plan => "Plan · read only",
            Mode::Auto => "Auto · allow edits and commands",
        });
    }

    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.agents.send(Command::SetMode { mode });
    }

    /// Answers what was asked; the mode the answer turns on is set first, for the agent goes on in it.
    fn answer(&mut self, asked: &Permission, choice: usize) {
        let (mode, answer) = asked.chosen(choice, self.mode);
        if let Some(mode) = mode {
            self.set_mode(mode);
        }
        self.agents.send(Command::Answer { id: asked.id, answer });
    }

    fn waiting(&self) -> impl Iterator<Item = AgentId> + '_ {
        self.agents.list().iter().map(|a| a.id).filter(|id| {
            *id != self.view && self.ui.get(id).is_some_and(|u| u.permission.is_some() || u.person.is_some())
        })
    }

    fn manage_agents(&mut self) -> Result<()> {
        self.help = false;
        let waiting = self.waiting().next();
        if let Some(id) = waiting { self.switch(id) } else { self.open_tasks() }
    }

    fn agent_summary(&self) -> String {
        if self.tray_focus.is_some() || self.view != self.main {
            return String::new();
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
            1 if running > 0 => " manage",
            1 => " review",
            _ => "",
        };
        format!("{} · {key}{action}", states.join(" · "))
    }

    fn tray_len(&self) -> usize {
        tray::choices(self.agents.list(), self.main).len()
    }

    fn tray_id(&self, index: usize) -> Option<AgentId> {
        tray::choices(self.agents.list(), self.main).get(index).map(|a| a.id)
    }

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

    fn cancel_retry_edit(&mut self) {
        if let Some(draft) = self.retry_draft.take() {
            self.editor = draft;
            self.pasting = None;
            self.search = None;
            self.popup = None;
            self.typed = 0;
        }
    }

    fn retry_task(&mut self, text: String) -> Result<()> {
        let previous = self.view;
        self.switch(self.main)?;
        self.agents.start(text, Some(previous));
        Ok(())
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

    /// What the input could be completed to: commands after `/`, paths after `@`.
    fn suggestions(&self) -> Vec<(String, String)> {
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

    fn restore(&mut self, id: AgentId, text: &str, stopped: bool) {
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

    /// Whether the agent in view works, or a `!` command runs: what Esc and Ctrl+C stop.
    fn at_work(&self) -> bool {
        self.ui.get(&self.view).is_some_and(|u| u.busy.is_some())
            || (self.view == self.main && self.agents.runs_shell())
    }

    /// Stops what works in the view: nothing goes on after it. What waited is back in the input (see
    /// `Event::Unsent` too).
    fn interrupt(&mut self) {
        self.agents.cancel(self.view);
        let waited: Vec<String> = self.here().queued.drain(..).map(|q| q.text).collect();
        if !waited.is_empty() {
            self.take_back(&waited.join("\n\n"), true);
        }
    }

    /// Ctrl+X Ctrl+S, Ctrl+Enter: what waits, and what is typed, goes to the main agent now. The command or the agent
    /// it waits on runs on in the background; a reply being written, or what cannot go there, is stopped.
    fn send_now(&mut self) -> Result<()> {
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

    fn on_esc(&mut self) -> Result<()> {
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
    fn send_to_background(&mut self) {
        let busy = self.ui.get(&self.view).and_then(|u| u.busy.as_ref());
        if busy.is_some_and(|b| b.waits_from.is_some()) {
            self.agents.send(Command::SendToBackground { agent: self.view });
        } else {
            self.flash("No command running to send to the background");
        }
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
        self.clicks = false;
        let ran = super::outside(self.live.is_screen(), || {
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
            Err(e) => self.warn(&format!("{editor} did not start: {e}")),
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
        self.clicks = false;
        super::outside(self.live.is_screen(), || {
            let _ = std::process::Command::new("kill").arg("-TSTP").arg(std::process::id().to_string()).status();
        });
        self.redraw()
    }

    /// A command's name typed with the Russian layout on, put in English; `whole`: the line is being sent.
    fn fix_command(&mut self, whole: bool) {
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

    fn on_enter(&mut self) -> Result<()> {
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
    fn start_in(&mut self, id: AgentId, text: &str, display: &str) -> Result<()> {
        let parsed = match self.custom_command(text) {
            Some(start) => Some(Parsed::Core(start)),
            None => slash::parse(text),
        };
        let command = match parsed {
            None => Command::Start { task: text.trim().to_string() },
            Some(Parsed::Core(c)) => c,
            Some(Parsed::Help) => return self.print(&super::help_lines()),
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
        let ran =
            super::outside(self.live.is_screen(), || std::process::Command::new("sh").arg("-c").arg(command).status());
        // (A package manager may end well and change nothing, its repository not having the version yet: what is
        // installed now is asked of the program itself.)
        let installed_now = std::process::Command::new("sh")
            .args(["-c", "kleene --version"])
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .unwrap_or_default();
        let (tone, text) = match ran {
            Ok(status) if status.success() && installed_now.split_whitespace().any(|w| w == version) => {
                self.newer = None;
                (Tone::Info, format!("kleene {version} is installed: quit (/exit) and start kleene again to use it."))
            }
            Ok(status) if status.success() => (
                Tone::Warning,
                format!(
                    "The update ran, but `kleene --version` says {}: its repository may not have {version} yet; try \
                     /update again later.",
                    if installed_now.is_empty() { "nothing".to_string() } else { installed_now.clone() }
                ),
            ),
            Ok(status) => (Tone::Warning, format!("The update ended with {status}: kleene is {current} still.")),
            Err(e) => (Tone::Warning, format!("The update did not start: {e}")),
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
                self.agents.cancel(view);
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

/// How a turn ended, in a word.
fn status_word(result: &kleene_core::events::TurnResult) -> &'static str {
    use kleene_core::events::{Status, Stop};
    match (result.status, result.stop) {
        (Status::Done, _) => "done",
        (Status::Stopped, Some(Stop::Cancelled)) => "cancelled",
        (Status::Stopped, _) => "stopped",
        (Status::Failed, _) => "failed",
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

/// What to do when the model's server cannot be reached and an agent is installed: the command that
/// switches to it. Nothing when none is.
fn agents_hint(installed: &[&str]) -> Option<String> {
    // (Cursor's program is `cursor-agent`, its models `cursor`.)
    let commands: Vec<String> =
        installed.iter().map(|name| format!("/model {}", name.trim_end_matches("-agent"))).collect();
    (!commands.is_empty())
        .then(|| format!(" Or work without a server, with an agent on this computer: {}.", commands.join(" or ")))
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

#[cfg(test)]
mod tests {
    #[test]
    fn retry_is_editable_and_does_not_submit_until_enter() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.here().last_task = "/review backend".into();
        a.here().failed = true;
        assert_eq!(a.context(), ["/retry · edit main · /review backend"]);
        a.editor.insert("/retry");
        a.on_enter().unwrap();
        assert_eq!(a.editor.text(), "/review backend");
        assert!(a.context().is_empty());
        assert!(a.here().busy.is_none());
    }

    #[test]
    fn parallel_clarification_only_goes_to_the_named_agent() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        for agent in [3, 8] {
            a.on_core(
                a.main,
                &Event::FlowStep { run: "audit".into(), flow: "check".into(), state: "test".into(), agent },
            )
            .unwrap();
        }
        a.editor.set("also test the UI");
        a.on_enter().unwrap();
        assert_eq!(a.editor.text(), "also test the UI");
        a.editor.set("#8 also test the UI");
        a.on_enter().unwrap();
        assert_eq!(a.ui[&8].unread[0].text, "also test the UI");
        a.on_core(a.main, &Event::AgentFinished { agent: 8 }).unwrap();
        a.editor.set("#8 late");
        a.on_enter().unwrap();
        assert_eq!(a.editor.text(), "#8 late");
        assert!(a.ui.get(&3).is_none_or(|ui| ui.unread.is_empty()));
    }

    #[test]
    fn a_reply_to_a_background_question_does_not_answer_the_main_one() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.here().person = Some((5, "main".into()));
        a.ui.entry(3).or_default().person = Some((7, "other".into()));
        a.editor.set("#3 details");
        a.on_enter().unwrap();
        assert!(a.ui[&3].person.is_none());
        assert_eq!(a.here().person.as_ref().unwrap().0, 5);
    }

    #[test]
    fn escape_closes_help_before_interrupting_work() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.here().busy = Some(Busy::new());
        a.on_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)).unwrap();
        assert!(a.help);
        a.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
        assert!(!a.help);
        assert!(a.at_work());
    }

    #[test]
    fn answer_opens_the_waiting_task_and_preserves_the_main_draft() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        for agent in [7, 8] {
            a.agents.track(a.main, &Event::AgentStarted { agent, title: format!("task {agent}"), retryable: true });
        }
        assert_eq!(a.agent_summary(), "2 running · ↓ manage");
        a.editor.set("draft");
        let question = Event::QuestionAsked { id: 17, title: "choice".into(), question: "Which file?".into() };
        a.agents.track(8, &question);
        a.on_core(8, &question).unwrap();
        assert_eq!(a.agent_summary(), "1 needs you · Alt+↓ answer");
        a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT)).unwrap();
        assert_eq!(a.view, 8);
        assert!(a.view().read_only.is_none());
        assert_eq!(a.view().person, Some("Which file?"));
        a.switch(a.main).unwrap();
        assert_eq!(a.editor.text(), "draft");
        a.editor.set("");
        a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)).unwrap();
        assert_eq!(a.view, 8);
    }

    #[test]
    fn a_flow_question_and_follow_up_reach_the_running_agent() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.on_core(
            a.main,
            &Event::FlowStep { run: "test".into(), flow: "audit".into(), state: "check".into(), agent: 9 },
        )
        .unwrap();
        a.on_core(9, &Event::QuestionAsked { id: 17, title: "choice".into(), question: "Which file?".into() }).unwrap();
        a.editor.insert("main.rs");
        a.on_enter().unwrap();
        assert!(a.ui[&9].person.is_none());
        a.editor.insert("also check input.rs");
        a.on_enter().unwrap();
        assert_eq!(a.ui[&9].unread[0].text, "also check input.rs");
        assert!(a.here().unread.is_empty());
    }

    #[test]
    fn dictated_flow_replies_reach_the_step_and_ambiguous_replies_stay_in_the_editor() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.step = Some("audit".into());
        a.step_agents = vec![9];
        a.ui.entry(9).or_default().person = Some((17, "Which file?".into()));
        a.voice_prompt("", "main.rs").unwrap();
        assert!(a.ui[&9].person.is_none());
        a.voice_prompt("", "check tests too").unwrap();
        assert_eq!(a.ui[&9].unread[0].text, "check tests too");
        a.step_agents.push(10);
        a.voice_prompt("", "follow up").unwrap();
        assert_eq!(a.editor.text(), "follow up");
        assert!(a.here().unread.is_empty());
    }

    #[test]
    fn equal_messages_are_acknowledged_by_receipt() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.here().unread = (1..=2).map(|id| Queued { message: Some(id), ..typed("same", "same") }).collect();
        a.on_core(a.main, &Event::Heard { message: Some(2), text: "same".into() }).unwrap();
        assert_eq!(a.here().unread[0].message, Some(1));
        for _ in 0..2 {
            a.on_core(a.main, &Event::Unsent { message: Some(1), text: "same".into() }).unwrap();
        }
        assert_eq!(a.editor.text(), "same");
    }

    #[test]
    fn flow_belongs_to_its_session_and_resumes_after_explicit_selection() {
        fn settle(a: &mut App) {
            wait_for(a, None);
        }

        fn wait_for(a: &mut App, note: Option<&str>) {
            let start = Instant::now();
            let mut switched = note.is_none();
            loop {
                for (id, e) in a.agents.poll() {
                    if id == a.main
                        && let Event::Note { text, .. } = &e
                        && note.is_some_and(|note| text.starts_with(note))
                    {
                        switched = true;
                    }
                    a.on_core(id, &e).unwrap();
                }
                if switched && a.ui.get(&a.main).is_none_or(|ui| ui.busy.is_none()) {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".kleene/flows");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("audit.toml"),
            r#"
start="clarify"
[states.clarify]
on={continue="confirm"}
[states.confirm]
on={approve="done",cancel="done"}
"#,
        )
        .unwrap();
        let mut a = app(tmp.path());
        a.editor.insert("/flow audit backend");
        a.on_enter().unwrap();
        settle(&mut a);
        assert_eq!(a.waits[0].state, "clarify");
        let session = a.kept.clone().unwrap();
        let run = a.waits[0].run.clone();
        let runs_dir = kleene_core::sessions::flow_runs(&tmp.path().join("sessions"), &session);
        a.agents.shutdown();
        drop(a);
        let mut b = app(tmp.path());
        settle(&mut b);
        assert!(b.waits.is_empty());
        assert!(b.flow_focus.is_none());
        b.editor.insert(&format!("/flow resume {run} continue"));
        b.on_enter().unwrap();
        settle(&mut b);
        assert!(b.waits.is_empty());
        assert_eq!(kleene_core::flows::waiting(&runs_dir)[0].at, "clarify");

        b.send_main(Command::Resume { id: Some(session.clone()) });
        wait_for(&mut b, Some("The conversation goes on."));
        assert_eq!(b.kept.as_ref(), Some(&session));
        assert_eq!(b.waits.len(), 1);
        assert_eq!(b.waits[0].state, "clarify");
        assert!(b.flow_focus.is_none());
        b.send_main(Command::Clear);
        wait_for(&mut b, Some("A new conversation."));
        assert!(b.kept.is_none());
        assert!(b.waits.is_empty());
        b.send_main(Command::Resume { id: Some(session.clone()) });
        wait_for(&mut b, Some("The conversation goes on."));
        assert_eq!(b.kept.as_ref(), Some(&session));
        b.editor.insert("ordinary chat message");
        b.on_enter().unwrap();
        assert!(b.editor.is_empty());
        assert!(b.here().busy.is_some());
        b.agents.shutdown();
        drop(b);
        let mut b = app(tmp.path());
        b.send_main(Command::Resume { id: Some(session.clone()) });
        wait_for(&mut b, Some("The conversation goes on."));
        assert_eq!(b.kept.as_ref(), Some(&session));
        b.editor.insert("/flow");
        b.on_enter().unwrap();
        settle(&mut b);
        assert_eq!(b.flow_focus, Some(0));
        b.editor.insert("1 файл и токены тоже");
        b.on_enter().unwrap();
        settle(&mut b);
        let saved = kleene_core::flows::waiting(&runs_dir);
        assert_eq!(saved[0].reports["clarify"], "1 файл и токены тоже");
        assert_eq!(b.waits[0].state, "confirm");
        b.editor.insert("what?");
        b.on_enter().unwrap();
        assert_eq!(b.editor.text(), "what?");
        b.editor.set("1");
        b.on_enter().unwrap();
        settle(&mut b);
        assert!(b.waits.is_empty());
        assert!(kleene_core::flows::waiting(&runs_dir).is_empty());
    }

    #[test]
    fn paused_flows_switch_with_tab_and_escape_returns_to_chat() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        for run in ["a", "b"] {
            a.on_core(
                a.main,
                &Event::FlowWaits {
                    run: run.into(),
                    revision: 0,
                    input: run.into(),
                    flow: "audit".into(),
                    state: "check".into(),
                    words: vec!["approve".into()],
                },
            )
            .unwrap();
        }
        assert_eq!(a.flow_focus, Some(1));
        a.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(a.flow_focus, Some(0));
        assert!(a.waits[0].reply("maybe").is_none());
        assert_eq!(a.waits[0].reply("approve with tests").unwrap(), "resume a@0 approve with tests");
        a.on_esc().unwrap();
        assert!(a.flow_focus.is_none());
        assert_eq!(a.waits.len(), 2);
    }

    #[test]
    fn rejection_restores_only_the_rejected_message() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.view = 7;
        a.here().unread = vec![typed("A", "A"), typed("B", "B")];
        a.on_core(7, &Event::Unsent { message: None, text: "B".into() }).unwrap();
        assert_eq!(a.editor.text(), "B");
    }

    #[test]
    fn cancellation_restores_unread_input() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.view = 7;
        a.here().unread.push(typed("A", "A"));
        let mut r = result();
        r.stop = Some(kleene_core::events::Stop::Cancelled);
        a.on_core(7, &Event::TurnFinished { result: r }).unwrap();
        assert_eq!(a.editor.text(), "A");
        assert!(a.here().unread.is_empty());
    }

    #[test]
    fn rejection_after_switch_preserves_both_drafts() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        a.editor.insert("main draft");
        a.ui.entry(7).or_default().unread.push(typed("private", "private"));
        a.on_core(7, &Event::Unsent { message: None, text: "private".into() }).unwrap();
        assert_eq!(a.editor.text(), "main draft");
        a.switch(7).unwrap();
        assert_eq!(a.editor.text(), "private");
        a.on_esc().unwrap();
        assert_eq!(a.editor.text(), "main draft");
    }
    #[test]
    fn with_no_server_the_agents_on_this_computer_are_offered_by_their_commands() {
        assert_eq!(
            super::agents_hint(&["claude", "codex"]).unwrap(),
            " Or work without a server, with an agent on this computer: /model claude or /model codex."
        );
        assert!(super::agents_hint(&["codex"]).unwrap().ends_with(": /model codex."));
        assert!(super::agents_hint(&["cursor-agent"]).unwrap().ends_with(": /model cursor."));
        assert!(super::agents_hint(&[]).is_none());
    }

    use super::*;

    fn app(root: &std::path::Path) -> App {
        let setup = kleene_core::chat::Setup {
            root: root.into(),
            model: "test".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            api_key: None,
            effort: Effort::Medium,
            mode: Mode::Manual,
            budget: kleene_core::budget::Budget::default(),
            settings_files: Vec::new(),
            instructions: Vec::new(),
            sessions_dir: Some(root.join("sessions")),
            sandbox: None,
            search: None,
            servers: Vec::new(),
            memory: None,
            alone: false,
            skill_dirs: Vec::new(),
            agent_dirs: Vec::new(),
            flow_dirs: vec![root.join(".kleene/flows")],
            fallback: Vec::new(),
            max_turns: None,
            max_budget_usd: None,
        };
        App::new(setup, Live::inline())
    }

    fn typed(text: &str, display: &str) -> Queued {
        Queued { message: None, text: text.into(), display: display.into(), dictated: false }
    }

    fn result() -> kleene_core::events::TurnResult {
        kleene_core::events::TurnResult {
            turn: "1".into(),
            status: kleene_core::events::Status::Done,
            stop: None,
            reason: None,
            answer: String::new(),
            files_changed: Vec::new(),
            stats: kleene_core::events::Stats::default(),
        }
    }

    #[test]
    fn failed_background_task_protects_drafts_and_retries_the_original_request() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        let task = "check\nthe parser";
        let id = 7;
        app.agents.track(app.main, &Event::AgentStarted { agent: id, title: task.into(), retryable: true });
        let mut failed = result();
        failed.status = kleene_core::events::Status::Failed;
        let finished = Event::TurnFinished { result: failed };
        app.agents.track(id, &finished);
        app.notify(id, &finished).unwrap();
        assert!(app.flash.is_none());
        assert_eq!(app.agents.info(id).unwrap().status, AgentStatus::Failed);
        assert_eq!(app.view().agents, "1 failed · ↓ review");
        assert!(app.view().tray.is_empty());
        assert!(frame::frame(&app.view()).targets.iter().any(|(_, target)| *target == Target::Agents));
        app.click_target(Target::Agents).unwrap();
        assert_eq!(app.view().tray.len(), 2);
        assert!(app.view().agents.is_empty());
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
        app.editor.set("/re");
        app.popup = Some(0);
        assert!(app.popup_open());
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT)).unwrap();
        assert!(!app.popup_open());
        assert_eq!(app.view().tray.len(), 2);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
        assert!(app.popup_open());
        assert_eq!(app.editor.text(), "/re");
        app.editor.set("main draft");
        app.switch(id).unwrap();
        assert_eq!(app.task_title(id, 5), "check the parser");
        assert_eq!(app.view().read_only.as_deref(), Some("Failed · R retry · E edit · Esc back"));
        assert!(app.view().tray.is_empty());
        assert!(app.view().agents.is_empty());
        app.editor.insert("task draft");
        app.on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)).unwrap();
        app.on_paste("ignored");
        assert!(app.words_in_input("", "ignored".into()).is_none());
        assert_eq!(app.editor.text(), "task draft");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.view, id);
        app.on_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE)).unwrap();
        assert_eq!(app.editor.text(), task);
        assert!(app.view().read_only.is_none());
        app.on_paste(" now");
        assert_eq!(app.editor.text(), "check\nthe parser now");
        assert!(app.words_in_input("", "ignored".into()).is_none());
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.editor.text(), "task draft");
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)).unwrap();
        assert_eq!(app.view, app.main);
        assert_eq!(app.editor.text(), "main draft");
        assert_eq!(app.ui[&id].draft.text(), "task draft");
        let second = wait_for_retry(&mut app, id);
        assert_eq!(app.agents.info(second).unwrap().name, task);
        app.agents.track(second, &Event::TurnFinished { result: result() });
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT)).unwrap();
        assert_eq!(app.view().tray.len(), 2);
        assert!(app.view().tray[1].text().contains("2 attempts · check the parser"));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.view, second);
        assert!(app.context()[0].contains("← previous"));
        app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.view, id);
        assert_eq!(app.editor.text(), "task draft");
        assert!(!app.agents.info(id).unwrap().can_retry());
        app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.view, second);
        app.on_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE)).unwrap();
        app.on_paste(" now");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.view, app.main);
        assert_eq!(app.editor.text(), "main draft");
        let third = wait_for_retry(&mut app, second);
        assert_eq!(app.agents.info(third).unwrap().name, "check\nthe parser now");
        assert_eq!(app.agents.info(third).unwrap().attempt, 3);
        app.agents.track(app.main, &Event::AgentStarted { agent: 8, title: task.into(), retryable: true });
        assert_eq!(tray::choices(app.agents.list(), app.main).len(), 3);
    }

    fn wait_for_retry(app: &mut App, id: AgentId) -> AgentId {
        let start = Instant::now();
        loop {
            app.agents.poll();
            if let Some(next) = app.agents.info(id).unwrap().next {
                assert!(app.agents.info(next).unwrap().retryable);
                return next;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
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
    fn tab_completes_a_flow_name_after_flow() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.flows = vec![("review-loop".into(), "review until it passes".into()), ("release".into(), "ship".into())];
        app.editor.insert("/flow rev");
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.editor.text(), "/flow review-loop ");
    }

    #[test]
    fn a_message_only_completed_does_not_send_the_one_that_waits() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        let main = app.main;
        app.here().queued.push(typed("first", "first"));
        app.ui.entry(main).or_default().busy = Some(Busy::new());
        app.editor.insert("/he");
        assert!(app.popup_open());
        app.send_now().unwrap();
        assert!(app.editor.text().starts_with("/help"), "{}", app.editor.text());
        assert_eq!(app.here().queued.len(), 1);
    }

    #[test]
    fn footer_follows_the_visible_agents_actual_effort_and_restores_the_default() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        let other = 1;
        track(app.ui.entry(app.main).or_default(), &Event::ModelStarted { effort: Effort::Max, model: None });
        track(app.ui.entry(other).or_default(), &Event::ModelStarted { effort: Effort::Low, model: None });
        assert_eq!(app.view().effort, Effort::Max);
        app.view = other;
        assert_eq!(app.view().effort, Effort::Low);
        app.view = app.main;
        track(app.here(), &Event::ModelStarted { effort: Effort::None, model: None });
        assert_eq!(app.view().effort, Effort::None);
        let opus = Some("claude:opus".to_string());
        track(app.here(), &Event::ModelStarted { effort: Effort::Low, model: opus });
        assert_eq!(app.view().chosen, Some("claude:opus"));
        track(app.here(), &Event::TurnFinished { result: result() });
        assert_eq!(app.view().chosen, None);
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
    fn the_first_reasoning_of_a_turn_is_shown_in_full_and_the_rest_as_the_person_chose() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        assert!(app.reasoning, "all reasoning is in full unless the person collapsed it");
        app.reasoning = false;
        let id = app.main;
        let thought = Event::Thought { text: "I take it on".into(), seconds: 2.0 };
        let turn = Event::TurnStarted { turn: "go".into() };
        track(app.ui.entry(id).or_default(), &turn);
        assert!(app.options_for(id, &thought).reasoning, "the first is in full");
        assert!(!app.options_for(id, &thought).reasoning, "the next is short");
        assert!(!app.options_for(id, &turn).reasoning);
        track(app.ui.entry(id).or_default(), &turn);
        assert!(app.options_for(id, &thought).reasoning, "a new turn has a first again");
    }

    #[test]
    fn ctrl_o_opens_the_log_of_a_running_command_and_the_next_command_starts_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.here().busy = Some(Busy::new());
        track(app.here(), &Event::ToolStarted { title: "Shell(make)".into(), waits: false });
        track(app.here(), &Event::ToolProgress { lines: vec!["step 1".into()] });
        let ctrl_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
        app.on_key(ctrl_o).unwrap();
        assert!(app.here().busy.as_ref().unwrap().log_open);
        app.on_key(ctrl_o).unwrap();
        assert!(!app.here().busy.as_ref().unwrap().log_open);
        assert!(app.reasoning, "the log took the key");
        app.click_target(Target::Log).unwrap();
        track(app.here(), &Event::ToolStarted { title: "Shell(make test)".into(), waits: false });
        let busy = app.here().busy.as_ref().unwrap();
        assert!(busy.log.is_empty() && !busy.log_open);
    }

    #[test]
    fn a_command_waits_for_the_current_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.here().busy = Some(Busy::new());
        app.editor.insert("/review the parser");
        app.on_enter().unwrap();
        assert_eq!(app.here().queued, [typed("/review the parser", "/review the parser")]);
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
    fn a_message_typed_while_it_works_waits_in_sight_until_the_model_reads_it() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.here().busy = Some(Busy::new());
        app.editor.insert("and the tests");
        app.on_enter().unwrap();
        assert_eq!(app.view().unread, ["and the tests"]);
        app.on_core(app.main, &Event::Heard { message: None, text: "something else".into() }).unwrap();
        assert_eq!(app.view().unread, ["and the tests"]);
        app.on_core(app.main, &Event::Heard { message: Some(app.receipt), text: "and the tests".into() }).unwrap();
        assert!(app.view().unread.is_empty());
        // (Stopped before it was read: it is the person's again, as they typed it.)
        app.voice_prompt("", "and the docs").unwrap();
        let sent = app.here().unread[0].text.clone();
        assert_ne!(sent, "and the docs", "the voice's note goes with it");
        app.on_core(app.main, &Event::Unsent { message: Some(app.receipt), text: sent }).unwrap();
        assert!(app.view().unread.is_empty());
        assert_eq!(app.editor.text(), "and the docs");
        assert!(app.flash.as_ref().is_some_and(|(f, _)| f.starts_with("Stopped.")));
    }

    #[test]
    fn a_message_taken_back_with_up_is_not_said_to_have_stopped_the_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.here().busy = Some(Busy::new());
        app.editor.insert("and the tests");
        app.on_enter().unwrap();
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)).unwrap();
        app.on_core(app.main, &Event::Unsent { message: Some(app.receipt), text: "and the tests".into() }).unwrap();
        assert_eq!(app.editor.text(), "and the tests");
        assert!(app.here().busy.is_some(), "the turn works on");
        assert!(app.flash.as_ref().is_some_and(|(f, _)| !f.starts_with("Stopped")), "{:?}", app.flash);
        // (The next one comes back because the turn was stopped: said so.)
        app.on_enter().unwrap();
        app.on_core(app.main, &Event::Unsent { message: Some(app.receipt), text: "and the tests".into() }).unwrap();
        assert!(app.flash.as_ref().is_some_and(|(f, _)| f.starts_with("Stopped.")));
        // (Read before ↑ reached it: the ↑ is forgotten, and a stop after it is a stop.)
        app.on_enter().unwrap();
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)).unwrap();
        app.on_core(app.main, &Event::Heard { message: Some(app.receipt), text: "and the tests".into() }).unwrap();
        app.editor.insert("one more");
        app.on_enter().unwrap();
        app.on_core(app.main, &Event::Unsent { message: Some(app.receipt), text: "one more".into() }).unwrap();
        assert!(app.flash.as_ref().is_some_and(|(f, _)| f.starts_with("Stopped.")));
    }

    #[test]
    fn a_message_typed_at_a_background_agent_is_that_agents() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.view = 3;
        app.here().busy = Some(Busy::new());
        app.editor.insert("look at the parser too");
        app.on_enter().unwrap();
        assert_eq!(app.ui[&3].unread.len(), 1);
        assert!(app.ui.get(&app.main).is_none_or(|u| u.unread.is_empty()));
    }

    #[test]
    fn a_dictated_message_while_it_works_goes_to_the_run_at_work_and_its_end_is_said() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.here().busy = Some(Busy::new());
        app.voice_prompt("", "and fix the tests too").unwrap();
        assert!(app.here().queued.is_empty(), "not kept for after the run: the run reads it at its next step");
        assert!(app.here().busy.is_some(), "the same run goes on");
        assert!(app.voice_turn && app.voice_agent == Some(app.main), "the person speaks to it now");
    }

    #[test]
    fn a_dictated_request_with_nothing_at_work_is_the_voice_s_run_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.voice_prompt("", "what is left to do").unwrap();
        assert!(app.voice_turn && app.voice_agent == Some(app.main));
        assert!(app.here().busy.is_some() && app.here().queued.is_empty());
    }

    #[test]
    fn ctrl_f_toggles_voice_and_can_dismiss_the_download_without_touching_input() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(tmp.path());
        let mut setup = crate::settings::voice(&[]);
        setup.dir = tmp.path().to_owned();
        a.set_voice(setup, "test");
        a.editor.insert("draft");
        let key = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL);
        a.on_key(key).unwrap();
        assert_eq!(a.voice_ask.as_ref().unwrap().what.len(), 2);
        a.on_key(key).unwrap();
        assert!(a.voice_ask.is_none() && a.voice.is_none());
        a.voice = Some(voice::Voice::mute());
        a.on_key(key).unwrap();
        assert!(a.voice.is_none());
        assert_eq!(a.editor.text(), "draft");
    }

    #[test]
    fn a_request_dictated_while_the_download_is_asked_about_keeps_its_voice() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app(tmp.path());
        app.voice = Some(voice::Voice::mute());
        app.voice_ask = Some(picker::Download::new(vec![("speech", 1)], String::new()));
        app.voice_turn = true;
        app.on_key(KeyEvent::from(KeyCode::Char('y'))).unwrap();
        assert!(app.voice_ask.is_none(), "the card was answered");
        assert!(app.voice.is_some() && app.voice_turn, "the voice that was asked still answers");
    }
}
