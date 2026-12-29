//! What the voice does with what it hears. Nothing said is listened to until the word that begins a request
//! («kleene»); from then on all that is said is the request, with any pauses, until «kleene send» sends it or
//! «kleene don't send» drops it, and then nothing is listened to again ([`super::keywords`]). The answer is said, shortly (the
//! model writes what to say itself, in `<say>`). Made for work without a screen and with the hands busy: every state
//! has a sound, and nothing waits for a key.
//!
//!   idle        silence. The first word begins a dictation
//!   dictating   a high tone when it began; two tones when the request is sent. The word alone, or with another
//!               command, is passed over
//!   working     the first word begins a message to the run at work
//!   asking      a rising tone and a question: yes, always, no; "read it all" reads the whole command. (The voice
//!               asked: the answer needs no first word.)
//!
//! A short command goes right after the first word and needs no "send": stop, cancel, repeat, more, a new session,
//! how it goes. "Stop" alone silences the voice while it speaks.
//!
//! Whose speech: the one at the microphone is louder than the room. A piece quieter than its user's own
//! by 10 dB and more is not listened to; the user's own loudness is that of the pieces that began a request.
//! A model's name said first is taken off, and that model takes the request.
//!
//! Nothing here touches a microphone or a clock of its own: what is heard
//! comes in as words, the time as an argument, and what to do goes out
//! through [`Out`].

use super::keywords::{Ending, Keyword};
use std::time::{Duration, Instant};

mod words;
pub(super) use words::reserved;
use words::{
    CANCEL, MORE, NEGATIONS, NEW, REPEAT, STOP, asks_of_work, doing, is_one_of, say_blocks, says_no, says_yes, short,
    wants, whole, without_comma,
};
pub use words::{agents_progress, asks_how, background, made_up, name, plain, said};

/// The first word and nothing after it: how long a dictation waits for some (it may have been misheard).
const WORD_ALONE: Duration = Duration::from_secs(30);
/// How long a key that sends waits after it is pressed, and after the last speech: more than the pause that ends a
/// piece of speech ([`super::vad`]).
/// A question with no answer is asked again after this, once, then it is a no.
const ASK_WAITS: Duration = Duration::from_secs(60);
/// How long after its own words they can still come back through the microphone.
const ECHO: Duration = Duration::from_secs(4);
/// What is recognised this soon after it fell silent was said over its own voice.
const TAIL: Duration = Duration::from_millis(1500);
/// Samples (16 kHz) the recognition takes at once.
pub const LONGEST: usize = 28 * 16_000;
/// dB below its user's own loudness a piece is still theirs.
const NEARER: f32 = 10.0;

/// Said in Russian (`ru`) or in English (`en`, and any other): the voice's own words.
pub fn tr(lang: &str, ru: &'static str, en: &'static str) -> &'static str {
    if lang == "ru" { ru } else { en }
}

/// Whether an answer is the aside that says the dictated words were no request: `<aside/>`, `<aside />` or an
/// empty `<aside></aside>`, as models write it.
pub fn is_aside(answer: &str) -> bool {
    let a = answer.trim();
    let bare = a.strip_prefix("<aside").and_then(|r| r.strip_suffix('>')).map(str::trim);
    matches!(bare, Some("/"))
        || a.strip_prefix("<aside>").and_then(|r| r.strip_suffix("</aside>")).is_some_and(|r| r.trim().is_empty())
}

/// An answer without the `<aside>` marks wrapped around the whole of it: a model that put what it had to say in
/// one (`<aside>Привет, жду задачи.</aside>`) still said it, and the marks are neither shown nor read aloud. Only
/// the wrapper is taken off: an `<aside>` inside an answer (HTML in code) is the answer's own.
pub fn without_aside(answer: &str) -> String {
    let a = answer.trim();
    match a.strip_prefix("<aside>").and_then(|r| r.strip_suffix("</aside>")) {
        Some(inner) if !inner.trim().is_empty() && !inner.contains("<aside") => inner.trim().to_string(),
        _ => answer.to_string(),
    }
}

/// What a model is told about being talked to by voice, in `lang`: the dictated message's note, as the bench
/// gives it too. What is said aloud is in that language: the speech says no other.
pub fn spoken(lang: &str) -> String {
    let language = tr(lang, "Russian", "English");
    // (Russian has the speaker's gender in its past tense, and the voice may be a woman's.)
    let gender = tr(
        lang,
        " In the <say> blocks no verb in the past tense about yourself, it would have a gender: say what became of the thing. Not «удалил тесты, но не выложил», «ошибку не исправлял», «проверила», but «тесты удалены, на сервер ничего не выложено», «ошибка пока не исправлена», «проверка закончена». Only where it cannot be said so, the masculine, never the feminine.",
        "",
    );
    format!(
        "The user talks to you by voice, in {language}, and does not see the screen: treat them as blind. Their message was dictated and written down by speech recognition, so expect words heard wrong, most of all English terms and file names (written in the wrong letters, or garbled): take what was meant, from the project and the talk so far. They may be a software developer or a 3D artist, and speak its jargon: a word that makes no sense where it stands, even a plain Russian one, is most likely a term that sounds like it (\"сохрани вглубь\": GLB). Say the term as you took it. Where two readings are as likely, or a wrong one would do what cannot be undone, ask a short question rather than guess. If what was written down is no request to you at all (talk in the room, words to someone else, noise), do nothing and answer only <aside/>, empty, with nothing else. A greeting or a question to you is a request: answer it. Otherwise do the work as you usually would. Only what stands in a block <say>...</say> is said aloud. Begin your first reply with one: in one or two short plain sentences, what you are going to do (a question you can answer at once needs only the last one). While you work say no more, unless the user would want to know it now: what you found changes the plan, something failed and you go another way, a long part is done and another begins; then one short sentence in a <say> block of that reply. Not each step, and nothing twice. Where you cannot go on well without them (a decision that is theirs, a thing you need to know and cannot find out), end your turn with one short question, in a <say> block; where a sensible choice is plain, make it and say so at the end. End your final answer with a block <say>...</say>: what is said aloud to the user, in {language}, whatever language the rest is in. One to three short plain sentences: what came of it, and a question if a decision is theirs. In it no code, no paths (a file's name at most), no markdown, no lists, no symbols.{gender}"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Heard,
    Sent,
    Off,
    Error,
    Ask,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allow {
    No,
    Yes,
    Always,
}

/// What the voice asks of the conversation.
#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    /// It listens.
    Ready,
    /// A dictated prompt; `agent` is the model whose name began it (`claude`, `codex`), or empty.
    Prompt { agent: &'static str, text: String },
    /// The run in progress is to stop.
    Stop,
    /// A new conversation.
    Fresh,
    /// The answer to the permission asked under `id`.
    Answer { id: u64, allow: Allow },
    /// What it heard, says or does, for the screen.
    Log { kind: &'static str, text: String },
    /// It ended; why.
    Gone(String),
}

/// What the voice does.
pub trait Out {
    /// Plays a feedback tone.
    fn play(&mut self, sound: Sound);
    /// Says a text after what is being said; [`Talk::spoken`] is called when all of it has sounded.
    fn say(&mut self, text: &str);
    /// Silence now.
    fn hush(&mut self);
    /// Gives the program what the voice has for it: a message, an answer, a line of its log.
    fn emit(&mut self, heard: Heard);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Idle,
    Dictating,
    Working,
}

#[allow(clippy::struct_excessive_bools)]
struct Dictation {
    /// The sound of what was said, to be heard again as one; none once it is longer than the recognition takes.
    pieces: Option<Vec<Vec<f32>>>,
    /// The words, without the first and the last.
    text: String,
    /// Whether the first word, and the last, are in `pieces`.
    start_in: bool,
    end_in: bool,
    /// The last word was said.
    ending: Option<Ending>,
    at: Instant,
}

struct Asking {
    id: u64,
    title: String,
    effect: String,
    times: u32,
    /// When the question had been said to its end.
    since: Option<Instant>,
}

pub struct Talk {
    mode: Mode,
    dict: Option<Dictation>,
    word: Keyword,
    speaking: bool,
    /// Its own last words, and when it finished them: heard back just after, they are no one's request.
    echo: Option<(String, Option<Instant>)>,
    asking: Option<Asking>,
    waiting: Vec<(u64, String, String)>,
    last: Option<(String, String)>,
    tool: String,
    /// What the application says of the work as a whole (agents done of those at work), when it knows.
    progress: Option<String>,
    /// What was last said of the work while it goes on (a reply's `<say>`): it is not said twice.
    begun: Option<String>,
    acknowledgement: usize,
    /// A dictation began while a run was at work: it is a message to that run.
    at_work: bool,
    /// The loudness of the last pieces that began a request.
    own: Vec<f32>,
    level: Option<f32>,
    /// The language it speaks and is spoken to in (`en`, `ru`).
    lang: &'static str,
}

impl Dictation {
    /// A piece of what is said, without what ends it, which is returned. (That may have come in two pieces, with a
    /// pause inside it: it is looked for at the end of all that was said.)
    fn add(&mut self, text: &str, audio: Vec<f32>, word: &Keyword) -> Option<Ending> {
        if plain(text).is_empty() {
            return None;
        }
        let before = self.text.len();
        if before > 0 {
            self.text.push(' ');
        }
        self.text.push_str(text.trim());
        // (The word that sends, or the one that drops, said alone after a pause, whatever came before it.)
        let ending = word.ending(&self.text).or_else(|| Some((before, word.alone(text)?)));
        if let Some((at, ending)) = ending {
            if ending == Ending::Drop {
                return Some(ending);
            }
            self.ending = Some(ending);
            // (Nothing in this piece but what sends: its sound is not needed.)
            let alone = at >= before && plain(&self.text[before..at]).is_empty();
            self.text.truncate(without_comma(&self.text[..at]).len());
            if alone {
                return Some(ending);
            }
            self.end_in = true;
        }
        if let Some(pieces) = &mut self.pieces {
            pieces.push(audio);
            if pieces.iter().map(Vec::len).sum::<usize>() > LONGEST {
                self.pieces = None;
            }
        }
        ending.map(|(_, ending)| ending)
    }
}

impl Talk {
    /// `level`: speech quieter than this (dB) is the room's; `None` learns the line from its user.
    pub fn new(level: Option<f32>, lang: &'static str, word: Keyword) -> Talk {
        Talk {
            mode: Mode::Idle,
            dict: None,
            word,
            speaking: false,
            echo: None,
            asking: None,
            waiting: Vec::new(),
            last: None,
            tool: String::new(),
            progress: None,
            begun: None,
            acknowledgement: 0,
            at_work: false,
            own: Vec::new(),
            level,
            lang,
        }
    }

    /// The loudness below which a piece is the room's.
    pub fn line(&self) -> f32 {
        if let Some(level) = self.level {
            return level;
        }
        if self.own.is_empty() {
            return f32::NEG_INFINITY;
        }
        let mut sorted = self.own.clone();
        sorted.sort_by(f32::total_cmp);
        sorted[sorted.len() / 2] - NEARER
    }

    /// Whether its own voice sounds now.
    pub fn speaking(&self) -> bool {
        self.speaking
    }

    /// Whether a message is being dictated: for tests.
    #[cfg(test)]
    fn dictating(&self) -> bool {
        self.mode == Mode::Dictating
    }

    /// Says `text`, and remembers it to know its own echo in the microphone.
    fn say(&mut self, out: &mut dyn Out, text: &str) {
        self.speaking = true;
        self.echo = Some((plain(text), None));
        out.emit(Heard::Log { kind: "says", text: text.to_string() });
        out.say(text);
    }

    /// Cuts short what is being said, and goes on as if all of it had sounded.
    fn hush(&mut self, out: &mut dyn Out, now: Instant) {
        out.hush();
        self.spoken(out, now);
    }

    /// All that was to be said has sounded (or was cut short).
    pub fn spoken(&mut self, _out: &mut dyn Out, now: Instant) {
        self.speaking = false;
        if let Some((_, ended)) = &mut self.echo {
            ended.get_or_insert(now);
        }
        if let Some(asking) = &mut self.asking {
            asking.since.get_or_insert(now);
        }
    }

    /// A piece of speech as words: what they are for now.
    pub fn piece(&mut self, out: &mut dyn Out, text: &str, db: f32, audio: Vec<f32>, now: Instant) {
        // Parakeet can move the first consonant of «Клод» onto «Клини» when said in one breath.
        // Only repair the pair: «клиник» by itself must never wake the microphone.
        let fixed;
        let text = if self.word.shown == "kleene"
            && let Some(prefix) = text.get(.."Клиник Лот".len())
            && prefix.to_lowercase() == "клиник лот"
            && !text[prefix.len()..].starts_with(char::is_alphabetic)
        {
            fixed = format!("Клини Клод{}", &text[prefix.len()..]);
            &fixed
        } else {
            text
        };
        let p = plain(text);
        if p.is_empty() || made_up(text) {
            return;
        }
        // (Its own voice comes back through the microphone a moment late: its own words are not a request.)
        if let Some((said, Some(ended))) = &self.echo
            && now.saturating_duration_since(*ended) < ECHO
            && (p == *said || (p.contains(' ') && said.contains(&p)))
        {
            return out.emit(Heard::Log { kind: "state", text: "its own voice, heard back: ignored".into() });
        }
        let heard = |out: &mut dyn Out| {
            out.emit(Heard::Log { kind: "heard", text: format!("{text}  ({db:.0} dB)") });
        };
        let begins = self.word.begins(text);
        let rest = begins.map_or("", |at| &text[at..]);
        let command = plain(rest);
        if self.asking.is_some() {
            heard(out);
            return self.answer(out, if command.is_empty() { &p } else { &command }, now);
        }
        // (While it speaks one thing is listened for: the word that drops, which cuts its voice short, wherever in
        // the piece it is: it comes with what is left of that voice in the microphone.)
        if self.speaking && self.mode != Mode::Dictating {
            let drops = |word: &str| is_one_of(word, CANCEL) || self.word.alone(word) == Some(Ending::Drop);
            if p.split(' ').any(drops) {
                heard(out);
                self.hush(out, now);
            }
            return;
        }
        // (A pause after the first word, to hear its tone: a short command is one all the same.)
        let short = self.is_short(if begins.is_some() { &command } else { &p });
        if let (Mode::Dictating, Some(dict)) = (self.mode, &mut self.dict) {
            if dict.ending.is_some() {
                return;
            }
            heard(out);
            let ending = if begins.is_some() {
                match self.word.asked(&command) {
                    Some(end @ (Ending::Start | Ending::Send)) => {
                        dict.ending = Some(end);
                        return;
                    }
                    // (The word alone, or with another command, is no part of the request and does nothing to it.)
                    None if command.is_empty() || short => return,
                    None => dict.add(text, audio, &self.word),
                    drop => drop,
                }
            } else if dict.text.is_empty() && short {
                if !self.at_work && (is_one_of(&p, STOP) || is_one_of(&p, CANCEL)) {
                    out.play(Sound::Off);
                }
                self.drop_dictation(out, "a command", now);
                self.short(out, &p, false);
                return;
            } else {
                dict.add(text, audio, &self.word)
            };
            if ending != Some(Ending::Drop) {
                out.emit(Heard::Log { kind: "typing", text: dict.text.clone() });
            }
            if ending == Some(Ending::Drop) {
                out.play(Sound::Off);
                self.drop_dictation(out, "the request was dropped", now);
            }
            return;
        }
        // (Nothing else is listened to: the room's talk is not even shown.)
        let Some(at) = begins else { return };
        // (Its own voice saying the word, caught by the microphone, calls nobody.)
        if let Some((said, ended)) = &self.echo
            && ended.is_none_or(|ended| now.saturating_duration_since(ended) < TAIL)
            && self.word.within(said)
        {
            return out.emit(Heard::Log { kind: "state", text: "its own voice, heard back: ignored".into() });
        }
        heard(out);
        // (Nothing is being said to it: there is nothing to send, or to drop.)
        // ("cancel" there is the short command, which stops a run at work.)
        if self.word.asked(&command).is_some() && !self.is_short(&command) {
            return;
        }
        self.own.push(db);
        if self.own.len() > 7 {
            self.own.remove(0);
        }
        let was_speaking = self.speaking;
        self.hush(out, now);
        if self.short(out, &command, was_speaking) {
            return;
        }
        self.at_work = self.mode == Mode::Working;
        self.mode = Mode::Dictating;
        let mut dict = Dictation {
            pieces: Some(Vec::new()),
            text: String::new(),
            start_in: false,
            end_in: false,
            ending: None,
            at: now,
        };
        let ending = dict.add(&text[at..], audio, &self.word);
        dict.start_in = !dict.text.is_empty();
        let typed = dict.text.clone();
        self.dict = Some(dict);
        out.play(Sound::Heard);
        if ending == Some(Ending::Drop) {
            out.play(Sound::Off);
            return self.drop_dictation(out, "the request was dropped", now);
        }
        out.emit(Heard::Log { kind: "recording", text: tr(self.lang, "● Слушаю", "● Listening").into() });
        out.emit(Heard::Log { kind: "typing", text: typed });
    }

    /// The request being said is dropped, nothing sent.
    pub fn drop_request(&mut self, out: &mut dyn Out, now: Instant) {
        if self.asking.is_none() && self.dict.is_some() {
            out.play(Sound::Off);
            self.drop_dictation(out, "the request was dropped", now);
        }
    }

    /// Whether `p`, said right after the first word, is a short command, which needs no last word.
    fn is_short(&self, p: &str) -> bool {
        let working = self.mode == Mode::Working || self.at_work;
        [STOP, CANCEL, NEW, REPEAT, MORE].iter().any(|its| is_one_of(p, its)) || (working && asks_of_work(p))
    }

    /// Carries out the short command `p`, when it is one. (`was_speaking`: a stop was for the voice alone.)
    fn short(&mut self, out: &mut dyn Out, p: &str, was_speaking: bool) -> bool {
        let cancel = is_one_of(p, CANCEL);
        if cancel || is_one_of(p, STOP) {
            if self.mode == Mode::Working && (cancel || !was_speaking) {
                out.emit(Heard::Stop);
                self.say(out, tr(self.lang, "Останавливаю.", "Stopping."));
            }
            return true;
        }
        if self.command(out, p) {
            return true;
        }
        // (Asked how it goes: answered. Anything else said meanwhile is a message to the run at work, as a typed one
        // is, and the run reads it at its next step.)
        if self.mode != Mode::Working || !asks_of_work(p) {
            return false;
        }
        let still = self.status();
        self.say(out, &still);
        true
    }

    /// A dictation ends with nothing sent: what it was begun in goes on.
    fn drop_dictation(&mut self, out: &mut dyn Out, why: &str, now: Instant) {
        self.dict = None;
        self.mode = if std::mem::take(&mut self.at_work) { Mode::Working } else { Mode::Idle };
        out.emit(Heard::Log { kind: "rest", text: why.to_string() });
        self.next_question(out, now);
    }

    /// A command to the voice itself, when `p` is one: carried out.
    fn command(&mut self, out: &mut dyn Out, p: &str) -> bool {
        if is_one_of(p, NEW) {
            self.mode = Mode::Idle;
            out.emit(Heard::Fresh);
            self.say(out, tr(self.lang, "Новая сессия.", "A new session."));
        } else if is_one_of(p, REPEAT) {
            let again = self.last.as_ref().map_or_else(
                || tr(self.lang, "Пока нечего повторять.", "Nothing to repeat yet.").to_string(),
                |(say, _)| say.clone(),
            );
            self.say(out, &again);
        } else if is_one_of(p, MORE) {
            let all = self.last.as_ref().map(|(_, full)| whole(full, self.lang)).filter(|w| !w.is_empty());
            let all = all.unwrap_or_else(|| tr(self.lang, "Больше ничего нет.", "There is nothing more.").to_string());
            self.say(out, &all);
        } else {
            return false;
        }
        true
    }

    /// The prompt just sent was no request (talk in the room): its loudness is not its user's, and
    /// nothing is said of it.
    pub fn aside(&mut self, out: &mut dyn Out) {
        self.own.pop();
        // (Not a dictation begun since: that one goes on to its last word.)
        if self.mode != Mode::Dictating {
            self.mode = Mode::Idle;
            self.begun = None;
        }
        out.emit(Heard::Log { kind: "state", text: "an aside: ignored".into() });
    }

    /// Time passes. `speaking_now` is the microphone's: is its user speaking. `hear` makes words of
    /// sound (a dictation said in several pieces is heard again as one: the
    /// words of a sentence help one another).
    pub fn tick(
        &mut self,
        out: &mut dyn Out,
        now: Instant,
        speaking_now: bool,
        hear: &mut dyn FnMut(&[f32]) -> Option<String>,
    ) {
        if let Some(dict) = &self.dict {
            if dict.ending.is_some() {
                self.send(out, now, hear);
            } else if !speaking_now && dict.text.is_empty() && now.duration_since(dict.at) > WORD_ALONE {
                out.play(Sound::Off);
                self.drop_dictation(out, "nothing was said", now);
            }
        }
        if self.asking.as_ref().is_some_and(|a| a.since.is_some_and(|since| now.duration_since(since) >= ASK_WAITS)) {
            let again = self.asking.as_mut().is_some_and(|a| {
                a.times += 1;
                a.since = None;
                a.times < 2
            });
            if again {
                self.put_question(out, now, false);
            } else {
                self.say(out, tr(self.lang, "Ответа нет, отказываю.", "No answer, so it is not allowed."));
                self.decide(out, Allow::No, now);
            }
        }
    }

    /// Ends the dictation: the message, heard again as one where it came in pieces, is run as a command or sent.
    fn send(&mut self, out: &mut dyn Out, now: Instant, hear: &mut dyn FnMut(&[f32]) -> Option<String>) {
        let Some(dict) = self.dict.take() else { return };
        let again = dict.pieces.as_ref().filter(|pieces| pieces.len() > 1).and_then(|pieces| hear(&pieces.concat()));
        // (Heard as one, the word and what sent are taken off again; where they are not found, what was heard first
        // stands.)
        let again = again.and_then(|again| {
            let from = if dict.start_in { self.word.begins(&again)? } else { 0 };
            let to = if dict.end_in {
                self.word.ending(&again).filter(|(_, ending)| *ending != Ending::Drop)?.0
            } else {
                again.len()
            };
            again.get(from..to).filter(|text| !plain(text).is_empty()).map(|text| without_comma(text).to_string())
        });
        let text = again.unwrap_or(dict.text);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let p = plain(&text);
        if p.is_empty() {
            out.play(Sound::Off);
            return self.drop_dictation(out, "nothing was said", now);
        }
        let at_work = std::mem::take(&mut self.at_work);
        self.mode = if at_work { Mode::Working } else { Mode::Idle };
        if self.command(out, &p) {
            out.emit(Heard::Log { kind: "rest", text: "a command".into() });
            return self.next_question(out, now);
        }
        out.emit(Heard::Log { kind: "rest", text: "sent".into() });
        // (A message to the run at work goes on with it: its first words were said already.)
        if !at_work {
            self.tool.clear();
            self.begun = None;
        }
        self.mode = Mode::Working;
        out.play(Sound::Sent);
        if dict.ending == Some(Ending::Start) {
            let replies = [
                tr(self.lang, "Понял, беру в работу.", "Got it. I'm on it."),
                tr(self.lang, "Принял, начинаю.", "Understood. I'll get started."),
                tr(self.lang, "Понял, уже работаю.", "Got it. Starting now."),
            ];
            self.say(out, replies[self.acknowledgement]);
            self.acknowledgement = (self.acknowledgement + 1) % replies.len();
        }
        // (The model that is in use takes it, unless another was named.)
        let (agent, from) = match name(&text) {
            Some((codex, rest)) if rest < text.len() => (if codex { "codex" } else { "claude" }, rest),
            _ => ("", 0),
        };
        out.emit(Heard::Prompt { agent, text: text[from..].to_string() });
        self.next_question(out, now);
    }

    /// The run a prompt started ended (`done`, `stuck`, `failed`, `cancelled`) with these words.
    pub fn result(&mut self, out: &mut dyn Out, status: &str, text: &str, now: Instant) {
        // (The run ended while its person was saying something more: kept for «повтори», not said over them;
        // what they say goes on as a prompt of its own.)
        if self.mode == Mode::Dictating && std::mem::take(&mut self.at_work) {
            self.begun = None;
            self.waiting.clear();
            self.last = Some((said(text, self.lang), text.to_string()));
            return out.emit(Heard::Log { kind: "state", text: "the run ended while dictating: kept".into() });
        }
        if self.mode != Mode::Working {
            return;
        }
        self.progress = None;
        self.mode = Mode::Idle;
        let begun = self.begun.take();
        self.asking = None;
        self.waiting.clear();
        match status {
            "cancelled" => self.say(out, tr(self.lang, "Остановлено.", "Stopped.")),
            "done" => {
                let say = said(text, self.lang);
                self.last = Some((say.clone(), text.to_string()));
                // (A run of one reply: its words were said as it began, and are not said twice.)
                if begun.as_deref() != Some(say.as_str()) {
                    self.say(out, &say);
                }
            }
            _ => {
                out.play(Sound::Error);
                let why = if text.trim().is_empty() {
                    tr(self.lang, "Модель не ответила.", "The model did not answer.").to_string()
                } else {
                    said(text, self.lang)
                };
                // (An error of a server's is for the screen: its JSON is not read aloud.)
                // (Nor are a server's own words, which are English and of its API: "API Error: 400
                // tools.1.custom.input_schema.type: Field required" was read out.)
                let why = match why.find(['{', '[']) {
                    _ if why.contains("model server reported an error") || why.contains("API Error") => tr(
                        self.lang,
                        "Сервер модели вернул ошибку. Подробности на экране.",
                        "The model's server returned an error. The details are on the screen.",
                    )
                    .to_string(),
                    Some(at) if why[at..].contains('"') => {
                        format!(
                            "{}{}",
                            why[..at].trim_end_matches([' ', ':']).trim(),
                            tr(self.lang, " Подробности на экране.", " The details are on the screen.")
                        )
                    }
                    _ => why,
                };
                let failed = tr(self.lang, "Не получилось. ", "That did not work. ");
                self.say(out, &format!("{failed}{}", short(&why, 200, self.lang)));
            }
        }
        let _ = now;
    }

    /// A reply of the run at work, as it is written: its `<say>` is said, the first one's of what the work will be,
    /// a later one's of a turn in it that its person would want to know of now. The rest is for the screen.
    pub fn reply(&mut self, out: &mut dyn Out, text: &str) {
        if self.mode != Mode::Working || self.asking.is_some() {
            return;
        }
        let (blocks, _) = say_blocks(text);
        if blocks.is_empty() {
            return;
        }
        // (Said after what is being said now; the same words are not said twice.)
        let say = said(text, self.lang);
        if self.begun.as_deref() != Some(say.as_str()) {
            self.begun = Some(say.clone());
            self.say(out, &say);
        }
    }

    /// A tool is at work, by its title in the terminal.
    pub fn tool(&mut self, title: &str) {
        self.tool = title.to_string();
    }

    /// How the work as a whole stands, for the one who asks; `None` when there is nothing to say of it.
    pub fn progress(&mut self, text: Option<String>) {
        self.progress = text;
    }

    /// What it is doing, in a few words.
    fn status(&self) -> String {
        self.progress.clone().unwrap_or_else(|| match self.lang {
            "ru" => format!("Ещё {}.", doing(&self.tool, self.lang)),
            _ => format!("Still {}.", doing(&self.tool, self.lang)),
        })
    }

    /// The run wants to do what it may not do by itself: asked aloud, one
    /// question at a time (the next is asked when this one is answered).
    pub fn ask(&mut self, out: &mut dyn Out, id: u64, title: &str, effect: &str, now: Instant) {
        let dictating = self.mode == Mode::Dictating && self.at_work;
        if self.mode != Mode::Working && !dictating {
            return; // (typed, not dictated: asked on the screen alone)
        }
        // (Not over the words of one who is dictating: asked once that is sent.)
        if self.asking.is_some() || dictating {
            self.waiting.push((id, title.to_string(), effect.to_string()));
            return;
        }
        self.asking = Some(Asking { id, title: title.to_string(), effect: effect.to_string(), times: 0, since: None });
        self.put_question(out, now, false);
    }

    /// Asks aloud for the permission being asked, over what is being said; `full` says the whole call, with no tone.
    fn put_question(&mut self, out: &mut dyn Out, now: Instant, full: bool) {
        let Some(asking) = &self.asking else { return };
        let wanted = wants(&asking.title, &asking.effect, full, self.lang);
        let question = match self.lang {
            "ru" => format!("Хочу {wanted}. Разрешить?"),
            _ => format!("I want to {wanted}. Allow it?"),
        };
        self.hush(out, now);
        if let Some(asking) = &mut self.asking {
            asking.since = None;
        }
        if !full {
            out.play(Sound::Ask);
        }
        self.say(out, &question);
    }

    /// The permission under `id` was answered at the keyboard.
    pub fn asked(&mut self, out: &mut dyn Out, id: u64, now: Instant) {
        self.waiting.retain(|(waiting, ..)| *waiting != id);
        if self.asking.as_ref().is_some_and(|a| a.id == id) {
            self.asking = None;
            self.hush(out, now);
            self.next_question(out, now);
        }
    }

    /// Asks the next permission that waits, when none is being asked.
    fn next_question(&mut self, out: &mut dyn Out, now: Instant) {
        if self.asking.is_none() && !self.waiting.is_empty() {
            let (id, title, effect) = self.waiting.remove(0);
            self.asking = Some(Asking { id, title, effect, times: 0, since: None });
            self.put_question(out, now, false);
        }
    }

    /// Answers the permission being asked with `allow`, then asks the next.
    fn decide(&mut self, out: &mut dyn Out, allow: Allow, now: Instant) {
        if let Some(asking) = self.asking.take() {
            out.emit(Heard::Answer { id: asking.id, allow });
        }
        self.next_question(out, now);
    }

    /// Takes `p` as the answer to the permission asked: more, a no, a short yes, or not understood.
    fn answer(&mut self, out: &mut dyn Out, p: &str, now: Instant) {
        let words: Vec<&str> = p.split(' ').collect();
        if is_one_of(p, MORE) {
            self.put_question(out, now, true);
        } else if says_no(p) {
            self.hush(out, now);
            self.decide(out, Allow::No, now);
        } else if says_yes(p) && words.len() <= 4 && !words.iter().any(|w| NEGATIONS.contains(w)) {
            // (A yes is a few words: «давай потом поговорим», said to someone else, allows nothing.)
            self.hush(out, now);
            let allow =
                if words.contains(&"всегда") || words.contains(&"always") { Allow::Always } else { Allow::Yes };
            self.decide(out, allow, now);
        } else if !self.speaking && words.len() <= 2 {
            // (Longer: someone talking of something else.)
            self.say(out, tr(self.lang, "Непонятно. Скажи да или нет.", "I did not get that. Say yes or no."));
        }
    }
}

#[cfg(test)]
mod tests;
