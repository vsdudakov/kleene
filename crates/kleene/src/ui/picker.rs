//! Cards that ask one thing: the folder to trust at the start, and the model to work with (`/model`, and at the
//! first start). A card is drawn the same before the UI starts and in it: the logo, a title, a few words, then the
//! choices or one field to type in, and the keys at the bottom.

use super::boxes;
use crate::text::{Line, span, style};
use crate::voice::Who;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kleene_core::model::{Key, ModelError};
use std::sync::mpsc::{self, Receiver};

/// One choice of a card: what it is, and a few dim words about it.
pub struct Choice {
    pub label: String,
    pub about: String,
}

impl Choice {
    fn new(label: impl Into<String>, about: impl Into<String>) -> Choice {
        Choice { label: label.into(), about: about.into() }
    }
}

/// A field to type in: what it is, the text, and whether the text is a secret (drawn as dots).
pub struct Field {
    pub label: String,
    pub text: String,
    pub secret: bool,
    /// Shown dim while the field is empty.
    pub placeholder: String,
}

/// What a card shows.
#[derive(Default)]
pub struct Card {
    /// The logo beside the title, as kleene's header has it.
    pub logo: bool,
    pub title: String,
    /// Under the title, dim: the folder, the endpoint.
    pub subtitle: String,
    pub body: Vec<Line>,
    pub field: Option<Field>,
    pub choices: Vec<Choice>,
    pub selected: usize,
    /// What went wrong at the last step, in red.
    pub problem: Option<String>,
    pub keys: String,
}

/// The most choices shown at once; the list scrolls with the selection.
const SHOWN: usize = 8;

impl Card {
    /// The card's rows at `width` columns and at most `height` rows where it can (the list of choices is cut to
    /// fit, its selection always in it), and the cursor's row and column among them (in the field, if there is
    /// one, else on the selected choice).
    pub fn rows(&self, width: usize, height: usize) -> (Vec<Line>, (usize, usize)) {
        let inner = width.saturating_sub(4).max(10);
        let mut content = Vec::new();
        if self.logo {
            let texts = [
                Line::styled("kleene", style::bold()),
                Line::styled(self.title.clone(), style::bold()),
                Line::styled(self.subtitle.clone(), style::dim()),
            ];
            for ([left, k, right, after], text) in crate::theme::LOGO.iter().zip(texts) {
                let mut row = Line::styled(*left, style::dim());
                row.push(*k, style::fg(style::accent()));
                row.push(*right, style::dim());
                row.push(*after, style::fg(style::accent_soft()));
                row.push("  ", style::plain());
                row.spans.extend(text.spans);
                content.push(row);
            }
        } else {
            content.push(Line::styled(self.title.clone(), style::bold()));
            if !self.subtitle.is_empty() {
                content.push(Line::styled(self.subtitle.clone(), style::dim()));
            }
        }
        if !self.body.is_empty() {
            content.push(Line::default());
            for line in &self.body {
                content.extend(line.word_wrapped(inner));
            }
        }
        if let Some(problem) = &self.problem {
            content.push(Line::default());
            content.extend(Line::styled(problem.clone(), style::fg(style::error())).word_wrapped(inner));
        }
        let mut cursor = None;
        if let Some(field) = &self.field {
            content.push(Line::default());
            let label = format!("{} ", field.label);
            let mut row = Line::styled(label.clone(), style::dim());
            row.push("› ", style::fg(style::accent()));
            let room = inner.saturating_sub(crate::text::width(&label) + 3);
            let shown = if field.secret { "•".repeat(field.text.chars().count()) } else { field.text.clone() };
            // (A long text shows its end, where the typing is.)
            let tail: String = {
                let chars: Vec<char> = shown.chars().collect();
                let mut used = 0;
                let mut start = chars.len();
                while start > 0 {
                    let w = crate::text::width(&chars[start - 1].to_string());
                    if used + w > room {
                        break;
                    }
                    used += w;
                    start -= 1;
                }
                chars[start..].iter().collect()
            };
            let column = 2 + row.width() + crate::text::width(&tail);
            if field.text.is_empty() {
                row.push(field.placeholder.clone(), style::dim());
            } else {
                row.push(tail, style::plain());
            }
            cursor = Some((content.len() + 1, column));
            content.push(row);
        }
        if !self.choices.is_empty() {
            content.push(Line::default());
            // (Besides the list: what is above it, the two borders, the keys and the line before them, and a line
            // for "more" above and below.)
            let shown = height.saturating_sub(content.len() + 6).clamp(1, SHOWN);
            let first = self.selected.saturating_sub(shown - 1);
            let label_width = self.choices.iter().map(|c| crate::text::width(&c.label)).max().unwrap_or(0).min(36);
            if first > 0 {
                content.push(Line::styled(format!("  ↑ {first} more"), style::dim()));
            }
            for (i, choice) in self.choices.iter().enumerate().skip(first).take(shown) {
                let chosen = i == self.selected;
                let tone = if chosen { style::fg(style::accent_soft()) } else { style::plain() };
                let pad = label_width.saturating_sub(crate::text::width(&choice.label));
                if chosen && cursor.is_none() {
                    cursor = Some((content.len() + 1, 2));
                }
                content.push(Line::new(vec![
                    span(if chosen { "❯ " } else { "  " }, tone),
                    span(
                        format!("{}{}", choice.label, " ".repeat(pad)),
                        if chosen { style::with(tone, crossterm::style::Attribute::Bold) } else { tone },
                    ),
                    span(
                        if choice.about.is_empty() { String::new() } else { format!("   {}", choice.about) },
                        style::dim(),
                    ),
                ]));
            }
            let after = self.choices.len().saturating_sub(first + shown);
            if after > 0 {
                content.push(Line::styled(format!("  ↓ {after} more"), style::dim()));
            }
        }
        content.push(Line::default());
        content.push(Line::styled(self.keys.clone(), style::dim()));
        let rows = boxes::boxed(content, Some(width), style::fg(style::accent()));
        let cursor = cursor.unwrap_or((rows.len().saturating_sub(2), 2));
        (rows, cursor)
    }
}

/// What a key did to a card that asks something.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<T> {
    /// Still asking.
    Stay,
    /// Closed without an answer (Esc on its first step, Ctrl+C).
    Cancel,
    Done(T),
}

/// A card that asks one thing and answers `T`.
pub trait Ask {
    type Answer;
    fn card(&self) -> Card;
    fn key(&mut self, key: KeyEvent) -> Outcome<Self::Answer>;
    /// Text pasted into it.
    fn paste(&mut self, _text: &str) {}
    /// Whether something it waits for came (the models of an endpoint): it is drawn again.
    fn poll(&mut self) -> bool {
        false
    }
}

/// Whether the key is a plain character to type (no Ctrl, Alt or Command with it).
fn typed(key: &KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(c)
            if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) =>
        {
            Some(c)
        }
        _ => None,
    }
}

fn ctrl(key: &KeyEvent, c: char) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char(c)
}

/// ↑ and ↓ over `count` choices; whether the key was one of them.
fn arrows(key: &KeyEvent, selected: &mut usize, count: usize) -> bool {
    match key.code {
        KeyCode::Up => *selected = selected.checked_sub(1).unwrap_or(count.saturating_sub(1)),
        KeyCode::Down | KeyCode::Tab => *selected = if count == 0 { 0 } else { (*selected + 1) % count },
        _ if ctrl(key, 'p') => *selected = selected.checked_sub(1).unwrap_or(count.saturating_sub(1)),
        _ if ctrl(key, 'n') => *selected = if count == 0 { 0 } else { (*selected + 1) % count },
        _ => return false,
    }
    true
}

/// The folder kleene is about to work in: whether the person trusts it.
pub struct Trust {
    pub folder: String,
    selected: usize,
}

impl Trust {
    pub fn new(folder: String) -> Trust {
        Trust { folder, selected: 0 }
    }
}

impl Ask for Trust {
    type Answer = bool;

    fn card(&self) -> Card {
        Card {
            logo: true,
            title: "Do you trust this folder?".into(),
            subtitle: self.folder.clone(),
            body: vec![
                Line::plain(
                    "kleene will read the files here, and follow what the project sets up: its settings, hooks, \
                     MCP servers and commands.",
                ),
                Line::default(),
                Line::styled(
                    "Trust only a folder you know: files can carry instructions written to mislead an agent.",
                    style::dim(),
                ),
            ],
            choices: vec![Choice::new("Yes, I trust this folder", ""), Choice::new("No, exit", "")],
            selected: self.selected,
            keys: "↑↓ choose · ⏎ confirm · y yes · n or esc exit".into(),
            ..Card::default()
        }
    }

    fn key(&mut self, key: KeyEvent) -> Outcome<bool> {
        if arrows(&key, &mut self.selected, 2) {
            return Outcome::Stay;
        }
        match (key.code, typed(&key)) {
            (KeyCode::Enter, _) => Outcome::Done(self.selected == 0),
            (_, Some('y' | 'Y' | 'д' | 'Д' | '1')) => Outcome::Done(true),
            (KeyCode::Esc, _) | (_, Some('n' | 'N' | 'н' | 'Н' | '2')) => Outcome::Done(false),
            _ if ctrl(&key, 'c') || ctrl(&key, 'd') => Outcome::Done(false),
            _ => Outcome::Stay,
        }
    }
}

/// Who speaks: kleene's own voice, the system's, or nobody.
pub struct Speaker {
    /// What each would fetch first, in bytes: kleene's own, the system's.
    fetch: [u64; 2],
    selected: usize,
}

impl Speaker {
    const ANSWERS: [Option<Who>; 3] = [Some(Who::Human), Some(Who::System), None];

    /// `on`: who speaks now, where the voice is on; `last`: who spoke last, chosen at first where it is off.
    pub fn new(fetch: [u64; 2], on: Option<Who>, last: Who) -> Speaker {
        let at = Self::ANSWERS.iter().position(|a| *a == Some(on.unwrap_or(last))).unwrap_or(0);
        Speaker { fetch, selected: at }
    }
}

impl Ask for Speaker {
    type Answer = Option<Who>;

    fn card(&self) -> Card {
        let about = |what: &str, fetch: u64| {
            if fetch == 0 { what.to_string() } else { format!("{what} · {} to download once", size(fetch)) }
        };
        Card {
            title: "Who should speak?".into(),
            subtitle: "Talk instead of typing: what you say stays on this computer".into(),
            choices: vec![
                Choice::new("Human", about("kleene's own voice, and the better ear", self.fetch[0])),
                Choice::new("System", about("this computer's voice", self.fetch[1])),
                Choice::new("Off", "no voice"),
            ],
            selected: self.selected,
            keys: "↑↓ choose · ⏎ confirm · esc leave as it is".into(),
            ..Card::default()
        }
    }

    fn key(&mut self, key: KeyEvent) -> Outcome<Option<Who>> {
        if arrows(&key, &mut self.selected, Self::ANSWERS.len()) {
            return Outcome::Stay;
        }
        match (key.code, typed(&key)) {
            (KeyCode::Enter, _) => Outcome::Done(Self::ANSWERS[self.selected]),
            (_, Some('1')) => Outcome::Done(Self::ANSWERS[0]),
            (_, Some('2')) => Outcome::Done(Self::ANSWERS[1]),
            (_, Some('3')) => Outcome::Done(Self::ANSWERS[2]),
            (KeyCode::Esc, _) => Outcome::Cancel,
            _ if ctrl(&key, 'c') => Outcome::Cancel,
            _ => Outcome::Stay,
        }
    }
}

/// The voice's models, not on this computer yet: whether to fetch them (once) and turn the voice on.
pub struct Download {
    /// What is to be fetched, and its size in bytes.
    pub what: Vec<(&'static str, u64)>,
    pub folder: String,
    /// Who speaks once it has come.
    pub who: Who,
    selected: usize,
}

impl Download {
    pub fn new(what: Vec<(&'static str, u64)>, folder: String, who: Who) -> Download {
        Download { what, folder, who, selected: 0 }
    }
}

/// The voice's two keys, typed one after the other (`ctrl+alt+k`); an empty one is kleene's own. The answer is the
/// two as typed.
pub struct VoiceKeys {
    send: String,
    drop: String,
    /// Whether the key that drops is being asked.
    dropping: bool,
    problem: Option<String>,
    lang: &'static str,
}

impl VoiceKeys {
    pub fn new(send: Option<&str>, drop: Option<&str>, lang: &'static str) -> VoiceKeys {
        VoiceKeys {
            lang,
            send: send.unwrap_or_default().into(),
            drop: drop.unwrap_or_default().into(),
            dropping: false,
            problem: None,
        }
    }

    fn text(&mut self) -> &mut String {
        if self.dropping { &mut self.drop } else { &mut self.send }
    }
}

impl Ask for VoiceKeys {
    type Answer = (String, String);

    fn card(&self) -> Card {
        let tr = |ru, en| crate::voice::talk::tr(self.lang, ru, en);
        let (own, label, text) = if self.dropping {
            ("Ctrl+Alt+Esc", tr("Сбрасывает запрос", "Drops a request"), &self.drop)
        } else {
            ("Ctrl+Alt+Space", tr("Начинает и отправляет запрос", "Begins and sends a request"), &self.send)
        };
        Card {
            title: tr("Клавиши голоса", "Keys of the voice").into(),
            subtitle: if self.dropping { tr("2 из 2", "2 of 2") } else { tr("1 из 2", "1 of 2") }.into(),
            body: vec![Line::styled(
                tr(
                    "Ctrl, Alt (Option), Shift, Cmd (Win, Super) и клавиша: буква, цифра, space, esc, enter, tab, f1–f12.",
                    "Ctrl, Alt (Option), Shift, Cmd (Win, Super) and a key: a letter, a digit, space, esc, enter, tab, f1 to f12.",
                ),
                style::dim(),
            )],
            field: Some(Field {
                label: label.into(),
                text: text.clone(),
                secret: false,
                placeholder: match self.lang {
                    "ru" => format!("⏎ оставляет {own}, или введите вроде ctrl+alt+k"),
                    _ => format!("⏎ keeps {own}, or type as ctrl+alt+k"),
                },
            }),
            problem: self.problem.clone(),
            keys: if self.dropping {
                tr("⏎ сохранить · esc назад", "⏎ save · esc back")
            } else {
                tr("⏎ далее · esc отмена", "⏎ next · esc cancel")
            }
            .into(),
            ..Card::default()
        }
    }

    fn key(&mut self, key: KeyEvent) -> Outcome<(String, String)> {
        match key.code {
            KeyCode::Esc if self.dropping => self.dropping = false,
            KeyCode::Esc => return Outcome::Cancel,
            _ if ctrl(&key, 'c') => return Outcome::Cancel,
            KeyCode::Backspace => {
                self.text().pop();
            }
            _ if ctrl(&key, 'u') => self.text().clear(),
            KeyCode::Enter if !self.dropping => self.dropping = true,
            KeyCode::Enter => {
                let given = |text: &str| Some(text.trim()).filter(|t| !t.is_empty()).map(str::to_string);
                let (send, drop) = (given(&self.send), given(&self.drop));
                if let (_, Some(wrong)) = crate::voice::hotkey::combos(send.as_deref(), drop.as_deref(), self.lang) {
                    self.problem = Some(wrong);
                } else {
                    return Outcome::Done((send.unwrap_or_default(), drop.unwrap_or_default()));
                }
            }
            _ => {
                if let Some(c) = typed(&key) {
                    self.text().push(c);
                }
            }
        }
        Outcome::Stay
    }

    fn paste(&mut self, text: &str) {
        self.text().push_str(text.trim());
    }
}

/// A size as a person reads it: `1.6 GB`, `220 MB`.
pub fn size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let bytes = bytes as f64;
    if bytes >= 1e9 { format!("{:.1} GB", bytes / 1e9) } else { format!("{:.0} MB", (bytes / 1e6).max(1.0)) }
}

impl Ask for Download {
    type Answer = bool;

    fn card(&self) -> Card {
        let all: u64 = self.what.iter().map(|(_, n)| n).sum();
        let mut body: Vec<Line> =
            self.what.iter().map(|(what, n)| Line::plain(format!("•  {what} — {}", size(*n)))).collect();
        body.extend([
            Line::default(),
            Line::styled("They run on this computer: what you say is heard here and does not leave it.", style::dim()),
        ]);
        Card {
            logo: true,
            title: "Download the voice?".into(),
            subtitle: format!("{} once, to {}", size(all), self.folder),
            body,
            choices: vec![Choice::new("Yes, download and turn the voice on", ""), Choice::new("No, not now", "")],
            selected: self.selected,
            keys: "↑↓ choose · ⏎ confirm · y yes · n or esc no".into(),
            ..Card::default()
        }
    }

    fn key(&mut self, key: KeyEvent) -> Outcome<bool> {
        if arrows(&key, &mut self.selected, 2) {
            return Outcome::Stay;
        }
        match (key.code, typed(&key)) {
            (KeyCode::Enter, _) => Outcome::Done(self.selected == 0),
            (_, Some('y' | 'Y' | 'д' | 'Д' | '1')) => Outcome::Done(true),
            (KeyCode::Esc, _) | (_, Some('n' | 'N' | 'н' | 'Н' | '2')) => Outcome::Done(false),
            _ if ctrl(&key, 'c') => Outcome::Done(false),
            _ => Outcome::Stay,
        }
    }
}

/// The model chosen: its name, and for a model of an API its endpoint and key.
#[derive(Debug, PartialEq, Eq)]
pub struct Picked {
    pub model: String,
    pub endpoint: Option<(String, Option<Key>)>,
}

/// The key kept or given for an endpoint's URL.
pub type KeyOf = Box<dyn Fn(&str) -> Option<Key>>;

/// What the model card knows of this computer and of the model in use.
pub struct Known {
    /// The model in use (`claude`, `codex:…`, a model of an API); empty when none was chosen yet.
    pub model: String,
    /// The endpoint of the API offered first.
    pub base_url: String,
    /// The key kept for an endpoint, if any (kleene's own rules: never another endpoint's).
    pub key_of: KeyOf,
    /// The agents installed here: `claude`, `codex`, `cursor-agent`.
    pub installed: Vec<&'static str>,
}

enum Step {
    Provider,
    /// Which of an agent's models: the agent's name, and the models.
    Agent(&'static str, Models),
    Endpoint,
    Key,
    /// The endpoint's models on their way.
    Connecting(Receiver<Result<Vec<String>, ModelError>>),
    Models(Vec<String>),
}

/// Which model kleene works with: Claude, Codex, or a model of an API (`OpenAI`'s, or any server that speaks its API),
/// for which it asks the endpoint and the key and lists the endpoint's models.
pub struct ModelPicker {
    known: Known,
    /// At the first start: the card has the logo and says what kleene is.
    first: bool,
    step: Step,
    selected: usize,
    endpoint: String,
    key: String,
    /// What is typed to find a model among many.
    filter: String,
    problem: Option<String>,
}

const PROVIDERS: [&str; 4] = ["claude", "codex", "api", "cursor"];
/// The models of an agent: the name, its label, and what it is.
type Models = &'static [(&'static str, &'static str, &'static str)];
const CLAUDE_MODELS: Models = &[
    ("claude:auto", "Auto", "the model each request needs: Haiku, Sonnet, Opus or Fable"),
    ("claude:default", "Default", "the model Claude Code picks"),
    ("claude:fable", "Fable", "the most capable, and the most of your plan"),
    ("claude:opus", "Opus", "for hard work"),
    ("claude:sonnet", "Sonnet", "fast, and very capable"),
    ("claude:haiku", "Haiku", "the fastest"),
];
const CODEX_MODELS: Models = &[
    ("codex:auto", "Auto", "the model each request needs: Sol or Astra"),
    ("codex:default", "Default", "the model Codex picks"),
];
/// (Any other of `cursor-agent --list-models` is named with `/model cursor:<model>`.)
const CURSOR_MODELS: Models = &[
    ("cursor:auto", "Auto", "the model each request needs: Claude, GPT or Gemini, light, medium or heavy"),
    ("cursor:default", "Default", "the model Cursor's own Auto picks"),
    ("cursor:claude-opus-5-5-high", "Claude Opus 5.5", "Anthropic's, for hard work"),
    ("cursor:gpt-6.3-astra-high", "GPT-6.3 Astra", "OpenAI's, for hard work"),
    ("cursor:gemini-4-neon-high", "Gemini 4 Neon", "Google's, for hard work"),
];

impl ModelPicker {
    pub fn new(known: Known, first: bool) -> ModelPicker {
        let provider = match kleene_core::model::cli::parse(&known.model) {
            Some((kleene_core::model::cli::Cli::Claude, _)) => 0,
            Some((kleene_core::model::cli::Cli::Codex, _)) => 1,
            Some((kleene_core::model::cli::Cli::Cursor, _)) => 3,
            // (Nothing chosen yet: the first agent installed here, else an API.)
            None if known.model.is_empty() => {
                ["claude", "codex"].iter().position(|a| known.installed.contains(a)).unwrap_or(2)
            }
            None => 2,
        };
        let endpoint = known.base_url.clone();
        ModelPicker {
            known,
            first,
            step: Step::Provider,
            selected: provider,
            endpoint,
            key: String::new(),
            filter: String::new(),
            problem: None,
        }
    }

    fn host(&self) -> &str {
        let rest = self.endpoint.split_once("://").map_or(self.endpoint.as_str(), |(_, r)| r);
        rest.split('/').next().unwrap_or(rest)
    }

    fn go(&mut self, step: Step, selected: usize) {
        self.step = step;
        self.selected = selected;
        self.filter.clear();
    }

    /// The endpoint's models that match what is typed; a model for speech, pictures or embeddings is not one to
    /// work with, and is left out (it can still be typed by its name).
    fn shown(&self, models: &[String]) -> Vec<String> {
        const NOT_CHAT: [&str; 9] =
            ["embedding", "tts", "whisper", "dall-e", "moderation", "transcribe", "image", "audio", "realtime"];
        let filter = self.filter.to_lowercase();
        models
            .iter()
            .filter(|m| !NOT_CHAT.iter().any(|n| m.to_lowercase().contains(n)))
            .filter(|m| m.to_lowercase().contains(&filter))
            .cloned()
            .collect()
    }

    fn installed(&self, agent: &str) -> bool {
        self.known.installed.contains(&agent)
    }

    /// The models of the endpoint, asked on a thread of its own: a server that does not answer never holds the
    /// screen.
    fn connect(&mut self) {
        let url = self.endpoint.trim().trim_end_matches('/').to_string();
        let url = if url.contains("://") { url } else { format!("https://{url}") };
        self.endpoint.clone_from(&url);
        let key = Key::of(&self.key).or_else(|| (self.known.key_of)(&url));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let listed = kleene_core::model::http::HttpModel::new(&url, "").with_key(key).list();
            let _ = tx.send(listed);
        });
        self.problem = None;
        self.go(Step::Connecting(rx), 0);
    }

    /// The key to keep for the endpoint: the one typed, else the one kept for it already.
    fn chosen_key(&self) -> Option<Key> {
        Key::of(&self.key).or_else(|| (self.known.key_of)(&self.endpoint))
    }

    fn pick(&self, model: &str) -> Outcome<Picked> {
        Outcome::Done(Picked { model: model.to_string(), endpoint: Some((self.endpoint.clone(), self.chosen_key())) })
    }
}

impl Ask for ModelPicker {
    type Answer = Picked;

    fn card(&self) -> Card {
        let mut card = Card { problem: self.problem.clone(), selected: self.selected, ..Card::default() };
        match &self.step {
            Step::Provider => {
                card.logo = self.first;
                card.title = "Which model should do the work?".into();
                card.subtitle =
                    if self.first { "You can change it any time with /model".into() } else { String::new() };
                let missing = |agent: &str, about: &str| {
                    if self.installed(agent) { about.to_string() } else { format!("{about} · not installed") }
                };
                card.choices = vec![
                    Choice::new("Claude", missing("claude", "Claude Code, with your Claude plan")),
                    Choice::new("Codex", missing("codex", "Codex, with your ChatGPT plan")),
                    Choice::new("OpenAI API", "OpenAI, or any server with its API · an API key"),
                    Choice::new("Cursor", missing("cursor-agent", "Cursor's agent, with your Cursor plan")),
                ];
                if !self.known.model.is_empty() {
                    let current = match kleene_core::model::cli::parse(&self.known.model) {
                        Some((kleene_core::model::cli::Cli::Claude, _)) => 0,
                        Some((kleene_core::model::cli::Cli::Codex, _)) => 1,
                        Some((kleene_core::model::cli::Cli::Cursor, _)) => 3,
                        None => 2,
                    };
                    card.choices[current].about =
                        format!("{} · now: {}", card.choices[current].about, self.known.model);
                }
                card.keys = "↑↓ choose · ⏎ confirm · esc close".into();
            }
            Step::Agent(agent, models) => {
                (card.title, card.subtitle) = match *agent {
                    "claude" => ("Claude".into(), "Claude Code runs it, with your Claude plan".into()),
                    "cursor" => ("Cursor".into(), "Cursor's agent runs it, with your Cursor plan".into()),
                    _ => ("Codex".into(), "Codex runs it, with your ChatGPT plan".into()),
                };
                card.choices = models.iter().map(|(_, label, about)| Choice::new(*label, *about)).collect();
                card.keys = "↑↓ choose · ⏎ confirm · esc back".into();
            }
            Step::Endpoint => {
                card.title = "OpenAI API".into();
                card.subtitle = "Where the model is served".into();
                card.body = vec![Line::styled(
                    "OpenAI's own API, or any server that speaks it: vLLM, Ollama, LM Studio, OpenRouter.",
                    style::dim(),
                )];
                card.field = Some(Field {
                    label: "Endpoint".into(),
                    text: self.endpoint.clone(),
                    secret: false,
                    placeholder: crate::settings::OPENAI_URL.into(),
                });
                card.keys = "⏎ next · ctrl+u clear · esc back".into();
            }
            Step::Key => {
                let kept = (self.known.key_of)(&self.endpoint);
                card.title = "API key".into();
                card.subtitle = self.host().to_string();
                card.body = vec![Line::styled(
                    "Kept on this computer only (~/.config/kleene/keys.json, yours alone to read), and sent to this \
                     endpoint and no other. A local server needs none: leave it empty.",
                    style::dim(),
                )];
                card.field = Some(Field {
                    label: "Key".into(),
                    text: self.key.clone(),
                    secret: true,
                    placeholder: kept.map_or_else(
                        || "paste it here (sk-…)".into(),
                        |k| format!("⏎ keeps {}, or paste another", k.hint()),
                    ),
                });
                card.keys = "⏎ next · esc back".into();
            }
            Step::Connecting(_) => {
                card.title = "OpenAI API".into();
                card.subtitle = self.host().to_string();
                card.body = vec![Line::styled(format!("Asking {} for its models…", self.host()), style::dim())];
                card.keys = "esc back".into();
            }
            Step::Models(models) => {
                let shown = self.shown(models);
                card.title = "Model".into();
                card.subtitle = self.host().to_string();
                if shown.is_empty() {
                    let why = if models.is_empty() { "The endpoint lists no models" } else { "No model matches" };
                    card.body = vec![Line::styled(format!("{why}: type the model's name and ⏎."), style::dim())];
                }
                card.field = Some(Field {
                    label: "Find".into(),
                    text: self.filter.clone(),
                    secret: false,
                    placeholder: format!("type to filter {} models", shown.len()),
                });
                card.choices = shown.into_iter().map(|m| Choice::new(m, "")).collect();
                card.keys = "type to filter · ↑↓ choose · ⏎ confirm · esc back".into();
            }
        }
        card
    }

    fn key(&mut self, key: KeyEvent) -> Outcome<Picked> {
        if ctrl(&key, 'c') {
            return Outcome::Cancel;
        }
        match &self.step {
            Step::Provider => {
                if arrows(&key, &mut self.selected, PROVIDERS.len()) {
                    return Outcome::Stay;
                }
                let chosen = match (key.code, typed(&key)) {
                    (KeyCode::Enter, _) => self.selected,
                    (_, Some(c @ '1'..='4')) => c as usize - '1' as usize,
                    (KeyCode::Esc, _) => return Outcome::Cancel,
                    _ => return Outcome::Stay,
                };
                self.selected = chosen;
                self.problem = None;
                match PROVIDERS[chosen] {
                    "claude" if !self.installed("claude") => {
                        self.problem = Some(
                            "Claude Code is not installed: `npm install -g @anthropic-ai/claude-code`, then `claude` \
                             once to sign in."
                                .into(),
                        );
                    }
                    "codex" if !self.installed("codex") => {
                        self.problem = Some(
                            "Codex is not installed: `npm install -g @openai/codex`, then `codex` once to sign in."
                                .into(),
                        );
                    }
                    "claude" => {
                        let at = CLAUDE_MODELS.iter().position(|(m, ..)| *m == self.known.model).unwrap_or(0);
                        self.go(Step::Agent("claude", CLAUDE_MODELS), at);
                    }
                    "codex" => {
                        let at = CODEX_MODELS.iter().position(|(m, ..)| *m == self.known.model).unwrap_or(0);
                        self.go(Step::Agent("codex", CODEX_MODELS), at);
                    }
                    "cursor" if !self.installed("cursor-agent") => {
                        self.problem = Some(
                            "Cursor's agent is not installed: `curl https://cursor.com/install -fsS | bash`, then \
                             `cursor-agent login`."
                                .into(),
                        );
                    }
                    "cursor" => {
                        let at = CURSOR_MODELS.iter().position(|(m, ..)| *m == self.known.model).unwrap_or(0);
                        self.go(Step::Agent("cursor", CURSOR_MODELS), at);
                    }
                    _ => self.go(Step::Endpoint, 0),
                }
                Outcome::Stay
            }
            Step::Agent(agent, models) => {
                let (agent, models) = (*agent, *models);
                if arrows(&key, &mut self.selected, models.len()) {
                    return Outcome::Stay;
                }
                let chosen = match (key.code, typed(&key)) {
                    (KeyCode::Enter, _) => self.selected,
                    (_, Some(c @ '1'..='9')) if (c as usize - '1' as usize) < models.len() => c as usize - '1' as usize,
                    (KeyCode::Esc, _) => {
                        let back = PROVIDERS.iter().position(|p| *p == agent).unwrap_or(0);
                        self.go(Step::Provider, back);
                        return Outcome::Stay;
                    }
                    _ => return Outcome::Stay,
                };
                Outcome::Done(Picked { model: models[chosen].0.into(), endpoint: None })
            }
            Step::Endpoint | Step::Key => {
                let on_key = matches!(self.step, Step::Key);
                let text = if on_key { &mut self.key } else { &mut self.endpoint };
                match key.code {
                    KeyCode::Esc if on_key => self.go(Step::Endpoint, 0),
                    KeyCode::Esc => self.go(Step::Provider, 2),
                    KeyCode::Backspace => {
                        text.pop();
                    }
                    _ if ctrl(&key, 'u') => text.clear(),
                    KeyCode::Enter if on_key => self.connect(),
                    KeyCode::Enter => {
                        let url = self.endpoint.trim().to_string();
                        if url.is_empty() || url.contains(char::is_whitespace) {
                            self.problem = Some("The endpoint is a URL, as https://api.openai.com/v1.".into());
                        } else {
                            self.problem = None;
                            self.key.clear();
                            self.go(Step::Key, 0);
                        }
                    }
                    _ => {
                        if let Some(c) = typed(&key) {
                            text.push(c);
                        }
                    }
                }
                Outcome::Stay
            }
            Step::Connecting(_) => {
                if key.code == KeyCode::Esc {
                    self.go(Step::Key, 0);
                }
                Outcome::Stay
            }
            Step::Models(models) => {
                let shown = self.shown(models);
                if arrows(&key, &mut self.selected, shown.len()) {
                    return Outcome::Stay;
                }
                match key.code {
                    KeyCode::Esc => self.go(Step::Key, 0),
                    KeyCode::Enter => match shown.get(self.selected) {
                        Some(model) => return self.pick(model),
                        None if !self.filter.trim().is_empty() => return self.pick(self.filter.trim()),
                        None => {}
                    },
                    KeyCode::Backspace => {
                        self.filter.pop();
                        self.selected = 0;
                    }
                    _ if ctrl(&key, 'u') => {
                        self.filter.clear();
                        self.selected = 0;
                    }
                    _ => {
                        if let Some(c) = typed(&key) {
                            self.filter.push(c);
                            self.selected = 0;
                        }
                    }
                }
                Outcome::Stay
            }
        }
    }

    fn paste(&mut self, text: &str) {
        let text = text.trim();
        match self.step {
            Step::Endpoint => self.endpoint.push_str(text),
            Step::Key => self.key.push_str(text),
            Step::Models(_) => {
                self.filter.push_str(text);
                self.selected = 0;
            }
            _ => {}
        }
    }

    fn poll(&mut self) -> bool {
        let Step::Connecting(rx) = &self.step else { return false };
        let Ok(listed) = rx.try_recv() else { return false };
        match listed {
            Ok(mut models) => {
                models.sort();
                models.dedup();
                // (The model in use first, when the endpoint serves it.)
                let at = models.iter().position(|m| *m == self.known.model);
                self.go(Step::Models(models), 0);
                if let (Some(at), Step::Models(models)) = (at, &self.step) {
                    self.selected = self.shown(models).iter().position(|m| *m == models[at]).unwrap_or(0);
                }
            }
            Err(ModelError::Refused { status: 401 | 403, .. }) => {
                self.problem = Some(format!("{} refused the key. Paste the right one.", self.host()));
                self.key.clear();
                self.go(Step::Key, 0);
            }
            Err(e) => {
                self.problem = Some(match e {
                    ModelError::Unreachable(why) => format!("Cannot reach {}: {why}", self.endpoint),
                    other => format!("{}: {other}", self.endpoint),
                });
                self.go(Step::Endpoint, 0);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn the_voice_keys_are_typed_one_then_the_other_and_a_wrong_one_is_said() {
        let mut card = VoiceKeys::new(None, None, "en");
        for c in "ctrl+alt+k".chars() {
            card.key(press(KeyCode::Char(c)));
        }
        assert_eq!(card.key(press(KeyCode::Enter)), Outcome::Stay);
        assert_eq!(card.card().subtitle, "2 of 2");
        for c in "hyper+x".chars() {
            card.key(press(KeyCode::Char(c)));
        }
        assert_eq!(card.key(press(KeyCode::Enter)), Outcome::Stay);
        assert!(card.card().problem.unwrap().contains("hyper"));
        card.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        // (Empty: kleene's own.)
        assert_eq!(card.key(press(KeyCode::Enter)), Outcome::Done(("ctrl+alt+k".into(), String::new())));
    }

    fn type_in<A: Ask>(card: &mut A, text: &str)
    where
        A::Answer: std::fmt::Debug + PartialEq,
    {
        for c in text.chars() {
            assert_eq!(card.key(press(KeyCode::Char(c))), Outcome::Stay);
        }
    }

    fn known(installed: Vec<&'static str>) -> Known {
        Known {
            model: String::new(),
            base_url: crate::settings::OPENAI_URL.into(),
            key_of: Box::new(|url| (url == crate::settings::OPENAI_URL).then(|| Key("sk-kept-0123456789".into()))),
            installed,
        }
    }

    #[test]
    fn the_voice_is_fetched_only_when_said_and_its_size_is_told() {
        let card = || {
            Download::new(
                vec![("speech recognition", 1_624_555_275), ("the voice", 219_869_499)],
                "/c".into(),
                Who::Human,
            )
        };
        let shown = card().card();
        assert!(shown.subtitle.starts_with("1.8 GB once"), "{}", shown.subtitle);
        assert!(shown.body.iter().any(|l| l.text().contains("speech recognition — 1.6 GB")));
        assert!(shown.body.iter().any(|l| l.text().contains("the voice — 220 MB")));
        assert_eq!(card().key(press(KeyCode::Enter)), Outcome::Done(true));
        assert_eq!(card().key(press(KeyCode::Char('д'))), Outcome::Done(true));
        assert_eq!(card().key(press(KeyCode::Esc)), Outcome::Done(false));
        let mut no = card();
        assert_eq!(no.key(press(KeyCode::Down)), Outcome::Stay);
        assert_eq!(no.key(press(KeyCode::Enter)), Outcome::Done(false));
        assert_eq!(size(500_000), "1 MB");
    }

    #[test]
    fn who_speaks_is_chosen_from_three_and_the_one_speaking_comes_first() {
        let shown = Speaker::new([890_000_000, 0], None, Who::Human).card();
        assert_eq!(shown.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Human", "System", "Off"]);
        assert!(shown.choices[0].about.ends_with("890 MB to download once"), "{}", shown.choices[0].about);
        assert!(!shown.choices[1].about.contains("download"));
        let enter = |mut card: Speaker| card.key(press(KeyCode::Enter));
        assert_eq!(enter(Speaker::new([0, 0], None, Who::Human)), Outcome::Done(Some(Who::Human)));
        assert_eq!(enter(Speaker::new([0, 0], Some(Who::System), Who::Human)), Outcome::Done(Some(Who::System)));
        let mut card = Speaker::new([0, 0], None, Who::Human);
        assert_eq!(card.key(press(KeyCode::Char('3'))), Outcome::Done(None));
        assert_eq!(card.key(press(KeyCode::Esc)), Outcome::Cancel);
    }

    #[test]
    fn trust_is_yes_only_when_said() {
        assert_eq!(Trust::new("/p".into()).key(press(KeyCode::Enter)), Outcome::Done(true));
        assert_eq!(Trust::new("/p".into()).key(press(KeyCode::Esc)), Outcome::Done(false));
        assert_eq!(Trust::new("/p".into()).key(press(KeyCode::Char('y'))), Outcome::Done(true));
        let mut trust = Trust::new("/p".into());
        assert_eq!(trust.key(press(KeyCode::Down)), Outcome::Stay);
        assert_eq!(trust.key(press(KeyCode::Enter)), Outcome::Done(false));
        assert_eq!(Trust::new("/p".into()).key(press(KeyCode::Char('x'))), Outcome::Stay);
    }

    #[test]
    fn every_row_of_a_card_is_as_wide_as_the_screen_and_a_secret_is_never_drawn() {
        let mut picker = ModelPicker::new(known(vec!["claude", "codex"]), true);
        for width in [40, 80, 120] {
            let (rows, (row, _)) = picker.card().rows(width, 40);
            assert!(rows.iter().all(|r| r.width() == width), "{width}");
            assert!(row < rows.len());
        }
        picker.key(press(KeyCode::Char('3')));
        picker.key(press(KeyCode::Enter));
        type_in(&mut picker, "sk-secret-typed");
        let (rows, _) = picker.card().rows(80, 40);
        let all: String = rows.iter().map(Line::text).collect();
        assert!(!all.contains("sk-secret") && all.contains("•••"), "{all}");
        let (rows, _) = Trust::new("/work/repo".into()).card().rows(60, 40);
        assert!(rows.iter().any(|r| r.text().contains("/work/repo")));
    }

    #[test]
    fn claude_and_codex_are_picked_in_a_step_or_two_and_never_when_not_installed() {
        let mut picker = ModelPicker::new(known(vec!["claude", "codex"]), false);
        assert_eq!(picker.key(press(KeyCode::Enter)), Outcome::Stay, "Claude asks which of its models");
        assert_eq!(
            picker.key(press(KeyCode::Enter)),
            Outcome::Done(Picked { model: "claude:auto".into(), endpoint: None })
        );
        assert_eq!(picker.key(press(KeyCode::Char('9'))), Outcome::Stay, "no such row");
        assert_eq!(
            picker.key(press(KeyCode::Char('4'))),
            Outcome::Done(Picked { model: "claude:opus".into(), endpoint: None })
        );
        let mut picker = ModelPicker::new(known(vec!["claude", "codex"]), false);
        assert_eq!(picker.key(press(KeyCode::Char('2'))), Outcome::Stay, "Codex too");
        assert_eq!(
            picker.key(press(KeyCode::Enter)),
            Outcome::Done(Picked { model: "codex:auto".into(), endpoint: None })
        );
        let mut picker = ModelPicker::new(known(vec![]), false);
        assert_eq!(picker.key(press(KeyCode::Char('2'))), Outcome::Stay);
        assert!(picker.card().problem.unwrap().contains("npm install -g @openai/codex"));
        assert_eq!(picker.key(press(KeyCode::Esc)), Outcome::Cancel);
        let mut picker = ModelPicker::new(known(vec![]), false);
        assert_eq!(picker.key(press(KeyCode::Char('4'))), Outcome::Stay);
        assert!(picker.card().problem.unwrap().contains("cursor.com/install"));
        let mut picker = ModelPicker::new(known(vec!["cursor-agent"]), false);
        assert_eq!(picker.key(press(KeyCode::Char('4'))), Outcome::Stay, "Cursor asks which of its models");
        assert_eq!(picker.key(press(KeyCode::Esc)), Outcome::Stay);
        assert_eq!(picker.card().selected, 3, "back on Cursor");
        picker.key(press(KeyCode::Enter));
        assert_eq!(
            picker.key(press(KeyCode::Enter)),
            Outcome::Done(Picked { model: "cursor:auto".into(), endpoint: None })
        );
    }

    #[test]
    fn a_model_of_an_api_is_found_among_the_endpoints_models_and_takes_the_kept_key() {
        let mut picker = ModelPicker::new(known(vec![]), false);
        picker.key(press(KeyCode::Char('3')));
        assert!(matches!(picker.step, Step::Endpoint));
        picker.key(press(KeyCode::Enter));
        assert!(matches!(picker.step, Step::Key));
        // (The models as the endpoint would list them, without a server.)
        picker.go(
            Step::Models(vec![
                "gpt-5.2".into(),
                "text-embedding-3-small".into(),
                "gpt-5.2-mini".into(),
                "tts-1".into(),
            ]),
            0,
        );
        let Step::Models(models) = &picker.step else { unreachable!() };
        assert_eq!(picker.shown(models), ["gpt-5.2", "gpt-5.2-mini"], "no model for speech or embeddings");
        type_in(&mut picker, "mini");
        assert_eq!(
            picker.key(press(KeyCode::Enter)),
            Outcome::Done(Picked {
                model: "gpt-5.2-mini".into(),
                endpoint: Some((crate::settings::OPENAI_URL.into(), Some(Key("sk-kept-0123456789".into())))),
            })
        );
    }

    #[test]
    fn a_model_the_endpoint_does_not_list_is_taken_by_its_name_and_a_key_is_kept_for_its_endpoint_alone() {
        let mut picker = ModelPicker::new(known(vec![]), false);
        picker.key(press(KeyCode::Char('3')));
        picker.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        picker.paste("http://127.0.0.1:8000/v1/");
        picker.key(press(KeyCode::Enter));
        picker.go(Step::Models(Vec::new()), 0);
        type_in(&mut picker, "qwen3-coder");
        // (The key kept for OpenAI's endpoint is not this endpoint's.)
        assert_eq!(
            picker.key(press(KeyCode::Enter)),
            Outcome::Done(Picked {
                model: "qwen3-coder".into(),
                endpoint: Some(("http://127.0.0.1:8000/v1/".into(), None))
            })
        );
    }

    #[test]
    fn on_a_short_terminal_the_list_is_cut_to_fit_and_the_selection_is_in_it() {
        let mut picker = ModelPicker::new(known(vec![]), false);
        let models: Vec<String> = (0..30).map(|i| format!("model-{i:02}")).collect();
        picker.go(Step::Models(models), 0);
        for _ in 0..20 {
            picker.key(press(KeyCode::Down));
        }
        let (rows, _) = picker.card().rows(80, 14);
        assert!(rows.len() <= 14, "{}", rows.len());
        assert!(rows.iter().any(|r| r.text().contains("❯ model-20")), "{rows:?}");
    }

    #[test]
    fn a_refused_key_is_asked_again() {
        let mut picker = ModelPicker::new(known(vec![]), false);
        picker.key(press(KeyCode::Char('3')));
        picker.key(press(KeyCode::Enter));
        let (tx, rx) = mpsc::channel();
        picker.key = "sk-wrong".into();
        picker.go(Step::Connecting(rx), 0);
        tx.send(Err(ModelError::Refused { status: 401, body: "no".into() })).unwrap();
        assert!(picker.poll());
        assert!(matches!(picker.step, Step::Key) && picker.key.is_empty());
        assert!(picker.card().problem.unwrap().contains("refused the key"));
    }
}
