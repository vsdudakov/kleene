//! Speech in the app: what is said to kleene, and what kleene says of an agent's work.

use super::super::core::{Answer, Command, MAIN_ID};
use super::super::frame::Busy;
use super::super::picker;
use super::events::status_word;
use super::{App, Queued};
use crate::render;
use crate::text::{Line, style};
use crate::voice::{self, Allow, Heard, Voice};
use anyhow::Result;
use kleene_core::events::Event;

impl App {
    /// Keeps what the voice starts with, and the model it speaks for.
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

    /// The voice's language (`en`, `ru`): what it hears and says. The one it was started in while it is on (a new
    /// choice waits for its next start), else the one chosen.
    pub(super) fn voice_language(&self) -> &'static str {
        if self.voice.is_some() {
            return self.voice_running_language;
        }
        self.voice_setup.as_ref().map_or("en", |setup| setup.language)
    }

    /// Starts the voice with the setup kept: nothing when there is none.
    pub(super) fn start_voice(&mut self) {
        if let Some(setup) = self.voice_setup.clone() {
            self.voice_running_language = setup.language;
            self.voice = Some(Voice::start(setup));
            self.voice_status = Some("Starting the voice…".into());
        }
    }

    /// What the voice said since the last look; true when anything.
    pub(super) fn on_voice(&mut self) -> Result<bool> {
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
    pub(super) fn words_in_input(&mut self, agent: &str, said: String) -> Option<String> {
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

    /// A dictated prompt: an answer to what the model asked, else a message
    /// for the main conversation, to the model whose name was said.
    pub(super) fn voice_prompt(&mut self, agent: &str, text: &str) -> Result<()> {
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
    pub(super) fn tell_voice(&mut self, e: &Event) {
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
}
