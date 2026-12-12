//! The voice (`/voice`, `--voice`): the microphone waits for a model's name,
//! what is said after it is a prompt for the main conversation, and how its
//! run ends is said aloud. All of it runs on this computer: the microphone's
//! app ([`ear`]), the pieces of speech ([`vad`]), their words ([`hear`]:
//! whisper.cpp), what it does with them ([`talk`]) and its own sound
//! ([`speak`]: the system's speech). On macOS the microphone is an app of
//! kleene's own, and what it plays is taken out of what it hears; on Linux
//! and Windows it is the default devices, silent while the voice speaks.

mod blue;
#[cfg(target_os = "macos")]
mod ear;
#[cfg(not(target_os = "macos"))]
#[path = "ear_cpal.rs"]
mod ear;
mod hear;
mod speak;
pub mod talk;
mod vad;

pub use talk::{Allow, Heard};

use ear::{Ear, FromEar};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use talk::{Out, Sound, Talk};

/// Where the voice keeps what it needs.
#[derive(Clone, Debug)]
pub struct Setup {
    /// The recognition's model (`ggml-large-v3-turbo.bin`).
    pub model: PathBuf,
    /// Where the microphone's app is built and the sockets are.
    pub dir: PathBuf,
    /// Speech quieter than this (dB) is the room's; `None` learns the line from its user.
    pub level: Option<f32>,
    /// The file of the person's own voice, where they have one: it speaks, not the system's.
    pub print: Option<PathBuf>,
    /// Their rules of how words are said (`speech.toml`).
    pub speech: PathBuf,
    /// How fast their own voice speaks (0.5 to 2).
    pub speed: f64,
    /// How lively (0, the voice as it is, to 1).
    pub live: f64,
}

enum Msg {
    Piece(Vec<f32>, f32),
    Played,
    /// The speaker has given all of this utterance to be played.
    Queued(u64),
    EarGone(String),
    Result(String, String),
    Ask(u64, String, String),
    Asked(u64),
    Tool(String),
    Aside,
    Close,
}

pub struct Voice {
    to: Sender<Msg>,
    heard: Receiver<Heard>,
    /// Closed when its work has ended and what it started is stopped.
    ended: Receiver<()>,
}

impl Voice {
    /// Starts the voice; it says [`Heard::Ready`] once it listens, or [`Heard::Gone`] with why it cannot.
    pub fn start(setup: Setup) -> Voice {
        let (to, from) = mpsc::channel();
        let (say, heard) = mpsc::channel();
        let (end, ended) = mpsc::channel();
        let own = to.clone();
        std::thread::spawn(move || {
            let _end = end;
            if let Err(why) = work(&setup, &own, &from, &say) {
                let _ = say.send(Heard::Gone(why));
            }
        });
        Voice { to, heard, ended }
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

    /// A tool is at work, for the word said of a long run.
    /// The prompt it sent was no request: talk in the room, ignored.
    pub fn aside(&self) {
        let _ = self.to.send(Msg::Aside);
    }

    pub fn tool(&self, title: &str) {
        let _ = self.to.send(Msg::Tool(title.into()));
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        let _ = self.to.send(Msg::Close);
        // (Waited for: kleene leaving right after must not leave the recognition's server running.)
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
    /// When its user was last heard speaking, in ms since the start.
    last_voice: AtomicU64,
    /// The utterance being said; a later one makes an earlier one stale.
    saying: AtomicU64,
}

const NO_LINE: i32 = i32::MIN;

/// The voice's effects: its sound through the ear, its words through the speaker's thread.
struct Mouth<'a> {
    ear: &'a Ear,
    shared: &'a Shared,
    speaker: &'a Sender<(u64, String)>,
    say: &'a Sender<Heard>,
}

impl Out for Mouth<'_> {
    fn play(&mut self, sound: Sound) {
        self.ear.play(&speak::sound(sound));
    }
    fn say(&mut self, text: &str) {
        let _ = self.speaker.send((self.shared.saying.load(Ordering::Relaxed), text.to_string()));
    }
    fn hush(&mut self) {
        self.shared.saying.fetch_add(1, Ordering::Relaxed);
        self.ear.hush();
    }
    fn emit(&mut self, heard: Heard) {
        let _ = self.say.send(heard);
    }
}

fn work(setup: &Setup, own: &Sender<Msg>, from: &Receiver<Msg>, say: &Sender<Heard>) -> Result<(), String> {
    let log = |text: &str| {
        let _ = say.send(Heard::Log { kind: "start", text: text.to_string() });
    };
    std::fs::create_dir_all(&setup.dir).map_err(|e| format!("{}: {e}", setup.dir.display()))?;
    log("building the microphone's app…");
    let app = ear::built(&setup.dir)?;
    log("loading the recognition…");
    let mut hearing = hear::Hearing::start(&setup.model, &setup.dir)?;
    log("opening the microphone…");
    let shared = Arc::new(Shared::default());
    shared.line.store(NO_LINE, Ordering::Relaxed);
    let started = Instant::now();
    let segmenter = Mutex::new(vad::Segmenter::default());
    let (mic, heard_by) = (own.clone(), Arc::clone(&shared));
    let ear = Arc::new(ear::open(&app, move |said| match said {
        FromEar::Mic(samples) => {
            let Ok(mut seg) = segmenter.lock() else { return };
            let line = heard_by.line.load(Ordering::Relaxed);
            let near = |db: f32| line == NO_LINE || db * 100.0 >= line as f32;
            for (audio, db) in seg.feed(&samples) {
                // (The room's speech is not its user's quiet either, nor made words of.)
                if near(db) {
                    let _ = mic.send(Msg::Piece(audio, db));
                }
            }
            let theirs = seg.voiced_now() && seg.loud().is_some_and(near);
            heard_by.speaking.store(theirs, Ordering::Relaxed);
            if theirs {
                heard_by.last_voice.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
            }
        }
        FromEar::Played => {
            let _ = mic.send(Msg::Played);
        }
        FromEar::Gone(why) => {
            let _ = mic.send(Msg::EarGone(why));
        }
    })?);

    // The speaker: makes each sentence into sound while the one before it is heard.
    let (speaker, to_say) = mpsc::channel::<(u64, String)>();
    let (mouth_ear, mouth_shared, mouth_own, dir) =
        (Arc::clone(&ear), Arc::clone(&shared), own.clone(), setup.dir.clone());
    let (mouth_setup, mouth_say) = (setup.clone(), say.clone());
    std::thread::spawn(move || {
        // (Loaded here, while the first words are still being thought of: a few seconds.)
        let mut mouth = speak::Mouth::new(&mouth_setup, &mut |kind, text| {
            let _ = mouth_say.send(Heard::Log { kind, text });
        });
        for (utterance, text) in to_say {
            let current = || mouth_shared.saying.load(Ordering::Relaxed) == utterance;
            for sentence in mouth.sentences(&text) {
                if !current() {
                    break;
                }
                if let Ok(samples) = mouth.speak(&sentence, &dir)
                    && current()
                {
                    mouth_ear.play(&samples);
                }
            }
            if current() && mouth_own.send(Msg::Queued(utterance)).is_err() {
                return;
            }
        }
    });

    let mut talk = Talk::new(setup.level);
    let mut queued = None;
    ear.play(&speak::sound(Sound::Ready));
    let _ = say.send(Heard::Ready);
    loop {
        let mut out = Mouth { ear: &ear, shared: &shared, speaker: &speaker, say };
        let now = Instant::now();
        match from.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::Piece(audio, db)) => match hearing.words(&audio, talk::EXPECT) {
                Ok(text) => {
                    talk.piece(&mut out, &text, db, audio, Instant::now());
                    let line = talk.line();
                    shared
                        .line
                        .store(if line.is_finite() { (line * 100.0) as i32 } else { NO_LINE }, Ordering::Relaxed);
                }
                Err(why) => {
                    speak::last_words("Распознавание речи остановилось. Включи голос снова.");
                    return Err(why);
                }
            },
            // (All of an utterance given to be played, and nothing left to play: it has been said.)
            Ok(Msg::Queued(utterance)) => queued = Some(utterance),
            Ok(Msg::Played) => {
                if queued.take() == Some(shared.saying.load(Ordering::Relaxed)) {
                    talk.spoken(&mut out, now);
                }
            }
            Ok(Msg::Result(status, text)) => talk.result(&mut out, &status, &text, now),
            Ok(Msg::Ask(id, title, effect)) => talk.ask(&mut out, id, &title, &effect, now),
            Ok(Msg::Asked(id)) => talk.asked(&mut out, id, now),
            Ok(Msg::Tool(title)) => talk.tool(&title),
            Ok(Msg::Aside) => talk.aside(&mut out),
            Ok(Msg::EarGone(why)) => {
                speak::last_words("Голос остановился: микрофон закрылся. Включи его снова.");
                return Err(why);
            }
            Ok(Msg::Close) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                let quiet = started.elapsed().as_millis() as u64 - shared.last_voice.load(Ordering::Relaxed);
                let speaking = shared.speaking.load(Ordering::Relaxed);
                let mut again = |all: &[f32]| hearing.words(all, talk::EXPECT).ok();
                talk.tick(&mut out, now, speaking, Duration::from_millis(quiet), &mut again);
            }
        }
    }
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
    fn a_name_said_changes_the_model_only_to_another_agent_s() {
        assert_eq!(model_for("claude", "claude:opus"), None);
        assert_eq!(model_for("codex", "claude:opus"), Some("codex".into()));
        assert_eq!(model_for("claude", "inkling-2-mini"), Some("claude".into()));
        assert_eq!(model_for("someone", "claude"), None);
    }

    /// The whole way from sound to a prompt, without the microphone: the
    /// system's speech says a prompt, the pieces are cut, whisper makes
    /// words of them, and the voice takes them. Needs macOS, whisper-server
    /// and the model in `~/.cache/kleene/voice`:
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
        let setup = crate::settings::voice();
        let mut hearing = hear::Hearing::start(&setup.model, &setup.dir).expect("the recognition");
        let tmp = tempfile::tempdir().unwrap();
        let mut heard_as = |phrase: &str| {
            let spoken = speak::speak(phrase, tmp.path()).expect("the system's speech");
            assert!(spoken.len() > speak::RATE / 2, "{} samples", spoken.len());
            let mut mic = vec![0.0005f32; 16_000];
            mic.extend(spoken.chunks(3).map(|c| c.iter().sum::<f32>() / 3.0));
            mic.extend(vec![0.0005f32; 16_000]);
            let mut seg = vad::Segmenter::default();
            let pieces = seg.feed(&mic);
            assert!(!pieces.is_empty(), "the speech was cut into pieces");
            let (mut talk, mut out, now) = (Talk::new(None), Seen::default(), Instant::now());
            for (audio, db) in pieces {
                let text = hearing.words(&audio, talk::EXPECT).expect("words");
                talk.piece(&mut out, &text, db, audio, now);
            }
            let mut again = |all: &[f32]| hearing.words(all, talk::EXPECT).ok();
            talk.tick(&mut out, now + Duration::from_secs(3), false, Duration::from_secs(3), &mut again);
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

    /// The microphone's app itself: it hears, and what it is given to play
    /// it plays to the end. Opens the microphone and makes a sound.
    #[test]
    #[ignore = "opens the microphone and speaks on this computer"]
    fn the_microphone_s_app_hears_and_plays_to_the_end() {
        let setup = crate::settings::voice();
        let app = ear::built(&setup.dir).expect("the app");
        let (tx, rx) = mpsc::channel();
        let ear = ear::open(&app, move |said| {
            let _ = tx.send(match said {
                FromEar::Mic(samples) => samples.len(),
                FromEar::Played => 0,
                // (Its end, once the test has let go of it.)
                FromEar::Gone(_) => return,
            });
        })
        .expect("the microphone");
        let words = speak::speak("Проверка голоса.", &setup.dir).expect("the system's speech");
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
