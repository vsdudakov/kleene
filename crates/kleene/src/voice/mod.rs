//! The voice (`/voice`, `--voice`): the microphone waits for a word
//! ([`keywords`]), what is said from it to another word is a prompt for the main conversation, and how its
//! run ends is said aloud. All of it runs on this computer: the microphone's
//! app ([`ear`]), the pieces of speech ([`vad`]), their words ([`hear`]),
//! what it does with them ([`talk`]) and its own sound ([`speak`]). On macOS the microphone is an app of
//! kleene's own, and what it plays is taken out of what it hears; on Linux
//! and Windows it is the default devices, silent while the voice speaks.

mod blue;
mod bysound;
#[cfg(target_os = "macos")]
mod ear;
#[cfg(not(target_os = "macos"))]
#[path = "ear_cpal.rs"]
mod ear;
mod hear;
pub mod keywords;
mod speak;
mod speech;
pub mod talk;
mod terms;
mod vad;

pub use talk::{Allow, Heard};

use ear::{Ear, FromEar};
use keywords::Keyword;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use talk::{Out, Sound, Talk};

/// Who speaks, and with it who hears: kleene's own voice and recognition, or the system's where it has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Human,
    System,
}

impl Who {
    pub fn name(self) -> &'static str {
        match self {
            Who::Human => "human",
            Who::System => "system",
        }
    }
}

impl std::str::FromStr for Who {
    type Err = ();

    fn from_str(name: &str) -> Result<Who, ()> {
        match name.trim().to_lowercase().as_str() {
            "human" => Ok(Who::Human),
            "system" => Ok(Who::System),
            _ => Err(()),
        }
    }
}

/// What the voice still needs fetched before it can start: each part and its size, in bytes.
pub fn to_fetch(setup: &Setup) -> Vec<(&'static str, u64)> {
    let mut what = Vec::new();
    // (By size alone, here at the terminal: the checksums are taken on the voice's own thread when it starts.)
    let recognition = hear::absent(setup);
    if recognition > 0 {
        what.push(("speech recognition (Parakeet v3)", recognition));
    }
    if setup.own_voice().is_some() {
        let speaking = blue::absent(&setup.dir.join("blue"));
        if speaking > 0 {
            what.push(("the voice that answers", speaking));
        }
    }
    what
}

/// Where the voice keeps what it needs.
#[derive(Clone, Debug)]
pub struct Setup {
    /// Who speaks and hears.
    pub who: Who,
    /// Where the models are kept and the microphone's app is built.
    pub dir: PathBuf,
    /// Speech quieter than this (dB) is the room's; `None` learns the line from its user.
    pub level: Option<f32>,
    /// The voice that speaks (its JSON): the person's own, else the one this program carries; none, the system's.
    pub print: Option<String>,
    /// Their rules of how words are said (`speech.toml`), where they have their own: else this program's.
    pub speech: Option<PathBuf>,
    /// The person's own terms (`terms.toml`, its text), known besides this program's when a request is heard.
    pub terms: Option<String>,
    /// How fast their own voice speaks (0.5 to 2).
    pub speed: f64,
    /// How lively (0, the voice as it is, to 1).
    pub live: f64,
    /// The language spoken and said, `en` or `ru`: the recognition and the speech are held to it.
    pub language: &'static str,
    /// The word that begins a request, as the person has it in the settings.
    pub start: Option<String>,
    /// The word that sends a request, and the one that drops it, as the person has them in the settings.
    pub stop: Option<String>,
    pub cancel: Option<String>,
}

impl Setup {
    /// The voice's file to speak with; none where the system speaks.
    pub fn own_voice(&self) -> Option<&String> {
        self.print.as_ref().filter(|_| self.who == Who::Human)
    }

    /// The word a request begins with, with those that send and drop it, and what is wrong with the person's own.
    pub fn word(&self) -> (Keyword, Option<String>) {
        let (word, wrong) = Keyword::new(self.start.as_deref());
        let (word, wrong_end) = word.ended_by(self.stop.as_deref(), self.cancel.as_deref());
        (word, wrong.or(wrong_end))
    }
}

enum Msg {
    Piece(Vec<f32>, f32),
    /// All given was played; with how many sounds had been given by then, where the speakers count them.
    Played(Option<u64>),
    /// Sound is about to be given to be played (sent before it is given, so before its `Played`).
    Given,
    /// The speaker has given all of this utterance to be played.
    Queued(u64),
    EarGone(String),
    Result(String, String),
    Ask(u64, String, String),
    Asked(u64),
    Tool(String),
    Reply(String),
    Progress(Option<String>),
    Aside,
    /// The request being said is dropped.
    Drop,
    Close,
}

pub struct Voice {
    to: Sender<Msg>,
    heard: Receiver<Heard>,
    /// Closed when its work has ended and what it started is stopped.
    ended: Receiver<()>,
    /// It was turned off: said apart from `Close`, which a start still under way does not read yet.
    closed: Arc<AtomicBool>,
}

impl Voice {
    /// Starts the voice; it says [`Heard::Ready`] once it listens, or [`Heard::Gone`] with why it cannot.
    pub fn start(setup: Setup) -> Voice {
        let (to, from) = mpsc::channel();
        let (say, heard) = mpsc::channel();
        let (end, ended) = mpsc::channel();
        let own = to.clone();
        let closed = Arc::new(AtomicBool::new(false));
        let off = Arc::clone(&closed);
        std::thread::spawn(move || {
            let _end = end;
            if let Err(why) = work(&setup, &own, &from, &say, &off) {
                let _ = say.send(Heard::Gone(why));
            }
        });
        Voice { to, heard, ended, closed }
    }

    /// One that neither hears nor speaks, for the tests of what is around it.
    #[cfg(test)]
    pub fn mute() -> Voice {
        let (to, _) = mpsc::channel();
        let (_, heard) = mpsc::channel();
        let (_, ended) = mpsc::channel();
        Voice { to, heard, ended, closed: Arc::default() }
    }

    /// What it said since the last look.
    pub fn poll(&self) -> Vec<Heard> {
        self.heard.try_iter().collect()
    }

    /// A run ended (or asks the person something): said aloud.
    pub fn result(&self, status: &str, text: &str) {
        let _ = self.to.send(Msg::Result(status.into(), text.into()));
    }

    /// A permission to ask aloud: `title` as the terminal shows the call
    /// (`Shell(git push)`), `effect` what it would do (`execute`, `change`).
    pub fn ask(&self, id: u64, title: &str, effect: &str) {
        let _ = self.to.send(Msg::Ask(id, title.into(), effect.into()));
    }

    /// The permission under `id` was answered at the keyboard.
    pub fn asked(&self, id: u64) {
        let _ = self.to.send(Msg::Asked(id));
    }

    /// A reply of the run at work, as it is written: its first `<say>` is said as the work begins.
    pub fn reply(&self, text: &str) {
        let _ = self.to.send(Msg::Reply(text.into()));
    }

    pub fn tool(&self, title: &str) {
        let _ = self.to.send(Msg::Tool(title.into()));
    }

    /// The prompt it sent was no request: talk in the room, ignored.
    pub fn aside(&self) {
        let _ = self.to.send(Msg::Aside);
    }

    /// The request being said is dropped (the person sent what is in the input by hand).
    pub fn drop_request(&self) {
        let _ = self.to.send(Msg::Drop);
    }

    /// How the work as a whole stands (agents done of those at work), for the one who asks aloud.
    pub fn progress(&self, text: Option<String>) {
        let _ = self.to.send(Msg::Progress(text));
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.to.send(Msg::Close);
        // (Waited for: kleene leaving right after must not leave what it started running.)
        let _ = self.ended.recv_timeout(Duration::from_secs(3));
    }
}

/// The model a prompt said to `agent` goes to: the one in use when it is
/// that agent's already (`claude:opus` stays for "Claude"), else the agent's own.
pub fn model_for(agent: &str, current: &str) -> Option<String> {
    use kleene_core::model::cli::{Cli, parse};
    let wanted = match agent {
        "claude" => Cli::Claude,
        "codex" => Cli::Codex,
        _ => return None,
    };
    match parse(current) {
        Some((cli, _)) if cli == wanted => None,
        _ => Some(agent.to_string()),
    }
}

/// What the microphone's thread and the voice's own both know.
#[derive(Default)]
struct Shared {
    /// The line below which a piece is the room's, in hundredths of a dB.
    line: AtomicI32,
    /// Its user is speaking (a piece loud enough is being heard).
    speaking: AtomicBool,
    /// Its own voice sounds now.
    voicing: AtomicBool,
    /// Its user is speaking as loud as they do when nothing else sounds: over its voice, that is no echo of it.
    loud: AtomicBool,
    /// The utterance being said; a later one makes an earlier one stale.
    /// Held while its sound is given to be played and while it is cut
    /// short, so that none of a cancelled utterance is given after the cut.
    saying: Mutex<u64>,
}

impl Shared {
    fn saying(&self) -> u64 {
        *self.saying.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `play` gives a piece of `utterance` to be played, if it is still the one being said.
    fn give(&self, utterance: u64, play: impl FnOnce()) -> bool {
        let saying = self.saying.lock().unwrap_or_else(PoisonError::into_inner);
        let current = *saying == utterance;
        if current {
            play();
        }
        current
    }

    /// The utterance being said is cut short: `hush` drops what waits to be
    /// played, and nothing more of it is given.
    fn cancel(&self, hush: impl FnOnce()) {
        let mut saying = self.saying.lock().unwrap_or_else(PoisonError::into_inner);
        *saying += 1;
        hush();
    }
}

/// What is known of the sound given to be played, to tell when an utterance has been said.
#[derive(Default)]
struct Sounding {
    /// All that was given has been played, and nothing was given since.
    idle: bool,
    /// The utterance all of which has been given, and not yet all played.
    queued: Option<u64>,
    /// How many sounds were given to be played.
    given: u64,
}

impl Sounding {
    fn given(&mut self) {
        self.idle = false;
        self.given += 1;
    }

    /// All given was played. `true`: the utterance being said (`saying`) has been said.
    /// `of`: how many sounds the speakers had been given when they fell silent, where they count them.
    /// Fewer than were told here: it is the end of an earlier sound, told while the next was on its way
    /// to the speakers, and that one still sounds.
    fn played(&mut self, saying: u64, of: Option<u64>) -> bool {
        if of.is_some_and(|of| of < self.given) {
            return false;
        }
        self.idle = true;
        self.queued.take() == Some(saying)
    }

    /// All of `utterance` was given. `true`: it has been said already (its
    /// last sound ended before this was told), where it is still the one being said.
    fn queued(&mut self, utterance: u64, saying: u64) -> bool {
        if self.idle {
            self.queued = None;
            return utterance == saying;
        }
        self.queued = Some(utterance);
        false
    }
}

const NO_LINE: i32 = i32::MIN;
/// By how much quieter than its user is a piece may be while kleene's own voice sounds (hundredths of a dB).
const OVER_ITS_VOICE: i32 = 1400;
/// Why the voice ends when it is turned on in another kleene.
const TAKEN: &str = "it was turned on in another kleene (one has it at a time)";
/// For how long its user speaks over kleene's voice before it falls silent.
const SPOKEN_OVER: Duration = Duration::from_millis(500);

/// The voice's effects: its sound through the ear, its words through the speaker's thread.
struct Mouth<'a> {
    ear: &'a Ear,
    shared: &'a Shared,
    speaker: &'a Sender<(u64, String)>,
    say: &'a Sender<Heard>,
    own: &'a Sender<Msg>,
    terms: &'a terms::Terms,
}

impl Out for Mouth<'_> {
    fn play(&mut self, sound: Sound) {
        let samples = speak::sound(sound);
        if !samples.is_empty() {
            let _ = self.own.send(Msg::Given);
            self.ear.play(&samples);
        }
    }
    fn say(&mut self, text: &str) {
        let _ = self.speaker.send((self.shared.saying(), text.to_string()));
    }
    fn hush(&mut self) {
        self.shared.cancel(|| self.ear.hush());
    }
    fn emit(&mut self, heard: Heard) {
        // (Here, once the voice's own words and the names of the models were looked for in what was heard.)
        let heard = match heard {
            Heard::Prompt { agent, text } => Heard::Prompt { agent, text: self.terms.put_right(&text) },
            Heard::Log { kind: "typing", text } => Heard::Log { kind: "typing", text: self.terms.put_right(&text) },
            other => other,
        };
        let _ = self.say.send(heard);
    }
}

/// How much of `what` (`size` bytes) has come, as the status line shows it while the voice starts:
/// "the voice's model: 37% · 81 of 220 MB".
pub fn fetched_line(what: &str, part: f32, size: u64) -> String {
    let part = part.clamp(0.0, 1.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
    let (percent, done) = ((part * 100.0) as u32, (f64::from(part) * size as f64) as u64);
    format!("{what}: {percent}% · {} of {} MB (once)", done / 1_000_000, size / 1_000_000)
}

fn work(
    setup: &Setup,
    own: &Sender<Msg>,
    from: &Receiver<Msg>,
    say: &Sender<Heard>,
    closed: &AtomicBool,
) -> Result<(), String> {
    let log = |text: &str| {
        let _ = say.send(Heard::Log { kind: "start", text: text.to_string() });
    };
    std::fs::create_dir_all(&setup.dir).map_err(|e| format!("{}: {e}", setup.dir.display()))?;
    log("building the microphone's app…");
    let app = ear::built(&setup.dir)?;
    let size = hear::missing(setup);
    if size > 0 {
        log(&fetched_line("the speech recognition's model", 0.0, size));
        let mut told = 0u32;
        // (Turned off while it comes: the fetch stops, and so does the voice.)
        let fetched = hear::fetch(setup, &mut |part| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let percent = (part * 100.0) as u32;
            if percent > told {
                told = percent;
                log(&fetched_line("the speech recognition's model", part, size));
            }
            !closed.load(Ordering::SeqCst)
        });
        match fetched {
            Err(why) if why == blue::STOPPED => return Ok(()),
            other => other?,
        }
    }
    log("loading the recognition…");
    let mut hearing = hear::Hearing::start(setup)?;
    // (Turned off while the model loaded: the microphone is not opened.)
    if closed.load(Ordering::SeqCst) {
        return Ok(());
    }
    // (Without it loudness alone tells speech, as it does where it stops.)
    let mut detector = speech::Detector::load().map_err(|why| log(&why)).ok();
    log("opening the microphone…");
    let shared = Arc::new(Shared::default());
    shared.line.store(NO_LINE, Ordering::Relaxed);
    let segmenter = Mutex::new(vad::Segmenter::default());
    let (mic, heard_by) = (own.clone(), Arc::clone(&shared));
    let ear = Arc::new(ear::open(&app, move |said| match said {
        FromEar::Mic(samples) => {
            let Ok(mut seg) = segmenter.lock() else { return };
            // (While its own voice sounds the system takes that voice out of the microphone, and much of the person's
            // with it: who speaks over it is heard quieter than they are, and is its user all the same.)
            let over = if heard_by.voicing.load(Ordering::Relaxed) { OVER_ITS_VOICE } else { 0 };
            let line = heard_by.line.load(Ordering::Relaxed);
            let near = |db: f32| line == NO_LINE || db * 100.0 >= (line - over) as f32;
            for (audio, db) in seg.feed(&samples) {
                // (The room's speech is not its user's quiet either, nor made words of.)
                if near(db) {
                    let _ = mic.send(Msg::Piece(audio, db));
                }
            }
            let theirs = seg.voiced_now() && seg.loud().is_some_and(near);
            heard_by.speaking.store(theirs, Ordering::Relaxed);
            let loud = line != NO_LINE && seg.voiced_now() && seg.loud().is_some_and(|db| db * 100.0 >= line as f32);
            heard_by.loud.store(loud, Ordering::Relaxed);
        }
        #[cfg(target_os = "macos")]
        FromEar::Played => {
            let _ = mic.send(Msg::Played(None));
        }
        #[cfg(not(target_os = "macos"))]
        FromEar::Played(given) => {
            let _ = mic.send(Msg::Played(Some(given)));
        }
        FromEar::Gone(why) => {
            let _ = mic.send(Msg::EarGone(why));
        }
    })?);

    // The speaker: makes each sentence into sound while the one before it is heard.
    let (speaker, to_say) = mpsc::channel::<(u64, String)>();
    // (It does not hold the ear: the microphone and the speakers are let go when the voice ends, not when it does.)
    let (mouth_ear, mouth_shared, mouth_own, dir) =
        (Arc::downgrade(&ear), Arc::clone(&shared), own.clone(), setup.dir.clone());
    let (mouth_setup, mouth_say) = (setup.clone(), say.clone());
    std::thread::spawn(move || {
        // (Loaded here, while the first words are still being thought of: a few seconds.)
        let mut mouth = speak::Mouth::new(&mouth_setup, &mut |kind, text| {
            let _ = mouth_say.send(Heard::Log { kind, text });
        });
        for (utterance, text) in to_say {
            let current = || mouth_shared.saying() == utterance;
            let sentences = mouth.sentences(&text);
            let failed = utter(
                &sentences,
                current,
                |sentence| mouth.speak(sentence, &dir),
                |samples| {
                    // (Under the lock a cut takes: an utterance cut short while this sentence was made is not given.)
                    mouth_shared.give(utterance, || {
                        if let Some(ear) = mouth_ear.upgrade() {
                            let _ = mouth_own.send(Msg::Given);
                            ear.play(samples);
                        }
                    });
                },
            );
            // (Once for the utterance, not for each of its sentences: what was not heard is on the screen.)
            if let Some(why) = failed {
                let _ =
                    mouth_say.send(Heard::Log { kind: "error", text: format!("it could not say this aloud ({why})") });
            }
            if current() && mouth_own.send(Msg::Queued(utterance)).is_err() {
                return;
            }
        }
    });

    let (terms, wrong) = terms::Terms::new(setup.terms.as_deref());
    if let Some(wrong) = wrong {
        let _ =
            say.send(Heard::Log { kind: "error", text: format!("terms.toml: {wrong}; your own terms are left out.") });
    }
    let (word, wrong) = setup.word();
    if let Some(wrong) = wrong {
        let text = format!("{wrong}.");
        let _ = say.send(Heard::Log { kind: "error", text });
    }
    let mut sounds = bysound::Sounds::load(&setup.dir, setup.language);
    let known = word.clone();
    let mut talk = Talk::new(setup.level, setup.language, word);
    let mut sounding = Sounding::default();
    // (Turned off while it started, which may have taken long: `Close` waits unread, and no sound says it is ready.)
    if closed.load(Ordering::SeqCst) {
        return Ok(());
    }
    sounding.given();
    ear.play(&speak::sound(Sound::Ready));
    let _ = say.send(Heard::Ready);
    // (One kleene has the voice: the one it was last turned on in. Two would both take what is said and answer
    // together.)
    let mine = format!("{} {:?}", std::process::id(), std::time::SystemTime::now());
    let owner = setup.dir.join("owner");
    let claim = setup.dir.join(format!("owner.{}.tmp", std::process::id()));
    if std::fs::write(&claim, &mine).and_then(|()| std::fs::rename(&claim, &owner)).is_err() {
        let _ = std::fs::remove_file(&claim);
    }
    let mut owned_at = Instant::now();
    let mut over_since: Option<Instant> = None;
    let ended = loop {
        if owned_at.elapsed() >= Duration::from_secs(1) {
            owned_at = Instant::now();
            if std::fs::read_to_string(&owner).is_ok_and(|its| its != mine) {
                break Err(TAKEN.to_string());
            }
        }
        let mut out = Mouth { ear: &ear, shared: &shared, speaker: &speaker, say, own, terms: &terms };
        let now = Instant::now();
        shared.voicing.store(talk.speaking(), Ordering::Relaxed);
        // (Spoken over for this long, it falls silent at once, before any words are made of what is said: a
        // person does not wait for the end of their own sentence to be heard.)
        if talk.speaking() && shared.loud.load(Ordering::Relaxed) {
            if over_since.get_or_insert(now).elapsed() >= SPOKEN_OVER {
                talk.interrupted(&mut out, now);
                over_since = None;
            }
        } else {
            over_since = None;
        }
        match from.recv_timeout(Duration::from_millis(100)) {
            // (A knock, a cough, a keyboard: no words are made of it.)
            Ok(Msg::Piece(audio, _)) if detector.as_mut().is_some_and(|d| d.speaks(&audio) == Ok(false)) => {}
            Ok(Msg::Piece(audio, db)) => match hearing.words(&audio) {
                Ok(text) => {
                    // (One of the three words said alone is known by its sound too, in the person's own voice; none
                    // is learnt while kleene speaks: its own voice is in the microphone then.)
                    let text = match hearing.sound() {
                        Some(sound) => {
                            let (settled, by_sound) =
                                sounds.settle(&known, setup.language, &text, sound, !talk.speaking());
                            if by_sound.is_some() {
                                let text = format!("«{text}» is «{settled}» by its sound");
                                let _ = say.send(Heard::Log { kind: "state", text });
                            }
                            settled
                        }
                        _ => text,
                    };
                    talk.piece(&mut out, &text, db, audio, Instant::now());
                    let line = talk.line();
                    shared
                        .line
                        .store(if line.is_finite() { (line * 100.0) as i32 } else { NO_LINE }, Ordering::Relaxed);
                }
                Err(why) => {
                    speak::last_words(
                        talk::tr(
                            setup.language,
                            "Распознавание речи остановилось. Включи голос снова.",
                            "The speech recognition stopped. Turn the voice on again.",
                        ),
                        setup.language,
                    );
                    break Err(why);
                }
            },
            // (All of an utterance given to be played, and nothing left to play: it has
            // been said, whichever of the two is told first.)
            Ok(Msg::Given) => sounding.given(),
            Ok(Msg::Queued(utterance)) => {
                if sounding.queued(utterance, shared.saying()) {
                    talk.spoken(&mut out, now);
                }
            }
            Ok(Msg::Played(of)) => {
                if sounding.played(shared.saying(), of) {
                    talk.spoken(&mut out, now);
                }
            }
            Ok(Msg::Result(status, text)) => talk.result(&mut out, &status, &text, now),
            Ok(Msg::Ask(id, title, effect)) => talk.ask(&mut out, id, &title, &effect, now),
            Ok(Msg::Asked(id)) => talk.asked(&mut out, id, now),
            Ok(Msg::Tool(title)) => talk.tool(&title),
            Ok(Msg::Reply(text)) => talk.reply(&mut out, &text),
            Ok(Msg::Progress(text)) => talk.progress(text),
            Ok(Msg::Aside) => talk.aside(&mut out),
            Ok(Msg::Drop) => talk.drop_request(&mut out, now),
            Ok(Msg::EarGone(why)) => {
                speak::last_words(
                    talk::tr(
                        setup.language,
                        "Голос остановился: микрофон закрылся. Включи его снова.",
                        "The voice stopped: the microphone closed. Turn it on again.",
                    ),
                    setup.language,
                );
                break Err(why);
            }
            Ok(Msg::Close) | Err(RecvTimeoutError::Disconnected) => break Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                let speaking = shared.speaking.load(Ordering::Relaxed);
                let mut again = |all: &[f32]| hearing.words(all).ok();
                talk.tick(&mut out, now, speaking, &mut again);
            }
        }
    };
    // The voice is off: what it was saying is cut short, so that the speaker
    // gives no more of it, and the microphone and the speakers are let go
    // before its end is told.
    shared.cancel(|| ear.hush());
    drop(ear);
    ended
}

/// Says the sentences of an utterance for as long as it is `current`: each is made into sound by `speak` and
/// given to be played by `give`. One that could not be made is passed over, and the rest are still said;
/// why the first of them could not is returned.
fn utter(
    sentences: &[String],
    current: impl Fn() -> bool,
    mut speak: impl FnMut(&str) -> Result<Vec<f32>, String>,
    mut give: impl FnMut(&[f32]),
) -> Option<String> {
    let mut failed = None;
    for sentence in sentences {
        if !current() {
            break;
        }
        match speak(sentence) {
            Ok(samples) if !samples.is_empty() => give(&samples),
            Ok(_) => {}
            Err(why) => {
                failed.get_or_insert(why);
            }
        }
    }
    failed
}

/// A text said into a sound file (16-bit mono WAV), by the voice that would say it aloud: to hear what a voice
/// or a rule of speech does without a microphone. `log` is told what goes on.
///
/// # Errors
/// The sentence could not be said or the file written.
pub fn say_to(setup: &Setup, text: &str, file: &std::path::Path, log: &mut dyn FnMut(String)) -> Result<(), String> {
    let mut mouth = speak::Mouth::new(setup, &mut |_, said| log(said));
    let mut samples = Vec::new();
    for sentence in mouth.sentences(text) {
        log(format!("says: {sentence}"));
        samples.extend(mouth.speak(&sentence, &setup.dir)?);
    }
    let bytes = u32::try_from(samples.len() * 2).map_err(|_| "too long a sound for a file")?;
    let mut wav = Vec::with_capacity(44 + samples.len() * 2);
    wav.extend(b"RIFF");
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    let rate = u32::try_from(speak::RATE).unwrap_or(48_000);
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(bytes.to_le_bytes());
    for sample in samples {
        #[allow(clippy::cast_possible_truncation)]
        wav.extend(((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(file, wav).map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetch_says_how_much_has_come_in_percent_and_megabytes() {
        assert_eq!(fetched_line("the voice's model", 0.0, 219_869_499), "the voice's model: 0% · 0 of 219 MB (once)");
        assert_eq!(
            fetched_line("the speech recognition's model", 0.37, 670_619_706),
            "the speech recognition's model: 37% · 248 of 670 MB (once)"
        );
        assert_eq!(fetched_line("x", 1.5, 2_000_000), "x: 100% · 2 of 2 MB (once)");
    }

    #[test]
    fn a_name_said_changes_the_model_only_to_another_agent_s() {
        assert_eq!(model_for("claude", "claude:opus"), None);
        assert_eq!(model_for("codex", "claude:opus"), Some("codex".into()));
        assert_eq!(model_for("claude", "inkling-2-mini"), Some("claude".into()));
        assert_eq!(model_for("someone", "claude"), None);
    }

    #[test]
    fn an_utterance_is_said_when_its_last_sound_ended_before_it_was_told_all_was_given() {
        // (The sound ready, long played; then one sentence, played to its end before `Queued` came.)
        let mut sounding = Sounding::default();
        assert!(!sounding.played(0, None));
        sounding.given();
        assert!(!sounding.played(0, None), "nothing was told to be all given yet");
        assert!(sounding.queued(0, 0), "said: the notice that it was played came first");
        assert!(!sounding.played(0, None), "and is said once");
    }

    #[test]
    fn an_utterance_is_not_said_by_the_end_of_a_sound_played_before_its_own() {
        let mut sounding = Sounding::default();
        // (The ready sound ended; a sentence is given and still sounds when all is given.)
        assert!(!sounding.played(0, None));
        sounding.given();
        assert!(!sounding.queued(0, 0), "its sound has not ended");
        assert!(sounding.played(0, None));
        // (A pause between two sentences is not the end either.)
        sounding.given();
        assert!(!sounding.played(0, None));
        sounding.given();
        assert!(!sounding.queued(0, 0));
        assert!(sounding.played(0, None));
    }

    #[test]
    fn an_utterance_cut_short_is_not_said_when_its_notices_come_late() {
        let mut sounding = Sounding::default();
        sounding.given();
        assert!(!sounding.queued(0, 1));
        assert!(!sounding.played(1, None));
        sounding.given();
        assert!(!sounding.played(1, None));
        assert!(!sounding.queued(0, 1), "played before told, and cut short meanwhile");
    }

    #[test]
    fn the_end_of_an_earlier_sound_told_after_the_next_was_given_does_not_say_the_utterance() {
        // (Where the speakers count what they are given. The ready sound is the first; a sentence is told
        // here as given, and the ready sound ends before the sentence has reached the speakers.)
        let mut sounding = Sounding::default();
        sounding.given();
        sounding.given();
        assert!(!sounding.played(0, Some(1)), "the ready sound's end");
        assert!(!sounding.queued(0, 0), "the sentence still sounds");
        assert!(sounding.played(0, Some(2)), "its own end");
        // (And as before where its end is told first.)
        sounding.given();
        assert!(!sounding.played(0, Some(2)), "an earlier end, late");
        assert!(!sounding.played(0, Some(3)));
        assert!(sounding.queued(0, 0));
    }

    #[test]
    fn a_sentence_that_could_not_be_said_is_told_once_and_the_rest_are_still_said() {
        let sentences: Vec<String> = ["one", "two", "three", "four"].map(String::from).into();
        let mut given = Vec::new();
        let speak = |sentence: &str| match sentence {
            "one" => Err("no speech".to_string()),
            "three" => Err("another reason".to_string()),
            "four" => Ok(Vec::new()),
            _ => Ok(vec![0.5; 3]),
        };
        let failed = utter(&sentences, || true, speak, |samples| given.push(samples.len()));
        assert_eq!(failed.as_deref(), Some("no speech"), "the first reason, once");
        assert_eq!(given, [3], "the sentence that could be said was");
        assert_eq!(utter(&sentences[1..2], || true, speak, |_| {}), None);
        // (An utterance cut short is neither made nor an error.)
        assert_eq!(utter(&sentences, || false, |_| unreachable!(), |_| unreachable!()), None);
    }

    #[test]
    fn no_sound_of_an_utterance_is_given_once_it_was_cut_short() {
        let shared = Shared::default();
        let utterance = shared.saying();
        let mut given = 0;
        assert!(shared.give(utterance, || given += 1));
        let mut hushed = false;
        shared.cancel(|| hushed = true);
        assert!(hushed);
        assert!(!shared.give(utterance, || given += 1), "made while the cut came: not played");
        assert_eq!(given, 1);
        assert!(shared.give(shared.saying(), || given += 1), "the next utterance is");
        assert_eq!(given, 2);
    }

    #[test]
    fn a_cut_waits_for_the_sound_being_given_and_none_is_given_after_it() {
        // (Many times over: each sound is given either wholly before the cut or not at all.)
        for _ in 0..200 {
            let shared = Arc::new(Shared::default());
            let playing = Arc::new(Mutex::new((0u32, false)));
            let (theirs, queue) = (Arc::clone(&shared), Arc::clone(&playing));
            let speaker = std::thread::spawn(move || {
                for _ in 0..50 {
                    theirs.give(0, || {
                        let mut queue = queue.lock().unwrap();
                        assert!(!queue.1, "given after the cut");
                        queue.0 += 1;
                    });
                }
            });
            shared.cancel(|| {
                let mut queue = playing.lock().unwrap();
                *queue = (0, true);
            });
            speaker.join().unwrap();
            assert_eq!(playing.lock().unwrap().0, 0, "nothing waits to be played after the cut");
        }
    }

    /// The whole way from sound to a prompt, without the microphone: the
    /// system's speech says a prompt, the pieces are cut, each recognition
    /// makes words of them, and the voice takes them. Needs macOS and the
    /// model in `~/.cache/kleene/voice/parakeet`:
    /// `cargo test -p kleene voice -- --ignored`.
    #[test]
    #[ignore = "speaks and listens on this computer"]
    fn speech_becomes_a_prompt_for_the_model_named() {
        #[derive(Default)]
        struct Seen(Vec<Heard>, Vec<String>);
        impl Out for Seen {
            fn play(&mut self, _: Sound) {}
            fn say(&mut self, text: &str) {
                self.1.push(text.to_string());
            }
            fn hush(&mut self) {}
            fn emit(&mut self, heard: Heard) {
                eprintln!("{heard:?}");
                self.0.push(heard);
            }
        }
        let mut setup = crate::settings::voice(&[]);
        setup.language = "ru";
        for who in [Who::Human, Who::System] {
            setup.who = who;
            let mut hearing = hear::Hearing::start(&setup).expect("the recognition");
            let tmp = tempfile::tempdir().unwrap();
            let mut heard_as = |phrase: &str| {
                // (macOS's recognition knows the Russian first word alone, and not in one breath with the rest.)
                let parts = match who {
                    Who::System => vec!["Клини.".to_string(), phrase.to_string()],
                    Who::Human => vec![format!("Клини, {phrase}")],
                };
                let mut mic = vec![0.0005f32; 16_000];
                let say = |mic: &mut Vec<f32>, text: &str| {
                    let spoken = speak::speak(text, tmp.path(), "ru").expect("the system's speech");
                    assert!(spoken.len() > speak::RATE / 4, "{} samples", spoken.len());
                    mic.extend(spoken.chunks(3).map(|c| c.iter().sum::<f32>() / 3.0));
                };
                for (i, part) in parts.iter().enumerate() {
                    say(&mut mic, part);
                    if i + 1 == parts.len() {
                        say(&mut mic, "Клини, отправь.");
                    }
                    mic.extend(vec![0.0005f32; 16_000]);
                }
                let mut seg = vad::Segmenter::default();
                let pieces = seg.feed(&mic);
                assert!(!pieces.is_empty(), "the speech was cut into pieces");
                let (mut talk, mut out, now) = (Talk::new(None, "ru", setup.word().0), Seen::default(), Instant::now());
                let mut detector = speech::Detector::load().expect("the detector of speech");
                for (audio, db) in pieces {
                    assert!(detector.speaks(&audio).expect("an answer"), "a piece of speech");
                    let text = hearing.words(&audio).expect("words");
                    talk.piece(&mut out, &text, db, audio, now);
                }
                let mut again = |all: &[f32]| hearing.words(all).ok();
                talk.tick(&mut out, now, false, &mut again);
                out.0.into_iter().find_map(|h| match h {
                    Heard::Prompt { agent, text } => Some((agent, text.to_lowercase())),
                    _ => None,
                })
            };
            let (agent, text) = heard_as("Клод, запусти тесты и скажи, что упало.").expect("a prompt");
            assert!(agent == "claude" && text.contains("тест"), "{agent}: {text}");
            let (agent, text) = heard_as("Кодекс, сделай ревью последнего коммита.").expect("a prompt");
            assert!(agent == "codex" && text.contains("ревью"), "{agent}: {text}");
        }
    }

    /// The microphone's app itself: it hears, and what it is given to play
    /// it plays to the end. Opens the microphone and makes a sound.
    #[test]
    #[ignore = "opens the microphone and speaks on this computer"]
    fn the_microphone_s_app_hears_and_plays_to_the_end() {
        let setup = crate::settings::voice(&[]);
        let app = ear::built(&setup.dir).expect("the app");
        let (tx, rx) = mpsc::channel();
        let ear = ear::open(&app, move |said| {
            let _ = tx.send(match said {
                FromEar::Mic(samples) => samples.len(),
                #[cfg(target_os = "macos")]
                FromEar::Played => 0,
                #[cfg(not(target_os = "macos"))]
                FromEar::Played(_) => 0,
                // (Its end, once the test has let go of it.)
                FromEar::Gone(_) => return,
            });
        })
        .expect("the microphone");
        let words = speak::speak("Проверка голоса.", &setup.dir, "ru").expect("the system's speech");
        let seconds = words.len() as f32 / speak::RATE as f32;
        let started = Instant::now();
        ear.play(&speak::sound(Sound::Ready));
        ear.play(&words);
        let (mut heard, mut played) = (0usize, None);
        while played.is_none() && started.elapsed() < Duration::from_secs(15) {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(0) => played = Some(started.elapsed().as_secs_f32()),
                Ok(n) => heard += n,
                Err(_) => {}
            }
        }
        let played = played.expect("told when all was played");
        eprintln!("{seconds:.2}s of speech played in {played:.2}s; {heard} samples heard meanwhile");
        assert!(played >= seconds, "not before it had sounded");
        assert!(heard as f32 >= 16_000.0 * played * 0.8, "the microphone kept coming");
    }
}
